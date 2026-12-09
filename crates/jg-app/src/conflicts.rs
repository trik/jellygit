//! The Conflicts screen's state and rules, apart from how it is drawn: the
//! selected file's markers, the answer chosen for each hunk, the two views
//! built from them, and which conflict the inline view is on. Shared by both
//! front ends, so the two resolve the same way.
//!
//! It holds on to the parsed file rather than re-reading it, so a choice can be
//! changed after it has been written: once a resolution reaches disk the
//! markers are gone, and re-reading would leave nothing to choose between.

use jg_git::{Block, ConflictFile, InlineLine, Status, Take};

use crate::settings::FileView;

/// What the user asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Show this file, and read its markers.
    Select(String),
    /// Write the current choices for the selected file back to disk.
    Resolve {
        path: String,
        takes: Vec<Option<Take>>,
    },
    /// Take a whole side, for a file with no markers to choose between.
    TakeFile {
        path: String,
        take: Take,
    },
    /// Point a conflicted submodule at this commit.
    TakeSubmodule {
        path: String,
        commit: jg_git::ObjectId,
    },
    Abort,
    Resume,
    Refresh,
}

/// The two views of the selected file, rebuilt only when something changes.
///
/// The inline view is the whole file: rebuilding it every frame would mean
/// cloning thousands of lines sixty times a second to show the same thing.
#[derive(Default)]
pub struct Rendered {
    pub blocks: Vec<Block>,
    pub inline: Vec<InlineLine>,
    /// The row each conflict starts at, for stepping between them.
    pub starts: Vec<usize>,
}

#[derive(Default)]
pub struct ConflictsState {
    pub selected: Option<String>,
    /// The selected file's markers, once they arrive. `Some(None)` means it was
    /// read and has none — a binary file, or one side deleted it.
    pub file: Option<Option<ConflictFile>>,
    /// The selected conflict, where it is a submodule: it has no file, so no
    /// markers, and is answered by picking the commit it should point at.
    pub submodule: Option<jg_git::SubmoduleConflict>,
    /// One choice per hunk of the selected file.
    pub takes: Vec<Option<Take>>,
    pub layout: FileView,
    /// The two settings this screen reads, copied in at the top of every
    /// frame: `rebuild` and the file list both need them, and threading them
    /// down through each would be a parameter carried for its own sake.
    pub context: usize,
    pub opens: FileView,
    /// Which conflict the inline view is parked on.
    pub current: usize,
    /// A row to bring into view, acted on once.
    pub scroll_to: Option<usize>,
    pub rendered: Rendered,
    /// What is stopped, copied in each frame like `context`: it decides what
    /// git's "ours" and "theirs" are called.
    pub operation: Option<jg_git::Operation>,
}

impl ConflictsState {
    /// Rebuild both views from the file and the choices made so far.
    pub fn rebuild(&mut self) {
        let Some(Some(file)) = &self.file else {
            self.rendered = Rendered::default();
            return;
        };

        let inline = file.inline(&self.takes);
        self.rendered = Rendered {
            blocks: file.blocks(self.context),
            starts: jg_git::conflict_starts(&inline),
            inline,
        };
    }

    /// Step to the conflict `by` places from the current one, and scroll to it.
    pub fn step(&mut self, by: isize) {
        let total = self.rendered.starts.len();
        if total == 0 {
            return;
        }
        let next = (self.current as isize + by).rem_euclid(total as isize) as usize;
        self.current = next;
        self.scroll_to = Some(self.rendered.starts[next]);
    }
    /// Take the parse for `path`, if it is still the one being shown.
    pub fn loaded(&mut self, path: &str, file: Option<ConflictFile>) {
        if self.selected.as_deref() != Some(path) {
            return;
        }
        self.submodule = None;
        self.takes = vec![None; file.as_ref().map_or(0, ConflictFile::hunk_count)];
        self.file = Some(file);
        self.current = 0;
        self.scroll_to = None;
        self.rebuild();
    }

    /// Forget a selection the working tree no longer has a conflict for.
    pub fn reconcile(&mut self, status: &Status) {
        let gone = self
            .selected
            .as_ref()
            .is_some_and(|path| !status.conflicts().any(|e| &e.path == path));
        if gone {
            self.selected = None;
            self.file = None;
            self.submodule = None;
            self.takes.clear();
            self.rebuild();
        }
    }

    /// Take a submodule conflict for `path`, if it is still the one shown.
    pub fn loaded_submodule(&mut self, path: &str, conflict: jg_git::SubmoduleConflict) {
        if self.selected.as_deref() != Some(path) {
            return;
        }
        self.takes.clear();
        self.file = Some(None);
        self.submodule = Some(conflict);
        self.rebuild();
    }

    /// How many of the selected file's hunks have an answer.
    pub fn answered(&self) -> usize {
        self.takes.iter().filter(|t| t.is_some()).count()
    }

    /// Record a choice and write the file back with it.
    pub fn take(&mut self, path: &str, n: usize, take: Take) -> Action {
        // The answers are sized to the file by `loaded`. Growing them to fit an
        // index from somewhere else would leave a slot no hunk can ever fill,
        // and an answer set longer than the file reads downstream as "still
        // unresolved" — the file stays conflicted with nothing on screen
        // admitting it. Refusing keeps the two in step.
        if n >= self.takes.len() {
            return Action::Refresh;
        }
        // Clicking the side already taken puts the hunk back to conflicted,
        // which is the only way to undo a choice once it has reached disk.
        self.takes[n] = if self.takes[n] == Some(take) {
            None
        } else {
            Some(take)
        };
        self.current = n;
        self.rebuild();

        Action::Resolve {
            path: path.to_owned(),
            takes: self.takes.clone(),
        }
    }

    /// Show `path`: nothing read of it yet, nothing answered, and laid out the
    /// way a newly selected file opens.
    pub fn select(&mut self, path: &str) -> Action {
        self.selected = Some(path.to_owned());
        self.file = None;
        self.submodule = None;
        self.takes.clear();
        self.layout = self.opens;
        self.rebuild();
        Action::Select(path.to_owned())
    }

    /// Answer every hunk of the selected file with `take`.
    pub fn take_all(&mut self, take: Take) -> Option<Action> {
        let path = self.selected.clone()?;
        self.takes = vec![Some(take); self.takes.len()];
        self.rebuild();
        Some(Action::Resolve {
            path,
            takes: self.takes.clone(),
        })
    }
}

/// Where the screen goes when the working tree is read again: to the
/// Conflicts screen when conflicts first appear, whatever was on screen, and
/// away from it once the operation is over. `None` leaves it be — someone who
/// went back to the history mid-conflict meant to.
pub fn follow(
    on_conflicts: bool,
    conflicted: bool,
    was_conflicted: bool,
    stopped: bool,
) -> Option<bool> {
    if conflicted && !was_conflicted {
        Some(true)
    } else if on_conflicts && !stopped {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jg_git::{FileStatus, StatusEntry};

    fn conflicted(path: &str) -> StatusEntry {
        StatusEntry {
            path: path.into(),
            index: FileStatus::Modified,
            worktree: FileStatus::Modified,
            from: None,
            conflicted: true,
            index_lines: None,
            worktree_lines: None,
            submodule: None,
        }
    }

    fn parse(text: &str) -> ConflictFile {
        jg_git::parse_conflicts(text).expect("markers")
    }

    const TWO_HUNKS: &str = "\
<<<<<<< HEAD
one
=======
two
>>>>>>> other
between
<<<<<<< HEAD
three
=======
four
>>>>>>> other
";

    /// Answering a hunk the file does not have used to grow the answers past
    /// the number of hunks, which reads downstream as "something is still
    /// unanswered": the file then stays conflicted with nothing on screen to
    /// say why. Refusing is loud by comparison.
    #[test]
    fn an_answer_for_a_hunk_the_file_does_not_have_is_refused() {
        let mut c = ConflictsState {
            selected: Some("a.rs".into()),
            ..Default::default()
        };
        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        c.take("a.rs", 2, Take::Theirs);

        assert_eq!(c.takes, vec![None, None]);
        assert_eq!(c.answered(), 0);
    }

    #[test]
    fn every_hunk_can_be_answered_with_either_side() {
        let mut c = ConflictsState {
            selected: Some("a.rs".into()),
            ..Default::default()
        };
        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        c.take("a.rs", 0, Take::Theirs);
        c.take("a.rs", 1, Take::Ours);

        assert_eq!(c.takes, vec![Some(Take::Theirs), Some(Take::Ours)]);
    }

    #[test]
    fn loading_a_file_gives_it_one_slot_per_hunk() {
        let mut c = ConflictsState {
            selected: Some("a.rs".into()),
            ..Default::default()
        };

        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        assert_eq!(c.takes.len(), 2);
        assert_eq!(c.answered(), 0);
    }

    /// A parse that arrives after the user has clicked to another file would
    /// otherwise be shown against the wrong one.
    #[test]
    fn a_parse_for_a_file_no_longer_shown_is_dropped() {
        let mut c = ConflictsState {
            selected: Some("b.rs".into()),
            ..Default::default()
        };

        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        assert!(c.file.is_none());
        assert!(c.takes.is_empty());
    }

    #[test]
    fn taking_a_side_records_it_and_asks_for_the_write() {
        let mut c = ConflictsState {
            selected: Some("a.rs".into()),
            ..Default::default()
        };
        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        let action = c.take("a.rs", 1, Take::Theirs);

        assert_eq!(c.takes, [None, Some(Take::Theirs)]);
        assert_eq!(
            action,
            Action::Resolve {
                path: "a.rs".into(),
                takes: vec![None, Some(Take::Theirs)]
            }
        );
    }

    /// Once a resolution is written the markers are gone from the file, so
    /// clicking the same side again is the only way back to a conflicted hunk.
    #[test]
    fn taking_the_same_side_twice_puts_the_hunk_back() {
        let mut c = ConflictsState {
            selected: Some("a.rs".into()),
            ..Default::default()
        };
        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        c.take("a.rs", 0, Take::Ours);
        c.take("a.rs", 0, Take::Ours);

        assert_eq!(c.takes[0], None);
        assert_eq!(c.answered(), 0);
    }

    #[test]
    fn a_selection_that_is_no_longer_conflicted_is_dropped() {
        let mut c = ConflictsState {
            selected: Some("a.rs".into()),
            file: Some(None),
            ..Default::default()
        };

        c.reconcile(&Status {
            entries: vec![conflicted("b.rs")],
        });

        assert_eq!(c.selected, None);
        assert!(c.file.is_none());
    }

    #[test]
    fn a_selection_that_is_still_conflicted_survives() {
        let mut c = ConflictsState {
            selected: Some("a.rs".into()),
            ..Default::default()
        };

        c.reconcile(&Status {
            entries: vec![conflicted("a.rs")],
        });

        assert_eq!(c.selected.as_deref(), Some("a.rs"));
    }

    #[test]
    fn conflicts_appearing_open_the_screen_and_the_end_closes_it() {
        assert_eq!(follow(false, true, false, true), Some(true));
        assert_eq!(
            follow(false, true, true, true),
            None,
            "left alone mid-conflict"
        );
        assert_eq!(follow(true, false, true, false), Some(false));
        assert_eq!(
            follow(true, false, true, true),
            None,
            "every conflict answered, nothing continued yet: Continue is on that screen"
        );
    }
}
