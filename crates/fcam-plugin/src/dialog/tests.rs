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

/// The design's FCam data, and a `cam` folder that counts every read: SolidCraft gives the hook no
/// folder grant, and a refused read fails the Run the hook runs before.
#[derive(Default)]
struct Watched {
    design: Design,
    reads: Vec<String>,
}

impl Host for Watched {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        self.design.run(command, args)
    }

    fn read_file(&mut self, _: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        self.reads.push(path.to_owned());
        Err(EntryError::host(crate::job::READ_FILE, "path: no such file"))
    }
}

#[test]
fn the_hook_reads_no_file_as_the_app_gives_it_no_folder() {
    let mut host = Watched::default();
    execute_with(&mut host, "setup", r#"{"job": "Platte", "new": true}"#).unwrap();
    host.design.0.job("Platte");
    host.reads.clear();
    let cases = [
        ("setup", json!({"job": "Platte", "name": "Unten", "machine": "Routron"})),
        ("setup", json!({"job": "Platte", "new": true, "machine": "Routron"})),
        ("machine", json!({"name": "Routron"})),
        ("tool", json!({"job": "Platte", "number": 1, "diameter": 6, "material": "aluminium"})),
        ("rect", json!({"job": "Platte", "tool_number": 1})),
        ("model-holes", json!({"job": "Platte"})),
    ];
    for (entry, values) in cases {
        update_fields(&mut host, entry, &values.to_string()).unwrap();
        assert!(host.reads.is_empty(), "{entry}: the hook read {:?}", host.reads);
    }
}

/// The form's live preview (SolidCraft 0.53): `plugin.preview` says so, and the run has no folder
/// grant, so any file access would fail the whole preview. Every access is counted.
#[derive(Default)]
struct Previewed {
    design: Design,
    preview: bool,
    asked: usize,
    touched: Vec<String>,
}

impl Host for Previewed {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        if command == crate::PREVIEW {
            self.asked += 1;
            return Ok(json!({"preview": self.preview}));
        }
        self.design.run(command, args)
    }

    fn read_file(&mut self, _: &str, path: &str) -> Result<Vec<u8>, EntryError> {
        self.touched.push(format!("read {path}"));
        Err(EntryError::host(crate::job::READ_FILE, "path: no such file"))
    }

    fn write_file(&mut self, _: &str, path: &str, _: &[u8]) -> Result<(), EntryError> {
        self.touched.push(format!("write {path}"));
        Ok(())
    }
}

#[test]
fn the_forms_preview_touches_no_file_and_run_still_does() {
    let cases = [
        ("setup", json!({"job": "Platte", "new": true, "machine": "Routron"})),
        ("machine", json!({"name": "Routron"})),
        ("tool", json!({"job": "Platte", "number": 1, "diameter": 6, "material": "aluminium"})),
    ];
    for (entry, values) in &cases {
        let mut host = Previewed { preview: true, ..Previewed::default() };
        // An entry that needs a list from `cam` says why the preview lacks it, never "empty".
        if let Err(e) = execute_with(&mut host, entry, &values.to_string()) {
            assert!(e.reason.contains(crate::PREVIEW_READS), "{entry}: {e:?}");
        }
        assert!(host.touched.is_empty(), "{entry}: the preview touched {:?}", host.touched);
        assert!(host.asked <= 1, "{entry}: asked {} times", host.asked);
    }
    // Run (no preview) reads and writes the files as before.
    let mut host = Previewed::default();
    execute_with(&mut host, "machine", &json!({"name": "Routron"}).to_string()).unwrap();
    assert!(host.touched.iter().any(|t| t.starts_with("write ")), "{:?}", host.touched);
    assert_eq!(host.asked, 1, "asked once per run");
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
    // Without a number (a hole entry chooses one) or a job: the dropdown alone (FCam 0.48.0,
    // `toolchoice`); for other entries: nothing.
    assert!(hook(&mut host, "model-holes", json!({"job": "Platte"})).get("tool_number").is_none());
    assert!(hook(&mut host, "rect", json!({"tool_number": 1})).get("job").is_none());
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
fn the_tool_hint_names_the_other_tools_that_suit_and_warns_of_one_that_does_not() {
    let mut host = Design::default();
    execute_with(&mut host, "setup", r#"{"job": "Platte", "new": true}"#).unwrap();
    execute_with(&mut host, "tool", r#"{"job": "Platte", "number": 1, "diameter": 6}"#).unwrap();
    execute_with(&mut host, "tool", r#"{"job": "Platte", "number": 2, "kind": "drill", "diameter": 5}"#).unwrap();
    execute_with(&mut host, "tool", r#"{"job": "Platte", "number": 3, "kind": "bull_nose", "diameter": 10, "corner_radius": 1.5}"#).unwrap();
    let reply = hook(&mut host, "sketch", json!({"job": "Platte", "tool_number": 1}));
    assert_eq!(reply["tool_number"]["hint"], "im Job: T1 flat_endmill Ø6 · Schneide 20 · passend im Job auch: T3 bull_nose Ø10");
    let reply = hook(&mut host, "sketch", json!({"job": "Platte", "tool_number": 2}));
    assert_eq!(
        reply["tool_number"]["hint"],
        "⚠ T2 ist ein drill; hier passt flat_endmill oder bull_nose; passend im Job: T1 flat_endmill Ø6, T3 bull_nose Ø10"
    );
    let reply = hook(&mut host, "hole-pattern", json!({"job": "Platte", "tool_number": 2}));
    assert_eq!(reply["tool_number"]["hint"], "im Job: T2 drill Ø5 · Schneide 20");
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
    // The margin switch and its sides as stored, so Run does not turn a per-side margin back
    // into the margin all round (FCam 0.49.7).
    assert_eq!(reply["stock_margin_sides"]["default"], false);
    execute_with(&mut host, "setup", r#"{"job":"Platte","stock_margin_sides":true,"stock_margin_z_max":3}"#).unwrap();
    let reply = hook(&mut host, "setup", json!({"job": "Platte", "name": "Aufspannung 1"}));
    assert_eq!((reply["stock_margin_sides"]["default"].as_bool(), reply["stock_margin_z_max"]["default"].as_f64()), (Some(true), Some(3.0)));
    assert_eq!(reply["stock_margin_x_min"]["default"], 0.0);
    assert_eq!(hook(&mut host, "setup", json!({"job": "Platte", "new": true})), json!({}));
    assert_eq!(hook(&mut host, "setup", json!({"job": "Platte", "name": "Neu"})), json!({}));
    let writes = host.0.writes;
    hook(&mut host, "setup", json!({"job": "Platte"}));
    assert_eq!(host.0.writes, writes, "the dialog hook only reads");
}

/// FCam 0.43.10: the dialog shows the setup's own orientation, and a setup with operations keeps
/// it: the field offers only that one and is off, as is the face pick, so the dialog no longer
/// offers a value that Run refuses.
#[test]
fn the_setup_dialog_shows_the_orientation_and_locks_it_once_there_are_operations() {
    let mut host = Design::default();
    execute_with(&mut host, "setup", r#"{"job":"Platte","new":true,"name":"Links","orientation":"-x"}"#).unwrap();
    // No operations yet: the setup's orientation as the default, still free to change.
    let reply = hook(&mut host, "setup", json!({"job": "Platte", "name": "Links", "orientation": "+z"}));
    assert_eq!(reply["orientation"], json!({"default": "-x"}));
    assert!(reply.get("orientation_face").is_none());
    let tool = json!({"job": "Platte", "number": 1, "kind": "drill", "diameter": 5, "flute_length": 30, "feed": 150, "spindle_rpm": 3000});
    execute_with(&mut host, "tool", &tool.to_string()).unwrap();
    execute_with(&mut host, "hole-pattern", r#"{"job":"Platte","at":"30, 10","depth":8,"tool_number":1}"#).unwrap();
    let reply = hook(&mut host, "setup", json!({"job": "Platte", "name": "Links", "orientation": "+z"}));
    let orientation = &reply["orientation"];
    assert_eq!((&orientation["value"], &orientation["choices"], &orientation["enabled"]), (&json!("-x"), &json!(["-x"]), &json!(false)));
    let why = orientation["hint"].as_str().unwrap();
    assert!(why.contains("„Links“ hat 1 Bearbeitung in der Lage") && why.contains("neue Aufspannung"), "{why}");
    assert_eq!(reply["orientation_face"]["enabled"], false);
}

/// The design's FCam data and one body whose face 3 is a plane facing `normal` (model axes);
/// counts the model commands asked.
struct OneFace {
    design: Storage,
    normal: [f64; 3],
    model_calls: usize,
}

impl Host for OneFace {
    fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
        if command == "model.faces" {
            self.model_calls += 1;
            return Ok(json!({"faces": [{"index": 3, "name": "F3", "plane_normal": self.normal, "point": [0.0, 0.0, 10.0]}]}));
        }
        if command == "selection.get" {
            return Ok(json!({"items": []}));
        }
        if command.starts_with("model.") || command == "document.inspect" || command == "sketch.inspect" {
            self.model_calls += 1;
        }
        self.design.handle(command, &args).unwrap_or_else(|| Err(EntryError::host(command, "no model in this test")))
    }
}

/// The hook never reads the model: in SolidCraft 0.50 it has 10 M fuel, and `model.faces` of a
/// part with 325 faces alone used them all, which failed the Run. A refused "Tiefe bis" pick is
/// named after Run instead, with the direction the setup's tool comes from.
#[test]
fn the_hook_never_reads_the_model_and_a_refused_depth_pick_names_the_tool_direction() {
    let mut host = OneFace { design: Storage::default(), normal: [0.0, 0.0, 1.0], model_calls: 0 };
    execute_with(&mut host, "setup", r#"{"job": "Platte", "new": true, "orientation": "+x"}"#).unwrap();
    // Run itself may read the model (a new setup looks for the stock to put its zero on); only
    // the hook below must not.
    host.model_calls = 0;
    let pick = json!([{"type": "face", "body": "Body1", "index": 3}]);
    for (entry, values) in [
        ("sketch", json!({"job": "Platte", "depth_at": pick, "geometry": pick, "tool_number": 1})),
        ("setup", json!({"job": "Platte", "geometry": pick, "zero": "axes", "stock_kind": "box", "stock_max_x": 5})),
        ("setup", json!({"job": "Platte", "zero": "stock_box"})),
        // The stock top of "Start bei" needs the model here (a stock around it): named in words.
        ("model-face", json!({"job": "Platte", "start": "stock", "end": "face", "tool_number": 1})),
    ] {
        update_fields(&mut host, entry, &values.to_string()).unwrap();
    }
    assert_eq!(host.model_calls, 0, "the hook asked the app about the model");
    let e =
        execute_with(&mut host, "sketch", &json!({"job": "Platte", "sketch": "Sketch1", "depth_at": pick, "add": false}).to_string()).unwrap_err();
    assert_eq!(e.field, "depth_at", "{e:?}");
    assert!(e.reason.contains("nicht waagrecht") && e.reason.contains("Werkzeug von +X") && e.reason.contains("quer zu X im Modell"), "{}", e.reason);
}
/// The setup dialog shows what Run would refuse at the field at fault, before Run, and reads only.
#[test]
fn the_setup_dialog_marks_what_the_entry_would_refuse() {
    let mut host = Design::default();
    let reply = hook(&mut host, "setup", json!({"job": "Fehlt"}));
    assert!(reply["job"]["hint"].as_str().unwrap().starts_with("⚠ "), "{reply}");
    execute_with(&mut host, "setup", r#"{"job": "Platte", "new": true}"#).unwrap();
    let reply = hook(&mut host, "setup", json!({"job": "Platte", "remove": true}));
    assert!(reply["remove"]["hint"].as_str().unwrap().contains("einzige Aufspannung"), "{reply}");
    // A value in a field the dialog hides is not sent on Run, so it is no fault.
    let reply = hook(&mut host, "setup", json!({"job": "Platte", "zero": "model_origin", "zero_x": 5}));
    assert!(!reply.to_string().contains('⚠'), "{reply}");
    assert!(hook(&mut host, "setup", json!({"job": "Platte", "zero": "axes", "zero_x": 5})).get("zero_x").is_none());
    let writes = host.0.writes;
    hook(&mut host, "setup", json!({"job": "Platte", "name": "Neu", "orientation": "-z"}));
    assert_eq!(host.0.writes, writes, "the dry run keeps the job unchanged");
    assert!(host.0.job("Platte")["setups"].as_array().unwrap().len() == 1);
}

/// A refusal names the dialog's field, as the app shows only the reason.
#[test]
fn a_refusal_names_the_field_by_its_title() {
    use crate::{explain, refuse};
    assert_eq!(explain("sketch", &refuse("depth_at", "nicht waagrecht")), "Feld „Boden bei“: nicht waagrecht");
    assert_eq!(explain("setup", &refuse("remove", "x")), "Feld „Aufspannung entfernen“: x");
    assert_eq!(explain("setup", &refuse("params", "x")), "x", "a field the dialog lacks");
    assert_eq!(explain("setup", &EntryError::host("model.faces", "weg")), "weg", "a failed command");
}

/// A job name FCam refuses is named with what is wrong in it, so the user finds the field.
#[test]
fn a_refused_job_name_shows_the_name_and_what_is_wrong() {
    let mut host = Design::default();
    let e = execute_with(&mut host, "setup", r#"{"job": "Platte.1/A", "new": true}"#).unwrap_err();
    assert_eq!(e.field, "job");
    assert!(e.reason.contains("„Platte.1/A“ enthält „./“"), "{}", e.reason);
    let e = execute_with(&mut host, "setup", r#"{"job": "  ", "new": true}"#).unwrap_err();
    assert!(e.reason.starts_with("ist leer"), "{}", e.reason);
    assert_eq!(crate::explain("setup", &e), "Feld „Job“: ist leer; den Namen des Jobs eintragen, z. B. job");
}

/// "Start … → Ende …" (FCam 0.54) on "Ende bei": in work Z where the job alone gives the heights,
/// else in words.
#[test]
fn the_operation_dialog_says_where_the_cut_starts_and_ends() {
    /// A block up to Z20 while the setup is made; then the model is gone, as for the hook.
    struct Block {
        design: Design,
        model: bool,
    }
    impl Host for Block {
        fn run(&mut self, command: &str, args: Value) -> Result<Value, EntryError> {
            if command == "document.inspect" && self.model {
                return Ok(json!({"bodies": [{"name": "Platte", "bbox": {"min": [0, 0, 0], "max": [50, 40, 20]}}]}));
            }
            self.design.run(command, args)
        }
    }
    let mut host = Block { design: Design::default(), model: true };
    // A stock of its own sizes up to Z22 and the zero at Z20: the stock top is work Z 2.
    let setup = json!({"job": "Platte", "new": true, "stock_kind": "box", "stock_min_x": 0, "stock_min_y": 0, "stock_min_z": 0,
        "stock_max_x": 50, "stock_max_y": 40, "stock_max_z": 22, "zero": "axes", "zero_x": 0, "zero_y": 0, "zero_z": 20});
    execute_with(&mut host, "setup", &setup.to_string()).unwrap();
    host.model = false;
    let mut host = host.design;
    let line = |host: &mut Design, entry: &str, field: &str, values: Value| hook(host, entry, values)[field]["hint"].as_str().map(str::to_owned);
    let job = |v: Value| {
        let mut v = v;
        v["job"] = json!("Platte");
        v
    };
    assert_eq!(
        line(&mut host, "sketch", "end", job(json!({"start": "stock", "start_offset": 0.5, "end": "depth", "depth": 3}))).as_deref(),
        Some("Boden Z -0,5 (3 mm unter dem Start) · Start Z 2,5 (Rohteil-Oberkante +0,5)")
    );
    assert_eq!(
        line(&mut host, "model-face", "end", job(json!({"start": "face", "start_offset": -1, "end": "pick"}))).as_deref(),
        Some("Boden angeklickte Höhe · Start Fläche / Skizzenebene -1")
    );
    assert_eq!(
        line(&mut host, "sketch-slot", "end", job(json!({"start": "value", "top": 4, "end": "depth"}))).as_deref(),
        Some("Boden Tiefe fehlt · Start Z 4")
    );
    // A chamfer's end is greyed: the line is on "Start".
    assert_eq!(
        line(&mut host, "sketch-edge", "start", job(json!({"kind": "chamfer", "start": "body", "end": "depth"}))).as_deref(),
        Some("Boden aus der Fasenbreite · Start Körper-Oberkante")
    );
    // Without a job the stock is unknown.
    assert_eq!(
        line(&mut host, "sketch", "end", json!({"start": "stock", "end": "depth", "depth": 2})).as_deref(),
        Some("Boden 2 mm unter dem Start · Start Rohteil-Oberkante")
    );
    // The new choices: depth under the face, through the part, a Z value.
    assert_eq!(
        line(&mut host, "sketch", "end", job(json!({"start": "stock", "end": "below", "depth": 2}))).as_deref(),
        Some("Boden 2 mm unter Fläche / Skizzenebene · Start Z 2 (Rohteil-Oberkante)")
    );
    assert_eq!(
        line(&mut host, "sketch", "end", job(json!({"start": "stock", "end": "through", "breakthrough": 0.5}))).as_deref(),
        Some("Boden durch das Teil + 0,5 mm · Start Z 2 (Rohteil-Oberkante)")
    );
    assert_eq!(
        line(&mut host, "sketch", "end", job(json!({"start": "stock", "end": "value", "end_z": -3}))).as_deref(),
        Some("Boden Z -3 · Start Z 2 (Rohteil-Oberkante)")
    );
    // A rectangle (FCam 0.59) counts its depth from the start.
    assert_eq!(
        line(&mut host, "rect", "end", job(json!({"start": "stock", "end": "depth", "depth": 4}))).as_deref(),
        Some("Boden Z -2 (4 mm unter dem Start) · Start Z 2 (Rohteil-Oberkante)")
    );
    // Other entries, and a call without `start`: no line.
    assert!(line(&mut host, "about", "end", job(json!({"start": "stock", "end": "depth"}))).is_none());
    assert!(line(&mut host, "sketch", "end", job(json!({"depth": 2}))).is_none());
}
