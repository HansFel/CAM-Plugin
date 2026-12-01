//! The zero modes against a recorded design: every corner, the union of two body boxes, the stored
//! point for a zero that does not follow, and the refusals. All values are worked out by hand.

use serde_json::{Value, json};

use crate::{EntryError, Host};

use super::{BoxCorner, BoxSide, ZeroMode, ZeroSetup, current, current_with, model_box, resolve};
use crate::stock::StockShape;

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
        assert_eq!(command, "document.inspect", "a zero reads only the model's boxes");
        self.calls += 1;
        Ok(self.reply.clone())
    }
}

/// The one body every box test uses: 120 × 80 × 25 centred on the origin in XY, from Z 0 up.
fn plate() -> Design {
    Design::new(&[("Body1", [-60.0, -40.0, 0.0], [60.0, 40.0, 25.0])])
}

#[test]
fn the_defaults_are_the_model_origin_with_the_lowest_corner() {
    let zero = ZeroSetup::default();
    assert_eq!(zero.mode, ZeroMode::ModelOrigin);
    assert_eq!(zero.at, [0.0; 3]);
    assert!(!zero.follows);
    assert_eq!(zero.corner, BoxCorner { x: BoxSide::Min, y: BoxSide::Min, z: BoxSide::Min });
    // The same from an empty object, and a round trip keeps it.
    let parsed: ZeroSetup = serde_json::from_value(json!({})).expect("an empty zero");
    assert_eq!(parsed, zero);
    let text = serde_json::to_string(&zero).expect("a zero is written");
    let back: ZeroSetup = serde_json::from_str(&text).expect("a zero is read");
    assert_eq!(back, zero);
    // Unknown fields are refused rather than dropped.
    assert!(serde_json::from_value::<ZeroSetup>(json!({"mode": "point", "x": 1.0})).is_err());
}

#[test]
fn a_box_corner_takes_a_side_per_axis() {
    let (min, max) = ([-60.0, -40.0, 0.0], [60.0, 40.0, 25.0]);
    assert_eq!(BoxCorner::default().point(min, max), [-60.0, -40.0, 0.0]);
    let centre = BoxCorner { x: BoxSide::Center, y: BoxSide::Center, z: BoxSide::Center };
    assert_eq!(centre.point(min, max), [0.0, 0.0, 12.5]);
    let mixed = BoxCorner { x: BoxSide::Max, y: BoxSide::Min, z: BoxSide::Center };
    assert_eq!(mixed.point(min, max), [60.0, -40.0, 12.5]);
    let all_max = BoxCorner { x: BoxSide::Max, y: BoxSide::Max, z: BoxSide::Max };
    assert_eq!(all_max.point(min, max), [60.0, 40.0, 25.0]);
    // The JSON shape the setup contract uses: one side per axis, the rest defaulted.
    let parsed: BoxCorner = serde_json::from_value(json!({"x": "max", "z": "center"})).expect("a corner");
    assert_eq!(parsed, BoxCorner { x: BoxSide::Max, y: BoxSide::Min, z: BoxSide::Center });
    assert!(serde_json::from_value::<BoxCorner>(json!({"w": "max"})).is_err());
}

#[test]
fn the_model_box_is_the_union_of_every_body() {
    let mut design = Design::new(&[("Body1", [-60.0, -40.0, 0.0], [60.0, 40.0, 25.0]), ("Body2", [-10.0, -10.0, 0.0], [10.0, 10.0, 50.0])]);
    let (min, max) = model_box(&mut design).expect("a union box");
    assert_eq!(min, [-60.0, -40.0, 0.0]);
    assert_eq!(max, [60.0, 40.0, 50.0]);
    assert_eq!(design.calls, 1);
}

#[test]
fn a_box_zero_takes_its_corner_from_the_model_when_it_follows() {
    let mut design = plate();
    let zero = ZeroSetup {
        mode: ZeroMode::ModelBox,
        at: [9.0, 9.0, 9.0],
        corner: BoxCorner { x: BoxSide::Max, y: BoxSide::Min, z: BoxSide::Max },
        follows: true,
        ..ZeroSetup::default()
    };
    assert_eq!(resolve(&mut design, &zero, None).expect("the box"), [60.0, -40.0, 25.0]);
    assert_eq!(current(&mut design, &zero).expect("the box follows"), [60.0, -40.0, 25.0]);
    assert_eq!(design.calls, 2, "each resolution reads the model once");
}

#[test]
fn a_zero_that_does_not_follow_uses_its_stored_point() {
    let mut design = plate();
    let fixed = ZeroSetup { mode: ZeroMode::ModelBox, at: [1.0, 2.0, 3.0], corner: BoxCorner::default(), follows: false, ..ZeroSetup::default() };
    assert_eq!(current(&mut design, &fixed).expect("the stored point"), [1.0, 2.0, 3.0]);
    let picked = ZeroSetup { mode: ZeroMode::Axes, at: [-10.0, 5.0, 0.0], ..fixed };
    assert_eq!(current(&mut design, &picked).expect("the picked axes"), [-10.0, 5.0, 0.0]);
    let point = ZeroSetup { mode: ZeroMode::Point, at: [4.0, 5.0, 6.0], ..fixed };
    assert_eq!(current(&mut design, &point).expect("the picked point"), [4.0, 5.0, 6.0]);
    let origin = ZeroSetup { mode: ZeroMode::ModelOrigin, at: [7.0, 8.0, 9.0], ..fixed };
    assert_eq!(current(&mut design, &origin).expect("the model origin"), [0.0, 0.0, 0.0]);
    assert_eq!(design.calls, 0, "a stored zero does not read the model");
}

#[test]
fn a_point_zero_must_be_finite() {
    let mut design = plate();
    let broken = ZeroSetup { mode: ZeroMode::Point, at: [f64::NAN, 0.0, 0.0], ..ZeroSetup::default() };
    let e = resolve(&mut design, &broken, None).unwrap_err();
    assert_eq!(e.field, "zero");
    assert_eq!(current(&mut design, &broken).unwrap_err().field, "zero");
}

#[test]
fn the_stock_box_takes_its_corner_from_the_setups_stock() {
    let mut design = plate();
    let corner = BoxCorner { x: BoxSide::Min, y: BoxSide::Center, z: BoxSide::Max };
    let zero = ZeroSetup { mode: ZeroMode::StockBox, at: [1.0, 2.0, 3.0], corner, follows: true, ..ZeroSetup::default() };
    // Without the stock there is nothing to take the corner from.
    let e = resolve(&mut design, &zero, None).unwrap_err();
    assert_eq!(e.field, "zero");
    assert!(e.reason.contains("Rohteil"), "{e:?}");
    // A box 5 mm round the plate: X−65, the middle Y 0, the top Z 30; a bar of r 80 from Z −2 to 28.
    let stock = StockShape::Box { min: [-65.0, -45.0, -5.0], max: [65.0, 45.0, 30.0] };
    assert_eq!(resolve(&mut design, &zero, Some(&stock)).expect("the stock's corner"), [-65.0, 0.0, 30.0]);
    let bar = StockShape::Round { center: [0.0, 0.0], radius: 80.0, z0: -2.0, z1: 28.0 };
    assert_eq!(current_with(&mut design, &zero, Some(&bar)).expect("the bar's corner"), [-80.0, 0.0, 28.0]);
    assert_eq!(design.calls, 0, "the stock is given, the model is not read");
    // Without following, the stored point stays in use like any stored zero.
    let fixed = ZeroSetup { follows: false, ..zero };
    assert_eq!(current(&mut design, &fixed).expect("the stored point"), [1.0, 2.0, 3.0]);
}

#[test]
fn a_body_without_a_box_and_an_empty_design_are_refused() {
    let mut empty = Design::reply(json!({"bodies": []}));
    let e = model_box(&mut empty).unwrap_err();
    assert_eq!(e.field, "zero");
    assert!(e.reason.contains("keinen Körper"), "{e:?}");
    let mut no_box = Design::reply(json!({"bodies": [{"name": "Body1"}]}));
    let e = model_box(&mut no_box).unwrap_err();
    assert_eq!(e.command.as_deref(), Some("document.inspect"));
    assert!(e.reason.contains("Body1"), "{e:?}");
    let mut broken = Design::new(&[("Body1", [0.0, 0.0, 0.0], [0.0, 10.0, 10.0])]);
    let e = model_box(&mut broken).unwrap_err();
    assert_eq!(e.field, "zero");
    assert!(e.reason.contains("Body1"), "{e:?}");
}
