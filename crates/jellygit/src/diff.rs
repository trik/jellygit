//! Painting a unified diff.
//!
//! Shared by the commit detail, which shows what a commit changed, and the
//! Changes screen, which shows what the working tree has changed since — the
//! two are the same picture and should be the same code.

use egui::{Align, Color32, Layout, RichText, Sense, pos2, vec2};
use jg_git::{DiffLine, FileDiff, Patch, PatchLineKind};

use crate::style;
use crate::tokens::{Palette, space, text};
use crate::widgets;

/// Diff gutter: an old and a new line-number column, then the stripe that marks
/// the change.
const NUMBER_W: f32 = 38.0;
const GUTTER_W: f32 = NUMBER_W * 2.0;
const STRIPE_W: f32 = 3.0;
/// Room at the right of a hunk header for its stage button.
const BUTTON_W: f32 = 96.0;
/// The design system's `--sp-5` body inset, held to by every row rather than by
/// the panel around them: a row's tint runs edge to edge, as a diff's does
/// everywhere, and what is *written* on it keeps clear of the border.
const PAD_X: f32 = space::SP_5;

/// Where a row's columns sit inside the rectangle it is painted into.
///
/// One place, because the two renderers — a commit's diff and the working
/// tree's stageable patch — have to line up with each other, and because the
/// thing that went wrong here is arithmetic: every column was measured from the
/// row's own left edge, so the line numbers sat against the panel border and
/// the code ran under it on the right.
struct Columns {
    /// Where the pick tick goes, in the margin ahead of the numbers.
    tick: f32,
    /// The right edge of each line-number column; they are set right-aligned.
    old: f32,
    new: f32,
    /// The stripe that says what the line does to the file.
    stripe: f32,
    /// Where the code starts.
    text: f32,
    /// Where anything on the row must stop.
    right: f32,
}

impl Columns {
    fn of(rect: egui::Rect) -> Self {
        let x = rect.min.x + PAD_X;
        Self {
            tick: x,
            old: x + NUMBER_W,
            new: x + GUTTER_W - space::SP_2,
            stripe: x + GUTTER_W,
            text: x + GUTTER_W + STRIPE_W + space::SP_3,
            right: rect.max.x - PAD_X,
        }
    }
}

/// How a single row is painted, whichever of the two models it came from.
struct Row<'a> {
    old: Option<u32>,
    new: Option<u32>,
    sign: char,
    text: &'a str,
    fill: Option<Color32>,
    stripe: Option<Color32>,
    fg: Color32,
}

impl Row<'_> {
    /// The colours a line takes from what it does to the file.
    fn tones(p: &Palette, sign: char) -> (Option<Color32>, Option<Color32>, Color32) {
        match sign {
            '+' => (Some(p.diff_add_bg), Some(p.diff_add_gutter), p.diff_add_fg),
            '-' => (Some(p.diff_del_bg), Some(p.diff_del_gutter), p.diff_del_fg),
            '@' => (Some(p.bg_sunken), None, p.fg_muted),
            _ => (None, None, p.diff_ctx_fg),
        }
    }
}

/// Paint one row of a diff into `rect`.
fn paint(
    painter: &egui::Painter,
    p: &Palette,
    rect: egui::Rect,
    row: &Row<'_>,
    font: &egui::FontId,
) {
    let (top, row_h) = (rect.min, rect.height());
    let at = Columns::of(rect);
    let middle = top.y + row_h / 2.0;

    // A jelly fill plus a saturated stripe in the gutter, so a change is
    // legible on the light theme where a tinted background alone nearly
    // disappears. The fill is the one thing that runs the whole width: a diff
    // reads as a continuous surface, and a tint inset from the border would
    // read as a card per line.
    if let Some(fill) = row.fill {
        painter.rect_filled(rect, 0, fill);
    }
    if let Some(stripe) = row.stripe {
        painter.rect_filled(
            egui::Rect::from_min_size(pos2(at.stripe, top.y), vec2(STRIPE_W, row_h)),
            0,
            stripe,
        );
    }

    // Two line-number columns, old then new, ahead of the stripe.
    let number = |value: Option<u32>, x: f32| {
        if let Some(value) = value {
            painter.text(
                pos2(x, middle),
                egui::Align2::RIGHT_CENTER,
                value,
                font.clone(),
                p.fg_muted,
            );
        }
    };
    number(row.old, at.old);
    number(row.new, at.new);

    // Clipped where the padding starts rather than at the panel's border, so a
    // long line runs out of room with a margin to spare instead of touching
    // the frame — and, in the pane on the right, sliding under the scrollbar.
    painter
        .with_clip_rect(
            painter
                .clip_rect()
                .intersect(egui::Rect::from_min_max(top, pos2(at.right, rect.max.y))),
        )
        .text(
            pos2(at.text, middle),
            egui::Align2::LEFT_CENTER,
            format!("{} {}", row.sign, row.text),
            font.clone(),
            row.fg,
        );
}

/// Paint `+42 −8` ending at `right`, and say how wide it was.
///
/// The design system's `FileRow` puts these at the end of the row: added in the
/// success green, removed in the danger red, and a real minus sign rather than
/// a hyphen. The width comes back so the path beside them can be given what is
/// left rather than running underneath.
pub fn counts(
    painter: &egui::Painter,
    p: &Palette,
    right: egui::Pos2,
    lines: Option<jg_git::Lines>,
) -> f32 {
    let Some(lines) = lines else {
        return 0.0;
    };

    let font = style::mono(text::FS_11);
    let mut x = right.x;
    let mut width = 0.0;

    // Right to left, so each is placed against what has already been drawn.
    for (text, colour) in [
        (format!("−{}", lines.removed), p.diff_del_fg),
        (format!("+{}", lines.added), p.diff_add_fg),
    ] {
        let galley = painter.layout_no_wrap(text, font.clone(), colour);
        let w = galley.size().x;
        painter.galley(pos2(x - w, right.y - galley.size().y / 2.0), galley, colour);
        x -= w + space::SP_2;
        width += w + space::SP_2;
    }

    width
}

/// A quiet line of prose where a diff would go.
///
/// Laid out top-down explicitly: these are called from inside horizontal
/// arrangements, where a bare label would flow sideways off the pane.
/// Inset, unlike the rows below it: a sentence is not a list, and the panel
/// these stand in is otherwise empty, so a line of prose against the border is
/// the only thing there is to look at.
pub fn note(ui: &mut egui::Ui, p: &Palette, message: &str) {
    ui.with_layout(Layout::top_down(Align::Min), |ui| {
        widgets::padded(ui, |ui| {
            ui.label(
                RichText::new(message)
                    .font(style::ui(text::FS_12))
                    .color(p.fg_muted),
            );
        });
    });
}

pub fn spinner(ui: &mut egui::Ui, p: &Palette, message: &str) {
    ui.with_layout(Layout::top_down(Align::Min), |ui| {
        widgets::padded(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new(message)
                        .font(style::ui(text::FS_12))
                        .color(p.fg_muted),
                );
            });
        });
    });
}

/// Paint `diff`, or say why there is nothing to paint.
pub fn view(ui: &mut egui::Ui, p: &Palette, id: &str, diff: &FileDiff) {
    if diff.binary {
        note(ui, p, "Binary file.");
        return;
    }
    if diff.lines.is_empty() {
        note(ui, p, "No textual changes.");
        return;
    }

    let font = style::mono(text::FS_12);
    let row_h = (text::FS_12 * text::LH_CODE).ceil();

    egui::ScrollArea::both()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(ui, row_h, diff.lines.len(), |ui, range| {
            let width = ui.available_width().max(320.0);
            let (_, painter) =
                ui.allocate_painter(vec2(width, row_h * range.len() as f32), Sense::hover());
            let top = painter.clip_rect().min;

            for (n, line) in diff.lines[range].iter().enumerate() {
                let y = top.y + row_h * n as f32;
                let rect = egui::Rect::from_min_size(pos2(top.x, y), vec2(width, row_h));

                let sign = match line {
                    DiffLine::Added { .. } => '+',
                    DiffLine::Removed { .. } => '-',
                    DiffLine::Hunk(_) => '@',
                    DiffLine::Context { .. } => ' ',
                };
                let (fill, stripe, fg) = Row::tones(p, sign);
                paint(
                    &painter,
                    p,
                    rect,
                    &Row {
                        old: line.old_line(),
                        new: line.new_line(),
                        // The header is its own text; it has no sign column.
                        sign: if sign == '@' { ' ' } else { sign },
                        text: line.text(),
                        fill,
                        stripe,
                        fg,
                    },
                    &font,
                );
            }
        });
}

#[cfg(test)]
mod tests {
    use super::{Columns, PAD_X, Picked};
    use jg_git::Chosen;

    /// Every column is measured from the padded content edge, not from the
    /// row's own, or the numbers sit against the panel border and the code runs
    /// under it — which is what "the diff panel has no padding" was.
    #[test]
    fn a_diff_rows_columns_keep_clear_of_the_row_edges() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 40.0), egui::vec2(400.0, 18.0));
        let c = Columns::of(rect);

        assert!(c.tick - rect.min.x >= PAD_X, "the tick is against the edge");
        assert!(c.text - rect.min.x >= PAD_X, "the code is against the edge");
        assert!(
            rect.max.x - c.right >= PAD_X,
            "nothing stops short of the right edge"
        );
    }

    /// And they stay in the order they are read in, whatever the numbers above
    /// are changed to.
    #[test]
    fn a_diff_rows_columns_are_in_reading_order() {
        let c = Columns::of(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(400.0, 18.0),
        ));

        assert!(c.tick < c.old, "the tick is drawn over the old numbers");
        assert!(c.old < c.new && c.new < c.stripe && c.stripe < c.text);
        assert!(c.text < c.right);
    }

    #[test]
    fn picked_lines_are_grouped_under_the_hunk_they_belong_to() {
        let mut picked = Picked::default();
        picked.toggle(0, 3);
        picked.toggle(2, 1);
        picked.toggle(0, 7);

        assert_eq!(
            picked.chosen(3),
            [
                Chosen::Lines(vec![3, 7]),
                // A hunk nobody picked from is left alone rather than emptied.
                Chosen::Nothing,
                Chosen::Lines(vec![1]),
            ]
        );
    }

    #[test]
    fn picking_the_same_line_twice_puts_it_back() {
        let mut picked = Picked::default();
        picked.toggle(1, 4);
        picked.toggle(1, 4);

        assert!(picked.is_empty());
        assert_eq!(picked.chosen(2), [Chosen::Nothing, Chosen::Nothing]);
    }
}

/// Which row of a patch a click landed on.
pub enum Clicked {
    /// The stage/unstage button on hunk `n`'s header.
    Hunk(usize),
    /// A changed line, at `line` of hunk `hunk`, to add to or drop from the
    /// selection.
    Line { hunk: usize, line: usize },
    /// The button that acts on whatever lines are selected.
    Selection,
}

/// Which lines of which hunks the user has picked out.
///
/// Empty means "no line selection", which is what makes the per-hunk buttons
/// the plain reading of the screen until someone starts choosing lines.
#[derive(Default)]
pub struct Picked {
    lines: std::collections::BTreeSet<(usize, usize)>,
}

impl Picked {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    pub fn toggle(&mut self, hunk: usize, line: usize) {
        if !self.lines.remove(&(hunk, line)) {
            self.lines.insert((hunk, line));
        }
    }

    fn has(&self, hunk: usize, line: usize) -> bool {
        self.lines.contains(&(hunk, line))
    }

    /// The selection as the patch layer wants it: one entry per hunk.
    pub fn chosen(&self, hunks: usize) -> Vec<jg_git::Chosen> {
        (0..hunks)
            .map(|h| {
                let lines: Vec<usize> = self
                    .lines
                    .iter()
                    .filter(|(hunk, _)| *hunk == h)
                    .map(|(_, line)| *line)
                    .collect();
                if lines.is_empty() {
                    jg_git::Chosen::Nothing
                } else {
                    jg_git::Chosen::Lines(lines)
                }
            })
            .collect()
    }
}

/// Paint `patch`, with a button on each hunk header to stage or unstage that
/// hunk on its own.
///
/// `verb` is what the button says, which is the only thing that differs between
/// the staged and unstaged halves of the screen.
pub fn patch_view(
    ui: &mut egui::Ui,
    p: &Palette,
    id: &str,
    patch: &Patch,
    verb: &str,
    picked: &Picked,
    busy: bool,
) -> Option<Clicked> {
    if patch.binary {
        note(ui, p, "Binary file.");
        return None;
    }

    // Flattened once per frame: a hunk header followed by its lines, which is
    // the order they are painted in and the order `show_rows` needs to index.
    let rows: Vec<(usize, Option<usize>)> = patch
        .hunks
        .iter()
        .enumerate()
        .flat_map(|(h, hunk)| {
            std::iter::once((h, None)).chain((0..hunk.lines.len()).map(move |l| (h, Some(l))))
        })
        .collect();

    let font = style::mono(text::FS_12);
    let row_h = (text::FS_12 * text::LH_CODE).ceil();
    let mut clicked = None;

    egui::ScrollArea::both()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(ui, row_h, rows.len(), |ui, range| {
            let width = ui.available_width().max(320.0);
            let (_, painter) =
                ui.allocate_painter(vec2(width, row_h * range.len() as f32), Sense::hover());
            let top = painter.clip_rect().min;

            for (n, &(h, line)) in rows[range].iter().enumerate() {
                let hunk = &patch.hunks[h];
                let y = top.y + row_h * n as f32;
                let rect = egui::Rect::from_min_size(pos2(top.x, y), vec2(width, row_h));

                let Some(line) = line else {
                    let (fill, stripe, fg) = Row::tones(p, '@');
                    paint(
                        &painter,
                        p,
                        rect,
                        &Row {
                            old: None,
                            new: None,
                            sign: ' ',
                            text: &format!(
                                "@@ -{} +{} @@{}",
                                hunk.old_start, hunk.new_start, hunk.section
                            ),
                            fill,
                            stripe,
                            fg,
                        },
                        &font,
                    );

                    // Placed over the painted row rather than laid out beside
                    // it: the rows are painted in one pass to keep scrolling a
                    // long diff cheap, and a widget still needs a rectangle.
                    let at = egui::Rect::from_min_size(
                        pos2(Columns::of(rect).right - BUTTON_W, y),
                        vec2(BUTTON_W, row_h),
                    );
                    // Once lines are being picked out, a whole-hunk button
                    // beside them would be ambiguous about which it acts on.
                    let label = if picked.is_empty() {
                        verb.to_owned()
                    } else {
                        format!("{verb} {}", picked.len())
                    };
                    if ui
                        .put(
                            at,
                            egui::Button::new(RichText::new(label).font(style::ui(text::FS_11)))
                                .frame(true),
                        )
                        .on_hover_text(if picked.is_empty() {
                            "Only this hunk".to_owned()
                        } else {
                            format!("Only the {} selected lines", picked.len())
                        })
                        .clicked()
                        && !busy
                    {
                        clicked = Some(if picked.is_empty() {
                            Clicked::Hunk(h)
                        } else {
                            Clicked::Selection
                        });
                    }
                    continue;
                };

                let at = line;
                let line = &hunk.lines[at];
                let sign = match line.kind {
                    PatchLineKind::Added => '+',
                    PatchLineKind::Removed => '-',
                    PatchLineKind::NoNewline => '\\',
                    PatchLineKind::Context => ' ',
                };
                let (fill, stripe, fg) = Row::tones(p, sign);
                paint(
                    &painter,
                    p,
                    rect,
                    &Row {
                        old: line.old,
                        new: line.new,
                        sign,
                        text: &line.text,
                        fill,
                        stripe,
                        fg,
                    },
                    &font,
                );

                // A hunk that cannot be divided is offered whole or not at all,
                // so its lines are not worth clicking.
                if !line.is_change() || !hunk.divisible() {
                    continue;
                }

                let hit = ui.interact(rect, egui::Id::new((id, h, at)), Sense::click());
                if picked.has(h, at) {
                    // A tick in the margin, left of the line numbers: the row is
                    // already tinted by what it does to the file, so another
                    // fill would say two things at once.
                    painter.text(
                        pos2(Columns::of(rect).tick, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        "✔",
                        font.clone(),
                        p.accent,
                    );
                    painter.rect_stroke(
                        rect,
                        0,
                        egui::Stroke::new(1.0, p.accent),
                        egui::StrokeKind::Inside,
                    );
                } else if hit.hovered() {
                    painter.text(
                        pos2(Columns::of(rect).tick, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        "✔",
                        font.clone(),
                        p.fg_muted,
                    );
                }
                if hit.clicked() && !busy {
                    clicked = Some(Clicked::Line { hunk: h, line: at });
                }
            }
        });

    clicked
}
