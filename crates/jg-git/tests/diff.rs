mod support;

use jg_git::{ChangeKind, DiffLine, Repo, Scope};
use support::Fixture;

/// The commit a test just made.
fn head_of(repo: &Repo) -> jg_git::ObjectId {
    repo.history(1, Scope::All).unwrap()[0].id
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
        .history(usize::MAX, Scope::All)
        .unwrap()
        .into_iter()
        .find(|c| c.summary() == Some("merge side"))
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
    let texts: Vec<&str> = diff.lines.iter().map(|l| l.text()).collect();
    assert!(texts.contains(&"beta"), "expected the old line: {texts:?}");
    assert!(texts.contains(&"BETA"));
    assert!(texts.contains(&"alpha"));

    assert!(
        diff.lines
            .iter()
            .any(|l| matches!(l, DiffLine::Removed { text, .. } if text == "beta"))
    );
    assert!(
        diff.lines
            .iter()
            .any(|l| matches!(l, DiffLine::Added { text, .. } if text == "BETA"))
    );
    assert!(
        diff.lines
            .iter()
            .any(|l| matches!(l, DiffLine::Context { text, .. } if text == "alpha"))
    );
}

/// The diff view puts old and new line numbers in their own columns, so every
/// line has to know where it sits on each side.
#[test]
fn diff_lines_carry_their_line_numbers() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("f.txt"), "a\nb\nc\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);

    std::fs::write(f.path().join("f.txt"), "a\nB\nc\n").unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "--quiet", "-m", "change"]);

    let repo = Repo::open(f.path()).unwrap();
    let diff = repo.file_diff(head_of(&repo), "f.txt").unwrap();

    // Numbering is 1-based, as every other diff tool prints it.
    let first = diff
        .lines
        .iter()
        .find(|l| l.text() == "a")
        .expect("context line");
    assert_eq!(first.old_line(), Some(1));
    assert_eq!(first.new_line(), Some(1));

    let removed = diff
        .lines
        .iter()
        .find(|l| l.text() == "b")
        .expect("removed line");
    assert_eq!(removed.old_line(), Some(2));
    assert_eq!(
        removed.new_line(),
        None,
        "a removed line exists only on the old side"
    );

    let added = diff
        .lines
        .iter()
        .find(|l| l.text() == "B")
        .expect("added line");
    assert_eq!(
        added.old_line(),
        None,
        "an added line exists only on the new side"
    );
    assert_eq!(added.new_line(), Some(2));

    let last = diff
        .lines
        .iter()
        .find(|l| l.text() == "c")
        .expect("trailing context");
    assert_eq!(last.old_line(), Some(3));
    assert_eq!(last.new_line(), Some(3));
}

/// When a change adds more lines than it removes, everything below it shifts on
/// the new side but not the old. The two columns have to diverge accordingly.
#[test]
fn line_numbers_diverge_after_an_uneven_change() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("f.txt"), "a\nb\nc\n").unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);

    // One line becomes three, so the tail shifts down by two.
    std::fs::write(f.path().join("f.txt"), "a\nx\ny\nz\nc\n").unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "--quiet", "-m", "change"]);

    let repo = Repo::open(f.path()).unwrap();
    let diff = repo.file_diff(head_of(&repo), "f.txt").unwrap();

    let tail = diff
        .lines
        .iter()
        .find(|l| l.text() == "c")
        .expect("trailing context");
    assert_eq!(tail.old_line(), Some(3));
    assert_eq!(
        tail.new_line(),
        Some(5),
        "the new side shifted by the two added lines"
    );
}

/// A hunk header belongs to neither side and must not claim a line number.
#[test]
fn a_hunk_header_has_no_line_numbers() {
    let f = Fixture::empty();
    let body: String = (0..100).map(|i| format!("line {i}\n")).collect();
    std::fs::write(f.path().join("f.txt"), &body).unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);
    std::fs::write(
        f.path().join("f.txt"),
        body.replace("line 50\n", "CHANGED\n"),
    )
    .unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "--quiet", "-m", "change"]);

    let repo = Repo::open(f.path()).unwrap();
    let diff = repo.file_diff(head_of(&repo), "f.txt").unwrap();

    let header = diff
        .lines
        .iter()
        .find(|l| matches!(l, DiffLine::Hunk(_)))
        .expect("a header");
    assert_eq!(header.old_line(), None);
    assert_eq!(header.new_line(), None);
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
        [
            DiffLine::Added {
                new: 1,
                text: "one".into()
            },
            DiffLine::Added {
                new: 2,
                text: "two".into()
            },
        ],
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

    assert_eq!(
        diff.lines,
        [DiffLine::Removed {
            old: 1,
            text: "one".into()
        }]
    );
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

/// Two changes closer together than the context around them: the lines
/// between belong to both, but are shown once. The first change's trailing
/// context used to run on into the second, repeating lines — and as a patch
/// its hunks overlapped, which the diff view refuses to read at all.
#[test]
fn changes_close_together_share_their_context_without_repeating_it() {
    let f = Fixture::empty();
    let body: String = (0..30)
        .map(|i| {
            format!(
                "line {i}
"
            )
        })
        .collect();
    std::fs::write(f.path().join("f.txt"), &body).unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);

    let changed = body
        .replace(
            "line 10
", "ten
",
        )
        .replace(
            "line 12
", "twelve
",
        );
    std::fs::write(f.path().join("f.txt"), &changed).unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "--quiet", "-m", "change"]);

    let repo = Repo::open(f.path()).unwrap();
    let diff = repo.file_diff(head_of(&repo), "f.txt").unwrap();

    let old: Vec<u32> = diff
        .lines
        .iter()
        .filter_map(|l| match l {
            DiffLine::Context { old, .. } | DiffLine::Removed { old, .. } => Some(*old),
            _ => None,
        })
        .collect();
    assert!(
        old.windows(2).all(|w| w[0] < w[1]),
        "each old line once, in order: {old:?}"
    );
    assert_eq!(old, (8..=16).collect::<Vec<_>>());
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

const METHODS: &str = "\
impl Thing {
    pub fn first(&self) -> u32 {
        let a = 1;
        let b = 2;
        let c = 3;
        let d = 4;
        a + b + c + d
    }
}
";

/// The header names the method changed, both in a commit's diff and in the
/// working tree's — git's own rule would name the `impl` around it.
#[test]
fn a_hunk_header_names_the_function_it_is_in() {
    let f = Fixture::empty();
    std::fs::write(f.path().join("t.rs"), METHODS).unwrap();
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "base"]);
    std::fs::write(f.path().join("t.rs"), METHODS.replace("d = 4", "d = 40")).unwrap();
    f.git(&["commit", "--quiet", "-am", "change"]);

    let repo = Repo::open(f.path()).unwrap();
    let diff = repo.file_diff(head_of(&repo), "t.rs").unwrap();
    let header = diff
        .lines
        .iter()
        .find_map(|l| match l {
            DiffLine::Hunk(text) => Some(text.clone()),
            _ => None,
        })
        .expect("a header");
    assert!(
        header.ends_with("@@ pub fn first(&self) -> u32"),
        "{header}"
    );

    std::fs::write(
        f.path().join("t.rs"),
        METHODS.replace("a + b + c + d", "a + b + c"),
    )
    .unwrap();
    let patch = repo.patch("t.rs", false).unwrap();
    assert_eq!(patch.hunks[0].section, " pub fn first(&self) -> u32");
}
