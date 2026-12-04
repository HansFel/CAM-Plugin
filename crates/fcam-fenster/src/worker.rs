//! The window's background thread: keeps a connection to SolidCraft, reloads the tree when the
//! design changes, and runs the clicked actions one after the other. The UI thread only sends
//! [`Request`]s and draws the [`Update`]s it gets back, so a slow call never blocks the window.

use crate::control::{Connection, Fcam, control_dir, find_port, read_token};
use crate::model::{self, Action, Overview};
use crate::program::Program;
use crate::t;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// How often the worker looks for SolidCraft again while it has none, and looks at the `cam`
/// folder's lists again while it watches them.
const RETRY: Duration = Duration::from_secs(2);
/// How long the worker watches the tool library and the machine list after a click that may
/// change them: a form applied in the app writes the file and sends no design event.
const WATCH_FILES: Duration = Duration::from_secs(180);

/// The setup whose toolpaths the window shows.
#[derive(Clone, Debug, PartialEq)]
pub struct PathsFor {
    pub job: String,
    pub setup: String,
}

pub enum Request {
    Refresh,
    /// Show this setup's toolpaths from now on (with every reload), or none.
    ShowPaths(Option<PathsFor>),
    /// Ask for the material-removal simulation of the shown paths with every reload, or not.
    Simulate(bool),
    Act(Action),
    /// Actions run one after the other, each against the design as the one before left it; a
    /// step that fails ends the chain (e.g. bring a tool into the job, then choose it).
    Chain(Vec<Action>),
    /// The event connection of generation `n` ended: the app closed or restarted.
    Lost(u64),
}

pub enum Update {
    Connected(u16),
    Disconnected(String),
    Data(Box<Overview>),
    Message {
        ok: bool,
        text: String,
    },
    Busy(bool),
    /// The paths are not shown any more (the installed FCam has none).
    PathsOff,
    /// The simulation is on or off now: off again when the installed FCam cannot simulate.
    Simulation(bool),
    /// A setup's program, made or written.
    Program(Box<Program>),
    /// The installed FCam plugin's version; none while unknown or not connected.
    Plugin(Option<String>),
}

/// Runs until the window is closed (the request channel ends).
pub fn run(port: Option<u16>, requests: Receiver<Request>, again: Sender<Request>, updates: Sender<Update>, repaint: impl Fn() + Send + 'static) {
    let send = |u: Update| {
        let _ = updates.send(u);
        repaint();
    };
    let mut fcam: Option<Fcam> = None;
    let mut generation = 0u64;
    let mut design = None;
    let mut last_problem = String::new();
    let mut shown: Option<Overview> = None;
    let mut watch_files_until: Option<Instant> = None;
    let mut paths_for: Option<PathsFor> = None;
    let mut meshes = MeshCache::default();
    let mut simulate = false;
    let mut plugin: Option<String> = None;
    loop {
        // The installed FCam's version, known after the first call and again after a reinstall.
        let now = fcam.as_ref().and_then(|f| f.installed().map(str::to_owned));
        if now != plugin {
            plugin = now;
            send(Update::Plugin(plugin.clone()));
        }
        if fcam.is_none() {
            match connect(port) {
                Ok((conn, events, p)) => {
                    generation += 1;
                    watch(events, generation, again.clone());
                    fcam = Some(Fcam::new(conn));
                    last_problem.clear();
                    send(Update::Connected(p));
                    let _ = again.send(Request::Refresh);
                }
                Err(e) => {
                    if e != last_problem {
                        send(Update::Disconnected(e.clone()));
                        last_problem = e;
                    }
                }
            }
        }
        let first = match requests.recv_timeout(RETRY) {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) => {
                // Quietly: a changed tree is shown, an unchanged one or an error is not.
                let mut model_refreshed = false;
                if watch_files_until.is_some_and(|t| Instant::now() < t)
                    && let Some(f) = fcam.as_mut()
                    && let Ok(mut overview) = f.run("overview", overview_params(paths_for.as_ref(), simulate), None).and_then(|r| model::parse(&r))
                {
                    let unchanged = shown.as_ref().is_some_and(|before| {
                        let mut before = before.clone();
                        if let Some(paths) = before.paths.as_mut() {
                            paths.model = None;
                            paths.model_error = None;
                        }
                        before == overview
                    });
                    if !unchanged {
                        load_model(f, &mut meshes, &mut overview);
                        model_refreshed = true;
                        design = overview.design.clone();
                        shown = Some(overview.clone());
                        send(Update::Data(Box::new(overview)));
                    }
                }
                if paths_for.is_some()
                    && !model_refreshed
                    && let Some(f) = fcam.as_mut()
                {
                    let mut latest = shown.clone();
                    if let Some(o) = latest.as_mut() {
                        load_model(f, &mut meshes, o);
                        if latest != shown {
                            shown = latest.clone();
                            if let Some(o) = latest {
                                send(Update::Data(Box::new(o)));
                            }
                        }
                    }
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // Everything queued now, in order; refreshes folded into one at the end.
        let mut batch: VecDeque<Request> = VecDeque::from([first]);
        batch.extend(requests.try_iter());
        let mut refresh = false;
        while let Some(request) = batch.pop_front() {
            // An action, and the steps of a chain still to come after it.
            let (action, rest) = match request {
                Request::Refresh => {
                    refresh = true;
                    continue;
                }
                Request::ShowPaths(p) => {
                    paths_for = p;
                    refresh = true;
                    continue;
                }
                Request::Simulate(enabled) => {
                    simulate = enabled;
                    refresh = true;
                    continue;
                }
                Request::Lost(g) => {
                    if g == generation {
                        fcam = None;
                        design = None;
                    }
                    continue;
                }
                Request::Act(action) => (action, Vec::new()),
                Request::Chain(mut steps) if !steps.is_empty() => {
                    let first = steps.remove(0);
                    (first, steps)
                }
                Request::Chain(_) => continue,
            };
            let Some(f) = fcam.as_mut() else {
                send(Update::Message { ok: false, text: t!("no connection to SolidCraft").to_owned() });
                continue;
            };
            if action.touches_files() {
                watch_files_until = Some(Instant::now() + WATCH_FILES);
            }
            send(Update::Busy(true));
            let outcome = act(f, &action, design.as_ref());
            send(Update::Busy(false));
            // The next step of a chain runs only after this one went through, against the
            // design as this step left it (its new revision, read again).
            if outcome.is_ok() && !rest.is_empty() {
                if let Ok(o) = f.run("overview", overview_params(None, false), None).and_then(|r| model::parse(&r)) {
                    design = o.design.clone();
                }
                batch.push_front(Request::Chain(rest));
            }
            match outcome {
                Ok((mut text, reply)) => {
                    let mut ok = true;
                    // FCam's warnings (a drill that only pre-drills its holes) stand out.
                    let notes = warnings(&reply);
                    if !notes.is_empty() {
                        ok = false;
                        text.push_str(&t!(" — warning: {notes}", notes = notes.join("; ")));
                    }
                    if let Action::Show { job, setup } | Action::Post { job, setup } = &action
                        && let Some(program) = Program::from_reply(job, setup, &reply)
                    {
                        // A machine with a whole folder path: FCam wrote into `cam`, the
                        // window also writes the program and its sheet into that folder.
                        if matches!(action, Action::Post { .. })
                            && reply.get("file").is_some()
                            && let Some(folder) = &program.machine_folder
                        {
                            match crate::program::write_to(&program, folder) {
                                Ok(what) => text.push_str(&t!("; also {what}", what = what)),
                                Err(e) => {
                                    ok = false;
                                    text.push_str(&t!("; machine folder: {e}", e = e));
                                }
                            }
                        }
                        send(Update::Program(Box::new(program)));
                    }
                    send(Update::Message { ok, text });
                }
                Err(e) => {
                    if lost(&e) {
                        fcam = None;
                    }
                    send(Update::Message { ok: false, text: explain(&e) });
                }
            }
            refresh = true;
        }
        if refresh && let Some(f) = fcam.as_mut() {
            if paths_for.is_some() {
                send(Update::Busy(true));
            }
            let mut loaded = f.run("overview", overview_params(paths_for.as_ref(), simulate), None).and_then(|r| model::parse(&r));
            // An FCam before 0.33 refuses `paths.simulate`: drop only the simulation, before the
            // check below would read the same refusal as "no paths" and close the whole view.
            if let Err(e) = &loaded
                && simulate
                && e.contains("simulate")
            {
                simulate = false;
                send(Update::Simulation(false));
                send(Update::Message {
                    ok: false,
                    text: t!("This FCam has no material removal simulation yet (from 0.33 on); the toolpaths stay visible").to_owned(),
                });
                loaded = f.run("overview", overview_params(paths_for.as_ref(), false), None).and_then(|r| model::parse(&r));
            }
            if paths_for.is_some() {
                send(Update::Busy(false));
            }
            // An FCam before 0.28 refuses the field: the tree still shows, without the paths.
            if let Err(e) = &loaded
                && paths_for.is_some()
                && e.contains("paths")
            {
                paths_for = None;
                send(Update::Message { ok: false, text: t!("The toolpath view needs FCam 0.28 or newer").to_owned() });
                send(Update::PathsOff);
                loaded = f.run("overview", overview_params(None, false), None).and_then(|r| model::parse(&r));
            }
            match loaded {
                Ok(overview) => {
                    let mut overview = overview;
                    load_model(f, &mut meshes, &mut overview);
                    design = overview.design.clone();
                    shown = Some(overview.clone());
                    send(Update::Data(Box::new(overview)));
                }
                Err(e) => {
                    if lost(&e) {
                        fcam = None;
                        design = None;
                    }
                    send(Update::Message { ok: false, text: explain(&e) });
                }
            }
        }
    }
}

/// The overview's fields: the tree as data, and the toolpaths of `paths` when the window shows them.
/// `simulate` is sent only when on: an FCam before the simulation (0.28 to 0.32) refuses the
/// unknown field, and its toolpath view must keep working unchanged while the box is off.
pub fn overview_params(paths: Option<&PathsFor>, simulate: bool) -> Value {
    match paths {
        Some(p) if simulate => json!({"data": true, "paths": {"job": p.job, "setup": p.setup, "simulate": true}}),
        Some(p) => json!({"data": true, "paths": {"job": p.job, "setup": p.setup}}),
        None => json!({"data": true}),
    }
}

/// The last body mesh read, in its component's own coordinates, with the body and the design
/// revision it belongs to: the poll every two seconds asks only for the selection while neither
/// changed, not for the whole mesh again.
#[derive(Default)]
struct MeshCache {
    last: Option<(Option<Value>, String, model::BodyMesh)>,
    /// The design's body names at a revision, for the part shown when nothing is selected.
    bodies: Option<(Option<Value>, Vec<String>)>,
}

impl MeshCache {
    fn get(&mut self, f: &mut Fcam, design: Option<&Value>, body: &str) -> Result<model::BodyMesh, String> {
        if let Some((d, b, mesh)) = &self.last
            && d.as_ref() == design
            && b == body
        {
            return Ok(mesh.clone());
        }
        self.last = None;
        let reply = f.conn.call("command", json!({"command": "model.mesh", "params": {"body": body, "tolerance": 0.05}}))?;
        let mesh = model::BodyMesh::from_reply(&reply)?;
        self.last = Some((design.cloned(), body.to_owned(), mesh.clone()));
        Ok(mesh)
    }

    /// The design's body names, read again only when the design changed.
    fn bodies(&mut self, f: &mut Fcam, design: Option<&Value>) -> Result<Vec<String>, String> {
        if let Some((d, names)) = &self.bodies
            && d.as_ref() == design
        {
            return Ok(names.clone());
        }
        let reply = f.conn.call("command", json!({"command": "document.inspect", "params": {"bodies": "names", "timeline": false}}))?;
        let names = model::body_names(&reply);
        self.bodies = Some((design.cloned(), names.clone()));
        Ok(names)
    }
}

/// Refreshes only the selected body's display mesh. Selection is not part of the design revision,
/// so the worker also polls this while toolpaths are shown, without replanning the operations.
fn load_model(f: &mut Fcam, meshes: &mut MeshCache, overview: &mut Overview) {
    let Some(paths) = overview.paths.as_mut() else { return };
    paths.model = None;
    paths.model_error = None;
    let Some(frame) = paths.work_frame else {
        paths.model_error = Some(t!("this FCam version gives no work_frame for the model preview").to_owned());
        return;
    };
    let selection = f.conn.call("command", json!({"command": "selection.get", "params": {"detail": true}}));
    let selection = match selection {
        Ok(reply) => reply,
        Err(e) => {
            paths.model_error = Some(e);
            return;
        }
    };
    if model::assembly_selection(&selection) {
        paths.model_error = Some(t!("the model preview does not support assemblies yet; select a single part").to_owned());
        return;
    }
    // Nothing selected: the part the job's operations name, else the design's first body, so the
    // workpiece shows without a click in SolidCraft.
    let body = match model::selected_body(&selection) {
        Some(body) => body,
        None => match meshes.bodies(f, overview.design.as_ref()) {
            Ok(names) => match model::workpiece(overview, &names) {
                Some(body) => body,
                None => return,
            },
            Err(e) => {
                paths.model_error = Some(e);
                return;
            }
        },
    };
    let Some(paths) = overview.paths.as_mut() else { return };
    match meshes.get(f, overview.design.as_ref(), &body) {
        Ok(mesh) => paths.model = Some(mesh.to_work(frame)),
        Err(e) => paths.model_error = Some(e),
    }
}

/// The request connection, the event connection (already subscribed) and the port.
fn connect(port: Option<u16>) -> Result<(Connection, Connection, u16), String> {
    let dir = control_dir().ok_or_else(|| t!("no folder for SolidCraft's control files").to_owned())?;
    let port = find_port(&dir, port)?;
    let token = read_token(&dir, port)?;
    let mut conn = Connection::open(port, token.clone())?;
    conn.call("control.running", json!({}))?;
    let mut events = Connection::open(port, token)?;
    events.call("control.subscribe", json!({}))?;
    events.wait_forever()?;
    Ok((conn, events, port))
}

/// Follows `design.changed` on its own thread and asks for a refresh after each.
fn watch(mut events: Connection, generation: u64, again: Sender<Request>) {
    std::thread::spawn(move || {
        loop {
            match events.next_event() {
                Ok(e) if e.get("event").and_then(|v| v.as_str()) == Some("design.changed") => {
                    if again.send(Request::Refresh).is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(_) => {
                    let _ = again.send(Request::Lost(generation));
                    return;
                }
            }
        }
    });
}

/// Runs `action`: the status line's text and FCam's reply.
fn act(f: &mut Fcam, action: &Action, design: Option<&serde_json::Value>) -> Result<(String, Value), String> {
    let reply = match action {
        Action::Edit { entry, form } => f.open_form(entry, form)?,
        _ => {
            let (entry, params) = action.call().ok_or_else(|| t!("not an FCam action").to_owned())?;
            let expected = if action.edits() { design } else { None };
            f.run(entry, params, expected)?
        }
    };
    Ok((action.done(&reply), reply))
}

/// The `warnings` of an FCam reply, if it has any.
pub fn warnings(reply: &Value) -> Vec<&str> {
    reply.get("warnings").and_then(Value::as_array).map(|w| w.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
}

/// Whether an error means the connection is gone.
fn lost(e: &str) -> bool {
    e.starts_with(t!("connection lost")) || e.starts_with(t!("SolidCraft closed the connection"))
}

/// The status line's text for an error from the app or FCam.
pub fn explain(e: &str) -> String {
    if e.contains("stale_revision") {
        return t!("The design has changed meanwhile: the tree is reloaded, please click again").to_owned();
    }
    e.strip_prefix("FCam: ").unwrap_or(e).to_owned()
}

#[cfg(test)]
mod tests {
    use super::warnings;
    use serde_json::json;

    #[test]
    fn a_replys_warnings_are_read_and_none_is_none() {
        assert_eq!(warnings(&json!({"warnings": ["Vorbohren: T3 Ø6", 7, "zweite"]})), vec!["Vorbohren: T3 Ø6", "zweite"]);
        assert!(warnings(&json!({"job": "Platte"})).is_empty());
    }
}
