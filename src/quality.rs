//! `mislay lang test`: how well a language works next to English, before it enters the catalogue.

use crate::config::Config;
use crate::engine::Engine;
use crate::keymap::{Layout, UNKNOWN};
use crate::{lang, spell};
use std::collections::HashSet;
use std::rc::Rc;

pub fn report(code: &str, layout: Option<&str>) -> Result<(), String> {
    let info = lang::find(code).ok_or_else(|| format!("unknown language {code:?}"))?;
    let name = layout.unwrap_or(&info.layouts[0]);
    let mut e = Engine::new(Config::default(), HashSet::new());
    let new = |n: &str, c: &str| Layout::new(n, "", Some(c.to_string())).ok_or(format!("unknown layout {n}"));
    e.set_layouts(vec![new("us", "en")?, new(name, code)?]);
    for c in ["en", code] {
        e.langs.insert(c.into(), Rc::new(lang::load(c)?));
    }
    for (meant, c) in [(0, "en"), (1, code)] {
        let l = e.langs[c].clone();
        let mut common: Vec<(f64, String)> = Vec::new();
        let mut rare: Vec<String> = Vec::new();
        l.each(|w, entry| {
            let n = w.chars().count();
            if entry.in_dict && !entry.nosuggest && entry.ppm >= 3.0 && n >= 3 {
                common.push((entry.ppm, w.to_string()));
            } else if !entry.in_dict && n >= 4 {
                rare.push(w.to_string());
            }
        });
        common.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
        common.truncate(5000);

        // the right word in the wrong layout: should be switched
        let (mut same, mut total, mut hit, mut missed) = (0, 0, 0, Vec::new());
        for (_, w) in &common {
            let Some(keys) = e.layouts[meant].keys_for(w) else { continue };
            let wrong = e.layouts[1 - meant].render(&keys);
            if &wrong == w || wrong.contains(UNKNOWN) {
                same += 1;
                continue;
            }
            total += 1;
            if e.best_layout(&keys, 1 - meant) == Some(meant) {
                hit += 1;
            } else if missed.len() < 8 {
                missed.push(format!("{wrong}>{w}"));
            }
        }
        // names and slang in the right layout: should be left alone
        let mut bad = Vec::new();
        let mut respelled = Vec::new();
        let mut checked = 0;
        for w in &rare {
            let Some(keys) = e.layouts[meant].keys_for(w) else { continue };
            checked += 1;
            if e.best_layout(&keys, meant).is_some() {
                bad.push(w.clone());
            } else if e.known(w) || w.chars().count() < e.cfg.spell_min_length {
            } else if let Some(f) = spell::correct(&l, w, &e.layouts[meant], e.cfg.caution) {
                respelled.push(format!("{w}>{f}"));
            }
        }
        let mut real = Vec::new();
        for (_, w) in &common {
            if e.layouts[meant].keys_for(w).map_or(false, |k| e.best_layout(&k, meant).is_some()) {
                real.push(w.clone());
            }
        }
        // typical slips: two swapped letters, a missing letter
        let (mut typos, mut fixed, mut wrong) = (0, 0, Vec::new());
        for (i, (_, w)) in common.iter().enumerate().filter(|(_, (_, w))| w.chars().count() >= 6) {
            let mut c: Vec<char> = w.chars().collect();
            let at = 1 + i % (c.len() - 3);
            if i % 2 == 0 { c.swap(at, at + 1) } else { c.remove(at); }
            let t: String = c.into_iter().collect();
            if &t == w || e.known(&t) {
                continue;
            }
            typos += 1;
            match spell::correct(&l, &t, &e.layouts[meant], e.cfg.caution) {
                Some(f) if &f == w => fixed += 1,
                Some(f) => wrong.push(format!("{t}>{f}")),
                None => {}
            }
        }
        let pct = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
        println!("{c} on {}", e.layouts[meant].name);
        println!("  wrong layout fixed   {:5.1}% of {total} ({same} look the same or cannot be converted)  missed: {}", pct(hit, total), missed.join(" "));
        println!("  switched by mistake  {:5.1}% of {checked} words outside the dictionary  {}", pct(bad.len(), checked), bad[..bad.len().min(8)].join(" "));
        println!("  real words switched  {:5} of {}  {}", real.len(), common.len(), real[..real.len().min(25)].join(" "));
        println!("  respelled            {:5.1}% of them  {}", pct(respelled.len(), checked), respelled[..respelled.len().min(8)].join(" "));
        println!("  typos fixed          {:5.1}% of {typos}, fixed wrongly {:.1}%  {}", pct(fixed, typos), pct(wrong.len(), typos), wrong[..wrong.len().min(6)].join(" "));
    }
    Ok(())
}
