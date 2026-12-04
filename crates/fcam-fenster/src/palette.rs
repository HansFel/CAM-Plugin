//! The window's colours: each part of a job has its own, so the tree reads at a glance. A job is
//! blue, a setup teal (the current one framed in it), the tools amber (also each operation's `T`
//! badge, which ties it to its tool), the library a paler amber and the machines violet. Each
//! operation kind has a colour of its own. The colour marks a section by a stripe at its left edge
//! and the badges; the cards, titles and buttons stay neutral (`style`), so the tree stays calm.
//! Buttons are neutral, except the primary action (filled in the accent) and removing (red).

use crate::style;
use crate::t;
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};

pub const JOB: Color32 = Color32::from_rgb(70, 130, 220);
pub const SETUP: Color32 = Color32::from_rgb(30, 160, 150);
pub const TOOLS: Color32 = Color32::from_rgb(225, 145, 35);
pub const LIBRARY: Color32 = Color32::from_rgb(190, 160, 70);
pub const MACHINES: Color32 = Color32::from_rgb(150, 100, 215);
pub const CHANGE: Color32 = Color32::from_rgb(70, 130, 220);
pub const PROGRAM: Color32 = Color32::from_rgb(50, 155, 80);
pub const REMOVE: Color32 = Color32::from_rgb(205, 65, 50);
pub const ORDER: Color32 = Color32::from_rgb(130, 130, 140);

/// The colour of operation entry `entry` and the short name its badge shows.
pub fn operation(entry: &str) -> (Color32, &'static str) {
    match entry {
        "sketch" => (Color32::from_rgb(40, 150, 200), t!("Contour/pocket")),
        "rect" => (Color32::from_rgb(70, 170, 210), t!("Rectangle")),
        "model-face" => (Color32::from_rgb(160, 120, 80), t!("Facing")),
        "model-holes" => (Color32::from_rgb(200, 70, 150), t!("Holes")),
        "hole-pattern" => (Color32::from_rgb(210, 90, 170), t!("Hole pattern")),
        "model-bore" => (Color32::from_rgb(140, 90, 210), t!("Helix/thread")),
        "sketch-slot" => (Color32::from_rgb(230, 120, 50), t!("Slot")),
        "sketch-edge" => (Color32::from_rgb(220, 80, 110), t!("Chamfer/engraving")),
        _ => (ORDER, t!("Operation")),
    }
}

/// `accent` as a fill over the theme's background: faint, or stronger with `strong`.
fn tint(ui: &egui::Ui, accent: Color32, strong: bool) -> Color32 {
    let alpha = match (ui.visuals().dark_mode, strong) {
        (true, false) => 0.12,
        (true, true) => 0.22,
        (false, false) => 0.08,
        (false, true) => 0.16,
    };
    accent.gamma_multiply(alpha)
}

/// The width of a section's colour stripe.
const STRIPE: f32 = 3.0;

/// A section of the tree: a neutral card with a stripe of `accent` at its left edge, framed in
/// `accent` with `strong` (the current setup).
pub fn section<R>(ui: &mut egui::Ui, accent: Color32, strong: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let border = if strong { accent.gamma_multiply(0.85) } else { ui.visuals().widgets.noninteractive.bg_stroke.color };
    let radius = 5;
    let inner = egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(Margin { left: 10, right: 6, top: 5, bottom: 5 })
        .outer_margin(Margin::symmetric(0, 3))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    let card = inner.response.rect;
    let stripe = egui::Rect::from_min_max(card.left_top(), egui::pos2(card.left() + STRIPE, card.bottom()));
    let corners = CornerRadius { nw: radius, sw: radius, ne: 0, se: 0 };
    ui.painter().rect_filled(stripe, corners, if strong { accent } else { accent.gamma_multiply(0.8) });
    inner.inner
}

/// A section title: the title face, in the text colour (the section's stripe carries its colour).
pub fn heading(text: impl Into<String>) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name(style::SEMIBOLD.into()))
}

/// A small coloured badge: `text` on a tint of `accent`.
pub fn badge(ui: &mut egui::Ui, text: impl Into<String>, accent: Color32) -> egui::Response {
    egui::Frame::new()
        .fill(tint(ui, accent, true))
        .corner_radius(CornerRadius::same(3))
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| ui.label(RichText::new(text).small().strong().color(accent)))
        .response
}

/// A button: neutral, or with red text when it removes (`accent` [`REMOVE`]).
pub fn button(_ui: &egui::Ui, text: &str, accent: Color32) -> egui::Button<'static> {
    let text = RichText::new(text.to_owned());
    egui::Button::new(if accent == REMOVE { text.color(REMOVE) } else { text })
}

/// [`button`], small.
pub fn small_button(ui: &egui::Ui, text: &str, accent: Color32) -> egui::Button<'static> {
    button(ui, text, accent).small()
}

/// The primary action of its row: filled in the theme's accent.
pub fn primary(ui: &egui::Ui, text: &str) -> egui::Button<'static> {
    let accent = style::accent(ui);
    egui::Button::new(RichText::new(text.to_owned()).color(Color32::WHITE)).fill(accent).stroke(Stroke::new(1.0, accent))
}

/// The connection's state as a pill: a dot in green (`ok`) or red, and `text`.
pub fn status(ui: &mut egui::Ui, ok: bool, text: &str) -> egui::Response {
    let colour = if ok { style::OK } else { style::ERROR };
    egui::Frame::new()
        .fill(tint(ui, colour, false))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                dot(ui, colour);
                ui.label(RichText::new(text).small());
            });
        })
        .response
}

/// A round dot in `colour`, as tall as a line of small text.
pub fn dot(ui: &mut egui::Ui, colour: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, colour);
}
