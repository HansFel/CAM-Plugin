//! FCam as a SolidCraft command plugin.
//!
//! The entries are plain functions from JSON to JSON ([`execute`]), so they are tested natively.
//! On `wasm32` the same functions are exported through the `craft:plugin@0.1.0` world
//! (`wit/plugin.wit`, taken unchanged from SolidCraft), for the app's plugin host to call.
//!
//! Every entry reads only its parameters for now. Entries that query the open design go through
//! the host's commands once `fcam-host` names what they need.

use fcam_core::{
    CamError, ContourParams, Cut, Feeds, Heights, Operation, PocketParams, Post, Program, Side, TimeModel, Tool, ToolKind, Toolpath, contour, drill,
    emit, estimate, pocket, readback, verify,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use solidcore_record::{Loop2, Region2, Vec2};

/// The entries this plugin exports, as its manifest names them.
pub const ENTRIES: &[&str] = &["about", "contour", "pocket", "drill"];
/// Most points of one polygon, most regions in one call, and most islands of one polygon.
const MAX_POINTS: usize = 100_000;
const MAX_REGIONS: usize = 1_000;
const MAX_HOLES: usize = 1_000;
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
        "contour" => contour_entry(input(params)?)?,
        "pocket" => pocket_entry(input(params)?)?,
        "drill" => drill_entry(input(params)?)?,
        other => return Err(refuse("entry", format!("FCam has no entry `{other}`; it has {}", ENTRIES.join(", ")))),
    };
    serde_json::to_string(&result).map_err(|e| refuse("result", e.to_string()))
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
struct ToolInput {
    number: u32,
    diameter: f64,
    flute_length: f64,
    /// `flat_endmill` for milling; `drill`, `centre_drill` or `reamer` for drilling.
    kind: Option<ToolKind>,
}

impl ToolInput {
    fn tool(&self, default: ToolKind) -> Tool {
        Tool::new(self.number, self.kind.unwrap_or(default), self.diameter, self.flute_length)
    }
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

/// A pocket in work coordinates (mm): the area to clear as a polygon with islands, or as regions.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PocketInput {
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
}

/// Holes drilled at points in work XY (mm), in pecks or in one feed each.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DrillInput {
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
fn linuxcnc() -> String {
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
struct Job<'a> {
    name: String,
    tool: Tool,
    spindle_rpm: f64,
    coolant: bool,
    post: &'a str,
    /// Overrides the post's choice of canned drilling cycles.
    canned_cycles: Option<bool>,
    work_offset: Option<u8>,
}

/// Posts one operation, reads the program back against its toolpath and estimates its time.
fn finish(job: Job<'_>, path: Toolpath, heights: &Heights) -> Result<Value, EntryError> {
    let mut post =
        Post::builtin(job.post).ok_or_else(|| refuse("post", format!("no post `{}`; the posts are {}", job.post, Post::BUILTIN.join(", "))))?;
    if let Some(canned) = job.canned_cycles {
        post.canned_cycles = canned;
    }
    verify(&path, heights)?;
    let operation = Operation { name: job.name.clone(), tool: job.tool, spindle_rpm: job.spindle_rpm, coolant: job.coolant, path };
    let program = Program { name: job.name, operations: vec![operation], work_offset: job.work_offset };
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

fn contour_entry(input: ContourInput) -> Result<Value, EntryError> {
    let regions = regions(&input.polygon, &[], &input.regions)?;
    let tool = input.tool.tool(ToolKind::FlatEndmill);
    let cut = Cut {
        heights: heights(input.top, input.bottom, input.clearance, input.retract),
        feeds: Feeds { cut: input.feed, plunge: input.plunge.unwrap_or(input.feed / 3.0) },
        stepdown: input.stepdown,
    };
    let params = ContourParams { side: input.side, climb: input.climb, stock_to_leave: input.stock_to_leave, tolerance: TOLERANCE, ramp_angle: 0.0 };
    let path = contour(&regions, &tool, &params, &cut)?;
    let name = input.name.unwrap_or_else(|| "Contour".into());
    let job = Job {
        name,
        tool,
        spindle_rpm: input.spindle_rpm,
        coolant: input.coolant,
        post: &input.post,
        canned_cycles: None,
        work_offset: input.work_offset,
    };
    finish(job, path, &cut.heights)
}

fn pocket_entry(input: PocketInput) -> Result<Value, EntryError> {
    let regions = regions(&input.polygon, &input.holes, &input.regions)?;
    let tool = input.tool.tool(ToolKind::FlatEndmill);
    let cut = Cut {
        heights: heights(input.top, input.bottom, input.clearance, input.retract),
        feeds: Feeds { cut: input.feed, plunge: input.plunge.unwrap_or(input.feed / 3.0) },
        stepdown: input.stepdown,
    };
    if !input.ramp_angle.is_finite() {
        return Err(refuse("ramp_angle", "the ramp angle must be a finite number of degrees"));
    }
    let params = PocketParams {
        stepover: input.stepover.unwrap_or(0.4 * input.tool.diameter),
        climb: input.climb,
        stock_to_leave: input.stock_to_leave,
        tolerance: TOLERANCE,
        ramp_angle: input.ramp_angle.to_radians(),
    };
    let path = pocket(&regions, &tool, &params, &cut)?;
    let name = input.name.unwrap_or_else(|| "Pocket".into());
    let job = Job {
        name,
        tool,
        spindle_rpm: input.spindle_rpm,
        coolant: input.coolant,
        post: &input.post,
        canned_cycles: None,
        work_offset: input.work_offset,
    };
    finish(job, path, &cut.heights)
}

fn drill_entry(input: DrillInput) -> Result<Value, EntryError> {
    if input.points.iter().flatten().any(|c| !c.is_finite()) {
        return Err(refuse("points", "every point must be two finite numbers"));
    }
    let points: Vec<Vec2> = input.points.iter().map(|p| Vec2 { x: p[0], y: p[1] }).collect();
    let tool = input.tool.tool(ToolKind::Drill);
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
    finish(job, path, &cut.heights)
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

    fn gcode(entry: &str, params: Value) -> String {
        run(entry, params).unwrap()["gcode"].as_str().unwrap().to_owned()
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
}
