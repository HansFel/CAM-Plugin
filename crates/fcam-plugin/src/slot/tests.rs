//! `sketch-slot` against a recorded sketch: the replies have the shape SolidCraft's
//! `sketch.inspect` and `document.inspect` give, with one body under the sketch.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{EntryError, Host};

use super::{SLOT_KEYS, SlotInput, sketch_slot, sketch_slot_plan};

struct Recorded {
    replies: BTreeMap<String, Value>,
    calls: Vec<String>,
}

impl Host for Recorded {
    fn run(&mut self, command: &str, _: Value) -> Result<Value, EntryError> {
        self.calls.push(command.to_owned());
        self.replies.get(command).cloned().ok_or_else(|| EntryError::host(command, "not recorded"))
    }
}

/// Runs the entry as the dispatch will: the flat input through `flat_input` with `SLOT_KEYS`.
fn run(host: &mut Recorded, params: Value) -> Result<Value, EntryError> {
    let input: SlotInput = crate::flat_input(params, SLOT_KEYS)?;
    sketch_slot(host, input)
}

fn line(id: &str, a: [f64; 2], b: [f64; 2]) -> Value {
    json!({"id": id, "type": "line", "construction": false, "start": "p", "end": "q", "start_at": a, "end_at": b})
}

fn arc(id: &str, c: [f64; 2], a: [f64; 2], b: [f64; 2], radius: f64) -> Value {
    json!({"id": id, "type": "arc", "construction": false, "center": "c", "start": "p", "end": "q", "center_at": c, "start_at": a, "end_at": b, "radius": radius})
}

fn circle(id: &str, c: [f64; 2], radius: f64) -> Value {
    json!({"id": id, "type": "circle", "construction": false, "center": "c", "center_at": c, "radius": radius})
}

/// A solved sketch on `plane` with `curves`, over one body that stands up to `top_z`.
fn sketch(plane: Value, curves: Vec<Value>, top_z: f64) -> Recorded {
    let reply = json!({"id": 10, "name": "S", "status": "solved", "dof": 0, "plane": plane, "curves": curves, "profiles": [], "points": []});
    let bodies = json!({"bodies": [{"name": "Body1", "bbox": {"min": [-60, -40, 0], "max": [60, 40, top_z]}}]});
    Recorded { replies: BTreeMap::from([("sketch.inspect".to_owned(), reply), ("document.inspect".to_owned(), bodies)]), calls: Vec::new() }
}

/// The XY plane at Z 0.
fn flat_plane() -> Value {
    json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]})
}

/// One line from (0, 0) to (50, 0) on the XY plane.
fn one_line() -> Recorded {
    sketch(flat_plane(), vec![line("l1", [0.0, 0.0], [50.0, 0.0])], 0.0)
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
fn one_straight_line_is_one_pass_the_width_of_the_tool() {
    let mut host = one_line();
    let out = run(&mut host, json!({"sketch": "S", "depth": 5, "stepdown": 2, "tool_diameter": 6})).unwrap();
    let g = gcode(&out);
    assert_eq!(out["paths"], 1);
    assert_eq!(out["curves"], json!(["l1"]));
    // One pass at Y 0, from X 0 to X 50, at every depth.
    let ends = feed_ends(&g);
    assert!(!ends.is_empty(), "{g}");
    for (x, y) in &ends {
        assert!((x - 50.0).abs() < 1e-6 && y.abs() < 1e-6, "one pass at Y 0 to X 50, got {x} {y}: {g}");
    }
    // The last depth is at top - depth = -5.
    assert!(g.contains("G1 Z-5"), "the last depth is at Z -5: {g}");
    assert_eq!(out["readback"]["within"], true);
    // Only read-only commands, each once.
    assert_eq!(host.calls, ["sketch.inspect", "document.inspect"]);
}

#[test]
fn a_line_an_arc_and_a_line_chain_into_one_path() {
    let curves =
        || vec![line("l1", [0.0, 0.0], [30.0, 0.0]), arc("a1", [30.0, 5.0], [30.0, 0.0], [30.0, 10.0], 5.0), line("l2", [30.0, 10.0], [0.0, 10.0])];
    let out = run(&mut sketch(flat_plane(), curves(), 0.0), json!({"sketch": "S", "depth": 3, "tool_diameter": 6, "curves": "l1, a1, l2"})).unwrap();
    let g = gcode(&out);
    assert_eq!(out["paths"], 1);
    assert_eq!(out["curves"], json!(["l1", "a1", "l2"]));
    // The arc keeps its centre: from (30, 0) to (30, 10) round (30, 5), counter-clockwise.
    assert!(g.contains("G3 X30 Y10 I0 J5"), "the arc is a G3 with its centre I0 J5: {g}");
    assert_eq!(out["readback"]["within"], true);
}

#[test]
fn two_separate_lines_are_two_paths() {
    let curves = vec![line("l1", [0.0, 0.0], [50.0, 0.0]), line("l2", [0.0, 20.0], [50.0, 20.0])];
    // An empty `curves` takes every non-construction line, arc and circle.
    let out = run(&mut sketch(flat_plane(), curves, 0.0), json!({"sketch": "S", "depth": 2, "tool_diameter": 6})).unwrap();
    assert_eq!(out["paths"], 2);
    assert_eq!(out["curves"], json!(["l1", "l2"]));
    let ends = feed_ends(&gcode(&out));
    assert!(ends.iter().any(|e| e.1.abs() < 1e-6) && ends.iter().any(|e| (e.1 - 20.0).abs() < 1e-6), "one path per line: {ends:?}");
}

#[test]
fn a_mirrored_plane_keeps_xy_and_the_arc_direction() {
    let curves = || vec![line("l1", [0.0, 0.0], [20.0, 0.0]), arc("a1", [20.0, 5.0], [20.0, 0.0], [20.0, 10.0], 5.0)];
    // Seen from above: counter-clockwise, G3 round (20, 5).
    let out = run(&mut sketch(flat_plane(), curves(), 0.0), json!({"sketch": "S", "depth": 1, "tool_diameter": 4})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("G3 X20 Y10 I0 J5"), "the arc is a G3 round I0 J5: {g}");
    // Seen from below (the sketch's +Y is the model's -Y): the same curves at Y -5, clockwise.
    let mirrored = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, -1, 0]});
    let out = run(&mut sketch(mirrored, curves(), 0.0), json!({"sketch": "S", "depth": 1, "tool_diameter": 4})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("G2 X20 Y-10 I0 J-5"), "the mirrored arc is a G2 round I0 J-5 at Y -10: {g}");
    assert_eq!(out["paths"], 1);
    assert_eq!(out["readback"]["within"], true);
}

#[test]
fn a_circle_is_one_closed_path() {
    let out =
        run(&mut sketch(flat_plane(), vec![circle("c1", [10.0, 0.0], 8.0)], 0.0), json!({"sketch": "S", "depth": 2, "tool_diameter": 6})).unwrap();
    assert_eq!(out["paths"], 1);
    assert_eq!(out["curves"], json!(["c1"]));
    let g = gcode(&out);
    assert!(g.contains("G3") && g.contains("I-8"), "the circle stays an arc round its centre: {g}");
    assert_eq!(out["readback"]["within"], true);
}

#[test]
fn the_clearance_is_above_every_body_not_just_the_sketch() {
    let mut host = one_line();
    // A second body standing up to Z 40 next to the sketch at Z 0.
    host.replies.get_mut("document.inspect").unwrap()["bodies"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "Clamp", "bbox": {"min": [70, 0, 0], "max": [90, 20, 40]}}));
    let out = run(&mut host, json!({"sketch": "S", "depth": 2, "tool_diameter": 6})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("G0 Z50"), "the tool travels at Z 50, 10 above the body at Z 40: {g}");
    assert!(!g.contains("G0 Z10"), "not just 10 above the sketch plane: {g}");
}

#[test]
fn a_wider_slot_adds_side_passes_to_both_walls() {
    let out = run(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "width": 10})).unwrap();
    let ends = feed_ends(&gcode(&out));
    // 10 mm wide with a Ø6 tool: the outermost pass runs 10/2 - 3 = 2 mm off the path.
    let max_y = ends.iter().map(|e| e.1).fold(f64::NEG_INFINITY, f64::max);
    let min_y = ends.iter().map(|e| e.1).fold(f64::INFINITY, f64::min);
    assert!((max_y - 2.0).abs() < 1e-6 && (min_y + 2.0).abs() < 1e-6, "the outermost offset is 2 mm, got {min_y} to {max_y}");
    assert!(ends.iter().any(|e| e.1.abs() < 1e-6), "the centre pass stays on the path");
    assert_eq!(out["readback"]["within"], true);
}

#[test]
fn top_and_the_work_zero_move_the_cut() {
    // The sketch plane at Z 10; with the zero at Z 10 and (10, 5) the line runs at Z 0 from (-10, -5) to (40, -5).
    let plane = json!({"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let mut host = sketch(plane, vec![line("l1", [0.0, 0.0], [50.0, 0.0])], 10.0);
    let out = run(&mut host, json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "zero_x": 10, "zero_y": 5, "zero_z": 10})).unwrap();
    let g = gcode(&out);
    let ends = feed_ends(&g);
    assert!(ends.iter().all(|(x, y)| (x - 40.0).abs() < 1e-6 && (y + 5.0).abs() < 1e-6), "the line ends at (40, -5) in work coordinates: {ends:?}");
    assert!(g.contains("G1 Z-2"), "2 mm below the plane in work coordinates: {g}");
    // An explicit `top` above the plane: the cut runs from it down `depth`.
    let out = run(&mut one_line(), json!({"sketch": "S", "top": 5, "depth": 2, "tool_diameter": 6})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("G1 Z3"), "from top Z 5 down 2 mm to Z 3: {g}");
    assert!(g.contains("Z15"), "the clearance is 10 above the top: {g}");
}

#[test]
fn the_plan_posts_to_the_same_result_as_the_entry() {
    let params = json!({"sketch": "S", "depth": 5, "stepdown": 2, "tool_diameter": 6});
    let entry = run(&mut one_line(), params.clone()).unwrap();
    let input: SlotInput = crate::flat_input(params, SLOT_KEYS).unwrap();
    let planned = sketch_slot_plan(&mut one_line(), input).unwrap();
    let posted = crate::post_planned(planned).unwrap();
    assert_eq!(serde_json::to_string(&posted).unwrap(), serde_json::to_string(&entry).unwrap());
}

#[test]
fn refusals_name_their_field() {
    let bad = |host: &mut Recorded, p: Value| run(host, p).unwrap_err();
    // An unknown curve id.
    let e = bad(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "curves": "l1, c9"}));
    assert_eq!(e.field, "curves");
    assert!(e.reason.contains("c9"), "{e:?}");
    // A spline.
    let mut host = sketch(
        flat_plane(),
        vec![line("l1", [0.0, 0.0], [50.0, 0.0]), json!({"id": "s1", "type": "spline", "construction": false, "points": []})],
        0.0,
    );
    let e = bad(&mut host, json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "curves": "l1, s1"}));
    assert_eq!(e.field, "curves");
    assert!(e.reason.contains("spline"), "{e:?}");
    // Three curves meeting at one point: a branch.
    let mut branch = sketch(
        flat_plane(),
        vec![line("l1", [0.0, 0.0], [10.0, 0.0]), line("l2", [10.0, 0.0], [20.0, 0.0]), line("l3", [10.0, 0.0], [10.0, 10.0])],
        0.0,
    );
    let e = bad(&mut branch, json!({"sketch": "S", "depth": 2, "tool_diameter": 6}));
    assert_eq!(e.field, "curves");
    assert!(e.reason.contains("branch"), "{e:?}");
    // A width below the tool diameter.
    let e = bad(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "width": 4}));
    assert_eq!(e.field, "width");
    // A sketch that does not lie flat.
    let mut tilted = sketch(json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}), vec![line("l1", [0.0, 0.0], [50.0, 0.0])], 0.0);
    let e = bad(&mut tilted, json!({"sketch": "S", "depth": 2, "tool_diameter": 6}));
    assert_eq!(e.field, "sketch");
    assert!(e.reason.contains("does not lie flat"), "{e:?}");
    // Bad numbers and unknown fields.
    assert_eq!(bad(&mut one_line(), json!({"sketch": "S", "depth": 0, "tool_diameter": 6})).field, "depth");
    assert_eq!(bad(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 0})).field, "tool_diameter");
    assert_eq!(bad(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "stepover": 7})).field, "stepover");
    assert_eq!(bad(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "stock_to_leave": -1})).field, "stock_to_leave");
    assert_eq!(bad(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "ramp_angle": 91})).field, "ramp_angle");
    assert_eq!(bad(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "stepdown": 0})).field, "stepdown");
    assert_eq!(bad(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "spare": 1})).field, "params");
}

#[test]
fn a_bottom_picked_on_the_model_sets_the_slot_depth_below_the_sketch_plane() {
    // The sketch lies at Z0: a bottom at Z-3 is the program of depth 3, stepdown and all.
    let typed = gcode(&run(&mut one_line(), json!({"sketch": "S", "depth": 3, "stepdown": 1, "tool_diameter": 6})).unwrap());
    let picked = gcode(&run(&mut one_line(), json!({"sketch": "S", "bottom_z": -3, "depth": 8, "stepdown": 1, "tool_diameter": 6})).unwrap());
    assert_eq!(picked, typed);
    // Without a stepdown the cut is one pass to the picked bottom, as to a typed depth.
    let one = gcode(&run(&mut one_line(), json!({"sketch": "S", "depth": 3, "tool_diameter": 6})).unwrap());
    assert_eq!(gcode(&run(&mut one_line(), json!({"sketch": "S", "bottom_z": -3, "tool_diameter": 6})).unwrap()), one);
    // A bottom at or above the top is refused on the pick's field; no depth at all on `depth`.
    assert_eq!(run(&mut one_line(), json!({"sketch": "S", "bottom_z": 0, "tool_diameter": 6})).unwrap_err().field, "depth_at");
    assert_eq!(run(&mut one_line(), json!({"sketch": "S", "tool_diameter": 6})).unwrap_err().field, "depth");
}

#[test]
fn a_corner_radius_end_mill_slots_and_only_a_wide_slot_minds_its_flat() {
    // As wide as the tool: one pass, whatever the radius.
    let out = run(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "corner_radius": 3})).unwrap();
    assert_eq!(out["readback"]["within"], true);
    // Wider: the side passes are at most the flat face, 6 - 2·2 = 2 mm.
    run(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "corner_radius": 2, "width": 10})).unwrap();
    let e = run(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "corner_radius": 2, "width": 10, "stepover": 3})).unwrap_err();
    assert_eq!(e.field, "stepover");
    let e = run(&mut one_line(), json!({"sketch": "S", "depth": 2, "tool_diameter": 6, "corner_radius": 3, "width": 10})).unwrap_err();
    assert_eq!(e.field, "corner_radius");
}

/// A top picked on the model (`top_z`) is never dropped: a slot honours it like a typed top or
/// refuses it on "Oberkante bei".
#[test]
fn a_picked_top_is_honoured_or_refused_never_dropped() {
    let base = json!({"sketch": "S", "depth": 2, "tool_diameter": 6});
    let with = |extra: Value| {
        let mut p = base.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let plain = run(&mut one_line(), base.clone()).unwrap()["gcode"].clone();
    match run(&mut one_line(), with(json!({"top_z": -1}))) {
        Ok(out) => {
            assert_ne!(out["gcode"], plain, "the picked top changes the program");
            assert_eq!(out["gcode"], run(&mut one_line(), with(json!({"top": -1}))).unwrap()["gcode"]);
        }
        Err(e) => assert_eq!(e.field, "top_at", "{e:?}"),
    }
}
