//! `model-bore` against a recorded design: a 120 × 80 × 10 plate with two Ø12 through holes, a
//! Ø10 blind hole 6 deep and a Ø4 hole through the front face (along Y, which FCam must skip).
//! The replies have the shape SolidCraft's `model.faces`, `model.edges` and `document.inspect`
//! gave for it. Expected values are worked out by hand from the toolpath, not read off a run.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{BORE_KEYS, BoreInput, model_bore, model_bore_plan};
use crate::{EntryError, Host};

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
}

fn plate() -> Recorded {
    let mut faces = vec![plane_face("F2:top", [0.0, 0.0, 1.0]), plane_face("F2:start", [0.0, 0.0, -1.0]), plane_face("F2:side:l1", [0.0, -1.0, 0.0])];
    let mut edges = Vec::new();
    // Two Ø12 holes through the plate, from Z 10 down to Z 0.
    through(&mut faces, &mut edges, "F4:bore:side:0", [0.0, 0.0], 6.0, "F2:top", 10.0);
    through(&mut faces, &mut edges, "F5:bore:side:0", [0.0, 30.0], 6.0, "F2:top", 10.0);
    // A Ø10 blind hole 6 deep at (30, 0): its wall ends at its floor at Z 4, which faces up.
    faces.push(bore_face("F6:bore:side:0", [30.0, 0.0], 5.0, [0.0, 0.0, 1.0]));
    faces.push(plane_face("F6:bore:floor", [0.0, 0.0, 1.0]));
    edges.push(rim("F2:top", "F6:bore:side:0", [30.0, 0.0], 10.0));
    edges.push(rim("F6:bore:floor", "F6:bore:side:0", [30.0, 0.0], 4.0));
    // A Ø4 hole drilled into the front face, along Y: not from above.
    faces.push(bore_face("F7:bore:side:0", [10.0, -30.0], 2.0, [0.0, 1.0, 0.0]));
    edges.push(rim("F2:side:l1", "F7:bore:side:0", [10.0, -30.0], 5.0));
    let replies = BTreeMap::from([
        ("model.faces".to_owned(), json!({"body": "Body1", "faces": faces})),
        ("model.edges".to_owned(), json!({"body": "Body1", "edges": edges})),
        (
            "document.inspect".to_owned(),
            json!({"name": "Platte", "bodies": [{"name": "Body1", "bbox": {"min": [-60, -40, 0], "max": [60, 40, 10]}, "volume_mm3": 1.0}]}),
        ),
    ]);
    Recorded { replies, calls: Vec::new() }
}

/// A plate with one blind hole of `diameter` at (30, 0) from Z 10 down to `bottom`.
fn blind_plate(diameter: f64, bottom: f64) -> Recorded {
    let at = [30.0, 0.0];
    let mut faces = vec![plane_face("F2:top", [0.0, 0.0, 1.0]), plane_face("F2:start", [0.0, 0.0, -1.0])];
    let mut edges = Vec::new();
    faces.push(bore_face("F6:bore:side:0", at, diameter / 2.0, [0.0, 0.0, 1.0]));
    faces.push(plane_face("F6:bore:floor", [0.0, 0.0, 1.0]));
    edges.push(rim("F2:top", "F6:bore:side:0", at, 10.0));
    edges.push(rim("F6:bore:floor", "F6:bore:side:0", at, bottom));
    let replies = BTreeMap::from([
        ("model.faces".to_owned(), json!({"body": "Body1", "faces": faces})),
        ("model.edges".to_owned(), json!({"body": "Body1", "edges": edges})),
        (
            "document.inspect".to_owned(),
            json!({"name": "Platte", "bodies": [{"name": "Body1", "bbox": {"min": [-60, -40, 0], "max": [60, 40, 10]}}]}),
        ),
    ]);
    Recorded { replies, calls: Vec::new() }
}

fn run(host: &mut Recorded, params: Value) -> Result<Value, EntryError> {
    let input: BoreInput = crate::flat_input(params, BORE_KEYS)?;
    model_bore(host, input)
}

fn gcode(out: &Value) -> String {
    out["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect::<Vec<_>>().join("\n")
}

/// The number after `letter` in a G-code line, if it has one.
fn word(line: &str, letter: char) -> Option<f64> {
    line.split_whitespace().find_map(|w| w.strip_prefix(letter).and_then(|v| v.parse().ok()))
}

/// Every arc of a program as (counter-clockwise, X, Y, Z) of its end, modal values carried over.
fn arcs(gcode: &str) -> Vec<(bool, f64, f64, f64)> {
    let (mut x, mut y, mut z) = (0.0, 0.0, 0.0);
    let mut arcs = Vec::new();
    for line in gcode.lines() {
        let line = line.split(['(', ';']).next().unwrap_or("");
        let turn = if line.contains("G3 ") {
            Some(true)
        } else if line.contains("G2 ") {
            Some(false)
        } else {
            None
        };
        x = word(line, 'X').unwrap_or(x);
        y = word(line, 'Y').unwrap_or(y);
        z = word(line, 'Z').unwrap_or(z);
        if let Some(ccw) = turn {
            arcs.push((ccw, x, y, z));
        }
    }
    arcs
}

fn radius(x: f64, y: f64, cx: f64, cy: f64) -> f64 {
    ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()
}

#[test]
fn a_helix_bore_runs_on_radius_two_and_ends_past_the_underside() {
    let out = run(&mut plate(), json!({"body": "Body1", "diameter": 12, "tool_diameter": 8})).unwrap();
    let g = gcode(&out);
    let turns = arcs(&g);
    // Two Ø12 holes with a Ø8 tool: radius (12 - 8) / 2 = 2, 11 mm down 8 mm a turn (four half
    // turns) and one more turn at the bottom: 6 arcs each.
    assert_eq!(turns.len(), 12, "{g}");
    for (ccw, x, y, _) in &turns {
        assert!(*ccw, "climb milling in a hole turns counter-clockwise: {g}");
        let r = radius(*x, *y, 0.0, 0.0).min(radius(*x, *y, 0.0, 30.0));
        assert!((r - 2.0).abs() < 1e-6, "an arc end is on radius 2: {x} {y}");
    }
    let first: Vec<f64> = turns.iter().filter(|a| a.2 < 15.0).map(|a| a.3).collect();
    assert_eq!(first, vec![7.25, 4.5, 1.75, -1.0, -1.0, -1.0], "the helix only goes down, to 1 mm past Z 0: {g}");
    assert!(g.contains("Z20") && g.contains("Z12"), "clearance 10 above the plate and retract 2 above the top: {g}");
    assert!(g.contains("(Helix D12: T1 D8 flat end mill)"), "one operation for both holes at the same heights: {g}");
    assert_eq!(out["holes"].as_array().unwrap().len(), 2);
    assert_eq!(out["holes"][0]["bottom"], -1.0);
    assert_eq!(out["holes"][0]["through"], true);
    assert!(out["skipped"][0].as_str().unwrap().contains("F7:bore:side:0: its axis is not along Z"));
}

#[test]
fn a_blind_hole_keeps_its_floor() {
    let out = run(&mut plate(), json!({"body": "Body1", "diameter": 10, "tool_diameter": 6})).unwrap();
    let g = gcode(&out);
    let turns = arcs(&g);
    // Radius (10 - 6) / 2 = 2, from the top at Z 10 down to the floor at Z 4, 6 mm a turn.
    assert_eq!(turns.len(), 4, "{g}");
    assert!(turns.iter().all(|a| a.3 >= 4.0), "no arc goes below the floor: {g}");
    assert_eq!(turns.iter().map(|a| a.3).fold(f64::INFINITY, f64::min), 4.0, "{g}");
    assert_eq!(out["holes"][0]["through"], false);
    assert_eq!(out["holes"][0]["bottom"], 4.0);
}

#[test]
fn a_thread_rises_one_pitch_a_turn_in_its_hand() {
    let out = run(
        &mut blind_plate(8.5, 4.0),
        json!({"body": "Body1", "kind": "thread", "pitch": 1.5, "thread_diameter": 10, "tool_diameter": 8, "tool_number": 7}),
    )
    .unwrap();
    let g = gcode(&out);
    let turns = arcs(&g);
    // M10×1.5 in a Ø8.5 core hole, from the floor at Z 4 up over the top at Z 10: 8 half turns,
    // 0.75 mm each, on radius (10 - 8) / 2 = 1.
    assert_eq!(turns.len(), 8, "{g}");
    for (i, (ccw, x, y, z)) in turns.iter().enumerate() {
        assert!(*ccw, "a right-hand thread turns counter-clockwise: {g}");
        assert!((z - (4.75 + 0.75 * i as f64)).abs() < 1e-6, "one pitch a turn: {z}");
        assert!((radius(*x, *y, 30.0, 0.0) - 1.0).abs() < 1e-6, "{x} {y}");
    }
    assert!(g.contains("(Thread M10x1.5: T7 D8 thread mill)"), "{g}");
    assert_eq!(out["holes"][0]["x"], 30.0);
    assert_eq!(out["holes"][0]["bottom"], 4.0);

    let left = gcode(
        &run(
            &mut blind_plate(8.5, 4.0),
            json!({"body": "Body1", "kind": "thread", "pitch": 1.5, "thread_diameter": 10,
                   "tool_diameter": 8, "left_hand": true}),
        )
        .unwrap(),
    );
    assert!(arcs(&left).iter().all(|a| !a.0), "a left-hand thread turns clockwise: {left}");
    assert!(!left.contains("G3 "), "{left}");
}

#[test]
fn a_tool_that_does_not_fit_is_refused_with_both_diameters() {
    let e = run(&mut plate(), json!({"body": "Body1", "diameter": 12, "tool_diameter": 12})).unwrap_err();
    assert_eq!(e.field, "tool_diameter");
    assert!(e.reason.contains("Ø12"), "{}", e.reason);
    let e = run(&mut plate(), json!({"body": "Body1", "diameter": 12, "tool_diameter": 5})).unwrap_err();
    assert_eq!(e.field, "tool_diameter");
    assert!(e.reason.contains("Ø12") && e.reason.contains("Ø5"), "{}", e.reason);
}

#[test]
fn a_thread_needs_its_pitch_and_its_diameter() {
    let e = run(&mut plate(), json!({"body": "Body1", "diameter": 10, "kind": "thread", "thread_diameter": 10, "tool_diameter": 8})).unwrap_err();
    assert_eq!(e.field, "pitch");
    let e = run(&mut plate(), json!({"body": "Body1", "diameter": 10, "kind": "thread", "pitch": 1.5, "tool_diameter": 8})).unwrap_err();
    assert_eq!(e.field, "thread_diameter");
}

#[test]
fn several_hole_sizes_need_a_diameter() {
    let e = run(&mut plate(), json!({"body": "Body1", "tool_diameter": 8})).unwrap_err();
    assert_eq!(e.field, "diameter");
    assert!(e.reason.contains("Ø10 (1), Ø12 (2)"), "{}", e.reason);
    let e = run(&mut plate(), json!({"body": "Body1", "diameter": 7, "tool_diameter": 4})).unwrap_err();
    assert_eq!(e.field, "diameter");
    assert!(e.reason.contains("no Ø7 hole"), "{}", e.reason);
}

#[test]
fn the_tool_travels_above_every_body() {
    let mut host = plate();
    host.replies.get_mut("document.inspect").unwrap()["bodies"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "Clamp", "bbox": {"min": [70, 0, 0], "max": [90, 20, 40]}}));
    let g = gcode(&run(&mut host, json!({"body": "Body1", "diameter": 12, "tool_diameter": 8})).unwrap());
    assert!(g.contains("Z50") && !g.contains("Z20"), "the clamp stands to Z 40, so the tool travels at Z 50: {g}");
}

#[test]
fn the_work_zero_moves_every_bore() {
    let out = run(&mut plate(), json!({"body": "Body1", "diameter": 12, "tool_diameter": 8, "zero_x": -60, "zero_y": -40, "zero_z": 10})).unwrap();
    let arcs = arcs(&gcode(&out));
    for (_, x, y, _) in &arcs {
        let r = radius(*x, *y, 60.0, 40.0).min(radius(*x, *y, 60.0, 70.0));
        assert!((r - 2.0).abs() < 1e-6, "{x} {y}");
    }
    assert_eq!(out["holes"][0]["x"], 60.0);
    assert_eq!(out["holes"][0]["y"], 40.0);
    assert_eq!(out["holes"][0]["top"], 0.0);
}

#[test]
fn a_grouped_bore_ignores_the_other_kinds_fields() {
    let base = json!({"body": "Body1", "diameter": 12, "tool_diameter": 8});
    let mut helix = base.clone();
    helix["thread_diameter"] = json!(6);
    helix["left_hand"] = json!(true);
    assert_eq!(gcode(&run(&mut plate(), helix).unwrap()), gcode(&run(&mut plate(), base).unwrap()));

    let thread = json!({"body": "Body1", "kind": "thread", "pitch": 1.5, "thread_diameter": 10, "tool_diameter": 8});
    let mut threaded = thread.clone();
    threaded["climb"] = json!(false);
    threaded["stepdown"] = json!(2);
    assert_eq!(gcode(&run(&mut blind_plate(8.5, 4.0), threaded).unwrap()), gcode(&run(&mut blind_plate(8.5, 4.0), thread).unwrap()));
}

#[test]
fn a_thread_must_fit_the_model_hole() {
    // M10×1.5 has an ISO metric core hole of Ø8.376; a Ø8.5 hole is within 0.2 mm, Ø10 and
    // Ø7.5 are not.
    let m10 = json!({"body": "Body1", "kind": "thread", "pitch": 1.5, "thread_diameter": 10, "tool_diameter": 6});
    assert!(run(&mut blind_plate(8.5, 4.0), m10.clone()).is_ok());
    for hole in [10.0, 7.5] {
        let e = run(&mut blind_plate(hole, 4.0), m10.clone()).unwrap_err();
        assert_eq!(e.field, "thread_diameter");
        assert!(e.reason.contains("M10×1.5") && e.reason.contains("8.376"), "{}", e.reason);
        assert!(e.reason.contains(&format!("Ø{hole}")), "{}", e.reason);
    }
}

#[test]
fn a_tap_runs_a_rigid_tapping_cycle() {
    // M8×1.25 in a Ø6.8 core hole 10 deep, tapped at 500 rpm: the LinuxCNC post writes G33.1
    // with the pitch as K, from the clearance down to the floor at Z 0.
    let params = json!({"body": "Body1", "kind": "tap", "pitch": 1.25, "thread_diameter": 8, "tool_diameter": 8,
                        "tool_number": 5, "spindle_rpm": 500});
    let out = run(&mut blind_plate(6.8, 0.0), params.clone()).unwrap();
    let g = gcode(&out);
    assert!(g.contains("G33.1 Z0 K1.25"), "{g}");
    assert!(g.contains("S500"), "{g}");
    assert!(g.contains("(Tap M8x1.25: T5 D8 tap)"), "{g}");
    assert_eq!(out["holes"][0]["bottom"], 0.0);
    // A post without a rigid tapping cycle cannot tap: the field to change is the post.
    let mut grbl = params;
    grbl["post"] = json!("grbl");
    let e = run(&mut blind_plate(6.8, 0.0), grbl).unwrap_err();
    assert_eq!(e.field, "post");
}

#[test]
fn a_tap_never_runs_at_a_milling_speed() {
    // The ceiling is 2 × the highest starting spindle speed over MATERIALS for a tap of the
    // tool's diameter. M8 tap (Ø8): aluminium vc 80 × 0.3 = 24 m/min → rpm 24·1000/(π·8) = 954.93
    // → 955, the highest of all materials (steel 298, stainless 143, brass 597, plastic 477,
    // wood 716); ceiling 2 × 955 = 1910 1/min.
    let m8 = json!({"body": "Body1", "kind": "tap", "pitch": 1.25, "thread_diameter": 8, "tool_diameter": 8});
    // The dialog default 12000 1/min would feed 12000 × 1.25 = 15000 mm/min: refused, and the
    // reason names the thread and the ceiling.
    let e = run(&mut blind_plate(6.8, 0.0), m8.clone()).unwrap_err();
    assert_eq!(e.field, "spindle_rpm");
    assert!(e.reason.contains("M8x1,25") && e.reason.contains("1 910"), "{}", e.reason);
    // At 500 1/min (feed 500 × 1.25 = 625 mm/min) it posts as before.
    let mut ok = m8;
    ok["spindle_rpm"] = json!(500);
    let out = run(&mut blind_plate(6.8, 0.0), ok).unwrap();
    let g = gcode(&out);
    assert!(g.contains("G33.1 Z0 K1.25") && g.contains("S500"), "{g}");
    // M3 tap (Ø3): aluminium rpm 24·1000/(π·3) = 2546.48 → 2546, ceiling 2 × 2546 = 5092 1/min.
    // The Ø2.5 hole fits the M3×0.5 core hole Ø2.459 within 0.2 mm.
    let m3 = json!({"body": "Body1", "kind": "tap", "pitch": 0.5, "thread_diameter": 3, "tool_diameter": 3});
    let e = run(&mut blind_plate(2.5, 0.0), m3).unwrap_err();
    assert_eq!(e.field, "spindle_rpm");
    assert!(e.reason.contains("M3x0,5") && e.reason.contains("5 092"), "{}", e.reason);
}

#[test]
fn the_plan_posts_the_same_as_the_bore_entry() {
    let params = json!({"body": "Body1", "diameter": 12, "tool_diameter": 8});
    let input: BoreInput = crate::flat_input(params.clone(), BORE_KEYS).unwrap();
    let posted = crate::post_planned(model_bore_plan(&mut plate(), input).unwrap()).unwrap();
    assert_eq!(posted, run(&mut plate(), params).unwrap());
}

#[test]
fn the_positions_name_the_bores_to_machine() {
    let one = run(&mut plate(), json!({"body": "Body1", "diameter": 12, "tool_diameter": 8, "at": "0, 0"})).unwrap();
    assert_eq!(one["holes"].as_array().unwrap().len(), 1);
    assert_eq!(one["holes"][0]["x"], 0.0);
    assert_eq!(one["holes"][0]["y"], 0.0);
    let both = run(&mut plate(), json!({"body": "Body1", "diameter": 12, "tool_diameter": 8, "at": "0, 0; 0, 30"})).unwrap();
    assert_eq!(both["holes"].as_array().unwrap().len(), 2);
    // A point that hits no hole names itself; two sizes among the listed holes need a diameter.
    let e = run(&mut plate(), json!({"body": "Body1", "diameter": 12, "tool_diameter": 8, "at": "10, 10"})).unwrap_err();
    assert_eq!(e.field, "at");
    assert!(e.reason.contains("X10 Y10"), "{}", e.reason);
    let e = run(&mut plate(), json!({"body": "Body1", "tool_diameter": 8, "at": "0, 0; 30, 0"})).unwrap_err();
    assert_eq!(e.field, "diameter");
    // The same positions plan the same program twice.
    fn planned(params: &Value) -> String {
        let input: BoreInput = crate::flat_input(params.clone(), BORE_KEYS).unwrap();
        serde_json::to_string(&crate::post_planned(model_bore_plan(&mut plate(), input).unwrap()).unwrap()).unwrap()
    }
    let params = json!({"body": "Body1", "diameter": 12, "tool_diameter": 8, "at": "0, 0; 0, 30"});
    assert_eq!(planned(&params), planned(&params));
    assert_eq!(planned(&params), serde_json::to_string(&run(&mut plate(), params).unwrap()).unwrap());
}

#[test]
fn the_model_gives_the_depth_and_the_dialog_gives_the_rest() {
    // `top` and `depth` come from each bore, not from the call.
    let e = run(&mut plate(), json!({"body": "Body1", "tool_diameter": 8, "top": 0})).unwrap_err();
    assert_eq!(e.field, "params");
}
