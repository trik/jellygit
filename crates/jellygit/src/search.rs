//! Finding a commit in the history that is loaded.
//!
//! **Searching marks rows; it does not filter them.** The design system's
//! `HistoryScreen` filters its array and hands the remainder to `CommitGraph`,
//! which works there because its mock commits carry their lane as a property.
//! Real lanes are computed from parent links, so a filtered list would have to
//! be laid out again over the subset — and a commit whose parent had been
//! filtered out would come back a root. The graph would draw a history that
//! never happened, which is a strange thing for a graph-first client to do to
//! itself. So every row stays where it is, the ones that do not match fade, and
//! stepping between matches selects them.
//!
//! The window that is loaded is the window that is searched. It is bounded by
//! the history limit in the settings, and the box says how many commits that
//! is rather than implying the whole repository.

use jg_git::Commit;

/// A query, and where it has got to in its matches.
#[derive(Default)]
pub struct Search {
    /// What is typed. Blank means no search is running.
    pub query: String,
    /// Rows that match, ascending.
    matches: Vec<usize>,
    /// Which of `matches` is current. Meaningless when `matches` is empty.
    at: usize,
}

impl Search {
    /// Whether a search is running at all.
    pub fn is_active(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// Work out what matches now, keeping the place as far as it survives.
    ///
    /// Called when the query changes and when the history is read again — a
    /// row index means nothing across a reload, so the matches cannot be kept.
    pub fn run(&mut self, commits: &[Commit]) {
        let was = self.current();
        self.matches = find(commits, &self.query);
        self.at = match was {
            // Staying on the row already being looked at is what narrowing a
            // query means; failing that, the next one down, so typing walks
            // forwards rather than jumping back to the top of the history.
            Some(row) => self
                .matches
                .iter()
                .position(|&m| m >= row)
                .unwrap_or_default(),
            None => 0,
        };
    }

    /// How many rows match.
    pub fn hits(&self) -> usize {
        self.matches.len()
    }

    /// Whether `row` is one of them.
    pub fn is_hit(&self, row: usize) -> bool {
        self.matches.binary_search(&row).is_ok()
    }

    /// The row the search is on, if it is on one.
    pub fn current(&self) -> Option<usize> {
        self.matches.get(self.at).copied()
    }

    /// Move to the next match, or the previous one, wrapping at either end.
    pub fn step(&mut self, forward: bool) -> Option<usize> {
        if self.matches.is_empty() {
            return None;
        }
        let last = self.matches.len() - 1;
        self.at = match forward {
            true if self.at >= last => 0,
            true => self.at + 1,
            false if self.at == 0 => last,
            false => self.at - 1,
        };
        self.current()
    }

    /// What to show beside the box: which match of how many, counted from one.
    pub fn label(&self) -> String {
        if !self.is_active() {
            String::new()
        } else if self.matches.is_empty() {
            "no matches".to_owned()
        } else {
            format!("{} of {}", self.at + 1, self.matches.len())
        }
    }

    pub fn clear(&mut self) {
        self.query.clear();
        self.matches.clear();
        self.at = 0;
    }
}

/// The rows of `commits` that `query` matches, ascending.
fn find(commits: &[Commit], query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    commits
        .iter()
        .enumerate()
        .filter(|(_, c)| hit(&c.summary, &c.author_name, &c.id.to_string(), &needle))
        .map(|(i, _)| i)
        .collect()
}

/// Whether one commit matches an already-lowercased `needle`.
///
/// Summary and author are matched anywhere inside — a subject is a sentence and
/// an author is looked for by surname as often as by first name. A hash is
/// matched only from its **start**, because that is the only part of one anybody
/// types or pastes; a substring match would have `abc` hitting a thousand
/// commits in a large repository and drown the two rows that were meant.
fn hit(summary: &str, author: &str, hash: &str, needle: &str) -> bool {
    summary.to_lowercase().contains(needle)
        || author.to_lowercase().contains(needle)
        || hash.starts_with(needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jg_git::ObjectId;

    /// A commit with just the fields a search reads.
    fn commit(hash: &str, summary: &str, author: &str) -> Commit {
        Commit {
            id: ObjectId::from_hex(hash.as_bytes()).expect("40 hex characters"),
            parents: Vec::new(),
            summary: summary.to_owned(),
            body: String::new(),
            author_name: author.to_owned(),
            author_email: String::new(),
            time: 0,
        }
    }

    fn history() -> Vec<Commit> {
        vec![
            commit(
                "1111111111111111111111111111111111111111",
                "Add the graph",
                "Ada Lovelace",
            ),
            commit(
                "2222222222222222222222222222222222222222",
                "Fix a leak",
                "Grace Hopper",
            ),
            commit(
                "abcdef0000000000000000000000000000000000",
                "Add the sidebar",
                "Ada Lovelace",
            ),
            commit(
                "4444444444444444444444444444444444444444",
                "Tidy up",
                "Alan Turing",
            ),
        ]
    }

    fn searching(query: &str) -> Search {
        let mut search = Search {
            query: query.to_owned(),
            ..Search::default()
        };
        search.run(&history());
        search
    }

    #[test]
    fn nothing_typed_is_not_a_search() {
        let search = searching("");
        assert!(!search.is_active());
        assert_eq!(search.hits(), 0);
        assert_eq!(search.label(), "");
    }

    #[test]
    fn whitespace_alone_is_not_a_search_either() {
        assert!(!searching("   ").is_active());
    }

    #[test]
    fn a_summary_is_matched_whatever_case_it_was_typed_in() {
        assert_eq!(searching("ADD THE").matches, [0, 2]);
    }

    #[test]
    fn an_author_is_matched_by_name() {
        assert_eq!(searching("lovelace").matches, [0, 2]);
    }

    #[test]
    fn a_hash_is_matched_from_its_start_and_not_from_its_middle() {
        assert_eq!(searching("abcdef").matches, [2]);
        assert!(
            searching("0000").matches.is_empty(),
            "a run of zeroes sits inside most hashes; matching there would \
             bury the rows that were meant"
        );
    }

    #[test]
    fn matches_come_back_in_the_order_they_are_on_screen() {
        let search = searching("a");
        assert!(search.matches.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_row_is_known_to_be_a_match_without_asking_the_history_again() {
        let search = searching("lovelace");
        assert!(search.is_hit(0));
        assert!(!search.is_hit(1));
        assert!(search.is_hit(2));
    }

    #[test]
    fn a_search_starts_on_its_first_match() {
        assert_eq!(searching("lovelace").current(), Some(0));
    }

    #[test]
    fn stepping_forward_reaches_the_next_match_and_wraps_at_the_end() {
        let mut search = searching("lovelace");
        assert_eq!(search.step(true), Some(2));
        assert_eq!(search.step(true), Some(0), "the end wraps to the start");
    }

    #[test]
    fn stepping_back_wraps_at_the_start() {
        let mut search = searching("lovelace");
        assert_eq!(search.step(false), Some(2), "the start wraps to the end");
        assert_eq!(search.step(false), Some(0));
    }

    #[test]
    fn stepping_through_nothing_does_nothing() {
        let mut search = searching("nothing here matches this");
        assert_eq!(search.step(true), None);
        assert_eq!(search.current(), None);
        assert_eq!(search.label(), "no matches");
    }

    #[test]
    fn the_count_is_read_from_one() {
        let mut search = searching("lovelace");
        assert_eq!(search.label(), "1 of 2");
        search.step(true);
        assert_eq!(search.label(), "2 of 2");
    }

    #[test]
    fn narrowing_a_query_keeps_the_match_already_being_looked_at() {
        let mut search = searching("add the");
        search.step(true);
        assert_eq!(search.current(), Some(2), "on the sidebar commit");

        // Typing further along a query that still matches this row must not
        // throw the user back to the top of the history.
        search.query = "add the sidebar".to_owned();
        search.run(&history());
        assert_eq!(search.current(), Some(2));
    }

    #[test]
    fn a_query_that_loses_the_current_match_moves_on_down_rather_than_back_up() {
        let mut search = searching("fix a leak");
        assert_eq!(search.current(), Some(1));

        search.query = "add the sidebar".to_owned();
        search.run(&history());
        assert_eq!(
            search.current(),
            Some(2),
            "the next match below where we were, not the first in the history"
        );
    }

    #[test]
    fn clearing_ends_the_search() {
        let mut search = searching("lovelace");
        search.clear();
        assert!(!search.is_active());
        assert_eq!(search.current(), None);
        assert_eq!(search.hits(), 0);
    }
}
