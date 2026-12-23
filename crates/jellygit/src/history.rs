//! The commit list and its graph.
//!
//! Every row is the same height, so the list is a `uniform_list`: only the
//! rows on screen are built, which is what keeps a hundred-thousand-commit
//! history as quick as a small one. Each row paints its own slice of the
//! graph, from the shared geometry in `jg_app::graph`.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::graph::{Metrics, Node, Point as GraphPoint, Segment, segments};
use jg_app::present::{author_lane, format_age, initials, now, short_hash};
use jg_app::tokens::{radius, space, text};
use jg_git::{RefEntry, RefKind, Scope};
use jg_graph::Row;

use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::tooltip::Tooltip;

use crate::assets::Icon;
use crate::tab::Tab;
use crate::theme::{ActivePalette as _, CODE_FONT, Palette};
use crate::ui::{self, Title};

actions!(history, [SelectUp, SelectDown]);

/// The arrow keys, while the list has focus.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectUp, Some("History")),
        KeyBinding::new("down", SelectDown, Some("History")),
    ]);
}

/// Fixed columns at the right, so the eye can scan straight down them.
const HASH_W: f32 = 62.0;
const AGE_W: f32 = 44.0;
const AVATAR: f32 = 16.0;
/// The author column is as wide as the names in it, within these.
const AUTHOR_W: f32 = 150.0;
const AUTHOR_MIN_W: f32 = 72.0;
/// Ref chips shown before the rest are counted as `+N`.
const CHIPS: usize = 3;
const CHIP_MAX_W: f32 = 170.0;
/// How far a row the search does not match is taken down.
const FADED: f32 = 0.35;
const SKELETON_W: f32 = 220.0;

impl Tab {
    pub fn history(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let count = self.loaded().map_or(0, |l| l.commits.len());
        let scope = self.scope;
        let scopes = [
            ("All", Scope::All),
            ("Local", Scope::Local),
            ("Remote", Scope::Remote),
        ]
        .into_iter()
        .map(|(label, s)| {
            div()
                .id(SharedString::from(format!("scope-{label}")))
                .cursor_pointer()
                .test_support()
                .px(px(space::SP_4))
                .py(px(space::SP_1))
                .rounded(px(f32::from(radius::SM)))
                .text_color(if s == scope { p.fg_primary } else { p.fg_muted })
                .when(s == scope, |b| b.bg(p.bg_active))
                .hover(|b| b.text_color(p.fg_primary))
                .on_click(cx.listener(move |tab, _, _, cx| tab.set_scope(s, cx)))
                .child(label)
        });

        let list = uniform_list("history", count, cx.processor(Self::rows))
            .track_scroll(&self.scroll)
            .size_full();

        ui::panel(
            Title::Label(format!("History · {count} shown").into()),
            h_flex()
                .gap(px(space::SP_1))
                .text_size(px(text::FS_12))
                .children(scopes),
            div()
                .id("history-list")
                .key_context("History")
                .track_focus(&self.focus)
                .size_full()
                .on_action(cx.listener(|tab, _: &SelectUp, _, cx| tab.move_selection(false, cx)))
                .on_action(cx.listener(|tab, _: &SelectDown, _, cx| tab.move_selection(true, cx)))
                .when(count == 0 && self.loaded().is_some(), |l| {
                    l.child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(p.fg_muted)
                            .child("Nothing committed yet."),
                    )
                })
                .when(count > 0, |l| l.child(list))
                .children(self.track_tip(cx)),
            cx,
        )
    }

    /// The branch a graph line belongs to, named beside the pointer: far down
    /// a history, the chip that said whose line it is has long scrolled away.
    fn track_tip(&self, cx: &App) -> Option<AnyElement> {
        let p = cx.palette();
        let (owner, color, at) = self.track?;
        let loaded = self.loaded()?;
        let line = loaded.owners.name(owner, &loaded.commits)?;
        let kind = match line.kind {
            Some(RefKind::LocalBranch) => Some("local branch".to_owned()),
            Some(RefKind::RemoteBranch) => Some("remote branch".to_owned()),
            Some(RefKind::Tag) => Some("tag".to_owned()),
            None => line
                .merged_into
                .as_ref()
                .map(|into| format!("merged into {into}")),
        };
        let color = p.lanes.get(color);
        let tip = v_flex()
            .px(px(space::SP_4))
            .py(px(space::SP_3))
            .gap(px(space::SP_1))
            .bg(p.bg_raised)
            .border_1()
            .border_color(p.border_default)
            .rounded(px(f32::from(radius::MD)))
            .shadow_md()
            .child(
                h_flex()
                    .gap(px(space::SP_3))
                    .child(div().size(px(8.)).rounded_full().bg(color))
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .text_size(px(text::FS_12))
                            .text_color(if line.name.is_some() {
                                p.fg_primary
                            } else {
                                p.fg_muted
                            })
                            .child(SharedString::from(
                                line.name
                                    .clone()
                                    .unwrap_or_else(|| "unnamed branch".to_owned()),
                            )),
                    ),
            )
            .children(kind.map(|k| {
                div()
                    .text_size(px(text::FS_11))
                    .text_color(p.fg_muted)
                    .child(SharedString::from(k))
            }));
        Some(
            deferred(anchored().position(at + point(px(14.), px(14.))).child(tip))
                .with_priority(1)
                .into_any_element(),
        )
    }

    /// The pointer moved over row `i`'s graph, whose cell is at `cell`.
    fn hover_graph(
        &mut self,
        i: usize,
        at: Point<Pixels>,
        cell: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(loaded) = self.loaded() else { return };
        let m = Metrics {
            row_height: self.row_h,
            ..Metrics::default()
        };
        let local = at - cell.origin;
        let content = jg_app::graph::point(
            f32::from(local.x),
            m.row_height * i as f32 + f32::from(local.y),
        );
        let track = jg_app::graph::track_at(&loaded.layout, &m, content);
        let was = self.track.map(|(owner, color, _)| (owner, color));
        self.track = track.map(|(owner, color)| (owner, color, at));
        if was.is_some() || track.is_some() {
            cx.notify();
        }
    }

    fn rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = *cx.palette();
        let Some(loaded) = self.loaded() else {
            return Vec::new();
        };

        // The rows on screen are the ones worth having words for.
        let unread = range
            .clone()
            .any(|i| loaded.commits.get(i).is_some_and(|c| c.details.is_none()));

        let m = Metrics {
            row_height: self.row_h,
            ..Metrics::default()
        };
        let graph_w = m.width(loaded.layout.lane_count.max(1));
        let author_w = range
            .clone()
            .filter_map(|i| loaded.commits.get(i)?.author_name())
            .map(|name| name.chars().count() as f32 * 6.4)
            .fold(0.0f32, f32::max);
        let author_col =
            (AVATAR + space::SP_2 + author_w + space::SP_5).clamp(AUTHOR_MIN_W, AUTHOR_W);
        // Hovering a line fades every line but that one; hovering a row,
        // every line but the one it sits on.
        let focus = self.track.map(|(_, color, _)| color).or_else(|| {
            self.hovered
                .and_then(|i| loaded.layout.rows.get(i))
                .map(|row| row.color)
        });
        let searching = self.search.is_active();
        let now = now();
        let tab = cx.entity().downgrade();

        let rows: Vec<AnyElement> = range
            .clone()
            .filter_map(|i| {
                let commit = loaded.commits.get(i)?;
                let selected = self.selected == Some(i);
                let faded = searching && !self.search.is_hit(i);
                let is_head = loaded.head.target == Some(commit.id);
                let node = Node::of(is_head, commit.parents.len());
                let refs = loaded
                    .refs_by_row
                    .get(&i)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let head_branch = loaded.head.branch.as_deref();

                // The cell keeps where it was painted, for the pointer.
                let cell = Rc::new(Cell::new(Bounds::default()));
                let graph = div()
                    .id(("graph", i))
                    .test_support()
                    .w(px(graph_w))
                    .h_full()
                    .flex_none()
                    .on_mouse_move(cx.listener({
                        let cell = cell.clone();
                        move |tab, e: &MouseMoveEvent, _, cx| {
                            tab.hover_graph(i, e.position, cell.get(), cx)
                        }
                    }))
                    .on_hover(cx.listener(|tab, hovered: &bool, _, cx| {
                        if !*hovered && tab.track.take().is_some() {
                            cx.notify();
                        }
                    }))
                    .child(
                        graph_cell(&loaded.layout.rows, i, node, focus, &p, cell, self.row_h)
                            .size_full(),
                    );

                let summary = match commit.summary() {
                    Some(s) => div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(p.fg_primary)
                        .child(SharedString::from(s.to_owned()))
                        .into_any_element(),
                    None => ui::skeleton(SKELETON_W, cx),
                };
                let author = match commit.author_name() {
                    Some(name) => h_flex()
                        .gap(px(space::SP_2))
                        .min_w_0()
                        .child(avatar(name, p.lanes.get(author_lane(name))))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(text::FS_12))
                                .text_color(p.fg_secondary)
                                .child(SharedString::from(name.to_owned())),
                        )
                        .into_any_element(),
                    None => ui::skeleton(author_col - AVATAR - space::SP_4, cx),
                };

                Some(
                    h_flex()
                        .id(("commit", i))
                        .test_support()
                        .relative()
                        .h(px(self.row_h))
                        .w_full()
                        .pr(px(space::SP_5))
                        .rounded(px(f32::from(radius::XS)))
                        .when(selected, |r| {
                            // A jelly fill and a rule inside the left edge —
                            // never a border, which would fight the graph.
                            r.bg(p.bg_selected).child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .bottom_0()
                                    .w(px(2.))
                                    .bg(p.accent),
                            )
                        })
                        .when(!selected, |r| r.hover(|r| r.bg(p.bg_hover)))
                        .on_hover(cx.listener(move |tab, hovered: &bool, _, cx| {
                            let was = tab.hovered;
                            if *hovered {
                                tab.hovered = Some(i);
                            } else if tab.hovered == Some(i) {
                                tab.hovered = None;
                            }
                            if tab.hovered != was {
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |tab, _, window, cx| {
                            window.focus(&tab.focus, cx);
                            tab.select(i, cx);
                        }))
                        .child(graph)
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .gap(px(space::SP_5))
                                .when(faded, |r| r.opacity(FADED))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(space::SP_2))
                                        .overflow_hidden()
                                        .children(chips(refs, head_branch, i, &p))
                                        .child(summary),
                                )
                                .child(
                                    div()
                                        .w(px(HASH_W))
                                        .flex_none()
                                        .font_family(CODE_FONT)
                                        .text_size(px(text::FS_11))
                                        .text_color(p.fg_muted)
                                        .child(SharedString::from(short_hash(&commit.id))),
                                )
                                .child(div().w(px(author_col)).flex_none().child(author))
                                .child(
                                    div()
                                        .w(px(AGE_W))
                                        .flex_none()
                                        .flex()
                                        .justify_end()
                                        .font_family(CODE_FONT)
                                        .text_size(px(text::FS_11))
                                        .text_color(p.fg_muted)
                                        .children(
                                            commit
                                                .time()
                                                .map(|t| SharedString::from(format_age(t, now))),
                                        ),
                                ),
                        )
                        .context_menu({
                            let (tab, id) = (tab.clone(), commit.id);
                            move |menu, _, cx| match tab.upgrade() {
                                Some(t) => t.update(cx, |t, cx| t.commit_menu(id, menu, cx)),
                                None => menu,
                            }
                        })
                        .into_any_element(),
                )
            })
            .collect();

        if unread {
            self.fill_from(range.start);
        }
        rows
    }
}

/// Colour for a ref, from the lane ramp rather than the semantic one: a red
/// branch name would read as an error.
fn ref_color(p: &Palette, kind: RefKind, is_head: bool) -> Hsla {
    match kind {
        // The checked-out branch takes the brand hue; other locals are dimmed
        // from it so the current one stands out in a long list.
        RefKind::LocalBranch if is_head => p.lanes.get(0),
        RefKind::LocalBranch => p.lanes.get(0).opacity(0.75),
        RefKind::RemoteBranch => p.lanes.get(4),
        RefKind::Tag => p.lanes.get(7),
    }
}

/// The design system's `RefLabel`s for a row: a glyph, the name, and `HEAD`
/// after the checked-out branch. Past [`CHIPS`], the rest are counted.
fn chips(refs: &[RefEntry], head: Option<&str>, row: usize, p: &Palette) -> Vec<AnyElement> {
    let chip = |color: Hsla| {
        h_flex()
            .flex_none()
            .h(px(18.))
            .px(px(5.))
            .gap(px(space::SP_2))
            .rounded(px(f32::from(radius::SM)))
            .bg(color.opacity(0.14))
            .border_1()
            .border_color(color.opacity(0.34))
            .font_family(CODE_FONT)
            .text_size(px(text::FS_11))
            .text_color(color)
    };
    let mut out: Vec<AnyElement> = refs
        .iter()
        .take(CHIPS)
        .map(|r| {
            let is_head = r.kind == RefKind::LocalBranch && head == Some(r.name.as_str());
            let color = ref_color(p, r.kind, is_head);
            let icon = match r.kind {
                RefKind::LocalBranch => Icon::Branch,
                RefKind::RemoteBranch => Icon::Cloud,
                RefKind::Tag => Icon::Tag,
            };
            chip(color)
                .max_w(px(CHIP_MAX_W))
                .child(icon.el(11.0, color))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(r.name.clone())),
                )
                .when(is_head, |c| {
                    c.child(
                        div()
                            .text_size(px(9.))
                            .font_weight(FontWeight::BOLD)
                            .child("HEAD"),
                    )
                })
                .into_any_element()
        })
        .collect();
    if refs.len() > CHIPS {
        // Named under the pointer: what is counted is still there.
        let names = refs[CHIPS..]
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        out.push(
            chip(p.fg_muted)
                .id(("more-refs", row))
                .tooltip(move |window, cx| Tooltip::new(names.clone()).build(window, cx))
                .child(format!("+{}", refs.len() - CHIPS))
                .into_any_element(),
        );
    }
    out
}

/// A circle of initials: the same person is the same colour in every list.
fn avatar(name: &str, color: Hsla) -> impl IntoElement {
    div()
        .size(px(AVATAR))
        .flex_none()
        .rounded_full()
        .bg(color.opacity(0.22))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(7.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(SharedString::from(initials(name)))
}

/// Row `i`'s slice of the graph. Segments cross row boundaries, so the rows
/// on either side are laid out too, and everything is clipped to this row.
#[allow(clippy::too_many_arguments)]
fn graph_cell(
    rows: &[Row],
    i: usize,
    node: Node,
    focus: Option<u16>,
    p: &Palette,
    painted: Rc<Cell<Bounds<Pixels>>>,
    row_h: f32,
) -> Canvas<()> {
    let near: Vec<(usize, Row)> = (i.saturating_sub(1)..(i + 2).min(rows.len()))
        .map(|k| (k, rows[k].clone()))
        .collect();
    let lanes = p.lanes;
    let dim = p.lane_dim;
    canvas(
        move |bounds, _, _| painted.set(bounds),
        move |bounds, (), window, _| {
            let m = Metrics {
                row_height: row_h,
                ..Metrics::default()
            };
            // Content space has row 0 at the top of the whole list.
            let origin = point(
                bounds.origin.x,
                bounds.origin.y - px(m.row_height * i as f32),
            );
            let at = |q: GraphPoint| point(origin.x + px(q.x), origin.y + px(q.y));
            let color = |c: u16| {
                let lane = lanes.get(c);
                match focus {
                    Some(f) if f % 8 != c % 8 => lane.opacity(dim),
                    _ => lane,
                }
            };

            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let mut segs = Vec::new();
                for (k, row) in &near {
                    segments(*k, row, &m, &mut segs);
                }
                for seg in segs {
                    let mut path = PathBuilder::stroke(px(m.line_width));
                    let c = match seg {
                        Segment::Straight { from, to, color } => {
                            path.move_to(at(from));
                            path.line_to(at(to));
                            color
                        }
                        Segment::Curve {
                            from,
                            c1,
                            c2,
                            to,
                            color,
                        } => {
                            path.move_to(at(from));
                            path.cubic_bezier_to(at(to), at(c1), at(c2));
                            color
                        }
                    };
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color(c));
                    }
                }

                let Some((_, row)) = near.iter().find(|(k, _)| *k == i) else {
                    return;
                };
                let center = at(jg_app::graph::dot(i, row, &m));
                let fill_color = color(row.color);
                let circle = |r: f32| Bounds::centered_at(center, size(px(r * 2.), px(r * 2.)));
                match node {
                    Node::Commit => {
                        window.paint_quad(
                            fill(circle(m.dot_radius), fill_color).corner_radii(px(m.dot_radius)),
                        );
                    }
                    // Hollow, so a merge reads as the same weight as the
                    // lines meeting at it.
                    Node::Merge => window.paint_quad(
                        fill(circle(m.dot_radius), transparent_black())
                            .corner_radii(px(m.dot_radius))
                            .border_widths(px(m.line_width))
                            .border_color(fill_color),
                    ),
                    // Haloed, so HEAD is findable while scrolling.
                    Node::Head => {
                        window.paint_quad(
                            fill(circle(m.head_radius), fill_color.opacity(0.30))
                                .corner_radii(px(m.head_radius)),
                        );
                        window.paint_quad(
                            fill(circle(m.dot_radius), fill_color).corner_radii(px(m.dot_radius)),
                        );
                    }
                }
            });
        },
    )
}
