//! The window's background thread: keeps a connection to SolidCraft, reloads the tree when the
//! design changes, and runs the clicked actions one after the other. The UI thread only sends
//! [`Request`]s and draws the [`Update`]s it gets back, so a slow call never blocks the window.

use crate::control::{Connection, Fcam, control_dir, find_port, read_token};
use crate::model::{self, Action, Overview};
use serde_json::json;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// How often the worker looks for SolidCraft again while it has none.
const RETRY: Duration = Duration::from_secs(2);

pub enum Request {
    Refresh,
    Act(Action),
    /// The event connection of generation `n` ended: the app closed or restarted.
    Lost(u64),
}

pub enum Update {
    Connected(u16),
    Disconnected(String),
    Data(Box<Overview>),
    Message { ok: bool, text: String },
    Busy(bool),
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
    loop {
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
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // Everything queued now, in order; refreshes folded into one at the end.
        let mut batch = vec![first];
        batch.extend(requests.try_iter());
        let mut refresh = false;
        for request in batch {
            match request {
                Request::Refresh => refresh = true,
                Request::Lost(g) if g == generation => {
                    fcam = None;
                    design = None;
                }
                Request::Lost(_) => {}
                Request::Act(action) => {
                    let Some(f) = fcam.as_mut() else {
                        send(Update::Message { ok: false, text: "keine Verbindung zu SolidCraft".to_owned() });
                        continue;
                    };
                    send(Update::Busy(true));
                    let outcome = act(f, &action, design.as_ref());
                    send(Update::Busy(false));
                    match outcome {
                        Ok(text) => send(Update::Message { ok: true, text }),
                        Err(e) => {
                            if lost(&e) {
                                fcam = None;
                            }
                            send(Update::Message { ok: false, text: explain(&e) });
                        }
                    }
                    refresh = true;
                }
            }
        }
        if refresh && let Some(f) = fcam.as_mut() {
            match f.run("overview", json!({"data": true}), None).and_then(|r| model::parse(&r)) {
                Ok(overview) => {
                    design = overview.design.clone();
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

/// The request connection, the event connection (already subscribed) and the port.
fn connect(port: Option<u16>) -> Result<(Connection, Connection, u16), String> {
    let dir = control_dir().ok_or_else(|| "kein Ordner für SolidCrafts Steuerdateien".to_owned())?;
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

fn act(f: &mut Fcam, action: &Action, design: Option<&serde_json::Value>) -> Result<String, String> {
    match action {
        Action::Edit { entry, form } => f.open_form(entry, form).map(|r| action.done(&r)),
        _ => {
            let params = action.job_params().ok_or_else(|| "keine Job-Aktion".to_owned())?;
            let expected = if action.edits() { design } else { None };
            f.run("job", params, expected).map(|r| action.done(&r))
        }
    }
}

/// Whether an error means the connection is gone.
fn lost(e: &str) -> bool {
    e.starts_with("Verbindung verloren") || e.starts_with("SolidCraft hat die Verbindung geschlossen")
}

/// The status line's text for an error from the app or FCam.
pub fn explain(e: &str) -> String {
    if e.contains("stale_revision") {
        return "Die Konstruktion hat sich inzwischen geändert: der Baum ist neu geladen, bitte noch einmal klicken".to_owned();
    }
    e.strip_prefix("FCam: ").unwrap_or(e).to_owned()
}
