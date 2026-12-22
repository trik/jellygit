//! The write path: what is in the working tree, and changing it.
//!
//! Everything that *mutates* a repository runs the `git` binary rather than
//! reimplementing the operation. That is a deliberate trade: shelling out
//! inherits credential helpers, hooks, filters, `.gitattributes`, submodule
//! configuration and every other thing a user has already set up, and it means
//! jellygit and the terminal in the next window can never disagree about what
//! `git commit` means. Reads stay on gitoxide, where the speed actually
//! matters.
//!
//! Reading the *status* of the working tree is shelled out too, even though it
//! is nominally a read. It has to agree exactly with the writes above it — the
//! same ignore rules, the same rename detection, the same index — and it is not
//! on the hot path this project exists to fix. Blobs, trees and history stay
//! with gitoxide.

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::{Error, FileDiff, ObjectId, Repo, diff_blobs};

/// What a pull did, or found it could not do on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pulled {
    /// Nothing came down that the branch does not already contain.
    UpToDate,
    /// The branch had not moved, so it was moved to the fetched tip. No commit
    /// was written.
    FastForwarded { to: ObjectId },
    /// Both sides have commits the other does not. Nothing was written.
    Diverged {
        /// The fetched tip, to hand back to [`Repo::integrate`].
        onto: ObjectId,
        /// Commits on this branch that `onto` does not have.
        ahead: usize,
        /// Commits `onto` has that this branch does not.
        behind: usize,
    },
}

/// What a push did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pushed {
    Done,
    /// The remote's branch has commits this one does not, and they have been
    /// fetched: replacing them is a force push, and the user's call.
    Rejected,
    /// The remote's branch has moved since it was last fetched, so what a
    /// force push would throw away has never been seen here. Nothing was
    /// written.
    Stale,
}

/// How to reconcile a branch that has diverged from what was fetched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Integrate {
    /// Replay this branch's commits on top of the fetched tip, leaving the
    /// history linear.
    Rebase,
    /// Join the two with a merge commit, leaving both sides as they were.
    Merge,
}

/// Whether something that applies commits ran to the end or stopped for the
/// user: an integration, a revert or a cherry-pick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Integrated {
    Done,
    /// It collided, and git is waiting on the conflicts being resolved.
    Stopped,
}

/// How much a reset takes back with the branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
    /// The branch only. Everything it had stays staged, ready to be committed
    /// again — which is how a run of commits is squashed into one.
    Soft,
    /// The branch and the index. The work stays in the working tree, unstaged.
    /// git's own default.
    Mixed,
    /// The branch, the index and the working tree. The only one of the three
    /// that destroys work, and the only one worth asking about.
    Hard,
}

/// How one side of a path changed: `HEAD` against the index, or the index
/// against the file on disk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileStatus {
    #[default]
    Unmodified,
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    /// A file became a symlink, or the other way round.
    TypeChanged,
    /// Present on disk and unknown to git. Only ever the working-tree side.
    Untracked,
}

impl FileStatus {
    /// Map a porcelain status letter. `.` means "nothing happened on this side".
    fn from_code(code: u8) -> Self {
        match code {
            b'A' => FileStatus::Added,
            b'D' => FileStatus::Deleted,
            b'R' => FileStatus::Renamed,
            b'C' => FileStatus::Copied,
            b'T' => FileStatus::TypeChanged,
            // `M` is modified; `U` only appears on an unmerged path, where both
            // sides touched the file and the entry carries `conflicted` anyway.
            b'M' | b'U' => FileStatus::Modified,
            _ => FileStatus::Unmodified,
        }
    }

    /// The single letter a file list puts in its status column.
    pub fn letter(self) -> Option<char> {
        match self {
            FileStatus::Unmodified => None,
            FileStatus::Added => Some('A'),
            FileStatus::Modified => Some('M'),
            FileStatus::Deleted => Some('D'),
            FileStatus::Renamed => Some('R'),
            FileStatus::Copied => Some('C'),
            FileStatus::TypeChanged => Some('T'),
            FileStatus::Untracked => Some('A'),
        }
    }
}

/// What a submodule's own working tree is doing, out of porcelain v2's `sub`
/// field.
///
/// A submodule is one entry in the superproject's status, and collapsing it to
/// a plain `M` loses the distinction that matters: *the pointer moved* and
/// *somebody left work in there* are different situations, and committing the
/// first when you meant the second records a commit that exists only on your
/// disk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Submodule {
    /// The commit it is checked out at is not the one the superproject records.
    /// This is the change a commit would capture.
    pub commit_changed: bool,
    /// Tracked files inside it have been edited. A commit here records nothing
    /// of them — they are the submodule's to commit.
    pub modified: bool,
    /// It has untracked files inside it.
    pub untracked: bool,
}

impl Submodule {
    /// Read the four-character `sub` field: `N...` for an ordinary path, or
    /// `S<C><M><U>` for a submodule.
    ///
    /// `None` where the path is not a submodule at all, which is every entry in
    /// a repository that has none.
    fn from_field(field: &[u8]) -> Option<Self> {
        match field {
            [b'S', commit, modified, untracked] => Some(Self {
                commit_changed: *commit == b'C',
                modified: *modified == b'M',
                untracked: *untracked == b'U',
            }),
            _ => None,
        }
    }

    /// Whether it has anything in it that a commit in the superproject will not
    /// record — the reason to go and look inside.
    pub fn dirty(self) -> bool {
        self.modified || self.untracked
    }
}

/// How many lines a change added and removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub added: u32,
    pub removed: u32,
}

/// One path in the working tree, with both halves of its state.
///
/// A path can be in both halves at once — staged one way and edited again
/// since — which is why the two sides are kept apart rather than collapsed into
/// a single status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusEntry {
    pub path: String,
    /// `HEAD` → index: what committing right now would record.
    pub index: FileStatus,
    /// Index → working tree: what committing right now would leave behind.
    pub worktree: FileStatus,
    /// Where a rename or copy came from.
    pub from: Option<String>,
    /// The path is unmerged and has to be resolved before it can be committed.
    pub conflicted: bool,
    /// Lines each side changed, where there is a number to give: `None` for a
    /// binary file, for a side with nothing on it, and for a file too large or
    /// too numerous to be worth reading.
    pub index_lines: Option<Lines>,
    pub worktree_lines: Option<Lines>,
    /// Set where this path is a submodule rather than a file, with what its own
    /// working tree is doing.
    pub submodule: Option<Submodule>,
}

/// The working tree, as the commit screen sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Every changed path, sorted, each appearing exactly once.
    pub entries: Vec<StatusEntry>,
}

impl Status {
    /// What a commit would contain. Unmerged paths are excluded — git will not
    /// commit them, and neither should the button.
    pub fn staged(&self) -> impl Iterator<Item = &StatusEntry> {
        self.entries
            .iter()
            .filter(|e| e.index != FileStatus::Unmodified && !e.conflicted)
    }

    /// What a commit would leave behind, conflicts included: both are things
    /// the user still has to deal with.
    pub fn unstaged(&self) -> impl Iterator<Item = &StatusEntry> {
        self.entries
            .iter()
            .filter(|e| e.worktree != FileStatus::Unmodified || e.conflicted)
    }

    pub fn conflicts(&self) -> impl Iterator<Item = &StatusEntry> {
        self.entries.iter().filter(|e| e.conflicted)
    }

    pub fn has_conflicts(&self) -> bool {
        self.conflicts().next().is_some()
    }

    pub fn is_clean(&self) -> bool {
        self.entries.is_empty()
    }
}

impl Repo {
    /// Everything git considers changed, from `git status --porcelain=v2`.
    pub fn status(&self) -> Result<Status, Error> {
        // `--untracked-files=all` lists the files inside an untracked directory
        // rather than collapsing them into `dir/`. Collapsed entries cannot be
        // staged or diffed individually, which is most of what this screen is
        // for — but on a repository with a huge untracked tree, listing every
        // file in it is what the refresh spends its time on, so it can be
        // turned off. `--no-optional-locks` keeps a background refresh from
        // fighting with a git command the user is running in a terminal.
        //
        // The status and the two line counts are three git runs that do not
        // depend on each other, so they are started together and waited on
        // after: starting a process is most of what each one costs on some
        // machines, and paying that three times in a row was most of a
        // refresh.
        let status = self.spawn(&self.status_args())?;
        let staged = self.spawn(&numstat_args(true))?;
        let worktree = self.spawn(&numstat_args(false))?;

        let mut entries = parse_status(&status.finish()?);
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        let staged = parse_numstat(&String::from_utf8_lossy(&staged.finish()?));
        let worktree = parse_numstat(&String::from_utf8_lossy(&worktree.finish()?));
        self.count_lines(&mut entries, &staged, &worktree);

        Ok(Status { entries })
    }

    /// [`Repo::status`] and [`Repo::stashes`] together, as a refresh wants
    /// them, with the stash list's git run started alongside the status's.
    pub fn status_and_stashes(&self) -> Result<(Status, Vec<crate::Stash>), Error> {
        let stashes = self.spawn(&crate::stash::LIST)?;
        let status = self.status()?;
        let stashes = crate::stash::parse(&String::from_utf8_lossy(&stashes.finish()?));
        Ok((status, stashes))
    }

    /// What is changed, without the line counts: which files, and how. Enough
    /// to decide what to do with a path, at a third of the git runs.
    fn entries(&self) -> Result<Vec<StatusEntry>, Error> {
        Ok(parse_status(&self.git_bytes(&self.status_args())?))
    }

    /// `--ignore-submodules=dirty`: the status is this repository's own
    /// changes. A submodule whose pointer moved is one of them — it is the
    /// change a commit here records — but whether one has edits *inside* it is
    /// its own business, and finding out is a git run inside every submodule:
    /// on a repository with a dozen, most of what a refresh cost. That state
    /// is [`Repo::submodule_states`], asked for separately so that it never
    /// holds up the working tree.
    fn status_args(&self) -> [&'static str; 7] {
        let untracked = if self.options().untracked_all {
            "--untracked-files=all"
        } else {
            "--untracked-files=normal"
        };
        [
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            untracked,
            "--renames",
            "--ignore-submodules=dirty",
        ]
    }

    /// What is going on inside each submodule at `paths`: whether its pointer
    /// moved, and whether it has changes of its own. Submodules with nothing
    /// to report are left out.
    ///
    /// A status limited to those paths, so git looks inside them and nowhere
    /// else. Empty `paths` asks nothing — an unlimited status would be the
    /// whole working tree.
    pub fn submodule_states(&self, paths: &[String]) -> Result<HashMap<String, Submodule>, Error> {
        if paths.is_empty() {
            return Ok(HashMap::new());
        }
        let mut args = vec![
            "--no-optional-locks".to_owned(),
            "status".to_owned(),
            "--porcelain=v2".to_owned(),
            "-z".to_owned(),
            "--".to_owned(),
        ];
        args.extend(paths.iter().map(pathspec));
        Ok(parse_status(&self.git_bytes(&args)?)
            .into_iter()
            .filter_map(|e| Some((e.path, e.submodule?)))
            .collect())
    }

    /// Clone each submodule at `paths` that is not cloned yet, and check every
    /// one out at the commit this repository records, theirs too:
    /// `git submodule update --init --recursive`. Empty `paths` means all.
    pub fn submodule_update(&self, paths: &[String]) -> Result<(), Error> {
        self.submodule(&["update", "--init", "--recursive"], paths)
    }

    /// Move the submodules at `paths` to the tip of the branch each tracks on
    /// its remote, fetching it first: `git submodule update --remote`. That
    /// moves them away from what this repository records, which then shows as
    /// a change here to commit. Empty `paths` means all.
    pub fn submodule_update_remote(&self, paths: &[String]) -> Result<(), Error> {
        self.submodule(&["update", "--init", "--recursive", "--remote"], paths)
    }

    /// Copy each submodule's URL from `.gitmodules` into its configuration,
    /// after the URL there changed: `git submodule sync --recursive`.
    pub fn submodule_sync(&self, paths: &[String]) -> Result<(), Error> {
        self.submodule(&["sync", "--recursive"], paths)
    }

    /// Take away the checkout of the submodules at `paths`, leaving them listed
    /// but not cloned: `git submodule deinit`. git refuses one with changes of
    /// its own, unless `force`, which throws them away.
    pub fn submodule_deinit(&self, paths: &[String], force: bool) -> Result<(), Error> {
        let mut args = vec!["deinit"];
        if force {
            args.push("--force");
        }
        if paths.is_empty() {
            args.push("--all");
        }
        self.submodule(&args, paths)
    }

    /// `git submodule <args> -- <paths>`. Paths as given, not as pathspecs:
    /// `git submodule` matches them itself.
    fn submodule(&self, args: &[&str], paths: &[String]) -> Result<(), Error> {
        let mut all: Vec<String> = std::iter::once("submodule")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        all.push("--".to_owned());
        all.extend(paths.iter().cloned());
        self.git(&all)?;
        Ok(())
    }

    /// Fill in each entry's line counts.
    ///
    /// The tracked side comes from `--numstat`, for the same reason the status
    /// does: it has to agree exactly with what the diff pane and the commit
    /// will do. Untracked files are counted here instead, because `git diff`
    /// says nothing about a file it does not know — and a row with no count
    /// beside rows that have one reads as broken rather than as new.
    fn count_lines(
        &self,
        entries: &mut [StatusEntry],
        staged: &HashMap<String, Option<Lines>>,
        worktree: &HashMap<String, Option<Lines>>,
    ) {
        let untracked = entries
            .iter()
            .filter(|e| e.worktree == FileStatus::Untracked)
            .count();
        let count_untracked = untracked <= self.options().countable_untracked;

        for entry in entries {
            entry.index_lines = staged.get(&entry.path).copied().flatten();
            entry.worktree_lines = if entry.worktree == FileStatus::Untracked {
                count_untracked
                    .then(|| self.count_new(&entry.path))
                    .flatten()
            } else {
                worktree.get(&entry.path).copied().flatten()
            };
        }
    }

    /// A file git has never seen is entirely added, so its line count is its
    /// length. Binary detection follows git's own rule: a NUL byte near the
    /// start means it is not text.
    fn count_new(&self, path: &str) -> Option<Lines> {
        let at = self.workdir()?.join(path);
        if std::fs::metadata(&at).ok()?.len() > self.options().countable_bytes {
            return None;
        }
        let bytes = std::fs::read(&at).ok()?;
        if bytes[..bytes.len().min(8000)].contains(&0) {
            return None;
        }

        // A last line with no newline after it is still a line.
        let mut added = bytes.iter().filter(|b| **b == b'\n').count() as u32;
        if !bytes.is_empty() && !bytes.ends_with(b"\n") {
            added += 1;
        }

        Some(Lines { added, removed: 0 })
    }

    /// Stage `paths` exactly as given, deletions included.
    pub fn stage(&self, paths: &[impl AsRef<str>]) -> Result<(), Error> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut args = vec!["add".to_owned(), "--all".to_owned(), "--".to_owned()];
        args.extend(paths.iter().map(pathspec));
        self.git(&args)?;
        Ok(())
    }

    /// Stage the whole working tree.
    pub fn stage_all(&self) -> Result<(), Error> {
        self.git(&["add", "--all"])?;
        Ok(())
    }

    /// Take `paths` back out of the index, leaving the files alone.
    pub fn unstage(&self, paths: &[impl AsRef<str>]) -> Result<(), Error> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut args = if self.head()?.target.is_some() {
            vec!["reset".to_owned(), "--quiet".to_owned(), "HEAD".to_owned()]
        } else {
            // Nothing to reset *to* before the first commit, so drop the entry
            // from the index instead. `--cached` keeps the file on disk.
            vec![
                "rm".to_owned(),
                "--cached".to_owned(),
                "--force".to_owned(),
                "--quiet".to_owned(),
                "-r".to_owned(),
            ]
        };
        args.push("--".to_owned());
        args.extend(paths.iter().map(pathspec));
        self.git(&args)?;
        Ok(())
    }

    /// Empty the index back to `HEAD`, leaving the working tree alone.
    pub fn unstage_all(&self) -> Result<(), Error> {
        if self.head()?.target.is_some() {
            self.git(&["reset", "--quiet", "--mixed", "HEAD"])?;
        } else {
            self.git(&["read-tree", "--empty"])?;
        }
        Ok(())
    }

    /// Throw away the changes to `paths`, staged and unstaged alike.
    ///
    /// This destroys work that is in no commit. Everything above it should ask
    /// first.
    pub fn discard(&self, paths: &[impl AsRef<str>]) -> Result<(), Error> {
        let entries = self.entries()?;
        let born = self.head()?.target.is_some();

        let (mut untracked, mut added, mut tracked) = (Vec::new(), Vec::new(), Vec::new());
        for path in paths {
            let path = path.as_ref();
            let entry = entries.iter().find(|e| e.path == path);
            match entry {
                Some(e) if e.worktree == FileStatus::Untracked => untracked.push(path),
                // A file that only exists in the index has nothing in `HEAD` to
                // be restored from; removing it is the way back.
                Some(e) if e.index == FileStatus::Added || !born => added.push(path),
                _ => tracked.push(path),
            }
        }

        for path in untracked {
            let at = self.workdir().ok_or(Error::Bare)?.join(path);
            match std::fs::remove_file(&at) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) if at.is_dir() => {
                    let _ = e;
                    std::fs::remove_dir_all(&at)?;
                }
                Err(e) => return Err(e.into()),
            }
        }

        if !added.is_empty() {
            let mut args = vec![
                "rm".to_owned(),
                "--force".to_owned(),
                "--quiet".to_owned(),
                "--".to_owned(),
            ];
            args.extend(added.iter().map(pathspec));
            self.git(&args)?;
        }

        if !tracked.is_empty() {
            let mut args = vec![
                "restore".to_owned(),
                "--source=HEAD".to_owned(),
                "--staged".to_owned(),
                "--worktree".to_owned(),
                "--".to_owned(),
            ];
            args.extend(tracked.iter().map(pathspec));
            self.git(&args)?;
        }

        Ok(())
    }

    /// Commit what is staged, and return the commit that was written.
    ///
    /// `body` is passed as its own `-m`, so git puts the blank line between the
    /// two that every tool downstream expects.
    pub fn commit(&self, summary: &str, body: &str) -> Result<ObjectId, Error> {
        let summary = summary.trim();
        if summary.is_empty() {
            return Err(Error::EmptySummary);
        }
        if self.status()?.staged().next().is_none() {
            return Err(Error::NothingStaged);
        }

        let mut args = vec![
            "commit".to_owned(),
            "--quiet".to_owned(),
            "-m".to_owned(),
            summary.to_owned(),
        ];
        let body = body.trim();
        if !body.is_empty() {
            args.push("-m".to_owned());
            args.push(body.to_owned());
        }
        self.git(&args)?;

        self.rev_parse("HEAD")
    }

    /// Replace the last commit with one carrying this message and whatever is
    /// staged now.
    ///
    /// Nothing needs to be staged: rewording on its own is a normal thing to
    /// want, and refusing it would mean reaching for the terminal. The original
    /// author is kept — git's default, and the right one, since rewording
    /// somebody else's commit must not quietly claim it.
    ///
    /// This rewrites history. A commit that has been pushed will need a forced
    /// push afterwards, which is the caller's problem to warn about.
    pub fn amend(&self, summary: &str, body: &str) -> Result<ObjectId, Error> {
        let summary = summary.trim();
        if summary.is_empty() {
            return Err(Error::EmptySummary);
        }
        if self.head()?.target.is_none() {
            return Err(Error::NothingToAmend);
        }

        let mut args = vec![
            "commit".to_owned(),
            "--amend".to_owned(),
            "--quiet".to_owned(),
            // Amending a commit that changed nothing is how a reword works.
            "--allow-empty".to_owned(),
            "-m".to_owned(),
            summary.to_owned(),
        ];
        let body = body.trim();
        if !body.is_empty() {
            args.push("-m".to_owned());
            args.push(body.to_owned());
        }
        self.git(&args)?;

        self.rev_parse("HEAD")
    }

    /// Give `id` a new message, keeping everything else about it: its tree,
    /// its parents, its author and when it was written.
    ///
    /// Only for a commit on the checked-out branch — `HEAD` or behind it —
    /// because what moves is that branch. The new commit is written with
    /// `commit-tree`, so nothing is checked out and the working tree is not
    /// touched. `HEAD` itself then just moves; anything older has the commits
    /// after it replayed on top. Those carry the same trees they had, so the
    /// replay has nothing to collide over, and `--autostash` keeps work in
    /// progress out of its way. Should it stop all the same, it says so as any
    /// other replay does.
    pub fn reword(&self, id: ObjectId, summary: &str, body: &str) -> Result<Integrated, Error> {
        let summary = summary.trim();
        if summary.is_empty() {
            return Err(Error::EmptySummary);
        }
        let head = self.head()?.target.ok_or(Error::NotOnBranch)?;
        let old = id.to_string();
        if id != head
            && !self
                .output(&["merge-base", "--is-ancestor", old.as_str(), "HEAD"], None)?
                .status
                .success()
        {
            return Err(Error::NotOnBranch);
        }

        // `%ad` with `--date=raw` is the seconds and the zone, which is exactly
        // what `GIT_AUTHOR_DATE` takes back.
        let author = self.git(&[
            "log",
            "-1",
            "--format=%an%x00%ae%x00%ad",
            "--date=raw",
            &old,
        ])?;
        let mut fields = author.trim_end_matches(['\r', '\n']).split('\0');
        let (Some(name), Some(email), Some(date)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err(Error::Parse(format!(
                "the author of {old} read as {author:?}"
            )));
        };

        let tree = self.git(&["rev-parse", &format!("{old}^{{tree}}")])?;
        let parents: Vec<String> = self
            .inner
            .find_commit(id)
            .map_err(|e| Error::Walk(e.to_string()))?
            .parent_ids()
            .map(|p| p.to_string())
            .collect();

        let mut message = summary.to_owned();
        let body = body.trim();
        if !body.is_empty() {
            message.push_str("\n\n");
            message.push_str(body);
        }
        let mut args = vec!["commit-tree".to_owned(), tree.trim().to_owned()];
        for parent in &parents {
            args.push("-p".to_owned());
            args.push(parent.clone());
        }
        args.push("-m".to_owned());
        args.push(message);
        let out = self
            .command(&args, false)?
            .env("GIT_AUTHOR_NAME", name)
            .env("GIT_AUTHOR_EMAIL", email)
            .env("GIT_AUTHOR_DATE", date)
            .output()?;
        if !out.status.success() {
            return Err(failure(&args, &out));
        }
        let new = String::from_utf8_lossy(&out.stdout).trim().to_owned();

        if id == head {
            // Through `HEAD`, so the branch it is on moves with it; and only
            // from `old`, so a commit made meanwhile is not thrown away.
            self.git(&["update-ref", "-m", "reword", "HEAD", &new, &old])?;
            return Ok(Integrated::Done);
        }
        let args: Vec<String> = [
            "rebase",
            "--quiet",
            "--rebase-merges",
            "--autostash",
            "--onto",
            &new,
            &old,
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        self.stoppable(&args)
    }

    /// Create a branch at `start`, or at `HEAD`. It is not checked out.
    pub fn create_branch(&self, name: &str, start: Option<&str>) -> Result<(), Error> {
        let mut args = vec!["branch".to_owned(), name.to_owned()];
        if let Some(start) = start {
            args.push(start.to_owned());
        }
        self.git(&args)?;
        Ok(())
    }

    /// Check out a branch, tag or commit. A commit detaches `HEAD`.
    ///
    /// The submodules that were where the old checkout recorded them follow
    /// to where the new one does: see [`Followed`].
    pub fn checkout(&self, target: &str) -> Result<Followed, Error> {
        let in_step = self.submodules_in_step();
        // The trailing `--` settles the argument as a revision, so a branch
        // sharing its name with a file still checks out the branch.
        self.git(&["checkout", "--quiet", target, "--"])?;
        Ok(self.follow(&in_step))
    }

    /// Check out the remote-tracking branch `name` — `origin/topic` — as a
    /// branch of its own, as `git switch topic` does: the local `topic` if
    /// there is one, or a new `topic` tracking `name`. Checking out `name`
    /// itself would detach `HEAD`, which is never what picking a branch means.
    pub fn checkout_remote(&self, name: &str) -> Result<RemoteCheckout, Error> {
        let remotes = self.remotes()?;
        let branch = crate::remote_of(name, &remotes).1.to_owned();
        let created = self
            .inner
            .try_find_reference(format!("refs/heads/{branch}").as_str())
            .ok()
            .flatten()
            .is_none();
        let in_step = self.submodules_in_step();
        if created {
            self.git(&["checkout", "--quiet", "--track", "-b", &branch, name, "--"])?;
        } else {
            self.git(&["checkout", "--quiet", &branch, "--"])?;
        }
        Ok(RemoteCheckout {
            branch,
            created,
            followed: self.follow(&in_step),
        })
    }

    /// The cloned submodules checked out where the superproject records
    /// them, with that commit. The ones a checkout should take along: one
    /// checked out anywhere else was put there by someone, and stays.
    fn submodules_in_step(&self) -> Vec<(String, ObjectId)> {
        let cloned: Vec<(String, ObjectId)> = self
            .submodules()
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.cloned)
            .filter_map(|s| Some((s.path, s.checked_out?)))
            .collect();
        let paths: Vec<String> = cloned.iter().map(|(p, _)| p.clone()).collect();
        let recorded = self.gitlinks(&paths).unwrap_or_default();
        cloned
            .into_iter()
            .filter(|(path, at)| recorded.get(path) == Some(at))
            .collect()
    }

    /// Move the submodules that were `in_step` to the commits the index
    /// records now, where that changed. Fetched first if the commit is not
    /// there, as `git submodule update` does.
    fn follow(&self, in_step: &[(String, ObjectId)]) -> Followed {
        if in_step.is_empty() {
            return Followed::default();
        }
        let paths: Vec<String> = in_step.iter().map(|(p, _)| p.clone()).collect();
        let now = match self.gitlinks(&paths) {
            Ok(now) => now,
            Err(e) => {
                return Followed {
                    moved: Vec::new(),
                    failed: Some(e.to_string()),
                };
            }
        };
        // Gone from the index means removed by this checkout: nothing to
        // move it to.
        let changed: Vec<String> = in_step
            .iter()
            .filter(|(path, was)| now.get(path).is_some_and(|id| id != was))
            .map(|(path, _)| path.clone())
            .collect();
        if changed.is_empty() {
            return Followed::default();
        }
        let mut args = vec![
            "submodule".to_owned(),
            "update".to_owned(),
            "--recursive".to_owned(),
            "--".to_owned(),
        ];
        args.extend(changed.iter().cloned());
        match self.git(&args) {
            Ok(_) => Followed {
                moved: changed,
                failed: None,
            },
            Err(e) => Followed {
                moved: Vec::new(),
                failed: Some(e.to_string()),
            },
        }
    }

    /// The commit the index records for each of `paths` that is a submodule.
    fn gitlinks(&self, paths: &[String]) -> Result<HashMap<String, ObjectId>, Error> {
        if paths.is_empty() {
            return Ok(HashMap::new());
        }
        let mut args = vec![
            "ls-files".to_owned(),
            "-s".to_owned(),
            "-z".to_owned(),
            "--".to_owned(),
        ];
        args.extend(paths.iter().map(pathspec));
        let out = self.git(&args)?;
        // `<mode> <id> <stage>\t<path>`.
        Ok(out
            .split('\0')
            .filter_map(|record| {
                let (head, path) = record.split_once('\t')?;
                let mut fields = head.split(' ');
                if fields.next()? != "160000" {
                    return None;
                }
                let id = ObjectId::from_hex(fields.next()?.as_bytes()).ok()?;
                Some((path.to_owned(), id))
            })
            .collect())
    }

    /// Delete a branch. Without `force`, git refuses one that is not merged.
    pub fn delete_branch(&self, name: &str, force: bool) -> Result<(), Error> {
        let flag = if force { "-D" } else { "-d" };
        self.git(&["branch", flag, name])?;
        Ok(())
    }

    /// Undo `id` with a new commit, leaving `id` itself in the history.
    pub fn revert(&self, id: ObjectId) -> Result<Integrated, Error> {
        let mut args = vec!["revert".to_owned(), "--no-edit".to_owned()];
        args.extend(self.mainline(id)?);
        args.push(id.to_string());
        self.stoppable(&args)
    }

    /// Apply what `id` changed on top of the current branch, as a new commit.
    pub fn cherry_pick(&self, id: ObjectId) -> Result<Integrated, Error> {
        let mut args = vec!["cherry-pick".to_owned()];
        args.extend(self.mainline(id)?);
        args.push(id.to_string());
        self.stoppable(&args)
    }

    /// `-m 1`, for a commit that has more than one parent.
    ///
    /// git refuses to revert or cherry-pick a merge without being told which
    /// side to treat as the line being followed, because in general there is no
    /// answer. In a history view there is only one: the first parent is the
    /// branch the commit already sat on, so undoing a merge means undoing what
    /// it merged *in*. Anything else would need a question this screen has no
    /// room to ask.
    fn mainline(&self, id: ObjectId) -> Result<Vec<String>, Error> {
        let commit = self
            .inner
            .find_commit(id)
            .map_err(|e| Error::Walk(e.to_string()))?;
        Ok(if commit.parent_ids().count() > 1 {
            vec!["-m".to_owned(), "1".to_owned()]
        } else {
            Vec::new()
        })
    }

    /// Run something git may stop partway through, reporting a stop as an
    /// outcome rather than as an error.
    ///
    /// Whether it stopped *for the user* is judged against what was already
    /// going on: git refusing to start because something else is in progress
    /// must not read as having got halfway through this one.
    fn stoppable(&self, args: &[String]) -> Result<Integrated, Error> {
        let was_stopped = self.in_progress()?.is_some();
        match self.git(args) {
            Ok(_) => Ok(Integrated::Done),
            Err(e) => {
                // git has left the working tree half-applied for someone to
                // finish, which is the state the Conflicts screen exists for.
                if !was_stopped && self.in_progress()?.is_some() {
                    Ok(Integrated::Stopped)
                } else {
                    Err(e)
                }
            }
        }
    }

    /// Move the current branch to `id`, taking `how` much back with it.
    pub fn reset(&self, id: ObjectId, how: Reset) -> Result<(), Error> {
        let flag = match how {
            Reset::Soft => "--soft",
            Reset::Mixed => "--mixed",
            Reset::Hard => "--hard",
        };
        self.git(&["reset", flag, "--quiet", &id.to_string()])?;
        Ok(())
    }

    /// Name `target`. A `message` makes it an annotated tag — an object of its
    /// own, with an author and a date — and without one it is a plain pointer.
    ///
    /// Never `--force`: a tag is the one ref people fetch and expect to stay
    /// put, and moving one that has already been pushed is not something to do
    /// by accident. A name already taken comes back as git's own refusal.
    pub fn create_tag(
        &self,
        name: &str,
        target: ObjectId,
        message: Option<&str>,
    ) -> Result<(), Error> {
        let target = target.to_string();
        let mut args = vec!["tag"];
        if let Some(message) = message {
            args.extend(["-a", "-m", message]);
        }
        args.push(name);
        args.push(&target);
        self.git(&args)?;
        Ok(())
    }

    pub fn delete_tag(&self, name: &str) -> Result<(), Error> {
        self.git(&["tag", "-d", name])?;
        Ok(())
    }

    /// Read the repository's own configuration again.
    ///
    /// Refs, objects and the working tree are read on every call, but
    /// configuration is snapshotted when the repository is opened — so a
    /// handle held across a `git remote add` in a terminal reports the remotes
    /// as they were. Anything that reads config wants this first if the answer
    /// is being shown to someone who can change it from elsewhere.
    pub fn reload(&mut self) -> Result<(), Error> {
        self.inner
            .reload()
            .map_err(|e| Error::Open(Box::new(gix::discover::Error::Open(e))))?;
        Ok(())
    }

    /// Every configured remote, by name.
    pub fn remotes(&self) -> Result<Vec<String>, Error> {
        Ok(self
            .inner
            .remote_names()
            .into_iter()
            .map(|name| name.to_string())
            .collect())
    }

    /// A remote's fetch URL, or `None` where there is no such remote.
    ///
    /// Read for the dialog that changes it, so that editing a URL starts from
    /// the one in force rather than from an empty box.
    pub fn remote_url(&self, name: &str) -> Option<String> {
        let remote = self.inner.find_remote(name).ok()?;
        Some(
            remote
                .url(gix::remote::Direction::Fetch)?
                .to_bstring()
                .to_string(),
        )
    }

    /// Add a remote. git refuses a name already taken, which is the answer:
    /// changing where an existing remote points is [`Repo::remote_set_url`],
    /// and the two must not be confused for each other.
    ///
    /// Every one of these goes through the `git` binary rather than writing the
    /// config here, because none of them is only a config edit — a rename
    /// carries the remote-tracking branches and the branch upstreams with it,
    /// and a removal deletes refs.
    pub fn remote_add(&self, name: &str, url: &str) -> Result<(), Error> {
        self.git(&["remote", "add", name, url])?;
        Ok(())
    }

    /// Point a remote somewhere else.
    pub fn remote_set_url(&self, name: &str, url: &str) -> Result<(), Error> {
        self.git(&["remote", "set-url", name, url])?;
        Ok(())
    }

    /// Rename a remote, and with it every `refs/remotes/<name>/…` and every
    /// branch configured to track it.
    pub fn remote_rename(&self, from: &str, to: &str) -> Result<(), Error> {
        self.git(&["remote", "rename", from, to])?;
        Ok(())
    }

    /// Drop a remote and the remote-tracking branches under it.
    pub fn remote_remove(&self, name: &str) -> Result<(), Error> {
        self.git(&["remote", "remove", name])?;
        Ok(())
    }

    /// The remote to act on when the user has not said, chosen as git does.
    ///
    /// That is the checked-out branch's own upstream first — a branch tracking
    /// a fork is worked against the fork, whatever else is configured — then
    /// the only remote there is, then `origin`. `None` means there is nothing
    /// to choose from, or a name that no longer resolves; either way the caller
    /// has a list of its own to fall back on.
    ///
    /// Asked for the fetch direction, so that one answer serves all three
    /// buttons. Splitting it by direction would let `remote.pushDefault` send a
    /// push somewhere other than the remote named on screen.
    pub fn default_remote(&self) -> Option<String> {
        let direction = gix::remote::Direction::Fetch;
        // `into_remote` reads the branch's own configuration and gives up
        // entirely on a detached or unborn HEAD, where there is no branch to
        // read — but the branch-independent default is still the right answer
        // there, and gitoxide's own documentation says to pair the two.
        let remote = self
            .inner
            .head()
            .ok()?
            .into_remote(direction)
            .or_else(|| self.inner.find_default_remote(direction))?
            .ok()?;

        remote.name().map(|name| name.as_bstr().to_string())
    }

    /// Bring down what the remote has. Also drops remote branches that have
    /// gone, where [`Options::fetch_prunes`] says to — off by default, as git
    /// is: a pruning fetch quietly deletes refs, and doing that to someone who
    /// only asked to fetch is a surprise.
    pub fn fetch(&self, remote: &str) -> Result<(), Error> {
        let mut args = vec!["fetch", "--quiet"];
        if self.options().fetch_prunes {
            args.push("--prune");
        }
        args.push(remote);
        self.git(&args)?;
        Ok(())
    }

    /// Push `branch` to `remote`, optionally recording it as the upstream.
    ///
    /// A push git refuses because the remote has commits this branch does not
    /// is an outcome, not an error: the way on is a question for the user.
    pub fn push(&self, remote: &str, branch: &str, set_upstream: bool) -> Result<Pushed, Error> {
        self.push_with(remote, branch, set_upstream, false)
    }

    /// Push `branch` to `remote`, replacing whatever the remote's branch holds.
    ///
    /// `--force-with-lease`, never `--force`: it replaces only what was last
    /// fetched from there. Commits someone pushed since then come back as
    /// [`Pushed::Stale`] rather than being thrown away unseen.
    pub fn push_forced(&self, remote: &str, branch: &str) -> Result<Pushed, Error> {
        self.push_with(remote, branch, false, true)
    }

    fn push_with(
        &self,
        remote: &str,
        branch: &str,
        set_upstream: bool,
        force: bool,
    ) -> Result<Pushed, Error> {
        // `--porcelain` rather than `--quiet`: it is the one way to be told
        // *why* a ref was refused without reading prose meant for people.
        let mut args = vec!["push", "--porcelain"];
        if set_upstream {
            args.push("--set-upstream");
        }
        if force {
            args.push("--force-with-lease");
        }
        args.push(remote);
        args.push(branch);

        let out = self.output(&args, None)?;
        if out.status.success() {
            return Ok(Pushed::Done);
        }
        // A refused ref is a line `!<TAB>from:to<TAB>[rejected] (why)`.
        let stdout = String::from_utf8_lossy(&out.stdout);
        let why = stdout
            .lines()
            .filter(|line| line.starts_with('!'))
            .find_map(|line| line.split('\t').nth(2));
        match why {
            Some(why) if why.contains("(non-fast-forward)") => Ok(Pushed::Rejected),
            Some(why) if why.contains("(fetch first)") || why.contains("(stale info)") => {
                Ok(Pushed::Stale)
            }
            _ => Err(failure(&args, &out)),
        }
    }

    /// Fetch, and fast-forward if that is all it takes.
    ///
    /// A branch that has moved on both sides is reported rather than
    /// reconciled: rebasing and merging leave different histories behind, and
    /// which one to write is the user's call, not this layer's. Nothing but the
    /// fetch happens in that case — call [`Repo::integrate`] with the reported
    /// `onto` once they have chosen.
    pub fn pull(&self, remote: &str, branch: &str) -> Result<Pulled, Error> {
        self.git(&["fetch", "--quiet", remote, branch])?;
        let onto = self.rev_parse("FETCH_HEAD")?;

        // An unborn branch has no commits of its own to reconcile with.
        let Some(head) = self.head()?.target else {
            return self.fast_forward(onto);
        };
        if head == onto {
            return Ok(Pulled::UpToDate);
        }

        match self.gap(head, onto)? {
            // Nothing came down that HEAD does not already contain.
            (_, 0) => Ok(Pulled::UpToDate),
            (0, _) => self.fast_forward(onto),
            (ahead, behind) => Ok(Pulled::Diverged {
                onto,
                ahead,
                behind,
            }),
        }
    }

    /// Move the branch to `onto`, which contains it.
    ///
    /// `--autostash` so that uncommitted work is not a reason to refuse: it is
    /// put aside, the branch moves, and it is put back. Where putting it back
    /// collides with what came down, git leaves the collision in the working
    /// tree to resolve and keeps the work in the stash list as well — see
    /// [`Repo::stash_tip`] for telling that happened.
    fn fast_forward(&self, onto: ObjectId) -> Result<Pulled, Error> {
        self.git(&[
            "merge",
            "--ff-only",
            "--autostash",
            "--quiet",
            &onto.to_string(),
        ])?;
        Ok(Pulled::FastForwarded { to: onto })
    }

    /// How many commits each side has that the other does not.
    fn gap(&self, head: ObjectId, onto: ObjectId) -> Result<(usize, usize), Error> {
        let range = format!("{head}...{onto}");
        let out = self.git(&["rev-list", "--left-right", "--count", &range])?;

        let mut counts = out.split_whitespace().map(str::parse::<usize>);
        match (counts.next(), counts.next()) {
            (Some(Ok(ahead)), Some(Ok(behind))) => Ok((ahead, behind)),
            _ => Err(Error::Parse(format!(
                "rev-list --count {range} said {out:?}"
            ))),
        }
    }

    /// Reconcile the current branch with `onto`, the way the user asked for.
    ///
    /// `onto` is taken by id rather than read from `FETCH_HEAD` so that what is
    /// integrated is the commit the user was told about, even if something has
    /// fetched again since they were asked. `named` is what to call it in a
    /// merge message — an id integrates exactly, but `Merge commit 'b06ac7f'`
    /// is not something anyone wants to find in their history later.
    pub fn integrate(
        &self,
        onto: ObjectId,
        how: Integrate,
        named: &str,
    ) -> Result<Integrated, Error> {
        let onto = onto.to_string();
        let message = match self.head()?.branch {
            Some(branch) => format!("Merge {named} into {branch}"),
            None => format!("Merge {named}"),
        };
        // `--autostash` for the same reason as a fast-forward. Where the
        // integration stops on conflicts, git holds the work until it is
        // continued or aborted, and puts it back then.
        let args: Vec<&str> = match how {
            Integrate::Rebase => vec!["rebase", "--autostash", "--quiet", &onto],
            // `--no-ff` so the commit the user asked for is written even if
            // `onto` turns out to be an ancestor after all. Spelling the
            // message out beats `--no-edit`, which would leave git naming a
            // raw id: a GUI has no terminal to open an editor on either way.
            Integrate::Merge => vec![
                "merge",
                "--no-ff",
                "--autostash",
                "--quiet",
                "-m",
                &message,
                &onto,
            ],
        };

        // A collision is not a failure, and `stoppable` is what tells the two
        // apart — the same judgement a revert and a cherry-pick need.
        let args: Vec<String> = args.into_iter().map(str::to_owned).collect();
        self.stoppable(&args)
    }

    /// What committing right now would record for `path`: `HEAD` against the
    /// index.
    pub fn staged_diff(&self, path: &str) -> Result<FileDiff, Error> {
        let before = match self.head()?.target {
            Some(head) => {
                let commit = self
                    .inner
                    .find_commit(head)
                    .map_err(|e| Error::Diff(e.to_string()))?;
                let tree = commit.tree().map_err(|e| Error::Diff(e.to_string()))?;
                self.blob_at(&tree, path)?
            }
            None => None,
        };

        Ok(diff_blobs(
            Some(path),
            before,
            self.index_blob(path)?,
            self.options().diff_context,
        ))
    }

    /// What committing right now would leave behind for `path`: the index
    /// against the file on disk.
    ///
    /// The file is compared as it is stored, without running any clean filter
    /// git would apply on the way into the index — a `crlf` or `ident` setting
    /// can therefore show as a difference here that a commit would not record.
    pub fn worktree_diff(&self, path: &str) -> Result<FileDiff, Error> {
        let at = self.workdir().ok_or(Error::Bare)?.join(path);
        let after = match std::fs::read(&at) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };

        Ok(diff_blobs(
            Some(path),
            self.index_blob(path)?,
            after,
            self.options().diff_context,
        ))
    }

    /// Contents of `path` as it is staged, or `None` if it is not in the index.
    pub(crate) fn index_blob(&self, path: &str) -> Result<Option<Vec<u8>>, Error> {
        let index = self
            .inner
            .index_or_empty()
            .map_err(|e| Error::Index(e.to_string()))?;
        let Some(entry) = index.entry_by_path(path.into()) else {
            return Ok(None);
        };
        let object = self
            .inner
            .find_object(entry.id)
            .map_err(|e| Error::Index(e.to_string()))?;
        if object.kind != gix::object::Kind::Blob {
            return Ok(None);
        }

        Ok(Some(object.data.clone()))
    }

    fn rev_parse(&self, rev: &str) -> Result<ObjectId, Error> {
        let out = self.git(&["rev-parse", rev])?;
        ObjectId::from_hex(out.trim().as_bytes())
            .map_err(|e| Error::Parse(format!("{rev} is not an object id: {e}")))
    }

    /// Run git in the working tree and hand back its stdout.
    pub(crate) fn git(&self, args: &[impl AsRef<str>]) -> Result<String, Error> {
        let out = self.git_bytes(args)?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn git_bytes(&self, args: &[impl AsRef<str>]) -> Result<Vec<u8>, Error> {
        self.run(args, None)
    }

    /// Run git with `input` on its standard input, for the commands that read a
    /// patch rather than take one as an argument.
    pub(crate) fn git_stdin(&self, args: &[impl AsRef<str>], input: &[u8]) -> Result<(), Error> {
        self.run(args, Some(input))?;
        Ok(())
    }

    fn run(&self, args: &[impl AsRef<str>], input: Option<&[u8]>) -> Result<Vec<u8>, Error> {
        let out = self.output(args, input)?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(failure(args, &out))
        }
    }

    /// Start git without waiting for it, for runs that do not depend on each
    /// other. [`Running::finish`] waits and checks how it went.
    pub(crate) fn spawn(&self, args: &[impl AsRef<str>]) -> Result<Running, Error> {
        let child = self.command(args, false)?.spawn()?;
        Ok(Running {
            child,
            args: args.iter().map(|a| a.as_ref().to_owned()).collect(),
        })
    }

    fn command(&self, args: &[impl AsRef<str>], piped_stdin: bool) -> Result<Command, Error> {
        let dir: &Path = self.workdir().ok_or(Error::Bare)?;
        let args: Vec<&str> = args.iter().map(|a| a.as_ref()).collect();

        let mut command = Command::new("git");
        command
            .args(&args)
            .current_dir(dir)
            // A GUI has no terminal to prompt on. Without this, a fetch needing
            // a password blocks forever behind a prompt nobody can see;
            // credential *helpers* still run, so configured credentials work.
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(if piped_stdin {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(command)
    }

    /// Run git and hand back everything it said, whether or not it succeeded.
    fn output(
        &self,
        args: &[impl AsRef<str>],
        input: Option<&[u8]>,
    ) -> Result<std::process::Output, Error> {
        let mut command = self.command(args, input.is_some())?;

        let out = match input {
            None => command.output()?,
            Some(input) => {
                let mut child = command.spawn()?;
                // Dropped before waiting, so git sees end-of-input rather than
                // both sides sitting on a pipe that never closes.
                let mut stdin = child
                    .stdin
                    .take()
                    .ok_or_else(|| Error::Parse("git did not offer a standard input".to_owned()))?;
                std::io::Write::write_all(&mut stdin, input)?;
                drop(stdin);
                child.wait_with_output()?
            }
        };
        Ok(out)
    }
}

/// A git run started by [`Repo::spawn`].
///
/// Waiting on one while another is still writing is safe: a run whose output
/// fills its pipe only pauses until its own turn to be read comes.
pub(crate) struct Running {
    child: std::process::Child,
    args: Vec<String>,
}

impl Running {
    /// Wait for it, and hand back its stdout if it succeeded.
    pub(crate) fn finish(self) -> Result<Vec<u8>, Error> {
        let out = self.child.wait_with_output()?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(failure(&self.args, &out))
        }
    }
}

/// `git diff --numstat`, staged or not. `--no-optional-locks` because it runs
/// alongside the status, and neither should take the index lock to tidy it.
///
/// `--ignore-submodules=all` because a submodule's count is never shown — the
/// row says *submodule* instead — and finding out whether one is dirty means a
/// git run inside every submodule. On a repository with a dozen of them that
/// was most of the time a refresh took.
fn numstat_args(cached: bool) -> Vec<&'static str> {
    let mut args = vec![
        "--no-optional-locks",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--numstat",
        "-z",
        "--find-renames",
        "--ignore-submodules=all",
    ];
    if cached {
        args.push("--cached");
    }
    args
}

/// Lines added and removed per path, from `--numstat -z`. The value is `None`
/// for a file git reported as binary, which it writes as `-` on both counts.
fn parse_numstat(out: &str) -> HashMap<String, Option<Lines>> {
    let mut counts = HashMap::new();
    // `-z` writes `added\tremoved\tpath\0`, except for a rename, where the
    // path is empty and the old and new names follow as their own records.
    let mut fields = out.split('\0');
    while let Some(head) = fields.next() {
        let mut parts = head.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            // The empty string after the final NUL, and nothing else.
            continue;
        };

        let path = if path.is_empty() {
            let _from = fields.next();
            match fields.next() {
                Some(to) => to,
                None => continue,
            }
        } else {
            path
        };

        counts.insert(
            path.to_owned(),
            match (added.parse(), removed.parse()) {
                (Ok(added), Ok(removed)) => Some(Lines { added, removed }),
                // `-\t-\t` — git calls it binary.
                _ => None,
            },
        );
    }
    counts
}

/// The error for a git command that exited unsuccessfully.
fn failure(args: &[impl AsRef<str>], out: &std::process::Output) -> Error {
    let args: Vec<&str> = args.iter().map(|a| a.as_ref()).collect();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    Error::Command {
        command: format!("git {}", args.join(" ")),
        stderr: if stderr.is_empty() {
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        } else {
            stderr
        },
    }
}

/// Quote a path so git reads it literally, relative to the repository root.
///
/// Without this a file genuinely called `*.rs` would be expanded as a glob and
/// stage its neighbours instead.
pub(crate) fn pathspec(path: impl AsRef<str>) -> String {
    format!(":(literal,top){}", path.as_ref())
}

/// What a checkout did with the submodules that were checked out where the
/// commit it left recorded them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Followed {
    /// Moved to the commit the new checkout records.
    pub moved: Vec<String>,
    /// They could not be, and why. The checkout itself still stands.
    pub failed: Option<String>,
}

/// A remote branch, checked out as a local one.
#[derive(Debug)]
pub struct RemoteCheckout {
    /// The local branch now checked out.
    pub branch: String,
    /// It was made for this, tracking the remote branch.
    pub created: bool,
    pub followed: Followed,
}

/// Parse the NUL-separated records of `git status --porcelain=v2 -z`.
///
/// Each record is space-separated with the path last, so the path may contain
/// spaces and needs no unquoting: that is the whole reason for `-z`.
fn parse_status(out: &[u8]) -> Vec<StatusEntry> {
    let records: Vec<&[u8]> = out.split(|b| *b == 0).filter(|r| !r.is_empty()).collect();

    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let sides = |xy: &[u8]| match xy {
        [x, y] => (FileStatus::from_code(*x), FileStatus::from_code(*y)),
        _ => (FileStatus::Unmodified, FileStatus::Unmodified),
    };

    let mut entries = Vec::new();
    let mut i = 0;
    while i < records.len() {
        let record = records[i];
        i += 1;

        match record.first() {
            // Ordinary change: `1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>`
            Some(b'1') => {
                let fields: Vec<&[u8]> = record.splitn(9, |b| *b == b' ').collect();
                if fields.len() < 9 {
                    continue;
                }
                let (index, worktree) = sides(fields[1]);
                entries.push(StatusEntry {
                    path: text(fields[8]),
                    index,
                    worktree,
                    from: None,
                    conflicted: false,
                    index_lines: None,
                    worktree_lines: None,
                    submodule: Submodule::from_field(fields[2]),
                });
            }
            // Rename or copy: same, plus a score, and the source path follows
            // in its own record.
            Some(b'2') => {
                let fields: Vec<&[u8]> = record.splitn(10, |b| *b == b' ').collect();
                let Some(source) = records.get(i) else {
                    continue;
                };
                i += 1;
                if fields.len() < 10 {
                    continue;
                }
                let (index, worktree) = sides(fields[1]);
                entries.push(StatusEntry {
                    path: text(fields[9]),
                    index,
                    worktree,
                    from: Some(text(source)),
                    conflicted: false,
                    index_lines: None,
                    worktree_lines: None,
                    submodule: Submodule::from_field(fields[2]),
                });
            }
            // Unmerged: `u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>`
            Some(b'u') => {
                let fields: Vec<&[u8]> = record.splitn(11, |b| *b == b' ').collect();
                if fields.len() < 11 {
                    continue;
                }
                let (index, worktree) = sides(fields[1]);
                entries.push(StatusEntry {
                    path: text(fields[10]),
                    index,
                    worktree,
                    from: None,
                    conflicted: true,
                    index_lines: None,
                    worktree_lines: None,
                    submodule: Submodule::from_field(fields[2]),
                });
            }
            Some(b'?') => entries.push(StatusEntry {
                path: text(&record[2..]),
                index: FileStatus::Unmodified,
                worktree: FileStatus::Untracked,
                from: None,
                conflicted: false,
                index_lines: None,
                worktree_lines: None,
                // An untracked path has no `sub` field. A directory that turns
                // out to hold a repository nobody has added is reported here,
                // as a plain untracked path, which is what it is.
                submodule: None,
            }),
            // `!` is an ignored path, which is not asked for, and `#` a header,
            // which is not either.
            _ => {}
        }
    }

    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Join records the way git's `-z` output does, trailing NUL and all.
    fn records(parts: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for part in parts {
            out.extend_from_slice(part.as_bytes());
            out.push(0);
        }
        out
    }

    #[test]
    fn an_ordinary_change_reads_both_sides() {
        let out = records(&["1 M. N... 100644 100644 100644 aaaa bbbb src/main.rs"]);

        let entries = parse_status(&out);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "src/main.rs");
        assert_eq!(entries[0].index, FileStatus::Modified);
        assert_eq!(entries[0].worktree, FileStatus::Unmodified);
    }

    #[test]
    fn a_path_with_spaces_survives_because_it_is_last() {
        let out = records(&["1 .M N... 100644 100644 100644 aaaa bbbb a file with spaces.txt"]);

        let entries = parse_status(&out);

        assert_eq!(entries[0].path, "a file with spaces.txt");
        assert_eq!(entries[0].worktree, FileStatus::Modified);
    }

    #[test]
    fn a_rename_consumes_the_record_that_follows_it() {
        let out = records(&[
            "2 R. N... 100644 100644 100644 aaaa bbbb R100 new/name.rs",
            "old/name.rs",
            "? afterwards.txt",
        ]);

        let entries = parse_status(&out);

        assert_eq!(
            entries.len(),
            2,
            "the source path is not an entry of its own"
        );
        assert_eq!(entries[0].path, "new/name.rs");
        assert_eq!(entries[0].from.as_deref(), Some("old/name.rs"));
        assert_eq!(entries[1].path, "afterwards.txt");
    }

    #[test]
    fn an_unmerged_record_is_flagged() {
        let out = records(&["u UU N... 100644 100644 100644 100644 aaaa bbbb cccc shared.txt"]);

        let entries = parse_status(&out);

        assert!(entries[0].conflicted);
        assert_eq!(entries[0].path, "shared.txt");
    }

    #[test]
    fn headers_and_ignored_paths_are_dropped() {
        let out = records(&[
            "# branch.oid aaaa",
            "# branch.head main",
            "! target/debug/build",
            "? real.txt",
        ]);

        let entries = parse_status(&out);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "real.txt");
    }

    #[test]
    fn a_truncated_record_is_skipped_rather_than_panicking() {
        let out = records(&["1 M.", "? fine.txt"]);

        let entries = parse_status(&out);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "fine.txt");
    }
}
