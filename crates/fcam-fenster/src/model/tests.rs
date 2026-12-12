use super::*;

#[test]
fn the_selection_names_the_first_selected_body() {
    assert_eq!(selected_body(&json!({"count": 0, "items": []})), None);
    assert_eq!(selected_body(&json!({"items": [{"kind": "face", "body": "Body 17"}]})), Some("Body 17".to_owned()));
    assert_eq!(selected_body(&json!({"items": [{"type": "body", "name": "Body 18"}]})), Some("Body 18".to_owned()));
}

#[test]
fn assembly_selection_is_refused_instead_of_drawing_the_component_at_the_origin() {
    assert!(assembly_selection(&json!({"items": [{"kind": "body", "source_body": "Part"}]})));
    assert!(assembly_selection(&json!({"items": [{"kind": "body", "occurrence_path": ["Asm", "Part"]}]})));
    assert!(!assembly_selection(&json!({"items": [{"kind": "body", "name": "Part", "occurrence_path": []}]})));
}

#[test]
fn the_model_is_transformed_into_the_setups_work_frame() {
    let frame = WorkFrame { zero: [50.0, 0.0, 20.0], axes: [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]] };
    let reply = json!({"body": "B", "component": 1, "frame": "component-local-mm",
        "positions": [[50, 0, 20], [60, 0, 20], [50, 10, 20]], "triangles": [[0, 1, 2]]});
    let mesh = BodyMesh::from_reply(&reply).unwrap().to_work(frame);
    assert_eq!(mesh.positions, vec![[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [10.0, 0.0, 0.0]]);
    assert_eq!(mesh.frame, "work-mm");
}

#[test]
fn the_model_mesh_is_checked_before_it_is_drawn() {
    let reply = json!({"body": "Box", "component": 1, "frame": "component-local-mm",
        "positions": [[0, 0, 0], [1, 0, 0], [0, 1, 0]], "triangles": [[0, 1, 2]]});
    let mesh = BodyMesh::from_reply(&reply).unwrap();
    assert_eq!((mesh.body.as_str(), mesh.positions.len(), mesh.triangles.len()), ("Box", 3, 1));
    let mut bad = reply.clone();
    bad["triangles"] = json!([[0, 1, 3]]);
    assert!(BodyMesh::from_reply(&bad).unwrap_err().contains("missing point"));
    let mut bad = reply.clone();
    bad["positions"] = json!([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, f64::NAN, 0.0]]);
    assert!(BodyMesh::from_reply(&bad).is_err());
}

#[test]
fn guided_forms_never_reuse_a_job_or_setup_name() {
    let mut data = sample();
    data["data"]["jobs"][0]["setups"][0]["form"] = json!({"post": "fanuc", "work_offset": 2});
    let mut overview = parse(&data).unwrap();
    let form = overview.jobs[0].setups[0].form.clone();
    assert_eq!((form["post"].as_str(), form["work_offset"].as_u64()), (Some("fanuc"), Some(2)));

    // The first new job is `job`; an existing one is never replaced by a guided default.
    assert_eq!(new_job_form(&overview), json!({"job": "job", "new": true}));
    overview.jobs.push(Job { name: "job".into(), ..Job::default() });
    assert_eq!(new_job_form(&overview), json!({"job": "job-2", "new": true}));

    let job = &overview.jobs[0];
    let setup = new_setup_form(job);
    assert_eq!((setup["name"].as_str(), setup["post"].as_str()), (Some("Setup 1"), Some("fanuc")), "the first free English name");
    assert_eq!(new_operation_form(job), json!({"job": "Platte", "add": true}));

    let mut with_second = job.clone();
    with_second.setups.push(Setup { name: "Setup 1".into(), ..Setup::default() });
    assert_eq!(new_setup_form(&with_second)["name"], "Setup 2");
}

fn sample() -> Value {
    json!({"Übersicht": ["…"], "data": {
        "format": "fcam-overview", "version": 1,
        "design": {"document_id": "d", "revision": "r:7"},
        "jobs": [
            {"name": "Platte", "setups": [{"name": "Aufspannung 1", "current": true, "about": ["LinuxCNC"], "operations": [
                {"number": 1, "name": "Rectangle pocket", "entry": "rect", "tool": 3, "skip": false, "detail": "Tiefe 4", "form": {"replace": 1}}
            ]}], "tools": [{"number": 3, "kind": "flat_endmill", "line": "T3 flat_endmill Ø6"}]},
            {"name": "Kaputt", "error": "ist beschädigt"}
        ],
        "library": {"error": "files.read:cam: not granted"},
        "machines": {"machines": [{"name": "Fräse", "line": "Fräse · Fräse"}]}
    }})
}

#[test]
fn the_overview_data_is_read_with_its_broken_parts_kept() {
    let o = parse(&sample()).unwrap();
    assert_eq!(o.design, Some(json!({"document_id": "d", "revision": "r:7"})));
    let op = &o.jobs[0].setups[0].operations[0];
    assert_eq!((op.number, op.entry.as_str(), op.tool, op.form.clone()), (1, "rect", 3, json!({"replace": 1})));
    assert_eq!(o.jobs[1].error.as_deref(), Some("ist beschädigt"));
    assert!(o.library.tools.is_empty() && o.library.error.is_some());
    assert_eq!(o.machines.machines[0].name, "Fräse");
}

#[test]
fn an_older_fcam_or_another_format_is_said() {
    assert!(parse(&json!({"Übersicht": []})).unwrap_err().contains("FCam 0.26"));
    let mut v = sample();
    v["data"]["format"] = json!("other");
    assert!(parse(&v).unwrap_err().contains("format"));
    let mut v = sample();
    v["data"]["version"] = json!(2);
    assert!(parse(&v).unwrap_err().contains("newer FCam"));
}

#[test]
fn each_action_is_the_job_entrys_fields() {
    let (job, setup) = ("Platte".to_owned(), "Aufspannung 1".to_owned());
    let skip = Action::Skip { job: job.clone(), setup: setup.clone(), number: 2, skip: true };
    assert_eq!(skip.call(), Some(("job", json!({"job": "Platte", "setup": "Aufspannung 1", "kind": "skip", "number": 2}))));
    let unskip = Action::Skip { job: job.clone(), setup: setup.clone(), number: 2, skip: false };
    assert_eq!(unskip.call().unwrap().1["kind"], "unskip");
    let mv = Action::Move { job: job.clone(), setup: setup.clone(), number: 2, to: 1 };
    assert_eq!(mv.call().unwrap().1["to"], 1);
    let post = Action::Post { job: job.clone(), setup: setup.clone() };
    assert_eq!(post.call().unwrap().1["save"], true);
    // "Programm anzeigen": the same post, written nowhere, and no edit of the design.
    let show = Action::Show { job: job.clone(), setup: setup.clone() };
    assert_eq!(show.call(), Some(("job", json!({"job": "Platte", "setup": "Aufspannung 1", "kind": "post", "save": false}))));
    assert!(!show.edits());
    assert_eq!(show.done(&json!({"gcode": ["G0 X0", "M30"]})), "program made (2 lines), not saved");
    assert!(!post.edits() && mv.edits() && Action::Remove { job: job.clone(), setup, number: 1 }.edits());
    let edit = Action::Edit { entry: "rect".into(), form: json!({}) };
    assert_eq!(edit.call(), None);
    assert!(!edit.touches_files() && Action::Edit { entry: "machine".into(), form: json!({}) }.touches_files());
    assert_eq!(post.done(&json!({"file": "Platte.ngc"})), "program written: cam/Platte.ngc");
    assert!(post.done(&json!({"file_note": "ohne Ordner"})).contains("ohne Ordner"));
    assert_eq!(
        post.done(&json!({"file": "Platte.ngc", "sheet": "Platte.einrichteblatt.html"})),
        "program written: cam/Platte.ngc, setup sheet cam/Platte.einrichteblatt.html"
    );
    assert_eq!(
        post.done(&json!({"file": "Platte.ngc", "machine_file": "Fräse/Platte.ngc"})),
        "program written: cam/Platte.ngc, also cam/Fräse/Platte.ngc",
        "the copy in the machine's own folder"
    );
    assert!(
        post.done(&json!({"file": "Platte.ngc", "sheet_note": "Einrichteblatt nicht gespeichert"})).ends_with("; Einrichteblatt nicht gespeichert")
    );
}

#[test]
fn a_tool_is_chosen_and_a_job_deleted_through_the_job_entry() {
    let set = Action::SetTool { job: "Platte".into(), setup: "Aufspannung 1".into(), number: 2, tool: 4 };
    assert_eq!(set.call(), Some(("job", json!({"job": "Platte", "setup": "Aufspannung 1", "kind": "tool", "number": 2, "tool": 4}))));
    let delete = Action::DeleteJob { job: "Platte".into() };
    assert_eq!(delete.call(), Some(("job", json!({"job": "Platte", "kind": "delete"}))));
    assert!(set.edits() && delete.edits(), "both change the design");
}

#[test]
fn the_job_tools_that_suit_an_operation_come_from_fcams_kinds() {
    let mut v = sample();
    v["data"]["jobs"][0]["setups"][0]["operations"][0]["kinds"] = json!(["flat_endmill", "bull_nose"]);
    v["data"]["new_operations"] =
        json!({"model-bore": [{"kind": "flat_endmill", "set": {"kind": "helix"}}, {"kind": "tap", "set": {"kind": "tap"}}]});
    let o = parse(&v).unwrap();
    let op = &o.jobs[0].setups[0].operations[0];
    assert!(suits(&op.kinds, "bull_nose") && !suits(&op.kinds, "drill"));
    // An older FCam names no kinds: every tool is offered, and the menu opens the form directly.
    assert!(suits(&[], "drill"));
    assert!(new_tools(&o, "sketch").is_empty());
    let tap = &new_tools(&o, "model-bore")[1];
    let form = new_operation_form_with(&o.jobs[0], 7, &tap.set);
    assert_eq!(form, json!({"job": "Platte", "add": true, "kind": "tap", "tool_number": 7}));
}

#[test]
fn tools_and_machines_are_the_tool_and_machine_entrys_fields() {
    let in_job = Action::RemoveTool { job: Some("Platte".into()), number: 3 };
    assert_eq!(in_job.call(), Some(("tool", json!({"job": "Platte", "number": 3, "remove": true}))));
    // A job's tool is in the design; the library and the machines are files in the `cam` folder.
    assert!(in_job.edits() && !in_job.touches_files());
    let in_library = Action::RemoveTool { job: None, number: 3 };
    assert_eq!(in_library.call(), Some(("tool", json!({"ziel": "library", "number": 3, "remove": true}))));
    assert!(!in_library.edits() && in_library.touches_files());
    let machine = Action::RemoveMachine { name: "Fräse".into() };
    assert_eq!(machine.call(), Some(("machine", json!({"name": "Fräse", "remove": true}))));
    assert!(!machine.edits() && machine.touches_files());
    let in_set = Action::RemoveMachineTool { machine: "Fräse".into(), number: 4 };
    assert_eq!(in_set.call(), Some(("tool", json!({"ziel": "machine", "machine": "Fräse", "number": 4, "remove": true}))));
    assert!(!in_set.edits() && in_set.touches_files());
}

#[test]
fn a_job_is_copied_or_renamed_with_the_job_entry() {
    let copy = Action::CopyJob { job: "Platte".into(), name: "Platte 2".into() };
    assert_eq!(copy.call(), Some(("job", json!({"job": "Platte", "kind": "copy", "name": "Platte 2"}))));
    assert!(copy.edits());
    assert_eq!(copy.done(&json!({})), "job “Platte” copied as “Platte 2”");
    let rename = Action::RenameJob { job: "Platte".into(), name: "Deckel".into() };
    assert_eq!(rename.call().unwrap().1["kind"], "rename_job");
    assert_eq!(free_job_name(&parse(&sample()).unwrap(), "Platte"), "Platte copy");
}

#[test]
fn tools_and_machines_copy_between_jobs_machines_setups_and_the_library() {
    let into_job = Action::CopyTools { from: ToolOwner::Library, to: ToolOwner::Job("Platte".into()), only: Some(7) };
    assert_eq!(into_job.call(), Some(("tool", json!({"action": "copy", "ziel": "job", "job": "Platte", "only": 7}))));
    assert!(into_job.edits() && !into_job.touches_files(), "a job is in the design");
    assert_eq!(into_job.done(&json!({"copied": [7]})), "T7 copied from tool library to Job “Platte”");
    let set = Action::CopyTools { from: ToolOwner::Job("Platte".into()), to: ToolOwner::Machine("Fräse".into()), only: None };
    assert_eq!(set.call(), Some(("tool", json!({"action": "copy", "from_job": "Platte", "ziel": "machine", "machine": "Fräse"}))));
    assert!(!set.edits() && set.touches_files(), "the machine list is a file");
    assert_eq!(set.done(&json!({"copied": [1, 2]})), "2 tools copied from Job “Platte” to Machine “Fräse”");
    let back = Action::CopyTools { from: ToolOwner::Machine("Fräse".into()), to: ToolOwner::Library, only: None };
    assert_eq!(back.call(), Some(("tool", json!({"action": "copy", "from_machine": "Fräse", "ziel": "library"}))));

    let copy = Action::CopyMachine { from: "Fräse".into(), name: "Fräse 2".into() };
    assert_eq!(copy.call(), Some(("machine", json!({"name": "Fräse 2", "copy_from": "Fräse"}))));
    assert!(!copy.edits() && copy.touches_files());
    let own = Action::SetSetupMachine { job: "Platte".into(), setup: "Unten".into(), machine: Some("Fräse".into()) };
    assert_eq!(own.call(), Some(("job", json!({"job": "Platte", "setup": "Unten", "kind": "setup_machine", "machine": "Fräse"}))));
    assert!(own.edits());
    let follow = Action::SetSetupMachine { job: "Platte".into(), setup: "Unten".into(), machine: None };
    assert_eq!(follow.call().unwrap().1["machine"], "job", "back on the job's machine");

    // Every place tools go, and a setup's own list before the job's.
    let mut v = sample();
    v["data"]["jobs"][0]["setups"][0]["tools"] = json!([{"number": 4, "kind": "drill", "line": "T4", "from": "machine"}]);
    v["data"]["jobs"][0]["setups"][0]["runs_on"] = json!("Fräse");
    let o = parse(&v).unwrap();
    let job = &o.jobs[0];
    assert_eq!(setup_tools(job, &job.setups[0]).iter().map(|t| t.number).collect::<Vec<_>>(), [4]);
    assert_eq!(job.setups[0].runs_on.as_deref(), Some("Fräse"));
    let owners = ToolOwner::all(&o);
    assert_eq!(owners.first(), Some(&ToolOwner::Job("Platte".into())));
    assert_eq!(owners.last(), Some(&ToolOwner::Library));
    let mut older = sample();
    older["data"]["jobs"][0]["setups"][0].as_object_mut().unwrap().remove("tools");
    let o = parse(&older).unwrap();
    assert_eq!(setup_tools(&o.jobs[0], &o.jobs[0].setups[0]).len(), o.jobs[0].tools.len(), "an older FCam: the job's tools");
}

#[test]
fn a_tool_or_machine_without_a_form_is_read_as_before() {
    let mut v = sample();
    v["data"]["library"] = json!({"tools": [{"number": 7, "kind": "t_slot", "line": "T7", "form": null}, {"number": 8, "line": "T8", "form": {"ziel": "library", "number": 8}}]});
    let o = parse(&v).unwrap();
    assert_eq!((o.library.tools[0].form.clone(), o.library.tools[1].form.clone()), (None, Some(json!({"ziel": "library", "number": 8}))));
    assert_eq!(o.machines.machines[0].form, None, "FCam 0.26 gives none");
}

#[test]
fn the_paths_of_fcam_028_are_read_with_the_tree() {
    let result = json!({"data": {"format": "fcam-overview", "version": 1, "jobs": [],
        "paths": {"job": "Platte", "setup": "Aufspannung 1", "orientation": "Werkzeug von +Z (oben)",
            "stock": {"kind": "round", "center": [0.0, 0.0], "radius": 15.0, "inner": 5.0, "z": [-30.0, 0.0]},
            "operations": [
                {"number": 1, "name": "Kontur", "tools": [{"number": 1, "diameter": 6.0}],
                 "runs": [{"rapid": true, "points": [[0.0, 0.0, 5.0], [-3.0, -3.0, 5.0]]}]},
                {"number": 2, "name": "Aus", "skip": true},
                {"number": 3, "name": "Kaputt", "error": "zu tief"}],
            "points": 2}}});
    let overview = parse(&result).unwrap();
    let paths = overview.paths.unwrap();
    assert_eq!(paths.stock, Some(Stock::Round { center: [0.0, 0.0], radius: 15.0, inner: 5.0, z: [-30.0, 0.0] }));
    assert_eq!(paths.operations[0].runs[0].points[1], [-3.0, -3.0, 5.0]);
    assert_eq!(paths.operations[0].tools[0].diameter, 6.0);
    assert!(paths.operations[1].skip && paths.operations[1].runs.is_empty());
    assert_eq!(paths.operations[2].error.as_deref(), Some("zu tief"));
    // FCam 0.27 has no paths: the tree reads as before.
    assert!(parse(&json!({"data": {"format": "fcam-overview", "version": 1}})).unwrap().paths.is_none());
}

#[test]
fn the_paths_contract_and_design_revision_are_checked_before_drawing() {
    let paths = |contract: Value, design: Value| {
        json!({"data": {"format": "fcam-overview", "version": 1,
            "design": {"document_id": "d1", "revision": 7}, "jobs": [],
            "paths": {"contract": contract, "design": design, "job": "Platte",
                "operations": [{"number": 1, "name": "Kontur",
                    "runs": [{"rapid": true, "points": [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]}]}]}}})
    };
    // The contract this window reads and the tree's own revision: drawn.
    let o = parse(&paths(json!({"name": PATHS_CONTRACT, "version": PATHS_VERSION}), json!({"document_id": "d1", "revision": 7}))).unwrap();
    let shown = o.paths.unwrap();
    assert!(shown.contract.is_some() && shown.operations.len() == 1 && shown.error.is_none(), "{shown:?}");
    // A newer contract is refused, and its possibly changed fields are not drawn.
    let o = parse(&paths(json!({"name": PATHS_CONTRACT, "version": PATHS_VERSION + 1}), json!({"document_id": "d1", "revision": 7}))).unwrap();
    let refused = o.paths.unwrap();
    assert!(refused.error.as_deref().is_some_and(|e| e.contains("newer FCam")), "{refused:?}");
    assert!(refused.operations.is_empty() && refused.simulation.is_none());
    // An unknown contract name is refused too.
    let o = parse(&paths(json!({"name": "something-else", "version": 1}), json!({"document_id": "d1", "revision": 7}))).unwrap();
    assert!(o.paths.unwrap().error.as_deref().is_some_and(|e| e.contains("unknown format")));
    // A paths payload planned from another revision is not shown as current.
    let o = parse(&paths(json!({"name": PATHS_CONTRACT, "version": 1}), json!({"document_id": "d1", "revision": 6}))).unwrap();
    let stale = o.paths.unwrap();
    assert!(stale.error.as_deref().is_some_and(|e| e.contains("different design revisions")), "{stale:?}");
    assert!(stale.operations.is_empty());
}

#[test]
fn paths_replies_without_a_contract_still_read_as_before() {
    // Migration: an older FCam gives no contract; the fields this window already knows stay readable.
    let old = json!({"data": {"format": "fcam-overview", "version": 1, "jobs": [],
        "paths": {"job": "Platte", "operations": [{"number": 1, "name": "Kontur",
            "runs": [{"rapid": true, "points": [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]}]}]}}});
    let paths = parse(&old).unwrap().paths.unwrap();
    assert!(paths.contract.is_none() && paths.error.is_none());
    assert_eq!(paths.operations[0].runs[0].points.len(), 2);
}

#[test]
fn the_overview_asks_for_the_paths_only_while_they_are_shown() {
    use crate::worker::{PathsFor, overview_params};
    assert_eq!(overview_params(None, false), json!({"data": true}));
    assert_eq!(overview_params(None, true), json!({"data": true}), "no paths, nothing to simulate");
    let p = PathsFor { job: "Platte".into(), setup: "Aufspannung 2".into() };
    assert_eq!(overview_params(Some(&p), false), json!({"data": true, "paths": {"job": "Platte", "setup": "Aufspannung 2"}}));
}

#[test]
fn the_simulation_is_asked_for_only_when_switched_on() {
    use crate::worker::{PathsFor, overview_params};
    let p = PathsFor { job: "Platte".into(), setup: "Aufspannung 2".into() };
    assert_eq!(overview_params(Some(&p), true), json!({"data": true, "paths": {"job": "Platte", "setup": "Aufspannung 2", "simulate": true}}));
    // Off sends exactly what FCam 0.28 to 0.32 understand.
    assert!(overview_params(Some(&p), false)["paths"].get("simulate").is_none());
}

fn simulated(mesh: Value) -> Value {
    json!({"data": {"format": "fcam-overview", "version": 1, "jobs": [],
        "paths": {"job": "Platte", "setup": "Aufspannung 1", "operations": [],
            "simulation": {"cell": 0.5, "removed": 2000.0, "complete": true, "warnings": [], "mesh": mesh}}}})
}

#[test]
fn a_sound_simulated_stock_is_kept() {
    let o = parse(&simulated(json!({"positions": [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], "triangles": [[0, 1, 2]]}))).unwrap();
    let sim = o.paths.unwrap().simulation.unwrap();
    assert_eq!(sim.mesh.unwrap().triangles, vec![[0, 1, 2]]);
    assert!(sim.warnings.is_empty());
}

#[test]
fn a_simulated_stock_naming_a_missing_point_is_dropped_and_said() {
    let o = parse(&simulated(json!({"positions": [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], "triangles": [[0, 1, 9]]}))).unwrap();
    let paths = o.paths.unwrap();
    let sim = paths.simulation.unwrap();
    assert!(sim.mesh.is_none(), "unchecked host indices are never drawn");
    assert_eq!(sim.removed, 2000.0, "the numbers still show");
    assert!(sim.warnings.iter().any(|w| w.contains("missing point")), "{:?}", sim.warnings);
    let empty = parse(&simulated(json!({"positions": [], "triangles": []}))).unwrap();
    assert!(empty.paths.unwrap().simulation.unwrap().mesh.is_none());
}

#[test]
fn the_designs_sketches_are_read_and_an_older_fcam_lists_none() {
    assert!(parse(&sample()).unwrap().sketches.is_empty());
    let mut v = sample();
    v["data"]["sketches"] = json!([{"name": "Kontur", "curves": 6, "profiles": 1}]);
    let o = parse(&v).unwrap();
    assert_eq!(o.sketches, [SketchRow { name: "Kontur".into(), curves: 6, profiles: 1 }]);
}

#[test]
fn without_a_selection_the_jobs_own_body_is_the_workpiece() {
    let names = body_names(&json!({"bodies": ["Spannmittel", "Platte"]}));
    assert_eq!(names, ["Spannmittel", "Platte"]);
    assert_eq!(body_names(&json!({"bodies": [{"name": "Body1"}]})), ["Body1"]);
    let mut o = parse(&sample()).unwrap();
    // No toolpaths shown: the design's first body.
    assert_eq!(workpiece(&o, &names).as_deref(), Some("Spannmittel"));
    o.paths = Some(Paths { job: "Platte".into(), ..Paths::default() });
    o.jobs[0].setups[0].operations[0].form = json!({"body": "Platte", "replace": 1});
    assert_eq!(workpiece(&o, &names).as_deref(), Some("Platte"), "the body the job's operation cuts");
    assert_eq!(workpiece(&o, &[]), None);
}

#[test]
fn the_machine_name_field_suggests_the_machines_there_and_opens_a_new_one_by_its_name() {
    use super::{MachineRow, machine_form_for, machine_matches};
    let row = |name: &str| MachineRow {
        name: name.into(),
        line: format!("{name} · mill"),
        form: Some(serde_json::json!({"name": name, "max_feed": 5000})),
        tools: Vec::new(),
    };
    let rows = [row("Routron"), row("Fräse 1"), row("Fräse 2")];
    let (exact, similar) = machine_matches(&rows, "");
    assert!(exact.is_none());
    assert_eq!(similar.len(), 3, "nothing typed: all");
    let (exact, similar) = machine_matches(&rows, "fräse");
    assert!(exact.is_none());
    assert_eq!(similar.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Fräse 1", "Fräse 2"]);
    let (exact, _) = machine_matches(&rows, " routron ");
    assert_eq!(exact.map(|m| m.name.as_str()), Some("Routron"));
    assert_eq!(machine_form_for(&rows, "routron")["max_feed"], 5000, "an existing name opens that machine");
    assert_eq!(machine_form_for(&rows, " Laser "), serde_json::json!({"name": "Laser"}));
    assert_eq!(machine_form_for(&rows, ""), serde_json::json!({}));
}

#[test]
fn a_job_is_given_its_machine_through_the_job_entry() {
    let set = Action::SetMachine { job: "Platte".into(), machine: Some("Routron".into()) };
    assert_eq!(set.call(), Some(("job", json!({"job": "Platte", "kind": "machine", "machine": "Routron"}))));
    let none = Action::SetMachine { job: "Platte".into(), machine: None };
    assert_eq!(none.call(), Some(("job", json!({"job": "Platte", "kind": "machine", "machine": ""}))));
    assert!(set.edits(), "it changes the design");
    let mut v = sample();
    v["data"]["jobs"][0]["machine"] = json!("Routron");
    assert_eq!(super::parse(&v).unwrap().jobs[0].machine.as_deref(), Some("Routron"));
}

#[test]
fn renumbering_a_tool_asks_fcam_for_its_owner_and_says_how_many_operations_followed() {
    let job = Action::RenumberTool { owner: ToolOwner::Job("Platte".into()), from: 3, to: 5 };
    let (entry, fields) = job.call().unwrap();
    assert_eq!(entry, "tool");
    assert_eq!(fields, json!({"action": "renumber", "number": 3, "to_number": 5, "ziel": "job", "job": "Platte"}));
    assert!(job.edits() && !job.touches_files());
    assert_eq!(job.done(&json!({"renumbered": {"operations": ["1", "2"]}})), "Job “Platte”: T3 is now T5, 2 operations changed");
    let machine = Action::RenumberTool { owner: ToolOwner::Machine("Fräse".into()), from: 1, to: 2 };
    assert_eq!(machine.call().unwrap().1["machine"], "Fräse");
    assert!(machine.edits() && machine.touches_files(), "the machine list and the jobs on it");
    let library = Action::RenumberTool { owner: ToolOwner::Library, from: 1, to: 2 };
    assert_eq!(library.call().unwrap().1["ziel"], "library");
    assert!(!library.edits() && library.touches_files());
    assert_eq!(library.done(&json!({"renumbered": {"operations": []}})), "tool library: T1 is now T2");
}

#[test]
fn a_library_tool_is_missing_the_same_in_the_job_or_its_machine_or_its_number_taken() {
    let tool = |number: u32, line: &str| ToolRow { number, line: line.into(), ..Default::default() };
    let drill = tool(5, "T5 Bohrer Ø5");
    let mut job = Job { name: "J".into(), tools: vec![tool(1, "T1 Fräser Ø6")], ..Default::default() };
    assert_eq!(in_job(&drill, &job, &[]), InJob::Missing);
    job.tools.push(drill.clone());
    assert_eq!(in_job(&drill, &job, &[]), InJob::Same);
    job.tools[1] = tool(5, "T5 Fräser Ø10");
    assert_eq!(in_job(&drill, &job, &[]), InJob::Taken("T5 Fräser Ø10".into()));
    // Not in the job, but in the tool set of the machine it runs on (named in any case).
    job.tools.truncate(1);
    job.machine = Some("haas".into());
    let mut machine = MachineRow { name: "Haas".into(), line: "Haas".into(), tools: vec![drill.clone()], ..Default::default() };
    assert_eq!(in_job(&drill, &job, std::slice::from_ref(&machine)), InJob::InMachine("Haas".into()));
    machine.tools[0] = tool(5, "T5 Senker");
    assert_eq!(in_job(&drill, &job, std::slice::from_ref(&machine)), InJob::Taken("T5 Senker".into()));
    // The job's own tool counts first.
    job.tools.push(drill.clone());
    assert_eq!(in_job(&drill, &job, &[machine]), InJob::Same);
}

#[test]
fn new_things_go_to_the_job_with_the_current_setup() {
    let setup = |current| Setup { name: "A".into(), current, ..Default::default() };
    let mut o = Overview::default();
    assert!(current_job(&o).is_none());
    o.jobs = vec![
        Job { name: "kaputt".into(), error: Some("x".into()), ..Default::default() },
        Job { name: "eins".into(), setups: vec![setup(false)], ..Default::default() },
        Job { name: "zwei".into(), setups: vec![setup(true)], ..Default::default() },
    ];
    assert_eq!(current_job(&o).unwrap().name, "zwei");
    o.jobs[2].setups[0].current = false;
    assert_eq!(current_job(&o).unwrap().name, "eins", "else the first readable job");
}

#[test]
fn a_setup_is_offered_the_library_tools_whose_numbers_are_free() {
    let tool = |number: u32, line: &str| ToolRow { number, line: line.into(), ..Default::default() };
    let library = vec![tool(1, "T1 Fräser Ø6"), tool(2, "T2 Bohrer Ø5"), tool(7, "T7 Fase 90°")];
    // T1 is the setup's already (the same), T2 holds another tool there: only T7 is free.
    let have = vec![tool(1, "T1 Fräser Ø6"), tool(2, "T2 Fräser Ø10")];
    let offered: Vec<u32> = from_library(&library, &have).iter().map(|t| t.number).collect();
    assert_eq!(offered, vec![7]);
    assert_eq!(from_library(&library, &[]).len(), 3);
}

#[test]
fn a_new_tool_opens_with_the_lowest_free_number_and_never_replaces_one() {
    let tool = |number: u32| ToolRow { number, line: format!("T{number}"), ..Default::default() };
    let form = new_tool_form(&[tool(1), tool(2), tool(4)], json!({"ziel": "library"}));
    assert_eq!(form, json!({"ziel": "library", "action": "add", "number": 3}));
    let form = new_tool_form(&[], json!({"ziel": "job", "job": "J"}));
    assert_eq!((form["number"].as_u64(), form["job"].as_str()), (Some(1), Some("J")));
}

#[test]
fn the_view_follows_the_current_setup_when_it_has_something_to_cut() {
    let op = |skip| Operation { number: 1, name: "Kontur".into(), skip, ..Default::default() };
    let setup = |name: &str, current, ops: Vec<Operation>| Setup { name: name.into(), current, operations: ops, ..Default::default() };
    let mut o = Overview {
        jobs: vec![Job {
            name: "Platte".into(),
            setups: vec![setup("A", false, vec![op(false)]), setup("B", true, vec![op(false)])],
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(active_setup(&o), Some(("Platte".into(), "B".into())));
    // Only skipped operations, or none: nothing to show.
    o.jobs[0].setups[1].operations[0].skip = true;
    assert_eq!(active_setup(&o), None);
    o.jobs[0].setups[1].operations.clear();
    assert_eq!(active_setup(&o), None);
}

#[test]
fn prerequisite_messages_support_old_new_and_future_plugins() {
    let mut data = sample();
    let setup = &mut data["data"]["jobs"][0]["setups"][0];
    setup["problems"] = json!(["Legacy setup problem", "Future setup problem"]);
    setup["problem_details"] = json!([{"code":"no_operations"}, {"code":"future_code"}]);
    setup["operations"][0]["problem"] = json!("Legacy tool problem");
    let overview = parse(&data).unwrap();
    let setup = &overview.jobs[0].setups[0];
    assert_eq!(setup.problem_messages(), ["No operations yet. Add an operation to this setup.", "Future setup problem"]);
    assert_eq!(setup.operations[0].problem_message().as_deref(), Some("Legacy tool problem"));
    // Missing or malformed optional arguments fall back to the original host diagnostic.
    for detail in [json!({"code":"future_tool"}), json!({"code":"missing_tool"}), json!({"code":"missing_tool", "number":"bad"})] {
        data["data"]["jobs"][0]["setups"][0]["operations"][0]["problem_detail"] = detail;
        let overview = parse(&data).unwrap();
        assert_eq!(overview.jobs[0].setups[0].operations[0].problem_message().as_deref(), Some("Legacy tool problem"));
    }
    let old = parse(&sample()).unwrap();
    assert!(old.jobs[0].setups[0].problem_messages().is_empty());
    assert!(old.jobs[0].setups[0].operations[0].problem_message().is_none());
}

#[test]
fn every_known_prerequisite_has_an_actionable_message() {
    for (wire, expected) in [
        (
            json!({"code":"missing_machine", "machine":"Test mill"}),
            "Machine \"Test mill\" is not in the machine list. Choose another machine or add it to the list.",
        ),
        (json!({"code":"no_operations"}), "No operations yet. Add an operation to this setup."),
        (json!({"code":"all_skipped"}), "All operations are skipped. Include an operation to create a program."),
        (
            json!({"code":"missing_tool", "number":7}),
            "T7 is missing from this setup. Choose an available tool or add it to the job or machine tool set.",
        ),
        (
            json!({"code":"unsuitable_tool", "number":7, "actual":"drill", "expected":["flat_endmill", "ball_endmill"]}),
            "T7 has kind drill; this operation needs flat_endmill or ball_endmill. Choose a compatible tool.",
        ),
    ] {
        let problem: Problem = serde_json::from_value(wire).unwrap();
        assert_eq!(problem.text().as_deref(), Some(expected));
    }
}
