//! Paints the graph the shared geometry lays out.
//!
//! Where each line and node goes is [`jg_app::graph`]'s, shared with the GPUI
//! front end; this is only how egui draws them.

use egui::{Color32, Painter, Pos2, Stroke, Vec2, pos2};
pub use jg_app::graph::{Metrics, Node, Segment, segments};

use crate::tokens::{LANE_COUNT, Palette};

/// [`LANE_COUNT`] as the lane/colour indices are typed.
const LANE_COUNT_U16: u16 = LANE_COUNT as u16;

/// A content-space point as egui positions it.
fn pos(p: jg_app::graph::Point) -> Pos2 {
    pos2(p.x, p.y)
}

/// Paint `segments`, offset from content space into screen space by `origin`.
///
/// When `focus` is set, every line not of that colour is dimmed to
/// `palette.lane_dim`. On a history with many long-running branches that is the
/// difference between following one line down the page and losing it in the
/// weave.
///
/// Keyed on colour rather than lane index because a branch keeps its colour
/// when it changes lane, and lane indices are recycled once a branch closes —
/// so colour is what actually identifies a line. The cost is that colours
/// repeat every [`crate::tokens::LANE_COUNT`] lanes, so a very wide graph can
/// light up a second, unrelated branch.
pub fn paint(
    painter: &Painter,
    segments: &[Segment],
    origin: Vec2,
    palette: &Palette,
    focus: Option<u16>,
    m: &Metrics,
) {
    let color = |i: u16| {
        let c = palette.lanes.get(i);
        match focus {
            Some(focus) if focus % LANE_COUNT_U16 != i % LANE_COUNT_U16 => {
                c.gamma_multiply(palette.lane_dim)
            }
            _ => c,
        }
    };

    for segment in segments {
        match *segment {
            Segment::Straight { from, to, color: c } => {
                painter.line_segment(
                    [pos(from) + origin, pos(to) + origin],
                    Stroke::new(m.line_width, color(c)),
                );
            }
            Segment::Curve {
                from,
                c1,
                c2,
                to,
                color: c,
            } => {
                painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                    [
                        pos(from) + origin,
                        pos(c1) + origin,
                        pos(c2) + origin,
                        pos(to) + origin,
                    ],
                    false,
                    Color32::TRANSPARENT,
                    Stroke::new(m.line_width, color(c)),
                ));
            }
        }
    }
}

/// Paint a commit's node.
pub fn paint_dot(
    painter: &Painter,
    at: Pos2,
    color: Color32,
    background: Color32,
    node: Node,
    m: &Metrics,
) {
    match node {
        Node::Commit => {
            painter.circle_filled(at, m.dot_radius, color);
        }
        // Hollow: a ring of `line_width`, so a merge reads as the same weight
        // as the lines meeting at it.
        Node::Merge => {
            painter.circle_filled(at, m.dot_radius, color);
            painter.circle_filled(at, m.dot_radius - m.line_width, background);
        }
        // Haloed: a translucent ring outside the node, so HEAD is findable
        // while scrolling without changing the node's own size on the lane.
        Node::Head => {
            painter.circle_filled(at, m.head_radius, color.gamma_multiply(0.30));
            painter.circle_filled(at, m.dot_radius, color);
        }
    }
}
