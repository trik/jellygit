//! The Conflicts screen, driven in a headless window over a repository
//! stopped mid-merge: real clicks, real git, and git's own account.

use std::path::Path;

// Named rather than globbed: see `testing`.
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};

use crate::tab::Tab;
use crate::testing::{opened_at, run_git, until, with_a_conflict};
use crate::work::View;

fn click(window: WindowHandle<Root>, id: &str, cx: &mut TestAppContext) {
    let id = gpui_kit::SharedString::from(id.to_owned());
    cx.update_window(window.into(), move |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
}

fn settled(tab: &Entity<Tab>, cx: &mut TestAppContext) {
    until(cx, "the write to land", |cx| {
        cx.read(|cx| !tab.read(cx).busy)
    });
}

fn unmerged(dir: &Path) -> String {
    run_git(dir, &["diff", "--name-only", "--diff-filter=U"])
}

/// Open the merge, which puts itself on the Conflicts screen, and the file.
fn conflicted(
    name: &str,
    cx: &mut TestAppContext,
) -> (WindowHandle<Root>, Entity<Tab>, std::path::PathBuf) {
    let dir = with_a_conflict(name);
    let (window, _app, tab) = opened_at(cx, dir.clone());
    until(cx, "the Conflicts screen", |cx| {
        cx.read(|cx| tab.read(cx).view == View::Conflicts)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("conflicted", 0usize), cx);
    })
    .unwrap();
    until(cx, "the file's markers", |cx| {
        cx.read(|cx| matches!(tab.read(cx).conflicts.file, Some(Some(_))))
    });
    (window, tab, dir)
}

/// Conflicts appearing put the screen up; taking a side writes and stages the
/// file; Continue finishes the merge and the screen goes away again.
#[gpui_kit::test]
fn a_side_is_taken_and_the_merge_continued(cx: &mut TestAppContext) {
    let (window, tab, dir) = conflicted("take", cx);
    click(window, "take-ours-0", cx);
    settled(&tab, cx);
    assert_eq!(unmerged(&dir).trim(), "");
    assert_eq!(
        std::fs::read_to_string(dir.join("a.txt")).unwrap().trim(),
        "ours"
    );

    click(window, "resume", cx);
    settled(&tab, cx);
    assert!(
        !dir.join(".git/MERGE_HEAD").exists(),
        "the merge is finished"
    );
    assert_eq!(
        run_git(&dir, &["rev-list", "--merges", "--count", "HEAD"]).trim(),
        "1"
    );
    until(cx, "the History screen", |cx| {
        cx.read(|cx| tab.read(cx).view == View::History)
    });
}

/// Abort puts the repository back as it was before the merge.
#[gpui_kit::test]
fn abort_puts_the_repository_back(cx: &mut TestAppContext) {
    let (window, tab, dir) = conflicted("abort", cx);
    click(window, "abort", cx);
    settled(&tab, cx);
    assert!(!dir.join(".git/MERGE_HEAD").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("a.txt")).unwrap().trim(),
        "ours"
    );
    assert_eq!(unmerged(&dir).trim(), "");
}

/// The inline view answers the conflict it is on.
#[gpui_kit::test]
fn the_inline_view_takes_the_conflict_it_is_on(cx: &mut TestAppContext) {
    let (window, tab, dir) = conflicted("inline", cx);
    click(window, "view-Inline", cx);
    click(window, "inline-theirs", cx);
    settled(&tab, cx);
    assert_eq!(
        std::fs::read_to_string(dir.join("a.txt")).unwrap().trim(),
        "theirs"
    );
    assert_eq!(unmerged(&dir).trim(), "");
}
