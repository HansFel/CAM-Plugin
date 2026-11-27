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
//!   It also runs the setup entry on a [`Dry`] host, which reads the design and keeps every
//!   change to itself, so a refusal shows as "⚠" at its field while the user fills the dialog,
//!   not only after Run.
//! - The operation entries: which tool the chosen number is in the job (or that the job lacks
//!   it), as a hint on `tool_number`, and a hint on `job` when the design has no job of that name;
//!   a "Tiefe bis" pick the entry would refuse, with the setup's tool direction.
//!
//! The app's hook may not mark a field invalid, and its budget is small (250 ms, 10 M fuel, 16
//! MiB, also before a script's run, where a failed hook fails the run): the checks only read and
//! never plan a toolpath.

use crate::selection::DEPTH_AT;
use crate::turn::{Orientation, Turned};
use crate::{DEPTH_PICK_ENTRIES, EntryError, Host, OPERATION_ENTRIES, job, refuse, selection};
use serde_json::{Map, Value, json};

/// Hints are at most 1024 bytes (the app's limit); FCam's are far shorter.
const MAX_HINT: usize = 1000;
/// What a hint that warns starts with.
const WARN: &str = "⚠ ";
const MANIFEST: &str = include_str!("../../../plugin/plugin.json");

/// The dialog fields of `entry`, from its own line of the manifest (each entry is one line, so
/// an error or a hook call parses a few KiB, not the whole manifest).
fn properties(entry: &str) -> Option<Map<String, Value>> {
    let start = format!("{{\"name\":\"{entry}\"");
    let line = MANIFEST.lines().map(str::trim).find(|l| l.starts_with(&start))?;
    let parsed: Value = serde_json::from_str(line.trim_end_matches(',')).ok()?;
    parsed.pointer("/input_schema/properties")?.as_object().cloned()
}

/// A refusal as the app shows it: the reason after the dialog's name of the field at fault
/// (`Feld „Tiefe bis“: …`). A failed host command, or a field the dialog doesn't have, keeps
/// the reason alone.
pub(crate) fn explain(entry: &str, e: &EntryError) -> String {
    if e.command.is_some() {
        return e.reason.clone();
    }
    match properties(entry).as_ref().and_then(|p| p.get(&e.field)?.get("title")?.as_str().map(str::to_owned)) {
        Some(title) => format!("Feld „{title}“: {}", e.reason),
        None => e.reason.clone(),
    }
}

/// Whether a field with this `x-solidcraft-visible-when` condition is shown with `values`, as
/// the app decides it: `not`, `all`, `any`, and `eq` or `in` on another field.
fn shown(condition: Option<&Value>, values: &Map<String, Value>) -> bool {
    let Some(c) = condition else { return true };
    if let Some(inner) = c.get("not") {
        return !shown(Some(inner), values);
    }
    if let Some(list) = c.get("all").and_then(Value::as_array) {
        return list.iter().all(|i| shown(Some(i), values));
    }
    if let Some(list) = c.get("any").and_then(Value::as_array) {
        return list.iter().any(|i| shown(Some(i), values));
    }
    let value = c.get("field").and_then(Value::as_str).and_then(|f| values.get(f));
    match (c.get("eq"), c.get("in").and_then(Value::as_array)) {
        (Some(want), _) => value == Some(want),
        (_, Some(list)) => value.is_some_and(|v| list.contains(v)),
        _ => true,
    }
}

/// `values` without the fields the dialog hides now: the app does not send those on Run.
fn visible(properties: &Map<String, Value>, values: &Map<String, Value>) -> Map<String, Value> {
    values
        .iter()
        .filter(|(k, _)| properties.get(*k).is_none_or(|p| shown(p.get("x-solidcraft-visible-when"), values)))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Puts a warning on `field`'s hint, after one it has already.
fn warn(reply: &mut Map<String, Value>, field: &str, text: &str) {
    let slot = reply.entry(field.to_owned()).or_insert_with(|| json!({}));
    let before = slot.get("hint").and_then(Value::as_str).map(str::to_owned);
    let text = match before {
        Some(b) => format!("{b} · {WARN}{text}"),
        None => format!("{WARN}{text}"),
    };
    slot["hint"] = Value::String(hint(text));
}

/// The design as the dialog hook may use it: reads go to the app, a change (the job saved, the
/// view turned, a file written) is kept here and dropped.
struct Dry<'a> {
    host: &'a mut dyn Host,
}

/// The app's read-only commands FCam's entries ask; anything else is kept from the app.
const READS: &[&str] = &["document.inspect", "model.edges", "model.faces", "sketch.inspect", "storage.get"];

impl Host for Dry<'_> {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        if READS.contains(&command) { self.host.run(command, args) } else { Ok(json!({})) }
    }

    fn write_file(&mut self, _: &str, _: &str, _: &[u8]) -> Result<(), EntryError> {
        Ok(())
    }

    fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        self.host.read_file(grant, path)
    }

    fn document_part(&mut self, offset: u64, len: u32) -> Result<Option<Vec<u8>>, EntryError> {
        self.host.document_part(offset, len)
    }

    fn open_form(&mut self, _: &str, _: Value) -> Result<(), EntryError> {
        Ok(())
    }
}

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
        e if OPERATION_ENTRIES.contains(&e) => operation_fields(host, e, &values).unwrap_or_default(),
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
    let mut reply = setup_defaults(host, values).unwrap_or_default();
    if let Some((field, reason)) = setup_refusal(host, values) {
        warn(&mut reply, &field, &reason);
    }
    Ok(reply)
}

/// What the setup entry would refuse with these values, run on a [`Dry`] host: the field to warn
/// at (one the dialog shows) and why. `None` when it would run, or when the design can't be read.
fn setup_refusal(host: &mut dyn Host, values: &Map<String, Value>) -> Option<(String, String)> {
    let properties = properties("setup")?;
    let mut fields = visible(&properties, values);
    // A job the design lacks fails as a file FCam up to 0.13 kept it in (a host error): say so.
    let name = fields.get("job").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).unwrap_or("job").to_owned();
    if fields.get("new").and_then(Value::as_bool) != Some(true) && job::from_document(&job::read_document(host).ok()?, &name).is_none() {
        return Some(("job".into(), format!("diese Konstruktion hat keinen Job `{name}`; „Neuer Job“ anhaken, um ihn anzulegen")));
    }
    fields.insert(crate::view::TURN_VIEW.into(), Value::Bool(false));
    let e = match crate::execute_with(&mut Dry { host }, "setup", &Value::Object(fields.clone()).to_string()) {
        Ok(_) => return None,
        Err(e) if e.command.is_some() => return None,
        Err(e) => e,
    };
    let field = if fields.contains_key(&e.field) || properties.get(&e.field).is_some_and(|p| shown(p.get("x-solidcraft-visible-when"), &fields)) {
        e.field
    } else {
        // A refusal of the whole setup ("setup", "params") shows at its name.
        "name".to_owned()
    };
    Some((field, e.reason))
}

/// An existing setup's post and work offset as dialog defaults.
fn setup_defaults(host: &mut dyn Host, values: &Map<String, Value>) -> Result<Map<String, Value>, EntryError> {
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
fn operation_fields(host: &mut dyn Host, entry: &str, values: &Map<String, Value>) -> Result<Map<String, Value>, EntryError> {
    let mut reply = Map::new();
    let name = values.get("job").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
    let Some(name) = name else { return Ok(reply) };
    let document = job::read_document(host)?;
    let Some(found) = job::from_document(&document, name) else {
        warn(&mut reply, "job", &format!("diese Konstruktion hat keinen Job `{name}`; mit „Aufspannung“ und „Neuer Job“ anlegen"));
        return Ok(reply);
    };
    let Ok(found) = found else { return Ok(reply) };
    if let Ok(setup) = found.current() {
        depth_check(host, entry, values, setup, &mut reply);
    }
    let Some(number) = values.get("tool_number").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()) else {
        return Ok(reply);
    };
    match found.tools.iter().find(|t| t.number == number) {
        Some(tool) => {
            reply.insert("tool_number".into(), json!({"hint": hint(format!("im Job: {}", job::tool_line(tool)))}));
        }
        None => warn(
            &mut reply,
            "tool_number",
            &format!(
                "T{number} ist nicht im Job `{name}`: mit „Werkzeug“ anlegen; sonst nimmt die Bearbeitung es aus der Werkzeugliste, wenn es dort ist"
            ),
        ),
    }
    Ok(reply)
}

/// The "Tiefe bis" pick as the entry reads it in the job's current setup: a warning when it
/// would be refused, naming the direction the tool comes from there, since "waagrecht" means
/// square to that direction.
fn depth_check(host: &mut dyn Host, entry: &str, values: &Map<String, Value>, setup: &job::Setup, reply: &mut Map<String, Value>) {
    if !DEPTH_PICK_ENTRIES.contains(&entry) {
        return;
    }
    let Some(mut pick) = values.get(DEPTH_AT).filter(|v| v.as_array().is_some_and(|a| !a.is_empty())).cloned() else { return };
    let turn = setup.orientation;
    turn.turn_value(&mut pick);
    let mut fields = Map::new();
    fields.insert(DEPTH_AT.into(), pick);
    let Err(e) = selection::depth_pick(&mut Turned { host: &mut *host, turn }, entry, &mut fields) else { return };
    if e.command.is_some() {
        return;
    }
    let text = match turn {
        Orientation::PlusZ => e.reason,
        _ => format!("{}. In „{}“: {}, also quer zu {} im Modell wählen", e.reason, setup.name, turn.label(), tool_axis(turn)),
    };
    warn(reply, DEPTH_AT, &text);
}

/// The model axis the tool runs along in a setup, as `X`, `Y` or `Z`.
fn tool_axis(turn: Orientation) -> &'static str {
    let along = turn.to_model([0.0, 0.0, 1.0]);
    match along.iter().position(|c| c.abs() > 0.5) {
        Some(0) => "X",
        Some(1) => "Y",
        _ => "Z",
    }
}

#[cfg(test)]
mod tests;
