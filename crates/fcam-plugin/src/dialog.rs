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
//!   It also runs the setup entry on a [`Dry`] host, which reads only FCam's own data and keeps
//!   every change to itself, so a refusal of the fields themselves shows as "⚠" at its field
//!   while the user fills the dialog, not only after Run. Whatever needs the model (the stock
//!   against the part, picked zero geometry) is left to Run.
//! - The operation entries: the tool dropdown `tool`, narrowed to the tools that suit
//!   ([`crate::toolchoice`], FCam 0.48.0); with "andere Nummer" which tool the typed number is in
//!   the job (or that the job lacks it), as a hint on `tool_number`; a hint on `job` when the
//!   design has no job of that name; and on the milling entries "Boden … · Start …" on „Boden“
//!   ([`crate::heights::summary`], FCam 0.54), in work Z where the job alone gives the heights.
//!
//! The app's hook may not mark a field invalid, and its budget is small: 250 ms, 10 M fuel and 16
//! MiB, also when the app runs it before every Run, where a hook over budget fails the run
//! ("used all 10000000 fuel"). So the hook never asks the app about the model: `model.faces` of a
//! part with 325 faces is 90 KB of JSON, and reading it alone used the whole budget (FCam 0.36.0).
//! It reads only the job document, which the hook read before 0.36 too.

use crate::turn::{Frame, Orientation};
use crate::{EntryError, Host, OPERATION_ENTRIES, job, refuse};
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
    let mut properties = parsed.pointer("/input_schema/properties")?.as_object().cloned()?;
    // A shared field (`{"$ref": "#/$defs/tool"}`) as the app inlines it: the definition, with the
    // keys beside the reference in place of its own.
    if properties.values().any(|p| p.get("$ref").is_some()) {
        let defs = MANIFEST.lines().map(str::trim).find_map(|l| l.strip_prefix("\"$defs\": "));
        let defs: Value = defs.and_then(|d| serde_json::from_str(d.trim_end_matches(',')).ok()).unwrap_or_default();
        for property in properties.values_mut() {
            let Value::Object(own) = property else { continue };
            let Some(name) = own.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/$defs/")) else { continue };
            let Some(Value::Object(mut def)) = defs.get(name).cloned() else { continue };
            def.extend(own.iter().filter(|(k, _)| k.as_str() != "$ref").map(|(k, v)| (k.clone(), v.clone())));
            *property = Value::Object(def);
        }
    }
    Some(properties)
}

/// The manifest's read entries (`"effect":"read"`); every other entry of [`crate::ENTRIES`] edits.
pub(crate) const READ_ENTRIES: &[&str] = &["about", "overview", "panel", "panels"];

/// Whether the manifest declares `entry` an edit entry (`"effect":"edit"`). It runs on every call,
/// also in the design-changed listener with its 1,000,000 fuel: up to FCam 0.49.7 it searched the
/// whole embedded plugin.json, about 50 KiB, and that alone took several hundred thousand fuel.
/// A test checks the lists against the manifest.
pub(crate) fn edits(entry: &str) -> bool {
    crate::ENTRIES.contains(&entry) && !READ_ENTRIES.contains(&entry)
}

/// A refusal as the app shows it: the reason after the dialog's name of the field at fault
/// (`Feld „Boden bei“: …`). A failed host command, or a field the dialog doesn't have, keeps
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

/// The design as the dialog hook may use it: FCam's own data is read from the app; the model is
/// not (a host error, which the hook shows nothing for), and a change (the job saved, the view
/// turned, a file written) is kept here and dropped.
struct Dry<'a> {
    host: &'a mut dyn Host,
}

/// What the dry run reads from the app: FCam's own data, small and read by the hook anyway.
const READS: &[&str] = &["storage.get"];
/// The app's model commands: too big for the hook's budget, so refused, as a failed command.
const MODEL: &[&str] = &["document.inspect", "model.edges", "model.faces", "model.mesh", "sketch.inspect", "selection.get"];

impl Host for Dry<'_> {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        if READS.contains(&command) {
            self.host.run(command, args)
        } else if MODEL.contains(&command) {
            Err(EntryError::host(command, "the dialog hook does not read the model"))
        } else {
            Ok(json!({}))
        }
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

    fn user_get(&mut self, key: &str) -> Result<Option<String>, EntryError> {
        self.host.user_get(key)
    }

    fn user_set(&mut self, _: &str, _: &str) -> Result<(), EntryError> {
        Ok(())
    }
}

/// The app as the hook gets it: SolidCraft gives the hook no folder grants, and a refused file read
/// fails the whole call, also the Run the hook runs before (SolidCraft 0.51: "Hook code receives a
/// scratch host with no file or edit grants"). So no file is asked for: a read is answered here as
/// a failed command, and the machine list and the tool library are left out of the hints.
struct NoFiles<'a> {
    host: &'a mut dyn Host,
}

impl Host for NoFiles<'_> {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        self.host.run(command, args)
    }

    fn write_file(&mut self, _: &str, _: &str, _: &[u8]) -> Result<(), EntryError> {
        Err(EntryError::host("files.write-file", "the dialog hook writes no files"))
    }

    fn read_file(&mut self, _: &str, _: &str) -> Result<Vec<u8>, EntryError> {
        Err(EntryError::host(job::READ_FILE, "the dialog hook has no folder grant"))
    }

    fn document_part(&mut self, offset: u64, len: u32) -> Result<Option<Vec<u8>>, EntryError> {
        self.host.document_part(offset, len)
    }

    fn open_form(&mut self, _: &str, _: Value) -> Result<(), EntryError> {
        Ok(())
    }

    fn user_get(&mut self, key: &str) -> Result<Option<String>, EntryError> {
        self.host.user_get(key)
    }

    fn user_set(&mut self, _: &str, _: &str) -> Result<(), EntryError> {
        Err(EntryError::host("user-storage.set", "the dialog hook saves no settings"))
    }
}

/// The reply to `update-fields` for `entry` with the dialog's `values` (a JSON object).
pub(crate) fn update_fields(host: &mut dyn Host, entry: &str, values: &str) -> Result<String, EntryError> {
    let host = &mut NoFiles { host };
    let values: Value = serde_json::from_str(values).map_err(|e| refuse("values", format!("not JSON: {e}")))?;
    let Value::Object(values) = values else {
        return Err(refuse("values", "the values must be a JSON object"));
    };
    let reply = match entry {
        "tool" => tool_fields(&values),
        "setup" => setup_fields(host, &values).unwrap_or_default(),
        "machine" => crate::machines::dialog_fields(host, &values),
        // The app runs the hook before a script's call too, and a failed hook fails that call:
        // a design FCam can't read gives no hint instead.
        e if OPERATION_ENTRIES.contains(&e) => operation_fields(host, e, &values).unwrap_or_default(),
        _ => Map::new(),
    };
    serde_json::to_string(&Value::Object(reply)).map_err(|e| refuse("values", e.to_string()))
}

pub(crate) fn hint(text: String) -> String {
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
    // The machine typed in this dialog, else the job's: its control is the setup's.
    let asked = values.get("machine").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
    // `job` (or `keine`) in the field: the setup runs on the job's machine.
    let follows = asked.is_some_and(crate::machines::follows_job);
    let typed = asked.filter(|n| !crate::machines::follows_job(n));
    let machines = crate::machines::load(host).ok();
    if let Some(list) = &machines {
        let names: Vec<&str> = list.machines.iter().map(|m| m.machine.name.as_str()).collect();
        let there = if names.is_empty() { "die Maschinenliste ist leer".to_owned() } else { format!("vorhanden: {}", names.join(", ")) };
        let text = match typed {
            Some(t) if !names.iter().any(|n| n.eq_ignore_ascii_case(t)) => format!("{WARN}keine Maschine `{t}`; {there}"),
            _ => there,
        };
        reply.insert("machine".into(), json!({"hint": hint(text)}));
    }
    let post_of = |name: &str| {
        machines
            .as_ref()?
            .machines
            .iter()
            .find(|m| m.machine.name.eq_ignore_ascii_case(name))
            .and_then(|m| m.machine.post.clone().map(|p| (m.machine.name.clone(), p)))
    };
    let machine_post = |job_machine: Option<&str>| typed.or(job_machine).and_then(post_of);
    let set_post = |reply: &mut Map<String, Value>, found: Option<(String, String)>| {
        if let Some((machine, post)) = found {
            reply.insert("post".into(), json!({"default": post, "hint": hint(format!("die Steuerung der Maschine `{machine}`"))}));
        }
    };
    if values.get("new").and_then(Value::as_bool) == Some(true) {
        set_post(&mut reply, machine_post(None));
        return Ok(reply);
    }
    let name = values.get("job").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
    let Some(name) = name else { return Ok(reply) };
    let document = job::read_document(host)?;
    let Some(found) = job::from_document(&document, name) else { return Ok(reply) };
    let Ok(found) = found else { return Ok(reply) };
    let wanted = values.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&found.current);
    let setup = found.setups.iter().find(|s| s.name == wanted);
    if let Some(setup) = setup {
        reply.insert("post".into(), json!({"default": setup.post}));
        reply.insert("work_offset".into(), json!({"default": setup.work_offset.unwrap_or(0)}));
        // The margin per side as the setup has it: the switch would else reset it to all round.
        reply.insert("stock_margin_sides".into(), json!({"default": setup.stock.sides.is_some()}));
        for (field, value) in job::STOCK_SIDE_FIELDS.iter().zip(setup.stock.margins()) {
            reply.insert((*field).into(), json!({"default": value}));
        }
        lock_orientation(&mut reply, setup);
    }
    // The machine the setup runs on: its own, else the job's.
    let own = if follows { None } else { setup.and_then(|s| s.machine.as_deref()) };
    set_post(&mut reply, machine_post(own.or(found.machine.as_deref())));
    Ok(reply)
}

/// The setup's orientation as the dialog's: its value by default. A setup with operations keeps
/// it (their positions are in its frame), so there the field offers only that one and is off, as
/// is picking a face for it, with the reason; a different value left in the dialog would only be
/// refused at Run.
fn lock_orientation(reply: &mut Map<String, Value>, setup: &job::Setup) {
    let current = json!(setup.orientation);
    // The X direction as the dropdown has it: `auto` for the orientation's own.
    let x = setup.x_axis.map_or(json!(job::X_AXIS_AUTO), |x| json!(x));
    let count = setup.operations.len();
    if count == 0 {
        reply.insert("orientation".into(), json!({"default": current}));
        reply.insert("x_axis".into(), json!({"default": x}));
        return;
    }
    let why = hint(format!(
        "fest: „{}“ hat {count} Bearbeitung{} in der Lage „{}“; für eine andere Lage eine neue Aufspannung anlegen",
        setup.name,
        if count == 1 { "" } else { "en" },
        setup.frame().label()
    ));
    reply.insert("orientation".into(), json!({"value": current, "default": current, "choices": [current], "enabled": false, "hint": why}));
    reply.insert("x_axis".into(), json!({"value": x, "default": x, "choices": [x], "enabled": false, "hint": why}));
    for field in [crate::selection::ORIENTATION_FACE, crate::selection::X_AXIS_PICK] {
        reply.insert(field.into(), json!({"enabled": false, "hint": why}));
    }
}

/// The operation dialogs: the tool dropdown ([`crate::toolchoice`]); with "andere Nummer" (or a
/// script's number) also what that number is in the job and which other tools of the job suit
/// `entry`, as a hint; a tool of the wrong kind, and a job the design lacks, as a warning. The job
/// is read once: the hook's budget is small.
fn operation_fields(host: &mut dyn Host, entry: &str, values: &Map<String, Value>) -> Result<Map<String, Value>, EntryError> {
    let mut reply = Map::new();
    let name = values.get("job").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
    let mut found = None;
    if let Some(name) = name {
        let document = job::read_document(host)?;
        match job::from_document(&document, name) {
            None => warn(&mut reply, "job", &format!("diese Konstruktion hat keinen Job `{name}`; mit „Aufspannung“ und „Neuer Job“ anlegen")),
            Some(Ok(mut job)) => {
                // The current setup's tools: its machine's tool set, then the job's own.
                job::attach_machines(host, &mut job);
                found = Some(job);
            }
            Some(Err(_)) => {}
        }
    }
    for (field, patch) in crate::toolchoice::dialog_fields(host, entry, values, found.as_ref()) {
        reply.insert(field, patch);
    }
    // "Boden" (FCam 0.59): "Tiefe ab Start" only for an operation made with it, except where it
    // is the depth itself (rectangle, hole pattern).
    if crate::heights::ENTRIES.contains(&entry)
        && !crate::heights::PLANELESS.contains(&entry)
        && let Some(all) = properties(entry).and_then(|p| {
            p.get("end")?.get("oneOf")?.as_array().map(|o| o.iter().filter_map(|c| c["const"].as_str().map(str::to_owned)).collect::<Vec<_>>())
        })
    {
        let choices = crate::heights::end_choices(&all, values.get("end").and_then(Value::as_str));
        if choices.len() < all.len() {
            reply.insert("end".to_owned(), json!({"choices": choices}));
        }
    }
    // "Boden … · Start …" (FCam 0.54, 0.59), on "Boden", or on "Start" of a chamfer, whose end
    // is greyed.
    let stock_top = found.as_ref().and_then(|job| stock_top(host, job));
    if let Some(line) = crate::heights::summary(entry, values, stock_top) {
        let field =
            if values.get("kind").and_then(Value::as_str).is_some_and(|k| entry == "sketch-edge" && k != "engrave") { "start" } else { "end" };
        let slot = reply.entry(field.to_owned()).or_insert_with(|| json!({}));
        slot["hint"] = Value::String(hint(line));
    }
    // The number counts only with "andere Nummer", or without the dropdown (a script).
    let counts = matches!(values.get(crate::toolchoice::FIELD).and_then(Value::as_str), None | Some(crate::toolchoice::OTHER));
    if let (Some(name), Some(found), true) = (name, &found, counts) {
        number_hint(&mut reply, entry, values, name, found);
    }
    Ok(reply)
}

/// The current setup's stock top in work Z, when the job gives it without the model (a stock
/// with its own sizes and a zero that needs no model); the hook never reads the model.
fn stock_top(host: &mut dyn Host, job: &job::JobFile) -> Option<f64> {
    let setup = job.current().ok()?;
    let shape = crate::stock::own_shape(&setup.stock)?;
    let zero = crate::zero::current_with(&mut Dry { host }, &setup.zero, Some(&shape)).ok()?;
    Some(crate::sheet::stock_in_work(&shape, zero, setup.frame()).1[2])
}

/// What the typed tool number is in the job, as a hint on `tool_number`.
fn number_hint(reply: &mut Map<String, Value>, entry: &str, values: &Map<String, Value>, name: &str, found: &job::JobFile) {
    let Some(number) = values.get("tool_number").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()) else {
        return;
    };
    let Ok(setup) = found.current() else { return };
    let tools = found.tools_of(setup);
    let kinds = job::tool_kinds(entry, values);
    let others: Vec<String> = tools
        .iter()
        .filter(|t| t.number != number && kinds.contains(&t.kind))
        .map(|t| format!("T{} {} Ø{}", t.number, job::kind_name(t.kind), job::mm(t.diameter)))
        .collect();
    let also = if others.is_empty() { String::new() } else { format!(" · passend im Job auch: {}", others.join(", ")) };
    match tools.iter().find(|t| t.number == number) {
        Some(tool) if kinds.contains(&tool.kind) => {
            let place = match found.runs_on(setup) {
                Some(m) if found.in_machine_set(setup, number) => format!("Maschine {m}"),
                _ => "im Job".to_owned(),
            };
            let slot = reply.entry("tool_number".to_owned()).or_insert_with(|| json!({}));
            slot["hint"] = Value::String(hint(format!("{place}: {}{also}", job::tool_line(tool))));
        }
        Some(tool) => {
            let wanted: Vec<String> = kinds.iter().map(|k| job::kind_name(*k)).collect();
            let choose = if others.is_empty() {
                "; der Job hat keins: mit „Werkzeug“ anlegen".to_owned()
            } else {
                format!("; passend im Job: {}", others.join(", "))
            };
            warn(reply, "tool_number", &format!("T{number} ist ein {}; hier passt {}{choose}", job::kind_name(tool.kind), wanted.join(" oder ")));
        }
        None => warn(
            reply,
            "tool_number",
            &format!(
                "T{number} ist nicht im Job `{name}`: mit „Werkzeug“ anlegen; sonst nimmt die Bearbeitung es aus der Werkzeugliste, wenn es dort ist"
            ),
        ),
    }
}

/// A refused "Tiefe bis" pick in a turned setup, with the direction the tool comes from there:
/// "waagrecht" means square to that direction, not to Z of the model.
pub(crate) fn depth_note(reason: &str, setup: &str, turn: Frame) -> String {
    match turn.tool {
        Orientation::PlusZ => reason.to_owned(),
        tool => format!("{reason}. In „{setup}“: {}, also eine Fläche quer zu {} im Modell wählen", tool.label(), tool_axis(tool)),
    }
}

/// The model axis the tool runs along in a setup, as `X`, `Y` or `Z`.
fn tool_axis(turn: Orientation) -> &'static str {
    match turn.signed_axis().0 {
        0 => "X",
        1 => "Y",
        _ => "Z",
    }
}

#[cfg(test)]
mod tests;
