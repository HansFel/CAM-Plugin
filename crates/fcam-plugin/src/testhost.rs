//! The design's plugin data in memory, for the test hosts: `storage.get` (whole or in parts, as
//! SolidCraft 0.45 answers it) and `storage.patch` (an RFC 7396 merge patch).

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
    /// Answers a `storage.*` command, or `None` for every other command.
    pub(crate) fn handle(&mut self, command: &str, args: &Value) -> Option<Result<Value, EntryError>> {
        match command {
            "storage.get" if args.get("offset").is_some() || args.get("len").is_some() => {
                let bytes = if self.document.is_null() { Vec::new() } else { serde_json::to_vec(&self.document).ok()? };
                let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
                let len = args.get("len").and_then(Value::as_u64).unwrap_or(524_288) as usize;
                if !(1..=524_288).contains(&len) {
                    return Some(Err(EntryError::host(command, "`len` must be 1 to 524288")));
                }
                let start = offset.min(bytes.len());
                let end = start.saturating_add(len).min(bytes.len());
                Some(Ok(json!({"plugin": "fcam", "data": encode(&bytes[start..end]), "offset": offset, "bytes": bytes.len()})))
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

/// Standard base64 with padding, as the host sends document parts.
pub(crate) fn encode(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}
