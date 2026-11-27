//! Model edges or one model face, machined exactly like the `sketch` entry: a contour or a
//! pocket. `model.edges` gives each edge's `index`, `name`, `mid`, `length`, `start` and `end`
//! in model mm; each edge is reconstructed exactly — a line when the chord equals the length and
//! `mid` lies on the segment, a circular arc through `start`/`mid`/`end` when its arc length
//! equals the length, a full circle when `start` equals `end` — with no fitting. The chosen
//! edges must lie flat in XY at one Z, join into closed loops, and are planned through the same
//! `contour_plan`/`pocket_plan` path as the `sketch` entry, so readback, compensation, leads and
//! tabs behave identically. Work coordinates are model coordinates less the work zero.

use std::f64::consts::TAU;

use fcam_core::Side;
use serde::Deserialize;
use serde_json::{Value, json};
use solidcore_record::{Loop2, Region2, Seg2, Vec2};

use super::model::{MillingOptions, contour_plan_opts, ends, highest_point, host_reply, near, remap_fit, reversed};
use super::slot::{chain, mm};
use super::{ContourInput, EntryError, Flat, Host, Kind, Planned, contour_plan, input, pocket_plan, post_planned, refuse};

/// Points closer than this are the same (mm).
const SAME: f64 = 0.001;
/// Most edges one call machines.
const MAX_EDGES: usize = 2_000;
/// Above the highest body, the height the tool travels at (mm).
const CLEARANCE_GAP: f64 = 10.0;

/// The keys of [`ModelEdgesInput`] besides [`Flat`]'s: every key of [`model::SKETCH_KEYS`] except
/// `sketch`, plus `body`, `edges`, `edge_names` and `face`.
pub(crate) const MODEL_EDGES_KEYS: &[&str] = &[
    "body",
    "edges",
    "edge_names",
    "face",
    "profiles",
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
    "zero_x",
    "zero_y",
    "zero_z",
];

/// Machining model edges or one model face, with the `sketch` entry's machining fields.
#[derive(Deserialize)]
pub(crate) struct ModelEdgesInput {
    /// The body whose edges are machined.
    body: String,
    /// Edge indices (`"3, 7, 12"`); exactly one of `edges` and `face`.
    edges: Option<String>,
    /// The edges' names from `model.edges`, one per index, as FCam records them when the edges
    /// are picked (0.21 on). When given, a name decides which edge is meant: an edge the model
    /// numbers differently now is still found, and one the model no longer has is refused, so
    /// a changed model never has another edge machined in its place.
    #[serde(default)]
    edge_names: Option<Vec<String>>,
    /// A face name from `model.faces`, or several: every edge around each, each face its own
    /// outline (0.37: several pocket floors at one height).
    face: Option<FaceNames>,
    /// Accepted because the grouped `sketch` entry's key list has it; ignored here.
    profiles: Option<String>,
    stepdown: Option<f64>,
    /// Contour or pocket; by default a contour.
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
    #[serde(default)]
    zero_x: f64,
    #[serde(default)]
    zero_y: f64,
    #[serde(default)]
    zero_z: f64,
    #[serde(flatten)]
    flat: Flat,
}

/// One face name or several, as the `face` field takes them.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum FaceNames {
    One(String),
    Many(Vec<String>),
}

impl FaceNames {
    /// The names given, trimmed, without empty ones and repeats.
    fn names(&self) -> Vec<String> {
        let all: Vec<&String> = match self {
            FaceNames::One(name) => vec![name],
            FaceNames::Many(names) => names.iter().collect(),
        };
        let mut out: Vec<String> = Vec::new();
        for name in all.into_iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
            if !out.iter().any(|o| o == name) {
                out.push(name.to_owned());
            }
        }
        out
    }
}

/// One outline from joined edges: the largest closed loop runs counter-clockwise as the outline,
/// the others clockwise as its islands, as the `sketch` entry treats holes. Also the edges used.
fn region_of(rest: Vec<(String, Seg2)>) -> Result<(Region2, Vec<String>), EntryError> {
    // Join end to end into closed loops; an open chain is refused naming its loose end.
    let (paths, used) = chain(rest)?;
    let mut loops: Vec<(f64, Loop2)> = Vec::with_capacity(paths.len());
    for path in &paths {
        let (Some(first), Some(last)) = (path.segs.first(), path.segs.last()) else {
            return Err(refuse("edges", "leere Kette"));
        };
        let (start, end) = (ends(first).0, ends(last).1);
        if !near(start, end) {
            return Err(refuse("edges", format!("offen bei {} {}", mm(start.x), mm(start.y))));
        }
        let area: f64 = path.segs.iter().map(area2).sum();
        let mut segs = path.segs.clone();
        if area < 0.0 {
            segs = segs.into_iter().rev().map(reversed).collect();
        }
        loops.push((area.abs(), Loop2 { segs }));
    }
    loops.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut loops = loops.into_iter();
    let outer = loops.next().map(|(_, lp)| lp).ok_or_else(|| refuse("edges", "keine geschlossene Kontur aus den Kanten"))?;
    let holes = loops
        .map(|(_, mut lp)| {
            let area: f64 = lp.segs.iter().map(area2).sum();
            if area > 0.0 {
                lp.segs = lp.segs.into_iter().rev().map(reversed).collect();
            }
            lp
        })
        .collect();
    Ok((Region2 { outer, holes }, used))
}

#[derive(Deserialize)]
struct EdgeList {
    edges: Vec<EdgeRow>,
}

/// One edge as `model.edges` gives it.
#[derive(Clone, Deserialize)]
struct EdgeRow {
    index: usize,
    #[serde(default)]
    name: Option<String>,
    mid: [f64; 3],
    length: f64,
    #[serde(default)]
    start: Option<[f64; 3]>,
    #[serde(default)]
    end: Option<[f64; 3]>,
}

/// The recorded edges by their names: each name must be exactly one of the body's edges now. The
/// index beside it is what the edge was numbered when it was picked; the model may number it
/// differently since, and the name decides.
fn named_edges<'a>(rows: &'a [EdgeRow], body: &str, indices: &[usize], names: &[String]) -> Result<Vec<&'a EdgeRow>, EntryError> {
    if names.len() != indices.len() {
        return Err(refuse("edges", format!("{} Kantennummern, aber {} Kantennamen; die Kanten neu auswählen", indices.len(), names.len())));
    }
    let mut chosen = Vec::with_capacity(names.len());
    for (index, name) in indices.iter().zip(names) {
        let mut found = rows.iter().filter(|r| r.name.as_deref() == Some(name.as_str()));
        match (found.next(), found.next()) {
            (Some(row), None) => chosen.push(row),
            (None, _) => {
                return Err(refuse(
                    "edges",
                    format!(
                        "die gewählte Kante {index} (`{name}`) gibt es in `{body}` nicht mehr: das Modell hat sich geändert; die Kanten neu auswählen"
                    ),
                ));
            }
            (Some(_), Some(_)) => {
                return Err(refuse("edges", format!("`{body}` hat mehrere Kanten namens `{name}`; die Kanten neu auswählen")));
            }
        }
    }
    Ok(chosen)
}

/// The `sketch` entry with `edges` or `face` given: contour or pocket from model edges or a model
/// face.
pub(crate) fn model_edges(host: &mut dyn Host, input: ModelEdgesInput) -> Result<Value, EntryError> {
    post_planned(model_edges_plan(host, input)?)
}

/// [`model_edges`] before posting.
pub(crate) fn model_edges_plan(host: &mut dyn Host, mut input: ModelEdgesInput) -> Result<Planned, EntryError> {
    let zero = [input.zero_x, input.zero_y, input.zero_z];
    if zero.iter().any(|v| !v.is_finite()) {
        return Err(refuse("zero_x", "the work zero must be three finite numbers"));
    }
    let _ = &input.profiles; // accepted for the grouped key list, not used here
    let given_edges = input.edges.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let given_faces: Vec<String> = input.face.as_ref().map(FaceNames::names).unwrap_or_default();
    match (given_edges, given_faces.is_empty()) {
        (Some(_), false) | (None, true) => return Err(refuse("edges", "genau eine von `edges` oder `face` angeben")),
        _ => {}
    }
    if input.body.trim().is_empty() {
        return Err(refuse("body", "den Körper angeben (z. B. Body1)"));
    }
    let reply: EdgeList = host_reply("model.edges", host.run("model.edges", json!({"body": input.body}))?)?;
    if reply.edges.is_empty() {
        return Err(refuse("body", format!("`{}` hat keine Kanten", input.body)));
    }
    let by_index: std::collections::BTreeMap<usize, &EdgeRow> = reply.edges.iter().map(|e| (e.index, e)).collect();

    // The chosen edges: the indices given (one outline with its islands), or every edge around
    // each face (each face its own outline, so several pocket floors give several pockets).
    let groups: Vec<Vec<&EdgeRow>> = match given_edges {
        Some(list) => {
            let mut indices = Vec::new();
            for part in list.split([',', ' ', ';']).filter(|s| !s.is_empty()) {
                let index: usize =
                    part.parse().map_err(|_| refuse("edges", format!("`{part}` ist keine Kantennummer; sie sind z. B. `3, 7, 12`")))?;
                indices.push(index);
            }
            let rows = match input.edge_names.as_deref() {
                Some(names) => named_edges(&reply.edges, &input.body, &indices, names)?,
                None => {
                    let mut rows = Vec::new();
                    for index in indices {
                        rows.push(*by_index.get(&index).ok_or_else(|| {
                            refuse("edges", format!("Kante {index} gibt es nicht; `{}` hat 0 bis {}", input.body, reply.edges.len() - 1))
                        })?);
                    }
                    rows
                }
            };
            vec![rows]
        }
        None => {
            let mut groups = Vec::with_capacity(given_faces.len());
            for face in &given_faces {
                let rows: Vec<&EdgeRow> = reply
                    .edges
                    .iter()
                    .filter(|e| e.name.as_deref().is_some_and(|n| n.split('|').any(|part| face_part(part).contains(face.as_str()))))
                    .collect();
                if rows.is_empty() {
                    return Err(refuse("face", format!("keine Kante von `{}` um die Fläche `{face}`", input.body)));
                }
                groups.push(rows);
            }
            groups
        }
    };
    let count: usize = groups.iter().map(Vec::len).sum();
    if count > MAX_EDGES {
        return Err(refuse("edges", format!("höchstens {MAX_EDGES} Kanten, es sind {count}")));
    }

    let mut plane_z: Option<f64> = None;
    let mut regions: Vec<Region2> = Vec::with_capacity(groups.len());
    let mut used = Vec::new();
    // The body's faces, read once when an edge needs its cylinder.
    let mut faces: Option<Vec<FaceRow>> = None;
    for chosen in &groups {
        // Reconstruct every edge exactly, and check all points lie at one Z.
        let mut rest: Vec<(String, Seg2)> = Vec::with_capacity(chosen.len());
        for row in chosen {
            let zs = [row.start.as_ref().map(|p| p[2]), row.end.as_ref().map(|p| p[2]), Some(row.mid[2])];
            let Some(first) = zs.iter().flatten().next() else {
                return Err(refuse("edges", format!("Kante {} hat keine Punkte", row.index)));
            };
            if zs.iter().flatten().any(|z| (z - first).abs() > SAME) {
                return Err(refuse(
                    "edges",
                    format!(
                        "Kante {} liegt nicht in der XY-Ebene (Z {first} bis Z {})",
                        row.index,
                        zs.iter().flatten().copied().fold(f64::NEG_INFINITY, f64::max)
                    ),
                ));
            }
            match plane_z {
                None => plane_z = Some(*first),
                Some(z) if (z - first).abs() > SAME => {
                    let what = if given_faces.len() > 1 { "die gewählten Flächen liegen nicht auf einer Höhe" } else { "die anderen" };
                    return Err(refuse("edges", format!("Kante {} liegt bei Z {first}, {what} bei Z {z}", row.index)));
                }
                _ => {}
            }
            let seg = match edge_seg(row) {
                Ok(seg) => seg,
                Err(refused) => {
                    let faces = faces.get_or_insert_with(|| {
                        host.run("model.faces", json!({"body": input.body}))
                            .ok()
                            .and_then(|v| host_reply::<FaceList>("model.faces", v).ok())
                            .map_or_else(Vec::new, |l| l.faces)
                    });
                    cylinder_seg(row, faces).ok_or(refused)?
                }
            };
            rest.push((row.index.to_string(), seg));
        }
        let (region, joined) = region_of(rest)?;
        regions.push(region);
        used.extend(joined);
    }
    let plane_z = plane_z.ok_or_else(|| refuse("edges", "keine Kante ausgewählt"))?;
    // Work coordinates and the plan, exactly as the `sketch` entry builds them.
    let zxy = [zero[0], zero[1]];
    let regions: Vec<Region2> = regions
        .into_iter()
        .map(|r| Region2 {
            outer: Loop2 { segs: r.outer.segs.into_iter().map(|s| sub_seg(s, zxy)).collect() },
            holes: r.holes.into_iter().map(|h| Loop2 { segs: h.segs.into_iter().map(|s| sub_seg(s, zxy)).collect() }).collect(),
        })
        .collect();
    let plane_z = plane_z - zero[2];
    let part_top = highest_point(host)? - zero[2];
    // Faces picked down to themselves ("Tiefe bis" on the faces' own height): they are pocket
    // floors, cut from the top of the part. Otherwise the faces' height is the top, as before.
    let floors = !given_faces.is_empty() && input.flat.top.is_none() && input.flat.bottom_z.is_some_and(|z| ((z - zero[2]) - plane_z).abs() <= SAME);
    let default_top = if floors { part_top } else { plane_z };
    input.flat.resolve_bottom(default_top, zero[2])?;
    let mut map = input.flat.common_at(default_top, 600.0, 12000.0)?;
    let top = map.get("top").and_then(Value::as_f64).unwrap_or(default_top);
    map.insert("clearance".into(), json!(part_top.max(top) + CLEARANCE_GAP));
    map.insert("regions".into(), serde_json::to_value(&regions).map_err(|e| refuse("edges", e.to_string()))?);
    map.insert("stepdown".into(), json!(input.stepdown.unwrap_or(input.flat.depth)));
    crate::finishing(&mut map, input.finish, input.floor_stock);
    let kind = input.kind.unwrap_or(Kind::Contour);
    let side = input.side.unwrap_or(Side::Outside);
    let opts = MillingOptions::new(
        input.climb,
        input.stock_to_leave,
        input.ramp_angle,
        input.lead_radius,
        input.tabs,
        input.tab_width,
        input.tab_height,
        kind,
        side,
        input.flat.depth,
        input.flat.tool_diameter,
    )?;
    opts.apply_common(&mut map);
    let mut planned = match kind {
        Kind::Contour => {
            map.insert("side".into(), json!(side));
            map.insert("name".into(), json!(format!("{} contour", input.body)));
            let contour: ContourInput = self::input(Value::Object(map))?;
            if opts.has_contour_extras() {
                contour_plan_opts(contour, &opts).map_err(|e| remap_fit(e, &opts))?
            } else {
                contour_plan(contour).map_err(|e| remap_fit(e, &opts))?
            }
        }
        Kind::Pocket => {
            if let Some(stepover) = input.stepover {
                map.insert("stepover".into(), json!(stepover));
            }
            map.insert("name".into(), json!(format!("{} pocket", input.body)));
            map.insert("ramp_angle".into(), json!(opts.ramp_angle));
            pocket_plan(self::input(Value::Object(map))?).map_err(|e| remap_fit(e, &opts))?
        }
    };
    match given_faces.as_slice() {
        [] => planned.extra.insert("edges".into(), json!(used)),
        [face] => planned.extra.insert("face".into(), json!(face)),
        faces => planned.extra.insert("face".into(), json!(faces)),
    };
    Ok(planned)
}

/// One edge as a segment in model XY, reconstructed exactly; anything else is refused naming the
/// edge's index.
fn edge_seg(row: &EdgeRow) -> Result<Seg2, EntryError> {
    let fail = || refuse("edges", format!("Kante {} ist weder Gerade noch Kreisbogen", row.index));
    let (p0, pm, p1) = points(row).ok_or_else(fail)?;
    let len = row.length;
    if !(len.is_finite() && len > 0.0) {
        return Err(fail());
    }
    // A line: the chord equals the length within 1e-6 relative, and mid lies on it within 0.001.
    if (dist(p0, p1) - len).abs() <= 1e-6 * len && dist_to_segment(pm, p0, p1) <= SAME {
        return Ok(Seg2::Line { a: p0, b: p1 });
    }
    // A full circle (start equals end; centre (start+mid)/2) or an arc through start, mid, end:
    // its arc length equals the length within 1e-4 relative.
    match arc_through(p0, pm, p1) {
        Some(Seg2::Arc { radius, sweep, .. }) if (radius * sweep.abs() - len).abs() <= 1e-4 * len => Ok(arc_through(p0, pm, p1).ok_or_else(fail)?),
        _ => Err(fail()),
    }
}

/// An edge's start, mid and end in model XY.
fn points(row: &EdgeRow) -> Option<(Vec2, Vec2, Vec2)> {
    let (s, e) = (row.start.as_ref()?, row.end.as_ref()?);
    Some((Vec2 { x: s[0], y: s[1] }, Vec2 { x: row.mid[0], y: row.mid[1] }, Vec2 { x: e[0], y: e[1] }))
}

/// The arc from `p0` through `pm` to `p1`, or the full circle through `p0` and `pm` when `p0` and
/// `p1` are the same point; `None` when there is none.
fn arc_through(p0: Vec2, pm: Vec2, p1: Vec2) -> Option<Seg2> {
    if dist(p0, p1) <= SAME {
        let c = (p0 + pm) * 0.5;
        let r = dist(p0, c);
        let start = (p0.y - c.y).atan2(p0.x - c.x);
        return (r > 1e-9).then_some(Seg2::Arc { center: c, radius: r, start, sweep: TAU });
    }
    let (c, r) = circumcircle(p0, pm, p1)?;
    let a0 = (p0.y - c.y).atan2(p0.x - c.x);
    let a1 = (p1.y - c.y).atan2(p1.x - c.x);
    let am = (pm.y - c.y).atan2(pm.x - c.x);
    let ccw_sweep = (a1 - a0).rem_euclid(TAU);
    let ccw = (am - a0).rem_euclid(TAU) <= ccw_sweep + 1e-12;
    let sweep = if ccw { ccw_sweep } else { -((a0 - a1).rem_euclid(TAU)) };
    (sweep.abs() >= 1e-12).then_some(Seg2::Arc { center: c, radius: r, start: a0, sweep })
}

/// The faces of a body as `model.faces` gives them; only the names and cylinders are read.
#[derive(Deserialize)]
struct FaceList {
    faces: Vec<FaceRow>,
}

#[derive(Deserialize)]
struct FaceRow {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    cylinder: Option<Cylinder>,
}

#[derive(Deserialize)]
struct Cylinder {
    axis: [f64; 3],
    origin: [f64; 3],
    radius: f64,
}

/// An edge [`edge_seg`] refused, as the arc of a cylinder face beside it. SolidCraft 0.50 gives
/// `model.edges` lengths from its tessellation, a little short of a curved edge's (an R5 quarter
/// circle 7.803 mm for 7.854), but `model.faces` gives the wall's cylinder exactly: the edge is
/// that arc when a face its name lists is a cylinder along Z with the radius and centre of the
/// circle through the edge's three points, and the length is no longer than the arc (FCam 0.37).
fn cylinder_seg(row: &EdgeRow, faces: &[FaceRow]) -> Option<Seg2> {
    let (p0, pm, p1) = points(row)?;
    let arc = arc_through(p0, pm, p1)?;
    let Seg2::Arc { center, radius, sweep, .. } = arc else { return None };
    if !(row.length.is_finite() && row.length > 0.0 && row.length <= radius * sweep.abs() * (1.0 + 1e-4)) {
        return None;
    }
    let name = row.name.as_deref()?;
    let beside = |face: &FaceRow| face.name.as_deref().is_some_and(|f| name.split('|').any(|part| face_part(part) == f));
    faces
        .iter()
        .filter(|f| beside(f))
        .filter_map(|f| f.cylinder.as_ref())
        .any(|cyl| {
            let [ax, ay, az] = cyl.axis;
            let norm = (ax * ax + ay * ay + az * az).sqrt();
            norm > 1e-12
                && (az.abs() / norm) >= 1.0 - 1e-6
                && (cyl.radius - radius).abs() <= SAME.max(1e-4 * radius)
                && dist(Vec2 { x: cyl.origin[0], y: cyl.origin[1] }, center) <= SAME
        })
        .then_some(arc)
}
/// The circle through three points as (centre, radius); `None` when they are collinear.
fn circumcircle(a: Vec2, b: Vec2, c: Vec2) -> Option<(Vec2, f64)> {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    if !d.is_finite() || d.abs() < 1e-12 {
        return None;
    }
    let a2 = a.x * a.x + a.y * a.y;
    let b2 = b.x * b.x + b.y * b.y;
    let c2 = c.x * c.x + c.y * c.y;
    let center =
        Vec2 { x: (a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d, y: (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d };
    let r = dist(a, center);
    (r.is_finite() && r > 1e-9).then_some((center, r))
}

/// One part of an edge's name, without the trailing `#n` a repeated name gets.
fn face_part(part: &str) -> &str {
    if let Some(i) = part.rfind('#') {
        let digits = &part[i + 1..];
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return &part[..i];
        }
    }
    part
}

fn dist(a: Vec2, b: Vec2) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// The distance from `p` to the segment `a`–`b`.
fn dist_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let d = b - a;
    let t = ((p.x - a.x) * d.x + (p.y - a.y) * d.y) / (d.x * d.x + d.y * d.y).max(1e-30);
    dist(p, a + d * t.clamp(0.0, 1.0))
}

/// `s` moved by the work zero's XY.
fn sub_seg(s: Seg2, zero: [f64; 2]) -> Seg2 {
    let sub = |v: Vec2| Vec2 { x: v.x - zero[0], y: v.y - zero[1] };
    match s {
        Seg2::Line { a, b } => Seg2::Line { a: sub(a), b: sub(b) },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: sub(center), radius, start, sweep },
        other => other,
    }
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

#[cfg(test)]
mod tests;
