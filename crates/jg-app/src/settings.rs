//! What the Settings screen sets, and how it survives a restart.
//!
//! Stored as `key = value` lines, which is the shape git's own config has —
//! readable, diffable, and editable by hand when something here turns out to
//! have no control for it yet. Unknown keys are ignored and missing ones take
//! their default, so a file written by an older or newer build always loads:
//! that is the whole of the compatibility story, and the reason there is no
//! version field.
//!
//! Every setting here changes something the app actually does. Nothing is on
//! this screen that the rest of the code does not read — a switch wired to a
//! preference nobody consults is worse than an absent one.

use std::collections::BTreeSet;
use std::path::PathBuf;

use jg_git::Options;

/// The design system's `--row-h` and `--row-h-comfortable`.
pub const ROW_H: f32 = 28.0;
pub const ROW_H_COMFORTABLE: f32 = 34.0;

/// Which of the two themes is in force.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    Light,
    #[default]
    Dark,
}

impl Theme {
    pub fn toggled(self) -> Self {
        match self {
            Theme::Light => Theme::Dark,
            Theme::Dark => Theme::Light,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Theme::Light => "Light",
            Theme::Dark => "Dark",
        }
    }
}

/// How the Conflicts screen lays out the selected file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileView {
    /// Each conflict on its own, both sides next to each other.
    #[default]
    SideBySide,
    /// The whole file in one column, conflicts highlighted in place.
    Inline,
}

/// How tall a row in the commit list is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    /// 28px, the design system's `--row-h`.
    #[default]
    Compact,
    /// 34px, `--row-h-comfortable`: easier to hit with a trackpad.
    Comfortable,
}

impl Density {
    pub fn row_height(self) -> f32 {
        match self {
            Density::Compact => ROW_H,
            Density::Comfortable => ROW_H_COMFORTABLE,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Density::Compact => "28 px",
            Density::Comfortable => "34 px",
        }
    }
}

/// Where the commit detail sits beside the history.
///
/// The design system puts it at the **right**, 380px wide; this port grew it as
/// a bottom panel and never wrote down why, so right is the default and the
/// other is offered rather than imposed. Which one reads better depends on the
/// window: a wide screen has room beside the graph, a tall one does not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DetailSide {
    #[default]
    Right,
    Bottom,
}

impl DetailSide {
    pub fn label(self) -> &'static str {
        match self {
            DetailSide::Right => "Right",
            DetailSide::Bottom => "Below",
        }
    }
}

/// One of the lists the refs sidebar is divided into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Branches,
    Tags,
    Submodules,
    Stashes,
}

impl Section {
    /// In the order the sidebar draws them, which is also the order they are
    /// written to the settings file.
    pub const ALL: [Section; 4] = [
        Section::Branches,
        Section::Tags,
        Section::Submodules,
        Section::Stashes,
    ];

    /// What it is called in the settings file. Lower case and stable: this is
    /// a name a hand may well type, and it is not the heading on screen.
    fn key(self) -> &'static str {
        match self {
            Section::Branches => "branches",
            Section::Tags => "tags",
            Section::Submodules => "submodules",
            Section::Stashes => "stashes",
        }
    }
}

/// Which sections of the refs sidebar are folded away.
///
/// The one thing in here with no control on the Settings screen: it is set by
/// clicking a section's own heading, which is where anybody would look for it.
/// It is kept with the settings anyway rather than only for the life of the
/// window, because the section most worth folding — a `REMOTES` with four
/// hundred branches under it — is one somebody folds once and means for good.
///
/// A folded section says so with its chevron, so unlike a narrowed history
/// there is nothing here that can be silently in force and mistaken for
/// missing data.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Collapsed {
    /// A section's own key, or `remote/<name>` for the branches of one remote.
    /// A set rather than a flag each, because the remotes are not known until
    /// a repository is open and there may be any number of them.
    folded: BTreeSet<String>,
}

impl Collapsed {
    pub fn is(&self, section: Section) -> bool {
        self.folded.contains(section.key())
    }

    pub fn toggle(&mut self, section: Section) {
        Self::flip(&mut self.folded, section.key().to_owned());
    }

    /// Whether one remote's branches are folded away.
    ///
    /// By name, not by position: remotes come and go, and folding `upstream`
    /// must not turn into folding whatever takes its place in the list.
    pub fn is_remote(&self, name: &str) -> bool {
        self.folded.contains(&Self::remote_key(name))
    }

    pub fn toggle_remote(&mut self, name: &str) {
        Self::flip(&mut self.folded, Self::remote_key(name));
    }

    /// Whether a folder of refs is folded away. `key` names the list it is in
    /// and its path there — `branches/feature`, `remote/origin/feature` — so
    /// a `feature` folder of tags folds apart from one of branches.
    ///
    /// Open unless folded, as the sections are: a folder nobody has touched
    /// shows what is in it.
    pub fn is_folder(&self, key: &str) -> bool {
        self.folded.contains(&Self::folder_key(key))
    }

    pub fn toggle_folder(&mut self, key: &str) {
        Self::flip(&mut self.folded, Self::folder_key(key));
    }

    fn folder_key(key: &str) -> String {
        format!("folder/{key}")
    }

    /// Prefixed, so that a remote called `tags` is not the `TAGS` section.
    fn remote_key(name: &str) -> String {
        format!("remote/{name}")
    }

    fn flip(set: &mut BTreeSet<String>, key: String) {
        if !set.remove(&key) {
            set.insert(key);
        }
    }

    /// The folded ones by name, comma-separated. Empty where none are, which
    /// is the ordinary case and reads better in the file than a list of
    /// `= false` lines.
    fn render(&self) -> String {
        self.folded.iter().cloned().collect::<Vec<_>>().join(",")
    }

    /// Names this build knows, ignoring the rest — a file written by a build
    /// with a section this one does not have still folds what it can. A
    /// `remote/…` key is kept whatever it names, because the remote it belongs
    /// to may simply not be configured in *this* repository.
    fn parse(value: &str) -> Self {
        let mut out = Self::default();
        for name in value.split(',').map(str::trim) {
            let known = Section::ALL.iter().any(|s| s.key() == name)
                || name.starts_with("remote/") && name.len() > "remote/".len()
                || name.starts_with("folder/") && name.len() > "folder/".len();
            if known {
                out.folded.insert(name.to_owned());
            }
        }
        out
    }
}

/// Everything the Settings screen can change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub theme: Theme,
    pub density: Density,
    /// How much history is read. Bounds the work for a pathological repository
    /// rather than the one being looked at.
    pub history_limit: usize,
    /// Untouched lines shown around a conflict. Its own setting rather than
    /// sharing the diff's: a conflict is read to decide between two versions,
    /// which usually wants more of the file around it than a diff does.
    pub conflict_context: usize,
    /// Which of the two conflict views opens first.
    pub conflict_view: FileView,
    /// Which side of the history the commit detail opens on.
    pub detail_side: DetailSide,
    /// Whether `pull` asks how to reconcile a divergence, or always rebases.
    /// Asking is the default — which history to write is the user's to choose,
    /// not something a client should decide on their behalf.
    pub pull_asks: bool,
    /// Whether a clone brings its submodules down too, once the repository
    /// itself is down. On by default: a repository with submodules is rarely
    /// usable without them.
    pub clone_submodules: bool,
    /// What the first branch of a repository created here is called.
    ///
    /// `main`, because that is what this app's author wanted and what most
    /// hosts now default to. **Cleared, git decides** out of its own
    /// `init.defaultBranch` — which keeps the door open for anyone whose
    /// answer is different, without making them fight a client that only has
    /// one.
    pub initial_branch: String,
    /// Whether the repository is watched, so that a change made elsewhere shows
    /// up without pressing Refresh. On by default; offered because watching is
    /// a per-directory cost on Linux and a very large working tree can exhaust
    /// what the kernel will allow.
    pub watch_files: bool,
    /// Whether long lines in a diff wrap, or scroll sideways. Off by default:
    /// a wrapped line reads as two, which is the wrong first impression of a
    /// diff, and the numbers stay put while the code scrolls.
    pub diff_wrap: bool,
    /// Which sections of the refs sidebar are folded away.
    pub collapsed: Collapsed,
    /// The choices the repository layer is read with.
    pub options: Options,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            density: Density::default(),
            history_limit: 100_000,
            conflict_context: 3,
            conflict_view: FileView::default(),
            detail_side: DetailSide::default(),
            pull_asks: true,
            clone_submodules: true,
            initial_branch: "main".to_owned(),
            watch_files: true,
            diff_wrap: false,
            collapsed: Collapsed::default(),
            options: Options::default(),
        }
    }
}

impl Settings {
    /// Read them, or the defaults where there is nothing to read.
    pub fn load() -> Self {
        file()
            .and_then(|file| std::fs::read_to_string(file).ok())
            .map(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    /// Write them out. A failure is not reported: the consequence is that a
    /// choice does not outlive the window, and there is nothing useful to say
    /// about it in the middle of a settings screen.
    pub fn save(&self) {
        let Some(file) = file() else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, self.render());
    }

    fn parse(text: &str) -> Self {
        let mut out = Self::default();

        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());

            // A value that will not parse leaves the default in place. The
            // alternative is refusing to start over one bad line.
            match key {
                "theme" => {
                    out.theme = if value == "light" {
                        Theme::Light
                    } else {
                        Theme::Dark
                    }
                }
                "density" => {
                    out.density = if value == "comfortable" {
                        Density::Comfortable
                    } else {
                        Density::Compact
                    }
                }
                "history-limit" => set(&mut out.history_limit, value),
                "diff-context" => set(&mut out.options.diff_context, value),
                "conflict-context" => set(&mut out.conflict_context, value),
                "conflict-view" => {
                    out.conflict_view = if value == "inline" {
                        FileView::Inline
                    } else {
                        FileView::SideBySide
                    }
                }
                "detail-side" => {
                    out.detail_side = if value == "bottom" {
                        DetailSide::Bottom
                    } else {
                        DetailSide::Right
                    }
                }
                "pull-asks" => set(&mut out.pull_asks, value),
                "clone-submodules" => set(&mut out.clone_submodules, value),
                // Not `set`: any string is a legal value here, including the
                // empty one, which means "let git decide".
                "initial-branch" => out.initial_branch = value.to_owned(),
                "watch-files" => set(&mut out.watch_files, value),
                "diff-wrap" => set(&mut out.diff_wrap, value),
                // Not `set` either: this is a list of names, and an empty one
                // — nothing folded — is a legal value rather than a failure.
                "collapsed" => out.collapsed = Collapsed::parse(value),
                "fetch-prunes" => set(&mut out.options.fetch_prunes, value),
                "untracked-files-all" => set(&mut out.options.untracked_all, value),
                "countable-bytes" => set(&mut out.options.countable_bytes, value),
                "countable-untracked" => set(&mut out.options.countable_untracked, value),
                _ => {}
            }
        }

        out
    }

    fn render(&self) -> String {
        let theme = match self.theme {
            Theme::Light => "light",
            Theme::Dark => "dark",
        };
        let density = match self.density {
            Density::Compact => "compact",
            Density::Comfortable => "comfortable",
        };
        let view = match self.conflict_view {
            FileView::SideBySide => "side-by-side",
            FileView::Inline => "inline",
        };
        let side = match self.detail_side {
            DetailSide::Right => "right",
            DetailSide::Bottom => "bottom",
        };
        let o = &self.options;

        format!(
            "# jellygit settings. Written by the Settings screen; safe to edit.\n\
             theme = {theme}\n\
             density = {density}\n\
             history-limit = {}\n\
             diff-context = {}\n\
             conflict-context = {}\n\
             conflict-view = {view}\n\
             detail-side = {side}\n\
             pull-asks = {}\n\
             clone-submodules = {}\n\
             initial-branch = {}\n\
             watch-files = {}\n\
             diff-wrap = {}\n\
             collapsed = {}\n\
             fetch-prunes = {}\n\
             untracked-files-all = {}\n\
             countable-bytes = {}\n\
             countable-untracked = {}\n",
            self.history_limit,
            o.diff_context,
            self.conflict_context,
            self.pull_asks,
            self.clone_submodules,
            self.initial_branch,
            self.watch_files,
            self.diff_wrap,
            self.collapsed.render(),
            o.fetch_prunes,
            o.untracked_all,
            o.countable_bytes,
            o.countable_untracked,
        )
    }
}

/// Take `value` where it parses, and leave the default where it does not.
fn set<T: std::str::FromStr>(field: &mut T, value: &str) {
    if let Ok(parsed) = value.parse() {
        *field = parsed;
    }
}

/// `<config>/jellygit/settings`, beside the recent list.
fn file() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "jellygit")
        .map(|dirs| dirs.config_dir().join("settings"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_what_is_read_back() {
        let settings = Settings {
            theme: Theme::Light,
            density: Density::Comfortable,
            history_limit: 250_000,
            conflict_context: 8,
            conflict_view: FileView::Inline,
            detail_side: DetailSide::Bottom,
            pull_asks: false,
            clone_submodules: false,
            initial_branch: "trunk".to_owned(),
            watch_files: false,
            diff_wrap: true,
            collapsed: Collapsed::parse("branches,submodules"),
            options: Options {
                diff_context: 6,
                untracked_all: false,
                countable_bytes: 4096,
                countable_untracked: 20,
                fetch_prunes: true,
            },
        };

        assert_eq!(Settings::parse(&settings.render()), settings);
    }

    /// Off by omission would mean an existing settings file silently turning
    /// the feature off for everyone who has one.
    #[test]
    fn a_settings_file_written_before_the_watcher_existed_still_watches() {
        assert!(Settings::parse("theme = light\n").watch_files);
    }

    #[test]
    fn a_new_repository_starts_on_main_unless_told_otherwise() {
        assert_eq!(Settings::default().initial_branch, "main");
    }

    /// Not a value that failed to parse — an answer. It means "whatever git's
    /// own `init.defaultBranch` says", so it has to survive the round trip
    /// rather than falling back to the default.
    #[test]
    fn an_empty_branch_name_is_kept_rather_than_defaulted() {
        let settings = Settings {
            initial_branch: String::new(),
            ..Settings::default()
        };

        assert_eq!(Settings::parse(&settings.render()).initial_branch, "");
    }

    #[test]
    fn the_detail_opens_on_the_right_until_it_is_told_otherwise() {
        // The design system's placement, and the one the port has to be asked
        // to leave.
        assert_eq!(Settings::default().detail_side, DetailSide::Right);
    }

    #[test]
    fn an_unreadable_side_falls_back_to_the_design_rather_than_to_nothing() {
        let settings = Settings::parse("detail-side = sideways\n");
        assert_eq!(settings.detail_side, DetailSide::Right);
    }

    #[test]
    fn the_defaults_survive_the_round_trip_too() {
        let settings = Settings::default();

        assert_eq!(Settings::parse(&settings.render()), settings);
    }

    #[test]
    fn nothing_at_all_is_the_defaults() {
        assert_eq!(Settings::parse(""), Settings::default());
    }

    #[test]
    fn a_key_this_build_does_not_know_is_ignored_rather_than_fatal() {
        // Written by a newer build, or by a hand that guessed. The rest of the
        // file still has to load.
        let text = "theme = light\nwhat-is-this = 12\nhistory-limit = 500\n";

        let settings = Settings::parse(text);

        assert_eq!(settings.theme, Theme::Light);
        assert_eq!(settings.history_limit, 500);
    }

    #[test]
    fn a_value_that_makes_no_sense_leaves_the_default_alone() {
        let settings = Settings::parse("history-limit = ninety\ndiff-context = -1\n");

        assert_eq!(settings.history_limit, Settings::default().history_limit);
        assert_eq!(
            settings.options.diff_context,
            Settings::default().options.diff_context
        );
    }

    #[test]
    fn comments_and_blank_lines_are_not_settings() {
        let settings = Settings::parse("\n# theme = light\n\n   \ntheme = light\n");

        assert_eq!(settings.theme, Theme::Light);
    }

    #[test]
    fn every_section_starts_open() {
        for section in Section::ALL {
            assert!(!Collapsed::default().is(section));
        }
    }

    /// Remotes are folded by name, one section each. Position would be the
    /// wrong key: remotes come and go, and folding `upstream` must not become
    /// folding whatever takes its place in the list.
    #[test]
    fn a_folded_remote_survives_the_round_trip_under_its_own_name() {
        let mut collapsed = Collapsed::default();
        collapsed.toggle_remote("upstream");
        let settings = Settings {
            collapsed: collapsed.clone(),
            ..Settings::default()
        };

        let read = Settings::parse(&settings.render()).collapsed;

        assert!(read.is_remote("upstream"));
        assert!(!read.is_remote("origin"));
        assert!(!read.is(Section::Branches));
    }

    /// A folder of refs is folded by the list it is in and its path there, so
    /// a `feature` folder of tags is not the `feature` folder of branches.
    #[test]
    fn a_folded_folder_survives_the_round_trip_in_its_own_list() {
        let mut collapsed = Collapsed::default();
        collapsed.toggle_folder("branches/feature");
        collapsed.toggle_folder("remote/origin/feature/ui");
        let settings = Settings {
            collapsed: collapsed.clone(),
            ..Settings::default()
        };

        let read = Settings::parse(&settings.render()).collapsed;

        assert!(read.is_folder("branches/feature"));
        assert!(read.is_folder("remote/origin/feature/ui"));
        assert!(!read.is_folder("tags/feature"));
        assert!(!read.is_remote("origin"));
    }

    /// A remote may be called anything a branch may be called, including the
    /// name of a section — so the two live in one file without colliding.
    #[test]
    fn a_remote_named_after_a_section_is_not_that_section() {
        let mut collapsed = Collapsed::default();
        collapsed.toggle_remote("tags");

        assert!(collapsed.is_remote("tags"));
        assert!(!collapsed.is(Section::Tags));
    }

    #[test]
    fn which_sections_are_folded_survives_the_round_trip() {
        let mut collapsed = Collapsed::default();
        collapsed.toggle(Section::Tags);
        collapsed.toggle(Section::Submodules);
        let settings = Settings {
            collapsed,
            ..Settings::default()
        };

        let read = Settings::parse(&settings.render());

        assert!(read.collapsed.is(Section::Tags));
        assert!(read.collapsed.is(Section::Submodules));
        assert!(!read.collapsed.is(Section::Branches));
    }

    /// Written by a build that had a section this one does not, or by a hand.
    /// The names it does know still have to fold.
    #[test]
    fn a_section_name_this_build_does_not_know_is_ignored() {
        let collapsed = Settings::parse("collapsed = tags, stashes\n").collapsed;

        assert!(collapsed.is(Section::Tags));
        assert!(!collapsed.is(Section::Branches));
    }

    #[test]
    fn a_density_is_the_row_height_the_design_system_names() {
        assert_eq!(Density::Compact.row_height(), 28.0);
        assert_eq!(Density::Comfortable.row_height(), 34.0);
    }
}
