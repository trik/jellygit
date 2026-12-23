//! Repository access for jellygit.
//!
//! Reads go through [gitoxide]. The read path is what a graph view spends all
//! its time in — walking history, resolving refs, diffing — so it is worth
//! having it in pure Rust rather than behind libgit2's C API.
//!
//! [gitoxide]: https://github.com/GitoxideLabs/gitoxide

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub use gix::ObjectId;

mod clone;
mod conflict;
mod funcname;
mod patch;
mod stash;
mod work;
pub use clone::{Progress, clone, clone_submodules, destination, init};
pub use conflict::{
    Block, ConflictFile, Hunk, InProgress, InlineLine, Operation, Origin, Region,
    SubmoduleConflict, Take, conflict_starts, parse as parse_conflicts,
};
pub use patch::{Chosen, Patch, PatchHunk, PatchLine, PatchLineKind};
pub use stash::{Applied, Stash, StashScope};
pub use work::{
    FileStatus, Followed, Integrate, Integrated, Lines, Pulled, Pushed, RemoteCheckout, Reset,
    Status, StatusEntry, Submodule,
};

/// Anything that can go wrong reading or changing a repository.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no git repository at {0}")]
    NotARepository(PathBuf),
    #[error("there is already a git repository at {0}")]
    AlreadyARepository(PathBuf),
    #[error("could not read the repository: {0}")]
    Open(#[from] Box<gix::Error>),
    #[error("could not read references: {0}")]
    Refs(String),
    #[error("could not walk history: {0}")]
    Walk(String),
    #[error("could not diff: {0}")]
    Diff(String),
    #[error("could not read the index: {0}")]
    Index(String),
    #[error("could not read the submodules: {0}")]
    Submodules(String),
    /// A git command ran and failed. `stderr` is git's own message, which is
    /// usually the most useful thing to show.
    #[error("{command} failed: {stderr}")]
    Command { command: String, stderr: String },
    #[error("could not run git: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("could not make sense of git's output: {0}")]
    Parse(String),
    #[error("this repository has no working tree")]
    Bare,
    #[error("nothing is staged")]
    NothingStaged,
    #[error("a commit needs a summary")]
    EmptySummary,
    #[error("there is no commit to amend")]
    NothingToAmend,
    #[error("only a commit on the checked-out branch can be reworded")]
    NotOnBranch,
    #[error("nothing is in progress")]
    NothingInProgress,
    #[error("{0} is not a conflicted text file")]
    NotConflicted(PathBuf),
    /// The user asked for it to stop. Not a failure, and worth its own variant
    /// so that a screen can tell "you stopped this" from "this went wrong".
    #[error("cancelled")]
    Cancelled,
}

/// How a path changed between a commit and its first parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Deleted,
    Modified,
    /// Renamed, or copied, from `from`.
    Renamed {
        from: String,
    },
}

/// One entry in a commit's changed-file list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub kind: ChangeKind,
    /// Lines added and removed against the first parent, or `None` for a
    /// binary file.
    pub lines: Option<Lines>,
}

/// A single rendered line of a diff. Line endings are stripped.
///
/// Line numbers are 1-based and carried per side: a removed line exists only on
/// the old side and an added line only on the new one, which is what lets a
/// viewer print the two gutter columns a unified diff needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffLine {
    /// A `@@ … @@` header marking a jump over unchanged content. Belongs to
    /// neither side.
    Hunk(String),
    Context {
        old: u32,
        new: u32,
        text: String,
    },
    Added {
        new: u32,
        text: String,
    },
    Removed {
        old: u32,
        text: String,
    },
}

impl DiffLine {
    pub fn text(&self) -> &str {
        match self {
            DiffLine::Hunk(text)
            | DiffLine::Context { text, .. }
            | DiffLine::Added { text, .. }
            | DiffLine::Removed { text, .. } => text,
        }
    }

    /// Position on the pre-image side, if the line exists there.
    pub fn old_line(&self) -> Option<u32> {
        match *self {
            DiffLine::Context { old, .. } | DiffLine::Removed { old, .. } => Some(old),
            _ => None,
        }
    }

    /// Position on the post-image side, if the line exists there.
    pub fn new_line(&self) -> Option<u32> {
        match *self {
            DiffLine::Context { new, .. } | DiffLine::Added { new, .. } => Some(new),
            _ => None,
        }
    }
}

/// A file's diff against the commit's first parent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileDiff {
    pub lines: Vec<DiffLine>,
    /// Set when either side is binary, in which case `lines` is empty.
    pub binary: bool,
}

/// The choices a repository is read with.
///
/// Held on the [`Repo`] rather than passed to each call that needs one: a diff
/// taken with three lines of context beside a status taken with a different
/// idea of what counts as untracked would be two answers about the same
/// repository, and which call got which would be the caller's problem to keep
/// straight. The defaults are git's own where git has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Unchanged lines kept either side of a change, as `git diff` does.
    pub diff_context: u32,
    /// Whether an untracked directory is listed file by file, or reported
    /// whole as `dir/`. Listing is what makes the files inside it stageable
    /// one at a time; collapsing is faster on a repository with a huge
    /// untracked tree.
    pub untracked_all: bool,
    /// How large a file may be before its `+/−` count is not worth reading it.
    pub countable_bytes: u64,
    /// How many untracked files are worth counting. A list longer than this is
    /// not being read row by row.
    pub countable_untracked: usize,
    /// Whether a fetch also drops remote branches that have gone.
    pub fetch_prunes: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            diff_context: 3,
            untracked_all: true,
            countable_bytes: 1 << 20,
            countable_untracked: 200,
            fetch_prunes: false,
        }
    }
}

/// A commit, flattened into just what the graph and the commit list need.
///
/// Split in two because the two halves cost so differently. Ids and parent
/// links are the whole of what the graph needs to be drawn, and on a
/// hundred-thousand-commit repository a walk produces them in about 36ms —
/// gitoxide reads them straight out of the commit-graph file. Decoding each
/// commit's message and author takes the best part of a second on top. So a
/// walk hands back the shape with `details` empty, the window opens on that,
/// and the text is read in afterwards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub id: ObjectId,
    pub parents: Vec<ObjectId>,
    /// The message and author, once they have been read. `None` means *not yet*
    /// rather than *absent*, which is a distinction the UI has to draw: a row
    /// with no summary is still loading, and a search that has not seen a row
    /// cannot report it as not matching.
    pub details: Option<Details>,
}

/// The text of a commit: everything that has to be decoded to know it.
///
/// Deliberately owns its strings: the view holds these across frames, long
/// after the odb handle they were decoded from has moved on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Details {
    /// First line of the message.
    pub summary: String,
    /// Everything after the first line, trimmed. Empty when there is none.
    pub body: String,
    pub author_name: String,
    pub author_email: String,
    /// Author time, in seconds since the Unix epoch.
    pub time: i64,
}

impl Commit {
    /// First line of the message, once it has been read.
    pub fn summary(&self) -> Option<&str> {
        self.details.as_ref().map(|d| d.summary.as_str())
    }

    /// Everything after the first line, once it has been read.
    pub fn body(&self) -> Option<&str> {
        self.details.as_ref().map(|d| d.body.as_str())
    }

    pub fn author_name(&self) -> Option<&str> {
        self.details.as_ref().map(|d| d.author_name.as_str())
    }

    pub fn author_email(&self) -> Option<&str> {
        self.details.as_ref().map(|d| d.author_email.as_str())
    }

    /// Author time, in seconds since the Unix epoch, once it has been read.
    pub fn time(&self) -> Option<i64> {
        self.details.as_ref().map(|d| d.time)
    }
}

/// What kind of thing a reference is, for grouping in the sidebar and for
/// choosing how to draw its badge against a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    LocalBranch,
    RemoteBranch,
    Tag,
}

/// Which lines of development the history is walked from.
///
/// This filters the walk's **roots**, not the commits it produces, and the
/// distinction is the whole reason it is allowed to exist. A search cannot
/// filter this list — lanes come from parent links, so removing a commit whose
/// child is still shown makes that child a false root and the graph draws a
/// history that never happened. Walking from a *subset of refs* has no such
/// problem: what comes out is a complete history of those refs, parents and
/// all. It is a smaller true graph rather than a punctured one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    /// Every ref there is, and HEAD.
    #[default]
    All,
    /// Local branches, and HEAD. What this checkout has.
    Local,
    /// Remote-tracking branches. What the server has.
    Remote,
}

impl Scope {
    /// Whether a ref of this kind is a root under this scope.
    ///
    /// A tag is a marker *on* a line of development rather than one in its own
    /// right, so it is a root only under `All` — where an unreachable tag is
    /// exactly the thing `All` is there to keep visible.
    fn takes(self, kind: RefKind) -> bool {
        match self {
            Scope::All => true,
            Scope::Local => kind == RefKind::LocalBranch,
            Scope::Remote => kind == RefKind::RemoteBranch,
        }
    }

    /// Whether HEAD is a root. Not under `Remote`: the point of that view is
    /// what is on the server, and this checkout is not.
    fn takes_head(self) -> bool {
        !matches!(self, Scope::Remote)
    }
}

/// The commits a walk starts from, given the refs and where HEAD is.
///
/// Sorted and deduplicated, because two refs on one commit are one root and
/// gitoxide would otherwise be asked to start there twice.
pub fn tips(refs: &[RefEntry], head: Option<ObjectId>, scope: Scope) -> Vec<ObjectId> {
    let mut out: Vec<ObjectId> = refs
        .iter()
        .filter(|r| scope.takes(r.kind))
        .map(|r| r.target)
        .collect();

    // HEAD is added on its own rather than left to the branch it is on: when it
    // is detached there is no such branch, and that is the one line of
    // development a local view must not lose.
    if let Some(head) = head.filter(|_| scope.takes_head()) {
        out.push(head);
    }

    out.sort_unstable();
    out.dedup();
    out
}

/// A named pointer into the graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefEntry {
    /// Short name, as a user would type it: `main`, `origin/main`, `v1.0.0`.
    pub name: String,
    pub kind: RefKind,
    /// The commit this ultimately points at. Annotated tags are peeled, so this
    /// is always a commit and can always be matched against a row.
    pub target: ObjectId,
}

impl RefEntry {
    /// The name git keeps it under: `refs/heads/main`, `refs/tags/v1.0.0`.
    ///
    /// What to remember a ref by. The short name is ambiguous — a branch and a
    /// tag may both be called `v2` — and this one never is.
    pub fn full_name(&self) -> String {
        let space = match self.kind {
            RefKind::LocalBranch => "heads",
            RefKind::RemoteBranch => "remotes",
            RefKind::Tag => "tags",
        };
        format!("refs/{space}/{}", self.name)
    }
}

/// The refs a walk may start from once `hidden` is taken out of `refs`.
///
/// A remote's `HEAD` is never in the sidebar to be hidden itself, but it points
/// at one of that remote's branches, and left alone it would keep that
/// branch's history in the graph after the branch was hidden. So it goes with
/// any hidden branch of the same remote that it points at.
pub fn visible(refs: &[RefEntry], hidden: &BTreeSet<String>) -> Vec<RefEntry> {
    let gone = |r: &RefEntry| hidden.contains(&r.full_name());
    refs.iter()
        .filter(|r| !gone(r))
        .filter(|r| {
            let Some(remote) = r
                .name
                .strip_suffix("/HEAD")
                .filter(|_| r.kind == RefKind::RemoteBranch)
            else {
                return true;
            };
            !refs.iter().any(|other| {
                other.kind == RefKind::RemoteBranch
                    && other.target == r.target
                    && other.name.starts_with(&format!("{remote}/"))
                    && gone(other)
            })
        })
        .cloned()
        .collect()
}

/// Which remote a remote-tracking ref belongs to, and what it is called there:
/// `origin/feature/x` under the remote `origin` is `feature/x`.
///
/// The list of remotes is what says where the name ends, because a slash is
/// legal in both halves: a remote may be called `origin` or `origin/mirror`,
/// and a branch may be called `feature/x`. The longest configured name that
/// prefixes the ref wins.
///
/// A ref belonging to no configured remote — a tracking branch left behind by a
/// remote removed without pruning — is grouped under its first segment, so it
/// is still shown somewhere rather than quietly dropped. One with no slash at
/// all is its own group and its own name; `refs/remotes/foo` is pathological,
/// but losing it would be worse than showing it.
pub fn remote_of<'a>(name: &'a str, remotes: &'a [String]) -> (&'a str, &'a str) {
    let known = remotes
        .iter()
        .filter(|remote| {
            name.strip_prefix(remote.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        })
        .max_by_key(|remote| remote.len());

    match known {
        Some(remote) => (&name[..remote.len()], &name[remote.len() + 1..]),
        None => match name.split_once('/') {
            Some((remote, branch)) => (remote, branch),
            None => (name, name),
        },
    }
}

/// Where HEAD is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    /// The checked-out branch, or `None` when HEAD is detached.
    pub branch: Option<String>,
    /// The commit HEAD resolves to, or `None` on an unborn branch.
    pub target: Option<ObjectId>,
}

/// A repository pinned inside this one at a commit.
///
/// Read from `.gitmodules` and the index, so a submodule that has never been
/// cloned is still listed — which is the state a user most needs to be told
/// about, because the directory is simply empty and nothing else says why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmoduleEntry {
    /// Path relative to the working tree root, as `.gitmodules` gives it.
    pub path: String,
    /// Where it is cloned from, where `.gitmodules` says.
    pub url: Option<String>,
    /// The commit the superproject's index points at.
    pub recorded: Option<ObjectId>,
    /// The commit it is actually checked out at. `None` until it is cloned.
    pub checked_out: Option<ObjectId>,
    /// Whether it has been cloned and checked out at all. An uncloned
    /// submodule is an empty directory, and opening it is not possible.
    pub cloned: bool,
}

impl SubmoduleEntry {
    /// Whether the checkout is somewhere other than where the superproject
    /// points.
    ///
    /// `false` when it has not been cloned: there is nothing to differ from,
    /// and reporting "moved" for an empty directory would send someone looking
    /// for a change nobody made.
    pub fn moved(&self) -> bool {
        match (self.recorded, self.checked_out) {
            (Some(recorded), Some(checked_out)) => recorded != checked_out,
            _ => false,
        }
    }
}

pub struct Repo {
    inner: gix::Repository,
    options: Options,
}

impl Repo {
    /// Open the repository at `path`, or the one containing it.
    pub fn open(path: &Path) -> Result<Self, Error> {
        // The search upwards finding nothing is its own error, somewhere in
        // the chain gix reports. One found but not trusted, or one that could
        // not be read, is reported as what it is.
        let inner = gix::discover(path).map_err(|e| {
            use gix::discover::upwards::Error as Search;
            let found_none = matches!(
                e.downcast_any_ref::<Search>(),
                Some(
                    Search::NoGitRepository { .. }
                        | Search::NoGitRepositoryWithinCeiling { .. }
                        | Search::NoGitRepositoryWithinFs { .. }
                )
            );
            if found_none {
                Error::NotARepository(path.to_owned())
            } else {
                Error::Open(Box::new(e))
            }
        })?;

        Ok(Self {
            inner,
            options: Options::default(),
        })
    }

    /// Read this repository with different choices from here on.
    pub fn set_options(&mut self, options: Options) {
        self.options = options;
    }

    pub fn options(&self) -> Options {
        self.options
    }

    /// The working tree root, or `None` for a bare repository.
    pub fn workdir(&self) -> Option<&Path> {
        self.inner.workdir()
    }

    /// Where the repository keeps its own files.
    ///
    /// Usually `<workdir>/.git`, but not always: a linked worktree's is under
    /// the main repository's `.git/worktrees/`, and a bare repository has no
    /// working tree for it to be under at all. Anything that wants to tell
    /// git's own writes from the user's has to ask rather than assume.
    pub fn git_dir(&self) -> &Path {
        self.inner.git_dir()
    }

    pub fn head(&self) -> Result<Head, Error> {
        let head = self.inner.head().map_err(|e| Error::Refs(e.to_string()))?;

        Ok(Head {
            branch: head.referent_name().map(|name| name.shorten().to_string()),
            target: head.id().map(|id| id.detach()),
        })
    }

    /// Every submodule `.gitmodules` names, sorted by path.
    ///
    /// A repository with no `.gitmodules` has none, which is not an error — it
    /// is the ordinary case.
    pub fn submodules(&self) -> Result<Vec<SubmoduleEntry>, Error> {
        let Some(found) = self
            .inner
            .submodules()
            .map_err(|e| Error::Submodules(e.to_string()))?
        else {
            return Ok(Vec::new());
        };

        let mut out: Vec<SubmoduleEntry> = found
            .map(|submodule| {
                let path = submodule
                    .path()
                    .map(|p| p.to_string())
                    .unwrap_or_else(|_| submodule.name().to_string());

                // Every one of these is read separately, and any of them can
                // fail on its own — a malformed url, a submodule removed from
                // the index but not from `.gitmodules`. None of those is a
                // reason to refuse to list the rest, so each falls back to "not
                // known" rather than to an error.
                let state = submodule.state().ok();
                let cloned = state.is_some_and(|s| s.repository_exists && s.worktree_checkout);

                SubmoduleEntry {
                    path,
                    url: submodule.url().ok().map(|u| u.to_bstring().to_string()),
                    recorded: submodule.index_id().ok().flatten(),
                    // Asked of the submodule itself rather than of the
                    // superproject: `index_id` and `head_id` are both what the
                    // *parent* records, and neither says where the checkout
                    // actually is.
                    //
                    // Only where there *is* a checkout. `git submodule deinit`
                    // removes the working tree but keeps the repository under
                    // `.git/modules`, so opening it still succeeds and still
                    // answers with a commit — one that names nothing on disk.
                    checked_out: cloned
                        .then(|| submodule.open().ok().flatten())
                        .flatten()
                        .and_then(|repo| {
                            // Detached inside the closure: the id borrows the
                            // repository, which does not outlive this call.
                            repo.head_id().ok().map(|id| id.detach())
                        }),
                    cloned,
                }
            })
            .collect();

        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// Every local branch, remote branch and tag, sorted by kind and then name.
    pub fn refs(&self) -> Result<Vec<RefEntry>, Error> {
        let platform = self
            .inner
            .references()
            .map_err(|e| Error::Refs(e.to_string()))?;
        let iter = platform.all().map_err(|e| Error::Refs(e.to_string()))?;

        let mut out = Vec::new();
        for reference in iter {
            let mut reference = match reference {
                Ok(r) => r,
                // A reference that races with a concurrent git command is not
                // worth failing the whole listing over.
                Err(_) => continue,
            };

            let name = reference.name();
            let kind = if name.as_bstr().starts_with(b"refs/heads/") {
                RefKind::LocalBranch
            } else if name.as_bstr().starts_with(b"refs/remotes/") {
                RefKind::RemoteBranch
            } else if name.as_bstr().starts_with(b"refs/tags/") {
                RefKind::Tag
            } else {
                continue;
            };
            let name = name.shorten().to_string();

            // Peeling resolves annotated tags down to the commit they describe,
            // and follows symbolic references.
            let Ok(target) = reference.peel_to_id() else {
                continue;
            };

            out.push(RefEntry {
                name,
                kind,
                target: target.detach(),
            });
        }

        out.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    /// Walk history from the refs `scope` names, newest first, stopping after
    /// `limit` commits — ids and parent links only.
    ///
    /// The walk starts from refs rather than just HEAD because a graph view is
    /// there to show branches that are *not* checked out — starting at HEAD
    /// would hide exactly the thing the user opened the app to look at.
    ///
    /// No message is decoded here, and that is the point: this is what a window
    /// waits on before it can draw anything, and it is two orders of magnitude
    /// cheaper than the same walk with the text. See [`Repo::details`].
    pub fn walk(&self, limit: usize, scope: Scope) -> Result<Vec<Commit>, Error> {
        self.walk_hiding(limit, scope, &BTreeSet::new())
    }

    /// [`Repo::walk`], without starting from any ref in `hidden` (by
    /// [`RefEntry::full_name`]).
    ///
    /// Like a [`Scope`], this takes roots away rather than commits: a hidden
    /// branch's commits that another branch also reaches are still drawn, and
    /// only what nothing else reaches goes. HEAD is a root whatever is hidden —
    /// what is checked out is never missing from the graph.
    pub fn walk_hiding(
        &self,
        limit: usize,
        scope: Scope,
        hidden: &BTreeSet<String>,
    ) -> Result<Vec<Commit>, Error> {
        let refs = visible(&self.refs()?, hidden);
        let tips = tips(&refs, self.head()?.target, scope);

        if tips.is_empty() {
            return Ok(Vec::new());
        }

        let walk = self
            .inner
            .rev_walk(tips)
            .sorting(gix::revision::walk::Sorting::ByCommitTime(
                gix::traverse::commit::simple::CommitTimeOrder::NewestFirst,
            ))
            .all()
            .map_err(|e| Error::Walk(e.to_string()))?;

        let mut out = Vec::new();
        for info in walk.take(limit) {
            let info = info.map_err(|e| Error::Walk(e.to_string()))?;
            out.push(Commit {
                id: info.id,
                parents: info.parent_ids.iter().copied().collect(),
                details: None,
            });
        }

        Ok(children_first(out))
    }

    /// Read the message and author of each of `ids`, in the order given.
    ///
    /// Batched rather than one at a time so the caller can trade latency
    /// against how soon a row on screen fills in: the cost is per commit, and
    /// the batch size is the caller's choice of chunk.
    pub fn details(&self, ids: &[ObjectId]) -> Result<Vec<Details>, Error> {
        ids.iter()
            .map(|id| {
                let object = self
                    .inner
                    .find_object(*id)
                    .map_err(|e| Error::Walk(e.to_string()))?;
                let commit = object
                    .try_to_commit_ref()
                    .map_err(|e| Error::Walk(e.to_string()))?;

                let message = commit.message();
                let author = commit.author().map_err(|e| Error::Walk(e.to_string()))?;

                Ok(Details {
                    summary: message.summary().to_string(),
                    body: message
                        .body
                        .map(|b| b.to_string().trim().to_owned())
                        .unwrap_or_default(),
                    author_name: author.name.to_string(),
                    author_email: author.email.to_string(),
                    time: author.seconds(),
                })
            })
            .collect()
    }

    /// Walk history and read every message, in one call.
    ///
    /// What a caller wants when it needs the whole thing anyway and has nothing
    /// to draw in the meantime. The app does not use it — it walks, draws, and
    /// fills in — but the tests do, and it is the definition the two-step path
    /// is checked against.
    pub fn history(&self, limit: usize, scope: Scope) -> Result<Vec<Commit>, Error> {
        let mut out = self.walk(limit, scope)?;
        let ids: Vec<ObjectId> = out.iter().map(|c| c.id).collect();

        for (commit, details) in out.iter_mut().zip(self.details(&ids)?) {
            commit.details = Some(details);
        }

        Ok(out)
    }

    /// The paths a commit changed, relative to its first parent, sorted by path.
    ///
    /// Comparing against the first parent is what makes a merge show what it
    /// brought in rather than everything that happened on both sides.
    pub fn changes(&self, id: ObjectId) -> Result<Vec<FileChange>, Error> {
        use gix::object::tree::diff::ChangeDetached as C;

        let (old, new) = self.trees(id)?;
        let changes = self
            .inner
            .diff_tree_to_tree(old.as_ref(), Some(&new), None)
            .map_err(|e| Error::Diff(e.to_string()))?;

        let mut out: Vec<FileChange> = changes
            .into_iter()
            .filter_map(|change| {
                let (path, kind) = match change {
                    // Every directory along a changed path is reported as
                    // changed in its own right. Those are not files anyone can
                    // open, and in a deep tree they outnumber the real entries.
                    C::Addition { entry_mode, .. }
                    | C::Deletion { entry_mode, .. }
                    | C::Modification { entry_mode, .. }
                    | C::Rewrite { entry_mode, .. }
                        if entry_mode.is_tree() =>
                    {
                        return None;
                    }
                    C::Addition { location, .. } => (location, ChangeKind::Added),
                    C::Deletion { location, .. } => (location, ChangeKind::Deleted),
                    C::Modification { location, .. } => (location, ChangeKind::Modified),
                    C::Rewrite {
                        location,
                        source_location,
                        ..
                    } => (
                        location,
                        ChangeKind::Renamed {
                            from: source_location.to_string(),
                        },
                    ),
                };
                Some(FileChange {
                    path: path.to_string(),
                    kind,
                    lines: None,
                })
            })
            .collect();

        // Counted here rather than by shelling out to `--numstat`: this is a
        // read, it is not the hot path gitoxide is there for, and `diff_blobs`
        // is the same code the diff pane draws from — so the number beside a
        // file and the picture behind it can never disagree.
        for change in &mut out {
            let before = match (&old, &change.kind) {
                (Some(old), ChangeKind::Renamed { from }) => self.blob_at(old, from)?,
                (Some(old), _) => self.blob_at(old, &change.path)?,
                (None, _) => None,
            };
            let after = self.blob_at(&new, &change.path)?;
            change.lines = count(&diff_blobs(None, before, after, 0));
        }

        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// Diff one path in a commit against its first parent.
    ///
    /// A path that the commit did not touch yields an empty diff rather than an
    /// error, so the caller can ask about any path without checking first.
    pub fn file_diff(&self, id: ObjectId, path: &str) -> Result<FileDiff, Error> {
        let (old, new) = self.trees(id)?;

        let before = old.map(|t| self.blob_at(&t, path)).transpose()?.flatten();
        let after = self.blob_at(&new, path)?;

        Ok(diff_blobs(
            Some(path),
            before,
            after,
            self.options.diff_context,
        ))
    }

    /// A commit's tree and its first parent's tree. The parent is `None` for a
    /// root commit, which diffs against nothing.
    fn trees(&self, id: ObjectId) -> Result<(Option<gix::Tree<'_>>, gix::Tree<'_>), Error> {
        let commit = self
            .inner
            .find_commit(id)
            .map_err(|e| Error::Diff(e.to_string()))?;
        let new = commit.tree().map_err(|e| Error::Diff(e.to_string()))?;

        let old = match commit.parent_ids().next() {
            Some(parent) => {
                let parent = self
                    .inner
                    .find_commit(parent.detach())
                    .map_err(|e| Error::Diff(e.to_string()))?;
                Some(parent.tree().map_err(|e| Error::Diff(e.to_string()))?)
            }
            None => None,
        };

        Ok((old, new))
    }

    /// Contents of `path` in `tree`, or `None` if it is absent.
    ///
    /// A submodule is a pointer to a commit in *another* repository, so there
    /// is nothing here to read for it — asking the object database is what
    /// left a commit that moved one stuck on "could not be found". It reads as
    /// git's own diffs write it, `Subproject commit <id>`, which is what makes
    /// moving one show as the one line that changed.
    fn blob_at(&self, tree: &gix::Tree<'_>, path: &str) -> Result<Option<Vec<u8>>, Error> {
        let Ok(Some(entry)) = tree.clone().peel_to_entry_by_path(path) else {
            return Ok(None);
        };
        if entry.mode().is_commit() {
            return Ok(Some(
                format!(
                    "Subproject commit {}
",
                    entry.object_id()
                )
                .into_bytes(),
            ));
        }
        let object = entry.object().map_err(|e| Error::Diff(e.to_string()))?;
        if object.kind != gix::object::Kind::Blob {
            return Ok(None);
        }

        Ok(Some(object.data.clone()))
    }
}

/// `commits` in the order they came, except that none is before a child of
/// its that is also listed.
///
/// Newest first is the order the walk is asked for, and between two
/// branches' tips made in the same second it has nothing to go by: a rebase
/// or a script makes whole runs of commits in one second, and the parent of
/// one tip could come out above it. Everything that newest first does
/// decide is kept: an order that already has every child above its parents
/// comes back as it was. Kahn's sort, always taking the earliest commit that
/// is free to go.
fn children_first(commits: Vec<Commit>) -> Vec<Commit> {
    use std::cmp::Reverse;
    use std::collections::{BinaryHeap, HashMap};

    let row: HashMap<ObjectId, usize> =
        commits.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    // How many of each commit's children are still to be placed.
    let mut waiting = vec![0usize; commits.len()];
    for commit in &commits {
        for parent in &commit.parents {
            if let Some(&p) = row.get(parent) {
                waiting[p] += 1;
            }
        }
    }
    let mut free: BinaryHeap<Reverse<usize>> = (0..commits.len())
        .filter(|&i| waiting[i] == 0)
        .map(Reverse)
        .collect();
    let mut order = Vec::with_capacity(commits.len());
    while let Some(Reverse(i)) = free.pop() {
        order.push(i);
        for parent in &commits[i].parents {
            if let Some(&p) = row.get(parent) {
                waiting[p] -= 1;
                if waiting[p] == 0 {
                    free.push(Reverse(p));
                }
            }
        }
    }
    if order.iter().enumerate().all(|(at, &i)| at == i) {
        return commits;
    }
    let mut slots: Vec<Option<Commit>> = commits.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
}

/// Diff two versions of a file, either of which may be absent.
///
/// A path missing from both sides is not an error: callers ask about paths they
/// have not checked, and an empty diff is the honest answer.
/// How many lines a rendered diff adds and removes. `None` for a binary file,
/// which has no lines to count.
fn count(diff: &FileDiff) -> Option<Lines> {
    if diff.binary {
        return None;
    }

    Some(Lines {
        added: diff
            .lines
            .iter()
            .filter(|l| matches!(l, DiffLine::Added { .. }))
            .count() as u32,
        removed: diff
            .lines
            .iter()
            .filter(|l| matches!(l, DiffLine::Removed { .. }))
            .count() as u32,
    })
}

/// Diff two versions of a file. `path`, where given, is what the hunk headers
/// name the enclosing function by; a diff only counted has no headers to fill.
fn diff_blobs(
    path: Option<&str>,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
    context: u32,
) -> FileDiff {
    let (before, after) = match (before, after) {
        (None, None) => return FileDiff::default(),
        (a, b) => (a.unwrap_or_default(), b.unwrap_or_default()),
    };
    if before == after {
        return FileDiff::default();
    }

    // git's own heuristic: a NUL byte anywhere means "do not try to render this
    // as text".
    if before.contains(&0) || after.contains(&0) {
        return FileDiff {
            lines: Vec::new(),
            binary: true,
        };
    }

    FileDiff {
        lines: unified(path, &before, &after, context),
        binary: false,
    }
}

/// Render a unified diff, keeping `context` lines either side of each change
/// and a `@@` header wherever content was skipped, naming the function the
/// hunk is in where `path` is given and one can be found.
fn unified(path: Option<&str>, before: &[u8], after: &[u8], context_lines: u32) -> Vec<DiffLine> {
    use gix::diff::blob::{Algorithm, Diff, InternedInput, Token, sources::byte_lines};

    let input = InternedInput::new(byte_lines(before), byte_lines(after));
    let diff = Diff::compute(Algorithm::Histogram, &input);

    let text = |token: Token| -> String {
        String::from_utf8_lossy(input.interner[token])
            .trim_end_matches(['\r', '\n'])
            .to_string()
    };

    // Searched on the old side, as git does: that is where the hunk's header
    // positions are counted.
    let old_text = path.map(|_| String::from_utf8_lossy(before));
    let old_lines: Vec<&str> = old_text
        .as_deref()
        .map(|t| t.lines().collect())
        .unwrap_or_default();

    let mut out = Vec::new();
    let mut cursor = 0u32; // next unemitted line on the "before" side
    // How far the new side has drifted from the old. A context line's old
    // position plus this is where the same line sits after the change.
    let mut drift: i64 = 0;

    let context = |line: u32, drift: i64, text: String| DiffLine::Context {
        old: line + 1,
        new: (i64::from(line) + drift + 1) as u32,
        text,
    };

    let hunks: Vec<_> = diff.hunks().collect();
    for (i, hunk) in hunks.iter().enumerate() {
        let leading = hunk.before.start.saturating_sub(context_lines);
        if leading > cursor || out.is_empty() && leading > 0 {
            let section = path
                .and_then(|path| funcname::enclosing(path, &old_lines, leading as usize))
                .map(|name| format!(" {name}"))
                .unwrap_or_default();
            out.push(DiffLine::Hunk(format!(
                "@@ -{},{} +{},{} @@{section}",
                hunk.before.start + 1,
                hunk.before.len(),
                hunk.after.start + 1,
                hunk.after.len(),
            )));
        }

        for line in leading.max(cursor)..hunk.before.start {
            out.push(context(line, drift, text(input.before[line as usize])));
        }
        for line in hunk.before.clone() {
            out.push(DiffLine::Removed {
                old: line + 1,
                text: text(input.before[line as usize]),
            });
        }
        for line in hunk.after.clone() {
            out.push(DiffLine::Added {
                new: line + 1,
                text: text(input.after[line as usize]),
            });
        }

        // Everything below this hunk shifts on the new side by however much the
        // hunk grew or shrank.
        drift += hunk.after.len() as i64 - hunk.before.len() as i64;

        // Trailing context, bounded by the start of whatever comes next.
        // A change closer than that is the next hunk's, and its own lines.
        let next = hunks
            .get(i + 1)
            .map_or(input.before.len() as u32, |h| h.before.start);
        let trailing = (hunk.before.end + context_lines).min(next);
        for line in hunk.before.end..trailing {
            out.push(context(line, drift, text(input.before[line as usize])));
        }
        cursor = trailing;
    }

    out
}

#[cfg(test)]
mod remote_names {
    use super::remote_of;

    fn remotes(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn a_branch_is_named_without_the_remote_it_is_on() {
        assert_eq!(
            remote_of("origin/main", &remotes(&["origin"])),
            ("origin", "main")
        );
    }

    /// Only the remote's name comes off. A branch with slashes in it keeps
    /// every one of them — `feature/x` is the name someone will retype.
    #[test]
    fn only_the_remotes_own_name_is_stripped() {
        assert_eq!(
            remote_of("origin/feature/x", &remotes(&["origin"])),
            ("origin", "feature/x")
        );
    }

    /// A slash is legal in a remote's name too, so the longest one that fits
    /// is the one that meant it.
    #[test]
    fn the_longest_remote_that_fits_is_the_one_it_belongs_to() {
        assert_eq!(
            remote_of("origin/mirror/main", &remotes(&["origin", "origin/mirror"])),
            ("origin/mirror", "main")
        );
    }

    /// A remote removed in a terminal without pruning leaves its branches
    /// behind. They are still shown, under the name they carry.
    #[test]
    fn a_ref_from_a_remote_that_is_gone_is_grouped_by_what_it_says() {
        assert_eq!(
            remote_of("gone/main", &remotes(&["origin"])),
            ("gone", "main")
        );
    }

    #[test]
    fn a_ref_with_no_remote_in_it_is_its_own_group() {
        assert_eq!(remote_of("odd", &remotes(&["origin"])), ("odd", "odd"));
    }

    /// The prefix has to end at a slash: `originals/main` is not `origin`'s.
    #[test]
    fn a_remote_that_merely_starts_the_name_is_not_a_match() {
        assert_eq!(
            remote_of("originals/main", &remotes(&["origin"])),
            ("originals", "main")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A distinguishable object id, without needing a repository to make one.
    fn oid(n: u8) -> ObjectId {
        ObjectId::from_hex(format!("{:02x}", n).repeat(20).as_bytes()).expect("40 hex digits")
    }

    fn entry(name: &str, kind: RefKind, at: ObjectId) -> RefEntry {
        RefEntry {
            name: name.into(),
            kind,
            target: at,
        }
    }

    fn repo() -> Vec<RefEntry> {
        vec![
            entry("main", RefKind::LocalBranch, oid(1)),
            entry("feature", RefKind::LocalBranch, oid(2)),
            entry("origin/main", RefKind::RemoteBranch, oid(3)),
            entry("v1.0.0", RefKind::Tag, oid(4)),
        ]
    }

    #[test]
    fn all_walks_from_every_ref() {
        let tips = tips(&repo(), Some(oid(1)), Scope::All);

        for n in 1..=4 {
            assert!(tips.contains(&oid(n)), "{n} was left out of All");
        }
    }

    #[test]
    fn local_leaves_out_the_remote_branches() {
        let tips = tips(&repo(), Some(oid(1)), Scope::Local);

        assert!(tips.contains(&oid(1)));
        assert!(tips.contains(&oid(2)));
        assert!(
            !tips.contains(&oid(3)),
            "a remote branch was walked as local"
        );
    }

    /// The whole point of Remote is "what is on the server", so the local
    /// checkout is not part of the answer.
    #[test]
    fn remote_leaves_out_the_local_branches_and_head() {
        let tips = tips(&repo(), Some(oid(9)), Scope::Remote);

        assert_eq!(tips, vec![oid(3)]);
    }

    /// A tag is a marker on a line of development, not a line of development.
    /// It is walked under All, which is what All is for.
    #[test]
    fn a_tag_is_only_a_tip_under_all() {
        assert!(tips(&repo(), None, Scope::All).contains(&oid(4)));
        assert!(!tips(&repo(), None, Scope::Local).contains(&oid(4)));
        assert!(!tips(&repo(), None, Scope::Remote).contains(&oid(4)));
    }

    /// A detached HEAD is the one line of development with no branch on it.
    /// Dropping it would leave Local showing everything except where the user
    /// actually is.
    #[test]
    fn a_detached_head_is_local() {
        let tips = tips(&[], Some(oid(7)), Scope::Local);

        assert_eq!(tips, vec![oid(7)]);
    }

    #[test]
    fn two_refs_on_one_commit_are_one_tip() {
        let refs = vec![
            entry("main", RefKind::LocalBranch, oid(1)),
            entry("release", RefKind::LocalBranch, oid(1)),
        ];

        assert_eq!(tips(&refs, Some(oid(1)), Scope::Local), vec![oid(1)]);
    }

    /// Not an error, and not everything either: a repository with no remote
    /// has nothing to show under Remote, and saying so is the honest answer.
    #[test]
    fn a_repository_with_no_remote_has_no_remote_tips() {
        let refs = vec![entry("main", RefKind::LocalBranch, oid(1))];

        assert!(tips(&refs, Some(oid(1)), Scope::Remote).is_empty());
    }

    fn hiding(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn a_ref_is_remembered_by_its_full_name() {
        assert_eq!(repo()[0].full_name(), "refs/heads/main");
        assert_eq!(repo()[2].full_name(), "refs/remotes/origin/main");
        assert_eq!(repo()[3].full_name(), "refs/tags/v1.0.0");
    }

    #[test]
    fn a_hidden_ref_is_not_a_root() {
        let shown = visible(&repo(), &hiding(&["refs/heads/feature"]));
        let names: Vec<&str> = shown.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["main", "origin/main", "v1.0.0"]);
    }

    #[test]
    fn a_branch_and_a_tag_of_one_name_are_hidden_apart() {
        let refs = vec![
            entry("v2", RefKind::LocalBranch, oid(1)),
            entry("v2", RefKind::Tag, oid(2)),
        ];
        let shown = visible(&refs, &hiding(&["refs/tags/v2"]));
        assert_eq!(shown, vec![entry("v2", RefKind::LocalBranch, oid(1))]);
    }

    /// `origin/HEAD` would otherwise keep a hidden `origin/main` in the graph.
    #[test]
    fn a_remote_head_goes_with_the_hidden_branch_it_points_at() {
        let refs = vec![
            entry("origin/HEAD", RefKind::RemoteBranch, oid(3)),
            entry("origin/main", RefKind::RemoteBranch, oid(3)),
            entry("origin/next", RefKind::RemoteBranch, oid(5)),
        ];

        let shown = visible(&refs, &hiding(&["refs/remotes/origin/main"]));
        let names: Vec<&str> = shown.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["origin/next"]);

        let shown = visible(&refs, &hiding(&["refs/remotes/origin/next"]));
        assert!(
            shown.iter().any(|r| r.name == "origin/HEAD"),
            "it stays while what it points at is shown"
        );
    }
}
