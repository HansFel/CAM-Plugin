//! Facing picked faces: the faces' outline is cleared like [`crate::face`] clears a stock box,
//! but the tool runs past an edge only where the part drops away there (an open edge), stays
//! inside where a wall rises beside the face (a closed edge), and keeps clear of everything that
//! stands above the face — the part's own higher material and other bodies such as clamps.
//!
//! Every pass is a candidate path (a lane, or a ring parallel to the outline) clipped to where
//! the tool's centre may be:
//!
//! - within the tool's radius plus the overrun of the faces (farther out it cuts nothing);
//! - outside the faces, not behind a wall: the nearest edge of the faces is not a closed one;
//! - at least the tool's radius plus its gap from every keep-out segment (the edges above the
//!   face, seen from above).
//!
//! - outside every island (something standing above the face seen from above, such as the
//!   part's higher material when the whole stock is faced down to a face), by the tool's radius
//!   plus the island's gap: an island's inside is closed to the tool, not only its outline.
//!
//! A run of a lane or ring that comes no nearer the faces than the tool's radius cuts nothing
//! and is left out. Where a keep-out that is not an edge of the faces ends a run before the
//! overrun does, the run is *shortened*, and the place is reported.

use fcam_geom::prelude::*;
use solidcore_record::{Region2, Seg2, Vec2};

use crate::check::verify;
use crate::offset::Shape;
use crate::ops::{Builder, Cut, FaceParams, FaceStrategy, MAX_COORD, direction, mills};
use crate::path::Toolpath;
use crate::piece::Piece;
use crate::tool::Tool;
use crate::{CamError, Result, invalid};

/// Most candidate passes (lanes or rings) of one facing.
const MAX_PASSES: usize = 2_000;
/// Most samples along all candidate passes together.
const MAX_SAMPLES: usize = 2_000_000;
/// Where a run ends, found to within this (mm).
const END_TOL: f64 = 1e-4;
/// A keep-out this near the faces' outline is one of its walls, not an obstacle (mm).
const ON_OUTLINE: f64 = 0.01;
/// Most shortened places reported.
const MAX_REPORTED: usize = 50;

/// Something standing above the face, seen from above: a segment the tool keeps `gap` clear of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keepout {
    pub seg: Seg2,
    /// Room between the tool and the segment (mm), 0 or more.
    pub gap: f64,
}

/// An area the tool keeps `gap` clear of, its inside included (FCam 0.54.1): what stands above
/// the face, seen from above, where the faces' outline does not bound it.
#[derive(Clone, Debug, PartialEq)]
pub struct Island {
    pub region: Region2,
    /// Room between the tool and the island (mm), 0 or more.
    pub gap: f64,
}

/// The faces to face, in work XY.
#[derive(Clone, Debug, Default)]
pub struct FaceArea {
    /// The faces' outlines (holes are openings in a face, cut over).
    pub regions: Vec<Region2>,
    /// The edges of the outlines where a wall rises beside the face: the tool stays inside there.
    pub walls: Vec<Seg2>,
    /// Everything above the face.
    pub keepouts: Vec<Keepout>,
    /// Areas above the face the tool stays out of; a run they end is not reported as shortened.
    pub islands: Vec<Island>,
    /// After the passes, one round along the outline with the tool inside it, at every depth.
    pub finish_edges: bool,
}

/// What [`face_area`] made.
#[derive(Clone, Debug, Default)]
pub struct AreaFacing {
    pub path: Toolpath,
    /// Where something above the face stopped the tool before its overrun (tool centre, work XY).
    pub shortened: Vec<Vec2>,
}

/// Where the tool's centre may be.
struct Room {
    faces: Shape,
    walls: Vec<Piece>,
    keepouts: Vec<(Piece, f64)>,
    islands: Vec<(Shape, f64)>,
    /// The tool's radius.
    r: f64,
    /// How far from the faces the centre may go: radius plus overrun.
    reach: f64,
}

/// Why a point is or is not allowed: the smallest of the margins (negative: not allowed).
#[derive(Clone, Copy, PartialEq)]
enum Limit {
    Reach,
    Wall,
    Island,
    /// A keep-out, and its distance from the faces' outline.
    Keepout(f64),
}

impl Room {
    /// The distance from `p` to the faces: 0 inside.
    fn to_faces(&self, p: Vec2) -> f64 {
        let d = self.faces.dist(p);
        if d > 1e-9 && self.faces.inside(p, d) { 0.0 } else { d }
    }

    /// The smallest margin at `p` and what sets it.
    fn margin(&self, p: Vec2) -> (f64, Limit) {
        let outline = self.faces.dist(p);
        let inside = outline <= 1e-9 || self.faces.inside(p, outline);
        let mut best = (self.reach - if inside { 0.0 } else { outline }, Limit::Reach);
        if !inside && !self.walls.is_empty() {
            // Behind a wall: its nearest edge of the faces is a closed one.
            let wall = self.walls.iter().map(|w| w.dist(p)).fold(f64::INFINITY, f64::min);
            let m = wall - outline - 1e-6;
            if m < best.0 {
                best = (m, Limit::Wall);
            }
        }
        for (shape, gap) in &self.islands {
            let d = shape.dist(p);
            let inside = d <= 1e-9 || shape.inside(p, d);
            let m = if inside { -d } else { d } - self.r - gap;
            if m < best.0 {
                best = (m, Limit::Island);
            }
        }
        for (piece, gap) in &self.keepouts {
            let m = piece.dist(p) - self.r - gap;
            if m < best.0 {
                best = (m, Limit::Keepout(self.faces.dist(piece.point_at(piece.param_near(p)))));
            }
        }
        best
    }

    fn allowed(&self, p: Vec2) -> bool {
        self.margin(p).0 >= -1e-9
    }
}

/// One stretch of a candidate pass the tool may cut along.
struct Run {
    pieces: Vec<Piece>,
    /// The candidate pass it is on.
    pass: usize,
}

/// Faces `area` from the top height down to the bottom in passes no deeper than the stepdown, by
/// `params.strategy`: lanes in `params.angle`'s direction (zigzag or one-way), or rings
/// parallel to the outline (spiral in or out). See the module documentation.
pub fn face_area(area: &FaceArea, tool: &Tool, params: &FaceParams, cut: &Cut) -> Result<AreaFacing> {
    tool.validate()?;
    mills(tool)?;
    cut.validate()?;
    if !(params.stepover > 0.0) || !(params.stepover <= tool.diameter) {
        return invalid("the stepover must be above 0 and at most the tool diameter");
    }
    if !params.overrun.is_finite() || !(0.0..=MAX_COORD).contains(&params.overrun) {
        return invalid("the overrun must be 0 or more");
    }
    if !(params.angle.is_finite() && params.angle.abs() <= 4.0 * std::f64::consts::PI) {
        return invalid("the facing direction must be an angle between -720 and 720 degrees");
    }
    if !(cut.heights.top > cut.heights.bottom) {
        return invalid("facing needs a start height above the final height");
    }
    if area.keepouts.iter().any(|k| !(k.gap.is_finite() && (0.0..=MAX_COORD).contains(&k.gap))) {
        return invalid("the gap to what stands above the face must be 0 or more");
    }
    let r = tool.radius();
    let faces = Shape::from_regions(&area.regions, 0.01)?;
    let pieces = |s: &Seg2| match *s {
        Seg2::Line { a, b } => Some(Piece::Line { a, b }),
        Seg2::Arc { center, radius, start, sweep } => Some(Piece::Arc { c: center, r: radius, a0: start, sweep }),
        _ => None,
    };
    let walls: Vec<Piece> = area.walls.iter().filter_map(pieces).collect();
    let mut keepouts: Vec<(Piece, f64)> = Vec::new();
    for k in &area.keepouts {
        match pieces(&k.seg) {
            Some(p) if p.is_finite() => keepouts.push((p, k.gap)),
            // A point (a vertical edge seen from above) or another curve as its chords.
            _ => {
                for w in k.seg.polyline(0.01).windows(2) {
                    keepouts.push((Piece::Line { a: w[0], b: w[1] }, k.gap));
                }
            }
        }
    }
    if area.islands.iter().any(|i| !(i.gap.is_finite() && (0.0..=MAX_COORD).contains(&i.gap))) {
        return invalid("the gap to what stands above the face must be 0 or more");
    }
    let islands = area
        .islands
        .iter()
        .map(|i| Shape::from_regions(std::slice::from_ref(&i.region), 0.01).map(|shape| (shape, i.gap)))
        .collect::<Result<Vec<_>>>()?;
    let room = Room { faces, walls, keepouts, islands, r, reach: r + params.overrun };
    let mut candidates = match params.strategy {
        FaceStrategy::Zigzag | FaceStrategy::OneWay => lanes(&room, params)?,
        FaceStrategy::SpiralIn | FaceStrategy::SpiralOut => rings(&room, params)?,
    };
    candidates.extend(along_walls(&room));
    let step = (r * 0.25).max(0.01);
    let total: f64 = candidates.iter().flat_map(|(c, _)| c.iter()).map(Piece::length).sum();
    if !(total / step <= MAX_SAMPLES as f64) {
        return Err(CamError::TooLarge("the faces need too many passes; use a larger stepover".into()));
    }
    let mut shortened: Vec<Vec2> = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    for (k, (pass, closed)) in candidates.iter().enumerate() {
        let found = clip(&room, pass, *closed, step, &mut shortened);
        // Zigzag: every other lane the other way, its runs in reverse order.
        if params.strategy == FaceStrategy::Zigzag && k % 2 == 1 {
            runs.extend(found.into_iter().rev().map(|run| Run { pieces: run.pieces.iter().rev().map(Piece::reversed).collect(), pass: k }));
        } else {
            runs.extend(found.into_iter().map(|run| Run { pass: k, ..run }));
        }
    }
    if runs.is_empty() {
        return invalid("the tool does not reach the faces without touching what stands above them");
    }
    let mut b = Builder::new(cut);
    let one_way = params.strategy == FaceStrategy::OneWay;
    for z in cut.levels()? {
        let mut at: Option<(Vec2, usize)> = None;
        for run in &runs {
            let pieces = &run.pieces;
            let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else { continue };
            let start = first.start();
            match at {
                // A step to the next lane, or along a ring, at depth.
                Some((from, pass)) if !one_way && run.pass <= pass + 1 && link_ok(&room, from, start, params.stepover, step) => b.cut_to(start, z)?,
                _ => {
                    b.travel_to(start)?;
                    b.plunge_to(z)?;
                }
            }
            for piece in pieces {
                b.cut_piece(piece, z, z)?;
            }
            at = Some((last.end(), run.pass));
        }
        b.retract()?;
    }
    let mut path = b.finish()?;
    if area.finish_edges {
        let params = crate::ops::ContourParams {
            side: crate::ops::Side::Inside,
            climb: true,
            stock_to_leave: 0.0,
            tolerance: 0.01,
            ramp_angle: 0.0,
            dogbone: false,
        };
        let edges = crate::ops::contour(&area.regions, tool, &params, cut)
            .map_err(|e| CamError::Invalid(format!("the round along the edges does not fit: {e}")))?;
        path.append(edges);
        verify(&path, &cut.heights)?;
    }
    shortened.truncate(MAX_REPORTED);
    Ok(AreaFacing { path, shortened })
}

/// The lanes over the faces' reach, as [`crate::face`] lays them over a box: side by side no
/// more than the stepover apart, from one side of the reach to the other.
fn lanes(room: &Room, params: &FaceParams) -> Result<Vec<(Vec<Piece>, bool)>> {
    let u = direction(params.angle);
    let w = Vec2::new(-u.y, u.x);
    let (mut lo_u, mut hi_u, mut lo_w, mut hi_w) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for piece in room.faces.loops().iter().flatten() {
        let (a, b) = piece.bounds();
        for p in [a, b, Vec2::new(a.x, b.y), Vec2::new(b.x, a.y)] {
            let (pu, pw) = (p.x * u.x + p.y * u.y, p.x * w.x + p.y * w.y);
            lo_u = lo_u.min(pu);
            hi_u = hi_u.max(pu);
            lo_w = lo_w.min(pw);
            hi_w = hi_w.max(pw);
        }
    }
    let reach = room.reach;
    let (first, last) = (lo_w - params.overrun + room.r, hi_w + params.overrun - room.r);
    let places: Vec<f64> = if last <= first {
        vec![(lo_w + hi_w) * 0.5]
    } else {
        let n = ((last - first) / params.stepover - 1e-9).ceil().max(1.0);
        if !(n <= MAX_PASSES as f64) {
            return Err(CamError::TooLarge(format!("more than {MAX_PASSES} facing lanes")));
        }
        let n = n as usize;
        (0..=n).map(|k| first + (last - first) * k as f64 / n as f64).collect()
    };
    let at = |a: f64, c: f64| Vec2::new(u.x * a + w.x * c, u.y * a + w.y * c);
    Ok(places.into_iter().map(|c| (vec![Piece::Line { a: at(lo_u - reach, c), b: at(hi_u + reach, c) }], false)).collect())
}

/// Rings parallel to the faces' outline: the outermost with the tool's edge at least the overrun
/// past an open edge, then the stepover apart inwards, and one with the tool's edge on the
/// outline, which finishes the floor along a wall.
fn rings(room: &Room, params: &FaceParams) -> Result<Vec<(Vec<Piece>, bool)>> {
    // Outward distances of the tool's centre from the outline (negative: inside).
    let mut at: Vec<f64> = Vec::new();
    let mut d = room.reach - params.stepover;
    loop {
        at.push(d);
        if at.len() > MAX_PASSES {
            return Err(CamError::TooLarge(format!("more than {MAX_PASSES} facing rings")));
        }
        d -= params.stepover;
        if room.faces.offset(-d)?.is_empty() {
            break;
        }
    }
    if !at.iter().any(|d| (d + room.r).abs() < 1e-6) {
        at.push(-room.r);
    }
    at.sort_by(|a, b| b.total_cmp(a));
    at.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let mut out = Vec::new();
    for d in at {
        for lp in room.faces.offset(-d)? {
            out.push((lp, true));
        }
    }
    if params.strategy == FaceStrategy::SpiralOut {
        out.reverse();
    }
    Ok(out)
}

/// A pass along each wall with the tool's edge on it, a straight wall's run on past both its ends
/// as far as the tool may go: the floor at the wall's foot, also where the wall meets an open
/// edge, which neither lanes across the wall nor a ring inside the outline reach.
fn along_walls(room: &Room) -> Vec<(Vec<Piece>, bool)> {
    let mut out = Vec::new();
    for wall in &room.walls {
        // The face's side: just off the wall's middle, inside the faces.
        let mid = wall.point_at(0.5);
        let t = wall.tangent_at(0.5);
        let n = Vec2::new(-t.y, t.x);
        let probe = mid + n * 1e-3;
        let side = if room.faces.inside(probe, 1e-3) { 1.0 } else { -1.0 };
        match *wall {
            Piece::Line { a, b } => {
                let Some(u) = (b - a).normalized() else { continue };
                let off = n * (side * room.r);
                out.push((vec![Piece::Line { a: a + off - u * room.reach, b: b + off + u * room.reach }], false));
            }
            Piece::Arc { c, r, a0, sweep } => {
                // The left of a counter-clockwise arc is its centre.
                let towards_centre = (side > 0.0) == (sweep > 0.0);
                let radius = if towards_centre { r - room.r } else { r + room.r };
                if radius > 1e-6 {
                    out.push((vec![Piece::Arc { c, r: radius, a0, sweep }], false));
                }
            }
        }
    }
    out
}

/// The runs of `pass` where the tool may be and cuts something; ends that something above the
/// face set short of the overrun go into `shortened`.
fn clip(room: &Room, pass: &[Piece], closed: bool, step: f64, shortened: &mut Vec<Vec2>) -> Vec<Run> {
    // Every piece sampled; a run is a stretch of samples all allowed.
    let mut runs: Vec<Vec<Piece>> = Vec::new();
    let mut current: Vec<Piece> = Vec::new();
    let mut whole = true;
    for piece in pass {
        let n = ((piece.length() / step).ceil() as usize).max(1);
        let mut t_from: Option<f64> = room.allowed(piece.start()).then_some(0.0);
        if t_from.is_none() {
            whole = false;
            if !current.is_empty() {
                runs.push(std::mem::take(&mut current));
            }
        }
        let mut prev = 0.0;
        for i in 1..=n {
            let t = i as f64 / n as f64;
            let ok = room.allowed(piece.point_at(t));
            match (t_from, ok) {
                (Some(_), true) | (None, false) => {}
                (Some(from), false) => {
                    whole = false;
                    let end = boundary(room, piece, prev, t);
                    note(room, piece.point_at(end), shortened);
                    if end > from + 1e-12 {
                        current.push(piece.sub(from, end));
                    }
                    runs.push(std::mem::take(&mut current));
                    t_from = None;
                }
                (None, true) => {
                    let start = boundary(room, piece, t, prev);
                    note(room, piece.point_at(start), shortened);
                    t_from = Some(start);
                }
            }
            prev = t;
        }
        match t_from {
            Some(from) => current.push(piece.sub(from, 1.0)),
            None => {
                if !current.is_empty() {
                    runs.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if whole && closed {
        return if cuts(room, pass, step) { vec![Run { pieces: pass.to_vec(), pass: 0 }] } else { Vec::new() };
    }
    if !current.is_empty() {
        // A ring's last run goes on into its first, where the ring starts allowed.
        if closed && pass.first().is_some_and(|p| room.allowed(p.start())) && !runs.is_empty() {
            let mut joined = std::mem::take(&mut current);
            joined.extend(runs.remove(0));
            runs.insert(0, joined);
        } else {
            runs.push(current);
        }
    }
    runs.into_iter()
        .filter(|pieces| pieces.iter().map(Piece::length).sum::<f64>() > 1e-6)
        .filter(|pieces| cuts(room, pieces, step))
        .map(|pieces| Run { pieces, pass: 0 })
        .collect()
}

/// Whether a run comes nearer the faces than the tool's radius somewhere.
fn cuts(room: &Room, pieces: &[Piece], step: f64) -> bool {
    pieces.iter().any(|piece| {
        let n = ((piece.length() / step).ceil() as usize).max(1);
        (0..=n).any(|i| room.to_faces(piece.point_at(i as f64 / n as f64)) < room.r - 1e-6)
    })
}

/// The parameter between `good` (allowed) and `bad` (not) where `piece` leaves the room.
fn boundary(room: &Room, piece: &Piece, mut good: f64, mut bad: f64) -> f64 {
    let len = piece.length().max(1e-12);
    while (good - bad).abs() * len > END_TOL {
        let mid = (good + bad) * 0.5;
        if room.allowed(piece.point_at(mid)) {
            good = mid;
        } else {
            bad = mid;
        }
    }
    good
}

/// Records `p` when a keep-out off the outline ends the run there before the overrun does, and
/// the tool there still reaches the faces' surroundings (one report per tool diameter).
fn note(room: &Room, p: Vec2, shortened: &mut Vec<Vec2>) {
    // Just past the end: what stopped the run.
    let (_, limit) = room.margin(p);
    let Limit::Keepout(off_outline) = limit else { return };
    if off_outline <= ON_OUTLINE || room.to_faces(p) >= room.reach - 1e-3 {
        return;
    }
    if shortened.iter().any(|q| q.dist(p) < 2.0 * room.r) {
        return;
    }
    shortened.push(p);
}

/// Whether the tool may feed straight from `a` to `b` at depth: a step to the next lane no longer
/// than about the stepover, all of it where the tool may be.
fn link_ok(room: &Room, a: Vec2, b: Vec2, stepover: f64, step: f64) -> bool {
    let d = a.dist(b);
    if d > 1.5 * stepover + 1e-9 {
        return false;
    }
    let n = ((d / step).ceil() as usize).max(1);
    (0..=n).all(|i| room.allowed(a.lerp(b, i as f64 / n as f64)))
}

#[cfg(test)]
mod tests;
