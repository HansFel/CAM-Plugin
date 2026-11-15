//! The geometry helpers FCam's toolpaths are built on: vectors, planes, 2D profiles (lines and
//! arcs), arc fitting and chains, as traits on `solidcore-record`'s plain data.
//!
//! These files come from SolidCraft's `solidcraft-geom` crate (MIT OR Apache-2.0,
//! <https://github.com/tangency-labs/solidcraft>), taken without the parts that need the
//! solidcore kernel, so FCam builds without it. See `NOTICE.md` at the repository root.

mod aabb2;
mod arcfit;
mod chain;
mod plane;
mod profile;
mod unit_vec3;
mod vec;

pub use aabb2::Aabb2;
pub use arcfit::{Loop2ArcFit, MAX_FIT_PIECES, Region2ArcFit, Seg2ArcFit};
pub use chain::{Chain, Closed, Ends, Open, Path, Planar, Ring};
pub use plane::PlaneGeom;
pub use profile::{Loop2Geom, MAX_DERIVATIVE_ORDER, Region2Geom, Seg2Geom, Similarity2, bezier, regions_apart};
pub use unit_vec3::UnitVec3;
pub use vec::{Vec2Geom, Vec3Geom};

/// The geometry traits of the record's plain data, in scope with `use fcam_geom::prelude::*`.
pub mod prelude {
    pub use crate::{
        Loop2ArcFit as _, Loop2Geom as _, PlaneGeom as _, Region2ArcFit as _, Region2Geom as _, Seg2ArcFit as _, Seg2Geom as _, Vec2Geom as _,
        Vec3Geom as _,
    };
}

/// Geometric tolerance for coincidence tests (mm).
pub const EPS: f64 = 1e-9;
/// Linear tolerance used for "same point" decisions in modelling (mm).
pub const LINEAR_TOL: f64 = 1e-6;

/// `x` if finite, else `fallback`.
pub fn finite_or(x: f64, fallback: f64) -> f64 {
    if x.is_finite() { x } else { fallback }
}
