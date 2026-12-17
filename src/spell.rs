//! Typo correction from a dictionary and word frequencies.
//!
//! A word is corrected only if it is neither in the dictionary nor in common use, and exactly one
//! word within one typical slip is clearly the most frequent. Two slips are considered only for
//! longer words, with stricter limits.

use crate::config::Caution;
use crate::data::Language;
use crate::engine::KNOWN_PPM;
use crate::keymap::Layout;
use std::collections::HashSet;

struct Rules {
    /// minimum frequency of the candidate, per million words
    min_ppm: f64,
    /// how many times more frequent than the runner-up it must be
    ratio: f64,
    /// also look for two slips
    two: bool,
}

fn rules(c: Caution) -> Rules {
    match c {
        Caution::Low => Rules { min_ppm: 1.0, ratio: 3.0, two: true },
        Caution::Normal => Rules { min_ppm: 3.0, ratio: 5.0, two: true },
        Caution::High => Rules { min_ppm: 10.0, ratio: 10.0, two: false },
    }
}

/// Words one slip away. Substitutions and extra letters only for neighbouring keys (typical
/// finger slips); any transposition or missing letter.
fn edits1(w: &[char], alphabet: &[char], layout: &Layout, out: &mut HashSet<String>) {
    let n = w.len();
    let s = |v: Vec<char>| v.into_iter().collect::<String>();
    for i in 0..n {
        let extra = (i > 0 && (w[i] == w[i - 1] || layout.near(w[i], w[i - 1])))
            || (i + 1 < n && (w[i] == w[i + 1] || layout.near(w[i], w[i + 1])));
        if extra {
            out.insert(s([&w[..i], &w[i + 1..]].concat()));
        }
    }
    for i in 0..n.saturating_sub(1) {
        let mut v = w.to_vec();
        v.swap(i, i + 1);
        out.insert(s(v));
    }
    for i in 0..n {
        for &c in alphabet {
            if c != w[i] && layout.near(w[i], c) {
                let mut v = w.to_vec();
                v[i] = c;
                out.insert(s(v));
            }
        }
    }
    for i in 0..=n {
        for &c in alphabet {
            let mut v = w[..i].to_vec();
            v.push(c);
            v.extend_from_slice(&w[i..]);
            out.insert(s(v));
        }
    }
}

/// Second step for two slips: no missing letters, or there would be too many candidates.
fn edits_cheap(w: &[char], alphabet: &[char], layout: &Layout, out: &mut HashSet<String>) {
    let n = w.len();
    let s = |v: Vec<char>| v.into_iter().collect::<String>();
    for i in 0..n.saturating_sub(1) {
        let mut v = w.to_vec();
        v.swap(i, i + 1);
        out.insert(s(v));
    }
    for i in 0..n {
        if (i > 0 && (w[i] == w[i - 1] || layout.near(w[i], w[i - 1])))
            || (i + 1 < n && (w[i] == w[i + 1] || layout.near(w[i], w[i + 1])))
        {
            out.insert(s([&w[..i], &w[i + 1..]].concat()));
        }
        for &c in alphabet {
            if c != w[i] && layout.near(w[i], c) {
                let mut v = w.to_vec();
                v[i] = c;
                out.insert(s(v));
            }
        }
    }
}

fn pick(d: &Language, cands: &HashSet<String>, typed: &str, min_ppm: f64, ratio: f64) -> Option<String> {
    let mut scored: Vec<(f64, &String)> = cands
        .iter()
        .filter(|c| c.as_str() != typed && !c.starts_with('\'') && !c.ends_with('\''))
        .filter_map(|c| d.get(c).filter(|e| e.in_dict && !e.nosuggest).map(|e| (e.ppm, c)))
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap().then(a.1.cmp(b.1)));
    let best = scored.first()?;
    let second = scored.get(1).map_or(0.0, |s| s.0);
    (best.0 >= min_ppm && best.0 >= ratio * second).then(|| best.1.clone())
}

/// A left out apostrophe: "здоровя" -> "здоров'я". It is written only before these letters, so a word
/// that exists with it and not without it needs no further proof, however short or rare it is.
pub fn apostrophe(d: &Language, word: &str) -> Option<String> {
    let w = word.to_lowercase();
    if d.get(&w).map_or(false, |e| e.in_dict) {
        return None;
    }
    let mut found = w.char_indices().skip(1).filter(|(_, c)| "яюєї".contains(*c)).filter_map(|(i, _)| {
        let fixed = format!("{}'{}", &w[..i], &w[i..]);
        d.get(&fixed).filter(|e| e.in_dict && !e.nosuggest).map(|_| fixed)
    });
    found.next().filter(|_| found.next().is_none())
}

pub fn correct(d: &Language, word: &str, layout: &Layout, caution: Caution) -> Option<String> {
    let w = word.to_lowercase();
    if d.is_known(&w, KNOWN_PPM) {
        return None;
    }
    let r = rules(caution);
    let chars: Vec<char> = w.chars().collect();
    let alphabet = &d.alphabet;
    let mut e1 = HashSet::new();
    edits1(&chars, alphabet, layout, &mut e1);
    let any1 = e1.iter().any(|c| d.get(c).map_or(false, |e| e.in_dict));
    if any1 {
        return pick(d, &e1, &w, r.min_ppm, r.ratio);
    }
    if !r.two || chars.len() < 6 {
        return None;
    }
    let mut e2 = HashSet::new();
    for c in &e1 {
        let cs: Vec<char> = c.chars().collect();
        edits_cheap(&cs, alphabet, layout, &mut e2);
    }
    pick(d, &e2, &w, r.min_ppm * 3.0, r.ratio * 2.0)
}
