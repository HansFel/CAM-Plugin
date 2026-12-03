//! The machine list against an in-memory `cam` folder: hand-worked travel, speeds, feeds and
//! torch data, and a test host that answers a missing file exactly like SolidCraft (a
//! `files.read-file` error whose reason says "no such file").

use std::collections::BTreeMap;

use fcam_core::{Machine, MachineKind, Move, Operation, Program, RotaryAxis, Tool, ToolKind, Toolpath};
use serde_json::{Value, json};
use solidcore_record::Vec3;

use crate::job::{CAM_GRANT, READ_FILE};
use crate::{EntryError, Host};

use super::{MACHINE_KEYS, MACHINES_FILE, MAX_MACHINES, MachineEntry, MachineInput, MachineList, check_program, load, machine, program_folder, save};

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
    /// The written list as text.
    fn text(&self) -> String {
        let bytes = self.files.get(&(CAM_GRANT.into(), MACHINES_FILE.into())).expect("the list was written");
        String::from_utf8(bytes.clone()).expect("the list is UTF-8")
    }

    /// Puts `text` in the folder as the machine list.
    fn put(&mut self, text: &str) {
        self.files.insert((CAM_GRANT.into(), MACHINES_FILE.into()), text.as_bytes().to_vec());
    }
}

fn run(folder: &mut Folder, params: Value) -> Result<Value, EntryError> {
    let input: MachineInput = crate::flat_input(params, MACHINE_KEYS)?;
    machine(folder, input)
}

fn changed(mut params: Value, key: &str, value: Value) -> Value {
    params[key] = value;
    params
}

/// A complete mill: ±300 × ±200 mm, Z −100 to 0, 1000–24000 1/min, 5000 mm/min, 2.2 kW.
fn mill() -> Value {
    json!({
        "name": "Fräse 1", "kind": "mill",
        "x_min": -300.0, "x_max": 300.0, "y_min": -200.0, "y_max": 200.0, "z_min": -100.0, "z_max": 0.0,
        "spindle_min": 1000.0, "spindle_max": 24000.0, "max_feed": 5000.0, "power": 2.2,
        "post": "linuxcnc", "folder": "nc", "program_ending": "nc"
    })
}

/// A plasma table: defaults from `Machine::plasma` (3000 × 1500 mm, torch 1.5 mm at 2000 mm/min).
fn plasma() -> Value {
    json!({"name": "Brenner 1", "kind": "plasma", "folder": "brenner"})
}

/// The single machine of a list the entry wrote.
fn only(folder: &mut Folder) -> MachineEntry {
    let list = load(folder).expect("the list loads");
    assert_eq!(list.machines.len(), 1, "one machine");
    list.machines.into_iter().next().expect("one machine")
}

fn tool() -> Tool {
    Tool::new(1, ToolKind::FlatEndmill, 6.0, 20.0)
}

fn torch() -> Tool {
    let mut tool = Tool::new(1, ToolKind::Plasma, 1.5, 20.0);
    tool.pierce_height = Some(3.8);
    tool.cut_height = Some(1.5);
    tool.pierce_delay = Some(0.5);
    tool
}

fn line(from: (f64, f64, f64), to: (f64, f64, f64), feed: f64) -> Toolpath {
    Toolpath::new(vec![Move::Rapid { to: Vec3::new(from.0, from.1, from.2) }, Move::Feed { to: Vec3::new(to.0, to.1, to.2), feed }])
}

fn op(name: &str, tool: Tool, rpm: f64, path: Toolpath) -> Operation {
    Operation { name: name.into(), tool, spindle_rpm: rpm, coolant: false, path }
}

fn program(operations: Vec<Operation>) -> Program {
    Program { name: "Prüfung".into(), operations, work_offset: None, ..Default::default() }
}

#[test]
fn a_missing_file_is_an_empty_list_and_another_read_error_is_not() {
    let mut folder = Folder::default();
    let list = load(&mut folder).expect("a missing file is an empty list");
    assert_eq!((list.format.as_str(), list.version, list.machines.len()), ("fcam-machines", 1, 0));
    assert!(folder.files.is_empty(), "reading the missing file does not create it");
    folder.read_error = Some("permission denied: files:cam".into());
    let e = load(&mut folder).unwrap_err();
    assert_eq!(e.command.as_deref(), Some(READ_FILE));
    assert!(e.reason.contains("permission denied"), "{e:?}");
}

#[test]
fn a_mill_round_trips_through_the_file() {
    let mut folder = Folder::default();
    let out = run(&mut folder, mill()).expect("a mill is defined");
    assert_eq!(out["file"], MACHINES_FILE);
    assert_eq!(out["count"], 1);
    assert_eq!(out["machines"][0], json!({"name": "Fräse 1", "kind": "mill", "post": "linuxcnc", "folder": "nc"}));
    // Pretty JSON with LF, ending in one newline.
    let text = folder.text();
    assert!(text.ends_with('\n') && !text.contains('\r'), "pretty JSON with LF:\n{text}");
    assert!(text.contains("\n  \"machines\": ["), "{text}");
    // A second host reads back the same list.
    let first = load(&mut folder).expect("the list loads");
    let mut other = Folder::default();
    other.put(&text);
    let again = load(&mut other).expect("the written list loads");
    assert_eq!(first, again);
    let entry = &again.machines[0];
    assert_eq!(entry.machine.x, [-300.0, 300.0]);
    assert_eq!(entry.machine.spindle_power, Some(2.2));
    assert_eq!(entry.program_ending.as_deref(), Some("nc"));
    assert_eq!(entry.machine.torch, None);
    assert_eq!(program_folder(entry).unwrap(), "nc");
}

#[test]
fn a_change_replaces_the_same_name_and_a_rename_is_remove_then_define() {
    let mut folder = Folder::default();
    run(&mut folder, changed(mill(), "name", json!("Alt"))).expect("Alt");
    run(&mut folder, changed(mill(), "name", json!("Neu"))).expect("Neu");
    assert_eq!(load(&mut folder).unwrap().machines.len(), 2);
    run(&mut folder, json!({"name": "Alt", "remove": true})).expect("remove Alt");
    let list = load(&mut folder).unwrap();
    assert_eq!(list.machines.len(), 1);
    assert_eq!(list.machines[0].machine.name, "Neu");
    // A second define of the same name replaces its row, it does not append one.
    run(&mut folder, changed(mill(), "name", json!("Neu"))).expect("Neu again");
    run(&mut folder, changed(changed(mill(), "name", json!("Neu")), "max_feed", json!(4000.0))).expect("Neu changed");
    let list = load(&mut folder).unwrap();
    assert_eq!(list.machines.len(), 1);
    assert_eq!(list.machines[0].machine.max_feed, 4000.0);
}

#[test]
fn removing_an_unknown_machine_is_refused() {
    let mut folder = Folder::default();
    let e = run(&mut folder, json!({"name": "Nix", "remove": true})).unwrap_err();
    assert_eq!(e.field, "name");
    assert!(e.reason.contains("keine Maschine `Nix`"), "{e:?}");
}

#[test]
fn the_list_holds_at_most_a_hundred_machines() {
    let mut folder = Folder::default();
    let mut list = MachineList { format: "fcam-machines".into(), version: 1, machines: Vec::new() };
    for i in 0..MAX_MACHINES {
        let mut machine = Machine::new(format!("M{i}"));
        machine.post = Some("linuxcnc".into());
        list.machines.push(MachineEntry { machine, folder: None, program_ending: None, tools: Vec::new() });
    }
    save(&mut folder, &list).expect("a full list is saved");
    let e = run(&mut folder, mill()).unwrap_err();
    assert_eq!(e.field, "name");
    assert!(e.reason.contains("100"), "{e:?}");
    // Changing one of the hundred is still allowed.
    run(&mut folder, changed(mill(), "name", json!("M0"))).expect("M0 is changed");
    assert_eq!(load(&mut folder).unwrap().machines.len(), MAX_MACHINES);
}

#[test]
fn every_travel_speed_feed_and_power_is_checked() {
    let cases: &[(Value, &str)] = &[
        (json!({"x_min": 10.0, "x_max": 10.0}), "x_max"),
        (json!({"x_min": 1.0e7}), "x_min"),
        (json!({"y_min": -200.0, "y_max": -300.0}), "y_max"),
        (json!({"y_max": 1.0e7}), "y_max"),
        (json!({"z_min": 0.0, "z_max": 0.0}), "z_max"),
        (json!({"z_min": 1.0e7}), "z_min"),
        (json!({"spindle_min": -1.0}), "spindle_min"),
        (json!({"spindle_min": 30000.0}), "spindle_max"),
        (json!({"spindle_max": 0.0}), "spindle_max"),
        (json!({"max_feed": 0.0}), "max_feed"),
        (json!({"max_feed": 1.0e7}), "max_feed"),
        (json!({"power": 0.0}), "power"),
        (json!({"power": 1001.0}), "power"),
    ];
    for (patch, field) in cases {
        let mut folder = Folder::default();
        let mut params = mill();
        params.as_object_mut().expect("an object").extend(patch.as_object().expect("an object").clone());
        let e = run(&mut folder, params).expect_err(field);
        assert_eq!(e.field, *field, "{patch}: {e:?}");
    }
}

#[test]
fn a_plasma_table_has_its_torch_data_and_no_other_machine_does() {
    let mut folder = Folder::default();
    let out = run(&mut folder, plasma()).expect("a plasma table with the default torch");
    assert_eq!(out["machines"][0]["kind"], "plasma");
    assert_eq!(out["machines"][0]["post"], "plasma");
    assert_eq!(out["machines"][0]["folder"], "brenner");
    assert_eq!(only(&mut folder).machine.torch, Some(fcam_core::Torch::default()));
    // A mill refuses torch data by the field that carries it.
    let mut folder = Folder::default();
    let e = run(&mut folder, changed(mill(), "kerf", json!(1.5))).unwrap_err();
    assert_eq!(e.field, "kerf");
    assert!(e.reason.contains("Plasma-Tisch"), "{e:?}");
    // The plasma kind needs the plasma post.
    let mut folder = Folder::default();
    let e = run(&mut folder, changed(plasma(), "post", json!("linuxcnc"))).unwrap_err();
    assert_eq!(e.field, "post");
    assert!(e.reason.contains("`mill`") && e.reason.contains("`plasma`"), "{e:?}");
    // An unknown post names the built-in ones.
    let mut folder = Folder::default();
    let e = run(&mut folder, changed(mill(), "post", json!("mach4"))).unwrap_err();
    assert_eq!(e.field, "post");
    assert!(e.reason.contains("centroid"), "{e:?}");
}

#[test]
fn every_torch_number_is_checked() {
    let cases: &[(Value, &str)] = &[
        (json!({"kerf": 0.0}), "kerf"),
        (json!({"kerf": 51.0}), "kerf"),
        (json!({"torch_feed": 0.0}), "torch_feed"),
        (json!({"cut_height": 0.0}), "cut_height"),
        (json!({"pierce_height": 1.0, "cut_height": 2.0}), "pierce_height"),
        (json!({"pierce_height": 101.0}), "pierce_height"),
        (json!({"pierce_delay": 61.0}), "pierce_delay"),
        (json!({"pierce_delay": -1.0}), "pierce_delay"),
    ];
    for (patch, field) in cases {
        let mut folder = Folder::default();
        let mut params = plasma();
        params.as_object_mut().expect("an object").extend(patch.as_object().expect("an object").clone());
        let e = run(&mut folder, params).expect_err(field);
        assert_eq!(e.field, *field, "{patch}: {e:?}");
    }
}

#[test]
fn the_program_folder_is_one_plain_name() {
    let mut folder = Folder::default();
    for bad in ["nc/alt", "..", "con", " nc"] {
        let e = run(&mut folder, changed(mill(), "folder", json!(bad))).unwrap_err();
        assert_eq!(e.field, "folder", "{bad}: {e:?}");
    }
    // Empty means the machine's name; a name that is no plain folder is refused on the name.
    let mut folder = Folder::default();
    let e = run(&mut folder, changed(changed(mill(), "folder", json!("")), "name", json!("a/b"))).unwrap_err();
    assert_eq!(e.field, "name", "{e:?}");
    // A space inside is fine, and an empty folder uses the name.
    let mut folder = Folder::default();
    run(&mut folder, changed(changed(mill(), "folder", json!("nc files")), "name", json!("Mit Platz"))).expect("a spaced folder");
    assert_eq!(program_folder(&only(&mut folder)).unwrap(), "nc files");
    let mut folder = Folder::default();
    run(&mut folder, changed(changed(mill(), "folder", json!("")), "name", json!("Ohne Ordner"))).expect("no folder");
    assert_eq!(program_folder(&only(&mut folder)).unwrap(), "Ohne Ordner");
    // A whole path is a folder FCam-Fenster writes to, kept as given.
    for path in [r"C:\Users\HTFel\Nextclaud\CNC\Routron", r"\\nas\cnc\Fräse", "D:/CNC/Fräse 2", "/home/cnc/nc"] {
        let mut folder = Folder::default();
        run(&mut folder, changed(mill(), "folder", json!(path))).unwrap_or_else(|e| panic!("{path}: {e:?}"));
        assert_eq!(program_folder(&only(&mut folder)).unwrap(), path);
    }
    for bad in [r"C:\CNC\..\Windows", r"C:\CNC\a?b", r"C:\CNC\a:b", "C:\\CNC\n", r"C:\CNC "] {
        let mut folder = Folder::default();
        let e = run(&mut folder, changed(mill(), "folder", json!(bad))).unwrap_err();
        assert_eq!(e.field, "folder", "{bad:?}: {e:?}");
    }
    // The ending is letters and digits, no dot.
    let mut folder = Folder::default();
    let e = run(&mut folder, changed(mill(), "program_ending", json!("n.c"))).unwrap_err();
    assert_eq!(e.field, "program_ending");
}

#[test]
fn a_program_is_checked_against_its_machine() {
    let mut folder = Folder::default();
    run(&mut folder, mill()).expect("a mill");
    let entry = only(&mut folder);
    // Fine: 12000 1/min, 2000 mm/min, 100 mm along X.
    let fine = program(vec![op("Schruppen", tool(), 12000.0, line((0.0, 0.0, 5.0), (100.0, 0.0, 0.0), 2000.0))]);
    check_program(&entry, &fine).expect("the program fits");
    // A second operation that turns too fast names it and both speeds.
    let fast = program(vec![
        op("Schruppen", tool(), 12000.0, line((0.0, 0.0, 5.0), (10.0, 0.0, 0.0), 2000.0)),
        op("Schlichten", tool(), 30000.0, line((0.0, 0.0, 5.0), (10.0, 0.0, 0.0), 2000.0)),
    ]);
    let e = check_program(&entry, &fast).unwrap_err();
    assert_eq!(e.field, "spindle_rpm");
    assert!(e.reason.contains("Bearbeitung 2") && e.reason.contains("Schlichten"), "{e:?}");
    assert!(e.reason.contains("30000") && e.reason.contains("24000"), "{e:?}");
    // Too slow.
    let slow = program(vec![op("Schruppen", tool(), 500.0, line((0.0, 0.0, 5.0), (10.0, 0.0, 0.0), 2000.0))]);
    let e = check_program(&entry, &slow).unwrap_err();
    assert_eq!(e.field, "spindle_rpm");
    assert!(e.reason.contains("mindestens 1000"), "{e:?}");
    // Too fast a feed.
    let quick = program(vec![op("Schruppen", tool(), 12000.0, line((0.0, 0.0, 5.0), (10.0, 0.0, 0.0), 6000.0))]);
    let e = check_program(&entry, &quick).unwrap_err();
    assert_eq!(e.field, "feed");
    assert!(e.reason.contains("6000") && e.reason.contains("5000"), "{e:?}");
    // A 400 mm line on a machine travelling 600 mm is fine; 700 mm is not.
    let wide = program(vec![op("Lang", tool(), 12000.0, line((0.0, 0.0, 5.0), (400.0, 0.0, 0.0), 2000.0))]);
    check_program(&entry, &wide).expect("400 mm fit 600 mm");
    let too_wide = program(vec![op("Zu lang", tool(), 12000.0, line((0.0, 0.0, 5.0), (700.0, 0.0, 0.0), 2000.0))]);
    let e = check_program(&entry, &too_wide).unwrap_err();
    assert_eq!(e.field, "machine");
    assert!(e.reason.contains("Zu lang") && e.reason.contains("X"), "{e:?}");
    assert!(e.reason.contains("700.000") && e.reason.contains("600.000"), "{e:?}");
}

#[test]
fn a_torch_belongs_to_a_plasma_table_only() {
    let mut folder = Folder::default();
    run(&mut folder, plasma()).expect("a plasma table");
    let plasma_entry = only(&mut folder);
    let cut = program(vec![op("Blech", torch(), 1.0, line((0.0, 0.0, 1.5), (100.0, 0.0, 1.5), 2000.0))]);
    check_program(&plasma_entry, &cut).expect("a torch cut fits the plasma table");
    let milled = program(vec![op("Fräsen", tool(), 12000.0, line((0.0, 0.0, 5.0), (10.0, 0.0, 0.0), 2000.0))]);
    let e = check_program(&plasma_entry, &milled).unwrap_err();
    assert_eq!(e.field, "machine");
    assert!(e.reason.contains("fräst"), "{e:?}");
    let mut folder = Folder::default();
    run(&mut folder, mill()).expect("a mill");
    let mill_entry = only(&mut folder);
    let e = check_program(&mill_entry, &cut).unwrap_err();
    assert_eq!(e.field, "machine");
    assert!(e.reason.contains("Plasmabrenner"), "{e:?}");
}

#[test]
fn a_file_of_another_format_a_newer_version_or_a_broken_list_is_refused() {
    let cases: &[(&str, &str)] = &[
        (r#"{"format":"fcam-machines","version":3,"machines":[]}"#, "neueren FCam"),
        (r#"{"format":"fcam-machines","version":1,"machines":[],"extra":1}"#, "beschädigt"),
        (r#"{"format":"other","version":1,"machines":[]}"#, "keine FCam-Maschinenliste"),
        (r#"{"format":"fcam-machines","machines":[]}"#, "keine Version"),
        ("{not json", "kein JSON"),
    ];
    for (text, needle) in cases {
        let mut folder = Folder::default();
        folder.put(text);
        let e = load(&mut folder).unwrap_err();
        assert_eq!(e.field, "machine", "{text}: {e:?}");
        assert!(e.reason.contains(needle), "{text}: {e:?}");
    }
}

#[test]
fn a_duplicate_name_is_refused() {
    let mut folder = Folder::default();
    let mut machine = Machine::new("Doppelt");
    machine.post = Some("linuxcnc".into());
    let entry = MachineEntry { machine, folder: None, program_ending: None, tools: Vec::new() };
    let list = MachineList { format: "fcam-machines".into(), version: 1, machines: vec![entry.clone(), entry] };
    let e = save(&mut folder, &list).unwrap_err();
    assert_eq!(e.field, "name");
    assert!(e.reason.contains("zweimal"), "{e:?}");
}

#[test]
fn the_key_list_names_every_field() {
    let all = json!({
        "name": "x", "kind": "mill",
        "x_min": 0.0, "x_max": 1.0, "y_min": 0.0, "y_max": 1.0, "z_min": -1.0, "z_max": 0.0,
        "spindle_min": 0.0, "spindle_max": 1.0, "max_feed": 1.0, "power": 1.0,
        "post": "linuxcnc", "folder": "x", "program_ending": "nc",
        "kerf": 1.0, "torch_feed": 1.0, "pierce_height": 1.0, "cut_height": 1.0, "pierce_delay": 0.0,
        "remove": false
    });
    crate::flat_input::<MachineInput>(all, MACHINE_KEYS).expect("every key is in the list");
    let e = match crate::flat_input::<MachineInput>(json!({"name": "x", "gcode": "G0"}), MACHINE_KEYS) {
        Ok(_) => panic!("an unknown field must be refused"),
        Err(e) => e,
    };
    assert_eq!(e.field, "params");
    assert!(e.reason.contains("unknown field `gcode`"), "{e:?}");
}

#[test]
fn the_kind_defaults_to_a_mill() {
    let mut folder = Folder::default();
    run(&mut folder, json!({"name": "Nur Fräse"})).expect("a mill from the defaults");
    let entry = only(&mut folder);
    assert_eq!(entry.machine.kind, MachineKind::Mill);
    assert_eq!(entry.machine.post.as_deref(), Some("linuxcnc"));
    assert_eq!(entry.machine.x, [0.0, 300.0]);
    assert_eq!(entry.machine.spindle_min, 1000.0);
    assert_eq!(program_folder(&entry).unwrap(), "Nur Fräse");
}

#[test]
fn the_machine_entry_is_reached_through_execute() {
    let mut folder = Folder::default();
    let reply = crate::execute_with(&mut folder, "machine", &json!({"name": "Fräse 1", "spindle_max": 18000}).to_string()).unwrap();
    let reply: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(reply["count"], 1, "{reply}");
    assert!(folder.text().contains("\"spindle_max\": 18000"), "{}", folder.text());
}

#[test]
fn a_machine_opened_in_its_form_comes_back_unchanged_with_its_rotary_axis() {
    let mut folder = Folder::default();
    run(&mut folder, mill()).unwrap();
    run(&mut folder, plasma()).unwrap();
    // The entry has no rotary axis field: one written into the file stays through a change.
    let mut list = load(&mut folder).unwrap();
    let with_a = Some(RotaryAxis::Limited { min: -120.0, max: 120.0 });
    list.machines.iter_mut().filter(|m| m.machine.kind == MachineKind::Mill).for_each(|m| m.machine.a = with_a);
    save(&mut folder, &list).unwrap();
    let before = load(&mut folder).unwrap();
    for entry in &before.machines {
        let form = super::form(entry);
        assert_eq!(form["name"], json!(entry.machine.name));
        run(&mut folder, form).unwrap();
    }
    assert_eq!(load(&mut folder).unwrap(), before);
    let plasma_form = super::form(&before.machines[0]);
    assert_eq!(
        (plasma_form["kind"].as_str(), plasma_form.get("spindle_max").is_none(), plasma_form["kerf"].as_f64()),
        (Some("plasma"), true, Some(1.5))
    );
    let mut lathe = before.machines[1].clone();
    lathe.machine.kind = MachineKind::Lathe;
    assert_eq!(super::form(&lathe), Value::Null);
}

#[test]
fn the_machine_dialog_names_the_machines_there_and_loads_one_by_its_name() {
    let mut folder = Folder::default();
    let hook = |folder: &mut Folder, values: Value| super::dialog_fields(folder, values.as_object().unwrap());
    let empty = hook(&mut folder, json!({}));
    assert!(empty["name"]["hint"].as_str().unwrap().contains("noch keine Maschine"), "{empty:?}");
    run(&mut folder, mill()).expect("Fräse 1");
    run(&mut folder, changed(mill(), "name", json!("Routron"))).expect("Routron");
    let blank = hook(&mut folder, json!({"name": ""}));
    assert!(blank["name"]["hint"].as_str().unwrap().starts_with("vorhanden: Fräse 1, Routron"), "{blank:?}");
    let known = hook(&mut folder, json!({"name": "routron"}));
    assert!(known["name"]["hint"].as_str().unwrap().starts_with("„Routron“ gibt es"), "{known:?}");
    assert_eq!(known["max_feed"]["default"], json!(5000.0), "its values as defaults");
    assert!(!known.contains_key("name") || known["name"].get("default").is_none(), "the name stays as typed");
    let new = hook(&mut folder, json!({"name": "Laser"}));
    assert!(new["name"]["hint"].as_str().unwrap().starts_with("neue Maschine „Laser“"), "{new:?}");
    assert_eq!(new.len(), 1, "nothing loaded for a new name");
}

/// FCam 0.49.0: a mill's macros before each tool change and at the end, lines separated by `|`,
/// checked in its control's language; the form gives them back as typed.
#[test]
fn a_mill_keeps_its_tool_change_and_park_macros_checked_in_its_controls_language() {
    let mut folder = Folder::default();
    let with = changed(changed(mill(), "tool_change_macro", json!("G53 G0 Z0")), "park_macro", json!(" G53 G0 Z0 | G0 X500 Y-200 |"));
    run(&mut folder, with).unwrap();
    let entry = only(&mut folder);
    assert_eq!(entry.machine.tool_change_macro, ["G53 G0 Z0"]);
    assert_eq!(entry.machine.park_macro, ["G53 G0 Z0", "G0 X500 Y-200"]);
    let form = super::form(&entry);
    assert_eq!((form["tool_change_macro"].as_str(), form["park_macro"].as_str()), (Some("G53 G0 Z0"), Some("G53 G0 Z0 | G0 X500 Y-200")));
    run(&mut folder, form).unwrap();
    assert_eq!(only(&mut folder), entry, "back unchanged through the form");
    // Across before Z is up, Z in the work offset, a Klartext line for a G-code control: refused on the field.
    for (field, text) in [("park_macro", "G0 X500 Y-200"), ("tool_change_macro", "G0 Z50"), ("tool_change_macro", "L Z+0 R0 FMAX M91")] {
        let e = run(&mut folder, changed(mill(), field, json!(text))).unwrap_err();
        assert_eq!(e.field, field, "{text}: {}", e.reason);
        assert!(e.reason.contains("Fräse 1"), "{}", e.reason);
    }
    // Heidenhain takes its own lines.
    let heidenhain = changed(changed(mill(), "post", json!("heidenhain")), "tool_change_macro", json!("L Z+0 R0 FMAX M91"));
    run(&mut folder, heidenhain).unwrap();
    assert_eq!(only(&mut folder).machine.tool_change_macro, ["L Z+0 R0 FMAX M91"]);
    // A plasma table has none; leaving the field out removes the macro.
    let e = run(&mut folder, changed(plasma(), "park_macro", json!("G53 G0 Z0"))).unwrap_err();
    assert_eq!(e.field, "park_macro");
    run(&mut folder, mill()).unwrap();
    assert!(only(&mut folder).machine.tool_change_macro.is_empty());
    assert!(!folder.text().contains("macro"), "not written when empty: {}", folder.text());
}
