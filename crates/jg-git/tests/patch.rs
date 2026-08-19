//! Staging part of a file rather than all of it.
//!
//! The assertions that matter here are all of the same shape: act on one hunk
//! or one line, then read the index and the working tree back through `git` and
//! check that *only* that part moved. A patch that applies cleanly but takes
//! its neighbours with it is the failure worth catching.

mod support;

use jg_git::Chosen;
use support::Fixture;

/// Ten numbered lines, committed. Far enough apart that edits at the top and
/// the bottom land in separate hunks rather than being coalesced into one.
fn numbered() -> Fixture {
    let f = Fixture::empty();
    f.write(
        "n.txt",
        &(1..=20).fold(String::new(), |mut s, i| {
            s.push_str(&format!("line {i}\n"));
            s
        }),
    );
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "twenty lines"]);
    f
}

/// Edit the first and last lines, which is two hunks apart.
fn edit_both_ends(f: &Fixture) {
    let mut lines: Vec<String> = f.read("n.txt").lines().map(str::to_owned).collect();
    lines[0] = "TOP".into();
    lines[19] = "BOTTOM".into();
    f.write("n.txt", &(lines.join("\n") + "\n"));
}

/// What `path` looks like in the index, as a string.
fn staged(f: &Fixture, path: &str) -> String {
    f.git(&["show", &format!(":{path}")])
}

#[test]
fn a_files_changes_come_back_split_into_hunks() {
    let f = numbered();
    edit_both_ends(&f);

    let patch = f.repo().patch("n.txt", false).expect("patch");

    assert_eq!(patch.hunks.len(), 2, "{:#?}", patch.hunks);
    assert!(
        patch
            .preamble
            .first()
            .is_some_and(|l| l.starts_with("diff --git")),
        "{:?}",
        patch.preamble
    );
    assert!(!patch.binary);
}

#[test]
fn staging_one_hunk_leaves_the_other_in_the_working_tree() {
    let f = numbered();
    edit_both_ends(&f);
    let repo = f.repo();
    let patch = repo.patch("n.txt", false).expect("patch");

    let chosen = [Chosen::Whole, Chosen::Nothing];
    assert!(repo.stage_hunks(&patch, &chosen).expect("stage a hunk"));

    let index = staged(&f, "n.txt");
    assert!(index.contains("TOP"), "the chosen hunk should be staged");
    assert!(
        !index.contains("BOTTOM"),
        "the hunk that was not chosen must stay out of the index"
    );
    // And the file on disk is untouched either way: staging never edits it.
    let disk = f.read("n.txt");
    assert!(disk.contains("TOP") && disk.contains("BOTTOM"));
}

#[test]
fn staging_every_hunk_is_the_same_as_staging_the_file() {
    // The interesting property is that partial staging is a *restriction* of
    // whole-file staging, not a different operation with its own bugs.
    let whole = numbered();
    edit_both_ends(&whole);
    whole.repo().stage(&["n.txt"]).expect("stage");

    let piecemeal = numbered();
    edit_both_ends(&piecemeal);
    let repo = piecemeal.repo();
    let patch = repo.patch("n.txt", false).expect("patch");
    repo.stage_hunks(&patch, &[Chosen::Whole, Chosen::Whole])
        .expect("stage both hunks");

    assert_eq!(staged(&piecemeal, "n.txt"), staged(&whole, "n.txt"));
    assert!(
        piecemeal
            .repo()
            .status()
            .expect("status")
            .unstaged()
            .count()
            == 0
    );
}

#[test]
fn unstaging_one_hunk_puts_only_that_one_back() {
    let f = numbered();
    edit_both_ends(&f);
    let repo = f.repo();
    repo.stage(&["n.txt"]).expect("stage everything");

    let patch = repo.patch("n.txt", true).expect("staged patch");
    assert_eq!(patch.hunks.len(), 2);
    assert!(
        repo.unstage_hunks(&patch, &[Chosen::Nothing, Chosen::Whole])
            .expect("unstage a hunk")
    );

    let index = staged(&f, "n.txt");
    assert!(index.contains("TOP"), "the hunk left alone stays staged");
    assert!(
        !index.contains("BOTTOM"),
        "the chosen hunk should have come back out"
    );
    assert!(f.read("n.txt").contains("BOTTOM"), "the file is untouched");
}

#[test]
fn staging_one_line_leaves_the_rest_of_its_hunk_alone() {
    // Two edits close enough to land in the same hunk: this is the case whole-
    // hunk staging cannot express, and the reason line selection exists.
    let f = numbered();
    let mut lines: Vec<String> = f.read("n.txt").lines().map(str::to_owned).collect();
    lines[4] = "FIRST".into();
    lines[6] = "SECOND".into();
    f.write("n.txt", &(lines.join("\n") + "\n"));

    let repo = f.repo();
    let patch = repo.patch("n.txt", false).expect("patch");
    assert_eq!(patch.hunks.len(), 1, "the two edits share a hunk");

    // Take only the first change: its removed line and its added line.
    let body = &patch.hunks[0].lines;
    let wanted: Vec<usize> = body
        .iter()
        .enumerate()
        .filter(|(_, l)| l.text.contains("line 5") || l.text.contains("FIRST"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(wanted.len(), 2, "one removal and one addition");

    repo.stage_hunks(&patch, &[Chosen::Lines(wanted)])
        .expect("stage one line");

    let index = staged(&f, "n.txt");
    assert!(index.contains("FIRST"), "the chosen change is staged");
    assert!(
        !index.contains("SECOND"),
        "the change beside it must not come along"
    );
    assert!(index.contains("line 7"), "and its original line stays");
}

#[test]
fn unstaging_one_line_puts_only_that_line_back() {
    let f = numbered();
    let mut lines: Vec<String> = f.read("n.txt").lines().map(str::to_owned).collect();
    lines[4] = "FIRST".into();
    lines[6] = "SECOND".into();
    f.write("n.txt", &(lines.join("\n") + "\n"));

    let repo = f.repo();
    repo.stage(&["n.txt"]).expect("stage everything");
    let patch = repo.patch("n.txt", true).expect("staged patch");

    let body = &patch.hunks[0].lines;
    let wanted: Vec<usize> = body
        .iter()
        .enumerate()
        .filter(|(_, l)| l.text.contains("line 5") || l.text.contains("FIRST"))
        .map(|(i, _)| i)
        .collect();

    repo.unstage_hunks(&patch, &[Chosen::Lines(wanted)])
        .expect("unstage one line");

    let index = staged(&f, "n.txt");
    assert!(!index.contains("FIRST"), "the chosen change came back out");
    assert!(index.contains("line 5"), "its original line is back");
    assert!(
        index.contains("SECOND"),
        "the change beside it stays staged"
    );
}

#[test]
fn choosing_nothing_writes_nothing() {
    let f = numbered();
    edit_both_ends(&f);
    let repo = f.repo();
    let patch = repo.patch("n.txt", false).expect("patch");

    assert!(
        !repo
            .stage_hunks(&patch, &[Chosen::Nothing, Chosen::Nothing])
            .expect("stage nothing")
    );
    assert_eq!(repo.status().expect("status").staged().count(), 0);
}

#[test]
fn a_file_with_no_trailing_newline_survives_a_partial_stage() {
    // `\ No newline at end of file` belongs to the line above it. Dropping the
    // line without dropping the marker produces a patch git refuses, and
    // keeping the marker on a line that stayed silently truncates the file.
    let f = Fixture::empty();
    f.write(
        "n.txt",
        "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nlast",
    );
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "no trailing newline"]);
    f.write(
        "n.txt",
        "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nLAST",
    );

    let repo = f.repo();
    let patch = repo.patch("n.txt", false).expect("patch");
    assert_eq!(patch.hunks.len(), 2, "{:#?}", patch.hunks);

    // Take the hunk at the end, the one carrying the no-newline marker.
    repo.stage_hunks(&patch, &[Chosen::Nothing, Chosen::Whole])
        .expect("stage the last hunk");

    let index = staged(&f, "n.txt");
    assert!(
        index.ends_with("LAST"),
        "no newline was invented: {index:?}"
    );
    assert!(index.starts_with("one"), "the other hunk stayed out");
}

#[test]
fn a_binary_file_has_no_hunks_to_choose_between() {
    let f = Fixture::empty();
    f.write("readme.txt", "text\n");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "text"]);
    std::fs::write(f.path().join("blob.bin"), [0u8, 159, 146, 150, 0]).expect("write");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "binary"]);
    std::fs::write(f.path().join("blob.bin"), [0u8, 1, 2, 3, 0]).expect("write");

    let patch = f.repo().patch("blob.bin", false).expect("patch");

    assert!(patch.binary);
    assert!(patch.hunks.is_empty());
}

#[test]
fn an_unchanged_file_has_no_hunks() {
    let f = numbered();

    let patch = f.repo().patch("n.txt", false).expect("patch");

    assert!(patch.hunks.is_empty());
    assert!(patch.preamble.is_empty());
}

/// A path git would otherwise read as a glob must still resolve to the file.
///
/// `[b]` is a character class to git's pathspec parser and an ordinary name to
/// every filesystem this runs on, which is why it is the one used here.
#[test]
fn a_path_that_reads_as_a_pathspec_still_patches() {
    awkwardly_named("a[b].txt");
}

/// The same case with the character everyone thinks of first.
///
/// Windows forbids `*` in a filename outright, so there the file cannot be
/// created and the case cannot arise — which is a fact about the filesystem
/// rather than about this code. On Unix it is a perfectly ordinary name and a
/// perfectly good glob, so it is still worth covering there.
#[cfg(not(windows))]
#[test]
fn a_path_with_a_star_in_it_still_patches() {
    awkwardly_named("a*b.txt");
}

fn awkwardly_named(path: &str) {
    let f = Fixture::empty();
    f.write(path, "one\ntwo\nthree\n");
    f.git(&["add", "."]);
    f.git(&["commit", "--quiet", "-m", "odd name"]);
    f.write(path, "ONE\ntwo\nthree\n");

    let repo = f.repo();
    let patch = repo.patch(path, false).expect("patch");
    assert_eq!(patch.hunks.len(), 1);

    repo.stage_hunks(&patch, &[Chosen::Whole]).expect("stage");

    assert!(staged(&f, path).starts_with("ONE"));
}

/// Staging by hand and staging through the patch path must agree about what
/// the working tree then looks like, or the Changes screen will disagree with
/// itself the moment a partial stage happens.
#[test]
fn a_partly_staged_file_is_reported_on_both_sides() {
    let f = numbered();
    edit_both_ends(&f);
    let repo = f.repo();
    let patch = repo.patch("n.txt", false).expect("patch");
    repo.stage_hunks(&patch, &[Chosen::Whole, Chosen::Nothing])
        .expect("stage one hunk");

    let status = repo.status().expect("status");

    assert_eq!(status.staged().count(), 1);
    assert_eq!(status.unstaged().count(), 1);
}
