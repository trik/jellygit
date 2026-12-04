//! Which refs are kept out of the history, per repository.
//!
//! Sibling to [`crate::session`] and [`crate::recent`], in jellygit's own
//! config directory rather than in the repository: hiding a branch is a choice
//! about this client's view, and nothing git itself reads should change
//! because of it. One line per hidden ref, `<repository><TAB><ref>`, with the
//! ref as git names it (`refs/heads/main`) so a branch and a tag that share a
//! short name are never confused.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The refs hidden in the repository at `repo`.
pub fn load(repo: &Path) -> BTreeSet<String> {
    let text = read();
    let key = key(repo);
    parse(&text)
        .into_iter()
        .filter(|(at, _)| *at == key)
        .map(|(_, name)| name)
        .collect()
}

/// Replace what is hidden in the repository at `repo` with `hidden`, keeping
/// every other repository's lines as they were. A failure means the choice
/// lasts only as long as the window, which is not worth interrupting anyone
/// over.
pub fn save(repo: &Path, hidden: &BTreeSet<String>) {
    let Some(file) = file() else { return };
    let text = replace(&read(), &key(repo), hidden);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, text);
}

fn read() -> String {
    file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .unwrap_or_default()
}

fn key(repo: &Path) -> String {
    repo.to_string_lossy().into_owned()
}

/// Every `(repository, ref)` pair in the file. A line without a tab is not one
/// this build wrote, and is skipped rather than guessed at.
fn parse(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(at, name)| !at.is_empty() && !name.is_empty())
        .map(|(at, name)| (at.to_owned(), name.to_owned()))
        .collect()
}

/// `text` with the lines for `repo` swapped for `hidden`.
fn replace(text: &str, repo: &str, hidden: &BTreeSet<String>) -> String {
    let mut out: String = parse(text)
        .into_iter()
        .filter(|(at, _)| at != repo)
        .map(|(at, name)| format!("{at}\t{name}\n"))
        .collect();
    for name in hidden {
        out.push_str(&format!("{repo}\t{name}\n"));
    }
    out
}

fn file() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "jellygit").map(|dirs| dirs.config_dir().join("hidden"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn saving_one_repository_leaves_the_others_alone() {
        let text = "/a\trefs/heads/x\n/b\trefs/tags/v1\n";
        let out = replace(text, "/a", &set(&["refs/heads/y"]));

        assert_eq!(out, "/b\trefs/tags/v1\n/a\trefs/heads/y\n");
    }

    #[test]
    fn showing_everything_again_drops_the_repository() {
        let out = replace("/a\trefs/heads/x\n", "/a", &BTreeSet::new());
        assert_eq!(out, "");
    }

    #[test]
    fn a_line_this_build_did_not_write_is_skipped() {
        let pairs = parse("nonsense\n/a\trefs/heads/x\n\t\n");
        assert_eq!(pairs, [("/a".to_owned(), "refs/heads/x".to_owned())]);
    }
}
