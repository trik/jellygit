//! The Clone screen: point jellygit at a remote and bring it down.
//!
//! Like the other screens this one owns only what the user typed and clicked.
//! It never runs git: it returns an [`Action`] the app turns into a request,
//! and it is handed the progress the worker reports back.

use std::path::PathBuf;

use egui::{Color32, RichText, vec2};
use jg_git::Progress;

use crate::icons::{self, Icon};
use crate::style;
use crate::tokens::{Palette, radius, space, text};
use crate::widgets;

/// The width the design system gives the whole form, centred in the pane.
const FORM_W: f32 = 520.0;
/// Height of the progress bar, and of one row in the recent list.
const BAR_H: f32 = 8.0;
const RECENT_ROW_H: f32 = 30.0;

/// What the user asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Clone {
        url: String,
        into: PathBuf,
    },
    Cancel,
    /// Open a repository already on disk — the one just cloned, one from the
    /// recent list, or one picked from a folder dialog.
    Open(PathBuf),
    Browse,
}

/// How far a clone has got, as the screen sees it.
#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Running(Option<Progress>),
    /// Finished, and waiting to be opened. Held rather than opened for the
    /// user, because a clone can finish while they are reading something else.
    Done(PathBuf),
    Failed(String),
}

/// The Clone screen's own state: what has been typed, and how far a clone got.
///
/// Named for the screen rather than the verb, unlike its siblings, because a
/// type called `Clone` in a module that derives `Clone` reads as a mistake even
/// where it compiles.
#[derive(Default)]
pub struct CloneScreen {
    pub url: String,
    /// Where it goes. Empty means "follow the URL", which is what
    /// [`CloneScreen::destination`] fills in — so a path typed by hand is never
    /// overwritten by more typing in the URL box.
    pub into: String,
    pub state: State,
    /// Which directory an untyped destination goes under. Set by the app from
    /// where the repositories it already knows about live.
    pub base: Option<PathBuf>,
}

impl CloneScreen {
    /// The path to clone into: what was typed, or a folder named after the URL
    /// under [`CloneScreen::base`] when nothing was.
    ///
    /// Never a bare relative name, which is what `git clone` would have used:
    /// git is run from a directory the user chose and a window is not, so a
    /// relative path here lands the repository somewhere they cannot see and
    /// did not pick.
    pub fn destination(&self) -> Option<PathBuf> {
        let typed = self.into.trim();
        if !typed.is_empty() {
            return Some(expand(typed));
        }

        let name = jg_git::destination(&self.url)?;
        Some(match &self.base {
            Some(base) => base.join(name),
            None => PathBuf::from(name),
        })
    }

    /// Whether there is enough here to start.
    fn ready(&self) -> bool {
        !self.url.trim().is_empty() && self.destination().is_some()
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, p: &Palette, recent: &[PathBuf]) -> Option<Action> {
        egui::ScrollArea::vertical()
            .show(ui, |ui| {
                ui.add_space(space::SP_9);
                ui.vertical_centered(|ui| {
                    ui.allocate_ui(vec2(FORM_W, ui.available_height()), |ui| {
                        ui.vertical(|ui| {
                            self.heading(ui, p);
                            ui.add_space(space::SP_7);
                            let typed = self.fields(ui, p);
                            ui.add_space(space::SP_7);
                            // The buttons win where both fire in one frame: a
                            // click on Clone is a more specific answer than the
                            // Browse beside it.
                            let acted = self.controls(ui, p).or(typed);
                            acted.or_else(|| self.recent(ui, p, recent))
                        })
                        .inner
                    })
                    .inner
                })
                .inner
            })
            .inner
    }

    /// What has been opened before, newest first.
    ///
    /// Left out entirely when there is nothing in it: a heading over an empty
    /// space reads as something failing to load, and on a first run there is
    /// genuinely nothing to have been recent.
    fn recent(&mut self, ui: &mut egui::Ui, p: &Palette, recent: &[PathBuf]) -> Option<Action> {
        if recent.is_empty() {
            return None;
        }

        ui.add_space(space::SP_7);
        ui.separator();
        ui.add_space(space::SP_4);
        ui.label(
            RichText::new("RECENT")
                .font(style::semibold(text::FS_11))
                .color(p.fg_muted),
        );
        ui.add_space(space::SP_2);

        let mut opened = None;
        for path in recent {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());

            let (rect, hit) = ui.allocate_exact_size(
                vec2(ui.available_width(), RECENT_ROW_H),
                egui::Sense::click(),
            );
            if hit.hovered() {
                ui.painter()
                    .rect_filled(rect, radius::SM as f32, p.bg_hover);
            }

            // A folder at the head and a chevron at the tail, as the design
            // system draws this row: the first says what kind of thing it is,
            // the second that clicking goes somewhere.
            let middle = rect.center().y;
            let glyph = icons::size::BUTTON;
            let folder = egui::Rect::from_center_size(
                egui::pos2(rect.left() + space::SP_4 + glyph / 2.0, middle),
                vec2(glyph, glyph),
            );
            icons::image(Icon::Folder, glyph, p.fg_muted).paint_at(ui, folder);
            let chevron = egui::Rect::from_center_size(
                egui::pos2(rect.right() - space::SP_4 - glyph / 2.0, middle),
                vec2(glyph, glyph),
            );
            icons::image(Icon::Chevron, glyph, p.fg_muted).paint_at(ui, chevron);

            let painter = ui.painter();
            let name_at = egui::pos2(folder.right() + space::SP_3, middle);
            let name_end = painter
                .text(
                    name_at,
                    egui::Align2::LEFT_CENTER,
                    &name,
                    style::ui(text::FS_13),
                    p.fg_primary,
                )
                .right();
            // Clipped short of the chevron rather than laid out freely: a deep
            // path is long, and the two would otherwise overlap.
            painter
                .with_clip_rect(egui::Rect::from_min_max(
                    egui::pos2(name_end, rect.top()),
                    egui::pos2(chevron.left() - space::SP_3, rect.bottom()),
                ))
                .text(
                    egui::pos2(name_end + space::SP_5, middle),
                    egui::Align2::LEFT_CENTER,
                    path.display().to_string(),
                    style::mono(text::FS_11),
                    p.fg_muted,
                );

            if hit.on_hover_text("Open this repository").clicked() {
                opened = Some(Action::Open(path.clone()));
            }
        }

        opened
    }

    /// The three lines of copy the design system opens the screen with.
    fn heading(&self, ui: &mut egui::Ui, p: &Palette) {
        ui.label(
            RichText::new("CLONE A REPOSITORY")
                .font(style::semibold(text::FS_11))
                .color(p.accent),
        );
        ui.add_space(space::SP_3);
        ui.label(
            RichText::new("Point Jellygit at a remote.")
                .font(style::semibold(text::FS_24))
                .color(p.fg_primary),
        );
        ui.add_space(space::SP_3);
        ui.label(
            RichText::new(
                "The graph starts drawing as objects land. You do not wait for \
                 the clone to finish to look at history.",
            )
            .font(style::ui(text::FS_13))
            .color(p.fg_secondary),
        );
    }

    /// Remote URL, and where it should land.
    fn fields(&mut self, ui: &mut egui::Ui, p: &Palette) -> Option<Action> {
        let mut action = None;
        let running = matches!(self.state, State::Running(_));

        let label = |ui: &mut egui::Ui, text: &str| {
            ui.label(
                RichText::new(text)
                    .font(style::ui(text::FS_12))
                    .color(p.fg_secondary),
            );
            ui.add_space(space::SP_2);
        };

        label(ui, "Remote URL");
        let mut edited = ui
            .add_enabled(
                !running,
                egui::TextEdit::singleline(&mut self.url)
                    .font(style::mono(text::FS_13))
                    .hint_text("https://github.com/owner/repo.git")
                    .desired_width(f32::INFINITY),
            )
            .changed();

        ui.add_space(space::SP_5);
        label(ui, "Local path");
        let proposed = self
            .destination()
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        ui.horizontal(|ui| {
            // Laid out from the right so Browse keeps its own width and the
            // field takes whatever is left, rather than the field's infinite
            // width pushing the button off the edge.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::button(
                    ui,
                    p,
                    widgets::Variant::Secondary,
                    widgets::Size::Medium,
                    Some(Icon::Folder),
                    "Browse",
                    !running,
                )
                .clicked()
                {
                    action = Some(Action::Browse);
                }
                edited |= ui
                    .add_enabled(
                        !running,
                        egui::TextEdit::singleline(&mut self.into)
                            .font(style::mono(text::FS_13))
                            // What it would be left empty, so the proposal is
                            // visible without being typed into the box — where
                            // it would then stop following the URL.
                            .hint_text(proposed)
                            .desired_width(f32::INFINITY),
                    )
                    .changed();
            });
        });

        // Typing is how someone says they are done with the last answer. Left
        // alone, a finished clone keeps its "Open it" button where the Clone
        // button belongs, and there is no way back to cloning anything else.
        if edited && matches!(self.state, State::Done(_) | State::Failed(_)) {
            self.state = State::Idle;
        }

        action
    }

    /// The buttons, the progress bar, or the outcome — whichever applies.
    fn controls(&mut self, ui: &mut egui::Ui, p: &Palette) -> Option<Action> {
        match self.state.clone() {
            State::Idle => self.idle_buttons(ui, p),
            State::Failed(why) => {
                callout(ui, p, p.danger, "That did not work", &why);
                ui.add_space(space::SP_5);
                self.idle_buttons(ui, p)
            }
            State::Running(progress) => self.running(ui, p, progress.as_ref()),
            State::Done(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                callout(
                    ui,
                    p,
                    p.success,
                    &format!("Cloned into {name}"),
                    &path.display().to_string(),
                );
                ui.add_space(space::SP_5);
                ui.horizontal(|ui| {
                    if primary(ui, p, &format!("Open {name}")).clicked() {
                        return Some(Action::Open(path.clone()));
                    }
                    None
                })
                .inner
            }
        }
    }

    fn idle_buttons(&mut self, ui: &mut egui::Ui, p: &Palette) -> Option<Action> {
        ui.horizontal(|ui| {
            let ready = self.ready();
            let clone = widgets::button(
                ui,
                p,
                widgets::Variant::Primary,
                widgets::Size::Medium,
                Some(Icon::Cloud),
                "Clone",
                ready,
            )
            .on_disabled_hover_text("A remote URL is needed first")
            .clicked();
            if clone && let Some(into) = self.destination() {
                return Some(Action::Clone {
                    url: self.url.trim().to_owned(),
                    into,
                });
            }

            let browsed = widgets::button(
                ui,
                p,
                widgets::Variant::Secondary,
                widgets::Size::Medium,
                Some(Icon::Folder),
                "Open existing folder",
                true,
            )
            .clicked();

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new("Ctrl+O")
                        .font(style::mono(text::FS_11))
                        .color(p.fg_muted),
                );
                ui.label(
                    RichText::new("Recent")
                        .font(style::ui(text::FS_11))
                        .color(p.fg_muted),
                );
            });

            browsed.then_some(Action::Browse)
        })
        .inner
    }

    /// The bar, the counts, and a way out.
    ///
    /// The design system asks for the count and not only the bar — the phase is
    /// shown with it, because git's phases each have their own total and 100%
    /// of *Counting objects* is not nearly done.
    fn running(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        progress: Option<&Progress>,
    ) -> Option<Action> {
        let (label, detail, fraction) = match progress {
            Some(progress) => (
                progress.phase.clone(),
                format!(
                    "{} / {}",
                    thousands(progress.done),
                    thousands(progress.total)
                ),
                progress.fraction(),
            ),
            // git says nothing at all until it has connected.
            None => ("Connecting".to_owned(), String::new(), 0.0),
        };

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(label)
                    .font(style::medium(text::FS_12))
                    .color(p.fg_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(detail)
                        .font(style::mono(text::FS_11))
                        .color(p.fg_secondary),
                );
            });
        });
        ui.add_space(space::SP_3);
        bar(ui, p, fraction);
        ui.add_space(space::SP_4);

        ui.horizontal(|ui| {
            if let Some(rate) = progress.and_then(|p| p.rate.as_deref()) {
                ui.label(
                    RichText::new(rate)
                        .font(style::mono(text::FS_12))
                        .color(p.fg_muted),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::button(
                    ui,
                    p,
                    widgets::Variant::Secondary,
                    widgets::Size::Medium,
                    Some(Icon::X),
                    "Cancel",
                    true,
                )
                .clicked()
                {
                    return Some(Action::Cancel);
                }
                None
            })
            .inner
        })
        .inner
    }
}

/// A filled bar on a sunken track, at the height the design system draws it.
fn bar(ui: &mut egui::Ui, p: &Palette, fraction: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), BAR_H), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, radius::PILL as f32, p.bg_sunken);

    let filled = rect.width() * fraction.clamp(0.0, 1.0);
    if filled > 0.0 {
        let mut done = rect;
        done.set_width(filled);
        painter.rect_filled(done, radius::PILL as f32, p.accent);
    }
}

/// The design system's `Callout`: a tinted panel with a coloured edge.
fn callout(ui: &mut egui::Ui, p: &Palette, tone: Color32, title: &str, body: &str) {
    egui::Frame::new()
        .fill(p.bg_raised)
        .stroke(egui::Stroke::new(1.0, p.border_subtle))
        .corner_radius(radius::MD)
        .inner_margin(egui::Margin::symmetric(
            space::SP_5 as i8,
            space::SP_5 as i8,
        ))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(title)
                    .font(style::semibold(text::FS_13))
                    .color(tone),
            );
            if !body.is_empty() {
                ui.add_space(space::SP_2);
                ui.label(
                    RichText::new(body)
                        .font(style::mono(text::FS_11))
                        .color(p.fg_secondary),
                );
            }
        });
}

fn primary(ui: &mut egui::Ui, p: &Palette, label: &str) -> egui::Response {
    widgets::button(
        ui,
        p,
        widgets::Variant::Primary,
        widgets::Size::Medium,
        Some(Icon::Cloud),
        label,
        true,
    )
}

/// `31900` as `31,900`. The design system shows the count grouped, and a clone
/// deals in numbers long enough for that to be the difference between reading
/// it and counting digits.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Expand a leading `~`, which is the shell's job and not the file dialog's —
/// but the path box is typed into, and `~/code/thing` is what people type.
pub fn expand(path: &str) -> PathBuf {
    under(path, std::env::var_os("HOME").map(PathBuf::from))
}

/// `expand`, with the home directory passed in rather than read, so that it can
/// be tested without setting an environment variable the whole test binary
/// shares.
fn under(path: &str, home: Option<PathBuf>) -> PathBuf {
    let path = path.trim();
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_grouped_where_they_are_long_enough_to_need_it() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(31), "31");
        assert_eq!(thousands(900), "900");
        assert_eq!(thousands(3034), "3,034");
        assert_eq!(thousands(31900), "31,900");
        assert_eq!(thousands(184203), "184,203");
        assert_eq!(thousands(1000000), "1,000,000");
    }

    #[test]
    fn a_typed_path_wins_over_the_one_the_url_suggests() {
        let screen = CloneScreen {
            url: "https://github.com/jellygit/jellygit.git".into(),
            into: "/somewhere/else".into(),
            ..Default::default()
        };

        assert_eq!(screen.destination(), Some(PathBuf::from("/somewhere/else")));
        assert!(screen.ready());
    }

    #[test]
    fn an_empty_path_follows_the_url_into_the_directory_repositories_live_in() {
        let screen = CloneScreen {
            url: "https://github.com/jellygit/jellygit.git".into(),
            base: Some(PathBuf::from("/home/someone/code")),
            ..Default::default()
        };

        assert_eq!(
            screen.destination(),
            Some(PathBuf::from("/home/someone/code/jellygit"))
        );
        assert!(screen.ready());
    }

    #[test]
    fn with_nowhere_known_to_put_it_the_name_is_still_proposed() {
        let screen = CloneScreen {
            url: "https://github.com/jellygit/jellygit.git".into(),
            ..Default::default()
        };

        assert_eq!(screen.destination(), Some(PathBuf::from("jellygit")));
    }

    #[test]
    fn nothing_can_be_cloned_without_a_url() {
        let screen = CloneScreen::default();

        assert_eq!(screen.destination(), None);
        assert!(!screen.ready());
    }

    #[test]
    fn a_url_that_names_nothing_cannot_be_cloned_by_itself() {
        // Half-typed. There is a URL, but nothing in it to name a folder, and
        // guessing one would put the repository somewhere unexpected.
        let screen = CloneScreen {
            url: "https://github.com/".into(),
            ..Default::default()
        };

        assert_eq!(screen.destination(), None);
        assert!(!screen.ready());
    }

    #[test]
    fn a_home_shortcut_in_a_typed_path_is_expanded() {
        let home = Some(PathBuf::from("/home/someone"));

        assert_eq!(
            under("~/code/thing", home.clone()),
            PathBuf::from("/home/someone/code/thing")
        );
        assert_eq!(under("/absolute", home.clone()), PathBuf::from("/absolute"));
        assert_eq!(
            under("relative/thing", home),
            PathBuf::from("relative/thing")
        );
        // Nowhere to expand it to: better left alone than silently rerooted.
        assert_eq!(under("~/code", None), PathBuf::from("~/code"));
    }
}
