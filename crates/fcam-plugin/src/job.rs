//! The job: its tools and one or more setups, each with its own ordered list of operations, kept
//! in the open design as FCam's plugin data (`storage@0.1`, SolidCraft 0.45; decision FD-004):
//! the main document is `{"jobs": {"<name>": <job>}}`. FCam up to 0.13 kept a job as
//! `<job>.fcam.json` in the folder the user granted as `cam`; such a file is read when the design
//! has no job of that name, and the next change saves it into the design (contract:
//! `FCAM-JOB-contract.md`, decision FD-001; several setups: `FCAM-LIBRARIES-PLAN.md`).
//!
//! Operation entries don't know about the job. When a call names a `job`, [`fill`] adds the
//! current setup's work zero, post and coolant and the tool's size, kind, feed and speed to the
//! call's own fields, so the entry parses them as if the dialog had sent them, and the operation
//! is added to the current setup. [`post_job`] runs the same plan functions again for every
//! operation of one setup and posts them as that setup's program.

use crate::library;
use crate::machines::{self, MachineEntry};
use crate::sheet::{self, Sheet, SheetOperation};
use crate::stock::{self, StockKind, StockSetup, StockShape};
use crate::turn::{Frame, Orientation, Turned};
use crate::zero::{self, AxisFrom, BoxSide, ZeroMode, ZeroSetup};
use crate::{EntryError, Host, Planned, Post, Program, TimeModel, ToolKind, as_lines, estimate, post_program, refuse};
use fcam_core::Tool;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The folder grant programs are written to (and jobs of FCam up to 0.13 read from), and the host
/// calls on it.
pub(crate) const CAM_GRANT: &str = "cam";
pub(crate) const READ_FILE: &str = "files.read-file";
const STORAGE_GET: &str = "storage.get";
/// The setup form's per-side margin fields, in the order of `StockSetup::sides`.
pub(crate) const STOCK_SIDE_FIELDS: [&str; 6] =
    ["stock_margin_x_min", "stock_margin_x_max", "stock_margin_y_min", "stock_margin_y_max", "stock_margin_z_min", "stock_margin_z_max"];
/// The work offset of a new setup that names none: G54 (FCam 0.49.7; before, the control's).
const NEW_WORK_OFFSET: u8 = 1;
/// The setup dialog's "kein Werkstoff": clears the stock's material.
const NO_MATERIAL: &str = "none";
const STORAGE_PATCH: &str = "storage.patch";
/// The key of the jobs in FCam's main document.
pub(crate) const JOBS: &str = "jobs";
pub(crate) const FORMAT: &str = "fcam-job";
/// 1: one setup; 2: several setups, each with its operations (a version 1 file is read as one);
/// 3: a setup's zero is an object (mode, point, box corner, follows); an older zero, the point its
/// picks or numbers gave, is read as mode `axes` with that point; 4: a setup has its stock (an
/// older job reads as the box round the model, which is what it was cut from); 5: an operation
/// may keep the picks its fields came from (`picked`), for editing it in its form.
pub(crate) const VERSION: u32 = 5;
/// One job written out stays inside the host's 1 MiB per call.
const MAX_BYTES: usize = 1024 * 1024;
/// FCam's whole main document, all its jobs, as one `storage.get` reply gives it (the host keeps
/// a reply within 1 MiB), and as `get-document` gives it in parts (the host keeps a plugin's main
/// document within 16 MiB).
const MAX_REPLY_DOCUMENT: usize = 1024 * 1024;
const MAX_DOCUMENT: usize = 16 * 1024 * 1024;
/// One `get-document` part: the host gives at most 1 MiB a call.
pub(crate) const DOCUMENT_PART: u32 = 1024 * 1024;
/// Most operations in a job, over all its setups.
const MAX_OPERATIONS: usize = 200;
const MAX_TOOLS: usize = 100;
const MAX_SETUPS: usize = 20;
const MAX_NAME: usize = 64;
/// The name of a job's first setup, and of the one a version 1 job had.
pub(crate) const FIRST_SETUP: &str = "Aufspannung 1";
/// The fields the setup gives every operation, and the tool's fields an operation gets from the
/// job's tool library. A call that names a job may not give them itself. Coolant is the
/// operation's own; a setup's coolant (jobs up to FCam 0.12) only fills an operation that does
/// not say.
const SETUP_FIELDS: &[&str] = &["zero_x", "zero_y", "zero_z", "post"];
const TOOL_FIELDS: &[&str] = &["tool_diameter", "flute_length", "feed", "spindle_rpm", "tool_kind", "tip_angle", "tip_diameter", "corner_radius"];

/// A job as it is saved. Unknown fields are refused, so a file from a newer FCam is not read half.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JobFile {
    pub(crate) format: String,
    pub(crate) version: u32,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) tools: Vec<Tool>,
    /// The setup new operations go into, by name.
    pub(crate) current: String,
    pub(crate) setups: Vec<Setup>,
    /// The machine of the machine list that runs the job (FCam 0.38.3 on), by its name: the
    /// default for its setups. A setup that runs on it posts for its control, cuts with its tool
    /// set, and its program is checked against it before it is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) machine: Option<String>,
    /// The rows of the machine list the job and its setups run on, as [`load`] read them (not
    /// saved): their tool sets.
    #[serde(skip)]
    pub(crate) machines: Vec<MachineEntry>,
}

/// One way the part sits on the machine: its work zero, how its program is written, and the
/// operations cut in it, in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Setup {
    pub(crate) name: String,
    /// Where the work zero sits and how it is found; its point is in model coordinates (mm).
    pub(crate) zero: ZeroSetup,
    pub(crate) post: String,
    /// The machine of the list this setup runs on instead of the job's (FCam 0.39 on); none: the
    /// job's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) machine: Option<String>,
    /// 1 to 6 for G54 to G59; none: the post's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) work_offset: Option<u8>,
    /// How its program approaches each operation (FCam 0.60.0); none: as its machine says, or
    /// the program's highest move without one ([`approach_of`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) approach: Option<fcam_core::Approach>,
    /// Coolant for the operations that do not say (FCam up to 0.12 asked it per setup).
    #[serde(default)]
    pub(crate) coolant: bool,
    /// The model direction the tool comes from; `+z` (from above) is not written, so a job
    /// without turned setups reads in FCam up to 0.14 too.
    #[serde(default, skip_serializing_if = "Orientation::is_default")]
    pub(crate) orientation: Orientation,
    /// The model direction setup +X runs along, for a part turned on the table (FCam 0.53); none:
    /// the orientation's own. Kept by [`Frame::new`], so never the orientation's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) x_axis: Option<Orientation>,
    /// The stock it cuts from (FCam up to 0.17: none, read as the box round the model); the box
    /// round the model is not written.
    #[serde(default, skip_serializing_if = "is_model_box")]
    pub(crate) stock: StockSetup,
    #[serde(default)]
    pub(crate) operations: Vec<OperationRecord>,
}

impl Setup {
    /// How the setup's axes lie in the model: what the entries plan in.
    pub(crate) fn frame(&self) -> Frame {
        Frame { tool: self.orientation, x: self.x_axis }
    }
}

/// A version 1 job: one setup, the operations beside it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JobFileV1 {
    name: String,
    setup: SetupV1,
    #[serde(default)]
    tools: Vec<Tool>,
    #[serde(default)]
    operations: Vec<OperationRecord>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetupV1 {
    zero: [f64; 3],
    post: String,
    #[serde(default)]
    work_offset: Option<u8>,
    #[serde(default)]
    coolant: bool,
}

impl JobFile {
    /// The setup new operations go into. `check` keeps `current` naming one; the first one
    /// stands in should a caller have broken that.
    pub(crate) fn current(&self) -> Result<&Setup, EntryError> {
        self.setups
            .iter()
            .find(|s| s.name == self.current)
            .or_else(|| self.setups.first())
            .ok_or_else(|| refuse("setup", format!("der Job `{}` hat keine Aufspannung", self.name)))
    }

    /// The index of setup `name`, or of the current one when `name` is empty.
    pub(crate) fn setup_index(&self, name: Option<&str>) -> Result<usize, EntryError> {
        let wanted = name.map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&self.current);
        self.setups.iter().position(|s| s.name == wanted).ok_or_else(|| {
            let names: Vec<&str> = self.setups.iter().map(|s| s.name.as_str()).collect();
            refuse("setup", format!("der Job `{}` hat keine Aufspannung `{wanted}`; er hat {}", self.name, names.join(", ")))
        })
    }

    fn operation_count(&self) -> usize {
        self.setups.iter().map(|s| s.operations.len()).sum()
    }

    /// The machine `setup` runs on, by name: its own, else the job's.
    pub(crate) fn runs_on<'a>(&'a self, setup: &'a Setup) -> Option<&'a str> {
        setup.machine.as_deref().or(self.machine.as_deref())
    }

    /// The row of the machine list `setup` runs on, as read with the job.
    pub(crate) fn machine_of(&self, setup: &Setup) -> Option<&MachineEntry> {
        let name = self.runs_on(setup)?;
        self.machines.iter().find(|m| m.machine.name.eq_ignore_ascii_case(name))
    }

    fn machine_set(&self, setup: &Setup) -> &[Tool] {
        self.machine_of(setup).map_or(&[], |m| m.tools.as_slice())
    }

    /// The tools `setup` cuts with, by number: its machine's tool set, and the job's own tools
    /// under the numbers that set has none for.
    pub(crate) fn tools_of(&self, setup: &Setup) -> Vec<&Tool> {
        let set = self.machine_set(setup);
        let mut tools: Vec<&Tool> = set.iter().chain(self.tools.iter().filter(|t| !set.iter().any(|m| m.number == t.number))).collect();
        tools.sort_by_key(|t| t.number);
        tools
    }

    /// Tool `number` as `setup` cuts with it: its machine's, else the job's.
    pub(crate) fn tool_in(&self, setup: &Setup, number: u32) -> Option<&Tool> {
        self.machine_set(setup).iter().find(|t| t.number == number).or_else(|| self.tools.iter().find(|t| t.number == number))
    }

    /// Whether `setup`'s tool `number` comes from its machine's tool set.
    pub(crate) fn in_machine_set(&self, setup: &Setup, number: u32) -> bool {
        self.machine_set(setup).iter().any(|t| t.number == number)
    }
}

/// Keeps with `job` the rows of `list` it and its setups run on, for their tool sets.
pub(crate) fn attach(job: &mut JobFile, list: &machines::MachineList) {
    let names: Vec<&String> = job.machine.iter().chain(job.setups.iter().filter_map(|s| s.machine.as_ref())).collect();
    let used: Vec<MachineEntry> = list.machines.iter().filter(|m| names.iter().any(|n| n.eq_ignore_ascii_case(&m.machine.name))).cloned().collect();
    job.machines = used;
}

/// [`attach`] with the list in the `cam` folder, when the job runs on a machine. A list FCam
/// can't read leaves the job without tool sets; posting on that machine then says why.
pub(crate) fn attach_machines(host: &mut dyn Host, job: &mut JobFile) {
    if job.machine.is_none() && job.setups.iter().all(|s| s.machine.is_none()) {
        return;
    }
    if let Ok(list) = machines::load(host) {
        attach(job, &list);
    }
}

/// Keeps `entry` with the job when it does not have it yet.
fn remember(job: &mut JobFile, entry: MachineEntry) {
    match job.machines.iter_mut().find(|m| m.machine.name == entry.machine.name) {
        Some(slot) => *slot = entry,
        None => job.machines.push(entry),
    }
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
    /// The picks the operation's fields came from, as the app sent them; none for an operation
    /// from numbers (or from FCam up to 0.20). The job plans with `params` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) picked: Option<Picked>,
}

/// The selection fields of an operation's dialog and the fields FCam filled from them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Picked {
    /// `geometry` and `depth_at` as the app sent them: references to model faces, edges, points
    /// and sketch items.
    pub(crate) fields: Map<String, Value>,
    /// The keys of `params` filled from them (`body`, `edges`, `sketch`, `bottom_z`, ...).
    pub(crate) filled: Vec<String>,
}

/// The file a job is kept in: `<name>.fcam.json`, for one plain name.
pub(crate) fn job_file(name: &str) -> Result<String, EntryError> {
    let name = name.trim();
    let plain = name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '+'));
    if name.is_empty() {
        return Err(refuse("job", "ist leer; den Namen des Jobs eintragen, z. B. job"));
    }
    if name.chars().count() > MAX_NAME || !plain {
        // The value as it came, so a name the user did not type (a form filled from elsewhere)
        // shows what is wrong with it.
        let wrong: String = name.chars().filter(|c| !(c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '+'))).collect();
        let what = if wrong.is_empty() { format!("ist länger als {MAX_NAME} Zeichen") } else { format!("enthält „{wrong}“") };
        return Err(refuse(
            "job",
            format!(
                "„{name}“ {what}; der Jobname ist ein einfacher Name aus höchstens {MAX_NAME} Buchstaben, Ziffern, Leerzeichen, `-`, `_` und `+`"
            ),
        ));
    }
    if crate::DEVICE_NAMES.contains(&name.to_ascii_lowercase().as_str()) {
        return Err(refuse("job", format!("`{name}` ist unter Windows ein Gerätename; wähle einen anderen")));
    }
    Ok(format!("{name}.fcam.json"))
}

/// Reads and checks the job `name` from the open design. When the design has no job of that name,
/// the job file FCam up to 0.13 wrote is read instead; the next [`save`] moves it into the design.
/// A missing file is the host's refusal: the app may end the call on a failed file read, so the
/// guest's message says how to start a job.
pub(crate) fn load(host: &mut dyn Host, name: &str) -> Result<JobFile, EntryError> {
    let path = job_file(name)?;
    let name = name.trim();
    let document = read_document(host)?;
    let mut job = match document.get(JOBS).and_then(|jobs| jobs.get(name)) {
        Some(saved) => {
            let bytes = serde_json::to_vec(saved).map_err(|e| refuse("job", e.to_string()))?;
            parse(&bytes, name)?
        }
        None => {
            let bytes = host.read_file(CAM_GRANT, &path)?;
            parse(&bytes, &path)?
        }
    };
    attach_machines(host, &mut job);
    Ok(job)
}

/// FCam's main document in the open design; `Null` when the design has none. Read as its saved
/// JSON in parts of 1 MiB through `get-document` (SolidCraft 0.46.1 on), so all of FCam's jobs
/// together may be up to the host's 16 MiB. A host without that call gives it in one
/// `storage.get` reply, up to 1 MiB.
pub(crate) fn read_document(host: &mut dyn Host) -> Result<Value, EntryError> {
    match document_bytes(host)? {
        Document::Saved(bytes) if bytes.is_empty() => Ok(Value::Null),
        Document::Saved(bytes) => serde_json::from_slice(&bytes).map_err(not_json),
        Document::Reply(value) => Ok(value),
    }
}

/// FCam's main document as [`read_document`] gets it: its saved JSON, or from a host without
/// `get-document` the `storage.get` reply's value.
pub(crate) enum Document {
    Saved(Vec<u8>),
    Reply(Value),
}

/// FCam's main document unparsed, for a reader that takes only some of it (the panel).
pub(crate) fn document_bytes(host: &mut dyn Host) -> Result<Document, EntryError> {
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        let offset = bytes.len() as u64;
        let Some(part) = host.document_part(offset, DOCUMENT_PART)? else {
            return document_from_reply(host).map(Document::Reply);
        };
        if part.is_empty() {
            break;
        }
        if part.len() > DOCUMENT_PART as usize || bytes.len() + part.len() > MAX_DOCUMENT {
            return Err(too_large(MAX_DOCUMENT));
        }
        bytes.extend_from_slice(&part);
    }
    Ok(Document::Saved(bytes))
}

pub(crate) fn not_json(e: serde_json::Error) -> EntryError {
    EntryError::host(GET_DOCUMENT, format!("FCam's data in this design is not JSON: {e}"))
}

/// The host call that reads FCam's main document in parts.
const GET_DOCUMENT: &str = "storage.get-document";

fn document_from_reply(host: &mut dyn Host) -> Result<Value, EntryError> {
    let reply = host.run(STORAGE_GET, json!({}))?;
    let document = reply.get("document").cloned().ok_or_else(|| EntryError::host(STORAGE_GET, "the reply has no `document`"))?;
    let size = serde_json::to_vec(&document).map_or(usize::MAX, |b| b.len());
    if size > MAX_REPLY_DOCUMENT {
        return Err(too_large(MAX_REPLY_DOCUMENT));
    }
    Ok(document)
}

fn too_large(limit: usize) -> EntryError {
    refuse("job", format!("FCams Daten in dieser Konstruktion sind größer als {} MiB", limit / (1024 * 1024)))
}

fn parse(bytes: &[u8], path: &str) -> Result<JobFile, EntryError> {
    if bytes.len() > MAX_BYTES {
        return Err(refuse("job", format!("`{path}` ist größer als 1 MiB")));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|e| refuse("job", format!("`{path}` ist kein JSON: {e}")))?;
    if value.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(refuse("job", format!("`{path}` ist keine FCam-Jobdatei")));
    }
    let version = match value.get("version").and_then(Value::as_u64) {
        Some(v) if v > u64::from(VERSION) => return Err(refuse("job", format!("`{path}` ist von einem neueren FCam (Version {v})"))),
        Some(v) => v,
        None => return Err(refuse("job", format!("`{path}` hat keine Version"))),
    };
    let broken = |e: serde_json::Error| refuse("job", format!("`{path}` ist beschädigt: {e}"));
    let job = if version < 2 {
        let mut value = value;
        if let Some(map) = value.as_object_mut() {
            map.remove("format");
            map.remove("version");
        }
        let old: JobFileV1 = serde_json::from_value(value).map_err(broken)?;
        let setup = Setup {
            name: FIRST_SETUP.into(),
            zero: legacy_zero(old.setup.zero),
            post: old.setup.post,
            machine: None,
            work_offset: old.setup.work_offset,
            approach: None,
            coolant: old.setup.coolant,
            orientation: Orientation::PlusZ,
            x_axis: None,
            stock: StockSetup::default(),
            operations: old.operations,
        };
        JobFile {
            format: FORMAT.into(),
            version: VERSION,
            name: old.name,
            tools: old.tools,
            current: FIRST_SETUP.into(),
            setups: vec![setup],
            machine: None,
            machines: Vec::new(),
        }
    } else {
        let mut value = value;
        if version < 3 {
            upgrade_zeros(&mut value);
        }
        let mut job: JobFile = serde_json::from_value(value).map_err(broken)?;
        // Saved again as this version, so an older FCam says it is newer instead of broken.
        job.version = VERSION;
        job
    };
    check(&job)?;
    Ok(job)
}

/// A zero saved up to job version 2: the point the user's picks or numbers gave.
fn legacy_zero(at: [f64; 3]) -> ZeroSetup {
    ZeroSetup { mode: ZeroMode::Axes, at, ..ZeroSetup::default() }
}

/// Turns every version 2 setup's zero (three numbers) into the object [`legacy_zero`] gives.
fn upgrade_zeros(value: &mut Value) {
    let setups = value.get_mut("setups").and_then(Value::as_array_mut);
    for setup in setups.into_iter().flatten() {
        if let Some(zero) = setup.get_mut("zero")
            && zero.is_array()
        {
            let at = zero.take();
            *zero = json!({"mode": "axes", "at": at});
        }
    }
}

/// A setup's name: one line of 1 to 64 characters.
fn setup_name(name: &str) -> Result<String, EntryError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(refuse("name", format!("der Name der Aufspannung hat 1 bis {MAX_NAME} Zeichen in einer Zeile")));
    }
    Ok(name.to_owned())
}

/// The rules every saved job keeps.
fn check(job: &JobFile) -> Result<(), EntryError> {
    if job.operation_count() > MAX_OPERATIONS {
        return Err(refuse("job", format!("ein Job hat höchstens {MAX_OPERATIONS} Bearbeitungen")));
    }
    if job.tools.len() > MAX_TOOLS {
        return Err(refuse("job", format!("ein Job hat höchstens {MAX_TOOLS} Werkzeuge")));
    }
    if job.setups.is_empty() || job.setups.len() > MAX_SETUPS {
        return Err(refuse("setup", format!("ein Job hat 1 bis {MAX_SETUPS} Aufspannungen")));
    }
    for (i, setup) in job.setups.iter().enumerate() {
        if setup_name(&setup.name)? != setup.name {
            return Err(refuse("name", format!("`{}`: der Name der Aufspannung beginnt und endet ohne Leerzeichen", setup.name)));
        }
        if job.setups[..i].iter().any(|s| s.name == setup.name) {
            return Err(refuse("name", format!("die Aufspannung `{}` steht zweimal im Job", setup.name)));
        }
        check_setup(setup)?;
        if let Some(m) = &setup.machine
            && (m.trim().is_empty() || m.trim() != m || m.chars().count() > MAX_NAME)
        {
            return Err(refuse("machine", format!("`{}`: der Name der Maschine hat 1 bis {MAX_NAME} Zeichen ohne Leerzeichen am Rand", setup.name)));
        }
        for (n, op) in setup.operations.iter().enumerate() {
            if !crate::OPERATION_ENTRIES.contains(&op.entry.as_str()) {
                return Err(refuse("operations", format!("{} Bearbeitung {}: FCam kennt `{}` nicht", setup.name, n + 1, op.entry)));
            }
        }
    }
    if !job.setups.iter().any(|s| s.name == job.current) {
        return Err(refuse("setup", format!("die aktuelle Aufspannung `{}` ist nicht im Job", job.current)));
    }
    for (i, tool) in job.tools.iter().enumerate() {
        tool.validate().map_err(|e| refuse("tools", format!("T{}: {e}", tool.number)))?;
        if job.tools[..i].iter().any(|t| t.number == tool.number) {
            return Err(refuse("tools", format!("T{} steht zweimal im Job", tool.number)));
        }
    }
    Ok(())
}

fn check_setup(setup: &Setup) -> Result<(), EntryError> {
    if setup.zero.at.iter().any(|c| !c.is_finite()) {
        return Err(refuse("zero_x", "der Nullpunkt muss aus endlichen Zahlen bestehen"));
    }
    if setup.zero.follows && !setup.zero.uses_box() {
        return Err(refuse("follows", "nur ein Nullpunkt an einem Kasten folgt dem Modell; ein gewählter Punkt bleibt, wo er ist"));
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

/// Writes the whole job into the open design. The entry's run is one undo step, and a failed run
/// changes nothing, so a refusal after this leaves the job as it was.
pub(crate) fn save(host: &mut dyn Host, job: &JobFile) -> Result<(), EntryError> {
    check(job)?;
    job_file(&job.name)?;
    let value = serde_json::to_value(job).map_err(|e| refuse("job", e.to_string()))?;
    let size = serde_json::to_vec(&value).map_err(|e| refuse("job", e.to_string()))?.len();
    if size > MAX_BYTES {
        return Err(refuse("job", "der Job würde größer als 1 MiB"));
    }
    // A merge patch merges objects field by field: drop the old job first, so no field it had
    // stays beside the new one.
    let name = job.name.as_str();
    host.run(STORAGE_PATCH, json!({"patch": {JOBS: {name: null}}}))?;
    host.run(STORAGE_PATCH, json!({"patch": {JOBS: {name: value}}}))?;
    Ok(())
}

/// The tool kinds an operation entry cuts with, by its own fields.
pub(crate) fn tool_kinds(entry: &str, params: &Map<String, Value>) -> &'static [ToolKind] {
    let kind = params.get("kind").and_then(Value::as_str);
    match entry {
        "hole-pattern" | "model-holes" => &[ToolKind::Drill, ToolKind::CentreDrill, ToolKind::Reamer],
        "model-bore" => match kind {
            Some("thread") => &[ToolKind::ThreadMill],
            Some("tap") => &[ToolKind::Tap],
            _ => &[ToolKind::FlatEndmill],
        },
        "sketch-edge" => &[ToolKind::Chamfer, ToolKind::VBit],
        // Contour, pocket, slot and facing cut with the flat or the corner-radius end mill.
        _ => &[ToolKind::FlatEndmill, ToolKind::BullNose],
    }
}

pub(crate) fn kind_name(kind: ToolKind) -> String {
    serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// Adds `setup`'s and the tool's fields to an operation's own fields, for an entry that accepts
/// `keys`. The call itself may not give them: in a job they come from the setup and the tool.
/// `zero` is the setup's zero in model coordinates as [`zero::current`] gives it now.
pub(crate) fn fill(
    host: &mut dyn Host,
    job: &JobFile,
    setup: &Setup,
    zero: [f64; 3],
    entry: &str,
    keys: &[&str],
    params: &mut Map<String, Value>,
) -> Result<(), EntryError> {
    // An edit form carries its owning setup. The dispatcher selects the current setup, so this
    // check must happen before planning: a setup change while the form was open must not replace
    // the same operation number elsewhere. Only the planning copy loses this envelope field.
    match params.remove("setup") {
        None | Some(Value::Null) => {}
        Some(value) => {
            let owner = value
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| refuse("setup", "muss den Namen der ursprünglichen Aufspannung enthalten"))?;
            if owner != setup.name {
                return Err(refuse(
                    crate::REPLACE,
                    format!("das Formular gehört zu Aufspannung `{owner}`, aktuell ist aber `{}`; öffne die Bearbeitung dort erneut", setup.name),
                ));
            }
        }
    }
    if let Some(key) = SETUP_FIELDS.iter().chain(TOOL_FIELDS).find(|k| params.contains_key(**k)) {
        let from = if SETUP_FIELDS.contains(key) { "der Aufspannung" } else { "dem Werkzeug" };
        return Err(refuse(key, format!("kommt im Job `{}` aus {from}", job.name)));
    }
    // The entries plan in the setup's frame (see `turn`), so the zero is turned the same way.
    let zero = setup.frame().to_setup(zero);
    let values = [("zero_x", json!(zero[0])), ("zero_y", json!(zero[1])), ("zero_z", json!(zero[2])), ("post", json!(setup.post))];
    for (key, value) in values {
        if keys.contains(&key) {
            params.insert(key.into(), value);
        }
    }
    if keys.contains(&"coolant") && !params.contains_key("coolant") {
        params.insert("coolant".into(), json!(setup.coolant));
    }
    // "Start bei Rohteil-Oberkante" (FCam 0.54): the stock's top in the setup's frame, read only
    // when an operation starts there, as the stock can take a simulation to resolve.
    if crate::heights::ENTRIES.contains(&entry) && params.get("start").and_then(Value::as_str) == Some(crate::heights::START_STOCK) {
        let s = job.setups.iter().position(|x| x.name == setup.name).ok_or_else(|| refuse("setup", "keine solche Aufspannung"))?;
        let shape = setup_stock(host, job, s)?;
        let (lo, hi) = crate::sheet::stock_in_work(&shape, [0.0; 3], setup.frame());
        params.insert(crate::heights::STOCK_TOP_Z.into(), json!(hi[2]));
        params.insert(crate::heights::STOCK_XY.into(), json!([lo[0], lo[1], hi[0], hi[1]]));
    }
    let number = match params.get("tool_number") {
        None => 1,
        Some(v) => {
            v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| refuse("tool_number", "die Werkzeugnummer ist eine ganze Zahl ab 1"))?
        }
    };
    let tool = job.tool_in(setup, number).ok_or_else(|| {
        let set = job.runs_on(setup).map(|m| format!(" noch im Werkzeugsatz der Maschine `{m}`")).unwrap_or_default();
        refuse("tool_number", format!("T{number} ist weder im Job `{}`{set} noch in der Werkzeugliste; lege es zuerst mit „Werkzeug“ an", job.name))
    })?;
    let kinds = tool_kinds(entry, params);
    if !kinds.contains(&tool.kind) {
        let wanted: Vec<String> = kinds.iter().map(|k| kind_name(*k)).collect();
        return Err(refuse("tool_number", format!("T{number} ist ein {}; hier passt {}", kind_name(tool.kind), wanted.join(" oder "))));
    }
    // A tool without a speed of its own runs with its cutting data for the stock's material
    // (the library's own, else the starting tables); only without either does the entry's
    // fallback apply.
    let material = &setup.stock.material;
    // On its machine the speed is held to that machine's spindle; else to every mill's of the list.
    let own = job.machine_of(setup).filter(|m| m.machine.kind != fcam_core::MachineKind::Plasma).map(|m| m.machine.spindle_max);
    let limit = if material.is_empty() || (tool.feed.is_some() && tool.spindle_rpm.is_some()) {
        None
    } else {
        own.or_else(|| crate::machines::spindle_limit(host))
    };
    let (feed, rpm) = speeds_for(tool, material, limit)?;
    let values = [
        ("tool_diameter", Some(tool.diameter)),
        ("flute_length", Some(tool.flute_length)),
        ("feed", feed),
        ("spindle_rpm", rpm),
        ("tip_angle", tool.tip_angle),
        ("tip_diameter", tool.tip_diameter),
        ("corner_radius", tool.corner_radius),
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

/// The feed (mm/min) and spindle speed (1/min) a job operation runs `tool` at: its own values
/// first, then what its cutting data for `material` give with the spindle held to `max_rpm`
/// (the feed follows the speed reached); `None` where neither gives one.
pub(crate) fn speeds_for(tool: &Tool, material: &str, max_rpm: Option<f64>) -> Result<(Option<f64>, Option<f64>), EntryError> {
    if (tool.feed.is_some() && tool.spindle_rpm.is_some()) || material.is_empty() {
        return Ok((tool.feed, tool.spindle_rpm));
    }
    match tool.cutting_for(material) {
        Some(data) => {
            if let (None, Some(rpm)) = (tool.feed, tool.spindle_rpm) {
                data.validate().map_err(|e| refuse("feed", format!("die Schnittdaten für `{material}` sind ungültig: {e}")))?;
                tool.validate().map_err(|e| refuse("spindle_rpm", format!("das Werkzeug ist ungültig: {e}")))?;
                // This must not depend on whether the unused vc-derived rpm is representable.
                // The feed per turn follows the explicitly chosen rpm, mirroring CuttingData.
                let feed = match tool.kind {
                    ToolKind::Tap => rpm * tool.pitch.unwrap_or(data.fz),
                    kind if kind.cuts_down() => rpm * data.fz,
                    _ => rpm * f64::from(tool.flutes) * data.fz,
                };
                if !feed.is_finite() || !(0.0..=1.0e6).contains(&feed) {
                    return Err(refuse("feed", format!("aus der Drehzahl {rpm} und dem Werkzeug folgt ein unzulässiger Vorschub")));
                }
                return Ok((Some(feed.round().max(1.0)), Some(rpm)));
            }
            match data.speeds(tool, max_rpm) {
                Ok(s) => Ok((tool.feed.or(Some(s.feed)), tool.spindle_rpm.or(Some(s.spindle_rpm)))),
                Err(_) => Ok((tool.feed, tool.spindle_rpm)),
            }
        }
        None => Ok((tool.feed, tool.spindle_rpm)),
    }
}

/// `setup` ("Aufspannung"): creates the job; changes a setup, or adds one, and makes it the
/// current one; or removes an empty setup.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetupInput {
    #[serde(default = "default_job")]
    job: String,
    /// Starts a new, empty job under this name, replacing one that is there.
    #[serde(default)]
    new: bool,
    /// The setup's name; empty: the current one (a new job: `Aufspannung 1`). A name the job
    /// doesn't have adds a setup.
    name: Option<String>,
    /// Takes the setup out of the job; it must have no operations and not be the only one.
    #[serde(default)]
    remove: bool,
    /// Where the zero comes from; none: `axes` when a coordinate is given, else unchanged (a new
    /// setup: the model origin).
    zero: Option<ZeroMode>,
    /// The zero's coordinates for `point` and `axes`, in the model (mm); none: unchanged (a new
    /// setup: 0). A picked `geometry` fills them.
    zero_x: Option<f64>,
    zero_y: Option<f64>,
    zero_z: Option<f64>,
    /// The box side each axis of a box zero takes; none: unchanged (a new setup: `min`).
    box_x: Option<BoxSide>,
    box_y: Option<BoxSide>,
    box_z: Option<BoxSide>,
    /// For `per_axis`: where each axis comes from (`stock`, `model` or `value`); none: unchanged,
    /// or `value` when a coordinate is given or picked for it.
    zero_from_x: Option<AxisFrom>,
    zero_from_y: Option<AxisFrom>,
    zero_from_z: Option<AxisFrom>,
    /// Which axes the picked `geometry` gave (set by the entry, not the form): a pick wins over
    /// what `zero_from_*` says for its axis.
    #[serde(default)]
    zero_picked: [bool; 3],
    /// A box zero is found again from the model before each program; none: unchanged.
    follows: Option<bool>,
    /// The stock and its numbers; each none: unchanged (a new setup: the box round the model).
    stock_kind: Option<StockKind>,
    stock_margin: Option<f64>,
    /// A margin per side (FCam 0.49.7): on takes the six below (an empty one: as it was, at
    /// first the margin all round); off: the margin all round again. None: unchanged, or on
    /// when a side is given.
    #[serde(default)]
    stock_margin_sides: Option<bool>,
    #[serde(default)]
    stock_margin_x_min: Option<f64>,
    #[serde(default)]
    stock_margin_x_max: Option<f64>,
    #[serde(default)]
    stock_margin_y_min: Option<f64>,
    #[serde(default)]
    stock_margin_y_max: Option<f64>,
    #[serde(default)]
    stock_margin_z_min: Option<f64>,
    #[serde(default)]
    stock_margin_z_max: Option<f64>,
    stock_min_x: Option<f64>,
    stock_min_y: Option<f64>,
    stock_min_z: Option<f64>,
    stock_max_x: Option<f64>,
    stock_max_y: Option<f64>,
    stock_max_z: Option<f64>,
    stock_center_x: Option<f64>,
    stock_center_y: Option<f64>,
    stock_diameter: Option<f64>,
    stock_inner_diameter: Option<f64>,
    stock_base: Option<f64>,
    stock_height: Option<f64>,
    stock_body: Option<String>,
    stock_material: Option<String>,
    /// New setups default to LinuxCNC; an existing setup keeps its post when this is omitted.
    #[serde(default)]
    post: Option<String>,
    /// 1 to 6 for G54 to G59; 0: none, the control's active one. Omitted: keep an existing
    /// setup's value; a new setup gets G54.
    work_offset: Option<u8>,
    /// How each operation is approached (FCam 0.60.0): `machine` (as the machine says),
    /// `program` (the program's highest move), `height` (`approach_z`) or `machine_zero`
    /// (`G53 G0 Z0`). Omitted: unchanged (a new setup: as the machine says).
    #[serde(default)]
    approach: Option<String>,
    /// The safe height for `approach: height` (work Z, mm).
    #[serde(default)]
    approach_z: Option<f64>,
    /// Coolant for operations that do not say; none: unchanged (a new setup: off).
    #[serde(default)]
    coolant: Option<bool>,
    /// A new job: the job's machine, by its name in the machine list. Else the setup's own
    /// machine: empty: unchanged; `job` (or `keine`): the job's. Its post becomes the setup's.
    #[serde(default)]
    machine: Option<String>,
    /// The model direction the tool comes from; none: unchanged (a new setup: `+z`, from above).
    /// A setup with operations keeps its orientation: their positions are in its frame.
    #[serde(default)]
    orientation: Option<Orientation>,
    /// The model direction setup +X runs along (`+x` … `-z`), or [`X_AXIS_AUTO`] for the
    /// orientation's own; none: unchanged while the orientation stays, else its own.
    #[serde(default)]
    x_axis: Option<String>,
}

/// The `x_axis` value for setup X along the orientation's own direction.
pub(crate) const X_AXIS_AUTO: &str = "auto";

/// What `x_axis` asks: none when it is not given, else the direction (none: the orientation's own).
fn asked_x_axis(input: &SetupInput) -> Result<Option<Option<Orientation>>, EntryError> {
    match input.x_axis.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(X_AXIS_AUTO) => Ok(Some(None)),
        Some(text) => serde_json::from_value(json!(text.to_ascii_lowercase()))
            .map(|x| Some(Some(x)))
            .map_err(|_| refuse("x_axis", format!("`{text}` ist keine Richtung; +x, -x, +y, -y, +z, -z oder {X_AXIS_AUTO}"))),
    }
}

pub(crate) fn default_job() -> String {
    "job".into()
}

fn is_model_box(stock: &StockSetup) -> bool {
    *stock == StockSetup::default()
}

/// The zero's mode and, for `per_axis`, where each axis comes from, as `input` asks given the
/// zero the setup had (`was`). A pick in a box mode keeps the box for the other axes: the zero
/// becomes `per_axis` with the picked axes at the picked coordinates.
fn zero_plan(input: &SetupInput, was: Option<ZeroSetup>) -> (ZeroMode, [AxisFrom; 3]) {
    let given = [input.zero_x, input.zero_y, input.zero_z];
    let picked = input.zero_picked;
    let numbers = given.iter().any(Option::is_some);
    let was_mode = was.map(|z| z.mode);
    let asked_mode = match input.zero {
        Some(mode) => mode,
        None if numbers && was_mode == Some(ZeroMode::PerAxis) => ZeroMode::PerAxis,
        None if numbers => ZeroMode::Axes,
        None => was_mode.unwrap_or_default(),
    };
    let mode =
        if picked.iter().any(|p| *p) && matches!(asked_mode, ZeroMode::ModelBox | ZeroMode::StockBox) { ZeroMode::PerAxis } else { asked_mode };
    // What an axis comes from when nothing in the call says: as it was, or what the mode it
    // switches from gave.
    let base = match (asked_mode, was) {
        (ZeroMode::ModelBox, _) => [AxisFrom::Model; 3],
        (ZeroMode::PerAxis, Some(z)) if z.mode == ZeroMode::PerAxis => z.from,
        (ZeroMode::PerAxis, Some(z)) if matches!(z.mode, ZeroMode::Point | ZeroMode::Axes) => [AxisFrom::Value; 3],
        (ZeroMode::PerAxis, Some(z)) if z.mode == ZeroMode::ModelBox => [AxisFrom::Model; 3],
        _ => [AxisFrom::Stock; 3],
    };
    let asked = [input.zero_from_x, input.zero_from_y, input.zero_from_z];
    let from = std::array::from_fn(|i| {
        if picked[i] {
            AxisFrom::Value
        } else if let Some(f) = asked[i] {
            f
        } else if given[i].is_some() {
            AxisFrom::Value
        } else {
            base[i]
        }
    });
    (mode, from)
}

/// The zero `input` asks for, given the one the setup had (`was`, none for a new setup): what the
/// call leaves out stays as it was. A box zero is resolved from the model now and keeps that
/// point; one that follows is resolved again before each program.
fn zero_of(host: &mut dyn Host, input: &SetupInput, was: Option<ZeroSetup>, stock: Option<&StockShape>) -> Result<ZeroSetup, EntryError> {
    let given = [input.zero_x, input.zero_y, input.zero_z];
    let (mode, from) = zero_plan(input, was);
    let old = was.unwrap_or_default();
    let corner =
        zero::BoxCorner { x: input.box_x.unwrap_or(old.corner.x), y: input.box_y.unwrap_or(old.corner.y), z: input.box_z.unwrap_or(old.corner.z) };
    let planned = ZeroSetup { mode, at: [0.0; 3], corner, follows: false, from };
    let follows = input.follows.unwrap_or(old.follows && planned.uses_box());
    if follows && !planned.uses_box() {
        return Err(refuse("follows", "nur ein Nullpunkt am Modell- oder Rohteilkasten folgt dem Modell; ein gewählter Punkt bleibt, wo er ist"));
    }
    let at = match mode {
        ZeroMode::ModelOrigin => {
            if given.iter().flatten().any(|v| *v != 0.0) {
                return Err(refuse("zero", "der Modellursprung ist X0 Y0 Z0; für andere Koordinaten `axes`, `per_axis` oder `point` wählen"));
            }
            [0.0; 3]
        }
        ZeroMode::Point | ZeroMode::Axes => std::array::from_fn(|i| given[i].unwrap_or(old.at[i])),
        ZeroMode::ModelBox | ZeroMode::StockBox => {
            if let Some(i) = given.iter().position(Option::is_some) {
                return Err(refuse(
                    ["zero_x", "zero_y", "zero_z"][i],
                    "beim Nullpunkt am Kasten bleiben X, Y und Z leer; der Kasten gibt sie (für einzelne Achsen „je Achse wählbar“ wählen)",
                ));
            }
            zero::resolve(host, &ZeroSetup { follows, ..planned }, stock)?
        }
        ZeroMode::PerAxis => {
            let at = std::array::from_fn(|i| given[i].unwrap_or(old.at[i]));
            zero::resolve(host, &ZeroSetup { at, follows, ..planned }, stock)?
        }
    };
    let from = if mode == ZeroMode::PerAxis { from } else { [AxisFrom::Stock; 3] };
    Ok(ZeroSetup { mode, at, corner, follows, from })
}

/// A new setup's zero when the call names none: the stock's corner where the machine's X and Y
/// are lowest and the top the tool comes from (X min, Y min, Z max in the setup's frame),
/// following the model.
fn stock_zero(frame: Frame, shape: &StockShape) -> ZeroSetup {
    let corner = frame.model_corner([BoxSide::Min, BoxSide::Min, BoxSide::Max]);
    let (min, max) = shape.min_max();
    ZeroSetup { mode: ZeroMode::StockBox, at: corner.point(min, max), corner, follows: true, from: [AxisFrom::Stock; 3] }
}

pub(crate) fn setup(host: &mut dyn Host, input: SetupInput) -> Result<Value, EntryError> {
    let named = input.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    if input.new && input.remove {
        return Err(refuse("remove", "ein neuer Job hat nur seine erste Aufspannung"));
    }
    if input.new {
        let name = setup_name(named.unwrap_or(FIRST_SETUP))?;
        job_file(&input.job)?;
        let frame = Frame::new(input.orientation.unwrap_or_default(), asked_x_axis(&input)?.flatten())?;
        let setup = Setup {
            name: name.clone(),
            zero: ZeroSetup::default(),
            post: input.post.clone().unwrap_or_else(crate::linuxcnc),
            machine: None,
            work_offset: match input.work_offset {
                Some(0) => None,
                Some(n) => Some(n),
                None => Some(NEW_WORK_OFFSET),
            },
            approach: approach_input(&input, None)?,
            coolant: input.coolant.unwrap_or(false),
            orientation: frame.tool,
            x_axis: frame.x,
            stock: stock_of(&input, None),
            operations: Vec::new(),
        };
        if let Some(a) = setup.approach {
            check_approach(a, f64::NEG_INFINITY, &setup.post, &setup.name)?;
        }
        let mut job = JobFile {
            format: FORMAT.into(),
            version: VERSION,
            name: input.job.trim().to_owned(),
            tools: Vec::new(),
            current: name,
            setups: vec![setup],
            machine: None,
            machines: Vec::new(),
        };
        if let Some(machine) = input.machine.as_deref().filter(|m| !m.trim().is_empty() && !machines::follows_job(m)) {
            set_machine(host, &mut job, Some(machine))?;
        }
        finish_setup(host, &mut job, 0, &input, None)?;
        crate::preview::clear_context(host, &job.name, None)?;
        save(host, &job)?;
        return Ok(summary(&job));
    }
    let mut job = load(host, &input.job)?;
    let name = setup_name(named.unwrap_or(&job.current))?;
    let found = job.setups.iter().position(|s| s.name == name);
    if input.remove {
        let i = found.ok_or_else(|| refuse("name", format!("der Job `{}` hat keine Aufspannung `{name}`", job.name)))?;
        if job.setups.len() == 1 {
            return Err(refuse("remove", "die einzige Aufspannung eines Jobs bleibt; lege einen neuen Job an"));
        }
        let count = job.setups[i].operations.len();
        if count > 0 {
            return Err(refuse("remove", format!("`{name}` hat {count} Bearbeitungen; entferne sie zuerst mit „Job“")));
        }
        crate::preview::clear_context(host, &job.name, Some(&name))?;
        job.setups.remove(i);
        if job.current == name {
            job.current = job.setups.first().map(|s| s.name.clone()).unwrap_or_default();
        }
    } else {
        let coolant = input.coolant.unwrap_or_else(|| found.is_some_and(|i| job.setups[i].coolant));
        let was = found.map(|i| job.setups[i].frame());
        let orientation = input.orientation.or(was.map(|f| f.tool)).unwrap_or_default();
        // X keeps its direction while the tool's does; a new tool direction starts from its own X.
        let x = match asked_x_axis(&input)? {
            Some(x) => x,
            None => was.filter(|f| f.tool == orientation).and_then(|f| f.x),
        };
        let frame = Frame::new(orientation, x)?;
        if let (Some(i), Some(was)) = (found, was)
            && was != frame
            && !job.setups[i].operations.is_empty()
        {
            return Err(refuse(
                if was.tool == frame.tool { "x_axis" } else { "orientation" },
                format!(
                    "gewählt ist „{}“, aber `{name}` hat Bearbeitungen in der Lage „{}“ und behält sie; im Formular „{}“ lassen, die Bearbeitungen zuerst entfernen oder eine neue Aufspannung anlegen",
                    frame.label(),
                    was.label(),
                    was.label()
                ),
            ));
        }
        let was_zero = found.map(|i| job.setups[i].zero);
        let stock = stock_of(&input, found.map(|i| &job.setups[i].stock));
        let operations = match found {
            Some(i) => std::mem::take(&mut job.setups[i].operations),
            None if job.setups.len() >= MAX_SETUPS => return Err(refuse("name", format!("ein Job hat höchstens {MAX_SETUPS} Aufspannungen"))),
            None => Vec::new(),
        };
        // The setup's own machine; none: the job's.
        let asked = input.machine.as_deref().map(str::trim).filter(|m| !m.is_empty());
        let machine = match asked {
            None => found.and_then(|i| job.setups[i].machine.clone()),
            Some(m) if machines::follows_job(m) => None,
            Some(m) => Some(machine_named(host, m)?.machine.name),
        };
        let runs_on = machine.clone().or_else(|| job.machine.clone());
        let machine_post = match &runs_on {
            Some(m) => machine_named(host, m)?.machine.post,
            None => None,
        };
        let post = match (&machine_post, &input.post) {
            // Choosing the machine in this call takes its control, whatever the form's post says.
            (Some(p), _) if asked.is_some() => p.clone(),
            (Some(p), Some(given)) if given != p => {
                let whose = if machine.is_some() { format!("`{name}`") } else { format!("der Job `{}`", job.name) };
                return Err(refuse(
                    "post",
                    format!(
                        "{whose} läuft auf der Maschine `{}` mit der Steuerung {}; eine andere Steuerung: erst die Maschine der Aufspannung oder des Jobs ändern",
                        runs_on.as_deref().unwrap_or_default(),
                        post_label(p)
                    ),
                ));
            }
            (Some(p), _) => p.clone(),
            (None, _) => input.post.clone().or_else(|| found.and_then(|i| job.setups.get(i).map(|s| s.post.clone()))).unwrap_or_else(crate::linuxcnc),
        };
        let work_offset = match input.work_offset {
            Some(0) => None,
            Some(n) => Some(n),
            // Omitted: an existing setup keeps its own, a new one gets G54.
            None => match found {
                Some(i) => job.setups.get(i).and_then(|s| s.work_offset),
                None => Some(NEW_WORK_OFFSET),
            },
        };
        let approach = approach_input(&input, found.and_then(|i| job.setups.get(i)).and_then(|s| s.approach))?;
        let setup = Setup {
            name: name.clone(),
            zero: was_zero.unwrap_or_default(),
            post,
            machine,
            work_offset,
            approach,
            coolant,
            orientation: frame.tool,
            x_axis: frame.x,
            stock,
            operations,
        };
        // G53 for Heidenhain is refused here already, not only when the program is written.
        if let Some(a) = setup.approach {
            check_approach(a, f64::NEG_INFINITY, &setup.post, &setup.name)?;
        }
        let i = match found {
            Some(i) => {
                job.setups[i] = setup;
                i
            }
            None => {
                job.setups.push(setup);
                job.setups.len() - 1
            }
        };
        finish_setup(host, &mut job, i, &input, was_zero)?;
        job.current = name;
    }
    save(host, &job)?;
    Ok(summary(&job))
}

/// The stock `input` asks for, given the one the setup had (`was`): each field it leaves out
/// stays as it was (a new setup: the box round the model).
fn stock_of(input: &SetupInput, was: Option<&StockSetup>) -> StockSetup {
    let mut stock = was.cloned().unwrap_or_default();
    let set = |slot: &mut f64, value: Option<f64>| {
        if let Some(v) = value {
            *slot = v;
        }
    };
    if let Some(kind) = input.stock_kind {
        stock.kind = kind;
    }
    set(&mut stock.margin, input.stock_margin);
    let sides = [
        input.stock_margin_x_min,
        input.stock_margin_x_max,
        input.stock_margin_y_min,
        input.stock_margin_y_max,
        input.stock_margin_z_min,
        input.stock_margin_z_max,
    ];
    match input.stock_margin_sides {
        Some(false) => stock.sides = None,
        on if on == Some(true) || sides.iter().any(Option::is_some) => {
            let mut each = stock.margins();
            for (slot, side) in each.iter_mut().zip(sides) {
                set(slot, side);
            }
            stock.sides = Some(each);
        }
        _ => {}
    }
    let corners = [(input.stock_min_x, input.stock_max_x), (input.stock_min_y, input.stock_max_y), (input.stock_min_z, input.stock_max_z)];
    for (i, (lo, hi)) in corners.into_iter().enumerate() {
        set(&mut stock.min[i], lo);
        set(&mut stock.max[i], hi);
    }
    set(&mut stock.center[0], input.stock_center_x);
    set(&mut stock.center[1], input.stock_center_y);
    set(&mut stock.diameter, input.stock_diameter);
    set(&mut stock.inner_diameter, input.stock_inner_diameter);
    set(&mut stock.base, input.stock_base);
    set(&mut stock.height, input.stock_height);
    if let Some(body) = &input.stock_body {
        stock.body = body.trim().to_owned();
    }
    if let Some(material) = &input.stock_material {
        // "none" is the dialog's "kein Werkstoff" (FCam 0.49.5): the same as an empty value.
        let material = material.trim();
        stock.material = if material == NO_MATERIAL { String::new() } else { material.to_owned() };
    }
    stock
}

/// Resolves setup `i`'s stock against the model (it must hold the part) and then its zero, which
/// may sit on that stock, and checks the setup. A new setup whose call names no zero gets the
/// stock zero ([`stock_zero`]); without a body to take the stock from, the model origin.
fn finish_setup(host: &mut dyn Host, job: &mut JobFile, i: usize, input: &SetupInput, was: Option<ZeroSetup>) -> Result<(), EntryError> {
    let (kind, frame) = job.setups.get(i).map(|s| (s.stock.kind, s.frame())).ok_or_else(|| refuse("setup", "keine solche Aufspannung"))?;
    let named = input.zero.is_some() || [input.zero_x, input.zero_y, input.zero_z].iter().any(Option::is_some);
    let default = was.is_none() && !named;
    let (mode, from) = zero_plan(input, was);
    let on_stock = ZeroSetup { mode, from, ..ZeroSetup::default() }.uses_stock();
    let shape = if needs_stock(kind, on_stock) || default {
        match setup_stock(host, job, i) {
            Ok(shape) => Some(shape),
            // The box round a model that has no body yet: the zero stays at the model origin.
            Err(_) if default && kind == StockKind::ModelBox => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    let zero = match (default, &shape) {
        (true, Some(shape)) => stock_zero(frame, shape),
        (true, None) => ZeroSetup::default(),
        (false, _) => zero_of(host, input, was, shape.as_ref())?,
    };
    let setup = job.setups.get_mut(i).ok_or_else(|| refuse("setup", "keine solche Aufspannung"))?;
    setup.zero = zero;
    check_setup(setup)
}

/// Whether a setup's stock must be resolved: the box round the model holds the part by itself, so
/// it is read only when the zero sits on it. A job without a model (shapes from numbers) keeps
/// working with it.
fn needs_stock(kind: StockKind, zero_on_stock: bool) -> bool {
    kind != StockKind::ModelBox || zero_on_stock
}

/// Setup `s`'s stock as exact geometry now, checked to hold the whole model; `from_preceding`
/// takes the preceding setup's. A refusal names the setup entry's field.
pub(crate) fn setup_stock(host: &mut dyn Host, job: &JobFile, s: usize) -> Result<StockShape, EntryError> {
    let setup = job.setups.get(s).ok_or_else(|| refuse("setup", "keine solche Aufspannung"))?;
    let previous = match (setup.stock.kind, s.checked_sub(1)) {
        (StockKind::FromPreceding, Some(p)) => Some(setup_stock(host, job, p)?),
        _ => None,
    };
    stock::resolve(host, &setup.stock, previous.as_ref()).map_err(|e| {
        let field = match e.field.as_str() {
            "kind" | "stock" => "stock_kind",
            "margin" => "stock_margin",
            "margin_x_min" => "stock_margin_x_min",
            "margin_x_max" => "stock_margin_x_max",
            "margin_y_min" => "stock_margin_y_min",
            "margin_y_max" => "stock_margin_y_max",
            "margin_z_min" => "stock_margin_z_min",
            "margin_z_max" => "stock_margin_z_max",
            "min" => "stock_min_x",
            "max" => "stock_max_x",
            "center" => "stock_center_x",
            "diameter" => "stock_diameter",
            "inner_diameter" => "stock_inner_diameter",
            "base" => "stock_base",
            "height" => "stock_height",
            "body" => "stock_body",
            "material" => "stock_material",
            other => other,
        };
        let reason = if job.setups.len() > 1 { format!("Rohteil von „{}“: {}", setup.name, e.reason) } else { format!("Rohteil: {}", e.reason) };
        EntryError { field: field.to_owned(), reason, command: e.command.clone() }
    })
}

/// Setup `s`'s zero in model coordinates as its program is written with it now (a following
/// stock zero takes the stock's corner).
pub(crate) fn setup_zero(host: &mut dyn Host, job: &JobFile, s: usize) -> Result<[f64; 3], EntryError> {
    let setup = job.setups.get(s).ok_or_else(|| refuse("setup", "keine solche Aufspannung"))?;
    if setup.zero.uses_stock() && setup.zero.follows {
        let shape = setup_stock(host, job, s)?;
        return zero::current_with(host, &setup.zero, Some(&shape));
    }
    zero::current(host, &setup.zero)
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
    /// The corner radius of a corner-radius end mill (`bull_nose`), mm.
    corner_radius: Option<f64>,
    /// The neck of a T-slot cutter (`t_slot`), thinner than its disc, mm.
    shank_diameter: Option<f64>,
    pitch: Option<f64>,
    flutes: Option<u32>,
    feed: Option<f64>,
    spindle_rpm: Option<f64>,
    /// Fills an empty feed and spindle speed with starting values for this material.
    material: Option<String>,
    #[serde(default)]
    remove: bool,
    /// Where the tool is defined: the job (default), a machine's tool set (`machine`) or the
    /// personal library in the `cam` folder.
    #[serde(default)]
    ziel: ToolTarget,
    /// `ziel: machine`: the machine of the list whose tool set it is.
    machine: Option<String>,
    /// `action: copy`: the job the tools come from; neither this nor `from_machine`: the library.
    from_job: Option<String>,
    /// `action: copy`: the machine whose tool set they come from.
    from_machine: Option<String>,
    /// `action: copy`: only this tool; none: every one.
    only: Option<u32>,
    /// `action: renumber`: the number tool `number` gets.
    to_number: Option<u32>,
    /// Copies tool `number` from the library into the job as it is there; the other tool fields
    /// stay empty.
    #[serde(default)]
    take: bool,
    /// What the entry does: define (the default, with `take` and `remove` as before), list the
    /// library with what each tool suits, or take every suitable library tool into the job.
    #[serde(default)]
    action: ToolAction,
}

/// The `tool` entry's action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolAction {
    #[default]
    Define,
    /// Defines a new tool: as [`ToolAction::Define`], but a number already used in the target is
    /// refused, naming the tool there and a free number, instead of replacing that tool.
    Add,
    List,
    TakeSuitable,
    /// Copies the tools of a job, a machine's tool set or the library into the target (`ziel`).
    Copy,
    /// Gives tool `number` of the job, of a machine's tool set or of the library (`ziel`) the
    /// number `to_number`, and the operations that cut with it follow.
    Renumber,
}

/// Where the `tool` entry acts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolTarget {
    #[default]
    Job,
    Machine,
    Library,
}

/// Whose tool a `tool` form changes.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Owner<'a> {
    Job(&'a str),
    Machine(&'a str),
    Library,
}

fn flat_endmill() -> ToolKind {
    ToolKind::FlatEndmill
}

/// The tool the entry's fields describe, with starting speeds from `material` where it gives none.
fn tool_of(input: &ToolEntryInput) -> Result<Tool, EntryError> {
    let diameter = input.diameter.ok_or_else(|| refuse("diameter", "ein Werkzeug braucht seinen Durchmesser"))?;
    let mut tool = Tool::new(input.number, input.kind, diameter, input.flute_length.unwrap_or(20.0));
    tool.corner_radius = crate::corner_radius(input.kind, diameter, input.corner_radius)?;
    tool.tip_angle = input.tip_angle;
    tool.tip_diameter = input.tip_diameter;
    tool.shank_diameter = input.shank_diameter;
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
    Ok(tool)
}

/// With `action: add`: refuses `number` when `tools` (of `place`, e.g. „in der
/// Werkzeugbibliothek“) has it, naming that tool and the lowest free number.
fn number_free(input: &ToolEntryInput, tools: &[Tool], place: &str) -> Result<(), EntryError> {
    if input.action != ToolAction::Add {
        return Ok(());
    }
    let Some(there) = tools.iter().find(|t| t.number == input.number) else { return Ok(()) };
    let free = (1..=9999u32).find(|n| !tools.iter().any(|t| t.number == *n)).unwrap_or(9999);
    Err(refuse(
        "number",
        format!(
            "T{} gibt es {place} schon ({} Ø{}); eine freie Nummer ist T{free}. Zum Ersetzen „Anlegen / ändern“ wählen",
            input.number,
            kind_name(there.kind),
            mm(there.diameter)
        ),
    ))
}

/// The `tool` entry on the personal library: defines, changes or removes one of its tools.
fn library_tool(host: &mut dyn Host, input: &ToolEntryInput) -> Result<Value, EntryError> {
    if input.take {
        return Err(refuse("take", "übernehmen geht aus der Bibliothek in einen Job: Ziel `job` wählen"));
    }
    let mut lib = library::load(host)?;
    if input.remove {
        library::remove(&mut lib, input.number)?;
    } else {
        number_free(input, &lib.tools, "in der Werkzeugbibliothek")?;
        let old = lib.tools.iter().find(|t| t.number == input.number).cloned();
        library::define(&mut lib, keep_unshown(tool_of(input)?, old.as_ref()))?;
    }
    library::save(host, &lib)?;
    let tools: Vec<Value> = lib
        .tools
        .iter()
        .map(|t| json!({"number": t.number, "kind": kind_name(t.kind), "diameter": t.diameter, "flute_length": t.flute_length}))
        .collect();
    Ok(json!({"library": library::TOOLS_FILE, "count": tools.len(), "tools": tools}))
}

pub(crate) fn tool(host: &mut dyn Host, input: ToolEntryInput) -> Result<Value, EntryError> {
    if input.action != ToolAction::Define && (input.take || input.remove) {
        return Err(refuse("action", "„übernehmen“ und „entfernen“ gehören zur Aktion „Anlegen/Ändern“"));
    }
    match input.action {
        ToolAction::List => return crate::toolpick::list(host, &input.job),
        ToolAction::TakeSuitable => return crate::toolpick::take_suitable(host, &input.job),
        ToolAction::Copy => return copy_tools(host, &input),
        ToolAction::Renumber => return renumber_tool(host, &input),
        ToolAction::Define | ToolAction::Add => {}
    }
    match input.ziel {
        ToolTarget::Library => return library_tool(host, &input),
        ToolTarget::Machine => return machine_tool(host, &input),
        ToolTarget::Job => {}
    }
    let mut job = load(host, &input.job)?;
    let number = input.number;
    if input.take {
        if input.remove {
            return Err(refuse("take", "übernehmen und entfernen gehen nicht zusammen"));
        }
        let tool = library::take(&library::load(host)?, number)?;
        match job.tools.iter_mut().find(|t| t.number == number) {
            Some(slot) => *slot = tool,
            None => job.tools.push(tool),
        }
        job.tools.sort_by_key(|t| t.number);
    } else if input.remove {
        let users: Vec<String> = job
            .setups
            .iter()
            .flat_map(|s| s.operations.iter().enumerate().map(move |(i, op)| (s, i, op)))
            .filter(|(_, _, op)| op_tool(op) == u64::from(number))
            .map(|(s, i, _)| if job.setups.len() == 1 { (i + 1).to_string() } else { format!("{} {}", s.name, i + 1) })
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
        number_free(&input, &job.tools, &format!("im Job „{}“", job.name))?;
        let fresh = tool_of(&input)?;
        match job.tools.iter_mut().find(|t| t.number == number) {
            Some(slot) => *slot = keep_unshown(fresh, Some(slot)),
            None => job.tools.push(fresh),
        }
        job.tools.sort_by_key(|t| t.number);
    }
    save(host, &job)?;
    Ok(summary(&job))
}

/// Puts `tool` into `tools` in place of one under its number, kept in order of numbers.
fn put(tools: &mut Vec<Tool>, tool: Tool) {
    match tools.iter_mut().find(|t| t.number == tool.number) {
        Some(slot) => *slot = tool,
        None => tools.push(tool),
    }
    tools.sort_by_key(|t| t.number);
}

/// The machine `ziel: machine` names.
fn target_machine(input: &ToolEntryInput) -> Result<&str, EntryError> {
    input
        .machine
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| refuse("machine", "welche Maschine? Gib ihren Namen aus der Maschinenliste an"))
}

fn machine_index(list: &machines::MachineList, name: &str) -> Result<usize, EntryError> {
    list.machines
        .iter()
        .position(|m| m.machine.name.eq_ignore_ascii_case(name.trim()))
        .ok_or_else(|| refuse("machine", machines::missing(list, name)))
}

/// A machine's tool set in short, for the entry's reply.
fn machine_set_reply(entry: &MachineEntry) -> Value {
    let tools: Vec<Value> = entry
        .tools
        .iter()
        .map(|t| json!({"number": t.number, "kind": kind_name(t.kind), "diameter": t.diameter, "flute_length": t.flute_length}))
        .collect();
    json!({"machine": entry.machine.name, "file": machines::MACHINES_FILE, "count": tools.len(), "tools": tools})
}

/// The `tool` entry on a machine's tool set: defines, changes or removes one of its tools, or
/// takes one from the library.
fn machine_tool(host: &mut dyn Host, input: &ToolEntryInput) -> Result<Value, EntryError> {
    let name = target_machine(input)?;
    let mut list = machines::load(host)?;
    let i = machine_index(&list, name)?;
    let machine = list.machines[i].machine.name.clone();
    let number = input.number;
    if input.take {
        if input.remove {
            return Err(refuse("take", "übernehmen und entfernen gehen nicht zusammen"));
        }
        let tool = library::take(&library::load(host)?, number)?;
        put(&mut list.machines[i].tools, tool);
    } else if input.remove {
        let users = machine_tool_users(host, &machine, number)?;
        if !users.is_empty() {
            return Err(refuse("remove", format!("T{number} von `{machine}` wird von Bearbeitung {} gebraucht", users.join(", "))));
        }
        let tools = &mut list.machines[i].tools;
        let before = tools.len();
        tools.retain(|t| t.number != number);
        if tools.len() == before {
            return Err(refuse("number", format!("T{number} ist nicht im Werkzeugsatz von `{machine}`")));
        }
    } else {
        number_free(input, &list.machines[i].tools, &format!("im Werkzeugsatz von „{machine}“"))?;
        let fresh = tool_of(input)?;
        let old = list.machines[i].tools.iter().find(|t| t.number == number).cloned();
        put(&mut list.machines[i].tools, keep_unshown(fresh, old.as_ref()));
    }
    machines::check_tools(&machine, &list.machines[i].tools)?;
    machines::save(host, &list)?;
    Ok(machine_set_reply(&list.machines[i]))
}

/// The operations of this design's jobs that cut with tool `number` of `machine`'s set: on a
/// setup that runs on it, in a job without a tool of its own under that number.
fn machine_tool_users(host: &mut dyn Host, machine: &str, number: u32) -> Result<Vec<String>, EntryError> {
    let document = read_document(host)?;
    let mut users = Vec::new();
    for (name, saved) in document.get(JOBS).and_then(Value::as_object).into_iter().flatten() {
        let Ok(bytes) = serde_json::to_vec(saved) else { continue };
        let Ok(job) = parse(&bytes, name) else { continue };
        if job.tools.iter().any(|t| t.number == number) {
            continue;
        }
        for setup in job.setups.iter().filter(|s| job.runs_on(s).is_some_and(|m| m.eq_ignore_ascii_case(machine))) {
            for (i, _) in setup.operations.iter().enumerate().filter(|(_, op)| op_tool(op) == u64::from(number)) {
                users.push(format!("{} in „{}“ von Job „{}“", i + 1, setup.name, job.name));
            }
        }
    }
    Ok(users)
}

/// `tool` with `action: copy`: every tool (or tool `only`) of a job (`from_job`), of a machine's
/// tool set (`from_machine`) or of the library (neither) into the target `ziel` names (the job
/// `job`, the machine `machine` or the library). A tool under a number the target uses already
/// takes its place there.
fn copy_tools(host: &mut dyn Host, input: &ToolEntryInput) -> Result<Value, EntryError> {
    let from_job = input.from_job.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let from_machine = input.from_machine.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let (source, tools) = match (from_job, from_machine) {
        (Some(_), Some(_)) => return Err(refuse("from_machine", "kopiere aus einem Job oder aus einer Maschine, nicht aus beiden")),
        (Some(j), None) => {
            let job = load(host, j)?;
            (format!("Job „{}“", job.name), job.tools)
        }
        (None, Some(m)) => {
            let list = machines::load(host)?;
            let entry = machines::find(&list, m).ok_or_else(|| refuse("from_machine", machines::missing(&list, m)))?;
            (format!("Maschine „{}“", entry.machine.name), entry.tools.clone())
        }
        (None, None) => ("Werkzeugbibliothek".to_owned(), library::load(host)?.tools),
    };
    let tools = match input.only {
        Some(n) => vec![tools.into_iter().find(|t| t.number == n).ok_or_else(|| refuse("only", format!("{source} hat kein T{n}")))?],
        None if tools.is_empty() => return Err(refuse("only", format!("{source} hat keine Werkzeuge"))),
        None => tools,
    };
    let numbers: Vec<u32> = tools.iter().map(|t| t.number).collect();
    let target = match input.ziel {
        ToolTarget::Job => {
            let mut job = load(host, &input.job)?;
            if from_job == Some(job.name.as_str()) {
                return Err(refuse("job", format!("„{}“ ist Quelle und Ziel", job.name)));
            }
            for t in tools {
                put(&mut job.tools, t);
            }
            save(host, &job)?;
            format!("Job „{}“", job.name)
        }
        ToolTarget::Machine => {
            let name = target_machine(input)?;
            let mut list = machines::load(host)?;
            let i = machine_index(&list, name)?;
            let machine = list.machines[i].machine.name.clone();
            if from_machine.is_some_and(|m| m.eq_ignore_ascii_case(&machine)) {
                return Err(refuse("machine", format!("„{machine}“ ist Quelle und Ziel")));
            }
            for t in tools {
                put(&mut list.machines[i].tools, t);
            }
            machines::check_tools(&machine, &list.machines[i].tools)?;
            machines::save(host, &list)?;
            format!("Maschine „{machine}“")
        }
        ToolTarget::Library => {
            if from_job.is_none() && from_machine.is_none() {
                return Err(refuse("ziel", "die Werkzeugbibliothek ist Quelle und Ziel"));
            }
            let mut lib = library::load(host)?;
            for t in tools {
                library::define(&mut lib, t)?;
            }
            library::save(host, &lib)?;
            "Werkzeugbibliothek".to_owned()
        }
    };
    Ok(json!({"copied": numbers, "from": source, "to": target}))
}

/// The numbers `action: renumber` changes: tool `number` to `to_number`.
fn renumber_numbers(input: &ToolEntryInput) -> Result<(u32, u32), EntryError> {
    let from = input.number;
    let to = input.to_number.ok_or_else(|| refuse("to_number", "welche neue Nummer? Gib sie unter „Neue Nummer“ an"))?;
    if !(1..=9999).contains(&to) {
        return Err(refuse("to_number", "die neue Nummer liegt zwischen 1 und 9999"));
    }
    if to == from {
        return Err(refuse("to_number", format!("T{from} hat schon diese Nummer")));
    }
    Ok((from, to))
}

/// Gives operation `op` tool `to` when it cuts with `from`, and names it in `changed`.
fn renumber_op(op: &mut OperationRecord, from: u32, to: u32, place: String, changed: &mut Vec<String>) {
    if op_tool(op) == u64::from(from) {
        op.params.insert("tool_number".into(), json!(to));
        changed.push(place);
    }
}

/// `tool` with `action: renumber`: tool `number` of the target `ziel` names gets the number
/// `to_number`, a number free there; each operation that cuts with exactly that tool follows in
/// the same change. The job's own tool: the operations of its setups that take it from the job
/// (a setup whose machine has its own T`number` keeps that one). A machine's tool: the setups of
/// this design's jobs that run on it. The library's: no operation, as jobs keep their own copies;
/// and the library stays as it is when a job's or a machine's tool is renumbered.
fn renumber_tool(host: &mut dyn Host, input: &ToolEntryInput) -> Result<Value, EntryError> {
    let (from, to) = renumber_numbers(input)?;
    match input.ziel {
        ToolTarget::Job => {
            let mut job = load(host, &input.job)?;
            let Some(k) = job.tools.iter().position(|t| t.number == from) else {
                let machine = job.setups.iter().find(|s| job.in_machine_set(s, from)).and_then(|s| job.runs_on(s));
                return Err(refuse(
                    "number",
                    match machine {
                        Some(m) => {
                            format!("T{from} ist nicht im Job `{}`: es kommt aus dem Werkzeugsatz von `{m}`; dafür Ziel „Maschine“ wählen", job.name)
                        }
                        None => format!("T{from} ist nicht im Job `{}`", job.name),
                    },
                ));
            };
            if job.tools.iter().any(|t| t.number == to) {
                return Err(refuse("to_number", format!("T{to} gibt es schon im Job `{}`", job.name)));
            }
            if let Some(s) = job.setups.iter().find(|s| job.in_machine_set(s, to)) {
                let machine = job.runs_on(s).unwrap_or_default();
                return Err(refuse("to_number", format!("T{to} gibt es schon im Werkzeugsatz von `{machine}`, auf der `{}` läuft", s.name)));
            }
            let mut changed = Vec::new();
            let several = job.setups.len() > 1;
            for s in 0..job.setups.len() {
                if job.in_machine_set(&job.setups[s], from) {
                    continue;
                }
                let setup = &mut job.setups[s];
                for (i, op) in setup.operations.iter_mut().enumerate() {
                    let place = if several { format!("{} {}", setup.name, i + 1) } else { (i + 1).to_string() };
                    renumber_op(op, from, to, place, &mut changed);
                }
            }
            job.tools[k].number = to;
            job.tools.sort_by_key(|t| t.number);
            save(host, &job)?;
            let mut reply = summary(&job);
            reply["renumbered"] = json!({"from": from, "to": to, "operations": changed});
            Ok(reply)
        }
        ToolTarget::Machine => {
            let name = target_machine(input)?;
            let mut list = machines::load(host)?;
            let i = machine_index(&list, name)?;
            let machine = list.machines[i].machine.name.clone();
            let tools = &list.machines[i].tools;
            let k = tools
                .iter()
                .position(|t| t.number == from)
                .ok_or_else(|| refuse("number", format!("T{from} ist nicht im Werkzeugsatz von `{machine}`")))?;
            if tools.iter().any(|t| t.number == to) {
                return Err(refuse("to_number", format!("T{to} gibt es schon im Werkzeugsatz von `{machine}`")));
            }
            // The jobs of this design with a setup on the machine: T`to` must be free there too,
            // or their operations with it would cut with the machine's tool from now on.
            let document = read_document(host)?;
            let names: Vec<String> = document.get(JOBS).and_then(Value::as_object).map(|jobs| jobs.keys().cloned().collect()).unwrap_or_default();
            let mut changed_jobs = Vec::new();
            let mut changed = Vec::new();
            for name in names {
                let Ok(mut job) = load(host, &name) else { continue };
                let on: Vec<usize> =
                    (0..job.setups.len()).filter(|&s| job.runs_on(&job.setups[s]).is_some_and(|m| m.eq_ignore_ascii_case(&machine))).collect();
                if on.is_empty() {
                    continue;
                }
                if job.tools.iter().any(|t| t.number == to) {
                    return Err(refuse("to_number", format!("T{to} gibt es schon im Job `{}`, der auf `{machine}` läuft", job.name)));
                }
                let before = changed.len();
                for s in on {
                    let setup = &mut job.setups[s];
                    for (n, op) in setup.operations.iter_mut().enumerate() {
                        let place = format!("{} in „{}“ von Job „{}“", n + 1, setup.name, job.name);
                        renumber_op(op, from, to, place, &mut changed);
                    }
                }
                if changed.len() > before {
                    changed_jobs.push(job);
                }
            }
            let tools = &mut list.machines[i].tools;
            tools[k].number = to;
            tools.sort_by_key(|t| t.number);
            machines::check_tools(&machine, &list.machines[i].tools)?;
            machines::save(host, &list)?;
            for job in &changed_jobs {
                save(host, job)?;
            }
            let mut reply = machine_set_reply(&list.machines[i]);
            reply["renumbered"] = json!({"from": from, "to": to, "operations": changed});
            Ok(reply)
        }
        ToolTarget::Library => {
            let mut lib = library::load(host)?;
            let k = lib
                .tools
                .iter()
                .position(|t| t.number == from)
                .ok_or_else(|| refuse("number", format!("T{from} ist nicht in der Werkzeugbibliothek")))?;
            if lib.tools.iter().any(|t| t.number == to) {
                return Err(refuse("to_number", format!("T{to} gibt es schon in der Werkzeugbibliothek")));
            }
            lib.tools[k].number = to;
            lib.tools.sort_by_key(|t| t.number);
            library::save(host, &lib)?;
            Ok(json!({"library": library::TOOLS_FILE, "renumbered": {"from": from, "to": to, "operations": []}}))
        }
    }
}

/// A tool changed through the `tool` entry keeps what the entry's fields do not set, so a form
/// opened from the tree loses nothing it did not show: the description, shank, lengths, stick-out
/// and holder always; the plunge feed, stepdown, stepover, the cutting data by material and a
/// torch's heights only while kind and diameter stay, as they belong to that cutter. A
/// combination `Tool::validate` refuses falls back to the entry's fields alone.
fn keep_unshown(fresh: Tool, old: Option<&Tool>) -> Tool {
    let Some(old) = old else { return fresh };
    let mut kept = fresh.clone();
    kept.description.clone_from(&old.description);
    kept.shank_diameter = fresh.shank_diameter.or(old.shank_diameter);
    kept.overall_length = old.overall_length;
    kept.stick_out = old.stick_out;
    kept.holder.clone_from(&old.holder);
    if old.kind == fresh.kind && (old.diameter - fresh.diameter).abs() < 1e-9 {
        kept.plunge_feed = old.plunge_feed;
        kept.stepdown = old.stepdown;
        kept.stepover = old.stepover;
        kept.cutting.clone_from(&old.cutting);
        kept.pierce_height = old.pierce_height;
        kept.cut_height = old.cut_height;
        kept.pierce_delay = old.pierce_delay;
    }
    if kept.validate().is_ok() { kept } else { fresh }
}

/// The kinds the `tool` form offers (its `kind` field's choices in `plugin.json`); a tool of
/// another kind is not opened in it, as the form could not show its kind.
pub(crate) const TOOL_FORM_KINDS: &[&str] =
    &["flat_endmill", "ball_endmill", "bull_nose", "drill", "centre_drill", "reamer", "tap", "thread_mill", "chamfer", "v_bit", "t_slot"];

/// Why tool `t` does not open in the `tool` form. Only a plasma torch is left out (FCam 0.50.4):
/// its data belongs to the machine.
pub(crate) fn no_tool_form(t: &Tool) -> EntryError {
    if t.kind == ToolKind::Plasma {
        refuse("row", "ein Plasmabrenner wird im Dialog „Maschine“ eingestellt (Fugenbreite, Einstech- und Schneidhöhe)")
    } else {
        refuse("row", "diese Werkzeugart hat kein Formular; im Menü „Werkzeug“ ändern")
    }
}

/// The fields the `tool` form opens with to change tool `t` of `owner`; `null` for a kind the form
/// does not offer.
pub(crate) fn tool_form(t: &Tool, owner: Owner) -> Value {
    let kind = kind_name(t.kind);
    if !TOOL_FORM_KINDS.contains(&kind.as_str()) {
        return Value::Null;
    }
    let mut form = Map::new();
    match owner {
        Owner::Job(job) => {
            form.insert("job".into(), json!(job));
            form.insert("ziel".into(), json!("job"));
        }
        Owner::Machine(machine) => {
            form.insert("ziel".into(), json!("machine"));
            form.insert("machine".into(), json!(machine));
        }
        Owner::Library => {
            form.insert("ziel".into(), json!("library"));
        }
    }
    form.insert("number".into(), json!(t.number));
    form.insert("kind".into(), json!(kind));
    form.insert("diameter".into(), json!(t.diameter));
    form.insert("flute_length".into(), json!(t.flute_length));
    form.insert("flutes".into(), json!(t.flutes));
    let optional = [
        ("corner_radius", t.corner_radius),
        ("tip_angle", t.tip_angle),
        ("tip_diameter", t.tip_diameter),
        ("shank_diameter", t.shank_diameter.filter(|_| t.kind == ToolKind::TSlot)),
        ("pitch", t.pitch),
        ("feed", t.feed),
        ("spindle_rpm", t.spindle_rpm),
    ];
    for (key, value) in optional {
        if let Some(v) = value {
            form.insert(key.into(), json!(v));
        }
    }
    Value::Object(form)
}

/// The tool number an operation cuts with (1 when it names none).
pub(crate) fn op_tool(op: &OperationRecord) -> u64 {
    op.params.get("tool_number").and_then(Value::as_u64).unwrap_or(1)
}

/// What the tree says of an operation besides its name and tool: its depth (or that it is picked
/// on the model), its stepdown, the stock it leaves, and whether it is the finishing pass.
pub(crate) fn op_detail(op: &OperationRecord) -> String {
    OpSummary::of(&op.params).detail(&op.entry)
}

/// The fields of an operation [`op_detail`] tells of; the panel reads them alone from the saved
/// job ([`crate::panel`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct OpSummary {
    pub(crate) top_picked: bool,
    pub(crate) bottom_picked: bool,
    pub(crate) depth: Option<f64>,
    pub(crate) stepdown: Option<f64>,
    pub(crate) stock_to_leave: Option<f64>,
    pub(crate) floor_stock: Option<f64>,
    pub(crate) finish: bool,
    /// "Start bei" / "Ende bei" (FCam 0.54) as the panel reads them, for the height semantics.
    pub(crate) start: Option<String>,
    pub(crate) start_offset: Option<f64>,
    pub(crate) end: Option<String>,
    pub(crate) top: Option<f64>,
    pub(crate) end_z: Option<f64>,
    pub(crate) breakthrough: Option<f64>,
    pub(crate) kind: Option<String>,
}

impl OpSummary {
    pub(crate) fn of(params: &Map<String, Value>) -> Self {
        let number = |key: &str| params.get(key).and_then(Value::as_f64);
        let given = |key: &str| params.get(key).is_some_and(|v| !v.is_null());
        OpSummary {
            top_picked: given("top_z"),
            bottom_picked: given("bottom_z"),
            depth: number("depth"),
            stepdown: number("stepdown"),
            stock_to_leave: number("stock_to_leave"),
            floor_stock: number("floor_stock"),
            finish: params.get("finish").and_then(Value::as_bool) == Some(true),
            start: params.get("start").and_then(Value::as_str).map(str::to_owned).filter(|s| !s.is_empty()),
            start_offset: number("start_offset"),
            end: params.get("end").and_then(Value::as_str).map(str::to_owned).filter(|s| !s.is_empty()),
            top: number("top"),
            end_z: number("end_z"),
            breakthrough: number("breakthrough"),
            kind: params.get("kind").and_then(Value::as_str).map(str::to_owned),
        }
    }

    /// ` · Tiefe 5 · Zustellung 2,5 ...`, or nothing. With "Start bei"/"Ende bei" the height
    /// semantics follow (UX-03): ` · Start Rohteil-Oberkante → Ende 5 mm tiefer`.
    pub(crate) fn detail(&self, entry: &str) -> String {
        let mut parts = Vec::new();
        // With "Start bei"/"Ende bei" the heights say the depth themselves, once.
        let heights = match (&self.start, &self.end) {
            (Some(start), Some(end)) => crate::heights::Words {
                start: start.clone(),
                offset: self.start_offset.unwrap_or(0.0),
                top: self.top,
                end: end.clone(),
                depth: self.depth,
                end_z: self.end_z,
                breakthrough: self.breakthrough,
                stock_top: None,
                chamfer: entry == "sketch-edge" && self.kind.as_deref() != Some("engrave"),
            }
            .line(),
            _ => None,
        };
        if self.top_picked {
            parts.push("Oberkante am Modell".to_owned());
        }
        if self.bottom_picked {
            parts.push("Boden am Modell".to_owned());
        } else if heights.is_none()
            && let Some(d) = self.depth.filter(|d| *d > 0.0)
        {
            parts.push(format!("Tiefe {}", mm(d)));
        }
        if let Some(s) = self.stepdown {
            parts.push(format!("Zustellung {}", mm(s)));
        }
        let wall = self.stock_to_leave.filter(|v| *v > 0.0);
        let floor = self.floor_stock.filter(|v| *v > 0.0);
        match (wall, floor) {
            (Some(w), Some(f)) => parts.push(format!("Aufmaß Wand {} Boden {}", mm(w), mm(f))),
            (Some(w), None) => parts.push(format!("Aufmaß Wand {}", mm(w))),
            (None, Some(f)) => parts.push(format!("Aufmaß Boden {}", mm(f))),
            (None, None) => {}
        }
        if self.finish {
            parts.push("Schlichtgang".to_owned());
        }
        if let Some(heights) = heights {
            parts.push(heights);
        }
        parts.iter().map(|p| format!(" · {p}")).collect()
    }
}

/// `job` ("Job"): shows the job's tree, posts a setup, makes a setup the current one, or edits a
/// setup's list of operations.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JobInput {
    #[serde(default = "default_job")]
    job: String,
    #[serde(default)]
    kind: JobKind,
    /// The setup acted on; empty: the current one.
    setup: Option<String>,
    /// The operation, counted from 1 in its setup.
    number: Option<usize>,
    /// `move`: where it goes, counted from 1.
    to: Option<usize>,
    /// `rename`: the operation's new name; `copy` and `rename_job`: the job's.
    name: Option<String>,
    /// `tool`: the job's tool the operation cuts with from now on.
    tool: Option<u32>,
    /// `machine`: the job's machine, by its name in the machine list; empty: none.
    /// `setup_machine`: the setup's own; empty or `job`: the job's.
    machine: Option<String>,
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
    /// Makes `setup` the one new operations go into.
    Current,
    /// Opens operation `number`'s form filled with its fields and picks (the app only), so it is
    /// changed in place; its setup becomes the current one.
    Edit,
    /// Operation `number` cuts with the job's tool `tool` from now on, when that tool is of a
    /// kind the operation cuts with and the operation plans with it.
    Tool,
    /// Deletes the whole job from the design (one undo step, as every change).
    Delete,
    /// The job runs on machine `machine` of the machine list from now on (empty: on none); every
    /// setup without a machine of its own takes its control.
    Machine,
    /// Setup `setup` runs on machine `machine` of the list from now on (empty or `job`: on the
    /// job's), and takes its control.
    #[serde(rename = "setup_machine")]
    SetupMachine,
    /// Copies the whole job (setups, operations, tools, machine) as a new job named `name`.
    Copy,
    /// Gives the job the name `name`.
    #[serde(rename = "rename_job")]
    RenameJob,
}

pub(crate) fn job(host: &mut dyn Host, input: JobInput) -> Result<Value, EntryError> {
    match input.kind {
        JobKind::Delete => return delete(host, &input.job),
        JobKind::Copy | JobKind::RenameJob => return copy_job(host, &input.job, input.name.as_deref(), input.kind == JobKind::RenameJob),
        _ => {}
    }
    let mut job = load(host, &input.job)?;
    let s = job.setup_index(input.setup.as_deref())?;
    let count = job.setups[s].operations.len();
    let setup_name = job.setups[s].name.clone();
    let index = |n: Option<usize>, field: &str| -> Result<usize, EntryError> {
        match n {
            Some(n) if (1..=count).contains(&n) => Ok(n - 1),
            Some(n) => Err(refuse(field, format!("`{setup_name}` hat {count} Bearbeitungen, nicht {n}"))),
            None => Err(refuse(field, "welche Bearbeitung? Gib ihre Nummer an")),
        }
    };
    // Warnings of the plan a change made (a drill that only pre-drills its holes).
    let mut warnings: Option<Value> = None;
    match input.kind {
        JobKind::List => return Ok(summary(&job)),
        JobKind::Post => return post_job(host, &job, s),
        JobKind::Current => job.current = setup_name.clone(),
        JobKind::Edit => {
            let i = index(input.number, "number")?;
            let op = &job.setups[s].operations[i];
            host.open_form(&op.entry, form_params(&job.name, &setup_name, i + 1, op)).map_err(|e| {
                refuse(
                    "kind",
                    format!(
                        "„Bearbeiten“ öffnet das Formular nur in der App ({}); in einem Skript die Bearbeitung mit ihren Feldern, `job` und `replace: {}` aufrufen",
                        e.reason,
                        i + 1
                    ),
                )
            })?;
            // The form's Apply replaces it in the current setup.
            job.current = setup_name.clone();
        }
        JobKind::Remove => {
            let i = index(input.number, "number")?;
            job.setups[s].operations.remove(i);
        }
        JobKind::Move => {
            let from = index(input.number, "number")?;
            let to = index(input.to, "to")?;
            let ops = &mut job.setups[s].operations;
            let op = ops.remove(from);
            ops.insert(to, op);
        }
        JobKind::Skip | JobKind::Unskip => {
            let i = index(input.number, "number")?;
            if let Some(op) = job.setups[s].operations.get_mut(i) {
                op.skip = input.kind == JobKind::Skip;
            }
        }
        JobKind::Rename => {
            let i = index(input.number, "number")?;
            let name = input.name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty() && n.chars().count() <= MAX_NAME);
            let name = name.ok_or_else(|| refuse("name", format!("der neue Name hat 1 bis {MAX_NAME} Zeichen")))?;
            if let Some(op) = job.setups[s].operations.get_mut(i) {
                op.name = name;
            }
        }
        JobKind::Tool => {
            let i = index(input.number, "number")?;
            let (params, planned) = with_tool(host, &job, s, i, input.tool)?;
            let op = &mut job.setups[s].operations[i];
            op.params = params;
            // Holes named as FCam names them follow the drill: "… holes D8" or "… predrill D6 for
            // holes D8", so a pre-drill shows in the tree; a name the user gave stays.
            if op.entry == "model-holes" && op.name.contains(" holes D") {
                op.name = planned.program.name.clone();
            }
            if let Some(w) = planned.extra.get("warnings") {
                warnings = Some(w.clone());
            }
        }
        JobKind::Machine => set_machine(host, &mut job, input.machine.as_deref())?,
        JobKind::SetupMachine => set_setup_machine(host, &mut job, s, input.machine.as_deref())?,
        JobKind::Delete | JobKind::Copy | JobKind::RenameJob => unreachable!("handled before the job is read"),
    }
    save(host, &job)?;
    let mut out = summary(&job);
    if let Some(w) = warnings {
        out["warnings"] = w;
    }
    Ok(out)
}

/// The machine of the machine list named `name` (any case); refused naming the machines there.
pub(crate) fn machine_named(host: &mut dyn Host, name: &str) -> Result<crate::machines::MachineEntry, EntryError> {
    let list = machines::load(host)?;
    machines::find(&list, name).cloned().ok_or_else(|| refuse("machine", machines::missing(&list, name)))
}

/// Lets `job` run on machine `name` (empty or `keine`: on none); every setup without a machine of
/// its own takes its control.
fn set_machine(host: &mut dyn Host, job: &mut JobFile, name: Option<&str>) -> Result<(), EntryError> {
    match name.map(str::trim).filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case("keine")) {
        None => job.machine = None,
        Some(name) => {
            let entry = machine_named(host, name)?;
            if let Some(post) = &entry.machine.post {
                for setup in job.setups.iter_mut().filter(|s| s.machine.is_none()) {
                    setup.post.clone_from(post);
                }
            }
            job.machine = Some(entry.machine.name.clone());
            remember(job, entry);
        }
    }
    Ok(())
}

/// Lets setup `s` run on machine `name` of the list (empty, `job` or `keine`: on the job's); it
/// takes the control of the machine it runs on then.
fn set_setup_machine(host: &mut dyn Host, job: &mut JobFile, s: usize, name: Option<&str>) -> Result<(), EntryError> {
    let own = match name.map(str::trim).filter(|n| !n.is_empty() && !machines::follows_job(n)) {
        Some(n) => Some(machine_named(host, n)?),
        None => None,
    };
    let runs_on = match (&own, &job.machine) {
        (Some(entry), _) => Some(entry.clone()),
        (None, Some(m)) => Some(machine_named(host, m)?),
        (None, None) => None,
    };
    let setup = job.setups.get_mut(s).ok_or_else(|| refuse("setup", "keine solche Aufspannung"))?;
    setup.machine = own.map(|e| e.machine.name);
    if let Some(post) = runs_on.as_ref().and_then(|e| e.machine.post.clone()) {
        setup.post = post;
    }
    if let Some(entry) = runs_on {
        remember(job, entry);
    }
    Ok(())
}

/// Operation `i` of setup `s`'s fields with tool `tool` of the job: refused when the job lacks
/// that tool, when it is not of a kind the operation cuts with, or when the operation does not
/// plan with it (a drill of another size than the holes, say).
fn with_tool(host: &mut dyn Host, job: &JobFile, s: usize, i: usize, tool: Option<u32>) -> Result<(Map<String, Value>, crate::Planned), EntryError> {
    let number = tool.ok_or_else(|| refuse("tool", "welches Werkzeug? Gib seine Nummer an"))?;
    let setup = &job.setups[s];
    let op = &setup.operations[i];
    let found = job.tool_in(setup, number).ok_or_else(|| {
        let have: Vec<String> = job.tools_of(setup).iter().map(|t| format!("T{}", t.number)).collect();
        let there = if have.is_empty() { "keine Werkzeuge".to_owned() } else { have.join(", ") };
        match job.runs_on(setup) {
            Some(m) => refuse("tool", format!("weder der Job `{}` noch die Maschine `{m}` hat T{number}; „{}“ hat {there}", job.name, setup.name)),
            None => refuse("tool", format!("der Job `{}` hat kein T{number}; er hat {there}", job.name)),
        }
    })?;
    let kinds = tool_kinds(&op.entry, &op.params);
    if !kinds.contains(&found.kind) {
        let wanted: Vec<String> = kinds.iter().map(|k| kind_name(*k)).collect();
        return Err(refuse("tool", format!("T{number} ist ein {}; „{}“ braucht {}", kind_name(found.kind), op.name, wanted.join(" oder "))));
    }
    let mut params = op.params.clone();
    params.insert("tool_number".into(), json!(number));
    let zero = setup_zero(host, job, s)?;
    let planned = crate::toolpick::planned(host, job, s, zero, &op.entry, &params)
        .map_err(|e| refuse("tool", format!("„{}“ plant mit T{number} nicht: {}", op.name, e.reason)))?;
    Ok((params, planned))
}

/// `job` with `kind: copy` (or `rename_job`, then the old one goes): job `from` as a new job named
/// `to`, with all its setups, operations, tools and machines; one undo step. A name another job of
/// the design has (in any case) is refused.
fn copy_job(host: &mut dyn Host, from: &str, to: Option<&str>, rename: bool) -> Result<Value, EntryError> {
    let to = to.map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| refuse("name", "der neue Name des Jobs fehlt"))?;
    job_file(to).map_err(|e| EntryError { field: "name".into(), ..e })?;
    let mut job = load(host, from)?;
    let old = job.name.clone();
    let document = read_document(host)?;
    let taken = document
        .get(JOBS)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(k, _)| k)
        .find(|k| k.eq_ignore_ascii_case(to) && !(rename && k.as_str() == old));
    if let Some(taken) = taken {
        return Err(refuse("name", format!("diese Konstruktion hat schon einen Job `{taken}`")));
    }
    if to == old {
        return Err(refuse("name", format!("der Job heißt schon `{old}`")));
    }
    job.name = to.to_owned();
    if rename {
        crate::preview::clear_context(host, &old, None)?;
        host.run(STORAGE_PATCH, json!({"patch": {JOBS: {old.as_str(): null}}}))?;
    }
    save(host, &job)?;
    let mut reply = summary(&job);
    reply[if rename { "renamed_from" } else { "copied_from" }] = json!(old);
    Ok(reply)
}

/// `job` with `kind: delete`: the job `name` leaves the design, with all its setups, operations
/// and tools. The design's other jobs, the tool library and the machines stay. A job FCam up to
/// 0.13 kept as a file in the `cam` folder is not in the design; that file is deleted by hand.
fn delete(host: &mut dyn Host, name: &str) -> Result<Value, EntryError> {
    let path = job_file(name)?;
    let name = name.trim();
    let document = read_document(host)?;
    let jobs = document.get(JOBS).and_then(Value::as_object);
    if !jobs.is_some_and(|jobs| jobs.contains_key(name)) {
        return Err(refuse(
            "job",
            format!("diese Konstruktion hat keinen Job `{name}`; ein Job aus FCam bis 0.13 liegt als `cam/{path}` im Ordner und wird dort gelöscht"),
        ));
    }
    crate::preview::clear_context(host, name, None)?;
    host.run(STORAGE_PATCH, json!({"patch": {JOBS: {name: null}}}))?;
    let rest: Vec<&String> = jobs.into_iter().flat_map(|jobs| jobs.keys()).filter(|k| k.as_str() != name).collect();
    Ok(json!({"deleted": name, "jobs": rest}))
}

/// What operation `number`'s form opens with: its fields, its picks in place of the fields filled
/// from them (so the app checks the picks against the model as it is now, and a new pick is not
/// outvoted by an old field), its job and owning setup, and `replace`, so Apply changes it in place.
pub(crate) fn form_params(job: &str, setup: &str, number: usize, op: &OperationRecord) -> Value {
    let mut params = op.params.clone();
    // An operation kept before "Start bei" and "Ende bei" (FCam 0.54) gets the choices it was
    // planned with, read before its picks' filled fields go.
    crate::heights::legacy_choices(&op.entry, &mut params);
    if let Some(picked) = &op.picked {
        for key in &picked.filled {
            params.remove(key);
        }
        for (key, value) in &picked.fields {
            params.insert(key.clone(), value.clone());
        }
    }
    crate::toolchoice::with_choice(&op.entry, &mut params);
    params.insert("job".into(), json!(job));
    params.insert("setup".into(), json!(setup));
    params.insert("add".into(), json!(true));
    params.insert(crate::REPLACE.into(), json!(number));
    Value::Object(params)
}

/// One of the job's tools in one line: number, kind, diameter, flute length, feed and speed.
pub(crate) fn tool_line(t: &Tool) -> String {
    let feed = t.feed.map(|f| format!(" · F{}", mm(f))).unwrap_or_default();
    let speed = t.spindle_rpm.map(|n| format!(" · S{}", mm(n))).unwrap_or_default();
    let corner = t.corner_radius.map(|r| format!(" R{}", mm(r))).unwrap_or_default();
    format!("T{} {} Ø{}{corner} · Schneide {}{feed}{speed}", t.number, kind_name(t.kind), mm(t.diameter), mm(t.flute_length))
}

/// The `tool` dialog's values with a material: the starting feed and speed [`tool_of`] fills an
/// empty feed and speed with, and the material; `None` when the values give none (no material,
/// no diameter, or a tool without cutting data).
pub(crate) fn suggested_speeds(values: &Map<String, Value>) -> Option<(f64, f64, String)> {
    let mut values = values.clone();
    values.remove("feed");
    values.remove("spindle_rpm");
    let input: ToolEntryInput = serde_json::from_value(Value::Object(values)).ok()?;
    let material = input.material.clone().filter(|m| !m.is_empty())?;
    let tool = tool_of(&input).ok()?;
    Some((tool.feed?, tool.spindle_rpm?, material))
}

/// Job `name` from FCam's main document, checked; `None` when the document has none of that name.
pub(crate) fn from_document(document: &Value, name: &str) -> Option<Result<JobFile, EntryError>> {
    let saved = document.get(JOBS)?.get(name)?;
    Some(from_saved(saved, name))
}

/// A job as the design keeps it. One of this version is read straight from the value (the
/// panel's design-changed listener has 1,000,000 fuel for everything); an older one goes the
/// long way through [`parse`], which upgrades it.
pub(crate) fn from_saved(saved: &Value, name: &str) -> Result<JobFile, EntryError> {
    let current =
        saved.get("format").and_then(Value::as_str) == Some(FORMAT) && saved.get("version").and_then(Value::as_u64) == Some(u64::from(VERSION));
    if current && let Ok(job) = JobFile::deserialize(saved) {
        check(&job)?;
        return Ok(job);
    }
    serde_json::to_vec(saved).map_err(|e| refuse("job", e.to_string())).and_then(|bytes| parse(&bytes, name))
}

/// The program name of setup `s`: the job's name, with the setup's when the job has several.
fn program_name(job: &JobFile, s: usize) -> String {
    let name = match job.setups.get(s) {
        Some(setup) if job.setups.len() > 1 => format!("{} {}", job.name, setup.name),
        _ => job.name.clone(),
    };
    // The program says how the part lies, so the operator clamps it that way.
    match job.setups.get(s).map(|setup| setup.orientation.short()) {
        Some(Some(from)) => format!("{name} Werkzeug von {from}"),
        _ => name,
    }
}

/// The file a posted setup is written to when no `file` is given: the job's name, with the setup's
/// when the job has several, and the ending of the setup's control (`.ngc`, `.h`, `.mpf`, ...).
/// Characters a file name can't hold become `_`.
pub(crate) fn program_file(job: &JobFile, s: usize) -> String {
    let setup = job.setups.get(s);
    let stem = match setup {
        Some(setup) if job.setups.len() > 1 => format!("{} {}", job.name, setup.name),
        _ => job.name.clone(),
    };
    let stem: String =
        stem.trim().chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '+') { c } else { '_' }).take(88).collect();
    let stem = stem.trim();
    let stem = if stem.is_empty() || crate::DEVICE_NAMES.contains(&stem.to_ascii_lowercase().as_str()) {
        format!("{stem}_programm")
    } else {
        stem.to_owned()
    };
    let ending = setup.and_then(|setup| Post::builtin(&setup.post)).map_or_else(|| "ngc".to_owned(), |post| post.extension);
    format!("{stem}.{ending}")
}

/// One operation of a setup as [`plan_setup`] planned it: the one seam the posted program
/// ([`post_job`]) and the window's view ([`crate::preview::paths_data`]) both read their moves
/// from, so the two cannot drift apart.
pub(crate) struct PlannedOp {
    pub(crate) number: usize,
    pub(crate) name: String,
    pub(crate) entry: String,
    pub(crate) skip: bool,
    /// The operation's tool number and sheet detail, kept from its record.
    pub(crate) tool: u64,
    pub(crate) detail: String,
    /// `None` when the operation is skipped; `Some(Err)` when it did not plan.
    pub(crate) result: Option<Result<Planned, EntryError>>,
}

/// A whole setup as planned: the resolved zero and stock, and every operation's plan in order.
pub(crate) struct PlannedSetup {
    pub(crate) zero: [f64; 3],
    /// The stock resolved against the model as it is now, when the setup needs one or an
    /// operation was planned (the floor check, FCam 0.59.0).
    pub(crate) stock: Option<StockShape>,
    pub(crate) operations: Vec<PlannedOp>,
}

/// Plans every operation of setup `s` against the model as it is now, in order: the shared
/// setup/operation planning path. Skipped operations stay in the list as skipped; an operation
/// that does not plan says why in its own place without stopping the others.
pub(crate) fn plan_setup(host: &mut dyn Host, job: &JobFile, s: usize) -> Result<PlannedSetup, EntryError> {
    let setup = job.setups.get(s).ok_or_else(|| refuse("setup", "keine solche Aufspannung"))?;
    // The stock is checked against the model as it is now, and gives a stock zero its corner.
    let stock = if needs_stock(setup.stock.kind, setup.zero.uses_stock()) { Some(setup_stock(host, job, s)?) } else { None };
    let zero = zero::current_with(host, &setup.zero, stock.as_ref())?;
    let count = setup.operations.len();
    let mut operations = Vec::with_capacity(count);
    // The stock the floor check holds every operation to, resolved once and only when needed
    // (the model's box is not resolved above).
    let mut floor_stock: Option<Option<StockShape>> = None;
    for (i, op) in setup.operations.iter().enumerate() {
        let number = i + 1;
        // A long job shows how far it is in the app's operations panel, and stops when cancelled
        // there: nothing is written then.
        if host.cancelled() {
            return Err(refuse("job", format!("abgebrochen vor Bearbeitung {number} von {count}; nichts geschrieben")));
        }
        host.progress(i as f32 / count as f32, &format!("Bearbeitung {number} von {count}: {}", op.name));
        let head = PlannedOp {
            number,
            name: op.name.clone(),
            entry: op.entry.clone(),
            skip: op.skip,
            tool: op_tool(op),
            detail: op_detail(op),
            result: None,
        };
        if op.skip {
            operations.push(head);
            continue;
        }
        let mut params = op.params.clone();
        let floor = match stock {
            Some(shape) => Some(shape),
            None => *floor_stock.get_or_insert_with(|| setup_stock(host, job, s).ok()),
        };
        let result = fill(host, job, setup, zero, &op.entry, &crate::entry_keys(&op.entry), &mut params)
            .and_then(|()| crate::plan_entry(&mut Turned { host: &mut *host, turn: setup.frame() }, &op.entry, params))
            .and_then(|planned| match &floor {
                Some(shape) => above_stock_floor(&planned, &op.params, shape, zero, setup.frame()).map(|()| planned),
                None => Ok(planned),
            });
        operations.push(PlannedOp { result: Some(result), ..head });
    }
    // The stock resolved for the floor check is the one the sheet and the view would resolve.
    let stock = stock.or(floor_stock.flatten());
    Ok(PlannedSetup { zero, stock, operations })
}

/// How far below the stock's bottom a cut may reach without a breakthrough of its own (mm): a
/// cut through the part into the board under it (FCam 0.59.0).
pub(crate) const BELOW_STOCK: f64 = 1.0;

/// Refuses a planned operation that cuts deeper below the stock's bottom than it may: into the
/// table, the vice or the fixture (FCam 0.59.0). It may reach [`BELOW_STOCK`], or its own
/// `breakthrough` when larger, and a drill also its point below that. `params` are the
/// operation's fields as recorded; `zero` the setup's zero (model coordinates), `turn` its frame.
/// The refusal names the field that sets the depth.
pub(crate) fn above_stock_floor(
    planned: &crate::Planned,
    params: &Map<String, Value>,
    stock: &StockShape,
    zero: [f64; 3],
    turn: Frame,
) -> Result<(), EntryError> {
    let floor = crate::sheet::stock_in_work(stock, zero, turn).0[2];
    if !floor.is_finite() {
        return Ok(());
    }
    let through = params.get("breakthrough").and_then(Value::as_f64).filter(|b| b.is_finite() && *b > 0.0).unwrap_or(0.0);
    let base = BELOW_STOCK.max(through);
    for o in &planned.program.operations {
        let allowed = base + o.tool.point_length();
        let lowest = o.path.points(SHEET_TOLERANCE).into_iter().filter(|(_, cutting)| *cutting).map(|(p, _)| p.z).fold(f64::INFINITY, f64::min);
        if lowest.is_finite() && lowest < floor - allowed - 1e-6 {
            let field = if params.contains_key("end") { "end" } else { "depth" };
            return Err(refuse(
                field,
                format!(
                    "fräst bis Z {}, {} mm unter der Rohteil-Unterkante Z {}; erlaubt sind {} mm (Durchbruch). Boden bzw. Tiefe prüfen: darunter liegen Tisch oder Spannmittel",
                    mm(lowest),
                    mm(floor - lowest),
                    mm(floor),
                    mm(allowed)
                ),
            ));
        }
    }
    Ok(())
}

/// Warnings for cuts deeper into the stock than the tool's flutes are long (FCam 0.59.0): the
/// shank would rub in the material. The depth counts from the stock's top (or the operation's
/// highest cutting point, when lower) down to its lowest cutting point. A warning, not a refusal:
/// a wall cut in a pocket that is open on its side is fine.
pub(crate) fn flute_warnings(operations: &[fcam_core::Operation], stock: &StockShape, zero: [f64; 3], turn: Frame) -> Vec<String> {
    let top = crate::sheet::stock_in_work(stock, zero, turn).1[2];
    if !top.is_finite() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for o in operations {
        let (low, high) = o
            .path
            .points(SHEET_TOLERANCE)
            .into_iter()
            .filter(|(_, cutting)| *cutting)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), (p, _)| (l.min(p.z), h.max(p.z)));
        let depth = high.min(top) - low;
        let flutes = o.tool.flute_length;
        if depth.is_finite() && flutes > 0.0 && depth > flutes + 0.01 {
            let line = format!(
                "{}: T{} schneidet {} mm tief, seine Schneide ist nur {} mm lang; der Schaft reibt im Material: ein Werkzeug mit längerer Schneide wählen oder weniger tief fräsen",
                o.name,
                o.tool.number,
                mm(depth),
                mm(flutes)
            );
            if !out.contains(&line) {
                out.push(line);
            }
        }
    }
    out
}

/// The approach of the setup's program: its own, else its machine's, else the program's highest
/// move (FCam 0.60.0).
pub(crate) fn approach_of(setup: &Setup, machine: Option<&crate::machines::MachineEntry>) -> fcam_core::Approach {
    setup.approach.or_else(|| machine.map(|m| m.machine.approach)).unwrap_or_default()
}

/// The approach the `setup` or `machine` form gives (`approach`, `approach_z`); `keep` when the
/// form leaves it out. `machine` (follow the machine) is none.
pub(crate) fn approach_choice(
    choice: Option<&str>,
    z: Option<f64>,
    keep: Option<fcam_core::Approach>,
    follow: bool,
) -> Result<Option<fcam_core::Approach>, EntryError> {
    use fcam_core::Approach;
    Ok(match choice.map(str::trim).filter(|c| !c.is_empty()) {
        None => keep,
        Some("machine") if follow => None,
        Some("program") => Some(Approach::Program),
        Some("machine_zero") => Some(Approach::MachineZero),
        Some("height") => {
            let z = z.filter(|z| z.is_finite()).ok_or_else(|| refuse("approach_z", "„Sicherheitshöhe Z“ eingeben (Z im Werkstück-Nullpunkt)"))?;
            Some(Approach::Height { z })
        }
        Some(other) => {
            let also = if follow { "machine, " } else { "" };
            return Err(refuse("approach", format!("`{other}` gibt es nicht; {also}program, height oder machine_zero")));
        }
    })
}

fn approach_input(input: &SetupInput, keep: Option<fcam_core::Approach>) -> Result<Option<fcam_core::Approach>, EntryError> {
    approach_choice(input.approach.as_deref(), input.approach_z, keep, true)
}

/// The form fields of an approach: its choice and, for a fixed height, the height.
pub(crate) fn approach_form(approach: Option<fcam_core::Approach>) -> (&'static str, Option<f64>) {
    use fcam_core::Approach;
    match approach {
        None => ("machine", None),
        Some(Approach::Program) => ("program", None),
        Some(Approach::Height { z }) => ("height", Some(z)),
        Some(Approach::MachineZero) => ("machine_zero", None),
    }
}

/// The approach in words, for the setup sheet; `safe` is the program's highest move (work Z).
fn approach_label(approach: fcam_core::Approach, safe: f64) -> String {
    use fcam_core::Approach;
    match approach {
        Approach::Program => format!("über Z {} (höchster Punkt des Programms), dann quer, dann hinunter", mm(safe)),
        Approach::Height { z } => format!("über Z {} (Sicherheitshöhe), dann quer, dann hinunter", mm(z)),
        Approach::MachineZero => "G53 G0 Z0 (Maschine ganz oben), dann quer, dann hinunter".to_owned(),
    }
}

/// Refuses an approach the program cannot keep, by its field, before the post would: a fixed
/// height below the program's highest move, `G53` for Heidenhain.
pub(crate) fn check_approach(approach: fcam_core::Approach, safe: f64, post: &str, setup: &str) -> Result<(), EntryError> {
    use fcam_core::Approach;
    match approach {
        Approach::Height { z } if z < safe - 1e-9 => Err(refuse(
            "approach_z",
            format!(
                "die Sicherheitshöhe Z {} von `{setup}` liegt unter der höchsten Bewegung des Programms Z {}: höher wählen oder „höchster Punkt des Programms“",
                mm(z),
                mm(safe)
            ),
        )),
        Approach::MachineZero if Post::builtin(post).is_some_and(|p| p.language == fcam_core::Language::Klartext) => Err(refuse(
            "approach",
            format!("`{setup}` schreibt Heidenhain-Klartext, das kein G53 kennt: „höchster Punkt des Programms“ oder „Sicherheitshöhe Z“ wählen"),
        )),
        _ => Ok(()),
    }
}

/// Posts every operation of setup `s` that isn't skipped as one program: each planned again
/// against the current model, in order, with a tool change wherever the tool changes.
pub(crate) fn post_job(host: &mut dyn Host, job: &JobFile, s: usize) -> Result<Value, EntryError> {
    let setup = job.setups.get(s).ok_or_else(|| refuse("setup", "keine solche Aufspannung"))?;
    let crate::job::PlannedSetup { zero, stock: shape, operations: planned_ops } = plan_setup(host, job, s)?;
    let mut operations = Vec::new();
    let mut listed = Vec::new();
    let mut canned: Option<(bool, usize)> = None;
    // What the setup sheet lists beside the program: every operation, the skipped ones too.
    let mut sheet_operations = Vec::new();
    let mut travel: Option<([f64; 3], [f64; 3])> = None;
    let mut cutting: std::collections::BTreeMap<u32, (Vec<f64>, Vec<f64>)> = std::collections::BTreeMap::new();
    for op in planned_ops {
        let number = op.number;
        let at = |e: EntryError| EntryError { reason: format!("Bearbeitung {number} ({}): {}", op.name, e.reason), ..e };
        if op.skip {
            let tool = u32::try_from(op.tool).unwrap_or(u32::MAX);
            sheet_operations.push(SheetOperation {
                number,
                name: op.name.clone(),
                detail: op.detail.clone(),
                tools: vec![tool],
                skip: true,
                seconds: None,
                lowest: None,
            });
            continue;
        }
        let planned = op.result.unwrap().map_err(at)?;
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
        let alone =
            Program { name: op.name.clone(), operations: planned.program.operations.clone(), work_offset: setup.work_offset, ..Default::default() };
        let seconds = estimate(&alone, &TimeModel::default()).map_err(|e| at(e.into()))?.total;
        let tools: Vec<u32> = planned.program.operations.iter().map(|o| o.tool.number).collect();
        let mut lowest: Option<f64> = None;
        for o in &planned.program.operations {
            let (spindles, feeds) = cutting.entry(o.tool.number).or_default();
            sheet::add_once(spindles, o.spindle_rpm);
            let feed = o.path.moves.iter().filter_map(|m| match m {
                fcam_core::Move::Feed { feed, .. } | fcam_core::Move::Arc { feed, .. } => Some(*feed),
                _ => None,
            });
            if let Some(highest) = feed.fold(None, |top: Option<f64>, f| Some(top.map_or(f, |t| t.max(f)))) {
                sheet::add_once(feeds, highest);
            }
            for (p, cutting) in o.path.points(SHEET_TOLERANCE) {
                let at = [p.x, p.y, p.z];
                let (lo, hi) = travel.get_or_insert((at, at));
                for a in 0..3 {
                    lo[a] = lo[a].min(at[a]);
                    hi[a] = hi[a].max(at[a]);
                }
                if cutting {
                    lowest = Some(lowest.map_or(p.z, |z: f64| z.min(p.z)));
                }
            }
        }
        sheet_operations.push(SheetOperation {
            number,
            name: op.name.clone(),
            detail: op.detail.clone(),
            tools: tools.clone(),
            skip: false,
            seconds: Some(seconds),
            lowest,
        });
        listed.push(json!({"number": number, "name": op.name, "entry": op.entry, "tools": tools, "seconds": seconds}));
        operations.extend(planned.program.operations);
    }
    if operations.is_empty() {
        return Err(refuse("job", format!("`{}` im Job `{}` hat keine Bearbeitung, die nicht übersprungen ist", setup.name, job.name)));
    }
    let flutes = shape.as_ref().map(|sh| flute_warnings(&operations, sh, zero, setup.frame())).unwrap_or_default();
    let mut program = Program { name: program_name(job, s), operations, work_offset: setup.work_offset, ..Default::default() };
    // On the setup's machine: within its travel, spindle and feed, in its ending and folder.
    let machine = match job.runs_on(setup) {
        Some(name) => {
            let whose = if setup.machine.is_some() { format!("`{}`", setup.name) } else { format!("der Job `{}`", job.name) };
            let entry = machine_named(host, name).map_err(|e| EntryError { reason: format!("{whose} läuft auf `{name}`: {}", e.reason), ..e })?;
            crate::machines::check_program(&entry, &program)?;
            // Its own moves out of the work: before each tool change and the park position at the
            // end, written in its control's language (FCam 0.49.0).
            if !(entry.machine.tool_change_macro.is_empty() && entry.machine.park_macro.is_empty()) {
                let language = |p: Option<&str>| p.and_then(Post::builtin).map(|p| p.language);
                if language(entry.machine.post.as_deref()) != language(Some(&setup.post)) {
                    return Err(refuse(
                        "post",
                        format!(
                            "{whose} schreibt für {}, die Makros der Maschine `{}` sind für {}; stelle die Steuerung der Aufspannung auf die der Maschine",
                            setup.post,
                            entry.machine.name,
                            entry.machine.post.as_deref().unwrap_or_default()
                        ),
                    ));
                }
                program.tool_change_macro = entry.machine.tool_change_macro.clone();
                program.park_macro = entry.machine.park_macro.clone();
            }
            Some(entry)
        }
        None => None,
    };
    // Where each operation is approached: the setup's choice, else its machine's (FCam 0.60.0).
    let approach = approach_of(setup, machine.as_ref());
    let safe = fcam_core::safe_height(&program);
    check_approach(approach, safe, &setup.post, &setup.name)?;
    program.approach = approach;
    let mut result = as_lines(post_program(program, &setup.post, canned.map(|(c, _)| c))?);
    if !flutes.is_empty() {
        result["warnings"] = json!(flutes);
    }
    let mut file = program_file(job, s);
    if let Some(ending) = machine.as_ref().and_then(|m| m.program_ending.as_deref()) {
        let stem = file.rsplit_once('.').map_or(file.as_str(), |(stem, _)| stem).to_owned();
        file = format!("{stem}.{ending}");
    }
    if let Some(entry) = &machine {
        result["machine"] = json!(entry.machine.name);
        if let Ok(folder) = crate::machines::program_folder(entry) {
            result["machine_folder"] = json!(folder);
        }
        // Taken out again before the reply: where the program and its sheet are also written.
        match crate::machines::copy_to(entry) {
            Some(crate::machines::CopyTo::Cam(folder)) => result[COPY_TO] = json!({"cam": folder}),
            Some(crate::machines::CopyTo::Path(folder)) => result[COPY_TO] = json!({"path": folder}),
            None => {}
        }
    }
    // The sheet: the tools in the order the program first uses them, the stock as it resolves now
    // (a job without a model has none to show).
    let mut used: Vec<&Tool> = Vec::new();
    for o in sheet_operations.iter().filter(|o| !o.skip) {
        for n in &o.tools {
            if !used.iter().any(|t| t.number == *n)
                && let Some(t) = job.tool_in(setup, *n)
            {
                used.push(t);
            }
        }
    }
    let stock = match shape {
        Some(shape) => Some(shape),
        None => setup_stock(host, job, s).ok(),
    };
    let readback = result.get("readback").cloned();
    let page = sheet::html(&Sheet {
        job: &job.name,
        setup: &setup.name,
        program_file: &file,
        control: post_label(&setup.post),
        work_offset: setup.work_offset.map_or_else(|| "Nullpunktspeicher der Steuerung".to_owned(), |n| format!("G{}", 53 + u32::from(n))),
        approach: approach_label(approach, safe),
        orientation: setup.frame(),
        zero,
        zero_note: zero_note(&setup.zero),
        stock_label: stock_label(&setup.stock),
        stock,
        coolant: setup.coolant,
        tools: used,
        cutting,
        operations: sheet_operations,
        travel,
        seconds: result.get("seconds").and_then(Value::as_f64),
        readback: readback.as_ref(),
    });
    result["program_file"] = json!(file);
    result["job"] = json!(job.name);
    result["setup"] = json!(setup.name);
    result["operations"] = Value::Array(listed);
    // Taken out again before the reply: the page is written beside the program, not shown.
    result[SHEET_HTML] = json!(page);
    Ok(result)
}

/// The key a posted job's setup sheet travels under from [`post_job`] to the file it is written to.
pub(crate) const SHEET_HTML: &str = "sheet_html";
/// The key the machine's own program folder travels under from [`post_job`] to the writes:
/// `{"cam": folder}` or `{"path": folder}` (see [`crate::machines::CopyTo`]).
pub(crate) const COPY_TO: &str = "copy_to";
/// Chord error for arcs when the sheet looks for the lowest point and the travel (mm).
const SHEET_TOLERANCE: f64 = 0.05;

/// A post's name as the controller spells it.
pub(crate) fn post_label(post: &str) -> &str {
    match post {
        "centroid" => "Centroid",
        "fanuc" => "Fanuc",
        "grbl" => "GRBL",
        "heidenhain" => "Heidenhain",
        "linuxcnc" => "LinuxCNC",
        "mach3" => "Mach3",
        "plasma" => "Plasma",
        "rs274" => "RS-274",
        "sinumerik" => "Sinumerik",
        other => other,
    }
}

/// A length for the tree: at most three decimals, no trailing zeros, a decimal comma.
///
/// Written with whole numbers: Rust's `{:.3}` takes about 10,000 fuel a number in WebAssembly,
/// and the panel's design-changed listener has 1,000,000 for all its rows. Rounds as `{:.3}` does
/// (to the nearest thousandth); `mm_matches_the_formatter` checks it.
pub(crate) fn mm(v: f64) -> String {
    let scaled = v * 1000.0;
    // A product that lands on a half may come from a number just above or below it: the
    // formatter, which rounds the number itself, decides those (rare) ones.
    if !scaled.is_finite() || scaled.abs() >= 1.0e15 || (scaled - scaled.trunc()).abs() == 0.5 {
        return mm_formatted(v);
    }
    let milli = scaled.round();
    // Exact below 2^53; the bound above keeps it there.
    #[allow(clippy::cast_possible_truncation)]
    let milli = milli as i64;
    let (whole, frac) = (milli.unsigned_abs() / 1000, milli.unsigned_abs() % 1000);
    let mut text = String::with_capacity(12);
    if milli < 0 {
        text.push('-');
    }
    text.push_str(&whole.to_string());
    if frac > 0 {
        text.push(',');
        let digits = format!("{frac:03}");
        text.push_str(digits.trim_end_matches('0'));
    }
    text
}

/// [`mm`] through Rust's formatter, for numbers too large for whole thousandths.
pub(crate) fn mm_formatted(v: f64) -> String {
    let text = format!("{:.3}", v);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let text = if text == "-0" { "0" } else { text };
    text.replace('.', ",")
}

/// A setup's stock in one line, for the tree.
fn stock_label(stock: &StockSetup) -> String {
    let shape = match stock.kind {
        StockKind::ModelBox if stock.sides.is_some() => {
            let each: Vec<String> = crate::stock::SIDE_LABELS.iter().zip(stock.margins()).map(|(side, m)| format!("{side} {}", mm(m))).collect();
            format!("Kasten um das Modell + Zugabe je Seite ({} mm)", each.join(", "))
        }
        StockKind::ModelBox if stock.margin > 0.0 => format!("Kasten um das Modell + {} mm", mm(stock.margin)),
        StockKind::ModelBox => "Kasten um das Modell".to_owned(),
        StockKind::Box => {
            let [a, b, c] = stock.min;
            let [d, e, f] = stock.max;
            format!("Kasten X{}…{} Y{}…{} Z{}…{}", mm(a), mm(d), mm(b), mm(e), mm(c), mm(f))
        }
        StockKind::Round => format!("Rundstab Ø{} · Z{}…{}", mm(stock.diameter), mm(stock.base), mm(stock.base + stock.height)),
        StockKind::Tube => {
            format!("Rohr Ø{}/{} · Z{}…{}", mm(stock.diameter), mm(stock.inner_diameter), mm(stock.base), mm(stock.base + stock.height))
        }
        StockKind::Solid => format!("Körper „{}“", stock.body),
        StockKind::FromPreceding => "wie in der Aufspannung davor".to_owned(),
    };
    if stock.material.is_empty() { shape } else { format!("{shape} · {}", stock.material) }
}

/// What the tree adds to a box zero's point: which box, which corner, and whether it follows.
fn zero_note(zero: &ZeroSetup) -> String {
    let which = match zero.mode {
        ZeroMode::ModelBox => "Modellkasten",
        ZeroMode::StockBox => "Rohteilkasten",
        ZeroMode::PerAxis => "je Achse",
        ZeroMode::ModelOrigin | ZeroMode::Point | ZeroMode::Axes => return String::new(),
    };
    let side = |s: BoxSide| match s {
        BoxSide::Min => "min",
        BoxSide::Center => "Mitte",
        BoxSide::Max => "max",
    };
    let c = zero.corner;
    if zero.mode == ZeroMode::PerAxis {
        let axis = |i: usize, s: BoxSide| match zero.from[i] {
            AxisFrom::Stock => format!("Rohteil {}", side(s)),
            AxisFrom::Model => format!("Modell {}", side(s)),
            AxisFrom::Value => "gewählt".to_owned(),
        };
        let follows = if zero.follows && zero.uses_box() { ", folgt" } else { "" };
        return format!(" ({which}: X {}, Y {}, Z {}{follows})", axis(0, c.x), axis(1, c.y), axis(2, c.z));
    }
    let follows = match (zero.follows, zero.mode) {
        (false, _) => "",
        (true, ZeroMode::StockBox) => ", folgt dem Rohteil",
        (true, _) => ", folgt dem Modell",
    };
    format!(" ({which} X {} Y {} Z {}{follows})", side(c.x), side(c.y), side(c.z))
}

/// The job as a tree, one line each, as SolidCraftCAM's job list shows it: every setup with its
/// controller, work offset and zero, the tools its operations use and its operations in order,
/// then the job's tools.
pub(crate) fn tree(job: &JobFile) -> Vec<String> {
    let mut lines = vec![match &job.machine {
        Some(m) => format!("Job „{}“ · Maschine {m}", job.name),
        None => format!("Job „{}“", job.name),
    }];
    for (i, setup) in job.setups.iter().enumerate() {
        let last = i + 1 == job.setups.len() && job.tools.is_empty();
        let (branch, stem) = if last { ("└─", "   ") } else { ("├─", "│  ") };
        let current = if setup.name == job.current { " (aktuell)" } else { "" };
        let offset = setup.work_offset.map_or_else(|| "Nullpunktspeicher der Steuerung".to_owned(), |n| format!("G{}", 53 + u32::from(n)));
        let machine = setup.machine.as_ref().map(|m| format!(" · Maschine {m}")).unwrap_or_default();
        lines.push(format!("{branch} {}{current} · {}{machine} · {offset}", setup.name, post_label(&setup.post)));
        let [x, y, z] = setup.zero.at;
        lines.push(format!("{stem}├─ Nullpunkt X{} Y{} Z{}{}", mm(x), mm(y), mm(z), zero_note(&setup.zero)));
        if !setup.frame().is_default() {
            lines.push(format!("{stem}├─ {}", setup.frame().label()));
        }
        if setup.stock != StockSetup::default() {
            lines.push(format!("{stem}├─ Rohteil: {}", stock_label(&setup.stock)));
        }
        let mut used: Vec<u64> = setup.operations.iter().map(op_tool).collect();
        used.sort_unstable();
        used.dedup();
        let used: Vec<String> = used.iter().map(|n| format!("T{n}")).collect();
        lines.push(format!("{stem}├─ Werkzeuge: {}", if used.is_empty() { "keine".to_owned() } else { used.join(", ") }));
        if setup.operations.is_empty() {
            lines.push(format!("{stem}└─ Bearbeitungen: keine"));
        } else {
            lines.push(format!("{stem}└─ Bearbeitungen"));
            for (n, op) in setup.operations.iter().enumerate() {
                let mark = if n + 1 == setup.operations.len() { "└─" } else { "├─" };
                let skip = if op.skip { " (übersprungen)" } else { "" };
                let coolant = op.params.get("coolant").and_then(Value::as_bool).unwrap_or(setup.coolant);
                let coolant = if coolant { " · Kühlmittel" } else { "" };
                lines.push(format!("{stem}   {mark} {} {} · T{}{}{coolant}{skip}", n + 1, op.name, op_tool(op), op_detail(op)));
            }
        }
    }
    if !job.tools.is_empty() {
        lines.push("└─ Werkzeuge des Jobs".to_owned());
        for (i, t) in job.tools.iter().enumerate() {
            let mark = if i + 1 == job.tools.len() { "└─" } else { "├─" };
            lines.push(format!("   {mark} {}", tool_line(t)));
        }
    }
    lines
}

/// `overview` ("Übersicht") takes no fields in its dialog; a program (the FCam window) asks for
/// the tree as data too with `data: true`, and with `paths` also for one setup's planned
/// toolpaths (FCam 0.28 on).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OverviewInput {
    #[serde(default)]
    data: bool,
    #[serde(default)]
    paths: Option<crate::preview::PathsRequest>,
}

/// `overview` ("Übersicht"): every job of the open design as its tree (setups with their
/// orientation, zero and operations; the tools with their cutting data), then the personal tool
/// library and the machines from the `cam` folder, and nothing else, so the dialog's result reads
/// as a list. Reads only; a folder FCam can't read is said in its place, not an error.
pub(crate) fn overview(host: &mut dyn Host, input: OverviewInput) -> Result<Value, EntryError> {
    // The token first: the data below is what the design was at this revision.
    let design = if input.data { host.design_token() } else { None };
    let document = read_document(host)?;
    let machine_list = machines::load(host);
    let jobs = document.get(JOBS).and_then(Value::as_object).filter(|jobs| !jobs.is_empty());
    let mut lines = Vec::new();
    let mut job_data = Vec::new();
    match jobs {
        None => lines.push("Diese Konstruktion hat noch keinen FCam-Job: lege einen mit „Aufspannung“ und „Neuer Job“ an.".to_owned()),
        Some(jobs) => {
            for (name, saved) in jobs {
                if !lines.is_empty() {
                    lines.push(String::new());
                }
                let parsed = serde_json::to_vec(saved).map_err(|e| refuse("job", e.to_string())).and_then(|bytes| parse(&bytes, name));
                match parsed {
                    Ok(mut job) => {
                        if let Ok(list) = &machine_list {
                            attach(&mut job, list);
                        }
                        lines.extend(tree(&job));
                        job_data.push(job_data_of(&job));
                    }
                    Err(e) => {
                        lines.push(format!("Job „{name}“: {}", e.reason));
                        job_data.push(json!({"name": name, "error": e.reason}));
                    }
                }
            }
        }
    }
    lines.push(String::new());
    lines.push(format!("Werkzeugbibliothek (`cam/{}`)", crate::library::TOOLS_FILE));
    let library = match crate::library::load(host) {
        Ok(lib) if lib.tools.is_empty() => {
            lines.push("└─ keine Werkzeuge".to_owned());
            json!({"tools": []})
        }
        Ok(lib) => {
            for (i, t) in lib.tools.iter().enumerate() {
                lines.push(format!("{} {}", if i + 1 == lib.tools.len() { "└─" } else { "├─" }, tool_line(t)));
            }
            json!({"tools": lib.tools.iter().map(|t| tool_data(t, Owner::Library)).collect::<Vec<_>>()})
        }
        Err(e) => {
            lines.push(format!("└─ nicht lesbar: {}", e.reason));
            json!({"error": e.reason})
        }
    };
    lines.push(String::new());
    lines.push(format!("Maschinen (`cam/{}`)", crate::machines::MACHINES_FILE));
    let machines = match &machine_list {
        Ok(list) if list.machines.is_empty() => {
            lines.push("└─ keine Maschinen".to_owned());
            json!({"machines": []})
        }
        Ok(list) => {
            for (i, m) in list.machines.iter().enumerate() {
                let last = i + 1 == list.machines.len();
                lines.push(format!("{} {}", if last { "└─" } else { "├─" }, machine_line(m)));
                let stem = if last { "   " } else { "│  " };
                for (k, t) in m.tools.iter().enumerate() {
                    lines.push(format!("{stem}{} {}", if k + 1 == m.tools.len() { "└─" } else { "├─" }, tool_line(t)));
                }
            }
            let rows: Vec<Value> = list
                .machines
                .iter()
                .map(|m| {
                    let tools: Vec<Value> = m.tools.iter().map(|t| tool_data(t, Owner::Machine(&m.machine.name))).collect();
                    json!({"name": m.machine.name, "line": machine_line(m), "form": machines::form(m), "tools": tools})
                })
                .collect();
            json!({"machines": rows})
        }
        Err(e) => {
            lines.push(format!("└─ nicht lesbar: {}", e.reason));
            json!({"error": e.reason})
        }
    };
    if !input.data {
        return Ok(json!({"Übersicht": lines}));
    }
    let mut data = json!({"format": OVERVIEW_DATA, "version": 1, "design": design, "jobs": job_data, "library": library, "machines": machines,
        "new_operations": new_operation_tools(), "sketches": sketch_rows(host)});
    if let Some(request) = &input.paths {
        data["paths"] = crate::preview::paths_data(host, request);
    }
    Ok(json!({"Übersicht": lines, "data": data}))
}

/// The name of the overview's data, for the FCam window, which checks it before reading on.
pub(crate) const OVERVIEW_DATA: &str = "fcam-overview";

/// The design's sketches, each with its name and how many curves and closed profiles it has, for
/// the FCam window to offer as the sketch of a new operation. A design FCam cannot read them from
/// gives none, not an error.
fn sketch_rows(host: &mut dyn Host) -> Value {
    let Ok(reply) = host.run("document.inspect", json!({"bodies": "names", "timeline": false})) else { return json!([]) };
    let rows: Vec<Value> = reply
        .get("sketches")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let name = s.get("name").and_then(Value::as_str).filter(|n| !n.is_empty())?;
            let count = |key: &str| s.get(key).and_then(Value::as_u64).unwrap_or(0);
            Some(json!({"name": name, "curves": count("curves"), "profiles": count("profiles")}))
        })
        .collect();
    Value::Array(rows)
}

/// The bore kinds of `model-bore` (its `kind` field), each cut with its own tool kind.
const BORE_KINDS: &[&str] = &["helix", "thread", "tap"];

/// For each operation entry, the tool kinds a new operation of it cuts with, each with the
/// fields its form opens with for a tool of that kind (`model-bore`: the bore kind), so the FCam
/// window offers the job's tools that suit and greys the others.
fn new_operation_tools() -> Value {
    let mut out = Map::new();
    for entry in crate::OPERATION_ENTRIES {
        let variants: Vec<Map<String, Value>> = if *entry == "model-bore" {
            BORE_KINDS.iter().map(|k| Map::from_iter([("kind".to_owned(), json!(k))])).collect()
        } else {
            vec![Map::new()]
        };
        let rows: Vec<Value> =
            variants.iter().flat_map(|set| tool_kinds(entry, set).iter().map(move |k| json!({"kind": kind_name(*k), "set": set}))).collect();
        out.insert((*entry).to_owned(), Value::Array(rows));
    }
    Value::Object(out)
}

/// One tool as the overview's data: its number and kind, the line the tree shows, and the fields
/// the `tool` form opens with to change it where it is kept (`owner`).
fn tool_data(t: &Tool, owner: Owner) -> Value {
    json!({"number": t.number, "kind": kind_name(t.kind), "line": tool_line(t), "form": tool_form(t, owner)})
}

/// A setup as a fully prefilled `setup` form. Unlike the manifest defaults, these values are the
/// existing job's state, so applying an unrelated edit cannot reset its control or work offset.
pub(crate) fn setup_form(job: &str, setup: &Setup) -> Value {
    let mut form = Map::new();
    form.insert("job".into(), json!(job));
    form.insert("name".into(), json!(setup.name.clone()));
    form.insert("zero".into(), json!(setup.zero.mode));
    if matches!(setup.zero.mode, ZeroMode::Point | ZeroMode::Axes) {
        form.insert("zero_x".into(), json!(setup.zero.at[0]));
        form.insert("zero_y".into(), json!(setup.zero.at[1]));
        form.insert("zero_z".into(), json!(setup.zero.at[2]));
    }
    if setup.zero.mode == ZeroMode::PerAxis {
        for (i, (from, at)) in ["zero_from_x", "zero_from_y", "zero_from_z"].into_iter().zip(["zero_x", "zero_y", "zero_z"]).enumerate() {
            form.insert(from.into(), json!(setup.zero.from[i]));
            if setup.zero.from[i] == AxisFrom::Value {
                form.insert(at.into(), json!(setup.zero.at[i]));
            }
        }
    }
    if setup.zero.uses_box() {
        form.insert("box_x".into(), json!(setup.zero.corner.x));
        form.insert("box_y".into(), json!(setup.zero.corner.y));
        form.insert("box_z".into(), json!(setup.zero.corner.z));
    }
    form.insert("follows".into(), json!(setup.zero.follows));
    form.insert("post".into(), json!(setup.post.clone()));
    if let Some(machine) = &setup.machine {
        form.insert("machine".into(), json!(machine));
    }
    form.insert("work_offset".into(), json!(setup.work_offset.unwrap_or(0)));
    let (approach, approach_z) = approach_form(setup.approach);
    form.insert("approach".into(), json!(approach));
    if let Some(z) = approach_z {
        form.insert("approach_z".into(), json!(z));
    }
    form.insert("coolant".into(), json!(setup.coolant));
    form.insert("orientation".into(), json!(setup.orientation));
    form.insert("x_axis".into(), setup.x_axis.map_or(json!(X_AXIS_AUTO), |x| json!(x)));
    let stock = &setup.stock;
    form.insert("stock_kind".into(), json!(stock.kind));
    form.insert("stock_margin".into(), json!(stock.margin));
    form.insert("stock_margin_sides".into(), json!(stock.sides.is_some()));
    for (field, value) in STOCK_SIDE_FIELDS.iter().zip(stock.margins()) {
        form.insert((*field).into(), json!(value));
    }
    form.insert("stock_min_x".into(), json!(stock.min[0]));
    form.insert("stock_min_y".into(), json!(stock.min[1]));
    form.insert("stock_min_z".into(), json!(stock.min[2]));
    form.insert("stock_max_x".into(), json!(stock.max[0]));
    form.insert("stock_max_y".into(), json!(stock.max[1]));
    form.insert("stock_max_z".into(), json!(stock.max[2]));
    form.insert("stock_center_x".into(), json!(stock.center[0]));
    form.insert("stock_center_y".into(), json!(stock.center[1]));
    form.insert("stock_diameter".into(), json!(stock.diameter));
    form.insert("stock_inner_diameter".into(), json!(stock.inner_diameter));
    form.insert("stock_base".into(), json!(stock.base));
    form.insert("stock_height".into(), json!(stock.height));
    form.insert("stock_body".into(), json!(stock.body.clone()));
    // The form offers the standard groups and "kein Werkstoff" only (FCam 0.49.4); a library's own
    // group is left out, so the field stays empty and the stored material stays as it is.
    if stock.material.is_empty() {
        form.insert("stock_material".into(), json!(NO_MATERIAL));
    } else if fcam_core::MATERIALS.contains(&stock.material.as_str()) {
        form.insert("stock_material".into(), json!(stock.material.clone()));
    }
    // An empty field is left out ("leer: wie bisher"): the app's form takes no null for a number.
    form.retain(|_, v| !v.is_null());
    Value::Object(form)
}

/// What is missing on a setup before it can run, as action-specific problems the user fixes on
/// that setup (UX-03): a machine that is not in the list, no operations, or all skipped.
fn setup_problems(job: &JobFile, setup: &Setup) -> Vec<(String, Value)> {
    let mut problems = Vec::new();
    if let Some(name) = job.runs_on(setup)
        && job.machine_of(setup).is_none()
    {
        problems.push((
            format!("Machine \"{name}\" is not in the machine list. Choose another machine or add it to the list."),
            json!({"code": "missing_machine", "machine": name}),
        ));
    }
    if setup.operations.is_empty() {
        problems.push(("No operations yet. Add an operation to this setup.".to_owned(), json!({"code": "no_operations"})));
    } else if setup.operations.iter().all(|op| op.skip) {
        problems.push(("All operations are skipped. Include an operation to create a program.".to_owned(), json!({"code": "all_skipped"})));
    }
    problems
}

/// The first prerequisite of an operation that does not hold (UX-03): its tool missing from the
/// job and the machine's set, or of a kind the entry cannot cut with. `None` when it can plan.
fn op_problem(job: &JobFile, setup: &Setup, op: &OperationRecord) -> Option<(String, Value)> {
    let number = u32::try_from(op_tool(op)).ok()?;
    let Some(tool) = job.tool_in(setup, number) else {
        return Some((
            format!("T{number} is missing from this setup. Choose an available tool or add it to the job or machine tool set."),
            json!({"code": "missing_tool", "number": number}),
        ));
    };
    let kinds = tool_kinds(&op.entry, &op.params);
    if !kinds.contains(&tool.kind) {
        let wanted: Vec<String> = kinds.iter().map(|k| kind_name(*k)).collect();
        Some((
            format!("T{number} has kind {}; this operation needs {}. Choose a compatible tool.", kind_name(tool.kind), wanted.join(" or ")),
            json!({"code": "unsuitable_tool", "number": number, "actual": kind_name(tool.kind), "expected": wanted}),
        ))
    } else {
        None
    }
}

/// A job as the overview's data: each setup with its fully prefilled form and operations, each
/// operation with the entry and fields its form opens with (`ui.start` `plugin.edit`), then tools.
fn job_data_of(job: &JobFile) -> Value {
    let setups: Vec<Value> = job
        .setups
        .iter()
        .map(|setup| {
            let [x, y, z] = setup.zero.at;
            let offset = setup.work_offset.map_or_else(|| "Nullpunktspeicher der Steuerung".to_owned(), |n| format!("G{}", 53 + u32::from(n)));
            let mut about = Vec::new();
            match (&setup.machine, &job.machine) {
                (Some(m), _) => about.push(format!("Maschine {m}")),
                (None, Some(m)) => about.push(format!("Maschine {m} (vom Job)")),
                (None, None) => {}
            }
            about.extend([
                post_label(&setup.post).to_owned(),
                offset,
                format!("Nullpunkt X{} Y{} Z{}{}", mm(x), mm(y), mm(z), zero_note(&setup.zero)),
            ]);
            if !setup.frame().is_default() {
                about.push(setup.frame().label());
            }
            if setup.stock != StockSetup::default() {
                about.push(format!("Rohteil: {}", stock_label(&setup.stock)));
            }
            let operations: Vec<Value> = setup
                .operations
                .iter()
                .enumerate()
                .map(|(n, op)| {
                    let mut row = json!({
                        "number": n + 1,
                        "name": op.name,
                        "entry": op.entry,
                        "tool": op_tool(op),
                        "kinds": tool_kinds(&op.entry, &op.params).iter().map(|k| kind_name(*k)).collect::<Vec<_>>(),
                        "skip": op.skip,
                        "detail": op_detail(op).trim_start_matches(" · ").to_owned(),
                        "form": form_params(&job.name, &setup.name, n + 1, op),
                    });
                    // UX-03: the operation's prerequisite problem, where the user fixes it.
                    if let Some((problem, detail)) = op_problem(job, setup, op) {
                        row["problem"] = json!(problem);
                        row["problem_detail"] = detail;
                    }
                    row
                })
                .collect();
            // The tools it cuts with, each where it is kept: its machine's tool set or the job.
            let machine = job.machine_of(setup).map(|m| m.machine.name.as_str());
            let tools: Vec<Value> = job
                .tools_of(setup)
                .into_iter()
                .map(|t| {
                    let from = match machine {
                        Some(m) if job.in_machine_set(setup, t.number) => Owner::Machine(m),
                        _ => Owner::Job(&job.name),
                    };
                    let mut row = tool_data(t, from);
                    row["from"] = json!(if matches!(from, Owner::Machine(_)) { "machine" } else { "job" });
                    row
                })
                .collect();
            // Keep the text fields for older clients; additive details allow translated UI text.
            let (problems, problem_details): (Vec<_>, Vec<_>) = setup_problems(job, setup).into_iter().unzip();
            json!({"name": setup.name, "current": setup.name == job.current, "about": about, "form": setup_form(&job.name, setup),
                "machine": setup.machine, "runs_on": job.runs_on(setup), "problems": problems, "problem_details": problem_details,
                "tools": tools, "operations": operations})
        })
        .collect();
    json!({"name": job.name, "machine": job.machine, "setups": setups, "tools": job.tools.iter().map(|t| tool_data(t, Owner::Job(&job.name))).collect::<Vec<_>>()})
}

/// One machine of the list in the overview: kind, travel, spindle, feed and post.
fn machine_line(entry: &crate::machines::MachineEntry) -> String {
    let m = &entry.machine;
    let kind = match m.kind {
        fcam_core::MachineKind::Mill => "Fräse",
        fcam_core::MachineKind::Lathe => "Drehmaschine",
        fcam_core::MachineKind::Plasma => "Plasmatisch",
    };
    let range = |a: [f64; 2]| format!("{}…{}", mm(a[0]), mm(a[1]));
    let post = m.post.as_deref().map(|p| format!(" · {}", post_label(p))).unwrap_or_default();
    let spindle =
        if m.kind == fcam_core::MachineKind::Plasma { String::new() } else { format!(" · S{}–{}", mm(m.spindle_min), mm(m.spindle_max)) };
    format!("{} · {kind} · X {} Y {} Z {}{spindle} · F max {}{post}", m.name, range(m.x), range(m.y), range(m.z), mm(m.max_feed))
}

/// What the dialog shows of a job: the tree first, then the current setup with its operations,
/// every setup in short, and the tools.
pub(crate) fn summary(job: &JobFile) -> Value {
    let tools: Vec<Value> = job
        .tools
        .iter()
        .map(|t| json!({"number": t.number, "kind": kind_name(t.kind), "diameter": t.diameter, "flute_length": t.flute_length, "feed": t.feed, "spindle_rpm": t.spindle_rpm}))
        .collect();
    let current = job.current().ok();
    let operations: Vec<Value> = current
        .map(|s| s.operations.as_slice())
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(i, op)| json!({"number": i + 1, "name": op.name, "entry": op.entry, "tool": op_tool(op), "skip": op.skip}))
        .collect();
    let setup = current.map(
        |s| json!({"name": s.name, "zero": s.zero, "post": s.post, "machine": s.machine, "runs_on": job.runs_on(s), "work_offset": s.work_offset, "coolant": s.coolant, "orientation": s.orientation, "x_axis": s.x_axis, "stock": s.stock}),
    );
    let setups: Vec<Value> = job
        .setups
        .iter()
        .map(|s| json!({"name": s.name, "post": s.post, "machine": s.machine, "runs_on": job.runs_on(s), "operations": s.operations.len()}))
        .collect();
    json!({
        "tree": tree(job),
        "job": job.name,
        "current": job.current,
        "machine": job.machine,
        "setup": setup,
        "operations": operations,
        "setups": setups,
        "tools": tools,
    })
}

#[cfg(test)]
mod tests;
