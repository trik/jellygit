//! Conflicts, against repositories the real `git` binary actually stopped in.
//!
//! The parser is unit-tested against text in `src/conflict.rs`. What is checked
//! here is the part that text cannot check: that git writes what the parser
//! expects, that the state files say what they are read to say, and that a
//! resolution is one git itself will then accept.

mod support;

use jg_git::{Operation, Take};
use support::Fixture;

/// A repository stopped in a conflicting merge of `other` into `main`.
fn merging() -> Fixture {
    let f = Fixture::empty();
    f.diverged();
    f.try_git(&["merge", "other"])
        .expect_err("the merge must conflict");
    f
}

// ------------------------------------------------------ what is going on ----

#[test]
fn a_clean_repository_has_nothing_in_progress() {
    let f = Fixture::empty();
    f.commit("one");

    assert_eq!(f.repo().in_progress().expect("state"), None);
}

#[test]
fn a_stopped_merge_is_reported_as_a_merge() {
    let f = merging();

    let state = f.repo().in_progress().expect("state").expect("a merge");

    assert_eq!(state.operation, Operation::Merge);
    assert!(
        state
            .incoming
            .as_deref()
            .unwrap_or_default()
            .contains("other"),
        "expected the other side to be named, got {:?}",
        state.incoming
    );
}

#[test]
fn a_stopped_rebase_is_reported_with_where_it_got_to() {
    let f = Fixture::empty();
    f.diverged();
    f.try_git(&["rebase", "other"])
        .expect_err("the rebase must conflict");

    let state = f.repo().in_progress().expect("state").expect("a rebase");

    assert_eq!(state.operation, Operation::Rebase);
    assert_eq!(state.incoming.as_deref(), Some("main"));
    let (applied, total) = state.progress.expect("progress through the rebase");
    assert_eq!((applied, total), (1, 1));
}

#[test]
fn a_conflicted_file_is_flagged_in_the_status_too() {
    let f = merging();

    let status = f.repo().status().expect("status");

    assert!(status.has_conflicts());
    assert_eq!(
        status
            .conflicts()
            .map(|e| e.path.as_str())
            .collect::<Vec<_>>(),
        ["shared.txt"]
    );
}

// ------------------------------------------------------------- resolving ----

#[test]
fn the_markers_git_wrote_parse_into_both_sides() {
    let f = merging();

    let file = f
        .repo()
        .conflict("shared.txt")
        .expect("read")
        .expect("markers");
    let hunk = file.hunks().next().expect("one hunk");

    assert_eq!(file.hunk_count(), 1);
    assert_eq!(hunk.ours, ["ours"]);
    assert_eq!(hunk.theirs, ["theirs"]);
    assert_eq!(hunk.ours_label, "HEAD");
    assert_eq!(hunk.theirs_label, "other");
}

#[test]
fn a_file_with_no_conflict_has_no_markers_to_read() {
    let f = merging();

    assert_eq!(f.repo().conflict("quiet.txt").expect("read"), None);
}

#[test]
fn resolving_every_hunk_writes_the_file_and_stages_it() {
    let f = merging();
    let repo = f.repo();

    // Taking both, rather than ours: keeping our side alone would leave the
    // file byte-identical to HEAD, and then "nothing staged" would be correct
    // for the wrong reason and prove nothing about staging.
    let done = repo
        .resolve("shared.txt", &[Some(Take::Both)])
        .expect("resolve");

    assert!(done);
    assert_eq!(f.read("shared.txt"), "top\nours\ntheirs\nbottom\n");
    let status = repo.status().expect("status");
    assert!(!status.has_conflicts(), "{:?}", status.entries);
    assert_eq!(
        status.staged().map(|e| e.path.as_str()).collect::<Vec<_>>(),
        ["shared.txt"]
    );
}

#[test]
fn taking_our_side_leaves_the_file_as_it_was() {
    let f = merging();
    let repo = f.repo();

    repo.resolve("shared.txt", &[Some(Take::Ours)])
        .expect("resolve");

    assert_eq!(f.read("shared.txt"), "top\nours\nbottom\n");
    assert!(!repo.status().expect("status").has_conflicts());
}

/// A file with a hunk still unanswered must stay unmerged in git's eyes, or a
/// half-finished resolution could be committed.
#[test]
fn leaving_a_hunk_unanswered_does_not_stage_the_file() {
    // The two changes are held well apart: git coalesces conflicting regions
    // that are only a line or two from each other into a single hunk, and this
    // test is about a file with two of them.
    let gap = "unchanged\n".repeat(20);
    let file = |a: &str, b: &str| format!("first\n{a}\n{gap}second\n{b}\nlast\n");

    let f = Fixture::empty();
    f.write("shared.txt", &file("base a", "base b"));
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);
    f.git(&["checkout", "--quiet", "-b", "other"]);
    f.write("shared.txt", &file("THEIRS A", "THEIRS B"));
    f.git(&["commit", "--quiet", "-am", "theirs"]);
    f.git(&["checkout", "--quiet", "main"]);
    f.write("shared.txt", &file("OURS A", "OURS B"));
    f.git(&["commit", "--quiet", "-am", "ours"]);
    f.try_git(&["merge", "other"]).expect_err("must conflict");

    let repo = f.repo();
    assert_eq!(
        repo.conflict("shared.txt")
            .expect("read")
            .expect("markers")
            .hunk_count(),
        2
    );

    let done = repo
        .resolve("shared.txt", &[Some(Take::Ours), None])
        .expect("resolve");

    assert!(!done);
    assert!(f.read("shared.txt").contains("<<<<<<<"));
    assert!(repo.status().expect("status").has_conflicts());
}

#[test]
fn resolving_a_path_that_is_not_conflicted_is_refused() {
    let f = merging();

    let err = f.repo().resolve("quiet.txt", &[]).expect_err("must refuse");

    assert!(matches!(err, jg_git::Error::NotConflicted(_)), "{err:?}");
}

/// A binary file has no markers to choose between, so the whole side is taken.
#[test]
fn a_whole_side_can_be_taken_for_a_file_with_no_markers() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("blob.bin"), [0u8, 1, 2, 3]).expect("write");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);
    f.git(&["checkout", "--quiet", "-b", "other"]);
    std::fs::write(f.path().join("blob.bin"), [0u8, 9, 9, 9]).expect("write");
    f.git(&["commit", "--quiet", "-am", "theirs"]);
    f.git(&["checkout", "--quiet", "main"]);
    std::fs::write(f.path().join("blob.bin"), [0u8, 5, 5, 5]).expect("write");
    f.git(&["commit", "--quiet", "-am", "ours"]);
    f.try_git(&["merge", "other"]).expect_err("must conflict");

    let repo = f.repo();
    assert_eq!(repo.conflict("blob.bin").expect("read"), None);

    repo.take_file("blob.bin", Take::Theirs)
        .expect("take theirs");

    assert_eq!(
        std::fs::read(f.path().join("blob.bin")).expect("read"),
        [0u8, 9, 9, 9]
    );
    assert!(!repo.status().expect("status").has_conflicts());
}

// -------------------------------------------------------- getting out of ----

#[test]
fn aborting_puts_the_repository_back() {
    let f = merging();
    let repo = f.repo();

    repo.abort().expect("abort");

    assert_eq!(repo.in_progress().expect("state"), None);
    assert_eq!(f.read("shared.txt"), "top\nours\nbottom\n");
    assert!(repo.status().expect("status").is_clean());
}

#[test]
fn resuming_after_resolving_finishes_the_merge() {
    let f = merging();
    let repo = f.repo();
    repo.resolve("shared.txt", &[Some(Take::Both)])
        .expect("resolve");

    repo.resume().expect("continue the merge");

    assert_eq!(repo.in_progress().expect("state"), None);
    assert!(repo.status().expect("status").is_clean());
    assert_eq!(
        f.git(&["rev-list", "--count", "--merges", "HEAD"]),
        "1",
        "the merge commit must have been written"
    );
}

#[test]
fn resuming_a_rebase_finishes_it_too() {
    let f = Fixture::empty();
    f.diverged();
    f.try_git(&["rebase", "other"])
        .expect_err("the rebase must conflict");
    let repo = f.repo();
    repo.resolve("shared.txt", &[Some(Take::Ours)])
        .expect("resolve");

    repo.resume().expect("continue the rebase");

    assert_eq!(repo.in_progress().expect("state"), None);
    assert_eq!(
        f.git(&["rev-list", "--count", "--merges", "HEAD"]),
        "0",
        "a rebase must not leave a merge commit"
    );
    assert_eq!(f.git(&["branch", "--show-current"]), "main");
}

#[test]
fn there_is_nothing_to_abort_or_resume_when_nothing_is_in_progress() {
    let f = Fixture::empty();
    f.commit("one");
    let repo = f.repo();

    assert!(matches!(
        repo.abort().expect_err("must refuse"),
        jg_git::Error::NothingInProgress
    ));
    assert!(matches!(
        repo.resume().expect_err("must refuse"),
        jg_git::Error::NothingInProgress
    ));
}
