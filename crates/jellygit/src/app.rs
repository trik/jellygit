//! The application: sidebar, commit graph, commit detail.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use egui::{Align, Color32, Layout, RichText, Sense, pos2, vec2};
use jg_git::{
    ChangeKind, Commit, FileChange, FileDiff, InProgress, Integrate, ObjectId, RefEntry, RefKind,
    Reset, Scope, Stash, Status,
};

use crate::clone::{self, CloneScreen};
use crate::commands::{self, Command, Commands, Scoped, Screen};
use crate::commit::{self, Action, Changes, Side};
use crate::conflicts::{self, Conflicts};
use crate::diff;
use crate::graph::{self, Metrics, Node};
use crate::hidden;
use crate::icons::{self, Icon};
use crate::owners;
use crate::prefs::Prefs;
use crate::recent::Recent;
use crate::search::Search;
use crate::session::{self, Place, Session};
use crate::settings::{DetailSide, Section, Settings};
use crate::style;
use crate::tokens::{Palette, Theme, chrome, radius, space, text};
use crate::tree;
use crate::watch::{Change, Watch};
use crate::welcome;
use crate::widgets;
use crate::worker::{Loaded, Reply, Request, Worker, Write};

/// Which screen the main area is showing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    History,
    Changes,
    Conflicts,
    Clone,
    Settings,
}

/// Which screen a change in the working tree should move to, if any.
///
/// The move happens when conflicts *appear*, not for as long as they are
/// there: a stopped merge is not something to leave someone to discover, but
/// someone who has clicked back to the history in the middle of one meant to
/// go there, and dragging them back on the next refresh would be a fight.
/// Leaving is the other way round — once the operation is over the tab is gone,
/// and staying would strand them on an empty screen.
/// The row a previously selected commit is on in a history just read again.
///
/// The row *number* is meaningless across a read — a commit made in the
/// meantime shifts everything down by one — so the commit is found by id. This
/// matters much more now that the watcher re-reads without being asked: a fetch
/// in another window would otherwise close whatever commit was being read.
fn reselect(previous: Option<ObjectId>, commits: &[Commit]) -> Option<usize> {
    let previous = previous?;
    commits.iter().position(|c| c.id == previous)
}

fn follow(view: View, conflicted: bool, was_conflicted: bool, stopped: bool) -> Option<View> {
    if conflicted && !was_conflicted {
        return Some(View::Conflicts);
    }
    if view == View::Conflicts && !stopped {
        return Some(View::History);
    }
    None
}

/// Which remote the fetch, pull and push buttons act on.
///
/// The user's own choice while it still exists, and otherwise what git would
/// have picked. Resolving it every frame rather than validating the choice when
/// the repository changes means opening another repository, or dropping a
/// remote in a terminal, needs no invalidation to stay honest — the stale name
/// simply stops matching and the default answers instead.
fn acting_on<'a>(
    remotes: &'a [String],
    default: Option<&'a str>,
    chosen: Option<&'a str>,
) -> Option<&'a str> {
    let known = |name: Option<&'a str>| name.filter(|n| remotes.iter().any(|r| r == n));

    known(chosen)
        .or_else(|| known(default))
        .or_else(|| remotes.first().map(String::as_str))
}

/// The changed-file list beside a commit's diff, matching the height the
/// design system gives a file row.
const FILE_LIST_W: f32 = 260.0;
const FILE_ROW_H: f32 = 22.0;

/// How long since the last fetch before a tab brought to the front fetches
/// again on its own.
const STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// What is being done to a remote, and what has been typed about it so far.
///
/// One state for the four, because they are one dialog: the same box, with a
/// different question in it. Holding the text here rather than reading it out
/// of the repository each frame is what lets a half-typed URL survive a
/// refresh landing underneath it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RemoteEdit {
    Add { name: String, url: String },
    Url { remote: String, url: String },
    Rename { remote: String, to: String },
    Remove { remote: String },
}

impl RemoteEdit {
    fn add() -> Self {
        RemoteEdit::Add {
            name: String::new(),
            url: String::new(),
        }
    }

    /// Started from the URL in force rather than from an empty box: this is an
    /// edit, and most of them change a word in a URL rather than replace it.
    fn url(remote: &str, current: Option<&str>) -> Self {
        RemoteEdit::Url {
            remote: remote.to_owned(),
            url: current.unwrap_or_default().to_owned(),
        }
    }

    /// Likewise a rename, which is usually a correction to the name.
    fn rename(remote: &str) -> Self {
        RemoteEdit::Rename {
            remote: remote.to_owned(),
            to: remote.to_owned(),
        }
    }

    fn remove(remote: &str) -> Self {
        RemoteEdit::Remove {
            remote: remote.to_owned(),
        }
    }
}

/// A pull that found both sides had moved, waiting on the user to say how to
/// reconcile them.
///
/// Nothing has been written at this point beyond the fetch, so dismissing this
/// is a complete answer: the repository is exactly as it was.
struct Diverged {
    remote: String,
    branch: String,
    onto: ObjectId,
    ahead: usize,
    behind: usize,
}

impl Diverged {
    /// What `onto` is called, for the buttons and the status bar.
    fn upstream(&self) -> String {
        format!("{}/{}", self.remote, self.branch)
    }

    /// The sentence the dialog leads with. In commits rather than numbers,
    /// because "1 commits" is the sort of thing that makes a tool look unfinished.
    fn summary(&self) -> String {
        let commits = |n: usize| {
            if n == 1 {
                "1 commit".to_owned()
            } else {
                format!("{n} commits")
            }
        };

        format!(
            "{} has {} that {} does not, and is missing {} from it.",
            self.branch,
            commits(self.ahead),
            self.upstream(),
            commits(self.behind),
        )
    }
}

/// Where the current branch is about to be rebased onto, while the dialog
/// asking about it is open.
#[derive(Clone)]
struct Rebasing {
    /// The commit itself, so what is rebased onto is what the user picked even
    /// if the branch it was picked from moves before they confirm.
    onto: ObjectId,
    /// What to call it: the branch's name, or a short hash for a bare commit.
    label: String,
}

/// A commit's message being rewritten, while the dialog is open.
struct Rewording {
    target: ObjectId,
    summary: String,
    body: String,
    /// Whether the summary has been handed focus yet; see [`Tagging`].
    focused: bool,
}

/// A tag being written, while the dialog is open.
struct Tagging {
    target: ObjectId,
    name: String,
    /// Empty makes it a lightweight tag — a plain pointer, with no object of
    /// its own to carry an author and a date.
    message: String,
    /// Whether the name field has been handed focus yet. Asking for it on
    /// every frame, as a one-field dialog can get away with, takes it straight
    /// back from the message field the moment that one is clicked into — so
    /// the message is typed into the name.
    focused: bool,
}

/// What the detail pane is showing for the selected commit.
#[derive(Default)]
struct Detail {
    commit: Option<ObjectId>,
    changes: Option<Vec<FileChange>>,
    /// Selected path, and its diff once it arrives.
    file: Option<String>,
    diff: Option<FileDiff>,
}

/// One open repository, and everything the window knows about it.
///
/// A tab owns its own [`Worker`], and therefore its own thread and its own
/// [`jg_git::Repo`]. That is not extravagance: it means a reply can only ever
/// arrive on the channel of the tab that asked for it, so a slow history walk
/// finishing in a background repository cannot land in the foreground one.
/// A shared worker would have to route replies by id and would get that wrong
/// exactly once, silently, in a way no test would catch.
///
/// There is always at least one. A tab with no repository is the empty state
/// the app has always had, rather than a separate case to write twice.
struct Tab {
    worker: Worker,
    /// What everything this tab draws is placed under. egui keeps a scroll
    /// area's position against its id, and without a tab's own the history,
    /// the sidebar and the diffs would share one: scroll far down one
    /// repository and the next comes up as far down its own.
    ui_id: egui::Id,
    /// What this tab was asked to open. Held apart from `repo` because the tab
    /// bar has to have something to call itself while the repository is still
    /// loading, and because the session is saved from these.
    path: Option<PathBuf>,
    repo: Option<Loaded>,
    error: Option<String>,
    /// Set between asking to open a repository and the reply arriving.
    opening: bool,
    /// A directory the user opened that holds no repository, and above which
    /// there is none either. Its own state rather than an error: there is
    /// something sensible to do about it, and the screen offers to do it.
    no_repository: Option<PathBuf>,
    /// Set while a write is in flight, so a second click cannot start another
    /// one on top of it.
    busy: bool,
    /// The last thing that happened, for the status bar.
    note: Option<String>,
    /// Whether the write in flight is a commit, so the message box is cleared
    /// only once one is actually written.
    committing: bool,

    /// Which screen this repository is showing. Per tab, so a stopped merge
    /// in one does not move you off the history you are reading in another.
    view: View,
    selected: Option<usize>,
    /// Finding a commit in the history that is loaded. Marks rows rather than
    /// filtering them — see [`crate::search`].
    search: Search,
    /// A row to bring into view on the next frame, set when a search steps to
    /// a match that is somewhere else entirely.
    scroll_to: Option<usize>,
    /// A row to put at the top of the history, as it was left: where
    /// `scroll_to` centres what it is sent to, this puts the view back.
    scroll_top: Option<usize>,
    /// The commit in the first row on screen, as of the last frame the
    /// history was drawn: what is saved, so the next run can scroll back to it.
    top: Option<ObjectId>,
    /// Where the last run left this tab, until the history it refers to has
    /// been read and it can be put back.
    restore: Option<Place>,
    /// Whether the history still has rows with no text — see [`crate::fill`].
    /// Worth saying out loud beside a search: "no matches" out of a history
    /// half of which has not been read is not an answer.
    filling: bool,
    /// The top row asked for last, so the worker is nudged when the view moves
    /// rather than once a frame while it sits still.
    filling_from: Option<usize>,
    /// The widest author name drawn so far in this walk, as `(generation,
    /// width)`. The author column is sized to it: grown as wider names scroll
    /// into view, never shrunk under the pointer, and started again when the
    /// history is read again.
    author_w: (u64, f32),
    /// Which refs the history is walked from. Not saved: like the remote
    /// picker, this lasts as long as the window. A view narrowed three days ago
    /// and forgotten is a repository that looks like it has lost commits.
    scope: Scope,
    detail: Detail,
    /// Diffs already fetched for the selected commit, so that clicking back and
    /// forth between files does not go to disk again.
    diff_cache: HashMap<String, FileDiff>,

    /// The working tree, as of the last refresh.
    status: Option<Status>,
    /// The merge, rebase or cherry-pick the repository is stopped in, if any.
    in_progress: Option<InProgress>,
    changes: Changes,
    conflicts: Conflicts,
    /// The new-branch dialog, when it is open.
    naming_branch: Option<NamingBranch>,
    /// The remote being added or changed, and what is being typed about it.
    editing_remote: Option<RemoteEdit>,
    /// Set with `editing_remote`, cleared on the first frame the dialog draws:
    /// which is when its first field asks for focus, and the only time it may.
    remote_dialog_opening: bool,
    /// A tag being named, and the commit it will point at.
    tagging: Option<Tagging>,
    /// A commit's message being rewritten.
    rewording: Option<Rewording>,
    /// The commits reachable from `HEAD` in the loaded history, and the walk
    /// generation and `HEAD` they were worked out for. What can be reworded.
    head_line: Option<(u64, Option<ObjectId>, HashSet<ObjectId>)>,
    /// A commit the branch is being moved to, once how much to take with it
    /// has been chosen.
    resetting: Option<ObjectId>,
    /// A commit the current branch is about to be replayed onto, waiting on
    /// the user to confirm it.
    rebasing: Option<Rebasing>,
    /// The commit whose row the history's right-click menu is open on: the
    /// pointer is on the menu, not the row, once it is open.
    row_menu: Option<ObjectId>,
    /// A pull waiting on the user to say how to reconcile a divergence.
    diverged: Option<Diverged>,
    /// A push the remote refused, as `(remote, branch)`, waiting on the user
    /// to say whether to force it.
    push_rejected: Option<(String, String)>,
    /// What is put away, newest first.
    stashes: Vec<Stash>,
    /// What is going on inside each submodule, by path, for the sidebar.
    submodule_states: HashMap<String, jg_git::Submodule>,
    /// Whether the stash list is open.
    showing_stashes: bool,
    /// The stash open in the detail pane, by its commit — which, unlike its
    /// place in the list, survives another one being dropped. Exclusive with
    /// `selected`: the pane shows one thing.
    shown_stash: Option<ObjectId>,
    /// The "put this aside" dialog, when it is open.
    stashing: Option<Stashing>,
    /// Watches the repository so that a change made elsewhere shows up without
    /// pressing Refresh. Dropping it stops the watching, so it goes with the
    /// tab. `None` when the setting is off, before a repository has opened, or
    /// when the watcher could not be started.
    watch: Option<Watch>,
    /// What `watch` is watching, so that a reload does not tear down a perfectly
    /// good watcher and build the same one again.
    watching: Option<PathBuf>,
    /// Why there is no watcher, where there should be one. Shown on the
    /// Settings screen rather than as an error: Refresh still works, so this is
    /// a capability that is missing rather than something that went wrong.
    watch_error: Option<String>,
    /// Whether the last refresh saw conflicts, so that arriving at them can be
    /// told apart from sitting in them.
    was_conflicted: bool,
    /// The remote the user picked, if they have. Resolved against what is
    /// actually configured every time it is used — see [`acting_on`].
    chosen_remote: Option<String>,
    /// Whether to look, once the tab is free to, at how long ago its remote
    /// was fetched — set when the tab comes to the front. See
    /// [`App::fetch_if_stale`].
    fetch_due: bool,
}

impl Tab {
    /// Where this tab is in its history, to be saved. One whose history has
    /// not been read yet is still wherever the last run left it.
    fn place(&self) -> Place {
        if let Some(place) = self.restore {
            return place;
        }
        Place {
            selected: self
                .selected
                .and_then(|row| self.repo.as_ref()?.commits.get(row))
                .map(|c| c.id),
            top: self.top,
        }
    }

    fn new(ctx: &egui::Context, options: jg_git::Options, limit: usize) -> Self {
        let worker = Worker::spawn({
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        });
        worker.send(Request::Options(options));
        worker.send(Request::HistoryLimit(limit));

        // Never reused, so a tab closed and another opened in its place does
        // not inherit where the old one was scrolled to.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

        Self {
            ui_id: egui::Id::new(("tab", n)),
            worker,
            path: None,
            repo: None,
            error: None,
            opening: false,
            no_repository: None,
            busy: false,
            note: None,
            committing: false,
            view: View::default(),
            selected: None,
            search: Search::default(),
            scroll_to: None,
            scroll_top: None,
            top: None,
            restore: None,
            filling: false,
            filling_from: None,
            author_w: (0, 0.0),
            scope: Scope::default(),
            detail: Detail::default(),
            diff_cache: HashMap::new(),
            status: None,
            in_progress: None,
            changes: Changes::default(),
            conflicts: Conflicts::default(),
            naming_branch: None,
            editing_remote: None,
            remote_dialog_opening: false,
            tagging: None,
            rewording: None,
            head_line: None,
            resetting: None,
            rebasing: None,
            row_menu: None,
            diverged: None,
            push_rejected: None,
            stashes: Vec::new(),
            submodule_states: HashMap::new(),
            showing_stashes: false,
            shown_stash: None,
            stashing: None,
            watch: None,
            watching: None,
            watch_error: None,
            was_conflicted: false,
            chosen_remote: None,
            fetch_due: false,
        }
    }
    /// What the tab bar shows: the repository's folder name, or a word for the
    /// empty state rather than a strip nobody can tell is clickable.
    fn title(&self) -> String {
        match &self.path {
            Some(path) => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            None => "No repository".to_owned(),
        }
    }
}

pub struct App {
    /// Kept so a tab opened later can spawn a worker that wakes the window.
    ctx: egui::Context,
    /// Never empty: closing the last one leaves an empty tab, which is the
    /// no-repository state rather than a fourth thing to handle.
    tabs: Vec<Tab>,
    current: usize,

    /// The command palette, on Ctrl+K.
    commands: Commands,
    /// Set when something other than the search box itself asked it to take
    /// focus. Read and cleared by the toolbar on the next frame.
    focus_search: bool,
    metrics: Metrics,
    cloning: CloneScreen,
    /// Repositories opened before, for the Clone screen to offer back.
    recent: Recent,
    settings: Settings,
    prefs: Prefs,

    theme: Theme,
    palette: Palette,
    /// Where the window is, kept up as it moves, for the session.
    window: Option<session::Window>,
}

impl App {
    fn tab(&self) -> &Tab {
        &self.tabs[self.current]
    }

    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.current]
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        let settings = Settings::load();
        let theme = settings.theme;
        let palette = Palette::new(theme);

        cc.egui_ctx.set_fonts(style::fonts());
        style::apply(&cc.egui_ctx, &palette);
        // The icon set is SVG, and nothing renders one until a loader is
        // installed for it.
        egui_extras::install_image_loaders(&cc.egui_ctx);

        // The one opened from the command line counts as recent too — it is
        // the most recent there is — and this is the only way in that does not
        // go through `App::open`.
        let recent = Recent::load();

        // What was open last time, minus anything that has since stopped
        // being a repository. Checked here rather than at save: a folder can
        // be moved or deleted while jellygit is not running, which is exactly
        // when a saved session goes stale.
        let restored = Session::load().existing(|path| path.join(".git").exists());

        let mut tabs: Vec<Tab> = Vec::new();
        for path in &restored.paths {
            let mut tab = Tab::new(&cc.egui_ctx, settings.options, settings.history_limit);
            tab.path = Some(path.clone());
            tab.restore = restored.places.get(path).copied();
            tab.opening = true;
            // Every tab walks its own history on its own thread, so restoring
            // four costs the slowest of the four rather than the sum.
            tab.worker.send(Request::Open(path.clone()));
            tabs.push(tab);
        }

        // Named on the command line: its own tab, in front, whether or not the
        // session already had it.
        let mut current = restored.current;
        if let Some(path) = open {
            // Not remembered here either — see `open`. What was typed on the
            // command line is often somewhere inside a repository rather than
            // its root, and it is the root that gets remembered, once the
            // worker has said where it found one.
            match tabs
                .iter()
                .position(|t| t.path.as_deref() == Some(path.as_path()))
            {
                Some(at) => current = at,
                None => {
                    let mut tab = Tab::new(&cc.egui_ctx, settings.options, settings.history_limit);
                    tab.path = Some(path.clone());
                    tab.opening = true;
                    tab.worker.send(Request::Open(path));
                    tabs.push(tab);
                    current = tabs.len() - 1;
                }
            }
        }

        // Never empty: an empty tab is the no-repository state.
        if tabs.is_empty() {
            tabs.push(Tab::new(
                &cc.egui_ctx,
                settings.options,
                settings.history_limit,
            ));
            current = 0;
        }
        let current = current.min(tabs.len() - 1);
        // The tab in front at startup has been reopened as much as one
        // switched to; the others wait until they are.
        tabs[current].fetch_due = true;

        Self {
            window: restored.window,
            ctx: cc.egui_ctx.clone(),
            tabs,
            current,
            commands: Commands::default(),
            focus_search: false,
            metrics: Metrics {
                row_height: settings.density.row_height(),
                ..Metrics::default()
            },
            cloning: CloneScreen::default(),
            recent,
            settings,
            prefs: Prefs::default(),
            theme,
            palette,
        }
    }

    /// Send a write, and hold every other write off until it comes back.
    fn write(&mut self, write: Write) {
        if self.tab().busy {
            return;
        }
        self.tab_mut().busy = true;
        self.tab_mut().error = None;
        self.tab_mut().worker.send(Request::Write(write));
    }

    /// Narrow the history to a set of refs, or widen it back.
    ///
    /// The selection is dropped rather than carried over: it is an index into
    /// the list that is about to be replaced, and row 40 of the local history
    /// is a different commit from row 40 of all of it. The search goes with it
    /// for the same reason — its matches are row numbers too.
    fn set_scope(&mut self, scope: Scope) {
        self.tab_mut().scope = scope;
        self.tab_mut().selected = None;
        self.tab_mut().search.clear();
        self.tab_mut().scroll_to = None;
        self.tab_mut().worker.send(Request::Scope(scope));
    }

    fn set_theme(&mut self, ctx: &egui::Context, theme: Theme) {
        self.apply(
            ctx,
            Settings {
                theme,
                ..self.settings.clone()
            },
        );
    }

    /// Take `settings`, put them where they are read, and write them out.
    ///
    /// The repository layer keeps its own copy on the worker thread, so the
    /// ones it cares about are sent rather than reached for; everything else is
    /// read straight off `self.settings` where it is needed.
    fn apply(&mut self, ctx: &egui::Context, settings: Settings) {
        // Cloned rather than moved: the body below both reads these and calls
        // methods that take `&mut self`, and one settings change per click is
        // not a place to mind a `String`.
        let was = std::mem::replace(&mut self.settings, settings.clone());

        if settings.theme != was.theme {
            self.theme = settings.theme;
            self.palette = Palette::new(settings.theme);
            style::apply(ctx, &self.palette);
        }
        self.metrics.row_height = settings.density.row_height();

        if settings.options != was.options {
            self.tab_mut()
                .worker
                .send(Request::Options(settings.options));
        }

        // Every tab, not just the one in front: the setting is the app's, and a
        // background repository left unwatched would come back stale the moment
        // it was switched to.
        if settings.watch_files != was.watch_files {
            for at in 0..self.tabs.len() {
                self.watch_repo(at);
            }
        }
        if settings.history_limit != was.history_limit {
            self.tab_mut()
                .worker
                .send(Request::HistoryLimit(settings.history_limit));
        }
        // A diff already fetched was taken with the old context.
        if settings.options.diff_context != was.options.diff_context {
            self.tab_mut().diff_cache.clear();
            self.tab_mut().worker.send(Request::Reload);
            self.tab_mut().worker.send(Request::Status);
        } else if settings.options != was.options || settings.history_limit != was.history_limit {
            self.tab_mut().worker.send(Request::Reload);
            self.tab_mut().worker.send(Request::Status);
        }

        settings.save();
    }

    /// Open `path`, in a new tab unless the one in front is still empty.
    ///
    /// A repository already open is brought forward rather than opened twice.
    /// Two tabs on one repository would be two workers, two idea of the status
    /// and two answers to "is this branch checked out" — and whichever the user
    /// happened to be looking at would win.
    fn open(&mut self, path: PathBuf) {
        if let Some(at) = self
            .tabs
            .iter()
            .position(|t| t.path.as_deref() == Some(&path))
        {
            self.focus(at);
            return;
        }

        // Deliberately *not* remembered here. `git` discovers the repository
        // by walking upwards, so the path the user picked is often a
        // subdirectory of the one that actually opens — and the recent list
        // should hold repositories, not wherever somebody happened to be
        // standing. It is remembered when `Opened` says where it landed.

        // The empty tab is a slot to fill, not something to keep beside the
        // repository that is about to replace it.
        if self.tab().path.is_some() {
            self.new_tab();
        }

        let tab = self.tab_mut();
        tab.path = Some(path.clone());
        tab.opening = true;
        tab.error = None;
        tab.no_repository = None;
        tab.fetch_due = true;
        tab.worker.send(Request::Open(path));

        self.save_session();
    }

    /// Add an empty tab and put it in front.
    fn new_tab(&mut self) {
        let tab = Tab::new(
            &self.ctx,
            self.settings.options,
            self.settings.history_limit,
        );
        self.tabs.push(tab);
        self.current = self.tabs.len() - 1;
    }

    fn focus(&mut self, at: usize) {
        if at < self.tabs.len() && at != self.current {
            self.current = at;
            self.tabs[at].fetch_due = true;
            self.save_session();
        }
    }

    /// Fetch the tab in front if its remote has not been fetched for a while,
    /// so a repository come back to after a break shows what has happened on
    /// the remote meanwhile. Waits for the history to be read and for any
    /// write to finish, then looks once.
    ///
    /// How long ago is read off `FETCH_HEAD`, which git rewrites on every
    /// fetch — so a fetch from a terminal, or from another tool, counts as
    /// much as one from here, and it is still known after a restart.
    fn fetch_if_stale(&mut self) {
        let tab = self.tab();
        if !tab.fetch_due || tab.opening || tab.busy {
            return;
        }
        let Some(repo) = &tab.repo else { return };
        let remote = acting_on(
            &repo.remotes,
            repo.default_remote.as_deref(),
            tab.chosen_remote.as_deref(),
        )
        .map(str::to_owned);
        let fetched_at = std::fs::metadata(repo.git_dir.join("FETCH_HEAD"))
            .and_then(|m| m.modified())
            .ok();
        self.tab_mut().fetch_due = false;

        let stale = fetched_at
            .and_then(|at| at.elapsed().ok())
            .is_none_or(|ago| ago >= STALE_AFTER);
        if let Some(remote) = remote.filter(|_| stale) {
            self.write(Write::Fetch(remote));
        }
    }

    /// Close the tab at `at`, leaving an empty one if it was the last.
    ///
    /// The worker goes with it: dropping the `Tab` drops its `Sender`, the
    /// thread's `for request in requests` ends, and the thread finishes on its
    /// own. Nothing has to be told to stop.
    fn close_tab(&mut self, at: usize) {
        if at >= self.tabs.len() {
            return;
        }
        let count = self.tabs.len();
        self.tabs.remove(at);
        if self.tabs.is_empty() {
            self.new_tab();
        }
        self.current = session::after_closing(count, self.current, at).min(self.tabs.len() - 1);
        self.save_session();
    }

    /// The strip of open repositories, above the toolbar.
    ///
    /// The design system has no tabs — its sidebar carries a repo *chooser*,
    /// which shows one repository at a time — so this is drawn in its idiom
    /// rather than copied from it: the surface colour, a rule under, and the
    /// active tab marked with the same accent rule the sidebar uses for the
    /// row you are on.
    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        const H: f32 = 30.0;
        const MAX_W: f32 = 190.0;
        let p = self.palette;

        let mut focus = None;
        let mut close = None;

        ui.horizontal_centered(|ui| {
            ui.add_space(space::SP_2);
            for (at, tab) in self.tabs.iter().enumerate() {
                let active = at == self.current;
                let title = tab.title();

                let width = ui
                    .painter()
                    .layout_no_wrap(title.clone(), style::ui(text::FS_12), Color32::WHITE)
                    .rect
                    .width()
                    .min(MAX_W);
                let (rect, response) = ui.allocate_exact_size(
                    vec2(
                        width + space::SP_5 * 2.0 + icons::size::ROW + space::SP_4,
                        H,
                    ),
                    egui::Sense::click(),
                );

                if active {
                    ui.painter().rect_filled(rect, radius::SM, p.bg_app);
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(rect.min, vec2(rect.width(), 2.0)),
                        0,
                        p.accent,
                    );
                } else if response.hovered() {
                    ui.painter().rect_filled(rect, radius::SM, p.bg_hover);
                }

                let fg = if active { p.fg_primary } else { p.fg_secondary };
                let painter = ui.painter_at(rect);
                painter.text(
                    pos2(rect.min.x + space::SP_4, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    &title,
                    if active {
                        style::medium(text::FS_12)
                    } else {
                        style::ui(text::FS_12)
                    },
                    fg,
                );

                // The close sits inside the tab and is hit-tested by position
                // rather than being its own widget: a button nested in a
                // clickable strip means two responses fighting over the click.
                let shut = egui::Rect::from_center_size(
                    pos2(
                        rect.max.x - space::SP_4 - icons::size::REF / 2.0,
                        rect.center().y,
                    ),
                    egui::Vec2::splat(icons::size::REF + 4.0),
                );
                if active || response.hovered() {
                    icons::image(Icon::X, icons::size::REF, p.fg_muted).paint_at(ui, shut);
                }

                if response.clicked() {
                    let on_the_cross = response
                        .interact_pointer_pos()
                        .is_some_and(|at| shut.contains(at));
                    if on_the_cross {
                        close = Some(at);
                    } else {
                        focus = Some(at);
                    }
                }
                response.on_hover_text(match &tab.path {
                    Some(path) => path.display().to_string(),
                    None => "Nothing open in this tab".to_owned(),
                });
                ui.add_space(space::SP_1);
            }

            if widgets::icon_button(ui, &p, Icon::Plus, false)
                .on_hover_text("Open another repository  ·  Ctrl+T")
                .clicked()
            {
                self.pick_folder();
            }
        });

        if let Some(at) = close {
            self.close_tab(at);
        } else if let Some(at) = focus {
            self.focus(at);
        }
    }

    /// Ask for a folder and open it. The one path into the file dialog, so the
    /// toolbar, the palette and the tab bar cannot disagree about what happens.
    fn pick_folder(&mut self) {
        if let Some(path) = rfd::FileDialog::new().pick_folder() {
            self.open(path);
        }
    }

    /// Keep up with where the window is. By the time `on_exit` runs it may
    /// already be gone, and a maximized or minimized window's rectangle is not
    /// the one to come back to — so the last ordinary one is kept, with
    /// whether it was maximized beside it.
    fn track_window(&mut self, ctx: &egui::Context) {
        let (outer, inner, maximized, minimized) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect, v.inner_rect, v.maximized, v.minimized)
        });
        if minimized == Some(true) {
            return;
        }
        let maximized = maximized == Some(true);
        match (outer, inner) {
            (Some(outer), Some(inner)) if !maximized => {
                self.window = Some(session::Window {
                    x: outer.min.x.round() as i32,
                    y: outer.min.y.round() as i32,
                    width: inner.width().round() as i32,
                    height: inner.height().round() as i32,
                    maximized: false,
                });
            }
            _ => {
                if let Some(window) = &mut self.window {
                    window.maximized = maximized;
                }
            }
        }
    }

    /// Write down what is open, so it comes back next time.
    fn save_session(&self) {
        let places = self
            .tabs
            .iter()
            .filter_map(|tab| Some((tab.path.clone()?, tab.place())))
            .collect();
        Session {
            window: self.window,
            places,
            paths: self.tabs.iter().filter_map(|t| t.path.clone()).collect(),
            // The index among the tabs that *have* a path, since those are the
            // only ones written: an empty tab is not worth restoring.
            current: self
                .tabs
                .iter()
                .take(self.current)
                .filter(|t| t.path.is_some())
                .count(),
        }
        .save();
    }

    fn take_replies(&mut self) {
        // Every tab, not just the one in front. A background repository still
        // has a fetch to finish and a status to report, and a channel nobody
        // drains is a tab that silently stops updating.
        for at in 0..self.tabs.len() {
            self.take_replies_for(at);
        }

        // Once, after the whole batch: a refresh sends the status and the
        // operation state as two replies, and deciding from inside either arm
        // would be deciding on half the picture.
        self.follow_the_conflicts();
    }

    fn take_replies_for(&mut self, at: usize) {
        // Collected first: `drain` borrows the worker, and handling a reply
        // needs `&mut self`.
        let replies: Vec<Reply> = self.tabs[at].worker.drain().collect();

        for reply in replies {
            match reply {
                Reply::NotARepository(at_path) => {
                    self.tabs[at].opening = false;
                    self.tabs[at].no_repository = Some(at_path);
                    // Not also an error: the screen is about to offer to make
                    // one, and saying it twice — once in red, once as an
                    // invitation — reads as two different problems.
                    self.tabs[at].error = None;
                }
                Reply::Opened(loaded) => {
                    self.tabs[at].opening = false;
                    self.tabs[at].error = None;
                    self.tabs[at].no_repository = None;

                    // git discovers a repository by walking *upwards*, so what
                    // opened is often not what was asked for: `jellygit src/`
                    // opens the repository above it, and so does a folder
                    // picked one level too deep. The tab and the recent list
                    // take the root git actually found, so a tab is named
                    // after a repository instead of after whichever directory
                    // somebody happened to point at.
                    let asked = self.tabs[at].path.replace(loaded.path.clone());
                    if asked.is_some_and(|asked| asked != loaded.path) {
                        // Said once, in the status bar, rather than as a banner:
                        // this is the normal way the app is started, and a
                        // warning that fires every time is one nobody reads.
                        self.tabs[at].note = Some(format!(
                            "Opened the repository above it, at {}",
                            loaded.path.display()
                        ));
                    }
                    self.recent.remember(&loaded.path);

                    // Adopting the root can reveal that another tab is already
                    // on this repository — opening `repo/src` while `repo` is
                    // open would otherwise be two workers with two ideas of the
                    // status, which is exactly what `open` refuses to do when
                    // it can tell.
                    if let Some(other) = self
                        .tabs
                        .iter()
                        .position(|t| t.path.as_deref() == Some(loaded.path.as_path()))
                        .filter(|other| *other != at)
                    {
                        self.close_tab(at);
                        self.focus(other);
                        self.save_session();
                        continue;
                    }
                    self.save_session();
                    // Rows past the first chunk arrive without their text, and
                    // it comes in behind this. A repository small enough to
                    // arrive whole is filling nothing.
                    self.tabs[at].filling = loaded.commits.iter().any(|c| c.details.is_none());
                    self.tabs[at].filling_from = None;

                    // A history read again is not necessarily a different one.
                    // Since the watcher re-reads whenever a ref moves — a fetch
                    // in a terminal, a branch someone else pushed — dropping the
                    // selection here would take the commit out from under
                    // somebody reading it, for a reason that has nothing to do
                    // with them.
                    let row = reselect(self.tabs[at].detail.commit, &loaded.commits);
                    self.tabs[at].repo = Some(*loaded);
                    self.tabs[at].selected = row;
                    if row.is_none() {
                        self.tabs[at].detail = Detail::default();
                        self.tabs[at].diff_cache.clear();
                    }

                    // A row index means nothing across a read: the same query
                    // has to be asked of the history that has just arrived.
                    let tab = &mut self.tabs[at];
                    if let Some(repo) = &tab.repo {
                        let commits = repo.commits.clone();
                        tab.search.run(&commits);
                    }
                    self.watch_repo(at);
                }
                Reply::Details {
                    generation,
                    from,
                    details,
                } => {
                    let tab = &mut self.tabs[at];
                    // Row numbers are only meaningful within the walk they were
                    // measured against. A chunk still in flight when the history
                    // was read again is about commits that are no longer there.
                    let Some(repo) = tab.repo.as_mut().filter(|r| r.generation == generation)
                    else {
                        continue;
                    };

                    let rows = from..from + details.len();
                    for (row, one) in rows.clone().zip(details) {
                        if let Some(commit) = repo.commits.get_mut(row) {
                            commit.details = Some(one);
                        }
                    }

                    if tab.search.is_active()
                        && let Some(repo) = &tab.repo
                    {
                        let commits = repo.commits.clone();
                        tab.search.extend(&commits, rows);
                    }
                }
                Reply::Filled(generation) => {
                    let tab = &mut self.tabs[at];
                    if tab
                        .repo
                        .as_ref()
                        .is_some_and(|r| r.generation == generation)
                    {
                        tab.filling = false;
                    }
                }
                Reply::Changes(id, changes) => {
                    if self.tabs[at].detail.commit == Some(id) {
                        // Show the first file straight away: opening a commit
                        // to then have to click again is a wasted step.
                        if let Some(first) = changes.first() {
                            let path = first.path.clone();
                            self.tabs[at].detail.file = Some(path.clone());
                            self.tabs[at].worker.send(Request::Diff(id, path));
                        }
                        self.tabs[at].detail.changes = Some(changes);
                    }
                }
                Reply::Diff(id, path, diff) => {
                    if self.tabs[at].detail.commit == Some(id) {
                        self.tabs[at].diff_cache.insert(path.clone(), diff.clone());
                        if self.tabs[at].detail.file.as_deref() == Some(path.as_str()) {
                            self.tabs[at].detail.diff = Some(diff);
                        }
                    }
                }
                Reply::Status(status) => {
                    self.tabs[at].changes.reconcile(&status);
                    self.tabs[at].conflicts.reconcile(&status);
                    self.tabs[at].status = Some(status);

                    // The patch on screen described the working tree as it was
                    // before whatever prompted this refresh. Staging one hunk
                    // of three leaves two, and a stale patch would go on
                    // offering the one already taken.
                    let tab = &mut self.tabs[at];
                    if let Some(selection) = &tab.changes.selection {
                        tab.worker.send(Request::WorkPatch {
                            path: selection.path.clone(),
                            staged: selection.side == Side::Staged,
                        });
                    }
                    // After the patch, so the diff on screen is never waiting
                    // on a look inside every submodule.
                    if tab.repo.as_ref().is_some_and(|r| !r.submodules.is_empty()) {
                        tab.worker.send(Request::Submodules);
                    }
                }
                Reply::InProgress(state) => self.tabs[at].in_progress = state.map(|s| *s),
                Reply::Stashes(stashes) => self.tabs[at].stashes = stashes,
                Reply::Submodules(states) => self.tabs[at].submodule_states = states,
                Reply::Conflict { path, file } => {
                    self.tabs[at].conflicts.loaded(&path, file.map(|f| *f));
                }
                Reply::SubmoduleConflict { path, conflict } => {
                    self.tabs[at].conflicts.loaded_submodule(&path, conflict);
                }
                Reply::WorkPatch {
                    path,
                    staged,
                    patch,
                    whole,
                } => {
                    // A reply for a file the user has since clicked away from
                    // is stale, and would overwrite the one they are waiting on.
                    let wanted = self.tabs[at]
                        .changes
                        .selection
                        .as_ref()
                        .is_some_and(|s| s.path == path && (s.side == Side::Staged) == staged);
                    if wanted {
                        self.tabs[at].changes.patched(*patch, whole);
                    }
                }
                Reply::PushRejected { remote, branch } => {
                    self.tabs[at].push_rejected = Some((remote, branch));
                }
                Reply::Diverged {
                    remote,
                    branch,
                    onto,
                    ahead,
                    behind,
                } => {
                    let diverged = Diverged {
                        remote,
                        branch,
                        onto,
                        ahead,
                        behind,
                    };
                    // Asking is the default and the point of the dialog, but
                    // someone who always rebases has said so once and should
                    // not be asked again every pull.
                    if self.settings.pull_asks {
                        self.tabs[at].diverged = Some(diverged);
                    } else {
                        self.write(Write::Integrate {
                            onto,
                            how: Integrate::Rebase,
                            label: diverged.upstream(),
                        });
                    }
                }
                Reply::Done(note) => {
                    self.tabs[at].busy = false;
                    // Only now: a commit that git refused should leave the
                    // message the user wrote where they can still see it.
                    if std::mem::take(&mut self.tabs[at].committing) {
                        self.tabs[at].changes.committed();
                    }
                    self.tabs[at].note = Some(note);
                }
                Reply::Cloning(progress) => {
                    self.cloning.state = clone::State::Running(Some(progress));
                }
                Reply::Cloned(path) => {
                    self.cloning.state = clone::State::Done(path);
                }
                // The clone screen shows its own outcome, so this does not go
                // to the error bar: a failure belongs beside the URL that
                // caused it, and a cancellation is not a failure at all.
                Reply::CloneEnded(why) => {
                    self.cloning.state = match why {
                        Some(why) => clone::State::Failed(why),
                        None => clone::State::Idle,
                    };
                }
                Reply::Failed(message) => {
                    self.tabs[at].opening = false;
                    self.tabs[at].busy = false;
                    self.tabs[at].error = Some(message);
                }
            }
        }
    }

    /// Put the user on the Conflicts screen when conflicts appear, and take
    /// them off it when the operation is over.
    fn follow_the_conflicts(&mut self) {
        let conflicted = self
            .tab()
            .status
            .as_ref()
            .is_some_and(Status::has_conflicts);
        let stopped = conflicted || self.tab().in_progress.is_some();

        if let Some(view) = follow(
            self.tab().view,
            conflicted,
            self.tab().was_conflicted,
            stopped,
        ) {
            self.tab_mut().view = view;
        }
        self.tab_mut().was_conflicted = conflicted;
    }

    /// Act on what the Changes screen reported the user did.
    fn act(&mut self, action: Action) {
        match action {
            Action::Stage(paths) => self.write(Write::Stage(paths)),
            Action::Unstage(paths) => self.write(Write::Unstage(paths)),
            Action::StageAll => self.write(Write::StageAll),
            Action::UnstageAll => self.write(Write::UnstageAll),
            Action::Discard(paths) => self.write(Write::Discard(paths)),
            Action::Commit {
                summary,
                body,
                amend,
            } => {
                self.tab_mut().committing = true;
                if amend {
                    self.write(Write::Amend { summary, body });
                } else {
                    self.write(Write::Commit { summary, body });
                }
            }
            // Only when the box is empty: filling it in is a convenience, and
            // overwriting something already typed would be losing work.
            Action::Amending(true) => {
                // Nothing to copy while HEAD's text is still being read, which
                // leaves the box empty — the same as it is for a commit with no
                // message worth repeating, and the user types.
                if self.tab().changes.summary.trim().is_empty()
                    && let Some((summary, body)) = self
                        .head_commit()
                        .and_then(|c| c.details.as_ref())
                        .map(|d| (d.summary.clone(), d.body.clone()))
                {
                    self.tab_mut().changes.summary = summary;
                    self.tab_mut().changes.body = body;
                }
            }
            Action::Amending(false) => {}
            Action::Stash => self.tab_mut().stashing = Some(Stashing::default()),
            Action::Hunks {
                path,
                chosen,
                staged,
            } => {
                // The screen holds the patch the user chose against; sending it
                // along is what stops a re-read from staging an edit they never
                // saw.
                let Some(patch) = self.tab().changes.patch.clone() else {
                    return;
                };
                self.write(Write::Hunks {
                    path,
                    patch: Box::new(patch),
                    chosen,
                    staged,
                });
            }
            Action::Select(selection) => self.tab_mut().worker.send(Request::WorkPatch {
                path: selection.path,
                staged: selection.side == Side::Staged,
            }),
            Action::Refresh => self.tab_mut().worker.send(Request::Status),
            Action::Wrap => self.toggle_wrap(),
        }
    }

    /// Wrap long lines in every diff, or scroll them sideways again, and
    /// remember which.
    fn toggle_wrap(&mut self) {
        self.settings.diff_wrap = !self.settings.diff_wrap;
        self.settings.save();
    }

    /// Act on what the Clone screen reported the user did.
    fn act_on_clone(&mut self, action: clone::Action) {
        match action {
            clone::Action::Clone { url, into } => {
                // Straight to the worker rather than through `write`: a clone
                // touches no repository that is open, so it must not be held
                // off by, or hold off, anything happening in one.
                self.cloning.state = clone::State::Running(None);
                self.tab_mut().worker.send(Request::Clone { url, into });
            }
            clone::Action::Cancel => self.tab_mut().worker.send(Request::CancelClone),
            clone::Action::Back => self.tab_mut().view = View::History,
            clone::Action::Open(path) => {
                self.cloning.state = clone::State::Idle;
                self.tab_mut().view = View::History;
                self.open(path);
            }
            clone::Action::Browse => {
                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                    // A folder that is already a repository is one to open; any
                    // other is where a clone should land. Guessing wrong either
                    // way is worse than reading what is there.
                    if path.join(".git").exists() {
                        self.tab_mut().view = View::History;
                        self.open(path);
                    } else {
                        self.cloning.into = path.display().to_string();
                    }
                }
            }
        }
    }

    /// Act on what the Welcome screen reported the user did.
    fn act_on_welcome(&mut self, action: welcome::Action) {
        match action {
            welcome::Action::Open(path) => self.open(path),
            welcome::Action::Browse => self.pick_folder(),
            // The screen, not a dialog: cloning has a URL to type, a
            // destination to check and progress to watch, and the tab this is
            // on is empty anyway.
            welcome::Action::Clone => self.tab_mut().view = View::Clone,
        }
    }

    /// Act on what the Conflicts screen reported the user did.
    fn act_on_conflict(&mut self, action: conflicts::Action) {
        match action {
            conflicts::Action::Select(path) => self.tab_mut().worker.send(Request::Conflict(path)),
            conflicts::Action::Resolve { path, takes } => {
                // The screen holds the parse; the worker holds the repository.
                // Sending the parse along is what lets a choice still be
                // changed after it has been written.
                let Some(Some(file)) = self.tab().conflicts.file.clone() else {
                    return;
                };
                self.write(Write::Resolve {
                    path,
                    file: Box::new(file),
                    takes,
                });
            }
            conflicts::Action::TakeFile { path, take } => {
                self.write(Write::TakeFile { path, take })
            }
            conflicts::Action::TakeSubmodule { path, commit } => {
                self.write(Write::TakeSubmodule { path, commit })
            }
            conflicts::Action::Abort => self.write(Write::Abort),
            conflicts::Action::Resume => self.write(Write::Resume),
            conflicts::Action::Refresh => self.tab_mut().worker.send(Request::Status),
        }
    }

    /// Put the tab in front back where the last run left it, once its history
    /// is there to find the commits in. A commit that has gone since — the
    /// branch it was on deleted, the history limit lowered — is simply not
    /// found, and the view starts at the top as it would have anyway.
    fn restore_place(&mut self) {
        let Some(repo) = &self.tab().repo else { return };
        if repo.commits.is_empty() {
            return;
        }
        let Some(place) = self.tab_mut().restore.take() else {
            return;
        };
        let repo = self.tab().repo.as_ref().expect("checked above");
        let row = |id: Option<ObjectId>| {
            let id = id?;
            repo.commits.iter().position(|c| c.id == id)
        };
        let (selected, top) = (row(place.selected), row(place.top));

        if let Some(row) = selected {
            self.select(row);
        }
        self.tab_mut().scroll_top = top;
    }

    fn select(&mut self, row: usize) {
        let tab = self.tab();
        let Some(repo) = &tab.repo else { return };
        let Some(commit) = repo.commits.get(row) else {
            return;
        };

        if self.tab().selected == Some(row) {
            return;
        }
        let id = commit.id;
        let tab = self.tab_mut();
        tab.selected = Some(row);
        tab.shown_stash = None;
        tab.detail = Detail {
            commit: Some(id),
            ..Default::default()
        };
        tab.diff_cache.clear();
        tab.worker.send(Request::Changes(id));
    }

    /// Start watching this tab's repository, or stop, to match the setting.
    ///
    /// Called whenever a repository arrives and whenever the setting changes.
    /// A watcher already on the right repository is left alone — rebuilding it
    /// on every reload would mean tearing down and re-adding a watch per
    /// directory, and losing whatever happened in between.
    fn watch_repo(&mut self, at: usize) {
        if !self.settings.watch_files {
            self.tabs[at].watch = None;
            self.tabs[at].watching = None;
            self.tabs[at].watch_error = None;
            return;
        }

        let Some(repo) = &self.tabs[at].repo else {
            return;
        };
        let (worktree, git_dir) = (repo.path.clone(), repo.git_dir.clone());
        if self.tabs[at].watching.as_deref() == Some(worktree.as_path()) {
            return;
        }

        // The tab's own sender, not the one in front: a file changing in a
        // background repository has to reach the worker that holds it.
        let sender = self.tabs[at].worker.sender();
        let ctx = self.ctx.clone();
        let started = Watch::spawn(&worktree, &git_dir, move |change| {
            let _ = sender.send(Request::Status);
            if change == Change::Refs {
                let _ = sender.send(Request::Reload);
            }
            // The window may be idle and not repainting, which is exactly when
            // this matters — nobody is touching it because they are in another
            // application changing the files.
            ctx.request_repaint();
        });

        match started {
            Ok(watch) => {
                self.tabs[at].watch = Some(watch);
                self.tabs[at].watching = Some(worktree);
                self.tabs[at].watch_error = None;
            }
            // Watching is a per-directory cost on Linux and a working tree can
            // be large enough to exhaust what the kernel allows. Refresh still
            // works, so this is said once, on the screen that offers the
            // setting — not as a banner over the repository.
            Err(e) => {
                self.tabs[at].watch = None;
                self.tabs[at].watching = None;
                self.tabs[at].watch_error = Some(e);
            }
        }
    }

    /// The commit `HEAD` is on, out of the history already loaded.
    fn head_commit(&self) -> Option<&Commit> {
        let repo = self.tab().repo.as_ref()?;
        let head = repo.head.target?;
        repo.commits.iter().find(|c| c.id == head)
    }

    fn select_file(&mut self, path: String) {
        let Some(id) = self.tab().detail.commit else {
            return;
        };

        self.tab_mut().detail.diff = self.tab().diff_cache.get(&path).cloned();
        if self.tab().detail.diff.is_none() {
            self.tab_mut().worker.send(Request::Diff(id, path.clone()));
        }
        self.tab_mut().detail.file = Some(path);
    }
}

impl eframe::App for App {
    /// The session is otherwise saved when the tabs change. Where each one is
    /// scrolled to changes every frame, and that is caught here instead.
    fn on_exit(&mut self) {
        self.save_session();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.take_replies();
        self.track_window(ui.ctx());
        self.fetch_if_stale();

        let p = self.palette;
        let ctx = ui.ctx().clone();
        // Decided once, before any panel is laid out: the sidebar, the Clone
        // screen and the central panel all turn on these, and reading them
        // twice would let them disagree inside a single frame.
        let empty = self.tab().path.is_none();
        let welcome = welcoming(self.tab().view, !empty);

        egui::Panel::top("tabs")
            .exact_size(30.0)
            .show(ui, |ui| self.tab_bar(ui));

        egui::Panel::top("toolbar")
            .exact_size(chrome::TOOLBAR_H)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add_space(space::SP_5);
                    // The shortcut the design system puts on the Clone screen,
                    // bound where it belongs — opening a repository is not
                    // something to have to be on a particular screen for.
                    let asked = widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Secondary,
                        widgets::Size::Medium,
                        Some(Icon::Folder),
                        "Open repository…",
                        true,
                    )
                    .on_hover_text("Open a repository  ·  Ctrl+O")
                    .clicked()
                        || ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O));
                    if asked {
                        self.pick_folder();
                    }

                    if let Some(repo) = &self.tab().repo {
                        ui.add_space(space::SP_5);
                        ui.label(
                            RichText::new(repo.path.display().to_string())
                                .font(style::medium(text::FS_13))
                                .color(p.fg_primary),
                        );
                        match &repo.head.branch {
                            Some(branch) => ui.label(
                                RichText::new(branch)
                                    .font(style::mono(text::FS_12))
                                    .color(p.accent),
                            ),
                            None => ui.label(
                                RichText::new("detached HEAD")
                                    .font(style::mono(text::FS_12))
                                    .color(p.warning),
                            ),
                        };
                        ui.label(
                            RichText::new(format!("{} commits", repo.commits.len()))
                                .font(style::ui(text::FS_12))
                                .color(p.fg_muted),
                        );
                    }

                    if self.tab().opening || self.tab().busy {
                        ui.add_space(space::SP_5);
                        ui.spinner();
                        ui.label(
                            RichText::new(if self.tab().opening {
                                "reading history…"
                            } else {
                                "working…"
                            })
                            .font(style::ui(text::FS_12))
                            .color(p.fg_secondary),
                        );
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(space::SP_5);
                        if widgets::button(
                            ui,
                            &p,
                            widgets::Variant::Ghost,
                            widgets::Size::Medium,
                            None,
                            self.theme.toggled().label(),
                            true,
                        )
                        .on_hover_text("Switch theme")
                        .clicked()
                        {
                            self.set_theme(&ctx, self.theme.toggled());
                        }

                        self.remote_buttons(ui);

                        // Only on the History screen: it is the only one with
                        // rows to find. The design system puts it at the right
                        // of that screen's own toolbar; this port has one
                        // toolbar, so it goes at the right of that.
                        if self.tab().view == View::History {
                            self.search_box(ui);
                        }
                    });
                });
            });

        if let Some(error) = self.tab().error.clone() {
            egui::Panel::top("error").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(error).color(p.danger));
                    if ui.small_button("dismiss").clicked() {
                        self.tab_mut().error = None;
                    }
                });
            });
        }

        // Sized from the design system rather than shrunk to fit: truncating
        // labels report a tiny desired width, so a content-sized sidebar
        // collapses to about half this and elides every branch name.
        //
        // Left off an empty tab entirely. There is nothing in it there but the
        // words "No repository open." — which the screen beside it is already
        // saying, at length — and a column of that shoves a centred form off
        // the middle of the window. On `path` rather than on `repo`, so a tab
        // part-way through opening one keeps the sidebar it is about to fill
        // instead of laying itself out twice while the history loads.
        if !empty {
            egui::Panel::left("refs")
                .resizable(true)
                .default_size(chrome::SIDEBAR_W)
                .show(ui, |ui| {
                    let id = self.tab().ui_id;
                    ui.push_id(id, |ui| self.refs_sidebar(ui));
                });
        }

        egui::Panel::bottom("statusbar")
            .exact_size(chrome::STATUSBAR_H)
            .show(ui, |ui| {
                self.status_bar(ui);
            });

        // A stash popped or dropped from under the pane takes it with it.
        if self.tab().shown_stash.is_some() && self.shown_stash().is_none() {
            self.tab_mut().shown_stash = None;
        }
        let stash_shown = self.tab().shown_stash.is_some();
        if self.tab().view == View::History && (self.tab().selected.is_some() || stash_shown) {
            let mut close = false;
            // The same panel either way — only which edge it is docked to
            // changes, so there is one detail pane and not two that have to be
            // kept agreeing with each other.
            let mut detail = |app: &mut Self, ui: &mut egui::Ui| {
                widgets::panel(
                    ui,
                    &p,
                    widgets::Title::Label(if stash_shown { "Stash" } else { "Commit" }),
                    |ui| {
                        // The design system's close on the detail panel: the
                        // pane is one of two on the screen, and being able to
                        // put it away is what makes the other one worth having
                        // full width.
                        if widgets::icon_button(ui, &p, Icon::X, false)
                            .on_hover_text("Close the detail")
                            .clicked()
                        {
                            close = true;
                        }
                    },
                    |ui| {
                        let id = app.tab().ui_id;
                        ui.push_id(id, |ui| app.detail_pane(ui));
                    },
                );
            };

            match self.settings.detail_side {
                // The design system's own placement, at the width it gives it.
                DetailSide::Right => {
                    // Each side keeps its own id. egui stores a panel's size
                    // against its id, and a width restored as a height makes
                    // the pane swallow the screen the first time the setting is
                    // changed.
                    egui::Panel::right("detail-right")
                        .resizable(true)
                        .default_size(DETAIL_W)
                        .frame(gutter(&p))
                        .show(ui, |ui| detail(self, ui));
                }
                DetailSide::Bottom => {
                    egui::Panel::bottom("detail-bottom")
                        .resizable(true)
                        .default_size(280.0)
                        .frame(gutter(&p))
                        .show(ui, |ui| detail(self, ui));
                }
            }
            if close {
                self.tab_mut().selected = None;
                self.tab_mut().shown_stash = None;
            }
        }

        egui::CentralPanel::default()
            .frame(gutter(&p))
            .show(ui, |ui| {
                let id = self.tab().ui_id;
                ui.push_id(id, |ui| {
                    if welcome {
                        // Taken and put back, as the Clone screen does: the screen
                        // borrows the list while the app it hangs off is borrowed
                        // mutably to act on what was clicked.
                        let recent = std::mem::take(&mut self.recent);
                        let action = welcome::ui(ui, &p, recent.paths());
                        self.recent = recent;
                        if let Some(action) = action {
                            self.act_on_welcome(action);
                        }
                        return;
                    }
                    match self.tab().view {
                        View::History => {
                            let count = self
                                .tab()
                                .repo
                                .as_ref()
                                .map(|r| r.commits.len())
                                .unwrap_or_default();
                            // Decided in the header, acted on after it: the body
                            // closure takes `self`, and a panel holds both at once.
                            let mut scope = self.tab().scope;
                            widgets::panel(
                                ui,
                                &p,
                                // "shown" rather than a bare count, as the design has
                                // it — with a scope narrowing the walk it is now a
                                // meaningful word rather than a decorative one.
                                widgets::Title::Label(&format!(
                                    "History · {} shown",
                                    clone::thousands(count as u64)
                                )),
                                |ui| {
                                    widgets::segmented(
                                        ui,
                                        &p,
                                        &mut scope,
                                        &[
                                            (Scope::All, "All"),
                                            (Scope::Local, "Local"),
                                            (Scope::Remote, "Remote"),
                                        ],
                                    );
                                },
                                |ui| self.graph_view(ui),
                            );
                            if scope != self.tab().scope {
                                self.set_scope(scope);
                            }
                        }
                        View::Changes => {
                            let wrap = self.settings.diff_wrap;
                            let tab = self.tab_mut();
                            let status = tab.status.take();
                            let committed =
                                tab.repo.as_ref().is_some_and(|r| r.head.target.is_some());
                            let busy = tab.busy;
                            tab.changes.wrap = wrap;
                            let action = tab.changes.ui(ui, &p, status.as_ref(), committed, busy);
                            tab.status = status;
                            if let Some(action) = action {
                                self.act(action);
                            }
                        }
                        View::Conflicts => {
                            // Copied out before the tab is borrowed: `Settings` is
                            // `Copy`, and reading it through `self` mid-borrow is not.
                            let (context, opens) =
                                (self.settings.conflict_context, self.settings.conflict_view);
                            let tab = self.tab_mut();
                            let status = tab.status.take();
                            let state = tab.in_progress.take();
                            let busy = tab.busy;
                            let action = tab.conflicts.ui(
                                ui,
                                &p,
                                status.as_ref(),
                                state.as_ref(),
                                busy,
                                context,
                                opens,
                            );
                            tab.status = status;
                            tab.in_progress = state;
                            if let Some(action) = action {
                                self.act_on_conflict(action);
                            }
                        }
                        View::Settings => {
                            let mut settings = self.settings.clone();
                            let why = self.tabs[self.current].watch_error.clone();
                            if self.prefs.ui(ui, &p, &mut settings, why.as_deref()) {
                                self.apply(&ctx, settings);
                            }
                        }
                        View::Clone => {
                            let recent = std::mem::take(&mut self.recent);
                            // Refreshed here rather than held: opening something moves
                            // where the next clone would sensibly land.
                            self.cloning.base = recent.parent();
                            let action = self.cloning.ui(ui, &p, recent.paths(), empty);
                            self.recent = recent;
                            if let Some(action) = action {
                                self.act_on_clone(action);
                            }
                        }
                    }
                });
            });

        // `consume_key` rather than `i.modifiers`: a frame carries every event
        // since the last one, so a briefly-held Ctrl is already back up by the
        // time the frame's modifier state is looked at.
        if ui
            .ctx()
            .input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::K))
        {
            self.commands.open();
        }
        if ui
            .ctx()
            .input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::T))
        {
            self.pick_folder();
        }
        if ui
            .ctx()
            .input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W))
        {
            self.close_tab(self.current);
        }
        self.command_palette(ui);
        self.new_branch_dialog(ui);
        self.remote_dialog(ui);
        self.tag_dialog(ui);
        self.reword_dialog(ui);
        self.reset_dialog(ui);
        self.rebase_dialog(ui);
        self.push_rejected_dialog(ui);
        self.diverged_dialog(ui);
        self.stash_dialogs(ui);
    }
}

impl App {
    /// The two screens, and how much is waiting on each.
    fn view_switch(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let pending = self
            .tab()
            .status
            .as_ref()
            .map(|s| s.entries.len())
            .unwrap_or_default();

        let conflicted = self
            .tab()
            .status
            .as_ref()
            .map(|s| s.conflicts().count())
            .unwrap_or_default();
        // The screen only exists while there is something on it, or something
        // to get out of: an empty Conflicts tab is a tab that never applies.
        let stopped = conflicted > 0 || self.tab().in_progress.is_some();

        ui.add_space(space::SP_3);
        // Icon, label and a count in a pill, as `AppShell.jsx` draws them —
        // and the same glyphs it names for each screen.
        for (view, label, icon) in [
            (View::History, "History", Icon::History),
            (View::Changes, "Changes", Icon::Commit),
            (View::Conflicts, "Conflicts", Icon::Merge),
            (View::Clone, "Clone", Icon::Cloud),
            (View::Settings, "Settings", Icon::Settings),
        ] {
            if view == View::Conflicts && !stopped {
                continue;
            }
            let badge = match (view, pending, conflicted) {
                (View::Changes, n, _) if n > 0 => {
                    Some((n.to_string(), p.fg_secondary, p.bg_sunken))
                }
                (View::Conflicts, _, n) if n > 0 => Some((n.to_string(), p.danger, p.danger_bg)),
                _ => None,
            };
            if widgets::sidebar_row(ui, &p, Some(icon), label, badge, self.tab().view == view)
                .clicked()
            {
                self.tab_mut().view = view;
                // The working tree moves under the app while it is not looking,
                // so refresh on the way in rather than trusting what is held.
                if view != View::History {
                    self.tab_mut().worker.send(Request::Status);
                }
            }
        }
        ui.add_space(space::SP_2);
        ui.separator();
    }

    fn refs_sidebar(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;

        // Asked for by the content, not by the panel: the labels inside
        // truncate, so they report a tiny desired width and a panel left to
        // size itself collapses to about half this, eliding every branch name.
        ui.set_min_width(chrome::SIDEBAR_W);

        if self.tab().repo.is_none() {
            ui.add_space(space::SP_4);
            ui.label(
                RichText::new("No repository open.")
                    .font(style::ui(text::FS_12))
                    .color(p.fg_muted),
            );
            return;
        }

        self.view_switch(ui);

        let tab = self.tab();
        let Some(repo) = &tab.repo else {
            return;
        };

        // Cloned so that the click handler below can borrow `self` mutably.
        let refs = repo.refs.clone();
        // The remotes as configured, which is what says where a remote-tracking
        // ref's remote name ends — see `jg_git::remote_of`.
        let remotes = repo.remotes.clone();
        let head = repo.head.branch.clone();
        let submodules = repo.submodules.clone();
        let root = repo.path.clone();
        // What each submodule's own working tree is doing, which travels with
        // the status rather than with the list.
        let inside = tab.submodule_states.clone();
        let rows: HashMap<ObjectId, usize> = repo
            .commits
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id, i))
            .collect();

        egui::ScrollArea::vertical().show(ui, |ui| {
            // The rows truncate themselves; this is for the plain labels
            // between them — a submodule's note — which would otherwise wrap
            // and leave the list reflowing as the sidebar is resized.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);

            for (kind, section, title, icon) in [
                (
                    RefKind::LocalBranch,
                    Section::Branches,
                    "Branches",
                    Icon::Branch,
                ),
                (RefKind::Tag, Section::Tags, "Tags", Icon::Tag),
            ] {
                let group: Vec<_> = refs.iter().filter(|r| r.kind == kind).collect();
                if group.is_empty() {
                    // The remotes go between the two, and they are drawn
                    // whether or not there are branches on them — so this
                    // cannot be a `continue` that skips them as well.
                    if kind == RefKind::LocalBranch {
                        self.remote_sections(ui, &refs, &remotes, &rows);
                    }
                    continue;
                }

                ui.add_space(space::SP_4);
                widgets::section_box(ui, &p, |ui| {
                    let open = !self.settings.collapsed.is(section);
                    // Only Branches has a control of its own; the rest give the
                    // whole row to the heading.
                    let action =
                        (kind == RefKind::LocalBranch).then_some((Icon::Plus, "New branch"));
                    // Every tag at once, as there is for a remote: tags pile up,
                    // and a release history's worth of labels is often noise.
                    let tags: Vec<String> = group.iter().map(|e| e.full_name()).collect();
                    let all_hidden = tags.iter().all(|n| self.is_hidden(n));
                    let heading = widgets::section_header(
                        ui,
                        &p,
                        icon,
                        widgets::Title::Label(title),
                        open,
                        action,
                        (kind == RefKind::Tag).then_some(all_hidden),
                    );
                    if heading.acted {
                        self.name_branch_here();
                    }
                    if heading.toggled {
                        self.set_hidden(tags, !all_hidden);
                    }
                    if heading.folded {
                        self.fold(section);
                    }
                    if open {
                        ui.add_space(space::SP_1);
                        let nodes =
                            tree::build(group.into_iter().map(|e| (e.name.clone(), e.clone())));
                        let key = match kind {
                            RefKind::Tag => "tags",
                            _ => "branches",
                        };
                        self.ref_tree(ui, &p, &nodes, key, 0, head.as_deref(), &rows);
                    }
                });

                if kind == RefKind::LocalBranch {
                    self.remote_sections(ui, &refs, &remotes, &rows);
                }
            }

            if !submodules.is_empty() {
                ui.add_space(space::SP_4);
                widgets::section_box(ui, &p, |ui| {
                    self.submodule_list(ui, &submodules, &inside, &root)
                });
            }

            ui.add_space(space::SP_4);
            widgets::section_box(ui, &p, |ui| self.stash_section(ui));
            ui.add_space(space::SP_4);
        });

        // The shortcut the design system put on the stash card. Command on
        // macOS, Ctrl elsewhere, which is what egui's `command` already means.
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
            self.tab_mut().showing_stashes = true;
        }
    }

    /// One section per remote, in place of the single `REMOTES` list.
    ///
    /// A remote's own name is the heading, so every branch under it can drop
    /// the prefix it shares with all the others — `feature/x` rather than
    /// `origin/feature/x`, which is a third of a narrow sidebar spent saying
    /// the same word down the column.
    ///
    /// Configured remotes are drawn whether or not anything has been fetched
    /// from them, because the heading is where what can be *done* to a remote
    /// lives: a remote just added has no branches and is exactly the one
    /// somebody wants to correct the URL of.
    fn remote_sections(
        &mut self,
        ui: &mut egui::Ui,
        refs: &[RefEntry],
        remotes: &[String],
        rows: &HashMap<ObjectId, usize>,
    ) {
        let p = self.palette;

        // Configured first, so one with nothing fetched yet still appears;
        // a `BTreeMap` then keeps the order stable as branches arrive.
        let mut groups: BTreeMap<&str, Vec<(&RefEntry, &str)>> =
            remotes.iter().map(|r| (r.as_str(), Vec::new())).collect();
        for entry in refs.iter().filter(|r| r.kind == RefKind::RemoteBranch) {
            let (remote, branch) = jg_git::remote_of(&entry.name, remotes);
            // `origin/HEAD` is the remote's idea of its own default branch, and
            // under its own heading it reads as a branch called HEAD sitting
            // above the real ones — twice over, with two remotes. Whatever it
            // points at is already in the list under its own name. (No branch
            // can be called HEAD, so nothing else is caught by this.)
            if branch == "HEAD" {
                continue;
            }
            groups.entry(remote).or_default().push((entry, branch));
        }

        for (remote, branches) in groups {
            ui.add_space(space::SP_4);
            widgets::section_box(ui, &p, |ui| {
                let open = !self.settings.collapsed.is_remote(remote);
                // The whole remote at once: a fork or a colleague's remote is
                // often only wanted out of the way. Its `HEAD` goes with the
                // branch it points at — see `jg_git::visible`.
                let names: Vec<String> = branches.iter().map(|(e, _)| e.full_name()).collect();
                let all_hidden = !names.is_empty() && names.iter().all(|n| self.is_hidden(n));
                let heading = widgets::section_header(
                    ui,
                    &p,
                    Icon::Cloud,
                    // As written: a remote's name is an identifier, and this is
                    // the one heading on the screen somebody may have to retype.
                    widgets::Title::Path(remote),
                    open,
                    None,
                    (!names.is_empty()).then_some(all_hidden),
                );
                if heading.folded {
                    self.settings.collapsed.toggle_remote(remote);
                    self.settings.save();
                }
                if heading.toggled {
                    self.set_hidden(names, !all_hidden);
                }
                let remote = remote.to_owned();
                heading.response.context_menu(|ui| {
                    if ui.button("Change URL…").clicked() {
                        let current = self
                            .tab()
                            .repo
                            .as_ref()
                            .and_then(|r| r.remote_urls.get(&remote))
                            .cloned();
                        self.edit_remote(RemoteEdit::url(&remote, current.as_deref()));
                        ui.close();
                    }
                    if ui.button("Rename…").clicked() {
                        self.edit_remote(RemoteEdit::rename(&remote));
                        ui.close();
                    }
                    if ui
                        .button("Remove")
                        .on_hover_text(
                            "Drops the remote and the branches under it. Nothing is pushed.",
                        )
                        .clicked()
                    {
                        self.edit_remote(RemoteEdit::remove(&remote));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Add a remote…").clicked() {
                        self.edit_remote(RemoteEdit::add());
                        ui.close();
                    }
                });

                if !open {
                    return;
                }
                ui.add_space(space::SP_1);
                let nodes = tree::build(
                    branches
                        .into_iter()
                        .map(|(entry, branch)| (branch.to_owned(), entry.clone())),
                );
                self.ref_tree(ui, &p, &nodes, &format!("remote/{remote}"), 0, None, rows);
            });
        }

        // Drawn whatever the list holds, because with no remotes at all there
        // is no heading to right-click and nothing else that offers one.
        ui.add_space(space::SP_2);
        if widgets::sidebar_row(ui, &p, Some(Icon::Plus), "Add a remote…", None, false).clicked()
        {
            self.edit_remote(RemoteEdit::add());
        }
    }

    /// Open the remote dialog on `edit`, and mark it as opening — the frame its
    /// first field is allowed to take focus on.
    fn edit_remote(&mut self, edit: RemoteEdit) {
        self.tab_mut().editing_remote = Some(edit);
        self.tab_mut().remote_dialog_opening = true;
    }

    /// One level of a refs list grouped by prefix, folders first, and every
    /// level under the folders that are open.
    ///
    /// `key` names the list, for remembering which folders are folded; `head`
    /// is the checked-out branch, where the list is the local branches.
    #[allow(clippy::too_many_arguments)]
    fn ref_tree(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        nodes: &[tree::Node<RefEntry>],
        key: &str,
        depth: usize,
        head: Option<&str>,
        rows: &HashMap<ObjectId, usize>,
    ) {
        let indent = depth as f32 * widgets::INDENT;
        let is_head =
            |e: &RefEntry| e.kind == RefKind::LocalBranch && head == Some(e.name.as_str());

        for node in nodes {
            match node {
                tree::Node::Leaf { name, item } => {
                    self.ref_entry(ui, p, item, name, is_head(item), indent, rows);
                }
                tree::Node::Folder {
                    name,
                    path,
                    children,
                } => {
                    let folder = format!("{key}/{path}");
                    let open = !self.settings.collapsed.is_folder(&folder);
                    // The checked-out branch is never hidden, so it neither
                    // counts against "all hidden" nor is hidden with the rest.
                    let names: Vec<String> = node
                        .leaves()
                        .into_iter()
                        .filter(|e| !is_head(e))
                        .map(RefEntry::full_name)
                        .collect();
                    let hidden = !names.is_empty() && names.iter().all(|n| self.is_hidden(n));

                    let line = widgets::folder_line(ui, p, name, indent, open, hidden);
                    if line.folded {
                        self.settings.collapsed.toggle_folder(&folder);
                        self.settings.save();
                    }
                    if line.toggled {
                        self.set_hidden(names, !hidden);
                    }
                    if open {
                        self.ref_tree(ui, p, children, key, depth + 1, head, rows);
                    }
                }
            }
        }
    }

    /// Whether the ref git calls `full_name` is kept out of the history.
    fn is_hidden(&self, full_name: &str) -> bool {
        self.tab()
            .repo
            .as_ref()
            .is_some_and(|repo| repo.hidden.contains(full_name))
    }

    /// Hide `names` from the history, or show them again, and remember it for
    /// this repository.
    ///
    /// The selection and the search go, as they do when the scope changes:
    /// both are row numbers in a history that is about to be walked again.
    fn set_hidden(&mut self, names: Vec<String>, hide: bool) {
        let Some(repo) = self.tab_mut().repo.as_mut() else {
            return;
        };
        for name in names {
            if hide {
                repo.hidden.insert(name);
            } else {
                repo.hidden.remove(&name);
            }
        }
        let (path, set) = (repo.path.clone(), repo.hidden.clone());
        hidden::save(&path, &set);

        let tab = self.tab_mut();
        tab.selected = None;
        tab.search.clear();
        tab.scroll_to = None;
        tab.worker.send(Request::Hidden(set));
    }

    /// One ref in the sidebar: the row, where clicking it goes, and what can be
    /// done to it.
    ///
    /// `label` is what the row says, which is not always the ref's name — a
    /// ref inside a folder drops the prefix the folder already says, and a
    /// remote's branches drop the remote's name. Everything acted on here uses
    /// `entry.name`, which is the name git knows.
    #[allow(clippy::too_many_arguments)]
    fn ref_entry(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        entry: &RefEntry,
        label: &str,
        is_head: bool,
        indent: f32,
        rows: &HashMap<ObjectId, usize>,
    ) {
        let kind = entry.kind;
        let full_name = entry.full_name();
        let hidden = self.is_hidden(&full_name);
        let line = widgets::ref_line(
            ui,
            p,
            label,
            ref_color(p, kind, is_head),
            is_head,
            indent,
            (!is_head).then_some(hidden),
        );
        if line.toggled {
            self.set_hidden(vec![full_name], !hidden);
        }
        let response = line.response;

        // A click goes to where the branch points; checking it out is a write,
        // and writes are never one stray click away.
        if response.clicked()
            && let Some(&row) = rows.get(&entry.target)
        {
            self.select(row);
        }

        let name = entry.name.clone();
        let target = entry.target;
        response.context_menu(|ui| {
            if !is_head && ui.button("Check out").clicked() {
                self.write(Write::Checkout(name.clone()));
                ui.close();
            }
            if ui
                .button("New branch from here…")
                .on_hover_text(format!("Start a branch where {name} is"))
                .clicked()
            {
                self.name_branch(name.clone(), name.clone());
                ui.close();
            }
            if !is_head
                && matches!(kind, RefKind::LocalBranch | RefKind::RemoteBranch)
                && ui
                    .button(format!("Rebase {} onto this", self.branch_name()))
                    .clicked()
            {
                self.tab_mut().rebasing = Some(Rebasing {
                    onto: target,
                    label: name.clone(),
                });
                ui.close();
            }
            if kind == RefKind::Tag
                && ui
                    .button("Delete tag")
                    .on_hover_text(
                        "Removes the name here. A tag already pushed stays on the \
                         remote until it is deleted there too.",
                    )
                    .clicked()
            {
                self.write(Write::DeleteTag(name.clone()));
                ui.close();
            }
            if kind == RefKind::LocalBranch && !is_head {
                if ui.button("Delete").clicked() {
                    self.write(Write::DeleteBranch {
                        name: name.clone(),
                        force: false,
                    });
                    ui.close();
                }
                if ui
                    .button("Delete even if unmerged")
                    .on_hover_text("Throws away commits that are on no other branch")
                    .clicked()
                {
                    self.write(Write::DeleteBranch {
                        name: name.clone(),
                        force: true,
                    });
                    ui.close();
                }
            }
        });
    }

    /// Fold a section away, or bring it back, and remember which.
    fn fold(&mut self, section: Section) {
        self.settings.collapsed.toggle(section);
        // Saved on the click rather than on the way out: nothing else writes
        // the settings from here, and a window that is killed rather than
        // closed would otherwise lose it.
        self.settings.save();
    }

    /// A directory with no repository in it, and the way to make one.
    ///
    /// Drawn where the history would be rather than as an error bar. Nothing
    /// has gone wrong — the user opened a folder that is not a repository yet,
    /// which is a perfectly ordinary thing to do on purpose, and the only
    /// useful reply is to offer the thing they probably came to do.
    fn offer_to_init(&mut self, ui: &mut egui::Ui, at: &Path) {
        let p = self.palette;

        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("No repository here")
                    .font(style::semibold(text::FS_15))
                    .color(p.fg_primary),
            );
            ui.add_space(space::SP_2);
            ui.label(
                RichText::new(at.display().to_string())
                    .font(style::mono(text::FS_12))
                    .color(p.fg_secondary),
            );
            ui.add_space(space::SP_1);
            // Says what it will and will not do. `git init` touches nothing
            // that is already there, and somebody about to run it on a folder
            // of real work deserves to be told that before they click.
            ui.label(
                RichText::new(
                    "Creating one adds a .git directory. Nothing already in the folder is \
                     touched or committed.",
                )
                .font(style::ui(text::FS_12))
                .color(p.fg_muted),
            );
            ui.add_space(space::SP_5);

            ui.horizontal(|ui| {
                // Centred by hand: `vertical_centered` centres each widget, and
                // a row of two would otherwise sit left of where the text is.
                let buttons = 150.0 + space::SP_2 + 130.0;
                ui.add_space((ui.available_width() - buttons).max(0.0) / 2.0);

                if widgets::button(
                    ui,
                    &p,
                    widgets::Variant::Primary,
                    widgets::Size::Medium,
                    Some(Icon::Plus),
                    "Create a repository here",
                    true,
                )
                .clicked()
                {
                    let at = at.to_path_buf();
                    // Blank means "let git decide", which is what clearing the
                    // setting is for — so it travels as `None` rather than as
                    // an empty name no branch could have.
                    let branch = Some(self.settings.initial_branch.trim().to_owned())
                        .filter(|b| !b.is_empty());
                    self.tab_mut().no_repository = None;
                    self.tab_mut().opening = true;
                    self.tab().worker.send(Request::Init { path: at, branch });
                }
                if widgets::button(
                    ui,
                    &p,
                    widgets::Variant::Secondary,
                    widgets::Size::Medium,
                    Some(Icon::Folder),
                    "Open another…",
                    true,
                )
                .clicked()
                {
                    self.pick_folder();
                }
            });
        });
    }

    /// Repositories pinned inside this one, under the refs.
    ///
    /// The design system has nothing like this — it has no notion of a
    /// submodule at all — so the section borrows the shape of the ref groups
    /// above it: a muted caps heading and a list of mono identifiers, since a
    /// submodule path is an identifier and not prose.
    ///
    /// A click *opens it as its own tab*, which is the whole reason this is
    /// worth having. Everything else about a submodule is somebody else's
    /// repository, and the app already knows how to show one of those.
    fn submodule_list(
        &mut self,
        ui: &mut egui::Ui,
        submodules: &[jg_git::SubmoduleEntry],
        inside: &HashMap<String, jg_git::Submodule>,
        root: &Path,
    ) {
        if submodules.is_empty() {
            return;
        }
        let p = self.palette;

        let open = !self.settings.collapsed.is(Section::Submodules);
        if widgets::section_header(
            ui,
            &p,
            Icon::GitPr,
            widgets::Title::Label("Submodules"),
            open,
            None,
            None,
        )
        .folded
        {
            self.fold(Section::Submodules);
        }
        if !open {
            return;
        }
        ui.add_space(space::SP_1);

        for entry in submodules {
            let state = inside.get(&entry.path).copied().unwrap_or_default();
            // Both at once is the ordinary case for a submodule somebody is
            // working in — the pointer has moved *and* there is more in there
            // uncommitted — and they call for different things, so the row says
            // both rather than picking the more severe.
            let mut notes = Vec::new();
            if entry.moved() || state.commit_changed {
                notes.push("moved");
            }
            if state.dirty() {
                notes.push("changes inside");
            }

            // Not cloned overrides rather than joins: the directory is empty,
            // so there is nothing in it to have moved or been changed.
            let (note, colour) = if !entry.cloned {
                (Some("not cloned".to_owned()), p.fg_muted)
            } else if notes.is_empty() {
                (None, p.fg_secondary)
            } else {
                (Some(notes.join(" · ")), p.warning)
            };

            let response = widgets::ref_row(ui, &p, &entry.path, colour, false);
            if let Some(note) = note {
                ui.label(
                    RichText::new(format!("   {note}"))
                        .font(style::ui(text::FS_11))
                        .color(p.fg_muted),
                );
            }

            let response = match (&entry.url, entry.cloned) {
                // Said on the row rather than left to fail on the click: the
                // directory is empty and nothing else on screen explains why.
                (_, false) => response
                    .on_hover_text("Not cloned yet — `git submodule update --init` in a terminal"),
                (Some(url), _) => response.on_hover_text(format!("Open in a tab  ·  {url}")),
                (None, _) => response.on_hover_text("Open in a tab"),
            };

            if response.clicked() && entry.cloned {
                self.open(root.join(&entry.path));
            }
        }
    }

    /// What is put away, under the refs: one row a stash, newest first.
    /// Clicking one shows it in the detail pane as a commit is shown — what
    /// it changed, file by file — with what can be done to it.
    fn stash_section(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let stashes = self.tab().stashes.clone();
        let shown = self.tab().shown_stash;
        let busy = self.tab().busy;

        let open = !self.settings.collapsed.is(Section::Stashes);
        let heading = widgets::section_header(
            ui,
            &p,
            Icon::Stash,
            widgets::Title::Label("Stashes"),
            open,
            Some((Icon::Plus, "Stash the working tree")),
            None,
        );
        if heading.acted {
            self.tab_mut().stashing = Some(Stashing::default());
        }
        if heading.folded {
            self.fold(Section::Stashes);
        }
        if !open {
            return;
        }
        ui.add_space(space::SP_1);

        if stashes.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(space::SP_4);
                ui.label(
                    RichText::new("Nothing stashed")
                        .font(style::ui(text::FS_11))
                        .color(p.fg_muted),
                );
            });
            ui.add_space(space::SP_2);
            return;
        }

        let now = now();
        let mut act = None;
        let mut picked = None;
        for stash in &stashes {
            let selected = stash.id.is_some() && stash.id == shown;
            let response = stash_row(ui, &p, stash, selected, now);
            let response = response.on_hover_text(stash_title(stash));
            if response.clicked() {
                picked = Some(stash.clone());
            }
            response.context_menu(|ui| {
                if let Some(write) = stash_menu(ui, stash, busy) {
                    act = Some(write);
                    ui.close();
                }
            });
        }
        ui.add_space(space::SP_1);

        if let Some(stash) = picked {
            self.show_stash(&stash);
        }
        if let Some(write) = act {
            self.write(write);
        }
    }

    /// Open `stash` in the detail pane, in place of whatever commit was there.
    fn show_stash(&mut self, stash: &jg_git::Stash) {
        let Some(id) = stash.id else { return };
        let tab = self.tab_mut();
        // The detail pane belongs to the history screen.
        tab.view = View::History;
        if tab.shown_stash == Some(id) {
            return;
        }
        tab.selected = None;
        tab.shown_stash = Some(id);
        tab.detail = Detail {
            commit: Some(id),
            ..Default::default()
        };
        tab.diff_cache.clear();
        tab.worker.send(Request::Changes(id));
    }

    /// The stash on show in the detail pane, while it is still in the list:
    /// one applied with Pop, or dropped, has nothing left to show.
    fn shown_stash(&self) -> Option<jg_git::Stash> {
        let id = self.tab().shown_stash?;
        self.tab()
            .stashes
            .iter()
            .find(|s| s.id == Some(id))
            .cloned()
    }

    /// The top of the detail pane for a stash: what it is called, where it
    /// was made, and getting it back.
    fn stash_header(&mut self, ui: &mut egui::Ui, stash: &jg_git::Stash) {
        let p = self.palette;
        ui.label(
            RichText::new(&stash.message)
                .font(style::semibold(text::FS_15))
                .color(p.fg_primary),
        );
        ui.add_space(space::SP_1);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("stash@{{{}}}", stash.index))
                    .font(style::mono(text::FS_12))
                    .color(p.accent),
            );
            if let Some(branch) = &stash.branch {
                ui.label(
                    RichText::new(format!("on {branch}"))
                        .font(style::mono(text::FS_12))
                        .color(p.fg_secondary),
                );
            }
            ui.label(
                RichText::new(format_date(stash.time))
                    .font(style::mono(text::FS_11))
                    .color(p.fg_muted),
            );
        });
        ui.add_space(space::SP_3);

        let ready = !self.tab().busy;
        let mut write = None;
        ui.horizontal_wrapped(|ui| {
            let button = |ui: &mut egui::Ui, label: &str, hint: &str| {
                widgets::button(
                    ui,
                    &p,
                    widgets::Variant::Secondary,
                    widgets::Size::Small,
                    None,
                    label,
                    ready,
                )
                .on_hover_text(hint)
                .clicked()
            };
            if button(ui, "Pop", "Put the work back and forget the stash") {
                write = Some(Write::StashApply {
                    index: stash.index,
                    pop: true,
                });
            }
            if button(ui, "Apply", "Put the work back and keep the stash") {
                write = Some(Write::StashApply {
                    index: stash.index,
                    pop: false,
                });
            }
            if button(ui, "Drop", "Throw this away. There is no undo.") {
                write = Some(Write::StashDrop { index: stash.index });
            }
        });
        if let Some(write) = write {
            self.write(write);
        }
    }

    /// Fetch, pull and push, against the remote named beside them.
    ///
    /// Which one that is only becomes a question worth putting on screen once a
    /// repository has more than one; with a single remote the picker would be a
    /// control with nothing to pick, so the name goes on the tooltips instead.
    /// Which remote and branch the three remote commands act on: exactly what
    /// the toolbar's buttons resolve, so the palette can never send a push
    /// somewhere the button beside it would not have.
    fn remote_target(&self) -> Option<(String, String)> {
        let repo = self.tab().repo.as_ref()?;
        let remote = acting_on(
            &repo.remotes,
            repo.default_remote.as_deref(),
            self.tab().chosen_remote.as_deref(),
        )?
        .to_owned();
        Some((remote, repo.head.branch.clone()?))
    }

    /// Everything the palette can do, in the order an empty query lists them.
    ///
    /// Rebuilt every frame it is open rather than held: half of it is the
    /// branch list, which a fetch can change under the window, and a palette
    /// offering to check out a branch that has been deleted is worse than one
    /// that is a frame late.
    fn command_list(&self) -> Vec<Command> {
        let mut out = Vec::new();
        let mut add = |label: String, group, shortcut, action| {
            out.push(Command {
                label,
                group,
                shortcut,
                action,
            })
        };

        // The things that move commits first: they are what somebody reaches
        // for the keyboard to do.
        add("Fetch".into(), "Remote", None, commands::Action::Fetch);
        add("Pull".into(), "Remote", None, commands::Action::Pull);
        add("Push".into(), "Remote", None, commands::Action::Push);
        add(
            "Push forced".into(),
            "Remote",
            None,
            commands::Action::PushForced,
        );
        add(
            "Refresh".into(),
            "Repository",
            None,
            commands::Action::Refresh,
        );

        add(
            "New branch…".into(),
            "Repository",
            None,
            commands::Action::NewBranch,
        );
        add(
            "Stash changes…".into(),
            "Repository",
            None,
            commands::Action::Stash,
        );
        add(
            "Stashes".into(),
            "Repository",
            Some("Ctrl+S"),
            commands::Action::Stashes,
        );
        add(
            "Open repository…".into(),
            "Repository",
            Some("Ctrl+O"),
            commands::Action::Open,
        );
        add(
            "Open another repository in a tab".into(),
            "Repository",
            Some("Ctrl+T"),
            commands::Action::Open,
        );
        add(
            "Close this tab".into(),
            "Repository",
            Some("Ctrl+W"),
            commands::Action::CloseTab,
        );

        add(
            "Find a commit".into(),
            "History",
            Some("Ctrl+F"),
            commands::Action::Find,
        );
        for (label, scope) in [
            ("All", Scoped::All),
            ("Local", Scoped::Local),
            ("Remote", Scoped::Remote),
        ] {
            add(
                format!("Show {label}"),
                "History",
                None,
                commands::Action::Scope(scope),
            );
        }

        for (screen, label) in [
            (Screen::History, "History"),
            (Screen::Changes, "Changes"),
            (Screen::Conflicts, "Conflicts"),
            (Screen::Clone, "Clone"),
            (Screen::Settings, "Settings"),
        ] {
            add(
                format!("Go to {label}"),
                "Screen",
                None,
                commands::Action::Go(screen),
            );
        }

        add(
            format!("Switch to the {} theme", self.theme.toggled().label()),
            "Appearance",
            None,
            commands::Action::ToggleTheme,
        );

        // Last, and one per branch: this is the reason a palette beats the
        // sidebar on a repository with sixty of them.
        if let Some(repo) = &self.tab().repo {
            let head = repo.head.branch.as_deref();
            for entry in repo
                .refs
                .iter()
                .filter(|r| r.kind == RefKind::LocalBranch && Some(r.name.as_str()) != head)
            {
                add(
                    entry.name.clone(),
                    "Check out branch",
                    None,
                    commands::Action::Checkout(entry.name.clone()),
                );
            }
        }

        out
    }

    /// Do what a command says. Every arm routes to the same call the control
    /// on screen would make, so there is one path to each of these and not two
    /// that have to be kept agreeing.
    fn run_command(&mut self, ctx: &egui::Context, action: commands::Action) {
        match action {
            commands::Action::Go(screen) => {
                self.tab_mut().view = match screen {
                    Screen::History => View::History,
                    Screen::Changes => View::Changes,
                    Screen::Conflicts => View::Conflicts,
                    Screen::Clone => View::Clone,
                    Screen::Settings => View::Settings,
                }
            }
            commands::Action::Open => self.pick_folder(),
            commands::Action::CloseTab => self.close_tab(self.current),
            commands::Action::Refresh => {
                self.tab_mut().worker.send(Request::Reload);
                self.tab_mut().worker.send(Request::Status);
            }
            commands::Action::Fetch => {
                if let Some((remote, _)) = self.remote_target() {
                    self.write(Write::Fetch(remote));
                }
            }
            commands::Action::Pull => {
                if let Some((remote, branch)) = self.remote_target() {
                    self.write(Write::Pull { remote, branch });
                }
            }
            action @ (commands::Action::Push | commands::Action::PushForced) => {
                if let Some((remote, branch)) = self.remote_target() {
                    self.write(Write::Push {
                        remote,
                        branch,
                        set_upstream: true,
                        force: action == commands::Action::PushForced,
                    });
                }
            }
            commands::Action::NewBranch => self.name_branch_here(),
            commands::Action::Checkout(name) => self.write(Write::Checkout(name)),
            commands::Action::Stashes => self.tab_mut().showing_stashes = true,
            commands::Action::Stash => self.tab_mut().stashing = Some(Stashing::default()),
            commands::Action::ToggleTheme => self.set_theme(ctx, self.theme.toggled()),
            commands::Action::Find => {
                self.tab_mut().view = View::History;
                // The box is drawn by the toolbar, not from here, so this asks
                // it to take focus on the next frame — the same thing Ctrl+F
                // does once it is on screen.
                self.focus_search = true;
            }
            commands::Action::Scope(scope) => {
                self.tab_mut().view = View::History;
                self.set_scope(match scope {
                    Scoped::All => Scope::All,
                    Scoped::Local => Scope::Local,
                    Scoped::Remote => Scope::Remote,
                });
            }
        }
    }

    /// The command palette. The design system names it in the status bar and
    /// specifies nothing else about it, so this is a modal in the same idiom as
    /// the app's other dialogs: a box to type in, a list, and the keyboard.
    fn command_palette(&mut self, ui: &mut egui::Ui) {
        if !self.commands.open {
            return;
        }
        let p = self.palette;
        let commands = self.command_list();
        let found = commands::matching(&commands, &self.commands.query);
        self.commands.clamp(found.len());

        let mut chosen = None;
        let mut close = false;

        let modal = egui::Modal::new(egui::Id::new("command-palette")).show(ui.ctx(), |ui| {
            ui.set_width(PALETTE_W);

            let box_ = ui.add(
                egui::TextEdit::singleline(&mut self.commands.query)
                    // The list above it grows and shrinks as the query
                    // narrows, which renumbers an automatic id and drops focus
                    // after one character.
                    .id_salt("command-palette-query")
                    .desired_width(f32::INFINITY)
                    .font(style::ui(text::FS_15))
                    .hint_text("Type a command"),
            );
            // Asked once, on the frame it opens. Every frame is what made the
            // tag dialog's second field impossible to type into.
            if !self.commands.focused {
                box_.request_focus();
                self.commands.focused = true;
            }
            if box_.changed() {
                self.commands.at = 0;
            }

            ui.add_space(space::SP_3);
            egui::ScrollArea::vertical()
                .max_height(PALETTE_H)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if found.is_empty() {
                        ui.add_space(space::SP_4);
                        ui.label(
                            RichText::new("Nothing matches.")
                                .font(style::ui(text::FS_12))
                                .color(p.fg_muted),
                        );
                    }
                    for (n, command) in found.iter().enumerate() {
                        if palette_row(ui, &p, command, n == self.commands.at) {
                            chosen = Some(command.action.clone());
                        }
                    }
                });
        });

        // Read off the events rather than off `i.modifiers`: a frame carries
        // every event since the last one, and the key may already be back up.
        ui.ctx().input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                self.commands.step(1, found.len());
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                self.commands.step(-1, found.len());
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                chosen = found.get(self.commands.at).map(|c| c.action.clone());
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                close = true;
            }
        });

        if let Some(action) = chosen {
            self.commands.close();
            self.run_command(ui.ctx(), action);
        } else if close || modal.should_close() {
            self.commands.close();
        }
    }

    fn remote_buttons(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let tab = self.tab();
        let Some(repo) = &tab.repo else { return };
        let remotes = repo.remotes.clone();
        let branch = repo.head.branch.clone();
        let remote = acting_on(
            &remotes,
            repo.default_remote.as_deref(),
            self.tab().chosen_remote.as_deref(),
        )
        .map(str::to_owned);

        ui.add_space(space::SP_3);
        // The design system's own toolbar: a bare `IconButton` for refresh, and
        // labelled buttons carrying the download and upload glyphs for the
        // three that move commits. Push is the primary one, as it is there.
        if widgets::icon_button(ui, &p, Icon::Refresh, false)
            .on_hover_text("Read the history and the working tree again")
            .clicked()
        {
            self.tab_mut().worker.send(Request::Reload);
            self.tab_mut().worker.send(Request::Status);
        }

        // Both are needed to push or pull: a detached HEAD has no branch to
        // name, and without a remote there is nowhere to send it.
        let against = remote.clone().zip(branch.clone());
        let enabled = against.is_some() && !self.tab().busy;
        let at = |verb: &str| match (&remote, &branch) {
            (Some(remote), Some(branch)) => format!("{verb} {branch} — {remote}"),
            _ => format!("{verb} — nothing to {} against", verb.to_lowercase()),
        };

        let (push, arrow) = widgets::split_button(
            ui,
            &p,
            widgets::Variant::Primary,
            widgets::Size::Medium,
            Some(Icon::Up),
            "Push",
            enabled,
        );
        let mut pushed = push.on_hover_text(at("Push")).clicked();
        let mut forced = false;
        egui::Popup::menu(&arrow.on_hover_text("More ways to push"))
            .align(egui::RectAlign::BOTTOM_END)
            .show(|ui| {
                if ui.button("Push").clicked() {
                    pushed = true;
                }
                if ui
                    .button("Push forced")
                    .on_hover_text(
                        "Replace what the remote's branch holds with this one. \
                     Commits pushed there since the last fetch are never \
                     replaced: the push is refused instead.",
                    )
                    .clicked()
                {
                    forced = true;
                }
            });
        let pulled = widgets::button(
            ui,
            &p,
            widgets::Variant::Secondary,
            widgets::Size::Medium,
            Some(Icon::Down),
            "Pull",
            enabled,
        )
        .on_hover_text(format!(
            "{} — fast-forward, or ask how to reconcile a divergence",
            at("Pull")
        ))
        .clicked();
        let fetched = widgets::button(
            ui,
            &p,
            widgets::Variant::Secondary,
            widgets::Size::Medium,
            Some(Icon::Down),
            "Fetch",
            enabled,
        )
        .on_hover_text(match &remote {
            Some(remote) => format!("Fetch {remote}"),
            None => "No remote is configured".to_owned(),
        })
        .clicked();

        self.remote_picker(ui, &remotes, remote.as_deref());

        let Some((remote, branch)) = against else {
            return;
        };
        if pushed || forced {
            self.write(Write::Push {
                remote,
                branch,
                // Harmless when an upstream is already set, and the thing the
                // user meant when it is not.
                set_upstream: true,
                force: forced,
            });
        } else if pulled {
            self.write(Write::Pull { remote, branch });
        } else if fetched {
            self.write(Write::Fetch(remote));
        }
    }

    /// Which remote the three buttons act on, where there is a choice.
    ///
    /// The choice is remembered for as long as the window is open and no
    /// further: writing it to the repository's config would be jellygit
    /// quietly changing what a plain `git push` in a terminal does, which is
    /// not a client's decision to make. Every session therefore starts on
    /// git's own answer, which is the one the terminal would give too.
    fn remote_picker(&mut self, ui: &mut egui::Ui, remotes: &[String], acting_on: Option<&str>) {
        if remotes.len() < 2 {
            return;
        }
        let Some(acting_on) = acting_on else { return };
        let font = style::mono(text::FS_11);
        let name = |text: &str| RichText::new(text).font(font.clone());

        // Sized to the longest name it can be showing, so that picking one
        // does not resize the toolbar under the pointer. Left to itself the
        // box takes a fixed width far wider than any remote is named.
        let widest = remotes
            .iter()
            .map(|remote| {
                ui.painter()
                    .layout_no_wrap(remote.clone(), font.clone(), Color32::PLACEHOLDER)
                    .rect
                    .width()
            })
            .fold(0.0_f32, f32::max);

        egui::ComboBox::from_id_salt("remote-picker")
            .width(widest)
            .selected_text(name(acting_on))
            .show_ui(ui, |ui| {
                for remote in remotes {
                    if ui
                        .selectable_label(remote == acting_on, name(remote))
                        .clicked()
                    {
                        self.tab_mut().chosen_remote = Some(remote.clone());
                    }
                }
            })
            .response
            .on_hover_text("Which remote to fetch, pull and push against");
    }

    /// Find a commit in the history that is loaded.
    ///
    /// Stepping to a match *selects* it, which is what finding a commit is for
    /// — the detail pane opens on it as if it had been clicked, so there is no
    /// second kind of "current row" to tell apart from the selection.
    fn search_box(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let Some(count) = self.tab().repo.as_ref().map(|repo| repo.commits.len()) else {
            return;
        };

        let mut jump = None;
        let has_matches = self.tab().search.hits() > 0;

        // The enclosing layout runs right to left, so these are added in the
        // reverse of how they are read: arrows, count, box.
        //
        // Mono, as the conflict screen's steppers are: the vendored Hanken
        // Grotesk has no ↑ or ↓ and draws them as tofu, and JetBrains Mono has
        // both.
        let arrow =
            |glyph: &str| egui::Button::new(RichText::new(glyph).font(style::mono(text::FS_12)));
        if ui
            .add_enabled(has_matches, arrow("↓"))
            .on_hover_text("Next match  ·  Enter")
            .clicked()
        {
            jump = self.tab_mut().search.step(true);
        }
        if ui
            .add_enabled(has_matches, arrow("↑"))
            .on_hover_text("Previous match  ·  Shift+Enter")
            .clicked()
        {
            jump = self.tab_mut().search.step(false);
        }

        let label = self.tab().search.label();
        if !label.is_empty() {
            ui.label(
                RichText::new(label)
                    .font(style::ui(text::FS_11))
                    .color(if has_matches { p.fg_muted } else { p.warning }),
            );
            // A count taken over a history that is still being read is not the
            // final one, and "no matches" out of it is not an answer at all.
            // The rows arrive within a second, so this is a brief caveat rather
            // than a fixture of the toolbar — but for that second it is the
            // difference between a partial count and a wrong one.
            if self.tab().filling {
                ui.label(
                    RichText::new("· still reading")
                        .font(style::ui(text::FS_11))
                        .color(p.fg_muted),
                );
            }
        }

        // The window that is loaded is the window that is searched, so the box
        // says how many commits that actually is rather than implying the
        // whole repository.
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.tabs[self.current].search.query)
                // Named rather than left to the automatic id, which counts the
                // widgets added before it: the count beside the box only
                // exists once something matches, so the first keystroke would
                // renumber the box, and egui would take it for a different
                // widget and drop the focus. Typing a second character then
                // goes nowhere.
                .id_salt("history-search")
                .hint_text(
                    RichText::new(format!("Search {} commits", clone::thousands(count as u64)))
                        .font(style::ui(text::FS_12)),
                )
                .desired_width(SEARCH_W)
                .font(style::ui(text::FS_12)),
        );

        // `consume_key` matches the modifiers carried by the key event itself.
        // Testing `i.modifiers` instead reads the state left at the end of the
        // frame, by which time a briefly-held Ctrl has already come back up
        // and the shortcut silently does nothing.
        // The design system's `Input` carries its icon inside the box; egui has
        // no room in one, so it goes immediately before it, which is where it
        // reads the same way.
        let glyph =
            ui.allocate_exact_size(egui::Vec2::splat(icons::size::ROW), egui::Sense::hover());
        icons::image(Icon::Search, icons::size::ROW, p.fg_muted).paint_at(ui, glyph.0);

        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
            || std::mem::take(&mut self.focus_search)
        {
            field.request_focus();
        }

        let mut rerun = field.changed();
        // Both keys make the box surrender focus, so they are read off the
        // frame it was given up on rather than off one where it still has it.
        if field.lost_focus() {
            // Shift is read off the Enter event itself, not off `i.modifiers`.
            // A frame carries every event that arrived since the last one, and
            // the key press and the shift release usually arrive together — so
            // the modifier state by the time the frame is looked at has shift
            // already back up, and Shift+Enter walks forwards.
            let (escaped, entered) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::Escape),
                    i.events.iter().find_map(|event| match event {
                        egui::Event::Key {
                            key: egui::Key::Enter,
                            pressed: true,
                            modifiers,
                            ..
                        } => Some(modifiers.shift),
                        _ => None,
                    }),
                )
            });
            if escaped {
                self.tab_mut().search.clear();
                rerun = true;
            } else if let Some(back) = entered {
                jump = self.tab_mut().search.step(!back);
                // Handed straight back, so a run of matches can be walked with
                // Enter alone rather than clicking into the box between each.
                field.request_focus();
            }
        }

        if rerun {
            let tab = self.tab_mut();
            if let Some(repo) = &tab.repo {
                let commits = repo.commits.clone();
                tab.search.run(&commits);
            }
            // Typing lands on a match as it is typed, as a find-in-page does;
            // Enter is then for the *next* one.
            jump = self.tab_mut().search.current();
        }

        if let Some(row) = jump {
            self.select(row);
            self.tab_mut().scroll_to = Some(row);
        }
    }

    /// What can be done to the selected commit, as the design system's
    /// `HistoryScreen` lays them out: the three that write, then the two that
    /// ask first, with **Copy hash** off on its own at the right.
    ///
    /// Revert and cherry-pick are not asked about. Both only ever *add* a
    /// commit, so the way out of a mistaken one is another click; reset and tag
    /// are the two that need a word first, and they are the two with a dialog.
    fn commit_actions(&mut self, ui: &mut egui::Ui, id: ObjectId) {
        let p = self.palette;
        let ready = !self.tab().busy;
        let on_branch = self.on_head_line(id);
        let mut picked = None;

        // Wrapped, not a single row: the design's version of this has four
        // buttons and a 380px pane to put them in, and this port has eight.
        // At that width the last ones drew on top of each other.
        ui.horizontal_wrapped(|ui| {
            for action in CommitAction::ALL {
                let (variant, icon) = match action {
                    CommitAction::CopyHash => (widgets::Variant::Ghost, None),
                    CommitAction::Tag => (widgets::Variant::Secondary, Some(Icon::Tag)),
                    _ => (widgets::Variant::Secondary, None),
                };
                let enabled = action.enabled(ready, on_branch);
                let hint = match action {
                    // The whole id, where the row shows seven characters.
                    CommitAction::CopyHash => id.to_string(),
                    _ => action.hint(on_branch).to_owned(),
                };
                if widgets::button(
                    ui,
                    &p,
                    variant,
                    widgets::Size::Small,
                    icon,
                    action.label(),
                    enabled,
                )
                .on_hover_text(hint)
                .clicked()
                {
                    picked = Some(action);
                }
            }
        });

        if let Some(action) = picked {
            self.commit_action(id, action);
        }
    }

    /// Do `action` to the commit `id`: a write, or a dialog that asks first.
    fn commit_action(&mut self, id: ObjectId, action: CommitAction) {
        match action {
            CommitAction::Checkout => self.write(Write::Checkout(id.to_string())),
            CommitAction::Revert => self.write(Write::Revert(id)),
            CommitAction::CherryPick => self.write(Write::CherryPick(id)),
            CommitAction::Branch => self.name_branch(id.to_string(), short_hash(&id)),
            CommitAction::Reword => {
                let (summary, body) = self
                    .tab()
                    .repo
                    .as_ref()
                    .and_then(|repo| repo.commits.iter().find(|c| c.id == id))
                    .and_then(|c| c.details.as_ref())
                    .map(|d| (d.summary.clone(), d.body.clone()))
                    .unwrap_or_default();
                self.tab_mut().rewording = Some(Rewording {
                    target: id,
                    summary,
                    body,
                    focused: false,
                });
            }
            CommitAction::Tag => {
                self.tab_mut().tagging = Some(Tagging {
                    target: id,
                    name: String::new(),
                    message: String::new(),
                    focused: false,
                });
            }
            CommitAction::Reset => self.tab_mut().resetting = Some(id),
            CommitAction::Rebase => {
                self.tab_mut().rebasing = Some(Rebasing {
                    onto: id,
                    label: short_hash(&id),
                });
            }
            CommitAction::CopyHash => {
                // The whole id, not the seven characters on screen: a hash is
                // copied to paste somewhere that wants all of it.
                self.ctx.copy_text(id.to_string());
                self.tab_mut().note = Some(format!("Copied {}", short_hash(&id)));
            }
        }
    }

    /// Where the current branch is and what is waiting, along the bottom.
    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        ui.horizontal_centered(|ui| {
            ui.add_space(space::SP_5);

            if let Some(repo) = &self.tab().repo {
                ui.label(
                    RichText::new(repo.head.branch.as_deref().unwrap_or("detached HEAD"))
                        .font(style::mono(text::FS_11))
                        .color(p.fg_secondary),
                );
                ui.label(
                    RichText::new(format!("{} commits", repo.commits.len()))
                        .font(style::ui(text::FS_11))
                        .color(p.fg_muted),
                );
            }

            if let Some(status) = &self.tab().status {
                let staged = status.staged().count();
                let unstaged = status.unstaged().count();
                ui.label(
                    RichText::new(format!("{staged} staged · {unstaged} not staged"))
                        .font(style::ui(text::FS_11))
                        .color(p.fg_muted),
                );
                if status.has_conflicts() {
                    ui.label(
                        RichText::new(format!("{} conflicted", status.conflicts().count()))
                            .font(style::medium(text::FS_11))
                            .color(p.danger),
                    );
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(space::SP_5);
                // The one place the design system mentions the palette at all,
                // and the only way anybody finds out the shortcut exists.
                if ui
                    .add(
                        egui::Label::new(
                            RichText::new("Command palette  Ctrl+K")
                                .font(style::ui(text::FS_11))
                                .color(p.fg_muted),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_text("Everything jellygit can do, by name")
                    .clicked()
                {
                    self.commands.open();
                }

                if let Some(note) = &self.tab().note {
                    ui.add_space(space::SP_5);
                    ui.label(
                        RichText::new(note)
                            .font(style::ui(text::FS_11))
                            .color(p.fg_muted),
                    );
                }
            });
        });
    }

    /// The one dialog for the four things that can be done to a remote.
    ///
    /// Two fields on the Add, which is why focus is asked for on the frame it
    /// opens and not on every frame: a field that asks every frame takes it
    /// straight back from the one clicked into, and the URL gets typed into
    /// the name. A one-field dialog gets away with it; this one does not.
    fn remote_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(mut edit) = self.tab().editing_remote.clone() else {
            return;
        };
        let p = self.palette;
        let opening = self.tab().remote_dialog_opening;
        self.tab_mut().remote_dialog_opening = false;

        let (title, note) = match &edit {
            RemoteEdit::Add { .. } => ("Add a remote", String::new()),
            RemoteEdit::Url { remote, .. } => ("Change the URL", format!("of {remote}")),
            RemoteEdit::Rename { remote, .. } => ("Rename a remote", format!("{remote} becomes")),
            RemoteEdit::Remove { remote } => ("Remove a remote", remote.clone()),
        };

        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("remote")).show(ui.ctx(), |ui| {
            ui.set_width(380.0);
            ui.label(
                RichText::new(title)
                    .font(style::semibold(text::FS_15))
                    .color(p.fg_primary),
            );
            if !note.is_empty() {
                ui.add_space(space::SP_2);
                ui.label(
                    RichText::new(&note)
                        .font(style::mono(text::FS_12))
                        .color(p.fg_muted),
                );
            }
            ui.add_space(space::SP_4);

            let field = |ui: &mut egui::Ui, text: &mut String, hint: &str, first: bool| {
                let response = ui.add(
                    egui::TextEdit::singleline(text)
                        .desired_width(f32::INFINITY)
                        .font(style::mono(text::FS_13))
                        .hint_text(hint),
                );
                if opening && first {
                    response.request_focus();
                }
                response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
            };

            let (confirmed, ready) = match &mut edit {
                RemoteEdit::Add { name, url } => {
                    let a = field(ui, name, "name — origin, upstream", true);
                    ui.add_space(space::SP_3);
                    let b = field(ui, url, "https://… or git@…", false);
                    (a || b, !name.trim().is_empty() && !url.trim().is_empty())
                }
                RemoteEdit::Url { url, .. } => {
                    let done = field(ui, url, "https://… or git@…", true);
                    (done, !url.trim().is_empty())
                }
                RemoteEdit::Rename { to, .. } => {
                    let done = field(ui, to, "name", true);
                    (done, !to.trim().is_empty())
                }
                RemoteEdit::Remove { .. } => {
                    ui.label(
                        RichText::new(
                            "The remote and its remote-tracking branches go. Nothing is \
                             pushed, and nothing on the server is touched.",
                        )
                        .font(style::ui(text::FS_12))
                        .color(p.fg_secondary),
                    );
                    (false, true)
                }
            };

            ui.add_space(space::SP_5);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (verb, variant) = match &edit {
                        RemoteEdit::Add { .. } => ("Add", widgets::Variant::Primary),
                        RemoteEdit::Url { .. } => ("Change", widgets::Variant::Primary),
                        RemoteEdit::Rename { .. } => ("Rename", widgets::Variant::Primary),
                        RemoteEdit::Remove { .. } => ("Remove", widgets::Variant::Danger),
                    };
                    let go =
                        widgets::button(ui, &p, variant, widgets::Size::Medium, None, verb, ready)
                            .clicked();

                    if (go || confirmed) && ready {
                        let write = match &edit {
                            RemoteEdit::Add { name, url } => Write::RemoteAdd {
                                name: name.trim().to_owned(),
                                url: url.trim().to_owned(),
                            },
                            RemoteEdit::Url { remote, url } => Write::RemoteSetUrl {
                                name: remote.clone(),
                                url: url.trim().to_owned(),
                            },
                            RemoteEdit::Rename { remote, to } => Write::RemoteRename {
                                from: remote.clone(),
                                to: to.trim().to_owned(),
                            },
                            RemoteEdit::Remove { remote } => Write::RemoteRemove(remote.clone()),
                        };
                        self.write(write);
                        close = true;
                    }
                    if widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Secondary,
                        widgets::Size::Medium,
                        None,
                        "Cancel",
                        true,
                    )
                    .clicked()
                    {
                        close = true;
                    }
                });
            });
        });

        if close || modal.should_close() {
            self.tab_mut().editing_remote = None;
        } else {
            self.tab_mut().editing_remote = Some(edit);
        }
    }

    /// Open the new-branch dialog on what the history is showing: the
    /// selected commit, or HEAD with nothing selected. For the sidebar's `+`
    /// and the palette, which are not about any one commit.
    fn name_branch_here(&mut self) {
        // Branching from what is selected is what the graph is for; with
        // nothing selected, HEAD is the only sensible default.
        let start = self
            .tab()
            .selected
            .and_then(|row| self.tab().repo.as_ref()?.commits.get(row))
            .map(|commit| commit.id);
        match start {
            Some(id) => self.name_branch(id.to_string(), short_hash(&id)),
            None => {
                self.tab_mut().naming_branch = Some(NamingBranch {
                    name: String::new(),
                    start: None,
                    from: "HEAD".to_owned(),
                });
            }
        }
    }

    /// Open the new-branch dialog to start at `start` — a commit id or a ref
    /// name, whatever git takes — called `from` in the dialog.
    fn name_branch(&mut self, start: String, from: String) {
        self.tab_mut().naming_branch = Some(NamingBranch {
            name: String::new(),
            start: Some(start),
            from,
        });
    }

    fn new_branch_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(NamingBranch {
            mut name,
            start,
            from,
        }) = self.tab().naming_branch.clone()
        else {
            return;
        };
        let p = self.palette;

        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("new-branch")).show(ui.ctx(), |ui| {
            ui.set_width(320.0);
            ui.label(
                RichText::new("New branch")
                    .font(style::semibold(text::FS_15))
                    .color(p.fg_primary),
            );
            ui.add_space(space::SP_3);
            ui.label(
                RichText::new(format!("from {from}"))
                    .font(style::mono(text::FS_11))
                    .color(p.fg_muted),
            );
            ui.add_space(space::SP_3);

            let field = ui.add(
                egui::TextEdit::singleline(&mut name)
                    .desired_width(f32::INFINITY)
                    .font(style::mono(text::FS_13))
                    .hint_text("branch name"),
            );
            field.request_focus();

            let confirmed = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(space::SP_5);

            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let create = widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Primary,
                        widgets::Size::Medium,
                        None,
                        "Create",
                        !name.trim().is_empty(),
                    )
                    .clicked();
                    if create || confirmed {
                        self.write(Write::CreateBranch {
                            name: name.trim().to_owned(),
                            start: start.clone(),
                        });
                        close = true;
                    }
                    if widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Secondary,
                        widgets::Size::Medium,
                        None,
                        "Cancel",
                        true,
                    )
                    .clicked()
                    {
                        close = true;
                    }
                });
            });
        });

        if close || modal.should_close() {
            self.tab_mut().naming_branch = None;
        } else {
            self.tab_mut().naming_branch = Some(NamingBranch { name, start, from });
        }
    }

    /// Name a commit.
    ///
    /// A message is optional, and what it decides is the *kind* of tag: given
    /// one, git writes a tag object with an author and a date; without one the
    /// name is a bare pointer. The dialog says which is about to happen rather
    /// than offering the choice as a switch, because the message is the choice.
    fn tag_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(mut tagging) = self.tab_mut().tagging.take() else {
            return;
        };
        let p = self.palette;
        let mut close = false;

        let modal = egui::Modal::new(egui::Id::new("new-tag")).show(ui.ctx(), |ui| {
            ui.set_width(340.0);
            ui.label(
                RichText::new("New tag")
                    .font(style::semibold(text::FS_15))
                    .color(p.fg_primary),
            );
            ui.add_space(space::SP_3);
            ui.label(
                RichText::new(format!("on {}", short_hash(&tagging.target)))
                    .font(style::mono(text::FS_11))
                    .color(p.fg_muted),
            );
            ui.add_space(space::SP_3);

            let field = ui.add(
                egui::TextEdit::singleline(&mut tagging.name)
                    .desired_width(f32::INFINITY)
                    .font(style::mono(text::FS_13))
                    .hint_text("v1.0.0"),
            );
            if !tagging.focused {
                field.request_focus();
                tagging.focused = true;
            }
            let confirmed = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

            ui.add_space(space::SP_2);
            ui.add(
                egui::TextEdit::singleline(&mut tagging.message)
                    .desired_width(f32::INFINITY)
                    .font(style::ui(text::FS_12))
                    .hint_text("message (optional)"),
            );
            ui.add_space(space::SP_2);
            ui.label(
                RichText::new(if tagging.message.trim().is_empty() {
                    "A lightweight tag: a name pointing straight at the commit."
                } else {
                    "An annotated tag, carrying this message, its author and a date."
                })
                .font(style::ui(text::FS_11))
                .color(p.fg_muted),
            );

            ui.add_space(space::SP_5);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let create = widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Primary,
                        widgets::Size::Medium,
                        None,
                        "Create",
                        !tagging.name.trim().is_empty(),
                    )
                    .clicked();
                    if create || confirmed {
                        let message = tagging.message.trim();
                        self.write(Write::CreateTag {
                            name: tagging.name.trim().to_owned(),
                            target: tagging.target,
                            message: (!message.is_empty()).then(|| message.to_owned()),
                        });
                        close = true;
                    }
                    if widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Secondary,
                        widgets::Size::Medium,
                        None,
                        "Cancel",
                        true,
                    )
                    .clicked()
                    {
                        close = true;
                    }
                });
            });
        });

        if !close && !modal.should_close() {
            self.tab_mut().tagging = Some(tagging);
        }
    }

    /// Whether `id` is `HEAD` or behind it in the loaded history: a commit that
    /// can be reworded, because the branch that moves is the checked-out one.
    ///
    /// Worked out once per walk and `HEAD`, not per frame: it is a walk over
    /// parents, and the history can be a hundred thousand commits long.
    fn on_head_line(&mut self, id: ObjectId) -> bool {
        let Some(repo) = self.tab().repo.as_ref() else {
            return false;
        };
        let key = (repo.generation, repo.head.target);
        let fresh = self
            .tab()
            .head_line
            .as_ref()
            .is_some_and(|(generation, head, _)| (*generation, *head) == key);
        if !fresh {
            let parents: HashMap<ObjectId, &[ObjectId]> = repo
                .commits
                .iter()
                .map(|c| (c.id, c.parents.as_slice()))
                .collect();
            let mut line = HashSet::new();
            let mut todo: Vec<ObjectId> = repo.head.target.into_iter().collect();
            while let Some(at) = todo.pop() {
                if line.insert(at) {
                    todo.extend(parents.get(&at).copied().unwrap_or_default());
                }
            }
            self.tab_mut().head_line = Some((key.0, key.1, line));
        }
        self.tab()
            .head_line
            .as_ref()
            .is_some_and(|(_, _, line)| line.contains(&id))
    }

    /// A new message for a commit on the checked-out branch.
    fn reword_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(mut rewording) = self.tab_mut().rewording.take() else {
            return;
        };
        let p = self.palette;
        let mut close = false;
        let is_head = self
            .tab()
            .repo
            .as_ref()
            .is_some_and(|repo| repo.head.target == Some(rewording.target));

        let modal = egui::Modal::new(egui::Id::new("reword")).show(ui.ctx(), |ui| {
            ui.set_width(460.0);
            ui.label(
                RichText::new("Edit message")
                    .font(style::semibold(text::FS_15))
                    .color(p.fg_primary),
            );
            ui.add_space(space::SP_3);
            ui.label(
                RichText::new(format!("of {}", short_hash(&rewording.target)))
                    .font(style::mono(text::FS_11))
                    .color(p.fg_muted),
            );
            ui.add_space(space::SP_3);

            let field = ui.add(
                egui::TextEdit::singleline(&mut rewording.summary)
                    .desired_width(f32::INFINITY)
                    .font(style::ui(text::FS_13))
                    .hint_text("Summary"),
            );
            if !rewording.focused {
                field.request_focus();
                rewording.focused = true;
            }
            ui.add_space(space::SP_2);
            ui.add(
                egui::TextEdit::multiline(&mut rewording.body)
                    .desired_width(f32::INFINITY)
                    .desired_rows(6)
                    .font(style::ui(text::FS_12))
                    .hint_text("Describe what changed and why."),
            );
            ui.add_space(space::SP_2);
            ui.label(
                RichText::new(if is_head {
                    "Only the message changes: the files, the author and the date stay as they are."
                } else {
                    "Only the message changes. The commits after it are written again on top, \
                     with the same contents."
                })
                .font(style::ui(text::FS_11))
                .color(p.fg_muted),
            );
            ui.label(
                RichText::new("If it was already pushed, the branch will need a force push.")
                    .font(style::ui(text::FS_11))
                    .color(p.fg_muted),
            );

            ui.add_space(space::SP_5);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Primary,
                        widgets::Size::Medium,
                        None,
                        "Save",
                        !rewording.summary.trim().is_empty() && !self.tab().busy,
                    )
                    .clicked()
                    {
                        self.write(Write::Reword {
                            id: rewording.target,
                            summary: rewording.summary.trim().to_owned(),
                            body: rewording.body.trim().to_owned(),
                        });
                        close = true;
                    }
                    if widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Secondary,
                        widgets::Size::Medium,
                        None,
                        "Cancel",
                        true,
                    )
                    .clicked()
                    {
                        close = true;
                    }
                });
            });
        });

        if !close && !modal.should_close() {
            self.tab_mut().rewording = Some(rewording);
        }
    }

    /// Move the current branch to a commit, and say what happens to the work
    /// between here and there.
    ///
    /// The three modes differ only in how much they take back with the branch,
    /// and the difference is the whole question — so each is its own button with
    /// its own sentence, rather than a mode picker and one "Reset". Hard is
    /// drawn as the destructive one because it is the only one of the three
    /// that loses work.
    fn reset_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(id) = self.tab().resetting else {
            return;
        };
        let p = self.palette;
        let mut close = false;

        let modal = egui::Modal::new(egui::Id::new("reset")).show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            ui.label(
                RichText::new(format!(
                    "Reset {} to {}",
                    self.branch_name(),
                    short_hash(&id)
                ))
                .font(style::semibold(text::FS_15))
                .color(p.fg_primary),
            );
            ui.add_space(space::SP_3);
            ui.label(
                RichText::new(
                    "Everything committed after this point stops being on the branch. \
                     What happens to the changes themselves is the choice:",
                )
                .font(style::ui(text::FS_12))
                .color(p.fg_secondary),
            );
            ui.add_space(space::SP_4);

            let mut chosen = None;
            for (how, title, what) in [
                (
                    Reset::Soft,
                    "Keep staged",
                    "The changes stay staged, ready to be committed again as one.",
                ),
                (
                    Reset::Mixed,
                    "Keep unstaged",
                    "The changes stay in the working tree, out of the index.",
                ),
                (
                    Reset::Hard,
                    "Discard",
                    "The changes go. There is no undo for this one.",
                ),
            ] {
                ui.horizontal(|ui| {
                    let variant = if how == Reset::Hard {
                        widgets::Variant::Danger
                    } else {
                        widgets::Variant::Secondary
                    };
                    if widgets::button(ui, &p, variant, widgets::Size::Medium, None, title, true)
                        .clicked()
                    {
                        chosen = Some(how);
                    }
                    ui.label(
                        RichText::new(what)
                            .font(style::ui(text::FS_11))
                            .color(p.fg_muted),
                    );
                });
                ui.add_space(space::SP_2);
            }

            if let Some(how) = chosen {
                self.write(Write::ResetTo { id, how });
                close = true;
            }

            ui.add_space(space::SP_3);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Secondary,
                        widgets::Size::Medium,
                        None,
                        "Cancel",
                        true,
                    )
                    .clicked()
                    {
                        close = true;
                    }
                });
            });
        });

        if close || modal.should_close() {
            self.tab_mut().resetting = None;
        }
    }

    /// Replay the current branch onto a commit or a branch, once the user has
    /// said yes.
    ///
    /// Asked about, unlike a cherry-pick, because a rebase does not add to the
    /// history: it rewrites the branch's own commits, and anyone who already
    /// has the old ones is left holding a history that no longer exists here.
    fn rebase_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(Rebasing { onto, label }) = self.tab().rebasing.clone() else {
            return;
        };
        let p = self.palette;
        let mut close = false;

        let modal = egui::Modal::new(egui::Id::new("rebase")).show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            ui.label(
                RichText::new(format!("Rebase {} onto {label}", self.branch_name()))
                    .font(style::semibold(text::FS_15))
                    .color(p.fg_primary),
            );
            ui.add_space(space::SP_3);
            ui.label(
                RichText::new(format!(
                    "The commits on {} that {label} does not have are replayed on top of it, \
                     one by one, as new commits.",
                    self.branch_name()
                ))
                .font(style::ui(text::FS_12))
                .color(p.fg_secondary),
            );
            ui.add_space(space::SP_2);
            ui.label(
                RichText::new("If they were already pushed, the branch will need a force push.")
                    .font(style::ui(text::FS_11))
                    .color(p.fg_muted),
            );
            ui.add_space(space::SP_4);

            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Primary,
                        widgets::Size::Medium,
                        None,
                        "Rebase",
                        !self.tab().busy,
                    )
                    .clicked()
                    {
                        self.write(Write::Integrate {
                            onto,
                            how: Integrate::Rebase,
                            label: label.clone(),
                        });
                        close = true;
                    }
                    if widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Secondary,
                        widgets::Size::Medium,
                        None,
                        "Cancel",
                        true,
                    )
                    .clicked()
                    {
                        close = true;
                    }
                });
            });
        });

        if close || modal.should_close() {
            self.tab_mut().rebasing = None;
        }
    }

    /// A push the remote refused, and the offer to force it.
    ///
    /// Asked rather than shown as git's error: the refusal is almost always a
    /// branch that was rebased or amended after it was pushed, and the answer
    /// to that is a force push — which is the user's to choose, not ours.
    fn push_rejected_dialog(&mut self, ui: &mut egui::Ui) {
        let Some((remote, branch)) = self.tab().push_rejected.clone() else {
            return;
        };
        let p = self.palette;
        let mut close = false;

        let modal = egui::Modal::new(egui::Id::new("push-rejected")).show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            ui.label(
                RichText::new("The push was rejected")
                    .font(style::semibold(text::FS_15))
                    .color(p.fg_primary),
            );
            ui.add_space(space::SP_3);
            ui.label(
                RichText::new(format!(
                    "{remote}/{branch} has commits that {branch} does not, usually \
                     because {branch} was rebased or amended after it was pushed."
                ))
                .font(style::ui(text::FS_12))
                .color(p.fg_secondary),
            );
            ui.add_space(space::SP_2);
            ui.label(
                RichText::new(
                    "A force push replaces them with this branch. Nothing has been changed yet.",
                )
                .font(style::ui(text::FS_11))
                .color(p.fg_muted),
            );
            ui.add_space(space::SP_4);

            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Danger,
                        widgets::Size::Medium,
                        None,
                        "Force push",
                        !self.tab().busy,
                    )
                    .clicked()
                    {
                        self.write(Write::Push {
                            remote: remote.clone(),
                            branch: branch.clone(),
                            set_upstream: false,
                            force: true,
                        });
                        close = true;
                    }
                    if widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Secondary,
                        widgets::Size::Medium,
                        None,
                        "Cancel",
                        true,
                    )
                    .clicked()
                    {
                        close = true;
                    }
                });
            });
        });

        if close || modal.should_close() {
            self.tab_mut().push_rejected = None;
        }
    }

    /// What the checked-out branch is called, for a sentence about it.
    fn branch_name(&self) -> String {
        self.tab()
            .repo
            .as_ref()
            .and_then(|repo| repo.head.branch.clone())
            .unwrap_or_else(|| "HEAD".to_owned())
    }

    /// Ask how to reconcile a branch a pull found had diverged.
    ///
    /// The two ways out leave different histories behind, so the choice is put
    /// to the user rather than guessed at from configuration. Dismissing the
    /// dialog is a real answer — the fetch already happened and nothing else
    /// has, so walking away leaves the repository exactly where it was.
    fn diverged_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(diverged) = &self.tab().diverged else {
            return;
        };
        let p = self.palette;
        let upstream = diverged.upstream();
        let summary = diverged.summary();
        let onto = diverged.onto;

        let mut chosen: Option<Integrate> = None;
        let mut close = false;

        let modal = egui::Modal::new(egui::Id::new("diverged")).show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            ui.label(
                RichText::new("The branches have diverged")
                    .font(style::semibold(text::FS_15))
                    .color(p.fg_primary),
            );
            ui.add_space(space::SP_3);
            ui.label(
                RichText::new(summary)
                    .font(style::ui(text::FS_13))
                    .color(p.fg_secondary),
            );
            ui.add_space(space::SP_2);
            ui.label(
                RichText::new("Nothing has been changed yet.")
                    .font(style::ui(text::FS_11))
                    .color(p.fg_muted),
            );
            ui.add_space(space::SP_5);

            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let rebase = widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Primary,
                        widgets::Size::Medium,
                        None,
                        "Rebase and fast-forward",
                        true,
                    )
                    .on_hover_text(format!(
                        "Replay your commits on top of {upstream}, leaving the history linear"
                    ))
                    .clicked();
                    let merge = widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Secondary,
                        widgets::Size::Medium,
                        Some(Icon::Merge),
                        "Merge",
                        true,
                    )
                    .on_hover_text(
                        "Join the two with a merge commit, leaving both sides as they are",
                    )
                    .clicked();
                    if ui
                        .button(RichText::new("Cancel").font(style::ui(text::FS_13)))
                        .on_hover_text("Leave the branch as it is; what was fetched stays fetched")
                        .clicked()
                    {
                        close = true;
                    }

                    if rebase {
                        chosen = Some(Integrate::Rebase);
                    } else if merge {
                        chosen = Some(Integrate::Merge);
                    }
                });
            });
        });

        if let Some(how) = chosen {
            self.write(Write::Integrate {
                onto,
                how,
                label: upstream,
            });
            close = true;
        }
        if close || modal.should_close() {
            self.tab_mut().diverged = None;
        }
    }

    /// Putting work aside, and the list of what has been put aside.
    ///
    /// The design system pins a "N stashes" card to the foot of the sidebar but
    /// specifies no list behind it, so the list is a dialog: a fourth screen for
    /// something reached occasionally would cost more than it is worth.
    fn stash_dialogs(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;

        if let Some(Stashing {
            mut message,
            mut untracked,
            mut staged,
        }) = self.tab().stashing.clone()
        {
            let mut close = false;
            let modal = egui::Modal::new(egui::Id::new("stash-push")).show(ui.ctx(), |ui| {
                ui.set_width(380.0);
                ui.label(
                    RichText::new("Put the working tree aside")
                        .font(style::semibold(text::FS_15))
                        .color(p.fg_primary),
                );
                ui.add_space(space::SP_3);

                let field = ui.add(
                    egui::TextEdit::singleline(&mut message)
                        .desired_width(f32::INFINITY)
                        .font(style::ui(text::FS_13))
                        .hint_text("What is this, for later?"),
                );
                field.request_focus();
                let confirmed = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                ui.add_space(space::SP_3);
                ui.checkbox(
                    &mut staged,
                    RichText::new("Only what is staged").font(style::ui(text::FS_12)),
                )
                .on_hover_text("Leave unstaged edits and untracked files in the working tree");
                // git takes one or the other: what is staged is, by
                // definition, nothing untracked.
                ui.add_enabled(
                    !staged,
                    egui::Checkbox::new(
                        &mut untracked,
                        RichText::new("Take untracked files too").font(style::ui(text::FS_12)),
                    ),
                )
                .on_hover_text("Files git does not know about are left alone by default")
                .on_disabled_hover_text("Untracked files are never staged");
                ui.add_space(space::SP_5);

                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let go = widgets::button(
                            ui,
                            &p,
                            widgets::Variant::Primary,
                            widgets::Size::Medium,
                            Some(Icon::Stash),
                            "Stash",
                            true,
                        )
                        .clicked();
                        if go || confirmed {
                            let scope = if staged {
                                jg_git::StashScope::Staged
                            } else if untracked {
                                jg_git::StashScope::WithUntracked
                            } else {
                                jg_git::StashScope::Tracked
                            };
                            self.write(Write::StashPush {
                                message: message.trim().to_owned(),
                                scope,
                            });
                            close = true;
                        }
                        if widgets::button(
                            ui,
                            &p,
                            widgets::Variant::Secondary,
                            widgets::Size::Medium,
                            None,
                            "Cancel",
                            true,
                        )
                        .clicked()
                        {
                            close = true;
                        }
                    });
                });
            });

            if close || modal.should_close() {
                self.tab_mut().stashing = None;
            } else {
                self.tab_mut().stashing = Some(Stashing {
                    message,
                    untracked,
                    staged,
                });
            }
        }

        if !self.tab().showing_stashes {
            return;
        }
        let mut close = false;
        let mut act: Option<Write> = None;

        let modal = egui::Modal::new(egui::Id::new("stash-list")).show(ui.ctx(), |ui| {
            ui.set_width(520.0);
            ui.label(
                RichText::new("Stashes")
                    .font(style::semibold(text::FS_15))
                    .color(p.fg_primary),
            );
            ui.add_space(space::SP_3);

            if self.tab().stashes.is_empty() {
                ui.label(
                    RichText::new("Nothing is put away.")
                        .font(style::ui(text::FS_12))
                        .color(p.fg_muted),
                );
            }

            for stash in &self.tab().stashes {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("stash@{{{}}}", stash.index))
                            .font(style::mono(text::FS_11))
                            .color(p.fg_muted),
                    );
                    if let Some(branch) = &stash.branch {
                        ui.label(
                            RichText::new(branch)
                                .font(style::mono(text::FS_11))
                                .color(p.accent),
                        );
                    }
                    ui.label(
                        RichText::new(&stash.message)
                            .font(style::ui(text::FS_12))
                            .color(p.fg_primary),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let small = |ui: &mut egui::Ui, label: &str| {
                            ui.add_enabled(
                                !self.tab().busy,
                                egui::Button::new(
                                    RichText::new(label).font(style::ui(text::FS_11)),
                                ),
                            )
                        };
                        if small(ui, "Drop")
                            .on_hover_text("Throw this away. There is no undo.")
                            .clicked()
                        {
                            act = Some(Write::StashDrop { index: stash.index });
                        }
                        if small(ui, "Apply")
                            .on_hover_text("Put the work back and keep the stash")
                            .clicked()
                        {
                            act = Some(Write::StashApply {
                                index: stash.index,
                                pop: false,
                            });
                        }
                        if small(ui, "Pop")
                            .on_hover_text("Put the work back and forget the stash")
                            .clicked()
                        {
                            act = Some(Write::StashApply {
                                index: stash.index,
                                pop: true,
                            });
                        }
                    });
                });
                ui.add_space(space::SP_2);
            }

            ui.add_space(space::SP_3);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(
                        ui,
                        &p,
                        widgets::Variant::Secondary,
                        widgets::Size::Medium,
                        None,
                        "Close",
                        true,
                    )
                    .clicked()
                    {
                        close = true;
                    }
                });
            });
        });

        if let Some(write) = act {
            self.write(write);
            // Applying or dropping renumbers everything below it, so the list
            // on screen is out of date the moment it is acted on.
            close = true;
        }
        if close || modal.should_close() {
            self.tab_mut().showing_stashes = false;
        }
    }

    fn graph_view(&mut self, ui: &mut egui::Ui) {
        // Taken before the repository is borrowed. It is read once per frame
        // and cleared, and reading it later would mean holding a mutable
        // borrow of the tab across the whole of the painting below.
        self.restore_place();
        let scroll_to = self.tab_mut().scroll_to.take();
        let scroll_top = self.tab_mut().scroll_top.take();
        let row_menu = self.tab().row_menu;
        let menu_on_branch = row_menu.is_some_and(|id| self.on_head_line(id));
        let busy = self.tab().busy;
        let mut menu_open = None;
        let mut picked = None;

        // Bound once, and everything the painting below needs is read off it
        // here. The closure then captures these rather than `self`, which is
        // what lets the history be borrowed while a row is drawn.
        let tab = self.tab();
        let selected_row = tab.selected;
        let search = &tab.search;
        let searching = search.is_active();

        let Some(repo) = &tab.repo else {
            let empty = self.tab().no_repository.clone();
            ui.centered_and_justified(|ui| match empty {
                Some(at) => self.offer_to_init(ui, &at),
                None => {
                    ui.label(RichText::new("Open a repository to see its history.").weak());
                }
            });
            return;
        };
        if repo.commits.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Nothing committed yet.").weak());
            });
            return;
        }

        let p = self.palette;
        let m = self.metrics;
        let rows = repo.commits.len();
        let gutter = m.width(repo.layout.lane_count);
        let background = p.bg_surface;
        let mut clicked = None;
        let mut fill_from = None;
        let generation = repo.generation;
        let mut author_w = match tab.author_w {
            (seen, w) if seen == generation => w,
            _ => 0.0,
        };

        // Only the visible rows are laid out and painted. This is what keeps a
        // hundred-thousand-commit history scrolling at frame rate: the cost of
        // a frame is set by the height of the window, not the size of the repo.
        let mut area = egui::ScrollArea::vertical().auto_shrink([false; 2]);
        // A match stepped to is usually nowhere near the window; put it in the
        // middle rather than at an edge, so what surrounds it is readable too.
        if let Some(row) = scroll_to {
            area =
                area.vertical_scroll_offset((m.row_y(row) - ui.available_height() / 2.0).max(0.0));
        } else if let Some(row) = scroll_top {
            area = area
                .vertical_scroll_offset(row as f32 * (m.row_height + ui.spacing().item_spacing.y));
        }

        let mut top_row = None;
        area.show_rows(ui, m.row_height, rows, |ui, range| {
            top_row = Some(range.start);
            let full = ui.available_width();
            let (response, painter) = ui.allocate_painter(
                vec2(full, m.row_height * range.len() as f32),
                Sense::click(),
            );
            let top = response.rect.min;

            // Content space puts row 0 at the top of the whole list; the
            // painter starts at the first visible row, so shift by it.
            let origin = top.to_vec2() - vec2(0.0, m.row_y(range.start) - m.row_height / 2.0);

            let hover = response.hover_pos().map(|p| {
                let local = p.y - top.y;
                range.start + (local / m.row_height).floor().max(0.0) as usize
            });

            // A row's diagonals reach into the row above, so paint one row
            // beyond the window at each end to avoid lines being clipped
            // mid-curve at the edge of the view.
            let from = range.start.saturating_sub(1);
            let to = (range.end + 1).min(rows);

            let mut segments = Vec::new();
            for i in from..to {
                if let Some(row) = repo.layout.rows.get(i) {
                    graph::segments(i, row, &m, &mut segments);
                }
            }
            // The line under the pointer, where it is over the graph: the row
            // of the commit it belongs to and the colour it is drawn in.
            let track = response
                .hover_pos()
                .filter(|at| at.x < top.x + gutter)
                .and_then(|at| track_at(&repo.layout, &m, (at - origin).to_vec2()));

            // Hovering a row fades every branch line but the one it sits
            // on, so a single history can be followed down the page; hovering
            // a line, every line but that one.
            let focus = track.map(|(_, color)| color).or_else(|| {
                hover
                    .and_then(|i| repo.layout.rows.get(i))
                    .map(|row| row.color)
            });
            graph::paint(&painter, &segments, origin, &p, focus, &m);

            // Fixed column edges, so the eye can scan straight down them
            // rather than following a ragged right edge.
            // Right to left: age, author, hash, and the summary takes what
            // is left. Each boundary is derived from the one to its right so
            // the columns cannot drift into each other.
            // The author column is as wide as the names in it, within
            // bounds: a fixed 150 is mostly empty where everyone signs with
            // three letters, and that is room the summary needed.
            for i in range.clone() {
                if let Some(author) = repo.commits.get(i).and_then(Commit::author_name) {
                    let w = painter
                        .layout_no_wrap(
                            author.to_owned(),
                            style::ui(text::FS_12),
                            Color32::PLACEHOLDER,
                        )
                        .rect
                        .width();
                    author_w = author_w.max(w);
                }
            }
            let author_col =
                (AVATAR + space::SP_2 + author_w + space::SP_5).clamp(AUTHOR_MIN_W, AUTHOR_W);

            let right = top.x + full;
            let age_right = right - space::SP_5;
            let age_left = age_right - AGE_W;
            let author_left = age_left - author_col;
            let hash_left = author_left - HASH_W;
            let summary_end = hash_left - space::SP_5;
            // How far the ref chips may reach: into the summary column, but
            // never over the columns after it, and leaving the summary some
            // words of its own.
            let chips_end = summary_end - ((summary_end - (top.x + gutter)) * 0.4).min(CHIPS_LEAVE);

            let now = now();

            for i in range.clone() {
                let Some(row) = repo.layout.rows.get(i) else {
                    continue;
                };
                let Some(commit) = repo.commits.get(i) else {
                    continue;
                };
                let y = m.row_y(i) + origin.y;
                let selected = selected_row == Some(i);

                // A row the search does not match fades; it does not go
                // away. Filtering the list would mean laying the graph out
                // again over a subset, where a commit whose parent had
                // been filtered out comes back a root — and the picture is
                // the whole point of this list.
                let faded = searching && !search.is_hit(i);
                let fade = |c: Color32| if faded { c.gamma_multiply(FADED) } else { c };
                let rect = egui::Rect::from_min_size(
                    pos2(top.x, y - m.row_height / 2.0),
                    vec2(full, m.row_height),
                );

                // Selection is a jelly fill plus a rule inside the left
                // edge — never a border around the row, which would fight
                // the graph lines running through it.
                if selected {
                    painter.rect_filled(rect, radius::XS, p.bg_selected);
                    painter.rect_filled(
                        egui::Rect::from_min_size(rect.min, vec2(2.0, rect.height())),
                        0,
                        p.accent,
                    );
                } else if hover == Some(i) || row_menu == Some(commit.id) {
                    painter.rect_filled(rect, radius::XS, p.bg_hover);
                }

                let color = p.lanes.get(row.color);
                let is_head = repo.head.target == Some(commit.id);
                graph::paint_dot(
                    &painter,
                    pos2(m.lane_x(row.lane) + origin.x, y),
                    color,
                    background,
                    Node::of(is_head, commit.parents.len()),
                    &m,
                );

                let mut x = top.x + gutter;
                let refs: Vec<&RefEntry> = repo.refs_by_row.get(&i).into_iter().flatten().collect();
                for (n, entry) in refs.iter().enumerate() {
                    let is_head_ref = entry.kind == RefKind::LocalBranch
                        && repo.head.branch.as_deref() == Some(&entry.name);
                    let after = refs.len() - n - 1;
                    // Room for a `+N` after this one, where there will be more.
                    let room = chips_end - x - if after > 0 { MORE_W } else { 0.0 };
                    match badge(
                        pos2(x, y),
                        &entry.name,
                        entry.kind,
                        is_head_ref,
                        fade(ref_color(&p, entry.kind, is_head_ref)),
                        room,
                        ui,
                    ) {
                        Some(end) => x = end,
                        // Not even a shortened one fits: say how many there
                        // are instead, and name them under the pointer.
                        None => {
                            x = more(pos2(x, y), &refs[n..], fade(p.fg_muted), i, ui);
                            break;
                        }
                    }
                    if x > chips_end - CHIP_MIN_W && after > 0 {
                        x = more(pos2(x, y), &refs[n + 1..], fade(p.fg_muted), i, ui);
                        break;
                    }
                }

                let summary_left = x + space::SP_2;
                match commit.summary() {
                    Some(summary) => {
                        painter
                            .with_clip_rect(egui::Rect::from_min_max(
                                pos2(x, rect.min.y),
                                pos2(summary_end, rect.max.y),
                            ))
                            .text(
                                pos2(summary_left, y),
                                egui::Align2::LEFT_CENTER,
                                summary,
                                style::ui(text::FS_13),
                                fade(p.fg_primary),
                            );
                    }
                    // The graph is drawn from the walk, which carries no text;
                    // the words arrive a moment later. A bar rather than a blank
                    // says which of those two this is — an empty row reads as a
                    // commit with no message.
                    None => skeleton(
                        &painter,
                        pos2(summary_left, y),
                        (summary_end - summary_left).min(SKELETON_W),
                        p.fg_muted,
                    ),
                }

                painter.text(
                    pos2(hash_left, y),
                    egui::Align2::LEFT_CENTER,
                    short_hash(&commit.id),
                    style::mono(text::FS_11),
                    fade(p.fg_muted),
                );

                let name_left = author_left + AVATAR + space::SP_2;
                match commit.author_name() {
                    Some(author) => {
                        // The design system puts an avatar in front of the name:
                        // the same author is the same colour in every list,
                        // which is what makes a run of commits by one person
                        // readable at a glance.
                        widgets::avatar(
                            &painter,
                            pos2(author_left + AVATAR / 2.0, y),
                            AVATAR,
                            author,
                            fade(p.lanes.get(widgets::author_lane(author))),
                        );

                        // Clipped to its own column: author names are long and a
                        // spill would run straight into the age.
                        painter
                            .with_clip_rect(egui::Rect::from_min_max(
                                pos2(name_left, rect.min.y),
                                pos2(age_left - space::SP_4, rect.max.y),
                            ))
                            .text(
                                pos2(name_left, y),
                                egui::Align2::LEFT_CENTER,
                                author,
                                style::ui(text::FS_12),
                                fade(p.fg_secondary),
                            );
                    }
                    None => skeleton(
                        &painter,
                        pos2(name_left, y),
                        author_col - AVATAR - space::SP_4,
                        p.fg_muted,
                    ),
                }

                if let Some(time) = commit.time() {
                    painter.text(
                        pos2(age_right, y),
                        egui::Align2::RIGHT_CENTER,
                        format_age(time, now),
                        style::mono(text::FS_11),
                        fade(p.fg_muted),
                    );
                }
            }

            // The rows on screen are the ones worth having words for, so tell
            // the worker to read there next. Only when they actually lack them,
            // and only when the view has moved — otherwise this would send once
            // a frame at a history sitting perfectly still.
            let unread = range
                .clone()
                .any(|i| repo.commits.get(i).is_some_and(|c| c.details.is_none()));
            fill_from = unread.then_some(range.start);

            // Named under the pointer: far down a history the label that
            // said whose line this is has long scrolled away.
            if let Some((owner, color)) = track
                && let Some(line) = repo.owners.name(owner, &repo.commits)
            {
                response.clone().on_hover_ui_at_pointer(|ui| {
                    track_tip(ui, &p, &line, p.lanes.get(color));
                });
            }

            if response.clicked()
                && let Some(row) = hover
                && row < rows
            {
                clicked = Some(row);
            }

            // Which commit is taken on the click that opens the menu, and
            // kept: by the next frame the pointer has left the row for it.
            let target = if response.secondary_clicked() {
                hover.and_then(|i| repo.commits.get(i)).map(|c| c.id)
            } else {
                row_menu
            };
            let shown = response.context_menu(|ui| {
                if let Some(id) = target
                    && let Some(action) = commit_menu(ui, busy, menu_on_branch)
                {
                    picked = Some((id, action));
                    ui.close();
                }
            });
            menu_open = shown.and(target);
        });

        self.tab_mut().row_menu = menu_open;
        if let Some((id, action)) = picked {
            self.commit_action(id, action);
        }

        self.tab_mut().author_w = (generation, author_w);
        let top = top_row.and_then(|row| self.tab().repo.as_ref()?.commits.get(row).map(|c| c.id));
        self.tab_mut().top = top;

        if fill_from != self.tab().filling_from {
            self.tab_mut().filling_from = fill_from;
            if let Some(from) = fill_from {
                self.tab().worker.send(Request::Fill { from });
            }
        }

        if let Some(row) = clicked {
            self.select(row);
        }
    }

    fn detail_pane(&mut self, ui: &mut egui::Ui) {
        let tab = self.tab();
        let Some(repo) = &tab.repo else { return };
        // A stash is a commit on top of the one it was made on, so below its
        // header it is shown exactly as a commit is.
        let stash = self.shown_stash();
        let commit = match &stash {
            Some(_) => None,
            None => match tab.selected.and_then(|i| repo.commits.get(i)).cloned() {
                Some(commit) => Some(commit),
                None => return,
            },
        };

        let p = self.palette;

        if let Some(stash) = &stash {
            widgets::padded(ui, |ui| self.stash_header(ui, stash));
        }
        if let Some(commit) = commit {
            // Everything above the rule is prose — a title, a line of facts, a row
            // of buttons and a message — so it takes the design system's body
            // inset. Only the file list and the diff below it run to the panel's
            // edges, which is the rule `widgets::padded` is written down against.
            widgets::padded(ui, |ui| {
                ui.label(
                    RichText::new(commit.summary().unwrap_or("reading…"))
                        .font(style::semibold(text::FS_15))
                        .color(if commit.details.is_some() {
                            p.fg_primary
                        } else {
                            p.fg_muted
                        }),
                );
                ui.add_space(space::SP_1);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(short_hash(&commit.id))
                            .font(style::mono(text::FS_12))
                            .color(p.accent),
                    );
                    // The hash above is always there; the rest of the line is not, and
                    // an empty `name <>` reads as a commit with a broken author rather
                    // than as one still being read.
                    if let Some(details) = &commit.details {
                        ui.label(
                            RichText::new(format!(
                                "{} <{}>",
                                details.author_name, details.author_email
                            ))
                            .font(style::ui(text::FS_12))
                            .color(p.fg_secondary),
                        );
                        ui.label(
                            RichText::new(format_date(details.time))
                                .font(style::mono(text::FS_11))
                                .color(p.fg_muted),
                        );
                    }
                });
                ui.add_space(space::SP_3);
                self.commit_actions(ui, commit.id);

                if !commit.body().unwrap_or_default().is_empty() {
                    ui.add_space(space::SP_3);
                    // Capped and scrolled: a long message would otherwise push the diff
                    // down to a couple of visible lines, and the diff is what the pane
                    // is for.
                    egui::ScrollArea::vertical()
                        .id_salt("body")
                        .max_height(90.0)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(commit.body().unwrap_or_default())
                                    .font(style::ui(text::FS_12))
                                    .color(p.fg_secondary),
                            );
                        });
                }
            });
        }
        ui.separator();

        let Some(changes) = self.tab().detail.changes.clone() else {
            diff::spinner(ui, &p, "reading changes…");
            return;
        };
        if changes.is_empty() {
            diff::note(ui, &p, "No file changes.");
            return;
        }

        let mut pick = None;
        // Written once and placed twice — beside the diff or over it — because
        // the two placements differ only in the room the list is given.
        let list = |ui: &mut egui::Ui, size: egui::Vec2| -> Option<String> {
            let mut pick = None;
            egui::ScrollArea::vertical()
                .id_salt("files")
                .max_width(size.x)
                .max_height(size.y)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_width(FILE_LIST_W.min(size.x));
                    // The enclosing `horizontal_top` would otherwise make the
                    // file rows flow sideways off the edge of the pane.
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        for change in &changes {
                            let (mark, color) = match &change.kind {
                                ChangeKind::Added => ("+", p.success),
                                ChangeKind::Deleted => ("-", p.danger),
                                ChangeKind::Modified => ("~", p.info),
                                ChangeKind::Renamed { .. } => (">", p.warning),
                            };
                            let selected = self.tab().detail.file.as_deref() == Some(&change.path);

                            // Painted rather than laid out, for the same reason
                            // the Changes screen paints its rows: a path has to
                            // run off the *left* so the file name survives, and
                            // a laid-out label truncates the other end.
                            let width = ui.available_width();
                            let (rect, response) =
                                ui.allocate_exact_size(vec2(width, FILE_ROW_H), Sense::click());
                            let painter = ui.painter_at(rect);
                            if selected {
                                painter.rect_filled(rect, radius::XS, p.bg_selected);
                            } else if response.hovered() {
                                painter.rect_filled(rect, radius::XS, p.bg_hover);
                            }

                            let font = style::mono(text::FS_11);
                            let x = rect.min.x + space::SP_3;
                            painter.text(
                                pos2(x, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                mark,
                                font.clone(),
                                color,
                            );

                            let counted = diff::counts(
                                &painter,
                                &p,
                                pos2(rect.max.x - space::SP_3, rect.center().y),
                                change.lines,
                            );

                            // Past the mark, which is one monospace character.
                            let start = x + space::SP_4 + space::SP_3;
                            let end = rect.max.x - space::SP_3 - counted;
                            let (dir, name) = commit::split_path(&change.path);
                            let dir_galley =
                                painter.layout_no_wrap(dir.to_owned(), font.clone(), p.fg_muted);
                            let name_galley = painter.layout_no_wrap(name.to_owned(), font, color);
                            let full = dir_galley.size().x + name_galley.size().x;
                            let text_x = if full > end - start {
                                end - full
                            } else {
                                start
                            };
                            let y = rect.center().y - dir_galley.size().y / 2.0;
                            let clip = painter.with_clip_rect(egui::Rect::from_min_max(
                                pos2(start, rect.min.y),
                                pos2(end, rect.max.y),
                            ));
                            clip.galley(pos2(text_x, y), dir_galley, p.fg_muted);
                            clip.galley(
                                pos2(text_x + full - name_galley.size().x, y),
                                name_galley,
                                color,
                            );

                            let response = match &change.kind {
                                ChangeKind::Renamed { from } => response
                                    .on_hover_text(format!("{}\nrenamed from {from}", change.path)),
                                _ => response.on_hover_text(&change.path),
                            };
                            if response.clicked() {
                                pick = Some(change.path.clone());
                            }
                        }
                    });
                });
            pick
        };
        let wrap = self.settings.diff_wrap;
        let mut wrapped = false;
        let mut diff = |ui: &mut egui::Ui| match &self.tab().detail.diff {
            // A column of its own, because this is called inside a horizontal
            // row when the file list stands beside it — where the toggle and
            // the code would otherwise be laid out side by side.
            Some(d) => {
                ui.vertical(|ui| {
                    // The detail has no panel header of its own to put the toggle
                    // in, so it gets a slim row above the code. Its height is
                    // given, not left to the layout: a right-to-left layout with
                    // none takes every pixel below it, and the diff got nothing.
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), WRAP_ROW_H),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.add_space(space::SP_3);
                            wrapped = diff::wrap_toggle(ui, &p, wrap);
                        },
                    );
                    diff::view(ui, &p, "commit-diff", d, wrap);
                })
                .inner
            }
            None => diff::spinner(ui, &p, "reading diff…"),
        };

        if beside(ui.available_width()) {
            ui.horizontal_top(|ui| {
                pick = list(ui, vec2(FILE_LIST_MAX_W, f32::INFINITY));
                ui.separator();
                diff(ui);
            });
        } else {
            // A third of the pane, within reason: enough rows to be a list,
            // never so many that the diff under it is a slot.
            let height = (ui.available_height() / 3.0).clamp(80.0, 200.0);
            pick = list(ui, vec2(ui.available_width(), height));
            ui.separator();
            diff(ui);
        }

        if wrapped {
            self.toggle_wrap();
        }
        if let Some(path) = pick {
            self.select_file(path);
        }
    }
}

/// Fixed widths for the right-hand columns of the commit list. The design
/// system asks for fixed columns so the eye can scan down them; a ragged edge
/// is what makes a dense list tiring to read.
const HASH_W: f32 = 62.0;
/// The most the author column takes; it is sized to the names in it below
/// that.
const AUTHOR_W: f32 = 150.0;
/// The least it takes: room for the avatar and a few letters, and for the
/// skeleton bar while names are still arriving.
const AUTHOR_MIN_W: f32 = 72.0;
/// How much of the summary column the ref chips leave to the summary, at most.
const CHIPS_LEAVE: f32 = 160.0;
/// The narrowest a shortened chip is worth drawing: its glyph and an ellipsis.
const CHIP_MIN_W: f32 = 44.0;
/// Room for a `+N` after the chips that fit.
const MORE_W: f32 = 30.0;
const AGE_W: f32 = 44.0;

/// The commit detail, at the width `HistoryScreen.jsx` gives it.
const DETAIL_W: f32 = 380.0;

/// The row above the commit detail's diff that holds its Wrap toggle.
const WRAP_ROW_H: f32 = 28.0;

/// How wide the file list is allowed to get when it stands beside the diff.
const FILE_LIST_MAX_W: f32 = 280.0;

/// Whether the commit detail puts its file list beside the diff, or above it.
///
/// The list asks for 260 and a diff needs its gutter, its padding and room for
/// a line of code — call it 400. Side by side under the two together, the diff
/// is left showing line numbers, a stripe and about one character: which is
/// what the pane docked at the right did at its own default width of 380.
/// Stacked, the diff gets the whole width of the pane, and the list is a few
/// rows over it.
fn beside(width: f32) -> bool {
    width >= FILE_LIST_MAX_W + 400.0
}

/// The avatar in front of an author's name, at the design system's size.
const AVATAR: f32 = 16.0;

/// The bar standing in for a summary that has not been read yet, and how solid
/// it is. Wide enough to read as a line of text withheld, faint enough that a
/// screenful of them is not a wall of stripes — this is on screen for a few
/// hundred milliseconds and only ever on a repository large enough that the
/// alternative was waiting a second for the window.
const SKELETON_W: f32 = 220.0;
const SKELETON_ALPHA: f32 = 0.18;

/// A bar where a word has not arrived yet, centred on `at`.
fn skeleton(painter: &egui::Painter, at: egui::Pos2, width: f32, color: Color32) {
    const H: f32 = 8.0;

    painter.rect_filled(
        egui::Rect::from_min_size(pos2(at.x, at.y - H / 2.0), vec2(width.max(0.0), H)),
        radius::XS,
        color.gamma_multiply(SKELETON_ALPHA),
    );
}

/// The search box, at the width the design system's `HistoryScreen` gives it.
const SEARCH_W: f32 = 230.0;

/// The command palette's box, and how much of its list is on screen before it
/// scrolls. Wide enough for a branch name and its group side by side; tall
/// enough that the list reads as a list rather than as three suggestions.
const PALETTE_W: f32 = 520.0;
const PALETTE_H: f32 = 320.0;

/// How far a row that a search does not match is taken down. Enough that the
/// matches stand out at a glance, not so far that the history around them
/// stops being readable — the rows in between are the context a match is read
/// in, which is the reason for leaving them there at all.
const FADED: f32 = 0.35;

/// The space the design system leaves around its panels: 8px of it, so a panel
/// reads as a card on the application background rather than as the window.
/// One row of the command palette: the label, its group, and the shortcut that
/// does the same thing. Returns `true` when it was run.
fn palette_row(ui: &mut egui::Ui, p: &Palette, command: &Command, current: bool) -> bool {
    const ROW_H: f32 = 30.0;

    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), egui::Sense::click());

    // The keyboard's row is filled and the pointer's is not, so moving the
    // mouse across the list does not make it unclear which Enter would run.
    if current {
        ui.painter().rect_filled(rect, radius::XS, p.bg_selected);
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.min, vec2(2.0, rect.height())),
            0,
            p.accent,
        );
    } else if response.hovered() {
        ui.painter().rect_filled(rect, radius::XS, p.bg_hover);
    }

    let painter = ui.painter();
    let middle = rect.center().y;
    let end = painter
        .text(
            pos2(rect.min.x + space::SP_4, middle),
            egui::Align2::LEFT_CENTER,
            &command.label,
            style::ui(text::FS_13),
            if current {
                p.fg_primary
            } else {
                p.fg_secondary
            },
        )
        .right();
    painter.text(
        pos2(end + space::SP_4, middle),
        egui::Align2::LEFT_CENTER,
        command.group,
        style::ui(text::FS_11),
        p.fg_muted,
    );
    if let Some(shortcut) = command.shortcut {
        painter.text(
            pos2(rect.max.x - space::SP_4, middle),
            egui::Align2::RIGHT_CENTER,
            shortcut,
            style::mono(text::FS_11),
            p.fg_muted,
        );
    }

    response.clicked()
}

fn gutter(p: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.bg_app)
        .inner_margin(egui::Margin::same(space::SP_3 as i8))
}

/// Abbreviated object id, at git's default length.
fn short_hash(id: &ObjectId) -> String {
    id.to_string()[..7].to_owned()
}

/// Colour for a ref, taken from the lane ramp rather than the semantic one.
///
/// The design system is explicit about this: a red semantic colour on a branch
/// name would make an ordinary ref read as an error. Each kind gets a fixed
/// lane hue so the three stay tellable apart at a glance.
fn ref_color(p: &Palette, kind: RefKind, is_head: bool) -> Color32 {
    match kind {
        // The checked-out branch takes the brand hue; other locals are dimmed
        // from it so the current one stands out in a long list.
        RefKind::LocalBranch if is_head => p.lanes.get(0),
        RefKind::LocalBranch => p.lanes.get(0).gamma_multiply(0.75),
        RefKind::RemoteBranch => p.lanes.get(4),
        RefKind::Tag => p.lanes.get(7),
    }
}

/// The stash dialog's state.
#[derive(Clone, Debug, Default)]
struct Stashing {
    /// What is being typed, to know the stash by later.
    message: String,
    /// Take the files git does not know about too.
    untracked: bool,
    /// Take only what is staged.
    staged: bool,
}

/// The new-branch dialog's state.
#[derive(Clone, Debug)]
struct NamingBranch {
    /// What is being typed.
    name: String,
    /// Where the branch starts, as git takes it: a commit id or a ref name.
    /// `None` is HEAD.
    start: Option<String>,
    /// What the dialog calls that: a short hash, or the branch's name.
    from: String,
}

/// What can be done to a commit: the detail pane's buttons, and the menu on
/// a history row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommitAction {
    Checkout,
    Revert,
    CherryPick,
    Branch,
    Reword,
    Tag,
    Reset,
    Rebase,
    CopyHash,
}

impl CommitAction {
    /// As the design system's `HistoryScreen` lays them out: the three that
    /// write, then the ones that ask first, and **Copy hash** on its own.
    ///
    /// Revert and cherry-pick are not asked about. Both only ever *add* a
    /// commit, so the way out of a mistaken one is another click; reset and
    /// tag are the ones that need a word first, and they have a dialog.
    const ALL: [CommitAction; 9] = [
        CommitAction::Checkout,
        CommitAction::Revert,
        CommitAction::CherryPick,
        CommitAction::Branch,
        CommitAction::Reword,
        CommitAction::Tag,
        CommitAction::Reset,
        CommitAction::Rebase,
        CommitAction::CopyHash,
    ];

    fn label(self) -> &'static str {
        match self {
            CommitAction::Checkout => "Check out",
            CommitAction::Revert => "Revert",
            CommitAction::CherryPick => "Cherry-pick",
            CommitAction::Branch => "New branch…",
            CommitAction::Reword => "Edit message…",
            CommitAction::Tag => "Tag…",
            CommitAction::Reset => "Reset…",
            CommitAction::Rebase => "Rebase onto…",
            CommitAction::CopyHash => "Copy hash",
        }
    }

    /// What it does, for its tooltip. `on_branch` is whether the commit is on
    /// the checked-out branch, the only place a message can be edited.
    fn hint(self, on_branch: bool) -> &'static str {
        match self {
            CommitAction::Checkout => {
                "Check this commit out. HEAD detaches, so anything committed \
                 afterwards sits on no branch until one is made for it."
            }
            CommitAction::Revert => "Undo this commit with a new one, leaving it in the history",
            CommitAction::CherryPick => {
                "Apply what this commit changed on top of the current branch"
            }
            CommitAction::Branch => "Start a branch at this commit",
            CommitAction::Reword if on_branch => "Give this commit a new message",
            CommitAction::Reword => {
                "Only a commit on the checked-out branch can be given a new message"
            }
            CommitAction::Tag => "Give this commit a name",
            CommitAction::Reset => "Move the current branch back to this commit",
            CommitAction::Rebase => "Replay the current branch's own commits on top of this one",
            CommitAction::CopyHash => "Copy the whole hash",
        }
    }

    /// Whether it can be done now. Copying is not a write, so a write under
    /// way does not hold it up.
    fn enabled(self, ready: bool, on_branch: bool) -> bool {
        match self {
            CommitAction::CopyHash => true,
            CommitAction::Reword => ready && on_branch,
            _ => ready,
        }
    }
}

/// The menu on a history row: what the detail pane's buttons offer, without
/// having to open the commit first.
fn commit_menu(ui: &mut egui::Ui, busy: bool, on_branch: bool) -> Option<CommitAction> {
    let mut picked = None;
    for action in CommitAction::ALL {
        if action == CommitAction::CopyHash {
            ui.separator();
        }
        if ui
            .add_enabled(
                action.enabled(!busy, on_branch),
                egui::Button::new(action.label()),
            )
            .on_hover_text(action.hint(on_branch))
            .on_disabled_hover_text(action.hint(on_branch))
            .clicked()
        {
            picked = Some(action);
        }
    }
    picked
}

/// One stash in the sidebar: its message, cut to the row, and how long ago.
fn stash_row(
    ui: &mut egui::Ui,
    p: &Palette,
    stash: &jg_git::Stash,
    selected: bool,
    now: i64,
) -> egui::Response {
    const H: f32 = 24.0;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, radius::XS, p.bg_selected);
        painter.rect_filled(
            egui::Rect::from_min_size(rect.min, vec2(2.0, rect.height())),
            0,
            p.accent,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, radius::XS, p.bg_hover);
    }

    let glyph = icons::size::ROW;
    let x = rect.min.x + space::SP_4;
    icons::image(Icon::Stash, glyph, p.fg_muted).paint_at(
        ui,
        egui::Rect::from_center_size(pos2(x + glyph / 2.0, rect.center().y), vec2(glyph, glyph)),
    );

    let age = painter.text(
        pos2(rect.max.x - space::SP_3, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        format_age(stash.time, now),
        style::mono(text::FS_11),
        p.fg_muted,
    );
    let start = x + glyph + space::SP_3;
    let mut job = egui::text::LayoutJob::single_section(
        stash.message.clone(),
        egui::TextFormat {
            font_id: style::ui(text::FS_12),
            color: if selected {
                p.fg_primary
            } else {
                p.fg_secondary
            },
            ..Default::default()
        },
    );
    job.wrap =
        egui::text::TextWrapping::truncate_at_width((age.min.x - space::SP_3 - start).max(0.0));
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(start, rect.center().y - galley.size().y / 2.0),
        galley,
        p.fg_secondary,
    );
    response
}

/// A stash's whole name, for its tooltip: the row cuts the message short.
fn stash_title(stash: &jg_git::Stash) -> String {
    let mut out = format!("stash@{{{}}}  {}", stash.index, stash.message);
    if let Some(branch) = &stash.branch {
        out.push_str(&format!("\non {branch}"));
    }
    out
}

/// What can be done to a stash from its row, without opening it.
fn stash_menu(ui: &mut egui::Ui, stash: &jg_git::Stash, busy: bool) -> Option<Write> {
    let mut item = |label: &str| ui.add_enabled(!busy, egui::Button::new(label)).clicked();
    if item("Pop") {
        return Some(Write::StashApply {
            index: stash.index,
            pop: true,
        });
    }
    if item("Apply") {
        return Some(Write::StashApply {
            index: stash.index,
            pop: false,
        });
    }
    if item("Drop") {
        return Some(Write::StashDrop { index: stash.index });
    }
    None
}

/// The line at `at`, in content space, as [`jg_graph::Layout::line_at`] has
/// it: on a dot, the dot's own commit; between two rows, whatever runs down
/// that lane.
fn track_at(layout: &jg_graph::Layout, m: &Metrics, at: egui::Vec2) -> Option<(usize, u16)> {
    let lane = ((at.x - m.margin) / m.lane_width).floor();
    if lane < 0.0 || at.y < 0.0 || lane >= f32::from(layout.lane_count) {
        return None;
    }
    let lane = lane as u16;
    let row = (at.y / m.row_height).floor() as usize;
    let centre = m.row_y(row);
    let dot = layout.rows.get(row)?;
    if dot.lane == lane && (at.y - centre).abs() <= m.head_radius {
        return Some((row, dot.color));
    }
    let band = if at.y >= centre {
        row
    } else {
        row.checked_sub(1)?
    };
    layout.line_at(band, lane)
}

/// What a track is: its branch, as a chip would name it, and for a branch
/// that is gone, where it went.
fn track_tip(ui: &mut egui::Ui, p: &Palette, line: &owners::LineName, color: Color32) {
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 4.0, color);
        ui.label(
            RichText::new(line.name.as_deref().unwrap_or("unnamed branch"))
                .font(style::mono(text::FS_12))
                .color(if line.name.is_some() {
                    p.fg_primary
                } else {
                    p.fg_muted
                }),
        );
    });
    let kind = match line.kind {
        Some(RefKind::LocalBranch) => Some("local branch".to_owned()),
        Some(RefKind::RemoteBranch) => Some("remote branch".to_owned()),
        Some(RefKind::Tag) => Some("tag".to_owned()),
        None => line
            .merged_into
            .as_ref()
            .map(|into| format!("merged into {into}")),
    };
    if let Some(kind) = kind {
        ui.label(
            RichText::new(kind)
                .font(style::ui(text::FS_11))
                .color(p.fg_muted),
        );
    }
}

/// Paint a ref chip at `at`, no wider than `room`, and say where it ends.
///
/// A name too long for the room is cut short with an ellipsis rather than run
/// over the columns after it. `None` where not even a shortened chip fits,
/// which the caller answers with a count instead.
fn badge(
    at: egui::Pos2,
    text: &str,
    kind: RefKind,
    is_head: bool,
    color: Color32,
    room: f32,
    ui: &egui::Ui,
) -> Option<f32> {
    const H: f32 = 18.0;
    const GAP: f32 = 5.0;

    if room < CHIP_MIN_W {
        return None;
    }
    let painter = ui.painter();
    // The design system's `RefLabel`: a glyph, the name, and `HEAD` after it
    // where that is what this is. A branch and a tag are told apart by their
    // icon as much as by their colour, which is the point of having one.
    let suffix =
        is_head.then(|| painter.layout_no_wrap("HEAD".to_owned(), style::mono_bold(9.0), color));
    let suffix_w = suffix
        .as_ref()
        .map(|g| g.rect.width() + GAP)
        .unwrap_or_default();

    let chrome = 5.0 + icons::size::REF + GAP + suffix_w + 7.0;
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat {
            font_id: style::mono(text::FS_11),
            color,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((room - chrome).max(0.0));
    let galley = painter.layout_job(job);

    let w = chrome + galley.rect.width();
    let rect = egui::Rect::from_center_size(at + vec2(w / 2.0, 0.0), vec2(w, H));

    painter.rect(
        rect,
        radius::SM,
        color.gamma_multiply(0.14),
        egui::Stroke::new(1.0, color.gamma_multiply(0.34)),
        egui::StrokeKind::Inside,
    );

    let glyph = if kind == RefKind::Tag {
        Icon::Tag
    } else {
        Icon::Branch
    };
    let mut x = rect.min.x + 5.0;
    icons::image(glyph, icons::size::REF, color).paint_at(
        ui,
        egui::Rect::from_center_size(
            pos2(x + icons::size::REF / 2.0, rect.center().y),
            vec2(icons::size::REF, icons::size::REF),
        ),
    );
    x += icons::size::REF + GAP;

    let painter = ui.painter();
    painter.galley(
        pos2(x, rect.center().y - galley.rect.height() / 2.0),
        galley,
        color,
    );
    if let Some(suffix) = suffix {
        painter.galley(
            pos2(
                rect.max.x - 7.0 - suffix.rect.width(),
                rect.center().y - suffix.rect.height() / 2.0,
            ),
            suffix,
            color.gamma_multiply(0.8),
        );
    }

    Some(rect.max.x + 4.0)
}

/// `+N` for the refs on row `row` that did not fit, naming them under the
/// pointer. Returns where it ends.
fn more(at: egui::Pos2, refs: &[&RefEntry], color: Color32, row: usize, ui: &egui::Ui) -> f32 {
    const H: f32 = 18.0;
    let painter = ui.painter();
    let galley =
        painter.layout_no_wrap(format!("+{}", refs.len()), style::mono(text::FS_11), color);
    let w = galley.rect.width() + 10.0;
    let rect = egui::Rect::from_center_size(at + vec2(w / 2.0, 0.0), vec2(w, H));
    painter.rect(
        rect,
        radius::SM,
        color.gamma_multiply(0.14),
        egui::Stroke::new(1.0, color.gamma_multiply(0.34)),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        pos2(
            rect.min.x + 5.0,
            rect.center().y - galley.rect.height() / 2.0,
        ),
        galley,
        color,
    );
    // Hover only, so a click still lands on the row under it.
    let names: Vec<&str> = refs.iter().map(|r| r.name.as_str()).collect();
    ui.interact(rect, egui::Id::new(("more-refs", row)), Sense::hover())
        .on_hover_text(names.join("\n"));
    rect.max.x + 4.0
}

/// `YYYY-MM-DD HH:MM`, in UTC.
///
/// Written out rather than pulled in from a date library: this is the only
/// formatting the app does, and the civil-from-days conversion is small enough
/// to be worth a dependency less.
fn format_date(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);

    // Howard Hinnant's civil_from_days, with the era shifted to start in March
    // so that a leap day lands at the end of a year rather than the middle.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);

    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        time / 3600,
        (time % 3600) / 60
    )
}

/// Age of a commit, in the compact form the commit list uses: `2h`, `3d`, `5mo`.
///
/// The list shows this instead of a timestamp because the useful question while
/// scanning history is "how long ago", not "on what date" — the detail pane has
/// the exact time for when that is the question.
fn format_age(seconds: i64, now: i64) -> String {
    let age = now.saturating_sub(seconds);
    if age < 0 {
        // Clock skew, or a commit dated in the future. Better to admit it than
        // to render a negative age.
        return "—".into();
    }

    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    // Averaged, because the column only needs to be right to a unit.
    const MONTH: i64 = 30 * DAY;
    const YEAR: i64 = 365 * DAY;

    match age {
        a if a < MINUTE => "now".into(),
        a if a < HOUR => format!("{}m", a / MINUTE),
        a if a < DAY => format!("{}h", a / HOUR),
        a if a < MONTH => format!("{}d", a / DAY),
        a if a < YEAR => format!("{}mo", a / MONTH),
        a => format!("{}y", a / YEAR),
    }
}

/// Seconds since the Unix epoch, or 0 if the clock is before it.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Whether a tab has nothing in it, and the welcome is what to show.
///
/// The view is half the rule rather than an afterthought — see the test. A tab
/// that is part-way through opening something has a path already, so this is
/// false while it loads and the History screen shows its spinner rather than a
/// welcome that flashes away again.
fn welcoming(view: View, open: bool) -> bool {
    view == View::History && !open
}

#[cfg(test)]
mod tests {
    use super::{
        DETAIL_W, Diverged, View, acting_on, beside, follow, format_age, format_date, reselect,
        welcoming,
    };
    use jg_git::{Commit, ObjectId};

    /// The commit detail's file list stands beside its diff only where both
    /// fit. At the pane's own default width it does not: the list takes 260 of
    /// 380 and the diff is left showing line numbers, a stripe and about one
    /// character of code.
    #[test]
    fn the_detail_pane_puts_its_list_over_the_diff_when_there_is_no_room_beside_it() {
        assert!(!beside(DETAIL_W));
        assert!(!beside(600.0));
    }

    /// Docked along the bottom it is as wide as the window, and then side by
    /// side is the better shape — the pane is short, and stacking would leave
    /// the diff a couple of lines tall.
    #[test]
    fn a_pane_across_the_window_keeps_its_list_beside_the_diff() {
        assert!(beside(1200.0));
    }

    #[test]
    fn a_tab_with_nothing_in_it_gets_the_welcome() {
        assert!(welcoming(View::History, false));
    }

    #[test]
    fn a_repository_that_is_open_gets_its_history() {
        assert!(!welcoming(View::History, true));
    }

    /// The Welcome screen's own Clone button moves an empty tab to the Clone
    /// screen. A rule that only asked "is anything open" would paint the
    /// welcome straight back over it, and the button would do nothing at all.
    #[test]
    fn the_welcome_does_not_paint_over_the_screen_its_own_button_opened() {
        assert!(!welcoming(View::Clone, false));
        assert!(!welcoming(View::Settings, false));
    }

    /// The names a repository with somewhere to push has.
    fn remotes() -> Vec<String> {
        ["origin", "fork"].iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn nothing_is_acted_on_without_a_remote() {
        assert_eq!(acting_on(&[], None, None), None);
        assert_eq!(acting_on(&[], Some("origin"), Some("fork")), None);
    }

    #[test]
    fn the_default_is_used_until_the_user_picks() {
        assert_eq!(acting_on(&remotes(), Some("fork"), None), Some("fork"));
    }

    #[test]
    fn a_choice_beats_the_default() {
        assert_eq!(
            acting_on(&remotes(), Some("origin"), Some("fork")),
            Some("fork")
        );
    }

    #[test]
    fn a_remote_that_has_gone_falls_back_rather_than_acting_on_a_name_that_is_not_there() {
        // Opening another repository leaves the old choice behind, and a
        // remote can be dropped in a terminal while the window is open.
        assert_eq!(
            acting_on(&remotes(), Some("origin"), Some("elsewhere")),
            Some("origin")
        );
        assert_eq!(
            acting_on(&remotes(), Some("elsewhere"), Some("gone")),
            Some("origin"),
            "with neither name still configured, the first remote is all that is left"
        );
    }

    #[test]
    fn conflicts_appearing_opens_the_screen_whatever_was_on_it() {
        for from in [View::History, View::Changes] {
            assert_eq!(follow(from, true, false, true), Some(View::Conflicts));
        }
    }

    #[test]
    fn conflicts_that_are_merely_still_there_leave_the_view_alone() {
        // Someone who clicked back to the history mid-conflict meant to.
        assert_eq!(follow(View::History, true, true, true), None);
        assert_eq!(follow(View::Conflicts, true, true, true), None);
    }

    #[test]
    fn the_screen_closes_once_the_operation_is_over() {
        assert_eq!(
            follow(View::Conflicts, false, true, false),
            Some(View::History)
        );
    }

    #[test]
    fn a_resolved_but_unfinished_operation_stays_on_the_screen() {
        // Every conflict answered, nothing continued yet: the Continue button
        // is on the screen this would have closed.
        assert_eq!(follow(View::Conflicts, false, true, true), None);
    }

    fn diverged(ahead: usize, behind: usize) -> Diverged {
        Diverged {
            remote: "origin".into(),
            branch: "main".into(),
            onto: super::ObjectId::from_bytes_or_panic(&[1; 20]),
            ahead,
            behind,
        }
    }

    #[test]
    fn a_divergence_is_described_in_commits_not_bare_numbers() {
        assert_eq!(
            diverged(1, 1).summary(),
            "main has 1 commit that origin/main does not, and is missing 1 commit from it."
        );
        assert_eq!(
            diverged(2, 3).summary(),
            "main has 2 commits that origin/main does not, and is missing 3 commits from it."
        );
    }

    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;

    #[test]
    fn ages_read_in_the_largest_useful_unit() {
        let now = 1_000_000_000;

        assert_eq!(format_age(now, now), "now");
        assert_eq!(format_age(now - 30, now), "now");
        assert_eq!(format_age(now - 5 * MINUTE, now), "5m");
        assert_eq!(format_age(now - 2 * HOUR, now), "2h");
        assert_eq!(format_age(now - 3 * DAY, now), "3d");
        assert_eq!(format_age(now - 60 * DAY, now), "2mo");
        assert_eq!(format_age(now - 800 * DAY, now), "2y");
    }

    /// Each unit must hand over to the next exactly at its boundary, or an
    /// age like 59 minutes renders as "0h".
    #[test]
    fn units_change_over_cleanly() {
        let now = 1_000_000_000;

        assert_eq!(format_age(now - (MINUTE - 1), now), "now");
        assert_eq!(format_age(now - MINUTE, now), "1m");
        assert_eq!(format_age(now - (HOUR - 1), now), "59m");
        assert_eq!(format_age(now - HOUR, now), "1h");
        assert_eq!(format_age(now - (DAY - 1), now), "23h");
        assert_eq!(format_age(now - DAY, now), "1d");
    }

    /// Clock skew across machines routinely produces commits dated in the
    /// future. That must not render as a negative age.
    #[test]
    fn a_commit_from_the_future_does_not_render_nonsense() {
        let now = 1_000_000_000;
        let age = format_age(now + DAY, now);

        assert!(!age.contains('-'), "got {age:?}");
    }

    #[test]
    fn dates_are_formatted_in_utc() {
        assert_eq!(format_date(0), "1970-01-01 00:00");
        assert_eq!(format_date(1_767_225_600), "2026-01-01 00:00");
    }

    #[test]
    fn leap_days_are_handled() {
        // 2024-02-29T12:34:00Z
        assert_eq!(format_date(1_709_210_040), "2024-02-29 12:34");
    }

    #[test]
    fn the_end_of_a_year_does_not_roll_over_early() {
        // 2025-12-31T23:59:00Z
        assert_eq!(format_date(1_767_225_540), "2025-12-31 23:59");
    }

    /// git allows commit times before the epoch; they must not panic or produce
    /// nonsense, because a single bad commit would poison the whole list.
    #[test]
    fn dates_before_the_epoch_still_format() {
        assert_eq!(format_date(-86_400), "1969-12-31 00:00");
    }

    /// A commit with just what `reselect` reads.
    fn stub(byte: u8) -> Commit {
        Commit {
            id: ObjectId::from_bytes_or_panic(&[byte; 20]),
            parents: Vec::new(),
            details: None,
        }
    }

    /// The row number is meaningless across a read: a commit made in the
    /// meantime shifts everything below it down.
    #[test]
    fn a_selected_commit_is_found_again_at_its_new_row() {
        let before = stub(2);
        let after = vec![stub(9), stub(1), before.clone()];

        assert_eq!(reselect(Some(before.id), &after), Some(2));
    }

    #[test]
    fn a_commit_that_is_no_longer_there_leaves_nothing_selected() {
        assert_eq!(reselect(Some(stub(7).id), &[stub(1), stub(2)]), None);
    }

    #[test]
    fn nothing_selected_stays_nothing_selected() {
        assert_eq!(reselect(None, &[stub(1)]), None);
    }

    /// The case the watcher makes ordinary: a fetch writes remote refs, the
    /// history is read again on its own, and the commit somebody is reading has
    /// not moved at all.
    #[test]
    fn a_reload_that_changed_nothing_keeps_the_selection_where_it_was() {
        let history = vec![stub(1), stub(2), stub(3)];

        assert_eq!(reselect(Some(history[1].id), &history), Some(1));
    }
}
