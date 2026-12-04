use std::collections::BTreeMap;

use super::*;
use crate::testhost::Storage;
use crate::{execute_with, update_fields};

/// A design with FCam's data, a `cam` folder and FCam's per-user settings. `edit`: whether the
/// running entry may save settings (SolidCraft refuses it from read entries and the hook).
#[derive(Default)]
struct App {
    storage: Storage,
    files: BTreeMap<String, Vec<u8>>,
    settings: BTreeMap<String, String>,
    edit: bool,
    /// The dialog hook: no folder.
    hook: bool,
}

impl Host for App {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        self.storage.handle(command, &args).unwrap_or_else(|| Err(EntryError::host(command, "no model in this test")))
    }

    fn write_file(&mut self, _: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
        self.files.insert(path.into(), data.to_vec());
        Ok(())
    }

    fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        if self.hook {
            return Err(EntryError::host(job::READ_FILE, "no folder"));
        }
        self.files.get(path).cloned().ok_or_else(|| EntryError::host(job::READ_FILE, format!("{grant}: {path}: no such file")))
    }

    fn user_get(&mut self, key: &str) -> Result<Option<String>, EntryError> {
        Ok(self.settings.get(key).cloned())
    }

    fn user_set(&mut self, key: &str, json: &str) -> Result<(), EntryError> {
        if !self.edit {
            return Err(EntryError::host("user-storage.set", "denied: user-storage.set from a read entry"));
        }
        self.settings.insert(key.into(), json.into());
        Ok(())
    }
}

fn hook(app: &mut App, entry: &str, values: Value) -> Value {
    app.hook = true;
    let reply = serde_json::from_str(&update_fields(app, entry, &values.to_string()).unwrap()).unwrap();
    app.hook = false;
    reply
}

/// A job `Platte` with T1 Ø6 and T2 drill Ø5, and a library with T7 Ø10, T8 drill Ø8 and T120 Ø3.
fn platte() -> App {
    let mut app = App { edit: true, ..App::default() };
    execute_with(&mut app, "setup", r#"{"job": "Platte", "new": true}"#).unwrap();
    execute_with(&mut app, "tool", r#"{"job": "Platte", "number": 1, "diameter": 6}"#).unwrap();
    execute_with(&mut app, "tool", r#"{"job": "Platte", "number": 2, "kind": "drill", "diameter": 5}"#).unwrap();
    for (n, kind, d) in [(7, "flat_endmill", 10), (8, "drill", 8), (120, "flat_endmill", 3)] {
        let fields = json!({"ziel": "library", "action": "add", "number": n, "kind": kind, "diameter": d});
        execute_with(&mut app, "tool", &fields.to_string()).unwrap();
    }
    app
}

#[test]
fn the_dropdown_offers_the_tools_that_suit_the_setups_first_and_preselects_the_best() {
    let mut app = platte();
    assert!(app.settings.contains_key(MIRROR_KEY), "writing the library keeps its copy for the hook");
    let reply = hook(&mut app, "sketch", json!({"job": "Platte"}));
    // T120 suits too but is past the dropdown's numbers: "andere Nummer" reaches it.
    assert_eq!(reply["tool"]["choices"], json!(["1", "7", "other"]), "{reply}");
    assert_eq!(reply["tool"]["default"], "1");
    assert_eq!(reply["tool_number"]["value"], 1);
    let line = reply["tool"]["hint"].as_str().unwrap();
    assert!(line.starts_with("im Job: T1 flat_endmill Ø6"), "{line}");
    assert!(line.contains("passend auch: T7 Schaftfräser Ø10, T120 Schaftfräser Ø3"), "{line}");
    // A library tool: the line says it comes into the job.
    let reply = hook(&mut app, "sketch", json!({"job": "Platte", "tool": "7"}));
    assert!(reply["tool"]["hint"].as_str().unwrap().starts_with("Werkzeugliste, kommt in den Job: T7"), "{reply}");
    assert_eq!(reply["tool_number"]["value"], 7);
    // Drilling: the drills, and the hole entry may choose itself.
    let reply = hook(&mut app, "model-holes", json!({"job": "Platte"}));
    assert_eq!(reply["tool"]["choices"], json!(["auto", "2", "8", "other"]));
    assert_eq!(reply["tool"]["default"], "auto");
    assert!(reply.get("tool_number").is_none(), "{reply}");
    // Without a job: the library alone.
    let reply = hook(&mut app, "sketch", json!({}));
    assert_eq!(reply["tool"]["choices"], json!(["7", "other"]));
}

#[test]
fn a_chosen_tool_that_does_not_suit_stays_and_warns_and_a_scripts_number_is_followed() {
    let mut app = platte();
    let reply = hook(&mut app, "sketch", json!({"job": "Platte", "tool": "2"}));
    assert_eq!(reply["tool"]["choices"], json!(["1", "7", "2", "other"]));
    assert!(reply["tool"]["hint"].as_str().unwrap().starts_with("⚠ T2 ist ein Bohrer; hier passt Schaftfräser oder Torusfräser"), "{reply}");
    // A script's number without the dropdown: the default follows it.
    assert_eq!(hook(&mut app, "sketch", json!({"job": "Platte", "tool_number": 7}))["tool"]["default"], "7");
    let reply = hook(&mut app, "sketch", json!({"job": "Platte", "tool_number": 120}));
    assert_eq!(reply["tool"]["default"], "other");
    assert!(reply["tool_number"]["hint"].as_str().unwrap().contains("T120 ist nicht im Job"), "{reply}");
}

#[test]
fn the_hook_offers_the_library_from_its_copy_and_a_read_entry_keeps_the_copy() {
    let mut app = platte();
    // FCam-Fenster changed the file; a read entry reads it but may not save the copy.
    let mut lib = crate::library::load(&mut app).unwrap();
    lib.tools.retain(|t| t.number != 7);
    app.files.insert(crate::library::TOOLS_FILE.into(), serde_json::to_vec(&lib).unwrap());
    app.edit = false;
    crate::library::load(&mut app).unwrap();
    assert_eq!(hook(&mut app, "sketch", json!({"job": "Platte"}))["tool"]["choices"], json!(["1", "7", "other"]));
    // The next edit entry brings it up to date.
    app.edit = true;
    crate::library::load(&mut app).unwrap();
    assert_eq!(hook(&mut app, "sketch", json!({"job": "Platte"}))["tool"]["choices"], json!(["1", "other"]));
}

#[test]
fn the_entry_takes_the_dropdowns_number_and_records_it_as_before() {
    let mut fields = Map::new();
    fields.insert("tool".into(), json!("7"));
    fields.insert("tool_number".into(), json!(1));
    apply(&mut fields).unwrap();
    assert_eq!(Value::Object(fields), json!({"tool_number": 7}));
    let mut fields: Map<String, Value> = serde_json::from_value(json!({"tool": "auto", "tool_number": 3})).unwrap();
    apply(&mut fields).unwrap();
    assert_eq!(Value::Object(fields), json!({}));
    let mut fields: Map<String, Value> = serde_json::from_value(json!({"tool": "other", "tool_number": 120})).unwrap();
    apply(&mut fields).unwrap();
    assert_eq!(Value::Object(fields), json!({"tool_number": 120}));
    let mut fields: Map<String, Value> = serde_json::from_value(json!({"tool": "other"})).unwrap();
    assert_eq!(apply(&mut fields).unwrap_err().field, "tool_number");
    for wrong in [json!("100"), json!("0"), json!("T3"), json!(3)] {
        let mut fields: Map<String, Value> = serde_json::from_value(json!({"tool": wrong})).unwrap();
        assert_eq!(apply(&mut fields).unwrap_err().field, "tool", "{wrong}");
    }
    // A script without the dropdown: unchanged.
    let mut fields: Map<String, Value> = serde_json::from_value(json!({"tool_number": 120})).unwrap();
    apply(&mut fields).unwrap();
    assert_eq!(Value::Object(fields), json!({"tool_number": 120}));
}

#[test]
fn an_operations_form_opens_with_its_tool_in_the_dropdown() {
    let mut params: Map<String, Value> = serde_json::from_value(json!({"tool_number": 7})).unwrap();
    with_choice("sketch", &mut params);
    assert_eq!(params["tool"], "7");
    let mut params: Map<String, Value> = serde_json::from_value(json!({"tool_number": 120})).unwrap();
    with_choice("sketch", &mut params);
    assert_eq!(params["tool"], "other");
    let mut params = Map::new();
    with_choice("model-bore", &mut params);
    assert_eq!(params["tool"], "auto");
    let mut params = Map::new();
    with_choice("sketch", &mut params);
    assert!(params.is_empty());
}

#[test]
fn the_manifest_offers_every_operation_the_dropdown_before_its_number() {
    let m: Value = serde_json::from_str(include_str!("../../../plugin/plugin.json")).unwrap();
    let options: Vec<&str> = m["$defs"]["tool"]["oneOf"].as_array().unwrap().iter().map(|o| o["const"].as_str().unwrap()).collect();
    assert_eq!(options.len(), MAX_CHOICE as usize + 2);
    assert_eq!((options[0], options[1], options[99], options[100]), (AUTO, "1", "99", OTHER));
    assert!(options.len() <= 256, "a choice list holds at most 256 options");
    assert!(m["capabilities"].as_array().unwrap().iter().any(|c| c == "user-storage@0.1"));
    for e in m["runtime"]["entries"].as_array().unwrap() {
        let name = e["name"].as_str().unwrap();
        if !crate::OPERATION_ENTRIES.contains(&name) {
            continue;
        }
        let keys: Vec<&String> = e["input_schema"]["properties"].as_object().unwrap().keys().collect();
        let at = keys.iter().position(|k| *k == FIELD).unwrap_or_else(|| panic!("`{name}` has no tool dropdown"));
        assert_eq!(keys[at + 1], NUMBER, "`{name}`");
        assert!(e.get("dialog_hook").is_some(), "`{name}`: the hook narrows the dropdown");
    }
}
