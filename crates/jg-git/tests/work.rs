//! The write path: what is in the working tree, and changing it.
//!
//! Every assertion here is made against a repository built by the real `git`
//! binary, and then checked back through `git` itself where the point is that a
//! write landed — the layer is only useful if the two agree.

mod support;

use jg_git::{FileStatus, Integrate, Integrated, Pulled, Pushed, Repo};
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
    f.write("it's [odd] & awkward.txt", "hello");

    let paths = listed(&f);

    assert!(
        paths.contains(&"a file with spaces.txt".to_owned()),
        "{paths:?}"
    );
    assert!(
        paths.contains(&"it's [odd] & awkward.txt".to_owned()),
        "{paths:?}"
    );
}

/// A quote is the character that breaks a naive unquoting of git's output, so
/// it is worth its own case — but Windows forbids it in a filename, where the
/// file therefore cannot exist to be misparsed.
#[cfg(not(windows))]
#[test]
fn a_quote_in_a_path_survives() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("quoted\"name.txt", "hello");

    let paths = listed(&f);

    assert!(paths.contains(&"quoted\"name.txt".to_owned()), "{paths:?}");
}

/// Every path the status reports.
fn listed(f: &Fixture) -> Vec<String> {
    f.repo()
        .status()
        .expect("status")
        .entries
        .iter()
        .map(|e| e.path.clone())
        .collect()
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

/// A fixture with `team/topic` on `origin` only, a commit past `main`.
fn with_a_remote_branch(f: &Fixture) -> (tempfile::TempDir, String) {
    f.commit("one");
    let origin = f.add_remote("origin");
    f.git(&["checkout", "--quiet", "-b", "team/topic"]);
    let tip = f.commit("two");
    f.git(&["push", "--quiet", "origin", "team/topic"]);
    f.git(&["checkout", "--quiet", "main"]);
    f.git(&["branch", "--quiet", "-D", "team/topic"]);
    (origin, tip)
}

/// Picking `origin/team/topic` lands on a branch, not a detached `HEAD`:
/// a new `team/topic`, tracking it.
#[test]
fn checking_out_a_remote_branch_makes_a_local_one_that_tracks_it() {
    let f = Fixture::empty();
    let (_origin, tip) = with_a_remote_branch(&f);

    let done = f
        .repo()
        .checkout_remote("origin/team/topic")
        .expect("checkout");

    assert_eq!(done.branch, "team/topic");
    assert!(done.created);
    let head = f.repo().head().expect("head");
    assert_eq!(head.branch.as_deref(), Some("team/topic"));
    assert_eq!(head.target.map(|id| id.to_string()), Some(tip));
    assert_eq!(
        f.git(&["rev-parse", "--abbrev-ref", "team/topic@{upstream}"]),
        "origin/team/topic"
    );
}

/// With a local branch of that name already, that is the one checked out,
/// where it is: nothing is made or moved.
#[test]
fn checking_out_a_remote_branch_uses_the_local_one_already_there() {
    let f = Fixture::empty();
    let (_origin, _tip) = with_a_remote_branch(&f);
    let main = f.git(&["rev-parse", "main"]);
    f.git(&["branch", "--quiet", "team/topic", "main"]);

    let done = f
        .repo()
        .checkout_remote("origin/team/topic")
        .expect("checkout");

    assert!(!done.created);
    let head = f.repo().head().expect("head");
    assert_eq!(head.branch.as_deref(), Some("team/topic"));
    assert_eq!(head.target.map(|id| id.to_string()), Some(main));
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
fn a_remote_configured_since_opening_is_seen_after_a_reload() {
    // Configuration is read once, when the repository is opened, so a long-
    // lived handle goes stale the moment a remote is added or dropped in a
    // terminal. Refs are re-read on every call and so never show this.
    let f = Fixture::empty();
    f.commit("one");
    let _origin = f.add_remote("origin");
    let mut repo = f.repo();
    assert_eq!(repo.remotes().expect("remotes"), ["origin"]);

    let _fork = f.add_remote("fork");
    assert_eq!(
        repo.remotes().expect("remotes"),
        ["origin"],
        "a handle opened beforehand cannot be expected to have noticed by itself"
    );

    repo.reload().expect("reload");

    assert_eq!(repo.remotes().expect("remotes"), ["fork", "origin"]);
}

#[test]
fn a_reload_notices_a_remote_that_has_gone() {
    let f = Fixture::empty();
    f.commit("one");
    let _origin = f.add_remote("origin");
    let _fork = f.add_remote("fork");
    let mut repo = f.repo();

    f.git(&["remote", "remove", "fork"]);
    repo.reload().expect("reload");

    assert_eq!(repo.remotes().expect("remotes"), ["origin"]);
    assert_eq!(repo.default_remote().as_deref(), Some("origin"));
}

#[test]
fn a_remote_can_be_added() {
    let f = Fixture::empty();
    f.commit("one");
    let mut repo = f.repo();

    repo.remote_add("fork", "https://example.invalid/fork.git")
        .expect("add");
    repo.reload().expect("reload");

    assert_eq!(repo.remotes().expect("remotes"), ["fork"]);
    assert_eq!(
        f.git(&["remote", "get-url", "fork"]),
        "https://example.invalid/fork.git"
    );
}

/// git refuses, and the refusal is the answer — a name already taken must not
/// quietly become a change of URL.
#[test]
fn adding_a_remote_that_is_already_there_fails() {
    let f = Fixture::empty();
    f.commit("one");
    let _origin = f.add_remote("origin");
    let repo = f.repo();

    let err = repo
        .remote_add("origin", "https://example.invalid/other.git")
        .expect_err("must refuse");

    assert!(matches!(err, jg_git::Error::Command { .. }), "{err:?}");
}

#[test]
fn a_remotes_url_can_be_changed() {
    let f = Fixture::empty();
    f.commit("one");
    let _origin = f.add_remote("origin");
    let repo = f.repo();

    repo.remote_set_url("origin", "https://example.invalid/moved.git")
        .expect("set-url");

    assert_eq!(
        f.git(&["remote", "get-url", "origin"]),
        "https://example.invalid/moved.git"
    );
}

/// What the dialog puts in the box before it is edited.
#[test]
fn a_remotes_url_is_read_back() {
    let f = Fixture::empty();
    f.commit("one");
    let _origin = f.add_remote("origin");
    let repo = f.repo();

    let url = repo.remote_url("origin").expect("a url");

    assert!(url.ends_with(char::is_alphanumeric), "{url}");
    assert_eq!(repo.remote_url("nowhere"), None);
}

/// Renaming takes the remote-tracking branches with it, which is the reason to
/// go through git rather than rewrite the config.
#[test]
fn a_remote_can_be_renamed_and_its_branches_follow() {
    let f = Fixture::empty();
    f.commit("one");
    let _origin = f.add_remote("origin");
    f.git(&["push", "--quiet", "-u", "origin", "main"]);
    let mut repo = f.repo();

    repo.remote_rename("origin", "upstream").expect("rename");
    repo.reload().expect("reload");

    assert_eq!(repo.remotes().expect("remotes"), ["upstream"]);
    let names: Vec<String> = repo
        .refs()
        .expect("refs")
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert!(names.contains(&"upstream/main".to_owned()), "{names:?}");
    assert!(!names.contains(&"origin/main".to_owned()), "{names:?}");
}

#[test]
fn removing_a_remote_takes_its_branches_with_it() {
    let f = Fixture::empty();
    f.commit("one");
    let _origin = f.add_remote("origin");
    f.git(&["push", "--quiet", "-u", "origin", "main"]);
    let mut repo = f.repo();

    repo.remote_remove("origin").expect("remove");
    repo.reload().expect("reload");

    assert!(repo.remotes().expect("remotes").is_empty());
    let names: Vec<String> = repo
        .refs()
        .expect("refs")
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert!(!names.contains(&"origin/main".to_owned()), "{names:?}");
}

#[test]
fn removing_a_remote_that_is_not_there_fails() {
    let f = Fixture::empty();
    f.commit("one");
    let repo = f.repo();

    let err = repo.remote_remove("nowhere").expect_err("must refuse");

    assert!(matches!(err, jg_git::Error::Command { .. }), "{err:?}");
}

#[test]
fn a_repository_without_remotes_has_no_default() {
    let f = Fixture::empty();
    f.commit("one");

    assert_eq!(f.repo().default_remote(), None);
}

#[test]
fn the_only_remote_is_the_default_whatever_it_is_called() {
    let f = Fixture::empty();
    f.commit("one");
    let _remote = f.add_remote("upstream");

    assert_eq!(f.repo().default_remote().as_deref(), Some("upstream"));
}

#[test]
fn origin_is_the_default_among_several() {
    // The point of the test is that this is not the first name in any order
    // the names might arrive in: `alpha` sorts first and `zulu` was added last.
    let f = Fixture::empty();
    f.commit("one");
    let _alpha = f.add_remote("alpha");
    let _origin = f.add_remote("origin");
    let _zulu = f.add_remote("zulu");

    assert_eq!(f.repo().default_remote().as_deref(), Some("origin"));
}

#[test]
fn the_branchs_own_upstream_beats_origin() {
    // A branch tracking a fork is acting on the fork, whatever else is
    // configured — which is what `git push` with no arguments would do too.
    let f = Fixture::empty();
    f.commit("one");
    let _origin = f.add_remote("origin");
    let _fork = f.add_remote("fork");
    f.repo().push("fork", "main", true).expect("push");

    assert_eq!(f.repo().default_remote().as_deref(), Some("fork"));
}

#[test]
fn a_detached_head_still_has_a_default() {
    // There is no branch to read a configured upstream from, but there is
    // still only one place the buttons could sensibly act on.
    let f = Fixture::empty();
    let head = f.commit("one");
    f.commit("two");
    let _origin = f.add_remote("origin");
    f.repo().checkout(&head).expect("checkout");

    assert_eq!(f.repo().default_remote().as_deref(), Some("origin"));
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

/// The commit `branch` is at in the bare repository `remote`.
fn tip(remote: &tempfile::TempDir, branch: &str) -> String {
    let out = std::process::Command::new("git")
        .args(["rev-parse", branch])
        .current_dir(remote.path())
        .output()
        .expect("run git");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn a_push_that_would_drop_remote_commits_is_rejected_not_an_error() {
    let f = Fixture::empty();
    f.commit("one");
    let pushed = f.commit("two");
    let remote = f.add_remote("origin");
    f.repo().push("origin", "main", true).expect("push");

    // Rewritten, as a rebase or an amend leaves it.
    f.git(&["reset", "--hard", "HEAD~1"]);
    f.commit("two, again");

    let outcome = f.repo().push("origin", "main", true).expect("push");
    assert_eq!(outcome, Pushed::Rejected);
    assert_eq!(tip(&remote, "main"), pushed, "nothing was written");
}

#[test]
fn a_forced_push_replaces_what_was_fetched() {
    let f = Fixture::empty();
    f.commit("one");
    f.commit("two");
    let remote = f.add_remote("origin");
    f.repo().push("origin", "main", true).expect("push");
    f.git(&["reset", "--hard", "HEAD~1"]);
    let rewritten = f.commit("two, again");

    let outcome = f.repo().push_forced("origin", "main").expect("push");
    assert_eq!(outcome, Pushed::Done);
    assert_eq!(tip(&remote, "main"), rewritten);
}

#[test]
fn a_forced_push_will_not_drop_commits_never_fetched() {
    let (upstream, local, bare) = tracking();
    // Someone else pushes after `local` last fetched.
    upstream.commit("theirs");
    upstream.repo().push("origin", "main", true).expect("push");
    let theirs = tip(&bare, "main");
    local.commit("mine");

    assert_eq!(
        local.repo().push("origin", "main", true).expect("push"),
        Pushed::Stale,
        "an unforced push is told to fetch first"
    );
    assert_eq!(
        local.repo().push_forced("origin", "main").expect("push"),
        Pushed::Stale,
        "the lease refuses what this side has never seen"
    );
    assert_eq!(tip(&bare, "main"), theirs, "their commit survives");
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

/// An upstream with one commit, and a local repository tracking it.
///
/// The returned directory owns the bare repository the two share: drop it and
/// they lose each other, so tests must keep it alive.
fn tracking() -> (Fixture, Fixture, tempfile::TempDir) {
    let upstream = Fixture::empty();
    upstream.commit("shared");
    let bare = upstream.add_remote("origin");
    upstream.repo().push("origin", "main", true).expect("push");

    let local = Fixture::empty();
    local.git(&[
        "remote",
        "add",
        "origin",
        bare.path().to_str().expect("utf-8 path"),
    ]);
    local.repo().fetch("origin").expect("fetch");
    local.git(&["checkout", "--quiet", "-b", "main", "origin/main"]);

    (upstream, local, bare)
}

/// Move both branches off the commit they share, without colliding: `theirs`
/// lands upstream, `ours` stays local.
fn diverge(upstream: &Fixture, local: &Fixture) {
    upstream.commit("theirs");
    upstream.repo().push("origin", "main", false).expect("push");
    local.commit("ours");
}

#[test]
fn pulling_fast_forwards_when_it_can() {
    let (upstream, local, _bare) = tracking();
    let ahead = upstream.commit("newer");
    upstream.repo().push("origin", "main", false).expect("push");

    match local.repo().pull("origin", "main").expect("pull") {
        Pulled::FastForwarded { to } => assert_eq!(to.to_string(), ahead),
        other => panic!("expected a fast-forward, got {other:?}"),
    }
    assert_eq!(local.git(&["rev-parse", "HEAD"]), ahead);

    // And again, with nothing new to bring down.
    assert_eq!(
        local.repo().pull("origin", "main").expect("pull"),
        Pulled::UpToDate
    );
}

#[test]
fn pulling_a_diverged_branch_writes_nothing_and_says_how_far_apart() {
    // Reconciling a divergence is the user's decision, so the pull stops at
    // reporting one. Nothing is written until they have made it.
    let (upstream, local, _bare) = tracking();
    diverge(&upstream, &local);
    upstream.commit("theirs again");
    upstream.repo().push("origin", "main", false).expect("push");

    let before = local.git(&["rev-parse", "HEAD"]);
    let onto = match local.repo().pull("origin", "main").expect("pull") {
        Pulled::Diverged {
            onto,
            ahead,
            behind,
        } => {
            assert_eq!((ahead, behind), (1, 2));
            onto
        }
        other => panic!("expected a divergence, got {other:?}"),
    };

    assert_eq!(
        local.git(&["rev-parse", "HEAD"]),
        before,
        "HEAD must not move"
    );
    assert_eq!(
        local.git(&["rev-list", "--count", "--merges", "HEAD"]),
        "0",
        "no merge commit may be written without being asked for"
    );
    // The fetch still happened: what to integrate is on disk and named.
    assert_eq!(local.git(&["rev-parse", "origin/main"]), onto.to_string());
}

#[test]
fn rebasing_a_diverged_branch_keeps_the_history_linear() {
    let (upstream, local, _bare) = tracking();
    diverge(&upstream, &local);

    let Pulled::Diverged { onto, .. } = local.repo().pull("origin", "main").expect("pull") else {
        panic!("expected a divergence");
    };
    assert_eq!(
        local
            .repo()
            .integrate(onto, Integrate::Rebase, "origin/main")
            .expect("rebase"),
        Integrated::Done
    );

    assert_eq!(local.git(&["rev-list", "--count", "--merges", "HEAD"]), "0");
    assert_eq!(
        local.git(&["rev-parse", "HEAD~1"]),
        onto.to_string(),
        "ours should be replayed directly on top of theirs"
    );
    assert_eq!(local.git(&["log", "-1", "--format=%s"]), "ours");
}

#[test]
fn merging_a_diverged_branch_writes_the_merge_commit() {
    let (upstream, local, _bare) = tracking();
    diverge(&upstream, &local);

    let ours = local.git(&["rev-parse", "HEAD"]);
    let Pulled::Diverged { onto, .. } = local.repo().pull("origin", "main").expect("pull") else {
        panic!("expected a divergence");
    };
    assert_eq!(
        local
            .repo()
            .integrate(onto, Integrate::Merge, "origin/main")
            .expect("merge"),
        Integrated::Done
    );

    assert_eq!(local.git(&["rev-list", "--count", "--merges", "HEAD"]), "1");
    assert_eq!(local.git(&["rev-parse", "HEAD^1"]), ours);
    assert_eq!(local.git(&["rev-parse", "HEAD^2"]), onto.to_string());
    // Integrating by id is what makes the merge exact; it must not be what the
    // message ends up saying. `Merge commit 'b06ac7f'` is no use to anyone
    // reading the history later.
    assert_eq!(
        local.git(&["log", "-1", "--format=%s"]),
        "Merge origin/main into main"
    );
}

#[test]
fn an_integration_that_conflicts_stops_for_the_user_rather_than_failing() {
    // Both ways of reconciling can collide, and a collision is not an error:
    // git has left the working tree half-done for someone to finish, which is
    // exactly what the Conflicts screen is for.
    for how in [Integrate::Rebase, Integrate::Merge] {
        let (upstream, local, _bare) = tracking();
        upstream.write("shared.txt", "theirs\n");
        upstream.git(&["add", "."]);
        upstream.git(&["commit", "--quiet", "-m", "theirs"]);
        upstream.repo().push("origin", "main", false).expect("push");

        local.write("shared.txt", "ours\n");
        local.git(&["add", "."]);
        local.git(&["commit", "--quiet", "-m", "ours"]);

        let Pulled::Diverged { onto, .. } = local.repo().pull("origin", "main").expect("pull")
        else {
            panic!("expected a divergence");
        };

        assert_eq!(
            local
                .repo()
                .integrate(onto, how, "origin/main")
                .expect("integrate"),
            Integrated::Stopped,
            "{how:?} should stop, not fail"
        );
        assert!(local.repo().status().expect("status").has_conflicts());
        assert!(local.repo().in_progress().expect("in progress").is_some());
    }
}

#[test]
fn an_integration_that_cannot_start_is_still_a_failure() {
    // Nothing is in progress and nothing was written, so this is git refusing
    // outright — it must not be dressed up as a conflict to resolve.
    let (upstream, local, _bare) = tracking();
    diverge(&upstream, &local);

    let Pulled::Diverged { onto, .. } = local.repo().pull("origin", "main").expect("pull") else {
        panic!("expected a divergence");
    };
    // An uncommitted change the integration would have to overwrite.
    local.write("theirs.txt", "in the way\n");

    let err = local
        .repo()
        .integrate(onto, Integrate::Merge, "origin/main")
        .expect_err("must refuse");
    assert!(matches!(err, jg_git::Error::Command { .. }), "{err:?}");
    assert!(local.repo().in_progress().expect("in progress").is_none());
}

#[test]
fn integrating_uses_what_the_user_was_shown_even_if_a_fetch_has_moved_on() {
    // The choice is made against the commit the dialog described. A fetch in
    // between moves FETCH_HEAD, and integrating that instead would quietly
    // bring down more than was agreed to.
    let (upstream, local, _bare) = tracking();
    diverge(&upstream, &local);

    let Pulled::Diverged { onto, .. } = local.repo().pull("origin", "main").expect("pull") else {
        panic!("expected a divergence");
    };

    let later = upstream.commit("later still");
    upstream.repo().push("origin", "main", false).expect("push");
    local.repo().fetch("origin").expect("fetch");

    local
        .repo()
        .integrate(onto, Integrate::Rebase, "origin/main")
        .expect("rebase");

    assert_eq!(local.git(&["rev-parse", "HEAD~1"]), onto.to_string());
    assert!(
        local
            .try_git(&["merge-base", "--is-ancestor", &later, "HEAD"])
            .is_err(),
        "a commit fetched after the choice was made must not be pulled in by it"
    );
}

// ------------------------------------------------------------- amending ----

#[test]
fn amending_replaces_the_last_commit_rather_than_adding_one() {
    let f = Fixture::empty();
    f.commit("first");
    let second = f.commit("second");
    let parent = f.git(&["rev-parse", "HEAD~1"]);

    let id = f.repo().amend("reworded", "").expect("amend");

    assert_eq!(
        f.git(&["rev-list", "--count", "HEAD"]),
        "2",
        "no new commit"
    );
    assert_eq!(f.git(&["log", "-1", "--format=%s"]), "reworded");
    assert_eq!(
        f.git(&["rev-parse", "HEAD~1"]),
        parent,
        "the parent is kept"
    );
    assert_ne!(id.to_string(), second, "and it is a different commit");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), id.to_string());
}

#[test]
fn amending_folds_in_whatever_is_staged() {
    let f = Fixture::empty();
    f.commit("first");
    f.write("extra.txt", "late addition");
    let repo = f.repo();
    repo.stage(&["extra.txt"]).expect("stage");

    repo.amend("first, with the file I forgot", "")
        .expect("amend");

    assert_eq!(f.git(&["rev-list", "--count", "HEAD"]), "1");
    assert!(f.git(&["show", "--stat", "HEAD"]).contains("extra.txt"));
    assert!(repo.status().expect("status").is_clean());
}

#[test]
fn amending_keeps_the_original_author() {
    // Rewording someone else's commit must not quietly claim it.
    let f = Fixture::empty();
    f.commit("theirs");
    f.git(&[
        "commit",
        "--amend",
        "--quiet",
        "--no-edit",
        "--author",
        "Someone Else <else@example.com>",
    ]);
    let author = f.git(&["log", "-1", "--format=%an <%ae>"]);

    f.repo().amend("reworded", "").expect("amend");

    assert_eq!(f.git(&["log", "-1", "--format=%an <%ae>"]), author);
}

#[test]
fn amending_keeps_the_body_a_paragraph_below_the_summary() {
    let f = Fixture::empty();
    f.commit("first");

    f.repo().amend("summary", "and why").expect("amend");

    assert_eq!(
        f.git(&["log", "-1", "--format=%B"]).trim(),
        "summary\n\nand why"
    );
}

#[test]
fn there_is_nothing_to_amend_before_the_first_commit() {
    let f = Fixture::empty();
    f.write("first.txt", "hello");
    let repo = f.repo();
    repo.stage(&["first.txt"]).expect("stage");

    let err = repo.amend("summary", "").expect_err("must refuse");

    assert!(matches!(err, jg_git::Error::NothingToAmend), "{err:?}");
}

#[test]
fn amending_still_needs_a_summary() {
    let f = Fixture::empty();
    f.commit("first");

    let err = f.repo().amend("   ", "").expect_err("must refuse");

    assert!(matches!(err, jg_git::Error::EmptySummary), "{err:?}");
}

// ------------------------------------------------------- line counts ----

/// Ten lines, committed, so an edit has something to be counted against.
fn ten_lines() -> Fixture {
    let f = Fixture::empty();
    f.write("n.txt", "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "ten"]);
    f
}

#[test]
fn an_edited_file_reports_what_it_added_and_removed() {
    let f = ten_lines();
    f.write("n.txt", "1\n2\nthree\n4\n5\n6\n7\n8\n9\n10\nextra\n");

    let e = entry(&f.repo(), "n.txt");

    assert_eq!(
        e.worktree_lines,
        Some(jg_git::Lines {
            added: 2,
            removed: 1
        })
    );
    assert_eq!(e.index_lines, None, "nothing is staged");
}

#[test]
fn the_two_sides_are_counted_apart() {
    // A file staged one way and edited again since has a different count on
    // each side, which is the whole reason they are kept apart.
    let f = ten_lines();
    f.write("n.txt", "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\nstaged\n");
    let repo = f.repo();
    repo.stage(&["n.txt"]).expect("stage");
    f.write("n.txt", "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\nstaged\nand more\n");

    let e = entry(&repo, "n.txt");

    assert_eq!(
        e.index_lines,
        Some(jg_git::Lines {
            added: 1,
            removed: 0
        })
    );
    assert_eq!(
        e.worktree_lines,
        Some(jg_git::Lines {
            added: 1,
            removed: 0
        })
    );
}

#[test]
fn an_untracked_file_counts_as_entirely_added() {
    // `git diff` says nothing about a file it does not know, but a row with no
    // count beside rows that have one reads as broken rather than as new.
    let f = ten_lines();
    f.write("new.txt", "one\ntwo\nthree\n");

    let e = entry(&f.repo(), "new.txt");

    assert_eq!(
        e.worktree_lines,
        Some(jg_git::Lines {
            added: 3,
            removed: 0
        })
    );
}

#[test]
fn a_file_with_no_final_newline_still_counts_its_last_line() {
    let f = ten_lines();
    f.write("new.txt", "one\ntwo");

    let e = entry(&f.repo(), "new.txt");

    assert_eq!(
        e.worktree_lines,
        Some(jg_git::Lines {
            added: 2,
            removed: 0
        })
    );
}

#[test]
fn a_binary_file_has_no_counts_to_report() {
    let f = ten_lines();
    std::fs::write(f.path().join("blob.bin"), [0u8, 159, 146, 150]).expect("write");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "binary"]);
    std::fs::write(f.path().join("blob.bin"), [0u8, 1, 2, 3]).expect("write");

    assert_eq!(entry(&f.repo(), "blob.bin").worktree_lines, None);
}

#[test]
fn an_untracked_binary_file_has_no_counts_either() {
    let f = ten_lines();
    std::fs::write(f.path().join("blob.bin"), [0u8, 159, 146, 150]).expect("write");

    assert_eq!(entry(&f.repo(), "blob.bin").worktree_lines, None);
}

#[test]
fn a_rename_counts_against_the_path_it_moved_to() {
    let f = Fixture::empty();
    f.write(
        "before.txt",
        "a line that is long enough to be matched up\n"
            .repeat(4)
            .as_str(),
    );
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "add"]);
    f.git(&["mv", "before.txt", "after.txt"]);
    f.write(
        "after.txt",
        "a line that is long enough to be matched up\n"
            .repeat(4)
            .as_str(),
    );
    f.git(&["add", "."]);

    let e = entry(&f.repo(), "after.txt");

    assert_eq!(e.index, FileStatus::Renamed);
    assert_eq!(
        e.index_lines,
        Some(jg_git::Lines {
            added: 0,
            removed: 0
        }),
        "a pure rename changes no lines, and says so rather than saying nothing"
    );
}

#[test]
fn a_commits_files_carry_their_line_counts() {
    let f = ten_lines();
    f.write("n.txt", "1\n2\nthree\n4\n5\n6\n7\n8\n9\n10\n");
    f.write("added.txt", "brand\nnew\n");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "second"]);
    let head = f.repo().head().expect("head").target.expect("a commit");

    let changes = f.repo().changes(head).expect("changes");

    let of = |path: &str| {
        changes
            .iter()
            .find(|c| c.path == path)
            .unwrap_or_else(|| panic!("no {path}"))
            .lines
    };
    assert_eq!(
        of("n.txt"),
        Some(jg_git::Lines {
            added: 1,
            removed: 1
        })
    );
    assert_eq!(
        of("added.txt"),
        Some(jg_git::Lines {
            added: 2,
            removed: 0
        })
    );
}

/// Both sides on a five-line `lines.txt`, so that an upstream edit and a local
/// one can touch the same file without touching the same line.
fn tracking_lines() -> (Fixture, Fixture, tempfile::TempDir) {
    let (upstream, local, bare) = tracking();
    upstream.write("lines.txt", "1\n2\n3\n4\n5\n");
    upstream.git(&["add", "."]);
    upstream.git(&["commit", "--quiet", "-m", "lines"]);
    upstream.repo().push("origin", "main", false).expect("push");
    local.repo().pull("origin", "main").expect("pull");
    (upstream, local, bare)
}

fn upstream_edits_first_line(upstream: &Fixture, to: &str) {
    upstream.write("lines.txt", &format!("{to}\n2\n3\n4\n5\n"));
    upstream.git(&["commit", "--quiet", "-am", "upstream edit"]);
    upstream.repo().push("origin", "main", false).expect("push");
}

/// git refuses a fast-forward that would overwrite an uncommitted edit to a
/// file it brings down. The edit is put aside and put back instead.
#[test]
fn pulling_over_uncommitted_work_puts_it_back_afterwards() {
    let (upstream, local, _bare) = tracking_lines();
    upstream_edits_first_line(&upstream, "ONE");
    local.write("lines.txt", "1\n2\n3\n4\nFIVE\n");

    let repo = local.repo();
    assert!(matches!(
        repo.pull("origin", "main").expect("pull"),
        Pulled::FastForwarded { .. }
    ));
    assert_eq!(local.read("lines.txt"), "ONE\n2\n3\n4\nFIVE\n");
    assert!(
        repo.stashes().expect("stashes").is_empty(),
        "nothing left behind"
    );
}

/// Where the work collides with what came down, the pull still happens; the
/// collision is left to resolve, and the work is kept as a stash meanwhile.
#[test]
fn work_that_collides_with_a_pull_is_left_in_conflict_and_kept() {
    let (upstream, local, _bare) = tracking_lines();
    upstream_edits_first_line(&upstream, "ONE");
    local.write("lines.txt", "uno\n2\n3\n4\n5\n");

    let repo = local.repo();
    let before = repo.stash_tip().expect("stash tip");
    assert!(matches!(
        repo.pull("origin", "main").expect("pull"),
        Pulled::FastForwarded { .. }
    ));
    assert!(repo.status().expect("status").has_conflicts());
    assert_ne!(
        repo.stash_tip().expect("stash tip"),
        before,
        "the work is kept"
    );
}

/// The same for a branch that has diverged, reconciled by rebasing.
#[test]
fn rebasing_a_pull_over_uncommitted_work_puts_it_back_afterwards() {
    let (upstream, local, _bare) = tracking_lines();
    upstream_edits_first_line(&upstream, "ONE");
    local.commit("ours");
    local.write("lines.txt", "1\n2\n3\n4\nFIVE\n");

    let repo = local.repo();
    let Pulled::Diverged { onto, .. } = repo.pull("origin", "main").expect("pull") else {
        panic!("expected a divergence");
    };
    assert_eq!(
        repo.integrate(onto, Integrate::Rebase, "origin/main")
            .expect("rebase"),
        Integrated::Done
    );
    assert_eq!(local.read("lines.txt"), "ONE\n2\n3\n4\nFIVE\n");
}
