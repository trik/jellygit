//! Putting work aside, and getting it back.

use crate::{Error, ObjectId, Repo};

/// One entry in the stash list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    /// Position in the list, newest first: `stash@{index}`. Not an identity —
    /// git renumbers everything below an entry that is dropped, which is why
    /// nothing here holds one across a write.
    pub index: usize,
    /// What the entry says it is: the message it was given, or the commit it
    /// was sitting on if it was given none.
    pub message: String,
    /// The branch it was made on, where git recorded one.
    pub branch: Option<String>,
    /// When it was made, as a Unix timestamp.
    pub time: i64,
    /// The stash's own commit: what was put aside, as a commit on top of the
    /// one it was sitting on. What it is shown by, and — unlike `index` —
    /// something that does not change when another entry is dropped.
    pub id: Option<ObjectId>,
}

/// What a stash takes from the working tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StashScope {
    /// Every change to a file git tracks, staged or not — what `git stash`
    /// takes by default.
    #[default]
    Tracked,
    /// That, and the files git does not know about.
    WithUntracked,
    /// Only what is staged; everything else stays where it is.
    Staged,
}

/// Whether a stash went back cleanly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Clean,
    /// It collided with the working tree, and the conflicts are waiting. The
    /// entry is still there: git does not drop a stash it could not apply, and
    /// neither should anything built on it.
    Conflicted,
}

/// The stash list, as git is asked for it. `%gs` is the reflog subject, which
/// is what `git stash list` shows; NUL between records so a message containing
/// a newline cannot be read as two entries.
pub(crate) const LIST: [&str; 4] = ["stash", "list", "-z", "--format=%gs%x1f%ct%x1f%H"];

/// Read what [`LIST`] printed.
pub(crate) fn parse(out: &str) -> Vec<Stash> {
    out.split('\0')
        .filter(|record| !record.is_empty())
        .enumerate()
        .map(|(index, record)| {
            let mut fields = record.splitn(3, '\x1f');
            let subject = fields.next().unwrap_or_default();
            let time = fields.next().unwrap_or_default();
            let id = fields
                .next()
                .and_then(|hex| ObjectId::from_hex(hex.trim().as_bytes()).ok());
            let (branch, message) = split_subject(subject);
            Stash {
                index,
                message,
                branch,
                time: time.trim().parse().unwrap_or_default(),
                id,
            }
        })
        .collect()
}

/// The first git with `git stash push --staged`.
const STAGED_SINCE: (u32, u32) = (2, 35);

/// The installed git's major and minor version, asked once: it does not change
/// under a running program. `None` if git cannot say.
fn git_version() -> Option<(u32, u32)> {
    static VERSION: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    *VERSION.get_or_init(|| {
        let out = std::process::Command::new("git")
            .arg("--version")
            .output()
            .ok()?;
        parse_version(&String::from_utf8_lossy(&out.stdout))
    })
}

/// Read `git version 2.45.1.windows.1` as `(2, 45)`.
fn parse_version(out: &str) -> Option<(u32, u32)> {
    let mut parts = out.trim().strip_prefix("git version ")?.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

impl Repo {
    /// Every stash, newest first.
    pub fn stashes(&self) -> Result<Vec<Stash>, Error> {
        Ok(parse(&self.git(&LIST)?))
    }

    /// The newest stash, read in-process: no git run to start just to see
    /// whether one push added an entry — or whether an autostash that could
    /// not be put back cleanly was kept.
    pub fn stash_tip(&self) -> Result<Option<gix::ObjectId>, Error> {
        let found = self
            .inner
            .try_find_reference("refs/stash")
            .map_err(|e| Error::Refs(e.to_string()))?;
        Ok(found.and_then(|r| r.target().try_id().map(ToOwned::to_owned)))
    }

    /// Put the working tree aside. `false` if there was nothing to put.
    ///
    /// git exits successfully having done nothing on a clean tree, which would
    /// otherwise read as "your work is safely stashed" when there was no work.
    pub fn stash_push(&self, message: &str, scope: StashScope) -> Result<bool, Error> {
        let before = self.stash_tip()?;

        let mut args = vec!["stash".to_owned(), "push".to_owned(), "--quiet".to_owned()];
        let message = message.trim();
        if !message.is_empty() {
            args.push("--message".to_owned());
            args.push(message.to_owned());
        }
        match scope {
            StashScope::Tracked => {}
            StashScope::WithUntracked => args.push("--include-untracked".to_owned()),
            StashScope::Staged => {
                let mut paths = Vec::new();
                for entry in self.status()?.entries {
                    if entry.index == crate::FileStatus::Unmodified || entry.conflicted {
                        continue;
                    }
                    // A rename is two paths, and stashing only one half of it
                    // would leave the other behind.
                    paths.extend(entry.from.map(crate::work::pathspec));
                    paths.push(crate::work::pathspec(&entry.path));
                }
                // git fails `--staged` with nothing staged, saying nothing;
                // and for an older git, no paths would be no pathspec, which
                // is everything.
                if paths.is_empty() {
                    return Ok(false);
                }
                if git_version().is_some_and(|v| v >= STAGED_SINCE) {
                    args.push("--staged".to_owned());
                } else {
                    // An older git has no `--staged`, so the staged paths are
                    // named instead. Close, not the same: a path that is staged
                    // *and* edited since goes with both halves of its change.
                    args.push("--".to_owned());
                    args.extend(paths);
                }
            }
        }
        self.git(&args)?;

        Ok(self.stash_tip()? != before)
    }

    /// Put a stash back. `pop` forgets the entry afterwards; otherwise it stays.
    pub fn stash_apply(&self, index: usize, pop: bool) -> Result<Applied, Error> {
        let what = if pop { "pop" } else { "apply" };
        let at = format!("stash@{{{index}}}");

        match self.git(&["stash", what, "--quiet", &at]) {
            Ok(_) => Ok(Applied::Clean),
            Err(e) => {
                // A collision is not a failure: the work is in the tree with
                // markers around it, which is a state the Conflicts screen
                // exists to get out of. Anything else really did fail.
                if self.status()?.has_conflicts() {
                    Ok(Applied::Conflicted)
                } else {
                    Err(e)
                }
            }
        }
    }

    /// Throw a stash away.
    pub fn stash_drop(&self, index: usize) -> Result<(), Error> {
        self.git(&["stash", "drop", "--quiet", &format!("stash@{{{index}}}")])?;
        Ok(())
    }
}

/// Pull the branch out of git's own wording for a stash.
///
/// `WIP on main: 1234567 the commit it sat on` for an unnamed stash, and
/// `On main: what the user called it` for a named one.
fn split_subject(subject: &str) -> (Option<String>, String) {
    let rest = subject
        .strip_prefix("WIP on ")
        .or_else(|| subject.strip_prefix("On "));

    match rest.and_then(|rest| rest.split_once(": ")) {
        Some((branch, message)) => (Some(branch.to_owned()), message.to_owned()),
        // A stash made on a detached HEAD, or wording from a git that phrases
        // it differently: the whole subject is the best description there is.
        None => (None, subject.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_version, split_subject};

    #[test]
    fn a_version_is_its_major_and_minor_whatever_follows() {
        assert_eq!(
            parse_version("git version 2.45.1.windows.1\n"),
            Some((2, 45))
        );
        assert_eq!(parse_version("git version 2.34.1"), Some((2, 34)));
        assert_eq!(parse_version("not git"), None);
    }

    #[test]
    fn an_unnamed_stash_names_its_branch_and_the_commit_it_sat_on() {
        assert_eq!(
            split_subject("WIP on main: 1234567 add the thing"),
            (Some("main".to_owned()), "1234567 add the thing".to_owned())
        );
    }

    #[test]
    fn a_named_stash_keeps_the_name_it_was_given() {
        assert_eq!(
            split_subject("On feature/x: half of the refactor"),
            (
                Some("feature/x".to_owned()),
                "half of the refactor".to_owned()
            )
        );
    }

    /// A branch called `On something` would otherwise be split at the wrong
    /// colon; the first `: ` after the prefix is the right one either way.
    #[test]
    fn a_message_containing_a_colon_is_not_cut_short() {
        assert_eq!(
            split_subject("On main: fix: the parser"),
            (Some("main".to_owned()), "fix: the parser".to_owned())
        );
    }

    #[test]
    fn wording_that_names_no_branch_is_kept_whole() {
        assert_eq!(
            split_subject("something else entirely"),
            (None, "something else entirely".to_owned())
        );
    }
}
