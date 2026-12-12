//! `model_edges` against a fake host answering `model.edges` and `document.inspect` with fixed
//! rows. Expected values are worked out by hand from the edge rows.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{EntryError, Host};

use super::{FaceRow, MODEL_EDGES_KEYS, ModelEdgesInput, cylinder_seg, edge_seg, model_edges};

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

/// A straight edge from `a` to `b` at model Z, with its mid and length.
fn line_edge(index: usize, name: &str, a: [f64; 3], b: [f64; 3]) -> Value {
    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0];
    let length = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
    json!({"index": index, "name": name, "mid": mid, "length": length, "start": a, "end": b})
}

/// The four line edges of a 40 × 30 rectangle's top face at Z 10.
fn rect_face_edges() -> Vec<Value> {
    vec![
        line_edge(0, "Extrude1.end|Extrude1.side0", [0.0, 0.0, 10.0], [40.0, 0.0, 10.0]),
        line_edge(1, "Extrude1.end|Extrude1.side1", [40.0, 0.0, 10.0], [40.0, 30.0, 10.0]),
        line_edge(2, "Extrude1.end|Extrude1.side2", [40.0, 30.0, 10.0], [0.0, 30.0, 10.0]),
        line_edge(3, "Extrude1.end|Extrude1.side3", [0.0, 30.0, 10.0], [0.0, 0.0, 10.0]),
    ]
}

fn host_with(edges: Vec<Value>) -> Recorded {
    Recorded {
        replies: BTreeMap::from([
            ("model.edges".to_owned(), json!({"body": "Body1", "edges": edges})),
            ("document.inspect".to_owned(), json!({"bodies": [{"name": "Body1", "bbox": {"min": [-60, -40, 0], "max": [60, 40, 10]}}]})),
        ]),
        calls: Vec::new(),
    }
}

fn run(host: &mut Recorded, params: Value) -> Result<Value, EntryError> {
    let input: ModelEdgesInput = crate::flat_input(params, MODEL_EDGES_KEYS)?;
    model_edges(host, input)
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

/// A sketch of the same 40 × 30 rectangle at Z 10, for comparing with the `sketch` entry.
fn sketch_host() -> Recorded {
    let plane = json!({"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let curves = vec![
        json!({"id": "l1", "type": "line", "construction": false, "start_at": [0.0, 0.0], "end_at": [40.0, 0.0]}),
        json!({"id": "l2", "type": "line", "construction": false, "start_at": [40.0, 0.0], "end_at": [40.0, 30.0]}),
        json!({"id": "l3", "type": "line", "construction": false, "start_at": [40.0, 30.0], "end_at": [0.0, 30.0]}),
        json!({"id": "l4", "type": "line", "construction": false, "start_at": [0.0, 30.0], "end_at": [0.0, 0.0]}),
    ];
    let reply = json!({"id": 10, "name": "S", "status": "solved", "dof": 0, "plane": plane, "curves": curves,
                       "profiles": [{"index": 0, "area_mm2": 1200.0, "curves": ["l1", "l2", "l3", "l4"], "holes": []}], "points": []});
    let mut host = host_with(vec![]);
    host.replies.insert("sketch.inspect".to_owned(), reply);
    host
}

#[test]
fn a_face_gives_the_same_toolpath_as_the_sketch_entry_on_the_same_rectangle() {
    let mut host = host_with(rect_face_edges());
    let out = run(&mut host, json!({"body": "Body1", "face": "Extrude1.end", "depth": 5, "tool_diameter": 6})).unwrap();
    assert_eq!(out["face"], "Extrude1.end");
    let edges_ends = feed_ends(&gcode(&out));
    assert!(!edges_ends.is_empty());
    // The Ø6 contour runs 3 mm outside the 40 × 30 rectangle.
    let min_x = edges_ends.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
    let max_x = edges_ends.iter().map(|e| e.0).fold(f64::NEG_INFINITY, f64::max);
    let min_y = edges_ends.iter().map(|e| e.1).fold(f64::INFINITY, f64::min);
    let max_y = edges_ends.iter().map(|e| e.1).fold(f64::NEG_INFINITY, f64::max);
    assert!(
        (min_x + 3.0).abs() < 1e-9 && (max_x - 43.0).abs() < 1e-9 && (min_y + 3.0).abs() < 1e-9 && (max_y - 33.0).abs() < 1e-9,
        "{min_x} {max_x} {min_y} {max_y}"
    );
    // The same program the sketch entry gives for the same rectangle at Z 10.
    let mut sk = sketch_host();
    let sketch_out = crate::execute_with(&mut sk, "sketch", &json!({"sketch": "S", "depth": 5, "tool_diameter": 6}).to_string()).unwrap();
    let sketch_out: Value = serde_json::from_str(&sketch_out).unwrap();
    assert_eq!(edges_ends, feed_ends(&gcode(&sketch_out)), "same toolpath as the sketch entry");
}

#[test]
fn an_arc_edge_is_the_circle_through_its_three_points() {
    // From (10, 0) via (7.0711, 7.0711) to (0, 10): the circle around (0, 0) with radius 10, a 90°
    // arc of length 10 · π/2 = 15.70796.
    let row: super::EdgeRow = serde_json::from_value(json!({
        "index": 1, "name": "Extrude1.end|Extrude1.side4", "mid": [7.0710678, 7.0710678, 10.0],
        "length": 15.707963, "start": [10.0, 0.0, 10.0], "end": [0.0, 10.0, 10.0]
    }))
    .unwrap();
    let seg = edge_seg(&row).unwrap();
    let solidcore_record::Seg2::Arc { center, radius, sweep, .. } = seg else { panic!("an arc: {seg:?}") };
    assert!((center.x - 0.0).abs() < 1e-6 && (center.y - 0.0).abs() < 1e-6 && (radius - 10.0).abs() < 1e-6, "{center:?} r {radius}");
    assert!((sweep.abs() - std::f64::consts::FRAC_PI_2).abs() < 1e-6, "90° arc: {sweep}");
    // With length 16 instead of 15.70796 nothing fits: refused naming the index.
    let mut bad = row.clone();
    bad.length = 16.0;
    let e = edge_seg(&bad).unwrap_err();
    assert_eq!(e.field, "edges");
    assert!(e.reason.contains("Kante 1"), "{}", e.reason);
}

#[test]
fn a_full_circle_becomes_an_island_of_the_pocket() {
    // A circle of radius 5: start = end (25, 15), mid (15, 15), so centre (20, 15), length 2π·5
    // = 31.41593, on the same face as the rectangle.
    let mut edges = rect_face_edges();
    edges.push(json!({"index": 4, "name": "F9:bore:side:0|Extrude1.end#2", "mid": [15.0, 15.0, 10.0],
                       "length": 31.415927, "start": [25.0, 15.0, 10.0], "end": [25.0, 15.0, 10.0]}));
    let mut host = host_with(edges);
    let out = run(&mut host, json!({"body": "Body1", "face": "Extrude1.end", "kind": "pocket", "depth": 5, "tool_diameter": 6})).unwrap();
    // The pocket leaves the island: the tool centre stays a tool radius (3 mm) off its wall of
    // radius 5, so never closer than 8 mm to (20, 15).
    for (x, y) in feed_ends(&gcode(&out)) {
        assert!((x - 20.0).hypot(y - 15.0) >= 8.0 - 1e-6, "the cut comes within the island at {x} {y}");
    }
}

#[test]
fn picked_outlines_side_by_side_are_each_cut_not_one_the_island_of_the_other() {
    // The 40 × 30 rectangle and beside it a circle of radius 25 around (100, 15) (start = end
    // (125, 15), mid (75, 15), length 2π·25), larger than the rectangle. Up to 0.43.0 the largest
    // loop was the outline and the rectangle its "island", so the outside contour cut the circle only.
    let mut edges = rect_face_edges();
    edges.push(json!({"index": 4, "name": "F9:side:c1|F9:top", "mid": [75.0, 15.0, 10.0],
                       "length": 157.07963267948966, "start": [125.0, 15.0, 10.0], "end": [125.0, 15.0, 10.0]}));
    let out = run(&mut host_with(edges), json!({"body": "Body1", "edges": "4, 0", "depth": 5, "tool_diameter": 6})).unwrap();
    let ends = feed_ends(&gcode(&out));
    // Ø6 outside: the rectangle's path at x −3 … 43, y −3 … 33; the circle's at radius 28.
    let on_rect: Vec<_> = ends.iter().filter(|(x, _)| *x < 50.0).collect();
    let on_circle: Vec<_> = ends.iter().filter(|(x, _)| *x > 50.0).collect();
    assert!(!on_rect.is_empty() && !on_circle.is_empty(), "both outlines are cut: {ends:?}");
    for (x, y) in &on_circle {
        assert!(((x - 100.0).hypot(y - 15.0) - 28.0).abs() < 1e-3, "circle path at {x} {y}");
    }
    let min_x = on_rect.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
    let max_x = on_rect.iter().map(|e| e.0).fold(f64::NEG_INFINITY, f64::max);
    let min_y = on_rect.iter().map(|e| e.1).fold(f64::INFINITY, f64::min);
    let max_y = on_rect.iter().map(|e| e.1).fold(f64::NEG_INFINITY, f64::max);
    assert!(
        (min_x + 3.0).abs() < 1e-9 && (max_x - 43.0).abs() < 1e-9 && (min_y + 3.0).abs() < 1e-9 && (max_y - 33.0).abs() < 1e-9,
        "rectangle path {min_x} {max_x} {min_y} {max_y}"
    );
    // A loop inside an outline stays its island, also when picked: the circle of radius 5 inside
    // the rectangle is cut from outside the rectangle's pocket, never into it.
    let mut edges = rect_face_edges();
    edges.push(json!({"index": 4, "name": "F9:bore:side:0|Extrude1.end#2", "mid": [15.0, 15.0, 10.0],
                       "length": 31.415927, "start": [25.0, 15.0, 10.0], "end": [25.0, 15.0, 10.0]}));
    let out = run(&mut host_with(edges), json!({"body": "Body1", "edges": "0, 4", "kind": "pocket", "depth": 5, "tool_diameter": 6})).unwrap();
    for (x, y) in feed_ends(&gcode(&out)) {
        assert!((x - 20.0).hypot(y - 15.0) >= 8.0 - 1e-6, "the cut comes within the island at {x} {y}");
    }
}

#[test]
fn base_edges_picked_down_to_their_own_height_are_cut_from_the_top_of_the_part() {
    // The rectangle's edges at Z 10 are the base of a boss; the design stands up to Z 25. "Tiefe
    // bis" on Z 10 with "Oberkante bei" empty: from Z 25 down to Z 10, as top 25 and depth 15.
    let tall = || {
        let mut host = host_with(rect_face_edges());
        host.replies
            .insert("document.inspect".to_owned(), json!({"bodies": [{"name": "Body1", "bbox": {"min": [-60, -40, 0], "max": [60, 40, 25]}}]}));
        host
    };
    let picked = run(&mut tall(), json!({"body": "Body1", "edges": "0", "bottom_z": 10, "tool_diameter": 6})).unwrap();
    let typed = run(&mut tall(), json!({"body": "Body1", "edges": "0", "top": 25, "depth": 15, "tool_diameter": 6})).unwrap();
    assert_eq!(gcode(&picked), gcode(&typed));
    // A given top on the edges' height still refuses it, naming both heights.
    let e = run(&mut tall(), json!({"body": "Body1", "edges": "0", "bottom_z": 10, "top": 10, "tool_diameter": 6})).unwrap_err();
    assert_eq!(e.field, "depth_at");
    // Where nothing stands above the edges there is no top to cut from: still refused.
    let e = run(&mut host_with(rect_face_edges()), json!({"body": "Body1", "edges": "0", "bottom_z": 10, "tool_diameter": 6})).unwrap_err();
    assert!(e.reason.contains("vorgegebenen Oberkante Z 10"), "{}", e.reason);
}

#[test]
fn edges_at_two_heights_or_an_open_chain_are_refused() {
    // One edge at Z 11 among the Z 10 ones.
    let mut edges = rect_face_edges();
    edges[3] = line_edge(3, "Extrude1.end|Extrude1.side3", [0.0, 30.0, 11.0], [0.0, 0.0, 11.0]);
    let e = run(&mut host_with(edges), json!({"body": "Body1", "face": "Extrude1.end", "depth": 5, "tool_diameter": 6})).unwrap_err();
    assert_eq!(e.field, "edges");
    assert!(e.reason.contains("Kante 3"), "{}", e.reason);
}

#[test]
fn picked_edges_are_completed_into_their_outline() {
    // Edges 0 and 1 of the 40 × 30 top: completed, all four, the same as the whole face.
    let picked = run(&mut host_with(rect_face_edges()), json!({"body": "Body1", "edges": "0, 1", "depth": 5, "tool_diameter": 6})).unwrap();
    assert_eq!(picked["edges"], json!(["0", "1", "2", "3"]));
    let face = run(&mut host_with(rect_face_edges()), json!({"body": "Body1", "face": "Extrude1.end", "depth": 5, "tool_diameter": 6})).unwrap();
    assert_eq!(gcode(&picked), gcode(&face));
}

#[test]
fn an_open_chain_of_edges_is_an_open_contour_or_closed_by_a_line() {
    let open = json!({"body": "Body1", "edges": "0, 1", "complete": false, "depth": 5, "tool_diameter": 6});
    // Edge 0 runs east along y 0, edge 1 north up x 40: left of that way is the face.
    let out = run(&mut host_with(rect_face_edges()), open.clone()).unwrap();
    assert_eq!(out["open"], 1);
    let ends = feed_ends(&gcode(&out));
    assert!(ends.iter().any(|(_, y)| (y - 3.0).abs() < 1e-6), "the Ø6 tool 3 mm in, at y 3: {ends:?}");
    let mut right = open.clone();
    right["open_side"] = json!("right");
    let ends = feed_ends(&gcode(&run(&mut host_with(rect_face_edges()), right).unwrap()));
    assert!(ends.iter().any(|(_, y)| (y + 3.0).abs() < 1e-6), "3 mm out, at y −3: {ends:?}");
    // A pocket needs it closed: the line from (40, 30) back to (0, 0) closes it.
    let mut pocket = open;
    pocket["kind"] = json!("pocket");
    assert_eq!(run(&mut host_with(rect_face_edges()), pocket.clone()).unwrap_err().field, "close_open");
    pocket["close_open"] = json!(true);
    let ends = feed_ends(&gcode(&run(&mut host_with(rect_face_edges()), pocket).unwrap()));
    assert!(!ends.is_empty() && ends.iter().all(|(x, y)| *y <= 30.0 / 40.0 * x + 1e-6), "{ends:?}");
}

#[test]
fn edges_and_face_together_or_neither_are_refused() {
    let mut host = host_with(rect_face_edges());
    let base = json!({"body": "Body1", "depth": 5, "tool_diameter": 6});
    let mut both = base.clone();
    both["edges"] = json!("0");
    both["face"] = json!("Extrude1.end");
    let e = run(&mut host, both).unwrap_err();
    assert_eq!(e.field, "edges");
    let e = run(&mut host, base.clone()).unwrap_err();
    assert_eq!(e.field, "edges");
    // An unknown index names it.
    let mut unknown = base.clone();
    unknown["edges"] = json!("0, 9");
    let e = run(&mut host, unknown).unwrap_err();
    assert_eq!(e.field, "edges");
    assert!(e.reason.contains("Kante 9"), "{}", e.reason);
}

#[test]
fn over_2000_edges_are_refused() {
    // The rectangle's four edges plus 2 000 more around the same face: over the limit.
    let e = run(&mut host_with(rect_face_edges_plus_many()), json!({"body": "Body1", "face": "Extrude1.end", "depth": 5, "tool_diameter": 6}))
        .unwrap_err();
    assert_eq!(e.field, "edges");
    assert!(e.reason.contains("2000"), "{}", e.reason);
}

/// The rectangle's four edges plus 2 000 more around the same face.
fn rect_face_edges_plus_many() -> Vec<Value> {
    let mut edges = rect_face_edges();
    for i in 4..2004 {
        edges.push(line_edge(i, "Extrude1.end|Extrude1.side9", [0.0, (i - 4) as f64, 10.0], [1.0, (i - 4) as f64, 10.0]));
    }
    edges
}

#[test]
fn the_options_on_model_edges_give_the_same_toolpath_as_the_sketch_entry() {
    let opts = json!({"depth": 5, "tool_diameter": 6, "stock_to_leave": 0.5, "climb": false});
    let mut e = json!({"body": "Body1", "face": "Extrude1.end"});
    e.as_object_mut().unwrap().extend(opts.as_object().unwrap().clone());
    let out = run(&mut host_with(rect_face_edges()), e).unwrap();
    let ends = feed_ends(&gcode(&out));
    // Tool radius 3 plus 0.5 mm stock: 3.5 mm off the 40 × 30 profile.
    let min_x = ends.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    assert!((min_x + 3.5).abs() < 1e-9, "{min_x}");
    // The same options on the sketch entry give the same feed moves.
    let mut s = json!({"sketch": "S"});
    s.as_object_mut().unwrap().extend(opts.as_object().unwrap().clone());
    let sk = crate::execute_with(&mut sketch_host(), "sketch", &s.to_string()).unwrap();
    let sk: Value = serde_json::from_str(&sk).unwrap();
    assert_eq!(ends, feed_ends(&gcode(&sk)), "same toolpath as the sketch entry with the same options");
}

#[test]
fn leads_and_tabs_work_on_model_edges_too_and_still_read_back() {
    let out = run(
        &mut host_with(rect_face_edges()),
        json!({"body": "Body1", "face": "Extrude1.end", "depth": 5, "tool_diameter": 6, "tabs": 4, "lead_radius": 3}),
    )
    .unwrap();
    let g = gcode(&out);
    assert_eq!(out["readback"]["within"], true, "{g}");
    // The lead-in is an arc; each of the four tabs is crossed once at Z 5 + 5/3 = 6.6667.
    let first = g
        .lines()
        .map(|l| l.split(['(', ';']).next().unwrap_or(""))
        .find(|l| matches!(word(l, 'G').map(|v| v as i64), Some(1..=3)) && (word(l, 'X').is_some() || word(l, 'Y').is_some()))
        .unwrap();
    assert!(first.contains("G2") || first.contains("G3"), "the lead arc: {first}");
    // Each tab is crossed at modal Z 6.6667 (5 + 5/3).
    let (mut zz, mut feeding, mut crossings) = (0.0, false, 0);
    for line in g.lines() {
        let line = line.split(['(', ';']).next().unwrap_or("");
        match word(line, 'G').map(|v| v as i64) {
            Some(0) => feeding = false,
            Some(1..=3) => feeding = true,
            _ => {}
        }
        let (nx, ny, nz) = (word(line, 'X'), word(line, 'Y'), word(line, 'Z'));
        zz = nz.unwrap_or(zz);
        if feeding && (nx.is_some() || ny.is_some()) && (zz - 6.6667).abs() < 1e-3 {
            crossings += 1;
        }
    }
    assert_eq!(crossings, 4, "{g}");
    // Tabs on an inside contour are refused with their field.
    let e = run(
        &mut host_with(rect_face_edges()),
        json!({"body": "Body1", "face": "Extrude1.end", "depth": 5, "tool_diameter": 6, "side": "inside", "tabs": 2}),
    )
    .unwrap_err();
    assert_eq!(e.field, "tabs");
}

#[test]
fn recorded_edge_names_find_the_same_edges_after_the_model_numbers_them_anew_or_refuse() {
    let names: Vec<String> = (0..4).map(|i| format!("Extrude1.end|Extrude1.side{i}")).collect();
    let all = json!({"body": "Body1", "edges": "0, 1, 2, 3", "edge_names": names, "depth": 5, "tool_diameter": 6});
    let before = gcode(&run(&mut host_with(rect_face_edges()), all.clone()).unwrap());
    // The model now lists a new edge first, so every rim edge's number is one higher: by its
    // index the job would cut edges 0 to 3 of the new list (one of them the new edge); by the
    // recorded names it cuts the same rim as before.
    let mut renumbered = vec![line_edge(0, "Pocket1.floor|Pocket1.wall0", [10.0, 10.0, 4.0], [20.0, 10.0, 4.0])];
    for (i, mut row) in rect_face_edges().into_iter().enumerate() {
        row["index"] = json!(i + 1);
        renumbered.push(row);
    }
    assert_eq!(gcode(&run(&mut host_with(renumbered.clone()), all.clone()).unwrap()), before);
    // Without names (a job of FCam up to 0.20) the numbers still decide, as they did.
    let numbers_only = json!({"body": "Body1", "edges": "1, 2, 3, 4", "depth": 5, "tool_diameter": 6});
    assert_eq!(gcode(&run(&mut host_with(renumbered.clone()), numbers_only).unwrap()), before);
    // An edge the model no longer has is refused by name, never replaced by another.
    renumbered.remove(2);
    let e = run(&mut host_with(renumbered), all.clone()).unwrap_err();
    assert_eq!(e.field, "edges");
    assert!(e.reason.contains("Extrude1.end|Extrude1.side1") && e.reason.contains("nicht mehr"), "{}", e.reason);
    // Names and numbers that do not pair up are refused.
    let mut odd = all;
    odd["edge_names"] = json!(["Extrude1.end|Extrude1.side0"]);
    assert_eq!(run(&mut host_with(rect_face_edges()), odd).unwrap_err().field, "edges");
}

/// SolidCraft 0.50 gives a curved edge's length from its tessellation, short of the arc: Test1's
/// R5 pocket corner (edge 358) is 7.803 mm for 7.854. The edge is refused as it stands, and taken
/// as the arc of the cylinder wall its name lists when that cylinder runs along Z with the radius
/// and centre of the circle through the edge's points; any other cylinder leaves it refused.
#[test]
fn a_tessellated_arc_is_the_arc_of_the_cylinder_beside_it() {
    // As model.edges gives it in Test1 after a setup from -Y (model X and Z in XY).
    let row: super::EdgeRow = serde_json::from_value(json!({"index": 358,
        "name": "F8:bottom#[F8:side:a1,F8:side:a2]|F8:side:a2", "length": 7.803371214393447,
        "start": [32.5, 9.0, -6.0], "mid": [36.035533905216205, 10.46446609382853, -6.0], "end": [37.5, 14.0, -6.0]}))
    .unwrap();
    assert!(edge_seg(&row).is_err(), "the length alone is no arc");
    let faces = |name: &str, axis: [f64; 3], origin: [f64; 3], radius: f64| -> Vec<FaceRow> {
        serde_json::from_value(json!([
            {"name": "F8:bottom", "plane_normal": [0, 0, 1]},
            {"name": name, "cylinder": {"axis": axis, "origin": origin, "radius": radius}}
        ]))
        .unwrap()
    };
    let arc = cylinder_seg(&row, &faces("F8:side:a2", [0.0, 0.0, -1.0], [32.5, 14.0, -3.0], 5.0)).expect("the R5 corner");
    let solidcore_record::Seg2::Arc { center, radius, sweep, .. } = arc else { panic!("an arc") };
    assert!((center.x - 32.5).abs() < 1e-6 && (center.y - 14.0).abs() < 1e-6 && (radius - 5.0).abs() < 1e-6);
    assert!((sweep.abs() - std::f64::consts::FRAC_PI_2).abs() < 1e-6);
    for (why, wrong) in [
        ("another face", faces("F8:side:a1", [0.0, 0.0, 1.0], [32.5, 14.0, 0.0], 5.0)),
        ("another radius", faces("F8:side:a2", [0.0, 0.0, 1.0], [32.5, 14.0, 0.0], 5.2)),
        ("another centre", faces("F8:side:a2", [0.0, 0.0, 1.0], [32.6, 14.0, 0.0], 5.0)),
        ("not along Z", faces("F8:side:a2", [1.0, 0.0, 0.0], [32.5, 14.0, 0.0], 5.0)),
    ] {
        assert!(cylinder_seg(&row, &wrong).is_none(), "{why}");
    }
}

/// The notch of CAM T2 (2026-12-01): its wall edges at Z 10 as `model.edges` gives them, and
/// the walls as `model.faces` gives them (planes with outward normals, R7 cylinders).
fn notch_host() -> Recorded {
    let e = |index: usize, name: &str, a: [f64; 3], m: [f64; 3], b: [f64; 3], length: f64| json!({"index": index, "name": name, "start": a, "mid": m, "end": b, "length": length});
    let edges = vec![
        e(
            9,
            "F2:top|F6:side:l7",
            [17.000000000759613, 93.00000000020086, 10.0],
            [30.000000000188237, 93.00000000018781, 10.0],
            [42.99999999961686, 93.00000000017478, 10.0],
            25.99999999885725,
        ),
        e(
            10,
            "F2:top|F6:side:a9",
            [17.000000000759613, 93.00000000020086, 10.0],
            [12.050252532235602, 90.94974746846107, 10.0],
            [10.000000000433161, 85.99999999996301, 10.0],
            10.924719700397972,
        ),
        e(
            11,
            "F2:top|F6:side:l6",
            [10.000000000269033, 70.00000000038695, 10.0],
            [10.000000000351104, 78.00000000017496, 10.0],
            [10.000000000433177, 85.999999999963, 10.0],
            15.999999999576048,
        ),
        e(
            12,
            "F2:top|F6:side:l5",
            [6.703260169160785e-11, 70.00000000038696, 10.0],
            [5.000000000168027, 70.00000000038696, 10.0],
            [10.000000000269022, 70.00000000038696, 10.0],
            10.00000000020199,
        ),
        e(
            18,
            "F2:top|F6:side:l9",
            [50.00000000007847, 70.00000000038696, 10.0],
            [55.00000000007847, 70.00000000038696, 10.0],
            [60.00000000007847, 70.00000000038696, 10.0],
            10.0,
        ),
        e(
            19,
            "F2:top|F6:side:l8",
            [49.99999999978231, 86.00000000002338, 10.0],
            [49.999999999930395, 78.00000000020518, 10.0],
            [50.00000000007847, 70.00000000038696, 10.0],
            15.999999999636415,
        ),
        e(
            20,
            "F2:top|F6:side:a10",
            [49.99999999978231, 86.00000000002338, 10.0],
            [47.94974746803684, 90.94974746843924, 10.0],
            [42.99999999961686, 93.00000000017478, 10.0],
            10.924719700197207,
        ),
    ];
    let mut host = host_with(edges);
    let plane = |name: &str, n: [f64; 2]| json!({"name": name, "surface_type": "plane", "exact": true, "plane_normal": [n[0], n[1], 0.0]});
    let cylinder = |name: &str, c: [f64; 2], r: f64| json!({"name": name, "surface_type": "cylinder", "exact": true, "cylinder": {"axis": [0.0, 0.0, 1.0], "origin": [c[0], c[1], 10.0], "radius": r}});
    host.replies.insert(
        "model.faces".into(),
        json!({"body": "Body1", "faces": [
            {"name": "F2:top", "surface_type": "plane", "exact": true, "plane_normal": [0.0, 0.0, 1.0]},
            plane("F6:side:l5", [0.0, -1.0]),
            plane("F6:side:l6", [1.0, -1.0259015859320583e-11]),
            cylinder("F6:side:a9", [17.00000000069589, 85.99999999993813], 7.000000000262729),
            plane("F6:side:l7", [-1.0029584001362234e-12, -1.0]),
            cylinder("F6:side:a10", [42.99999999962414, 86.00000000001661], 7.000000000158175),
            plane("F6:side:l8", [-1.0, -1.8510082356181084e-11]),
            plane("F6:side:l9", [0.0, -1.0]),
        ]}),
    );
    host
}

#[test]
fn an_open_notch_of_model_edges_fits_the_tool_on_either_side() {
    // CAM T2 (2026-12-01): the walls of a notch, 40 mm wide with R7 corners, as model.edges and
    // model.faces give them, a Ø8 tool. The lines run into the arcs at a turn of some 1e-11 rad
    // (the model is exact to about 1e-10 mm); on the notch's side that was taken for a corner
    // and refused: "the tool does not fit the open contour".
    let ends = |side: &str, lead: f64| {
        let p = json!({"body": "Body1", "edges": "18, 19, 20, 9, 10, 11, 12", "complete": false, "depth": 10, "stepdown": 5, "tool_diameter": 8, "open_side": side, "lead_radius": lead, "climb": true});
        let mut host = notch_host();
        let out = run(&mut host, p).unwrap_or_else(|e| panic!("{side}, lead {lead}: {}", e.reason));
        feed_ends(&gcode(&out))
    };
    let has = |ends: &[(f64, f64)], x: f64, y: f64| ends.iter().any(|(ex, ey)| (ex - x).abs() < 1e-6 && (ey - y).abs() < 1e-6);
    for lead in [0.0, 10.0] {
        // Edge 18 first, as picked: the chain runs from (0, 70) to (60, 70), so the notch is on
        // its right. In the notch: walls at x 14 and 46, the R7 corners as R3, the top at y 89.
        let right = ends("right", lead);
        for (x, y) in [(14.0, 70.0), (14.0, 86.0), (17.0, 89.0), (43.0, 89.0), (46.0, 86.0), (46.0, 70.0)] {
            assert!(has(&right, x, y), "right, lead {lead}: no ({x}, {y}) in {right:?}");
        }
        // On the block's side: x 6 and 54, the corners R11, the top at y 97.
        let left = ends("left", lead);
        for (x, y) in [(6.0, 74.0), (6.0, 86.0), (17.0, 97.0), (43.0, 97.0), (54.0, 86.0), (54.0, 74.0)] {
            assert!(has(&left, x, y), "left, lead {lead}: no ({x}, {y}) in {left:?}");
        }
    }
}

#[test]
fn an_open_contour_starts_where_picked_and_auto_keeps_the_tool_off_the_material() {
    // The notch of CAM T2, a Ø8 tool, no lead: the tool plunges where the cut begins, and the
    // first feed move along XY ends one wall further on.
    let plan = |extra: Value| {
        let mut p = json!({"body": "Body1", "edges": "18, 19, 20, 9, 10, 11, 12", "complete": false, "depth": 10, "stepdown": 5, "tool_diameter": 8, "climb": true});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        run(&mut notch_host(), p).unwrap_or_else(|e| panic!("{extra}: {}", e.reason))
    };
    let in_notch = |out: &Value| {
        let ends = feed_ends(&gcode(out));
        // Every move stays off the block: the notch (x 14..46 below y 89) or below the walls (y 66).
        assert!(ends.iter().all(|(x, y)| (*y <= 66.0 + 1e-6) || ((14.0 - 1e-6..=46.0 + 1e-6).contains(x) && *y <= 89.0 + 1e-6)), "{ends:?}");
        ends
    };
    // `auto` finds the notch's side (the walls face −Y and into the notch), as "right" gives it.
    let auto = plan(json!({"open_side": "auto"}));
    assert_eq!(auto["open_side"], "right");
    assert_eq!(gcode(&auto), gcode(&plan(json!({"open_side": "right"}))));
    in_notch(&auto);
    // Left out, the side stays left as before (operations kept from before plan the same).
    assert_eq!(gcode(&plan(json!({}))), gcode(&plan(json!({"open_side": "left"}))));
    // Started at the (60, 70) end (edge 18 clicked at x 58): the cut begins there, x 60 → 0,
    // and "auto" is now the left of that way: climb.
    let from_60 = plan(json!({"open_side": "auto", "start_x": 58.0, "start_y": 70.0}));
    assert_eq!((from_60["open_side"].as_str(), from_60["climb"].as_bool()), (Some("left"), Some(true)));
    let ends = in_notch(&from_60);
    assert_eq!(ends.first().copied(), Some((50.0, 66.0)), "plunged at (60, 66): {ends:?}");
    // Started at the (0, 70) end with "right": begins at x 0 whatever "Gleichlauf" says, conventional.
    for climb in [true, false] {
        let from_0 = plan(json!({"open_side": "right", "start_x": 1.0, "start_y": 70.0, "climb": climb}));
        assert_eq!(from_0["climb"], false);
        let ends = in_notch(&from_0);
        assert_eq!(ends.first().copied(), Some((10.0, 66.0)), "plunged at (0, 66): {ends:?}");
        assert_eq!(ends.get(1).copied(), Some((14.0, 70.0)), "{ends:?}");
    }
    // A start as far from both ends says nothing; one coordinate alone is no point.
    let mut p = json!({"body": "Body1", "edges": "18, 19, 20, 9, 10, 11, 12", "complete": false, "depth": 10, "tool_diameter": 8, "start_x": 30.0, "start_y": 50.0});
    assert_eq!(run(&mut notch_host(), p.clone()).unwrap_err().field, "start_at");
    p["start_x"] = json!(null);
    assert_eq!(run(&mut notch_host(), p).unwrap_err().field, "start_at");
}

#[test]
fn a_dog_bone_reaches_each_corner_of_a_face_pocket_and_is_refused_where_it_has_no_corner() {
    let pocket = |dogbone: bool| {
        let params = json!({"body": "Body1", "face": "Extrude1.end", "kind": "pocket", "depth": 5, "tool_diameter": 6, "dogbone": dogbone});
        feed_ends(&gcode(&run(&mut host_with(rect_face_edges()), params).unwrap()))
    };
    let (plain, boned) = (pocket(false), pocket(true));
    // The tool's centre goes out to 3 from each corner of the 40 × 30 face (3·√2 without).
    let s = 3.0 / 2f64.sqrt();
    for (cx, cy, dx, dy) in [(0.0, 0.0, 1.0, 1.0), (40.0, 0.0, -1.0, 1.0), (40.0, 30.0, -1.0, -1.0), (0.0, 30.0, 1.0, -1.0)] {
        let tip = (cx + dx * s, cy + dy * s);
        let at = |ends: &[(f64, f64)]| ends.iter().any(|e| (e.0 - tip.0).abs() < 1e-3 && (e.1 - tip.1).abs() < 1e-3);
        assert!(at(&boned) && !at(&plain), "corner ({cx}, {cy})");
    }
    // The same on a contour inside the face.
    let params =
        json!({"body": "Body1", "face": "Extrude1.end", "kind": "contour", "side": "inside", "depth": 5, "tool_diameter": 6, "dogbone": true});
    let ends = feed_ends(&gcode(&run(&mut host_with(rect_face_edges()), params).unwrap()));
    assert!(ends.iter().any(|e| (e.0 - s).abs() < 1e-3 && (e.1 - s).abs() < 1e-3));
    // On the line there is no wall.
    let params = json!({"body": "Body1", "face": "Extrude1.end", "kind": "contour", "side": "on", "depth": 5, "tool_diameter": 6, "dogbone": true});
    assert_eq!(run(&mut host_with(rect_face_edges()), params).unwrap_err().field, "dogbone");
}

#[test]
fn a_rest_pocket_cuts_only_the_corners_a_larger_tool_left_and_is_refused_where_it_cannot_work() {
    let params = |rest: Value| json!({"body": "Body1", "face": "Extrude1.end", "kind": "pocket", "depth": 5, "tool_diameter": 4, "rest_after": rest});
    let full = feed_ends(&gcode(&run(&mut host_with(rect_face_edges()), params(Value::Null)).unwrap()));
    let rest = run(&mut host_with(rect_face_edges()), params(json!(10))).unwrap();
    let text = gcode(&rest);
    assert!(text.contains("rest"), "{text}");
    let ends = feed_ends(&text);
    assert!(!ends.is_empty() && ends.len() < full.len() / 4, "{} of {}", ends.len(), full.len());
    // Every cut ends near one of the 40 × 30 face's corners, the tool's centre 2 from the walls.
    for (x, y) in &ends {
        let near = [(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)].iter().any(|(cx, cy)| (x - cx).abs() <= 6.0 && (y - cy).abs() <= 6.0);
        assert!(near, "rest cut at ({x}, {y})");
        assert!((2.0 - 1e-3..=38.0 + 1e-3).contains(x) && (2.0 - 1e-3..=28.0 + 1e-3).contains(y), "({x}, {y})");
    }
    // A prior tool no larger, a stepover above the radius, a finishing pass, nothing left.
    assert_eq!(run(&mut host_with(rect_face_edges()), params(json!(4))).unwrap_err().field, "rest_after");
    let mut p = params(json!(10));
    p["stepover"] = json!(3);
    assert_eq!(run(&mut host_with(rect_face_edges()), p).unwrap_err().field, "stepover");
    let mut p = params(json!(10));
    p["finish"] = json!(true);
    assert_eq!(run(&mut host_with(rect_face_edges()), p).unwrap_err().field, "rest_after");
    let mut p = params(json!(4.2));
    p["tool_diameter"] = json!(4);
    assert!(run(&mut host_with(rect_face_edges()), p).is_ok(), "a slightly larger prior tool still leaves the corners");
}

/// FCam 0.55.1: an edge's name splits at the `|` between faces, never at one inside brackets.
#[test]
fn an_edge_name_splits_only_between_its_faces() {
    fn parts(n: &str) -> Vec<&str> {
        super::name_parts(n).collect()
    }
    assert_eq!(parts("F2:top|F8:side:c1"), ["F2:top", "F8:side:c1"]);
    assert_eq!(parts("F14:blend(F8:side:c1|F8:top)|F8:side:c1"), ["F14:blend(F8:side:c1|F8:top)", "F8:side:c1"]);
    assert_eq!(parts("F14:blend(F8:side:c1|F8:top)"), ["F14:blend(F8:side:c1|F8:top)"]);
    assert_eq!(parts("F17:bottom#[F17:side:l11,F17:side:l12]|F2:side:l2"), ["F17:bottom#[F17:side:l11,F17:side:l12]", "F2:side:l2"]);
    assert_eq!(parts("F2:side:a2|F2:side:l2~2"), ["F2:side:a2", "F2:side:l2~2"]);
    assert_eq!(parts("F8:side:c1"), ["F8:side:c1"]);
}
