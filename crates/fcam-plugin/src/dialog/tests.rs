use crate::testhost::Storage;
use crate::{EntryError, Host, execute_with, update_fields};
use serde_json::{Value, json};

/// The design's FCam data and nothing else.
#[derive(Default)]
struct Design(Storage);

impl Host for Design {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        self.0.handle(command, &args).unwrap_or_else(|| Err(EntryError::host(command, "no model in this test")))
    }
}

fn hook(host: &mut Design, entry: &str, values: Value) -> Value {
    serde_json::from_str(&update_fields(host, entry, &values.to_string()).unwrap()).unwrap()
}

#[test]
fn the_tool_dialog_suggests_the_feed_and_speed_the_entry_fills_in() {
    let mut host = Design::default();
    let values = json!({"job": "Platte", "number": 1, "kind": "flat_endmill", "diameter": 6, "flutes": 2, "material": "aluminium"});
    let reply = hook(&mut host, "tool", values.clone());
    let (feed, rpm) = (reply["feed"]["default"].as_f64().unwrap(), reply["spindle_rpm"]["default"].as_f64().unwrap());
    assert!(feed > 0.0 && rpm > 0.0, "{reply}");
    assert!(reply["feed"]["hint"].as_str().unwrap().contains("aluminium"), "{reply}");
    // Exactly what the entry stores when the feed and speed are left out.
    execute_with(&mut host, "setup", r#"{"job": "Platte", "new": true}"#).unwrap();
    execute_with(&mut host, "tool", &values.to_string()).unwrap();
    let tool = host.0.job("Platte")["tools"][0].clone();
    assert_eq!((tool["feed"].as_f64(), tool["spindle_rpm"].as_f64()), (Some(feed), Some(rpm)));
    // A typed feed does not change the suggestion: the app keeps what the user typed.
    let mut typed = values.clone();
    typed["feed"] = json!(123);
    assert_eq!(hook(&mut host, "tool", typed)["feed"]["default"].as_f64(), Some(feed));
    // No material, no diameter or an unknown material: nothing to suggest.
    for drop in ["material", "diameter"] {
        let mut v = values.clone();
        v.as_object_mut().unwrap().remove(drop);
        assert_eq!(hook(&mut host, "tool", v), json!({}));
    }
    let mut v = values;
    v["material"] = json!("cheese");
    assert_eq!(hook(&mut host, "tool", v), json!({}));
}

#[test]
fn an_operation_dialog_says_which_tool_its_number_is_in_the_job() {
    let mut host = Design::default();
    // No job of that name yet: the hint says how to start one.
    let reply = hook(&mut host, "sketch", json!({"job": "Platte", "tool_number": 1}));
    assert!(reply["job"]["hint"].as_str().unwrap().contains("keinen Job `Platte`"), "{reply}");
    execute_with(&mut host, "setup", r#"{"job": "Platte", "new": true}"#).unwrap();
    execute_with(&mut host, "tool", r#"{"job": "Platte", "number": 1, "diameter": 6, "feed": 600, "spindle_rpm": 12000}"#).unwrap();
    let reply = hook(&mut host, "rect", json!({"job": "Platte", "tool_number": 1, "depth": 2}));
    assert_eq!(reply["tool_number"]["hint"], "im Job: T1 flat_endmill Ø6 · Schneide 20 · F600 · S12000");
    let reply = hook(&mut host, "rect", json!({"job": "Platte", "tool_number": 4}));
    assert!(reply["tool_number"]["hint"].as_str().unwrap().contains("T4 ist nicht im Job"), "{reply}");
    // Without a number (a hole entry chooses one) or a job, and for other entries: nothing.
    assert_eq!(hook(&mut host, "model-holes", json!({"job": "Platte"})), json!({}));
    assert_eq!(hook(&mut host, "rect", json!({"tool_number": 1})), json!({}));
    assert_eq!(hook(&mut host, "job", json!({"job": "Platte"})), json!({}));
    // The hook reads and never writes.
    let writes = host.0.writes;
    hook(&mut host, "rect", json!({"job": "Platte", "tool_number": 1}));
    assert_eq!(host.0.writes, writes);
    assert_eq!(update_fields(&mut host, "rect", "[1]").unwrap_err().field, "values");
    // A design the hook can't read gives no hint and no error: the app runs the hook before a
    // script's call too, and a failed hook would fail that call.
    struct Broken;
    impl Host for Broken {
        fn run(&mut self, command: &str, _: Value) -> Result<Value, EntryError> {
            Err(EntryError::host(command, "`plugin` is required"))
        }
    }
    assert_eq!(update_fields(&mut Broken, "rect", r#"{"job": "Platte", "tool_number": 1}"#).unwrap(), "{}");
}

#[test]
fn the_tool_hint_names_a_corner_radius() {
    let mut host = Design::default();
    execute_with(&mut host, "setup", r#"{"job": "Platte", "new": true}"#).unwrap();
    execute_with(&mut host, "tool", r#"{"job": "Platte", "number": 3, "kind": "bull_nose", "diameter": 10, "corner_radius": 1.5}"#).unwrap();
    let reply = hook(&mut host, "sketch", json!({"job": "Platte", "tool_number": 3}));
    assert_eq!(reply["tool_number"]["hint"], "im Job: T3 bull_nose Ø10 R1,5 · Schneide 20");
}

#[test]
fn the_setup_dialog_defaults_to_the_existing_post_and_work_offset() {
    let mut host = Design::default();
    execute_with(&mut host, "setup", r#"{"job":"Platte","new":true,"post":"fanuc","work_offset":2}"#).unwrap();
    // The dialog initially sends its manifest defaults. The hook replaces them for an existing
    // setup; SolidCraft then protects a deliberate user edit from later hook replies.
    let reply = hook(&mut host, "setup", json!({"job": "Platte", "name": "Aufspannung 1", "post": "linuxcnc", "work_offset": 0}));
    assert_eq!(reply["post"]["default"], "fanuc");
    assert_eq!(reply["work_offset"]["default"], 2);
    assert_eq!(hook(&mut host, "setup", json!({"job": "Platte", "new": true})), json!({}));
    assert_eq!(hook(&mut host, "setup", json!({"job": "Platte", "name": "Neu"})), json!({}));
    let writes = host.0.writes;
    hook(&mut host, "setup", json!({"job": "Platte"}));
    assert_eq!(host.0.writes, writes, "the dialog hook only reads");
}
