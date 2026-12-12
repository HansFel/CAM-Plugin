use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;

fn overview(folder: &Path) -> Value {
    json!({"data":{"format":"fcam-overview","version":1,
        "design":{"document_id":"part","revision":"r:1"},
        "jobs":[{"name":"Plate","machine":"Mill","setups":[{"name":"Top","runs_on":"Mill","operations":[]}]}],
        "library":{"tools":[]},"machines":{"machines":[{"name":"Mill","line":"Mill","form":{"folder":folder}}]}}})
}

fn snapshot(folder: &Path) -> Program {
    let o = model::parse(&overview(folder)).unwrap();
    let source = Source::from_overview(&o, "Plate", "Top", Some("0.56.0")).unwrap();
    Program::from_reply(
        "Plate",
        "Top",
        &json!({"gcode":["G21 G90","G0 X10 Y20 Z5","G1 Z-4 F100","G0 Z5"],
        "program_file":"plate.ngc","readback":{"within":true,"allowed":0.01,"max_deviation":0},"window_source":source}),
    )
    .unwrap()
}

/// A control-channel test server. No installed plugin, actual machine folder or active design is used.
fn server(folder: &Path, mode: &'static str) -> (Fcam, std::thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let folder = folder.to_owned();
    let handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut posted = false;
        let mut seen = Vec::new();
        for line in BufReader::new(stream).lines() {
            let r: Value = serde_json::from_str(&line.unwrap()).unwrap();
            let command = r["params"]["command"].as_str().unwrap();
            let result = match command {
                "plugin.tools" => json!({"tools":[{"approval":"test","plugin_version":"0.56.0"}]}),
                "fcam.overview" => {
                    let mut data = overview(&folder);
                    match mode {
                        "late" if posted => data["data"]["design"]["revision"] = json!("r:2"),
                        "document" => data["data"]["design"]["document_id"] = json!("other"),
                        "external" => data["data"]["machines"]["machines"][0]["form"]["max_feed"] = json!(50),
                        _ => {}
                    }
                    data
                }
                "fcam.job" => {
                    assert_eq!(r["params"]["params"]["expected_design"], json!({"document_id":"part","revision":"r:1"}));
                    assert_eq!(r["params"]["params"]["params"]["job"], "Plate");
                    assert_eq!(r["params"]["params"]["params"]["setup"], "Top");
                    assert_eq!(r["params"]["params"]["params"]["save"], false);
                    posted = true;
                    json!({"gcode":["G21 G90","G0 X10 Y20 Z5","G1 Z-4 F100","G0 Z5"],
                        "program_file":"plate.ngc","machine":if mode=="machine" {"Other"} else {"Mill"},"machine_folder":folder,
                        "sheet_file":"plate.html","sheet_html":"<html>setup</html>",
                        "readback":{"within":mode!="readback","allowed":0.01,"max_deviation":0}})
                }
                _ => panic!("unexpected command: {r}"),
            };
            let result = if command == "plugin.tools" { result } else { json!({"result":result}) };
            writeln!(writer, "{}", json!({"id":r["id"],"ok":true,"result":result})).unwrap();
            seen.push(r);
        }
        seen
    });
    (Fcam::new(Connection::open(port, "test-token".into()).unwrap()), handle)
}

#[test]
fn machine_output_replans_and_preserves_the_verified_motion_and_sheet() {
    let folder = std::env::temp_dir().join(format!("fcam-fresh-{}", std::process::id()));
    let original = snapshot(&folder);
    let (mut f, handle) = server(&folder, "ok");
    let destination = ProgramDestination::Machine { name: "Mill".into(), folder: folder.clone() };
    let (p, _) = snapshot_action(&mut f, &original, &destination).unwrap();
    drop(f);
    assert_eq!(handle.join().unwrap().iter().filter(|r| r["params"]["command"] == "fcam.job").count(), 1);
    let moves = fcam_core::parse(&std::fs::read_to_string(folder.join("plate.ngc")).unwrap()).unwrap();
    let targets: Vec<_> = moves.iter().filter_map(fcam_core::Move::target).map(|p| [p.x, p.y, p.z]).collect();
    assert_eq!(targets, vec![[10.0, 20.0, 5.0], [10.0, 20.0, -4.0], [10.0, 20.0, 5.0]]);
    assert!(matches!(moves[1],fcam_core::Move::Feed{feed,..} if feed==100.0));
    assert_eq!(p.text(), original.text());
    assert_eq!(std::fs::read_to_string(folder.join("plate.html")).unwrap(), "<html>setup</html>");
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn changed_document_external_inputs_late_results_wrong_machine_and_bad_readback_write_nothing() {
    for mode in ["document", "external", "late", "machine", "readback"] {
        let folder = std::env::temp_dir().join(format!("fcam-rejected-{mode}-{}", std::process::id()));
        let original = snapshot(&folder);
        let (mut f, handle) = server(&folder, mode);
        let result = snapshot_action(&mut f, &original, &ProgramDestination::Machine { name: "Mill".into(), folder: folder.clone() });
        drop(f);
        handle.join().unwrap();
        assert!(result.is_err(), "{mode}");
        assert!(!folder.exists(), "{mode} wrote files");
    }
}
