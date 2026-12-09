//! The remote side of things that is not drawing: which remote an action is
//! taken against, when a fetch is overdue, and how a pull that found both
//! sides moved is put to the user. Shared by both front ends.

use jg_git::ObjectId;

/// Which remote the fetch, pull and push buttons act on.
///
/// The user's own choice while it still exists, and otherwise what git would
/// have picked. Resolving it every frame rather than validating the choice when
/// the repository changes means opening another repository, or dropping a
/// remote in a terminal, needs no invalidation to stay honest — the stale name
/// simply stops matching and the default answers instead.
pub fn acting_on<'a>(
    remotes: &'a [String],
    default: Option<&'a str>,
    chosen: Option<&'a str>,
) -> Option<&'a str> {
    let known = |name: Option<&'a str>| name.filter(|n| remotes.iter().any(|r| r == n));

    known(chosen)
        .or_else(|| known(default))
        .or_else(|| remotes.first().map(String::as_str))
}

/// How long since the last fetch before a tab brought to the front fetches
/// again on its own.
pub const STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// A pull that found both sides had moved, waiting on the user to say how to
/// reconcile them.
///
/// Nothing has been written at this point beyond the fetch, so dismissing this
/// is a complete answer: the repository is exactly as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diverged {
    pub remote: String,
    pub branch: String,
    pub onto: ObjectId,
    pub ahead: usize,
    pub behind: usize,
}

impl Diverged {
    /// What `onto` is called, for the buttons and the status bar.
    pub fn upstream(&self) -> String {
        format!("{}/{}", self.remote, self.branch)
    }

    /// The sentence the dialog leads with. In commits rather than numbers,
    /// because "1 commits" is the sort of thing that makes a tool look unfinished.
    pub fn summary(&self) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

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

    fn diverged(ahead: usize, behind: usize) -> Diverged {
        Diverged {
            remote: "origin".into(),
            branch: "main".into(),
            onto: ObjectId::from_bytes_or_panic(&[1; 20]),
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
}
