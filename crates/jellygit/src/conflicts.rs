//! The Conflicts screen: what a stopped merge or rebase left, side by side.
//!
//! Like the Changes screen, this owns only what the user picked and returns an
//! [`Action`]; the worker does the git. It holds on to the parsed file rather
//! than re-reading it, so a choice can be changed after it has been written —
//! once a resolution reaches disk the markers are gone, and re-reading would
//! leave nothing to choose between.

use egui::{Align, Layout, RichText, Sense, vec2};
use jg_git::{Block, ConflictFile, InProgress, InlineLine, Origin, Status, Take};

use crate::commit::split_path;
use crate::diff;
use crate::icons::Icon;
use crate::style;
use crate::tokens::{Palette, radius, space, text};
use crate::widgets;

/// What the user asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Show this file, and read its markers.
    Select(String),
    /// Write the current choices for the selected file back to disk.
    Resolve {
        path: String,
        takes: Vec<Option<Take>>,
    },
    /// Take a whole side, for a file with no markers to choose between.
    TakeFile {
        path: String,
        take: Take,
    },
    /// Point a conflicted submodule at this commit.
    TakeSubmodule {
        path: String,
        commit: jg_git::ObjectId,
    },
    Abort,
    Resume,
    Refresh,
}

/// Width of the conflicted-file list, matching the design system's screen.
const PANEL_W: f32 = 300.0;
const ROW_H: f32 = 26.0;
/// Room kept clear for the scrollbar the hunk list grows when it is long.
const SCROLLBAR_W: f32 = 14.0;
/// Line-number column of the inline view, and the stripe marking a conflict.
const GUTTER_W: f32 = 46.0;
const STRIPE_W: f32 = 3.0;

/// Everything one hunk needs to draw itself, gathered so the call site reads
/// as a description rather than a row of positional arguments.
struct Hunk<'a> {
    p: &'a Palette,
    path: &'a str,
    n: usize,
    hunk: &'a jg_git::Hunk,
    /// Width of one side, measured once for the whole list so the columns line
    /// up down the page.
    half: f32,
    busy: bool,
}

/// How the selected file is laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileView {
    /// Each conflict on its own, both sides next to each other.
    #[default]
    SideBySide,
    /// The whole file in one column, conflicts highlighted in place.
    Inline,
}

/// The two views of the selected file, rebuilt only when something changes.
///
/// The inline view is the whole file: rebuilding it every frame would mean
/// cloning thousands of lines sixty times a second to show the same thing.
#[derive(Default)]
struct Rendered {
    blocks: Vec<Block>,
    inline: Vec<InlineLine>,
    /// The row each conflict starts at, for stepping between them.
    starts: Vec<usize>,
}

#[derive(Default)]
pub struct Conflicts {
    pub selected: Option<String>,
    /// The selected file's markers, once they arrive. `Some(None)` means it was
    /// read and has none — a binary file, or one side deleted it.
    pub file: Option<Option<ConflictFile>>,
    /// The selected conflict, where it is a submodule: it has no file, so no
    /// markers, and is answered by picking the commit it should point at.
    submodule: Option<jg_git::SubmoduleConflict>,
    /// One choice per hunk of the selected file.
    takes: Vec<Option<Take>>,
    layout: FileView,
    /// The two settings this screen reads, copied in at the top of every
    /// frame: `rebuild` and the file list both need them, and threading them
    /// down through each would be a parameter carried for its own sake.
    context: usize,
    opens: FileView,
    /// Which conflict the inline view is parked on.
    current: usize,
    /// A row to bring into view, acted on once.
    scroll_to: Option<usize>,
    rendered: Rendered,
    /// What is stopped, copied in each frame like `context`: it decides what
    /// git's "ours" and "theirs" are called.
    operation: Option<jg_git::Operation>,
}

impl Conflicts {
    /// Rebuild both views from the file and the choices made so far.
    fn rebuild(&mut self) {
        let Some(Some(file)) = &self.file else {
            self.rendered = Rendered::default();
            return;
        };

        let inline = file.inline(&self.takes);
        self.rendered = Rendered {
            blocks: file.blocks(self.context),
            starts: jg_git::conflict_starts(&inline),
            inline,
        };
    }

    /// Step to the conflict `by` places from the current one, and scroll to it.
    fn step(&mut self, by: isize) {
        let total = self.rendered.starts.len();
        if total == 0 {
            return;
        }
        let next = (self.current as isize + by).rem_euclid(total as isize) as usize;
        self.current = next;
        self.scroll_to = Some(self.rendered.starts[next]);
    }
    /// Take the parse for `path`, if it is still the one being shown.
    pub fn loaded(&mut self, path: &str, file: Option<ConflictFile>) {
        if self.selected.as_deref() != Some(path) {
            return;
        }
        self.submodule = None;
        self.takes = vec![None; file.as_ref().map_or(0, ConflictFile::hunk_count)];
        self.file = Some(file);
        self.current = 0;
        self.scroll_to = None;
        self.rebuild();
    }

    /// Forget a selection the working tree no longer has a conflict for.
    pub fn reconcile(&mut self, status: &Status) {
        let gone = self
            .selected
            .as_ref()
            .is_some_and(|path| !status.conflicts().any(|e| &e.path == path));
        if gone {
            self.selected = None;
            self.file = None;
            self.submodule = None;
            self.takes.clear();
            self.rebuild();
        }
    }

    /// Take a submodule conflict for `path`, if it is still the one shown.
    pub fn loaded_submodule(&mut self, path: &str, conflict: jg_git::SubmoduleConflict) {
        if self.selected.as_deref() != Some(path) {
            return;
        }
        self.takes.clear();
        self.file = Some(None);
        self.submodule = Some(conflict);
        self.rebuild();
    }

    /// How many of the selected file's hunks have an answer.
    fn answered(&self) -> usize {
        self.takes.iter().filter(|t| t.is_some()).count()
    }

    /// `context` is how many untouched lines to keep either side of a
    /// conflict, and `opens` which of the two views a newly selected file is
    /// shown in — both from the Settings screen.
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        status: Option<&Status>,
        state: Option<&InProgress>,
        busy: bool,
        context: usize,
        opens: FileView,
    ) -> Option<Action> {
        if self.context != context {
            self.context = context;
            self.rebuild();
        }
        self.opens = opens;
        self.operation = state.map(|s| s.operation);

        let Some(status) = status else {
            diff::spinner(ui, p, "reading the working tree…");
            return None;
        };

        let conflicted: Vec<String> = status.conflicts().map(|e| e.path.clone()).collect();
        let mut action = self.banner(ui, p, state, conflicted.len(), busy);

        if conflicted.is_empty() && state.is_none() {
            ui.add_space(space::SP_6);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("Nothing is conflicted.")
                        .font(style::ui(text::FS_13))
                        .color(p.fg_muted),
                );
            });
            return action;
        }

        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(PANEL_W, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(PANEL_W);
                if let Some(a) = self.file_list(ui, p, &conflicted) {
                    action = Some(a);
                }
            });

            ui.add_space(space::SP_4);
            let rest = vec2(ui.available_width(), height);
            ui.allocate_ui(rest, |ui| {
                if let Some(a) = self.hunks(ui, p, busy) {
                    action = Some(a);
                }
            });
        });

        action
    }

    /// What stopped, and the two ways out of it.
    fn banner(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        state: Option<&InProgress>,
        conflicted: usize,
        busy: bool,
    ) -> Option<Action> {
        let state = state?;
        let mut action = None;

        let rect = ui.available_rect_before_wrap();
        let height = 46.0;
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.min, vec2(rect.width(), height)),
            radius::MD,
            p.danger.gamma_multiply(0.12),
        );

        ui.allocate_ui(vec2(rect.width(), height), |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(space::SP_5);
                ui.vertical(|ui| {
                    ui.add_space(space::SP_2);
                    let headline = if conflicted == 0 {
                        format!(
                            "{} stopped — every conflict resolved",
                            state.operation.label()
                        )
                    } else if conflicted == 1 {
                        format!("{} stopped — 1 file conflicts", state.operation.label())
                    } else {
                        format!(
                            "{} stopped — {conflicted} files conflict",
                            state.operation.label()
                        )
                    };
                    ui.label(
                        RichText::new(headline)
                            .font(style::semibold(text::FS_13))
                            .color(p.fg_primary),
                    );

                    let mut detail = String::new();
                    if let Some(incoming) = &state.incoming {
                        detail.push_str(incoming);
                    }
                    if let Some((applied, total)) = state.progress {
                        if !detail.is_empty() {
                            detail.push_str(" — ");
                        }
                        detail.push_str(&format!("{applied} of {total}"));
                    }
                    if !detail.is_empty() {
                        ui.label(
                            RichText::new(detail)
                                .font(style::mono(text::FS_11))
                                .color(p.fg_secondary),
                        );
                    }
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(space::SP_5);
                    let can_resume = conflicted == 0 && !busy;
                    if widgets::button(
                        ui,
                        p,
                        widgets::Variant::Primary,
                        widgets::Size::Small,
                        Some(Icon::Check),
                        &format!("Continue {}", state.operation.label()),
                        can_resume,
                    )
                    .on_disabled_hover_text("Resolve every conflict first")
                    .clicked()
                    {
                        action = Some(Action::Resume);
                    }
                    if widgets::button(
                        ui,
                        p,
                        widgets::Variant::Secondary,
                        widgets::Size::Small,
                        Some(Icon::X),
                        &format!("Abort {}", state.operation.label()),
                        !busy,
                    )
                    .on_hover_text("Put the repository back as it was")
                    .clicked()
                    {
                        action = Some(Action::Abort);
                    }
                });
            });
        });

        ui.add_space(space::SP_3);
        action
    }

    fn file_list(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        conflicted: &[String],
    ) -> Option<Action> {
        let mut action = None;
        let mut from_header = None;

        widgets::panel(
            ui,
            p,
            widgets::Title::Label(&format!("Conflicted files · {}", conflicted.len())),
            |ui| {
                if widgets::icon_button(ui, p, Icon::Refresh, false)
                    .on_hover_text("Read the working tree again")
                    .clicked()
                {
                    from_header = Some(Action::Refresh);
                }
            },
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("conflicted-files")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for path in conflicted {
                            let width = ui.available_width();
                            let (rect, response) =
                                ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
                            let painter = ui.painter_at(rect);

                            let selected = self.selected.as_deref() == Some(path.as_str());
                            if selected {
                                painter.rect_filled(rect, radius::XS, p.bg_selected);
                            } else if response.hovered() {
                                painter.rect_filled(rect, radius::XS, p.bg_hover);
                            }

                            let mut x = rect.min.x + space::SP_4;
                            painter.text(
                                egui::pos2(x, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                'U',
                                style::mono_bold(text::FS_12),
                                p.danger,
                            );
                            x += 12.0 + space::SP_3;

                            let (dir, name) = split_path(path);
                            let font = style::mono(text::FS_12);
                            let dir_galley =
                                painter.layout_no_wrap(dir.to_owned(), font.clone(), p.fg_muted);
                            let clip = painter.with_clip_rect(egui::Rect::from_min_max(
                                egui::pos2(x, rect.min.y),
                                egui::pos2(rect.max.x - space::SP_3, rect.max.y),
                            ));
                            let y = rect.center().y - dir_galley.size().y / 2.0;
                            let width = dir_galley.size().x;
                            clip.galley(egui::pos2(x, y), dir_galley, p.fg_muted);
                            clip.text(
                                egui::pos2(x + width, y),
                                egui::Align2::LEFT_TOP,
                                name,
                                font,
                                p.fg_primary,
                            );

                            if response.on_hover_text(path).clicked() && !selected {
                                self.selected = Some(path.clone());
                                self.file = None;
                                self.submodule = None;
                                self.takes.clear();
                                // Each file starts in the view the settings name.
                                // Switching is per file, not a mode to be left in.
                                self.layout = self.opens;
                                action = Some(Action::Select(path.clone()));
                            }
                        }
                    });
            },
        );

        from_header.or(action)
    }

    fn hunks(&mut self, ui: &mut egui::Ui, p: &Palette, busy: bool) -> Option<Action> {
        let Some(path) = self.selected.clone() else {
            return widgets::panel(
                ui,
                p,
                widgets::Title::Label("Conflict"),
                |_| {},
                |ui| {
                    diff::note(ui, p, "Pick a file to resolve it.");
                    None
                },
            );
        };
        let Some(loaded) = &self.file else {
            return widgets::panel(
                ui,
                p,
                widgets::Title::Path(&path),
                |_| {},
                |ui| {
                    diff::spinner(ui, p, "reading the conflict…");
                    None
                },
            );
        };
        let Some(file) = loaded else {
            if let Some(conflict) = self.submodule.clone() {
                return Self::submodule_panel(ui, p, &path, &conflict, self.operation, busy);
            }
            return self.whole_file(ui, p, &path, busy);
        };

        let mut action = None;
        let hunks: Vec<jg_git::Hunk> = file.hunks().cloned().collect();
        let total = hunks.len();
        let answered = self.answered();

        // Chosen in the header and acted on after it: the header closure and
        // the body closure are held at the same time, so only one of them may
        // reach for `self`.
        let mut take_all = None;
        let mut switch_to = None;
        let showing = self.layout;

        widgets::panel(
            ui,
            p,
            widgets::Title::Path(&path),
            |ui| {
                for (label, take) in [
                    ("Take all theirs", Take::Theirs),
                    ("Take all ours", Take::Ours),
                ] {
                    if widgets::button(
                        ui,
                        p,
                        widgets::Variant::Secondary,
                        widgets::Size::Small,
                        None,
                        label,
                        !busy,
                    )
                    .clicked()
                    {
                        take_all = Some(take);
                    }
                }

                ui.add_space(space::SP_4);
                let mut layout = showing;
                if widgets::segmented(
                    ui,
                    p,
                    &mut layout,
                    &[
                        (FileView::SideBySide, "Side by side"),
                        (FileView::Inline, "Inline"),
                    ],
                ) {
                    switch_to = Some(layout);
                }

                ui.add_space(space::SP_4);
                ui.label(
                    RichText::new(format!("{answered} / {total} hunks"))
                        .font(style::mono(text::FS_11))
                        .color(if answered == total {
                            p.success
                        } else {
                            p.fg_muted
                        }),
                );
            },
            |ui| {
                if self.layout == FileView::Inline
                    && let Some(a) = self.navigator(ui, p, &path, busy)
                {
                    action = Some(a);
                }

                match self.layout {
                    FileView::SideBySide => {
                        if let Some(a) = self.side_by_side(ui, p, &path, &hunks, busy) {
                            action = Some(a);
                        }
                    }
                    FileView::Inline => self.inline(ui, p),
                }
            },
        );

        if let Some(layout) = switch_to {
            self.layout = layout;
            // Arriving in the inline view should land on a conflict, not at
            // the top of a file that may have hundreds of lines before the
            // first one.
            if layout == FileView::Inline {
                self.scroll_to = self.rendered.starts.get(self.current).copied();
            }
        }
        if let Some(take) = take_all {
            self.takes = vec![Some(take); total];
            self.rebuild();
            action = Some(Action::Resolve {
                path: path.clone(),
                takes: self.takes.clone(),
            });
        }

        action
    }

    /// Conflict-by-conflict, both sides next to each other, with the untouched
    /// lines around each one for context.
    fn side_by_side(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        path: &str,
        hunks: &[jg_git::Hunk],
        busy: bool,
    ) -> Option<Action> {
        let mut action = None;

        // Measured once, here, and handed to every hunk: asking each one for
        // its own available width let the answer drift a few pixels down the
        // page, so the columns neither lined up nor fitted.
        let usable = ui.available_width() - space::SP_3 - SCROLLBAR_W;
        let half = (usable / 2.0).max(120.0);
        let blocks = std::mem::take(&mut self.rendered.blocks);

        egui::ScrollArea::vertical()
            .id_salt("conflict-hunks")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for block in &blocks {
                    match block {
                        Block::Context(lines) => context_lines(ui, p, lines),
                        Block::Elision(n) => elision(ui, p, *n),
                        Block::Conflict(n) => {
                            let Some(hunk) = hunks.get(*n) else { continue };
                            let at = Hunk {
                                p,
                                path,
                                n: *n,
                                hunk,
                                half,
                                busy,
                            };
                            if let Some(a) = self.hunk(ui, at) {
                                action = Some(a);
                            }
                        }
                    }
                }
            });

        self.rendered.blocks = blocks;
        action
    }

    /// Stepping between conflicts, and acting on the one currently in view.
    fn navigator(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        path: &str,
        busy: bool,
    ) -> Option<Action> {
        let mut action = None;
        let total = self.rendered.starts.len();

        ui.horizontal(|ui| {
            let enabled = total > 1;
            if ui
                .add_enabled(
                    enabled,
                    egui::Button::new(RichText::new("↑").font(style::mono(text::FS_12))),
                )
                .on_hover_text("Previous conflict")
                .clicked()
            {
                self.step(-1);
            }
            if ui
                .add_enabled(
                    enabled,
                    egui::Button::new(RichText::new("↓").font(style::mono(text::FS_12))),
                )
                .on_hover_text("Next conflict")
                .clicked()
            {
                self.step(1);
            }

            ui.label(
                RichText::new(if total == 0 {
                    "no conflicts left".to_owned()
                } else {
                    format!("conflict {} of {total}", self.current + 1)
                })
                .font(style::ui(text::FS_11))
                .color(p.fg_muted),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (label, take) in [
                    ("Take both", Take::Both),
                    ("Take theirs", Take::Theirs),
                    ("Take ours", Take::Ours),
                ] {
                    if widgets::button(
                        ui,
                        p,
                        widgets::Variant::Secondary,
                        widgets::Size::Small,
                        None,
                        label,
                        !busy && total > 0,
                    )
                    .clicked()
                    {
                        action = Some(self.take(path, self.current, take));
                    }
                }
            });
        });

        action
    }

    /// The whole file in one column, with each conflict tinted in place.
    fn inline(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let font = style::mono(text::FS_12);
        let row_h = (text::FS_12 * text::LH_CODE).ceil();
        let lines = std::mem::take(&mut self.rendered.inline);

        let mut area = egui::ScrollArea::vertical()
            .id_salt("conflict-inline")
            .auto_shrink([false, false]);
        if let Some(row) = self.scroll_to.take() {
            // A couple of rows above it, so the conflict does not sit jammed
            // against the top edge with no lead-in.
            let above = row.saturating_sub(2);
            area = area.vertical_scroll_offset(above as f32 * row_h);
        }

        let mut picked = None;
        area.show_rows(ui, row_h, lines.len(), |ui, range| {
            let width = ui.available_width().max(320.0);
            let (rect, response) =
                ui.allocate_exact_size(vec2(width, row_h * range.len() as f32), Sense::click());
            let painter = ui.painter_at(rect);
            let clicked = response
                .interact_pointer_pos()
                .filter(|_| response.clicked());

            for (n, line) in lines[range.clone()].iter().enumerate() {
                let y = rect.min.y + row_h * n as f32;
                let row = egui::Rect::from_min_size(egui::pos2(rect.min.x, y), vec2(width, row_h));

                let (fill, fg) = match line.origin {
                    Origin::Context => (None, p.diff_ctx_fg),
                    Origin::Ours => (Some(p.diff_add_bg), p.diff_add_fg),
                    Origin::Theirs => (Some(p.diff_del_bg), p.diff_del_fg),
                    Origin::Base => (Some(p.bg_sunken), p.fg_muted),
                };
                if let Some(fill) = fill {
                    painter.rect_filled(row, 0, fill);
                }

                // A stripe marks the conflict the navigator is parked on, and
                // a resolved conflict is marked as settled rather than tinted
                // as though it still needed an answer.
                if let Some(index) = line.conflict {
                    let tone = if line.resolved {
                        p.success
                    } else if index == self.current {
                        p.accent
                    } else {
                        p.danger
                    };
                    painter.rect_filled(
                        egui::Rect::from_min_size(row.min, vec2(STRIPE_W, row_h)),
                        0,
                        tone,
                    );
                    if clicked.is_some_and(|at| row.contains(at)) {
                        picked = Some(index);
                    }
                }

                painter.text(
                    egui::pos2(rect.min.x + GUTTER_W, y + row_h / 2.0),
                    egui::Align2::RIGHT_CENTER,
                    range.start + n + 1,
                    font.clone(),
                    p.fg_muted,
                );
                painter.with_clip_rect(row).text(
                    egui::pos2(rect.min.x + GUTTER_W + space::SP_4, y + row_h / 2.0),
                    egui::Align2::LEFT_CENTER,
                    line.text.trim_end_matches('\r'),
                    font.clone(),
                    fg,
                );
            }
        });

        self.rendered.inline = lines;
        if let Some(index) = picked {
            self.current = index;
        }
    }

    fn hunk(&mut self, ui: &mut egui::Ui, at: Hunk<'_>) -> Option<Action> {
        let Hunk {
            p,
            path,
            n,
            hunk,
            half,
            busy,
        } = at;
        let mut action = None;
        let taken = self.takes.get(n).copied().flatten();
        let full = half * 2.0 + space::SP_3;

        ui.add_space(space::SP_4);
        ui.allocate_ui(vec2(full, 0.0), |ui| {
            ui.set_width(full);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Hunk {}", n + 1))
                        .font(style::mono(text::FS_11))
                        .color(p.fg_muted),
                );
                if let Some(take) = taken {
                    ui.label(
                        RichText::new(match take {
                            Take::Ours => "took ours",
                            Take::Theirs => "took theirs",
                            Take::Both => "took both",
                        })
                        .font(style::medium(text::FS_11))
                        .color(p.success),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !busy,
                            egui::Button::new(
                                RichText::new("Take both").font(style::ui(text::FS_11)),
                            )
                            .frame(false),
                        )
                        .clicked()
                    {
                        action = Some(self.take(path, n, Take::Both));
                    }
                });
            });

            // One gap, between the two panels — not one after each, which is what
            // pushed the right-hand side off the edge and cut its button in half.
            ui.horizontal_top(|ui| {
                // `column`, emphatically not `n`: shadowing the hunk index here
                // sent every "Take theirs" to hunk 1 regardless of which hunk
                // was clicked, and the file stayed conflicted with the screen
                // insisting it was answered.
                for (column, (take, label, lines, tone, fill)) in [
                    (
                        Take::Ours,
                        &hunk.ours_label,
                        &hunk.ours,
                        p.success,
                        p.diff_add_bg,
                    ),
                    (
                        Take::Theirs,
                        &hunk.theirs_label,
                        &hunk.theirs,
                        p.danger,
                        p.diff_del_bg,
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    if column > 0 {
                        ui.add_space(space::SP_3);
                    }
                    ui.allocate_ui_with_layout(
                        vec2(half, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(half);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(label)
                                        .font(style::mono(text::FS_11))
                                        .color(tone),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let name = if take == Take::Ours {
                                        "Take ours"
                                    } else {
                                        "Take theirs"
                                    };
                                    if ui
                                        .add_enabled(
                                            !busy,
                                            egui::Button::new(
                                                RichText::new(name).font(style::ui(text::FS_11)),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        action = Some(self.take(path, n, take));
                                    }
                                });
                            });

                            let font = style::mono(text::FS_12);
                            let row_h = (text::FS_12 * text::LH_CODE).ceil();
                            let height = row_h * lines.len().max(1) as f32 + space::SP_3;
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(half, height), Sense::hover());
                            let painter = ui.painter_at(rect);

                            // Chosen sides keep their tint; the one not taken fades,
                            // so a resolved hunk reads at a glance.
                            let dimmed = taken.is_some_and(|t| t != take && t != Take::Both);
                            painter.rect_filled(
                                rect,
                                radius::SM,
                                if dimmed { p.bg_sunken } else { fill },
                            );
                            if taken == Some(take) || taken == Some(Take::Both) {
                                painter.rect_stroke(
                                    rect,
                                    radius::SM,
                                    egui::Stroke::new(1.0, tone),
                                    egui::StrokeKind::Inside,
                                );
                            }

                            for (i, line) in lines.iter().enumerate() {
                                painter.with_clip_rect(rect).text(
                                    egui::pos2(
                                        rect.min.x + space::SP_3,
                                        rect.min.y + space::SP_2 + row_h * i as f32,
                                    ),
                                    egui::Align2::LEFT_TOP,
                                    line.trim_end_matches('\r'),
                                    font.clone(),
                                    if dimmed { p.fg_muted } else { p.fg_primary },
                                );
                            }
                        },
                    );
                }
            });
        });

        action
    }

    /// Record a choice and write the file back with it.
    fn take(&mut self, path: &str, n: usize, take: Take) -> Action {
        // The answers are sized to the file by `loaded`. Growing them to fit an
        // index from somewhere else would leave a slot no hunk can ever fill,
        // and an answer set longer than the file reads downstream as "still
        // unresolved" — the file stays conflicted with nothing on screen
        // admitting it. Refusing keeps the two in step.
        if n >= self.takes.len() {
            return Action::Refresh;
        }
        // Clicking the side already taken puts the hunk back to conflicted,
        // which is the only way to undo a choice once it has reached disk.
        self.takes[n] = if self.takes[n] == Some(take) {
            None
        } else {
            Some(take)
        };
        self.current = n;
        self.rebuild();

        Action::Resolve {
            path: path.to_owned(),
            takes: self.takes.clone(),
        }
    }

    /// A submodule both sides moved, answered by picking the commit it should
    /// point at — either side's, or whatever is checked out inside it now,
    /// for someone who went in and settled it there.
    fn submodule_panel(
        ui: &mut egui::Ui,
        p: &Palette,
        path: &str,
        conflict: &jg_git::SubmoduleConflict,
        operation: Option<jg_git::Operation>,
        busy: bool,
    ) -> Option<Action> {
        // git's "ours" and "theirs" are its index stages, which a rebase turns
        // round: stage 2 is where the branch is being replayed *onto*, and
        // stage 3 the commit of yours being replayed.
        let (ours, theirs) = match operation {
            Some(jg_git::Operation::Rebase) => (
                "Upstream (being rebased onto)",
                "Your commit (being replayed)",
            ),
            Some(jg_git::Operation::Merge) => ("This branch", "Being merged in"),
            _ => ("This branch", "Being applied"),
        };
        let short = |id: &Option<jg_git::ObjectId>| match id {
            Some(id) => id.to_string()[..7].to_owned(),
            None => "deleted".to_owned(),
        };

        let mut action = None;
        widgets::panel(
            ui,
            p,
            widgets::Title::Path(path),
            |ui| {
                ui.label(
                    RichText::new("submodule")
                        .font(style::ui(text::FS_11))
                        .color(p.fg_muted),
                );
            },
            |ui| {
                widgets::padded(ui, |ui| {
                    ui.label(
                        RichText::new(
                            "Both sides moved this submodule to different commits. Pick the \
                             one it should point at.",
                        )
                        .font(style::ui(text::FS_12))
                        .color(p.fg_secondary),
                    );
                    ui.add_space(space::SP_4);

                    let mut row = |ui: &mut egui::Ui,
                                   label: &str,
                                   id: Option<jg_git::ObjectId>,
                                   note: &str| {
                        ui.horizontal(|ui| {
                            let taken = widgets::button(
                                ui,
                                p,
                                widgets::Variant::Secondary,
                                widgets::Size::Small,
                                None,
                                "Take",
                                !busy && id.is_some(),
                            )
                            .clicked();
                            ui.label(
                                RichText::new(short(&id))
                                    .font(style::mono(text::FS_12))
                                    .color(p.fg_primary),
                            );
                            ui.label(
                                RichText::new(label)
                                    .font(style::ui(text::FS_12))
                                    .color(p.fg_secondary),
                            );
                            if !note.is_empty() {
                                ui.label(
                                    RichText::new(note)
                                        .font(style::ui(text::FS_11))
                                        .color(p.fg_muted),
                                );
                            }
                            if taken && let Some(commit) = id {
                                action = Some(Action::TakeSubmodule {
                                    path: path.to_owned(),
                                    commit,
                                });
                            }
                        });
                        ui.add_space(space::SP_2);
                    };

                    row(ui, ours, conflict.ours, "");
                    row(ui, theirs, conflict.theirs, "");
                    // Worth its own row only when it is neither of the two.
                    if conflict.checked_out.is_some()
                        && conflict.checked_out != conflict.ours
                        && conflict.checked_out != conflict.theirs
                    {
                        row(ui, "Checked out inside it now", conflict.checked_out, "");
                    }

                    ui.add_space(space::SP_3);
                    let base = match conflict.base {
                        Some(base) => format!("Both started from {}.", &base.to_string()[..7]),
                        None => "Each side added it on its own.".to_owned(),
                    };
                    ui.label(
                        RichText::new(format!(
                            "{base} Taking one checks it out inside the submodule too, where \
                             it has been fetched."
                        ))
                        .font(style::ui(text::FS_11))
                        .color(p.fg_muted),
                    );
                });
            },
        );
        action
    }

    /// A conflict with no markers to choose between: binary, or one side
    /// deleted the file.
    fn whole_file(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        path: &str,
        busy: bool,
    ) -> Option<Action> {
        let mut action = None;
        widgets::panel(
            ui,
            p,
            widgets::Title::Path(path),
            |_| {},
            |ui| {
                widgets::padded(ui, |ui| {
                    ui.label(
                        RichText::new(
                            "No conflict markers to choose between — this is a binary file, or \
                             one side removed it. Take a whole side.",
                        )
                        .font(style::ui(text::FS_12))
                        .color(p.fg_muted),
                    );
                    ui.add_space(space::SP_4);
                    ui.horizontal(|ui| {
                        for (label, take) in
                            [("Take ours", Take::Ours), ("Take theirs", Take::Theirs)]
                        {
                            if widgets::button(
                                ui,
                                p,
                                widgets::Variant::Secondary,
                                widgets::Size::Small,
                                None,
                                label,
                                !busy,
                            )
                            .clicked()
                            {
                                action = Some(Action::TakeFile {
                                    path: path.to_owned(),
                                    take,
                                });
                            }
                        }
                    });
                });
            },
        );
        action
    }
}

/// Untouched lines around a conflict, dimmed so the conflict stays the thing
/// the eye lands on.
fn context_lines(ui: &mut egui::Ui, p: &Palette, lines: &[String]) {
    let font = style::mono(text::FS_12);
    let row_h = (text::FS_12 * text::LH_CODE).ceil();
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, row_h * lines.len() as f32), Sense::hover());
    let painter = ui.painter_at(rect);

    for (n, line) in lines.iter().enumerate() {
        painter.text(
            egui::pos2(rect.min.x + space::SP_4, rect.min.y + row_h * n as f32),
            egui::Align2::LEFT_TOP,
            line.trim_end_matches('\r'),
            font.clone(),
            p.diff_ctx_fg,
        );
    }
}

/// A stretch of untouched code that was skipped over.
fn elision(ui: &mut egui::Ui, p: &Palette, lines: usize) {
    ui.add_space(space::SP_2);
    ui.horizontal(|ui| {
        ui.add_space(space::SP_4);
        ui.label(
            RichText::new(format!("··· {lines} unchanged lines"))
                .font(style::mono(text::FS_11))
                .color(p.fg_muted),
        );
    });
    ui.add_space(space::SP_2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use jg_git::{FileStatus, StatusEntry};

    fn conflicted(path: &str) -> StatusEntry {
        StatusEntry {
            path: path.into(),
            index: FileStatus::Modified,
            worktree: FileStatus::Modified,
            from: None,
            conflicted: true,
            index_lines: None,
            worktree_lines: None,
            submodule: None,
        }
    }

    fn parse(text: &str) -> ConflictFile {
        jg_git::parse_conflicts(text).expect("markers")
    }

    const TWO_HUNKS: &str = "\
<<<<<<< HEAD
one
=======
two
>>>>>>> other
between
<<<<<<< HEAD
three
=======
four
>>>>>>> other
";

    /// Answering a hunk the file does not have used to grow the answers past
    /// the number of hunks, which reads downstream as "something is still
    /// unanswered": the file then stays conflicted with nothing on screen to
    /// say why. Refusing is loud by comparison.
    #[test]
    fn an_answer_for_a_hunk_the_file_does_not_have_is_refused() {
        let mut c = Conflicts {
            selected: Some("a.rs".into()),
            ..Default::default()
        };
        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        c.take("a.rs", 2, Take::Theirs);

        assert_eq!(c.takes, vec![None, None]);
        assert_eq!(c.answered(), 0);
    }

    #[test]
    fn every_hunk_can_be_answered_with_either_side() {
        let mut c = Conflicts {
            selected: Some("a.rs".into()),
            ..Default::default()
        };
        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        c.take("a.rs", 0, Take::Theirs);
        c.take("a.rs", 1, Take::Ours);

        assert_eq!(c.takes, vec![Some(Take::Theirs), Some(Take::Ours)]);
    }

    #[test]
    fn loading_a_file_gives_it_one_slot_per_hunk() {
        let mut c = Conflicts {
            selected: Some("a.rs".into()),
            ..Default::default()
        };

        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        assert_eq!(c.takes.len(), 2);
        assert_eq!(c.answered(), 0);
    }

    /// A parse that arrives after the user has clicked to another file would
    /// otherwise be shown against the wrong one.
    #[test]
    fn a_parse_for_a_file_no_longer_shown_is_dropped() {
        let mut c = Conflicts {
            selected: Some("b.rs".into()),
            ..Default::default()
        };

        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        assert!(c.file.is_none());
        assert!(c.takes.is_empty());
    }

    #[test]
    fn taking_a_side_records_it_and_asks_for_the_write() {
        let mut c = Conflicts {
            selected: Some("a.rs".into()),
            ..Default::default()
        };
        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        let action = c.take("a.rs", 1, Take::Theirs);

        assert_eq!(c.takes, [None, Some(Take::Theirs)]);
        assert_eq!(
            action,
            Action::Resolve {
                path: "a.rs".into(),
                takes: vec![None, Some(Take::Theirs)]
            }
        );
    }

    /// Once a resolution is written the markers are gone from the file, so
    /// clicking the same side again is the only way back to a conflicted hunk.
    #[test]
    fn taking_the_same_side_twice_puts_the_hunk_back() {
        let mut c = Conflicts {
            selected: Some("a.rs".into()),
            ..Default::default()
        };
        c.loaded("a.rs", Some(parse(TWO_HUNKS)));

        c.take("a.rs", 0, Take::Ours);
        c.take("a.rs", 0, Take::Ours);

        assert_eq!(c.takes[0], None);
        assert_eq!(c.answered(), 0);
    }

    #[test]
    fn a_selection_that_is_no_longer_conflicted_is_dropped() {
        let mut c = Conflicts {
            selected: Some("a.rs".into()),
            file: Some(None),
            ..Default::default()
        };

        c.reconcile(&Status {
            entries: vec![conflicted("b.rs")],
        });

        assert_eq!(c.selected, None);
        assert!(c.file.is_none());
    }

    #[test]
    fn a_selection_that_is_still_conflicted_survives() {
        let mut c = Conflicts {
            selected: Some("a.rs".into()),
            ..Default::default()
        };

        c.reconcile(&Status {
            entries: vec![conflicted("a.rs")],
        });

        assert_eq!(c.selected.as_deref(), Some("a.rs"));
    }
}
