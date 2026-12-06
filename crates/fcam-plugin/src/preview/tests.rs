//! `preview` against a fake host: a job file in the `cam` grant, and the host commands the entry
//! runs recorded. Expected points are derived by hand from the toolpath.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::testhost::Storage;
use crate::{EntryError, Host};

use super::{PreviewInput, preview};

/// A host with a granted `cam` folder and a design whose timeline the sketch creates extend.
struct Fake {
    storage: Storage,
    files: BTreeMap<(String, String), Vec<u8>>,
    calls: Vec<(String, Value)>,
    timeline: Vec<Value>,
    next_id: u64,
    /// The bodies `document.inspect` lists, with their boxes.
    bodies: Value,
}

impl Host for Fake {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        if let Some(reply) = self.storage.handle(command, &args) {
            return reply;
        }
        self.calls.push((command.to_owned(), args.clone()));
        match command {
            "document.inspect" => Ok(json!({"name": "T", "bodies": self.bodies, "timeline": self.timeline})),
            "sketch.create" => {
                self.next_id += 1;
                let id = self.next_id;
                self.timeline.push(json!({"id": id, "name": args["name"], "type": "Sketch"}));
                Ok(json!({"sketch": id, "name": args["name"], "projected": null, "attachment": null}))
            }
            "timeline.delete" => {
                if let Some(feature) = args["feature"].as_u64() {
                    self.timeline.retain(|row| row["id"].as_u64() != Some(feature));
                }
                Ok(json!({}))
            }
            "sketch.options" | "sketch.line3d" | "sketch.arc3d" | "sketch.finish" => Ok(json!({})),
            other => Err(EntryError::host(other, "not recorded")),
        }
    }

    fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        self.files.get(&(grant.to_owned(), path.to_owned())).cloned().ok_or_else(|| EntryError::host("files.read-file", format!("{path} not found")))
    }

    fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
        self.files.insert((grant.to_owned(), path.to_owned()), data.to_vec());
        Ok(())
    }
}

/// A job "Platte" with the zero (10, 20, 5), T1 a Ø6 end mill, and the given operations.
fn job_bytes(operations: Value) -> Vec<u8> {
    let mut text = serde_json::to_string_pretty(&json!({
        "format": "fcam-job",
        "version": 1,
        "name": "Platte",
        "setup": {"zero": [10.0, 20.0, 5.0], "post": "linuxcnc", "coolant": false},
        "tools": [{"number": 1, "kind": "flat_endmill", "diameter": 6, "flute_length": 20, "feed": 600, "spindle_rpm": 12000}],
        "operations": operations,
    }))
    .unwrap();
    text.push('\n');
    text.into_bytes()
}

/// A `rect` contour operation of a 40 × 30 rectangle, `depth` 5 in passes of `stepdown`.
fn rect_op(name: &str, skip: bool, stepdown: f64) -> Value {
    json!({"name": name, "entry": "rect", "skip": skip, "params": {"kind": "contour", "length": 40, "width": 30, "depth": 5, "stepdown": stepdown, "tool_number": 1}})
}

fn host_with(operations: Value) -> Fake {
    let mut host =
        Fake { storage: Storage::default(), files: BTreeMap::new(), calls: Vec::new(), timeline: Vec::new(), next_id: 0, bodies: json!([]) };
    host.files.insert(("cam".to_owned(), "Platte.fcam.json".to_owned()), job_bytes(operations));
    host
}

impl Fake {
    /// The timeline the design has before the call; the next sketch gets its highest id + 1.
    fn with_timeline(mut self, rows: Value) -> Fake {
        self.timeline = rows.as_array().cloned().unwrap_or_default();
        self.next_id = self.timeline.iter().filter_map(|row| row["id"].as_u64()).max().unwrap_or(0);
        self
    }

    /// FCam's data in the design document (`jobs`, `previews`) as it was before the call.
    fn with_document(mut self, document: Value) -> Fake {
        self.storage.document = document;
        self
    }
}

fn preview_call(host: &mut Fake, params: Value) -> Result<Value, EntryError> {
    let input: PreviewInput = serde_json::from_value(params).unwrap();
    preview(host, input)
}

/// Every point of every `sketch.line3d` call, as [x, y, z] in model mm.
fn line3d_points(host: &Fake) -> Vec<[f64; 3]> {
    host.calls
        .iter()
        .filter(|(c, _)| c == "sketch.line3d")
        .flat_map(|(_, a)| {
            a["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap(), p[2].as_f64().unwrap()])
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn a_rect_contour_is_drawn_at_the_zero_in_model_coordinates() {
    let mut host = host_with(json!([rect_op("Rectangle contour", false, 2.5)]));
    let out = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    assert_eq!(out["sketch"], "FCam Platte");
    assert_eq!(out["operations"], 1);
    // The id the host gave back is recorded in FCam's own key of the design document.
    assert_eq!(out["id"], json!(1));
    assert_eq!(host.storage.document["previews"]["FCam Platte"], json!(1));
    assert!(out.get("replaced").is_none() && out.get("kept").is_none(), "nothing to replace or keep: {out}");
    assert!(out["chains"].as_u64().unwrap() >= 1);
    assert!(out["points"].as_u64().unwrap() > 4);
    assert!(host.calls.iter().any(|(c, a)| c == "sketch.create" && a["name"] == "FCam Platte" && a["plane"] == "XY" && a["project_edges"] == false));
    assert!(host.calls.iter().any(|(c, a)| c == "sketch.options" && a == &json!({"sketch_3d": true})));
    assert_eq!(host.calls.last().map(|(c, _)| c.as_str()), Some("sketch.finish"));
    let pts = line3d_points(&host);
    assert!(!pts.is_empty());
    // The Ø6 contour runs 3 mm outside the 40 × 30 rectangle: work x -3..43, y -3..33; with the
    // zero (10, 20, 5) the model points span x 7..53, y 17..53.
    let min_x = pts.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let max_x = pts.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
    let min_y = pts.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let max_y = pts.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
    assert!(
        (min_x - 7.0).abs() < 1e-9 && (max_x - 53.0).abs() < 1e-9 && (min_y - 17.0).abs() < 1e-9 && (max_y - 53.0).abs() < 1e-9,
        "{min_x} {max_x} {min_y} {max_y}"
    );
    // The two depth passes run at work Z -2.5 and -5, model Z 2.5 and 0.
    assert!(
        pts.iter().any(|p| (p[2] - 2.5).abs() < 1e-9) && pts.iter().any(|p| p[2].abs() < 1e-9),
        "zs: {:?}",
        pts.iter().map(|p| p[2]).collect::<Vec<_>>()
    );
}

#[test]
fn arcs_are_drawn_as_polylines_within_001_mm() {
    let mut host = host_with(json!([rect_op("Rectangle contour", false, 2.5)]));
    let _ = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    let pts = line3d_points(&host);
    // The corner arcs of the Ø6 offset have radius 3 around the rectangle's corners; the corner
    // at work (0, 0) is at model (10, 20). Points strictly inside that quadrant lie on the arc.
    let arc_pts: Vec<[f64; 3]> = pts.into_iter().filter(|p| p[0] < 10.0 && p[1] < 20.0).collect();
    assert!(arc_pts.len() >= 2, "the corner arc has intermediate polyline points: {arc_pts:?}");
    for p in &arc_pts {
        let off = ((p[0] - 10.0).hypot(p[1] - 20.0) - 3.0).abs();
        assert!(off <= 0.01 + 1e-9, "point {p:?} is {off} off the arc of radius 3");
    }
}

#[test]
fn a_second_call_deletes_the_first_sketch_first() {
    let mut host = host_with(json!([rect_op("Rectangle contour", false, 2.5)]));
    let _ = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    let out = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    let deletes: Vec<&Value> = host.calls.iter().filter(|(c, _)| c == "timeline.delete").map(|(_, a)| a).collect();
    assert_eq!(deletes.len(), 1, "one older sketch deleted: {:?}", host.calls);
    assert_eq!(deletes[0]["feature"], json!(1), "the first preview sketch's id");
    let create_at: Vec<usize> = host.calls.iter().enumerate().filter(|(_, (c, _))| c == "sketch.create").map(|(i, _)| i).collect();
    let delete_at = host.calls.iter().position(|(c, _)| c == "timeline.delete").unwrap();
    assert_eq!(create_at.len(), 2);
    assert!(delete_at > create_at[0] && delete_at < create_at[1], "delete between the two creates");
    // The record names the second sketch now, and the reply says the first one was replaced.
    assert_eq!(out["id"], json!(2));
    assert_eq!(out["replaced"], json!(true));
    assert_eq!(host.storage.document["previews"]["FCam Platte"], json!(2));
}

#[test]
fn a_sketch_fcam_did_not_create_survives_every_preview() {
    // A sketch the user made and named like a preview, without a record: FCam must never delete it.
    let mut host =
        host_with(json!([rect_op("Rectangle contour", false, 2.5)])).with_timeline(json!([{"id": 7, "name": "FCam Platte", "type": "Sketch"}]));
    let first = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    assert_eq!(first["id"], json!(8), "the new sketch is the next id");
    assert_eq!(first["kept"], json!([7]), "the user's sketch is named as kept");
    assert!(first["note"].as_str().unwrap_or_default().contains("von Hand löschen"), "{first}");
    assert!(host.calls.iter().all(|(c, a)| c != "timeline.delete" || a["feature"] != json!(7)));
    // The second call deletes exactly the first preview (8), not the user's sketch (7).
    let second = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    let deletes: Vec<u64> = host.calls.iter().filter(|(c, _)| c == "timeline.delete").filter_map(|(_, a)| a["feature"].as_u64()).collect();
    assert_eq!(deletes, vec![8], "only the recorded preview went");
    assert_eq!(second["kept"], json!([7]));
    assert_eq!(host.storage.document["previews"]["FCam Platte"], json!(9));
    assert_eq!(host.timeline.len(), 2, "the user's sketch and the new preview: {:?}", host.timeline);
}

#[test]
fn a_record_of_a_sketch_that_is_gone_is_dropped_without_an_error() {
    // The design still records id 99, but the timeline no longer has it (deleted by hand).
    let mut host = host_with(json!([rect_op("Rectangle contour", false, 2.5)])).with_document(json!({"previews": {"FCam Platte": 99}}));
    let out = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    assert!(host.calls.iter().all(|(c, _)| c != "timeline.delete"), "nothing to delete: {:?}", host.calls);
    assert_eq!(out["id"], json!(1));
    assert_eq!(out.get("replaced"), None);
    // The stale id is gone from the record; the new preview is in it instead.
    assert_eq!(host.storage.document["previews"]["FCam Platte"], json!(1));
}

#[test]
fn a_recorded_sketch_is_replaced_even_after_it_was_renamed() {
    // The record is the proof of ownership, so a preview sketch the user renamed is still FCam's
    // and the next call replaces it; nothing is matched by name.
    let mut host = host_with(json!([rect_op("Rectangle contour", false, 2.5)]))
        .with_timeline(json!([{"id": 7, "name": "Meine Vorschau", "type": "Sketch"}]))
        .with_document(json!({"previews": {"FCam Platte": 7}}));
    let out = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    let deletes: Vec<u64> = host.calls.iter().filter(|(c, _)| c == "timeline.delete").filter_map(|(_, a)| a["feature"].as_u64()).collect();
    assert_eq!(deletes, vec![7], "deleted by recorded id, not by name");
    assert_eq!(out["replaced"], json!(true));
    assert_eq!(host.storage.document["previews"]["FCam Platte"], json!(8));
}

#[test]
fn the_job_data_is_unchanged_after_a_preview() {
    let jobs = json!({"Andere": {"format": "fcam-job", "version": 3, "keep": true}});
    let mut host = host_with(json!([rect_op("Rectangle contour", false, 2.5)])).with_document(json!({"jobs": jobs.clone()}));
    let _ = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    let _ = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    assert_eq!(host.storage.document["jobs"], jobs, "the preview patches only its own key");
    assert_eq!(host.storage.document["previews"]["FCam Platte"], json!(2));
    assert_eq!(host.storage.writes, 2, "one record per successful preview");
}

#[test]
fn a_refused_preview_leaves_the_record_as_it_was() {
    let document = json!({"previews": {"FCam Platte": 1, "FCam Andere": 2}});
    let mut host = host_with(json!([rect_op("Rectangle contour", false, 0.01)])).with_document(document.clone());
    let e = preview_call(&mut host, json!({"job": "Platte"})).unwrap_err();
    assert_eq!(e.field, "number");
    assert_eq!(host.storage.document, document, "a refused call changes nothing");
    assert_eq!(host.storage.writes, 0);
    assert!(host.calls.is_empty(), "no host command ran: {:?}", host.calls);
}

#[test]
fn a_skipped_operation_is_not_drawn_and_number_picks_one() {
    let mut host = host_with(json!([rect_op("Erste", false, 2.5), rect_op("Zweite", true, 2.5)]));
    let out = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    assert_eq!(out["operations"], 1, "the skipped operation is not drawn");
    // number 2 is the skipped one, number 9 does not exist: both refused on `number`.
    let e = preview_call(&mut host, json!({"job": "Platte", "number": 2})).unwrap_err();
    assert_eq!(e.field, "number");
    let e = preview_call(&mut host, json!({"job": "Platte", "number": 9})).unwrap_err();
    assert_eq!(e.field, "number");
    // number 1 draws one operation into its own sketch.
    let out = preview_call(&mut host, json!({"job": "Platte", "number": 1})).unwrap();
    assert_eq!(out["sketch"], "FCam Platte 1");
    assert_eq!(out["operations"], 1);
}

#[test]
fn too_many_points_are_refused() {
    // depth 5 in passes of 0.01 mm gives 500 levels; each offset loop is 4 lines plus 4 corner
    // arcs of radius 3 (about 10 polyline points each within 0.01 mm): well over 20 000 points.
    let mut host = host_with(json!([rect_op("Rectangle contour", false, 0.01)]));
    let e = preview_call(&mut host, json!({"job": "Platte"})).unwrap_err();
    assert_eq!(e.field, "number");
    assert!(e.reason.contains("zu viele Punkte"), "{}", e.reason);
}

#[test]
fn a_turned_setup_draws_its_path_back_in_model_coordinates() {
    use crate::turn::Orientation;
    use solidcore_record::Vec3;
    // From +X with the zero (50, 0, 20): work (0, 0, −100) is model (−50, 0, 20), the far end of a
    // cross bore; work (3, 4, 0) is model (50, 3, 24).
    let zero = [50.0, 0.0, 20.0];
    assert_eq!(super::world(Vec3 { x: 0.0, y: 0.0, z: -100.0 }, zero, Orientation::PlusX.into()), [-50.0, 0.0, 20.0]);
    assert_eq!(super::world(Vec3 { x: 3.0, y: 4.0, z: 0.0 }, zero, Orientation::PlusX.into()), [50.0, 3.0, 24.0]);
    assert_eq!(super::world(Vec3 { x: 3.0, y: 4.0, z: 0.0 }, zero, Orientation::PlusZ.into()), [53.0, 4.0, 20.0]);
}

#[test]
fn a_zero_on_the_stock_box_is_drawn_where_the_post_puts_it() {
    // One body 0..60 × 0..40 × 0..10, stock 5 mm round it: the zero sits on the stock's top
    // corner (-5, -5, 15), so the contour's work x -3..43 is model x -8..38.
    let job = json!({"format": "fcam-job", "version": 4, "name": "Platte", "current": "Aufspannung 1",
        "tools": [{"number": 1, "kind": "flat_endmill", "diameter": 6, "flute_length": 20, "feed": 600, "spindle_rpm": 12000}],
        "setups": [{"name": "Aufspannung 1", "post": "linuxcnc", "coolant": false,
            "zero": {"mode": "stock_box", "at": [0.0, 0.0, 0.0], "box": {"x": "min", "y": "min", "z": "max"}, "follows": true},
            "stock": {"kind": "model_box", "margin": 5.0},
            "operations": [rect_op("Rectangle contour", false, 5.0)]}]});
    let mut host = host_with(json!([])).with_document(json!({"jobs": {"Platte": job}}));
    host.bodies = json!([{"name": "Body1", "bbox": {"min": [0.0, 0.0, 0.0], "max": [60.0, 40.0, 10.0]}}]);
    preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    let pts = line3d_points(&host);
    let min_x = pts.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let max_y = pts.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
    assert!((min_x + 8.0).abs() < 1e-9 && (max_y - 28.0).abs() < 1e-9, "{min_x} {max_y}");
}

/// The FCam window's toolpath data for job "Platte".
fn paths(host: &mut Fake, setup: Option<&str>) -> Value {
    let request = super::PathsRequest { job: "Platte".into(), setup: setup.map(str::to_owned), simulate: false, cell: None };
    super::paths_data(host, &request)
}

/// Every point of every run, with whether the run is a rapid.
fn run_points(op: &Value) -> Vec<([f64; 3], bool)> {
    op["runs"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| {
            let rapid = r["rapid"].as_bool().unwrap();
            r["points"].as_array().unwrap().iter().map(move |p| ([p[0].as_f64().unwrap(), p[1].as_f64().unwrap(), p[2].as_f64().unwrap()], rapid))
        })
        .collect()
}

#[test]
fn the_window_gets_each_operations_path_in_work_coordinates() {
    let mut host = host_with(json!([rect_op("Kontur", false, 2.5), rect_op("Aus", true, 2.5)]));
    let out = paths(&mut host, None);
    assert!(out.get("error").is_none(), "{out}");
    assert_eq!(out["job"], "Platte");
    assert_eq!(out["work_frame"], json!({"zero": [10.0, 20.0, 5.0], "axes": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]}));
    let ops = out["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 2, "every operation in order, the skipped one too");
    assert_eq!(ops[1]["skip"], json!(true));
    assert!(ops[1].get("runs").is_none());
    assert_eq!(ops[0]["tools"], json!([{"number": 1, "diameter": 6.0}]));
    // The same contour as above, now without the zero: the Ø6 path runs 3 mm outside the
    // 40 × 30 rectangle at work x -3..43, y -3..33, in passes at Z -2.5 and -5.
    let pts = run_points(&ops[0]);
    let cut: Vec<[f64; 3]> = pts.iter().filter(|(_, rapid)| !rapid).map(|(p, _)| *p).collect();
    let min = |a: usize| cut.iter().map(|p| p[a]).fold(f64::INFINITY, f64::min);
    let max = |a: usize| cut.iter().map(|p| p[a]).fold(f64::NEG_INFINITY, f64::max);
    assert_eq!([min(0), max(0), min(1), max(1)], [-3.0, 43.0, -3.0, 33.0]);
    assert!(cut.iter().any(|p| p[2] == -2.5) && cut.iter().any(|p| p[2] == -5.0));
    // The rapids are there too, and every run starts where the run before it ended.
    assert!(pts.iter().any(|(_, rapid)| *rapid), "rapid runs");
    let runs = ops[0]["runs"].as_array().unwrap();
    for pair in runs.windows(2) {
        assert_eq!(pair[0]["points"].as_array().unwrap().last(), pair[1]["points"].as_array().unwrap().first());
    }
    assert_eq!(out["points"].as_u64().unwrap() as usize + runs.len() - 1, pts.len(), "each joint point is shared by two runs");
    // The view reads only: nothing is written to the design.
    assert_eq!(host.storage.writes, 0);
    assert!(host.calls.iter().all(|(c, _)| !c.starts_with("sketch.") && c != "timeline.delete"));
}

#[test]
fn an_operation_that_does_not_plan_says_why_and_the_others_still_show() {
    let broken = json!({"name": "Kaputt", "entry": "rect", "params": {"kind": "contour", "length": -40, "width": 30, "depth": 5, "tool_number": 1}});
    let mut host = host_with(json!([broken, rect_op("Kontur", false, 5.0)]));
    let out = paths(&mut host, None);
    let ops = out["operations"].as_array().unwrap();
    assert!(ops[0]["error"].as_str().is_some_and(|e| !e.is_empty()), "{}", ops[0]);
    assert!(!ops[1]["runs"].as_array().unwrap().is_empty());
}

#[test]
fn a_setup_or_job_that_is_not_there_is_said_in_the_data() {
    let mut host = host_with(json!([rect_op("Kontur", false, 5.0)]));
    let out = paths(&mut host, Some("gibt es nicht"));
    assert!(out["error"].as_str().unwrap().contains("gibt es nicht"), "{out}");
    let request = super::PathsRequest { job: "Fehlt".into(), setup: None, simulate: false, cell: None };
    assert!(super::paths_data(&mut host, &request)["error"].as_str().is_some());
}

#[test]
fn past_the_point_budget_the_operations_say_so_instead_of_their_runs() {
    // Passes of 0.005 mm down to 5 give 1000 levels of a loop with four corner arcs: well over
    // the view's 25 000 points.
    let mut host = host_with(json!([rect_op("Fein", false, 0.005), rect_op("Danach", false, 5.0)]));
    let out = paths(&mut host, None);
    let ops = out["operations"].as_array().unwrap();
    assert!(ops[0]["error"].as_str().unwrap().contains("zu viele Punkte"), "{}", ops[0]);
    assert!(ops[1]["error"].as_str().unwrap().contains("zu viele Punkte"), "the budget is spent: {}", ops[1]);
    assert!(out["points"].as_u64().unwrap() as usize <= super::MAX_VIEW_POINTS);
}

#[test]
fn the_stock_is_given_in_work_coordinates() {
    use crate::stock::StockShape;
    use crate::turn::Orientation;
    // The model box 0..60 × 0..40 × 0..10 grown by 5 is -5..65 × -5..45 × -5..15; with the zero on
    // its top corner (-5, -5, 15) the work box is 0..70 × 0..50 × -20..0.
    let job = json!({"format": "fcam-job", "version": 4, "name": "Platte", "current": "Aufspannung 1",
        "tools": [{"number": 1, "kind": "flat_endmill", "diameter": 6, "flute_length": 20, "feed": 600, "spindle_rpm": 12000}],
        "setups": [{"name": "Aufspannung 1", "post": "linuxcnc", "coolant": false,
            "zero": {"mode": "stock_box", "at": [0.0, 0.0, 0.0], "box": {"x": "min", "y": "min", "z": "max"}, "follows": true},
            "stock": {"kind": "model_box", "margin": 5.0},
            "operations": [rect_op("Kontur", false, 5.0)]}]});
    let mut host = host_with(json!([])).with_document(json!({"jobs": {"Platte": job}}));
    host.bodies = json!([{"name": "Body1", "bbox": {"min": [0.0, 0.0, 0.0], "max": [60.0, 40.0, 10.0]}}]);
    let out = paths(&mut host, None);
    assert_eq!(out["stock"], json!({"kind": "box", "min": [0.0, 0.0, -20.0], "max": [70.0, 50.0, 0.0]}), "{out}");
    // From +X (setup X = model Y, Y = model Z, Z = model X), zero (50, 0, 20): the box 0..60 ×
    // 0..40 × 0..10 is setup x 0..40, y -20..-10, z -50..10.
    let shape = StockShape::Box { min: [0.0, 0.0, 0.0], max: [60.0, 40.0, 10.0] };
    assert_eq!(
        super::stock_view(&shape, [50.0, 0.0, 20.0], Orientation::PlusX.into()),
        json!({"kind": "box", "min": [0.0, -20.0, -50.0], "max": [40.0, -10.0, 10.0]})
    );
    // A tube along Z from above: its circle about the zero, its heights below it.
    let tube = StockShape::Tube { center: [10.0, 10.0], outer: 15.0, inner: 5.0, z0: 0.0, z1: 30.0 };
    assert_eq!(
        super::stock_view(&tube, [10.0, 10.0, 30.0], Orientation::PlusZ.into()),
        json!({"kind": "round", "center": [0.0, 0.0], "radius": 15.0, "inner": 5.0, "z": [-30.0, 0.0]})
    );
}

#[test]
fn the_material_simulation_cuts_the_planned_pocket_and_returns_its_remaining_stock() {
    let pocket = json!({"name": "Tasche", "entry": "rect", "params": {
        "kind": "pocket", "x": 0, "y": 0, "length": 40, "width": 30, "depth": 2, "stepdown": 2, "tool_number": 1
    }});
    let job = json!({"format": "fcam-job", "version": 4, "name": "Platte", "current": "Aufspannung 1",
        "tools": [{"number": 1, "kind": "flat_endmill", "diameter": 6, "flute_length": 20, "feed": 600, "spindle_rpm": 12000}],
        "setups": [{"name": "Aufspannung 1", "post": "linuxcnc", "coolant": false,
            "zero": {"mode": "axes", "at": [0.0, 0.0, 0.0]},
            "stock": {"kind": "box", "min": [0.0, 0.0, -10.0], "max": [40.0, 30.0, 0.0]},
            "operations": [pocket]}]});
    let mut host = host_with(json!([])).with_document(json!({"jobs": {"Platte": job}}));
    host.bodies = json!([{"name": "Body1", "bbox": {"min": [0.0, 0.0, -10.0], "max": [40.0, 30.0, 0.0]}}]);
    let request = super::PathsRequest { job: "Platte".into(), setup: None, simulate: true, cell: Some(1.0) };
    let out = super::paths_data(&mut host, &request);
    let sim = &out["simulation"];
    assert_eq!(sim["complete"], json!(true), "{sim}");
    assert_eq!(sim["cell"], json!(1.0));
    // A 40 x 30 x 2 pocket less the four unreachable square internal corners of a Ø6 cutter:
    // 2400 - 4 * (3^2 - pi*3^2/4) * 2 = 2384.549 mm^3, within the 1 mm grid's quantisation.
    let expected = 2400.0 - 4.0 * (9.0 - std::f64::consts::PI * 9.0 / 4.0) * 2.0;
    let removed = sim["removed"].as_f64().unwrap();
    assert!((removed - expected).abs() < 8.0, "removed {removed}, expected about {expected}");
    assert_eq!(sim["operations"][0]["number"], json!(1));
    assert!(sim["mesh"]["positions"].as_array().is_some_and(|p| !p.is_empty()));
    assert!(sim["mesh"]["triangles"].as_array().is_some_and(|t| !t.is_empty()));
    assert!(sim["mesh"]["positions"].as_array().unwrap().iter().any(|p| p[2].as_f64() == Some(-2.0)), "the pocket floor remains at Z-2");
}

#[test]
fn the_simulation_names_an_operation_that_removes_nothing_and_refuses_a_side_bar() {
    let contour = rect_op("Aussenkontur", false, 5.0);
    let job = json!({"format": "fcam-job", "version": 4, "name": "Platte", "current": "Aufspannung 1",
        "tools": [{"number": 1, "kind": "flat_endmill", "diameter": 6, "flute_length": 20, "feed": 600, "spindle_rpm": 12000}],
        "setups": [{"name": "Aufspannung 1", "post": "linuxcnc", "coolant": false,
            "zero": {"mode": "axes", "at": [0.0, 0.0, 0.0]},
            "stock": {"kind": "box", "min": [0.0, 0.0, -10.0], "max": [40.0, 30.0, 0.0]},
            "operations": [contour]}]});
    let mut host = host_with(json!([])).with_document(json!({"jobs": {"Platte": job}}));
    host.bodies = json!([{"name": "Body1", "bbox": {"min": [0.0, 0.0, -10.0], "max": [40.0, 30.0, 0.0]}}]);
    let request = super::PathsRequest { job: "Platte".into(), setup: None, simulate: true, cell: Some(1.0) };
    let out = super::paths_data(&mut host, &request);
    assert_eq!(out["simulation"]["operations"][0]["removed"], json!(0.0));
    assert!(out["simulation"]["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("kein Material"))));

    let bar = crate::stock::StockShape::Round { center: [0.0, 0.0], radius: 10.0, z0: -5.0, z1: 5.0 };
    let error = super::stock_in_work(&bar, [0.0; 3], crate::turn::Orientation::PlusX.into()).unwrap_err();
    assert!(error.reason.contains("quer zur Werkzeugachse"), "{}", error.reason);
}

#[test]
fn the_overview_adds_the_paths_only_when_asked() {
    let mut host = host_with(json!([rect_op("Kontur", false, 5.0)]));
    let plain: crate::job::OverviewInput = serde_json::from_value(json!({"data": true})).unwrap();
    assert!(crate::job::overview(&mut host, plain).unwrap()["data"].get("paths").is_none());
    let asked: crate::job::OverviewInput = serde_json::from_value(json!({"data": true, "paths": {"job": "Platte"}})).unwrap();
    let out = crate::job::overview(&mut host, asked).unwrap();
    assert_eq!(out["data"]["paths"]["operations"][0]["name"], "Kontur");
}
