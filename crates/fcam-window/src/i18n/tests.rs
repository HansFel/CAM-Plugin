//! The catalogs against the code, and how the language is found.

use super::{LANGUAGES, catalogs, fill, index, language_in, settings_in, tr_for};
use std::collections::BTreeSet;

/// Every `t!("…")` text in the window's source files (not their tests).
fn texts_in_code() -> BTreeSet<String> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut texts = BTreeSet::new();
    let mut files = vec![dir];
    while let Some(path) = files.pop() {
        if path.is_dir() {
            files.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy();
        if !name.ends_with(".rs") || name == "tests.rs" || name == "i18n.rs" {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        // `t!(` and `n!(` as whole words (not the end of `format!(` or `println!(`).
        let starts: Vec<usize> = source
            .match_indices("t!(")
            .chain(source.match_indices("n!("))
            .map(|(at, _)| at)
            .filter(|&at| at == 0 || !source[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_'))
            .collect();
        for at in starts {
            let rest = &source[at + 3..];
            let Some(open) = rest.trim_start().strip_prefix('"') else { continue };
            let mut text = String::new();
            let mut chars = open.chars();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => match chars.next() {
                        Some('n') => text.push('\n'),
                        Some(other) => text.push(other),
                        None => break,
                    },
                    c => text.push(c),
                }
            }
            texts.insert(text);
        }
    }
    texts
}

/// The `{name}` placeholders of a text.
fn placeholders(text: &str) -> BTreeSet<&str> {
    text.split('{').skip(1).filter_map(|s| s.split_once('}').map(|(name, _)| name)).collect()
}

#[test]
fn every_catalog_translates_exactly_the_texts_of_the_code_with_their_placeholders() {
    let code = texts_in_code();
    assert!(code.len() > 100, "the scan found the texts ({})", code.len());
    for ((lang, _, _), catalog) in LANGUAGES.iter().zip(catalogs()) {
        let Some(catalog) = catalog else { continue };
        let missing: Vec<&String> = code.iter().filter(|t| !catalog.contains_key(*t)).collect();
        assert!(missing.is_empty(), "locales/{lang}.json lacks {} texts: {missing:#?}", missing.len());
        let unused: Vec<&String> = catalog.keys().filter(|k| !code.contains(*k)).collect();
        assert!(unused.is_empty(), "locales/{lang}.json has texts the code no longer uses: {unused:#?}");
        for (english, translated) in catalog {
            assert_eq!(placeholders(english), placeholders(translated), "{lang}: the placeholders of {english:?}");
            assert!(!translated.trim().is_empty(), "{lang}: {english:?} is translated as nothing");
        }
    }
}

#[test]
fn a_language_is_found_by_its_code_or_by_its_language_alone() {
    assert_eq!(index("de").map(|i| LANGUAGES[i].0), Some("de"));
    assert_eq!(index("de-AT").map(|i| LANGUAGES[i].0), Some("de"));
    assert_eq!(index("DE_at").map(|i| LANGUAGES[i].0), Some("de"));
    assert_eq!(index("en-GB").map(|i| LANGUAGES[i].0), Some("en"));
    assert_eq!(index("xx"), None);
    assert_eq!(tr_for("de", "Change"), "Ändern");
    assert_eq!(tr_for("en", "Change"), "Change");
    assert_eq!(tr_for("xx", "Change"), "Change", "an unknown language is English");
}

#[test]
fn placeholders_are_filled_and_unknown_ones_stay() {
    assert_eq!(fill("T{from} is now T{to}", &[("from", &3), ("to", &"5")]), "T3 is now T5");
    assert_eq!(fill("{a} and {b}", &[("a", &1)]), "1 and {b}");
    assert_eq!(fill("no {brace", &[]), "no {brace");
}

#[test]
fn solidcrafts_language_is_read_from_its_escaped_settings() {
    let ron = r#"(prefs: "{\"keyboard_profile\":\"solidcraft\",\"language\":\"de\",\"layout\":1}")"#;
    assert_eq!(language_in(ron).as_deref(), Some("de"));
    assert_eq!(language_in(r#"{"language": "system"}"#).as_deref(), Some("system"));
    assert_eq!(language_in(r#"{"language": ""}"#), None);
    assert_eq!(language_in("nothing here"), None);
}

#[test]
fn settings_kept_as_fenster_json_are_taken_over_once() {
    let dir = std::env::temp_dir().join(format!("fcam-window-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fenster.json"), r#"{"language":"de"}"#).unwrap();
    let path = settings_in(&dir);
    assert_eq!(path, dir.join("window.json"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"{"language":"de"}"#);
    // Once there, window.json wins; the old file is left alone.
    std::fs::write(&path, r#"{"language":"en"}"#).unwrap();
    assert_eq!(std::fs::read_to_string(settings_in(&dir)).unwrap(), r#"{"language":"en"}"#);
    let _ = std::fs::remove_dir_all(&dir);
}
