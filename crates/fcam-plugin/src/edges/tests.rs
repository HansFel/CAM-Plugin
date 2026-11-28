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
