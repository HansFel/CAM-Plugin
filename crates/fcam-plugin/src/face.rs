//! A planar face of a SolidCraft body as a [`Region2`] in work XY, read from the host's
//! `model.faces` and `model.edges` replies.
//!
//! The host gives each edge only its start, middle and end points and a polyline length, not its
//! curve. FCam therefore takes an edge as exact only where its shape is certain:
//!
//! - a **line** when its three points are collinear;
//! - a **circular arc** (or full circle) when the face on its other side is a cylinder whose axis
//!   is parallel to the face normal and the edge's points lie on that cylinder: its centre and
//!   radius are then the cylinder's, exactly.
//!
//! Anything else (a spline, an ellipse, an arc against a cone or a blend surface) is refused with
//! the edge named, rather than approximated: the program would cut a shape nobody checked.
//!
//! FCam machines from above, so the face must look along world +Z; work XY is world XY and the
//! face's height is world Z.

use std::f64::consts::TAU;

use serde_json::Value;
use solidcore_record::{Loop2, Region2, Seg2, Vec2};

use crate::{EntryError, refuse};

/// Distance (mm) within which two points are the same and a point lies on a line, plane or
/// cylinder. The host writes coordinates to full double precision; this only absorbs rounding.
const EPS: f64 = 1e-6;
/// How far from +Z a face normal may turn (as 1 − cos of the angle).
const NORMAL_EPS: f64 = 1e-9;

/// What a call names the face by.
#[derive(Clone, Debug, PartialEq)]
pub enum FaceRef {
    /// `model.faces`' `index`.
    Index(u64),
    /// `model.faces`' `name`, such as `F1:+z`.
    Name(String),
    /// None: the one highest face that looks up.
    Top,
}

impl FaceRef {
    pub fn from_json(v: Option<&Value>) -> Result<FaceRef, EntryError> {
        match v {
            None | Some(Value::Null) => Ok(FaceRef::Top),
            Some(Value::Number(n)) => n.as_u64().map(FaceRef::Index).ok_or_else(|| refuse("face", "a face index is a whole number from 0")),
            Some(Value::String(s)) if !s.is_empty() => Ok(FaceRef::Name(s.clone())),
            Some(_) => Err(refuse("face", "name the face by its index (a number) or its name (text) from model.faces")),
        }
    }
}

/// One face from `model.faces`, as much of it as FCam reads.
#[derive(Clone, Debug)]
struct Face {
    index: u64,
    name: String,
    normal: Option<[f64; 3]>,
    point: [f64; 3],
    cylinder: Option<Cylinder>,
}

#[derive(Clone, Copy, Debug)]
struct Cylinder {
    origin: [f64; 3],
    axis: [f64; 3],
    radius: f64,
}

/// The face FCam cuts from: its region in work XY, its height, and its name for messages.
#[derive(Clone, Debug)]
pub struct FaceRegion {
    pub region: Region2,
    pub z: f64,
    pub face: String,
    pub index: u64,
}

/// Reads the face `which` of the body from the host's `model.faces` and `model.edges` replies.
pub fn face_region(faces: &Value, edges: &Value, which: &FaceRef) -> Result<FaceRegion, EntryError> {
    let faces = read_faces(faces)?;
    let face = pick(&faces, which)?;
    let n = face.normal.ok_or_else(|| refuse("face", format!("face {} ({}) is not planar", face.index, face.name)))?;
    if !(n[2] >= 1.0 - NORMAL_EPS) {
        return Err(refuse(
            "face",
            format!(
                "face {} ({}) looks along [{:.3}, {:.3}, {:.3}]; FCam machines faces that look up, along +Z",
                face.index, face.name, n[0], n[1], n[2]
            ),
        ));
    }
    let z = face.point[2];
    let segs = face_segments(face, &faces, edges, z)?;
    let loops = chain(segs, &face.name)?;
    let region = into_region(loops, &face.name)?;
    Ok(FaceRegion { region, z, face: face.name.clone(), index: face.index })
}

fn num3(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    let p = [a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?];
    p.iter().all(|c| c.is_finite()).then_some(p)
}

fn read_faces(reply: &Value) -> Result<Vec<Face>, EntryError> {
    let list = reply.get("faces").and_then(Value::as_array).ok_or_else(|| refuse("body", "model.faces gave no `faces` list"))?;
    list.iter()
        .map(|f| {
            let bad = || refuse("body", format!("model.faces gave a face FCam cannot read: {f}"));
            let normal = f.get("plane_normal").and_then(num3);
            let cylinder = match f.get("cylinder") {
                Some(c) if !c.is_null() => Some(Cylinder {
                    origin: c.get("origin").and_then(num3).ok_or_else(bad)?,
                    axis: c.get("axis").and_then(num3).ok_or_else(bad)?,
                    radius: c.get("radius").and_then(Value::as_f64).filter(|r| r.is_finite() && *r > 0.0).ok_or_else(bad)?,
                }),
                _ => None,
            };
            Ok(Face {
                index: f.get("index").and_then(Value::as_u64).ok_or_else(bad)?,
                name: f.get("name").and_then(Value::as_str).ok_or_else(bad)?.to_owned(),
                normal,
                point: f.get("point").and_then(num3).ok_or_else(bad)?,
                cylinder,
            })
        })
        .collect()
}

fn pick<'a>(faces: &'a [Face], which: &FaceRef) -> Result<&'a Face, EntryError> {
    match which {
        FaceRef::Index(i) => {
            faces.iter().find(|f| f.index == *i).ok_or_else(|| refuse("face", format!("the body has no face {i}; it has {}", faces.len())))
        }
        FaceRef::Name(n) => faces.iter().find(|f| &f.name == n).ok_or_else(|| refuse("face", format!("the body has no face named `{n}`"))),
        FaceRef::Top => {
            let up: Vec<&Face> = faces.iter().filter(|f| f.normal.is_some_and(|n| n[2] >= 1.0 - NORMAL_EPS)).collect();
            let top = up.iter().map(|f| f.point[2]).fold(f64::NEG_INFINITY, f64::max);
            let highest: Vec<&&Face> = up.iter().filter(|f| (f.point[2] - top).abs() <= EPS).collect();
            match highest.as_slice() {
                [] => Err(refuse("face", "the body has no planar face that looks up along +Z")),
                [one] => Ok(one),
                more => Err(refuse(
                    "face",
                    format!(
                        "{} faces look up at the top height {top}: name one ({})",
                        more.len(),
                        more.iter().map(|f| format!("{} `{}`", f.index, f.name)).collect::<Vec<_>>().join(", ")
                    ),
                )),
            }
        }
    }
}

/// Splits an edge name `<face A>|<face B>` at its top-level `|`: face names hold `|`, `,` and
/// brackets of their own (`F2:blend(F1:+x|F1:+y)`, `F1:+z#[F1:-x,F2:-x]`).
fn edge_faces(name: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut from) = (0i32, 0);
    for (i, c) in name.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '|' if depth == 0 => {
                parts.push(&name[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&name[from..]);
    parts
}

fn xy(p: [f64; 3]) -> Vec2 {
    Vec2 { x: p[0], y: p[1] }
}

fn dist(a: Vec2, b: Vec2) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn face_segments(face: &Face, faces: &[Face], edges: &Value, z: f64) -> Result<Vec<Seg2>, EntryError> {
    let list = edges.get("edges").and_then(Value::as_array).ok_or_else(|| refuse("body", "model.edges gave no `edges` list"))?;
    let mut segs = Vec::new();
    for e in list {
        let Some(name) = e.get("name").and_then(Value::as_str) else { continue };
        let parts = edge_faces(name);
        if !parts.contains(&face.name.as_str()) {
            continue;
        }
        let index = e.get("index").and_then(Value::as_u64).unwrap_or(u64::MAX);
        let what = || format!("edge {index} ({name})");
        let (Some(s), Some(m), Some(t)) = (e.get("start").and_then(num3), e.get("mid").and_then(num3), e.get("end").and_then(num3)) else {
            return Err(refuse("face", format!("{} has no points", what())));
        };
        if [s, m, t].iter().any(|p| (p[2] - z).abs() > EPS) {
            return Err(refuse("face", format!("{} leaves the plane of face `{}` at Z {z}", what(), face.name)));
        }
        let other = parts.iter().find(|p| **p != face.name).and_then(|p| faces.iter().find(|f| f.name == *p));
        segs.push(segment(xy(s), xy(m), xy(t), other.and_then(|f| f.cylinder)).ok_or_else(|| {
            refuse("face", format!("{} is neither a line nor an arc of a cylinder upright on the face; FCam takes only those exactly", what()))
        })?);
    }
    if segs.is_empty() {
        return Err(refuse("face", format!("model.edges names no edge of face `{}`", face.name)));
    }
    Ok(segs)
}

/// The edge through `s`, `m`, `t` as a line, or as an arc of `cyl` when that cylinder stands
/// upright on the face and the three points lie on it; `None` when it is neither.
fn segment(s: Vec2, m: Vec2, t: Vec2, cyl: Option<Cylinder>) -> Option<Seg2> {
    let closed = dist(s, t) <= EPS;
    if !closed {
        let (dx, dy) = (t.x - s.x, t.y - s.y);
        let len = dx.hypot(dy);
        let off = ((m.x - s.x) * dy - (m.y - s.y) * dx).abs() / len;
        let along = ((m.x - s.x) * dx + (m.y - s.y) * dy) / (len * len);
        if off <= EPS && along > 0.0 && along < 1.0 {
            return Some(Seg2::Line { a: s, b: t });
        }
    }
    let c = cyl?;
    let a = c.axis;
    let alen = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if !(a[2].abs() / alen >= 1.0 - NORMAL_EPS) {
        return None;
    }
    let center = xy(c.origin);
    let r = c.radius;
    if [s, m, t].iter().any(|p| (dist(*p, center) - r).abs() > EPS * r.max(1.0)) {
        return None;
    }
    let angle = |p: Vec2| (p.y - center.y).atan2(p.x - center.x);
    let (a0, am, a1) = (angle(s), angle(m), angle(t));
    let sweep = if closed {
        // A full circle: its middle point sits opposite its start, so it cannot tell which way
        // round the edge runs. That does not matter: `into_region` orients every loop.
        TAU
    } else {
        let ccw = (a1 - a0).rem_euclid(TAU);
        if (am - a0).rem_euclid(TAU) < ccw { ccw } else { ccw - TAU }
    };
    Some(Seg2::Arc { center, radius: r, start: a0, sweep })
}

fn ends(s: &Seg2) -> (Vec2, Vec2) {
    match *s {
        Seg2::Line { a, b } => (a, b),
        Seg2::Arc { center, radius, start, sweep } => {
            let at = |t: f64| Vec2 { x: center.x + radius * t.cos(), y: center.y + radius * t.sin() };
            (at(start), at(start + sweep))
        }
        _ => unreachable!("FCam builds face loops from lines and arcs only"),
    }
}

fn reversed(s: Seg2) -> Seg2 {
    match s {
        Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center, radius, start: start + sweep, sweep: -sweep },
        other => other,
    }
}

/// Joins the face's edges, end to start, into closed loops.
fn chain(mut segs: Vec<Seg2>, face: &str) -> Result<Vec<Loop2>, EntryError> {
    let mut loops = Vec::new();
    while let Some(first) = segs.pop() {
        let (start, mut end) = ends(&first);
        let mut lp = vec![first];
        while dist(end, start) > EPS {
            let next = segs.iter().position(|s| {
                let (a, b) = ends(s);
                dist(a, end) <= EPS || dist(b, end) <= EPS
            });
            let Some(i) = next else {
                return Err(refuse("face", format!("the edges of face `{face}` do not close: nothing goes on from ({:.4}, {:.4})", end.x, end.y)));
            };
            let s = segs.swap_remove(i);
            let s = if dist(ends(&s).0, end) <= EPS { s } else { reversed(s) };
            end = ends(&s).1;
            lp.push(s);
        }
        loops.push(Loop2 { segs: lp });
    }
    Ok(loops)
}

/// The loop's signed area: positive when it runs counter-clockwise.
pub fn signed_area(lp: &Loop2) -> f64 {
    lp.segs
        .iter()
        .map(|s| match *s {
            Seg2::Line { a, b } => 0.5 * (a.x * b.y - b.x * a.y),
            Seg2::Arc { center: c, radius: r, start: t0, sweep } => {
                let t1 = t0 + sweep;
                0.5 * (r * c.x * (t1.sin() - t0.sin()) - r * c.y * (t1.cos() - t0.cos()) + r * r * sweep)
            }
            _ => 0.0,
        })
        .sum()
}

fn reverse_loop(lp: Loop2) -> Loop2 {
    Loop2 { segs: lp.segs.into_iter().rev().map(reversed).collect() }
}

/// The largest loop is the outer one, run counter-clockwise; the others are holes, run clockwise.
fn into_region(mut loops: Vec<Loop2>, face: &str) -> Result<Region2, EntryError> {
    loops.sort_by(|a, b| signed_area(b).abs().total_cmp(&signed_area(a).abs()));
    let mut it = loops.into_iter();
    let outer = it.next().ok_or_else(|| refuse("face", format!("face `{face}` has no boundary")))?;
    let outer = if signed_area(&outer) < 0.0 { reverse_loop(outer) } else { outer };
    let holes = it.map(|h| if signed_area(&h) > 0.0 { reverse_loop(h) } else { h }).collect();
    Ok(Region2 { outer, holes })
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    fn fixture(name: &str) -> Value {
        let text = match name {
            "platte.faces" => include_str!("../fixtures/platte.faces.json"),
            "platte.edges" => include_str!("../fixtures/platte.edges.json"),
            "nut.faces" => include_str!("../fixtures/nut.faces.json"),
            "nut.edges" => include_str!("../fixtures/nut.edges.json"),
            _ => unreachable!(),
        };
        serde_json::from_str(text).unwrap()
    }

    fn platte(which: FaceRef) -> Result<FaceRegion, EntryError> {
        face_region(&fixture("platte.faces"), &fixture("platte.edges"), &which)
    }

    #[test]
    fn edge_names_split_only_at_their_top_level_bar() {
        assert_eq!(edge_faces("F1:+z|F2:blend(F1:+x|F1:+y)"), ["F1:+z", "F2:blend(F1:+x|F1:+y)"]);
        assert_eq!(edge_faces("F1:+y|F1:+z#[F1:-x,F2:-x]"), ["F1:+y", "F1:+z#[F1:-x,F2:-x]"]);
        assert_eq!(edge_faces("F3:bore:side:0"), ["F3:bore:side:0"]);
    }

    /// 40 × 30 × 10 plate, upright edges rounded R5, a Ø8 through hole at (12, 15): its top face.
    #[test]
    fn the_top_of_a_rounded_plate_with_a_hole_is_exact() {
        let f = platte(FaceRef::Top).unwrap();
        assert_eq!(f.face, "F1:+z");
        assert_eq!(f.z, 10.0);
        let outer = &f.region.outer;
        assert_eq!(outer.segs.len(), 8);
        assert_eq!(outer.segs.iter().filter(|s| matches!(s, Seg2::Arc { radius, .. } if (*radius - 5.0).abs() < 1e-12)).count(), 4);
        let want = 40.0 * 30.0 - 4.0 * (25.0 - PI * 25.0 / 4.0);
        assert!((signed_area(outer) - want).abs() < 1e-9, "{}", signed_area(outer));
        assert_eq!(f.region.holes.len(), 1);
        let hole = &f.region.holes[0];
        assert!((signed_area(hole) + PI * 16.0).abs() < 1e-9, "the hole runs clockwise: {}", signed_area(hole));
        let Seg2::Arc { center, radius, .. } = hole.segs[0] else { panic!("{:?}", hole.segs) };
        assert!((center.x - 12.0).abs() < 1e-9 && (center.y - 15.0).abs() < 1e-9 && (radius - 4.0).abs() < 1e-9);
    }

    #[test]
    fn a_face_by_index_or_name_is_the_same_face() {
        let by_name = platte(FaceRef::Name("F1:+z".into())).unwrap();
        let by_index = platte(FaceRef::Index(by_name.index)).unwrap();
        assert_eq!(by_name.region, by_index.region);
    }

    #[test]
    fn a_face_that_does_not_look_up_is_refused() {
        let e = platte(FaceRef::Name("F1:+y".into())).unwrap_err();
        assert_eq!(e.field, "face");
        assert!(e.reason.contains("+Z"), "{}", e.reason);
        assert!(platte(FaceRef::Name("F3:bore:side:0".into())).unwrap_err().reason.contains("not planar"));
        assert!(platte(FaceRef::Index(99)).unwrap_err().reason.contains("no face 99"));
    }

    /// The bottom face looks down; picked by name it is refused, not cut upside down.
    #[test]
    fn the_bottom_face_is_refused() {
        assert!(platte(FaceRef::Name("F1:-z".into())).unwrap_err().reason.contains("looks along"));
    }

    /// A slot across the top splits it into two faces at the same height: the call must name one.
    #[test]
    fn two_top_faces_need_a_name() {
        let (faces, edges) = (fixture("nut.faces"), fixture("nut.edges"));
        let e = face_region(&faces, &edges, &FaceRef::Top).unwrap_err();
        assert!(e.reason.contains("2 faces look up"), "{}", e.reason);
        let left = face_region(&faces, &edges, &FaceRef::Name("F1:+z#[F1:-x,F2:-x]".into())).unwrap();
        assert!((signed_area(&left.region.outer) - 15.0 * 30.0).abs() < 1e-9);
        assert!(left.region.holes.is_empty());
        let floor = face_region(&faces, &edges, &FaceRef::Name("F2:-z".into())).unwrap();
        assert_eq!(floor.z, 6.0);
        assert!((signed_area(&floor.region.outer) - 10.0 * 30.0).abs() < 1e-9);
    }

    #[test]
    fn an_edge_off_a_known_cylinder_is_refused() {
        let s = Vec2 { x: 0.0, y: 0.0 };
        let m = Vec2 { x: 1.0, y: 0.4 };
        let t = Vec2 { x: 2.0, y: 0.0 };
        assert!(segment(s, m, t, None).is_none(), "three points alone do not make an arc");
        let tilted = Cylinder { origin: [1.0, -1.0, 0.0], axis: [0.0, 1.0, 1.0], radius: 2f64.sqrt() };
        assert!(segment(s, m, t, Some(tilted)).is_none());
    }

    #[test]
    fn arcs_keep_their_direction() {
        let c = Cylinder { origin: [0.0, 0.0, -50.0], axis: [0.0, 0.0, 1.0], radius: 1.0 };
        let (e, n, w) = (Vec2 { x: 1.0, y: 0.0 }, Vec2 { x: 0.0, y: 1.0 }, Vec2 { x: -1.0, y: 0.0 });
        let Some(Seg2::Arc { sweep, .. }) = segment(e, n, w, Some(c)) else { panic!() };
        assert!((sweep - PI).abs() < 1e-12, "east over north to west is counter-clockwise");
        let Some(Seg2::Arc { sweep, .. }) = segment(w, n, e, Some(c)) else { panic!() };
        assert!((sweep + PI).abs() < 1e-12);
        let Some(Seg2::Arc { sweep, .. }) = segment(e, w, e, Some(c)) else { panic!() };
        assert!((sweep - TAU).abs() < 1e-12, "a full circle");
    }
}
