//! Rest machining of a pocket: a smaller tool clears only what a larger one, used before on the
//! same pocket, could not reach (inner corners, passages narrower than the larger tool).
//!
//! The method is geometric, not simulated. The prior tool's centre reached every point of the
//! pocket moved in by its radius and its stock to leave (`C`); it cleared every point within its
//! radius `R` of `C`. The smaller tool (radius `r`) centred on `p` cuts nothing new when `p` lies
//! within `R − r` of `C`: its whole disc is then inside one of the prior tool's discs. The rest
//! pass keeps the pocket's rings for the smaller tool and cuts only the stretches of them where
//! that is not so, each stretch lengthened to the next point that is, so the tool goes down and
//! comes up where the prior tool cleared the material already.

use solidcore_record::{Region2, Vec2};

use crate::offset::{Shape, reversed};
use crate::ops::{Builder, Cut, PocketParams, check_leave, check_ramp, mills, pocket_rings};
use crate::path::Toolpath;
use crate::piece::Piece;
use crate::tool::Tool;
use crate::{CamError, Result, invalid};

/// Material thinner than this (mm) counts as cleared: it keeps a wall both tools ran along from
/// being cut again for rounding alone.
pub const REST_TOL: f64 = 1e-3;
/// Most points one rest pass tests along its rings.
const MAX_SAMPLES: usize = 2_000_000;
/// Largest coordinate or size accepted (mm).
const MAX_COORD: f64 = 1.0e6;

/// A pocket cut again with a smaller tool after one with a larger tool.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RestParams {
    /// The smaller tool's pocket. Its stepover may be at most the tool's radius: the rest pass
    /// cuts single stretches of rings and has no spurs or extra rings between them.
    pub pocket: PocketParams,
    /// Diameter of the tool that cleared the pocket before (mm); larger than this pass's tool.
    pub prior_diameter: f64,
    /// Stock the prior pass left on the walls (mm).
    pub prior_stock_to_leave: f64,
}

/// Clears what a pocket cut with a tool of `params.prior_diameter` left in `regions`, with the
/// smaller `tool`. The prior pocket must have cleared the same regions to the same depth or
/// deeper: the tool goes down at feed, but where that pocket ran.
///
/// A pocket that left nothing for this tool gives a toolpath without moves.
pub fn pocket_rest(regions: &[Region2], tool: &Tool, params: &RestParams, cut: &Cut) -> Result<Toolpath> {
    tool.validate()?;
    mills(tool)?;
    cut.validate()?;
    let pocket = &params.pocket;
    check_leave(pocket.stock_to_leave, tool)?;
    check_ramp(pocket.ramp_angle)?;
    let r = tool.radius();
    if !(pocket.stepover > 0.0) || !(pocket.stepover <= r + 1e-9) {
        return invalid("the stepover of a rest pass must be above 0 and at most the tool's radius");
    }
    if !(params.prior_diameter.is_finite() && params.prior_diameter <= MAX_COORD) {
        return invalid("the prior tool's diameter must be a finite number");
    }
    if !(params.prior_diameter > tool.diameter + 2.0 * REST_TOL) {
        return invalid("the prior tool must be larger than the rest pass's tool");
    }
    let prior_r = params.prior_diameter * 0.5;
    let prior_leave = params.prior_stock_to_leave;
    if !(prior_leave.is_finite() && prior_leave.abs() <= MAX_COORD) || prior_leave <= -prior_r + 1e-6 {
        return invalid("the prior stock to leave must be a finite number above minus the prior tool's radius");
    }

    let shape = Shape::from_regions(regions, pocket.tolerance)?;
    let rings = pocket_rings(&shape, tool, pocket)?;
    let prior = shape.offset(prior_r + prior_leave)?;
    let prior = if prior.is_empty() { None } else { Some(Shape::from_loops(prior)) };
    let reach = prior_r - r;
    // Whether the prior tool already cleared all that this tool would cut centred on `p`.
    let cleared = |p: Vec2| match &prior {
        Some(c) => c.dist(p) <= reach + REST_TOL || c.inside(p, reach),
        None => false,
    };

    let step = (r * 0.25).max(0.01);
    let mut samples = 0usize;
    // Rings from the inside out, as the pocket cuts them.
    let mut stretches: Vec<Stretch> = Vec::new();
    for lp in rings.iter().rev().flatten() {
        // Offset loops keep the pocket on their left, so the wall is on the right: climb.
        let lp = if pocket.climb { lp.clone() } else { reversed(lp) };
        stretches.extend(rest_stretches(&lp, step, &cleared, &mut samples)?);
    }

    if stretches.is_empty() {
        return Ok(Toolpath::new(Vec::new()));
    }
    let mut b = Builder::new(cut);
    let mut cleared_z = cut.heights.top;
    for z in cut.levels()? {
        for stretch in &stretches {
            let Some(start) = stretch.pieces.first().map(Piece::start) else { continue };
            if b.len() == 0 {
                b.travel_to(start)?
            } else {
                b.return_to(start)?
            }
            if stretch.closed {
                // A whole ring in uncut material: down along it, as the pocket goes down.
                b.plunge_to(cleared_z)?;
                b.ramp_loop(&stretch.pieces, z, pocket.ramp_angle)?;
                b.cut_loop(&stretch.pieces, z)?;
                b.cut_to(start, z)?;
            } else {
                // Both ends lie where the prior tool cleared the full depth.
                b.plunge_to(z)?;
                for piece in &stretch.pieces {
                    b.cut_piece(piece, z, z)?;
                }
            }
        }
        cleared_z = z;
        b.retract()?;
    }
    b.finish()
}

/// A stretch of one ring to cut: open, from cleared material to cleared material, or the whole
/// ring when no point of it is cleared.
#[derive(Clone, Debug)]
struct Stretch {
    pieces: Vec<Piece>,
    closed: bool,
}

/// The stretches of the closed loop `lp` where a tool centred on it would cut material that
/// `cleared` says is left, each including the step before and after it.
fn rest_stretches(lp: &[Piece], step: f64, cleared: &dyn Fn(Vec2) -> bool, samples: &mut usize) -> Result<Vec<Stretch>> {
    // The loop in short steps (piece, t0, t1), each marked when it cuts uncleared material at
    // either end.
    let mut steps: Vec<(usize, f64, f64, bool)> = Vec::new();
    let Some(first) = lp.first() else { return Ok(Vec::new()) };
    let mut prev_clear = cleared(first.start());
    for (index, piece) in lp.iter().enumerate() {
        let n = (piece.length() / step).ceil().clamp(1.0, 100_000.0) as usize;
        *samples = samples.saturating_add(n);
        if *samples > MAX_SAMPLES {
            return Err(CamError::TooLarge("the rest pass would test too many points; use a coarser tolerance or a larger tool".into()));
        }
        for k in 1..=n {
            let (t0, t1) = ((k - 1) as f64 / n as f64, k as f64 / n as f64);
            let clear = cleared(piece.point_at(t1));
            steps.push((index, t0, t1, !(prev_clear && clear)));
            prev_clear = clear;
        }
    }
    if steps.iter().all(|s| s.3) {
        return Ok(vec![Stretch { pieces: lp.to_vec(), closed: true }]);
    }
    // Start after a cleared step, so that no stretch wraps round the loop's start.
    let Some(turn) = steps.iter().position(|s| !s.3) else { return Ok(Vec::new()) };
    steps.rotate_left(turn + 1);
    let mut out = Vec::new();
    let mut current: Vec<(usize, f64, f64)> = Vec::new();
    for (index, t0, t1, cut) in steps {
        if cut {
            match current.last_mut() {
                // The next step along the same piece: one longer part of it.
                Some(last) if last.0 == index && (last.2 - t0).abs() <= 1e-12 => last.2 = t1,
                _ => current.push((index, t0, t1)),
            }
        } else if !current.is_empty() {
            out.push(stretch(lp, &current));
            current.clear();
        }
    }
    if !current.is_empty() {
        out.push(stretch(lp, &current));
    }
    Ok(out)
}

fn stretch(lp: &[Piece], parts: &[(usize, f64, f64)]) -> Stretch {
    let pieces = parts.iter().filter_map(|(index, t0, t1)| lp.get(*index).map(|p| p.sub(*t0, *t1))).filter(|p| p.length() > 1e-9).collect();
    Stretch { pieces, closed: false }
}
