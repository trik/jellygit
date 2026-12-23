//! What the headless UI tests share: a window opened on the real app, with a
//! start that reads nothing from the user's files and writes nothing back,
//! and a way to wait on the real worker threads behind it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// Named rather than globbed: a glob brings in gpui-kit's own `test`, which
// `#[gpui_kit::test]`'s `#[test]` then resolves to, and expands forever.
use gpui_kit::base::Root;
use gpui_kit::{
    AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowHandle,
    WindowOptions, px, size,
};
use jg_app::recent::Recent;
use jg_app::session::Session;
use jg_app::settings::{Settings, Theme};

use crate::app::{JellyApp, Startup};
use crate::tab::{State, Tab};

/// jellygit's own repository: always there, and with history to read.
pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A start that reads nothing from the user's files and writes nothing back.
pub fn startup(open: Option<PathBuf>, session: Session) -> Startup {
    Startup {
        open,
        session,
        settings: Settings::default(),
        recent: Recent::default(),
        saves: false,
    }
}

pub fn launch(cx: &mut TestAppContext, startup: Startup) -> (WindowHandle<Root>, Entity<JellyApp>) {
    // Every tab starts a worker, a real thread that wakes the window from
    // outside the test executor — from the moment it opens, not only once a
    // test starts waiting on it with `until`.
    cx.executor().allow_parking();
    let opening = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::history::bind_keys(cx);
        crate::palette::bind_keys(cx);
        crate::ui::bind_keys(cx);
        crate::changes::bind_keys(cx);
        crate::app::bind_keys(cx);
        crate::theme::apply(Theme::Dark, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1200.), px(800.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| JellyApp::new(startup, window, cx))
        })
    });
    // The window opens on a later turn of the loop; once the loop is idle,
    // the request has finished.
    cx.run_until_parked();
    let (window, app) = futures::FutureExt::now_or_never(opening)
        .expect("the window opened while the loop ran")
        .expect("open the window");
    (window.downcast::<Root>().expect("gpui-kit's root"), app)
}

/// Wait, in real time, until `done` — for a worker, which is a real thread
/// doing real git work. `wait_for` cannot: it runs on the test's own clock,
/// which races through thirty seconds without the thread getting any of them.
pub fn until(
    cx: &mut TestAppContext,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    // The worker's wake-ups arrive from outside the test executor.
    cx.executor().allow_parking();
    let started = Instant::now();
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "waited 30s for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A fresh repository with two commits and one stash on top, made with the
/// real `git`, in a folder of its own under the temp directory.
pub fn with_a_stash(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jellygit-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&dir)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"]);
    settle_config(&dir);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    git(&["commit", "-q", "-am", "second"]);
    std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    git(&["stash", "push", "-q", "-m", "put aside"]);
    dir
}

/// A fresh repository with one commit, then work on top of it: `a.txt`
/// changed in two places far enough apart to be two hunks, and `new.txt`
/// untracked.
pub fn with_changes(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jellygit-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| run_git(&dir, args);
    git(&["init", "-q", "-b", "main"]);
    settle_config(&dir);
    let lines: Vec<String> = (1..=30).map(|n| format!("line {n}")).collect();
    std::fs::write(dir.join("a.txt"), lines.join("\n") + "\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    let mut changed = lines.clone();
    changed[2] = "line three".to_owned();
    changed[26] = "line twenty-seven".to_owned();
    std::fs::write(dir.join("a.txt"), changed.join("\n") + "\n").unwrap();
    std::fs::write(dir.join("new.txt"), "new\n").unwrap();
    dir
}

/// A bare repository standing in for a server, and a clone of it with one
/// commit pushed: `(clone, server)`.
pub fn with_remote(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("jellygit-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let (server, clone) = (root.join("server.git"), root.join("clone"));
    run_git(&root, &["init", "-q", "--bare", "-b", "main", "server.git"]);
    run_git(&root, &["clone", "-q", "server.git", "clone"]);
    settle_config(&clone);
    std::fs::write(clone.join("a.txt"), "one\n").unwrap();
    run_git(&clone, &["add", "."]);
    run_git(&clone, &["commit", "-q", "-m", "first"]);
    run_git(&clone, &["push", "-q", "-u", "origin", "main"]);
    (clone, server)
}

/// Commit `file` in `dir` with `message`.
pub fn commit_file(dir: &Path, file: &str, message: &str) {
    std::fs::write(dir.join(file), format!("{message}\n")).unwrap();
    run_git(dir, &["add", "."]);
    run_git(dir, &["commit", "-q", "-m", message]);
}

/// Someone else pushes `message` to `server`, from a clone of their own.
pub fn pushed_elsewhere(server: &Path, message: &str) {
    let other = server.with_file_name(format!("other-{}", message.replace(' ', "-")));
    let _ = std::fs::remove_dir_all(&other);
    run_git(
        server.parent().unwrap(),
        &[
            "clone",
            "-q",
            server.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    commit_file(&other, "b.txt", message);
    run_git(&other, &["push", "-q", "origin", "main"]);
}

/// A repository stopped mid-merge: `main` and `other` both changed the one
/// line of `a.txt`, and `main` is merging `other`.
pub fn with_a_conflict(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jellygit-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    run_git(&dir, &["init", "-q", "-b", "main"]);
    settle_config(&dir);
    commit_file(&dir, "a.txt", "base");
    run_git(&dir, &["checkout", "-q", "-b", "other"]);
    commit_file(&dir, "a.txt", "theirs");
    run_git(&dir, &["checkout", "-q", "main"]);
    commit_file(&dir, "a.txt", "ours");
    // Exits non-zero on a conflict, which is the point.
    let _ = std::process::Command::new("git")
        .current_dir(&dir)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["merge", "-q", "other"])
        .output();
    dir
}

/// Give the repository at `dir` what the app's own git needs from config,
/// in its local config.
///
/// The fixtures' own commands name a test user with `-c`, but what the app
/// runs takes the machine's config, and a CI runner has no identity in it:
/// every commit, reword, rebase and merge the app made there failed. A
/// signing key, where one is configured, would be needed for the same
/// reason, and `core.autocrlf` would change what a reset writes back.
fn settle_config(dir: &Path) {
    run_git(dir, &["config", "user.name", "Test"]);
    run_git(dir, &["config", "user.email", "test@example.com"]);
    run_git(dir, &["config", "commit.gpgsign", "false"]);
    run_git(dir, &["config", "core.autocrlf", "false"]);
}

/// Run git in `dir` as a test user, and return what it printed.
pub fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The tab in front.
pub fn front(app: &Entity<JellyApp>, cx: &mut TestAppContext) -> Entity<Tab> {
    cx.read(|cx| {
        let app = app.read(cx);
        app.tabs[app.current].clone()
    })
}

/// Open jellygit's own repository and wait for its history.
pub fn opened(cx: &mut TestAppContext) -> (WindowHandle<Root>, Entity<JellyApp>, Entity<Tab>) {
    opened_at(cx, repo())
}

/// Open the repository at `path` and wait for its history.
pub fn opened_at(
    cx: &mut TestAppContext,
    path: PathBuf,
) -> (WindowHandle<Root>, Entity<JellyApp>, Entity<Tab>) {
    let (window, app) = launch(cx, startup(Some(path), Session::default()));
    let tab = front(&app, cx);
    // Open, and done with the fetch a repository not fetched for a while
    // makes as it opens: a write sent meanwhile would be held off.
    until(cx, "the history is read", |cx| {
        cx.read(|cx| {
            let t = tab.read(cx);
            matches!(t.state, State::Open(_)) && !t.busy
        })
    });
    (window, app, tab)
}
