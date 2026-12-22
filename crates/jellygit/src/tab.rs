//! One open repository: its worker, and what the worker has said so far.
//!
//! The worker is `jg_app`'s. GPUI draws only when told something changed, so
//! the worker's wake-up is a message on a channel that a task on the UI thread
//! waits on, and each one drains whatever has arrived and redraws once.
//!
//! How each part of the tab is drawn lives beside the part: the history in
//! `history.rs`, the sidebar in `sidebar.rs`, the commit in `detail.rs`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use futures::StreamExt as _;
use gpui_kit::component::diff::{DiffFile, DiffState};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Pixels, Point,
    ScrollStrategy, SharedString, Subscription, Task, UniformListScrollHandle, Window,
};
use jg_app::search::Search;
use jg_app::session::Place;
use jg_app::settings::{Collapsed, DetailSide, Settings};
use jg_app::watch::{Change, Watch};
use jg_app::worker::{Loaded, Reply, Request, Worker};
use jg_git::{FileChange, FileDiff, ObjectId, Scope, Stash};

use crate::actions::Acts;
use crate::patch;
use crate::remote::Remote;
use crate::sidebar::Fold;
use crate::work::{View, Work};
use jg_app::conflicts::ConflictsState;
use jg_app::remote::Diverged;
use jg_git::InProgress;

/// Where a tab is in opening its repository.
pub enum State {
    /// Nothing asked for: the welcome screen.
    Empty,
    Opening,
    Open(Box<Loaded>),
    /// The folder is not inside a repository; the path is the one asked for.
    NotARepository(PathBuf),
    Failed(SharedString),
}

/// The commit open in the detail pane, and what has been read of it.
#[derive(Default)]
pub struct Detail {
    pub commit: Option<ObjectId>,
    /// `None` until they arrive.
    pub changes: Option<Vec<FileChange>>,
    pub file: Option<String>,
    pub diff: Option<Shown>,
    /// Diffs already read for this commit, so going back to a file is free.
    cache: HashMap<String, FileDiff>,
}

impl Detail {
    /// Forget the diffs read so far, which were taken with other settings.
    pub fn forget_diffs(&mut self) {
        self.cache.clear();
        self.diff = None;
    }
}

/// One file's diff, as the pane shows it.
pub enum Shown {
    Diff(Entity<DiffState>),
    Binary,
    /// Nothing changed in the text: a mode change, or an empty file added.
    Empty,
    /// A diff the view could not read, and why: said, rather than passed off
    /// as a file with nothing in it.
    Unreadable(String),
}

pub struct Tab {
    /// What the tab is on: asked for until the worker says where the
    /// repository actually is, which is often a directory or two above.
    pub path: Option<PathBuf>,
    pub state: State,
    pub selected: Option<usize>,
    pub scope: Scope,
    pub search: Search,
    /// The search box. Made on first draw: a text input needs the window.
    pub search_input: Option<Entity<InputState>>,
    pub scroll: UniformListScrollHandle,
    /// The row under the pointer, whose branch line the graph keeps bright.
    pub hovered: Option<usize>,
    /// The history list's, for the arrow keys.
    pub focus: FocusHandle,
    pub detail: Detail,
    pub stashes: Vec<Stash>,
    /// The stash open in the commit pane, by its commit.
    pub shown_stash: Option<ObjectId>,
    /// What is folded in the sidebar: the app's setting, a copy kept here
    /// and sent back up when it changes.
    pub collapsed: Collapsed,
    /// The graph line under the pointer: the row of the commit it belongs
    /// to, its colour, and where the pointer is, to name it there.
    pub track: Option<(usize, u16, Point<Pixels>)>,
    /// Whether diffs wrap long lines: the app's setting.
    pub wrap: bool,
    /// Where the commit pane goes: the app's setting.
    pub detail_side: DetailSide,
    /// Where the last session left this repository, put back once its
    /// history has been read, and then forgotten.
    restore: Option<Place>,
    /// The row the background read was last pointed at, so drawing the same
    /// unread rows again does not ask again.
    filling_from: Option<usize>,
    watch_files: bool,
    /// Whether hiding a ref is written to disk. Off in tests.
    saves: bool,
    watch: Option<Watch>,
    watching: Option<PathBuf>,
    /// What is going on inside each cloned submodule, by path, once it has
    /// been read. One with nothing going on is left out.
    pub submodule_states: Option<std::collections::HashMap<String, jg_git::Submodule>>,
    /// Where the focus is held while a dialog is open.
    pub dialog_focus: FocusHandle,
    /// Whether the rows' text is still being read, which a search counts over.
    pub filling: bool,
    /// A dialog with no text box just opened: the next frame gives it the
    /// focus, so that Escape reaches it.
    pub focus_dialog: bool,
    /// Why the repository is not being watched, where it should be.
    pub watch_error: Option<String>,
    /// What a repository made here calls its first branch: the setting.
    pub initial_branch: String,
    /// How tall a history row is: the density setting.
    pub row_h: f32,
    pub(crate) worker: Worker,
    /// Waits on the worker's wake-ups for as long as the tab lives.
    _replies: Task<()>,
    pub(crate) subscriptions: Vec<Subscription>,
    /// Which screen the tab is on.
    pub view: View,
    /// The working tree and the Changes screen's state.
    pub work: Work,
    /// Fetch, pull and push: which remote, and the questions they raise.
    pub remote: Remote,
    /// The commit, ref and remote dialogs.
    pub acts: Acts,
    /// The Conflicts screen's state: the shared one.
    pub conflicts: ConflictsState,
    /// A merge, rebase, cherry-pick or revert that has stopped.
    pub in_progress: Option<InProgress>,
    /// Whether the last read of the working tree had conflicts, so that
    /// arriving at them can be told from sitting in them.
    pub was_conflicted: bool,
    /// The inline conflict view's, to bring a conflict into view.
    pub conflict_scroll: UniformListScrollHandle,
    /// A write is out: the others wait for it.
    pub busy: bool,
    /// What went wrong with the last thing asked for, until dismissed.
    pub error: Option<SharedString>,
    /// What the last write did, for the status bar.
    pub note: Option<SharedString>,
    /// The write out is a commit, so the message box clears when it lands.
    pub(crate) committing: bool,
    /// A commit landed while no window was to hand: the boxes clear on the
    /// next draw.
    pub(crate) clear_boxes_later: bool,
}

/// What the app needs to hear about from a tab, beyond redrawing it.
pub enum Event {
    /// A repository opened, at this root.
    Opened(PathBuf),
    /// The toolbar's Open button.
    OpenAnother,
    /// The toolbar's theme switch.
    ToggleTheme,
    /// The status bar's palette hint.
    ShowPalette,
    /// A submodule's row: open it in a tab of its own.
    OpenSubmodule(PathBuf),
    /// A diff header's Wrap button.
    ToggleWrap,
    /// One of the app's own screens, from the nav.
    Show(crate::app::AppScreen),
    /// The sidebar folded or unfolded something: the setting, as it now is.
    Folded(Collapsed),
}

impl EventEmitter<Event> for Tab {}

impl Tab {
    pub fn new(
        path: Option<PathBuf>,
        restore: Option<Place>,
        settings: &Settings,
        saves: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let (wake, mut woken) = futures::channel::mpsc::unbounded::<()>();
        let worker = Worker::spawn(move || {
            let _ = wake.unbounded_send(());
        });
        worker.send(Request::Options(settings.options));
        worker.send(Request::HistoryLimit(settings.history_limit));

        let replies = cx.spawn(async move |this, cx| {
            while woken.next().await.is_some() {
                // A burst of wake-ups is one redraw: the replies behind all of
                // them are drained by the first.
                while woken.try_recv().is_ok() {}
                if this.update(cx, |tab, cx| tab.take_replies(cx)).is_err() {
                    break;
                }
            }
        });

        let state = match &path {
            Some(path) => {
                worker.send(Request::Open(path.clone()));
                State::Opening
            }
            None => State::Empty,
        };

        Self {
            path,
            state,
            selected: None,
            scope: Scope::default(),
            search: Search::default(),
            search_input: None,
            scroll: UniformListScrollHandle::new(),
            hovered: None,
            focus: cx.focus_handle(),
            detail: Detail::default(),
            stashes: Vec::new(),
            shown_stash: None,
            collapsed: settings.collapsed.clone(),
            track: None,
            wrap: settings.diff_wrap,
            detail_side: settings.detail_side,
            restore,
            filling_from: None,
            watch_files: settings.watch_files,
            saves,
            watch: None,
            watching: None,
            watch_error: None,
            dialog_focus: cx.focus_handle(),
            focus_dialog: false,
            filling: false,
            submodule_states: Default::default(),
            initial_branch: settings.initial_branch.clone(),
            row_h: settings.density.row_height(),
            worker,
            _replies: replies,
            subscriptions: Vec::new(),
            view: View::default(),
            work: Work::default(),
            acts: Acts::default(),
            conflicts: ConflictsState {
                context: settings.conflict_context,
                opens: settings.conflict_view,
                ..Default::default()
            },
            in_progress: None,
            was_conflicted: false,
            conflict_scroll: UniformListScrollHandle::new(),
            remote: Remote {
                pull_asks: settings.pull_asks,
                // A repository just opened is looked at: fetched if stale.
                // Not in a test start, which must not reach out to the
                // network behind the repository it opens.
                fetch_due: saves,
                ..Default::default()
            },
            busy: false,
            error: None,
            note: None,
            committing: false,
            clear_boxes_later: false,
        }
    }

    /// Open `path` in this tab, in place of whatever it had.
    pub fn open(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.path = Some(path.to_path_buf());
        self.state = State::Opening;
        self.worker.send(Request::Open(path.to_path_buf()));
        cx.notify();
    }

    pub fn loaded(&self) -> Option<&Loaded> {
        match &self.state {
            State::Open(loaded) => Some(loaded),
            _ => None,
        }
    }

    /// The name the tab bar shows: the repository's folder.
    pub fn title(&self) -> SharedString {
        match &self.path {
            Some(path) => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string())
                .into(),
            None => "New tab".into(),
        }
    }

    /// Where this tab is in its history, for the session: the selected commit
    /// and the one at the top of the view, by id so a fetch in between does
    /// not move them. One not read yet is still wherever it was left.
    pub fn place(&self) -> Place {
        if let Some(place) = self.restore {
            return place;
        }
        let Some(loaded) = self.loaded() else {
            return Place::default();
        };
        let offset = self.scroll.0.borrow().base_handle.offset();
        let top = (-f32::from(offset.y) / self.row_h).max(0.0) as usize;
        Place {
            selected: self
                .selected
                .and_then(|i| loaded.commits.get(i))
                .map(|c| c.id),
            top: loaded.commits.get(top).map(|c| c.id),
        }
    }

    /// The search box, made the first time the tab is drawn.
    pub fn search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = &self.search_input {
            return input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search commits"));
        self.subscriptions
            .push(cx.subscribe_in(&input, window, Self::on_search));
        self.search_input = Some(input.clone());
        input
    }

    /// Typing runs the search; Enter and Shift+Enter step through it.
    fn on_search(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.search.query = input.read(cx).value().to_string();
                if let State::Open(loaded) = &self.state {
                    self.search.run(&loaded.commits);
                }
                if let Some(row) = self.search.current() {
                    self.go_to(row, cx);
                }
                cx.notify();
            }
            InputEvent::PressEnter { shift, .. } => self.step_search(!shift, cx),
            _ => {}
        }
    }

    pub fn step_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(row) = self.search.step(forward) {
            self.go_to(row, cx);
        }
        cx.notify();
    }

    /// Select `row` and bring it into view.
    pub fn go_to(&mut self, row: usize, cx: &mut Context<Self>) {
        self.select(row, cx);
        self.scroll.scroll_to_item(row, ScrollStrategy::Center);
    }

    /// Open the commit at `row` in the detail pane.
    pub fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(id) = self.loaded().and_then(|l| l.commits.get(row)).map(|c| c.id) else {
            return;
        };
        if self.selected == Some(row) {
            return;
        }
        self.selected = Some(row);
        self.shown_stash = None;
        self.detail = Detail {
            commit: Some(id),
            ..Default::default()
        };
        self.worker.send(Request::Changes(id));
        cx.notify();
    }

    /// Go to the commit `id`, if it is in the history that is loaded.
    pub fn go_to_commit(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        let row = self
            .loaded()
            .and_then(|l| l.commits.iter().position(|c| c.id == id));
        if let Some(row) = row {
            self.go_to(row, cx);
        }
    }

    /// Fold a sidebar section, remote or folder away, or open it again.
    pub fn toggle_fold(&mut self, fold: Fold, cx: &mut Context<Self>) {
        match fold {
            Fold::Section(section) => self.collapsed.toggle(section),
            Fold::Remote(name) => self.collapsed.toggle_remote(&name),
            Fold::Folder(key) => self.collapsed.toggle_folder(&key),
        }
        cx.emit(Event::Folded(self.collapsed.clone()));
        cx.notify();
    }

    /// Whether the ref `full` (`refs/heads/main`) is kept out of the history.
    pub fn is_hidden(&self, full: &str) -> bool {
        self.loaded().is_some_and(|l| l.hidden.contains(full))
    }

    /// Keep `names` out of the history, or let them back in, and remember it
    /// for this repository. The selection and the search go, as they do when
    /// the scope changes: both are row numbers in a history about to be
    /// walked again.
    pub fn set_hidden(
        &mut self,
        names: Vec<String>,
        hide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let State::Open(loaded) = &mut self.state else {
            return;
        };
        for name in names {
            if hide {
                loaded.hidden.insert(name);
            } else {
                loaded.hidden.remove(&name);
            }
        }
        if self.saves {
            jg_app::hidden::save(&loaded.path, &loaded.hidden);
        }
        let set = loaded.hidden.clone();
        self.selected = None;
        self.detail = Detail::default();
        self.search.clear();
        if let Some(input) = &self.search_input {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.worker.send(Request::Hidden(set));
        cx.notify();
    }

    /// Open a stash in the commit pane. It is a commit on top of the one it
    /// was made on, so below its own header it is shown as one.
    pub fn show_stash(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        if self.shown_stash == Some(id) {
            return;
        }
        self.selected = None;
        self.shown_stash = Some(id);
        self.detail = Detail {
            commit: Some(id),
            ..Default::default()
        };
        self.worker.send(Request::Changes(id));
        cx.notify();
    }

    /// Close the commit pane.
    pub fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.shown_stash = None;
        self.detail = Detail::default();
        cx.notify();
    }

    /// Move the selection up or down a row, as the arrow keys do.
    pub fn move_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(count) = self.loaded().map(|l| l.commits.len()) else {
            return;
        };
        let row = match (self.selected, down) {
            (None, _) => 0,
            (Some(row), true) => (row + 1).min(count.saturating_sub(1)),
            (Some(row), false) => row.saturating_sub(1),
        };
        self.select(row, cx);
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
    }

    /// Whether the submodule `entry` is checked out somewhere other than
    /// where this repository records it, and whether it has changes of its
    /// own.
    ///
    /// The status, refreshed whenever the files change, has the last word:
    /// `entry` was read with the history, which is not read again when only
    /// a submodule moves, so on its own it goes on saying "moved" after the
    /// submodule is put back.
    pub fn submodule_shows(&self, entry: &jg_git::SubmoduleEntry) -> (bool, bool) {
        match &self.submodule_states {
            Some(states) => {
                let state = states.get(&entry.path).copied().unwrap_or_default();
                (state.commit_changed, state.dirty())
            }
            None => (entry.moved(), false),
        }
    }

    pub fn select_file(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(id) = self.detail.commit else { return };
        self.detail.file = Some(path.clone());
        match self.detail.cache.get(&path).cloned() {
            Some(diff) => self.show_diff(&path, &diff, cx),
            None => {
                self.detail.diff = None;
                self.worker.send(Request::Diff(id, path));
            }
        }
        cx.notify();
    }

    fn show_diff(&mut self, path: &str, diff: &FileDiff, cx: &mut Context<Self>) {
        self.detail.diff = Some(if diff.binary {
            Shown::Binary
        } else if diff.lines.is_empty() {
            Shown::Empty
        } else {
            match DiffFile::parse(&patch::text(path, diff)) {
                Ok(files) => Shown::Diff(cx.new(|cx| DiffState::new(files, cx))),
                Err(e) => Shown::Unreadable(e.to_string()),
            }
        });
    }

    pub fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if scope == self.scope {
            return;
        }
        // Row numbers mean nothing in the history about to replace this one.
        self.scope = scope;
        self.selected = None;
        self.detail = Detail::default();
        self.worker.send(Request::Scope(scope));
        cx.notify();
    }

    pub fn reload(&mut self) {
        self.worker.send(Request::Reload);
        self.worker.send(Request::Status);
    }

    /// Point the background read at `row`, if it is not there already.
    pub fn fill_from(&mut self, row: usize) {
        if self.filling_from != Some(row) {
            self.filling_from = Some(row);
            self.worker.send(Request::Fill { from: row });
        }
    }

    fn take_replies(&mut self, cx: &mut Context<Self>) {
        let replies: Vec<Reply> = self.worker.drain().collect();
        for reply in replies {
            match reply {
                Reply::Opened(loaded) => self.opened(loaded, cx),
                Reply::NotARepository(at) => self.state = State::NotARepository(at),
                Reply::Details {
                    generation,
                    from,
                    details,
                } => {
                    // Rows are numbered within one walk; text still in flight
                    // from before the history was read again is about commits
                    // that are no longer there.
                    let State::Open(loaded) = &mut self.state else {
                        continue;
                    };
                    if loaded.generation != generation {
                        continue;
                    }
                    let rows = from..from + details.len();
                    for (row, one) in rows.clone().zip(details) {
                        if let Some(commit) = loaded.commits.get_mut(row) {
                            commit.details = Some(one);
                        }
                    }
                    self.search.extend(&loaded.commits, rows);
                }
                Reply::Changes(id, changes) => {
                    if self.detail.commit == Some(id) {
                        // The first file straight away: opening a commit to
                        // then have to click again is a wasted step.
                        if let Some(first) = changes.first() {
                            let path = first.path.clone();
                            self.detail.file = Some(path.clone());
                            self.worker.send(Request::Diff(id, path));
                        }
                        self.detail.changes = Some(changes);
                    }
                }
                Reply::Diff(id, path, diff) => {
                    if self.detail.commit == Some(id) {
                        if self.detail.file.as_deref() == Some(path.as_str()) {
                            self.show_diff(&path, &diff, cx);
                        }
                        self.detail.cache.insert(path, diff);
                    }
                }
                Reply::Stashes(stashes) => {
                    if let Some(shown) = self.shown_stash
                        && !stashes.iter().any(|s| s.id == Some(shown))
                    {
                        self.close_detail(cx);
                    }
                    self.stashes = stashes;
                }
                Reply::Status(status) => {
                    self.conflicts.reconcile(&status);
                    self.status_read(status);
                }
                Reply::InProgress(state) => self.in_progress = state.map(|s| *s),
                Reply::Filled(generation) => {
                    if self.loaded().is_some_and(|l| l.generation == generation) {
                        self.filling = false;
                    }
                }
                Reply::Submodules(states) => self.submodule_states = Some(states),
                Reply::Conflict { path, file } => self.conflicts.loaded(&path, file.map(|f| *f)),
                Reply::SubmoduleConflict { path, conflict } => {
                    self.conflicts.loaded_submodule(&path, conflict)
                }
                Reply::WorkPatch {
                    path,
                    staged,
                    patch,
                    whole,
                } => self.patch_read(path, staged, *patch, whole, cx),
                Reply::Done(note) => {
                    self.done(None, cx);
                    self.note = Some(note.into());
                    self.send_queued(cx);
                }
                Reply::PushRejected { remote, branch } => {
                    self.remote.rejected = Some((remote, branch));
                    self.focus_dialog = true;
                }
                Reply::Diverged {
                    remote,
                    branch,
                    onto,
                    ahead,
                    behind,
                } => self.diverged(Diverged {
                    remote,
                    branch,
                    onto,
                    ahead,
                    behind,
                }),
                Reply::Failed(message) => {
                    self.busy = false;
                    self.committing = false;
                    // While open, a failure is about one action, not the
                    // repository: it is shown over the screen, to dismiss.
                    if matches!(self.state, State::Open(_)) {
                        self.error = Some(message.into());
                    } else {
                        self.state = State::Failed(message.into());
                    }
                }
                _ => {}
            }
        }
        self.follow_the_conflicts();
        cx.notify();
    }

    fn opened(&mut self, loaded: Box<Loaded>, cx: &mut Context<Self>) {
        // The root git found, not the folder that was picked. Said once, in
        // the status bar: it is an ordinary way to open one.
        let asked = self.path.replace(loaded.path.clone());
        if asked.is_some_and(|asked| asked != loaded.path) {
            self.note = Some(
                format!(
                    "Opened the repository above it, at {}",
                    loaded.path.display()
                )
                .into(),
            );
        }
        cx.emit(Event::Opened(loaded.path.clone()));
        self.filling_from = None;

        // A history read again is not necessarily a different one: the
        // watcher re-reads whenever a ref moves, and dropping the selection
        // then would take the commit out from under somebody reading it.
        let row_of = |id: ObjectId| loaded.commits.iter().position(|c| c.id == id);
        let restore = self.restore.take();
        let keep = self.detail.commit.or(restore.and_then(|p| p.selected));
        let row = keep.and_then(row_of);
        let top = restore.and_then(|p| p.top).and_then(row_of);

        self.search.run(&loaded.commits);
        self.watch(&loaded.path, &loaded.git_dir);
        let first = !matches!(self.state, State::Open(_));
        // Its rows' text is still on its way, until the worker says otherwise.
        self.filling = true;
        self.state = State::Open(loaded);

        self.selected = None;
        match row {
            Some(row) if self.detail.commit.is_some() => self.selected = Some(row),
            Some(row) => self.select(row, cx),
            None => self.detail = Detail::default(),
        }
        if let Some(top) = top {
            self.scroll.scroll_to_item(top, ScrollStrategy::Top);
        }
        if first {
            self.fetch_if_stale(cx);
        }
    }

    /// Watch the repository for changes made outside the app — an editor
    /// saving, a commit in a terminal — and read it again when they happen.
    fn watch(&mut self, path: &Path, git_dir: &Path) {
        if !self.watch_files || self.watching.as_deref() == Some(path) {
            return;
        }
        // The tab's own sender: a file changing in a background repository
        // has to reach the worker that holds it. The reply wakes the window.
        let sender = self.worker.sender();
        let started = Watch::spawn(path, git_dir, move |change| {
            let _ = sender.send(Request::Status);
            if change == Change::Refs {
                let _ = sender.send(Request::Reload);
            }
        });
        match started {
            Ok(watch) => {
                self.watch = Some(watch);
                self.watching = Some(path.to_path_buf());
                self.watch_error = None;
            }
            // Refresh still works: said on the Settings screen, not as an error.
            Err(why) => {
                self.watch = None;
                self.watching = None;
                self.watch_error = Some(why);
            }
        }
    }

    /// The settings changed from `old` to `new`: put what this tab reads with
    /// in force, and read again where that changes what is read.
    pub fn apply_settings(&mut self, old: &Settings, new: &Settings, cx: &mut Context<Self>) {
        if new.options != old.options {
            self.worker.send(Request::Options(new.options));
        }
        if new.history_limit != old.history_limit {
            self.worker.send(Request::HistoryLimit(new.history_limit));
        }
        if new.options != old.options || new.history_limit != old.history_limit {
            if new.options.diff_context != old.options.diff_context {
                // A diff already read was taken with the old context.
                self.detail.forget_diffs();
                if let Some(file) = self.detail.file.clone() {
                    self.select_file(file, cx);
                }
            }
            self.reload();
        }
        self.wrap = new.diff_wrap;
        self.detail_side = new.detail_side;
        self.remote.pull_asks = new.pull_asks;
        self.initial_branch = new.initial_branch.clone();
        self.row_h = new.density.row_height();
        self.conflicts.opens = new.conflict_view;
        if self.conflicts.context != new.conflict_context {
            self.conflicts.context = new.conflict_context;
            self.conflicts.rebuild();
        }
        if new.watch_files != old.watch_files {
            self.watch_files = new.watch_files;
            if new.watch_files {
                if let Some((path, git_dir)) =
                    self.loaded().map(|l| (l.path.clone(), l.git_dir.clone()))
                {
                    self.watch(&path, &git_dir);
                }
            } else {
                self.watch = None;
                self.watching = None;
                self.watch_error = None;
            }
        }
        cx.notify();
    }

    /// Escape: a dialog open is put away; otherwise, in the search box, the
    /// search is cleared.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = self.work.state.pending_discard.is_some()
            || self.work.stashing.is_some()
            || self.remote.rejected.is_some()
            || self.remote.diverged.is_some()
            || self.acts.naming.is_some()
            || self.acts.tagging.is_some()
            || self.acts.rewording.is_some()
            || self.acts.resetting.is_some()
            || self.acts.rebasing.is_some()
            || self.acts.remote.is_some()
            || self.acts.confirming.is_some()
            || self.acts.stashes;
        if dialog {
            self.dismiss_dialogs(cx);
            return;
        }
        let Some(input) = self.search_input.clone() else {
            return;
        };
        if gpui_kit::Focusable::focus_handle(input.read(cx), cx).is_focused(window)
            && !self.search.query.is_empty()
        {
            // The box emptied is a change like any other: the search runs
            // again, over nothing, and lets every row back in.
            input.update(cx, |i, cx| i.set_value("", window, cx));
            self.search.query.clear();
            if let State::Open(loaded) = &self.state {
                self.search.run(&loaded.commits);
            }
            cx.notify();
        }
    }

    /// Put away whichever dialog is open, as its Cancel would.
    pub fn dismiss_dialogs(&mut self, cx: &mut Context<Self>) {
        if self.work.state.pending_discard.is_some() {
            self.answer_discard(false, cx);
        }
        if self.work.stashing.is_some() {
            self.answer_stash(false, cx);
        }
        if self.remote.rejected.is_some() {
            self.answer_rejected(false, cx);
        }
        if self.remote.diverged.is_some() {
            self.answer_diverged(None, cx);
        }
        if self.acts.resetting.is_some() {
            self.answer_reset(None, cx);
        }
        self.acts.naming = None;
        self.acts.tagging = None;
        self.acts.rewording = None;
        self.acts.rebasing = None;
        self.acts.remote = None;
        self.acts.confirming = None;
        self.acts.stashes = false;
        cx.notify();
    }

    /// `dismiss_dialogs`, for a dialog's backdrop and Escape.
    pub fn dismisser(&self, cx: &mut Context<Self>) -> impl Fn(&mut Window, &mut App) + 'static {
        let this = cx.entity().downgrade();
        move |_, cx| {
            this.update(cx, |t, cx| t.dismiss_dialogs(cx)).ok();
        }
    }

    /// Put the cursor in the history's search box, as Ctrl+F does.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_view(crate::work::View::History, cx);
        let input = self.search_input(window, cx);
        input.update(cx, |i, cx| i.focus(window, cx));
    }
}
