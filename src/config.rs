//! Settings: config.toml (written by the user) plus settings.json (changes made in the panel).

use crate::data::xdg;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Caution {
    Low,
    Normal,
    High,
}

impl Caution {
    pub fn from_name(s: &str) -> Option<Caution> {
        match s {
            "low" => Some(Caution::Low),
            "normal" => Some(Caution::Normal),
            "high" => Some(Caution::High),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hotkey: String,
    pub auto: bool,
    pub spellcheck: bool,
    pub short_words: bool,
    pub caution: Caution,
    pub min_word_length: usize,
    pub spell_min_length: usize,
    pub exclude_classes: Vec<String>,
    pub auto_exclude_classes: Vec<String>,
    pub exceptions: Vec<String>,
    /// Layout -> language, where the catalogue default does not fit: { us = "de" }.
    pub languages: HashMap<String, String>,
    /// Interface language of the panel: "auto" or a language code.
    pub ui_language: String,
    /// Programs (lower case class) switched on or off in the panel, whatever the lists above say.
    #[serde(skip)]
    pub apps: HashMap<String, bool>,
    pub history: bool,
    pub type_delay_ms: u64,
    pub layout_switch_delay_ms: u64,
    pub max_buffer: usize,
}

impl Default for Config {
    fn default() -> Self {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect();
        Config {
            hotkey: "rightctrl".into(),
            auto: true,
            spellcheck: true,
            short_words: true,
            caution: Caution::Normal,
            min_word_length: 3,
            spell_min_length: 5,
            exclude_classes: s(&["org.keepassxc.KeePassXC", "KeePassXC", "1Password", "Bitwarden", "steam", "gamescope"]),
            auto_exclude_classes: s(&[
                "kitty", "foot", "footclient", "alacritty", "org.wezfurlong.wezterm", "com.mitchellh.ghostty",
                "xterm", "konsole", "org.gnome.ptyxis", "code", "code-oss", "codium", "vscodium", "dev.zed.zed",
                "neovide", "jetbrains-*",
            ]),
            exceptions: Vec::new(),
            languages: HashMap::new(),
            ui_language: "auto".into(),
            apps: HashMap::new(),
            history: true,
            type_delay_ms: 6,
            layout_switch_delay_ms: 60,
            max_buffer: 256,
        }
    }
}

/// What the panel can change; kept apart from config.toml.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Overrides {
    pub auto: Option<bool>,
    pub spellcheck: Option<bool>,
    pub short_words: Option<bool>,
    pub caution: Option<Caution>,
    pub hotkey: Option<String>,
    pub ui_language: Option<String>,
    pub apps: HashMap<String, bool>,
}

pub fn config_path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("mislay/config.toml")
}
pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("mislay")
}
pub fn overrides_path() -> PathBuf {
    state_dir().join("settings.json")
}
pub fn exceptions_path() -> PathBuf {
    state_dir().join("exceptions.txt")
}

pub fn load(path: &PathBuf) -> Result<Config, String> {
    let mut cfg: Config = match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?,
        Err(_) => Config::default(),
    };
    if let Ok(text) = std::fs::read_to_string(overrides_path()) {
        if let Ok(o) = serde_json::from_str::<Overrides>(&text) {
            apply(&mut cfg, &o);
        }
    }
    if crate::keymap::hotkey_code(&cfg.hotkey).is_none() {
        return Err(format!("unknown hotkey {:?}, use one of: {}", cfg.hotkey, crate::keymap::HOTKEY_NAMES.join(", ")));
    }
    for v in [&mut cfg.exclude_classes, &mut cfg.auto_exclude_classes, &mut cfg.exceptions] {
        for x in v.iter_mut() {
            *x = x.to_lowercase();
        }
    }
    Ok(cfg)
}

pub fn apply(cfg: &mut Config, o: &Overrides) {
    if let Some(v) = o.auto { cfg.auto = v }
    if let Some(v) = o.spellcheck { cfg.spellcheck = v }
    if let Some(v) = o.short_words { cfg.short_words = v }
    if let Some(v) = o.caution { cfg.caution = v }
    if let Some(v) = &o.ui_language { cfg.ui_language = v.clone() }
    cfg.apps = o.apps.clone();
    if let Some(v) = &o.hotkey {
        if crate::keymap::hotkey_code(v).is_some() {
            cfg.hotkey = v.clone();
        }
    }
}

fn load_overrides() -> Overrides {
    std::fs::read_to_string(overrides_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_overrides(o: &Overrides) -> Result<(), String> {
    std::fs::create_dir_all(state_dir()).map_err(|e| e.to_string())?;
    std::fs::write(overrides_path(), serde_json::to_string_pretty(o).unwrap()).map_err(|e| e.to_string())
}

/// Switch corrections on or off in a program; None: as config.toml says.
pub fn save_app(class: &str, on: Option<bool>) -> Result<(), String> {
    let mut o = load_overrides();
    let class = class.to_lowercase();
    match on {
        Some(on) => o.apps.insert(class, on),
        None => o.apps.remove(&class),
    };
    save_overrides(&o)
}

pub fn save_override(key: &str, value: &str) -> Result<(), String> {
    let mut o = load_overrides();
    let b = |v: &str| match v {
        "true" | "on" | "1" => Ok(true),
        "false" | "off" | "0" => Ok(false),
        _ => Err(format!("expected true or false, not {v:?}")),
    };
    match key {
        "auto" => o.auto = Some(b(value)?),
        "spellcheck" => o.spellcheck = Some(b(value)?),
        "short_words" => o.short_words = Some(b(value)?),
        "caution" => o.caution = Some(Caution::from_name(value).ok_or("caution: low, normal or high")?),
        "ui_language" => {
            if value != "auto" && !(value.len() <= 8 && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
                return Err("ui_language: auto or a language code".into());
            }
            o.ui_language = Some(value.into())
        }
        "hotkey" => {
            crate::keymap::hotkey_code(value).ok_or_else(|| format!("hotkey: {}", crate::keymap::HOTKEY_NAMES.join(", ")))?;
            o.hotkey = Some(value.into())
        }
        _ => return Err(format!("unknown setting {key:?}")),
    }
    save_overrides(&o)
}
