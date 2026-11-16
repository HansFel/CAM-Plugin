//! The job: a setup, a tool library and an ordered list of operations, kept as `<job>.fcam.json`
//! in the folder the user granted as `cam` (contract: `FCAM-JOB-contract.md`, decision FD-001).
//!
//! Operation entries don't know about the job. When a call names a `job`, [`fill`] adds the
//! setup's work zero, post and coolant and the tool's size, kind, feed and speed to the call's
//! own fields, so the entry parses them as if the dialog had sent them. [`post_job`] runs the
//! same plan functions again for every operation and posts them as one program.

use crate::{EntryError, Host, Post, Program, TimeModel, ToolKind, as_lines, estimate, post_program, refuse};
use fcam_core::Tool;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The folder grant jobs and programs are kept in, and the host calls on it.
pub(crate) const CAM_GRANT: &str = "cam";
pub(crate) const READ_FILE: &str = "files.read-file";
const FORMAT: &str = "fcam-job";
const VERSION: u32 = 1;
/// The host reads and writes at most 1 MiB; FCam keeps a job well inside it.
const MAX_BYTES: usize = 1024 * 1024;
const MAX_OPERATIONS: usize = 200;
const MAX_TOOLS: usize = 100;
const MAX_NAME: usize = 64;
/// The fields the setup gives every operation, and the tool's fields an operation gets from the
/// job's tool library. A call that names a job may not give them itself.
const SETUP_FIELDS: &[&str] = &["zero_x", "zero_y", "zero_z", "post", "coolant"];
const TOOL_FIELDS: &[&str] = &["tool_diameter", "flute_length", "feed", "spindle_rpm", "tool_kind", "tip_angle", "tip_diameter"];

/// A job as it is saved. Unknown fields are refused, so a file from a newer FCam is not read half.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JobFile {
    pub(crate) format: String,
    pub(crate) version: u32,
    pub(crate) name: String,
    pub(crate) setup: Setup,
    #[serde(default)]
    pub(crate) tools: Vec<Tool>,
    #[serde(default)]
    pub(crate) operations: Vec<OperationRecord>,
}

/// Where the part sits on the machine and how its program is written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Setup {
    /// The work zero in model coordinates (mm).
    pub(crate) zero: [f64; 3],
    pub(crate) post: String,
    /// 1 to 6 for G54 to G59; none: the post's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) work_offset: Option<u8>,
    #[serde(default)]
    pub(crate) coolant: bool,
}

/// One operation: the entry that plans it and the fields its dialog sent, without the job's own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OperationRecord {
    pub(crate) name: String,
    pub(crate) entry: String,
    #[serde(default)]
    pub(crate) skip: bool,
    pub(crate) params: Map<String, Value>,
}

/// The file a job is kept in: `<name>.fcam.json`, for one plain name.
pub(crate) fn job_file(name: &str) -> Result<String, EntryError> {
    let name = name.trim();
    let plain = name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '+'));
    if name.is_empty() || name.chars().count() > MAX_NAME || !plain {
        return Err(refuse(
            "job",
            format!("der Jobname muss ein einfacher Name aus höchstens {MAX_NAME} Buchstaben, Ziffern, Leerzeichen, `-`, `_` und `+` sein"),
        ));
    }
    if crate::DEVICE_NAMES.contains(&name.to_ascii_lowercase().as_str()) {
        return Err(refuse("job", format!("`{name}` ist unter Windows ein Gerätename; wähle einen anderen")));
    }
    Ok(format!("{name}.fcam.json"))
}

/// Reads and checks the job `name`. A missing file is the host's refusal: the app ends the call
/// on any failed file read, so FCam can't tell "no job yet" apart and say it more kindly.
pub(crate) fn load(host: &mut dyn Host, name: &str) -> Result<JobFile, EntryError> {
    let path = job_file(name)?;
    let bytes = host.read_file(CAM_GRANT, &path)?;
    parse(&bytes, &path)
}

fn parse(bytes: &[u8], path: &str) -> Result<JobFile, EntryError> {
    if bytes.len() > MAX_BYTES {
        return Err(refuse("job", format!("`{path}` ist größer als 1 MiB")));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|e| refuse("job", format!("`{path}` ist kein JSON: {e}")))?;
    if value.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(refuse("job", format!("`{path}` ist keine FCam-Jobdatei")));
    }
    match value.get("version").and_then(Value::as_u64) {
        Some(v) if v > u64::from(VERSION) => return Err(refuse("job", format!("`{path}` ist von einem neueren FCam (Version {v})"))),
        Some(_) => {}
        None => return Err(refuse("job", format!("`{path}` hat keine Version"))),
    }
    let job: JobFile = serde_json::from_value(value).map_err(|e| refuse("job", format!("`{path}` ist beschädigt: {e}")))?;
    check(&job)?;
    Ok(job)
}

/// The rules every saved job keeps.
fn check(job: &JobFile) -> Result<(), EntryError> {
    if job.operations.len() > MAX_OPERATIONS {
        return Err(refuse("job", format!("ein Job hat höchstens {MAX_OPERATIONS} Bearbeitungen")));
    }
    if job.tools.len() > MAX_TOOLS {
        return Err(refuse("job", format!("ein Job hat höchstens {MAX_TOOLS} Werkzeuge")));
    }
    check_setup(&job.setup)?;
    for (i, tool) in job.tools.iter().enumerate() {
        tool.validate().map_err(|e| refuse("tools", format!("T{}: {e}", tool.number)))?;
        if job.tools[..i].iter().any(|t| t.number == tool.number) {
            return Err(refuse("tools", format!("T{} steht zweimal im Job", tool.number)));
        }
    }
    for (i, op) in job.operations.iter().enumerate() {
        if !crate::OPERATION_ENTRIES.contains(&op.entry.as_str()) {
            return Err(refuse("operations", format!("Bearbeitung {}: FCam kennt `{}` nicht", i + 1, op.entry)));
        }
    }
    Ok(())
}

fn check_setup(setup: &Setup) -> Result<(), EntryError> {
    if setup.zero.iter().any(|c| !c.is_finite()) {
        return Err(refuse("zero_x", "der Nullpunkt muss aus endlichen Zahlen bestehen"));
    }
    if Post::builtin(&setup.post).is_none() {
        return Err(refuse("post", format!("keine Steuerung `{}`; es gibt {}", setup.post, Post::BUILTIN.join(", "))));
    }
    if let Some(n) = setup.work_offset
        && !(1..=6).contains(&n)
    {
        return Err(refuse("work_offset", "der Nullpunktspeicher ist 1 bis 6 (G54 bis G59)"));
    }
    Ok(())
}

/// Writes the whole job in one call; the app publishes it only when the call succeeds.
pub(crate) fn save(host: &mut dyn Host, job: &JobFile) -> Result<(), EntryError> {
    check(job)?;
    let mut text = serde_json::to_string_pretty(job).map_err(|e| refuse("job", e.to_string()))?;
    text.push('\n');
    if text.len() > MAX_BYTES {
        return Err(refuse("job", "der Job würde größer als 1 MiB"));
    }
    host.write_file(CAM_GRANT, &job_file(&job.name)?, text.as_bytes())
}

/// The tool kinds an operation entry cuts with, by its own fields.
fn tool_kinds(entry: &str, params: &Map<String, Value>) -> &'static [ToolKind] {
    let kind = params.get("kind").and_then(Value::as_str);
    match entry {
        "hole-pattern" | "model-holes" => &[ToolKind::Drill, ToolKind::CentreDrill, ToolKind::Reamer],
        "model-bore" => match kind {
            Some("thread") => &[ToolKind::ThreadMill],
            Some("tap") => &[ToolKind::Tap],
            _ => &[ToolKind::FlatEndmill],
        },
        "sketch-edge" => &[ToolKind::Chamfer, ToolKind::VBit],
        _ => &[ToolKind::FlatEndmill],
    }
}

fn kind_name(kind: ToolKind) -> String {
    serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// Adds the setup's and the tool's fields to an operation's own fields, for an entry that accepts
/// `keys`. The call itself may not give them: in a job they come from the setup and the tool.
pub(crate) fn fill(job: &JobFile, entry: &str, keys: &[&str], params: &mut Map<String, Value>) -> Result<(), EntryError> {
    if let Some(key) = SETUP_FIELDS.iter().chain(TOOL_FIELDS).find(|k| params.contains_key(**k)) {
        let from = if SETUP_FIELDS.contains(key) { "der Aufspannung" } else { "dem Werkzeug" };
        return Err(refuse(key, format!("kommt im Job `{}` aus {from}", job.name)));
    }
    let setup = &job.setup;
    let values = [
        ("zero_x", json!(setup.zero[0])),
        ("zero_y", json!(setup.zero[1])),
        ("zero_z", json!(setup.zero[2])),
        ("post", json!(setup.post)),
        ("coolant", json!(setup.coolant)),
    ];
    for (key, value) in values {
        if keys.contains(&key) {
            params.insert(key.into(), value);
        }
    }
    let number = match params.get("tool_number") {
        None => 1,
        Some(v) => {
            v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| refuse("tool_number", "die Werkzeugnummer ist eine ganze Zahl ab 1"))?
        }
    };
    let tool = job
        .tools
        .iter()
        .find(|t| t.number == number)
        .ok_or_else(|| refuse("tool_number", format!("T{number} ist nicht im Job `{}`; lege es zuerst mit „Werkzeug“ an", job.name)))?;
    let kinds = tool_kinds(entry, params);
    if !kinds.contains(&tool.kind) {
        let wanted: Vec<String> = kinds.iter().map(|k| kind_name(*k)).collect();
        return Err(refuse("tool_number", format!("T{number} ist ein {}; hier passt {}", kind_name(tool.kind), wanted.join(" oder "))));
    }
    let values = [
        ("tool_diameter", Some(tool.diameter)),
        ("flute_length", Some(tool.flute_length)),
        ("feed", tool.feed),
        ("spindle_rpm", tool.spindle_rpm),
        ("tip_angle", tool.tip_angle),
        ("tip_diameter", tool.tip_diameter),
    ];
    for (key, value) in values {
        if let Some(value) = value
            && keys.contains(&key)
        {
            params.insert(key.into(), json!(value));
        }
    }
    if keys.contains(&"tool_kind") {
        params.insert("tool_kind".into(), json!(kind_name(tool.kind)));
    }
    if let Some(pitch) = tool.pitch
        && keys.contains(&"pitch")
        && !params.contains_key("pitch")
    {
        params.insert("pitch".into(), json!(pitch));
    }
    Ok(())
}

/// `setup` ("Aufspannung"): creates the job, or changes the setup of an existing one.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetupInput {
    #[serde(default = "default_job")]
    job: String,
    /// Starts a new, empty job under this name, replacing one that is there.
    #[serde(default)]
    new: bool,
    #[serde(default)]
    zero_x: f64,
    #[serde(default)]
    zero_y: f64,
    #[serde(default)]
    zero_z: f64,
    #[serde(default = "crate::linuxcnc")]
    post: String,
    /// 1 to 6 for G54 to G59; 0 or none: the post's default.
    work_offset: Option<u8>,
    #[serde(default)]
    coolant: bool,
}

pub(crate) fn default_job() -> String {
    "job".into()
}

pub(crate) fn setup(host: &mut dyn Host, input: SetupInput) -> Result<Value, EntryError> {
    let setup = Setup {
        zero: [input.zero_x, input.zero_y, input.zero_z],
        post: input.post,
        work_offset: input.work_offset.filter(|n| *n != 0),
        coolant: input.coolant,
    };
    check_setup(&setup)?;
    let job = if input.new {
        JobFile { format: FORMAT.into(), version: VERSION, name: input.job.trim().to_owned(), setup, tools: Vec::new(), operations: Vec::new() }
    } else {
        JobFile { setup, ..load(host, &input.job)? }
    };
    save(host, &job)?;
    Ok(summary(&job))
}

/// `tool` ("Werkzeug"): defines a tool of the job, or changes or removes one.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolEntryInput {
    #[serde(default = "default_job")]
    job: String,
    #[serde(default = "crate::one")]
    number: u32,
    #[serde(default = "flat_endmill")]
    kind: ToolKind,
    diameter: Option<f64>,
    flute_length: Option<f64>,
    tip_angle: Option<f64>,
    tip_diameter: Option<f64>,
    pitch: Option<f64>,
    flutes: Option<u32>,
    feed: Option<f64>,
    spindle_rpm: Option<f64>,
    /// Fills an empty feed and spindle speed with starting values for this material.
    material: Option<String>,
    #[serde(default)]
    remove: bool,
}

fn flat_endmill() -> ToolKind {
    ToolKind::FlatEndmill
}

pub(crate) fn tool(host: &mut dyn Host, input: ToolEntryInput) -> Result<Value, EntryError> {
    let mut job = load(host, &input.job)?;
    let number = input.number;
    if input.remove {
        let users: Vec<String> = job
            .operations
            .iter()
            .enumerate()
            .filter(|(_, op)| op.params.get("tool_number").and_then(Value::as_u64).unwrap_or(1) == u64::from(number))
            .map(|(i, _)| (i + 1).to_string())
            .collect();
        if !users.is_empty() {
            return Err(refuse("remove", format!("T{number} wird von Bearbeitung {} gebraucht", users.join(", "))));
        }
        let before = job.tools.len();
        job.tools.retain(|t| t.number != number);
        if job.tools.len() == before {
            return Err(refuse("number", format!("T{number} ist nicht im Job")));
        }
    } else {
        let diameter = input.diameter.ok_or_else(|| refuse("diameter", "ein Werkzeug braucht seinen Durchmesser"))?;
        let mut tool = Tool::new(number, input.kind, diameter, input.flute_length.unwrap_or(20.0));
        tool.tip_angle = input.tip_angle;
        tool.tip_diameter = input.tip_diameter;
        tool.pitch = input.pitch;
        if let Some(flutes) = input.flutes {
            tool.flutes = flutes;
        }
        tool.feed = input.feed;
        tool.spindle_rpm = input.spindle_rpm;
        if let Some(material) = input.material.as_deref().filter(|m| !m.is_empty())
            && (tool.feed.is_none() || tool.spindle_rpm.is_none())
        {
            let (feed, rpm) = crate::cutting::starting_speeds(&tool, material, None)?;
            tool.feed = tool.feed.or(Some(feed));
            tool.spindle_rpm = tool.spindle_rpm.or(Some(rpm));
        }
        for (field, value) in [("feed", tool.feed), ("spindle_rpm", tool.spindle_rpm)] {
            if let Some(v) = value
                && !(v.is_finite() && v > 0.0)
            {
                return Err(refuse(field, "muss über 0 liegen"));
            }
        }
        tool.validate().map_err(|e| refuse("diameter", e.to_string()))?;
        match job.tools.iter_mut().find(|t| t.number == number) {
            Some(slot) => *slot = tool,
            None => job.tools.push(tool),
        }
        job.tools.sort_by_key(|t| t.number);
    }
    save(host, &job)?;
    Ok(summary(&job))
}

/// `job` ("Job"): shows, posts or edits the list of operations.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JobInput {
    #[serde(default = "default_job")]
    job: String,
    #[serde(default)]
    kind: JobKind,
    /// The operation, counted from 1.
    number: Option<usize>,
    /// `move`: where it goes, counted from 1.
    to: Option<usize>,
    /// `rename`: its new name.
    name: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum JobKind {
    #[default]
    List,
    Post,
    Remove,
    Move,
    Skip,
    Unskip,
    Rename,
}

pub(crate) fn job(host: &mut dyn Host, input: JobInput) -> Result<Value, EntryError> {
    let mut job = load(host, &input.job)?;
    let count = job.operations.len();
    let index = |n: Option<usize>, field: &str| -> Result<usize, EntryError> {
        match n {
            Some(n) if (1..=count).contains(&n) => Ok(n - 1),
            Some(n) => Err(refuse(field, format!("der Job hat {count} Bearbeitungen, nicht {n}"))),
            None => Err(refuse(field, "welche Bearbeitung? Gib ihre Nummer an")),
        }
    };
    match input.kind {
        JobKind::List => return Ok(summary(&job)),
        JobKind::Post => return post_job(host, &job),
        JobKind::Remove => {
            job.operations.remove(index(input.number, "number")?);
        }
        JobKind::Move => {
            let from = index(input.number, "number")?;
            let to = index(input.to, "to")?;
            let op = job.operations.remove(from);
            job.operations.insert(to, op);
        }
        JobKind::Skip | JobKind::Unskip => {
            let i = index(input.number, "number")?;
            if let Some(op) = job.operations.get_mut(i) {
                op.skip = input.kind == JobKind::Skip;
            }
        }
        JobKind::Rename => {
            let i = index(input.number, "number")?;
            let name = input.name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty() && n.chars().count() <= MAX_NAME);
            let name = name.ok_or_else(|| refuse("name", format!("der neue Name hat 1 bis {MAX_NAME} Zeichen")))?;
            if let Some(op) = job.operations.get_mut(i) {
                op.name = name;
            }
        }
    }
    save(host, &job)?;
    Ok(summary(&job))
}

/// Posts every operation that isn't skipped as one program: each planned again against the
/// current model, in order, with a tool change wherever the tool changes.
pub(crate) fn post_job(host: &mut dyn Host, job: &JobFile) -> Result<Value, EntryError> {
    let mut operations = Vec::new();
    let mut listed = Vec::new();
    let mut canned: Option<(bool, usize)> = None;
    for (i, op) in job.operations.iter().enumerate().filter(|(_, op)| !op.skip) {
        let number = i + 1;
        let at = |e: EntryError| EntryError { reason: format!("Bearbeitung {number} ({}): {}", op.name, e.reason), ..e };
        let mut params = op.params.clone();
        fill(job, &op.entry, &crate::entry_keys(&op.entry), &mut params).map_err(at)?;
        let planned = crate::plan_entry(host, &op.entry, params).map_err(at)?;
        if let Some(c) = planned.canned_cycles {
            match canned {
                Some((other, first)) if other != c => {
                    return Err(refuse(
                        "canned_cycles",
                        format!("Bearbeitung {first} und {number} wollen Bohrzyklen verschieden ausgeben; stelle sie gleich ein"),
                    ));
                }
                Some(_) => {}
                None => canned = Some((c, number)),
            }
        }
        let alone = Program { name: op.name.clone(), operations: planned.program.operations.clone(), work_offset: job.setup.work_offset };
        let seconds = estimate(&alone, &TimeModel::default()).map_err(|e| at(e.into()))?.total;
        let tools: Vec<u32> = planned.program.operations.iter().map(|o| o.tool.number).collect();
        listed.push(json!({"number": number, "name": op.name, "entry": op.entry, "tools": tools, "seconds": seconds}));
        operations.extend(planned.program.operations);
    }
    if operations.is_empty() {
        return Err(refuse("job", format!("der Job `{}` hat keine Bearbeitung, die nicht übersprungen ist", job.name)));
    }
    let program = Program { name: job.name.clone(), operations, work_offset: job.setup.work_offset };
    let mut result = as_lines(post_program(program, &job.setup.post, canned.map(|(c, _)| c))?);
    result["job"] = json!(job.name);
    result["operations"] = Value::Array(listed);
    Ok(result)
}

/// What the dialog shows of a job.
pub(crate) fn summary(job: &JobFile) -> Value {
    let tools: Vec<Value> = job
        .tools
        .iter()
        .map(|t| json!({"number": t.number, "kind": kind_name(t.kind), "diameter": t.diameter, "flute_length": t.flute_length, "feed": t.feed, "spindle_rpm": t.spindle_rpm}))
        .collect();
    let operations: Vec<Value> = job
        .operations
        .iter()
        .enumerate()
        .map(|(i, op)| {
            let tool = op.params.get("tool_number").and_then(Value::as_u64).unwrap_or(1);
            json!({"number": i + 1, "name": op.name, "entry": op.entry, "tool": tool, "skip": op.skip})
        })
        .collect();
    json!({
        "job": job.name,
        "file": job_file(&job.name).unwrap_or_default(),
        "setup": job.setup,
        "tools": tools,
        "operations": operations,
    })
}

#[cfg(test)]
mod tests;
