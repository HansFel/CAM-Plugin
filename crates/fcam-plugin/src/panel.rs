//! FCam's docked panels (`ui@0.1`, SolidCraft 0.53; opening heights and a hidden help since 0.59).
//!
//! The panels and workspaces are declared in `runtime.ui` of `plugin/plugin.json`, which the host
//! lists at install, and again by `ui-provider.describe`, which must return the same declarations.
//! The host asks `describe` on every call of the plugin, within that call's fuel, and a
//! design-changed listener gets only 1,000,000 fuel: reading them from the manifest's JSON took a
//! third of that (all of `plugin.json`: 3.6 million). So [`declarations`] builds them in code, into
//! the plain records below, which mirror the `craft:plugin/ui` records of `wit/plugin.wit` field
//! by field and read JSON the way the host does (SolidCraft 0.53 `crates/craft-plugin/src/ui.rs`,
//! `ui_version` 1 only); a test reads the manifest's `runtime.ui` into them and checks that both
//! are the same. On `wasm32` the guest turns them into the generated binding types.
//!
//! The data a panel shows goes in through [`Host::set_panel_data`](crate::Host::set_panel_data)
//! as slash paths with typed scalars ([`Cell`]).

use serde::Deserialize;
use serde_json::{Value, json};

mod cache;
pub(crate) mod help;
pub(crate) mod jobs;
pub(crate) mod lists;
mod view;

/// The jobs panel: FCam's jobs, setups, operations and tools.
pub(crate) const JOBS_PANEL: &str = "jobs";

/// A scalar a panel shows: `craft:plugin/types.value`. Lengths are mm, angles degrees.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    None,
    Flag(bool),
    Integer(i64),
    Number(f64),
    Text(String),
    /// A face, edge or body, stable across edits.
    GeometryRef(String),
}

/// The manifest's `runtime.ui`: `craft:plugin/ui.declarations`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct Declarations {
    pub(crate) ui_version: u32,
    pub(crate) panels: Vec<PanelSpec>,
    #[serde(default)]
    pub(crate) workspaces: Vec<WorkspaceSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "lowercase")]
pub(crate) enum DockZone {
    Left,
    Right,
    Bottom,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct PanelSpec {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) zones: Vec<DockZone>,
    /// `false` keeps the panel out of the dock until FCam calls `show-panel(id, true)` (SolidCraft
    /// 0.55). The WIT declarations do not carry it: the host takes it from plugin.json.
    #[serde(default = "shown")]
    #[cfg_attr(test, serde(skip_serializing_if = "is_shown"))]
    pub(crate) initially_visible: bool,
    /// The height in points the panel opens at when the host first docks it (SolidCraft 0.59,
    /// FCam 0.55.0); without it, 320. The user's own resizing wins afterwards. Like
    /// `initially_visible`, the host takes it from plugin.json, not from the WIT declarations.
    #[serde(default)]
    #[cfg_attr(test, serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) default_height: Option<f32>,
    pub(crate) layout: Layout,
}

fn shown() -> bool {
    true
}

#[cfg(test)]
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_shown(visible: &bool) -> bool {
    *visible
}

/// Nodes refer to their children by index into `nodes`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct Layout {
    pub(crate) root: u32,
    pub(crate) nodes: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct Node {
    pub(crate) widget: Widget,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Widget {
    Group(Vec<u32>),
    Tabs(Vec<Tab>),
    Split(SplitSpec),
    Toolbar(Vec<ButtonSpec>),
    Button(ButtonSpec),
    Form(FormSpec),
    ItemList(ListSpec),
    ItemTree(ListSpec),
    Table(TableSpec),
    Chart(ChartSpec),
    Text(String),
    Progress(String),
    EmptyState(String),
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct Tab {
    pub(crate) label: String,
    pub(crate) child: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct SplitSpec {
    pub(crate) vertical: bool,
    pub(crate) first: u32,
    pub(crate) second: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct ButtonSpec {
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) icon: Option<String>,
    pub(crate) entry: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "lowercase")]
pub(crate) enum FieldKind {
    Number,
    Length,
    Angle,
    Text,
    Toggle,
    Choice,
    Selection,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct Field {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) kind: FieldKind,
    pub(crate) choices: Vec<String>,
    #[serde(default)]
    pub(crate) on_change: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct FormSpec {
    pub(crate) bind: String,
    pub(crate) fields: Vec<Field>,
}

/// An item list's or an item tree's spec (the same two fields).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct ListSpec {
    pub(crate) bind: String,
    #[serde(default)]
    pub(crate) on_select: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct Column {
    pub(crate) key: String,
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) unit: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "lowercase")]
pub(crate) enum SelectionMode {
    None,
    Single,
    Multi,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct TableSpec {
    pub(crate) bind: String,
    pub(crate) row_id: String,
    pub(crate) columns: Vec<Column>,
    pub(crate) select: SelectionMode,
    #[serde(default)]
    pub(crate) on_select: Option<String>,
    #[serde(default)]
    pub(crate) on_edit: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ColorRole {
    Accent,
    Ok,
    Warn,
    Danger,
    Dim,
    #[serde(rename = "series-1")]
    Series1,
    #[serde(rename = "series-2")]
    Series2,
    #[serde(rename = "series-3")]
    Series3,
    #[serde(rename = "series-4")]
    Series4,
    #[serde(rename = "series-5")]
    Series5,
    #[serde(rename = "series-6")]
    Series6,
    #[serde(rename = "series-7")]
    Series7,
    #[serde(rename = "series-8")]
    Series8,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct ChartSeries {
    pub(crate) label: String,
    pub(crate) role: ColorRole,
    pub(crate) x: String,
    pub(crate) y: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "lowercase")]
pub(crate) enum ChartKind {
    Line,
    Bar,
    Scatter,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct ChartSpec {
    pub(crate) kind: ChartKind,
    pub(crate) series: Vec<ChartSeries>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "lowercase")]
pub(crate) enum DesignKind {
    Part,
    Assembly,
    Sketch,
    Drawing,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct RibbonGroup {
    pub(crate) name: String,
    pub(crate) entries: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct RibbonTab {
    pub(crate) name: String,
    pub(crate) groups: Vec<RibbonGroup>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkspaceSpec {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) icon: String,
    pub(crate) applies_to: Vec<DesignKind>,
    #[serde(default)]
    pub(crate) ribbon: Vec<RibbonTab>,
    #[serde(default)]
    pub(crate) panels: Vec<(DockZone, Vec<String>)>,
    #[serde(default)]
    pub(crate) builtin_panels: Vec<String>,
    #[serde(default)]
    pub(crate) on_enter: Option<String>,
    #[serde(default)]
    pub(crate) on_exit: Option<String>,
}

/// The workspace "Fertigung": its id (the app names it `plugin:fcam/fertigung`).
pub(crate) const WORKSPACE: &str = "fertigung";

/// The workspace's ribbon: tabs of groups of entries, each entry in one place.
pub(crate) const RIBBON: &[(&str, &[(&str, &[&str])])] = &[
    ("Job", &[("Aufspannung", &["setup", "machine"]), ("Werkzeuge", &["tool"]), ("Panels", &[SHOW])]),
    ("Bohren", &[("Bohrungen", &["hole-pattern", "model-holes", "model-bore"])]),
    ("Fräsen", &[("Flächen", &["model-face"]), ("Konturen", &["sketch", "sketch-slot", "sketch-edge"])]),
    ("Ausgabe", &[("Programm", &["job", "preview"]), ("Info", &["about"])]),
];

/// The app's own panels the workspace keeps (SolidCraft 0.53 `panel_runtime/production.rs`). A
/// plugin workspace shows only the panels it names: without `sketch-options` a sketch drawn in
/// "Fertigung" had no palette for lines and construction lines (FCam 0.45.1).
pub(crate) const BUILTIN_PANELS: &[&str] = &["browser", "history", "sketch-options", "assistant", "bom", "parts-library", "timeline-2d"];

/// The menu entry "Übersicht" that opens FCam's panels again (FCam 0.45.2; named "Übersicht" since 0.47.0, the
/// fixed overview window lost its menu place). SolidCraft 0.53 has no menu of
/// its own for a plugin panel the user closed: only the plugin's `show-panel` opens it again.
pub(crate) const SHOW: &str = "panels";

/// [`SHOW`]: opens the jobs, tools and machines panels and fills them. The jobs come from the
/// design; the two lists are files, read when the run has the folder grant, else left as they are.
pub(crate) fn show_all(host: &mut dyn crate::Host) -> Result<Value, crate::EntryError> {
    let panels = [JOBS_PANEL, lists::TOOLS_PANEL, lists::MACHINES_PANEL];
    for panel in panels {
        host.show_panel(panel, true)?;
    }
    let jobs = jobs::run(host, jobs::REFRESH, Value::Null)?;
    let count = |reply: Result<Value, crate::EntryError>| reply.ok().and_then(|r| r["rows"].as_array().map(Vec::len));
    let tools = count(lists::run(host, lists::TOOLS_REFRESH, Value::Null));
    let machines = count(lists::run(host, lists::MACHINES_REFRESH, Value::Null));
    Ok(json!({"shown": panels, "jobs": jobs["rows"].as_array().map_or(0, Vec::len), "tools": tools, "machines": machines}))
}

/// The jobs panel's toolbar: label and entry.
const TOOLBAR: &[(&str, &str)] = &[
    ("Aktualisieren", jobs::REFRESH),
    ("Neuer Job", jobs::NEW),
    ("Bearbeiten", jobs::OPEN),
    ("Hoch", jobs::UP),
    ("Runter", jobs::DOWN),
    ("Aus / Ein", jobs::SKIP),
    ("Entfernen", jobs::REMOVE),
];

/// The jobs table's columns: data key and title.
pub(crate) const COLUMNS: &[(&str, &str)] = &[("name", "Name"), ("kind", "Art"), ("tool", "Werkzeug"), ("info", "Details"), ("state", "Status")];

/// The heights in points the side panels open at (SolidCraft 0.59, FCam 0.55.0): the tools and
/// machines lists and the help open smaller than the host's 320, so the jobs panel, which keeps
/// the host's height, gets the most of the right column.
pub(crate) const TOOLS_HEIGHT: f32 = 220.0;
pub(crate) const MACHINES_HEIGHT: f32 = 180.0;
pub(crate) const HELP_HEIGHT: f32 = 260.0;

/// The panels and workspaces of `plugin.json`'s `runtime.ui`, as `ui-provider.describe` returns
/// them.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub(crate) fn declarations() -> Declarations {
    let mut jobs = table_panel(JOBS_PANEL, "FCam", TOOLBAR, jobs::ROWS, COLUMNS, jobs::OPEN);
    // A second toolbar between the first and the table: a new operation on the picked setup.
    let add = jobs::ADD.iter().map(|(entry, label, _)| ButtonSpec { label: (*label).into(), icon: None, entry: (*entry).into() }).collect();
    let table = jobs.layout.nodes.pop().expect("the table");
    jobs.layout.nodes.push(Node { widget: Widget::Toolbar(add) });
    jobs.layout.nodes.push(table);
    let output = [("Preview sketch", jobs::PREVIEW), ("Write program…", jobs::POST)]
        .into_iter()
        .map(|(label, entry)| ButtonSpec { label: label.into(), icon: None, entry: entry.into() })
        .collect();
    jobs.layout.nodes.push(Node { widget: Widget::Toolbar(output) });
    jobs.layout.nodes[0] = Node { widget: Widget::Group(vec![1, 2, 4, 3]) };
    // Their rows open with the jobs panel's entry too: the event names the panel.
    let mut tools = table_panel(lists::TOOLS_PANEL, "FCam Werkzeuge", lists::TOOLS_TOOLBAR, lists::ROWS, lists::COLUMNS, jobs::OPEN);
    // The filter between the toolbar and the table (FCam 0.48.0).
    let fields = lists::FILTER_FIELDS
        .iter()
        .map(|(key, label, kind)| Field {
            key: (*key).into(),
            label: (*label).into(),
            kind: match *kind {
                "choice" => FieldKind::Choice,
                // A length is typed as text (`lists::FILTER_FIELDS`).
                _ => FieldKind::Text,
            },
            choices: if *kind == "choice" { lists::kind_choices() } else { Vec::new() },
            on_change: Some(lists::TOOLS_FILTER.into()),
        })
        .collect();
    let table = tools.layout.nodes.pop().expect("the table");
    tools.layout.nodes.push(Node { widget: Widget::Form(FormSpec { bind: lists::FILTER.into(), fields }) });
    tools.layout.nodes.push(table);
    tools.layout.nodes[0] = Node { widget: Widget::Group(vec![1, 2, 3]) };
    tools.default_height = Some(TOOLS_HEIGHT);
    let mut machines = table_panel(lists::MACHINES_PANEL, "FCam Maschinen", lists::MACHINES_TOOLBAR, lists::ROWS, lists::COLUMNS, jobs::OPEN);
    machines.default_height = Some(MACHINES_HEIGHT);
    let ribbon = RIBBON
        .iter()
        .map(|(tab, groups)| RibbonTab {
            name: (*tab).into(),
            groups: groups
                .iter()
                .map(|(group, entries)| RibbonGroup { name: (*group).into(), entries: entries.iter().map(|e| (*e).into()).collect() })
                .collect(),
        })
        .collect();
    let fertigung = WorkspaceSpec {
        id: WORKSPACE.into(),
        name: "Fertigung".into(),
        icon: "cam".into(),
        applies_to: vec![DesignKind::Part],
        ribbon,
        panels: vec![(DockZone::Right, vec![JOBS_PANEL.into(), lists::TOOLS_PANEL.into(), lists::MACHINES_PANEL.into(), help::HELP_PANEL.into()])],
        builtin_panels: BUILTIN_PANELS.iter().map(|p| (*p).into()).collect(),
        // The same read entry as the listener: it shows the panel and the rows it keeps ready.
        on_enter: Some(jobs::REFRESH.into()),
        on_exit: None,
    };
    Declarations { ui_version: 1, panels: vec![jobs, tools, machines, help_panel()], workspaces: vec![fertigung] }
}

/// The help panel (FCam 0.49.1): one tab per topic, each a table of term and explanation.
fn help_panel() -> PanelSpec {
    // Each tab: a group of its paragraph and its table (three nodes from 1 + 3i).
    let tabs = help::TOPICS.iter().enumerate().map(|(i, t)| Tab { label: t.label.into(), child: 1 + 3 * i as u32 }).collect();
    let mut nodes = vec![Node { widget: Widget::Tabs(tabs) }];
    for (i, topic) in help::TOPICS.iter().enumerate() {
        let group = 1 + 3 * i as u32;
        nodes.push(Node { widget: Widget::Group(vec![group + 1, group + 2]) });
        nodes.push(Node { widget: Widget::Text(topic.intro.into()) });
        nodes.push(Node {
            widget: Widget::Table(TableSpec {
                bind: topic.bind.into(),
                row_id: "id".into(),
                columns: help::COLUMNS.iter().map(|(key, label)| Column { key: (*key).into(), label: (*label).into(), unit: None }).collect(),
                select: SelectionMode::None,
                on_select: None,
                on_edit: None,
            }),
        });
    }
    PanelSpec {
        id: help::HELP_PANEL.into(),
        title: "FCam Hilfe".into(),
        zones: vec![DockZone::Right, DockZone::Bottom],
        // Hidden until „FCam Hilfe“ opens it (FCam 0.55.0). SolidCraft 0.55 never opened a hidden
        // panel the workspace placed, so FCam 0.52.1 to 0.54.1 docked it from the start;
        // SolidCraft 0.59 opens it on `show-panel` (#26946).
        initially_visible: false,
        default_height: Some(HELP_HEIGHT),
        layout: Layout { root: 0, nodes },
    }
}

/// A panel of a toolbar over a table with single selection, whose rows open with `on_edit`.
fn table_panel(id: &str, title: &str, toolbar: &[(&str, &str)], bind: &str, columns: &[(&str, &str)], on_edit: &str) -> PanelSpec {
    let toolbar = toolbar.iter().map(|(label, entry)| ButtonSpec { label: (*label).into(), icon: None, entry: (*entry).into() }).collect();
    let table = TableSpec {
        bind: bind.into(),
        row_id: "id".into(),
        columns: columns.iter().map(|(key, label)| Column { key: (*key).into(), label: (*label).into(), unit: None }).collect(),
        select: SelectionMode::Single,
        on_select: None,
        on_edit: Some(on_edit.into()),
    };
    PanelSpec {
        id: id.into(),
        title: title.into(),
        zones: vec![DockZone::Right, DockZone::Bottom],
        initially_visible: true,
        default_height: None,
        layout: Layout {
            root: 0,
            nodes: vec![Node { widget: Widget::Group(vec![1, 2]) }, Node { widget: Widget::Toolbar(toolbar) }, Node { widget: Widget::Table(table) }],
        },
    }
}

/// `runtime.ui` of `manifest`, read as the host reads it: a panel's `"layout": {"file": ...}` is
/// the JSON file of that path in the package (`plugin/`), checked by the host's path rules.
#[cfg(test)]
fn parse(manifest: &str) -> Result<Declarations, String> {
    let value: serde_json::Value = serde_json::from_str(manifest).map_err(|e| e.to_string())?;
    let mut ui = value.get("runtime").and_then(|r| r.get("ui")).ok_or("plugin.json has no runtime.ui")?.clone();
    for panel in ui.get_mut("panels").and_then(Value::as_array_mut).into_iter().flatten() {
        let Some(file) = panel["layout"].get("file").and_then(Value::as_str).map(str::to_owned) else { continue };
        let plain = file.len() <= 128
            && file.ends_with(".json")
            && file.split('/').all(|p| !p.is_empty() && p != "." && p != ".." && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)));
        if !plain {
            return Err(format!("layout file `{file}`"));
        }
        let text = std::fs::read_to_string(layout_path(&file)).map_err(|e| format!("{file}: {e}"))?;
        if text.len() > 256 * 1024 {
            return Err(format!("{file}: larger than 256 KiB"));
        }
        panel["layout"] = serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?;
    }
    serde_json::from_value(ui).map_err(|e| e.to_string())
}

/// Where the package's layout file `file` is in the source tree.
#[cfg(test)]
fn layout_path(file: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin").join(file)
}

#[cfg(test)]
mod tests;
