//! Hyprland: layouts through hyprctl, window and layout events through socket2.

use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Command;

pub struct Hyprland {
    env: Vec<(String, String)>,
    socket2: PathBuf,
}

impl Hyprland {
    pub fn new() -> Hyprland {
        let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{}", unsafe { libc::getuid() }));
        let runtime = PathBuf::from(runtime);
        let mut env = Vec::new();
        let mut sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default();
        if sig.is_empty() || !runtime.join("hypr").join(&sig).exists() {
            // the service may have started with a stale environment: take the newest instance
            let mut dirs: Vec<_> = std::fs::read_dir(runtime.join("hypr"))
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().join(".socket.sock").exists())
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.file_name().to_string_lossy().to_string())))
                .collect();
            dirs.sort();
            if let Some((_, s)) = dirs.pop() {
                sig = s;
                env.push(("HYPRLAND_INSTANCE_SIGNATURE".into(), sig.clone()));
            }
        }
        if std::env::var("WAYLAND_DISPLAY").map_or(true, |v| v.is_empty()) {
            if let Some(s) = (0..10).map(|i| format!("wayland-{i}")).find(|s| runtime.join(s).exists()) {
                env.push(("WAYLAND_DISPLAY".into(), s));
            }
        }
        Hyprland { env, socket2: runtime.join("hypr").join(&sig).join(".socket2.sock") }
    }

    fn cmd(&self, prog: &str) -> Command {
        let mut c = Command::new(prog);
        c.envs(self.env.iter().map(|(k, v)| (k, v)));
        c
    }

    fn ctl(&self, args: &[&str]) -> String {
        self.cmd("hyprctl")
            .args(args)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    }

    fn option(&self, name: &str) -> String {
        let v: serde_json::Value = serde_json::from_str(&self.ctl(&["-j", "getoption", name])).unwrap_or_default();
        v["str"].as_str().filter(|s| *s != "[[EMPTY]]").unwrap_or("").to_string()
    }

    /// (layout, variant) in index order.
    pub fn layouts(&self) -> Vec<(String, String)> {
        let variants = self.option("input:kb_variant");
        let mut variants = variants.split(',');
        self.option("input:kb_layout")
            .split(',')
            .map(|l| (l.trim().to_string(), variants.next().unwrap_or("").trim().to_string()))
            .filter(|(l, _)| !l.is_empty())
            .collect()
    }

    pub fn repeat_delay(&self) -> Option<u64> {
        let v: serde_json::Value = serde_json::from_str(&self.ctl(&["-j", "getoption", "input:repeat_delay"])).ok()?;
        v["int"].as_u64()
    }

    pub fn active_index(&self) -> usize {
        let v: serde_json::Value = serde_json::from_str(&self.ctl(&["-j", "devices"])).unwrap_or_default();
        let kbs = v["keyboards"].as_array().cloned().unwrap_or_default();
        let main = kbs.iter().find(|k| k["main"].as_bool() == Some(true)).or(kbs.first());
        main.and_then(|k| k["active_layout_index"].as_u64()).unwrap_or(0) as usize
    }

    pub fn set_layout(&self, index: usize) {
        // "all", or the virtual keyboard may stay on another index
        let _ = self.ctl(&["switchxkblayout", "all", &index.to_string()]);
    }

    pub fn active_class(&self) -> String {
        let v: serde_json::Value = serde_json::from_str(&self.ctl(&["-j", "activewindow"])).unwrap_or_default();
        v["class"].as_str().unwrap_or("").to_string()
    }

    pub fn events(&self) -> Option<UnixStream> {
        let s = UnixStream::connect(&self.socket2).ok()?;
        s.set_nonblocking(true).ok()?;
        Some(s)
    }

    pub fn primary_selection(&self) -> Option<String> {
        let o = self.cmd("wl-paste").args(["-p", "-n"]).output().ok()?;
        Some(String::from_utf8_lossy(&o.stdout).into_owned())
    }

    pub fn type_text(&self, text: &str) {
        let _ = self.cmd("wtype").args(["--", text]).status();
    }
}

/// The Hyprland events we care about.
pub enum Event {
    /// Another window is active now (its class); not sent when only the title changes.
    ActiveWindow(String),
    LayoutChanged,
    ConfigReloaded,
}

pub struct EventReader {
    pub stream: UnixStream,
    buf: Vec<u8>,
    /// From "activewindow"; the "activewindowv2" that follows tells which window it is.
    class: String,
    /// (address, class) of the active window, once known.
    window: Option<(String, String)>,
}

impl EventReader {
    pub fn new(stream: UnixStream) -> EventReader {
        EventReader { stream, buf: Vec::new(), class: String::new(), window: None }
    }

    /// None: the socket was closed (Hyprland restarted).
    pub fn read(&mut self) -> Option<Vec<Event>> {
        let mut tmp = [0u8; 65536];
        loop {
            match self.stream.read(&mut tmp) {
                Ok(0) => return None,
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => return None,
            }
        }
        let mut out = Vec::new();
        while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
            let (ev, payload) = line.split_once(">>").unwrap_or((&line, ""));
            match ev {
                "activewindow" => self.class = payload.split(',').next().unwrap_or("").to_string(),
                // Hyprland repeats this pair whenever the title of the active window changes, which
                // browsers and chats do all the time, also in the middle of a word
                "activewindowv2" => {
                    let window = Some((payload.to_string(), self.class.clone()));
                    if self.window != window {
                        self.window = window;
                        out.push(Event::ActiveWindow(self.class.clone()));
                    }
                }
                "activelayout" => out.push(Event::LayoutChanged),
                "configreloaded" => out.push(Event::ConfigReloaded),
                _ => {}
            }
        }
        Some(out)
    }
}
