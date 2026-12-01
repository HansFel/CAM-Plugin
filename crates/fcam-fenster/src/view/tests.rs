//! The view's geometry, with values worked out by hand.

use super::{
    BODY, Fit, Projection, STOCK_LEFT, ViewState, arrow_marks, bounds, bounds_with_model, colour, mesh_shape, nice_step, pan_for_zoom, shaded_mesh,
    simulation_lines,
};
use crate::model::{BodyMesh, PathOperation, Paths, Run, Simulation, Stock};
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

fn model() -> BodyMesh {
    BodyMesh {
        body: "Test".into(),
        component: 1,
        frame: "component-local-mm".into(),
        positions: vec![[100.0, 100.0, 100.0], [-20.0, -30.0, -40.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        triangles: vec![[2, 3, 4], [2, 3, 5]],
    }
}

#[test]
fn the_model_expands_bounds_only_when_shown() {
    let mut p = paths();
    p.model = Some(model());
    assert_eq!(bounds_with_model(&p, Projection::Top, &BTreeSet::new(), true, true), [-20.0, -30.0, 120.0, 100.0]);
    assert_eq!(bounds_with_model(&p, Projection::Top, &BTreeSet::new(), true, false), [-5.0, -5.0, 120.0, 80.0]);
}

#[test]
fn mesh_triangles_are_shaded_and_sorted_back_to_front() {
    let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(400.0, 400.0));
    let fit = Fit::new([-1.0, -1.0, 2.0, 2.0], rect, 1.0, Vec2::ZERO);
    let mesh = mesh_shape(&fit, Projection::Top, &model());
    assert_eq!(mesh.indices, vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(mesh.vertices.len(), 6);
    assert!(mesh.vertices.iter().all(|v| v.pos.x.is_finite() && v.pos.y.is_finite()));
}

#[test]
fn the_front_view_paints_nearer_negative_y_triangles_last() {
    let mesh = BodyMesh {
        body: "Front".into(),
        component: 1,
        frame: "component-local-mm".into(),
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 5.0, 1.0], [1.0, 5.0, 1.0], [0.0, 6.0, 1.0]],
        triangles: vec![[0, 1, 2], [3, 4, 5]],
    };
    let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(400.0, 400.0));
    let fit = Fit::new([-1.0, -1.0, 2.0, 2.0], rect, 1.0, Vec2::ZERO);
    let mesh = mesh_shape(&fit, Projection::Front, &mesh);
    let first: f32 = mesh.vertices[..3].iter().map(|v| v.pos.y).sum();
    let second: f32 = mesh.vertices[3..].iter().map(|v| v.pos.y).sum();
    assert!(first < second, "nearer Y=0 is painted last: {first} {second}: {:?}", mesh.vertices);
}

#[test]
fn the_simulation_is_off_until_the_user_asks_for_it() {
    assert!(!ViewState::default().simulate, "a simulation costs a run of every operation");
}

#[test]
fn the_simulation_summary_names_volume_cell_and_its_limits() {
    let sim = Simulation { cell: 0.25, removed: 12_345.0, complete: true, ..Simulation::default() };
    let (summary, problems) = simulation_lines(Some(&sim));
    assert_eq!(summary, "Simulation: 12.345 cm³ removed · cell 0.25 mm · height field, no collision check");
    assert!(problems.is_empty());
}

#[test]
fn an_incomplete_simulation_says_so_and_shows_its_warnings() {
    let sim = Simulation {
        cell: 0.5,
        removed: 1000.0,
        complete: false,
        warnings: vec!["Bearbeitung 2 (Tasche): 3 Eilgänge durch Material".into()],
        ..Simulation::default()
    };
    let (summary, problems) = simulation_lines(Some(&sim));
    assert!(summary.contains("incomplete"), "{summary}");
    assert_eq!(problems, vec!["Bearbeitung 2 (Tasche): 3 Eilgänge durch Material".to_owned()]);
}

#[test]
fn a_failed_simulation_shows_why_and_no_volume() {
    let sim = Simulation { error: Some("kein Rohteil".into()), ..Simulation::default() };
    let (summary, problems) = simulation_lines(Some(&sim));
    assert_eq!(summary, "Simulation: not possible");
    assert_eq!(problems, vec!["Simulation: kein Rohteil".to_owned()]);
    assert_eq!(simulation_lines(None).0, "Simulation: computing …");
}

#[test]
fn the_stock_left_mesh_skips_triangles_with_missing_points() {
    let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(400.0, 400.0));
    let fit = Fit::new([-1.0, -1.0, 2.0, 2.0], rect, 1.0, Vec2::ZERO);
    let positions = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let mesh = shaded_mesh(&fit, Projection::Top, &positions, &[[0, 1, 2], [0, 1, 7]], STOCK_LEFT);
    assert_eq!(mesh.indices, vec![0, 1, 2], "the triangle naming point 7 is left out");
}

#[test]
fn an_operation_keeps_its_colour_and_neighbours_differ() {
    assert_eq!(colour(3), colour(3));
    assert_ne!(colour(1), colour(2));
    assert_eq!(colour(1), colour(9), "eight colours, then again");
    assert_eq!(colour(0), colour(1), "no panic on 0");
}

#[test]
fn the_body_keeps_its_light_tint_and_the_stock_left_differs() {
    // A triangle square to the view from above takes the full tint: ambient + facing.
    let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(400.0, 400.0));
    let fit = Fit::new([-1.0, -1.0, 2.0, 2.0], rect, 1.0, Vec2::ZERO);
    let flat = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let tint = |shade| shaded_mesh(&fit, Projection::Top, &flat, &[[0, 1, 2]], shade).vertices[0].color;
    // The 0.32 tint keeps the dashed rapids readable on the body; the simulation must not undo it.
    assert_eq!(tint(BODY), eframe::egui::Color32::from_rgb(100, 120, 150).gamma_multiply(0.05 + 0.13));
    assert_ne!(tint(BODY), tint(STOCK_LEFT));
    // The stock left is drawn under the paths too, so it stays as faint as the body.
    assert!(tint(STOCK_LEFT).a() <= eframe::egui::Color32::WHITE.gamma_multiply(0.25).a(), "{:?}", tint(STOCK_LEFT));
}

#[test]
fn arrows_sit_along_a_cut_in_its_direction_and_a_short_one_gets_one() {
    use eframe::egui::{Pos2, Vec2};
    let p = |x: f32, y: f32| Pos2::new(x, y);
    // 200 points right, then 100 down: marks at 40, 120, 200 (the corner) and 280 along it.
    let marks = arrow_marks(&[p(0.0, 0.0), p(200.0, 0.0), p(200.0, 100.0)], 80.0);
    let at: Vec<(f32, f32)> = marks.iter().map(|(q, _)| (q.x, q.y)).collect();
    assert_eq!(at, vec![(40.0, 0.0), (120.0, 0.0), (200.0, 0.0), (200.0, 80.0)]);
    assert_eq!(marks[0].1, Vec2::new(1.0, 0.0));
    assert_eq!(marks[3].1, Vec2::new(0.0, 1.0), "down the second leg");
    // Backwards, the arrows point the other way: they show the direction of travel.
    let back = arrow_marks(&[p(200.0, 0.0), p(0.0, 0.0)], 80.0);
    assert!(back.iter().all(|(_, d)| *d == Vec2::new(-1.0, 0.0)));
    // A cut shorter than the spacing gets one arrow in its middle; a dot or nothing gets none.
    assert_eq!(arrow_marks(&[p(0.0, 0.0), p(30.0, 0.0)], 80.0), vec![(p(15.0, 0.0), Vec2::new(1.0, 0.0))]);
    assert!(arrow_marks(&[p(5.0, 5.0), p(5.2, 5.0)], 80.0).is_empty());
    assert!(arrow_marks(&[], 80.0).is_empty());
}
