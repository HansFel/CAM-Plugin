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

use serde::Deserialize;
use serde_json::{Value, json};
use solidcore_record::Vec3;

use super::job::{self, OperationRecord};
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
        job::fill(&job, setup, zero, &op.entry, &entry_keys(&op.entry), &mut params).map_err(at)?;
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

#[cfg(test)]
mod tests;
