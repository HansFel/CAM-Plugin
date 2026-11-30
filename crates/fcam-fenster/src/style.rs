//! FCam-Fenster's look: a calm CAD-style theme of its own, so the window sits well beside
//! SolidCraft without taking SolidCraft's brand material (its theme, UI kit and look are under the
//! SolidCraft Brand and Interface Licence; nothing of them is used here). Neutral graphite or paper
//! surfaces, thin borders, small radii, one blue accent for focus and selection, and IBM Plex Sans
//! and Mono (SIL OFL 1.1, `fonts/`). Colour stays for meaning: the parts of a job, the operation
//! kinds and the state of the connection (`palette`).

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke, TextStyle, Theme, Vec2, Visuals};
use std::sync::Arc;

/// IBM Plex Sans, variable in weight (SIL OFL 1.1, `fonts/ibm-plex-sans/OFL.txt`).
const PLEX_SANS: &[u8] = include_bytes!("../fonts/ibm-plex-sans/IBMPlexSans-Variable.ttf");
/// IBM Plex Mono Regular (SIL OFL 1.1, `fonts/ibm-plex-mono/OFL.txt`), for the G-code.
const PLEX_MONO: &[u8] = include_bytes!("../fonts/ibm-plex-mono/IBMPlexMono-Regular.ttf");

/// The family of headings and section titles: Plex Sans at weight 600.
pub const SEMIBOLD: &str = "fcam-semibold";

/// The accent: focus, selection, the primary button.
pub const ACCENT_DARK: Color32 = Color32::from_rgb(78, 140, 230);
pub const ACCENT_LIGHT: Color32 = Color32::from_rgb(36, 104, 200);
/// Connected, written, saved.
pub const OK: Color32 = Color32::from_rgb(64, 168, 96);
/// Not connected, refused, an error.
pub const ERROR: Color32 = Color32::from_rgb(214, 76, 64);
/// A plugin older or newer than the window.
pub const WARN: Color32 = Color32::from_rgb(222, 150, 40);

/// The accent of the theme `ui` draws with.
pub fn accent(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { ACCENT_DARK } else { ACCENT_LIGHT }
}

/// Installs the fonts, the sizes and both themes; the window follows the system's light or dark.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_visuals_of(Theme::Dark, visuals(true));
    ctx.set_visuals_of(Theme::Light, visuals(false));
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Body, FontId::proportional(13.5)),
            (TextStyle::Button, FontId::proportional(13.5)),
            (TextStyle::Heading, FontId::new(17.0, FontFamily::Name(SEMIBOLD.into()))),
            (TextStyle::Monospace, FontId::monospace(12.5)),
        ]
        .into();
        let s = &mut style.spacing;
        s.item_spacing = Vec2::new(6.0, 5.0);
        s.button_padding = Vec2::new(8.0, 3.0);
        s.interact_size.y = 22.0;
        s.indent = 16.0;
        s.menu_margin = egui::Margin::same(6);
        s.window_margin = egui::Margin::same(8);
    });
}

/// Plex Sans as the proportional face (regular, and [`SEMIBOLD`] for titles) and Plex Mono as the
/// monospace face, each ahead of egui's own faces, which stay for the symbols Plex lacks.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let fallbacks = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let weight = |w: f32| {
        let mut data = FontData::from_static(PLEX_SANS);
        data.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", w)]);
        Arc::new(data)
    };
    fonts.font_data.insert("plex-sans".to_owned(), weight(400.0));
    fonts.font_data.insert(SEMIBOLD.to_owned(), weight(600.0));
    fonts.font_data.insert("plex-mono".to_owned(), Arc::new(FontData::from_static(PLEX_MONO)));
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "plex-sans".to_owned());
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), std::iter::once(SEMIBOLD.to_owned()).chain(fallbacks).collect());
    fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "plex-mono".to_owned());
    fonts
}

/// The theme's surfaces, from the deepest (fields, the toolpath view) to the raised (hovered and
/// pressed widgets), with their border, text and weak text.
struct Tones {
    deep: Color32,
    panel: Color32,
    card: Color32,
    widget: Color32,
    hover: Color32,
    press: Color32,
    border: Color32,
    text: Color32,
    weak: Color32,
    accent: Color32,
}

const DARK: Tones = Tones {
    deep: Color32::from_rgb(22, 24, 28),
    panel: Color32::from_rgb(32, 34, 39),
    card: Color32::from_rgb(39, 42, 48),
    widget: Color32::from_rgb(48, 52, 59),
    hover: Color32::from_rgb(58, 63, 72),
    press: Color32::from_rgb(68, 74, 85),
    border: Color32::from_rgb(60, 64, 72),
    text: Color32::from_rgb(220, 223, 228),
    weak: Color32::from_rgb(140, 146, 156),
    accent: ACCENT_DARK,
};

const LIGHT: Tones = Tones {
    deep: Color32::from_rgb(255, 255, 255),
    panel: Color32::from_rgb(242, 243, 245),
    card: Color32::from_rgb(250, 250, 251),
    widget: Color32::from_rgb(228, 230, 234),
    hover: Color32::from_rgb(217, 220, 226),
    press: Color32::from_rgb(204, 208, 216),
    border: Color32::from_rgb(204, 208, 214),
    text: Color32::from_rgb(30, 33, 38),
    weak: Color32::from_rgb(102, 108, 118),
    accent: ACCENT_LIGHT,
};

/// The dark or the light theme.
fn visuals(dark: bool) -> Visuals {
    let t = if dark { DARK } else { LIGHT };
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    let small = CornerRadius::same(4);
    v.panel_fill = t.panel;
    v.window_fill = t.card;
    v.faint_bg_color = t.card;
    v.extreme_bg_color = t.deep;
    v.text_edit_bg_color = Some(t.deep);
    v.code_bg_color = t.deep;
    v.weak_text_color = Some(t.weak);
    v.hyperlink_color = t.accent;
    v.warn_fg_color = WARN;
    v.error_fg_color = ERROR;
    v.window_stroke = Stroke::new(1.0, t.border);
    v.window_corner_radius = CornerRadius::same(6);
    v.menu_corner_radius = CornerRadius::same(6);
    let shade = Color32::from_black_alpha(if dark { 110 } else { 40 });
    v.window_shadow = Shadow { offset: [0, 4], blur: 14, spread: 0, color: shade };
    v.popup_shadow = Shadow { offset: [0, 3], blur: 10, spread: 0, color: shade };
    v.selection.bg_fill = t.accent.gamma_multiply(if dark { 0.45 } else { 0.28 });
    v.selection.stroke = Stroke::new(1.0, t.accent);
    v.text_cursor.stroke = Stroke::new(2.0, t.accent);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = t.panel;
    w.noninteractive.weak_bg_fill = t.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, t.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, t.text);
    w.noninteractive.corner_radius = small;
    for (state, fill, stroke) in [
        (&mut w.inactive, t.widget, Stroke::new(1.0, t.border)),
        (&mut w.hovered, t.hover, Stroke::new(1.0, t.accent.gamma_multiply(0.7))),
        (&mut w.active, t.press, Stroke::new(1.0, t.accent)),
        (&mut w.open, t.hover, Stroke::new(1.0, t.border)),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = stroke;
        state.fg_stroke = Stroke::new(1.0, t.text);
        state.corner_radius = small;
        state.expansion = 0.0;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::{SEMIBOLD, fonts, visuals};
    use eframe::egui::FontFamily;

    #[test]
    fn plex_leads_the_faces_and_egui_keeps_the_symbols() {
        let f = fonts();
        assert_eq!(f.families[&FontFamily::Proportional][0], "plex-sans");
        assert_eq!(f.families[&FontFamily::Monospace][0], "plex-mono");
        let titles = &f.families[&FontFamily::Name(SEMIBOLD.into())];
        assert_eq!(titles[0], SEMIBOLD);
        assert!(titles.len() > 1, "egui's faces follow for symbols such as ▼ and ●");
        for family in [FontFamily::Proportional, FontFamily::Name(SEMIBOLD.into())] {
            assert!(f.families[&family].iter().any(|n| n == "NotoEmoji-Regular"), "🌐, ✔ and ⚠ need egui's emoji face");
        }
    }

    #[test]
    fn text_reads_on_every_surface_of_both_themes() {
        // WCAG-style contrast of the text on the panel and on the fields, in both themes.
        fn luminance(c: eframe::egui::Color32) -> f32 {
            let lin = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
        }
        let contrast = |a, b| {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for dark in [true, false] {
            let v = visuals(dark);
            let text = v.widgets.noninteractive.fg_stroke.color;
            assert!(contrast(text, v.panel_fill) >= 7.0, "text on the panel (dark {dark})");
            assert!(contrast(text, v.extreme_bg_color) >= 7.0, "text in a field (dark {dark})");
            assert!(contrast(v.weak_text_color.unwrap(), v.panel_fill) >= 4.5, "weak text (dark {dark})");
            assert_eq!(v.dark_mode, dark);
        }
    }
}
