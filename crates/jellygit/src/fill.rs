//! Which rows of the history still need their text read.
//!
//! Walking a hundred thousand commits for ids and parent links takes 36ms;
//! decoding each one's summary and author takes another second. The graph needs
//! only the first of those, so the walk is what the window waits for and the
//! text arrives afterwards, a chunk at a time, while the app is already usable.
//!
//! This is the bookkeeping for that: what has been read, what has not, and where
//! to look next. It is here rather than inline in the worker loop because the
//! interesting part is an ordering question — a user who scrolls to row 50,000
//! wants *those* rows next, and the rows skipped past still have to be read
//! eventually — and that is worth being able to test without a repository.

use std::ops::Range;

/// The rows still to read, and where to read next.
pub struct Fill {
    /// One flag per row: whether its text has been read.
    done: Vec<bool>,
    /// Where the next chunk is looked for. Moves to the end of each chunk, and
    /// wraps.
    at: usize,
    /// How many rows are still unread. Kept rather than recounted so that
    /// asking "is there anything left" is free — it is asked once per pass
    /// through the worker loop.
    left: usize,
}

impl Fill {
    /// A fill over `len` rows, none of them read, starting at the top.
    ///
    /// The top is where the user is looking when a repository opens, so it is
    /// the right default even though [`Fill::prioritise`] will usually move it.
    pub fn new(len: usize) -> Self {
        Self {
            done: vec![false; len],
            at: 0,
            left: len,
        }
    }

    /// Whether everything has been read, or been given up on.
    pub fn is_done(&self) -> bool {
        self.left == 0
    }

    /// Mark `range` read without reading it — for rows that arrived decoded.
    pub fn already_done(&mut self, range: Range<usize>) {
        for row in range.start..range.end.min(self.done.len()) {
            if !std::mem::replace(&mut self.done[row], true) {
                self.left -= 1;
            }
        }
    }

    /// The user is looking at row `from`; read from there next.
    ///
    /// Only moves the cursor. Rows before it are not forgotten — [`Fill::take`]
    /// wraps round to them once everything below has been read, which is what
    /// keeps a scroll to the middle of a long history from leaving a permanent
    /// hole above it.
    pub fn prioritise(&mut self, from: usize) {
        self.at = from.min(self.done.len());
    }

    /// The next run of unread rows, at most `size` long.
    ///
    /// A *run*, not a scatter: the caller decodes these as one batch, and a
    /// contiguous range is also what lets the reply say "rows 5,000 to 7,000"
    /// instead of carrying a list of indices back with it.
    pub fn take(&mut self, size: usize) -> Option<Range<usize>> {
        if self.left == 0 || size == 0 {
            return None;
        }

        // From the cursor to the end, then round to the cursor. `left` is not
        // zero, so one of the two finds something.
        let start = (self.at..self.done.len())
            .chain(0..self.at)
            .find(|&row| !self.done[row])?;

        let mut end = start;
        while end < self.done.len() && end - start < size && !self.done[end] {
            self.done[end] = true;
            self.left -= 1;
            end += 1;
        }

        self.at = end;
        Some(start..end)
    }

    /// Give up on the rest.
    ///
    /// Used when a read fails: the rows that could not be decoded are already
    /// marked read, so retrying them would spin, and reporting the same failure
    /// once per chunk would bury the one message that matters.
    pub fn stop(&mut self) {
        self.left = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_to_read_is_nothing_to_hand_out() {
        let mut fill = Fill::new(0);

        assert!(fill.is_done());
        assert_eq!(fill.take(10), None);
    }

    #[test]
    fn a_fresh_fill_starts_at_the_top() {
        let mut fill = Fill::new(100);

        assert_eq!(fill.take(3), Some(0..3));
    }

    #[test]
    fn each_chunk_carries_on_where_the_last_one_stopped() {
        let mut fill = Fill::new(100);

        assert_eq!(fill.take(3), Some(0..3));
        assert_eq!(fill.take(3), Some(3..6));
    }

    #[test]
    fn the_last_chunk_is_short_rather_than_overrunning() {
        let mut fill = Fill::new(5);

        assert_eq!(fill.take(3), Some(0..3));
        assert_eq!(fill.take(3), Some(3..5));
        assert_eq!(fill.take(3), None);
        assert!(fill.is_done());
    }

    #[test]
    fn looking_somewhere_else_reads_there_next() {
        let mut fill = Fill::new(100);
        fill.take(3);

        fill.prioritise(50);

        assert_eq!(fill.take(3), Some(50..53));
    }

    /// The case that makes this worth testing: scrolling to the middle must not
    /// leave the rows above it unread for ever.
    #[test]
    fn reading_past_the_end_wraps_round_to_what_was_skipped() {
        let mut fill = Fill::new(10);
        fill.prioritise(8);

        assert_eq!(fill.take(4), Some(8..10), "to the end first");
        assert_eq!(fill.take(4), Some(0..4), "then round to the top");
    }

    /// A chunk is one contiguous batch, so it has to stop where the already-read
    /// rows begin rather than reaching over them.
    #[test]
    fn a_chunk_stops_where_the_rows_have_already_been_read() {
        let mut fill = Fill::new(100);
        fill.prioritise(5);
        fill.take(3); // 5..8

        fill.prioritise(0);

        assert_eq!(fill.take(50), Some(0..5), "stopped at the run already read");
        assert_eq!(fill.take(50), Some(8..58), "and picks up beyond it");
    }

    #[test]
    fn no_row_is_ever_read_twice() {
        let mut fill = Fill::new(37);
        fill.prioritise(20);

        let mut seen = vec![0usize; 37];
        while let Some(range) = fill.take(7) {
            for row in range {
                seen[row] += 1;
            }
        }

        assert!(
            seen.iter().all(|&n| n == 1),
            "every row read exactly once: {seen:?}"
        );
    }

    /// The rows that came decoded with the walk are not read again.
    #[test]
    fn rows_that_arrived_already_read_are_not_handed_out() {
        let mut fill = Fill::new(10);

        fill.already_done(0..4);

        assert_eq!(fill.take(10), Some(4..10));
        assert!(fill.is_done());
    }

    #[test]
    fn marking_the_same_rows_read_twice_does_not_lose_count() {
        let mut fill = Fill::new(10);

        fill.already_done(0..4);
        fill.already_done(0..4);

        assert_eq!(fill.take(10), Some(4..10));
        assert!(
            fill.is_done(),
            "the double count would have left rows owing"
        );
    }

    #[test]
    fn marking_past_the_end_is_not_a_panic() {
        let mut fill = Fill::new(3);

        fill.already_done(0..100);

        assert!(fill.is_done());
    }

    #[test]
    fn giving_up_hands_out_nothing_more() {
        let mut fill = Fill::new(100);

        fill.stop();

        assert!(fill.is_done());
        assert_eq!(fill.take(10), None);
    }
}
