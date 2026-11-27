//! The tool library against an in-memory `cam` folder: hand-worked tools, and a test host that
//! answers a missing file exactly like SolidCraft (a `files.read-file` error whose reason says
//! "no such file").

use std::collections::BTreeMap;

use fcam_core::{CuttingData, Tool, ToolKind};
use serde_json::Value;

use crate::job::{CAM_GRANT, READ_FILE};
use crate::{EntryError, Host};

use super::{MAX_LIBRARY_TOOLS, TOOLS_FILE, ToolLibrary, define, load, remove, save, take};

#[derive(Default)]
struct Folder {
    files: BTreeMap<(String, String), Vec<u8>>,
    /// When set, every read fails with this reason, as a permission problem would.
    read_error: Option<String>,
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
        if let Some(reason) = &self.read_error {
            return Err(EntryError::host(READ_FILE, reason.clone()));
        }
        self.files.get(&(grant.into(), path.into())).cloned().ok_or_else(|| EntryError::host(READ_FILE, "path: no such file or directory"))
    }
}

impl Folder {
    /// The written library as text.
    fn text(&self) -> String {
        let bytes = self.files.get(&(CAM_GRANT.into(), TOOLS_FILE.into())).expect("the library was written");
        String::from_utf8(bytes.clone()).expect("the library is UTF-8")
    }

    /// Puts `text` in the folder as the tool library.
    fn put(&mut self, text: &str) {
        self.files.insert((CAM_GRANT.into(), TOOLS_FILE.into()), text.as_bytes().to_vec());
    }

    fn wrote(&self) -> bool {
        self.files.contains_key(&(CAM_GRANT.into(), TOOLS_FILE.into()))
    }
}

/// A flat end mill of `diameter` (mm) with a 20 mm flute.
fn endmill(number: u32, diameter: f64) -> Tool {
    Tool::new(number, ToolKind::FlatEndmill, diameter, 20.0)
}

/// A library holding `tools`.
fn library(tools: Vec<Tool>) -> ToolLibrary {
    ToolLibrary { format: "fcam-tools".into(), version: 1, tools }
}

#[test]
fn a_missing_file_is_an_empty_library() {
    let mut folder = Folder::default();
    let lib = load(&mut folder).expect("a missing file loads as an empty library");
    assert_eq!(lib.format, "fcam-tools");
    assert_eq!(lib.version, 1);
    assert!(lib.tools.is_empty());
}

#[test]
fn any_other_read_error_stays_an_error() {
    let mut folder = Folder { read_error: Some("permission denied: files:cam: no grant".into()), ..Folder::default() };
    let err = load(&mut folder).expect_err("a permission problem is not an empty library");
    assert_eq!(err.command.as_deref(), Some(READ_FILE));
    assert!(err.reason.contains("permission denied"), "{}", err.reason);
}

#[test]
fn round_trip_through_the_file() {
    let mut folder = Folder::default();
    let mut lib = load(&mut folder).expect("empty");
    define(&mut lib, endmill(1, 6.0)).expect("define T1");
    let mut drill = Tool::new(2, ToolKind::Drill, 8.5, 30.0);
    drill.description = "Spiralbohrer".into();
    define(&mut lib, drill).expect("define T2");
    save(&mut folder, &lib).expect("save");

    let text = folder.text();
    assert!(text.ends_with("}\n"), "pretty JSON with a trailing LF, not {text:?}");
    assert!(text.contains("\"format\": \"fcam-tools\""), "{text}");

    let back = load(&mut folder).expect("reload");
    assert_eq!(back, lib, "what was saved reads back alike");
    assert_eq!(back.tools.iter().map(|t| t.number).collect::<Vec<_>>(), vec![1, 2]);
}

#[test]
fn define_replaces_the_same_number() {
    let mut lib = library(Vec::new());
    define(&mut lib, endmill(1, 6.0)).expect("define");
    define(&mut lib, endmill(1, 10.0)).expect("change");
    assert_eq!(lib.tools.len(), 1, "one tool");
    assert_eq!(lib.tools[0].diameter, 10.0, "the new tool replaced the old one");
}

#[test]
fn define_keeps_the_list_sorted_by_number() {
    let mut lib = library(Vec::new());
    for n in [3, 1, 2] {
        define(&mut lib, endmill(n, 6.0)).expect("define");
    }
    assert_eq!(lib.tools.iter().map(|t| t.number).collect::<Vec<_>>(), vec![1, 2, 3]);
}

#[test]
fn the_limits_hold() {
    let mut lib = library(Vec::new());
    let err = define(&mut lib, endmill(0, 6.0)).expect_err("number 0 is refused");
    assert_eq!(err.field, "number");
    let err = define(&mut lib, endmill(10_000, 6.0)).expect_err("number 10000 is refused by Tool::validate");
    assert_eq!(err.field, "number");
    assert!(err.reason.contains("9999"), "names the upper bound: {}", err.reason);

    for n in 1..=MAX_LIBRARY_TOOLS as u32 {
        define(&mut lib, endmill(n, 6.0)).expect("up to the cap");
    }
    assert_eq!(lib.tools.len(), MAX_LIBRARY_TOOLS);
    let err = define(&mut lib, endmill(9999, 6.0)).expect_err("one past the cap is refused");
    assert_eq!(err.field, "number");
    assert!(err.reason.contains("höchstens"), "{}", err.reason);
}

#[test]
fn an_invalid_tool_is_refused_on_define() {
    let mut lib = library(Vec::new());
    let mut tool = endmill(1, 6.0);
    tool.diameter = -1.0;
    let err = define(&mut lib, tool).expect_err("a negative diameter is refused");
    assert_eq!(err.field, "number");
    assert!(lib.tools.is_empty(), "nothing was added");
}

#[test]
fn remove_takes_a_tool_out_and_refuses_an_unknown_number() {
    let mut lib = library(vec![endmill(1, 6.0), endmill(2, 8.0)]);
    remove(&mut lib, 1).expect("remove T1");
    assert_eq!(lib.tools.iter().map(|t| t.number).collect::<Vec<_>>(), vec![2]);
    let err = remove(&mut lib, 1).expect_err("T1 is gone");
    assert_eq!(err.field, "number");
    assert!(err.reason.contains("kein Werkzeug 1"), "{}", err.reason);
}

#[test]
fn take_copies_a_tool_and_refuses_an_unknown_number() {
    let mut tool = endmill(3, 6.0);
    tool.spindle_rpm = Some(12_000.0);
    tool.feed = Some(800.0);
    let lib = library(vec![tool.clone()]);
    let taken = take(&lib, 3).expect("T3 is there");
    assert_eq!(taken, tool, "the job gets a copy");
    let err = take(&lib, 4).expect_err("no T4");
    assert_eq!(err.field, "number");
    assert!(err.reason.contains("kein Werkzeug 4"), "{}", err.reason);
}

#[test]
fn cutting_data_by_material_survive_save_and_take() {
    let mut folder = Folder::default();
    let mut lib = load(&mut folder).expect("empty");
    let mut tool = endmill(1, 6.0);
    tool.cutting.insert("aluminium".into(), CuttingData { vc: 200.0, fz: 0.05, ap: 0.5, ae: 0.4 });
    tool.cutting.insert("steel".into(), CuttingData { vc: 60.0, fz: 0.03, ap: 0.3, ae: 0.2 });
    define(&mut lib, tool).expect("define");
    save(&mut folder, &lib).expect("save");

    let back = load(&mut folder).expect("reload");
    let taken = take(&back, 1).expect("take");
    assert_eq!(taken.cutting.len(), 2);
    assert_eq!(taken.cutting["aluminium"], CuttingData { vc: 200.0, fz: 0.05, ap: 0.5, ae: 0.4 });
    assert_eq!(taken.cutting["steel"].vc, 60.0);
}

#[test]
fn a_newer_version_is_refused_and_says_so() {
    let mut folder = Folder::default();
    folder.put("{\"format\": \"fcam-tools\", \"version\": 2, \"tools\": []}");
    let err = load(&mut folder).expect_err("version 2 is newer");
    assert!(err.reason.contains("neueren FCam (Version 2)"), "{}", err.reason);
}

#[test]
fn a_wrong_format_is_refused() {
    let mut folder = Folder::default();
    folder.put("{\"format\": \"fcam-machines\", \"version\": 1, \"tools\": []}");
    let err = load(&mut folder).expect_err("not a tool library");
    assert!(err.reason.contains("keine FCam-Werkzeugliste"), "{}", err.reason);
}

#[test]
fn unknown_fields_are_refused() {
    let mut folder = Folder::default();
    folder.put("{\"format\": \"fcam-tools\", \"version\": 1, \"tools\": [], \"extra\": 1}");
    let err = load(&mut folder).expect_err("deny_unknown_fields");
    assert!(err.reason.contains("beschädigt"), "{}", err.reason);
}

#[test]
fn broken_files_are_refused() {
    let mut folder = Folder::default();
    folder.put("not json");
    let err = load(&mut folder).expect_err("not JSON");
    assert!(err.reason.contains("kein JSON"), "{}", err.reason);

    folder.put("{\"format\": \"fcam-tools\", \"tools\": []}");
    let err = load(&mut folder).expect_err("no version");
    assert!(err.reason.contains("keine Version"), "{}", err.reason);

    folder.put("{\"format\": \"fcam-tools\", \"version\": 1, \"tools\": [{\"number\": 1}]}");
    let err = load(&mut folder).expect_err("a tool missing fields");
    assert!(err.reason.contains("beschädigt"), "{}", err.reason);
}

#[test]
fn a_file_over_1_mib_is_refused() {
    let mut folder = Folder::default();
    folder.put(&"x".repeat(1024 * 1024 + 1));
    let err = load(&mut folder).expect_err("too large");
    assert!(err.reason.contains("größer als 1 MiB"), "{}", err.reason);
}

#[test]
fn a_duplicate_number_in_the_file_is_refused() {
    let mut folder = Folder::default();
    folder.put(
        "{\"format\": \"fcam-tools\", \"version\": 1, \"tools\": [\n  \
         {\"number\": 1, \"kind\": \"flat_endmill\", \"diameter\": 6.0, \"flute_length\": 20.0},\n  \
         {\"number\": 1, \"kind\": \"drill\", \"diameter\": 8.0, \"flute_length\": 30.0}\n]}",
    );
    let err = load(&mut folder).expect_err("the same number twice");
    assert!(err.reason.contains("zweimal"), "{}", err.reason);
}

#[test]
fn save_refuses_a_broken_library_and_writes_nothing() {
    let mut folder = Folder::default();
    let broken = library(vec![endmill(1, 6.0), endmill(1, 8.0)]);
    let err = save(&mut folder, &broken).expect_err("duplicate numbers");
    assert!(err.reason.contains("zweimal"), "{}", err.reason);
    assert!(!folder.wrote(), "nothing was written");
}
