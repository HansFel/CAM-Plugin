//! Which FCam-Fenster this is and whether the installed FCam plugin fits it.
//!
//! The window and the plugin are built from one workspace, so they share their version: this
//! window fits the FCam plugin of the same major and minor version (`0.36.x`). A patch release
//! changes neither the entries nor their data.

/// This window's version, and so the FCam plugin version it was built with.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How well the installed plugin fits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Not known yet (not connected, or no call answered yet).
    Unknown,
    Fits,
    /// The plugin is older than the window: install the plugin that goes with it.
    PluginOlder,
    /// The plugin is newer: build or start the window that goes with it.
    PluginNewer,
}

/// The major and minor number of a version such as `0.36.0`.
fn major_minor(version: &str) -> Option<(u64, u64)> {
    let mut parts = version.trim().split(['.', '-', '+']);
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// How `installed` fits this window.
pub fn fit(installed: Option<&str>) -> Fit {
    let (Some(have), Some(want)) = (installed.and_then(major_minor), major_minor(VERSION)) else { return Fit::Unknown };
    match have.cmp(&want) {
        std::cmp::Ordering::Equal => Fit::Fits,
        std::cmp::Ordering::Less => Fit::PluginOlder,
        std::cmp::Ordering::Greater => Fit::PluginNewer,
    }
}

/// The line the window shows: its version, the plugin it fits, the installed one and what to do.
pub fn line(installed: Option<&str>) -> String {
    let own = format!("FCam-Fenster {VERSION} · passt zu FCam-Plugin {VERSION}");
    match (installed, fit(installed)) {
        (None, _) | (_, Fit::Unknown) => own,
        (Some(v), Fit::Fits) => format!("{own} · installiert: FCam {v} ✔"),
        (Some(v), Fit::PluginOlder) => {
            format!("{own} · ⚠ installiert ist FCam {v}: in SolidCraft fcam-{VERSION}.zip installieren")
        }
        (Some(v), Fit::PluginNewer) => {
            format!("{own} · ⚠ installiert ist FCam {v}: das FCam-Fenster dazu bauen (cargo build --release -p fcam-fenster)")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_major_and_minor_version_fits() {
        let (major, minor) = major_minor(VERSION).unwrap();
        assert_eq!(fit(Some(VERSION)), Fit::Fits);
        assert_eq!(fit(Some(&format!("{major}.{minor}.9"))), Fit::Fits, "a patch release fits");
        assert_eq!(fit(Some(&format!("{major}.{}.0", minor + 1))), Fit::PluginNewer);
        assert_eq!(fit(Some("0.1.0")), Fit::PluginOlder);
        assert_eq!(fit(None), Fit::Unknown);
        assert_eq!(fit(Some("kaputt")), Fit::Unknown);
    }

    #[test]
    fn the_line_names_both_versions_and_what_to_do() {
        assert_eq!(line(None), format!("FCam-Fenster {VERSION} · passt zu FCam-Plugin {VERSION}"));
        assert!(line(Some(VERSION)).ends_with('✔'));
        let old = line(Some("0.1.0"));
        assert!(old.contains("installiert ist FCam 0.1.0") && old.contains(&format!("fcam-{VERSION}.zip")), "{old}");
        assert!(line(Some("99.0.0")).contains("cargo build"));
    }
}
