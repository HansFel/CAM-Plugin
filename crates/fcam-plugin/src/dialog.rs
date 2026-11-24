//! The dialog hook (`dialog@0.1`, `update-fields`): while a dialog is open the app sends its
//! current values, and FCam answers with hints and computed defaults. It runs as a read entry and
//! never edits; anything it cannot work out leaves the fields as they are (an empty reply).
//!
//! - `tool`: with a material and a diameter, the starting feed and spindle speed for that tool, as
//!   defaults: exactly what the entry fills an empty feed and speed with, so a script that leaves
//!   them out gets the same tool as before.
//! - `setup`: an existing setup's post and work offset as defaults, so the manifest defaults do
//!   not reset them; the host never overwrites a field the user deliberately edited. Integration
//!   enables `dialog_hook` on `setup` and lets the manifest test accept that entry alongside `tool`
//!   and operation entries; neither shared file is changed here.
//! - The operation entries: which tool the chosen number is in the job (or that the job lacks
//!   it), as a hint on `tool_number`, and a hint on `job` when the design has no job of that name.

use crate::{EntryError, Host, OPERATION_ENTRIES, job, refuse};
use serde_json::{Map, Value, json};

/// Hints are at most 1024 bytes (the app's limit); FCam's are far shorter.
const MAX_HINT: usize = 1000;

/// The reply to `update-fields` for `entry` with the dialog's `values` (a JSON object).
pub(crate) fn update_fields(host: &mut dyn Host, entry: &str, values: &str) -> Result<String, EntryError> {
    let values: Value = serde_json::from_str(values).map_err(|e| refuse("values", format!("not JSON: {e}")))?;
    let Value::Object(values) = values else {
        return Err(refuse("values", "the values must be a JSON object"));
    };
    let reply = match entry {
        "tool" => tool_fields(&values),
        "setup" => setup_fields(host, &values).unwrap_or_default(),
        // The app runs the hook before a script's call too, and a failed hook fails that call:
        // a design FCam can't read gives no hint instead.
        e if OPERATION_ENTRIES.contains(&e) => operation_fields(host, &values).unwrap_or_default(),
        _ => Map::new(),
    };
    serde_json::to_string(&Value::Object(reply)).map_err(|e| refuse("values", e.to_string()))
}

fn hint(text: String) -> String {
    if text.len() <= MAX_HINT {
        return text;
    }
    let mut end = MAX_HINT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// The starting feed and speed as defaults of `feed` and `spindle_rpm`, when the material and
/// the tool give them.
fn tool_fields(values: &Map<String, Value>) -> Map<String, Value> {
    let mut reply = Map::new();
    if let Some((feed, rpm, material)) = job::suggested_speeds(values) {
        let note = hint(format!("Startwert für {material}: F{} · S{}", job::mm(feed), job::mm(rpm)));
        reply.insert("feed".into(), json!({"default": feed, "hint": note}));
        reply.insert("spindle_rpm".into(), json!({"default": rpm, "hint": note}));
    }
    reply
}

/// An existing setup's post and work offset as dialog defaults. SolidCraft protects a field the
/// user edits from later replies, so choosing another post deliberately still wins.
fn setup_fields(host: &mut dyn Host, values: &Map<String, Value>) -> Result<Map<String, Value>, EntryError> {
    let mut reply = Map::new();
    if values.get("new").and_then(Value::as_bool) == Some(true) {
        return Ok(reply);
    }
    let name = values.get("job").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
    let Some(name) = name else { return Ok(reply) };
    let document = job::read_document(host)?;
    let Some(found) = job::from_document(&document, name) else { return Ok(reply) };
    let Ok(found) = found else { return Ok(reply) };
    let wanted = values.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&found.current);
    let Some(setup) = found.setups.iter().find(|s| s.name == wanted) else { return Ok(reply) };
    reply.insert("post".into(), json!({"default": setup.post}));
    reply.insert("work_offset".into(), json!({"default": setup.work_offset.unwrap_or(0)}));
    Ok(reply)
}

/// What the chosen tool number is in the job, as a hint; a job the design lacks, as a hint on
/// `job`.
fn operation_fields(host: &mut dyn Host, values: &Map<String, Value>) -> Result<Map<String, Value>, EntryError> {
    let mut reply = Map::new();
    let name = values.get("job").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
    let Some(name) = name else { return Ok(reply) };
    let document = job::read_document(host)?;
    let Some(found) = job::from_document(&document, name) else {
        reply.insert(
            "job".into(),
            json!({"hint": hint(format!("diese Konstruktion hat keinen Job `{name}`; mit „Aufspannung“ und „Neuer Job“ anlegen"))}),
        );
        return Ok(reply);
    };
    let Ok(found) = found else { return Ok(reply) };
    let Some(number) = values.get("tool_number").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()) else {
        return Ok(reply);
    };
    let text = match found.tools.iter().find(|t| t.number == number) {
        Some(tool) => format!("im Job: {}", job::tool_line(tool)),
        None => format!(
            "T{number} ist nicht im Job `{name}`: mit „Werkzeug“ anlegen; sonst nimmt die Bearbeitung es aus der Werkzeugliste, wenn es dort ist"
        ),
    };
    reply.insert("tool_number".into(), json!({"hint": hint(text)}));
    Ok(reply)
}

#[cfg(test)]
mod tests;
