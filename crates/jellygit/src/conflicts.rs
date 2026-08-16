//! The Conflicts screen: what a stopped merge or rebase left, side by side.
//!
//! Like the Changes screen, this owns only what the user picked and returns an
//! [`Action`]; the worker does the git. It holds on to the parsed file rather
//! than re-reading it, so a choice can be changed after it has been written —
//! once a resolution reaches disk the markers are gone, and re-reading would
//! leave nothing to choose between.

use egui::{Align, Layout, RichText, Sense, vec2};
use jg_git::{ConflictFile, InProgress, Status, Take};

use crate::commit::split_path;
use crate::diff;
use crate::style;
use crate::tokens::{Palette, radius, space, text};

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
    Abort,
    Resume,
    Refresh,
}

/// Width of the conflicted-file list, matching the design system's screen.
const PANEL_W: f32 = 300.0;
const ROW_H: f32 = 26.0;
/// Room kept clear for the scrollbar the hunk list grows when it is long.
const SCROLLBAR_W: f32 = 14.0;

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

#[derive(Default)]
pub struct Conflicts {
    pub selected: Option<String>,
    /// The selected file's markers, once they arrive. `Some(None)` means it was
    /// read and has none — a binary file, or one side deleted it.
    pub file: Option<Option<ConflictFile>>,
    /// One choice per hunk of the selected file.
    takes: Vec<Option<Take>>,
}

impl Conflicts {
    /// Take the parse for `path`, if it is still the one being shown.
    pub fn loaded(&mut self, path: &str, file: Option<ConflictFile>) {
        if self.selected.as_deref() != Some(path) {
            return;
        }
        self.takes = vec![None; file.as_ref().map_or(0, ConflictFile::hunk_count)];
        self.file = Some(file);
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
            self.takes.clear();
        }
    }

    /// How many of the selected file's hunks have an answer.
    fn answered(&self) -> usize {
        self.takes.iter().filter(|t| t.is_some()).count()
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        status: Option<&Status>,
        state: Option<&InProgress>,
        busy: bool,
    ) -> Option<Action> {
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

            ui.separator();
            if let Some(a) = self.hunks(ui, p, busy) {
                action = Some(a);
            }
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
                    if ui
                        .add_enabled(
                            can_resume,
                            egui::Button::new(
                                RichText::new(format!("Continue {}", state.operation.label()))
                                    .font(style::medium(text::FS_12)),
                            )
                            .fill(p.accent),
                        )
                        .on_disabled_hover_text("Resolve every conflict first")
                        .clicked()
                    {
                        action = Some(Action::Resume);
                    }
                    if ui
                        .add_enabled(
                            !busy,
                            egui::Button::new(
                                RichText::new(format!("Abort {}", state.operation.label()))
                                    .font(style::ui(text::FS_12)),
                            ),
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

        ui.horizontal(|ui| {
            ui.add_space(space::SP_3);
            ui.label(
                RichText::new(format!("CONFLICTED · {}", conflicted.len()))
                    .font(style::semibold(text::FS_11))
                    .color(p.fg_muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(space::SP_3);
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Refresh")
                                .font(style::ui(text::FS_11))
                                .color(p.fg_secondary),
                        )
                        .frame(false),
                    )
                    .clicked()
                {
                    action = Some(Action::Refresh);
                }
            });
        });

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
                        self.takes.clear();
                        action = Some(Action::Select(path.clone()));
                    }
                }
            });

        action
    }

    fn hunks(&mut self, ui: &mut egui::Ui, p: &Palette, busy: bool) -> Option<Action> {
        let Some(path) = self.selected.clone() else {
            diff::note(ui, p, "Pick a file to resolve it.");
            return None;
        };
        let Some(loaded) = &self.file else {
            diff::spinner(ui, p, "reading the conflict…");
            return None;
        };
        let Some(file) = loaded else {
            return self.whole_file(ui, p, &path, busy);
        };

        let mut action = None;
        let hunks: Vec<jg_git::Hunk> = file.hunks().cloned().collect();
        let total = hunks.len();
        let answered = self.answered();

        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&path)
                        .font(style::mono(text::FS_12))
                        .color(p.fg_primary),
                );
                ui.label(
                    RichText::new(format!("{answered} / {total} hunks"))
                        .font(style::mono(text::FS_11))
                        .color(if answered == total {
                            p.success
                        } else {
                            p.fg_muted
                        }),
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (label, take) in [
                        ("Take all theirs", Take::Theirs),
                        ("Take all ours", Take::Ours),
                    ] {
                        if ui
                            .add_enabled(
                                !busy,
                                egui::Button::new(
                                    RichText::new(label).font(style::ui(text::FS_11)),
                                ),
                            )
                            .clicked()
                        {
                            self.takes = vec![Some(take); total];
                            action = Some(Action::Resolve {
                                path: path.clone(),
                                takes: self.takes.clone(),
                            });
                        }
                    }
                });
            });
            ui.separator();

            // Measured once, here, and handed to every hunk: asking each one
            // for its own available width let the answer drift a few pixels
            // down the page, so the columns neither lined up nor fitted.
            let usable = ui.available_width() - space::SP_3 - SCROLLBAR_W;
            let half = (usable / 2.0).max(120.0);

            egui::ScrollArea::vertical()
                .id_salt("conflict-hunks")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (n, hunk) in hunks.iter().enumerate() {
                        let at = Hunk {
                            p,
                            path: &path,
                            n,
                            hunk,
                            half,
                            busy,
                        };
                        if let Some(a) = self.hunk(ui, at) {
                            action = Some(a);
                        }
                    }
                });
        });

        action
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
                for (n, (take, label, lines, tone, fill)) in [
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
                    if n > 0 {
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
        if self.takes.len() <= n {
            self.takes.resize(n + 1, None);
        }
        // Clicking the side already taken puts the hunk back to conflicted,
        // which is the only way to undo a choice once it has reached disk.
        self.takes[n] = if self.takes[n] == Some(take) {
            None
        } else {
            Some(take)
        };

        Action::Resolve {
            path: path.to_owned(),
            takes: self.takes.clone(),
        }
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
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.label(
                RichText::new(path)
                    .font(style::mono(text::FS_12))
                    .color(p.fg_primary),
            );
            ui.add_space(space::SP_3);
            ui.label(
                RichText::new(
                    "No conflict markers to choose between — this is a binary file, or one \
                     side removed it. Take a whole side.",
                )
                .font(style::ui(text::FS_12))
                .color(p.fg_muted),
            );
            ui.add_space(space::SP_4);
            ui.horizontal(|ui| {
                for (label, take) in [("Take ours", Take::Ours), ("Take theirs", Take::Theirs)] {
                    if ui
                        .add_enabled(
                            !busy,
                            egui::Button::new(RichText::new(label).font(style::ui(text::FS_12))),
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
        action
    }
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
