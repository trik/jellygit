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
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::history::bind_keys(cx);
        crate::theme::apply(Theme::Dark, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1200.), px(800.)),
            })),
            ..Default::default()
        };
        let (window, app) = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| JellyApp::new(startup, window, cx))
        })
        .expect("open the window");
        (window.downcast::<Root>().expect("gpui-kit's root"), app)
    })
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
    let dir = std::env::temp_dir().join(format!("jellygit-gpui-{name}-{}", std::process::id()));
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
    let dir = std::env::temp_dir().join(format!("jellygit-gpui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| run_git(&dir, args);
    git(&["init", "-q", "-b", "main"]);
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
    until(cx, "the history is read", |cx| {
        cx.read(|cx| matches!(tab.read(cx).state, State::Open(_)))
    });
    (window, app, tab)
}
