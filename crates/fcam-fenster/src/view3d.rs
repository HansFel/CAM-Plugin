//! The 3D view of a setup (0.35): the part inside its stock, the work zero, where the tool comes
//! from, and the planned paths, in the setup's work coordinates, turned by dragging.
//!
//! The picture is an orthographic projection drawn with egui's painter: the display triangles of
//! the body (and of the simulated stock left) are shaded by a light near the eye and painted back
//! to front; the stock is a light glass box, bar or tube with its edges, the hidden ones dashed.
//! It is display geometry, not a collision check. In work coordinates the tool always comes from
//! +Z (a turned setup has turned the model, not the tool), so the arrow always points down.

use crate::model::{Paths, Stock};
use crate::view::{Fit, Shade, colour};
use crate::{n, t};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Shape, Stroke, Vec2};
use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

/// Where the eye looks from: `azimuth` about work Z (0: from the front, -Y; a quarter turn: from
/// the right, +X), `elevation` above the XY plane (a quarter turn: from above). Radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    pub azimuth: f64,
    pub elevation: f64,
}

/// Radians per screen point when dragging.
const TURN_PER_POINT: f64 = 0.01;
/// Segments of a bar's or tube's circle.
const CIRCLE_SEGMENTS: usize = 48;

impl Default for Orbit {
    fn default() -> Orbit {
        Orbit::ISO
    }
}

impl Orbit {
    /// From the front right, above: X to the right and Y away, both 45° off, Z up.
    pub const ISO: Orbit = Orbit { azimuth: FRAC_PI_4, elevation: 0.615_479_708_670_387_3 };
    /// From above, as the 2D top view: X across, Y up.
    pub const TOP: Orbit = Orbit { azimuth: 0.0, elevation: FRAC_PI_2 };
    /// From the front (-Y), as the 2D front view: X across, Z up.
    pub const FRONT: Orbit = Orbit { azimuth: 0.0, elevation: 0.0 };
    /// From the right (+X): Y across, Z up.
    pub const RIGHT: Orbit = Orbit { azimuth: FRAC_PI_2, elevation: 0.0 };

    pub const PRESETS: [(&'static str, Orbit); 4] =
        [(n!("Iso"), Orbit::ISO), (n!("Top"), Orbit::TOP), (n!("Front"), Orbit::FRONT), (n!("Right"), Orbit::RIGHT)];

    /// The screen's right and up, and the direction to the eye, as unit work vectors.
    pub fn basis(self) -> ([f64; 3], [f64; 3], [f64; 3]) {
        let (sa, ca) = self.azimuth.sin_cos();
        let (se, ce) = self.elevation.sin_cos();
        let right = [ca, sa, 0.0];
        let up = [-se * sa, se * ca, ce];
        let eye = [ce * sa, -ce * ca, se];
        (right, up, eye)
    }

    /// A work point on the screen's plane: across and up, in mm.
    pub fn project(self, p: [f64; 3]) -> [f64; 2] {
        let (right, up, _) = self.basis();
        [dot(p, right), dot(p, up)]
    }

    /// How near a work point is to the eye: larger is nearer.
    pub fn depth(self, p: [f64; 3]) -> f64 {
        dot(p, self.basis().2)
    }

    /// Turned by a drag of `delta` screen points: across turns about Z, down looks from higher.
    pub fn turned(self, delta: Vec2) -> Orbit {
        let elevation = (self.elevation + f64::from(delta.y) * TURN_PER_POINT).clamp(-FRAC_PI_2, FRAC_PI_2);
        Orbit { azimuth: self.azimuth - f64::from(delta.x) * TURN_PER_POINT, elevation }
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn add(a: [f64; 3], b: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}

/// The selected body in 3D: nearly opaque, lit, so its shape reads; the paths are drawn on top.
pub(crate) const BODY_3D: Shade = Shade { base: Color32::from_rgb(140, 165, 200), ambient: 0.3, facing: 0.7 };
/// The simulated stock left in 3D, warm like in the 2D views.
pub(crate) const STOCK_LEFT_3D: Shade = Shade { base: Color32::from_rgb(215, 170, 110), ambient: 0.3, facing: 0.7 };

/// What the 3D picture shows besides the paths.
pub struct Shown<'a> {
    pub hidden: &'a BTreeSet<usize>,
    pub rapids: bool,
    pub show_model: bool,
    /// The toolpaths at all (off: only the part, the stock and the zero), and their direction arrows.
    pub toolpaths: bool,
    pub arrows: bool,
    /// The simulated stock left, when the simulation is on and has one.
    pub stock_left: Option<(&'a [[f64; 3]], &'a [[u32; 3]])>,
}

/// The box round everything drawn, on the screen's plane: the shown paths, the stock, the model,
/// the stock left and the zero.
pub fn bounds(paths: &Paths, orbit: Orbit, shown: &Shown) -> [f64; 4] {
    let mut b = [0.0f64; 4];
    let mut grow = |p: [f64; 3]| {
        let q = orbit.project(p);
        b[0] = b[0].min(q[0]);
        b[1] = b[1].min(q[1]);
        b[2] = b[2].max(q[0]);
        b[3] = b[3].max(q[1]);
    };
    for op in paths.operations.iter().filter(|op| !shown.hidden.contains(&op.number)) {
        for run in op.runs.iter().filter(|r| shown.rapids || !r.rapid) {
            run.points.iter().for_each(|p| grow(*p));
        }
    }
    if let Some(stock) = &paths.stock {
        stock_points(stock).into_iter().for_each(&mut grow);
    }
    if shown.show_model
        && let Some(mesh) = &paths.model
    {
        mesh.positions.iter().for_each(|p| grow(*p));
    }
    if let Some((positions, _)) = shown.stock_left {
        positions.iter().for_each(|p| grow(*p));
    }
    b
}

/// The points a stock's outline passes through: a box's corners, a bar's circles.
fn stock_points(stock: &Stock) -> Vec<[f64; 3]> {
    match *stock {
        Stock::Box { min, max } => box_corners(min, max).to_vec(),
        Stock::Round { center, radius, z, .. } => {
            let mut points = circle(center, radius, z[0]);
            points.extend(circle(center, radius, z[1]));
            points
        }
    }
}

/// Corner `i` has the max of axis k where bit k of `i` is set.
fn box_corners(min: [f64; 3], max: [f64; 3]) -> [[f64; 3]; 8] {
    std::array::from_fn(|i| std::array::from_fn(|k| if i >> k & 1 == 1 { max[k] } else { min[k] }))
}

fn circle(center: [f64; 2], radius: f64, z: f64) -> Vec<[f64; 3]> {
    (0..=CIRCLE_SEGMENTS)
        .map(|i| {
            let t = i as f64 / CIRCLE_SEGMENTS as f64 * std::f64::consts::TAU;
            [center[0] + radius * t.cos(), center[1] + radius * t.sin(), z]
        })
        .collect()
}

/// A box's twelve edges, each with whether it is hidden: both faces that meet at it turn away
/// from the eye.
pub fn box_edges(min: [f64; 3], max: [f64; 3], orbit: Orbit) -> Vec<([f64; 3], [f64; 3], bool)> {
    let eye = orbit.basis().2;
    // The face of axis `k` on the max side (`true`) or the min side faces the eye.
    let faces = |k: usize, high: bool| if high { eye[k] > 1e-9 } else { eye[k] < -1e-9 };
    let corners = box_corners(min, max);
    let mut edges = Vec::with_capacity(12);
    for along in 0..3 {
        let (i, j) = ((along + 1) % 3, (along + 2) % 3);
        for (hi_i, hi_j) in [(false, false), (true, false), (false, true), (true, true)] {
            let at = (usize::from(hi_i) << i) | (usize::from(hi_j) << j);
            let hidden = !faces(i, hi_i) && !faces(j, hi_j);
            edges.push((corners[at], corners[at | 1 << along], hidden));
        }
    }
    edges
}

/// Display triangles of several layers in one mesh, lit and painted back to front, so the body
/// and the stock left cover each other correctly. `opaque`: the shade darkens the colour and the
/// triangles cover what lies behind; otherwise it is the colour's opacity (the stock's glass). A
/// triangle naming a missing point is skipped.
pub(crate) fn solid_mesh(fit: &Fit, orbit: Orbit, layers: &[(&[[f64; 3]], &[[u32; 3]], Shade)], opaque: bool) -> egui::Mesh {
    let (right, up, eye) = orbit.basis();
    // A light a little above and to the right of the eye, so faces seen square still differ.
    let light = {
        let l = add(add(eye, up, 0.45), right, 0.3);
        let n = dot(l, l).sqrt();
        [l[0] / n, l[1] / n, l[2] / n]
    };
    let longest = piece_length(layers);
    let mut shaded = Vec::new();
    for (positions, triangles, shade) in layers {
        for tri in *triangles {
            let (Some(a), Some(b), Some(c)) = (positions.get(tri[0] as usize), positions.get(tri[1] as usize), positions.get(tri[2] as usize)) else {
                continue;
            };
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let normal = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let length = dot(normal, normal).sqrt();
            if length <= 1e-9 {
                continue;
            }
            let lit = (dot(normal, light) / length).abs() as f32;
            let k = (shade.ambient + shade.facing * lit).min(1.0);
            for [a, b, c] in pieces([*a, *b, *c], longest) {
                let depth = (orbit.depth(a) + orbit.depth(b) + orbit.depth(c)) / 3.0;
                shaded.push((depth, [a, b, c].map(|p| fit.to_screen(orbit.project(p))), k, shade.base));
            }
        }
    }
    // Far first: the nearest triangle is painted last.
    shaded.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (near, far) = (shaded.last().map_or(0.0, |s| s.0), shaded.first().map_or(0.0, |s| s.0));
    let mut out = egui::Mesh::default();
    for (depth, points, k, base) in shaded {
        let colour = if opaque {
            // Nearer is a little lighter, so two faces that look the same way (a boss's top on a
            // plate's top) still part.
            let cue = if near > far { 0.8 + 0.2 * ((depth - far) / (near - far)) as f32 } else { 1.0 };
            let dim = |c: u8| (f32::from(c) * k * cue).round() as u8;
            Color32::from_rgb(dim(base.r()), dim(base.g()), dim(base.b()))
        } else {
            base.gamma_multiply(k)
        };
        let base = out.vertices.len() as u32;
        out.vertices.extend(points.map(|pos| egui::epaint::Vertex { pos, uv: Pos2::ZERO, color: colour }));
        out.indices.extend([base, base + 1, base + 2]);
    }
    out
}

/// Most pieces the triangles of one picture are split into.
const MAX_PIECES: usize = 60_000;
/// Pieces per side of the picture's box: finer splits sort better and cost more.
const PIECES_ACROSS: f64 = 40.0;

/// The longest edge a piece may have: painting back to front sorts pieces by their middle, which
/// goes wrong for a large triangle beside a small one (a plate's top beside a boss), so large
/// triangles are split first. The length grows until the pieces stay under [`MAX_PIECES`].
fn piece_length(layers: &[(&[[f64; 3]], &[[u32; 3]], Shade)]) -> f64 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in layers.iter().flat_map(|l| l.0.iter()) {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let size = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max);
    if !size.is_finite() || size <= 0.0 {
        return f64::INFINITY;
    }
    let mut longest = size / PIECES_ACROSS;
    let count = |longest: f64| -> usize {
        layers
            .iter()
            .flat_map(|(positions, triangles, _)| {
                triangles
                    .iter()
                    .filter_map(|t| Some([*positions.get(t[0] as usize)?, *positions.get(t[1] as usize)?, *positions.get(t[2] as usize)?]))
            })
            // About twice as many pieces as the square of how often `longest` fits the longest edge.
            .map(|t| ((longest_edge(t) / longest).powi(2) * 2.0).ceil().clamp(1.0, MAX_PIECES as f64) as usize)
            .sum()
    };
    while count(longest) > MAX_PIECES && longest < size {
        longest *= 1.5;
    }
    longest
}

fn longest_edge(t: [[f64; 3]; 3]) -> f64 {
    let d = |a: [f64; 3], b: [f64; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    d(t[0], t[1]).max(d(t[1], t[2])).max(d(t[2], t[0]))
}

/// `t` split at the middle of its longest edge until no edge is longer than `longest`.
fn pieces(t: [[f64; 3]; 3], longest: f64) -> Vec<[[f64; 3]; 3]> {
    let mut out = Vec::new();
    let mut todo = vec![t];
    while let Some([a, b, c]) = todo.pop() {
        let edges = [(a, b, c), (b, c, a), (c, a, b)];
        let len = |(p, q, _): ([f64; 3], [f64; 3], [f64; 3])| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
        let (p, q, r) = edges.into_iter().max_by(|x, y| len(*x).total_cmp(&len(*y))).unwrap_or((a, b, c));
        if len((p, q, r)) <= longest || out.len() + todo.len() >= MAX_PIECES {
            out.push([a, b, c]);
            continue;
        }
        let m = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, (p[2] + q[2]) / 2.0];
        todo.push([p, m, r]);
        todo.push([m, q, r]);
    }
    out
}

/// The stock as light glass: a box's faces, or a bar's mantle and ends, as display triangles.
fn stock_glass(stock: &Stock) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    match *stock {
        Stock::Box { min, max } => {
            let c = box_corners(min, max).to_vec();
            // Two triangles for each face, by the corners' bit numbering.
            let quads = [[0, 2, 6, 4], [1, 3, 7, 5], [0, 1, 5, 4], [2, 3, 7, 6], [0, 1, 3, 2], [4, 5, 7, 6]];
            (c, quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect())
        }
        Stock::Round { center, radius, z, .. } => {
            let mut points = circle(center, radius, z[0]);
            points.extend(circle(center, radius, z[1]));
            let n = CIRCLE_SEGMENTS as u32 + 1;
            let mut triangles = Vec::new();
            for i in 0..CIRCLE_SEGMENTS as u32 {
                triangles.push([i, i + 1, n + i + 1]);
                triangles.push([i, n + i + 1, n + i]);
            }
            (points, triangles)
        }
    }
}

/// The 3D picture into `fit`; `text` is the theme's text colour.
pub fn draw(painter: &egui::Painter, fit: &Fit, orbit: Orbit, paths: &Paths, shown: &Shown, hovered_op: Option<usize>, text: Color32) {
    let mut layers: Vec<(&[[f64; 3]], &[[u32; 3]], Shade)> = Vec::new();
    if shown.show_model
        && let Some(mesh) = &paths.model
    {
        layers.push((&mesh.positions, &mesh.triangles, BODY_3D));
    }
    if let Some((positions, triangles)) = shown.stock_left {
        layers.push((positions, triangles, STOCK_LEFT_3D));
    }
    if !layers.is_empty() {
        painter.add(solid_mesh(fit, orbit, &layers, true));
    }
    if let Some(stock) = &paths.stock {
        // The glass only while no stock left is shown: then that is the stock.
        if shown.stock_left.is_none() {
            let (positions, triangles) = stock_glass(stock);
            let glass = Shade { base: text, ambient: 0.05, facing: 0.0 };
            painter.add(solid_mesh(fit, orbit, &[(&positions, &triangles, glass)], false));
        }
        draw_stock_edges(painter, fit, orbit, stock, text);
    }
    for op in paths.operations.iter().filter(|op| shown.toolpaths && !shown.hidden.contains(&op.number)) {
        let faded = hovered_op.is_some_and(|n| n != op.number);
        let c = if faded { colour(op.number).gamma_multiply(0.25) } else { colour(op.number) };
        for run in op.runs.iter().filter(|r| shown.rapids || !r.rapid) {
            let points: Vec<Pos2> = run.points.iter().map(|p| fit.to_screen(orbit.project(*p))).collect();
            if run.rapid {
                let grey = Color32::from_gray(140).gamma_multiply(if faded { 0.3 } else { 1.0 });
                painter.extend(Shape::dashed_line(&points, Stroke::new(1.0, grey), 5.0, 4.0));
            } else {
                if shown.arrows {
                    crate::view::draw_arrows(painter, &points, c);
                }
                painter.line(points, Stroke::new(1.5, c));
            }
        }
    }
    draw_zero(painter, fit, orbit);
    draw_tool_arrow(painter, fit, orbit, paths, text);
}

fn draw_stock_edges(painter: &egui::Painter, fit: &Fit, orbit: Orbit, stock: &Stock, text: Color32) {
    let seen = Stroke::new(1.5, text.gamma_multiply(0.7));
    let behind = Stroke::new(1.0, text.gamma_multiply(0.35));
    let screen = |p: [f64; 3]| fit.to_screen(orbit.project(p));
    match *stock {
        Stock::Box { min, max } => {
            for (a, b, hidden) in box_edges(min, max, orbit) {
                if hidden {
                    painter.extend(Shape::dashed_line(&[screen(a), screen(b)], behind, 4.0, 4.0));
                } else {
                    painter.line_segment([screen(a), screen(b)], seen);
                }
            }
        }
        Stock::Round { center, radius, inner, z } => {
            for r in [radius, inner].into_iter().filter(|r| *r > 0.0) {
                for h in z {
                    painter.line(circle(center, r, h).into_iter().map(screen).collect(), if r == radius { seen } else { behind });
                }
            }
            // The two lines along the bar where its outline turns, seen from this side.
            let (right, ..) = orbit.basis();
            let side = [right[0], right[1]];
            let n = (side[0] * side[0] + side[1] * side[1]).sqrt();
            if n > 1e-6 {
                for s in [-1.0, 1.0] {
                    let x = center[0] + s * radius * side[0] / n;
                    let y = center[1] + s * radius * side[1] / n;
                    painter.line_segment([screen([x, y, z[0]]), screen([x, y, z[1]])], seen);
                }
            }
        }
    }
}

/// The work zero: X red, Y green, Z blue, each as long on the screen as the axis appears.
fn draw_zero(painter: &egui::Painter, fit: &Fit, orbit: Orbit) {
    let o = fit.to_screen(orbit.project([0.0, 0.0, 0.0]));
    let axes = [("X", Color32::from_rgb(220, 50, 50)), ("Y", Color32::from_rgb(40, 170, 60)), ("Z", Color32::from_rgb(50, 100, 230))];
    for (k, (name, c)) in axes.into_iter().enumerate() {
        let mut unit = [0.0; 3];
        unit[k] = 1.0;
        let q = orbit.project(unit);
        // Screen up is minus y.
        let dir = Vec2::new(q[0] as f32, -q[1] as f32);
        if dir.length() < 0.15 {
            // The axis points at the eye or away: a dot.
            painter.circle_filled(o, 3.0, c);
            continue;
        }
        let arrow = dir * 28.0;
        painter.arrow(o, arrow, Stroke::new(2.0, c));
        painter.text(o + arrow * 1.15, Align2::CENTER_CENTER, name, FontId::proportional(11.0), c);
    }
}

/// Where the tool comes from: work +Z, down onto the top of the stock (or of the paths).
fn draw_tool_arrow(painter: &egui::Painter, fit: &Fit, orbit: Orbit, paths: &Paths, text: Color32) {
    let Some(top) = tool_target(paths) else { return };
    let at = fit.to_screen(orbit.project(top));
    let q = orbit.project([0.0, 0.0, 1.0]);
    let down = Vec2::new(-q[0] as f32, q[1] as f32);
    let c = text.gamma_multiply(0.85);
    if down.length() < 0.15 {
        // Seen straight from above: the tool comes towards the eye.
        painter.circle_stroke(at, 7.0, Stroke::new(2.0, c));
        painter.circle_filled(at, 2.0, c);
        painter.text(at + Vec2::new(10.0, -10.0), Align2::LEFT_BOTTOM, t!("Tool"), FontId::proportional(11.0), c);
        return;
    }
    let length = 46.0 * down.length().max(0.4);
    let from = at - down.normalized() * length;
    painter.arrow(from, at - from, Stroke::new(2.5, c));
    painter.text(from, Align2::CENTER_BOTTOM, t!("Tool"), FontId::proportional(11.0), c);
}

/// The point the tool arrow ends at: the middle of the stock's top, else of the paths' top.
pub fn tool_target(paths: &Paths) -> Option<[f64; 3]> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let points: Vec<[f64; 3]> = match &paths.stock {
        Some(stock) => stock_points(stock),
        None => paths.operations.iter().flat_map(|op| op.runs.iter().flat_map(|r| r.points.iter().copied())).collect(),
    };
    for p in points {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    lo[0].is_finite().then(|| [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, hi[2]])
}

#[cfg(test)]
mod tests;
