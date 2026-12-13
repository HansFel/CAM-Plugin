//! The window's languages. The English text in the code is the key; each other language is a
//! catalog `locales/<code>.json` mapping that English text to its translation, with the same
//! `{name}` placeholders. A text a catalog lacks stays English.
//!
//! The language is chosen in the window ("Automatic" by default): SolidCraft's own language when
//! it has one set, else the system's, else English. The choice is kept in FCam-Window's settings
//! file (see [`settings_file`]).

use std::collections::HashMap;
use std::fmt::Display;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The languages the window speaks: code, own name, catalog (`None`: English, the source).
const LANGUAGES: &[(&str, &str, Option<&str>)] = &[("en", "English", None), ("de", "Deutsch", Some(include_str!("../locales/de.json")))];

/// The index into [`LANGUAGES`] of the language the window shows now.
static CURRENT: AtomicUsize = AtomicUsize::new(0);

fn catalogs() -> &'static [Option<HashMap<String, String>>] {
    static PARSED: OnceLock<Vec<Option<HashMap<String, String>>>> = OnceLock::new();
    PARSED.get_or_init(|| {
        LANGUAGES
            .iter()
            .map(|(code, _, text)| {
                text.map(|t| serde_json::from_str(t).unwrap_or_else(|e| panic!("locales/{code}.json is not a JSON object of texts: {e}")))
            })
            .collect()
    })
}

/// The languages to choose from: `(code, own name)`.
pub fn languages() -> impl Iterator<Item = (&'static str, &'static str)> {
    LANGUAGES.iter().map(|(code, name, _)| (*code, *name))
}

/// Shows the window in language `code` from now on; an unknown code is English.
pub fn set(code: &str) {
    CURRENT.store(index(code).unwrap_or(0), Ordering::Relaxed);
}

/// The index of the language `code` names: exactly (`pt-BR`), else by its language alone (`de`
/// for `de-AT`), ignoring case and `_` for `-`.
fn index(code: &str) -> Option<usize> {
    let code = code.trim().replace('_', "-").to_ascii_lowercase();
    let primary = code.split('-').next().unwrap_or_default().to_owned();
    LANGUAGES
        .iter()
        .position(|(c, _, _)| c.eq_ignore_ascii_case(&code))
        .or_else(|| LANGUAGES.iter().position(|(c, _, _)| c.eq_ignore_ascii_case(&primary)))
}

/// `text` in the language shown now.
pub fn tr(text: &'static str) -> &'static str {
    tr_in(CURRENT.load(Ordering::Relaxed), text)
}

/// `text` in language number `lang` of [`LANGUAGES`].
fn tr_in(lang: usize, text: &'static str) -> &'static str {
    match catalogs().get(lang).and_then(Option::as_ref).and_then(|c| c.get(text)) {
        Some(t) => t.as_str(),
        None => text,
    }
}

/// `text` in language `code`, whatever the window shows.
#[cfg(test)]
pub fn tr_for(code: &str, text: &'static str) -> &'static str {
    tr_in(index(code).unwrap_or(0), text)
}

/// `template` with each `{name}` replaced by its value; an unknown name stays as it is.
pub fn fill(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        match after.split_once('}') {
            Some((name, tail)) if args.iter().any(|(k, _)| *k == name) => {
                let (_, value) = args.iter().find(|(k, _)| *k == name).expect("found above");
                out.push_str(&value.to_string());
                rest = tail;
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A UI text in the window's language: `t!("Change")`, or with values for its placeholders,
/// `t!("Job “{name}”", name = job.name)`.
#[macro_export]
macro_rules! t {
    ($text:literal) => {
        $crate::i18n::tr($text)
    };
    ($text:literal, $($key:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::fill($crate::i18n::tr($text), &[$((stringify!($key), &$value as &dyn std::fmt::Display)),+])
    };
}

/// Marks a text for the catalogs where it cannot be looked up yet (a `const`); show it with
/// [`tr`].
#[macro_export]
macro_rules! n {
    ($text:literal) => {
        $text
    };
}

/// What the window is set to: a language code, or `auto`.
pub const AUTO: &str = "auto";

/// The language "automatic" means: SolidCraft's, when it has one set; else the system's; else
/// English.
pub fn automatic() -> &'static str {
    let wanted = solidcraft_language().filter(|l| l != "system").or_else(sys_locale::get_locale);
    wanted.and_then(|l| index(&l)).map_or("en", |i| LANGUAGES[i].0)
}

/// Applies `choice` (`auto` or a code) and says which language that is.
pub fn apply(choice: &str) -> &'static str {
    let code = if choice == AUTO { automatic() } else { LANGUAGES[index(choice).unwrap_or(0)].0 };
    set(code);
    code
}

/// SolidCraft's language setting (`system` or a code), from the preferences it keeps in its
/// `app.ron`. Unreadable, missing or not there: `None`.
fn solidcraft_language() -> Option<String> {
    let text = solidcraft_settings().into_iter().find_map(|p| std::fs::read_to_string(p).ok())?;
    language_in(&text)
}

/// The value of the first `"language":"…"` in SolidCraft's settings text; the preferences are
/// stored there as escaped JSON (`\"language\":\"de\"`).
fn language_in(text: &str) -> Option<String> {
    let plain = text.replace("\\\"", "\"");
    let at = plain.find("\"language\"")?;
    let rest = plain[at + "\"language\"".len()..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let value = &rest[..rest.find('"')?];
    (!value.is_empty() && value.len() <= 35).then(|| value.to_owned())
}

/// Where SolidCraft may keep its `app.ron`, most likely first.
fn solidcraft_settings() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(d) = std::env::var_os("APPDATA") {
        out.push(PathBuf::from(d).join("SolidCraft").join("data").join("app.ron"));
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let data = std::env::var_os("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from);
        for name in ["SolidCraft", "solidcraft"] {
            out.push(data.join(name).join("app.ron"));
        }
        out.push(home.join("Library/Application Support/SolidCraft/app.ron"));
    }
    out
}

/// FCam-Window's own settings file: `%APPDATA%\FCam\window.json`, or
/// `$XDG_CONFIG_HOME/fcam/window.json` (`~/.config/...`). Settings kept under the old name
/// `fenster.json` (FCam-Fenster up to 0.60) are taken over once.
pub fn settings_file() -> Option<PathBuf> {
    let dir = if let Some(d) = std::env::var_os("APPDATA") {
        PathBuf::from(d).join("FCam")
    } else {
        let config =
            std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        config.join("fcam")
    };
    Some(settings_in(&dir))
}

/// `window.json` in `dir`, copied from `fenster.json` there first when only that one exists.
fn settings_in(dir: &std::path::Path) -> PathBuf {
    let path = dir.join("window.json");
    let old = dir.join("fenster.json");
    if !path.exists() && old.exists() {
        let _ = std::fs::copy(&old, &path);
    }
    path
}

/// The language the window is set to (`auto` when nothing is saved).
pub fn saved_choice() -> String {
    saved_setting("language").unwrap_or_else(|| AUTO.to_owned())
}

/// Keeps `choice` as the window's language; the other settings in the file stay.
pub fn save_choice(choice: &str) -> Result<(), String> {
    save_setting("language", choice)
}

/// A text setting `key` kept in [`settings_file`], if saved.
pub fn saved_setting(key: &str) -> Option<String> {
    let saved = settings_file().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    saved.and_then(|v| v.get(key).and_then(|l| l.as_str()).map(str::to_owned))
}

/// Keeps the text setting `key` in [`settings_file`]; the other settings in the file stay.
pub fn save_setting(key: &str, value: &str) -> Result<(), String> {
    let path = settings_file().ok_or_else(|| "no folder for FCam-Window's settings".to_owned())?;
    let mut settings = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    settings[key] = serde_json::json!(value);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests;
