use super::{
    Item, Surface, body, curves, cylinders, depth_pick, edge_indices, fill, fill_model_edges, picked, plane_faces, positions, profiles, sketch,
    start_pick,
};
use crate::testhost::Storage;
use crate::{EntryError, Host, execute_with};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// A host whose model has `selection` selected; it counts how often the selection was read and
/// keeps written files, so `setup` can be run against it.
#[derive(Default)]
struct Picks {
    selection: Vec<Value>,
    reads: usize,
    files: BTreeMap<String, Vec<u8>>,
    storage: Storage,
    /// The commands run besides `selection.get`, in order.
    calls: Vec<String>,
    /// The forms `forms.open` was asked to open: entry and fields.
    forms: Vec<(String, Value)>,
}

impl Host for Picks {
    fn run(&mut self, command: &str, params: Value) -> Result<Value, EntryError> {
        if let Some(reply) = self.storage.handle(command, &params) {
            return reply;
        }
        match command {
            "selection.get" => {
                self.reads += 1;
                Ok(json!({"count": self.selection.len(), "items": self.selection}))
            }
            // The block of `top_face` and `hole_wall` as `model.faces` lists it, and sketch 10.
            "model.faces" => {
                self.calls.push(command.into());
                Ok(json!({"body": params["body"], "faces": [
                    {"index": 0, "name": "Extrude1.end", "exact": true, "area": 1200, "centroid": [20, 15, 20],
                     "plane_normal": [0, 0, 1], "point": [10, 10, 20]},
                    {"index": 6, "name": "Hole1.wall", "exact": true, "area": 628.3, "centroid": [20, 15, 10], "plane_normal": null,
                     "point": [25, 15, 10], "cylinder": {"origin": [20, 15, 0], "axis": [0, 0, 1], "radius": 5}},
                    {"index": 1, "name": "Extrude1.side1", "exact": true, "plane_normal": [0, -1, 0], "point": [5, 0, 10]},
                    {"index": 2, "name": "Chamfer1.face", "exact": true, "plane_normal": [0.6, 0, 0.8], "point": [39, 5, 19]}]}))
            }
            // Edges of the block: 3 along Y at X0 Z20, 5 the Ø10 hole's rim, 7 slanted.
            "model.edges" => {
                self.calls.push(command.into());
                Ok(json!({"body": params["body"], "edges": [
                    {"index": 3, "name": "a|b", "mid": [0, 15, 20], "length": 30, "start": [0, 0, 20], "end": [0, 30, 20]},
                    {"index": 5, "name": "c|d", "mid": [15, 15, 20], "length": 31.365_175_761_189_764, "start": [25, 15, 20], "end": [25, 15, 20]},
                    {"index": 7, "name": "e|f", "mid": [5, 5, 0], "length": 14.1421, "start": [0, 0, 0], "end": [10, 10, 0]}]}))
            }
            // Sketch 10 on a plane at Z 20: point p1, and circle c2 around p2.
            "sketch.inspect" if params["sketch"] == 10 => {
                self.calls.push(command.into());
                Ok(json!({"id": 10, "name": "CAM_Absatz", "status": "solved",
                    "points": [{"id": "p1", "at": [5, 5], "world": [5, 5, 20]}, {"id": "p2", "at": [30, 10], "world": [30, 10, 20]}],
                    "curves": [{"id": "c2", "type": "circle", "center": "p2", "radius": 3}, {"id": "c4", "type": "line", "start": "p1", "end": "p2"}]}))
            }
            other => Err(EntryError::host(other, "no design in this test")),
        }
    }

    fn write_file(&mut self, _: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
        self.files.insert(path.into(), data.to_vec());
        Ok(())
    }

    fn open_form(&mut self, entry: &str, params: Value) -> Result<(), EntryError> {
        self.forms.push((entry.into(), params));
        Ok(())
    }
}

fn picks(selection: Value) -> Picks {
    Picks { selection: selection.as_array().cloned().unwrap_or_default(), ..Default::default() }
}

/// The top face of a 40 × 30 × 20 block, the wall of a Ø10 hole in it, and a body item, as
/// `selection.get` gives them.
fn top_face() -> Value {
    json!({"kind": "face", "type": "face", "body": "Body1", "index": 0, "point": [10, 10, 20], "name": "Extrude1.end",
           "surface": {"type": "plane", "point": [0, 0, 20], "normal": [0, 0, 1]}, "planar": true})
}
fn hole_wall() -> Value {
    json!({"kind": "face", "body": "Body1", "index": 6, "point": [25, 15, 10],
           "surface": {"type": "cylinder", "origin": [20, 15, 0], "axis": [0, 0, 1], "radius": 5}, "diameter": 10})
}

fn fields(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

#[test]
fn the_reply_is_read_into_faces_curves_points_and_bodies() {
    let mut host = picks(json!([
        top_face(),
        hole_wall(),
        {"kind": "edge", "body": "Body1", "index": 3, "name": "a|b", "curve": "line"},
        {"kind": "vertex", "body": "Body1", "index": 2, "point": [0, 0, 20]},
        {"kind": "sketch_curve", "id": "c4", "sketch": 10, "sketch_name": "CAM_Absatz", "entity": "line"},
        {"kind": "profile", "sketch": 10, "index": 1},
        {"kind": "plane", "name": "XY"}
    ]));
    let items = picked(&mut host).unwrap();
    assert_eq!(
        items[0],
        Item::Face {
            body: "Body1".into(),
            name: Some("Extrude1.end".into()),
            surface: Surface::Plane { point: [0.0, 0.0, 20.0], normal: [0.0, 0.0, 1.0] }
        }
    );
    assert_eq!(cylinders(&items), vec![([20.0, 15.0, 0.0], [0.0, 0.0, 1.0], 5.0)]);
    assert_eq!(items[4], Item::SketchCurve { sketch: "CAM_Absatz".into(), id: "c4".into() });
    // A profile without its sketch's name falls back to the sketch id.
    assert_eq!(items[5], Item::Profile { sketch: "10".into(), index: Some(1) });
    assert_eq!(profiles(&items), vec![1]);
    assert_eq!(items[6], Item::Other);
    assert_eq!(body(&items).unwrap().as_deref(), Some("Body1"));
}

#[test]
fn two_bodies_or_two_sketches_are_refused_by_field() {
    let items = vec![Item::Body { name: "Body1".into() }, Item::Edge { body: "Body2".into(), index: None, name: None, clicked: None }];
    let e = body(&items).unwrap_err();
    assert_eq!(e.field, "body");
    assert!(e.reason.contains("Body1") && e.reason.contains("Body2"), "{e:?}");
    let items = vec![Item::SketchCurve { sketch: "A".into(), id: "c1".into() }, Item::Profile { sketch: "B".into(), index: Some(0) }];
    assert_eq!(sketch(&items).unwrap_err().field, "sketch");
}

#[test]
fn an_empty_body_is_taken_from_the_selection_and_a_typed_one_wins_without_reading_it() {
    let mut host = picks(json!([hole_wall()]));
    let mut f = fields(json!({"body": "", "depth": 5}));
    fill(&mut host, "model-holes", &mut f).unwrap();
    assert_eq!(f["body"], "Body1");
    assert_eq!(host.reads, 1);

    let mut f = fields(json!({"body": "Platte"}));
    fill(&mut host, "model-face", &mut f).unwrap();
    assert_eq!(f["body"], "Platte");
    assert_eq!(host.reads, 1, "a typed body does not read the selection");

    // Rectangles and hole patterns have no model geometry: nothing is read.
    let mut f = fields(json!({"length": 40}));
    fill(&mut host, "rect", &mut f).unwrap();
    assert_eq!(host.reads, 1);
}

#[test]
fn nothing_selected_says_what_to_type_or_select() {
    let mut host = picks(json!([]));
    let e = fill(&mut host, "model-bore", &mut fields(json!({}))).unwrap_err();
    assert_eq!(e.field, "body");
    assert!(e.reason.contains("auswählen"), "{e:?}");
    let e = fill(&mut host, "sketch", &mut fields(json!({"depth": 2}))).unwrap_err();
    assert_eq!(e.field, "sketch");
}

#[test]
fn selected_sketch_curves_fill_the_sketch_and_the_curve_ids_in_order() {
    let curve = |id: &str| json!({"kind": "sketch_curve", "id": id, "sketch": 10, "sketch_name": "CAM_Absatz"});
    let mut host = picks(json!([curve("c4"), curve("c1"), curve("c4")]));
    let mut f = fields(json!({"depth": 2}));
    fill(&mut host, "sketch-slot", &mut f).unwrap();
    assert_eq!((f["sketch"].as_str(), f["curves"].as_str()), (Some("CAM_Absatz"), Some("c4, c1")));
    // `sketch` (FCam 0.38 on) takes the curves too: they are its contour, open or closed; typed
    // curves stay.
    let mut f = fields(json!({}));
    fill(&mut host, "sketch", &mut f).unwrap();
    assert_eq!((f["sketch"].as_str(), f["curves"].as_str()), (Some("CAM_Absatz"), Some("c4, c1")));
    let mut f = fields(json!({"curves": "c2"}));
    fill(&mut host, "sketch-edge", &mut f).unwrap();
    assert_eq!(f["curves"], "c2");
    assert_eq!(curves(&[]), Vec::<String>::new());
}

#[test]
fn the_setup_takes_its_work_zero_axis_by_axis_from_faces_edges_points_and_circles() {
    let run = |host: &mut Picks, geometry: Value| {
        let params = json!({"job": "Platte", "new": true, "zero_x": 1, "zero_y": 2, "zero_z": 3, "geometry": geometry}).to_string();
        execute_with(host, "setup", &params)
    };
    let zero = |host: &Picks| host.storage.job("Platte")["setups"][0]["zero"]["at"].clone();
    let face = |index: u64| json!({"type": "face", "body": "Body1", "index": index});
    let edge = |index: u64| json!({"type": "edge", "body": "Body1", "index": index});
    let mut host = picks(json!([]));
    // Point p1 of sketch 10 is at model X5 Y5 Z20; circle c2 is around p2 at X30 Y10 Z20.
    run(&mut host, json!([{"type": "external_sketch_point", "sketch": 10, "id": "p1"}])).unwrap();
    assert_eq!(zero(&host), json!([5.0, 5.0, 20.0]));
    run(&mut host, json!([{"type": "external_sketch_curve", "sketch": 10, "id": "c2"}])).unwrap();
    assert_eq!(zero(&host), json!([30.0, 10.0, 20.0]));
    // The top face (Z20) gives Z only; X and Y stay as typed.
    run(&mut host, json!([face(0)])).unwrap();
    assert_eq!(zero(&host), json!([1.0, 2.0, 20.0]));
    // The edge along Y at X0 Z20 gives X and Z; the front face (normal -Y, at Y0) gives Y: the corner.
    run(&mut host, json!([edge(3), face(1)])).unwrap();
    assert_eq!(zero(&host), json!([0.0, 0.0, 20.0]));
    // Nothing picked: the typed zero.
    run(&mut host, json!([])).unwrap();
    assert_eq!(zero(&host), json!([1.0, 2.0, 3.0]));
    // The rim of the Ø10 hole (a whole circle round X20 Y15 at Z20): its centre. Its length is
    // the polyline's, as SolidCraft 0.53 gives it for a Ø10 circle.
    run(&mut host, json!([edge(5)])).unwrap();
    assert_eq!(zero(&host), json!([20.0, 15.0, 20.0]));
    // The hole's wall: its axis gives X and Y; Z stays as typed.
    run(&mut host, json!([face(6)])).unwrap();
    assert_eq!(zero(&host), json!([20.0, 15.0, 3.0]));
    // The top face and an edge on it both give Z20: the same number twice is the corner, not a clash.
    run(&mut host, json!([face(0), edge(3)])).unwrap();
    assert_eq!(zero(&host), json!([0.0, 2.0, 20.0]));
    // Refused on the selection field: a line, Z twice, a slanted face, a slanted edge, a body.
    for geometry in [
        json!([{"type": "external_sketch_curve", "sketch": 10, "id": "c4"}]),
        json!([{"type": "external_sketch_point", "sketch": 10, "id": "p1"}, {"type": "external_sketch_point", "sketch": 10, "id": "p2"}]),
        json!([face(2)]),
        json!([edge(7)]),
        json!([{"type": "body", "body": "Body1"}]),
    ] {
        let e = run(&mut host, geometry.clone()).unwrap_err();
        assert_eq!(e.field, "geometry", "{geometry}: {e:?}");
    }
    // The front face is at Y0, point p1 at Y5: two different Y.
    let clash = run(&mut host, json!([face(1), {"type": "external_sketch_point", "sketch": 10, "id": "p1"}])).unwrap_err();
    assert!(clash.reason.contains("Y ist durch zwei Auswahlen verschieden"), "{clash:?}");

    // The picked axes are marked, so a pick wins over a box for its axis.
    run(&mut host, json!([face(0)])).unwrap();
    assert_eq!(host.storage.job("Platte")["setups"][0]["zero"]["mode"], "axes");
    // The old option would read `selection.get`, which a read entry may not run on 0.44.
    let e = execute_with(&mut host, "setup", r#"{"job": "Platte", "new": true, "zero_from_selection": true}"#).unwrap_err();
    assert_eq!(e.field, "zero_from_selection");
    execute_with(&mut host, "setup", r#"{"job": "Platte", "new": true, "zero_from_selection": false}"#).unwrap();
    assert_eq!(host.reads, 0, "the setup never reads the selection");
}

#[test]
fn selected_profiles_fill_the_profile_numbers_of_a_pocket_or_contour() {
    let profile = |i: u64| json!({"kind": "profile", "sketch": 10, "sketch_name": "CAM_Absatz", "index": i});
    let mut host = picks(json!([profile(1), profile(0), profile(1)]));
    let mut f = fields(json!({"depth": 2, "kind": "pocket"}));
    fill(&mut host, "sketch", &mut f).unwrap();
    assert_eq!((f["sketch"].as_str(), f["profiles"].as_str()), (Some("CAM_Absatz"), Some("1, 0")));
    // A slot follows curves, not profiles.
    let mut f = fields(json!({"depth": 2}));
    fill(&mut host, "sketch-slot", &mut f).unwrap();
    assert_eq!(f.get("profiles"), None);
}

#[test]
fn selected_hole_walls_become_positions_once_each() {
    let wall = |x: f64, y: f64, index: u64| json!({"kind": "face", "body": "Body1", "index": index, "surface": {"type": "cylinder", "origin": [x, y, -1], "axis": [0, 0, -1], "radius": 4}});
    // Two walls of the hole at X50 Y30 (a hole's wall may be two half cylinders), one at Y-30.
    let mut host = picks(json!([wall(50.0, 30.0, 6), wall(50.0, 30.0, 7), wall(49.999_999_999_99, -30.000_000_000_01, 8), top_face()]));
    let items = picked(&mut host).unwrap();
    assert_eq!(positions(&items).unwrap().as_deref(), Some("50, 30; 50, -30"));
    assert_eq!(positions(&[]).unwrap(), None);
    let tilted =
        Item::Face { body: "Body1".into(), name: None, surface: Surface::Cylinder { origin: [1.25, 0.0, 0.0], axis: [1.0, 0.0, 0.0], radius: 3.0 } };
    let e = positions(&[tilted]).unwrap_err();
    assert_eq!(e.field, "at");
    assert!(e.reason.contains("X1.25 Y0"), "{e:?}");
}

#[test]
fn selected_model_edges_or_one_planar_face_stand_for_the_sketch() {
    let edge = |i: u64| json!({"kind": "edge", "body": "Body1", "index": i, "name": "a|b"});
    let mut host = picks(json!([edge(5), edge(3), edge(5), {"kind": "vertex", "body": "Body1", "point": [0, 0, 0]}]));
    let items = picked(&mut host).unwrap();
    assert_eq!(edge_indices(&items), vec![5, 3]);
    let mut f = fields(json!({"depth": 2}));
    fill_model_edges(&mut host, &items, &mut f).unwrap();
    assert_eq!((f["body"].as_str(), f["edges"].as_str(), f.get("face")), (Some("Body1"), Some("5, 3"), None));
    // Their names now, in pick order, so a job finds the same edges after the model changes.
    assert_eq!(f["edge_names"], json!(["c|d", "a|b"]));
    // An edge the model no longer has is refused on the selection field.
    let items = picked(&mut picks(json!([edge(4)]))).unwrap();
    assert!(fill_model_edges(&mut host, &items, &mut fields(json!({}))).unwrap_err().reason.contains("keine Kante 4"));

    let mut host = picks(json!([top_face()]));
    let items = picked(&mut host).unwrap();
    assert_eq!(plane_faces(&items).unwrap(), ["Extrude1.end"]);
    let mut f = fields(json!({}));
    fill_model_edges(&mut host, &items, &mut f).unwrap();
    assert_eq!((f["face"].as_str(), f.get("edges"), f.get("edge_names")), (Some("Extrude1.end"), None, None));

    // A hole wall is no planar face; edges and a face together, two faces, or a face without a
    // name are refused by field; nothing usable says what to pick.
    let items = picked(&mut picks(json!([hole_wall()]))).unwrap();
    assert_eq!(fill_model_edges(&mut host, &items, &mut fields(json!({}))).unwrap_err().field, "sketch");
    let items = picked(&mut picks(json!([top_face(), edge(1)]))).unwrap();
    assert_eq!(fill_model_edges(&mut host, &items, &mut fields(json!({}))).unwrap_err().field, "edges");
    // The same face picked twice is one face; several faces each stay (several pockets).
    let items = picked(&mut picks(json!([top_face(), top_face()]))).unwrap();
    assert_eq!(plane_faces(&items).unwrap(), ["Extrude1.end"]);
    let unnamed = json!({"kind": "face", "body": "Body1", "surface": {"type": "plane", "point": [0, 0, 0], "normal": [0, 0, 1]}});
    let items = picked(&mut picks(json!([unnamed]))).unwrap();
    assert!(plane_faces(&items).unwrap_err().reason.contains("Kanten"));
}

/// What the dialog's selection field sends (SolidCraft 0.44): `select.set` references.
fn pick_face(index: u64) -> Value {
    json!({"type": "face", "body": "Body1", "index": index, "point": [10, 10, 20]})
}

#[test]
fn picked_profiles_and_curves_name_their_sketch_and_fill_its_numbers_and_ids() {
    let mut host = picks(json!([]));
    let mut f = fields(json!({"geometry": [
        {"type": "profile", "sketch": 10, "index": 2}, {"type": "profile", "sketch": 10, "index": 0}], "depth": 2}));
    fill(&mut host, "sketch", &mut f).unwrap();
    assert_eq!((f["sketch"].as_str(), f["profiles"].as_str(), f.get("geometry")), (Some("CAM_Absatz"), Some("2, 0"), None));
    // One look-up per sketch, and the selection is not read: the picks stand for it.
    assert_eq!((host.calls.as_slice(), host.reads), (["sketch.inspect".to_owned()].as_slice(), 0));

    let mut f = fields(json!({"geometry": [
        {"type": "external_sketch_curve", "sketch": 10, "id": "c4"}, {"type": "external_sketch_curve", "sketch": 10, "id": "c1"}]}));
    fill(&mut picks(json!([])), "sketch-slot", &mut f).unwrap();
    assert_eq!((f["sketch"].as_str(), f["curves"].as_str()), (Some("CAM_Absatz"), Some("c4, c1")));
}

#[test]
fn a_picked_face_is_named_from_model_faces_and_a_hole_wall_gives_its_position() {
    let mut host = picks(json!([]));
    let mut f = fields(json!({"geometry": [pick_face(0)], "depth": 2}));
    fill(&mut host, "sketch", &mut f).unwrap();
    assert_eq!((f["body"].as_str(), f["face"].as_str(), f.get("sketch")), (Some("Body1"), Some("Extrude1.end"), None));

    let mut f = fields(json!({"geometry": [pick_face(6), pick_face(6)]}));
    fill(&mut host, "model-holes", &mut f).unwrap();
    assert_eq!((f["body"].as_str(), f["at"].as_str()), (Some("Body1"), Some("20, 15")));
    // A picked body alone: every hole of it.
    let mut f = fields(json!({"geometry": [{"type": "body", "name": "Body1"}]}));
    fill(&mut host, "model-bore", &mut f).unwrap();
    assert_eq!((f["body"].as_str(), f.get("at")), (Some("Body1"), None));
    assert_eq!(host.reads, 0);
}

#[test]
fn picked_edges_stand_for_the_sketch_and_a_typed_field_still_wins() {
    let edge = |i: u64| json!({"type": "edge", "body": "Body1", "index": i, "point": [0, 0, 20]});
    let mut f = fields(json!({"geometry": [edge(7), edge(3)], "depth": 2}));
    fill(&mut picks(json!([])), "sketch", &mut f).unwrap();
    assert_eq!((f["body"].as_str(), f["edges"].as_str()), (Some("Body1"), Some("7, 3")));
    assert_eq!(f["edge_names"], json!(["e|f", "a|b"]));

    let mut f = fields(json!({"geometry": [pick_face(0)], "body": "Body7"}));
    fill(&mut picks(json!([])), "model-face", &mut f).unwrap();
    assert_eq!((f["body"].as_str(), f.get("geometry")), (Some("Body7"), None));
}

#[test]
fn picks_fcam_cannot_use_are_refused_on_the_selection_field() {
    let refused = |geometry: Value| fill(&mut picks(json!([])), "sketch", &mut fields(json!({"geometry": geometry, "depth": 2}))).unwrap_err();
    assert_eq!(refused(json!([{"type": "vertex", "body": "Body1", "point": [0, 0, 0]}])).field, "geometry");
    assert_eq!(refused(json!([pick_face(99)])).field, "geometry");
    assert_eq!(refused(json!([{"type": "face", "body": "Body1", "point": [0, 0, 0]}])).field, "geometry");
    assert_eq!(refused(json!([{"type": "profile", "index": 0}])).field, "geometry");
    assert_eq!(refused(json!("Body1")).field, "geometry");
    // A profile and a face: the sketch is machined, the face is not taken as well.
    let mut f = fields(json!({"geometry": [{"type": "profile", "sketch": 10, "index": 0}, pick_face(0)], "depth": 2}));
    fill(&mut picks(json!([])), "sketch", &mut f).unwrap();
    assert_eq!((f["sketch"].as_str(), f.get("face")), (Some("CAM_Absatz"), None));
}

#[test]
fn picked_sketch_points_and_circles_are_the_drilling_positions_once_each() {
    let mut host = picks(json!([]));
    let point = |id: &str| json!({"type": "external_sketch_point", "sketch": 10, "id": id});
    let circle = json!({"type": "external_sketch_curve", "sketch": 10, "id": "c2"});
    let mut f = fields(json!({"geometry": [point("p1"), circle, point("p2")], "depth": 5}));
    fill(&mut host, "hole-pattern", &mut f).unwrap();
    // p2 is the circle's centre too: drilled once. One look-up for the sketch.
    assert_eq!((f["at"].as_str(), f.get("geometry")), (Some("5, 5; 30, 10"), None));
    assert_eq!((host.calls.len(), host.reads), (1, 0));

    // A line is no hole, an unknown point is gone; nothing picked leaves the grid alone.
    let refused = |g: Value| fill(&mut picks(json!([])), "hole-pattern", &mut fields(json!({"geometry": g}))).unwrap_err();
    assert!(refused(json!([{"type": "external_sketch_curve", "sketch": 10, "id": "c4"}])).reason.contains("kein Kreis"));
    assert_eq!(refused(json!([point("p9")])).field, "geometry");
    assert_eq!(refused(json!([pick_face(0)])).field, "geometry");
    let mut f = fields(json!({"columns": 2, "spacing_x": 10}));
    fill(&mut picks(json!([])), "hole-pattern", &mut f).unwrap();
    assert!(f.get("at").is_none());
}

#[test]
fn the_depth_comes_from_one_horizontal_face_straight_edge_or_point() {
    let z = |pick: Value| {
        let mut host = picks(json!([]));
        let mut f = fields(json!({"depth_at": pick, "sketch": "S"}));
        let out = depth_pick(&mut host, "sketch", &mut f);
        assert!(!f.contains_key("depth_at") && f.contains_key("sketch"), "the pick field is used up, the others stay");
        assert_eq!(host.reads, 0, "the depth never reads the selection");
        out
    };
    let face = |index: u64| json!({"type": "face", "body": "Body1", "index": index});
    let edge = |index: u64| json!({"type": "edge", "body": "Body1", "index": index});
    // The block's top face and its edge along Y both lie at Z20, as does sketch point p1.
    assert_eq!(z(json!([face(0)])).unwrap(), Some(20.0));
    assert_eq!(z(json!([edge(3)])).unwrap(), Some(20.0));
    assert_eq!(z(json!([{"type": "external_sketch_point", "sketch": 10, "id": "p1"}])).unwrap(), Some(20.0));
    // Nothing picked: the typed depth.
    assert_eq!(z(json!([])).unwrap(), None);
    assert_eq!(z(Value::Null).unwrap(), None);
    // The hole's round rim, clicked away from its start and middle: a third point at Z20 (FCam 0.59).
    let rim = |at: [f64; 3]| json!([{"type": "edge", "body": "Body1", "index": 5, "point": at}]);
    assert_eq!(z(rim([20.0, 20.0, 20.0])).unwrap(), Some(20.0));
    // Refused on the depth field: a side face, a hole wall, the rim without a click, clicked on its
    // start or off its level, two picks, a body.
    for pick in [
        json!([face(1)]),
        json!([face(6)]),
        json!([edge(5)]),
        rim([25.0, 15.0, 20.0]),
        rim([20.0, 20.0, 23.0]),
        json!([face(0), edge(3)]),
        json!([{"type": "body", "body": "Body1"}]),
    ] {
        let e = z(pick.clone()).unwrap_err();
        assert_eq!(e.field, "depth_at", "{pick}: {e:?}");
    }
}

#[test]
fn an_operation_keeps_its_picks_and_its_form_opens_with_them_and_replaces_it_in_place() {
    let mut host = picks(json!([]));
    let run = |host: &mut Picks, entry: &str, params: Value| {
        execute_with(host, entry, &params.to_string()).map(|r| serde_json::from_str::<Value>(&r).unwrap())
    };
    run(&mut host, "setup", json!({"job": "Platte", "new": true})).unwrap();
    run(&mut host, "tool", json!({"job": "Platte", "number": 1, "kind": "drill", "diameter": 5})).unwrap();
    let p1 = json!({"type": "external_sketch_point", "sketch": 10, "id": "p1"});
    let p2 = json!({"type": "external_sketch_point", "sketch": 10, "id": "p2"});
    run(&mut host, "hole-pattern", json!({"job": "Platte", "geometry": [p1], "depth": 3, "tool_number": 1})).unwrap();
    run(&mut host, "job", json!({"job": "Platte", "kind": "rename", "number": 1, "name": "Bohrung oben"})).unwrap();
    let op = host.storage.job("Platte")["setups"][0]["operations"][0].clone();
    // The job plans with the filled field; the picks go with the record, with what they filled.
    assert_eq!(op["params"]["at"], "5, 5");
    assert_eq!(op["picked"], json!({"fields": {"geometry": [p1]}, "filled": ["at"]}));

    // `edit` asks the app for the operation's form: its fields, the picks in place of what
    // they filled, the job, and `replace`.
    run(&mut host, "job", json!({"job": "Platte", "kind": "edit", "number": 1})).unwrap();
    let (entry, form) = host.forms.pop().unwrap();
    assert_eq!(entry, "hole-pattern");
    assert_eq!((form["geometry"].clone(), form.get("at"), form["depth"].clone()), (json!([p1]), None, json!(3)));
    assert_eq!((form["job"].as_str(), form["replace"].as_u64(), form["add"].as_bool()), (Some("Platte"), Some(1), Some(true)));

    // Apply with another point: the operation changes in place, keeps its name, stays one.
    let mut applied = form.clone();
    applied["geometry"] = json!([p2]);
    let reply = run(&mut host, "hole-pattern", applied).unwrap();
    assert_eq!((reply["job"]["number"].as_u64(), reply["job"]["replaced"].as_bool()), (Some(1), Some(true)));
    let ops = host.storage.job("Platte")["setups"][0]["operations"].clone();
    assert_eq!(ops.as_array().unwrap().len(), 1);
    assert_eq!((ops[0]["name"].as_str(), ops[0]["params"]["at"].as_str()), (Some("Bohrung oben"), Some("30, 10")));
    assert_eq!(ops[0]["picked"]["fields"]["geometry"], json!([p2]));

    // `replace` names an operation of this entry in the current setup, and needs the job.
    let mut wrong = |extra: Value| {
        let mut p = json!({"job": "Platte", "at": "1, 1", "depth": 3, "tool_number": 1});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(&mut host, "hole-pattern", p).unwrap_err()
    };
    assert!(wrong(json!({"replace": 2})).reason.contains("nicht 2"));
    assert_eq!(wrong(json!({"replace": 0})).field, "replace");
    let mut alone = json!({"at": "1, 1", "depth": 3, "tool_number": 1, "tool_diameter": 5, "replace": 1});
    assert_eq!(run(&mut host, "hole-pattern", alone.take()).unwrap_err().field, "replace");
    run(&mut host, "rect", json!({"job": "Platte", "length": 10, "width": 10, "depth": 1, "tool_number": 1, "replace": 1})).unwrap_err();
}

#[test]
fn edit_outside_the_app_says_how_a_script_changes_the_operation() {
    // A program's call gets the host's refusal of `forms.open`; FCam names `replace`.
    #[derive(Default)]
    struct Script(Picks);
    impl Host for Script {
        fn run(&mut self, command: &str, params: Value) -> Result<Value, EntryError> {
            self.0.run(command, params)
        }
    }
    let mut host = Script::default();
    let run = |host: &mut Script, entry: &str, params: Value| execute_with(host, entry, &params.to_string());
    run(&mut host, "setup", json!({"job": "Platte", "new": true})).unwrap();
    run(&mut host, "tool", json!({"job": "Platte", "number": 1, "kind": "drill", "diameter": 5})).unwrap();
    run(&mut host, "hole-pattern", json!({"job": "Platte", "at": "5, 5", "depth": 3, "tool_number": 1})).unwrap();
    let e = run(&mut host, "job", json!({"job": "Platte", "kind": "edit", "number": 1})).unwrap_err();
    assert_eq!(e.field, "kind");
    assert!(e.reason.contains("replace: 1"), "{e:?}");
    let e = run(&mut host, "job", json!({"job": "Platte", "kind": "edit", "number": 2})).unwrap_err();
    assert_eq!(e.field, "number");
}

#[test]
fn the_start_is_where_an_edge_was_clicked_or_a_sketch_point() {
    let at = |pick: Value| {
        let mut host = picks(json!([]));
        let mut f = fields(json!({"start_at": pick}));
        let out = start_pick(&mut host, "sketch", &mut f);
        assert!(!f.contains_key("start_at"), "the pick field is used up");
        out
    };
    // An edge: the point it was clicked at, near the end meant.
    assert_eq!(at(json!([{"type": "edge", "body": "Body1", "index": 3, "point": [58.0, 70.0, 10.0]}])).unwrap(), Some([58.0, 70.0]));
    // A sketch point: its position (p1 of sketch 10 is at model X5 Y5).
    assert_eq!(at(json!([{"type": "external_sketch_point", "sketch": 10, "id": "p1"}])).unwrap(), Some([5.0, 5.0]));
    assert_eq!(at(json!([])).unwrap(), None);
    // An edge without its click point, a face, two picks: refused on the start field.
    let edge = json!({"type": "edge", "body": "Body1", "index": 3});
    for pick in [json!([edge.clone()]), json!([{"type": "face", "body": "Body1", "index": 0}]), json!([edge.clone(), edge])] {
        assert_eq!(at(pick.clone()).unwrap_err().field, "start_at", "{pick}");
    }
}

/// FCam 0.43.9: the face clicked in "Bearbeitungsfläche" sets where the tool comes from: the side
/// the face looks to.
#[test]
fn a_picked_face_sets_the_side_the_tool_comes_from() {
    let face = |index: u64| json!([{"type": "face", "body": "Body1", "index": index}]);
    let mut host = picks(json!([]));
    let run = |host: &mut Picks, picked: Value| {
        let params = json!({"job": "Platte", "new": true, "zero": "model_origin", "orientation": "+z", "orientation_face": picked}).to_string();
        execute_with(host, "setup", &params)
    };
    // The front face looks to −Y: the tool comes from −Y, whatever the form's list said.
    run(&mut host, face(1)).unwrap();
    assert_eq!(host.storage.job("Platte")["setups"][0]["orientation"], "-y");
    // The top face: from above, the default, which the job file leaves out.
    run(&mut host, face(0)).unwrap();
    assert!(host.storage.job("Platte")["setups"][0]["orientation"].is_null());
    // A slanted face, a round one and two faces are refused on the field.
    for picked in [face(2), face(6), json!([{"type": "face", "body": "Body1", "index": 0}, {"type": "face", "body": "Body1", "index": 1}])] {
        let e = run(&mut host, picked.clone()).unwrap_err();
        assert_eq!(e.field, "orientation_face", "{picked}: {e:?}");
    }
}

#[test]
fn a_closed_edge_is_a_circle_only_when_its_length_fits_the_diameter() {
    // SolidCraft 0.53's Ø10 boss at X12 Y7: start, half way round, polyline length.
    let (start, mid) = ([16.089_340_965_789_887, 9.877_028_061_300_87, 3.0], [7.910_659_034_210_11, 4.122_971_938_699_134, 3.0]);
    let centre = super::circle_centre(start, mid, 31.365_175_761_189_764).expect("a circle");
    assert!((centre[0] - 12.0).abs() < 1e-9 && (centre[1] - 7.0).abs() < 1e-9 && centre[2] == 3.0, "{centre:?}");
    // A closed square 10 × 10 from one corner to the opposite one: 40 mm round, not π · 14.1.
    assert_eq!(super::circle_centre([0.0, 0.0, 0.0], [10.0, 10.0, 0.0], 40.0), None);
    // Longer than the circle through the two points, or the two points one: no circle.
    assert_eq!(super::circle_centre(start, mid, 33.0), None);
    assert_eq!(super::circle_centre(start, start, 31.4), None);
}

/// FCam 0.43.9: one field per axis. What is picked there gives only that axis, so an edge (which
/// fixes two axes) or a point sets just the one the field names.
#[test]
fn each_axis_takes_its_own_pick() {
    let face = |index: u64| json!([{"type": "face", "body": "Body1", "index": index}]);
    let edge = |index: u64| json!([{"type": "edge", "body": "Body1", "index": index}]);
    let mut host = picks(json!([]));
    let run = |host: &mut Picks, picks: Value| {
        let mut params = json!({"job": "Platte", "new": true, "zero": "axes", "zero_x": 1, "zero_y": 2, "zero_z": 3});
        for (k, v) in picks.as_object().unwrap() {
            params[k] = v.clone();
        }
        execute_with(host, "setup", &params.to_string())
    };
    let zero = |host: &Picks| host.storage.job("Platte")["setups"][0]["zero"]["at"].clone();
    // X from the edge along Y at X0 Z20 (its Z is not taken), Y from the front face at Y0, Z
    // stays as typed.
    run(&mut host, json!({"zero_pick_x": edge(3), "zero_pick_y": face(1)})).unwrap();
    assert_eq!(zero(&host), json!([0.0, 0.0, 3.0]));
    // Z from the hole's rim: its centre's Z only.
    run(&mut host, json!({"zero_pick_z": edge(5)})).unwrap();
    assert_eq!(zero(&host), json!([1.0, 2.0, 20.0]));
    // The front face gives no Z; two picks in one axis field are refused there.
    assert_eq!(run(&mut host, json!({"zero_pick_z": face(1)})).unwrap_err().field, "zero_pick_z");
    let two = json!([{"type": "face", "body": "Body1", "index": 0}, {"type": "face", "body": "Body1", "index": 1}]);
    assert_eq!(run(&mut host, json!({"zero_pick_x": two})).unwrap_err().field, "zero_pick_x");
    // The common field and an axis field that disagree on X are refused.
    let clash = run(&mut host, json!({"geometry": face(6), "zero_pick_x": edge(3)})).unwrap_err();
    assert_eq!(clash.field, "zero_pick_x", "{clash:?}");
}

#[test]
fn facing_takes_picked_planar_faces_alone_and_a_picked_body_whole() {
    let mut f = fields(json!({"body": "", "depth": 0}));
    fill(&mut picks(json!([top_face()])), "model-face", &mut f).unwrap();
    assert_eq!(f["body"], "Body1");
    assert_eq!(f["faces"], json!(["Extrude1.end"]));
    let mut f = fields(json!({"body": ""}));
    fill(&mut picks(json!([{"kind": "body", "name": "Body1"}])), "model-face", &mut f).unwrap();
    assert_eq!(f["body"], "Body1");
    assert!(f.get("faces").is_none());
}

/// FCam 0.53: in the field of one axis an edge gives the end it was clicked near, so a corner of
/// the model sets the axis; a circle still gives its centre.
#[test]
fn an_axis_field_takes_the_end_of_the_edge_clicked_near() {
    let edge = |index: u64, at: [f64; 3]| json!([{"type": "edge", "body": "Body1", "index": index, "point": at}]);
    let mut host = picks(json!([]));
    let run = |host: &mut Picks, picks: Value| {
        let mut params = json!({"job": "Platte", "new": true, "zero": "axes", "zero_x": 1, "zero_y": 2, "zero_z": 3});
        for (k, v) in picks.as_object().unwrap() {
            params[k] = v.clone();
        }
        execute_with(host, "setup", &params.to_string())
    };
    let zero = |host: &Picks| host.storage.job("Platte")["setups"][0]["zero"]["at"].clone();
    // Edge 3 runs along Y from (0, 0, 20) to (0, 30, 20): clicked near its far end Y is 30, near
    // its start 0; X and Z are the edge's own wherever it is clicked.
    run(&mut host, json!({"zero_pick_y": edge(3, [0.0, 28.0, 20.0]), "zero_pick_x": edge(3, [0.0, 12.0, 20.0])})).unwrap();
    assert_eq!(zero(&host), json!([0.0, 30.0, 3.0]));
    run(&mut host, json!({"zero_pick_y": edge(3, [0.0, 2.0, 20.0])})).unwrap();
    assert_eq!(zero(&host), json!([1.0, 0.0, 3.0]));
    // The slanted edge 7, which gives no X as a line, gives its end's X when clicked near it.
    run(&mut host, json!({"zero_pick_x": edge(7, [9.0, 9.0, 0.0])})).unwrap();
    assert_eq!(zero(&host), json!([10.0, 2.0, 3.0]));
    // The hole's rim is closed: its centre, wherever it is clicked.
    run(&mut host, json!({"zero_pick_x": edge(5, [25.0, 15.0, 20.0])})).unwrap();
    assert_eq!(zero(&host), json!([20.0, 2.0, 3.0]));
    // Without a click point the slanted edge is still refused.
    let bare = json!([{"type": "edge", "body": "Body1", "index": 7}]);
    assert_eq!(run(&mut host, json!({"zero_pick_x": bare})).unwrap_err().field, "zero_pick_x");
}

/// FCam 0.53: an edge picked for the X direction turns setup +X along it, towards the end it was
/// clicked near; Y follows as Z × X.
#[test]
fn a_picked_edge_sets_where_setup_x_points() {
    let edge = |index: u64, at: [f64; 3]| json!([{"type": "edge", "body": "Body1", "index": index, "point": at}]);
    let mut host = picks(json!([]));
    let run = |host: &mut Picks, extra: Value| {
        let mut params = json!({"job": "Platte", "new": true, "zero": "model_origin"});
        for (k, v) in extra.as_object().unwrap() {
            params[k] = v.clone();
        }
        execute_with(host, "setup", &params.to_string())
    };
    let setup = |host: &Picks| host.storage.job("Platte")["setups"][0].clone();
    // Edge 3 along Y, clicked near Y30: X runs along +Y of the model.
    run(&mut host, json!({"x_axis_pick": edge(3, [0.0, 27.0, 20.0])})).unwrap();
    assert_eq!(setup(&host)["x_axis"], "+y");
    // Clicked near Y0: along −Y.
    run(&mut host, json!({"x_axis_pick": edge(3, [0.0, 1.0, 20.0])})).unwrap();
    assert_eq!(setup(&host)["x_axis"], "-y");
    // The dropdown's "auto" is the orientation's own X, which the job file leaves out; so is +x.
    run(&mut host, json!({"x_axis": "auto"})).unwrap();
    assert!(setup(&host)["x_axis"].is_null());
    run(&mut host, json!({"x_axis": "+x"})).unwrap();
    assert!(setup(&host)["x_axis"].is_null());
    // A slanted edge, a face, an edge without a click point: refused on the field.
    for picked in
        [edge(7, [9.0, 9.0, 0.0]), json!([{"type": "face", "body": "Body1", "index": 0}]), json!([{"type": "edge", "body": "Body1", "index": 3}])]
    {
        let e = run(&mut host, json!({"x_axis_pick": picked.clone()})).unwrap_err();
        assert_eq!(e.field, "x_axis_pick", "{picked}: {e:?}");
    }
    // X along the tool's axis: the tool comes from +Y, the edge runs along Y.
    let e = run(&mut host, json!({"orientation": "+y", "x_axis_pick": edge(3, [0.0, 27.0, 20.0])})).unwrap_err();
    assert_eq!(e.field, "x_axis", "{e:?}");
}

#[test]
fn a_curved_edge_gives_a_height_only_when_it_lies_flat() {
    use super::flat_curve;
    // A half circle of radius 5 around the origin at Z 4: start, middle and end at one Z.
    let len = 5.0 * std::f64::consts::PI;
    assert!(flat_curve(&[5.0, 0.0, 4.0], &[-5.0, 0.0, 4.0], Some([0.0, 5.0, 4.0]), None, len).is_ok());
    // The same half circle standing upright: its middle is 5 mm higher.
    assert!(flat_curve(&[5.0, 0.0, 4.0], &[-5.0, 0.0, 4.0], Some([0.0, 0.0, 9.0]), None, len).is_err());
    // A full circle standing upright, started at its side: start and middle level, the click is not.
    let len = 10.0 * std::f64::consts::PI;
    assert!(flat_curve(&[5.0, 0.0, 4.0], &[5.0, 0.0, 4.0], Some([-5.0, 0.0, 4.0]), Some([0.0, 0.0, 9.0]), len).is_err());
    assert!(flat_curve(&[5.0, 0.0, 4.0], &[5.0, 0.0, 4.0], Some([-5.0, 0.0, 4.0]), Some([0.0, 5.0, 4.0]), len).is_ok());
}
