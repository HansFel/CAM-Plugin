//! `preview`: draw a job's planned toolpaths into the model as a 3D sketch.
//!
//! Plugins get viewport overlays only with a later plugin phase, but SolidCraft v0.43.0 can already
//! draw 3D curves in a sketch with 3D on (`sketch.line3d`, `sketch.arc3d`). So this edit entry
//! draws the job's toolpaths as one new sketch per call, named `FCam <job>` (or `FCam <job> <n>`
//! for one operation). Work coordinates go back to model coordinates by adding the setup's zero.
//! Feed moves become polylines, split into chains at every rapid; arcs become polylines within
//! 0.01 mm (`Toolpath::points`), which keeps one code path for chains and splitting — the chord
//! error is far below what is drawn. With `rapids` the rapid moves are drawn too. An older sketch
//! of the same name is deleted first, in the same transaction, so calling the entry again replaces
//! the preview. The host commits the transaction only when the entry succeeds, so a refused call
//! changes nothing.

use serde::Deserialize;
use serde_json::{Value, json};
use solidcore_record::Vec3;

use super::job::{self, OperationRecord};
use super::turn::{Orientation, Turned};
use super::zero;
use super::{EntryError, Host, entry_keys, plan_entry, refuse};

/// Most points one call draws, over all operations.
const MAX_POINTS: usize = 20_000;
/// Most points one `sketch.line3d` call takes (the host's `MAX_FIT_POINTS`).
const MAX_LINE_POINTS: usize = 500;
/// Chord error for arcs drawn as polylines (mm), as the posts' arc tolerance.
const ARC_TOLERANCE: f64 = 0.01;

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
    let zero = zero::current(host, &setup.zero)?;
    let mut chains: Vec<Vec<[f64; 3]>> = Vec::new();
    let mut points = 0usize;
    for (number, op) in &chosen {
        let at = |e: EntryError| EntryError { reason: format!("Bearbeitung {number} ({}): {}", op.name, e.reason), ..e };
        let mut params = op.params.clone();
        job::fill(&job, setup, zero, &op.entry, &entry_keys(&op.entry), &mut params).map_err(at)?;
        let planned = plan_entry(&mut Turned { host: &mut *host, turn: setup.orientation }, &op.entry, params).map_err(at)?;
        for operation in &planned.program.operations {
            chains_of(&operation.path, zero, setup.orientation, input.rapids, &mut chains, &mut points)?;
        }
    }
    if points > MAX_POINTS {
        return Err(refuse("number", "zu viele Punkte; einzelne Bearbeitung zeigen"));
    }

    // One new sketch per call, on XY, 3D on; an older sketch of the same name goes first. A job
    // with several setups names the setup too.
    let job_name = if job.setups.len() > 1 { format!("{} {}", job.name, setup.name) } else { job.name.clone() };
    let name = match input.number {
        Some(n) => format!("FCam {job_name} {n}"),
        None => format!("FCam {job_name}"),
    };
    let inspected: Value = host.run("document.inspect", json!({"bodies": false, "timeline": "summary"}))?;
    if let Some(rows) = inspected.get("timeline").and_then(Value::as_array) {
        for row in rows {
            if row.get("name").and_then(Value::as_str) == Some(name.as_str())
                && let Some(id) = row.get("id").and_then(Value::as_u64)
            {
                host.run("timeline.delete", json!({"feature": id}))?;
            }
        }
    }
    host.run("sketch.create", json!({"plane": "XY", "name": name, "project_edges": false}))?;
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
    Ok(json!({"sketch": name, "operations": chosen.len(), "chains": chains.len(), "points": points}))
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

#[cfg(test)]
mod tests;
