//! The logic: key buffer, hotkey, automatic switching, short words, typos.
//! Knows nothing about evdev or Hyprland; it works through the `Io` trait, which makes it testable.

use crate::config::{Caution, Config};
use crate::data::Language;
use crate::keymap::*;
use crate::spell;
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

pub trait Io {
    fn tap(&mut self, k: Key);
    fn active_layout(&mut self) -> usize;
    fn set_layout(&mut self, index: usize);
    fn sleep_ms(&mut self, ms: u64);
    fn primary_selection(&mut self) -> Option<String>;
    fn type_text(&mut self, text: &str);
}

/// An action waiting for `run_ready`; the daemon holds the keyboard back around it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Auto(usize),
    Word,
    Selection,
}

#[derive(Clone, Debug, Serialize)]
pub struct Correction {
    pub id: u64,
    pub kind: &'static str, // "layout" | "typo" | "manual"
    pub from: String,
    pub to: String,
    pub undone: bool,
    #[serde(skip)]
    pub canonical: String,
}

/// Never corrected automatically (as typed on a US keyboard).
const BUILTIN_EXCEPTIONS: &str = "src cfg usr tmp etc var lib bin opt dev sys proc xkb http https www ftp ssh scp rsync \
dns tcp udp ssl tls gpg pgp jpg png svg gif pdf csv xml json yaml toml html css scss cpp hpp gcc llvm npm pnpm pip \
cli gui tty pty pwd cwd env stdin stdout stderr nvim vim sql psql crm cms cdn vpn lsp ctrl shft cmd sbin xdg qml qt \
gtk kde wm systemd systemctl journalctl async hyprland hyprctl wayland pipewire cargo rustc mislay";

const URL_CHARS: &[char] = &['@', '/', '_', ':'];
const TAP_MAX_MS: u128 = 600;
/// A word outside the dictionary still counts as real if it is at least this common.
pub const KNOWN_PPM: f64 = 1.0;

struct LastAuto {
    len: usize,
    /// how many keys were retyped
    keys: usize,
    from: usize,
    word: String,
}

#[derive(Clone)]
struct LastSpell {
    len: usize,
    was: Vec<Key>,
    /// keys and characters now standing in its place, with the space and what followed
    now_keys: usize,
    now_chars: usize,
    tail: Vec<Key>,
}

pub struct Engine {
    pub cfg: Config,
    pub layouts: Vec<Layout>,
    pub langs: HashMap<String, Rc<Language>>,
    pub repeat_delay: u128,
    pub exceptions: HashSet<String>,
    pub paused: bool,
    /// The pause ends by itself at this time.
    pub paused_until: Option<std::time::SystemTime>,
    pub window_class: String,
    /// The last program that had a window in focus; stays while a panel or a menu is open.
    pub app: String,
    pub history: VecDeque<Correction>,
    pub new_exceptions: Vec<String>, // to be saved to disk
    next_id: u64,
    hotkey: u16,
    buffer: Vec<Key>,
    buf_lay: Vec<usize>,
    held: HashSet<u16>,
    hotkey_held: bool,
    tap_ok: bool,
    tap_shift: bool,
    tap_time: std::time::Instant,
    pending: Option<Action>,
    ready: Option<Action>,
    last_press: Option<(u16, std::time::Instant)>,
    /// A finger is on the touchpad since then.
    touched: Option<std::time::Instant>,
    pending_auto: Option<usize>,
    last_auto: Option<LastAuto>,
    last_spell: Option<LastSpell>,
    layout_idx: Option<usize>,
    /// The layout seen last, also while `layout_idx` is being asked for again.
    pub last_layout: usize,
    builtin: HashSet<&'static str>,
}

impl Engine {
    pub fn new(cfg: Config, exceptions: HashSet<String>) -> Engine {
        let mut e = Engine {
            cfg: Config::default(),
            layouts: Vec::new(),
            langs: HashMap::new(),
            repeat_delay: 600,
            exceptions,
            paused: false,
            paused_until: None,
            window_class: String::new(),
            app: String::new(),
            touched: None,
            history: VecDeque::new(),
            new_exceptions: Vec::new(),
            next_id: 1,
            hotkey: KEY_RIGHTCTRL,
            buffer: Vec::new(),
            buf_lay: Vec::new(),
            held: HashSet::new(),
            hotkey_held: false,
            tap_ok: false,
            tap_shift: false,
            tap_time: std::time::Instant::now(),
            pending: None,
            ready: None,
            last_press: None,
            pending_auto: None,
            last_auto: None,
            last_spell: None,
            layout_idx: None,
            last_layout: 0,
            builtin: BUILTIN_EXCEPTIONS.split_whitespace().collect(),
        };
        e.set_config(cfg);
        e
    }

    pub fn set_config(&mut self, cfg: Config) {
        self.hotkey = hotkey_code(&cfg.hotkey).unwrap_or(KEY_RIGHTCTRL);
        self.exceptions.extend(cfg.exceptions.iter().cloned());
        self.cfg = cfg;
    }

    // --------------------------------------------------------------- state

    pub fn set_layouts(&mut self, layouts: Vec<Layout>) {
        self.layouts = layouts;
        self.layout_idx = None;
        self.reset();
    }

    pub fn layout_changed(&mut self) {
        self.layout_idx = None;
    }

    pub fn current_layout(&mut self, io: &mut dyn Io) -> usize {
        self.last_layout = *self.layout_idx.get_or_insert_with(|| io.active_layout());
        self.last_layout
    }

    pub fn set_layout(&mut self, io: &mut dyn Io, idx: usize) {
        io.set_layout(idx);
        self.layout_idx = Some(idx);
        self.last_layout = idx;
    }

    /// The installed language of a layout.
    fn lang(&self, layout: usize) -> Option<Rc<Language>> {
        self.langs.get(self.layouts.get(layout)?.lang.as_ref()?).cloned()
    }

    pub fn excluded(&self) -> bool {
        self.cfg.exclude_classes.contains(&self.window_class.to_lowercase())
    }

    /// Whether config.toml allows automatic corrections in this program.
    pub fn app_default(&self, class: &str) -> bool {
        let cls = class.to_lowercase();
        !self.cfg.auto_exclude_classes.iter().any(|p| match p.strip_suffix('*') {
            Some(prefix) => cls.starts_with(prefix),
            None => &cls == p,
        })
    }

    /// The same with the choices made in the panel.
    pub fn app_enabled(&self, class: &str) -> bool {
        self.cfg.apps.get(&class.to_lowercase()).copied().unwrap_or_else(|| self.app_default(class))
    }

    fn auto_allowed(&self) -> bool {
        self.app_enabled(&self.window_class) && !self.excluded() && !self.paused
    }

    /// Pause for good or for a while, or resume.
    pub fn pause(&mut self, on: bool, length: Option<std::time::Duration>) {
        self.paused = on;
        self.paused_until = length.filter(|_| on).map(|d| std::time::SystemTime::now() + d);
    }

    pub fn end_pause(&mut self) {
        if self.paused_until.is_some_and(|t| std::time::SystemTime::now() >= t) {
            self.pause(false, None);
        }
    }

    /// Words left alone that the panel can forget, with a readable form of each.
    pub fn exception_list(&self) -> Vec<(String, String)> {
        let mut words: Vec<&String> = self.exceptions.iter().filter(|w| !self.cfg.exceptions.contains(w)).collect();
        words.sort();
        let readable = |w: &str| {
            let keys = keys_of_canonical(w)?;
            let all: Vec<String> = self.layouts.iter().map(|l| l.render(&keys)).collect();
            all.into_iter().find(|s| self.known(strip_edges(s)))
        };
        words.into_iter().map(|w| (w.clone(), readable(w).unwrap_or_else(|| w.clone()))).collect()
    }

    pub fn window_changed(&mut self, class: &str) {
        self.window_class = class.to_string();
        if !class.is_empty() {
            self.app = class.to_string();
        }
        self.reset();
    }

    /// Forget what was typed: from here on we do not know what is before the cursor.
    pub fn reset(&mut self) {
        self.buffer.clear();
        self.buf_lay.clear();
        self.ready = None;
        self.pending_auto = None;
        self.last_auto = None;
        self.last_spell = None;
    }

    /// A keyboard came or went: keys may have been missed, and those held on it will never be released.
    pub fn keyboards_changed(&mut self) {
        self.held.clear();
        self.hotkey_held = false;
        self.tap_ok = false;
        self.pending = None;
        self.reset();
    }

    fn remember(&mut self, kind: &'static str, from: &str, to: &str, canonical: String) {
        if !self.cfg.history {
            return;
        }
        let c = Correction { id: self.next_id, kind, from: from.trim().into(), to: to.trim().into(), undone: false, canonical };
        self.history.push_front(c);
        self.next_id += 1;
        self.history.truncate(10);
    }

    pub fn add_exception(&mut self, word: String) {
        if !word.is_empty() && self.exceptions.insert(word.clone()) {
            self.new_exceptions.push(word);
        }
    }

    /// "Leave it alone" for a history entry (a button in the panel).
    pub fn never_again(&mut self, id: u64) -> bool {
        let Some(c) = self.history.iter_mut().find(|c| c.id == id) else { return false };
        c.undone = true;
        let w = c.canonical.clone();
        self.add_exception(w);
        true
    }

    // --------------------------------------------------------------- pointer

    /// A click moves the cursor, so what was typed before it is forgotten. Fingers resting on a
    /// touchpad or scrolling do not click; a short touch may be a tap, unless it comes right after
    /// a key: then it is a palm.
    pub fn on_pointer(&mut self, code: u16, value: i32) {
        const BTN_TOUCH: u16 = 0x14a;
        const TAP_MS: u128 = 250;
        const PALM_MS: u128 = 200;
        match (code, value) {
            (0x110..=0x117, 1) => self.reset(),
            (BTN_TOUCH, 1) => {
                let palm = self.last_press.map_or(false, |(_, t)| t.elapsed().as_millis() < PALM_MS);
                self.touched = (!palm).then(std::time::Instant::now);
            }
            (BTN_TOUCH, 0) => {
                if self.touched.take().map_or(false, |t| t.elapsed().as_millis() <= TAP_MS) {
                    self.reset();
                }
            }
            _ => {}
        }
    }

    // --------------------------------------------------------------- keys

    pub fn on_key(&mut self, io: &mut dyn Io, code: u16, value: i32) {
        if code == self.hotkey {
            self.on_hotkey(value);
            return;
        }
        if value != 0 && !is_shift(code) {
            self.tap_ok = false; // something else was pressed: a shortcut, not a tap
        } else if value == 1 && self.hotkey_held {
            self.tap_shift = true;
        }
        if is_modifier(code) {
            if value == 0 {
                self.held.remove(&code);
                self.maybe_run_pending();
            } else {
                self.held.insert(code);
            }
            return;
        }
        if value == 0 {
            if code == KEY_SPACE {
                if let Some(pos) = self.pending_auto.take() {
                    // Only once space is up: otherwise our virtual space arrives while the
                    // physical one is still down, and Firefox drops it.
                    if self.auto_correct(io, pos, true) {
                        self.ready = Some(Action::Auto(pos));
                    }
                }
            }
            return;
        }
        if value == 2 {
            // The kernel repeats a key earlier than the compositor does, so its repeats are not
            // characters on the screen. Once the compositor repeats too, we cannot tell how many.
            if self.last_press.map_or(false, |(c, t)| c == code && t.elapsed().as_millis() + 50 >= self.repeat_delay) {
                self.reset();
            }
            return;
        }
        self.last_press = Some((code, std::time::Instant::now()));
        let lay = self.current_layout(io);
        let altgr = self.held.contains(&KEY_RIGHTALT) && self.layouts.get(lay).map_or(false, |l| l.altgr);
        let chord = self.held.iter().any(|c| is_chord_mod(*c) && !(altgr && *c == KEY_RIGHTALT));
        if chord || self.excluded() {
            self.reset();
        } else if is_typing_key(code) {
            let word_ended = code == KEY_SPACE && value == 1 && self.buffer.last().map_or(false, |k| k.code != KEY_SPACE);
            let shift = self.held.iter().any(|c| is_shift(*c));
            self.buffer.push(Key { code, shift, altgr });
            self.buf_lay.push(lay);
            if self.buffer.len() > self.cfg.max_buffer {
                let cut = self.buffer.len() - self.cfg.max_buffer;
                self.buffer.drain(..cut);
                self.buf_lay.drain(..cut);
                self.last_auto = None;
                self.last_spell = None;
                self.pending_auto = None;
                self.ready = None;
            }
            if word_ended {
                self.pending_auto = Some(self.buffer.len());
            }
        } else if code == KEY_BACKSPACE {
            if let (Some(last), Some(_)) = (self.buffer.pop(), self.buf_lay.pop()) {
                let dead = |k: Key| self.layouts.get(lay).map_or(false, |l| l.is_dead(k));
                if dead(last) {
                    self.reset(); // whether this cancels the accent is up to the application
                    return;
                }
                if self.buffer.last().map_or(false, |k| dead(*k)) {
                    self.buffer.pop(); // the accent went away together with its letter
                    self.buf_lay.pop();
                }
                if self.pending_auto.map_or(false, |p| self.buffer.len() < p) {
                    self.pending_auto = None;
                }
                if matches!(self.ready, Some(Action::Auto(p)) if self.buffer.len() < p) {
                    self.ready = None;
                }
            }
        } else {
            self.reset(); // Enter, Tab, arrows, Esc, Delete: the cursor or the context has changed
        }
    }

    fn on_hotkey(&mut self, value: i32) {
        if value == 1 {
            self.hotkey_held = true;
            self.tap_ok = self.held.iter().all(|c| is_shift(*c) || *c == KEY_CAPSLOCK);
            self.tap_shift = self.held.iter().any(|c| is_shift(*c));
            self.tap_time = std::time::Instant::now();
            if is_modifier(self.hotkey) {
                self.held.insert(self.hotkey);
            }
        } else if value == 0 {
            self.hotkey_held = false;
            self.held.remove(&self.hotkey);
            if self.tap_ok && self.tap_time.elapsed().as_millis() < TAP_MAX_MS {
                self.pending = Some(if self.tap_shift { Action::Selection } else { Action::Word });
            }
            self.tap_ok = false;
            self.maybe_run_pending();
        }
    }

    fn maybe_run_pending(&mut self) {
        if self.pending.is_none() || self.hotkey_held || self.held.iter().any(|c| *c != KEY_CAPSLOCK) {
            return;
        }
        self.ready = self.pending.take();
    }

    pub fn has_ready(&self) -> bool {
        self.ready.is_some()
    }

    pub fn cancel_ready(&mut self) {
        self.ready = None;
    }

    pub fn run_ready(&mut self, io: &mut dyn Io) {
        let Some(action) = self.ready.take() else { return };
        if self.excluded() || self.held.iter().any(|c| is_chord_mod(*c)) {
            return;
        }
        match action {
            Action::Auto(pos) => {
                self.auto_correct(io, pos, false);
            }
            Action::Word => self.convert_last_word(io),
            Action::Selection => self.convert_selection(io),
        }
    }

    // --------------------------------------------------------------- actions

    /// Characters on the screen for the last n keys, if every one of them is certain.
    fn screen_count(&self, n: usize) -> Option<usize> {
        let start = self.buffer.len() - n;
        let mut total = 0;
        let mut i = start;
        while i < self.buffer.len() {
            let lay = self.buf_lay[i];
            let j = (i..self.buffer.len()).find(|j| self.buf_lay[*j] != lay).unwrap_or(self.buffer.len());
            total += self.layouts.get(lay)?.count(&self.buffer[i..j])?;
            i = j;
        }
        Some(total)
    }

    fn erase(&mut self, io: &mut dyn Io, chars: usize) {
        for _ in 0..chars {
            io.tap(Key::plain(KEY_BACKSPACE));
            io.sleep_ms(self.cfg.type_delay_ms);
        }
    }

    fn type_keys(&mut self, io: &mut dyn Io, keys: &[Key]) {
        for k in keys {
            io.tap(*k);
            io.sleep_ms(self.cfg.type_delay_ms);
        }
    }

    /// Erase what the last n keys typed, switch the layout and press the same keys again.
    fn retype(&mut self, io: &mut dyn Io, n: usize, to: usize) -> bool {
        let keys: Vec<Key> = self.buffer[self.buffer.len() - n..].to_vec();
        let Some(chars) = self.screen_count(n) else { return false };
        if self.layouts.get(to).map_or(true, |l| l.count(&keys).is_none()) {
            return false; // some of these keys type nothing predictable over there
        }
        self.erase(io, chars);
        self.set_layout(io, to);
        let len = self.buf_lay.len();
        self.buf_lay[len - n..].fill(to);
        io.sleep_ms(self.cfg.layout_switch_delay_ms);
        self.type_keys(io, &keys);
        true
    }

    /// Replace the last n keys (`chars` characters) with others in the current layout.
    fn replace_tail(&mut self, io: &mut dyn Io, n: usize, chars: usize, keys: Vec<Key>) {
        self.erase(io, chars);
        // Alt+Shift switches only the physical keyboard; ours has to follow before it types
        let lay = self.current_layout(io);
        self.set_layout(io, lay);
        io.sleep_ms(self.cfg.layout_switch_delay_ms);
        self.type_keys(io, &keys);
        let keep = self.buffer.len() - n;
        self.buffer.truncate(keep);
        self.buf_lay.truncate(keep);
        self.buf_lay.extend(std::iter::repeat(lay).take(keys.len()));
        self.buffer.extend(keys);
    }

    fn last_word_span(&self) -> usize {
        let end = self.buffer.iter().rposition(|k| k.code != KEY_SPACE).map_or(0, |i| i + 1);
        let start = self.buffer[..end].iter().rposition(|k| k.code == KEY_SPACE).map_or(0, |i| i + 1);
        if end == 0 { 0 } else { self.buffer.len() - start }
    }

    fn convert_last_word(&mut self, io: &mut dyn Io) {
        let n = self.last_word_span();
        if n == 0 {
            return;
        }
        if let Some(s) = self.last_spell.take().filter(|s| s.len == self.buffer.len()) {
            let mut keys = s.was.clone();
            keys.push(SPACE);
            keys.extend(&s.tail);
            self.replace_tail(io, s.now_keys, s.now_chars, keys);
            self.add_exception(canonical(&s.was));
            self.mark_undone();
            return;
        }
        if let Some(a) = self.last_auto.take().filter(|a| a.len == self.buffer.len()) {
            if self.retype(io, a.keys, a.from) {
                self.add_exception(a.word); // leave this word alone from now on
                self.mark_undone();
            }
            return;
        }
        let keys: Vec<Key> = self.buffer[self.buffer.len() - n..].to_vec();
        let from = self.current_layout(io);
        let to = (from + 1) % self.layouts.len().max(1);
        if to != from && self.retype(io, n, to) {
            let (a, b) = (self.layouts[from].render(&keys), self.layouts[to].render(&keys));
            self.remember("manual", &a, &b, canonical(&keys));
        }
    }

    fn mark_undone(&mut self) {
        if let Some(c) = self.history.front_mut() {
            c.undone = true;
        }
    }

    /// Translate the selected text from the layout that fits it best to the next one.
    fn convert_selection(&mut self, io: &mut dyn Io) {
        let Some(text) = io.primary_selection().filter(|t| !t.is_empty()) else { return };
        let cur = self.current_layout(io);
        let fit = |l: &Layout| text.chars().filter(|c| c.is_alphabetic() && l.can_type(*c)).count();
        let Some(from) = (0..self.layouts.len()).max_by_key(|i| (fit(&self.layouts[*i]), *i == cur)) else { return };
        let to = (from + 1) % self.layouts.len();
        if to == from {
            return;
        }
        io.type_text(&self.layouts[from].translate(&text, &self.layouts[to]));
        self.set_layout(io, to);
        self.reset();
    }

    // --------------------------------------------------------------- automatic corrections

    /// Correct the word before the space at `pos`. dry: only tell whether there is anything to do.
    fn auto_correct(&mut self, io: &mut dyn Io, pos: usize, dry: bool) -> bool {
        if !self.auto_allowed() || pos < 2 || pos > self.buffer.len() || self.buffer[pos - 1].code != KEY_SPACE {
            return false;
        }
        let tail: Vec<Key> = self.buffer[pos..].to_vec();
        if tail.iter().any(|k| k.code == KEY_SPACE) {
            return false; // another word has been finished meanwhile: do not risk it
        }
        let start = self.buffer[..pos - 1].iter().rposition(|k| k.code == KEY_SPACE).map_or(0, |i| i + 1);
        let word: Vec<Key> = self.buffer[start..pos - 1].to_vec();
        if word.is_empty() {
            return false;
        }
        let cur = self.buf_lay[pos - 2];
        if cur != self.current_layout(io) || self.buf_lay[start..].iter().any(|l| *l != cur) || self.lang(cur).is_none() {
            return false; // the layout was switched in the middle of the word
        }
        let name = canonical(&word);
        if [name.as_str(), strip_edges(&name), name.trim_matches(|c: char| !c.is_alphanumeric())].iter().any(|n| self.exceptions.contains(*n) || self.builtin.contains(n)) {
            return false;
        }
        if self.cfg.auto {
            if let Some(to) = self.best_layout(&word, cur) {
                if dry {
                    return true;
                }
                let extra = if self.cfg.short_words { self.short_words_before(start, cur, to) } else { 0 };
                let span: Vec<Key> = self.buffer[start - extra..pos].to_vec();
                let keys = pos - start + tail.len() + extra;
                if self.retype(io, keys, to) {
                    self.last_auto = Some(LastAuto { len: self.buffer.len(), keys, from: cur, word: name.clone() });
                    let (a, b) = (self.layouts[cur].render(&span), self.layouts[to].render(&span));
                    self.remember("layout", &a, &b, name);
                }
                return true;
            }
        }
        self.cfg.spellcheck && self.fix_typo(io, &word, cur, &tail, dry)
    }

    /// A real word of any language in use. Languages can share letters, and an English word typed
    /// in a Polish layout is not a mistake.
    pub fn known(&self, word: &str) -> bool {
        !word.is_empty() && self.langs.values().any(|l| l.is_known(word, KNOWN_PPM))
    }

    /// The layout this word was most likely meant for, if it is not the current one.
    pub fn best_layout(&self, keys: &[Key], cur: usize) -> Option<usize> {
        (0..self.layouts.len())
            .filter(|i| *i != cur)
            .filter_map(|i| self.switch_score(keys, cur, i).map(|s| (s, i)))
            .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap())
            .map(|(_, i)| i)
    }

    /// Some((is a common word, likeness)) if the keys make sense in `to` rather than in `cur`.
    fn switch_score(&self, keys: &[Key], cur: usize, to: usize) -> Option<(bool, f64)> {
        let (cur_lang, to_lang) = (self.lang(cur)?, self.lang(to)?);
        let cur_s = self.layouts[cur].render(keys);
        let alt_s = self.layouts[to].render(keys);
        if cur_s == alt_s || [&cur_s, &alt_s].iter().any(|s| s.contains(UNKNOWN) || s.chars().any(|c| c.is_ascii_digit())) {
            return None;
        }
        if keys[..keys.iter().rposition(|k| !is_digit_key(k.code))?].iter().any(|k| is_digit_key(k.code) && !self.letter(*k, to)) {
            return None; // symbols from the digit row belong only at the end: "?", "!"
        }
        let (a, b) = (strip_edges(&cur_s), strip_edges(&alt_s));
        if cur_s.chars().count() < self.cfg.min_word_length || b.chars().filter(|c| c.is_alphabetic()).count() < self.cfg.min_word_length || cur_s.starts_with('-') {
            return None;
        }
        // where the other layout has letters on punctuation keys: ",ed" is a word over there
        let odd_start = |s: &str| s.starts_with([',', '.', ';', '[', ']', '\'', '`', '/']);
        if odd_start(&alt_s) && !odd_start(&cur_s) {
            return None;
        }
        if a.chars().skip(1).any(|c| c.is_uppercase()) && a.chars().any(|c| c.is_lowercase()) {
            return None; // camelCase, iPhone
        }
        let score = to_lang.score(b)?;
        // being a real word over there is a strong argument, a common one even stronger
        let entry = to_lang.get(b).filter(|e| e.in_dict || e.ppm >= KNOWN_PPM);
        let common = entry.map_or(false, |e| e.in_dict && e.ppm >= KNOWN_PPM);
        let ppm = entry.filter(|_| common).map_or(0.0, |e| e.ppm);
        if a.contains(URL_CHARS) && !common {
            return None; // addresses, e-mail, paths, snake_case
        }
        if self.known(a) {
            // a real word here as well: only an overwhelming difference in frequency decides
            let here = self.langs.values().filter_map(|l| l.get(a)).map(|e| e.ppm).fold(0.3, f64::max);
            let obvious = (ppm >= 200.0 && ppm >= 300.0 * here) || (ppm >= 20.0 && odd_start(&cur_s) && b == alt_s);
            return (obvious && self.cfg.caution != Caution::High).then_some((true, score));
        }
        if ppm >= 20.0 {
            return Some((true, score));
        }
        let margin = match self.cfg.caution {
            Caution::Low => 1.0,
            Caution::Normal => 1.5,
            Caution::High => 2.0,
        } / if common { 3.0 } else if entry.is_some() { 2.0 } else { 1.0 };
        if score < -3.5 && !common {
            return None; // does not look like a word there either
        }
        match cur_lang.score(a) {
            Some(s) if score - s <= margin => None,
            _ => Some((common, score)),
        }
    }

    fn letter(&self, k: Key, layout: usize) -> bool {
        self.layouts[layout].render(&[k]).chars().all(char::is_alphabetic)
    }

    /// How many keys before `start` belong to short words (1-2 letters) typed in the same wrong
    /// layout within the sentence: "z yt pyf." -> all of it is Ukrainian.
    fn short_words_before(&self, start: usize, cur: usize, to: usize) -> usize {
        let (Some(cur_lang), Some(to_lang)) = (self.lang(cur), self.lang(to)) else { return 0 };
        let mut j = start;
        loop {
            let k = self.buffer[..j].iter().rposition(|k| k.code != KEY_SPACE).map_or(0, |i| i + 1);
            if k == 0 || k == j {
                break;
            }
            let m = self.buffer[..k].iter().rposition(|k| k.code == KEY_SPACE).map_or(0, |i| i + 1);
            let word = &self.buffer[m..k];
            if self.buf_lay[m..j].iter().any(|l| *l != cur) {
                break; // typed in another layout: not part of this mistake
            }
            let text = self.layouts[cur].render(word).to_lowercase();
            let core = strip_edges(&text);
            if text.ends_with(['.', '!', '?', '…']) || core.is_empty() || core.chars().count() >= self.cfg.min_word_length {
                break;
            }
            let alt = self.layouts[to].render(word).to_lowercase();
            let alt = strip_edges(&alt);
            if alt.is_empty() || alt.chars().any(|c| !to_lang.has(c)) {
                break;
            }
            if cur_lang.is_short_word(core) && !to_lang.is_short_word(alt) {
                break; // an ordinary short word here ("it is") and not one over there
            }
            j = m;
        }
        start - j
    }

    fn fix_typo(&mut self, io: &mut dyn Io, word: &[Key], cur: usize, tail: &[Key], dry: bool) -> bool {
        let layout = &self.layouts[cur];
        let text = layout.render(word);
        let core = strip_edges(&text);
        if text.contains(UNKNOWN) || text.chars().any(|c| c.is_ascii_digit()) {
            return false;
        }
        if core.chars().skip(1).any(|c| c.is_uppercase()) || core.contains(URL_CHARS) {
            return false;
        }
        let Some(lang) = self.lang(cur) else { return false };
        let fix = spell::apostrophe(&lang, core).or_else(|| {
            let long = core.chars().count() >= self.cfg.spell_min_length;
            (long && !self.known(core)).then(|| spell::correct(&lang, core, layout, self.cfg.caution))?
        });
        let Some(fix) = fix else { return false };
        let fixed = apply_case(core, &fix);
        let lead = core.as_ptr() as usize - text.as_ptr() as usize;
        let now = format!("{}{}{} ", &text[..lead], fixed, &text[lead + core.len()..]);
        let (Some(mut keys), Some(was), Some(after)) = (layout.keys_for(&now), layout.count(word), layout.count(tail)) else { return false };
        if dry {
            return true;
        }
        keys.extend_from_slice(tail);
        let spell = LastSpell {
            len: self.buffer.len() - word.len() - 1 - tail.len() + keys.len(),
            was: word.to_vec(),
            now_keys: keys.len(),
            now_chars: now.chars().count() + after,
            tail: tail.to_vec(),
        };
        let core = core.to_string();
        self.replace_tail(io, word.len() + 1 + tail.len(), was + 1 + after, keys);
        self.last_spell = Some(spell);
        self.remember("typo", &core, &fixed, canonical(word));
        true
    }
}
