//! `model-face`: face the stock over one body's exact bounding box.
//!
//! The outline is the body's exact `bbox` from `document.inspect`, grown by `margin`. The cut
//! starts `stock_top` above the body's top and runs down to `depth` below it. The clearance is
//! above every body in the design, not only the one being faced, so a clamp or a boss cannot be
//! hit between lanes. Work coordinates are model coordinates less the work zero (`zero_x`,
//! `zero_y`, `zero_z`); the tool axis is Z.

use fcam_core::{Cut, FaceParams, FaceStrategy, Feeds, Heights, ToolKind, face};
use serde::Deserialize;
use serde_json::{Value, json};
use solidcore_record::Vec2;

use super::model::highest_point;
use super::{EntryError, Host, Job, Planned, linuxcnc, one, plan_one, post_planned, refuse};

/// Above the highest body, the height the tool travels at between lanes (mm).
const CLEARANCE_GAP: f64 = 10.0;
/// Above the start height, where each pass retracts (mm).
const RETRACT_GAP: f64 = 2.0;

#[derive(Deserialize)]
struct Inspected {
    #[serde(default)]
    bodies: Vec<InspectedBody>,
}

#[derive(Deserialize)]
struct InspectedBody {
    name: String,
    #[serde(default)]
    bbox: Option<BBox>,
}

#[derive(Clone, Deserialize)]
struct BBox {
    min: [f64; 3],
    max: [f64; 3],
}

fn host_reply<T: serde::de::DeserializeOwned>(command: &str, value: Value) -> Result<T, EntryError> {
    serde_json::from_value(value).map_err(|e| EntryError::host(command, format!("its reply was not what FCam reads: {e}")))
}

fn body_bbox(host: &mut dyn Host, name: &str) -> Result<BBox, EntryError> {
    let inspected: Inspected =
        host_reply("document.inspect", host.run("document.inspect", json!({"bodies": true, "measure": true, "timeline": false}))?)?;
    let body = inspected.bodies.iter().find(|b| b.name == name).ok_or_else(|| refuse("body", format!("there is no body `{name}`")))?;
    body.bbox.clone().ok_or_else(|| EntryError::host("document.inspect", format!("it gave no bounding box for `{name}`, so FCam can't face it")))
}

/// The keys `model-face` takes: its own fields and the tool, feed, post and work-zero fields it
/// parses itself (it does not use [`super::Flat`]). Claude wires this into `entry_keys`; until
/// then it is unused outside the tests.
pub(crate) const FACE_KEYS: &[&str] = &[
    "body",
    "stock_top",
    "depth",
    "margin",
    "tool_number",
    "tool_diameter",
    "flute_length",
    "corner_radius",
    "stepover",
    "overrun",
    "strategy",
    "direction",
    "angle",
    "stepdown",
    "feed",
    "spindle_rpm",
    "coolant",
    "post",
    "zero_x",
    "zero_y",
    "zero_z",
];

/// `model-face`: face the stock over `body` from `stock_top` above its top down to `depth` below.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FaceInput {
    /// The body whose top is faced, by name.
    body: String,
    /// How far above the body's top the stock starts (mm); default 1.
    #[serde(default = "one_mm")]
    stock_top: f64,
    /// How far below the body's top the face is finished (mm); default 0.
    #[serde(default)]
    depth: f64,
    /// How far the stock's outline reaches past the body's exact box (mm); default 0.
    #[serde(default)]
    margin: f64,
    #[serde(default = "one")]
    tool_number: u32,
    tool_diameter: f64,
    /// The real tool's flute length, filled for a job; a standalone entry sizes its preview tool.
    #[serde(default)]
    flute_length: Option<f64>,
    /// A corner-radius end mill's corner radius (mm); none for a flat end mill.
    #[serde(default)]
    corner_radius: Option<f64>,
    /// Distance between lanes (mm); default 70 % of the tool diameter, at most the flat of a
    /// corner-radius end mill.
    stepover: Option<f64>,
    /// How far the tool's edge clears the stock's edge (mm); default half the tool diameter.
    overrun: Option<f64>,
    /// How the passes lie: zigzag lanes (default), one-way lanes, or rings in or out.
    #[serde(default)]
    strategy: FaceStrategy,
    /// The lanes' direction: along X (default), along Y, or at `angle`.
    #[serde(default)]
    direction: Direction,
    /// The lanes' angle from +X (degrees, counter-clockwise), with `direction` `angle`.
    #[serde(default)]
    angle: f64,
    /// Depth of each pass (mm); default the tool diameter.
    stepdown: Option<f64>,
    #[serde(default)]
    feed: Option<f64>,
    #[serde(default)]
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

/// Which way facing lanes run.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    #[default]
    X,
    Y,
    Angle,
}

impl Direction {
    /// The lanes' angle from +X in radians, `degrees` for [`Direction::Angle`].
    fn radians(self, degrees: f64) -> Result<f64, EntryError> {
        match self {
            Direction::X => Ok(0.0),
            Direction::Y => Ok(std::f64::consts::FRAC_PI_2),
            Direction::Angle if degrees.is_finite() && degrees.abs() <= 360.0 => Ok(degrees.to_radians()),
            Direction::Angle => Err(refuse("angle", "must be a number of degrees from -360 to 360")),
        }
    }
}

fn one_mm() -> f64 {
    1.0
}

fn positive(field: &str, value: Option<f64>, fallback: f64) -> Result<f64, EntryError> {
    match value {
        None => Ok(fallback),
        Some(v) if v.is_finite() && v > 0.0 => Ok(v),
        Some(_) => Err(refuse(field, "must be a finite number above 0")),
    }
}

fn non_negative(field: &str, value: f64) -> Result<f64, EntryError> {
    if value.is_finite() && value >= 0.0 { Ok(value) } else { Err(refuse(field, "must be a finite number, 0 or more")) }
}

fn at_least_zero(field: &str, value: Option<f64>, fallback: f64) -> Result<f64, EntryError> {
    match value {
        None => Ok(fallback),
        Some(v) => non_negative(field, v),
    }
}

pub(crate) fn face_body(host: &mut dyn Host, input: FaceInput) -> Result<Value, EntryError> {
    post_planned(face_plan(host, input)?)
}

/// [`face_body`] before posting: the program and the entry's own result fields.
pub(crate) fn face_plan(host: &mut dyn Host, input: FaceInput) -> Result<Planned, EntryError> {
    if input.body.trim().is_empty() || input.body.len() > 128 {
        return Err(refuse("body", "the body needs 1 to 128 characters"));
    }
    let stock_top = non_negative("stock_top", input.stock_top)?;
    let depth = non_negative("depth", input.depth)?;
    let margin = non_negative("margin", input.margin)?;
    if !(input.tool_diameter.is_finite() && input.tool_diameter > 0.0) {
        return Err(refuse("tool_diameter", "the tool diameter must be above 0 mm"));
    }
    if [input.zero_x, input.zero_y, input.zero_z].iter().any(|v| !v.is_finite()) {
        return Err(refuse("zero_x", "the work zero must be three finite numbers"));
    }
    if !(stock_top + depth > 0.0) {
        return Err(refuse("stock_top", "the top must be above the finished face: give `stock_top` or `depth` above 0"));
    }
    // The flute length is the cut's height, known once the body is; the tool's kind and corner
    // radius are checked first.
    crate::milling_tool(input.tool_number, ToolKind::FlatEndmill, input.tool_diameter, input.flute_length.unwrap_or(1.0), input.corner_radius)?;
    let stepover = positive("stepover", input.stepover, 0.7 * input.tool_diameter)?;
    if stepover > input.tool_diameter {
        return Err(refuse("stepover", "must be at most the tool diameter"));
    }
    let overrun = at_least_zero("overrun", input.overrun, 0.5 * input.tool_diameter)?;
    let stepdown = positive("stepdown", input.stepdown, input.tool_diameter)?;
    let feed = positive("feed", input.feed, 600.0)?;
    let rpm = positive("spindle_rpm", input.spindle_rpm, 12000.0)?;

    let highest = highest_point(host)?;
    if !highest.is_finite() {
        return Err(EntryError::host("document.inspect", "it gave no body with a bounding box, so FCam can't tell how high to travel"));
    }
    let bbox = body_bbox(host, &input.body)?;
    if !bbox.min.iter().chain(&bbox.max).all(|v| v.is_finite()) {
        return Err(EntryError::host("document.inspect", format!("the box of `{}` is not finite", input.body)));
    }
    let body_top = bbox.max[2];
    let (top, bottom) = (body_top + stock_top - input.zero_z, body_top - depth - input.zero_z);
    if !(top > bottom) {
        return Err(refuse("stock_top", "the start height must be above the finished face"));
    }
    let (lo, hi) = (
        Vec2 { x: bbox.min[0] - margin - input.zero_x, y: bbox.min[1] - margin - input.zero_y },
        Vec2 { x: bbox.max[0] + margin - input.zero_x, y: bbox.max[1] + margin - input.zero_y },
    );
    if !(hi.x > lo.x && hi.y > lo.y) {
        return Err(refuse("body", format!("`{}` has no area to face in XY", input.body)));
    }
    let retract = top + RETRACT_GAP;
    let clearance = (highest - input.zero_z + CLEARANCE_GAP).max(retract + 8.0);
    let flute_length = input.flute_length.unwrap_or_else(|| (top - bottom).abs().max(1.0) + 5.0);
    let tool = crate::milling_tool(input.tool_number, ToolKind::FlatEndmill, input.tool_diameter, flute_length, input.corner_radius)?;
    let stepover = crate::area_stepover(&tool, input.stepover.map(|_| stepover), 0.7)?;
    let cut = Cut { heights: Heights { clearance, retract, top, bottom }, feeds: Feeds { cut: feed, plunge: feed / 3.0 }, stepdown };
    let params = FaceParams { stepover, overrun, angle: input.direction.radians(input.angle)?, strategy: input.strategy };
    let path = face(lo, hi, &tool, &params, &cut)?;
    let job = Job { name: "Face".into(), tool, spindle_rpm: rpm, coolant: input.coolant, post: &input.post, canned_cycles: None, work_offset: None };
    let mut planned = plan_one(job, path, &cut.heights)?;
    planned.extra.insert("body".into(), json!(input.body));
    planned.extra.insert("stock".into(), json!({"min": [lo.x, lo.y], "max": [hi.x, hi.y]}));
    planned.extra.insert("top".into(), json!(top));
    planned.extra.insert("bottom".into(), json!(bottom));
    planned.extra.insert("clearance".into(), json!(clearance));
    Ok(planned)
}

#[cfg(test)]
mod tests;
