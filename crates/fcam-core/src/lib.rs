//! Manufacturing (CAM) foundation for SolidCraft: cutting tools, toolpaths, 2D contour and
//! pocket milling of planar regions, G-code output through declarative post processors, and a
//! G-code reader that checks what was written against the toolpaths it was written from.
//!
//! Everything here works in a setup's work coordinates: millimetres, tool axis along +Z, feeds
//! in mm/min. The crate knows nothing of documents or the B-rep kernel; the engine hands it
//! regions.
//!
//! The region offsetting is our own: every boundary piece is offset, corners that open away
//! from the offset side get a joining arc, the pieces are cut where they cross, and a piece is
//! kept when its midpoint is no closer to the boundary than the offset distance. Lines and
//! arcs stay lines and arcs, so walls come out as straight moves and true arcs.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod area;
mod check;
mod comp;
mod cutting;
mod gcode;
mod helix;
mod klartext;
mod lead;
mod machine;
mod macros;
mod offset;
mod open;
mod ops;
mod path;
mod piece;
mod plasma;
mod post;
mod readback;
mod rest;
mod sim;
mod slot;
mod tabs;
mod time;
mod tool;

pub use area::{AreaFacing, FaceArea, Island, Keepout, face_area};
pub use check::verify;
pub use comp::{ARC_ROOM, CompArc, CompParams, Compensation, ENTRY_DIAMETERS, contour_compensated};
pub use cutting::{CuttingData, Load, MATERIALS, SPINDLE_EFFICIENCY, Speeds, chip_thinning, cutting_force, load, valid_material};
pub use gcode::{Approach, Operation, Program, emit, parse, parse_lines, safe_height, work_offset_code};
pub use helix::{HelixParams, ThreadParams, helical_bore, thread_mill};
pub use lead::{Lead, Leads};
pub use machine::{MAX_MACHINE_NAME, Machine, MachineKind, Overload, RotaryAxis, Torch, reach};
pub use macros::{MAX_MACRO_LINE, MAX_MACRO_LINES, check_macro, macro_lines};
pub use offset::offset_regions;
pub use open::{OpenContourParams, OpenPath, OpenSide};
pub use ops::{
    ContourParams, Cut, FACE_RAMP, FaceParams, FaceStrategy, Feeds, Heights, PocketParams, Side, contour, contour_from, contour_open, contour_with,
    contour_with_tabs, drill, face, pocket, tap,
};
pub use path::{CompRun, CompSide, DrillCycle, Move, PathStats, Toolpath, arc_sweep};
pub use plasma::{PlasmaParams, plasma};
pub use post::{CommentStyle, Language, LineNumbers, Post, Tapping, Units};
pub use readback::{Readback, allowed_deviation, readback};
pub use rest::{REST_TOL, RestParams, pocket_rest};
pub use sim::{RestMap, SimReport, StockMap};
pub use slot::{SlotParams, slot};
pub use tabs::Tabs;
pub use time::{BLEND_ANGLE, MoveTime, TimeEstimate, TimeModel, estimate, move_times};
pub use tool::{LIBRARY_FORMAT, LIBRARY_VERSION, MAX_LIBRARY_TEXT, MAX_LIBRARY_TOOLS, MAX_TOOL_LENGTH, Tool, ToolHolder, ToolKind, ToolLibraryFile};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CamError {
    #[error("invalid value: {0}")]
    Invalid(String),
    #[error("not supported yet: {0}")]
    Unsupported(String),
    #[error("too large: {0}")]
    TooLarge(String),
    /// A toolpath that breaks a safety rule (a rapid through material, a cut below the
    /// bottom). Operations check their own output, so this reports a defect rather than bad input.
    #[error("unsafe toolpath: {0}")]
    Unsafe(String),
    #[error("G-code line {0}: {1}")]
    Parse(usize, String),
}

pub type Result<T> = std::result::Result<T, CamError>;

pub(crate) fn invalid<T>(why: impl Into<String>) -> Result<T> {
    Err(CamError::Invalid(why.into()))
}

#[cfg(test)]
mod tests;
