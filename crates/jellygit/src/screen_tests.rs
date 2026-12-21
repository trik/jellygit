//! The history screen, driven in a headless window over jellygit's own
//! repository: real clicks on rows, real keys, real diffs from the worker.

// Named rather than globbed: see `testing`.
use gpui_kit::test::TestEventExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use jg_app::settings::Section;
use jg_git::{RefKind, Scope};

use crate::tab::{Shown, State, Tab};
use crate::testing::{opened, opened_at, until, with_a_stash};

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

/// The eye beside a branch keeps it out of the history: the set the worker
/// walks with changes, and the history is read again.
#[gpui_kit::test]
fn the_eye_beside_a_branch_hides_it(cx: &mut TestAppContext) {
    let (window, _app, tab) = opened(cx);
    // Whichever branch is not checked out: that one has no eye.
    let other = cx.read(|cx| {
        let l = tab.read(cx).loaded().unwrap();
        l.refs
            .iter()
            .find(|r| r.kind == RefKind::LocalBranch && l.head.branch.as_deref() != Some(&r.name))
            .map(|r| r.full_name())
    });
    let Some(other) = other else {
        // A clone with a single branch has nothing to hide.
        return;
    };
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(format!("eye-{other}"), cx);
    })
    .unwrap();
    until(cx, "the history without it", |cx| {
        cx.read(|cx| {
            tab.read(cx)
                .loaded()
                .is_some_and(|l| l.hidden.contains(&other))
        })
    });
}

/// Folding a section is the app's setting: every tab folds it, and the
/// branches under it go.
#[gpui_kit::test]
fn folding_a_section_is_the_apps_setting(cx: &mut TestAppContext) {
    let (window, app, tab) = opened(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("section-branches", cx);
    })
    .unwrap();
    cx.read(|cx| {
        assert!(tab.read(cx).collapsed.is(Section::Branches));
        assert!(app.read(cx).settings.collapsed.is(Section::Branches));
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("ref-branches-main").is_none(),
            "folded away"
        );
    })
    .unwrap();
}

/// Over a line in the graph, the tab knows whose line it is, which is what
/// the name beside the pointer is drawn from.
#[gpui_kit::test]
fn the_line_under_the_pointer_is_named(cx: &mut TestAppContext) {
    let (window, _app, tab) = opened(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let cell = window.find(("graph", 3usize)).bounds();
        let m = jg_app::graph::Metrics::default();
        let lane = tab.read(cx).loaded().unwrap().layout.rows[3].lane;
        let at = gpui_kit::point(
            cell.origin.x + gpui_kit::px(m.lane_x(lane)),
            cell.origin.y + cell.size.height / 2.,
        );
        window.pointer_move(at, None, cx);
    })
    .unwrap();
    let track = cx.read(|cx| tab.read(cx).track.map(|(owner, _, _)| owner));
    assert_eq!(track, Some(3), "on a dot, the dot's own commit");
}

/// A stash opens in the commit pane, shown as the commit it is.
#[gpui_kit::test]
fn a_stash_opens_in_the_commit_pane(cx: &mut TestAppContext) {
    let (window, _app, tab) = opened_at(cx, with_a_stash("stash-pane"));
    until(cx, "the stash list", |cx| {
        cx.read(|cx| !tab.read(cx).stashes.is_empty())
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("stash-0", cx);
    })
    .unwrap();
    until(cx, "the stash's changes", |cx| {
        cx.read(|cx| {
            let t = tab.read(cx);
            t.shown_stash.is_some()
                && t.detail
                    .changes
                    .as_ref()
                    .is_some_and(|c| c.iter().any(|f| f.path == "a.txt"))
        })
    });
}

/// A commit that changes one file shows that file's diff, not a note that
/// there is nothing in it.
#[gpui_kit::test]
fn a_commit_of_one_file_shows_its_diff(cx: &mut TestAppContext) {
    let dir = with_a_stash("one-file");
    let (window, _app, tab) = opened_at(cx, dir);
    let second = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let State::Open(loaded) = &tab.read(cx).state else {
                return None;
            };
            loaded
                .commits
                .iter()
                .position(|c| c.summary() == Some("second"))
        })
    };
    until(cx, "the commit's text", |cx| second(cx).is_some());
    let row = second(cx).unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("commit", row), cx);
    })
    .unwrap();
    until(cx, "the diff", |cx| {
        cx.read(|cx| tab.read(cx).detail.diff.is_some())
    });
    cx.read(|cx| {
        let d = &tab.read(cx).detail;
        assert!(
            matches!(d.diff, Some(Shown::Diff(_))),
            "a diff for {:?}",
            d.file
        );
    });
}

/// The commit's header is text to copy from: a drag across the hash selects
/// it, and the platform's copy puts it on the clipboard.
#[gpui_kit::test]
fn the_commit_header_selects_and_copies(cx: &mut TestAppContext) {
    let (window, _app, tab) = opened(cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("commit", 1usize), cx);
        window.render_frame(cx);
    })
    .unwrap();
    let hash = cx.read(|cx| {
        let t = tab.read(cx);
        jg_app::present::short_hash(&t.loaded().unwrap().commits[1].id)
    });
    cx.update_window(window.into(), |_, window, cx| {
        let b = window.find("hash").bounds();
        let y = b.center().y;
        window.drag(
            gpui_kit::point(b.left() + gpui_kit::px(1.), y),
            gpui_kit::point(b.right() + gpui_kit::px(4.), y),
            cx,
        );
        window.render_frame(cx);
        assert_eq!(
            gpui_kit::base::TextSelection::selected_text(window, cx),
            hash
        );
        window.press("secondary-c", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let copied = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some(hash.as_str()));
}
