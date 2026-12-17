//! FCam as a SolidCraft command plugin.
//!
//! The entries are plain functions from JSON to JSON ([`execute`]), so they are tested natively.
//! On `wasm32` the same functions are exported through the `panel-dialog-plugin` world of
//! `craft:plugin@0.2.0` (`wit/plugin.wit`, taken unchanged from SolidCraft 0.53.0), for the app's
//! plugin host to call; [`panel`] declares FCam's docked panels.
//!
//! Most entries read only their parameters. The `model-*` and `sketch` entries ([`model`]) read
//! the open design through the host's read-only commands, behind the [`Host`] trait.

mod bore;
mod cutting;
mod dialog;
mod edge;
mod edges;
mod face;
mod heights;
mod job;
mod library;
mod machines;
mod model;
mod open_start;
mod panel;
pub use panel::Cell as PanelCell;
mod preview;
mod selection;
mod sheet;
mod slot;
mod stock;
#[cfg(test)]
mod testhost;
mod toolchoice;
mod toolpick;
mod turn;
mod view;
mod zero;

use fcam_core::{
    CamError, ContourParams, Cut, Feeds, Heights, Operation, PocketParams, Post, Program, Side, TimeModel, Tool, ToolKind, Toolpath, contour, drill,
    emit, estimate, pocket, readback, verify,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use solidcore_record::{Loop2, Region2, Vec2};

/// The entries this plugin exports, as its manifest names them. Every one takes only flat fields,
/// so the app's plugin dialog can draw it: the menu lists every entry, and one it can't draw only
/// says to run it from the CLI. Entries that share their fields are grouped: `rect` and `sketch`
/// take a `kind` of `contour` or `pocket`. The functions the others build on leave the manifest
/// but stay callable: `contour`, `pocket` and `drill` (polygons and points), and the old
/// one-per-operation names `rect-contour`, `rect-pocket`, `sketch-pocket` and `sketch-contour`.
pub const ENTRIES: &[&str] = &[
    "about",
    "setup",
    "tool",
    "machine",
    "rect",
    "hole-pattern",
    "model-holes",
    "model-bore",
    "model-face",
    "sketch",
    "sketch-slot",
    "sketch-edge",
    "overview",
    "job",
    "preview",
    "panel",
    "panel-new",
    "panel-open",
    "panel-up",
    "panel-down",
    "panel-skip",
    "panel-remove",
    "panel-add-sketch",
    "panel-add-holes",
    "panel-add-pattern",
    "panel-add-bore",
    "panel-add-face",
    "panel-add-slot",
    "panel-add-edge",
    "panel-machines-tool",
    "tools-filter",
    "panels",
];
/// The entries that plan one operation, and so can be added to a job.
pub(crate) const OPERATION_ENTRIES: &[&str] =
    &["rect", "hole-pattern", "model-holes", "model-bore", "model-face", "sketch", "sketch-slot", "sketch-edge"];
/// The operation entries the app offers for a new operation (menu, ribbon, FCam-Window): only
/// those made from the model or its sketches (FCam 0.46.0). `rect` takes only typed numbers; it
/// stays for operations already in a job and for scripts, but has no menu or ribbon place.
#[cfg(test)]
pub(crate) const OFFERED_ENTRIES: &[&str] = &["hole-pattern", "model-holes", "model-bore", "model-face", "sketch", "sketch-slot", "sketch-edge"];
/// The fields of a hole pattern typed as a grid. The dialog no longer has them (FCam 0.46.0); a
/// script and an operation already in a job still give them.
const PATTERN_GRID_KEYS: &[&str] = &["x", "y", "columns", "rows", "spacing_x", "spacing_y"];
/// Most points of one polygon, most regions in one call, and most islands of one polygon.
const MAX_POINTS: usize = 100_000;
const MAX_REGIONS: usize = 1_000;
const MAX_HOLES: usize = 1_000;
/// Chord error allowed on spline boundaries (mm).
const TOLERANCE: f64 = 0.01;

/// Which of the two ways a grouped entry cuts its shape: the outline as a contour, or the area
/// inside it cleared as a pocket.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Contour,
    Pocket,
}

/// A refused call: the input field at fault and why. The host gets it as `invalid-input`, or as
/// `command-failed` when `command` names the host command that failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryError {
    pub field: String,
    pub reason: String,
    pub command: Option<String>,
}

pub(crate) fn refuse(field: &str, reason: impl Into<String>) -> EntryError {
    EntryError { field: field.into(), reason: reason.into(), command: None }
}

/// The app's command surface, as the plugin sees it: `craft:plugin/commands.run` on `wasm32`, a
/// recorded design in tests. Every command an entry runs is one of the manifest's
/// `runtime.commands` and read-only.
pub trait Host {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError>;

    /// Writes `data` as `path` in the folder the user granted as `grant` when installing FCam:
    /// `craft:plugin/files.write-file` on `wasm32`. The app publishes the file only when the entry
    /// succeeds. A host without folders refuses.
    fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
        let _ = (grant, path, data);
        Err(EntryError::host(WRITE_FILE, "this host has no folders to write to"))
    }

    /// Reads `path` from the folder granted as `grant`: `craft:plugin/files.read-file` on
    /// `wasm32`. In the app a file that isn't there fails the whole call.
    fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        let _ = (grant, path);
        Err(EntryError::host(job::READ_FILE, "this host has no folders to read from"))
    }

    /// Up to `len` bytes of FCam's main document in the open design, its saved JSON, from
    /// `offset`: `craft:plugin/storage.get-document` on `wasm32`; empty past its end or when the
    /// design has none. `None`: this host has no such call, and [`job::read_document`] asks
    /// `storage.get` instead.
    fn document_part(&mut self, offset: u64, len: u32) -> Result<Option<Vec<u8>>, EntryError> {
        let _ = (offset, len);
        Ok(None)
    }

    /// Asks the app to open entry `entry`'s form filled with `params`, after this run:
    /// `craft:plugin/forms.open` on `wasm32`. A program's call (a script, an agent) gets the app's
    /// refusal, as a host without forms does.
    fn open_form(&mut self, entry: &str, params: Value) -> Result<(), EntryError> {
        let _ = (entry, params);
        Err(EntryError::host(OPEN_FORM, "only the app opens forms; run the entry with its fields instead"))
    }

    /// Reports how far a long run is (`fraction` 0 to 1, and the step): `craft:plugin/control.progress`
    /// on `wasm32`, shown in the app's operations panel. Other hosts show nothing.
    fn progress(&mut self, fraction: f32, message: &str) {
        let _ = (fraction, message);
    }

    /// Whether the user cancelled this run: `craft:plugin/control.cancelled` on `wasm32`.
    fn cancelled(&mut self) -> bool {
        false
    }

    /// The open design's identity and revision, `{document_id, revision}`:
    /// `craft:plugin/design-state.get-token` on `wasm32` (`design@0.1`). A client passes it back
    /// as `expected_design`, so its edit is refused when the design changed in between. `None`:
    /// no design open, or a host without it.
    fn design_token(&mut self) -> Option<Value> {
        None
    }

    /// Sets cells of FCam's docked panel `panel` (`ui@0.1`, SolidCraft 0.53):
    /// `craft:plugin/ui.set-data` on `wasm32`. Each cell is a slash path such as `/jobs/0/name`
    /// with a typed scalar; the host merges them into the open panel once the run succeeds. A
    /// host without panels (a script, an agent, an older app) has nothing to show and ignores it.
    fn set_panel_data(&mut self, panel: &str, cells: &[(String, PanelCell)]) -> Result<(), EntryError> {
        let _ = (panel, cells);
        Ok(())
    }

    /// [`Host::set_panel_data`] with cells it may keep, so a host that hands them on as they are
    /// need not copy them.
    fn set_panel_cells(&mut self, panel: &str, cells: Vec<(String, PanelCell)>) -> Result<(), EntryError> {
        self.set_panel_data(panel, &cells)
    }

    /// Writes FCam's cache file `name` in the open design (`storage.put-blob` with `cache`, part
    /// of the run's undo step). A host without design files keeps nothing.
    fn put_blob(&mut self, name: &str, data: &[u8]) -> Result<(), EntryError> {
        let _ = (name, data);
        Ok(())
    }

    /// Up to `len` bytes of FCam's file `name` from `offset` (`storage.get-blob`); empty past its
    /// end. `None`: this host keeps no files.
    fn get_blob(&mut self, name: &str, offset: u64, len: u32) -> Result<Option<Vec<u8>>, EntryError> {
        let _ = (name, offset, len);
        Ok(None)
    }

    /// Empties panel `panel`: `craft:plugin/ui.clear-data` on `wasm32`.
    fn clear_panel(&mut self, panel: &str) -> Result<(), EntryError> {
        let _ = panel;
        Ok(())
    }

    /// Shows or hides panel `panel` in the current workspace: `craft:plugin/ui.show-panel` on
    /// `wasm32`.
    fn show_panel(&mut self, panel: &str, visible: bool) -> Result<(), EntryError> {
        let _ = (panel, visible);
        Ok(())
    }

    /// FCam's per-user setting `key` as JSON text (`user-storage@0.1`, `user-storage.get` on
    /// `wasm32`); `None` when it is not there or the host keeps no settings.
    fn user_get(&mut self, key: &str) -> Result<Option<String>, EntryError> {
        let _ = key;
        Ok(None)
    }

    /// Saves FCam's per-user setting `key` (`user-storage.set`). SolidCraft refuses it from read
    /// entries and the dialog hook. A host without settings keeps nothing.
    fn user_set(&mut self, key: &str, json: &str) -> Result<(), EntryError> {
        let _ = (key, json);
        Ok(())
    }
}

/// FCam's plugin id, as its manifest gives it: the wasm host calls name their data by it.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub(crate) const PLUGIN_ID: &str = "fcam";

/// The host call that opens a filled form (`forms@0.1`).
pub(crate) const OPEN_FORM: &str = "forms.open";
/// An operation entry's field that replaces operation N of the current setup instead of adding one
/// (what `job`'s `edit` form sends back).
pub(crate) const REPLACE: &str = "replace";
/// The selection fields an operation keeps with its record.
const PICK_FIELDS: &[&str] = &[selection::PICKS, selection::DEPTH_AT, selection::START_AT];

/// The host call that writes into the granted folder (`job::CAM_GRANT`).
const WRITE_FILE: &str = "files.write-file";
/// Endings FCam writes programs with; a name without one gets `.ngc`.
const PROGRAM_ENDINGS: &[&str] = &["ngc", "nc", "tap", "gcode", "cnc", "txt", "h", "mpf", "eia"];
/// Names Windows keeps for devices, whatever the ending.
pub(crate) const DEVICE_NAMES: &[&str] = &["con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "lpt1", "lpt2", "lpt3"];

/// The file name an entry's `file` field asks for, checked: one plain name in the granted folder,
/// no folders, at most 96 characters, with a program ending (`.ngc` when it has none).
fn program_file(value: Value) -> Result<Option<String>, EntryError> {
    let name = match value {
        Value::Null => return Ok(None),
        Value::String(name) => name.trim().to_owned(),
        _ => return Err(refuse("file", "must be a file name such as part.ngc")),
    };
    if name.is_empty() {
        return Ok(None);
    }
    let plain = name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ' | '+'));
    if name.chars().count() > 96 || !plain || name.starts_with('.') || name.ends_with('.') || name.contains("..") {
        return Err(refuse("file", "must be one plain file name of at most 96 letters, digits, spaces, `-`, `_`, `+` and `.`, without folders"));
    }
    let name = match name.rsplit_once('.') {
        Some((_, ending)) if PROGRAM_ENDINGS.contains(&ending.to_ascii_lowercase().as_str()) => name,
        Some((_, ending)) => {
            return Err(refuse("file", format!("`.{ending}` is not a program ending; use one of .{}", PROGRAM_ENDINGS.join(", ."))));
        }
        None => format!("{name}.ngc"),
    };
    let stem = name.split('.').next().unwrap_or_default().trim().to_ascii_lowercase();
    if DEVICE_NAMES.contains(&stem.as_str()) {
        return Err(refuse("file", format!("`{name}` is a device name on Windows; choose another name")));
    }
    Ok(Some(name))
}

/// The program text of an entry's result, whether its G-code is one text or a list of lines.
fn program_text(result: &Value) -> Option<String> {
    match result.get("gcode")? {
        Value::String(text) => Some(text.clone()),
        Value::Array(lines) => {
            let mut text = lines.iter().map(|l| l.as_str()).collect::<Option<Vec<_>>>()?.join("\n");
            text.push('\n');
            Some(text)
        }
        _ => None,
    }
}

impl EntryError {
    /// A host command that failed.
    fn host(command: &str, reason: impl Into<String>) -> EntryError {
        EntryError { field: command.into(), reason: reason.into(), command: Some(command.into()) }
    }
}

/// No design: what the entries that read only their parameters run with.
struct NoHost;

impl Host for NoHost {
    fn run(&mut self, command: &str, _: Value) -> Result<Value, EntryError> {
        Err(EntryError::host(command, "no design is open to this entry"))
    }
}

impl From<CamError> for EntryError {
    fn from(e: CamError) -> Self {
        let field = if matches!(e, CamError::Invalid(_)) { "params" } else { "toolpath" };
        refuse(field, e.to_string())
    }
}

/// Runs `entry` with `params` (a JSON object) and no design, and returns its JSON result.
pub fn execute(entry: &str, params: &str) -> Result<String, EntryError> {
    execute_with(&mut NoHost, entry, params)
}

/// The dialog hook (`dialog@0.1`): hints and computed defaults for `entry`'s open dialog with its
/// current `values` (a JSON object), reading the design through `host`. It never edits.
pub fn update_fields(host: &mut dyn Host, entry: &str, values: &str) -> Result<String, EntryError> {
    dialog::update_fields(host, entry, values)
}

/// A refusal of `entry` as the app shows it: `Feld „<the dialog's title>“: <reason>`.
pub fn explain(entry: &str, e: &EntryError) -> String {
    dialog::explain(entry, e)
}

/// Runs `entry` with `params` (a JSON object), reading the design through `host`. An entry that
/// changed FCam's document then shows the jobs in FCam's panel and keeps its rows for the
/// panel's listener ([`panel::jobs::after_change`]).
pub fn execute_with(host: &mut dyn Host, entry: &str, params: &str) -> Result<String, EntryError> {
    let mut tracked = Tracked { host, wrote: false, preview: None, files: Vec::new(), edits: dialog::edits(entry) };
    let reply = execute_entry(&mut tracked, entry, params)?;
    if tracked.wrote {
        // The change itself succeeded; a panel that cannot be shown or kept leaves it standing,
        // and the listener then builds the rows itself.
        let _ = panel::jobs::after_change(tracked.host);
    }
    // The tool library or the machine list written: their panels show them again (FCam 0.45.0).
    for path in std::mem::take(&mut tracked.files) {
        let _ = panel::lists::after_write(tracked.host, &path);
    }
    Ok(reply)
}

/// The command that tells a run whether it is the form's live preview (SolidCraft 0.53).
pub(crate) const PREVIEW: &str = "plugin.preview";
/// How a file read in the form's preview fails (the preview has no folder grants).
pub(crate) const PREVIEW_READS: &str = "die Vorschau im Formular hat keine Ordnerfreigabe und liest nicht ";

/// A host that notes whether a run wrote FCam's document (`storage.patch`), and keeps the form's
/// live preview away from files.
///
/// SolidCraft 0.53 previews an edit entry while its form is open: a dry run on a scratch copy of
/// the design, with none of the plugin's folder grants. A file read or write there fails the whole
/// preview ("Vorschau: … permission denied: files.read:cam"), even when FCam takes the error. So
/// the first file access asks `plugin.preview` once; in a preview no file is asked for. A read
/// fails with [`PREVIEW_READS`], not as a missing file, so the preview never refuses for an empty
/// machine list or tool library that is really there; a write is dropped with the rest of the
/// scratch run. Run itself runs with the grants and is not touched.
struct Tracked<'a> {
    host: &'a mut dyn Host,
    wrote: bool,
    /// Whether this run is the form's preview; asked at the first file access.
    preview: Option<bool>,
    /// The files of the `cam` folder this run wrote, each once.
    files: Vec<String>,
    /// Whether the entry is an edit entry: SolidCraft fails a read entry that saves a per-user
    /// setting ("read entry may not use the host import user-storage.set"), even when FCam takes
    /// the error, so a read entry never asks.
    edits: bool,
}

impl Tracked<'_> {
    fn previewing(&mut self) -> bool {
        let host = &mut self.host;
        *self
            .preview
            .get_or_insert_with(|| host.run(PREVIEW, json!({})).ok().and_then(|r| r.get("preview").and_then(Value::as_bool)).unwrap_or(false))
    }
}

impl Host for Tracked<'_> {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        let reply = self.host.run(command, args)?;
        if command == "storage.patch" {
            self.wrote = true;
        }
        Ok(reply)
    }

    fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
        if self.previewing() {
            return Ok(());
        }
        self.host.write_file(grant, path, data)?;
        if !self.files.iter().any(|f| f == path) {
            self.files.push(path.to_owned());
        }
        Ok(())
    }

    fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        if self.previewing() {
            return Err(EntryError::host(job::READ_FILE, format!("{PREVIEW_READS}`{grant}/{path}`; „Ausführen“ liest sie")));
        }
        self.host.read_file(grant, path)
    }

    fn document_part(&mut self, offset: u64, len: u32) -> Result<Option<Vec<u8>>, EntryError> {
        self.host.document_part(offset, len)
    }

    fn open_form(&mut self, entry: &str, params: Value) -> Result<(), EntryError> {
        self.host.open_form(entry, params)
    }

    fn progress(&mut self, fraction: f32, message: &str) {
        self.host.progress(fraction, message);
    }

    fn cancelled(&mut self) -> bool {
        self.host.cancelled()
    }

    fn design_token(&mut self) -> Option<Value> {
        self.host.design_token()
    }

    fn set_panel_data(&mut self, panel: &str, cells: &[(String, PanelCell)]) -> Result<(), EntryError> {
        self.host.set_panel_data(panel, cells)
    }

    fn set_panel_cells(&mut self, panel: &str, cells: Vec<(String, PanelCell)>) -> Result<(), EntryError> {
        self.host.set_panel_cells(panel, cells)
    }

    fn put_blob(&mut self, name: &str, data: &[u8]) -> Result<(), EntryError> {
        self.host.put_blob(name, data)
    }

    fn get_blob(&mut self, name: &str, offset: u64, len: u32) -> Result<Option<Vec<u8>>, EntryError> {
        self.host.get_blob(name, offset, len)
    }

    fn clear_panel(&mut self, panel: &str) -> Result<(), EntryError> {
        self.host.clear_panel(panel)
    }

    fn show_panel(&mut self, panel: &str, visible: bool) -> Result<(), EntryError> {
        self.host.show_panel(panel, visible)
    }

    fn user_get(&mut self, key: &str) -> Result<Option<String>, EntryError> {
        self.host.user_get(key)
    }

    fn user_set(&mut self, key: &str, json: &str) -> Result<(), EntryError> {
        if !self.edits || self.previewing() {
            return Ok(());
        }
        self.host.user_set(key, json)
    }
}

fn execute_entry(host: &mut dyn Host, entry: &str, params: &str) -> Result<String, EntryError> {
    let mut params: Value = serde_json::from_str(params).map_err(|e| refuse("params", format!("not JSON: {e}")))?;
    // Reuse normal edit entries for panel events: the host permits only 32 declared entries.
    if matches!(entry, "preview" | "job") && params.get("panel").is_some() {
        if params["panel"] != panel::JOBS_PANEL || params["event"] != "press" {
            return Err(refuse("panel", "Preview and output require a press in the FCam jobs panel."));
        }
        let reply = panel::jobs::run(host, entry, params)?;
        return serde_json::to_string(&reply).map_err(|e| refuse("result", e.to_string()));
    }
    let mut save = true;
    let mut replace: Option<usize> = None;
    let mut picks_before: Option<(serde_json::Map<String, Value>, Vec<String>)> = None;
    let mut picked: Option<job::Picked> = None;
    let (file, job_name, add) = match params.as_object_mut() {
        Some(fields) => {
            let file = program_file(fields.remove("file").unwrap_or(Value::Null))?;
            if entry == "job" {
                save = match fields.remove("save") {
                    None | Some(Value::Null) => true,
                    Some(v) => v.as_bool().ok_or_else(|| refuse("save", "ist ja oder nein"))?,
                };
            }
            let (job_name, add) = if OPERATION_ENTRIES.contains(&entry) { (fields.remove("job"), fields.remove("add")) } else { (None, None) };
            if OPERATION_ENTRIES.contains(&entry) {
                // The dialog's tool dropdown names the tool number (FCam 0.48.0).
                toolchoice::apply(fields)?;
                replace = replace_number(fields.remove(REPLACE))?;
                // The picks as the app sent them, before they are turned and read, and the fields
                // there were before, so the job's record knows which fields came from them.
                let raw: serde_json::Map<String, Value> = PICK_FIELDS
                    .iter()
                    .filter_map(|k| fields.get(*k).filter(|v| v.as_array().is_some_and(|a| !a.is_empty())).map(|v| ((*k).to_owned(), v.clone())))
                    .collect();
                let before: Vec<String> = fields.keys().cloned().collect();
                picks_before = Some((raw, before));
                // In a job the current setup's orientation turns the picked geometry and every
                // model reply into the setup's frame (`turn`).
                let (turn, setup_name) = match job_name.as_ref().and_then(Value::as_str) {
                    Some(name) => {
                        let job = job::load(host, name)?;
                        let setup = job.current()?;
                        (setup.frame(), setup.name.clone())
                    }
                    None => (turn::Frame::default(), String::new()),
                };
                if let Some(geometry) = fields.get_mut("geometry") {
                    turn.turn_value(geometry);
                }
                for key in [selection::DEPTH_AT, selection::TOP_AT, selection::START_AT] {
                    if let Some(picked) = fields.get_mut(key) {
                        turn.turn_value(picked);
                    }
                }
                // The dialog sends its selection field even when nothing is picked; a script that
                // gives no `geometry` keeps its own positions, grid or single hole.
                let dialog_without_picks = fields.get("geometry").is_some_and(|g| g.is_null() || g.as_array().is_some_and(Vec::is_empty));
                selection::fill(&mut turn::Turned { host: &mut *host, turn }, entry, fields)?;
                // A new hole pattern from the dialog comes from the sketch: its points or circles
                // picked. Without them it would be one hole at the zero.
                if entry == "hole-pattern"
                    && dialog_without_picks
                    && replace.is_none()
                    && fields.get("at").and_then(Value::as_str).is_none_or(|a| a.trim().is_empty())
                    && !PATTERN_GRID_KEYS.iter().any(|k| fields.contains_key(*k))
                {
                    return Err(refuse("geometry", "Skizzenpunkte oder Kreise anklicken: das Bohrbild entsteht aus der Skizze"));
                }
                // The depth picked on the model is kept as the bottom's model Z, so a job plans
                // the operation again without the pick. A refused pick in a turned setup names the
                // setup's tool direction.
                if DEPTH_PICK_ENTRIES.contains(&entry)
                    && let Some(z) = selection::depth_pick(&mut turn::Turned { host: &mut *host, turn }, entry, fields).map_err(|mut e| {
                        if e.field == selection::DEPTH_AT && e.command.is_none() {
                            e.reason = dialog::depth_note(&e.reason, &setup_name, turn);
                        }
                        e
                    })?
                {
                    fields.insert("bottom_z".into(), json!(z));
                }
                // The top picked on the model likewise, as the top's model Z.
                if TOP_PICK_ENTRIES.contains(&entry)
                    && let Some(z) = selection::top_pick(&mut turn::Turned { host: &mut *host, turn }, entry, fields).map_err(|mut e| {
                        if e.field == selection::TOP_AT && e.command.is_none() {
                            e.reason = dialog::depth_note(&e.reason, &setup_name, turn);
                        }
                        e
                    })?
                {
                    fields.insert("top_z".into(), json!(z));
                }
                // Where an open contour begins, likewise as model X and Y.
                if TOP_PICK_ENTRIES.contains(&entry)
                    && let Some([x, y]) = selection::start_pick(&mut turn::Turned { host: &mut *host, turn }, entry, fields)?
                {
                    fields.insert("start_x".into(), json!(x));
                    fields.insert("start_y".into(), json!(y));
                }
            }
            if entry == "setup" {
                zero_from_selection(host, fields)?;
            }
            if let Some((raw, before)) = picks_before.take().filter(|(raw, _)| !raw.is_empty()) {
                let filled = fields.keys().filter(|k| !before.contains(k)).cloned().collect();
                picked = Some(job::Picked { fields: raw, filled });
            }
            (file, job_name, add)
        }
        None => (None, None, None),
    };
    let mut result = match job_name {
        Some(name) => {
            let name = name.as_str().map(str::to_owned).ok_or_else(|| refuse("job", "der Jobname ist ein Text"))?;
            let add = match add {
                None => true,
                Some(v) => v.as_bool().ok_or_else(|| refuse("add", "ist ja oder nein"))?,
            };
            in_job(host, entry, &name, Change { add, replace, picked }, params)?
        }
        None if replace.is_some() => return Err(refuse(REPLACE, "ersetzt eine Bearbeitung eines Jobs: `job` angeben")),
        None => run_entry(host, entry, params)?,
    };
    // A posted job's setup sheet is written beside its program, never shown in the reply.
    let sheet_page = result.as_object_mut().and_then(|fields| fields.remove(job::SHEET_HTML)).and_then(|v| v.as_str().map(str::to_owned));
    let copy_to = result.as_object_mut().and_then(|fields| fields.remove(job::COPY_TO));
    let in_cam = copy_to.as_ref().and_then(|c| c.get("cam")).and_then(Value::as_str).map(str::to_owned);
    // A whole machine folder is outside the plugin's grant: the reply carries the sheet, and
    // FCam-Window writes the program and the sheet there.
    if copy_to.as_ref().is_some_and(|c| c.get("path").is_some())
        && let (Some(page), Some(program)) = (&sheet_page, result.get("program_file").and_then(Value::as_str))
    {
        result["sheet_file"] = json!(sheet::file_name(program));
        result[job::SHEET_HTML] = json!(page);
    }
    if let Some(name) = file.filter(|_| save) {
        let text = program_text(&result).ok_or_else(|| refuse("file", format!("`{entry}` makes no program to write")))?;
        host.write_file(job::CAM_GRANT, &name, text.as_bytes())?;
        write_sheet(host, &mut result, &name, sheet_page.as_deref());
        write_machine_copy(host, &mut result, in_cam.as_deref(), &name, &text, sheet_page.as_deref());
        result["file"] = Value::String(name);
    } else if let Some(name) = result.get("program_file").and_then(Value::as_str).map(str::to_owned)
        && let Some(text) = program_text(&result)
    {
        // A posted job without a file name is written under its own name. Without the folder
        // (the dialog's preview has none) the program is still shown, and the reply says why it
        // was not written.
        // `save: false` writes nothing, also with a file name given.
        if save {
            match host.write_file(job::CAM_GRANT, &name, text.as_bytes()) {
                Ok(()) => {
                    write_sheet(host, &mut result, &name, sheet_page.as_deref());
                    write_machine_copy(host, &mut result, in_cam.as_deref(), &name, &text, sheet_page.as_deref());
                    result["file"] = Value::String(name);
                }
                Err(e) => result["file_note"] = json!(format!("nicht gespeichert ({}): {}", name, e.reason)),
            }
        }
    }
    serde_json::to_string(&result).map_err(|e| refuse("result", e.to_string()))
}

/// Writes a posted job's setup sheet beside program `program` and says so in the reply (`sheet`),
/// or why not (`sheet_note`); the program stays written either way.
fn write_sheet(host: &mut dyn Host, result: &mut Value, program: &str, page: Option<&str>) {
    let Some(page) = page else { return };
    let name = sheet::file_name(program);
    match host.write_file(job::CAM_GRANT, &name, page.as_bytes()) {
        Ok(()) => result["sheet"] = Value::String(name),
        Err(e) => result["sheet_note"] = json!(format!("Einrichteblatt nicht gespeichert ({name}): {}", e.reason)),
    }
}

/// Writes the program and its sheet also into the machine's own folder in `cam` (`folder/name`),
/// and says so in the reply (`machine_file`, `machine_sheet`) or why not (`machine_note`); what is
/// written in `cam` itself stays either way.
fn write_machine_copy(host: &mut dyn Host, result: &mut Value, folder: Option<&str>, name: &str, text: &str, page: Option<&str>) {
    let Some(folder) = folder else { return };
    let file = format!("{folder}/{name}");
    if let Err(e) = host.write_file(job::CAM_GRANT, &file, text.as_bytes()) {
        result["machine_note"] = json!(format!("nicht in den Maschinenordner geschrieben ({file}): {}", e.reason));
        return;
    }
    result["machine_file"] = Value::String(file.clone());
    if let Some(page) = page {
        let sheet = sheet::file_name(&file);
        match host.write_file(job::CAM_GRANT, &sheet, page.as_bytes()) {
            Ok(()) => result["machine_sheet"] = Value::String(sheet),
            Err(e) => result["machine_note"] = json!(format!("Einrichteblatt nicht in den Maschinenordner geschrieben ({sheet}): {}", e.reason)),
        }
    }
}

/// `setup`'s selection field: each axis of the work zero a pick gives (see [`selection::zero_pick`]).
/// SolidCraft 0.44 refuses `selection.get` from a read entry, so the old `zero_from_selection`
/// option is refused with what to do instead.
fn zero_from_selection(host: &mut dyn Host, fields: &mut serde_json::Map<String, Value>) -> Result<(), EntryError> {
    if fields.remove("zero_from_selection").is_some_and(|v| v != Value::Bool(false) && !v.is_null()) {
        return Err(refuse("zero_from_selection", "den Nullpunkt im Feld „Nullpunkt“ anklicken (Flächen, Kanten, Skizzenpunkt oder Kreis)"));
    }
    if let Some(orientation) = selection::orientation_pick(host, fields)? {
        fields.insert("orientation".into(), json!(orientation));
    }
    if let Some(x) = selection::x_axis_pick(host, fields)? {
        fields.insert("x_axis".into(), json!(x));
    }
    let picked = selection::zero_pick(host, fields)?;
    for (key, value) in ["zero_x", "zero_y", "zero_z"].into_iter().zip(picked) {
        if let Some(v) = value {
            fields.insert(key.into(), json!(v));
        }
    }
    if picked.iter().any(Option::is_some) {
        fields.insert("zero_picked".into(), json!(picked.map(|v| v.is_some())));
    }
    Ok(())
}

/// `replace`'s value: none, or an operation number from 1.
fn replace_number(value: Option<Value>) -> Result<Option<usize>, EntryError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n >= 1)
            .map(Some)
            .ok_or_else(|| refuse(REPLACE, "die Nummer der Bearbeitung, die ersetzt wird, ab 1")),
    }
}

/// What an operation run in a job does to the job: `add` appends it to the current setup,
/// `replace` puts it in place of operation N there instead; `picked` goes with its record.
struct Change {
    add: bool,
    replace: Option<usize>,
    picked: Option<job::Picked>,
}

/// Runs an operation entry with the job's current setup and its tools, shows its program and,
/// with `add`, appends it to that setup (with `replace`, puts it in place of that operation).
fn in_job(host: &mut dyn Host, entry: &str, name: &str, change: Change, params: Value) -> Result<Value, EntryError> {
    let mut job = job::load(host, name)?;
    let Value::Object(mut recorded) = params else {
        return Err(refuse("params", "the fields must be a JSON object"));
    };
    let s = job.setup_index(None)?;
    // The operation replaced: it must be there and be made by this entry.
    if let Some(n) = change.replace {
        let setup = &job.setups[s];
        match setup.operations.get(n - 1) {
            Some(op) if op.entry == entry => {}
            Some(op) => {
                return Err(refuse(REPLACE, format!("Bearbeitung {n} in `{}` ist eine `{}`, keine `{entry}`", setup.name, op.entry)));
            }
            None => return Err(refuse(REPLACE, format!("`{}` hat {} Bearbeitungen, nicht {n}", setup.name, setup.operations.len()))),
        }
    }
    let zero = job::setup_zero(host, &job, s)?;
    // A tool the job lacks comes from the library; a hole entry without one chooses it.
    let picked = toolpick::tool_for(host, &mut job, s, zero, entry, &mut recorded)?;
    let mut fields = recorded.clone();
    job::fill(host, &job, &job.setups[s], zero, entry, &entry_keys(entry), &mut fields)?;
    let mut planned = plan_entry(&mut turn::Turned { host: &mut *host, turn: job.setups[s].frame() }, entry, fields)?;
    // Never deeper under the stock than a breakthrough (FCam 0.59.0), as the job plans it too.
    if let Ok(stock) = job::setup_stock(host, &job, s) {
        job::above_stock_floor(&planned, &recorded, &stock, zero, job.setups[s].frame())?;
        // Deeper than the flutes: said, not refused.
        let flutes = job::flute_warnings(&planned.program.operations, &stock, zero, job.setups[s].frame());
        if !flutes.is_empty() {
            let mut all: Vec<Value> = planned.extra.get("warnings").and_then(Value::as_array).cloned().unwrap_or_default();
            all.extend(flutes.into_iter().map(Value::from));
            planned.extra.insert("warnings".into(), Value::Array(all));
        }
    }
    planned.program.work_offset = job.setups[s].work_offset;
    let op_name = planned.program.name.clone();
    let mut result = post_planned(planned)?;
    if let Some(picked) = picked {
        result["tool"] = picked;
    }
    if let Some(n) = change.replace {
        // In place: it keeps its name (the user may have renamed it) and whether it is skipped.
        if let Some(op) = job.setups[s].operations.get_mut(n - 1) {
            op.params = recorded;
            op.picked = change.picked;
        }
        job::save(host, &job)?;
        result["job"] = json!({"name": job.name, "setup": job.setups[s].name, "number": n, "replaced": true});
    } else if change.add {
        job.setups[s].operations.push(job::OperationRecord {
            name: op_name,
            entry: entry.into(),
            skip: false,
            params: recorded,
            picked: change.picked,
        });
        job::save(host, &job)?;
        let setup = &job.setups[s];
        result["job"] = json!({"name": job.name, "setup": setup.name, "number": setup.operations.len()});
    }
    Ok(result)
}

/// The entries that parse their tool, feed and post fields themselves (not through [`Flat`]):
/// their own key list is every field they take.
const OWN_KEY_ENTRIES: &[&str] = &["model-holes", "model-face", "model-bore"];

/// Every field an operation entry accepts, for [`job::fill`].
pub(crate) fn entry_keys(entry: &str) -> Vec<&'static str> {
    let own: &[&str] = match entry {
        "rect" => RECT_KEYS,
        "hole-pattern" => PATTERN_KEYS,
        "model-holes" => model::HOLES_KEYS,
        "model-face" => face::FACE_KEYS,
        "model-bore" => bore::BORE_KEYS,
        "sketch" => SKETCH_ENTRY_KEYS,
        "sketch-slot" => slot::SLOT_KEYS,
        "sketch-edge" => edge::EDGE_KEYS,
        _ => &[],
    };
    if OWN_KEY_ENTRIES.contains(&entry) {
        return own.to_vec();
    }
    own.iter().chain(FLAT_KEYS).copied().collect()
}

/// Plans one operation entry with its filled fields, for the dialog and for the job's post.
pub(crate) fn plan_entry(host: &mut dyn Host, entry: &str, mut fields: serde_json::Map<String, Value>) -> Result<Planned, EntryError> {
    heights::apply(host, entry, &mut fields)?;
    let params = Value::Object(fields);
    match entry {
        "rect" => rect_plan(flat_input(params, RECT_KEYS)?, None),
        "hole-pattern" => hole_pattern_plan(flat_input(params, PATTERN_KEYS)?),
        "model-holes" => model::holes_plan(host, input(params)?),
        "model-bore" => bore::model_bore_plan(host, flat_input(params, bore::BORE_KEYS)?),
        "model-face" => face::face_plan(host, input(params)?),
        "sketch" => match sketch_route(params) {
            (params, true) => edges::model_edges_plan(host, flat_input(params, edges::MODEL_EDGES_KEYS)?),
            (params, false) => model::sketch_plan(host, flat_input(params, model::SKETCH_KEYS)?, None),
        },
        "sketch-slot" => slot::sketch_slot_plan(host, flat_input(params, slot::SLOT_KEYS)?),
        "sketch-edge" => edge::sketch_edge_plan(host, flat_input(params, edge::EDGE_KEYS)?),
        other => Err(refuse("job", format!("`{other}` plant keine Bearbeitung für einen Job"))),
    }
}

/// The `sketch` entry's fields: a sketch's, plus the body and the edges or face it machines
/// instead of a sketch.
const SKETCH_ENTRY_KEYS: &[&str] = &[
    "sketch",
    "dogbone",
    "rest_after",
    "body",
    "edges",
    "edge_names",
    "face",
    "profiles",
    "curves",
    "complete",
    "close_open",
    "open_side",
    "start_x",
    "start_y",
    "stepdown",
    "stepover",
    "side",
    "kind",
    "zero_x",
    "zero_y",
    "zero_z",
    "climb",
    "stock_to_leave",
    "ramp_angle",
    "lead_radius",
    "tabs",
    "tab_width",
    "tab_height",
    "overmill_bores",
];

/// Which way the `sketch` entry goes: model edges or a model face when `edges` or `face` is given
/// and `sketch` is not, else the sketch. The other way's empty fields (the dialog sends them) are
/// dropped; a filled one stays, so the chosen way refuses it by name.
fn sketch_route(params: Value) -> (Value, bool) {
    let Value::Object(mut map) = params else { return (params, false) };
    let given = |map: &serde_json::Map<String, Value>, key: &str| match map.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(_) => true,
    };
    let model = (given(&map, "edges") || given(&map, "face")) && !given(&map, "sketch");
    let other: &[&str] = if model { &["sketch", "curves"] } else { &["body", "edges", "edge_names", "face"] };
    for key in other {
        if !given(&map, key) {
            map.remove(*key);
        }
    }

    (Value::Object(map), model)
}

/// Runs an entry on its own, without a job.
fn run_entry(host: &mut dyn Host, entry: &str, params: Value) -> Result<Value, EntryError> {
    Ok(match entry {
        "about" => panel::help::show(host, about())?,
        panel::SHOW => panel::show_all(host)?,
        "setup" => {
            let mut params = params;
            let turn = view::wanted(&mut params)?;
            let mut reply = job::setup(host, input(params)?)?;
            if let Some(o) = turn {
                view::look(host, o, &mut reply);
            }
            reply
        }
        "tool" => job::tool(host, input(params)?)?,
        "machine" => machines::machine(host, flat_input(params, machines::MACHINE_KEYS)?)?,
        "job" => job::job(host, input(params)?)?,
        "overview" => job::overview(host, input(params)?)?,
        "preview" => preview::preview(host, input(params)?)?,
        panel::jobs::REFRESH
        | panel::jobs::NEW
        | panel::jobs::OPEN
        | panel::jobs::UP
        | panel::jobs::DOWN
        | panel::jobs::SKIP
        | panel::jobs::REMOVE => panel::jobs::run(host, entry, params)?,
        e if panel::jobs::ADD.iter().any(|(name, ..)| *name == e) => panel::jobs::run(host, entry, params)?,
        e if panel::lists::ENTRIES.contains(&e) => panel::lists::run(host, entry, params)?,
        "contour" => contour_entry(input(params)?)?,
        "pocket" => pocket_entry(input(params)?)?,
        "drill" => drill_entry(input(params)?)?,
        // With "Start"/"Boden" as in a job (FCam 0.59).
        "rect" | "hole-pattern" => {
            let Value::Object(fields) = params else { return Err(refuse("params", "the fields must be a JSON object")) };
            post_planned(plan_entry(host, entry, fields)?)?
        }
        "rect-contour" => rect_entry(flat_input(params, RECT_KEYS)?, Some(Kind::Contour))?,
        "rect-pocket" => rect_entry(flat_input(params, RECT_KEYS)?, Some(Kind::Pocket))?,
        "model-holes" => model::holes(host, input(params)?)?,
        "model-face" => face::face_body(host, input(params)?)?,
        "sketch" => match sketch_route(params) {
            (params, true) => edges::model_edges(host, flat_input(params, edges::MODEL_EDGES_KEYS)?)?,
            (params, false) => model::sketch(host, flat_input(params, model::SKETCH_KEYS)?, None)?,
        },
        "sketch-pocket" => model::sketch(host, flat_input(params, model::SKETCH_KEYS)?, Some(Kind::Pocket))?,
        "sketch-contour" => model::sketch(host, flat_input(params, model::SKETCH_KEYS)?, Some(Kind::Contour))?,
        "sketch-slot" => slot::sketch_slot(host, flat_input(params, slot::SLOT_KEYS)?)?,
        "model-bore" => bore::model_bore(host, flat_input(params, bore::BORE_KEYS)?)?,
        "sketch-edge" => edge::sketch_edge(host, flat_input(params, edge::EDGE_KEYS)?)?,
        other => {
            return Err(refuse(
                "entry",
                format!(
                    "FCam has no entry `{other}`; it has {}. Scripts may still call `contour`, `pocket`, `drill`, `rect-contour`, `rect-pocket`, `sketch-pocket` and `sketch-contour`",
                    ENTRIES.join(", ")
                ),
            ));
        }
    })
}

fn input<T: DeserializeOwned>(params: Value) -> Result<T, EntryError> {
    serde_json::from_value(params).map_err(|e| refuse("params", e.to_string()))
}

fn about() -> Value {
    json!({
        "name": "FCam",
        "version": env!("CARGO_PKG_VERSION"),
        "entries": ENTRIES,
        "posts": Post::BUILTIN,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolInput {
    number: u32,
    diameter: f64,
    flute_length: f64,
    /// `flat_endmill` for milling; `drill`, `centre_drill` or `reamer` for drilling.
    kind: Option<ToolKind>,
    /// A corner radius makes a milling tool a corner-radius end mill (`bull_nose`).
    #[serde(default)]
    corner_radius: Option<f64>,
}

impl ToolInput {
    fn tool(&self, default: ToolKind) -> Result<Tool, EntryError> {
        milling_tool(self.number, self.kind.unwrap_or(default), self.diameter, self.flute_length, self.corner_radius)
    }
}

/// A tool of `kind`, a flat end mill turned corner-radius end mill when `corner_radius` is given.
pub(crate) fn milling_tool(number: u32, kind: ToolKind, diameter: f64, flute_length: f64, corner_radius: Option<f64>) -> Result<Tool, EntryError> {
    let kind = if kind == ToolKind::FlatEndmill && corner_radius.is_some() { ToolKind::BullNose } else { kind };
    let mut tool = Tool::new(number, kind, diameter, flute_length);
    tool.corner_radius = self::corner_radius(kind, diameter, corner_radius)?;
    Ok(tool)
}

/// The corner radius a tool of `kind` and `diameter` may have: one above 0 and at most half the
/// diameter for a corner-radius end mill, none for any other tool. Refused on `corner_radius`.
pub(crate) fn corner_radius(kind: ToolKind, diameter: f64, radius: Option<f64>) -> Result<Option<f64>, EntryError> {
    match (kind, radius) {
        (ToolKind::BullNose, None) => Err(refuse("corner_radius", "ein Eckradiusfräser braucht seinen Eckradius")),
        (ToolKind::BullNose, Some(r)) if !(r.is_finite() && r > 0.0 && r <= diameter / 2.0 + 1e-9) => {
            Err(refuse("corner_radius", format!("der Eckradius liegt über 0 und höchstens beim halben Durchmesser ({} mm)", job::mm(diameter / 2.0))))
        }
        (ToolKind::BullNose, Some(r)) => Ok(Some(r.min(diameter / 2.0))),
        (_, None) => Ok(None),
        (_, Some(_)) => Err(refuse("corner_radius", "einen Eckradius hat nur ein Eckradiusfräser (bull_nose)")),
    }
}

/// The stepover of an area cut (pocket, face, a wide slot) with `tool`: `given`, or `share` of
/// the diameter. A corner-radius end mill cuts flat only over D - 2r: a wider stepover would
/// leave ridges standing on the floor, so it is refused, and the default is held to that width.
pub(crate) fn area_stepover(tool: &Tool, given: Option<f64>, share: f64) -> Result<f64, EntryError> {
    let Some(r) = tool.corner_radius else { return Ok(given.unwrap_or(share * tool.diameter)) };
    let flat = tool.diameter - 2.0 * r;
    if flat <= 1e-6 {
        return Err(refuse(
            "corner_radius",
            format!(
                "Eckradius {} mm bei Ø{}: der Fräser hat keine flache Stirn, er ließe Grate am Boden; ein Werkzeug mit kleinerem Eckradius wählen",
                job::mm(r),
                job::mm(tool.diameter)
            ),
        ));
    }
    match given {
        None => Ok((share * tool.diameter).min(flat)),
        Some(s) if s > flat + 1e-9 => Err(refuse(
            "stepover",
            format!("höchstens {} mm: der Eckradius {} mm ließe sonst Grate am Boden stehen (flache Stirn D − 2r)", job::mm(flat), job::mm(r)),
        )),
        Some(s) => Ok(s),
    }
}

/// The bottom a contour or pocket cuts to: `bottom`, or `floor_stock` above it when roughing for
/// a finishing pass. A finishing pass goes to size, so it takes no floor stock.
pub(crate) fn rough_bottom(top: f64, bottom: f64, floor_stock: f64, finish: bool) -> Result<f64, EntryError> {
    if !(floor_stock.is_finite() && floor_stock >= 0.0) {
        return Err(refuse("floor_stock", "das Aufmaß am Boden muss 0 mm oder mehr sein"));
    }
    if floor_stock == 0.0 {
        return Ok(bottom);
    }
    if finish {
        return Err(refuse("floor_stock", "der Schlichtgang geht auf Maß; das Aufmaß am Boden gehört zum Schruppen davor"));
    }
    let raised = bottom + floor_stock;
    if !(raised < top - 1e-9) {
        return Err(refuse("floor_stock", "das Aufmaß am Boden muss kleiner als die Tiefe sein"));
    }
    Ok(raised)
}

/// The finishing fields of the contour and pocket entries, handed on to the flat inputs.
pub(crate) fn finishing(map: &mut serde_json::Map<String, Value>, finish: bool, floor_stock: Option<f64>) {
    if finish {
        map.insert("finish".into(), json!(true));
    }
    if let Some(f) = floor_stock {
        map.insert("floor_stock".into(), json!(f));
    }
}

/// The operation's name, marked when it is the finishing pass.
pub(crate) fn finish_name(name: String, finish: bool) -> String {
    if finish { format!("{name} finish") } else { name }
}

/// An open contour: each of `paths` followed with the tool on `side` of it, seen in the direction
/// the path is drawn, through the depth passes of `input` (its regions are not used). Climb
/// milling has the tool on the left of its way (G41), so with `climb` a path whose side is right
/// is cut backwards, and without it a path whose side is left.
pub(crate) fn contour_open_plan(
    input: ContourInput,
    paths: &[fcam_core::OpenPath],
    side: fcam_core::OpenSide,
    leads: &fcam_core::Leads,
    from_start: bool,
) -> Result<Planned, EntryError> {
    use fcam_core::OpenSide;
    let tool = input.tool.tool(ToolKind::FlatEndmill)?;
    let bottom = rough_bottom(input.top, input.bottom, input.floor_stock, input.finish)?;
    let cut = Cut {
        heights: heights(input.top, bottom, input.clearance, input.retract),
        feeds: Feeds { cut: input.feed, plunge: input.plunge.unwrap_or(input.feed / 3.0) },
        stepdown: input.stepdown,
    };
    // From a start point ("Start bei") the cut runs along the chain as turned to begin there, the
    // side seen that way; otherwise "Gleichlauf" picks the way (left forward is climb).
    let reverse = match side {
        _ if from_start => false,
        OpenSide::On => false,
        OpenSide::Left => !input.climb,
        OpenSide::Right => input.climb,
    };
    // The core's side is seen along the way it cuts: a path cut backwards has its sides swapped.
    let along = match (side, reverse) {
        (OpenSide::Left, true) => OpenSide::Right,
        (OpenSide::Right, true) => OpenSide::Left,
        (s, _) => s,
    };
    let params = fcam_core::OpenContourParams {
        side: along,
        reverse,
        stock_to_leave: input.stock_to_leave,
        tolerance: TOLERANCE,
        extend_start: 0.0,
        extend_end: 0.0,
    };
    let path = fcam_core::contour_open(paths, &tool, &params, leads, &cut)?;
    let name = finish_name(input.name.unwrap_or_else(|| "Open contour".into()), input.finish);
    let side_name = match side {
        OpenSide::Left => "left",
        OpenSide::Right => "right",
        OpenSide::On => "on",
    };
    // Whether the cut climbs, as it comes out: from a start point it follows from the side.
    let climb = match side {
        OpenSide::On => None,
        _ if from_start => Some(side == OpenSide::Left),
        _ => Some(input.climb),
    };
    let job = Job {
        name,
        tool,
        spindle_rpm: input.spindle_rpm,
        coolant: input.coolant,
        post: &input.post,
        canned_cycles: None,
        work_offset: input.work_offset,
    };
    let mut planned = plan_one(job, path, &cut.heights)?;
    planned.extra.insert("open_side".into(), json!(side_name));
    if let Some(climb) = climb {
        planned.extra.insert("climb".into(), json!(climb));
    }
    if from_start {
        planned.extra.insert("from_start".into(), json!(true));
    }
    Ok(planned)
}

/// A contour in work coordinates (mm): the part's outline as a polygon or as regions.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ContourInput {
    #[serde(default)]
    polygon: Vec<[f64; 2]>,
    #[serde(default)]
    regions: Vec<Region2>,
    tool: ToolInput,
    #[serde(default = "outside")]
    side: Side,
    #[serde(default = "yes")]
    climb: bool,
    #[serde(default)]
    stock_to_leave: f64,
    #[serde(default)]
    top: f64,
    bottom: f64,
    stepdown: f64,
    clearance: Option<f64>,
    retract: Option<f64>,
    feed: f64,
    plunge: Option<f64>,
    spindle_rpm: f64,
    #[serde(default)]
    coolant: bool,
    #[serde(default = "linuxcnc")]
    post: String,
    work_offset: Option<u8>,
    name: Option<String>,
    /// Material left on the floor for a finishing pass (mm): the cut stops that far above `bottom`.
    #[serde(default)]
    floor_stock: f64,
    /// The finishing pass, to size: a contour as before; a pocket's floor at `bottom` in one
    /// level, then its walls (islands too) in `stepdown`s, by default the whole depth in one.
    #[serde(default)]
    finish: bool,
    /// Relieve every sharp inner corner (a dog bone, [`fcam_core::ContourParams::dogbone`]).
    #[serde(default)]
    dogbone: bool,
}

/// A pocket in work coordinates (mm): the area to clear as a polygon with islands, or as regions.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PocketInput {
    #[serde(default)]
    polygon: Vec<[f64; 2]>,
    /// Islands left standing inside `polygon`.
    #[serde(default)]
    holes: Vec<Vec<[f64; 2]>>,
    #[serde(default)]
    regions: Vec<Region2>,
    tool: ToolInput,
    /// Distance between passes (mm); by default 40 % of the tool diameter.
    stepover: Option<f64>,
    #[serde(default = "yes")]
    climb: bool,
    #[serde(default)]
    stock_to_leave: f64,
    /// Steepest descent into uncut material (degrees); 0 plunges straight down.
    #[serde(default)]
    ramp_angle: f64,
    #[serde(default)]
    top: f64,
    bottom: f64,
    stepdown: f64,
    clearance: Option<f64>,
    retract: Option<f64>,
    feed: f64,
    plunge: Option<f64>,
    spindle_rpm: f64,
    #[serde(default)]
    coolant: bool,
    #[serde(default = "linuxcnc")]
    post: String,
    work_offset: Option<u8>,
    name: Option<String>,
    /// Material left on the floor for a finishing pass (mm): the cut stops that far above `bottom`.
    #[serde(default)]
    floor_stock: f64,
    /// The finishing pass, to size: a contour as before; a pocket's floor at `bottom` in one
    /// level, then its walls (islands too) in `stepdown`s, by default the whole depth in one.
    #[serde(default)]
    finish: bool,
    /// Relieve every sharp inner corner (a dog bone, [`fcam_core::ContourParams::dogbone`]).
    #[serde(default)]
    dogbone: bool,
    /// Rest machining: the diameter of the larger tool that cleared this pocket before (mm). The
    /// pass then cuts only what that tool left ([`fcam_core::pocket_rest`]); that pocket left the
    /// same stock on its walls as this one.
    rest_after: Option<f64>,
}

/// Holes drilled at points in work XY (mm), in pecks or in one feed each.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DrillInput {
    points: Vec<[f64; 2]>,
    tool: ToolInput,
    #[serde(default)]
    top: f64,
    bottom: f64,
    /// Depth of each peck (mm); without it each hole is drilled in one feed.
    peck: Option<f64>,
    /// Pause at the bottom of each hole (seconds).
    #[serde(default)]
    dwell: f64,
    clearance: Option<f64>,
    retract: Option<f64>,
    /// Drilling feed (mm/min).
    feed: f64,
    spindle_rpm: f64,
    #[serde(default)]
    coolant: bool,
    #[serde(default = "linuxcnc")]
    post: String,
    /// Each hole as one canned cycle (`G81`, `G82`, `G83`) or move by move; by default as the
    /// post writes it.
    canned_cycles: Option<bool>,
    work_offset: Option<u8>,
    name: Option<String>,
}

fn outside() -> Side {
    Side::Outside
}
fn yes() -> bool {
    true
}
pub(crate) fn linuxcnc() -> String {
    "linuxcnc".into()
}

fn polygon_loop(field: &str, pts: &[[f64; 2]]) -> Result<Loop2, EntryError> {
    if pts.len() < 3 || pts.len() > MAX_POINTS {
        return Err(refuse(field, format!("a polygon needs 3 to {MAX_POINTS} points, one has {}", pts.len())));
    }
    if pts.iter().flatten().any(|c| !c.is_finite()) {
        return Err(refuse(field, "every point must be two finite numbers"));
    }
    let pts: Vec<Vec2> = pts.iter().map(|p| Vec2 { x: p[0], y: p[1] }).collect();
    Ok(Loop2::polygon(&pts))
}

/// The shape to cut, from `polygon` (with `holes`) or from `regions`.
fn regions(polygon: &[[f64; 2]], holes: &[Vec<[f64; 2]>], regions: &[Region2]) -> Result<Vec<Region2>, EntryError> {
    match (polygon.is_empty(), regions.is_empty()) {
        (false, false) => Err(refuse("polygon", "give the shape as `polygon` or as `regions`, not both")),
        (true, true) => Err(refuse("polygon", "the shape needs a `polygon` (three or more [x, y] points) or `regions`")),
        (false, true) => {
            if holes.len() > MAX_HOLES {
                return Err(refuse("holes", format!("at most {MAX_HOLES} holes, there are {}", holes.len())));
            }
            let outer = polygon_loop("polygon", polygon)?;
            let holes = holes.iter().map(|h| polygon_loop("holes", h)).collect::<Result<_, _>>()?;
            Ok(vec![Region2 { outer, holes }])
        }
        (true, false) if !holes.is_empty() => Err(refuse("holes", "`holes` go with `polygon`; a region carries its own holes")),
        (true, false) if regions.len() > MAX_REGIONS => Err(refuse("regions", format!("at most {MAX_REGIONS} regions, there are {}", regions.len()))),
        (true, false) => Ok(regions.to_vec()),
    }
}

fn heights(top: f64, bottom: f64, clearance: Option<f64>, retract: Option<f64>) -> Heights {
    Heights { clearance: clearance.unwrap_or(top + 10.0), retract: retract.unwrap_or(top + 2.0), top, bottom }
}

/// What every entry hands on to [`finish`]: the operation and how to post it.
pub(crate) struct Job<'a> {
    pub(crate) name: String,
    pub(crate) tool: Tool,
    pub(crate) spindle_rpm: f64,
    pub(crate) coolant: bool,
    pub(crate) post: &'a str,
    /// Overrides the post's choice of canned drilling cycles.
    pub(crate) canned_cycles: Option<bool>,
    pub(crate) work_offset: Option<u8>,
}

/// Posts `program` (its toolpaths already verified), reads it back and estimates its time.
pub(crate) fn post_program(program: Program, post: &str, canned_cycles: Option<bool>) -> Result<Value, EntryError> {
    let mut post = Post::builtin(post).ok_or_else(|| refuse("post", format!("no post `{post}`; the posts are {}", Post::BUILTIN.join(", "))))?;
    if let Some(canned) = canned_cycles {
        post.canned_cycles = canned;
    }
    let gcode = emit(&program, &post)?;
    let check = readback(&gcode, &program, &post)?;
    if !check.within() {
        return Err(refuse(
            "toolpath",
            format!("the program reads back {:.4} mm from its toolpath, more than the {:.4} mm allowed", check.max_deviation, check.allowed),
        ));
    }
    let time = estimate(&program, &TimeModel::default())?;
    Ok(json!({
        "gcode": gcode,
        "lines": gcode.lines().count(),
        "readback": {"max_deviation": check.max_deviation, "allowed": check.allowed, "within": true},
        "seconds": time.total,
    }))
}

/// An entry's planned work, before posting: what a job collects from each operation and posts as
/// one program. `extra` holds the entry's own result fields (`holes`, `profiles`, ...), merged
/// into the result next to the G-code.
pub(crate) struct Planned {
    pub(crate) program: Program,
    pub(crate) post: String,
    /// Overrides the post's choice of canned drilling cycles.
    pub(crate) canned_cycles: Option<bool>,
    pub(crate) extra: serde_json::Map<String, Value>,
}

/// Verifies one operation's toolpath against its heights and wraps it as a one-operation plan.
pub(crate) fn plan_one(job: Job<'_>, path: Toolpath, heights: &Heights) -> Result<Planned, EntryError> {
    verify(&path, heights)?;
    let operation = Operation { name: job.name.clone(), tool: job.tool, spindle_rpm: job.spindle_rpm, coolant: job.coolant, path };
    Ok(Planned {
        program: Program { name: job.name, operations: vec![operation], work_offset: job.work_offset, ..Default::default() },
        post: job.post.to_owned(),
        canned_cycles: job.canned_cycles,
        extra: serde_json::Map::new(),
    })
}

/// Posts a plan as the polygon entries return it: the G-code as one text.
fn post_program_plan(planned: Planned) -> Result<Value, EntryError> {
    let mut result = post_program(planned.program, &planned.post, planned.canned_cycles)?;
    if let Value::Object(map) = &mut result {
        map.extend(planned.extra);
    }
    Ok(result)
}

/// Posts a plan, reads it back, and returns the result with the G-code as a list of lines and the
/// plan's own fields.
pub(crate) fn post_planned(planned: Planned) -> Result<Value, EntryError> {
    Ok(as_lines(post_program_plan(planned)?))
}

fn contour_entry(input: ContourInput) -> Result<Value, EntryError> {
    post_program_plan(contour_plan(input)?)
}

/// [`contour_entry`] before posting.
pub(crate) fn contour_plan(input: ContourInput) -> Result<Planned, EntryError> {
    let regions = regions(&input.polygon, &[], &input.regions)?;
    let tool = input.tool.tool(ToolKind::FlatEndmill)?;
    let bottom = rough_bottom(input.top, input.bottom, input.floor_stock, input.finish)?;
    let cut = Cut {
        heights: heights(input.top, bottom, input.clearance, input.retract),
        feeds: Feeds { cut: input.feed, plunge: input.plunge.unwrap_or(input.feed / 3.0) },
        stepdown: input.stepdown,
    };
    let params = ContourParams {
        side: input.side,
        climb: input.climb,
        stock_to_leave: input.stock_to_leave,
        tolerance: TOLERANCE,
        ramp_angle: 0.0,
        dogbone: input.dogbone,
    };
    let path = contour(&regions, &tool, &params, &cut)?;
    let name = finish_name(input.name.unwrap_or_else(|| "Contour".into()), input.finish);
    let job = Job {
        name,
        tool,
        spindle_rpm: input.spindle_rpm,
        coolant: input.coolant,
        post: &input.post,
        canned_cycles: None,
        work_offset: input.work_offset,
    };
    plan_one(job, path, &cut.heights)
}

/// A pocket's finishing pass: first the floor, cleared at the bottom in one level (the tool goes
/// down through what the roughing cut), then every wall, islands too, along the boundary in the
/// cut's depth passes. Both straight down: the roughing left only its stock to cut.
fn pocket_finish(regions: &[Region2], tool: &Tool, params: &PocketParams, cut: &Cut) -> Result<fcam_core::Toolpath, EntryError> {
    let depth = cut.heights.top - cut.heights.bottom;
    let floor = Cut { stepdown: depth.max(1e-6), ..*cut };
    let mut path = pocket(regions, tool, &PocketParams { ramp_angle: 0.0, ..*params }, &floor)?;
    let walls = ContourParams {
        side: Side::Inside,
        climb: params.climb,
        stock_to_leave: params.stock_to_leave,
        tolerance: params.tolerance,
        ramp_angle: 0.0,
        dogbone: params.dogbone,
    };
    path.append(contour(regions, tool, &walls, cut)?);
    Ok(path)
}

/// A pocket's rest pass after a tool of `prior` mm: refused with a finishing pass, a stepover
/// above the tool's radius, and where the larger tool left nothing this tool reaches.
fn pocket_rest_path(
    regions: &[Region2],
    tool: &Tool,
    params: PocketParams,
    prior: f64,
    finish: bool,
    cut: &Cut,
) -> Result<fcam_core::Toolpath, EntryError> {
    if finish {
        return Err(refuse("rest_after", "Restmaterial und Schlichtgang zusammen gehen nicht; den Schlichtgang als eigene Bearbeitung anlegen"));
    }
    if !(prior.is_finite() && prior > tool.diameter) {
        return Err(refuse("rest_after", format!("das vorige Werkzeug muss größer sein als dieses (Ø {} mm)", tool.diameter)));
    }
    if params.stepover > tool.radius() + 1e-9 {
        return Err(refuse("stepover", format!("beim Restmaterial höchstens der Werkzeugradius ({} mm)", tool.radius())));
    }
    let rest = fcam_core::RestParams { pocket: params, prior_diameter: prior, prior_stock_to_leave: params.stock_to_leave };
    let path = fcam_core::pocket_rest(regions, tool, &rest, cut)?;
    if path.moves.is_empty() {
        return Err(refuse("rest_after", format!("ein Werkzeug Ø {prior} mm lässt in dieser Tasche nichts stehen, das dieses Werkzeug erreicht")));
    }
    Ok(path)
}

fn pocket_entry(input: PocketInput) -> Result<Value, EntryError> {
    post_program_plan(pocket_plan(input)?)
}

/// [`pocket_entry`] before posting.
pub(crate) fn pocket_plan(input: PocketInput) -> Result<Planned, EntryError> {
    let regions = regions(&input.polygon, &input.holes, &input.regions)?;
    let tool = input.tool.tool(ToolKind::FlatEndmill)?;
    let bottom = rough_bottom(input.top, input.bottom, input.floor_stock, input.finish)?;
    let cut = Cut {
        heights: heights(input.top, bottom, input.clearance, input.retract),
        feeds: Feeds { cut: input.feed, plunge: input.plunge.unwrap_or(input.feed / 3.0) },
        stepdown: input.stepdown,
    };
    if !input.ramp_angle.is_finite() {
        return Err(refuse("ramp_angle", "the ramp angle must be a finite number of degrees"));
    }
    let params = PocketParams {
        stepover: area_stepover(&tool, input.stepover, 0.4)?,
        climb: input.climb,
        stock_to_leave: input.stock_to_leave,
        tolerance: TOLERANCE,
        ramp_angle: input.ramp_angle.to_radians(),
        dogbone: input.dogbone,
    };
    let (path, name) = match input.rest_after {
        Some(prior) => {
            (pocket_rest_path(&regions, &tool, params, prior, input.finish, &cut)?, format!("{} rest", input.name.unwrap_or_else(|| "Pocket".into())))
        }
        None if input.finish => (pocket_finish(&regions, &tool, &params, &cut)?, finish_name(input.name.unwrap_or_else(|| "Pocket".into()), true)),
        None => (pocket(&regions, &tool, &params, &cut)?, input.name.unwrap_or_else(|| "Pocket".into())),
    };
    let job = Job {
        name,
        tool,
        spindle_rpm: input.spindle_rpm,
        coolant: input.coolant,
        post: &input.post,
        canned_cycles: None,
        work_offset: input.work_offset,
    };
    plan_one(job, path, &cut.heights)
}

fn drill_entry(input: DrillInput) -> Result<Value, EntryError> {
    post_program_plan(drill_plan(input)?)
}

/// [`drill_entry`] before posting.
pub(crate) fn drill_plan(input: DrillInput) -> Result<Planned, EntryError> {
    if input.points.iter().flatten().any(|c| !c.is_finite()) {
        return Err(refuse("points", "every point must be two finite numbers"));
    }
    let points: Vec<Vec2> = input.points.iter().map(|p| Vec2 { x: p[0], y: p[1] }).collect();
    let tool = input.tool.tool(ToolKind::Drill)?;
    let cut = Cut {
        heights: heights(input.top, input.bottom, input.clearance, input.retract),
        feeds: Feeds { cut: input.feed, plunge: input.feed },
        // Without a peck every hole is one feed to the bottom: one level as deep as the hole.
        stepdown: input.peck.unwrap_or(input.top - input.bottom),
    };
    let path = drill(&points, &tool, &cut, input.dwell)?;
    let name = input.name.unwrap_or_else(|| "Drill".into());
    let job = Job {
        name,
        tool,
        spindle_rpm: input.spindle_rpm,
        coolant: input.coolant,
        post: &input.post,
        canned_cycles: input.canned_cycles,
        work_offset: input.work_offset,
    };
    plan_one(job, path, &cut.heights)
}

// The entries below take only flat numbers, choices and checkboxes, so the app's plugin dialog
// can draw them. Each builds the input of `contour`, `pocket` or `drill` and returns its result
// with the G-code as a list of lines, readable in the dialog's JSON view.

/// The entries whose dialog has the `depth_at` selection field (the cut's bottom picked on the model).
pub(crate) const DEPTH_PICK_ENTRIES: &[&str] = &["sketch", "sketch-slot", "sketch-edge", "model-face", "rect", "hole-pattern"];

/// The entries whose dialog has the `top_at` selection field (the cut's top picked on the model).
pub(crate) const TOP_PICK_ENTRIES: &[&str] = &["sketch", "sketch-slot", "sketch-edge", "model-face", "rect", "hole-pattern"];

/// The keys of [`Flat`], and of the two flat entries with it. Serde can't refuse unknown fields
/// of a struct with a flattened part, so [`flat_input`] does.
const FLAT_KEYS: &[&str] = &[
    "tool_number",
    "tool_diameter",
    "flute_length",
    "corner_radius",
    "top",
    "top_z",
    "top_offset",
    "plane_depth",
    "depth",
    "bottom_z",
    "bottom_plane",
    "feed",
    "spindle_rpm",
    "coolant",
    "post",
];
const RECT_KEYS: &[&str] =
    &["x", "y", "length", "width", "stepdown", "side", "stepover", "kind", "stock_to_leave", "floor_stock", "finish", "zero_z"];
const PATTERN_KEYS: &[&str] =
    &["x", "y", "columns", "rows", "spacing_x", "spacing_y", "at", "zero_x", "zero_y", "zero_z", "peck", "dwell", "canned_cycles", "through_point"];

fn flat_input<T: DeserializeOwned>(params: Value, keys: &[&str]) -> Result<T, EntryError> {
    if let Some(map) = params.as_object()
        && let Some(key) = map.keys().find(|k| !keys.contains(&k.as_str()) && !FLAT_KEYS.contains(&k.as_str()))
    {
        return Err(refuse("params", format!("unknown field `{key}`")));
    }
    input(params)
}

/// The tool, depths, feeds and post every flat entry shares.
#[derive(Deserialize)]
struct Flat {
    #[serde(default = "one")]
    tool_number: u32,
    tool_diameter: f64,
    #[serde(default = "twenty")]
    flute_length: f64,
    /// A corner-radius end mill's corner radius (mm); none for a flat end mill.
    #[serde(default)]
    corner_radius: Option<f64>,
    /// The top of the cut (mm); by default 0, or the entry's own (a sketch's plane).
    top: Option<f64>,
    /// The cut's top as a model Z (mm, in the setup's turned frame), from the entry's `top_at`
    /// pick; it wins over `top` ([`Flat::resolve_top`]).
    #[serde(default)]
    top_z: Option<f64>,
    /// The top this far above the operation's own plane (mm), from "Start: Fläche / Skizzenebene"
    /// ([`heights`]); it wins over `top` ([`Flat::on_plane`]).
    #[serde(default)]
    top_offset: Option<f64>,
    /// The cut ends on the operation's own plane, from "Boden: auf Fläche / Skizzenebene" ([`heights`]); it wins
    /// over `depth` and `bottom_z` ([`Flat::on_plane`]).
    #[serde(default)]
    bottom_plane: bool,
    /// The cut ends this far below the operation's own plane (mm), from "Boden: Tiefe unter
    /// Fläche / Skizzenebene" ([`heights`], FCam 0.59); it wins over `depth` and `bottom_z`.
    #[serde(default)]
    plane_depth: Option<f64>,
    /// How deep below `top` (mm, positive). Not needed when `bottom_z` is given.
    #[serde(default)]
    depth: f64,
    /// The cut's bottom as a model Z (mm, in the setup's turned frame), from the entry's
    /// `depth_at` pick; it wins over `depth` once the entry knows its top ([`Flat::resolve_bottom`]).
    #[serde(default)]
    bottom_z: Option<f64>,
    #[serde(default)]
    feed: Option<f64>,
    #[serde(default)]
    spindle_rpm: Option<f64>,
    #[serde(default)]
    coolant: bool,
    #[serde(default = "linuxcnc")]
    post: String,
}

pub(crate) fn one() -> u32 {
    1
}
fn twenty() -> f64 {
    20.0
}

impl Flat {
    /// Turns a picked bottom (`bottom_z`, model Z) into `depth` below the top: the typed `top`,
    /// else `default_top` (both work Z), with the work zero at model Z `zero_z`. A bottom that is
    /// not below the top is refused on `depth_at`, the field it was picked in.
    pub(crate) fn resolve_bottom(&mut self, default_top: f64, zero_z: f64) -> Result<(), EntryError> {
        self.resolve_top(zero_z)?;
        let Some(z) = self.bottom_z.take() else { return Ok(()) };
        let depth = self.top.unwrap_or(default_top) - (z - zero_z);
        if !(depth.is_finite() && depth > 1e-9) {
            // Both heights as model Z, and whether the top was left empty (then the entry's own
            // top holds: the sketch plane, or the work zero), so that case is told apart from a
            // top picked or typed too low.
            let top_z = self.top.unwrap_or(default_top) + zero_z;
            let (whence, then) =
                if self.top.is_some() { ("der Oberkante", "") } else { ("der vorgegebenen Oberkante", " („Oberkante bei“ ist leer)") };
            return Err(refuse(
                selection::DEPTH_AT,
                format!(
                    "die gewählte Tiefe Z {} liegt nicht unter {whence} Z {}{then}; eine tiefere Fläche, Kante oder einen Punkt wählen oder die Oberkante höher wählen",
                    job::mm(z),
                    job::mm(top_z)
                ),
            ));
        }
        self.depth = depth;
        Ok(())
    }

    /// The top a cut on `plane` (work Z: the sketch plane, or the height of the picked edges or
    /// faces) runs from when "Oberkante bei" and "Oberkante Z" are empty: `plane`, unless "Tiefe
    /// bis" was picked on that plane itself (within 0.001 mm), as on the floor beside a boss whose
    /// base edges were picked. Then the plane is the floor and the cut runs from `part_top` (work
    /// Z, the highest point of the design) down to it. Such a pick was refused before, so no kept
    /// operation changes. Resolves a picked top first.
    pub(crate) fn top_over(&mut self, plane: f64, part_top: f64, zero_z: f64) -> Result<f64, EntryError> {
        self.on_plane(plane, zero_z)?;
        self.resolve_top(zero_z)?;
        let floor = self.top.is_none() && self.bottom_z.is_some_and(|z| ((z - zero_z) - plane).abs() <= 0.001);
        Ok(if floor && part_top > plane + 1e-9 { part_top } else { plane })
    }

    /// Resolves the heights given against the operation's own `plane` (work Z, the work zero at
    /// model Z `zero_z`): `top_offset` becomes `top`, `bottom_plane` the bottom at the plane.
    pub(crate) fn on_plane(&mut self, plane: f64, zero_z: f64) -> Result<(), EntryError> {
        if let Some(offset) = self.top_offset.take() {
            self.top_z = None;
            self.top = Some(plane + offset);
        }
        if std::mem::take(&mut self.bottom_plane) {
            self.bottom_z = Some(plane + zero_z);
        }
        if let Some(depth) = self.plane_depth.take() {
            if !(depth.is_finite() && depth > 0.0) {
                return Err(refuse("depth", "die Tiefe unter Fläche / Skizzenebene ist größer als 0 mm"));
            }
            self.bottom_z = Some(plane - depth + zero_z);
        }
        Ok(())
    }

    /// Turns a picked top (`top_z`, model Z) into `top` (work Z), the work zero at model Z
    /// `zero_z`. [`Flat::resolve_bottom`] calls it first, as it reads the top.
    pub(crate) fn resolve_top(&mut self, zero_z: f64) -> Result<(), EntryError> {
        let Some(z) = self.top_z.take() else { return Ok(()) };
        let top = z - zero_z;
        if !top.is_finite() {
            return Err(refuse(selection::TOP_AT, "die gewählte Oberkante ist keine Zahl"));
        }
        self.top = Some(top);
        Ok(())
    }

    /// The fields `contour`, `pocket` and `drill` share, as their JSON input.
    fn common(&self, default_feed: f64, default_rpm: f64) -> Result<serde_json::Map<String, Value>, EntryError> {
        self.common_at(0.0, default_feed, default_rpm)
    }

    /// As [`Flat::common`], with the top at `default_top` unless the call gives one.
    fn common_at(&self, default_top: f64, default_feed: f64, default_rpm: f64) -> Result<serde_json::Map<String, Value>, EntryError> {
        if !(self.depth.is_finite() && self.depth > 0.0) {
            return Err(refuse("depth", "the depth must be above 0 mm"));
        }
        // A picked top is never dropped: an entry that does not resolve it refuses it.
        if self.top_z.is_some() {
            return Err(refuse(selection::TOP_AT, "diese Bearbeitung nimmt keine am Modell gewählte Oberkante; „Oberkante Z“ eingeben"));
        }
        if self.top_offset.is_some() || self.bottom_plane || self.plane_depth.is_some() {
            return Err(refuse("start", "diese Bearbeitung hat keine eigene Fläche; Oberkante und Tiefe als Zahl eingeben"));
        }
        let top = self.top.unwrap_or(default_top);
        let bottom = top - self.depth;
        let Value::Object(map) = json!({
            "tool": {"number": self.tool_number, "diameter": self.tool_diameter, "flute_length": self.flute_length, "corner_radius": self.corner_radius},
            "top": top,
            "bottom": bottom,
            "feed": self.feed.unwrap_or(default_feed),
            "spindle_rpm": self.spindle_rpm.unwrap_or(default_rpm),
            "coolant": self.coolant,
            "post": self.post,
        }) else {
            unreachable!("a JSON object literal")
        };
        Ok(map)
    }
}

/// A rectangle from its corner (`x`, `y`) and its size, with an optional depth per pass.
#[derive(Deserialize)]
pub(crate) struct RectInput {
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    length: f64,
    width: f64,
    /// Depth of each pass (mm); by default the whole depth in one.
    stepdown: Option<f64>,
    /// The outline as a contour or the area as a pocket; by default a contour.
    #[serde(default)]
    kind: Option<Kind>,
    /// Contour only: `outside`, `inside` or `on`.
    side: Option<Side>,
    /// Pocket only: distance between passes (mm).
    stepover: Option<f64>,
    /// Material left on the wall (mm); by default 0.
    stock_to_leave: Option<f64>,
    /// Material left on the floor (mm), for a finishing pass after this one.
    floor_stock: Option<f64>,
    /// The finishing pass (see [`PocketInput::finish`]).
    #[serde(default)]
    finish: bool,
    /// The work zero's model Z, for a top or bottom given as model Z (FCam 0.59: "Start" and
    /// "Boden" of [`heights`]).
    #[serde(default)]
    zero_z: f64,
    #[serde(flatten)]
    flat: Flat,
}

impl RectInput {
    fn polygon(&self) -> Result<Value, EntryError> {
        if !(self.length.is_finite() && self.length > 0.0 && self.width.is_finite() && self.width > 0.0) {
            return Err(refuse("length", "length and width must be above 0 mm"));
        }
        let (x0, y0, x1, y1) = (self.x, self.y, self.x + self.length, self.y + self.width);
        Ok(json!([[x0, y0], [x1, y0], [x1, y1], [x0, y1]]))
    }

    fn input(&self) -> Result<serde_json::Map<String, Value>, EntryError> {
        let mut map = self.flat.common(600.0, 12000.0)?;
        map.insert("polygon".into(), self.polygon()?);
        map.insert("stepdown".into(), json!(self.stepdown.unwrap_or(self.flat.depth)));
        match self.stock_to_leave {
            None => {}
            Some(v) if v.is_finite() && v >= 0.0 => {
                map.insert("stock_to_leave".into(), json!(v));
            }
            Some(_) => return Err(refuse("stock_to_leave", "das Aufmaß muss 0 mm oder mehr sein")),
        }
        finishing(&mut map, self.finish, self.floor_stock);
        Ok(map)
    }
}

/// The G-code of a result as a list of lines, for the dialog's JSON view.
pub(crate) fn as_lines(mut result: Value) -> Value {
    if let Some(gcode) = result.get("gcode").and_then(Value::as_str) {
        let lines: Vec<Value> = gcode.lines().map(|l| Value::String(l.to_owned())).collect();
        result["gcode"] = Value::Array(lines);
    }
    result
}

/// `rect`: a rectangle cut as a contour or cleared as a pocket, by `kind` (by default a contour).
/// `fixed` is the kind an old entry's name gives (`rect-contour`, `rect-pocket`): it wins over
/// `kind`, and that entry keeps refusing the other kind's field. The grouped entry ignores it,
/// because the dialog sends the defaults of both kinds.
fn rect_entry(input: RectInput, fixed: Option<Kind>) -> Result<Value, EntryError> {
    post_planned(rect_plan(input, fixed)?)
}

/// [`rect_entry`] before posting.
pub(crate) fn rect_plan(mut input: RectInput, fixed: Option<Kind>) -> Result<Planned, EntryError> {
    // A top or bottom from "Start"/"Boden" (model Z) becomes the top and depth; up to 0.58 the
    // top was typed (default 0) and the depth counted from it, which this leaves alone.
    input.flat.resolve_bottom(0.0, input.zero_z)?;
    match fixed.or(input.kind).unwrap_or(Kind::Contour) {
        Kind::Contour => rect_contour(input, fixed.is_some()),
        Kind::Pocket => rect_pocket(input, fixed.is_some()),
    }
}

fn rect_contour(input: RectInput, strict: bool) -> Result<Planned, EntryError> {
    if strict && input.stepover.is_some() {
        return Err(refuse("stepover", "a contour has no stepover; it is a pocket's"));
    }
    let mut map = input.input()?;
    map.insert("side".into(), json!(input.side.unwrap_or(Side::Outside)));
    map.insert("name".into(), json!("Rectangle contour"));
    contour_plan(self::input(Value::Object(map))?)
}

fn rect_pocket(input: RectInput, strict: bool) -> Result<Planned, EntryError> {
    if strict && input.side.is_some() {
        return Err(refuse("side", "a pocket has no side; it is a contour's"));
    }
    let mut map = input.input()?;
    if let Some(stepover) = input.stepover {
        map.insert("stepover".into(), json!(stepover));
    }
    map.insert("name".into(), json!("Rectangle pocket"));
    pocket_plan(self::input(Value::Object(map))?)
}

/// Holes on a grid: `columns` × `rows` from (`x`, `y`), `spacing_x` and `spacing_y` apart; or at
/// the model positions `at` (picked sketch points and circle centres), less the work zero.
#[derive(Deserialize)]
pub(crate) struct HolePatternInput {
    /// Model XY of each hole (`"x, y; x, y"`), instead of the grid.
    #[serde(default)]
    at: Option<String>,
    #[serde(default)]
    zero_x: f64,
    #[serde(default)]
    zero_y: f64,
    /// The work zero's model Z, for a top or bottom given as model Z (FCam 0.59).
    #[serde(default)]
    zero_z: f64,
    /// "Boden: durch das Teil" (FCam 0.60.1): the bottom is where the drill's full diameter
    /// ends, so its point goes deeper by its length.
    #[serde(default)]
    through_point: bool,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    #[serde(default = "one")]
    columns: u32,
    #[serde(default = "one")]
    rows: u32,
    #[serde(default)]
    spacing_x: f64,
    #[serde(default)]
    spacing_y: f64,
    /// Depth of each peck (mm); 0 or none: one feed to the bottom.
    peck: Option<f64>,
    #[serde(default)]
    dwell: f64,
    #[serde(default)]
    canned_cycles: bool,
    #[serde(flatten)]
    flat: Flat,
}

/// Most holes of one pattern, as `drill` allows.
const MAX_PATTERN_HOLES: u64 = 10_000;

/// [`hole_pattern`] before posting.
pub(crate) fn hole_pattern_plan(mut input: HolePatternInput) -> Result<Planned, EntryError> {
    input.flat.resolve_bottom(0.0, input.zero_z)?;
    if input.through_point {
        let drill = Tool::new(input.flat.tool_number, ToolKind::Drill, input.flat.tool_diameter, input.flat.flute_length);
        input.flat.depth += drill.point_length();
    }
    let (columns, rows) = (u64::from(input.columns), u64::from(input.rows));
    if columns == 0 || rows == 0 || columns * rows > MAX_PATTERN_HOLES {
        return Err(refuse("columns", format!("a pattern needs 1 to {MAX_PATTERN_HOLES} holes, columns × rows is {}", columns * rows)));
    }
    if !(input.spacing_x.is_finite() && input.spacing_y.is_finite()) {
        return Err(refuse("spacing_x", "the spacings must be finite numbers"));
    }
    if input.at.as_deref().is_none_or(|a| a.trim().is_empty()) && ((columns > 1 && input.spacing_x == 0.0) || (rows > 1 && input.spacing_y == 0.0)) {
        return Err(refuse("spacing_x", "holes in more than one column or row need a spacing other than 0, or they fall on each other"));
    }
    let points: Vec<[f64; 2]> = match model::positions(input.at.as_deref())? {
        Some(at) => {
            if columns > 1 || rows > 1 {
                return Err(refuse("at", "Positionen oder ein Raster, nicht beides: Spalten und Reihen auf 1"));
            }
            if !(input.zero_x.is_finite() && input.zero_y.is_finite()) {
                return Err(refuse("zero_x", "der Nullpunkt muss aus endlichen Zahlen bestehen"));
            }
            at.iter().map(|p| [p.x - input.zero_x, p.y - input.zero_y]).collect()
        }
        None => (0..rows)
            .flat_map(|r| (0..columns).map(move |c| (r, c)))
            .map(|(r, c)| [input.x + c as f64 * input.spacing_x, input.y + r as f64 * input.spacing_y])
            .collect(),
    };
    let mut map = input.flat.common(150.0, 3000.0)?;
    map.insert("points".into(), json!(points));
    if let Some(peck) = input.peck.filter(|p| *p != 0.0) {
        map.insert("peck".into(), json!(peck));
    }
    map.insert("dwell".into(), json!(input.dwell));
    map.insert("canned_cycles".into(), json!(input.canned_cycles));
    map.insert("name".into(), json!("Hole pattern"));
    drill_plan(self::input(Value::Object(map))?)
}

/// The generated `craft:plugin` bindings. Their glue needs `unsafe`; nothing else in FCam does.
#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
mod guest {
    wit_bindgen::generate!({ path: "wit", world: "panel-dialog-plugin" });

    use craft::plugin::types::{CommandFailure, FieldFailure, PluginError};
    use exports::craft::plugin::dialog_provider::Guest as DialogGuest;
    use exports::craft::plugin::entry::Guest;
    use exports::craft::plugin::ui_provider::Guest as UiGuest;
    use serde_json::Value;

    use super::panel;

    struct Fcam;

    /// The app's commands, through `craft:plugin/commands.run`.
    struct AppHost;

    fn describe(e: &PluginError) -> String {
        match e {
            PluginError::PermissionDenied(s) | PluginError::LimitExceeded(s) | PluginError::Trap(s) => s.clone(),
            PluginError::CommandFailed(f) => f.reason.clone(),
            PluginError::InvalidManifest(f) | PluginError::InvalidInput(f) => format!("{}: {}", f.field, f.reason),
            PluginError::Unsupported(s) => s.clone(),
            PluginError::Cancelled => "cancelled".into(),
        }
    }

    impl super::Host for AppHost {
        fn run(&mut self, command: &str, args: Value) -> Result<Value, super::EntryError> {
            let text = craft::plugin::commands::run(command, &args.to_string()).map_err(|e| super::EntryError::host(command, describe(&e)))?;
            serde_json::from_str(&text).map_err(|e| super::EntryError::host(command, format!("its reply is not JSON: {e}")))
        }

        fn read_file(&mut self, grant: &str, path: &str) -> Result<Vec<u8>, super::EntryError> {
            craft::plugin::files::read_file(grant, path).map_err(|e| {
                let reason = describe(&e);
                // Only a job of FCam up to 0.13 is read from a file: the design had no job of this name.
                let reason = if path.ends_with(".fcam.json") {
                    format!("{reason}; diese Konstruktion hat keinen Job dieses Namens: lege ihn mit „Aufspannung“ und „Neuer Job“ an")
                } else if matches!(e, PluginError::PermissionDenied(_)) {
                    format!("{reason}; give FCam its folder (grant `{grant}`) when installing it")
                } else {
                    reason
                };
                super::EntryError::host(super::job::READ_FILE, reason)
            })
        }

        fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), super::EntryError> {
            craft::plugin::files::write_file(grant, path, data).map_err(|e| {
                let reason = describe(&e);
                let reason = if matches!(e, PluginError::PermissionDenied(_)) {
                    format!("{reason}; give FCam a folder for programs (grant `{grant}`) when installing it, then try again")
                } else {
                    reason
                };
                super::EntryError::host(super::WRITE_FILE, reason)
            })
        }

        fn document_part(&mut self, offset: u64, len: u32) -> Result<Option<Vec<u8>>, super::EntryError> {
            // FCam's own id: inside a run the host would take its own data without it, but the
            // dialog hook runs outside one, where SolidCraft 0.46.2 needs the id named.
            craft::plugin::storage::get_document(Some(super::PLUGIN_ID), offset, len)
                .map(Some)
                .map_err(|e| super::EntryError::host("storage.get-document", describe(&e)))
        }

        fn open_form(&mut self, entry: &str, params: Value) -> Result<(), super::EntryError> {
            craft::plugin::forms::open(entry, &params.to_string()).map_err(|e| super::EntryError::host(super::OPEN_FORM, describe(&e)))
        }

        fn progress(&mut self, fraction: f32, message: &str) {
            craft::plugin::control::progress(fraction.clamp(0.0, 1.0), message);
        }

        fn cancelled(&mut self) -> bool {
            craft::plugin::control::cancelled()
        }

        fn design_token(&mut self) -> Option<Value> {
            let text = craft::plugin::design_state::get_token().ok()?;
            serde_json::from_str::<Value>(&text).ok().filter(Value::is_object)
        }

        fn set_panel_data(&mut self, panel: &str, cells: &[(String, panel::Cell)]) -> Result<(), super::EntryError> {
            let updates: Vec<Datum> = cells.iter().map(|(path, cell)| Datum { path: path.clone(), value: value(cell) }).collect();
            ui::set_data(panel, &updates).map_err(|e| super::EntryError::host("ui.set-data", describe(&e)))
        }

        fn set_panel_cells(&mut self, panel: &str, cells: Vec<(String, panel::Cell)>) -> Result<(), super::EntryError> {
            let updates: Vec<Datum> = cells.into_iter().map(|(path, cell)| Datum { path, value: owned(cell) }).collect();
            ui::set_data(panel, &updates).map_err(|e| super::EntryError::host("ui.set-data", describe(&e)))
        }

        fn put_blob(&mut self, name: &str, data: &[u8]) -> Result<(), super::EntryError> {
            craft::plugin::storage::put_blob(name, data, true, false)
                .map(|_| ())
                .map_err(|e| super::EntryError::host("storage.put-blob", describe(&e)))
        }

        fn get_blob(&mut self, name: &str, offset: u64, len: u32) -> Result<Option<Vec<u8>>, super::EntryError> {
            craft::plugin::storage::get_blob(Some(super::PLUGIN_ID), name, offset, len)
                .map(Some)
                .map_err(|e| super::EntryError::host("storage.get-blob", describe(&e)))
        }

        fn clear_panel(&mut self, panel: &str) -> Result<(), super::EntryError> {
            ui::clear_data(panel).map_err(|e| super::EntryError::host("ui.clear-data", describe(&e)))
        }

        fn show_panel(&mut self, panel: &str, visible: bool) -> Result<(), super::EntryError> {
            ui::show_panel(panel, visible).map_err(|e| super::EntryError::host("ui.show-panel", describe(&e)))
        }

        fn user_get(&mut self, key: &str) -> Result<Option<String>, super::EntryError> {
            craft::plugin::user_storage::get(key).map_err(|e| super::EntryError::host("user-storage.get", describe(&e)))
        }

        fn user_set(&mut self, key: &str, json: &str) -> Result<(), super::EntryError> {
            craft::plugin::user_storage::set(key, json).map_err(|e| super::EntryError::host("user-storage.set", describe(&e)))
        }
    }

    use craft::plugin::types::{ColorRole, Datum, Value as Cell};
    use craft::plugin::ui;

    fn value(cell: &panel::Cell) -> Cell {
        match cell {
            panel::Cell::None => Cell::None,
            panel::Cell::Flag(b) => Cell::Flag(*b),
            panel::Cell::Integer(i) => Cell::Integer(*i),
            panel::Cell::Number(x) => Cell::Number(*x),
            panel::Cell::Text(t) => Cell::Text(t.clone()),
            panel::Cell::GeometryRef(r) => Cell::GeometryRef(r.clone()),
        }
    }

    fn owned(cell: panel::Cell) -> Cell {
        match cell {
            panel::Cell::None => Cell::None,
            panel::Cell::Flag(b) => Cell::Flag(b),
            panel::Cell::Integer(i) => Cell::Integer(i),
            panel::Cell::Number(x) => Cell::Number(x),
            panel::Cell::Text(t) => Cell::Text(t),
            panel::Cell::GeometryRef(r) => Cell::GeometryRef(r),
        }
    }

    fn zone(z: panel::DockZone) -> ui::DockZone {
        match z {
            panel::DockZone::Left => ui::DockZone::Left,
            panel::DockZone::Right => ui::DockZone::Right,
            panel::DockZone::Bottom => ui::DockZone::Bottom,
        }
    }

    fn button(b: &panel::ButtonSpec) -> ui::ButtonSpec {
        ui::ButtonSpec { label: b.label.clone(), icon: b.icon.clone(), entry: b.entry.clone() }
    }

    fn role(r: panel::ColorRole) -> ColorRole {
        use panel::ColorRole as R;
        match r {
            R::Accent => ColorRole::Accent,
            R::Ok => ColorRole::Ok,
            R::Warn => ColorRole::Warn,
            R::Danger => ColorRole::Danger,
            R::Dim => ColorRole::Dim,
            R::Series1 => ColorRole::Series1,
            R::Series2 => ColorRole::Series2,
            R::Series3 => ColorRole::Series3,
            R::Series4 => ColorRole::Series4,
            R::Series5 => ColorRole::Series5,
            R::Series6 => ColorRole::Series6,
            R::Series7 => ColorRole::Series7,
            R::Series8 => ColorRole::Series8,
        }
    }

    fn field(f: &panel::Field) -> ui::Field {
        let kind = match f.kind {
            panel::FieldKind::Number => ui::FieldKind::Number,
            panel::FieldKind::Length => ui::FieldKind::Length,
            panel::FieldKind::Angle => ui::FieldKind::Angle,
            panel::FieldKind::Text => ui::FieldKind::Text,
            panel::FieldKind::Toggle => ui::FieldKind::Toggle,
            panel::FieldKind::Choice => ui::FieldKind::Choice,
            panel::FieldKind::Selection => ui::FieldKind::Selection,
        };
        ui::Field { key: f.key.clone(), label: f.label.clone(), kind, choices: f.choices.clone(), on_change: f.on_change.clone() }
    }

    fn table(t: &panel::TableSpec) -> ui::TableSpec {
        let select = match t.select {
            panel::SelectionMode::None => ui::SelectionMode::None,
            panel::SelectionMode::Single => ui::SelectionMode::Single,
            panel::SelectionMode::Multi => ui::SelectionMode::Multi,
        };
        ui::TableSpec {
            bind: t.bind.clone(),
            row_id: t.row_id.clone(),
            columns: t.columns.iter().map(|c| ui::Column { key: c.key.clone(), label: c.label.clone(), unit: c.unit.clone() }).collect(),
            select,
            on_select: t.on_select.clone(),
            on_edit: t.on_edit.clone(),
        }
    }

    fn chart(c: &panel::ChartSpec) -> ui::ChartSpec {
        let kind = match c.kind {
            panel::ChartKind::Line => ui::ChartKind::Line,
            panel::ChartKind::Bar => ui::ChartKind::Bar,
            panel::ChartKind::Scatter => ui::ChartKind::Scatter,
        };
        let series =
            c.series.iter().map(|s| ui::ChartSeries { label: s.label.clone(), role: role(s.role), x: s.x.clone(), y: s.y.clone() }).collect();
        ui::ChartSpec { kind, series }
    }

    fn widget(w: &panel::Widget) -> ui::Widget {
        use panel::Widget as W;
        match w {
            W::Group(children) => ui::Widget::Group(children.clone()),
            W::Tabs(tabs) => ui::Widget::Tabs(tabs.iter().map(|t| ui::Tab { label: t.label.clone(), child: t.child }).collect()),
            W::Split(s) => ui::Widget::Split(ui::SplitSpec { vertical: s.vertical, first: s.first, second: s.second }),
            W::Toolbar(buttons) => ui::Widget::Toolbar(buttons.iter().map(button).collect()),
            W::Button(b) => ui::Widget::Button(button(b)),
            W::Form(f) => ui::Widget::Form(ui::FormSpec { bind: f.bind.clone(), fields: f.fields.iter().map(field).collect() }),
            W::ItemList(l) => ui::Widget::ItemList(ui::ListSpec { bind: l.bind.clone(), on_select: l.on_select.clone() }),
            W::ItemTree(l) => ui::Widget::ItemTree(ui::TreeSpec { bind: l.bind.clone(), on_select: l.on_select.clone() }),
            W::Table(t) => ui::Widget::Table(table(t)),
            W::Chart(c) => ui::Widget::Chart(chart(c)),
            W::Text(t) => ui::Widget::Text(t.clone()),
            W::Progress(t) => ui::Widget::Progress(t.clone()),
            W::EmptyState(t) => ui::Widget::EmptyState(t.clone()),
        }
    }

    fn design_kind(k: panel::DesignKind) -> ui::DesignKind {
        match k {
            panel::DesignKind::Part => ui::DesignKind::Part,
            panel::DesignKind::Assembly => ui::DesignKind::Assembly,
            panel::DesignKind::Sketch => ui::DesignKind::Sketch,
            panel::DesignKind::Drawing => ui::DesignKind::Drawing,
        }
    }

    fn panel_spec(p: &panel::PanelSpec) -> ui::PanelSpec {
        let nodes = p.layout.nodes.iter().map(|n| ui::Node { widget: widget(&n.widget) }).collect();
        ui::PanelSpec {
            id: p.id.clone(),
            title: p.title.clone(),
            zones: p.zones.iter().copied().map(zone).collect(),
            layout: ui::Layout { root: p.layout.root, nodes },
        }
    }

    fn workspace(w: &panel::WorkspaceSpec) -> ui::WorkspaceSpec {
        let ribbon = w
            .ribbon
            .iter()
            .map(|t| ui::RibbonTab {
                name: t.name.clone(),
                groups: t.groups.iter().map(|g| ui::RibbonGroup { name: g.name.clone(), entries: g.entries.clone() }).collect(),
            })
            .collect();
        ui::WorkspaceSpec {
            id: w.id.clone(),
            name: w.name.clone(),
            icon: w.icon.clone(),
            applies_to: w.applies_to.iter().copied().map(design_kind).collect(),
            ribbon,
            panels: w.panels.iter().map(|(z, ids)| (zone(*z), ids.clone())).collect(),
            builtin_panels: w.builtin_panels.clone(),
            on_enter: w.on_enter.clone(),
            on_exit: w.on_exit.clone(),
        }
    }

    impl UiGuest for Fcam {
        /// The panels and workspaces of `plugin.json`, which the host compares with its manifest.
        fn describe() -> ui::Declarations {
            let d = panel::declarations();
            ui::Declarations {
                ui_version: d.ui_version,
                panels: d.panels.iter().map(panel_spec).collect(),
                workspaces: d.workspaces.iter().map(workspace).collect(),
            }
        }

        /// Panel actions run as ordinary `fcam.<entry>` commands with the event as their
        /// parameters, in the same transaction; FCam does its work there, not here.
        fn on_event(_event: ui::UiEvent) -> Result<(), PluginError> {
            Ok(())
        }

        /// Reserved: the host runs a workspace's `on_enter`/`on_exit` read entries instead.
        fn on_enter(_workspace: String) -> Result<(), PluginError> {
            Ok(())
        }

        fn on_exit(_workspace: String) -> Result<(), PluginError> {
            Ok(())
        }
    }

    impl Guest for Fcam {
        fn execute(entry: String, params: String) -> Result<String, PluginError> {
            // The app shows only the reason: it names the dialog's field itself.
            super::execute_with(&mut AppHost, &entry, &params).map_err(|e| match e.command {
                Some(command) => PluginError::CommandFailed(CommandFailure { command, reason: e.reason }),
                None => {
                    let reason = super::explain(&entry, &e);
                    PluginError::InvalidInput(FieldFailure { field: e.field, reason })
                }
            })
        }
    }

    impl DialogGuest for Fcam {
        fn update_fields(entry: String, values: String) -> Result<String, PluginError> {
            super::update_fields(&mut AppHost, &entry, &values).map_err(|e| match e.command {
                Some(command) => PluginError::CommandFailed(CommandFailure { command, reason: e.reason }),
                None => PluginError::InvalidInput(FieldFailure { field: e.field, reason: e.reason }),
            })
        }
    }

    export!(Fcam);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(entry: &str, params: Value) -> Result<Value, EntryError> {
        execute(entry, &params.to_string()).map(|text| serde_json::from_str(&text).unwrap())
    }

    fn gcode(entry: &str, params: Value) -> String {
        run(entry, params).unwrap()["gcode"].as_str().unwrap().to_owned()
    }

    /// A result's G-code as one text, whether it came as a text or as a list of lines.
    fn lines(out: &Value) -> String {
        out["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect::<Vec<_>>().join("\n")
    }

    /// The number after `letter` in a G-code line, if it has one.
    fn word(line: &str, letter: char) -> Option<f64> {
        line.split_whitespace().find_map(|w| w.strip_prefix(letter).and_then(|v| v.parse().ok()))
    }

    /// The X and Y every feed move of a program ends at, in order, carrying modal values over.
    fn feed_ends(gcode: &str) -> Vec<(f64, f64)> {
        let (mut x, mut y, mut feeding) = (0.0, 0.0, false);
        let mut ends = Vec::new();
        for line in gcode.lines() {
            let line = line.split(['(', ';']).next().unwrap_or("");
            match word(line, 'G').map(|g| g as i64) {
                Some(0) => feeding = false,
                Some(1..=3) => feeding = true,
                _ => {}
            }
            let (nx, ny) = (word(line, 'X'), word(line, 'Y'));
            x = nx.unwrap_or(x);
            y = ny.unwrap_or(y);
            if feeding && (nx.is_some() || ny.is_some()) {
                ends.push((x, y));
            }
        }
        ends
    }

    fn square() -> Value {
        json!({
            "polygon": [[0, 0], [40, 0], [40, 30], [0, 30]],
            "tool": {"number": 1, "diameter": 6, "flute_length": 20},
            "bottom": -5, "stepdown": 2.5, "feed": 600, "spindle_rpm": 12000
        })
    }

    fn pocket_square() -> Value {
        json!({
            "polygon": [[0, 0], [40, 0], [40, 30], [0, 30]],
            "tool": {"number": 2, "diameter": 6, "flute_length": 20},
            "bottom": -4, "stepdown": 2, "feed": 800, "spindle_rpm": 15000
        })
    }

    fn holes() -> Value {
        json!({
            "points": [[10, 10], [30, 10]],
            "tool": {"number": 3, "diameter": 5, "flute_length": 30},
            "bottom": -12, "feed": 150, "spindle_rpm": 3000
        })
    }

    #[test]
    fn about_names_the_entries_and_posts() {
        let out = run("about", json!({})).unwrap();
        assert_eq!(out["name"], "FCam");
        assert!(out["posts"].as_array().unwrap().iter().any(|p| p == "linuxcnc"));
        assert_eq!(out["entries"], json!(ENTRIES));
    }

    #[test]
    fn a_square_contour_posts_for_linuxcnc_and_reads_back() {
        let out = run("contour", square()).unwrap();
        let gcode = out["gcode"].as_str().unwrap();
        assert!(gcode.contains("G43 H1"), "{gcode}");
        assert!(gcode.contains("S12000"), "{gcode}");
        // Outside a 40 × 30 square with a Ø6 tool: the tool centre runs 3 mm out.
        assert!(gcode.contains("X-3") || gcode.contains("Y-3"), "{gcode}");
        assert!(gcode.contains("Z-5"), "{gcode}");
        assert_eq!(out["readback"]["within"], true);
        assert!(out["seconds"].as_f64().unwrap() > 0.0);
    }

    #[test]
    fn the_same_contour_posts_for_another_control() {
        let mut p = square();
        p["post"] = json!("grbl");
        let gcode = gcode("contour", p);
        assert!(!gcode.contains("G43"), "grbl has no length offset: {gcode}");
    }

    #[test]
    fn a_pocket_stays_a_tool_radius_inside_its_walls() {
        let out = run("pocket", pocket_square()).unwrap();
        let gcode = out["gcode"].as_str().unwrap();
        assert!(gcode.contains("Z-4"), "{gcode}");
        let ends = feed_ends(gcode);
        assert!(!ends.is_empty(), "{gcode}");
        for (x, y) in ends {
            assert!(
                (3.0 - 1e-6..=37.0 + 1e-6).contains(&x) && (3.0 - 1e-6..=27.0 + 1e-6).contains(&y),
                "the tool came within its radius of a wall at {x} {y}"
            );
        }
        assert_eq!(out["readback"]["within"], true);
    }

    #[test]
    fn a_pocket_leaves_its_island_standing() {
        let mut p = pocket_square();
        p["holes"] = json!([[[15, 10], [25, 10], [25, 20], [15, 20]]]);
        let island = gcode("pocket", p);
        assert_ne!(island, gcode("pocket", pocket_square()));
        // Every cut stays a tool radius (3 mm) off the 15..25 × 10..20 island.
        for (x, y) in feed_ends(&island) {
            assert!(!(x > 12.0 + 1e-6 && x < 28.0 - 1e-6 && y > 7.0 + 1e-6 && y < 23.0 - 1e-6), "a cut ends on the island at {x} {y}");
        }
    }

    /// Where every feed move of a program ends, in X, Y and Z, modal values carried over.
    fn feed_points(gcode: &str) -> Vec<[f64; 3]> {
        let (mut at, mut feeding) = ([0.0; 3], false);
        let mut ends = Vec::new();
        for line in gcode.lines() {
            let line = line.split(['(', ';']).next().unwrap_or("");
            match word(line, 'G').map(|g| g as i64) {
                Some(0) => feeding = false,
                Some(1..=3) => feeding = true,
                _ => {}
            }
            let new = [word(line, 'X'), word(line, 'Y'), word(line, 'Z')];
            for (a, n) in at.iter_mut().zip(new) {
                *a = n.unwrap_or(*a);
            }
            if feeding && new.iter().any(Option::is_some) {
                ends.push(at);
            }
        }
        ends
    }

    #[test]
    fn roughing_leaves_floor_stock_and_the_finishing_pass_cuts_the_floor_then_the_walls_to_size() {
        // Roughing: 0.5 mm on the floor and 0.3 mm on the walls of the 40 × 30 pocket, 4 deep.
        let mut rough = pocket_square();
        rough["floor_stock"] = json!(0.5);
        rough["stock_to_leave"] = json!(0.3);
        let pts = feed_points(&gcode("pocket", rough.clone()));
        let lowest = pts.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
        assert!((lowest + 3.5).abs() < 1e-6, "the roughing stops 0.5 above Z -4: {lowest}");
        assert!(pts.iter().all(|p| p[0] >= 3.3 - 1e-6 && p[0] <= 36.7 + 1e-6), "0.3 mm stays on the walls");

        // Finishing: the floor at Z -4 in one level, then the walls in two passes (stepdown 2),
        // the tool's edge on the wall.
        let mut finish = pocket_square();
        finish["finish"] = json!(true);
        let out = run("pocket", finish.clone()).unwrap();
        let g = out["gcode"].as_str().unwrap();
        assert_eq!(out["readback"]["within"], true);
        assert!(g.contains("Pocket finish"), "{g}");
        let mut levels: Vec<f64> = feed_points(g).iter().map(|p| p[2]).filter(|z| *z < -1e-6).collect();
        levels.dedup();
        assert_eq!(levels, [-4.0, -2.0, -4.0], "{g}");
        let walls: Vec<[f64; 3]> = feed_points(g).into_iter().filter(|p| (p[2] + 2.0).abs() < 1e-6).collect();
        assert!(!walls.is_empty());
        let on_wall = |p: &[f64; 3]| [p[0] - 3.0, p[0] - 37.0, p[1] - 3.0, p[1] - 27.0].iter().any(|d| d.abs() < 1e-6);
        assert!(walls.iter().all(on_wall), "the wall pass runs a radius off the walls: {walls:?}");

        // With an island, the wall pass goes round it too.
        let mut island = finish.clone();
        island["holes"] = json!([[[15, 10], [25, 10], [25, 20], [15, 20]]]);
        let pts = feed_points(&gcode("pocket", island));
        assert!(pts.iter().any(|p| (p[2] + 2.0).abs() < 1e-6 && (p[0] - 12.0).abs() < 1e-6), "the island's wall at X 12");

        // A finishing pass takes no floor stock; a floor stock is less than the depth.
        let mut both = finish;
        both["floor_stock"] = json!(0.2);
        assert_eq!(run("pocket", both).unwrap_err().field, "floor_stock");
        rough["floor_stock"] = json!(4);
        assert_eq!(run("pocket", rough.clone()).unwrap_err().field, "floor_stock");
        rough["floor_stock"] = json!(-1);
        assert_eq!(run("pocket", rough).unwrap_err().field, "floor_stock");
        // A contour roughs to the floor stock and finishes as before, marked as the finish.
        let mut contour = square();
        contour["floor_stock"] = json!(1);
        assert!(gcode("contour", contour).contains("Z-4") && !gcode("contour", square()).contains("Z-4"));
        let mut contour = square();
        contour["finish"] = json!(true);
        assert!(gcode("contour", contour).contains("Contour finish"));
    }

    #[test]
    fn holes_are_drilled_move_by_move_or_as_canned_cycles() {
        // The LinuxCNC post writes holes move by move unless asked for canned cycles.
        let moves = gcode("drill", holes());
        assert!(!moves.contains("G81") && moves.matches("G1 Z-12").count() == 2, "{moves}");
        let mut p = holes();
        p["canned_cycles"] = json!(true);
        let one_feed = gcode("drill", p.clone());
        assert!(one_feed.contains("G81") && one_feed.contains("Z-12"), "{one_feed}");
        p["peck"] = json!(3);
        let pecked = gcode("drill", p);
        assert!(pecked.contains("G83") && pecked.contains("Q3"), "{pecked}");
    }

    #[test]
    fn a_rectangle_pocket_is_the_pocket_of_its_polygon() {
        let flat = run(
            "rect-pocket",
            json!({"length": 40, "width": 30, "depth": 4, "stepdown": 2, "tool_number": 2, "tool_diameter": 6, "feed": 800, "spindle_rpm": 15000}),
        )
        .unwrap();
        let lines: Vec<&str> = flat["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
        let mut p = pocket_square();
        p["name"] = json!("Rectangle pocket");
        assert_eq!(lines.join("\n") + "\n", gcode("pocket", p));
    }

    #[test]
    fn a_rectangle_contour_runs_outside_by_default() {
        let out = run("rect-contour", json!({"x": 10, "y": 5, "length": 20, "width": 10, "depth": 3, "tool_diameter": 4})).unwrap();
        let gcode: Vec<&str> = out["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
        let ends = feed_ends(&gcode.join("\n"));
        let min_x = ends.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
        assert!((min_x - 8.0).abs() < 1e-6, "outside a rectangle from x 10 with a Ø4 tool: {min_x}");
        assert!(gcode.contains(&"G1 Z-3"), "one pass to the full depth: {gcode:?}");
    }

    #[test]
    fn a_grouped_rectangle_takes_either_kind() {
        let params =
            json!({"length": 40, "width": 30, "depth": 4, "stepdown": 2, "tool_number": 2, "tool_diameter": 6, "feed": 800, "spindle_rpm": 15000});
        // Without `kind` it is a contour, exactly the program `rect-contour` posts.
        assert_eq!(lines(&run("rect", params.clone()).unwrap()), lines(&run("rect-contour", params.clone()).unwrap()));
        let mut pocket = params.clone();
        pocket["kind"] = json!("pocket");
        assert_eq!(lines(&run("rect", pocket).unwrap()), lines(&run("rect-pocket", params).unwrap()));
        // The grouped entry is what the menu lists; the old names stay callable but unlisted.
        assert!(ENTRIES.contains(&"rect") && !ENTRIES.contains(&"rect-contour") && !ENTRIES.contains(&"rect-pocket"));
        assert!(execute("rect-contour", &json!({"length": 4, "width": 3, "depth": 1, "tool_diameter": 2}).to_string()).is_ok());
    }

    #[test]
    fn a_grouped_rectangle_ignores_the_other_kinds_field() {
        // The dialog sends the defaults of both kinds: `side` for a contour, `stepover` for a
        // pocket. The kind that is not asked for ignores its field instead of refusing it.
        let mut pocket = json!({"length": 40, "width": 30, "depth": 4, "tool_diameter": 6, "kind": "pocket", "side": "outside"});
        assert_eq!(run("rect", pocket.clone()).unwrap()["readback"]["within"], true);
        pocket["stepover"] = json!(2);
        assert_eq!(run("rect", pocket).unwrap()["readback"]["within"], true);
        let mut contour = json!({"length": 40, "width": 30, "depth": 4, "tool_diameter": 6, "stepover": 2});
        assert_eq!(run("rect", contour.clone()).unwrap()["readback"]["within"], true);
        contour["side"] = json!("inside");
        assert_eq!(run("rect", contour).unwrap()["readback"]["within"], true);
        // The old one-per-operation names still refuse the other kind's field, as they always did.
        assert_eq!(
            run("rect-contour", json!({"length": 4, "width": 3, "depth": 1, "tool_diameter": 2, "stepover": 7})).unwrap_err().field,
            "stepover"
        );
        assert_eq!(
            run("rect-pocket", json!({"length": 4, "width": 3, "depth": 1, "tool_diameter": 2, "side": "outside"})).unwrap_err().field,
            "side"
        );
    }

    #[test]
    fn a_hole_pattern_drills_every_grid_point() {
        let out = run(
            "hole-pattern",
            json!({"x": 5, "y": 5, "columns": 3, "rows": 2, "spacing_x": 10, "spacing_y": 20, "depth": 8, "peck": 0, "tool_diameter": 4}),
        )
        .unwrap();
        let gcode = out["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect::<Vec<_>>().join("\n");
        assert_eq!(gcode.matches("G1 Z-8").count(), 6, "{gcode}");
        // Rows from y 5 to 25, columns from x 5 to 25; Y carries over between holes of a row.
        assert!(
            gcode.contains("X5 Y25")
                && gcode.contains(
                    "X25
"
                ),
            "{gcode}"
        );
        let one = |p: Value| run("hole-pattern", p).unwrap_err().field;
        assert_eq!(one(json!({"columns": 2, "depth": 8, "tool_diameter": 4})), "spacing_x");
        assert_eq!(one(json!({"columns": 0, "depth": 8, "tool_diameter": 4})), "columns");
        assert_eq!(one(json!({"depth": 0, "tool_diameter": 4})), "depth");
        assert_eq!(one(json!({"depth": 8, "tool_diameter": 4, "length": 3})), "params");
    }

    /// FCam 0.46.0: the dialog has no typed grid, so its Run without picked points or circles is
    /// refused on the pick field instead of drilling one hole at the zero. A script that sends no
    /// `geometry` still drills its own grid or single hole.
    #[test]
    fn a_hole_pattern_from_the_dialog_needs_picked_points() {
        for nothing in [json!([]), Value::Null] {
            let e = run("hole-pattern", json!({"geometry": nothing, "depth": 8, "tool_diameter": 4})).unwrap_err();
            assert_eq!(e.field, "geometry", "{}", e.reason);
            assert!(e.reason.contains("Skizzenpunkte"), "{}", e.reason);
        }
        let out = run("hole-pattern", json!({"depth": 8, "tool_diameter": 4})).unwrap();
        assert!(out["gcode"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("Z-8")), "{out}");
    }

    #[test]
    fn a_hole_pattern_drills_at_picked_positions_less_the_work_zero() {
        // Model (30, 10) and (5, 5) with the work zero at model (10, 0): work X20 Y10 and X-5 Y5.
        let p = json!({"at": "30, 10; 5, 5", "zero_x": 10, "depth": 8, "tool_diameter": 4});
        let gcode = run("hole-pattern", p).unwrap()["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_owned()).collect::<Vec<_>>();
        let gcode = gcode.join(
            "
",
        );
        assert_eq!(gcode.matches("G1 Z-8").count(), 2, "{gcode}");
        assert!(gcode.contains("X20 Y10") && gcode.contains("X-5 Y5"), "{gcode}");
        // Positions and a grid together are refused; positions need no spacing.
        let p = json!({"at": "30, 10", "columns": 2, "spacing_x": 5, "depth": 8, "tool_diameter": 4});
        assert_eq!(run("hole-pattern", p).unwrap_err().field, "at");
    }

    #[test]
    fn the_manifest_names_every_entry_and_fits_the_hosts_limits() {
        const MANIFEST: &str = include_str!("../../../plugin/plugin.json");
        // SolidCraft refuses a plugin.json over its cap (64 KiB from 0.45, 128 KiB from 0.59), and
        // entry names other than lowercase letters, digits and inner hyphens.
        assert!(MANIFEST.len() <= MANIFEST_CAP, "plugin.json is {} bytes", MANIFEST.len());
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        // The app (0.48.1; not its `plugin check`) refuses a description over 240 printable characters.
        let description = manifest["description"].as_str().unwrap();
        assert!(description.chars().count() <= 240, "the description has {} characters", description.chars().count());
        let names: Vec<&str> = manifest["runtime"]["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert_eq!(names, ENTRIES);
        // `dialog::edits` knows each entry's effect without reading the manifest.
        for entry in manifest["runtime"]["entries"].as_array().unwrap() {
            let name = entry["name"].as_str().unwrap();
            assert_eq!(dialog::edits(name), entry["effect"] == "edit", "{name}: effect");
        }
        assert!(!dialog::edits("rect-contour"), "no entry of the manifest");
        for name in ENTRIES {
            let ok =
                name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-') && !name.starts_with('-') && !name.ends_with('-');
            assert!(ok, "`{name}` is not a valid entry name");
        }
        assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn the_plugin_id_fcam_names_its_data_by_is_the_manifests() {
        let manifest: Value = serde_json::from_str(include_str!("../../../plugin/plugin.json")).unwrap();
        assert_eq!(manifest["id"], PLUGIN_ID);
    }

    /// The largest plugin.json SolidCraft takes: 128 KiB since 0.59 (upstream #28774), which
    /// FCam needs since 0.55.0; 64 KiB from 0.45 to 0.58.
    const MANIFEST_CAP: usize = 128 * 1024;

    #[test]
    fn the_manifest_leaves_room_for_the_next_entries() {
        const MANIFEST: &str = include_str!("../../../plugin/plugin.json");
        // FCam needs SolidCraft 0.45 (plugin data), which takes a plugin.json of up to 64 KiB
        // (upstream #18682, checked with the 0.45.0-rc.4 CLI; 0.44 refused over 16 KiB). A
        // quarter stayed free for the next entries (the panels' layouts are files of their own
        // since FCam 0.49.2). FCam has the host's 32 entries since 0.48.0, so what is left only
        // has to hold new fields: 14 KiB since the stock's margin per side (FCam 0.49.7), 13 KiB
        // since facing picked faces and the dog bone (FCam 0.50.0), 11 KiB since every milling
        // entry has „Start bei“ and „Ende bei“ (FCam 0.54.0). SolidCraft 0.59 doubled the cap
        // to 128 KiB (FCam 0.55.0): a quarter of it stays free.
        let free = MANIFEST_CAP - MANIFEST.len();
        assert!(free >= 32 * 1024, "plugin.json leaves only {free} bytes free");
    }

    /// The app's plugin dialog draws a number, a whole number, a checkbox, a choice or a text per
    /// property, with only these keywords; an entry with anything else can only run from the CLI.
    #[test]
    fn the_plugin_dialog_can_draw_every_entry() {
        const MANIFEST: &str = include_str!("../../../plugin/plugin.json");
        // `x-solidcraft-section`: a heading above the field (SolidCraft 0.50).
        // `x-solidcraft-enabled-when`: greyed, but kept and sent (SolidCraft 0.53).
        // `x-solidcraft-section-open`: a folding section starts closed (SolidCraft 0.65, #27079).
        const NOTES: &[&str] = &[
            "type",
            "title",
            "description",
            "default",
            "unit",
            "x-solidcraft-visible-when",
            "x-solidcraft-enabled-when",
            "x-solidcraft-section",
            "x-solidcraft-section-open",
        ];
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        for entry in manifest["runtime"]["entries"].as_array().unwrap() {
            let name = entry["name"].as_str().unwrap();
            // A dialog hook (SolidCraft 0.46, `dialog@0.1`) only on an entry FCam's hook answers.
            if entry.get("dialog_hook").is_some() {
                assert!(
                    entry["dialog_hook"] == true && (matches!(name, "tool" | "setup" | "machine") || OPERATION_ENTRIES.contains(&name)),
                    "{name}: dialog_hook"
                );
                assert!(manifest["capabilities"].as_array().unwrap().contains(&json!("dialog@0.1")), "{name}: dialog_hook needs dialog@0.1");
            }
            // Without a schema the host gives the entry an empty one.
            let Some(schema) = entry.get("input_schema").and_then(Value::as_object) else { continue };
            assert!(
                schema.keys().all(|k| [
                    "title",
                    "description",
                    "type",
                    "additionalProperties",
                    "properties",
                    "required",
                    "x-solidcraft-icon",
                    "x-solidcraft-field-order",
                    "x-solidcraft-sections",
                    "x-solidcraft-preview",
                    "x-solidcraft-submit-label",
                    "x-solidcraft-dialog"
                ]
                .contains(&k.as_str())),
                "{name}: {schema:?}"
            );
            // The Run button's own words (SolidCraft 0.62, #30416): one line of 1 to 60 characters.
            if let Some(label) = schema.get("x-solidcraft-submit-label") {
                let label = label.as_str().unwrap_or_default();
                assert!((1..=60).contains(&label.chars().count()) && !label.contains('\n'), "{name}: submit label `{label}`");
            }
            // A button that runs without a dialog (SolidCraft 0.62, #30769): only `false`, only on
            // an entry without fields and hook, where it changes something.
            if let Some(dialog) = schema.get("x-solidcraft-dialog") {
                assert_eq!(dialog, &json!(false), "{name}");
                assert!(schema["properties"].as_object().unwrap().is_empty() && entry.get("dialog_hook").is_none(), "{name}: x-solidcraft-dialog");
                assert!(entry.get("slots").is_some(), "{name}: x-solidcraft-dialog on an entry without a button");
            }
            // Off the ribbon and the Plugins menu (SolidCraft 0.62, #30327): only `false`, never
            // with a place of its own.
            if let Some(host_ui) = entry.get("host_ui") {
                assert_eq!(host_ui, &json!(false), "{name}");
                assert!(entry.get("slots").is_none(), "{name}: host_ui false with slots");
            }
            // SolidCraft 0.54 titles the dialog, grouped menus and workspace buttons with the
            // schema's title and shows its description above the fields (the plugin's own
            // description no longer). A command with a menu place has both; the title is its menu
            // name, so 0.53, which reads the menu name, shows the same.
            if let Some(menu) = entry["slots"].as_array().into_iter().flatten().find(|s| s["kind"] == "menu") {
                assert_eq!(schema.get("title"), Some(&menu["name"]), "{name}: title");
                let text = schema.get("description").and_then(Value::as_str).unwrap_or_default();
                assert!(!text.is_empty() && text.chars().count() <= 160 && text.ends_with('.'), "{name}: description `{text}`");
            }
            // No preview box (SolidCraft 0.55, FCam 0.51.0): `false` is the only valid value, and
            // only `machine` sets it. It changes nothing in the design, only the machine list in
            // the `cam` folder, which a preview cannot read. `tool` and `job` also change the
            // design's job, so their preview stays.
            if let Some(preview) = schema.get("x-solidcraft-preview") {
                assert_eq!(preview, &json!(false), "{name}");
            }
            assert_eq!(schema.contains_key("x-solidcraft-preview"), name == "machine", "{name}: preview box");
            // Folding sections (SolidCraft 0.50): the only style there is.
            if let Some(style) = schema.get("x-solidcraft-sections") {
                assert_eq!(style, "collapsible", "{name}");
            }
            // The dialog shows the fields in the order plugin.json gives them (SolidCraft 0.49.1;
            // without it: required first, then alphabetical), and the first selection field in that
            // order takes the current pick, so `geometry` stands before `depth_at`.
            let fields = schema["properties"].as_object().unwrap();
            if !fields.is_empty() {
                assert_eq!(schema.get("x-solidcraft-field-order"), Some(&json!("declared")), "{name}: field order");
                // serde_json's map sorts its keys: read the order from the entry's own line.
                let line = MANIFEST.lines().find(|l| l.trim_start().starts_with(&format!("{{\"name\":\"{name}\""))).unwrap();
                let at = |k: &str| line.find(&format!("\"{k}\":{{\"type\""));
                if let (Some(g), Some(d)) = (at(selection::PICKS), at(selection::DEPTH_AT)) {
                    assert!(g < d, "{name}: `{}` before `{}`", selection::PICKS, selection::DEPTH_AT);
                }
            }
            // Other fields pass to FCam, which refuses an unknown one by name: scripts give `body`,
            // `edges` or `sketch` without a pick, an edited operation's form sends them back, and
            // `replace` says which operation it replaces. SolidCraft 0.46 checks a schema with
            // conditions strictly unless it says so.
            assert_eq!(schema.get("additionalProperties"), Some(&json!(true)), "{name}: additionalProperties");
            // The command's icon (SolidCraft 0.44): a plain relative path to an SVG the package
            // ships (`scripts/package.ps1` packs `plugin/icons`).
            if let Some(icon) = schema.get("x-solidcraft-icon") {
                let icon = icon.as_str().unwrap();
                let plain =
                    icon.split('/').all(|p| !p.is_empty() && p != ".." && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)));
                assert!(plain && icon.starts_with("icons/") && icon.ends_with(".svg"), "{name}: icon `{icon}`");
                let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin").join(icon);
                let svg = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{name}: {}: {e}", file.display()));
                assert!(svg.len() <= 64 * 1024 && svg.contains("viewBox=\"0 0 64 64\""), "{name}: {icon}");
            }
            // A shared field (`$ref` into the manifest's `$defs`) as the app inlines it on loading.
            let properties: serde_json::Map<String, Value> = schema["properties"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, p)| {
                    let Some(r) = p.get("$ref").and_then(Value::as_str) else { return (key.clone(), p.clone()) };
                    let def = r.strip_prefix("#/$defs/").and_then(|d| manifest["$defs"].get(d)).unwrap_or_else(|| panic!("{name}.{key}: `{r}`"));
                    let mut field = def.as_object().unwrap().clone();
                    field.extend(p.as_object().unwrap().iter().filter(|(k, _)| k.as_str() != "$ref").map(|(k, v)| (k.clone(), v.clone())));
                    (key.clone(), Value::Object(field))
                })
                .collect();
            let properties = &properties;
            for required in schema.get("required").and_then(Value::as_array).into_iter().flatten() {
                assert!(properties.contains_key(required.as_str().unwrap()), "{name}: {required} is required but no field");
            }
            for (key, p) in properties {
                let kind = p["type"].as_str().unwrap_or_default();
                let allowed: &[&str] = match (kind, p.get("enum").is_some()) {
                    ("number", false) => &["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum"],
                    ("integer", false) => &["minimum", "maximum"],
                    ("boolean", false) => &[],
                    // A bare `enum` shows its English values; FCam 0.49.3 titles every choice in German.
                    ("string", true) => panic!("{name}.{key}: a choice needs `oneOf` with a title per value"),
                    // A choice with shown titles (SolidCraft 0.45): each option a value and a title.
                    ("string", false) if p.get("oneOf").is_some() => {
                        for option in p["oneOf"].as_array().unwrap() {
                            let keys: Vec<&str> = option.as_object().unwrap().keys().map(String::as_str).collect();
                            assert!(option["const"].is_string() && option["title"].is_string(), "{name}.{key}: {option}");
                            assert!(keys.iter().all(|k| ["const", "title", "description"].contains(k)), "{name}.{key}: {option}");
                        }
                        &["oneOf"]
                    }
                    // Choices the dialog hook lists, with titles (SolidCraft 0.61, #30332): only the
                    // tool dropdown, which FCam's hook answers.
                    ("string", false) if p.get("x-solidcraft-choices").is_some() => {
                        assert_eq!((key.as_str(), &p["x-solidcraft-choices"]), (toolchoice::FIELD, &json!("hook")), "{name}.{key}");
                        assert!(entry.get("dialog_hook").is_some(), "{name}.{key}: the hook lists the choices");
                        &["x-solidcraft-choices"]
                    }
                    ("string", false) => &["minLength", "maxLength"],
                    // A selection field (SolidCraft 0.44): version 1, categories the app knows.
                    ("array", false) => {
                        let pick = &p["x-solidcraft-selection"];
                        assert_eq!(pick["version"], 1, "{name}.{key}");
                        for c in pick["accept"].as_array().unwrap() {
                            let known = ["profile", "edge", "face", "body", "sketch_point", "sketch_curve"];
                            assert!(known.contains(&c.as_str().unwrap()), "{name}.{key}: {c}");
                        }
                        let fields = [
                            selection::PICKS,
                            selection::DEPTH_AT,
                            selection::TOP_AT,
                            selection::START_AT,
                            selection::ORIENTATION_FACE,
                            selection::X_AXIS_PICK,
                        ]
                        .into_iter()
                        .chain(selection::ZERO_AXIS_PICKS)
                        .collect::<Vec<_>>();
                        assert!(fields.contains(&key.as_str()), "{name}: the selection fields are {fields:?}");
                        // Only `setup` resolves the face that sets its orientation.
                        if key == selection::ORIENTATION_FACE || key == selection::X_AXIS_PICK || selection::ZERO_AXIS_PICKS.contains(&key.as_str()) {
                            assert_eq!(name, "setup", "`{key}` is the setup entry's");
                        }
                        // Only the `sketch` entry resolves the top and the start.
                        if key == selection::TOP_AT || key == selection::START_AT {
                            assert!(TOP_PICK_ENTRIES.contains(&name), "{name}: `{key}` is the sketch entry's");
                        }
                        &["minItems", "maxItems", "x-solidcraft-selection"]
                    }
                    _ => panic!("{name}.{key}: the dialog draws no {kind} field"),
                };
                for k in p.as_object().unwrap().keys() {
                    assert!(NOTES.contains(&k.as_str()) || allowed.contains(&k.as_str()), "{name}.{key}: the dialog can't check `{k}`");
                }
                // A section that starts closed (SolidCraft 0.65): the host refuses the manifest
                // unless the value is a boolean, the field opens a named section, and the dialog
                // folds. Only `false` says anything; open is the default.
                if let Some(open) = p.get("x-solidcraft-section-open") {
                    assert_eq!(open, &json!(false), "{name}.{key}: x-solidcraft-section-open");
                    let head = p.get("x-solidcraft-section").and_then(Value::as_str).unwrap_or_default();
                    assert!(!head.trim().is_empty(), "{name}.{key}: x-solidcraft-section-open without a heading");
                    assert_eq!(schema.get("x-solidcraft-sections"), Some(&json!("collapsible")), "{name}.{key}: folds in a dialog that doesn't");
                }
                // A shown-when condition (SolidCraft 0.46) names another field of this entry that
                // is a choice, and only values it offers.
                for when in ["x-solidcraft-visible-when", "x-solidcraft-enabled-when"] {
                    if let Some(condition) = p.get(when) {
                        check_condition(name, key, condition, properties);
                    }
                }
            }
        }
    }

    /// A condition never hides a field the chosen kind needs: the fields each kind reads, by the
    /// entries' code, against the manifest's conditions.
    #[test]
    fn the_shown_fields_are_the_ones_each_kind_reads() {
        let manifest: Value = serde_json::from_str(include_str!("../../../plugin/plugin.json")).unwrap();
        let entry = |name: &str| manifest["runtime"]["entries"].as_array().unwrap().iter().find(|e| e["name"] == name).unwrap().clone();
        fn shown(c: Option<&Value>, values: &serde_json::Map<String, Value>) -> bool {
            let Some(c) = c else { return true };
            if let Some(inner) = c.get("not") {
                return !shown(Some(inner), values);
            }
            if let Some(list) = c.get("all") {
                return list.as_array().unwrap().iter().all(|inner| shown(Some(inner), values));
            }
            let v = values.get(c["field"].as_str().unwrap());
            match (c.get("eq"), c.get("in")) {
                (Some(want), _) => v == Some(want),
                (_, Some(list)) => v.is_some_and(|v| list.as_array().unwrap().contains(v)),
                _ => panic!("{c}"),
            }
        }
        let cases: &[(&str, Value, &[&str], &[&str])] = &[
            ("model-bore", json!({"kind": "helix"}), &["pitch", "climb", "stepdown"], &["thread_diameter", "left_hand"]),
            ("model-bore", json!({"kind": "thread"}), &["pitch", "thread_diameter", "left_hand"], &["climb", "stepdown"]),
            ("model-bore", json!({"kind": "tap"}), &["pitch", "thread_diameter"], &["climb", "stepdown", "left_hand"]),
            ("sketch-edge", json!({"kind": "chamfer", "end": "depth"}), &["width", "tip_offset", "side"], &["depth", "depth_at", "max_width"]),
            ("sketch-edge", json!({"kind": "engrave", "end": "depth"}), &["depth", "max_width"], &["width", "tip_offset", "side", "depth_at"]),
            ("sketch-edge", json!({"kind": "engrave", "end": "pick"}), &["depth_at"], &["depth"]),
            ("sketch", json!({"kind": "pocket", "end": "depth"}), &["stepover", "depth"], &["side", "tabs", "lead_radius", "depth_at"]),
            ("sketch", json!({"end": "pick"}), &["side", "tabs", "lead_radius", "depth_at"], &["stepover", "depth"]),
            // „Start bei“ and „Ende bei“ (FCam 0.54): each choice shows the fields it reads.
            ("sketch", json!({"start": "stock"}), &["start_offset"], &["top", "top_at"]),
            ("sketch-slot", json!({"start": "value", "end": "face"}), &["top"], &["start_offset", "top_at", "depth", "depth_at"]),
            ("model-face", json!({"start": "pick", "end": "depth"}), &["top_at", "depth"], &["start_offset", "top", "depth_at"]),
            ("model-face", json!({"start": "body", "end": "face"}), &["start_offset"], &["top", "top_at", "depth", "depth_at"]),
            ("tool", json!({"kind": "tap"}), &["pitch", "diameter"], &["tip_angle", "tip_diameter", "corner_radius"]),
            ("tool", json!({"kind": "bull_nose"}), &["corner_radius", "diameter"], &["tip_angle", "pitch"]),
            ("setup", json!({}), &["stock_min_x", "stock_diameter", "stock_body", "zero_x", "box_x"], &[]),
            (
                "setup",
                json!({"stock_kind": "round", "zero": "model_box"}),
                &["stock_diameter", "box_x"],
                &["stock_min_x", "zero_x", "stock_inner_diameter"],
            ),
            ("job", json!({"kind": "edit"}), &["number"], &["to", "name", "file"]),
        ];
        for (name, values, visible, hidden) in cases {
            let e = entry(name);
            // A shared field's condition is in the manifest's `$defs`.
            let props: serde_json::Map<String, Value> = e["input_schema"]["properties"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, p)| {
                    let r = p.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/$defs/"));
                    (k.clone(), r.map_or_else(|| p.clone(), |d| manifest["$defs"][d].clone()))
                })
                .collect();
            let values = values.as_object().unwrap();
            for f in *visible {
                assert!(shown(props[*f].get("x-solidcraft-visible-when"), values), "{name} {values:?}: `{f}` is hidden");
            }
            for f in *hidden {
                assert!(!shown(props[*f].get("x-solidcraft-visible-when"), values), "{name} {values:?}: `{f}` is shown");
            }
        }
    }

    fn check_condition(name: &str, key: &str, c: &Value, properties: &serde_json::Map<String, Value>) {
        if let Some(inner) = c.get("not") {
            return check_condition(name, key, inner, properties);
        }
        for group in ["all", "any"] {
            if let Some(list) = c.get(group) {
                for inner in list.as_array().unwrap() {
                    check_condition(name, key, inner, properties);
                }
                return;
            }
        }
        let field = c["field"].as_str().unwrap_or_else(|| panic!("{name}.{key}: condition {c}"));
        assert_ne!(field, key, "{name}.{key}: a field can't depend on itself");
        let choices: Vec<Value> = properties
            .get(field)
            .and_then(|f| {
                if f["type"] == "boolean" {
                    // A switch steers too (the stock's "Zugabe je Seite", FCam 0.49.7).
                    return Some(vec![Value::Bool(true), Value::Bool(false)]);
                }
                if f["x-solidcraft-choices"] == "hook" {
                    // The tool dropdown: the hook's fixed choices besides the tool numbers.
                    return Some(vec![json!(toolchoice::AUTO), json!(toolchoice::OTHER)]);
                }
                f["enum"].as_array().cloned().or_else(|| f["oneOf"].as_array().map(|options| options.iter().map(|o| o["const"].clone()).collect()))
            })
            .unwrap_or_else(|| panic!("{name}.{key}: `{field}` is no choice"));
        let values: Vec<&Value> = match (c.get("eq"), c.get("in")) {
            (Some(v), None) => vec![v],
            (None, Some(list)) => list.as_array().unwrap().iter().collect(),
            _ => panic!("{name}.{key}: condition {c}"),
        };
        assert!(values.iter().all(|v| choices.contains(v)), "{name}.{key}: {c} names a value `{field}` does not offer");
        // A field shown by a condition must not itself steer one (no chains to reason about).
        assert!(properties[field].get("x-solidcraft-visible-when").is_none(), "{name}.{key}: `{field}` is itself conditional");
    }

    /// A job fills an operation's setup and tool fields from `entry_keys`; an entry that parses
    /// its own fields must take every one of them (model-holes and model-face refused
    /// `tool_diameter` and `flute_length` in a job up to 0.11.1).
    #[test]
    fn every_entry_that_parses_its_own_fields_takes_each_field_a_job_fills_in() {
        fn sample(key: &str) -> Value {
            match key {
                "body" => json!("Body1"),
                "post" => json!("linuxcnc"),
                "at" => json!("1, 2"),
                "kind" => json!("helix"),
                "strategy" => json!("one-way"),
                "direction" => json!("angle"),
                "canned_cycles" | "coolant" | "climb" | "left_hand" | "finish_edges" | "bottom_plane" | "depth_from_top" => json!(true),
                "faces" => json!(["F1:top"]),
                "stock_area" => json!([0.0, 0.0, 10.0, 10.0]),
                "tool_number" => json!(1),
                _ => json!(1.0),
            }
        }
        let all = |entry: &str| Value::Object(entry_keys(entry).iter().map(|k| ((*k).to_owned(), sample(k))).collect());
        for entry in OWN_KEY_ENTRIES {
            let fields = all(entry);
            let parsed = match *entry {
                "model-holes" => serde_json::from_value::<model::HolesInput>(fields).map(drop),
                "model-face" => serde_json::from_value::<face::FaceInput>(fields).map(drop),
                "model-bore" => serde_json::from_value::<bore::BoreInput>(fields).map(drop),
                other => panic!("no input type for {other}"),
            };
            assert!(parsed.is_ok(), "{entry}: {parsed:?}");
        }
        // The other operation entries check their fields against the same list.
        for entry in OPERATION_ENTRIES.iter().filter(|e| !OWN_KEY_ENTRIES.contains(e)) {
            let keys = entry_keys(entry);
            assert!(FLAT_KEYS.iter().all(|k| keys.contains(k)), "{entry}");
        }
    }

    #[test]
    fn the_sketch_entry_takes_model_edges_only_without_a_sketch() {
        let (p, model) = sketch_route(json!({"sketch": "", "body": "Body1", "edges": "3, 7", "depth": 2}));
        assert!(model);
        assert!(p.get("sketch").is_none());
        let (p, model) = sketch_route(json!({"sketch": "Sketch1", "body": "", "edges": "", "face": "", "depth": 2}));
        assert!(!model);
        assert!(p.get("body").is_none() && p.get("edges").is_none() && p.get("face").is_none());
        // A sketch and edges together: the sketch wins and its way refuses the edges by name.
        let (p, model) = sketch_route(json!({"sketch": "Sketch1", "edges": "3", "depth": 2, "tool_diameter": 6}));
        assert!(!model);
        assert_eq!(p["edges"], "3");
        assert_eq!(flat_input::<Value>(p, model::SKETCH_KEYS).unwrap_err().reason, "unknown field `edges`");
    }

    #[test]
    fn bad_input_is_refused_with_its_field() {
        let mut p = square();
        p["polygon"] = json!([[0, 0], [1, 0]]);
        assert_eq!(run("contour", p).unwrap_err().field, "polygon");
        let mut p = square();
        p["post"] = json!("nope");
        assert_eq!(run("contour", p).unwrap_err().field, "post");
        let mut p = square();
        p["spare"] = json!(1);
        assert_eq!(run("contour", p).unwrap_err().field, "params");
        let mut p = square();
        p["tool"]["diameter"] = json!(-6);
        assert_eq!(run("contour", p).unwrap_err().field, "params");
        assert_eq!(run("engrave", json!({})).unwrap_err().field, "entry");
        assert_eq!(execute("about", "not json").unwrap_err().field, "params");
        let mut p = pocket_square();
        p["holes"] = json!([[[1, 1], [2, 1]]]);
        assert_eq!(run("pocket", p).unwrap_err().field, "holes");
        let mut p = pocket_square();
        p["stepover"] = json!(7);
        assert_eq!(run("pocket", p).unwrap_err().field, "params");
        let mut p = holes();
        p["tool"]["kind"] = json!("flat_endmill");
        assert_eq!(run("drill", p).unwrap_err().field, "params");
        let mut p = holes();
        p["points"] = json!([]);
        assert_eq!(run("drill", p).unwrap_err().field, "params");
    }

    /// A host with one granted folder, recording what is written to it.
    #[derive(Default)]
    struct Folder {
        written: Vec<(String, String, String)>,
    }

    impl Host for Folder {
        fn run(&mut self, command: &str, _: Value) -> Result<Value, EntryError> {
            Err(EntryError::host(command, "no design in this test"))
        }

        fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
            self.written.push((grant.into(), path.into(), String::from_utf8(data.to_vec()).unwrap()));
            Ok(())
        }
    }

    fn pocket_params(file: Value) -> String {
        let mut p = json!({"length": 40, "width": 30, "depth": 4, "stepdown": 2, "tool_diameter": 6});
        p["file"] = file;
        p.to_string()
    }

    #[test]
    fn a_file_name_writes_the_shown_program_to_the_granted_folder() {
        let mut folder = Folder::default();
        let shown: Value = serde_json::from_str(&execute_with(&mut folder, "rect-pocket", &pocket_params(json!("Deckel 2"))).unwrap()).unwrap();
        assert_eq!(shown["file"], "Deckel 2.ngc", "a name without an ending gets .ngc");
        let [(grant, path, text)] = &folder.written[..] else { panic!("one file, got {:?}", folder.written) };
        assert_eq!((grant.as_str(), path.as_str()), ("cam", "Deckel 2.ngc"));
        let lines: Vec<&str> = shown["gcode"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
        assert_eq!(text.lines().collect::<Vec<_>>(), lines, "the file holds exactly the program the dialog shows");
        assert!(text.ends_with('\n') && text.contains("M30"));

        execute_with(&mut folder, "rect-pocket", &pocket_params(json!("teil.TAP"))).unwrap();
        assert_eq!(folder.written[1].1, "teil.TAP", "a program ending is kept as typed");
    }

    #[test]
    fn no_file_name_writes_nothing() {
        let mut folder = Folder::default();
        for file in [Value::Null, json!(""), json!("   ")] {
            let shown: Value = serde_json::from_str(&execute_with(&mut folder, "rect-pocket", &pocket_params(file)).unwrap()).unwrap();
            assert!(shown.get("file").is_none());
        }
        assert!(folder.written.is_empty());
    }

    #[test]
    fn a_file_name_must_be_one_plain_program_name() {
        for bad in [
            json!("../x.ngc"),
            json!("sub/x.ngc"),
            json!("c:x.ngc"),
            json!(".ngc"),
            json!("x.exe"),
            json!("NUL.ngc"),
            json!("aux"),
            json!(3),
            json!("x".repeat(97)),
        ] {
            let mut folder = Folder::default();
            let e = execute_with(&mut folder, "rect-pocket", &pocket_params(bad.clone())).unwrap_err();
            assert_eq!((e.field.as_str(), e.command.as_deref()), ("file", None), "{bad}: {}", e.reason);
            assert!(folder.written.is_empty(), "{bad}");
        }
        let e = execute_with(&mut Folder::default(), "about", &json!({"file": "about.ngc"}).to_string()).unwrap_err();
        assert_eq!(e.field, "file");
    }

    #[test]
    fn a_host_without_the_folder_fails_the_entry_as_a_file_write() {
        let e = execute("rect-pocket", &pocket_params(json!("teil.ngc"))).unwrap_err();
        assert_eq!(e.command.as_deref(), Some("files.write-file"));
    }

    #[test]
    fn a_plan_posts_to_the_same_program_as_its_entry_with_its_own_fields() {
        let params = json!({"polygon": [[0, 0], [40, 0], [40, 30], [0, 30]], "tool": {"number": 1, "diameter": 6, "flute_length": 20}, "bottom": -5, "stepdown": 2.5, "feed": 600, "spindle_rpm": 12000});
        let entry = run("contour", params.clone()).unwrap();
        let mut planned = contour_plan(serde_json::from_value(params).unwrap()).unwrap();
        planned.extra.insert("profiles".into(), json!([0]));
        let posted = post_planned(planned).unwrap();
        let lines: Vec<&str> = entry["gcode"].as_str().unwrap().lines().collect();
        assert_eq!(posted["gcode"], json!(lines));
        assert_eq!(posted["profiles"], json!([0]));
        assert_eq!(posted["seconds"], entry["seconds"]);
    }
}
