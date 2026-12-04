//! Open contours: where the cut starts ("Start bei") and which side of the chain the tool runs on.
//!
//! An open chain has no inside, and the way FCam joins picked edges or curves runs from whichever
//! one came first, so "left" and "right" alone could mean either side. Two fields settle it:
//!
//! - **Start bei** (`start_at`, kept as `start_x`/`start_y`, model mm): an edge clicked near the
//!   end the cut is to begin at, or a sketch point. Each open chain is turned to start at its end
//!   nearest that point, and the cut runs from there, whatever "Gleichlauf" says: left and right
//!   are then seen in that cutting direction, and climb or conventional milling follows from the
//!   side (left: climb, with a clockwise spindle). Without a start the chain runs as joined and
//!   "Gleichlauf" picks the direction, as before.
//! - **Seite** (`open_side`): `auto` takes, for model edges, the side the walls beside the edges
//!   face, where there is no material (`model.faces` normals point out of the part); a sketch has
//!   no material, so there it is left. A field left out stays left, so operations kept from
//!   before plan the same program.

use fcam_core::{OpenPath, OpenSide};
use serde::Deserialize;
use solidcore_record::Vec2;

use crate::model::{ends, reversed};
use crate::selection::START_AT;
use crate::{EntryError, refuse};

/// How much nearer one end must be than the other (mm) for a start point to choose it.
const CLEARLY: f64 = 0.01;

/// The side of an open chain as the form gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SideChoice {
    /// The side without material (model edges); left on a sketch.
    Auto,
    Left,
    Right,
    On,
}

impl SideChoice {
    /// The side itself, or `None` for [`SideChoice::Auto`].
    pub(crate) fn fixed(self) -> Option<OpenSide> {
        match self {
            Self::Auto => None,
            Self::Left => Some(OpenSide::Left),
            Self::Right => Some(OpenSide::Right),
            Self::On => Some(OpenSide::On),
        }
    }
}

/// The start point `start_x`/`start_y` (model mm) less `zero` (the work zero's X and Y, or 0 to
/// stay in model coordinates): both or neither.
pub(crate) fn start_point(x: Option<f64>, y: Option<f64>, zero: [f64; 2]) -> Result<Option<Vec2>, EntryError> {
    match (x, y) {
        (None, None) => Ok(None),
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Ok(Some(Vec2 { x: x - zero[0], y: y - zero[1] })),
        _ => Err(refuse(START_AT, "der Startpunkt braucht X und Y als Zahlen")),
    }
}

fn dist(a: Vec2, b: Vec2) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// `path` turned, when needed, to start at its end nearest `at`; whether it was turned. A point
/// about as far from both ends is refused: it does not say where to begin.
pub(crate) fn orient(path: &mut OpenPath, at: Vec2) -> Result<bool, EntryError> {
    let (Some(first), Some(last)) = (path.segs.first(), path.segs.last()) else {
        return Err(refuse(START_AT, "die offene Kontur hat keine Kurven"));
    };
    let (start, end) = (ends(first).0, ends(last).1);
    let (to_start, to_end) = (dist(at, start), dist(at, end));
    if (to_start - to_end).abs() <= CLEARLY {
        return Err(refuse(
            START_AT,
            "der Startpunkt liegt gleich weit von beiden Enden der offenen Kontur; die Kante nahe dem Ende anklicken, an dem der Fräser beginnen soll",
        ));
    }
    if to_end < to_start {
        path.segs = path.segs.iter().rev().cloned().map(reversed).collect();
        return Ok(true);
    }
    Ok(false)
}

/// The sides each line of a chain shows: which of left and right (seen along the chain) the
/// vertical wall beside it faces. `wall` gives the wall's outward XY normal for a segment's index
/// in the chain, or `None` (an arc, or no planar vertical wall). Every wall must agree.
pub(crate) fn free_side(segs: &[solidcore_record::Seg2], mut wall: impl FnMut(usize) -> Option<[f64; 2]>) -> Result<OpenSide, EntryError> {
    let mut seen: Option<OpenSide> = None;
    for (i, seg) in segs.iter().enumerate() {
        let solidcore_record::Seg2::Line { a, b } = *seg else { continue };
        let len = dist(a, b);
        let Some(n) = wall(i) else { continue };
        if !(len > 1e-9) {
            continue;
        }
        // Left of the travel (b − a), turned a quarter counter-clockwise.
        let left = [-(b.y - a.y) / len, (b.x - a.x) / len];
        let along = n[0] * left[0] + n[1] * left[1];
        let side = if along > 0.9 {
            OpenSide::Left
        } else if along < -0.9 {
            OpenSide::Right
        } else {
            continue;
        };
        match seen {
            Some(s) if s != side => {
                return Err(refuse(
                    "open_side",
                    "die Seite ohne Material wechselt entlang der offenen Kontur; „links“ oder „rechts“ wählen oder sie als zwei Bearbeitungen anlegen",
                ));
            }
            _ => seen = Some(side),
        }
    }
    seen.ok_or_else(|| {
        refuse(
            "open_side",
            "an den gewählten Kanten steht keine senkrechte ebene Wand, an der FCam die Seite ohne Material erkennt; „links“ oder „rechts“ wählen",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::Seg2;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2 { x, y }
    }

    fn l_path() -> OpenPath {
        OpenPath { segs: vec![Seg2::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) }, Seg2::Line { a: v(10.0, 0.0), b: v(10.0, 5.0) }] }
    }

    #[test]
    fn a_start_point_turns_the_chain_to_begin_at_its_nearest_end() {
        let mut p = l_path();
        assert!(!orient(&mut p, v(-1.0, 0.5)).unwrap(), "already starts there");
        assert_eq!(p, l_path());
        assert!(orient(&mut p, v(10.2, 4.0)).unwrap());
        assert_eq!(p.segs, vec![Seg2::Line { a: v(10.0, 5.0), b: v(10.0, 0.0) }, Seg2::Line { a: v(10.0, 0.0), b: v(0.0, 0.0) }]);
        // Halfway between the ends says nothing.
        let mut sym = OpenPath { segs: vec![Seg2::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) }] };
        assert_eq!(orient(&mut sym, v(5.0, 3.0)).unwrap_err().field, START_AT);
        assert_eq!(start_point(Some(1.0), None, [0.0, 0.0]).unwrap_err().field, START_AT);
        assert_eq!(start_point(Some(12.0), Some(7.0), [2.0, 3.0]).unwrap(), Some(v(10.0, 4.0)));
        assert_eq!(start_point(None, None, [0.0, 0.0]).unwrap(), None);
    }

    #[test]
    fn the_free_side_is_where_the_walls_face_and_must_agree() {
        let p = l_path();
        // Walls facing −Y beside the first line and +X beside the second: right of the travel.
        let right = free_side(&p.segs, |i| Some(if i == 0 { [0.0, -1.0] } else { [1.0, 0.0] })).unwrap();
        assert_eq!(right, OpenSide::Right);
        assert_eq!(free_side(&p.segs, |i| (i == 0).then_some([0.0, 1.0])).unwrap(), OpenSide::Left);
        assert_eq!(free_side(&p.segs, |i| Some(if i == 0 { [0.0, 1.0] } else { [1.0, 0.0] })).unwrap_err().field, "open_side");
        assert_eq!(free_side(&p.segs, |_| None).unwrap_err().field, "open_side");
    }
}
