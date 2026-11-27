use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

/// A stand-in for SolidCraft's channel: answers each request with `answer(request)`, after
/// writing an event line and someone else's reply first, and keeps what it was sent.
fn serve(answer: fn(&Value) -> Value) -> (u16, std::thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut out = stream.try_clone().unwrap();
        let mut seen = Vec::new();
        for line in BufReader::new(stream).lines() {
            let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
            // The client must keep the event and still find its own reply.
            writeln!(out, "{}", json!({"event": "design.changed", "params": {"revision": "r2"}})).unwrap();
            writeln!(out, "{}", json!({"id": 999, "ok": true, "result": "someone else's"})).unwrap();
            writeln!(out, "{}", answer(&request)).unwrap();
            seen.push(request);
        }
        seen
    });
    (port, handle)
}

#[test]
fn the_first_request_carries_the_token_and_events_are_kept_for_later() {
    let (port, server) = serve(|r| json!({"id": r["id"], "ok": true, "result": {"method": r["method"]}}));
    let mut conn = Connection::open(port, "abc".into()).unwrap();
    assert_eq!(conn.call("control.running", json!({})).unwrap(), json!({"method": "control.running"}));
    assert_eq!(conn.call("ui.start", json!({"x": 1})).unwrap(), json!({"method": "ui.start"}));
    assert_eq!(conn.next_event().unwrap()["event"], "design.changed");
    drop(conn);
    let seen = server.join().unwrap();
    assert_eq!(seen[0]["token"], "abc");
    assert!(seen[1].get("token").is_none(), "only the first request carries the token");
    assert_eq!((seen[0]["id"].as_u64(), seen[1]["id"].as_u64()), (Some(1), Some(2)));
}

#[test]
fn an_error_reply_is_the_apps_message() {
    let (port, _server) = serve(|r| json!({"id": r["id"], "ok": false, "error": "unauthorized: wrong token"}));
    let mut conn = Connection::open(port, "x".into()).unwrap();
    assert_eq!(conn.call("control.running", json!({})).unwrap_err(), "unauthorized: wrong token");
}

#[test]
fn fcam_calls_ask_the_approval_once_and_send_the_design_with_an_edit() {
    let (port, server) = serve(|r| {
        let command = r["params"]["command"].as_str().unwrap_or_default();
        let result = match command {
            "plugin.tools" => json!({"tools": [{"name": "fcam.overview", "approval": "HASH"}]}),
            _ => json!({"result": {"ran": command}}),
        };
        json!({"id": r["id"], "ok": true, "result": result})
    });
    let mut fcam = Fcam::new(Connection::open(port, "t".into()).unwrap());
    let design = json!({"document_id": "d", "revision": "r:1"});
    assert_eq!(fcam.run("job", json!({"kind": "skip"}), Some(&design)).unwrap(), json!({"ran": "fcam.job"}));
    assert_eq!(fcam.run("overview", json!({"data": true}), None).unwrap(), json!({"ran": "fcam.overview"}));
    fcam.open_form("rect", &json!({"replace": 2})).unwrap();
    drop(fcam);
    let seen = server.join().unwrap();
    let commands: Vec<&str> = seen.iter().map(|r| r["params"]["command"].as_str().unwrap_or("")).collect();
    assert_eq!(commands, ["plugin.tools", "fcam.job", "fcam.overview", "plugin.edit"]);
    assert_eq!(seen[1]["params"]["params"], json!({"approval": "HASH", "params": {"kind": "skip"}, "expected_design": design}));
    assert!(seen[2]["params"]["params"].get("expected_design").is_none());
    assert_eq!(seen[3]["method"], "ui.start");
    assert_eq!(seen[3]["params"]["params"], json!({"plugin": "fcam", "entry": "rect", "params": {"replace": 2}}));
}

#[test]
fn an_unknown_fcam_command_runs_the_entry_from_the_installed_folder() {
    let (port, server) = serve(|r| {
        let command = r["params"]["command"].as_str().unwrap_or_default();
        match command {
            "plugin.tools" => json!({"id": r["id"], "ok": true, "result": {"tools": [{"name": "fcam.overview", "approval": "HASH"}]}}),
            "fcam.overview" => json!({"id": r["id"], "ok": false, "error": "unknown command `fcam.overview`"}),
            _ => json!({"id": r["id"], "ok": true, "result": {"result": {"ran": command, "path": r["params"]["params"]["path"]}}}),
        }
    });
    let mut fcam = Fcam::new(Connection::open(port, "t".into()).unwrap());
    let reply = fcam.run("overview", json!({"data": true}), None).unwrap();
    assert_eq!(reply["ran"], "plugin.run");
    assert!(reply["path"].as_str().unwrap().ends_with("fcam"), "{reply}");
    drop(fcam);
    let seen = server.join().unwrap();
    assert_eq!(seen[2]["params"]["params"]["entry"], "overview");
    assert_eq!(seen[2]["params"]["params"]["approval"], "HASH");
    assert_eq!(seen[2]["params"]["params"]["params"], json!({"data": true}));
}
#[test]
fn the_port_and_token_files_are_read_and_checked() {
    let dir = std::env::temp_dir().join(format!("fcam-fenster-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert!(find_port(&dir, None).unwrap_err().contains("keine laufende SolidCraft"));
    std::fs::write(dir.join("current.port"), "27882\n").unwrap();
    assert_eq!(find_port(&dir, None), Ok(27882));
    assert_eq!(find_port(&dir, Some(27879)), Ok(27879), "a given port wins");
    std::fs::write(dir.join("27882.token"), "  f00d \n").unwrap();
    if std::env::var("SOLIDCRAFT_CONTROL_TOKEN").is_err() {
        assert_eq!(read_token(&dir, 27882), Ok("f00d".to_owned()));
        assert!(read_token(&dir, 27883).is_err());
    }
    assert!(parse_port("nope").is_err() && parse_port("0").is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_missing_fcam_is_said() {
    assert!(approval_of(&json!({"tools": []})).unwrap_err().contains("nicht installiert"));
    assert_eq!(approval_of(&json!({"tools": [{"approval": "A"}]})), Ok("A".to_owned()));
}

#[test]
fn the_installed_plugin_version_comes_from_the_tools_reply() {
    let reply = json!({"tools": [{"name": "fcam.overview", "approval": "H", "plugin_version": "0.35.0"}]});
    assert_eq!(super::version_of(&reply).as_deref(), Some("0.35.0"));
    assert_eq!(super::version_of(&json!({"tools": []})), None);
}
