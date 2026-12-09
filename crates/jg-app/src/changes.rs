//! The Changes screen's rules and the state it keeps, apart from how it is
//! drawn: which files are picked out and on which side, which lines of a
//! patch, what is typed in the message box, and whether it can be committed.
//! Shared by both front ends, so the two stage and commit the same way.

use std::collections::BTreeSet;

use jg_git::{Chosen, FileDiff, Patch, Status, StatusEntry};

/// Which half of the working tree a file was picked from. The same path can be
/// in both, with different content in each, so a selection is not a path alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Staged,
    Unstaged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub side: Side,
    pub path: String,
}

/// `1 hunk`, `3 hunks`.
pub fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// Why the commit button is not available. Ordered by how much it matters:
/// a conflict has to be dealt with before anything else is worth saying.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    NoRepository,
    Conflicts,
    NothingToAmend,
    NothingStaged,
    NoSummary,
}

impl Blocked {
    pub fn message(self) -> &'static str {
        match self {
            Blocked::NoRepository => "No repository open.",
            Blocked::Conflicts => "Resolve the conflicts first.",
            Blocked::NothingToAmend => "There is no commit to amend yet.",
            Blocked::NothingStaged => "Stage something to commit.",
            Blocked::NoSummary => "A commit needs a summary.",
        }
    }
}

/// The length a summary is expected to stay inside, as git's own tooling
/// assumes when it formats a log.
pub const SUMMARY_BUDGET: usize = 72;

/// Whether a commit can be made, and if not, the first reason it cannot.
///
/// Amending needs nothing staged — rewording on its own is a normal thing to
/// want — but it does need a commit to amend, which an unborn branch has not
/// got. `committed` says whether there is one.
pub fn commit_blocked(
    status: Option<&Status>,
    summary: &str,
    amend: bool,
    committed: bool,
) -> Option<Blocked> {
    let Some(status) = status else {
        return Some(Blocked::NoRepository);
    };
    if status.has_conflicts() {
        return Some(Blocked::Conflicts);
    }
    if amend && !committed {
        return Some(Blocked::NothingToAmend);
    }
    if !amend && status.staged().next().is_none() {
        return Some(Blocked::NothingStaged);
    }
    if summary.trim().is_empty() {
        return Some(Blocked::NoSummary);
    }
    None
}

/// Split a path into the directory to mute and the file name to keep.
///
/// The name is what identifies a file in a list of thirty; the directory is
/// context. The design system asks for the two to be styled apart for exactly
/// that reason.
pub fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(at) => path.split_at(at + 1),
        None => ("", path),
    }
}

/// The letter a file list puts in its status column, for one side of the entry.
pub fn letter(entry: &StatusEntry, side: Side) -> char {
    if entry.conflicted {
        return 'U';
    }
    let status = match side {
        Side::Staged => entry.index,
        Side::Unstaged => entry.worktree,
    };
    status.letter().unwrap_or('·')
}

/// Which lines of which hunks the user has picked out.
///
/// Empty means "no line selection", which is what makes the per-hunk buttons
/// the plain reading of the screen until someone starts choosing lines.
#[derive(Default)]
pub struct Picked {
    lines: std::collections::BTreeSet<(usize, usize)>,
}

impl Picked {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    pub fn toggle(&mut self, hunk: usize, line: usize) {
        if !self.lines.remove(&(hunk, line)) {
            self.lines.insert((hunk, line));
        }
    }

    pub fn has(&self, hunk: usize, line: usize) -> bool {
        self.lines.contains(&(hunk, line))
    }

    /// The selection as the patch layer wants it: one entry per hunk.
    pub fn chosen(&self, hunks: usize) -> Vec<Chosen> {
        (0..hunks)
            .map(|h| {
                let lines: Vec<usize> = self
                    .lines
                    .iter()
                    .filter(|(hunk, _)| *hunk == h)
                    .map(|(_, line)| *line)
                    .collect();
                if lines.is_empty() {
                    Chosen::Nothing
                } else {
                    Chosen::Lines(lines)
                }
            })
            .collect()
    }
}

#[derive(Default)]
pub struct ChangesState {
    pub summary: String,
    pub body: String,
    pub selection: Option<Selection>,
    /// The selected file's changes, hunk by hunk, and what the screen stages
    /// from. Held rather than re-read so a choice acts on what was on screen.
    pub patch: Option<Patch>,
    /// The whole-file view, for a file with no hunks to choose between.
    pub diff: Option<FileDiff>,
    /// Whether the next commit replaces the last one rather than adding to it.
    pub amend: bool,
    /// Lines picked out of the patch, when the user is choosing more finely
    /// than a whole hunk. Cleared whenever the patch underneath it changes:
    /// line 4 of hunk 2 means nothing once the hunks have been recut.
    pub picked: Picked,
    /// Paths waiting on a "really throw this away?" answer. Discarding is the
    /// one action here that destroys work no commit holds.
    pub pending_discard: Option<Vec<String>>,
    /// Files picked out together, to stage or discard at once: Ctrl+click adds
    /// or drops one, Shift+click takes a range. Always on one side — `marked_on`
    /// — because the same path in the other list is a different change.
    marked: BTreeSet<String>,
    marked_on: Option<Side>,
    /// Where a Shift+click range starts: the last file clicked without Shift.
    anchor: Option<String>,
}

impl ChangesState {
    /// Clear the message box, once a commit has actually been written.
    pub fn committed(&mut self) {
        self.summary.clear();
        self.body.clear();
        self.amend = false;
        self.selection = None;
        self.patch = None;
        self.diff = None;
        self.picked.clear();
        self.marked.clear();
        self.marked_on = None;
        self.anchor = None;
    }

    /// Take a freshly read patch, and forget which lines were picked out of the
    /// last one. Line 4 of hunk 2 means nothing once the hunks have been recut,
    /// and a selection that survives a restage would act on lines nobody chose.
    pub fn patched(&mut self, patch: Patch, whole: Option<FileDiff>) {
        self.patch = Some(patch);
        self.diff = whole;
        self.picked.clear();
    }

    /// Drop a selection that the working tree no longer has, so the diff pane
    /// does not keep showing a file that has been staged away or discarded.
    pub fn reconcile(&mut self, status: &Status) {
        let still_there = self.selection.as_ref().is_some_and(|s| match s.side {
            Side::Staged => status.staged().any(|e| e.path == s.path),
            Side::Unstaged => status.unstaged().any(|e| e.path == s.path),
        });
        if !still_there {
            self.selection = None;
            self.patch = None;
            self.diff = None;
            self.picked.clear();
        }

        // Picked files that were staged away or discarded are not picked any
        // more; neither is a range anchored on one of them.
        if let Some(side) = self.marked_on {
            let there: BTreeSet<&str> = match side {
                Side::Staged => status.staged().map(|e| e.path.as_str()).collect(),
                Side::Unstaged => status.unstaged().map(|e| e.path.as_str()).collect(),
            };
            self.marked.retain(|path| there.contains(path.as_str()));
            if self
                .anchor
                .as_deref()
                .is_some_and(|anchor| !there.contains(anchor))
            {
                self.anchor = None;
            }
        }
    }

    /// Whether `path` on `side` is one of the files picked out together.
    pub fn is_marked(&self, side: Side, path: &str) -> bool {
        self.marked_on == Some(side) && self.marked.contains(path)
    }

    /// A click on `path` in the `side` list, whose paths in order are `order`:
    /// on its own it picks that file alone, with `command` it adds or drops it,
    /// and with `shift` it picks everything from the last plain click to it.
    pub fn pick(&mut self, side: Side, order: &[&str], path: &str, shift: bool, command: bool) {
        if self.marked_on != Some(side) {
            self.marked.clear();
            self.anchor = None;
            self.marked_on = Some(side);
        }

        let from = self
            .anchor
            .as_deref()
            .and_then(|anchor| order.iter().position(|p| *p == anchor));
        let to = order.iter().position(|p| *p == path);
        match (shift, from, to) {
            (true, Some(from), Some(to)) => {
                if !command {
                    self.marked.clear();
                }
                let (lo, hi) = (from.min(to), from.max(to));
                self.marked
                    .extend(order[lo..=hi].iter().map(|p| (*p).to_owned()));
            }
            _ if command => {
                if !self.marked.remove(path) {
                    self.marked.insert(path.to_owned());
                }
                self.anchor = Some(path.to_owned());
            }
            _ => {
                self.marked = BTreeSet::from([path.to_owned()]);
                self.anchor = Some(path.to_owned());
            }
        }
    }

    /// Every picked file on `side`, in list order.
    pub fn targets_on(&self, side: Side, order: &[&str]) -> Vec<String> {
        if self.marked_on != Some(side) {
            return Vec::new();
        }
        order
            .iter()
            .filter(|p| self.marked.contains(**p))
            .map(|p| (*p).to_owned())
            .collect()
    }

    /// What a right-click on `path` acts on: every picked file, in list order,
    /// when it is one of them, and otherwise just itself.
    pub fn targets(&self, side: Side, order: &[&str], path: &str) -> Vec<String> {
        if self.is_marked(side, path) {
            self.targets_on(side, order)
        } else {
            vec![path.to_owned()]
        }
    }

    /// Whether any file is picked out on `side`.
    pub fn has_marks_on(&self, side: Side) -> bool {
        self.marked_on == Some(side) && !self.marked.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jg_git::FileStatus;

    fn entry(path: &str, index: FileStatus, worktree: FileStatus) -> StatusEntry {
        StatusEntry {
            path: path.into(),
            index,
            worktree,
            from: None,
            conflicted: false,
            index_lines: None,
            worktree_lines: None,
            submodule: None,
        }
    }

    fn status(entries: Vec<StatusEntry>) -> Status {
        Status { entries }
    }

    #[test]
    fn a_path_splits_into_directory_and_name() {
        assert_eq!(split_path("src/render/lane.rs"), ("src/render/", "lane.rs"));
        assert_eq!(split_path("README.md"), ("", "README.md"));
        assert_eq!(split_path(""), ("", ""));
    }

    /// A path ending in a slash has no name to show. It must not panic or slice
    /// past the end.
    #[test]
    fn a_trailing_slash_leaves_an_empty_name() {
        assert_eq!(split_path("target/"), ("target/", ""));
    }

    #[test]
    fn committing_needs_something_staged_and_something_said() {
        let nothing = status(vec![]);
        let staged = status(vec![entry(
            "a.rs",
            FileStatus::Modified,
            FileStatus::Unmodified,
        )]);

        assert_eq!(
            commit_blocked(Some(&nothing), "a summary", false, true),
            Some(Blocked::NothingStaged)
        );
        assert_eq!(
            commit_blocked(Some(&staged), "   ", false, true),
            Some(Blocked::NoSummary)
        );
        assert_eq!(
            commit_blocked(Some(&staged), "a summary", false, true),
            None
        );
        assert_eq!(
            commit_blocked(None, "a summary", false, true),
            Some(Blocked::NoRepository)
        );
    }

    /// An unstaged edit is not something to commit, however much of it there is.
    #[test]
    fn amending_needs_nothing_staged() {
        // Rewording on its own is a normal thing to want, and refusing it here
        // would mean reaching for the terminal to do it.
        let nothing = status(vec![]);

        assert_eq!(
            commit_blocked(Some(&nothing), "a better summary", true, true),
            None
        );
        assert_eq!(
            commit_blocked(Some(&nothing), "a better summary", false, true),
            Some(Blocked::NothingStaged)
        );
    }

    #[test]
    fn amending_still_needs_a_commit_to_amend() {
        let staged = status(vec![entry(
            "a.rs",
            FileStatus::Modified,
            FileStatus::Unmodified,
        )]);

        assert_eq!(
            commit_blocked(Some(&staged), "a summary", true, false),
            Some(Blocked::NothingToAmend)
        );
    }

    #[test]
    fn amending_still_needs_a_summary() {
        let nothing = status(vec![]);

        assert_eq!(
            commit_blocked(Some(&nothing), "  ", true, true),
            Some(Blocked::NoSummary)
        );
    }

    /// A conflict outranks everything, amend included: git will not write a
    /// commit with unmerged paths whichever button was pressed.
    #[test]
    fn a_conflict_blocks_an_amend_too() {
        let mut conflicted = entry("a.rs", FileStatus::Modified, FileStatus::Modified);
        conflicted.conflicted = true;

        assert_eq!(
            commit_blocked(Some(&status(vec![conflicted])), "a summary", true, true),
            Some(Blocked::Conflicts)
        );
    }

    #[test]
    fn an_unstaged_change_does_not_unblock_the_button() {
        let loose = status(vec![entry(
            "a.rs",
            FileStatus::Unmodified,
            FileStatus::Modified,
        )]);

        assert_eq!(
            commit_blocked(Some(&loose), "a summary", false, true),
            Some(Blocked::NothingStaged)
        );
    }

    /// Conflicts come first: a half-merged file is the thing to deal with, and
    /// git will refuse the commit anyway.
    #[test]
    fn a_conflict_outranks_every_other_reason() {
        let mut conflicted = entry("a.rs", FileStatus::Modified, FileStatus::Modified);
        conflicted.conflicted = true;

        let status = status(vec![conflicted]);

        assert_eq!(
            commit_blocked(Some(&status), "", false, true),
            Some(Blocked::Conflicts)
        );
    }

    #[test]
    fn each_side_of_an_entry_shows_its_own_letter() {
        let e = entry("a.rs", FileStatus::Added, FileStatus::Modified);

        assert_eq!(letter(&e, Side::Staged), 'A');
        assert_eq!(letter(&e, Side::Unstaged), 'M');
    }

    #[test]
    fn an_untracked_file_reads_as_an_addition() {
        let e = entry("a.rs", FileStatus::Unmodified, FileStatus::Untracked);

        assert_eq!(letter(&e, Side::Unstaged), 'A');
    }

    #[test]
    fn a_conflict_reads_as_unmerged_on_both_sides() {
        let mut e = entry("a.rs", FileStatus::Modified, FileStatus::Modified);
        e.conflicted = true;

        assert_eq!(letter(&e, Side::Staged), 'U');
        assert_eq!(letter(&e, Side::Unstaged), 'U');
    }

    /// Staging a file empties it out of the unstaged list. A selection left
    /// pointing there would show a diff of a file that is no longer in that
    /// half.
    #[test]
    fn a_selection_that_moved_sides_is_dropped() {
        let mut changes = ChangesState {
            selection: Some(Selection {
                side: Side::Unstaged,
                path: "a.rs".into(),
            }),
            diff: Some(FileDiff::default()),
            ..Default::default()
        };

        changes.reconcile(&status(vec![entry(
            "a.rs",
            FileStatus::Modified,
            FileStatus::Unmodified,
        )]));

        assert_eq!(changes.selection, None);
        assert_eq!(changes.diff, None);
    }

    #[test]
    fn a_selection_that_is_still_there_survives() {
        let mut changes = ChangesState {
            selection: Some(Selection {
                side: Side::Staged,
                path: "a.rs".into(),
            }),
            ..Default::default()
        };

        changes.reconcile(&status(vec![entry(
            "a.rs",
            FileStatus::Modified,
            FileStatus::Unmodified,
        )]));

        assert!(changes.selection.is_some());
    }

    const ORDER: [&str; 4] = ["a", "b", "c", "d"];

    fn marked(changes: &ChangesState) -> Vec<&str> {
        changes.marked.iter().map(String::as_str).collect()
    }

    #[test]
    fn a_plain_click_picks_one_file_alone() {
        let mut changes = ChangesState::default();
        changes.pick(Side::Unstaged, &ORDER, "b", false, true);
        changes.pick(Side::Unstaged, &ORDER, "c", false, false);
        assert_eq!(marked(&changes), ["c"]);
    }

    #[test]
    fn ctrl_click_adds_and_drops() {
        let mut changes = ChangesState::default();
        changes.pick(Side::Unstaged, &ORDER, "a", false, false);
        changes.pick(Side::Unstaged, &ORDER, "c", false, true);
        assert_eq!(marked(&changes), ["a", "c"]);
        changes.pick(Side::Unstaged, &ORDER, "a", false, true);
        assert_eq!(marked(&changes), ["c"]);
    }

    #[test]
    fn shift_click_takes_the_range_either_way() {
        let mut changes = ChangesState::default();
        changes.pick(Side::Unstaged, &ORDER, "c", false, false);
        changes.pick(Side::Unstaged, &ORDER, "a", true, false);
        assert_eq!(marked(&changes), ["a", "b", "c"]);
        // The anchor stays where the plain click put it.
        changes.pick(Side::Unstaged, &ORDER, "d", true, false);
        assert_eq!(marked(&changes), ["c", "d"]);
    }

    /// The same path in the other list is a different change.
    #[test]
    fn picking_on_the_other_side_starts_again() {
        let mut changes = ChangesState::default();
        changes.pick(Side::Unstaged, &ORDER, "a", false, false);
        changes.pick(Side::Unstaged, &ORDER, "b", false, true);
        changes.pick(Side::Staged, &ORDER, "c", false, true);
        assert_eq!(marked(&changes), ["c"]);
        assert!(!changes.is_marked(Side::Unstaged, "a"));
    }

    #[test]
    fn a_right_click_acts_on_everything_picked_or_on_itself() {
        let mut changes = ChangesState::default();
        changes.pick(Side::Unstaged, &ORDER, "d", false, false);
        changes.pick(Side::Unstaged, &ORDER, "b", false, true);
        assert_eq!(changes.targets(Side::Unstaged, &ORDER, "d"), ["b", "d"]);
        assert_eq!(changes.targets(Side::Unstaged, &ORDER, "a"), ["a"]);
    }

    #[test]
    fn a_picked_file_that_went_away_is_dropped() {
        let mut changes = ChangesState::default();
        changes.pick(Side::Unstaged, &["a.rs", "b.rs"], "a.rs", false, false);
        changes.pick(Side::Unstaged, &["a.rs", "b.rs"], "b.rs", false, true);

        changes.reconcile(&status(vec![entry(
            "b.rs",
            FileStatus::Unmodified,
            FileStatus::Modified,
        )]));

        assert_eq!(marked(&changes), ["b.rs"]);
    }

    #[test]
    fn picked_lines_are_grouped_under_the_hunk_they_belong_to() {
        let mut picked = Picked::default();
        picked.toggle(0, 3);
        picked.toggle(2, 1);
        picked.toggle(0, 7);

        assert_eq!(
            picked.chosen(3),
            [
                Chosen::Lines(vec![3, 7]),
                // A hunk nobody picked from is left alone rather than emptied.
                Chosen::Nothing,
                Chosen::Lines(vec![1]),
            ]
        );
    }

    #[test]
    fn picking_the_same_line_twice_puts_it_back() {
        let mut picked = Picked::default();
        picked.toggle(1, 4);
        picked.toggle(1, 4);

        assert!(picked.is_empty());
        assert_eq!(picked.chosen(2), [Chosen::Nothing, Chosen::Nothing]);
    }

    #[test]
    fn committing_clears_the_message() {
        let mut changes = ChangesState {
            summary: "a summary".into(),
            body: "a body".into(),
            ..Default::default()
        };

        changes.committed();

        assert!(changes.summary.is_empty());
        assert!(changes.body.is_empty());
    }
}
