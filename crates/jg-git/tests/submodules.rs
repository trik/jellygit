//! Repositories pinned inside a repository.
//!
//! Built with the real `git submodule` command, against a second fixture used
//! as the upstream — so what is read back is a genuine `.gitmodules`, a genuine
//! gitlink in the index, and a genuine nested checkout.

mod support;

use std::sync::atomic::AtomicBool;

use jg_git::{Error, clone_submodules};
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

/// `with_a_submodule`, with a second branch, `newer`, that moves the
/// submodule on a commit. `main` stays checked out. Returns the commit the
/// submodule is at on `main`, then the one `newer` records.
fn with_a_branch_that_moves_it(app: &Fixture, upstream: &Fixture) -> (String, String) {
    let old = app.git(&["-C", "vendor/lib", "rev-parse", "HEAD"]);
    let new = upstream.commit("lib two");
    app.git(&["checkout", "--quiet", "-b", "newer"]);
    app.git(&["-C", "vendor/lib", "fetch", "--quiet", "origin"]);
    app.git(&["-C", "vendor/lib", "checkout", "--quiet", &new]);
    app.git(&["commit", "--quiet", "-am", "move the submodule"]);
    app.git(&["checkout", "--quiet", "main"]);
    app.git(&["-C", "vendor/lib", "checkout", "--quiet", &old]);
    (old, new)
}

/// A checkout takes a submodule that was where the old commit recorded it
/// to where the new one does, rather than leaving it behind as a change.
#[test]
fn a_checkout_takes_a_submodule_in_step_along() {
    let (app, upstream) = with_a_submodule();
    let (old, new) = with_a_branch_that_moves_it(&app, &upstream);

    let followed = app.repo().checkout("newer").expect("checkout");
    assert_eq!(followed.moved, ["vendor/lib"]);
    assert_eq!(followed.failed, None);
    assert_eq!(app.git(&["-C", "vendor/lib", "rev-parse", "HEAD"]), new);

    let back = app.repo().checkout("main").expect("checkout");
    assert_eq!(back.moved, ["vendor/lib"]);
    assert_eq!(app.git(&["-C", "vendor/lib", "rev-parse", "HEAD"]), old);
    assert_eq!(
        app.git(&["status", "--porcelain"]),
        "",
        "nothing left changed"
    );
}

/// One checked out somewhere else was put there on purpose: it stays.
#[test]
fn a_checkout_leaves_a_submodule_someone_moved() {
    let (app, upstream) = with_a_submodule();
    let (_old, _new) = with_a_branch_that_moves_it(&app, &upstream);
    let elsewhere = upstream.commit("lib three");
    app.git(&["-C", "vendor/lib", "fetch", "--quiet", "origin"]);
    app.git(&["-C", "vendor/lib", "checkout", "--quiet", &elsewhere]);

    let followed = app.repo().checkout("newer").expect("checkout");

    assert!(followed.moved.is_empty());
    assert_eq!(
        app.git(&["-C", "vendor/lib", "rev-parse", "HEAD"]),
        elsewhere
    );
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

/// The status is this repository's own changes: what is going on inside a
/// submodule is its own business, and is asked for on its own.
#[test]
fn the_status_leaves_out_what_is_inside_a_submodule() {
    let (app, _upstream) = with_a_submodule();
    std::fs::write(app.path().join("vendor/lib/lib one.txt"), "edited").unwrap();

    let status = app.repo().status().expect("status");

    assert!(
        status.entries.iter().all(|e| e.path != "vendor/lib"),
        "{:?}",
        status.entries
    );
}

/// A submodule moved to another commit is a change *here*: it is what a commit
/// in this repository records, and it has to be there to be staged.
#[test]
fn the_status_has_a_submodule_whose_pointer_moved() {
    let (app, _upstream) = with_a_submodule();
    let inside = app.path().join("vendor/lib");
    std::fs::write(inside.join("lib two.txt"), "two").unwrap();
    for args in [&["add", "."][..], &["commit", "--quiet", "-m", "lib two"]] {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .current_dir(&inside)
            .status()
            .expect("run git")
            .success();
        assert!(ok);
    }

    let status = app.repo().status().expect("status");
    let entry = status
        .entries
        .iter()
        .find(|e| e.path == "vendor/lib")
        .expect("the moved submodule");

    assert!(
        entry
            .submodule
            .expect("marked as a submodule")
            .commit_changed
    );
}

/// A commit that moved a submodule names a commit in *another* repository.
/// Reading it here is what used to fail; it reads as git writes it instead.
#[test]
fn a_commit_that_moved_a_submodule_diffs_as_the_pointer() {
    let (app, _upstream) = with_a_submodule();
    let added = app.git(&["rev-parse", "HEAD"]);
    let id = jg_git::ObjectId::from_hex(added.as_bytes()).unwrap();
    let pinned = app.git(&["rev-parse", "HEAD:vendor/lib"]);

    let repo = app.repo();
    let changes = repo.changes(id).expect("changes");
    assert!(
        changes.iter().any(|c| c.path == "vendor/lib"),
        "{changes:?}"
    );

    let diff = repo.file_diff(id, "vendor/lib").expect("diff");
    assert!(
        diff.lines
            .iter()
            .any(|l| l.text() == format!("Subproject commit {pinned}")),
        "{:?}",
        diff.lines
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

/// Run git inside `dir`, as a test user, and hand back what it printed.
fn git_in(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Both sides of a rebase moved the submodule, to different commits. There is
/// no file to hold markers, so the conflict is the pointer — read from the
/// index, answered by picking a commit, and then the rebase goes on.
#[test]
fn a_submodule_both_sides_moved_is_resolved_by_picking_a_commit() {
    let (app, _upstream) = with_a_submodule();
    let inside = app.path().join("vendor/lib");

    // Two commits inside the submodule that neither contains the other.
    std::fs::write(inside.join("x.txt"), "x").unwrap();
    git_in(&inside, &["add", "."]);
    git_in(&inside, &["commit", "--quiet", "-m", "x"]);
    let x = git_in(&inside, &["rev-parse", "HEAD"]);
    git_in(&inside, &["checkout", "--quiet", "--detach", "HEAD~1"]);
    std::fs::write(inside.join("y.txt"), "y").unwrap();
    git_in(&inside, &["add", "."]);
    git_in(&inside, &["commit", "--quiet", "-m", "y"]);
    let y = git_in(&inside, &["rev-parse", "HEAD"]);

    // `other` points the submodule at x, `main` at y.
    app.git(&["checkout", "--quiet", "-b", "other"]);
    git_in(&inside, &["checkout", "--quiet", "--detach", &x]);
    app.git(&["add", "vendor/lib"]);
    app.git(&["commit", "--quiet", "-m", "lib to x"]);
    app.git(&["checkout", "--quiet", "main"]);
    git_in(&inside, &["checkout", "--quiet", "--detach", &y]);
    app.git(&["add", "vendor/lib"]);
    app.git(&["commit", "--quiet", "-m", "lib to y"]);

    app.try_git(&["rebase", "other"])
        .expect_err("the two pointers must collide");

    let repo = app.repo();
    assert!(
        repo.status()
            .expect("status")
            .conflicts()
            .any(|e| e.path == "vendor/lib"),
        "listed as conflicted, though the status does not look inside it"
    );
    let conflict = repo
        .submodule_conflict("vendor/lib")
        .expect("read")
        .expect("a submodule conflict");
    // In a rebase, stage 2 is what is being rebased onto.
    assert_eq!(conflict.ours.map(|id| id.to_string()), Some(x.clone()));
    assert_eq!(conflict.theirs.map(|id| id.to_string()), Some(y.clone()));
    assert!(conflict.base.is_some());
    assert!(
        repo.submodule_conflict("app one.txt")
            .expect("read")
            .is_none(),
        "an ordinary path is not one"
    );

    let checked_out = repo
        .take_submodule(
            "vendor/lib",
            jg_git::ObjectId::from_hex(y.as_bytes()).unwrap(),
        )
        .expect("take");
    assert!(checked_out, "y is there to check out");
    assert_eq!(git_in(&inside, &["rev-parse", "HEAD"]), y);
    assert!(
        !repo.status().expect("status").has_conflicts(),
        "the pointer is resolved"
    );

    repo.resume().expect("continue the rebase");
    assert_eq!(app.git(&["rev-parse", "HEAD:vendor/lib"]), y);
    assert!(
        repo.in_progress().expect("state").is_none(),
        "the rebase finished"
    );
}

// ------------------------------------------------------ acting on them ----

/// Let `git submodule` in `app` reach a submodule over the file transport,
/// which modern git refuses by default — see [`with_a_submodule`].
fn allow_file_transport(app: &Fixture) {
    app.git(&["config", "protocol.file.allow", "always"]);
}

/// A submodule that was never cloned is cloned by an update, at the commit
/// the superproject records.
#[test]
fn an_update_clones_a_submodule_that_is_not_there() {
    let (app, _upstream) = with_a_submodule();
    app.git(&["submodule", "deinit", "--force", "vendor/lib"]);
    allow_file_transport(&app);

    app.repo().submodule_update(&[]).expect("update");

    let subs = app.repo().submodules().expect("list");
    assert!(subs[0].cloned);
    assert_eq!(subs[0].checked_out, subs[0].recorded);
}

/// Updating from upstream takes the submodule past what is recorded here, to
/// its remote's latest — which then shows here as a move to commit.
#[test]
fn an_update_from_upstream_moves_past_the_recorded_commit() {
    let (app, upstream) = with_a_submodule();
    let newer = upstream.commit("lib two");
    // The fetch runs in the submodule, which reads its own config.
    app.git(&[
        "-C",
        "vendor/lib",
        "config",
        "protocol.file.allow",
        "always",
    ]);

    app.repo()
        .submodule_update_remote(&["vendor/lib".to_owned()])
        .expect("update from upstream");

    let subs = app.repo().submodules().expect("list");
    assert_eq!(
        subs[0].checked_out.map(|id| id.to_string()),
        Some(newer),
        "at upstream's tip"
    );
    assert!(subs[0].moved(), "and so moved from what is recorded");
}

/// Deinitializing refuses a submodule with work in it, unless told to throw
/// that work away.
#[test]
fn a_deinit_keeps_changes_unless_forced() {
    let (app, _upstream) = with_a_submodule();
    std::fs::write(app.path().join("vendor/lib/lib one.txt"), "edited").unwrap();
    let paths = ["vendor/lib".to_owned()];

    assert!(app.repo().submodule_deinit(&paths, false).is_err());
    assert!(app.repo().submodules().expect("list")[0].cloned);

    app.repo().submodule_deinit(&paths, true).expect("forced");
    assert!(!app.repo().submodules().expect("list")[0].cloned);
}

/// A sync copies the URL `.gitmodules` now gives into the configuration.
#[test]
fn a_sync_takes_the_url_from_gitmodules() {
    let (app, _upstream) = with_a_submodule();
    app.git(&[
        "config",
        "-f",
        ".gitmodules",
        "submodule.vendor/lib.url",
        "https://example.com/moved.git",
    ]);

    app.repo()
        .submodule_sync(&["vendor/lib".to_owned()])
        .expect("sync");

    assert_eq!(
        app.git(&["config", "submodule.vendor/lib.url"]),
        "https://example.com/moved.git"
    );
}

/// A submodule that cannot be reached is an error from the submodule half,
/// and leaves the repository that did come down where it is.
#[test]
fn a_submodule_that_cannot_be_reached_leaves_the_clone_alone() {
    let (app, _upstream) = with_a_submodule();
    app.git(&[
        "config",
        "-f",
        ".gitmodules",
        "submodule.vendor/lib.url",
        "file:///nowhere/at/all.git",
    ]);
    app.git(&["commit", "--quiet", "-am", "point it nowhere"]);
    app.git(&["submodule", "deinit", "--force", "vendor/lib"]);
    app.git(&["submodule", "sync"]);
    let lib_git = app.path().join(".git/modules/vendor/lib");
    let _ = std::fs::remove_dir_all(lib_git);

    let err = clone_submodules(app.path(), |_| {}, &AtomicBool::new(false))
        .expect_err("nothing there to clone");

    assert!(matches!(err, Error::Command { .. }), "got {err}");
    assert!(app.path().join(".git").exists());
}
