//! The jobs panel: every FCam job of the open design as indented table rows (job, its setups
//! with their operations, the job's tools), and the entries its toolbar and rows run.
//!
//! The panel holds no state of its own. Each entry reads FCam's design document, acts through
//! the same `job` entry functions as a script or FCam-Fenster ([`crate::job::job`]), and sets the
//! table again. A row id names what the row shows; an operation's id carries a stamp of its
//! content, so an action on a panel that shows an older state finds nothing and is refused
//! instead of acting on the operation that now stands at that place.

use serde_json::{Map, Value, json};

use super::{Cell, JOBS_PANEL};
use crate::job::{self, JobFile, OperationRecord, Owner};
use crate::{EntryError, Host, refuse};

/// The table's data path in the panel's layout (`bind`).
pub(crate) const ROWS: &str = "/jobs";

/// The panel entries, as the manifest names them.
pub(crate) const REFRESH: &str = "panel";
pub(crate) const NEW: &str = "panel-new";
pub(crate) const OPEN: &str = "panel-open";
pub(crate) const UP: &str = "panel-up";
pub(crate) const DOWN: &str = "panel-down";
pub(crate) const SKIP: &str = "panel-skip";
pub(crate) const REMOVE: &str = "panel-remove";

/// What a row shows, and so what its actions act on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RowRef {
    Job {
        job: String,
    },
    Setup {
        job: String,
        setup: String,
    },
    /// An operation, found by its stamp ([`stamp`]) and, among equal ones, by which of them it is.
    Op {
        job: String,
        setup: String,
        stamp: String,
        nth: usize,
    },
    Tool {
        job: String,
        number: u32,
    },
}

impl RowRef {
    /// The row id: a short JSON list, printable and free of the host's path rules.
    pub(crate) fn id(&self) -> String {
        match self {
            RowRef::Job { job } => json!(["job", job]),
            RowRef::Setup { job, setup } => json!(["setup", job, setup]),
            RowRef::Op { job, setup, stamp, nth } => json!(["op", job, setup, stamp, nth]),
            RowRef::Tool { job, number } => json!(["tool", job, number]),
        }
        .to_string()
    }

    pub(crate) fn parse(id: &str) -> Option<RowRef> {
        let list: Vec<Value> = serde_json::from_str(id).ok()?;
        let text = |i: usize| list.get(i).and_then(Value::as_str).map(str::to_owned);
        Some(match (list.first()?.as_str()?, list.len()) {
            ("job", 2) => RowRef::Job { job: text(1)? },
            ("setup", 3) => RowRef::Setup { job: text(1)?, setup: text(2)? },
            ("op", 5) => RowRef::Op { job: text(1)?, setup: text(2)?, stamp: text(3)?, nth: usize::try_from(list[4].as_u64()?).ok()? },
            ("tool", 3) => RowRef::Tool { job: text(1)?, number: u32::try_from(list[2].as_u64()?).ok()? },
            _ => return None,
        })
    }

    fn job(&self) -> &str {
        match self {
            RowRef::Job { job } | RowRef::Setup { job, .. } | RowRef::Op { job, .. } | RowRef::Tool { job, .. } => job,
        }
    }
}

/// An operation's stamp: FNV-1a of its name, entry, fields and picks, so it stays while the
/// operation moves or is skipped and changes when it is edited.
pub(crate) fn stamp(op: &OperationRecord) -> String {
    let text = json!([op.name, op.entry, op.params, op.picked]).to_string();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The ids of a setup's operations, in their order.
fn op_ids(job: &str, setup: &str, ops: &[OperationRecord]) -> Vec<RowRef> {
    let mut seen: Vec<String> = Vec::new();
    ops.iter()
        .map(|op| {
            let s = stamp(op);
            let nth = seen.iter().filter(|x| **x == s).count();
            seen.push(s.clone());
            RowRef::Op { job: job.to_owned(), setup: setup.to_owned(), stamp: s, nth }
        })
        .collect()
}

/// One table row.
struct Row {
    id: RowRef,
    indent: i64,
    name: String,
    kind: String,
    tool: String,
    info: String,
    state: String,
}

/// What kind of operation an entry makes, for the "Art" column.
fn op_kind(op: &OperationRecord) -> String {
    let pocket = op.params.get("kind").and_then(Value::as_str) == Some("pocket") || op.params.contains_key("islands");
    match op.entry.as_str() {
        "rect" | "sketch" if pocket => "Tasche",
        "rect" | "sketch" => "Kontur",
        "hole-pattern" | "model-holes" => "Bohren",
        "model-bore" => "Bohrung fräsen",
        "model-face" => "Planfräsen",
        "sketch-slot" => "Nut",
        "sketch-edge" => "Fase / Gravur",
        other => other,
    }
    .to_owned()
}

fn rows_of(job: &JobFile) -> Vec<Row> {
    let mut rows = vec![Row {
        id: RowRef::Job { job: job.name.clone() },
        indent: 0,
        name: job.name.clone(),
        kind: "Job".into(),
        tool: String::new(),
        info: job.machine.as_ref().map(|m| format!("Maschine {m}")).unwrap_or_default(),
        state: String::new(),
    }];
    for setup in &job.setups {
        let offset = setup.work_offset.map(|n| format!(" · G{}", 53 + u32::from(n))).unwrap_or_default();
        let machine = setup.machine.as_ref().map(|m| format!(" · Maschine {m}")).unwrap_or_default();
        rows.push(Row {
            id: RowRef::Setup { job: job.name.clone(), setup: setup.name.clone() },
            indent: 1,
            name: setup.name.clone(),
            kind: "Aufspannung".into(),
            tool: String::new(),
            info: format!("{}{offset}{machine}", job::post_label(&setup.post)),
            state: if setup.name == job.current { "aktuell".into() } else { String::new() },
        });
        for (n, (op, id)) in setup.operations.iter().zip(op_ids(&job.name, &setup.name, &setup.operations)).enumerate() {
            let detail = job::op_detail(op);
            rows.push(Row {
                id,
                indent: 2,
                name: format!("{} {}", n + 1, op.name),
                kind: op_kind(op),
                tool: format!("T{}", job::op_tool(op)),
                info: detail.trim_start_matches(" · ").to_owned(),
                state: if op.skip { "übersprungen".into() } else { String::new() },
            });
        }
    }
    for t in &job.tools {
        rows.push(Row {
            id: RowRef::Tool { job: job.name.clone(), number: t.number },
            indent: 1,
            name: format!("T{}", t.number),
            kind: "Werkzeug".into(),
            tool: String::new(),
            info: job::tool_line(t),
            state: String::new(),
        });
    }
    rows
}

/// FCam's jobs in the design, by name; a job FCam cannot read stands as its name and the reason.
fn jobs(document: &Value) -> Vec<(String, Result<JobFile, EntryError>)> {
    let Some(names) = document.get(job::JOBS).and_then(Value::as_object) else { return Vec::new() };
    names.keys().filter_map(|name| Some((name.clone(), job::from_document(document, name)?))).collect()
}

/// The table's cells for `document`: `/jobs/<i>/<column>` and `/jobs/<i>/indent`.
pub(crate) fn cells(document: &Value) -> Vec<(String, Cell)> {
    let mut rows = Vec::new();
    for (name, parsed) in jobs(document) {
        match parsed {
            Ok(job) => rows.extend(rows_of(&job)),
            Err(e) => rows.push(Row {
                id: RowRef::Job { job: name.clone() },
                indent: 0,
                name,
                kind: "Job".into(),
                tool: String::new(),
                info: e.reason,
                state: "Fehler".into(),
            }),
        }
    }
    let mut cells = Vec::with_capacity(rows.len() * 7);
    for (i, row) in rows.into_iter().enumerate() {
        let at = |key: &str| format!("{ROWS}/{i}/{key}");
        cells.push((at("id"), Cell::Text(row.id.id())));
        cells.push((at("indent"), Cell::Integer(row.indent)));
        cells.push((at("name"), Cell::Text(row.name)));
        cells.push((at("kind"), Cell::Text(row.kind)));
        cells.push((at("tool"), Cell::Text(row.tool)));
        cells.push((at("info"), Cell::Text(row.info)));
        cells.push((at("state"), Cell::Text(row.state)));
    }
    cells
}

/// Sets the panel to the design's jobs: cleared first, so rows of a removed operation go. Returns
/// each row's id and name, so a script or an agent can act on a row as the panel does.
fn show(host: &mut dyn Host) -> Result<Vec<Value>, EntryError> {
    let document = job::read_document(host)?;
    let cells = cells(&document);
    host.clear_panel(JOBS_PANEL)?;
    host.set_panel_data(JOBS_PANEL, &cells)?;
    let text = |cell: &Cell| match cell {
        Cell::Text(t) => t.clone(),
        _ => String::new(),
    };
    Ok(cells.chunks(7).map(|row| json!({"id": text(&row[0].1), "name": text(&row[2].1)})).collect())
}

/// The row an event names: the edited row, or for a button the row picked last.
fn picked(params: &Map<String, Value>) -> Result<RowRef, EntryError> {
    let row = params.get("row").and_then(Value::as_str).filter(|r| !r.is_empty());
    let row = row.ok_or_else(|| refuse("row", "erst eine Zeile im FCam-Panel wählen"))?;
    RowRef::parse(row).ok_or_else(|| refuse("row", "diese Zeile kennt FCam nicht; „Aktualisieren“ drücken"))
}

fn stale() -> EntryError {
    refuse("row", "das FCam-Panel zeigt einen älteren Stand; „Aktualisieren“ drücken und die Zeile neu wählen")
}

/// The setup name and the operation's number (from 1) an operation row stands for now.
fn find_op(host: &mut dyn Host, row: &RowRef) -> Result<(String, String, usize), EntryError> {
    let RowRef::Op { job: job_name, setup, .. } = row else {
        return Err(refuse("row", "das geht nur mit einer Bearbeitung; eine Bearbeitung im FCam-Panel wählen"));
    };
    let document = job::read_document(host)?;
    let job = job::from_document(&document, job_name).ok_or_else(stale)??;
    let ops = &job.setups.iter().find(|s| s.name == *setup).ok_or_else(stale)?.operations;
    let i = op_ids(job_name, setup, ops).iter().position(|id| id == row).ok_or_else(stale)?;
    Ok((job_name.clone(), setup.clone(), i + 1))
}

/// Runs the `job` entry with `fields`, then shows the jobs again; the reply is the job's, with
/// the panel's rows as they are now.
fn act(host: &mut dyn Host, fields: Value) -> Result<Value, EntryError> {
    let input = serde_json::from_value(fields).map_err(|e| refuse("params", e.to_string()))?;
    let mut reply = job::job(host, input)?;
    let rows = show(host)?;
    if let Value::Object(map) = &mut reply {
        map.insert("rows".into(), Value::Array(rows));
    }
    Ok(reply)
}

fn op_count(host: &mut dyn Host, job_name: &str, setup: &str) -> Result<usize, EntryError> {
    let document = job::read_document(host)?;
    let job = job::from_document(&document, job_name).ok_or_else(stale)??;
    Ok(job.setups.iter().find(|s| s.name == setup).map_or(0, |s| s.operations.len()))
}

/// A job name the design does not use yet: `Job 1`, `Job 2`, ...
fn free_name(document: &Value) -> String {
    let used = document.get(job::JOBS).and_then(Value::as_object);
    (1..).map(|n| format!("Job {n}")).find(|name| !used.is_some_and(|jobs| jobs.contains_key(name))).unwrap_or_default()
}

/// Runs panel entry `entry` with the panel event (or a script's fields) `params`.
pub(crate) fn run(host: &mut dyn Host, entry: &str, params: Value) -> Result<Value, EntryError> {
    let params = match params {
        Value::Object(map) => map,
        Value::Null => Map::new(),
        _ => return Err(refuse("params", "die Felder sind ein Objekt")),
    };
    match entry {
        REFRESH => {
            let rows = show(host)?;
            Ok(json!({"rows": rows}))
        }
        NEW => {
            let document = job::read_document(host)?;
            let name = free_name(&document);
            host.open_form("setup", json!({"job": name, "new": true}))
                .map_err(|e| refuse("row", format!("„Neuer Job“ öffnet das Formular nur in der App ({})", e.reason)))?;
            Ok(json!({"job": name}))
        }
        OPEN => match picked(&params)? {
            row @ RowRef::Op { .. } => {
                let (job, setup, number) = find_op(host, &row)?;
                act(host, json!({"job": job, "setup": setup, "kind": "edit", "number": number}))
            }
            RowRef::Setup { job: job_name, setup } => {
                let job = job::load(host, &job_name)?;
                let s = job.setups.iter().find(|s| s.name == setup).ok_or_else(stale)?;
                open(host, "setup", job::setup_form(&job.name, s))?;
                Ok(json!({"job": job.name, "setup": setup}))
            }
            RowRef::Job { job } => {
                open(host, "job", json!({"job": job, "kind": "post"}))?;
                Ok(json!({"job": job}))
            }
            RowRef::Tool { job: job_name, number } => {
                let job = job::load(host, &job_name)?;
                let t = job.tools.iter().find(|t| t.number == number).ok_or_else(stale)?;
                let form = job::tool_form(t, Owner::Job(&job.name));
                if form.is_null() {
                    return Err(refuse("row", "diese Werkzeugart hat kein Formular; im Menü „Werkzeug“ ändern"));
                }
                open(host, "tool", form)?;
                Ok(json!({"job": job.name, "tool": number}))
            }
        },
        UP | DOWN => {
            let row = picked(&params)?;
            let (job, setup, number) = find_op(host, &row)?;
            let count = op_count(host, &job, &setup)?;
            let to = if entry == UP { number.checked_sub(1).filter(|n| *n >= 1) } else { Some(number + 1).filter(|n| *n <= count) };
            let to = to.ok_or_else(|| refuse("row", if entry == UP { "steht schon als erste da" } else { "steht schon als letzte da" }))?;
            act(host, json!({"job": job, "setup": setup, "kind": "move", "number": number, "to": to}))
        }
        SKIP => {
            let row = picked(&params)?;
            let (job_name, setup, number) = find_op(host, &row)?;
            let document = job::read_document(host)?;
            let job = job::from_document(&document, &job_name).ok_or_else(stale)??;
            let skipped = job.setups.iter().find(|s| s.name == setup).and_then(|s| s.operations.get(number - 1)).is_some_and(|op| op.skip);
            let kind = if skipped { "unskip" } else { "skip" };
            act(host, json!({"job": job_name, "setup": setup, "kind": kind, "number": number}))
        }
        REMOVE => {
            let row = picked(&params)?;
            if !matches!(row, RowRef::Op { .. }) {
                return Err(refuse(
                    "row",
                    format!("„Entfernen“ nimmt nur Bearbeitungen heraus; Job „{}“ und seine Aufspannungen bleiben", row.job()),
                ));
            }
            let (job, setup, number) = find_op(host, &row)?;
            act(host, json!({"job": job, "setup": setup, "kind": "remove", "number": number}))
        }
        other => Err(refuse("entry", format!("`{other}` ist kein Eintrag des FCam-Panels"))),
    }
}

fn open(host: &mut dyn Host, entry: &str, params: Value) -> Result<(), EntryError> {
    host.open_form(entry, params).map_err(|e| refuse("row", format!("das Formular öffnet nur die App ({})", e.reason)))
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
