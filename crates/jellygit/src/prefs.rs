//! The Settings screen: a tab list, and rows of one setting each.
//!
//! Built from the design system's `SettingsScreen` — the two panels, the row
//! with its title, hint and control on the right — but populated from what the
//! app actually reads. The design's own rows are mostly for things this port
//! does not have (a GPU toggle chosen at startup, fonts that are vendored, an
//! external editor, a `git` binary path); wiring a control to a preference
//! nothing consults would be a lie told in the interface. The divergence is
//! recorded in `docs/memory/`.

use egui::{Align, Layout, RichText};

use crate::conflicts::FileView;
use crate::settings::{Density, DetailSide, Settings};
use crate::style;
use crate::tokens::{Palette, Theme, radius, space, text};
use crate::widgets;

/// The width the design system gives the tab list.
const TABS_W: f32 = 200.0;

/// Which group of settings is showing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    General,
    Appearance,
    Performance,
}

impl Tab {
    const ALL: [Tab; 3] = [Tab::General, Tab::Appearance, Tab::Performance];

    fn label(self) -> &'static str {
        match self {
            Tab::General => "General",
            Tab::Appearance => "Appearance",
            Tab::Performance => "Performance",
        }
    }
}

/// The screen's own state: which tab, and the text being typed into the
/// numeric boxes.
///
/// The numbers are held as strings while they are being edited, because a box
/// that refuses to be empty cannot be cleared to type a new number into, and
/// one that reverts to the last valid value fights whoever is typing. They are
/// read back into [`Settings`] whenever they parse.
#[derive(Default)]
pub struct Prefs {
    pub tab: Tab,
    typed: Option<Typed>,
}

#[derive(Default)]
struct Typed {
    history_limit: String,
    diff_context: String,
    conflict_context: String,
    countable_bytes: String,
    countable_untracked: String,
}

impl Typed {
    fn from(settings: &Settings) -> Self {
        Self {
            history_limit: settings.history_limit.to_string(),
            diff_context: settings.options.diff_context.to_string(),
            conflict_context: settings.conflict_context.to_string(),
            // Shown in whole megabytes: the stored value is bytes, and nobody
            // wants to type 1048576.
            countable_bytes: (settings.options.countable_bytes / (1 << 20)).to_string(),
            countable_untracked: settings.options.countable_untracked.to_string(),
        }
    }
}

impl Prefs {
    /// Draw the screen. Returns `true` where a setting changed, which the app
    /// takes as the moment to apply and save them.
    ///
    /// `watch_error` is why the repository in front is not being watched, where
    /// the setting says it should be. It is shown here rather than over the
    /// repository because Refresh still works: this is a capability that is
    /// missing, not something that went wrong.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        settings: &mut Settings,
        watch_error: Option<&str>,
    ) -> bool {
        if self.typed.is_none() {
            self.typed = Some(Typed::from(settings));
        }

        let mut changed = false;
        let height = ui.available_height();

        ui.horizontal_top(|ui| {
            ui.allocate_ui(egui::vec2(TABS_W, height), |ui| {
                self.tabs(ui, p);
            });
            ui.add_space(space::SP_4);

            // The tab's own name titles the panel, which is where the design
            // system says which group of settings this is — so the screen has
            // one heading rather than a tab that is selected and a column that
            // does not say what it holds.
            let tab = self.tab;
            widgets::panel(
                ui,
                p,
                widgets::Title::Label(tab.label()),
                |_| {},
                |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        // Inset rather than flush, because a form is not a
                        // list — and across the panel rather than in a column
                        // of its own: a settings row is a title at one edge
                        // and its control at the other, and a fixed column
                        // left the controls stranded mid-panel with a hand's
                        // width of empty surface beside them.
                        widgets::padded(ui, |ui| {
                            ui.vertical(|ui| {
                                changed = match tab {
                                    Tab::General => self.general(ui, p, settings),
                                    Tab::Appearance => self.appearance(ui, p, settings),
                                    Tab::Performance => {
                                        self.performance(ui, p, settings, watch_error)
                                    }
                                };
                            });
                        });
                    });
                },
            );
        });

        changed
    }

    fn tabs(&mut self, ui: &mut egui::Ui, p: &Palette) {
        // The design system's own settings screen frames its tab list as a
        // panel titled `Settings`, and draws each tab as a sidebar row without
        // a glyph — same height, same selected treatment, same accent rule.
        widgets::panel(
            ui,
            p,
            widgets::Title::Label("Settings"),
            |_| {},
            |ui| {
                ui.add_space(space::SP_2);
                for tab in Tab::ALL {
                    if widgets::sidebar_row(ui, p, None, tab.label(), None, self.tab == tab)
                        .clicked()
                    {
                        self.tab = tab;
                    }
                }
            },
        );
    }

    /// How the repository is read and written.
    fn general(&mut self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings) -> bool {
        let mut changed = false;

        changed |= row(
            ui,
            p,
            "Ask how to reconcile a pull",
            "A branch that has moved on both sides cannot be fast-forwarded. Off always rebases instead of asking.",
            |ui| toggle(ui, p, &mut s.pull_asks),
        );

        changed |= row(
            ui,
            p,
            "First branch of a new repository",
            "What `main` is called when jellygit creates a repository. Cleared, git decides — out of its own `init.defaultBranch`.",
            |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut s.initial_branch)
                        .font(style::mono(text::FS_12))
                        .hint_text(RichText::new("git's default").font(style::ui(text::FS_12)))
                        .desired_width(120.0),
                )
                .changed()
            },
        );

        changed |= row(
            ui,
            p,
            "Prune on fetch",
            "Also drop remote branches that have been deleted on the remote. git does not, by default.",
            |ui| toggle(ui, p, &mut s.options.fetch_prunes),
        );

        changed |= row(
            ui,
            p,
            "Context lines in a diff",
            "Unchanged lines kept either side of each change. git uses 3.",
            |ui| {
                number(
                    ui,
                    &mut self.typed().diff_context,
                    &mut s.options.diff_context,
                )
            },
        );

        changed |= row(
            ui,
            p,
            "Context lines around a conflict",
            "How much of the file to show around each conflict on the Conflicts screen.",
            |ui| {
                number(
                    ui,
                    &mut self.typed().conflict_context,
                    &mut s.conflict_context,
                )
            },
        );

        changed |= row(
            ui,
            p,
            "Conflict view",
            "Which of the two opens first. Side by side shows each conflict on its own; inline shows the whole file with the conflicts tinted in place.",
            |ui| {
                widgets::segmented(
                    ui,
                    p,
                    &mut s.conflict_view,
                    &[
                        (FileView::SideBySide, "Side by side"),
                        (FileView::Inline, "Inline"),
                    ],
                )
            },
        );

        changed
    }

    fn appearance(&mut self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings) -> bool {
        let mut changed = false;

        changed |= row(
            ui,
            p,
            "Theme",
            "Also on the toolbar, where it is one click away from anywhere.",
            |ui| {
                widgets::segmented(
                    ui,
                    p,
                    &mut s.theme,
                    &[(Theme::Light, "Light"), (Theme::Dark, "Dark")],
                )
            },
        );

        changed |= row(
            ui,
            p,
            "Graph row height",
            "28 px is the design system's density. 34 px is easier to hit with a trackpad.",
            |ui| {
                widgets::segmented(
                    ui,
                    p,
                    &mut s.density,
                    &[
                        (Density::Compact, Density::Compact.label()),
                        (Density::Comfortable, Density::Comfortable.label()),
                    ],
                )
            },
        );

        changed |= row(
            ui,
            p,
            "Commit detail",
            "Where the selected commit opens beside the history. Right is what \
             the design asks for and suits a wide window; below suits a tall one.",
            |ui| {
                widgets::segmented(
                    ui,
                    p,
                    &mut s.detail_side,
                    &[
                        (DetailSide::Right, DetailSide::Right.label()),
                        (DetailSide::Bottom, DetailSide::Bottom.label()),
                    ],
                )
            },
        );

        // Shown rather than set: the ramp is the design system's, and picking
        // lane colours by hand is not a setting so much as a fork of it.
        ui.add_space(space::SP_6);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Lane palette")
                    .font(style::ui(text::FS_12))
                    .color(p.fg_secondary),
            );
            ui.add_space(space::SP_4);
            for &colour in p.lanes.all() {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, radius::SM as f32, colour);
            }
        });

        changed
    }

    /// What the app is allowed to spend time on.
    fn performance(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        s: &mut Settings,
        watch_error: Option<&str>,
    ) -> bool {
        let mut changed = false;

        changed |= row(
            ui,
            p,
            "History window",
            "How many commits are read. Bounds the work on a repository far larger than the one being looked at; takes effect on the next refresh.",
            |ui| number(ui, &mut self.typed().history_limit, &mut s.history_limit),
        );

        changed |= row(
            ui,
            p,
            "Watch the repository for changes",
            "Refreshes on its own when a file changes or a branch moves, so an edit made in another window or a commit made in a terminal shows up without pressing Refresh. Off falls back to the Refresh button.",
            |ui| toggle(ui, p, &mut s.watch_files),
        );

        // Only when the setting is on: with it off there is nothing to explain,
        // and a stale complaint under a switch somebody has already turned off
        // reads as the switch not having worked.
        if s.watch_files
            && let Some(why) = watch_error
        {
            ui.add_space(space::SP_2);
            ui.label(
                RichText::new(format!("Not watching this repository — {why}"))
                    .font(style::ui(text::FS_11))
                    .color(p.warning),
            );
            ui.add_space(space::SP_4);
        }

        changed |= row(
            ui,
            p,
            "List untracked directories file by file",
            "Off reports an untracked directory as one entry, which is faster on a repository with a large untracked tree — but its files cannot then be staged one at a time.",
            |ui| toggle(ui, p, &mut s.options.untracked_all),
        );

        changed |= row(
            ui,
            p,
            "Count lines in files up to (MB)",
            "A file larger than this is listed without its +/− count rather than read on every refresh.",
            |ui| {
                megabytes(
                    ui,
                    &mut self.typed().countable_bytes,
                    &mut s.options.countable_bytes,
                )
            },
        );

        changed |= row(
            ui,
            p,
            "Count at most this many untracked files",
            "Past this, untracked files are listed without counts. A list that long is not being read row by row.",
            |ui| {
                number(
                    ui,
                    &mut self.typed().countable_untracked,
                    &mut s.options.countable_untracked,
                )
            },
        );

        changed
    }

    fn typed(&mut self) -> &mut Typed {
        self.typed.get_or_insert_with(Typed::default)
    }
}

/// One setting: what it is on the left, the control on the right, a rule under.
fn row(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    hint: &str,
    control: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    let mut changed = false;

    // The row spaces itself, so egui's own gap between the three pieces —
    // the space, the row, the rule — is not added on top of it three times.
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(space::SP_4);
    ui.horizontal_top(|ui| {
        // The control first and laid out from the right, so the title column
        // takes what is left instead of pushing the control off the edge.
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            changed = control(ui);

            ui.vertical(|ui| {
                ui.label(
                    RichText::new(title)
                        .font(style::ui(text::FS_13))
                        .color(p.fg_primary),
                );
                if !hint.is_empty() {
                    ui.add_space(space::SP_1);
                    ui.label(
                        RichText::new(hint)
                            .font(style::ui(text::FS_12))
                            .color(p.fg_secondary),
                    );
                }
            });
        });
    });
    ui.add_space(space::SP_4);
    ui.separator();

    changed
}

/// The design system's `Switch`, as a painted track with a knob in it.
fn toggle(ui: &mut egui::Ui, p: &Palette, on: &mut bool) -> bool {
    let size = egui::vec2(34.0, 18.0);
    let (rect, hit) = ui.allocate_exact_size(size, egui::Sense::click());
    if hit.clicked() {
        *on = !*on;
    }

    let painter = ui.painter();
    painter.rect_filled(
        rect,
        radius::PILL as f32,
        if *on { p.accent } else { p.bg_sunken },
    );
    let travel = rect.width() - rect.height();
    let knob = rect.height() / 2.0 - 2.0;
    let centre = egui::pos2(
        rect.left() + rect.height() / 2.0 + if *on { travel } else { 0.0 },
        rect.center().y,
    );
    painter.circle_filled(centre, knob, if *on { p.accent_fg } else { p.fg_muted });

    hit.clicked()
}

/// A number box that can be emptied while it is being typed into.
fn number<T: std::str::FromStr + ToString + PartialEq>(
    ui: &mut egui::Ui,
    typed: &mut String,
    value: &mut T,
) -> bool {
    if ui
        .add(
            egui::TextEdit::singleline(typed)
                .font(style::mono(text::FS_12))
                .desired_width(90.0),
        )
        .changed()
        && let Ok(parsed) = typed.trim().parse::<T>()
        && parsed != *value
    {
        *value = parsed;
        return true;
    }
    false
}

/// The same, in whole megabytes over a value stored in bytes.
fn megabytes(ui: &mut egui::Ui, typed: &mut String, value: &mut u64) -> bool {
    let mut whole = *value / (1 << 20);
    if number(ui, typed, &mut whole) {
        *value = whole * (1 << 20);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders one row in a window of `width` and reports how much height it
    /// took, and where the control landed.
    fn probe(width: f32) -> (f32, egui::Rect) {
        let ctx = egui::Context::default();
        ctx.set_fonts(style::fonts());
        let p = Palette::new(Theme::Dark);
        style::apply(&ctx, &p);
        let (mut pitch, mut control) = (0.0, egui::Rect::NOTHING);

        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 400.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let before = ui.cursor().min.y;
                    row(
                        ui,
                        &p,
                        "Prune on fetch",
                        "Also drop remote branches.",
                        |ui| {
                            control = ui.cursor();
                            false
                        },
                    );
                    pitch = ui.cursor().min.y - before;
                });
            },
        );
        out.textures_delta.clear();

        (pitch, control)
    }

    /// A row is a title, a hint under it and a rule — 35px of text. It was
    /// taking **77**: `--sp-5` above *and* below, and egui's own vertical gap
    /// added on top of that three times over, between the space, the row and
    /// the rule. It takes 57 now, and this holds it there.
    #[test]
    fn a_settings_row_does_not_pad_itself_out_of_the_window() {
        let (pitch, _) = probe(600.0);

        assert!(pitch <= 60.0, "a row takes {pitch}px");
        assert!(pitch >= 40.0, "a row has collapsed to {pitch}px");
    }

    /// A row puts its control at the right of whatever room it is given, at
    /// any width — so nothing inside it may go back to a fixed column. What
    /// used to cap the column at 660 was the screen around it, not this.
    #[test]
    fn a_settings_control_is_at_the_right_of_the_room_there_is() {
        for width in [500.0, 900.0, 1400.0] {
            let (_, control) = probe(width);
            assert!(
                control.max.x >= width - 40.0,
                "at {width}px the control stopped at {}",
                control.max.x
            );
        }
    }
}
