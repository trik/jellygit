//! Painting a unified diff.
//!
//! Shared by the commit detail, which shows what a commit changed, and the
//! Changes screen, which shows what the working tree has changed since — the
//! two are the same picture and should be the same code.

use egui::{Align, Layout, RichText, Sense, pos2, vec2};
use jg_git::{DiffLine, FileDiff};

use crate::style;
use crate::tokens::{Palette, space, text};

/// Diff gutter: an old and a new line-number column, then the stripe that marks
/// the change.
const NUMBER_W: f32 = 38.0;
const GUTTER_W: f32 = NUMBER_W * 2.0;
const STRIPE_W: f32 = 3.0;

/// A quiet line of prose where a diff would go.
///
/// Laid out top-down explicitly: these are called from inside horizontal
/// arrangements, where a bare label would flow sideways off the pane.
pub fn note(ui: &mut egui::Ui, p: &Palette, message: &str) {
    ui.with_layout(Layout::top_down(Align::Min), |ui| {
        ui.label(
            RichText::new(message)
                .font(style::ui(text::FS_12))
                .color(p.fg_muted),
        );
    });
}

pub fn spinner(ui: &mut egui::Ui, p: &Palette, message: &str) {
    ui.with_layout(Layout::top_down(Align::Min), |ui| {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                RichText::new(message)
                    .font(style::ui(text::FS_12))
                    .color(p.fg_muted),
            );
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

                // A jelly fill plus a saturated stripe in the gutter, so a
                // change is legible on the light theme where a tinted
                // background alone nearly disappears.
                let (fill, stripe, fg) = match line {
                    DiffLine::Added { .. } => {
                        (Some(p.diff_add_bg), Some(p.diff_add_gutter), p.diff_add_fg)
                    }
                    DiffLine::Removed { .. } => {
                        (Some(p.diff_del_bg), Some(p.diff_del_gutter), p.diff_del_fg)
                    }
                    DiffLine::Hunk(_) => (Some(p.bg_sunken), None, p.fg_muted),
                    DiffLine::Context { .. } => (None, None, p.diff_ctx_fg),
                };
                if let Some(fill) = fill {
                    painter.rect_filled(rect, 0, fill);
                }
                if let Some(stripe) = stripe {
                    painter.rect_filled(
                        egui::Rect::from_min_size(pos2(top.x + GUTTER_W, y), vec2(STRIPE_W, row_h)),
                        0,
                        stripe,
                    );
                }

                // Two line-number columns, old then new, ahead of the stripe.
                let number = |value: Option<u32>, x: f32| {
                    if let Some(value) = value {
                        painter.text(
                            pos2(top.x + x, y + row_h / 2.0),
                            egui::Align2::RIGHT_CENTER,
                            value,
                            font.clone(),
                            p.fg_muted,
                        );
                    }
                };
                number(line.old_line(), NUMBER_W);
                number(line.new_line(), GUTTER_W - space::SP_2);

                let sign = match line {
                    DiffLine::Added { .. } => "+",
                    DiffLine::Removed { .. } => "-",
                    _ => " ",
                };
                painter.text(
                    pos2(top.x + GUTTER_W + STRIPE_W + space::SP_3, y + row_h / 2.0),
                    egui::Align2::LEFT_CENTER,
                    format!("{sign} {}", line.text()),
                    font.clone(),
                    fg,
                );
            }
        });
}
