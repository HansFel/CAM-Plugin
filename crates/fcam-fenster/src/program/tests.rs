//! The program panel's data, from replies as FCam gives them.

use super::{Freshness, Program, Source, duration, matching_lines, mm, targets, write_to};
use crate::model::MachineRow;
use serde_json::json;

#[test]
fn a_post_reply_becomes_the_program_with_its_check() {
    let reply = json!({"gcode": ["%", "G21 G90", "M30", "%"], "program_file": "Platte.ngc", "seconds": 146.4,
        "readback": {"within": true, "max_deviation": 0.0004, "allowed": 0.0103}});
    let p = Program::from_reply("Platte", "Aufspannung 1", &reply).unwrap();
    assert_eq!((p.name.as_str(), p.lines.len(), p.written.as_deref()), ("Platte.ngc", 4, None));
    assert_eq!(p.text(), "%\nG21 G90\nM30\n%\n");
    assert_eq!(p.ending(), Some("ngc"));
    assert_eq!(p.check, Some((true, "read back and compared with the toolpaths: largest deviation 0.0004 mm (allowed 0.0103 mm)".to_owned())));
    assert_eq!(p.seconds, Some(146.4));
}

#[test]
fn a_written_program_says_where_and_one_off_its_paths_says_not_to_run_it() {
    let reply = json!({"gcode": "G0 X0\nM30", "program_file": "teil.h", "file": "teil.h",
        "readback": {"within": false, "max_deviation": 0.5, "allowed": 0.01}});
    let p = Program::from_reply("Teil", "Rückseite", &reply).unwrap();
    assert_eq!(p.written.as_deref(), Some("cam/teil.h"));
    assert_eq!(p.lines, vec!["G0 X0", "M30"]);
    assert_eq!(p.check, Some((false, "differs from the toolpaths: largest deviation 0.5 mm (allowed 0.01 mm): do not run it".to_owned())));
    // A reply without G-code is no program.
    assert!(Program::from_reply("Teil", "Rückseite", &json!({"file": "teil.h"})).is_none());
}

#[test]
fn numbers_read_in_the_windows_language() {
    // English here; the German catalog turns the decimal point into a comma (`"."` -> `","`).
    assert_eq!(crate::i18n::tr_for("de", "."), ",");
    assert_eq!(mm(0.0004), "0.0004");
    assert_eq!(mm(12.5), "12.5");
    assert_eq!(mm(3.0), "3");
    assert_eq!(mm(-0.00001), "0");
    assert_eq!(duration(146.4), "2 min 26 s");
    assert_eq!(duration(45.0), "45 s");
    assert_eq!(duration(120.0), "2 min");
}

#[test]
fn the_program_search_is_case_insensitive_and_keeps_original_line_numbers() {
    let p =
        Program::from_reply("Platte", "Aufspannung 1", &json!({"gcode": ["G21 G90", "T1 M6", "G83 Z-5 R2", "T2 M6", "g83 Z-8 R2", "M30"]})).unwrap();
    assert_eq!(matching_lines(&p, " g83 "), vec![(2, "G83 Z-5 R2"), (4, "g83 Z-8 R2")]);
    assert_eq!(matching_lines(&p, "T2"), vec![(3, "T2 M6")]);
    assert_eq!(matching_lines(&p, "").len(), 6);
    assert!(matching_lines(&p, "G99").is_empty());
}

#[test]
fn a_machine_with_a_whole_folder_path_is_a_write_target_and_gets_the_program() {
    let dir = std::env::temp_dir().join(format!("fcam-fenster-ziel-{}", std::process::id()));
    let row = |name: &str, folder: Option<&str>| MachineRow {
        name: name.into(),
        line: String::new(),
        form: Some(folder.map_or_else(|| json!({"name": name}), |f| json!({"name": name, "folder": f}))),
        tools: Vec::new(),
    };
    let rows = [row("Routron", Some(dir.to_str().unwrap())), row("Alt", Some("nc")), row("Ohne", None)];
    let found = targets(&rows, Some("Routron"));
    assert_eq!(found, vec![("Routron".to_owned(), dir.clone())], "only the whole path");
    assert_eq!(targets(&rows, Some("routron")), found, "the job's own machine");
    assert!(targets(&rows, Some("Alt")).is_empty(), "a job on another machine writes nowhere else");
    assert!(targets(&rows, None).is_empty(), "assign a machine before writing to its folder");
    let program = Program {
        source: Some(source()),
        job: "Platte".into(),
        setup: "Oben".into(),
        name: "Platte.ngc".into(),
        written: None,
        lines: vec!["G21".into(), "M30".into()],
        check: Some((true, "checked".into())),
        seconds: None,
        sheet: None,
        machine_folder: None,
    };
    let what = write_to(&program, &dir.join("neu")).expect("written, the folder made");
    assert_eq!(what, dir.join("neu").join("Platte.ngc").display().to_string());
    assert_eq!(std::fs::read_to_string(dir.join("neu").join("Platte.ngc")).unwrap(), "G21\nM30\n");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_program_for_a_machine_with_a_whole_folder_brings_its_sheet_and_both_are_written_there() {
    let dir = std::env::temp_dir().join(format!("fcam-fenster-blatt-{}", std::process::id()));
    let reply = json!({"gcode": ["G21", "M30"], "program_file": "Platte.ngc", "file": "Platte.ngc",
        "machine_folder": dir.to_str().unwrap(), "sheet_file": "Platte.einrichteblatt.html", "sheet_html": "<html>Blatt</html>"});
    let mut p = Program::from_reply("Platte", "Oben", &reply).unwrap();
    p.source = Some(source());
    p.check = Some((true, "checked".into()));
    assert_eq!(p.machine_folder.as_deref(), Some(dir.as_path()));
    assert_eq!(p.sheet, Some(("Platte.einrichteblatt.html".to_owned(), "<html>Blatt</html>".to_owned())));
    let what = write_to(&p, &dir).unwrap();
    assert!(what.ends_with("with setup sheet"), "{what}");
    assert_eq!(std::fs::read_to_string(dir.join("Platte.ngc")).unwrap(), "G21\nM30\n");
    assert_eq!(std::fs::read_to_string(dir.join("Platte.einrichteblatt.html")).unwrap(), "<html>Blatt</html>");
    std::fs::remove_dir_all(&dir).unwrap();
    // A folder name in `cam` is FCam's own business; a sheet name with a folder in it is ignored.
    let reply = json!({"gcode": ["M30"], "machine_folder": "Fräse", "sheet_file": "../x.html", "sheet_html": "x"});
    let p = Program::from_reply("Platte", "Oben", &reply).unwrap();
    assert!(p.machine_folder.is_none() && p.sheet.is_none());
}

fn overview() -> crate::model::Overview {
    crate::model::parse(&json!({"data": {"format":"fcam-overview","version":1,
        "design":{"document_id":"part","revision":"r:1"},
        "jobs":[{"name":"Platte","setups":[{"name":"Oben","operations":[]}]}],
        "library":{"tools":[]},"machines":{"machines":[]}}}))
    .unwrap()
}

fn source() -> Source {
    Source::from_overview(&overview(), "Platte", "Oben", Some("0.56.0")).unwrap()
}

#[test]
fn snapshots_detect_model_external_file_and_plugin_changes_and_survive_as_explicit_archives() {
    let mut p = Program::from_reply("Platte", "Oben", &json!({"gcode":["G21 G90","G0 X10 Y20 Z5","G1 Z-4 F100","G0 Z5"]})).unwrap();
    let original = p.text();
    p.source = Some(source());
    let o = overview();
    assert_eq!(p.freshness(Some(&o), Some("0.56.0")), Freshness::Current);
    assert_eq!(p.freshness(None, Some("0.56.0")), Freshness::Unavailable);
    assert_eq!(p.freshness(Some(&o), Some("0.57.0")), Freshness::OutOfDate);
    let mut changed = o.clone();
    changed.design.as_mut().unwrap()["revision"] = json!("r:2");
    assert_eq!(p.freshness(Some(&changed), Some("0.56.0")), Freshness::OutOfDate);
    let mut changed = o.clone();
    changed.program_inputs["machines"]["machines"] = json!([{"name":"Machine", "form":{"max_feed":50}}]);
    assert_eq!(p.freshness(Some(&changed), Some("0.56.0")), Freshness::OutOfDate);
    let mut changed = o.clone();
    changed.program_inputs["library"]["tools"] = json!([{"diameter":8}]);
    assert_eq!(p.freshness(Some(&changed), Some("0.56.0")), Freshness::OutOfDate);
    changed.program_inputs["library"]["error"] = json!("unreadable");
    assert_eq!(p.freshness(Some(&changed), Some("0.56.0")), Freshness::Unavailable);
    assert_eq!(p.text(), original, "freshness changes must not rewrite an archived program");
}

#[test]
fn failed_or_unknown_readback_and_unproven_sources_cannot_write_machine_files() {
    let dir = std::env::temp_dir().join(format!("fcam-rejected-output-{}", std::process::id()));
    let mut p = Program::from_reply("Platte", "Oben", &json!({"gcode":["G1 Z-4 F100"]})).unwrap();
    p.source = Some(source());
    assert!(write_to(&p, &dir).is_err());
    p.check = Some((false, "failed".into()));
    assert!(write_to(&p, &dir).is_err());
    p.check = Some((true, "checked".into()));
    p.source = None;
    assert!(write_to(&p, &dir).is_err());
    assert!(!dir.exists(), "refusal happens before creating or writing anything");
}
