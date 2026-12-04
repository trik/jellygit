//! Which branch each commit's line belongs to, so that a track in the graph
//! can be named under the pointer once its label has scrolled out of sight.
//!
//! A commit is reachable from many refs, so "its branch" is a choice, and the
//! one made here is the picture's: each ref claims its first-parent line down
//! from its tip until it meets a commit already claimed. The trunk goes first,
//! so it keeps the long line it is drawn as and a feature branch claims only
//! the commits it added. What no ref reaches along a first-parent line — a
//! branch merged and deleted — is named after the merge that brought it in.

use std::collections::HashMap;

use jg_git::{Commit, ObjectId, RefEntry, RefKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    /// On this ref's first-parent line; an index into [`Owners::refs`].
    Ref(usize),
    /// Brought in by the merge on this row, from a branch nothing points at.
    Merged(usize),
}

/// The owner of every row of a history.
#[derive(Clone, Debug, Default)]
pub struct Owners {
    of: Vec<Option<Owner>>,
    refs: Vec<RefEntry>,
}

/// What a track is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineName {
    /// The branch, where it is known: a ref, or the name a merge commit's
    /// message gives it.
    pub name: Option<String>,
    /// What kind of ref names it; `None` for a branch that is gone.
    pub kind: Option<RefKind>,
    /// For a branch that is gone, where it went.
    pub merged_into: Option<String>,
}

/// The names a trunk goes by, which claim the history first.
const TRUNKS: &[&str] = &["main", "master", "develop", "development", "dev", "trunk"];

impl Owners {
    pub fn compute(
        commits: &[Commit],
        refs_by_row: &HashMap<usize, Vec<RefEntry>>,
        head: Option<&str>,
    ) -> Self {
        let rows: HashMap<ObjectId, usize> =
            commits.iter().enumerate().map(|(i, c)| (c.id, i)).collect();

        let mut tips: Vec<(usize, &RefEntry)> = refs_by_row
            .iter()
            .flat_map(|(&row, refs)| refs.iter().map(move |r| (row, r)))
            .collect();
        tips.sort_by_key(|&(row, r)| (rank(r, head), row, r.name.clone()));

        let mut of = vec![None; commits.len()];
        let mut refs = Vec::with_capacity(tips.len());
        // Down the first parents from `from`, claiming for `owner` what is not
        // yet claimed.
        let claim = |of: &mut Vec<Option<Owner>>, from: usize, owner: Owner| {
            let mut at = Some(from);
            while let Some(row) = at {
                if of[row].is_some() {
                    break;
                }
                of[row] = Some(owner);
                at = commits[row]
                    .parents
                    .first()
                    .and_then(|p| rows.get(p))
                    .copied();
            }
        };

        for (row, entry) in tips {
            if of[row].is_some() {
                continue;
            }
            refs.push(entry.clone());
            claim(&mut of, row, Owner::Ref(refs.len() - 1));
        }

        // Newest first, so a merge reached through another merge is named
        // after the outer one.
        for m in 0..commits.len() {
            if of[m].is_none() {
                continue;
            }
            for parent in commits[m].parents.iter().skip(1) {
                if let Some(&row) = rows.get(parent) {
                    claim(&mut of, row, Owner::Merged(m));
                }
            }
        }

        Self { of, refs }
    }

    /// What the line of the commit on `row` is called.
    pub fn name(&self, row: usize, commits: &[Commit]) -> Option<LineName> {
        match (*self.of.get(row)?)? {
            Owner::Ref(r) => Some(LineName {
                name: Some(self.refs[r].name.clone()),
                kind: Some(self.refs[r].kind),
                merged_into: None,
            }),
            Owner::Merged(m) => Some(LineName {
                name: commits
                    .get(m)
                    .and_then(Commit::summary)
                    .and_then(merged_name),
                kind: None,
                merged_into: self.surviving(m),
            }),
        }
    }

    /// The ref whose line the commit on `row` was merged into, through
    /// however many merges.
    fn surviving(&self, mut row: usize) -> Option<String> {
        // Each step goes to a newer row, so this ends; bounded all the same.
        for _ in 0..self.of.len() {
            match (*self.of.get(row)?)? {
                Owner::Ref(r) => return Some(self.refs[r].name.clone()),
                Owner::Merged(m) => row = m,
            }
        }
        None
    }
}

/// Which claims first: trunks, then the checked-out branch, then other local
/// branches, remote ones, and tags last.
fn rank(r: &RefEntry, head: Option<&str>) -> u8 {
    let trunk = |name: &str| TRUNKS.contains(&name);
    match r.kind {
        RefKind::LocalBranch if trunk(&r.name) => 0,
        RefKind::RemoteBranch if r.name.split_once('/').is_some_and(|(_, n)| trunk(n)) => 1,
        RefKind::LocalBranch if head == Some(r.name.as_str()) => 2,
        RefKind::LocalBranch => 3,
        RefKind::RemoteBranch => 4,
        RefKind::Tag => 5,
    }
}

/// The branch a merge commit's message says it merged, as git, GitHub and
/// GitLab write them.
fn merged_name(summary: &str) -> Option<String> {
    let quoted = |s: &str| {
        let s = s.strip_prefix('\'')?;
        Some(s[..s.find('\'')?].to_owned())
    };
    if let Some(rest) = summary
        .strip_prefix("Merge branch ")
        .or_else(|| summary.strip_prefix("Merge remote-tracking branch "))
    {
        return quoted(rest);
    }
    if let Some(rest) = summary.strip_prefix("Merge pull request ") {
        // `#12 from owner/branch`
        let from = rest.split_once(" from ")?.1;
        return from.split_whitespace().next().map(str::to_owned);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> ObjectId {
        ObjectId::from_bytes_or_panic(&[n; 20])
    }

    fn commit(n: u8, parents: &[u8], summary: &str) -> Commit {
        Commit {
            id: id(n),
            parents: parents.iter().map(|&p| id(p)).collect(),
            details: Some(jg_git::Details {
                summary: summary.to_owned(),
                body: String::new(),
                author_name: String::new(),
                author_email: String::new(),
                time: 0,
            }),
        }
    }

    fn at(row: usize, name: &str, kind: RefKind, target: u8) -> (usize, RefEntry) {
        (
            row,
            RefEntry {
                name: name.to_owned(),
                kind,
                target: id(target),
            },
        )
    }

    fn by_row(entries: Vec<(usize, RefEntry)>) -> HashMap<usize, Vec<RefEntry>> {
        let mut out: HashMap<usize, Vec<RefEntry>> = HashMap::new();
        for (row, entry) in entries {
            out.entry(row).or_default().push(entry);
        }
        out
    }

    fn named(owners: &Owners, row: usize, commits: &[Commit]) -> Option<String> {
        owners.name(row, commits).and_then(|n| n.name)
    }

    /// feature (checked out) ─ F2 ─ F1 ─ main's tip ─ R. The trunk keeps its
    /// line even though the checked-out branch reaches all of it too.
    #[test]
    fn the_trunk_keeps_its_line_and_a_branch_claims_what_it_added() {
        let commits = vec![
            commit(5, &[4], "f2"),
            commit(4, &[3], "f1"),
            commit(3, &[1], "m"),
            commit(1, &[], "root"),
        ];
        let refs = by_row(vec![
            at(0, "feature", RefKind::LocalBranch, 5),
            at(2, "main", RefKind::LocalBranch, 3),
        ]);
        let owners = Owners::compute(&commits, &refs, Some("feature"));

        assert_eq!(named(&owners, 0, &commits).as_deref(), Some("feature"));
        assert_eq!(named(&owners, 1, &commits).as_deref(), Some("feature"));
        assert_eq!(named(&owners, 2, &commits).as_deref(), Some("main"));
        assert_eq!(named(&owners, 3, &commits).as_deref(), Some("main"));
    }

    /// M merged a branch that has since been deleted. Its commits are named
    /// from M's message, and said to have gone into main.
    #[test]
    fn a_deleted_branch_is_named_by_the_merge_that_brought_it_in() {
        let commits = vec![
            commit(4, &[3, 2], "Merge branch 'feature/login'"),
            commit(3, &[1], "a"),
            commit(2, &[1], "f"),
            commit(1, &[], "root"),
        ];
        let refs = by_row(vec![at(0, "main", RefKind::LocalBranch, 4)]);
        let owners = Owners::compute(&commits, &refs, Some("main"));

        let f = owners.name(2, &commits).unwrap();
        assert_eq!(f.name.as_deref(), Some("feature/login"));
        assert_eq!(f.kind, None);
        assert_eq!(f.merged_into.as_deref(), Some("main"));
        assert_eq!(named(&owners, 1, &commits).as_deref(), Some("main"));
    }

    #[test]
    fn merge_messages_give_up_their_branch() {
        assert_eq!(
            merged_name("Merge pull request #12 from someone/fix-x").as_deref(),
            Some("someone/fix-x")
        );
        assert_eq!(
            merged_name("Merge remote-tracking branch 'origin/dev' into main").as_deref(),
            Some("origin/dev")
        );
        assert_eq!(
            merged_name("Merge branch 'a' of github.com:x/y").as_deref(),
            Some("a")
        );
        assert_eq!(merged_name("Fix the thing"), None);
    }
}
