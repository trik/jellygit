//! What can be done to a commit, and when: the detail pane's buttons and the
//! menu on a history row, shared by both front ends.

use std::collections::{HashMap, HashSet};

use jg_git::{Commit, ObjectId};

/// What can be done to a commit: the detail pane's buttons, and the menu on
/// a history row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitAction {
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
    pub const ALL: [CommitAction; 9] = [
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

    pub fn label(self) -> &'static str {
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
    pub fn hint(self, on_branch: bool) -> &'static str {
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
    pub fn enabled(self, ready: bool, on_branch: bool) -> bool {
        match self {
            CommitAction::CopyHash => true,
            CommitAction::Reword => ready && on_branch,
            _ => ready,
        }
    }
}

/// `HEAD` and every commit behind it in `commits`, following all parents: the
/// commits on the checked-out branch, which are the ones whose message can be
/// edited.
pub fn head_line(commits: &[Commit], head: Option<ObjectId>) -> HashSet<ObjectId> {
    let parents: HashMap<ObjectId, &[ObjectId]> = commits
        .iter()
        .map(|c| (c.id, c.parents.as_slice()))
        .collect();
    let mut line = HashSet::new();
    let mut todo: Vec<ObjectId> = head.into_iter().collect();
    while let Some(at) = todo.pop() {
        if line.insert(at) {
            todo.extend(parents.get(&at).copied().unwrap_or_default());
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> ObjectId {
        ObjectId::from_bytes_or_panic(&[n; 20])
    }

    fn commit(n: u8, parents: &[u8]) -> Commit {
        Commit {
            id: id(n),
            parents: parents.iter().map(|&p| id(p)).collect(),
            details: None,
        }
    }

    /// A merge brings both of its parents' histories onto the line; a branch
    /// off to the side, which HEAD never reaches, stays off it.
    #[test]
    fn the_head_line_follows_every_parent_and_nothing_else() {
        // 4 merges 2 and 3; 2 and 3 both come from 1; 5 is a branch off 1.
        let commits = [
            commit(5, &[1]),
            commit(4, &[2, 3]),
            commit(3, &[1]),
            commit(2, &[1]),
            commit(1, &[]),
        ];
        let line = head_line(&commits, Some(id(4)));
        for n in [4, 3, 2, 1] {
            assert!(line.contains(&id(n)), "{n} is behind HEAD");
        }
        assert!(!line.contains(&id(5)), "5 is on another branch");
        assert!(
            head_line(&commits, None).is_empty(),
            "an unborn branch has none"
        );
    }

    #[test]
    fn only_reword_asks_to_be_on_the_branch() {
        for action in CommitAction::ALL {
            // Free to write, but on a commit off the checked-out branch.
            let off_branch = action.enabled(true, false);
            assert_eq!(off_branch, action != CommitAction::Reword, "{action:?}");
        }
        assert!(
            CommitAction::CopyHash.enabled(false, false),
            "copying needs no git"
        );
        assert!(
            !CommitAction::Revert.enabled(false, true),
            "a write waits for the last"
        );
    }
}
