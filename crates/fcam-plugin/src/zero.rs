//! Where a setup's work zero sits: the model origin, a point or the axes the user picked, or a
//! point of the model's (later: the stock's) bounding box, optionally following later model edits.
//!
//! The picked geometries (`point`, `axes`) are resolved to numbers by `selection::zero_pick` when
//! the setup is written; this module keeps that point in [`ZeroSetup::at`]. The box modes are
//! resolved here from `document.inspect`, so a setup whose zero follows the model is recomputed
//! before its program is written ([`current_with`]). `stock_box` takes the setup's resolved stock
//! ([`crate::stock::StockShape`]), which only the job can give.
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{EntryError, Host, refuse};
use crate::stock::StockShape;

/// Which point of the bounding box one axis of the zero takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BoxSide {
    /// The lowest coordinate (X−, Y−, Z−).
    #[default]
    Min,
    /// The middle of the travel.
    Center,
    /// The highest coordinate (X+, Y+, Z+).
    Max,
}

/// A corner of a box: which side of it each axis of the zero takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct BoxCorner {
    pub(crate) x: BoxSide,
    pub(crate) y: BoxSide,
    pub(crate) z: BoxSide,
}

impl BoxCorner {
    /// The point of the box `min`..`max` this corner names.
    pub(crate) fn point(&self, min: [f64; 3], max: [f64; 3]) -> [f64; 3] {
        let pick = |lo: f64, hi: f64, side: BoxSide| match side {
            BoxSide::Min => lo,
            BoxSide::Center => (lo + hi) / 2.0,
            BoxSide::Max => hi,
        };
        [pick(min[0], max[0], self.x), pick(min[1], max[1], self.y), pick(min[2], max[2], self.z)]
    }
}

/// Where the work zero comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ZeroMode {
    /// The model's origin: (0, 0, 0).
    #[default]
    ModelOrigin,
    /// One picked point, face, edge or circle centre (`at`).
    Point,
    /// One pick per axis (`at`).
    Axes,
    /// A corner of the model's bounding box (`box`), optionally following model edits.
    ModelBox,
    /// A corner of the stock's box (`box`); needs the stock (FCAM-STOCK).
    StockBox,
    /// Each axis on its own (`from`): a side of the stock's or the model's box, or a picked or
    /// typed coordinate.
    PerAxis,
}

/// Where one axis of a [`ZeroMode::PerAxis`] zero comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AxisFrom {
    /// The side (`box`) of the setup's stock.
    #[default]
    Stock,
    /// The side (`box`) of the model's box.
    Model,
    /// The coordinate in `at`: picked or typed.
    Value,
}

fn all_stock(from: &[AxisFrom; 3]) -> bool {
    *from == [AxisFrom::Stock; 3]
}

/// A setup's work zero: the mode, the resolved point, the box corner and whether it follows.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ZeroSetup {
    pub(crate) mode: ZeroMode,
    /// The resolved zero in model coordinates (mm): what `point` and `axes` picked, and what the
    /// box modes last resolved to.
    pub(crate) at: [f64; 3],
    /// Which side of the box each axis takes (JSON `box`).
    #[serde(rename = "box")]
    pub(crate) corner: BoxCorner,
    /// Recompute a box mode from the model before each program; the stored `at` is then only for
    /// display.
    pub(crate) follows: bool,
    /// For [`ZeroMode::PerAxis`]: where each axis comes from.
    #[serde(skip_serializing_if = "all_stock")]
    pub(crate) from: [AxisFrom; 3],
}

impl Default for ZeroSetup {
    fn default() -> ZeroSetup {
        ZeroSetup { mode: ZeroMode::ModelOrigin, at: [0.0; 3], corner: BoxCorner::default(), follows: false, from: [AxisFrom::Stock; 3] }
    }
}

impl ZeroSetup {
    /// Whether the zero takes a box (the model's or the stock's) for at least one axis, so it can
    /// follow the model.
    pub(crate) fn uses_box(&self) -> bool {
        match self.mode {
            ZeroMode::ModelBox | ZeroMode::StockBox => true,
            ZeroMode::PerAxis => self.from.iter().any(|f| *f != AxisFrom::Value),
            ZeroMode::ModelOrigin | ZeroMode::Point | ZeroMode::Axes => false,
        }
    }

    /// Whether the zero sits on the stock for at least one axis, so the stock must be resolved.
    pub(crate) fn uses_stock(&self) -> bool {
        match self.mode {
            ZeroMode::StockBox => true,
            ZeroMode::PerAxis => self.from.contains(&AxisFrom::Stock),
            _ => false,
        }
    }
}

/// The zero a setup's program is written with, for a zero that is not at the stock: the stored
/// point, or the model's box recomputed when the zero follows the model. A following stock zero
/// needs the stock: [`current_with`] (the job gives it, `job::setup_zero`).
pub(crate) fn current(host: &mut dyn Host, zero: &ZeroSetup) -> Result<[f64; 3], EntryError> {
    current_with(host, zero, None)
}

/// [`current`] with the setup's resolved stock, for a zero at the stock's box.
pub(crate) fn current_with(host: &mut dyn Host, zero: &ZeroSetup, stock: Option<&StockShape>) -> Result<[f64; 3], EntryError> {
    match zero.mode {
        ZeroMode::ModelOrigin => Ok([0.0; 3]),
        ZeroMode::ModelBox | ZeroMode::StockBox | ZeroMode::PerAxis if zero.follows && zero.uses_box() => resolve(host, zero, stock),
        ZeroMode::Point | ZeroMode::Axes | ZeroMode::ModelBox | ZeroMode::StockBox | ZeroMode::PerAxis => finite_at(zero.at),
    }
}

/// The zero the setup's mode gives now: for a box mode, its corner from `document.inspect` or from
/// the setup's resolved stock.
pub(crate) fn resolve(host: &mut dyn Host, zero: &ZeroSetup, stock: Option<&StockShape>) -> Result<[f64; 3], EntryError> {
    match zero.mode {
        ZeroMode::ModelOrigin => Ok([0.0; 3]),
        ZeroMode::Point | ZeroMode::Axes => finite_at(zero.at),
        ZeroMode::ModelBox => {
            let (min, max) = model_box(host)?;
            Ok(zero.corner.point(min, max))
        }
        ZeroMode::StockBox => {
            let shape = stock.ok_or_else(|| refuse("zero", "der Nullpunkt am Rohteil-Kasten braucht den Rohteil der Aufspannung"))?;
            let (min, max) = shape.min_max();
            Ok(zero.corner.point(min, max))
        }
        ZeroMode::PerAxis => {
            let model = if zero.from.contains(&AxisFrom::Model) { Some(model_box(host)?) } else { None };
            let stock = match (zero.from.contains(&AxisFrom::Stock), stock) {
                (false, _) => None,
                (true, Some(shape)) => Some(shape.min_max()),
                (true, None) => return Err(refuse("zero", "der Nullpunkt am Rohteil braucht den Rohteil der Aufspannung")),
            };
            let model = model.map(|(min, max)| zero.corner.point(min, max));
            let stock = stock.map(|(min, max)| zero.corner.point(min, max));
            let mut at = [0.0; 3];
            for (i, slot) in at.iter_mut().enumerate() {
                *slot = match zero.from[i] {
                    AxisFrom::Value => zero.at[i],
                    AxisFrom::Model => model.map_or(f64::NAN, |p| p[i]),
                    AxisFrom::Stock => stock.map_or(f64::NAN, |p| p[i]),
                };
            }
            finite_at(at)
        }
    }
}

/// The lowest and highest corner of every body's exact box, in model millimetres.
pub(crate) fn model_box(host: &mut dyn Host) -> Result<([f64; 3], [f64; 3]), EntryError> {
    let reply = host.run("document.inspect", json!({"bodies": true, "measure": true, "timeline": false}))?;
    let inspected: Inspected =
        serde_json::from_value(reply).map_err(|e| EntryError::host("document.inspect", format!("its reply was not what FCam reads: {e}")))?;
    let mut out: Option<([f64; 3], [f64; 3])> = None;
    for body in &inspected.bodies {
        let Some(bbox) = &body.bbox else {
            return Err(EntryError::host(
                "document.inspect",
                format!("es gab keinen Kasten für `{}`, also lässt sich der Nullpunkt nicht aus dem Modell nehmen", body.name),
            ));
        };
        let (min, max) = (bbox.min, bbox.max);
        if min.iter().chain(&max).any(|v| !v.is_finite()) || !(0..3).all(|i| max[i] > min[i]) {
            return Err(refuse("zero", format!("der Kasten von `{}` ist keine gültige Ausdehnung", body.name)));
        }
        out = Some(match out {
            None => (min, max),
            Some((lo, hi)) => (std::array::from_fn(|i| lo[i].min(min[i])), std::array::from_fn(|i| hi[i].max(max[i]))),
        });
    }
    out.ok_or_else(|| refuse("zero", "die Konstruktion hat keinen Körper; für den Nullpunkt aus dem Modell braucht sie einen"))
}

/// Three finite numbers, so a corrupted setup is caught before a program is written.
fn finite_at(at: [f64; 3]) -> Result<[f64; 3], EntryError> {
    if at.iter().any(|v| !v.is_finite()) {
        return Err(refuse("zero", "der Nullpunkt muss aus drei endlichen Zahlen bestehen"));
    }
    Ok(at)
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
    bbox: Option<Box3>,
}

#[derive(Deserialize)]
struct Box3 {
    min: [f64; 3],
    max: [f64; 3],
}

#[cfg(test)]
mod tests;
