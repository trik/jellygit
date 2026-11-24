//! Lane layout for the commit graph.
//!
//! Input is a newest-first list of commits — the order they will be drawn in,
//! one commit per row. Output is, per row, the lane the commit's dot sits in
//! plus the line segments to paint in the band between this row's centre and
//! the next row's centre.
//!
//! The model has no notion of pixels: the renderer maps a lane index to an x
//! coordinate and a row index to a y coordinate. That keeps the layout cheap
//! enough to run over a whole history and lets the view zoom without redoing it.
//!
//! The shape it produces is the GitKraken one: a commit keeps its lane along
//! its first-parent line, branches that merge in arrive as a diagonal from the
//! side, and everything else runs straight down.

use std::collections::HashMap;
use std::hash::Hash;

/// Number of distinct colours a renderer is expected to provide. Colour indices
/// handed out by [`layout`] are already reduced modulo this.
pub const PALETTE_LEN: u16 = 8;

/// A line at a given horizontal position, carrying its branch colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lane {
    pub lane: u16,
    pub color: u16,
}

/// Everything needed to paint one row of the graph.
///
/// All segments in a row are drawn in the band running from this row's centre
/// down to the next row's centre, except [`Row::from_children`], which is drawn
/// in the band above — from the previous row's centre down into this dot.
///
/// Every segment is emitted exactly once, so a renderer can paint all of them
/// blindly without lines doubling up. Two consequences of that are worth
/// knowing:
///
/// * A lane may appear in both `through` and `to_parents`. That is not a
///   duplicate: the vertical is a line already running down that column, and
///   the parent edge is a second branch joining it. They meet at the bottom of
///   the band and travel on together.
/// * When a line runs from one dot straight to the next, it is expressed only
///   as the upper row's `to_parents`. The lower row does *not* also list it in
///   `from_children`, because that would be the very same segment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// Lane the commit's dot sits in.
    pub lane: u16,
    /// Colour of the commit's dot and of its first-parent line.
    pub color: u16,
    /// Lines running straight down past this row, untouched by this commit.
    pub through: Vec<Lane>,
    /// Lines leaving this commit's dot downwards, one per parent. A parent in
    /// the same lane draws as a vertical, one in another lane as a diagonal.
    /// The target lane is always where the parent's line sits on the next row.
    pub to_parents: Vec<Lane>,
    /// Lines arriving at this commit's dot from the previous row — branches
    /// running down their own column that end here. Drawn in the band *above*
    /// this row, from the previous row's centre into this dot.
    pub from_children: Vec<Lane>,
}

/// Lane assignment for a whole commit list.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub rows: Vec<Row>,
    /// Number of lane columns in use, i.e. one past the highest lane index.
    /// The renderer uses this to size the graph gutter.
    pub lane_count: u16,
}

impl Layout {
    /// Whose line runs down `lane` in the band below row `band`'s centre: the
    /// row of the commit it belongs to, and the colour it is drawn in. `None`
    /// where nothing runs there.
    ///
    /// A line leaving a commit straight down its own lane is that commit's. A
    /// line that came into the lane on a diagonal — the second parent of a
    /// merge, coming in from the side — belongs to the commit at its other
    /// end instead: it is the merged branch's line, not the merge's.
    pub fn line_at(&self, band: usize, lane: u16) -> Option<(usize, u16)> {
        let row = self.rows.get(band)?;
        let own = row.to_parents.iter().find(|l| l.lane == lane);
        if row.lane == lane {
            return own.map(|l| (band, l.color));
        }
        let into_next = self
            .rows
            .get(band + 1)
            .and_then(|next| next.from_children.iter().find(|l| l.lane == lane));
        let color = row
            .through
            .iter()
            .find(|l| l.lane == lane)
            .or(into_next)?
            .color;

        // Up the lane to where the line started.
        for k in (0..band).rev() {
            let above = &self.rows[k];
            if above.through.iter().any(|l| l.lane == lane) {
                continue;
            }
            if !above.to_parents.iter().any(|l| l.lane == lane) {
                return None;
            }
            if above.lane == lane {
                return Some((k, color));
            }
            return self.end_of(k + 1, lane).map(|end| (end, color));
        }
        None
    }

    /// The row where the line in `lane` at row `from`'s centre ends in a dot.
    fn end_of(&self, from: usize, lane: u16) -> Option<usize> {
        let mut j = from;
        loop {
            let row = self.rows.get(j)?;
            if row.lane == lane {
                return Some(j);
            }
            if self
                .rows
                .get(j + 1)
                .is_some_and(|next| next.from_children.iter().any(|l| l.lane == lane))
            {
                return Some(j + 1);
            }
            if !row.through.iter().any(|l| l.lane == lane) {
                return None;
            }
            j += 1;
        }
    }
}

#[derive(Clone, Copy)]
struct Active<Id> {
    expects: Id,
    color: u16,
    /// Row whose dot this line's current segment leaves from. A line born on the
    /// row directly above has nothing running vertically into it, which changes
    /// how it has to be drawn when it terminates immediately.
    born: usize,
}

/// Assign lanes to `commits`, which must be ordered the way they will be drawn
/// (newest first, parents after children).
///
/// `id_of` and `parents_of` adapt whatever commit type the caller has; the
/// layout itself never touches git.
///
/// Parents that are absent from `commits` keep their lane open to the bottom of
/// the list, which is what you want for a truncated history — the dangling line
/// says "this continues". Parents that appear *earlier* than their child (which
/// commit-date ordering permits under clock skew) are dropped rather than
/// allowed to open a lane that can never close.
pub fn layout<Id, N>(
    commits: &[N],
    id_of: impl Fn(&N) -> Id,
    parents_of: impl Fn(&N) -> &[Id],
) -> Layout
where
    Id: Copy + Eq + Hash,
{
    let mut positions: HashMap<Id, usize> = HashMap::with_capacity(commits.len());
    for (i, c) in commits.iter().enumerate() {
        positions.entry(id_of(c)).or_insert(i);
    }

    let mut rows: Vec<Row> = Vec::with_capacity(commits.len());
    let mut lanes: Vec<Option<Active<Id>>> = Vec::new();
    let mut next_color: u16 = 0;
    let mut lane_count: u16 = 0;

    // Lines leaving the previous row downwards that were not attached to its
    // dot. They become the previous row's `through` once we know which of them
    // terminate at the current row.
    let mut carry: Vec<Lane> = Vec::new();

    for (i, commit) in commits.iter().enumerate() {
        let id = id_of(commit);

        let waiting: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, a)| a.is_some_and(|a| a.expects == id))
            .map(|(l, _)| l)
            .collect();

        // The leftmost lane expecting this commit is the one it sits in, and it
        // inherits that line's colour. A commit nothing is waiting for is a tip:
        // it opens a fresh lane in a fresh colour.
        let (my_lane, my_color) = match waiting.first() {
            Some(&l) => (l, lanes[l].expect("waiting lane is occupied").color),
            None => {
                let color = next_color;
                next_color = (next_color + 1) % PALETTE_LEN;
                (free_lane(&mut lanes), color)
            }
        };

        // Everything else that was waiting for this commit joins it here.
        let dying: Vec<usize> = waiting.into_iter().filter(|&l| l != my_lane).collect();

        let mut row = Row {
            lane: my_lane as u16,
            color: my_color,
            through: Vec::new(),
            to_parents: Vec::new(),
            // A line that was born on the row directly above leaves that row's
            // dot and ends at this one, so the whole segment is already the
            // previous row's parent edge (retargeted just below). Emitting a
            // diagonal for it too would draw a second line out of thin air.
            from_children: dying
                .iter()
                .map(|&l| lanes[l].expect("dying lane is occupied"))
                .zip(&dying)
                .filter(|(a, _)| i == 0 || a.born != i - 1)
                .map(|(a, &l)| Lane {
                    lane: l as u16,
                    color: a.color,
                })
                .collect(),
        };

        // Now that we know which lines end here, the previous row's band is
        // fully determined.
        if let Some(prev) = rows.last_mut() {
            // Lines peeling off into this dot become diagonals, so they must not
            // also be painted as verticals.
            prev.through = carry
                .iter()
                .filter(|l| !dying.contains(&(l.lane as usize)))
                .copied()
                .collect();

            // A parent edge aiming at a lane that terminates here would land in
            // empty space, because the commit sits in `my_lane` instead. Point it
            // at the dot. Several edges can collapse onto the same lane that way,
            // and duplicates would just overdraw each other.
            for edge in prev.to_parents.iter_mut() {
                if dying.contains(&(edge.lane as usize)) {
                    edge.lane = my_lane as u16;
                }
            }
            let mut seen: Vec<u16> = Vec::with_capacity(prev.to_parents.len());
            prev.to_parents.retain(|e| {
                let fresh = !seen.contains(&e.lane);
                if fresh {
                    seen.push(e.lane);
                }
                fresh
            });
        }

        // Lines that end here release their column straight away. They are drawn
        // in the band *above* this dot, so a branch opened below in the same row
        // can safely reuse the column — the two only ever touch at the dot, which
        // is precisely the "merged in here, branched out here" shape.
        for l in dying {
            lanes[l] = None;
        }

        // Route to each parent. The first one continues in this commit's own
        // lane, which is what keeps mainline history in a straight column; the
        // rest either join a lane already waiting for them or open a new one.
        let mut routed: Vec<Id> = Vec::new();
        let mut lane_continues = false;
        // Lanes whose line starts at this dot. Only these may be left out of the
        // band below: a lane that merely *receives* a diagonal from this commit
        // was already running vertically and has to keep being painted.
        let mut originated: Vec<u16> = Vec::new();
        for &parent in parents_of(commit) {
            if routed.contains(&parent) {
                continue;
            }
            // Drop back-edges: a parent already drawn above can never be reached
            // by a lane running downwards.
            if positions.get(&parent).is_some_and(|&p| p <= i) {
                continue;
            }
            routed.push(parent);

            // Keyed off the first parent we actually route, not the first one
            // listed — otherwise a commit whose first parent is a back-edge
            // would abandon its own lane and make the line jog sideways.
            let lane = if !lane_continues {
                lane_continues = true;
                lanes[my_lane] = Some(Active {
                    expects: parent,
                    color: my_color,
                    born: i,
                });
                originated.push(my_lane as u16);
                Lane {
                    lane: my_lane as u16,
                    color: my_color,
                }
            } else if let Some(l) = lanes
                .iter()
                .position(|a| a.is_some_and(|a| a.expects == parent))
            {
                Lane {
                    lane: l as u16,
                    color: lanes[l].expect("found lane is occupied").color,
                }
            } else {
                let color = next_color;
                next_color = (next_color + 1) % PALETTE_LEN;
                let l = free_lane(&mut lanes);
                lanes[l] = Some(Active {
                    expects: parent,
                    color,
                    born: i,
                });
                originated.push(l as u16);
                Lane {
                    lane: l as u16,
                    color,
                }
            };
            row.to_parents.push(lane);
        }

        // A root, or a commit whose parents were all back-edges, closes its lane.
        if !lane_continues {
            lanes[my_lane] = None;
        }

        carry = lanes
            .iter()
            .enumerate()
            .filter_map(|(l, a)| {
                a.map(|a| Lane {
                    lane: l as u16,
                    color: a.color,
                })
            })
            .filter(|l| !originated.contains(&l.lane))
            .collect();

        lane_count = lane_count.max(lanes.len() as u16);
        rows.push(row);
    }

    // Anything still open at the end runs off the bottom of the list.
    if let Some(last) = rows.last_mut() {
        last.through = carry;
    }

    Layout { rows, lane_count }
}

/// Leftmost unoccupied lane, extending the set if all are taken. Reusing freed
/// lanes is what stops long histories from drifting endlessly to the right.
fn free_lane<Id>(lanes: &mut Vec<Option<Active<Id>>>) -> usize {
    match lanes.iter().position(|l| l.is_none()) {
        Some(l) => l,
        None => {
            lanes.push(None);
            lanes.len() - 1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct C(u32, Vec<u32>);

    fn lay(commits: &[C]) -> Layout {
        layout(commits, |c| c.0, |c| &c.1)
    }

    /// M merges F into the mainline, so M's second line comes in from the
    /// side and runs down F's lane:
    ///
    ///   M       row 0, lane 0
    ///   |    ///   A |     row 1, lane 0
    ///   | F     row 2, lane 1
    ///   |/
    ///   R       row 3
    #[test]
    fn a_line_belongs_to_the_commit_it_leaves_or_the_branch_it_brings_in() {
        let l = lay(&[C(4, vec![3, 2]), C(3, vec![1]), C(2, vec![1]), C(1, vec![])]);
        assert_eq!(l.rows[2].lane, 1);

        // M's own line, straight down.
        assert_eq!(l.line_at(0, 0).map(|(row, _)| row), Some(0));
        assert_eq!(l.line_at(1, 0).map(|(row, _)| row), Some(1));
        // Beside A, the line in lane 1 is F's, not M's that it came from.
        assert_eq!(l.line_at(1, 1).map(|(row, _)| row), Some(2));
        // And it is drawn in F's colour.
        assert_eq!(
            l.line_at(1, 1).map(|(_, color)| color),
            Some(l.rows[2].color)
        );
        // Nothing runs in a lane nobody uses.
        assert_eq!(l.line_at(1, 5), None);
        assert_eq!(l.line_at(9, 0), None);
    }

    /// A ─ B ─ C, newest first. Everything stays in lane 0.
    #[test]
    fn linear_history_uses_one_lane() {
        let l = lay(&[C(3, vec![2]), C(2, vec![1]), C(1, vec![])]);

        assert_eq!(l.lane_count, 1);
        for row in &l.rows {
            assert_eq!(row.lane, 0);
            assert!(row.through.is_empty());
            assert!(row.from_children.is_empty());
        }
        assert_eq!(l.rows[0].to_parents, vec![Lane { lane: 0, color: 0 }]);
        // The root has nowhere to go.
        assert!(l.rows[2].to_parents.is_empty());
    }

    /// All commits share one colour along a first-parent chain.
    #[test]
    fn first_parent_chain_keeps_its_colour() {
        let l = lay(&[C(3, vec![2]), C(2, vec![1]), C(1, vec![])]);
        assert!(l.rows.iter().all(|r| r.color == l.rows[0].color));
    }

    /// A merge commit M with parents P0 (mainline) and P1 (a feature branch):
    ///
    ///   M       row 0, lane 0
    ///   |\
    ///   P0 P1   rows 1 and 2
    ///
    /// P1 must get its own lane and its own colour, reached by a diagonal.
    #[test]
    fn merge_opens_a_second_lane() {
        let l = lay(&[
            C(4, vec![3, 2]), // merge
            C(3, vec![1]),    // mainline parent
            C(2, vec![1]),    // feature parent
            C(1, vec![]),     // common ancestor
        ]);

        assert_eq!(l.lane_count, 2);

        let merge = &l.rows[0];
        assert_eq!(merge.lane, 0);
        assert_eq!(merge.to_parents.len(), 2);
        assert_eq!(merge.to_parents[0].lane, 0);
        assert_eq!(merge.to_parents[1].lane, 1);
        assert_ne!(
            merge.to_parents[0].color, merge.to_parents[1].color,
            "a merged-in branch should be visually distinct from the mainline"
        );

        // The feature branch runs down lane 1 past the mainline parent...
        assert_eq!(l.rows[1].lane, 0);
        assert_eq!(
            l.rows[1].through,
            vec![Lane {
                lane: 1,
                color: merge.to_parents[1].color
            }]
        );

        // ...and lands in its own row.
        assert_eq!(l.rows[2].lane, 1);
        assert_eq!(l.rows[2].color, merge.to_parents[1].color);
    }

    /// Where the two sides of a merge meet again, the branch line peels into the
    /// ancestor's dot as a diagonal rather than being drawn twice.
    #[test]
    fn branches_rejoin_at_their_common_ancestor() {
        let l = lay(&[C(4, vec![3, 2]), C(3, vec![1]), C(2, vec![1]), C(1, vec![])]);

        let ancestor = &l.rows[3];
        assert_eq!(
            ancestor.lane, 0,
            "the ancestor takes the leftmost waiting lane"
        );

        // The feature branch's last segment runs from its own dot at row 2
        // straight into the ancestor's dot at row 3, so it is carried by row 2's
        // parent edge, retargeted onto the ancestor's lane.
        assert_eq!(
            l.rows[2].to_parents,
            vec![Lane {
                lane: 0,
                color: l.rows[2].color
            }],
            "the feature line aims at the ancestor's lane, not its own"
        );
        assert!(
            ancestor.from_children.is_empty(),
            "that segment is already drawn by row 2; listing it here would double it"
        );

        // The row above must not also paint a vertical in lane 1, or the
        // diagonal would be drawn over a straight line.
        assert!(
            !l.rows[2].through.iter().any(|t| t.lane == 1),
            "lane 1 terminates at row 3, so row 2 must not carry it through"
        );

        assert!(l.rows[3].to_parents.is_empty());
        assert!(
            l.rows[3].through.is_empty(),
            "nothing is left open at the end"
        );
    }

    /// Once a branch closes, its column is reused instead of the graph creeping
    /// rightwards forever.
    #[test]
    fn lanes_are_recycled_after_they_close() {
        // Two independent merges, one after the other.
        let l = lay(&[
            C(7, vec![6, 5]),
            C(6, vec![4]),
            C(5, vec![4]),
            C(4, vec![3, 2]),
            C(3, vec![1]),
            C(2, vec![1]),
            C(1, vec![]),
        ]);

        assert_eq!(l.lane_count, 2, "two lanes suffice; the second is reused");
    }

    /// Two unrelated roots (an orphan branch) sit side by side and both close.
    #[test]
    fn disjoint_histories_get_separate_lanes() {
        let l = lay(&[C(4, vec![3]), C(3, vec![]), C(2, vec![1]), C(1, vec![])]);

        assert_eq!(l.rows[0].lane, 0);
        assert_eq!(l.rows[1].lane, 0);
        // Lane 0 is free again by the time the second root's tip appears.
        assert_eq!(l.rows[2].lane, 0);
        assert_ne!(
            l.rows[0].color, l.rows[2].color,
            "separate histories read as separate lines"
        );
        assert_eq!(l.lane_count, 1);
    }

    /// A parent missing from the list keeps its lane open to the bottom, which
    /// is how a truncated history advertises that it continues.
    ///
    /// The dangling line hangs off the dot, so it is a `to_parents` edge and
    /// must *not* also appear in `through` — that would paint it twice.
    #[test]
    fn truncated_history_dangles_from_the_last_dot() {
        let l = lay(&[C(3, vec![2]), C(2, vec![1])]);

        assert_eq!(l.rows[1].to_parents, vec![Lane { lane: 0, color: 0 }]);
        assert!(
            l.rows[1].through.is_empty(),
            "the dangle is already on the dot"
        );
    }

    /// A side lane whose parent is off the end of the window dangles too, but
    /// via `through`, because no dot on the last row touches it.
    #[test]
    fn truncated_side_lane_dangles_through() {
        // The merge opens lane 1 for commit 2, which the window never reaches.
        let l = lay(&[C(4, vec![3, 2]), C(3, vec![1])]);

        let last = &l.rows[1];
        assert_eq!(last.to_parents, vec![Lane { lane: 0, color: 0 }]);
        assert_eq!(
            last.through,
            vec![Lane {
                lane: 1,
                color: l.rows[0].to_parents[1].color
            }],
            "the unreached branch keeps running off the bottom"
        );
    }

    /// Commit-date ordering can place a parent above its child. Such an edge is
    /// unroutable downwards, and must not leave a lane open forever.
    #[test]
    fn back_edges_do_not_leak_lanes() {
        // Commit 1 is listed before its child 2 claims it as a parent.
        let l = lay(&[C(1, vec![]), C(2, vec![1])]);

        assert!(l.rows[1].to_parents.is_empty());
        assert!(l.rows[1].through.is_empty(), "no lane may be left open");
        assert_eq!(l.lane_count, 1);
    }

    /// Octopus merges route every parent, not just the first two.
    #[test]
    fn octopus_merge_routes_all_parents() {
        let l = lay(&[
            C(5, vec![4, 3, 2]),
            C(4, vec![1]),
            C(3, vec![1]),
            C(2, vec![1]),
            C(1, vec![]),
        ]);

        assert_eq!(l.rows[0].to_parents.len(), 3);
        assert_eq!(l.lane_count, 3);

        // Both side lanes fold into the root, but they are reached differently:
        // lane 1 has been running down its own column since row 2, so it arrives
        // as a diagonal; lane 2's segment starts at row 3's dot, so it is that
        // row's parent edge, retargeted onto the root's lane.
        assert_eq!(
            l.rows[4].from_children,
            vec![Lane {
                lane: 1,
                color: l.rows[2].color
            }],
            "the long-running side lane arrives as a diagonal"
        );
        assert_eq!(
            l.rows[3].to_parents,
            vec![Lane {
                lane: 0,
                color: l.rows[3].color
            }],
            "the freshly-branched lane aims straight at the root's lane"
        );
    }

    /// A commit listed twice as a parent must not be routed twice.
    #[test]
    fn duplicate_parents_are_routed_once() {
        let l = lay(&[C(2, vec![1, 1]), C(1, vec![])]);

        assert_eq!(l.rows[0].to_parents.len(), 1);
        assert_eq!(l.lane_count, 1);
    }

    /// Colour indices must be usable as a direct index into a palette.
    #[test]
    fn colours_stay_within_the_palette() {
        let commits: Vec<C> = (0..64).map(|i| C(i, vec![])).collect();
        let l = lay(&commits);

        assert!(l.rows.iter().all(|r| r.color < PALETTE_LEN));
    }

    #[test]
    fn empty_history_is_empty() {
        let l = lay(&[]);
        assert!(l.rows.is_empty());
        assert_eq!(l.lane_count, 0);
    }

    /// Build a deterministic pseudo-random history: every commit picks one or
    /// two parents from the commits below it, so the result is a valid DAG in
    /// newest-first order.
    fn synthetic_history(len: u32, seed: u64) -> Vec<C> {
        let mut state = seed;
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as u32
        };

        (0..len)
            .map(|i| {
                let below = len - i - 1;
                if below == 0 {
                    return C(i, vec![]);
                }
                let first = i + 1 + next() % below;
                let mut parents = vec![first];
                // Roughly a third of commits are merges.
                if next() % 3 == 0 {
                    let second = i + 1 + next() % below;
                    if second != first {
                        parents.push(second);
                    }
                }
                C(i, parents)
            })
            .collect()
    }

    /// Every line drawn out of the bottom of one band must be accounted for at
    /// the top of the next: it either passes through, folds into the dot as a
    /// diagonal, or *is* the dot. Anything else is a line that appears from
    /// nowhere or stops in mid-air.
    #[test]
    fn bands_join_up_across_every_row() {
        for seed in 0..32 {
            let commits = synthetic_history(120, seed);
            let l = lay(&commits);

            for (i, row) in l.rows.iter().enumerate() {
                // A lane may hold one vertical and receive one parent edge —
                // that is a branch joining a column — but never two of either,
                // which would be the same segment drawn twice.
                for group in [&row.through, &row.to_parents] {
                    let mut seen = Vec::new();
                    for lane in group {
                        assert!(
                            !seen.contains(&lane.lane),
                            "seed {seed} row {i}: lane {} is painted twice in one band",
                            lane.lane
                        );
                        seen.push(lane.lane);
                    }
                }

                let Some(below) = l.rows.get(i + 1) else {
                    continue;
                };
                let leaving: Vec<u16> = row
                    .through
                    .iter()
                    .chain(&row.to_parents)
                    .map(|l| l.lane)
                    .collect();
                for lane in leaving {
                    // The line reaches the next row's centre, where it may end
                    // at the dot, carry on down, fold into the dot as a
                    // diagonal — or begin a diagonal that belongs to the row
                    // *after* next, since those are drawn in the band above
                    // their own row.
                    let accounted = lane == below.lane
                        || below.through.iter().any(|t| t.lane == lane)
                        || below.from_children.iter().any(|f| f.lane == lane)
                        || l.rows
                            .get(i + 2)
                            .is_some_and(|r| r.from_children.iter().any(|f| f.lane == lane));
                    assert!(
                        accounted,
                        "seed {seed} row {i}: lane {lane} leaves this band but \
                         nothing at row {} receives it",
                        i + 1
                    );
                }
            }
        }
    }

    /// A diagonal into a dot starts at the *previous* row's centre, so the line
    /// it continues must have been painted in the band arriving there — the one
    /// belonging to the row two above. Otherwise the diagonal starts in empty
    /// space.
    #[test]
    fn diagonals_into_a_dot_come_from_a_real_line() {
        for seed in 0..32 {
            let commits = synthetic_history(120, seed);
            let l = lay(&commits);

            assert!(
                l.rows[0].from_children.is_empty() && l.rows[1].from_children.is_empty(),
                "seed {seed}: nothing can run into the top two rows from above"
            );

            for (i, row) in l.rows.iter().enumerate().skip(2) {
                let origin = &l.rows[i - 2];
                for f in &row.from_children {
                    let exists = origin.through.iter().any(|t| t.lane == f.lane)
                        || origin.to_parents.iter().any(|t| t.lane == f.lane);
                    assert!(
                        exists,
                        "seed {seed} row {i}: diagonal from lane {} has no line feeding it",
                        f.lane
                    );
                }
            }
        }
    }

    /// Lane indices must stay inside the gutter the renderer sizes from
    /// `lane_count`, or dots get painted outside the graph column.
    #[test]
    fn every_lane_fits_within_the_reported_count() {
        for seed in 0..32 {
            let commits = synthetic_history(120, seed);
            let l = lay(&commits);

            for row in &l.rows {
                for lane in std::iter::once(row.lane).chain(
                    row.through
                        .iter()
                        .chain(&row.to_parents)
                        .chain(&row.from_children)
                        .map(|l| l.lane),
                ) {
                    assert!(lane < l.lane_count, "lane {lane} exceeds {}", l.lane_count);
                }
            }
        }
    }

    /// A complete history leaves nothing hanging off the bottom row.
    #[test]
    fn a_complete_history_closes_every_lane() {
        for seed in 0..32 {
            let commits = synthetic_history(120, seed);
            let l = lay(&commits);
            let last = l.rows.last().expect("non-empty");

            assert!(
                last.through.is_empty(),
                "seed {seed}: lanes left open at the bottom"
            );
            assert!(
                last.to_parents.is_empty(),
                "seed {seed}: the root has no parents"
            );
        }
    }
}
