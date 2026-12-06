//! The height choices of FCam 0.54 against a design of two bodies.

use serde_json::{Map, Value, json};

use super::{STOCK_TOP_Z, apply, legacy_choices};
use crate::{EntryError, Host};

/// Two bodies: a block up to Z 20 and a boss up to Z 35.
struct Design;

impl Host for Design {
    fn run(&mut self, command: &str, _: Value) -> Result<Value, EntryError> {
        match command {
            "document.inspect" => Ok(json!({"bodies": [
                {"name": "Block", "bbox": {"min": [0, 0, 0], "max": [40, 30, 20]}},
                {"name": "Zapfen", "bbox": {"min": [10, 10, 20], "max": [20, 20, 35]}}]})),
            other => Err(EntryError::host(other, "no such command in this test")),
        }
    }
}

fn fields(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

fn applied(entry: &str, value: Value) -> Result<Map<String, Value>, EntryError> {
    let mut f = fields(value);
    apply(&mut Design, entry, &mut f)?;
    Ok(f)
}

#[test]
fn the_stock_start_takes_the_stock_top_and_its_offset() {
    let f = applied("sketch", json!({"start": "stock", "start_offset": 0.5, STOCK_TOP_Z: 21.0, "end": "depth", "depth": 3.0, "top": 9.0})).unwrap();
    assert_eq!(f["top_z"], json!(21.5));
    assert!(!f.contains_key("top"), "a typed top left in a hidden field does not count");
    assert_eq!(f["depth"], json!(3.0));
    for gone in ["start", "end", "start_offset", STOCK_TOP_Z] {
        assert!(!f.contains_key(gone), "{gone} is consumed");
    }
}

#[test]
fn a_stock_start_outside_a_job_is_refused_on_start() {
    let e = applied("sketch", json!({"start": "stock", "end": "depth", "depth": 3.0})).unwrap_err();
    assert_eq!(e.field, "start");
}

#[test]
fn the_body_start_takes_the_named_body_or_the_highest() {
    let f = applied("sketch-slot", json!({"start": "body", "body": "Block", "start_offset": 1.0, "end": "depth", "depth": 2.0})).unwrap();
    assert_eq!(f["top_z"], json!(21.0));
    let f = applied("sketch-slot", json!({"start": "body", "end": "depth", "depth": 2.0})).unwrap();
    assert_eq!(f["top_z"], json!(35.0));
    let e = applied("sketch-slot", json!({"start": "body", "body": "Fehlt", "end": "depth", "depth": 2.0})).unwrap_err();
    assert_eq!(e.field, "start");
}

#[test]
fn the_face_start_leaves_the_plane_to_the_plan() {
    let f = applied("sketch", json!({"start": "face", "start_offset": 2.0, "top_z": 50.0, "end": "pick", "bottom_z": 12.0, "depth": 4.0})).unwrap();
    assert_eq!(f["top_offset"], json!(2.0));
    assert!(!f.contains_key("top_z"));
    assert_eq!(f["bottom_z"], json!(12.0));
    assert!(!f.contains_key("depth"), "the picked end replaces the depth");
}

#[test]
fn a_pick_or_a_value_must_be_given() {
    assert_eq!(applied("sketch", json!({"start": "pick", "end": "depth", "depth": 1.0})).unwrap_err().field, crate::selection::TOP_AT);
    assert_eq!(applied("sketch", json!({"start": "value", "end": "depth", "depth": 1.0})).unwrap_err().field, "top");
    assert_eq!(applied("sketch", json!({"start": "face", "end": "pick"})).unwrap_err().field, crate::selection::DEPTH_AT);
    assert_eq!(applied("sketch", json!({"start": "face", "end": "depth", "depth": 0.0})).unwrap_err().field, "depth");
    let f = applied("sketch", json!({"start": "value", "top": 7.0, "top_z": 3.0, "end": "depth", "depth": 1.0})).unwrap();
    assert_eq!((f["top"].clone(), f.contains_key("top_z")), (json!(7.0), false));
}

#[test]
fn the_face_end_cuts_down_to_the_plane() {
    let f = applied("model-face", json!({"start": "stock", STOCK_TOP_Z: 22.0, "end": "face", "depth": 5.0, "bottom_z": 1.0})).unwrap();
    assert_eq!(f["top_z"], json!(22.0));
    assert_eq!(f["bottom_plane"], json!(true));
    assert!(!f.contains_key("depth") && !f.contains_key("bottom_z"));
}

#[test]
fn a_facing_depth_counts_from_the_start() {
    let f = applied("model-face", json!({"start": "stock", STOCK_TOP_Z: 22.0, "end": "depth", "depth": 3.0})).unwrap();
    assert_eq!(f["depth_from_top"], json!(true));
    let f = applied("sketch", json!({"start": "stock", STOCK_TOP_Z: 22.0, "end": "depth", "depth": 3.0})).unwrap();
    assert!(!f.contains_key("depth_from_top"), "a pocket's depth always counts from its top");
}

#[test]
fn a_chamfer_has_no_end() {
    let f = applied("sketch-edge", json!({"kind": "chamfer", "start": "face", "end": "depth"})).unwrap();
    assert!(!f.contains_key("depth") && !f.contains_key("bottom_plane"));
    let e = applied("sketch-edge", json!({"kind": "engrave", "start": "face", "end": "depth"})).unwrap_err();
    assert_eq!(e.field, "depth");
}

#[test]
fn an_operation_without_choices_plans_as_before() {
    let before = json!({"top": 5.0, "depth": 2.0, "top_z": 3.0, "bottom_z": 1.0});
    let f = applied("sketch", json!({"top": 5.0, "depth": 2.0, "top_z": 3.0, "bottom_z": 1.0, STOCK_TOP_Z: 22.0})).unwrap();
    assert_eq!(Value::Object(f), before, "only the job's stock top is dropped");
    let f = applied("model-bore", json!({"start": "whatever", STOCK_TOP_Z: 22.0})).unwrap();
    assert_eq!(f["start"], json!("whatever"), "other entries keep their fields");
    assert!(!f.contains_key(STOCK_TOP_Z));
}

#[test]
fn an_unknown_choice_is_refused() {
    assert_eq!(applied("sketch", json!({"start": "oben"})).unwrap_err().field, "start");
    assert_eq!(applied("sketch", json!({"end": "unten"})).unwrap_err().field, "end");
}

#[test]
fn an_old_operation_opens_with_the_choices_it_planned_with() {
    let mut p = fields(json!({"top_z": 4.0, "bottom_z": 1.0}));
    legacy_choices("sketch", &mut p);
    assert_eq!((p["start"].clone(), p["end"].clone()), (json!("pick"), json!("pick")));
    let mut p = fields(json!({"top": 4.0, "depth": 2.0}));
    legacy_choices("sketch-slot", &mut p);
    assert_eq!((p["start"].clone(), p["end"].clone()), (json!("value"), json!("depth")));
    let mut p = fields(json!({"depth": 2.0}));
    legacy_choices("sketch-edge", &mut p);
    assert_eq!(p["start"], json!("face"));
    let mut p = fields(json!({"start": "stock"}));
    legacy_choices("sketch", &mut p);
    assert!(!p.contains_key("end"), "an operation with choices is left alone");
}

#[test]
fn an_old_facing_keeps_its_heights() {
    // Up to 0.53: 1.5 above the face, 0.5 below it.
    let mut p = fields(json!({"stock_top": 1.5, "depth": 0.5}));
    legacy_choices("model-face", &mut p);
    assert_eq!(Value::Object(p), json!({"start": "face", "start_offset": 1.5, "end": "depth", "depth": 2.0}));
    let mut p = fields(json!({}));
    legacy_choices("model-face", &mut p);
    assert_eq!(Value::Object(p), json!({"start": "face", "start_offset": 1.0, "end": "face"}));
}

#[test]
fn a_facing_with_a_start_refuses_the_old_stock_top() {
    let e = applied("model-face", json!({"start": "face", "end": "face", "stock_top": 1.0})).unwrap_err();
    assert_eq!(e.field, "stock_top");
}
