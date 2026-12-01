//! `sketch-edge` against a recorded sketch: the replies have the shape SolidCraft's
//! `sketch.inspect` and `document.inspect` give, with one body under the sketch.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{EntryError, Host};

use super::{EDGE_KEYS, EdgeInput, sketch_edge, sketch_edge_plan};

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

/// Runs the entry as the dispatch will: the flat input through `flat_input` with `EDGE_KEYS`.
fn run(host: &mut Recorded, params: Value) -> Result<Value, EntryError> {
    let input: EdgeInput = crate::flat_input(params, EDGE_KEYS)?;
    sketch_edge(host, input)
}

fn line(id: &str, a: [f64; 2], b: [f64; 2]) -> Value {
    json!({"id": id, "type": "line", "construction": false, "start": "p", "end": "q", "start_at": a, "end_at": b})
}

fn circle(id: &str, c: [f64; 2], radius: f64) -> Value {
    json!({"id": id, "type": "circle", "construction": false, "center": "c", "center_at": c, "radius": radius})
}

/// A solved sketch on `plane` with `curves` and `profiles`, over one body up to `top_z`.
fn sketch(plane: Value, curves: Vec<Value>, profiles: Value, top_z: f64) -> Recorded {
    let reply = json!({"id": 10, "name": "S", "status": "solved", "dof": 0, "plane": plane, "curves": curves, "profiles": profiles, "points": []});
    let bodies = json!({"bodies": [{"name": "Body1", "bbox": {"min": [-60, -40, 0], "max": [60, 40, top_z]}}]});
    Recorded { replies: BTreeMap::from([("sketch.inspect".to_owned(), reply), ("document.inspect".to_owned(), bodies)]), calls: Vec::new() }
}

/// The XY plane at Z 0.
fn flat_plane() -> Value {
    json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]})
}

/// A 40 × 30 rectangle as profile 0.
fn rect() -> Recorded {
    let curves = vec![
        line("l1", [0.0, 0.0], [40.0, 0.0]),
        line("l2", [40.0, 0.0], [40.0, 30.0]),
        line("l3", [40.0, 30.0], [0.0, 30.0]),
        line("l4", [0.0, 30.0], [0.0, 0.0]),
    ];
    let profiles = json!([{"index": 0, "area_mm2": 1200.0, "curves": ["l1", "l2", "l3", "l4"], "holes": []}]);
    sketch(flat_plane(), curves, profiles, 0.0)
}

/// One open line from (0, 0) to (50, 0), no closed profile.
fn one_line() -> Recorded {
    sketch(flat_plane(), vec![line("l1", [0.0, 0.0], [50.0, 0.0])], json!([]), 0.0)
}

/// One circle of radius 8 at (10, 0), also as profile 0.
fn circle_sketch() -> Recorded {
    let curves = vec![circle("c1", [10.0, 0.0], 8.0)];
    let profiles = json!([{"index": 0, "area_mm2": 1.0, "curves": ["c1"], "holes": []}]);
    sketch(flat_plane(), curves, profiles, 0.0)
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

/// The Z of every feed move (G1–G3) of a program.
fn feed_zs(gcode: &str) -> Vec<f64> {
    gcode.lines().filter(|l| matches!(word(l, 'G').map(|g| g as i64), Some(1..=3))).filter_map(|l| word(l, 'Z')).collect()
}

#[test]
fn a_chamfer_outside_a_rectangle_runs_the_centre_at_the_cone_radius_off_the_wall() {
    // 1 mm chamfer with a 90° cutter, tip Ø2 (tip radius 1 mm), default tip offset 0.5 mm:
    // tan(45°) = 1, so the cone's radius at the wall is contact = 1 + 0.5 = 1.5 mm and the
    // depth is width / tan + offset = 1 + 0.5 = 1.5 mm.
    let out = run(&mut rect(), json!({"sketch": "S", "depth": 1, "tool_diameter": 12, "tip_angle": 90, "tip_diameter": 2, "width": 1})).unwrap();
    let g = gcode(&out);
    assert_eq!(out["profiles"], json!([0]));
    assert!((out["depth"].as_f64().unwrap() - 1.5).abs() < 1e-9, "depth 1 + 0.5 = 1.5: {}", out["depth"]);
    // The tip runs at Z = top - 1 - 0.5 = -1.5.
    let zs = feed_zs(&g);
    assert!(!zs.is_empty(), "{g}");
    let min_z = zs.iter().copied().fold(f64::INFINITY, f64::min);
    assert!((min_z + 1.5).abs() < 1e-3, "the tip runs at Z -1.5: {min_z}");
    // The centre runs 1.5 mm outside the 40 × 30 rectangle.
    let ends = feed_ends(&g);
    let min_x = ends.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
    let max_x = ends.iter().map(|e| e.0).fold(f64::NEG_INFINITY, f64::max);
    let min_y = ends.iter().map(|e| e.1).fold(f64::INFINITY, f64::min);
    let max_y = ends.iter().map(|e| e.1).fold(f64::NEG_INFINITY, f64::max);
    assert!(
        (min_x + 1.5).abs() < 1e-6 && (max_x - 41.5).abs() < 1e-6 && (min_y + 1.5).abs() < 1e-6 && (max_y - 31.5).abs() < 1e-6,
        "the centre is 1.5 mm off every wall: {min_x} {max_x} {min_y} {max_y}"
    );
    assert_eq!(out["readback"]["within"], true);
}

#[test]
fn a_60_degree_cutter_chamfers_deeper() {
    // tan(30°) = 1/√3: the depth is width / tan(30°) + 0.5 = 1.7320508 + 0.5 mm.
    let tan30 = 30.0_f64.to_radians().tan();
    let expected_depth = 1.0 / tan30 + 0.5;
    let contact = 0.5 * tan30;
    let out = run(&mut rect(), json!({"sketch": "S", "depth": 1, "tool_diameter": 10, "tip_angle": 60, "tip_diameter": 0, "width": 1})).unwrap();
    let depth = out["depth"].as_f64().unwrap();
    assert!((depth - expected_depth).abs() < 1e-9, "{depth} vs {expected_depth}");
    let g = gcode(&out);
    let min_z = feed_zs(&g).iter().copied().fold(f64::INFINITY, f64::min);
    assert!((min_z + expected_depth).abs() < 1e-3, "the tip runs at Z -{expected_depth}: {min_z}");
    // The pointed cutter runs its centre only contact = 0.5 · tan(30°) off the wall (the G-code
    // rounds to 4 decimals).
    let ends = feed_ends(&g);
    let min_x = ends.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
    assert!((min_x + contact).abs() < 1e-3, "the centre is {contact} off the wall: {min_x}");
}

#[test]
fn a_chamfer_inside_runs_the_centre_inside_the_wall() {
    let out =
        run(&mut rect(), json!({"sketch": "S", "depth": 1, "tool_diameter": 12, "tip_angle": 90, "tip_diameter": 2, "width": 1, "side": "inside"}))
            .unwrap();
    let ends = feed_ends(&gcode(&out));
    let min_x = ends.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
    let max_x = ends.iter().map(|e| e.0).fold(f64::NEG_INFINITY, f64::max);
    // contact 1.5 mm: inside the rectangle the centre runs at x 1.5 to 38.5.
    assert!((min_x - 1.5).abs() < 1e-6 && (max_x - 38.5).abs() < 1e-6, "{min_x} {max_x}");
}

#[test]
fn engrave_runs_the_tip_on_an_open_line_in_one_pass() {
    // A 50 mm line, depth 0.3: one pass on the line, the tip at Z -0.3.
    let out = run(&mut one_line(), json!({"sketch": "S", "kind": "engrave", "depth": 0.3, "tool_diameter": 3, "tip_angle": 60})).unwrap();
    let g = gcode(&out);
    assert_eq!(out["paths"], 1);
    assert_eq!(out["curves"], json!(["l1"]));
    let ends = feed_ends(&g);
    assert!(!ends.is_empty() && ends.iter().all(|(x, y)| (x - 50.0).abs() < 1e-6 && y.abs() < 1e-6), "one pass on the line to X50 Y0: {ends:?}");
    let min_z = feed_zs(&g).iter().copied().fold(f64::INFINITY, f64::min);
    assert!((min_z + 0.3).abs() < 1e-3, "the tip runs at Z -0.3: {min_z}");
    assert_eq!(out["readback"]["within"], true);
}

#[test]
fn engrave_closes_a_circle_where_it_started() {
    let out = run(&mut circle_sketch(), json!({"sketch": "S", "kind": "engrave", "depth": 0.3, "tool_diameter": 3, "curves": "c1"})).unwrap();
    let g = gcode(&out);
    assert_eq!(out["paths"], 1);
    assert_eq!(out["curves"], json!(["c1"]));
    let ends = feed_ends(&g);
    // The circle starts and ends at (18, 0): the last feed move ends where the path began.
    let (lx, ly) = ends.last().copied().unwrap_or((0.0, 0.0));
    assert!((lx - 18.0).abs() < 1e-6 && ly.abs() < 1e-6, "the closed pass ends at its start (18, 0): {ends:?}");
}

#[test]
fn the_clearance_is_above_every_body() {
    let mut host = rect();
    // A clamp standing up to Z 40 next to the sketch at Z 0.
    host.replies.get_mut("document.inspect").unwrap()["bodies"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "Clamp", "bbox": {"min": [70, 0, 0], "max": [90, 20, 40]}}));
    let out = run(&mut host, json!({"sketch": "S", "depth": 1, "tool_diameter": 12, "tip_angle": 90, "tip_diameter": 2, "width": 1})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("G0 Z50"), "the tool travels at Z 50, 10 above the body at Z 40: {g}");
}

#[test]
fn the_grouped_entry_ignores_the_other_kinds_fields() {
    // A chamfer ignores `curves` and `max_width`; an engrave ignores `width`, `profiles`,
    // `side` and `tip_offset`.
    let out = run(&mut rect(), json!({"sketch": "S", "depth": 1, "tool_diameter": 12, "width": 1, "curves": "l1", "max_width": 5})).unwrap();
    assert_eq!(out["profiles"], json!([0]));
    let out = run(
        &mut one_line(),
        json!({"sketch": "S", "kind": "engrave", "depth": 0.3, "tool_diameter": 3, "width": 9, "profiles": "0", "side": "inside", "tip_offset": 2}),
    )
    .unwrap();
    assert_eq!(out["paths"], 1);
}

#[test]
fn the_plan_posts_to_the_same_result_as_the_entry() {
    let cases: Vec<(fn() -> Recorded, Value)> = vec![
        (rect, json!({"sketch": "S", "depth": 1, "tool_diameter": 12, "tip_angle": 90, "tip_diameter": 2, "width": 1})),
        (one_line, json!({"sketch": "S", "kind": "engrave", "depth": 0.3, "tool_diameter": 3})),
    ];
    for (make_host, params) in cases {
        let entry = run(&mut make_host(), params.clone()).unwrap();
        let input: EdgeInput = crate::flat_input(params, EDGE_KEYS).unwrap();
        let planned = sketch_edge_plan(&mut make_host(), input).unwrap();
        let posted = crate::post_planned(planned).unwrap();
        assert_eq!(serde_json::to_string(&posted).unwrap(), serde_json::to_string(&entry).unwrap());
    }
}

#[test]
fn refusals_name_their_field() {
    let bad = |host: &mut Recorded, p: Value| run(host, p).unwrap_err();
    // A flat end mill cannot chamfer.
    let e = bad(&mut rect(), json!({"sketch": "S", "depth": 1, "tool_diameter": 12, "tool_kind": "flat_endmill", "width": 1}));
    assert_eq!(e.field, "tool_kind");
    // A chamfer of width 0.
    let e = bad(&mut rect(), json!({"sketch": "S", "depth": 1, "tool_diameter": 12, "width": 0}));
    assert_eq!(e.field, "width");
    // An unknown profile.
    let e = bad(&mut rect(), json!({"sketch": "S", "depth": 1, "tool_diameter": 12, "width": 1, "profiles": "0, 5"}));
    assert_eq!(e.field, "profiles");
    // An unknown curve.
    let e = bad(&mut one_line(), json!({"sketch": "S", "kind": "engrave", "depth": 0.3, "tool_diameter": 3, "curves": "c9"}));
    assert_eq!(e.field, "curves");
    // A chamfer on the profiles is no side.
    let e = bad(&mut rect(), json!({"sketch": "S", "depth": 1, "tool_diameter": 12, "width": 1, "side": "on"}));
    assert_eq!(e.field, "side");
    // A depth whose cone is wider than max_width: 90° point, depth 2 → cone 4 mm > 3 mm.
    let e = bad(&mut one_line(), json!({"sketch": "S", "kind": "engrave", "depth": 2, "tool_diameter": 3, "tip_angle": 90, "max_width": 3}));
    assert_eq!(e.field, "depth");
    // A sketch that does not lie flat.
    let mut tilted =
        sketch(json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}), vec![line("l1", [0.0, 0.0], [50.0, 0.0])], json!([]), 0.0);
    let e = bad(&mut tilted, json!({"sketch": "S", "kind": "engrave", "depth": 0.3, "tool_diameter": 3}));
    assert_eq!(e.field, "sketch");
    // An unknown field.
    let e = bad(&mut rect(), json!({"sketch": "S", "depth": 1, "tool_diameter": 12, "width": 1, "spare": 1}));
    assert_eq!(e.field, "params");
}

#[test]
fn an_engraving_takes_its_depth_from_a_picked_bottom_and_a_chamfer_refuses_one() {
    let base = json!({"sketch": "S", "kind": "engrave", "tool_diameter": 3, "tip_angle": 60});
    let with = |extra: Value| {
        let mut p = base.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let typed = run(&mut one_line(), with(json!({"depth": 0.3}))).unwrap();
    assert_eq!(run(&mut one_line(), with(json!({"bottom_z": -0.3}))).unwrap()["gcode"], typed["gcode"]);
    assert_eq!(run(&mut one_line(), with(json!({"bottom_z": 0.5}))).unwrap_err().field, "depth_at");
    // A chamfer's depth comes from its width: a picked bottom is refused on the pick's field.
    let chamfer = json!({"sketch": "S", "kind": "chamfer", "width": 1, "tool_diameter": 6, "tool_kind": "chamfer", "tip_angle": 90, "bottom_z": -2});
    assert_eq!(run(&mut rect(), chamfer).unwrap_err().field, "depth_at");
}

/// A top picked on the model (`top_z`) is never dropped: an engraving honours it like a typed
/// top or refuses it on "Oberkante bei".
#[test]
fn a_picked_top_is_honoured_or_refused_never_dropped() {
    let base = json!({"sketch": "S", "kind": "engrave", "depth": 0.5, "tool_diameter": 6, "tool_kind": "v_bit", "tip_angle": 90});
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
