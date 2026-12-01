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
    /// The columns of it that are selected; see [`Selection::on`].
    selected: Option<(usize, usize)>,
    /// Room kept clear at the right for something placed over the row — a
    /// hunk header's button — which the text would otherwise run under.
    keep_clear: f32,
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
    let code_painter =
        painter.with_clip_rect(painter.clip_rect().intersect(egui::Rect::from_min_max(
            pos2(at.stripe + STRIPE_W, top.y),
            pos2(at.right - row.keep_clear, rect.max.y),
        )));

    // Behind the text, over the tint. Monospaced, so a column is a width; a
    // selected line break shows as half a character past the end.
    if let Some((start, end)) = row.selected {
        let char_w = char_w_of(painter, font);
        let width = width_of(row.text);
        let fill = p.accent.gamma_multiply(0.35);
        // Unwrapped, a line is one row as long as it is.
        let cols = if wrap {
            columns_in(at.right - at.text, char_w)
        } else {
            width + 1
        };
        for k in 0..rows_needed(width + 1, cols) {
            let (lo, hi) = (k * cols, (k + 1) * cols);
            let (from, to) = (start.max(lo), end.min(hi));
            if from >= to {
                continue;
            }
            let x = |col: usize| at.text - scrolled + (col - lo) as f32 * char_w;
            let right = if to > width {
                x(width) + char_w / 2.0
            } else {
                x(to)
            };
            let y = top.y + k as f32 * row_h;
            code_painter.rect_filled(
                egui::Rect::from_min_max(pos2(x(from), y), pos2(right, y + row_h)),
                0,
                fill,
            );
        }
    }

    code_painter.galley(pos2(at.text - scrolled, top.y), galley, row.fg);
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
    columns_in(at.right - at.text, char_w)
}

/// How many whole characters fit in `room`.
fn columns_in(room: f32, char_w: f32) -> usize {
    (room / char_w).floor().max(1.0) as usize
}

/// One character's width in the diff's font, which is monospaced.
fn char_w(ui: &egui::Ui, font: &egui::FontId) -> f32 {
    char_w_of(ui.painter(), font)
}

fn char_w_of(painter: &egui::Painter, font: &egui::FontId) -> f32 {
    painter
        .layout_no_wrap("M".to_owned(), font.clone(), Color32::PLACEHOLDER)
        .size()
        .x
}

/// A place in a diff's text: a row, and a column of [`code`]'s rendering of
/// it — so the sign and its space are columns 0 and 1, and a tab is four.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Spot {
    row: usize,
    col: usize,
}

/// Where a drag across a diff started and where it has got to. Kept in egui's
/// memory rather than by the callers: the diff views are drawn from borrowed
/// data, and a selection is only about what is on screen.
#[derive(Clone, Copy, Debug)]
struct Selection {
    anchor: Spot,
    head: Spot,
    /// What the selection was made in, so another file shown in the same
    /// place does not come up with a selection that means nothing in it.
    of: u64,
}

impl Selection {
    /// The two ends in reading order.
    fn span(&self) -> (Spot, Spot) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The columns of row `row` that are selected, end exclusive, if any. An
    /// end past the row's `width` means its line break is selected too.
    fn on(&self, row: usize, width: usize) -> Option<(usize, usize)> {
        let (from, to) = self.span();
        if self.is_empty() || row < from.row || row > to.row {
            return None;
        }
        let start = if row == from.row { from.col } else { 2 };
        let end = if row == to.row { to.col } else { width + 1 };
        (start < end).then_some((start, end))
    }

    /// The selected text, as the lines say it: no signs, and tabs as tabs.
    fn text(&self, line: impl Fn(usize) -> String) -> String {
        let (from, to) = self.span();
        let mut out = String::new();
        for row in from.row..=to.row {
            let text = line(row);
            // The sign and its space are not part of the line.
            let start = if row == from.row {
                from.col.saturating_sub(2)
            } else {
                0
            };
            let end = if row == to.row {
                to.col.saturating_sub(2)
            } else {
                usize::MAX
            };
            let (start, end) = (byte_at(&text, start), byte_at(&text, end));
            out.push_str(&text[start..end.max(start)]);
            if row != to.row {
                out.push('\n');
            }
        }
        out
    }
}

/// The columns of [`code`]'s rendering of `text` that make up the word at
/// column `col`, end exclusive: a run of letters, digits and underscores, or
/// of white space; a mark of punctuation is a word of one.
fn word_at(text: &str, col: usize) -> (usize, usize) {
    // Each character's columns: a tab is four of them.
    let mut cells = Vec::new();
    let mut at = 2;
    for c in text.chars() {
        let w = if c == '\t' { 4 } else { 1 };
        cells.push((at, at + w, c));
        at += w;
    }
    let Some(last) = cells.len().checked_sub(1) else {
        return (2, 2);
    };
    let i = cells
        .iter()
        .position(|&(_, end, _)| col < end)
        .unwrap_or(last);
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            0
        } else if c.is_whitespace() {
            1
        } else {
            2
        }
    };
    let kind = class(cells[i].2);
    if kind == 2 {
        return (cells[i].0, cells[i].1);
    }
    let mut from = i;
    while from > 0 && class(cells[from - 1].2) == kind {
        from -= 1;
    }
    let mut to = i;
    while to < last && class(cells[to + 1].2) == kind {
        to += 1;
    }
    (cells[from].0, cells[to].1)
}

/// Where in `text` its `col`th column of [`code`]'s rendering falls, not
/// counting the sign: a column inside a tab takes the tab with it.
fn byte_at(text: &str, col: usize) -> usize {
    let mut at = 0;
    for (byte, c) in text.char_indices() {
        if at >= col {
            return byte;
        }
        at += if c == '\t' { 4 } else { 1 };
    }
    text.len()
}

/// What the menu on a diff asked for, done by [`rows`] the frame after.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    Copy,
    SelectAll,
}

/// One visible row, as [`rows`] hands it over to be painted.
struct At {
    /// The part of the row on screen.
    rect: egui::Rect,
    /// How far the code has been scrolled sideways.
    scrolled: f32,
    /// Which row it is.
    i: usize,
    /// The columns of it that are selected; see [`Selection::on`].
    selected: Option<(usize, usize)>,
    /// What the diff's selection is kept under, for [`copy_menu`].
    selection: egui::Id,
    /// Whether anything is selected at all.
    any: bool,
}

/// The menu that copies from a diff, for a row that takes clicks of its own:
/// the diff's menu is underneath it, out of reach.
fn copy_menu(response: &egui::Response, at: &At) {
    response.context_menu(|ui| menu_items(ui, at.selection, at.any));
}

fn menu_items(ui: &mut egui::Ui, selection: egui::Id, any: bool) {
    let mut asked = None;
    if ui.add_enabled(any, egui::Button::new("Copy")).clicked() {
        asked = Some(Asked::Copy);
    }
    if ui.button("Select all").clicked() {
        asked = Some(Asked::SelectAll);
    }
    if let Some(asked) = asked {
        ui.data_mut(|d| d.insert_temp(selection.with("asked"), Some(asked)));
        ui.ctx().request_repaint();
        ui.close();
    }
}

/// Which diff was last selected in, so Ctrl+C with two on screen copies from
/// the one that was being read.
fn last_selected() -> egui::Id {
    egui::Id::new("diff-last-selected")
}

/// Says which [`Spot`] a point on the rows is.
type SpotAt = Box<dyn Fn(egui::Pos2) -> Spot>;

/// The rows of a diff, scrolled both ways or wrapped, calling `each` with every
/// row that is visible.
///
/// `widths` is each row's [`width_of`], and `line` its text, which is what a
/// selection copies. Scrolled, every row is one high and the content is as
/// wide as the longest; wrapped, it is as wide as the pane and each row as tall
/// as its line needs. Only the visible rows are painted either way — a diff can
/// be a hundred thousand lines.
///
/// Dragging across the code selects it; Ctrl+C or the menu copies it.
fn rows(
    ui: &mut egui::Ui,
    id: &str,
    wrap: bool,
    widths: &[usize],
    line: impl Fn(usize) -> String,
    mut each: impl FnMut(&mut egui::Ui, &egui::Painter, &At),
) {
    let font = style::mono(text::FS_12);
    let row_h = row_h();
    let char_w = char_w(ui, &font);
    let selection_id = ui.make_persistent_id((id, "selection"));

    // Only hashed while there is a selection to check against it.
    let of = || {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        widths.hash(&mut h);
        h.finish()
    };
    let mut selection = ui
        .data(|d| d.get_temp::<Option<Selection>>(selection_id))
        .flatten()
        .filter(|s| s.of == of());
    let asked = ui
        .data_mut(|d| d.remove_temp::<Option<Asked>>(selection_id.with("asked")))
        .flatten();
    if asked == Some(Asked::SelectAll) && !widths.is_empty() {
        let last = widths.len() - 1;
        selection = Some(Selection {
            anchor: Spot { row: 0, col: 2 },
            head: Spot {
                row: last,
                col: widths[last],
            },
            of: of(),
        });
        ui.data_mut(|d| d.insert_temp(last_selected(), selection_id));
    }
    let any = selection.is_some_and(|s| !s.is_empty());

    let mut spot_at: Option<SpotAt> = None;
    let mut hit: Option<egui::Response> = None;

    // The drag that selects is sensed under the rows, so a row that takes a
    // click of its own — picking a line to stage — still gets it.
    let mut sense = |ui: &mut egui::Ui, rect: egui::Rect| {
        hit = Some(ui.interact(
            rect.intersect(ui.clip_rect()),
            selection_id.with("drag"),
            Sense::click_and_drag(),
        ));
    };

    // Past either end of the rows is the start of the first or the end of the
    // last, so a drag can run off the top or the bottom.
    let first_spot = Spot { row: 0, col: 2 };
    let last_spot = {
        let row = widths.len().saturating_sub(1);
        Spot {
            row,
            col: widths.get(row).copied().unwrap_or(2),
        }
    };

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
                sense(ui, response.rect);
                let top = response.rect.min;
                let scrolled = view.min.x - top.x;
                let text_x = Columns::of(view).text - scrolled;

                let first = range.start;
                let lens = widths.to_vec();
                spot_at = Some(Box::new(move |pos| {
                    let down = first as f32 + ((pos.y - top.y) / row_h).floor();
                    if down < 0.0 {
                        return first_spot;
                    }
                    let row = down as usize;
                    if row >= lens.len() {
                        return last_spot;
                    }
                    let col = ((pos.x - text_x) / char_w).round().max(0.0) as usize;
                    Spot {
                        row,
                        col: col.clamp(2, lens[row].max(2)),
                    }
                }));

                for (n, i) in range.enumerate() {
                    let y = top.y + row_h * n as f32;
                    let rect =
                        egui::Rect::from_min_max(pos2(view.min.x, y), pos2(view.max.x, y + row_h));
                    let at = At {
                        rect,
                        scrolled,
                        i,
                        selected: selection.and_then(|s| s.on(i, widths[i])),
                        selection: selection_id,
                        any,
                    };
                    each(ui, &painter, &at);
                }
            });
    } else {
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
                sense(ui, response.rect);
                let origin = response.rect.min;
                let text_x = Columns::of(response.rect).text;

                {
                    let starts = starts.clone();
                    let widths = widths.to_vec();
                    spot_at = Some(Box::new(move |pos| {
                        let down = ((pos.y - origin.y) / row_h).floor();
                        if down < 0.0 {
                            return first_spot;
                        }
                        let down = down as usize;
                        if down >= starts[widths.len()] {
                            return last_spot;
                        }
                        let row = starts.partition_point(|&start| start <= down) - 1;
                        let across = ((pos.x - text_x) / char_w).round().clamp(0.0, cols as f32);
                        // The code's own columns start after the sign and its
                        // space, which wrap along with it.
                        let col = (down - starts[row]) * cols + across as usize;
                        Spot {
                            row,
                            col: col.clamp(2, widths[row].max(2)),
                        }
                    }));
                }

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
                    let at = At {
                        rect,
                        scrolled: 0.0,
                        i,
                        selected: selection.and_then(|s| s.on(i, widths[i])),
                        selection: selection_id,
                        any,
                    };
                    each(ui, &painter, &at);
                }
            });
    }

    let (Some(hit), Some(spot_at)) = (hit, spot_at) else {
        return;
    };
    if hit.drag_started()
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
    {
        let at = spot_at(origin);
        selection = Some(Selection {
            anchor: at,
            head: at,
            of: of(),
        });
        ui.data_mut(|d| d.insert_temp(last_selected(), selection_id));
    }
    if hit.dragged()
        && let (Some(pos), Some(s)) = (hit.interact_pointer_pos(), selection.as_mut())
    {
        s.head = spot_at(pos);
    }
    // A click that was not a drag lets go of what was selected.
    if hit.clicked() {
        selection = None;
    }
    // A double click takes the word under the pointer and a triple the line,
    // as in an editor. Asked of the pointer rather than of `hit`, which a row
    // that takes clicks of its own sits on top of.
    let (double, triple) = ui.input(|i| {
        (
            i.pointer
                .button_double_clicked(egui::PointerButton::Primary),
            i.pointer
                .button_triple_clicked(egui::PointerButton::Primary),
        )
    });
    if (double || triple)
        && hit.contains_pointer()
        && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
    {
        // Half a character back, so the column is the character under the
        // pointer rather than the edge nearest it.
        let at = spot_at(pos - vec2(char_w / 2.0, 0.0));
        let text = line(at.row);
        let (from, to) = if triple {
            (2, width_of(&text))
        } else {
            word_at(&text, at.col)
        };
        selection = Some(Selection {
            anchor: Spot {
                row: at.row,
                col: from,
            },
            head: Spot {
                row: at.row,
                col: to,
            },
            of: of(),
        });
        ui.data_mut(|d| d.insert_temp(last_selected(), selection_id));
    }
    if hit.hovered() || hit.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    hit.context_menu(|ui| menu_items(ui, selection_id, any));

    // Ctrl+C copies from the diff last selected in, unless something that
    // takes typing — the commit message, a search — has the keyboard.
    let typing = ui.memory(|m| m.focused().is_some());
    let copy = asked == Some(Asked::Copy)
        || (!typing
            && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)))
            && ui.data(|d| d.get_temp(last_selected())) == Some(selection_id));
    if copy && let Some(s) = selection.filter(|s| !s.is_empty()) {
        ui.ctx().copy_text(s.text(&line));
    }
    if hit.hovered() && !typing && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A))
    {
        ui.data_mut(|d| d.insert_temp(selection_id.with("asked"), Some(Asked::SelectAll)));
        ui.ctx().request_repaint();
    }

    ui.data_mut(|d| d.insert_temp(selection_id, selection));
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

    let text = |i: usize| diff.lines[i].text().to_owned();
    rows(ui, id, wrap, &widths, text, |_, painter, at| {
        let (rect, scrolled, i) = (at.rect, at.scrolled, at.i);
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
                selected: at.selected,
                keep_clear: 0.0,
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
    use super::{Columns, PAD_X, Picked, Selection, Spot, byte_at, word_at};

    fn selection(anchor: (usize, usize), head: (usize, usize)) -> Selection {
        Selection {
            anchor: Spot {
                row: anchor.0,
                col: anchor.1,
            },
            head: Spot {
                row: head.0,
                col: head.1,
            },
            of: 0,
        }
    }

    const LINES: [&str; 3] = ["fn main() {", "\tlet x = 1;", "}"];

    fn line(i: usize) -> String {
        LINES[i].to_owned()
    }

    #[test]
    fn a_selection_copies_the_lines_without_their_signs() {
        // From the start of the first line's code to the end of the last.
        let s = selection((0, 2), (2, 3));
        assert_eq!(s.text(line), "fn main() {\n\tlet x = 1;\n}");
    }

    #[test]
    fn a_selection_dragged_backwards_copies_the_same() {
        let s = selection((2, 3), (0, 2));
        assert_eq!(s.text(line), "fn main() {\n\tlet x = 1;\n}");
    }

    #[test]
    fn part_of_a_line_is_that_part() {
        // `main`: columns 5 to 9, the sign and its space being 0 and 1.
        assert_eq!(selection((0, 5), (0, 9)).text(line), "main");
    }

    #[test]
    fn a_tab_is_four_columns_on_screen_and_one_in_the_copy() {
        // `let` sits after the tab, at column 2 + 4.
        assert_eq!(selection((1, 6), (1, 9)).text(line), "let");
        assert_eq!(selection((1, 2), (1, 9)).text(line), "\tlet");
        assert_eq!(byte_at("\tlet", 2), 1, "inside a tab takes the tab");
    }

    #[test]
    fn a_double_click_takes_the_word_it_lands_in() {
        // "fn main() {": `main` is columns 5 to 9.
        assert_eq!(word_at("fn main() {", 5), (5, 9));
        assert_eq!(word_at("fn main() {", 8), (5, 9));
        assert_eq!(
            word_at("x = some_name1;", 7),
            (6, 16),
            "underscores and digits too"
        );
    }

    #[test]
    fn punctuation_is_a_word_of_one_and_space_a_run() {
        assert_eq!(word_at("fn main() {", 9), (9, 10), "the `(`");
        assert_eq!(word_at("a   b", 4), (3, 6));
    }

    #[test]
    fn a_tab_counts_its_four_columns_and_past_the_end_is_the_last_word() {
        assert_eq!(word_at("\tlet", 7), (6, 9), "`let`, after a tab");
        assert_eq!(word_at("\tlet", 3), (2, 6), "the tab itself");
        assert_eq!(word_at("end", 40), (2, 5));
        assert_eq!(word_at("", 2), (2, 2));
    }

    #[test]
    fn a_line_in_the_middle_is_lit_from_its_code_to_past_its_end() {
        let s = selection((0, 5), (2, 3));
        assert_eq!(s.on(1, 13), Some((2, 14)));
        assert_eq!(s.on(0, 13), Some((5, 14)));
        assert_eq!(s.on(2, 3), Some((2, 3)));
        assert_eq!(
            selection((1, 4), (1, 4)).on(1, 13),
            None,
            "a click is no selection"
        );
    }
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

    let text = |i: usize| match flat[i] {
        (h, None) => header(h),
        (h, Some(l)) => patch.hunks[h].lines[l].text.clone(),
    };
    rows(ui, id, wrap, &widths, text, |ui, painter, row_at| {
        let (rect, scrolled, i) = (row_at.rect, row_at.scrolled, row_at.i);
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
                    selected: row_at.selected,
                    keep_clear: BUTTON_W + space::SP_3,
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
                selected: row_at.selected,
                keep_clear: 0.0,
            },
            &font,
        );

        // A hunk that cannot be divided is offered whole or not at all, so its
        // lines are not worth clicking.
        if !line.is_change() || !hunk.divisible() {
            return;
        }

        let hit = ui.interact(rect, egui::Id::new((id, h, at)), Sense::click());
        copy_menu(&hit, row_at);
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
