use super::*;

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
    assert!(parse(&v).unwrap_err().contains("Format"));
    let mut v = sample();
    v["data"]["version"] = json!(2);
    assert!(parse(&v).unwrap_err().contains("neueren FCam"));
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
    assert!(!post.edits() && mv.edits() && Action::Remove { job: job.clone(), setup, number: 1 }.edits());
    let edit = Action::Edit { entry: "rect".into(), form: json!({}) };
    assert_eq!(edit.call(), None);
    assert!(!edit.touches_files() && Action::Edit { entry: "machine".into(), form: json!({}) }.touches_files());
    assert_eq!(post.done(&json!({"file": "Platte.ngc"})), "Programm geschrieben: cam/Platte.ngc");
    assert!(post.done(&json!({"file_note": "ohne Ordner"})).contains("ohne Ordner"));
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
    let take = Action::TakeTool { job: "Platte".into(), number: 7 };
    assert_eq!(take.call(), Some(("tool", json!({"job": "Platte", "number": 7, "take": true}))));
    assert!(take.edits());
    assert_eq!(take.done(&json!({})), "T7 in den Job „Platte“ übernommen");
    let machine = Action::RemoveMachine { name: "Fräse".into() };
    assert_eq!(machine.call(), Some(("machine", json!({"name": "Fräse", "remove": true}))));
    assert!(!machine.edits() && machine.touches_files());
}

#[test]
fn a_tool_or_machine_without_a_form_is_read_as_before() {
    let mut v = sample();
    v["data"]["library"] = json!({"tools": [{"number": 7, "kind": "t_slot", "line": "T7", "form": null}, {"number": 8, "line": "T8", "form": {"ziel": "library", "number": 8}}]});
    let o = parse(&v).unwrap();
    assert_eq!((o.library.tools[0].form.clone(), o.library.tools[1].form.clone()), (None, Some(json!({"ziel": "library", "number": 8}))));
    assert_eq!(o.machines.machines[0].form, None, "FCam 0.26 gives none");
}
