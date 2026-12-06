use super::{Frame, Orientation, Turned};
use crate::testhost::Storage;
use crate::{EntryError, Host};
use serde_json::{Value, json};

const TOOLS: [Orientation; 6] =
    [Orientation::PlusZ, Orientation::MinusZ, Orientation::PlusX, Orientation::MinusX, Orientation::PlusY, Orientation::MinusY];
const ALL: [Frame; 6] = [
    Frame { tool: Orientation::PlusZ, x: None },
    Frame { tool: Orientation::MinusZ, x: None },
    Frame { tool: Orientation::PlusX, x: None },
    Frame { tool: Orientation::MinusX, x: None },
    Frame { tool: Orientation::PlusY, x: None },
    Frame { tool: Orientation::MinusY, x: None },
];

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

#[test]
fn each_orientation_turns_its_tool_direction_onto_setup_z_and_keeps_the_frame_right_handed() {
    let tool_from = [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0]];
    for (turn, from) in ALL.into_iter().zip(tool_from) {
        assert_eq!(turn.to_setup(from), [0.0, 0.0, 1.0], "{turn:?}");
        let [x, y, z] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|a| turn.to_setup(a));
        assert_eq!(cross(x, y), z, "{turn:?} is not a rotation");
        let p = [1.25, -7.5, 40.0];
        assert_eq!(turn.to_model(turn.to_setup(p)), p, "{turn:?} round trip is exact");
    }
    // The side frames put the model's top along setup +Y.
    for turn in [Orientation::PlusX, Orientation::MinusX, Orientation::PlusY, Orientation::MinusY].map(Frame::from) {
        assert_eq!(turn.to_setup([0.0, 0.0, 1.0]), [0.0, 1.0, 0.0], "{turn:?}");
    }
}

#[test]
fn the_matrix_is_the_same_exact_frame_as_to_setup() {
    for turn in ALL {
        let matrix = turn.matrix();
        let point = [1.25, -7.5, 40.0];
        let expected = turn.to_setup(point);
        let actual: [f64; 3] = std::array::from_fn(|row| (0..3).map(|column| matrix[row][column] * point[column]).sum());
        assert_eq!(actual, expected, "{turn:?}");
    }
}

#[test]
fn a_cross_bore_along_x_stands_upright_in_a_setup_from_plus_x() {
    // A Ø19 bore on the axis Y0 Z20, opening into the face X50 (outward normal +X).
    let mut faces = json!({"body": "Saugbacke", "faces": [
        {"index": 4, "name": "F11:bore:side:0", "point": [43.0, 7.77, 25.47], "plane_normal": null,
         "cylinder": {"origin": [36.0, 0.0, 20.0], "axis": [1.0, 0.0, 0.0], "radius": 9.5}},
        {"index": 1, "name": "F1:+x", "point": [50.0, 30.0, 10.0], "plane_normal": [1.0, 0.0, 0.0], "area": 4000.0}]});
    Frame::from(Orientation::PlusX).turn_value(&mut faces);
    // Setup (x, y, z) = model (y, z, x).
    assert_eq!(faces["faces"][0]["cylinder"], json!({"origin": [0.0, 20.0, 36.0], "axis": [0.0, 0.0, 1.0], "radius": 9.5}));
    assert_eq!(faces["faces"][0]["point"], json!([7.77, 25.47, 43.0]));
    assert_eq!(faces["faces"][1]["plane_normal"], json!([0.0, 0.0, 1.0]), "the face it opens into faces the tool");
    assert_eq!(faces["faces"][1]["area"], json!(4000.0), "plain numbers stay");
    assert_eq!(faces["body"], "Saugbacke");
}

#[test]
fn a_bounding_box_stays_min_below_max() {
    let mut inspected = json!({"bodies": [{"name": "B", "bbox": {"min": [-50.0, -70.0, 0.0], "max": [50.0, 70.0, 40.0]}}]});
    Frame::from(Orientation::MinusX).turn_value(&mut inspected);
    // Setup (x, y, z) = model (−y, z, −x).
    assert_eq!(inspected["bodies"][0]["bbox"], json!({"min": [-70.0, 0.0, -50.0], "max": [70.0, 40.0, 50.0]}));
}

/// A host whose model replies carry one point, and FCam's stored data.
#[derive(Default)]
struct Model {
    storage: Storage,
}

impl Host for Model {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        if let Some(reply) = self.storage.handle(command, &args) {
            return reply;
        }
        match command {
            "selection.get" => Ok(json!({"count": 1, "items": [{"kind": "face", "point": [1.0, 2.0, 3.0]}]})),
            other => Err(EntryError::host(other, "not recorded")),
        }
    }
}

#[test]
fn the_turned_host_turns_model_replies_only() {
    let mut model = Model::default();
    model.storage.put_job("J", json!({"setups": [{"zero": [1.0, 2.0, 3.0], "point": [1.0, 2.0, 3.0]}]}));
    let mut turned = Turned { host: &mut model, turn: Orientation::PlusY.into() };
    let picked = turned.run("selection.get", json!({})).unwrap();
    assert_eq!(picked["items"][0]["point"], json!([-1.0, 3.0, 2.0]));
    let stored = turned.run("storage.get", json!({})).unwrap();
    assert_eq!(stored["document"]["jobs"]["J"]["setups"][0]["point"], json!([1.0, 2.0, 3.0]), "stored data is never turned");
    assert_eq!(turned.run("model.mesh", json!({})).unwrap_err().command.as_deref(), Some("model.mesh"));
}

#[test]
fn a_face_normal_gives_the_side_the_tool_comes_from_and_a_setup_corner_its_model_sides() {
    use crate::zero::{BoxCorner, BoxSide::*};
    assert_eq!(Orientation::from_normal([0.0, 0.0, 2.0]), Some(Orientation::PlusZ));
    assert_eq!(Orientation::from_normal([0.0, 0.0, -1.0]), Some(Orientation::MinusZ));
    assert_eq!(Orientation::from_normal([-1.0, 0.0, 0.0]), Some(Orientation::MinusX));
    assert_eq!(Orientation::from_normal([0.0, 1.0, 0.0]), Some(Orientation::PlusY));
    assert_eq!(Orientation::from_normal([0.6, 0.0, 0.8]), None);
    assert_eq!(Orientation::from_normal([0.0; 3]), None);
    // Machine X min, Y min, top in each frame, as model sides (see the table in turn.rs).
    let top = [Min, Min, Max];
    assert_eq!(Frame::from(Orientation::PlusZ).model_corner(top), BoxCorner { x: Min, y: Min, z: Max });
    assert_eq!(Frame::from(Orientation::MinusZ).model_corner(top), BoxCorner { x: Min, y: Max, z: Min });
    assert_eq!(Frame::from(Orientation::PlusX).model_corner(top), BoxCorner { x: Max, y: Min, z: Min });
    assert_eq!(Frame::from(Orientation::MinusX).model_corner(top), BoxCorner { x: Min, y: Max, z: Min });
    assert_eq!(Frame::from(Orientation::PlusY).model_corner(top), BoxCorner { x: Max, y: Max, z: Min });
    assert_eq!(Frame::from(Orientation::MinusY).model_corner(top), BoxCorner { x: Min, y: Min, z: Min });
    // Each corner is the turned point: the setup's lowest X and Y and its highest Z.
    for o in ALL {
        let (min, max) = ([-1.0, -2.0, -3.0], [1.0, 2.0, 3.0]);
        let s = o.to_setup(o.model_corner(top).point(min, max));
        let (lo, hi) = (o.to_setup(min), o.to_setup(max));
        assert_eq!(s, [lo[0].min(hi[0]), lo[1].min(hi[1]), lo[2].max(hi[2])], "{o:?}");
    }
}

/// FCam 0.53: setup X along any model direction across the tool's axis, Y = Z × X: the 24
/// right-handed signed permutations, each exact.
#[test]
fn every_x_direction_across_the_tool_gives_one_of_24_exact_right_handed_frames() {
    let mut seen = Vec::new();
    for tool in TOOLS {
        for x in TOOLS {
            let frame = match Frame::new(tool, Some(x)) {
                Ok(frame) => frame,
                Err(e) => {
                    assert_eq!(x.signed_axis().0, tool.signed_axis().0, "{tool:?} {x:?} refused: {e:?}");
                    assert_eq!(e.field, "x_axis");
                    continue;
                }
            };
            let (axis, sign) = x.signed_axis();
            let along: [f64; 3] = std::array::from_fn(|i| if i == axis { sign } else { 0.0 });
            assert_eq!(frame.to_setup(along), [1.0, 0.0, 0.0], "{tool:?} {x:?}: X runs along the asked direction");
            assert_eq!(frame.to_setup(Frame::from(tool).to_model([0.0, 0.0, 1.0])), [0.0, 0.0, 1.0], "{tool:?} {x:?}: the tool's axis stays");
            let [a, b, c] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|v| frame.to_setup(v));
            assert_eq!(cross(a, b), c, "{tool:?} {x:?} is not a rotation");
            let p = [1.25, -7.5, 40.0];
            assert_eq!(frame.to_model(frame.to_setup(p)), p);
            let matrix = frame.matrix();
            if !seen.contains(&matrix) {
                seen.push(matrix);
            }
        }
    }
    assert_eq!(seen.len(), 24);
}

#[test]
fn an_x_direction_that_is_the_tools_own_is_kept_as_none() {
    // From above, X along +X of the model is the default frame; along +Y it is a quarter turn.
    assert_eq!(Frame::new(Orientation::PlusZ, Some(Orientation::PlusX)).unwrap(), Frame::from(Orientation::PlusZ));
    assert_eq!(Frame::new(Orientation::PlusX, Some(Orientation::PlusY)).unwrap().x, None, "the table's X for a tool from +X");
    let turned = Frame::new(Orientation::PlusZ, Some(Orientation::PlusY)).unwrap();
    assert_eq!(turned.x, Some(Orientation::PlusY));
    // A quarter turn: model +Y is setup +X, model +X is setup −Y.
    assert_eq!(turned.to_setup([0.0, 1.0, 0.0]), [1.0, 0.0, 0.0]);
    assert_eq!(turned.to_setup([1.0, 0.0, 0.0]), [0.0, -1.0, 0.0]);
    assert_eq!(turned.label(), "Werkzeug von +Z (oben), X entlang +Y des Modells");
}
