//! Model edges or one model face, machined exactly like the `sketch` entry: a contour or a
//! pocket. `model.edges` gives each edge's `index`, `name`, `mid`, `length`, `start` and `end`
//! in model mm; each edge is reconstructed exactly — a line when the chord equals the length and
//! `mid` lies on the segment, a circular arc through `start`/`mid`/`end` when its arc length
//! equals the length, a full circle when `start` equals `end` — with no fitting. The chosen
//! edges must lie flat in XY at one Z, join into closed loops, and are planned through the same
//! `contour_plan`/`pocket_plan` path as the `sketch` entry, so readback, compensation, leads and
//! tabs behave identically. Work coordinates are model coordinates less the work zero.

use std::f64::consts::TAU;

use fcam_core::{OpenPath, OpenSide, Side};
use serde::Deserialize;
use serde_json::{Value, json};
use solidcore_record::{Loop2, Region2, Seg2, Vec2};

use super::model::{MillingOptions, contour_plan_opts, ends, highest_point, host_reply, near, remap_fit, reversed};
use super::open_start::SideChoice;
use super::slot::chain;
use super::{ContourInput, EntryError, Flat, Host, Kind, Planned, contour_plan, input, pocket_plan, post_planned, refuse};
use std::collections::BTreeMap;

/// Points closer than this are the same (mm).
const SAME: f64 = 0.001;
/// Most edges one call machines.
const MAX_EDGES: usize = 2_000;
/// An edge of a face above a picked face passing this near the middle of one of its edges, seen
/// from above, makes that edge a wall (mm).
const WALL_TOL: f64 = 0.01;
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
    /// With `edges`: each chosen edge takes the flat edges at its height that join it end to end
    /// where exactly two meet, so one picked edge stands for the outline it is on. By default yes.
    complete: Option<bool>,
    /// With `edges`: an open chain is closed by a line from its end back to its start.
    #[serde(default)]
    close_open: bool,
    /// The side of an open chain the tool runs on (see [`crate::open_start`]): seen from the
    /// start point when one is given, else in the direction the chain was joined; `auto` takes
    /// the side without material; by default left.
    open_side: Option<SideChoice>,
    /// Where an open chain's cut begins (model mm; `start_at` picked on the model).
    start_x: Option<f64>,
    start_y: Option<f64>,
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

/// One face name or several, as the `face` field takes them.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum FaceNames {
    One(String),
    Many(Vec<String>),
}

impl FaceNames {
    /// The names given, trimmed, without empty ones and repeats.
    pub(crate) fn names(&self) -> Vec<String> {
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

/// What joined edges make: outlines with their islands, or open chains.
enum Chains {
    Closed(Vec<Region2>),
    /// Open chains, each with its edges' indices in the order of its segments.
    Open(Vec<(OpenPath, Vec<String>)>),
}

/// Joined edges: closed loops become outlines (counter-clockwise) with the loops inside them as
/// their islands (clockwise), see [`nest`]; loops side by side are separate outlines, as the
/// `sketch` entry treats separate profiles. A chain that stays open is
/// closed by a line with `close_open`, else the chains are open contours; open and closed chains
/// together are refused. Also the edges used.
fn chains_of(rest: Vec<(String, Seg2)>, close_open: bool) -> Result<(Chains, Vec<String>), EntryError> {
    let (paths, used) = chain(rest)?;
    let mut closed: Vec<Vec<Seg2>> = Vec::with_capacity(paths.len());
    let mut open: Vec<(OpenPath, Vec<String>)> = Vec::new();
    // `chain` lists the edges path by path, each in the order of its segments.
    let mut ids = used.iter();
    for path in paths {
        let own: Vec<String> = ids.by_ref().take(path.segs.len()).cloned().collect();
        let (Some(first), Some(last)) = (path.segs.first(), path.segs.last()) else {
            return Err(refuse("edges", "leere Kette"));
        };
        let (start, end) = (ends(first).0, ends(last).1);
        if near(start, end) {
            closed.push(path.segs);
        } else if close_open {
            let mut segs = path.segs;
            segs.push(Seg2::Line { a: end, b: start });
            closed.push(segs);
        } else {
            open.push((path, own));
        }
    }
    if !open.is_empty() {
        if !closed.is_empty() {
            return Err(refuse(
                "edges",
                "gewählt sind geschlossene und offene Konturen; lege sie als zwei Bearbeitungen an oder hake „Offene Kontur schließen“ an",
            ));
        }
        return Ok((Chains::Open(open), used));
    }
    let mut loops: Vec<(f64, Loop2)> = Vec::with_capacity(closed.len());
    for segs in closed {
        let area: f64 = segs.iter().map(area2).sum();
        let mut segs = segs;
        if area < 0.0 {
            segs = segs.into_iter().rev().map(reversed).collect();
        }
        loops.push((area.abs(), Loop2 { segs }));
    }
    if loops.is_empty() {
        return Err(refuse("edges", "keine geschlossene Kontur aus den Kanten"));
    }
    Ok((Chains::Closed(nest(loops)), used))
}

/// Closed loops (counter-clockwise, with their areas) as regions: largest first, a loop inside
/// another region's outline, and not inside one of its islands, is an island of the smallest such
/// region (turned clockwise); every other loop is an outline of its own. So two contours side by
/// side are two regions, a loop inside an outline is its island, and a loop inside an island is
/// again an outline.
fn nest(mut loops: Vec<(f64, Loop2)>) -> Vec<Region2> {
    loops.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut regions: Vec<Region2> = Vec::new();
    for (_, lp) in loops {
        let Some(&first) = lp.segs.first() else { continue };
        let p = ends(&first).0;
        // Regions come largest first, so the last one around `p` is the smallest.
        let host = regions.iter().rposition(|r| encloses(&r.outer.segs, p) && !r.holes.iter().any(|h| encloses(&h.segs, p)));
        match host {
            Some(i) => regions[i].holes.push(Loop2 { segs: lp.segs.into_iter().rev().map(reversed).collect() }),
            None => regions.push(Region2 { outer: lp, holes: Vec::new() }),
        }
    }
    regions
}

/// Whether the closed loop `segs` winds around `p` (arcs walked in chords of at most 2°).
fn encloses(segs: &[Seg2], p: Vec2) -> bool {
    let turn = |a: Vec2, b: Vec2| {
        let (u, v) = (Vec2 { x: a.x - p.x, y: a.y - p.y }, Vec2 { x: b.x - p.x, y: b.y - p.y });
        (u.x * v.y - u.y * v.x).atan2(u.x * v.x + u.y * v.y)
    };
    let mut total = 0.0;
    for seg in segs {
        match *seg {
            Seg2::Arc { center, radius, start, sweep } => {
                let n = ((sweep.abs() / 2f64.to_radians()).ceil() as usize).max(1);
                let at = |t: f64| Vec2 { x: center.x + radius * t.cos(), y: center.y + radius * t.sin() };
                let mut prev = at(start);
                for i in 1..=n {
                    let q = at(start + sweep * i as f64 / n as f64);
                    total += turn(prev, q);
                    prev = q;
                }
            }
            ref s => {
                let (a, b) = ends(s);
                total += turn(a, b);
            }
        }
    }
    (total / TAU).round() != 0.0
}

/// `chosen` and the body's flat edges at height `z` that join them end to end where exactly two
/// such edges meet: from a chosen edge on to the next, until the chain closes, ends, or comes to
/// a point where three or more meet. The chosen edges come first, in their order.
fn complete_edges<'a>(all: &'a [EdgeRow], mut chosen: Vec<&'a EdgeRow>, z: f64) -> Vec<&'a EdgeRow> {
    let flat: Vec<(&EdgeRow, [f64; 3], [f64; 3])> = all
        .iter()
        .filter_map(|e| {
            let (a, b) = (e.start?, e.end?);
            let level = [a[2], b[2], e.mid[2]].iter().all(|v| (v - z).abs() <= SAME);
            // A full circle has one end only: it is a chain of its own.
            (level && !same(a, b)).then_some((e, a, b))
        })
        .collect();
    while chosen.len() < MAX_EDGES {
        let mut next = None;
        'find: for e in &chosen {
            let Some((_, a, b)) = flat.iter().find(|(f, _, _)| f.index == e.index) else { continue };
            for p in [*a, *b] {
                let touching: Vec<&EdgeRow> = flat.iter().filter(|(_, x, y)| same(*x, p) || same(*y, p)).map(|(f, _, _)| *f).collect();
                if touching.len() != 2 {
                    continue;
                }
                if let Some(other) = touching.into_iter().find(|f| f.index != e.index)
                    && !chosen.iter().any(|c| c.index == other.index)
                {
                    next = Some(other);
                    break 'find;
                }
            }
        }
        match next {
            Some(e) => chosen.push(e),
            None => break,
        }
    }
    chosen
}

/// Whether two model points are the same (within [`SAME`]).
fn same(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= SAME)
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
            let rows = match (input.complete.unwrap_or(true), rows.first().map(|r| r.start.map_or(r.mid[2], |p| p[2]))) {
                (true, Some(z)) => complete_edges(&reply.edges, rows, z),
                _ => rows,
            };
            vec![rows]
        }
        None => {
            let mut groups = Vec::with_capacity(given_faces.len());
            for face in &given_faces {
                let rows: Vec<&EdgeRow> = reply
                    .edges
                    .iter()
                    .filter(|e| e.name.as_deref().is_some_and(|n| name_parts(n).any(|part| face_part(part) == face.as_str())))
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
    let mut open: Vec<(OpenPath, Vec<String>)> = Vec::new();
    let mut used = Vec::new();
    // The body's faces, read once when an edge needs its cylinder or its wall.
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
                    let faces = faces.get_or_insert_with(|| body_faces(host, &input.body));
                    cylinder_seg(row, faces).ok_or(refused)?
                }
            };
            rest.push((row.index.to_string(), seg));
        }
        // A face's edges always close; only picked edges may stay open.
        let (chains, joined) = chains_of(rest, given_faces.is_empty() && input.close_open)?;
        match chains {
            Chains::Closed(found) => regions.extend(found),
            Chains::Open(paths) => open.extend(paths),
        }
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
    // Faces or edges picked down to their own height ("Tiefe bis" on it): they are floors, cut
    // from the top of the part (pocket floors, the base of a boss). Otherwise their height is the
    // top, as before. A top picked on the model counts as a given top.
    let default_top = input.flat.top_over(plane_z, part_top, zero[2])?;
    input.flat.resolve_bottom(default_top, zero[2])?;
    let mut map = input.flat.common_at(default_top, 600.0, 12000.0)?;
    let top = map.get("top").and_then(Value::as_f64).unwrap_or(default_top);
    map.insert("clearance".into(), json!(part_top.max(top) + CLEARANCE_GAP));
    if open.is_empty() {
        map.insert("regions".into(), serde_json::to_value(&regions).map_err(|e| refuse("edges", e.to_string()))?);
    }
    map.insert("stepdown".into(), json!(input.stepdown.unwrap_or(input.flat.depth)));
    crate::finishing(&mut map, input.finish, input.floor_stock);
    let kind = input.kind.unwrap_or(Kind::Contour);
    if !open.is_empty() {
        // In model coordinates still: turn each chain to begin at the start point, then find the
        // side without material along it.
        let start = crate::open_start::start_point(input.start_x, input.start_y, [0.0, 0.0])?;
        if let Some(at) = start {
            for (path, ids) in &mut open {
                if crate::open_start::orient(path, at)? {
                    ids.reverse();
                }
            }
        }
        let side = match input.open_side {
            None => OpenSide::Left,
            Some(choice) => match choice.fixed() {
                Some(side) => side,
                None => {
                    let faces = faces.get_or_insert_with(|| body_faces(host, &input.body));
                    let mut found: Option<OpenSide> = None;
                    for (path, ids) in &open {
                        let side = crate::open_start::free_side(&path.segs, |i| wall_normal(ids.get(i)?, &by_index, faces))?;
                        if found.is_some_and(|f| f != side) {
                            return Err(refuse(
                                "open_side",
                                "die offenen Konturen haben ihr Material auf verschiedenen Seiten; „links“ oder „rechts“ wählen oder sie als zwei Bearbeitungen anlegen",
                            ));
                        }
                        found = Some(side);
                    }
                    found.unwrap_or(OpenSide::Left)
                }
            },
        };
        let open: Vec<OpenPath> = open.into_iter().map(|(p, _)| OpenPath { segs: p.segs.into_iter().map(|s| sub_seg(s, zxy)).collect() }).collect();
        return open_plan(map, &input, kind, &open, used, side, start.is_some());
    }
    let side = input.side.unwrap_or(Side::Outside);
    if input.dogbone && kind == Kind::Contour && side == Side::On {
        return Err(refuse("dogbone", "auf der Linie hat die Kontur keine Wand: ein Eckenfreischnitt braucht „Außen“ oder „Innen“"));
    }
    map.insert("dogbone".into(), json!(input.dogbone));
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
            if let Some(prior) = input.rest_after {
                map.insert("rest_after".into(), json!(prior));
            }
            let overmilled = if input.overmill_bores {
                Some(crate::model::overmill_bores(host, &mut map, [input.zero_x, input.zero_y, input.zero_z])?)
            } else {
                None
            };
            let mut planned = pocket_plan(self::input(Value::Object(map))?).map_err(|e| remap_fit(e, &opts))?;
            if let Some((dropped, kept)) = overmilled {
                planned.extra.insert("overmilled_bores".into(), json!({"cleared": dropped, "islands": kept}));
            }
            planned
        }
    };
    match given_faces.as_slice() {
        [] => planned.extra.insert("edges".into(), json!(used)),
        [face] => planned.extra.insert("face".into(), json!(face)),
        faces => planned.extra.insert("face".into(), json!(faces)),
    };
    Ok(planned)
}

/// Picked faces seen from above, for facing them (`model-face` with `faces`), in model
/// coordinates: their outlines, the edges where a wall rises beside them, and every edge of the
/// body above them.
pub(crate) struct FaceOutline {
    /// The faces' height.
    pub(crate) z: f64,
    pub(crate) regions: Vec<Region2>,
    /// The outline's edges whose other face reaches above the faces: the tool stays inside there.
    pub(crate) walls: Vec<Seg2>,
    /// The body's edges above the faces, seen from above; a vertical one is a point.
    pub(crate) above: Vec<Seg2>,
}

/// The faces an edge's name lists, split at the `|` between them, never at one inside brackets:
/// a chamfer's face is named after the two faces it replaced, `F14:blend(F8:side:c1|F8:top)`, and
/// the edge under it `F14:blend(F8:side:c1|F8:top)|F8:side:c1` (FCam 0.55.1). Split at every
/// `|`, that edge seemed to lie on `F8:top)`, which still contained the picked `F8:top`.
pub(crate) fn name_parts(name: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0usize;
    let mut start = 0;
    let mut parts = Vec::new();
    for (i, c) in name.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            '|' if depth == 0 => {
                parts.push(&name[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&name[start..]);
    parts.into_iter()
}

/// The edges of `body` around the face `face`: those whose name lists it.
fn rows_of<'a>(reply: &'a EdgeList, face: &str) -> Vec<&'a EdgeRow> {
    reply.edges.iter().filter(|e| e.name.as_deref().is_some_and(|n| name_parts(n).any(|part| face_part(part) == face))).collect()
}

/// [`FaceOutline`]s of the faces `names` of `body`, one per height, the highest first: each face
/// its own outline, the faces at one height faced together.
pub(crate) fn face_outlines(host: &mut dyn Host, body: &str, names: &[String]) -> Result<Vec<FaceOutline>, EntryError> {
    let reply: EdgeList = host_reply("model.edges", host.run("model.edges", json!({"body": body}))?)?;
    if reply.edges.len() > MAX_EDGES * 10 {
        return Err(refuse("faces", format!("`{body}` hat mehr als {} Kanten", MAX_EDGES * 10)));
    }
    // Each face's height, from its first edge; `face_outline` checks that the face is level.
    let mut levels: Vec<(f64, Vec<String>)> = Vec::new();
    for face in names {
        let Some(row) = rows_of(&reply, face).into_iter().next() else {
            return Err(refuse("faces", format!("keine Kante von `{body}` um die Fläche `{face}`; die Fläche neu auswählen")));
        };
        let z = row.start.unwrap_or(row.mid)[2];
        match levels.iter_mut().find(|(at, _)| (at - z).abs() <= SAME) {
            Some((_, faces)) => faces.push(face.clone()),
            None => levels.push((z, vec![face.clone()])),
        }
    }
    levels.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut faces: Option<Vec<FaceRow>> = None;
    levels.iter().map(|(_, level)| face_outline(host, body, &reply, &mut faces, level)).collect()
}

/// [`FaceOutline`] of the faces `names` of `body`, all at one height.
fn face_outline(
    host: &mut dyn Host,
    body: &str,
    reply: &EdgeList,
    faces: &mut Option<Vec<FaceRow>>,
    names: &[String],
) -> Result<FaceOutline, EntryError> {
    let points = |e: &EdgeRow| [e.start, Some(e.mid), e.end].into_iter().flatten().collect::<Vec<[f64; 3]>>();
    let top = |e: &EdgeRow| points(e).iter().map(|p| p[2]).fold(f64::NEG_INFINITY, f64::max);
    let picked = |part: &str| names.iter().any(|f| face_part(part) == f.as_str());
    let mut plane_z: Option<f64> = None;
    let mut regions: Vec<Region2> = Vec::new();
    // The outline's edges with their segments, to tell the walls among them.
    let mut outline: Vec<(&EdgeRow, Seg2)> = Vec::new();
    for face in names {
        let rows = rows_of(reply, face);
        if rows.is_empty() {
            return Err(refuse("faces", format!("keine Kante von `{body}` um die Fläche `{face}`; die Fläche neu auswählen")));
        }
        let mut rest: Vec<(String, Seg2)> = Vec::with_capacity(rows.len());
        for row in rows {
            let zs: Vec<f64> = points(row).iter().map(|p| p[2]).collect();
            let Some(&first) = zs.first() else { return Err(refuse("faces", format!("Kante {} hat keine Punkte", row.index))) };
            if zs.iter().any(|z| (z - first).abs() > SAME) {
                return Err(refuse(
                    "faces",
                    format!("die Fläche `{face}` ist nicht waagrecht; Planfräsen braucht ebene Flächen quer zur Werkzeugachse"),
                ));
            }
            match plane_z {
                None => plane_z = Some(first),
                Some(z) if (z - first).abs() > SAME => {
                    return Err(refuse(
                        "faces",
                        format!("die gewählten Flächen liegen nicht auf einer Höhe (Z {z} und Z {first}); je Höhe eine Bearbeitung"),
                    ));
                }
                _ => {}
            }
            let seg = match edge_seg(row) {
                Ok(seg) => seg,
                Err(refused) => {
                    let faces = faces.get_or_insert_with(|| body_faces(host, body));
                    cylinder_seg(row, faces).ok_or(EntryError { field: "faces".into(), ..refused })?
                }
            };
            outline.push((row, seg));
            rest.push((row.index.to_string(), seg));
        }
        match chains_of(rest, false) {
            Ok((Chains::Closed(found), _)) => regions.extend(found),
            Ok((Chains::Open(_), _)) => return Err(refuse("faces", format!("die Kanten der Fläche `{face}` schließen sich nicht"))),
            Err(e) => return Err(EntryError { field: "faces".into(), ..e }),
        }
    }
    let z = plane_z.ok_or_else(|| refuse("faces", "keine Fläche ausgewählt"))?;
    // Everything of the body above the faces, seen from above, and which faces each piece is of.
    let mut above: Vec<Seg2> = Vec::new();
    let mut above_of: BTreeMap<&str, Vec<Seg2>> = BTreeMap::new();
    for e in reply.edges.iter().filter(|e| top(e) > z + SAME) {
        let zs: Vec<f64> = points(e).iter().map(|p| p[2]).collect();
        let flat = zs.iter().all(|v| (v - zs[0]).abs() <= SAME);
        let exact = if flat {
            edge_seg(e).ok().or_else(|| {
                let faces = faces.get_or_insert_with(|| body_faces(host, body));
                cylinder_seg(e, faces)
            })
        } else {
            None
        };
        let segs: Vec<Seg2> = match exact {
            Some(seg) => vec![seg],
            None => {
                // Through its three points: a vertical edge is a point, a curve its chords.
                let ordered: Vec<Vec2> = match (e.start, e.end) {
                    (Some(a), Some(b)) => vec![Vec2 { x: a[0], y: a[1] }, Vec2 { x: e.mid[0], y: e.mid[1] }, Vec2 { x: b[0], y: b[1] }],
                    _ => vec![Vec2 { x: e.mid[0], y: e.mid[1] }],
                };
                if ordered.len() == 1 {
                    vec![Seg2::Line { a: ordered[0], b: ordered[0] }]
                } else {
                    ordered.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect()
                }
            }
        };
        for part in name_parts(e.name.as_deref().unwrap_or_default()).filter(|p| !p.is_empty()) {
            above_of.entry(face_part(part)).or_default().extend(segs.iter().copied());
        }
        above.extend(segs);
    }
    // A wall: the edge's other face goes on up right above the edge's middle (some edge of that
    // face above the faces passes over it). A side face that rises somewhere else only, as the
    // front of a step does beside its lower top, leaves the edge open.
    let mut walls: Vec<Seg2> = Vec::new();
    for (row, seg) in outline {
        let mid = Vec2 { x: row.mid[0], y: row.mid[1] };
        let rises = name_parts(row.name.as_deref().unwrap_or_default())
            .filter(|p| !p.is_empty() && !picked(p))
            .filter_map(|p| above_of.get(face_part(p)))
            .flatten()
            .any(|over| seg_dist(over, mid) <= WALL_TOL);
        if rises {
            walls.push(seg);
        }
    }
    Ok(FaceOutline { z, regions, walls, above })
}

/// What of `body` stands above height `z`, seen from above (model coordinates, FCam 0.54.1): one
/// area per face of it that faces up and reaches above `z`, planar or curved (a chamfer, a blend),
/// but no vertical wall and no face pointing down. Facing the whole stock down to a face keeps the
/// tool out of them ([`fcam_core::Island`]). A face whose edges do not close into an outline
/// counts as the box around its edges, which keeps more than needed, never less.
pub(crate) fn islands_above(host: &mut dyn Host, body: &str, z: f64) -> Result<Vec<Region2>, EntryError> {
    let reply: EdgeList = host_reply("model.edges", host.run("model.edges", json!({"body": body}))?)?;
    if reply.edges.len() > MAX_EDGES * 10 {
        return Err(refuse("faces", format!("`{body}` hat mehr als {} Kanten", MAX_EDGES * 10)));
    }
    let faces = body_faces(host, body);
    if faces.is_empty() {
        return Err(EntryError::host("model.faces", format!("keine Flächen von `{body}`")));
    }
    let tops = |e: &EdgeRow| [e.start, Some(e.mid), e.end].into_iter().flatten().collect::<Vec<[f64; 3]>>();
    let mut out = Vec::new();
    for face in &faces {
        let Some(name) = face.name.as_deref() else { continue };
        let up = match (face.plane_normal, &face.cylinder) {
            (Some(n), _) => n[2] > 1e-6,
            // A wall round a vertical axis seen from above is a line; a lying one is a rounded top.
            (None, Some(c)) => c.axis[2].abs() < 1.0 - 1e-6,
            // A cone (chamfer round a boss, the tip of a bore) or another surface.
            (None, None) => true,
        };
        if !up {
            continue;
        }
        let rows: Vec<&EdgeRow> =
            reply.edges.iter().filter(|e| e.name.as_deref().is_some_and(|n| name_parts(n).any(|part| face_part(part) == name))).collect();
        let points: Vec<[f64; 3]> = rows.iter().flat_map(|e| tops(e)).collect();
        if points.is_empty() || !points.iter().any(|p| p[2] > z + SAME) {
            continue;
        }
        let mut segs: Vec<(String, Seg2)> = Vec::new();
        for row in &rows {
            let zs: Vec<f64> = tops(row).iter().map(|p| p[2]).collect();
            let flat = zs.iter().all(|v| (v - zs[0]).abs() <= SAME);
            let exact = if flat { edge_seg(row).ok().or_else(|| cylinder_seg(row, &faces)) } else { None };
            match (exact, row.start, row.end) {
                (Some(seg), _, _) => segs.push((row.index.to_string(), seg)),
                (None, Some(a), Some(b)) => {
                    let (a, m, b) = (Vec2 { x: a[0], y: a[1] }, Vec2 { x: row.mid[0], y: row.mid[1] }, Vec2 { x: b[0], y: b[1] });
                    segs.push((format!("{}a", row.index), Seg2::Line { a, b: m }));
                    segs.push((format!("{}b", row.index), Seg2::Line { a: m, b }));
                }
                _ => {}
            }
        }
        // Seen from above, a face with no area (a wall that is not quite vertical) is no island.
        let closed = match chains_of(segs, false) {
            Ok((Chains::Closed(found), _)) => Some(found),
            _ => None,
        };
        match closed {
            Some(found) => out.extend(found),
            None => {
                let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
                for p in &points {
                    for k in 0..2 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
                if hi[0] - lo[0] > SAME && hi[1] - lo[1] > SAME {
                    let c = [Vec2 { x: lo[0], y: lo[1] }, Vec2 { x: hi[0], y: lo[1] }, Vec2 { x: hi[0], y: hi[1] }, Vec2 { x: lo[0], y: hi[1] }];
                    let segs = (0..4).map(|k| Seg2::Line { a: c[k], b: c[(k + 1) % 4] }).collect();
                    out.push(Region2 { outer: Loop2 { segs }, holes: Vec::new() });
                }
            }
        }
    }
    Ok(out)
}

/// Open chains of edges cut as open contours, the tool on `open_side`, as the `sketch` entry cuts
/// open chains of curves. A pocket, tabs and a ramp need a closed contour.
fn open_plan(
    mut map: serde_json::Map<String, Value>,
    input: &ModelEdgesInput,
    kind: Kind,
    paths: &[OpenPath],
    used: Vec<String>,
    side: OpenSide,
    from_start: bool,
) -> Result<Planned, EntryError> {
    if kind == Kind::Pocket {
        return Err(refuse("close_open", "eine offene Kontur ist keine Tasche; „Offene Kontur schließen“ anhaken oder als Kontur fräsen"));
    }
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
    map.insert("name".into(), json!(format!("{} open contour", input.body)));
    let contour: ContourInput = self::input(Value::Object(map))?;
    let mut planned = crate::contour_open_plan(contour, paths, side, &opts.leads(), from_start).map_err(|e| remap_fit(e, &opts))?;
    planned.extra.insert("edges".into(), json!(used));
    planned.extra.insert("open".into(), json!(paths.len()));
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
    /// A planar face's normal, pointing out of the part.
    #[serde(default)]
    plane_normal: Option<[f64; 3]>,
}

/// The body's faces as `model.faces` gives them; none when the app does not answer.
fn body_faces(host: &mut dyn Host, body: &str) -> Vec<FaceRow> {
    host.run("model.faces", json!({"body": body})).ok().and_then(|v| host_reply::<FaceList>("model.faces", v).ok()).map_or_else(Vec::new, |l| l.faces)
}

/// The outward XY normal of the planar vertical wall beside edge `id` (an index of `model.edges`,
/// whose name lists the faces it lies between); `None` without one.
fn wall_normal(id: &str, rows: &BTreeMap<usize, &EdgeRow>, faces: &[FaceRow]) -> Option<[f64; 2]> {
    let row = rows.get(&id.parse::<usize>().ok()?)?;
    name_parts(row.name.as_deref()?).find_map(|part| {
        let n = faces.iter().find(|f| f.name.as_deref() == Some(face_part(part)))?.plane_normal?;
        let xy = n[0].hypot(n[1]);
        (n[2].abs() <= 1e-6 && xy > 0.999).then(|| [n[0] / xy, n[1] / xy])
    })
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
    let beside = |face: &FaceRow| face.name.as_deref().is_some_and(|f| name_parts(name).any(|part| face_part(part) == f));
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

/// The distance from `p` to a line or arc seen from above; other curves are far.
fn seg_dist(seg: &Seg2, p: Vec2) -> f64 {
    match *seg {
        Seg2::Line { a, b } => dist_to_segment(p, a, b),
        Seg2::Arc { center, radius, start, sweep } => {
            let at = |t: f64| Vec2 { x: center.x + radius * t.cos(), y: center.y + radius * t.sin() };
            let angle = (p.y - center.y).atan2(p.x - center.x);
            // How far round from the start, in the arc's direction.
            let along = if sweep >= 0.0 { (angle - start).rem_euclid(TAU) } else { (start - angle).rem_euclid(TAU) };
            if along <= sweep.abs() { (dist(p, center) - radius).abs() } else { dist(p, at(start)).min(dist(p, at(start + sweep))) }
        }
        _ => f64::INFINITY,
    }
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
