//! Language packs: a dictionary of word forms with frequencies (fst) and a character n-gram model.
//!
//! `build` makes a pack from a hunspell dictionary (.dic/.aff) and a frequency list
//! ("word count" per line). The daemon only reads finished packs.

use crate::lang::LangInfo;
use crate::keymap::UNKNOWN;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const N: usize = 4;

const FLAG_DICT: u64 = 1 << 40;
const FLAG_NOSUGGEST: u64 = 1 << 41;
const FREQ_MASK: u64 = (1 << 40) - 1;

fn normalize(w: &str) -> String {
    w.to_lowercase().replace(['ʼ', '’'], "'")
}

// ---------------------------------------------------------------- hunspell

/// Decode a dictionary file from its legacy encoding with the C library's iconv.
fn decode(bytes: Vec<u8>, encoding: &str) -> Result<String, String> {
    if encoding.eq_ignore_ascii_case("UTF-8") {
        return String::from_utf8(bytes).map_err(|e| e.to_string());
    }
    let from = std::ffi::CString::new(encoding).map_err(|e| e.to_string())?;
    let mut out = vec![0u8; bytes.len() * 4 + 16];
    // SAFETY: pointers and lengths describe the two live buffers above.
    unsafe {
        let cd = libc::iconv_open(c"UTF-8".as_ptr(), from.as_ptr());
        if cd as isize == -1 {
            return Err(format!("unsupported encoding {encoding}"));
        }
        let (mut ip, mut il) = (bytes.as_ptr() as *mut libc::c_char, bytes.len());
        let (mut op, mut ol) = (out.as_mut_ptr() as *mut libc::c_char, out.len());
        while il > 0 && libc::iconv(cd, &mut ip, &mut il, &mut op, &mut ol) == usize::MAX {
            if il == 0 || ol < 4 {
                break;
            }
            ip = ip.add(1); // skip an invalid byte
            il -= 1;
        }
        libc::iconv_close(cd);
        let used = out.len() - ol;
        out.truncate(used);
    }
    String::from_utf8(out).map_err(|e| e.to_string())
}

struct Rule {
    strip: String,
    add: String,
    cond: Cond,
}

/// A hunspell condition: a sequence of character classes such as "[^aeiou]y".
struct Cond(Vec<(bool, Vec<char>)>); // (negated, chars); an empty vec matches anything

impl Cond {
    fn parse(s: &str) -> Cond {
        let mut out = Vec::new();
        let cs: Vec<char> = s.chars().collect();
        let mut i = 0;
        if s == "." {
            return Cond(out);
        }
        while i < cs.len() {
            if cs[i] == '[' {
                let mut j = i + 1;
                let neg = j < cs.len() && cs[j] == '^';
                if neg {
                    j += 1;
                }
                let mut set = Vec::new();
                while j < cs.len() && cs[j] != ']' {
                    set.push(cs[j]);
                    j += 1;
                }
                out.push((neg, set));
                i = j + 1;
            } else if cs[i] == '.' {
                out.push((false, Vec::new()));
                i += 1;
            } else {
                out.push((false, vec![cs[i]]));
                i += 1;
            }
        }
        Cond(out)
    }
    fn test<'a>(&self, chars: impl ExactSizeIterator<Item = &'a char>) -> bool {
        chars.len() >= self.0.len() && self.0.iter().zip(chars).all(|((neg, set), c)| set.is_empty() || (set.contains(c) != *neg))
    }
    fn matches_end(&self, w: &[char]) -> bool {
        w.len() >= self.0.len() && self.test(w[w.len() - self.0.len()..].iter())
    }
}

#[derive(Default)]
struct Affixes {
    sfx: HashMap<char, (bool, Vec<Rule>)>,
    pfx: HashMap<char, (bool, Vec<Rule>)>,
    nosuggest: Vec<char>,
    /// Entries with these flags are not words on their own.
    skip: Vec<char>,
    need_affix: Vec<char>,
    /// Affixes that only work inside compounds or in pairs.
    skip_rules: Vec<char>,
}

fn parse_aff(text: &str) -> Affixes {
    let mut a = Affixes::default();
    let parts = |l: &'static str| text.lines().filter(move |x| x.starts_with(l)).filter_map(|x| x.split_whitespace().nth(1)?.chars().next());
    a.nosuggest.extend(parts("NOSUGGEST "));
    a.skip.extend(parts("ONLYINCOMPOUND ").chain(parts("FORBIDDENWORD ")));
    a.need_affix.extend(parts("NEEDAFFIX "));
    a.skip_rules.extend(parts("ONLYINCOMPOUND ").chain(parts("CIRCUMFIX ")).chain(parts("NEEDAFFIX ")));
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        let p: Vec<&str> = line.split_whitespace().collect();
        if p.len() < 4 || (p[0] != "SFX" && p[0] != "PFX") {
            continue;
        }
        let Some(flag) = p[1].chars().next() else { continue };
        let table = if p[0] == "SFX" { &mut a.sfx } else { &mut a.pfx };
        if !table.contains_key(&flag) {
            table.insert(flag, (p[2] == "Y", Vec::new()));
            continue;
        }
        let strip = if p[2] == "0" { String::new() } else { p[2].to_string() };
        let (add, cont) = p[3].split_once('/').unwrap_or((p[3], ""));
        if cont.contains(a.skip_rules.as_slice()) {
            continue;
        }
        let add = if add == "0" { String::new() } else { add.to_string() };
        let cond = Cond::parse(p.get(4).copied().unwrap_or("."));
        table.get_mut(&flag).unwrap().1.push(Rule { strip, add, cond });
    }
    a
}

fn expand(stem: &str, flags: &str, a: &Affixes, out: &mut Vec<String>) {
    if !flags.contains(a.need_affix.as_slice()) {
        out.push(stem.to_string());
    }
    let chars = |s: &str| s.chars().collect::<Vec<char>>();
    let mut bases = vec![(stem.to_string(), chars(stem))];
    for f in flags.chars() {
        if let Some((cross, rules)) = a.pfx.get(&f) {
            for r in rules {
                if r.cond.test(bases[0].1.iter()) && stem.starts_with(&r.strip) {
                    let w = format!("{}{}", r.add, &stem[r.strip.len()..]);
                    if *cross {
                        let c = chars(&w);
                        bases.push((w.clone(), c));
                    }
                    out.push(w);
                }
            }
        }
    }
    for f in flags.chars() {
        if let Some((cross, rules)) = a.sfx.get(&f) {
            let n = if *cross { bases.len() } else { 1 };
            for r in rules {
                for (base, cs) in &bases[..n] {
                    if r.cond.matches_end(cs) && base.ends_with(&r.strip) {
                        out.push(format!("{}{}", &base[..base.len() - r.strip.len()], r.add));
                    }
                }
            }
        }
    }
}

/// All word forms of the dictionary: word -> must not be suggested.
fn wordforms(dic: Vec<u8>, aff: Vec<u8>, info: &LangInfo) -> Result<HashMap<String, bool>, String> {
    let encoding = String::from_utf8_lossy(&aff)
        .lines()
        .find_map(|l| l.trim_start_matches('\u{feff}').strip_prefix("SET ").map(|s| s.trim().to_string()))
        .unwrap_or("UTF-8".into());
    let a = parse_aff(&decode(aff, &encoding)?);
    let text = decode(dic, &encoding)?;
    let alphabet: HashSet<char> = info.alphabet.chars().collect();
    let mut words: HashMap<String, bool> = HashMap::new();
    let mut buf = Vec::new();
    for line in text.lines().skip(1) {
        let line = line.split('\t').next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with(['+', '#']) {
            continue;
        }
        let (stem, flags) = line.split_once('/').unwrap_or((line, ""));
        if flags.contains(a.skip.as_slice()) {
            continue;
        }
        // proper names are real words, but never offered as a correction
        let proper = !info.capital_nouns && stem.chars().next().map_or(false, |c| c.is_uppercase());
        let nosug = proper || flags.contains(a.nosuggest.as_slice());
        buf.clear();
        expand(stem, flags, &a, &mut buf);
        for w in buf.drain(..) {
            let w = normalize(&w);
            if !w.is_empty() && w.chars().all(|c| alphabet.contains(&c)) {
                let e = words.entry(w).or_insert(true);
                *e = *e && nosug;
            }
        }
    }
    Ok(words)
}

/// Frequency per billion words, the same scale for every language.
fn frequencies(text: &str, info: &LangInfo) -> HashMap<String, f64> {
    let mut counts: HashMap<String, u64> = HashMap::new();
    for line in text.lines() {
        let mut it = line.split_whitespace();
        let (Some(w), Some(c)) = (it.next(), it.next()) else { continue };
        let w = normalize(w);
        if w.chars().all(|c| info.alphabet.contains(c)) {
            *counts.entry(w).or_insert(0) += c.parse::<u64>().unwrap_or(0);
        }
    }
    let total = counts.values().sum::<u64>().max(1) as f64;
    counts.into_iter().map(|(w, c)| (w, c as f64 * 1e9 / total)).collect()
}

/// Build a pack in `out` from the three source files.
pub fn build(info: &LangInfo, dic: &Path, aff: &Path, freq: &Path, out: &Path) -> Result<usize, String> {
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let err = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(out).map_err(err)?;
    let forms = wordforms(read(dic)?, read(aff)?, info)?;
    let freq = frequencies(&String::from_utf8_lossy(&read(freq)?), info);
    if forms.len() < 1000 || freq.len() < 1000 {
        return Err("the dictionary looks empty".into());
    }

    // n-grams are counted over word forms
    let mut grams: HashMap<[char; N], u64> = HashMap::new();
    for w in forms.keys().filter(|w| w.chars().nth(1).is_some()) {
        let s: Vec<char> = std::iter::repeat('^').take(N - 1).chain(w.chars()).chain(std::iter::once('$')).collect();
        for win in s.windows(N) {
            *grams.entry(win.try_into().unwrap()).or_insert(0) += 1;
        }
    }
    let grams: serde_json::Map<String, serde_json::Value> =
        grams.into_iter().filter(|(_, c)| *c > 1).map(|(g, c)| (g.iter().collect(), c.into())).collect();
    let mut enc = GzEncoder::new(File::create(out.join("model.json.gz")).map_err(err)?, flate2::Compression::best());
    enc.write_all(serde_json::Value::Object(grams).to_string().as_bytes()).map_err(err)?;
    enc.finish().map_err(err)?;

    let count = forms.len();
    let mut entries: Vec<(String, u64)> = Vec::with_capacity(count + freq.len());
    for (w, f) in &freq {
        if !forms.contains_key(w) {
            entries.push((w.clone(), f.round() as u64 & FREQ_MASK));
        }
    }
    for (w, nosug) in forms {
        let f = freq.get(&w).copied().unwrap_or(0.0).round() as u64 & FREQ_MASK;
        entries.push((w, FLAG_DICT | f | if nosug { FLAG_NOSUGGEST } else { 0 }));
    }
    entries.sort_unstable();
    let file = std::io::BufWriter::new(File::create(out.join("words.fst")).map_err(err)?);
    let mut b = fst::MapBuilder::new(file).map_err(|e| e.to_string())?;
    b.extend_iter(entries).map_err(|e| e.to_string())?;
    b.finish().map_err(|e| e.to_string())?;
    Ok(count)
}

// ---------------------------------------------------------------- a loaded pack

#[derive(Clone, Copy, Debug, Default)]
pub struct Entry {
    pub in_dict: bool,
    pub nosuggest: bool,
    /// occurrences per million words
    pub ppm: f64,
}

pub struct Language {
    pub alphabet: Vec<char>,
    compounds: bool,
    short: HashSet<String>,
    map: fst::Map<Vec<u8>>,
    counts: Vec<HashMap<String, u64>>,
    ctx: Vec<HashMap<String, u64>>,
}

impl Language {
    pub fn load(info: &LangInfo, dir: &Path) -> Result<Language, String> {
        let fail = |e: std::io::Error| format!("{}: {e}", dir.display());
        let map = fst::Map::new(std::fs::read(dir.join("words.fst")).map_err(fail)?).map_err(|e| e.to_string())?;
        let mut text = String::new();
        GzDecoder::new(File::open(dir.join("model.json.gz")).map_err(fail)?).read_to_string(&mut text).map_err(fail)?;
        let grams: HashMap<String, u64> = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let mut counts: Vec<HashMap<String, u64>> = vec![HashMap::new(); N];
        for (g, c) in grams {
            let chars: Vec<char> = g.chars().collect();
            for k in 0..N {
                *counts[k].entry(chars[N - 1 - k..].iter().collect()).or_insert(0) += c;
            }
        }
        let mut ctx: Vec<HashMap<String, u64>> = vec![HashMap::new(); N];
        for k in 0..N {
            for (g, c) in &counts[k] {
                let mut p = g.clone();
                p.pop();
                *ctx[k].entry(p).or_insert(0) += c;
            }
        }
        let alphabet: Vec<char> = info.alphabet.chars().collect();
        let mut l = Language { alphabet, compounds: info.compounds, short: HashSet::new(), map, counts, ctx };
        l.short = info.short.split_whitespace().map(String::from).collect();
        if l.short.is_empty() {
            // no curated list: take one- and two-letter words that are really common
            let one: Vec<String> = l.alphabet.iter().map(|c| c.to_string()).collect();
            let two = one.iter().flat_map(|a| one.iter().map(move |b| format!("{a}{b}")));
            let common: Vec<String> = one.iter().cloned().chain(two).filter(|w| l.get(w).map_or(false, |e| e.in_dict && e.ppm >= 150.0)).collect();
            l.short = common.into_iter().collect();
        }
        Ok(l)
    }

    pub fn get(&self, w: &str) -> Option<Entry> {
        self.map.get(normalize(w)).map(|v| Entry {
            in_dict: v & FLAG_DICT != 0,
            nosuggest: v & FLAG_NOSUGGEST != 0,
            ppm: (v & FREQ_MASK) as f64 / 1000.0,
        })
    }

    /// A real word: in the dictionary, common in live speech, or a compound of two such words.
    pub fn is_known(&self, w: &str, min_ppm: f64) -> bool {
        let known = |w: &str| self.get(w).map_or(false, |e| e.in_dict || e.ppm >= min_ppm);
        known(w) || (self.compounds && {
            let cuts: Vec<usize> = w.char_indices().map(|(i, _)| i).collect();
            (4..cuts.len().saturating_sub(3)).any(|i| {
                let (a, b) = w.split_at(cuts[i]);
                self.get(b).map_or(false, |e| e.in_dict) && [a, a.trim_end_matches('s')].iter().any(|a| self.get(a).map_or(false, |e| e.in_dict))
            })
        })
    }

    pub fn is_short_word(&self, w: &str) -> bool {
        self.short.contains(w)
    }

    pub fn has(&self, c: char) -> bool {
        self.alphabet.contains(&c)
    }

    fn logp(&self, hist: &[char], ch: char) -> f64 {
        let mut penalty = 0.0;
        for k in (0..N).rev() {
            let h: String = hist[hist.len().saturating_sub(k)..].iter().collect();
            let mut g = h.clone();
            g.push(ch);
            if let Some(c) = self.counts[k].get(&g) {
                return penalty + (*c as f64 / self.ctx[k][&h] as f64).ln();
            }
            penalty += 0.4f64.ln();
        }
        penalty + 1e-6f64.ln()
    }

    /// How much the word looks like this language: mean log-probability per character
    /// ("stupid backoff"). None if it has characters from outside the alphabet.
    pub fn score(&self, word: &str) -> Option<f64> {
        let w = word.to_lowercase();
        let w = w.trim_matches('\'');
        if w.is_empty() || w.contains(UNKNOWN) || w.chars().any(|c| !self.has(c) && c != '-') {
            return None;
        }
        let (mut total, mut count) = (0.0, 0);
        for part in w.split('-').filter(|p| !p.is_empty()) {
            let s: Vec<char> = std::iter::repeat('^').take(N - 1).chain(part.chars()).chain(std::iter::once('$')).collect();
            for i in N - 1..s.len() {
                total += self.logp(&s[..i], s[i]);
                count += 1;
            }
        }
        (count > 0).then(|| total / count as f64)
    }

    /// Every entry, for quality checks.
    pub fn each(&self, mut f: impl FnMut(&str, Entry)) {
        use fst::Streamer;
        let mut s = self.map.stream();
        while let Some((k, v)) = s.next() {
            let e = Entry { in_dict: v & FLAG_DICT != 0, nosuggest: v & FLAG_NOSUGGEST != 0, ppm: (v & FREQ_MASK) as f64 / 1000.0 };
            f(std::str::from_utf8(k).unwrap_or(""), e);
        }
    }
}

pub fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(fallback))
}
