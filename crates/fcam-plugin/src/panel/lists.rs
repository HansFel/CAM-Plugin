//! The panels of FCam's personal lists in the granted `cam` folder (FCam 0.45.0): "Werkzeuge", the
//! tool library, and "Maschinen", the machine list with each machine's tool set.
//!
//! Both lists are files, and only an entry run from the app reads files: a listener and a
//! workspace hook get no folder grant. So these panels have no listener. They are filled by their
//! "Aktualisieren" button, and again after the `tool` or `machine` entry wrote their file
//! ([`after_write`]). A row opens the `tool` or `machine` form filled with what it shows; the forms
//! change and remove, as from the menu, so nothing here writes a file itself.

use serde_json::{Map, Value, json};

use super::{Cell, jobs};
use crate::job::{self, Owner};
use crate::library::{self, TOOLS_FILE};
use crate::machines::{self, MACHINES_FILE};
use crate::{EntryError, Host, refuse};

/// The tool library's panel.
pub(crate) const TOOLS_PANEL: &str = "werkzeuge";
/// The machine list's panel.
pub(crate) const MACHINES_PANEL: &str = "maschinen";
/// Both tables' data path (`bind`); each panel has its own data.
pub(crate) const ROWS: &str = "/rows";

/// What the two panels' buttons do. "Aktualisieren", "Neu" and "Bearbeiten" share the jobs
/// panel's entries (`panel`, `panel-new`, `panel-open`): a plugin has at most 32 entries, and the
/// event names its panel ([`route`]). Only "Werkzeug dazu" has an entry of its own.
pub(crate) const TOOLS_REFRESH: &str = "tools-refresh";
pub(crate) const TOOLS_NEW: &str = "tools-new";
pub(crate) const TOOLS_OPEN: &str = "tools-open";
pub(crate) const MACHINES_REFRESH: &str = "machines-refresh";
pub(crate) const MACHINES_NEW: &str = "machines-new";
pub(crate) const MACHINES_OPEN: &str = "machines-open";
/// "Werkzeug dazu": the one entry of its own.
pub(crate) const MACHINES_TOOL: &str = "panel-machines-tool";
/// The tools panel's filter fields and its "Filter leeren" (FCam 0.48.0): an edit entry, as only
/// an edit entry may save the filter in FCam's per-user settings (`user-storage@0.1`). It changes
/// nothing in the design.
pub(crate) const TOOLS_FILTER: &str = "tools-filter";

/// The entries of the two panels the manifest declares besides the jobs panel's.
pub(crate) const ENTRIES: &[&str] = &[MACHINES_TOOL, TOOLS_FILTER];

/// The tools panel's toolbar: label and entry.
pub(crate) const TOOLS_TOOLBAR: &[(&str, &str)] =
    &[("Aktualisieren", jobs::REFRESH), ("Neues Werkzeug", jobs::NEW), ("Bearbeiten", jobs::OPEN), ("Filter leeren", TOOLS_FILTER)];

/// The tools panel's filter form: its data path and fields.
pub(crate) const FILTER: &str = "/filter";
/// The kind field's choice for every kind.
pub(crate) const ALL_KINDS: &str = "alle";
/// The filter's fields: key, label and kind (`choice`, `length` or `text`). A `length` is drawn as
/// a text field holding mm (FCam 0.49.6): SolidCraft's panel number field redraws the stored
/// value while the change is on its way, so a typed digit landed beside the old "0".
pub(crate) const FILTER_FIELDS: &[(&str, &str, &str)] = &[
    ("kind", "Art", "choice"),
    ("d_min", "Ø ab (mm)", "length"),
    ("d_max", "Ø bis (mm)", "length"),
    ("length_min", "Schneide ab (mm)", "length"),
    ("text", "Suche", "text"),
];
/// The per-user settings key of the filter.
const FILTER_KEY: &str = "werkzeugfilter";

/// The kind field's choices: every kind, by the panel's names.
pub(crate) fn kind_choices() -> Vec<String> {
    std::iter::once(ALL_KINDS.to_owned()).chain(fcam_core::ToolKind::ALL.iter().map(|k| crate::sheet::kind_label(*k).to_owned())).collect()
}

/// What the tools panel shows: tools of one kind, a diameter range, a least flute length and a
/// text in the number, kind or description. Zero or empty: no limit.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Filter {
    kind: Option<fcam_core::ToolKind>,
    d_min: f64,
    d_max: f64,
    length_min: f64,
    text: String,
}

impl Filter {
    fn is_empty(&self) -> bool {
        *self == Filter::default()
    }

    fn shows(&self, t: &fcam_core::Tool) -> bool {
        let text = self.text.trim().to_lowercase();
        let words = format!("t{} {} {} {}", t.number, crate::sheet::kind_label(t.kind), job::kind_name(t.kind), t.description).to_lowercase();
        self.kind.is_none_or(|k| k == t.kind)
            && (self.d_min <= 0.0 || t.diameter >= self.d_min - 1e-9)
            && (self.d_max <= 0.0 || t.diameter <= self.d_max + 1e-9)
            && (self.length_min <= 0.0 || t.flute_length >= self.length_min - 1e-9)
            && text.split_whitespace().all(|w| words.contains(w))
    }

    /// The filter form's cells.
    fn cells(&self) -> Vec<(String, Cell)> {
        let at = |key: &str| format!("{FILTER}/{key}");
        let kind = self.kind.map_or(ALL_KINDS, crate::sheet::kind_label);
        vec![
            (at("kind"), Cell::Text(kind.into())),
            (at("d_min"), Cell::Text(mm_text(self.d_min))),
            (at("d_max"), Cell::Text(mm_text(self.d_max))),
            (at("length_min"), Cell::Text(mm_text(self.length_min))),
            (at("text"), Cell::Text(self.text.clone())),
        ]
    }

    /// The filter with field `key` (a form field's event path ends in it) set to `value`.
    fn with(mut self, key: &str, value: &Value) -> Result<Filter, EntryError> {
        // A length field's text ("6", "6,5", empty: no limit), or a number from a script.
        let length = || {
            let number = match value {
                Value::String(text) if text.trim().is_empty() => Some(0.0),
                Value::String(text) => text.trim().replace(',', ".").parse::<f64>().ok(),
                Value::Null => Some(0.0),
                other => other.as_f64(),
            };
            number.filter(|v| v.is_finite()).map(|v| v.max(0.0)).ok_or_else(|| refuse("value", "eine Länge in mm"))
        };
        match key {
            "kind" => {
                let label = value.as_str().unwrap_or(ALL_KINDS);
                self.kind = fcam_core::ToolKind::ALL.iter().copied().find(|k| crate::sheet::kind_label(*k) == label);
            }
            "d_min" => self.d_min = length()?,
            "d_max" => self.d_max = length()?,
            "length_min" => self.length_min = length()?,
            "text" => self.text = value.as_str().unwrap_or_default().chars().take(80).collect(),
            other => return Err(refuse("path", format!("`{other}` ist kein Filterfeld"))),
        }
        Ok(self)
    }
}

/// A panel event's value as plain JSON. SolidCraft sends the typed `UiValue` as serde writes it
/// (`{"text": "6"}`, `{"number": 6.0}`, `"none"`); a script may send the plain value. FCam 0.50.3:
/// before, every typed diameter came as an object and was refused, and the field fell back.
fn plain(value: Option<&Value>) -> Value {
    match value {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(tag)) if tag == "none" => Value::Null,
        Some(Value::Object(map)) if map.len() == 1 => match map.iter().next() {
            Some((tag, inner)) if matches!(tag.as_str(), "text" | "number" | "integer" | "flag") => inner.clone(),
            _ => Value::Object(map.clone()),
        },
        Some(other) => other.clone(),
    }
}

/// A filter length as its field shows it: empty for no limit, else mm without trailing zeros.
fn mm_text(value: f64) -> String {
    if value <= 0.0 {
        return String::new();
    }
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The saved filter; none saved or unreadable: no filter.
fn filter(host: &mut dyn Host) -> Filter {
    host.user_get(FILTER_KEY).ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
/// The machines panel's toolbar: label and entry.
pub(crate) const MACHINES_TOOLBAR: &[(&str, &str)] =
    &[("Aktualisieren", jobs::REFRESH), ("Neue Maschine", jobs::NEW), ("Werkzeug dazu", MACHINES_TOOL), ("Bearbeiten", jobs::OPEN)];

/// What the jobs panel's entry `entry` does when the event comes from `panel`: one of the two
/// panels' actions, or `None` for the jobs panel (or a script that names no panel).
pub(crate) fn route(entry: &str, panel: Option<&str>) -> Option<&'static str> {
    Some(match (panel?, entry) {
        (TOOLS_PANEL, jobs::REFRESH) => TOOLS_REFRESH,
        (TOOLS_PANEL, jobs::NEW) => TOOLS_NEW,
        (TOOLS_PANEL, jobs::OPEN) => TOOLS_OPEN,
        (MACHINES_PANEL, jobs::REFRESH) => MACHINES_REFRESH,
        (MACHINES_PANEL, jobs::NEW) => MACHINES_NEW,
        (MACHINES_PANEL, jobs::OPEN) => MACHINES_OPEN,
        _ => return None,
    })
}
/// Both tables' columns: data key and title.
pub(crate) const COLUMNS: &[(&str, &str)] = &[("name", "Name"), ("kind", "Art"), ("info", "Details")];

/// What a row shows.
#[derive(Clone, Debug, PartialEq)]
enum RowRef {
    /// A tool of the library.
    Tool(u32),
    Machine(String),
    /// A tool of a machine's tool set.
    MachineTool(String, u32),
}

impl RowRef {
    fn id(&self) -> String {
        match self {
            RowRef::Tool(n) => json!(["tool", n]),
            RowRef::Machine(m) => json!(["machine", m]),
            RowRef::MachineTool(m, n) => json!(["machine-tool", m, n]),
        }
        .to_string()
    }

    fn parse(id: &str) -> Option<RowRef> {
        let list: Vec<Value> = serde_json::from_str(id).ok()?;
        let number = |i: usize| list.get(i).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
        let text = |i: usize| list.get(i).and_then(Value::as_str).map(str::to_owned);
        Some(match (list.first()?.as_str()?, list.len()) {
            ("tool", 2) => RowRef::Tool(number(1)?),
            ("machine", 2) => RowRef::Machine(text(1)?),
            ("machine-tool", 3) => RowRef::MachineTool(text(1)?, number(2)?),
            _ => return None,
        })
    }
}

struct Row {
    id: RowRef,
    indent: i64,
    name: String,
    kind: String,
    info: String,
}

/// A tool's row: number, kind, and its sizes and speeds.
fn tool_row(id: RowRef, indent: i64, t: &fcam_core::Tool) -> Row {
    let line = job::tool_line(t);
    // `tool_line` starts with the number and the kind key, which have their own columns.
    let info = line.split_once(" Ø").map(|(_, rest)| format!("Ø{rest}")).unwrap_or(line);
    Row { id, indent, name: format!("T{}", t.number), kind: crate::sheet::kind_label(t.kind).to_owned(), info }
}

/// What kind of machine, in the panel's words.
fn machine_kind(kind: fcam_core::MachineKind) -> &'static str {
    match kind {
        fcam_core::MachineKind::Plasma => "Plasma",
        fcam_core::MachineKind::Lathe => "Drehmaschine",
        _ => "Fräse",
    }
}

fn machine_rows(list: &machines::MachineList) -> Vec<Row> {
    let mut rows = Vec::new();
    for entry in &list.machines {
        let m = &entry.machine;
        let travel = |r: [f64; 2]| job::mm(r[1] - r[0]);
        let mut info = format!("Weg {} × {} × {} · F{}", travel(m.x), travel(m.y), travel(m.z), job::mm(m.max_feed));
        if m.kind != fcam_core::MachineKind::Plasma {
            info.push_str(&format!(" · S{}", job::mm(m.spindle_max)));
        }
        if let Some(post) = &m.post {
            info.push_str(&format!(" · {}", job::post_label(post)));
        }
        if !entry.tools.is_empty() {
            info.push_str(&format!(" · {} Werkzeuge", entry.tools.len()));
        }
        rows.push(Row { id: RowRef::Machine(m.name.clone()), indent: 0, name: m.name.clone(), kind: machine_kind(m.kind).into(), info });
        for t in &entry.tools {
            rows.push(tool_row(RowRef::MachineTool(m.name.clone(), t.number), 1, t));
        }
    }
    rows
}

/// The rows as cells; the panel is cleared first, so empty texts and indent 0 are left out.
fn cells_of(rows: &[Row]) -> Vec<(String, Cell)> {
    let mut cells = Vec::with_capacity(rows.len() * 4);
    for (i, row) in rows.iter().enumerate() {
        let at = |key: &str| format!("{ROWS}/{i}/{key}");
        cells.push((at("id"), Cell::Text(row.id.id())));
        if row.indent != 0 {
            cells.push((at("indent"), Cell::Integer(row.indent)));
        }
        for (key, text) in [("name", &row.name), ("kind", &row.kind), ("info", &row.info)] {
            if !text.is_empty() {
                cells.push((at(key), Cell::Text(text.clone())));
            }
        }
    }
    cells
}

/// Sets `panel` to `rows`, or to one row that says the list is empty, and lists the rows for the
/// reply (id and name), so a script can act on a row as the panel does.
fn put(host: &mut dyn Host, panel: &str, rows: &[Row], empty: &str) -> Result<Vec<Value>, EntryError> {
    host.clear_panel(panel)?;
    if rows.is_empty() {
        let cells = vec![(format!("{ROWS}/0/id"), Cell::Text("hint".into())), (format!("{ROWS}/0/name"), Cell::Text(empty.into()))];
        host.set_panel_cells(panel, cells)?;
        return Ok(Vec::new());
    }
    host.set_panel_cells(panel, cells_of(rows))?;
    Ok(rows.iter().map(|r| json!({"id": r.id.id(), "name": r.name})).collect())
}

fn show_tools(host: &mut dyn Host) -> Result<Vec<Value>, EntryError> {
    let lib = library::load(host)?;
    let filter = filter(host);
    show_filtered(host, &lib, &filter)
}

/// The library's tools `filter` lets through, the filter's fields, and how many it hides.
fn show_filtered(host: &mut dyn Host, lib: &library::ToolLibrary, filter: &Filter) -> Result<Vec<Value>, EntryError> {
    let shown: Vec<&fcam_core::Tool> = lib.tools.iter().filter(|t| filter.shows(t)).collect();
    let rows: Vec<Row> = shown.iter().map(|t| tool_row(RowRef::Tool(t.number), 0, t)).collect();
    let empty = if lib.tools.is_empty() {
        "Die Werkzeugbibliothek ist leer: „Neues Werkzeug“ legt eines an".to_owned()
    } else {
        format!("Kein Werkzeug passt zum Filter ({} in der Bibliothek): „Filter leeren“ zeigt alle", lib.tools.len())
    };
    let listed = put(host, TOOLS_PANEL, &rows, &empty)?;
    if !rows.is_empty() && shown.len() < lib.tools.len() {
        let i = rows.len();
        let note = format!("{} von {} Werkzeugen; „Filter leeren“ zeigt alle", shown.len(), lib.tools.len());
        let cells = vec![(format!("{ROWS}/{i}/id"), Cell::Text("hint".into())), (format!("{ROWS}/{i}/name"), Cell::Text(note))];
        host.set_panel_cells(TOOLS_PANEL, cells)?;
    }
    host.set_panel_cells(TOOLS_PANEL, filter.cells())?;
    Ok(listed)
}

fn show_machines(host: &mut dyn Host) -> Result<Vec<Value>, EntryError> {
    let list = machines::load(host)?;
    put(host, MACHINES_PANEL, &machine_rows(&list), "Die Maschinenliste ist leer: „Neue Maschine“ legt eine an")
}

/// After an entry wrote `path` in the `cam` folder: shows the list it holds again. Only a real run
/// writes (the form's preview drops its writes), so this never reads in a preview.
pub(crate) fn after_write(host: &mut dyn Host, path: &str) -> Result<(), EntryError> {
    match path {
        TOOLS_FILE => show_tools(host).map(drop),
        MACHINES_FILE => show_machines(host).map(drop),
        _ => Ok(()),
    }
}

/// The row a button or a double click names.
fn picked(params: &Map<String, Value>) -> Result<RowRef, EntryError> {
    let row = params.get("row").and_then(Value::as_str).filter(|r| !r.is_empty());
    let row = row.ok_or_else(|| refuse("row", "erst eine Zeile im Panel wählen"))?;
    RowRef::parse(row).ok_or_else(|| refuse("row", "diese Zeile kennt FCam nicht; „Aktualisieren“ drücken"))
}

fn stale() -> EntryError {
    refuse("row", "das Panel zeigt einen älteren Stand; „Aktualisieren“ drücken und die Zeile neu wählen")
}

fn open(host: &mut dyn Host, entry: &str, params: Value) -> Result<(), EntryError> {
    host.open_form(entry, params).map_err(|e| refuse("row", format!("das Formular öffnet nur die App ({})", e.reason)))
}

/// The lowest tool number `tools` does not use.
fn free_number(tools: &[fcam_core::Tool]) -> u32 {
    (1..=9999u32).find(|n| !tools.iter().any(|t| t.number == *n)).unwrap_or(9999)
}

/// Opens the `tool` form for tool `t` of `owner`.
fn open_tool(host: &mut dyn Host, t: &fcam_core::Tool, owner: Owner) -> Result<(), EntryError> {
    let form = job::tool_form(t, owner);
    if form.is_null() {
        return Err(job::no_tool_form(t));
    }
    open(host, "tool", form)
}

/// The machine a row of the machines panel belongs to: its own, or that of one of its tools.
fn machine_of(row: &RowRef) -> Result<&str, EntryError> {
    match row {
        RowRef::Machine(m) | RowRef::MachineTool(m, _) => Ok(m),
        RowRef::Tool(_) => Err(stale()),
    }
}

/// Runs entry `entry` of the two panels with the panel event (or a script's fields) `params`.
pub(crate) fn run(host: &mut dyn Host, entry: &str, params: Value) -> Result<Value, EntryError> {
    let params = match params {
        Value::Object(map) => map,
        Value::Null => Map::new(),
        _ => return Err(refuse("params", "die Felder sind ein Objekt")),
    };
    match entry {
        TOOLS_REFRESH => Ok(json!({"file": TOOLS_FILE, "rows": show_tools(host)?})),
        TOOLS_FILTER => {
            // A field names itself in the event's path (`/filter/d_min`); the button its entry.
            let path = params.get("path").and_then(Value::as_str).unwrap_or_default();
            let filter = match path.strip_prefix(FILTER).and_then(|p| p.strip_prefix('/')) {
                Some(key) => filter(host).with(key, &plain(params.get("value")))?,
                None => Filter::default(),
            };
            let text = serde_json::to_string(&filter).map_err(|e| refuse("value", e.to_string()))?;
            host.user_set(FILTER_KEY, &text)?;
            let lib = library::load(host)?;
            let rows = show_filtered(host, &lib, &filter)?;
            Ok(json!({"filter": filter, "empty": filter.is_empty(), "rows": rows, "of": lib.tools.len()}))
        }
        MACHINES_REFRESH => Ok(json!({"file": MACHINES_FILE, "rows": show_machines(host)?})),
        TOOLS_NEW => {
            let number = free_number(&library::load(host)?.tools);
            open(host, "tool", json!({"ziel": "library", "action": "add", "number": number, "kind": "flat_endmill"}))?;
            Ok(json!({"tool": number}))
        }
        TOOLS_OPEN => {
            let RowRef::Tool(number) = picked(&params)? else { return Err(stale()) };
            let lib = library::load(host)?;
            let t = lib.tools.iter().find(|t| t.number == number).ok_or_else(stale)?;
            open_tool(host, t, Owner::Library)?;
            Ok(json!({"tool": number}))
        }
        MACHINES_NEW => {
            let list = machines::load(host)?;
            let name = (1..).map(|n| format!("Maschine {n}")).find(|name| machines::find(&list, name).is_none()).unwrap_or_default();
            open(host, "machine", json!({"name": name}))?;
            Ok(json!({"machine": name}))
        }
        MACHINES_TOOL => {
            let row = picked(&params).map_err(|_| refuse("row", "erst eine Maschine im Panel wählen"))?;
            let list = machines::load(host)?;
            let entry = machines::find(&list, machine_of(&row)?).ok_or_else(stale)?;
            let name = entry.machine.name.clone();
            let number = free_number(&entry.tools);
            open(host, "tool", json!({"ziel": "machine", "machine": name, "action": "add", "number": number, "kind": "flat_endmill"}))?;
            Ok(json!({"machine": name, "tool": number}))
        }
        MACHINES_OPEN => {
            let row = picked(&params)?;
            let list = machines::load(host)?;
            let entry = machines::find(&list, machine_of(&row)?).ok_or_else(stale)?;
            match row {
                RowRef::MachineTool(_, number) => {
                    let t = entry.tools.iter().find(|t| t.number == number).ok_or_else(stale)?;
                    open_tool(host, t, Owner::Machine(&entry.machine.name))?;
                    Ok(json!({"machine": entry.machine.name, "tool": number}))
                }
                _ => {
                    let form = machines::form(entry);
                    if form.is_null() {
                        return Err(refuse("row", "eine Drehmaschine hat kein Formular"));
                    }
                    open(host, "machine", form)?;
                    Ok(json!({"machine": entry.machine.name}))
                }
            }
        }
        other => Err(refuse("entry", format!("`{other}` ist kein Eintrag der FCam-Listen"))),
    }
}

#[cfg(test)]
#[path = "lists_tests.rs"]
mod tests;
