use super::*;
use crate::testhost::{Panels, Storage};
use crate::{EntryError, Host, execute_with};
use std::collections::BTreeMap;

/// The design's FCam data, a granted folder, FCam's panels and the forms asked for, in memory.
#[derive(Default)]
struct App {
    storage: Storage,
    files: BTreeMap<String, Vec<u8>>,
    panels: Panels,
    forms: Vec<(String, Value)>,
    /// A program's call (a script, an agent): the app opens no forms for it.
    scripted: bool,
    /// The bytes of FCam's document read through `get-document`.
    read: usize,
    file_reads: usize,
    /// A listener's or a workspace hook's call: SolidCraft refuses `ui.clear-data` there.
    listening: bool,
}

impl Host for App {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        self.storage.handle(command, &args).unwrap_or_else(|| Err(EntryError::host(command, "no design in this test")))
    }

    fn write_file(&mut self, _grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
        self.files.insert(path.into(), data.to_vec());
        Ok(())
    }

    fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        self.file_reads += 1;
        self.files.get(path).cloned().ok_or_else(|| EntryError::host("files.read-file", format!("{grant}: {path}: no such file")))
    }

    fn open_form(&mut self, entry: &str, params: Value) -> Result<(), EntryError> {
        if self.scripted {
            return Err(EntryError::host(crate::OPEN_FORM, "interactive_required"));
        }
        self.forms.push((entry.into(), params));
        Ok(())
    }

    fn set_panel_data(&mut self, panel: &str, cells: &[(String, Cell)]) -> Result<(), EntryError> {
        self.panels.set(panel, cells)
    }

    fn document_part(&mut self, offset: u64, len: u32) -> Result<Option<Vec<u8>>, EntryError> {
        let part = self.storage.part(offset, len);
        self.read += part.len();
        Ok(Some(part))
    }

    fn put_blob(&mut self, name: &str, data: &[u8]) -> Result<(), EntryError> {
        self.storage.blobs.insert(name.into(), data.to_vec());
        Ok(())
    }

    fn get_blob(&mut self, name: &str, offset: u64, len: u32) -> Result<Option<Vec<u8>>, EntryError> {
        self.storage.blob(name, offset, len).map(Some)
    }

    fn clear_panel(&mut self, panel: &str) -> Result<(), EntryError> {
        if self.listening {
            return Err(EntryError::host("ui.clear-data", "denied: ui.clear-data from listener"));
        }
        self.panels.clear(panel);
        Ok(())
    }

    fn show_panel(&mut self, panel: &str, visible: bool) -> Result<(), EntryError> {
        self.panels.shown.insert(panel.into(), visible);
        Ok(())
    }
}

impl App {
    /// The panel's rows as (id, name, kind, state), in order.
    fn rows(&self) -> Vec<(String, String, String, String)> {
        let text = |path: String| match self.panels.cell(JOBS_PANEL, &path) {
            Some(Cell::Text(t)) => Some(t.clone()),
            _ => None,
        };
        // An empty column has no cell.
        let column = |i: usize, key: &str| text(format!("{ROWS}/{i}/{key}")).unwrap_or_default();
        (0..)
            .map_while(|i| {
                // The rows a listener blanked have the empty id.
                let id = text(format!("{ROWS}/{i}/id")).filter(|id| !id.is_empty())?;
                Some((id, column(i, "name"), column(i, "kind"), column(i, "state")))
            })
            .collect()
    }

    /// The id of the row named `name`.
    fn row(&self, name: &str) -> String {
        self.rows().into_iter().find(|r| r.1 == name).unwrap_or_else(|| panic!("no row `{name}` in {:?}", self.rows())).0
    }

    fn ops(&self) -> Vec<(String, bool)> {
        let job = self.storage.job("Platte");
        job["setups"][0]["operations"].as_array().unwrap().iter().map(|o| (o["name"].as_str().unwrap().to_owned(), o["skip"] == true)).collect()
    }
}

fn run(app: &mut App, entry: &str, params: Value) -> Result<Value, EntryError> {
    app.listening = params.get("design").is_some() || params.get("workspace").is_some();
    execute_with(app, entry, &params.to_string()).map(|text| serde_json::from_str(&text).unwrap())
}

/// What the panel sends for a toolbar button with `row` picked last.
fn press(app: &mut App, entry: &str, row: &str) -> Result<Value, EntryError> {
    run(app, entry, json!({"panel": "jobs", "event": "press", "path": entry, "row": row, "value": null}))
}

/// Job "Platte": T1 a Ø6 end mill, T2 a Ø5 drill; a contour, then a hole pattern.
fn platte() -> App {
    let mut app = App::default();
    run(&mut app, "setup", json!({"job": "Platte", "new": true, "post": "linuxcnc"})).unwrap();
    let mill = json!({"job": "Platte", "number": 1, "kind": "flat_endmill", "diameter": 6, "flute_length": 20, "feed": 600, "spindle_rpm": 12000});
    run(&mut app, "tool", mill).unwrap();
    let drill = json!({"job": "Platte", "number": 2, "kind": "drill", "diameter": 5, "flute_length": 30, "feed": 150, "spindle_rpm": 3000});
    run(&mut app, "tool", drill).unwrap();
    let rect = json!({"job": "Platte", "kind": "contour", "length": 40, "width": 30, "depth": 5, "stepdown": 2.5, "tool_number": 1});
    run(&mut app, "rect", rect).unwrap();
    let holes = json!({"job": "Platte", "x": 10, "y": 10, "columns": 2, "spacing_x": 20, "depth": 8, "tool_number": 2});
    run(&mut app, "hole-pattern", holes).unwrap();
    run(&mut app, REFRESH, json!({"panel": "jobs", "event": "press", "path": REFRESH})).unwrap();
    app
}

#[test]
fn the_panel_shows_the_job_its_setup_operations_and_tools_indented() {
    let app = platte();
    let rows = app.rows();
    let shown: Vec<(&str, &str)> = rows.iter().map(|r| (r.1.as_str(), r.2.as_str())).collect();
    assert_eq!(
        shown,
        [
            ("Platte", "Job"),
            ("Aufspannung 1", "Aufspannung"),
            ("1 Rectangle contour", "Kontur"),
            ("2 Hole pattern", "Bohren"),
            ("T1", "Werkzeug"),
            ("T2", "Werkzeug")
        ]
    );
    // Indent 0 has no cell: a row without one is not indented.
    let indents: Vec<Option<&Cell>> = (0..6).map(|i| app.panels.cell(JOBS_PANEL, &format!("{ROWS}/{i}/indent"))).collect();
    let expected = [1, 2, 2, 1, 1].map(Cell::Integer);
    assert_eq!(indents, [None].into_iter().chain(expected.iter().map(Some)).collect::<Vec<_>>());
    assert_eq!(rows[1].3, "aktuell");
    // Every id reads back as what its row shows.
    for row in &rows {
        assert!(RowRef::parse(&row.0).is_some(), "{}", row.0);
    }
    assert_eq!(RowRef::parse(&rows[0].0), Some(RowRef::Job { job: "Platte".into() }));
}

#[test]
fn output_uses_the_selected_setup_without_changing_the_active_setup() {
    let mut app = platte();
    run(&mut app, "setup", json!({"job":"Platte","name":"Other"})).unwrap();
    let selected = RowRef::Setup { job: "Platte".into(), setup: "Aufspannung 1".into() }.id();
    let out = press(&mut app, POST, &selected).unwrap();
    assert_eq!(out["setup"], "Aufspannung 1");
    assert_eq!(app.forms.last(), Some(&("job".into(), json!({"job":"Platte","setup":"Aufspannung 1","kind":"post"}))));
    assert_eq!(crate::job::load(&mut app, "Platte").unwrap().current, "Other");
    let before = app.storage.document.clone();
    assert!(press(&mut app, POST, &RowRef::Tool { job: "Platte".into(), number: 1 }.id()).is_err());
    assert!(run(&mut app, PREVIEW, json!({})).is_err());
    assert_eq!(app.storage.document, before);
}

#[test]
fn output_refuses_a_stale_operation_row_and_never_uses_its_old_number() {
    let mut app = platte();
    let old = app.row("1 Rectangle contour");
    press(&mut app, REMOVE, &old).unwrap();
    let before = app.forms.len();
    assert!(press(&mut app, POST, &old).is_err());
    assert!(press(&mut app, PREVIEW, &old).is_err());
    assert_eq!(app.forms.len(), before);
}

#[test]
fn moving_up_and_down_reorders_the_written_program_and_the_row_keeps_its_id() {
    let mut app = platte();
    let holes = app.row("2 Hole pattern");
    press(&mut app, UP, &holes).unwrap();
    assert_eq!(app.ops(), [("Hole pattern".into(), false), ("Rectangle contour".into(), false)]);
    // The moved operation keeps its id, so the panel's selection stays on it.
    assert_eq!(app.row("1 Hole pattern"), holes);
    // The program drills first now.
    let posted = run(&mut app, "job", json!({"job": "Platte", "kind": "post", "file": "platte"})).unwrap();
    let lines: Vec<&str> = posted["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    let t1 = lines.iter().position(|l| *l == "T1 M6").unwrap();
    let t2 = lines.iter().position(|l| *l == "T2 M6").unwrap();
    assert!(t2 < t1, "the holes first, then the contour");
    // At the top it goes no further; down brings it back.
    let e = press(&mut app, UP, &holes).unwrap_err();
    assert_eq!(e.reason, "steht schon als erste da");
    press(&mut app, DOWN, &holes).unwrap();
    assert_eq!(app.ops(), [("Rectangle contour".into(), false), ("Hole pattern".into(), false)]);
    assert!(press(&mut app, DOWN, &holes).is_err());
}

#[test]
fn skip_toggles_and_a_skipped_operation_leaves_the_program() {
    let mut app = platte();
    let contour = app.row("1 Rectangle contour");
    press(&mut app, SKIP, &contour).unwrap();
    assert_eq!(app.ops(), [("Rectangle contour".into(), true), ("Hole pattern".into(), false)]);
    assert_eq!(app.rows()[2].3, "übersprungen");
    let posted = run(&mut app, "job", json!({"job": "Platte", "kind": "post", "file": "platte"})).unwrap();
    let gcode = posted["gcode"].as_array().unwrap();
    assert!(!gcode.iter().any(|l| l == "T1 M6"), "the skipped contour is not cut");
    // The same row turns it on again.
    press(&mut app, SKIP, &contour).unwrap();
    assert_eq!(app.ops(), [("Rectangle contour".into(), false), ("Hole pattern".into(), false)]);
}

#[test]
fn remove_takes_out_only_the_picked_operation() {
    let mut app = platte();
    let contour = app.row("1 Rectangle contour");
    press(&mut app, REMOVE, &contour).unwrap();
    assert_eq!(app.ops(), [("Hole pattern".into(), false)]);
    let names: Vec<String> = app.rows().into_iter().map(|r| r.1).collect();
    assert!(!names.iter().any(|n| n.contains("Rectangle")), "the removed row is gone: {names:?}");
    // A job or setup row is not removed from the panel.
    let job = app.row("Platte");
    let e = press(&mut app, REMOVE, &job).unwrap_err();
    assert!(e.reason.starts_with("„Entfernen“ nimmt nur Bearbeitungen heraus"), "{}", e.reason);
    assert!(app.storage.job("Platte").is_object());
}

#[test]
fn an_older_panel_acts_on_nothing() {
    let mut app = platte();
    let contour = app.row("1 Rectangle contour");
    let holes = app.row("2 Hole pattern");
    // Someone changes the contour elsewhere (a script, FCam-Fenster): its stamp no longer fits.
    let deeper = json!({"job": "Platte", "kind": "contour", "length": 40, "width": 30, "depth": 7, "stepdown": 2.5, "tool_number": 1, "add": true, "replace": 1});
    run(&mut app, "rect", deeper).unwrap();
    let before = app.storage.document.clone();
    for entry in [UP, DOWN, SKIP, REMOVE, OPEN] {
        let e = press(&mut app, entry, &contour).unwrap_err();
        assert!(e.reason.starts_with("das FCam-Panel zeigt einen älteren Stand"), "{entry}: {}", e.reason);
    }
    assert_eq!(app.storage.document, before, "nothing changed");
    // The other operation is still found.
    press(&mut app, SKIP, &holes).unwrap();
    assert_eq!(app.ops()[1], ("Hole pattern".into(), true));
}

#[test]
fn equal_operations_are_told_apart() {
    let mut app = platte();
    let holes = json!({"job": "Platte", "x": 10, "y": 10, "columns": 2, "spacing_x": 20, "depth": 8, "tool_number": 2});
    run(&mut app, "hole-pattern", holes).unwrap();
    run(&mut app, REFRESH, json!({})).unwrap();
    let second = app.row("2 Hole pattern");
    let third = app.row("3 Hole pattern");
    assert_ne!(second, third);
    press(&mut app, SKIP, &third).unwrap();
    assert_eq!(app.ops(), [("Rectangle contour".into(), false), ("Hole pattern".into(), false), ("Hole pattern".into(), true)]);
}

#[test]
fn edit_opens_the_rows_own_form() {
    let mut app = platte();
    let edit = |app: &mut App, row: String| run(app, OPEN, json!({"panel": "jobs", "event": "edit", "path": ROWS, "row": row}));
    let row = app.row("2 Hole pattern");
    edit(&mut app, row).unwrap();
    let (entry, params) = app.forms.pop().unwrap();
    assert_eq!(entry, "hole-pattern");
    assert_eq!((params["job"].clone(), params["replace"].clone(), params["depth"].clone()), (json!("Platte"), json!(2), json!(8)));
    let row = app.row("Aufspannung 1");
    edit(&mut app, row).unwrap();
    let (entry, params) = app.forms.pop().unwrap();
    assert_eq!((entry.as_str(), params["name"].clone()), ("setup", json!("Aufspannung 1")));
    let row = app.row("Platte");
    edit(&mut app, row).unwrap();
    assert_eq!(app.forms.pop().unwrap(), ("job".into(), json!({"job": "Platte", "kind": "post"})));
    let row = app.row("T2");
    edit(&mut app, row).unwrap();
    let (entry, params) = app.forms.pop().unwrap();
    assert_eq!((entry.as_str(), params["number"].clone(), params["job"].clone()), ("tool", json!(2), json!("Platte")));
    // A script gets the app's refusal and no form.
    app.scripted = true;
    let row = app.row("Platte");
    assert!(edit(&mut app, row).is_err());
}

#[test]
fn a_new_job_opens_the_setup_form_under_a_free_name() {
    let mut app = platte();
    run(&mut app, NEW, json!({"panel": "jobs", "event": "press", "path": NEW})).unwrap();
    assert_eq!(app.forms.pop().unwrap(), ("setup".into(), json!({"job": "Job 1", "new": true})));
    run(&mut app, "setup", json!({"job": "Job 1", "new": true})).unwrap();
    run(&mut app, NEW, json!({})).unwrap();
    assert_eq!(app.forms.pop().unwrap().1["job"], "Job 2");
}

#[test]
fn a_button_without_a_picked_row_says_so() {
    let mut app = platte();
    for entry in [UP, DOWN, SKIP, REMOVE, OPEN] {
        let e = run(&mut app, entry, json!({"panel": "jobs", "event": "press", "path": entry})).unwrap_err();
        assert_eq!(e.reason, "erst eine Zeile im FCam-Panel wählen", "{entry}");
        let e = press(&mut app, entry, "kein json").unwrap_err();
        assert!(e.reason.starts_with("diese Zeile kennt FCam nicht"), "{entry}");
    }
}

#[test]
fn a_design_without_jobs_shows_an_empty_panel() {
    let mut app = App::default();
    let reply = run(&mut app, REFRESH, json!({})).unwrap();
    assert_eq!(reply, json!({"rows": []}));
    assert!(app.rows().is_empty());
}

/// What the listener gets after a change of the design.
fn changed(app: &mut App) -> Value {
    run(app, REFRESH, json!({"design": {"document_id": "d", "revision": "r:1"}})).unwrap()
}

#[test]
fn an_entry_from_the_menu_shows_its_change_in_the_panel_and_keeps_the_rows() {
    let mut app = platte();
    app.panels = Panels::default();
    let holes = json!({"job": "Platte", "x": 0, "y": 0, "columns": 3, "spacing_x": 10, "depth": 4, "tool_number": 2});
    run(&mut app, "hole-pattern", holes).unwrap();
    // No refresh pressed: the entry itself showed the new operation.
    assert!(app.rows().iter().any(|r| r.1 == "3 Hole pattern"), "{:?}", app.rows());
    let shown = app.rows();
    // The listener then reads the kept rows, and of the document only its length.
    app.panels = Panels::default();
    app.read = 0;
    assert_eq!(changed(&mut app)["cached"], true);
    assert_eq!(app.rows(), shown);
    assert!(app.read <= 1, "the listener read {} bytes of the document", app.read);
}

/// FCam 0.44.0: entering the workspace runs the refresh entry with `{"workspace": "fertigung"}`.
/// It has the listener's budget, so it shows the rows kept ready (of the document only its
/// length is read), asks for the panel, and touches no file.
#[test]
fn entering_the_workspace_shows_the_panel_with_the_rows_kept_ready() {
    let mut app = platte();
    let holes = json!({"job": "Platte", "x": 0, "y": 0, "columns": 3, "spacing_x": 10, "depth": 4, "tool_number": 2});
    run(&mut app, "hole-pattern", holes).unwrap();
    let shown = app.rows();
    let files = app.files.clone();
    let writes = app.storage.writes;
    app.panels = Panels::default();
    app.read = 0;
    let reply = run(&mut app, REFRESH, json!({"workspace": super::super::WORKSPACE})).unwrap();
    assert_eq!(reply["cached"], true, "{reply}");
    assert_eq!(app.rows(), shown);
    assert_eq!(app.panels.shown.get(JOBS_PANEL), Some(&true));
    assert!(app.read <= 1, "the hook read {} bytes of the document", app.read);
    assert_eq!((app.files.clone(), app.storage.writes), (files, writes), "the hook only reads");
}

#[test]
fn rows_kept_for_another_document_are_not_shown() {
    let mut app = platte();
    // FCam's document changes without its rows being kept again (an FCam before 0.42.1 wrote
    let mut job = app.storage.job("Platte");
    job["setups"][0]["operations"].as_array_mut().unwrap().pop();
    app.storage.put_job("Platte", job);
    // it): the listener shows no stale rows but what to press, and the button builds them.
    let hint = "„Aktualisieren“ zeigt die Jobs dieser Konstruktion";
    assert_eq!(changed(&mut app)["hint"], hint);
    assert_eq!(app.rows(), [("hint".to_owned(), hint.to_owned(), String::new(), String::new())]);
    let e = press(&mut app, SKIP, "hint").unwrap_err();
    assert!(e.reason.starts_with("diese Zeile kennt FCam nicht"), "{}", e.reason);
    run(&mut app, REFRESH, json!({"panel": "jobs", "event": "press", "path": REFRESH})).unwrap();
    let names: Vec<String> = app.rows().into_iter().map(|r| r.1).collect();
    assert!(names.contains(&"1 Rectangle contour".to_owned()) && !names.contains(&"2 Hole pattern".to_owned()), "{names:?}");
    // A design without the file at all, or with one that is not FCam's: the same.
    app.storage.blobs.clear();
    assert_eq!(changed(&mut app)["hint"], hint);
    app.storage.blobs.insert(cache::FILE.into(), b"something else".to_vec());
    assert_eq!(changed(&mut app)["hint"], hint);
    // A design without FCam's data: an empty panel.
    app.storage = Storage::default();
    assert_eq!(changed(&mut app), json!({"rows": 0}));
    assert!(app.rows().is_empty());
}

#[test]
fn undo_brings_back_the_rows_with_the_document() {
    let mut app = platte();
    let before = (app.storage.document.clone(), app.storage.blobs.clone());
    let contour = app.row("1 Rectangle contour");
    press(&mut app, REMOVE, &contour).unwrap();
    // Undo restores FCam's document and its files together, as one step.
    (app.storage.document, app.storage.blobs) = before;
    assert_eq!(changed(&mut app)["cached"], true);
    assert_eq!(app.row("1 Rectangle contour"), contour);
    // And the restored row acts again.
    press(&mut app, SKIP, &contour).unwrap();
    assert_eq!(app.ops()[0], ("Rectangle contour".into(), true));
}

#[test]
fn without_an_open_design_the_panel_is_emptied() {
    let mut app = platte();
    assert!(!app.rows().is_empty());
    run(&mut app, REFRESH, json!({"design": null})).unwrap();
    assert!(app.rows().is_empty());
}

#[test]
fn the_fast_reading_shows_what_the_long_one_does() {
    // A job of the current version is read the fast way, one of version 4 the long way: the
    // same job gives the same rows either way, stamps apart.
    let app = platte();
    let current = serde_json::to_vec(&app.storage.document).unwrap();
    let mut older = app.storage.document.clone();
    older["jobs"]["Platte"]["version"] = json!(4);
    let older = serde_json::to_vec(&older).unwrap();
    let without_ids = |cells: Vec<(String, Cell)>| cells.into_iter().filter(|(path, _)| !path.ends_with("/id")).collect::<Vec<_>>();
    assert_eq!(without_ids(cells(&current).unwrap()), without_ids(cells(&older).unwrap()));
    // And the long way's ids act too.
    let mut app = platte();
    app.storage.document["jobs"]["Platte"]["version"] = json!(4);
    run(&mut app, REFRESH, json!({})).unwrap();
    let holes = app.row("2 Hole pattern");
    press(&mut app, UP, &holes).unwrap();
    assert_eq!(app.ops()[0].0, "Hole pattern");
}

#[test]
fn the_listener_hands_over_no_more_rows_than_its_fuel_allows() {
    let mut app = platte();
    let holes = json!({"job": "Platte", "x": 0, "y": 0, "columns": 2, "spacing_x": 10, "depth": 4, "tool_number": 2});
    // Each operation row has 5 or 6 cells.
    let mut n = 2;
    while app.panels.data[JOBS_PANEL].len() <= LISTENER_CELLS {
        run(&mut app, "hole-pattern", holes.clone()).unwrap();
        n += 1;
    }
    let all = app.panels.data.clone();
    app.read = 0;
    let reply = changed(&mut app);
    assert_eq!(reply["hint"], "Viele Zeilen: „Aktualisieren“ zeigt sie");
    assert!(app.read <= 1, "the listener read {} bytes of the document", app.read);
    // The button still shows them all.
    run(&mut app, REFRESH, json!({})).unwrap();
    assert_eq!(app.panels.data, all);
    assert!(app.rows().iter().any(|r| r.1 == format!("{n} Hole pattern")));
}

/// FCam 0.45.2: "Übersicht" (until 0.47.0 "FCam-Panels zeigen") opens all three panels again and fills the jobs, also when
/// the lists in the `cam` folder are missing.
#[test]
fn the_menu_entry_opens_every_panel_again_and_fills_the_jobs() {
    let mut app = platte();
    app.panels = Panels::default();
    let reply = run(&mut app, super::super::SHOW, json!({})).unwrap();
    for panel in [JOBS_PANEL, super::super::lists::TOOLS_PANEL, super::super::lists::MACHINES_PANEL] {
        assert_eq!(app.panels.shown.get(panel), Some(&true), "{panel} {reply}");
    }
    assert_eq!(reply["jobs"], 6);
    assert_eq!(app.rows().len(), 6);
    assert_eq!((reply["tools"].clone(), reply["machines"].clone()), (json!(0), json!(0)));
}
/// FCam 0.46.0: SolidCraft refuses `ui.clear-data` from a listener ("denied: ui.clear-data from
/// listener"). The listener overwrites the rows instead: a shorter list leaves nothing of the
/// longer one, not even a column the new row leaves empty.
#[test]
fn the_listener_replaces_the_rows_without_clearing_the_panel() {
    let mut app = platte();
    let before = app.rows();
    assert_eq!(before.len(), 6);
    let contour = app.row("1 Rectangle contour");
    let kept = (app.storage.document.clone(), app.storage.blobs.clone());
    press(&mut app, REMOVE, &contour).unwrap();
    let shorter = app.rows();
    assert_eq!(shorter.len(), 5);
    // Undo: the longer list again, then redo: the shorter one, each through the listener only.
    let after = (app.storage.document.clone(), app.storage.blobs.clone());
    (app.storage.document, app.storage.blobs) = kept;
    assert_eq!(changed(&mut app)["cached"], true);
    assert_eq!(app.rows(), before);
    (app.storage.document, app.storage.blobs) = after;
    assert_eq!(changed(&mut app)["cached"], true);
    assert_eq!(app.rows(), shorter);
    // The row that moved up keeps no column of the row that stood there.
    let tool_row = shorter.iter().position(|r| r.1 == "T1").unwrap();
    let state = app.panels.cell(JOBS_PANEL, &format!("{ROWS}/{tool_row}/tool"));
    assert_eq!(state, Some(&Cell::Text(String::new())));
    // The rows after the list are blanked, not left standing.
    let last = format!("{ROWS}/{}/name", shorter.len());
    assert_eq!(app.panels.cell(JOBS_PANEL, &last), Some(&Cell::Text(String::new())));
}

/// FCam 0.46.0: a setup picked in the panel takes a new operation. Its add button makes the setup
/// current and opens the operation's form for it; the form's Run then adds the operation there.
#[test]
fn a_picked_setup_takes_a_new_operation_from_the_second_toolbar() {
    let mut app = platte();
    run(&mut app, "setup", json!({"job": "Platte", "name": "Rückseite"})).unwrap();
    run(&mut app, REFRESH, json!({})).unwrap();
    let front = app.row("Aufspannung 1");
    press(&mut app, "panel-add-pattern", &front).unwrap();
    let (entry, form) = app.forms.pop().unwrap();
    assert_eq!(entry, "hole-pattern");
    assert_eq!(form, json!({"job": "Platte", "add": true, "setup": "Aufspannung 1"}));
    assert_eq!(app.storage.job("Platte")["current"], "Aufspannung 1");
    // The panel shows the setup as current at once.
    assert!(app.rows().iter().any(|r| r.1 == "Aufspannung 1" && r.3 == "aktuell"), "{:?}", app.rows());
    // The form's Run, with what the form carries: the operation goes into that setup.
    let mut fields = form.as_object().unwrap().clone();
    for (k, v) in json!({"at": "5, 5", "depth": 4, "tool_number": 2}).as_object().unwrap() {
        fields.insert(k.clone(), v.clone());
    }
    run(&mut app, "hole-pattern", Value::Object(fields.clone())).unwrap();
    let job = app.storage.job("Platte");
    assert_eq!(job["setups"][0]["operations"].as_array().unwrap().len(), 3);
    assert_eq!(job["setups"][1]["operations"].as_array().map_or(0, Vec::len), 0);
    // A form left open while another setup became current is refused, not put elsewhere.
    run(&mut app, "job", json!({"job": "Platte", "setup": "Rückseite", "kind": "current"})).unwrap();
    assert!(run(&mut app, "hole-pattern", Value::Object(fields)).is_err());
    // An operation row stands for its setup; without a pick the button says what to pick.
    let op = app.row("1 Rectangle contour");
    press(&mut app, "panel-add-bore", &op).unwrap();
    assert_eq!(app.forms.pop().unwrap().1["setup"], "Aufspannung 1");
    let e = press(&mut app, "panel-add-face", "").unwrap_err();
    assert!(e.reason.contains("Aufspannung"), "{}", e.reason);
    assert!(app.forms.is_empty());
}

/// The listener puts each kept cell into its row's slot by the path alone (FCam 0.52.1): any
/// other path is no slot, and the slots keep the panel's column order.
#[test]
fn a_cell_path_names_its_row_and_column() {
    assert_eq!(slot_of("/jobs/0/id"), Some((0, 0)));
    assert_eq!(slot_of("/jobs/12/indent"), Some((12, 1)));
    assert_eq!(slot_of("/jobs/3/state"), Some((3, ROW_KEYS.len())));
    for other in ["/jobs/x/id", "/jobs/1/other", "/rows/1/id", "/jobs/1", "/jobs//id", "jobs/1/id"] {
        assert_eq!(slot_of(other), None, "{other}");
    }
}

#[test]
fn an_operation_row_shows_its_height_semantics_and_a_missing_tool() {
    // UX-03: "Start bei"/"Ende bei" in the row's info, a tool the job does not have in its state.
    let mut app = platte();
    let mut job = app.storage.job("Platte");
    let params = &mut job["setups"][0]["operations"][0]["params"];
    params["start"] = json!("stock");
    params["end"] = json!("depth");
    job["setups"][0]["operations"][1]["params"]["tool_number"] = json!(7);
    app.storage.put_job("Platte", job);
    run(&mut app, REFRESH, json!({"panel": "jobs", "event": "press", "path": REFRESH})).unwrap();
    let info = |name: &str| {
        let i = app.rows().iter().position(|r| r.1 == name).unwrap();
        match app.panels.cell(JOBS_PANEL, &format!("{ROWS}/{i}/info")) {
            Some(Cell::Text(t)) => t.clone(),
            other => panic!("no info for {name}: {other:?}"),
        }
    };
    let state = |name: &str| {
        let i = app.rows().iter().position(|r| r.1 == name).unwrap();
        match app.panels.cell(JOBS_PANEL, &format!("{ROWS}/{i}/state")) {
            Some(Cell::Text(t)) => t.clone(),
            _ => String::new(),
        }
    };
    assert!(info("1 Rectangle contour").contains("Boden 5 mm unter dem Start · Start Rohteil-Oberkante"), "{}", info("1 Rectangle contour"));
    assert_eq!(state("2 Hole pattern"), "Missing T7");
    // The fast lite reading shows the same as the long one.
    let current = serde_json::to_vec(&app.storage.document).unwrap();
    let cells = cells(&current).unwrap();
    // Row 2 is the first operation: its info cell carries the height semantics.
    let info = cells.iter().find(|(p, _)| p == &format!("{ROWS}/2/info")).map(|(_, c)| c.clone());
    assert!(matches!(info, Some(Cell::Text(ref t)) if t.contains("Start Rohteil-Oberkante")), "{info:?}");
}

#[test]
fn a_machine_tool_is_not_reported_missing_and_hooks_read_no_files() {
    for setup_override in [false, true] {
        let mut app = platte();
        run(
            &mut app,
            "machine",
            json!({"name":"Test mill", "post":"linuxcnc",
            "x_min":-500,"x_max":500,"y_min":-500,"y_max":500,"z_min":-500,"z_max":500,
            "spindle_max":20000,"max_feed":5000}),
        )
        .unwrap();
        run(
            &mut app,
            "tool",
            json!({"ziel":"machine", "machine":"Test mill", "number":7,
            "kind":"flat_endmill","diameter":6,"flute_length":20,"feed":600,"spindle_rpm":12000}),
        )
        .unwrap();
        let mut stored = app.storage.job("Platte");
        if setup_override {
            stored["machine"] = json!("Unresolved job default");
            stored["setups"][0]["machine"] = json!("Test mill");
        } else {
            stored["machine"] = json!("Test mill");
        }
        stored["setups"][0]["operations"][0]["params"]["tool_number"] = json!(7);
        app.storage.put_job("Platte", stored);
        let overview = run(&mut app, "overview", json!({"data":true})).unwrap();
        let op = &overview["data"]["jobs"][0]["setups"][0]["operations"][0];
        assert!(op.get("problem").is_none(), "The resolved tool is valid: {op}");
        let posted = run(&mut app, "job", json!({"job":"Platte","kind":"post","save":false})).unwrap();
        assert_eq!(posted["readback"]["within"], true);
        let reads = app.file_reads;
        run(&mut app, REFRESH, json!({})).unwrap();
        assert_eq!(app.file_reads, reads, "Panel refresh must not resolve machine files");
        let state = app.rows().into_iter().find(|r| r.1 == "1 Rectangle contour").unwrap().3;
        assert_eq!(state, "", "The tool is unresolved in the panel, not known missing");
        let bytes = serde_json::to_vec(&app.storage.document).unwrap();
        let fast = cells(&bytes).unwrap();
        assert!(!fast.iter().any(|(p, _)| p == &format!("{ROWS}/2/state")));
        assert_eq!(app.file_reads, reads, "The listener's pure parser cannot read files");

        // The full overview must still report a truly missing machine tool, and skip must remain visible.
        let mut stored = app.storage.job("Platte");
        stored["setups"][0]["operations"][0]["params"]["tool_number"] = json!(99);
        stored["setups"][0]["operations"][0]["skip"] = json!(true);
        app.storage.put_job("Platte", stored);
        let overview = run(&mut app, "overview", json!({"data":true})).unwrap();
        assert_eq!(overview["data"]["jobs"][0]["setups"][0]["operations"][0]["problem_detail"], json!({"code":"missing_tool", "number":99}));
        let bytes = serde_json::to_vec(&app.storage.document).unwrap();
        let rows = rows(&bytes).unwrap();
        assert_eq!(rows.iter().find(|r| r.name == "1 Rectangle contour").unwrap().state, "übersprungen");
    }
}
