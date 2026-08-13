//! Git work, kept off the UI thread.
//!
//! Every git call goes to a single worker thread that owns the [`Repo`]. The UI
//! sends requests and drains replies once per frame, so a slow history walk or
//! a large diff costs latency in the pane that asked for it and nothing else —
//! the window keeps redrawing and scrolling throughout.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use jg_git::{Commit, FileChange, FileDiff, Head, ObjectId, RefEntry, Repo};
use jg_graph::Layout;

/// How much history to read. Enough to cover any repository a person browses
/// interactively, while bounding the work for a pathological one.
const HISTORY_LIMIT: usize = 100_000;

/// A repository, read and laid out, ready to draw.
pub struct Loaded {
    pub path: PathBuf,
    pub commits: Vec<Commit>,
    pub layout: Layout,
    pub head: Head,
    /// Refs that point at a commit in `commits`, grouped by the row they belong
    /// against.
    pub refs_by_row: HashMap<usize, Vec<RefEntry>>,
    /// All refs, for the sidebar, including any that fell outside the window.
    pub refs: Vec<RefEntry>,
}

impl Loaded {
    /// Lay out `commits` and work out which row each ref belongs against.
    ///
    /// A ref whose target is not in the window is kept in `refs` but has no
    /// row: it still belongs in the sidebar, it just cannot be drawn as a badge.
    fn build(path: PathBuf, commits: Vec<Commit>, refs: Vec<RefEntry>, head: Head) -> Self {
        let layout = jg_graph::layout(&commits, |c| c.id, |c| c.parents.as_slice());

        let rows: HashMap<ObjectId, usize> =
            commits.iter().enumerate().map(|(i, c)| (c.id, i)).collect();

        let mut refs_by_row: HashMap<usize, Vec<RefEntry>> = HashMap::new();
        for entry in &refs {
            if let Some(&row) = rows.get(&entry.target) {
                refs_by_row.entry(row).or_default().push(entry.clone());
            }
        }

        Self {
            path,
            commits,
            layout,
            head,
            refs_by_row,
            refs,
        }
    }
}

/// What the UI asks the worker to do.
pub enum Request {
    Open(PathBuf),
    Changes(ObjectId),
    Diff(ObjectId, String),
}

/// What comes back.
pub enum Reply {
    Opened(Box<Loaded>),
    Changes(ObjectId, Vec<FileChange>),
    Diff(ObjectId, String, FileDiff),
    Failed(String),
}

pub struct Worker {
    to_worker: Sender<Request>,
    from_worker: Receiver<Reply>,
}

impl Worker {
    /// Spawn the worker. `wake` is called whenever a reply is ready, so that a
    /// window sitting idle repaints instead of waiting for the next input event.
    pub fn spawn(wake: impl Fn() + Send + 'static) -> Self {
        let (to_worker, requests) = channel::<Request>();
        let (replies, from_worker) = channel::<Reply>();

        std::thread::Builder::new()
            .name("jellygit-git".into())
            .spawn(move || {
                let mut repo: Option<Repo> = None;

                for request in requests {
                    let reply = match request {
                        Request::Open(path) => match open(&path) {
                            Ok((opened, loaded)) => {
                                repo = Some(opened);
                                Reply::Opened(Box::new(loaded))
                            }
                            Err(e) => Reply::Failed(e),
                        },
                        // A request that arrives before a repository is open, or
                        // after one failed to open, is simply stale.
                        Request::Changes(id) => match repo.as_ref().map(|r| r.changes(id)) {
                            Some(Ok(changes)) => Reply::Changes(id, changes),
                            Some(Err(e)) => Reply::Failed(e.to_string()),
                            None => continue,
                        },
                        Request::Diff(id, path) => {
                            match repo.as_ref().map(|r| r.file_diff(id, &path)) {
                                Some(Ok(diff)) => Reply::Diff(id, path, diff),
                                Some(Err(e)) => Reply::Failed(e.to_string()),
                                None => continue,
                            }
                        }
                    };

                    // A send error means the UI is gone, so there is nothing
                    // left to do.
                    if replies.send(reply).is_err() {
                        break;
                    }
                    wake();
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

    /// Replies that have arrived since the last call. Never blocks.
    pub fn drain(&self) -> impl Iterator<Item = Reply> + '_ {
        self.from_worker.try_iter()
    }
}

fn open(path: &Path) -> Result<(Repo, Loaded), String> {
    let repo = Repo::open(path).map_err(|e| e.to_string())?;

    let commits = repo.history(HISTORY_LIMIT).map_err(|e| e.to_string())?;
    let refs = repo.refs().map_err(|e| e.to_string())?;
    let head = repo.head().map_err(|e| e.to_string())?;
    let path = repo.workdir().unwrap_or(path).to_path_buf();

    Ok((repo, Loaded::build(path, commits, refs, head)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jg_git::RefKind;

    fn commit(byte: u8, parents: Vec<ObjectId>) -> Commit {
        Commit {
            id: id(byte),
            parents,
            summary: format!("commit {byte}"),
            body: String::new(),
            author_name: "Test".into(),
            author_email: "test@example.com".into(),
            time: 0,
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

    #[test]
    fn every_commit_gets_a_layout_row() {
        let commits = vec![commit(2, vec![id(1)]), commit(1, vec![])];
        let loaded = Loaded::build("/tmp".into(), commits, vec![], head());

        assert_eq!(loaded.layout.rows.len(), 2);
    }

    #[test]
    fn refs_are_grouped_against_the_row_they_point_at() {
        let commits = vec![commit(2, vec![id(1)]), commit(1, vec![])];
        let refs = vec![branch("main", 2), branch("old", 1), branch("also-here", 2)];
        let loaded = Loaded::build("/tmp".into(), commits, refs, head());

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
        let loaded = Loaded::build("/tmp".into(), commits, refs, head());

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
            vec![],
            vec![],
            Head {
                branch: None,
                target: None,
            },
        );

        assert!(loaded.layout.rows.is_empty());
        assert!(loaded.refs_by_row.is_empty());
    }
}
