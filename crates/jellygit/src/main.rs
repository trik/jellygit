//! jellygit — a fast, native git GUI.

mod app;
mod clone;
mod commit;
mod conflicts;
mod diff;
mod graph;
mod icons;
mod prefs;
mod style;
mod tokens;
mod welcome;
mod widgets;

// The layer under the UI, shared with the GPUI front end. Brought in at the
// root so the `crate::worker`-style paths it was written with still resolve.
use jg_app::{commands, hidden, owners, recent, search, session, settings, tree, watch, worker};

use std::path::PathBuf;

fn main() -> eframe::Result {
    // `jellygit [path]`, and nothing at all without one. The current
    // directory used to stand in for a missing argument, so that running it
    // from inside a repository just worked — but a window started from a
    // launcher or a dock inherits whatever directory that happened to be in,
    // and opening it is a repository nobody chose. With no argument the window
    // comes up on what was open last time, or on the welcome screen.
    let open: Option<PathBuf> = std::env::args_os().nth(1).map(PathBuf::from);

    // Where the window was last time, if anywhere.
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]);
    if let Some(w) = session::Session::load().window {
        viewport = viewport
            .with_position([w.x as f32, w.y as f32])
            .with_inner_size([w.width as f32, w.height as f32])
            .with_maximized(w.maximized);
    }

    eframe::run_native(
        "jellygit",
        eframe::NativeOptions {
            viewport: viewport
                .with_title("jellygit")
                .with_min_inner_size([720.0, 420.0])
                // The design's mark, rendered by build.rs. Without it the
                // title bar and taskbar show eframe's own placeholder.
                .with_icon(std::sync::Arc::new(
                    eframe::icon_data::from_png_bytes(include_bytes!(concat!(
                        env!("OUT_DIR"),
                        "/icon-256.png"
                    )))
                    .expect("build.rs writes a valid PNG"),
                )),
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(app::App::new(cc, open)))),
    )
}
