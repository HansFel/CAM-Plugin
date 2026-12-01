//! The design's plugin data in memory, for the test hosts: `storage.get` (the whole document; the
//! parts SolidCraft 0.45 also served were retired in 0.46.1 and are refused here) and
//! `storage.patch` (an RFC 7396 merge patch). [`Panels`] keeps what an entry showed in FCam's
//! docked panels.

use std::collections::BTreeMap;

use crate::EntryError;
use crate::panel::Cell;
use serde_json::{Map, Value, json};

/// FCam's docked panels as the host would hold them after a run: each panel's cells by path,
/// and whether it was asked to show.
#[derive(Default)]
pub(crate) struct Panels {
    pub(crate) data: BTreeMap<String, BTreeMap<String, Cell>>,
    pub(crate) shown: BTreeMap<String, bool>,
}

impl Panels {
    /// `ui.set-data`: merges the cells into the panel. Paths are checked as the host checks them
    /// (a leading slash, nonempty printable segments, at most 1024 bytes).
    pub(crate) fn set(&mut self, panel: &str, cells: &[(String, Cell)]) -> Result<(), EntryError> {
        for (path, _) in cells {
            let ok = path.len() <= 1024
                && path.starts_with('/')
                && path.split('/').skip(1).all(|part| !part.is_empty() && !part.chars().any(char::is_control));
            if !ok {
                return Err(EntryError::host("ui.set-data", format!("`{path}` is not a slash path")));
            }
        }
        self.data.entry(panel.to_owned()).or_default().extend(cells.iter().cloned());
        Ok(())
    }

    /// `ui.clear-data`.
    pub(crate) fn clear(&mut self, panel: &str) {
        self.data.remove(panel);
    }

    /// The cell at `path` of `panel`.
    pub(crate) fn cell(&self, panel: &str, path: &str) -> Option<&Cell> {
        self.data.get(panel)?.get(path)
    }
}

/// FCam's main document in the open design; `Null` while it has none.
#[derive(Default)]
pub(crate) struct Storage {
    pub(crate) document: Value,
    /// How many writes reached the design.
    pub(crate) writes: usize,
    /// FCam's own files in the design (`storage.put-blob`).
    pub(crate) blobs: BTreeMap<String, Vec<u8>>,
}

impl Storage {
    /// `storage.get-blob`: up to `len` bytes of file `name` from `offset`; a missing file is an error.
    pub(crate) fn blob(&self, name: &str, offset: u64, len: u32) -> Result<Vec<u8>, EntryError> {
        let bytes = self.blobs.get(name).ok_or_else(|| EntryError::host("storage.get-blob", format!("no file `{name}`")))?;
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(bytes.len());
        let end = start.saturating_add(len as usize).min(bytes.len());
        Ok(bytes[start..end].to_vec())
    }

    /// Up to `len` bytes (at most 1 MiB) of the main document's saved JSON from `offset`, as
    /// `storage.get-document` gives them: empty past its end or without a document.
    pub(crate) fn part(&self, offset: u64, len: u32) -> Vec<u8> {
        if self.document.is_null() {
            return Vec::new();
        }
        let bytes = serde_json::to_vec(&self.document).unwrap_or_default();
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(bytes.len());
        let end = start.saturating_add(len.min(1024 * 1024) as usize).min(bytes.len());
        bytes[start..end].to_vec()
    }

    /// Answers a `storage.*` command, or `None` for every other command.
    pub(crate) fn handle(&mut self, command: &str, args: &Value) -> Option<Result<Value, EntryError>> {
        match command {
            // SolidCraft 0.46.1 retired the parts (upstream #19891): the command takes no offset or length.
            "storage.get" if args.get("offset").is_some() || args.get("len").is_some() => {
                Some(Err(EntryError::host(command, "storage.get takes no offset or len; read parts through the storage interface")))
            }
            "storage.get" => Some(Ok(json!({"plugin": "fcam", "document": self.document, "blobs": []}))),
            "storage.patch" => {
                let Some(patch) = args.get("patch") else {
                    return Some(Err(EntryError::host(command, "missing field `patch`")));
                };
                merge(&mut self.document, patch);
                self.writes += 1;
                Some(Ok(json!({"plugin": "fcam", "format": 1, "bytes": serde_json::to_vec(&self.document).ok()?.len()})))
            }
            _ => None,
        }
    }

    /// The saved job `name`.
    pub(crate) fn job(&self, name: &str) -> Value {
        self.document["jobs"][name].clone()
    }

    /// Puts `job` into the design as if a hand or another FCam had written it.
    pub(crate) fn put_job(&mut self, name: &str, job: Value) {
        if !self.document.is_object() {
            self.document = json!({});
        }
        let jobs = self.document.as_object_mut().unwrap().entry("jobs").or_insert_with(|| json!({}));
        jobs[name] = job;
    }
}

/// RFC 7396.
fn merge(target: &mut Value, patch: &Value) {
    let Value::Object(fields) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let map = target.as_object_mut().unwrap();
    for (key, value) in fields {
        if value.is_null() {
            map.remove(key);
        } else {
            merge(map.entry(key.clone()).or_insert(Value::Null), value);
        }
    }
}
