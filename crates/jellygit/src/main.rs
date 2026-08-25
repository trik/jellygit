//! jellygit — a fast, native git GUI.

mod app;
mod clone;
mod commands;
mod commit;
mod conflicts;
mod diff;
mod fill;
mod graph;
mod icons;
mod prefs;
mod recent;
mod search;
mod session;
mod settings;
mod style;
mod tokens;
mod watch;
mod widgets;
mod worker;

use std::path::PathBuf;

fn main() -> eframe::Result {
    // `jellygit [path]`, defaulting to the current directory so that running it
    // from inside a repository just works.
    let open: Option<PathBuf> = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok());

    eframe::run_native(
        "jellygit",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("jellygit")
                .with_inner_size([1280.0, 800.0])
                .with_min_inner_size([720.0, 420.0]),
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(app::App::new(cc, open)))),
    )
}
