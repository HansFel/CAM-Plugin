//! Where the job list sits: docked at the left or right edge beside the toolpath view, as a
//! window of its own over it (movable, resizable, folded up with its title bar), or hidden. The
//! toolpath view always takes the middle. The choice is kept in the window's settings file.

use crate::t;
use eframe::egui;

/// Where the job list is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Left,
    Right,
    Floating,
}

impl Place {
    pub const ALL: [Place; 3] = [Place::Left, Place::Right, Place::Floating];

    /// The word kept in the settings file.
    pub fn key(self) -> &'static str {
        match self {
            Place::Left => "left",
            Place::Right => "right",
            Place::Floating => "floating",
        }
    }

    /// The place a saved word names; left for anything else.
    pub fn from_key(key: &str) -> Place {
        Place::ALL.into_iter().find(|p| p.key() == key).unwrap_or(Place::Left)
    }

    pub fn label(self) -> &'static str {
        match self {
            Place::Left => t!("docked left"),
            Place::Right => t!("docked right"),
            Place::Floating => t!("own window"),
        }
    }
}

/// The job list's place and whether it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListLayout {
    pub place: Place,
    pub shown: bool,
}

const PLACE_KEY: &str = "list_place";
const SHOWN_KEY: &str = "list_shown";

impl ListLayout {
    /// The layout kept in the settings file, else the list docked left and shown.
    pub fn saved() -> ListLayout {
        Self::from_saved(crate::i18n::saved_setting(PLACE_KEY).as_deref(), crate::i18n::saved_setting(SHOWN_KEY).as_deref())
    }

    fn from_saved(place: Option<&str>, shown: Option<&str>) -> ListLayout {
        ListLayout { place: place.map_or(Place::Left, Place::from_key), shown: shown != Some("no") }
    }

    /// Keeps the layout for the next start.
    pub fn save(self) -> Result<(), String> {
        crate::i18n::save_setting(PLACE_KEY, self.place.key())?;
        crate::i18n::save_setting(SHOWN_KEY, if self.shown { "yes" } else { "no" })
    }

    /// The toolbar's controls: a toggle that shows or hides the list, and where it sits. Whether
    /// something changed.
    pub fn controls(&mut self, ui: &mut egui::Ui) -> bool {
        let before = *self;
        if ui.selectable_label(self.shown, t!("☰ Jobs")).on_hover_text(t!("show or hide the job list")).clicked() {
            self.shown = !self.shown;
        }
        egui::ComboBox::from_id_salt("liste_ort")
            .selected_text(self.place.label())
            .show_ui(ui, |ui| {
                for place in Place::ALL {
                    if ui.selectable_label(self.place == place, place.label()).clicked() {
                        self.place = place;
                        self.shown = true;
                    }
                }
            })
            .response
            .on_hover_text(t!("where the job list sits: beside the toolpaths, or as a window over them that can be moved and folded up"));
        *self != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_layout_is_read_back_and_defaults_to_docked_left_and_shown() {
        assert_eq!(ListLayout::from_saved(None, None), ListLayout { place: Place::Left, shown: true });
        for place in Place::ALL {
            assert_eq!(Place::from_key(place.key()), place);
        }
        assert_eq!(ListLayout::from_saved(Some("floating"), Some("no")), ListLayout { place: Place::Floating, shown: false });
        assert_eq!(ListLayout::from_saved(Some("somewhere"), Some("yes")), ListLayout { place: Place::Left, shown: true });
    }
}
