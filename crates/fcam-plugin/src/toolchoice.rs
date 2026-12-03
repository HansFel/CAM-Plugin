//! The operation dialogs' tool dropdown (FCam 0.48.0): the field `tool` ("Werkzeug").
//!
//! SolidCraft 0.53 draws a dropdown only for a string field with fixed `oneOf` options, and a
//! dialog hook may only narrow them to an ordered subset; it cannot write option titles. So the
//! manifest offers "automatisch", "T1" … "T99" and "andere Nummer" once (`$defs/tool`), and the hook
//! narrows the list to the tools that suit the operation: the setup's own (its machine's tool set
//! and the job's), then those of the tool library. A line under the field names the chosen tool.
//! "andere Nummer" turns the number field `tool_number` on, for numbers over 99.
//!
//! The hook gets no folder grant, so it cannot read the library file. Each entry that reads the
//! library keeps a short copy of it in FCam's per-user settings (`user-storage@0.1`, [`mirror`]),
//! and the hook reads that copy. SolidCraft takes such writes only from edit entries; a read
//! entry's refused write leaves the copy as it was, for the next edit entry to bring up to date.
//!
//! The entry itself turns the field back into `tool_number` before anything else ([`apply`]), so
//! the job records the number as before and scripts that send `tool_number` work unchanged.

use fcam_core::Tool;
use serde_json::{Map, Value, json};

use crate::job::{self, JobFile};
use crate::library::ToolLibrary;
use crate::{EntryError, Host, refuse};

/// The dropdown field.
pub(crate) const FIELD: &str = "tool";
/// The number field behind it.
const NUMBER: &str = "tool_number";
/// "automatisch": a hole entry chooses its tool by planning with each candidate.
pub(crate) const AUTO: &str = "auto";
/// "andere Nummer": the number field counts.
pub(crate) const OTHER: &str = "other";
/// The highest number the dropdown offers.
pub(crate) const MAX_CHOICE: u32 = 99;
/// The entries that choose their own tool when none is named (`toolpick::CHOOSES`).
const CHOOSES: &[&str] = &["model-holes", "model-bore"];
/// The per-user settings key of the library copy.
pub(crate) const MIRROR_KEY: &str = "werkzeuge";
/// Most other suitable tools the hint names.
const MAX_NAMED: usize = 8;

/// Turns the dialog's `tool` into `tool_number`: a number stands for itself, "automatisch" leaves
/// the choice to the entry, "andere Nummer" keeps the number field. Without `tool` (a script) the
/// fields stay as they are.
pub(crate) fn apply(fields: &mut Map<String, Value>) -> Result<(), EntryError> {
    let Some(choice) = fields.remove(FIELD) else { return Ok(()) };
    match choice.as_str().map(str::trim) {
        None if choice.is_null() => Ok(()),
        Some(AUTO) => {
            fields.remove(NUMBER);
            Ok(())
        }
        Some(OTHER) => match fields.get(NUMBER) {
            Some(n) if !n.is_null() => Ok(()),
            _ => Err(refuse(NUMBER, "„andere Nummer“: die Werkzeugnummer eintragen")),
        },
        Some(text) => {
            let number: u32 = text.parse().ok().filter(|n| (1..=MAX_CHOICE).contains(n)).ok_or_else(|| {
                refuse(FIELD, format!("`{text}` ist keine Wahl dieses Felds; eine Nummer von 1 bis {MAX_CHOICE}, „automatisch“ oder „andere Nummer“"))
            })?;
            fields.insert(NUMBER.into(), json!(number));
            Ok(())
        }
        None => Err(refuse(FIELD, "die Werkzeugwahl ist ein Text")),
    }
}

/// What the dropdown shows for tool `number`: itself, or "andere Nummer" past [`MAX_CHOICE`].
pub(crate) fn choice_of(number: u64) -> String {
    match u32::try_from(number) {
        Ok(n) if (1..=MAX_CHOICE).contains(&n) => n.to_string(),
        _ => OTHER.to_owned(),
    }
}

/// An operation's form fields with the dropdown set to its recorded tool, so the form opens with
/// the tool the operation has.
pub(crate) fn with_choice(entry: &str, params: &mut Map<String, Value>) {
    let choice = match params.get(NUMBER).and_then(Value::as_u64) {
        Some(n) => choice_of(n),
        None if CHOOSES.contains(&entry) => AUTO.to_owned(),
        None => return,
    };
    params.insert(FIELD.into(), json!(choice));
}

/// The library as FCam keeps it in the per-user settings: what the dropdown needs of each tool.
fn short(lib: &ToolLibrary) -> String {
    let tools: Vec<Tool> = lib
        .tools
        .iter()
        .map(|t| {
            let mut t = t.clone();
            t.cutting.clear();
            t.holder = None;
            t.description = t.description.chars().take(60).collect();
            t
        })
        .collect();
    serde_json::to_string(&tools).unwrap_or_default()
}

/// Keeps the copy of `lib` in the per-user settings up to date. A refused write (a read entry, a
/// full store, a host without settings) changes nothing and is no error.
pub(crate) fn mirror(host: &mut dyn Host, lib: &ToolLibrary) {
    let text = short(lib);
    if host.user_get(MIRROR_KEY).ok().flatten().as_deref() != Some(text.as_str()) {
        let _ = host.user_set(MIRROR_KEY, &text);
    }
}

/// The library copy; empty when there is none or it cannot be read.
fn mirrored(host: &mut dyn Host) -> Vec<Tool> {
    host.user_get(MIRROR_KEY).ok().flatten().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// Where a tool of the dropdown comes from.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Machine,
    Job,
    Library,
}

/// A tool of the dropdown.
struct Candidate {
    tool: Tool,
    source: Source,
    machine: Option<String>,
}

impl Candidate {
    fn place(&self) -> String {
        match (self.source, &self.machine) {
            (Source::Machine, Some(m)) => format!("Maschine {m}"),
            (Source::Library, _) => "Werkzeugliste, kommt in den Job".to_owned(),
            _ => "im Job".to_owned(),
        }
    }
}

/// The tools of the setup `job` works in now (its machine's set first) and then the library's,
/// each number once.
fn candidates(job: Option<&JobFile>, library: Vec<Tool>) -> Vec<Candidate> {
    let mut list: Vec<Candidate> = Vec::new();
    if let Some(job) = job
        && let Ok(setup) = job.current()
    {
        let machine = job.runs_on(setup).map(str::to_owned);
        for t in job.tools_of(setup) {
            let source = if job.in_machine_set(setup, t.number) { Source::Machine } else { Source::Job };
            list.push(Candidate { tool: t.clone(), source, machine: machine.clone() });
        }
    }
    for t in library {
        if !list.iter().any(|c| c.tool.number == t.number) {
            list.push(Candidate { tool: t, source: Source::Library, machine: None });
        }
    }
    list
}

/// A tool in a few words, for the list of other suitable tools.
fn brief(t: &Tool) -> String {
    format!("T{} {} Ø{}", t.number, crate::sheet::kind_label(t.kind), job::mm(t.diameter))
}

/// The hook's reply for `tool` (and `tool_number`) of operation `entry` with the dialog's
/// `values`: the suitable tools as choices, the best one as the default, and a line naming the
/// chosen one. `job` is the job the dialog names, when the design has it.
pub(crate) fn dialog_fields(host: &mut dyn Host, entry: &str, values: &Map<String, Value>, job: Option<&JobFile>) -> Map<String, Value> {
    let kinds = job::tool_kinds(entry, values);
    let all = candidates(job, mirrored(host));
    let suits: Vec<&Candidate> = all.iter().filter(|c| kinds.contains(&c.tool.kind)).collect();
    let chooses = CHOOSES.contains(&entry);
    let mut choices: Vec<String> = Vec::new();
    if chooses {
        choices.push(AUTO.into());
    }
    choices.extend(suits.iter().filter(|c| c.tool.number <= MAX_CHOICE).map(|c| c.tool.number.to_string()));
    let chosen = values.get(FIELD).and_then(Value::as_str).map(str::to_owned);
    let number = values.get(NUMBER).and_then(Value::as_u64);
    // A choice already made (an operation opened for editing, a tool that does not suit) stays
    // offered, so narrowing the list never changes it behind the user's back.
    if let Some(c) = &chosen
        && c != AUTO
        && c != OTHER
        && !choices.contains(c)
        && c.parse::<u32>().is_ok_and(|n| (1..=MAX_CHOICE).contains(&n))
    {
        choices.push(c.clone());
    }
    let default = match (chosen.is_none(), number) {
        // A script's number, or a form's without the dropdown: the dropdown follows it.
        (true, Some(n)) => choice_of(n),
        _ if chooses => AUTO.to_owned(),
        _ => suits.iter().find(|c| c.tool.number <= MAX_CHOICE).map_or_else(|| OTHER.to_owned(), |c| c.tool.number.to_string()),
    };
    if default != OTHER && default != AUTO && !choices.contains(&default) {
        choices.push(default.clone());
    }
    choices.push(OTHER.into());
    let current = chosen.unwrap_or_else(|| default.clone());
    let others = |except: Option<u32>| -> String {
        let names: Vec<String> = suits.iter().filter(|c| Some(c.tool.number) != except).take(MAX_NAMED).map(|c| brief(&c.tool)).collect();
        let more = suits.len().saturating_sub(names.len() + usize::from(except.is_some()));
        match (names.is_empty(), more) {
            (true, _) => String::new(),
            (false, 0) => format!(" · passend auch: {}", names.join(", ")),
            (false, n) => format!(" · passend auch: {} und {n} weitere", names.join(", ")),
        }
    };
    let wanted: Vec<&str> = kinds.iter().map(|k| crate::sheet::kind_label(*k)).collect();
    let hint = match current.as_str() {
        AUTO if suits.is_empty() => format!("⚠ kein {} in Job oder Werkzeugliste; mit „Werkzeug“ anlegen", wanted.join(" oder ")),
        AUTO => format!("FCam nimmt das erste, mit dem die Bearbeitung plant{}", others(None)),
        OTHER => format!("Nummer im Feld „Werkzeugnummer“{}", others(None)),
        n => match all.iter().find(|c| c.tool.number.to_string() == n) {
            Some(c) if kinds.contains(&c.tool.kind) => format!("{}: {}{}", c.place(), job::tool_line(&c.tool), others(Some(c.tool.number))),
            Some(c) => format!("⚠ T{n} ist ein {}; hier passt {}{}", crate::sheet::kind_label(c.tool.kind), wanted.join(" oder "), others(None)),
            None => format!("⚠ T{n} ist weder im Job noch in der Werkzeugliste; mit „Werkzeug“ anlegen{}", others(None)),
        },
    };
    let mut reply = Map::new();
    reply.insert(FIELD.into(), json!({"choices": choices, "default": default, "hint": crate::dialog::hint(hint)}));
    // The number field shows the dropdown's number; it counts only with "andere Nummer".
    if let Ok(n) = current.parse::<u32>() {
        reply.insert(NUMBER.into(), json!({"value": n}));
    }
    reply
}

#[cfg(test)]
#[path = "toolchoice_tests.rs"]
mod tests;
