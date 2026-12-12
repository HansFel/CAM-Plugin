//! 2.5D operations: contours and pockets. Each one turns planar geometry
//! and cutting data into a [`Toolpath`] and checks it with [`verify`] before returning it.

use std::f64::consts::PI;

use fcam_geom::prelude::*;
use serde::{Deserialize, Serialize};
use solidcore_record::{Region2, Vec2, Vec3};

use crate::check::verify;
use crate::lead::{Leads, lead_in, lead_out};
use crate::offset::{Shape, reversed};
use crate::open::{OpenContourParams, OpenPath, side_normal};
use crate::path::{DrillCycle, MAX_MOVES, Move, Toolpath};
use crate::piece::Piece;
use crate::tabs::Tabs;
use crate::tool::{Tool, ToolKind};
use crate::{CamError, Result, invalid};

/// Most depth passes of one operation.
const MAX_LEVELS: usize = 10_000;
/// Most offset rings of one pocket.
pub(crate) const MAX_RINGS: usize = 2_000;
/// Most times a ramp goes round its loop; a loop too short for that is plunged into instead.
const MAX_RAMP_LAPS: f64 = 2000.0;
/// Largest coordinate or height (mm).
pub(crate) const MAX_COORD: f64 = 1.0e6;

/// Peck drilling in work XY. Every peck feeds from retract height and fully retracts for
/// chip clearance. `stepdown` is the maximum peck depth. Each hole is also recorded as a
/// [`DrillCycle`], so a post with canned cycles can write it as one block.
pub fn drill(points: &[Vec2], tool: &Tool, cut: &Cut, dwell: f64) -> Result<Toolpath> {
    tool.validate()?;
    cut.validate()?;
    if !matches!(tool.kind, ToolKind::Drill | ToolKind::CentreDrill | ToolKind::Reamer) {
        return invalid("drilling needs a drill, a centre drill or a reamer");
    }
    if points.is_empty() || points.len() > 10_000 {
        return invalid("drilling needs 1 to 10000 hole centres");
    }
    if !dwell.is_finite() || !(0.0..=3600.0).contains(&dwell) {
        return invalid("dwell must be between 0 and 3600 seconds");
    }
    if cut.heights.top <= cut.heights.bottom || cut.heights.top - cut.heights.bottom > tool.flute_length {
        return invalid("drill depth must be positive and within the flute length");
    }
    if points.iter().any(|p| !p.is_finite() || p.x.abs() > MAX_COORD || p.y.abs() > MAX_COORD) {
        return invalid("hole centres must be finite and within 1e6 mm");
    }
    let levels = cut.levels()?;
    if points.len().saturating_mul(levels.len().saturating_mul(3).saturating_add(3)) > MAX_MOVES {
        return Err(CamError::TooLarge("too many drilling moves".into()));
    }
    let mut b = Builder::new(cut);
    let mut cycles = Vec::with_capacity(points.len());
    for point in points {
        b.travel_to(*point)?;
        let start = b.moves.len();
        for (index, z) in levels.iter().enumerate() {
            b.plunge_to(*z)?;
            if index + 1 == levels.len() && dwell > 0.0 {
                b.push(Move::Dwell { seconds: dwell })?;
            }
            b.push(Move::Rapid { to: point.extend(cut.heights.retract) })?;
        }
        b.push(Move::Rapid { to: point.extend(cut.heights.clearance) })?;
        cycles.push(DrillCycle {
            start,
            end: b.moves.len(),
            at: *point,
            retract: cut.heights.retract,
            bottom: cut.heights.bottom,
            peck: (levels.len() > 1).then_some(cut.stepdown),
            dwell,
            feed: cut.feeds.plunge,
            tap: None,
        });
    }
    let path = Toolpath { moves: b.moves, cycles, comp: Vec::new() };
    verify(&path, &cut.heights)?;
    Ok(path)
}

/// Tapping in work XY: each hole fed from the retract height to `bottom` and back, one pitch
/// per spindle turn (`spindle_rpm` x the tap's pitch), recorded as a tapping cycle. Only a post
/// with a rigid tapping cycle can write it: the spindle has to reverse at the bottom in step
/// with the feed, which plain moves cannot say.
pub fn tap(points: &[Vec2], tool: &Tool, cut: &Cut, spindle_rpm: f64) -> Result<Toolpath> {
    tool.validate()?;
    cut.validate()?;
    let Some(pitch) = tool.pitch.filter(|_| tool.kind == ToolKind::Tap) else {
        return invalid("tapping needs a tap with its pitch");
    };
    if !(spindle_rpm > 0.0 && spindle_rpm <= 1.0e5) {
        return invalid("tapping needs a spindle speed above 0 and at most 100000 rev/min");
    }
    if points.is_empty() || points.len() > 10_000 {
        return invalid("tapping needs 1 to 10000 hole centres");
    }
    if cut.heights.top <= cut.heights.bottom || cut.heights.top - cut.heights.bottom > tool.flute_length {
        return invalid("the thread depth must be positive and within the tap's thread length");
    }
    if points.iter().any(|p| !p.is_finite() || p.x.abs() > MAX_COORD || p.y.abs() > MAX_COORD) {
        return invalid("hole centres must be finite and within 1e6 mm");
    }
    let feed = spindle_rpm * pitch;
    let mut b = Builder::new(cut);
    let mut cycles = Vec::with_capacity(points.len());
    for point in points {
        b.travel_to(*point)?;
        let start = b.moves.len();
        b.push(Move::Rapid { to: point.extend(cut.heights.retract) })?;
        b.push(Move::Feed { to: point.extend(cut.heights.bottom), feed })?;
        b.push(Move::Feed { to: point.extend(cut.heights.retract), feed })?;
        b.push(Move::Rapid { to: point.extend(cut.heights.clearance) })?;
        cycles.push(DrillCycle {
            start,
            end: b.moves.len(),
            at: *point,
            retract: cut.heights.retract,
            bottom: cut.heights.bottom,
            peck: None,
            dwell: 0.0,
            feed,
            tap: Some(pitch),
        });
    }
    let path = Toolpath { moves: b.moves, cycles, comp: Vec::new() };
    verify(&path, &cut.heights)?;
    Ok(path)
}

/// The Z levels of an operation (work coordinates, mm).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Heights {
    /// Where the tool travels between cuts.
    pub clearance: f64,
    /// Where rapid motion towards the material stops and feed begins.
    pub retract: f64,
    /// Top of the material to cut.
    pub top: f64,
    /// Final depth.
    pub bottom: f64,
}

impl Heights {
    pub fn validate(&self) -> Result<()> {
        let all = [self.clearance, self.retract, self.top, self.bottom];
        if !all.iter().all(|z| z.is_finite() && z.abs() <= MAX_COORD) {
            return invalid("the heights must be finite numbers");
        }
        if self.clearance < self.retract || self.retract < self.top || self.top < self.bottom {
            return invalid("the heights must be ordered: clearance ≥ retract ≥ top ≥ bottom");
        }
        Ok(())
    }
}

/// Feed rates (mm/min).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Feeds {
    pub cut: f64,
    pub plunge: f64,
}

impl Feeds {
    pub fn validate(&self) -> Result<()> {
        if [self.cut, self.plunge].iter().all(|f| *f > 0.0 && *f <= 1.0e6) { Ok(()) } else { invalid("the feed rates must be above 0") }
    }
}

/// What every operation needs to cut.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cut {
    pub heights: Heights,
    pub feeds: Feeds,
    /// Most material taken per depth pass (mm).
    pub stepdown: f64,
}

impl Cut {
    pub(crate) fn validate(&self) -> Result<()> {
        self.heights.validate()?;
        self.feeds.validate()?;
        if !(self.stepdown > 0.0) || !self.stepdown.is_finite() {
            return invalid("the stepdown must be above 0");
        }
        Ok(())
    }

    /// Depth passes from the top down to the bottom, evenly spaced and at most a stepdown apart.
    pub(crate) fn levels(&self) -> Result<Vec<f64>> {
        let (top, bottom) = (self.heights.top, self.heights.bottom);
        let n = ((top - bottom) / self.stepdown - 1e-9).ceil().max(1.0);
        if !(n <= MAX_LEVELS as f64) {
            return Err(CamError::TooLarge(format!("more than {MAX_LEVELS} depth passes")));
        }
        let n = n as usize;
        Ok((1..=n).map(|k| if k == n { bottom } else { top - (top - bottom) * k as f64 / n as f64 }).collect())
    }
}

/// Which side of a profile the tool runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Around the regions: the regions are the part that stays.
    Outside,
    /// Inside the regions' boundary: the regions are the opening.
    Inside,
    /// Tool centre on the boundary.
    On,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContourParams {
    pub side: Side,
    /// Climb milling (with a clockwise spindle the wall is on the right of the tool's travel);
    /// otherwise conventional.
    pub climb: bool,
    /// Material left on the wall (mm).
    pub stock_to_leave: f64,
    /// Chord error allowed on spline boundaries (mm).
    pub tolerance: f64,
    /// Steepest descent into each depth pass, along the profile (radians); 0 plunges straight down.
    pub ramp_angle: f64,
    /// Relieves every sharp inner corner (a dog bone, see [`dogbones`]); not with `Side::On`.
    #[serde(default)]
    pub dogbone: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PocketParams {
    /// Distance between passes (mm), at most the tool diameter.
    pub stepover: f64,
    pub climb: bool,
    /// Material left on the walls (mm).
    pub stock_to_leave: f64,
    /// Chord error allowed on spline boundaries (mm).
    pub tolerance: f64,
    /// Steepest descent into uncut material, along the first pass (radians); 0 plunges straight down.
    pub ramp_angle: f64,
    /// Relieves every sharp corner of the pocket's wall (a dog bone, see [`dogbones`]).
    #[serde(default)]
    pub dogbone: bool,
}

/// A corner the tool turns through by less than this is left as it is (radians, 10°).
const DOGBONE_MIN: f64 = 10.0 * PI / 180.0;
/// A corner the tool turns through by more than this, an acute one, is left as it is: its relief
/// would run far into both walls (radians, 150°).
const DOGBONE_MAX: f64 = 150.0 * PI / 180.0;

/// `lp`, a closed toolpath loop `away` from its wall, with a dog bone at each sharp corner: the
/// tool goes out along the corner's bisector until its edge reaches the wall's corner, and back,
/// so a square part fits the corner the tool's radius leaves round. A corner where the loop turns
/// through between [`DOGBONE_MIN`] and [`DOGBONE_MAX`] gets one; the tool's centre goes out
/// `away / cos(turn / 2) − away`. Offset loops keep their convex corners round, so every sharp
/// corner is an inner one.
pub(crate) fn dogbones(lp: &[Piece], away: f64) -> Vec<Piece> {
    let n = lp.len();
    let mut out = Vec::with_capacity(n * 3);
    for (i, piece) in lp.iter().enumerate() {
        out.push(*piece);
        let next = &lp[(i + 1) % n];
        if piece.end().dist(next.start()) > 1e-6 {
            continue;
        }
        let (t_in, t_out) = (piece.tangent_at(1.0), next.tangent_at(0.0));
        let bend = crate::piece::turn(t_in, t_out).abs();
        if !(DOGBONE_MIN..=DOGBONE_MAX).contains(&bend) {
            continue;
        }
        let Some(dir) = (t_in - t_out).normalized() else { continue };
        let reach = away / (bend * 0.5).cos() - away;
        if !(reach > 1e-3) {
            continue;
        }
        let corner = piece.end();
        let tip = corner + dir * reach;
        out.push(Piece::Line { a: corner, b: tip });
        out.push(Piece::Line { a: tip, b: corner });
    }
    out
}

/// Collects moves, keeping the tool's position.
pub(crate) struct Builder {
    moves: Vec<Move>,
    pos: Option<Vec3>,
    h: Heights,
    feeds: Feeds,
}

impl Builder {
    pub(crate) fn new(cut: &Cut) -> Builder {
        Builder { moves: Vec::new(), pos: None, h: cut.heights, feeds: cut.feeds }
    }

    /// The moves collected.
    pub(crate) fn into_moves(self) -> Vec<Move> {
        self.moves
    }

    pub(crate) fn push(&mut self, m: Move) -> Result<()> {
        if self.moves.len() >= MAX_MOVES {
            return Err(CamError::TooLarge(format!("the toolpath has more than {MAX_MOVES} moves")));
        }
        if let Some(to) = m.target() {
            self.pos = Some(to);
        }
        self.moves.push(m);
        Ok(())
    }

    fn at(&self, p: Vec2) -> bool {
        self.pos.is_some_and(|q| Vec2::new(q.x, q.y).dist(p) <= 1e-9)
    }

    /// Up to the clearance height (if below it), then across to `p`.
    pub(crate) fn travel_to(&mut self, p: Vec2) -> Result<()> {
        if let Some(q) = self.pos {
            if self.at(p) && q.z >= self.h.clearance {
                return Ok(());
            }
            if q.z < self.h.clearance {
                self.push(Move::Rapid { to: Vec3::new(q.x, q.y, self.h.clearance) })?;
            }
        }
        self.push(Move::Rapid { to: p.extend(self.h.clearance) })
    }

    /// Straight down to `z`: rapid to the retract height, then at the plunge feed.
    pub(crate) fn plunge_to(&mut self, z: f64) -> Result<()> {
        let Some(q) = self.pos else { return Err(CamError::Unsafe("a plunge before the first positioning move".into())) };
        if q.z > self.h.retract {
            self.push(Move::Rapid { to: Vec3::new(q.x, q.y, self.h.retract) })?;
        }
        if z < self.pos.map_or(z, |p| p.z) {
            self.push(Move::Feed { to: Vec3::new(q.x, q.y, z), feed: self.feeds.plunge })?;
        }
        Ok(())
    }

    pub(crate) fn cut_to(&mut self, p: Vec2, z: f64) -> Result<()> {
        if self.at(p) && self.pos.is_some_and(|q| (q.z - z).abs() <= 1e-9) {
            return Ok(());
        }
        self.push(Move::Feed { to: p.extend(z), feed: self.feeds.cut })
    }

    /// Cuts along `piece` from wherever the tool is (within the offsetting's joining tolerance
    /// of the piece's start), going evenly from depth `z0` to `z1`.
    pub(crate) fn cut_piece(&mut self, piece: &Piece, z0: f64, z1: f64) -> Result<()> {
        match *piece {
            Piece::Line { b, .. } => self.cut_to(b, z1),
            Piece::Arc { c, sweep, .. } => {
                // Halves, so that no arc move comes near a full turn.
                let parts = if sweep.abs() > PI { 2 } else { 1 };
                for k in 1..=parts {
                    let t = k as f64 / parts as f64;
                    let to = piece.point_at(t).extend(z0 + (z1 - z0) * t);
                    self.push(Move::Arc { to, center: c, ccw: sweep > 0.0, feed: self.feeds.cut })?;
                }
                Ok(())
            }
        }
    }

    pub(crate) fn cut_loop(&mut self, lp: &[Piece], z: f64) -> Result<()> {
        lp.iter().try_for_each(|piece| self.cut_piece(piece, z, z))
    }

    /// Goes down to `z` along `lp`, no steeper than `angle`, round as often as that takes; the
    /// tool ends where the loop starts. Straight down when there is no angle or the loop is too
    /// short to ramp along.
    pub(crate) fn ramp_loop(&mut self, lp: &[Piece], z: f64, angle: f64) -> Result<()> {
        let Some(from) = self.pos.map(|p| p.z) else { return Err(CamError::Unsafe("a ramp before the first positioning move".into())) };
        let drop = from - z;
        if !(drop > 1e-9) {
            return Ok(());
        }
        let length: f64 = lp.iter().map(Piece::length).sum();
        let laps = (drop / angle.tan() / length - 1e-9).ceil().max(1.0);
        if !(angle > 0.0) || !(length > 1e-3) || !(laps <= MAX_RAMP_LAPS) {
            return self.plunge_to(z);
        }
        let total = laps * length;
        let mut done = 0.0;
        for _ in 0..laps as usize {
            for piece in lp {
                let z0 = from - drop * done / total;
                done += piece.length();
                self.cut_piece(piece, z0, from - drop * (done / total).min(1.0))?;
            }
        }
        // Exactly at depth, whatever the rounding of the last step.
        match self.pos {
            Some(p) => self.cut_to(Vec2::new(p.x, p.y), z),
            None => Ok(()),
        }
    }

    /// Ramps from the current height to `z` through an optional lead and then around `lp`.
    /// The lead is used only on the first lap; the tool finishes at the loop's start. An explicit
    /// ramp never silently becomes a plunge here: an impractical number of laps is refused.
    fn ramp_lead_loop(&mut self, lead: Option<&Piece>, lp: &[Piece], z: f64, angle: f64) -> Result<()> {
        let Some(from) = self.pos.map(|p| p.z) else { return Err(CamError::Unsafe("a ramp before the first positioning move".into())) };
        let drop = from - z;
        if !(drop > 1e-9) {
            // A zero-height pass still has to travel through its checked lead before the loop.
            if let Some(piece) = lead {
                self.cut_piece(piece, from, from)?;
            }
            return Ok(());
        }
        if !(angle > 0.0 && angle.is_finite()) {
            return self.plunge_to(z);
        }
        let lead_length = lead.map_or(0.0, Piece::length);
        let loop_length: f64 = lp.iter().map(Piece::length).sum();
        if !(loop_length > 1e-3 && loop_length.is_finite() && lead_length.is_finite()) {
            return invalid("a ramp with its lead needs a finite, nonempty contour");
        }
        let laps = ((drop / angle.tan() - lead_length) / loop_length - 1e-9).ceil().max(1.0);
        if !(laps <= MAX_RAMP_LAPS) {
            return invalid(format!("the requested ramp needs more than {MAX_RAMP_LAPS} laps; use a steeper angle or a longer contour"));
        }
        let total = lead_length + laps * loop_length;
        let mut done = 0.0;
        if let Some(piece) = lead {
            let z0 = from - drop * done / total;
            done += piece.length();
            self.cut_piece(piece, z0, from - drop * (done / total).min(1.0))?;
        }
        for _ in 0..laps as usize {
            for piece in lp {
                let z0 = from - drop * done / total;
                done += piece.length();
                self.cut_piece(piece, z0, from - drop * (done / total).min(1.0))?;
            }
        }
        match self.pos {
            Some(p) => self.cut_to(Vec2::new(p.x, p.y), z),
            None => Ok(()),
        }
    }

    /// Up to the retract height (if below it), then across to `p` at that height: the return
    /// between passes, where the tool goes back to where it plunges.
    pub(crate) fn return_to(&mut self, p: Vec2) -> Result<()> {
        if let Some(q) = self.pos
            && q.z < self.h.retract
        {
            self.push(Move::Rapid { to: Vec3::new(q.x, q.y, self.h.retract) })?;
        }
        if !self.at(p) {
            self.push(Move::Rapid { to: p.extend(self.h.retract) })?;
        }
        Ok(())
    }

    /// Up to `z` at a rapid: over a tab the tool must not cut.
    fn lift_to(&mut self, z: f64) -> Result<()> {
        let Some(q) = self.pos else { return Err(CamError::Unsafe("a lift before the first positioning move".into())) };
        if z > q.z + 1e-9 {
            self.push(Move::Rapid { to: Vec3::new(q.x, q.y, z) })?;
        }
        Ok(())
    }

    /// How many moves are collected.
    pub(crate) fn len(&self) -> usize {
        self.moves.len()
    }

    /// Where the tool is (work coordinates).
    pub(crate) fn pos(&self) -> Option<Vec3> {
        self.pos
    }

    pub(crate) fn retract(&mut self) -> Result<()> {
        match self.pos {
            Some(q) if q.z < self.h.clearance => self.push(Move::Rapid { to: Vec3::new(q.x, q.y, self.h.clearance) }),
            _ => Ok(()),
        }
    }

    pub(crate) fn finish(mut self) -> Result<Toolpath> {
        self.retract()?;
        let path = Toolpath::new(self.moves);
        verify(&path, &self.h)?;
        Ok(path)
    }
}

pub(crate) fn check_ramp(angle: f64) -> Result<()> {
    if (0.0..=1.5).contains(&angle) { Ok(()) } else { invalid("the ramp angle must be between 0 and 85 degrees") }
}

/// Stock left on a wall: positive leaves material for a finishing pass, negative cuts that much
/// into the part (a fit with clearance, a worn part to clean up). The tool centre then still runs
/// outside the wall, so a negative value must stay smaller than the tool's radius.
pub(crate) fn check_leave(leave: f64, tool: &Tool) -> Result<()> {
    if !(leave.is_finite() && leave <= MAX_COORD) {
        return invalid("the stock to leave must be a number of at most 1e6 mm");
    }
    let r = tool.radius();
    if leave <= -r + 1e-6 {
        return invalid(format!(
            "a negative stock to leave of {leave:.3} mm would put the tool's centre on or past the wall: it must stay above -{r:.3} mm (the tool's radius)"
        ));
    }
    Ok(())
}

/// A milling operation needs a tool that cuts with its side: a drill only cuts at its point.
pub(crate) fn mills(tool: &Tool) -> Result<()> {
    if tool.kind.cuts_down() {
        invalid(format!("a {} cannot mill: it cuts only straight down", tool.kind.label()))
    } else if tool.kind == ToolKind::ThreadMill {
        invalid("a thread mill cuts threads only")
    } else {
        Ok(())
    }
}

/// The loop turned to start at its corner nearest to `p`.
pub(crate) fn start_near(lp: &[Piece], p: Vec2) -> Vec<Piece> {
    let first = lp.iter().enumerate().min_by(|a, b| a.1.start().dist(p).total_cmp(&b.1.start().dist(p))).map_or(0, |(i, _)| i);
    lp.iter().cycle().skip(first).take(lp.len()).copied().collect()
}

/// The loop turned to start at its point nearest to `p`, splitting the piece there.
pub(crate) fn start_at(lp: &[Piece], p: Vec2) -> Vec<Piece> {
    let nearest = lp.iter().enumerate().min_by(|a, b| a.1.dist(p).total_cmp(&b.1.dist(p)));
    let Some((index, piece)) = nearest else { return lp.to_vec() };
    let t = piece.param_near(p);
    let (before, after) = (piece.sub(0.0, t), piece.sub(t, 1.0));
    let mut out = Vec::with_capacity(lp.len() + 1);
    if after.length() > 1e-9 {
        out.push(after);
    }
    out.extend(lp.iter().skip(index + 1).chain(lp.iter().take(index)).copied());
    if before.length() > 1e-9 {
        out.push(before);
    }
    if out.is_empty() { lp.to_vec() } else { out }
}

/// Follows the boundaries of `regions` on the chosen side, one loop after the other, each
/// down through every depth pass before the next.
pub fn contour(regions: &[Region2], tool: &Tool, params: &ContourParams, cut: &Cut) -> Result<Toolpath> {
    contour_from(regions, tool, params, cut, None)
}

/// [`contour`], each loop starting at its point nearest to `start` (work XY) when given.
pub fn contour_from(regions: &[Region2], tool: &Tool, params: &ContourParams, cut: &Cut, start: Option<Vec2>) -> Result<Toolpath> {
    contour_with(regions, tool, params, &Leads::default(), cut, start)
}

/// [`contour_from`] with leads: the tool comes onto each loop from its free side, and leaves it
/// to the free side, along `leads` (a closed loop ramps down along itself only with `Direct`
/// leads and no overlap).
pub fn contour_with(regions: &[Region2], tool: &Tool, params: &ContourParams, leads: &Leads, cut: &Cut, start: Option<Vec2>) -> Result<Toolpath> {
    contour_with_tabs(regions, tool, params, leads, &Tabs::default(), cut, start)
}

/// [`contour_with`] also leaving holding tabs (`bridges`) on each loop: on every depth pass that
/// reaches below a tab's top the tool lifts over the tab and crosses it at that height, so the
/// part stays attached to the stock until the tabs are cut by hand.
#[allow(clippy::too_many_arguments)]
pub fn contour_with_tabs(
    regions: &[Region2],
    tool: &Tool,
    params: &ContourParams,
    leads: &Leads,
    tabs: &Tabs,
    cut: &Cut,
    start: Option<Vec2>,
) -> Result<Toolpath> {
    if start.is_some_and(|p| !p.is_finite() || p.x.abs() > MAX_COORD || p.y.abs() > MAX_COORD) {
        return invalid("the start point must be finite and within 1e6 mm");
    }
    tool.validate()?;
    mills(tool)?;
    cut.validate()?;
    leads.validate()?;
    tabs.validate()?;
    check_leave(params.stock_to_leave, tool)?;
    check_ramp(params.ramp_angle)?;
    if params.ramp_angle > 0.0 && !tabs.is_empty() {
        return Err(CamError::Unsupported("ramping with holding tabs is not supported yet; cut without tabs or use a straight plunge".into()));
    }
    let shape = Shape::from_regions(regions, params.tolerance)?;
    let away = tool.radius() + params.stock_to_leave;
    let loops = match params.side {
        Side::Outside => shape.offset(-away)?,
        Side::Inside => shape.offset(away)?,
        Side::On => shape.loops().to_vec(),
    };
    if loops.is_empty() {
        return invalid("the tool does not fit the profile");
    }
    // Loops come with the regions on their left. Around a part that puts the wall on the left
    // (conventional), inside an opening on the right (climb).
    let natural_is_climb = params.side != Side::Outside;
    let levels = cut.levels()?;
    let mut b = Builder::new(cut);
    for lp in &loops {
        let lp = if params.climb == natural_is_climb { lp.clone() } else { reversed(lp) };
        let lp = match start {
            Some(p) => start_at(&lp, p),
            None => lp,
        };
        let lp = if params.dogbone && params.side != Side::On { dogbones(&lp, away) } else { lp };
        let Some(first) = lp.first() else { continue };
        if leads.is_direct() && tabs.is_empty() {
            b.travel_to(first.start())?;
            // Down to the last pass (through what it cut), then into the material along the loop.
            b.plunge_to(cut.heights.top)?;
            for &z in &levels {
                b.ramp_loop(&lp, z, params.ramp_angle)?;
                b.cut_loop(&lp, z)?;
                b.cut_to(first.start(), z)?;
            }
        } else {
            cut_loop_with_leads(&mut b, &shape, tool, params, leads, tabs, cut, &levels, &lp)?;
        }
        b.retract()?;
    }
    b.finish()
}

/// One closed loop, every depth pass with its lead-in and lead-out: plunge at the lead-in's
/// start, lead in, cut the loop (and the overlap past its start), lead out; then back to the
/// plunge point for the next pass. Passes below the tabs' top lift over each tab.
#[allow(clippy::too_many_arguments)]
fn cut_loop_with_leads(
    b: &mut Builder,
    shape: &Shape,
    tool: &Tool,
    params: &ContourParams,
    leads: &Leads,
    tabs: &Tabs,
    cut: &Cut,
    levels: &[f64],
    lp: &[Piece],
) -> Result<()> {
    let Some(first) = lp.first() else { return Ok(()) };
    let s = first.start();
    let t_in = first.tangent_at(0.0);
    let in_piece = lead_in(&leads.lead_in, s, t_in, free_normal(shape, params.side, s, t_in));
    if let Some(piece) = &in_piece
        && !lead_is_clear(shape, params.side, piece, tool.radius())
    {
        return invalid("the lead-in would cut into the part: make it shorter or pick another");
    }
    let mut run = lp.to_vec();
    if leads.overlap > 0.0 {
        run_overlap(&mut run, lp, leads.overlap)?;
    }
    let Some(run_end) = run.last() else { return Ok(()) };
    let e = run_end.end();
    let t_out = run_end.tangent_at(1.0);
    let out_piece = lead_out(&leads.lead_out, e, t_out, free_normal(shape, params.side, e, t_out));
    if let Some(piece) = &out_piece
        && !lead_is_clear(shape, params.side, piece, tool.radius())
    {
        return invalid("the lead-out would cut into the part: make it shorter or pick another");
    }
    // Tabs: their centres along the loop, so the overlap past the start meets the same ones.
    let loop_len: f64 = lp.iter().map(Piece::length).sum();
    let run_len: f64 = run.iter().map(Piece::length).sum();
    let (centres, step) = tabs.centres(loop_len)?;
    let tool_diameter = 2.0 * tool.radius();
    tabs.check_fit(step, cut.heights.top - cut.heights.bottom, tool_diameter)?;
    let windows = tab_windows(&centres, tabs.window(tool_diameter), loop_len, run_len);
    let tab_top = cut.heights.bottom + tabs.height;
    let plunge = in_piece.map_or(s, |piece| piece.start());
    b.travel_to(plunge)?;
    for (k, &z) in levels.iter().enumerate() {
        if k > 0 {
            // Only the first ramp uses the lead. Its start is not cleared uniformly, while the
            // previous ramp left the loop's start exactly at the previous level.
            b.return_to(if params.ramp_angle > 0.0 { s } else { plunge })?;
        }
        if params.ramp_angle > 0.0 {
            let from = k.checked_sub(1).and_then(|previous| levels.get(previous)).copied().unwrap_or(cut.heights.top);
            b.plunge_to(from)?;
            b.ramp_lead_loop(if k == 0 { in_piece.as_ref() } else { None }, lp, z, params.ramp_angle)?;
        } else {
            b.plunge_to(z)?;
            if let Some(piece) = &in_piece {
                b.cut_piece(piece, z, z)?;
            }
        }
        if windows.is_empty() || z >= tab_top - 1e-9 {
            b.cut_loop(&run, z)?;
        } else {
            cut_run_with_tabs(b, &run, z, tab_top, &windows)?;
        }
        if let Some(piece) = &out_piece {
            b.cut_piece(piece, z, z)?;
        }
    }
    Ok(())
}

/// The tab windows as arc-length spans along the cut, the overlap past the start included.
fn tab_windows(centres: &[f64], width: f64, loop_len: f64, run_len: f64) -> Vec<(f64, f64)> {
    if centres.is_empty() {
        return Vec::new();
    }
    let half = width * 0.5;
    let mut windows: Vec<(f64, f64)> = centres.iter().map(|&c| (c - half, (c + half).min(loop_len))).collect();
    let overlap = (run_len - loop_len).max(0.0);
    if overlap > 0.0 {
        let first_run = windows.clone();
        for (a, b) in first_run {
            let (a, b) = (a + loop_len, (b + loop_len).min(run_len));
            if a < run_len - 1e-9 {
                windows.push((a, b));
            }
        }
    }
    windows.sort_by(|x, y| x.0.total_cmp(&y.0));
    windows
}

/// Cuts `run` at depth `z`, lifting over each tab window to `tab_top` and crossing it there.
fn cut_run_with_tabs(b: &mut Builder, run: &[Piece], z: f64, tab_top: f64, windows: &[(f64, f64)]) -> Result<()> {
    let mut pos = 0.0;
    for piece in run {
        let len = piece.length();
        let (from, to) = (pos, pos + len);
        pos = to;
        if !(len > 1e-12) {
            continue;
        }
        let mut cuts = vec![from, to];
        for &(a, b) in windows {
            if a > from + 1e-9 && a < to - 1e-9 {
                cuts.push(a);
            }
            if b > from + 1e-9 && b < to - 1e-9 {
                cuts.push(b);
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|x, y| (*x - *y).abs() <= 1e-9);
        for pair in cuts.windows(2) {
            let (s0, s1) = (pair[0], pair[1]);
            if !(s1 > s0 + 1e-12) {
                continue;
            }
            let (t0, t1) = (((s0 - from) / len).clamp(0.0, 1.0), ((s1 - from) / len).clamp(0.0, 1.0));
            let part = piece.sub(t0, t1);
            let mid = (s0 + s1) * 0.5;
            if windows.iter().any(|&(a, b)| mid > a && mid < b) {
                b.lift_to(tab_top)?;
                b.cut_piece(&part, tab_top, tab_top)?;
                b.plunge_to(z)?;
            } else {
                b.cut_piece(&part, z, z)?;
            }
        }
    }
    Ok(())
}

/// The unit normal of the side the tool is on at `p`, where the contour runs along `t`:
/// away from the region around a part and into an opening (both the side farther from the
/// boundary), the left of the travel on it.
pub(crate) fn free_normal(shape: &Shape, side: Side, p: Vec2, t: Vec2) -> Vec2 {
    let n = t.perp();
    if side == Side::On {
        return n;
    }
    let probe = (shape.dist(p) * 0.5).max(1e-3);
    if shape.dist(p + n * probe) >= shape.dist(p - n * probe) { n } else { -n }
}

/// Whether a lead stays clear of the part. The tool may touch an open contour it rides on.
pub(crate) fn lead_is_clear(shape: &Shape, side: Side, piece: &Piece, r: f64) -> bool {
    let n = ((piece.length() / (r * 0.25).max(1e-3)).ceil()).clamp(1.0, 512.0) as usize;
    (0..=n).all(|i| {
        let p = piece.point_at(i as f64 / n as f64);
        match side {
            Side::Inside => shape.clear(p, r),
            Side::Outside => shape.dist(p) >= r - 1e-6,
            // The whole loop rides the boundary: only the free side can be told.
            Side::On => true,
        }
    })
}

/// Appends the first `overlap` mm of `lp` to `run`, the loop running on past its start.
pub(crate) fn run_overlap(run: &mut Vec<Piece>, lp: &[Piece], overlap: f64) -> Result<()> {
    let total: f64 = lp.iter().map(Piece::length).sum();
    if !(overlap < total) {
        return invalid("the overlap must be shorter than the contour");
    }
    let mut left = overlap;
    for piece in lp {
        if !(left > 1e-9) {
            break;
        }
        let len = piece.length();
        if len >= left {
            run.push(piece.sub(0.0, left / len));
            left = 0.0;
        } else {
            run.push(*piece);
            left -= len;
        }
    }
    Ok(())
}

/// Follows each open path, offset by the tool radius (+ stock) to `side`, through every depth
/// pass, each pass in the same direction: lead in, cut, lead out, up, back to the plunge point.
pub fn contour_open(paths: &[OpenPath], tool: &Tool, params: &OpenContourParams, leads: &Leads, cut: &Cut) -> Result<Toolpath> {
    tool.validate()?;
    mills(tool)?;
    cut.validate()?;
    params.validate()?;
    leads.validate()?;
    if paths.is_empty() || paths.len() > 1_000 {
        return invalid("open milling needs 1 to 1000 paths");
    }
    let levels = cut.levels()?;
    let mut b = Builder::new(cut);
    for path in paths {
        let chain = crate::open::offset_path(path, params, tool.radius())?;
        cut_open_chain(&mut b, &chain, params, leads, &levels)?;
        b.retract()?;
    }
    b.finish()
}

fn cut_open_chain(b: &mut Builder, chain: &[Piece], params: &OpenContourParams, leads: &Leads, levels: &[f64]) -> Result<()> {
    let (Some(first), Some(last)) = (chain.first(), chain.last()) else {
        return invalid("the tool does not fit the open contour");
    };
    let t_in = first.tangent_at(0.0);
    let in_piece = lead_in(&leads.lead_in, first.start(), t_in, side_normal(params.side, t_in));
    let t_out = last.tangent_at(1.0);
    let out_piece = lead_out(&leads.lead_out, last.end(), t_out, side_normal(params.side, t_out));
    let plunge = in_piece.map_or(first.start(), |piece| piece.start());
    b.travel_to(plunge)?;
    for (k, &z) in levels.iter().enumerate() {
        if k > 0 {
            b.return_to(plunge)?;
        }
        b.plunge_to(z)?;
        if let Some(piece) = &in_piece {
            b.cut_piece(piece, z, z)?;
        }
        b.cut_loop(chain, z)?;
        if let Some(piece) = &out_piece {
            b.cut_piece(piece, z, z)?;
        }
    }
    Ok(())
}

/// Clears `regions` (holes are islands) with rings parallel to the boundary, from the inside out.
pub fn pocket(regions: &[Region2], tool: &Tool, params: &PocketParams, cut: &Cut) -> Result<Toolpath> {
    tool.validate()?;
    mills(tool)?;
    cut.validate()?;
    check_leave(params.stock_to_leave, tool)?;
    check_ramp(params.ramp_angle)?;
    let r = tool.radius();
    if !(params.stepover > 0.0) || !(params.stepover <= tool.diameter) {
        return invalid("the stepover must be above 0 and at most the tool diameter");
    }
    let shape = Shape::from_regions(regions, params.tolerance)?;
    let wall = r + params.stock_to_leave;
    let rings = pocket_rings(&shape, tool, params)?;
    let mut b = Builder::new(cut);
    // The depth already cut wherever this pass's rings run.
    let mut cleared = cut.heights.top;
    for z in cut.levels()? {
        // Whether the tool is down in this level's cut.
        let mut down: Option<Vec2> = None;
        for lp in rings.iter().rev().flatten() {
            // Offset loops keep the pocket on their left, so the wall is on the right: climb.
            let lp = if params.climb { lp.clone() } else { reversed(lp) };
            let lp = start_near(&lp, down.unwrap_or_default());
            let Some(first) = lp.first() else { continue };
            let start = first.start();
            match down {
                Some(from) if link_is_clear(&shape, from, start, wall, r) => b.cut_to(start, z)?,
                _ => {
                    b.travel_to(start)?;
                    b.plunge_to(cleared)?;
                    b.ramp_loop(&lp, z, params.ramp_angle)?;
                }
            }
            // Rings far apart do not reach into a sharp corner between them: there the tool
            // steps towards the next ring's corner and back.
            let inward = if params.climb { 1.0 } else { -1.0 };
            for (piece, next) in lp.iter().zip(lp.iter().cycle().skip(1)) {
                b.cut_piece(piece, z, z)?;
                if let Some(to) = corner_spur(piece, next, inward, params.stepover, r).filter(|to| link_is_clear(&shape, piece.end(), *to, wall, r)) {
                    b.cut_to(to, z)?;
                    b.cut_to(piece.end(), z)?;
                }
            }
            b.cut_to(start, z)?;
            down = Some(start);
        }
        cleared = z;
        b.retract()?;
    }
    b.finish()
}

/// The rings a pocket cuts, outermost first: the boundary moved in by the tool's radius and the
/// stock to leave, then one stepover further each time, plus the extra rings that clear what
/// passes more than a radius apart would leave. Each ring holds its loops, the pocket on their left.
pub(crate) fn pocket_rings(shape: &Shape, tool: &Tool, params: &PocketParams) -> Result<Vec<Vec<Vec<Piece>>>> {
    let r = tool.radius();
    let wall = r + params.stock_to_leave;
    let mut rings: Vec<Vec<Vec<Piece>>> = Vec::new();
    loop {
        let ring = shape.offset(wall + params.stepover * rings.len() as f64)?;
        if ring.is_empty() {
            break;
        }
        rings.push(ring);
        if rings.len() > MAX_RINGS {
            return Err(CamError::TooLarge(format!("the pocket needs more than {MAX_RINGS} passes; use a larger stepover")));
        }
    }
    if rings.is_empty() {
        return invalid("the tool does not fit the pocket");
    }
    if params.dogbone
        && let Some(outer) = rings.first_mut()
    {
        *outer = outer.iter().map(|lp| dogbones(lp, wall)).collect();
    }
    // Rings more than a radius apart leave material wherever the next ring in does not run
    // within a radius: the middle of a part of the pocket it no longer fits in, a passage that
    // narrows. A ring a radius further in clears it; it is cut where some stretch of it is out
    // of the next ring's reach (corners between rings are cleared by the spurs below).
    if params.stepover > r + 1e-9 {
        let mut passes = Vec::new();
        for (k, ring) in rings.iter().enumerate() {
            passes.push(ring.clone());
            let next: Vec<&Piece> = rings.get(k + 1).into_iter().flatten().flatten().collect();
            let reached = |p: Vec2| next.iter().any(|piece| piece.dist(p) <= r + 1e-6);
            let extra: Vec<Vec<Piece>> = shape
                .offset(wall + params.stepover * k as f64 + r)?
                .into_iter()
                .filter(|lp| lp.iter().any(|piece| [0.25, 0.5, 0.75].iter().any(|t| !reached(piece.point_at(*t)))))
                .collect();
            if !extra.is_empty() {
                passes.push(extra);
            }
        }
        rings = passes;
    }
    Ok(rings)
}

/// Where to step to from the corner between `piece` and `next` so that the corner between
/// this ring and the next one in (`gap` away) is cleared: along the corner's bisector, to within
/// a radius of the next ring's corner. `inward`: 1 with the pocket on the loop's left, −1 on
/// its right. `None` where the rings' own passes already clear the corner.
fn corner_spur(piece: &Piece, next: &Piece, inward: f64, gap: f64, r: f64) -> Option<Vec2> {
    let (t_in, t_out) = (piece.tangent_at(1.0), next.tangent_at(0.0));
    let bend = crate::piece::turn(t_in, t_out);
    // Half the corner's inside angle has this sine.
    let sharp = (bend.abs() * 0.5).cos();
    if bend * inward <= 1e-6 || sharp < 0.05 || gap <= r * (1.0 + sharp) + 1e-9 {
        return None;
    }
    let dir = (t_out - t_in).normalized()?;
    Some(piece.end() + dir * (gap / sharp - r))
}

/// Whether the tool can feed straight from `a` to `b` without touching a wall.
fn link_is_clear(shape: &Shape, a: Vec2, b: Vec2, wall: f64, r: f64) -> bool {
    let n = ((a.dist(b) / (r * 0.25).max(1e-3)).ceil()).clamp(1.0, 2000.0) as usize;
    (0..=n).all(|i| shape.clear(a.lerp(b, i as f64 / n as f64), wall))
}

/// How facing lays its passes over the stock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FaceStrategy {
    /// Lanes side by side, back and forth: each lane starts where the last one ended.
    #[default]
    Zigzag,
    /// Lanes side by side, every one the same way, climb milling; between lanes the tool goes up
    /// to the clearance height and back to the start side.
    OneWay,
    /// Rectangular rings from the stock's edge in to its middle, climb milling.
    SpiralIn,
    /// Rectangular rings from the middle out to the stock's edge, climb milling; the tool ramps
    /// down in the middle ([`FACE_RAMP`]).
    SpiralOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaceParams {
    /// Distance between lanes or rings (mm), at most the tool diameter. Rings are set no more
    /// than [`RING_GAP`] radii apart, so their corners are cleared too.
    pub stepover: f64,
    /// How far the tool's edge clears the stock's edge at the ends of each lane and beside the
    /// first and last lane (mm), so no rim is left standing.
    pub overrun: f64,
    /// The lanes' direction (radians from +X): 0 along X, π/2 along Y. Lanes only; rings follow
    /// the stock's edges.
    #[serde(default)]
    pub angle: f64,
    #[serde(default)]
    pub strategy: FaceStrategy,
}

/// The ramp of [`FaceStrategy::SpiralOut`] into each pass, in the middle of the stock (radians, 3°).
pub const FACE_RAMP: f64 = 3.0 * PI / 180.0;

/// The widest gap between two rings, in tool radii: up to it the tool reaches the material on
/// the diagonal between two rings' corners (0.586 · gap ≤ radius).
pub const RING_GAP: f64 = 1.7;

/// Faces the rectangle `lo`–`hi` (work XY, the stock's outline) from the top height down to the
/// bottom in passes no deeper than the stepdown, by `params.strategy`.
///
/// Lanes ([`FaceStrategy::Zigzag`], [`FaceStrategy::OneWay`]) run in `params.angle`'s direction,
/// side by side no more than the stepover apart; each lane reaches as far as the stock does
/// within the tool's reach of it and starts and ends with the tool clear of the stock, so the
/// tool goes down in the air and steps across outside the material. Rings run round the stock's
/// outline, the outermost with the tool's edge `overrun` past it, and at least so far out that
/// its corners take the stock's corners.
pub fn face(lo: Vec2, hi: Vec2, tool: &Tool, params: &FaceParams, cut: &Cut) -> Result<Toolpath> {
    tool.validate()?;
    mills(tool)?;
    cut.validate()?;
    let ok = |p: Vec2| p.is_finite() && p.x.abs() <= MAX_COORD && p.y.abs() <= MAX_COORD;
    if !ok(lo) || !ok(hi) || !(hi.x > lo.x) || !(hi.y > lo.y) {
        return invalid("the area to face needs a finite outline with some width and depth");
    }
    if !(params.stepover > 0.0) || !(params.stepover <= tool.diameter) {
        return invalid("the stepover must be above 0 and at most the tool diameter");
    }
    if !params.overrun.is_finite() || !(0.0..=MAX_COORD).contains(&params.overrun) {
        return invalid("the overrun must be 0 or more");
    }
    if !(params.angle.is_finite() && params.angle.abs() <= 4.0 * PI) {
        return invalid("the facing direction must be an angle between -720 and 720 degrees");
    }
    if !(cut.heights.top > cut.heights.bottom) {
        return invalid("facing needs a start height above the final height");
    }
    match params.strategy {
        FaceStrategy::Zigzag | FaceStrategy::OneWay => face_lanes(lo, hi, tool, params, cut),
        FaceStrategy::SpiralIn | FaceStrategy::SpiralOut => face_rings(lo, hi, tool, params, cut),
    }
}

/// The unit vector at `angle`, exact at the multiples of 90°.
pub(crate) fn direction(angle: f64) -> Vec2 {
    let (s, c) = angle.sin_cos();
    let snap = |v: f64| {
        if v.abs() < 1e-12 {
            0.0
        } else if (v.abs() - 1.0).abs() < 1e-12 {
            v.signum()
        } else {
            v
        }
    };
    Vec2::new(snap(c), snap(s))
}

/// How far along `u` the convex polygon `corners` reaches within the strip of points whose
/// position across (along `w`) lies within `half` of `at`: the smallest and largest, or `None`
/// where the strip misses it.
fn strip_span(corners: &[Vec2], u: Vec2, w: Vec2, at: f64, half: f64) -> Option<(f64, f64)> {
    let across = |p: Vec2| p.x * w.x + p.y * w.y;
    // Keeps the part of `poly` where `inside` (a signed distance) is not negative.
    let clip = |poly: Vec<Vec2>, inside: &dyn Fn(Vec2) -> f64| {
        let mut out = Vec::with_capacity(poly.len() + 2);
        for (i, &p) in poly.iter().enumerate() {
            let q = poly[(i + 1) % poly.len()];
            let (dp, dq) = (inside(p), inside(q));
            if dp >= 0.0 {
                out.push(p);
            }
            if (dp >= 0.0) != (dq >= 0.0) {
                out.push(p.lerp(q, dp / (dp - dq)));
            }
        }
        out
    };
    let low = clip(corners.to_vec(), &|p| across(p) - (at - half));
    let band = clip(low, &|p| (at + half) - across(p));
    let along = band.iter().map(|p| p.x * u.x + p.y * u.y);
    let (a, b) = along.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    (a <= b).then_some((a, b))
}

/// [`FaceStrategy::Zigzag`] and [`FaceStrategy::OneWay`]: lanes along `params.angle`.
fn face_lanes(lo: Vec2, hi: Vec2, tool: &Tool, params: &FaceParams, cut: &Cut) -> Result<Toolpath> {
    let r = tool.radius();
    let clear = r + params.overrun;
    // Along the lanes `u`, across them `w` (to the lanes' left: the uncut side, so one-way lanes
    // along `u` are climb milling).
    let u = direction(params.angle);
    let w = Vec2::new(-u.y, u.x);
    let corners = [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)];
    let across: Vec<f64> = corners.iter().map(|p| p.x * w.x + p.y * w.y).collect();
    let (w_lo, w_hi) = across.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &v| (a.min(v), b.max(v)));
    // The first and last lane put the tool's edge `overrun` past the stock's edge.
    let (first, last) = (w_lo - params.overrun + r, w_hi + params.overrun - r);
    let places: Vec<f64> = if last <= first {
        vec![(w_lo + w_hi) * 0.5]
    } else {
        let n = ((last - first) / params.stepover - 1e-9).ceil().max(1.0);
        if !(n <= MAX_RINGS as f64) {
            return Err(CamError::TooLarge(format!("more than {MAX_RINGS} facing lanes")));
        }
        let n = n as usize;
        (0..=n).map(|k| first + (last - first) * k as f64 / n as f64).collect()
    };
    // Each lane from clear of the stock to clear of it, as far as the stock reaches within the
    // tool's radius of the lane; a lane whose tool misses the stock is left out.
    let lanes: Vec<(f64, f64, f64)> =
        places.iter().filter_map(|&c| strip_span(&corners, u, w, c, r).map(|(a0, a1)| (c, a0 - clear, a1 + clear))).collect();
    if lanes.is_empty() {
        return invalid("the tool does not reach the area to face");
    }
    let at = |a: f64, c: f64| Vec2::new(u.x * a + w.x * c, u.y * a + w.y * c);
    let levels = cut.levels()?;
    if levels.len().saturating_mul(lanes.len().saturating_mul(4).saturating_add(4)) > MAX_MOVES {
        return Err(CamError::TooLarge("too many facing moves".into()));
    }
    let mut b = Builder::new(cut);
    for &z in &levels {
        match params.strategy {
            FaceStrategy::OneWay => {
                for &(c, a0, a1) in &lanes {
                    // Up and back over the stock at the clearance height, down in the air.
                    b.travel_to(at(a0, c))?;
                    b.plunge_to(z)?;
                    b.cut_to(at(a1, c), z)?;
                }
            }
            _ => {
                let (c, a0, _) = lanes[0];
                b.travel_to(at(a0, c))?;
                b.plunge_to(z)?;
                for (k, &(c, a0, a1)) in lanes.iter().enumerate() {
                    let forward = k % 2 == 0;
                    if k > 0 {
                        // Across to this lane beyond the end of both lanes: past both, the tool
                        // is clear of the stock all the way across (two lanes' strips cover the
                        // band between them, the stepover being at most the diameter).
                        let (pc, pa0, pa1) = lanes[k - 1];
                        let a = if forward { pa0.min(a0) } else { pa1.max(a1) };
                        b.cut_to(at(a, pc), z)?;
                        b.cut_to(at(a, c), z)?;
                    }
                    let (from, to) = if forward { (a0, a1) } else { (a1, a0) };
                    b.cut_to(at(from, c), z)?;
                    b.cut_to(at(to, c), z)?;
                }
            }
        }
        b.retract()?;
    }
    b.finish()
}

/// [`FaceStrategy::SpiralIn`] and [`FaceStrategy::SpiralOut`]: rectangular rings round the
/// stock's outline, evenly apart, the innermost a line (or a point) along the middle.
fn face_rings(lo: Vec2, hi: Vec2, tool: &Tool, params: &FaceParams, cut: &Cut) -> Result<Toolpath> {
    let r = tool.radius();
    // The outermost ring is this far inside the outline (outside when negative): the tool's edge
    // `overrun` past it, and close enough that the ring's corners reach the stock's corners.
    let d0 = (r - params.overrun).min(r * std::f64::consts::FRAC_1_SQRT_2 * 0.98);
    let (half_x, half_y) = ((hi.x - lo.x) * 0.5, (hi.y - lo.y) * 0.5);
    let reach = half_x.min(half_y) - d0;
    if !(reach > 1e-9) {
        // A stock no wider than the tool: one lane along it clears it.
        let angle = if half_x >= half_y { 0.0 } else { PI * 0.5 };
        return face_lanes(lo, hi, tool, &FaceParams { angle, strategy: FaceStrategy::Zigzag, ..*params }, cut);
    }
    let widest = params.stepover.min(RING_GAP * r);
    let n = (reach / widest - 1e-9).ceil().max(1.0);
    if !(n <= MAX_RINGS as f64) {
        return Err(CamError::TooLarge(format!("more than {MAX_RINGS} facing rings")));
    }
    let n = n as usize;
    let gap = reach / n as f64;
    let mid = Vec2::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5);
    // Ring `k` counter-clockwise from its corner at `lo`; the last (`k == n`) is the middle line
    // along the longer side, or the middle point of a square.
    let ring = |k: usize| -> Vec<Vec2> {
        if k == n {
            let along_x = (half_x - half_y).max(0.0);
            let along_y = (half_y - half_x).max(0.0);
            return vec![Vec2::new(mid.x - along_x, mid.y - along_y), Vec2::new(mid.x + along_x, mid.y + along_y)];
        }
        let d = d0 + gap * k as f64;
        let (x0, x1, y0, y1) = (lo.x + d, hi.x - d, lo.y + d, hi.y - d);
        vec![Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]
    };
    let levels = cut.levels()?;
    if levels.len().saturating_mul((n + 1).saturating_mul(6).saturating_add(8)) > MAX_MOVES {
        return Err(CamError::TooLarge("too many facing moves".into()));
    }
    let mut b = Builder::new(cut);
    let mut cleared = cut.heights.top;
    for &z in &levels {
        if params.strategy == FaceStrategy::SpiralIn {
            // In from the side, in the air beside the outermost ring's first edge.
            let corner = ring(0)[0];
            b.travel_to(Vec2::new(lo.x - r - params.overrun, corner.y))?;
            b.plunge_to(z)?;
            for k in 0..=n {
                let pts = ring(k);
                // Counter-clockwise, the uncut middle on the left: climb milling.
                for p in pts.iter().chain(pts.first().filter(|_| k < n)) {
                    b.cut_to(*p, z)?;
                }
            }
        } else {
            let middle = ring(n);
            let (p, q) = (middle[0], middle[1]);
            // The ramp runs along the middle line there and back, or round the innermost ring
            // when the middle is a point.
            let path: Vec<Vec2> = if p.dist(q) > 1e-6 { vec![p, q, p] } else { clockwise(&ring(n - 1)) };
            let pieces: Vec<Piece> = path.windows(2).map(|s| Piece::Line { a: s[0], b: s[1] }).collect();
            b.travel_to(path[0])?;
            b.plunge_to(cleared)?;
            b.ramp_lead_loop(None, &pieces, z, FACE_RAMP)?;
            b.cut_loop(&pieces, z)?;
            for k in (0..n).rev() {
                // Clockwise, the uncut rim on the left: climb milling.
                let pts = clockwise(&ring(k));
                for p in &pts {
                    b.cut_to(*p, z)?;
                }
            }
        }
        cleared = z;
        b.retract()?;
    }
    b.finish()
}

/// A counter-clockwise ring from its first corner, turned clockwise from the same corner and
/// closed there.
fn clockwise(ccw: &[Vec2]) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = ccw.iter().take(1).chain(ccw.iter().skip(1).rev()).copied().collect();
    out.extend(ccw.first().copied());
    out
}
