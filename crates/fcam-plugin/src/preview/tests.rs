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
                if self.timeline.iter().any(|row| row["name"] == args["name"]) {
                    return Err(EntryError::host(command, "another feature has this name"));
                }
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
    assert_eq!(first["sketch"], "FCam Platte (preview 2)");
    assert_eq!(first["kept"], json!([7]), "the user's sketch is named as kept");
    assert!(first["kept_note"].as_str().unwrap_or_default().contains("Remove them manually"), "{first}");
    assert!(first["note"].as_str().unwrap_or_default().contains("snapshot"), "{first}");
    assert!(host.calls.iter().all(|(c, a)| c != "timeline.delete" || a["feature"] != json!(7)));
    // The second call deletes exactly the first preview (8), not the user's sketch (7).
    let second = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    let deletes: Vec<u64> = host.calls.iter().filter(|(c, _)| c == "timeline.delete").filter_map(|(_, a)| a["feature"].as_u64()).collect();
    assert_eq!(deletes, vec![8], "only the recorded preview went");
    assert_eq!(second["kept"], json!([7]));
    assert_eq!(host.storage.document["previews"]["FCam Platte (preview 2)"], json!(9));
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
    assert_eq!(host.storage.writes, 3, "replacement clears its old ownership before recording the new ID in the same host transaction");
}

#[test]
fn a_refused_preview_leaves_the_record_as_it_was() {
    let document = json!({"previews": {"FCam Platte": 1, "FCam Andere": 2}});
    let mut host = host_with(json!([rect_op("Rectangle contour", false, 0.01)])).with_document(document.clone());
    let e = preview_call(&mut host, json!({"job": "Platte"})).unwrap_err();
    assert_eq!(e.field, "number");
    assert_eq!(host.storage.document, document, "a refused call changes nothing");
    assert_eq!(host.storage.writes, 0);
    // Only reads: the stock floor check (FCam 0.59.0) reads the model's box for the stock.
    assert!(host.calls.iter().all(|(c, _)| c == "document.inspect"), "no host command that changes anything ran: {:?}", host.calls);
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
    assert!(e.reason.contains("20,000 points"), "{}", e.reason);
}

#[test]
fn chunk_seams_keep_every_segment_without_bridging_separate_runs() {
    let mut host = host_with(json!([]));
    let long: Vec<_> = (0..1001).map(|i| [f64::from(i), 2.0, -4.0]).collect();
    let separate = vec![[2000.0, 3.0, -5.0], [2001.0, 3.0, -5.0]];
    super::draw_chains(&mut host, 42, &[long.clone(), separate.clone()]).unwrap();
    let chunks: Vec<Vec<[f64; 3]>> = host
        .calls
        .iter()
        .map(|(command, args)| {
            assert_eq!(command, "sketch.line3d");
            assert_eq!(args["sketch"], 42);
            serde_json::from_value(args["points"].clone()).unwrap()
        })
        .collect();
    assert_eq!(chunks.iter().map(Vec::len).collect::<Vec<_>>(), [500, 500, 3, 2]);
    let segments: Vec<_> = chunks.iter().flat_map(|c| c.windows(2).map(|s| [s[0], s[1]])).collect();
    let expected: Vec<_> = [long, separate].iter().flat_map(|c| c.windows(2).map(|s| [s[0], s[1]])).collect();
    assert_eq!(segments, expected);
}

#[test]
fn the_exact_point_budget_is_complete_and_the_next_point_is_refused() {
    use fcam_core::{Move, Toolpath};
    use solidcore_record::Vec3;
    let mut moves = vec![Move::Rapid { to: Vec3::new(0.0, 0.0, -2.0) }];
    moves.extend((1..super::MAX_POINTS).map(|i| Move::Feed { to: Vec3::new(i as f64, 0.0, -2.0), feed: 100.0 }));
    let mut path = Toolpath::new(moves);
    let mut chains = Vec::new();
    let mut count = 0;
    super::chains_of(&path, [0.0; 3], crate::turn::Orientation::PlusZ.into(), false, &mut chains, &mut count).unwrap();
    assert_eq!(count, super::MAX_POINTS);
    assert_eq!(chains.len(), 1);
    assert_eq!(chains[0].first(), Some(&[0.0, 0.0, -2.0]));
    assert_eq!(chains[0].last(), Some(&[19999.0, 0.0, -2.0]));
    path.moves.push(Move::Feed { to: Vec3::new(20000.0, 0.0, -2.0), feed: 100.0 });
    let error = super::chains_of(&path, [0.0; 3], crate::turn::Orientation::PlusZ.into(), false, &mut Vec::new(), &mut 0).unwrap_err();
    assert_eq!(error.field, "number");
}

#[test]
fn selected_preview_follows_the_operation_after_reorder_with_duplicate_names() {
    use crate::panel::jobs;
    let shallow = rect_op("Same", false, 5.0);
    let mut deep = shallow.clone();
    deep["params"]["depth"] = json!(8.0);
    let mut host = host_with(json!([shallow, deep]));
    let mut job = crate::job::load(&mut host, "Platte").unwrap();
    crate::job::save(&mut host, &job).unwrap();
    let rows = jobs::run(&mut host, jobs::REFRESH, json!({})).unwrap();
    let row = rows["rows"].as_array().unwrap().iter().find(|r| r["name"] == "2 Same").unwrap()["id"].clone();
    job.setups[0].operations.swap(0, 1);
    let mut other = job.clone();
    other.name = "Other job".into();
    other.setups[0].operations[0].params["depth"] = json!(12.0);
    crate::job::save(&mut host, &other).unwrap();
    crate::job::save(&mut host, &job).unwrap();
    let out = jobs::run(&mut host, jobs::PREVIEW, json!({"row":row})).unwrap();
    assert_eq!(out["job"], "Platte");
    assert_eq!(out["number"], 1);
    assert_eq!(line3d_points(&host).iter().map(|p| p[2]).fold(f64::INFINITY, f64::min), -3.0, "zero Z5 minus depth 8");
    job.setups[0].operations[0].skip = true;
    crate::job::save(&mut host, &job).unwrap();
    let kept = host.timeline.clone();
    assert!(jobs::run(&mut host, jobs::PREVIEW, json!({"row":row})).is_err());
    assert_eq!(host.timeline, kept);
}

#[test]
fn an_explicit_setup_draws_the_same_cut_in_all_24_frames_without_changing_the_current_setup() {
    use crate::turn::{Frame, Orientation::*};
    let directions = [PlusX, MinusX, PlusY, MinusY, PlusZ, MinusZ];
    let mut frames = 0;
    for tool in directions {
        for x in directions {
            let Ok(frame) = Frame::new(tool, Some(x)) else { continue };
            frames += 1;
            let mut host = host_with(json!([rect_op("Same name", false, 2.5)]));
            let mut job = crate::job::load(&mut host, "Platte").unwrap();
            let current = job.current.clone();
            let mut other = job.setups[0].clone();
            other.name = "Other".into();
            other.orientation = tool;
            other.x_axis = Some(x);
            other.zero.at = [50.0, 60.0, 70.0];
            job.setups.push(other);
            crate::job::save(&mut host, &job).unwrap();
            let out = preview_call(&mut host, json!({"job":"Platte", "setup":"Other"})).unwrap();
            assert_eq!(out["setup"], "Other");
            assert_eq!(out["snapshot"], true);
            assert_eq!(crate::job::load(&mut host, "Platte").unwrap().current, current);
            let points: Vec<_> = line3d_points(&host).into_iter().map(|p| frame.to_setup([p[0] - 50.0, p[1] - 60.0, p[2] - 70.0])).collect();
            for (axis, low, high) in [(0, -3.0, 43.0), (1, -3.0, 33.0)] {
                assert!((points.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min) - low).abs() < 1e-8);
                assert!((points.iter().map(|p| p[axis]).fold(f64::NEG_INFINITY, f64::max) - high).abs() < 1e-8);
            }
            assert!((points.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min) + 5.0).abs() < 1e-8);
            assert!(points.iter().any(|p| (p[2] + 2.5).abs() < 1e-8));
        }
    }
    assert_eq!(frames, 24);
}

#[test]
fn removing_a_setup_preview_clears_all_its_snapshots_but_keeps_user_sketches() {
    let mut host = host_with(json!([rect_op("Contour", false, 2.5)])).with_timeline(json!([{"id": 9, "name": "FCam Platte", "type": "Sketch"}]));
    preview_call(&mut host, json!({"job":"Platte"})).unwrap();
    preview_call(&mut host, json!({"job":"Platte", "number":1})).unwrap();
    // Removal does not plan: it works even when the operation was subsequently broken.
    let mut job = crate::job::load(&mut host, "Platte").unwrap();
    job.setups[0].operations[0].params.insert("depth".into(), json!(-1));
    crate::job::save(&mut host, &job).unwrap();
    let out = preview_call(&mut host, json!({"job":"Platte","action":"remove"})).unwrap();
    assert_eq!(out["removed"], 2);
    assert_eq!(host.timeline, vec![json!({"id":9,"name":"FCam Platte","type":"Sketch"})]);
    assert_eq!(preview_call(&mut host, json!({"job":"Platte","action":"remove"})).unwrap()["removed"], 0);
}

#[test]
fn renaming_and_deleting_jobs_clean_only_their_recorded_snapshots() {
    let mut host = host_with(json!([rect_op("Contour", false, 2.5)]));
    let job = crate::job::load(&mut host, "Platte").unwrap();
    crate::job::save(&mut host, &job).unwrap();
    preview_call(&mut host, json!({"job":"Platte"})).unwrap();
    crate::job::job(&mut host, serde_json::from_value(json!({"job":"Platte","kind":"rename_job","name":"Renamed"})).unwrap()).unwrap();
    assert!(host.timeline.is_empty());
    preview_call(&mut host, json!({"job":"Renamed"})).unwrap();
    crate::job::job(&mut host, serde_json::from_value(json!({"job":"Renamed","kind":"delete"})).unwrap()).unwrap();
    assert!(host.timeline.is_empty());
}

#[test]
fn colliding_preview_names_never_transfer_snapshot_ownership() {
    let mut host = host_with(json!([rect_op("Contour", false, 2.5)]));
    let mut first = crate::job::load(&mut host, "Platte").unwrap();
    first.name = "A".into();
    first.setups[0].name = "B".into();
    first.current = "B".into();
    let mut sibling = first.setups[0].clone();
    sibling.name = "C".into();
    first.setups.push(sibling);
    crate::job::save(&mut host, &first).unwrap();
    let mut second = first.clone();
    second.name = "A B".into();
    second.setups.truncate(1);
    crate::job::save(&mut host, &second).unwrap();
    let a = preview_call(&mut host, json!({"job":"A"})).unwrap();
    let b = preview_call(&mut host, json!({"job":"A B"})).unwrap();
    assert_eq!(a["sketch"], "FCam A B");
    assert_eq!(b["sketch"], "FCam A B (preview 2)");
    assert_eq!(host.timeline.len(), 2);
    preview_call(&mut host, json!({"job":"A","action":"remove"})).unwrap();
    assert_eq!(host.timeline.len(), 1);
    assert_eq!(host.timeline[0]["id"], b["id"]);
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

#[test]
fn the_view_counts_the_encoded_bytes_and_marks_each_operation_complete() {
    let mut host = host_with(json!([rect_op("Kontur", false, 2.5), rect_op("Aus", true, 2.5)]));
    let out = paths(&mut host, None);
    let ops = out["operations"].as_array().unwrap();
    // DATA-01: the reply's real encoded size, not just a point count.
    let encoded = serde_json::to_vec(&out["operations"]).unwrap().len();
    assert_eq!(out["bytes"].as_u64().unwrap() as usize, encoded, "{out}");
    assert_eq!(ops[0]["complete"], json!(true));
    assert_eq!(ops[0]["bytes"].as_u64().unwrap() as usize, serde_json::to_vec(&ops[0]["runs"]).unwrap().len());
    assert!(ops[1].get("complete").is_none() && ops[1].get("bytes").is_none(), "a skipped operation has neither: {}", ops[1]);
    assert_eq!(out["points"].as_u64().unwrap() as usize, run_points(&ops[0]).len() - ops[0]["runs"].as_array().unwrap().len() + 1);
}

#[test]
fn the_sketch_preview_and_the_window_view_show_the_same_moves_within_their_tolerances() {
    // DATA-01: both display adapters sample the same planned moves — the sketch at 0.01 mm chord
    // error in model coordinates, the window at 0.02 mm in work coordinates, rounded to 0.01 mm.
    let mut host = host_with(json!([rect_op("Kontur", false, 2.5)]));
    let _ = preview_call(&mut host, json!({"job": "Platte"})).unwrap();
    let sketch = line3d_points(&host);
    let out = paths(&mut host, None);
    // The sketch draws cutting chains only (no rapids); the view lists rapids too, so compare
    // the cutting runs of the view.
    let view: Vec<[f64; 3]> = run_points(&out["operations"][0]).into_iter().filter(|(_, rapid)| !rapid).map(|(p, _)| p).collect();
    assert!(!sketch.is_empty() && !view.is_empty());
    // The zero is (10, 20, 5): model = work + zero, so the extents agree within 0.02 + 0.005.
    let zero = out["work_frame"]["zero"].as_array().unwrap();
    let z: Vec<f64> = zero.iter().map(|v| v.as_f64().unwrap()).collect();
    for axis in 0..3 {
        let s_min = sketch.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min);
        let s_max = sketch.iter().map(|p| p[axis]).fold(f64::NEG_INFINITY, f64::max);
        let v_min = view.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min) + z[axis];
        let v_max = view.iter().map(|p| p[axis]).fold(f64::NEG_INFINITY, f64::max) + z[axis];
        assert!((s_min - v_min).abs() <= 0.025 && (s_max - v_max).abs() <= 0.025, "axis {axis}: sketch {s_min}..{s_max}, view {v_min}..{v_max}");
    }
    // Every planned cutting move's endpoint is drawn by both adapters, in the seam's order. The
    // window rounds to 0.01 mm and the sketch's chord tolerance is 0.01 mm, so allow 0.012.
    let job = crate::job::load(&mut host, "Platte").unwrap();
    let planned = crate::job::plan_setup(&mut host, &job, 0).unwrap();
    let cuts: Vec<[f64; 3]> = planned
        .operations
        .iter()
        .filter_map(|op| op.result.as_ref().and_then(|r| r.as_ref().ok()))
        .flat_map(|p| &p.program.operations)
        .flat_map(|o| &o.path.moves)
        .filter(|m| m.feed().is_some())
        .filter_map(|m| m.target().map(|t| [t.x, t.y, t.z]))
        .collect();
    assert!(!cuts.is_empty(), "the fixture cuts");
    let close = |a: &[f64; 3], b: &[f64; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 0.012);
    let mut at = 0;
    for cut in &cuts {
        let model = [cut[0] + z[0], cut[1] + z[1], cut[2] + z[2]];
        at = sketch[at..]
            .iter()
            .position(|p| close(p, &model))
            .map(|i| at + i)
            .unwrap_or_else(|| panic!("the sketch lacks the planned cut {cut:?} after point {at}"))
            + 1;
    }
    let mut at = 0;
    for cut in &cuts {
        at = view[at..]
            .iter()
            .position(|p| close(p, cut))
            .map(|i| at + i)
            .unwrap_or_else(|| panic!("the view lacks the planned cut {cut:?} after point {at}"))
            + 1;
    }
}

#[test]
fn the_view_names_its_display_contract_and_budgets_the_encoded_moves() {
    // DATA-01: the reply says which contract it is, and the encoded moves (not just points) stay
    // within the documented byte limit.
    let mut host = host_with(json!([rect_op("Kontur", false, 2.5)]));
    let out = paths(&mut host, None);
    assert_eq!(out["contract"], json!({"name": super::PATHS_CONTRACT, "version": super::PATHS_CONTRACT_VERSION}), "{out}");
    let budgeted: usize = out["operations"].as_array().unwrap().iter().filter_map(|op| op["bytes"].as_u64()).map(|b| b as usize).sum();
    assert!(budgeted <= super::MAX_VIEW_BYTES, "{budgeted} <= {}", super::MAX_VIEW_BYTES);
    assert!(out["design"].is_null(), "the fake host gives no design token: {out}");
}

#[test]
fn a_display_budget_omits_the_drawing_but_still_simulates_the_exact_plan() {
    // DATA-01: display completeness and simulation completeness are independent. A point budget
    // too small for the drawing omits its runs, yet the exact plan is still simulated from stock.
    let contour = rect_op("Kontur", false, 2.5);
    let job = json!({"format": "fcam-job", "version": 4, "name": "Platte", "current": "Aufspannung 1",
        "tools": [{"number": 1, "kind": "flat_endmill", "diameter": 6, "flute_length": 20, "feed": 600, "spindle_rpm": 12000}],
        "setups": [{"name": "Aufspannung 1", "post": "linuxcnc", "coolant": false,
            "zero": {"mode": "axes", "at": [0.0, 0.0, 0.0]},
            "stock": {"kind": "box", "min": [0.0, 0.0, -10.0], "max": [40.0, 30.0, 0.0]},
            "operations": [contour]}]});
    let mut host = host_with(json!([])).with_document(json!({"jobs": {"Platte": job}}));
    host.bodies = json!([{"name": "Body1", "bbox": {"min": [0.0, 0.0, -10.0], "max": [40.0, 30.0, 0.0]}}]);
    let request = super::PathsRequest { job: "Platte".into(), setup: None, simulate: true, cell: Some(1.0) };
    let out = super::paths_data_with(&mut host, &request, 1, super::MAX_VIEW_BYTES);
    let op = &out["operations"][0];
    assert!(op["error"].as_str().is_some_and(|e| e.contains("Punkte")), "{op}");
    assert_eq!(op["complete"], json!(false));
    assert!(op.get("runs").is_none(), "no truncated drawing: {op}");
    assert_eq!(out["simulation"]["complete"], json!(true), "the exact plan was simulated: {out}");
    assert!(out["simulation"].get("error").is_none(), "{out}");
}

#[test]
fn an_operation_over_the_byte_budget_is_omitted_without_truncating() {
    // DATA-01 byte-limit semantics: with almost no byte budget, an operation says so instead of
    // sending a truncated payload, and the following drawings are omitted too.
    let mut host = host_with(json!([rect_op("Kontur", false, 2.5), rect_op("Danach", false, 2.5)]));
    let request = super::PathsRequest { job: "Platte".into(), setup: None, simulate: false, cell: None };
    let out = super::paths_data_with(&mut host, &request, super::MAX_VIEW_POINTS, 1);
    let ops = out["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    for op in ops {
        assert!(op["error"].as_str().is_some_and(|e| e.contains("Bytes")), "{op}");
        assert_eq!(op["complete"], json!(false));
        assert!(op.get("runs").is_none(), "no truncated drawing: {op}");
    }
    // The same reply at the real budget draws both operations.
    let mut host = host_with(json!([rect_op("Kontur", false, 2.5), rect_op("Danach", false, 2.5)]));
    let out = super::paths_data(&mut host, &request);
    assert!(out["operations"].as_array().unwrap().iter().all(|op| op["runs"].as_array().is_some_and(|r| !r.is_empty())), "{out}");
}

fn simulated_contours(operations: Value) -> Value {
    let mut host = host_with(operations);
    let mut job = crate::job::load(&mut host, "Platte").unwrap();
    job.setups[0].stock = serde_json::from_value(json!({
        "kind":"box", "min":[5.0,15.0,-5.0], "max":[55.0,55.0,5.0]
    }))
    .unwrap();
    crate::job::save(&mut host, &job).unwrap();
    host.bodies = json!([{"name":"Body1","bbox":{"min":[10.0,20.0,-5.0],"max":[50.0,50.0,5.0]}}]);
    let request = super::PathsRequest { job: "Platte".into(), setup: None, simulate: true, cell: Some(1.0) };
    super::paths_data(&mut host, &request)
}

#[test]
fn display_capacity_does_not_make_exact_simulation_incomplete() {
    let dense = simulated_contours(json!([rect_op("Dense contour", false, 0.005)]));
    assert!(dense["operations"][0]["error"].as_str().unwrap_or_default().contains("zu viele Punkte"));
    assert_eq!(dense["operations"][0]["complete"], false);
    let sim = &dense["simulation"];
    assert!(sim.get("error").is_none(), "{sim}");
    assert_eq!(sim["operations"].as_array().unwrap().len(), 1);
    assert_eq!(sim["complete"], true, "Display capacity does not limit exact simulation");
    // Pin the exact dense contour's material removal on the 1 mm grid. Changing the stepdown
    // would also change its entry ramps, so it would not be an equivalent simulation.
    let removed = sim["removed"].as_f64().unwrap();
    assert!((removed - 3980.2065121047062).abs() < 1e-6, "removed={removed}");
    assert_eq!(sim["operations"][0]["removed"], sim["removed"]);
}

#[test]
fn failed_planning_keeps_simulation_incomplete_but_skipped_operations_do_not() {
    let valid = rect_op("Valid", false, 2.5);
    let mut invalid = rect_op("Invalid", false, 2.5);
    invalid["params"]["length"] = json!(-40);
    let out = simulated_contours(json!([valid, invalid]));
    assert!(out["operations"][1]["error"].is_string());
    assert_eq!(out["simulation"]["complete"], false);
    assert_eq!(out["simulation"]["operations"].as_array().unwrap().len(), 1);
    let mut skipped = invalid;
    skipped["skip"] = json!(true);
    let out = simulated_contours(json!([valid, skipped]));
    assert_eq!(out["simulation"]["complete"], true);
    assert_eq!(out["simulation"]["operations"].as_array().unwrap().len(), 1);
}
