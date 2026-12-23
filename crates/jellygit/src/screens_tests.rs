//! The app's own screens — Settings, Clone, the command palette — and making
//! a repository where there is none, driven in a headless window.

// Named rather than globbed: see `testing`.
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, WindowHandle};
use jg_app::session::Session;
use jg_app::settings::Density;

use crate::app::AppScreen;
use crate::tab::State;
use crate::testing::{
    front, launch, opened_at, run_git, startup, until, with_changes, with_remote,
};

fn click(window: WindowHandle<Root>, id: &str, cx: &mut TestAppContext) {
    let id = gpui_kit::SharedString::from(id.to_owned());
    cx.update_window(window.into(), move |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn type_into(window: WindowHandle<Root>, field: &str, text: &str, cx: &mut TestAppContext) {
    click(window, field, cx);
    let text = text.to_owned();
    cx.update_window(window.into(), move |_, window, cx| window.input(&text, cx))
        .unwrap();
    cx.run_until_parked();
}

/// A switch on the Settings screen changes the setting and every open tab.
#[gpui_kit::test]
fn a_setting_reaches_the_open_tab(cx: &mut TestAppContext) {
    let (window, app, tab) = opened_at(cx, with_changes("prefs"));
    assert!(cx.read(|cx| tab.read(cx).remote.pull_asks));

    click(window, "nav-settings", cx);
    assert_eq!(cx.read(|cx| app.read(cx).screen), Some(AppScreen::Settings));
    click(window, "pull-asks", cx);
    assert!(!cx.read(|cx| app.read(cx).settings.pull_asks));
    assert!(!cx.read(|cx| tab.read(cx).remote.pull_asks));

    click(window, "page-Appearance", cx);
    click(window, "density-1", cx);
    assert_eq!(
        cx.read(|cx| tab.read(cx).row_h),
        Density::Comfortable.row_height()
    );

    // A tab clicked brings its own screen back.
    cx.update_window(window.into(), |_, window, cx| {
        window.click(("tab", 0usize), cx)
    })
    .unwrap();
    assert_eq!(cx.read(|cx| app.read(cx).screen), None);
}

/// Settings and Clone close back onto the tab under them: by their own
/// button, or by Escape.
#[gpui_kit::test]
fn settings_and_clone_close_without_changing_tab(cx: &mut TestAppContext) {
    let (window, app, _tab) = opened_at(cx, with_changes("prefs-close"));
    let screen = |cx: &mut TestAppContext| cx.read(|cx| app.read(cx).screen);

    click(window, "nav-settings", cx);
    assert_eq!(screen(cx), Some(AppScreen::Settings));
    click(window, "settings-close", cx);
    assert_eq!(screen(cx), None);

    click(window, "nav-settings", cx);
    cx.update_window(window.into(), |_, window, cx| window.press("escape", cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(screen(cx), None, "Escape closes Settings");

    cx.update(|cx| app.update(cx, |app, cx| app.show(Some(AppScreen::Clone), cx)));
    click(window, "clone-back", cx);
    assert_eq!(screen(cx), None, "Back is there over a repository too");
}

/// A number typed into a field is taken; text that is not a number is not.
#[gpui_kit::test]
fn a_typed_setting_is_taken_only_when_it_parses(cx: &mut TestAppContext) {
    let (window, app, _tab) = opened_at(cx, with_changes("prefs-typed"));
    click(window, "nav-settings", cx);
    type_into(window, "diff-context", "7", cx);
    let context = cx.read(|cx| app.read(cx).settings.options.diff_context);
    assert!(context.to_string().ends_with('7'), "took {context}");
    type_into(window, "diff-context", "x", cx);
    assert_eq!(
        cx.read(|cx| app.read(cx).settings.options.diff_context),
        context
    );
}

/// Clone from the welcome screen, then open what it made.
#[gpui_kit::test]
fn a_clone_runs_and_opens(cx: &mut TestAppContext) {
    let (_, server) = with_remote("clone-src");
    let into = server.with_file_name("cloned");
    let _ = std::fs::remove_dir_all(&into);
    let (window, app) = launch(cx, startup(None, Session::default()));

    click(window, "welcome-clone", cx);
    type_into(window, "clone-url", server.to_str().unwrap(), cx);
    type_into(window, "clone-into", into.to_str().unwrap(), cx);
    click(window, "clone-start", cx);
    until(cx, "the clone", |cx| {
        cx.read(|cx| {
            matches!(
                app.read(cx).cloning.state,
                crate::clone::CloneState::Done(..)
            )
        })
    });
    assert!(into.join("a.txt").exists());

    click(window, "clone-open", cx);
    let tab = front(&app, cx);
    until(cx, "the clone to open", |cx| {
        cx.read(|cx| matches!(tab.read(cx).state, State::Open(_)))
    });
    assert_eq!(cx.read(|cx| app.read(cx).screen), None);
}

/// A folder with no repository offers to make one, and opens it once made.
#[gpui_kit::test]
fn an_empty_folder_becomes_a_repository(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("jellygit-test-init-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (window, app) = launch(cx, startup(Some(dir.clone()), Session::default()));
    let tab = front(&app, cx);
    until(cx, "the folder to be looked at", |cx| {
        cx.read(|cx| matches!(tab.read(cx).state, State::NotARepository(_)))
    });

    click(window, "init", cx);
    until(cx, "the new repository to open", |cx| {
        cx.read(|cx| matches!(tab.read(cx).state, State::Open(_)))
    });
    assert!(
        run_git(&dir, &["rev-parse", "--git-dir"])
            .trim()
            .ends_with(".git")
    );
}

/// The palette finds a command by part of its name and runs it.
#[gpui_kit::test]
fn the_palette_runs_what_was_typed(cx: &mut TestAppContext) {
    let (window, app, _tab) = opened_at(cx, with_changes("palette"));
    cx.update_window(window.into(), |_, window, cx| {
        app.update(cx, |app, cx| app.open_palette(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    type_into(window, "palette-query", "settings", cx);
    cx.update_window(window.into(), |_, window, cx| window.press("enter", cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| app.read(cx).screen), Some(AppScreen::Settings));
    assert!(!cx.read(|cx| app.read(cx).palette.commands.open));
}

/// Ctrl+Enter (Cmd+Enter on macOS) in the message box commits what is staged.
#[gpui_kit::test]
fn ctrl_enter_commits(cx: &mut TestAppContext) {
    let dir = with_changes("ctrl-enter");
    run_git(&dir, &["add", "new.txt"]);
    let (window, _app, tab) = opened_at(cx, dir.clone());
    click(window, "nav-changes", cx);
    until(cx, "the working tree to be read", |cx| {
        cx.read(|cx| tab.read(cx).work.status.is_some())
    });
    type_into(window, "summary", "by the keyboard", cx);
    cx.update_window(window.into(), |_, window, cx| {
        window.press("secondary-enter", cx)
    })
    .unwrap();
    until(cx, "the commit", |cx| {
        run_git(&dir, &["log", "-1", "--format=%s"]).trim() == "by the keyboard"
            && cx.read(|cx| !tab.read(cx).busy)
    });
}

/// Wrap in a diff header flips the setting, for the tab too.
#[gpui_kit::test]
fn wrap_flips_for_every_diff(cx: &mut TestAppContext) {
    let (window, app, tab) = opened_at(cx, with_changes("wrap"));
    let before = cx.read(|cx| app.read(cx).settings.diff_wrap);
    click(window, "nav-changes", cx);
    click(window, "wrap", cx);
    assert_eq!(cx.read(|cx| app.read(cx).settings.diff_wrap), !before);
    assert_eq!(cx.read(|cx| tab.read(cx).wrap), !before);
}

/// A submodule is listed in the sidebar, and a click opens it in a tab.
#[gpui_kit::test]
fn a_submodule_opens_in_a_tab(cx: &mut TestAppContext) {
    let (inner, _) = with_remote("sub-inner");
    let outer = with_changes("sub-outer");
    run_git(
        &outer,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            inner.to_str().unwrap(),
            "lib",
        ],
    );
    run_git(&outer, &["commit", "-q", "-m", "a submodule"]);
    let (window, app, _tab) = opened_at(cx, outer.clone());

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("submodule", 0usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let tab = front(&app, cx);
    until(cx, "the submodule to open", |cx| {
        cx.read(|cx| matches!(tab.read(cx).state, State::Open(_)))
    });
    let opened = cx.read(|cx| tab.read(cx).path.clone()).unwrap();
    assert!(opened.ends_with("lib"), "opened {}", opened.display());
    assert_eq!(cx.read(|cx| app.read(cx).tabs.len()), 2);
}

/// What the sidebar says about the one submodule: (moved, changes inside).
fn submodule_shows(
    tab: &gpui_kit::Entity<crate::tab::Tab>,
    cx: &mut TestAppContext,
) -> (bool, bool) {
    cx.read(|cx| {
        let t = tab.read(cx);
        let entry = &t.loaded().expect("open").submodules[0];
        t.submodule_shows(entry)
    })
}

/// Work done inside a submodule — in its own tab, or anywhere — shows in
/// the superproject's sidebar as it happens. Opened while the submodule is
/// moved, it says so; put back, it stops saying so, even when only the
/// submodule's `HEAD` went back and not one file; committed in again, it
/// says so again.
#[gpui_kit::test]
fn the_submodules_panel_follows_work_inside_one(cx: &mut TestAppContext) {
    let (inner, _) = with_remote("follow-inner");
    let outer = with_changes("follow-outer");
    run_git(
        &outer,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            inner.to_str().unwrap(),
            "lib",
        ],
    );
    run_git(&outer, &["commit", "-q", "-m", "a submodule"]);
    let lib = outer.join("lib");
    std::fs::write(lib.join("more.txt"), "more\n").unwrap();
    run_git(&lib, &["add", "."]);
    run_git(&lib, &["commit", "-q", "-m", "more"]);

    let (_window, _app, tab) = opened_at(cx, outer.clone());
    until(cx, "the submodule's state", |cx| {
        cx.read(|cx| tab.read(cx).submodule_states.is_some())
    });
    assert_eq!(submodule_shows(&tab, cx), (true, false));

    run_git(&lib, &["reset", "-q", "--soft", "HEAD~1"]);
    until(
        cx,
        "the submodule to show as back, with a change inside",
        |cx| submodule_shows(&tab, cx) == (false, true),
    );

    run_git(&lib, &["commit", "-q", "-m", "more again"]);
    until(cx, "the submodule to show as moved again", |cx| {
        submodule_shows(&tab, cx) == (true, false)
    });
}

/// Escape in the search box clears the search.
#[gpui_kit::test]
fn escape_clears_the_search(cx: &mut TestAppContext) {
    let (window, _app, tab) = opened_at(cx, with_changes("search-escape"));
    type_into(window, "search", "first", cx);
    assert_eq!(cx.read(|cx| tab.read(cx).search.query.clone()), "first");
    cx.update_window(window.into(), |_, window, cx| window.press("escape", cx))
        .unwrap();
    cx.run_until_parked();
    assert!(cx.read(|cx| tab.read(cx).search.query.is_empty()));
}

/// Ctrl+S (Cmd+S on macOS) lists the stashes; Pop there puts one back.
#[gpui_kit::test]
fn ctrl_s_lists_the_stashes(cx: &mut TestAppContext) {
    let dir = crate::testing::with_a_stash("stash-list");
    let (window, _app, tab) = opened_at(cx, dir.clone());
    until(cx, "the stashes", |cx| {
        cx.read(|cx| !tab.read(cx).stashes.is_empty())
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.press("secondary-s", cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(cx.read(|cx| tab.read(cx).acts.stashes), "the list is open");
    click(window, "list-pop-0", cx);
    until(cx, "the pop", |cx| {
        cx.read(|cx| !tab.read(cx).busy) && run_git(&dir, &["stash", "list"]).trim().is_empty()
    });
    assert!(!cx.read(|cx| tab.read(cx).acts.stashes));
}

/// Ctrl+K (Cmd+K on macOS) opens the palette with nothing focused yet, as at startup.
#[gpui_kit::test]
fn ctrl_k_opens_the_palette(cx: &mut TestAppContext) {
    let (window, app, _tab) = opened_at(cx, with_changes("ctrl-k"));
    cx.update_window(window.into(), |_, window, cx| {
        window.press("secondary-k", cx)
    })
    .unwrap();
    cx.run_until_parked();
    assert!(cx.read(|cx| app.read(cx).palette.commands.open));
}

/// With two unstaged files picked, the heading offers to discard both.
#[gpui_kit::test]
fn discard_offers_every_picked_file(cx: &mut TestAppContext) {
    use jg_app::changes::Side;
    let (window, _app, tab) = opened_at(cx, with_changes("discard-picked"));
    click(window, "nav-changes", cx);
    until(cx, "the working tree", |cx| {
        cx.read(|cx| tab.read(cx).work.lists.unstaged_paths.len() == 2)
    });
    cx.update(|cx| {
        tab.update(cx, |t, cx| {
            let order: Vec<String> = t.work.lists.unstaged_paths.to_vec();
            let order: Vec<&str> = order.iter().map(String::as_str).collect();
            for path in &order {
                t.work.state.pick(Side::Unstaged, &order, path, false, true);
            }
            cx.notify();
        })
    });
    click(window, "discard-picked", cx);
    let pending = cx.read(|cx| tab.read(cx).work.state.pending_discard.clone());
    assert_eq!(pending.map(|p| p.len()), Some(2));
}

/// `outer` with `inner` added as the submodule `lib`, and committed.
fn with_a_submodule(outer: &std::path::Path, inner: &std::path::Path) {
    run_git(
        outer,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            inner.to_str().unwrap(),
            "lib",
        ],
    );
    run_git(outer, &["commit", "-q", "-m", "a submodule"]);
}

/// A submodule not cloned is cloned from its right-click menu, and the
/// sidebar stops saying it is not.
#[gpui_kit::test]
fn a_submodule_is_cloned_from_its_menu(cx: &mut TestAppContext) {
    let (inner, _) = with_remote("menu-inner");
    let outer = with_changes("menu-outer");
    with_a_submodule(&outer, &inner);
    // Its repository stays in `.git/modules`, so cloning it again needs no
    // transport — which the file one, here, would be refused.
    run_git(&outer, &["submodule", "deinit", "-q", "--force", "lib"]);
    let (window, _app, tab) = opened_at(cx, outer.clone());
    let cloned = |cx: &mut TestAppContext| {
        cx.read(|cx| tab.read(cx).loaded().expect("open").submodules[0].cloned)
    };
    assert!(!cloned(cx));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.right_click(("submodule", 0usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // "Clone it", the menu's first item.
        window.within("popup-menu").click(0usize, cx);
    })
    .unwrap();
    until(cx, "the submodule to be cloned", |cx| {
        cloned(cx) && !cx.read(|cx| tab.read(cx).busy)
    });
    assert!(outer.join("lib/a.txt").exists());
}

/// With "Clone submodules too" off, a clone leaves them for later.
#[gpui_kit::test]
fn a_clone_can_leave_its_submodules(cx: &mut TestAppContext) {
    let (inner, _) = with_remote("leave-inner");
    let (outer, server) = with_remote("leave-outer");
    with_a_submodule(&outer, &inner);
    run_git(&outer, &["push", "-q", "origin", "main"]);
    let into = server.with_file_name("cloned");
    let _ = std::fs::remove_dir_all(&into);
    let (window, app) = launch(cx, startup(None, Session::default()));

    click(window, "welcome-clone", cx);
    click(window, "clone-submodules", cx);
    assert!(!cx.read(|cx| app.read(cx).settings.clone_submodules));
    type_into(window, "clone-url", server.to_str().unwrap(), cx);
    type_into(window, "clone-into", into.to_str().unwrap(), cx);
    click(window, "clone-start", cx);
    until(cx, "the clone", |cx| {
        cx.read(|cx| {
            matches!(
                app.read(cx).cloning.state,
                crate::clone::CloneState::Done(_, None)
            )
        })
    });
    assert!(into.join(".gitmodules").exists());
    assert!(!into.join("lib/a.txt").exists());
}

/// A submodule that cannot be cloned is said, and does not undo the clone of
/// the repository around it.
#[gpui_kit::test]
fn a_submodule_that_fails_keeps_the_clone(cx: &mut TestAppContext) {
    let (inner, _) = with_remote("fails-inner");
    let (outer, server) = with_remote("fails-outer");
    with_a_submodule(&outer, &inner);
    run_git(
        &outer,
        &[
            "config",
            "-f",
            ".gitmodules",
            "submodule.lib.url",
            "file:///nowhere/at/all.git",
        ],
    );
    run_git(&outer, &["commit", "-q", "-am", "point it nowhere"]);
    run_git(&outer, &["push", "-q", "origin", "main"]);
    let into = server.with_file_name("cloned");
    let _ = std::fs::remove_dir_all(&into);
    let (window, app) = launch(cx, startup(None, Session::default()));

    click(window, "welcome-clone", cx);
    type_into(window, "clone-url", server.to_str().unwrap(), cx);
    type_into(window, "clone-into", into.to_str().unwrap(), cx);
    click(window, "clone-start", cx);
    until(cx, "the clone", |cx| {
        cx.read(|cx| {
            matches!(
                app.read(cx).cloning.state,
                crate::clone::CloneState::Done(_, Some(_))
            )
        })
    });
    assert!(into.join("a.txt").exists(), "the repository stayed");
}

/// Right-click `row`, then click the menu's item at `item`.
fn menu_item(
    window: WindowHandle<Root>,
    row: impl Into<gpui_kit::ElementId>,
    item: usize,
    cx: &mut TestAppContext,
) {
    let row = row.into();
    cx.update_window(window.into(), move |_, window, cx| {
        window.render_frame(cx);
        window.right_click(row, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), move |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").click(item, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// Deleting an unmerged branch asks first: Cancel keeps it, Delete does not.
#[gpui_kit::test]
fn deleting_an_unmerged_branch_asks_first(cx: &mut TestAppContext) {
    let dir = with_changes("unmerged");
    run_git(&dir, &["checkout", "-q", "-b", "side"]);
    crate::testing::commit_file(&dir, "b.txt", "only on side");
    run_git(&dir, &["checkout", "-q", "main"]);
    let (window, _app, tab) = opened_at(cx, dir.clone());
    let asking = |cx: &mut TestAppContext| cx.read(|cx| tab.read(cx).acts.confirming.is_some());
    let has_side = || run_git(&dir, &["branch", "--list", "side"]).contains("side");

    // Check out, New branch, Rebase, a rule, Delete, then this.
    menu_item(window, "ref-branches-side", 5, cx);
    assert!(asking(cx), "a question, not the deletion");
    click(window, "dialog-cancel", cx);
    assert!(!asking(cx));
    assert!(has_side());

    menu_item(window, "ref-branches-side", 5, cx);
    click(window, "confirm-yes", cx);
    until(cx, "the branch to go", |cx| {
        !cx.read(|cx| tab.read(cx).busy) && !has_side()
    });
}

/// Deinitializing a submodule and throwing its changes away asks first.
#[gpui_kit::test]
fn a_forced_deinit_asks_first(cx: &mut TestAppContext) {
    let (inner, _) = with_remote("deinit-inner");
    let outer = with_changes("deinit-outer");
    with_a_submodule(&outer, &inner);
    std::fs::write(outer.join("lib/a.txt"), "changed inside\n").unwrap();
    let (window, _app, tab) = opened_at(cx, outer.clone());
    let asking = |cx: &mut TestAppContext| cx.read(|cx| tab.read(cx).acts.confirming.is_some());

    // Open, a rule, two updates, Sync, a rule, two copies, Show, a rule,
    // Deinitialize, then this.
    menu_item(window, ("submodule", 0usize), 11, cx);
    assert!(asking(cx), "a question, not the deinit");
    click(window, "dialog-cancel", cx);
    assert!(outer.join("lib/a.txt").exists());

    menu_item(window, ("submodule", 0usize), 11, cx);
    click(window, "confirm-yes", cx);
    until(cx, "the submodule to be deinitialized", |cx| {
        cx.read(|cx| {
            let t = tab.read(cx);
            !t.busy && !t.loaded().expect("open").submodules[0].cloned
        })
    });
    assert!(!outer.join("lib/a.txt").exists());
}
