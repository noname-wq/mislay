//! Reading keyboards and mice (evdev), holding keystrokes back, and the virtual keyboard (uinput).

use crate::keymap::{is_chord_mod, is_shift, is_typing_key, Key, KEY_BACKSPACE, KEY_LEFTSHIFT, KEY_RIGHTALT};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::{AsRawFd, FromRawFd};

pub const VIRTUAL_NAME: &str = "mislay virtual keyboard";
const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EVENT_SIZE: usize = std::mem::size_of::<libc::input_event>();

const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
const UI_DEV_SETUP: libc::c_ulong = 0x405C_5503;
const UI_DEV_CREATE: libc::c_ulong = 0x5501;
const UI_DEV_DESTROY: libc::c_ulong = 0x5502;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Keyboard,
    Mouse,
}

pub struct Device {
    pub kind: Kind,
    pub file: File,
    /// Present if the device is writable, i.e. its keystrokes can be held back. A separate descriptor
    /// used only to query state: EVIOCGKEY drops unread key events from the queue of whoever asks.
    pub probe: Option<File>,
}

/// Find keyboards (kbd handler and autorepeat) and mice in /proc/bus/input/devices.
pub fn find_devices() -> Vec<(String, Kind)> {
    let text = std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default();
    let mut out = Vec::new();
    for block in text.split("\n\n") {
        let (mut name, mut handlers, mut ev) = ("", Vec::new(), 0u64);
        for line in block.lines() {
            if let Some(v) = line.strip_prefix("N: Name=") {
                name = v.trim().trim_matches('"');
            } else if let Some(v) = line.strip_prefix("H: Handlers=") {
                handlers = v.split_whitespace().collect();
            } else if let Some(v) = line.strip_prefix("B: EV=") {
                ev = u64::from_str_radix(v.trim(), 16).unwrap_or(0);
            }
        }
        let Some(event) = handlers.iter().find(|h| h.starts_with("event")) else { continue };
        if name == VIRTUAL_NAME {
            continue;
        }
        let path = format!("/dev/input/{event}");
        if handlers.contains(&"kbd") && ev & (1 << 0x14) != 0 && ev & (1 << EV_KEY) != 0 {
            out.push((path, Kind::Keyboard));
        } else if handlers.iter().any(|h| h.starts_with("mouse")) {
            out.push((path, Kind::Mouse));
        }
    }
    out
}

impl Device {
    pub fn open(path: &str, kind: Kind) -> std::io::Result<Device> {
        let open = |write: bool| OpenOptions::new().read(true).write(write).custom_flags(libc::O_NONBLOCK).open(path);
        if kind == Kind::Keyboard {
            if let (Ok(file), Ok(probe)) = (open(true), open(false)) {
                return Ok(Device { kind, file, probe: Some(probe) });
            }
        }
        Ok(Device { kind, file: open(false)?, probe: None })
    }

    /// Read all waiting key events as (code, value). Err: the device is gone.
    pub fn read_keys(&mut self) -> std::io::Result<Vec<(u16, i32)>> {
        read_keys(&self.file)
    }
}

/// Wakes the daemon when something in /dev/input appears or gets its permissions from udev.
pub struct Watcher {
    pub file: File,
}

impl Watcher {
    pub fn new() -> Option<Watcher> {
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let dir = c"/dev/input";
        (unsafe { libc::inotify_add_watch(fd, dir.as_ptr(), libc::IN_CREATE | libc::IN_ATTRIB) } >= 0).then_some(Watcher { file })
    }

    pub fn drain(&mut self) {
        let mut buf = [0u8; 4096];
        while matches!(self.file.read(&mut buf), Ok(n) if n > 0) {}
    }
}

fn read_keys(mut file: &File) -> std::io::Result<Vec<(u16, i32)>> {
    let mut buf = [0u8; EVENT_SIZE * 64];
    let mut out = Vec::new();
    loop {
        match file.read(&mut buf) {
            Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                for chunk in buf[..n].chunks_exact(EVENT_SIZE) {
                    let ev: libc::input_event = unsafe { std::ptr::read_unaligned(chunk.as_ptr() as *const _) };
                    if ev.type_ == EV_KEY {
                        out.push((ev.code, ev.value));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(out),
            Err(e) => return Err(e),
        }
    }
}

/// Write key events to a device, each in its own frame.
fn write_keys(mut file: &File, keys: &[(u16, i32)]) {
    let mk = |type_: u16, code: u16, value: i32| libc::input_event { time: libc::timeval { tv_sec: 0, tv_usec: 0 }, type_, code, value };
    let evs: Vec<libc::input_event> = keys.iter().flat_map(|(c, v)| [mk(EV_KEY, *c, *v), mk(EV_SYN, 0, 0)]).collect();
    if !evs.is_empty() {
        let bytes = unsafe { std::slice::from_raw_parts(evs.as_ptr() as *const u8, evs.len() * EVENT_SIZE) };
        let _ = file.write_all(bytes);
    }
}

// ------------------------------------------------------------------- holding keystrokes

const EVIOCGRAB: libc::c_ulong = 0x4004_4590;
const EVIOCGKEY: libc::c_ulong = 0x8060_4518; // 96 bytes: KEY_MAX / 8
/// If a correction hangs (say, hyprctl does not answer), the keyboard is released anyway.
const HOLD_MAX_MS: u64 = 3000;

fn grab(file: &File, on: bool) -> bool {
    unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGRAB, on as libc::c_ulong) == 0 }
}

fn keys_down(file: &File) -> Vec<u16> {
    let mut bits = [0u8; 96];
    if unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGKEY, bits.as_mut_ptr()) } < 0 {
        return Vec::new();
    }
    (0..768u16).filter(|c| bits[(c / 8) as usize] & (1 << (c % 8)) != 0).collect()
}

/// Keys that must be down again after the correction (Shift, mouse buttons).
fn is_restored(code: u16) -> bool {
    is_shift(code) || (0x100..0x160).contains(&code)
}

struct Held {
    file: File,
    probe: File,
    /// Down at the start.
    down: Vec<u16>,
    /// Letters among them whose repeated press (our own) is still to be skipped in the queue.
    skip: Vec<u16>,
    queue: Vec<(u16, i32)>,
}

/// While a Hold is alive, keystrokes do not reach applications but wait in a queue.
/// `end` replays them from the same keyboard, so we and the applications see ordinary typing.
///
/// Keys down at the start are released for applications; otherwise Shift would spoil the correction
/// and Firefox would lose a letter we type while it is "already pressed". Their state in the kernel
/// is put back after the grab so that it matches the real keyboard.
pub struct Hold {
    devs: Vec<Held>,
    stop: std::sync::mpsc::Sender<()>,
    guard: Option<std::thread::JoinHandle<bool>>,
}

impl Hold {
    /// None: Ctrl, Alt or Super is down. The user is pressing a shortcut, so stay out of the way.
    pub fn begin<'a>(devices: impl Iterator<Item = &'a Device>) -> Option<Hold> {
        let list: Vec<(&File, &File, Vec<u16>)> = devices.filter_map(|d| d.probe.as_ref().map(|p| (&d.file, p, keys_down(p)))).collect();
        if list.iter().any(|(_, _, down)| down.iter().any(|c| is_chord_mod(*c))) {
            return None;
        }
        let mut devs = Vec::new();
        let mut guard_files = Vec::new();
        for (f, p, down) in list {
            let (Ok(file), Ok(copy), Ok(probe)) = (f.try_clone(), f.try_clone(), p.try_clone()) else { continue };
            write_keys(&file, &down.iter().map(|c| (*c, 0)).collect::<Vec<_>>());
            if grab(&file, true) {
                guard_files.push(copy);
                let skip = down.iter().copied().filter(|c| !is_restored(*c)).collect();
                devs.push(Held { file, probe, down, skip, queue: Vec::new() });
            } else {
                write_keys(&file, &down.iter().filter(|c| is_restored(**c)).map(|c| (*c, 1)).collect::<Vec<_>>());
            }
        }
        let (stop, rx) = std::sync::mpsc::channel::<()>();
        let guard = std::thread::spawn(move || {
            let fired = rx.recv_timeout(std::time::Duration::from_millis(HOLD_MAX_MS)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout);
            if fired {
                for f in &guard_files {
                    grab(f, false);
                }
            }
            fired
        });
        Some(Hold { devs, stop, guard: Some(guard) })
    }

    /// Call once everything that arrived before the grab has been read.
    pub fn track(&mut self) {
        for d in &self.devs {
            write_keys(&d.file, &d.down.iter().map(|c| (*c, 1)).collect::<Vec<_>>());
        }
    }

    /// Move new keystrokes to the queue; the kernel buffer is small, so do it regularly.
    pub fn drain(&mut self) {
        for d in &mut self.devs {
            for (code, value) in read_keys(&d.file).unwrap_or_default() {
                if value == 1 {
                    if let Some(i) = d.skip.iter().position(|c| *c == code) {
                        d.skip.remove(i);
                        continue;
                    }
                }
                if value != 2 {
                    d.queue.push((code, value));
                }
            }
        }
    }

    /// Release the keyboards and replay the queue. false: the safety timer has already done it.
    pub fn end(mut self) -> bool {
        self.release()
    }

    fn release(&mut self) -> bool {
        let Some(guard) = self.guard.take() else { return true };
        let _ = self.stop.send(());
        if guard.join().unwrap_or(true) {
            return false;
        }
        self.drain();
        for d in &mut self.devs {
            // a letter held since before the correction is already typed: do not press it again
            let stay = |c: &u16, q: &[(u16, i32)]| d.down.contains(c) && !is_restored(*c) && !q.contains(&(*c, 0));
            let up: Vec<(u16, i32)> = keys_down(&d.probe).into_iter().filter(|c| !stay(c, &d.queue)).map(|c| (c, 0)).collect();
            write_keys(&d.file, &up); // only we see this
            grab(&d.file, false);
            for ev in read_keys(&d.file).unwrap_or_default() {
                if ev.1 != 2 && !up.contains(&ev) {
                    d.queue.push(ev);
                }
            }
            for part in d.queue.chunks(10) {
                write_keys(&d.file, part);
                if d.queue.len() > 10 {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
        }
        true
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.release();
    }
}

pub struct VirtualKeyboard {
    file: File,
}

#[repr(C)]
struct UinputSetup {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
    name: [u8; 80],
    ff_effects_max: u32,
}

impl VirtualKeyboard {
    pub fn create() -> std::io::Result<VirtualKeyboard> {
        let codes: Vec<u16> = (1..=255u16).filter(|c| is_typing_key(*c) || *c == KEY_BACKSPACE || *c == KEY_LEFTSHIFT || *c == KEY_RIGHTALT).collect();
        Self::with(VIRTUAL_NAME, &codes)
    }

    fn with(name: &str, codes: &[u16]) -> std::io::Result<VirtualKeyboard> {
        let file = OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open("/dev/uinput")?;
        let fd = file.as_raw_fd();
        let ioctl = |req: libc::c_ulong, arg: libc::c_ulong| -> std::io::Result<()> {
            if unsafe { libc::ioctl(fd, req, arg) } < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
        };
        ioctl(UI_SET_EVBIT, EV_KEY as _)?;
        ioctl(UI_SET_EVBIT, EV_SYN as _)?;
        for code in codes {
            ioctl(UI_SET_KEYBIT, *code as _)?;
        }
        let mut setup = UinputSetup { bustype: 0x06, vendor: 0x1209, product: 0x5055, version: 2, name: [0; 80], ff_effects_max: 0 };
        setup.name[..name.len()].copy_from_slice(name.as_bytes());
        if unsafe { libc::ioctl(fd, UI_DEV_SETUP, &setup as *const UinputSetup) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        ioctl(UI_DEV_CREATE, 0)?;
        std::thread::sleep(std::time::Duration::from_millis(300)); // let the compositor pick up the device
        Ok(VirtualKeyboard { file })
    }

    fn emit(&mut self, code: u16, value: i32) {
        write_keys(&self.file, &[(code, value)]);
    }

    pub fn tap(&mut self, k: Key) {
        if k.shift {
            self.emit(KEY_LEFTSHIFT, 1);
        }
        if k.altgr {
            self.emit(KEY_RIGHTALT, 1);
        }
        self.emit(k.code, 1);
        self.emit(k.code, 0);
        if k.altgr {
            self.emit(KEY_RIGHTALT, 0);
        }
        if k.shift {
            self.emit(KEY_LEFTSHIFT, 0);
        }
    }
}

impl Drop for VirtualKeyboard {
    fn drop(&mut self) {
        unsafe { libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY) };
    }
}

/// A stand-in physical keyboard for the hold test.
#[cfg(test)]
pub struct TestKeyboard {
    vk: VirtualKeyboard,
    pub path: String,
}

#[cfg(test)]
impl TestKeyboard {
    pub fn create(codes: &[u16]) -> TestKeyboard {
        let name = "mislay test keyboard";
        let vk = VirtualKeyboard::with(name, codes).unwrap();
        let text = std::fs::read_to_string("/proc/bus/input/devices").unwrap();
        let block = text.split("\n\n").find(|b| b.contains(name)).unwrap();
        let event = block.split_whitespace().map(|w| w.trim_start_matches("Handlers=")).find(|w| w.starts_with("event")).unwrap();
        TestKeyboard { vk, path: format!("/dev/input/{event}") }
    }
    pub fn send(&self, keys: &[(u16, i32)]) {
        write_keys(&self.vk.file, keys);
    }
}
