//! `starting_speeds` against the formulas in `fcam-core`'s cutting.rs, with values derived by
//! hand: rpm = vc·1000 / (π·D), capped at `max_rpm`; feed = rpm · z · fz for a mill,
//! rpm · fz for a drill, rpm · pitch for a tap.

use std::f64::consts::PI;

use fcam_core::{Tool, ToolKind};

use super::starting_speeds;

#[test]
fn a_6mm_flat_endmill_in_aluminium() {
    // A mill in aluminium starts with vc 250 m/min and fz 0.010 × D = 0.06 mm; 2 flutes.
    let tool = Tool::new(1, ToolKind::FlatEndmill, 6.0, 20.0);
    let rpm = 250.0 * 1000.0 / (PI * 6.0);
    let feed = rpm * 2.0 * 0.06;
    assert_eq!(starting_speeds(&tool, "aluminium", None).unwrap(), (feed.round(), rpm.round()));
}

#[test]
fn the_spindle_speed_is_capped_at_max_rpm_and_the_feed_follows() {
    let tool = Tool::new(1, ToolKind::FlatEndmill, 6.0, 20.0);
    // Uncapped that would be rpm 13262.9; capped at 10000 the feed follows: 10000 · 2 · 0.06.
    assert_eq!(starting_speeds(&tool, "aluminium", Some(10000.0)).unwrap(), (1200.0, 10000.0));
}

#[test]
fn an_8mm_drill_in_steel() {
    // A drill in steel starts with vc 25 m/min and fz 0.015 × 8 = 0.12 mm per revolution.
    let tool = Tool::new(2, ToolKind::Drill, 8.0, 30.0);
    let rpm = 25.0 * 1000.0 / (PI * 8.0);
    let feed = rpm * 0.12;
    assert_eq!(starting_speeds(&tool, "steel", None).unwrap(), (feed.round(), rpm.round()));
}

#[test]
fn a_tap_feeds_one_pitch_per_turn() {
    // An M8 × 1.25 tap in steel: the drill table's vc 25 m/min slowed to 30 % = 7.5; the feed
    // is the pitch per turn, whatever the cutting data say.
    let mut tool = Tool::new(3, ToolKind::Tap, 8.0, 20.0);
    tool.pitch = Some(1.25);
    let rpm = 7.5 * 1000.0 / (PI * 8.0);
    let feed = rpm * 1.25;
    assert_eq!(starting_speeds(&tool, "steel", None).unwrap(), (feed.round(), rpm.round()));
}

#[test]
fn an_unknown_material_is_refused_listing_the_known_ones() {
    let tool = Tool::new(1, ToolKind::FlatEndmill, 6.0, 20.0);
    let e = starting_speeds(&tool, "titanium", None).unwrap_err();
    assert_eq!(e.field, "material");
    assert!(e.reason.contains("aluminium") && e.reason.contains("wood"), "{e:?}");
}
