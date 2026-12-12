//! Entries that read the open design through the host's read-only commands: the holes of a body
//! (`model-holes`), and the pockets and contours of a sketch's profiles (`sketch`, whose `kind`
//! picks one; `sketch-pocket` and `sketch-contour` are its old names).
//!
//! Every position is exact. A hole is a body's cylindrical `…:bore:side:…` face: its axis and
//! radius from `model.faces`, where it starts and ends from the edges round it in `model.edges`
//! (each lies at one height), and whether it goes through from the face it opens into at the
//! bottom. A sketch profile is built from the sketch's solved lines, arcs and circles
//! (`sketch.inspect`). Work coordinates are model coordinates less the work zero
//! (`zero_x`, `zero_y`, `zero_z`); the tool axis is Z.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use fcam_core::{
    CamError, ContourParams, Cut, Feeds, Heights, Lead, Leads, OpenPath, OpenSide, Operation, Program, Side, Tabs, Tool, ToolKind, contour_with_tabs,
    drill, verify,
};
use serde::Deserialize;
use serde_json::{Value, json};
use solidcore_record::{Loop2, Region2, Seg2, Vec2};

use super::{
    ContourInput, EntryError, Flat, Host, Job, Kind, Planned, TOLERANCE, contour_plan, heights, input, linuxcnc, one, plan_one, pocket_plan,
    post_planned, refuse, regions,
};
use crate::open_start::SideChoice;

/// Points closer than this are the same point (mm).
const SAME: f64 = 1e-5;
/// A unit vector counts as ±Z when its Z component is within this of 1.
const AXIS_TOL: f64 = 1e-6;
/// Above the part's highest point, the height the tool travels at between holes (mm).
const CLEARANCE_GAP: f64 = 10.0;
/// Above a hole's top, where each peck starts (mm).
const RETRACT_GAP: f64 = 2.0;
/// Holes this close in diameter are one size (mm).
pub(crate) const SIZE_TOL: f64 = 0.01;

/// The keys of the sketch entries besides [`Flat`]'s.
pub(crate) const SKETCH_KEYS: &[&str] = &[
    "sketch",
    "profiles",
    "curves",
    "complete",
    "close_open",
    "open_side",
    "start_x",
    "start_y",
    "stepdown",
    "stepover",
    "side",
    "kind",
    "climb",
    "stock_to_leave",
    "ramp_angle",
    "lead_radius",
    "tabs",
    "tab_width",
    "tab_height",
    "floor_stock",
    "finish",
    "overmill_bores",
    "dogbone",
    "rest_after",
    "zero_x",
    "zero_y",
    "zero_z",
];

/// Most holding tabs per loop the entries take.
pub(crate) const MAX_TABS: u32 = 32;

/// The contour and pocket options of the `sketch` and model-edges entries: climb, stock to
/// leave, ramp, lead arcs and holding tabs. Every one is optional in the input; the defaults
/// (climb, no stock, straight plunge, no leads, no tabs) keep the program byte for byte.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MillingOptions {
    pub(crate) climb: bool,
    /// Material left on the wall (mm).
    pub(crate) stock_to_leave: f64,
    /// Steepest ramp into each depth pass (degrees, 0..=45); 0 plunges.
    pub(crate) ramp_angle: f64,
    /// Lead-in/out arc radius (mm); 0: straight plunge.
    pub(crate) lead_radius: f64,
    pub(crate) tabs: Tabs,
}

impl MillingOptions {
    /// Validates the entry's optional fields, refusing each with its field name (German, like the
    /// other refusals). `kind`/`side` say where the tabs and lead are allowed: tabs only on an
    /// outside contour, the lead arc only on a contour.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        climb: Option<bool>,
        stock_to_leave: Option<f64>,
        ramp_angle: Option<f64>,
        lead_radius: Option<f64>,
        tabs: Option<u32>,
        tab_width: Option<f64>,
        tab_height: Option<f64>,
        kind: Kind,
        side: Side,
        depth: f64,
        tool_diameter: f64,
    ) -> Result<MillingOptions, EntryError> {
        let stock_to_leave = match stock_to_leave {
            None => 0.0,
            Some(v) if v.is_finite() && v >= 0.0 => v,
            Some(_) => return Err(refuse("stock_to_leave", "das Aufmaß muss 0 mm oder mehr sein")),
        };
        let ramp_angle = match ramp_angle {
            None => 0.0,
            Some(v) if v.is_finite() && (0.0..=45.0).contains(&v) => v,
            Some(_) => return Err(refuse("ramp_angle", "der Rampenwinkel muss zwischen 0 und 45 Grad liegen")),
        };
        let lead_radius = match lead_radius {
            None => 0.0,
            // 0 is no lead: straight plunge.
            Some(v) if v.is_finite() && (0.0..=1.0e4).contains(&v) => v,
            Some(_) => return Err(refuse("lead_radius", "der Bogenradius muss 0 bis 10000 mm sein")),
        };
        if kind == Kind::Pocket && lead_radius > 0.0 {
            return Err(refuse("lead_radius", "eine Tasche hat keinen Eintauchbogen; der ist einer Kontur vorbehalten"));
        }
        let count = tabs.unwrap_or(0);
        if count > MAX_TABS {
            return Err(refuse("tabs", format!("höchstens {MAX_TABS} Stege pro Kontur")));
        }
        let tabs = if count == 0 {
            Tabs::default()
        } else {
            if kind == Kind::Pocket {
                return Err(refuse("tabs", "eine Tasche hat keine Stege; sie sind einer Kontur vorbehalten"));
            }
            if side != Side::Outside {
                return Err(refuse("tabs", "Stege gehen nur an einer Außenkontur (side outside)"));
            }
            let width = match tab_width {
                // By default a tab is one tool diameter wide.
                None => tool_diameter,
                Some(v) if v.is_finite() && (0.0..=1.0e4).contains(&v) && v > 0.0 => v,
                Some(_) => return Err(refuse("tab_width", "die Stegbreite muss über 0 und höchstens 10000 mm sein")),
            };
            let height = match tab_height {
                // By default a tab keeps a third of the depth.
                None => depth / 3.0,
                Some(v) if v.is_finite() && v > 0.0 => v,
                Some(_) => return Err(refuse("tab_height", "die Steghöhe muss über 0 mm sein")),
            };
            if height > depth {
                return Err(refuse("tab_height", "die Steghöhe darf die Frästiefe nicht übersteigen"));
            }
            Tabs { count, spacing: 0.0, width, height }
        };
        Ok(MillingOptions { climb: climb.unwrap_or(true), stock_to_leave, ramp_angle, lead_radius, tabs })
    }

    /// Whether a contour needs the leads/tabs path instead of the plain one.
    pub(crate) fn has_contour_extras(&self) -> bool {
        self.ramp_angle > 0.0 || self.lead_radius > 0.0 || !self.tabs.is_empty()
    }

    /// The fields the flat `contour` and `pocket` inputs already take themselves.
    pub(crate) fn apply_common(&self, map: &mut serde_json::Map<String, Value>) {
        map.insert("climb".into(), json!(self.climb));
        map.insert("stock_to_leave".into(), json!(self.stock_to_leave));
    }

    /// The lead arcs: a quarter turn of `lead_radius` onto and off the contour, or the plain
    /// plunge when no radius is given.
    pub(crate) fn leads(&self) -> Leads {
        if self.lead_radius > 0.0 {
            let arc = Lead::Arc { radius: self.lead_radius, sweep: std::f64::consts::FRAC_PI_2 };
            Leads { lead_in: arc, lead_out: arc, overlap: 0.0 }
        } else {
            Leads::default()
        }
    }
}

/// A core "the tool does not fit" with stock to leave set is the stock's fault: name the field.
pub(crate) fn remap_fit(e: EntryError, opts: &MillingOptions) -> EntryError {
    if opts.stock_to_leave > 0.0 && e.reason.contains("does not fit") {
        refuse("stock_to_leave", format!("so viel Aufmaß lässt dem Werkzeug keinen Platz mehr: {}", e.reason))
    } else {
        e
    }
}

/// [`contour_plan`] with the options the flat `contour` input does not take (ramp, lead arcs,
/// tabs): the same plan built on `fcam_core::contour_with_tabs`, so readback, compensation and
/// verify behave identically.
pub(crate) fn contour_plan_opts(input: ContourInput, opts: &MillingOptions) -> Result<Planned, EntryError> {
    let regions = regions(&input.polygon, &[], &input.regions)?;
    let tool = input.tool.tool(ToolKind::FlatEndmill)?;
    let bottom = crate::rough_bottom(input.top, input.bottom, input.floor_stock, input.finish)?;
    let cut = Cut {
        heights: heights(input.top, bottom, input.clearance, input.retract),
        feeds: Feeds { cut: input.feed, plunge: input.plunge.unwrap_or(input.feed / 3.0) },
        stepdown: input.stepdown,
    };
    let params = ContourParams {
        side: input.side,
        climb: opts.climb,
        stock_to_leave: opts.stock_to_leave,
        tolerance: TOLERANCE,
        ramp_angle: opts.ramp_angle.to_radians(),
        dogbone: input.dogbone,
    };
    let path = contour_with_tabs(&regions, &tool, &params, &opts.leads(), &opts.tabs, &cut, None).map_err(|e: CamError| remap_fit(e.into(), opts))?;
    let name = crate::finish_name(input.name.unwrap_or_else(|| "Contour".into()), input.finish);
    let job = Job {
        name,
        tool,
        spindle_rpm: input.spindle_rpm,
        coolant: input.coolant,
        post: &input.post,
        canned_cycles: None,
        work_offset: input.work_offset,
    };
    plan_one(job, path, &cut.heights)
}

pub(crate) fn host_reply<T: serde::de::DeserializeOwned>(command: &str, value: Value) -> Result<T, EntryError> {
    serde_json::from_value(value).map_err(|e| EntryError::host(command, format!("its reply was not what FCam reads: {e}")))
}

// ---------------------------------------------------------------------------------------------
// Holes

#[derive(Deserialize)]
pub(crate) struct FaceList {
    pub(crate) faces: Vec<Face>,
}

#[derive(Deserialize)]
pub(crate) struct Face {
    #[serde(default)]
    pub(crate) name: Option<String>,
    #[serde(default)]
    pub(crate) plane_normal: Option<[f64; 3]>,
    #[serde(default)]
    pub(crate) cylinder: Option<Cylinder>,
    /// A point that lies on the face.
    #[serde(default)]
    pub(crate) point: Option<[f64; 3]>,
}

#[derive(Deserialize)]
pub(crate) struct Cylinder {
    pub(crate) origin: [f64; 3],
    pub(crate) axis: [f64; 3],
    pub(crate) radius: f64,
}

#[derive(Deserialize)]
pub(crate) struct EdgeList {
    pub(crate) edges: Vec<Edge>,
}

#[derive(Deserialize)]
pub(crate) struct Edge {
    #[serde(default)]
    pub(crate) name: Option<String>,
    pub(crate) mid: [f64; 3],
    #[serde(default)]
    pub(crate) length: Option<f64>,
}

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

#[derive(Deserialize)]
struct BBox {
    max: [f64; 3],
}

/// One hole found in the model, in model coordinates.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bore {
    pub(crate) face: String,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) diameter: f64,
    /// Where it opens at the top, and where its wall ends at the bottom (mm).
    pub(crate) top: f64,
    pub(crate) bottom: f64,
    /// It comes out of the body at the bottom.
    pub(crate) through: bool,
}

/// The holes of a body the tool (along Z, from above) can drill, and why the others can't be.
///
/// A hole feature's wall (`…:bore:side:…`) is always a hole; its problems are reported. Any other
/// cylindrical face (a cut circle, a cut cylinder, an imported part) is a hole when its axis is
/// along Z, it goes all the way round, and the face at its upper rim lies outside it (the
/// material is round the hole, not a boss under its cap). Other cylinders, such as fillets,
/// bosses and partial arcs, are left out without a note.
pub(crate) fn bores(faces: &[Face], edges: &[Edge]) -> (Vec<Bore>, Vec<String>) {
    let by_name: BTreeMap<&str, &Face> = faces.iter().filter_map(|f| Some((f.name.as_deref()?, f))).collect();
    let normal_z = |name: &str| by_name.get(name).and_then(|f| f.plane_normal).map(|n| n[2]);
    let (mut found, mut skipped): (Vec<Bore>, Vec<String>) = (Vec::new(), Vec::new());
    // The walls of other cylinders that pass so far: their rims are summed per axis, as the kernel
    // may split one hole's wall into several faces.
    let mut walls: Vec<(Bore, f64)> = Vec::new();
    for face in faces {
        let (Some(name), Some(c)) = (face.name.as_deref(), &face.cylinder) else { continue };
        let hole_feature = name.contains(":bore:side:");
        let finite = c.origin.iter().chain(&c.axis).all(|v| v.is_finite()) && c.radius.is_finite() && c.radius > 0.0;
        if !finite {
            if hole_feature {
                skipped.push(format!("{name}: the host gave no finite axis and radius"));
            }
            continue;
        }
        if c.axis[2].abs() < 1.0 - AXIS_TOL {
            if hole_feature {
                skipped.push(format!("{name}: its axis is not along Z, the tool axis"));
            }
            continue;
        }
        // The edges round the wall: each named after this face and the face it meets.
        let rims: Vec<(f64, &str, Option<f64>)> = edges
            .iter()
            .filter_map(|e| {
                let mut parts = crate::edges::name_parts(e.name.as_deref()?);
                let (a, b) = (parts.next()?, parts.next()?);
                if parts.next().is_some() || !e.mid[2].is_finite() {
                    return None;
                }
                match (a == name, b == name) {
                    (true, false) => Some((e.mid[2], b, e.length)),
                    (false, true) => Some((e.mid[2], a, e.length)),
                    _ => None,
                }
            })
            .collect();
        let top = rims.iter().copied().max_by(|a, b| a.0.total_cmp(&b.0));
        let bottom = rims.iter().copied().min_by(|a, b| a.0.total_cmp(&b.0));
        let (Some((top, top_face, _)), Some((bottom, bottom_face, _))) = (top, bottom) else {
            if hole_feature {
                skipped.push(format!("{name}: no edge round it says where it starts and ends"));
            }
            continue;
        };
        if top - bottom < SAME {
            if hole_feature {
                skipped.push(format!("{name}: its wall has no height"));
            }
            continue;
        }
        if normal_z(top_face).is_none_or(|z| z < 1.0 - AXIS_TOL) {
            if hole_feature {
                skipped.push(format!("{name}: it does not open upwards at {top_face}; drill it from the other side"));
            }
            continue;
        }
        // Through: at the bottom it opens into a face the material is above (outward normal −Z).
        let through = normal_z(bottom_face).is_some_and(|z| z <= -(1.0 - AXIS_TOL));
        let bore = Bore { face: name.to_owned(), x: c.origin[0], y: c.origin[1], diameter: 2.0 * c.radius, top, bottom, through };
        if hole_feature {
            found.push(bore);
            continue;
        }
        // A boss's cap lies inside its wall, the face round a hole outside it.
        let outside = by_name.get(top_face).and_then(|f| f.point).is_some_and(|p| (p[0] - bore.x).hypot(p[1] - bore.y) > c.radius + SAME);
        if !outside {
            continue;
        }
        let rim: f64 = rims.iter().filter(|r| (r.0 - top).abs() < SAME).map(|r| r.2.unwrap_or(0.0)).sum();
        match walls.iter_mut().find(|(w, _)| same_axis(w, &bore)) {
            Some((wall, length)) => {
                *length += rim;
                wall.top = wall.top.max(bore.top);
                wall.bottom = wall.bottom.min(bore.bottom);
                wall.through |= bore.through;
            }
            None => walls.push((bore, rim)),
        }
    }
    // Only a wall that goes all the way round is a hole; a part of one is a notch or a slot end.
    // SolidCraft measures a rim along chords (a Ø8 rim: 24.971 mm of 25.133), so 3 % may lack.
    for (wall, rim) in walls {
        let round = std::f64::consts::PI * wall.diameter;
        if rim >= round * 0.97 && !found.iter().any(|b| same_axis(b, &wall)) {
            found.push(wall);
        }
    }
    (found, skipped)
}

/// Two walls on one axis with one radius.
fn same_axis(a: &Bore, b: &Bore) -> bool {
    (a.x - b.x).hypot(a.y - b.y) < SAME && (a.diameter - b.diameter).abs() < SAME
}

/// A listed hole position must hit a hole's axis within this (mm, model XY).
pub(crate) const AT_TOL: f64 = 0.05;
/// Most positions one call may list.
const MAX_AT: usize = 500;

/// The hole positions of an entry's `at` field, in model XY (mm): pairs split by `;`, X and Y by
/// `,` (`.` as the decimal point, spaces ignored). Empty text is no list.
pub(crate) fn positions(text: Option<&str>) -> Result<Option<Vec<Vec2>>, EntryError> {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else { return Ok(None) };
    let mut points = Vec::new();
    for pair in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let mut parts = pair.split(',');
        let (Some(x), Some(y), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(refuse("at", format!("`{pair}` ist kein Punkt aus X und Y, z. B. `50, 30`")));
        };
        let number = |value: &str| value.trim().parse::<f64>().ok().filter(|v| v.is_finite());
        let (Some(x), Some(y)) = (number(x), number(y)) else {
            return Err(refuse("at", format!("`{pair}` hat keine zwei endlichen Zahlen")));
        };
        points.push(Vec2 { x, y });
        if points.len() > MAX_AT {
            return Err(refuse("at", format!("höchstens {MAX_AT} Positionen")));
        }
    }
    Ok((!points.is_empty()).then_some(points))
}

/// The holes whose axis passes within [`AT_TOL`] of one of `points`; `None` keeps every hole. A
/// point that matches no hole is refused, naming it.
pub(crate) fn selected_holes(bores: &[Bore], points: Option<&[Vec2]>) -> Result<Vec<Bore>, EntryError> {
    let near = |b: &Bore, p: Vec2| ((b.x - p.x).powi(2) + (b.y - p.y).powi(2)).sqrt() <= AT_TOL + 1e-9;
    let Some(points) = points else { return Ok(bores.to_vec()) };
    for p in points {
        if !bores.iter().any(|b| near(b, *p)) {
            return Err(refuse("at", format!("keine Bohrung bei X{} Y{}", mm(p.x), mm(p.y))));
        }
    }
    Ok(bores.iter().filter(|b| points.iter().any(|p| near(b, *p))).cloned().collect())
}

/// The keys `model-holes` takes: its own fields and the tool, feed, post and work-zero fields it
/// parses itself (it does not use [`Flat`]).
pub(crate) const HOLES_KEYS: &[&str] = &[
    "body",
    "diameter",
    "at",
    "breakthrough",
    "peck",
    "dwell",
    "canned_cycles",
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

/// `model-holes`: drill every hole of one size in a body, found in the model.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HolesInput {
    body: String,
    /// Only holes of this diameter (mm); needed when the body has holes of several sizes.
    diameter: Option<f64>,
    /// The holes to machine, as X, Y positions in model mm: `"50, 30; 50, -30"`. Empty or none:
    /// every hole of `diameter` (or the body's only size).
    at: Option<String>,
    /// How far a drill goes past the bottom of a through hole (mm).
    #[serde(default = "one_mm")]
    breakthrough: f64,
    /// Depth of each peck (mm); 0 or none: one feed to the bottom.
    peck: Option<f64>,
    #[serde(default)]
    dwell: f64,
    #[serde(default)]
    canned_cycles: bool,
    #[serde(default = "one")]
    tool_number: u32,
    /// The drill's diameter (mm), from a job's tool: it picks the hole size when `diameter` is
    /// empty, and must match the holes drilled.
    tool_diameter: Option<f64>,
    /// The drill's flute length (mm); by default the deepest hole plus 5 mm.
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

fn one_mm() -> f64 {
    1.0
}

/// The highest point of every body in the design (model Z), from their exact bounding boxes:
/// the tool travels above it between cuts, whatever the cut is in. Not just the body or the sketch
/// being cut: a boss, a clamp or another part may stand higher.
pub(crate) fn highest_point(host: &mut dyn Host) -> Result<f64, EntryError> {
    let inspected: Inspected =
        host_reply("document.inspect", host.run("document.inspect", json!({"bodies": true, "measure": true, "timeline": false}))?)?;
    let mut top: Option<f64> = None;
    for b in &inspected.bodies {
        match b.bbox.as_ref().map(|bb| bb.max[2]) {
            Some(z) if z.is_finite() => top = Some(top.map_or(z, |t: f64| t.max(z))),
            _ => {
                return Err(EntryError::host(
                    "document.inspect",
                    format!("it gave no bounding box for `{}`, so FCam can't tell how high to travel", b.name),
                ));
            }
        }
    }
    Ok(top.unwrap_or(f64::NEG_INFINITY))
}

/// How far a pocket's inner circle may lie from a bore of the model, and differ from its
/// diameter, to be taken for that bore (mm).
const BORE_MATCH: f64 = 0.05;

/// The centre and radius of `lp` when it is one circle: arcs about one centre with one radius,
/// all the way round.
fn circle(lp: &Loop2) -> Option<(Vec2, f64)> {
    let mut found: Option<(Vec2, f64)> = None;
    let mut turned = 0.0;
    for seg in &lp.segs {
        let Seg2::Arc { center, radius, sweep, .. } = *seg else { return None };
        match found {
            Some((c, r)) if (c.x - center.x).hypot(c.y - center.y) > 1e-6 || (r - radius).abs() > 1e-6 => return None,
            _ => found = Some((center, radius)),
        }
        turned += sweep.abs();
    }
    found.filter(|_| (turned - TAU).abs() < 1e-6)
}

/// "Bohrungen überfräsen": drops from the pocket's `regions` (work XY in `map`) every inner loop
/// that is a round hole of the model, so the pocket clears over it instead of leaving it as an
/// island. A loop is dropped only when it is a circle and a bore of some body ([`bores`]: round,
/// along the tool axis, open at its top) has the same centre and diameter within
/// [`BORE_MATCH`], opens no lower than the pocket's bottom and reaches down to it (or through):
/// then there is no material in it between the pocket's top and bottom to keep. Every other inner loop (a boss, a square, a
/// circle with no bore under it) stays an island. Returns how many were dropped and kept.
pub(crate) fn overmill_bores(host: &mut dyn Host, map: &mut serde_json::Map<String, Value>, zero: [f64; 3]) -> Result<(usize, usize), EntryError> {
    let Some(value) = map.get("regions") else { return Ok((0, 0)) };
    let mut regions: Vec<Region2> = serde_json::from_value(value.clone()).map_err(|e| refuse("overmill_bores", e.to_string()))?;
    let bottom = map.get("bottom").and_then(Value::as_f64).ok_or_else(|| refuse("overmill_bores", "the pocket has no bottom"))?;
    if !regions.iter().any(|r| r.holes.iter().any(|h| circle(h).is_some())) {
        return Ok((0, regions.iter().map(|r| r.holes.len()).sum()));
    }
    let inspected: Inspected =
        host_reply("document.inspect", host.run("document.inspect", json!({"bodies": true, "measure": true, "timeline": false}))?)?;
    let mut all = Vec::new();
    for body in &inspected.bodies {
        let which = json!({"body": body.name});
        let faces: FaceList = host_reply("model.faces", host.run("model.faces", which.clone())?)?;
        let edges: EdgeList = host_reply("model.edges", host.run("model.edges", which)?)?;
        all.extend(bores(&faces.faces, &edges.edges).0);
    }
    let is_bore = |lp: &Loop2| {
        circle(lp).is_some_and(|(c, r)| {
            all.iter().any(|b| {
                (b.x - zero[0] - c.x).hypot(b.y - zero[1] - c.y) <= BORE_MATCH
                    && (b.diameter - 2.0 * r).abs() <= BORE_MATCH
                    && b.top - zero[2] >= bottom - 1e-6
                    && (b.through || b.bottom - zero[2] <= bottom + 1e-6)
            })
        })
    };
    let (mut dropped, mut kept) = (0, 0);
    for region in &mut regions {
        let before = region.holes.len();
        region.holes.retain(|h| !is_bore(h));
        dropped += before - region.holes.len();
        kept += region.holes.len();
    }
    map.insert("regions".into(), serde_json::to_value(&regions).map_err(|e| refuse("overmill_bores", e.to_string()))?);
    Ok((dropped, kept))
}

fn mm(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    format!("{r}")
}

/// `model-holes`: drill every hole of one size in a body, found in the model.
pub(crate) fn holes(host: &mut dyn Host, input: HolesInput) -> Result<Value, EntryError> {
    post_planned(holes_plan(host, input)?)
}

/// [`holes`] before posting: the program and the entry's own result fields.
pub(crate) fn holes_plan(host: &mut dyn Host, input: HolesInput) -> Result<Planned, EntryError> {
    let zero = [input.zero_x, input.zero_y, input.zero_z];
    if zero.iter().any(|v| !v.is_finite()) {
        return Err(refuse("zero_x", "the work zero must be three finite numbers"));
    }
    if !(input.breakthrough.is_finite() && input.breakthrough >= 0.0) {
        return Err(refuse("breakthrough", "the breakthrough must be 0 mm or more"));
    }
    let body = json!({"body": input.body});
    let faces: FaceList = host_reply("model.faces", host.run("model.faces", body.clone())?)?;
    let edges: EdgeList = host_reply("model.edges", host.run("model.edges", body)?)?;
    let part_top = highest_point(host)?;

    let (all, skipped) = bores(&faces.faces, &edges.edges);
    if all.is_empty() {
        return Err(refuse(
            "body",
            format!(
                "`{}` has no hole FCam can drill from above (a round hole along the tool axis that opens at the top){}",
                input.body,
                notes(&skipped)
            ),
        ));
    }
    let points = positions(input.at.as_deref())?;
    let candidates = selected_holes(&all, points.as_deref())?;
    let tool = match input.tool_diameter {
        Some(t) if t.is_finite() && t > 0.0 => Some(t),
        Some(_) => return Err(refuse("tool_diameter", "the drill's diameter must be above 0 mm")),
        None => None,
    };
    let diameter = match (input.diameter, tool) {
        (Some(d), _) if d.is_finite() && d > 0.0 => d,
        (Some(_), _) => return Err(refuse("diameter", "the diameter must be above 0 mm")),
        // In a job the tool is the drill: it drills the holes of its own size.
        (None, Some(t)) => t,
        (None, None) => {
            let sizes = sizes(&candidates);
            match sizes.as_slice() {
                [(d, _)] => *d,
                _ => {
                    let list: Vec<String> = sizes.iter().map(|(d, n)| format!("Ø{} ({n})", mm(*d))).collect();
                    return Err(refuse(
                        "diameter",
                        format!(
                            "`{}` has holes of {} sizes, {}: give `diameter` to drill one size with one drill",
                            input.body,
                            list.len(),
                            list.join(", ")
                        ),
                    ));
                }
            }
        }
    };
    // The drill: the holes' size, or a smaller one to pre-drill them (a warning: the holes are
    // not finished then); a larger one would cut them oversize and is refused.
    let drill_d = match tool {
        Some(t) if t > diameter + SIZE_TOL => {
            return Err(refuse(
                "tool_diameter",
                format!(
                    "tool T{} is a Ø{} drill, larger than the Ø{} holes: it would cut them oversize; pick a Ø{} drill, or a smaller one to pre-drill",
                    input.tool_number,
                    mm(t),
                    mm(diameter),
                    mm(diameter)
                ),
            ));
        }
        Some(t) => t,
        None => diameter,
    };
    let predrill = drill_d < diameter - SIZE_TOL;
    let chosen: Vec<&Bore> = candidates.iter().filter(|b| (b.diameter - diameter).abs() <= SIZE_TOL).collect();
    if chosen.is_empty() {
        let list: Vec<String> = sizes(&candidates).iter().map(|(d, n)| format!("Ø{} ({n})", mm(*d))).collect();
        let place = if points.is_some() { " at the listed positions" } else { "" };
        let field = if input.diameter.is_none() && tool.is_some() { "tool_diameter" } else { "diameter" };
        return Err(refuse(field, format!("`{}` has no Ø{} hole{place}; it has {}", input.body, mm(diameter), list.join(", "))));
    }

    // The drill's point: a through hole is drilled until its full diameter is `breakthrough`
    // below the wall's bottom, so the point goes one point length further. A blind hole keeps the
    // point depth the user asked for, and the reply's `bottom` is the point depth either way.
    // The point of the drill that cuts, so a smaller pre-drill goes only as far as its own point.
    let point = Tool::new(input.tool_number, ToolKind::Drill, drill_d, 1.0).point_length();
    let work_bottom = |b: &Bore| b.bottom - zero[2] - if b.through { input.breakthrough + point } else { 0.0 };
    let deepest = chosen.iter().map(|b| (b.top - zero[2]) - work_bottom(b)).fold(0.0, f64::max);
    let flute_length = input.flute_length.unwrap_or((deepest + 5.0).ceil());
    if let Some(short) = chosen.iter().find(|b| (b.top - zero[2]) - work_bottom(b) > flute_length + 1e-9) {
        return Err(refuse(
            "flute_length",
            format!(
                "the drill's flute is {:.3} mm long, but hole {} needs {:.3} mm with its point",
                flute_length,
                short.face,
                (short.top - zero[2]) - work_bottom(short)
            ),
        ));
    }
    let tool = Tool::new(input.tool_number, ToolKind::Drill, drill_d, flute_length);
    let feed = input.feed.unwrap_or(150.0);
    let clearance = chosen.iter().map(|b| b.top).fold(part_top, f64::max) - zero[2] + CLEARANCE_GAP;
    let peck = input.peck.filter(|p| *p != 0.0);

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
    let rpm = input.spindle_rpm.unwrap_or(3000.0);
    let mut operations = Vec::with_capacity(groups.len());
    for ((top, bottom), points) in &groups {
        let heights = Heights { clearance, retract: top + RETRACT_GAP, top: *top, bottom: *bottom };
        let cut = Cut { heights, feeds: Feeds { cut: feed, plunge: feed }, stepdown: peck.unwrap_or(top - bottom) };
        let path = drill(points, &tool, &cut, input.dwell)?;
        verify(&path, &heights)?;
        // G-code comments take neither `Ø` nor brackets.
        let what = if predrill { format!("Predrill D{} for holes D{}", mm(drill_d), mm(diameter)) } else { format!("Holes D{}", mm(diameter)) };
        let name = if groups.len() == 1 { what } else { format!("{what} from Z{}", mm(*top)) };
        operations.push(Operation { name, tool: tool.clone(), spindle_rpm: rpm, coolant: input.coolant, path });
    }
    let name = if predrill {
        format!("{} predrill D{} for holes D{}", input.body, mm(drill_d), mm(diameter))
    } else {
        format!("{} holes D{}", input.body, mm(diameter))
    };
    let program = Program { name, operations, work_offset: None, ..Default::default() };
    let mut extra = serde_json::Map::new();
    if predrill {
        extra.insert("predrill".into(), json!(true));
        extra.insert(
            "warnings".into(),
            json!([format!(
                "Vorbohren: T{} Ø{} ist kleiner als die Bohrungen Ø{}; sie sind danach nicht fertig, es braucht noch einen Ø{}-Bohrer oder eine Fräsbearbeitung",
                input.tool_number,
                mm(drill_d),
                mm(diameter),
                mm(diameter)
            )]),
        );
    }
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
    Ok(Planned { program, post: input.post, canned_cycles: Some(input.canned_cycles), extra })
}

/// The hole sizes and how many holes each has, smallest first.
pub(crate) fn sizes(bores: &[Bore]) -> Vec<(f64, usize)> {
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

fn notes(skipped: &[String]) -> String {
    if skipped.is_empty() { String::new() } else { format!(" ({})", skipped.join("; ")) }
}

// ---------------------------------------------------------------------------------------------
// Sketch profiles

/// `sketch`: a sketch's profiles, cut `depth` below its plane, as a contour or a pocket.
#[derive(Deserialize)]
pub(crate) struct SketchInput {
    sketch: String,
    /// Which profiles, by index (`"0, 2"`); by default every one.
    profiles: Option<String>,
    /// Which curves, by id (`"c1, c4"`), instead of profiles: chained end to end, each chain that
    /// closes is a profile, one that does not an open contour (see [`curve_shape`]).
    curves: Option<String>,
    /// With `curves`: each chosen curve takes the curves that join it end to end, up to where
    /// three meet or the chain ends, so one picked curve stands for its whole contour. By default yes.
    complete: Option<bool>,
    /// With `curves`: an open chain is closed by a line from its end back to its start, and so
    /// can be cut as a closed contour or cleared as a pocket.
    #[serde(default)]
    close_open: bool,
    /// The side of an open chain the tool runs on (see [`crate::open_start`]): seen from the
    /// start point when one is given, else in the direction its first curve is drawn; by default,
    /// and with `auto` (a sketch has no material to keep clear of), left.
    open_side: Option<SideChoice>,
    /// Where an open chain's cut begins (model mm; `start_at` picked on the model).
    start_x: Option<f64>,
    start_y: Option<f64>,
    stepdown: Option<f64>,
    /// The profiles as a contour or the area as a pocket; by default a contour.
    #[serde(default)]
    kind: Option<Kind>,
    /// Pocket only.
    stepover: Option<f64>,
    /// Contour only.
    side: Option<Side>,
    /// Climb milling; by default yes (contour and pocket).
    climb: Option<bool>,
    /// Material left on the wall (mm); by default 0 (contour and pocket).
    stock_to_leave: Option<f64>,
    /// Steepest ramp into each depth pass (degrees, 0..=45); 0 plunges (contour and pocket).
    ramp_angle: Option<f64>,
    /// Lead-in/out arc radius (mm); 0 plunges straight down (contour only).
    lead_radius: Option<f64>,
    /// Holding tabs per loop (contour, outside only); 0: none.
    tabs: Option<u32>,
    /// Tab length along the wall (mm); by default the tool diameter.
    tab_width: Option<f64>,
    /// Tab height up from the cut's bottom (mm); by default a third of the depth.
    tab_height: Option<f64>,
    /// Material left on the floor (mm), for a finishing pass after this one.
    floor_stock: Option<f64>,
    /// The finishing pass (see [`crate::PocketInput`]).
    #[serde(default)]
    finish: bool,
    /// Pocket only: inner circles that are bores of the model are cleared over, not left as
    /// islands ([`crate::model::overmill_bores`]).
    #[serde(default)]
    overmill_bores: bool,
    /// Pocket and closed contour beside a wall: relieve every sharp inner corner (a dog bone).
    #[serde(default)]
    dogbone: bool,
    /// Pocket only: rest machining after a larger tool of this diameter (mm), see
    /// [`crate::PocketInput`].
    rest_after: Option<f64>,
    #[serde(default)]
    zero_x: f64,
    #[serde(default)]
    zero_y: f64,
    #[serde(default)]
    zero_z: f64,
    #[serde(flatten)]
    flat: Flat,
}

#[derive(Deserialize)]
pub(crate) struct SketchReply {
    #[serde(default)]
    pub(crate) status: Option<String>,
    pub(crate) plane: SketchPlane,
    pub(crate) curves: Vec<Value>,
    profiles: Vec<Profile>,
}

#[derive(Deserialize)]
pub(crate) struct SketchPlane {
    pub(crate) origin: [f64; 3],
    pub(crate) x_dir: [f64; 3],
    pub(crate) y_dir: [f64; 3],
}

#[derive(Deserialize)]
struct Profile {
    index: usize,
    curves: Vec<String>,
    #[serde(default)]
    holes: Vec<Vec<String>>,
}

/// From the sketch's plane to work XY.
pub(crate) struct Frame {
    pub(crate) origin: [f64; 3],
    pub(crate) x: [f64; 3],
    pub(crate) y: [f64; 3],
    /// +1 when the sketch's normal is +Z, −1 when it is −Z (the sketch is seen mirrored).
    pub(crate) hand: f64,
    pub(crate) zero: [f64; 2],
}

impl Frame {
    fn point(&self, p: Vec2) -> Vec2 {
        Vec2 {
            x: self.origin[0] + p.x * self.x[0] + p.y * self.y[0] - self.zero[0],
            y: self.origin[1] + p.x * self.x[1] + p.y * self.y[1] - self.zero[1],
        }
    }

    fn angle(&self, a: f64) -> f64 {
        let (s, c) = a.sin_cos();
        (c * self.x[1] + s * self.y[1]).atan2(c * self.x[0] + s * self.y[0])
    }

    pub(crate) fn seg(&self, s: Seg2) -> Seg2 {
        match s {
            Seg2::Line { a, b } => Seg2::Line { a: self.point(a), b: self.point(b) },
            Seg2::Arc { center, radius, start, sweep } => {
                Seg2::Arc { center: self.point(center), radius, start: self.angle(start), sweep: sweep * self.hand }
            }
            other => other,
        }
    }
}

fn at(curve: &Value, key: &str, id: &str) -> Result<Vec2, EntryError> {
    let p =
        curve.get(key).and_then(Value::as_array).ok_or_else(|| EntryError::host("sketch.inspect", format!("curve `{id}` has no solved `{key}`")))?;
    match (p.first().and_then(Value::as_f64), p.get(1).and_then(Value::as_f64)) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Ok(Vec2 { x, y }),
        _ => Err(EntryError::host("sketch.inspect", format!("curve `{id}`'s `{key}` is not two finite numbers"))),
    }
}

/// A sketch curve as one segment in the sketch's own coordinates.
pub(crate) fn segment(curve: &Value, id: &str) -> Result<Seg2, EntryError> {
    let kind = curve.get("type").and_then(Value::as_str).unwrap_or("?");
    match kind {
        "line" => Ok(Seg2::Line { a: at(curve, "start_at", id)?, b: at(curve, "end_at", id)? }),
        "circle" | "arc" => {
            let center = at(curve, "center_at", id)?;
            let radius = curve.get("radius").and_then(Value::as_f64);
            if kind == "circle" {
                let radius = radius.filter(|r| r.is_finite() && *r > 0.0).ok_or_else(|| refuse("sketch", format!("circle `{id}` has no radius")))?;
                return Ok(Seg2::Arc { center, radius, start: 0.0, sweep: TAU });
            }
            let (a, b) = (at(curve, "start_at", id)?, at(curve, "end_at", id)?);
            let radius = radius.unwrap_or(((a.x - center.x).powi(2) + (a.y - center.y).powi(2)).sqrt());
            if !(radius.is_finite() && radius > 0.0) {
                return Err(refuse("sketch", format!("arc `{id}` has no radius")));
            }
            // Sketch arcs run counter-clockwise from their start to their end.
            let start = (a.y - center.y).atan2(a.x - center.x);
            let end = (b.y - center.y).atan2(b.x - center.x);
            let mut sweep = (end - start).rem_euclid(TAU);
            if sweep < 1e-12 {
                sweep = TAU;
            }
            Ok(Seg2::Arc { center, radius, start, sweep })
        }
        other => Err(refuse("sketch", format!("curve `{id}` is a {other}; FCam takes lines, arcs and circles from a sketch for now"))),
    }
}

pub(crate) fn ends(s: &Seg2) -> (Vec2, Vec2) {
    match *s {
        Seg2::Line { a, b } => (a, b),
        Seg2::Arc { center, radius, start, sweep } => {
            let p = |t: f64| Vec2 { x: center.x + radius * t.cos(), y: center.y + radius * t.sin() };
            (p(start), p(start + sweep))
        }
        Seg2::Cubic { p0, p3, .. } => (p0, p3),
        Seg2::Conic { a, b, .. } => (a, b),
        Seg2::Bezier { n, p } => (p[0], p.get(usize::from(n)).copied().unwrap_or(p[0])),
    }
}

pub(crate) fn reversed(s: Seg2) -> Seg2 {
    match s {
        Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center, radius, start: start + sweep, sweep: -sweep },
        other => other,
    }
}

pub(crate) fn near(a: Vec2, b: Vec2) -> bool {
    (a.x - b.x).abs() <= SAME && (a.y - b.y).abs() <= SAME
}

/// Twice the signed area a segment adds to its loop's (Green's theorem): positive counter-clockwise.
fn area2(s: &Seg2) -> f64 {
    match *s {
        Seg2::Arc { center: c, radius: r, start, sweep } => {
            let end = start + sweep;
            r * r * sweep + r * (c.x * (end.sin() - start.sin()) - c.y * (end.cos() - start.cos()))
        }
        _ => {
            let (a, b) = ends(s);
            a.x * b.y - b.x * a.y
        }
    }
}

/// The curves `ids` as one closed loop in work XY, counter-clockwise when `outer`, else clockwise.
fn closed_loop(ids: &[String], curves: &BTreeMap<&str, &Value>, frame: &Frame, outer: bool) -> Result<Loop2, EntryError> {
    let mut segs = Vec::with_capacity(ids.len());
    for id in ids {
        let curve = curves
            .get(id.as_str())
            .ok_or_else(|| EntryError::host("sketch.inspect", format!("a profile names curve `{id}`, which it does not list")))?;
        segs.push(frame.seg(segment(curve, id)?));
    }
    if segs.is_empty() {
        return Err(EntryError::host("sketch.inspect", "a profile has no curves"));
    }
    let mut rest = segs.split_off(1);
    let mut chain = segs;
    let mut first_turned = false;
    let apart = || refuse("sketch", format!("the curves {} do not join end to end", ids.join(", ")));
    while !rest.is_empty() {
        let end = chain.last().map(|s| ends(s).1).ok_or_else(apart)?;
        if let Some(i) = rest.iter().position(|s| near(ends(s).0, end)) {
            chain.push(rest.remove(i));
        } else if let Some(i) = rest.iter().position(|s| near(ends(s).1, end)) {
            chain.push(reversed(rest.remove(i)));
        } else if let [only] = chain.as_mut_slice()
            && !first_turned
        {
            // The first curve may run the other way round the loop.
            *only = reversed(*only);
            first_turned = true;
        } else {
            return Err(apart());
        }
    }
    let (start, end) = (chain.first().map(|s| ends(s).0), chain.last().map(|s| ends(s).1));
    if !matches!((start, end), (Some(a), Some(b)) if near(a, b)) {
        return Err(refuse("sketch", format!("the curves {} do not close", ids.join(", "))));
    }
    let area: f64 = chain.iter().map(area2).sum();
    let ccw = area > 0.0;
    if ccw != outer {
        chain = chain.into_iter().rev().map(reversed).collect();
    }
    Ok(Loop2 { segs: chain })
}

/// The chosen profiles of a sketch as regions in work XY, and the height of its plane.
pub(crate) fn sketch_regions(host: &mut dyn Host, input: &SketchInput) -> Result<(Vec<Region2>, Vec<usize>, f64), EntryError> {
    let reply: SketchReply = host_reply("sketch.inspect", host.run("sketch.inspect", json!({"sketch": input.sketch}))?)?;
    if reply.status.as_deref().is_some_and(|s| s != "solved") {
        return Err(refuse("sketch", format!("`{}` is not solved; solve it first", input.sketch)));
    }
    let p = &reply.plane;
    let normal = [
        p.x_dir[1] * p.y_dir[2] - p.x_dir[2] * p.y_dir[1],
        p.x_dir[2] * p.y_dir[0] - p.x_dir[0] * p.y_dir[2],
        p.x_dir[0] * p.y_dir[1] - p.x_dir[1] * p.y_dir[0],
    ];
    if !normal.iter().chain(&p.origin).all(|v| v.is_finite()) || normal[2].abs() < 1.0 - AXIS_TOL {
        return Err(refuse("sketch", format!("`{}` does not lie flat (parallel to XY); FCam cuts along Z", input.sketch)));
    }
    let frame = Frame { origin: p.origin, x: p.x_dir, y: p.y_dir, hand: normal[2].signum(), zero: [input.zero_x, input.zero_y] };
    let curves: BTreeMap<&str, &Value> = reply.curves.iter().filter_map(|c| Some((c.get("id")?.as_str()?, c))).collect();
    let wanted: Option<Vec<usize>> = match input.profiles.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(list) => Some(
            list.split([',', ' ', ';'])
                .filter(|s| !s.is_empty())
                .map(|s| s.parse::<usize>().map_err(|_| refuse("profiles", format!("`{s}` is not a profile number; give them as `0, 2`"))))
                .collect::<Result<_, _>>()?,
        ),
    };
    if reply.profiles.is_empty() {
        return Err(refuse("sketch", format!("`{}` has no closed profile", input.sketch)));
    }
    if let Some(w) = &wanted
        && let Some(missing) = w.iter().find(|i| !reply.profiles.iter().any(|p| p.index == **i))
    {
        return Err(refuse("profiles", format!("`{}` has no profile {missing}; it has 0 to {}", input.sketch, reply.profiles.len() - 1)));
    }
    let mut regions = Vec::new();
    let mut used = Vec::new();
    for profile in reply.profiles.iter().filter(|p| wanted.as_ref().is_none_or(|w| w.contains(&p.index))) {
        let outer = closed_loop(&profile.curves, &curves, &frame, true)?;
        let holes = profile.holes.iter().map(|h| closed_loop(h, &curves, &frame, false)).collect::<Result<_, _>>()?;
        regions.push(Region2 { outer, holes });
        used.push(profile.index);
    }
    Ok((regions, used, p.origin[2] - input.zero_z))
}

/// What the `sketch` entry cuts: closed regions, or open chains of curves.
pub(crate) enum Shape {
    Closed(Vec<Region2>),
    Open(Vec<OpenPath>),
}

/// Most curves one completed chain takes from a sketch.
const MAX_CHAIN: usize = 1_000;

/// The chosen curves or profiles of the sketch as the shape to cut, what was used (`profiles`
/// or `curves`, for the reply), and the height of the sketch's plane.
fn sketch_shape(host: &mut dyn Host, input: &SketchInput) -> Result<(Shape, (&'static str, Value), f64), EntryError> {
    let list = input.curves.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let Some(list) = list else {
        if input.close_open {
            return Err(refuse("close_open", "„Offene Kontur schließen“ gilt nur für gewählte Skizzenkurven, nicht für ganze Profile"));
        }
        let (regions, used, plane_z) = sketch_regions(host, input)?;
        return Ok((Shape::Closed(regions), ("profiles", json!(used)), plane_z));
    };
    if input.profiles.as_deref().is_some_and(|p| !p.trim().is_empty()) {
        return Err(refuse("curves", "Kurven und Profile gewählt; wähle nur Kurven oder nur Profile"));
    }
    let (reply, frame, plane_z) = crate::slot::inspect_sketch(host, &input.sketch, [input.zero_x, input.zero_y, input.zero_z])?;
    let (shape, used) = curve_shape(&reply, &frame, input, list)?;
    Ok((shape, ("curves", json!(used)), plane_z))
}

/// The curves `list` of a sketch, completed (see [`complete`]) and chained end to end. A chain
/// that closes is the sketch's profile of the same curves, with its islands (a chosen chain that
/// is an island of another chosen one stays an island), or else a profile of its own. A chain
/// that stays open is closed by a line with `close_open`, else it is an open contour. Closed and
/// open chains in one operation are refused: they are cut differently.
pub(crate) fn curve_shape(reply: &SketchReply, frame: &Frame, input: &SketchInput, list: &str) -> Result<(Shape, Vec<String>), EntryError> {
    let sketch = &input.sketch;
    let by_id: BTreeMap<&str, &Value> = reply.curves.iter().filter_map(|c| Some((c.get("id")?.as_str()?, c))).collect();
    let mut ids: Vec<String> = Vec::new();
    for part in list.split([',', ' ', ';']).filter(|s| !s.is_empty()) {
        if !by_id.contains_key(part) {
            return Err(refuse("curves", format!("`{sketch}` hat keine Kurve `{part}`; neu auswählen")));
        }
        if !ids.iter().any(|id| id == part) {
            ids.push(part.to_owned());
        }
    }
    if ids.is_empty() {
        return Err(refuse("curves", "keine Kurve gewählt"));
    }
    if input.complete.unwrap_or(true) {
        ids = complete(reply, ids)?;
    }
    if ids.len() > MAX_CHAIN {
        return Err(refuse("curves", format!("höchstens {MAX_CHAIN} Kurven, es sind {}", ids.len())));
    }
    let mut rest = Vec::with_capacity(ids.len());
    for id in &ids {
        let curve = by_id.get(id.as_str()).ok_or_else(|| refuse("curves", format!("`{sketch}` hat keine Kurve `{id}`")))?;
        rest.push((id.clone(), frame.seg(segment(curve, id)?)));
    }
    let (paths, used) = crate::slot::chain(rest)?;
    let set = |v: &[String]| v.iter().cloned().collect::<BTreeSet<String>>();
    let mut groups = Vec::with_capacity(paths.len());
    let mut k = 0;
    for path in &paths {
        groups.push(used[k..k + path.segs.len()].to_vec());
        k += path.segs.len();
    }
    let mut profiles: Vec<&Profile> = Vec::new();
    let mut loose: Vec<(Vec<Seg2>, BTreeSet<String>)> = Vec::new();
    let mut open: Vec<OpenPath> = Vec::new();
    for (path, group) in paths.into_iter().zip(&groups) {
        let (Some(first), Some(last)) = (path.segs.first(), path.segs.last()) else { continue };
        let (start, end) = (ends(first).0, ends(last).1);
        if near(start, end) {
            match reply.profiles.iter().find(|p| set(&p.curves) == set(group)) {
                Some(p) => profiles.push(p),
                None => loose.push((path.segs, set(group))),
            }
        } else if input.close_open {
            let mut segs = path.segs;
            segs.push(Seg2::Line { a: end, b: start });
            loose.push((segs, set(group)));
        } else {
            open.push(path);
        }
    }
    // A chosen chain that is the island of another chosen profile is left standing as its island.
    let islands: Vec<BTreeSet<String>> = profiles.iter().flat_map(|p| p.holes.iter().map(|h| set(h))).collect();
    profiles.retain(|p| !islands.contains(&set(&p.curves)));
    loose.retain(|(_, ids)| !islands.contains(ids));
    let mut regions = Vec::new();
    for p in profiles {
        let outer = closed_loop(&p.curves, &by_id, frame, true)?;
        let holes = p.holes.iter().map(|h| closed_loop(h, &by_id, frame, false)).collect::<Result<_, _>>()?;
        regions.push(Region2 { outer, holes });
    }
    for (segs, _) in loose {
        regions.push(Region2 { outer: oriented(segs, true), holes: Vec::new() });
    }
    match (regions.is_empty(), open.is_empty()) {
        (false, false) => Err(refuse(
            "curves",
            "gewählt sind geschlossene und offene Konturen; lege sie als zwei Bearbeitungen an oder hake „Offene Kontur schließen“ an",
        )),
        (_, true) => Ok((Shape::Closed(regions), used)),
        (true, false) => Ok((Shape::Open(open), used)),
    }
}

/// `ids` and every line and arc of the sketch (not construction) that joins them end to end,
/// where exactly two curves meet: from a chosen curve on to the next, until the chain closes,
/// ends, or meets a point where three or more curves meet. The chosen curves come first, in
/// their order, so the first one still sets the chain's direction.
pub(crate) fn complete(reply: &SketchReply, mut ids: Vec<String>) -> Result<Vec<String>, EntryError> {
    let mut free: Vec<(String, (Vec2, Vec2))> = Vec::new();
    for c in &reply.curves {
        let construction = c.get("construction").and_then(Value::as_bool).unwrap_or(false);
        let kind = c.get("type").and_then(Value::as_str);
        let Some(id) = c.get("id").and_then(Value::as_str) else { continue };
        if construction || !matches!(kind, Some("line") | Some("arc")) {
            continue;
        }
        free.push((id.to_owned(), ends(&segment(c, id)?)));
    }
    while ids.len() < MAX_CHAIN {
        let mut next = None;
        'find: for id in &ids {
            let Some((_, (a, b))) = free.iter().find(|(f, _)| f == id) else { continue };
            for p in [*a, *b] {
                let touching: Vec<&String> = free.iter().filter(|(_, (x, y))| near(*x, p) || near(*y, p)).map(|(f, _)| f).collect();
                if touching.len() != 2 {
                    continue;
                }
                if let Some(other) = touching.into_iter().find(|f| *f != id)
                    && !ids.contains(other)
                {
                    next = Some(other.clone());
                    break 'find;
                }
            }
        }
        match next {
            Some(id) => ids.push(id),
            None => break,
        }
    }
    Ok(ids)
}

/// A closed chain as a loop, counter-clockwise when `outer`, else clockwise.
fn oriented(segs: Vec<Seg2>, outer: bool) -> Loop2 {
    let area: f64 = segs.iter().map(area2).sum();
    if (area > 0.0) == outer { Loop2 { segs } } else { Loop2 { segs: segs.into_iter().rev().map(reversed).collect() } }
}

/// The fields the flat `contour` and `pocket` plans take, for the chosen shape; the regions go in
/// for a closed shape, an open one comes back on its own.
fn sketch_input(
    host: &mut dyn Host,
    input: &mut SketchInput,
) -> Result<(serde_json::Map<String, Value>, Option<Vec<OpenPath>>, (&'static str, Value)), EntryError> {
    let (shape, used, plane_z) = sketch_shape(host, input)?;
    let part_top = highest_point(host)? - input.zero_z;
    // "Tiefe bis" on the sketch plane itself: the plane is the floor, cut from the part's top.
    let default_top = input.flat.top_over(plane_z, part_top, input.zero_z)?;
    input.flat.resolve_bottom(default_top, input.zero_z)?;
    let mut map = input.flat.common_at(default_top, 600.0, 12000.0)?;
    let top = map.get("top").and_then(Value::as_f64).unwrap_or(default_top);
    map.insert("clearance".into(), json!(part_top.max(top) + CLEARANCE_GAP));
    let open = match shape {
        Shape::Closed(regions) => {
            map.insert("regions".into(), serde_json::to_value(&regions).map_err(|e| refuse("sketch", e.to_string()))?);
            None
        }
        Shape::Open(paths) => Some(paths),
    };
    map.insert("stepdown".into(), json!(input.stepdown.unwrap_or(input.flat.depth)));
    crate::finishing(&mut map, input.finish, input.floor_stock);
    Ok((map, open, used))
}

/// `sketch`: a sketch's profiles cut as a contour or cleared as a pocket, by `kind` (by default a
/// contour). `fixed` is the kind an old entry's name gives (`sketch-pocket`, `sketch-contour`): it
/// wins over `kind`, and that entry keeps refusing the other kind's field. The grouped entry
/// ignores it, because the dialog sends the defaults of both kinds.
pub(crate) fn sketch(host: &mut dyn Host, input: SketchInput, fixed: Option<Kind>) -> Result<Value, EntryError> {
    post_planned(sketch_plan(host, input, fixed)?)
}

/// [`sketch`] before posting.
pub(crate) fn sketch_plan(host: &mut dyn Host, input: SketchInput, fixed: Option<Kind>) -> Result<Planned, EntryError> {
    match fixed.or(input.kind).unwrap_or(Kind::Contour) {
        Kind::Contour => sketch_contour_plan(host, input, fixed.is_some()),
        Kind::Pocket => sketch_pocket_plan(host, input, fixed.is_some()),
    }
}

fn sketch_pocket_plan(host: &mut dyn Host, mut input: SketchInput, strict: bool) -> Result<Planned, EntryError> {
    if strict && input.side.is_some() {
        return Err(refuse("side", "a pocket has no side; it is a contour's"));
    }
    let (mut map, open, used) = sketch_input(host, &mut input)?;
    if open.is_some() {
        return Err(refuse("close_open", "eine offene Kontur ist keine Tasche; „Offene Kontur schließen“ anhaken oder als Kontur fräsen"));
    }
    if let Some(stepover) = input.stepover {
        map.insert("stepover".into(), json!(stepover));
    }
    map.insert("name".into(), json!(format!("{} pocket", input.sketch)));
    let opts = MillingOptions::new(
        input.climb,
        input.stock_to_leave,
        input.ramp_angle,
        input.lead_radius,
        input.tabs,
        input.tab_width,
        input.tab_height,
        Kind::Pocket,
        Side::Outside,
        input.flat.depth,
        input.flat.tool_diameter,
    )?;
    opts.apply_common(&mut map);
    map.insert("dogbone".into(), json!(input.dogbone));
    // `PocketInput` takes the ramp angle in degrees and converts it itself.
    map.insert("ramp_angle".into(), json!(opts.ramp_angle));
    if let Some(prior) = input.rest_after {
        map.insert("rest_after".into(), json!(prior));
    }
    let overmilled = if input.overmill_bores { Some(overmill_bores(host, &mut map, [input.zero_x, input.zero_y, input.zero_z])?) } else { None };
    let mut planned = pocket_plan(self::input(Value::Object(map))?).map_err(|e| remap_fit(e, &opts))?;
    planned.extra.insert(used.0.into(), used.1);
    if let Some((dropped, kept)) = overmilled {
        planned.extra.insert("overmilled_bores".into(), json!({"cleared": dropped, "islands": kept}));
    }
    Ok(planned)
}

fn sketch_contour_plan(host: &mut dyn Host, mut input: SketchInput, strict: bool) -> Result<Planned, EntryError> {
    if strict && input.stepover.is_some() {
        return Err(refuse("stepover", "a contour has no stepover; it is a pocket's"));
    }
    let (mut map, open, used) = sketch_input(host, &mut input)?;
    if let Some(paths) = open {
        return sketch_open_plan(map, &input, &paths, used);
    }
    let side = input.side.unwrap_or(Side::Outside);
    if input.dogbone && side == Side::On {
        return Err(refuse("dogbone", "auf der Linie hat die Kontur keine Wand: ein Eckenfreischnitt braucht „Außen“ oder „Innen“"));
    }
    map.insert("side".into(), json!(side));
    map.insert("dogbone".into(), json!(input.dogbone));
    map.insert("name".into(), json!(format!("{} contour", input.sketch)));
    let opts = MillingOptions::new(
        input.climb,
        input.stock_to_leave,
        input.ramp_angle,
        input.lead_radius,
        input.tabs,
        input.tab_width,
        input.tab_height,
        Kind::Contour,
        side,
        input.flat.depth,
        input.flat.tool_diameter,
    )?;
    opts.apply_common(&mut map);
    let contour: ContourInput = self::input(Value::Object(map))?;
    // With ramp, lead arcs or tabs the plan goes through `contour_with_tabs`; otherwise the flat
    // `contour_plan` keeps today's program byte for byte.
    let mut planned = if opts.has_contour_extras() {
        contour_plan_opts(contour, &opts).map_err(|e| remap_fit(e, &opts))?
    } else {
        contour_plan(contour).map_err(|e| remap_fit(e, &opts))?
    };
    planned.extra.insert(used.0.into(), used.1);
    Ok(planned)
}

/// Open chains of a sketch cut as open contours, the tool on `open_side`. Tabs and a ramp are a
/// closed contour's; a lead arc brings the tool on and off at the chain's ends.
fn sketch_open_plan(
    mut map: serde_json::Map<String, Value>,
    input: &SketchInput,
    paths: &[OpenPath],
    used: (&'static str, Value),
) -> Result<Planned, EntryError> {
    if input.tabs.is_some_and(|t| t > 0) {
        return Err(refuse("tabs", "Stege gehen nur an einer geschlossenen Kontur"));
    }
    if input.ramp_angle.is_some_and(|r| r > 0.0) {
        return Err(refuse("ramp_angle", "an einer offenen Kontur taucht FCam senkrecht ein; Rampe leer lassen oder 0"));
    }
    if input.dogbone {
        return Err(refuse("dogbone", "ein Eckenfreischnitt geht nur an einer geschlossenen Kontur oder Tasche"));
    }
    let opts = MillingOptions::new(
        input.climb,
        input.stock_to_leave,
        input.ramp_angle,
        input.lead_radius,
        None,
        None,
        None,
        Kind::Contour,
        Side::Outside,
        input.flat.depth,
        input.flat.tool_diameter,
    )?;
    opts.apply_common(&mut map);
    map.insert("name".into(), json!(format!("{} open contour", input.sketch)));
    let contour: ContourInput = self::input(Value::Object(map))?;
    let side = input.open_side.and_then(SideChoice::fixed).unwrap_or(OpenSide::Left);
    // The sketch's chains are in work coordinates, so the start point is too.
    let start = crate::open_start::start_point(input.start_x, input.start_y, [input.zero_x, input.zero_y])?;
    let mut paths = paths.to_vec();
    if let Some(at) = start {
        for path in &mut paths {
            crate::open_start::orient(path, at)?;
        }
    }
    let mut planned = crate::contour_open_plan(contour, &paths, side, &opts.leads(), start.is_some()).map_err(|e| remap_fit(e, &opts))?;
    planned.extra.insert(used.0.into(), used.1);
    planned.extra.insert("open".into(), json!(paths.len()));
    Ok(planned)
}

#[cfg(test)]
pub(crate) mod tests;
