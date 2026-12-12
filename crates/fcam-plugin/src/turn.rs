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
//!
//! A setup can also say which model direction its X runs along ([`Frame::x`], FCam 0.53): the part
//! turned on the table by a quarter turn or more. Setup Y is then Z × X, so the frame stays a
//! right-handed signed permutation; with the six tool directions that gives all 24 such frames.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{EntryError, Host, refuse};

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

    /// This direction as a model axis (0 X, 1 Y, 2 Z) and its sign.
    pub(crate) fn signed_axis(self) -> (usize, f64) {
        match self {
            Orientation::PlusX => (0, 1.0),
            Orientation::MinusX => (0, -1.0),
            Orientation::PlusY => (1, 1.0),
            Orientation::MinusY => (1, -1.0),
            Orientation::PlusZ => (2, 1.0),
            Orientation::MinusZ => (2, -1.0),
        }
    }

    /// The direction along model axis `axis` (0 X, 1 Y, 2 Z) with the sign of `sign`.
    pub(crate) fn along(axis: usize, sign: f64) -> Orientation {
        match (axis, sign >= 0.0) {
            (0, true) => Orientation::PlusX,
            (0, false) => Orientation::MinusX,
            (1, true) => Orientation::PlusY,
            (1, false) => Orientation::MinusY,
            (_, true) => Orientation::PlusZ,
            (_, false) => Orientation::MinusZ,
        }
    }

    /// The direction as the tree says it: `+X`, `−Y`, ...
    pub(crate) fn axis_name(self) -> &'static str {
        match self {
            Orientation::PlusX => "+X",
            Orientation::MinusX => "−X",
            Orientation::PlusY => "+Y",
            Orientation::MinusY => "−Y",
            Orientation::PlusZ => "+Z",
            Orientation::MinusZ => "−Z",
        }
    }

    /// The orientation whose tool comes from `normal` (a model direction along an axis): the
    /// outward normal of the face the tool machines. None for a slanted direction.
    pub(crate) fn from_normal(normal: [f64; 3]) -> Option<Orientation> {
        let len = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        if !(len > 0.0 && len.is_finite()) {
            return None;
        }
        let axis = normal.iter().position(|c| (c / len).abs() > 0.999_999)?;
        Some(Orientation::along(axis, normal[axis]))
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
}

/// How a setup's axes lie in the model: the direction the tool comes from and, for a part turned
/// on the table, the model direction setup +X runs along. Setup Y is Z × X.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Frame {
    pub(crate) tool: Orientation,
    /// The model direction of setup +X; none: the one the table above gives the tool direction.
    pub(crate) x: Option<Orientation>,
}

impl From<Orientation> for Frame {
    fn from(tool: Orientation) -> Frame {
        Frame { tool, x: None }
    }
}

impl Frame {
    /// The frame whose tool comes from `tool` and whose X runs along `x`. An `x` that is the tool
    /// direction's own X is kept as none, so one frame has one value; an `x` along the tool's
    /// axis is refused on `x_axis`.
    pub(crate) fn new(tool: Orientation, x: Option<Orientation>) -> Result<Frame, EntryError> {
        let Some(x) = x else { return Ok(Frame { tool, x: None }) };
        let (axis, sign) = x.signed_axis();
        if axis == tool.signed_axis().0 {
            return Err(refuse(
                "x_axis",
                format!("X kann nicht entlang der Werkzeugachse liegen ({}); eine Richtung quer dazu wählen", tool.label()),
            ));
        }
        Ok(Frame { tool, x: (tool.axes()[0] != (axis, sign)).then_some(x) })
    }

    pub(crate) fn is_default(&self) -> bool {
        self.tool.is_default() && self.x.is_none()
    }

    /// For each setup axis: the model axis it is (0 X, 1 Y, 2 Z) and its sign.
    fn axes(self) -> [(usize, f64); 3] {
        let base = self.tool.axes();
        let Some(x) = self.x else { return base };
        let (xa, xs) = x.signed_axis();
        let (za, zs) = base[2];
        // Y = Z × X; for unit axes e_a × e_b = +e_c when (a, b, c) is in cyclic order.
        let ya = 3 - xa - za;
        let cyclic = if (za + 1) % 3 == xa { 1.0 } else { -1.0 };
        [(xa, xs), (ya, zs * xs * cyclic), (za, zs)]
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

    /// Whether the tool's axis is the model's Z, so a bar standing on the table stays round.
    pub(crate) fn tool_along_z(self) -> bool {
        matches!(self.tool, Orientation::PlusZ | Orientation::MinusZ)
    }

    /// How the tree says it: the tool direction, and where X runs when that is not its own.
    pub(crate) fn label(self) -> String {
        match self.x {
            None => self.tool.label().to_owned(),
            Some(x) => format!("{}, X entlang {} des Modells", self.tool.label(), x.axis_name()),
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
    pub(crate) turn: Frame,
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
