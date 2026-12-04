//! The window's tabs, driven in a headless window: real clicks on the tab
//! strip, and real repositories opened by real workers.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// Named rather than globbed: a glob brings in gpui-kit's own `test`, which
// `#[gpui_kit::test]`'s `#[test]` then resolves to, and expands forever.
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowHandle,
    WindowOptions, px, size,
};
use jg_app::recent::Recent;
use jg_app::session::Session;
use jg_app::settings::{Settings, Theme};

use super::{JellyApp, Startup};
use crate::tab::State;

/// jellygit's own repository: always there, and with history to read.
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A start that reads nothing from the user's files and writes nothing back.
fn startup(open: Option<PathBuf>, session: Session) -> Startup {
    Startup {
        open,
        session,
        settings: Settings::default(),
        recent: Recent::default(),
        saves: false,
    }
}

fn launch(cx: &mut TestAppContext, startup: Startup) -> (WindowHandle<Root>, Entity<JellyApp>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::apply(Theme::Dark, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1200.), px(800.)),
            })),
            ..Default::default()
        };
        let (window, app) = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| JellyApp::new(startup, window, cx))
        })
        .expect("open the window");
        (window.downcast::<Root>().expect("gpui-kit's root"), app)
    })
}

/// Wait, in real time, until `done` — for a worker, which is a real thread
/// doing real git work. `wait_for` cannot: it runs on the test's own clock,
/// which races through thirty seconds without the thread getting any of them.
fn until(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    // The worker's wake-ups arrive from outside the test executor.
    cx.executor().allow_parking();
    let started = Instant::now();
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "waited 30s for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Each tab's path's folder name, and whether it has its repository open.
fn tabs(app: &Entity<JellyApp>, cx: &mut TestAppContext) -> Vec<(String, bool)> {
    cx.read(|cx| {
        app.read(cx)
            .tabs
            .iter()
            .map(|t| {
                let t = t.read(cx);
                (t.title().to_string(), matches!(t.state, State::Open(_)))
            })
            .collect()
    })
}

/// git finds a repository by walking up, and the tab takes the root it found:
/// it is named after the repository, not after the folder that was picked.
#[gpui_kit::test]
fn a_folder_inside_a_repository_opens_the_repository(cx: &mut TestAppContext) {
    let (_window, app) = launch(
        cx,
        startup(Some(repo().join("crates/jg-git")), Session::default()),
    );

    until(cx, "the repository opens", |cx| {
        cx.read(|cx| {
            let app = app.read(cx);
            matches!(app.tabs[app.current].read(cx).state, State::Open(_))
        })
    });

    assert_eq!(tabs(&app, cx), vec![("jellygit".to_owned(), true)]);
}

/// Opening, from a folder inside it, a repository another tab already has
/// leaves one tab on it, not two workers with two ideas of its status.
#[gpui_kit::test]
fn a_repository_already_open_is_not_opened_twice(cx: &mut TestAppContext) {
    let session = Session {
        paths: vec![repo()],
        ..Default::default()
    };
    let (window, app) = launch(cx, startup(None, session));
    cx.update_window(window.into(), |_, _, cx| {
        app.update(cx, |app, cx| app.open(repo().join("crates/jg-app"), cx));
    })
    .unwrap();
    assert_eq!(
        tabs(&app, cx).len(),
        2,
        "a second tab, until it finds its root"
    );

    until(cx, "the second tab finds it is the first", |cx| {
        tabs(&app, cx).iter().filter(|(_, open)| *open).count() == 1 && tabs(&app, cx).len() == 1
    });
    assert_eq!(tabs(&app, cx), vec![("jellygit".to_owned(), true)]);
}

/// The strip's `+` adds an empty tab in front; a tab's `×` closes it; closing
/// the last one leaves an empty tab rather than no window.
#[gpui_kit::test]
fn the_tab_strip_adds_and_closes_tabs(cx: &mut TestAppContext) {
    let (window, app) = launch(cx, startup(None, Session::default()));
    let current = |cx: &mut TestAppContext| cx.read(|cx| app.read(cx).current);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("new-tab", cx);
    })
    .unwrap();
    assert_eq!(tabs(&app, cx).len(), 2);
    assert_eq!(current(cx), 1, "the new tab comes to the front");

    cx.update_window(window.into(), |_, window, cx| {
        window.click(("close", 1usize), cx)
    })
    .unwrap();
    assert_eq!(tabs(&app, cx).len(), 1);
    assert_eq!(current(cx), 0);

    cx.update_window(window.into(), |_, window, cx| {
        window.click(("close", 0usize), cx)
    })
    .unwrap();
    assert_eq!(tabs(&app, cx), vec![("New tab".to_owned(), false)]);
    cx.read(|cx| {
        let app = app.read(cx);
        assert!(matches!(app.tabs[0].read(cx).state, State::Empty));
    });
}
