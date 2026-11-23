//! The view's geometry, with values worked out by hand.

use super::{Fit, Projection, bounds, colour, nice_step, pan_for_zoom};
use crate::model::{PathOperation, Paths, Run, Stock};
use eframe::egui::{Pos2, Rect, Vec2};
use std::collections::BTreeSet;

fn paths() -> Paths {
    Paths {
        job: "Platte".into(),
        setup: Some("Aufspannung 1".into()),
        stock: Some(Stock::Box { min: [-5.0, -5.0, -20.0], max: [65.0, 45.0, 0.0] }),
        operations: vec![
            PathOperation {
                number: 1,
                name: "Kontur".into(),
                runs: vec![
                    Run { rapid: true, points: vec![[0.0, 0.0, 5.0], [-3.0, -3.0, 5.0]] },
                    Run { rapid: false, points: vec![[-3.0, -3.0, 5.0], [-3.0, -3.0, -5.0], [43.0, -3.0, -5.0]] },
                ],
                ..Default::default()
            },
            PathOperation {
                number: 2,
                name: "Weit weg".into(),
                runs: vec![Run { rapid: false, points: vec![[100.0, 80.0, -2.0], [120.0, 80.0, -2.0]] }],
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

#[test]
fn the_bounds_hold_the_shown_paths_the_stock_and_the_zero() {
    let p = paths();
    let none = BTreeSet::new();
    assert_eq!(bounds(&p, Projection::Top, &none, true), [-5.0, -5.0, 120.0, 80.0]);
    // Operation 2 hidden: the stock and operation 1 are left.
    let hidden: BTreeSet<usize> = [2].into();
    assert_eq!(bounds(&p, Projection::Top, &hidden, true), [-5.0, -5.0, 65.0, 45.0]);
    // From the front, Z up: the stock's -20..0 and the paths up to Z 5.
    assert_eq!(bounds(&p, Projection::Front, &hidden, true), [-5.0, -20.0, 65.0, 5.0]);
    assert_eq!(bounds(&p, Projection::Front, &hidden, false), [-5.0, -20.0, 65.0, 5.0], "the cut starts at Z 5 too");
    // Only a rapid and no stock: without rapids just the zero is left.
    let mut rapid_only = paths();
    rapid_only.stock = None;
    rapid_only.operations.truncate(1);
    rapid_only.operations[0].runs.truncate(1);
    assert_eq!(bounds(&rapid_only, Projection::Side, &none, false), [0.0, 0.0, 0.0, 0.0]);
    assert_eq!(bounds(&rapid_only, Projection::Side, &none, true), [-3.0, 0.0, 0.0, 5.0]);
}

#[test]
fn a_round_stock_counts_as_its_box() {
    let mut p = paths();
    p.operations.clear();
    p.stock = Some(Stock::Round { center: [10.0, 0.0], radius: 15.0, inner: 0.0, z: [-30.0, 0.0] });
    assert_eq!(bounds(&p, Projection::Top, &BTreeSet::new(), true), [-5.0, -15.0, 25.0, 15.0]);
    assert_eq!(bounds(&p, Projection::Side, &BTreeSet::new(), true), [-15.0, -30.0, 15.0, 0.0]);
}

#[test]
fn grid_steps_are_one_two_or_five_times_a_power_of_ten() {
    assert_eq!(nice_step(0.7), 1.0);
    assert_eq!(nice_step(1.0), 1.0);
    assert_eq!(nice_step(1.3), 2.0);
    assert_eq!(nice_step(3.0), 5.0);
    assert_eq!(nice_step(7.0), 10.0);
    assert_eq!(nice_step(42.0), 50.0);
    assert!((nice_step(0.03) - 0.05).abs() < 1e-12);
    assert_eq!(nice_step(0.0), 1.0);
    assert_eq!(nice_step(f64::NAN), 1.0);
}

#[test]
fn the_fit_puts_the_bounds_in_the_middle_with_y_up() {
    // 100 × 50 mm into 400 × 400 points: the width decides, 400 / 100 · 0.9 = 3.6 points per mm.
    let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(400.0, 400.0));
    let fit = Fit::new([0.0, 0.0, 100.0, 50.0], rect, 1.0, Vec2::ZERO);
    assert!((fit.scale - 3.6).abs() < 1e-9);
    assert_eq!(fit.to_screen([50.0, 25.0]), Pos2::new(200.0, 200.0));
    assert_eq!(fit.to_screen([0.0, 0.0]), Pos2::new(20.0, 290.0), "lower left: 25 mm below the centre is 90 points down");
    let back = fit.to_plane(Pos2::new(380.0, 110.0));
    assert!((back[0] - 100.0).abs() < 1e-4 && (back[1] - 50.0).abs() < 1e-4, "{back:?}");
    // Zoom 2 doubles the scale about the same centre; the pan moves the centre.
    let zoomed = Fit::new([0.0, 0.0, 100.0, 50.0], rect, 2.0, Vec2::new(10.0, -5.0));
    assert!((zoomed.scale - 7.2).abs() < 1e-9);
    assert_eq!(zoomed.to_screen([50.0, 25.0]), Pos2::new(210.0, 195.0));
}

#[test]
fn zooming_keeps_the_point_under_the_cursor() {
    let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(400.0, 300.0));
    let b = [0.0, 0.0, 100.0, 50.0];
    let pan = Vec2::new(12.0, -7.0);
    let cursor = Pos2::new(310.0, 90.0);
    let before = Fit::new(b, rect, 1.5, pan).to_plane(cursor);
    let new_pan = pan_for_zoom(pan, cursor, rect.center(), 2.0);
    let after = Fit::new(b, rect, 3.0, new_pan).to_plane(cursor);
    assert!((before[0] - after[0]).abs() < 1e-3 && (before[1] - after[1]).abs() < 1e-3, "{before:?} {after:?}");
}

#[test]
fn each_projection_shows_its_two_axes() {
    let p = [1.0, 2.0, 3.0];
    assert_eq!(Projection::Top.project(p), [1.0, 2.0]);
    assert_eq!(Projection::Front.project(p), [1.0, 3.0]);
    assert_eq!(Projection::Side.project(p), [2.0, 3.0]);
}

#[test]
fn an_operation_keeps_its_colour_and_neighbours_differ() {
    assert_eq!(colour(3), colour(3));
    assert_ne!(colour(1), colour(2));
    assert_eq!(colour(1), colour(9), "eight colours, then again");
    assert_eq!(colour(0), colour(1), "no panic on 0");
}
