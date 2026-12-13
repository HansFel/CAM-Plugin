//! The 3D view's geometry, with values worked out by hand.

use super::{BODY_3D, Orbit, STOCK_LEFT_3D, Shown, bounds, box_edges, longest_edge, pieces, solid_mesh, stock_glass, tool_target};
use crate::model::{PathOperation, Paths, Run, Stock};
use crate::view::Fit;
use eframe::egui::{Pos2, Rect, Vec2};
use std::collections::BTreeSet;

fn close(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn plate() -> Paths {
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
fn every_view_has_a_right_handed_unit_basis() {
    for orbit in [Orbit::ISO, Orbit::TOP, Orbit::FRONT, Orbit::RIGHT, Orbit { azimuth: -2.0, elevation: -0.7 }] {
        let (r, u, e) = orbit.basis();
        for (a, b, want) in [(r, r, 1.0), (u, u, 1.0), (e, e, 1.0), (r, u, 0.0), (r, e, 0.0), (u, e, 0.0)] {
            assert!((dot(a, b) - want).abs() < 1e-12, "{orbit:?}");
        }
        // Right × up is the direction to the eye: the picture is not mirrored.
        let cross = [r[1] * u[2] - r[2] * u[1], r[2] * u[0] - r[0] * u[2], r[0] * u[1] - r[1] * u[0]];
        assert!((dot(cross, e) - 1.0).abs() < 1e-12, "{orbit:?}");
    }
}

/// "Oben" and "Vorne" show exactly what the flat top and front views show.
#[test]
fn the_presets_match_the_flat_views() {
    let p = [1.0, 2.0, 3.0];
    assert!(close(Orbit::TOP.project(p), [1.0, 2.0]));
    assert!(close(Orbit::FRONT.project(p), [1.0, 3.0]));
    assert!(close(Orbit::RIGHT.project(p), [2.0, 3.0]));
    // Iso from the front right, above: X runs right and down, Y right and up, Z straight up.
    let x = Orbit::ISO.project([1.0, 0.0, 0.0]);
    let y = Orbit::ISO.project([0.0, 1.0, 0.0]);
    let z = Orbit::ISO.project([0.0, 0.0, 1.0]);
    let half = 0.5f64.sqrt();
    assert!((x[0] - half).abs() < 1e-9 && (y[0] - half).abs() < 1e-9, "{x:?} {y:?}");
    assert!(x[1] < 0.0 && (x[1] + y[1]).abs() < 1e-9, "{x:?} {y:?}");
    assert!(z[0].abs() < 1e-12 && z[1] > 0.8, "{z:?}");
}

#[test]
fn nearer_is_deeper_towards_the_eye() {
    // From the front the eye is at -Y.
    assert!(Orbit::FRONT.depth([0.0, -10.0, 0.0]) > Orbit::FRONT.depth([0.0, 10.0, 0.0]));
    // From above and from iso a higher point is nearer.
    for orbit in [Orbit::TOP, Orbit::ISO] {
        assert!(orbit.depth([0.0, 0.0, 10.0]) > orbit.depth([0.0, 0.0, 0.0]));
    }
}

#[test]
fn dragging_turns_and_stops_straight_above() {
    let o = Orbit::FRONT.turned(Vec2::new(0.0, 50.0));
    assert!((o.elevation - 0.5).abs() < 1e-6, "dragging down looks from higher");
    assert_eq!(Orbit::ISO.turned(Vec2::new(0.0, 10_000.0)).elevation, std::f64::consts::FRAC_PI_2);
    assert_eq!(Orbit::ISO.turned(Vec2::new(0.0, -10_000.0)).elevation, -std::f64::consts::FRAC_PI_2);
    assert!(Orbit::FRONT.turned(Vec2::new(100.0, 0.0)).azimuth < 0.0);
}

/// From iso (front right, above) the three edges at the back left bottom corner are hidden.
#[test]
fn a_box_hides_the_edges_behind_it() {
    let (min, max) = ([0.0, 0.0, 0.0], [40.0, 30.0, 10.0]);
    let edges = box_edges(min, max, Orbit::ISO);
    assert_eq!(edges.len(), 12);
    let hidden: Vec<_> = edges.iter().filter(|e| e.2).collect();
    assert_eq!(hidden.len(), 3);
    let back = [0.0, 30.0, 0.0];
    assert!(hidden.iter().all(|e| e.0 == back || e.1 == back), "{hidden:?}");
    // Every edge runs along one axis, as long as the box is on it.
    for (a, b, _) in &edges {
        let differ: Vec<usize> = (0..3).filter(|k| a[*k] != b[*k]).collect();
        assert_eq!(differ.len(), 1);
    }
    // Straight from above only the top rectangle is seen.
    assert_eq!(box_edges(min, max, Orbit::TOP).iter().filter(|e| !e.2).count(), 4);
    assert!(box_edges(min, max, Orbit::TOP).iter().filter(|e| !e.2).all(|e| e.0[2] == 10.0 && e.1[2] == 10.0));
}

/// The body and the stock left are one picture: the nearest triangle is painted last, whichever
/// layer it belongs to, and a triangle naming a missing point is skipped.
#[test]
fn the_solids_are_painted_back_to_front_across_layers() {
    let fit = Fit::new([-50.0, -50.0, 50.0, 50.0], Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0)), 1.0, Vec2::ZERO);
    // Small triangles far apart in Z: none is split, so there are three.
    let body = [[0.0, 0.0, 100.0], [1.0, 0.0, 100.0], [0.0, 1.0, 100.0]];
    let left = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 200.0], [1.0, 0.0, 200.0], [0.0, 0.0, 200.0]];
    let mesh = solid_mesh(&fit, Orbit::ISO, &[(&body, &[[0, 1, 2], [0, 1, 9]], BODY_3D), (&left, &[[0, 1, 2], [3, 4, 5]], STOCK_LEFT_3D)], true);
    assert!(mesh.vertices.iter().all(|v| v.color.a() == 255), "the solids cover what lies behind them");
    let without = solid_mesh(&fit, Orbit::ISO, &[(&body, &[[0, 1, 2]], BODY_3D), (&left, &[[0, 1, 2], [3, 4, 5]], STOCK_LEFT_3D)], true);
    assert_eq!(mesh.indices.len(), without.indices.len(), "the triangle naming point 9 is skipped");
    assert_eq!(mesh.indices.len(), 9);
    // From iso: Z 0 (stock left) first, then the body at Z 100, the stock left at Z 200 last.
    let warm: Vec<bool> = mesh.vertices.chunks(3).map(|t| t[0].color.r() > t[0].color.b()).collect();
    assert_eq!(warm, [true, false, true]);
}

/// A large triangle is split into pieces no longer than asked, which cover it exactly.
#[test]
fn a_large_triangle_is_split_into_pieces_that_cover_it() {
    let area = |t: [[f64; 3]; 3]| {
        let (u, v) = ([t[1][0] - t[0][0], t[1][1] - t[0][1]], [t[2][0] - t[0][0], t[2][1] - t[0][1]]);
        (u[0] * v[1] - u[1] * v[0]).abs() / 2.0
    };
    let t = [[0.0, 0.0, 5.0], [40.0, 0.0, 5.0], [0.0, 30.0, 5.0]];
    let parts = pieces(t, 4.0);
    assert!(parts.len() > 50, "{}", parts.len());
    assert!(parts.iter().all(|p| longest_edge(*p) <= 4.0 + 1e-9));
    assert!((parts.iter().map(|p| area(*p)).sum::<f64>() - area(t)).abs() < 1e-6);
    assert!(parts.iter().flatten().all(|p| p[2] == 5.0), "the pieces stay in the triangle's plane");
    assert_eq!(pieces(t, 100.0), vec![t], "a small enough triangle stays whole");
}

#[test]
fn the_bounds_hold_the_shown_paths_the_stock_and_the_zero() {
    let p = plate();
    let none = BTreeSet::new();
    let shown = Shown { hidden: &none, rapids: true, show_model: false, toolpaths: true, arrows: true, stock_left: None };
    // Straight from above: as the flat top view.
    let b = bounds(&p, Orbit::TOP, &shown);
    assert!((b[0] + 5.0).abs() < 1e-9 && (b[1] + 5.0).abs() < 1e-9 && (b[2] - 120.0).abs() < 1e-9 && (b[3] - 80.0).abs() < 1e-9, "{b:?}");
    let hidden: BTreeSet<usize> = [2].into();
    let shown = Shown { hidden: &hidden, ..shown };
    let b = bounds(&p, Orbit::FRONT, &shown);
    assert!((b[2] - 65.0).abs() < 1e-9 && (b[1] + 20.0).abs() < 1e-9 && (b[3] - 5.0).abs() < 1e-9, "{b:?}");
}

#[test]
fn the_tool_comes_down_onto_the_middle_of_the_stock_top() {
    assert_eq!(tool_target(&plate()), Some([30.0, 20.0, 0.0]));
    let mut p = plate();
    p.stock = None;
    p.operations.truncate(1);
    // Operation 1 runs X -3..43, Y -3..0, up to Z 5.
    assert_eq!(tool_target(&p), Some([20.0, -1.5, 5.0]), "without a stock: the top of the paths");
    p.operations.clear();
    assert_eq!(tool_target(&p), None);
}

#[test]
fn the_stock_glass_closes_round_the_stock() {
    let (points, triangles) = stock_glass(&Stock::Box { min: [0.0; 3], max: [1.0, 2.0, 3.0] });
    assert_eq!((points.len(), triangles.len()), (8, 12));
    // Each face is a plane: its two triangles share one axis value.
    for pair in triangles.chunks(2) {
        let same = (0..3).filter(|k| pair.iter().flatten().all(|i| points[*i as usize][*k] == points[pair[0][0] as usize][*k])).count();
        assert_eq!(same, 1, "{pair:?}");
    }
    let (points, triangles) = stock_glass(&Stock::Round { center: [5.0, 5.0], radius: 10.0, inner: 0.0, z: [-30.0, 0.0] });
    assert_eq!((points.len(), triangles.len()), (98, 96));
    assert!(points.iter().all(|p| ((p[0] - 5.0).hypot(p[1] - 5.0) - 10.0).abs() < 1e-9));
}
