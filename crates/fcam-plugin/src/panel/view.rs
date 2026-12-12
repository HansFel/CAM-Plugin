//! The jobs as the panel shows them, read from the design's saved JSON with as little work as
//! possible.
//!
//! A design-changed listener has 1,000,000 fuel for everything. Reading the whole document as
//! `serde_json::Value` turns every number of every operation (a pocket's polygon: thousands)
//! into an `f64` with exact rounding, and stamping each operation wrote them all out again: about
//! 100,000 fuel per operation. Here a job of the current version is read into small records that
//! keep only what the table shows; everything else is skipped without converting it, and an
//! operation's stamp is hashed from its saved text. A job of an older version, or one these
//! records cannot read, goes the long way through [`job::from_saved`].

use std::collections::BTreeMap;

use fcam_core::Tool;
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::value::RawValue;

use crate::job::{self, OpSummary};
use crate::{EntryError, refuse};

/// One job as the panel shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JobView {
    pub(crate) name: String,
    pub(crate) current: String,
    pub(crate) machine: Option<String>,
    pub(crate) setups: Vec<SetupView>,
    pub(crate) tools: Vec<Tool>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SetupView {
    pub(crate) name: String,
    pub(crate) post: String,
    pub(crate) machine: Option<String>,
    pub(crate) work_offset: Option<u8>,
    pub(crate) ops: Vec<OpView>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OpView {
    pub(crate) name: String,
    pub(crate) entry: String,
    /// A pocket (a `kind` of `pocket`, or islands) rather than a contour.
    pub(crate) pocket: bool,
    pub(crate) tool: u64,
    pub(crate) summary: OpSummary,
    pub(crate) skip: bool,
    /// Tells this operation apart from every other one: [`stamp_of`].
    pub(crate) stamp: String,
}

/// FNV-1a of `bytes`, as 16 hex digits.
fn fnv(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// An operation's stamp: FNV-1a of its fields but `skip`, each key with its text, in the order
/// of the keys. It stays while the operation moves or is skipped and changes when it is edited:
/// the saved text of a field nobody touched is the same each time the host gives it, the same
/// value written the same way.
fn stamp_of<'a>(fields: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut text = String::new();
    for (key, value) in fields.filter(|(key, _)| *key != "skip") {
        text.push_str(key);
        text.push('\0');
        text.push_str(value);
        text.push('\0');
    }
    fnv(text.as_bytes())
}

#[derive(Deserialize)]
struct DocLite<'a> {
    #[serde(default, borrow)]
    jobs: BTreeMap<String, &'a RawValue>,
}

#[derive(Deserialize)]
struct JobLite<'a> {
    format: Option<String>,
    version: Option<u64>,
    name: String,
    #[serde(default)]
    current: String,
    #[serde(default)]
    machine: Option<String>,
    #[serde(default, borrow)]
    setups: Vec<SetupLite<'a>>,
    #[serde(default)]
    tools: Vec<Tool>,
}

#[derive(Deserialize)]
struct SetupLite<'a> {
    name: String,
    post: String,
    #[serde(default)]
    machine: Option<String>,
    #[serde(default)]
    work_offset: Option<u8>,
    #[serde(default, borrow)]
    operations: Vec<&'a RawValue>,
}

#[derive(Default, Deserialize)]
struct ParamsLite {
    tool_number: Option<u64>,
    depth: Option<f64>,
    stepdown: Option<f64>,
    stock_to_leave: Option<f64>,
    floor_stock: Option<f64>,
    finish: Option<bool>,
    top_z: Option<IgnoredAny>,
    bottom_z: Option<IgnoredAny>,
    kind: Option<String>,
    islands: Option<IgnoredAny>,
    start: Option<String>,
    start_offset: Option<f64>,
    end: Option<String>,
    top: Option<f64>,
    end_z: Option<f64>,
    breakthrough: Option<f64>,
}

fn op_lite(raw: &RawValue) -> Option<OpView> {
    let fields: BTreeMap<String, &RawValue> = serde_json::from_str(raw.get()).ok()?;
    let read = |key: &str| fields.get(key).map(|v| v.get());
    let skip = match read("skip") {
        Some(v) => serde_json::from_str(v).ok()?,
        None => false,
    };
    let p: ParamsLite = match read("params") {
        Some(v) => serde_json::from_str(v).ok()?,
        None => ParamsLite::default(),
    };
    Some(OpView {
        name: serde_json::from_str(read("name")?).ok()?,
        entry: serde_json::from_str(read("entry")?).ok()?,
        pocket: p.kind.as_deref() == Some("pocket") || p.islands.is_some(),
        tool: p.tool_number.unwrap_or(1),
        summary: OpSummary {
            top_picked: p.top_z.is_some(),
            bottom_picked: p.bottom_z.is_some(),
            depth: p.depth,
            stepdown: p.stepdown,
            stock_to_leave: p.stock_to_leave,
            floor_stock: p.floor_stock,
            finish: p.finish == Some(true),
            start: p.start.filter(|s| !s.is_empty()),
            start_offset: p.start_offset,
            end: p.end.filter(|s| !s.is_empty()),
            top: p.top,
            end_z: p.end_z,
            breakthrough: p.breakthrough,
            kind: p.kind.clone(),
        },
        skip,
        stamp: stamp_of(fields.iter().map(|(k, v)| (k.as_str(), v.get()))),
    })
}

/// A job of the current version, read into the small records; `None` when it is not one or
/// they cannot read it.
fn lite(raw: &RawValue) -> Option<JobView> {
    let job: JobLite = serde_json::from_str(raw.get()).ok()?;
    if job.format.as_deref() != Some(job::FORMAT) || job.version != Some(u64::from(job::VERSION)) {
        return None;
    }
    let mut setups = Vec::with_capacity(job.setups.len());
    for s in job.setups {
        let ops = s.operations.iter().map(|op| op_lite(op)).collect::<Option<Vec<_>>>()?;
        setups.push(SetupView { name: s.name, post: s.post, machine: s.machine, work_offset: s.work_offset, ops });
    }
    Some(JobView { name: job.name, current: job.current, machine: job.machine, setups, tools: job.tools })
}

/// Any job FCam reads, the long way; an operation's stamp then hashes its fields as FCam writes
/// them.
fn full(raw: &RawValue, name: &str) -> Result<JobView, EntryError> {
    let value: serde_json::Value = serde_json::from_str(raw.get()).map_err(|e| refuse("job", format!("Job „{name}“ ist kein JSON: {e}")))?;
    let job = job::from_saved(&value, name)?;
    let op_view = |op: &job::OperationRecord| {
        let saved = serde_json::to_value(op).unwrap_or_default();
        let fields: Vec<(String, String)> =
            saved.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.to_string())).collect()).unwrap_or_default();
        OpView {
            name: op.name.clone(),
            entry: op.entry.clone(),
            pocket: op.params.get("kind").and_then(serde_json::Value::as_str) == Some("pocket") || op.params.contains_key("islands"),
            tool: job::op_tool(op),
            summary: OpSummary::of(&op.params),
            skip: op.skip,
            stamp: stamp_of(fields.iter().map(|(k, v)| (k.as_str(), v.as_str()))),
        }
    };
    let setups = job
        .setups
        .iter()
        .map(|s| SetupView {
            name: s.name.clone(),
            post: s.post.clone(),
            machine: s.machine.clone(),
            work_offset: s.work_offset,
            ops: s.operations.iter().map(op_view).collect(),
        })
        .collect();
    Ok(JobView { name: job.name, current: job.current, machine: job.machine, setups, tools: job.tools })
}

/// FCam's jobs in the design document `bytes` (its saved JSON, empty without one), in the order
/// of their names; a job FCam cannot read stands as its name and the reason.
pub(crate) fn jobs(bytes: &[u8]) -> Result<Vec<(String, Result<JobView, EntryError>)>, EntryError> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let doc: DocLite = serde_json::from_slice(bytes).map_err(job::not_json)?;
    Ok(doc.jobs.into_iter().map(|(name, raw)| (name.clone(), lite(raw).map_or_else(|| full(raw, &name), Ok))).collect())
}

/// One job of the design document `bytes`, or `None` when it has none of that name.
pub(crate) fn job(bytes: &[u8], name: &str) -> Result<Option<JobView>, EntryError> {
    for (n, view) in jobs(bytes)? {
        if n == name {
            return view.map(Some);
        }
    }
    Ok(None)
}

/// The job names in the design document `bytes`.
pub(crate) fn names(bytes: &[u8]) -> Result<Vec<String>, EntryError> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    #[derive(Deserialize)]
    struct Names {
        #[serde(default)]
        jobs: BTreeMap<String, IgnoredAny>,
    }
    let doc: Names = serde_json::from_slice(bytes).map_err(job::not_json)?;
    Ok(doc.jobs.into_keys().collect())
}
