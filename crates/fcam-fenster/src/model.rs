//! The overview's data as FCam 0.26 gives it (`overview` with `data: true`, format
//! `fcam-overview` version 1), and the job actions the window sends back.

use serde::Deserialize;
use serde_json::{Value, json};

pub const FORMAT: &str = "fcam-overview";
pub const VERSION: u32 = 1;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Overview {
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
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Setup {
    pub name: String,
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub about: Vec<String>,
    #[serde(default)]
    pub operations: Vec<Operation>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Operation {
    pub number: usize,
    pub name: String,
    pub entry: String,
    pub tool: u64,
    #[serde(default)]
    pub skip: bool,
    #[serde(default)]
    pub detail: String,
    /// The fields the entry's form opens with to change it in place.
    #[serde(default)]
    pub form: Value,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct ToolRow {
    pub number: u32,
    #[serde(default)]
    pub kind: String,
    pub line: String,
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
}

/// The overview from an `overview` result; an older FCam (no `data`) or another format is said.
pub fn parse(result: &Value) -> Result<Overview, String> {
    let Some(data) = result.get("data") else {
        return Err("dieses FCam liefert keine Baumdaten: FCam 0.26 oder neuer installieren".to_owned());
    };
    let overview: Overview = serde_json::from_value(data.clone()).map_err(|e| format!("Baumdaten unlesbar: {e}"))?;
    if overview.format != FORMAT {
        return Err(format!("Baumdaten im falschen Format `{}`", overview.format));
    }
    if overview.version > VERSION {
        return Err(format!("Baumdaten von einem neueren FCam (Version {}): FCam-Fenster erneuern", overview.version));
    }
    Ok(overview)
}

/// What a click asks FCam to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Open the operation's form in the app.
    Edit {
        entry: String,
        form: Value,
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
    /// Write the setup's program into the `cam` folder.
    Post {
        job: String,
        setup: String,
    },
}

impl Action {
    /// The `job` entry's fields for an action that edits or posts; `None` for [`Action::Edit`].
    pub fn job_params(&self) -> Option<Value> {
        Some(match self {
            Action::Edit { .. } => return None,
            Action::Skip { job, setup, number, skip } => {
                json!({"job": job, "setup": setup, "kind": if *skip { "skip" } else { "unskip" }, "number": number})
            }
            Action::Move { job, setup, number, to } => json!({"job": job, "setup": setup, "kind": "move", "number": number, "to": to}),
            Action::Remove { job, setup, number } => json!({"job": job, "setup": setup, "kind": "remove", "number": number}),
            Action::Current { job, setup } => json!({"job": job, "setup": setup, "kind": "current"}),
            Action::Post { job, setup } => json!({"job": job, "setup": setup, "kind": "post", "save": true}),
        })
    }

    /// Whether the action changes the design (and so is sent with the revision it was made on).
    pub fn edits(&self) -> bool {
        !matches!(self, Action::Edit { .. } | Action::Post { .. })
    }

    /// What the status line says once it is done.
    pub fn done(&self, result: &Value) -> String {
        match self {
            Action::Edit { .. } => "Formular in SolidCraft geöffnet".to_owned(),
            Action::Skip { number, skip: true, .. } => format!("Bearbeitung {number} übersprungen"),
            Action::Skip { number, skip: false, .. } => format!("Bearbeitung {number} wieder dabei"),
            Action::Move { number, to, .. } => format!("Bearbeitung {number} an Stelle {to}"),
            Action::Remove { number, .. } => format!("Bearbeitung {number} entfernt"),
            Action::Current { setup, .. } => format!("„{setup}“ ist die aktuelle Aufspannung"),
            Action::Post { .. } => match result.get("file").and_then(Value::as_str) {
                Some(file) => format!("Programm geschrieben: cam/{file}"),
                None => {
                    let note = result.get("file_note").and_then(Value::as_str).unwrap_or("nicht in den Ordner geschrieben");
                    format!("Programm erzeugt, aber {note}")
                }
            },
        }
    }
}

#[cfg(test)]
mod tests;
