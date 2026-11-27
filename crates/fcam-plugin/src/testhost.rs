//! The design's plugin data in memory, for the test hosts: `storage.get` (the whole document; the
//! parts SolidCraft 0.45 also served were retired in 0.46.1 and are refused here) and
//! `storage.patch` (an RFC 7396 merge patch).

use crate::EntryError;
use serde_json::{Map, Value, json};

/// FCam's main document in the open design; `Null` while it has none.
#[derive(Default)]
pub(crate) struct Storage {
    pub(crate) document: Value,
    /// How many writes reached the design.
    pub(crate) writes: usize,
}

impl Storage {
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
