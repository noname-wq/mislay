//! Typing scenarios with a simulated keyboard and text field.
//! They need language packs: mislay lang add en uk el pl (or MISLAY_DATA pointing to them).

use crate::config::Config;
use crate::engine::{Engine, Io};
use crate::keymap::*;
use std::collections::HashSet;
use std::rc::Rc;

/// The text field: remembers keys with their layouts, shows what they produce.
struct Mock {
    layouts: Vec<Layout>,
    done: String,
    keys: Vec<Key>,
    idx: usize,
    /// the virtual keyboard has its own layout until `set_layout`
    synced: bool,
    selection: String,
}

impl Mock {
    fn commit(&mut self) {
        if !self.keys.last().map_or(false, |k| self.layouts[self.idx].is_dead(*k)) {
            self.done += &self.layouts[self.idx].render(&std::mem::take(&mut self.keys));
        }
    }
}

impl Io for Mock {
    fn tap(&mut self, k: Key) {
        if k.code == KEY_BACKSPACE {
            self.done.pop();
        } else {
            self.keys.push(k);
            self.commit();
        }
    }
    fn active_layout(&mut self) -> usize {
        self.idx
    }
    fn set_layout(&mut self, i: usize) {
        self.idx = i;
        self.synced = true;
    }
    fn sleep_ms(&mut self, _: u64) {}
    fn primary_selection(&mut self) -> Option<String> {
        Some(self.selection.clone())
    }
    fn type_text(&mut self, t: &str) {
        self.done += t;
    }
}

struct T {
    e: Engine,
    io: Mock,
}

impl T {
    /// Layouts as (XKB name, language); typing starts in the first one.
    fn with(layouts: &[(&str, &str)]) -> T {
        let make = || layouts.iter().map(|(l, c)| Layout::new(l, "", Some(c.to_string())).unwrap()).collect::<Vec<_>>();
        let mut e = Engine::new(Config { type_delay_ms: 0, layout_switch_delay_ms: 0, ..Config::default() }, HashSet::new());
        for (_, c) in layouts {
            e.langs.insert(c.to_string(), Rc::new(crate::lang::load(c).unwrap()));
        }
        e.set_layouts(make());
        T { e, io: Mock { layouts: make(), done: String::new(), keys: Vec::new(), idx: 0, synced: false, selection: String::new() } }
    }
    fn new(start: usize) -> T {
        let mut t = T::with(&[("us", "en"), ("ua", "uk")]);
        t.restart(start);
        t
    }
    fn restart(&mut self, start: usize) {
        self.e.reset();
        self.io.done.clear();
        self.io.idx = start;
        self.io.synced = false;
        self.e.layout_changed();
    }
    fn key(&mut self, code: u16, value: i32) {
        self.e.on_key(&mut self.io, code, value);
        self.e.run_ready(&mut self.io);
    }
    /// Press the keys that would type `text` in the layout `meant`.
    fn typ(&mut self, meant: usize, text: &str) {
        for k in self.io.layouts[meant].keys_for(text).unwrap() {
            let mods = [(k.shift, KEY_LEFTSHIFT), (k.altgr, KEY_RIGHTALT)];
            for (_, m) in mods.iter().filter(|m| m.0) {
                self.key(*m, 1);
            }
            self.io.tap(k); // the physical key reaches the application
            self.key(k.code, 1);
            self.key(k.code, 0);
            for (_, m) in mods.iter().filter(|m| m.0) {
                self.key(*m, 0);
            }
        }
    }
    fn hotkey(&mut self) {
        self.key(KEY_RIGHTCTRL, 1);
        self.key(KEY_RIGHTCTRL, 0);
    }
    /// (starting layout, keys as typed in that layout, expected text)
    fn check(&mut self, cases: &[(usize, &str, &str)]) {
        for (start, typed, want) in cases {
            self.restart(*start);
            // after a switch the same hands keep typing the same physical keys
            self.typ(*start, typed);
            assert_eq!(self.io.done, *want, "typed {typed:?}");
            assert!(self.io.synced || typed == want, "typed with an unsynchronised keyboard: {typed:?}");
        }
    }
}

#[test]
fn layout_switch_and_sentences() {
    T::new(0).check(&[
        (0, "Ghbdsn cdsn ", "Привіт світ "),
        (1, "руддщ цщкдв ", "hello world "),
        (0, "hello src git ok ", "hello src git ok "),
        (0, "z yt pyf. ", "я не знаю "),
        (0, "Hello. z yt pyf. ", "Hello. я не знаю "),
        (0, "go to ghbdsn ", "go to привіт "),
        (0, "it is ntrcn ", "it is текст "),
        (0, "d vtyt ' ", "в мене є "),
        (0, "I am ready ", "I am ready "),
    ]);
}

/// Letters on punctuation keys, punctuation on digit keys, very common words.
#[test]
fn punctuation_and_common_words() {
    T::new(0).check(&[
        (0, ",ed ", "був "),
        (0, "zroj ", "якщо "),
        (0, "oj, ", "щоб "),
        (0, "ghbdsn/ ", "привіт. "),
        (0, "ghbdsn! ", "привіт! "),
        (0, "cghfdb& ", "справи? "),
        (1, "еру ", "the "),
        (0, "usr/ /home/user and/or foo@bar.com 100% $HOME C++ ", "usr/ /home/user and/or foo@bar.com 100% $HOME C++ "),
        (0, "my_var camelCase x=1 R&D AT&T #tag -rf --force ", "my_var camelCase x=1 R&D AT&T #tag -rf --force "),
    ]);
}

#[test]
fn undo_and_exception() {
    let mut t = T::new(0);
    t.typ(0, "z yt pyf ");
    assert_eq!(t.io.done, "я не зна ");
    t.hotkey();
    assert_eq!(t.io.done, "z yt pyf ");
    assert_eq!(t.io.idx, 0);
    assert!(t.e.exceptions.contains("pyf"));
    t.check(&[(0, "pyf ", "pyf ")]);
}

#[test]
fn manual_hotkey_toggles() {
    let mut t = T::new(0);
    t.e.paused = true; // manual only
    t.typ(0, "Ghbdsn");
    t.hotkey();
    assert_eq!(t.io.done, "Привіт");
    t.hotkey();
    assert_eq!(t.io.done, "Ghbdsn");
}

#[test]
fn chord_does_not_trigger() {
    let mut t = T::new(0);
    t.e.paused = true;
    t.typ(0, "ghbdsn");
    for (c, v) in [(KEY_RIGHTCTRL, 1), (46, 1), (46, 0), (KEY_RIGHTCTRL, 0)] {
        t.key(c, v);
    }
    assert_eq!(t.io.done, "ghbdsn");
}

#[test]
fn typos() {
    T::new(1).check(&[
        (1, "декулька людей ", "декілька людей "),
        (1, "вигілдати ", "виглядати "),
        (1, "сьогодін гарна погода ", "сьогодні гарна погода "),
        (1, "Привт, як справи? ", "Привіт, як справи? "),
        (1, "кринж вайб донат коміт ", "кринж вайб донат коміт "),
        (0, "the wether todya ", "the wether today "),
        (0, "systemd async ", "systemd async "),
    ]);
}

#[test]
fn typo_undo() {
    let mut t = T::new(1);
    t.typ(1, "сьогодін ");
    assert_eq!(t.io.done, "сьогодні ");
    t.hotkey();
    assert_eq!(t.io.done, "сьогодін ");
    t.check(&[(1, "сьогодін ", "сьогодін ")]);
}

/// Greek accents are dead keys: five key presses, four letters.
#[test]
fn dead_keys() {
    let mut t = T::with(&[("us", "en"), ("gr", "el")]);
    t.check(&[(0, "kalhm;era ", "καλημέρα "), (1, "ηελλο ", "hello "), (1, "καλημέρα ", "καλημέρα "), (1, "καλμηέρα ", "καλημέρα ")]);
    t.hotkey(); // undo the typo fix: the accent is counted as part of its letter
    assert_eq!(t.io.done, "καλμηέρα ");
}

/// Polish letters use AltGr, and English words in a Polish layout are not typos.
#[test]
fn altgr_letters() {
    T::with(&[("pl", "pl"), ("us", "en")]).check(&[
        (0, "dziękuję bardzo ", "dziękuję bardzo "),
        (0, "opwiedzieć ", "powiedzieć "),
        (0, "thanks everybody ", "thanks everybody "),
    ]);
}

#[test]
fn three_layouts() {
    let mut t = T::with(&[("us", "en"), ("ua", "uk"), ("gr", "el")]);
    t.check(&[(0, "ghbdsn ", "привіт "), (0, "kalhm;era ", "καλημέρα "), (2, "ηελλο ", "hello ")]);
    t.hotkey();
    assert_eq!((t.io.done.as_str(), t.io.idx), ("ηελλο ", 2));
}

#[test]
fn fast_typing_before_space_release() {
    let mut t = T::new(0);
    t.typ(0, "z yt ,fxe");
    t.io.tap(SPACE);
    t.key(KEY_SPACE, 1);
    t.typ(0, "nt");
    assert_eq!(t.io.done, "z yt ,fxe nt"); // nothing happens until space is up
    t.key(KEY_SPACE, 0);
    assert_eq!(t.io.done, "я не бачу те");
}

/// Keys that arrive between the decision and the correction are retyped too.
#[test]
fn keys_between_decision_and_correction() {
    let mut t = T::new(0);
    t.typ(0, "ghbdsn");
    for c in [KEY_SPACE, 49, 20] {
        t.io.tap(Key::plain(c));
        t.e.on_key(&mut t.io, c, 1);
        t.e.on_key(&mut t.io, c, 0);
    }
    assert!(t.e.has_ready());
    t.e.run_ready(&mut t.io);
    assert_eq!(t.io.done, "привіт те");
}

#[test]
fn enter_cancels_correction() {
    let mut t = T::new(0);
    t.typ(0, "ghbdsn");
    for (c, v) in [(KEY_SPACE, 1), (KEY_SPACE, 0), (KEY_ENTER, 1)] {
        t.e.on_key(&mut t.io, c, v);
    }
    assert!(!t.e.has_ready());
}

/// The kernel repeats a key after 250 ms, the compositor after 600: no extra letters on screen.
#[test]
fn kernel_repeat_is_not_text() {
    let mut t = T::new(0);
    t.typ(0, "ghbds");
    t.io.tap(Key::plain(49));
    for v in [1, 2, 2, 2, 0] {
        t.key(49, v);
    }
    t.typ(0, " ");
    assert_eq!(t.io.done, "привіт ");
}

#[test]
fn terminals_are_left_alone() {
    let mut t = T::new(0);
    t.e.window_changed("kitty");
    t.typ(0, "ntrcn ");
    assert_eq!(t.io.done, "ntrcn ");
}

#[test]
fn selection() {
    let mut t = T::new(0);
    t.io.selection = "руддщ цщкдв".into();
    t.key(KEY_LEFTSHIFT, 1);
    t.hotkey();
    t.key(KEY_LEFTSHIFT, 0);
    assert_eq!(t.io.done, "hello world");
    assert_eq!(t.io.idx, 0);
}

#[test]
fn layouts_and_names() {
    let us = Layout::new("us", "", None).unwrap();
    let ua = Layout::new("ua", "", None).unwrap();
    assert_eq!(us.translate("Ghbdsn!", &ua), "Привіт!");
    assert_eq!(canonical(&ua.keys_for("Привіт, є").unwrap()), "ghbdsn? '");
    assert_eq!(canonical(&us.keys_for("a\\`~z/").unwrap()), "a\\`~z/");
    assert_eq!(apply_case("Привт", "привіт"), "Привіт");
    assert!(us.near('a', 's') && !ua.near('н', 'и'));
    assert!(Layout::new("no-such-layout", "", None).is_none());
}

/// The real kernel and a uinput test keyboard: what the compositor sees while keys are held back.
/// Codes 0x290+ (macro keys) type nothing. Run with: cargo test hold -- --ignored
#[test]
#[ignore]
fn hold_on_real_kernel() {
    use crate::input::{Device, Hold, Kind, TestKeyboard};
    let (a, b, c) = (0x290u16, 0x291u16, 0x292u16);
    let sh = KEY_LEFTSHIFT;
    let kb = TestKeyboard::create(&[a, b, c, sh]);
    let mut ours = Device::open(&kb.path, Kind::Keyboard).unwrap();
    let mut comp = Device::open(&kb.path, Kind::Mouse).unwrap(); // the "compositor"
    assert!(ours.probe.is_some());

    // a and Shift are down; during the correction: b, a goes up, c goes down and stays
    kb.send(&[(a, 1), (sh, 1)]);
    comp.read_keys().unwrap();
    let mut h = Hold::begin([&ours].into_iter()).unwrap();
    assert_eq!(ours.read_keys().unwrap(), [(a, 1), (sh, 1), (sh, 0), (a, 0)]);
    h.track();
    assert_eq!(comp.read_keys().unwrap(), [(sh, 0), (a, 0)]); // for applications everything is up
    kb.send(&[(b, 1), (b, 0), (a, 0), (c, 1)]);
    h.drain();
    assert_eq!(comp.read_keys().unwrap(), []); // nothing leaked
    assert!(h.end());
    let got: Vec<_> = comp.read_keys().unwrap().into_iter().filter(|e| e.1 != 2).collect();
    assert_eq!(got, [(sh, 1), (b, 1), (b, 0), (c, 1)]); // in order, Shift is down again
    assert_eq!(ours.read_keys().unwrap().into_iter().filter(|e| e.1 != 2).collect::<Vec<_>>(), got);
    kb.send(&[(c, 0), (sh, 0)]);
    assert_eq!(comp.read_keys().unwrap(), [(c, 0), (sh, 0)]); // nothing is stuck

    // a letter held all along is not typed twice
    kb.send(&[(a, 1)]);
    comp.read_keys().unwrap();
    let mut h = Hold::begin([&ours].into_iter()).unwrap();
    ours.read_keys().unwrap();
    h.track();
    assert!(h.end());
    assert_eq!(comp.read_keys().unwrap(), [(a, 0)]);
    kb.send(&[(a, 1)]); // NKRO keyboards repeat their state in every report
    assert_eq!(comp.read_keys().unwrap(), []);
    kb.send(&[(a, 0)]);

    // the safety timer: the correction hangs
    comp.read_keys().unwrap();
    ours.read_keys().unwrap();
    let mut h = Hold::begin([&ours].into_iter()).unwrap();
    h.track();
    std::thread::sleep(std::time::Duration::from_millis(3200));
    kb.send(&[(b, 1), (b, 0)]);
    assert_eq!(comp.read_keys().unwrap(), [(b, 1), (b, 0)]);
    assert!(!h.end());
}

#[test]
fn title_change_keeps_the_word() {
    use crate::hypr::{Event, EventReader};
    use std::io::Write;
    let (mut hypr, ours) = std::os::unix::net::UnixStream::pair().unwrap();
    ours.set_nonblocking(true).unwrap();
    let mut r = EventReader::new(ours);
    let mut classes = |text: &str| -> Vec<String> {
        hypr.write_all(text.as_bytes()).unwrap();
        let events = r.read().unwrap();
        events.into_iter().filter_map(|e| if let Event::ActiveWindow(c) = e { Some(c) } else { None }).collect()
    };
    assert_eq!(classes("activewindow>>firefox,One\nactivewindowv2>>a1\n"), ["firefox"]);
    // the same window with a new title, also with the pair split between reads
    assert!(classes("activewindow>>firefox,(1) One, two\nactivewindowv2>>a1\n").is_empty());
    assert!(classes("activewindow>>firefox,Three\n").is_empty());
    assert!(classes("activewindowv2>>a1\n").is_empty());
    // another window of the same program, no window, and back
    assert_eq!(classes("activewindow>>firefox,One\nactivewindowv2>>b2\n"), ["firefox"]);
    assert_eq!(classes("activewindow>>,\nactivewindowv2>>\n"), [""]);
    assert_eq!(classes("activewindow>>firefox,One\nactivewindowv2>>b2\n"), ["firefox"]);
}

#[test]
fn modifier_lost_with_its_keyboard() {
    let mut t = T::new(0);
    t.key(KEY_LEFTCTRL, 1); // the keyboard disconnects here: no release ever comes
    t.e.keyboards_changed();
    t.typ(0, "ghbdsn ");
    assert_eq!(t.io.done, "привіт ");
}

#[test]
fn missing_apostrophe() {
    T::new(1).check(&[
        (1, "здоровя ", "здоров'я "),
        (1, "Сімя ", "Сім'я "),
        (1, "компютер і звязок ", "комп'ютер і зв'язок "),
        (1, "обєкт, память ", "об'єкт, пам'ять "),
        (1, "моя нація свято цвях ", "моя нація свято цвях "),
    ]);
}

#[test]
fn touchpad() {
    const TOUCH: u16 = 0x14a;
    let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    // a palm right after a key, then a finger resting or scrolling
    let mut t = T::new(0);
    t.typ(0, "ghb");
    t.e.on_pointer(TOUCH, 1);
    t.e.on_pointer(TOUCH, 0);
    pause(210);
    t.e.on_pointer(TOUCH, 1);
    t.e.on_pointer(0x145, 1);
    pause(260);
    t.e.on_pointer(TOUCH, 0);
    t.typ(0, "dsn ");
    assert_eq!(t.io.done, "привіт ");
    // a tap and a click
    for (code, wait) in [(TOUCH, 210), (0x110, 0)] {
        let mut t = T::new(0);
        t.typ(0, "ghbdsn");
        pause(wait);
        t.e.on_pointer(code, 1);
        t.e.on_pointer(code, 0);
        t.typ(0, " ");
        assert_eq!(t.io.done, "ghbdsn ");
    }
}

#[test]
fn programs_and_pause() {
    let mut t = T::new(0);
    t.e.window_changed("Kitty");
    t.e.window_changed("");
    assert_eq!((t.e.app.as_str(), t.e.app_enabled("Kitty")), ("Kitty", false));
    t.e.cfg.apps = [("kitty".to_string(), true), ("firefox".to_string(), false)].into();
    assert!(t.e.app_enabled("Kitty") && !t.e.app_enabled("firefox") && t.e.app_enabled("chrome"));
    t.e.window_changed("firefox");
    t.typ(0, "ghbdsn ");
    assert_eq!(t.io.done, "ghbdsn ");
    t.e.pause(true, Some(std::time::Duration::ZERO));
    assert!(t.e.paused);
    t.e.end_pause();
    assert!(!t.e.paused);
    t.e.pause(true, None);
    t.e.end_pause();
    assert!(t.e.paused);
}

#[test]
fn exceptions_are_readable() {
    let mut t = T::new(0);
    t.e.add_exception("ghbdsn".into());
    t.e.add_exception("k.,k.".into());
    t.e.add_exception("qwxz".into());
    let list = t.e.exception_list();
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert!(list.contains(&pair("ghbdsn", "привіт")) && list.contains(&pair("qwxz", "qwxz")), "{list:?}");
}
