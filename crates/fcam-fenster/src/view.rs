//! The toolpath view: one setup's planned paths (FCam 0.28, `overview` with `paths`) from above
//! or from the front or side, in work coordinates, with the stock and the work zero. It shows the
//! paths as FCam plans them for the program; it does not read the written program back.
//!
//! The wheel zooms about the cursor, dragging moves the picture, a double click fits it again.

use crate::model::{BodyMesh, PathOperation, Paths, Simulation, Stock};
use crate::t;
use crate::view3d::{self, Orbit};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};
use std::collections::BTreeSet;

/// Which two work axes the picture shows: the first across, the second up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Projection {
    /// From above: X across, Y up.
    #[default]
    Top,
    /// From the front: X across, Z up.
    Front,
    /// From the side: Y across, Z up.
    Side,
}

impl Projection {
    pub const ALL: [Projection; 3] = [Projection::Top, Projection::Front, Projection::Side];

    /// The work axes across and up (0 X, 1 Y, 2 Z).
    pub fn axes(self) -> (usize, usize) {
        match self {
            Projection::Top => (0, 1),
            Projection::Front => (0, 2),
            Projection::Side => (1, 2),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Projection::Top => t!("Top X/Y"),
            Projection::Front => t!("Front X/Z"),
            Projection::Side => t!("Side Y/Z"),
        }
    }

    fn names(self) -> (&'static str, &'static str) {
        match self {
            Projection::Top => ("X", "Y"),
            Projection::Front => ("X", "Z"),
            Projection::Side => ("Y", "Z"),
        }
    }

    /// A work point in the picture's plane.
    pub fn project(self, p: [f64; 3]) -> [f64; 2] {
        let (a, b) = self.axes();
        [p[a], p[b]]
    }
}

/// What the user chose in the view; kept while the window runs.
pub struct ViewState {
    pub projection: Projection,
    pub rapids: bool,
    /// Draws each cut as wide as its cutter (from above): roughly what the operation takes away.
    pub cutter_width: bool,
    /// Shows the selected SolidCraft body's display mesh behind the toolpaths.
    pub show_model: bool,
    /// Asks FCam for the height-field material-removal simulation with every reload. Off by
    /// default: it costs a run of every planned operation. The worker turns it off again when the
    /// installed FCam cannot simulate (`Update::Simulation`).
    pub simulate: bool,
    /// Operation numbers the user hid.
    pub hidden: BTreeSet<usize>,
    /// The setup's toolpaths at all; off shows only the part, the stock and the zero.
    pub toolpaths: bool,
    /// Arrows along each cut in its direction of travel.
    pub arrows: bool,
    /// The 3D view (0.35) instead of the flat projection: the part in its stock, turned by dragging.
    pub three_d: bool,
    pub orbit: Orbit,
    zoom: f32,
    pan: Vec2,
    /// The job, setup and view the zoom belongs to: another one is fitted again.
    shown: Option<(String, Option<String>, Projection, bool)>,
}

impl Default for ViewState {
    fn default() -> ViewState {
        ViewState {
            projection: Projection::Top,
            rapids: true,
            cutter_width: false,
            show_model: true,
            simulate: false,
            hidden: BTreeSet::new(),
            toolpaths: true,
            arrows: true,
            // The 3D view first: the part in its stock reads at a glance (FCam-Fenster 0.38).
            three_d: true,
            orbit: Orbit::ISO,
            zoom: 1.0,
            pan: Vec2::ZERO,
            shown: None,
        }
    }
}

impl ViewState {
    fn fit_again(&mut self) {
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
    }
}

/// The box round everything drawn in the picture's plane, `[min_u, min_v, max_u, max_v]`: the
/// visible operations' points (the rapids only when shown), the stock and the zero.
pub fn bounds(paths: &Paths, projection: Projection, hidden: &BTreeSet<usize>, rapids: bool) -> [f64; 4] {
    let mut b: [f64; 4] = [0.0; 4];
    let mut grow = |q: [f64; 2]| {
        b[0] = b[0].min(q[0]);
        b[1] = b[1].min(q[1]);
        b[2] = b[2].max(q[0]);
        b[3] = b[3].max(q[1]);
    };
    for op in paths.operations.iter().filter(|op| !hidden.contains(&op.number)) {
        for run in op.runs.iter().filter(|r| rapids || !r.rapid) {
            for p in &run.points {
                grow(projection.project(*p));
            }
        }
    }
    if let Some(stock) = &paths.stock {
        let (lo, hi) = stock_box(stock);
        grow(projection.project(lo));
        grow(projection.project(hi));
    }
    b
}

/// The same bounds, optionally grown around the selected body's display mesh.
pub fn bounds_with_model(paths: &Paths, projection: Projection, hidden: &BTreeSet<usize>, rapids: bool, show_model: bool) -> [f64; 4] {
    let mut b = bounds(paths, projection, hidden, rapids);
    if show_model && let Some(mesh) = &paths.model {
        for p in &mesh.positions {
            let q = projection.project(*p);
            b[0] = b[0].min(q[0]);
            b[1] = b[1].min(q[1]);
            b[2] = b[2].max(q[0]);
            b[3] = b[3].max(q[1]);
        }
    }
    b
}

/// The stock's lowest and highest corner in work coordinates.
fn stock_box(stock: &Stock) -> ([f64; 3], [f64; 3]) {
    match *stock {
        Stock::Box { min, max } => (min, max),
        Stock::Round { center, radius, z, .. } => ([center[0] - radius, center[1] - radius, z[0]], [center[0] + radius, center[1] + radius, z[1]]),
    }
}

/// The step of 1, 2 or 5 times a power of ten that is at least `raw`.
pub fn nice_step(raw: f64) -> f64 {
    if !raw.is_finite() || raw <= 0.0 {
        return 1.0;
    }
    let power = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * power).find(|s| *s >= raw * (1.0 - 1e-9)).unwrap_or(10.0 * power)
}

/// Work plane to screen and back: `bounds` fitted into `rect` (with a margin), then the user's
/// zoom and pan. Up on the screen is up in the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// Screen points per mm.
    pub scale: f64,
    centre: [f64; 2],
    origin: Pos2,
}

impl Fit {
    pub fn new(bounds: [f64; 4], rect: Rect, zoom: f32, pan: Vec2) -> Fit {
        let du = (bounds[2] - bounds[0]).max(1.0);
        let dv = (bounds[3] - bounds[1]).max(1.0);
        let base = (f64::from(rect.width()) / du).min(f64::from(rect.height()) / dv) * 0.9;
        let centre = [(bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0];
        Fit { scale: base * f64::from(zoom), centre, origin: rect.center() + pan }
    }

    pub fn to_screen(self, q: [f64; 2]) -> Pos2 {
        Pos2::new(self.origin.x + ((q[0] - self.centre[0]) * self.scale) as f32, self.origin.y - ((q[1] - self.centre[1]) * self.scale) as f32)
    }

    pub fn to_plane(self, pos: Pos2) -> [f64; 2] {
        [self.centre[0] + f64::from(pos.x - self.origin.x) / self.scale, self.centre[1] - f64::from(pos.y - self.origin.y) / self.scale]
    }
}

/// The pan that keeps the point under `cursor` where it is when the zoom grows by `factor`
/// (`centre` is the canvas's centre).
pub fn pan_for_zoom(pan: Vec2, cursor: Pos2, centre: Pos2, factor: f32) -> Vec2 {
    let from_origin = cursor - centre - pan;
    cursor - centre - from_origin * factor
}

/// A colour per operation number, the same on every reload.
pub fn colour(number: usize) -> Color32 {
    const PALETTE: [Color32; 8] = [
        Color32::from_rgb(31, 119, 180),
        Color32::from_rgb(214, 39, 40),
        Color32::from_rgb(44, 160, 44),
        Color32::from_rgb(148, 103, 189),
        Color32::from_rgb(255, 127, 14),
        Color32::from_rgb(23, 190, 207),
        Color32::from_rgb(140, 86, 75),
        Color32::from_rgb(227, 119, 194),
    ];
    PALETTE[number.saturating_sub(1) % PALETTE.len()]
}

/// The view: its controls, the operations to show or hide, and the picture. Returns the new
/// state of the "Simulation" box when the user switched it, so the worker can ask again.
pub fn show(ui: &mut egui::Ui, state: &mut ViewState, paths: Option<&Paths>) -> Option<bool> {
    let Some(paths) = paths else {
        ui.weak(t!("loading the toolpaths …"));
        // The panel keeps the height its content takes: the view holds its place while it loads.
        ui.allocate_space(ui.available_size());
        return None;
    };
    if let Some(e) = &paths.error {
        ui.colored_label(crate::style::ERROR, t!("Toolpaths: {e}", e = e));
        ui.allocate_space(ui.available_size());
        return None;
    }
    let key = (paths.job.clone(), paths.setup.clone(), state.projection, state.three_d);
    if state.shown.as_ref() != Some(&key) {
        state.fit_again();
        state.shown = Some(key);
    }
    ui.horizontal_wrapped(|ui| {
        ui.strong(t!("Toolpaths: {setup} · job “{job}”", setup = paths.setup.as_deref().unwrap_or("?"), job = paths.job));
        if !paths.orientation.is_empty() {
            ui.weak(&paths.orientation);
        }
        ui.weak(t!("(note)")).on_hover_text(t!(
            "This is how FCam plans the toolpaths for the program, in work coordinates (the setup's work zero). It is not the written program read back; FCam checks that when it writes the program."
        ));
    });
    let mut toggled = None;
    ui.horizontal_wrapped(|ui| {
        for p in Projection::ALL {
            if ui.selectable_label(!state.three_d && state.projection == p, p.label()).clicked() {
                state.projection = p;
                state.three_d = false;
            }
        }
        if ui
            .selectable_label(state.three_d, "3D")
            .on_hover_text(t!("the part in its stock, the work zero and the tool direction in 3D; drag turns, Shift+drag moves"))
            .clicked()
        {
            state.three_d = true;
        }
        ui.checkbox(&mut state.toolpaths, t!("Toolpaths")).on_hover_text(t!("all toolpaths of the setup; the boxes below show or hide single operations"));
        ui.add_enabled(state.toolpaths, egui::Checkbox::new(&mut state.arrows, t!("Direction")))
            .on_hover_text(t!("arrows along each cut in the direction the tool travels"));
        ui.checkbox(&mut state.rapids, t!("Rapids"));
        ui.add_enabled(state.projection == Projection::Top && !state.three_d, egui::Checkbox::new(&mut state.cutter_width, t!("Cutter width")))
            .on_hover_text(t!("each cut as wide as its cutter: roughly what the operation removes"));
        ui.checkbox(&mut state.show_model, t!("Model"))
            .on_hover_text(t!("the part behind the toolpaths: the body selected in SolidCraft, else the job's body"));
        if ui
            .checkbox(&mut state.simulate, t!("Simulation"))
            .on_hover_text(t!(
                "Material removal as a height field: the material left after every operation, rapids through material and cuts deeper than the flute length. No check of clamps, holders or undercuts."
            ))
            .changed()
        {
            toggled = Some(state.simulate);
        }
        if ui.button(t!("Fit")).on_hover_text(t!("or double-click the picture")).clicked() {
            state.fit_again();
        }
    });
    if state.three_d {
        ui.horizontal_wrapped(|ui| {
            ui.weak(t!("View:"));
            for (name, orbit) in Orbit::PRESETS {
                if ui.selectable_label(state.orbit == orbit, crate::i18n::tr(name)).clicked() {
                    state.orbit = orbit;
                    state.fit_again();
                }
            }
        });
    }
    let mut hovered_op = None;
    ui.horizontal_wrapped(|ui| {
        for op in &paths.operations {
            if let Some(n) = legend(ui, state, op) {
                hovered_op = Some(n);
            }
        }
    });
    if state.show_model {
        ui.horizontal_wrapped(|ui| {
            match &paths.model {
                Some(mesh) => {
                    ui.weak(t!("Model: {body} · {n} triangles · work coordinates of the setup", body = mesh.body, n = mesh.triangles.len()))
                }
                None => ui.weak(t!("select the model in SolidCraft; the toolpaths stay as they are")),
            };
            if let Some(e) = &paths.model_error {
                ui.colored_label(crate::style::ERROR, t!("Model: {e}", e = e));
            }
        });
    }
    let simulation = if state.simulate { paths.simulation.as_ref() } else { None };
    if state.simulate {
        let (summary, problems) = simulation_lines(simulation);
        ui.horizontal_wrapped(|ui| {
            ui.weak(summary);
        });
        for p in problems {
            ui.colored_label(crate::style::ERROR, p);
        }
    }
    let size = ui.available_size().max(Vec2::new(120.0, 120.0));
    let (response, painter) = ui.allocate_painter(size, Sense::click_and_drag());
    let rect = response.rect;
    if response.double_clicked() {
        state.fit_again();
    }
    if response.dragged() {
        let move_it = ui.input(|i| i.modifiers.shift)
            || response.dragged_by(egui::PointerButton::Secondary)
            || response.dragged_by(egui::PointerButton::Middle);
        if state.three_d && !move_it {
            state.orbit = state.orbit.turned(response.drag_delta());
        } else {
            state.pan += response.drag_delta();
        }
    }
    if let Some(cursor) = response.hover_pos() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            let factor = (scroll * 0.002).exp();
            let zoom = (state.zoom * factor).clamp(0.05, 500.0);
            state.pan = pan_for_zoom(state.pan, cursor, rect.center(), zoom / state.zoom);
            state.zoom = zoom;
        }
    }
    if state.three_d {
        let stock_left = simulation.and_then(|s| s.mesh.as_ref()).map(|m| (m.positions.as_slice(), m.triangles.as_slice()));
        let shown = view3d::Shown {
            hidden: &state.hidden,
            rapids: state.rapids,
            show_model: state.show_model,
            toolpaths: state.toolpaths,
            arrows: state.arrows,
            stock_left,
        };
        let fit = Fit::new(view3d::bounds(paths, state.orbit, &shown), rect, state.zoom, state.pan);
        painter.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
        view3d::draw(&painter, &fit, state.orbit, paths, &shown, hovered_op, ui.visuals().text_color());
        let hint = t!("3D · drag: turn · Shift+drag: move · wheel: zoom · double-click: fit");
        painter.text(rect.left_top() + Vec2::new(6.0, 4.0), Align2::LEFT_TOP, hint, FontId::monospace(12.0), ui.visuals().text_color());
        return toggled;
    }
    let b = bounds_with_model(paths, state.projection, &state.hidden, state.rapids, state.show_model);
    let fit = Fit::new(b, rect, state.zoom, state.pan);
    painter.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
    let step = grid(&painter, &fit, rect, ui.visuals().weak_text_color().gamma_multiply(0.25));
    if state.show_model
        && let Some(mesh) = &paths.model
    {
        draw_mesh(&painter, &fit, state.projection, mesh);
    }
    if let Some(left) = simulation.and_then(|s| s.mesh.as_ref()) {
        painter.add(shaded_mesh(&fit, state.projection, &left.positions, &left.triangles, STOCK_LEFT));
    }
    if let Some(stock) = &paths.stock {
        draw_stock(&painter, &fit, state.projection, stock, ui.visuals().text_color());
    }
    for op in paths.operations.iter().filter(|op| state.toolpaths && !state.hidden.contains(&op.number)) {
        let faded = hovered_op.is_some_and(|n| n != op.number);
        draw_operation(&painter, &fit, state, op, faded);
    }
    draw_zero(&painter, &fit, state.projection);
    let (across, up) = state.projection.names();
    let mut corner = t!("grid {step} mm", step = trim(step));
    if let Some(pos) = response.hover_pos() {
        let q = fit.to_plane(pos);
        corner = format!("{across} {:.2}  {up} {:.2}   ·   {corner}", q[0], q[1]);
    }
    painter.text(rect.left_top() + Vec2::new(6.0, 4.0), Align2::LEFT_TOP, corner, FontId::monospace(12.0), ui.visuals().text_color());
    toggled
}

/// The simulation's one-line summary and the lines to show in red: its failure, its warnings.
/// `None` is a reply without a simulation yet (still loading, or an FCam that has none).
pub fn simulation_lines(simulation: Option<&Simulation>) -> (String, Vec<String>) {
    let Some(s) = simulation else {
        return (t!("Simulation: computing …").to_owned(), Vec::new());
    };
    if let Some(e) = &s.error {
        return (t!("Simulation: not possible").to_owned(), vec![t!("Simulation: {e}", e = e)]);
    }
    let mut summary = t!("Simulation: {removed} cm³ removed · cell {cell} mm", removed = trim(s.removed / 1000.0), cell = trim(s.cell));
    if !s.complete {
        summary.push_str(t!(" · incomplete"));
    }
    summary.push_str(t!(" · height field, no collision check"));
    (summary, s.warnings.clone())
}

/// One operation's entry in the legend: its colour, a box to show or hide it, and why it has no
/// path. Returns its number while the pointer is on it.
fn legend(ui: &mut egui::Ui, state: &mut ViewState, op: &PathOperation) -> Option<usize> {
    let (swatch, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    let fill = if op.skip || op.error.is_some() { Color32::GRAY } else { colour(op.number) };
    ui.painter().rect_filled(swatch, 2.0, fill);
    let mut visible = !state.hidden.contains(&op.number);
    let tools: Vec<String> = op.tools.iter().map(|t| format!("T{} Ø{}", t.number, trim(t.diameter))).collect();
    let mut label = format!("{} {}", op.number, op.name);
    if op.skip {
        label.push_str(t!(" (skipped)"));
    }
    let hint = match &op.error {
        Some(e) => t!("no toolpath: {e}", e = e),
        None if op.skip => t!("skipped: not in the program").to_owned(),
        None => tools.join(", "),
    };
    let response = ui.checkbox(&mut visible, label).on_hover_text(hint);
    if response.changed() {
        if visible {
            state.hidden.remove(&op.number);
        } else {
            state.hidden.insert(op.number);
        }
    }
    if op.error.is_some() {
        ui.colored_label(crate::style::ERROR, t!("no toolpath"));
    }
    response.hovered().then_some(op.number)
}

/// Grid lines about 60 points apart, on round millimetres; returns the step.
fn grid(painter: &egui::Painter, fit: &Fit, rect: Rect, colour: Color32) -> f64 {
    let step = nice_step(60.0 / fit.scale);
    let lo = fit.to_plane(rect.left_bottom());
    let hi = fit.to_plane(rect.right_top());
    let stroke = Stroke::new(1.0, colour);
    let mut u = (lo[0] / step).floor() * step;
    while u <= hi[0] {
        let x = fit.to_screen([u, 0.0]).x;
        painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], stroke);
        u += step;
    }
    let mut v = (lo[1] / step).floor() * step;
    while v <= hi[1] {
        let y = fit.to_screen([0.0, v]).y;
        painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], stroke);
        v += step;
    }
    step
}

/// Filled display triangles, shaded by their facing and painted back to front. This is display
/// geometry only, never a claim of stock removal or collision verification.
fn draw_mesh(painter: &egui::Painter, fit: &Fit, projection: Projection, mesh: &BodyMesh) {
    painter.add(mesh_shape(fit, projection, mesh));
}

/// Builds the shaded display mesh separately so its projection and ordering can be tested.
fn mesh_shape(fit: &Fit, projection: Projection, mesh: &BodyMesh) -> egui::Mesh {
    shaded_mesh(fit, projection, &mesh.positions, &mesh.triangles, BODY)
}

/// How a display mesh is tinted: its base colour, times `ambient + facing · (how square the
/// triangle faces the viewer)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shade {
    pub base: Color32,
    pub ambient: f32,
    pub facing: f32,
}

/// The selected body: light enough that the dashed grey rapids and the paths stay readable on top
/// of it (0.32).
pub(crate) const BODY: Shade = Shade { base: Color32::from_rgb(100, 120, 150), ambient: 0.05, facing: 0.13 };

/// The simulated stock left: warm so it stands apart from the body, and as light, for the paths.
pub(crate) const STOCK_LEFT: Shade = Shade { base: Color32::from_rgb(190, 150, 95), ambient: 0.06, facing: 0.16 };

/// Any display triangles (the body, the simulated stock left), shaded by their facing and sorted
/// back to front. A triangle naming a missing point is skipped, never a panic.
fn shaded_mesh(fit: &Fit, projection: Projection, positions: &[[f64; 3]], triangles: &[[u32; 3]], shade: Shade) -> egui::Mesh {
    let axis = match projection {
        Projection::Top => 2,
        Projection::Front => 1,
        Projection::Side => 0,
    };
    let mut shaded = Vec::with_capacity(triangles.len());
    for tri in triangles {
        let (Some(a), Some(b), Some(c)) = (positions.get(tri[0] as usize), positions.get(tri[1] as usize), positions.get(tri[2] as usize)) else {
            continue;
        };
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let normal = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let length2 = normal.iter().map(|n| n * n).sum::<f64>();
        if length2 <= 1e-18 {
            continue;
        }
        let depth = (a[axis] + b[axis] + c[axis]) / 3.0;
        let facing = normal[axis].abs() / length2.sqrt();
        let colour = shade.base.gamma_multiply(shade.ambient + shade.facing * facing as f32);
        let points = [fit.to_screen(projection.project(*a)), fit.to_screen(projection.project(*b)), fit.to_screen(projection.project(*c))];
        shaded.push((depth, points, colour));
    }
    shaded.sort_by(|a, b| match projection {
        Projection::Top | Projection::Side => a.0.total_cmp(&b.0),
        // Front looks from -Y: nearer triangles have smaller Y and must be painted last.
        Projection::Front => b.0.total_cmp(&a.0),
    });
    let mut out = egui::Mesh::default();
    for (_, points, colour) in shaded {
        let base = out.vertices.len() as u32;
        out.vertices.extend(points.map(|pos| egui::epaint::Vertex { pos, uv: Pos2::ZERO, color: colour }));
        out.indices.extend([base, base + 1, base + 2]);
    }
    out
}

fn draw_stock(painter: &egui::Painter, fit: &Fit, projection: Projection, stock: &Stock, colour: Color32) {
    let stroke = Stroke::new(1.5, colour.gamma_multiply(0.6));
    let fill = colour.gamma_multiply(0.06);
    match (stock, projection) {
        (&Stock::Round { center, radius, inner, .. }, Projection::Top) => {
            let c = fit.to_screen(center);
            painter.circle(c, (radius * fit.scale) as f32, fill, stroke);
            if inner > 0.0 {
                painter.circle_stroke(c, (inner * fit.scale) as f32, stroke);
            }
        }
        _ => {
            let (lo, hi) = stock_box(stock);
            let a = fit.to_screen(projection.project(lo));
            let b = fit.to_screen(projection.project(hi));
            let r = Rect::from_two_pos(a, b);
            painter.rect_filled(r, 0.0, fill);
            painter.rect_stroke(r, 0.0, stroke, StrokeKind::Middle);
        }
    }
}

/// Screen points apart that direction arrows are set along a cut.
pub const ARROW_SPACING: f32 = 80.0;

/// Where direction arrows go along a run drawn through `points` (screen): every `spacing` points
/// of its length, starting half a spacing in, and one in the middle of a run shorter than that;
/// each with its unit direction of travel there. Steps shorter than half a point are skipped.
pub fn arrow_marks(points: &[Pos2], spacing: f32) -> Vec<(Pos2, Vec2)> {
    let steps: Vec<(Pos2, Vec2, f32)> = points
        .windows(2)
        .filter_map(|w| {
            let d = w[1] - w[0];
            let len = d.length();
            (len > 0.5).then(|| (w[0], d / len, len))
        })
        .collect();
    let total: f32 = steps.iter().map(|s| s.2).sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let mut at = if total < spacing { total / 2.0 } else { spacing / 2.0 };
    let mut marks = Vec::new();
    let mut walked = 0.0;
    for (start, dir, len) in steps {
        while at <= walked + len && marks.len() < 2000 {
            marks.push((start + dir * (at - walked), dir));
            at += spacing;
        }
        walked += len;
    }
    marks
}

/// A filled arrowhead at `tip`, pointing along `dir` (a unit vector), `size` points long.
pub fn arrowhead(painter: &egui::Painter, tip: Pos2, dir: Vec2, size: f32, colour: Color32) {
    let back = tip - dir * size;
    let side = Vec2::new(-dir.y, dir.x) * (size * 0.45);
    painter.add(Shape::convex_polygon(vec![tip, back + side, back - side], colour, Stroke::NONE));
}

/// The arrows of one cut drawn through `points`, half a head ahead of each mark so the head sits
/// on the path.
pub fn draw_arrows(painter: &egui::Painter, points: &[Pos2], colour: Color32) {
    for (at, dir) in arrow_marks(points, ARROW_SPACING) {
        arrowhead(painter, at + dir * 4.0, dir, 8.0, colour);
    }
}

fn draw_operation(painter: &egui::Painter, fit: &Fit, state: &ViewState, op: &PathOperation, faded: bool) {
    let mut c = colour(op.number);
    if faded {
        c = c.gamma_multiply(0.25);
    }
    let diameter = op.tools.first().map_or(0.0, |t| t.diameter);
    for run in &op.runs {
        if run.rapid && !state.rapids {
            continue;
        }
        let points: Vec<Pos2> = run.points.iter().map(|p| fit.to_screen(state.projection.project(*p))).collect();
        if run.rapid {
            painter.extend(Shape::dashed_line(
                &points,
                Stroke::new(1.0, Color32::from_gray(140).gamma_multiply(if faded { 0.3 } else { 1.0 })),
                5.0,
                4.0,
            ));
            continue;
        }
        if state.cutter_width && state.projection == Projection::Top && diameter > 0.0 {
            let width = (diameter * fit.scale) as f32;
            painter.line(points.clone(), Stroke::new(width, c.gamma_multiply(0.18)));
        }
        if state.arrows {
            draw_arrows(painter, &points, c);
        }
        painter.line(points, Stroke::new(1.5, c));
    }
}

/// The work zero: the two axes of the picture as short arrows, X red, Y green, Z blue.
fn draw_zero(painter: &egui::Painter, fit: &Fit, projection: Projection) {
    let o = fit.to_screen([0.0, 0.0]);
    let colour = |axis: usize| match axis {
        0 => Color32::from_rgb(220, 50, 50),
        1 => Color32::from_rgb(40, 170, 60),
        _ => Color32::from_rgb(50, 100, 230),
    };
    let (a, b) = projection.axes();
    let (across, up) = projection.names();
    painter.arrow(o, Vec2::new(24.0, 0.0), Stroke::new(2.0, colour(a)));
    painter.arrow(o, Vec2::new(0.0, -24.0), Stroke::new(2.0, colour(b)));
    painter.text(o + Vec2::new(27.0, 0.0), Align2::LEFT_CENTER, across, FontId::proportional(11.0), colour(a));
    painter.text(o + Vec2::new(0.0, -27.0), Align2::CENTER_BOTTOM, up, FontId::proportional(11.0), colour(b));
}

/// A number without trailing zeros: 10, 2.5, 0.05.
fn trim(v: f64) -> String {
    let text = format!("{v:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests;
