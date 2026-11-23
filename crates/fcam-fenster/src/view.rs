//! The toolpath view: one setup's planned paths (FCam 0.28, `overview` with `paths`) from above
//! or from the front or side, in work coordinates, with the stock and the work zero. It shows the
//! paths as FCam plans them for the program; it does not read the written program back.
//!
//! The wheel zooms about the cursor, dragging moves the picture, a double click fits it again.

use crate::model::{PathOperation, Paths, Stock};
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
            Projection::Top => "Draufsicht X/Y",
            Projection::Front => "Vorne X/Z",
            Projection::Side => "Seite Y/Z",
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
    /// Operation numbers the user hid.
    pub hidden: BTreeSet<usize>,
    zoom: f32,
    pan: Vec2,
    /// The job and setup the zoom belongs to: another setup is fitted again.
    shown: Option<(String, Option<String>, Projection)>,
}

impl Default for ViewState {
    fn default() -> ViewState {
        ViewState { projection: Projection::Top, rapids: true, cutter_width: false, hidden: BTreeSet::new(), zoom: 1.0, pan: Vec2::ZERO, shown: None }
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

/// The view: its controls, the operations to show or hide, and the picture.
pub fn show(ui: &mut egui::Ui, state: &mut ViewState, paths: Option<&Paths>) {
    let Some(paths) = paths else {
        ui.weak("lade die Bahnen …");
        // The panel keeps the height its content takes: the view holds its place while it loads.
        ui.allocate_space(ui.available_size());
        return;
    };
    if let Some(e) = &paths.error {
        ui.colored_label(Color32::from_rgb(200, 70, 50), format!("Bahnen: {e}"));
        ui.allocate_space(ui.available_size());
        return;
    }
    let key = (paths.job.clone(), paths.setup.clone(), state.projection);
    if state.shown.as_ref() != Some(&key) {
        state.fit_again();
        state.shown = Some(key);
    }
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!("Bahnen: {} · Job „{}“", paths.setup.as_deref().unwrap_or("?"), paths.job));
        if !paths.orientation.is_empty() {
            ui.weak(&paths.orientation);
        }
        ui.weak("(Hinweis)").on_hover_text(
            "So plant FCam die Bahnen für das Programm, in Werkstückkoordinaten (Nullpunkt der Aufspannung). \
             Das ist nicht das geschriebene Programm zurückgelesen; das prüft FCam beim Schreiben.",
        );
    });
    ui.horizontal_wrapped(|ui| {
        for p in Projection::ALL {
            ui.selectable_value(&mut state.projection, p, p.label());
        }
        ui.checkbox(&mut state.rapids, "Eilgänge");
        ui.add_enabled(state.projection == Projection::Top, egui::Checkbox::new(&mut state.cutter_width, "Fräserbreite"))
            .on_hover_text("jeder Schnitt so breit wie sein Fräser: ungefähr, was die Bearbeitung wegnimmt");
        if ui.button("Einpassen").on_hover_text("oder Doppelklick ins Bild").clicked() {
            state.fit_again();
        }
    });
    let mut hovered_op = None;
    ui.horizontal_wrapped(|ui| {
        for op in &paths.operations {
            if let Some(n) = legend(ui, state, op) {
                hovered_op = Some(n);
            }
        }
    });
    let size = ui.available_size().max(Vec2::new(120.0, 120.0));
    let (response, painter) = ui.allocate_painter(size, Sense::click_and_drag());
    let rect = response.rect;
    if response.double_clicked() {
        state.fit_again();
    }
    if response.dragged() {
        state.pan += response.drag_delta();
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
    let b = bounds(paths, state.projection, &state.hidden, state.rapids);
    let fit = Fit::new(b, rect, state.zoom, state.pan);
    painter.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
    let step = grid(&painter, &fit, rect, ui.visuals().weak_text_color().gamma_multiply(0.25));
    if let Some(stock) = &paths.stock {
        draw_stock(&painter, &fit, state.projection, stock, ui.visuals().text_color());
    }
    for op in paths.operations.iter().filter(|op| !state.hidden.contains(&op.number)) {
        let faded = hovered_op.is_some_and(|n| n != op.number);
        draw_operation(&painter, &fit, state, op, faded);
    }
    draw_zero(&painter, &fit, state.projection);
    let (across, up) = state.projection.names();
    let mut corner = format!("Raster {} mm", trim(step));
    if let Some(pos) = response.hover_pos() {
        let q = fit.to_plane(pos);
        corner = format!("{across} {:.2}  {up} {:.2}   ·   {corner}", q[0], q[1]);
    }
    painter.text(rect.left_top() + Vec2::new(6.0, 4.0), Align2::LEFT_TOP, corner, FontId::monospace(12.0), ui.visuals().text_color());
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
        label.push_str(" (übersprungen)");
    }
    let hint = match &op.error {
        Some(e) => format!("keine Bahn: {e}"),
        None if op.skip => "übersprungen: nicht im Programm".to_owned(),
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
        ui.colored_label(Color32::from_rgb(200, 70, 50), "keine Bahn");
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
