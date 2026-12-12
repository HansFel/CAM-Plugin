//! The machine list: a personal, persistent list of the machines FCam posts for.
//!
//! The list is one pretty-JSON file in the granted `cam` folder
//! ([`MACHINES_FILE`]), like the tool library. Each machine carries its travel, spindle range,
//! fastest feed, power, post, the plasma torch data and the folder its programs go to. A missing
//! file is an empty list, so the first `machine` call creates it.
//!
//! Each machine also keeps its tool set (FCam 0.39 on): the tools in its magazine by number. A
//! setup that runs on the machine cuts with them; a tool of the job's own stands in for a number
//! the machine has no tool for.
//!
//! A program is checked against its machine before it is written ([`check_program`]): the spindle
//! speed and every feed through [`Machine::overload`], and how far an operation reaches through
//! [`fcam_core::reach`]. Refusals name the operation, what it asks for and the machine's limit.

use fcam_core::{MAX_MACHINE_NAME, Machine, MachineKind, Move, Overload, Post, Program, Tool, ToolKind, reach};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{EntryError, Host, refuse};
use crate::job::{CAM_GRANT, READ_FILE};

/// The list in the granted `cam` folder.
pub(crate) const MACHINES_FILE: &str = "maschinen.fcam-machines.json";
/// Most machines one list holds.
pub(crate) const MAX_MACHINES: usize = 100;

const FORMAT: &str = "fcam-machines";
/// 1: one row per machine, the machine as `fcam_core::Machine`; 2: a machine may keep its tool
/// set (`tools`). A list without tool sets is still written as version 1.
const VERSION: u32 = 2;
/// Most tools in one machine's tool set.
pub(crate) const MAX_MACHINE_TOOLS: usize = 100;
/// The host writes at most 1 MiB per call.
const MAX_BYTES: usize = 1024 * 1024;
/// Longest program folder name.
const MAX_FOLDER: usize = 64;
/// The longest whole program folder path.
const MAX_PATH: usize = 240;
/// Longest program ending.
const MAX_ENDING: usize = 16;
/// Largest travel, speed or feed (mm, 1/min, mm/min); `Machine::validate`'s own limit.
const MAX_MM: f64 = 1.0e6;

/// The fields the `machine` entry takes, for `flat_input`.
pub(crate) const MACHINE_KEYS: &[&str] = &[
    "name",
    "kind",
    "x_min",
    "x_max",
    "y_min",
    "y_max",
    "z_min",
    "z_max",
    "spindle_min",
    "spindle_max",
    "max_feed",
    "power",
    "post",
    "folder",
    "program_ending",
    "tool_change_macro",
    "park_macro",
    "approach",
    "approach_z",
    "kerf",
    "torch_feed",
    "pierce_height",
    "cut_height",
    "pierce_delay",
    "copy_from",
    "remove",
];

/// What a setup's or the `setup` form's machine field says to follow the job's machine.
pub(crate) fn follows_job(name: &str) -> bool {
    let name = name.trim();
    ["job", "wie job", "keine", "-"].iter().any(|n| name.eq_ignore_ascii_case(n))
}

/// One row of the list: the machine and where its programs go.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MachineEntry {
    pub(crate) machine: Machine,
    /// Its own program folder: a folder in `cam` (each program and its sheet are also written
    /// there) or a whole path (FCam-Fenster writes them there); none: only `cam` itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) folder: Option<String>,
    /// The ending its programs get; default: the post's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) program_ending: Option<String>,
    /// Its tool set: the tools in its magazine, by number (FCam 0.39 on).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) tools: Vec<Tool>,
}

/// The machine list as it is saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MachineList {
    pub(crate) format: String,
    pub(crate) version: u32,
    pub(crate) machines: Vec<MachineEntry>,
}

/// `machine` ("Maschine"): define, change or remove one machine of the list.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MachineInput {
    name: String,
    /// `mill` or `plasma`; by default a mill.
    #[serde(default)]
    kind: MachineKind,
    x_min: Option<f64>,
    x_max: Option<f64>,
    y_min: Option<f64>,
    y_max: Option<f64>,
    z_min: Option<f64>,
    z_max: Option<f64>,
    spindle_min: Option<f64>,
    spindle_max: Option<f64>,
    /// The fastest feed the axes move at (mm/min).
    max_feed: Option<f64>,
    /// The spindle motor's rated power (kW); empty: unknown.
    power: Option<f64>,
    /// A built-in post; empty: `plasma` for a plasma table, else `linuxcnc`.
    post: Option<String>,
    /// Its own program folder, a folder in `cam` or a whole path; empty: none.
    folder: Option<String>,
    /// The ending its programs get; empty: the post's.
    program_ending: Option<String>,
    /// Lines before each tool change, separated by `|` (`G53 G0 Z0`); empty: none.
    tool_change_macro: Option<String>,
    /// Lines at the end of the program, separated by `|`: its park position; empty: none.
    park_macro: Option<String>,
    /// How its programs approach each operation by default (FCam 0.60.0): `program`, `height`
    /// (`approach_z`) or `machine_zero` (`G53 G0 Z0`); empty: `program`.
    approach: Option<String>,
    /// The safe height for `approach: height` (work Z, mm).
    approach_z: Option<f64>,
    /// Plasma only: the kerf width (mm).
    kerf: Option<f64>,
    /// Plasma only: the cutting feed (mm/min).
    torch_feed: Option<f64>,
    /// Plasma only: the pierce height over the sheet (mm).
    pierce_height: Option<f64>,
    /// Plasma only: the cut height over the sheet (mm).
    cut_height: Option<f64>,
    /// Plasma only: the wait at the pierce height (s).
    pierce_delay: Option<f64>,
    /// Adds `name` as a copy of this machine, with its tool set; the other fields stay unused.
    copy_from: Option<String>,
    #[serde(default)]
    remove: bool,
}

/// The list; a missing file is an empty list, not an error.
/// The fastest spindle speed every milling machine of the list reaches (1/min): the cap on speeds
/// worked out from cutting data, since a setup names no machine. `None` without a list, without
/// a milling machine, or when the list cannot be read.
pub(crate) fn spindle_limit(host: &mut dyn Host) -> Option<f64> {
    let list = load(host).ok()?;
    list.machines.iter().filter(|m| m.machine.kind != MachineKind::Plasma).map(|m| m.machine.spindle_max).reduce(f64::min)
}

pub(crate) fn load(host: &mut dyn Host) -> Result<MachineList, EntryError> {
    let bytes = match host.read_file(CAM_GRANT, MACHINES_FILE) {
        Ok(bytes) => bytes,
        // SolidCraft answers a read of a missing file with "no such file" on `path`; only that
        // answer means "no list yet". Any other read error stays an error.
        Err(e) if is_missing(&e) => return Ok(MachineList { format: FORMAT.into(), version: 1, machines: Vec::new() }),
        Err(e) => return Err(e),
    };
    parse(&bytes)
}

/// Writes the list as pretty JSON with LF; a list that does not pass [`check`] is not written. A
/// list without tool sets is written as version 1, so an FCam before 0.39 still reads it.
pub(crate) fn save(host: &mut dyn Host, list: &MachineList) -> Result<(), EntryError> {
    check(list)?;
    let mut list = list.clone();
    list.version = if list.machines.iter().any(|m| !m.tools.is_empty()) { VERSION } else { 1 };
    let mut text =
        serde_json::to_string_pretty(&list).map_err(|e| refuse("machine", format!("die Maschinenliste lässt sich nicht schreiben: {e}")))?;
    text.push('\n');
    if text.len() > MAX_BYTES {
        return Err(refuse("machine", "die Maschinenliste wäre größer als 1 MiB"));
    }
    host.write_file(CAM_GRANT, MACHINES_FILE, text.as_bytes())
}

/// `machine`: define, change or remove one machine and reply with the list in short.
pub(crate) fn machine(host: &mut dyn Host, input: MachineInput) -> Result<Value, EntryError> {
    let mut list = load(host)?;
    let name = checked_name(&input.name)?;
    if let Some(source) = input.copy_from.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if input.remove {
            return Err(refuse("copy_from", "kopieren und entfernen gehen nicht zusammen"));
        }
        return copy(host, list, source, name);
    }
    if input.remove {
        let before = list.machines.len();
        list.machines.retain(|entry| entry.machine.name != name);
        if list.machines.len() == before {
            return Err(refuse("name", format!("die Maschinenliste hat keine Maschine `{name}`")));
        }
    } else {
        let entry = build(&input, name)?;
        let existing = list.machines.iter().position(|e| e.machine.name == entry.machine.name);
        if existing.is_none() && list.machines.len() >= MAX_MACHINES {
            return Err(refuse("name", format!("die Maschinenliste hält höchstens {MAX_MACHINES} Maschinen")));
        }
        if existing.is_none() {
            check_new_name(&list, &entry.machine.name)?;
        }
        match existing {
            Some(i) => {
                // The entry has no fields for a rotary axis or the tool set: a changed machine
                // keeps its own (the axis only while it stays of the same kind).
                let mut entry = entry;
                if list.machines[i].machine.kind == entry.machine.kind {
                    entry.machine.a = list.machines[i].machine.a;
                }
                entry.tools = std::mem::take(&mut list.machines[i].tools);
                list.machines[i] = entry;
            }
            None => list.machines.push(entry),
        }
        list.machines.sort_by(|a, b| a.machine.name.cmp(&b.machine.name));
    }
    save(host, &list)?;
    Ok(summary(&list))
}

/// A name a new machine may take: none of the list's in any case, and none of the words a setup's
/// machine field takes for "as the job".
fn check_new_name(list: &MachineList, name: &str) -> Result<(), EntryError> {
    if follows_job(name) {
        return Err(refuse("name", format!("`{name}` heißt im Feld „Maschine“ einer Aufspannung „wie der Job“; wähle einen anderen Namen")));
    }
    if let Some(m) = list.machines.iter().find(|m| m.machine.name.eq_ignore_ascii_case(name)) {
        return Err(refuse("name", format!("die Maschinenliste hat schon `{}`", m.machine.name)));
    }
    Ok(())
}

/// Adds `name` as a copy of machine `source` with its tool set, its folder and its ending.
fn copy(host: &mut dyn Host, mut list: MachineList, source: &str, name: String) -> Result<Value, EntryError> {
    let from = find(&list, source).cloned().ok_or_else(|| refuse("copy_from", missing(&list, source)))?;
    if list.machines.len() >= MAX_MACHINES {
        return Err(refuse("name", format!("die Maschinenliste hält höchstens {MAX_MACHINES} Maschinen")));
    }
    check_new_name(&list, &name)?;
    let mut entry = from;
    entry.machine.name = name;
    program_folder(&entry)?;
    list.machines.push(entry);
    list.machines.sort_by(|a, b| a.machine.name.cmp(&b.machine.name));
    save(host, &list)?;
    Ok(summary(&list))
}

/// The machine of the list named `name`, in any case.
pub(crate) fn find<'a>(list: &'a MachineList, name: &str) -> Option<&'a MachineEntry> {
    list.machines.iter().find(|m| m.machine.name.eq_ignore_ascii_case(name.trim()))
}

/// That the list has no machine `name`, naming those it has.
pub(crate) fn missing(list: &MachineList, name: &str) -> String {
    let names: Vec<String> = list.machines.iter().map(|m| format!("`{}`", m.machine.name)).collect();
    let there =
        if names.is_empty() { "sie ist leer; lege Maschinen mit „Maschine“ an".to_owned() } else { format!("sie hat {}", names.join(", ")) };
    format!("die Maschinenliste hat keine Maschine `{}`; {there}", name.trim())
}

/// The `machine` dialog's hook: on `name`, the machines there are and whether the name is one of
/// them (Run changes it) or new (Run adds it). A name of the list also gives that machine's values
/// as the other fields' defaults, so typing it loads the machine; the app keeps a field the user
/// edited. A list FCam can't read gives nothing.
pub(crate) fn dialog_fields(host: &mut dyn Host, values: &serde_json::Map<String, Value>) -> serde_json::Map<String, Value> {
    let mut reply = serde_json::Map::new();
    let Ok(list) = load(host) else { return reply };
    let names: Vec<&str> = list.machines.iter().map(|m| m.machine.name.as_str()).collect();
    let there = if names.is_empty() { "noch keine Maschine angelegt".to_owned() } else { format!("vorhanden: {}", names.join(", ")) };
    let typed = values.get("name").and_then(Value::as_str).map(str::trim).unwrap_or_default();
    let found = list.machines.iter().find(|m| m.machine.name.eq_ignore_ascii_case(typed));
    let text = match (typed.is_empty(), found) {
        (true, _) => format!("{there}; ein neuer Name legt eine neue Maschine an"),
        (false, Some(m)) if values.get("remove") == Some(&Value::Bool(true)) => format!("entfernt „{}“; {there}", m.machine.name),
        (false, Some(m)) => format!("„{}“ gibt es: Ausführen ändert sie; {there}", m.machine.name),
        (false, None) => format!("neue Maschine „{typed}“; {there}"),
    };
    let mut text = text;
    if text.len() > 1000 {
        let mut end = 1000;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    reply.insert("name".into(), json!({"hint": text}));
    if let Some(Value::Object(form)) = found.map(form) {
        for (key, value) in form {
            if key != "name" {
                reply.insert(key, json!({"default": value}));
            }
        }
    }
    reply
}

/// The fields the `machine` form opens with to change `entry`; `null` for a lathe, which the form
/// does not offer.
pub(crate) fn form(entry: &MachineEntry) -> Value {
    let m = &entry.machine;
    if m.kind == MachineKind::Lathe {
        return Value::Null;
    }
    let mut form = json!({
        "name": m.name,
        "kind": m.kind.key(),
        "x_min": m.x[0], "x_max": m.x[1],
        "y_min": m.y[0], "y_max": m.y[1],
        "z_min": m.z[0], "z_max": m.z[1],
        "max_feed": m.max_feed,
    });
    if m.kind != MachineKind::Plasma {
        form["spindle_min"] = json!(m.spindle_min);
        form["spindle_max"] = json!(m.spindle_max);
    }
    let optional = [
        ("power", m.spindle_power.map(|p| json!(p))),
        ("post", m.post.as_ref().map(|p| json!(p))),
        ("folder", entry.folder.as_ref().map(|f| json!(f))),
        ("program_ending", entry.program_ending.as_ref().map(|e| json!(e))),
        ("tool_change_macro", (!m.tool_change_macro.is_empty()).then(|| json!(m.tool_change_macro.join(" | ")))),
        ("park_macro", (!m.park_macro.is_empty()).then(|| json!(m.park_macro.join(" | ")))),
        ("approach", (m.kind != MachineKind::Plasma).then(|| json!(crate::job::approach_form(Some(m.approach)).0))),
        ("approach_z", crate::job::approach_form(Some(m.approach)).1.map(|z| json!(z))),
    ];
    for (key, value) in optional {
        if let Some(v) = value {
            form[key] = v;
        }
    }
    if let Some(t) = &m.torch {
        let torch = [
            ("kerf", t.kerf),
            ("torch_feed", t.feed),
            ("pierce_height", t.pierce_height),
            ("cut_height", t.cut_height),
            ("pierce_delay", t.pierce_delay),
        ];
        for (key, v) in torch {
            form[key] = json!(v);
        }
    }
    form
}

/// The checked folder a machine's programs are written to: its own, else its name.
pub(crate) fn program_folder(entry: &MachineEntry) -> Result<String, EntryError> {
    match &entry.folder {
        Some(folder) if is_full_path(folder) => checked_path(folder),
        Some(folder) => checked_folder(folder, "folder", "der Programmordner"),
        None => checked_folder(&entry.machine.name, "name", "der Name der Maschine (der Programmordner)"),
    }
}

/// Checks a setup's `program` against its machine before the program is written: the kind fits,
/// the spindle speed and every feed are within the machine's, and each operation stays inside
/// the travel. The refusals name the operation (number and name), the value wanted and the limit.
pub(crate) fn check_program(entry: &MachineEntry, program: &Program) -> Result<(), EntryError> {
    let machine = &entry.machine;
    machine.validate().map_err(|e| refuse("machine", format!("die Maschine `{}` ist so nicht gültig: {e}", machine.name)))?;
    for (i, operation) in program.operations.iter().enumerate() {
        let number = i + 1;
        let torch = operation.tool.kind == ToolKind::Plasma;
        if torch && machine.kind != MachineKind::Plasma {
            return Err(refuse(
                "machine",
                format!(
                    "Maschine `{}` ist `{}`; Bearbeitung {number} ({}) schneidet mit einem Plasmabrenner",
                    machine.name,
                    machine.kind.key(),
                    operation.name
                ),
            ));
        }
        if !torch && machine.kind == MachineKind::Plasma {
            return Err(refuse(
                "machine",
                format!(
                    "Maschine `{}` ist `plasma`; Bearbeitung {number} ({}) fräst mit einem Werkzeug statt zu schneiden",
                    machine.name, operation.name
                ),
            ));
        }
        let fastest = operation.path.moves.iter().filter_map(Move::feed).fold(0.0, f64::max);
        if let Some(overload) = machine.overload(operation.spindle_rpm, fastest, None).into_iter().next() {
            let (field, what) = match overload {
                Overload::SpindleFast { wanted, max } => {
                    ("spindle_rpm", format!("will {wanted:.0} 1/min; die Maschine dreht höchstens {max:.0} 1/min"))
                }
                Overload::SpindleSlow { wanted, min } => {
                    ("spindle_rpm", format!("will {wanted:.0} 1/min; die Maschine dreht mindestens {min:.0} 1/min"))
                }
                Overload::Feed { wanted, max } => ("feed", format!("fährt {wanted:.0} mm/min; die Maschine fährt höchstens {max:.0} mm/min")),
                Overload::Power { needed, have } => ("power", format!("braucht {needed:.2} kW; die Maschine hat {have:.2} kW")),
            };
            return Err(refuse(field, format!("Maschine `{}`: Bearbeitung {number} ({}) {what}", machine.name, operation.name)));
        }
        let Some((low, high)) = reach(&operation.path) else { continue };
        for ((axis, [lo, hi]), (a, b)) in [("X", machine.x), ("Y", machine.y), ("Z", machine.z)].into_iter().zip(low.into_iter().zip(high)) {
            let span = b - a;
            if span > hi - lo + 1e-6 {
                return Err(refuse(
                    "machine",
                    format!(
                        "Maschine `{}`: Bearbeitung {number} ({}) spannt {span:.3} mm entlang {axis}; sie fährt {:.3} mm",
                        machine.name,
                        operation.name,
                        hi - lo
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Whether a read error is the host's "no such file" for `path`, the only answer that means an
/// empty list (SolidCraft: `InvalidInput` on `path`, "no such file").
fn is_missing(error: &EntryError) -> bool {
    error.command.as_deref() == Some(READ_FILE) && error.reason.to_ascii_lowercase().contains("no such file")
}

/// The list as one short row per machine, for the entry's reply.
fn summary(list: &MachineList) -> Value {
    let rows: Vec<Value> = list
        .machines
        .iter()
        .map(|entry| {
            json!({
                "name": &entry.machine.name,
                "kind": entry.machine.kind.key(),
                "post": &entry.machine.post,
                "folder": program_folder(entry).unwrap_or_default(),
            })
        })
        .collect();
    json!({"file": MACHINES_FILE, "format": list.format, "version": list.version, "count": rows.len(), "machines": rows})
}

/// One machine from the entry's fields: the machine's own defaults for what the call leaves empty.
fn build(input: &MachineInput, name: String) -> Result<MachineEntry, EntryError> {
    let kind = input.kind;
    let mut machine = match kind {
        MachineKind::Plasma => Machine::plasma(name.clone()),
        _ => Machine::new(name.clone()),
    };
    machine.kind = kind;
    machine.x = checked_axis(input.x_min, input.x_max, "x", "X", machine.x)?;
    machine.y = checked_axis(input.y_min, input.y_max, "y", "Y", machine.y)?;
    machine.z = checked_axis(input.z_min, input.z_max, "z", "Z", machine.z)?;
    machine.spindle_min = input.spindle_min.unwrap_or(machine.spindle_min);
    machine.spindle_max = input.spindle_max.unwrap_or(machine.spindle_max);
    machine.max_feed = input.max_feed.unwrap_or(machine.max_feed);
    machine.spindle_power = input.power.or(machine.spindle_power);
    machine.post = Some(checked_post(input.post.as_deref(), kind)?);
    machine.torch = match kind {
        MachineKind::Plasma => {
            let mut torch = machine.torch.unwrap_or_default();
            if let Some(v) = input.kerf {
                torch.kerf = v;
            }
            if let Some(v) = input.torch_feed {
                torch.feed = v;
            }
            if let Some(v) = input.pierce_height {
                torch.pierce_height = v;
            }
            if let Some(v) = input.cut_height {
                torch.cut_height = v;
            }
            if let Some(v) = input.pierce_delay {
                torch.pierce_delay = v;
            }
            Some(torch)
        }
        _ => {
            let given = [
                ("kerf", input.kerf),
                ("torch_feed", input.torch_feed),
                ("pierce_height", input.pierce_height),
                ("cut_height", input.cut_height),
                ("pierce_delay", input.pierce_delay),
            ];
            if let Some((field, _)) = given.into_iter().find(|(_, v)| v.is_some()) {
                return Err(refuse(field, format!("Brennerdaten gehören zu einem Plasma-Tisch; diese Maschine ist `{}`", kind.key())));
            }
            None
        }
    };
    machine.tool_change_macro = input.tool_change_macro.as_deref().map(fcam_core::macro_lines).unwrap_or_default();
    machine.park_macro = input.park_macro.as_deref().map(fcam_core::macro_lines).unwrap_or_default();
    machine.approach = crate::job::approach_choice(input.approach.as_deref(), input.approach_z, None, false)?.unwrap_or_default();
    check_approach(&machine)?;
    check_limits(&machine)?;
    check_torch(&machine)?;
    check_macros(&machine)?;
    machine.validate().map_err(|e| refuse("name", format!("die Maschine ist so nicht gültig: {e}")))?;
    let folder = match input.folder.as_deref() {
        Some(folder) if is_full_path(folder.trim()) => Some(checked_path(folder)?),
        Some(folder) if !folder.trim().is_empty() => Some(checked_folder(folder, "folder", "der Programmordner")?),
        _ => None,
    };
    let program_ending = match input.program_ending.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        Some(ending) => Some(checked_ending(ending)?),
        None => None,
    };
    let entry = MachineEntry { machine, folder, program_ending, tools: Vec::new() };
    // The folder a program is written to is checked now, not only when it is written.
    program_folder(&entry)?;
    Ok(entry)
}

/// A machine's approach (FCam 0.60.0): a mill's only, and `G53` not for Heidenhain.
fn check_approach(machine: &Machine) -> Result<(), EntryError> {
    if machine.approach.is_program() {
        return Ok(());
    }
    if machine.kind == MachineKind::Plasma {
        return Err(refuse("approach", "die Anfahrhöhe gibt es nur für Fräsen"));
    }
    let klartext = machine.post.as_deref().and_then(Post::builtin).is_some_and(|p| p.language == fcam_core::Language::Klartext);
    if klartext && machine.approach == fcam_core::Approach::MachineZero {
        return Err(refuse("approach", "Heidenhain-Klartext kennt kein G53: „höchster Punkt des Programms“ oder „Sicherheitshöhe Z“ wählen"));
    }
    Ok(())
}

/// A machine's macros, in its post's language: only moves FCam can vouch for (see
/// `fcam_core::check_macro`). The refusal names the field.
fn check_macros(machine: &Machine) -> Result<(), EntryError> {
    let Some(post) = machine.post.as_deref().and_then(Post::builtin) else { return Ok(()) };
    for (field, title, lines) in
        [("tool_change_macro", "Vor Werkzeugwechsel", &machine.tool_change_macro), ("park_macro", "Parken am Ende", &machine.park_macro)]
    {
        if lines.is_empty() {
            continue;
        }
        if machine.kind == MachineKind::Plasma {
            return Err(refuse(field, format!("„{title}“ gibt es nur für Fräsen")));
        }
        fcam_core::check_macro(title, lines, post.language)
            .map_err(|e| refuse(field, format!("Maschine `{}`: {}", machine.name, e.to_string().trim_start_matches("invalid value: "))))?;
    }
    Ok(())
}

/// The whole list as it is read and before it is written.
fn check(list: &MachineList) -> Result<(), EntryError> {
    if list.format != FORMAT {
        return Err(refuse("machine", format!("`{MACHINES_FILE}` ist keine FCam-Maschinenliste")));
    }
    if list.version > VERSION {
        return Err(refuse("machine", format!("`{MACHINES_FILE}` ist von einem neueren FCam (Version {})", list.version)));
    }
    if list.machines.len() > MAX_MACHINES {
        return Err(refuse("machine", format!("`{MACHINES_FILE}` hält höchstens {MAX_MACHINES} Maschinen")));
    }
    let mut names: Vec<String> = Vec::with_capacity(list.machines.len());
    for entry in &list.machines {
        let name = checked_name(&entry.machine.name)?;
        if names.iter().any(|seen| seen.eq_ignore_ascii_case(&name)) {
            return Err(refuse("name", format!("`{name}` steht zweimal in der Maschinenliste")));
        }
        names.push(name);
        if entry.machine.post.is_none() {
            return Err(refuse("post", format!("Maschine `{}` hat keinen Post", entry.machine.name)));
        }
        check_limits(&entry.machine)?;
        check_torch(&entry.machine)?;
        check_macros(&entry.machine)?;
        entry.machine.validate().map_err(|e| refuse("name", format!("die Maschine `{}` ist so nicht gültig: {e}", entry.machine.name)))?;
        if let Some(expected) = &entry.machine.post {
            let post = checked_post(Some(expected.as_str()), entry.machine.kind)?;
            if post != *expected {
                return Err(refuse("post", format!("`{expected}` heißt `{post}`; schreibe `{post}`")));
            }
        }
        program_folder(entry)?;
        if let Some(ending) = &entry.program_ending {
            checked_ending(ending)?;
        }
        check_tools(&entry.machine.name, &entry.tools)?;
    }
    Ok(())
}

/// A machine's tool set: at most [`MAX_MACHINE_TOOLS`] sound tools, each number once.
pub(crate) fn check_tools(machine: &str, tools: &[Tool]) -> Result<(), EntryError> {
    if tools.len() > MAX_MACHINE_TOOLS {
        return Err(refuse("tools", format!("der Werkzeugsatz von `{machine}` hat höchstens {MAX_MACHINE_TOOLS} Werkzeuge")));
    }
    for (i, tool) in tools.iter().enumerate() {
        tool.validate().map_err(|e| refuse("tools", format!("`{machine}` T{}: {e}", tool.number)))?;
        if tools[..i].iter().any(|t| t.number == tool.number) {
            return Err(refuse("tools", format!("T{} steht zweimal im Werkzeugsatz von `{machine}`", tool.number)));
        }
    }
    Ok(())
}

/// Reads the file's bytes; anything but our format, a newer version or a sound list is refused.
fn parse(bytes: &[u8]) -> Result<MachineList, EntryError> {
    if bytes.len() > MAX_BYTES {
        return Err(refuse("machine", format!("`{MACHINES_FILE}` ist größer als 1 MiB")));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|e| refuse("machine", format!("`{MACHINES_FILE}` ist kein JSON: {e}")))?;
    if value.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(refuse("machine", format!("`{MACHINES_FILE}` ist keine FCam-Maschinenliste")));
    }
    match value.get("version").and_then(Value::as_u64) {
        Some(v) if v > u64::from(VERSION) => {
            return Err(refuse("machine", format!("`{MACHINES_FILE}` ist von einem neueren FCam (Version {v})")));
        }
        Some(_) => {}
        None => return Err(refuse("machine", format!("`{MACHINES_FILE}` hat keine Version"))),
    }
    let list: MachineList = serde_json::from_value(value).map_err(|e| refuse("machine", format!("`{MACHINES_FILE}` ist beschädigt: {e}")))?;
    check(&list)?;
    Ok(list)
}

/// A machine name: one line, 1 to [`MAX_MACHINE_NAME`] bytes, no surrounding spaces.
fn checked_name(name: &str) -> Result<String, EntryError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed != name || name.len() > MAX_MACHINE_NAME || name.chars().any(char::is_control) {
        return Err(refuse(
            "name",
            format!("der Name muss 1 bis {MAX_MACHINE_NAME} Zeichen lang sein, ohne Leerzeichen am Rand und ohne Steuerzeichen"),
        ));
    }
    Ok(trimmed.to_owned())
}

/// One axis' travel: finite, within 1e6 mm, its highest end above its lowest.
fn checked_axis(min: Option<f64>, max: Option<f64>, key: &str, label: &str, default: [f64; 2]) -> Result<[f64; 2], EntryError> {
    let lo = min.unwrap_or(default[0]);
    let hi = max.unwrap_or(default[1]);
    if !(lo.is_finite() && lo.abs() <= MAX_MM) {
        return Err(refuse(&format!("{key}_min"), format!("das tiefste Ende der {label}-Reise muss eine endliche Zahl bis 1 000 000 mm sein")));
    }
    if !(hi.is_finite() && hi.abs() <= MAX_MM) {
        return Err(refuse(&format!("{key}_max"), format!("das höchste Ende der {label}-Reise muss eine endliche Zahl bis 1 000 000 mm sein")));
    }
    if !(hi > lo) {
        return Err(refuse(&format!("{key}_max"), format!("das höchste Ende der {label}-Reise muss über dem tiefsten liegen")));
    }
    Ok([lo, hi])
}

/// The machine's speeds, feed and power as a machine can have them.
fn check_limits(machine: &Machine) -> Result<(), EntryError> {
    for (key, label, [lo, hi]) in [("x", "X", machine.x), ("y", "Y", machine.y), ("z", "Z", machine.z)] {
        checked_axis(Some(lo), Some(hi), key, label, [lo, hi])?;
    }
    if !(machine.spindle_min.is_finite() && machine.spindle_min >= 0.0 && machine.spindle_min <= MAX_MM) {
        return Err(refuse("spindle_min", "die langsamste Drehzahl muss zwischen 0 und 1 000 000 1/min liegen"));
    }
    if !(machine.spindle_max.is_finite() && machine.spindle_max > 0.0 && machine.spindle_max <= MAX_MM) {
        return Err(refuse("spindle_max", "die schnellste Drehzahl muss über 0 und höchstens 1 000 000 1/min liegen"));
    }
    if machine.spindle_max < machine.spindle_min {
        return Err(refuse("spindle_max", "die schnellste Drehzahl darf nicht unter der langsamsten liegen"));
    }
    if !(machine.max_feed.is_finite() && machine.max_feed > 0.0 && machine.max_feed <= MAX_MM) {
        return Err(refuse("max_feed", "der schnellste Vorschub muss über 0 und höchstens 1 000 000 mm/min liegen"));
    }
    if let Some(power) = machine.spindle_power
        && !(power.is_finite() && power > 0.0 && power <= 1000.0)
    {
        return Err(refuse("power", "die Leistung muss über 0 und höchstens 1000 kW liegen"));
    }
    Ok(())
}

/// The torch data: only a plasma table has them, and a plasma table has all of them.
fn check_torch(machine: &Machine) -> Result<(), EntryError> {
    match (&machine.torch, machine.kind) {
        (None, MachineKind::Plasma) => {
            Err(refuse("kerf", "ein Plasma-Tisch braucht seine Brennerdaten (Fugenbreite, Schneidvorschub, Einstech- und Schnitthöhe, Einstechzeit)"))
        }
        (Some(_), kind) if kind != MachineKind::Plasma => {
            Err(refuse("kind", format!("Brennerdaten gehören zu einem Plasma-Tisch; diese Maschine ist `{}`", kind.key())))
        }
        (Some(torch), _) => {
            if !(torch.kerf.is_finite() && torch.kerf > 0.0 && torch.kerf <= 50.0) {
                return Err(refuse("kerf", "die Fugenbreite muss über 0 und höchstens 50 mm sein"));
            }
            if !(torch.feed.is_finite() && torch.feed > 0.0 && torch.feed <= MAX_MM) {
                return Err(refuse("torch_feed", "der Schneidvorschub muss über 0 und höchstens 1 000 000 mm/min liegen"));
            }
            if !(torch.cut_height.is_finite() && torch.cut_height > 0.0 && torch.cut_height <= 100.0) {
                return Err(refuse("cut_height", "die Schnitthöhe muss über 0 und höchstens 100 mm über dem Blech liegen"));
            }
            if !(torch.pierce_height.is_finite() && torch.pierce_height >= torch.cut_height && torch.pierce_height <= 100.0) {
                return Err(refuse("pierce_height", "die Einstechhöhe muss mindestens die Schnitthöhe und höchstens 100 mm sein"));
            }
            if !(torch.pierce_delay.is_finite() && (0.0..=60.0).contains(&torch.pierce_delay)) {
                return Err(refuse("pierce_delay", "die Einstechzeit liegt zwischen 0 und 60 Sekunden"));
            }
            Ok(())
        }
        (None, _) => Ok(()),
    }
}

/// A built-in post of the machine's kind; the name is the post's own spelling.
fn checked_post(name: Option<&str>, kind: MachineKind) -> Result<String, EntryError> {
    let name = name.map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned).unwrap_or_else(|| default_post(kind));
    let Some(post) = Post::builtin(&name) else {
        return Err(refuse("post", format!("es gibt keinen Post `{name}`; es gibt {}", Post::BUILTIN.join(", "))));
    };
    if post.machine != kind {
        return Err(refuse(
            "post",
            format!("der Post `{}` ist für die Maschinenart `{}`; diese Maschine ist `{}`", post.name, post.machine.key(), kind.key()),
        ));
    }
    Ok(post.name)
}

fn default_post(kind: MachineKind) -> String {
    match kind {
        MachineKind::Plasma => "plasma".into(),
        _ => "linuxcnc".into(),
    }
}

/// A program folder: one plain name, no folder separator and no `..`, not a Windows device name.
fn checked_folder(value: &str, field: &str, what: &str) -> Result<String, EntryError> {
    let name = value.trim();
    let plain = name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '+'));
    if name.is_empty() || name != value || name.chars().count() > MAX_FOLDER || !plain {
        return Err(refuse(
            field,
            format!(
                "{what} muss ein einfacher Name aus höchstens {MAX_FOLDER} Buchstaben, Ziffern, Leerzeichen, `-`, `_` und `+` sein (ein Ordner im cam-Ordner), ohne `..`, oder ein ganzer Pfad wie `C:\\CNC\\Fräse`"
            ),
        ));
    }
    if crate::DEVICE_NAMES.contains(&name.to_ascii_lowercase().as_str()) {
        return Err(refuse(field, format!("`{name}` ist unter Windows ein Gerätename; wähle einen anderen {what}")));
    }
    Ok(name.to_owned())
}

/// Where a machine's programs go besides the `cam` folder: only a machine whose program folder is
/// given has one. A folder name is written by the plugin as `cam/<folder>/`; a whole path is for
/// FCam-Fenster, which the plugin cannot reach outside its grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CopyTo {
    Cam(String),
    Path(String),
}

/// The machine's own program folder, when it has one ([`CopyTo`]).
pub(crate) fn copy_to(entry: &MachineEntry) -> Option<CopyTo> {
    let given = entry.folder.as_deref()?;
    let folder = program_folder(entry).ok()?;
    Some(if is_full_path(given) { CopyTo::Path(folder) } else { CopyTo::Cam(folder) })
}

/// Whether a program folder is a whole path (`C:\CNC\Fräse`, `\\nas\cnc`, `/home/cnc`) rather
/// than a folder in the `cam` folder.
pub(crate) fn is_full_path(value: &str) -> bool {
    let b = value.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
    drive || value.starts_with(r"\\") || value.starts_with('/')
}

/// A whole program folder path: FCam-Fenster writes programs there itself; the plugin writes only
/// into the `cam` folder. At most [`MAX_PATH`] characters, no surrounding spaces, no control
/// characters, none of `<>"|?*`, no colon but a drive's, and no `..`.
fn checked_path(value: &str) -> Result<String, EntryError> {
    let path = value.trim();
    let bad = |c: char| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*');
    let colon = path.char_indices().any(|(i, c)| c == ':' && i != 1);
    let up = path.split(['\\', '/']).any(|part| part.trim() == "..");
    if path != value || path.chars().count() > MAX_PATH || path.chars().any(bad) || colon || up {
        return Err(refuse(
            "folder",
            format!(
                "ein ganzer Programmordner ist ein Pfad wie `C:\\CNC\\Fräse` aus höchstens {MAX_PATH} Zeichen, ohne `..`, ohne Leerzeichen am Rand und ohne `<>\"|?*`"
            ),
        ));
    }
    Ok(path.to_owned())
}

/// A program ending: letters and digits, no dot.
fn checked_ending(value: &str) -> Result<String, EntryError> {
    let ending = value.trim();
    if ending.is_empty() || ending != value || ending.chars().count() > MAX_ENDING || !ending.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(refuse(
            "program_ending",
            format!("die Endung muss 1 bis {MAX_ENDING} Buchstaben oder Ziffern haben, ohne Punkt und ohne Leerzeichen am Rand"),
        ));
    }
    Ok(ending.to_owned())
}

#[cfg(test)]
mod tests;
