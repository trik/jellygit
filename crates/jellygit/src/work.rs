//! The working tree: what the Changes screen shows and does, apart from how
//! it is drawn (`changes.rs`).
//!
//! The rules — what can be committed, which files a click picks, which lines
//! of a patch — are `jg_app::changes`. What is here is how
//! they meet GPUI: the text boxes, the diff view built from a patch,
//! and the writes sent to the worker.

use std::rc::Rc;

use gpui_kit::component::diff::{DiffFile, DiffState};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::{AppContext as _, Context, Entity, SharedString, Window};
use jg_app::changes::{ChangesState, Selection, Side, commit_blocked};
use jg_app::worker::{Request, Write};
use jg_git::{Chosen, FileDiff, FileStatus, Patch, PatchLineKind, StashScope, Status};

use crate::patch;
use crate::tab::Tab;

/// Which screen a tab is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    History,
    Changes,
    Conflicts,
}

/// The selected file's diff, as the Changes screen shows it.
pub enum WorkDiff {
    /// A patch, one hunk to a file of the view so each has a header of its
    /// own to carry its button. `files[h]` is the name hunk `h` goes by.
    Hunks {
        state: Entity<DiffState>,
        files: Vec<SharedString>,
    },
    /// A file with no hunks to choose between — new, say — shown whole.
    Whole(Entity<DiffState>),
    Binary,
    Empty,
    /// A diff the view could not read, and why.
    Unreadable(String),
}

/// The stash dialog, while it is open.
#[derive(Default)]
pub struct Stashing {
    pub message: Option<Entity<InputState>>,
    pub untracked: bool,
    pub staged: bool,
}

/// The two lists, as indices into the status and the paths in order: worked
/// out once per read rather than once per row drawn, since a working tree can
/// hold tens of thousands of untracked files.
#[derive(Default)]
pub struct Lists {
    pub staged: Rc<Vec<usize>>,
    pub unstaged: Rc<Vec<usize>>,
    pub staged_paths: Rc<Vec<String>>,
    pub unstaged_paths: Rc<Vec<String>>,
}

impl Lists {
    fn of(status: &Status) -> Self {
        let pick = |staged: bool| -> Vec<usize> {
            status
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    // As Status::staged and Status::unstaged have it.
                    if staged {
                        e.index != FileStatus::Unmodified && !e.conflicted
                    } else {
                        e.worktree != FileStatus::Unmodified || e.conflicted
                    }
                })
                .map(|(i, _)| i)
                .collect()
        };
        let (staged, unstaged) = (pick(true), pick(false));
        let paths = |ix: &[usize]| ix.iter().map(|&i| status.entries[i].path.clone()).collect();
        Self {
            staged_paths: Rc::new(paths(&staged)),
            unstaged_paths: Rc::new(paths(&unstaged)),
            staged: Rc::new(staged),
            unstaged: Rc::new(unstaged),
        }
    }

    /// How many rows the list has: a heading for each half, and its files or
    /// a line saying there are none.
    pub fn len(&self) -> usize {
        2 + self.staged.len().max(1) + self.unstaged.len().max(1)
    }

    /// What row `i` is.
    pub fn row(&self, i: usize) -> ListRow {
        let staged = self.staged.len().max(1);
        match i {
            0 => ListRow::Heading(Side::Staged),
            i if i <= staged => match self.staged.get(i - 1) {
                Some(&e) => ListRow::File(Side::Staged, e),
                None => ListRow::Nothing(Side::Staged),
            },
            i if i == staged + 1 => ListRow::Heading(Side::Unstaged),
            i => match self.unstaged.get(i - staged - 2) {
                Some(&e) => ListRow::File(Side::Unstaged, e),
                None => ListRow::Nothing(Side::Unstaged),
            },
        }
    }
}

/// One row of the working-tree list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListRow {
    Heading(Side),
    /// A file: its side, and its index into the status.
    File(Side, usize),
    /// The line under a heading with nothing in it.
    Nothing(Side),
}

#[derive(Default)]
pub struct Work {
    pub status: Option<Status>,
    pub lists: Lists,
    /// What is typed and picked: the shared state.
    pub state: ChangesState,
    pub diff: Option<WorkDiff>,
    /// The two text boxes, made the first time the screen is drawn.
    pub summary: Option<Entity<InputState>>,
    pub body: Option<Entity<TextareaState>>,
    pub stashing: Option<Stashing>,
}

/// The name hunk `h` of `path` goes by in the diff view.
pub fn hunk_file(path: &str, h: usize) -> SharedString {
    format!("{path}#{h}").into()
}

/// Which hunk a view file name is, from [`hunk_file`].
pub fn hunk_of(file: &str) -> Option<usize> {
    file.rsplit_once('#')?.1.parse().ok()
}

impl Tab {
    /// Whether a commit could be made now; `None` when it can.
    pub fn commit_blocked(&self) -> Option<jg_app::changes::Blocked> {
        let committed = self.loaded().is_some_and(|l| l.head.target.is_some());
        commit_blocked(
            self.work.status.as_ref(),
            &self.work.state.summary,
            self.work.state.amend,
            committed,
        )
    }

    /// The summary and body boxes, made on first use: a text box needs the
    /// window.
    pub fn message_boxes(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Entity<TextareaState>) {
        if let (Some(s), Some(b)) = (&self.work.summary, &self.work.body) {
            return (s.clone(), b.clone());
        }
        let summary = cx.new(|cx| InputState::new(window, cx).placeholder("Summary"));
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .placeholder("Describe what changed and why. Wrap at 72.")
        });
        self.subscriptions
            .push(cx.subscribe_in(&summary, window, |tab, input, e, _, cx| {
                if matches!(e, InputEvent::Change) {
                    tab.work.state.summary = input.read(cx).value().to_string();
                    cx.notify();
                }
            }));
        self.subscriptions
            .push(cx.subscribe_in(&body, window, |tab, input, e, _, cx| {
                if matches!(e, InputEvent::Change) {
                    tab.work.state.body = input.read(cx).value().to_string();
                    cx.notify();
                }
            }));
        self.work.summary = Some(summary.clone());
        self.work.body = Some(body.clone());
        (summary, body)
    }

    /// Send a write, and hold every other write off until it comes back.
    pub fn write(&mut self, write: Write, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        self.worker.send(Request::Write(write));
        cx.notify();
    }

    pub fn show_view(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view != view {
            self.view = view;
            if view == View::Changes {
                // What is on disk may have moved since it was last read.
                self.worker.send(Request::Status);
            }
            cx.notify();
        }
    }

    /// A click on a file in one of the lists: `shift` and `command` pick
    /// several, a plain click picks one and shows its diff.
    pub fn click_file(
        &mut self,
        side: Side,
        order: &[String],
        path: &str,
        shift: bool,
        command: bool,
        cx: &mut Context<Self>,
    ) {
        let order: Vec<&str> = order.iter().map(String::as_str).collect();
        self.work.state.pick(side, &order, path, shift, command);
        if !shift && !command {
            self.select_file_change(side, path.to_owned());
        }
        cx.notify();
    }

    /// Show `path`'s diff on `side`. Until it arrives the pane is reading,
    /// not still showing the last file's.
    pub fn select_file_change(&mut self, side: Side, path: String) {
        let selection = Selection { side, path };
        if self.work.state.selection.as_ref() == Some(&selection) {
            return;
        }
        let w = &mut self.work;
        w.state.patch = None;
        w.state.diff = None;
        w.state.picked.clear();
        w.diff = None;
        self.worker.send(Request::WorkPatch {
            path: selection.path.clone(),
            staged: side == Side::Staged,
        });
        self.work.state.selection = Some(selection);
    }

    /// Stage or unstage `paths`, by which side they are on now.
    pub fn move_files(&mut self, side: Side, paths: Vec<String>, cx: &mut Context<Self>) {
        let write = match side {
            Side::Staged => Write::Unstage(paths),
            Side::Unstaged => Write::Stage(paths),
        };
        self.write(write, cx);
    }

    /// Ask before throwing `paths` away: discarding destroys work no commit
    /// holds.
    pub fn ask_discard(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        self.work.state.pending_discard = Some(paths);
        self.focus_dialog = true;
        cx.notify();
    }

    pub fn answer_discard(&mut self, discard: bool, cx: &mut Context<Self>) {
        if let Some(paths) = self.work.state.pending_discard.take()
            && discard
        {
            self.write(Write::Discard(paths), cx);
        }
        cx.notify();
    }

    /// Stage or unstage the hunk `h` of the file on show — or, once lines are
    /// being picked out, just those.
    pub fn move_hunk(&mut self, h: usize, cx: &mut Context<Self>) {
        let (Some(selection), Some(patch)) = (&self.work.state.selection, &self.work.state.patch)
        else {
            return;
        };
        let chosen = if self.work.state.picked.is_empty() {
            (0..patch.hunks.len())
                .map(|i| {
                    if i == h {
                        Chosen::Whole
                    } else {
                        Chosen::Nothing
                    }
                })
                .collect()
        } else {
            self.work.state.picked.chosen(patch.hunks.len())
        };
        // The patch the user chose against goes with the choice, so a re-read
        // in between cannot stage an edit they never saw.
        let write = Write::Hunks {
            path: selection.path.clone(),
            patch: Box::new(patch.clone()),
            chosen,
            staged: selection.side == Side::Staged,
        };
        self.write(write, cx);
    }

    pub fn toggle_line(&mut self, h: usize, line: usize, cx: &mut Context<Self>) {
        self.work.state.picked.toggle(h, line);
        cx.notify();
    }

    /// Tick or untick Amend. Ticking it with an empty box brings the last
    /// commit's message in, to edit rather than retype.
    pub fn set_amend(&mut self, amend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.work.state.amend = amend;
        if amend && self.work.state.summary.trim().is_empty() {
            let head = self.loaded().and_then(|l| {
                let target = l.head.target?;
                l.commits.iter().find(|c| c.id == target)?.details.clone()
            });
            if let Some(d) = head {
                self.set_message(&d.summary, &d.body, window, cx);
            }
        }
        cx.notify();
    }

    fn set_message(
        &mut self,
        summary: &str,
        body: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.work.state.summary = summary.to_owned();
        self.work.state.body = body.to_owned();
        if let Some(input) = &self.work.summary {
            input.update(cx, |i, cx| i.set_value(summary.to_owned(), window, cx));
        }
        if let Some(input) = &self.work.body {
            input.update(cx, |i, cx| i.set_value(body.to_owned(), window, cx));
        }
    }

    pub fn commit(&mut self, cx: &mut Context<Self>) {
        if self.commit_blocked().is_some() {
            return;
        }
        let (summary, body) = (
            self.work.state.summary.clone(),
            self.work.state.body.clone(),
        );
        let write = if self.work.state.amend {
            Write::Amend { summary, body }
        } else {
            Write::Commit { summary, body }
        };
        self.committing = true;
        self.write(write, cx);
    }

    /// A write landed. A commit clears the box only now: one git refused
    /// leaves the message where it can still be seen.
    pub fn done(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.busy = false;
        if std::mem::take(&mut self.committing) {
            self.work.state.committed();
            self.work.diff = None;
            match window {
                Some(window) => self.set_message("", "", window, cx),
                None => self.clear_boxes_later = true,
            }
        }
    }

    pub fn open_stash_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message =
            cx.new(|cx| InputState::new(window, cx).placeholder("A message, to know it by"));
        self.confirm_on_enter(&message, window, cx, |t, cx| t.answer_stash(true, cx));
        message.update(cx, |m, cx| m.focus(window, cx));
        self.work.stashing = Some(Stashing {
            message: Some(message),
            ..Default::default()
        });
        cx.notify();
    }

    pub fn answer_stash(&mut self, stash: bool, cx: &mut Context<Self>) {
        let Some(stashing) = self.work.stashing.take() else {
            return;
        };
        if stash {
            let message = stashing
                .message
                .map(|m| m.read(cx).value().to_string())
                .unwrap_or_default();
            let scope = if stashing.staged {
                StashScope::Staged
            } else if stashing.untracked {
                StashScope::WithUntracked
            } else {
                StashScope::Tracked
            };
            self.write(Write::StashPush { message, scope }, cx);
        }
        cx.notify();
    }

    /// The working tree, read again.
    pub fn status_read(&mut self, status: Status) {
        self.work.state.reconcile(&status);
        if self.work.state.selection.is_none() {
            self.work.diff = None;
        }
        // The patch on show described the tree before whatever prompted this
        // read: staging one hunk of three leaves two.
        if let Some(selection) = &self.work.state.selection {
            self.worker.send(Request::WorkPatch {
                path: selection.path.clone(),
                staged: selection.side == Side::Staged,
            });
        }
        // After the patch, so the diff on screen never waits on a look
        // inside every submodule.
        if self.loaded().is_some_and(|l| !l.submodules.is_empty()) {
            self.worker.send(Request::Submodules);
        }
        self.work.lists = Lists::of(&status);
        self.work.status = Some(status);
    }

    /// A file's patch arrived; show it if it is still the one selected.
    pub fn patch_read(
        &mut self,
        path: String,
        staged: bool,
        patch: Patch,
        whole: Option<FileDiff>,
        cx: &mut Context<Self>,
    ) {
        let wanted = self
            .work
            .state
            .selection
            .as_ref()
            .is_some_and(|s| s.path == path && (s.side == Side::Staged) == staged);
        if !wanted {
            return;
        }
        self.work.diff = Some(work_diff(&path, &patch, whole.as_ref(), cx));
        self.work.state.patched(patch, whole);
    }
}

/// Build the view of a file's changes: a patch hunk by hunk, or the whole file
/// when there are no hunks to choose between.
fn work_diff(
    path: &str,
    patch: &Patch,
    whole: Option<&FileDiff>,
    cx: &mut Context<Tab>,
) -> WorkDiff {
    if patch.binary || whole.is_some_and(|w| w.binary) {
        return WorkDiff::Binary;
    }
    if patch.hunks.is_empty() {
        return match whole.filter(|w| !w.lines.is_empty()) {
            Some(whole) => match DiffFile::parse(&patch::text(path, whole)) {
                Ok(files) => WorkDiff::Whole(cx.new(|cx| DiffState::new(files, cx))),
                Err(e) => WorkDiff::Unreadable(e.to_string()),
            },
            None => WorkDiff::Empty,
        };
    }
    let mut files = Vec::new();
    let mut parsed = Vec::new();
    for (h, hunk) in patch.hunks.iter().enumerate() {
        let name = hunk_file(path, h);
        let lines: Vec<jg_git::DiffLine> = hunk
            .lines
            .iter()
            .filter_map(|l| match l.kind {
                PatchLineKind::Context => Some(jg_git::DiffLine::Context {
                    old: l.old.unwrap_or_default(),
                    new: l.new.unwrap_or_default(),
                    text: l.text.clone(),
                }),
                PatchLineKind::Added => Some(jg_git::DiffLine::Added {
                    new: l.new.unwrap_or_default(),
                    text: l.text.clone(),
                }),
                PatchLineKind::Removed => Some(jg_git::DiffLine::Removed {
                    old: l.old.unwrap_or_default(),
                    text: l.text.clone(),
                }),
                PatchLineKind::NoNewline => None,
            })
            .collect();
        let one = FileDiff {
            lines,
            binary: false,
        };
        match DiffFile::parse(&patch::text(&name, &one)) {
            Ok(mut file) => {
                parsed.append(&mut file);
                files.push(name);
            }
            Err(e) => return WorkDiff::Unreadable(e.to_string()),
        }
    }
    WorkDiff::Hunks {
        state: cx.new(|cx| DiffState::new(parsed, cx)),
        files,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jg_git::StatusEntry;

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

    /// Both halves have their heading, and a half with nothing in it says so
    /// rather than vanishing.
    #[test]
    fn the_list_is_two_headings_and_their_files() {
        use FileStatus::*;
        let status = Status {
            entries: vec![
                entry("a", Modified, Unmodified),
                entry("b", Unmodified, Modified),
                entry("c", Added, Modified),
            ],
        };
        let lists = Lists::of(&status);
        let rows: Vec<ListRow> = (0..lists.len()).map(|i| lists.row(i)).collect();
        assert_eq!(
            rows,
            [
                ListRow::Heading(Side::Staged),
                ListRow::File(Side::Staged, 0),
                ListRow::File(Side::Staged, 2),
                ListRow::Heading(Side::Unstaged),
                ListRow::File(Side::Unstaged, 1),
                ListRow::File(Side::Unstaged, 2),
            ]
        );

        let clean = Lists::of(&Status::default());
        let rows: Vec<ListRow> = (0..clean.len()).map(|i| clean.row(i)).collect();
        assert_eq!(
            rows,
            [
                ListRow::Heading(Side::Staged),
                ListRow::Nothing(Side::Staged),
                ListRow::Heading(Side::Unstaged),
                ListRow::Nothing(Side::Unstaged),
            ]
        );
    }

    #[test]
    fn a_hunks_view_name_says_which_hunk_it_is() {
        assert_eq!(hunk_of(&hunk_file("src/a.rs", 3)), Some(3));
        // A path with a `#` in it still reads back the hunk, not the path's.
        assert_eq!(hunk_of(&hunk_file("notes/#1.md", 0)), Some(0));
        assert_eq!(hunk_of("src/a.rs"), None);
    }
}
