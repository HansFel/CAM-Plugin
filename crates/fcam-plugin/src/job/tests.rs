use crate::{EntryError, Host, execute_with};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A granted folder in memory. Reading a file that isn't there fails, as in the app.
#[derive(Default)]
struct Folder {
    files: BTreeMap<(String, String), Vec<u8>>,
}

impl Host for Folder {
    fn run(&mut self, command: &str, _: Value) -> Result<Value, EntryError> {
        Err(EntryError::host(command, "no design in this test"))
    }

    fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
        self.files.insert((grant.into(), path.into()), data.to_vec());
        Ok(())
    }

    fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        self.files
            .get(&(grant.into(), path.into()))
            .cloned()
            .ok_or_else(|| EntryError::host(super::READ_FILE, format!("files.read:{grant}: {path} not found")))
    }
}

impl Folder {
    fn job(&self, name: &str) -> Value {
        let bytes = &self.files[&("cam".to_owned(), format!("{name}.fcam.json"))];
        serde_json::from_slice(bytes).unwrap()
    }
}

fn run(folder: &mut Folder, entry: &str, params: Value) -> Result<Value, EntryError> {
    execute_with(folder, entry, &params.to_string()).map(|text| serde_json::from_str(&text).unwrap())
}

/// A new job "Platte" with T1 a Ø6 end mill and T2 a Ø5 drill.
fn platte() -> Folder {
    let mut folder = Folder::default();
    run(&mut folder, "setup", json!({"job": "Platte", "new": true, "post": "linuxcnc"})).unwrap();
    run(
        &mut folder,
        "tool",
        json!({"job": "Platte", "number": 1, "kind": "flat_endmill", "diameter": 6, "flute_length": 20, "feed": 600, "spindle_rpm": 12000}),
    )
    .unwrap();
    run(
        &mut folder,
        "tool",
        json!({"job": "Platte", "number": 2, "kind": "drill", "diameter": 5, "flute_length": 30, "feed": 150, "spindle_rpm": 3000}),
    )
    .unwrap();
    folder
}

const RECT: &str = r#"{"kind": "contour", "length": 40, "width": 30, "depth": 5, "stepdown": 2.5, "tool_number": 1}"#;

fn rect() -> Value {
    serde_json::from_str(RECT).unwrap()
}

fn with(mut params: Value, extra: Value) -> Value {
    for (k, v) in extra.as_object().unwrap() {
        params[k] = v.clone();
    }
    params
}

#[test]
fn a_new_setup_writes_a_readable_versioned_job() {
    let mut folder = Folder::default();
    let shown = run(
        &mut folder,
        "setup",
        json!({"job": "Platte", "new": true, "zero_x": -20, "zero_y": 5.5, "zero_z": 12, "post": "fanuc", "work_offset": 2}),
    )
    .unwrap();
    assert_eq!(shown["file"], "Platte.fcam.json");
    let text = String::from_utf8(folder.files[&("cam".to_owned(), "Platte.fcam.json".to_owned())].clone()).unwrap();
    assert!(text.ends_with("}\n") && !text.contains('\r') && text.lines().count() > 5, "pretty JSON with LF: {text}");
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"format": "fcam-job", "version": 1, "name": "Platte", "setup": {"zero": [-20.0, 5.5, 12.0], "post": "fanuc", "work_offset": 2, "coolant": false}, "tools": [], "operations": []})
    );
}

#[test]
fn a_setup_without_new_needs_the_job_and_keeps_its_tools() {
    let mut folder = Folder::default();
    let e = run(&mut folder, "setup", json!({"job": "Platte"})).unwrap_err();
    assert_eq!(e.command.as_deref(), Some("files.read-file"));
    let mut folder = platte();
    run(&mut folder, "setup", json!({"job": "Platte", "coolant": true})).unwrap();
    let job = folder.job("Platte");
    assert_eq!(job["setup"]["coolant"], true);
    assert_eq!(job["tools"].as_array().unwrap().len(), 2, "changing the setup keeps the tools");
}

#[test]
fn an_operation_in_a_job_cuts_with_the_jobs_tool_and_post_and_is_added() {
    let mut folder = platte();
    let shown = run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    // The same rectangle with the tool and post written out, as before jobs.
    let alone = run(
        &mut folder,
        "rect",
        with(rect(), json!({"tool_diameter": 6, "flute_length": 20, "feed": 600, "spindle_rpm": 12000, "post": "linuxcnc"})),
    )
    .unwrap();
    assert_eq!(shown["gcode"], alone["gcode"]);
    assert_eq!(shown["job"], json!({"name": "Platte", "number": 1}));
    let job = folder.job("Platte");
    assert_eq!(
        job["operations"],
        json!([{"name": "Rectangle contour", "entry": "rect", "skip": false, "params": rect()}]),
        "only the dialog's own fields are kept"
    );
}

#[test]
fn without_add_an_operation_is_only_shown() {
    let mut folder = platte();
    let shown = run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "add": false}))).unwrap();
    assert!(shown["gcode"].as_array().unwrap().len() > 10);
    assert_eq!(folder.job("Platte")["operations"], json!([]));
}

#[test]
fn the_job_owns_the_setup_and_tool_fields() {
    let mut folder = platte();
    let e = run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "post": "fanuc"}))).unwrap_err();
    assert_eq!(e.field, "post");
    assert!(e.reason.contains("Aufspannung"), "{}", e.reason);
    let e = run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "tool_diameter": 8}))).unwrap_err();
    assert_eq!(e.field, "tool_diameter");
    assert!(e.reason.contains("Werkzeug"), "{}", e.reason);
}

#[test]
fn a_tool_the_job_lacks_or_of_the_wrong_kind_is_refused() {
    let mut folder = platte();
    let e = run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "tool_number": 3}))).unwrap_err();
    assert_eq!(e.field, "tool_number");
    assert!(e.reason.contains("T3 ist nicht im Job"), "{}", e.reason);
    let e = run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "tool_number": 2}))).unwrap_err();
    assert_eq!(e.field, "tool_number");
    assert!(e.reason.contains("drill") && e.reason.contains("flat_endmill"), "{}", e.reason);
}

#[test]
fn posting_the_job_changes_tools_between_operations_and_lists_them() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let holes = json!({"job": "Platte", "x": 10, "y": 10, "columns": 2, "spacing_x": 20, "depth": 8, "tool_number": 2});
    run(&mut folder, "hole-pattern", holes).unwrap();
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "file": "platte"})).unwrap();
    let lines: Vec<&str> = posted["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    let t1 = lines.iter().position(|l| *l == "T1 M6").unwrap();
    let t2 = lines.iter().position(|l| *l == "T2 M6").unwrap();
    assert!(t1 < t2, "the contour first, then the holes");
    assert_eq!(lines.iter().filter(|l| l.ends_with(" M6")).count(), 2, "one change per tool");
    assert_eq!(posted["readback"]["within"], true);
    let listed = posted["operations"].as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!((listed[0]["tools"].clone(), listed[1]["tools"].clone()), (json!([1]), json!([2])));
    let total: f64 = listed.iter().map(|o| o["seconds"].as_f64().unwrap()).sum();
    assert!((posted["seconds"].as_f64().unwrap() - total).abs() < 30.0, "the total is the operations plus the moves between them");
    assert_eq!(posted["file"], "platte.ngc");
    assert!(folder.files.contains_key(&("cam".to_owned(), "platte.ngc".to_owned())));
}

#[test]
fn a_skipped_operation_is_left_out_and_an_empty_job_is_refused() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(&mut folder, "job", json!({"job": "Platte", "kind": "skip", "number": 1})).unwrap();
    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap_err();
    assert_eq!(e.field, "job");
    run(&mut folder, "job", json!({"job": "Platte", "kind": "unskip", "number": 1})).unwrap();
    run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
}

#[test]
fn the_list_can_be_reordered_renamed_and_shortened() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(&mut folder, "hole-pattern", json!({"job": "Platte", "depth": 8, "tool_number": 2})).unwrap();
    run(&mut folder, "job", json!({"job": "Platte", "kind": "move", "number": 2, "to": 1})).unwrap();
    let listed = run(&mut folder, "job", json!({"job": "Platte", "kind": "rename", "number": 2, "name": "Außenkontur"})).unwrap();
    let names: Vec<&str> = listed["operations"].as_array().unwrap().iter().map(|o| o["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Hole pattern", "Außenkontur"]);
    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "remove", "number": 3})).unwrap_err();
    assert_eq!(e.field, "number");
    let listed = run(&mut folder, "job", json!({"job": "Platte", "kind": "remove", "number": 1})).unwrap();
    assert_eq!(listed["operations"].as_array().unwrap().len(), 1);
}

#[test]
fn a_tool_an_operation_uses_cannot_be_removed() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let e = run(&mut folder, "tool", json!({"job": "Platte", "number": 1, "remove": true})).unwrap_err();
    assert_eq!(e.field, "remove");
    let listed = run(&mut folder, "tool", json!({"job": "Platte", "number": 2, "remove": true})).unwrap();
    assert_eq!(listed["tools"].as_array().unwrap().len(), 1);
}

#[test]
fn changing_a_tool_changes_the_jobs_program() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let before = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    // A Ø10 cutter runs 2 mm further out on an outside contour: from X-3 to X-5.
    run(&mut folder, "tool", json!({"job": "Platte", "number": 1, "diameter": 10, "feed": 600, "spindle_rpm": 12000})).unwrap();
    let after = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    let has = |v: &Value, word: &str| v["gcode"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains(word));
    assert!(has(&before, "X-3") && !has(&before, "X-5"));
    assert!(has(&after, "X-5") && !has(&after, "X-3"));
}

#[test]
fn the_setups_work_offset_reaches_the_program() {
    let mut folder = platte();
    run(&mut folder, "setup", json!({"job": "Platte", "work_offset": 2})).unwrap();
    let shown = run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    assert!(shown["gcode"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("G55")));
}

#[test]
fn a_job_file_from_a_newer_fcam_or_with_unknown_fields_is_refused() {
    let mut folder = platte();
    let key = ("cam".to_owned(), "Platte.fcam.json".to_owned());
    let mut job = folder.job("Platte");
    job["version"] = json!(2);
    folder.files.insert(key.clone(), job.to_string().into_bytes());
    let e = run(&mut folder, "job", json!({"job": "Platte"})).unwrap_err();
    assert!(e.reason.contains("neueren FCam"), "{}", e.reason);
    job["version"] = json!(1);
    job["stock"] = json!({});
    folder.files.insert(key.clone(), job.to_string().into_bytes());
    let e = run(&mut folder, "job", json!({"job": "Platte"})).unwrap_err();
    assert!(e.reason.contains("stock"), "{}", e.reason);
    folder.files.insert(key, b"{\"format\": \"other\"}".to_vec());
    let e = run(&mut folder, "job", json!({"job": "Platte"})).unwrap_err();
    assert!(e.reason.contains("keine FCam-Jobdatei"), "{}", e.reason);
}

#[test]
fn a_job_name_is_one_plain_name() {
    let mut folder = Folder::default();
    for bad in ["", "../x", "a/b", "nul", "x.y"] {
        let e = run(&mut folder, "setup", json!({"job": bad, "new": true})).unwrap_err();
        assert_eq!(e.field, "job", "{bad}");
    }
}

#[test]
fn a_material_fills_only_the_empty_cutting_data() {
    let mut folder = platte();
    // Ø6 two-flute end mill in aluminium: vc 250 m/min, fz 0.06 mm (cutting.rs tests):
    // rpm = 250 000 / (π · 6) = 13 262.9, feed = 13 262.9 · 2 · 0.06 = 1 591.5.
    let tool = json!({"job": "Platte", "number": 3, "kind": "flat_endmill", "diameter": 6, "material": "aluminium"});
    run(&mut folder, "tool", tool.clone()).unwrap();
    let t3 = &folder.job("Platte")["tools"][2];
    assert_eq!((t3["feed"].as_f64(), t3["spindle_rpm"].as_f64()), (Some(1592.0), Some(13263.0)), "{t3}");
    // A feed given by hand stays; only the speed is filled.
    run(&mut folder, "tool", with(tool.clone(), json!({"feed": 500}))).unwrap();
    let t3 = &folder.job("Platte")["tools"][2];
    assert_eq!((t3["feed"].as_f64(), t3["spindle_rpm"].as_f64()), (Some(500.0), Some(13263.0)), "{t3}");
    let e = run(&mut folder, "tool", with(tool, json!({"material": "titanium"}))).unwrap_err();
    assert_eq!(e.field, "material");
}
