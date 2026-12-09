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
                crate::clone::CloneState::Done(_)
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
    let dir = std::env::temp_dir().join(format!("jellygit-gpui-init-{}", std::process::id()));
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

/// Ctrl+Enter in the message box commits what is staged.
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
        window.press("ctrl-enter", cx)
    })
    .unwrap();
    until(cx, "the commit", |cx| {
        run_git(&dir, &["log", "-1", "--format=%s"]).trim() == "by the keyboard"
            && cx.read(|cx| !tab.read(cx).busy)
    });
}
