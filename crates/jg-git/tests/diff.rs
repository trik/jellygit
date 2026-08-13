mod support;

use jg_git::{ChangeKind, DiffLine, Repo};
use support::Fixture;

/// The commit a test just made.
fn head_of(repo: &Repo) -> jg_git::ObjectId {
    repo.history(1).unwrap()[0].id
}

#[test]
fn a_root_commit_shows_every_file_as_added() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("a.txt"), "one\n").unwrap();
    std::fs::write(f.path().join("b.txt"), "two\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "root"]);

    let repo = Repo::open(f.path()).unwrap();
    let changes = repo.changes(head_of(&repo)).unwrap();

    let described: Vec<(&str, &ChangeKind)> =
        changes.iter().map(|c| (c.path.as_str(), &c.kind)).collect();
    assert_eq!(
        described,
        [("a.txt", &ChangeKind::Added), ("b.txt", &ChangeKind::Added)]
    );
}

#[test]
fn changes_report_additions_modifications_and_deletions() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("keep.txt"), "keep\n").unwrap();
    std::fs::write(f.path().join("gone.txt"), "gone\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);

    std::fs::write(f.path().join("keep.txt"), "changed\n").unwrap();
    std::fs::remove_file(f.path().join("gone.txt")).unwrap();
    std::fs::write(f.path().join("new.txt"), "new\n").unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "--quiet", "-m", "second"]);

    let repo = Repo::open(f.path()).unwrap();
    let changes = repo.changes(head_of(&repo)).unwrap();

    let described: Vec<(&str, &ChangeKind)> =
        changes.iter().map(|c| (c.path.as_str(), &c.kind)).collect();
    assert_eq!(
        described,
        [
            ("gone.txt", &ChangeKind::Deleted),
            ("keep.txt", &ChangeKind::Modified),
            ("new.txt", &ChangeKind::Added),
        ],
        "sorted by path so the list does not jump around between commits"
    );
}

/// A tree diff reports the directories along a changed path as changed too.
/// Those are not files and must not reach the changed-file list, or every
/// commit in a deep tree is padded with entries nobody can open.
#[test]
fn directories_are_left_out_of_the_changed_file_list() {
    let f = Fixture::empty();
    std::fs::create_dir_all(f.path().join("src/deep/nested")).unwrap();
    std::fs::write(f.path().join("src/deep/nested/a.txt"), "one\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);

    std::fs::write(f.path().join("src/deep/nested/a.txt"), "two\n").unwrap();
    std::fs::write(f.path().join("src/deep/nested/b.txt"), "new\n").unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "--quiet", "-m", "change"]);

    let repo = Repo::open(f.path()).unwrap();
    let changes = repo.changes(head_of(&repo)).unwrap();

    let paths: Vec<&str> = changes.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(
        paths,
        ["src/deep/nested/a.txt", "src/deep/nested/b.txt"],
        "got {changes:?}"
    );
}

#[test]
fn changes_are_reported_against_the_first_parent_of_a_merge() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("base.txt"), "base\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);

    f.git(&["checkout", "--quiet", "-b", "side"]);
    std::fs::write(f.path().join("side.txt"), "side\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "side"]);

    f.git(&["checkout", "--quiet", "main"]);
    f.git(&["merge", "--quiet", "--no-ff", "-m", "merge side", "side"]);

    let repo = Repo::open(f.path()).unwrap();
    let merge = repo
        .history(usize::MAX)
        .unwrap()
        .into_iter()
        .find(|c| c.summary == "merge side")
        .unwrap();
    let changes = repo.changes(merge.id).unwrap();

    let paths: Vec<&str> = changes.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(paths, ["side.txt"], "a merge shows what it brought in");
}

#[test]
fn a_rename_is_reported_as_one_change_not_two() {
    let f = Fixture::empty();
    let body = (0..40).map(|i| format!("line {i}\n")).collect::<String>();
    std::fs::write(f.path().join("before.txt"), &body).unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);

    std::fs::rename(f.path().join("before.txt"), f.path().join("after.txt")).unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "--quiet", "-m", "rename"]);

    let repo = Repo::open(f.path()).unwrap();
    let changes = repo.changes(head_of(&repo)).unwrap();

    assert_eq!(changes.len(), 1, "got {changes:?}");
    assert_eq!(changes[0].path, "after.txt");
    assert_eq!(
        changes[0].kind,
        ChangeKind::Renamed {
            from: "before.txt".into()
        }
    );
}

#[test]
fn a_file_diff_marks_added_and_removed_lines() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("f.txt"), "alpha\nbeta\ngamma\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);

    std::fs::write(f.path().join("f.txt"), "alpha\nBETA\ngamma\n").unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "--quiet", "-m", "change"]);

    let repo = Repo::open(f.path()).unwrap();
    let diff = repo.file_diff(head_of(&repo), "f.txt").unwrap();

    assert!(!diff.binary);
    assert!(
        diff.lines.contains(&DiffLine::Removed("beta".into())),
        "expected the old line: {:?}",
        diff.lines
    );
    assert!(diff.lines.contains(&DiffLine::Added("BETA".into())));
    assert!(diff.lines.contains(&DiffLine::Context("alpha".into())));
}

#[test]
fn a_file_diff_of_an_added_file_is_all_additions() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("f.txt"), "one\ntwo\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "root"]);

    let repo = Repo::open(f.path()).unwrap();
    let diff = repo.file_diff(head_of(&repo), "f.txt").unwrap();

    assert_eq!(
        diff.lines,
        [DiffLine::Added("one".into()), DiffLine::Added("two".into())],
        "a new file has no context and no removals"
    );
}

#[test]
fn a_file_diff_of_a_deleted_file_is_all_removals() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("f.txt"), "one\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "root"]);
    std::fs::remove_file(f.path().join("f.txt")).unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "--quiet", "-m", "delete"]);

    let repo = Repo::open(f.path()).unwrap();
    let diff = repo.file_diff(head_of(&repo), "f.txt").unwrap();

    assert_eq!(diff.lines, [DiffLine::Removed("one".into())]);
}

#[test]
fn a_binary_file_is_flagged_rather_than_rendered() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("blob.bin"), [0u8, 1, 2, 0, 3]).unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "binary"]);

    let repo = Repo::open(f.path()).unwrap();
    let diff = repo.file_diff(head_of(&repo), "blob.bin").unwrap();

    assert!(diff.binary);
    assert!(
        diff.lines.is_empty(),
        "binary content must not be dumped into the view"
    );
}

#[test]
fn a_large_unchanged_region_is_elided_into_hunks() {
    let f = Fixture::empty();
    let body: String = (0..100).map(|i| format!("line {i}\n")).collect();
    std::fs::write(f.path().join("f.txt"), &body).unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);

    let changed = body.replace("line 50\n", "CHANGED\n");
    std::fs::write(f.path().join("f.txt"), &changed).unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "--quiet", "-m", "change"]);

    let repo = Repo::open(f.path()).unwrap();
    let diff = repo.file_diff(head_of(&repo), "f.txt").unwrap();

    assert!(
        diff.lines.len() < 20,
        "only the changed region and its context belong in the view, got {} lines",
        diff.lines.len()
    );
    assert!(
        diff.lines.iter().any(|l| matches!(l, DiffLine::Hunk(_))),
        "a hunk header marks where the elision happened: {:?}",
        diff.lines
    );
}

#[test]
fn asking_for_a_path_that_did_not_change_is_an_empty_diff() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("a.txt"), "a\n").unwrap();
    std::fs::write(f.path().join("b.txt"), "b\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);
    std::fs::write(f.path().join("a.txt"), "changed\n").unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "--quiet", "-m", "change"]);

    let repo = Repo::open(f.path()).unwrap();
    let diff = repo.file_diff(head_of(&repo), "b.txt").unwrap();

    assert!(diff.lines.is_empty());
}
