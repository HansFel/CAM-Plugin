use super::*;
use crate::testhost::Storage;

/// A host that keeps FCam's design data and records every other command it is sent.
#[derive(Default)]
struct Recorder {
    storage: Storage,
    sent: Vec<(String, Value)>,
}

impl Host for Recorder {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        if let Some(reply) = self.storage.handle(command, &args) {
            return reply;
        }
        self.sent.push((command.to_owned(), args));
        Ok(json!({}))
    }
}

fn setup(host: &mut Recorder, params: Value) -> Result<Value, EntryError> {
    let reply = crate::execute_with(host, "setup", &params.to_string())?;
    Ok(serde_json::from_str(&reply).unwrap())
}

fn views(host: &Recorder) -> Vec<Value> {
    host.sent.iter().filter(|(c, _)| c == "view.apply").map(|(_, a)| a["view"].clone()).collect()
}

#[test]
fn the_view_looks_from_where_the_tool_comes() {
    let all = [
        (Orientation::PlusZ, "top"),
        (Orientation::MinusZ, "bottom"),
        (Orientation::PlusX, "right"),
        (Orientation::MinusX, "left"),
        (Orientation::PlusY, "back"),
        (Orientation::MinusY, "front"),
    ];
    for (o, view) in all {
        assert_eq!(standard(o), view, "{o:?}");
    }
}

#[test]
fn a_new_job_or_a_new_orientation_turns_the_view_and_other_changes_do_not() {
    let mut host = Recorder::default();
    let reply = setup(&mut host, json!({"job": "Platte", "new": true})).unwrap();
    assert_eq!(reply["view"], "top", "{reply}");
    assert_eq!(views(&host), [json!("top")]);

    // A second setup with the part turned over looks from below.
    let reply = setup(&mut host, json!({"job": "Platte", "name": "Rückseite", "orientation": "-z"})).unwrap();
    assert_eq!(reply["view"], "bottom");
    // Changing the post only: the view stays where the user put it.
    let reply = setup(&mut host, json!({"job": "Platte", "post": "fanuc"})).unwrap();
    assert!(reply.get("view").is_none(), "{reply}");
    // Asked not to.
    setup(&mut host, json!({"job": "Platte", "name": "Seite", "orientation": "+x", "turn_view": false})).unwrap();
    assert_eq!(views(&host), [json!("top"), json!("bottom")]);
}

#[test]
fn a_refused_setup_does_not_turn_the_view() {
    let mut host = Recorder::default();
    assert_eq!(setup(&mut host, json!({"job": "Platte", "new": true, "orientation": "sideways"})).unwrap_err().field, "params");
    assert_eq!(setup(&mut host, json!({"job": "Platte", "new": true, "turn_view": 3})).unwrap_err().field, TURN_VIEW);
    assert!(views(&host).is_empty());
}

#[test]
fn a_host_that_cannot_turn_the_view_still_writes_the_setup() {
    struct Windowless(Storage);
    impl Host for Windowless {
        fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
            self.0.handle(command, &args).unwrap_or_else(|| Err(EntryError::host(command, "unknown command")))
        }
    }
    let mut host = Windowless(Storage::default());
    let reply: Value =
        serde_json::from_str(&crate::execute_with(&mut host, "setup", &json!({"job": "Platte", "new": true}).to_string()).unwrap()).unwrap();
    assert!(reply.get("view").is_none(), "{reply}");
    assert_eq!(host.0.job("Platte")["name"], "Platte");
}
