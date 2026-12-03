//! `model-bore`: helical boring and thread milling of the round holes a body has.
//!
//! The holes are the ones [`crate::model`] finds from `model.faces` and `model.edges`, so every
//! centre and every top and bottom is exact. A hole is milled with a tool smaller than it: a
//! helix down and one turn at the bottom (`fcam_core::helical_bore`), a thread of its pitch
//! (`fcam_core::thread_mill`), or tapped with a rigid tapping cycle (`fcam_core::tap`). Work
//! coordinates are model coordinates less the work zero (`zero_x`, `zero_y`, `zero_z`); the tool
//! axis is Z.

use fcam_core::{
    Cut, CuttingData, Feeds, Heights, HelixParams, MATERIALS, Operation, Post, Program, Tapping, ThreadParams, Tool, ToolKind, helical_bore, tap,
    thread_mill,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use solidcore_record::Vec2;

use super::{EntryError, Host, Planned, linuxcnc, one, post_planned, refuse};
use crate::model::{self, Bore};

/// The keys `model-bore` takes: its own fields and the tool, feed, post and work-zero fields it
/// parses itself (it does not use [`super::Flat`]).
pub(crate) const BORE_KEYS: &[&str] = &[
    "body",
    "diameter",
    "at",
    "kind",
    "pitch",
    "climb",
    "thread_diameter",
    "left_hand",
    "stepdown",
    "breakthrough",
    "tool_number",
    "tool_diameter",
    "flute_length",
    "feed",
    "spindle_rpm",
    "coolant",
    "post",
    "zero_x",
    "zero_y",
    "zero_z",
];

/// Points or heights closer than this are the same (mm).
const SAME: f64 = 1e-5;
/// Holes this close in diameter are one size (mm).
const SIZE_TOL: f64 = 0.01;
/// Above the part's highest point, the height the tool travels at between holes (mm).
const CLEARANCE_GAP: f64 = 10.0;
/// Above a hole's top, where the tool starts cutting (mm).
const RETRACT_GAP: f64 = 2.0;
/// Fallback tap speed ceiling (1/min) when no material in [`MATERIALS`] gives a tap cutting data
/// (cannot happen with the current tables, which have an entry for every material): a
/// conservative 1000 1/min, below twice any current table speed for taps up to Ø20.
const FALLBACK_TAP_RPM_CEILING: u64 = 1000;

/// Whether the entry bores a plain hole, mills a thread into it, or taps it.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum BoreKind {
    Helix,
    Thread,
    Tap,
}

/// What every bore of one selection is machined with.
enum BoreOp {
    /// A helical bore: the rise per turn, else the stepdown.
    Helix { stepdown: f64, pitch: Option<f64> },
    /// A thread: its nominal diameter and pitch (mm).
    Thread { thread_diameter: f64, pitch: f64 },
    /// A tapped thread: its nominal diameter and pitch (mm).
    Tap { thread_diameter: f64, pitch: f64 },
}

fn one_mm() -> f64 {
    1.0
}

fn host_reply<T: DeserializeOwned>(command: &str, value: Value) -> Result<T, EntryError> {
    serde_json::from_value(value).map_err(|e| EntryError::host(command, format!("its reply was not what FCam reads: {e}")))
}

fn mm(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    format!("{r}")
}

/// `v` as a German number (comma decimals), for the tapping message.
fn de(v: f64) -> String {
    mm(v).replace('.', ",")
}

/// A whole number with a space as the thousands separator, for the tapping message.
fn group(n: u64) -> String {
    let s = n.to_string();
    if s.len() <= 3 { s } else { format!("{} {:03}", &s[..s.len() - 3], &s[s.len() - 3..]) }
}

/// A tap's spindle-speed ceiling (1/min): twice the highest starting speed any material in
/// [`MATERIALS`] gives a tap of this tool's diameter ([`CuttingData::starting`] and its
/// [`CuttingData::speeds`], as the plugin's `cutting.rs` does), or the fallback when no material
/// gives data.
fn tap_rpm_ceiling(tool: &Tool) -> Result<u64, EntryError> {
    let mut best = 0.0_f64;
    for material in MATERIALS {
        let Some(data) = CuttingData::starting(ToolKind::Tap, material, tool.diameter) else { continue };
        let speeds = data.speeds(tool, None)?;
        best = best.max(speeds.spindle_rpm);
    }
    Ok(if best > 0.0 { (best * 2.0).round() as u64 } else { FALLBACK_TAP_RPM_CEILING })
}

fn notes(skipped: &[String]) -> String {
    if skipped.is_empty() { String::new() } else { format!(" ({})", skipped.join("; ")) }
}

/// The hole sizes and how many holes each has, smallest first.
fn sizes(bores: &[Bore]) -> Vec<(f64, usize)> {
    let mut sizes: Vec<(f64, usize)> = Vec::new();
    for b in bores {
        match sizes.iter_mut().find(|(d, _)| (d - b.diameter).abs() <= SIZE_TOL) {
            Some((_, n)) => *n += 1,
            None => sizes.push((b.diameter, 1)),
        }
    }
    sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
    sizes
}

/// The diameter of the holes to machine: the one asked for, or the body's only one.
fn selected_diameter(input: &BoreInput, bores: &[Bore]) -> Result<f64, EntryError> {
    match input.diameter {
        Some(d) if d.is_finite() && d > 0.0 => Ok(d),
        Some(_) => Err(refuse("diameter", "the diameter must be above 0 mm")),
        None => {
            let sizes = sizes(bores);
            match sizes.as_slice() {
                [(d, _)] => Ok(*d),
                _ => {
                    let list: Vec<String> = sizes.iter().map(|(d, n)| format!("Ø{} ({n})", mm(*d))).collect();
                    Err(refuse(
                        "diameter",
                        format!(
                            "`{}` has holes of {} sizes, {}: give `diameter` to machine one size with one tool",
                            input.body,
                            list.len(),
                            list.join(", ")
                        ),
                    ))
                }
            }
        }
    }
}

/// The thread's nominal diameter and pitch, checked, and the model hole checked against the
/// thread's ISO metric core hole (`thread_diameter - 1.0825 * pitch`): a hole more than 0.2 mm
/// off that, or larger than the nominal diameter, is refused on `thread_diameter`.
fn thread_spec(input: &BoreInput, hole: f64) -> Result<(f64, f64), EntryError> {
    let pitch = match input.pitch {
        Some(p) if p.is_finite() && (0.05..=20.0).contains(&p) => p,
        Some(_) => return Err(refuse("pitch", "a thread pitch is from 0.05 to 20 mm")),
        None => return Err(refuse("pitch", "a thread needs its pitch in mm, for example 1.5")),
    };
    let thread_diameter = match input.thread_diameter {
        Some(d) if d.is_finite() && d > 0.0 && d <= 2000.0 => d,
        Some(_) => return Err(refuse("thread_diameter", "the thread diameter is above 0 and at most 2000 mm")),
        None => return Err(refuse("thread_diameter", "a thread needs its nominal diameter in mm, for example 10")),
    };
    let core = thread_diameter - 1.0825 * pitch;
    if hole > thread_diameter + 1e-6 || (hole - core).abs() > 0.2 + 1e-9 {
        return Err(refuse(
            "thread_diameter",
            format!(
                "the model hole Ø{} does not fit the M{}×{} thread, whose core hole is Ø{} (within 0.2 mm); drill the core hole first",
                mm(hole),
                mm(thread_diameter),
                mm(pitch),
                mm(core)
            ),
        ));
    }
    Ok((thread_diameter, pitch))
}

/// `model-bore`: helical boring or thread milling of one size of a body's holes, found in the model.
pub(crate) fn model_bore(host: &mut dyn Host, input: BoreInput) -> Result<Value, EntryError> {
    post_planned(model_bore_plan(host, input)?)
}

/// [`model_bore`] before posting: the program and the entry's own result fields.
pub(crate) fn model_bore_plan(host: &mut dyn Host, input: BoreInput) -> Result<Planned, EntryError> {
    let zero = [input.zero_x, input.zero_y, input.zero_z];
    if zero.iter().any(|v| !v.is_finite()) {
        return Err(refuse("zero_x", "the work zero must be three finite numbers"));
    }
    if !(input.breakthrough.is_finite() && input.breakthrough >= 0.0) {
        return Err(refuse("breakthrough", "the breakthrough must be 0 mm or more"));
    }
    let body = json!({"body": input.body});
    let faces: model::FaceList = host_reply("model.faces", host.run("model.faces", body.clone())?)?;
    let edges: model::EdgeList = host_reply("model.edges", host.run("model.edges", body)?)?;
    let part_top = model::highest_point(host)?;

    let (all, skipped) = model::bores(&faces.faces, &edges.edges);
    if all.is_empty() {
        return Err(refuse("body", format!("`{}` has no hole FCam can machine from above{}", input.body, notes(&skipped))));
    }
    let points = model::positions(input.at.as_deref())?;
    let candidates = model::selected_holes(&all, points.as_deref())?;
    let diameter = selected_diameter(&input, &candidates)?;
    let chosen: Vec<&Bore> = candidates.iter().filter(|b| (b.diameter - diameter).abs() <= SIZE_TOL).collect();
    if chosen.is_empty() {
        let list: Vec<String> = sizes(&candidates).iter().map(|(d, n)| format!("Ø{} ({n})", mm(*d))).collect();
        let place = if points.is_some() { " at the listed positions" } else { "" };
        return Err(refuse("diameter", format!("`{}` has no Ø{} hole{place}; it has {}", input.body, mm(diameter), list.join(", "))));
    }

    // The kind's own checks and settings. The other kind's fields are ignored, because the dialog
    // sends the defaults of both.
    let (op, climb) = match input.kind.unwrap_or(BoreKind::Helix) {
        BoreKind::Helix => {
            if !(input.tool_diameter < diameter - 1e-6) {
                return Err(refuse(
                    "tool_diameter",
                    format!(
                        "the tool Ø{} must be smaller than the hole Ø{}; use a smaller tool or bore a bigger hole",
                        mm(input.tool_diameter),
                        mm(diameter)
                    ),
                ));
            }
            if diameter > 2.0 * input.tool_diameter + 1e-6 {
                return Err(refuse(
                    "tool_diameter",
                    format!(
                        "the hole Ø{} is more than twice the tool Ø{}; a wider hole would leave a core standing, so pocket it or use a bigger tool",
                        mm(diameter),
                        mm(input.tool_diameter)
                    ),
                ));
            }
            let stepdown = match input.stepdown {
                Some(s) if s.is_finite() && s > 0.0 && s <= 1000.0 => s,
                Some(_) => return Err(refuse("stepdown", "the stepdown is above 0 and at most 1000 mm")),
                None => input.tool_diameter,
            };
            let pitch = match input.pitch {
                Some(p) if p.is_finite() && p > 0.0 && p <= 1000.0 => Some(p),
                Some(_) => return Err(refuse("pitch", "the helix's rise per turn is above 0 and at most 1000 mm")),
                None => None,
            };
            (BoreOp::Helix { stepdown, pitch }, input.climb)
        }
        BoreKind::Thread => {
            let (thread_diameter, pitch) = thread_spec(&input, diameter)?;
            // ISO metric minor diameter: the core hole the thread mill has to fit in.
            let core = thread_diameter - 1.0825 * pitch;
            if !(input.tool_diameter < core - 1e-6) {
                return Err(refuse(
                    "tool_diameter",
                    format!(
                        "the thread mill Ø{} does not fit the M{}×{} core hole, which is Ø{} at most; use a smaller mill",
                        mm(input.tool_diameter),
                        mm(thread_diameter),
                        mm(pitch),
                        mm(core)
                    ),
                ));
            }
            (BoreOp::Thread { thread_diameter, pitch }, true)
        }
        BoreKind::Tap => {
            let (thread_diameter, pitch) = thread_spec(&input, diameter)?;
            // A post without a rigid tapping cycle cannot tap: refuse with the field to change.
            let post = Post::builtin(&input.post)
                .ok_or_else(|| refuse("post", format!("no post `{}`; the posts are {}", input.post, Post::BUILTIN.join(", "))))?;
            if post.tapping == Tapping::None {
                return Err(refuse("post", format!("post `{}` has no rigid tapping cycle, so it cannot tap", input.post)));
            }
            (BoreOp::Tap { thread_diameter, pitch }, true)
        }
    };
    let stepdown = match &op {
        BoreOp::Helix { stepdown, .. } => *stepdown,
        BoreOp::Thread { pitch, .. } | BoreOp::Tap { pitch, .. } => *pitch,
    };

    // Work coordinates; a through hole is machined `breakthrough` past its bottom.
    let work_bottom = |b: &Bore| b.bottom - zero[2] - if b.through { input.breakthrough } else { 0.0 };
    let deepest = chosen.iter().map(|b| (b.top - zero[2]) - work_bottom(b)).fold(0.0, f64::max);
    let flute_length = input.flute_length.unwrap_or((deepest + 5.0).ceil());
    let tool = match &op {
        BoreOp::Helix { .. } => Tool::new(input.tool_number, ToolKind::FlatEndmill, input.tool_diameter, flute_length),
        BoreOp::Thread { pitch, .. } => {
            let mut tool = Tool::new(input.tool_number, ToolKind::ThreadMill, input.tool_diameter, flute_length);
            tool.pitch = Some(*pitch);
            tool
        }
        BoreOp::Tap { pitch, .. } => {
            let mut tool = Tool::new(input.tool_number, ToolKind::Tap, input.tool_diameter, flute_length);
            tool.pitch = Some(*pitch);
            tool
        }
    };
    tool.validate()?;

    let feed = input.feed.unwrap_or(600.0);
    let rpm = input.spindle_rpm.unwrap_or(12000.0);
    // A tap never runs at a milling speed: its feed is rpm × pitch, so cap the spindle speed at
    // twice the highest starting speed the cutting tables give a tap of this tool's diameter.
    if let BoreOp::Tap { thread_diameter, pitch } = &op {
        let ceiling = tap_rpm_ceiling(&tool)?;
        if rpm > ceiling as f64 + 1e-9 {
            return Err(refuse(
                "spindle_rpm",
                format!(
                    "Gewindeschneiden M{}x{}: höchstens {} 1/min; trag die Drehzahl des Gewindebohrers ein",
                    de(*thread_diameter),
                    de(*pitch),
                    group(ceiling)
                ),
            ));
        }
    }
    let clearance = chosen.iter().map(|b| b.top).fold(part_top, f64::max) - zero[2] + CLEARANCE_GAP;

    // One operation per pair of heights, in the order the holes are first met.
    let mut groups: Vec<((f64, f64), Vec<Vec2>)> = Vec::new();
    for b in &chosen {
        let key = (b.top - zero[2], work_bottom(b));
        let at = Vec2 { x: b.x - zero[0], y: b.y - zero[1] };
        match groups.iter_mut().find(|(k, _)| (k.0 - key.0).abs() < SAME && (k.1 - key.1).abs() < SAME) {
            Some((_, points)) => points.push(at),
            None => groups.push((key, vec![at])),
        }
    }
    let mut operations = Vec::with_capacity(groups.len());
    for ((top, bottom), points) in &groups {
        let heights = Heights { clearance, retract: top + RETRACT_GAP, top: *top, bottom: *bottom };
        let cut = Cut { heights, feeds: Feeds { cut: feed, plunge: feed / 3.0 }, stepdown };
        let path = match &op {
            BoreOp::Helix { pitch, .. } => helical_bore(points, &tool, &HelixParams { diameter, climb, pitch: *pitch, outside: false }, &cut)?,
            BoreOp::Thread { thread_diameter, pitch } => thread_mill(
                points,
                &tool,
                &ThreadParams { diameter: *thread_diameter, pitch: *pitch, internal: true, left_hand: input.left_hand },
                &cut,
            )?,
            BoreOp::Tap { .. } => tap(points, &tool, &cut, rpm)?,
        };
        // G-code comments take neither `Ø` nor brackets.
        let one_group = groups.len() == 1;
        let name = match &op {
            BoreOp::Helix { .. } if one_group => format!("Helix D{}", mm(diameter)),
            BoreOp::Helix { .. } => format!("Helix D{} from Z{}", mm(diameter), mm(*top)),
            BoreOp::Thread { thread_diameter, pitch } if one_group => format!("Thread M{}x{}", mm(*thread_diameter), mm(*pitch)),
            BoreOp::Thread { thread_diameter, pitch } => format!("Thread M{}x{} from Z{}", mm(*thread_diameter), mm(*pitch), mm(*top)),
            BoreOp::Tap { thread_diameter, pitch } if one_group => format!("Tap M{}x{}", mm(*thread_diameter), mm(*pitch)),
            BoreOp::Tap { thread_diameter, pitch } => format!("Tap M{}x{} from Z{}", mm(*thread_diameter), mm(*pitch), mm(*top)),
        };
        operations.push(Operation { name, tool: tool.clone(), spindle_rpm: rpm, coolant: input.coolant, path });
    }
    let name = match &op {
        BoreOp::Helix { .. } => format!("{} bores D{}", input.body, mm(diameter)),
        BoreOp::Thread { thread_diameter, pitch } => format!("{} threads M{}x{}", input.body, mm(*thread_diameter), mm(*pitch)),
        BoreOp::Tap { thread_diameter, pitch } => format!("{} taps M{}x{}", input.body, mm(*thread_diameter), mm(*pitch)),
    };
    let program = Program { name, operations, work_offset: None, ..Default::default() };
    let mut extra = serde_json::Map::new();
    extra.insert(
        "holes".into(),
        chosen
            .iter()
            .map(|b| {
                json!({"face": b.face, "x": b.x - zero[0], "y": b.y - zero[1], "diameter": b.diameter,
                       "top": b.top - zero[2], "bottom": work_bottom(b), "through": b.through})
            })
            .collect(),
    );
    extra.insert("skipped".into(), json!(skipped));
    extra.insert("flute_length".into(), json!(flute_length));
    Ok(Planned { program, post: input.post, canned_cycles: None, extra })
}

/// The fields of `model-bore`: a body and one of its hole sizes, and the tool, feeds, work zero
/// and folder that every program entry of FCam takes through [`super::Flat`]'s names.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BoreInput {
    body: String,
    /// Only holes of this diameter (mm); needed when the body has holes of several sizes.
    diameter: Option<f64>,
    /// The holes to machine, as X, Y positions in model mm: `"50, 30; 50, -30"`. Empty or none:
    /// every hole of `diameter` (or the body's only size).
    at: Option<String>,
    /// `helix` (a plain bore, the default), `thread` (a milled thread) or `tap` (a tapped thread).
    #[serde(default)]
    kind: Option<BoreKind>,
    /// The rise per turn (mm): a thread's or tap's pitch (required there) or, for a helix, empty
    /// means the stepdown.
    pitch: Option<f64>,
    /// Helix only: climb milling (counter-clockwise in a hole).
    #[serde(default = "yes")]
    climb: bool,
    /// Thread and tap only: the thread's nominal (major) diameter (mm).
    thread_diameter: Option<f64>,
    /// Thread only: a left-hand thread.
    #[serde(default)]
    left_hand: bool,
    /// Helix only: most material taken per turn (mm); empty means the tool's diameter.
    stepdown: Option<f64>,
    /// How far a through hole goes past its underside (mm).
    #[serde(default = "one_mm")]
    breakthrough: f64,
    #[serde(default = "one")]
    tool_number: u32,
    tool_diameter: f64,
    /// The tool's flute length (mm); by default the deepest hole plus 5 mm.
    flute_length: Option<f64>,
    feed: Option<f64>,
    spindle_rpm: Option<f64>,
    #[serde(default)]
    coolant: bool,
    #[serde(default = "linuxcnc")]
    post: String,
    #[serde(default)]
    zero_x: f64,
    #[serde(default)]
    zero_y: f64,
    #[serde(default)]
    zero_z: f64,
}

fn yes() -> bool {
    true
}

#[cfg(test)]
mod tests;
