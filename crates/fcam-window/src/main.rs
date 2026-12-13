//! FCam-Window: FCam's jobs as a tree beside SolidCraft, until the app has docked plugin panels
//! (RFC 0015). It talks to the running app over its control channel, as an agent's MCP bridge
//! does: every click is an ordinary FCam call (`fcam.job`) or the app's own edit form
//! (`ui.start` `plugin.edit`), so undo, the checks and the read-back stay exactly as in the app.
//!
//! `fcam-window [--port N] [--bahnen JOB/AUFSPANNUNG] [--programm JOB/AUFSPANNUNG]`: by default
//! the most recently started SolidCraft; `--bahnen` opens that setup's toolpath view at once,
//! `--programm` its G-code program. `fcam-window --icon DATEI.ico` writes the window's icon as a
//! Windows icon file and ends (for a desktop shortcut). `--lang CODE` (`en`, `de`, `auto`) shows the
//! window in that language for this start; otherwise the language chosen in the window, by default
//! "automatic" (SolidCraft's language, else the system's, else English).

#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod control;
mod i18n;
mod icon;
mod launch;
mod layout;
mod model;
mod palette;
mod program;
mod style;
mod version;
mod view;
mod view3d;
mod worker;

fn main() -> eframe::Result {
    if let Some(path) = setup_value("--icon", std::env::args().skip(1)) {
        if let Err(e) = icon::write_ico(std::path::Path::new(&path)) {
            eprintln!("{path}: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let choice = setup_value("--lang", std::env::args().skip(1)).unwrap_or_else(i18n::saved_choice);
    i18n::apply(&choice);
    let port = port_arg(std::env::args().skip(1));
    let paths = paths_arg(std::env::args().skip(1));
    let program = setup_arg("--programm", std::env::args().skip(1));
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(format!("FCam-Window {}", version::VERSION))
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([320.0, 240.0])
            .with_icon(std::sync::Arc::new(icon::window())),
        ..Default::default()
    };
    eframe::run_native(
        "FCam-Window",
        options,
        Box::new(move |cc| {
            style::install(&cc.egui_ctx);
            Ok(Box::new(app::FcamWindow::new(&cc.egui_ctx, port, paths, program, choice)))
        }),
    )
}

/// `--port N` or `--port=N` among the arguments.
fn port_arg(mut args: impl Iterator<Item = String>) -> Option<u16> {
    while let Some(a) = args.next() {
        if a == "--port" {
            return args.next().and_then(|p| p.parse().ok());
        }
        if let Some(p) = a.strip_prefix("--port=") {
            return p.parse().ok();
        }
    }
    None
}

/// `--bahnen JOB/AUFSPANNUNG`: the setup whose toolpaths the window shows from the start.
fn paths_arg(args: impl Iterator<Item = String>) -> Option<worker::PathsFor> {
    setup_arg("--bahnen", args)
}

/// `FLAG VALUE` or `FLAG=VALUE` among the arguments.
fn setup_value(flag: &str, mut args: impl Iterator<Item = String>) -> Option<String> {
    let with_value = format!("{flag}=");
    while let Some(a) = args.next() {
        if a == flag {
            return args.next();
        }
        if let Some(v) = a.strip_prefix(&with_value) {
            return Some(v.to_owned());
        }
    }
    None
}

/// `FLAG JOB/AUFSPANNUNG` or `FLAG=JOB/AUFSPANNUNG` among the arguments.
fn setup_arg(flag: &str, mut args: impl Iterator<Item = String>) -> Option<worker::PathsFor> {
    let with_value = format!("{flag}=");
    while let Some(a) = args.next() {
        let value = if a == flag { args.next() } else { a.strip_prefix(&with_value).map(str::to_owned) };
        if let Some(v) = value {
            let (job, setup) = v.split_once('/')?;
            return (!job.is_empty() && !setup.is_empty()).then(|| worker::PathsFor { job: job.to_owned(), setup: setup.to_owned() });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{paths_arg, port_arg, setup_arg};

    #[test]
    fn the_port_comes_from_the_arguments() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter();
        assert_eq!(port_arg(args(&["--port", "27882"])), Some(27882));
        assert_eq!(port_arg(args(&["--port=27879"])), Some(27879));
        assert_eq!(port_arg(args(&[])), None);
        assert_eq!(port_arg(args(&["--port", "x"])), None);
    }

    #[test]
    fn the_setup_to_show_comes_from_the_arguments() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter();
        let p = paths_arg(args(&["--port", "1", "--bahnen", "Platte/Aufspannung 1"])).unwrap();
        assert_eq!((p.job.as_str(), p.setup.as_str()), ("Platte", "Aufspannung 1"));
        assert!(paths_arg(args(&["--bahnen=Platte/Seite"])).is_some_and(|p| p.setup == "Seite"));
        assert!(paths_arg(args(&["--bahnen", "Platte"])).is_none(), "a setup is needed");
        assert!(paths_arg(args(&[])).is_none());
        let p = setup_arg("--programm", args(&["--bahnen", "A/B", "--programm", "Platte/Aufspannung 2"])).unwrap();
        assert_eq!((p.job.as_str(), p.setup.as_str()), ("Platte", "Aufspannung 2"));
    }
}
