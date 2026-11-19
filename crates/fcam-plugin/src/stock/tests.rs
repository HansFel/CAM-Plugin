//! The stock kinds against a recorded design: a 120 × 80 × 25 plate, every refusal, the volumes,
//! the box a preview and a simulation take, and the stock of the preceding setup. All values are
//! worked out by hand.

use std::f64::consts::PI;

use serde_json::{Value, json};

use crate::{EntryError, Host};

use super::{StockKind, StockSetup, StockShape, mm, resolve};

/// A design whose `document.inspect` answer lists the given bodies: name, box min, box max.
struct Design {
    reply: Value,
    calls: usize,
}

impl Design {
    fn new(bodies: &[(&str, [f64; 3], [f64; 3])]) -> Design {
        let bodies: Vec<Value> = bodies.iter().map(|(name, min, max)| json!({"name": name, "bbox": {"min": min, "max": max}})).collect();
        Design { reply: json!({"bodies": bodies}), calls: 0 }
    }

    fn reply(reply: Value) -> Design {
        Design { reply, calls: 0 }
    }
}

impl Host for Design {
    fn run(&mut self, command: &str, _: Value) -> Result<Value, EntryError> {
        assert_eq!(command, "document.inspect", "a stock reads only the model's boxes");
        self.calls += 1;
        Ok(self.reply.clone())
    }
}

/// The one body every stock test uses: 120 × 80 × 25, centred in XY, from Z 0 up.
fn plate() -> Design {
    Design::new(&[("Body1", [-60.0, -40.0, 0.0], [60.0, 40.0, 25.0])])
}

/// A stock setup from its JSON, with the other kinds' defaults filled in.
fn stock(value: Value) -> StockSetup {
    serde_json::from_value(value).expect("a stock setup")
}

#[test]
fn the_defaults_are_a_box_around_the_model_without_a_margin() {
    let setup = StockSetup::default();
    assert_eq!(setup.kind, StockKind::ModelBox);
    assert_eq!(setup.margin, 0.0);
    assert_eq!(setup.material, "");
    // The same from an empty object, and a round trip keeps it.
    let parsed: StockSetup = serde_json::from_value(json!({})).expect("an empty stock");
    assert_eq!(parsed, setup);
    let text = serde_json::to_string(&setup).expect("a stock is written");
    let back: StockSetup = serde_json::from_str(&text).expect("a stock is read");
    assert_eq!(back, setup);
    // Unknown fields are refused rather than dropped.
    assert!(serde_json::from_value::<StockSetup>(json!({"kind": "box", "depth": 3.0})).is_err());
    // The kinds are the snake_case names the setup's form and job file use.
    for (kind, name) in [
        (StockKind::ModelBox, "model_box"),
        (StockKind::Box, "box"),
        (StockKind::Round, "round"),
        (StockKind::Tube, "tube"),
        (StockKind::Solid, "solid"),
        (StockKind::FromPreceding, "from_preceding"),
    ] {
        assert_eq!(serde_json::to_value(kind).expect("a kind"), json!(name));
    }
    // A partial stock keeps the defaults of the fields it does not name.
    let round = stock(json!({"kind": "round", "diameter": 80.0}));
    assert_eq!(round.center, [50.0, 50.0]);
    assert_eq!(round.base, 0.0);
    assert_eq!(round.height, 50.0);
}

#[test]
fn a_model_box_stock_grows_by_the_margin() {
    let mut design = plate();
    let shape = resolve(&mut design, &stock(json!({"margin": 5.0})), None).expect("the model box plus 5 mm");
    assert_eq!(shape, StockShape::Box { min: [-65.0, -45.0, -5.0], max: [65.0, 45.0, 30.0] });
    assert_eq!(shape.min_max(), ([-65.0, -45.0, -5.0], [65.0, 45.0, 30.0]));
    assert!((shape.volume() - 409_500.0).abs() < 1e-9, "130 × 90 × 35 mm³");
    assert_eq!(design.calls, 1);
    // Without a margin the stock is exactly the part's box.
    let exact = resolve(&mut design, &StockSetup::default(), None).expect("the model box");
    assert_eq!(exact, StockShape::Box { min: [-60.0, -40.0, 0.0], max: [60.0, 40.0, 25.0] });
}

#[test]
fn a_bad_margin_is_refused_before_the_model_is_read() {
    let mut design = plate();
    for margin in [-1.0, 10_001.0] {
        let e = resolve(&mut design, &stock(json!({"margin": margin})), None).unwrap_err();
        assert_eq!(e.field, "margin", "margin {margin}");
    }
    let not_a_number = StockSetup { margin: f64::NAN, ..StockSetup::default() };
    assert_eq!(resolve(&mut design, &not_a_number, None).unwrap_err().field, "margin");
    assert_eq!(design.calls, 0, "the numbers alone are wrong");
}

#[test]
fn a_fixed_box_must_hold_the_whole_part() {
    let mut design = plate();
    let holds = stock(json!({"kind": "box", "min": [-60.0, -40.0, 0.0], "max": [60.0, 40.0, 25.0]}));
    assert_eq!(resolve(&mut design, &holds, None).expect("an exact box"), StockShape::Box { min: [-60.0, -40.0, 0.0], max: [60.0, 40.0, 25.0] });
    // 1 mm short in X, half a millimetre low in Z.
    let short_x = stock(json!({"kind": "box", "min": [-60.0, -40.0, 0.0], "max": [59.0, 40.0, 25.0]}));
    let e = resolve(&mut design, &short_x, None).unwrap_err();
    assert_eq!(e.field, "stock");
    assert!(e.reason.contains("X") && e.reason.contains("1 mm fehlen"), "{e:?}");
    let low = stock(json!({"kind": "box", "min": [-60.0, -40.0, 0.5], "max": [60.0, 40.0, 25.0]}));
    let e = resolve(&mut design, &low, None).unwrap_err();
    assert!(e.reason.contains("Z") && e.reason.contains("0,5 mm fehlen"), "{e:?}");
    // A box without extent is refused from its own numbers, without the model.
    let flat = stock(json!({"kind": "box", "min": [0.0, 0.0, 0.0], "max": [0.0, 10.0, 10.0]}));
    let e = resolve(&mut design, &flat, None).unwrap_err();
    assert_eq!(e.field, "max");
    assert!(e.reason.contains("X"), "{e:?}");
}

#[test]
fn a_round_bar_is_checked_at_its_corners_and_height() {
    let mut design = plate();
    let holds = stock(json!({"kind": "round", "center": [0.0, 0.0], "diameter": 160.0, "base": 0.0, "height": 25.0}));
    let shape = resolve(&mut design, &holds, None).expect("r 80 holds the 72,1 mm corner");
    assert_eq!(shape.min_max(), ([-80.0, -80.0, 0.0], [80.0, 80.0, 25.0]));
    assert!((shape.volume() - PI * 6400.0 * 25.0).abs() < 1e-6);
    // r 75 still holds the farthest corner (60, 40) at 72.11 mm.
    let tight = stock(json!({"kind": "round", "center": [0.0, 0.0], "diameter": 150.0, "base": 0.0, "height": 25.0}));
    resolve(&mut design, &tight, None).expect("r 75 holds 72,11 mm");
    // r 70 does not: 72.111 − 70 = 2.111 mm missing at a far corner (the two are level).
    let small = stock(json!({"kind": "round", "center": [0.0, 0.0], "diameter": 140.0, "base": 0.0, "height": 25.0}));
    let e = resolve(&mut design, &small, None).unwrap_err();
    assert_eq!(e.field, "stock");
    assert!(e.reason.contains("Ecke (") && e.reason.contains("2,111 mm fehlen"), "{e:?}");
    // Half a millimetre low at the bottom.
    let low = stock(json!({"kind": "round", "center": [0.0, 0.0], "diameter": 160.0, "base": 0.5, "height": 25.0}));
    let e = resolve(&mut design, &low, None).unwrap_err();
    assert!(e.reason.contains("Z") && e.reason.contains("0,5 mm fehlen"), "{e:?}");
    // The top of the bar must reach the part's top.
    let short = stock(json!({"kind": "round", "center": [0.0, 0.0], "diameter": 160.0, "base": 0.0, "height": 20.0}));
    let e = resolve(&mut design, &short, None).unwrap_err();
    assert!(e.reason.contains("endet bei Z 20") && e.reason.contains("5 mm fehlen"), "{e:?}");
}

#[test]
fn a_tube_is_checked_against_its_bore() {
    // A block from X 40 to 60 beside the bar's axis: its nearest point is 40 mm out, so a
    // 30 mm bore misses it and a 45 mm bore cuts into it.
    let mut design = Design::new(&[("Ring", [40.0, -10.0, 0.0], [60.0, 10.0, 25.0])]);
    let holds = stock(json!({"kind": "tube", "center": [0.0, 0.0], "diameter": 160.0, "inner_diameter": 60.0, "base": 0.0, "height": 25.0}));
    let shape = resolve(&mut design, &holds, None).expect("r 80 with a 30 mm bore clears the block at 40 mm");
    assert_eq!(shape.min_max(), ([-80.0, -80.0, 0.0], [80.0, 80.0, 25.0]));
    assert!((shape.volume() - PI * (6400.0 - 900.0) * 25.0).abs() < 1e-6);
    // A 45 mm bore reaches the part's nearest point at 40 mm from the centre.
    let bored = stock(json!({"kind": "tube", "center": [0.0, 0.0], "diameter": 160.0, "inner_diameter": 90.0, "base": 0.0, "height": 25.0}));
    let e = resolve(&mut design, &bored, None).unwrap_err();
    assert_eq!(e.field, "stock");
    assert!(e.reason.contains("Bohrung") && e.reason.contains("40 mm von der Mitte"), "{e:?}");
    // A part around the bar's axis is cut by any bore.
    let mut centred = plate();
    let e = resolve(&mut centred, &holds, None).unwrap_err();
    assert!(e.reason.contains("0 mm von der Mitte"), "{e:?}");
    for inner in [0.0, 160.0, 200.0] {
        let e = resolve(&mut design, &stock(json!({"kind": "tube", "inner_diameter": inner})), None).unwrap_err();
        assert_eq!(e.field, "inner_diameter", "inner {inner}");
    }
}

#[test]
fn a_solid_stock_is_the_box_of_its_body() {
    let mut design = Design::new(&[("Body1", [-60.0, -40.0, 0.0], [60.0, 40.0, 25.0]), ("Rohling", [-100.0, -75.0, -5.0], [100.0, 75.0, 35.0])]);
    let shape = resolve(&mut design, &stock(json!({"kind": "solid", "body": "Rohling"})), None).expect("the block's box");
    assert_eq!(shape, StockShape::Box { min: [-100.0, -75.0, -5.0], max: [100.0, 75.0, 35.0] });
    assert!((shape.volume() - 1_200_000.0).abs() < 1e-9, "200 × 150 × 40 mm³");
    assert_eq!(design.calls, 2, "the body's box and the model's");
    // An unknown body and a body without a box are refused by its name.
    let e = resolve(&mut design, &stock(json!({"kind": "solid", "body": "Klotz"})), None).unwrap_err();
    assert_eq!(e.field, "body");
    assert!(e.reason.contains("Klotz"), "{e:?}");
    let mut no_box = Design::reply(json!({"bodies": [{"name": "Rohling"}]}));
    let e = resolve(&mut no_box, &stock(json!({"kind": "solid", "body": "Rohling"})), None).unwrap_err();
    assert_eq!(e.field, "body");
    assert!(e.reason.contains("Rohling"), "{e:?}");
    // A body that is not the whole part is refused like a box that is too small.
    let mut smaller = Design::new(&[("Body1", [-60.0, -40.0, 0.0], [60.0, 40.0, 25.0]), ("Klotz", [-20.0, -10.0, 0.0], [20.0, 10.0, 25.0])]);
    let e = resolve(&mut smaller, &stock(json!({"kind": "solid", "body": "Klotz"})), None).unwrap_err();
    assert_eq!(e.field, "stock");
    // An empty name is refused before the model is read.
    let mut design = plate();
    let e = resolve(&mut design, &stock(json!({"kind": "solid", "body": ""})), None).unwrap_err();
    assert_eq!(e.field, "body");
    assert_eq!(design.calls, 0);
}

#[test]
fn the_stock_of_the_preceding_setup_is_taken_unchanged() {
    let mut design = plate();
    let previous = StockShape::Box { min: [-65.0, -45.0, -5.0], max: [65.0, 45.0, 30.0] };
    let setup = stock(json!({"kind": "from_preceding"}));
    assert_eq!(resolve(&mut design, &setup, Some(&previous)).expect("the preceding stock"), previous);
    assert_eq!(design.calls, 1, "the model is checked once");
    // Without a setup before it, there is nothing to continue from.
    let e = resolve(&mut design, &setup, None).unwrap_err();
    assert_eq!(e.field, "kind");
    assert!(e.reason.contains("davor"), "{e:?}");
    // A preceding stock that no longer holds the model is refused too.
    let too_small = StockShape::Box { min: [-60.0, -40.0, 0.0], max: [60.0, 40.0, 24.0] };
    let e = resolve(&mut design, &setup, Some(&too_small)).unwrap_err();
    assert_eq!(e.field, "stock");
    assert!(e.reason.contains("Z") && e.reason.contains("1 mm fehlen"), "{e:?}");
}

#[test]
fn only_a_real_material_group_is_taken() {
    let mut design = plate();
    for material in ["aluminium", "", "inconel 718"] {
        resolve(&mut design, &stock(json!({"material": material})), None).expect("a material group");
    }
    let long = "x".repeat(65);
    for material in [" aluminium", "stahl\n", long.as_str()] {
        let e = resolve(&mut design, &stock(json!({"material": material})), None).unwrap_err();
        assert_eq!(e.field, "material", "material {material:?}");
    }
}

#[test]
fn coordinates_must_be_finite_and_sane() {
    let mut design = plate();
    let cases = [
        (json!({"kind": "box", "min": [2_000_000.0, 0.0, 0.0]}), "min"),
        (json!({"kind": "round", "center": [0.0, 2_000_000.0]}), "center"),
        (json!({"kind": "round", "diameter": 0.0}), "diameter"),
        (json!({"kind": "round", "height": 0.0}), "height"),
        (json!({"kind": "round", "base": 2_000_000.0}), "base"),
    ];
    for (value, field) in cases {
        let e = resolve(&mut design, &stock(value.clone()), None).unwrap_err();
        assert_eq!(e.field, field, "{value}");
    }
    // JSON has no NaN, so a corrupted job is built as the struct.
    let nan_max = StockSetup { kind: StockKind::Box, max: [1.0, f64::NAN, 1.0], ..StockSetup::default() };
    assert_eq!(resolve(&mut design, &nan_max, None).unwrap_err().field, "max");
    let nan_diameter = StockSetup { kind: StockKind::Round, diameter: f64::NAN, ..StockSetup::default() };
    assert_eq!(resolve(&mut design, &nan_diameter, None).unwrap_err().field, "diameter");
    assert_eq!(design.calls, 0, "the numbers are wrong before the model is read");
}

#[test]
fn the_shape_gives_the_box_the_volume_and_the_simulation_grid() {
    let box_shape = StockShape::Box { min: [-10.0, -20.0, -5.0], max: [30.0, 40.0, 15.0] };
    assert_eq!(box_shape.min_max(), ([-10.0, -20.0, -5.0], [30.0, 40.0, 15.0]));
    assert!((box_shape.volume() - 48_000.0).abs() < 1e-9, "40 × 60 × 20 mm³");
    let map = box_shape.stock_map(1.0).expect("a 1 mm grid");
    assert_eq!(map.size(), (40, 60));
    assert_eq!(map.origin().x, -10.0);
    assert_eq!(map.origin().y, -20.0);
    let round = StockShape::Round { center: [0.0, 0.0], radius: 80.0, z0: 0.0, z1: 25.0 };
    assert_eq!(round.min_max(), ([-80.0, -80.0, 0.0], [80.0, 80.0, 25.0]));
    let map = round.stock_map(1.0).expect("a 1 mm grid");
    assert_eq!(map.size(), (160, 160));
    // A tube is refused rather than simulated as a solid bar, and a bad cell is named.
    let tube = StockShape::Tube { center: [0.0, 0.0], outer: 80.0, inner: 30.0, z0: 0.0, z1: 25.0 };
    let e = tube.stock_map(1.0).unwrap_err();
    assert_eq!(e.field, "stock");
    assert!(e.reason.contains("Rohr"), "{e:?}");
    let e = box_shape.stock_map(0.0).unwrap_err();
    assert_eq!(e.field, "stock");
}

#[test]
fn german_numbers_keep_a_comma_and_no_trailing_zeros() {
    assert_eq!(mm(2.1111), "2,111");
    assert_eq!(mm(1.0), "1");
    assert_eq!(mm(0.5), "0,5");
    assert_eq!(mm(-0.0), "0");
    assert_eq!(mm(0.0004), "0");
    assert_eq!(mm(-65.0), "-65");
}
