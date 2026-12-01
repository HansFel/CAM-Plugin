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

    fn clear_panel(&mut self, panel: &str) -> Result<(), EntryError> {
        self.panels.clear(panel);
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
        (0..)
            .map_while(|i| {
                let id = text(format!("{ROWS}/{i}/id"))?;
                Some((id, text(format!("{ROWS}/{i}/name"))?, text(format!("{ROWS}/{i}/kind"))?, text(format!("{ROWS}/{i}/state"))?))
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
    let indents: Vec<Option<&Cell>> = (0..6).map(|i| app.panels.cell(JOBS_PANEL, &format!("{ROWS}/{i}/indent"))).collect();
    let expected = [0, 1, 2, 2, 1, 1].map(Cell::Integer);
    assert_eq!(indents, expected.iter().map(Some).collect::<Vec<_>>());
    assert_eq!(rows[1].3, "aktuell");
    // Every id reads back as what its row shows.
    for row in &rows {
        assert!(RowRef::parse(&row.0).is_some(), "{}", row.0);
    }
    assert_eq!(RowRef::parse(&rows[0].0), Some(RowRef::Job { job: "Platte".into() }));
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
