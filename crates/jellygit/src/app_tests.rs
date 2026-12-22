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
/// than no window.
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

/// The strip's `+` brings up an empty tab — one, however often it is pressed —
/// whose welcome lists the recent repositories. One picked there opens in it;
/// one already open elsewhere is brought forward, and the empty tab goes.
#[gpui_kit::test]
fn a_new_tab_opens_a_recent_repository(cx: &mut TestAppContext) {
    let a = crate::testing::with_a_stash("new-tab-a");
    let b = crate::testing::with_a_stash("new-tab-b");
    let mut start = startup(
        None,
        Session {
            paths: vec![a.clone()],
            ..Session::default()
        },
    );
    start.recent = vec![b.clone(), a.clone()].into();
    let (window, app) = launch(cx, start);
    let current = |cx: &mut TestAppContext| cx.read(|cx| app.read(cx).current);
    let click = |id: gpui_kit::ElementId, cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx)
        })
        .unwrap();
        cx.run_until_parked();
    };

    click("new-tab".into(), cx);
    click("new-tab".into(), cx);
    assert_eq!(tabs(&app, cx).len(), 2, "one empty tab, not two");
    assert_eq!(current(cx), 1);
    assert_eq!(tabs(&app, cx)[1], ("New tab".to_owned(), false));

    click(("recent", 0usize).into(), cx);
    until(cx, "the picked repository opens in the new tab", |cx| {
        tabs(&app, cx).get(1).is_some_and(|(_, open)| *open)
    });
    assert_eq!(tabs(&app, cx).len(), 2);
    assert_eq!(current(cx), 1);

    click("new-tab".into(), cx);
    assert_eq!(tabs(&app, cx).len(), 3);
    click(("recent", 1usize).into(), cx);
    assert_eq!(tabs(&app, cx).len(), 2, "the empty tab goes");
    assert_eq!(current(cx), 0, "the tab that had it comes forward");
}
