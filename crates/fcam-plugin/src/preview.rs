//! `preview`: draw a job's planned toolpaths into the model as a 3D sketch.
//!
//! Plugins get viewport overlays only with a later plugin phase, but SolidCraft v0.43.0 can already
//! draw 3D curves in a sketch with 3D on (`sketch.line3d`, `sketch.arc3d`). So this edit entry
//! draws the job's toolpaths as one new sketch per call, named `FCam <job>` (or `FCam <job> <n>`
//! for one operation). Work coordinates go back to model coordinates by adding the setup's zero.
//! Feed moves become polylines, split into chains at every rapid; arcs become polylines within
//! 0.01 mm (`Toolpath::points`), which keeps one code path for chains and splitting — the chord
//! error is far below what is drawn. With `rapids` the rapid moves are drawn too.
//!
//! FCam deletes only sketches it created itself: the feature id `sketch.create` returns is
//! recorded in FCam's design document (`{"previews": {"<preview name>": <id>}}`, a separate key
//! from the jobs) and the next call deletes that id and nothing else. A sketch of the same name
//! that FCam did not record — one the user made or named that way, or a preview from FCam 0.17
//! before the record existed — is left standing and named in the reply. The record and the
//! deletion are in the same transaction as the drawing; the host commits it only when the entry
//! succeeds, so a refused call changes nothing.

use fcam_core::{Move, Program, SimReport, ToolKind};
use serde::Deserialize;
use serde_json::{Value, json};
use solidcore_record::Vec3;

use super::job::{self, OperationRecord};
use super::stock::StockShape;
use super::turn::{Orientation, Turned};
use super::{EntryError, Host, entry_keys, plan_entry, refuse};

/// Most points one call draws, over all operations.
const MAX_POINTS: usize = 20_000;
/// Most points one `sketch.line3d` call takes (the host's `MAX_FIT_POINTS`).
const MAX_LINE_POINTS: usize = 500;
/// Chord error for arcs drawn as polylines (mm), as the posts' arc tolerance.
const ARC_TOLERANCE: f64 = 0.01;
/// The key of FCam's preview records in the design document: `<preview name>` -> feature id.
/// Separate from the job's `jobs` key, so `job::save` and the preview never overwrite each other.
const PREVIEWS: &str = "previews";

/// `preview`: the job's toolpaths drawn as a 3D sketch in the model.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreviewInput {
    /// The job to show; by default `job`.
    #[serde(default = "default_job")]
    job: String,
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
    // The current setup's operations: the ones the job's list shows first.
    let setup = job.current()?;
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

    // Plan every chosen operation against the current model, as the job's post does.
    // The zero as the post finds it, a zero on the stock box included.
    let index = job.setups.iter().position(|s| std::ptr::eq(s, setup)).unwrap_or(0);
    let zero = job::setup_zero(host, &job, index)?;
    let mut chains: Vec<Vec<[f64; 3]>> = Vec::new();
    let mut points = 0usize;
    for (number, op) in &chosen {
        let at = |e: EntryError| EntryError { reason: format!("Bearbeitung {number} ({}): {}", op.name, e.reason), ..e };
        let mut params = op.params.clone();
        job::fill(host, &job, setup, zero, &op.entry, &entry_keys(&op.entry), &mut params).map_err(at)?;
        let planned = plan_entry(&mut Turned { host: &mut *host, turn: setup.orientation }, &op.entry, params).map_err(at)?;
        for operation in &planned.program.operations {
            chains_of(&operation.path, zero, setup.orientation, input.rapids, &mut chains, &mut points)?;
        }
    }
    if points > MAX_POINTS {
        return Err(refuse("number", "zu viele Punkte; einzelne Bearbeitung zeigen"));
    }

    // One new sketch per call, on XY, 3D on; only an earlier preview FCam recorded goes first. A
    // job with several setups names the setup too.
    let job_name = if job.setups.len() > 1 { format!("{} {}", job.name, setup.name) } else { job.name.clone() };
    let name = match input.number {
        Some(n) => format!("FCam {job_name} {n}"),
        None => format!("FCam {job_name}"),
    };
    let (replaced, kept) = replace_own(host, &name)?;
    let created = host.run("sketch.create", json!({"plane": "XY", "name": name, "project_edges": false}))?;
    let id = created
        .get("sketch")
        .and_then(Value::as_u64)
        .ok_or_else(|| EntryError::host("sketch.create", "its reply has no `sketch` (the new feature's id)"))?;
    // `sketch.options` acts on the sketch just created and takes no sketch field.
    host.run("sketch.options", json!({"sketch_3d": true}))?;
    for chain in &chains {
        let mut start = 0;
        while start + 1 < chain.len() {
            let end = (start + MAX_LINE_POINTS).min(chain.len());
            host.run("sketch.line3d", json!({"sketch": name, "points": &chain[start..end]}))?;
            // Overlap one point, so the chunks join into one polyline.
            start = end - 1;
        }
    }
    host.run("sketch.finish", json!({}))?;
    // Record what FCam created, in the same transaction: the next call replaces exactly this id.
    host.run("storage.patch", json!({"patch": {PREVIEWS: {name.clone(): id}}}))?;
    let mut reply = json!({"sketch": name, "id": id, "operations": chosen.len(), "chains": chains.len(), "points": points});
    if replaced {
        reply["replaced"] = json!(true);
    }
    if !kept.is_empty() {
        reply["kept"] = json!(kept);
        reply["note"] = json!(if kept.len() == 1 {
            format!(
                "`{name}` bleibt stehen: diesen Sketch hat FCam nicht angelegt (etwa eine Vorschau aus FCam 0.17); er lässt sich von Hand löschen"
            )
        } else {
            format!(
                "{} Sketches namens `{name}` bleiben stehen: FCam hat sie nicht angelegt (etwa Vorschauen aus FCam 0.17); sie lassen sich von Hand löschen",
                kept.len()
            )
        });
    }
    Ok(reply)
}

/// Deletes the sketch a previous call recorded for `name` — and only that one. Returns whether
/// such a sketch was there to delete, and the ids of same-named features FCam did not create (a
/// user sketch, or a preview from FCam 0.17 before the record existed); those stay.
fn replace_own(host: &mut dyn Host, name: &str) -> Result<(bool, Vec<u64>), EntryError> {
    let document = job::read_document(host)?;
    let own = document.get(PREVIEWS).and_then(Value::as_object).and_then(|previews| previews.get(name)).and_then(Value::as_u64);
    let inspected: Value = host.run("document.inspect", json!({"bodies": false, "timeline": "summary"}))?;
    let rows: &[Value] = inspected.get("timeline").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    // The record is the proof of ownership: the id is deleted even if it was renamed since, and a
    // same-named feature FCam did not record is only listed. A recorded id the design no longer
    // has is dropped — the patch below writes the new one under the same name.
    let mut listed = false;
    let mut kept = Vec::new();
    for row in rows {
        let Some(id) = row.get("id").and_then(Value::as_u64) else { continue };
        if own == Some(id) {
            listed = true;
        } else if row.get("name").and_then(Value::as_str) == Some(name) {
            kept.push(id);
        }
    }
    let replaced = own.is_some() && listed;
    if let Some(id) = own.filter(|_| replaced) {
        host.run("timeline.delete", json!({"feature": id}))?;
    }
    Ok((replaced, kept))
}

/// The path's points as chains in model coordinates, split at every rapid. `points` counts all
/// drawn points; over [`MAX_POINTS`] the call is refused with field `number`.
fn chains_of(
    path: &fcam_core::Toolpath,
    zero: [f64; 3],
    turn: Orientation,
    rapids: bool,
    chains: &mut Vec<Vec<[f64; 3]>>,
    points: &mut usize,
) -> Result<(), EntryError> {
    let pts = path.checked_points(ARC_TOLERANCE, MAX_POINTS).map_err(|_| refuse("number", "zu viele Punkte; einzelne Bearbeitung zeigen"))?;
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
fn world(p: Vec3, zero: [f64; 3], turn: Orientation) -> [f64; 3] {
    let m = turn.to_model([p.x, p.y, p.z]);
    [m[0] + zero[0], m[1] + zero[1], m[2] + zero[2]]
}

/// Most points the FCam window's toolpath view gets for one setup. A point with two decimals is
/// about 25 bytes of JSON, so the paths stay well under the 1 MiB a plugin's result may have.
pub(crate) const MAX_VIEW_POINTS: usize = 25_000;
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
/// in its own place, so the others still show. Over [`MAX_VIEW_POINTS`] the remaining operations
/// say so instead of their runs.
pub(crate) fn paths_data(host: &mut dyn Host, request: &PathsRequest) -> Value {
    match paths_of(host, request) {
        Ok(value) => value,
        Err(e) => json!({"job": request.job, "setup": request.setup, "error": e.reason}),
    }
}

fn paths_of(host: &mut dyn Host, request: &PathsRequest) -> Result<Value, EntryError> {
    let job = job::load(host, &request.job)?;
    let s = job.setup_index(request.setup.as_deref())?;
    let setup = job.setups.get(s).ok_or_else(|| refuse("setup", "keine solche Aufspannung"))?;
    let zero = job::setup_zero(host, &job, s)?;
    // The stock is drawn when it resolves; a job without a model has none to show. A requested
    // simulation reports that failure instead of silently pretending there was no stock.
    let stock_shape = job::setup_stock(host, &job, s);
    let stock = stock_shape.as_ref().map(|shape| stock_view(shape, zero, setup.orientation)).unwrap_or(Value::Null);
    let mut left = MAX_VIEW_POINTS;
    let mut operations = Vec::new();
    let mut planned_operations = Vec::new();
    let mut incomplete = false;
    for (i, op) in setup.operations.iter().enumerate() {
        let number = i + 1;
        let mut row = json!({"number": number, "name": op.name});
        if op.skip {
            row["skip"] = json!(true);
            operations.push(row);
            continue;
        }
        let mut params = op.params.clone();
        let planned = job::fill(host, &job, setup, zero, &op.entry, &entry_keys(&op.entry), &mut params)
            .and_then(|()| plan_entry(&mut Turned { host: &mut *host, turn: setup.orientation }, &op.entry, params));
        match planned {
            Err(e) => {
                incomplete = true;
                row["error"] = json!(e.reason);
            }
            Ok(planned) => {
                let mut runs = Vec::new();
                let mut tools = Vec::new();
                let mut too_many = false;
                for o in &planned.program.operations {
                    tools.push(json!({"number": o.tool.number, "diameter": o.tool.diameter}));
                    match o.path.checked_points(VIEW_TOLERANCE, left) {
                        Ok(points) => {
                            left = left.saturating_sub(points.len());
                            runs.extend(runs_of(&points));
                        }
                        Err(_) => {
                            too_many = true;
                            left = 0;
                            break;
                        }
                    }
                }
                row["tools"] = json!(tools);
                if too_many {
                    row["error"] = json!(format!("zu viele Punkte für die Ansicht (zusammen höchstens {MAX_VIEW_POINTS})"));
                } else {
                    row["runs"] = json!(runs);
                }
                if request.simulate {
                    planned_operations.push((number, op.name.clone(), planned.program));
                }
            }
        }
        operations.push(row);
    }
    let simulation = if request.simulate {
        Some(match stock_shape {
            Ok(shape) => simulate_stock(&shape, zero, setup.orientation, request.cell, &planned_operations, incomplete)
                .unwrap_or_else(|e| json!({"error": e.reason, "complete": false})),
            Err(e) => json!({"error": e.reason, "complete": false}),
        })
    } else {
        None
    };
    Ok(json!({
        "job": job.name,
        "setup": setup.name,
        "orientation": setup.orientation.label(),
        "work_frame": {"zero": zero, "axes": setup.orientation.matrix()},
        "stock": stock,
        "operations": operations,
        "points": MAX_VIEW_POINTS - left,
        "simulation": simulation,
    }))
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
    turn: Orientation,
    requested_cell: Option<f64>,
    planned: &[(usize, String, Program)],
    incomplete: bool,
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
    if incomplete {
        warnings.push("Simulation unvollständig: mindestens eine Bearbeitung konnte nicht geplant werden".to_owned());
    }
    let (positions, _normals, indices) = stock.mesh(MAX_SIM_TRIANGLES);
    let positions: Vec<[f64; 3]> = positions.iter().map(|p| p.map(|v| round3(f64::from(v)))).collect();
    // A trailing partial triangle (never expected) is dropped, as `chunks_exact` did.
    let triangles: Vec<[u32; 3]> = indices.as_chunks::<3>().0.to_vec();
    Ok(json!({
        "cell": cell,
        "removed": removed,
        "complete": !incomplete,
        "operations": rows,
        "warnings": warnings,
        "mesh": {"positions": positions, "triangles": triangles},
    }))
}

/// The exact stock in the setup's work frame. A signed axis permutation turns a box into another
/// box. A bar or tube remains exact only while its axis is the setup's Z; otherwise a height field
/// would be the wrong representation and the simulation says so.
fn stock_in_work(shape: &StockShape, zero: [f64; 3], turn: Orientation) -> Result<StockShape, EntryError> {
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
        StockShape::Round { center, radius, z0, z1 } if matches!(turn, Orientation::PlusZ | Orientation::MinusZ) => {
            let a = work([center[0], center[1], z0]);
            let b = work([center[0], center[1], z1]);
            Ok(StockShape::Round { center: [a[0], a[1]], radius, z0: a[2].min(b[2]), z1: a[2].max(b[2]) })
        }
        StockShape::Tube { center, outer, inner, z0, z1 } if matches!(turn, Orientation::PlusZ | Orientation::MinusZ) => {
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
fn runs_of(points: &[(Vec3, bool)]) -> Vec<Value> {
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
            runs.push(json!({"rapid": !cutting, "points": run}));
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
fn stock_view(shape: &StockShape, zero: [f64; 3], turn: Orientation) -> Value {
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
    let along_z = matches!(turn, Orientation::PlusZ | Orientation::MinusZ);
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
