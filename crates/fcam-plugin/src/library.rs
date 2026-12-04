//! The tool library: a personal, persistent list of the tools every job can take from.
//!
//! The library is one pretty-JSON file in the granted `cam` folder ([`TOOLS_FILE`]), like the
//! machine list. A job keeps its own copy of every tool it uses, so changing a tool here does
//! not change an old program until the tool is taken again. A missing file is an empty library,
//! so the first `tool` call creates it.

use fcam_core::Tool;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{EntryError, Host, refuse};
use crate::job::{CAM_GRANT, READ_FILE};

/// The library in the granted `cam` folder.
pub(crate) const TOOLS_FILE: &str = "werkzeuge.fcam-tools.json";
/// Most tools one library holds.
pub(crate) const MAX_LIBRARY_TOOLS: usize = 500;

const FORMAT: &str = "fcam-tools";
/// 1: one row per tool, the tool as `fcam_core::Tool`.
const VERSION: u32 = 1;
/// The host writes at most 1 MiB per call.
const MAX_BYTES: usize = 1024 * 1024;

/// The tool library as it is saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolLibrary {
    pub(crate) format: String,
    pub(crate) version: u32,
    pub(crate) tools: Vec<Tool>,
}

/// A library with no tools, as a missing file reads.
pub(crate) fn empty() -> ToolLibrary {
    ToolLibrary { format: FORMAT.into(), version: VERSION, tools: Vec::new() }
}

/// The library. A missing file is an empty library, not an error.
pub(crate) fn load(host: &mut dyn Host) -> Result<ToolLibrary, EntryError> {
    let bytes = match host.read_file(CAM_GRANT, TOOLS_FILE) {
        Ok(bytes) => bytes,
        // SolidCraft answers a read of a missing file with "no such file" on `path`; only that
        // answer means "no library yet". Any other read error stays an error.
        Err(e) if is_missing(&e) => {
            crate::toolchoice::mirror(host, &empty());
            return Ok(empty());
        }
        Err(e) => return Err(e),
    };
    let lib = parse(&bytes)?;
    // The dialog hook reads no files: it offers the library's tools from this copy.
    crate::toolchoice::mirror(host, &lib);
    Ok(lib)
}

/// Writes the library as pretty JSON with LF; a library that does not pass [`check`] is not written.
pub(crate) fn save(host: &mut dyn Host, library: &ToolLibrary) -> Result<(), EntryError> {
    check(library)?;
    let mut text = serde_json::to_string_pretty(library).map_err(|e| refuse("tool", format!("die Werkzeugliste lässt sich nicht schreiben: {e}")))?;
    text.push('\n');
    if text.len() > MAX_BYTES {
        return Err(refuse("tool", "die Werkzeugliste wäre größer als 1 MiB"));
    }
    host.write_file(CAM_GRANT, TOOLS_FILE, text.as_bytes())?;
    crate::toolchoice::mirror(host, library);
    Ok(())
}

/// Puts `tool` in, replacing the same number, sorted by number, after `Tool::validate`.
pub(crate) fn define(library: &mut ToolLibrary, tool: Tool) -> Result<(), EntryError> {
    check_number(tool.number)?;
    tool.validate().map_err(|e| refuse("number", format!("Werkzeug {} ist so nicht gültig: {e}", tool.number)))?;
    let existing = library.tools.iter().position(|t| t.number == tool.number);
    if existing.is_none() && library.tools.len() >= MAX_LIBRARY_TOOLS {
        return Err(refuse("number", format!("die Werkzeugliste hält höchstens {MAX_LIBRARY_TOOLS} Werkzeuge")));
    }
    match existing {
        Some(i) => library.tools[i] = tool,
        None => library.tools.push(tool),
    }
    library.tools.sort_by_key(|t| t.number);
    Ok(())
}

/// Takes tool `number` out of the library.
pub(crate) fn remove(library: &mut ToolLibrary, number: u32) -> Result<(), EntryError> {
    let before = library.tools.len();
    library.tools.retain(|t| t.number != number);
    if library.tools.len() == before {
        return Err(refuse("number", format!("die Werkzeugliste hat kein Werkzeug {number}")));
    }
    Ok(())
}

/// A copy of tool `number` for a job; refused on `number` when the library lacks it.
pub(crate) fn take(library: &ToolLibrary, number: u32) -> Result<Tool, EntryError> {
    library
        .tools
        .iter()
        .find(|t| t.number == number)
        .cloned()
        .ok_or_else(|| refuse("number", format!("die Werkzeugliste hat kein Werkzeug {number}")))
}

/// The whole library as it is read and before it is written.
fn check(library: &ToolLibrary) -> Result<(), EntryError> {
    if library.format != FORMAT {
        return Err(refuse("tool", format!("`{TOOLS_FILE}` ist keine FCam-Werkzeugliste")));
    }
    if library.version > VERSION {
        return Err(refuse("tool", format!("`{TOOLS_FILE}` ist von einem neueren FCam (Version {})", library.version)));
    }
    if library.tools.len() > MAX_LIBRARY_TOOLS {
        return Err(refuse("tool", format!("`{TOOLS_FILE}` hält höchstens {MAX_LIBRARY_TOOLS} Werkzeuge")));
    }
    let mut numbers: Vec<u32> = Vec::with_capacity(library.tools.len());
    for tool in &library.tools {
        check_number(tool.number)?;
        if numbers.contains(&tool.number) {
            return Err(refuse("number", format!("Werkzeug {} steht zweimal in der Werkzeugliste", tool.number)));
        }
        numbers.push(tool.number);
        tool.validate().map_err(|e| refuse("number", format!("Werkzeug {} ist so nicht gültig: {e}", tool.number)))?;
    }
    Ok(())
}

/// A tool number: at least 1; `Tool::validate` holds the upper bound (9999).
fn check_number(number: u32) -> Result<(), EntryError> {
    if number == 0 {
        return Err(refuse("number", "die Werkzeugnummer muss mindestens 1 sein"));
    }
    Ok(())
}

/// Reads the file's bytes; anything but our format, a newer version or a sound library is refused.
fn parse(bytes: &[u8]) -> Result<ToolLibrary, EntryError> {
    if bytes.len() > MAX_BYTES {
        return Err(refuse("tool", format!("`{TOOLS_FILE}` ist größer als 1 MiB")));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|e| refuse("tool", format!("`{TOOLS_FILE}` ist kein JSON: {e}")))?;
    if value.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(refuse("tool", format!("`{TOOLS_FILE}` ist keine FCam-Werkzeugliste")));
    }
    match value.get("version").and_then(Value::as_u64) {
        Some(v) if v > u64::from(VERSION) => {
            return Err(refuse("tool", format!("`{TOOLS_FILE}` ist von einem neueren FCam (Version {v})")));
        }
        Some(_) => {}
        None => return Err(refuse("tool", format!("`{TOOLS_FILE}` hat keine Version"))),
    }
    let library: ToolLibrary = serde_json::from_value(value).map_err(|e| refuse("tool", format!("`{TOOLS_FILE}` ist beschädigt: {e}")))?;
    check(&library)?;
    Ok(library)
}

/// Whether a read error is the host's "no such file" for `path`, the only answer that means an
/// empty library (SolidCraft: `InvalidInput` on `path`, "no such file").
fn is_missing(error: &EntryError) -> bool {
    error.command.as_deref() == Some(READ_FILE) && error.reason.to_ascii_lowercase().contains("no such file")
}

#[cfg(test)]
mod tests;
