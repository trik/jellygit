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
//!
//! Each tab also keeps where it was in its history — the commit picked and
//! the one at the top of the view — so that it comes back looking at what it
//! was left looking at, not at the top of a list.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use jg_git::ObjectId;

/// The open repositories, and which one was in front.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub paths: Vec<PathBuf>,
    /// Index into `paths`. Always in range once [`Session::parse`] has run.
    pub current: usize,
    /// Where each repository was in its history, by path. Kept by commit
    /// rather than by row: a fetch between two runs puts new commits on top,
    /// and row 40 is then somewhere else entirely.
    pub places: BTreeMap<PathBuf, Place>,
    /// Where the window was and how big, the last time it was neither
    /// maximized nor minimized.
    pub window: Option<Window>,
}

/// The window's place on the desktop, in points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Window {
    /// The outer top-left corner, title bar included: what the window is
    /// placed by.
    pub x: i32,
    pub y: i32,
    /// The inside, without the title bar: what it is sized by.
    pub width: i32,
    pub height: i32,
    /// Maximized when it was closed. The size above is still kept, so
    /// un-maximizing goes back to it rather than to the default.
    pub maximized: bool,
}

/// Where a tab was in its history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// The commit that was selected.
    pub selected: Option<ObjectId>,
    /// The commit in the first row on screen.
    pub top: Option<ObjectId>,
}

impl Place {
    fn is_empty(&self) -> bool {
        self.selected.is_none() && self.top.is_none()
    }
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
        let places = self
            .places
            .iter()
            .filter(|(path, _)| paths.contains(path))
            .map(|(path, place)| (path.clone(), *place))
            .collect();

        Self {
            paths,
            current,
            places,
            window: self.window,
        }
    }

    /// `current` first, then one path per line, each followed by where it
    /// was, indented beneath it — so hand-editing it does something sensible,
    /// and a file from before places were kept reads as one with none.
    fn render(&self) -> String {
        let paths: Vec<&PathBuf> = self
            .paths
            .iter()
            // A path with a newline in it cannot go in a line-per-path file.
            // They are legal and essentially never used; the cost is that such
            // a tab does not come back.
            .filter(|path| !path.to_string_lossy().contains('\n'))
            .collect();

        let mut out = format!("current = {}\n", self.current.min(paths.len()));
        if let Some(w) = self.window {
            out.push_str(&format!(
                "window = {} {} {} {}{}\n",
                w.x,
                w.y,
                w.width,
                w.height,
                if w.maximized { " maximized" } else { "" }
            ));
        }
        for path in paths {
            out.push_str(&path.to_string_lossy());
            out.push('\n');
            let place = self.places.get(path).copied().unwrap_or_default();
            if let Some(id) = place.selected {
                out.push_str(&format!("  selected = {id}\n"));
            }
            if let Some(id) = place.top {
                out.push_str(&format!("  top = {id}\n"));
            }
        }
        out
    }

    fn parse(text: &str) -> Self {
        let mut current = 0;
        let mut paths: Vec<PathBuf> = Vec::new();
        let mut places: BTreeMap<PathBuf, Place> = BTreeMap::new();
        let mut window = None;

        let id = |hex: &str| ObjectId::from_hex(hex.trim().as_bytes()).ok();
        for line in text.lines().map(str::trim) {
            if line.is_empty() {
                continue;
            }
            if let Some(n) = line.strip_prefix("current = ") {
                current = n.trim().parse().unwrap_or(0);
                continue;
            }
            if let Some(w) = line.strip_prefix("window = ") {
                window = parse_window(w);
                continue;
            }
            // Where the path above it was; one with no path above it has
            // nothing to belong to.
            let selected = line.strip_prefix("selected = ").map(id);
            let top = line.strip_prefix("top = ").map(id);
            if selected.is_some() || top.is_some() {
                if let Some(path) = paths.last() {
                    let place = places.entry(path.clone()).or_default();
                    if let Some(selected) = selected {
                        place.selected = selected;
                    }
                    if let Some(top) = top {
                        place.top = top;
                    }
                }
                continue;
            }
            paths.push(PathBuf::from(line));
        }
        places.retain(|_, place| !place.is_empty());

        // A `current` past the end would open a session with nothing in front.
        if current >= paths.len() {
            current = 0;
        }
        Self {
            paths,
            current,
            places,
            window,
        }
    }
}

/// Read `x y width height`, and `maximized` after it if it was.
fn parse_window(text: &str) -> Option<Window> {
    let mut words = text.split_whitespace();
    let mut number = || words.next()?.parse::<i32>().ok();
    let (x, y, width, height) = (number()?, number()?, number()?, number()?);
    let maximized = words.next() == Some("maximized");
    // A window too small to find is no place to put one back.
    (width >= 100 && height >= 100).then_some(Window {
        x,
        y,
        width,
        height,
        maximized,
    })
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

    fn id(n: u8) -> ObjectId {
        ObjectId::from_bytes_or_panic(&[n; 20])
    }

    #[test]
    fn what_is_written_is_what_is_read_back() {
        let session = Session {
            paths: paths(&["/home/someone/code/thing", "/tmp/other"]),
            current: 1,
            ..Default::default()
        };

        assert_eq!(Session::parse(&session.render()), session);
    }

    /// Where each tab was comes back with it, against its own path.
    #[test]
    fn where_each_tab_was_is_read_back_with_it() {
        let mut session = Session {
            paths: paths(&["/a", "/b", "/c"]),
            current: 2,
            ..Default::default()
        };
        session.places.insert(
            PathBuf::from("/a"),
            Place {
                selected: Some(id(1)),
                top: Some(id(2)),
            },
        );
        session.places.insert(
            PathBuf::from("/c"),
            Place {
                selected: None,
                top: Some(id(3)),
            },
        );

        assert_eq!(Session::parse(&session.render()), session);
    }

    /// A file written before places were kept, or by hand with a hash that is
    /// not one, opens the tabs all the same.
    #[test]
    fn a_place_that_does_not_parse_is_no_place() {
        let session = Session::parse("current = 0\n/a\n  selected = nonsense\n/b\n");

        assert_eq!(session.paths, paths(&["/a", "/b"]));
        assert!(session.places.is_empty());
    }

    #[test]
    fn a_tab_that_is_dropped_takes_its_place_with_it() {
        let mut session = Session {
            paths: paths(&["/gone", "/here"]),
            ..Default::default()
        };
        let place = Place {
            selected: Some(id(1)),
            top: None,
        };
        session.places.insert(PathBuf::from("/gone"), place);
        session.places.insert(PathBuf::from("/here"), place);

        let alive = session.existing(|p| p != Path::new("/gone"));

        assert_eq!(alive.places.len(), 1);
        assert!(alive.places.contains_key(Path::new("/here")));
    }

    #[test]
    fn the_window_is_read_back_maximized_or_not() {
        for maximized in [false, true] {
            let session = Session {
                paths: paths(&["/a"]),
                window: Some(Window {
                    x: -1200,
                    y: 40,
                    width: 1280,
                    height: 800,
                    maximized,
                }),
                ..Default::default()
            };
            assert_eq!(Session::parse(&session.render()), session);
        }
    }

    #[test]
    fn a_window_that_does_not_parse_or_is_too_small_is_no_window() {
        assert_eq!(Session::parse("window = 1 2 three 4\n").window, None);
        assert_eq!(Session::parse("window = 0 0 10 10\n").window, None);
        assert!(
            Session::parse("window = 0 0 800 600\n/a\n").paths == paths(&["/a"]),
            "and it is not read as a path"
        );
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
            ..Default::default()
        };

        assert_eq!(Session::parse(&session.render()).paths, paths(&["/ok"]));
    }

    #[test]
    fn a_repository_that_has_gone_since_is_dropped() {
        let session = Session {
            paths: paths(&["/gone", "/still-here"]),
            current: 1,
            ..Default::default()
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
            ..Default::default()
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
