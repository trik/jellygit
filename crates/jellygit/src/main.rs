//! jellygit, drawn with GPUI. Everything under the UI — the worker that does
//! the git work, settings, the session — is `jg-app`'s.
//!
//! `jellygit [path]`

/// A shortcut on the platform's own modifier: Cmd on macOS, Ctrl elsewhere.
/// gpui's "secondary-" says the same, but `KeyBinding::new` parses without
/// knowing the OS and turns it down.
macro_rules! primary {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

mod actions;
mod app;
mod assets;
mod changes;
mod clone;
mod conflicts;
mod detail;
mod history;
mod icon;
mod palette;
mod patch;
mod prefs;
mod remote;
mod screen;
#[cfg(test)]
mod screens_tests;
mod sidebar;
mod tab;
#[cfg(test)]
mod testing;
mod theme;
mod ui;
mod work;

use std::path::PathBuf;

use gpui_kit::*;

fn main() {
    // A path opens that repository; with none, the window
    // comes back with what was open last time.
    let open: Option<PathBuf> = std::env::args_os().nth(1).map(PathBuf::from);
    let startup = app::Startup::from_disk(open);

    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            history::bind_keys(cx);
            palette::bind_keys(cx);
            crate::ui::bind_keys(cx);
            changes::bind_keys(cx);
            app::bind_keys(cx);
            theme::load_fonts(cx);
            #[cfg(target_os = "macos")]
            icon::show_in_dock();
            theme::apply(startup.settings.theme, cx);

            // One window, and the app is that window.
            cx.on_window_closed(|cx, _| cx.quit()).detach();

            let options = WindowOptions {
                window_bounds: Some(app::window_bounds(startup.session.window, cx)),
                titlebar: Some(TitlebarOptions {
                    title: Some("jellygit".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(720.), px(420.))),
                app_id: Some(icon::APP_ID.to_owned()),
                icon: icon::pixels(),
                ..Default::default()
            };
            // Opened on a later turn of the loop. Without it there is no app,
            // so a window that cannot be opened says why and ends the run.
            let opening = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| app::JellyApp::new(startup, window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(e) = opening.await {
                    eprintln!("jellygit: could not open the window: {e:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}
