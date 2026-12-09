//! The commit, ref, remote and stash actions, driven in a headless window
//! over throwaway repositories: real clicks and typing, real git, and git's
//! own account of what happened.

use std::path::Path;

// Named rather than globbed: see `testing`.
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};

use crate::tab::Tab;
use crate::testing::{commit_file, opened_at, run_git, until, with_a_stash, with_remote};

fn settled(tab: &Entity<Tab>, cx: &mut TestAppContext) {
    until(cx, "the write to land", |cx| {
        cx.read(|cx| !tab.read(cx).busy)
    });
}

/// Select history row `row`, so the commit pane shows its buttons.
fn select(window: WindowHandle<Root>, row: usize, cx: &mut TestAppContext) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("commit", row), cx);
    })
    .unwrap();
}

fn click(window: WindowHandle<Root>, id: &str, cx: &mut TestAppContext) {
    let id = id.to_owned();
    cx.update_window(window.into(), move |_, window, cx| {
        window.render_frame(cx);
        window.click(gpui_kit::SharedString::from(id), cx);
    })
    .unwrap();
}

fn type_into(window: WindowHandle<Root>, field: &str, text: &str, cx: &mut TestAppContext) {
    click(window, field, cx);
    let text = text.to_owned();
    cx.update_window(window.into(), move |_, window, cx| window.input(&text, cx))
        .unwrap();
}

fn press(window: WindowHandle<Root>, key: &'static str, cx: &mut TestAppContext) {
    cx.update_window(window.into(), move |_, window, cx| {
        window.render_frame(cx);
        window.press(key, cx);
    })
    .unwrap();
}

fn branches(dir: &Path) -> String {
    run_git(dir, &["branch", "--format=%(refname:short)"])
}

/// A branch from the commit pane, named by typing and Enter — and Enter on
/// an empty name makes nothing, as the button would not.
#[gpui_kit::test]
fn a_new_branch_is_made_from_a_commit(cx: &mut TestAppContext) {
    let (clone, _) = with_remote("branch");
    let (window, _app, tab) = opened_at(cx, clone.clone());
    select(window, 0, cx);
    click(window, "act-Branch", cx);
    click(window, "branch-name", cx);
    press(window, "enter", cx);
    assert!(
        cx.read(|cx| tab.read(cx).acts.naming.is_some()),
        "still asking"
    );
    assert_eq!(branches(&clone).trim(), "main");

    type_into(window, "branch-name", "feature", cx);
    press(window, "enter", cx);
    settled(&tab, cx);
    assert!(
        branches(&clone).lines().any(|b| b == "feature"),
        "{}",
        branches(&clone)
    );
    assert!(cx.read(|cx| tab.read(cx).acts.naming.is_none()));
}

#[gpui_kit::test]
fn a_tag_names_a_commit(cx: &mut TestAppContext) {
    let (clone, _) = with_remote("tag");
    let (window, _app, tab) = opened_at(cx, clone.clone());
    select(window, 0, cx);
    click(window, "act-Tag", cx);
    type_into(window, "tag-name", "v1.0", cx);
    click(window, "tag-create", cx);
    settled(&tab, cx);
    assert_eq!(run_git(&clone, &["tag"]).trim(), "v1.0");
}

/// Reset with Discard moves the branch back and throws the changes away.
#[gpui_kit::test]
fn a_hard_reset_moves_the_branch_back(cx: &mut TestAppContext) {
    let (clone, _) = with_remote("reset");
    let first = run_git(&clone, &["rev-parse", "HEAD"]).trim().to_owned();
    commit_file(&clone, "c.txt", "second");
    let (window, _app, tab) = opened_at(cx, clone.clone());
    select(window, 1, cx);
    click(window, "act-Reset", cx);
    click(window, "reset-hard", cx);
    settled(&tab, cx);
    assert_eq!(run_git(&clone, &["rev-parse", "HEAD"]).trim(), first);
    assert!(!clone.join("c.txt").exists(), "discarded");
}

/// Edit message on HEAD writes the new summary and leaves the tree alone.
#[gpui_kit::test]
fn the_last_commit_is_given_a_new_message(cx: &mut TestAppContext) {
    let (clone, _) = with_remote("reword");
    let (window, _app, tab) = opened_at(cx, clone.clone());
    select(window, 0, cx);
    click(window, "act-Reword", cx);
    click(window, "reword-summary", cx);
    press(window, "secondary-a", cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.input("a better first", cx)
    })
    .unwrap();
    click(window, "reword-save", cx);
    settled(&tab, cx);
    assert_eq!(
        run_git(&clone, &["log", "-1", "--format=%s"]).trim(),
        "a better first"
    );
    assert_eq!(run_git(&clone, &["status", "--porcelain"]).trim(), "");
}

#[gpui_kit::test]
fn a_remote_is_added_from_the_sidebar(cx: &mut TestAppContext) {
    let (clone, server) = with_remote("add-remote");
    let (window, _app, tab) = opened_at(cx, clone.clone());
    click(window, "add-remote", cx);
    type_into(window, "remote-name", "mirror", cx);
    type_into(window, "remote-url", server.to_str().unwrap(), cx);
    click(window, "remote-confirm", cx);
    settled(&tab, cx);
    assert!(run_git(&clone, &["remote"]).lines().any(|r| r == "mirror"));
}

/// Pop in a stash's header puts the work back and the stash goes.
#[gpui_kit::test]
fn a_stash_is_popped_from_its_header(cx: &mut TestAppContext) {
    let dir = with_a_stash("pop");
    let (window, _app, tab) = opened_at(cx, dir.clone());
    until(cx, "the stash list", |cx| {
        cx.read(|cx| !tab.read(cx).stashes.is_empty())
    });
    click(window, "stash-0", cx);
    click(window, "stash-pop", cx);
    settled(&tab, cx);
    assert_eq!(run_git(&dir, &["stash", "list"]).trim(), "");
    assert!(
        std::fs::read_to_string(dir.join("a.txt"))
            .unwrap()
            .contains("three")
    );
}

#[gpui_kit::test]
fn copy_hash_puts_the_whole_id_on_the_clipboard(cx: &mut TestAppContext) {
    let (clone, _) = with_remote("copy");
    let (window, _app, _tab) = opened_at(cx, clone.clone());
    select(window, 0, cx);
    click(window, "act-CopyHash", cx);
    let copied = cx
        .read_from_clipboard()
        .and_then(|c| c.text())
        .unwrap_or_default();
    assert_eq!(copied, run_git(&clone, &["rev-parse", "HEAD"]).trim());
}

/// Escape puts a dialog away: one with a text box in focus, and one with
/// nothing to type into.
#[gpui_kit::test]
fn escape_closes_a_dialog(cx: &mut TestAppContext) {
    let (clone, _) = with_remote("escape");
    let (window, _app, tab) = opened_at(cx, clone.clone());
    select(window, 0, cx);

    click(window, "act-Tag", cx);
    click(window, "tag-name", cx);
    press(window, "escape", cx);
    assert!(cx.read(|cx| tab.read(cx).acts.tagging.is_none()));

    click(window, "act-Reset", cx);
    assert!(cx.read(|cx| tab.read(cx).acts.resetting.is_some()));
    press(window, "escape", cx);
    assert!(cx.read(|cx| tab.read(cx).acts.resetting.is_none()));
}

/// The stash dialog opens with the cursor in its box, and Enter stashes.
#[gpui_kit::test]
fn a_stash_is_made_from_the_keyboard(cx: &mut TestAppContext) {
    let dir = crate::testing::with_changes("stash-keys");
    let (window, _app, tab) = opened_at(cx, dir.clone());
    click(window, "new-stash", cx);
    cx.update_window(window.into(), |_, window, cx| window.input("kept", cx))
        .unwrap();
    press(window, "enter", cx);
    settled(&tab, cx);
    assert!(run_git(&dir, &["stash", "list"]).contains("kept"));
}
