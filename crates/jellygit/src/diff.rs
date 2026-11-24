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
    /// A `@@` header, whose function name, after the second `@@`, is set
    /// brighter than the line counts ahead of it: the name is what is read.
    header: bool,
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

/// Paint one row of a diff into `rect`, the part of the row on screen.
///
/// Only the code moves when the diff is scrolled sideways, by `scrolled`: the
/// fill, the numbers and the stripe are painted against `rect` itself, so the
/// line numbers stay beside the code they number however far it has gone.
///
/// Wrapped, the code breaks at the right edge onto as many rows as it needs —
/// `rect` is already that tall, from [`rows_needed`] — and the numbers and the
/// stripe stay with its first row and the whole of it respectively.
fn paint(
    painter: &egui::Painter,
    p: &Palette,
    rect: egui::Rect,
    scrolled: f32,
    wrap: bool,
    row: &Row<'_>,
    font: &egui::FontId,
) {
    let top = rect.min;
    let at = Columns::of(rect);
    let row_h = row_h();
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
            egui::Rect::from_min_size(pos2(at.stripe, top.y), vec2(STRIPE_W, rect.height())),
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

    // Laid out as one job whatever the mode, at the row height, so that a
    // wrapped line's rows are exactly as tall as the rows it was given.
    let format = |color| egui::TextFormat {
        font_id: font.clone(),
        color,
        line_height: Some(row_h),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    let line = code(row.sign, row.text);
    match row.header.then(|| section_at(&line)).flatten() {
        Some(at) => {
            job.append(&line[..at], 0.0, format(row.fg));
            job.append(&line[at..], 0.0, format(p.fg_secondary));
        }
        None => job.append(&line, 0.0, format(row.fg)),
    }
    if wrap {
        job.wrap.max_width = at.right - at.text;
        job.wrap.break_anywhere = true;
    }
    let galley = painter.layout_job(job);

    // Clipped on the left at the stripe, so code scrolled sideways slides under
    // the gutter rather than over the numbers, and on the right where the
    // padding starts, so the end of a line keeps a margin from the frame.
    painter
        .with_clip_rect(painter.clip_rect().intersect(egui::Rect::from_min_max(
            pos2(at.stripe + STRIPE_W, top.y),
            pos2(at.right, rect.max.y),
        )))
        .galley(pos2(at.text - scrolled, top.y), galley, row.fg);
}

/// Where a `@@ … @@ name` header's name starts, if it has one.
fn section_at(line: &str) -> Option<usize> {
    let first = line.find("@@")?;
    let second = line[first + 2..].find("@@")? + first + 4;
    (second < line.len()).then_some(second)
}

/// What a row says: its sign, a space, and the line, with tabs set as four
/// spaces so that what is counted in [`width_of`] is what is drawn.
fn code(sign: char, text: &str) -> String {
    format!("{sign} {}", text.replace('\t', "    "))
}

/// How many characters wide [`code`] makes `text`.
fn width_of(text: &str) -> usize {
    2 + text
        .chars()
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum::<usize>()
}

/// The height of one row of code.
fn row_h() -> f32 {
    (text::FS_12 * text::LH_CODE).ceil()
}

/// How many rows a line `chars` wide takes when wrapped at `cols`.
fn rows_needed(chars: usize, cols: usize) -> usize {
    chars.div_ceil(cols.max(1)).max(1)
}

/// How many characters fit on a wrapped row of a diff `width` wide: the room
/// between the gutter and the right padding, in whole characters — the same
/// room [`paint`] wraps in, so the rows counted here are the rows drawn.
fn columns(width: f32, char_w: f32) -> usize {
    let at = Columns::of(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 0.0)));
    ((at.right - at.text) / char_w).floor().max(1.0) as usize
}

/// One character's width in the diff's font, which is monospaced.
fn char_w(ui: &egui::Ui, font: &egui::FontId) -> f32 {
    ui.painter()
        .layout_no_wrap("M".to_owned(), font.clone(), Color32::PLACEHOLDER)
        .size()
        .x
}

/// The rows of a diff, scrolled both ways or wrapped, calling `each` with the
/// on-screen rectangle of every row that is visible.
///
/// `widths` is each row's [`width_of`]. Scrolled, every row is one high and
/// the content is as wide as the longest; wrapped, it is as wide as the pane
/// and each row as tall as its line needs. Only the visible rows are painted
/// either way — a diff can be a hundred thousand lines.
fn rows(
    ui: &mut egui::Ui,
    id: &str,
    wrap: bool,
    widths: &[usize],
    mut each: impl FnMut(&mut egui::Ui, &egui::Painter, egui::Rect, f32, usize),
) {
    let font = style::mono(text::FS_12);
    let row_h = row_h();
    let char_w = char_w(ui, &font);

    if !wrap {
        let longest = widths.iter().copied().max().unwrap_or(0);
        let at = Columns::of(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(0.0, 0.0)));
        let wide = at.text + longest as f32 * char_w + PAD_X;

        egui::ScrollArea::both()
            .id_salt(id)
            .auto_shrink([false, false])
            .show_rows(ui, row_h, widths.len(), |ui, range| {
                let width = ui.available_width().max(320.0).max(wide);
                let view = ui.clip_rect();
                let (response, painter) =
                    ui.allocate_painter(vec2(width, row_h * range.len() as f32), Sense::hover());
                let top = response.rect.min;
                let scrolled = view.min.x - top.x;

                for (n, i) in range.enumerate() {
                    let y = top.y + row_h * n as f32;
                    let rect =
                        egui::Rect::from_min_max(pos2(view.min.x, y), pos2(view.max.x, y + row_h));
                    each(ui, &painter, rect, scrolled, i);
                }
            });
        return;
    }

    // Wrapped: the id differs, so each mode keeps its own scroll position
    // rather than one inheriting an offset that means something else in it.
    egui::ScrollArea::vertical()
        .id_salt((id, "wrapped"))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let width = ui.available_width().max(320.0);
            let cols = columns(width, char_w);
            // Where each row starts, in rows, and where the last one ends.
            let mut starts = Vec::with_capacity(widths.len() + 1);
            let mut at = 0;
            for &chars in widths {
                starts.push(at);
                at += rows_needed(chars, cols);
            }
            starts.push(at);

            let (response, painter) =
                ui.allocate_painter(vec2(width, row_h * at as f32), Sense::hover());
            let origin = response.rect.min;

            // `viewport` is in the content's own coordinates.
            let first = starts
                .partition_point(|&start| (start as f32 + 1.0) * row_h <= viewport.min.y)
                .saturating_sub(1);
            for i in first..widths.len() {
                let y = starts[i] as f32 * row_h;
                if y > viewport.max.y {
                    break;
                }
                let rect = egui::Rect::from_min_size(
                    pos2(origin.x, origin.y + y),
                    vec2(width, (starts[i + 1] - starts[i]) as f32 * row_h),
                );
                each(ui, &painter, rect, 0.0, i);
            }
        });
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
pub fn view(ui: &mut egui::Ui, p: &Palette, id: &str, diff: &FileDiff, wrap: bool) {
    if diff.binary {
        note(ui, p, "Binary file.");
        return;
    }
    if diff.lines.is_empty() {
        note(ui, p, "No textual changes.");
        return;
    }

    let font = style::mono(text::FS_12);
    let widths: Vec<usize> = diff.lines.iter().map(|l| width_of(l.text())).collect();

    rows(ui, id, wrap, &widths, |_, painter, rect, scrolled, i| {
        let line = &diff.lines[i];
        let sign = match line {
            DiffLine::Added { .. } => '+',
            DiffLine::Removed { .. } => '-',
            DiffLine::Hunk(_) => '@',
            DiffLine::Context { .. } => ' ',
        };
        let (fill, stripe, fg) = Row::tones(p, sign);
        paint(
            painter,
            p,
            rect,
            scrolled,
            wrap,
            &Row {
                old: line.old_line(),
                new: line.new_line(),
                // The header is its own text; it has no sign column.
                sign: if sign == '@' { ' ' } else { sign },
                text: line.text(),
                fill,
                stripe,
                fg,
                header: sign == '@',
            },
            &font,
        );
    });
}

/// The toggle between scrolling long lines sideways and wrapping them, for a
/// diff panel's header. Returns whether it was clicked.
pub fn wrap_toggle(ui: &mut egui::Ui, p: &Palette, wrap: bool) -> bool {
    widgets::button(
        ui,
        p,
        if wrap {
            widgets::Variant::Secondary
        } else {
            widgets::Variant::Ghost
        },
        widgets::Size::Small,
        None,
        "Wrap",
        true,
    )
    .on_hover_text(if wrap {
        "Long lines wrap. Click to scroll them sideways instead."
    } else {
        "Long lines scroll sideways. Click to wrap them instead."
    })
    .clicked()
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

    /// A wrapped line takes as many rows as its characters need, and never
    /// none — an empty line is still a row.
    #[test]
    fn a_wrapped_line_takes_the_rows_its_length_needs() {
        use super::{rows_needed, width_of};

        assert_eq!(rows_needed(width_of(""), 80), 1);
        assert_eq!(rows_needed(80, 80), 1);
        assert_eq!(rows_needed(81, 80), 2);
        assert_eq!(
            rows_needed(10, 0),
            10,
            "a pane too narrow for one still draws"
        );
        assert_eq!(
            width_of("\tx"),
            2 + 4 + 1,
            "a tab is counted as it is drawn"
        );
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
#[allow(clippy::too_many_arguments)]
pub fn patch_view(
    ui: &mut egui::Ui,
    p: &Palette,
    id: &str,
    patch: &Patch,
    verb: &str,
    picked: &Picked,
    busy: bool,
    wrap: bool,
) -> Option<Clicked> {
    if patch.binary {
        note(ui, p, "Binary file.");
        return None;
    }

    // Flattened once per frame: a hunk header followed by its lines, which is
    // the order they are painted in and the order the rows are indexed in.
    let flat: Vec<(usize, Option<usize>)> = patch
        .hunks
        .iter()
        .enumerate()
        .flat_map(|(h, hunk)| {
            std::iter::once((h, None)).chain((0..hunk.lines.len()).map(move |l| (h, Some(l))))
        })
        .collect();
    let header = |h: usize| {
        let hunk = &patch.hunks[h];
        format!(
            "@@ -{} +{} @@{}",
            hunk.old_start, hunk.new_start, hunk.section
        )
    };
    let widths: Vec<usize> = flat
        .iter()
        .map(|&(h, line)| match line {
            None => width_of(&header(h)),
            Some(l) => width_of(&patch.hunks[h].lines[l].text),
        })
        .collect();

    let font = style::mono(text::FS_12);
    let row_h = row_h();
    let mut clicked = None;

    rows(ui, id, wrap, &widths, |ui, painter, rect, scrolled, i| {
        let (h, line) = flat[i];
        let hunk = &patch.hunks[h];
        let y = rect.min.y;

        let Some(line) = line else {
            let (fill, stripe, fg) = Row::tones(p, '@');
            paint(
                painter,
                p,
                rect,
                scrolled,
                wrap,
                &Row {
                    old: None,
                    new: None,
                    sign: ' ',
                    text: &header(h),
                    fill,
                    stripe,
                    fg,
                    header: true,
                },
                &font,
            );

            // Placed over the painted row rather than laid out beside it: the
            // rows are painted in one pass to keep scrolling a long diff cheap,
            // and a widget still needs a rectangle. Held at the right of what is
            // on screen, so it does not scroll away with the code.
            let at = egui::Rect::from_min_size(
                pos2(Columns::of(rect).right - BUTTON_W, y),
                vec2(BUTTON_W, row_h),
            );
            // Once lines are being picked out, a whole-hunk button beside them
            // would be ambiguous about which it acts on.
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
            return;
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
            painter,
            p,
            rect,
            scrolled,
            wrap,
            &Row {
                old: line.old,
                new: line.new,
                sign,
                text: &line.text,
                fill,
                stripe,
                fg,
                header: sign == '@',
            },
            &font,
        );

        // A hunk that cannot be divided is offered whole or not at all, so its
        // lines are not worth clicking.
        if !line.is_change() || !hunk.divisible() {
            return;
        }

        let hit = ui.interact(rect, egui::Id::new((id, h, at)), Sense::click());
        // On the first row of a wrapped line, beside its numbers.
        let tick = pos2(Columns::of(rect).tick, y + row_h / 2.0);
        if picked.has(h, at) {
            // A tick in the margin, left of the line numbers: the row is
            // already tinted by what it does to the file, so another fill would
            // say two things at once.
            painter.text(tick, egui::Align2::LEFT_CENTER, "✔", font.clone(), p.accent);
            painter.rect_stroke(
                rect,
                0,
                egui::Stroke::new(1.0, p.accent),
                egui::StrokeKind::Inside,
            );
        } else if hit.hovered() {
            painter.text(
                tick,
                egui::Align2::LEFT_CENTER,
                "✔",
                font.clone(),
                p.fg_muted,
            );
        }
        if hit.clicked() && !busy {
            clicked = Some(Clicked::Line { hunk: h, line: at });
        }
    });

    clicked
}
