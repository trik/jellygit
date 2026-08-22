//! Cloning, and reading the progress git reports while it happens.
//!
//! The parser cases are the real lines `git clone --progress` writes, captured
//! from a clone over `file://` rather than invented — the format has enough
//! commas and padding in it to be worth copying exactly.

mod support;

use std::sync::atomic::AtomicBool;

use jg_git::{Error, Progress, Repo, Scope, clone, destination};
use support::Fixture;

// -------------------------------------------------------------- progress ----

/// The parse of `line`, or a panic saying it was not recognised at all.
fn parsed(line: &str) -> Progress {
    Progress::parse(line).unwrap_or_else(|| panic!("no progress in {line:?}"))
}

#[test]
fn a_counting_line_gives_the_phase_and_how_far_it_is() {
    let p = parsed("remote: Counting objects:  27% (820/3034)");

    assert_eq!(p.phase, "Counting objects");
    assert_eq!((p.done, p.total), (820, 3034));
    assert_eq!(p.rate, None);
}

#[test]
fn the_remote_prefix_is_dropped_but_the_phase_is_kept() {
    // `remote:` says where the work is happening, not what it is.
    assert_eq!(
        parsed("remote: Compressing objects: 25% (1/4)").phase,
        "Compressing objects"
    );
    assert_eq!(
        parsed("Receiving objects:  35% (1062/3034)").phase,
        "Receiving objects"
    );
}

#[test]
fn a_finished_line_carries_the_rate_it_managed() {
    let p = parsed("Receiving objects: 100% (3034/3034), 188.35 KiB | 62.78 MiB/s, done.");

    assert_eq!(p.phase, "Receiving objects");
    assert_eq!((p.done, p.total), (3034, 3034));
    assert_eq!(p.rate.as_deref(), Some("62.78 MiB/s"));
}

#[test]
fn the_padding_git_writes_is_not_part_of_the_phase() {
    // git pads its lines out to overwrite the longer one before them.
    let p = parsed("remote: Compressing objects: 100% (4/4), done.        ");

    assert_eq!(p.phase, "Compressing objects");
    assert_eq!((p.done, p.total), (4, 4));
}

#[test]
fn lines_that_are_not_progress_are_not_progress() {
    for line in [
        "Cloning into 'out'...",
        "",
        "   ",
        // A count with nothing to be a fraction of. It arrives before the work
        // starts and there is no bar to draw from it.
        "remote: Enumerating objects: 3034, done.",
        "fatal: repository 'nope' does not exist",
        "Receiving objects: (12/34)",
    ] {
        assert!(
            Progress::parse(line).is_none(),
            "{line:?} parsed as progress"
        );
    }
}

#[test]
fn a_fraction_is_taken_from_the_counts_not_the_printed_percent() {
    // The counts are exact; the percent is rounded to fit two columns.
    let p = parsed("Receiving objects:  35% (1062/3034)");

    assert!((p.fraction() - 1062.0 / 3034.0).abs() < f32::EPSILON);
}

#[test]
fn a_phase_with_nothing_in_it_is_complete_rather_than_undefined() {
    // An empty repository reports `(0/0)`, and dividing that is a NaN width.
    let p = parsed("Resolving deltas: 100% (0/0), done.");

    assert_eq!(p.fraction(), 1.0);
}

// ----------------------------------------------------------- destination ----

#[test]
fn a_destination_is_proposed_from_the_url() {
    for (url, expected) in [
        ("https://github.com/jellygit/jellygit.git", "jellygit"),
        ("https://github.com/jellygit/jellygit", "jellygit"),
        ("git@github.com:jellygit/jellygit.git", "jellygit"),
        ("ssh://git@host:2222/team/thing.git", "thing"),
        ("file:///tmp/cl/src.git", "src"),
        ("/home/someone/code/thing", "thing"),
        // A trailing slash is a slip, not a nameless repository.
        ("https://github.com/jellygit/jellygit.git/", "jellygit"),
        // No path at all: `git@host:repo.git` is a valid scp-style URL.
        ("git@github.com:repo.git", "repo"),
    ] {
        assert_eq!(destination(url).as_deref(), Some(expected), "for {url}");
    }
}

#[test]
fn a_url_with_no_name_in_it_proposes_nothing() {
    for url in ["", "   ", "https://github.com/", "/", ".git"] {
        assert_eq!(destination(url), None, "for {url:?}");
    }
}

// -------------------------------------------------------------- cloning ----

#[test]
fn a_clone_brings_down_the_history_and_reports_as_it_goes() {
    let f = Fixture::empty();
    f.commit("one");
    f.commit("two");
    let bare = f.add_remote("origin");
    f.repo().push("origin", "main", true).expect("push");

    let into = tempfile::tempdir().expect("temp dir");
    let into = into.path().join("cloned");
    let mut seen: Vec<Progress> = Vec::new();

    clone(
        // Over the real transport: a local path is hardlinked, and git says
        // nothing at all about a clone it does by hardlinking.
        &format!("file://{}", bare.path().display()),
        &into,
        |progress| seen.push(progress),
        &AtomicBool::new(false),
    )
    .expect("clone");

    let cloned = Repo::open(&into).expect("open the clone");
    assert_eq!(cloned.history(10, Scope::All).expect("history").len(), 2);
    assert!(
        seen.iter().any(|p| p.phase == "Receiving objects"),
        "nothing was reported: {:?}",
        seen.iter().map(|p| &p.phase).collect::<Vec<_>>()
    );
}

#[test]
fn a_clone_that_cannot_start_says_what_git_said() {
    let into = tempfile::tempdir().expect("temp dir");

    let err = clone(
        "file:///nowhere/at/all.git",
        &into.path().join("cloned"),
        |_| {},
        &AtomicBool::new(false),
    )
    .expect_err("a clone of nothing must fail");

    let message = err.to_string();
    assert!(
        message.contains("not") || message.contains("does not exist"),
        "unhelpful error: {message}"
    );
}

#[test]
fn a_cancelled_clone_is_a_cancellation_and_not_a_failure() {
    // Asked for before it starts, so the test turns on the answer rather than
    // on winning a race with git.
    let f = Fixture::empty();
    f.commit("one");
    let bare = f.add_remote("origin");
    f.repo().push("origin", "main", true).expect("push");

    let into = tempfile::tempdir().expect("temp dir");
    let into = into.path().join("cloned");

    let err = clone(
        &format!("file://{}", bare.path().display()),
        &into,
        |_| {},
        &AtomicBool::new(true),
    )
    .expect_err("a cancelled clone must not report success");

    assert!(matches!(err, Error::Cancelled), "got {err}");
    assert!(
        !into.exists(),
        "a clone that never started must leave nothing behind"
    );
}
