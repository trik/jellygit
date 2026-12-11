mod support;

use jg_git::{Commit, RefKind, Repo, Scope};
use support::Fixture;

/// A commit's summary, where it has certainly been read.
///
/// `history` decodes every commit it hands back, so anything it returns has
/// one; a `walk` does not, and the tests that use one say so themselves.
fn said(commit: &Commit) -> &str {
    commit.summary().expect("history reads every message")
}

#[test]
fn opens_a_repository_and_reports_its_workdir() {
    let f = Fixture::empty();
    let repo = Repo::open(f.path()).expect("open");

    assert_eq!(
        repo.workdir().map(|p| p.canonicalize().unwrap()),
        Some(f.path().canonicalize().unwrap())
    );
}

#[test]
fn opens_a_repository_from_a_subdirectory() {
    let f = Fixture::empty();
    f.commit("a");
    let nested = f.path().join("deep/inside");
    std::fs::create_dir_all(&nested).unwrap();

    let repo = Repo::open(&nested).expect("discover the enclosing repository");
    assert_eq!(repo.history(usize::MAX, Scope::All).unwrap().len(), 1);
}

#[test]
fn opening_something_that_is_not_a_repository_fails() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Repo::open(dir.path()).is_err());
}

#[test]
fn an_empty_repository_has_no_history() {
    let f = Fixture::empty();
    let repo = Repo::open(f.path()).expect("open");

    assert!(
        repo.history(usize::MAX, Scope::All)
            .expect("walk")
            .is_empty()
    );
    assert!(repo.refs().expect("refs").is_empty());
}

#[test]
fn history_is_newest_first() {
    let f = Fixture::empty();
    f.commit("one");
    f.commit("two");
    f.commit("three");

    let repo = Repo::open(f.path()).unwrap();
    let log = repo.history(usize::MAX, Scope::All).unwrap();

    let summaries: Vec<&str> = log.iter().map(said).collect();
    assert_eq!(summaries, ["three", "two", "one"]);
}

#[test]
fn history_records_the_parent_chain() {
    let f = Fixture::empty();
    f.commit("one");
    f.commit("two");

    let repo = Repo::open(f.path()).unwrap();
    let log = repo.history(usize::MAX, Scope::All).unwrap();

    assert_eq!(log[0].parents, vec![log[1].id]);
    assert!(log[1].parents.is_empty(), "the root commit has no parents");
}

#[test]
fn history_honours_the_limit() {
    let f = Fixture::empty();
    for i in 0..10 {
        f.commit(&format!("c{i}"));
    }

    let repo = Repo::open(f.path()).unwrap();
    let log = repo.history(4, Scope::All).unwrap();

    assert_eq!(log.len(), 4);
    assert_eq!(
        log[0].summary(),
        Some("c9"),
        "the limit keeps the newest commits"
    );
}

#[test]
fn commits_carry_their_author_and_summary() {
    let f = Fixture::empty();
    f.commit("only");

    let repo = Repo::open(f.path()).unwrap();
    let c = &repo.history(usize::MAX, Scope::All).unwrap()[0];

    assert_eq!(c.summary(), Some("only"));
    assert_eq!(c.author_name(), Some("Test"));
    assert_eq!(c.author_email(), Some("test@example.com"));
    // Checked against git's own reading of the same commit rather than a
    // hard-coded constant, so this stays honest if the fixture clock changes.
    let expected: i64 = f.git(&["log", "-1", "--format=%at"]).parse().unwrap();
    assert_eq!(c.time(), Some(expected));
}

#[test]
fn a_multi_line_message_is_summarised_by_its_first_line() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("f.txt"), "x").unwrap();
    f.git(&["add", "."]);
    f.git(&[
        "commit",
        "--quiet",
        "-m",
        "the subject\n\nthe body goes here",
    ]);

    let repo = Repo::open(f.path()).unwrap();
    let c = &repo.history(usize::MAX, Scope::All).unwrap()[0];

    assert_eq!(c.summary(), Some("the subject"));
    assert!(c.body().unwrap().contains("the body goes here"));
}

#[test]
fn history_includes_branches_that_are_not_checked_out() {
    let f = Fixture::empty();
    f.commit("base");
    f.git(&["checkout", "--quiet", "-b", "side"]);
    f.commit("on the side");
    f.git(&["checkout", "--quiet", "main"]);
    f.commit("on main");

    let repo = Repo::open(f.path()).unwrap();
    let log = repo.history(usize::MAX, Scope::All).unwrap();

    let summaries: Vec<&str> = log.iter().map(said).collect();
    assert!(
        summaries.contains(&"on the side"),
        "a graph view has to show every branch, not just HEAD: {summaries:?}"
    );
    assert_eq!(log.len(), 3);
}

#[test]
fn history_reports_a_merge_with_both_parents() {
    let f = Fixture::empty();
    f.commit("base");
    f.git(&["checkout", "--quiet", "-b", "side"]);
    let side = f.commit("side work");
    f.git(&["checkout", "--quiet", "main"]);
    let main = f.commit("main work");
    f.git(&["merge", "--quiet", "--no-ff", "-m", "merge side", "side"]);

    let repo = Repo::open(f.path()).unwrap();
    let log = repo.history(usize::MAX, Scope::All).unwrap();
    let merge = log
        .iter()
        .find(|c| c.summary() == Some("merge side"))
        .expect("merge commit");

    assert_eq!(merge.parents.len(), 2);
    assert_eq!(
        merge.parents[0].to_string(),
        main,
        "first parent is the branch merged into"
    );
    assert_eq!(merge.parents[1].to_string(), side);
}

#[test]
fn a_parent_always_appears_after_its_child() {
    // The lane layout depends on this: it can only route an edge downwards.
    let f = Fixture::empty();
    f.commit("base");
    f.git(&["checkout", "--quiet", "-b", "side"]);
    f.commit("side work");
    f.git(&["checkout", "--quiet", "main"]);
    f.commit("main work");
    f.git(&["merge", "--quiet", "--no-ff", "-m", "merge side", "side"]);

    let repo = Repo::open(f.path()).unwrap();
    let log = repo.history(usize::MAX, Scope::All).unwrap();

    for (i, commit) in log.iter().enumerate() {
        for parent in &commit.parents {
            let at = log.iter().position(|c| c.id == *parent);
            if let Some(at) = at {
                assert!(at > i, "{} is listed above its child {}", parent, commit.id);
            }
        }
    }
}

#[test]
fn refs_report_local_branches() {
    let f = Fixture::empty();
    f.commit("base");
    f.git(&["branch", "feature/login"]);

    let repo = Repo::open(f.path()).unwrap();
    let refs = repo.refs().unwrap();

    let branches: Vec<&str> = refs
        .iter()
        .filter(|r| r.kind == RefKind::LocalBranch)
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(branches, ["feature/login", "main"], "short names, sorted");
}

#[test]
fn refs_report_tags() {
    let f = Fixture::empty();
    let head = f.commit("base");
    f.git(&["tag", "v1.0.0"]);
    f.git(&["tag", "-a", "v2.0.0", "-m", "annotated"]);

    let repo = Repo::open(f.path()).unwrap();
    let refs = repo.refs().unwrap();

    let tags: Vec<&str> = refs
        .iter()
        .filter(|r| r.kind == RefKind::Tag)
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(tags, ["v1.0.0", "v2.0.0"]);

    // An annotated tag points at a tag object; the graph needs the commit it
    // ultimately refers to, so that it can be drawn against the right row.
    for tag in refs.iter().filter(|r| r.kind == RefKind::Tag) {
        assert_eq!(
            tag.target.to_string(),
            head,
            "{} was not peeled to a commit",
            tag.name
        );
    }
}

#[test]
fn head_reports_the_checked_out_branch() {
    let f = Fixture::empty();
    let id = f.commit("base");

    let repo = Repo::open(f.path()).unwrap();
    let head = repo.head().unwrap();

    assert_eq!(head.branch.as_deref(), Some("main"));
    assert_eq!(head.target.map(|t| t.to_string()), Some(id));
}

#[test]
fn head_reports_a_detached_checkout() {
    let f = Fixture::empty();
    let first = f.commit("one");
    f.commit("two");
    f.git(&["checkout", "--quiet", &first]);

    let repo = Repo::open(f.path()).unwrap();
    let head = repo.head().unwrap();

    assert_eq!(head.branch, None, "a detached HEAD is on no branch");
    assert_eq!(head.target.map(|t| t.to_string()), Some(first));
}

#[test]
fn head_of_an_unborn_branch_has_no_target() {
    let f = Fixture::empty();

    let repo = Repo::open(f.path()).unwrap();
    let head = repo.head().unwrap();

    assert_eq!(head.branch.as_deref(), Some("main"));
    assert_eq!(head.target, None, "nothing is committed yet");
}

/// A repository where `main` and `origin/main` have genuinely diverged: one
/// commit only this checkout has, one only the remote has, and a shared base.
fn diverged_from_a_remote() -> (Fixture, tempfile::TempDir) {
    let f = Fixture::empty();
    let base = f.commit("shared base");
    let remote = f.add_remote("origin");
    f.git(&["push", "-q", "origin", "main"]);

    // The remote moves on without us: commit, push, then wind the checkout
    // back to the base so that commit is only reachable from `origin/main`.
    f.commit("only on the remote");
    f.git(&["push", "-q", "origin", "main"]);
    f.git(&["reset", "-q", "--hard", base.trim()]);

    // And then we move on without it.
    f.commit("only in the checkout");

    (f, remote)
}

#[test]
fn local_walks_the_checkouts_own_commits_and_not_the_remotes() {
    let (f, _remote) = diverged_from_a_remote();
    let repo = Repo::open(f.path()).unwrap();

    let summaries: Vec<String> = repo
        .history(usize::MAX, Scope::Local)
        .expect("walk")
        .into_iter()
        .map(|c| said(&c).to_owned())
        .collect();

    assert!(summaries.contains(&"only in the checkout".to_owned()));
    assert!(!summaries.contains(&"only on the remote".to_owned()));
    // The base is reachable from the local branch, so narrowing the roots must
    // not lose it — that is the difference between a smaller graph and a
    // punctured one.
    assert!(summaries.contains(&"shared base".to_owned()));
}

#[test]
fn remote_walks_the_remotes_commits_and_not_the_checkouts() {
    let (f, _remote) = diverged_from_a_remote();
    let repo = Repo::open(f.path()).unwrap();

    let summaries: Vec<String> = repo
        .history(usize::MAX, Scope::Remote)
        .expect("walk")
        .into_iter()
        .map(|c| said(&c).to_owned())
        .collect();

    assert!(summaries.contains(&"only on the remote".to_owned()));
    assert!(!summaries.contains(&"only in the checkout".to_owned()));
    assert!(summaries.contains(&"shared base".to_owned()));
}

#[test]
fn all_walks_both_sides_of_a_divergence() {
    let (f, _remote) = diverged_from_a_remote();
    let repo = Repo::open(f.path()).unwrap();

    let summaries: Vec<String> = repo
        .history(usize::MAX, Scope::All)
        .expect("walk")
        .into_iter()
        .map(|c| said(&c).to_owned())
        .collect();

    assert!(summaries.contains(&"only in the checkout".to_owned()));
    assert!(summaries.contains(&"only on the remote".to_owned()));
}

/// Narrowing the roots must never produce a commit whose parent is missing:
/// that is what would make the graph draw a false root.
#[test]
fn a_narrowed_walk_is_still_a_complete_history() {
    let (f, _remote) = diverged_from_a_remote();
    let repo = Repo::open(f.path()).unwrap();

    for scope in [Scope::All, Scope::Local, Scope::Remote] {
        let log = repo.history(usize::MAX, scope).expect("walk");
        let ids: std::collections::HashSet<_> = log.iter().map(|c| c.id).collect();

        for commit in &log {
            for parent in &commit.parents {
                assert!(
                    ids.contains(parent),
                    "{scope:?} lost the parent of {}",
                    said(commit)
                );
            }
        }
    }
}

/// The graph needs ids and parent links; it does not need a word of text. On a
/// large repository the two cost wildly different amounts — the walk is
/// milliseconds and decoding every message is the best part of a second — so
/// they are separate calls, and this is the one the window waits for.
#[test]
fn a_walk_carries_the_shape_of_the_history_and_none_of_its_text() {
    let f = Fixture::empty();
    f.commit("one");
    f.commit("two");

    let repo = Repo::open(f.path()).unwrap();
    let log = repo.walk(usize::MAX, Scope::All).expect("walk");

    assert_eq!(log.len(), 2);
    assert_eq!(log[0].parents, vec![log[1].id], "the links are all there");
    assert!(
        log.iter().all(|c| c.details.is_none()),
        "a walk reads no messages"
    );
    assert!(log[0].summary().is_none());
}

#[test]
fn details_read_the_text_a_walk_left_out() {
    let f = Fixture::empty();
    f.commit("one");
    f.commit("two");

    let repo = Repo::open(f.path()).unwrap();
    let log = repo.walk(usize::MAX, Scope::All).expect("walk");
    let ids: Vec<_> = log.iter().map(|c| c.id).collect();

    let details = repo.details(&ids).expect("read the messages");

    let summaries: Vec<&str> = details.iter().map(|d| d.summary.as_str()).collect();
    assert_eq!(
        summaries,
        ["two", "one"],
        "in the order they were asked for"
    );
    assert_eq!(details[0].author_name, "Test");
}

/// Asked for none, read none — rather than an error or a walk of everything.
#[test]
fn details_of_nothing_is_nothing() {
    let f = Fixture::empty();
    f.commit("one");

    assert!(
        Repo::open(f.path())
            .unwrap()
            .details(&[])
            .expect("no ids is not a failure")
            .is_empty()
    );
}

/// The two paths have to agree, or a row would change its wording the moment
/// its text arrived in the background.
#[test]
fn a_walk_filled_in_afterwards_matches_reading_it_all_at_once() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("f.txt"), "x").unwrap();
    f.git(&["add", "."]);
    f.git(&[
        "commit",
        "--quiet",
        "-m",
        "the subject\n\nthe body goes here",
    ]);
    f.commit("later");

    let repo = Repo::open(f.path()).unwrap();
    let whole = repo.history(usize::MAX, Scope::All).expect("history");

    let mut walked = repo.walk(usize::MAX, Scope::All).expect("walk");
    let ids: Vec<_> = walked.iter().map(|c| c.id).collect();
    for (commit, details) in walked.iter_mut().zip(repo.details(&ids).expect("details")) {
        commit.details = Some(details);
    }

    assert_eq!(walked, whole);
}

/// Anything that has to tell git's own writes from the user's needs this, and
/// cannot assume `<workdir>/.git` — a linked worktree's is somewhere else
/// entirely.
#[test]
fn a_repository_reports_where_it_keeps_its_own_files() {
    let f = Fixture::empty();
    f.commit("one");
    let repo = Repo::open(f.path()).unwrap();

    assert_eq!(
        repo.git_dir().canonicalize().unwrap(),
        f.path().join(".git").canonicalize().unwrap()
    );
}

#[test]
fn a_new_repository_can_be_made_in_an_empty_directory() {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("fresh");

    jg_git::init(&at, Some("main")).expect("init");

    let repo = Repo::open(&at).expect("open what was just made");
    assert!(repo.history(usize::MAX, Scope::All).unwrap().is_empty());
    assert_eq!(
        repo.workdir().map(|p| p.canonicalize().unwrap()),
        Some(at.canonicalize().unwrap())
    );
}

#[test]
fn a_directory_with_files_already_in_it_can_become_a_repository() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("existing.txt"), "kept").unwrap();

    jg_git::init(dir.path(), Some("main")).expect("init");

    let repo = Repo::open(dir.path()).expect("open");
    let status = repo.status().expect("status");
    assert!(
        status.entries.iter().any(|e| e.path == "existing.txt"),
        "what was already there shows up as untracked, not lost"
    );
}

/// Asked for only after being told there is none, so finding one means the
/// answer was wrong — and "created" would be a lie about a repository that
/// already has history in it.
#[test]
fn making_a_repository_where_one_exists_is_refused() {
    let f = Fixture::empty();
    f.commit("one");

    assert!(matches!(
        jg_git::init(f.path(), Some("main")),
        Err(jg_git::Error::AlreadyARepository(_))
    ));
}

#[test]
fn the_first_branch_is_the_one_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("named");

    jg_git::init(&at, Some("trunk")).expect("init");

    let repo = Repo::open(&at).expect("open");
    assert_eq!(repo.head().unwrap().branch.as_deref(), Some("trunk"));
}

/// What someone who cleared the setting is asking for: git decides, out of
/// `init.defaultBranch`, exactly as `git init` in a terminal would.
#[test]
fn no_branch_asked_for_leaves_the_choice_to_git() {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("gits-choice");

    jg_git::init(&at, None).expect("init");

    let branch = Repo::open(&at).unwrap().head().unwrap().branch;
    assert!(branch.is_some(), "git always starts on some branch");
}

/// A blank box is a cleared setting, not a request for a branch called "".
#[test]
fn a_blank_branch_name_is_the_same_as_none() {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("blank");

    jg_git::init(&at, Some("   ")).expect("init should not be refused by git");

    assert!(Repo::open(&at).unwrap().head().unwrap().branch.is_some());
}

/// Hiding a branch takes away what only it reaches, and nothing else.
#[test]
fn a_hidden_branch_takes_only_its_own_commits_with_it() {
    let f = Fixture::empty();
    f.commit("shared");
    f.git(&["checkout", "--quiet", "-b", "side"]);
    f.commit("only on side");
    f.git(&["checkout", "--quiet", "main"]);
    f.commit("on main");

    let repo = Repo::open(f.path()).unwrap();
    let hidden = ["refs/heads/side".to_owned()].into_iter().collect();
    let log = repo
        .walk_hiding(usize::MAX, Scope::All, &hidden)
        .expect("walk");
    let ids: Vec<_> = log.iter().map(|c| c.id).collect();
    let summaries: Vec<String> = repo
        .details(&ids)
        .expect("details")
        .into_iter()
        .map(|d| d.summary)
        .collect();

    assert_eq!(summaries, ["on main", "shared"]);
}

/// What is checked out is drawn even if it was hidden before it was.
#[test]
fn hiding_the_checked_out_branch_keeps_it() {
    let f = Fixture::empty();
    f.commit("one");

    let repo = Repo::open(f.path()).unwrap();
    let hidden = ["refs/heads/main".to_owned()].into_iter().collect();
    let log = repo
        .walk_hiding(usize::MAX, Scope::All, &hidden)
        .expect("walk");

    assert_eq!(log.len(), 1);
}

/// Commits made in the same second, with a branch on every one: newest
/// first cannot tell them apart, so the walk has to put each child before
/// its parent itself. A parent above its child drew the graph upside down
/// there, and left the row under HEAD something other than its parent.
#[test]
fn commits_made_in_the_same_second_come_children_first() {
    let f = Fixture::empty();
    f.commit("base");
    f.freeze(true);
    for n in 0..8 {
        f.commit(&format!("c{n}"));
        f.git(&["branch", &format!("at-{n}")]);
    }
    f.freeze(false);

    let walk = f.repo().walk(100, Scope::All).unwrap();

    let row: std::collections::HashMap<_, _> =
        walk.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    for (i, commit) in walk.iter().enumerate() {
        for parent in &commit.parents {
            assert!(
                row[parent] > i,
                "row {i} has its parent above it, at {}",
                row[parent]
            );
        }
    }
    assert_eq!(walk.len(), 9);
}
