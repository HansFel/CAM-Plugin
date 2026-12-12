use super::*;
use crate::testhost::Panels;
use crate::{ENTRIES, EntryError, Host};
use serde_json::Value;

/// The manifest FCam ships.
const MANIFEST: &str = include_str!("../../../../plugin/plugin.json");

fn manifest() -> Value {
    serde_json::from_str(MANIFEST).unwrap()
}

/// Every entry a layout or a workspace names.
fn named_entries(d: &Declarations) -> Vec<String> {
    let mut names = Vec::new();
    for panel in &d.panels {
        for node in &panel.layout.nodes {
            match &node.widget {
                Widget::Button(b) => names.push(b.entry.clone()),
                Widget::Toolbar(bs) => names.extend(bs.iter().map(|b| b.entry.clone())),
                Widget::Form(f) => names.extend(f.fields.iter().filter_map(|f| f.on_change.clone())),
                Widget::ItemList(l) | Widget::ItemTree(l) => names.extend(l.on_select.clone()),
                Widget::Table(t) => names.extend(t.on_select.iter().chain(&t.on_edit).cloned()),
                _ => {}
            }
        }
    }
    for w in &d.workspaces {
        names.extend(w.ribbon.iter().flat_map(|t| &t.groups).flat_map(|g| g.entries.clone()));
        names.extend(w.on_enter.iter().chain(&w.on_exit).cloned());
    }
    names
}

#[test]
fn the_manifest_declares_the_jobs_panel_and_describe_returns_exactly_it() {
    let m = manifest();
    assert!(m["capabilities"].as_array().unwrap().iter().any(|c| c == "ui@0.1"), "ui@0.1 is missing");
    let d = declarations();
    // `FCAM_WRITE_LAYOUTS=1`: writes the layout files (`plugin/layouts/<panel>.json`) from the code.
    if std::env::var_os("FCAM_WRITE_LAYOUTS").is_some() {
        for panel in &d.panels {
            let text = serde_json::to_string_pretty(&panel.layout).unwrap() + "\n";
            std::fs::write(super::layout_path(&format!("layouts/{}.json", panel.id)), text).unwrap();
        }
    }
    // What `describe` builds in code is exactly what the manifest declares, each panel's layout
    // in its own file (FCam 0.49.2: they took a tenth of plugin.json's 64 KiB cap of then).
    assert_eq!(Ok(d.clone()), parse(MANIFEST));
    for (panel, declared) in d.panels.iter().zip(m["runtime"]["ui"]["panels"].as_array().unwrap()) {
        assert_eq!(declared["layout"], serde_json::json!({"file": format!("layouts/{}.json", panel.id)}), "{}", panel.id);
    }
    assert_eq!(d.ui_version, 1, "ui_version 2 (controls) works only from plugin.json, not through describe");
    assert!(d.panels.iter().any(|p| p.id == JOBS_PANEL));
}

#[test]
fn the_panels_stay_within_the_hosts_limits() {
    let manifest: serde_json::Value = serde_json::from_str(MANIFEST).unwrap();
    assert!(manifest["runtime"]["entries"].as_array().unwrap().len() <= 32, "SolidCraft permits at most 32 plugin entries");
    // SolidCraft 0.53 `crates/craft-plugin/src/ui.rs`.
    let d = declarations();
    assert!(d.panels.len() <= 8);
    assert!(d.workspaces.len() <= 2);
    for panel in &d.panels {
        assert!(!panel.zones.is_empty() && panel.zones.len() <= 3, "{}: zones", panel.id);
        let ok = panel.id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_');
        assert!(ok, "{}: panel id", panel.id);
        let layout = &panel.layout;
        assert!((layout.root as usize) < layout.nodes.len(), "{}: root", panel.id);
        let widgets: usize = layout
            .nodes
            .iter()
            .map(|n| {
                1 + match &n.widget {
                    Widget::Toolbar(b) => b.len(),
                    Widget::Form(f) => f.fields.len(),
                    Widget::Table(t) => t.columns.len(),
                    _ => 0,
                }
            })
            .sum();
        assert!(widgets <= 512, "{}: {widgets} widgets", panel.id);
    }
    for w in &d.workspaces {
        assert!(w.ribbon.len() <= 6, "{}: ribbon tabs", w.id);
        let entries: usize = w.ribbon.iter().flat_map(|t| &t.groups).map(|g| g.entries.len()).sum();
        assert!(entries <= 60, "{}: {entries} ribbon entries", w.id);
    }
}

#[test]
fn every_entry_a_panel_or_workspace_names_exists() {
    let d = declarations();
    for name in named_entries(&d) {
        assert!(ENTRIES.contains(&name.as_str()), "`{name}` is not one of FCam's entries");
    }
    // Workspace hooks must be read entries (1 s, no edits).
    let m = manifest();
    for hook in d.workspaces.iter().flat_map(|w| w.on_enter.iter().chain(&w.on_exit)) {
        let entry = m["runtime"]["entries"].as_array().unwrap().iter().find(|e| e["name"] == hook.as_str()).unwrap();
        assert_eq!(entry["effect"], "read", "workspace hook `{hook}`");
    }
}

/// FCam 0.44.0: the workspace "Fertigung" holds every operation entry once in its ribbon, docks the
/// jobs panel where that panel may go, keeps the browser and refreshes on entering.
#[test]
fn the_fertigung_workspace_holds_every_operation_once_and_docks_the_jobs_panel() {
    let d = declarations();
    let [w] = d.workspaces.as_slice() else { panic!("one workspace: {:?}", d.workspaces) };
    assert_eq!((w.id.as_str(), w.name.as_str(), w.icon.as_str()), (WORKSPACE, "Fertigung", "cam"));
    assert_eq!(w.applies_to, vec![DesignKind::Part]);
    let placed: Vec<&str> = w.ribbon.iter().flat_map(|t| &t.groups).flat_map(|g| &g.entries).map(String::as_str).collect();
    let mut once = placed.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), placed.len(), "an entry twice in the ribbon: {placed:?}");
    for entry in crate::OFFERED_ENTRIES.iter().chain(&["setup", "tool", "machine", "job"]) {
        assert!(placed.contains(entry), "`{entry}` is not in the ribbon");
    }
    // FCam 0.46.0: only operations made from the model or its sketches are offered.
    assert!(!placed.contains(&"rect"), "the typed rectangle is offered: {placed:?}");
    // Distinct tab names, and group names distinct within each tab (the host refuses repeats).
    let mut tabs: Vec<&str> = w.ribbon.iter().map(|t| t.name.as_str()).collect();
    tabs.dedup();
    assert_eq!(tabs.len(), w.ribbon.len());
    for (zone, ids) in &w.panels {
        for id in ids {
            let panel = d.panels.iter().find(|p| p.id == *id).unwrap_or_else(|| panic!("no panel `{id}`"));
            assert!(panel.zones.contains(zone), "`{id}` may not dock at {zone:?}");
        }
    }
    // FCam 0.45.0: the tool library and the machine list dock beside the jobs. The help (FCam
    // 0.50.2) too: a plugin workspace holds only the panels it places, so "FCam Hilfe" opened
    // nothing in "Fertigung" while the help was left out.
    let right = vec![JOBS_PANEL.to_owned(), lists::TOOLS_PANEL.to_owned(), lists::MACHINES_PANEL.to_owned(), help::HELP_PANEL.to_owned()];
    assert_eq!(w.panels, vec![(DockZone::Right, right)]);
    assert_eq!(d.panels.len(), 4);
    // The app's own panels stay, the sketch palette among them (FCam 0.45.1).
    for kept in ["browser", "sketch-options", "history"] {
        assert!(w.builtin_panels.iter().any(|p| p == kept), "`{kept}` is hidden in the workspace");
    }
    assert_eq!((w.on_enter.as_deref(), w.on_exit.as_deref()), (Some(jobs::REFRESH), None));
}

#[test]
fn the_declarations_read_the_json_the_way_the_host_does() {
    // The worked example of SolidCraft 0.53's docs/plugins.md, "Plugin workspaces".
    let ui = r#"{
        "ui_version": 1,
        "panels": [{
          "id": "operations", "title": "Operations", "zones": ["right", "bottom"],
          "layout": {"root": 0, "nodes": [
            {"widget": {"group": [1, 2, 3]}},
            {"widget": {"text": "Choose an operation."}},
            {"widget": {"button": {"label": "Pocket", "icon": null, "entry": "pocket"}}},
            {"widget": {"table": {"bind": "/jobs", "row_id": "id",
              "columns": [{"key": "name", "label": "Operation", "unit": null}],
              "select": "single", "on_select": null, "on_edit": "edit"}}}
          ]}
        }],
        "workspaces": [{
          "id": "cam", "name": "Manufacture", "icon": "ws_design", "applies_to": ["part", "assembly"],
          "ribbon": [{"name": "Machining", "groups": [{"name": "Operations", "entries": ["pocket"]}]}],
          "panels": [["right", ["operations"]]],
          "builtin_panels": ["browser"], "on_enter": "ws_enter", "on_exit": "ws_exit"
        }]
    }"#;
    let d: Declarations = serde_json::from_str(ui).unwrap();
    assert_eq!(d.workspaces[0].panels, vec![(DockZone::Right, vec!["operations".to_owned()])]);
    assert!(
        matches!(&d.panels[0].layout.nodes[3].widget, Widget::Table(t) if t.select == SelectionMode::Single && t.on_edit.as_deref() == Some("edit"))
    );
    // Widget names are kebab-case, as in the WIT.
    let other: Declarations = serde_json::from_str(
        r#"{"ui_version": 1, "panels": [{"id": "p", "title": "P", "zones": ["left"],
            "layout": {"root": 0, "nodes": [{"widget": {"empty-state": "Nothing yet."}}]}}]}"#,
    )
    .unwrap();
    assert_eq!(other.panels[0].layout.nodes[0].widget, Widget::EmptyState("Nothing yet.".into()));
    // A field the host does not know is refused, as the host refuses it.
    let unknown = r#"{"ui_version": 1, "panels": [], "theme": "dark"}"#;
    assert!(serde_json::from_str::<Declarations>(unknown).is_err());
}

/// A host that only keeps FCam's panels.
#[derive(Default)]
struct PanelHost {
    panels: Panels,
}

impl Host for PanelHost {
    fn run(&mut self, command: &str, _args: Value) -> Result<Value, EntryError> {
        Err(EntryError::host(command, "not in this test"))
    }

    fn set_panel_data(&mut self, panel: &str, cells: &[(String, Cell)]) -> Result<(), EntryError> {
        self.panels.set(panel, cells)
    }

    fn clear_panel(&mut self, panel: &str) -> Result<(), EntryError> {
        self.panels.clear(panel);
        Ok(())
    }

    fn show_panel(&mut self, panel: &str, visible: bool) -> Result<(), EntryError> {
        self.panels.shown.insert(panel.to_owned(), visible);
        Ok(())
    }
}

#[test]
fn panel_cells_merge_by_path_and_clear_empties_the_panel() {
    let mut host = PanelHost::default();
    let cells = vec![("/jobs/0/id".to_owned(), Cell::Text("a".into())), ("/jobs/0/indent".to_owned(), Cell::Integer(1))];
    host.set_panel_data(JOBS_PANEL, &cells).unwrap();
    host.set_panel_data(JOBS_PANEL, &[("/jobs/0/indent".to_owned(), Cell::Integer(2))]).unwrap();
    assert_eq!(host.panels.cell(JOBS_PANEL, "/jobs/0/id"), Some(&Cell::Text("a".into())));
    assert_eq!(host.panels.cell(JOBS_PANEL, "/jobs/0/indent"), Some(&Cell::Integer(2)));
    // The host refuses a path without a leading slash or with an empty segment.
    assert!(host.set_panel_data(JOBS_PANEL, &[("jobs/0".to_owned(), Cell::None)]).is_err());
    assert!(host.set_panel_data(JOBS_PANEL, &[("/jobs//0".to_owned(), Cell::None)]).is_err());
    host.show_panel(JOBS_PANEL, true).unwrap();
    assert_eq!(host.panels.shown.get(JOBS_PANEL), Some(&true));
    host.clear_panel(JOBS_PANEL).unwrap();
    assert_eq!(host.panels.cell(JOBS_PANEL, "/jobs/0/id"), None);
}

#[test]
fn a_host_without_panels_ignores_them() {
    struct Plain;
    impl Host for Plain {
        fn run(&mut self, command: &str, _args: Value) -> Result<Value, EntryError> {
            Err(EntryError::host(command, "not in this test"))
        }
    }
    let mut host = Plain;
    assert!(host.set_panel_data(JOBS_PANEL, &[("/x".to_owned(), Cell::Flag(true))]).is_ok());
    assert!(host.clear_panel(JOBS_PANEL).is_ok());
    assert!(host.show_panel(JOBS_PANEL, false).is_ok());
}

/// FCam 0.46.0: the menu and the ribbon offer only operations made from the model or its
/// sketches; the typed rectangle stays runnable (jobs, scripts, its edit form) without a place.
#[test]
fn only_operations_from_the_model_or_its_sketches_have_a_menu_or_ribbon_place() {
    let m = manifest();
    for e in m["runtime"]["entries"].as_array().unwrap() {
        let name = e["name"].as_str().unwrap();
        if !crate::OPERATION_ENTRIES.contains(&name) {
            continue;
        }
        let slots: Vec<&str> = e["slots"].as_array().map(|s| s.iter().filter_map(|s| s["kind"].as_str()).collect()).unwrap_or_default();
        if crate::OFFERED_ENTRIES.contains(&name) {
            assert_eq!(slots, ["menu", "ribbon"], "`{name}`");
        } else {
            assert!(slots.is_empty(), "`{name}` is offered: {slots:?}");
        }
    }
    let pattern = &m["runtime"]["entries"].as_array().unwrap().iter().find(|e| e["name"] == "hole-pattern").unwrap()["input_schema"]["properties"];
    for typed in ["x", "y", "columns", "rows", "spacing_x", "spacing_y"] {
        assert!(pattern.get(typed).is_none(), "the hole pattern's dialog still has `{typed}`");
    }
}
/// FCam 0.47.0: SolidCraft 0.53 cuts a ribbon button's label after about six characters per
/// word ("Aufsp…", "Werkz…"), so every FCam ribbon label keeps its words that short; the menu
/// entry "Übersicht" opens the docked panels, and the fixed overview window has no place.
#[test]
fn ribbon_labels_fit_and_the_overview_opens_the_panels() {
    let m = manifest();
    let entries = m["runtime"]["entries"].as_array().unwrap();
    for e in entries {
        for slot in e["slots"].as_array().into_iter().flatten().filter(|s| s["kind"] == "ribbon") {
            let label = slot["name"].as_str().unwrap();
            assert!(label.split_whitespace().all(|w| w.chars().count() <= 6), "`{}`: ribbon label `{label}` is cut", e["name"]);
        }
    }
    let slots = |name: &str| entries.iter().find(|e| e["name"] == name).unwrap()["slots"].clone();
    assert!(slots("overview").is_null(), "the overview window still has a menu place");
    assert_eq!(slots(SHOW)[0], json!({"kind": "menu", "name": "Übersicht"}));
}

/// FCam 0.49.1: "FCam Hilfe" (the entry `about`) opens the help panel with a row per term in
/// every tab, and still names the entries and posts.
#[test]
fn the_help_opens_its_panel_with_every_topic_filled() {
    let mut host = PanelHost::default();
    let reply = crate::execute_with(&mut host, "about", "{}").unwrap();
    let reply: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(reply["entries"], serde_json::json!(ENTRIES));
    assert_eq!(reply["help"][0], "Start");
    // The first row of "Start" names the plugin's version.
    let version = Cell::Text(format!("FCam {}, für SolidCraft 0.62 oder neuer", env!("CARGO_PKG_VERSION")));
    assert_eq!(host.panels.cell(help::HELP_PANEL, "/start/0/text"), Some(&version));
    // The oldest SolidCraft the help names is the one plugin.json asks for.
    let oldest = manifest()["min_host_version"].as_str().unwrap().to_owned();
    assert_eq!(oldest.rsplit_once('.').unwrap().0, "0.62", "{oldest}");
    assert_eq!(host.panels.shown.get(help::HELP_PANEL), Some(&true));
    for topic in help::TOPICS {
        assert!(!topic.rows.is_empty() && !topic.rows[0].0.is_empty(), "{}", topic.label);
        assert!(topic.intro.ends_with('.') && topic.intro.chars().count() <= 300, "{}: its paragraph", topic.label);
        for (i, (_, text)) in topic.rows.iter().enumerate() {
            assert_eq!(host.panels.cell(help::HELP_PANEL, &format!("{}/{i}/text", topic.bind)), Some(&Cell::Text((*text).into())));
            assert!(text.chars().count() <= 120, "{}: a short row: {text}", topic.label);
        }
    }
    // Every job action the help names is one the form offers.
    let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
    let job = manifest["runtime"]["entries"].as_array().unwrap().iter().find(|e| e["name"] == "job").unwrap();
    let titles: Vec<&str> =
        job["input_schema"]["properties"]["kind"]["oneOf"].as_array().unwrap().iter().map(|o| o["title"].as_str().unwrap()).collect();
    assert_eq!(titles.len(), 15);
    let job_help = help::TOPICS.iter().find(|t| t.label == "Job").unwrap();
    for title in titles {
        assert!(job_help.rows.iter().any(|(term, _)| *term == format!("Aktion: {title}")), "the help explains `{title}`");
    }
}

/// The job form's actions, now with German titles, are still exactly FCam's job kinds.
#[test]
fn every_job_action_of_the_form_is_a_job_kind() {
    let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
    let job = manifest["runtime"]["entries"].as_array().unwrap().iter().find(|e| e["name"] == "job").unwrap();
    for o in job["input_schema"]["properties"]["kind"]["oneOf"].as_array().unwrap() {
        assert!(serde_json::from_value::<crate::job::JobKind>(o["const"].clone()).is_ok(), "{o}");
    }
}

/// The help stays out of the dock until „FCam Hilfe“ opens it; the other panels dock as soon as
/// FCam loads (FCam 0.55.0). FCam 0.51.0 to 0.52.0 hid the help too, but SolidCraft 0.55 kept a
/// hidden panel that the workspace placed closed for good, so 0.52.1 to 0.54.1 docked it from the
/// start; SolidCraft 0.59 opens it on `show-panel` (#26946). The host takes the flag from
/// plugin.json, so the code's declaration must say the same (the manifest test compares them).
#[test]
fn only_the_help_starts_hidden_and_about_shows_it() {
    for panel in &declarations().panels {
        assert_eq!(panel.initially_visible, panel.id != help::HELP_PANEL, "{}", panel.id);
    }
    let declared = &manifest()["runtime"]["ui"]["panels"];
    for panel in declared.as_array().unwrap() {
        let hidden = panel.get("initially_visible") == Some(&serde_json::json!(false));
        assert_eq!(hidden, panel["id"] == help::HELP_PANEL, "{}", panel["id"]);
    }
    let placed = &manifest()["runtime"]["ui"]["workspaces"][0]["panels"][0][1];
    assert!(placed.as_array().unwrap().iter().any(|p| p == help::HELP_PANEL), "the workspace keeps the help's place");
    let mut host = PanelHost::default();
    crate::execute_with(&mut host, "about", "{}").unwrap();
    assert_eq!(host.panels.shown.get(help::HELP_PANEL), Some(&true));
}

/// FCam 0.55.0: the tools, machines and help panels open smaller than SolidCraft's 320 points, the
/// jobs panel at the host's height. SolidCraft 0.59 refuses a height that is not a positive
/// number and opens one above 1200 at 1200 (`crates/craft-plugin/src/ui.rs`).
#[test]
fn the_side_panels_open_smaller_than_the_jobs_panel() {
    let d = declarations();
    let height = |id: &str| d.panels.iter().find(|p| p.id == id).unwrap().default_height;
    assert_eq!(height(JOBS_PANEL), None, "the jobs panel keeps the host's 320");
    for id in [lists::TOOLS_PANEL, lists::MACHINES_PANEL, help::HELP_PANEL] {
        let h = height(id).unwrap_or_else(|| panic!("{id}: a height"));
        assert!(h.is_finite() && h > 0.0 && h < 320.0, "{id}: {h}");
    }
    // The manifest says the same (plain numbers, as the host reads them).
    for panel in manifest()["runtime"]["ui"]["panels"].as_array().unwrap() {
        let declared = panel.get("default_height").and_then(Value::as_f64);
        let code = height(panel["id"].as_str().unwrap()).map(f64::from);
        assert_eq!(declared, code, "{}", panel["id"]);
    }
}
