//! Which repositories were open, so they come back on the next run.
//!
//! Sibling to [`crate::recent`], and deliberately the same shape: a list of
//! paths, one per line, with the same "a stale entry costs nothing" attitude.
//! The difference is what it means — `recent` is where you have *been*, this is
//! what was *open* — and that it carries which of them was in front.
//!
//! A repository that has moved or been deleted since is dropped on load rather
//! than reported. Coming back to find one tab missing is a smaller surprise
//! than a dialog about a path nobody remembers opening.

use std::path::{Path, PathBuf};

/// The open repositories, and which one was in front.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub paths: Vec<PathBuf>,
    /// Index into `paths`. Always in range once [`Session::parse`] has run.
    pub current: usize,
}

impl Session {
    /// Read it, or an empty session where there is nothing to read.
    pub fn load() -> Self {
        file()
            .and_then(|file| std::fs::read_to_string(file).ok())
            .map(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    /// Write it out. A failure means the tabs do not come back, which is not
    /// worth interrupting anyone over.
    pub fn save(&self) {
        let Some(file) = file() else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, self.render());
    }

    /// Drop the ones that are no longer repositories, keeping the front tab in
    /// front if it survived.
    ///
    /// Checked at load rather than at save: a repository can be moved or
    /// deleted while jellygit is not running, which is exactly when a saved
    /// session goes stale.
    pub fn existing(&self, is_repo: impl Fn(&Path) -> bool) -> Self {
        let front = self.paths.get(self.current).cloned();
        let paths: Vec<PathBuf> = self
            .paths
            .iter()
            .filter(|path| is_repo(path))
            .cloned()
            .collect();
        let current = front
            .and_then(|front| paths.iter().position(|p| *p == front))
            .unwrap_or(0);

        Self { paths, current }
    }

    /// `current` first, then one path per line — so the file says which was in
    /// front without a second kind of line to parse, and hand-editing it does
    /// something sensible.
    fn render(&self) -> String {
        let paths: Vec<String> = self
            .paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            // A path with a newline in it cannot go in a line-per-path file.
            // They are legal and essentially never used; the cost is that such
            // a tab does not come back.
            .filter(|path| !path.contains('\n'))
            .collect();

        let mut out = format!("current = {}\n", self.current.min(paths.len()));
        for path in paths {
            out.push_str(&path);
            out.push('\n');
        }
        out
    }

    fn parse(text: &str) -> Self {
        let mut current = 0;
        let mut paths = Vec::new();

        for line in text.lines().map(str::trim) {
            if line.is_empty() {
                continue;
            }
            if let Some(n) = line.strip_prefix("current = ") {
                current = n.trim().parse().unwrap_or(0);
                continue;
            }
            paths.push(PathBuf::from(line));
        }

        // A `current` past the end would open a session with nothing in front.
        if current >= paths.len() {
            current = 0;
        }
        Self { paths, current }
    }
}

/// `<config>/jellygit/session`, beside the recent list and the settings.
fn file() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "jellygit").map(|dirs| dirs.config_dir().join("session"))
}

/// Which tab is in front after the one at `closed` goes, out of `count`.
///
/// Closing the tab you are looking at moves you to the one on its right, which
/// is where the eye already is — except at the end, where there is nothing to
/// the right and the neighbour on the left takes over. Closing a tab *behind*
/// the current one must not change what you are looking at, which is the case
/// that is easy to get wrong and impossible to notice in a screenshot.
pub fn after_closing(count: usize, current: usize, closed: usize) -> usize {
    // The caller replaces the last tab with an empty one rather than removing
    // it, so there is always something in front.
    if count <= 1 {
        return 0;
    }
    if closed < current {
        current - 1
    } else if current == closed {
        // `closed` was removed, so the tab that was to its right now sits at
        // this index — unless it was the last one.
        current.min(count - 2)
    } else {
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn what_is_written_is_what_is_read_back() {
        let session = Session {
            paths: paths(&["/home/someone/code/thing", "/tmp/other"]),
            current: 1,
        };

        assert_eq!(Session::parse(&session.render()), session);
    }

    #[test]
    fn nothing_at_all_is_an_empty_session() {
        assert_eq!(Session::parse(""), Session::default());
        assert_eq!(Session::parse("\n\n  \n"), Session::default());
    }

    /// Written by a hand, or by a build that kept more tabs than this one can
    /// find. Opening with nothing in front is worse than opening on the first.
    #[test]
    fn a_current_past_the_end_falls_back_to_the_first() {
        let session = Session::parse("current = 9\n/a\n/b\n");

        assert_eq!(session.current, 0);
        assert_eq!(session.paths, paths(&["/a", "/b"]));
    }

    #[test]
    fn a_path_with_a_newline_in_it_is_dropped_rather_than_splitting_in_two() {
        let session = Session {
            paths: paths(&["/ok", "/two\nlines"]),
            current: 0,
        };

        assert_eq!(Session::parse(&session.render()).paths, paths(&["/ok"]));
    }

    #[test]
    fn a_repository_that_has_gone_since_is_dropped() {
        let session = Session {
            paths: paths(&["/gone", "/still-here"]),
            current: 1,
        };

        let alive = session.existing(|p| p != Path::new("/gone"));

        assert_eq!(alive.paths, paths(&["/still-here"]));
        assert_eq!(
            alive.current, 0,
            "the front tab survived, so it stays in front"
        );
    }

    #[test]
    fn losing_the_front_tab_opens_on_the_first_of_what_is_left() {
        let session = Session {
            paths: paths(&["/a", "/gone", "/c"]),
            current: 1,
        };

        let alive = session.existing(|p| p != Path::new("/gone"));

        assert_eq!(alive.paths, paths(&["/a", "/c"]));
        assert_eq!(alive.current, 0);
    }

    #[test]
    fn closing_the_tab_in_front_moves_to_the_one_on_its_right() {
        // [a, B, c] -> [a, c], and c is now at index 1.
        assert_eq!(after_closing(3, 1, 1), 1);
    }

    #[test]
    fn closing_the_last_tab_falls_back_to_the_one_on_its_left() {
        // [a, b, C] -> [a, b], and there is nothing to the right.
        assert_eq!(after_closing(3, 2, 2), 1);
    }

    /// The case that is easy to get wrong: shutting a tab you are not looking
    /// at must leave you looking at the same one.
    #[test]
    fn closing_a_tab_behind_the_current_one_keeps_the_view_put() {
        // [a, B, c] with a closed -> [B, c]; B moved from 1 to 0.
        assert_eq!(after_closing(3, 1, 0), 0);
    }

    #[test]
    fn closing_a_tab_after_the_current_one_changes_nothing() {
        // [A, b, c] with c closed -> [A, b]; A is still at 0.
        assert_eq!(after_closing(3, 0, 2), 0);
    }

    #[test]
    fn closing_the_only_tab_leaves_the_empty_one_in_front() {
        assert_eq!(after_closing(1, 0, 0), 0);
    }
}
