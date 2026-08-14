//! The write path: what is in the working tree, and changing it.
//!
//! Every assertion here is made against a repository built by the real `git`
//! binary, and then checked back through `git` itself where the point is that a
//! write landed — the layer is only useful if the two agree.

mod support;

use jg_git::{FileStatus, Repo};
use support::Fixture;

/// The entry for `path`, or a panic naming what was actually reported.
fn entry(repo: &Repo, path: &str) -> jg_git::StatusEntry {
    let status = repo.status().expect("status");
    status
        .entries
        .iter()
        .find(|e| e.path == path)
        .cloned()
        .unwrap_or_else(|| {
            let seen: Vec<_> = status.entries.iter().map(|e| e.path.as_str()).collect();
            panic!("no status entry for {path:?}; saw {seen:?}")
        })
}

// ---------------------------------------------------------------- status ----

#[test]
fn a_clean_worktree_reports_nothing() {
    let f = Fixture::empty();
    f.commit("one");

    let status = f.repo().status().expect("status");

    assert!(status.entries.is_empty(), "{:?}", status.entries);
    assert!(status.is_clean());
}

#[test]
fn an_untracked_file_is_reported_untracked() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("new.txt", "hello");

    let e = entry(&f.repo(), "new.txt");

    assert_eq!(e.worktree, FileStatus::Untracked);
    assert_eq!(e.index, FileStatus::Unmodified);
}

#[test]
fn an_edited_file_is_unstaged_until_it_is_staged() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("one.txt", "edited");
    let repo = f.repo();

    let before = entry(&repo, "one.txt");
    assert_eq!(before.worktree, FileStatus::Modified);
    assert_eq!(before.index, FileStatus::Unmodified);

    repo.stage(&["one.txt"]).expect("stage");

    let after = entry(&repo, "one.txt");
    assert_eq!(after.index, FileStatus::Modified);
    assert_eq!(after.worktree, FileStatus::Unmodified);
}

#[test]
fn a_file_edited_after_staging_is_in_both_halves() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("one.txt", "staged");
    let repo = f.repo();
    repo.stage(&["one.txt"]).expect("stage");
    f.write("one.txt", "and then some more");

    let status = repo.status().expect("status");

    assert_eq!(
        status.staged().map(|e| e.path.as_str()).collect::<Vec<_>>(),
        ["one.txt"]
    );
    assert_eq!(
        status
            .unstaged()
            .map(|e| e.path.as_str())
            .collect::<Vec<_>>(),
        ["one.txt"]
    );
}

#[test]
fn a_deletion_is_reported_on_the_side_it_happened() {
    let f = Fixture::empty();
    f.commit("one");
    f.remove("one.txt");
    let repo = f.repo();

    assert_eq!(entry(&repo, "one.txt").worktree, FileStatus::Deleted);

    repo.stage(&["one.txt"]).expect("stage the deletion");

    let staged = entry(&repo, "one.txt");
    assert_eq!(staged.index, FileStatus::Deleted);
    assert_eq!(staged.worktree, FileStatus::Unmodified);
}

#[test]
fn a_staged_addition_is_reported_added_not_untracked() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("new.txt", "hello");
    let repo = f.repo();
    repo.stage(&["new.txt"]).expect("stage");

    let e = entry(&repo, "new.txt");

    assert_eq!(e.index, FileStatus::Added);
    assert_eq!(e.worktree, FileStatus::Unmodified);
}

#[test]
fn a_rename_carries_the_path_it_came_from() {
    let f = Fixture::empty();
    f.write(
        "before.txt",
        "a file with enough content to be matched up\n"
            .repeat(4)
            .as_str(),
    );
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "add"]);
    f.git(&["mv", "before.txt", "after.txt"]);

    let e = entry(&f.repo(), "after.txt");

    assert_eq!(e.index, FileStatus::Renamed);
    assert_eq!(e.from.as_deref(), Some("before.txt"));
}

#[test]
fn ignored_files_are_not_reported() {
    let f = Fixture::empty();
    f.write(".gitignore", "*.log\n");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "ignore logs"]);
    f.write("noisy.log", "chatter");

    let status = f.repo().status().expect("status");

    assert!(status.is_clean(), "{:?}", status.entries);
}

#[test]
fn paths_with_awkward_characters_survive() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("a file with spaces.txt", "hello");
    f.write("quoted\"name.txt", "hello");

    let status = f.repo().status().expect("status");
    let paths: Vec<_> = status.entries.iter().map(|e| e.path.as_str()).collect();

    assert!(paths.contains(&"a file with spaces.txt"), "{paths:?}");
    assert!(paths.contains(&"quoted\"name.txt"), "{paths:?}");
}

#[test]
fn entries_come_back_sorted_by_path() {
    let f = Fixture::empty();
    f.commit("one");
    for name in ["zebra.txt", "apple.txt", "middle.txt"] {
        f.write(name, "hello");
    }

    let status = f.repo().status().expect("status");
    let paths: Vec<_> = status.entries.iter().map(|e| e.path.clone()).collect();
    let mut sorted = paths.clone();
    sorted.sort();

    assert_eq!(paths, sorted);
}

#[test]
fn a_conflicted_file_is_flagged_as_such() {
    let f = Fixture::empty();
    f.write("shared.txt", "base\n");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);

    f.git(&["checkout", "--quiet", "-b", "other"]);
    f.write("shared.txt", "theirs\n");
    f.git(&["commit", "--quiet", "-am", "theirs"]);

    f.git(&["checkout", "--quiet", "main"]);
    f.write("shared.txt", "ours\n");
    f.git(&["commit", "--quiet", "-am", "ours"]);
    f.try_git(&["merge", "other"])
        .expect_err("the merge must conflict");

    let status = f.repo().status().expect("status");
    let e = entry(&f.repo(), "shared.txt");

    assert!(e.conflicted);
    assert!(status.has_conflicts());
}

// ------------------------------------------------------ staging the tree ----

#[test]
fn unstaging_puts_a_change_back_in_the_working_tree() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("one.txt", "edited");
    let repo = f.repo();
    repo.stage(&["one.txt"]).expect("stage");

    repo.unstage(&["one.txt"]).expect("unstage");

    let e = entry(&repo, "one.txt");
    assert_eq!(e.index, FileStatus::Unmodified);
    assert_eq!(e.worktree, FileStatus::Modified);
    assert_eq!(
        f.read("one.txt"),
        "edited",
        "the file itself must not change"
    );
}

#[test]
fn unstaging_works_before_the_first_commit() {
    // `git reset HEAD -- path` has no HEAD to reset to on an unborn branch,
    // which is exactly the state a freshly cloned-and-initialised repository is
    // in when someone stages their first file.
    let f = Fixture::empty();
    f.write("first.txt", "hello");
    let repo = f.repo();
    repo.stage(&["first.txt"]).expect("stage");
    assert_eq!(entry(&repo, "first.txt").index, FileStatus::Added);

    repo.unstage(&["first.txt"]).expect("unstage");

    assert_eq!(entry(&repo, "first.txt").worktree, FileStatus::Untracked);
    assert!(f.exists("first.txt"));
}

#[test]
fn staging_one_path_leaves_the_others_alone() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("a.txt", "a");
    f.write("b.txt", "b");
    let repo = f.repo();

    repo.stage(&["a.txt"]).expect("stage");

    assert_eq!(entry(&repo, "a.txt").index, FileStatus::Added);
    assert_eq!(entry(&repo, "b.txt").worktree, FileStatus::Untracked);
}

#[test]
fn staging_everything_stages_every_path() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("a.txt", "a");
    f.write("nested/b.txt", "b");
    f.remove("one.txt");
    let repo = f.repo();

    repo.stage_all().expect("stage all");

    let status = repo.status().expect("status");
    assert!(status.unstaged().next().is_none(), "{:?}", status.entries);
    assert_eq!(status.staged().count(), 3);
}

#[test]
fn unstaging_everything_empties_the_staged_half() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("a.txt", "a");
    f.write("one.txt", "edited");
    let repo = f.repo();
    repo.stage_all().expect("stage all");

    repo.unstage_all().expect("unstage all");

    let status = repo.status().expect("status");
    assert!(status.staged().next().is_none(), "{:?}", status.entries);
    assert_eq!(status.unstaged().count(), 2);
}

#[test]
fn discarding_restores_a_tracked_file() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("one.txt", "edited");

    f.repo().discard(&["one.txt"]).expect("discard");

    assert_eq!(f.read("one.txt"), "one");
    assert!(f.repo().status().expect("status").is_clean());
}

#[test]
fn discarding_deletes_an_untracked_file() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("scratch.txt", "throwaway");

    f.repo().discard(&["scratch.txt"]).expect("discard");

    assert!(!f.exists("scratch.txt"));
}

#[test]
fn discarding_also_throws_away_what_was_staged() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("one.txt", "edited");
    let repo = f.repo();
    repo.stage(&["one.txt"]).expect("stage");

    repo.discard(&["one.txt"]).expect("discard");

    assert_eq!(f.read("one.txt"), "one");
    assert!(repo.status().expect("status").is_clean());
}

// --------------------------------------------------------------- commit ----

#[test]
fn committing_writes_the_staged_tree_and_returns_its_id() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("two.txt", "two");
    let repo = f.repo();
    repo.stage(&["two.txt"]).expect("stage");

    let id = repo.commit("add two", "").expect("commit");

    assert_eq!(f.git(&["rev-parse", "HEAD"]), id.to_string());
    assert_eq!(
        f.git(&["show", "--no-patch", "--format=%s", "HEAD"]),
        "add two"
    );
    assert!(repo.status().expect("status").is_clean());
}

#[test]
fn the_body_is_kept_a_paragraph_below_the_summary() {
    let f = Fixture::empty();
    f.write("a.txt", "a");
    let repo = f.repo();
    repo.stage_all().expect("stage");

    repo.commit("summary line", "Why this happened.\nAcross two lines.")
        .expect("commit");

    assert_eq!(
        f.git(&["show", "--no-patch", "--format=%s", "HEAD"]),
        "summary line"
    );
    assert_eq!(
        f.git(&["show", "--no-patch", "--format=%b", "HEAD"]),
        "Why this happened.\nAcross two lines."
    );
}

#[test]
fn committing_nothing_is_refused() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("loose.txt", "not staged");

    let err = f
        .repo()
        .commit("nothing to say", "")
        .expect_err("must refuse");

    assert!(
        matches!(err, jg_git::Error::NothingStaged),
        "expected NothingStaged, got {err:?}"
    );
    assert_eq!(f.git(&["rev-list", "--count", "HEAD"]), "1");
}

#[test]
fn an_empty_summary_is_refused() {
    let f = Fixture::empty();
    f.write("a.txt", "a");
    let repo = f.repo();
    repo.stage_all().expect("stage");

    let err = repo.commit("   ", "body only").expect_err("must refuse");

    assert!(
        matches!(err, jg_git::Error::EmptySummary),
        "expected EmptySummary, got {err:?}"
    );
}

#[test]
fn the_first_commit_can_be_made_on_an_unborn_branch() {
    let f = Fixture::empty();
    f.write("first.txt", "hello");
    let repo = f.repo();
    repo.stage_all().expect("stage");

    let id = repo.commit("first", "").expect("commit");

    assert_eq!(f.git(&["rev-parse", "HEAD"]), id.to_string());
    assert_eq!(repo.head().expect("head").branch.as_deref(), Some("main"));
}

// -------------------------------------------------- diffing what is open ----

#[test]
fn the_staged_diff_shows_what_will_be_committed() {
    let f = Fixture::empty();
    f.write("a.txt", "one\ntwo\nthree\n");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);
    f.write("a.txt", "one\nTWO\nthree\n");
    let repo = f.repo();
    repo.stage(&["a.txt"]).expect("stage");

    let diff = repo.staged_diff("a.txt").expect("staged diff");

    let added: Vec<_> = diff
        .lines
        .iter()
        .filter_map(|l| match l {
            jg_git::DiffLine::Added { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(added, ["TWO"]);
}

#[test]
fn the_worktree_diff_shows_what_will_not() {
    let f = Fixture::empty();
    f.write("a.txt", "one\ntwo\nthree\n");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);
    f.write("a.txt", "one\nSTAGED\nthree\n");
    let repo = f.repo();
    repo.stage(&["a.txt"]).expect("stage");
    f.write("a.txt", "one\nSTAGED\nLOOSE\n");

    let diff = repo.worktree_diff("a.txt").expect("worktree diff");

    let added: Vec<_> = diff
        .lines
        .iter()
        .filter_map(|l| match l {
            jg_git::DiffLine::Added { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        added,
        ["LOOSE"],
        "the staged edit belongs to the other half"
    );
}

#[test]
fn an_untracked_file_diffs_as_entirely_added() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("new.txt", "alpha\nbeta\n");

    let diff = f.repo().worktree_diff("new.txt").expect("worktree diff");

    let added: Vec<_> = diff
        .lines
        .iter()
        .filter_map(|l| match l {
            jg_git::DiffLine::Added { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(added, ["alpha", "beta"]);
}

#[test]
fn a_binary_file_is_reported_rather_than_rendered() {
    let f = Fixture::empty();
    f.commit("one");
    std::fs::write(f.path().join("blob.bin"), [0u8, 1, 2, 3]).expect("write");

    let diff = f.repo().worktree_diff("blob.bin").expect("worktree diff");

    assert!(diff.binary);
    assert!(diff.lines.is_empty());
}

// -------------------------------------------------------------- branches ----

#[test]
fn creating_a_branch_points_it_at_head() {
    let f = Fixture::empty();
    let head = f.commit("one");

    f.repo().create_branch("feature", None).expect("create");

    assert_eq!(f.git(&["rev-parse", "feature"]), head);
    assert_eq!(
        f.repo().head().expect("head").branch.as_deref(),
        Some("main"),
        "creating a branch must not check it out"
    );
}

#[test]
fn a_branch_can_start_somewhere_other_than_head() {
    let f = Fixture::empty();
    let first = f.commit("one");
    f.commit("two");

    f.repo()
        .create_branch("from-first", Some(&first))
        .expect("create");

    assert_eq!(f.git(&["rev-parse", "from-first"]), first);
}

#[test]
fn creating_a_branch_that_already_exists_fails() {
    let f = Fixture::empty();
    f.commit("one");
    let repo = f.repo();
    repo.create_branch("feature", None).expect("create");

    let err = repo
        .create_branch("feature", None)
        .expect_err("must refuse");

    assert!(matches!(err, jg_git::Error::Command { .. }), "{err:?}");
}

#[test]
fn checking_out_a_branch_moves_head() {
    let f = Fixture::empty();
    f.commit("one");
    let repo = f.repo();
    repo.create_branch("feature", None).expect("create");

    repo.checkout("feature").expect("checkout");

    assert_eq!(
        f.repo().head().expect("head").branch.as_deref(),
        Some("feature")
    );
}

#[test]
fn checking_out_a_commit_detaches_head() {
    let f = Fixture::empty();
    let first = f.commit("one");
    f.commit("two");

    f.repo().checkout(&first).expect("checkout");

    let head = f.repo().head().expect("head");
    assert_eq!(head.branch, None);
    assert_eq!(
        head.target.map(|id| id.to_string()).as_deref(),
        Some(first.as_str())
    );
}

#[test]
fn deleting_a_branch_removes_it() {
    let f = Fixture::empty();
    f.commit("one");
    let repo = f.repo();
    repo.create_branch("feature", None).expect("create");

    repo.delete_branch("feature", false).expect("delete");

    let names: Vec<_> = repo
        .refs()
        .expect("refs")
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert!(!names.contains(&"feature".to_owned()), "{names:?}");
}

#[test]
fn deleting_an_unmerged_branch_needs_force() {
    let f = Fixture::empty();
    f.commit("one");
    f.git(&["checkout", "--quiet", "-b", "feature"]);
    f.commit("only here");
    f.git(&["checkout", "--quiet", "main"]);
    let repo = f.repo();

    repo.delete_branch("feature", false)
        .expect_err("must refuse");
    repo.delete_branch("feature", true).expect("force delete");

    let names: Vec<_> = repo
        .refs()
        .expect("refs")
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert!(!names.contains(&"feature".to_owned()), "{names:?}");
}

// --------------------------------------------------------------- remotes ----

#[test]
fn remotes_are_listed_by_name() {
    let f = Fixture::empty();
    f.commit("one");
    let _remote = f.add_remote("origin");

    assert_eq!(f.repo().remotes().expect("remotes"), ["origin"]);
}

#[test]
fn pushing_puts_the_branch_on_the_remote() {
    let f = Fixture::empty();
    let head = f.commit("one");
    let remote = f.add_remote("origin");

    f.repo().push("origin", "main", true).expect("push");

    let out = std::process::Command::new("git")
        .args(["rev-parse", "main"])
        .current_dir(remote.path())
        .output()
        .expect("run git");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), head);
}

#[test]
fn fetching_brings_down_the_remote_branches() {
    let upstream = Fixture::empty();
    let head = upstream.commit("shared");
    let bare = upstream.add_remote("origin");
    upstream.repo().push("origin", "main", true).expect("push");

    let f = Fixture::empty();
    f.commit("local");
    f.git(&[
        "remote",
        "add",
        "origin",
        bare.path().to_str().expect("utf-8 path"),
    ]);

    f.repo().fetch("origin").expect("fetch");

    let remote_main = f
        .repo()
        .refs()
        .expect("refs")
        .into_iter()
        .find(|r| r.name == "origin/main")
        .expect("origin/main after fetch");
    assert_eq!(remote_main.target.to_string(), head);
}

#[test]
fn pulling_fast_forwards_rather_than_merging() {
    // Linear history is the house rule: a pull that cannot fast-forward should
    // stop and say so, not quietly write a merge commit.
    let upstream = Fixture::empty();
    upstream.commit("shared");
    let bare = upstream.add_remote("origin");
    upstream.repo().push("origin", "main", true).expect("push");

    let f = Fixture::empty();
    f.git(&[
        "remote",
        "add",
        "origin",
        bare.path().to_str().expect("utf-8 path"),
    ]);
    f.repo().fetch("origin").expect("fetch");
    f.git(&["checkout", "--quiet", "-b", "main", "origin/main"]);

    let ahead = upstream.commit("newer");
    upstream.repo().push("origin", "main", false).expect("push");

    f.repo().pull("origin", "main").expect("pull");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), ahead);

    // Now diverge, and the same pull must refuse.
    upstream.commit("theirs");
    upstream.repo().push("origin", "main", false).expect("push");
    f.commit("ours");

    let err = f
        .repo()
        .pull("origin", "main")
        .expect_err("must refuse to merge");
    assert!(matches!(err, jg_git::Error::Command { .. }), "{err:?}");
    assert_eq!(
        f.git(&["rev-list", "--count", "--merges", "HEAD"]),
        "0",
        "a merge commit must not have been written"
    );
}
