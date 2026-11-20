//! Repositories pinned inside a repository.
//!
//! Built with the real `git submodule` command, against a second fixture used
//! as the upstream — so what is read back is a genuine `.gitmodules`, a genuine
//! gitlink in the index, and a genuine nested checkout.

mod support;

use support::Fixture;

/// A superproject with `lib` added at `vendor/lib`, and the upstream it came
/// from. Both are returned: dropping the upstream would delete the directory
/// the submodule's origin points at.
fn with_a_submodule() -> (Fixture, Fixture) {
    let upstream = Fixture::empty();
    upstream.commit("lib one");

    let app = Fixture::empty();
    app.commit("app one");
    // Modern git refuses a `file://` submodule without this, because a
    // malicious `.gitmodules` could otherwise reach a local path on clone.
    app.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "--quiet",
        upstream.path().to_str().expect("a utf-8 fixture path"),
        "vendor/lib",
    ]);
    app.git(&["commit", "--quiet", "-m", "add the submodule"]);

    (app, upstream)
}

#[test]
fn a_repository_with_no_submodules_has_none_rather_than_failing() {
    let f = Fixture::empty();
    f.commit("only");

    assert!(f.repo().submodules().expect("list").is_empty());
}

#[test]
fn a_submodule_is_listed_with_where_it_came_from() {
    let (app, upstream) = with_a_submodule();

    let subs = app.repo().submodules().expect("list");

    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0].path, "vendor/lib");
    assert!(subs[0].cloned, "`submodule add` clones it");
    assert!(
        subs[0]
            .url
            .as_deref()
            .expect("a url")
            .ends_with(upstream.path().file_name().unwrap().to_str().unwrap())
    );
}

/// The pointer and the checkout agree until somebody moves one of them.
#[test]
fn a_freshly_added_submodule_has_not_moved() {
    let (app, _upstream) = with_a_submodule();

    let subs = app.repo().submodules().expect("list");

    assert_eq!(subs[0].recorded, subs[0].checked_out);
    assert!(!subs[0].moved());
}

/// The distinction the whole feature is for: the checkout is somewhere other
/// than where the superproject says it should be.
#[test]
fn committing_inside_a_submodule_moves_it_away_from_what_is_recorded() {
    let (app, _upstream) = with_a_submodule();
    let inside = app.path().join("vendor/lib");

    std::fs::write(inside.join("new.txt"), "x").unwrap();
    for args in [
        vec!["add", "."],
        // The identity has to be passed in: the fixture nulls the global and
        // system config, so a nested repository has no `user.name` to fall back
        // on and the commit would simply fail.
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "-m",
            "moved on",
        ],
    ] {
        std::process::Command::new("git")
            .args(&args)
            .current_dir(&inside)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_AUTHOR_DATE", "@1767225600 +0000")
            .env("GIT_COMMITTER_DATE", "@1767225600 +0000")
            .output()
            .expect("run git in the submodule");
    }

    let subs = app.repo().submodules().expect("list");

    assert!(
        subs[0].moved(),
        "the checkout has moved on and the index has not"
    );
    assert_ne!(subs[0].recorded, subs[0].checked_out);
}

/// The state a user most needs told about: the directory is simply empty, and
/// nothing else on screen says why.
#[test]
fn a_submodule_that_has_never_been_cloned_is_still_listed() {
    let (app, _upstream) = with_a_submodule();
    app.git(&["submodule", "deinit", "--force", "vendor/lib"]);

    let subs = app.repo().submodules().expect("list");

    assert_eq!(subs.len(), 1, "`.gitmodules` still names it");
    assert!(!subs[0].cloned);
    assert_eq!(subs[0].checked_out, None);
    assert!(
        subs[0].recorded.is_some(),
        "the superproject still points at a commit"
    );
    assert!(!subs[0].moved(), "nothing to differ from");
}

/// Collapsed to a plain `M`, this reads as "the pointer moved" — and committing
/// that records a commit that exists only on this disk.
#[test]
fn a_submodules_state_says_what_is_going_on_inside_it() {
    let (app, _upstream) = with_a_submodule();
    let inside = app.path().join("vendor/lib");
    std::fs::write(inside.join("lib one.txt"), "edited").unwrap();
    std::fs::write(inside.join("untracked.txt"), "new").unwrap();

    let states = app
        .repo()
        .submodule_states(&["vendor/lib".to_owned()])
        .expect("states");
    let sub = states
        .get("vendor/lib")
        .expect("it has something to report");

    assert!(sub.modified, "tracked content inside it was edited");
    assert!(sub.untracked, "and there is an untracked file in there");
    assert!(!sub.commit_changed, "but the pointer has not moved");
    assert!(sub.dirty());
}

/// The status is this repository's own files: a submodule, however busy, is
/// another repository, and its state is asked for on its own.
#[test]
fn the_status_leaves_submodules_out() {
    let (app, _upstream) = with_a_submodule();
    std::fs::write(app.path().join("vendor/lib/lib one.txt"), "edited").unwrap();

    let status = app.repo().status().expect("status");

    assert!(
        status.entries.iter().all(|e| e.path != "vendor/lib"),
        "{:?}",
        status.entries
    );
}

/// Nothing asked, nothing run: an unlimited status would be the whole tree.
#[test]
fn no_submodules_asked_about_is_no_states() {
    let (app, _upstream) = with_a_submodule();
    std::fs::write(app.path().join("vendor/lib/lib one.txt"), "edited").unwrap();

    assert!(app.repo().submodule_states(&[]).expect("states").is_empty());
}

#[test]
fn an_ordinary_file_is_not_marked_a_submodule() {
    let (app, _upstream) = with_a_submodule();
    std::fs::write(app.path().join("app one.txt"), "edited").unwrap();

    let status = app.repo().status().expect("status");
    let entry = status
        .entries
        .iter()
        .find(|e| e.path == "app one.txt")
        .expect("the edited file");

    assert_eq!(entry.submodule, None);
}
