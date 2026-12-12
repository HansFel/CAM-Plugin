//! `preview`: draw a job's planned toolpaths into the model as a 3D sketch.
//!
//! The current host draws these paths with `sketch.line3d`, not a transient viewport overlay.
//! This edit entry creates or replaces a saved snapshot of an explicit setup or operation.
//! Work coordinates return to model coordinates through the setup frame and resolved zero.
//! Feed moves become polylines, split into chains at every rapid; arcs become polylines within
//! 0.01 mm (`Toolpath::points`), which keeps one code path for chains and splitting — the chord
//! error is far below what is drawn. With `rapids` the rapid moves are drawn too.
//!
//! FCam deletes only sketches it created itself: the feature id `sketch.create` returns is
//! recorded with its job/setup/operation context in `preview_snapshots`. The legacy `previews`
//! name-to-ID map remains readable; neither map infers ownership from name prefixes. A same-name
//! that FCam did not record — one the user made or named that way, or a preview from FCam 0.17
//! before the record existed — is left standing and named in the reply. The record and the
//! deletion are in the same transaction as the drawing; the host commits it only when the entry
//! succeeds, so a refused call changes nothing.

use fcam_core::{Move, Program, SimReport, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcore_record::Vec3;

use super::job::{self, OperationRecord};
use super::stock::StockShape;
use super::turn::Frame;
use super::{EntryError, Host, refuse};

/// Most points one call draws, over all operations.
const MAX_POINTS: usize = 20_000;
/// Most points one `sketch.line3d` call takes (the host's `MAX_FIT_POINTS`).
const MAX_LINE_POINTS: usize = 500;
/// Chord error for arcs drawn as polylines (mm), as the posts' arc tolerance.
const ARC_TOLERANCE: f64 = 0.01;
/// The key of FCam's preview records in the design document: `<preview name>` -> feature id.
/// Separate from the job's `jobs` key, so `job::save` and the preview never overwrite each other.
const PREVIEWS: &str = "previews";
/// Context belongs to the feature ID, not its editable display name.
const SNAPSHOTS: &str = "preview_snapshots";

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Snapshot {
    job: String,
    setup: String,
    number: Option<usize>,
}

#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum PreviewAction {
    #[default]
    Show,
    Remove,
}

/// `preview`: the job's toolpaths drawn as a 3D sketch in the model.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreviewInput {
    /// The job to show; by default `job`.
    #[serde(default = "default_job")]
    job: String,
    /// Omitted: the current setup. Viewing another setup does not make it current.
    #[serde(default)]
    setup: Option<String>,
    #[serde(default)]
    action: PreviewAction,
    /// One operation, counted from 1; by default every operation that is not skipped.
    number: Option<usize>,
    /// Draw the rapid moves too; by default only the moves at feed.
    #[serde(default)]
    rapids: bool,
}

fn default_job() -> String {
    "job".into()
}

/// `preview`: plan the chosen operations of the job against the current model and draw their
/// toolpaths into one new 3D sketch.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn preview(host: &mut dyn Host, input: PreviewInput) -> Result<Value, EntryError> {
    let job = job::load(host, &input.job)?;
    let index = job.setup_index(input.setup.as_deref())?;
    let setup = &job.setups[index];
    let snapshot = Snapshot { job: job.name.clone(), setup: setup.name.clone(), number: input.number };
    let job_name = if job.setups.len() > 1 { format!("{} {}", job.name, setup.name) } else { job.name.clone() };
    let name = match input.number {
        Some(n) => format!("FCam {job_name} {n}"),
        None => format!("FCam {job_name}"),
    };
    if input.action == PreviewAction::Remove {
        let removed =
            remove_matching(host, |s| s.job == snapshot.job && s.setup == snapshot.setup && (input.number.is_none() || s.number == input.number))?;
        // Legacy records contain only a display name and ID. Never infer ownership by prefix.
        let legacy = remove_legacy(host, &name)?;
        return Ok(json!({"job": job.name, "setup": setup.name, "removed": removed + legacy}));
    }
    let ops = &setup.operations;
    let chosen: Vec<(usize, &OperationRecord)> = match input.number {
        Some(n) => {
            let Some(op) = n.checked_sub(1).and_then(|i| ops.get(i)) else {
                return Err(refuse(
                    "number",
                    format!("Bearbeitung {n} gibt es in `{}` im Job `{}` nicht; sie hat {} (1 bis {})", setup.name, job.name, ops.len(), ops.len()),
                ));
            };
            if op.skip {
                return Err(refuse("number", format!("Bearbeitung {n} im Job `{}` ist übersprungen", job.name)));
            }
            vec![(n, op)]
        }
        None => {
            let all: Vec<(usize, &OperationRecord)> = ops.iter().enumerate().filter(|(_, op)| !op.skip).map(|(i, op)| (i + 1, op)).collect();
            if all.is_empty() {
                return Err(refuse("job", format!("`{}` im Job `{}` hat keine Bearbeitung, die nicht übersprungen ist", setup.name, job.name)));
            }
            all
        }
    };

    // Plan every chosen operation against the current model through the shared seam, so the
    // sketch, the window's view and the post all draw and run the same planned moves. The zero
    // comes with it, a zero on the stock box included.
    let planned_setup = job::plan_setup(host, &job, index)?;
    let zero = planned_setup.zero;
    let mut chains: Vec<Vec<[f64; 3]>> = Vec::new();
    let mut points = 0usize;
    for (number, op) in &chosen {
        let at = |e: &EntryError| EntryError { reason: format!("Bearbeitung {number} ({}): {}", op.name, e.reason), ..e.clone() };
        // The chosen operations are never skipped, so each has a plan or its own error.
        let planned = planned_setup.operations[number - 1].result.as_ref().unwrap().as_ref().map_err(at)?;
        for operation in &planned.program.operations {
            chains_of(&operation.path, zero, setup.frame(), input.rapids, &mut chains, &mut points)?;
        }
    }
    if points > MAX_POINTS {
        return Err(point_limit());
    }

    // One new sketch per call, on XY, 3D on; only an earlier preview FCam recorded goes first. A
    // job with several setups names the setup too.
    let replaced = remove_matching(host, |s| s.job == snapshot.job && s.setup == snapshot.setup && s.number == snapshot.number)?
        + remove_legacy(host, &name)?
        > 0;
    let inspected = host.run("document.inspect", json!({"bodies": false, "timeline": "summary"}))?;
    let kept: Vec<u64> =
        inspected["timeline"].as_array().into_iter().flatten().filter(|row| row["name"] == name).filter_map(|row| row["id"].as_u64()).collect();
    let requested_name = name;
    let mut name = requested_name.clone();
    let mut suffix = 2;
    while inspected["timeline"].as_array().into_iter().flatten().any(|row| row["name"] == name) {
        name = format!("{requested_name} (preview {suffix})");
        suffix += 1;
    }
    let created = host.run("sketch.create", json!({"plane": "XY", "name": name, "project_edges": false}))?;
    let id = created
        .get("sketch")
        .and_then(Value::as_u64)
        .ok_or_else(|| EntryError::host("sketch.create", "its reply has no `sketch` (the new feature's id)"))?;
    // `sketch.options` acts on the sketch just created and takes no sketch field.
    host.run("sketch.options", json!({"sketch_3d": true}))?;
    draw_chains(host, id, &chains)?;
    host.run("sketch.finish", json!({}))?;
    // Record what FCam created, in the same transaction: the next call replaces exactly this id.
    host.run("storage.patch", json!({"patch": {PREVIEWS: {name.clone(): id}, SNAPSHOTS: {id.to_string(): snapshot}}}))?;
    let mut reply = json!({"sketch": name, "id": id, "job": job.name, "setup": setup.name,
        "number": input.number, "snapshot": true, "operations": chosen.len(), "chains": chains.len(), "points": points,
        "note": "Preview sketch: a snapshot of planned tool-centre paths. Recreate it after changing the model, setup or tools. Use FCam-Fenster for simulation."});
    if replaced {
        reply["replaced"] = json!(true);
    }
    if !kept.is_empty() {
        reply["kept"] = json!(kept);
        reply["kept_note"] = json!(format!(
            "{} existing features named `{requested_name}` were kept because they are not owned by this preview. Remove them manually if no longer needed.",
            kept.len()
        ));
    }
    Ok(reply)
}

fn draw_chains(host: &mut dyn Host, sketch: u64, chains: &[Vec<[f64; 3]>]) -> Result<(), EntryError> {
    for chain in chains {
        let mut start = 0;
        while start + 1 < chain.len() {
            let end = (start + MAX_LINE_POINTS).min(chain.len());
            // Use the returned ID: a user sketch can have exactly the same display name.
            host.run("sketch.line3d", json!({"sketch": sketch, "points": &chain[start..end]}))?;
            // Overlap one point, so the chunks join into one polyline.
            start = end - 1;
        }
    }
    Ok(())
}

/// Deletes only the recorded legacy ID for this exact name, unless newer context owns that ID.
/// Returns the number of existing features removed; unrecorded same-name sketches stay.
fn remove_legacy(host: &mut dyn Host, name: &str) -> Result<usize, EntryError> {
    let document = job::read_document(host)?;
    let own = document.get(PREVIEWS).and_then(Value::as_object).and_then(|previews| previews.get(name)).and_then(Value::as_u64);
    let Some(id) = own.filter(|id| document[SNAPSHOTS].get(id.to_string()).is_none()) else { return Ok(0) };
    remove_ids(host, &document, &[id])
}

fn remove_matching(host: &mut dyn Host, matches: impl Fn(&Snapshot) -> bool) -> Result<usize, EntryError> {
    let document = job::read_document(host)?;
    let ids: Vec<u64> = document[SNAPSHOTS]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, value)| {
            let snapshot: Snapshot = serde_json::from_value(value.clone()).ok()?;
            matches(&snapshot).then(|| id.parse().ok()).flatten()
        })
        .collect();
    remove_ids(host, &document, &ids)
}

/// Cleanup is part of the owning job/setup edit and its undo transaction. Legacy records without
/// context are left for explicit removal by their recorded name; no prefix guesses are safe.
pub(crate) fn clear_context(host: &mut dyn Host, job: &str, setup: Option<&str>) -> Result<usize, EntryError> {
    remove_matching(host, |s| s.job == job && setup.is_none_or(|name| s.setup == name))
}

fn remove_ids(host: &mut dyn Host, document: &Value, ids: &[u64]) -> Result<usize, EntryError> {
    if ids.is_empty() {
        return Ok(0);
    }
    let inspected = host.run("document.inspect", json!({"bodies": false, "timeline": "summary"}))?;
    let mut removed = 0;
    let mut patch = json!({});
    for id in ids {
        if inspected["timeline"].as_array().into_iter().flatten().any(|row| row["id"].as_u64() == Some(*id)) {
            host.run("timeline.delete", json!({"feature": id}))?;
            removed += 1;
        }
        patch[SNAPSHOTS][id.to_string()] = Value::Null;
        for (name, value) in document[PREVIEWS].as_object().into_iter().flatten() {
            if value.as_u64() == Some(*id) {
                patch[PREVIEWS][name] = Value::Null;
            }
        }
    }
    host.run("storage.patch", json!({"patch": patch}))?;
    Ok(removed)
}

fn point_limit() -> EntryError {
    refuse("number", "Preview exceeds 20,000 points; select one operation or use FCam-Fenster. No partial preview was created.")
}

/// The path's points as chains in model coordinates, split at every rapid. `points` counts all
/// drawn points; over [`MAX_POINTS`] the call is refused with field `number`.
fn chains_of(
    path: &fcam_core::Toolpath,
    zero: [f64; 3],
    turn: Frame,
    rapids: bool,
    chains: &mut Vec<Vec<[f64; 3]>>,
    points: &mut usize,
) -> Result<(), EntryError> {
    let pts = path.checked_points(ARC_TOLERANCE, MAX_POINTS).map_err(|_| point_limit())?;
    let mut i = 0;
    while i < pts.len() {
        let cutting = pts[i].1;
        if !cutting && !rapids {
            i += 1;
            continue;
        }
        // A chain starts where the move began: the point before the run.
        let mut chain: Vec<[f64; 3]> = Vec::new();
        if i > 0 {
            chain.push(world(pts[i - 1].0, zero, turn));
            *points += 1;
        }
        while i < pts.len() && pts[i].1 == cutting {
            chain.push(world(pts[i].0, zero, turn));
            *points += 1;
            i += 1;
        }
        if chain.len() >= 2 {
            chains.push(chain);
        }
    }
    Ok(())
}

/// A work point in model coordinates: the work point turned back from the setup's frame, plus
/// the setup's zero.
fn world(p: Vec3, zero: [f64; 3], turn: Frame) -> [f64; 3] {
    let m = turn.to_model([p.x, p.y, p.z]);
    [m[0] + zero[0], m[1] + zero[1], m[2] + zero[2]]
}

/// Most points the FCam window's toolpath view gets for one setup.
pub(crate) const MAX_VIEW_POINTS: usize = 25_000;
/// Most encoded bytes of moves the view gets for one setup: the host's result limit is 1 MiB,
/// and the reply also carries the stock and the simulation, so the moves keep headroom (DATA-01).
/// An operation that would pass this limit is omitted with an error, like one over the points.
pub(crate) const MAX_VIEW_BYTES: usize = 768 * 1024;
/// The display contract's name and version, so the window can tell which fields this reply has.
pub(crate) const PATHS_CONTRACT: &str = "fcam-paths";
pub(crate) const PATHS_CONTRACT_VERSION: u32 = 1;
/// Chord error for arcs in the window's view (mm): below a screen pixel at any useful zoom.
const VIEW_TOLERANCE: f64 = 0.02;

/// Which setup's toolpaths the overview adds as data (`paths`), for the FCam window.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PathsRequest {
    pub(crate) job: String,
    /// By default the job's current setup.
    #[serde(default)]
    pub(crate) setup: Option<String>,
    /// Also cut the planned operations from the stock as a height field, for the window's
    /// material-removal view. Off by default so an ordinary path reload stays cheap.
    #[serde(default)]
    pub(crate) simulate: bool,
    /// Simulation grid size in mm; empty picks one from the stock's area.
    #[serde(default)]
    pub(crate) cell: Option<f64>,
}

/// The planned toolpaths of one setup, for the FCam window's view: in work coordinates (the
/// setup's frame with its zero at 0, as the program is written), every operation in order with
/// its runs of moves, each run at feed or rapid. It is data and never fails the overview: a job
/// or setup that is not there says so in `error`, and an operation that does not plan says why
/// in its own place, so the others still show. Over [`MAX_VIEW_POINTS`] or [`MAX_VIEW_BYTES`] the
/// remaining operations say so instead of their runs, while the exact plans are still simulated:
/// the drawing budget and simulation completeness are independent (DATA-01).
pub(crate) fn paths_data(host: &mut dyn Host, request: &PathsRequest) -> Value {
    paths_data_with(host, request, MAX_VIEW_POINTS, MAX_VIEW_BYTES)
}

/// [`paths_data`] with explicit display budgets, so a test can reach the limits without building
/// a payload of megabytes.
fn paths_data_with(host: &mut dyn Host, request: &PathsRequest, max_points: usize, max_bytes: usize) -> Value {
    match paths_of(host, request, max_points, max_bytes) {
        Ok(value) => value,
        Err(e) => json!({"job": request.job, "setup": request.setup, "error": e.reason}),
    }
}

/// One tool an operation cuts with, as the window's view lists it.
#[derive(Serialize)]
struct ToolRef {
    number: u32,
    diameter: f64,
}

/// One run of moves at one feed mode, as the window's view draws it.
#[derive(Serialize)]
struct Run {
    rapid: bool,
    points: Vec<[f64; 3]>,
}

/// One operation in the window's view. `number` and `name` always; `skip`, `error`, `tools`,
/// `runs`, `bytes` and `complete` only when they apply. `bytes` counts the encoded JSON of
/// `runs`, so the reply's real size is known, not just a point count (DATA-01).
#[derive(Serialize)]
struct DisplayOperation {
    number: usize,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    skip: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<ToolRef>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    runs: Option<Vec<Run>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<usize>,
    /// `Some(false)` when the operation's runs were omitted (over a display budget).
    #[serde(skip_serializing_if = "Option::is_none")]
    complete: Option<bool>,
}

/// The window's frame of reference: the setup's resolved zero and the frame's axes.
#[derive(Serialize)]
struct WorkFrame {
    zero: [f64; 3],
    axes: [[f64; 3]; 3],
}

/// Which display contract a reply is: name and version, so a reader can tell which fields exist.
#[derive(Serialize)]
struct Contract {
    name: &'static str,
    version: u32,
}

/// The whole reply of [`paths_data`]: the bounded, typed display contract. Both display adapters
/// — the sketch preview (chains within [`ARC_TOLERANCE`]) and this view (runs within
/// [`VIEW_TOLERANCE`]) — are sampled from the same [`job::plan_setup`] moves, so they represent
/// the same planned toolpath within their declared display errors.
#[derive(Serialize)]
struct PathsData {
    /// Which contract this is (DATA-01): name and version of the display contract.
    contract: Contract,
    job: String,
    setup: String,
    /// The design's revision these moves were planned from, when the host provides one
    /// (provenance; compare with the window's own program monitoring).
    #[serde(skip_serializing_if = "Option::is_none")]
    design: Option<Value>,
    orientation: String,
    work_frame: WorkFrame,
    stock: Value,
    operations: Vec<DisplayOperation>,
    points: usize,
    /// Encoded JSON bytes of `operations`: the actual size of the moves payload.
    bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    simulation: Option<Value>,
}

fn paths_of(host: &mut dyn Host, request: &PathsRequest, max_points: usize, max_bytes: usize) -> Result<Value, EntryError> {
    let job = job::load(host, &request.job)?;
    let s = job.setup_index(request.setup.as_deref())?;
    let setup = job.setups.get(s).ok_or_else(|| refuse("setup", "keine solche Aufspannung"))?;
    // The same planned moves the posted program gets, from the shared seam.
    let planned_setup = job::plan_setup(host, &job, s)?;
    let zero = planned_setup.zero;
    // The stock is drawn when it resolves; a job without a model has none to show. A requested
    // simulation reports that failure instead of silently pretending there was no stock.
    let stock_shape = match &planned_setup.stock {
        Some(shape) => Ok(*shape),
        None => job::setup_stock(host, &job, s),
    };
    let stock = stock_shape.as_ref().map(|shape| stock_view(shape, zero, setup.frame())).unwrap_or(Value::Null);
    let design = host.design_token();
    let mut points_left = max_points;
    let mut bytes_left = max_bytes;
    let mut operations: Vec<DisplayOperation> = Vec::new();
    let mut planned_operations = Vec::new();
    // Only a failed exact plan makes the simulation incomplete. A drawing the display budget
    // omitted still has its exact plan simulated (DATA-01).
    let mut plan_incomplete = false;
    for op in &planned_setup.operations {
        let number = op.number;
        if op.skip {
            operations.push(DisplayOperation {
                number,
                name: op.name.clone(),
                skip: Some(true),
                error: None,
                tools: None,
                runs: None,
                bytes: None,
                complete: None,
            });
            continue;
        }
        match &op.result {
            Some(Err(e)) => {
                plan_incomplete = true;
                operations.push(DisplayOperation {
                    number,
                    name: op.name.clone(),
                    skip: None,
                    error: Some(e.reason.clone()),
                    tools: None,
                    runs: None,
                    bytes: None,
                    complete: Some(false),
                });
            }
            Some(Ok(planned)) => {
                let mut runs = Vec::new();
                let mut tools = Vec::new();
                let mut over = None;
                for o in &planned.program.operations {
                    tools.push(ToolRef { number: o.tool.number, diameter: o.tool.diameter });
                    match o.path.checked_points(VIEW_TOLERANCE, points_left) {
                        Ok(points) => {
                            points_left = points_left.saturating_sub(points.len());
                            runs.extend(runs_of(&points));
                        }
                        Err(_) => {
                            over = Some(format!("zu viele Punkte für die Ansicht (zusammen höchstens {max_points})"));
                            points_left = 0;
                            break;
                        }
                    }
                }
                // Byte-limit semantics (DATA-01): count the encoded moves, not just points. An
                // operation that would pass the budget is omitted with an error, and the rest of
                // the drawing follows the same exhausted budget, like the point budget.
                let mut bytes = 0;
                if over.is_none() {
                    bytes = serde_json::to_vec(&runs).map(|b| b.len()).unwrap_or(0);
                    if bytes_left < bytes {
                        over = Some(format!("zu viele Bytes für die Ansicht (zusammen höchstens {max_bytes})"));
                        bytes_left = 0;
                    }
                }
                let too_many = over.is_some();
                let (error, runs, bytes) = if too_many {
                    (over, None, None)
                } else {
                    bytes_left -= bytes;
                    (None, Some(runs), Some(bytes))
                };
                if request.simulate {
                    // The exact plans are simulated whether or not their drawing was omitted.
                    planned_operations.push((number, op.name.clone(), planned.program.clone()));
                }
                operations.push(DisplayOperation {
                    number,
                    name: op.name.clone(),
                    skip: None,
                    error,
                    tools: Some(tools),
                    runs,
                    bytes,
                    complete: Some(!too_many),
                });
            }
            None => plan_incomplete = true,
        }
    }
    let simulation = if request.simulate {
        Some(match stock_shape {
            Ok(shape) => simulate_stock(&shape, zero, setup.frame(), request.cell, &planned_operations, plan_incomplete)
                .unwrap_or_else(|e| json!({"error": e.reason, "complete": false})),
            Err(e) => json!({"error": e.reason, "complete": false}),
        })
    } else {
        None
    };
    let bytes = serde_json::to_vec(&operations).map(|b| b.len()).unwrap_or(0);
    let data = PathsData {
        contract: Contract { name: PATHS_CONTRACT, version: PATHS_CONTRACT_VERSION },
        job: job.name,
        setup: setup.name.clone(),
        design,
        orientation: setup.frame().label(),
        work_frame: WorkFrame { zero, axes: setup.frame().matrix() },
        stock,
        operations,
        points: max_points - points_left,
        bytes,
        simulation,
    };
    serde_json::to_value(data).map_err(|e| refuse("paths", e.to_string()))
}

/// Most cells the automatic simulation grid aims for. The window runs this off its UI thread.
const SIM_CELLS: f64 = 250_000.0;
/// A bounded mesh leaves room for the toolpaths in the host's 1 MiB reply limit.
const MAX_SIM_TRIANGLES: usize = 1200;

/// Cuts the already planned operations from the stock in job order. This is deliberately a
/// height-field simulation: it checks rapids through stock and material above the flutes, not
/// fixtures, holders, undercuts or collisions with the finished part.
fn simulate_stock(
    shape: &StockShape,
    zero: [f64; 3],
    turn: Frame,
    requested_cell: Option<f64>,
    planned: &[(usize, String, Program)],
    plan_incomplete: bool,
) -> Result<Value, EntryError> {
    let shape = stock_in_work(shape, zero, turn)?;
    let (min, max) = shape.min_max();
    let automatic = (((max[0] - min[0]) * (max[1] - min[1])) / SIM_CELLS).sqrt().max(0.05);
    let cell = match requested_cell {
        Some(cell) if cell.is_finite() && cell >= 0.05 => cell,
        Some(_) => return Err(refuse("cell", "die Zellgröße der Simulation muss endlich und mindestens 0,05 mm sein")),
        None => automatic,
    };
    let mut stock = shape.stock_map(cell)?;
    let through = min[2] - 0.01;
    let mut removed = 0.0;
    let mut rows = Vec::new();
    let mut warnings = Vec::new();
    for (number, name, program) in planned {
        let mut report = SimReport::default();
        for operation in &program.operations {
            let mut path = operation.path.clone();
            // A torch cuts above the sheet but through it: represent that cut in the height field.
            if operation.tool.kind == ToolKind::Plasma {
                for movement in &mut path.moves {
                    if let Move::Feed { to, .. } | Move::Arc { to, .. } = movement {
                        to.z = through;
                    }
                }
            }
            // Start at the first move's target so no motion before the operation is invented.
            let Some(start) = path.moves.iter().find_map(Move::target) else { continue };
            let one = stock
                .cut(&operation.tool, &path, start)
                .map_err(|e| refuse("paths", format!("Materialsimulation von Bearbeitung {number} ({name}): {e}")))?;
            report.removed += one.removed;
            report.rapid_hits.extend(one.rapid_hits);
            report.too_deep.extend(one.too_deep);
        }
        removed += report.removed;
        if !report.rapid_hits.is_empty() {
            warnings.push(format!("Bearbeitung {number} ({name}): {} Eilgänge durch Material", report.rapid_hits.len()));
        }
        if !report.too_deep.is_empty() {
            warnings
                .push(format!("Bearbeitung {number} ({name}): {} Schnitte erreichen Material oberhalb der Schneidenlänge", report.too_deep.len()));
        }
        if !(report.removed > 1e-9) {
            warnings.push(format!("Bearbeitung {number} ({name}) nimmt bei {cell} mm Zellgröße kein Material ab; Erreichbarkeit und Aufmaß prüfen"));
        }
        rows.push(json!({
            "number": number,
            "name": name,
            "removed": report.removed,
            "rapid_hits": report.rapid_hits,
            "too_deep": report.too_deep,
        }));
    }
    if plan_incomplete {
        warnings.push("Simulation unvollständig: mindestens eine Bearbeitung konnte nicht geplant werden".to_owned());
    }
    let (positions, _normals, indices) = stock.mesh(MAX_SIM_TRIANGLES);
    let positions: Vec<[f64; 3]> = positions.iter().map(|p| p.map(|v| round3(f64::from(v)))).collect();
    // A trailing partial triangle (never expected) is dropped, as `chunks_exact` did.
    let triangles: Vec<[u32; 3]> = indices.as_chunks::<3>().0.to_vec();
    Ok(json!({
        "cell": cell,
        "removed": removed,
        "complete": !plan_incomplete,
        "operations": rows,
        "warnings": warnings,
        "mesh": {"positions": positions, "triangles": triangles},
    }))
}

/// The exact stock in the setup's work frame. A signed axis permutation turns a box into another
/// box. A bar or tube remains exact only while its axis is the setup's Z; otherwise a height field
/// would be the wrong representation and the simulation says so.
fn stock_in_work(shape: &StockShape, zero: [f64; 3], turn: Frame) -> Result<StockShape, EntryError> {
    let work = |p: [f64; 3]| turn.to_setup([p[0] - zero[0], p[1] - zero[1], p[2] - zero[2]]);
    match *shape {
        StockShape::Box { min, max } => {
            let mut lo = [f64::INFINITY; 3];
            let mut hi = [f64::NEG_INFINITY; 3];
            for corner in 0..8 {
                let point = work([
                    if corner & 1 == 0 { min[0] } else { max[0] },
                    if corner & 2 == 0 { min[1] } else { max[1] },
                    if corner & 4 == 0 { min[2] } else { max[2] },
                ]);
                for axis in 0..3 {
                    lo[axis] = lo[axis].min(point[axis]);
                    hi[axis] = hi[axis].max(point[axis]);
                }
            }
            Ok(StockShape::Box { min: lo, max: hi })
        }
        StockShape::Round { center, radius, z0, z1 } if turn.tool_along_z() => {
            let a = work([center[0], center[1], z0]);
            let b = work([center[0], center[1], z1]);
            Ok(StockShape::Round { center: [a[0], a[1]], radius, z0: a[2].min(b[2]), z1: a[2].max(b[2]) })
        }
        StockShape::Tube { center, outer, inner, z0, z1 } if turn.tool_along_z() => {
            let a = work([center[0], center[1], z0]);
            let b = work([center[0], center[1], z1]);
            Ok(StockShape::Tube { center: [a[0], a[1]], outer, inner, z0: a[2].min(b[2]), z1: a[2].max(b[2]) })
        }
        StockShape::Round { .. } | StockShape::Tube { .. } => {
            Err(refuse("paths", "ein Rundstab oder Rohr quer zur Werkzeugachse kann nicht als Höhenfeld simuliert werden; nimm dafür einen Kasten"))
        }
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// The points split into runs at feed and rapid; each run starts where its first move began (the
/// point before it), so the runs join up when drawn.
fn runs_of(points: &[(Vec3, bool)]) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < points.len() {
        let cutting = points[i].1;
        let mut run: Vec<[f64; 3]> = Vec::new();
        if let Some(before) = i.checked_sub(1).and_then(|b| points.get(b)) {
            run.push(view_point(before.0));
        }
        while let Some(p) = points.get(i).filter(|p| p.1 == cutting) {
            run.push(view_point(p.0));
            i += 1;
        }
        if run.len() >= 2 {
            runs.push(Run { rapid: !cutting, points: run });
        }
    }
    runs
}

/// A work point to 0.01 mm, which keeps the JSON short.
fn view_point(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z].map(|v| (v * 100.0).round() / 100.0)
}

/// The stock in work coordinates: a box as its lowest and highest corner; a bar or a tube along
/// the tool's axis as its circle and heights, otherwise (a setup on its side) as the box round it.
fn stock_view(shape: &StockShape, zero: [f64; 3], turn: Frame) -> Value {
    let work = |p: [f64; 3]| turn.to_setup([p[0] - zero[0], p[1] - zero[1], p[2] - zero[2]]);
    let boxed = |min: [f64; 3], max: [f64; 3]| {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for corner in 0..8 {
            let c = work([
                if corner & 1 == 0 { min[0] } else { max[0] },
                if corner & 2 == 0 { min[1] } else { max[1] },
                if corner & 4 == 0 { min[2] } else { max[2] },
            ]);
            for a in 0..3 {
                lo[a] = lo[a].min(c[a]);
                hi[a] = hi[a].max(c[a]);
            }
        }
        json!({"kind": "box", "min": lo.map(round2), "max": hi.map(round2)})
    };
    let along_z = turn.tool_along_z();
    match *shape {
        StockShape::Box { min, max } => boxed(min, max),
        StockShape::Round { center, radius, z0, z1 } | StockShape::Tube { center, outer: radius, z0, z1, .. } => {
            let inner = if let StockShape::Tube { inner, .. } = *shape { inner } else { 0.0 };
            if !along_z {
                return boxed([center[0] - radius, center[1] - radius, z0], [center[0] + radius, center[1] + radius, z1]);
            }
            let c = work([center[0], center[1], z0]);
            let top = work([center[0], center[1], z1]);
            json!({
                "kind": "round",
                "center": [round2(c[0]), round2(c[1])],
                "radius": round2(radius),
                "inner": round2(inner),
                "z": [round2(c[2].min(top[2])), round2(c[2].max(top[2]))],
            })
        }
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests;
