//! The history screen, driven in a headless window over jellygit's own
//! repository: real clicks on rows, real keys, real diffs from the worker.

// Named rather than globbed: see `testing`.
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use jg_git::{RefKind, Scope};

use crate::tab::{Shown, State, Tab};
use crate::testing::{opened, until};

fn selected(tab: &Entity<Tab>, cx: &mut TestAppContext) -> Option<usize> {
    cx.read(|cx| tab.read(cx).selected)
}

/// Clicking a commit opens it: its files arrive, and the first one's diff
/// with them, without a second click.
#[gpui_kit::test]
fn clicking_a_commit_shows_its_files_and_the_first_diff(cx: &mut TestAppContext) {
    let (window, _app, tab) = opened(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("commit", 2usize), cx);
    })
    .unwrap();
    assert_eq!(selected(&tab, cx), Some(2));

    until(cx, "the first file's diff", |cx| {
        cx.read(|cx| {
            let d = &tab.read(cx).detail;
            d.changes.as_ref().is_some_and(|c| !c.is_empty()) && d.diff.is_some()
        })
    });
    cx.read(|cx| {
        let d = &tab.read(cx).detail;
        let first = &d.changes.as_ref().unwrap()[0].path;
        assert_eq!(
            d.file.as_ref(),
            Some(first),
            "the first file is the one shown"
        );
        assert!(
            matches!(d.diff, Some(Shown::Diff(_) | Shown::Binary | Shown::Empty)),
            "a diff, not a note that it is still being read"
        );
    });
}

/// With the list focused, the arrow keys move the selection a row at a time
/// and stop at the top.
#[gpui_kit::test]
fn the_arrow_keys_move_the_selection(cx: &mut TestAppContext) {
    let (window, _app, tab) = opened(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("commit", 1usize), cx);
        window.press("down", cx);
        window.press("down", cx);
    })
    .unwrap();
    assert_eq!(selected(&tab, cx), Some(3));

    cx.update_window(window.into(), |_, window, cx| {
        for _ in 0..5 {
            window.press("up", cx);
        }
    })
    .unwrap();
    assert_eq!(selected(&tab, cx), Some(0), "and not past the first row");
}

/// Typing in the search marks every commit that matches and goes to the
/// first; Enter goes on to the next.
#[gpui_kit::test]
fn the_search_goes_through_its_matches(cx: &mut TestAppContext) {
    let (window, _app, tab) = opened(cx);
    // Every commit's text, so the search judges all of them.
    until(cx, "every commit's text", |cx| {
        cx.read(|cx| {
            tab.read(cx)
                .loaded()
                .is_some_and(|l| l.commits.iter().all(|c| c.details.is_some()))
        })
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("search", cx);
        window.input("sidebar", cx);
    })
    .unwrap();

    let (hits, first) = cx.read(|cx| {
        let t = tab.read(cx);
        (t.search.hits(), t.search.current())
    });
    assert!(
        hits >= 2,
        "jellygit has several sidebar commits, found {hits}"
    );
    assert_eq!(selected(&tab, cx), first, "typing goes to the first match");

    cx.update_window(window.into(), |_, window, cx| window.press("enter", cx))
        .unwrap();
    let second = cx.read(|cx| tab.read(cx).search.current());
    assert_ne!(second, first);
    assert_eq!(selected(&tab, cx), second, "Enter goes to the next");
}

/// The Local scope reads the history again from the local branches alone.
#[gpui_kit::test]
fn the_scope_reads_the_history_again(cx: &mut TestAppContext) {
    let (window, _app, tab) = opened(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("scope-Local", cx);
    })
    .unwrap();
    assert_eq!(cx.read(|cx| tab.read(cx).scope), Scope::Local);
    until(cx, "the local history", |cx| {
        cx.read(|cx| matches!(tab.read(cx).state, State::Open(_)))
    });
}

/// A branch in the sidebar goes to the commit it points at.
#[gpui_kit::test]
fn a_branch_in_the_sidebar_goes_to_its_commit(cx: &mut TestAppContext) {
    let (window, _app, tab) = opened(cx);
    let (name, target) = cx.read(|cx| {
        let l = tab.read(cx).loaded().unwrap();
        let main = l
            .refs
            .iter()
            .find(|r| r.kind == RefKind::LocalBranch && r.name == "main")
            .expect("jellygit has a main branch");
        (main.name.clone(), main.target)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(format!("ref-branches-{name}"), cx);
    })
    .unwrap();
    let id = cx.read(|cx| {
        let t = tab.read(cx);
        t.selected
            .and_then(|i| t.loaded()?.commits.get(i))
            .map(|c| c.id)
    });
    assert_eq!(id, Some(target));
}
