//! The setup sheet, with values worked out by hand.

use super::{Sheet, SheetOperation, duration, escape, file_name, html, stock_in_work, warnings};
use crate::stock::StockShape;
use crate::turn::Orientation;
use fcam_core::{Tool, ToolKind};
use serde_json::json;

#[test]
fn the_sheet_is_named_after_its_program() {
    assert_eq!(file_name("Platte.ngc"), "Platte.einrichteblatt.html");
    assert_eq!(file_name("Platte Rückseite _2_.h"), "Platte Rückseite _2_.einrichteblatt.html");
    assert_eq!(file_name("ohne"), "ohne.einrichteblatt.html");
}

#[test]
fn times_read_as_minutes_and_seconds() {
    assert_eq!(duration(45.0), "45 s");
    assert_eq!(duration(180.0), "3 min");
    assert_eq!(duration(200.4), "3 min 20 s");
    assert_eq!(duration(3900.0), "1 h 5 min");
    assert_eq!(duration(-5.0), "0 s");
}

#[test]
fn names_are_escaped() {
    assert_eq!(escape("<b>Tasche & \"Nut\"</b>"), "&lt;b&gt;Tasche &amp; &quot;Nut&quot;&lt;/b&gt;");
}

#[test]
fn the_stock_is_turned_into_the_setups_frame_about_the_zero() {
    // From above with the zero on the top corner: the box 0..80 × 0..60 × 0..10 is 0..80 × 0..60 × -10..0.
    let shape = StockShape::Box { min: [0.0, 0.0, 0.0], max: [80.0, 60.0, 10.0] };
    assert_eq!(stock_in_work(&shape, [0.0, 0.0, 10.0], Orientation::PlusZ.into()), ([0.0, 0.0, -10.0], [80.0, 60.0, 0.0]));
    // From +X (setup X = model Y, Y = model Z, Z = model X), zero (50, 0, 20): x 0..60, y -20..-10, z -50..30.
    assert_eq!(stock_in_work(&shape, [50.0, 0.0, 20.0], Orientation::PlusX.into()), ([0.0, -20.0, -50.0], [60.0, -10.0, 30.0]));
    // A bar as the box round it.
    let bar = StockShape::Round { center: [0.0, 0.0], radius: 10.0, z0: 0.0, z1: 30.0 };
    assert_eq!(stock_in_work(&bar, [0.0, 0.0, 30.0], Orientation::PlusZ.into()), ([-10.0, -10.0, -30.0], [10.0, 10.0, 0.0]));
}

fn endmill(number: u32, diameter: f64, stick_out: Option<f64>) -> Tool {
    let mut t = Tool::new(number, ToolKind::FlatEndmill, diameter, 20.0);
    t.stick_out = stick_out;
    t.spindle_rpm = Some(12000.0);
    t.feed = Some(600.0);
    t
}

fn op(number: usize, name: &str, tool: u32, lowest: f64, skip: bool) -> SheetOperation {
    SheetOperation {
        number,
        name: name.into(),
        detail: " · Tiefe 10 · Zustellung 5".into(),
        tools: vec![tool],
        skip,
        seconds: if skip { None } else { Some(200.0) },
        lowest: if skip { None } else { Some(lowest) },
    }
}

fn sheet<'a>(tools: Vec<&'a Tool>, readback: &'a serde_json::Value) -> Sheet<'a> {
    Sheet {
        job: "Platte",
        setup: "Aufspannung 1",
        program_file: "Platte.ngc",
        control: "LinuxCNC",
        work_offset: "G54".into(),
        approach: "über Z 10 (höchster Punkt des Programms), dann quer, dann hinunter".to_owned(),
        orientation: Orientation::PlusZ.into(),
        zero: [0.0, 0.0, 10.0],
        zero_note: " (Modellkasten X min Y min Z max)".into(),
        stock_label: "Kasten um das Modell".into(),
        stock: Some(StockShape::Box { min: [0.0, 0.0, 0.0], max: [80.0, 60.0, 10.0] }),
        coolant: false,
        tools,
        cutting: [(1, (vec![12000.0], vec![600.0, 450.0]))].into(),
        operations: vec![op(1, "Kontur <außen>", 1, -10.5, false), op(2, "Alte Tasche", 1, 0.0, true)],
        travel: Some(([-8.0, -8.0, -10.5], [88.0, 68.0, 5.0])),
        seconds: Some(430.0),
        readback: Some(readback),
    }
}

#[test]
fn a_tool_too_short_for_its_deepest_cut_is_named() {
    let readback = json!({"within": true, "max_deviation": 0.0, "allowed": 0.01});
    // The cut goes 10.5 below the stock's top (Z 0): 8 mm out of the holder is too short, 12 is not.
    let short = endmill(1, 6.0, Some(8.0));
    let w = warnings(&sheet(vec![&short], &readback));
    assert_eq!(w, vec!["T1: schneidet 10,5 mm unter der Rohteil-Oberkante, steht aber nur 8 mm aus dem Halter".to_owned()]);
    let long = endmill(1, 6.0, Some(12.0));
    assert!(warnings(&sheet(vec![&long], &readback)).is_empty());
    let unknown = endmill(1, 6.0, None);
    assert!(warnings(&sheet(vec![&unknown], &readback)).is_empty(), "no stick-out given: nothing to compare");
}

#[test]
fn the_page_says_where_the_zero_is_on_the_stock_and_lists_tools_and_operations() {
    let readback = json!({"within": true, "max_deviation": 0.0004, "allowed": 0.0103});
    let t1 = endmill(1, 6.0, Some(8.0));
    let page = html(&sheet(vec![&t1], &readback));
    assert!(page.starts_with("<!doctype html>"));
    assert!(!page.contains("<script") && !page.contains("http"), "self-contained");
    assert!(page.contains("Anfahrt") && page.contains("über Z 10 (höchster Punkt des Programms)"), "{page}");
    // The zero on the top corner X− Y− of the 80 × 60 × 10 box.
    assert!(page.contains("80 × 60 × 10 mm"), "{page}");
    assert!(page.contains("X 0 von der Kante X−, 80 bis zur Kante X+"), "{page}");
    assert!(page.contains("Z 0 unter der Oberkante, 10 über der Unterseite"), "{page}");
    assert!(page.contains("X 0 … +80 · Y 0 … +60 · Z −10 … 0"), "{page}");
    // The tool row, its deepest point and the warning.
    assert!(page.contains("<td>T1</td><td>Schaftfräser</td><td class=\"n\">6</td>"), "{page}");
    // Speed and feed as the program runs them: two feeds of two operations.
    assert!(page.contains("<td class=\"n\">12000</td><td class=\"n\">600 / 450</td>"), "{page}");
    assert!(page.contains("Z −10,5"), "{page}");
    assert!(page.contains("steht aber nur 8 mm aus dem Halter"), "{page}");
    // The operations: the name escaped, the skipped one crossed out, the times.
    assert!(page.contains("Kontur &lt;außen&gt;"));
    assert!(page.contains("<tr class=\"skip\"><td class=\"n\">2</td><td>Alte Tasche</td>"), "{page}");
    assert!(page.contains("übersprungen · Tiefe 10"), "{page}");
    assert!(page.contains("3 min 20 s") && page.contains("7 min 10 s"), "{page}");
    assert!(page.contains("X −8 … +88 · Y −8 … +68 · Z −10,5 … +5"), "{page}");
    assert!(page.contains("größte Abweichung 0 mm (erlaubt 0,01 mm)"), "{page}");
    assert!(page.contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn a_program_that_does_not_read_back_says_not_to_run_it() {
    let readback = json!({"within": false, "max_deviation": 0.5, "allowed": 0.01});
    let t1 = endmill(1, 6.0, None);
    let page = html(&sheet(vec![&t1], &readback));
    assert!(page.contains("nicht fahren"), "{page}");
    let mut without_stock = sheet(vec![&t1], &readback);
    without_stock.stock = None;
    assert!(html(&without_stock).contains("ohne Modell nicht bestimmt"));
}
