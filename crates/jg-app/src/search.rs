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
//!
//! **A row whose text has not arrived yet cannot be judged.** History is walked
//! for its shape first and read for its words afterwards, so for the first
//! second of a large repository most rows have a hash and nothing else. Those
//! rows are not matches, and they are not *not* matches either — they are
//! unread, and [`Search::extend`] revisits them as their text lands rather than
//! leaving a query typed early quietly wrong.

use std::ops::Range;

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
        self.matches = find(commits, &self.query, 0..commits.len());
        self.settle(was);
    }

    /// Judge `rows` again, their text having just arrived.
    ///
    /// Only those rows are re-read: the rest of the history has not changed,
    /// and re-running the whole query on each of the fifty chunks a large
    /// repository arrives in would spend more time searching than reading.
    ///
    /// Rows already matched inside `rows` are dropped and found again rather
    /// than added to — a row can match on its hash before its text arrives, and
    /// counting it twice would make "3 of 7" walk over the same commit twice.
    pub fn extend(&mut self, commits: &[Commit], rows: Range<usize>) {
        if !self.is_active() || rows.is_empty() {
            return;
        }

        let was = self.current();
        let from = self.matches.partition_point(|&m| m < rows.start);
        let to = self.matches.partition_point(|&m| m < rows.end);
        self.matches
            .splice(from..to, find(commits, &self.query, rows));
        self.settle(was);
    }

    /// Put the cursor back on the row it was on, or the next one below it.
    fn settle(&mut self, was: Option<usize>) {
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

/// The rows of `commits` within `rows` that `query` matches, ascending.
fn find(commits: &[Commit], query: &str, rows: Range<usize>) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    rows.filter(|&row| commits.get(row).is_some_and(|c| hit(c, &needle)))
        .collect()
}

/// Whether one commit matches an already-lowercased `needle`.
///
/// Summary, body and author are matched anywhere inside — a message is
/// sentences, what was meant is as often in the body as in the subject, and an
/// author is looked for by surname as often as by first name. A hash is
/// matched only from its **start**, because that is the only part of one anybody
/// types or pastes; a substring match would have `abc` hitting a thousand
/// commits in a large repository and drown the two rows that were meant.
///
/// The hash is asked first because it is the one thing every row has: a commit
/// whose text has not been read yet is still findable by the id under the
/// cursor.
fn hit(commit: &Commit, needle: &str) -> bool {
    commit.id.to_string().starts_with(needle)
        || commit
            .summary()
            .is_some_and(|s| s.to_lowercase().contains(needle))
        || commit
            .body()
            .is_some_and(|b| b.to_lowercase().contains(needle))
        || commit
            .author_name()
            .is_some_and(|a| a.to_lowercase().contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jg_git::{Details, ObjectId};

    /// A commit whose text has been read.
    fn commit(hash: &str, summary: &str, author: &str) -> Commit {
        Commit {
            details: Some(Details {
                summary: summary.to_owned(),
                body: String::new(),
                author_name: author.to_owned(),
                author_email: String::new(),
                time: 0,
            }),
            ..skeleton(hash)
        }
    }

    /// A commit as a walk hands it back: an id, its links, and no text.
    fn skeleton(hash: &str) -> Commit {
        Commit {
            id: ObjectId::from_hex(hash.as_bytes()).expect("40 hex characters"),
            parents: Vec::new(),
            details: None,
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
    fn a_body_is_matched_as_well_as_a_summary() {
        let mut commits = history();
        if let Some(d) = commits[1].details.as_mut() {
            d.body = "Fixes the Frobnicator on boot.\n\nSee ticket 42.".to_owned();
        }
        let mut search = Search {
            query: "frobnicator".to_owned(),
            ..Default::default()
        };
        search.run(&commits);
        assert_eq!(search.matches, [1]);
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

    /// The rows of a large repository arrive without their text. Reporting them
    /// as not matching would make a query typed in the first second quietly
    /// wrong, and it would look right.
    #[test]
    fn a_row_whose_text_has_not_arrived_is_not_judged_on_it() {
        let history = vec![
            commit(
                "1111111111111111111111111111111111111111",
                "Add the graph",
                "Ada Lovelace",
            ),
            skeleton("2222222222222222222222222222222222222222"),
        ];

        let mut search = Search {
            query: "add".into(),
            ..Search::default()
        };
        search.run(&history);

        assert_eq!(search.matches, [0]);
    }

    /// The one thing every row has from the moment the graph is drawn, so it is
    /// findable straight away.
    #[test]
    fn a_hash_is_matched_before_the_text_has_arrived() {
        let mut search = Search {
            query: "abcdef".into(),
            ..Search::default()
        };
        search.run(&[skeleton("abcdef0000000000000000000000000000000000")]);

        assert_eq!(search.matches, [0]);
    }

    #[test]
    fn text_arriving_brings_in_the_rows_it_matches() {
        let mut history = vec![
            commit(
                "1111111111111111111111111111111111111111",
                "Add the graph",
                "Ada Lovelace",
            ),
            skeleton("2222222222222222222222222222222222222222"),
            skeleton("3333333333333333333333333333333333333333"),
        ];

        let mut search = Search {
            query: "add".into(),
            ..Search::default()
        };
        search.run(&history);
        assert_eq!(search.matches, [0], "only the row that had been read");

        history[1] = commit(
            "2222222222222222222222222222222222222222",
            "Add the sidebar",
            "Grace Hopper",
        );
        search.extend(&history, 1..2);

        assert_eq!(
            search.matches,
            [0, 1],
            "and in the order they are on screen"
        );
    }

    #[test]
    fn text_arriving_leaves_the_matches_outside_it_alone() {
        let mut history = history();
        history.push(skeleton("5555555555555555555555555555555555555555"));

        let mut search = searching("lovelace");
        assert_eq!(search.matches, [0, 2]);

        search.extend(&history, 4..5);

        assert_eq!(search.matches, [0, 2]);
    }

    /// A row can match on its hash before its text arrives. Judging it again
    /// has to replace that match, not add a second one beside it.
    #[test]
    fn a_row_that_matched_on_its_hash_is_not_counted_twice_when_its_text_lands() {
        let mut history = vec![skeleton("abcdef0000000000000000000000000000000000")];

        let mut search = Search {
            query: "abcdef".into(),
            ..Search::default()
        };
        search.run(&history);
        assert_eq!(search.hits(), 1);

        history[0] = commit(
            "abcdef0000000000000000000000000000000000",
            "Add the sidebar",
            "Ada Lovelace",
        );
        search.extend(&history, 0..1);

        assert_eq!(search.matches, [0]);
        assert_eq!(search.label(), "1 of 1");
    }

    /// Text landing somewhere else must not move the user off the match they
    /// are reading — this arrives while they are looking at the screen.
    #[test]
    fn text_arriving_does_not_move_the_match_being_looked_at() {
        let mut history = history();
        history.push(skeleton("5555555555555555555555555555555555555555"));

        let mut search = searching("lovelace");
        search.step(true);
        assert_eq!(search.current(), Some(2));

        history[4] = commit(
            "5555555555555555555555555555555555555555",
            "Tidy up",
            "Ada Lovelace",
        );
        search.extend(&history, 4..5);

        assert_eq!(search.current(), Some(2), "still on the same commit");
        assert_eq!(search.label(), "2 of 3");
    }

    #[test]
    fn text_arriving_with_nothing_typed_is_not_a_search() {
        let mut search = Search::default();

        search.extend(&history(), 0..4);

        assert_eq!(search.hits(), 0);
        assert!(!search.is_active());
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
