//! Facing picked faces: overrun past open edges, the tool inside at walls, shortened before
//! what stands above the face, the U-shape, rings, and the round along the edges.

use solidcore_record::{Loop2, Region2, Seg2, Vec2, Vec3};

use super::*;
use crate::ops::{FaceParams, FaceStrategy, Feeds, Heights};
use crate::piece::Piece;
use crate::tool::{Tool, ToolKind};

fn tool(d: f64) -> Tool {
    Tool::new(1, ToolKind::FlatEndmill, d, 20.0)
}

/// From 1 above the face (Z 0) down to it in one pass.
fn cut() -> Cut {
    Cut { heights: Heights { clearance: 20.0, retract: 3.0, top: 1.0, bottom: 0.0 }, feeds: Feeds { cut: 600.0, plunge: 200.0 }, stepdown: 5.0 }
}

fn polygon(pts: &[(f64, f64)]) -> Region2 {
    let segs = (0..pts.len())
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) }
        })
        .collect();
    Region2 { outer: Loop2 { segs }, holes: Vec::new() }
}

fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
    Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) }
}

fn params(strategy: FaceStrategy) -> FaceParams {
    FaceParams { stepover: 7.0, overrun: 5.0, angle: 0.0, strategy }
}

/// The tool centre's points while it cuts at the face's height.
fn at_depth(path: &Toolpath) -> Vec<Vec3> {
    path.points(0.05).into_iter().filter(|(p, cutting)| *cutting && p.z.abs() < 1e-9).map(|(p, _)| p).collect()
}

/// How far `q` is from the nearest cut at the face's height (XY).
fn dist_to_cuts(path: &Toolpath, q: Vec2) -> f64 {
    let pts = path.points(0.05);
    pts.windows(2)
        .filter(|w| w[1].1 && w[0].0.z.abs() < 1e-9 && w[1].0.z.abs() < 1e-9)
        .map(|w| {
            let (a, b) = (Vec2::new(w[0].0.x, w[0].0.y), Vec2::new(w[1].0.x, w[1].0.y));
            Piece::Line { a, b }.dist(q)
        })
        .fold(f64::INFINITY, f64::min)
}

fn range(points: &[Vec3], f: impl Fn(&Vec3) -> f64) -> (f64, f64) {
    points.iter().map(f).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)))
}

#[test]
fn open_edges_are_overrun_by_radius_and_overrun_on_every_side() {
    let area = FaceArea { regions: vec![polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)])], ..FaceArea::default() };
    let faced = face_area(&area, &tool(10.0), &params(FaceStrategy::Zigzag), &cut()).unwrap();
    let pts = at_depth(&faced.path);
    // Radius 5 plus overrun 5 past each end of a lane; the outer lanes put the tool's edge the
    // overrun past the sides.
    let (x0, x1) = range(&pts, |p| p.x);
    assert!((x0 + 10.0).abs() < 1e-6 && (x1 - 50.0).abs() < 1e-6, "lanes from X {x0} to {x1}");
    let (y0, y1) = range(&pts, |p| p.y);
    assert!((y0 - 0.0).abs() < 1e-6 && (y1 - 30.0).abs() < 1e-6, "lanes from Y {y0} to {y1}");
    assert!(faced.shortened.is_empty());
}

#[test]
fn at_a_wall_the_tool_stays_inside_and_finishes_the_floor_to_it() {
    // A wall rises along the left edge (X 0): the part goes on up there.
    let face = polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)]);
    let wall = line((0.0, 30.0), (0.0, 0.0));
    for strategy in [FaceStrategy::Zigzag, FaceStrategy::OneWay, FaceStrategy::SpiralIn, FaceStrategy::SpiralOut] {
        let area =
            FaceArea { regions: vec![face.clone()], walls: vec![wall], keepouts: vec![Keepout { seg: wall, gap: 0.0 }], ..FaceArea::default() };
        let faced = face_area(&area, &tool(10.0), &params(strategy), &cut()).unwrap();
        let pts = at_depth(&faced.path);
        // Along the wall the tool's edge is on it, never past it; past the wall's ends the tool
        // may come round them, but no nearer than its radius.
        let beside: Vec<Vec3> = pts.iter().copied().filter(|p| (0.0..=30.0).contains(&p.y)).collect();
        let (x0, _) = range(&beside, |p| p.x);
        assert!((x0 - 5.0).abs() < 1e-3, "{strategy:?}: the tool's edge is on the wall, not past it: X {x0}");
        assert!(
            pts.iter().all(|p| Piece::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 30.0) }.dist(Vec2::new(p.x, p.y)) >= 5.0 - 1e-3),
            "{strategy:?}"
        );
        let (_, x1) = range(&pts, |p| p.x);
        assert!(x1 + 5.0 >= 45.0 - 1e-6, "{strategy:?}: the tool's edge goes the overrun past the open side: X {x1}");
        // The floor is cut right up to the wall.
        for j in 0..=30 {
            let d = dist_to_cuts(&faced.path, Vec2::new(0.0, j as f64));
            assert!(d <= 5.0 + 1e-3, "{strategy:?}: the wall's foot at Y {j} is {d} from the tool's centre");
        }
        assert!(faced.shortened.is_empty(), "{strategy:?}: a wall is not an obstacle");
    }
}

#[test]
fn a_clamp_beside_an_open_edge_shortens_the_overrun_and_is_reported() {
    let face = polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)]);
    // A clamp 2 mm right of the face, from Y 10 to Y 20, kept 1 mm clear.
    let clamp =
        [line((42.0, 10.0), (60.0, 10.0)), line((60.0, 10.0), (60.0, 20.0)), line((60.0, 20.0), (42.0, 20.0)), line((42.0, 20.0), (42.0, 10.0))];
    let area = FaceArea { regions: vec![face], keepouts: clamp.iter().map(|&seg| Keepout { seg, gap: 1.0 }).collect(), ..FaceArea::default() };
    let faced = face_area(&area, &tool(10.0), &params(FaceStrategy::Zigzag), &cut()).unwrap();
    let pts = at_depth(&faced.path);
    for p in &pts {
        let d = (42.0 - p.x).max(p.x - 60.0).max(0.0).hypot((10.0 - p.y).max(p.y - 20.0).max(0.0));
        assert!(d >= 6.0 - 1e-3, "the tool comes within {d} of the clamp at {p:?}");
    }
    // Beside the clamp a lane stops at X 36 (42 − 5 − 1); away from it, the overrun is whole.
    let lane = |y: f64| pts.iter().filter(|p| (p.y - y).abs() < 1e-6).map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
    assert!((lane(12.0) - 36.0).abs() < 1e-3, "beside the clamp: X {}", lane(12.0));
    assert!((lane(18.0) - 36.0).abs() < 1e-3, "beside the clamp: X {}", lane(18.0));
    assert!((lane(0.0) - 50.0).abs() < 1e-6);
    assert!(!faced.shortened.is_empty());
    assert!(faced.shortened.iter().all(|p| p.x > 30.0 && p.y > 0.0 && p.y < 30.0), "{:?}", faced.shortened);
}

#[test]
fn a_u_shaped_face_is_faced_over_its_notch_where_the_tool_reaches_and_not_beyond() {
    // A U: two arms 10 wide and 40 long, a notch 30 wide between them, a base 10 deep.
    let u = polygon(&[(0.0, 0.0), (50.0, 0.0), (50.0, 50.0), (40.0, 50.0), (40.0, 10.0), (10.0, 10.0), (10.0, 50.0), (0.0, 50.0)]);
    let area = FaceArea { regions: vec![u], ..FaceArea::default() };
    let faced = face_area(&area, &tool(10.0), &params(FaceStrategy::Zigzag), &cut()).unwrap();
    let pts = at_depth(&faced.path);
    // In the notch the tool goes radius plus overrun (10) past each arm, not across the middle.
    let notch: Vec<&Vec3> = pts.iter().filter(|p| p.y > 20.0 && p.y < 45.0 && p.x > 10.0 && p.x < 40.0).collect();
    assert!(notch.iter().all(|p| p.x <= 20.0 + 1e-3 || p.x >= 30.0 - 1e-3), "a lane crosses the notch's middle");
    assert!(notch.iter().any(|p| (p.x - 20.0).abs() < 1e-3) && notch.iter().any(|p| (p.x - 30.0).abs() < 1e-3));
    // Every point of the face is cut: within a radius of a cutting point.
    for i in 0..=50 {
        for j in 0..=50 {
            let q = Vec2::new(i as f64, j as f64);
            let on_face = !(q.x > 10.0 && q.x < 40.0 && q.y > 10.0);
            if on_face {
                let near = dist_to_cuts(&faced.path, q);
                assert!(near <= 5.0 + 0.06, "({i}, {j}) is {near} from the tool's centre");
            }
        }
    }
}

#[test]
fn the_round_along_the_edges_runs_inside_the_outline_at_the_face() {
    let face = polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)]);
    let plain =
        face_area(&FaceArea { regions: vec![face.clone()], ..FaceArea::default() }, &tool(10.0), &params(FaceStrategy::Zigzag), &cut()).unwrap();
    let area = FaceArea { regions: vec![face], finish_edges: true, ..FaceArea::default() };
    let faced = face_area(&area, &tool(10.0), &params(FaceStrategy::Zigzag), &cut()).unwrap();
    assert!(faced.path.moves.len() > plain.path.moves.len());
    let extra = Toolpath::new(faced.path.moves[plain.path.moves.len()..].to_vec());
    let pts = at_depth(&extra);
    assert!(!pts.is_empty());
    // The tool's edge runs along the outline: its centre 5 inside, all the way round.
    for p in &pts {
        let d = p.x.min(40.0 - p.x).min(p.y).min(30.0 - p.y);
        assert!((d - 5.0).abs() < 1e-3, "{p:?} is {d} inside");
    }
    let (x0, x1) = range(&pts, |p| p.x);
    assert!((x0 - 5.0).abs() < 1e-6 && (x1 - 35.0).abs() < 1e-6);
}

#[test]
fn nothing_to_reach_is_refused() {
    let face = polygon(&[(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)]);
    // Walls all round a face narrower than the tool.
    let walls: Vec<Seg2> =
        vec![line((0.0, 0.0), (6.0, 0.0)), line((6.0, 0.0), (6.0, 6.0)), line((6.0, 6.0), (0.0, 6.0)), line((0.0, 6.0), (0.0, 0.0))];
    let area = FaceArea { regions: vec![face], keepouts: walls.iter().map(|&seg| Keepout { seg, gap: 0.0 }).collect(), walls, ..FaceArea::default() };
    assert!(face_area(&area, &tool(10.0), &params(FaceStrategy::Zigzag), &cut()).is_err());
}

#[test]
fn an_island_keeps_the_tool_out_of_its_inside_and_its_surroundings_are_faced() {
    // A 60 × 40 stock with a 20 × 20 boss standing in its middle; Ø10, 1 mm clear of the boss.
    let stock = polygon(&[(0.0, 0.0), (60.0, 0.0), (60.0, 40.0), (0.0, 40.0)]);
    let boss = polygon(&[(20.0, 10.0), (40.0, 10.0), (40.0, 30.0), (20.0, 30.0)]);
    let area = FaceArea { regions: vec![stock], islands: vec![Island { region: boss, gap: 1.0 }], ..FaceArea::default() };
    let faced = face_area(&area, &tool(10.0), &params(FaceStrategy::Zigzag), &cut()).unwrap();
    let points = at_depth(&faced.path);
    let boss_dist = |p: &Vec3| {
        let dx = (20.0 - p.x).max(p.x - 40.0).max(0.0);
        let dy = (10.0 - p.y).max(p.y - 30.0).max(0.0);
        (dx * dx + dy * dy).sqrt()
    };
    let inside = |p: &Vec3| (20.0..=40.0).contains(&p.x) && (10.0..=30.0).contains(&p.y);
    assert!(points.iter().all(|p| !inside(p) && boss_dist(p) >= 6.0 - 1e-3), "the tool came within 6 of the boss");
    // Both sides of the boss and the lanes across it are cut, up to the boss's surroundings.
    for q in [(10.0, 20.0), (50.0, 20.0), (30.0, 3.0), (30.0, 37.0)] {
        assert!(dist_to_cuts(&faced.path, Vec2::new(q.0, q.1)) < 5.0, "{q:?} is not faced");
    }
    assert!(faced.shortened.is_empty(), "an island is no shortened run: {:?}", faced.shortened);
}
