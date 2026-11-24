//! The program panel's data, from replies as FCam gives them.

use super::{Program, duration, mm};
use serde_json::json;

#[test]
fn a_post_reply_becomes_the_program_with_its_check() {
    let reply = json!({"gcode": ["%", "G21 G90", "M30", "%"], "program_file": "Platte.ngc", "seconds": 146.4,
        "readback": {"within": true, "max_deviation": 0.0004, "allowed": 0.0103}});
    let p = Program::from_reply("Platte", "Aufspannung 1", &reply).unwrap();
    assert_eq!((p.name.as_str(), p.lines.len(), p.written.as_deref()), ("Platte.ngc", 4, None));
    assert_eq!(p.text(), "%\nG21 G90\nM30\n%\n");
    assert_eq!(p.ending(), Some("ngc"));
    assert_eq!(p.check, Some((true, "zurückgelesen und mit den Bahnen verglichen: größte Abweichung 0,0004 mm (erlaubt 0,0103 mm)".to_owned())));
    assert_eq!(p.seconds, Some(146.4));
}

#[test]
fn a_written_program_says_where_and_one_off_its_paths_says_not_to_run_it() {
    let reply = json!({"gcode": "G0 X0\nM30", "program_file": "teil.h", "file": "teil.h",
        "readback": {"within": false, "max_deviation": 0.5, "allowed": 0.01}});
    let p = Program::from_reply("Teil", "Rückseite", &reply).unwrap();
    assert_eq!(p.written.as_deref(), Some("cam/teil.h"));
    assert_eq!(p.lines, vec!["G0 X0", "M30"]);
    assert_eq!(p.check, Some((false, "weicht von den Bahnen ab: größte Abweichung 0,5 mm (erlaubt 0,01 mm): nicht fahren".to_owned())));
    // A reply without G-code is no program.
    assert!(Program::from_reply("Teil", "Rückseite", &json!({"file": "teil.h"})).is_none());
}

#[test]
fn numbers_read_in_german() {
    assert_eq!(mm(0.0004), "0,0004");
    assert_eq!(mm(12.5), "12,5");
    assert_eq!(mm(3.0), "3");
    assert_eq!(mm(-0.00001), "0");
    assert_eq!(duration(146.4), "2 min 26 s");
    assert_eq!(duration(45.0), "45 s");
    assert_eq!(duration(120.0), "2 min");
}
