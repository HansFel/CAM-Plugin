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

/// A straight edge from `a` to `b`, with its mid and length (a vertical one has length 0 in XY,
/// as only its ends matter here).
fn edge(index: usize, name: &str, a: [f64; 3], b: [f64; 3]) -> Value {
    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0];
    let length = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    json!({"index": index, "name": name, "mid": mid, "length": length, "start": a, "end": b})
}

/// A step as SolidCraft 0.54 names its edges (`plugin/tests/fixtures/stufe.json`): a block
/// 60 × 30 from Z 0 to Z 10, its top `F1:+z` from X 20 to 60, with a block 20 × 30 on its left
/// reaching to Z 20 (top `F2:+z`); between the two tops the wall `F2:+x` at X 20. The front
/// `F1:-y` and back `F1:+y` are one L-shaped face each, from Z 0 up to Z 20 on the left only.
/// With `clamp`, a clamp to Z 25 two millimetres right of the step, from Y 10 to Y 20.
fn step(clamp: bool) -> Recorded {
    let edges = vec![
        edge(0, "F1:+x|F1:-y", [60.0, 0.0, 0.0], [60.0, 0.0, 10.0]),
        edge(1, "F1:+x|F1:-z", [60.0, 0.0, 0.0], [60.0, 30.0, 0.0]),
        edge(2, "F1:+x|F1:+y", [60.0, 30.0, 0.0], [60.0, 30.0, 10.0]),
        edge(3, "F1:+x|F1:+z", [60.0, 0.0, 10.0], [60.0, 30.0, 10.0]),
        edge(4, "F1:-x|F1:-z", [0.0, 30.0, 0.0], [0.0, 0.0, 0.0]),
        edge(5, "F1:+y|F1:-z", [60.0, 30.0, 0.0], [0.0, 30.0, 0.0]),
        edge(6, "F1:-y|F1:-z", [0.0, 0.0, 0.0], [60.0, 0.0, 0.0]),
        edge(7, "F1:+z|F2:+x", [20.0, 0.0, 10.0], [20.0, 30.0, 10.0]),
        edge(8, "F1:+z|F1:-y", [20.0, 0.0, 10.0], [60.0, 0.0, 10.0]),
        edge(9, "F1:+y|F1:+z", [60.0, 30.0, 10.0], [20.0, 30.0, 10.0]),
        edge(10, "F1:+y|F1:-x", [0.0, 30.0, 0.0], [0.0, 30.0, 20.0]),
        edge(11, "F1:-x|F1:-y", [0.0, 0.0, 0.0], [0.0, 0.0, 20.0]),
        edge(12, "F1:-x|F2:+z", [0.0, 30.0, 20.0], [0.0, 0.0, 20.0]),
        edge(13, "F1:-y|F2:+z", [0.0, 0.0, 20.0], [20.0, 0.0, 20.0]),
        edge(14, "F2:+x|F2:+z", [20.0, 0.0, 20.0], [20.0, 30.0, 20.0]),
        edge(15, "F1:+y|F2:+z", [20.0, 30.0, 20.0], [0.0, 30.0, 20.0]),
        edge(16, "F1:-y|F2:+x", [20.0, 0.0, 10.0], [20.0, 0.0, 20.0]),
        edge(17, "F1:+y|F2:+x", [20.0, 30.0, 10.0], [20.0, 30.0, 20.0]),
    ];
    let mut bodies = vec![json!({"name": "Body1", "bbox": {"min": [0, 0, 0], "max": [60, 30, 20]}})];
    if clamp {
        bodies.push(json!({"name": "Clamp", "bbox": {"min": [62, 10, 0], "max": [70, 20, 25]}}));
    }
    Recorded {
        replies: BTreeMap::from([("document.inspect".to_owned(), json!({"bodies": bodies})), ("model.edges".to_owned(), json!({"edges": edges}))]),
        calls: Vec::new(),
    }
}

/// The feed moves' ends at the face's height (Z 10, the work zero at 0).
fn ends_at_face(g: &str) -> Vec<(f64, f64)> {
    let (mut z, mut feeding) = (f64::NAN, false);
    let (mut x, mut y) = (0.0, 0.0);
    let mut out = Vec::new();
    for line in g.lines() {
        let line = line.split(['(', ';']).next().unwrap_or("");
        match word(line, 'G').map(|g| g as i64) {
            Some(0) => feeding = false,
            Some(1..=3) => feeding = true,
            _ => {}
        }
        x = word(line, 'X').unwrap_or(x);
        y = word(line, 'Y').unwrap_or(y);
        z = word(line, 'Z').unwrap_or(z);
        if feeding && (z - 10.0).abs() < 1e-6 && (word(line, 'X').is_some() || word(line, 'Y').is_some()) {
            out.push((x, y));
        }
    }
    out
}

#[test]
fn a_picked_face_is_overrun_at_its_open_edges_and_stays_off_the_wall() {
    let mut host = step(false);
    let out = run(&mut host, json!({"body": "Body1", "faces": ["F1:+z"], "tool_diameter": 10, "stepover": 7})).unwrap();
    assert_eq!(out["faces"], json!(["F1:+z"]));
    assert!(out.get("warnings").is_none(), "{out}");
    let ends = ends_at_face(&gcode(&out));
    assert!(!ends.is_empty());
    // The tool's edge on the wall (X 20), never past it; the open edges overrun by radius 5
    // plus the default overrun 5 (half the tool).
    let xs: Vec<f64> = ends.iter().filter(|e| (0.0..=30.0).contains(&e.1)).map(|e| e.0).collect();
    let low = xs.iter().copied().fold(f64::INFINITY, f64::min);
    let high = ends.iter().map(|e| e.0).fold(f64::NEG_INFINITY, f64::max);
    assert!((low - 25.0).abs() < 1e-3, "at the wall: X {low}");
    assert!((high - 70.0).abs() < 1e-3, "past the right edge: X {high}");
    // Lanes along Y: past the open front and back (Y 0 and 30) by radius plus overrun, though
    // the front and back faces rise beside the high block.
    let out = run(&mut step(false), json!({"body": "Body1", "faces": ["F1:+z"], "tool_diameter": 10, "stepover": 7, "direction": "y"})).unwrap();
    let ends = ends_at_face(&gcode(&out));
    let low_y = ends.iter().map(|e| e.1).fold(f64::INFINITY, f64::min);
    let high_y = ends.iter().map(|e| e.1).fold(f64::NEG_INFINITY, f64::max);
    assert!((low_y + 10.0).abs() < 1e-3 && (high_y - 40.0).abs() < 1e-3, "Y {low_y} to {high_y}");
    // Beside the wall the lane keeps 5 from the high block's corners (20, 0) and (20, 30).
    for (x, y) in &ends {
        let corner = (x - 20.0).hypot(y - 0.0).min((x - 20.0).hypot(y - 30.0));
        assert!(*x >= 25.0 - 1e-3 || corner >= 5.0 - 1e-3, "X {x} Y {y}");
    }
    // Top 1 mm above the face (Z 11), the travel above the high block (Z 20 + 10).
    assert_eq!(out["top"], json!(11.0));
    assert_eq!(out["clearance"], json!(30.0));
}

#[test]
fn a_clamp_beside_a_picked_face_shortens_the_overrun_and_warns() {
    let mut host = step(true);
    let out = run(&mut host, json!({"body": "Body1", "faces": ["F1:+z"], "tool_diameter": 10, "stepover": 7, "keep_clear": 1})).unwrap();
    assert_eq!(out["keep_clear_of"], json!(["Clamp"]));
    let warning = out["warnings"][0].as_str().unwrap();
    assert!(warning.starts_with("Überlauf an "), "{warning}");
    let ends = ends_at_face(&gcode(&out));
    // Lanes beside the clamp (Y 10 − 6 to 20 + 6) stop at X 56 (62 − radius 5 − 1).
    for (x, y) in &ends {
        let dx = (62.0 - x).max(x - 70.0).max(0.0);
        let dy = (10.0 - y).max(y - 20.0).max(0.0);
        assert!(dx.hypot(dy) >= 6.0 - 1e-3, "the tool comes within {} of the clamp at X {x} Y {y}", dx.hypot(dy));
    }
    assert!(ends.iter().any(|e| (e.0 - 56.0).abs() < 1e-3 && (10.0..=20.0).contains(&e.1)));
    // A clamp kept no gap from comes nearer.
    let out = run(&mut step(true), json!({"body": "Body1", "faces": ["F1:+z"], "tool_diameter": 10, "stepover": 7, "keep_clear": 0})).unwrap();
    assert!(ends_at_face(&gcode(&out)).iter().any(|e| (e.0 - 57.0).abs() < 1e-3));
}

#[test]
fn the_round_along_the_edges_and_its_refusals() {
    let plain = run(&mut step(false), json!({"body": "Body1", "faces": ["F1:+z"], "tool_diameter": 10})).unwrap();
    let round = run(&mut step(false), json!({"body": "Body1", "faces": ["F1:+z"], "tool_diameter": 10, "finish_edges": true})).unwrap();
    let (a, b) = (ends_at_face(&gcode(&plain)), ends_at_face(&gcode(&round)));
    assert!(b.len() > a.len());
    // The round runs 5 inside the outline: its corners at (25, 5), (55, 5), (55, 25), (25, 25).
    for corner in [(25.0, 5.0), (55.0, 5.0), (55.0, 25.0), (25.0, 25.0)] {
        assert!(b.iter().any(|e| (e.0 - corner.0).abs() < 1e-3 && (e.1 - corner.1).abs() < 1e-3), "{corner:?}");
    }
    // A face that is not level, a round on the whole body.
    let e = run(&mut step(false), json!({"body": "Body1", "faces": ["F2:+x"], "tool_diameter": 10})).unwrap_err();
    assert_eq!(e.field, "faces");
    let e = run(&mut plate(false), json!({"body": "Body1", "tool_diameter": 6, "finish_edges": true})).unwrap_err();
    assert_eq!(e.field, "finish_edges");
}

/// Where each feed move ends, with its Z, modal values carried over.
fn feed_ends_3d(g: &str) -> Vec<[f64; 3]> {
    let (mut p, mut feeding) = ([0.0; 3], false);
    let mut out = Vec::new();
    for line in g.lines() {
        let line = line.split(['(', ';']).next().unwrap_or("");
        match word(line, 'G').map(|g| g as i64) {
            Some(0) => feeding = false,
            Some(1..=3) => feeding = true,
            _ => {}
        }
        let given = ['X', 'Y', 'Z'].map(|c| word(line, c));
        for (k, v) in given.iter().enumerate() {
            p[k] = v.unwrap_or(p[k]);
        }
        if feeding && given.iter().any(Option::is_some) {
            out.push(p);
        }
    }
    out
}

#[test]
fn faces_at_two_heights_are_faced_one_after_the_other_from_the_top_down() {
    // Picked low face first: the order of the picks does not matter.
    let out = run(&mut step(false), json!({"body": "Body1", "faces": ["F1:+z", "F2:+z"], "tool_diameter": 10, "stepover": 7})).unwrap();
    assert_eq!(out["levels"].as_array().map(Vec::len), Some(2), "{out}");
    assert_eq!(out["bottom"], json!(10.0));
    let ends = feed_ends_3d(&gcode(&out));
    let at = |z: f64| ends.iter().filter(|p| (p[2] - z).abs() < 1e-6).collect::<Vec<_>>();
    let (high, low) = (at(20.0), at(10.0));
    assert!(!high.is_empty() && !low.is_empty());
    // The top face first: its last cut comes before the low face's first.
    let last_high = ends.iter().rposition(|p| (p[2] - 20.0).abs() < 1e-6).unwrap();
    let first_low = ends.iter().position(|p| (p[2] - 10.0).abs() < 1e-6).unwrap();
    assert!(last_high < first_low);
    // The top face (X 0 to 20) has no wall: past X 0 and X 20 by radius plus overrun.
    let xs = |v: &[&[f64; 3]]| (v.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min), v.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max));
    let (lo, hi) = xs(&high);
    assert!((lo + 10.0).abs() < 1e-3 && (hi - 30.0).abs() < 1e-3, "top face X {lo} to {hi}");
    // The low face still stops at the step's wall and overruns its open edge.
    let (lo, hi) = xs(&low);
    assert!((lo - 25.0).abs() < 1e-3 && (hi - 70.0).abs() < 1e-3, "low face X {lo} to {hi}");
}

/// A plate 60 × 60 to Z 10 (top `F2:top`) with a square boss 20 to 40 up to Z 25, its top edge
/// chamfered 3 mm, named the way SolidCraft 0.59 names a chamfer: the chamfer's face
/// `F14:blend(F8:side|F8:top)` after the two faces it replaced, its edges with the boss's top at
/// Z 25 and with the boss's side at Z 22.
fn chamfered_boss() -> Recorded {
    let blend = "F14:blend(F8:side|F8:top)";
    let square = |lo: f64, hi: f64, z: f64| [[lo, lo, z], [hi, lo, z], [hi, hi, z], [lo, hi, z]];
    let mut edges: Vec<Value> = Vec::new();
    fn ring(name: &str, c: [[f64; 3]; 4], edges: &mut Vec<Value>) {
        for i in 0..4 {
            edges.push(edge(edges.len(), name, c[i], c[(i + 1) % 4]));
        }
    }
    ring(&format!("{blend}|F8:top"), square(23.0, 37.0, 25.0), &mut edges);
    ring(&format!("{blend}|F8:side"), square(20.0, 40.0, 22.0), &mut edges);
    ring("F2:top|F8:side", square(20.0, 40.0, 10.0), &mut edges);
    ring("F2:side|F2:top", square(0.0, 60.0, 10.0), &mut edges);
    ring("F2:side|F2:start", square(0.0, 60.0, 0.0), &mut edges);
    let (low, high) = (square(20.0, 40.0, 22.0), square(23.0, 37.0, 25.0));
    for (a, b) in low.iter().zip(&high) {
        edges.push(edge(edges.len(), blend, *a, *b));
    }
    for c in square(20.0, 40.0, 10.0) {
        edges.push(edge(edges.len(), "F8:side", c, [c[0], c[1], 22.0]));
    }
    for c in square(0.0, 60.0, 0.0) {
        edges.push(edge(edges.len(), "F2:side", c, [c[0], c[1], 10.0]));
    }
    let bodies = vec![json!({"name": "Body1", "bbox": {"min": [0, 0, 0], "max": [60, 60, 25]}})];
    Recorded {
        replies: BTreeMap::from([("document.inspect".to_owned(), json!({"bodies": bodies})), ("model.edges".to_owned(), json!({"edges": edges}))]),
        calls: Vec::new(),
    }
}

/// FCam 0.55.1: the top of a chamfered boss is faced at its own height. FCam split an edge's
/// name at every `|`, so the chamfer's lower edge `F14:blend(F8:side|F8:top)|F8:side` seemed to
/// lie on `F8:top)`, which contained the picked `F8:top`: "die gewählten Flächen liegen nicht
/// auf einer Höhe (Z 25 und Z 22)".
#[test]
fn the_top_of_a_chamfered_boss_is_faced_at_its_own_height() {
    let out = run(&mut chamfered_boss(), json!({"body": "Body1", "faces": ["F8:top"], "tool_diameter": 10, "stepover": 7})).unwrap();
    assert_eq!(out["faces"], json!(["F8:top"]));
    assert!(out.get("levels").is_none(), "one height: {out}");
    assert_eq!(out["bottom"], json!(25.0));
    let ends = feed_ends_3d(&gcode(&out));
    assert!(!ends.is_empty());
    // Every cut at or above the boss's top: nothing at the chamfer's foot (Z 22).
    let lowest = ends.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    assert!((lowest - 25.0).abs() < 1e-6, "lowest cut Z {lowest}");
    // The top (23 to 37) has no wall: overrun by radius 5 plus 5 on every side.
    let at_top: Vec<&[f64; 3]> = ends.iter().filter(|p| (p[2] - 25.0).abs() < 1e-6).collect();
    let lo = at_top.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let hi = at_top.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
    assert!((lo - 13.0).abs() < 1e-3 && (hi - 47.0).abs() < 1e-3, "X {lo} to {hi}");
}
