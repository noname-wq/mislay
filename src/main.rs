//! mislay: automatic keyboard layout and typo correction for Hyprland.

mod config;
mod data;
mod engine;
mod hypr;
mod input;
mod keymap;
mod lang;
mod quality;
mod spell;
#[cfg(test)]
mod tests;

use engine::{Engine, Io};
use input::{Device, Hold, Kind, VirtualKeyboard};
use keymap::{Key, Layout};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long Hyprland needs to take in a new keyboard.
const RESTORE_LAYOUT_MS: u64 = 300;

static STOP: AtomicBool = AtomicBool::new(false);
static VERBOSE: AtomicBool = AtomicBool::new(false);

fn log(msg: &str) {
    eprintln!("mislay: {msg}");
}
fn vlog(msg: &str) {
    if VERBOSE.load(Ordering::Relaxed) {
        log(msg);
    }
}

fn socket_path() -> PathBuf {
    data::xdg("XDG_RUNTIME_DIR", ".cache").join("mislay.sock")
}

const USAGE: &str = "\
mislay [-v] [--config FILE]      run the daemon (normally started by systemd)
mislay check                     check permissions, layouts and languages

mislay lang list                 languages: available, needed, installed
mislay lang add CODE...          download and install languages (--from DIR: use local files)
mislay lang remove CODE
mislay lang test CODE [LAYOUT]   measure correction quality against English

mislay ctl status|watch          state as JSON; watch prints every change
mislay ctl pause [MINUTES]|resume|toggle
mislay ctl app on|off [CLASS]    automatic corrections in a program, by default the current one
mislay ctl set auto|spellcheck|short_words true|false
mislay ctl set caution low|normal|high
mislay ctl set hotkey rightctrl|leftctrl|pause|scrolllock|menu|insert|rightmeta
mislay ctl set ui_language auto|en|uk
mislay ctl exceptions            words that are left alone
mislay ctl forget WORD           remove a word from the exceptions";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(|s| s.as_str()) {
        Some("ctl") => std::process::exit(ctl_client(&args[1..])),
        Some("lang") => lang_command(&args[1..]),
        Some("check") => std::process::exit(check()),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            Ok(())
        }
        Some("-V" | "--version") => {
            println!("mislay {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => {
            let mut cfg_path = config::config_path();
            let mut it = args.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "-v" | "--verbose" => VERBOSE.store(true, Ordering::Relaxed),
                    "--config" => cfg_path = it.next().map(PathBuf::from).unwrap_or(cfg_path),
                    other => {
                        eprintln!("unknown argument {other}\n\n{USAGE}");
                        std::process::exit(2);
                    }
                }
            }
            run(cfg_path)
        }
    };
    if let Err(e) = result {
        log(&e);
        std::process::exit(1);
    }
}

// ------------------------------------------------------------------- languages

fn lang_command(args: &[String]) -> Result<(), String> {
    let mb = |b: u64| format!("{:.1} MB", b as f64 / 1e6);
    match args.iter().map(|s| s.as_str()).collect::<Vec<_>>().as_slice() {
        ["list"] => {
            let cfg = config::load(&config::config_path())?;
            let used: Vec<String> = hypr::Hyprland::new().layouts().iter().filter_map(|(l, _)| layout_lang(&cfg, l)).collect();
            for l in lang::all() {
                let state = match (lang::installed_dir(&l.code).is_some(), used.contains(&l.code)) {
                    (true, _) => "installed".to_string(),
                    (false, true) => format!("needed for your layouts, {} to download", mb(l.download_size())),
                    (false, false) => format!("{} to download", mb(l.download_size())),
                };
                println!("{:<4}{:<14}{state}", l.code, l.name);
            }
            Ok(())
        }
        ["add", rest @ ..] if !rest.is_empty() => {
            let (from, codes) = match rest {
                ["--from", dir, codes @ ..] => (Some(Path::new(*dir)), codes),
                codes => (None, codes),
            };
            for code in codes {
                let info = lang::find(code).ok_or_else(|| format!("unknown language {code:?}, see: mislay lang list"))?;
                let n = lang::install(code, from, &mut |step| match step {
                    "download" if from.is_none() => println!("{}: downloading {}...", info.name, mb(info.download_size())),
                    "build" => println!("{}: building...", info.name),
                    _ => {}
                })?;
                println!("{}: ready, {n} word forms", info.name);
            }
            notify_daemon();
            Ok(())
        }
        ["remove", code] => {
            lang::remove(code)?;
            notify_daemon();
            Ok(())
        }
        ["test", code] => quality::report(code, None),
        ["test", code, layout] => quality::report(code, Some(layout)),
        _ => Err(format!("usage:\n\n{USAGE}")),
    }
}

fn notify_daemon() {
    if let Ok(mut s) = UnixStream::connect(socket_path()) {
        let _ = writeln!(s, "reload");
        let _ = BufReader::new(s).read_line(&mut String::new());
    }
}

fn layout_lang(cfg: &config::Config, layout: &str) -> Option<String> {
    cfg.languages.get(layout).cloned().or_else(|| lang::for_layout(layout).map(|l| l.code.clone()))
}

/// Read layouts from Hyprland and load the languages they need.
fn reload(engine: &mut Engine, io: &RealIo) {
    engine.repeat_delay = io.hypr.repeat_delay().unwrap_or(600) as u128;
    let names = io.hypr.layouts();
    let layouts: Vec<Layout> = names.iter().filter_map(|(l, v)| Layout::new(l, v, layout_lang(&engine.cfg, l))).collect();
    if layouts.len() != names.len() {
        log("some layouts are unknown to XKB; corrections are off");
        engine.set_layouts(Vec::new());
        return;
    }
    let needed: HashSet<String> = layouts.iter().filter_map(|l| l.lang.clone()).collect();
    engine.langs.retain(|c, _| needed.contains(c) && lang::installed_dir(c).is_some());
    for code in needed {
        if !engine.langs.contains_key(&code) {
            match lang::load(&code) {
                Ok(l) => {
                    engine.langs.insert(code, Rc::new(l));
                }
                Err(e) => log(&e),
            }
        }
    }
    engine.set_layouts(layouts);
}

/// Installs languages in a separate process, so the daemon keeps working and stays small.
#[derive(Default)]
struct Installer {
    state: Arc<Mutex<Install>>,
}

#[derive(Default)]
struct Install {
    /// (language, step)
    now: Option<(String, &'static str)>,
    error: Option<String>,
    done: bool,
}

impl Installer {
    fn active(&self) -> bool {
        self.state.lock().unwrap().now.is_some()
    }

    /// True once after an installation ends.
    fn finished(&self) -> bool {
        std::mem::take(&mut self.state.lock().unwrap().done)
    }

    fn start(&self, codes: Vec<String>) -> Result<(), String> {
        if self.active() {
            return Err("already installing".into());
        }
        if codes.is_empty() || codes.iter().any(|c| lang::find(c).is_none()) {
            return Err("unknown language".into());
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        *self.state.lock().unwrap() = Install { now: Some((codes[0].clone(), "download")), ..Default::default() };
        let state = self.state.clone();
        std::thread::spawn(move || {
            let mut error = None;
            for code in &codes {
                state.lock().unwrap().now = Some((code.clone(), "download"));
                let child = Command::new(&exe).args(["lang", "add", code]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
                let result = child.and_then(|mut c| {
                    for line in BufReader::new(c.stdout.take().unwrap()).lines().map_while(Result::ok) {
                        if line.ends_with("building...") {
                            state.lock().unwrap().now = Some((code.clone(), "build"));
                        }
                    }
                    c.wait_with_output()
                });
                match result {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => error = Some(String::from_utf8_lossy(&o.stderr).trim().trim_start_matches("mislay: ").to_string()),
                    Err(e) => error = Some(e.to_string()),
                }
                if let Some(e) = &error {
                    log(e);
                    break;
                }
            }
            *state.lock().unwrap() = Install { now: None, error, done: true };
        });
        Ok(())
    }
}

// ------------------------------------------------------------------- the real Io

struct RealIo {
    vk: VirtualKeyboard,
    hypr: hypr::Hyprland,
    hold: Option<Hold>,
}

impl Io for RealIo {
    fn tap(&mut self, k: Key) {
        self.vk.tap(k);
    }
    fn active_layout(&mut self) -> usize {
        self.hypr.active_index()
    }
    fn set_layout(&mut self, index: usize) {
        self.hypr.set_layout(index);
    }
    fn sleep_ms(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
        if let Some(h) = &mut self.hold {
            h.drain();
        }
    }
    fn primary_selection(&mut self) -> Option<String> {
        self.hypr.primary_selection()
    }
    fn type_text(&mut self, text: &str) {
        self.hypr.type_text(text);
    }
}

// ------------------------------------------------------------------- daemon

fn load_exceptions() -> HashSet<String> {
    std::fs::read_to_string(config::exceptions_path())
        .unwrap_or_default()
        .split_whitespace()
        .map(|w| w.to_lowercase())
        .collect()
}

fn append_exceptions(words: &[String]) {
    if words.is_empty() {
        return;
    }
    let _ = std::fs::create_dir_all(config::state_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(config::exceptions_path()) {
        for w in words {
            let _ = writeln!(f, "{w}");
        }
    }
}

struct Client {
    stream: UnixStream,
    buf: Vec<u8>,
    watch: bool,
}

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

fn run(cfg_path: PathBuf) -> Result<(), String> {
    let sock = socket_path();
    if UnixStream::connect(&sock).is_ok() {
        return Err("already running".into());
    }
    let mut engine = Engine::new(config::load(&cfg_path)?, load_exceptions());
    let hypr = hypr::Hyprland::new();
    let idx = hypr.active_index(); // before our keyboard appears: it starts in the first layout and becomes the main one
    let vk = VirtualKeyboard::create().map_err(|e| format!("/dev/uinput: {e} (see: mislay check)"))?;
    let mut io = RealIo { vk, hypr, hold: None };
    reload(&mut engine, &io);
    engine.set_layout(&mut io, idx);
    engine.window_changed(&io.hypr.active_class());

    unsafe {
        libc::signal(libc::SIGTERM, on_signal as *const () as usize);
        libc::signal(libc::SIGINT, on_signal as *const () as usize);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }

    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock).map_err(|e| format!("{}: {e}", sock.display()))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;

    let mut installer = Installer::default();
    let mut devices: HashMap<String, Device> = HashMap::new();
    let mut events = io.hypr.events().map(hypr::EventReader::new);
    let mut clients: Vec<Client> = Vec::new();
    let mut last_scan = Instant::now() - Duration::from_secs(10);
    let mut watcher = input::Watcher::new();
    let mut rescan = false; // something changed: do not wait for the regular scan
    let mut started = false;
    // Hyprland gives a reconnected keyboard the first layout; bring back the one in use before.
    let mut lost_layout: Option<usize> = None;
    let mut restore_at: Option<Instant> = None;
    let mut last_status = String::new();

    let names: Vec<&str> = engine.layouts.iter().map(|l| l.name.as_str()).collect();
    let mut langs: Vec<&String> = engine.langs.keys().collect();
    langs.sort();
    log(&format!("running: layouts {names:?}, languages {langs:?}, hotkey {}", engine.cfg.hotkey));

    while !STOP.load(Ordering::Relaxed) {
        let regular = last_scan.elapsed() > Duration::from_secs(3);
        if regular || rescan {
            rescan = false;
            for (path, kind) in input::find_devices() {
                if !devices.contains_key(&path) {
                    match Device::open(&path, kind) {
                        Ok(d) => {
                            vlog(&format!("listening to {kind:?} {path}"));
                            devices.insert(path, d);
                            if started && kind == Kind::Keyboard {
                                engine.keyboards_changed();
                                if lost_layout.is_some() {
                                    restore_at = Some(Instant::now() + Duration::from_millis(RESTORE_LAYOUT_MS));
                                }
                            }
                        }
                        // a new device belongs to root until udev gets to it; that wakes us again
                        Err(e) if !regular => vlog(&format!("cannot open {path} yet: {e}")),
                        Err(e) => log(&format!("cannot open {path}: {e}")),
                    }
                }
            }
            if events.is_none() {
                events = io.hypr.events().map(hypr::EventReader::new);
            }
            started = true;
            last_scan = Instant::now();
        }
        if restore_at.is_some_and(|t| Instant::now() >= t) {
            restore_at = None;
            if let Some(idx) = lost_layout.take() {
                engine.set_layout(&mut io, idx);
            }
        }

        // poll
        let mut fds: Vec<libc::pollfd> = Vec::new();
        let mut tags: Vec<(u8, String)> = Vec::new(); // 0 device, 1 hypr, 2 listener, 3 client, 4 /dev/input
        for (path, d) in &devices {
            fds.push(libc::pollfd { fd: d.file.as_raw_fd(), events: libc::POLLIN, revents: 0 });
            tags.push((0, path.clone()));
        }
        if let Some(ev) = &events {
            fds.push(libc::pollfd { fd: ev.stream.as_raw_fd(), events: libc::POLLIN, revents: 0 });
            tags.push((1, String::new()));
        }
        fds.push(libc::pollfd { fd: listener.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        tags.push((2, String::new()));
        if let Some(w) = &watcher {
            fds.push(libc::pollfd { fd: w.file.as_raw_fd(), events: libc::POLLIN, revents: 0 });
            tags.push((4, String::new()));
        }
        for (i, c) in clients.iter().enumerate() {
            fds.push(libc::pollfd { fd: c.stream.as_raw_fd() as RawFd, events: libc::POLLIN, revents: 0 });
            tags.push((3, i.to_string()));
        }
        let mut timeout = if installer.active() { 300 } else { 2000 };
        if let Some(t) = restore_at {
            timeout = timeout.min(t.saturating_duration_since(Instant::now()).as_millis() as i32 + 1);
        }
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) };
        if n < 0 {
            continue; // EINTR: check STOP
        }
        let mut drop_clients = Vec::new();
        for (pfd, (tag, id)) in fds.iter().zip(&tags) {
            if pfd.revents == 0 {
                continue;
            }
            match tag {
                0 => {
                    let Some(dev) = devices.get_mut(id) else { continue };
                    match dev.read_keys() {
                        Ok(keys) => {
                            if dev.kind == Kind::Keyboard && !keys.is_empty() && restore_at.is_none() {
                                lost_layout = None; // typing goes on elsewhere, with a layout of its own
                            }
                            feed(&mut engine, &mut io, dev.kind, keys);
                        }
                        Err(_) => {
                            vlog(&format!("device {id} is gone"));
                            if dev.kind == Kind::Keyboard {
                                lost_layout = Some(engine.last_layout);
                                restore_at = None;
                                engine.keyboards_changed();
                            }
                            devices.remove(id);
                            rescan = true; // it may be back under the same name already
                        }
                    }
                }
                1 => {
                    let Some(ev) = events.as_mut() else { continue };
                    match ev.read() {
                        Some(list) => {
                            for e in list {
                                match e {
                                    hypr::Event::ActiveWindow(cls) => engine.window_changed(&cls),
                                    hypr::Event::LayoutChanged => engine.layout_changed(),
                                    hypr::Event::ConfigReloaded => reload(&mut engine, &io),
                                }
                            }
                        }
                        None => events = None,
                    }
                }
                2 => {
                    while let Ok((s, _)) = listener.accept() {
                        let _ = s.set_nonblocking(true);
                        clients.push(Client { stream: s, buf: Vec::new(), watch: false });
                    }
                }
                4 => {
                    if let Some(w) = &mut watcher {
                        w.drain();
                    }
                    rescan = true;
                }
                _ => {
                    let i: usize = id.parse().unwrap();
                    if !handle_client(&mut clients[i], &mut engine, &mut io, &cfg_path, &mut installer) {
                        drop_clients.push(i);
                    }
                }
            }
        }
        for i in drop_clients.into_iter().rev() {
            clients.remove(i);
        }

        engine.end_pause();

        if engine.has_ready() {
            run_held(&mut engine, &mut io, &mut devices);
        }

        if installer.finished() {
            reload(&mut engine, &io);
        }

        let new = std::mem::take(&mut engine.new_exceptions);
        if !new.is_empty() {
            vlog(&format!("exceptions added: {}", new.len()));
        }
        append_exceptions(&new);

        // tell watchers about changes
        if clients.iter().any(|c| c.watch) {
            let s = status(&mut engine, &mut io, &installer).to_string();
            if s != last_status {
                clients.retain_mut(|c| !c.watch || writeln!(c.stream, "{s}").is_ok());
                last_status = s;
            }
        }
    }
    let _ = std::fs::remove_file(&sock);
    log("stopped");
    Ok(())
}

fn feed(engine: &mut Engine, io: &mut RealIo, kind: Kind, keys: Vec<(u16, i32)>) {
    for (code, value) in keys {
        if kind == Kind::Keyboard {
            engine.on_key(io, code, value);
        } else {
            engine.on_pointer(code, value);
        }
    }
}

/// Run a correction with keystrokes held back: they reach the application right after it.
fn run_held(engine: &mut Engine, io: &mut RealIo, devices: &mut HashMap<String, Device>) {
    let Some(mut hold) = Hold::begin(devices.values().filter(|d| d.kind == Kind::Keyboard)) else {
        engine.cancel_ready();
        return;
    };
    // whatever reached the screen before the grab must be in the buffer too
    for dev in devices.values_mut() {
        if let Ok(keys) = dev.read_keys() {
            feed(engine, io, dev.kind, keys);
        }
    }
    hold.track();
    io.hold = Some(hold);
    if engine.has_ready() {
        io.sleep_ms(8); // let the compositor finish the last real keystrokes
        engine.run_ready(io);
        io.sleep_ms(5);
    }
    if !io.hold.take().map_or(true, |h| h.end()) {
        log("the correction took too long, the keyboard was released");
    }
}

fn status(engine: &mut Engine, io: &mut RealIo, installer: &Installer) -> serde_json::Value {
    let idx = engine.current_layout(io);
    let install = installer.state.lock().unwrap();
    let mut seen = HashSet::new();
    let languages: Vec<serde_json::Value> = engine
        .layouts
        .iter()
        .filter(|l| seen.insert(l.lang.clone().unwrap_or(l.name.clone())))
        .map(|l| {
            let info = l.lang.as_deref().and_then(lang::find);
            serde_json::json!({
                "layout": l.name,
                "code": info.map(|i| &i.code), // null: no language for this layout yet
                "name": info.map_or(&l.name, |i| &i.name),
                "installed": info.map_or(false, |i| engine.langs.contains_key(&i.code)),
                "download_mb": info.map(|i| (i.download_size() as f64 / 1e5).round() / 10.0),
            })
        })
        .collect();
    serde_json::json!({
        "ok": true,
        "paused": engine.paused,
        "layout": engine.layouts.get(idx).map_or("", |l| &l.name),
        "auto": engine.cfg.auto,
        "spellcheck": engine.cfg.spellcheck,
        "short_words": engine.cfg.short_words,
        "caution": engine.cfg.caution,
        "hotkey": engine.cfg.hotkey,
        "ui_language": engine.cfg.ui_language,
        "paused_until": engine.paused_until.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()),
        "app": engine.app,
        "app_enabled": engine.app_enabled(&engine.app),
        "app_locked": engine.cfg.exclude_classes.contains(&engine.app.to_lowercase()), // only config.toml decides
        "exception_list": engine.exception_list().into_iter().take(50).map(|(word, text)| serde_json::json!({"word": word, "text": text})).collect::<Vec<_>>(),
        "window": engine.window_class,
        "window_excluded": engine.excluded(),
        "history": engine.history,
        "exceptions": engine.exceptions.len(),
        "languages": languages,
        "installing": install.now.as_ref().map(|(code, step)| serde_json::json!({"code": code, "step": step})),
        "install_error": install.error,
    })
}

/// false: close this client.
fn handle_client(c: &mut Client, engine: &mut Engine, io: &mut RealIo, cfg_path: &PathBuf, installer: &mut Installer) -> bool {
    let mut tmp = [0u8; 4096];
    loop {
        match c.stream.read(&mut tmp) {
            Ok(0) => return false,
            Ok(n) => c.buf.extend_from_slice(&tmp[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(_) => return false,
        }
    }
    while let Some(pos) = c.buf.iter().position(|b| *b == b'\n') {
        let line: Vec<u8> = c.buf.drain(..=pos).collect();
        let line = String::from_utf8_lossy(&line).trim().to_string();
        let parts: Vec<&str> = line.split_whitespace().collect();
        let mut extra = None; // a reply other than the state
        let result: Result<(), String> = match parts.as_slice() {
            ["status"] => Ok(()),
            ["watch"] => {
                c.watch = true;
                Ok(())
            }
            ["pause"] => Ok(engine.pause(true, None)),
            ["pause", minutes] => match minutes.parse::<u64>() {
                Ok(m @ 1..=1440) => Ok(engine.pause(true, Some(Duration::from_secs(m * 60)))),
                _ => Err("pause: minutes, from 1 to 1440".into()),
            },
            ["resume"] => Ok(engine.pause(false, None)),
            ["toggle"] => Ok(engine.pause(!engine.paused, None)),
            ["app", state @ ("on" | "off"), class @ ..] => {
                let class = if class.is_empty() { engine.app.clone() } else { class.join(" ") };
                let on = *state == "on";
                if class.is_empty() {
                    Err("no program is active".into())
                } else {
                    config::save_app(&class, (on != engine.app_default(&class)).then_some(on))
                        .and_then(|_| config::load(cfg_path))
                        .map(|cfg| engine.set_config(cfg))
                }
            }
            ["set", key, value] => config::save_override(key, value).and_then(|_| config::load(cfg_path)).map(|cfg| engine.set_config(cfg)),
            ["reload"] => config::load(cfg_path).map(|cfg| {
                engine.set_config(cfg);
                engine.langs.clear();
                reload(engine, io);
            }),
            ["never", id] => match id.parse().map_or(false, |i| engine.never_again(i)) {
                true => Ok(()),
                false => Err("no such entry".into()),
            },
            ["install", codes @ ..] => installer.start(codes.iter().map(|c| c.to_string()).collect()),
            ["uninstall", code] => lang::remove(code).map(|_| reload(engine, io)),
            ["exceptions"] => {
                let mut v: Vec<&String> = engine.exceptions.iter().collect();
                v.sort();
                extra = Some(serde_json::json!({"ok": true, "exceptions": v}));
                Ok(())
            }
            ["forget", word] => {
                let w = word.to_lowercase();
                engine.exceptions.remove(&w);
                let rest: Vec<String> = load_exceptions().into_iter().filter(|x| *x != w).collect();
                std::fs::write(config::exceptions_path(), rest.join("\n") + "\n").map_err(|e| e.to_string())
            }
            _ => Err(format!("unknown command {line:?}")),
        };
        let reply = match result {
            Ok(()) => extra.unwrap_or_else(|| status(engine, io, installer)),
            Err(e) => serde_json::json!({"ok": false, "error": e}),
        };
        if writeln!(c.stream, "{reply}").is_err() {
            return false;
        }
    }
    true
}

// ------------------------------------------------------------------- client

fn ctl_client(args: &[String]) -> i32 {
    if args.is_empty() {
        println!("{USAGE}");
        return 2;
    }
    let Ok(mut s) = UnixStream::connect(socket_path()) else {
        eprintln!("mislay is not running");
        return 1;
    };
    if writeln!(s, "{}", args.join(" ")).is_err() {
        return 1;
    }
    let watch = args[0] == "watch";
    let reader = BufReader::new(s);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        println!("{line}");
        let _ = std::io::stdout().flush();
        if !watch {
            let ok = serde_json::from_str::<serde_json::Value>(&line).ok().and_then(|v| v["ok"].as_bool()).unwrap_or(false);
            if !ok {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                    eprintln!("{}", v["error"].as_str().unwrap_or(""));
                }
            }
            return if ok { 0 } else { 1 };
        }
    }
    0
}

// ------------------------------------------------------------------- check

fn check() -> i32 {
    let mut ok = true;
    let mut line = |good: bool, what: String, hint: &str| {
        println!("{} {what}{}", if good { "ok  " } else { "FAIL" }, if good || hint.is_empty() { String::new() } else { format!(": {hint}") });
        ok &= good;
    };
    let devs = input::find_devices();
    line(devs.iter().any(|d| d.1 == Kind::Keyboard), "keyboard found".into(), "");
    for (p, k) in &devs {
        let access = std::fs::OpenOptions::new().read(true).write(*k == Kind::Keyboard).open(p).is_ok();
        line(access, format!("{k:?} {p}"), "no access, add yourself to the \"input\" group and log in again");
    }
    let uinput = std::fs::OpenOptions::new().write(true).open("/dev/uinput");
    line(uinput.is_ok(), "/dev/uinput".into(), "no access, install the udev rule and load the uinput module");
    let h = hypr::Hyprland::new();
    let layouts = h.layouts();
    line(h.events().is_some() && !layouts.is_empty(), "Hyprland".into(), "not reachable");
    match config::load(&config::config_path()) {
        Ok(cfg) => {
            line(true, "config".into(), "");
            for (l, v) in &layouts {
                line(Layout::new(l, v, None).is_some(), format!("layout {l} {v}"), "unknown to XKB");
                match layout_lang(&cfg, l) {
                    Some(code) => line(lang::installed_dir(&code).is_some(), format!("language {code}"), &format!("run: mislay lang add {code}")),
                    None => println!("--   layout {l}: no language yet, only manual conversion"),
                }
            }
        }
        Err(e) => line(false, "config".into(), &e),
    }
    for tool in ["curl", "sha256sum", "wl-paste", "wtype"] {
        let found = std::env::var_os("PATH").map_or(false, |p| std::env::split_paths(&p).any(|d| d.join(tool).exists()));
        line(found, tool.into(), "not found");
    }
    if ok { 0 } else { 1 }
}
