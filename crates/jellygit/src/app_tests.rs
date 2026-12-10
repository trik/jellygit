//! The window's tabs, driven in a headless window: real clicks on the tab
//! strip, and real repositories opened by real workers.

// Named rather than globbed: a glob brings in gpui-kit's own `test`, which
// `#[gpui_kit::test]`'s `#[test]` then resolves to, and expands forever.
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use jg_app::session::Session;

use super::JellyApp;
use crate::tab::State;
use crate::testing::{launch, repo, startup, until};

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

/// A tab's `×` closes it; closing the last one leaves an empty tab rather
/// than no window. (The strip's `+` asks for a folder, as Ctrl+T does: a
/// dialog of the system's, which a headless window cannot answer.)
#[gpui_kit::test]
fn the_tab_strip_closes_tabs(cx: &mut TestAppContext) {
    let session = Session {
        paths: vec![
            crate::testing::with_a_stash("strip-a"),
            crate::testing::with_a_stash("strip-b"),
        ],
        current: 1,
        ..Session::default()
    };
    let (window, app) = launch(cx, startup(None, session));
    let current = |cx: &mut TestAppContext| cx.read(|cx| app.read(cx).current);
    assert_eq!(tabs(&app, cx).len(), 2);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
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
