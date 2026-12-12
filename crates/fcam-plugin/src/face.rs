//! `model-face`: face the stock over one body's exact bounding box, or only picked faces.
//!
//! With `faces` (level faces picked on the model) only those are faced, by
//! [`fcam_core::face_area`], the faces at one height together and the heights from the highest
//! down, each `stock_top` above to `depth` below its own faces: the tool runs past an edge where the part drops away there, stays
//! inside where a wall rises beside the face, and keeps clear of the part's higher material and
//! of every other body standing above the face (`keep_clear` from those, 1 mm by default),
//! shortening its overrun there; the reply names those places (`shortened`, `warnings`).
//! `finish_edges` adds one round along the outline. Clamps that are not modelled as bodies
//! are unknown to FCam.
//!
//! The outline is the body's exact `bbox` from `document.inspect`, grown by `margin`. The cut
//! starts `stock_top` above the body's top and runs down to `depth` below it. The clearance is
//! above every body in the design, not only the one being faced, so a clamp or a boss cannot be
//! hit between lanes. Work coordinates are model coordinates less the work zero (`zero_x`,
//! `zero_y`, `zero_z`); the tool axis is Z.

use fcam_core::{Cut, FaceArea, FaceParams, FaceStrategy, Feeds, Heights, Island, Keepout, ToolKind, Toolpath, face, face_area};
use serde::Deserialize;
use serde_json::{Value, json};
use solidcore_record::{Loop2, Region2, Seg2, Vec2};

use super::edges::{FaceNames, face_outlines};
use super::model::highest_point;
use super::{EntryError, Host, Job, Planned, linuxcnc, one, plan_one, post_planned, refuse};

/// Above the highest body, the height the tool travels at between lanes (mm).
const CLEARANCE_GAP: f64 = 10.0;
/// Above the start height, where each pass retracts (mm).
const RETRACT_GAP: f64 = 2.0;
/// Room the tool keeps from other bodies above picked faces, by default (mm).
const KEEP_CLEAR: f64 = 1.0;
/// A body reaching this little above the faces does not stand above them (mm).
const ABOVE: f64 = 0.001;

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
pub(crate) struct BBox {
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
    "faces",
    "finish_edges",
    "keep_clear",
    "stock_top",
    "depth",
    "top",
    "top_z",
    "top_offset",
    "bottom_z",
    "bottom_plane",
    "depth_from_top",
    "stock_area",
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
    /// Planar faces of `body` (names from `model.faces`), all at one height: only they are
    /// faced, not the body's box.
    #[serde(default)]
    faces: Option<FaceNames>,
    /// With `faces`: one round along their outline after the passes, the tool inside it.
    #[serde(default)]
    finish_edges: bool,
    /// With `faces`: room between the tool and other bodies above the faces (mm); default 1.
    #[serde(default)]
    keep_clear: Option<f64>,
    /// How far above the body's top the stock starts (mm); default 1.
    #[serde(default = "one_mm")]
    stock_top: f64,
    /// How far below the body's top the face is finished (mm); default 0. With `depth_from_top`:
    /// how far below the start.
    #[serde(default)]
    depth: f64,
    /// The start as work Z ("Start bei Z-Wert", FCam 0.54); wins over `stock_top`.
    #[serde(default)]
    top: Option<f64>,
    /// The start as model Z in the setup's frame (stock or body top, or picked); wins over `top`.
    #[serde(default)]
    top_z: Option<f64>,
    /// The start this far above each face ("Start bei Fläche"); wins over `stock_top`.
    #[serde(default)]
    top_offset: Option<f64>,
    /// The finished face as model Z in the setup's frame ("Ende bei angeklickt").
    #[serde(default)]
    bottom_z: Option<f64>,
    /// The faces are finished at their own height ("Ende bei Fläche").
    #[serde(default)]
    bottom_plane: bool,
    /// `depth` is below the start, not below the face ("Ende bei Tiefe ab Start").
    #[serde(default)]
    depth_from_top: bool,
    /// The setup's stock in XY, `[x_min, y_min, x_max, y_max]` in model coordinates of the turned
    /// frame ("Start bei Rohteil-Oberkante", FCam 0.54.1): the whole stock is faced down to each
    /// height, around what of the part stands higher, not only the faces' outline.
    #[serde(default)]
    stock_area: Option<[f64; 4]>,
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

/// Where facing starts and ends over a face at work Z `face`: `above` it and `below` it, unless the
/// start (`top`) or the finish (`bottom`) is given as work Z, or `below` counts from the start.
#[derive(Clone, Copy)]
struct Level {
    above: f64,
    below: f64,
    top: Option<f64>,
    bottom: Option<f64>,
    from_top: bool,
}

impl Level {
    /// The start and the finished height over a face at work Z `face`; the start must be higher.
    fn at(&self, face: f64) -> Result<(f64, f64), EntryError> {
        let top = self.top.unwrap_or(face + self.above);
        let bottom = match (self.bottom, self.from_top) {
            (Some(bottom), _) => bottom,
            (None, true) => top - self.below,
            (None, false) => face - self.below,
        };
        if !(top.is_finite() && bottom.is_finite() && top > bottom + 1e-9) {
            return Err(refuse(
                "start",
                format!(
                    "der Start Z {} liegt nicht über dem Ende Z {}; einen höheren Start oder ein tieferes Ende wählen",
                    crate::job::mm(top),
                    crate::job::mm(bottom)
                ),
            ));
        }
        Ok((top, bottom))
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
    let stock_top = match input.top_offset {
        Some(offset) if offset.is_finite() => offset,
        Some(_) => return Err(refuse("start_offset", "der Versatz ist eine endliche Zahl")),
        None => non_negative("stock_top", input.stock_top)?,
    };
    let depth = if input.bottom_plane { 0.0 } else { non_negative("depth", input.depth)? };
    let level = Level {
        above: stock_top,
        below: depth,
        top: match (input.top_z, input.top) {
            (Some(z), _) => Some(z - input.zero_z),
            (None, top) => top,
        },
        bottom: input.bottom_z.map(|z| z - input.zero_z),
        from_top: input.depth_from_top,
    };
    let margin = non_negative("margin", input.margin)?;
    if !(input.tool_diameter.is_finite() && input.tool_diameter > 0.0) {
        return Err(refuse("tool_diameter", "the tool diameter must be above 0 mm"));
    }
    if [input.zero_x, input.zero_y, input.zero_z].iter().any(|v| !v.is_finite()) {
        return Err(refuse("zero_x", "the work zero must be three finite numbers"));
    }
    if level.top.is_none() && level.bottom.is_none() && !level.from_top && !(stock_top + depth > 0.0) {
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
    let names = input.faces.as_ref().map(FaceNames::names).unwrap_or_default();
    if !names.is_empty() {
        let settings = Settings { level, stepover, overrun, stepdown, feed, rpm, highest };
        return area_plan(host, &input, &names, settings);
    }
    if input.finish_edges {
        return Err(refuse("finish_edges", "der Schlichtumlauf geht nur an angeklickten Flächen, nicht am ganzen Körper"));
    }
    let bbox = body_bbox(host, &input.body)?;
    if !bbox.min.iter().chain(&bbox.max).all(|v| v.is_finite()) {
        return Err(EntryError::host("document.inspect", format!("the box of `{}` is not finite", input.body)));
    }
    let body_top = bbox.max[2];
    let (top, bottom) = level.at(body_top - input.zero_z)?;
    let (lo, hi) = match input.stock_area {
        // The whole stock: nothing of the body stands above its top.
        Some(a) => (Vec2 { x: a[0] - input.zero_x, y: a[1] - input.zero_y }, Vec2 { x: a[2] - input.zero_x, y: a[3] - input.zero_y }),
        None => (
            Vec2 { x: bbox.min[0] - margin - input.zero_x, y: bbox.min[1] - margin - input.zero_y },
            Vec2 { x: bbox.max[0] + margin - input.zero_x, y: bbox.max[1] + margin - input.zero_y },
        ),
    };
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

/// The checked numbers [`face_plan`] hands [`area_plan`].
struct Settings {
    level: Level,
    stepover: f64,
    overrun: f64,
    stepdown: f64,
    feed: f64,
    rpm: f64,
    /// The highest point of the design (model Z).
    highest: f64,
}

/// Faces only the picked faces `names` of `input.body` (see the module documentation): the faces
/// at one height together, the heights one after the other from the highest down.
fn area_plan(host: &mut dyn Host, input: &FaceInput, names: &[String], s: Settings) -> Result<Planned, EntryError> {
    let keep_clear = at_least_zero("keep_clear", input.keep_clear, KEEP_CLEAR)?;
    let outlines = face_outlines(host, &input.body, names)?;
    let zero = Vec2 { x: input.zero_x, y: input.zero_y };
    let work = |seg: Seg2| -> Seg2 {
        let sub = |v: Vec2| Vec2 { x: v.x - zero.x, y: v.y - zero.y };
        match seg {
            Seg2::Line { a, b } => Seg2::Line { a: sub(a), b: sub(b) },
            Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: sub(center), radius, start, sweep },
            other => other,
        }
    };
    let inspected: Inspected =
        host_reply("document.inspect", host.run("document.inspect", json!({"bodies": true, "measure": true, "timeline": false}))?)?;
    // The cut's height is the same at every level: one tool for all.
    let first = outlines.first().map_or(0.0, |o| o.z - input.zero_z);
    let (highest_top, first_bottom) = s.level.at(first)?;
    let flute_length = input.flute_length.unwrap_or_else(|| (highest_top - first_bottom).max(1.0) + 5.0);
    let tool = crate::milling_tool(input.tool_number, ToolKind::FlatEndmill, input.tool_diameter, flute_length, input.corner_radius)?;
    let stepover = crate::area_stepover(&tool, input.stepover.map(|_| s.stepover), 0.7)?;
    let params = FaceParams { stepover, overrun: s.overrun, angle: input.direction.radians(input.angle)?, strategy: input.strategy };
    let clearance = (s.highest - input.zero_z + CLEARANCE_GAP).max(highest_top + RETRACT_GAP + 8.0);
    let mut moves = Vec::new();
    let mut others: Vec<String> = Vec::new();
    let mut shortened: Vec<Vec2> = Vec::new();
    let mut levels: Vec<Value> = Vec::new();
    let mut last: Option<Heights> = None;
    if let Some(a) = input.stock_area
        && !(a.iter().all(|v| v.is_finite()) && a[2] > a[0] && a[3] > a[1])
    {
        return Err(refuse("start", "das Rohteil hat keine Fläche in XY"));
    }
    let work_region = |r: Region2| Region2 {
        outer: Loop2 { segs: r.outer.segs.into_iter().map(work).collect() },
        holes: r.holes.into_iter().map(|h| Loop2 { segs: h.segs.into_iter().map(work).collect() }).collect(),
    };
    for outline in outlines {
        if let Some(a) = input.stock_area {
            // "Start bei Rohteil-Oberkante": the whole stock down to this height, around what
            // stands higher (the part's own faces above it, tool edge on them; other bodies
            // `keep_clear` away), not only the faces' outline.
            let corners = [Vec2 { x: a[0], y: a[1] }, Vec2 { x: a[2], y: a[1] }, Vec2 { x: a[2], y: a[3] }, Vec2 { x: a[0], y: a[3] }];
            let stock = Region2 {
                outer: Loop2 { segs: (0..4).map(|k| work(Seg2::Line { a: corners[k], b: corners[(k + 1) % 4] })).collect() },
                holes: Vec::new(),
            };
            let mut islands: Vec<Island> =
                crate::edges::islands_above(host, &input.body, outline.z)?.into_iter().map(|r| Island { region: work_region(r), gap: 0.0 }).collect();
            for body in inspected.bodies.iter().filter(|b| b.name != input.body) {
                let Some(bbox) = &body.bbox else { continue };
                if !(bbox.max[2] > outline.z + ABOVE) || !bbox.min.iter().chain(&bbox.max).all(|v| v.is_finite()) {
                    continue;
                }
                let c = [
                    Vec2 { x: bbox.min[0], y: bbox.min[1] },
                    Vec2 { x: bbox.max[0], y: bbox.min[1] },
                    Vec2 { x: bbox.max[0], y: bbox.max[1] },
                    Vec2 { x: bbox.min[0], y: bbox.max[1] },
                ];
                let region =
                    Region2 { outer: Loop2 { segs: (0..4).map(|k| work(Seg2::Line { a: c[k], b: c[(k + 1) % 4] })).collect() }, holes: Vec::new() };
                islands.push(Island { region, gap: keep_clear });
                if !others.contains(&body.name) {
                    others.push(body.name.clone());
                }
            }
            let face_z = outline.z - input.zero_z;
            let (top, bottom) = s.level.at(face_z)?;
            let heights = Heights { clearance, retract: top + RETRACT_GAP, top, bottom };
            let cut = Cut { heights, feeds: Feeds { cut: s.feed, plunge: s.feed / 3.0 }, stepdown: s.stepdown };
            // A round along the stock's outline would finish nothing: "Schlichtumlauf" is for the faces' own.
            let area = FaceArea { regions: vec![stock], islands, ..FaceArea::default() };
            let faced = face_area(&area, &tool, &params, &cut).map_err(|e| refuse("faces", EntryError::from(e).reason))?;
            moves.extend(faced.path.moves);
            levels.push(json!({"z": outline.z, "top": top, "bottom": bottom}));
            last = Some(heights);
            continue;
        }
        let regions: Vec<Region2> = outline
            .regions
            .into_iter()
            .map(|r| Region2 {
                outer: Loop2 { segs: r.outer.segs.into_iter().map(work).collect() },
                holes: r.holes.into_iter().map(|h| Loop2 { segs: h.segs.into_iter().map(work).collect() }).collect(),
            })
            .collect();
        let mut keepouts: Vec<Keepout> = outline.above.into_iter().map(|seg| Keepout { seg: work(seg), gap: 0.0 }).collect();
        // Every other body reaching above the faces, as its box seen from above.
        for body in inspected.bodies.iter().filter(|b| b.name != input.body) {
            let Some(bbox) = &body.bbox else { continue };
            if !(bbox.max[2] > outline.z + ABOVE) || !bbox.min.iter().chain(&bbox.max).all(|v| v.is_finite()) {
                continue;
            }
            let (lo, hi) = (Vec2 { x: bbox.min[0], y: bbox.min[1] }, Vec2 { x: bbox.max[0], y: bbox.max[1] });
            let corners = [lo, Vec2 { x: hi.x, y: lo.y }, hi, Vec2 { x: lo.x, y: hi.y }];
            for k in 0..4 {
                keepouts.push(Keepout { seg: work(Seg2::Line { a: corners[k], b: corners[(k + 1) % 4] }), gap: keep_clear });
            }
            if !others.contains(&body.name) {
                others.push(body.name.clone());
            }
        }
        let face_z = outline.z - input.zero_z;
        let (top, bottom) = s.level.at(face_z)?;
        let heights = Heights { clearance, retract: top + RETRACT_GAP, top, bottom };
        let cut = Cut { heights, feeds: Feeds { cut: s.feed, plunge: s.feed / 3.0 }, stepdown: s.stepdown };
        let area = FaceArea {
            regions,
            walls: outline.walls.into_iter().map(work).collect(),
            keepouts,
            finish_edges: input.finish_edges,
            ..FaceArea::default()
        };
        let faced = face_area(&area, &tool, &params, &cut).map_err(|e| {
            let e = EntryError::from(e);
            if e.reason.contains("round along the edges") {
                refuse("finish_edges", format!("der Schlichtumlauf passt nicht: {}", e.reason))
            } else {
                refuse("faces", e.reason)
            }
        })?;
        // Each level starts and ends at the clearance height, so the next follows from there.
        moves.extend(faced.path.moves);
        shortened.extend(faced.shortened);
        levels.push(json!({"z": outline.z, "top": top, "bottom": bottom}));
        last = Some(heights);
    }
    let Some(lowest) = last else { return Err(refuse("faces", "keine Fläche ausgewählt")) };
    let path = Toolpath::new(moves);
    let job =
        Job { name: "Face area".into(), tool, spindle_rpm: s.rpm, coolant: input.coolant, post: &input.post, canned_cycles: None, work_offset: None };
    // Checked against the lowest level's heights: every level was checked against its own.
    let mut planned = plan_one(job, path, &lowest)?;
    planned.extra.insert("body".into(), json!(input.body));
    planned.extra.insert("faces".into(), json!(names));
    planned.extra.insert("top".into(), json!(highest_top));
    planned.extra.insert("bottom".into(), json!(lowest.bottom));
    planned.extra.insert("clearance".into(), json!(clearance));
    if levels.len() > 1 {
        planned.extra.insert("levels".into(), json!(levels));
    }
    if !others.is_empty() {
        planned.extra.insert("keep_clear_of".into(), json!(others));
    }
    if !shortened.is_empty() {
        let round = |v: f64| (v * 100.0).round() / 100.0;
        let places: Vec<[f64; 2]> = shortened.iter().map(|p| [round(p.x), round(p.y)]).collect();
        let first = places[0];
        planned.extra.insert(
            "warnings".into(),
            json!([format!(
                "Überlauf an {} Stelle(n) gekürzt: dort steht etwas über der Fläche (z. B. bei X {} Y {}); die Fläche kann dort nicht ganz bis zum Rand fertig sein",
                places.len(),
                first[0],
                first[1]
            )]),
        );
        planned.extra.insert("shortened".into(), json!(places));
    }
    Ok(planned)
}

#[cfg(test)]
mod tests;
