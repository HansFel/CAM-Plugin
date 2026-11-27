//! FCam as a SolidCraft command plugin.
//!
//! The entries are plain functions from JSON to JSON ([`execute`]), so they are tested natively.
//! On `wasm32` the same functions are exported through the `craft:plugin@0.2.0` world
//! `command-plugin` (`wit/plugin.wit`, taken unchanged from SolidCraft 0.50.0), for the app's
//! plugin host to call.
//!
//! `about` and `contour` read only their parameters. `contour-from-face` reads the face picked in
//! the viewport (a selection field) through the host's read-only commands `model.faces` and
//! `model.edges` ([`Host`]; the manifest lists them in `runtime.commands`), see [`face`]. It is an
//! `edit` entry because it may save the program (`file`) into the folder the user granted as
//! [`PROGRAMS`]: the host refuses `files.write-file` to a `read` entry. It changes no model.

pub mod face;

use fcam_core::{
    CamError, ContourParams, Cut, Feeds, Heights, Operation, Post, Program, Side, TimeModel, Tool, ToolKind, contour, emit, estimate, readback,
    verify,
};
use serde::Deserialize;
use serde_json::{Value, json};
use solidcore_record::{Loop2, Region2, Vec2};

/// The entries this plugin exports, as its manifest names them.
pub const ENTRIES: &[&str] = &["about", "contour", "contour-from-face"];
/// The host commands an entry may call, as the manifest's `runtime.commands` lists them.
pub const HOST_COMMANDS: &[&str] = &["model.faces", "model.edges"];
/// Most points of one polygon, and most regions in one call.
const MAX_POINTS: usize = 100_000;
const MAX_REGIONS: usize = 1_000;
/// Chord error allowed on spline boundaries (mm).
const TOLERANCE: f64 = 0.01;

/// The folder FCam writes its programs to: the manifest asks for it in `runtime.permissions.files`
/// (write only), and the user picks the folder when installing.
pub const PROGRAMS: &str = "programs";

/// A refused call: the input field at fault, why, and what kind of refusal it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryError {
    pub field: String,
    pub reason: String,
    pub kind: ErrorKind,
}

/// How the host is told about an [`EntryError`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// `invalid-input`: the input is broken.
    Invalid,
    /// `unsupported`: the input is sound but FCam does not machine it (a face that does not look
    /// up, an edge that is no line or arc).
    Unsupported,
    /// `permission-denied`: the host refused a call, such as a write to a folder not granted.
    Denied,
}

fn refuse(field: &str, reason: impl Into<String>) -> EntryError {
    EntryError { field: field.into(), reason: reason.into(), kind: ErrorKind::Invalid }
}

fn unsupported(field: &str, reason: impl Into<String>) -> EntryError {
    EntryError { kind: ErrorKind::Unsupported, ..refuse(field, reason) }
}

/// How loud a [`Host::log`] line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
}

impl From<CamError> for EntryError {
    fn from(e: CamError) -> Self {
        let field = if matches!(e, CamError::Invalid(_)) { "params" } else { "toolpath" };
        refuse(field, e.to_string())
    }
}

/// The app's command surface, as the plugin sees it: `commands.run` on `wasm32`, a stand-in in
/// tests.
pub trait Host {
    /// Runs the app command `command` with `args` and returns its reply.
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError>;
    /// Writes `data` to `path` in the folder granted as `grant` (`files.write-file`). The host
    /// stages it and replaces the file only when the run succeeds; only an `edit` entry may write.
    fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError>;
    /// A line for the app's Messages window (and the CLI's stderr).
    fn log(&mut self, _level: Level, _message: &str) {}
}

/// Runs `entry` with `params` (a JSON object) and returns its JSON result.
pub fn execute(host: &mut dyn Host, entry: &str, params: &str) -> Result<String, EntryError> {
    let params: Value = serde_json::from_str(params).map_err(|e| refuse("params", format!("not JSON: {e}")))?;
    let result = match entry {
        "about" => about(),
        "contour" => {
            let out = contour_entry(serde_json::from_value(params).map_err(|e| refuse("params", e.to_string()))?)?;
            host.log(Level::Info, &summary("contour", &out));
            out
        }
        "contour-from-face" => {
            let out = contour_from_face(host, params)?;
            host.log(Level::Info, &summary(&format!("contour of face {}", out["face"]["name"].as_str().unwrap_or("?")), &out));
            out
        }
        other => return Err(refuse("entry", format!("FCam has no entry `{other}`; it has {}", ENTRIES.join(", ")))),
    };
    serde_json::to_string(&result).map_err(|e| refuse("result", e.to_string()))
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
struct ToolInput {
    number: u32,
    diameter: f64,
    flute_length: f64,
}

/// A contour in work coordinates (mm): the part's outline as a polygon or as regions.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContourInput {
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
}

fn outside() -> Side {
    Side::Outside
}
fn yes() -> bool {
    true
}
fn linuxcnc() -> String {
    "linuxcnc".into()
}

fn regions(input: &ContourInput) -> Result<Vec<Region2>, EntryError> {
    match (input.polygon.is_empty(), input.regions.is_empty()) {
        (false, false) => Err(refuse("polygon", "give the contour as `polygon` or as `regions`, not both")),
        (true, true) => Err(refuse("polygon", "a contour needs a `polygon` (three or more [x, y] points) or `regions`")),
        (false, true) => {
            let pts = &input.polygon;
            if pts.len() < 3 || pts.len() > MAX_POINTS {
                return Err(refuse("polygon", format!("a polygon needs 3 to {MAX_POINTS} points, it has {}", pts.len())));
            }
            if pts.iter().flatten().any(|c| !c.is_finite()) {
                return Err(refuse("polygon", "every point must be two finite numbers"));
            }
            let pts: Vec<Vec2> = pts.iter().map(|p| Vec2 { x: p[0], y: p[1] }).collect();
            Ok(vec![Region2 { outer: Loop2::polygon(&pts), holes: vec![] }])
        }
        (true, false) if input.regions.len() > MAX_REGIONS => {
            Err(refuse("regions", format!("at most {MAX_REGIONS} regions, there are {}", input.regions.len())))
        }
        (true, false) => Ok(input.regions.clone()),
    }
}

fn contour_entry(input: ContourInput) -> Result<Value, EntryError> {
    let regions = regions(&input)?;
    let post =
        Post::builtin(&input.post).ok_or_else(|| refuse("post", format!("no post `{}`; the posts are {}", input.post, Post::BUILTIN.join(", "))))?;
    let tool = Tool::new(input.tool.number, ToolKind::FlatEndmill, input.tool.diameter, input.tool.flute_length);
    let top = input.top;
    let cut = Cut {
        heights: Heights { clearance: input.clearance.unwrap_or(top + 10.0), retract: input.retract.unwrap_or(top + 2.0), top, bottom: input.bottom },
        feeds: Feeds { cut: input.feed, plunge: input.plunge.unwrap_or(input.feed / 3.0) },
        stepdown: input.stepdown,
    };
    let params = ContourParams { side: input.side, climb: input.climb, stock_to_leave: input.stock_to_leave, tolerance: TOLERANCE, ramp_angle: 0.0 };
    let path = contour(&regions, &tool, &params, &cut)?;
    verify(&path, &cut.heights)?;
    let name = input.name.unwrap_or_else(|| "Contour".into());
    let program = Program {
        name: name.clone(),
        operations: vec![Operation { name, tool, spindle_rpm: input.spindle_rpm, coolant: input.coolant, path }],
        work_offset: input.work_offset,
    };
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

/// One line on what an entry made, for the Messages window.
fn summary(what: &str, out: &Value) -> String {
    format!(
        "FCam: {what}: {} lines, about {:.0} s, read back within {:.5} mm",
        out["lines"],
        out["seconds"].as_f64().unwrap_or(0.0),
        out["readback"]["max_deviation"].as_f64().unwrap_or(f64::NAN)
    )
}

/// The face in a selection field's reply: `[{"type": "face", "body": "Body1", "index": 3, ...}]`,
/// exactly one, as the dialog sends it from the viewport pick (and scripts pass it).
fn picked_face(v: Option<Value>) -> Result<(String, u64), EntryError> {
    let why = "pick one planar face that looks up (+Z), as [{\"type\": \"face\", \"body\": <name>, \"index\": <face index>}]";
    let Some(Value::Array(picks)) = v else { return Err(refuse("faces", why)) };
    let [pick] = picks.as_slice() else { return Err(refuse("faces", format!("{} faces are picked; {why}", picks.len()))) };
    match (pick.get("type").and_then(Value::as_str), pick.get("body").and_then(Value::as_str), pick.get("index").and_then(Value::as_u64)) {
        (Some("face"), Some(body), Some(index)) if !body.is_empty() => Ok((body.to_owned(), index)),
        (Some(other), _, _) if other != "face" => Err(refuse("faces", format!("the pick is of type `{other}`, not a face; {why}"))),
        _ => Err(refuse("faces", why)),
    }
}

/// `contour`, with the outline read from a planar face of a body in the open design.
///
/// Takes `faces` (a selection field: the one face picked) and every `contour` parameter except
/// `polygon` and `regions`. `top` defaults to the face's height. Work XY is world XY.
///
/// With `file`, the program is also saved under that name in the [`PROGRAMS`] folder, once it has
/// read back within its tolerance; a name without an extension gets the control's (`.ngc` for
/// LinuxCNC). A file of that name is replaced.
fn contour_from_face(host: &mut dyn Host, params: Value) -> Result<Value, EntryError> {
    let Value::Object(mut p) = params else { return Err(refuse("params", "the parameters are a JSON object")) };
    for taken in ["polygon", "regions"] {
        if p.contains_key(taken) {
            return Err(refuse(taken, format!("contour-from-face reads the outline from the face; `{taken}` belongs to contour")));
        }
    }
    let file = match p.remove("file") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) => program_path(&name)?,
        Some(other) => return Err(refuse("file", format!("the file name is text, not {other}"))),
    };
    let post_name = p.get("post").and_then(Value::as_str).unwrap_or("linuxcnc").to_owned();
    flat_tool(&mut p)?;
    let (body, index) = picked_face(p.remove("faces"))?;
    let which = face::FaceRef::Index(index);
    let faces = host.run("model.faces", json!({"body": body}))?;
    let edges = host.run("model.edges", json!({"body": body}))?;
    let f = face::face_region(&faces, &edges, &which)?;
    p.insert("regions".into(), serde_json::to_value(vec![&f.region]).map_err(|e| refuse("regions", e.to_string()))?);
    p.entry("top").or_insert(json!(f.z));
    let input: ContourInput = serde_json::from_value(Value::Object(p)).map_err(|e| refuse("params", e.to_string()))?;
    let mut out = contour_entry(input)?;
    out["face"] = json!({"body": body, "index": f.index, "name": f.face, "z": f.z, "holes": f.region.holes.len()});
    if let Some(path) = file {
        // contour_entry has accepted the post by now.
        let extension = Post::builtin(&post_name).map_or_else(|| "ngc".to_owned(), |post| post.extension);
        let path = if has_extension(&path) { path } else { format!("{path}.{extension}") };
        let gcode = out["gcode"].as_str().unwrap_or_default().as_bytes().to_vec();
        host.write_file(PROGRAMS, &path, &gcode)?;
        host.log(Level::Info, &format!("FCam: saved {PROGRAMS}/{path} ({} bytes)", gcode.len()));
        out["file"] = json!({"folder": PROGRAMS, "path": path, "bytes": gcode.len()});
    }
    Ok(out)
}

/// The tool as three plain fields (`tool_number`, `tool_diameter`, `flute_length`), as the dialog
/// sends them: SolidCraft's dialog draws no nested object, so an entry with `tool` as an object
/// can only run from the agent or the CLI. Scripts may still send `tool` as an object, not both.
fn flat_tool(p: &mut serde_json::Map<String, Value>) -> Result<(), EntryError> {
    const FLAT: [(&str, &str); 3] = [("tool_number", "number"), ("tool_diameter", "diameter"), ("flute_length", "flute_length")];
    if !FLAT.iter().any(|(key, _)| p.contains_key(*key)) {
        return Ok(());
    }
    if p.contains_key("tool") {
        return Err(refuse("tool", "give the tool as tool_number, tool_diameter and flute_length, or as `tool`, not both"));
    }
    let mut tool = serde_json::Map::new();
    for (key, inner) in FLAT {
        let value = p.remove(key).ok_or_else(|| refuse(key, format!("the tool needs `{key}` too")))?;
        tool.insert(inner.into(), value);
    }
    p.insert("tool".into(), Value::Object(tool));
    Ok(())
}

/// Most bytes of a file name the user types, and most folders in it.
const MAX_FILE_NAME: usize = 200;
const MAX_FOLDERS: usize = 8;

/// The path a program is saved under, relative to the [`PROGRAMS`] folder: plain names joined by
/// `/`, none hidden, none that Windows refuses. `None` for an empty name: show the program only.
fn program_path(name: &str) -> Result<Option<String>, EntryError> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(None);
    }
    let why = |what: &str| refuse("file", format!("`{name}` {what}; give a plain file name such as platte.ngc, folders joined with /"));
    if name.len() > MAX_FILE_NAME {
        return Err(why(&format!("is longer than {MAX_FILE_NAME} characters")));
    }
    if name.contains('\\') {
        return Err(why("has a backslash"));
    }
    let parts: Vec<&str> = name.split('/').collect();
    if parts.len() > MAX_FOLDERS + 1 {
        return Err(why(&format!("has more than {MAX_FOLDERS} folders")));
    }
    for part in &parts {
        if part.is_empty() || *part == "." || *part == ".." {
            return Err(why("has an empty, `.` or `..` part"));
        }
        if part.starts_with('.') {
            return Err(why("starts a part with a dot (a hidden file)"));
        }
        if part.ends_with(['.', ' ']) {
            return Err(why("ends a part with a dot or a space"));
        }
        if part.chars().any(|c| c.is_control() || "<>:\"|?*".contains(c)) {
            return Err(why("has a character file names may not have"));
        }
        let stem = part.split('.').next().unwrap_or_default().to_ascii_uppercase();
        let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
            || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
        if reserved {
            return Err(why("is a device name on Windows"));
        }
    }
    Ok(Some(parts.join("/")))
}

/// Whether the last part of `path` has an extension of its own.
fn has_extension(path: &str) -> bool {
    path.rsplit('/').next().and_then(|last| last.rsplit_once('.')).is_some_and(|(stem, ext)| !stem.is_empty() && !ext.is_empty())
}

/// The generated `craft:plugin` bindings. Their glue needs `unsafe`; nothing else in FCam does.
#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
mod guest {
    wit_bindgen::generate!({ path: "wit", world: "command-plugin" });

    use craft::plugin::types::{FieldFailure, PluginError};
    use exports::craft::plugin::entry::Guest;

    struct Fcam;

    /// The host's `commands.run`.
    struct Commands;

    /// A refused host call as FCam's error for `field`. A permission the host refused stays a
    /// refused permission, so the app can say which grant is missing and how to approve it.
    fn host_error(field: &str, call: &str, e: PluginError) -> super::EntryError {
        let denied = matches!(e, PluginError::PermissionDenied(_));
        let why = match e {
            PluginError::PermissionDenied(s) | PluginError::LimitExceeded(s) | PluginError::Trap(s) | PluginError::Unsupported(s) => s,
            PluginError::CommandFailed(f) => f.reason,
            PluginError::InvalidManifest(f) | PluginError::InvalidInput(f) => format!("{}: {}", f.field, f.reason),
            PluginError::Cancelled => "cancelled".into(),
        };
        let mut err = super::refuse(field, format!("{call} failed: {why}"));
        if denied {
            err.kind = super::ErrorKind::Denied;
        }
        err
    }

    impl super::Host for Commands {
        fn run(&mut self, command: &str, args: serde_json::Value) -> Result<serde_json::Value, super::EntryError> {
            let reply = craft::plugin::commands::run(command, &args.to_string()).map_err(|e| host_error("faces", command, e))?;
            serde_json::from_str(&reply).map_err(|e| super::refuse("faces", format!("{command} replied with no JSON: {e}")))
        }

        fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), super::EntryError> {
            craft::plugin::files::write_file(grant, path, data).map_err(|e| host_error("file", &format!("saving {grant}/{path}"), e))
        }

        fn log(&mut self, level: super::Level, message: &str) {
            use craft::plugin::log::{Level, log};
            log(if level == super::Level::Warn { Level::Warn } else { Level::Info }, message);
        }
    }

    impl Guest for Fcam {
        fn execute(entry: String, params: String) -> Result<String, PluginError> {
            super::execute(&mut Commands, &entry, &params).map_err(|e| match e.kind {
                super::ErrorKind::Unsupported => PluginError::Unsupported(e.reason),
                super::ErrorKind::Denied => PluginError::PermissionDenied(e.reason),
                super::ErrorKind::Invalid => PluginError::InvalidInput(FieldFailure { field: e.field, reason: e.reason }),
            })
        }
    }

    export!(Fcam);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host for entries that must not call any command.
    struct NoHost;

    impl Host for NoHost {
        fn run(&mut self, command: &str, _: Value) -> Result<Value, EntryError> {
            panic!("this entry called the host command {command}")
        }

        fn write_file(&mut self, grant: &str, path: &str, _: &[u8]) -> Result<(), EntryError> {
            panic!("this entry wrote {grant}/{path}")
        }
    }

    /// The host replies recorded from SolidCraft 0.50.0 for the body `Teil` (`fixtures/`), the
    /// commands it was asked for and the lines logged.
    struct Recorded {
        faces: &'static str,
        edges: &'static str,
        calls: Vec<String>,
        logged: Vec<(Level, String)>,
        /// Files written, as `<grant>/<path>` and their bytes.
        written: Vec<(String, Vec<u8>)>,
        /// Whether the `programs` folder is granted for writing.
        granted: bool,
    }

    impl Recorded {
        fn platte() -> Recorded {
            Recorded {
                faces: include_str!("../fixtures/platte.faces.json"),
                edges: include_str!("../fixtures/platte.edges.json"),
                calls: vec![],
                logged: vec![],
                written: vec![],
                granted: true,
            }
        }
    }

    impl Host for Recorded {
        fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
            self.calls.push(command.into());
            assert!(HOST_COMMANDS.contains(&command), "{command} is not in the manifest's runtime.commands");
            if args["body"] != "Teil" {
                return Err(refuse("faces", format!("{command} failed: no body named {}", args["body"])));
            }
            let text = if command == "model.faces" { self.faces } else { self.edges };
            Ok(serde_json::from_str(text).unwrap())
        }

        fn write_file(&mut self, grant: &str, path: &str, data: &[u8]) -> Result<(), EntryError> {
            if !self.granted {
                // As the host words it for a folder the user did not approve.
                return Err(EntryError {
                    kind: ErrorKind::Denied,
                    ..refuse("file", format!("saving {grant}/{path} failed: plugin fcam needs files.write:{grant}"))
                });
            }
            self.written.push((format!("{grant}/{path}"), data.to_vec()));
            Ok(())
        }

        fn log(&mut self, level: Level, message: &str) {
            self.logged.push((level, message.into()));
        }
    }

    /// The top face of the plate (index 3 in `platte.faces.json`), as a viewport pick sends it.
    fn top_pick() -> Value {
        json!([{"type": "face", "body": "Teil", "index": 3, "point": [20, 15, 10]}])
    }

    fn run(entry: &str, params: Value) -> Result<Value, EntryError> {
        execute(&mut NoHost, entry, &params.to_string()).map(|text| serde_json::from_str(&text).unwrap())
    }

    fn from_face(params: Value) -> Result<Value, EntryError> {
        execute(&mut Recorded::platte(), "contour-from-face", &params.to_string()).map(|text| serde_json::from_str(&text).unwrap())
    }

    /// The plate's top face cut as the dialog sends it: the tool as three plain fields.
    fn plate_cut() -> Value {
        json!({"faces": top_pick(), "tool_number": 1, "tool_diameter": 6, "flute_length": 20, "bottom": 0, "stepdown": 2.5, "feed": 600, "spindle_rpm": 12000})
    }

    #[test]
    fn the_tool_comes_as_plain_fields_or_as_one_object() {
        let flat = from_face(plate_cut()).unwrap();
        let mut p = plate_cut();
        for key in ["tool_number", "tool_diameter", "flute_length"] {
            p.as_object_mut().unwrap().remove(key);
        }
        p["tool"] = json!({"number": 1, "diameter": 6, "flute_length": 20});
        assert_eq!(from_face(p.clone()).unwrap()["gcode"], flat["gcode"], "a script's `tool` object is the same tool");
        p["tool_number"] = json!(2);
        assert_eq!(from_face(p).unwrap_err().field, "tool");
        let mut p = plate_cut();
        p.as_object_mut().unwrap().remove("flute_length");
        assert_eq!(from_face(p).unwrap_err().field, "flute_length");
    }

    /// SolidCraft 0.50's dialog (`ui-egui/src/plugin_menu.rs`, `form`) leaves Run off and says the
    /// entry "must be run from the agent or the CLI" when any field is one it does not draw: a
    /// nested object, a list that is no selection field, or a keyword it does not check. Every
    /// field of `contour-from-face` must be one it draws.
    #[test]
    fn the_dialog_can_draw_every_field_of_contour_from_face() {
        let m: Value = serde_json::from_str(include_str!("../../../plugin/plugin.json")).unwrap();
        let entry = m["runtime"]["entries"].as_array().unwrap().iter().find(|e| e["name"] == "contour-from-face").unwrap();
        let schema = &entry["input_schema"];
        let annotations = [
            "type",
            "title",
            "description",
            "default",
            "unit",
            "x-unit",
            "units",
            "examples",
            "$comment",
            "deprecated",
            "x-solidcraft-visible-when",
            "x-solidcraft-enabled-when",
            "x-solidcraft-defaults",
            "x-solidcraft-grant",
            "x-solidcraft-section",
            "x-solidcraft-unit-from",
            "x-solidcraft-help",
        ];
        let selection = [
            "type",
            "title",
            "description",
            "minItems",
            "maxItems",
            "items",
            "$comment",
            "deprecated",
            "x-solidcraft-selection",
            "x-solidcraft-visible-when",
            "x-solidcraft-enabled-when",
            "x-solidcraft-section",
            "x-solidcraft-help",
        ];
        for (key, property) in schema["properties"].as_object().unwrap() {
            // A `$ref` is inlined from the top-level `$defs` before the dialog reads it.
            let property = match property.get("$ref").and_then(Value::as_str) {
                Some(r) => &m["$defs"][r.strip_prefix("#/$defs/").unwrap()],
                None => property,
            };
            let p = property.as_object().unwrap_or_else(|| panic!("{key}: no schema"));
            let kind = p["type"].as_str().unwrap_or_else(|| panic!("{key}: no type"));
            let choice = p.contains_key("enum") || p.contains_key("oneOf");
            let allowed: &[&str] = match (kind, choice) {
                ("array", _) => {
                    assert!(p.contains_key("x-solidcraft-selection"), "{key}: a list the dialog draws only as a selection field");
                    assert!(p.keys().all(|k| selection.contains(&k.as_str())), "{key}: {p:?}");
                    continue;
                }
                ("number", false) => &["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum", "multipleOf"],
                ("integer", false) => &["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum"],
                ("boolean", false) => &[],
                ("string", true) => &["enum", "oneOf", "minLength", "maxLength", "format"],
                ("string", false) => &["minLength", "maxLength", "format"],
                other => panic!("{key}: the dialog draws no {other:?} field"),
            };
            for k in p.keys() {
                assert!(annotations.contains(&k.as_str()) || allowed.contains(&k.as_str()), "{key}: the dialog does not check `{k}`");
            }
        }
        for key in schema["required"].as_array().unwrap() {
            assert!(schema["properties"].get(key.as_str().unwrap()).is_some(), "{key} is required but no field");
        }
    }

    #[test]
    fn the_manifest_lists_the_entries_and_host_commands() {
        let m: Value = serde_json::from_str(include_str!("../../../plugin/plugin.json")).unwrap();
        let entries: Vec<&str> = m["runtime"]["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert_eq!(entries, ENTRIES);
        assert_eq!(m["runtime"]["commands"], json!(HOST_COMMANDS));
        assert_eq!(m["runtime"]["permissions"]["files"], json!([{"name": PROGRAMS, "read": false, "write": true}]));
        // Only an edit entry may write a file; contour stays read-only.
        let effect = |name: &str| m["runtime"]["entries"].as_array().unwrap().iter().find(|e| e["name"] == name).unwrap()["effect"].clone();
        assert_eq!((effect("contour"), effect("contour-from-face")), (json!("read"), json!("edit")));
    }

    /// The rounded plate's top face (z 10) around the outside: arcs for the R5 corners, from the
    /// face's height down to 0.
    #[test]
    fn a_contour_round_the_top_face_of_a_rounded_plate() {
        let mut host = Recorded::platte();
        let out: Value = serde_json::from_str(&execute(&mut host, "contour-from-face", &plate_cut().to_string()).unwrap()).unwrap();
        assert_eq!(host.calls, ["model.faces", "model.edges"]);
        assert_eq!(host.logged.len(), 1);
        assert!(host.logged[0].1.starts_with("FCam: contour of face F1:+z: "), "{:?}", host.logged);
        assert_eq!(out["face"]["name"], "F1:+z");
        assert_eq!(out["face"]["z"], 10.0);
        assert_eq!(out["face"]["holes"], 1);
        let gcode = out["gcode"].as_str().unwrap();
        // The tool centre runs R5 + 3 = R8 round each corner: arcs, not facets.
        assert!(gcode.contains("G2") || gcode.contains("G3"), "{gcode}");
        assert!(gcode.contains("Z7.5"), "the first pass is 2.5 below the face at Z10: {gcode}");
        assert!(gcode.contains("Z0"), "{gcode}");
        assert_eq!(out["readback"]["within"], true);
    }

    #[test]
    fn an_inside_contour_of_the_face_follows_its_hole() {
        let mut p = plate_cut();
        p["side"] = json!("inside");
        p["tool_diameter"] = json!(4);
        assert_eq!(from_face(p).unwrap()["readback"]["within"], true);
    }

    #[test]
    fn contour_from_face_takes_no_outline_of_its_own_and_needs_one_face() {
        let with = |key: &str, v: Value| {
            let mut p = plate_cut();
            p[key] = v;
            from_face(p).unwrap_err()
        };
        assert_eq!(with("polygon", json!([[0, 0], [1, 0], [1, 1]])).field, "polygon");
        let mut p = plate_cut();
        p.as_object_mut().unwrap().remove("faces");
        assert_eq!(from_face(p).unwrap_err().field, "faces");
        assert!(with("faces", json!([])).reason.contains("0 faces are picked"));
        let two = json!([top_pick()[0], {"type": "face", "body": "Teil", "index": 1}]);
        assert!(with("faces", two).reason.contains("2 faces are picked"));
        assert!(with("faces", json!([{"type": "edge", "body": "Teil", "index": 1}])).reason.contains("type `edge`, not a face"));
        assert!(with("faces", json!([{"type": "face", "body": "Anderes", "index": 3}])).reason.contains("no body named"));
        assert_eq!(with("spare", json!(1)).field, "params");
    }

    /// A side face is a sound pick FCam does not machine: `unsupported`, not `invalid-input`.
    #[test]
    fn a_side_face_is_unsupported() {
        let e = with_face(0);
        assert_eq!(e.kind, ErrorKind::Unsupported, "{e:?}");
        assert!(e.reason.contains("+Z"), "{}", e.reason);
        assert_eq!(with_face(99).kind, ErrorKind::Invalid, "a face the body does not have is a broken pick");
    }

    fn saved(file: Value, post: Option<&str>) -> (Result<Value, EntryError>, Recorded) {
        let mut host = Recorded::platte();
        let mut p = plate_cut();
        p["file"] = file;
        if let Some(post) = post {
            p["post"] = json!(post);
        }
        let out = execute(&mut host, "contour-from-face", &p.to_string()).map(|text| serde_json::from_str(&text).unwrap());
        (out, host)
    }

    /// The program is saved as it is returned, after it has read back, with the control's extension.
    #[test]
    fn the_program_is_saved_in_the_programs_folder() {
        let (out, host) = saved(json!("platte"), None);
        let out = out.unwrap();
        assert_eq!(host.written.len(), 1);
        let (path, bytes) = &host.written[0];
        assert_eq!(path, "programs/platte.ngc");
        assert_eq!(bytes.as_slice(), out["gcode"].as_str().unwrap().as_bytes());
        assert_eq!(out["file"], json!({"folder": "programs", "path": "platte.ngc", "bytes": bytes.len()}));
        assert!(host.logged.iter().any(|(_, line)| line == &format!("FCam: saved programs/platte.ngc ({} bytes)", bytes.len())), "{:?}", host.logged);

        assert_eq!(saved(json!("platte"), Some("sinumerik")).1.written[0].0, "programs/platte.mpf");
        assert_eq!(saved(json!("Fräsen/platte.nc"), None).1.written[0].0, "programs/Fräsen/platte.nc");
        assert_eq!(saved(json!(" platte.tap "), None).1.written[0].0, "programs/platte.tap");
    }

    #[test]
    fn without_a_file_name_nothing_is_saved() {
        for none in [json!(""), json!("   "), Value::Null] {
            let (out, host) = saved(none, None);
            assert!(out.unwrap().get("file").is_none());
            assert!(host.written.is_empty());
        }
    }

    #[test]
    fn a_bad_file_name_is_refused_before_anything_is_read() {
        for bad in ["../platte", "a//b", "./p", ".versteckt", "C:/x.ngc", "a\\b.ngc", "p?.ngc", "punkt.", "nul.ngc", "COM1", "a/b/c/d/e/f/g/h/i/j"] {
            let (out, host) = saved(json!(bad), None);
            let e = out.unwrap_err();
            assert_eq!((e.field.as_str(), e.kind), ("file", ErrorKind::Invalid), "{bad}: {e:?}");
            assert!(host.calls.is_empty() && host.written.is_empty(), "{bad}");
        }
        assert_eq!(saved(json!(7), None).0.unwrap_err().field, "file");
        assert_eq!(saved(json!("x".repeat(201)), None).0.unwrap_err().field, "file");
    }

    /// A folder the user did not approve: the host's refusal stays a refused permission.
    #[test]
    fn an_ungranted_folder_is_a_refused_permission() {
        let mut host = Recorded { granted: false, ..Recorded::platte() };
        let mut p = plate_cut();
        p["file"] = json!("platte");
        let e = execute(&mut host, "contour-from-face", &p.to_string()).unwrap_err();
        assert_eq!((e.field.as_str(), e.kind), ("file", ErrorKind::Denied), "{e:?}");
        assert!(e.reason.contains("files.write:programs"), "{}", e.reason);
    }

    /// A program that is refused is never saved.
    #[test]
    fn a_refused_program_is_not_saved() {
        let mut host = Recorded::platte();
        let mut p = plate_cut();
        p["file"] = json!("platte");
        p["post"] = json!("nope");
        assert_eq!(execute(&mut host, "contour-from-face", &p.to_string()).unwrap_err().field, "post");
        assert!(host.written.is_empty());
    }

    fn with_face(index: u64) -> EntryError {
        let mut p = plate_cut();
        p["faces"] = json!([{"type": "face", "body": "Teil", "index": index}]);
        from_face(p).unwrap_err()
    }

    fn square() -> Value {
        json!({
            "polygon": [[0, 0], [40, 0], [40, 30], [0, 30]],
            "tool": {"number": 1, "diameter": 6, "flute_length": 20},
            "bottom": -5, "stepdown": 2.5, "feed": 600, "spindle_rpm": 12000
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
        let gcode = run("contour", p).unwrap()["gcode"].as_str().unwrap().to_owned();
        assert!(!gcode.contains("G43"), "grbl has no length offset: {gcode}");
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
        assert_eq!(run("pocket", json!({})).unwrap_err().field, "entry");
        assert_eq!(execute(&mut NoHost, "about", "not json").unwrap_err().field, "params");
    }
}
