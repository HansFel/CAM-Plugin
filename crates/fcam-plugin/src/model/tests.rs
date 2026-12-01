//! The model entries against a recorded design: the replies have the shape SolidCraft's
//! `model.faces`, `model.edges`, `document.inspect` and `sketch.inspect` gave for a 120 × 80 × 10
//! plate with a Ø30 boss 15 high, through holes Ø6, Ø8 and Ø12 (one through the boss), plus a blind
//! hole and a hole across the plate that FCam must skip.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{EntryError, Host, execute_with};

use super::{HolesInput, holes_plan};

struct Recorded {
    replies: BTreeMap<String, Value>,
    calls: Vec<(String, Value)>,
}

impl Host for Recorded {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        self.calls.push((command.to_owned(), args));
        self.replies.get(command).cloned().ok_or_else(|| EntryError::host(command, "not recorded"))
    }
}

fn plane_face(name: &str, normal: [f64; 3]) -> Value {
    json!({"index": 0, "name": name, "exact": true, "area": 1.0, "centroid": [0, 0, 0], "plane_normal": normal, "point": null})
}

fn bore_face(name: &str, at: [f64; 2], radius: f64, axis: [f64; 3]) -> Value {
    json!({"index": 0, "name": name, "exact": true, "area": 1.0, "centroid": [0, 0, 0], "plane_normal": null, "point": null,
           "cylinder": {"origin": [at[0], at[1], -283.7], "axis": axis, "radius": radius}})
}

fn rim(a: &str, b: &str, at: [f64; 2], z: f64) -> Value {
    json!({"index": 0, "name": format!("{a}|{b}"), "start": [at[0], at[1], z], "end": [at[0], at[1], z], "mid": [at[0], at[1], z], "length": 1.0})
}

/// A through hole from `top_face` at `top` down to the plate's underside at Z 0.
fn through(faces: &mut Vec<Value>, edges: &mut Vec<Value>, name: &str, at: [f64; 2], radius: f64, top_face: &str, top: f64) {
    faces.push(bore_face(name, at, radius, [0.0, 0.0, 1.0]));
    edges.push(rim(top_face, name, at, top));
    edges.push(rim("F2:start", name, at, 0.0));
    // The seam along the wall carries only the face's own name: it is no rim.
    edges.push(
        json!({"index": 0, "name": name, "start": [at[0], at[1], 0.0], "end": [at[0], at[1], top], "mid": [at[0], at[1], top / 2.0], "length": top}),
    );
}

fn plate() -> Recorded {
    Recorded { replies: plate_replies(), calls: Vec::new() }
}

/// The plate's `model.faces`, `model.edges` and `document.inspect` replies, for other modules'
/// tests too.
pub(crate) fn plate_replies() -> BTreeMap<String, Value> {
    let mut faces = vec![
        plane_face("F2:top", [0.0, 0.0, 1.0]),
        plane_face("F2:start", [0.0, 0.0, -1.0]),
        plane_face("F2:side:l1", [0.0, -1.0, 0.0]),
        plane_face("F3:top", [0.0, 0.0, 1.0]),
        // The boss is a cylinder too, but no bore.
        bore_face("F3:side", [0.0, 0.0], 15.0, [0.0, 0.0, 1.0]),
    ];
    let mut edges = vec![rim("F2:top", "F3:side", [15.0, 0.0], 10.0), rim("F3:side", "F3:top", [15.0, 0.0], 25.0)];
    through(&mut faces, &mut edges, "F4:bore:side:0", [0.0, 0.0], 6.0, "F3:top", 25.0);
    through(&mut faces, &mut edges, "F5:bore:side:0", [-50.0, 30.0], 3.0, "F2:top", 10.0);
    through(&mut faces, &mut edges, "F6:bore:side:0", [-50.0, -30.0], 3.0, "F2:top", 10.0);
    through(&mut faces, &mut edges, "F7:bore:side:0", [50.0, 30.0], 4.0, "F2:top", 10.0);
    through(&mut faces, &mut edges, "F8:bore:side:0", [50.0, -30.0], 4.0, "F2:top", 10.0);
    through(&mut faces, &mut edges, "F9:bore:side:0", [-35.0, 0.0], 6.0, "F2:top", 10.0);
    // A blind Ø5 hole 6 deep: its wall ends at its own floor, which faces up.
    faces.push(bore_face("F10:bore:side:0", [20.0, 20.0], 2.5, [0.0, 0.0, 1.0]));
    faces.push(plane_face("F10:bore:floor", [0.0, 0.0, 1.0]));
    edges.push(rim("F2:top", "F10:bore:side:0", [20.0, 20.0], 10.0));
    edges.push(rim("F10:bore:floor", "F10:bore:side:0", [20.0, 20.0], 4.0));
    // A Ø4 hole drilled into the front face, along Y.
    faces.push(bore_face("F11:bore:side:0", [10.0, -40.0], 2.0, [0.0, 1.0, 0.0]));
    edges.push(rim("F2:side:l1", "F11:bore:side:0", [10.0, -40.0], 5.0));
    BTreeMap::from([
        ("model.faces".to_owned(), json!({"body": "Body1", "faces": faces})),
        ("model.edges".to_owned(), json!({"body": "Body1", "edges": edges})),
        (
            "document.inspect".to_owned(),
            json!({"name": "Platte", "bodies": [{"name": "Body1", "bbox": {"min": [-60, -40, 0], "max": [60, 40, 25]}, "volume_mm3": 1.0}]}),
        ),
    ])
}

fn run(host: &mut Recorded, entry: &str, params: Value) -> Result<Value, EntryError> {
    execute_with(host, entry, &params.to_string()).map(|text| serde_json::from_str(&text).unwrap())
}

fn gcode(out: &Value) -> String {
    out["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect::<Vec<_>>().join("\n")
}

fn word(line: &str, letter: char) -> Option<f64> {
    line.split_whitespace().find_map(|w| w.strip_prefix(letter).and_then(|v| v.parse().ok()))
}

/// Where each feed move of a program ends, in X and Y, modal values carried over.
fn feed_ends(gcode: &str) -> Vec<(f64, f64)> {
    let (mut x, mut y, mut feeding) = (0.0, 0.0, false);
    let mut ends = Vec::new();
    for line in gcode.lines() {
        let line = line.split(['(', ';']).next().unwrap_or("");
        match word(line, 'G').map(|g| g as i64) {
            Some(0) => feeding = false,
            Some(1..=3) => feeding = true,
            _ => {}
        }
        let (nx, ny) = (word(line, 'X'), word(line, 'Y'));
        x = nx.unwrap_or(x);
        y = ny.unwrap_or(y);
        if feeding && (nx.is_some() || ny.is_some()) {
            ends.push((x, y));
        }
    }
    ends
}

#[test]
fn holes_of_several_sizes_need_a_diameter() {
    let e = run(&mut plate(), "model-holes", json!({"body": "Body1"})).unwrap_err();
    assert_eq!(e.field, "diameter");
    assert!(e.reason.contains("Ø5 (1), Ø6 (2), Ø8 (2), Ø12 (2)"), "{}", e.reason);
    let e = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 7})).unwrap_err();
    assert!(e.field == "diameter" && e.reason.contains("no Ø7 hole"), "{e:?}");
}

#[test]
fn through_holes_are_drilled_past_the_underside() {
    let mut host = plate();
    let out = run(&mut host, "model-holes", json!({"body": "Body1", "diameter": 6})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("X-50 Y30") && g.contains("Y-30"), "{g}");
    assert!(g.contains("G1 Z-2.8026"), "1 mm past the underside at Z 0 plus the Ø6 point's 1.803: {g}");
    assert!(g.contains("G0 Z35"), "the tool travels 10 mm over the boss's top at Z 25: {g}");
    assert!(g.contains("T1 D6 drill"), "{g}");
    assert_eq!(out["holes"].as_array().unwrap().len(), 2);
    assert_eq!(out["holes"][0]["through"], true);
    assert!(out["skipped"][0].as_str().unwrap().contains("F11:bore:side:0: its axis is not along Z"));
    // Only read-only commands, each once; the empty `at` first reads the selection for positions.
    let called: Vec<&str> = host.calls.iter().map(|(c, _)| c.as_str()).collect();
    assert_eq!(called, ["selection.get", "model.faces", "model.edges", "document.inspect"]);
}

#[test]
fn a_through_hole_is_drilled_to_full_diameter_before_the_point() {
    // The app's case: a 10 mm plate, a Ø8 drill, breakthrough 1. G81's Z is the point, so the
    // point ends at -(1 + 4 / tan 59°) = -3.403 and the full Ø8 reaches Z -1.
    let out = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 8, "canned_cycles": true})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("G98 G81") && g.contains("Z-3.4034"), "{g}");
    let bottom = out["holes"][0]["bottom"].as_f64().unwrap();
    assert!((bottom + 3.4034).abs() < 1e-3, "the reply shows the drilled point depth: {bottom}");
}

#[test]
fn a_through_hole_that_needs_more_flute_is_refused_by_name() {
    // Ø8 through: 10 mm plate + 1 mm breakthrough + 2.403 mm point = 13.403 mm of flute.
    let e = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 8, "flute_length": 12})).unwrap_err();
    assert_eq!(e.field, "flute_length");
    assert!(e.reason.contains("F7:bore:side:0") && e.reason.contains("13.403"), "{}", e.reason);
}

#[test]
fn holes_that_start_at_different_heights_are_two_operations() {
    let out = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 12})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("(Holes D12 from Z25: T1 D12 drill)") && g.contains("(Holes D12 from Z10: T1 D12 drill)"), "{g}");
    assert_eq!(g.matches("T1 M6").count(), 1, "one tool change for both: {g}");
    // The one through the boss starts at Z 25, the other at Z 10; both end at Z -4.605, 1 mm past
    // the underside plus the Ø12 point's 3.605.
    assert!(g.contains("G0 Z27") && g.contains("G0 Z12"), "{g}");
    assert_eq!(g.matches("G1 Z-4.6052").count(), 2, "{g}");
    assert_eq!(out["flute_length"], 35.0, "29.605 mm deep plus 5");
}

#[test]
fn a_blind_hole_stops_at_its_floor() {
    let out = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 5, "breakthrough": 2})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("G1 Z4") && !g.contains("Z2 ") && !g.contains("Z-"), "{g}");
    assert_eq!(out["holes"][0]["through"], false);
}

#[test]
fn the_work_zero_moves_every_hole() {
    let out = run(
        &mut plate(),
        "model-holes",
        json!({"body": "Body1", "diameter": 8, "zero_x": -60, "zero_y": -40, "zero_z": 10, "peck": 4, "canned_cycles": true}),
    )
    .unwrap();
    let g = gcode(&out);
    // Ø8 at (50, ±30) from a zero at the plate's front-left top corner; the point ends at
    // -(1 + 2.403) below the underside at work Z 0.
    assert!(g.contains("G83 X110 Y70 Z-13.4034 R2 Q4") && g.contains("X110 Y10"), "{g}");
    assert_eq!(out["holes"][0]["top"], 0.0);
}

#[test]
fn a_host_failure_names_its_command() {
    let mut host = plate();
    host.replies.remove("model.edges");
    let e = run(&mut host, "model-holes", json!({"body": "Body1", "diameter": 6})).unwrap_err();
    assert_eq!(e.command.as_deref(), Some("model.edges"));
    let e = run(&mut plate(), "model-holes", json!({"body": "Body1", "spare": 1})).unwrap_err();
    assert_eq!((e.field.as_str(), e.command), ("params", None));
    // Without a design (the plain `execute`), a model entry says so.
    let e = crate::execute("model-holes", &json!({"body": "Body1"}).to_string()).unwrap_err();
    assert_eq!(e.command.as_deref(), Some("model.faces"));
}

#[test]
fn the_plan_posts_the_same_as_the_holes_entry() {
    let params = json!({"body": "Body1", "diameter": 6, "canned_cycles": true});
    let input: HolesInput = serde_json::from_value(params.clone()).unwrap();
    let posted = crate::post_planned(holes_plan(&mut plate(), input).unwrap()).unwrap();
    assert_eq!(posted, run(&mut plate(), "model-holes", params).unwrap());
}

#[test]
fn the_positions_name_the_holes_to_drill() {
    let one = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 8, "at": "50, 30"})).unwrap();
    assert_eq!(one["holes"].as_array().unwrap().len(), 1);
    assert_eq!(one["holes"][0]["x"], 50.0);
    assert_eq!(one["holes"][0]["y"], 30.0);
    let both = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 8, "at": "50, 30; 50, -30"})).unwrap();
    assert_eq!(both["holes"].as_array().unwrap().len(), 2);
    // 0.05 mm is the match distance: 50.04 still hits, 50.06 does not.
    let near = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 8, "at": "50.04, 30"})).unwrap();
    assert_eq!(near["holes"].as_array().unwrap().len(), 1);
    let e = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 8, "at": "50.06, 30"})).unwrap_err();
    assert_eq!(e.field, "at");
    assert!(e.reason.contains("X50.06 Y30"), "{}", e.reason);
    // A point that hits no hole names itself.
    let e = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 8, "at": "10, 10"})).unwrap_err();
    assert_eq!(e.field, "at");
    assert!(e.reason.contains("X10 Y10"), "{}", e.reason);
    // Without a diameter, the listed holes must share one size for one drill.
    let e = run(&mut plate(), "model-holes", json!({"body": "Body1", "at": "50, 30; -50, 30"})).unwrap_err();
    assert_eq!(e.field, "diameter");
    assert!(e.reason.contains("Ø6") && e.reason.contains("Ø8"), "{}", e.reason);
    // Two Ø8 positions share their size, so the diameter is not needed.
    let inferred = run(&mut plate(), "model-holes", json!({"body": "Body1", "at": "50, 30; 50, -30"})).unwrap();
    assert_eq!(inferred["holes"].as_array().unwrap().len(), 2);
}

#[test]
fn bad_positions_name_the_field() {
    for at in ["50", "50, 30, 1", "50, NaN", "50, 30; x"] {
        let e = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 8, "at": at})).unwrap_err();
        assert_eq!(e.field, "at", "{at}");
    }
    let many = (0..501).map(|i| format!("{i}, 0")).collect::<Vec<_>>().join("; ");
    let e = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 8, "at": many})).unwrap_err();
    assert_eq!(e.field, "at");
}

#[test]
fn the_same_positions_plan_the_same_program_twice() {
    fn planned(params: &Value) -> String {
        let input: HolesInput = serde_json::from_value(params.clone()).unwrap();
        serde_json::to_string(&crate::post_planned(holes_plan(&mut plate(), input).unwrap()).unwrap()).unwrap()
    }
    let params = json!({"body": "Body1", "diameter": 8, "at": "50, 30; 50, -30"});
    assert_eq!(planned(&params), planned(&params));
    assert_eq!(planned(&params), serde_json::to_string(&run(&mut plate(), "model-holes", params).unwrap()).unwrap());
}

// ---------------------------------------------------------------------------------------------
// Sketches

fn line(id: &str, a: [f64; 2], b: [f64; 2]) -> Value {
    json!({"id": id, "type": "line", "construction": false, "start": "p", "end": "q", "start_at": a, "end_at": b})
}

fn arc(id: &str, c: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Value {
    json!({"id": id, "type": "arc", "construction": false, "center": "c", "start": "p", "end": "q", "center_at": c, "start_at": a, "end_at": b, "radius": 5.0})
}

fn sketch(plane: Value, curves: Vec<Value>, profiles: Value) -> Recorded {
    let reply = json!({"id": 10, "name": "S", "status": "solved", "dof": 0, "plane": plane, "curves": curves, "profiles": profiles, "points": []});
    // The plate with its boss stands up to Z 25 under the sketch.
    let bodies = json!({"bodies": [{"name": "Body1", "bbox": {"min": [-60, -40, 0], "max": [60, 40, 25]}}]});
    Recorded { replies: BTreeMap::from([("sketch.inspect".to_owned(), reply), ("document.inspect".to_owned(), bodies)]), calls: Vec::new() }
}

/// The plate's `CAM_Absatz` sketch: a 134 × 94 rectangle round a Ø30 circle at Z 10. One side is
/// listed backwards, as a profile may.
fn absatz() -> Recorded {
    let plane = json!({"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let curves = vec![
        line("l1", [-67.0, -47.0], [67.0, -47.0]),
        line("l2", [67.0, 47.0], [67.0, -47.0]),
        line("l3", [67.0, 47.0], [-67.0, 47.0]),
        line("l4", [-67.0, 47.0], [-67.0, -47.0]),
        json!({"id": "c1", "type": "circle", "construction": false, "center": "c", "center_at": [0, 0], "radius": 15.0}),
    ];
    let profiles = json!([
        {"index": 0, "area_mm2": 1.0, "curves": ["l1", "l2", "l3", "l4"], "holes": [["c1"]]},
        {"index": 1, "area_mm2": 1.0, "curves": ["c1"], "holes": []},
    ]);
    sketch(plane, curves, profiles)
}

/// A slot 20 long and 10 wide from two lines and two half circles, on `plane`.
fn slot(plane: Value) -> Recorded {
    let curves = vec![
        line("l1", [0.0, 0.0], [20.0, 0.0]),
        arc("a1", [20.0, 5.0], [20.0, 0.0], [20.0, 10.0]),
        line("l2", [20.0, 10.0], [0.0, 10.0]),
        arc("a2", [0.0, 5.0], [0.0, 10.0], [0.0, 0.0]),
    ];
    sketch(plane, curves, json!([{"index": 0, "area_mm2": 1.0, "curves": ["l1", "a1", "l2", "a2"], "holes": []}]))
}

fn dist_to_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
}

#[test]
fn a_circle_profile_is_pocketed_from_the_sketch_plane() {
    let out = run(&mut absatz(), "sketch-pocket", json!({"sketch": "CAM_Absatz", "profiles": "1", "depth": 2, "tool_diameter": 6})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("Z8"), "2 mm below the sketch at Z 10: {g}");
    let ends = feed_ends(&g);
    assert!(!ends.is_empty());
    for (x, y) in ends {
        assert!((x * x + y * y).sqrt() <= 12.0 + 1e-6, "the Ø6 tool stays 3 mm inside the Ø30 circle: {x} {y}");
    }
    assert_eq!(out["profiles"], json!([1]));
}

#[test]
fn the_tool_travels_above_every_body_not_just_the_sketch() {
    // The pocket round the boss is cut from Z 10, but the boss stands to Z 25.
    let g = gcode(&run(&mut absatz(), "sketch-pocket", json!({"sketch": "CAM_Absatz", "profiles": "0", "depth": 5, "tool_diameter": 10})).unwrap());
    assert!(g.contains("G0 Z35") && !g.contains("G0 Z20"), "{g}");
    // A clamp 40 high next to the plate: the drill travels over it too.
    let mut host = plate();
    host.replies.get_mut("document.inspect").unwrap()["bodies"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "Clamp", "bbox": {"min": [70, 0, 0], "max": [90, 20, 40]}}));
    let g = gcode(&run(&mut host, "model-holes", json!({"body": "Body1", "diameter": 6})).unwrap());
    assert!(g.contains("G0 Z50") && !g.contains("G0 Z35"), "{g}");
    // A body without a bounding box: FCam can't tell how high to travel, so it stops.
    let mut host = absatz();
    host.replies.insert("document.inspect".into(), json!({"bodies": [{"name": "Mesh"}]}));
    let e = run(&mut host, "sketch-pocket", json!({"sketch": "S", "depth": 1, "tool_diameter": 4})).unwrap_err();
    assert_eq!(e.command.as_deref(), Some("document.inspect"));
}

#[test]
fn a_profile_with_a_hole_is_contoured_outside() {
    let out = run(&mut absatz(), "sketch-contour", json!({"sketch": "CAM_Absatz", "profiles": "0", "depth": 3, "tool_diameter": 6})).unwrap();
    let ends = feed_ends(&gcode(&out));
    let min_x = ends.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
    assert!((min_x + 70.0).abs() < 1e-6, "outside the rectangle from x -67 with a Ø6 tool: {min_x}");
    assert!(gcode(&out).contains("Z7"));
}

#[test]
fn a_grouped_sketch_entry_takes_either_kind_and_ignores_the_other_kinds_field() {
    let params = json!({"sketch": "CAM_Absatz", "profiles": "0", "depth": 3, "tool_diameter": 6});
    // Without `kind` it is a contour, exactly the program `sketch-contour` posts; the dialog's
    // stepover default is ignored instead of refused.
    let mut contour = params.clone();
    contour["stepover"] = json!(7);
    let grouped = run(&mut absatz(), "sketch", contour).unwrap();
    assert_eq!(gcode(&grouped), gcode(&run(&mut absatz(), "sketch-contour", params.clone()).unwrap()));
    // Kind pocket, with the dialog's side default sent, is the program `sketch-pocket` posts.
    let mut pocket = params.clone();
    pocket["kind"] = json!("pocket");
    pocket["side"] = json!("outside");
    let grouped = run(&mut absatz(), "sketch", pocket).unwrap();
    assert_eq!(gcode(&grouped), gcode(&run(&mut absatz(), "sketch-pocket", params.clone()).unwrap()));
    assert_eq!(grouped["profiles"], json!([0]));
    // The old names still refuse the other kind's field, as they always did.
    let e = run(&mut absatz(), "sketch-contour", json!({"sketch": "S", "stepover": 7, "depth": 1, "tool_diameter": 4})).unwrap_err();
    assert_eq!(e.field, "stepover");
}

#[test]
fn arcs_join_into_a_slot_and_a_mirrored_sketch_is_mirrored() {
    for (plane, y) in [
        (json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}), 5.0),
        // Seen from below: the sketch's +Y is the model's −Y.
        (json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, -1, 0]}), -5.0),
    ] {
        let out = run(&mut slot(plane), "sketch-pocket", json!({"sketch": "S", "depth": 1, "tool_diameter": 4})).unwrap();
        let ends = feed_ends(&gcode(&out));
        assert!(!ends.is_empty());
        for p in ends {
            assert!(dist_to_segment(p, (0.0, y), (20.0, y)) <= 3.0 + 1e-6, "the Ø4 tool stays inside the slot round y {y}: {p:?}");
        }
    }
}

#[test]
fn sketches_fcam_cannot_cut_are_refused() {
    let tilted = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    let e = run(&mut slot(tilted), "sketch-pocket", json!({"sketch": "S", "depth": 1, "tool_diameter": 4})).unwrap_err();
    assert!(e.field == "sketch" && e.reason.contains("does not lie flat"), "{e:?}");
    let mut host = absatz();
    host.replies.get_mut("sketch.inspect").unwrap()["curves"][4] = json!({"id": "c1", "type": "spline", "points": []});
    let e = run(&mut host, "sketch-pocket", json!({"sketch": "S", "profiles": "1", "depth": 1, "tool_diameter": 4})).unwrap_err();
    assert!(e.reason.contains("curve `c1` is a spline"), "{e:?}");
    let e = run(&mut absatz(), "sketch-pocket", json!({"sketch": "S", "profiles": "0, 5", "depth": 1, "tool_diameter": 4})).unwrap_err();
    assert_eq!(e.field, "profiles");
    let e = run(&mut absatz(), "sketch-pocket", json!({"sketch": "S", "side": "inside", "depth": 1, "tool_diameter": 4})).unwrap_err();
    assert_eq!(e.field, "side");
    let mut gap = slot(json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}));
    gap.replies.get_mut("sketch.inspect").unwrap()["curves"][2] = line("l2", [20.0, 10.0], [1.0, 10.0]);
    let e = run(&mut gap, "sketch-pocket", json!({"sketch": "S", "depth": 1, "tool_diameter": 4})).unwrap_err();
    assert!(e.reason.contains("do not join end to end"), "{e:?}");
}

#[test]
fn the_sketch_plan_posts_to_the_same_result_as_the_entry() {
    for params in [
        json!({"sketch": "CAM_Absatz", "profiles": "1", "depth": 2, "tool_diameter": 6}),
        json!({"sketch": "CAM_Absatz", "kind": "pocket", "depth": 5, "tool_diameter": 10}),
    ] {
        let entry = run(&mut absatz(), "sketch", params.clone()).unwrap();
        let input: crate::model::SketchInput = crate::flat_input(params, crate::model::SKETCH_KEYS).unwrap();
        let planned = crate::model::sketch_plan(&mut absatz(), input, None).unwrap();
        let posted = crate::post_planned(planned).unwrap();
        assert_eq!(serde_json::to_string(&posted).unwrap(), serde_json::to_string(&entry).unwrap());
    }
}

#[test]
fn a_jobs_drill_picks_the_hole_size_may_predrill_smaller_but_never_larger() {
    // The job's tool comes in as `tool_diameter` (it used to be refused as an unknown field).
    let out = run(&mut plate(), "model-holes", json!({"body": "Body1", "tool_diameter": 6})).unwrap();
    let full = gcode(&out);
    assert!(full.contains("T1 D6 drill") && out.get("warnings").is_none() && out.get("predrill").is_none(), "{full}");
    // The Ø6 through holes end 1 mm below the wall plus the Ø6 point (118°: 3 / tan 59° = 1.8025).
    assert!(full.contains("G1 Z-2.8026"), "{full}");
    // A Ø5 drill pre-drills the Ø6 holes: allowed, with a warning, named so in the program, and
    // only as deep as its own, shorter point needs (2.5 / tan 59° = 1.5021): Z −2.5022, not −2.8026.
    let pre = run(&mut plate(), "model-holes", json!({"body": "Body1", "diameter": 6, "tool_diameter": 5})).unwrap();
    let g = gcode(&pre);
    assert_eq!(pre["predrill"], true);
    assert!(pre["warnings"][0].as_str().unwrap().starts_with("Vorbohren: T1 Ø5 ist kleiner als die Bohrungen Ø6"), "{pre}");
    assert!(g.contains("(Body1 predrill D5 for holes D6)") && g.contains("T1 D5 drill"), "{g}");
    assert!(g.contains("G1 Z-2.5022") && !g.contains("Z-2.8026"), "{g}");
    assert_eq!(feed_xy(&g), feed_xy(&full), "the same holes");
    // A larger drill would cut them oversize: refused, as are a size no hole has and no size.
    let refused = |p: Value| run(&mut plate(), "model-holes", p).unwrap_err();
    let e = refused(json!({"body": "Body1", "diameter": 6, "tool_diameter": 6.5}));
    assert_eq!(e.field, "tool_diameter");
    assert!(e.reason.contains("larger than the Ø6 holes"), "{}", e.reason);
    assert_eq!(refused(json!({"body": "Body1", "tool_diameter": 7.5})).field, "tool_diameter");
    assert_eq!(refused(json!({"body": "Body1", "tool_diameter": 0})).field, "tool_diameter");
}

/// The X and Y words of a program's lines, in order.
fn feed_xy(g: &str) -> Vec<String> {
    g.lines().flat_map(|l| l.split_whitespace().filter(|w| w.starts_with('X') || w.starts_with('Y')).map(str::to_owned).collect::<Vec<_>>()).collect()
}

// ---------------------------------------------------------------------------------------------
// Contour and pocket options: climb, stock to leave, ramp, lead arcs, tabs

/// A sketch of a 40 × 30 rectangle at Z 10, the same shape the model-edges tests machine.
fn rect40() -> Recorded {
    let plane = json!({"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let curves = vec![
        line("l1", [0.0, 0.0], [40.0, 0.0]),
        line("l2", [40.0, 0.0], [40.0, 30.0]),
        line("l3", [40.0, 30.0], [0.0, 30.0]),
        line("l4", [0.0, 30.0], [0.0, 0.0]),
    ];
    sketch(plane, curves, json!([{"index": 0, "area_mm2": 1200.0, "curves": ["l1", "l2", "l3", "l4"], "holes": []}]))
}

/// The feed moves that also change Z: (horizontal length, dz).
fn ramp_moves(gcode: &str) -> Vec<(f64, f64)> {
    let (mut x, mut y, mut z, mut feeding) = (0.0, 0.0, 0.0, false);
    let mut out = Vec::new();
    for line in gcode.lines() {
        let line = line.split(['(', ';']).next().unwrap_or("");
        match word(line, 'G').map(|g| g as i64) {
            Some(0) => feeding = false,
            Some(1..=3) => feeding = true,
            _ => {}
        }
        let (nx, ny, nz) = (word(line, 'X'), word(line, 'Y'), word(line, 'Z'));
        let (px, py, pz) = (x, y, z);
        x = nx.unwrap_or(x);
        y = ny.unwrap_or(y);
        z = nz.unwrap_or(z);
        if feeding && nz.is_some() {
            let horiz = ((x - px).powi(2) + (y - py).powi(2)).sqrt();
            if horiz > 0.01 {
                out.push((horiz, z - pz));
            }
        }
    }
    out
}

/// The signed area of the polygon through `ends`.
fn signed_area(ends: &[(f64, f64)]) -> f64 {
    ends.windows(2).map(|w| w[0].0 * w[1].1 - w[1].0 * w[0].1).sum::<f64>() / 2.0
}

#[test]
fn stock_to_leave_moves_the_contour_off_the_wall() {
    let out = run(&mut rect40(), "sketch", json!({"sketch": "S", "depth": 3, "tool_diameter": 6, "stock_to_leave": 0.5})).unwrap();
    let ends = feed_ends(&gcode(&out));
    let min_x = ends.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
    let max_x = ends.iter().map(|e| e.0).fold(f64::NEG_INFINITY, f64::max);
    let min_y = ends.iter().map(|e| e.1).fold(f64::INFINITY, f64::min);
    let max_y = ends.iter().map(|e| e.1).fold(f64::NEG_INFINITY, f64::max);
    // Tool radius 3 plus 0.5 mm stock: the corners lie 3.5 mm off the 40 × 30 profile.
    assert!(
        (min_x + 3.5).abs() < 1e-9 && (max_x - 43.5).abs() < 1e-9 && (min_y + 3.5).abs() < 1e-9 && (max_y - 33.5).abs() < 1e-9,
        "{min_x} {max_x} {min_y} {max_y}"
    );
}

#[test]
fn a_lead_radius_puts_an_arc_onto_the_contour_and_still_reads_back() {
    let out = run(&mut rect40(), "sketch", json!({"sketch": "S", "depth": 3, "tool_diameter": 6, "lead_radius": 3})).unwrap();
    let g = gcode(&out);
    assert_eq!(out["readback"]["within"], true, "{g}");
    // The first feed move with X or Y is the lead-in arc of radius 3.
    let first = g
        .lines()
        .map(|l| l.split(['(', ';']).next().unwrap_or(""))
        .find(|l| matches!(word(l, 'G').map(|v| v as i64), Some(1..=3)) && (word(l, 'X').is_some() || word(l, 'Y').is_some()))
        .unwrap();
    assert!((first.contains("G2") || first.contains("G3")) && (first.contains('I') || first.contains('J')), "the lead arc: {first}");
}

/// The feed moves at modal height `z` (within 1e-3) that also move in X or Y.
fn feed_at_z(gcode: &str, z: f64) -> usize {
    let (mut x, mut y, mut zz, mut feeding) = (0.0, 0.0, 0.0, false);
    let mut n = 0;
    for line in gcode.lines() {
        let line = line.split(['(', ';']).next().unwrap_or("");
        match word(line, 'G').map(|g| g as i64) {
            Some(0) => feeding = false,
            Some(1..=3) => feeding = true,
            _ => {}
        }
        let (nx, ny, nz) = (word(line, 'X'), word(line, 'Y'), word(line, 'Z'));
        x = nx.unwrap_or(x);
        y = ny.unwrap_or(y);
        zz = nz.unwrap_or(zz);
        if feeding && (nx.is_some() || ny.is_some()) && (zz - z).abs() < 1e-3 {
            n += 1;
        }
    }
    n
}

#[test]
fn a_ramp_descends_along_the_loop_no_steeper_than_the_angle() {
    let out = run(&mut rect40(), "sketch", json!({"sketch": "S", "depth": 2, "stepdown": 2, "tool_diameter": 6, "ramp_angle": 5})).unwrap();
    let ramps = ramp_moves(&gcode(&out));
    let dz: f64 = ramps.iter().map(|r| r.1).sum();
    let along: f64 = ramps.iter().map(|r| r.0).sum();
    assert!((dz + 2.0).abs() < 1e-6, "the ramp descends the 2 mm stepdown: {ramps:?}");
    // The offset loop is the 140 mm profile with corners rounded at the tool radius 3, so about
    // 140 + 2π·3 = 158.85 mm; 2 mm over one full lap is 0.73°, within the 5° asked for, so the
    // ramp spans the whole lap rather than plunging.
    let lap = 140.0 + 2.0 * std::f64::consts::PI * 3.0;
    assert!((along - lap).abs() < 2.0, "one lap of about {lap} mm: {along}");
    for (h, d) in &ramps {
        assert!(d.abs() / h <= 5f64.to_radians().tan() + 1e-9, "no steeper than 5°: {h} {d}");
    }
    // Without a ramp angle the same cut plunges straight down: no feed move with X/Y and Z.
    let plain = run(&mut rect40(), "sketch", json!({"sketch": "S", "depth": 2, "stepdown": 2, "tool_diameter": 6})).unwrap();
    assert!(ramp_moves(&gcode(&plain)).is_empty());
}

#[test]
fn tabs_lift_over_four_stretches_and_an_inside_contour_refuses_them() {
    let out = run(&mut rect40(), "sketch", json!({"sketch": "S", "depth": 5, "tool_diameter": 6, "tabs": 4})).unwrap();
    let g = gcode(&out);
    // One pass to Z 5; the tabs keep the default height of a third of the depth, so the tool
    // crosses each of the four tabs at Z 5 + 5/3 = 6.6667.
    assert_eq!(feed_at_z(&g, 6.6667), 4, "{g}");
    let e = run(&mut rect40(), "sketch", json!({"sketch": "S", "depth": 5, "tool_diameter": 6, "side": "inside", "tabs": 2})).unwrap_err();
    assert_eq!(e.field, "tabs");
    assert!(e.reason.contains("Außenkontur"), "{e:?}");
}

#[test]
fn climb_false_reverses_the_direction_of_travel() {
    let a = feed_ends(&gcode(&run(&mut rect40(), "sketch", json!({"sketch": "S", "depth": 3, "tool_diameter": 6})).unwrap()));
    let b = feed_ends(&gcode(&run(&mut rect40(), "sketch", json!({"sketch": "S", "depth": 3, "tool_diameter": 6, "climb": false})).unwrap()));
    assert!(!a.is_empty() && a.len() == b.len(), "{} vs {}", a.len(), b.len());
    assert!(signed_area(&a) * signed_area(&b) < 0.0, "{} vs {}", signed_area(&a), signed_area(&b));
}

#[test]
fn the_option_defaults_keep_the_program_byte_for_byte() {
    for mut p in [json!({"sketch": "S", "depth": 3, "tool_diameter": 6}), json!({"sketch": "S", "kind": "pocket", "depth": 3, "tool_diameter": 6})] {
        let plain = gcode(&run(&mut rect40(), "sketch", p.clone()).unwrap());
        p.as_object_mut()
            .unwrap()
            .extend(json!({"climb": true, "stock_to_leave": 0, "ramp_angle": 0, "lead_radius": 0, "tabs": 0}).as_object().unwrap().clone());
        let with_defaults = gcode(&run(&mut rect40(), "sketch", p).unwrap());
        assert_eq!(plain, with_defaults);
    }
}

#[test]
fn hostile_option_values_are_refused_with_their_field_name() {
    let field = |extra: Value| {
        let mut p = json!({"sketch": "S", "depth": 5, "tool_diameter": 6});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(&mut rect40(), "sketch", p).unwrap_err().field
    };
    assert_eq!(field(json!({"ramp_angle": 46})), "ramp_angle");
    assert_eq!(field(json!({"ramp_angle": -1})), "ramp_angle");
    assert_eq!(field(json!({"stock_to_leave": -0.5})), "stock_to_leave");
    assert_eq!(field(json!({"lead_radius": -3})), "lead_radius");
    assert_eq!(field(json!({"tabs": 33})), "tabs");
    assert_eq!(field(json!({"tabs": 4, "tab_height": 6})), "tab_height");
    assert_eq!(field(json!({"tabs": 4, "tab_width": 0})), "tab_width");
    assert_eq!(field(json!({"kind": "pocket", "tabs": 2})), "tabs");
    assert_eq!(field(json!({"kind": "pocket", "lead_radius": 3})), "lead_radius");
    // Stock that leaves the tool no room names `stock_to_leave`, not the toolpath.
    let e =
        run(&mut rect40(), "sketch", json!({"sketch": "S", "depth": 3, "tool_diameter": 6, "side": "inside", "stock_to_leave": 100})).unwrap_err();
    assert_eq!(e.field, "stock_to_leave");
    assert!(e.reason.contains("Aufmaß"), "{e:?}");
}

/// A 60 × 40 × 10 plate as SolidCraft 0.45 gives it with holes that are not hole features: a Ø8
/// circle cut through at (15, 20), a Ø6 cylinder cut on the corner (a quarter notch, in two faces),
/// a Ø4 hole whose wall the kernel split in two halves at (30, 30), and a Ø10 boss at (40, 20)
/// standing 10 high on the top.
fn cut_plate() -> Recorded {
    let face = |name: &str, normal: [f64; 3], point: [f64; 3]| json!({"index": 0, "name": name, "exact": true, "area": 1.0, "centroid": point, "plane_normal": normal, "point": point});
    let wall = |name: &str, at: [f64; 2], radius: f64| {
        json!({"index": 0, "name": name, "exact": true, "area": 1.0, "centroid": [at[0], at[1], 5.0], "plane_normal": null,
               "point": [at[0] + radius, at[1], 5.0], "cylinder": {"origin": [at[0], at[1], 0.0], "axis": [0.0, 0.0, 1.0], "radius": radius}})
    };
    let edge = |name: &str, mid: [f64; 3], length: f64| json!({"index": 0, "name": name, "start": mid, "end": mid, "mid": mid, "length": length});
    let faces = vec![
        face("F1:+z", [0.0, 0.0, 1.0], [47.5, 20.0, 10.0]),
        face("F1:-z", [0.0, 0.0, -1.0], [47.5, 20.0, 0.0]),
        face("F1:-x", [-1.0, 0.0, 0.0], [0.0, 35.6, 5.2]),
        face("F1:-y", [0.0, -1.0, 0.0], [55.4, 0.0, 4.9]),
        wall("F3:side:c1", [15.0, 20.0], 4.0),
        wall("F4:side#[F1:-y]", [0.0, 0.0], 3.0),
        wall("F4:side#[F1:-x]", [0.0, 0.0], 3.0),
        wall("F6:side#a", [30.0, 30.0], 2.0),
        wall("F6:side#b", [30.0, 30.0], 2.0),
        wall("F5:side:c1", [40.0, 20.0], 5.0),
        face("F5:top", [0.0, 0.0, 1.0], [41.0, 21.0, 20.0]),
    ];
    // Rim lengths as SolidCraft 0.45 measures them, along chords: 24.971 for the Ø8 rim (8π = 25.133).
    let pi = std::f64::consts::PI;
    let edges = vec![
        edge("F1:+z|F3:side:c1", [11.0, 20.0, 10.0], 24.97078788559967),
        edge("F1:-z|F3:side:c1", [11.0, 20.0, 0.0], 24.97078788559967),
        edge("F3:side:c1", [19.0, 20.0, 5.0], 10.0),
        edge("F1:+z|F4:side#[F1:-y]", [2.73, 0.86, 10.0], 1.8106),
        edge("F1:-z|F4:side#[F1:-y]", [2.73, 0.86, 0.0], 1.8106),
        edge("F1:+z|F4:side#[F1:-x]", [1.38, 2.65, 10.0], 2.8456),
        edge("F1:-z|F4:side#[F1:-x]", [1.38, 2.65, 0.0], 2.8456),
        edge("F1:+z|F6:side#a", [30.0, 32.0, 10.0], 2.0 * pi * 0.99),
        edge("F1:-z|F6:side#a", [30.0, 32.0, 0.0], 2.0 * pi),
        edge("F1:+z|F6:side#b", [30.0, 28.0, 10.0], 2.0 * pi * 0.99),
        edge("F1:-z|F6:side#b", [30.0, 28.0, 0.0], 2.0 * pi),
        edge("F1:+z|F5:side:c1", [35.0, 20.0, 10.0], 10.0 * pi),
        edge("F5:side:c1|F5:top", [35.0, 20.0, 20.0], 10.0 * pi),
    ];
    let replies = BTreeMap::from([
        ("model.faces".to_owned(), json!({"body": "Body1", "faces": faces})),
        ("model.edges".to_owned(), json!({"body": "Body1", "edges": edges})),
        ("document.inspect".to_owned(), json!({"bodies": [{"name": "Body1", "bbox": {"min": [0, 0, 0], "max": [60, 40, 20]}}]})),
    ]);
    Recorded { replies, calls: Vec::new() }
}

#[test]
fn a_cut_round_hole_is_drilled_and_a_notch_or_a_boss_is_not() {
    // Two holes, one of them in two halves; the quarter notch and the boss are no holes.
    let e = run(&mut cut_plate(), "model-holes", json!({"body": "Body1"})).unwrap_err();
    assert_eq!(e.field, "diameter");
    assert!(e.reason.contains("Ø4 (1), Ø8 (1)"), "{}", e.reason);
    let out = run(&mut cut_plate(), "model-holes", json!({"body": "Body1", "diameter": 8})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("X15 Y20"), "{g}");
    assert_eq!(out["holes"].as_array().unwrap().len(), 1);
    assert_eq!(out["holes"][0]["through"], true);
    assert_eq!(out["skipped"], json!([]), "a fillet, a notch or a boss is left out without a note");
    for d in [6, 10] {
        let e = run(&mut cut_plate(), "model-holes", json!({"body": "Body1", "diameter": d})).unwrap_err();
        assert!(e.reason.contains(&format!("no Ø{d} hole")), "{e:?}");
    }
}

#[test]
fn a_bottom_picked_on_the_model_sets_the_depth_below_the_sketch_plane() {
    // The sketch lies at Z10: a floor face picked at Z4 cuts 6 mm deep, the program of depth 6.
    let profile = json!({"sketch": "CAM_Absatz", "profiles": "0", "tool_diameter": 6});
    let with = |extra: Value| {
        let mut p = profile.clone();
        for (k, v) in extra.as_object().unwrap() {
            p[k.as_str()] = v.clone();
        }
        p
    };
    let typed = gcode(&run(&mut absatz(), "sketch", with(json!({"depth": 6}))).unwrap());
    assert!(typed.contains("Z4"), "{typed}");
    let mut host = absatz();
    host.replies
        .insert("model.faces".into(), json!({"faces": [{"index": 3, "name": "Pocket1.floor", "plane_normal": [0, 0, 1], "point": [0, 0, 4]}]}));
    let picked = run(&mut host, "sketch", with(json!({"depth_at": [{"type": "face", "body": "Body1", "index": 3}]}))).unwrap();
    assert_eq!(gcode(&picked), typed);
    // The pick wins over a typed depth ("statt Tiefe").
    let mut host = absatz();
    host.replies
        .insert("model.faces".into(), json!({"faces": [{"index": 3, "name": "Pocket1.floor", "plane_normal": [0, 0, 1], "point": [0, 0, 4]}]}));
    let both = run(&mut host, "sketch", with(json!({"depth": 2, "depth_at": [{"type": "face", "body": "Body1", "index": 3}]}))).unwrap();
    assert_eq!(gcode(&both), typed);
    // A job keeps the bottom as `bottom_z` and plans it again without the pick.
    assert_eq!(gcode(&run(&mut absatz(), "sketch", with(json!({"bottom_z": 4}))).unwrap()), typed);
    // A bottom on the sketch plane itself, the top left empty: the plane is the floor (the base
    // of a boss), cut from the design's highest point, Z 25, down to it: the program of top 25,
    // depth 15. Up to 0.43.1 this was refused, so every new operation needed "Oberkante bei".
    let floor = gcode(&run(&mut absatz(), "sketch", with(json!({"bottom_z": 10}))).unwrap());
    assert_eq!(floor, gcode(&run(&mut absatz(), "sketch", with(json!({"top": 25, "depth": 15}))).unwrap()));
    assert!(floor.contains("Z10") && !floor.contains("Z9."), "down to the plane, no deeper: {floor}");
    // A bottom above the top is refused on the field it was picked in; no depth at all on `depth`.
    let e = run(&mut absatz(), "sketch", with(json!({"bottom_z": 12}))).unwrap_err();
    assert_eq!(e.field, "depth_at");
    // It names both heights, and that the top was left empty (the sketch plane's Z 10 holds).
    assert!(e.reason.contains("Tiefe Z 12 liegt nicht unter der vorgegebenen Oberkante Z 10 („Oberkante bei“ ist leer)"), "{}", e.reason);
    // A typed top on the plane still refuses a bottom there: the top was given.
    let e = run(&mut absatz(), "sketch", with(json!({"bottom_z": 10, "top": 10}))).unwrap_err();
    assert!(e.reason.contains("Tiefe Z 10 liegt nicht unter der Oberkante Z 10;"), "{}", e.reason);
    assert_eq!(run(&mut absatz(), "sketch", profile.clone()).unwrap_err().field, "depth");
}

// ---------------------------------------------------------------------------------------------
// Chosen curves: completed, open and closed (FCam 0.38)

fn curves(extra: Value) -> Value {
    let mut params = json!({"sketch": "CAM_Absatz", "depth": 3, "tool_diameter": 6});
    for (k, v) in extra.as_object().unwrap() {
        params[k] = v.clone();
    }
    params
}

#[test]
fn one_picked_curve_stands_for_its_whole_closed_contour() {
    let picked = run(&mut absatz(), "sketch", curves(json!({"curves": "l2"}))).unwrap();
    let profile = run(&mut absatz(), "sketch", curves(json!({"profiles": "0"}))).unwrap();
    assert_eq!(gcode(&picked), gcode(&profile), "the rectangle's four sides are its profile 0, island and all");
    let mut used: Vec<&str> = picked["curves"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
    used.sort_unstable();
    assert_eq!(used, ["l1", "l2", "l3", "l4"]);
}

#[test]
fn an_open_chain_is_cut_on_the_side_it_names() {
    // l1 runs east along y −47, then l2 north up x 67: left of that way is inside the rectangle.
    let left = feed_ends(&gcode(&run(&mut absatz(), "sketch", curves(json!({"curves": "l1, l2", "complete": false}))).unwrap()));
    assert!(left.iter().any(|(_, y)| (y + 44.0).abs() < 1e-6), "the Ø6 tool 3 mm inside, at y −44: {left:?}");
    assert!(!left.iter().any(|(_, y)| (y + 50.0).abs() < 1e-6), "{left:?}");
    let right = run(&mut absatz(), "sketch", curves(json!({"curves": "l1, l2", "complete": false, "open_side": "right"}))).unwrap();
    assert_eq!(right["open"], 1);
    let right = feed_ends(&gcode(&right));
    assert!(right.iter().any(|(_, y)| (y + 50.0).abs() < 1e-6), "3 mm outside, at y −50: {right:?}");
    // Without climb the left side is cut the other way round, on the same side.
    let conventional =
        feed_ends(&gcode(&run(&mut absatz(), "sketch", curves(json!({"curves": "l1, l2", "complete": false, "climb": false}))).unwrap()));
    assert!(conventional.iter().any(|(_, y)| (y + 44.0).abs() < 1e-6), "{conventional:?}");
}

#[test]
fn an_open_chain_of_a_sketch_starts_where_picked() {
    // l1 runs east along y −47, l2 is drawn down x 67 from y 47: joined, the chain runs from
    // (−67, −47) to (67, 47). Started near (67, 47), the cut runs back: down x 67, then west.
    let from_top = |extra: Value| {
        let mut params = curves(json!({"curves": "l1, l2", "complete": false, "start_x": 67.0, "start_y": 46.0}));
        for (k, v) in extra.as_object().unwrap() {
            params[k] = v.clone();
        }
        run(&mut absatz(), "sketch", params).unwrap()
    };
    // Right of that way is inside the rectangle: x 64, then y −44; conventional, whatever "Gleichlauf".
    for climb in [true, false] {
        let right = from_top(json!({"open_side": "right", "climb": climb}));
        assert_eq!((right["open_side"].as_str(), right["climb"].as_bool()), (Some("right"), Some(false)));
        let ends = feed_ends(&gcode(&right));
        assert_eq!(ends.first().copied(), Some((64.0, -44.0)), "{ends:?}");
        assert!(ends.iter().all(|(x, y)| *x <= 64.0 + 1e-6 && *y >= -44.0 - 1e-6), "{ends:?}");
    }
    // `auto` on a sketch is left (no material to go by): outside, x 70, climb.
    let auto = from_top(json!({"open_side": "auto"}));
    assert_eq!((auto["open_side"].as_str(), auto["climb"].as_bool()), (Some("left"), Some(true)));
    assert_eq!(feed_ends(&gcode(&auto)).first().copied(), Some((70.0, -47.0)));
}

#[test]
fn an_open_chain_is_no_pocket_unless_it_is_closed_by_a_line() {
    let open = curves(json!({"curves": "l1, l2", "complete": false, "kind": "pocket"}));
    assert_eq!(run(&mut absatz(), "sketch", open.clone()).unwrap_err().field, "close_open");
    let mut closed = open;
    closed["close_open"] = json!(true);
    let ends = feed_ends(&gcode(&run(&mut absatz(), "sketch", closed).unwrap()));
    // The triangle under the diagonal from (−67, −47) to (67, 47): every cut stays below it.
    assert!(!ends.is_empty());
    assert!(ends.iter().all(|(x, y)| *y <= 47.0 / 67.0 * x + 1e-6), "{ends:?}");
    // On whole profiles there is nothing to close.
    assert_eq!(run(&mut absatz(), "sketch", curves(json!({"profiles": "0", "close_open": true}))).unwrap_err().field, "close_open");
}

#[test]
fn open_and_closed_chains_are_two_operations_and_an_island_stays_an_island() {
    let e = run(&mut absatz(), "sketch", curves(json!({"curves": "l1, c1", "complete": false}))).unwrap_err();
    assert_eq!(e.field, "curves");
    assert!(e.reason.contains("geschlossene und offene"), "{}", e.reason);
    // The rectangle and its circle picked together: the rectangle's pocket round the circle.
    let ends = feed_ends(&gcode(&run(&mut absatz(), "sketch", curves(json!({"curves": "l1, c1", "kind": "pocket"}))).unwrap()));
    assert!(!ends.is_empty());
    assert!(ends.iter().all(|(x, y)| (x * x + y * y).sqrt() >= 18.0 - 1e-6), "the Ø6 tool keeps 3 mm off the Ø30 island: {ends:?}");
    assert_eq!(run(&mut absatz(), "sketch", curves(json!({"curves": "x9"}))).unwrap_err().field, "curves");
}

/// "Bohrungen überfräsen" drops only the inner circles that are bores of the model reaching from
/// at most the pocket's bottom up: a boss, a circle with no bore, a square, a blind hole ending
/// above the pocket's floor and a hole opening below it stay islands.
#[test]
fn only_inner_circles_over_a_bore_down_to_the_pocket_floor_are_cleared() {
    use solidcore_record::{Loop2, Region2, Seg2, Vec2};
    let circle =
        |x: f64, y: f64, r: f64| Loop2 { segs: vec![Seg2::Arc { center: Vec2::new(x, y), radius: r, start: 0.0, sweep: -std::f64::consts::TAU }] };
    let square = |x: f64, y: f64, h: f64| Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(x - h, y - h), b: Vec2::new(x - h, y + h) },
            Seg2::Line { a: Vec2::new(x - h, y + h), b: Vec2::new(x + h, y + h) },
            Seg2::Line { a: Vec2::new(x + h, y + h), b: Vec2::new(x + h, y - h) },
            Seg2::Line { a: Vec2::new(x + h, y - h), b: Vec2::new(x - h, y - h) },
        ],
    };
    let outer = Loop2 {
        segs: square(0.0, 0.0, 58.0)
            .segs
            .iter()
            .rev()
            .map(|s| match *s {
                Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
                s => s,
            })
            .collect(),
    };
    let holes = vec![
        circle(-50.0, 30.0, 3.0),  // the Ø6 through hole: cleared
        circle(0.0, 0.0, 15.0),    // the Ø30 boss: no bore, an island
        circle(20.0, 20.0, 2.5),   // the blind Ø5 hole, floor at Z 4
        circle(35.0, -10.0, 3.0),  // a circle with no bore under it
        square(-20.0, -20.0, 3.0), // not round
        circle(-35.0, 0.0, 6.0),   // the Ø12 through hole, opening at Z 10
    ];
    let plan = |bottom: f64, zero: [f64; 3]| {
        let mut map = serde_json::Map::new();
        map.insert("regions".into(), serde_json::to_value(vec![Region2 { outer: outer.clone(), holes: holes.clone() }]).unwrap());
        map.insert("bottom".into(), json!(bottom));
        let counts = super::overmill_bores(&mut plate(), &mut map, zero).unwrap();
        let regions: Vec<Region2> = serde_json::from_value(map["regions"].clone()).unwrap();
        let centres: Vec<(f64, f64)> = regions[0]
            .holes
            .iter()
            .map(|h| match h.segs[0] {
                Seg2::Arc { center, .. } => (center.x, center.y),
                Seg2::Line { a, .. } => (a.x + 3.0, a.y + 3.0),
                _ => unreachable!(),
            })
            .collect();
        (counts, centres)
    };
    // Floor at Z 5: the through holes and the blind hole (down to Z 4) are cleared.
    let ((dropped, kept), left) = plan(5.0, [0.0; 3]);
    assert_eq!((dropped, kept), (3, 3), "{left:?}");
    assert_eq!(left, vec![(0.0, 0.0), (35.0, -10.0), (-20.0, -20.0)]);
    // Floor at Z 3: the blind hole ends above it and stays.
    let ((dropped, _), left) = plan(3.0, [0.0; 3]);
    assert_eq!(dropped, 2);
    assert!(left.contains(&(20.0, 20.0)), "{left:?}");
    // Floor at Z 12, above where the holes open at Z 10: every one stays.
    assert_eq!(plan(12.0, [0.0; 3]).0, (0, 6));
    // The work zero moves the model's bores into work XY: shifted by 1 mm, nothing matches.
    assert_eq!(plan(5.0, [1.0, 0.0, 0.0]).0, (0, 6));
    // In work coordinates the bottom is work Z: zero at Z 10 makes the floor Z 5 into -5.
    assert_eq!(plan(-5.0, [0.0, 0.0, 10.0]).0.0, 3);
}

/// The `sketch` pocket with "Bohrungen überfräsen": over the plate, the Ø6 circle drawn over the
/// Ø6 through hole is cleared, the Ø30 circle round the boss stays an island.
#[test]
fn a_sketch_pocket_clears_over_the_bores_and_keeps_the_boss() {
    let host = || {
        let mut h = absatz();
        let mut model = plate_replies();
        h.replies.insert("model.faces".into(), model.remove("model.faces").unwrap());
        h.replies.insert("model.edges".into(), model.remove("model.edges").unwrap());
        let reply = h.replies.get_mut("sketch.inspect").unwrap();
        reply["curves"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "c2", "type": "circle", "construction": false, "center": "d", "center_at": [-50, 30], "radius": 3.0}));
        reply["profiles"][0]["holes"].as_array_mut().unwrap().push(json!(["c2"]));
        h
    };
    let params = |overmill: bool| json!({"sketch": "CAM_Absatz", "profiles": "0", "kind": "pocket", "depth": 2, "tool_diameter": 6, "overmill_bores": overmill});
    let near = |g: &str, x: f64, y: f64, r: f64| feed_ends(g).iter().any(|e| (e.0 - x).hypot(e.1 - y) < r);
    let off = run(&mut host(), "sketch", params(false)).unwrap();
    assert!(off.get("overmilled_bores").is_none());
    assert!(!near(&gcode(&off), -50.0, 30.0, 3.0 + 3.0 - 1e-6), "without the switch the Ø6 circle is an island");
    let on = run(&mut host(), "sketch", params(true)).unwrap();
    assert_eq!(on["overmilled_bores"], json!({"cleared": 1, "islands": 1}));
    let g = gcode(&on);
    assert!(near(&g, -50.0, 30.0, 3.0), "the pocket now runs over the hole:\n{g}");
    // The boss stays: no feed end comes within the tool's radius of its Ø30 wall's inside.
    assert!(feed_ends(&g).iter().all(|e| e.0.hypot(e.1) >= 15.0 + 3.0 - 1e-6), "the Ø30 boss is kept");
}

/// "Oberkante bei": the cut's top picked on the model, as "Tiefe bis" picks its bottom. The
/// sketch lies at Z 10; a face picked at Z 8 starts the cut there.
#[test]
fn a_top_picked_on_the_model_starts_the_cut_there() {
    let profile = json!({"sketch": "CAM_Absatz", "profiles": "0", "tool_diameter": 6, "stepdown": 1});
    let with = |extra: Value| {
        let mut p = profile.clone();
        for (k, v) in extra.as_object().unwrap() {
            p[k.as_str()] = v.clone();
        }
        p
    };
    let faces = json!({"faces": [
        {"index": 3, "name": "Pocket1.floor", "plane_normal": [0, 0, 1], "point": [0, 0, 4]},
        {"index": 5, "name": "Step.top", "plane_normal": [0, 0, 1], "point": [0, 0, 8]},
        {"index": 6, "name": "Wall", "plane_normal": [1, 0, 0], "point": [0, 0, 8]},
    ]});
    let host = || {
        let mut h = absatz();
        h.replies.insert("model.faces".into(), faces.clone());
        h
    };
    let pick = |index: u64| json!([{"type": "face", "body": "Body1", "index": index}]);
    // Top picked at Z 8, typed depth 2: as typing the top 8.
    let typed = gcode(&run(&mut absatz(), "sketch", with(json!({"top": 8, "depth": 2}))).unwrap());
    assert!(typed.contains("Z6") && !typed.contains("Z9"), "{typed}");
    assert_eq!(gcode(&run(&mut host(), "sketch", with(json!({"top_at": pick(5), "depth": 2}))).unwrap()), typed);
    // The pick wins over a typed top.
    assert_eq!(gcode(&run(&mut host(), "sketch", with(json!({"top": 3, "top_at": pick(5), "depth": 2}))).unwrap()), typed);
    // Both picked: from Z 8 down to Z 4.
    let both = gcode(&run(&mut absatz(), "sketch", with(json!({"top": 8, "depth": 4}))).unwrap());
    assert_eq!(gcode(&run(&mut host(), "sketch", with(json!({"top_at": pick(5), "depth_at": pick(3)}))).unwrap()), both);
    // A job keeps the top as `top_z` and plans it again without the pick.
    assert_eq!(gcode(&run(&mut absatz(), "sketch", with(json!({"top_z": 8, "bottom_z": 4}))).unwrap()), both);
    // The work zero turns the picked model Z into work Z.
    let shifted = gcode(&run(&mut absatz(), "sketch", with(json!({"top": 6, "depth": 4, "zero_z": 2}))).unwrap());
    assert_eq!(gcode(&run(&mut absatz(), "sketch", with(json!({"top_z": 8, "bottom_z": 4, "zero_z": 2}))).unwrap()), shifted);
    // A bottom not below the picked top is refused on "Tiefe bis"; a slanted face on "Oberkante bei".
    let e = run(&mut absatz(), "sketch", with(json!({"top_z": 8, "bottom_z": 9}))).unwrap_err();
    assert_eq!(e.field, "depth_at");
    assert!(e.reason.contains("Tiefe Z 9 liegt nicht unter der Oberkante Z 8;"), "{}", e.reason);
    let e = run(&mut host(), "sketch", with(json!({"top_at": pick(6), "depth": 2}))).unwrap_err();
    assert_eq!(e.field, "top_at");
    assert!(e.reason.contains("für die Oberkante"), "{e:?}");
}
