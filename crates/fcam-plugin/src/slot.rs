//! `sketch-slot`: mill a slot along chosen curves of a sketch.
//!
//! The chosen curves (by id, or every non-construction line, arc and circle of the sketch) are
//! chained end to end into one or more open paths; a chain may close into a loop, and
//! [`slot`] mills each path, one pass the width of the tool or side passes for a wider slot.
//! The cut runs from `top` (by default the sketch's plane) down `depth`. The clearance is above
//! every body in the design, not only above the sketch, so a boss or a clamp cannot be hit
//! between paths. Work coordinates are model coordinates less the work zero (`zero_x`,
//! `zero_y`, `zero_z`); the tool axis is Z.

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use fcam_core::{Cut, Feeds, Heights, OpenPath, SlotParams, ToolKind, slot};
use serde::Deserialize;
use serde_json::{Value, json};
use solidcore_record::{Seg2, Vec2};

use super::model::{Frame, SketchReply, ends, highest_point, host_reply, near, reversed, segment};
use super::{EntryError, Flat, Host, Job, Planned, TOLERANCE, plan_one, post_planned, refuse};

/// A unit vector counts as ±Z when its Z component is within this of 1.
const AXIS_TOL: f64 = 1e-6;
/// Above the highest point of the design, the height the tool travels at between paths (mm).
const CLEARANCE_GAP: f64 = 10.0;
/// Above the start height, where each pass retracts (mm).
const RETRACT_GAP: f64 = 2.0;
/// Most curves one slot runs along.
const MAX_CURVES: usize = 1_000;

/// The keys of [`SlotInput`] besides [`Flat`]'s, for `flat_input`.
pub(crate) const SLOT_KEYS: &[&str] =
    &["sketch", "curves", "width", "stepover", "stock_to_leave", "ramp_angle", "stepdown", "zero_x", "zero_y", "zero_z"];

/// `sketch-slot`: mill a slot along the `curves` of `sketch`, `depth` below its plane.
#[derive(Deserialize)]
pub(crate) struct SlotInput {
    sketch: String,
    /// Which curves, by id (`"c1, c4"`); by default every non-construction line, arc and circle.
    curves: Option<String>,
    /// Slot width (mm); empty: one pass the width of the tool.
    width: Option<f64>,
    /// Distance between side passes (mm); by default 40 % of the tool diameter.
    stepover: Option<f64>,
    /// Material left on both walls (mm).
    #[serde(default)]
    stock_to_leave: f64,
    /// Steepest descent into each depth pass (degrees); 0 plunges straight down.
    #[serde(default)]
    ramp_angle: f64,
    /// Depth of each pass (mm); by default the whole depth in one.
    stepdown: Option<f64>,
    #[serde(default)]
    zero_x: f64,
    #[serde(default)]
    zero_y: f64,
    #[serde(default)]
    zero_z: f64,
    #[serde(flatten)]
    flat: Flat,
}

/// `sketch-slot`: mill a slot along the chosen curves of the sketch, from `top` down to
/// `top - depth`.
pub(crate) fn sketch_slot(host: &mut dyn Host, input: SlotInput) -> Result<Value, EntryError> {
    post_planned(sketch_slot_plan(host, input)?)
}

/// [`sketch_slot`] before posting.
pub(crate) fn sketch_slot_plan(host: &mut dyn Host, mut input: SlotInput) -> Result<Planned, EntryError> {
    let zero = [input.zero_x, input.zero_y, input.zero_z];
    if zero.iter().any(|v| !v.is_finite()) {
        return Err(refuse("zero_x", "the work zero must be three finite numbers"));
    }
    if let Some(top) = input.flat.top
        && !top.is_finite()
    {
        return Err(refuse("top", "the top must be a finite number"));
    }
    let diameter = input.flat.tool_diameter;
    if !(diameter.is_finite() && diameter > 0.0) {
        return Err(refuse("tool_diameter", "the tool diameter must be above 0 mm"));
    }
    if !(input.flat.flute_length.is_finite() && input.flat.flute_length > 0.0) {
        return Err(refuse("flute_length", "the flute length must be above 0 mm"));
    }
    // A depth picked on the model (`bottom_z`) is checked once the sketch plane is known.
    if input.flat.bottom_z.is_none() && !(input.flat.depth.is_finite() && input.flat.depth > 0.0) {
        return Err(refuse("depth", "the depth must be above 0 mm"));
    }
    if let Some(width) = input.width {
        if !(width.is_finite() && width > 0.0) {
            return Err(refuse("width", "the slot width must be above 0 mm"));
        }
        if width < diameter - 1e-9 {
            return Err(refuse("width", format!("the slot width must be at least the tool diameter ({} mm)", mm(diameter))));
        }
    }
    let tool = crate::milling_tool(input.flat.tool_number, ToolKind::FlatEndmill, diameter, input.flat.flute_length, input.flat.corner_radius)?;
    let stepover = match input.stepover {
        Some(s) if !(s.is_finite() && s > 0.0 && s <= diameter + 1e-9) => {
            return Err(refuse("stepover", "the stepover must be above 0 and at most the tool diameter"));
        }
        // Side passes only where the slot is wider than the tool; there a corner radius limits them.
        given if input.width.is_some_and(|w| w > diameter + 1e-9) => crate::area_stepover(&tool, given, 0.4)?,
        given => given.unwrap_or(0.4 * diameter),
    };
    if !(input.stock_to_leave.is_finite() && input.stock_to_leave >= 0.0) {
        return Err(refuse("stock_to_leave", "the stock to leave must be 0 mm or more"));
    }
    if !(input.ramp_angle.is_finite() && (0.0..=90.0).contains(&input.ramp_angle)) {
        return Err(refuse("ramp_angle", "the ramp angle must be between 0 and 90 degrees"));
    }
    let stepdown = match input.stepdown {
        None => None,
        Some(s) if s.is_finite() && s > 0.0 => Some(s),
        Some(_) => return Err(refuse("stepdown", "the stepdown must be above 0 mm")),
    };
    let feed = match input.flat.feed {
        None => 600.0,
        Some(f) if f.is_finite() && f > 0.0 => f,
        Some(_) => return Err(refuse("feed", "the feed must be above 0 mm/min")),
    };
    let rpm = match input.flat.spindle_rpm {
        None => 12000.0,
        Some(r) if r.is_finite() && r > 0.0 => r,
        Some(_) => return Err(refuse("spindle_rpm", "the spindle speed must be above 0 1/min")),
    };

    // The sketch, solved and lying flat (parallel to XY), as in `sketch_regions`.
    let (reply, frame, plane_z) = inspect_sketch(host, &input.sketch, zero)?;
    let (paths, used) = sketch_paths(&reply, &frame, &input.sketch, input.curves.as_deref())?;
    let highest = highest_point(host)? - input.zero_z;
    // "Tiefe bis" on the sketch plane itself: the plane is the floor, cut from the part's top.
    let default_top = input.flat.top_over(plane_z, highest, input.zero_z)?;
    input.flat.resolve_bottom(default_top, input.zero_z)?;
    let stepdown = stepdown.unwrap_or(input.flat.depth);

    // Heights: the cut runs from `top` down to `top - depth`; the tool travels above every body.
    let top = input.flat.top.unwrap_or(default_top);
    let bottom = top - input.flat.depth;
    let clearance = highest.max(top) + CLEARANCE_GAP;
    let retract = top + RETRACT_GAP;
    let heights = Heights { clearance, retract, top, bottom };
    let cut = Cut { heights, feeds: Feeds { cut: feed, plunge: feed / 3.0 }, stepdown };
    let params = SlotParams {
        width: input.width,
        stepover,
        stock_to_leave: input.stock_to_leave,
        tolerance: TOLERANCE,
        ramp_angle: input.ramp_angle.to_radians(),
    };
    let path = slot(&paths, &tool, &params, &cut)?;
    let name = format!("{} slot", input.sketch);
    let job = Job { name, tool, spindle_rpm: rpm, coolant: input.flat.coolant, post: &input.flat.post, canned_cycles: None, work_offset: None };
    let mut planned = plan_one(job, path, &heights)?;
    planned.extra.insert("paths".into(), json!(paths.len()));
    planned.extra.insert("curves".into(), json!(used));
    Ok(planned)
}

/// Runs `sketch.inspect` for `sketch` and checks the reply solved and its plane flat (±Z).
/// Returns the reply, the frame from the sketch's plane to work XY, and the plane's height in
/// work Z. Shared with `edge.rs`.
pub(crate) fn inspect_sketch(host: &mut dyn Host, sketch: &str, zero: [f64; 3]) -> Result<(SketchReply, Frame, f64), EntryError> {
    let reply: SketchReply = host_reply("sketch.inspect", host.run("sketch.inspect", json!({"sketch": sketch}))?)?;
    if reply.status.as_deref().is_some_and(|s| s != "solved") {
        return Err(refuse("sketch", format!("`{sketch}` is not solved; solve it first")));
    }
    let p = &reply.plane;
    let normal = [
        p.x_dir[1] * p.y_dir[2] - p.x_dir[2] * p.y_dir[1],
        p.x_dir[2] * p.y_dir[0] - p.x_dir[0] * p.y_dir[2],
        p.x_dir[0] * p.y_dir[1] - p.x_dir[1] * p.y_dir[0],
    ];
    if !normal.iter().chain(&p.origin).all(|v| v.is_finite()) || normal[2].abs() < 1.0 - AXIS_TOL {
        return Err(refuse("sketch", format!("`{sketch}` does not lie flat (parallel to XY); FCam cuts along Z")));
    }
    let frame = Frame { origin: p.origin, x: p.x_dir, y: p.y_dir, hand: normal[2].signum(), zero: [zero[0], zero[1]] };
    let plane_z = p.origin[2] - zero[2];
    Ok((reply, frame, plane_z))
}

/// The chosen curves of `reply` — the ids listed in `curves` (`"c1, c4"`), or every
/// non-construction line, arc and circle when it is empty — chained end to end into open paths
/// in work XY, with the ids used, in order. Shared with `edge.rs`.
pub(crate) fn sketch_paths(
    reply: &SketchReply,
    frame: &Frame,
    sketch: &str,
    curves: Option<&str>,
) -> Result<(Vec<OpenPath>, Vec<String>), EntryError> {
    let by_id: BTreeMap<&str, &Value> = reply.curves.iter().filter_map(|c| Some((c.get("id")?.as_str()?, c))).collect();
    let chosen: Vec<String> = match curves.map(str::trim).filter(|s| !s.is_empty()) {
        None => reply
            .curves
            .iter()
            .filter(|c| {
                !c.get("construction").and_then(Value::as_bool).unwrap_or(false)
                    && matches!(c.get("type").and_then(Value::as_str), Some("line") | Some("arc") | Some("circle"))
            })
            .filter_map(|c| c.get("id")?.as_str().map(str::to_owned))
            .collect(),
        Some(list) => {
            let mut ids = Vec::new();
            for part in list.split([',', ' ', ';']).filter(|s| !s.is_empty()) {
                if !by_id.contains_key(part) {
                    return Err(refuse("curves", format!("`{sketch}` has no curve `{part}`")));
                }
                if !ids.iter().any(|id: &String| id == part) {
                    ids.push(part.to_owned());
                }
            }
            ids
        }
    };
    if chosen.is_empty() {
        return Err(refuse("curves", format!("`{sketch}` has no line, arc or circle to run along")));
    }
    if chosen.len() > MAX_CURVES {
        return Err(refuse("curves", format!("at most {MAX_CURVES} curves, there are {}", chosen.len())));
    }
    let mut rest: Vec<(String, Seg2)> = Vec::with_capacity(chosen.len());
    for id in &chosen {
        let curve = by_id.get(id.as_str()).ok_or_else(|| refuse("curves", format!("`{sketch}` has no curve `{id}`")))?;
        let kind = curve.get("type").and_then(Value::as_str).unwrap_or("?");
        if !matches!(kind, "line" | "arc" | "circle") {
            return Err(refuse("curves", format!("curve `{id}` is a {kind}; FCam runs along lines, arcs and circles only")));
        }
        rest.push((id.clone(), frame.seg(segment(curve, id)?)));
    }
    chain(rest)
}

/// Chains `rest` end to end into open paths: curves that touch only at their ends form one
/// path, curves that don't touch form separate paths. A chain may close into a loop. Three
/// curves meeting at one point are a branch, which FCam cannot chain, and refused.
pub(crate) fn chain(mut rest: Vec<(String, Seg2)>) -> Result<(Vec<OpenPath>, Vec<String>), EntryError> {
    let mut paths = Vec::new();
    let mut used = Vec::new();
    while !rest.is_empty() {
        let mut path = vec![rest.remove(0)];
        while let Some((_, last)) = path.last() {
            let end = ends(last).1;
            let at_end: Vec<usize> =
                rest.iter().enumerate().filter(|(_, (_, s))| near(ends(s).0, end) || near(ends(s).1, end)).map(|(i, _)| i).collect();
            if at_end.len() > 1 {
                return Err(refuse(
                    "curves",
                    format!("{} curves meet at ({}, {}); FCam cannot chain a branch", at_end.len() + 1, mm(end.x), mm(end.y)),
                ));
            }
            if let Some(i) = at_end.first().copied() {
                let (id, s) = rest.remove(i);
                let s = if near(ends(&s).0, end) { set_start(s, end) } else { set_start(reversed(s), end) };
                path.push((id, s));
                continue;
            }
            let Some((_, first)) = path.first() else { break };
            let start = ends(first).0;
            let at_start: Vec<usize> =
                rest.iter().enumerate().filter(|(_, (_, s))| near(ends(s).0, start) || near(ends(s).1, start)).map(|(i, _)| i).collect();
            if at_start.len() > 1 {
                return Err(refuse(
                    "curves",
                    format!("{} curves meet at ({}, {}); FCam cannot chain a branch", at_start.len() + 1, mm(start.x), mm(start.y)),
                ));
            }
            if let Some(i) = at_start.first().copied() {
                let (id, s) = rest.remove(i);
                let s = if near(ends(&s).1, start) { set_end(s, start) } else { set_end(reversed(s), start) };
                path.insert(0, (id, s));
                continue;
            }
            break;
        }
        used.extend(path.iter().map(|(id, _)| id.clone()));
        paths.push(OpenPath { segs: path.into_iter().map(|(_, s)| s).collect() });
    }
    Ok((paths, used))
}

/// `s` starting exactly at `p` (a line's `a`, an arc's start angle moved onto `p`).
fn set_start(s: Seg2, p: Vec2) -> Seg2 {
    match s {
        Seg2::Line { b, .. } => Seg2::Line { a: p, b },
        Seg2::Arc { center, radius, start, sweep } => {
            let d = wrap((p.y - center.y).atan2(p.x - center.x) - start);
            Seg2::Arc { center, radius, start: start + d, sweep: sweep - d }
        }
        other => other,
    }
}

/// `s` ending exactly at `p` (a line's `b`, an arc's sweep grown onto `p`).
fn set_end(s: Seg2, p: Vec2) -> Seg2 {
    match s {
        Seg2::Line { a, .. } => Seg2::Line { a, b: p },
        Seg2::Arc { center, radius, start, sweep } => {
            let d = wrap((p.y - center.y).atan2(p.x - center.x) - (start + sweep));
            Seg2::Arc { center, radius, start, sweep: sweep + d }
        }
        other => other,
    }
}

/// `a` turned into (−π, π].
fn wrap(a: f64) -> f64 {
    let mut d = a.rem_euclid(TAU);
    if d > PI {
        d -= TAU;
    }
    d
}

/// A number rounded to µm, for messages.
pub(crate) fn mm(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    format!("{r}")
}

#[cfg(test)]
mod tests;
