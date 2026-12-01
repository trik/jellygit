//! Putting work aside and getting it back.

mod support;

use jg_git::{Applied, StashScope};
use support::Fixture;

/// A repository with one commit and an edit waiting in the working tree.
fn dirty() -> Fixture {
    let f = Fixture::empty();
    f.write("tracked.txt", "original\n");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);
    f.write("tracked.txt", "edited\n");
    f
}

#[test]
fn stashing_puts_the_working_tree_back_and_records_it() {
    let f = dirty();
    let repo = f.repo();

    assert!(repo.stash_push("", StashScope::Tracked).expect("stash"));

    assert_eq!(f.read("tracked.txt"), "original\n", "the edit was put away");
    assert!(repo.status().expect("status").is_clean());
    assert_eq!(repo.stashes().expect("stashes").len(), 1);
}

#[test]
fn a_clean_tree_has_nothing_to_stash_and_says_so() {
    // git exits successfully having done nothing, which would otherwise read as
    // "your work is safely put away" when it is not.
    let f = Fixture::empty();
    f.commit("only");
    let repo = f.repo();

    assert!(!repo.stash_push("", StashScope::Tracked).expect("stash"));
    assert!(repo.stashes().expect("stashes").is_empty());
}

#[test]
fn stashes_come_back_newest_first_with_what_they_were_called() {
    let f = dirty();
    let repo = f.repo();
    repo.stash_push("first put away", StashScope::Tracked)
        .expect("stash");
    f.write("tracked.txt", "edited again\n");
    repo.stash_push("second put away", StashScope::Tracked)
        .expect("stash");

    let stashes = repo.stashes().expect("stashes");

    assert_eq!(stashes.len(), 2);
    assert_eq!(stashes[0].index, 0);
    assert_eq!(stashes[0].message, "second put away");
    assert_eq!(stashes[1].message, "first put away");
    assert_eq!(stashes[0].branch.as_deref(), Some("main"));
}

#[test]
fn an_unnamed_stash_still_says_where_it_came_from() {
    let f = dirty();
    let repo = f.repo();
    repo.stash_push("", StashScope::Tracked).expect("stash");

    let stashes = repo.stashes().expect("stashes");

    assert_eq!(stashes[0].branch.as_deref(), Some("main"));
    // git's own wording is `WIP on main: <hash> <summary>`; the branch is
    // carried separately, so what is left is the commit it was sitting on.
    assert!(stashes[0].message.contains("base"), "{:?}", stashes[0]);
}

#[test]
fn popping_brings_the_work_back_and_forgets_the_entry() {
    let f = dirty();
    let repo = f.repo();
    repo.stash_push("", StashScope::Tracked).expect("stash");

    assert_eq!(repo.stash_apply(0, true).expect("pop"), Applied::Clean);

    assert_eq!(f.read("tracked.txt"), "edited\n");
    assert!(repo.stashes().expect("stashes").is_empty());
}

#[test]
fn applying_brings_the_work_back_and_keeps_the_entry() {
    let f = dirty();
    let repo = f.repo();
    repo.stash_push("", StashScope::Tracked).expect("stash");

    assert_eq!(repo.stash_apply(0, false).expect("apply"), Applied::Clean);

    assert_eq!(f.read("tracked.txt"), "edited\n");
    assert_eq!(
        repo.stashes().expect("stashes").len(),
        1,
        "applying is the non-destructive one"
    );
}

#[test]
fn dropping_removes_only_the_one_named() {
    let f = dirty();
    let repo = f.repo();
    repo.stash_push("keep me", StashScope::Tracked)
        .expect("stash");
    f.write("tracked.txt", "edited again\n");
    repo.stash_push("drop me", StashScope::Tracked)
        .expect("stash");

    repo.stash_drop(0).expect("drop the newest");

    let left = repo.stashes().expect("stashes");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].message, "keep me");
    assert_eq!(left[0].index, 0, "the survivor is renumbered by git");
}

#[test]
fn untracked_files_are_left_where_they_are_unless_asked_for() {
    let f = dirty();
    f.write("new.txt", "untracked\n");
    let repo = f.repo();

    repo.stash_push("", StashScope::Tracked).expect("stash");
    assert!(f.exists("new.txt"), "an untracked file is not swept up");

    repo.stash_apply(0, true).expect("pop");
    repo.stash_push("", StashScope::WithUntracked)
        .expect("stash with untracked");
    assert!(!f.exists("new.txt"), "asked for, it goes too");

    repo.stash_apply(0, true).expect("pop");
    assert!(f.exists("new.txt"), "and comes back");
}

#[test]
fn a_stash_that_collides_leaves_the_conflict_to_resolve() {
    // Popping onto a file that has moved on is a real collision, and the entry
    // has to survive it: dropping the stash after a failed pop would destroy
    // the only copy of the work.
    let f = dirty();
    let repo = f.repo();
    repo.stash_push("", StashScope::Tracked).expect("stash");

    f.write("tracked.txt", "someone else got here first\n");
    f.git(&["commit", "--quiet", "-am", "conflicting change"]);

    assert_eq!(repo.stash_apply(0, true).expect("pop"), Applied::Conflicted);

    assert!(repo.status().expect("status").has_conflicts());
    assert_eq!(
        repo.stashes().expect("stashes").len(),
        1,
        "a stash that did not apply cleanly must not be dropped"
    );
    assert!(f.read("tracked.txt").contains("<<<<<<<"));
}

#[test]
fn stashing_from_a_detached_head_still_works() {
    let f = dirty();
    let head = f.git(&["rev-parse", "HEAD"]);
    f.git(&["checkout", "--quiet", &head]);
    let repo = f.repo();

    assert!(
        repo.stash_push("detached work", StashScope::Tracked)
            .expect("stash")
    );

    let stashes = repo.stashes().expect("stashes");
    assert_eq!(stashes.len(), 1);
    assert_eq!(stashes[0].message, "detached work");
}

/// A stash is shown as a commit is: by its own commit, against the one it was
/// made on. Its id is what the list hands over for that.
#[test]
fn a_stash_shows_what_it_put_away_like_a_commit() {
    let f = dirty();
    let repo = f.repo();
    assert!(
        repo.stash_push("half done", StashScope::Tracked)
            .expect("stash")
    );

    let stashes = repo.stashes().expect("stashes");
    let id = stashes[0].id.expect("an id");
    let changes = repo.changes(id).expect("changes");
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].path, "tracked.txt");

    let diff = repo.file_diff(id, "tracked.txt").expect("diff");
    let texts: Vec<&str> = diff.lines.iter().map(|l| l.text()).collect();
    assert!(
        texts.contains(&"original") && texts.contains(&"edited"),
        "{texts:?}"
    );
}

#[test]
fn stashing_only_what_is_staged_leaves_the_rest_in_place() {
    let f = dirty();
    f.write("staged.txt", "new and staged\n");
    f.git(&["add", "staged.txt"]);
    f.write("new.txt", "untracked\n");
    let repo = f.repo();

    assert!(repo.stash_push("", StashScope::Staged).expect("stash"));

    assert!(!f.exists("staged.txt"), "what was staged went");
    assert_eq!(f.read("tracked.txt"), "edited\n", "an unstaged edit stayed");
    assert!(f.exists("new.txt"), "an untracked file stayed");

    repo.stash_apply(0, true).expect("pop");
    assert_eq!(
        f.read("staged.txt"),
        "new and staged\n",
        "and it comes back"
    );
}

#[test]
fn with_nothing_staged_there_is_nothing_to_stash() {
    // Not "everything": a stash of no paths must not become a stash of all.
    let f = dirty();
    let repo = f.repo();

    assert!(!repo.stash_push("", StashScope::Staged).expect("stash"));
    assert_eq!(f.read("tracked.txt"), "edited\n");
    assert!(repo.stashes().expect("stashes").is_empty());
}
