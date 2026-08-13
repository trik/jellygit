mod support;

use jg_git::{RefKind, Repo};
use support::Fixture;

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
    assert_eq!(repo.history(usize::MAX).unwrap().len(), 1);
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

    assert!(repo.history(usize::MAX).expect("walk").is_empty());
    assert!(repo.refs().expect("refs").is_empty());
}

#[test]
fn history_is_newest_first() {
    let f = Fixture::empty();
    f.commit("one");
    f.commit("two");
    f.commit("three");

    let repo = Repo::open(f.path()).unwrap();
    let log = repo.history(usize::MAX).unwrap();

    let summaries: Vec<&str> = log.iter().map(|c| c.summary.as_str()).collect();
    assert_eq!(summaries, ["three", "two", "one"]);
}

#[test]
fn history_records_the_parent_chain() {
    let f = Fixture::empty();
    f.commit("one");
    f.commit("two");

    let repo = Repo::open(f.path()).unwrap();
    let log = repo.history(usize::MAX).unwrap();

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
    let log = repo.history(4).unwrap();

    assert_eq!(log.len(), 4);
    assert_eq!(log[0].summary, "c9", "the limit keeps the newest commits");
}

#[test]
fn commits_carry_their_author_and_summary() {
    let f = Fixture::empty();
    f.commit("only");

    let repo = Repo::open(f.path()).unwrap();
    let c = &repo.history(usize::MAX).unwrap()[0];

    assert_eq!(c.summary, "only");
    assert_eq!(c.author_name, "Test");
    assert_eq!(c.author_email, "test@example.com");
    // Checked against git's own reading of the same commit rather than a
    // hard-coded constant, so this stays honest if the fixture clock changes.
    let expected: i64 = f.git(&["log", "-1", "--format=%at"]).parse().unwrap();
    assert_eq!(c.time, expected);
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
    let c = &repo.history(usize::MAX).unwrap()[0];

    assert_eq!(c.summary, "the subject");
    assert!(c.body.contains("the body goes here"));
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
    let log = repo.history(usize::MAX).unwrap();

    let summaries: Vec<&str> = log.iter().map(|c| c.summary.as_str()).collect();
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
    let log = repo.history(usize::MAX).unwrap();
    let merge = log
        .iter()
        .find(|c| c.summary == "merge side")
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
    let log = repo.history(usize::MAX).unwrap();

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
