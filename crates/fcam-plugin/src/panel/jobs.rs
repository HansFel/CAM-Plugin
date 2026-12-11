//! The jobs panel: every FCam job of the open design as indented table rows (job, its setups
//! with their operations, the job's tools), and the entries its toolbar and rows run.
//!
//! The panel holds no state of its own. Each entry reads FCam's design document, acts through
//! the same `job` entry functions as a script or FCam-Fenster ([`crate::job::job`]), and sets the
//! table again. A row id names what the row shows; an operation's id carries a stamp of its
//! content, so an action on a panel that shows an older state finds nothing and is refused
//! instead of acting on the operation that now stands at that place.

use serde_json::{Map, Value, json};

use super::view::{self, JobView, OpView};
use super::{Cell, JOBS_PANEL, cache};
use crate::job::{self, Owner};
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
pub(crate) const PREVIEW: &str = "preview";
pub(crate) const POST: &str = "job";

/// The second toolbar (FCam 0.46.0): a new operation on the picked setup. Each button is its own
/// entry (a button's event names only its entry): entry, label, and the operation entry whose
/// form it opens. Only operations from the model or its sketches.
pub(crate) const ADD: &[(&str, &str, &str)] = &[
    ("panel-add-sketch", "Kontur / Tasche", "sketch"),
    ("panel-add-holes", "Bohren", "model-holes"),
    ("panel-add-pattern", "Bohrbild", "hole-pattern"),
    ("panel-add-bore", "Helix / Gewinde", "model-bore"),
    ("panel-add-face", "Planen", "model-face"),
    ("panel-add-slot", "Nut", "sketch-slot"),
    ("panel-add-edge", "Fase / Gravur", "sketch-edge"),
];

/// The operation entry an add button opens.
fn added(entry: &str) -> Option<&'static str> {
    ADD.iter().find(|(e, ..)| *e == entry).map(|(_, _, op)| *op)
}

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

/// The ids of a setup's operations, in their order.
fn op_ids(job: &str, setup: &str, ops: &[OpView]) -> Vec<RowRef> {
    let mut seen: Vec<&str> = Vec::new();
    ops.iter()
        .map(|op| {
            let nth = seen.iter().filter(|s| **s == op.stamp).count();
            seen.push(&op.stamp);
            RowRef::Op { job: job.to_owned(), setup: setup.to_owned(), stamp: op.stamp.clone(), nth }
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
fn op_kind(op: &OpView) -> String {
    match op.entry.as_str() {
        "rect" | "sketch" if op.pocket => "Tasche",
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

fn rows_of(job: &JobView) -> Vec<Row> {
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
        for (n, (op, id)) in setup.ops.iter().zip(op_ids(&job.name, &setup.name, &setup.ops)).enumerate() {
            let detail = op.summary.detail(&op.entry);
            // UX-03: a missing prerequisite is shown on the row where the user fixes it. The
            // panel reads no machine list, so only the job's own tools are checked here; the
            // plan names a machine's tool set when it refuses.
            let missing_tool = !job.tools.iter().any(|t| u64::from(t.number) == op.tool);
            let mut state: Vec<String> = Vec::new();
            if op.skip {
                state.push("übersprungen".to_owned());
            }
            if missing_tool {
                state.push(format!("T{} fehlt", op.tool));
            }
            rows.push(Row {
                id,
                indent: 2,
                name: format!("{} {}", n + 1, op.name),
                kind: op_kind(op),
                tool: format!("T{}", op.tool),
                info: detail.trim_start_matches(" · ").to_owned(),
                state: state.join(" · "),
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

/// FCam's design document as its saved JSON (empty without one).
fn document(host: &mut dyn Host) -> Result<Vec<u8>, EntryError> {
    match job::document_bytes(host)? {
        job::Document::Saved(bytes) => Ok(bytes),
        job::Document::Reply(Value::Null) => Ok(Vec::new()),
        job::Document::Reply(value) => serde_json::to_vec(&value).map_err(|e| refuse("job", e.to_string())),
    }
}

/// The table's cells for the design document `bytes`: `/jobs/<i>/<column>` and `/jobs/<i>/indent`.
pub(crate) fn cells(bytes: &[u8]) -> Result<Vec<(String, Cell)>, EntryError> {
    Ok(cells_of(rows(bytes)?))
}

/// The table's rows for the design document `bytes`.
fn rows(bytes: &[u8]) -> Result<Vec<Row>, EntryError> {
    let mut rows = Vec::new();
    for (name, parsed) in view::jobs(bytes)? {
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
    Ok(rows)
}

/// The cells of `rows`. The panel is cleared before they are set, so an empty text and an indent
/// of 0 are left out: fewer cells for the listener to hand over.
fn cells_of(rows: Vec<Row>) -> Vec<(String, Cell)> {
    let mut cells = Vec::with_capacity(rows.len() * 5);
    for (i, row) in rows.into_iter().enumerate() {
        let at = |key: &str| format!("{ROWS}/{i}/{key}");
        cells.push((at("id"), Cell::Text(row.id.id())));
        if row.indent != 0 {
            cells.push((at("indent"), Cell::Integer(row.indent)));
        }
        for (key, text) in [("name", row.name), ("kind", row.kind), ("tool", row.tool), ("info", row.info), ("state", row.state)] {
            if !text.is_empty() {
                cells.push((at(key), Cell::Text(text)));
            }
        }
    }
    cells
}

/// How many rows `cells` hold.
fn row_count(cells: &[(String, Cell)]) -> usize {
    cells.iter().filter(|(path, _)| path.ends_with("/id")).count()
}

/// Sets the panel to the design's jobs: cleared first, so rows of a removed operation go. Returns
/// each row's id and name, so a script or an agent can act on a row as the panel does.
fn show(host: &mut dyn Host) -> Result<Vec<Value>, EntryError> {
    let bytes = document(host)?;
    let rows = rows(&bytes)?;
    let listed = rows.iter().map(|r| json!({"id": r.id.id(), "name": r.name})).collect();
    host.clear_panel(JOBS_PANEL)?;
    host.set_panel_cells(JOBS_PANEL, cells_of(rows))?;
    Ok(listed)
}

/// After an entry changed FCam's document: shows the jobs and keeps the rows as FCam's cache
/// file for the listener ([`cache`]), made from the document as it is now.
pub(crate) fn after_change(host: &mut dyn Host) -> Result<(), EntryError> {
    let bytes = document(host)?;
    let cells = cells(&bytes)?;
    host.put_blob(cache::FILE, &cache::encode(bytes.len() as u64, &cells))?;
    host.clear_panel(JOBS_PANEL)?;
    host.set_panel_data(JOBS_PANEL, &cells)
}

/// Whether FCam's document is `len` bytes long, from one byte of it: the byte before `len` is
/// there and none after it. `None`: the host cannot tell.
fn document_is(host: &mut dyn Host, len: u64) -> Result<Option<bool>, EntryError> {
    let (offset, want) = if len == 0 { (0, 0) } else { (len - 1, 1) };
    Ok(host.document_part(offset, 2)?.map(|part| part.len() == want))
}

/// The most kept cells the listener reads: [`LISTENER_ROWS`] full rows. Each cell takes fuel to
/// read and hand on, and the listener has 1,000,000 for everything.
pub(crate) const LISTENER_CELLS: usize = LISTENER_ROWS * (ROW_KEYS.len() + 1);

/// What the listener finds in FCam's cache file.
enum Cached {
    /// The cells, made from the document as it is now.
    Fits(Vec<(String, Cell)>),
    /// More cells than the listener can hand over.
    TooMany,
    /// No file, one made from another document, or a host without files.
    Missing,
}

fn cached(host: &mut dyn Host) -> Cached {
    // The header first: a file with too many cells is not read on.
    let Some(Some(head)) = host.get_blob(cache::FILE, 0, cache::HEADER as u32).ok() else { return Cached::Missing };
    let Some((len, count)) = cache::header(&head) else { return Cached::Missing };
    if document_is(host, len).ok().flatten() != Some(true) {
        return Cached::Missing;
    }
    if count > LISTENER_CELLS {
        return Cached::TooMany;
    }
    let mut bytes = head;
    loop {
        let Some(Some(part)) = host.get_blob(cache::FILE, bytes.len() as u64, job::DOCUMENT_PART).ok() else { return Cached::Missing };
        if part.is_empty() {
            break;
        }
        bytes.extend_from_slice(&part);
        if bytes.len() > 64 * 1024 * 1024 {
            return Cached::Missing;
        }
    }
    match cache::decode(&bytes) {
        Some((_, cells)) => Cached::Fits(cells),
        None => Cached::Missing,
    }
}

/// The panel's one row when the listener cannot show the jobs: what to press. Its id is no row
/// FCam knows, so the buttons refuse it.
fn hint(host: &mut dyn Host, text: &str) -> Result<Value, EntryError> {
    let cells = vec![(format!("{ROWS}/0/id"), Cell::Text("hint".into())), (format!("{ROWS}/0/name"), Cell::Text(text.into()))];
    replace_rows(host, cells, 1)?;
    Ok(json!({"rows": 0, "hint": text}))
}

/// The cells the listener and the workspace hook hand over in all: each costs about 2,000 of
/// their 1,000,000 fuel, besides a large fixed part (SolidCraft 0.53: a small job with 329 cells
/// took 800,000 to 900,000).
const LISTENER_HANDOVER: usize = 240;
/// The rows they blank past those they show, at the least: what a change of one or two
/// operations leaves over. With fewer rows shown they blank more, up to [`LISTENER_HANDOVER`].
const BLANKED_ROWS: usize = 8;
/// The most rows they show: each with all its 7 cells, and [`BLANKED_ROWS`] after them.
pub(crate) const LISTENER_ROWS: usize = LISTENER_HANDOVER / (ROW_KEYS.len() + 1) - BLANKED_ROWS;

/// Every cell a row may have, besides its id.
const ROW_KEYS: [&str; 6] = ["indent", "name", "kind", "tool", "info", "state"];

/// Sets the panel to `cells` (rows `0..rows`) without `ui.clear-data`: SolidCraft 0.53 lets a
/// listener and a workspace hook only set cells ("denied: ui.clear-data from listener"). So each
/// shown row gets every column, an empty one blank, and rows after them are blanked (at least
/// [`BLANKED_ROWS`], more as the handover allows), so nothing of what the panel showed before
/// stays. A blanked row has the empty id, which the buttons refuse.
fn replace_rows(host: &mut dyn Host, cells: Vec<(String, Cell)>, rows: usize) -> Result<(), EntryError> {
    const WIDTH: usize = ROW_KEYS.len() + 1;
    let total = (LISTENER_HANDOVER / WIDTH).max(rows + BLANKED_ROWS);
    // Each given cell straight into its slot, by the row number and key its path names: a map
    // of paths took about 3,000 fuel a cell (FCam 0.52.1 measured 370,000 for 17 rows).
    let mut slots: Vec<Option<(String, Cell)>> = Vec::with_capacity(total * WIDTH);
    slots.resize_with(total * WIDTH, || None);
    for (path, cell) in cells {
        if let Some((row, key)) = slot_of(&path)
            && row < rows
            && let Some(slot) = slots.get_mut(row * WIDTH + key)
        {
            *slot = Some((path, cell));
        }
    }
    let mut out = Vec::with_capacity(total * WIDTH);
    let mut prefix = String::with_capacity(ROWS.len() + 12);
    let mut prefix_row = None;
    for (index, slot) in slots.into_iter().enumerate() {
        let (row, key) = (index / WIDTH, index % WIDTH);
        if let Some(given) = slot {
            out.push(given);
            continue;
        }
        if prefix_row != Some(row) {
            prefix_row = Some(row);
            // One number formatted per row; the keys are appended (formatting is dear in wasm).
            prefix.clear();
            prefix.push_str(ROWS);
            prefix.push('/');
            prefix.push_str(&row.to_string());
            prefix.push('/');
        }
        let name = if key == 0 { "id" } else { ROW_KEYS[key - 1] };
        let mut path = String::with_capacity(prefix.len() + name.len());
        path.push_str(&prefix);
        path.push_str(name);
        out.push((path, if name == "indent" { Cell::Integer(0) } else { Cell::Text(String::new()) }));
    }
    host.set_panel_cells(JOBS_PANEL, out)
}

/// The row and the key's place (0 for the id, then [`ROW_KEYS`] from 1) a cell's path
/// `<ROWS>/<row>/<key>` names; `None` for any other path.
fn slot_of(path: &str) -> Option<(usize, usize)> {
    let rest = path.strip_prefix(ROWS)?.strip_prefix('/')?;
    let (row, key) = rest.split_once('/')?;
    let row = row.parse().ok()?;
    let key = if key == "id" { 0 } else { ROW_KEYS.iter().position(|k| *k == key)? + 1 };
    Some((row, key))
}

/// The design-changed listener: the rows FCam keeps, when they fit the document and are not too
/// many. It never builds them itself: that takes more than its fuel for all but the smallest
/// jobs. Without them the panel says to press "Aktualisieren"; without an open design, or with
/// no FCam data in it, the panel is emptied.
fn on_design_changed(host: &mut dyn Host, design: &Value) -> Result<Value, EntryError> {
    if design.is_null() {
        replace_rows(host, Vec::new(), 0)?;
        return Ok(json!({"rows": 0}));
    }
    match cached(host) {
        Cached::Fits(cells) if row_count(&cells) > LISTENER_ROWS => hint(host, "Viele Zeilen: „Aktualisieren“ zeigt sie"),
        Cached::Fits(cells) => {
            let rows = row_count(&cells);
            replace_rows(host, cells, rows)?;
            Ok(json!({"rows": rows, "cached": true}))
        }
        Cached::TooMany => hint(host, "Viele Zeilen: „Aktualisieren“ zeigt sie"),
        Cached::Missing if document_is(host, 0).ok().flatten() == Some(true) => {
            replace_rows(host, Vec::new(), 0)?;
            Ok(json!({"rows": 0}))
        }
        Cached::Missing => hint(host, "„Aktualisieren“ zeigt die Jobs dieser Konstruktion"),
    }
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

/// The operation an operation row stands for now: its job, setup, number (from 1), whether it
/// is skipped, and how many operations its setup has.
struct Found {
    job: String,
    setup: String,
    number: usize,
    skip: bool,
    count: usize,
}

fn find_op(host: &mut dyn Host, row: &RowRef) -> Result<Found, EntryError> {
    let RowRef::Op { job: job_name, setup, .. } = row else {
        return Err(refuse("row", "das geht nur mit einer Bearbeitung; eine Bearbeitung im FCam-Panel wählen"));
    };
    let bytes = document(host)?;
    let job = view::job(&bytes, job_name)?.ok_or_else(stale)?;
    let ops = &job.setups.iter().find(|s| s.name == *setup).ok_or_else(stale)?.ops;
    let i = op_ids(job_name, setup, ops).iter().position(|id| id == row).ok_or_else(stale)?;
    Ok(Found { job: job_name.clone(), setup: setup.clone(), number: i + 1, skip: ops[i].skip, count: ops.len() })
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

/// A job name the design does not use yet: `Job 1`, `Job 2`, ...
fn free_name(used: &[String]) -> String {
    (1..).map(|n| format!("Job {n}")).find(|name| !used.contains(name)).unwrap_or_default()
}

/// Runs panel entry `entry` with the panel event (or a script's fields) `params`.
pub(crate) fn run(host: &mut dyn Host, entry: &str, params: Value) -> Result<Value, EntryError> {
    let params = match params {
        Value::Object(map) => map,
        Value::Null => Map::new(),
        _ => return Err(refuse("params", "die Felder sind ein Objekt")),
    };
    // The tools and machines panels' buttons and rows run these entries too (FCam 0.46.0).
    if let Some(action) = super::lists::route(entry, params.get("panel").and_then(Value::as_str)) {
        return super::lists::run(host, action, Value::Object(params));
    }
    match entry {
        // The listener sends `{"design": ...}` (and `links` with `design.links_changed`, which FCam
        // does not ask for); the button and a script send anything else.
        REFRESH if params.contains_key("design") => on_design_changed(host, &params["design"]),
        // Entering the workspace (`on_enter`, `{"workspace": "fertigung"}`): the hook has the
        // listener's budget (1 s, 1,000,000 fuel), so it shows the rows kept ready the same way,
        // and asks for the panel to be shown.
        REFRESH if params.contains_key("workspace") => {
            host.show_panel(JOBS_PANEL, true)?;
            on_design_changed(host, &Value::Bool(true))
        }
        REFRESH => {
            let rows = show(host)?;
            Ok(json!({"rows": rows}))
        }
        NEW => {
            let bytes = document(host)?;
            let name = free_name(&view::names(&bytes)?);
            host.open_form("setup", json!({"job": name, "new": true}))
                .map_err(|e| refuse("row", format!("„Neuer Job“ öffnet das Formular nur in der App ({})", e.reason)))?;
            Ok(json!({"job": name}))
        }
        OPEN => match picked(&params)? {
            row @ RowRef::Op { .. } => {
                let f = find_op(host, &row)?;
                act(host, json!({"job": f.job, "setup": f.setup, "kind": "edit", "number": f.number}))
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
                    return Err(job::no_tool_form(t));
                }
                open(host, "tool", form)?;
                Ok(json!({"job": job.name, "tool": number}))
            }
        },
        PREVIEW | POST => {
            let (job_name, setup_name, number) = match picked(&params)? {
                row @ RowRef::Op { .. } => {
                    let f = find_op(host, &row)?;
                    (f.job, f.setup, Some(f.number))
                }
                RowRef::Setup { job, setup } => (job, setup, None),
                RowRef::Job { job: name } => {
                    let job = job::load(host, &name)?;
                    (job.name.clone(), job.current()?.name.clone(), None)
                }
                RowRef::Tool { .. } => return Err(refuse("row", "Select a job, setup or operation for preview or output.")),
            };
            let job = job::load(host, &job_name)?;
            job.setup_index(Some(&setup_name))?;
            if entry == POST {
                // Open the normal output form with explicit context; merely viewing never changes the current setup.
                open(host, "job", json!({"job": job_name, "setup": setup_name, "kind": "post"}))?;
                Ok(json!({"job": job_name, "setup": setup_name, "entry": "job"}))
            } else {
                let fields = json!({"job": job_name, "setup": setup_name, "number": number});
                crate::preview::preview(host, serde_json::from_value(fields).map_err(|e| refuse("params", e.to_string()))?)
            }
        }
        UP | DOWN => {
            let row = picked(&params)?;
            let f = find_op(host, &row)?;
            let to = if entry == UP { f.number.checked_sub(1).filter(|n| *n >= 1) } else { Some(f.number + 1).filter(|n| *n <= f.count) };
            let to = to.ok_or_else(|| refuse("row", if entry == UP { "steht schon als erste da" } else { "steht schon als letzte da" }))?;
            act(host, json!({"job": f.job, "setup": f.setup, "kind": "move", "number": f.number, "to": to}))
        }
        SKIP => {
            let row = picked(&params)?;
            let f = find_op(host, &row)?;
            let kind = if f.skip { "unskip" } else { "skip" };
            act(host, json!({"job": f.job, "setup": f.setup, "kind": kind, "number": f.number}))
        }
        REMOVE => {
            let row = picked(&params)?;
            if !matches!(row, RowRef::Op { .. }) {
                return Err(refuse(
                    "row",
                    format!("„Entfernen“ nimmt nur Bearbeitungen heraus; Job „{}“ und seine Aufspannungen bleiben", row.job()),
                ));
            }
            let f = find_op(host, &row)?;
            act(host, json!({"job": f.job, "setup": f.setup, "kind": "remove", "number": f.number}))
        }
        e if added(e).is_some() => {
            let op = added(e).unwrap_or_default();
            // The picked setup, the setup of a picked operation, or a picked job's current one.
            let (job_name, setup) = match picked(&params).map_err(|_| refuse("row", "erst eine Aufspannung im FCam-Panel wählen"))? {
                RowRef::Setup { job, setup } | RowRef::Op { job, setup, .. } => (job, Some(setup)),
                RowRef::Job { job } | RowRef::Tool { job, .. } => (job, None),
            };
            let job = job::load(host, &job_name)?;
            let setup = match setup {
                Some(name) => job.setups.iter().find(|s| s.name == name).ok_or_else(stale)?.name.clone(),
                None => job.current()?.name.clone(),
            };
            // New operations go into the current setup: the picked one becomes it, and the form
            // carries it, so its Run refuses should another become current meanwhile.
            if job.current != setup {
                act(host, json!({"job": job.name, "setup": setup, "kind": "current"}))?;
            }
            open(host, op, json!({"job": job.name, "add": true, "setup": setup}))?;
            Ok(json!({"job": job.name, "setup": setup, "entry": op}))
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
