//! The stock (Rohteil) a setup cuts from: the material around the part, as an exact box or bar.
//!
//! A stock is one of a box around the model plus a margin, a fixed box, a round bar, a tube, the
//! box of a body of the design, or the stock of the preceding setup. [`resolve`] turns it into a
//! [`StockShape`] in model millimetres and refuses a stock that does not hold the whole part,
//! naming the axis (or the corner of a round stock) and the millimetres missing. The shape gives
//! the box for a preview, the work zero at the stock's box (`zero::ZeroMode::StockBox`), the
//! volume, and the height field a simulation starts from ([`StockShape::stock_map`]).
//!
//! The numbers are in model coordinates; a setup that turns the part moves its stock with it.
//! The stock of the preceding setup is resolved by its owner and passed in ([`resolve`]'s
//! `previous`), because only the job knows the order of its setups.

use std::f64::consts::PI;

use fcam_core::{StockMap, valid_material};
use serde::{Deserialize, Serialize};
use serde_json::json;
use solidcore_record::{Vec2, Vec3};

use super::{EntryError, Host, refuse};
use crate::zero;

/// The largest coordinate a stock may reach (mm).
pub(crate) const MAX_COORD: f64 = 1.0e6;
/// The largest margin a box around the model may add on every side (mm).
pub(crate) const MAX_MARGIN: f64 = 1.0e4;
/// Longest name of the body a stock is taken from.
pub(crate) const MAX_BODY: usize = 64;
/// Longest material group name (`fcam_core::cutting`'s limit).
const MAX_MATERIAL: usize = 64;

/// Where a setup's stock comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StockKind {
    /// The box around every body of the model, grown by `margin` on every side.
    #[default]
    ModelBox,
    /// A fixed box: `min` and `max`.
    Box,
    /// A round bar: `center`, `diameter`, `base` and `height`.
    Round,
    /// A tube: like a round bar, with `inner_diameter` as its bore.
    Tube,
    /// The box of the body named `body`.
    Solid,
    /// What the preceding setup cut from, unchanged.
    FromPreceding,
}

/// A setup's stock as the job keeps it: which kind, and the numbers that kind uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct StockSetup {
    pub(crate) kind: StockKind,
    /// How much the box around the model grows on every side (mm); `model_box` only.
    pub(crate) margin: f64,
    /// A margin per side instead (FCam 0.49.7), in model axes: X−, X+, Y−, Y+, Z−, Z+ (mm);
    /// none: `margin` on every side.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sides: Option<[f64; 6]>,
    /// The lowest corner of a fixed box (model mm).
    pub(crate) min: [f64; 3],
    /// The highest corner of a fixed box (model mm).
    pub(crate) max: [f64; 3],
    /// The axis of a round bar or tube in XY (model mm).
    pub(crate) center: [f64; 2],
    /// The outer diameter of a round bar or tube (mm).
    pub(crate) diameter: f64,
    /// The bore of a tube (mm); 0 for a round bar.
    pub(crate) inner_diameter: f64,
    /// The bottom of a round bar or tube (model Z, mm).
    pub(crate) base: f64,
    /// How high a round bar or tube stands (mm).
    pub(crate) height: f64,
    /// The body a stock is taken from; `solid` only.
    pub(crate) body: String,
    /// The material group (`fcam_core::MATERIALS` or a library's own); empty: unknown.
    pub(crate) material: String,
}

impl Default for StockSetup {
    fn default() -> StockSetup {
        StockSetup {
            kind: StockKind::ModelBox,
            margin: 0.0,
            sides: None,
            min: [0.0; 3],
            max: [100.0, 100.0, 50.0],
            center: [50.0, 50.0],
            diameter: 100.0,
            inner_diameter: 40.0,
            base: 0.0,
            height: 50.0,
            body: String::new(),
            material: String::new(),
        }
    }
}

/// The stock as exact geometry in model millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum StockShape {
    /// A box, its lowest and highest corner.
    Box { min: [f64; 3], max: [f64; 3] },
    /// A round bar along Z.
    Round { center: [f64; 2], radius: f64, z0: f64, z1: f64 },
    /// A tube along Z, `outer` and its bore `inner`.
    Tube { center: [f64; 2], outer: f64, inner: f64, z0: f64, z1: f64 },
}

impl StockSetup {
    /// Checks the numbers of this kind alone, without reading the model: the setup entry refuses
    /// a stock as soon as it is written.
    pub(crate) fn check(&self) -> Result<(), EntryError> {
        if !self.material.is_empty() && !valid_material(&self.material) {
            return Err(refuse(
                "material",
                format!("`{}` ist keine Werkstoffgruppe: leer lassen oder bis {MAX_MATERIAL} Zeichen ohne Leerzeichen am Rand", self.material),
            ));
        }
        match self.kind {
            StockKind::ModelBox => {
                finite(self.margin, "margin")?;
                if !(0.0..=MAX_MARGIN).contains(&self.margin) {
                    return Err(refuse("margin", format!("die Zugabe muss zwischen 0 und {} mm liegen", mm(MAX_MARGIN))));
                }
                for (i, side) in self.sides.iter().flatten().enumerate() {
                    finite(*side, SIDE_FIELDS[i])?;
                    if !(0.0..=MAX_MARGIN).contains(side) {
                        return Err(refuse(
                            SIDE_FIELDS[i],
                            format!("die Zugabe {} muss zwischen 0 und {} mm liegen", SIDE_LABELS[i], mm(MAX_MARGIN)),
                        ));
                    }
                }
            }
            StockKind::Box => {
                finite_xyz(self.min, "min")?;
                finite_xyz(self.max, "max")?;
                for (i, axis) in AXES.iter().enumerate() {
                    if self.max[i] <= self.min[i] {
                        return Err(refuse(
                            "max",
                            format!(
                                "der Kasten braucht in {axis} eine Ausdehnung: min {} und max {} sind gleich oder verkehrt",
                                mm(self.min[i]),
                                mm(self.max[i])
                            ),
                        ));
                    }
                }
            }
            StockKind::Round | StockKind::Tube => {
                finite(self.center[0], "center")?;
                finite(self.center[1], "center")?;
                finite(self.diameter, "diameter")?;
                if self.diameter <= 0.0 || self.diameter > 2.0 * MAX_COORD {
                    return Err(refuse("diameter", format!("der Durchmesser muss über 0 und höchstens {} mm sein", mm(2.0 * MAX_COORD))));
                }
                finite(self.base, "base")?;
                finite(self.height, "height")?;
                if self.height <= 0.0 {
                    return Err(refuse("height", "die Höhe muss über 0 liegen"));
                }
                if self.base.abs() > MAX_COORD || (self.base + self.height).abs() > MAX_COORD {
                    return Err(refuse("height", format!("der Stab reicht über ±{} mm hinaus", mm(MAX_COORD))));
                }
                if self.kind == StockKind::Tube {
                    finite(self.inner_diameter, "inner_diameter")?;
                    if self.inner_diameter <= 0.0 || self.inner_diameter >= self.diameter {
                        return Err(refuse("inner_diameter", "die Bohrung muss über 0 und kleiner als der Durchmesser sein"));
                    }
                }
            }
            StockKind::Solid => {
                if !plain_name(&self.body) {
                    return Err(refuse("body", format!("der Körper für den Rohteil braucht einen Namen von 1 bis {MAX_BODY} Zeichen")));
                }
            }
            StockKind::FromPreceding => {}
        }
        Ok(())
    }
}

/// The per-side margins' error fields, in the order of [`StockSetup::sides`].
pub(crate) const SIDE_FIELDS: [&str; 6] = ["margin_x_min", "margin_x_max", "margin_y_min", "margin_y_max", "margin_z_min", "margin_z_max"];
/// The sides as the dialog and the setup sheet name them.
pub(crate) const SIDE_LABELS: [&str; 6] = ["X−", "X+", "Y−", "Y+", "Z− (unten)", "Z+ (oben)"];

impl StockSetup {
    /// The margin on each side, X−, X+, Y−, Y+, Z−, Z+: the per-side ones, else `margin` everywhere.
    pub(crate) fn margins(&self) -> [f64; 6] {
        self.sides.unwrap_or([self.margin; 6])
    }
}

/// The shape a stock of its own sizes (box, round bar, tube) has, without the model and without
/// the check that it holds the model; none for the kinds the model gives. The dialog hook's
/// "Start … → Ende …" line (FCam 0.54) uses it, as the hook never reads the model.
pub(crate) fn own_shape(stock: &StockSetup) -> Option<StockShape> {
    stock.check().ok()?;
    Some(match stock.kind {
        StockKind::Box => StockShape::Box { min: stock.min, max: stock.max },
        StockKind::Round => StockShape::Round { center: stock.center, radius: stock.diameter / 2.0, z0: stock.base, z1: stock.base + stock.height },
        StockKind::Tube => StockShape::Tube {
            center: stock.center,
            outer: stock.diameter / 2.0,
            inner: stock.inner_diameter / 2.0,
            z0: stock.base,
            z1: stock.base + stock.height,
        },
        StockKind::ModelBox | StockKind::Solid | StockKind::FromPreceding => return None,
    })
}

/// The stock a setup cuts from now: the numbers of [`StockSetup`] resolved against the model, or
/// the preceding setup's shape for `from_preceding`. Every kind is checked to hold the whole
/// model, refused with the axis (or round corner) and the millimetres missing.
pub(crate) fn resolve(host: &mut dyn Host, stock: &StockSetup, previous: Option<&StockShape>) -> Result<StockShape, EntryError> {
    stock.check()?;
    let shape = match stock.kind {
        StockKind::ModelBox => {
            let (min, max) = zero::model_box(host)?;
            let m = stock.margins();
            return Ok(StockShape::Box { min: [min[0] - m[0], min[1] - m[2], min[2] - m[4]], max: [max[0] + m[1], max[1] + m[3], max[2] + m[5]] });
        }
        StockKind::Box | StockKind::Round | StockKind::Tube => own_shape(stock).ok_or_else(|| refuse("kind", "kein Rohteil mit eigenen Maßen"))?,
        StockKind::Solid => {
            let (min, max) = body_box(host, &stock.body)?;
            StockShape::Box { min, max }
        }
        StockKind::FromPreceding => {
            let shape = previous.copied().ok_or_else(|| {
                refuse("kind", "der Rohteil aus der Aufspannung davor fehlt; nimm einen Kasten, Rundstab, ein Rohr oder einen Körper")
            })?;
            let (min, max) = zero::model_box(host)?;
            shape.holds(min, max).map_err(|why| refuse("stock", why))?;
            return Ok(shape);
        }
    };
    let (min, max) = zero::model_box(host)?;
    shape.holds(min, max).map_err(|why| refuse("stock", why))?;
    Ok(shape)
}

impl StockShape {
    /// Whether this stock holds the box `min`..`max`, and why not.
    pub(crate) fn holds(&self, min: [f64; 3], max: [f64; 3]) -> Result<(), String> {
        match *self {
            StockShape::Box { min: lo, max: hi } => {
                for (i, axis) in AXES.iter().enumerate() {
                    if min[i] < lo[i] {
                        return Err(format!(
                            "{} reicht in {axis} nur bis {}, der Körper bis {} ({} mm fehlen)",
                            self.name(),
                            mm(lo[i]),
                            mm(min[i]),
                            mm(lo[i] - min[i])
                        ));
                    }
                    if max[i] > hi[i] {
                        return Err(format!(
                            "{} reicht in {axis} nur bis {}, der Körper bis {} ({} mm fehlen)",
                            self.name(),
                            mm(hi[i]),
                            mm(max[i]),
                            mm(max[i] - hi[i])
                        ));
                    }
                }
                Ok(())
            }
            StockShape::Round { center, radius, z0, z1 } => {
                self.holds_height(z0, z1, min, max)?;
                let (corner, distance) = farthest_corner(center, min, max);
                if distance > radius {
                    return Err(format!(
                        "{} (r {}) hält die Ecke ({}, {}) nicht: {} mm fehlen",
                        self.name(),
                        mm(radius),
                        mm(corner[0]),
                        mm(corner[1]),
                        mm(distance - radius)
                    ));
                }
                Ok(())
            }
            StockShape::Tube { center, outer, inner, z0, z1 } => {
                self.holds_height(z0, z1, min, max)?;
                let (corner, distance) = farthest_corner(center, min, max);
                if distance > outer {
                    return Err(format!(
                        "{} (r {}) hält die Ecke ({}, {}) nicht: {} mm fehlen",
                        self.name(),
                        mm(outer),
                        mm(corner[0]),
                        mm(corner[1]),
                        mm(distance - outer)
                    ));
                }
                let near = [center[0].clamp(min[0], max[0]), center[1].clamp(min[1], max[1])];
                let distance = ((near[0] - center[0]).powi(2) + (near[1] - center[1]).powi(2)).sqrt();
                if distance < inner {
                    return Err(format!(
                        "die Bohrung des Rohrs (r {}) schneidet den Körper: sein nächster Punkt liegt {} mm von der Mitte",
                        mm(inner),
                        mm(distance)
                    ));
                }
                Ok(())
            }
        }
    }

    /// The bottom and top of the stock's Z range against the model's.
    fn holds_height(&self, z0: f64, z1: f64, min: [f64; 3], max: [f64; 3]) -> Result<(), String> {
        if min[2] < z0 {
            return Err(format!("{} beginnt bei Z {}, der Körper bei {} ({} mm fehlen)", self.name(), mm(z0), mm(min[2]), mm(z0 - min[2])));
        }
        if max[2] > z1 {
            return Err(format!("{} endet bei Z {}, der Körper bei {} ({} mm fehlen)", self.name(), mm(z1), mm(max[2]), mm(max[2] - z1)));
        }
        Ok(())
    }

    /// What a refusal calls this shape.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            StockShape::Box { .. } => "der Rohteil-Kasten",
            StockShape::Round { .. } => "der Rundstab",
            StockShape::Tube { .. } => "das Rohr",
        }
    }

    /// The lowest and highest corner of the stock's box, in model millimetres: for a preview, the
    /// zero at the stock's box, and a height field.
    pub(crate) fn min_max(&self) -> ([f64; 3], [f64; 3]) {
        match *self {
            StockShape::Box { min, max } => (min, max),
            StockShape::Round { center, radius, z0, z1 } | StockShape::Tube { center, outer: radius, z0, z1, .. } => {
                ([center[0] - radius, center[1] - radius, z0], [center[0] + radius, center[1] + radius, z1])
            }
        }
    }

    /// The volume of the material (mm³).
    // For the overview and the simulation, which are not wired yet.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn volume(&self) -> f64 {
        match *self {
            StockShape::Box { min, max } => (max[0] - min[0]) * (max[1] - min[1]) * (max[2] - min[2]),
            StockShape::Round { radius, z0, z1, .. } => PI * radius * radius * (z1 - z0),
            StockShape::Tube { outer, inner, z0, z1, .. } => PI * (outer * outer - inner * inner) * (z1 - z0),
        }
    }

    /// The height field a simulation starts from, with `cell` millimetres per cell. A tube has no
    /// height field yet and is refused rather than simulated as a solid bar.
    // For the overview and the simulation, which are not wired yet.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn stock_map(&self, cell: f64) -> Result<StockMap, EntryError> {
        let map = match *self {
            StockShape::Box { min, max } => StockMap::new_box(Vec3::new(min[0], min[1], min[2]), Vec3::new(max[0], max[1], max[2]), cell),
            StockShape::Round { center, radius, z0, z1 } => StockMap::new_round(Vec2::new(center[0], center[1]), radius, z0, z1, cell),
            StockShape::Tube { .. } => {
                return Err(refuse("stock", "ein Rohr lässt sich noch nicht als Höhenfeld darstellen; nimm einen Rundstab oder einen Kasten"));
            }
        };
        map.map_err(|e| refuse("stock", format!("der Rohteil lässt sich mit {cell} mm Zellen nicht rastern: {e}")))
    }
}

/// The body `name`'s exact box, from `document.inspect`.
fn body_box(host: &mut dyn Host, name: &str) -> Result<([f64; 3], [f64; 3]), EntryError> {
    let reply = host.run("document.inspect", json!({"bodies": true, "measure": true, "timeline": false}))?;
    let inspected: Inspected =
        serde_json::from_value(reply).map_err(|e| EntryError::host("document.inspect", format!("its reply was not what FCam reads: {e}")))?;
    for body in &inspected.bodies {
        if body.name != name {
            continue;
        }
        let Some(bbox) = &body.bbox else {
            return Err(refuse("body", format!("es gab keinen Kasten für `{name}`, also lässt sich daraus kein Rohteil nehmen")));
        };
        if bbox.min.iter().chain(&bbox.max).any(|v| !v.is_finite()) || !(0..3).all(|i| bbox.max[i] > bbox.min[i]) {
            return Err(refuse("body", format!("der Kasten von `{name}` ist keine gültige Ausdehnung")));
        }
        return Ok((bbox.min, bbox.max));
    }
    Err(refuse("body", format!("die Konstruktion hat keinen Körper `{name}`")))
}

/// The corner of the box `min`..`max` farthest from `center`, with its distance.
fn farthest_corner(center: [f64; 2], min: [f64; 3], max: [f64; 3]) -> ([f64; 2], f64) {
    let mut best = ([min[0], min[1]], 0.0);
    for x in [min[0], max[0]] {
        for y in [min[1], max[1]] {
            let d = ((x - center[0]).powi(2) + (y - center[1]).powi(2)).sqrt();
            if d > best.1 {
                best = ([x, y], d);
            }
        }
    }
    best
}

/// A body name as FCam writes it: 1 to [`MAX_BODY`] characters, no outer spaces, no control.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_BODY && name.trim() == name && !name.chars().any(char::is_control)
}

/// One finite number within [`MAX_COORD`].
fn finite(v: f64, field: &str) -> Result<(), EntryError> {
    if !v.is_finite() {
        return Err(refuse(field, "muss eine endliche Zahl sein"));
    }
    if v.abs() > MAX_COORD {
        return Err(refuse(field, format!("{} liegt außerhalb von ±{} mm", mm(v), mm(MAX_COORD))));
    }
    Ok(())
}

/// Three finite numbers within [`MAX_COORD`].
fn finite_xyz(v: [f64; 3], field: &str) -> Result<(), EntryError> {
    v.iter().try_for_each(|value| finite(*value, field))
}

/// A number as a German reader writes it: up to three decimals, no trailing zeros, a comma.
fn mm(v: f64) -> String {
    let mut text = format!("{v:.3}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        text = "0".into();
    }
    text.replace('.', ",")
}

/// The axis names refusals use.
const AXES: [&str; 3] = ["X", "Y", "Z"];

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
