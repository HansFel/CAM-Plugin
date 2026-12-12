//! `sketch-edge`: chamfer the closed profiles of a sketch, or engrave along its curves.
//!
//! `kind` `chamfer` (the default) runs a cone cutter (a chamfer or an engraving cutter) around
//! the chosen closed profiles: the tip runs `tip_offset` below where the chamfer meets the wall
//! and `width / tan(half angle)` below the top face, so the cone cuts a chamfer `width` wide on
//! the top face; the tool centre then runs on a contour offset by the cone's radius at the wall,
//! in one pass, outside or inside. The geometry is ported from the fork's `chamfer_path`
//! (see NOTICE.md).
//!
//! `kind` `engrave` runs an engraving cutter (V-bit) with its tip on the chosen curves at
//! `top - depth`: one pass of a slot as wide as the tool, as the fork's engrave does.
//!
//! The clearance is above every body in the design, not only above the sketch, so a boss or a
//! clamp cannot be hit between paths. Work coordinates are model coordinates less the work
//! zero (`zero_x`, `zero_y`, `zero_z`); the tool axis is Z.

use fcam_core::{ContourParams, Cut, Feeds, Heights, Side, SlotParams, Tool, ToolKind, contour, slot};
use serde::Deserialize;
use serde_json::{Value, json};

use super::model::{SketchInput, highest_point, sketch_regions};
use super::slot::{inspect_sketch, mm, sketch_paths};
use super::{EntryError, Flat, Host, Job, Planned, TOLERANCE, plan_one, post_planned, refuse};

/// Above the highest point of the design, the height the tool travels at (mm).
const CLEARANCE_GAP: f64 = 10.0;
/// Above the start height, where each pass retracts (mm).
const RETRACT_GAP: f64 = 2.0;
/// By default, how far the chamfer cutter's tip runs below where the chamfer meets the wall (mm).
const DEFAULT_TIP_OFFSET: f64 = 0.5;
/// Most chamfer width and tip offset (mm).
const MAX_CHAMFER: f64 = 1000.0;

/// The keys of [`EdgeInput`] besides [`Flat`]'s, for `flat_input`.
pub(crate) const EDGE_KEYS: &[&str] = &[
    "sketch",
    "kind",
    "profiles",
    "curves",
    "width",
    "tip_offset",
    "side",
    "max_width",
    "tip_angle",
    "tip_diameter",
    "tool_kind",
    "zero_x",
    "zero_y",
    "zero_z",
];

/// Which of the two ways `sketch-edge` cuts the sketch: a chamfer around its closed profiles, or
/// engraving along its curves.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum EdgeKind {
    Chamfer,
    Engrave,
}

/// `sketch-edge`: chamfer or engrave the sketch, by `kind` (by default a chamfer).
#[derive(Deserialize)]
pub(crate) struct EdgeInput {
    sketch: String,
    /// Chamfer the profiles or engrave along the curves; by default a chamfer.
    #[serde(default)]
    kind: Option<EdgeKind>,
    /// Chamfer only: which profiles, by index (`"0, 2"`); by default every one.
    profiles: Option<String>,
    /// Engrave only: which curves, by id (`"c1, c4"`); by default every non-construction line, arc and circle.
    curves: Option<String>,
    /// Chamfer only: the chamfer's width on the top face (mm).
    width: Option<f64>,
    /// Chamfer only: how far the tip runs below where the chamfer meets the wall (mm).
    tip_offset: Option<f64>,
    /// Chamfer only: outside or inside the profiles; by default outside.
    side: Option<Side>,
    /// Engrave only: refuse a depth whose cone is wider than this (mm).
    max_width: Option<f64>,
    /// The cutter's included tip angle (degrees); by default 90.
    tip_angle: Option<f64>,
    /// The cutter's tip diameter (mm); by default 0, a point.
    tip_diameter: Option<f64>,
    /// The cutter's kind; by default a chamfer cutter for a chamfer, an engraving cutter for engraving.
    tool_kind: Option<ToolKind>,
    #[serde(default)]
    zero_x: f64,
    #[serde(default)]
    zero_y: f64,
    #[serde(default)]
    zero_z: f64,
    #[serde(flatten)]
    flat: Flat,
}

/// `sketch-edge`: chamfer the chosen closed profiles of the sketch, or engrave along its
/// curves, by `kind` (by default a chamfer). The grouped entry ignores the other kind's fields.
pub(crate) fn sketch_edge(host: &mut dyn Host, input: EdgeInput) -> Result<Value, EntryError> {
    post_planned(sketch_edge_plan(host, input)?)
}

/// [`sketch_edge`] before posting.
pub(crate) fn sketch_edge_plan(host: &mut dyn Host, mut input: EdgeInput) -> Result<Planned, EntryError> {
    // "Start bei Fläche" and "Ende bei Fläche" are measured from the sketch plane (FCam 0.54).
    if input.flat.top_offset.is_some() || input.flat.bottom_plane || input.flat.plane_depth.is_some() {
        let zero = [input.zero_x, input.zero_y, input.zero_z];
        let (_, _, plane_z) = inspect_sketch(host, &input.sketch, zero)?;
        input.flat.on_plane(plane_z, input.zero_z)?;
    }
    // A top picked on the model is the top, for both kinds, as a typed one.
    input.flat.resolve_top(input.zero_z)?;
    match input.kind.unwrap_or(EdgeKind::Chamfer) {
        // A chamfer's depth comes from its width and the cone, so there is no bottom to pick.
        EdgeKind::Chamfer if input.flat.bottom_z.is_some() => {
            Err(refuse(crate::selection::DEPTH_AT, "„Boden bei“ gilt nur für die Gravur; eine Fase ergibt sich aus ihrer Breite"))
        }
        EdgeKind::Chamfer => chamfer_plan(host, &input),
        EdgeKind::Engrave => {
            // A picked bottom gives the depth below the top (by default the sketch plane).
            if input.flat.bottom_z.is_some() {
                let zero = [input.zero_x, input.zero_y, input.zero_z];
                let (_, _, plane_z) = inspect_sketch(host, &input.sketch, zero)?;
                input.flat.resolve_bottom(plane_z, input.zero_z)?;
            }
            engrave_plan(host, &input)
        }
    }
}

/// The checks both kinds share: the work zero, the top, the tool's sizes and its cone, the
/// cutter's kind for this `edge_kind`, and the feeds. Returns the tool, the cut feed and the
/// spindle speed.
fn common(input: &EdgeInput, edge_kind: EdgeKind) -> Result<(Tool, f64, f64), EntryError> {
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
    if input.flat.corner_radius.is_some() {
        return Err(refuse("corner_radius", "Fase und Gravur schneiden mit einem Fasen- oder Gravierstichel, ohne Eckradius"));
    }
    if !(input.flat.flute_length.is_finite() && input.flat.flute_length > 0.0) {
        return Err(refuse("flute_length", "the flute length must be above 0 mm"));
    }
    let tip_angle = match input.tip_angle {
        None => 90.0,
        Some(a) if a.is_finite() && (1.0..=179.0).contains(&a) => a,
        Some(_) => return Err(refuse("tip_angle", "the tip angle must be between 1 and 179 degrees")),
    };
    let tip_diameter = match input.tip_diameter {
        None => None,
        Some(d) if d.is_finite() && d >= 0.0 && d < diameter => Some(d),
        Some(_) => return Err(refuse("tip_diameter", "the tip diameter must be 0 or more and below the tool diameter")),
    };
    let kind = match input.tool_kind {
        None => match edge_kind {
            EdgeKind::Chamfer => ToolKind::Chamfer,
            EdgeKind::Engrave => ToolKind::VBit,
        },
        Some(k) => {
            let ok = match edge_kind {
                EdgeKind::Chamfer => matches!(k, ToolKind::Chamfer | ToolKind::VBit),
                EdgeKind::Engrave => k == ToolKind::VBit,
            };
            if !ok {
                let why = match edge_kind {
                    EdgeKind::Chamfer => "a chamfer needs a chamfer cutter (chamfer) or an engraving cutter (v_bit)",
                    EdgeKind::Engrave => "engraving needs an engraving cutter (v_bit)",
                };
                return Err(refuse("tool_kind", why));
            }
            k
        }
    };
    let mut tool = Tool::new(input.flat.tool_number, kind, diameter, input.flat.flute_length);
    tool.tip_angle = Some(tip_angle);
    tool.tip_diameter = tip_diameter;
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
    Ok((tool, feed, rpm))
}

/// The heights of one cut: the clearance above every body of the design and above `top`, the
/// retract 2 mm above `top`, from `top` down to `bottom`.
fn cut_heights(host: &mut dyn Host, top: f64, bottom: f64, zero_z: f64) -> Result<Heights, EntryError> {
    let highest = highest_point(host)? - zero_z;
    let clearance = highest.max(top) + CLEARANCE_GAP;
    let retract = top + RETRACT_GAP;
    Ok(Heights { clearance, retract, top, bottom })
}

/// `chamfer`: a chamfer `width` wide on the top face around the chosen profiles, cut in one pass
/// by the cone cutter, whose tip runs `width / tan(half angle) + tip_offset` below the top.
fn chamfer_plan(host: &mut dyn Host, input: &EdgeInput) -> Result<Planned, EntryError> {
    let (tool, feed, rpm) = common(input, EdgeKind::Chamfer)?;
    let width = match input.width {
        None => return Err(refuse("width", "a chamfer needs its width on the top face (mm)")),
        Some(w) if w.is_finite() && w > 0.0 && w <= MAX_CHAMFER => w,
        Some(_) => return Err(refuse("width", "a chamfer is wider than 0 mm")),
    };
    let tip_offset = match input.tip_offset {
        None => DEFAULT_TIP_OFFSET,
        Some(o) if o.is_finite() && (0.0..=MAX_CHAMFER).contains(&o) => o,
        Some(_) => return Err(refuse("tip_offset", "the tip offset must be 0 mm or more")),
    };
    let side = input.side.unwrap_or(Side::Outside);
    if side == Side::On {
        return Err(refuse("side", "a chamfer runs outside or inside the profiles, not on them"));
    }
    // The cone's half angle from the included tip angle; its slope.
    let tan = match tool.half_angle().map(f64::tan) {
        Some(t) if t.is_finite() && t > 1e-3 => t,
        _ => return Err(refuse("tip_angle", "the cutter's tip angle is too small to chamfer")),
    };
    // The cone's radius where it meets the wall: the centre runs that far off the wall.
    let contact = tool.tip_radius() + tip_offset * tan;
    if contact < 0.01 {
        return Err(refuse("tip_offset", "a pointed cutter needs a tip offset, so its point does not run on the wall"));
    }
    if contact + width > tool.radius() + 1e-9 {
        return Err(refuse("width", "the chamfer is wider than the cutter's cone reaches: use a larger cutter or a smaller chamfer"));
    }
    let depth = width / tan + tip_offset;
    if depth > tool.flute_length + 1e-9 {
        return Err(refuse("flute_length", "the chamfer goes deeper than the cutter's cone"));
    }

    // The chosen profiles as regions in work XY, and the sketch plane's height in work Z.
    let sketch_input: SketchInput = crate::input(json!({
        "sketch": input.sketch.as_str(),
        "profiles": input.profiles.as_deref(),
        "tool_diameter": input.flat.tool_diameter,
        "depth": 1.0,
        "zero_x": input.zero_x,
        "zero_y": input.zero_y,
        "zero_z": input.zero_z,
    }))?;
    let (regions, used, plane_z) = sketch_regions(host, &sketch_input)?;

    let top = input.flat.top.unwrap_or(plane_z);
    let bottom = top - depth;
    let heights = cut_heights(host, top, bottom, input.zero_z)?;
    let cut = Cut { heights, feeds: Feeds { cut: feed, plunge: feed / 3.0 }, stepdown: depth };
    // The contour code offsets by the tool's radius: give it a flat tool as wide as the cone is
    // where it meets the wall, so the centre runs `contact` off the wall.
    let contact_tool = Tool::new(input.flat.tool_number, ToolKind::FlatEndmill, 2.0 * contact, tool.flute_length);
    let params = ContourParams { side, climb: true, stock_to_leave: 0.0, tolerance: TOLERANCE, ramp_angle: 0.0, dogbone: false };
    let path = contour(&regions, &contact_tool, &params, &cut)?;
    let name = format!("{} chamfer", input.sketch);
    let job = Job { name, tool, spindle_rpm: rpm, coolant: input.flat.coolant, post: &input.flat.post, canned_cycles: None, work_offset: None };
    let mut planned = plan_one(job, path, &heights)?;
    planned.extra.insert("profiles".into(), json!(used));
    planned.extra.insert("depth".into(), json!(depth));
    Ok(planned)
}

/// `engrave`: the engraving cutter's tip on the chosen curves at `top - depth`: one pass of a
/// slot as wide as the tool, as the fork's engrave does.
fn engrave_plan(host: &mut dyn Host, input: &EdgeInput) -> Result<Planned, EntryError> {
    let (tool, feed, rpm) = common(input, EdgeKind::Engrave)?;
    let depth = input.flat.depth;
    if !(depth.is_finite() && depth > 0.0) {
        return Err(refuse("depth", "the depth must be above 0 mm"));
    }
    if let Some(max_width) = input.max_width {
        if !(max_width.is_finite() && max_width > 0.0) {
            return Err(refuse("max_width", "the max width must be above 0 mm"));
        }
        let tan = tool.half_angle().map(f64::tan).unwrap_or(0.0);
        let cone = 2.0 * (tool.tip_radius() + depth * tan);
        if cone > max_width + 1e-9 {
            return Err(refuse(
                "depth",
                format!("the cutter's cone is {} mm wide at this depth, wider than max_width ({} mm)", mm(cone), mm(max_width)),
            ));
        }
    }
    let zero = [input.zero_x, input.zero_y, input.zero_z];
    let (reply, frame, plane_z) = inspect_sketch(host, &input.sketch, zero)?;
    let (paths, used) = sketch_paths(&reply, &frame, &input.sketch, input.curves.as_deref())?;
    let top = input.flat.top.unwrap_or(plane_z);
    let bottom = top - depth;
    let heights = cut_heights(host, top, bottom, input.zero_z)?;
    let cut = Cut { heights, feeds: Feeds { cut: feed, plunge: feed / 3.0 }, stepdown: depth };
    let params = SlotParams { width: None, stepover: tool.diameter, stock_to_leave: 0.0, tolerance: TOLERANCE, ramp_angle: 0.0 };
    let path = slot(&paths, &tool, &params, &cut)?;
    let name = format!("{} engrave", input.sketch);
    let job = Job { name, tool, spindle_rpm: rpm, coolant: input.flat.coolant, post: &input.flat.post, canned_cycles: None, work_offset: None };
    let mut planned = plan_one(job, path, &heights)?;
    planned.extra.insert("paths".into(), json!(paths.len()));
    planned.extra.insert("curves".into(), json!(used));
    Ok(planned)
}

#[cfg(test)]
mod tests;
