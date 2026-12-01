//! Library tools taken into a job, chosen for holes, listed with what they suit and taken in
//! together, against the recorded 120 × 80 plate of the model tests: through holes Ø6 (2), Ø8 (2)
//! and Ø12 (2, one through the boss), a blind Ø5 hole, and a hole across the plate FCam skips.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::job::READ_FILE;
use crate::library::TOOLS_FILE;
use crate::testhost::Storage;
use crate::{EntryError, Host, execute_with};

/// The plate with FCam's design data and a `cam` folder holding (or not) the tool library.
struct Shop {
    storage: Storage,
    replies: BTreeMap<String, Value>,
    library: Option<Vec<u8>>,
}

impl Host for Shop {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        if let Some(reply) = self.storage.handle(command, &args) {
            return reply;
        }
        self.replies.get(command).cloned().ok_or_else(|| EntryError::host(command, "not recorded"))
    }

    fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        match (&self.library, grant, path) {
            (Some(bytes), "cam", TOOLS_FILE) => Ok(bytes.clone()),
            _ => Err(EntryError::host(READ_FILE, format!("{grant}: {path}: no such file"))),
        }
    }

    fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
        assert_eq!(grant, "cam");
        // A posted job writes its program beside the library; only the library is kept.
        if path == TOOLS_FILE {
            self.library = Some(data.to_vec());
        }
        Ok(())
    }
}

fn shop() -> Shop {
    Shop { storage: Storage::default(), replies: crate::model::tests::plate_replies(), library: None }
}

fn run(host: &mut Shop, entry: &str, params: Value) -> Result<Value, EntryError> {
    execute_with(host, entry, &params.to_string()).map(|text| serde_json::from_str(&text).unwrap())
}

fn to_library(host: &mut Shop, number: u32, kind: &str, diameter: f64) {
    let t = json!({"ziel": "library", "number": number, "kind": kind, "diameter": diameter, "flute_length": 40, "feed": 200, "spindle_rpm": 3000});
    run(host, "tool", t).unwrap();
}

/// A job "Platte" with T1 a Ø6 end mill in the job only.
fn job(host: &mut Shop) {
    run(host, "setup", json!({"job": "Platte", "new": true})).unwrap();
    run(
        host,
        "tool",
        json!({"job": "Platte", "number": 1, "kind": "flat_endmill", "diameter": 6, "flute_length": 20, "feed": 600, "spindle_rpm": 12000}),
    )
    .unwrap();
}

fn numbers(host: &Shop) -> Vec<u64> {
    host.storage.job("Platte")["tools"].as_array().unwrap().iter().map(|t| t["number"].as_u64().unwrap()).collect()
}

#[test]
fn an_operation_naming_a_library_tool_takes_it_into_the_job() {
    let mut host = shop();
    to_library(&mut host, 5, "drill", 8.0);
    job(&mut host);
    let out = run(&mut host, "hole-pattern", json!({"job": "Platte", "x": 10, "y": 10, "depth": 5, "tool_number": 5})).unwrap();
    assert_eq!(out["tool"], json!({"number": 5, "from_library": true, "chosen": false}), "{out}");
    assert_eq!(numbers(&host), [1, 5]);
    // The job's own copy is used from now on; a number neither has is refused by name.
    let refused = run(&mut host, "hole-pattern", json!({"job": "Platte", "x": 10, "y": 10, "depth": 5, "tool_number": 9})).unwrap_err();
    assert_eq!(refused.field, "tool_number");
    assert!(refused.reason.contains("weder im Job `Platte` noch in der Werkzeugliste"), "{}", refused.reason);
}

#[test]
fn a_hole_operation_without_a_tool_chooses_the_drill_of_the_holes_size() {
    let mut host = shop();
    to_library(&mut host, 3, "drill", 6.0);
    to_library(&mut host, 4, "drill", 8.0);
    job(&mut host);
    let out = run(&mut host, "model-holes", json!({"job": "Platte", "body": "Body1", "diameter": 8})).unwrap();
    assert_eq!(out["tool"], json!({"number": 4, "from_library": true, "chosen": true}), "{out}");
    assert_eq!(numbers(&host), [1, 4]);
    // The operation records the tool, so the job's post cuts with the same drill.
    assert_eq!(host.storage.job("Platte")["setups"][0]["operations"][0]["params"]["tool_number"], 4);
    run(&mut host, "job", json!({"job": "Platte", "kind": "post"})).unwrap();

    // A drill of the right size in the job comes before the library's.
    run(&mut host, "tool", json!({"job": "Platte", "number": 9, "kind": "drill", "diameter": 6, "flute_length": 30})).unwrap();
    let out = run(&mut host, "model-holes", json!({"job": "Platte", "body": "Body1", "diameter": 6})).unwrap();
    assert_eq!(out["tool"]["number"], 9, "{out}");
    assert_eq!(numbers(&host), [1, 4, 9]);

    // No drill for the Ø12 holes anywhere: the refusal names what was tried and why.
    let refused = run(&mut host, "model-holes", json!({"job": "Platte", "body": "Body1", "diameter": 12})).unwrap_err();
    assert_eq!(refused.field, "tool_number");
    assert!(refused.reason.starts_with("keins der Werkzeuge T4 Ø8, T9 Ø6, T3 Ø6 passt"), "{}", refused.reason);
}

#[test]
fn a_smaller_drill_predrills_only_when_chosen_never_by_itself() {
    // Only a Ø6 drill for the Ø8 holes: the automatic choice does not take it, it would only
    // pre-drill them.
    let mut host = shop();
    to_library(&mut host, 3, "drill", 6.0);
    job(&mut host);
    let refused = run(&mut host, "model-holes", json!({"job": "Platte", "body": "Body1", "diameter": 8})).unwrap_err();
    assert_eq!(refused.field, "tool_number");
    assert!(refused.reason.contains("T3 Ø6 würde nur vorbohren"), "{}", refused.reason);
    // Chosen by the user it pre-drills them, with the warning.
    let out = run(&mut host, "model-holes", json!({"job": "Platte", "body": "Body1", "diameter": 8, "tool_number": 3})).unwrap();
    assert_eq!(out["predrill"], true, "{out}");
    assert!(out["warnings"][0].as_str().unwrap().contains("Ø6 ist kleiner als die Bohrungen Ø8"), "{out}");
    let name = |host: &Shop| host.storage.job("Platte")["setups"][0]["operations"][0]["name"].as_str().unwrap().to_owned();
    assert_eq!(name(&host), "Body1 predrill D6 for holes D8", "the tree shows it pre-drills");
    // Choosing the tool in the job: the Ø8 drill drills them to size and the name follows; back
    // to the Ø6 the reply warns again; a larger drill is refused.
    run(&mut host, "tool", json!({"job": "Platte", "number": 4, "kind": "drill", "diameter": 8, "flute_length": 40})).unwrap();
    run(&mut host, "tool", json!({"job": "Platte", "number": 5, "kind": "drill", "diameter": 10, "flute_length": 40})).unwrap();
    let set = |host: &mut Shop, tool: u32| run(host, "job", json!({"job": "Platte", "kind": "tool", "number": 1, "tool": tool}));
    let out = set(&mut host, 4).unwrap();
    assert!(out.get("warnings").is_none(), "{out}");
    assert_eq!(name(&host), "Body1 holes D8");
    let out = set(&mut host, 3).unwrap();
    assert!(out["warnings"][0].as_str().unwrap().starts_with("Vorbohren: T3 Ø6"), "{out}");
    assert_eq!(name(&host), "Body1 predrill D6 for holes D8");
    let e = set(&mut host, 5).unwrap_err();
    assert!(e.reason.contains("larger than the Ø8 holes"), "{}", e.reason);
    // A name the user gave stays.
    run(&mut host, "job", json!({"job": "Platte", "kind": "rename", "number": 1, "name": "Zentrierbohrungen"})).unwrap();
    set(&mut host, 4).unwrap();
    assert_eq!(name(&host), "Zentrierbohrungen");
}

#[test]
fn without_any_drill_the_hole_operation_says_to_define_one() {
    let mut host = shop();
    job(&mut host);
    let refused = run(&mut host, "model-holes", json!({"job": "Platte", "body": "Body1", "diameter": 8})).unwrap_err();
    assert_eq!(refused.field, "tool_number");
    assert!(refused.reason.contains("noch die Werkzeugliste hat ein Werkzeug der Art drill"), "{}", refused.reason);
}

#[test]
fn the_list_says_what_each_library_tool_suits() {
    let mut host = shop();
    to_library(&mut host, 1, "drill", 6.0);
    to_library(&mut host, 4, "drill", 8.0);
    to_library(&mut host, 7, "drill", 7.0);
    to_library(&mut host, 20, "flat_endmill", 10.0);
    job(&mut host);
    run(&mut host, "rect", json!({"job": "Platte", "kind": "contour", "length": 40, "width": 30, "depth": 5, "tool_number": 1})).unwrap();

    let out = run(&mut host, "tool", json!({"job": "Platte", "action": "list"})).unwrap();
    assert_eq!((out["count"].as_u64(), out["suitable"].as_u64()), (Some(4), Some(3)), "{out}");
    let lines: Vec<&str> = out["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    assert_eq!(
        lines,
        [
            "T1 drill Ø6 · Schneide 40 — passt: Bohrungen Ø6 (2) in Body1 · der Job hat unter T1 ein anderes Werkzeug",
            "T4 drill Ø8 · Schneide 40 — passt: Bohrungen Ø8 (2) in Body1",
            "T7 drill Ø7 · Schneide 40 — passt zu nichts in diesem Modell und Job",
            "T20 flat_endmill Ø10 · Schneide 40 — passt: Bohrung fräsen Ø12 (2) in Body1; Bearbeitung 1 „Rectangle contour“",
        ]
    );
    // Listing changes nothing.
    assert_eq!(numbers(&host), [1]);
}

#[test]
fn taking_the_suitable_tools_leaves_out_the_unsuited_and_a_clashing_number() {
    let mut host = shop();
    to_library(&mut host, 1, "drill", 6.0);
    to_library(&mut host, 4, "drill", 8.0);
    to_library(&mut host, 7, "drill", 7.0);
    to_library(&mut host, 20, "flat_endmill", 10.0);
    job(&mut host);
    let out = run(&mut host, "tool", json!({"job": "Platte", "action": "take_suitable"})).unwrap();
    assert_eq!(out["taken"], json!([4, 20]), "{out}");
    assert_eq!(out["clashes"], json!([1]));
    assert_eq!(numbers(&host), [1, 4, 20]);
    assert_eq!(host.storage.job("Platte")["tools"][0]["kind"], "flat_endmill", "the job's T1 stays");
    // Again: nothing new to take.
    let out = run(&mut host, "tool", json!({"job": "Platte", "action": "take_suitable"})).unwrap();
    assert_eq!(out["taken"], json!([]));
    // An action with take or remove is refused.
    assert_eq!(run(&mut host, "tool", json!({"job": "Platte", "action": "list", "take": true})).unwrap_err().field, "action");
}

#[test]
fn a_host_without_the_cam_folder_has_an_empty_library() {
    // The dialog's dry-run preview has no folders: a job tool still works, a missing one is
    // refused as before.
    struct Bare(Storage, BTreeMap<String, Value>);
    impl Host for Bare {
        fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
            if let Some(reply) = self.0.handle(command, &args) {
                return reply;
            }
            self.1.get(command).cloned().ok_or_else(|| EntryError::host(command, "not recorded"))
        }
    }
    let mut host = Bare(Storage::default(), crate::model::tests::plate_replies());
    let run = |host: &mut Bare, entry: &str, params: Value| execute_with(host, entry, &params.to_string());
    run(&mut host, "setup", json!({"job": "Platte", "new": true})).unwrap();
    run(&mut host, "tool", json!({"job": "Platte", "number": 2, "kind": "drill", "diameter": 8, "flute_length": 30})).unwrap();
    let out: Value = serde_json::from_str(&run(&mut host, "model-holes", json!({"job": "Platte", "body": "Body1", "diameter": 8})).unwrap()).unwrap();
    assert_eq!(out["tool"]["number"], 2, "{out}");
    assert_eq!(run(&mut host, "hole-pattern", json!({"job": "Platte", "depth": 5, "tool_number": 3})).unwrap_err().field, "tool_number");
}
