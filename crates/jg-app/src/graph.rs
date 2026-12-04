//! Turns the abstract lane layout into coordinates.
//!
//! [`jg_graph`] deals in lane indices and row indices; this module is where
//! those become positions. It knows no UI toolkit: each front end paints the
//! segments and nodes it hands out, so the two draw exactly the same graph and
//! the geometry is tested without a window.

use jg_graph::Row;

use crate::tokens::{chrome, space};

/// A position in the graph's content space, where row 0 is at the top of the
/// whole list and lane 0 at its left edge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

pub const fn point(x: f32, y: f32) -> Point {
    Point { x, y }
}

/// Sizes for one graph column. Everything scales from these, so a zoom control
/// only has to change the numbers.
#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub row_height: f32,
    pub lane_width: f32,
    /// Space to the left of the first lane.
    pub margin: f32,
    pub dot_radius: f32,
    /// Radius of the node marking HEAD, which the design system draws haloed
    /// and therefore larger than the rest.
    pub head_radius: f32,
    pub line_width: f32,
}

impl Default for Metrics {
    /// The `--graph-*` tokens. `row_height` has to equal the commit list's row
    /// height or the nodes drift away from the rows they belong to.
    fn default() -> Self {
        Self {
            row_height: chrome::ROW_H,
            lane_width: chrome::LANE_W,
            margin: space::SP_5,
            dot_radius: 5.0,
            head_radius: 6.5,
            line_width: 2.0,
        }
    }
}

impl Metrics {
    /// Horizontal centre of a lane, in content space.
    pub fn lane_x(&self, lane: u16) -> f32 {
        self.margin + self.lane_width * (f32::from(lane) + 0.5)
    }

    /// Vertical centre of a row, in content space.
    pub fn row_y(&self, index: usize) -> f32 {
        self.row_height * (index as f32 + 0.5)
    }

    /// Width the graph column needs to show `lanes` lanes without clipping.
    pub fn width(&self, lanes: u16) -> f32 {
        self.margin * 2.0 + self.lane_width * f32::from(lanes)
    }
}

/// One drawable piece of the graph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    /// A line running straight down a lane.
    Straight { from: Point, to: Point, color: u16 },
    /// A line moving between lanes. The control points sit directly above and
    /// below the endpoints, so the curve leaves and enters vertically and reads
    /// as one continuous line where it meets a straight run.
    Curve {
        from: Point,
        c1: Point,
        c2: Point,
        to: Point,
        color: u16,
    },
}

impl Segment {
    fn between(from: Point, to: Point, color: u16) -> Self {
        if (from.x - to.x).abs() < f32::EPSILON {
            Segment::Straight { from, to, color }
        } else {
            let reach = (to.y - from.y) * 0.5;
            Segment::Curve {
                from,
                c1: point(from.x, from.y + reach),
                c2: point(to.x, to.y - reach),
                to,
                color,
            }
        }
    }
}

/// Where a row's commit dot sits, in content space.
pub fn dot(index: usize, row: &Row, m: &Metrics) -> Point {
    point(m.lane_x(row.lane), m.row_y(index))
}

/// Every segment belonging to `row`.
///
/// A row owns the band below it plus the diagonals that arrive at its own dot
/// from above, which is exactly the split [`jg_graph`] emits. Painting each row
/// independently is what lets the view draw only the rows on screen.
pub fn segments(index: usize, row: &Row, m: &Metrics, out: &mut Vec<Segment>) {
    let dot = dot(index, row, m);
    let below = m.row_y(index + 1);

    for line in &row.through {
        let x = m.lane_x(line.lane);
        out.push(Segment::Straight {
            from: point(x, dot.y),
            to: point(x, below),
            color: line.color,
        });
    }

    for parent in &row.to_parents {
        out.push(Segment::between(
            dot,
            point(m.lane_x(parent.lane), below),
            parent.color,
        ));
    }

    if let Some(above) = index.checked_sub(1) {
        let above = m.row_y(above);
        for child in &row.from_children {
            out.push(Segment::between(
                point(m.lane_x(child.lane), above),
                dot,
                child.color,
            ));
        }
    }
}

/// How a commit's node is drawn, following the design system: filled for an
/// ordinary commit, hollow for a merge, haloed for HEAD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Node {
    Commit,
    Merge,
    Head,
}

impl Node {
    /// HEAD takes precedence over merge: which commit is checked out matters
    /// more at a glance than whether it happened to have two parents.
    pub fn of(is_head: bool, parents: usize) -> Self {
        if is_head {
            Node::Head
        } else if parents > 1 {
            Node::Merge
        } else {
            Node::Commit
        }
    }
}

/// The line at `at`, in content space, as [`jg_graph::Layout::line_at`] has
/// it: on a dot, the dot's own commit; between two rows, whatever runs down
/// that lane.
pub fn track_at(layout: &jg_graph::Layout, m: &Metrics, at: Point) -> Option<(usize, u16)> {
    let lane = ((at.x - m.margin) / m.lane_width).floor();
    if lane < 0.0 || at.y < 0.0 || lane >= f32::from(layout.lane_count) {
        return None;
    }
    let lane = lane as u16;
    let row = (at.y / m.row_height).floor() as usize;
    let centre = m.row_y(row);
    let dot = layout.rows.get(row)?;
    if dot.lane == lane && (at.y - centre).abs() <= m.head_radius {
        return Some((row, dot.color));
    }
    let band = if at.y >= centre {
        row
    } else {
        row.checked_sub(1)?
    };
    layout.line_at(band, lane)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jg_graph::Lane;

    fn metrics() -> Metrics {
        Metrics::default()
    }

    fn row(lane: u16) -> Row {
        Row {
            lane,
            color: 0,
            ..Default::default()
        }
    }

    #[test]
    fn lanes_are_evenly_spaced_left_to_right() {
        let m = metrics();
        assert!(m.lane_x(0) < m.lane_x(1));
        assert_eq!(m.lane_x(1) - m.lane_x(0), m.lane_width);
    }

    #[test]
    fn the_column_is_wide_enough_for_every_lane() {
        let m = metrics();
        // The rightmost dot plus its radius has to fit inside the width.
        assert!(m.lane_x(4) + m.dot_radius <= m.width(5));
    }

    #[test]
    fn rows_are_evenly_spaced_top_to_bottom() {
        let m = metrics();
        assert_eq!(m.row_y(1) - m.row_y(0), m.row_height);
        assert!(
            m.row_y(0) > 0.0,
            "the first row's centre is inside the view"
        );
    }

    #[test]
    fn a_through_line_spans_exactly_one_row() {
        let m = metrics();
        let mut r = row(0);
        r.through.push(Lane { lane: 2, color: 3 });

        let mut out = Vec::new();
        segments(5, &r, &m, &mut out);

        let Segment::Straight { from, to, color } = out[0] else {
            panic!(
                "a line running down a lane must be straight, got {:?}",
                out[0]
            );
        };
        assert_eq!(color, 3);
        assert_eq!(from.x, m.lane_x(2));
        assert_eq!(to.x, m.lane_x(2));
        assert_eq!(to.y - from.y, m.row_height);
    }

    #[test]
    fn a_parent_in_the_same_lane_draws_straight_down_from_the_dot() {
        let m = metrics();
        let mut r = row(1);
        r.to_parents.push(Lane { lane: 1, color: 0 });

        let mut out = Vec::new();
        segments(0, &r, &m, &mut out);

        let Segment::Straight { from, to, .. } = out[0] else {
            panic!("first-parent lines stay in their lane: {:?}", out[0]);
        };
        assert_eq!(from, dot(0, &r, &m));
        assert_eq!(to, point(m.lane_x(1), m.row_y(1)));
    }

    #[test]
    fn a_parent_in_another_lane_curves_across() {
        let m = metrics();
        let mut r = row(0);
        r.to_parents.push(Lane { lane: 2, color: 4 });

        let mut out = Vec::new();
        segments(0, &r, &m, &mut out);

        let Segment::Curve {
            from,
            c1,
            c2,
            to,
            color,
        } = out[0]
        else {
            panic!("a branch to another lane must curve: {:?}", out[0]);
        };
        assert_eq!(color, 4);
        assert_eq!(from, dot(0, &r, &m));
        assert_eq!(to, point(m.lane_x(2), m.row_y(1)));
        // Vertical tangents at both ends, so the curve meets straight runs
        // without a visible kink.
        assert_eq!(c1.x, from.x);
        assert_eq!(c2.x, to.x);
        assert!(c1.y > from.y && c2.y < to.y);
    }

    #[test]
    fn a_diagonal_into_the_dot_starts_on_the_row_above() {
        let m = metrics();
        let mut r = row(0);
        r.from_children.push(Lane { lane: 3, color: 1 });

        let mut out = Vec::new();
        segments(7, &r, &m, &mut out);

        let Segment::Curve { from, to, .. } = out[0] else {
            panic!("expected a curve: {:?}", out[0]);
        };
        assert_eq!(
            from,
            point(m.lane_x(3), m.row_y(6)),
            "starts at the previous row's centre"
        );
        assert_eq!(to, dot(7, &r, &m));
    }

    /// The first row has nothing above it, so its diagonals cannot be drawn.
    /// Reaching for row -1 would panic, so the geometry has to skip them.
    #[test]
    fn the_top_row_drops_diagonals_that_would_come_from_above() {
        let m = metrics();
        let mut r = row(0);
        r.from_children.push(Lane { lane: 1, color: 0 });

        let mut out = Vec::new();
        segments(0, &r, &m, &mut out);

        assert!(out.is_empty());
    }

    #[test]
    fn a_merge_is_distinguishable_from_an_ordinary_commit() {
        assert_eq!(Node::of(false, 1), Node::Commit);
        assert_eq!(Node::of(false, 0), Node::Commit);
        assert_eq!(Node::of(false, 2), Node::Merge);
    }

    /// The checked-out commit is the one a user looks for while scrolling, so
    /// it stays marked even when it is also a merge.
    #[test]
    fn head_outranks_merge() {
        assert_eq!(Node::of(true, 1), Node::Head);
        assert_eq!(Node::of(true, 2), Node::Head);
    }

    /// The halo has to sit outside the node, or it is invisible.
    #[test]
    fn the_head_halo_is_larger_than_the_node_it_surrounds() {
        let m = metrics();
        assert!(m.head_radius > m.dot_radius);
    }

    /// A hollow merge needs a ring thick enough to see; if the hole were as big
    /// as the node, nothing would be drawn at all.
    #[test]
    fn a_hollow_node_still_has_a_visible_ring() {
        let m = metrics();
        assert!(m.dot_radius - m.line_width > 0.5);
    }

    /// Nodes must not overlap the row above or below.
    #[test]
    fn nodes_fit_within_their_row() {
        let m = metrics();
        assert!(m.head_radius * 2.0 < m.row_height);
    }

    /// The graph column must line up with the commit list, or every node drifts
    /// away from the row it belongs to.
    #[test]
    fn the_row_height_matches_the_commit_list() {
        assert_eq!(Metrics::default().row_height, crate::tokens::chrome::ROW_H);
    }

    #[test]
    fn every_segment_of_a_row_is_emitted() {
        let m = metrics();
        let mut r = row(0);
        r.through.push(Lane { lane: 3, color: 1 });
        r.to_parents.push(Lane { lane: 0, color: 0 });
        r.to_parents.push(Lane { lane: 2, color: 5 });
        r.from_children.push(Lane { lane: 4, color: 6 });

        let mut out = Vec::new();
        segments(2, &r, &m, &mut out);

        assert_eq!(out.len(), 4);
    }
}
