//! `model-face` against a recorded design: a 40 × 20 × 5 plate from Z 5 to Z 10, and a clamp
//! standing to Z 25 beside it. The exact `document.inspect` reply is the one the host gives with
//! `bodies: true` and `measure: true`.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{FaceInput, face_plan};
use crate::{EntryError, Host, execute_with};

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

fn plate(clamp: bool) -> Recorded {
    let mut bodies = vec![json!({"name": "Body1", "bbox": {"min": [-20, -10, 5], "max": [20, 10, 10]}})];
    if clamp {
        bodies.push(json!({"name": "Clamp", "bbox": {"min": [30, 0, 0], "max": [40, 20, 25]}}));
    }
    Recorded { replies: BTreeMap::from([("document.inspect".to_owned(), json!({"bodies": bodies}))]), calls: Vec::new() }
}

fn run(host: &mut Recorded, params: Value) -> Result<Value, EntryError> {
    execute_with(host, "model-face", &params.to_string()).map(|text| serde_json::from_str(&text).unwrap())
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
fn the_lanes_cover_the_body_box_plus_the_overrun() {
    let out = run(&mut plate(false), json!({"body": "Body1", "depth": 2, "margin": 1, "tool_diameter": 6})).unwrap();
    let g = gcode(&out);
    let ends = feed_ends(&g);
    assert!(!ends.is_empty(), "{g}");
    let min_x = ends.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
    let max_x = ends.iter().map(|e| e.0).fold(f64::NEG_INFINITY, f64::max);
    let min_y = ends.iter().map(|e| e.1).fold(f64::INFINITY, f64::min);
    let max_y = ends.iter().map(|e| e.1).fold(f64::NEG_INFINITY, f64::max);
    // The body is [-20, 20] × [-10, 10]; margin 1 makes the stock [-21, 21] × [-11, 11].
    // The default overrun is half the Ø6 tool (3 mm), and the tool edge must clear every side.
    assert!((min_x - (-21.0 - 3.0 - 3.0)).abs() < 1e-6, "the first lane starts clear of the stock: {min_x}");
    assert!((max_x - (21.0 + 3.0 + 3.0)).abs() < 1e-6, "the last lane ends clear of the stock: {max_x}");
    assert!(min_y - 3.0 <= -11.0 - 3.0 + 1e-6, "the first lane's edge clears the stock in Y: {min_y}");
    assert!(max_y + 3.0 >= 11.0 + 3.0 - 1e-6, "the last lane's edge clears the stock in Y: {max_y}");
}

#[test]
fn the_last_pass_is_at_the_finished_height() {
    let out = run(&mut plate(false), json!({"body": "Body1", "stock_top": 1, "depth": 2, "tool_diameter": 6})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("Z8"), "the body's top is Z 10, 2 mm below it is Z 8: {g}");
    assert_eq!(out["top"], 11.0);
    assert_eq!(out["bottom"], 8.0);
}

#[test]
fn the_clearance_is_above_every_body_not_just_the_one_faced() {
    let out = run(&mut plate(true), json!({"body": "Body1", "depth": 2, "tool_diameter": 6})).unwrap();
    let g = gcode(&out);
    assert!(g.contains("G0 Z35"), "the clamp stands to Z 25, so the tool travels at Z 35: {g}");
    assert_eq!(out["clearance"], 35.0);
}

#[test]
fn the_work_zero_moves_the_stock_and_the_cut() {
    let out =
        run(&mut plate(false), json!({"body": "Body1", "depth": 2, "margin": 1, "tool_diameter": 6, "zero_x": -20, "zero_y": -10, "zero_z": 10}))
            .unwrap();
    // The stock's model box is [-21, 21] × [-11, 11] at Z 10; with the zero 1 mm inside its
    // front-left top corner it is [-1, 41] × [-1, 21] at Z 0.
    assert_eq!(out["stock"], json!({"min": [-1.0, -1.0], "max": [41.0, 21.0]}));
    assert_eq!(out["top"], 1.0);
    assert_eq!(out["bottom"], -2.0);
    assert!(gcode(&out).contains("Z-2"));
}

#[test]
fn bad_input_names_its_field() {
    let bad = |p: Value| run(&mut plate(false), p).unwrap_err().field;
    assert_eq!(bad(json!({"body": "Body1", "tool_diameter": 6, "stock_top": -1})), "stock_top");
    assert_eq!(bad(json!({"body": "Body1", "tool_diameter": 6, "depth": -1})), "depth");
    assert_eq!(bad(json!({"body": "Body1", "tool_diameter": 6, "margin": -1})), "margin");
    assert_eq!(bad(json!({"body": "Body1", "tool_diameter": 0})), "tool_diameter");
    assert_eq!(bad(json!({"body": "Body1", "tool_diameter": 6, "stepover": 7})), "stepover");
    assert_eq!(bad(json!({"body": "Body1", "tool_diameter": 6, "overrun": -1})), "overrun");
    assert_eq!(bad(json!({"body": "Body1", "tool_diameter": 6, "stepdown": 0})), "stepdown");
    assert_eq!(bad(json!({"body": "Body1", "tool_diameter": 6, "feed": 0})), "feed");
    assert_eq!(bad(json!({"body": "Body1", "tool_diameter": 6, "spindle_rpm": 0})), "spindle_rpm");
    assert_eq!(bad(json!({"body": "Body1", "tool_diameter": 6, "stock_top": 0, "depth": 0})), "stock_top");
    assert_eq!(bad(json!({"body": "Body1", "tool_diameter": 6, "spare": 1})), "params");
}

#[test]
fn a_body_without_a_box_is_a_failed_document_inspect() {
    let mut host = plate(false);
    host.replies.insert("document.inspect".into(), json!({"bodies": [{"name": "Body1"}]}));
    let e = run(&mut host, json!({"body": "Body1", "tool_diameter": 6})).unwrap_err();
    assert_eq!(e.command.as_deref(), Some("document.inspect"));
    assert!(e.reason.contains("bounding box"), "{e:?}");
}

#[test]
fn a_missing_body_names_the_body() {
    let e = run(&mut plate(false), json!({"body": "Nope", "tool_diameter": 6})).unwrap_err();
    assert_eq!((e.field.as_str(), e.command.as_deref()), ("body", None));
    assert!(e.reason.contains("Nope"), "{e:?}");
}

#[test]
fn the_job_tools_real_flute_length_reaches_the_facing_plan() {
    let params = json!({"body": "Body1", "stock_top": 1, "depth": 2, "tool_diameter": 6, "flute_length": 20});
    assert!(super::FACE_KEYS.contains(&"flute_length"), "the job must fill the real tool's flute length");
    let input: FaceInput = serde_json::from_value(params).unwrap();
    let planned = face_plan(&mut plate(false), input).unwrap();
    assert_eq!(planned.program.operations[0].tool.flute_length, 20.0);
}

#[test]
fn the_plan_posts_the_same_as_the_face_entry() {
    let params = json!({"body": "Body1", "stock_top": 1, "depth": 2, "margin": 1, "tool_diameter": 6});
    let input: FaceInput = serde_json::from_value(params.clone()).unwrap();
    let posted = crate::post_planned(face_plan(&mut plate(false), input).unwrap()).unwrap();
    assert_eq!(posted, run(&mut plate(false), params).unwrap());
}

#[test]
fn a_corner_radius_end_mill_faces_with_lanes_no_wider_than_its_flat() {
    let lanes = |params: Value| {
        let out = run(&mut plate(false), params).unwrap();
        let mut ys: Vec<i64> = feed_ends(&gcode(&out)).iter().map(|e| (e.1 * 1000.0).round() as i64).collect();
        ys.sort_unstable();
        ys.dedup();
        ys
    };
    // Ø10 flat: 70 % gives 7 mm lanes; with R4 the flat is 2 mm, so the lanes are 2 mm apart.
    let flat = lanes(json!({"body": "Body1", "depth": 1, "tool_diameter": 10}));
    let bull = lanes(json!({"body": "Body1", "depth": 1, "tool_diameter": 10, "corner_radius": 4}));
    assert!(bull.len() > flat.len(), "{bull:?} {flat:?}");
    assert!(bull.windows(2).all(|w| w[1] - w[0] <= 2000), "{bull:?}");
    let e = run(&mut plate(false), json!({"body": "Body1", "tool_diameter": 10, "corner_radius": 4, "stepover": 3})).unwrap_err();
    assert_eq!(e.field, "stepover");
    let e = run(&mut plate(false), json!({"body": "Body1", "tool_diameter": 10, "corner_radius": 5})).unwrap_err();
    assert_eq!(e.field, "corner_radius");
    let e = run(&mut plate(false), json!({"body": "Body1", "tool_diameter": 10, "corner_radius": 6})).unwrap_err();
    assert_eq!(e.field, "corner_radius");
}

#[test]
fn the_strategy_and_the_direction_reach_the_program() {
    let base = json!({"body": "Body1", "depth": 1, "tool_diameter": 6});
    let with = |extra: Value| {
        let mut p = base.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        gcode(&run(&mut plate(false), p).unwrap())
    };
    // Along Y: every cutting lane keeps its X and the lanes reach past the stock in Y
    // ([-10, 10] plus the Ø6 tool's radius and its 3 mm overrun).
    let along_y = feed_ends(&with(json!({"direction": "y"})));
    let max_y = along_y.iter().map(|e| e.1).fold(f64::NEG_INFINITY, f64::max);
    assert!((max_y - 16.0).abs() < 1e-6, "{along_y:?}");
    // One-way: every lane is cut in the same direction, so there are as many lanes as plunges
    // and the program goes up between them.
    let one_way = with(json!({"strategy": "one-way"}));
    let zigzag = with(json!({}));
    let rapids = |g: &str| g.lines().filter(|l| l.trim_start().starts_with("G0")).count();
    assert!(rapids(&one_way) > rapids(&zigzag) + 2, "one-way goes back above the stock:\n{one_way}");
    // The spirals cut rings: the program differs from the lanes and from each other.
    let (inward, outward) = (with(json!({"strategy": "spiral-in"})), with(json!({"strategy": "spiral-out"})));
    assert!(inward != zigzag && outward != zigzag && inward != outward);
    // An angle only with `direction` `angle`; out of range is refused on its field.
    assert_ne!(with(json!({"direction": "angle", "angle": 30})), zigzag);
    let err = run(&mut plate(false), json!({"body": "Body1", "depth": 1, "tool_diameter": 6, "direction": "angle", "angle": 400})).unwrap_err();
    assert_eq!(err.field, "angle");
    let err = run(&mut plate(false), json!({"body": "Body1", "depth": 1, "tool_diameter": 6, "strategy": "spiral"})).unwrap_err();
    assert!(err.reason.contains("spiral-in"), "the refusal names the strategies: {err:?}");
}
