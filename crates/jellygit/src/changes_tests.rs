//! The Changes screen, driven in a headless window over a throwaway
//! repository: real clicks and typing, real git writes, and what `git` itself
//! says afterwards.

use std::path::Path;

// Named rather than globbed: see `testing`.
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use jg_app::changes::Side;

use crate::tab::Tab;
use crate::testing::{opened_at, run_git, until, with_changes};
use crate::work::{ListRow, WorkDiff};

/// Open the fixture on the Changes screen, with its status read.
fn on_changes(
    cx: &mut TestAppContext,
    name: &str,
) -> (WindowHandle<Root>, Entity<Tab>, std::path::PathBuf) {
    let dir = with_changes(name);
    let (window, _app, tab) = opened_at(cx, dir.clone());
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-changes", cx);
    })
    .unwrap();
    until(cx, "the working tree", |cx| {
        cx.read(|cx| tab.read(cx).work.status.is_some())
    });
    (window, tab, dir)
}

/// The row id of `path` on `side`, as the list draws it.
fn row_id(tab: &Entity<Tab>, side: Side, path: &str, cx: &mut TestAppContext) -> String {
    cx.read(|cx| {
        let work = &tab.read(cx).work;
        let entries = &work.status.as_ref().unwrap().entries;
        let e = (0..work.lists.len())
            .find_map(|i| match work.lists.row(i) {
                ListRow::File(s, e) if s == side && entries[e].path == path => Some(e),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{path} is not on the {side:?} side"));
        let key = match side {
            Side::Staged => "staged",
            Side::Unstaged => "unstaged",
        };
        format!("{key}-{e}")
    })
}

fn settled(tab: &Entity<Tab>, cx: &mut TestAppContext) {
    until(cx, "the write to land", |cx| {
        cx.read(|cx| !tab.read(cx).busy)
    });
}

fn staged_names(dir: &Path) -> String {
    run_git(dir, &["diff", "--cached", "--name-only"])
}

#[gpui_kit::test]
fn the_checkbox_stages_a_file(cx: &mut TestAppContext) {
    let (window, tab, dir) = on_changes(cx, "checkbox");
    let row = row_id(&tab, Side::Unstaged, "new.txt", cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(format!("{row}-box"), cx);
    })
    .unwrap();
    settled(&tab, cx);
    assert_eq!(staged_names(&dir).trim(), "new.txt");
    until(cx, "the list to say so", |cx| {
        cx.read(|cx| {
            tab.read(cx)
                .work
                .lists
                .staged_paths
                .iter()
                .any(|p| p == "new.txt")
        })
    });
}

/// A commit takes what is staged, with the message typed, and the box is
/// empty again afterwards.
#[gpui_kit::test]
fn committing_writes_the_commit_and_clears_the_box(cx: &mut TestAppContext) {
    let (window, tab, dir) = on_changes(cx, "commit");
    run_git(&dir, &["add", "new.txt"]);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("refresh-tree", cx);
    })
    .unwrap();
    until(cx, "new.txt staged", |cx| {
        cx.read(|cx| !tab.read(cx).work.lists.staged.is_empty())
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("summary", cx);
        window.input("Add the new file", cx);
    })
    .unwrap();
    assert!(
        cx.read(|cx| tab.read(cx).commit_blocked()).is_none(),
        "something staged and said"
    );
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("commit", cx);
    })
    .unwrap();
    settled(&tab, cx);

    assert_eq!(
        run_git(&dir, &["log", "-1", "--format=%s"]).trim(),
        "Add the new file"
    );
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.read(|cx| {
        let t = tab.read(cx);
        assert!(t.work.state.summary.is_empty(), "the box is cleared");
        assert_eq!(
            t.work.summary.as_ref().unwrap().read(cx).value().as_ref(),
            ""
        );
    });
}

/// Open `a.txt`'s diff, unstaged, and wait for its hunks.
fn show_a(window: WindowHandle<Root>, tab: &Entity<Tab>, cx: &mut TestAppContext) {
    let row = row_id(tab, Side::Unstaged, "a.txt", cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(row, cx);
    })
    .unwrap();
    until(cx, "a.txt's hunks", |cx| {
        cx.read(|cx| matches!(&tab.read(cx).work.diff, Some(WorkDiff::Hunks { files, .. }) if files.len() == 2))
    });
}

/// A hunk's button stages that hunk and leaves the other where it was.
#[gpui_kit::test]
fn a_hunk_is_staged_on_its_own(cx: &mut TestAppContext) {
    let (window, tab, dir) = on_changes(cx, "hunk");
    show_a(window, &tab, cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("hunk", 0usize), cx);
    })
    .unwrap();
    settled(&tab, cx);

    let staged = run_git(&dir, &["diff", "--cached"]);
    let unstaged = run_git(&dir, &["diff"]);
    assert!(
        staged.contains("+line three") && !staged.contains("twenty-seven"),
        "{staged}"
    );
    assert!(
        unstaged.contains("+line twenty-seven") && !unstaged.contains("line three"),
        "{unstaged}"
    );
}

/// A tick picks a line out of a hunk; the hunk's button then stages that
/// line and nothing else.
#[gpui_kit::test]
fn a_picked_line_is_staged_alone(cx: &mut TestAppContext) {
    let (window, tab, dir) = on_changes(cx, "line");
    show_a(window, &tab, cx);
    // The added line of the first hunk.
    let added = cx.read(|cx| {
        let patch = tab.read(cx).work.state.patch.clone().unwrap();
        patch.hunks[0]
            .lines
            .iter()
            .position(|l| l.kind == jg_git::PatchLineKind::Added)
            .unwrap()
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(format!("pick-0-{added}"), cx);
    })
    .unwrap();
    assert_eq!(cx.read(|cx| tab.read(cx).work.state.picked.len()), 1);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("hunk", 0usize), cx);
    })
    .unwrap();
    settled(&tab, cx);

    // The new line is staged; the old one it replaces is not removed yet.
    let staged = run_git(&dir, &["diff", "--cached"]);
    assert!(staged.contains("+line three"), "{staged}");
    assert!(!staged.contains("-line 3"), "{staged}");
}

/// Discard asks first, and only the answer throws the change away.
#[gpui_kit::test]
fn discard_asks_before_throwing_work_away(cx: &mut TestAppContext) {
    let (window, tab, dir) = on_changes(cx, "discard");
    show_a(window, &tab, cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("discard", cx);
    })
    .unwrap();
    assert!(cx.read(|cx| tab.read(cx).work.state.pending_discard.is_some()));
    assert!(
        run_git(&dir, &["diff"]).contains("line three"),
        "nothing gone yet"
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("discard-confirm", cx);
    })
    .unwrap();
    settled(&tab, cx);
    assert_eq!(run_git(&dir, &["diff", "--name-only"]).trim(), "");
}

/// The stash dialog puts the working tree aside, under the message given.
#[gpui_kit::test]
fn the_stash_dialog_stashes(cx: &mut TestAppContext) {
    let (window, tab, dir) = on_changes(cx, "stash");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("stash", cx);
        window.render_frame(cx);
        window.click("stash-message", cx);
        window.input("for later", cx);
        window.click("stash-confirm", cx);
    })
    .unwrap();
    settled(&tab, cx);
    assert!(run_git(&dir, &["stash", "list"]).contains("for later"));
    assert_eq!(run_git(&dir, &["diff", "--name-only"]).trim(), "");
}
