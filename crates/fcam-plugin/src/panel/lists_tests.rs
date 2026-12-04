use super::*;
use crate::testhost::{Panels, Storage};
use crate::{EntryError, Host, execute_with};
use std::collections::BTreeMap;

/// The granted `cam` folder, FCam's panels and the forms asked for, in memory.
#[derive(Default)]
struct App {
    storage: Storage,
    files: BTreeMap<String, Vec<u8>>,
    panels: Panels,
    forms: Vec<(String, Value)>,
    /// The form's live preview: `plugin.preview` says so.
    preview: bool,
    /// Files read.
    reads: usize,
    /// FCam's per-user settings (`user-storage@0.1`).
    settings: BTreeMap<String, String>,
}

impl Host for App {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        if command == crate::PREVIEW {
            return Ok(json!({"preview": self.preview}));
        }
        self.storage.handle(command, &args).unwrap_or_else(|| Err(EntryError::host(command, "no design in this test")))
    }

    fn write_file(&mut self, _grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
        self.files.insert(path.into(), data.to_vec());
        Ok(())
    }

    fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        self.reads += 1;
        self.files.get(path).cloned().ok_or_else(|| EntryError::host(crate::job::READ_FILE, format!("{grant}: {path}: no such file")))
    }

    fn open_form(&mut self, entry: &str, params: Value) -> Result<(), EntryError> {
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

    fn user_get(&mut self, key: &str) -> Result<Option<String>, EntryError> {
        Ok(self.settings.get(key).cloned())
    }

    fn user_set(&mut self, key: &str, json: &str) -> Result<(), EntryError> {
        self.settings.insert(key.into(), json.into());
        Ok(())
    }
}

impl App {
    /// `panel`'s rows as (id, name, kind, info, indent).
    fn rows(&self, panel: &str) -> Vec<(String, String, String, String, i64)> {
        let text = |path: String| match self.panels.cell(panel, &path) {
            Some(Cell::Text(t)) => Some(t.clone()),
            _ => None,
        };
        let column = |i: usize, key: &str| text(format!("{ROWS}/{i}/{key}")).unwrap_or_default();
        (0..)
            .map_while(|i| {
                let id = text(format!("{ROWS}/{i}/id"))?;
                let indent = match self.panels.cell(panel, &format!("{ROWS}/{i}/indent")) {
                    Some(Cell::Integer(n)) => *n,
                    _ => 0,
                };
                Some((id, column(i, "name"), column(i, "kind"), column(i, "info"), indent))
            })
            .collect()
    }

    fn row(&self, panel: &str, name: &str) -> String {
        self.rows(panel).into_iter().find(|r| r.1 == name).unwrap_or_else(|| panic!("no row `{name}` in {:?}", self.rows(panel))).0
    }
}

fn run(app: &mut App, entry: &str, params: Value) -> Result<Value, EntryError> {
    execute_with(app, entry, &params.to_string()).map(|text| serde_json::from_str(&text).unwrap())
}

/// What the panel sends for its button of `action`: the jobs panel's entry, with the panel named.
fn press(app: &mut App, panel: &str, action: &str, row: &str) -> Result<Value, EntryError> {
    let entry = match action {
        TOOLS_REFRESH | MACHINES_REFRESH => jobs::REFRESH,
        TOOLS_NEW | MACHINES_NEW => jobs::NEW,
        TOOLS_OPEN | MACHINES_OPEN => jobs::OPEN,
        other => other,
    };
    assert_eq!(route(entry, Some(panel)).unwrap_or(entry), action, "{panel} has no button for `{action}`");
    run(app, entry, json!({"panel": panel, "event": "press", "path": entry, "row": row, "value": null}))
}

fn library_tool(app: &mut App, number: u32, kind: &str, diameter: f64) {
    let tool =
        json!({"ziel": "library", "number": number, "kind": kind, "diameter": diameter, "flute_length": 22, "feed": 500, "spindle_rpm": 10000});
    run(app, "tool", tool).unwrap();
}

#[test]
fn the_tools_panel_shows_the_library_and_follows_the_tool_entry() {
    let mut app = App::default();
    // An empty library says how to fill it; its row is no tool.
    let reply = press(&mut app, TOOLS_PANEL, TOOLS_REFRESH, "").unwrap();
    assert_eq!(reply["rows"], json!([]));
    let rows = app.rows(TOOLS_PANEL);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "hint");
    assert!(press(&mut app, TOOLS_PANEL, TOOLS_OPEN, "hint").is_err());
    // The `tool` entry writes the library; the panel shows it at once, by number.
    library_tool(&mut app, 4, "drill", 5.0);
    library_tool(&mut app, 1, "flat_endmill", 6.0);
    let rows = app.rows(TOOLS_PANEL);
    let shown: Vec<(&str, &str)> = rows.iter().map(|r| (r.1.as_str(), r.2.as_str())).collect();
    assert_eq!(shown, [("T1", "Schaftfräser"), ("T4", "Bohrer")]);
    assert!(rows[0].3.starts_with("Ø6 · Schneide 22"), "{}", rows[0].3);
    assert!(rows.iter().all(|r| r.4 == 0));
    // A job's tool is not the library's: the panel stays as it was.
    run(&mut app, "setup", json!({"job": "Platte", "new": true})).unwrap();
    run(&mut app, "tool", json!({"job": "Platte", "number": 7, "kind": "flat_endmill", "diameter": 3})).unwrap();
    assert_eq!(app.rows(TOOLS_PANEL).len(), 2);
}

#[test]
fn a_library_row_opens_the_tool_form_and_new_takes_a_free_number() {
    let mut app = App::default();
    library_tool(&mut app, 1, "flat_endmill", 6.0);
    library_tool(&mut app, 2, "drill", 5.0);
    let row = app.row(TOOLS_PANEL, "T2");
    // A double click (`on_edit`) and the button send the same event.
    run(&mut app, jobs::OPEN, json!({"panel": TOOLS_PANEL, "event": "edit", "path": ROWS, "row": row, "value": null})).unwrap();
    let (entry, form) = app.forms.pop().unwrap();
    assert_eq!(entry, "tool");
    assert_eq!((form["ziel"].as_str(), form["number"].as_u64(), form["kind"].as_str()), (Some("library"), Some(2), Some("drill")));
    assert_eq!(form["diameter"], 5.0);
    press(&mut app, TOOLS_PANEL, TOOLS_NEW, "").unwrap();
    let (entry, form) = app.forms.pop().unwrap();
    assert_eq!(entry, "tool");
    assert_eq!(form, json!({"ziel": "library", "action": "add", "number": 3, "kind": "flat_endmill"}));
    // A tool gone since the panel showed it is refused, not another one opened.
    run(&mut app, "tool", json!({"ziel": "library", "number": 2, "remove": true})).unwrap();
    let e = press(&mut app, TOOLS_PANEL, TOOLS_OPEN, &row).unwrap_err();
    assert!(e.reason.contains("älteren Stand"), "{}", e.reason);
    assert!(app.forms.is_empty());
}

#[test]
fn the_machines_panel_shows_each_machine_with_its_tool_set_and_opens_their_forms() {
    let mut app = App::default();
    let mill = json!({"name": "Fräse", "x_min": 0, "x_max": 300, "y_min": 0, "y_max": 200, "z_min": -100, "z_max": 0, "spindle_max": 18000, "max_feed": 3000, "post": "linuxcnc"});
    run(&mut app, "machine", mill).unwrap();
    run(&mut app, "machine", json!({"name": "Brenner", "kind": "plasma"})).unwrap();
    let t = json!({"ziel": "machine", "machine": "Fräse", "number": 3, "kind": "flat_endmill", "diameter": 8, "flute_length": 25});
    run(&mut app, "tool", t).unwrap();
    let rows = app.rows(MACHINES_PANEL);
    let shown: Vec<(&str, &str, i64)> = rows.iter().map(|r| (r.1.as_str(), r.2.as_str(), r.4)).collect();
    assert_eq!(shown, [("Brenner", "Plasma", 0), ("Fräse", "Fräse", 0), ("T3", "Schaftfräser", 1)]);
    assert_eq!(rows[1].3, "Weg 300 × 200 × 100 · F3000 · S18000 · LinuxCNC · 1 Werkzeuge");
    // The machine row opens the machine form, its tool row the tool form on the machine.
    let row = app.row(MACHINES_PANEL, "Fräse");
    press(&mut app, MACHINES_PANEL, MACHINES_OPEN, &row).unwrap();
    let (entry, form) = app.forms.pop().unwrap();
    assert_eq!((entry.as_str(), form["name"].as_str(), form["x_max"].as_f64()), ("machine", Some("Fräse"), Some(300.0)));
    let tool_row = app.row(MACHINES_PANEL, "T3");
    press(&mut app, MACHINES_PANEL, MACHINES_OPEN, &tool_row).unwrap();
    let (entry, form) = app.forms.pop().unwrap();
    assert_eq!(entry, "tool");
    assert_eq!((form["ziel"].as_str(), form["machine"].as_str(), form["number"].as_u64()), (Some("machine"), Some("Fräse"), Some(3)));
    // "Werkzeug dazu" on the machine or one of its tools: the next free number of that machine.
    press(&mut app, MACHINES_PANEL, MACHINES_TOOL, &tool_row).unwrap();
    let (_, form) = app.forms.pop().unwrap();
    assert_eq!(form, json!({"ziel": "machine", "machine": "Fräse", "action": "add", "number": 1, "kind": "flat_endmill"}));
    let e = press(&mut app, MACHINES_PANEL, MACHINES_TOOL, "").unwrap_err();
    assert!(e.reason.contains("Maschine"), "{}", e.reason);
    // "Neue Maschine": a name the list does not have.
    press(&mut app, MACHINES_PANEL, MACHINES_NEW, "").unwrap();
    assert_eq!(app.forms.pop().unwrap(), ("machine".to_owned(), json!({"name": "Maschine 1"})));
}

#[test]
fn the_forms_preview_neither_reads_nor_shows_the_lists() {
    let mut app = App::default();
    library_tool(&mut app, 1, "flat_endmill", 6.0);
    let shown = app.panels.data.clone();
    let reads = app.reads;
    app.preview = true;
    // The preview's run drops its write, so the panel is not shown again from the file.
    let _ = run(&mut app, "tool", json!({"ziel": "library", "number": 2, "kind": "drill", "diameter": 4}));
    assert_eq!(app.reads, reads, "the preview read a file");
    assert_eq!(app.panels.data, shown);
}

#[test]
fn row_ids_read_back() {
    for row in [RowRef::Tool(12), RowRef::Machine("Fräse \"alt\"".into()), RowRef::MachineTool("A/B".into(), 9999)] {
        assert_eq!(RowRef::parse(&row.id()), Some(row));
    }
    assert_eq!(RowRef::parse("hint"), None);
    assert_eq!(RowRef::parse("[\"tool\", -1]"), None);
}

/// A filter field's change, as the panel sends it: SolidCraft writes the typed value as serde
/// does, a text field's `"5"` as `{"text": "5"}`, a number as `{"number": 5.0}`.
fn change(app: &mut App, key: &str, value: Value) -> Result<Value, EntryError> {
    let typed = match value {
        Value::String(text) => json!({"text": text}),
        Value::Number(n) => json!({"number": n}),
        other => other,
    };
    run(app, TOOLS_FILTER, json!({"panel": TOOLS_PANEL, "event": "change", "path": format!("{FILTER}/{key}"), "value": typed}))
}

/// FCam 0.48.0: the tools panel filters by kind, diameter, flute length and text; the filter is
/// kept in FCam's per-user settings, so "Aktualisieren" and the next session keep it.
#[test]
fn the_tools_panel_filters_by_kind_diameter_length_and_text() {
    let mut app = App::default();
    library_tool(&mut app, 1, "flat_endmill", 6.0);
    library_tool(&mut app, 2, "flat_endmill", 10.0);
    library_tool(&mut app, 3, "drill", 5.0);
    run(&mut app, "tool", json!({"ziel": "library", "number": 4, "kind": "flat_endmill", "diameter": 3, "flute_length": 8})).unwrap();
    let names = |app: &App| app.rows(TOOLS_PANEL).into_iter().map(|r| r.1).collect::<Vec<_>>();
    assert_eq!(names(&app), ["T1", "T2", "T3", "T4"]);
    // Kind: the panel sends the choice's text.
    let reply = change(&mut app, "kind", json!("Schaftfräser")).unwrap();
    assert_eq!(reply["of"], 4);
    assert_eq!(names(&app), ["T1", "T2", "T4", "3 von 4 Werkzeugen; „Filter leeren“ zeigt alle"]);
    assert_eq!(app.panels.cell(TOOLS_PANEL, "/filter/kind"), Some(&Cell::Text("Schaftfräser".into())));
    // Diameter from and to, in mm, typed as text (a comma too); the form shows them again as text,
    // empty for no limit, so a typed digit never lands beside a "0".
    assert_eq!(app.panels.cell(TOOLS_PANEL, "/filter/d_min"), Some(&Cell::Text(String::new())));
    change(&mut app, "d_min", json!("5")).unwrap();
    change(&mut app, "d_max", json!("8,5")).unwrap();
    assert_eq!(names(&app)[..1], ["T1"]);
    assert_eq!(app.panels.cell(TOOLS_PANEL, "/filter/d_min"), Some(&Cell::Text("5".into())));
    assert_eq!(app.panels.cell(TOOLS_PANEL, "/filter/d_max"), Some(&Cell::Text("8.5".into())));
    // Emptied: no limit again; a script may still send a number.
    change(&mut app, "d_max", json!("")).unwrap();
    assert_eq!(names(&app)[..2], ["T1", "T2"]);
    change(&mut app, "d_max", json!(8.0)).unwrap();
    assert_eq!(names(&app)[..1], ["T1"]);
    // "Aktualisieren" keeps the filter: it is a setting, not panel state.
    press(&mut app, TOOLS_PANEL, TOOLS_REFRESH, "").unwrap();
    assert_eq!(names(&app)[..1], ["T1"]);
    // Nothing fits: the row says so and how to see all.
    change(&mut app, "length_min", json!(30.0)).unwrap();
    let rows = app.rows(TOOLS_PANEL);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].1.starts_with("Kein Werkzeug passt zum Filter (4 in der Bibliothek)"), "{rows:?}");
    // "Filter leeren" (the button: its own entry as the path) shows all again.
    let reply = run(&mut app, TOOLS_FILTER, json!({"panel": TOOLS_PANEL, "event": "press", "path": TOOLS_FILTER, "row": "", "value": null})).unwrap();
    assert_eq!(reply["empty"], true);
    assert_eq!(names(&app), ["T1", "T2", "T3", "T4"]);
    assert_eq!(app.panels.cell(TOOLS_PANEL, "/filter/kind"), Some(&Cell::Text(ALL_KINDS.into())));
    // Text: every word in the number, the kind or the description, ignoring case.
    change(&mut app, "text", json!("T4")).unwrap();
    assert_eq!(names(&app)[..1], ["T4"]);
    change(&mut app, "text", json!("t3 bohrer")).unwrap();
    assert_eq!(names(&app)[..1], ["T3"]);
    change(&mut app, "kind", json!(ALL_KINDS)).unwrap();
    assert_eq!(names(&app)[..1], ["T3"], "the text still holds");
    assert_eq!(change(&mut app, "nope", json!(1)).unwrap_err().field, "path");
    assert!(change(&mut app, "d_min", json!("x")).is_err());
    // A script's plain value still works, and "none" clears a field.
    let plain = |app: &mut App, key: &str, value: Value| {
        run(app, TOOLS_FILTER, json!({"panel": TOOLS_PANEL, "event": "change", "path": format!("{FILTER}/{key}"), "value": value}))
    };
    plain(&mut app, "d_min", json!("4")).unwrap();
    assert_eq!(app.panels.cell(TOOLS_PANEL, "/filter/d_min"), Some(&Cell::Text("4".into())));
    plain(&mut app, "d_min", json!("none")).unwrap();
    assert_eq!(app.panels.cell(TOOLS_PANEL, "/filter/d_min"), Some(&Cell::Text(String::new())));
}

/// The filter's kind field offers every kind the library holds, by the panel's names.
#[test]
fn the_kind_filter_offers_every_kind() {
    let choices = kind_choices();
    assert_eq!(choices[0], ALL_KINDS);
    assert_eq!(choices.len(), fcam_core::ToolKind::ALL.len() + 1);
    for kind in fcam_core::ToolKind::ALL {
        let label = crate::sheet::kind_label(*kind);
        assert_eq!(Filter::default().with("kind", &json!(label)).unwrap().kind, Some(*kind));
    }
}
