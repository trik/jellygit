//! The command palette, on <kbd>⌘</kbd><kbd>K</kbd>.
//!
//! The design system names it once — `AppShell.jsx`'s status bar carries a
//! `Command palette ⌘K` hint — and specifies nothing else about it: no
//! component, no list of commands, no matching rule. So the shape here is this
//! port's, and the parts worth arguing about are kept as plain functions with
//! tests rather than buried in a frame callback.
//!
//! Named `commands` rather than `palette` because the front ends' `Palette` is
//! the colour one, and two Palettes in one binary is a coin flip at every call
//! site.

/// Something the palette can do, and what to call it.
///
/// The action is an [`Action`] rather than a closure: the app has to match on
/// it anyway to reach its own state, and a boxed `FnMut` over `&mut App` would
/// mean the palette borrowing the thing it is drawn by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// What the palette lists. Matched against.
    pub label: String,
    /// The group it belongs to, shown muted after the label. Also matched
    /// against, so "branch main" finds a checkout without knowing the wording.
    pub group: &'static str,
    /// The shortcut that does the same thing, where there is one.
    pub shortcut: Option<&'static str>,
    pub action: Action,
}

/// What running a command asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Go(Screen),
    Open,
    /// A tab with nothing open yet, to pick a repository in.
    NewTab,
    /// Shut the tab in front. Not "quit": the last one leaves an empty tab.
    CloseTab,
    Refresh,
    Fetch,
    Pull,
    Push,
    /// Push, replacing what the remote's branch holds as far as it was fetched.
    PushForced,
    NewBranch,
    Checkout(String),
    Stashes,
    Stash,
    ToggleTheme,
    Find,
    Scope(Scoped),
}

/// The screens the palette can jump to, named here rather than reaching for
/// `app::View` so this module stays free of the app's own state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    History,
    Changes,
    Conflicts,
    Clone,
    Settings,
}

/// Mirrors `jg_git::Scope`, for the same reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scoped {
    All,
    Local,
    Remote,
}

/// Characters after which the next one starts a word.
fn is_boundary(c: char) -> bool {
    c.is_whitespace() || matches!(c, '-' | '_' | '/' | '.' | ':')
}

/// How well `needle` matches `haystack`, or `None` when it does not match at
/// all. Higher is better.
///
/// Matching is by **subsequence**, not substring: `gth` finds *Go to History*,
/// which is the thing a palette is for — you type the shape of what you want
/// rather than a prefix of its name. Scoring then has to put the sensible
/// answer first, because subsequence matching alone matches far too much.
///
/// Three things earn points, in the order they matter:
/// - a character landing at the **start of a word**, which is how initialisms
///   like `gth` are meant to win;
/// - a character **following the last match**, so a real substring beats the
///   same letters scattered through a longer label;
/// - matching **early**, as a tie-break, so *Fetch* outranks *Refresh* on `fe`.
pub fn score(haystack: &str, needle: &str) -> Option<i32> {
    // A boundary is the strongest single signal, but a *run* has to come close
    // to it: at 4 a three-letter run scored exactly the same as the same three
    // letters scattered across two word starts, so `sta` ranked *Set the
    // applied* level with *Stash*. Two consecutive characters now outweigh one
    // boundary, which is the ordering the test names.
    const BOUNDARY: i32 = 8;
    const CONSECUTIVE: i32 = 6;
    const MATCHED: i32 = 1;

    let needle = needle.trim();
    if needle.is_empty() {
        return Some(0);
    }

    let hay: Vec<char> = haystack.chars().flat_map(char::to_lowercase).collect();
    let mut wanted = needle.chars().flat_map(char::to_lowercase).peekable();

    let mut total = 0;
    let mut last: Option<usize> = None;
    let mut first: Option<usize> = None;

    for (at, &c) in hay.iter().enumerate() {
        let Some(&want) = wanted.peek() else { break };
        if c != want {
            continue;
        }
        wanted.next();

        total += MATCHED;
        if at == 0
            || hay
                .get(at.wrapping_sub(1))
                .copied()
                .is_some_and(is_boundary)
        {
            total += BOUNDARY;
        }
        if last == Some(at.wrapping_sub(1)) {
            total += CONSECUTIVE;
        }
        last = Some(at);
        first.get_or_insert(at);
    }

    if wanted.peek().is_some() {
        return None;
    }

    // A small tie-break rather than a real term: it must not be able to
    // outweigh a boundary match somewhere further along a long label.
    Some(total - (first.unwrap_or(0) as i32).min(BOUNDARY - 1))
}

/// The commands matching `query`, best first.
///
/// Ties keep the order they were given in, which is the order the app lists
/// them — so an empty query shows the palette's own idea of what matters most
/// rather than something alphabetical.
pub fn matching<'a>(commands: &'a [Command], query: &str) -> Vec<&'a Command> {
    let mut scored: Vec<(i32, usize, &Command)> = commands
        .iter()
        .enumerate()
        .filter_map(|(n, c)| {
            // The group is matched too, but at a discount: "branch" should find
            // every checkout, without a command whose *label* says branch being
            // beaten by one that merely belongs to that group.
            let label = score(&c.label, query);
            let group = score(c.group, query).map(|s| s / 2);
            label.into_iter().chain(group).max().map(|s| (s, n, c))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, c)| c).collect()
}

/// The palette's own state: whether it is open, what has been typed, and which
/// row is in hand.
#[derive(Default)]
pub struct Commands {
    pub open: bool,
    pub query: String,
    /// Index into the *matching* list, not into the command list.
    pub at: usize,
    /// Whether the text box has been given focus since it opened. Asked once,
    /// on the frame it opens: asking every frame is what made the tag dialog's
    /// second field impossible to type into.
    pub focused: bool,
}

impl Commands {
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.at = 0;
        self.focused = false;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.at = 0;
    }

    /// Move the cursor `by` rows through a list of `len`, wrapping.
    ///
    /// Wrapping because a palette is a short list and reaching the end of it by
    /// holding a key is not a reason to stop.
    pub fn step(&mut self, by: isize, len: usize) {
        if len == 0 {
            self.at = 0;
            return;
        }
        self.at = (self.at as isize + by).rem_euclid(len as isize) as usize;
    }

    /// Keep the cursor inside the list after the query changed.
    pub fn clamp(&mut self, len: usize) {
        if self.at >= len {
            self.at = len.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(label: &str, group: &'static str) -> Command {
        Command {
            label: label.into(),
            group,
            shortcut: None,
            action: Action::Refresh,
        }
    }

    #[test]
    fn a_substring_matches() {
        assert!(score("Go to History", "history").is_some());
    }

    #[test]
    fn an_initialism_matches_because_matching_is_by_subsequence() {
        // The whole point of a palette: type the shape, not the prefix.
        assert!(score("Go to History", "gth").is_some());
    }

    #[test]
    fn letters_in_the_wrong_order_do_not_match() {
        assert_eq!(score("Go to History", "hgt"), None);
    }

    #[test]
    fn a_letter_that_is_not_there_does_not_match() {
        assert_eq!(score("Fetch", "fz"), None);
    }

    #[test]
    fn an_empty_query_matches_everything() {
        assert_eq!(score("anything at all", ""), Some(0));
        assert_eq!(score("anything at all", "   "), Some(0));
    }

    #[test]
    fn matching_ignores_case_on_both_sides() {
        assert!(score("Push", "PUSH").is_some());
        assert!(score("PUSH", "push").is_some());
    }

    /// `fe` should find Fetch before Refresh: the F starts a word in one and
    /// sits inside a word in the other.
    #[test]
    fn a_word_boundary_beats_the_middle_of_a_word() {
        assert!(score("Fetch", "fe") > score("Refresh", "fe"));
    }

    /// Both have `n` at the start; the difference is where the `b` lands.
    #[test]
    fn a_second_word_beats_the_middle_of_the_first() {
        assert!(score("New branch", "nb") > score("Number", "nb"));
    }

    #[test]
    fn a_run_of_letters_beats_the_same_letters_scattered() {
        assert!(score("Stash", "sta") > score("Set the applied", "sta"));
    }

    /// The tie-break must stay a tie-break. `pull` is a whole word in both, but
    /// starting the label is worth something.
    #[test]
    fn matching_early_breaks_a_tie_without_overturning_one() {
        assert!(score("Pull", "pull") > score("Force pull", "pull"));
        // ...and does not beat a boundary match further along.
        assert!(score("Xy pull", "pull") > score("Pxuxlxl", "pull"));
    }

    #[test]
    fn the_best_match_is_listed_first() {
        let commands = vec![
            cmd("Refresh", "Repository"),
            cmd("Fetch", "Remote"),
            cmd("Go to Settings", "Go"),
        ];

        let found = matching(&commands, "fe");

        assert_eq!(found[0].label, "Fetch");
    }

    #[test]
    fn the_group_is_matched_too() {
        let commands = vec![cmd("main", "Check out branch")];

        assert_eq!(matching(&commands, "branch").len(), 1);
    }

    /// A command whose *label* says it beats one that only belongs to the
    /// group, or typing "branch" would bury `New branch…` under every checkout.
    #[test]
    fn a_label_match_outranks_a_group_match() {
        let commands = vec![
            cmd("main", "Check out branch"),
            cmd("New branch…", "Repository"),
        ];

        let found = matching(&commands, "branch");

        assert_eq!(found[0].label, "New branch…");
    }

    #[test]
    fn nothing_matching_is_an_empty_list_rather_than_everything() {
        let commands = vec![cmd("Refresh", "Repository")];

        assert!(matching(&commands, "zzzz").is_empty());
    }

    #[test]
    fn an_empty_query_keeps_the_order_it_was_given() {
        let commands = vec![
            cmd("Refresh", "Repository"),
            cmd("Fetch", "Remote"),
            cmd("Push", "Remote"),
        ];

        let labels: Vec<&str> = matching(&commands, "")
            .iter()
            .map(|c| c.label.as_str())
            .collect();

        assert_eq!(labels, ["Refresh", "Fetch", "Push"]);
    }

    #[test]
    fn stepping_wraps_at_both_ends() {
        let mut palette = Commands::default();

        palette.step(-1, 3);
        assert_eq!(palette.at, 2, "stepping back from the top wraps to the end");

        palette.step(1, 3);
        assert_eq!(palette.at, 0, "and forward from the end wraps to the top");
    }

    #[test]
    fn stepping_an_empty_list_stays_put_rather_than_dividing_by_zero() {
        let mut palette = Commands::default();

        palette.step(1, 0);

        assert_eq!(palette.at, 0);
    }

    /// Typing narrows the list under the cursor, which would otherwise be left
    /// pointing past the end and run nothing — or the wrong thing.
    #[test]
    fn the_cursor_is_pulled_back_into_a_list_that_shrank() {
        let mut palette = Commands {
            at: 7,
            ..Default::default()
        };

        palette.clamp(3);

        assert_eq!(palette.at, 2);
    }

    #[test]
    fn opening_forgets_what_was_typed_last_time() {
        let mut palette = Commands {
            query: "old".into(),
            at: 4,
            ..Default::default()
        };

        palette.open();

        assert!(palette.query.is_empty());
        assert_eq!(palette.at, 0);
        assert!(!palette.focused, "the box has to be asked for focus again");
    }
}
