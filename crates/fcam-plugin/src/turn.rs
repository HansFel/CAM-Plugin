//! A setup with the part turned: the model direction the tool comes from (`orientation`), so a
//! 3-axis machine reaches holes and faces that do not face model +Z.
//!
//! FCam always cuts along the setup's Z. A turned setup is a fixed rotation from model to setup
//! coordinates, one of six that each turn an axis of the model onto setup +Z. Each is a signed
//! permutation of the axes, so it is exact: no coordinate gains a rounding error. [`Turned`] wraps
//! the host and turns every coordinate in the replies of the commands that read the model, so the
//! entries plan in setup coordinates without knowing about it. The work zero is a model point; the
//! job turns it the same way ([`Orientation::to_setup`]).
//!
//! The six setup frames (setup axis = model axis), each right-handed:
//!
//! | `orientation` | setup X | setup Y | setup Z (tool comes from) |
//! |---|---|---|---|
//! | `+z` | +X | +Y | +Z (from above, the default) |
//! | `-z` | +X | −Y | −Z (from below: part turned over about X) |
//! | `+x` | +Y | +Z | +X |
//! | `-x` | −Y | +Z | −X |
//! | `+y` | −X | +Z | +Y |
//! | `-y` | +X | +Z | −Y |
//!
//! In the four side frames the model's top (+Z) points along setup +Y.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{EntryError, Host};

/// The model direction the tool comes from in a setup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Orientation {
    #[default]
    #[serde(rename = "+z")]
    PlusZ,
    #[serde(rename = "-z")]
    MinusZ,
    #[serde(rename = "+x")]
    PlusX,
    #[serde(rename = "-x")]
    MinusX,
    #[serde(rename = "+y")]
    PlusY,
    #[serde(rename = "-y")]
    MinusY,
}

impl Orientation {
    pub(crate) fn is_default(&self) -> bool {
        *self == Orientation::PlusZ
    }

    /// For each setup axis: the model axis it is (0 X, 1 Y, 2 Z) and its sign.
    fn axes(self) -> [(usize, f64); 3] {
        match self {
            Orientation::PlusZ => [(0, 1.0), (1, 1.0), (2, 1.0)],
            Orientation::MinusZ => [(0, 1.0), (1, -1.0), (2, -1.0)],
            Orientation::PlusX => [(1, 1.0), (2, 1.0), (0, 1.0)],
            Orientation::MinusX => [(1, -1.0), (2, 1.0), (0, -1.0)],
            Orientation::PlusY => [(0, -1.0), (2, 1.0), (1, 1.0)],
            Orientation::MinusY => [(0, 1.0), (2, 1.0), (1, -1.0)],
        }
    }

    /// The box corner in model axes that is `sides` (X, Y, Z) in this setup's frame: a setup axis
    /// that runs against its model axis takes the other side.
    pub(crate) fn model_corner(self, sides: [crate::zero::BoxSide; 3]) -> crate::zero::BoxCorner {
        use crate::zero::BoxSide;
        let mut model = [BoxSide::Min; 3];
        for ((axis, sign), side) in self.axes().into_iter().zip(sides) {
            model[axis] = match (sign < 0.0, side) {
                (true, BoxSide::Min) => BoxSide::Max,
                (true, BoxSide::Max) => BoxSide::Min,
                (_, side) => side,
            };
        }
        crate::zero::BoxCorner { x: model[0], y: model[1], z: model[2] }
    }

    /// The orientation whose tool comes from `normal` (a model direction along an axis): the
    /// outward normal of the face the tool machines. None for a slanted direction.
    pub(crate) fn from_normal(normal: [f64; 3]) -> Option<Orientation> {
        let len = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        if !(len > 0.0 && len.is_finite()) {
            return None;
        }
        let axis = normal.iter().position(|c| (c / len).abs() > 0.999_999)?;
        let plus = normal[axis] > 0.0;
        Some(match (axis, plus) {
            (0, true) => Orientation::PlusX,
            (0, false) => Orientation::MinusX,
            (1, true) => Orientation::PlusY,
            (1, false) => Orientation::MinusY,
            (_, true) => Orientation::PlusZ,
            (_, false) => Orientation::MinusZ,
        })
    }

    /// The exact signed row-major matrix of `to_setup`, for a display mesh to use the same frame.
    pub(crate) fn matrix(self) -> [[f64; 3]; 3] {
        self.axes().map(|(axis, sign)| std::array::from_fn(|column| if column == axis { sign } else { 0.0 }))
    }

    /// A model point or direction in setup coordinates.
    pub(crate) fn to_setup(self, p: [f64; 3]) -> [f64; 3] {
        self.axes().map(|(axis, sign)| sign * p[axis])
    }

    /// A setup point or direction in model coordinates.
    pub(crate) fn to_model(self, p: [f64; 3]) -> [f64; 3] {
        let mut out = [0.0; 3];
        for (i, (axis, sign)) in self.axes().into_iter().enumerate() {
            out[axis] = sign * p[i];
        }
        out
    }

    /// The direction the tool comes from, as the program name says it; none for `+z`.
    pub(crate) fn short(self) -> Option<&'static str> {
        match self {
            Orientation::PlusZ => None,
            Orientation::MinusZ => Some("-Z"),
            Orientation::PlusX => Some("+X"),
            Orientation::MinusX => Some("-X"),
            Orientation::PlusY => Some("+Y"),
            Orientation::MinusY => Some("-Y"),
        }
    }

    /// How the tree says it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Orientation::PlusZ => "Werkzeug von +Z (oben)",
            Orientation::MinusZ => "Werkzeug von −Z (Teil gewendet)",
            Orientation::PlusX => "Werkzeug von +X (Teil auf der Seite)",
            Orientation::MinusX => "Werkzeug von −X (Teil auf der Seite)",
            Orientation::PlusY => "Werkzeug von +Y (Teil auf der Seite)",
            Orientation::MinusY => "Werkzeug von −Y (Teil auf der Seite)",
        }
    }

    /// Turns every coordinate triple of a host reply (or of picked geometry) into setup
    /// coordinates, in place. Only the keys that hold model points or directions are turned; a
    /// bounding box (`min` and `max` in one object) is sorted again per axis afterwards.
    pub(crate) fn turn_value(self, value: &mut Value) {
        if self.is_default() {
            return;
        }
        match value {
            Value::Array(items) => items.iter_mut().for_each(|v| self.turn_value(v)),
            Value::Object(map) => {
                for (key, v) in map.iter_mut() {
                    if COORDINATE_KEYS.contains(&key.as_str())
                        && let Some(p) = triple(v)
                    {
                        *v = Value::from(self.to_setup(p).to_vec());
                    } else {
                        self.turn_value(v);
                    }
                }
                if let (Some(lo), Some(hi)) = (map.get("min").and_then(triple), map.get("max").and_then(triple)) {
                    let (lo, hi): (Vec<f64>, Vec<f64>) = (0..3).map(|i| (lo[i].min(hi[i]), lo[i].max(hi[i]))).unzip();
                    map.insert("min".into(), Value::from(lo));
                    map.insert("max".into(), Value::from(hi));
                }
            }
            _ => {}
        }
    }
}

/// The reply keys that hold a model point or direction as `[x, y, z]`. A rotation turns points
/// and directions alike; the work zero, the only shift, is applied by the entries.
const COORDINATE_KEYS: &[&str] =
    &["axis", "center", "centroid", "end", "max", "mid", "min", "normal", "origin", "plane_normal", "point", "start", "world", "x_dir", "y_dir"];

/// The host commands whose replies hold model coordinates. Every other reply passes untouched
/// (FCam's own stored data among them).
const MODEL_COMMANDS: &[&str] = &["document.inspect", "model.edges", "model.faces", "selection.get", "sketch.inspect"];

fn triple(v: &Value) -> Option<[f64; 3]> {
    match v.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

/// The host as a turned setup sees it.
pub(crate) struct Turned<'a> {
    pub(crate) host: &'a mut dyn Host,
    pub(crate) turn: Orientation,
}

impl Host for Turned<'_> {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        let mut reply = self.host.run(command, args)?;
        if MODEL_COMMANDS.contains(&command) {
            self.turn.turn_value(&mut reply);
        }
        Ok(reply)
    }

    fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
        self.host.write_file(grant, path, data)
    }

    fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        self.host.read_file(grant, path)
    }

    fn document_part(&mut self, offset: u64, len: u32) -> Result<Option<Vec<u8>>, EntryError> {
        self.host.document_part(offset, len)
    }

    fn open_form(&mut self, entry: &str, params: Value) -> Result<(), EntryError> {
        self.host.open_form(entry, params)
    }

    fn design_token(&mut self) -> Option<Value> {
        self.host.design_token()
    }
}

#[cfg(test)]
mod tests;
