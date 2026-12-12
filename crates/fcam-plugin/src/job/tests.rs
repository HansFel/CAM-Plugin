use crate::testhost::Storage;
use crate::{EntryError, Host, execute_with};
use fcam_core::{Tool, ToolKind};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The design's FCam data and a granted folder in memory. Reading a file that isn't there fails,
/// as in the app.
#[derive(Default)]
struct Folder {
    storage: Storage,
    files: BTreeMap<(String, String), Vec<u8>>,
    /// The parts read through `get-document`, once the host has it (SolidCraft 0.46.1 on); `None`
    /// for a host without it.
    parts: Option<usize>,
    /// What a long run reported, and after how many reports the user cancels it.
    progress: Vec<(f32, String)>,
    cancel_after: Option<usize>,
}

impl Host for Folder {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        self.storage.handle(command, &args).unwrap_or_else(|| Err(EntryError::host(command, "no design in this test")))
    }

    fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
        self.files.insert((grant.into(), path.into()), data.to_vec());
        Ok(())
    }

    fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        self.files
            .get(&(grant.into(), path.into()))
            .cloned()
            .ok_or_else(|| EntryError::host(super::READ_FILE, format!("files.read:{grant}: {path}: no such file")))
    }

    fn document_part(&mut self, offset: u64, len: u32) -> Result<Option<Vec<u8>>, EntryError> {
        let Some(parts) = self.parts.as_mut() else { return Ok(None) };
        *parts += 1;
        Ok(Some(self.storage.part(offset, len)))
    }

    fn progress(&mut self, fraction: f32, message: &str) {
        self.progress.push((fraction, message.to_owned()));
    }

    fn cancelled(&mut self) -> bool {
        self.cancel_after.is_some_and(|n| self.progress.len() >= n)
    }
}

impl Folder {
    fn job(&self, name: &str) -> Value {
        let job = self.storage.job(name);
        assert!(job.is_object(), "no job {name} in the design: {}", self.storage.document);
        job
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
fn a_new_setup_writes_a_versioned_job_into_the_design() {
    let mut folder = Folder::default();
    let shown = run(
        &mut folder,
        "setup",
        json!({"job": "Platte", "new": true, "zero_x": -20, "zero_y": 5.5, "zero_z": 12, "post": "fanuc", "work_offset": 2}),
    )
    .unwrap();
    assert_eq!(shown["job"], "Platte");
    assert!(folder.files.is_empty(), "no job file in the folder: {:?}", folder.files.keys());
    assert_eq!(
        folder.storage.document,
        json!({"jobs": {"Platte": {"format": "fcam-job", "version": 5, "name": "Platte", "tools": [], "current": "Aufspannung 1", "setups": [{"name": "Aufspannung 1", "zero": {"mode": "axes", "at": [-20.0, 5.5, 12.0], "box": {"x": "min", "y": "min", "z": "min"}, "follows": false}, "post": "fanuc", "work_offset": 2, "coolant": false, "operations": []}]}}})
    );
}

#[test]
fn several_jobs_share_the_design_and_a_saved_job_keeps_no_old_field() {
    let mut folder = platte();
    run(&mut folder, "setup", json!({"job": "Deckel", "new": true, "post": "fanuc"})).unwrap();
    assert_eq!(folder.job("Platte")["tools"].as_array().unwrap().len(), 2, "a second job leaves the first one");
    assert_eq!(folder.job("Deckel")["setups"][0]["post"], "fanuc");
    // A field the saved job has but FCam does not write is gone after the next change.
    let mut job = folder.job("Platte");
    job["setups"][0]["work_offset"] = json!(4);
    folder.storage.put_job("Platte", job);
    run(&mut folder, "setup", json!({"job": "Platte", "work_offset": 0})).unwrap();
    assert!(folder.job("Platte")["setups"][0].get("work_offset").is_none(), "{}", folder.job("Platte"));
}

#[test]
fn changing_a_setup_keeps_its_post_and_work_offset_by_default() {
    let mut folder = platte();
    run(&mut folder, "setup", json!({"job": "Platte", "post": "fanuc", "work_offset": 2})).unwrap();
    run(&mut folder, "setup", json!({"job": "Platte", "coolant": true})).unwrap();
    let setup = folder.job("Platte")["setups"][0].clone();
    assert_eq!((setup["post"].as_str(), setup["work_offset"].as_u64()), (Some("fanuc"), Some(2)), "{setup}");

    // Explicit values still work: zero removes the offset, and a named post replaces the old one.
    run(&mut folder, "setup", json!({"job": "Platte", "work_offset": 0})).unwrap();
    let setup = folder.job("Platte")["setups"][0].clone();
    assert_eq!(setup["post"], "fanuc");
    assert!(setup.get("work_offset").is_none(), "{setup}");
    run(&mut folder, "setup", json!({"job": "Platte", "post": "linuxcnc"})).unwrap();
    assert_eq!(folder.job("Platte")["setups"][0]["post"], "linuxcnc");
}

#[test]
fn the_overview_setup_form_round_trips_without_resetting_the_setup() {
    let mut folder = platte();
    run(&mut folder, "setup", json!({"job": "Platte", "post": "fanuc", "work_offset": 2, "zero_x": 1, "zero_y": 2, "zero_z": 3, "stock_margin": 1}))
        .unwrap();
    let before = folder.job("Platte");
    let shown = run(&mut folder, "overview", json!({"data": true})).unwrap();
    let form = shown["data"]["jobs"][0]["setups"][0]["form"].clone();
    assert_eq!((form["post"].as_str(), form["work_offset"].as_u64()), (Some("fanuc"), Some(2)), "{form}");
    assert_eq!(form["zero"], "axes");
    assert_eq!((form["zero_x"].as_f64(), form["zero_y"].as_f64(), form["zero_z"].as_f64()), (Some(1.0), Some(2.0), Some(3.0)));
    assert_eq!(form["stock_kind"], "model_box");
    assert!(form.as_object().unwrap().values().all(|v| !v.is_null()), "the app's form takes no null: {form}");
    // Applying the fully populated dialog is a no-op in the stored setup, including its defaults.
    run(&mut folder, "setup", form).unwrap();
    assert_eq!(folder.job("Platte"), before);
}

#[test]
fn the_setup_form_offers_only_a_standard_material_and_keeps_a_librarys_own() {
    let mut folder = platte();
    let form = |folder: &mut Folder| run(folder, "overview", json!({"data": true})).unwrap()["data"]["jobs"][0]["setups"][0]["form"].clone();
    // No material: "kein Werkstoff".
    assert_eq!(form(&mut folder)["stock_material"], "none");
    run(&mut folder, "setup", json!({"job": "Platte", "stock_material": "steel"})).unwrap();
    assert_eq!(form(&mut folder)["stock_material"], "steel");
    // Choosing "kein Werkstoff" clears it again.
    run(&mut folder, "setup", json!({"job": "Platte", "stock_material": "none"})).unwrap();
    assert!(folder.job("Platte")["setups"][0]["stock"].get("material").is_none_or(|m| m == ""), "{}", folder.job("Platte"));
    assert_eq!(form(&mut folder)["stock_material"], "none");
    // A library's own group is not in the dialog's list: left out, and applying the form keeps it.
    run(&mut folder, "setup", json!({"job": "Platte", "stock_material": "Holz (Buche)"})).unwrap();
    let own = form(&mut folder);
    assert!(own.get("stock_material").is_none(), "{own}");
    run(&mut folder, "setup", own).unwrap();
    assert_eq!(folder.job("Platte")["setups"][0]["stock"]["material"], "Holz (Buche)");
}

#[test]
fn an_edit_form_cannot_replace_an_operation_after_the_setup_changed() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(&mut folder, "setup", json!({"job": "Platte", "name": "B"})).unwrap();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let shown = run(&mut folder, "overview", json!({"data": true})).unwrap();
    let form = shown["data"]["jobs"][0]["setups"][1]["operations"][0]["form"].clone();
    assert_eq!(form["setup"], "B", "the form keeps its owning setup");

    run(&mut folder, "job", json!({"job": "Platte", "kind": "current", "setup": "Aufspannung 1"})).unwrap();
    let before = folder.job("Platte");
    let e = run(&mut folder, "rect", form.clone()).unwrap_err();
    assert_eq!(e.field, "replace", "{e:?}");
    assert!(e.reason.contains("gehört zu Aufspannung `B`"), "{e:?}");
    assert_eq!(folder.job("Platte"), before, "a refused apply changes nothing");

    run(&mut folder, "job", json!({"job": "Platte", "kind": "current", "setup": "B"})).unwrap();
    run(&mut folder, "rect", form).unwrap();
    assert_eq!(folder.job("Platte")["setups"][1]["operations"][0]["params"]["setup"], "B");
}

#[test]
fn the_design_document_is_read_in_parts_and_without_them_in_one_reply() {
    // SolidCraft 0.46.1 gives a plugin's main document in parts of 1 MiB (`get-document`): 1.6 MB
    // of a job-free key beside the job come in two parts and an empty one.
    let mut folder = platte();
    folder.parts = Some(0);
    folder.storage.document["padding"] = json!("x".repeat(1_600_000));
    let listed = run(&mut folder, "job", json!({"job": "Platte"})).unwrap();
    assert_eq!(listed["tools"].as_array().unwrap().len(), 2);
    assert_eq!(folder.parts, Some(3));
    // A design without FCam data is an empty part: no job, and the hint how to start one.
    let mut empty = Folder { parts: Some(0), ..Folder::default() };
    let e = run(&mut empty, "setup", json!({"job": "Platte"})).unwrap_err();
    assert_eq!(e.command.as_deref(), Some("files.read-file"));
    // Past the host's 16 MiB FCam says so on `job`.
    folder.storage.document["padding"] = json!("x".repeat(17_000_000));
    let e = run(&mut folder, "job", json!({"job": "Platte"})).unwrap_err();
    assert_eq!(e.field, "job");
    assert!(e.reason.contains("größer als 16 MiB"), "{e:?}");
    // A host without parts gives the document in one `storage.get` reply, of at most 1 MiB.
    folder.parts = None;
    folder.storage.document["padding"] = json!("x".repeat(900_000));
    run(&mut folder, "job", json!({"job": "Platte"})).unwrap();
    folder.storage.document["padding"] = json!("x".repeat(1_600_000));
    let e = run(&mut folder, "job", json!({"job": "Platte"})).unwrap_err();
    assert!(e.reason.contains("größer als 1 MiB"), "{e:?}");
}

#[test]
fn a_job_file_of_fcam_0_13_is_read_and_moved_into_the_design_by_the_next_change() {
    let mut folder = platte();
    let job = folder.job("Platte");
    folder.storage = Storage::default();
    folder.files.insert(("cam".into(), "Platte.fcam.json".into()), serde_json::to_vec_pretty(&job).unwrap());
    let listed = run(&mut folder, "job", json!({"job": "Platte"})).unwrap();
    assert_eq!(listed["tools"].as_array().unwrap().len(), 2, "read from the file");
    assert_eq!(folder.storage.writes, 0, "listing changes nothing");
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    assert_eq!(folder.job("Platte")["setups"][0]["operations"].as_array().unwrap().len(), 1);
    // Once the design has the job, the file is no longer read.
    folder.files.clear();
    run(&mut folder, "job", json!({"job": "Platte"})).unwrap();
}

#[test]
fn a_setup_without_new_needs_the_job_and_keeps_its_tools() {
    let mut folder = Folder::default();
    let e = run(&mut folder, "setup", json!({"job": "Platte"})).unwrap_err();
    assert_eq!(e.command.as_deref(), Some("files.read-file"));
    let mut folder = platte();
    run(&mut folder, "setup", json!({"job": "Platte", "coolant": true})).unwrap();
    let job = folder.job("Platte");
    assert_eq!(job["setups"][0]["coolant"], true);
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
    assert_eq!(shown["job"], json!({"name": "Platte", "setup": "Aufspannung 1", "number": 1}));
    let job = folder.job("Platte");
    assert_eq!(
        job["setups"][0]["operations"],
        json!([{"name": "Rectangle contour", "entry": "rect", "skip": false, "params": rect()}]),
        "only the dialog's own fields are kept"
    );
}

#[test]
fn without_add_an_operation_is_only_shown() {
    let mut folder = platte();
    let shown = run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "add": false}))).unwrap();
    assert!(shown["gcode"].as_array().unwrap().len() > 10);
    assert_eq!(folder.job("Platte")["setups"][0]["operations"], json!([]));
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
    assert!(e.reason.contains("T3 ist weder im Job `Platte` noch in der Werkzeugliste"), "{}", e.reason);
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
fn a_posted_job_without_a_file_name_is_written_under_its_own_name() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    assert_eq!(posted["file"], "Platte.ngc");
    let written = String::from_utf8(folder.files[&("cam".to_owned(), "Platte.ngc".to_owned())].clone()).unwrap();
    assert!(written.contains("T1 M6"), "{written}");

    // With several setups the file names the setup, with the ending of its control.
    run(&mut folder, "setup", json!({"job": "Platte", "name": "Rückseite (2)", "post": "heidenhain"})).unwrap();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    assert_eq!(posted["file"], "Platte Rückseite _2_.h");
    assert!(folder.files.contains_key(&("cam".to_owned(), "Platte Rückseite _2_.h".to_owned())));

    // `save: false` only shows the program and writes nothing, a given name too.
    folder.files.clear();
    let shown = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap();
    assert!(shown.get("file").is_none() && folder.files.is_empty(), "{shown}");
    let named = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "file": "rueck.h", "save": false})).unwrap();
    assert!(named.get("file").is_none() && named.get("sheet").is_none() && folder.files.is_empty(), "{named}");
    // Listing a job writes nothing.
    folder.files.clear();
    run(&mut folder, "job", json!({"job": "Platte"})).unwrap();
    assert!(folder.files.is_empty());
}

#[test]
fn a_written_program_gets_its_setup_sheet_beside_it() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let holes = json!({"job": "Platte", "x": 10, "y": 10, "columns": 2, "spacing_x": 20, "depth": 8, "tool_number": 2});
    run(&mut folder, "hole-pattern", holes).unwrap();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(&mut folder, "job", json!({"job": "Platte", "kind": "skip", "number": 3})).unwrap();
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    assert_eq!(posted["sheet"], "Platte.einrichteblatt.html");
    assert!(posted.get("sheet_html").is_none(), "the page is written, not shown");
    let page = String::from_utf8(folder.files[&("cam".to_owned(), "Platte.einrichteblatt.html".to_owned())].clone()).unwrap();
    // Both tools in the order the program changes to them, with their kinds and cutting data.
    let t1 = page.find("<td>T1</td><td>Schaftfräser</td>").unwrap();
    let t2 = page.find("<td>T2</td><td>Bohrer</td>").unwrap();
    assert!(t1 < t2, "{page}");
    assert!(page.contains("12000") && page.contains("3000"), "{page}");
    // The contour 5 deep from the model origin's top: its lowest point is Z -5.
    assert!(page.contains("Z −5<"), "{page}");
    // The skipped third operation is listed, crossed out; no model, so no stock sizes.
    assert!(page.contains("<tr class=\"skip\"><td class=\"n\">3</td>"), "{page}");
    assert!(page.contains("ohne Modell nicht bestimmt"), "{page}");
    assert!(page.contains("zurückgelesen und mit den Bahnen verglichen"), "{page}");

    // `save: false` shows the program and writes neither file; a given file name gets its sheet too.
    folder.files.retain(|(grant, _), _| grant != "cam");
    let shown = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap();
    assert!(shown.get("sheet").is_none() && shown.get("sheet_html").is_none() && folder.files.is_empty(), "{shown}");
    let named = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "file": "teil.ngc"})).unwrap();
    assert_eq!(named["sheet"], "teil.einrichteblatt.html");
    assert!(folder.files.contains_key(&("cam".to_owned(), "teil.einrichteblatt.html".to_owned())));
}

#[test]
fn writing_a_program_reports_each_operation_and_stops_when_cancelled() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let holes = json!({"job": "Platte", "x": 10, "y": 10, "columns": 2, "spacing_x": 20, "depth": 8, "tool_number": 2});
    run(&mut folder, "hole-pattern", holes).unwrap();
    run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    let steps: Vec<(f32, &str)> = folder.progress.iter().map(|(f, m)| (*f, m.as_str())).collect();
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert_eq!(steps[0].0, 0.0);
    assert_eq!(steps[1].0, 0.5);
    assert!(steps[0].1.starts_with("Bearbeitung 1 von 2: ") && steps[1].1.starts_with("Bearbeitung 2 von 2: "), "{steps:?}");

    // Cancelled after the first report: refused before the second, and no file is written.
    folder.files.retain(|(grant, _), _| grant != "cam");
    folder.progress.clear();
    folder.cancel_after = Some(1);
    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap_err();
    assert_eq!(e.field, "job");
    assert!(e.reason.starts_with("abgebrochen vor Bearbeitung 2 von 2"), "{}", e.reason);
    assert!(!folder.files.keys().any(|(grant, _)| grant == "cam"), "nothing written");
}

#[test]
fn without_the_folder_a_posted_job_is_shown_and_says_why_it_was_not_written() {
    // The dialog's preview runs without folders: the post still succeeds.
    struct Bare(crate::testhost::Storage);
    impl Host for Bare {
        fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
            self.0.handle(command, &args).unwrap_or_else(|| Err(EntryError::host(command, "no design in this test")))
        }
    }
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let mut bare = Bare(std::mem::take(&mut folder.storage));
    let posted: Value =
        serde_json::from_str(&execute_with(&mut bare, "job", &json!({"job": "Platte", "kind": "post"}).to_string()).unwrap()).unwrap();
    assert!(posted.get("file").is_none());
    assert!(posted["file_note"].as_str().unwrap().starts_with("nicht gespeichert (Platte.ngc)"), "{posted}");
    assert!(posted["gcode"].as_array().is_some_and(|l| !l.is_empty()));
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
fn a_job_can_be_deleted_and_the_others_stay() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(&mut folder, "setup", json!({"job": "Deckel", "new": true})).unwrap();
    let deleted = run(&mut folder, "job", json!({"job": "Platte", "kind": "delete"})).unwrap();
    assert_eq!(deleted, json!({"deleted": "Platte", "jobs": ["Deckel"]}));
    assert!(folder.storage.job("Platte").is_null(), "{}", folder.storage.document);
    assert!(folder.storage.job("Deckel").is_object());
    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "delete"})).unwrap_err();
    assert_eq!(e.field, "job");
    assert!(e.reason.starts_with("diese Konstruktion hat keinen Job `Platte`"), "{}", e.reason);
}

#[test]
fn an_operation_takes_another_tool_of_the_job_that_suits_it() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(
        &mut folder,
        "tool",
        json!({"job": "Platte", "number": 3, "kind": "flat_endmill", "diameter": 10, "flute_length": 20, "feed": 600, "spindle_rpm": 12000}),
    )
    .unwrap();
    let listed = run(&mut folder, "job", json!({"job": "Platte", "kind": "tool", "number": 1, "tool": 3})).unwrap();
    assert_eq!(listed["operations"][0]["tool"], 3);
    // A Ø10 cutter runs 2 mm further out than the Ø6 one: X-5 on the outside contour.
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    assert!(posted["gcode"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("X-5")), "{posted}");

    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "tool", "number": 1, "tool": 2})).unwrap_err();
    assert_eq!(e.field, "tool");
    assert!(e.reason.starts_with("T2 ist ein drill"), "{}", e.reason);
    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "tool", "number": 1, "tool": 9})).unwrap_err();
    assert!(e.reason.contains("hat kein T9; er hat T1, T2, T3"), "{}", e.reason);
    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "tool", "number": 1})).unwrap_err();
    assert_eq!(e.field, "tool");
    assert_eq!(folder.job("Platte")["setups"][0]["operations"][0]["params"]["tool_number"], 3, "a refusal changes nothing");
}

#[test]
fn the_overview_says_which_tool_kinds_suit_each_operation() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let shown = run(&mut folder, "overview", json!({"data": true})).unwrap();
    let data = &shown["data"];
    assert_eq!(data["jobs"][0]["setups"][0]["operations"][0]["kinds"], json!(["flat_endmill", "bull_nose"]));
    assert_eq!(
        data["new_operations"]["model-holes"],
        json!([{"kind": "drill", "set": {}}, {"kind": "centre_drill", "set": {}}, {"kind": "reamer", "set": {}}])
    );
    let bore: Vec<(&str, &str)> = data["new_operations"]["model-bore"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["kind"].as_str().unwrap(), r["set"]["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(bore, [("flat_endmill", "helix"), ("thread_mill", "thread"), ("tap", "tap")]);
    // A host without `document.inspect` lists no sketches, and the overview still reads.
    assert_eq!(data["sketches"], json!([]));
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
fn a_saved_job_from_a_newer_fcam_or_with_unknown_fields_is_refused() {
    let mut folder = platte();
    let mut job = folder.job("Platte");
    job["version"] = json!(6);
    folder.storage.put_job("Platte", job.clone());
    let e = run(&mut folder, "job", json!({"job": "Platte"})).unwrap_err();
    assert!(e.reason.contains("neueren FCam"), "{}", e.reason);
    job["version"] = json!(5);
    job["stock"] = json!({});
    folder.storage.put_job("Platte", job);
    let e = run(&mut folder, "job", json!({"job": "Platte"})).unwrap_err();
    assert!(e.reason.contains("stock"), "{}", e.reason);
    folder.storage.put_job("Platte", json!({"format": "other"}));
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

/// A job as FCam 0.11 wrote it: one setup, the operations beside it.
fn version_1_job() -> Value {
    json!({
        "format": "fcam-job", "version": 1, "name": "Alt",
        "setup": {"zero": [1.0, 2.0, 3.0], "post": "fanuc", "work_offset": 3, "coolant": true},
        "tools": [{"number": 1, "kind": "flat_endmill", "diameter": 6.0, "flute_length": 20.0, "feed": 600.0, "spindle_rpm": 12000.0}],
        "operations": [{"name": "Rectangle contour", "entry": "rect", "skip": false, "params": rect()}]
    })
}

#[test]
fn a_version_1_job_is_read_as_its_first_setup_and_written_back_as_the_current_version() {
    let mut folder = Folder::default();
    folder.files.insert(("cam".into(), "Alt.fcam.json".into()), version_1_job().to_string().into_bytes());
    let listed = run(&mut folder, "job", json!({"job": "Alt"})).unwrap();
    assert_eq!(listed["current"], "Aufspannung 1");
    assert_eq!(listed["setup"]["zero"]["at"], json!([1.0, 2.0, 3.0]));
    assert_eq!(listed["setup"]["zero"]["mode"], "axes");
    assert_eq!(listed["operations"].as_array().unwrap().len(), 1);
    let posted = run(&mut folder, "job", json!({"job": "Alt", "kind": "post"})).unwrap();
    assert!(posted["gcode"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("G56")), "its work offset is kept");
    // The first change writes the new layout.
    run(&mut folder, "job", json!({"job": "Alt", "kind": "rename", "number": 1, "name": "Kontur"})).unwrap();
    let job = folder.job("Alt");
    assert_eq!(job["version"], 5);
    assert_eq!(job["setups"][0]["name"], "Aufspannung 1");
    assert_eq!(job["setups"][0]["coolant"], true);
    assert_eq!(job["setups"][0]["operations"][0]["name"], "Kontur");
    assert!(job.get("operations").is_none() && job.get("setup").is_none());
}

#[test]
fn a_named_setup_is_added_made_current_and_takes_the_new_operations() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let shown = run(&mut folder, "setup", json!({"job": "Platte", "name": "Rückseite", "zero_z": -10, "work_offset": 2})).unwrap();
    assert_eq!(shown["current"], "Rückseite");
    let added = run(&mut folder, "hole-pattern", json!({"job": "Platte", "depth": 8, "tool_number": 2})).unwrap();
    assert_eq!(added["job"], json!({"name": "Platte", "setup": "Rückseite", "number": 1}));
    let job = folder.job("Platte");
    assert_eq!(job["setups"][0]["operations"].as_array().unwrap().len(), 1, "the first setup keeps its contour");
    assert_eq!(job["setups"][1]["operations"][0]["entry"], "hole-pattern");
    // Each setup posts its own program with its own work offset.
    let front = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "setup": "Aufspannung 1"})).unwrap();
    let back = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    let has = |v: &Value, word: &str| v["gcode"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains(word));
    assert_eq!(back["setup"], "Rückseite");
    assert!(has(&back, "G55") && has(&back, "T2 M6") && !has(&back, "T1 M6"));
    assert!(!has(&front, "G55") && has(&front, "T1 M6") && !has(&front, "T2 M6"));
    // Back to the first setup: new operations go there again.
    run(&mut folder, "job", json!({"job": "Platte", "kind": "current", "setup": "Aufspannung 1"})).unwrap();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    assert_eq!(folder.job("Platte")["setups"][0]["operations"].as_array().unwrap().len(), 2);
}

#[test]
fn changing_a_setup_keeps_its_operations_and_list_actions_act_on_the_named_setup() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(&mut folder, "setup", json!({"job": "Platte", "name": "B"})).unwrap();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(&mut folder, "setup", json!({"job": "Platte", "name": "Aufspannung 1", "coolant": true})).unwrap();
    let job = folder.job("Platte");
    assert_eq!(job["setups"][0]["operations"].as_array().unwrap().len(), 1, "changing a setup keeps its operations");
    assert_eq!(job["current"], "Aufspannung 1");
    run(&mut folder, "job", json!({"job": "Platte", "kind": "skip", "setup": "B", "number": 1})).unwrap();
    let job = folder.job("Platte");
    assert_eq!((job["setups"][0]["operations"][0]["skip"].clone(), job["setups"][1]["operations"][0]["skip"].clone()), (json!(false), json!(true)));
    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "skip", "setup": "C", "number": 1})).unwrap_err();
    assert_eq!(e.field, "setup");
    assert!(e.reason.contains("Aufspannung 1, B"), "{}", e.reason);
    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "remove", "setup": "B", "number": 2})).unwrap_err();
    assert_eq!(e.field, "number");
}

#[test]
fn only_an_empty_setup_that_is_not_the_last_can_be_removed() {
    let mut folder = platte();
    let e = run(&mut folder, "setup", json!({"job": "Platte", "remove": true})).unwrap_err();
    assert_eq!(e.field, "remove", "the only setup stays");
    run(&mut folder, "setup", json!({"job": "Platte", "name": "B"})).unwrap();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let e = run(&mut folder, "setup", json!({"job": "Platte", "name": "B", "remove": true})).unwrap_err();
    assert_eq!(e.field, "remove", "B has an operation");
    let e = run(&mut folder, "setup", json!({"job": "Platte", "name": "C", "remove": true})).unwrap_err();
    assert_eq!(e.field, "name");
    run(&mut folder, "job", json!({"job": "Platte", "kind": "remove", "number": 1})).unwrap();
    let shown = run(&mut folder, "setup", json!({"job": "Platte", "name": "B", "remove": true})).unwrap();
    assert_eq!(shown["current"], "Aufspannung 1", "the current setup was removed: the first one is current");
    assert_eq!(shown["setups"].as_array().unwrap().len(), 1);
}

#[test]
fn a_tool_used_in_any_setup_cannot_be_removed() {
    let mut folder = platte();
    run(&mut folder, "setup", json!({"job": "Platte", "name": "B"})).unwrap();
    run(&mut folder, "hole-pattern", json!({"job": "Platte", "depth": 8, "tool_number": 2})).unwrap();
    let e = run(&mut folder, "tool", json!({"job": "Platte", "number": 2, "remove": true})).unwrap_err();
    assert_eq!(e.field, "remove");
    assert!(e.reason.contains("B 1"), "names the setup and the operation: {}", e.reason);
}

#[test]
fn the_list_shows_the_job_as_a_tree() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(&mut folder, "job", json!({"job": "Platte", "kind": "skip", "number": 1})).unwrap();
    run(&mut folder, "setup", json!({"job": "Platte", "name": "Rückseite", "zero_x": 2.5, "zero_z": -10, "work_offset": 2, "post": "fanuc"}))
        .unwrap();
    let listed = run(&mut folder, "job", json!({"job": "Platte"})).unwrap();
    let tree: Vec<&str> = listed["tree"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    assert_eq!(
        tree,
        [
            "Job „Platte“",
            "├─ Aufspannung 1 · LinuxCNC · G54",
            "│  ├─ Nullpunkt X0 Y0 Z0",
            "│  ├─ Werkzeuge: T1",
            "│  └─ Bearbeitungen",
            "│     └─ 1 Rectangle contour · T1 · Tiefe 5 · Zustellung 2,5 (übersprungen)",
            "├─ Rückseite (aktuell) · Fanuc · G55",
            "│  ├─ Nullpunkt X2,5 Y0 Z-10",
            "│  ├─ Werkzeuge: keine",
            "│  └─ Bearbeitungen: keine",
            "└─ Werkzeuge des Jobs",
            "   ├─ T1 flat_endmill Ø6 · Schneide 20 · F600 · S12000",
            "   └─ T2 drill Ø5 · Schneide 30 · F150 · S3000",
        ]
    );
}

#[test]
fn setup_names_are_one_line_and_a_job_has_at_most_20_setups() {
    let mut folder = platte();
    for bad in ["x\ny", &"a".repeat(65)] {
        let e = run(&mut folder, "setup", json!({"job": "Platte", "name": bad})).unwrap_err();
        assert_eq!(e.field, "name", "{bad}");
    }
    for i in 2..=20 {
        run(&mut folder, "setup", json!({"job": "Platte", "name": format!("S{i}")})).unwrap();
    }
    let e = run(&mut folder, "setup", json!({"job": "Platte", "name": "S21"})).unwrap_err();
    assert_eq!(e.field, "name");
    // Saved data with two setups of one name is refused.
    let mut job = folder.job("Platte");
    job["setups"][1]["name"] = json!("Aufspannung 1");
    folder.storage.put_job("Platte", job);
    let e = run(&mut folder, "job", json!({"job": "Platte"})).unwrap_err();
    assert!(e.reason.contains("zweimal"), "{}", e.reason);
}

#[test]
fn coolant_is_asked_per_operation_and_a_setup_coolant_only_fills_operations_that_do_not_say() {
    let mut folder = platte();
    let m8 = |out: &Value| out["gcode"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("M8"));
    let wet = run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "coolant": true}))).unwrap();
    let dry = run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "coolant": false}))).unwrap();
    assert!(m8(&wet) && !m8(&dry), "each operation's own coolant");
    let job = folder.job("Platte");
    assert_eq!(job["setups"][0]["operations"][0]["params"]["coolant"], true, "the job records it with the operation");
    let tree = run(&mut folder, "job", json!({"job": "Platte"})).unwrap()["tree"].clone();
    let lines: Vec<&str> = tree.as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    assert!(lines.iter().any(|l| l.contains("1 Rectangle contour · T1 · Tiefe 5 · Zustellung 2,5 · Kühlmittel")), "{lines:?}");
    assert!(lines.iter().any(|l| l.ends_with("2 Rectangle contour · T1 · Tiefe 5 · Zustellung 2,5")), "{lines:?}");

    // A setup's coolant (jobs up to 0.12, or a script) fills an operation that does not say, and
    // a setup changed without naming coolant keeps it.
    run(&mut folder, "setup", json!({"job": "Platte", "coolant": true})).unwrap();
    run(&mut folder, "setup", json!({"job": "Platte", "zero_z": 1})).unwrap();
    assert_eq!(folder.job("Platte")["setups"][0]["coolant"], true);
    let filled = run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    assert!(m8(&filled));
    let own = run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "coolant": false}))).unwrap();
    assert!(!m8(&own), "the operation's own coolant wins");
}

/// A block 100 × 140 × 40 (X −50..50, Y −70..70, Z 0..40) with a Ø10 bore along X on Y0 Z20,
/// through from the face X50 to the face X−50, and the job's design data.
#[derive(Default)]
struct CrossBore {
    folder: Folder,
}

impl Host for CrossBore {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        match command {
            "document.inspect" => Ok(json!({"bodies": [{"name": "B", "bbox": {"min": [-50.0, -70.0, 0.0], "max": [50.0, 70.0, 40.0]}}]})),
            "model.faces" => Ok(json!({"body": "B", "faces": [
                {"index": 0, "name": "H:bore:side:0", "plane_normal": null, "point": [0.0, 5.0, 20.0],
                 "cylinder": {"origin": [0.0, 0.0, 20.0], "axis": [1.0, 0.0, 0.0], "radius": 5.0}},
                {"index": 1, "name": "B:+x", "plane_normal": [1.0, 0.0, 0.0], "point": [50.0, 30.0, 10.0]},
                {"index": 2, "name": "B:-x", "plane_normal": [-1.0, 0.0, 0.0], "point": [-50.0, 30.0, 10.0]},
                {"index": 3, "name": "B:+z", "plane_normal": [0.0, 0.0, 1.0], "point": [0.0, 30.0, 40.0]}]})),
            "model.edges" => Ok(json!({"body": "B", "edges": [
                {"index": 0, "name": "H:bore:side:0|B:+x", "mid": [50.0, 5.0, 20.0], "length": 31.4159, "start": [50.0, 5.0, 20.0], "end": [50.0, 5.0, 20.0]},
                {"index": 1, "name": "H:bore:side:0|B:-x", "mid": [-50.0, 5.0, 20.0], "length": 31.4159, "start": [-50.0, 5.0, 20.0], "end": [-50.0, 5.0, 20.0]}]})),
            _ => self.folder.run(command, args),
        }
    }
}

/// The posted program's lines.
fn lines(posted: &Value) -> Vec<String> {
    posted["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_owned()).collect()
}

/// Every value of `letter` in the program's lines.
fn words(lines: &[String], letter: char) -> Vec<f64> {
    lines
        .iter()
        .filter(|l| !l.trim_start().starts_with('('))
        .flat_map(|l| l.split_whitespace().filter_map(|w| w.strip_prefix(letter)?.parse::<f64>().ok()).collect::<Vec<_>>())
        .collect()
}

#[test]
fn a_setup_from_plus_x_drills_a_cross_bore_along_the_tool_axis() {
    let mut model = CrossBore::default();
    // A setup from +X with its zero on the face X50, on the bore's axis.
    run_with(
        &mut model,
        "setup",
        json!({"job": "Backe", "new": true, "post": "linuxcnc", "orientation": "+x", "zero_x": 50, "zero_y": 0, "zero_z": 20}),
    );
    run_with(
        &mut model,
        "tool",
        json!({"job": "Backe", "number": 1, "kind": "drill", "diameter": 10, "flute_length": 120, "feed": 100, "spindle_rpm": 1500}),
    );
    let job = model.folder.job("Backe");
    assert_eq!(job["setups"][0]["orientation"], "+x");
    assert_eq!(job["setups"][0]["zero"]["at"], json!([50.0, 0.0, 20.0]), "the zero is kept in model coordinates");

    let shown = run_with(&mut model, "model-holes", json!({"job": "Backe", "body": "B", "tool_number": 1}));
    assert_eq!(shown["job"]["number"], 1, "{shown}");
    let posted = run_with(&mut model, "job", json!({"job": "Backe", "kind": "post"}));
    let program = lines(&posted);
    // Setup (x, y, z) = model (y, z, x) less the turned zero (0, 20, 50): the bore is at X0 Y0,
    // opens at Z0 (model X50) and comes out at Z−100 (model X−50).
    let (xs, ys, zs) = (words(&program, 'X'), words(&program, 'Y'), words(&program, 'Z'));
    assert!(xs.iter().all(|x| x.abs() < 1e-9) && ys.iter().all(|y| y.abs() < 1e-9), "only X0 Y0: {program:?}");
    let deepest = zs.iter().copied().fold(f64::INFINITY, f64::min);
    assert!(deepest < -100.0 && deepest > -110.0, "drills through to below Z−100: {deepest} in {program:?}");
    assert!(zs.iter().copied().fold(f64::NEG_INFINITY, f64::max) > 0.0, "starts above the face");
    assert!(program.iter().any(|l| l.contains("Werkzeug von +X")), "the program says how the part lies: {program:?}");
    let tree = posted.get("tree").cloned().unwrap_or_else(|| run_with(&mut model, "job", json!({"job": "Backe"}))["tree"].clone());
    assert!(tree.to_string().contains("Werkzeug von +X"), "{tree}");
}

/// FCam 0.53: the part turned on the table by a quarter turn. From +X with setup X along model +Z,
/// setup Y is Z × X = model −Y; the bore on model Y0 Z20 with the zero at (50, 10, 20) is at setup
/// X0 Y10, where the frame from +X alone (X = model Y) puts it at X−10 Y0.
#[test]
fn a_setup_turned_on_the_table_drills_where_its_x_points() {
    let drill = |x_axis: &str| {
        let mut model = CrossBore::default();
        run_with(
            &mut model,
            "setup",
            json!({"job": "Backe", "new": true, "orientation": "+x", "x_axis": x_axis, "zero_x": 50, "zero_y": 10, "zero_z": 20}),
        );
        run_with(
            &mut model,
            "tool",
            json!({"job": "Backe", "number": 1, "kind": "drill", "diameter": 10, "flute_length": 120, "feed": 100, "spindle_rpm": 1500}),
        );
        run_with(&mut model, "model-holes", json!({"job": "Backe", "body": "B", "tool_number": 1}));
        let posted = run_with(&mut model, "job", json!({"job": "Backe", "kind": "post"}));
        let program = lines(&posted);
        (words(&program, 'X'), words(&program, 'Y'), model)
    };
    let (xs, ys, mut model) = drill("+z");
    assert!(xs.iter().all(|x| x.abs() < 1e-9) && ys.iter().all(|y| (y - 10.0).abs() < 1e-9), "X0 Y10: {xs:?} {ys:?}");
    assert_eq!(model.folder.job("Backe")["setups"][0]["x_axis"], "+z");
    let tree = run_with(&mut model, "job", json!({"job": "Backe"}))["tree"].clone();
    assert!(tree.to_string().contains("X entlang +Z des Modells"), "{tree}");
    // With operations the X direction stays, as the tool direction does.
    let e = execute_with(&mut model, "setup", &json!({"job": "Backe", "x_axis": "auto"}).to_string()).unwrap_err();
    assert_eq!(e.field, "x_axis", "{e:?}");
    let (xs, ys, _) = drill("auto");
    assert!(xs.iter().all(|x| (x + 10.0).abs() < 1e-9) && ys.iter().all(|y| y.abs() < 1e-9), "X−10 Y0: {xs:?} {ys:?}");
}

#[test]
fn a_setup_with_operations_keeps_its_orientation() {
    let mut model = CrossBore::default();
    run_with(&mut model, "setup", json!({"job": "Backe", "new": true, "orientation": "+x", "zero_x": 50, "zero_z": 20}));
    run_with(
        &mut model,
        "tool",
        json!({"job": "Backe", "number": 1, "kind": "drill", "diameter": 10, "flute_length": 120, "feed": 100, "spindle_rpm": 1500}),
    );
    run_with(&mut model, "model-holes", json!({"job": "Backe", "body": "B", "tool_number": 1}));
    let e = execute_with(&mut model, "setup", &json!({"job": "Backe", "orientation": "+z", "zero_x": 50, "zero_z": 20}).to_string()).unwrap_err();
    assert_eq!(e.field, "orientation", "{e:?}");
    // Unchanged or not given, it stays.
    run_with(&mut model, "setup", json!({"job": "Backe", "zero_x": 50, "zero_z": 20, "work_offset": 2}));
    assert_eq!(model.folder.job("Backe")["setups"][0]["orientation"], "+x");
    // From above, the same bore is refused by name.
    run_with(&mut model, "setup", json!({"job": "Backe", "name": "Oben"}));
    let e = execute_with(&mut model, "model-holes", &json!({"job": "Backe", "body": "B", "tool_number": 1}).to_string()).unwrap_err();
    assert!(e.reason.contains("not along Z"), "{}", e.reason);
}

fn run_with(host: &mut dyn Host, entry: &str, params: Value) -> Value {
    match execute_with(host, entry, &params.to_string()) {
        Ok(text) => serde_json::from_str(&text).unwrap(),
        Err(e) => panic!("{entry} {params}: {e:?}"),
    }
}

#[test]
fn the_overview_lists_every_job_of_the_design_and_only_that() {
    let mut folder = Folder::default();
    let empty = run(&mut folder, "overview", json!({})).unwrap();
    assert!(empty["Übersicht"][0].as_str().unwrap().contains("noch keinen FCam-Job"), "{empty}");
    let mut folder = platte();
    run(&mut folder, "setup", json!({"job": "Deckel", "new": true, "post": "fanuc", "orientation": "-z"})).unwrap();
    let writes = folder.storage.writes;
    let shown = run(&mut folder, "overview", json!({})).unwrap();
    assert_eq!(folder.storage.writes, writes, "the overview writes nothing");
    assert_eq!(shown.as_object().unwrap().len(), 1, "only the list: {shown}");
    let lines: Vec<&str> = shown["Übersicht"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    // Jobs in name order, a blank line between them.
    assert_eq!(lines[0], "Job „Deckel“");
    assert!(lines.iter().any(|l| l.ends_with("├─ Werkzeug von −Z (Teil gewendet)")), "{lines:?}");
    let platte = lines.iter().position(|l| *l == "Job „Platte“").unwrap();
    assert_eq!(lines[platte - 1], "");
    assert!(lines.contains(&"   ├─ T1 flat_endmill Ø6 · Schneide 20 · F600 · S12000"), "{lines:?}");
    assert!(run(&mut folder, "overview", json!({"job": "Platte"})).is_err(), "it takes no fields");
}

/// One body "Platte" whose box a test can move between calls, and how often it was read.
struct Plate {
    folder: Folder,
    min: [f64; 3],
    max: [f64; 3],
    inspects: usize,
}

impl Default for Plate {
    fn default() -> Plate {
        Plate { folder: Folder::default(), min: [-60.0, -40.0, 0.0], max: [60.0, 40.0, 25.0], inspects: 0 }
    }
}

impl Host for Plate {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        if command == "document.inspect" {
            self.inspects += 1;
            return Ok(json!({"bodies": [{"name": "Platte", "bbox": {"min": self.min, "max": self.max}}]}));
        }
        self.folder.run(command, args)
    }
}

fn run_plate(plate: &mut Plate, entry: &str, params: Value) -> Result<Value, EntryError> {
    execute_with(plate, entry, &params.to_string()).map(|text| serde_json::from_str(&text).unwrap())
}

/// A job "Platte" on the plate with T1 a Ø5 drill and one hole at model X30 Y10.
fn plate_job(setup: Value) -> Plate {
    let mut plate = Plate::default();
    run_plate(&mut plate, "setup", with(json!({"job": "Platte", "new": true}), setup)).unwrap();
    let tool = json!({"job": "Platte", "number": 1, "kind": "drill", "diameter": 5, "flute_length": 30, "feed": 150, "spindle_rpm": 3000});
    run_plate(&mut plate, "tool", tool).unwrap();
    run_plate(&mut plate, "hole-pattern", json!({"job": "Platte", "at": "30, 10", "depth": 8, "tool_number": 1})).unwrap();
    plate
}

#[test]
fn a_box_zero_takes_the_models_corner_and_one_that_follows_moves_with_it() {
    let mut plate = plate_job(json!({"zero": "model_box", "box_z": "max", "follows": true}));
    let zero = plate.folder.job("Platte")["setups"][0]["zero"].clone();
    assert_eq!(zero, json!({"mode": "model_box", "at": [-60.0, -40.0, 25.0], "box": {"x": "min", "y": "min", "z": "max"}, "follows": true}));
    let listed = run_plate(&mut plate, "job", json!({"job": "Platte"})).unwrap();
    assert_eq!(listed["tree"][2], "│  ├─ Nullpunkt X-60 Y-40 Z25 (Modellkasten X min Y min Z max, folgt dem Modell)");

    // The hole at model X30 is at work X90 from the zero X-60.
    let before = words(&lines(&run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap()), 'X');
    assert_eq!(before, [90.0]);
    // The part grows by 10 mm towards X−: the following zero moves with its lowest X.
    plate.min[0] = -70.0;
    let inspects = plate.inspects;
    let after = words(&lines(&run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap()), 'X');
    assert_eq!(plate.inspects, inspects + 2, "per program, not per operation: one box read for the zero, one for the setup sheet's stock");
    assert_eq!(after, before.iter().map(|x| x + 10.0).collect::<Vec<_>>());

    // Without `follows` the zero keeps the corner it was set to.
    run_plate(&mut plate, "setup", json!({"job": "Platte", "follows": false})).unwrap();
    assert_eq!(plate.folder.job("Platte")["setups"][0]["zero"]["at"], json!([-70.0, -40.0, 25.0]), "set again from the box as it is now");
    plate.min[0] = -80.0;
    let fixed = words(&lines(&run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap()), 'X');
    assert_eq!(fixed, after);
}

#[test]
fn a_zero_mode_refuses_what_does_not_belong_to_it() {
    let mut plate = Plate::default();
    let mut refused = |setup: Value| run_plate(&mut plate, "setup", with(json!({"job": "Platte", "new": true}), setup)).unwrap_err();
    assert_eq!(refused(json!({"zero": "model_box", "zero_y": 5})).field, "zero_y");
    assert_eq!(refused(json!({"zero": "axes", "zero_x": 5, "follows": true})).field, "follows");
    assert_eq!(refused(json!({"zero": "model_origin", "zero_z": 3})).field, "zero");
    assert_eq!(refused(json!({"zero": "stock_box", "zero_x": 1})).field, "zero_x");
    assert_eq!(refused(json!({"zero": "somewhere"})).field, "params");
    // The model origin with zeros typed in is still the origin.
    run_plate(&mut plate, "setup", json!({"job": "Platte", "new": true, "zero": "model_origin", "zero_x": 0})).unwrap();
    assert_eq!(plate.folder.job("Platte")["setups"][0]["zero"]["mode"], "model_origin");
}

/// FCam 0.43.9: a new setup that names no zero sits on the stock, at the machine's X min, Y min
/// and the top the tool comes from, and follows the stock. The G-code shifts with it, so the hole
/// is pinned in work coordinates.
#[test]
fn a_new_setup_without_a_zero_sits_on_the_stocks_top_corner_and_follows_it() {
    let mut plate = plate_job(json!({}));
    let zero = plate.folder.job("Platte")["setups"][0]["zero"].clone();
    assert_eq!(zero, json!({"mode": "stock_box", "at": [-60.0, -40.0, 25.0], "box": {"x": "min", "y": "min", "z": "max"}, "follows": true}));
    // The hole at model X30 Y10 is at work X90 Y50.
    let program = lines(&run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap());
    assert_eq!(words(&program, 'X'), [90.0]);
    assert!(words(&program, 'Y').contains(&50.0), "{program:?}");
    // Turned over (the tool comes from model −Z): the machine's X min, Y min and top are the
    // model's X min, Y max and bottom.
    run_plate(&mut plate, "setup", json!({"job": "Platte", "name": "Unten", "orientation": "-z"})).unwrap();
    let zero = plate.folder.job("Platte")["setups"][1]["zero"].clone();
    assert_eq!(zero["box"], json!({"x": "min", "y": "max", "z": "min"}));
    assert_eq!(zero["at"], json!([-60.0, 40.0, 0.0]));
    // A zero the call names is kept as it is.
    run_plate(&mut plate, "setup", json!({"job": "Platte", "name": "Ursprung", "zero": "model_origin"})).unwrap();
    assert_eq!(plate.folder.job("Platte")["setups"][2]["zero"]["mode"], "model_origin");
}

#[test]
fn a_new_setup_in_a_design_without_a_body_keeps_the_model_origin() {
    let mut folder = Folder::default();
    run(&mut folder, "setup", json!({"job": "Platte", "new": true})).unwrap();
    assert_eq!(folder.storage.document["jobs"]["Platte"]["setups"][0]["zero"]["mode"], "model_origin");
}

/// FCam 0.43.9: `per_axis` takes each axis on its own: a side of the stock, a side of the model's
/// box, or a number (picked or typed).
#[test]
fn a_zero_per_axis_takes_each_axis_from_the_stock_the_model_or_a_number() {
    // The stock is the model's box with 2 mm all round: X −62..62, Y −42..42, Z −2..27.
    let mut plate = plate_job(json!({
        "zero": "per_axis", "stock_margin": 2,
        "zero_from_x": "stock", "box_x": "min",
        "zero_from_y": "value", "zero_y": 7,
        "zero_from_z": "model", "box_z": "max",
    }));
    let zero = plate.folder.job("Platte")["setups"][0]["zero"].clone();
    assert_eq!(zero["mode"], "per_axis");
    assert_eq!(zero["at"], json!([-62.0, 7.0, 25.0]));
    assert_eq!(zero["from"], json!(["stock", "value", "model"]));
    let listed = run_plate(&mut plate, "job", json!({"job": "Platte"})).unwrap();
    assert_eq!(listed["tree"][2], "│  ├─ Nullpunkt X-62 Y7 Z25 (je Achse: X Rohteil min, Y gewählt, Z Modell max)");
    // The hole at model X30 Y10 is at work X92 Y3.
    let program = lines(&run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap());
    assert_eq!(words(&program, 'X'), [92.0]);
    assert!(words(&program, 'Y').contains(&3.0), "{program:?}");
    // A number left in the form for an axis that is set to the stock does not count.
    run_plate(&mut plate, "setup", json!({"job": "Platte", "zero": "per_axis", "zero_from_y": "stock", "box_y": "center", "zero_y": 7})).unwrap();
    assert_eq!(plate.folder.job("Platte")["setups"][0]["zero"]["at"], json!([-62.0, 0.0, 25.0]));
    // Following: the box axes move with the model, the typed one stays.
    run_plate(&mut plate, "setup", json!({"job": "Platte", "zero_from_y": "value", "zero_y": 7, "follows": true})).unwrap();
    plate.min[0] = -70.0;
    let program = lines(&run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap());
    assert_eq!(words(&program, 'X'), [102.0]);
    assert!(words(&program, 'Y').contains(&3.0), "{program:?}");
}

/// FCam 0.49.7: the box round the model may grow by its own margin on each side; the zero at the
/// stock (X min, Y min, top) and so every coordinate of the program follow it.
#[test]
fn a_margin_per_side_moves_the_stock_and_its_zero() {
    // Model X −60..60, Y −40..40, Z 0..25; all round 2 mm, but X− 5, Y− 3, Z+ 2 and the rest 1.
    let sides = json!({"stock_margin": 2, "stock_margin_sides": true, "stock_margin_x_min": 5, "stock_margin_x_max": 1,
        "stock_margin_y_min": 3, "stock_margin_y_max": 1, "stock_margin_z_min": 1, "stock_margin_z_max": 2});
    let mut plate = plate_job(sides);
    let setup = plate.folder.job("Platte")["setups"][0].clone();
    assert_eq!(setup["stock"]["sides"], json!([5.0, 1.0, 3.0, 1.0, 1.0, 2.0]));
    assert_eq!(setup["zero"]["at"], json!([-65.0, -43.0, 27.0]));
    // The hole at model X30 Y10, from the zero X−65 Y−43: X95 Y53.
    let program = lines(&run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap());
    assert_eq!(words(&program, 'X'), [95.0]);
    assert!(words(&program, 'Y').contains(&53.0), "{program:?}");
    let listed = run_plate(&mut plate, "job", json!({"job": "Platte"})).unwrap();
    let tree = listed["tree"].to_string();
    assert!(tree.contains("Zugabe je Seite (X− 5, X+ 1, Y− 3, Y+ 1, Z− (unten) 1, Z+ (oben) 2 mm)"), "{tree}");
    // One side changed alone keeps the others.
    run_plate(&mut plate, "setup", json!({"job": "Platte", "stock_margin_x_min": 10})).unwrap();
    assert_eq!(plate.folder.job("Platte")["setups"][0]["stock"]["sides"], json!([10.0, 1.0, 3.0, 1.0, 1.0, 2.0]));
    // Off: the margin all round again, 2 mm.
    run_plate(&mut plate, "setup", json!({"job": "Platte", "stock_margin_sides": false})).unwrap();
    let setup = plate.folder.job("Platte")["setups"][0].clone();
    assert!(setup["stock"].get("sides").is_none(), "{setup}");
    let program = lines(&run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap());
    assert_eq!(words(&program, 'X'), [92.0]);
    // A side over the limit is refused at its field.
    let e = run_plate(&mut plate, "setup", json!({"job": "Platte", "stock_margin_z_max": 1.0e5})).unwrap_err();
    assert_eq!(e.field, "stock_margin_z_max");
}

/// FCam 0.49.7: a new setup that names no work offset gets G54; one stored without keeps none,
/// and 0 still means the control's active one.
#[test]
fn a_new_setup_gets_g54_and_an_old_one_keeps_its_work_offset() {
    let mut folder = platte();
    assert_eq!(folder.job("Platte")["setups"][0]["work_offset"], 1);
    run(&mut folder, "setup", json!({"job": "Platte", "name": "B"})).unwrap();
    assert_eq!(folder.job("Platte")["setups"][1]["work_offset"], 1);
    let shown = run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    assert!(shown["gcode"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("G54")), "{shown}");
    // A setup saved by an older FCam without a work offset keeps none.
    let mut job = folder.job("Platte");
    job["setups"][0].as_object_mut().unwrap().remove("work_offset");
    folder.storage.put_job("Platte", job);
    run(&mut folder, "setup", json!({"job": "Platte", "name": "Aufspannung 1", "coolant": true})).unwrap();
    assert!(folder.job("Platte")["setups"][0].get("work_offset").is_none(), "{}", folder.job("Platte"));
    run(&mut folder, "setup", json!({"job": "Platte", "name": "B", "work_offset": 0})).unwrap();
    assert!(folder.job("Platte")["setups"][1].get("work_offset").is_none());
}

/// A pick while the zero sits on a box keeps the box for the other axes.
#[test]
fn a_pick_on_a_box_zero_sets_only_its_axes() {
    let mut plate = plate_job(json!({}));
    run_plate(&mut plate, "setup", json!({"job": "Platte", "zero": "stock_box", "zero_x": 5, "zero_picked": [true, false, false]})).unwrap();
    let zero = plate.folder.job("Platte")["setups"][0]["zero"].clone();
    assert_eq!(zero["mode"], "per_axis");
    assert_eq!(zero["from"], json!(["value", "stock", "stock"]));
    assert_eq!(zero["at"], json!([5.0, -40.0, 25.0]));
    // Typed into a box zero without a pick is still refused: the box gives the axes.
    assert_eq!(run_plate(&mut plate, "setup", json!({"job": "Platte", "zero": "stock_box", "zero_x": 5})).unwrap_err().field, "zero_x");
}

#[test]
fn a_version_2_zero_is_read_as_its_axes_and_a_setup_change_without_one_keeps_it() {
    let mut folder = platte();
    let mut job = folder.job("Platte");
    job["version"] = json!(2);
    job["setups"][0]["zero"] = json!([1.0, 2.0, 3.0]);
    folder.storage.put_job("Platte", job);
    let listed = run(&mut folder, "job", json!({"job": "Platte"})).unwrap();
    assert_eq!(
        listed["setup"]["zero"],
        json!({"mode": "axes", "at": [1.0, 2.0, 3.0], "box": {"x": "min", "y": "min", "z": "min"}, "follows": false})
    );
    // A change that names no zero keeps it; one coordinate changes only its axis.
    run(&mut folder, "setup", json!({"job": "Platte", "post": "fanuc"})).unwrap();
    assert_eq!(folder.job("Platte")["setups"][0]["zero"]["at"], json!([1.0, 2.0, 3.0]));
    assert_eq!(folder.job("Platte")["version"], 5);
    run(&mut folder, "setup", json!({"job": "Platte", "zero_z": 7.5})).unwrap();
    assert_eq!(folder.job("Platte")["setups"][0]["zero"]["at"], json!([1.0, 2.0, 7.5]));
}

#[test]
fn a_setup_stock_is_checked_against_the_part_and_shown_in_the_tree() {
    // The plate is X−60…60, Y−40…40, Z0…25; a box 5 mm round it in XY and up to Z30 holds it.
    let mut plate = plate_job(json!({"stock_kind": "box", "stock_min_x": -65, "stock_min_y": -45, "stock_min_z": 0,
        "stock_max_x": 65, "stock_max_y": 45, "stock_max_z": 30, "stock_material": "aluminium"}));
    let listed = run_plate(&mut plate, "job", json!({"job": "Platte"})).unwrap();
    assert_eq!(listed["tree"][3], "│  ├─ Rohteil: Kasten X-65…65 Y-45…45 Z0…30 · aluminium", "{}", listed["tree"]);
    assert_eq!(listed["setup"]["stock"]["kind"], "box");
    // A change that leaves the box 1 mm short in X is refused, and the setup stays as it was.
    let e = run_plate(&mut plate, "setup", json!({"job": "Platte", "stock_max_x": 59})).unwrap_err();
    assert_eq!(e.field, "stock_kind");
    assert!(e.reason.starts_with("Rohteil: ") && e.reason.contains("X"), "{}", e.reason);
    assert_eq!(plate.folder.job("Platte")["setups"][0]["stock"]["max"], json!([65.0, 45.0, 30.0]));
    // The part grows past the stock: the program is refused until the stock is changed.
    plate.max[0] = 70.0;
    let e = run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap_err();
    assert!(e.reason.contains("Rohteil"), "{}", e.reason);
}

#[test]
fn a_zero_on_the_stock_box_takes_the_stocks_corner_and_can_follow_it() {
    // The box round the model grows 5 mm on every side: X−65, Y−45, Z−5 … X65, Y45, Z30.
    let mut plate = plate_job(json!({"stock_margin": 5, "zero": "stock_box", "box_z": "max", "follows": true}));
    assert_eq!(plate.folder.job("Platte")["setups"][0]["zero"]["at"], json!([-65.0, -45.0, 30.0]));
    let listed = run_plate(&mut plate, "job", json!({"job": "Platte"})).unwrap();
    assert_eq!(listed["tree"][2], "│  ├─ Nullpunkt X-65 Y-45 Z30 (Rohteilkasten X min Y min Z max, folgt dem Rohteil)");
    // The hole at model X30 is at work X95; the part grows 10 mm towards X−, the zero moves with it.
    let before = words(&lines(&run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap()), 'X');
    assert_eq!(before, [95.0]);
    plate.min[0] = -70.0;
    let after = words(&lines(&run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap()), 'X');
    assert_eq!(after, [105.0]);
}

#[test]
fn the_stock_of_the_preceding_setup_needs_one() {
    let mut plate = plate_job(json!({"stock_kind": "round", "stock_center_x": 0, "stock_center_y": 0, "stock_diameter": 160,
        "stock_base": 0, "stock_height": 25}));
    run_plate(&mut plate, "setup", json!({"job": "Platte", "name": "Rückseite", "orientation": "-z", "stock_kind": "from_preceding"})).unwrap();
    let listed = run_plate(&mut plate, "job", json!({"job": "Platte"})).unwrap();
    let tree: Vec<&str> = listed["tree"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    assert!(tree.contains(&"│  ├─ Rohteil: Rundstab Ø160 · Z0…25"), "{tree:?}");
    assert!(tree.contains(&"│  ├─ Rohteil: wie in der Aufspannung davor"), "{tree:?}");
    // The first setup has nothing before it.
    let mut first = Plate::default();
    let e = run_plate(&mut first, "setup", json!({"job": "Platte", "new": true, "stock_kind": "from_preceding"})).unwrap_err();
    assert_eq!(e.field, "stock_kind");
}

fn speeds(tool: &Tool, material: &str, max_rpm: Option<f64>) -> (Option<f64>, Option<f64>) {
    super::speeds_for(tool, material, max_rpm).unwrap()
}

#[test]
fn a_tool_without_speeds_runs_with_its_cutting_data_for_the_stock_material() {
    let mut t = Tool::new(1, ToolKind::FlatEndmill, 6.0, 20.0);
    t.cutting.insert("aluminium".into(), fcam_core::CuttingData { vc: 200.0, fz: 0.03, ap: 0.5, ae: 0.4 });
    // The library's own data: n = 200000 / (π · 6) = 10610.3, F = n · 2 flutes · 0.03 = 636.6.
    assert_eq!(speeds(&t, "aluminium", None), (Some(637.0), Some(10610.0)));
    // No own data for steel: the starting table (vc 100, fz 0.005 · D = 0.03) gives 5305 and 318.
    assert_eq!(speeds(&t, "steel", None), (Some(318.0), Some(5305.0)));
    // No material, or one without any data: nothing, the entry's fallback applies.
    assert_eq!(speeds(&t, "", None), (None, None));
    assert_eq!(speeds(&t, "titan", None), (None, None));
    // Held to the machine: Ø2 with vc 200 would turn 31831; at 24000 the feed follows, 24000 · 2 · 0.02 = 960.
    let mut small = Tool::new(9, ToolKind::FlatEndmill, 2.0, 8.0);
    small.cutting.insert("aluminium".into(), fcam_core::CuttingData { vc: 200.0, fz: 0.02, ap: 0.5, ae: 0.4 });
    assert_eq!(speeds(&small, "aluminium", None), (Some(1273.0), Some(31831.0)));
    assert_eq!(speeds(&small, "aluminium", Some(24000.0)), (Some(960.0), Some(24000.0)));
    // An explicit 8000 rpm with no own feed needs F = 8000 · 2 · 0.03 = 480, not 637 from 10610 rpm.
    let mut fixed_rpm = t.clone();
    fixed_rpm.spindle_rpm = Some(8000.0);
    assert_eq!(speeds(&fixed_rpm, "aluminium", None), (Some(480.0), Some(8000.0)));
    // A valid explicit rpm must not depend on whether the unused vc-derived rpm overflows.
    let mut extreme = Tool::new(10, ToolKind::FlatEndmill, 1.0, 5.0);
    extreme.cutting.insert("aluminium".into(), fcam_core::CuttingData { vc: 10000.0, fz: 0.002, ap: 0.5, ae: 0.4 });
    extreme.spindle_rpm = Some(1000.0);
    assert_eq!(speeds(&extreme, "aluminium", None), (Some(4.0), Some(1000.0)));
    // Downward tools use feed per revolution; a tap uses its pitch per revolution.
    let mut drill = Tool::new(11, ToolKind::Drill, 5.0, 30.0);
    drill.cutting.insert("aluminium".into(), fcam_core::CuttingData { vc: 80.0, fz: 0.1, ap: 1.0, ae: 1.0 });
    drill.spindle_rpm = Some(1000.0);
    assert_eq!(speeds(&drill, "aluminium", None), (Some(100.0), Some(1000.0)));
    let mut tap = Tool::new(12, ToolKind::Tap, 8.0, 20.0);
    tap.pitch = Some(1.25);
    tap.cutting.insert("aluminium".into(), fcam_core::CuttingData { vc: 20.0, fz: 0.1, ap: 1.0, ae: 1.0 });
    tap.spindle_rpm = Some(800.0);
    assert_eq!(speeds(&tap, "aluminium", None), (Some(1000.0), Some(800.0)));
    // At 1e6 rpm, two flutes and fz 1.0 the tool would need 2e6 mm/min, above the 1e6 limit.
    // That is an error, never a feed belonging to the unused vc-derived rpm.
    let mut too_fast = t.clone();
    too_fast.cutting.insert("aluminium".into(), fcam_core::CuttingData { vc: 200.0, fz: 1.0, ap: 0.5, ae: 0.4 });
    too_fast.spindle_rpm = Some(1.0e6);
    assert_eq!(super::speeds_for(&too_fast, "aluminium", None).unwrap_err().field, "feed");
    // The tool's own values win; a missing one is filled.
    t.feed = Some(500.0);
    assert_eq!(speeds(&t, "aluminium", None), (Some(500.0), Some(10610.0)));
    t.spindle_rpm = Some(8000.0);
    assert_eq!(speeds(&t, "aluminium", None), (Some(500.0), Some(8000.0)));

    // In a job: a library tool with only aluminium data, the stock aluminium.
    let mut folder = platte();
    let library = json!({"format": "fcam-tools", "version": 1, "tools": [{"number": 7, "kind": "flat_endmill", "diameter": 6.0,
        "flute_length": 20.0, "cutting": {"aluminium": {"vc": 200.0, "fz": 0.03, "ap": 0.5, "ae": 0.4}}}]});
    folder.files.insert(("cam".into(), "werkzeuge.fcam-tools.json".into()), serde_json::to_vec_pretty(&library).unwrap());
    run(&mut folder, "tool", json!({"job": "Platte", "number": 7, "take": true})).unwrap();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "tool_number": 7}))).unwrap();
    let gcode = |folder: &mut Folder| {
        let posted = run(folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap();
        posted["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_owned()).collect::<Vec<_>>().join(
            "
",
        )
    };
    let without = gcode(&mut folder);
    assert!(
        without.contains("S12000") && without.contains("F600"),
        "no material yet: the fallback
{without}"
    );
    run(&mut folder, "setup", json!({"job": "Platte", "stock_material": "aluminium"})).unwrap();
    let with_material = gcode(&mut folder);
    assert!(with_material.contains("S10610") && with_material.contains("F637"), "{with_material}");
    assert!(!with_material.contains("S12000"), "{with_material}");
    // A machine list whose spindle reaches 9000 at most: S9000, F = 9000 · 2 · 0.03 = 540.
    let machines = json!({"format": "fcam-machines", "version": 1, "machines": [{"machine": {"name": "Klein", "x": [0.0, 300.0],
        "y": [0.0, 200.0], "z": [-100.0, 0.0], "spindle_min": 1000.0, "spindle_max": 9000.0, "max_feed": 7000.0, "spindle_power": 1.0,
        "post": "linuxcnc"}}]});
    folder.files.insert(("cam".into(), "maschinen.fcam-machines.json".into()), serde_json::to_vec_pretty(&machines).unwrap());
    let held = gcode(&mut folder);
    assert!(held.contains("S9000") && held.contains("F540"), "{held}");
}

#[test]
fn a_tool_is_kept_in_the_library_and_taken_into_a_job() {
    let mut folder = platte();
    let t5 = json!({"ziel": "library", "number": 5, "kind": "flat_endmill", "diameter": 10, "flute_length": 25, "feed": 900, "spindle_rpm": 9000});
    let shown = run(&mut folder, "tool", t5).unwrap();
    assert_eq!((shown["library"].as_str(), shown["count"].as_u64()), (Some("werkzeuge.fcam-tools.json"), Some(1)), "{shown}");
    assert!(folder.files.contains_key(&("cam".into(), "werkzeuge.fcam-tools.json".into())));
    assert_eq!(folder.job("Platte")["tools"].as_array().unwrap().len(), 2, "the job is not touched");
    // Taken into the job as it is in the library.
    run(&mut folder, "tool", json!({"job": "Platte", "number": 5, "take": true})).unwrap();
    let t = folder.job("Platte")["tools"][2].clone();
    assert_eq!((t["number"].as_u64(), t["diameter"].as_f64(), t["feed"].as_f64()), (Some(5), Some(10.0), Some(900.0)), "{t}");
    // A number the library lacks, taking into the library, and taking with remove are refused.
    assert_eq!(run(&mut folder, "tool", json!({"job": "Platte", "number": 7, "take": true})).unwrap_err().field, "number");
    assert_eq!(run(&mut folder, "tool", json!({"ziel": "library", "number": 5, "take": true})).unwrap_err().field, "take");
    assert_eq!(run(&mut folder, "tool", json!({"job": "Platte", "number": 5, "take": true, "remove": true})).unwrap_err().field, "take");
    // Removed from the library; the job keeps its copy.
    let shown = run(&mut folder, "tool", json!({"ziel": "library", "number": 5, "remove": true})).unwrap();
    assert_eq!(shown["count"], 0);
    assert_eq!(folder.job("Platte")["tools"].as_array().unwrap().len(), 3);
}

#[test]
fn a_new_tool_never_replaces_one_under_its_number() {
    // "Neues Werkzeug" (`action: add`) up to 0.43.5 was `define` with the form's number 1, so it
    // replaced T1 of the library instead of adding a tool. Now a used number is refused.
    let mut folder = platte();
    let tool = |ziel: &str, number: u32| {
        let mut p = json!({"ziel": ziel, "action": "add", "number": number, "kind": "flat_endmill", "diameter": 10, "flute_length": 25});
        if ziel == "job" {
            p["job"] = json!("Platte");
        }
        p
    };
    run(&mut folder, "tool", tool("library", 1)).unwrap();
    let e = run(&mut folder, "tool", tool("library", 1)).unwrap_err();
    assert_eq!(e.field, "number");
    assert!(e.reason.contains("T1 gibt es in der Werkzeugbibliothek schon (flat_endmill Ø10); eine freie Nummer ist T2"), "{}", e.reason);
    let shown = run(&mut folder, "tool", tool("library", 2)).unwrap();
    assert_eq!(shown["count"], 2, "a free number adds a tool");
    // The job Platte has T1 and T2: a new T2 is refused there too, a new T3 added.
    let e = run(&mut folder, "tool", tool("job", 2)).unwrap_err();
    assert!(e.reason.contains("T2 gibt es im Job „Platte“ schon") && e.reason.contains("freie Nummer ist T3"), "{}", e.reason);
    run(&mut folder, "tool", tool("job", 3)).unwrap();
    assert_eq!(folder.job("Platte")["tools"].as_array().unwrap().len(), 3);
    // "Anlegen / ändern" (`define`) still changes the tool under its number.
    let mut change = tool("library", 1);
    change["action"] = json!("define");
    change["diameter"] = json!(12);
    let shown = run(&mut folder, "tool", change).unwrap();
    assert_eq!((shown["count"].as_u64(), shown["tools"][0]["diameter"].as_f64()), (Some(2), Some(12.0)), "{shown}");
}

#[test]
fn a_corner_radius_end_mill_mills_contours_and_pockets_and_its_flat_limits_the_stepover() {
    let mut folder = platte();
    // T3: Ø10 with corner radius 2, so its face is flat over 10 - 2·2 = 6 mm.
    let t3 = json!({"job": "Platte", "number": 3, "kind": "bull_nose", "diameter": 10, "corner_radius": 2, "feed": 800, "spindle_rpm": 9000});
    run(&mut folder, "tool", t3.clone()).unwrap();
    assert_eq!(folder.job("Platte")["tools"][2]["corner_radius"], 2.0);
    // No radius, one above half the diameter, or one on another kind: refused on the radius.
    for bad in [json!({"corner_radius": null}), json!({"corner_radius": 5.5}), json!({"kind": "flat_endmill"}), json!({"kind": "drill"})] {
        let e = run(&mut folder, "tool", with(with(t3.clone(), json!({"number": 9})), bad.clone())).unwrap_err();
        assert_eq!(e.field, "corner_radius", "{bad}: {}", e.reason);
    }
    // A contour with T3 is the same program as the one with the tool written out.
    let shown = run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "tool_number": 3, "add": false}))).unwrap();
    let alone = run(
        &mut folder,
        "rect",
        with(
            rect(),
            json!({"tool_number": 3, "tool_diameter": 10, "corner_radius": 2, "flute_length": 20, "feed": 800, "spindle_rpm": 9000, "post": "linuxcnc"}),
        ),
    )
    .unwrap();
    assert_eq!(shown["gcode"], alone["gcode"]);
    // In a job the radius comes from the tool.
    let e = run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "tool_number": 3, "corner_radius": 1}))).unwrap_err();
    assert_eq!(e.field, "corner_radius");
    // A pocket's stepover is at most the flat face; the default (40 % of 10 = 4) stays below it.
    let pocket = with(rect(), json!({"kind": "pocket", "job": "Platte", "tool_number": 3, "add": false}));
    run(&mut folder, "rect", pocket.clone()).unwrap();
    run(&mut folder, "rect", with(pocket.clone(), json!({"stepover": 6}))).unwrap();
    let e = run(&mut folder, "rect", with(pocket.clone(), json!({"stepover": 7}))).unwrap_err();
    assert_eq!(e.field, "stepover");
    assert!(e.reason.contains("höchstens 6 mm") && e.reason.contains("Grate"), "{}", e.reason);
    // A flat end mill keeps its stepover up to the diameter.
    run(&mut folder, "rect", with(rect(), json!({"kind": "pocket", "job": "Platte", "tool_number": 1, "stepover": 5, "add": false}))).unwrap();
    // R5 on Ø10 has no flat face: it may contour, not pocket.
    run(&mut folder, "tool", with(t3, json!({"number": 4, "corner_radius": 5}))).unwrap();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "tool_number": 4, "add": false}))).unwrap();
    let e = run(&mut folder, "rect", with(pocket, json!({"tool_number": 4}))).unwrap_err();
    assert_eq!(e.field, "corner_radius", "{}", e.reason);
    // A drilling entry still wants a drill.
    let e = run(&mut folder, "hole-pattern", json!({"job": "Platte", "tool_number": 3, "depth": 4})).unwrap_err();
    assert_eq!(e.field, "tool_number");
}

#[test]
fn a_job_roughs_a_pocket_with_stock_and_finishes_it_with_another_tool() {
    let mut folder = platte();
    run(&mut folder, "tool", json!({"job": "Platte", "number": 3, "diameter": 4, "flute_length": 20, "feed": 500, "spindle_rpm": 15000})).unwrap();
    let pocket = json!({"kind": "pocket", "length": 40, "width": 30, "depth": 5, "stepdown": 2.5, "job": "Platte"});
    run(&mut folder, "rect", with(pocket.clone(), json!({"tool_number": 1, "stock_to_leave": 0.3, "floor_stock": 0.2}))).unwrap();
    run(&mut folder, "rect", with(pocket.clone(), json!({"tool_number": 3, "finish": true}))).unwrap();
    let ops = folder.job("Platte")["setups"][0]["operations"].clone();
    assert_eq!(ops[1]["name"], "Rectangle pocket finish");
    assert_eq!(ops[1]["params"]["finish"], true);
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap();
    let g = lines(&posted).join("\n");
    assert!(g.contains("T1 M6") && g.contains("T3 M6") && g.contains("Z-4.8") && g.contains("Z-5"), "{g}");
    let e = run(&mut folder, "rect", with(pocket, json!({"tool_number": 1, "stock_to_leave": -1}))).unwrap_err();
    assert_eq!(e.field, "stock_to_leave");
}

#[test]
fn the_overview_shows_the_operations_details_the_tool_library_and_the_machines() {
    let mut folder = platte();
    let pocket = json!({"kind": "pocket", "length": 40, "width": 30, "depth": 5, "stepdown": 2.5, "job": "Platte", "tool_number": 1});
    run(&mut folder, "rect", with(pocket.clone(), json!({"stock_to_leave": 0.3, "floor_stock": 0.2}))).unwrap();
    run(&mut folder, "rect", with(pocket, json!({"finish": true}))).unwrap();
    let lines = |folder: &mut Folder| -> Vec<String> {
        let shown = run(folder, "overview", json!({})).unwrap();
        shown["Übersicht"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_owned()).collect()
    };
    let shown = lines(&mut folder);
    assert!(shown.contains(&"│     ├─ 1 Rectangle pocket · T1 · Tiefe 5 · Zustellung 2,5 · Aufmaß Wand 0,3 Boden 0,2".to_owned()), "{shown:?}");
    assert!(shown.contains(&"│     └─ 2 Rectangle pocket finish · T1 · Tiefe 5 · Zustellung 2,5 · Schlichtgang".to_owned()), "{shown:?}");
    // Nothing in the folder yet: both lists say so.
    let tail: Vec<&str> = shown.iter().rev().take(5).rev().map(String::as_str).collect();
    assert_eq!(
        tail,
        [
            "Werkzeugbibliothek (`cam/werkzeuge.fcam-tools.json`)",
            "└─ keine Werkzeuge",
            "",
            "Maschinen (`cam/maschinen.fcam-machines.json`)",
            "└─ keine Maschinen"
        ]
    );
    run(&mut folder, "tool", json!({"ziel": "library", "number": 7, "kind": "bull_nose", "diameter": 10, "corner_radius": 1})).unwrap();
    run(
        &mut folder,
        "machine",
        json!({"name": "Fräse", "x_min": 0, "x_max": 600, "y_min": 0, "y_max": 400, "z_min": -100, "z_max": 0, "spindle_min": 1000, "spindle_max": 24000, "max_feed": 5000, "post": "linuxcnc"}),
    )
    .unwrap();
    let writes = folder.storage.writes;
    let shown = lines(&mut folder);
    assert_eq!(folder.storage.writes, writes, "the overview writes nothing");
    assert!(shown.contains(&"└─ T7 bull_nose Ø10 R1 · Schneide 20".to_owned()), "{shown:?}");
    assert!(shown.contains(&"└─ Fräse · Fräse · X 0…600 Y 0…400 Z -100…0 · S1000–24000 · F max 5000 · LinuxCNC".to_owned()), "{shown:?}");
    // Without a design job the folder lists are still shown.
    let mut empty = Folder::default();
    let shown = lines(&mut empty);
    assert!(shown[0].contains("noch keinen FCam-Job") && shown.iter().any(|l| l == "└─ keine Maschinen"), "{shown:?}");
}

#[test]
fn the_overview_gives_the_window_its_tree_as_data_with_each_operations_form() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(&mut folder, "job", json!({"job": "Platte", "kind": "skip", "number": 1})).unwrap();
    // The dialog's call is the list alone.
    assert_eq!(run(&mut folder, "overview", json!({})).unwrap().as_object().unwrap().len(), 1);
    let shown = run(&mut folder, "overview", json!({"data": true})).unwrap();
    let data = &shown["data"];
    assert_eq!((data["format"].as_str(), data["version"].as_u64()), (Some("fcam-overview"), Some(1)));
    assert_eq!(data["design"], Value::Null, "this host has no design token");
    let op = &data["jobs"][0]["setups"][0]["operations"][0];
    assert_eq!(
        (op["number"].as_u64(), op["entry"].as_str(), op["skip"].as_bool(), op["tool"].as_u64()),
        (Some(1), Some("rect"), Some(true), Some(1))
    );
    assert_eq!(op["detail"], "Tiefe 5 · Zustellung 2,5");
    // The form opens with the operation's fields and setup identity, and replaces it in place.
    // The tool dropdown shows the operation's tool (FCam 0.48.0). A rectangle from before 0.59
    // opens with "Start: Z-Wert" at its top (default 0) and "Boden: Tiefe unter Start".
    assert_eq!(
        op["form"],
        with(
            rect(),
            json!({"job": "Platte", "setup": "Aufspannung 1", "add": true, "replace": 1, "tool": "1", "start": "value", "top": 0.0, "end": "depth"})
        )
    );
    assert_eq!(data["jobs"][0]["setups"][0]["current"], true);
    assert_eq!(data["jobs"][0]["tools"][1]["line"], "T2 drill Ø5 · Schneide 30 · F150 · S3000");
    assert_eq!(data["library"], json!({"tools": []}));
    assert_eq!(data["machines"], json!({"machines": []}));
    assert!(run(&mut folder, "overview", json!({"data": 1})).is_err());
}

#[test]
fn each_tool_of_the_tree_opens_in_its_form_and_comes_back_unchanged() {
    let mut folder = platte();
    let lib = json!({"ziel": "library", "number": 7, "kind": "bull_nose", "diameter": 10, "flute_length": 25, "corner_radius": 1, "feed": 900});
    run(&mut folder, "tool", lib).unwrap();
    let data = run(&mut folder, "overview", json!({"data": true})).unwrap()["data"].clone();
    let t2 = &data["jobs"][0]["tools"][1]["form"];
    assert_eq!(
        *t2,
        json!({"job": "Platte", "ziel": "job", "number": 2, "kind": "drill", "diameter": 5.0, "flute_length": 30.0, "flutes": 2, "feed": 150.0, "spindle_rpm": 3000.0})
    );
    let t7 = &data["library"]["tools"][0]["form"];
    assert_eq!(
        *t7,
        json!({"ziel": "library", "number": 7, "kind": "bull_nose", "diameter": 10.0, "flute_length": 25.0, "flutes": 2, "corner_radius": 1.0, "feed": 900.0})
    );
    // Apply without a change: the same tree again.
    run(&mut folder, "tool", t2.clone()).unwrap();
    run(&mut folder, "tool", t7.clone()).unwrap();
    let again = run(&mut folder, "overview", json!({"data": true})).unwrap()["data"].clone();
    assert_eq!(again, data);
}

#[test]
fn a_changed_tool_keeps_what_its_form_does_not_show_while_it_stays_that_cutter() {
    let mut old = Tool::new(3, ToolKind::FlatEndmill, 8.0, 25.0);
    old.description = "VHM 3 Schneiden".into();
    old.stick_out = Some(40.0);
    old.stepover = Some(3.0);
    old.plunge_feed = Some(200.0);
    let mut fresh = Tool::new(3, ToolKind::FlatEndmill, 8.0, 25.0);
    fresh.feed = Some(1200.0);
    let kept = super::keep_unshown(fresh.clone(), Some(&old));
    assert_eq!((kept.description.as_str(), kept.stick_out, kept.stepover, kept.plunge_feed), ("VHM 3 Schneiden", Some(40.0), Some(3.0), Some(200.0)));
    assert_eq!(kept.feed, Some(1200.0), "the form's own fields win");
    // Another diameter is another cutter: its stepover and plunge feed are not carried over.
    fresh.diameter = 4.0;
    let other = super::keep_unshown(fresh.clone(), Some(&old));
    assert_eq!((other.description.as_str(), other.stepover, other.plunge_feed), ("VHM 3 Schneiden", None, None));
    assert_eq!(super::keep_unshown(fresh.clone(), None), fresh);
}

#[test]
fn the_tool_form_offers_exactly_the_kinds_it_is_opened_with() {
    let manifest: Value = serde_json::from_str(include_str!("../../../../plugin/plugin.json")).unwrap();
    let entry = manifest["runtime"]["entries"].as_array().unwrap().iter().find(|e| e["name"] == "tool").unwrap();
    let kinds: Vec<&str> =
        entry["input_schema"]["properties"]["kind"]["oneOf"].as_array().unwrap().iter().map(|k| k["const"].as_str().unwrap()).collect();
    assert_eq!(kinds, super::TOOL_FORM_KINDS);
    // FCam 0.50.4: a T-slot cutter opens with its neck; its form makes the same tool again.
    let mut slot = Tool::new(4, ToolKind::TSlot, 20.0, 5.0);
    slot.shank_diameter = Some(8.0);
    let form = super::tool_form(&slot, super::Owner::Library);
    assert_eq!((form["kind"].as_str(), form["shank_diameter"].as_f64()), (Some("t_slot"), Some(8.0)));
    let input: super::ToolEntryInput = serde_json::from_value(form).unwrap();
    let again = super::tool_of(&input).unwrap();
    assert_eq!((again.kind, again.diameter, again.shank_diameter), (ToolKind::TSlot, 20.0, Some(8.0)));
    // A neck as wide as the disc is no T-slot cutter.
    let wide: super::ToolEntryInput =
        serde_json::from_value(json!({"kind": "t_slot", "diameter": 20, "flute_length": 5, "shank_diameter": 20})).unwrap();
    assert!(super::tool_of(&wide).is_err());
    // A plasma torch is not opened in it: its data is the machine's, and the refusal says where.
    let torch = Tool::new(5, ToolKind::Plasma, 1.5, 10.0);
    assert_eq!(super::tool_form(&torch, super::Owner::Library), Value::Null);
    assert!(super::no_tool_form(&torch).reason.contains("Dialog „Maschine“"));
}

#[test]
fn a_machine_keeps_its_tool_set_and_tools_and_machines_copy_between_jobs_machines_and_the_library() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    a_machine(&mut folder, "Routron", "linuxcnc", 300.0);
    let endmill = |number: u32, diameter: f64, rpm: f64| json!({"ziel": "machine", "machine": "routron", "number": number, "kind": "flat_endmill", "diameter": diameter, "flute_length": 20, "feed": 900, "spindle_rpm": rpm});
    let set = run(&mut folder, "tool", endmill(1, 6.0, 18000.0)).unwrap();
    assert_eq!((set["machine"].as_str(), set["count"].as_u64()), (Some("Routron"), Some(1)));
    run(&mut folder, "tool", endmill(5, 6.0, 15000.0)).unwrap();
    // Changing the machine in its form keeps its tool set.
    a_machine(&mut folder, "Routron", "linuxcnc", 300.0);
    let shown = run(&mut folder, "overview", json!({"data": true})).unwrap();
    let machine = &shown["data"]["machines"]["machines"][0];
    let numbers: Vec<u64> = machine["tools"].as_array().unwrap().iter().map(|t| t["number"].as_u64().unwrap()).collect();
    assert_eq!(numbers, [1, 5]);
    assert_eq!(machine["tools"][0]["form"]["ziel"], "machine");
    assert_eq!(machine["tools"][0]["form"]["machine"], "Routron");

    // Off the machine the job's own T1 cuts; on it the machine's T1 does, and the job's T2 fills in.
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap();
    assert!(posted["gcode"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("S12000")), "{posted}");
    run(&mut folder, "job", json!({"job": "Platte", "kind": "machine", "machine": "Routron"})).unwrap();
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap();
    assert!(posted["gcode"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("S18000")), "{posted}");
    let shown = run(&mut folder, "overview", json!({"data": true})).unwrap();
    let setup = &shown["data"]["jobs"][0]["setups"][0];
    let tools: Vec<(u64, &str)> =
        setup["tools"].as_array().unwrap().iter().map(|t| (t["number"].as_u64().unwrap(), t["from"].as_str().unwrap())).collect();
    assert_eq!(tools, [(1, "machine"), (2, "job"), (5, "machine")]);
    assert_eq!(setup["runs_on"], "Routron");
    assert!(setup["about"][0].as_str().unwrap().contains("Maschine Routron (vom Job)"), "{setup}");

    // The operation takes T5 of the machine; while it does, T5 stays in the machine's set.
    run(&mut folder, "job", json!({"job": "Platte", "kind": "tool", "number": 1, "tool": 5})).unwrap();
    let e = run(&mut folder, "tool", json!({"ziel": "machine", "machine": "Routron", "number": 5, "remove": true})).unwrap_err();
    assert_eq!(e.field, "remove");
    assert!(e.reason.contains("Job „Platte“"), "{}", e.reason);
    // Copied into the job, the job's own T5 stands in, and the machine's may go.
    let copied = run(&mut folder, "tool", json!({"action": "copy", "from_machine": "Routron", "only": 5, "ziel": "job", "job": "Platte"})).unwrap();
    assert_eq!(copied["copied"], json!([5]));
    assert!(folder.job("Platte")["tools"].as_array().unwrap().iter().any(|t| t["number"] == 5));
    run(&mut folder, "tool", json!({"ziel": "machine", "machine": "Routron", "number": 5, "remove": true})).unwrap();

    // The job's whole set into another machine, and into the library.
    a_machine(&mut folder, "Klein", "linuxcnc", 300.0);
    let copied = run(&mut folder, "tool", json!({"action": "copy", "from_job": "Platte", "ziel": "machine", "machine": "Klein"})).unwrap();
    assert_eq!(copied["copied"], json!([1, 2, 5]));
    assert_eq!(copied["to"], "Maschine „Klein“");
    let copied = run(&mut folder, "tool", json!({"action": "copy", "from_machine": "Klein", "ziel": "library"})).unwrap();
    assert_eq!(copied["copied"], json!([1, 2, 5]));
    let e = run(&mut folder, "tool", json!({"action": "copy", "from_machine": "Klein", "ziel": "machine", "machine": "klein"})).unwrap_err();
    assert!(e.reason.contains("Quelle und Ziel"), "{}", e.reason);

    // A machine is copied with its tool set; a name taken or meaning "as the job" is refused.
    let list = run(&mut folder, "machine", json!({"name": "Routron 2", "copy_from": "routron"})).unwrap();
    assert_eq!(list["count"], 3);
    let shown = run(&mut folder, "overview", json!({"data": true})).unwrap();
    let copy = shown["data"]["machines"]["machines"].as_array().unwrap().iter().find(|m| m["name"] == "Routron 2").unwrap().clone();
    assert_eq!(copy["tools"].as_array().unwrap().len(), 1);
    assert_eq!(copy["form"]["folder"], r"C:\CNC\Routron");
    let e = run(&mut folder, "machine", json!({"name": "KLEIN", "copy_from": "Routron"})).unwrap_err();
    assert!(e.reason.contains("schon `Klein`"), "{}", e.reason);
    let e = run(&mut folder, "machine", json!({"name": "job", "kind": "mill"})).unwrap_err();
    assert_eq!(e.field, "name");

    // A setup on another machine cuts with that machine's tool set.
    run(&mut folder, "job", json!({"job": "Platte", "kind": "setup_machine", "machine": "Klein"})).unwrap();
    let shown = run(&mut folder, "overview", json!({"data": true})).unwrap();
    let setup = &shown["data"]["jobs"][0]["setups"][0];
    assert_eq!((setup["machine"].as_str(), setup["runs_on"].as_str()), (Some("Klein"), Some("Klein")));
    assert!(setup["tools"].as_array().unwrap().iter().all(|t| t["from"] == "machine"), "{setup}");
}

#[test]
fn a_job_is_copied_and_renamed_with_everything_in_it() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(&mut folder, "setup", json!({"job": "Platte", "name": "Unten"})).unwrap();
    let copied = run(&mut folder, "job", json!({"job": "Platte", "kind": "copy", "name": "Platte 2"})).unwrap();
    assert_eq!((copied["job"].as_str(), copied["copied_from"].as_str()), (Some("Platte 2"), Some("Platte")));
    let (a, mut b) = (folder.job("Platte"), folder.job("Platte 2"));
    assert_eq!(b["name"], "Platte 2");
    b["name"] = json!("Platte");
    assert_eq!(a, b, "everything but the name is the same");
    // A name in use (in any case), an empty one or a file name FCam can't keep is refused.
    for (name, needle) in [("platte", "schon einen Job `Platte`"), ("", "fehlt"), ("a/b", "einfacher Name")] {
        let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "copy", "name": name})).unwrap_err();
        assert_eq!(e.field, "name", "{name}");
        assert!(e.reason.contains(needle), "{name}: {}", e.reason);
    }
    let renamed = run(&mut folder, "job", json!({"job": "Platte 2", "kind": "rename_job", "name": "Deckel"})).unwrap();
    assert_eq!(renamed["renamed_from"], "Platte 2");
    let shown = run(&mut folder, "overview", json!({"data": true})).unwrap();
    let names: Vec<&str> = shown["data"]["jobs"].as_array().unwrap().iter().map(|j| j["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Deckel", "Platte"]);
    assert_eq!(folder.job("Deckel")["setups"].as_array().unwrap().len(), 2);
}

/// A mill of the machine list, ±300 × ±200 mm, Z −100 to 0, posting for `post`.
fn a_machine(folder: &mut Folder, name: &str, post: &str, x: f64) {
    let machine = json!({
        "name": name, "kind": "mill", "x_min": -x, "x_max": x, "y_min": -200.0, "y_max": 200.0, "z_min": -100.0, "z_max": 0.0,
        "spindle_min": 1000.0, "spindle_max": 24000.0, "max_feed": 5000.0, "post": post,
        "folder": r"C:\CNC\Routron", "program_ending": "nc"
    });
    run(folder, "machine", machine).unwrap();
}

#[test]
fn a_job_runs_on_a_machine_of_the_list_and_its_programs_are_checked_against_it() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    a_machine(&mut folder, "Routron", "grbl", 300.0);
    a_machine(&mut folder, "Klein", "linuxcnc", 1.0);
    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "machine", "machine": "Laser"})).unwrap_err();
    assert_eq!(e.field, "machine");
    assert!(e.reason.contains("keine Maschine `Laser`") && e.reason.contains("`Routron`"), "{}", e.reason);
    let listed = run(&mut folder, "job", json!({"job": "Platte", "kind": "machine", "machine": "routron"})).unwrap();
    assert_eq!(listed["machine"], "Routron", "by its own spelling");
    assert_eq!(listed["setup"]["post"], "grbl", "every setup takes its control");
    assert!(listed["tree"][0].as_str().unwrap().ends_with("Maschine Routron"), "{}", listed["tree"]);
    // Its ending, its folder for FCam-Fenster.
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap();
    assert_eq!(posted["program_file"], "Platte.nc");
    assert_eq!(posted["machine"], "Routron");
    assert_eq!(posted["machine_folder"], r"C:\CNC\Routron");
    // Another control is refused while the job runs on it; leaving the post out keeps its own.
    let e = run(&mut folder, "setup", json!({"job": "Platte", "post": "linuxcnc"})).unwrap_err();
    assert_eq!(e.field, "post");
    assert!(e.reason.contains("Maschine `Routron`"), "{}", e.reason);
    run(&mut folder, "setup", json!({"job": "Platte", "name": "Unten"})).unwrap();
    assert_eq!(folder.job("Platte")["setups"][1]["post"], "grbl");
    // A setup chooses its own machine; a machine 2 mm wide can't run the plate.
    run(&mut folder, "setup", json!({"job": "Platte", "name": "Aufspannung 1", "machine": "Klein", "post": "grbl"})).unwrap();
    let saved = folder.job("Platte");
    assert_eq!(saved["setups"][0]["post"], "linuxcnc", "choosing the machine takes its control");
    assert_eq!(saved["setups"][0]["machine"], "Klein", "the setup's own");
    assert_eq!(saved["machine"], "Routron", "the job keeps its machine");
    assert!(saved["setups"][1].get("machine").is_none() && saved["setups"][1]["post"] == "grbl", "the other setup stays on the job's");
    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "setup": "Aufspannung 1", "save": false})).unwrap_err();
    assert!(e.reason.contains("Maschine `Klein`") && e.reason.contains("entlang X"), "{}", e.reason);
    // Changing the job's machine leaves a setup with its own machine as it is.
    a_machine(&mut folder, "Gross", "mach3", 300.0);
    run(&mut folder, "job", json!({"job": "Platte", "kind": "machine", "machine": "Gross"})).unwrap();
    let saved = folder.job("Platte");
    assert_eq!((saved["setups"][0]["post"].as_str(), saved["setups"][1]["post"].as_str()), (Some("linuxcnc"), Some("mach3")));
    // `job` puts the setup back on the job's machine, with its control.
    let listed = run(&mut folder, "job", json!({"job": "Platte", "kind": "setup_machine", "setup": "Aufspannung 1", "machine": "job"})).unwrap();
    assert!(listed["setups"][0]["machine"].is_null() && listed["setups"][0]["runs_on"] == "Gross", "{listed}");
    assert_eq!(folder.job("Platte")["setups"][0]["post"], "mach3");
    let listed = run(&mut folder, "job", json!({"job": "Platte", "kind": "setup_machine", "setup": "Aufspannung 1", "machine": "klein"})).unwrap();
    assert_eq!(listed["setups"][0]["machine"], "Klein");
    run(&mut folder, "job", json!({"job": "Platte", "kind": "setup_machine", "setup": "Aufspannung 1", "machine": ""})).unwrap();
    // Without a machine the job is as before.
    let listed = run(&mut folder, "job", json!({"job": "Platte", "kind": "machine", "machine": ""})).unwrap();
    assert!(listed["machine"].is_null());
    assert!(folder.job("Platte").get("machine").is_none(), "not written when none");
    run(&mut folder, "setup", json!({"job": "Platte", "name": "Aufspannung 1", "post": "linuxcnc"})).unwrap();
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "setup": "Aufspannung 1", "save": false})).unwrap();
    assert_eq!(posted["program_file"], "Platte Aufspannung 1.ngc");
}

#[test]
fn a_machine_with_its_own_folder_gets_the_program_and_the_sheet_there_too() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let cam = |folder: &Folder| folder.files.keys().filter(|(g, _)| g == "cam").map(|(_, p)| p.clone()).collect::<Vec<_>>();
    // A folder name: the plugin writes a copy into `cam/<folder>/`, the program and its sheet.
    let fraese = json!({"name": "Fräse", "kind": "mill", "post": "linuxcnc", "folder": "Fräse"});
    run(&mut folder, "machine", fraese).unwrap();
    run(&mut folder, "job", json!({"job": "Platte", "kind": "machine", "machine": "Fräse"})).unwrap();
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    assert_eq!((posted["file"].as_str(), posted["sheet"].as_str()), (Some("Platte.ngc"), Some("Platte.einrichteblatt.html")), "{posted}");
    assert_eq!(posted["machine_file"], "Fräse/Platte.ngc", "{posted}");
    assert_eq!(posted["machine_sheet"], "Fräse/Platte.einrichteblatt.html", "{posted}");
    let written = cam(&folder);
    assert!(written.contains(&"Fräse/Platte.ngc".to_owned()) && written.contains(&"Platte.ngc".to_owned()), "{written:?}");
    assert_eq!(folder.files[&("cam".into(), "Fräse/Platte.ngc".into())], folder.files[&("cam".into(), "Platte.ngc".into())], "the same text");
    assert!(posted.get("sheet_html").is_none() && posted.get("copy_to").is_none(), "nothing internal in the reply");
    // A whole path is outside the grant: the reply carries the sheet for FCam-Fenster.
    folder.files.retain(|(g, p), _| g != "cam" || !p.starts_with("Fräse/"));
    a_machine(&mut folder, "Routron", "linuxcnc", 300.0);
    run(&mut folder, "job", json!({"job": "Platte", "kind": "machine", "machine": "Routron"})).unwrap();
    for save in [true, false] {
        let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "save": save})).unwrap();
        assert_eq!(posted["machine_folder"], r"C:\CNC\Routron");
        assert_eq!(posted["sheet_file"], "Platte.einrichteblatt.html", "{posted}");
        assert!(posted["sheet_html"].as_str().unwrap().contains("Einrichteblatt Platte.nc"), "save {save}");
        assert!(posted.get("machine_file").is_none());
    }
    assert!(!cam(&folder).iter().any(|p| p.contains('/') || p.contains('\\')), "nothing outside the cam folder itself");
    // A machine without a folder of its own writes only into `cam`, and the reply has no sheet.
    run(&mut folder, "machine", json!({"name": "Ohne", "kind": "mill", "post": "linuxcnc"})).unwrap();
    run(&mut folder, "job", json!({"job": "Platte", "kind": "machine", "machine": "Ohne"})).unwrap();
    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    assert!(posted.get("sheet_html").is_none() && posted.get("machine_file").is_none(), "{posted}");
    assert!(!cam(&folder).iter().any(|p| p.contains('/')));
}

#[test]
fn a_tool_gets_a_new_number_and_its_operations_follow_while_the_library_stays() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "length": 20}))).unwrap();
    let ops = |folder: &Folder| -> Vec<u64> {
        folder.job("Platte")["setups"][0]["operations"].as_array().unwrap().iter().map(|o| o["params"]["tool_number"].as_u64().unwrap_or(1)).collect()
    };
    assert_eq!(ops(&folder), [1, 1]);
    // The library has its own T1, which stays as it is.
    run(&mut folder, "tool", json!({"ziel": "library", "number": 1, "kind": "flat_endmill", "diameter": 10, "flute_length": 25})).unwrap();
    let library = folder.files[&("cam".into(), crate::library::TOOLS_FILE.into())].clone();
    let renumber = |number: u32, to: Value| json!({"job": "Platte", "action": "renumber", "number": number, "to_number": to});
    let done = run(&mut folder, "tool", renumber(1, json!(5))).unwrap();
    assert_eq!(done["renumbered"], json!({"from": 1, "to": 5, "operations": ["1", "2"]}));
    assert_eq!(ops(&folder), [5, 5], "both operations follow");
    let tools: Vec<u64> = folder.job("Platte")["tools"].as_array().unwrap().iter().map(|t| t["number"].as_u64().unwrap()).collect();
    assert_eq!(tools, [2, 5]);
    assert_eq!(folder.job("Platte")["tools"][1]["diameter"], 6.0, "the same tool under its new number");
    assert_eq!(folder.files[&("cam".into(), crate::library::TOOLS_FILE.into())], library, "the library is untouched");
    run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap();
    // Refused: a number the job has, the same number, none, a tool the job does not have.
    for (number, to, field, says) in [
        (5, json!(2), "to_number", "T2 gibt es schon"),
        (5, json!(5), "to_number", "schon diese Nummer"),
        (5, Value::Null, "to_number", "welche neue Nummer"),
        (9, json!(3), "number", "T9 ist nicht im Job"),
    ] {
        let e = run(&mut folder, "tool", renumber(number, to)).unwrap_err();
        assert_eq!(e.field, field);
        assert!(e.reason.contains(says), "{}", e.reason);
    }
    // A machine's tool set: the setups on it follow, and T`to` must be free in their jobs too.
    run(&mut folder, "machine", json!({"name": "Fräse", "kind": "mill", "post": "linuxcnc"})).unwrap();
    run(&mut folder, "tool", json!({"ziel": "machine", "machine": "Fräse", "number": 3, "kind": "flat_endmill", "diameter": 4, "flute_length": 12}))
        .unwrap();
    run(&mut folder, "job", json!({"job": "Platte", "kind": "machine", "machine": "Fräse"})).unwrap();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "tool_number": 3}))).unwrap();
    let e = run(&mut folder, "tool", json!({"ziel": "machine", "machine": "Fräse", "action": "renumber", "number": 3, "to_number": 5})).unwrap_err();
    assert!(e.reason.contains("T5 gibt es schon im Job `Platte`"), "{}", e.reason);
    let e = run(&mut folder, "tool", renumber(5, json!(3))).unwrap_err();
    assert!(e.reason.contains("Werkzeugsatz von `Fräse`"), "{}", e.reason);
    let e = run(&mut folder, "tool", renumber(3, json!(7))).unwrap_err();
    assert!(e.reason.contains("Ziel „Maschine“"), "{}", e.reason);
    let done = run(&mut folder, "tool", json!({"ziel": "machine", "machine": "fräse", "action": "renumber", "number": 3, "to_number": 7})).unwrap();
    assert_eq!(done["renumbered"]["operations"], json!(["3 in „Aufspannung 1“ von Job „Platte“"]));
    assert_eq!(done["tools"][0]["number"], 7);
    assert_eq!(ops(&folder), [5, 5, 7]);
    run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap();
    // The library's own: only the list.
    let done = run(&mut folder, "tool", json!({"ziel": "library", "action": "renumber", "number": 1, "to_number": 4})).unwrap();
    assert_eq!(done["renumbered"]["to"], 4);
    assert_eq!(crate::library::load(&mut folder).unwrap().tools[0].number, 4);
    assert_eq!(ops(&folder), [5, 5, 7]);
}

#[test]
fn mm_matches_the_formatter() {
    use super::{mm, mm_formatted};
    let mut values = vec![0.0, -0.0, 0.0004, -0.0004, 0.0625, 0.1875, 2.5, -2.5, 0.1 + 0.2, 12000.0, 1e14, -1e14, 1e16, f64::NAN, f64::INFINITY];
    for i in -20_000..20_000 {
        values.push(f64::from(i) / 1000.0);
        values.push(f64::from(i) * 0.0137);
        values.push(f64::from(i) / 7.0);
    }
    for v in values {
        assert_eq!(mm(v), mm_formatted(v), "{v:?}");
    }
}

/// FCam 0.49.0: the program of a setup on a machine with macros moves out of the work in machine
/// coordinates before each tool change, comes back across first, and parks at the end.
#[test]
fn a_machines_macros_go_into_its_programs() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    a_machine(&mut folder, "Routron", "linuxcnc", 300.0);
    run(&mut folder, "job", json!({"job": "Platte", "kind": "machine", "machine": "Routron"})).unwrap();
    let gcode = |folder: &mut Folder| {
        let posted = run(folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap();
        posted["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_owned()).collect::<Vec<_>>().join("\n")
    };
    let plain = gcode(&mut folder);
    assert!(!plain.contains("G53"), "{plain}");
    let mut routron = crate::job::machine_named(&mut folder, "Routron").map(|e| crate::machines::form(&e)).unwrap();
    routron["tool_change_macro"] = json!("G53 G0 Z0");
    routron["park_macro"] = json!("G53 G0 Z0 | G53 G0 X500 Y-200");
    run(&mut folder, "machine", routron).unwrap();
    let out = gcode(&mut folder);
    let change = out.find("G53 G0 Z0\nM5\nT1 M6\n").unwrap_or_else(|| panic!("out before the tool change:\n{out}"));
    assert!(out.ends_with("G0 Z10\nM5\nG53 G0 Z0\nG53 G0 X500 Y-200\nM30"), "parks at the end:\n{out}");
    // After the tool change: across first, then down.
    let after = &out[change..];
    let first_xy = after.lines().position(|l| l.starts_with("G0 X")).unwrap();
    let first_z = after.lines().position(|l| l.starts_with("G0 Z")).unwrap();
    assert!(first_xy < first_z, "{after}");
}

#[test]
fn a_facing_that_starts_at_the_stock_top_follows_the_stock() {
    // FCam 0.54: "Start bei Rohteil-Oberkante", "Ende bei Fläche". The zero sits on the stock's
    // top, so the face (Z40 in the model) lies as deep below it as the stock reaches above it.
    let mut model = CrossBore::default();
    let setup = |margin: f64| json!({"job": "Block", "new": true, "post": "linuxcnc", "stock_margin_sides": true, "stock_margin_z_max": margin});
    let face = json!({"job": "Block", "add": false, "body": "B", "start": "stock", "end": "face", "stepdown": 5, "tool_number": 1});
    let tool = json!({"job": "Block", "number": 1, "kind": "flat_endmill", "diameter": 20, "flute_length": 30, "feed": 800, "spindle_rpm": 6000});
    let mut deepest = Vec::new();
    for margin in [2.0, 3.0] {
        run_with(&mut model, "setup", setup(margin));
        run_with(&mut model, "tool", tool.clone());
        let shown = run_with(&mut model, "model-face", face.clone());
        let z = words(&lines(&shown), 'Z');
        deepest.push(z.iter().copied().fold(f64::INFINITY, f64::min));
    }
    assert!((deepest[0] + 2.0).abs() < 1e-6 && (deepest[1] + 3.0).abs() < 1e-6, "{deepest:?}");
}

#[test]
fn plan_setup_plans_the_same_moves_the_posted_program_runs() {
    // DATA-01: the shared seam plans exactly what the post runs. Every move endpoint of the
    // planned operation appears as a word of the posted G-code, and vice versa.
    let mut plate = plate_job(json!({}));
    let job = super::load(&mut plate, "Platte").unwrap();
    let planned = super::plan_setup(&mut plate, &job, 0).unwrap();
    assert_eq!(planned.operations.len(), 1);
    let op = &planned.operations[0];
    assert!(!op.skip && op.result.as_ref().map(|r| r.is_ok()) == Some(true));
    let planned_op = op.result.as_ref().unwrap().as_ref().unwrap();
    let mut targets: Vec<[f64; 3]> = Vec::new();
    for o in &planned_op.program.operations {
        for m in &o.path.moves {
            if let Some(t) = m.target() {
                targets.push([t.x, t.y, t.z]);
            }
        }
    }
    assert!(!targets.is_empty());
    let posted = run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    let gcode = lines(&posted);
    for axis in ['X', 'Y', 'Z'] {
        let posted_words = words(&gcode, axis);
        // The planned path is already in work coordinates, like the posted words.
        let idx = match axis {
            'X' => 0,
            'Y' => 1,
            _ => 2,
        };
        let planned_words: Vec<f64> = targets.iter().map(|t| t[idx]).collect();
        for w in &planned_words {
            assert!(posted_words.iter().any(|p| (p - w).abs() < 1e-6), "{axis}{w} of the planned path is in the posted program");
        }
    }
    // A second planning runs identically: the seam is deterministic against the same model.
    let again = super::plan_setup(&mut plate, &job, 0).unwrap();
    let a = &planned.operations[0].result.as_ref().unwrap().as_ref().unwrap().program;
    let b = &again.operations[0].result.as_ref().unwrap().as_ref().unwrap().program;
    assert_eq!(format!("{a:?}"), format!("{b:?}"));
}

#[test]
fn plan_setup_keeps_skipped_operations_and_reports_a_failing_one_in_place() {
    let mut plate = plate_job(json!({}));
    // Skip the only operation, add a broken one: the seam lists both, plans neither hard.
    run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "skip", "number": 1})).unwrap();
    // A second operation, then its tool number broken in the stored job: the seam reports the
    // failure in its own place instead of stopping the others.
    run_plate(&mut plate, "hole-pattern", json!({"job": "Platte", "at": "5, 5", "depth": 8, "tool_number": 1})).unwrap();
    let mut stored = plate.folder.job("Platte");
    stored["setups"][0]["operations"][1]["params"]["tool_number"] = json!(99);
    plate.folder.storage.put_job("Platte", stored);
    let job = super::load(&mut plate, "Platte").unwrap();
    let planned = super::plan_setup(&mut plate, &job, 0).unwrap();
    assert_eq!(planned.operations.len(), 2);
    assert!(planned.operations[0].skip && planned.operations[0].result.is_none());
    assert!(!planned.operations[1].skip);
    let err = match &planned.operations[1].result {
        Some(Err(e)) => e,
        Some(Ok(_)) => panic!("expected a planning error, got a plan"),
        None => panic!("expected a planning error, got none"),
    };
    assert!(err.reason.contains("T99"), "{}", err.reason);
    // The post refuses on that operation, named, and writes nothing.
    let e = run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap_err();
    assert!(e.reason.contains("Bearbeitung 2") && e.reason.contains("T99"), "{e:?}");
}

#[test]
fn op_detail_names_the_height_semantics_of_start_and_end() {
    // UX-03/H-01: an operation says where its bottom and its start are, once.
    let params = json!({"start": "stock", "end": "depth", "depth": 5.0});
    let summary = super::OpSummary::of(params.as_object().unwrap());
    assert_eq!(summary.detail("sketch"), " · Boden 5 mm unter dem Start · Start Rohteil-Oberkante");
    let params = json!({"start": "value", "start_offset": 2.0, "top": 10.0, "end": "depth", "depth": 3.0});
    let summary = super::OpSummary::of(params.as_object().unwrap());
    assert_eq!(summary.detail("sketch"), " · Boden Z 7 (3 mm unter dem Start) · Start Z 10");
    // Without start/end the plain depth stands, as before.
    let params = json!({"depth": 5.0, "stepdown": 2.5});
    let summary = super::OpSummary::of(params.as_object().unwrap());
    assert_eq!(summary.detail("sketch"), " · Tiefe 5 · Zustellung 2,5");
}

#[test]
fn the_overview_names_missing_prerequisites_on_the_setup_and_the_operation() {
    let mut plate = plate_job(json!({}));
    // Break the operation's tool and point the job at a machine that is not in the list.
    let mut stored = plate.folder.job("Platte");
    stored["setups"][0]["operations"][0]["params"]["tool_number"] = json!(99);
    stored["machine"] = json!("Geist");
    plate.folder.storage.put_job("Platte", stored);
    let shown = run_plate(&mut plate, "overview", json!({"data": true})).unwrap();
    let setup = &shown["data"]["jobs"][0]["setups"][0];
    assert!(setup["problems"].as_array().unwrap().iter().any(|p| p.as_str().unwrap().contains("Geist")), "{setup}");
    let problem = setup["operations"][0]["problem"].as_str().unwrap_or_default();
    assert!(problem.contains("T99"), "{problem}");
    // A healthy job lists no problems.
    let mut plate = plate_job(json!({}));
    let shown = run_plate(&mut plate, "overview", json!({"data": true})).unwrap();
    let setup = &shown["data"]["jobs"][0]["setups"][0];
    assert_eq!(setup["problems"], json!([]), "{setup}");
    assert!(setup["operations"][0].get("problem").is_none(), "{}", setup["operations"][0]);
}

#[test]
fn prerequisite_codes_match_their_english_fallback_and_effective_tool() {
    let mut plate = plate_job(json!({}));
    let job = super::load(&mut plate, "Platte").unwrap();
    let mut setup = job.setups[0].clone();
    setup.machine = Some("Missing mill".into());
    setup.operations.clear();
    let problems = super::setup_problems(&job, &setup);
    assert_eq!(problems.len(), 2);
    assert_eq!(problems[0].1, json!({"code":"missing_machine", "machine":"Missing mill"}));
    assert!(problems[0].0.starts_with("Machine \"Missing mill\""));
    assert_eq!(problems[1].1, json!({"code":"no_operations"}));
    setup.machine = None;
    setup.operations = job.setups[0].operations.clone();
    for op in &mut setup.operations {
        op.skip = true;
    }
    let problems = super::setup_problems(&job, &setup);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].1, json!({"code":"all_skipped"}));
    let mut op = setup.operations[0].clone();
    op.params.insert("tool_number".into(), json!(99));
    let (text, detail) = super::op_problem(&job, &setup, &op).unwrap();
    assert!(text.starts_with("T99 is missing"));
    assert_eq!(detail, json!({"code":"missing_tool", "number":99}));
    let mut job = job;
    job.tools[0].kind = fcam_core::ToolKind::FlatEndmill;
    op.params.insert("tool_number".into(), json!(job.tools[0].number));
    let (text, detail) = super::op_problem(&job, &setup, &op).unwrap();
    assert!(text.contains("has kind flat_endmill"));
    assert_eq!(detail["code"], "unsuitable_tool");
    assert_eq!(detail["actual"], "flat_endmill");
    assert!(detail["expected"].as_array().unwrap().contains(&json!("drill")));
}

/// The posted program's motion blocks in order: (G number, target X/Y/Z, arc centre I/J when
/// given, modal feed F), with modal G and modal position tracked, as a controller reads them.
fn motion_blocks(lines: &[String]) -> Vec<(u8, [f64; 3], Option<(f64, f64)>, Option<f64>)> {
    let mut g = 0u8;
    let mut pos = [0.0; 3];
    let mut feed = None;
    let mut out = Vec::new();
    for line in lines {
        let line = line.trim_start();
        if line.starts_with('(') || line.starts_with(';') || line.is_empty() {
            continue;
        }
        let word = |letter: char| -> Option<f64> { line.split_whitespace().find_map(|w| w.strip_prefix(letter)?.parse::<f64>().ok()) };
        if let Some(gv) = word('G') {
            let v = gv as u8;
            if (0..=4).contains(&v) {
                g = v;
            }
        }
        if let Some(f) = word('F') {
            feed = Some(f);
        }
        let ij = match (word('I'), word('J')) {
            (Some(i), Some(j)) => Some((i, j)),
            _ => None,
        };
        for (a, letter) in [(0, 'X'), (1, 'Y'), (2, 'Z')] {
            if let Some(v) = word(letter) {
                pos[a] = v;
            }
        }
        if (0..=3).contains(&g) && line.split_whitespace().any(|w| "XYZIJ".contains(w.chars().next().unwrap_or(' '))) {
            out.push((g, pos, ij, feed));
        }
    }
    out
}

#[test]
fn the_seams_moves_match_the_posted_program_block_for_block_in_order() {
    // DATA-01 proof: plan_setup's ordered moves (rapid/feed/arc with target and centre) are
    // exactly the posted program's G0/G1/G2/G3 blocks, in order.
    let mut folder = platte();
    let tool = json!({"job": "Platte", "number": 1, "kind": "flat_endmill", "diameter": 6, "flute_length": 20, "feed": 600, "spindle_rpm": 12000});
    run(&mut folder, "tool", tool).unwrap();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte", "stepdown": 2.5, "depth": 5}))).unwrap();
    let job = super::load(&mut folder, "Platte").unwrap();
    let planned = super::plan_setup(&mut folder, &job, 0).unwrap();

    // The planned moves in order, with kind, target, arc centre and feed.
    let mut moves: Vec<(char, [f64; 3], Option<[f64; 2]>, Option<f64>)> = Vec::new();
    for op in &planned.operations {
        let planned_op = op.result.as_ref().unwrap().as_ref().unwrap();
        for o in &planned_op.program.operations {
            let mut from = [0.0; 3];
            for m in &o.path.moves {
                match m {
                    fcam_core::Move::Rapid { to } => moves.push(('R', [to.x, to.y, to.z], None, None)),
                    fcam_core::Move::Feed { to, feed } => moves.push(('F', [to.x, to.y, to.z], None, Some(*feed))),
                    fcam_core::Move::Arc { to, center, ccw, feed } => {
                        moves.push((if *ccw { 'A' } else { 'a' }, [to.x, to.y, to.z], Some([center.x, center.y]), Some(*feed)))
                    }
                    fcam_core::Move::Dwell { .. } => moves.push(('D', from, None, None)),
                }
                if let Some(t) = m.target() {
                    from = [t.x, t.y, t.z];
                }
            }
        }
    }
    assert!(
        moves.iter().any(|m| m.0 == 'R') && moves.iter().any(|m| m.0 == 'F') && moves.iter().any(|m| m.0 == 'A' || m.0 == 'a'),
        "rapids, feeds and arcs: {moves:?}"
    );

    let posted = run(&mut folder, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    let blocks = motion_blocks(&lines(&posted));
    // The post opens with a rapid to the program's start from the machine origin; align there.
    let first = moves[0].1;
    let start = blocks
        .iter()
        .position(|(g, t, _, _)| *g == 0 && (0..3).all(|a| (t[a] - first[a]).abs() < 0.001))
        .unwrap_or_else(|| panic!("no posted block at the first planned move {first:?}: {blocks:?}"));
    let blocks = &blocks[start..];
    assert_eq!(blocks.len(), moves.len(), "one posted motion block per planned move, in order:\n{blocks:?}\n{moves:?}");
    let mut prev = [0.0; 3];
    for (block, m) in blocks.iter().zip(&moves) {
        let (g, target, ij, posted_feed) = block;
        let (kind, mtarget, center, feed) = m;
        let expected_g = match kind {
            'R' => 0,
            'F' => 1,
            'A' => 3,
            'a' => 2,
            _ => continue,
        };
        assert_eq!(*g, expected_g, "move {m:?} posted as G{g}");
        for a in 0..3 {
            assert!((target[a] - mtarget[a]).abs() < 0.001, "G{g} axis {a}: posted {} planned {}", target[a], mtarget[a]);
        }
        if let (Some(ij), Some(c)) = (ij, center) {
            // I/J are the arc centre relative to the move's start, as the post writes them.
            assert!(
                (prev[0] + ij.0 - c[0]).abs() < 0.001 && (prev[1] + ij.1 - c[1]).abs() < 0.001,
                "arc centre: I{}/J{} from {:?} vs {c:?}",
                ij.0,
                ij.1,
                prev
            );
        }
        if let Some(feed) = feed {
            // The post writes the feed in its own decimals (one here), so allow the rounding.
            let posted = posted_feed.unwrap_or_else(|| panic!("move {m:?} has no posted feed in its block"));
            assert!((posted - feed).abs() <= 0.05 + 1e-9, "feed: posted {posted} planned {feed} for {m:?}");
        }
        prev = *target;
    }
}

/// FCam 0.59.0: no operation cuts deeper under the stock's bottom than a breakthrough, in the
/// dialog's run and when the job is planned (post, view): below lie the table and the vice.
#[test]
fn no_operation_cuts_into_the_table_under_the_stock() {
    // The plate's box is the stock, Z0…25; the zero on its top, so the stock's bottom is work Z−25.
    let mut plate = plate_job(json!({"zero": "model_box", "box_z": "max"}));
    let mill = json!({"job": "Platte", "number": 3, "kind": "flat_endmill", "diameter": 6, "flute_length": 40, "feed": 600, "spindle_rpm": 12000});
    run_plate(&mut plate, "tool", mill).unwrap();
    let contour =
        |depth: f64| json!({"job": "Platte", "kind": "contour", "length": 40, "width": 30, "depth": depth, "stepdown": 5, "tool_number": 3});
    // 1 mm into the board under the part is a cut through: allowed.
    run_plate(&mut plate, "rect", contour(26.0)).unwrap();
    // 2 mm is not: refused on the depth, with the heights in the reason, and nothing is added.
    let e = run_plate(&mut plate, "rect", contour(27.0)).unwrap_err();
    assert_eq!(e.field, "depth");
    assert!(e.reason.contains("Z -27") && e.reason.contains("2 mm unter der Rohteil-Unterkante Z -25"), "{}", e.reason);
    assert_eq!(plate.folder.job("Platte")["setups"][0]["operations"].as_array().unwrap().len(), 2);
    // A drill may go its point further: T1 Ø5 has a 118° point of 1.5 mm.
    run_plate(&mut plate, "hole-pattern", json!({"job": "Platte", "at": "0, 0", "depth": 27.5, "tool_number": 1})).unwrap();
    let e = run_plate(&mut plate, "hole-pattern", json!({"job": "Platte", "at": "0, 0", "depth": 28, "tool_number": 1})).unwrap_err();
    assert_eq!(e.field, "depth", "{}", e.reason);
    // An operation kept from before is refused where the job is planned, in its own place.
    let mut job = plate.folder.job("Platte");
    job["setups"][0]["operations"][1]["params"]["depth"] = json!(30);
    plate.folder.storage.put_job("Platte", job);
    let e = run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap_err();
    assert!(e.reason.contains("Bearbeitung 2") && e.reason.contains("unter der Rohteil-Unterkante"), "{}", e.reason);
}

#[test]
fn a_cut_deeper_than_the_flutes_is_warned_not_refused() {
    // The plate's stock Z0…25 with the zero on its top; T3 has 10 mm of flutes.
    let mut plate = plate_job(json!({"zero": "model_box", "box_z": "max"}));
    let mill = json!({"job": "Platte", "number": 3, "kind": "flat_endmill", "diameter": 6, "flute_length": 10, "feed": 600, "spindle_rpm": 12000});
    run_plate(&mut plate, "tool", mill).unwrap();
    let contour =
        |depth: f64| json!({"job": "Platte", "kind": "contour", "length": 40, "width": 30, "depth": depth, "stepdown": 5, "tool_number": 3});
    let out = run_plate(&mut plate, "rect", contour(10.0)).unwrap();
    assert!(out.get("warnings").is_none(), "{:?}", out.get("warnings"));
    let out = run_plate(&mut plate, "rect", contour(15.0)).unwrap();
    let w = out["warnings"].to_string();
    assert!(w.contains("T3 schneidet 15 mm tief") && w.contains("nur 10 mm lang"), "{w}");
    // The job's program says it too, and is written all the same.
    let out = run_plate(&mut plate, "job", json!({"job": "Platte", "kind": "post"})).unwrap();
    assert!(out["warnings"].to_string().contains("T3 schneidet 15 mm tief"), "{}", out["warnings"]);
}

/// The lowest and the highest Z of the feed moves (G1, G2, G3, G81–G83) in a reply's G-code.
fn feed_z(reply: &Value) -> (f64, f64) {
    let mut feeding = false;
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for line in reply["gcode"].as_array().unwrap().iter().filter_map(Value::as_str) {
        for word in line.split_whitespace() {
            match word {
                "G0" | "G00" | "G80" => feeding = false,
                "G1" | "G01" | "G2" | "G02" | "G3" | "G03" | "G81" | "G82" | "G83" => feeding = true,
                _ => {}
            }
        }
        if feeding && let Some(z) = line.split_whitespace().find_map(|w| w.strip_prefix('Z')).and_then(|z| z.parse::<f64>().ok()) {
            low = low.min(z);
            high = high.max(z);
        }
    }
    (low, high)
}

#[test]
fn a_rectangle_and_a_hole_pattern_take_start_and_boden() {
    // The zero at the plate's bottom: the stock, Z0…25 in the model, is work Z0…25.
    let mut plate = Plate::default();
    run_plate(&mut plate, "setup", json!({"job": "Platte", "new": true, "zero": "model_box", "box_z": "min"})).unwrap();
    let drill = json!({"job": "Platte", "number": 1, "kind": "drill", "diameter": 5, "flute_length": 30, "feed": 150, "spindle_rpm": 3000});
    run_plate(&mut plate, "tool", drill).unwrap();
    let mill = json!({"job": "Platte", "number": 3, "kind": "flat_endmill", "diameter": 6, "flute_length": 40, "feed": 600, "spindle_rpm": 12000});
    run_plate(&mut plate, "tool", mill).unwrap();
    let rect = |extra: Value| with(json!({"job": "Platte", "kind": "contour", "length": 40, "width": 30, "tool_number": 3, "add": false}), extra);
    // Automatic start at the stock top, 5 mm down from it.
    let out = run_plate(&mut plate, "rect", rect(json!({"start": "stock", "end": "depth", "depth": 5}))).unwrap();
    assert_eq!(feed_z(&out).0, 20.0);
    // Through the part: its bottom less the breakthrough.
    let out = run_plate(&mut plate, "rect", rect(json!({"start": "stock", "end": "through", "breakthrough": 0.5}))).unwrap();
    assert_eq!(feed_z(&out).0, -0.5);
    // A bottom as work Z, from a start typed as work Z.
    let out = run_plate(&mut plate, "rect", rect(json!({"start": "value", "top": 25, "end": "value", "end_z": 12}))).unwrap();
    assert_eq!(feed_z(&out).0, 12.0);
    // A bottom not under the start is refused on "Boden Z", in the work Z both were given in.
    let e = run_plate(&mut plate, "rect", rect(json!({"start": "value", "top": 10, "end": "value", "end_z": 12}))).unwrap_err();
    assert_eq!(e.field, "end_z");
    assert!(e.reason.contains("Z 12") && e.reason.contains("Start Z 10"), "{}", e.reason);
    let e = run_plate(&mut plate, "rect", rect(json!({"start": "stock", "end": "value", "end_z": 30}))).unwrap_err();
    assert!(e.field == "end_z" && e.reason.contains("Start Z 25"), "{e:?}");
    // No face of their own.
    assert_eq!(run_plate(&mut plate, "rect", rect(json!({"start": "face", "end": "depth", "depth": 5}))).unwrap_err().field, "start");
    assert_eq!(run_plate(&mut plate, "rect", rect(json!({"start": "stock", "end": "below", "depth": 5}))).unwrap_err().field, "end");
    // The hole pattern alike: 8 mm deep from the stock top.
    let holes = json!({"job": "Platte", "at": "30, 10", "start": "stock", "end": "depth", "depth": 8, "tool_number": 1, "add": false});
    let out = run_plate(&mut plate, "hole-pattern", holes).unwrap();
    let (low, high) = feed_z(&out);
    assert!(low < 17.0 + 1e-9 && low > 15.0, "8 mm below Z25, with or without the point: {low}");
    assert!(high <= 30.0, "{high}");
    // Through the part: the drill's full diameter goes the breakthrough below it, so its tip
    // goes deeper by the point (Ø5 at 118°: 1.502 mm).
    let holes = json!({"job": "Platte", "at": "30, 10", "start": "stock", "end": "through", "breakthrough": 0.5, "tool_number": 1, "add": false});
    let low = feed_z(&run_plate(&mut plate, "hole-pattern", holes).unwrap()).0;
    let point = 2.5 / (59f64).to_radians().tan();
    assert!((low - (-0.5 - point)).abs() < 0.001, "{low}");
}

#[test]
fn a_rectangle_from_before_plans_as_it_did_when_its_form_is_applied_again() {
    // Up to 0.58 a rectangle had `top` (default 0) and `depth`; the form opens it with
    // "Start: Z-Wert" and "Boden: Tiefe unter Start", which plan the same moves.
    let mut plate = plate_job(json!({"zero": "model_box", "box_z": "max"}));
    let mill = json!({"job": "Platte", "number": 3, "kind": "flat_endmill", "diameter": 6, "flute_length": 40, "feed": 600, "spindle_rpm": 12000});
    run_plate(&mut plate, "tool", mill).unwrap();
    let old = json!({"job": "Platte", "kind": "pocket", "length": 40, "width": 30, "depth": 4, "stepdown": 2, "tool_number": 3, "add": false});
    let new = with(old.clone(), json!({"start": "value", "top": 0.0, "end": "depth"}));
    let (a, b) = (run_plate(&mut plate, "rect", old).unwrap(), run_plate(&mut plate, "rect", new).unwrap());
    assert_eq!(a["gcode"], b["gcode"]);
    let mut params = json!({"top": 3.0, "depth": 4.0}).as_object().unwrap().clone();
    crate::heights::legacy_choices("hole-pattern", &mut params);
    assert_eq!(Value::Object(params), json!({"top": 3.0, "depth": 4.0, "start": "value", "end": "depth"}));
}

/// FCam 0.60.0: the approach height comes from the machine and each setup may choose its own.
#[test]
fn the_approach_height_comes_from_the_machine_unless_the_setup_chooses() {
    let mut folder = platte();
    run(&mut folder, "rect", with(rect(), json!({"job": "Platte"}))).unwrap();
    let gcode = |folder: &mut Folder| {
        let posted = run(folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap();
        posted["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_owned()).collect::<Vec<_>>().join("\n")
    };
    // Without a machine: the program's highest move (the clearance, Z10).
    let plain = gcode(&mut folder);
    assert!(!plain.contains("G53") && plain.contains("G0 Z10\nG0 X"), "{plain}");
    // The machine says G53 G0 Z0: every operation comes from up there.
    a_machine(&mut folder, "Routron", "linuxcnc", 300.0);
    run(&mut folder, "job", json!({"job": "Platte", "kind": "machine", "machine": "Routron"})).unwrap();
    let mut routron = crate::job::machine_named(&mut folder, "Routron").map(|e| crate::machines::form(&e)).unwrap();
    assert_eq!(routron["approach"], "program");
    routron["approach"] = json!("machine_zero");
    run(&mut folder, "machine", routron.clone()).unwrap();
    let out = gcode(&mut folder);
    assert!(out.contains("G53 G0 Z0\nG0 X"), "{out}");
    // The setup opens with "wie die Maschine" and may choose a fixed height instead.
    let overview = run(&mut folder, "overview", json!({"data": true})).unwrap();
    assert_eq!(overview["data"]["jobs"][0]["setups"][0]["form"]["approach"], "machine", "{overview}");
    run(&mut folder, "setup", json!({"job": "Platte", "approach": "height", "approach_z": 40})).unwrap();
    let out = gcode(&mut folder);
    assert!(!out.contains("G53") && out.contains("G0 Z40\nG0 X"), "{out}");
    // Below the program's highest move: refused on the height, naming both.
    run(&mut folder, "setup", json!({"job": "Platte", "approach": "height", "approach_z": 5})).unwrap();
    let e = run(&mut folder, "job", json!({"job": "Platte", "kind": "post", "save": false})).unwrap_err();
    assert_eq!(e.field, "approach_z");
    assert!(e.reason.contains("Z 5") && e.reason.contains("Z 10"), "{}", e.reason);
    // A height needs its value; a change without the field keeps the setup's choice.
    assert_eq!(run(&mut folder, "setup", json!({"job": "Platte", "approach": "height"})).unwrap_err().field, "approach_z");
    run(&mut folder, "setup", json!({"job": "Platte", "approach": "machine"})).unwrap();
    run(&mut folder, "setup", json!({"job": "Platte", "coolant": true})).unwrap();
    assert!(gcode(&mut folder).contains("G53 G0 Z0\nG0 X"));
    // Heidenhain has no G53: a setup refuses it when it is applied, and so does the machine.
    let e = run(&mut platte(), "setup", json!({"job": "Platte", "approach": "machine_zero", "post": "heidenhain"})).unwrap_err();
    assert_eq!(e.field, "approach");
    routron["post"] = json!("heidenhain");
    assert_eq!(run(&mut folder, "machine", routron).unwrap_err().field, "approach");
}
