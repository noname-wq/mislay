//! The language catalogue (languages.json) and installing packs from their original sources.
//!
//! Nothing is downloaded until the user asks. Files come from pinned commits, are checked against
//! known SHA-256 sums, and the pack is then built on this machine.

use crate::data::{self, xdg, Language};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

#[derive(Debug, Deserialize)]
pub struct Source {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Deserialize)]
pub struct LangInfo {
    pub code: String,
    /// The language's own name for itself.
    pub name: String,
    /// XKB layouts this language is the default for.
    pub layouts: Vec<String>,
    pub alphabet: String,
    /// Common one- and two-letter words; taken from frequencies when empty.
    #[serde(default)]
    pub short: String,
    /// Ordinary nouns start with a capital, so capitals do not mean a proper name.
    #[serde(default)]
    pub capital_nouns: bool,
    /// Words are freely joined together.
    #[serde(default)]
    pub compounds: bool,
    pub dic: Source,
    pub aff: Source,
    pub freq: Source,
}

impl LangInfo {
    pub fn download_size(&self) -> u64 {
        self.dic.size + self.aff.size + self.freq.size
    }
}

#[derive(Deserialize)]
struct Sources {
    dictionaries: String,
    frequencies: String,
}

#[derive(Deserialize)]
struct Catalog {
    sources: Sources,
    languages: Vec<LangInfo>,
}

fn catalog() -> &'static Catalog {
    static C: OnceLock<Catalog> = OnceLock::new();
    C.get_or_init(|| serde_json::from_str(include_str!("../languages.json")).expect("languages.json"))
}

pub fn all() -> &'static [LangInfo] {
    &catalog().languages
}

pub fn find(code: &str) -> Option<&'static LangInfo> {
    all().iter().find(|l| l.code == code)
}

pub fn for_layout(layout: &str) -> Option<&'static LangInfo> {
    all().iter().find(|l| l.layouts.iter().any(|x| x == layout))
}

// ---------------------------------------------------------------- installed packs

/// Where this user's packs live.
fn user_dir() -> PathBuf {
    std::env::var_os("MISLAY_DATA").map(PathBuf::from).unwrap_or_else(|| xdg("XDG_DATA_HOME", ".local/share").join("mislay")).join("lang")
}

/// The folder of an installed pack; distributions may ship packs in /usr/share/mislay.
pub fn installed_dir(code: &str) -> Option<PathBuf> {
    [user_dir(), PathBuf::from("/usr/share/mislay/lang")]
        .into_iter()
        .map(|d| d.join(code))
        .find(|d| d.join("words.fst").exists() && d.join("model.json.gz").exists())
}

pub fn load(code: &str) -> Result<Language, String> {
    let info = find(code).ok_or_else(|| format!("unknown language {code:?}"))?;
    let dir = installed_dir(code).ok_or_else(|| format!("{code} is not installed"))?;
    Language::load(info, &dir)
}

pub fn remove(code: &str) -> Result<(), String> {
    let info = find(code).ok_or_else(|| format!("unknown language {code:?}"))?;
    let dir = user_dir().join(&info.code);
    if !dir.exists() {
        return Err(format!("{code} is not installed"));
    }
    std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let o = cmd.output().map_err(|e| format!("{name}: {e}"))?;
    if !o.status.success() {
        return Err(format!("{name}: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

fn check_sum(file: &Path, src: &Source) -> Result<(), String> {
    let out = run(Command::new("sha256sum").arg("--").arg(file))?;
    if out.trim_start_matches('\\').split_whitespace().next() != Some(src.sha256.as_str()) {
        return Err(format!("{}: checksum does not match, nothing was installed", src.path));
    }
    Ok(())
}

/// Download (or take from `from`), verify and build a pack. `step` gets "download", then "build".
pub fn install(code: &str, from: Option<&Path>, step: &mut dyn FnMut(&str)) -> Result<usize, String> {
    let info = find(code).ok_or_else(|| format!("unknown language {code:?}"))?;
    let base = user_dir();
    let tmp = base.join(format!(".{code}.{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let result = (|| {
        step("download");
        let s = &catalog().sources;
        let mut files = Vec::new();
        for (url, src) in [(&s.dictionaries, &info.dic), (&s.dictionaries, &info.aff), (&s.frequencies, &info.freq)] {
            let name = src.path.rsplit('/').next().unwrap_or(&src.path);
            let file = match from {
                Some(dir) => dir.join(name),
                None => {
                    let file = tmp.join(name);
                    run(Command::new("curl")
                        .args(["-fsSL", "--proto", "=https", "--connect-timeout", "15", "--retry", "2", "--max-filesize"])
                        .arg((src.size + 1).to_string())
                        .arg("-o")
                        .arg(&file)
                        .arg(format!("{url}{}", src.path)))?;
                    file
                }
            };
            check_sum(&file, src)?;
            files.push(file);
        }
        step("build");
        let pack = tmp.join("pack");
        let n = data::build(info, &files[0], &files[1], &files[2], &pack)?;
        Language::load(info, &pack)?; // never replace a working pack with a broken one
        let dest = base.join(code);
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&pack, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        Ok(n)
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    result
}
