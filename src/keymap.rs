//! Keys and keyboard layouts. Layout tables come from libxkbcommon, so any XKB layout or
//! variant works, including dead keys (Greek accents) and AltGr letters (Polish).

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CString};

pub const KEY_BACKSPACE: u16 = 14;
#[cfg(test)]
pub const KEY_ENTER: u16 = 28;
pub const KEY_LEFTCTRL: u16 = 29;
pub const KEY_LEFTSHIFT: u16 = 42;
pub const KEY_RIGHTSHIFT: u16 = 54;
pub const KEY_LEFTALT: u16 = 56;
pub const KEY_SPACE: u16 = 57;
pub const KEY_CAPSLOCK: u16 = 58;
pub const KEY_RIGHTCTRL: u16 = 97;
pub const KEY_RIGHTALT: u16 = 100;
pub const KEY_PAUSE: u16 = 119;
pub const KEY_LEFTMETA: u16 = 125;
pub const KEY_RIGHTMETA: u16 = 126;

pub fn is_shift(c: u16) -> bool {
    c == KEY_LEFTSHIFT || c == KEY_RIGHTSHIFT
}
pub fn is_chord_mod(c: u16) -> bool {
    matches!(c, KEY_LEFTCTRL | KEY_RIGHTCTRL | KEY_LEFTALT | KEY_RIGHTALT | KEY_LEFTMETA | KEY_RIGHTMETA)
}
pub fn is_modifier(c: u16) -> bool {
    is_shift(c) || is_chord_mod(c) || c == KEY_CAPSLOCK
}
/// The 1..0 keys.
pub fn is_digit_key(c: u16) -> bool {
    (2..=11).contains(&c)
}
/// Keys that put characters on the screen (the numeric keypad is left out on purpose).
pub fn is_typing_key(c: u16) -> bool {
    matches!(c, 2..=13 | 16..=27 | 30..=41 | 43..=53 | KEY_SPACE | 86)
}

/// Keys that can be chosen as the hotkey.
pub fn hotkey_code(name: &str) -> Option<u16> {
    Some(match name {
        "rightctrl" => KEY_RIGHTCTRL,
        "leftctrl" => KEY_LEFTCTRL,
        "pause" => KEY_PAUSE,
        "scrolllock" => 70,
        "menu" => 127,
        "insert" => 110,
        "rightmeta" => KEY_RIGHTMETA,
        _ => return None,
    })
}
pub const HOTKEY_NAMES: &[&str] = &["rightctrl", "leftctrl", "pause", "scrolllock", "menu", "insert", "rightmeta"];

/// A pressed key and the level modifiers held with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub code: u16,
    pub shift: bool,
    pub altgr: bool,
}

impl Key {
    pub const fn plain(code: u16) -> Key {
        Key { code, shift: false, altgr: false }
    }
}

pub const SPACE: Key = Key::plain(KEY_SPACE);

/// Stands for "we do not know what this produced".
pub const UNKNOWN: char = '\u{fffd}';

// ---------------------------------------------------------------- libxkbcommon

#[repr(C)]
struct RuleNames {
    rules: *const c_char,
    model: *const c_char,
    layout: *const c_char,
    variant: *const c_char,
    options: *const c_char,
}

#[link(name = "xkbcommon")]
extern "C" {
    fn xkb_context_new(flags: c_int) -> *mut c_void;
    fn xkb_context_unref(c: *mut c_void);
    fn xkb_keymap_new_from_names(c: *mut c_void, names: *const RuleNames, flags: c_int) -> *mut c_void;
    fn xkb_keymap_unref(k: *mut c_void);
    fn xkb_state_new(k: *mut c_void) -> *mut c_void;
    fn xkb_state_unref(s: *mut c_void);
    fn xkb_state_update_key(s: *mut c_void, key: u32, dir: c_int) -> c_int;
    fn xkb_state_key_get_one_sym(s: *mut c_void, key: u32) -> u32;
    fn xkb_keysym_to_utf32(sym: u32) -> u32;
    fn xkb_compose_table_new_from_locale(c: *mut c_void, locale: *const c_char, flags: c_int) -> *mut c_void;
    fn xkb_compose_table_unref(t: *mut c_void);
    fn xkb_compose_state_new(t: *mut c_void, flags: c_int) -> *mut c_void;
    fn xkb_compose_state_unref(s: *mut c_void);
    fn xkb_compose_state_feed(s: *mut c_void, sym: u32) -> c_int;
    fn xkb_compose_state_get_status(s: *mut c_void) -> c_int;
    fn xkb_compose_state_get_one_sym(s: *mut c_void) -> u32;
    fn xkb_compose_state_reset(s: *mut c_void);
}
const ISO_LEVEL3_SHIFT: u32 = 0xfe03;
const COMPOSED: c_int = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sym {
    Char(char),
    Dead(u32),
}

#[derive(Debug)]
pub struct Layout {
    /// XKB name, e.g. "ua" or "us(dvorak)".
    pub name: String,
    /// Language code of the pack used with this layout.
    pub lang: Option<String>,
    /// Whether right Alt types extra letters here (otherwise it is an ordinary Alt).
    pub altgr: bool,
    syms: HashMap<Key, Sym>,
    compose: HashMap<(u32, char), char>,
    reverse: HashMap<char, Vec<Key>>,
}

impl Layout {
    pub fn new(layout: &str, variant: &str, lang: Option<String>) -> Option<Layout> {
        let name = if variant.is_empty() { layout.to_string() } else { format!("{layout}({variant})") };
        let mut out = Layout { name, lang, altgr: false, syms: HashMap::new(), compose: HashMap::new(), reverse: HashMap::new() };
        let mut raw: Vec<(Key, u32)> = Vec::new();
        let (l, v, e) = (CString::new(layout).ok()?, CString::new(variant).ok()?, CString::new("").ok()?);
        let locale = CString::new("en_US.UTF-8").ok()?;
        // SAFETY: plain C API calls; every object is checked for null and released below.
        unsafe {
            let ctx = xkb_context_new(0);
            if ctx.is_null() {
                return None;
            }
            let null = std::ptr::null();
            let names = RuleNames { rules: null, model: null, layout: l.as_ptr(), variant: v.as_ptr(), options: e.as_ptr() };
            let keymap = xkb_keymap_new_from_names(ctx, &names, 0);
            if keymap.is_null() {
                xkb_context_unref(ctx);
                return None;
            }
            let ev = |c: u16| c as u32 + 8; // evdev -> XKB keycode
            let probe = xkb_state_new(keymap);
            out.altgr = xkb_state_key_get_one_sym(probe, ev(KEY_RIGHTALT)) == ISO_LEVEL3_SHIFT;
            xkb_state_unref(probe);
            for (shift, altgr) in [(false, false), (true, false), (false, true), (true, true)] {
                if altgr && !out.altgr {
                    continue;
                }
                let st = xkb_state_new(keymap);
                if shift {
                    xkb_state_update_key(st, ev(KEY_LEFTSHIFT), 1);
                }
                if altgr {
                    xkb_state_update_key(st, ev(KEY_RIGHTALT), 1);
                }
                for code in (1..=100u16).filter(|c| is_typing_key(*c)) {
                    raw.push((Key { code, shift, altgr }, xkb_state_key_get_one_sym(st, ev(code))));
                }
                xkb_state_unref(st);
            }
            for (k, sym) in &raw {
                if (0xfe50..=0xfe93).contains(sym) {
                    out.syms.insert(*k, Sym::Dead(*sym));
                } else if let Some(c) = char::from_u32(xkb_keysym_to_utf32(*sym)).filter(|c| !c.is_control()) {
                    out.syms.insert(*k, Sym::Char(c));
                }
            }
            let table = xkb_compose_table_new_from_locale(ctx, locale.as_ptr(), 0);
            if !table.is_null() {
                let st = xkb_compose_state_new(table, 0);
                for (_, dead) in raw.iter().filter(|r| (0xfe50..=0xfe93).contains(&r.1)) {
                    for (k, sym) in &raw {
                        let Some(Sym::Char(base)) = out.syms.get(k).copied() else { continue };
                        xkb_compose_state_reset(st);
                        xkb_compose_state_feed(st, *dead);
                        xkb_compose_state_feed(st, *sym);
                        if xkb_compose_state_get_status(st) == COMPOSED {
                            if let Some(c) = char::from_u32(xkb_keysym_to_utf32(xkb_compose_state_get_one_sym(st))).filter(|c| !c.is_control()) {
                                out.compose.insert((*dead, base), c);
                            }
                        }
                    }
                }
                xkb_compose_state_unref(st);
                xkb_compose_table_unref(table);
            }
            xkb_keymap_unref(keymap);
            xkb_context_unref(ctx);
        }
        // the simplest way to type each character
        for (k, _) in &raw {
            if let Some(Sym::Char(c)) = out.syms.get(k) {
                out.reverse.entry(*c).or_insert_with(|| vec![*k]);
            }
        }
        for (dk, _) in &raw {
            let Some(Sym::Dead(d)) = out.syms.get(dk) else { continue };
            for (k, _) in &raw {
                let Some(Sym::Char(b)) = out.syms.get(k) else { continue };
                if let Some(c) = out.compose.get(&(*d, *b)) {
                    out.reverse.entry(*c).or_insert_with(|| vec![*dk, *k]);
                }
            }
        }
        Some(out)
    }

    /// What these keys put on the screen. UNKNOWN marks combinations we cannot predict.
    pub fn render(&self, keys: &[Key]) -> String {
        let mut out = String::new();
        let mut dead = None;
        for k in keys {
            match (dead.take(), self.syms.get(k)) {
                (None, Some(Sym::Char(c))) => out.push(*c),
                (None, Some(Sym::Dead(d))) => dead = Some(*d),
                (Some(d), Some(Sym::Char(c))) => out.push(self.compose.get(&(d, *c)).copied().unwrap_or(UNKNOWN)),
                _ => out.push(UNKNOWN),
            }
        }
        if dead.is_some() {
            out.push(UNKNOWN);
        }
        out
    }

    /// Number of characters on the screen, if it can be known.
    pub fn count(&self, keys: &[Key]) -> Option<usize> {
        let s = self.render(keys);
        (!s.contains(UNKNOWN)).then(|| s.chars().count())
    }

    pub fn is_dead(&self, k: Key) -> bool {
        matches!(self.syms.get(&k), Some(Sym::Dead(_)))
    }

    pub fn keys_for(&self, text: &str) -> Option<Vec<Key>> {
        let mut out = Vec::new();
        for c in text.chars() {
            out.extend(self.reverse.get(&c)?);
        }
        Some(out)
    }

    pub fn can_type(&self, c: char) -> bool {
        self.reverse.contains_key(&c)
    }

    /// Both characters sit on neighbouring keys.
    pub fn near(&self, a: char, b: char) -> bool {
        match (self.reverse.get(&a).and_then(|k| k.last()), self.reverse.get(&b).and_then(|k| k.last())) {
            (Some(a), Some(b)) => keys_near(a.code, b.code),
            _ => false,
        }
    }

    /// Text typed in this layout by mistake, as it would look in the other one.
    pub fn translate(&self, text: &str, to: &Layout) -> String {
        let mut out = String::new();
        let mut run = (String::new(), Vec::new());
        let flush = |run: &mut (String, Vec<Key>), out: &mut String| {
            let s = to.render(&run.1);
            out.push_str(if s.contains(UNKNOWN) { &run.0 } else { &s });
            *run = (String::new(), Vec::new());
        };
        for c in text.chars() {
            match self.reverse.get(&c).filter(|_| c != ' ') {
                Some(k) => {
                    run.0.push(c);
                    run.1.extend(k);
                }
                None => {
                    flush(&mut run, &mut out);
                    out.push(c);
                }
            }
        }
        flush(&mut run, &mut out);
        out
    }
}

/// The keys behind a `canonical` name. None: it has something no key is called by.
pub fn keys_of_canonical(name: &str) -> Option<Vec<Key>> {
    static KEYS: std::sync::OnceLock<HashMap<String, Key>> = std::sync::OnceLock::new();
    let keys = KEYS.get_or_init(|| {
        // a letter is called the same with Shift; the plain key comes last and stays
        let all = (2..=KEY_SPACE).flat_map(|code| [true, false].map(|shift| Key { code, shift, altgr: false }));
        all.map(|k| (canonical(&[k]), k)).filter(|(c, _)| c != "§").collect()
    });
    name.chars().map(|c| keys.get(&c.to_string()).copied()).collect()
}

/// Layout-independent name of a key sequence: how it looks on a US keyboard, in lower case.
pub fn canonical(keys: &[Key]) -> String {
    const ROWS: [(u16, &str); 4] = [(2, "1234567890-="), (16, "qwertyuiop[]"), (30, "asdfghjkl;'`"), (43, "\\zxcvbnm,./")];
    const SHIFTED: [(char, char); 10] =
        [('1', '!'), ('2', '@'), ('3', '#'), ('4', '$'), ('5', '%'), ('6', '^'), ('7', '&'), ('8', '*'), ('9', '('), ('0', ')')];
    const SHIFTED2: [(char, char); 11] =
        [('-', '_'), ('=', '+'), ('[', '{'), (']', '}'), (';', ':'), ('\'', '"'), ('`', '~'), ('\\', '|'), (',', '<'), ('.', '>'), ('/', '?')];
    let mut out = String::new();
    for k in keys {
        let c = ROWS.iter().find_map(|(first, row)| k.code.checked_sub(*first).and_then(|i| row.chars().nth(i as usize)));
        let c = match c {
            Some(c) => c,
            None if k.code == KEY_SPACE => ' ',
            None => '§',
        };
        if k.altgr {
            out.push('⌥');
        }
        let shifted = SHIFTED.iter().chain(&SHIFTED2).find(|(a, _)| k.shift && *a == c).map(|p| p.1);
        out.push(shifted.unwrap_or(c));
    }
    out
}

/// Physical position (row, x) for "neighbouring key" typos.
fn key_pos(code: u16) -> Option<(i32, f32)> {
    let rows: [(u16, u16, f32); 4] = [(2, 13, 0.0), (16, 27, 0.5), (30, 41, 0.75), (44, 53, 1.25)];
    for (r, (first, last, shift)) in rows.iter().enumerate() {
        if (*first..=*last).contains(&code) {
            return Some((r as i32, shift + (code - first) as f32));
        }
    }
    (code == 43).then_some((1, 12.5))
}

fn keys_near(a: u16, b: u16) -> bool {
    match (key_pos(a), key_pos(b)) {
        (Some(pa), Some(pb)) => (pa.0 - pb.0).abs() <= 1 && (pa.1 - pb.1).abs() <= 1.0,
        _ => false,
    }
}

// ---------------------------------------------------------------- words

const EDGE_PUNCT: &[char] = &['.', ',', '!', '?', ';', ':', '"', '(', ')', '\u{387}', '\u{37e}', '«', '»', '„', '“', '”'];
/// Symbols on the digit row that end a word in one layout where the other has "?" or "!".
const TAIL_SYMBOLS: &[char] = &['&', '*', '%', '^', '$', '#'];

pub fn strip_edges(s: &str) -> &str {
    s.trim_start_matches(EDGE_PUNCT).trim_end_matches(|c| EDGE_PUNCT.contains(&c) || TAIL_SYMBOLS.contains(&c))
}

/// Give the corrected word the letter case of the typed one.
pub fn apply_case(src: &str, dst: &str) -> String {
    let letters = || src.chars().filter(|c| c.is_alphabetic());
    if letters().count() > 1 && letters().all(|c| c.is_uppercase()) {
        return dst.to_uppercase();
    }
    let mut it = dst.chars();
    match it.next() {
        Some(f) if src.chars().next().map_or(false, |c| c.is_uppercase()) => f.to_uppercase().chain(it).collect(),
        _ => dst.to_string(),
    }
}
