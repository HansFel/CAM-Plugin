//! SolidCraft's control channel, as the FCam window uses it: find the running app's port and
//! token, send one-line JSON requests and read their replies, and follow `design.changed`.
//!
//! The protocol is SolidCraft's (`docs/control-protocol.md`): each request is one line
//! `{"id", "method", "params"}`, the first on a connection also carries the launch's `token`;
//! each reply is one line `{"id", "ok", "result"}` or `{"id", "ok": false, "error"}`. A connection
//! that sent `control.subscribe` also gets event lines `{"event", "params"}` without an id.

use crate::t;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The plugin id FCam is installed under.
pub const PLUGIN: &str = "fcam";
/// The longest a request may take before the window gives up on it (a long post, say).
const REPLY_TIMEOUT: Duration = Duration::from_secs(300);

/// Where SolidCraft keeps its control files (`PORT.token`, `current.port`) on this system.
pub fn control_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("FCAM_CONTROL_DIR") {
        return Some(PathBuf::from(dir));
    }
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| Path::new(&d).join("SolidCraft").join("control"))
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| Path::new(&h).join("Library/Application Support/SolidCraft/control"))
    } else {
        let data =
            std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")));
        data.map(|d| d.join("solidcraft").join("control"))
    }
}

/// The port to talk to: the one given (`--port`), else the one the most recently started app
/// wrote to `current.port`.
pub fn find_port(dir: &Path, given: Option<u16>) -> Result<u16, String> {
    if let Some(port) = given {
        return Ok(port);
    }
    let text = std::fs::read_to_string(dir.join("current.port"))
        .map_err(|_| t!("no running SolidCraft found (Preferences › Assistant › “Let AI agents connect” must be on)").to_owned())?;
    parse_port(&text)
}

pub fn parse_port(text: &str) -> Result<u16, String> {
    text.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| t!("`current.port` names no port: {text}", text = format!("{:?}", text.trim())))
}

/// The launch's token for `port`: `SOLIDCRAFT_CONTROL_TOKEN`, else the token file.
pub fn read_token(dir: &Path, port: u16) -> Result<String, String> {
    if let Ok(token) = std::env::var("SOLIDCRAFT_CONTROL_TOKEN") {
        return Ok(token.trim().to_owned());
    }
    let path = dir.join(format!("{port}.token"));
    let token = std::fs::read_to_string(&path).map_err(|e| t!("token `{path}` not readable: {e}", path = path.display(), e = e))?;
    let token = token.trim().to_owned();
    if token.is_empty() { Err(t!("token `{path}` is empty", path = path.display())) } else { Ok(token) }
}

/// One authenticated connection. Requests go one at a time; event lines that arrive while
/// waiting for a reply are kept for [`Connection::next_event`].
pub struct Connection {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    token: Option<String>,
    next_id: u64,
    events: Vec<Value>,
}

impl Connection {
    pub fn open(port: u16, token: String) -> Result<Connection, String> {
        let stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| t!("SolidCraft on port {port} not reachable: {e}", port = port, e = e))?;
        stream.set_read_timeout(Some(REPLY_TIMEOUT)).map_err(|e| e.to_string())?;
        let writer = stream.try_clone().map_err(|e| e.to_string())?;
        Ok(Connection { reader: BufReader::new(stream), writer, token: Some(token), next_id: 1, events: Vec::new() })
    }

    /// Sends `method` with `params` and waits for its reply: the `result`, or the app's error.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let mut request = json!({"id": id, "method": method, "params": params});
        if let Some(token) = self.token.take() {
            request["token"] = Value::String(token);
        }
        let mut line = request.to_string();
        line.push('\n');
        self.writer.write_all(line.as_bytes()).map_err(|e| t!("connection lost: {e}", e = e))?;
        loop {
            let msg = self.read_line()?;
            if msg.get("event").is_some() && msg.get("id").is_none() {
                self.events.push(msg);
                continue;
            }
            if msg.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            return reply_result(msg);
        }
    }

    /// The next event line: one kept from an earlier [`call`](Self::call), else the next line read.
    pub fn next_event(&mut self) -> Result<Value, String> {
        if !self.events.is_empty() {
            return Ok(self.events.remove(0));
        }
        loop {
            let msg = self.read_line()?;
            if msg.get("event").is_some() {
                return Ok(msg);
            }
        }
    }

    /// No time limit on reading, for a connection that only waits for events.
    pub fn wait_forever(&mut self) -> Result<(), String> {
        self.reader.get_ref().set_read_timeout(None).map_err(|e| e.to_string())
    }

    fn read_line(&mut self) -> Result<Value, String> {
        let mut line = String::new();
        let n = self.reader.read_line(&mut line).map_err(|e| t!("connection lost: {e}", e = e))?;
        if n == 0 {
            return Err(t!("SolidCraft closed the connection").to_owned());
        }
        serde_json::from_str(&line).map_err(|e| t!("unreadable reply from SolidCraft: {e}", e = e))
    }
}

/// A reply line's `result`, or its `error` as the message.
pub fn reply_result(msg: Value) -> Result<Value, String> {
    if msg.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(msg.get("result").cloned().unwrap_or(Value::Null))
    } else {
        let error =
            msg.get("error").map(|e| e.as_str().map_or_else(|| e.to_string(), str::to_owned)).unwrap_or_else(|| t!("unknown error").to_owned());
        Err(error)
    }
}

/// FCam's entries over the channel: the installed package's approval, then `fcam.<entry>` calls.
pub struct Fcam {
    pub conn: Connection,
    approval: Option<String>,
    /// The installed FCam's version (`plugin_version` of the same reply), once asked.
    installed: Option<String>,
}

impl Fcam {
    pub fn new(conn: Connection) -> Fcam {
        Fcam { conn, approval: None, installed: None }
    }

    /// The installed FCam plugin's version, as the app last named it.
    pub fn installed(&self) -> Option<&str> {
        self.installed.as_deref()
    }

    /// The approval of the FCam package installed now (`plugin.tools`), asked once and again
    /// after a refusal (FCam replaced while the window is open).
    fn approval(&mut self) -> Result<String, String> {
        if let Some(a) = &self.approval {
            return Ok(a.clone());
        }
        let reply = self.conn.call("command", json!({"command": "plugin.tools", "params": {"name": format!("{PLUGIN}.overview")}}))?;
        let approval = approval_of(&reply)?;
        self.approval = Some(approval.clone());
        self.installed = version_of(&reply);
        Ok(approval)
    }

    /// Runs entry `entry` with `params`; with `expected` the app refuses an edit when the design
    /// is no longer at that revision. Returns the entry's own result.
    pub fn run(&mut self, entry: &str, params: Value, expected: Option<&Value>) -> Result<Value, String> {
        let first = self.run_once(entry, params.clone(), expected);
        match first {
            Err(e) if e.contains("approval") => {
                self.approval = None;
                self.run_once(entry, params, expected)
            }
            other => other,
        }
    }

    fn run_once(&mut self, entry: &str, params: Value, expected: Option<&Value>) -> Result<Value, String> {
        let approval = self.approval()?;
        let reply = match self.conn.call("command", entry_call(entry, &approval, params.clone(), expected)) {
            // SolidCraft 0.51 knows `fcam.<entry>` only in a design whose session has the package
            // registered; after a run from FCam's own dialog the active one may not. `plugin.run`
            // with the installed package's folder runs the same entry, approval and all.
            Err(e) if e.starts_with(&format!("unknown command `{PLUGIN}.")) => {
                let Some(folder) = installed_folder() else { return Err(e) };
                self.conn.call("command", folder_call(&folder, entry, &approval, params, expected))?
            }
            other => other?,
        };
        Ok(reply.get("result").cloned().unwrap_or(reply))
    }

    /// Opens entry `entry`'s form in the app with `form` (an operation's stored fields), as the
    /// app's own "edit" does: `ui.start` `plugin.edit`.
    pub fn open_form(&mut self, entry: &str, form: &Value) -> Result<Value, String> {
        self.conn.call("ui.start", json!({"command": "plugin.edit", "params": {"plugin": PLUGIN, "entry": entry, "params": form}}))
    }
}

/// The `command` request that runs FCam entry `entry`.
pub fn entry_call(entry: &str, approval: &str, params: Value, expected: Option<&Value>) -> Value {
    let mut inner = json!({"approval": approval, "params": params});
    if let Some(design) = expected {
        inner["expected_design"] = design.clone();
    }
    json!({"command": format!("{PLUGIN}.{entry}"), "params": inner})
}

/// The `command` request that runs FCam entry `entry` as `plugin.run` from the package `folder`.
pub fn folder_call(folder: &str, entry: &str, approval: &str, params: Value, expected: Option<&Value>) -> Value {
    let mut inner = json!({"path": folder, "approval": approval, "entry": entry, "params": params});
    if let Some(design) = expected {
        inner["expected_design"] = design.clone();
    }
    json!({"command": "plugin.run", "params": inner})
}

/// The folder SolidCraft installs FCam into: `SOLIDCRAFT_PLUGINS_DIR`, else
/// `%LOCALAPPDATA%\SolidCraft\plugins`, with `fcam` in it.
fn installed_folder() -> Option<String> {
    let dir = std::env::var_os("SOLIDCRAFT_PLUGINS_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|d| std::path::Path::new(&d).join("SolidCraft").join("plugins")))?;
    Some(dir.join(PLUGIN).to_string_lossy().into_owned())
}
/// The plugin's version in a `plugin.tools` reply (`plugin_version`, SolidCraft 0.45 on).
pub fn version_of(reply: &Value) -> Option<String> {
    reply
        .get("tools")
        .and_then(Value::as_array)
        .and_then(|tools| tools.iter().find_map(|t| t.get("plugin_version").and_then(Value::as_str)))
        .map(str::to_owned)
}

/// The approval in a `plugin.tools` reply for one tool.
pub fn approval_of(reply: &Value) -> Result<String, String> {
    reply
        .get("tools")
        .and_then(Value::as_array)
        .and_then(|tools| tools.iter().find_map(|t| t.get("approval").and_then(Value::as_str)))
        .map(str::to_owned)
        .ok_or_else(|| t!("FCam is not installed or not enabled in this SolidCraft").to_owned())
}

#[cfg(test)]
mod tests;
