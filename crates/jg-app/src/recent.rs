//! Repositories opened before, so the Welcome and Clone screens can offer
//! them back.
//!
//! The only thing jellygit keeps between runs. It is a list of paths and
//! nothing else — not window size, not the last selection — because a wrong or
//! stale entry here costs a click, and there is nothing in it worth a migration
//! when the format changes.
//!
//! The list algebra, the file format and how a path is read out are pure
//! functions; the two calls that touch the disk are the only part that cannot
//! be tested by inspection.

use std::path::{Path, PathBuf};

/// How many to keep. Long enough to cover what someone moves between in a week,
/// short enough that the screen does not need to scroll to get past it.
const KEEP: usize = 8;

/// Repositories opened before, most recent first.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Recent {
    paths: Vec<PathBuf>,
}

/// A list as given, written nowhere: for a start that must not touch the
/// user's own.
impl From<Vec<PathBuf>> for Recent {
    fn from(paths: Vec<PathBuf>) -> Self {
        Self { paths }
    }
}

impl Recent {
    /// Read the list, or an empty one where there is nothing to read. A
    /// missing, unreadable or nonsensical file is not worth reporting: the
    /// consequence is a short list.
    pub fn load() -> Self {
        let paths = file()
            .and_then(|file| std::fs::read_to_string(file).ok())
            .map(|text| parse(&text))
            .unwrap_or_default();

        Self { paths }
    }

    /// Put `path` at the front, and write the list out.
    pub fn remember(&mut self, path: &Path) {
        self.paths = remembered(&self.paths, path, KEEP);

        if let Some(file) = file() {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(file, render(&self.paths));
        }
    }

    /// Most recent first.
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// Where this user keeps repositories, as far as anything here can tell:
    /// the directory the most recent one sits in, and the home directory until
    /// there is one. Somewhere to put a clone that is not the working
    /// directory of a window, which means nothing to whoever opened it.
    pub fn parent(&self) -> Option<PathBuf> {
        self.paths
            .first()
            .and_then(|path| path.parent())
            .map(Path::to_path_buf)
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
    }
}

/// `<config>/jellygit/recent`, per the platform's own convention.
fn file() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "jellygit").map(|dirs| dirs.config_dir().join("recent"))
}

/// `path` at the front, itself removed from wherever it was, capped at `keep`.
///
/// Opening something already in the list moves it rather than duplicating it,
/// which is what makes the list stay useful instead of filling up with the one
/// repository someone works in every day.
fn remembered(list: &[PathBuf], path: &Path, keep: usize) -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(list.len().min(keep) + 1);
    out.push(path.to_path_buf());
    out.extend(list.iter().filter(|p| p.as_path() != path).cloned());
    out.truncate(keep);
    out
}

/// One path per line, blanks skipped.
fn parse(text: &str) -> Vec<PathBuf> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// One path per line.
///
/// A path containing a newline cannot be written to a line-per-path file and is
/// dropped rather than corrupting the entries after it. They are legal and
/// essentially never used; the cost of one is that it is not offered back.
fn render(list: &[PathBuf]) -> String {
    list.iter()
        .map(|path| path.to_string_lossy().into_owned())
        .filter(|path| !path.contains('\n'))
        .map(|path| path + "\n")
        .collect()
}

/// A remembered repository, as a row shows it: what it is called, and where
/// it lives.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    /// The folder's own name, which is what anyone calls the repository.
    pub name: String,
    /// The directory it sits in, with the home directory written `~`. Empty
    /// where there is nothing above it to name.
    pub parent: String,
}

/// Read `path` out as a name and a place.
///
/// The name leads because that is what the repository is called; the place is
/// there to tell two checkouts of the same project apart, which is the whole
/// reason the full path is on the row at all. `home` is shortened to `~`
/// because it prefixes nearly every entry, and a column where every row starts
/// with the same twelve characters is a column that has stopped saying
/// anything.
pub fn describe(path: &Path, home: Option<&Path>) -> Entry {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    let parent = match path.parent() {
        None => String::new(),
        Some(parent) => match home.and_then(|home| parent.strip_prefix(home).ok()) {
            // Component-wise, so `/home/mel` beside a home of `/home/me` is
            // left alone rather than shortened to `~l`.
            Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
            Some(rest) => format!("~/{}", rest.display()),
            None => parent.display().to_string(),
        },
    };

    Entry { name, parent }
}

/// Where this user's home is, for [`describe`]. `None` where the platform
/// cannot say, which costs a longer row and nothing else.
pub fn home() -> Option<PathBuf> {
    directories::UserDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn the_newest_goes_to_the_front() {
        let list = paths(&["/a", "/b"]);

        assert_eq!(
            remembered(&list, Path::new("/c"), 8),
            paths(&["/c", "/a", "/b"])
        );
    }

    #[test]
    fn opening_one_again_moves_it_rather_than_repeating_it() {
        let list = paths(&["/a", "/b", "/c"]);

        assert_eq!(
            remembered(&list, Path::new("/c"), 8),
            paths(&["/c", "/a", "/b"])
        );
    }

    #[test]
    fn the_list_stops_at_the_cap_and_the_oldest_is_what_goes() {
        let list = paths(&["/a", "/b", "/c"]);

        assert_eq!(
            remembered(&list, Path::new("/d"), 3),
            paths(&["/d", "/a", "/b"])
        );
    }

    #[test]
    fn a_file_that_makes_no_sense_reads_as_an_empty_list() {
        assert_eq!(parse(""), paths(&[]));
        assert_eq!(parse("\n\n   \n"), paths(&[]));
    }

    #[test]
    fn what_is_written_is_what_is_read_back() {
        let list = paths(&["/home/someone/code/thing", "/tmp/other"]);

        assert_eq!(parse(&render(&list)), list);
    }

    #[test]
    fn a_path_with_a_newline_in_it_is_dropped_rather_than_splitting_in_two() {
        let list = paths(&["/ok", "/two\nlines", "/also-ok"]);

        assert_eq!(parse(&render(&list)), paths(&["/ok", "/also-ok"]));
    }

    fn described(path: &str, home: Option<&str>) -> (String, String) {
        let entry = describe(Path::new(path), home.map(Path::new));
        (entry.name, entry.parent)
    }

    #[test]
    fn a_repository_is_named_after_its_folder_and_placed_by_what_is_above_it() {
        assert_eq!(
            described("/opt/src/thing", None),
            ("thing".to_owned(), "/opt/src".to_owned())
        );
    }

    #[test]
    fn home_is_written_as_a_tilde() {
        assert_eq!(
            described("/home/me/code/thing", Some("/home/me")),
            ("thing".to_owned(), "~/code".to_owned())
        );
        assert_eq!(
            described("/home/me/thing", Some("/home/me")),
            ("thing".to_owned(), "~".to_owned()),
            "a repository directly in home has nothing left to say after the tilde"
        );
    }

    /// The shortening is by directory, not by characters. `/home/mel` starts
    /// with `/home/me` and is somebody else's home entirely.
    #[test]
    fn a_home_that_is_merely_a_prefix_of_the_path_is_not_shortened() {
        assert_eq!(
            described("/home/mel/thing", Some("/home/me")),
            ("thing".to_owned(), "/home/mel".to_owned())
        );
    }

    #[test]
    fn somewhere_else_entirely_keeps_its_full_path() {
        assert_eq!(
            described("/mnt/work/thing", Some("/home/me")),
            ("thing".to_owned(), "/mnt/work".to_owned())
        );
    }

    /// A repository at the root of a filesystem, or of a mount. There is
    /// nothing above it to name, and the row shows the name alone.
    #[test]
    fn a_path_with_nothing_above_it_has_no_place_to_show() {
        assert_eq!(described("/", None), ("/".to_owned(), String::new()));
    }
}
