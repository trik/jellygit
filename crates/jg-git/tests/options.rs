//! The choices a repository is read with, which the Settings screen sets.
//!
//! They live on the [`Repo`] rather than on every call that needs one: a diff
//! taken with three lines of context and a status taken with a different idea
//! of untracked files would be two answers about the same repository.

mod support;

use jg_git::{DiffLine, FileStatus, Options, Repo};
use support::Fixture;

/// A repository whose one file has two changes far enough apart that the
/// context either side of them decides whether the diff is one hunk or two.
fn spread(f: &Fixture) {
    let mut lines: Vec<String> = (1..=30).map(|i| format!("line {i}")).collect();
    f.write("spread.txt", &(lines.join("\n") + "\n"));
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);

    lines[4] = "changed near the top".to_owned();
    lines[24] = "changed near the bottom".to_owned();
    f.write("spread.txt", &(lines.join("\n") + "\n"));
}

/// How many context lines the diff of `spread.txt` came out with.
fn context_lines(repo: &Repo) -> usize {
    repo.worktree_diff("spread.txt")
        .expect("diff")
        .lines
        .iter()
        .filter(|line| matches!(line, DiffLine::Context { .. }))
        .count()
}

#[test]
fn three_lines_of_context_is_what_a_diff_gets_by_default() {
    let f = Fixture::empty();
    spread(&f);

    // Two changes, three lines either side of each: six per change.
    assert_eq!(context_lines(&f.repo()), 12);
}

#[test]
fn asking_for_more_context_puts_more_lines_around_each_change() {
    let f = Fixture::empty();
    spread(&f);
    let mut repo = f.repo();

    repo.set_options(Options {
        diff_context: 6,
        ..Options::default()
    });

    // Not 24: the file runs out first. The change on line 5 has only four
    // lines above it, and the one on line 25 only five below.
    assert_eq!(context_lines(&repo), 4 + 6 + 6 + 5);
}

#[test]
fn asking_for_none_leaves_the_changed_lines_alone() {
    let f = Fixture::empty();
    spread(&f);
    let mut repo = f.repo();

    repo.set_options(Options {
        diff_context: 0,
        ..Options::default()
    });

    assert_eq!(context_lines(&repo), 0);
}

#[test]
fn an_untracked_directory_can_be_collapsed_rather_than_listed() {
    let f = Fixture::empty();
    f.commit("one");
    std::fs::create_dir(f.path().join("fresh")).expect("create dir");
    f.write("fresh/a.txt", "a");
    f.write("fresh/b.txt", "b");
    let mut repo = f.repo();

    let listed: Vec<String> = repo
        .status()
        .expect("status")
        .entries
        .iter()
        .map(|e| e.path.clone())
        .collect();
    assert_eq!(listed, ["fresh/a.txt", "fresh/b.txt"]);

    repo.set_options(Options {
        untracked_all: false,
        ..Options::default()
    });

    let collapsed: Vec<String> = repo
        .status()
        .expect("status")
        .entries
        .iter()
        .map(|e| e.path.clone())
        .collect();
    assert_eq!(
        collapsed,
        ["fresh/"],
        "a directory reported whole is one entry, not one per file"
    );
}

#[test]
fn a_file_too_large_to_count_is_reported_without_a_count() {
    let f = Fixture::empty();
    f.commit("one");
    f.write("big.txt", &"a line of text\n".repeat(100));
    let mut repo = f.repo();

    repo.set_options(Options {
        countable_bytes: 8,
        ..Options::default()
    });

    let status = repo.status().expect("status");
    let entry = status
        .entries
        .iter()
        .find(|e| e.path == "big.txt")
        .expect("big.txt");

    assert_eq!(entry.worktree, FileStatus::Untracked);
    assert_eq!(
        entry.worktree_lines, None,
        "counting it would mean reading all of it"
    );
}

#[test]
fn a_fetch_can_be_asked_to_drop_branches_that_have_gone() {
    let upstream = Fixture::empty();
    upstream.commit("one");
    let bare = upstream.add_remote("origin");
    upstream.repo().push("origin", "main", true).expect("push");
    upstream.git(&["checkout", "--quiet", "-b", "doomed"]);
    upstream
        .repo()
        .push("origin", "doomed", true)
        .expect("push");

    let local = Fixture::empty();
    local.git(&[
        "remote",
        "add",
        "origin",
        bare.path().to_str().expect("utf-8 path"),
    ]);
    let mut repo = local.repo();
    repo.fetch("origin").expect("fetch");
    assert!(remote_branches(&repo).contains(&"origin/doomed".to_owned()));

    // The branch goes on the far side; only a pruning fetch notices.
    upstream.git(&["push", "--quiet", "origin", "--delete", "doomed"]);

    repo.fetch("origin").expect("fetch");
    assert!(
        remote_branches(&repo).contains(&"origin/doomed".to_owned()),
        "a plain fetch leaves a stale remote branch where it is"
    );

    repo.set_options(Options {
        fetch_prunes: true,
        ..Options::default()
    });
    repo.fetch("origin").expect("fetch");

    assert!(!remote_branches(&repo).contains(&"origin/doomed".to_owned()));
}

fn remote_branches(repo: &Repo) -> Vec<String> {
    repo.refs()
        .expect("refs")
        .into_iter()
        .map(|r| r.name)
        .collect()
}
