//! FCam-Fenster: FCam's jobs as a tree beside SolidCraft, until the app has docked plugin panels
//! (RFC 0015). It talks to the running app over its control channel, as an agent's MCP bridge
//! does: every click is an ordinary FCam call (`fcam.job`) or the app's own edit form
//! (`ui.start` `plugin.edit`), so undo, the checks and the read-back stay exactly as in the app.
//!
//! `fcam-fenster [--port N]`: by default the most recently started SolidCraft.

#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod control;
mod model;
mod worker;

fn main() -> eframe::Result {
    let port = port_arg(std::env::args().skip(1));
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("FCam-Fenster")
            .with_inner_size([480.0, 720.0])
            .with_min_inner_size([320.0, 240.0]),
        ..Default::default()
    };
    eframe::run_native("FCam-Fenster", options, Box::new(move |cc| Ok(Box::new(app::FcamWindow::new(&cc.egui_ctx, port)))))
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

#[cfg(test)]
mod tests {
    use super::port_arg;

    #[test]
    fn the_port_comes_from_the_arguments() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter();
        assert_eq!(port_arg(args(&["--port", "27882"])), Some(27882));
        assert_eq!(port_arg(args(&["--port=27879"])), Some(27879));
        assert_eq!(port_arg(args(&[])), None);
        assert_eq!(port_arg(args(&["--port", "x"])), None);
    }
}
