//! FCam as a SolidCraft command plugin.
//!
//! The entries are plain functions from JSON to JSON ([`execute`]), so they are tested natively.
//! On `wasm32` the same functions are exported through the `craft:plugin@0.1.0` world
//! (`wit/plugin.wit`, taken unchanged from SolidCraft), for the app's plugin host to call.
//!
//! Every entry reads only its parameters for now. Entries that query the open design go through
//! the host's commands once `fcam-host` names what they need.

use fcam_core::{
    CamError, ContourParams, Cut, Feeds, Heights, Operation, Post, Program, Side, TimeModel, Tool, ToolKind, contour, emit, estimate, readback,
    verify,
};
use serde::Deserialize;
use serde_json::{Value, json};
use solidcore_record::{Loop2, Region2, Vec2};

/// The entries this plugin exports, as its manifest names them.
pub const ENTRIES: &[&str] = &["about", "contour"];
/// Most points of one polygon, and most regions in one call.
const MAX_POINTS: usize = 100_000;
const MAX_REGIONS: usize = 1_000;
/// Chord error allowed on spline boundaries (mm).
const TOLERANCE: f64 = 0.01;

/// A refused call: the input field at fault and why. The host gets it as `invalid-input`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryError {
    pub field: String,
    pub reason: String,
}

fn refuse(field: &str, reason: impl Into<String>) -> EntryError {
    EntryError { field: field.into(), reason: reason.into() }
}

impl From<CamError> for EntryError {
    fn from(e: CamError) -> Self {
        let field = if matches!(e, CamError::Invalid(_)) { "params" } else { "toolpath" };
        refuse(field, e.to_string())
    }
}

/// Runs `entry` with `params` (a JSON object) and returns its JSON result.
pub fn execute(entry: &str, params: &str) -> Result<String, EntryError> {
    let params: Value = serde_json::from_str(params).map_err(|e| refuse("params", format!("not JSON: {e}")))?;
    let result = match entry {
        "about" => about(),
        "contour" => contour_entry(serde_json::from_value(params).map_err(|e| refuse("params", e.to_string()))?)?,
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

/// The generated `craft:plugin` bindings. Their glue needs `unsafe`; nothing else in FCam does.
#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
mod guest {
    wit_bindgen::generate!({ path: "wit", world: "command-plugin" });

    use craft::plugin::types::{FieldFailure, PluginError};
    use exports::craft::plugin::entry::Guest;

    struct Fcam;

    impl Guest for Fcam {
        fn execute(entry: String, params: String) -> Result<String, PluginError> {
            super::execute(&entry, &params).map_err(|e| PluginError::InvalidInput(FieldFailure { field: e.field, reason: e.reason }))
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
        assert_eq!(execute("about", "not json").unwrap_err().field, "params");
    }
}
