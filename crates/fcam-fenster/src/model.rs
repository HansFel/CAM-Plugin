//! The overview's data as FCam 0.26 gives it (`overview` with `data: true`, format
//! `fcam-overview` version 1; FCam 0.28 adds one setup's toolpaths with `paths`), and the FCam
//! calls the window's buttons make.

use crate::t;
use serde::Deserialize;
use serde_json::{Value, json};

pub const FORMAT: &str = "fcam-overview";
pub const VERSION: u32 = 1;
/// The display contract of the `paths` payload (FCam 0.57 on), so a reply from a newer plugin
/// is not reinterpreted as if its fields still meant the same.
pub const PATHS_CONTRACT: &str = "fcam-paths";
pub const PATHS_VERSION: u32 = 1;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Overview {
    /// Unabridged input data for conservative program-snapshot provenance, excluding views.
    #[serde(skip)]
    pub program_inputs: Value,
    pub format: String,
    pub version: u32,
    /// The design's identity and revision the data belongs to; sent back as `expected_design`.
    #[serde(default)]
    pub design: Option<Value>,
    #[serde(default)]
    pub jobs: Vec<Job>,
    #[serde(default)]
    pub library: ToolList,
    #[serde(default)]
    pub machines: MachineList,
    /// The toolpaths of the setup the window asked for (FCam 0.28 on).
    #[serde(default)]
    pub paths: Option<Paths>,
    /// For each operation entry, the tool kinds a new operation of it cuts with (FCam 0.38 on).
    #[serde(default)]
    pub new_operations: std::collections::BTreeMap<String, Vec<NewTool>>,
    /// The design's sketches (FCam 0.38 on).
    #[serde(default)]
    pub sketches: Vec<SketchRow>,
}

/// A sketch of the design: its name, and how many curves and closed profiles it has.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct SketchRow {
    pub name: String,
    #[serde(default)]
    pub curves: u64,
    #[serde(default)]
    pub profiles: u64,
}

/// A tool kind a new operation cuts with, and the fields its form opens with for that kind.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct NewTool {
    pub kind: String,
    #[serde(default)]
    pub set: serde_json::Map<String, Value>,
}

/// Exact model-to-setup transform: work = axes · (model point − zero).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
pub struct WorkFrame {
    pub zero: [f64; 3],
    pub axes: [[f64; 3]; 3],
}

impl WorkFrame {
    pub fn to_work(self, model: [f64; 3]) -> [f64; 3] {
        let p = [model[0] - self.zero[0], model[1] - self.zero[1], model[2] - self.zero[2]];
        self.axes.map(|row| row[0] * p[0] + row[1] * p[1] + row[2] * p[2])
    }
}

/// One setup's planned toolpaths in work coordinates (mm, the setup's zero at 0), as FCam plans
/// them for its program. They are not read back from a written program.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Paths {
    /// The display contract's name and version (FCam 0.57 on); older replies have none.
    #[serde(default)]
    pub contract: Option<PathsContract>,
    /// The design revision the moves were planned from, when the plugin gives one.
    #[serde(default)]
    pub design: Option<Value>,
    pub job: String,
    #[serde(default)]
    pub setup: Option<String>,
    /// Set when the job or the setup is not there; then nothing else is.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub orientation: String,
    /// Exact model-to-setup transform supplied by the same planning path as the toolpaths.
    #[serde(default)]
    pub work_frame: Option<WorkFrame>,
    #[serde(default)]
    pub stock: Option<Stock>,
    #[serde(default)]
    pub operations: Vec<PathOperation>,
    /// How many points all runs have together.
    #[serde(default)]
    pub points: usize,
    /// The body selected in SolidCraft, as component-local display triangles, if any.
    #[serde(default)]
    pub model: Option<BodyMesh>,
    /// A selection or mesh read failure; the toolpaths still show on their own.
    #[serde(default)]
    pub model_error: Option<String>,
    /// The opt-in height-field material-removal simulation of the same planned operations.
    #[serde(default)]
    pub simulation: Option<Simulation>,
}

/// The name and version of the `paths` display contract, so a reader can tell which fields exist.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct PathsContract {
    pub name: String,
    pub version: u32,
}

impl Paths {
    /// Checks the contract and provenance before anything is drawn. An absent contract is an
    /// older FCam whose fields this window already reads; a newer or unknown one is refused
    /// instead of silently reinterpreting it. `overview_design` is the tree's own design token.
    fn validate(&self, overview_design: Option<&Value>) -> Result<(), String> {
        if let Some(contract) = &self.contract {
            if contract.name != PATHS_CONTRACT {
                return Err(t!("toolpaths in an unknown format “{name}”: update FCam-Fenster", name = contract.name));
            }
            if contract.version > PATHS_VERSION {
                return Err(t!("toolpaths from a newer FCam (contract version {version}): update FCam-Fenster", version = contract.version));
            }
        }
        if let (Some(tree), Some(paths)) = (overview_design, self.design.as_ref())
            && tree != paths
        {
            return Err(t!("toolpaths and tree data are from different design revisions: reload the toolpaths").to_owned());
        }
        Ok(())
    }
}

/// What the planned operations removed from the stock, and the stock left as display triangles.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Simulation {
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub cell: f64,
    #[serde(default)]
    pub removed: f64,
    #[serde(default)]
    pub complete: bool,
    #[serde(default)]
    pub operations: Vec<SimulationOperation>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub mesh: Option<StockMesh>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct SimulationOperation {
    pub number: usize,
    pub name: String,
    #[serde(default)]
    pub removed: f64,
    #[serde(default)]
    pub rapid_hits: Vec<usize>,
    #[serde(default)]
    pub too_deep: Vec<usize>,
}

/// The remaining stock in work millimetres. This is display geometry, not a collision body.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct StockMesh {
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

impl StockMesh {
    /// Bounds and validates host-provided display geometry before fitting or drawing it.
    pub fn validate(&self) -> Result<(), String> {
        if self.positions.is_empty() || self.positions.len() > 8192 || self.triangles.len() > 4096 {
            return Err(t!("Simulation mesh is empty or exceeds the allowed size").to_owned());
        }
        if self.positions.iter().flatten().any(|v| !v.is_finite()) {
            return Err(t!("Simulation mesh has a point that is not finite").to_owned());
        }
        if self.triangles.iter().flatten().any(|i| (*i as usize) >= self.positions.len()) {
            return Err(t!("Simulation mesh refers to a missing point").to_owned());
        }
        Ok(())
    }
}

/// An evaluated body's display mesh in its owning component's local millimetres.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct BodyMesh {
    pub body: String,
    pub component: u64,
    pub frame: String,
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

impl BodyMesh {
    /// Validates the bounded `model.mesh` reply instead of trusting host-provided indices.
    pub fn from_reply(reply: &Value) -> Result<BodyMesh, String> {
        let mesh: BodyMesh = serde_json::from_value(reply.clone()).map_err(|e| t!("Model mesh not readable: {e}", e = e))?;
        if mesh.frame != "component-local-mm" {
            return Err(t!("unknown coordinate frame `{frame}`", frame = mesh.frame));
        }
        if mesh.positions.is_empty() || mesh.positions.len() > 8192 || mesh.triangles.len() > 16384 {
            return Err(t!("Model mesh is empty or exceeds the allowed size").to_owned());
        }
        if mesh.positions.iter().flatten().any(|v| !v.is_finite()) {
            return Err(t!("Model mesh has a point that is not finite").to_owned());
        }
        if mesh.triangles.iter().flatten().any(|i| (*i as usize) >= mesh.positions.len()) {
            return Err(t!("Model mesh refers to a missing point").to_owned());
        }
        Ok(mesh)
    }

    /// The same display triangles in the setup's work frame, exactly where its toolpaths are.
    pub fn to_work(&self, frame: WorkFrame) -> BodyMesh {
        BodyMesh {
            body: self.body.clone(),
            component: self.component,
            frame: "work-mm".to_owned(),
            positions: self.positions.iter().map(|p| frame.to_work(*p)).collect(),
            triangles: self.triangles.clone(),
        }
    }
}

/// The first selected body name: a face/edge owns `body`, a body pick uses `name` instead.
pub fn selected_body(selection: &Value) -> Option<String> {
    selection.get("items")?.as_array()?.iter().find_map(|item| {
        if let Some(body) = item.get("body").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            return Some(body.to_owned());
        }
        let is_body = [item.get("kind"), item.get("type")].into_iter().filter_map(|value| value.and_then(Value::as_str)).any(|kind| kind == "body");
        is_body.then(|| item.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)).flatten()
    })
}

/// Whether a selection is assembly-specific. Such items are refused until occurrence placement is
/// available; drawing their local body at the component origin would be misleading.
pub fn assembly_selection(selection: &Value) -> bool {
    selection.get("items").and_then(Value::as_array).is_some_and(|items| {
        items.iter().any(|item| {
            item.get("source_body").is_some()
                || item.get("component").is_some_and(|v| !v.is_null())
                || item.get("occurrence_path").and_then(Value::as_array).is_some_and(|path| !path.is_empty())
        })
    })
}

/// The stock in work coordinates.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Stock {
    Box {
        min: [f64; 3],
        max: [f64; 3],
    },
    /// A bar or a tube along the tool's axis.
    Round {
        center: [f64; 2],
        radius: f64,
        #[serde(default)]
        inner: f64,
        z: [f64; 2],
    },
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct PathOperation {
    pub number: usize,
    pub name: String,
    #[serde(default)]
    pub skip: bool,
    /// Why the operation does not plan, or shows no path; then it has no runs.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub tools: Vec<PathTool>,
    #[serde(default)]
    pub runs: Vec<Run>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct PathTool {
    pub number: u32,
    pub diameter: f64,
}

/// Moves one after the other, all at feed or all rapid.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Run {
    pub rapid: bool,
    pub points: Vec<[f64; 3]>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Job {
    pub name: String,
    /// Set when FCam could not read the job; then it has nothing else.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub setups: Vec<Setup>,
    #[serde(default)]
    pub tools: Vec<ToolRow>,
    /// The machine of the machine list that runs the job (FCam 0.38.3 on).
    #[serde(default)]
    pub machine: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Setup {
    pub name: String,
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub about: Vec<String>,
    /// Host diagnostics, retained for older plugins and unknown future diagnostic codes.
    #[serde(default)]
    pub problems: Vec<String>,
    #[serde(default)]
    pub problem_details: Vec<Problem>,
    /// The fully prefilled `setup` form for editing this setup without resetting its fields.
    #[serde(default)]
    pub form: Value,
    /// Its own machine (FCam 0.39 on); none: the job's.
    #[serde(default)]
    pub machine: Option<String>,
    /// The machine it runs on: its own, else the job's (FCam 0.39 on).
    #[serde(default)]
    pub runs_on: Option<String>,
    /// The tools it cuts with: its machine's tool set and the job's own (FCam 0.39 on; none from
    /// an older FCam, which has the job's tools only).
    #[serde(default)]
    pub tools: Option<Vec<ToolRow>>,
    #[serde(default)]
    pub operations: Vec<Operation>,
}

/// The tools `setup` cuts with: its own list from FCam 0.39 on, else the job's.
pub fn setup_tools<'a>(job: &'a Job, setup: &'a Setup) -> &'a [ToolRow] {
    setup.tools.as_deref().unwrap_or(&job.tools)
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Operation {
    pub number: usize,
    pub name: String,
    pub entry: String,
    pub tool: u64,
    /// The tool kinds it cuts with (FCam 0.38 on; empty from an older FCam).
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub skip: bool,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub problem_detail: Option<Problem>,
    /// The fields the entry's form opens with to change it in place.
    #[serde(default)]
    pub form: Value,
}

/// Additive overview diagnostics: translate known codes, preserve the host text otherwise.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Problem {
    #[serde(default)]
    pub code: String,
    #[serde(flatten)]
    pub args: serde_json::Map<String, Value>,
}

impl Problem {
    fn text(&self) -> Option<String> {
        Some(match self.code.as_str() {
            "missing_machine" => t!(
                "Machine \"{machine}\" is not in the machine list. Choose another machine or add it to the list.",
                machine = self.args.get("machine")?.as_str()?
            ),
            "no_operations" => t!("No operations yet. Add an operation to this setup.").to_owned(),
            "all_skipped" => t!("All operations are skipped. Include an operation to create a program.").to_owned(),
            "missing_tool" => t!(
                "T{number} is missing from this setup. Choose an available tool or add it to the job or machine tool set.",
                number = self.args.get("number")?.as_u64()?
            ),
            "unsuitable_tool" => {
                let expected = self.args.get("expected")?.as_array()?.iter().map(Value::as_str).collect::<Option<Vec<_>>>()?;
                t!(
                    "T{number} has kind {actual}; this operation needs {expected}. Choose a compatible tool.",
                    number = self.args.get("number")?.as_u64()?,
                    actual = self.args.get("actual")?.as_str()?,
                    expected = expected.join(t!(" or "))
                )
            }
            _ => return None,
        })
    }
}

impl Setup {
    pub fn problem_messages(&self) -> Vec<String> {
        (0..self.problems.len().max(self.problem_details.len()))
            .filter_map(|i| self.problem_details.get(i).and_then(Problem::text).or_else(|| self.problems.get(i).cloned()))
            .collect()
    }
}

impl Operation {
    pub fn problem_message(&self) -> Option<String> {
        self.problem_detail.as_ref().and_then(Problem::text).or_else(|| self.problem.clone())
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct ToolRow {
    pub number: u32,
    #[serde(default)]
    pub kind: String,
    pub line: String,
    /// The fields the `tool` form opens with to change it (FCam 0.27 on); none for a kind the
    /// form does not offer.
    #[serde(default)]
    pub form: Option<Value>,
    /// In a setup's list: where it is kept, `machine` (the tool set) or `job` (FCam 0.39 on).
    #[serde(default)]
    pub from: Option<String>,
}

/// How a tool of the library stands in a job, by its number: the job's own tools first, then
/// the tool set of the machine the job runs on (a setup takes that set first).
#[derive(Clone, Debug, PartialEq)]
pub enum InJob {
    /// Neither the job nor its machine has a tool with that number.
    Missing,
    /// The job has the same tool (the same line).
    Same,
    /// The job's machine has the same tool in its tool set.
    InMachine(String),
    /// The job (or its machine) has another tool under that number: its line.
    Taken(String),
}

/// [`InJob`] for library tool `tool` in `job`, with the machine list `machines`.
pub fn in_job(tool: &ToolRow, job: &Job, machines: &[MachineRow]) -> InJob {
    if let Some(own) = job.tools.iter().find(|t| t.number == tool.number) {
        return if own.line == tool.line { InJob::Same } else { InJob::Taken(own.line.clone()) };
    }
    let machine = job.machine.as_deref().and_then(|name| machines.iter().find(|m| m.name.eq_ignore_ascii_case(name)));
    match machine.and_then(|m| m.tools.iter().find(|t| t.number == tool.number).map(|t| (m, t))) {
        Some((m, t)) if t.line == tool.line => InJob::InMachine(m.name.clone()),
        Some((_, t)) => InJob::Taken(t.line.clone()),
        None => InJob::Missing,
    }
}

/// The library tools a setup can take in: those whose number none of `have` (the setup's tools,
/// the machine's set and the job's) uses yet, in the library's order. Bringing one copies it
/// into the job; a number in use is left out, as taking it would replace a tool there.
pub fn from_library<'a>(library: &'a [ToolRow], have: &[ToolRow]) -> Vec<&'a ToolRow> {
    library.iter().filter(|t| !have.iter().any(|h| h.number == t.number)).collect()
}

/// The `tool` form for a new tool among `tools` (a job's, a machine's set or the library),
/// with `place` (`ziel` and its job or machine): `action: add`, which refuses a used number
/// instead of replacing that tool, and the lowest number free there.
pub fn new_tool_form(tools: &[ToolRow], place: Value) -> Value {
    let free = (1..=9999u32).find(|n| !tools.iter().any(|t| t.number == *n)).unwrap_or(9999);
    let mut form = place;
    form["action"] = json!("add");
    form["number"] = json!(free);
    form
}

/// The active setup whose toolpaths the view follows by default: the current setup of the job
/// [`current_job`] names, as (job, setup), when it has an operation that is not skipped.
pub fn active_setup(overview: &Overview) -> Option<(String, String)> {
    let job = current_job(overview)?;
    let setup = job.setups.iter().find(|s| s.current)?;
    setup.operations.iter().any(|o| !o.skip).then(|| (job.name.clone(), setup.name.clone()))
}

/// The job new things go to: the one with the current setup, else the first readable one.
pub fn current_job(overview: &Overview) -> Option<&Job> {
    let readable = || overview.jobs.iter().filter(|j| j.error.is_none());
    readable().find(|j| j.setups.iter().any(|s| s.current)).or_else(|| readable().next())
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct ToolList {
    #[serde(default)]
    pub tools: Vec<ToolRow>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct MachineList {
    #[serde(default)]
    pub machines: Vec<MachineRow>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct MachineRow {
    pub name: String,
    pub line: String,
    /// The fields the `machine` form opens with to change it (FCam 0.27 on).
    #[serde(default)]
    pub form: Option<Value>,
    /// Its tool set (FCam 0.39 on).
    #[serde(default)]
    pub tools: Vec<ToolRow>,
}

/// Where tools are kept: a job, a machine's tool set, or the personal library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolOwner {
    Job(String),
    Machine(String),
    Library,
}

impl ToolOwner {
    /// What a menu says of it.
    pub fn label(&self) -> String {
        match self {
            ToolOwner::Job(j) => t!("Job “{name}”", name = j),
            ToolOwner::Machine(m) => t!("Machine “{name}”", name = m),
            ToolOwner::Library => t!("tool library").to_owned(),
        }
    }

    /// Every place tools can be copied to in `overview`: its jobs, its machines and the library.
    pub fn all(overview: &Overview) -> Vec<ToolOwner> {
        let jobs = overview.jobs.iter().filter(|j| j.error.is_none()).map(|j| ToolOwner::Job(j.name.clone()));
        let machines = overview.machines.machines.iter().map(|m| ToolOwner::Machine(m.name.clone()));
        jobs.chain(machines).chain([ToolOwner::Library]).collect()
    }
}

/// The overview from an `overview` result; an older FCam (no `data`) or another format is said.
pub fn parse(result: &Value) -> Result<Overview, String> {
    let Some(data) = result.get("data") else {
        return Err(t!("this FCam gives no tree data: install FCam 0.26 or newer").to_owned());
    };
    let mut overview: Overview = serde_json::from_value(data.clone()).map_err(|e| t!("tree data not readable: {e}", e = e))?;
    overview.program_inputs = json!({"jobs": data["jobs"], "library": data["library"], "machines": data["machines"]});
    if overview.format != FORMAT {
        return Err(t!("tree data in the wrong format `{format}`", format = overview.format));
    }
    if overview.version > VERSION {
        return Err(t!("tree data from a newer FCam (version {version}): update FCam-Fenster", version = overview.version));
    }
    // A paths reply names its display contract and the design revision it was planned from
    // (FCam 0.57 on). Refuse a newer/unknown contract and a mismatch before drawing anything;
    // an older reply without a contract stays readable (migration).
    let overview_design = overview.design.clone();
    if let Some(paths) = overview.paths.as_mut()
        && let Err(e) = paths.validate(overview_design.as_ref())
    {
        paths.error = Some(e);
        paths.operations.clear();
        paths.stock = None;
        paths.model = None;
        paths.model_error = None;
        paths.simulation = None;
        paths.points = 0;
    }
    // A simulated stock that fails its bounds is dropped and said so; the tree, the toolpaths and
    // the simulation's numbers still show. Nothing draws host indices it has not checked.
    if let Some(sim) = overview.paths.as_mut().and_then(|p| p.simulation.as_mut())
        && let Some(Err(e)) = sim.mesh.as_ref().map(StockMesh::validate)
    {
        sim.mesh = None;
        sim.warnings.push(e);
    }
    Ok(overview)
}

/// The body names `document.inspect` lists (as names or as rows with a `name`).
pub fn body_names(reply: &Value) -> Vec<String> {
    reply
        .get("bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|b| b.as_str().or_else(|| b.get("name").and_then(Value::as_str)).map(str::to_owned))
        .collect()
}

/// The part to show when nothing is selected: the first body of `names` that an operation of the
/// shown job names (`body`), else the first of `names`; none when the design has no body.
pub fn workpiece(overview: &Overview, names: &[String]) -> Option<String> {
    let job = overview.paths.as_ref().map(|p| p.job.as_str());
    let named = overview
        .jobs
        .iter()
        .filter(|j| Some(j.name.as_str()) == job)
        .flat_map(|j| &j.setups)
        .flat_map(|s| &s.operations)
        .filter_map(|o| o.form.get("body").and_then(Value::as_str))
        .find(|b| names.iter().any(|n| n == b));
    named.map(str::to_owned).or_else(|| names.first().cloned())
}

/// A new-job form with a name no job in this design uses, so `new` cannot replace one by default.
pub fn new_job_form(overview: &Overview) -> Value {
    let mut name = "job".to_owned();
    let mut n = 2u32;
    while overview.jobs.iter().any(|j| j.name == name) {
        name = format!("job-{n}");
        n = n.saturating_add(1);
    }
    json!({"job": name, "new": true})
}

/// A name for a copy of job `job` no job of the design has: `<job> Kopie`, then `<job> Kopie 2`, ...
pub fn free_job_name(overview: &Overview, job: &str) -> String {
    let taken = |name: &str| overview.jobs.iter().any(|j| j.name.eq_ignore_ascii_case(name));
    let mut name = t!("{job} copy", job = job);
    let mut n = 2u32;
    while taken(&name) {
        name = t!("{job} copy {n}", job = job, n = n);
        n = n.saturating_add(1);
    }
    name
}

/// A new setup in `job`, with the first free `Aufspannung N` name and the current setup's post.
pub fn new_setup_form(job: &Job) -> Value {
    let mut n = 1usize;
    let name = loop {
        let candidate = t!("Setup {n}", n = n);
        if !job.setups.iter().any(|s| s.name == candidate) {
            break candidate;
        }
        n = n.saturating_add(1);
    };
    let mut form = json!({"job": job.name, "name": name});
    let current = job.setups.iter().find(|s| s.current).or_else(|| job.setups.first());
    if let Some(current) = current
        && let Some(post) = current.form.get("post").cloned()
    {
        form["post"] = post;
    }
    form
}

/// A new operation's form for the job's current setup; the caller chooses the plugin entry.
pub fn new_operation_form(job: &Job) -> Value {
    json!({"job": job.name, "add": true})
}

/// A new operation's form with the job's tool `number` chosen, and the fields that tool's kind
/// needs (`model-bore`: the bore kind).
pub fn new_operation_form_with(job: &Job, number: u32, set: &serde_json::Map<String, Value>) -> Value {
    let mut form = new_operation_form(job);
    for (k, v) in set {
        form[k] = v.clone();
    }
    form["tool_number"] = json!(number);
    form
}

/// Whether a tool of `kind` suits an operation that cuts with `kinds`; an older FCam names no
/// kinds, and then every tool is offered.
pub fn suits(kinds: &[String], kind: &str) -> bool {
    kinds.is_empty() || kinds.iter().any(|k| k == kind)
}

/// The tool kinds a new operation of `entry` cuts with, each with the fields its form opens with.
pub fn new_tools<'a>(overview: &'a Overview, entry: &str) -> &'a [NewTool] {
    overview.new_operations.get(entry).map(Vec::as_slice).unwrap_or_default()
}

/// What a click asks FCam to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Open entry `entry`'s form in the app with `form`: an operation, a tool or a machine to
    /// change, or a new one.
    Edit {
        entry: String,
        form: Value,
    },
    /// Remove tool `number` from job `job`, or from the library when `job` is `None`.
    RemoveTool {
        job: Option<String>,
        number: u32,
    },
    /// Remove tool `number` from machine `machine`'s tool set.
    RemoveMachineTool {
        machine: String,
        number: u32,
    },
    /// Copy every tool of `from` (or tool `only`) to `to`, in place of tools under the same numbers.
    CopyTools {
        from: ToolOwner,
        to: ToolOwner,
        only: Option<u32>,
    },
    /// Give tool `from` of `owner` the number `to`; the operations cutting with it follow (FCam
    /// 0.39.4 on). The library stays as it is unless it is the owner.
    RenumberTool {
        owner: ToolOwner,
        from: u32,
        to: u32,
    },
    /// Add machine `name` as a copy of machine `from`, with its tool set.
    CopyMachine {
        from: String,
        name: String,
    },
    RemoveMachine {
        name: String,
    },
    Skip {
        job: String,
        setup: String,
        number: usize,
        skip: bool,
    },
    Move {
        job: String,
        setup: String,
        number: usize,
        to: usize,
    },
    Remove {
        job: String,
        setup: String,
        number: usize,
    },
    Current {
        job: String,
        setup: String,
    },
    /// Operation `number` cuts with the job's tool `tool` from now on.
    SetTool {
        job: String,
        setup: String,
        number: usize,
        tool: u32,
    },
    /// Delete the whole job from the design.
    DeleteJob {
        job: String,
    },
    /// Copy the whole job as a new job `name`.
    CopyJob {
        job: String,
        name: String,
    },
    /// Give the job the name `name`.
    RenameJob {
        job: String,
        name: String,
    },
    /// The job runs on machine `machine` of the machine list from now on; `None`: on none.
    SetMachine {
        job: String,
        machine: Option<String>,
    },
    /// The setup runs on machine `machine` from now on; `None`: on the job's.
    SetSetupMachine {
        job: String,
        setup: String,
        machine: Option<String>,
    },
    /// Write the setup's program into the `cam` folder.
    Post {
        job: String,
        setup: String,
    },
    /// Make the setup's program to look at, without writing it.
    Show {
        job: String,
        setup: String,
    },
}

impl Action {
    /// The FCam entry and its fields for an action that runs one; `None` for [`Action::Edit`],
    /// which opens a form instead.
    pub fn call(&self) -> Option<(&'static str, Value)> {
        Some(match self {
            Action::Edit { .. } => return None,
            Action::Skip { job, setup, number, skip } => {
                ("job", json!({"job": job, "setup": setup, "kind": if *skip { "skip" } else { "unskip" }, "number": number}))
            }
            Action::Move { job, setup, number, to } => ("job", json!({"job": job, "setup": setup, "kind": "move", "number": number, "to": to})),
            Action::Remove { job, setup, number } => ("job", json!({"job": job, "setup": setup, "kind": "remove", "number": number})),
            Action::Current { job, setup } => ("job", json!({"job": job, "setup": setup, "kind": "current"})),
            Action::SetTool { job, setup, number, tool } => {
                ("job", json!({"job": job, "setup": setup, "kind": "tool", "number": number, "tool": tool}))
            }
            Action::DeleteJob { job } => ("job", json!({"job": job, "kind": "delete"})),
            Action::CopyJob { job, name } => ("job", json!({"job": job, "kind": "copy", "name": name})),
            Action::RenameJob { job, name } => ("job", json!({"job": job, "kind": "rename_job", "name": name})),
            Action::SetMachine { job, machine } => ("job", json!({"job": job, "kind": "machine", "machine": machine.as_deref().unwrap_or_default()})),
            Action::SetSetupMachine { job, setup, machine } => {
                ("job", json!({"job": job, "setup": setup, "kind": "setup_machine", "machine": machine.as_deref().unwrap_or("job")}))
            }
            Action::RemoveMachineTool { machine, number } => {
                ("tool", json!({"ziel": "machine", "machine": machine, "number": number, "remove": true}))
            }
            Action::CopyTools { from, to, only } => {
                let mut fields = json!({"action": "copy"});
                match from {
                    ToolOwner::Job(j) => fields["from_job"] = json!(j),
                    ToolOwner::Machine(m) => fields["from_machine"] = json!(m),
                    ToolOwner::Library => {}
                }
                match to {
                    ToolOwner::Job(j) => {
                        fields["ziel"] = json!("job");
                        fields["job"] = json!(j);
                    }
                    ToolOwner::Machine(m) => {
                        fields["ziel"] = json!("machine");
                        fields["machine"] = json!(m);
                    }
                    ToolOwner::Library => fields["ziel"] = json!("library"),
                }
                if let Some(n) = only {
                    fields["only"] = json!(n);
                }
                ("tool", fields)
            }
            Action::RenumberTool { owner, from, to } => {
                let mut fields = json!({"action": "renumber", "number": from, "to_number": to});
                match owner {
                    ToolOwner::Job(j) => {
                        fields["ziel"] = json!("job");
                        fields["job"] = json!(j);
                    }
                    ToolOwner::Machine(m) => {
                        fields["ziel"] = json!("machine");
                        fields["machine"] = json!(m);
                    }
                    ToolOwner::Library => fields["ziel"] = json!("library"),
                }
                ("tool", fields)
            }
            Action::CopyMachine { from, name } => ("machine", json!({"name": name, "copy_from": from})),
            Action::Post { job, setup } => ("job", json!({"job": job, "setup": setup, "kind": "post", "save": true})),
            Action::Show { job, setup } => ("job", json!({"job": job, "setup": setup, "kind": "post", "save": false})),
            Action::RemoveTool { job: Some(job), number } => ("tool", json!({"job": job, "number": number, "remove": true})),
            Action::RemoveTool { job: None, number } => ("tool", json!({"ziel": "library", "number": number, "remove": true})),
            Action::RemoveMachine { name } => ("machine", json!({"name": name, "remove": true})),
        })
    }

    /// Whether the action changes the design (and so is sent with the revision it was made on).
    /// The library and the machine list are files in the `cam` folder, not the design.
    pub fn edits(&self) -> bool {
        match self {
            Action::CopyTools { to, .. } => matches!(to, ToolOwner::Job(_)),
            // A machine's tool takes the operations of the design's jobs on it along.
            Action::RenumberTool { owner, .. } => !matches!(owner, ToolOwner::Library),
            _ => !matches!(
                self,
                Action::Edit { .. }
                    | Action::Post { .. }
                    | Action::Show { .. }
                    | Action::RemoveTool { job: None, .. }
                    | Action::RemoveMachine { .. }
                    | Action::RemoveMachineTool { .. }
                    | Action::CopyMachine { .. }
            ),
        }
    }

    /// Whether the action may change the `cam` folder's lists, which send no design event: the
    /// window then looks again for a while (a form applied later in the app).
    pub fn touches_files(&self) -> bool {
        match self {
            Action::Edit { entry, .. } => entry == "tool" || entry == "machine",
            Action::RemoveTool { job: None, .. } | Action::RemoveMachine { .. } | Action::RemoveMachineTool { .. } | Action::CopyMachine { .. } => {
                true
            }
            Action::CopyTools { to, .. } => !matches!(to, ToolOwner::Job(_)),
            Action::RenumberTool { owner, .. } => !matches!(owner, ToolOwner::Job(_)),
            _ => false,
        }
    }

    /// What the status line says once it is done.
    pub fn done(&self, result: &Value) -> String {
        match self {
            Action::Edit { .. } => t!("form opened in SolidCraft").to_owned(),
            Action::Skip { number, skip: true, .. } => t!("operation {number} skipped", number = number),
            Action::Skip { number, skip: false, .. } => t!("operation {number} included again", number = number),
            Action::Move { number, to, .. } => t!("operation {number} moved to place {to}", number = number, to = to),
            Action::Remove { number, .. } => t!("operation {number} removed", number = number),
            Action::RemoveTool { job: Some(job), number } => t!("T{number} removed from job “{job}”", number = number, job = job),
            Action::RemoveTool { job: None, number } => t!("T{number} removed from the tool library", number = number),
            Action::RemoveMachine { name } => t!("machine “{name}” removed", name = name),
            Action::Current { setup, .. } => t!("“{setup}” is the current setup", setup = setup),
            Action::SetTool { number, tool, .. } => t!("operation {number} now cuts with T{tool}", number = number, tool = tool),
            Action::DeleteJob { job } => t!("job “{job}” deleted (Undo in SolidCraft brings it back)", job = job),
            Action::CopyJob { job, name } => t!("job “{job}” copied as “{name}”", job = job, name = name),
            Action::RenameJob { job, name } => t!("job “{job}” is now called “{name}”", job = job, name = name),
            Action::SetMachine { job, machine: Some(m) } => {
                t!("job “{job}” now runs on “{machine}”; every setup posts for its control", job = job, machine = m)
            }
            Action::SetMachine { job, machine: None } => t!("job “{job}” has no machine any more", job = job),
            Action::SetSetupMachine { setup, machine: Some(m), .. } => {
                t!("“{setup}” now runs on “{machine}”, with its control and its tool set", setup = setup, machine = m)
            }
            Action::SetSetupMachine { setup, machine: None, .. } => t!("“{setup}” runs on the job's machine again", setup = setup),
            Action::RemoveMachineTool { machine, number } => {
                t!("T{number} removed from the tool set of “{machine}”", number = number, machine = machine)
            }
            Action::CopyTools { from, to, only } => {
                let what = match only {
                    Some(n) => format!("T{n}"),
                    None => match result.get("copied").and_then(Value::as_array) {
                        Some(list) => t!("{n} tools", n = list.len()),
                        None => t!("the tools").to_owned(),
                    },
                };
                t!("{what} copied from {from} to {to}", what = what, from = from.label(), to = to.label())
            }
            Action::CopyMachine { from, name } => t!("machine “{name}” added as a copy of “{from}”", name = name, from = from),
            Action::RenumberTool { owner, from, to } => {
                let ops = result.pointer("/renumbered/operations").and_then(Value::as_array).map_or(0, Vec::len);
                let follow = match ops {
                    0 => String::new(),
                    1 => t!(", 1 operation changed").to_owned(),
                    n => t!(", {n} operations changed", n = n),
                };
                t!("{owner}: T{from} is now T{to}{follow}", owner = owner.label(), from = from, to = to, follow = follow)
            }
            Action::Show { .. } => match result.get("gcode").and_then(Value::as_array) {
                Some(lines) => t!("program made ({n} lines), not saved", n = lines.len()),
                None => t!("program made, not saved").to_owned(),
            },
            Action::Post { .. } => match result.get("file").and_then(Value::as_str) {
                Some(file) => {
                    // FCam 0.29 on writes the setup sheet beside it.
                    let sheet = match (result.get("sheet").and_then(Value::as_str), result.get("sheet_note").and_then(Value::as_str)) {
                        (Some(sheet), _) => t!(", setup sheet cam/{sheet}", sheet = sheet),
                        (None, Some(note)) => format!("; {note}"),
                        (None, None) => String::new(),
                    };
                    let machine = match (result.get("machine_file").and_then(Value::as_str), result.get("machine_note").and_then(Value::as_str)) {
                        (Some(copy), _) => t!(", also cam/{copy}", copy = copy),
                        (None, Some(note)) => format!("; {note}"),
                        (None, None) => String::new(),
                    };
                    t!("program written: cam/{file}{sheet}{machine}", file = file, sheet = sheet, machine = machine)
                }
                None => {
                    let note = result.get("file_note").and_then(Value::as_str).unwrap_or(t!("not written into the folder"));
                    t!("program made, but {note}", note = note)
                }
            },
        }
    }
}

#[cfg(test)]
mod tests;

/// The machine named `typed` (any case), and the others whose name contains it, for the
/// machines' name field. Nothing typed: no exact one, and every machine is similar.
pub fn machine_matches<'a>(machines: &'a [MachineRow], typed: &str) -> (Option<&'a MachineRow>, Vec<&'a MachineRow>) {
    let typed = typed.trim().to_lowercase();
    let exact = machines.iter().find(|m| !typed.is_empty() && m.name.to_lowercase() == typed);
    let similar = machines.iter().filter(|m| exact.is_none_or(|e| e.name != m.name) && m.name.to_lowercase().contains(&typed)).collect();
    (exact, similar)
}

/// The form "Neue Maschine" opens: the named machine's own, when there is one; else the typed
/// name alone (an empty form when nothing is typed).
pub fn machine_form_for(machines: &[MachineRow], typed: &str) -> Value {
    match machine_matches(machines, typed).0 {
        Some(MachineRow { form: Some(form), .. }) => form.clone(),
        _ if typed.trim().is_empty() => serde_json::json!({}),
        _ => serde_json::json!({"name": typed.trim()}),
    }
}
