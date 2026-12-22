//! Git work, kept off the UI thread.
//!
//! Every git call goes to a single worker thread that owns the [`Repo`]. The UI
//! sends requests and drains replies once per frame, so a slow history walk or
//! a large diff costs latency in the pane that asked for it and nothing else —
//! the window keeps redrawing and scrolling throughout.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::Duration;

use jg_git::{
    Applied, Chosen, Commit, ConflictFile, Details, FileChange, FileDiff, Head, InProgress,
    Integrate, Integrated, ObjectId, Options, Patch, Progress, Pulled, Pushed, RefEntry, RefKind,
    Repo, Reset, Scope, Stash, Status, SubmoduleEntry, Take,
};
use jg_graph::Layout;

use crate::fill::Fill;
use crate::owners::Owners;

/// How much history to read before the Settings screen has said otherwise.
/// Enough to cover any repository a person browses interactively, while
/// bounding the work for a pathological one.
const HISTORY_LIMIT: usize = 100_000;

/// How many commits' text is read before [`Reply::Opened`] goes out.
///
/// A threshold, not a budget: a repository of this size or smaller arrives
/// whole, so none of the machinery below is on the path of the repositories
/// most people open, and there is no half-read state to have got wrong. It
/// costs about 18ms on the way to the window, which does not show against a
/// walk of a hundred thousand commits.
const EAGER: usize = 2_000;

/// How many commits' text is read at a time once the window is up.
///
/// A latency budget: at roughly 5µs a commit this is about 10ms, which is
/// short enough that a request arriving behind one is not felt, and long
/// enough that a hundred thousand commits do not mean a hundred thousand
/// wake-ups. The same number as [`EAGER`] today, for unrelated reasons.
const CHUNK: usize = 2_000;

/// A repository, read and laid out, ready to draw.
pub struct Loaded {
    pub path: PathBuf,
    /// Where this repository keeps its own files, so that the watcher can tell
    /// git's writes from the user's. Not derived from `path`: a linked
    /// worktree's is under the main repository.
    pub git_dir: PathBuf,
    /// The shape of the history. Rows past the first [`EAGER`] arrive without
    /// their text, which [`Reply::Details`] fills in afterwards.
    pub commits: Vec<Commit>,
    pub layout: Layout,
    /// Which walk this is. Carried so that text arriving late can be told from
    /// text arriving for a history that has since been read again — the row
    /// numbers a chunk is addressed by mean nothing across a reload.
    pub generation: u64,
    pub head: Head,
    /// Refs that point at a commit in `commits`, grouped by the row they belong
    /// against.
    pub refs_by_row: HashMap<usize, Vec<RefEntry>>,
    /// Which branch each row's line belongs to, from the refs in
    /// `refs_by_row`: what a track in the graph is named by under the pointer.
    pub owners: Owners,
    /// All refs, for the sidebar, including any that fell outside the window.
    pub refs: Vec<RefEntry>,
    pub remotes: Vec<String>,
    /// Where each of them points, for the dialog that changes it and the
    /// heading that names it. A remote configured with a push URL and no fetch
    /// URL has no entry here, which is why this is a lookup and not a pair.
    pub remote_urls: HashMap<String, String>,
    /// The one to act on when the user has not picked, as git would choose it.
    pub default_remote: Option<String>,
    /// Repositories pinned inside this one. Read with the refs rather than with
    /// the status: `.gitmodules` is committed, so the *list* changes when the
    /// history does, and what is going on inside each one travels with the
    /// status instead.
    pub submodules: Vec<SubmoduleEntry>,
    /// Refs kept out of this history, by full name. Still in `refs`, so the
    /// sidebar can offer them back; never in `refs_by_row`.
    pub hidden: BTreeSet<String>,
}

/// What the history is walked from: the scope picked over it, and the refs
/// hidden in this repository.
#[derive(Clone, Debug, Default)]
struct View {
    scope: Scope,
    hidden: BTreeSet<String>,
}

impl Loaded {
    /// Lay out `commits` and work out which row each ref belongs against.
    ///
    /// A ref whose target is not in the window is kept in `refs` but has no
    /// row: it still belongs in the sidebar, it just cannot be drawn as a badge.
    #[allow(clippy::too_many_arguments)]
    fn build(
        path: PathBuf,
        git_dir: PathBuf,
        commits: Vec<Commit>,
        refs: Vec<RefEntry>,
        head: Head,
        remotes: Vec<String>,
        default_remote: Option<String>,
        submodules: Vec<SubmoduleEntry>,
        generation: u64,
    ) -> Self {
        let layout = jg_graph::layout(&commits, |c| c.id, |c| c.parents.as_slice());

        let rows: HashMap<ObjectId, usize> =
            commits.iter().enumerate().map(|(i, c)| (c.id, i)).collect();

        let mut refs_by_row: HashMap<usize, Vec<RefEntry>> = HashMap::new();
        for entry in &refs {
            if let Some(&row) = rows.get(&entry.target) {
                refs_by_row.entry(row).or_default().push(entry.clone());
            }
        }

        let owners = Owners::compute(&commits, &refs_by_row, head.branch.as_deref());

        Self {
            path,
            git_dir,
            commits,
            layout,
            generation,
            head,
            refs_by_row,
            owners,
            refs,
            remotes,
            // Filled by the reader below. `build` lays a history out; where a
            // remote points is a fact about the configuration, and threading it
            // through here would widen a signature that is already too wide.
            remote_urls: HashMap::new(),
            default_remote,
            submodules,
            hidden: BTreeSet::new(),
        }
    }

    /// Keep `hidden` out of the graph's labels. The checked-out branch keeps
    /// its label whatever is hidden, as it keeps its commits.
    fn hide(&mut self, hidden: BTreeSet<String>) {
        let head = self.head.branch.clone();
        for refs in self.refs_by_row.values_mut() {
            refs.retain(|r| {
                !hidden.contains(&r.full_name())
                    || r.kind == RefKind::LocalBranch && head.as_deref() == Some(&r.name)
            });
        }
        self.refs_by_row.retain(|_, refs| !refs.is_empty());
        // A hidden ref names no line either.
        self.owners = Owners::compute(&self.commits, &self.refs_by_row, head.as_deref());
        self.hidden = hidden;
    }

    /// How many rows at the top already have their text.
    ///
    /// Counted from the data rather than assumed to be [`EAGER`], so that a
    /// repository shorter than one chunk is not left with a fill that thinks it
    /// has work to do.
    fn decoded(&self) -> usize {
        self.commits
            .iter()
            .position(|c| c.details.is_none())
            .unwrap_or(self.commits.len())
    }
}

/// The history the worker is currently serving, and how much of its text has
/// been read.
struct History {
    /// The commit at each row, in walk order — the same order the UI holds them
    /// in, which is what lets a chunk be addressed by row number.
    ids: Vec<ObjectId>,
    fill: Fill,
    generation: u64,
}

impl Default for History {
    fn default() -> Self {
        Self {
            ids: Vec::new(),
            fill: Fill::new(0),
            generation: 0,
        }
    }
}

impl History {
    /// Take up a freshly walked history, stamping it with a new generation.
    fn adopt(&mut self, loaded: &mut Loaded) {
        self.generation += 1;
        loaded.generation = self.generation;

        self.ids = loaded.commits.iter().map(|c| c.id).collect();
        self.fill = Fill::new(self.ids.len());
        self.fill.already_done(0..loaded.decoded());
    }

    /// Read the next chunk of text, if there is one and a repository to read it
    /// from.
    fn read_a_chunk(&mut self, repo: Option<&Repo>, out: &mut Vec<Reply>) {
        let Some(repo) = repo else {
            // Nothing to read from, and nothing will make one appear without a
            // request arriving first. Giving up here is what keeps the loop
            // from spinning on an empty channel.
            self.fill.stop();
            return;
        };
        let Some(rows) = self.fill.take(CHUNK) else {
            return;
        };

        match repo.details(&self.ids[rows.clone()]) {
            Ok(details) => out.push(Reply::Details {
                generation: self.generation,
                from: rows.start,
                details,
            }),
            Err(e) => {
                // One message, then stop. The rows are already marked read, so
                // retrying them would spin, and a failure repeated once per
                // chunk would bury whatever else the status bar had to say.
                self.fill.stop();
                out.push(Reply::Failed(e.to_string()));
            }
        }

        if self.fill.is_done() {
            out.push(Reply::Filled(self.generation));
        }
    }
}

/// What the UI asks the worker to do.
pub enum Request {
    Open(PathBuf),
    /// Make a repository at `path` and open it.
    ///
    /// Only ever sent after [`Reply::NotARepository`] said there was none, so
    /// it is the answer to a question the app already asked. `branch` is the
    /// name for its first branch, or `None` to leave that to git.
    Init {
        path: PathBuf,
        branch: Option<String>,
    },
    /// Read history again, in place: a write moved the refs.
    Reload,
    Changes(ObjectId),
    Diff(ObjectId, String),
    Status,
    /// What a working-tree file has changed, as a patch that can be staged a
    /// piece at a time: `HEAD` against the index when `staged`, the index
    /// against the file on disk when not.
    WorkPatch {
        path: String,
        staged: bool,
    },
    /// The markers in a conflicted file, for the Conflicts screen.
    Conflict(String),
    /// Bring `url` down into `into`. Runs on a thread of its own — a clone
    /// takes minutes, and the repository already open has to stay usable
    /// throughout, cancelling included.
    Clone {
        url: String,
        into: PathBuf,
        /// Clone its submodules too, once it is down.
        submodules: bool,
    },
    CancelClone,
    /// Read the repository with these from now on. Held here rather than sent
    /// with every request: the worker owns the [`Repo`] they belong to.
    Options(Options),
    HistoryLimit(usize),
    /// Which refs the history is walked from. Unlike the two above, this is a
    /// view the user just clicked, so it re-reads at once rather than waiting
    /// for the next refresh.
    Scope(Scope),
    /// Look inside the submodules for changes of their own. Separate from
    /// [`Request::Status`], and asked for after it: a git run inside every
    /// submodule is slow, and the working tree must not wait on it.
    Submodules,
    /// Keep these refs (by full name) out of the history. Re-reads at once,
    /// as a change of scope does.
    Hidden(BTreeSet<String>),
    /// The user is looking at row `from`; read the text there next.
    ///
    /// A nudge rather than an order: it moves where the background read is
    /// working, and the rows it skips past are still read, once it has been
    /// round. Sending one costs nothing, so the UI sends it whenever the rows
    /// on screen have no text — including for a row that is about to be filled
    /// in anyway.
    Fill {
        from: usize,
    },
    Write(Write),
}

/// Something that changes the repository.
///
/// Kept apart from the reads so the worker can treat them uniformly: every one
/// of them is followed by a fresh status, and the ones that move a ref are
/// followed by a fresh history too.
pub enum Write {
    Stage(Vec<String>),
    Unstage(Vec<String>),
    /// Stage or unstage only the chosen parts of an already-read patch.
    ///
    /// The patch travels with the choices, as a conflict's parse does: the
    /// user chose against what was on screen, and re-reading it here could
    /// pick up an edit made in the meantime and stage something they never
    /// saw. A patch that no longer applies is refused by git, which is the
    /// right answer.
    Hunks {
        path: String,
        patch: Box<Patch>,
        chosen: Vec<Chosen>,
        staged: bool,
    },
    StageAll,
    UnstageAll,
    Discard(Vec<String>),
    Commit {
        summary: String,
        body: String,
    },
    /// Replace the last commit with this message and whatever is staged.
    Amend {
        summary: String,
        body: String,
    },
    /// Give a commit on the checked-out branch a new message.
    Reword {
        id: ObjectId,
        summary: String,
        body: String,
    },
    StashPush {
        message: String,
        scope: jg_git::StashScope,
    },
    StashApply {
        index: usize,
        pop: bool,
    },
    StashDrop {
        index: usize,
    },
    /// Configure a new remote.
    RemoteAdd {
        name: String,
        url: String,
    },
    /// Point one somewhere else.
    RemoteSetUrl {
        name: String,
        url: String,
    },
    /// Rename one, taking its branches and any upstreams with it.
    RemoteRename {
        from: String,
        to: String,
    },
    /// Drop one, and the remote-tracking branches under it.
    RemoteRemove(String),
    Checkout(String),
    /// A remote-tracking branch, checked out as a local branch of its own.
    CheckoutRemote(String),
    CreateBranch {
        name: String,
        start: Option<String>,
    },
    DeleteBranch {
        name: String,
        force: bool,
    },
    Fetch(String),
    Push {
        remote: String,
        branch: String,
        set_upstream: bool,
        /// Replace what the remote's branch holds, as far as it was fetched.
        force: bool,
    },
    Pull {
        remote: String,
        branch: String,
    },
    /// Reconcile a branch a pull found had diverged, the way the user chose.
    Integrate {
        onto: ObjectId,
        how: Integrate,
        /// What `onto` is called, for the line the status bar shows.
        label: String,
    },
    /// Undo a commit with a new one, leaving it in the history.
    Revert(ObjectId),
    /// Apply what a commit changed on top of the current branch.
    CherryPick(ObjectId),
    /// Move the current branch to a commit.
    ResetTo {
        id: ObjectId,
        how: Reset,
    },
    CreateTag {
        name: String,
        target: ObjectId,
        /// Given, it is an annotated tag; absent, a plain pointer.
        message: Option<String>,
    },
    DeleteTag(String),
    /// Write `takes` into the already-parsed conflicted file at `path`.
    Resolve {
        path: String,
        file: Box<ConflictFile>,
        takes: Vec<Option<Take>>,
    },
    TakeFile {
        path: String,
        take: Take,
    },
    /// Resolve a conflicted submodule by pointing it at this commit.
    TakeSubmodule {
        path: String,
        commit: ObjectId,
    },
    /// Clone the submodules at these paths where they are not, and check them
    /// out at the commits recorded here. Empty means all of them.
    SubmoduleUpdate(Vec<String>),
    /// Move them to the tip of the branch each tracks on its remote.
    SubmoduleUpdateRemote(Vec<String>),
    /// Take each one's URL from `.gitmodules` again.
    SubmoduleSync(Vec<String>),
    /// Take their checkouts away, leaving them listed but not cloned.
    SubmoduleDeinit {
        paths: Vec<String>,
        force: bool,
    },
    Abort,
    Resume,
}

/// What comes back.
pub enum Reply {
    Opened(Box<Loaded>),
    /// There is no repository at this path, nor above it.
    ///
    /// Its own reply rather than a [`Reply::Failed`] with a recognisable
    /// message: it is a *state with an action* — the app offers to create one —
    /// and matching on prose to decide whether to offer that would break the
    /// first time the wording changed.
    NotARepository(PathBuf),
    /// The text for rows `from..from + details.len()` of the walk `generation`
    /// names. Anything for an older generation is stale and must be dropped:
    /// row 900 of the previous walk is a different commit.
    Details {
        generation: u64,
        from: usize,
        details: Vec<Details>,
    },
    /// Every row of `generation` has its text now.
    Filled(u64),
    Changes(ObjectId, Vec<FileChange>),
    Diff(ObjectId, String, FileDiff),
    Status(Status),
    /// What operation, if any, the repository is stopped in the middle of.
    InProgress(Option<Box<InProgress>>),
    Stashes(Vec<Stash>),
    /// What is going on inside each submodule, for the sidebar. Its own reply
    /// because it is its own request: see [`Request::Submodules`].
    Submodules(HashMap<String, jg_git::Submodule>),
    Conflict {
        path: String,
        file: Option<Box<ConflictFile>>,
    },
    /// The selected conflict is a submodule: the commits it could point at.
    SubmoduleConflict {
        path: String,
        conflict: jg_git::SubmoduleConflict,
    },
    WorkPatch {
        path: String,
        staged: bool,
        patch: Box<Patch>,
        /// What to show when the patch has no hunks to show. An untracked file
        /// is not in the index, so there is nothing to diff it against and
        /// nothing to stage a piece of — but its contents are still worth
        /// seeing before staging the whole thing.
        whole: Option<FileDiff>,
    },
    /// A push was refused because the remote's branch has commits this one
    /// does not. Nothing was written: whether to replace them is the user's
    /// to choose.
    PushRejected {
        remote: String,
        branch: String,
    },
    /// A pull found the branch and its upstream had both moved. Nothing was
    /// written: how to reconcile them is the user's to choose.
    Diverged {
        remote: String,
        branch: String,
        onto: ObjectId,
        ahead: usize,
        behind: usize,
    },
    /// One step of a clone, as git reported it.
    Cloning(Progress),
    /// A clone finished, and the repository is on disk at `path`. `note` says
    /// what did not go to plan on the way without undoing it: submodules that
    /// could not be cloned.
    Cloned {
        path: PathBuf,
        note: Option<String>,
    },
    /// A clone stopped: `None` where the user asked it to, which is not an
    /// error and should not be shown as one.
    CloneEnded(Option<String>),
    /// A write landed, with a line to show for it.
    Done(String),
    Failed(String),
}

pub struct Worker {
    to_worker: Sender<Request>,
    from_worker: Receiver<Reply>,
}

impl Worker {
    /// Spawn the worker. `wake` is called whenever a reply is ready, so that a
    /// window sitting idle repaints instead of waiting for the next input event.
    pub fn spawn(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (to_worker, requests) = channel::<Request>();
        let (replies, from_worker) = channel::<Reply>();
        let wake = Arc::new(wake);

        std::thread::Builder::new()
            .name("jellygit-git".into())
            .spawn({
                let wake = Arc::clone(&wake);
                move || {
                    let mut open: Option<(Repo, PathBuf)> = None;
                    // Set while a clone is in flight, and the only way to reach it:
                    // it is running on another thread and this one must stay free
                    // to serve the repository that is already open.
                    let mut cloning: Option<Arc<AtomicBool>> = None;
                    // Held here because this thread owns the repository they are
                    // read with, and because they have to outlive it: a repository
                    // opened later must be read with the same choices.
                    let mut options = Options::default();
                    let mut limit = HISTORY_LIMIT;
                    let mut view = View::default();
                    // The text the walk left out, and how far through reading
                    // it we are.
                    let mut history = History::default();
                    // What has queued up behind the request being served. See
                    // `fold`.
                    let mut backlog: VecDeque<Request> = VecDeque::new();
                    // A fetch running on a thread of its own, and where it says
                    // how it went. See `Write::Fetch` below.
                    let mut fetching: Option<Receiver<Fetched>> = None;

                    loop {
                        // A fetch that has finished is answered as a write done
                        // here would have been: its outcome, then what it moved.
                        if let Some(done) = fetching.as_ref().and_then(|rx| rx.try_recv().ok()) {
                            fetching = None;
                            let mut out = Vec::new();
                            fetched(done, &mut open, &mut history, limit, &mut view, &mut out);
                            let gone = out.into_iter().any(|reply| replies.send(reply).is_err());
                            if gone {
                                break;
                            }
                            wake();
                        }

                        // With text still to read, an empty channel is not a
                        // reason to sleep — it is the chance to read some. With
                        // nothing left, block, so an idle worker costs nothing —
                        // except while a fetch is out, whose end has to be
                        // noticed without a request arriving to notice it.
                        let request = if let Some(request) = backlog.pop_front() {
                            request
                        } else if fetching.is_some() && history.fill.is_done() {
                            match requests.recv_timeout(FETCH_POLL) {
                                Ok(request) => request,
                                Err(RecvTimeoutError::Timeout) => continue,
                                Err(RecvTimeoutError::Disconnected) => break,
                            }
                        } else if history.fill.is_done() {
                            match requests.recv() {
                                Ok(request) => request,
                                Err(_) => break,
                            }
                        } else {
                            match requests.try_recv() {
                                Ok(request) => request,
                                Err(TryRecvError::Disconnected) => break,
                                Err(TryRecvError::Empty) => {
                                    let mut out = Vec::new();
                                    let repo = open.as_ref().map(|(repo, _)| repo);
                                    history.read_a_chunk(repo, &mut out);

                                    let gone = out.into_iter().any(|r| replies.send(r).is_err());
                                    if gone {
                                        break;
                                    }
                                    wake();
                                    continue;
                                }
                            }
                        };

                        // The requests that change what the worker reads *with*
                        // rather than asking it for something are settled here,
                        // where the state they change lives. What comes out is
                        // the request still to serve.
                        let request = match request {
                            Request::Clone {
                                url,
                                into,
                                submodules,
                            } => {
                                let cancel = Arc::new(AtomicBool::new(false));
                                cloning = Some(Arc::clone(&cancel));
                                let replies = replies.clone();
                                let wake = Arc::clone(&wake);
                                std::thread::Builder::new()
                                    .name("jellygit-clone".into())
                                    .spawn(move || {
                                        run_clone(
                                            &url, &into, submodules, &cancel, &replies, &*wake,
                                        )
                                    })
                                    .expect("spawn the clone thread");
                                continue;
                            }
                            Request::CancelClone => {
                                if let Some(cancel) = &cloning {
                                    cancel.store(true, Ordering::Relaxed);
                                }
                                continue;
                            }
                            Request::Options(changed) => {
                                options = changed;
                                if let Some((repo, _)) = open.as_mut() {
                                    repo.set_options(changed);
                                }
                                continue;
                            }
                            Request::HistoryLimit(changed) => {
                                limit = changed;
                                continue;
                            }
                            Request::Scope(changed) => {
                                view.scope = changed;
                                Request::Reload
                            }
                            Request::Hidden(changed) => {
                                view.hidden = changed;
                                Request::Reload
                            }
                            Request::Fill { from } => {
                                history.fill.prioritise(from);
                                continue;
                            }
                            // The one write that waits on the network, so run
                            // where waiting holds nothing up: on this thread it
                            // kept every diff and status read queued behind it
                            // for as long as the remote took to answer. It
                            // touches only remote-tracking refs, which nothing
                            // read meanwhile depends on.
                            Request::Write(Write::Fetch(remote)) => {
                                let Some((_, path)) = &open else { continue };
                                let (done, rx) = channel();
                                fetching = Some(rx);
                                let path = path.clone();
                                let wake = Arc::clone(&wake);
                                std::thread::Builder::new()
                                    .name("jellygit-fetch".into())
                                    .spawn(move || {
                                        let result = Repo::open(&path)
                                            .and_then(|mut repo| {
                                                repo.set_options(options);
                                                repo.fetch(&remote)
                                            })
                                            .map_err(|e| e.to_string());
                                        let _ = done.send(Fetched { remote, result });
                                        wake();
                                    })
                                    .expect("spawn the fetch thread");
                                continue;
                            }
                            request => request,
                        };

                        // Everything else that is waiting is taken now, so that
                        // the refreshes in it can be folded into one before any
                        // of them runs.
                        backlog.push_front(request);
                        while let Ok(more) = requests.try_recv() {
                            backlog.push_back(more);
                        }
                        fold(&mut backlog);
                        let Some(request) = backlog.pop_front() else {
                            continue;
                        };

                        let mut out: Vec<Reply> = Vec::new();
                        handle(
                            request,
                            &mut open,
                            &mut history,
                            options,
                            limit,
                            &mut view,
                            &mut out,
                        );

                        // A send error means the UI is gone, so there is nothing
                        // left to do.
                        let gone = out.into_iter().any(|reply| replies.send(reply).is_err());
                        if gone {
                            break;
                        }
                        wake();
                    }
                }
            })
            .expect("spawn the git worker");

        Self {
            to_worker,
            from_worker,
        }
    }

    pub fn send(&self, request: Request) {
        let _ = self.to_worker.send(request);
    }

    /// A handle for sending from somewhere that is not the UI thread.
    ///
    /// The file watcher needs one: its callback runs on the watching thread,
    /// and it has to reach *this* tab's worker rather than whichever tab
    /// happens to be in front when a file changes.
    pub fn sender(&self) -> Sender<Request> {
        self.to_worker.clone()
    }

    /// Replies that have arrived since the last call. Never blocks.
    pub fn drain(&self) -> impl Iterator<Item = Reply> + '_ {
        self.from_worker.try_iter()
    }
}

/// Serve one request, pushing everything it produces onto `out`.
///
/// A write produces more than one reply: the outcome, then the state that
/// outcome invalidated. Refreshing here rather than making the UI ask keeps the
/// screen from ever showing a working tree that is one action out of date.
#[allow(clippy::too_many_arguments)]
fn handle(
    request: Request,
    open: &mut Option<(Repo, PathBuf)>,
    history: &mut History,
    options: Options,
    limit: usize,
    view: &mut View,
    out: &mut Vec<Reply>,
) {
    // Making one and opening it are the same request with a step in front:
    // whatever the app does with a repository that has just opened, it should
    // do with one that has just been created.
    let request = match request {
        Request::Init { path, branch } => match jg_git::init(&path, branch.as_deref()) {
            Ok(()) => Request::Open(path),
            Err(e) => {
                out.push(Reply::Failed(e.to_string()));
                return;
            }
        },
        request => request,
    };

    if let Request::Open(path) = request {
        match load(&path, options, limit, view) {
            Ok((repo, mut loaded)) => {
                let mut refreshed = Vec::new();
                refresh(&repo, &mut refreshed);
                history.adopt(&mut loaded);
                *open = Some((repo, loaded.path.clone()));
                out.push(Reply::Opened(Box::new(loaded)));
                out.extend(refreshed);
            }
            Err(NotOpened::NoRepository(at)) => out.push(Reply::NotARepository(at)),
            Err(NotOpened::Failed(e)) => out.push(Reply::Failed(e)),
        }
        return;
    }

    // Anything else that arrives before a repository is open, or after one
    // failed to open, is simply stale.
    // Taken mutably for `Reload` alone; every other request reborrows it
    // shared, which is what they all take.
    let Some((repo, path)) = open.as_mut() else {
        return;
    };

    match request {
        Request::Open(_) | Request::Init { .. } => unreachable!("handled above"),
        Request::Clone { .. } | Request::CancelClone => {
            unreachable!("served on the clone thread, not here")
        }
        Request::Options(_)
        | Request::HistoryLimit(_)
        | Request::Scope(_)
        | Request::Hidden(_)
        | Request::Fill { .. } => {
            unreachable!("held by the loop, not served here")
        }
        Request::Reload => match reload(repo, path.clone(), limit, view) {
            Ok(mut loaded) => {
                history.adopt(&mut loaded);
                out.push(Reply::Opened(Box::new(loaded)));
            }
            Err(e) => out.push(Reply::Failed(e)),
        },
        Request::Changes(id) => match repo.changes(id) {
            Ok(changes) => out.push(Reply::Changes(id, changes)),
            Err(e) => out.push(Reply::Failed(e.to_string())),
        },
        Request::Diff(id, path) => match repo.file_diff(id, &path) {
            Ok(diff) => out.push(Reply::Diff(id, path, diff)),
            Err(e) => out.push(Reply::Failed(e.to_string())),
        },
        Request::Status => refresh(repo, out),
        Request::Submodules => {
            // Cloned ones only: an uncloned submodule is an empty directory,
            // with nothing inside it to have changed.
            let paths: Vec<String> = repo
                .submodules()
                .unwrap_or_default()
                .into_iter()
                .filter(|s| s.cloned)
                .map(|s| s.path)
                .collect();
            match repo.submodule_states(&paths) {
                Ok(states) => out.push(Reply::Submodules(states)),
                Err(e) => out.push(Reply::Failed(e.to_string())),
            }
        }
        // A submodule first: it is a directory, with no markers to read, and
        // reading it as a file is what made it look like a binary one.
        Request::Conflict(path) => match repo.submodule_conflict(&path) {
            Ok(Some(conflict)) => out.push(Reply::SubmoduleConflict { path, conflict }),
            Ok(None) => match repo.conflict(&path) {
                Ok(file) => out.push(Reply::Conflict {
                    path,
                    file: file.map(Box::new),
                }),
                Err(e) => out.push(Reply::Failed(e.to_string())),
            },
            Err(e) => out.push(Reply::Failed(e.to_string())),
        },
        Request::WorkPatch { path, staged } => match work_patch(repo, &path, staged) {
            Ok((patch, whole)) => out.push(Reply::WorkPatch {
                path,
                staged,
                patch: Box::new(patch),
                whole,
            }),
            Err(e) => out.push(Reply::Failed(e.to_string())),
        },
        Request::Write(write) => {
            let moves_a_ref = write.moves_a_ref();
            // The write did not happen, but it may have happened partway —
            // refresh regardless of which. Its failure is held back until
            // after the reload: `Opened` clears the tab's error, so a failure
            // sent ahead of it was wiped in the same frame it arrived, and a
            // rejected push looked like nothing at all.
            let failed = match perform(repo, write, out) {
                Ok(note) => {
                    out.push(Reply::Done(note));
                    None
                }
                Err(e) => Some(e),
            };

            refresh(repo, out);
            if moves_a_ref {
                match reload(repo, path.clone(), limit, view) {
                    Ok(mut loaded) => {
                        history.adopt(&mut loaded);
                        out.push(Reply::Opened(Box::new(loaded)));
                    }
                    Err(e) => out.push(Reply::Failed(e)),
                }
            }
            if let Some(e) = failed {
                out.push(Reply::Failed(e));
            }
        }
    }
}

/// How often the worker looks up from an empty queue while a fetch is out.
const FETCH_POLL: Duration = Duration::from_millis(50);

/// How a fetch run off the worker thread went.
struct Fetched {
    remote: String,
    result: Result<(), String>,
}

/// Answer a finished fetch as [`handle`] answers a write: the outcome, then
/// the history read again, since the remote's branches may have moved.
fn fetched(
    done: Fetched,
    open: &mut Option<(Repo, PathBuf)>,
    history: &mut History,
    limit: usize,
    view: &mut View,
    out: &mut Vec<Reply>,
) {
    if done.result.is_ok() {
        out.push(Reply::Done(format!("Fetched {}", done.remote)));
    }
    if let Some((repo, path)) = open.as_mut() {
        refresh(repo, out);
        match reload(repo, path.clone(), limit, view) {
            Ok(mut loaded) => {
                history.adopt(&mut loaded);
                out.push(Reply::Opened(Box::new(loaded)));
            }
            Err(e) => out.push(Reply::Failed(e)),
        }
    }
    // After the reload, as in `handle`: `Opened` clears the tab's error.
    if let Err(e) = done.result {
        out.push(Reply::Failed(e));
    }
}

impl Write {
    /// Whether the history on screen could have changed. Staging never moves a
    /// ref, so the graph does not need walking again for it.
    fn moves_a_ref(&self) -> bool {
        !matches!(
            self,
            Write::Stage(_)
                | Write::Unstage(_)
                | Write::Hunks { .. }
                | Write::StageAll
                | Write::UnstageAll
                | Write::Discard(_)
                | Write::Resolve { .. }
                | Write::TakeFile { .. }
                // Stashing moves no branch: it writes its own commits and
                // reaches the working tree, neither of which the graph shows.
                | Write::StashPush { .. }
                | Write::StashApply { .. }
                | Write::StashDrop { .. }
        )
    }
}

/// What a submodule write acted on, for its line in the status bar.
fn submodules_named(paths: &[String]) -> String {
    match paths {
        [] => "every submodule".to_owned(),
        [one] => one.clone(),
        many => format!("{} submodules", many.len()),
    }
}

/// Keep only the last of each refresh waiting in `queue`.
///
/// A status or a history read takes what is on disk when it runs, so one run
/// late in the queue covers every earlier copy of it. Left alone they do not
/// fold: on a repository where a status takes seconds, a few bursts of file
/// events stack up refreshes faster than they run, and a request the user is
/// waiting on — the diff of the file just clicked — sat behind all of them.
fn fold(queue: &mut VecDeque<Request>) {
    for is in [
        (|r: &Request| matches!(r, Request::Status)) as fn(&Request) -> bool,
        |r: &Request| matches!(r, Request::Reload),
        |r: &Request| matches!(r, Request::Submodules),
    ] {
        if let Some(last) = queue.iter().rposition(is) {
            let mut at = 0;
            queue.retain(|r| {
                let keep = !is(r) || at == last;
                at += 1;
                keep
            });
        }
    }
}

/// What to call a checkout target in a sentence.
///
/// The same request carries a branch name and a raw commit id, and only one of
/// the two is worth printing whole: forty characters of hex in the status bar
/// is not something anybody reads.
/// `what` a checkout did, and what its submodules did with it. One that
/// could not follow is a failure to say, though the checkout stands.
fn with_submodules(what: String, followed: jg_git::Followed) -> Result<String, String> {
    if let Some(why) = followed.failed {
        return Err(format!(
            "{what}, but its submodules could not be moved to the commits it records: {why}"
        ));
    }
    Ok(match followed.moved.as_slice() {
        [] => what,
        [one] => format!("{what}, and moved {one} to match"),
        many => format!("{what}, and moved {} submodules to match", many.len()),
    })
}

fn readable(target: &str) -> String {
    if target.len() == 40 && target.bytes().all(|b| b.is_ascii_hexdigit()) {
        target[..7].to_owned()
    } else {
        target.to_owned()
    }
}

/// Read the working tree and whatever operation it is in the middle of.
///
/// The two always travel together: a conflict list means nothing without
/// knowing whether it came from a merge or a rebase, and fetching them apart
/// would let them disagree.
fn refresh(repo: &Repo, out: &mut Vec<Reply>) {
    // The stashes along with the status, and read in the same breath: a stash
    // push empties the working tree and a pop fills it, so the two are never
    // independently out of date.
    match repo.status_and_stashes() {
        Ok((status, stashes)) => {
            out.push(Reply::Status(status));
            out.push(Reply::Stashes(stashes));
        }
        Err(e) => out.push(Reply::Failed(e.to_string())),
    }
    match repo.in_progress() {
        Ok(state) => out.push(Reply::InProgress(state.map(Box::new))),
        Err(e) => out.push(Reply::Failed(e.to_string())),
    }
}

/// Run one write and describe what it did, in the words the status bar shows.
///
/// A write that needs something back from the user pushes onto `out` as well:
/// the note alone cannot carry what the question is about.
fn perform(repo: &Repo, write: Write, out: &mut Vec<Reply>) -> Result<String, String> {
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };

    let note = match write {
        Write::Stage(paths) => {
            let note = format!("Staged {}", plural(paths.len(), "file", "files"));
            repo.stage(&paths).map_err(|e| e.to_string())?;
            note
        }
        Write::Unstage(paths) => {
            let note = format!("Unstaged {}", plural(paths.len(), "file", "files"));
            repo.unstage(&paths).map_err(|e| e.to_string())?;
            note
        }
        Write::Hunks {
            path,
            patch,
            chosen,
            staged,
        } => {
            let taken = chosen.iter().filter(|c| **c != Chosen::Nothing).count();
            let done = if staged {
                repo.unstage_hunks(&patch, &chosen)
            } else {
                repo.stage_hunks(&patch, &chosen)
            }
            .map_err(|e| e.to_string())?;

            let verb = if staged { "Unstaged" } else { "Staged" };
            if done {
                format!("{verb} {} of {path}", plural(taken, "hunk", "hunks"))
            } else {
                "Nothing was chosen".to_owned()
            }
        }
        Write::StageAll => {
            repo.stage_all().map_err(|e| e.to_string())?;
            "Staged everything".to_owned()
        }
        Write::UnstageAll => {
            repo.unstage_all().map_err(|e| e.to_string())?;
            "Unstaged everything".to_owned()
        }
        Write::Discard(paths) => {
            let note = format!("Discarded {}", plural(paths.len(), "file", "files"));
            repo.discard(&paths).map_err(|e| e.to_string())?;
            note
        }
        Write::Commit { summary, body } => {
            let id = repo.commit(&summary, &body).map_err(|e| e.to_string())?;
            format!("Committed {}", &id.to_string()[..7])
        }
        Write::Amend { summary, body } => {
            let id = repo.amend(&summary, &body).map_err(|e| e.to_string())?;
            format!("Amended to {}", &id.to_string()[..7])
        }
        Write::Reword { id, summary, body } => {
            let short = &id.to_string()[..7];
            match repo
                .reword(id, &summary, &body)
                .map_err(|e| e.to_string())?
            {
                Integrated::Done => format!("Reworded {short}"),
                Integrated::Stopped => format!("Rewording {short} stopped on conflicts"),
            }
        }
        Write::StashPush { message, scope } => {
            let staged = scope == jg_git::StashScope::Staged;
            match repo
                .stash_push(&message, scope)
                .map_err(|e| e.to_string())?
            {
                true if staged => "Stashed the staged changes".to_owned(),
                true => "Stashed the working tree".to_owned(),
                false if staged => "Nothing staged to stash".to_owned(),
                false => "Nothing to stash".to_owned(),
            }
        }
        Write::StashApply { index, pop } => {
            match repo.stash_apply(index, pop).map_err(|e| e.to_string())? {
                Applied::Clean if pop => "Popped the stash".to_owned(),
                Applied::Clean => "Applied the stash".to_owned(),
                // Worth saying: git keeps a stash it could not apply, and
                // someone who read "popped" would think it was gone.
                Applied::Conflicted => "The stash conflicts — it has been kept".to_owned(),
            }
        }
        Write::StashDrop { index } => {
            repo.stash_drop(index).map_err(|e| e.to_string())?;
            "Dropped the stash".to_owned()
        }
        Write::RemoteAdd { name, url } => {
            repo.remote_add(&name, &url).map_err(|e| e.to_string())?;
            format!("Added the remote {name}")
        }
        Write::RemoteSetUrl { name, url } => {
            repo.remote_set_url(&name, &url)
                .map_err(|e| e.to_string())?;
            format!("{name} now points at {url}")
        }
        Write::RemoteRename { from, to } => {
            repo.remote_rename(&from, &to).map_err(|e| e.to_string())?;
            format!("Renamed {from} to {to}")
        }
        Write::RemoteRemove(name) => {
            repo.remote_remove(&name).map_err(|e| e.to_string())?;
            format!("Removed the remote {name}")
        }
        Write::Checkout(target) => {
            let followed = repo.checkout(&target).map_err(|e| e.to_string())?;
            with_submodules(format!("Checked out {}", readable(&target)), followed)?
        }
        Write::CheckoutRemote(name) => {
            let done = repo.checkout_remote(&name).map_err(|e| e.to_string())?;
            let what = if done.created {
                format!("Checked out {}, a new branch tracking {name}", done.branch)
            } else {
                format!("Checked out {}", done.branch)
            };
            with_submodules(what, done.followed)?
        }
        Write::CreateBranch { name, start } => {
            repo.create_branch(&name, start.as_deref())
                .map_err(|e| e.to_string())?;
            format!("Created {name}")
        }
        Write::DeleteBranch { name, force } => {
            repo.delete_branch(&name, force)
                .map_err(|e| e.to_string())?;
            format!("Deleted {name}")
        }
        Write::Fetch(remote) => {
            repo.fetch(&remote).map_err(|e| e.to_string())?;
            format!("Fetched {remote}")
        }
        Write::Push {
            remote,
            branch,
            set_upstream,
            force,
        } => {
            let pushed = if force {
                repo.push_forced(&remote, &branch)
            } else {
                repo.push(&remote, &branch, set_upstream)
            };
            match pushed.map_err(|e| e.to_string())? {
                Pushed::Done if force => format!("Force-pushed {branch} to {remote}"),
                Pushed::Done => format!("Pushed {branch} to {remote}"),
                Pushed::Rejected => {
                    let note = format!("{remote}/{branch} has commits {branch} does not");
                    out.push(Reply::PushRejected { remote, branch });
                    note
                }
                Pushed::Stale => {
                    return Err(format!(
                        "{remote}/{branch} has moved since it was last fetched. \
                         Fetch to see what is there, then push again."
                    ));
                }
            }
        }
        Write::Pull { remote, branch } => {
            let stashed = repo.stash_tip().ok().flatten();
            match repo.pull(&remote, &branch).map_err(|e| e.to_string())? {
                Pulled::UpToDate => format!("Already up to date with {remote}/{branch}"),
                Pulled::FastForwarded { .. } => {
                    let pulled = format!("Pulled {branch} from {remote}");
                    kept_back(repo, stashed, pulled)
                }
                Pulled::Diverged {
                    onto,
                    ahead,
                    behind,
                } => {
                    let note = format!("{branch} and {remote}/{branch} have diverged");
                    out.push(Reply::Diverged {
                        remote,
                        branch,
                        onto,
                        ahead,
                        behind,
                    });
                    note
                }
            }
        }
        Write::Integrate { onto, how, label } => {
            let verb = match how {
                Integrate::Rebase => "Rebase",
                Integrate::Merge => "Merge",
            };
            let stashed = repo.stash_tip().ok().flatten();
            match repo
                .integrate(onto, how, &label)
                .map_err(|e| e.to_string())?
            {
                Integrated::Done => kept_back(
                    repo,
                    stashed,
                    match how {
                        Integrate::Rebase => format!("Rebased onto {label}"),
                        Integrate::Merge => format!("Merged {label}"),
                    },
                ),
                Integrated::Stopped => format!("{verb} stopped on conflicts"),
            }
        }
        Write::Revert(id) => {
            let short = &id.to_string()[..7];
            match repo.revert(id).map_err(|e| e.to_string())? {
                Integrated::Done => format!("Reverted {short}"),
                Integrated::Stopped => format!("Reverting {short} stopped on conflicts"),
            }
        }
        Write::CherryPick(id) => {
            let short = &id.to_string()[..7];
            match repo.cherry_pick(id).map_err(|e| e.to_string())? {
                Integrated::Done => format!("Cherry-picked {short}"),
                Integrated::Stopped => format!("Cherry-picking {short} stopped on conflicts"),
            }
        }
        Write::ResetTo { id, how } => {
            repo.reset(id, how).map_err(|e| e.to_string())?;
            let what = match how {
                Reset::Soft => "keeping everything staged",
                Reset::Mixed => "keeping the changes",
                Reset::Hard => "discarding the changes",
            };
            format!("Reset to {}, {what}", &id.to_string()[..7])
        }
        Write::CreateTag {
            name,
            target,
            message,
        } => {
            repo.create_tag(&name, target, message.as_deref())
                .map_err(|e| e.to_string())?;
            format!("Tagged {} as {name}", &target.to_string()[..7])
        }
        Write::DeleteTag(name) => {
            repo.delete_tag(&name).map_err(|e| e.to_string())?;
            format!("Deleted tag {name}")
        }
        Write::Resolve { path, file, takes } => {
            let done = repo
                .write_resolution(&path, &file, &takes)
                .map_err(|e| e.to_string())?;
            if done {
                format!("Resolved {path}")
            } else {
                let left = takes.iter().filter(|t| t.is_none()).count();
                format!("{} left in {path}", plural(left, "hunk", "hunks"))
            }
        }
        Write::TakeFile { path, take } => {
            repo.take_file(&path, take).map_err(|e| e.to_string())?;
            format!("Resolved {path}")
        }
        Write::SubmoduleUpdate(paths) => {
            repo.submodule_update(&paths).map_err(|e| e.to_string())?;
            format!("Updated {}", submodules_named(&paths))
        }
        Write::SubmoduleUpdateRemote(paths) => {
            repo.submodule_update_remote(&paths)
                .map_err(|e| e.to_string())?;
            format!("Updated {} from upstream", submodules_named(&paths))
        }
        Write::SubmoduleSync(paths) => {
            repo.submodule_sync(&paths).map_err(|e| e.to_string())?;
            format!("Synced the URL of {}", submodules_named(&paths))
        }
        Write::SubmoduleDeinit { paths, force } => {
            repo.submodule_deinit(&paths, force)
                .map_err(|e| e.to_string())?;
            format!("Deinitialized {}", submodules_named(&paths))
        }
        Write::TakeSubmodule { path, commit } => {
            let short = &commit.to_string()[..7];
            if repo
                .take_submodule(&path, commit)
                .map_err(|e| e.to_string())?
            {
                format!("Resolved {path} at {short}")
            } else {
                format!("Resolved {path} at {short} — it could not be checked out inside it")
            }
        }
        Write::Abort => {
            let what = repo
                .in_progress()
                .map_err(|e| e.to_string())?
                .map(|s| s.operation.label())
                .unwrap_or("operation");
            repo.abort().map_err(|e| e.to_string())?;
            format!("Aborted the {what}")
        }
        Write::Resume => {
            let what = repo
                .in_progress()
                .map_err(|e| e.to_string())?
                .map(|s| s.operation.label())
                .unwrap_or("operation");
            repo.resume().map_err(|e| e.to_string())?;
            format!("Finished the {what}")
        }
    };

    Ok(note)
}

/// A file's patch, and a whole-file diff to fall back on when it has no hunks.
///
/// Deciding here rather than in the UI keeps the second read on the side that
/// has the repository open: the screen would otherwise have to ask, be told
/// "nothing", and ask again.
fn work_patch(repo: &Repo, path: &str, staged: bool) -> Result<(Patch, Option<FileDiff>), String> {
    let patch = repo.patch(path, staged).map_err(|e| e.to_string())?;
    if !patch.hunks.is_empty() || patch.binary {
        return Ok((patch, None));
    }

    let whole = if staged {
        repo.staged_diff(path)
    } else {
        repo.worktree_diff(path)
    };

    Ok((patch, Some(whole.map_err(|e| e.to_string())?)))
}

/// Why a repository would not open.
///
/// The two are kept apart because only one of them has an answer: there being
/// no repository is something the user can act on, and everything else is a
/// failure to report.
enum NotOpened {
    NoRepository(PathBuf),
    Failed(String),
}

fn load(
    path: &Path,
    options: Options,
    limit: usize,
    view: &mut View,
) -> Result<(Repo, Loaded), NotOpened> {
    let mut repo = match Repo::open(path) {
        Ok(repo) => repo,
        Err(jg_git::Error::NotARepository(at)) => return Err(NotOpened::NoRepository(at)),
        Err(e) => return Err(NotOpened::Failed(e.to_string())),
    };
    repo.set_options(options);
    let at = repo.workdir().unwrap_or(path).to_path_buf();
    // What was hidden here belongs to this repository, not to whichever one
    // the tab had open before.
    view.hidden = crate::hidden::load(&at);
    let loaded = reload(&mut repo, at, limit, view).map_err(NotOpened::Failed)?;

    Ok((repo, loaded))
}

/// Run a clone to its end, reporting each step git reports.
///
/// On its own thread, with its own copy of the reply channel: every progress
/// line wakes the UI, and the worker thread carries on serving whatever
/// repository is already open in the meantime.
fn run_clone(
    url: &str,
    into: &Path,
    submodules: bool,
    cancel: &AtomicBool,
    replies: &Sender<Reply>,
    wake: &(dyn Fn() + Send + Sync),
) {
    let sent = jg_git::clone(
        url,
        into,
        |progress| {
            let _ = replies.send(Reply::Cloning(progress));
            wake();
        },
        cancel,
    );

    let reply = match sent {
        Ok(()) => Reply::Cloned {
            path: into.to_path_buf(),
            note: (submodules && into.join(".gitmodules").exists())
                .then(|| clone_submodules(into, cancel, replies, wake))
                .flatten(),
        },
        // Stopping on request is an outcome, not a failure — the screen shows
        // it as having gone back to where it started.
        Err(jg_git::Error::Cancelled) => Reply::CloneEnded(None),
        Err(e) => Reply::CloneEnded(Some(e.to_string())),
    };
    let _ = replies.send(reply);
    wake();
}

/// The second half of a clone: its submodules. What went wrong, if anything,
/// as a note — the repository itself is down and stays, and the submodules
/// can be cloned from its sidebar later.
fn clone_submodules(
    into: &Path,
    cancel: &AtomicBool,
    replies: &Sender<Reply>,
    wake: &(dyn Fn() + Send + Sync),
) -> Option<String> {
    let sent = jg_git::clone_submodules(
        into,
        |mut progress| {
            // The same phases as the clone's, so said to be the submodules'.
            progress.phase = format!("Submodules · {}", progress.phase);
            let _ = replies.send(Reply::Cloning(progress));
            wake();
        },
        cancel,
    );
    match sent {
        Ok(()) => None,
        Err(jg_git::Error::Cancelled) => {
            Some("Its submodules were not cloned: that was cancelled.".to_owned())
        }
        Err(e) => Some(format!("Its submodules could not all be cloned: {e}")),
    }
}

/// Read the repository again, in place.
///
/// The configuration is re-read too, not just the refs and the objects: a
/// remote added or dropped in a terminal is exactly the kind of thing someone
/// presses Refresh about, and gitoxide caches config for the life of the
/// handle. It costs a reopen, which the history walk below dwarfs.
/// The first [`EAGER`] rows come back decoded, and the rest do not: a
/// repository small enough to fit in one chunk therefore arrives whole, with no
/// intermediate state to have got wrong, and a large one shows its graph in the
/// time the walk alone takes.
fn reload(repo: &mut Repo, path: PathBuf, limit: usize, view: &View) -> Result<Loaded, String> {
    repo.reload().map_err(|e| e.to_string())?;

    let mut commits = repo
        .walk_hiding(limit, view.scope, &view.hidden)
        .map_err(|e| e.to_string())?;
    let head_rows = commits.len().min(EAGER);
    let ids: Vec<ObjectId> = commits[..head_rows].iter().map(|c| c.id).collect();
    for (commit, details) in commits
        .iter_mut()
        .zip(repo.details(&ids).map_err(|e| e.to_string())?)
    {
        commit.details = Some(details);
    }

    let refs = repo.refs().map_err(|e| e.to_string())?;
    let head = repo.head().map_err(|e| e.to_string())?;
    let remotes = repo.remotes().map_err(|e| e.to_string())?;
    let remote_urls = remotes
        .iter()
        .filter_map(|name| Some((name.clone(), repo.remote_url(name)?)))
        .collect();
    let default_remote = repo.default_remote();
    let git_dir = repo.git_dir().to_path_buf();
    // A malformed `.gitmodules` is not a reason to refuse to open the
    // repository: the rest of it reads perfectly well without them.
    let submodules = repo.submodules().unwrap_or_default();

    // Stamped by `History::adopt` on the way out; there is no generation to
    // give it here, and one that was never adopted must not look current.
    let mut loaded = Loaded::build(
        path,
        git_dir,
        commits,
        refs,
        head,
        remotes,
        default_remote,
        submodules,
        0,
    );
    loaded.remote_urls = remote_urls;
    loaded.hide(view.hidden.clone());
    Ok(loaded)
}

/// `done`, or more where the uncommitted work put aside for it could not be
/// put back cleanly: git then leaves the collision in the working tree and
/// keeps the work as a new stash, which is how it is told apart — the newest
/// stash is not the one there was before.
fn kept_back(repo: &Repo, before: Option<ObjectId>, done: String) -> String {
    let after = repo.stash_tip().ok().flatten();
    if after.is_some() && after != before {
        format!(
            "{done}. Your uncommitted changes collided with it: resolve the conflicts, \
             then drop the stash git kept them in"
        )
    } else {
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(byte: u8, parents: Vec<ObjectId>) -> Commit {
        Commit {
            id: id(byte),
            parents,
            details: Some(Details {
                summary: format!("commit {byte}"),
                body: String::new(),
                author_name: "Test".into(),
                author_email: "test@example.com".into(),
                time: 0,
            }),
        }
    }

    fn id(byte: u8) -> ObjectId {
        ObjectId::from_bytes_or_panic(&[byte; 20])
    }

    fn branch(name: &str, target: u8) -> RefEntry {
        RefEntry {
            name: name.into(),
            kind: RefKind::LocalBranch,
            target: id(target),
        }
    }

    fn head() -> Head {
        Head {
            branch: Some("main".into()),
            target: Some(id(2)),
        }
    }

    /// A write that fails and moves a ref is followed by a reload, and the
    /// reload's `Opened` clears the tab's error. The failure has to come after
    /// it, or the user is never told — a rejected push used to look like a push.
    #[test]
    fn a_failed_write_is_reported_after_the_reload() {
        let dir = std::env::temp_dir().join(format!("jg-worker-failed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(args)
                .current_dir(&dir)
                .output()
                .expect("run git")
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "--quiet", "-b", "main"]);
        git(&["commit", "--quiet", "--allow-empty", "-m", "one"]);

        let mut open = None;
        let mut history = History::default();
        let mut out = Vec::new();
        let mut send = |request, out: &mut Vec<Reply>| {
            handle(
                request,
                &mut open,
                &mut history,
                Options::default(),
                HISTORY_LIMIT,
                &mut View::default(),
                out,
            );
        };
        send(Request::Open(dir.clone()), &mut out);
        out.clear();

        send(
            Request::Write(Write::Checkout("no-such-branch".into())),
            &mut out,
        );
        let _ = std::fs::remove_dir_all(&dir);

        assert!(
            out.iter().any(|r| matches!(r, Reply::Opened(_))),
            "a checkout moves a ref, so the history is reloaded"
        );
        assert!(
            matches!(out.last(), Some(Reply::Failed(_))),
            "the failure must be the last word, after the reload"
        );
    }

    /// Each file's patch is that file's: picking another file in the Changes
    /// list must show what changed there, not what changed in the first.
    #[test]
    fn each_file_gets_its_own_patch() {
        let dir = std::env::temp_dir().join(format!("jg-worker-patch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(args)
                .current_dir(&dir)
                .output()
                .expect("run git")
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "--quiet", "-b", "main"]);
        std::fs::write(
            dir.join("a.txt"),
            "a
",
        )
        .unwrap();
        std::fs::write(
            dir.join("b.txt"),
            "b
",
        )
        .unwrap();
        git(&["add", "."]);
        git(&["commit", "--quiet", "-m", "one"]);
        std::fs::write(
            dir.join("a.txt"),
            "a changed
",
        )
        .unwrap();
        std::fs::write(
            dir.join("b.txt"),
            "b changed
",
        )
        .unwrap();

        let mut open = None;
        let mut history = History::default();
        let mut out = Vec::new();
        let mut send = |request, out: &mut Vec<Reply>| {
            handle(
                request,
                &mut open,
                &mut history,
                Options::default(),
                HISTORY_LIMIT,
                &mut View::default(),
                out,
            );
        };
        send(Request::Open(dir.clone()), &mut out);

        let mut said = Vec::new();
        for path in ["a.txt", "b.txt"] {
            out.clear();
            send(
                Request::WorkPatch {
                    path: path.into(),
                    staged: false,
                },
                &mut out,
            );
            match out.as_slice() {
                [
                    Reply::WorkPatch {
                        path: got, patch, ..
                    },
                ] => {
                    assert_eq!(got, path);
                    said.push(
                        patch.hunks[0]
                            .lines
                            .iter()
                            .map(|l| l.text.clone())
                            .collect::<Vec<_>>(),
                    );
                }
                _ => panic!("no patch for {path}"),
            }
        }
        let _ = std::fs::remove_dir_all(&dir);

        assert!(said[0].contains(&"a changed".to_owned()), "{said:?}");
        assert!(said[1].contains(&"b changed".to_owned()), "{said:?}");
    }

    #[test]
    fn repeated_refreshes_fold_into_the_last_of_each() {
        let mut queue = VecDeque::from([
            Request::Status,
            Request::Reload,
            Request::WorkPatch {
                path: "a".into(),
                staged: false,
            },
            Request::Status,
            Request::Status,
            Request::Reload,
            Request::Fill { from: 3 },
        ]);

        fold(&mut queue);

        let shape: Vec<&str> = queue
            .iter()
            .map(|r| match r {
                Request::Status => "status",
                Request::Reload => "reload",
                Request::WorkPatch { .. } => "patch",
                Request::Fill { .. } => "fill",
                _ => "other",
            })
            .collect();
        // The patch the user asked for now runs before any refresh does.
        assert_eq!(shape, ["patch", "status", "reload", "fill"]);
    }

    #[test]
    fn every_commit_gets_a_layout_row() {
        let commits = vec![commit(2, vec![id(1)]), commit(1, vec![])];
        let loaded = Loaded::build(
            "/tmp".into(),
            "/tmp/.git".into(),
            commits,
            vec![],
            head(),
            vec![],
            None,
            vec![],
            1,
        );

        assert_eq!(loaded.layout.rows.len(), 2);
    }

    #[test]
    fn refs_are_grouped_against_the_row_they_point_at() {
        let commits = vec![commit(2, vec![id(1)]), commit(1, vec![])];
        let refs = vec![branch("main", 2), branch("old", 1), branch("also-here", 2)];
        let loaded = Loaded::build(
            "/tmp".into(),
            "/tmp/.git".into(),
            commits,
            refs,
            head(),
            vec![],
            None,
            vec![],
            1,
        );

        let names = |row: usize| -> Vec<String> {
            let mut names: Vec<String> = loaded.refs_by_row[&row]
                .iter()
                .map(|r| r.name.clone())
                .collect();
            names.sort();
            names
        };

        assert_eq!(
            names(0),
            ["also-here", "main"],
            "several refs can share a row"
        );
        assert_eq!(names(1), ["old"]);
    }

    /// A branch whose tip fell outside the loaded window still belongs in the
    /// sidebar; it just has no row to be drawn against.
    #[test]
    fn a_ref_outside_the_window_is_listed_but_not_placed() {
        let commits = vec![commit(2, vec![])];
        let refs = vec![branch("main", 2), branch("far-away", 9)];
        let loaded = Loaded::build(
            "/tmp".into(),
            "/tmp/.git".into(),
            commits,
            refs,
            head(),
            vec![],
            None,
            vec![],
            1,
        );

        assert_eq!(loaded.refs.len(), 2, "the sidebar lists every branch");
        assert_eq!(loaded.refs_by_row.len(), 1);
        assert!(
            !loaded
                .refs_by_row
                .values()
                .flatten()
                .any(|r| r.name == "far-away")
        );
    }

    #[test]
    fn an_empty_repository_lays_out_to_nothing() {
        let loaded = Loaded::build(
            "/tmp".into(),
            "/tmp/.git".into(),
            vec![],
            vec![],
            Head {
                branch: None,
                target: None,
            },
            vec![],
            None,
            vec![],
            1,
        );

        assert!(loaded.layout.rows.is_empty());
        assert!(loaded.refs_by_row.is_empty());
    }

    /// A commit with its text, and one as a walk hands it back.
    fn walked(byte: u8) -> Commit {
        Commit {
            details: None,
            ..commit(byte, vec![])
        }
    }

    fn loaded(commits: Vec<Commit>) -> Loaded {
        Loaded::build(
            "/tmp".into(),
            "/tmp/.git".into(),
            commits,
            vec![],
            head(),
            vec![],
            None,
            vec![],
            0,
        )
    }

    #[test]
    fn the_rows_that_came_decoded_are_counted_and_the_rest_are_not() {
        let history = loaded(vec![commit(1, vec![]), commit(2, vec![]), walked(3)]);

        assert_eq!(history.decoded(), 2);
    }

    /// Every walk is a different set of row numbers. Two of them must never
    /// carry the same stamp, or a chunk still in flight when the history was
    /// read again would be written onto whatever commit now sits at that row.
    #[test]
    fn reading_the_history_again_stamps_it_with_a_new_generation() {
        let mut history = History::default();

        let mut first = loaded(vec![commit(1, vec![])]);
        history.adopt(&mut first);
        let mut second = loaded(vec![commit(2, vec![])]);
        history.adopt(&mut second);

        assert_ne!(first.generation, second.generation);
        assert_eq!(
            second.generation, history.generation,
            "the worker stamps its chunks with the newer one"
        );
    }

    #[test]
    fn a_history_that_arrived_whole_has_nothing_left_to_read() {
        let mut history = History::default();

        history.adopt(&mut loaded(vec![commit(1, vec![]), commit(2, vec![])]));

        assert!(history.fill.is_done());
    }

    #[test]
    fn a_history_with_rows_still_to_read_hands_them_out() {
        let mut history = History::default();

        history.adopt(&mut loaded(vec![commit(1, vec![]), walked(2), walked(3)]));

        assert!(!history.fill.is_done());
        assert_eq!(
            history.fill.take(CHUNK),
            Some(1..3),
            "the row that arrived decoded is not read again"
        );
    }

    /// Without this the worker would spin: an empty channel is its cue to read,
    /// and with nothing to read from it would take that cue for ever.
    #[test]
    fn a_read_with_no_repository_open_gives_up_rather_than_spinning() {
        let mut history = History::default();
        history.adopt(&mut loaded(vec![walked(1), walked(2)]));

        let mut out = Vec::new();
        history.read_a_chunk(None, &mut out);

        assert!(history.fill.is_done());
        assert!(out.is_empty(), "and says nothing about it");
    }

    #[test]
    fn a_checked_out_commit_is_named_by_its_short_hash() {
        assert_eq!(
            readable("5fd3f6ed13e8ffaf9aaec54610c1d96d95dbf2df"),
            "5fd3f6e"
        );
    }

    #[test]
    fn a_checked_out_branch_keeps_its_whole_name() {
        assert_eq!(readable("main"), "main");
        assert_eq!(readable("origin/release-1.2"), "origin/release-1.2");
    }

    #[test]
    fn a_branch_named_like_a_hash_is_the_one_case_this_gets_wrong() {
        // Forty hex characters is a legal branch name, and there is nothing in
        // the string to tell the two apart. Shortening it is a cosmetic slip in
        // a status line, which is the cheaper of the two mistakes.
        let hexish = "a".repeat(40);
        assert_eq!(readable(&hexish), "aaaaaaa");
    }
}
