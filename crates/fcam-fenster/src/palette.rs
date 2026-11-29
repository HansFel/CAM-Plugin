//! The window's colours: each part of a job has its own, so the tree reads at a glance. A job is
//! blue, a setup teal (the current one stronger), the tools amber (also each operation's `T`
//! badge, which ties it to its tool), the library a paler amber and the machines violet. Each
//! operation kind has a colour of its own, and buttons are coloured by what they do: change
//! (blue), program (green), remove (red). Every colour is a tint over the theme's own background,
//! so it reads in the dark and in the light theme.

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

/// `accent` as a fill over the theme's background: faint for a section, stronger with `strong`.
fn tint(ui: &egui::Ui, accent: Color32, strong: bool) -> Color32 {
    let alpha = match (ui.visuals().dark_mode, strong) {
        (true, false) => 0.14,
        (true, true) => 0.26,
        (false, false) => 0.10,
        (false, true) => 0.20,
    };
    accent.gamma_multiply(alpha)
}

/// A section of the tree: a rounded frame tinted with `accent`, its border stronger with `strong`
/// (the current setup).
pub fn section<R>(ui: &mut egui::Ui, accent: Color32, strong: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let stroke = Stroke::new(if strong { 2.0 } else { 1.0 }, accent.gamma_multiply(if strong { 0.9 } else { 0.5 }));
    let inner = egui::Frame::new()
        .fill(tint(ui, accent, false))
        .stroke(stroke)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(6))
        .outer_margin(Margin::symmetric(0, 3))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    inner.inner
}

/// A section heading in its colour.
pub fn heading(text: impl Into<String>, accent: Color32) -> RichText {
    RichText::new(text).strong().color(accent)
}

/// A small coloured badge: `text` on a tint of `accent`.
pub fn badge(ui: &mut egui::Ui, text: impl Into<String>, accent: Color32) -> egui::Response {
    egui::Frame::new()
        .fill(tint(ui, accent, true))
        .stroke(Stroke::new(1.0, accent.gamma_multiply(0.8)))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| ui.label(RichText::new(text).small().strong().color(accent)))
        .response
}

/// A button coloured by what it does.
pub fn button(ui: &egui::Ui, text: &str, accent: Color32) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_owned()).color(accent)).fill(tint(ui, accent, true)).stroke(Stroke::new(1.0, accent.gamma_multiply(0.6)))
}

/// [`button`], small.
pub fn small_button(ui: &egui::Ui, text: &str, accent: Color32) -> egui::Button<'static> {
    button(ui, text, accent).small()
}
