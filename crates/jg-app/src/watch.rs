//! Noticing that the repository changed, without being asked.
//!
//! Editing a file in another window, or committing in a terminal, used to leave
//! the app showing yesterday's working tree until somebody pressed Refresh.
//! This watches the repository instead and refreshes on its own.
//!
//! **Two things make that affordable, and neither is filtering by
//! `.gitignore`.** The first is that most of what a repository writes is not
//! worth reading anything back for — `git fetch` writes thousands of loose
//! objects, every git command takes and drops a `.lock` — so [`classify`] sorts
//! a path into what it actually implies before anything else happens. The
//! second is that a burst is one refresh: the events are coalesced over a quiet
//! window, and there is a floor on how often a refresh can happen at all, so a
//! `cargo build` churning through `target/` costs at most two refreshes a
//! second no matter how many files it touches.
//!
//! Filtering by `.gitignore` was considered and dropped. It would mean either a
//! second dependency or a partial reimplementation of git's ignore rules, and
//! the thing it buys is small: a working-tree status is **2ms** on this
//! repository and **45ms** on odoo (343k commits), so the wasted refreshes it
//! would prevent are worth about 5% of one core in the worst case that anybody
//! has actually hit. Getting ignore semantics subtly wrong, on the other hand,
//! would mean missing a change the user made — which is the one thing this must
//! not do.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};

/// How long the repository has to be quiet before a refresh goes out.
///
/// Long enough that saving a file in an editor — which is often a write, a
/// rename and a chmod — is one refresh, and that `git commit` writing an index,
/// a ref and a reflog is one. Short enough to read as immediate.
const QUIET: Duration = Duration::from_millis(250);

/// The least time between two refreshes, however much is going on.
///
/// [`QUIET`] alone does not bound anything: a build that writes continuously
/// never goes quiet, so the debounce would never fire — or, with a maximum
/// wait, would fire as fast as the work arrives. This is the actual ceiling.
const FLOOR: Duration = Duration::from_millis(500);

/// What a changed path means for what has to be read again.
///
/// Ordered, so that coalescing a burst is a `max`: a commit touches the index
/// *and* a ref, and the ref is the one that decides what the refresh has to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    /// Nothing anybody is looking at.
    #[default]
    Nothing,
    /// The working tree or the index: the status is stale.
    Work,
    /// A ref moved: the history is stale as well as the status.
    Refs,
}

/// What a path that changed implies, given where the repository keeps its
/// administrative files.
///
/// Everything outside `git_dir` is the working tree, and the working tree is
/// always worth a status — this deliberately does not try to decide whether a
/// particular file is ignored or uninteresting. Inside `git_dir` the opposite
/// is true: almost all of it is churn, and only a named few mean anything.
pub fn classify(path: &Path, git_dir: &Path) -> Change {
    let Ok(inside) = path.strip_prefix(git_dir) else {
        return Change::Work;
    };

    // Every git command writes `<something>.lock`, renames it over the real
    // file and removes it. Acting on the lock would double every refresh and,
    // worse, read the repository halfway through a write — the rename that
    // follows is the event that means something. `.git/index.lock` alone
    // appears and vanishes several times during a single commit.
    if inside
        .extension()
        .is_some_and(|extension| extension == "lock")
    {
        return Change::Nothing;
    }

    let mut parts = inside.components().filter_map(|c| match c {
        Component::Normal(part) => part.to_str(),
        _ => None,
    });
    let Some(first) = parts.next() else {
        return Change::Nothing;
    };

    match first {
        // Where the branches are. `packed-refs` is the same information after
        // `git gc` has folded the loose ones away.
        "refs" | "packed-refs" => Change::Refs,
        // Checking out, committing and rebasing all move it.
        "HEAD" => Change::Refs,
        // What is staged.
        "index" => Change::Work,
        // A merge, rebase, cherry-pick or revert starting or finishing. These
        // change what the Conflicts screen has to say, which travels with the
        // status rather than with the history.
        "MERGE_HEAD" | "CHERRY_PICK_HEAD" | "REVERT_HEAD" | "REBASE_HEAD" | "MERGE_MSG"
        | "rebase-merge" | "rebase-apply" | "sequencer" => Change::Work,
        // A submodule's own administrative files, `modules/<path>/…`. Its
        // `HEAD`, branches and index are what decide whether it is where
        // this repository records it, and committing or resetting in it can
        // move them without touching one file of its working tree. Its
        // objects and logs are churn here as at the top.
        "modules" => {
            let rest: Vec<&str> = parts.collect();
            let moves = rest
                .iter()
                .any(|part| matches!(*part, "HEAD" | "index" | "refs" | "packed-refs"))
                && !rest.iter().any(|part| matches!(*part, "objects" | "logs"));
            if moves { Change::Work } else { Change::Nothing }
        }
        // Loose and packed objects, reflogs, hooks, the editor's scratch
        // message, `FETCH_HEAD`, `ORIG_HEAD`, config, worktree metadata. A
        // fetch writes tens of thousands of these and none of them changes
        // anything on screen on its own — the ref update that follows does.
        _ => Change::Nothing,
    }
}

/// Watches a repository and calls back when something worth re-reading changed.
///
/// Dropping it stops the watching. One of these belongs to each open tab, like
/// the worker, so that two repositories cannot deliver each other's events.
pub struct Watch {
    /// Kept only to be dropped: `notify` stops watching when the watcher goes.
    _watcher: notify::RecommendedWatcher,
}

impl Watch {
    /// Start watching `worktree` and `git_dir`, calling `on_change` when
    /// something happens that the app has to read again.
    ///
    /// The two paths are watched separately because they are not always nested:
    /// a linked worktree keeps its administrative files under the main
    /// repository's `.git/worktrees/`, so watching the working tree alone would
    /// never see a branch move. Watching one that contains the other is
    /// harmless — the same event arrives once, from whichever watch saw it.
    pub fn spawn(
        worktree: &Path,
        git_dir: &Path,
        on_change: impl Fn(Change) + Send + 'static,
    ) -> Result<Self, String> {
        let (to_debounce, events) = channel::<Change>();
        let watched = dedup(worktree, git_dir);
        let git_dir = git_dir.to_path_buf();
        // What the refresh already on its way will cover. See `debounce`.
        let pending = Arc::new(AtomicU8::new(Change::Nothing as u8));
        let raised = Arc::clone(&pending);

        let mut watcher = notify::recommended_watcher(move |event| {
            let Ok(notify::Event { paths, kind, .. }) = event else {
                return;
            };
            // An access is somebody *reading* the repository — including this
            // app, and including the status walk a refresh runs, which would
            // otherwise be its own reason to refresh again.
            if kind.is_access() {
                return;
            }

            let change = paths
                .iter()
                .map(|path| classify(path, &git_dir))
                .max()
                .unwrap_or_default();

            // Only the event that tells the debounce thread something it does
            // not already know is worth sending. A build writing continuously
            // produces hundreds of thousands of these, and once a status
            // refresh is already on its way, every further "the working tree
            // changed" is describing the same thing.
            let rank = change as u8;
            if rank > Change::Nothing as u8 && raised.fetch_max(rank, Ordering::Relaxed) < rank {
                // A closed channel means the debounce thread is gone, which
                // happens when the tab is closing. Nothing to do about it.
                let _ = to_debounce.send(change);
            }
        })
        .map_err(|e| e.to_string())?;

        for path in watched {
            watcher
                .watch(&path, RecursiveMode::Recursive)
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }

        std::thread::Builder::new()
            .name("jellygit-watch".into())
            .spawn(move || debounce(&events, &pending, on_change))
            .map_err(|e| e.to_string())?;

        Ok(Self { _watcher: watcher })
    }
}

/// The paths to watch, with one dropped where it is already inside the other.
///
/// Watching a directory twice is not an error, but on the usual layout —
/// `git_dir` being `<worktree>/.git` — it would mean every event arriving
/// twice, so half the callbacks would be pure waste.
fn dedup(worktree: &Path, git_dir: &Path) -> Vec<PathBuf> {
    if git_dir.starts_with(worktree) {
        return vec![worktree.to_path_buf()];
    }
    if worktree.starts_with(git_dir) {
        return vec![git_dir.to_path_buf()];
    }
    vec![worktree.to_path_buf(), git_dir.to_path_buf()]
}

/// Turn a stream of changes into occasional refreshes.
///
/// Waits for the repository to go quiet, then reports the most significant
/// thing that happened — and will not report again until [`FLOOR`] has passed,
/// so something writing continuously cannot keep the app reading continuously.
///
/// **`pending` is cleared immediately before the callback, and the order is the
/// whole reason dropping events upstream is safe.** A refresh reads the state
/// on disk *now*, so it covers every change made before it ran, counted or not.
/// Clearing afterwards would leave a window in which an event was both dropped
/// as already-covered and not in fact covered — a file saved in that instant
/// would never show up, which is the one failure this must not have.
fn debounce(
    events: &std::sync::mpsc::Receiver<Change>,
    pending: &AtomicU8,
    on_change: impl Fn(Change),
) {
    let mut last = Instant::now() - FLOOR;

    while let Ok(first) = events.recv() {
        let mut change = first;

        // Everything that arrives while the repository is still busy belongs to
        // the same refresh as the first event.
        loop {
            match events.recv_timeout(QUIET) {
                Ok(next) => change = change.max(next),
                Err(RecvTimeoutError::Timeout) => break,
                // The sender is gone: this tab is closing.
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }

        if let Some(wait) = FLOOR.checked_sub(last.elapsed()) {
            std::thread::sleep(wait);
        }
        last = Instant::now();
        pending.store(Change::Nothing as u8, Ordering::Relaxed);
        on_change(change);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_dir() -> PathBuf {
        PathBuf::from("/repo/.git")
    }

    fn of(path: &str) -> Change {
        classify(Path::new(path), &git_dir())
    }

    #[test]
    fn a_file_in_the_working_tree_is_worth_a_status() {
        assert_eq!(of("/repo/src/main.rs"), Change::Work);
        assert_eq!(of("/repo/README.md"), Change::Work);
    }

    /// Deliberately not filtered. Deciding a path is ignorable is how a change
    /// the user made goes unnoticed, and a wasted status costs milliseconds.
    #[test]
    fn a_build_directory_is_still_the_working_tree() {
        assert_eq!(of("/repo/target/debug/thing"), Change::Work);
    }

    /// The superproject's status is what says a submodule moved, so its
    /// `HEAD` or a branch in it moving is worth one; its objects are not.
    #[test]
    fn a_submodule_moving_is_worth_a_status() {
        assert_eq!(of("/repo/.git/modules/lib/HEAD"), Change::Work);
        assert_eq!(of("/repo/.git/modules/lib/refs/heads/main"), Change::Work);
        assert_eq!(of("/repo/.git/modules/lib/index"), Change::Work);
        assert_eq!(of("/repo/.git/modules/a/b/modules/c/HEAD"), Change::Work);
        assert_eq!(
            of("/repo/.git/modules/lib/objects/ab/cdef"),
            Change::Nothing
        );
        assert_eq!(of("/repo/.git/modules/lib/logs/HEAD"), Change::Nothing);
        assert_eq!(of("/repo/.git/modules/lib/HEAD.lock"), Change::Nothing);
    }

    #[test]
    fn a_branch_moving_means_the_history_as_well_as_the_status() {
        assert_eq!(of("/repo/.git/refs/heads/main"), Change::Refs);
        assert_eq!(of("/repo/.git/refs/remotes/origin/main"), Change::Refs);
        assert_eq!(of("/repo/.git/refs/tags/v1.0.0"), Change::Refs);
    }

    /// The same information as the loose refs, after `git gc` folded them away.
    #[test]
    fn packed_refs_counts_as_the_refs() {
        assert_eq!(of("/repo/.git/packed-refs"), Change::Refs);
    }

    #[test]
    fn head_moving_means_the_history_too() {
        assert_eq!(of("/repo/.git/HEAD"), Change::Refs);
    }

    #[test]
    fn the_index_is_the_status_and_not_the_history() {
        assert_eq!(of("/repo/.git/index"), Change::Work);
    }

    #[test]
    fn an_operation_stopping_or_finishing_is_the_status() {
        assert_eq!(of("/repo/.git/MERGE_HEAD"), Change::Work);
        assert_eq!(of("/repo/.git/CHERRY_PICK_HEAD"), Change::Work);
        assert_eq!(of("/repo/.git/REVERT_HEAD"), Change::Work);
        assert_eq!(of("/repo/.git/rebase-merge/done"), Change::Work);
    }

    /// A fetch writes tens of thousands of these. Reading anything back for one
    /// would make every fetch a storm; the ref update afterwards is the event
    /// that means something.
    #[test]
    fn loose_objects_and_reflogs_mean_nothing_on_their_own() {
        assert_eq!(of("/repo/.git/objects/ab/cdef0123456789"), Change::Nothing);
        assert_eq!(of("/repo/.git/objects/pack/pack-abc.pack"), Change::Nothing);
        assert_eq!(of("/repo/.git/logs/HEAD"), Change::Nothing);
        assert_eq!(of("/repo/.git/logs/refs/heads/main"), Change::Nothing);
    }

    #[test]
    fn the_things_git_writes_for_itself_mean_nothing() {
        assert_eq!(of("/repo/.git/COMMIT_EDITMSG"), Change::Nothing);
        assert_eq!(of("/repo/.git/FETCH_HEAD"), Change::Nothing);
        assert_eq!(of("/repo/.git/ORIG_HEAD"), Change::Nothing);
        assert_eq!(of("/repo/.git/config"), Change::Nothing);
        assert_eq!(of("/repo/.git/hooks/pre-commit.sample"), Change::Nothing);
    }

    /// The one that would otherwise double every refresh and, worse, read the
    /// repository halfway through a write.
    #[test]
    fn a_lock_file_is_never_the_change_that_matters() {
        assert_eq!(of("/repo/.git/index.lock"), Change::Nothing);
        assert_eq!(of("/repo/.git/refs/heads/main.lock"), Change::Nothing);
        assert_eq!(of("/repo/.git/packed-refs.lock"), Change::Nothing);
        assert_eq!(of("/repo/.git/HEAD.lock"), Change::Nothing);
    }

    /// A lock in the *working tree* is somebody's build output, not git's.
    #[test]
    fn a_lock_file_outside_the_repository_is_an_ordinary_file() {
        assert_eq!(of("/repo/Cargo.lock"), Change::Work);
    }

    /// Coalescing a burst is a `max`, so the order has to be the one that
    /// survives: a commit writes the index and then a ref, and the refresh has
    /// to do the more thorough of the two.
    #[test]
    fn a_ref_outranks_the_working_tree_which_outranks_nothing() {
        assert!(Change::Refs > Change::Work);
        assert!(Change::Work > Change::Nothing);
        assert_eq!(Change::Work.max(Change::Refs), Change::Refs);
    }

    #[test]
    fn the_usual_layout_is_watched_once_rather_than_twice() {
        let paths = dedup(Path::new("/repo"), Path::new("/repo/.git"));

        assert_eq!(paths, [PathBuf::from("/repo")]);
    }

    /// A linked worktree keeps its administrative files under the main
    /// repository, so watching the working tree alone would never see a branch
    /// move.
    #[test]
    fn a_worktree_kept_elsewhere_is_watched_as_well() {
        let paths = dedup(
            Path::new("/elsewhere/feature"),
            Path::new("/repo/.git/worktrees/feature"),
        );

        assert_eq!(paths.len(), 2);
    }

    /// A bare repository has no working tree; `Repo::workdir` gives the git dir
    /// in that case, and watching it twice would double every event.
    #[test]
    fn a_bare_repository_is_watched_once() {
        let paths = dedup(Path::new("/repo.git"), Path::new("/repo.git"));

        assert_eq!(paths, [PathBuf::from("/repo.git")]);
    }
}
