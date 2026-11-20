//! What can be done to a commit that has been found: undo it, bring it here,
//! move the branch to it, name it.
//!
//! Revert and cherry-pick can collide, and a collision is not a failure — git
//! stops with the working tree half-applied and the Conflicts screen exists to
//! finish the job. Both are judged the same way [`Repo::integrate`] is, against
//! whether something was already in progress before the call.

mod support;

use jg_git::{Integrated, ObjectId, Reset};
use support::Fixture;

fn id(hex: &str) -> ObjectId {
    ObjectId::from_hex(hex.as_bytes()).expect("40 hex characters")
}

/// `file.txt` goes `one` → `two`, one commit each. Returns both ids.
fn two_versions(f: &Fixture) -> (ObjectId, ObjectId) {
    f.write("file.txt", "one\n");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "one"]);
    let first = id(&f.git(&["rev-parse", "HEAD"]));

    f.write("file.txt", "two\n");
    f.git(&["commit", "--quiet", "-am", "two"]);
    let second = id(&f.git(&["rev-parse", "HEAD"]));

    (first, second)
}

#[test]
fn reverting_a_commit_undoes_it_without_removing_it() {
    let f = Fixture::empty();
    let (_, second) = two_versions(&f);
    let repo = f.repo();

    assert_eq!(repo.revert(second).expect("revert"), Integrated::Done);

    assert_eq!(f.read("file.txt"), "one\n", "the change is undone");
    assert_eq!(
        f.git(&["rev-list", "--count", "HEAD"]),
        "3",
        "by a third commit, not by losing the second"
    );
    assert!(f.git(&["log", "-1", "--format=%s"]).starts_with("Revert"));
}

#[test]
fn a_revert_that_collides_stops_rather_than_failing() {
    let f = Fixture::empty();
    let (_, second) = two_versions(&f);
    // The line the revert wants to put back has moved on again since.
    f.write("file.txt", "three\n");
    f.git(&["commit", "--quiet", "-am", "three"]);
    let repo = f.repo();

    assert_eq!(repo.revert(second).expect("revert"), Integrated::Stopped);

    let state = repo.in_progress().expect("in progress").expect("stopped");
    assert_eq!(state.operation.label(), "revert");
    assert!(repo.status().expect("status").has_conflicts());
}

#[test]
fn reverting_a_merge_undoes_what_it_merged_in() {
    let f = Fixture::empty();
    f.commit("base");

    f.git(&["checkout", "--quiet", "-b", "other"]);
    f.commit("side");
    f.git(&["checkout", "--quiet", "main"]);
    f.commit("mainline");
    f.git(&["merge", "--quiet", "--no-ff", "-m", "merge other", "other"]);
    let merge = id(&f.git(&["rev-parse", "HEAD"]));

    // A merge has two parents, so git refuses to revert one without being told
    // which side to keep. There is only one answer a history view can mean.
    assert_eq!(f.repo().revert(merge).expect("revert"), Integrated::Done);

    assert!(!f.exists("side.txt"), "the merged-in side is undone");
    assert!(f.exists("mainline.txt"), "the branch's own work is left");
}

#[test]
fn cherry_picking_brings_a_commit_onto_this_branch() {
    let f = Fixture::empty();
    f.commit("base");
    f.git(&["checkout", "--quiet", "-b", "other"]);
    let wanted = id(&f.commit("wanted"));
    f.git(&["checkout", "--quiet", "main"]);
    let repo = f.repo();

    assert_eq!(
        repo.cherry_pick(wanted).expect("cherry-pick"),
        Integrated::Done
    );

    assert!(f.exists("wanted.txt"));
    assert_eq!(
        f.git(&["log", "-1", "--format=%s"]),
        "wanted",
        "the message comes with it"
    );
}

#[test]
fn a_cherry_pick_that_collides_stops_rather_than_failing() {
    let f = Fixture::empty();
    f.diverged();
    let theirs = id(&f.git(&["rev-parse", "other"]));
    let repo = f.repo();

    assert_eq!(
        repo.cherry_pick(theirs).expect("cherry-pick"),
        Integrated::Stopped
    );

    let state = repo.in_progress().expect("in progress").expect("stopped");
    assert_eq!(state.operation.label(), "cherry-pick");
    assert!(repo.status().expect("status").has_conflicts());
}

#[test]
fn a_soft_reset_moves_the_branch_and_leaves_the_change_staged() {
    let f = Fixture::empty();
    let (first, _) = two_versions(&f);
    let repo = f.repo();

    repo.reset(first, Reset::Soft).expect("reset");

    assert_eq!(f.git(&["rev-parse", "HEAD"]), first.to_string());
    assert_eq!(f.read("file.txt"), "two\n", "the work is still there");
    let status = repo.status().expect("status");
    assert_eq!(status.staged().count(), 1, "and still staged");
    assert_eq!(status.unstaged().count(), 0);
}

#[test]
fn a_mixed_reset_leaves_the_change_but_takes_it_out_of_the_index() {
    let f = Fixture::empty();
    let (first, _) = two_versions(&f);
    let repo = f.repo();

    repo.reset(first, Reset::Mixed).expect("reset");

    assert_eq!(f.read("file.txt"), "two\n");
    let status = repo.status().expect("status");
    assert_eq!(status.staged().count(), 0);
    assert_eq!(status.unstaged().count(), 1);
}

#[test]
fn a_hard_reset_takes_the_change_away_altogether() {
    let f = Fixture::empty();
    let (first, _) = two_versions(&f);
    let repo = f.repo();

    repo.reset(first, Reset::Hard).expect("reset");

    assert_eq!(f.read("file.txt"), "one\n");
    assert!(repo.status().expect("status").is_clean());
}

#[test]
fn a_lightweight_tag_names_a_commit() {
    let f = Fixture::empty();
    let head = id(&f.commit("one"));
    let repo = f.repo();

    repo.create_tag("v1.0.0", head, None).expect("tag");

    let tags = tags(&repo);
    assert_eq!(tags, [("v1.0.0".to_owned(), head)]);
    assert_eq!(
        f.git(&["cat-file", "-t", "v1.0.0"]),
        "commit",
        "a lightweight tag points straight at the commit"
    );
}

#[test]
fn an_annotated_tag_carries_its_message_and_still_points_at_the_commit() {
    let f = Fixture::empty();
    let head = id(&f.commit("one"));
    let repo = f.repo();

    repo.create_tag("v1.0.0", head, Some("first release"))
        .expect("tag");

    assert_eq!(
        f.git(&["cat-file", "-t", "v1.0.0"]),
        "tag",
        "a message makes it a tag object of its own"
    );
    assert_eq!(
        f.git(&["tag", "-l", "--format=%(contents:subject)", "v1.0.0"]),
        "first release"
    );
    assert_eq!(
        tags(&repo),
        [("v1.0.0".to_owned(), head)],
        "peeled, so it still lands on a row"
    );
}

#[test]
fn a_tag_can_name_a_commit_that_is_not_checked_out() {
    let f = Fixture::empty();
    let first = id(&f.commit("one"));
    f.commit("two");
    let repo = f.repo();

    repo.create_tag("v0.1.0", first, None).expect("tag");

    assert_eq!(tags(&repo), [("v0.1.0".to_owned(), first)]);
}

#[test]
fn a_tag_can_be_deleted() {
    let f = Fixture::empty();
    let head = id(&f.commit("one"));
    let repo = f.repo();
    repo.create_tag("v1.0.0", head, None).expect("tag");

    repo.delete_tag("v1.0.0").expect("delete");

    assert!(tags(&repo).is_empty());
}

#[test]
fn a_name_already_taken_is_refused_rather_than_moved() {
    let f = Fixture::empty();
    let first = id(&f.commit("one"));
    let second = id(&f.commit("two"));
    let repo = f.repo();
    repo.create_tag("v1.0.0", first, None).expect("tag");

    assert!(
        repo.create_tag("v1.0.0", second, None).is_err(),
        "moving a tag someone may already have fetched is not something to do \
         by accident"
    );
    assert_eq!(tags(&repo), [("v1.0.0".to_owned(), first)]);
}

#[test]
fn checking_out_a_commit_detaches_head() {
    let f = Fixture::empty();
    let first = id(&f.commit("one"));
    f.commit("two");
    let repo = f.repo();

    repo.checkout(&first.to_string()).expect("checkout");

    let head = repo.head().expect("head");
    assert_eq!(head.branch, None, "no branch is checked out");
    assert_eq!(head.target, Some(first));
}

/// Every tag the repository has, with the commit it lands on.
fn tags(repo: &jg_git::Repo) -> Vec<(String, ObjectId)> {
    repo.refs()
        .expect("refs")
        .into_iter()
        .filter(|r| r.kind == jg_git::RefKind::Tag)
        .map(|r| (r.name, r.target))
        .collect()
}

/// Every commit's subject on the checked-out branch, newest first.
fn subjects(f: &Fixture) -> Vec<String> {
    f.git(&["log", "--format=%s"])
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn rewording_head_changes_only_its_message() {
    let f = Fixture::empty();
    f.commit("one");
    f.git(&[
        "commit",
        "--quiet",
        "--amend",
        "--allow-empty",
        "--date=2001-02-03T04:05:06+0100",
        "-m",
        "two",
    ]);
    let old = f.git(&["rev-parse", "HEAD"]);
    // Work in progress, which a reword must not touch.
    f.write("one.txt", "edited");

    let out = f
        .repo()
        .reword(id(&old), "two, better", "with a body")
        .expect("reword");

    assert_eq!(out, Integrated::Done);
    assert_eq!(
        f.git(&["log", "-1", "--format=%B"]).trim(),
        "two, better\n\nwith a body"
    );
    for what in ["%T", "%an %ae %ad"] {
        assert_eq!(
            f.git(&["log", "-1", &format!("--format={what}"), "HEAD"]),
            f.git(&["log", "-1", &format!("--format={what}"), &old]),
            "{what} must be what it was"
        );
    }
    assert_eq!(
        f.read("one.txt"),
        "edited",
        "the working tree is left alone"
    );
    assert_eq!(
        f.git(&["rev-parse", "--abbrev-ref", "HEAD"]),
        "main",
        "still on the branch"
    );
}

#[test]
fn rewording_an_older_commit_replays_the_ones_after_it() {
    let f = Fixture::empty();
    f.commit("one");
    let middle = f.commit("two");
    f.commit("three");
    let tree = f.git(&["rev-parse", "HEAD^{tree}"]);
    f.write("one.txt", "work in progress");

    let out = f
        .repo()
        .reword(id(&middle), "two, better", "")
        .expect("reword");

    assert_eq!(out, Integrated::Done);
    assert_eq!(subjects(&f), ["three", "two, better", "one"]);
    assert_eq!(
        f.git(&["rev-parse", "HEAD^{tree}"]),
        tree,
        "the files are as they were"
    );
    assert_eq!(
        f.read("one.txt"),
        "work in progress",
        "stashed and put back"
    );
    assert_eq!(f.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
}

#[test]
fn rewording_below_a_merge_keeps_the_merge() {
    let f = Fixture::empty();
    let base = f.commit("base");
    f.git(&["checkout", "--quiet", "-b", "side"]);
    f.commit("on side");
    f.git(&["checkout", "--quiet", "main"]);
    f.commit("on main");
    f.git(&["merge", "--quiet", "--no-ff", "-m", "merge side", "side"]);

    f.repo()
        .reword(id(&base), "base, better", "")
        .expect("reword");

    assert_eq!(
        f.git(&["log", "-1", "--format=%P"]).split(' ').count(),
        2,
        "the merge is still a merge"
    );
    assert!(subjects(&f).contains(&"base, better".to_owned()));
    assert!(!subjects(&f).contains(&"base".to_owned()));
}

#[test]
fn a_commit_on_another_branch_cannot_be_reworded() {
    let f = Fixture::empty();
    f.commit("one");
    f.git(&["checkout", "--quiet", "-b", "side"]);
    let elsewhere = f.commit("only on side");
    f.git(&["checkout", "--quiet", "main"]);

    let refused = f.repo().reword(id(&elsewhere), "new", "");

    assert!(
        matches!(refused, Err(jg_git::Error::NotOnBranch)),
        "{refused:?}"
    );
    assert_eq!(f.git(&["log", "-1", "--format=%s", "side"]), "only on side");
}

#[test]
fn a_reword_needs_a_summary() {
    let f = Fixture::empty();
    let head = f.commit("one");

    let refused = f.repo().reword(id(&head), "   ", "a body");

    assert!(
        matches!(refused, Err(jg_git::Error::EmptySummary)),
        "{refused:?}"
    );
    assert_eq!(subjects(&f), ["one"]);
}
