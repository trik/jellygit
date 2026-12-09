//! Fetch, pull and push, driven in a headless window against a bare
//! repository standing in for the server: real clicks, real git, and git's
//! own account of what happened.

use std::path::Path;

// Named rather than globbed: see `testing`.
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};

use crate::tab::Tab;
use crate::testing::{commit_file, opened_at, pushed_elsewhere, run_git, until, with_remote};

fn click(window: WindowHandle<Root>, id: &'static str, cx: &mut TestAppContext) {
    cx.update_window(window.into(), |_, window, cx| {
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

fn head(dir: &Path) -> String {
    run_git(dir, &["rev-parse", "HEAD"]).trim().to_owned()
}

fn subjects(dir: &Path) -> Vec<String> {
    run_git(dir, &["log", "--format=%s"])
        .lines()
        .map(str::to_owned)
        .collect()
}

#[gpui_kit::test]
fn push_sends_the_branch_to_the_remote(cx: &mut TestAppContext) {
    let (clone, server) = with_remote("push");
    commit_file(&clone, "c.txt", "mine");
    let (window, _app, tab) = opened_at(cx, clone.clone());

    click(window, "push-main", cx);
    settled(&tab, cx);

    assert_eq!(
        run_git(&server, &["rev-parse", "main"]).trim(),
        head(&clone)
    );
}

/// A pull that finds both sides moved asks; Rebase leaves the history in one
/// line with both commits on it.
#[gpui_kit::test]
fn a_diverged_pull_asks_and_rebases_when_told(cx: &mut TestAppContext) {
    let (clone, server) = with_remote("diverged");
    commit_file(&clone, "c.txt", "mine");
    pushed_elsewhere(&server, "theirs");
    let (window, _app, tab) = opened_at(cx, clone.clone());

    click(window, "pull", cx);
    until(cx, "the question", |cx| {
        cx.read(|cx| tab.read(cx).remote.diverged.is_some())
    });
    settled(&tab, cx);
    let summary = cx.read(|cx| tab.read(cx).remote.diverged.as_ref().unwrap().summary());
    assert_eq!(
        summary,
        "main has 1 commit that origin/main does not, and is missing 1 commit from it."
    );
    assert_eq!(subjects(&clone), ["mine", "first"], "nothing changed yet");

    click(window, "diverged-rebase", cx);
    settled(&tab, cx);
    assert_eq!(subjects(&clone), ["mine", "theirs", "first"]);
    assert_eq!(
        run_git(&clone, &["rev-list", "--merges", "HEAD"]).trim(),
        ""
    );
}

/// With the setting off, a diverged pull rebases without asking — once the
/// pull has landed, which is when a second write can go out.
#[gpui_kit::test]
fn a_pull_that_is_not_to_ask_rebases_on_its_own(cx: &mut TestAppContext) {
    let (clone, server) = with_remote("no-ask");
    commit_file(&clone, "c.txt", "mine");
    pushed_elsewhere(&server, "theirs");
    let (window, _app, tab) = opened_at(cx, clone.clone());
    cx.update(|cx| tab.update(cx, |t, _| t.remote.pull_asks = false));

    click(window, "pull", cx);
    until(cx, "the rebase", |cx| {
        cx.read(|cx| !tab.read(cx).busy) && subjects(&clone) == ["mine", "theirs", "first"]
    });
    assert!(
        cx.read(|cx| tab.read(cx).remote.diverged.is_none()),
        "nothing was asked"
    );
}

/// A push the remote refuses asks before forcing; Force push replaces what
/// the remote's branch held.
#[gpui_kit::test]
fn a_rejected_push_offers_to_force(cx: &mut TestAppContext) {
    let (clone, server) = with_remote("rejected");
    commit_file(&clone, "c.txt", "mine");
    pushed_elsewhere(&server, "theirs");
    // Fetched, so the lease knows what it is replacing.
    run_git(&clone, &["fetch", "-q"]);
    let (window, _app, tab) = opened_at(cx, clone.clone());

    click(window, "push-main", cx);
    until(cx, "the question", |cx| {
        cx.read(|cx| tab.read(cx).remote.rejected.is_some())
    });
    settled(&tab, cx);
    assert_ne!(
        run_git(&server, &["rev-parse", "main"]).trim(),
        head(&clone)
    );

    click(window, "rejected-force", cx);
    settled(&tab, cx);
    assert_eq!(
        run_git(&server, &["rev-parse", "main"]).trim(),
        head(&clone)
    );
}
