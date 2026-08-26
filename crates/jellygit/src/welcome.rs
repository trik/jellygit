//! The screen a window with nothing open on it shows.
//!
//! Reached on a first run, after the last tab is closed, and — since the
//! current directory stopped being opened on sight — whenever jellygit is
//! started without being pointed at anything. Its job is the two ways in, a
//! repository already on disk and one that is not here yet, over the list of
//! what was opened before, which is what makes every run after the first a
//! single click.
//!
//! Like the other screens it owns nothing and runs nothing: it returns an
//! [`Action`] and the app decides what that means.

use std::path::PathBuf;

use egui::{RichText, vec2};

use crate::icons::Icon;
use crate::recent;
use crate::style;
use crate::tokens::{Palette, space, text};
use crate::widgets;

/// The width the design system gives a centred form. The Clone screen's, so
/// that clicking through from here does not shift the column underfoot.
const FORM_W: f32 = 520.0;

/// What the user asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Open one from the recent list.
    Open(PathBuf),
    /// Pick a folder to open.
    Browse,
    /// Go to the Clone screen.
    Clone,
}

/// The whole screen. `recent` is what was opened before, newest first.
pub fn ui(ui: &mut egui::Ui, p: &Palette, recent: &[PathBuf]) -> Option<Action> {
    egui::ScrollArea::vertical()
        .show(ui, |ui| {
            ui.add_space(space::SP_9);
            ui.vertical_centered(|ui| {
                ui.allocate_ui(vec2(FORM_W, ui.available_height()), |ui| {
                    ui.vertical(|ui| {
                        heading(ui, p);
                        ui.add_space(space::SP_7);
                        let acted = ways_in(ui, p);
                        acted.or_else(|| previously(ui, p, recent))
                    })
                    .inner
                })
                .inner
            })
            .inner
        })
        .inner
}

/// What this window is, and what to do about it being empty.
fn heading(ui: &mut egui::Ui, p: &Palette) {
    ui.label(
        RichText::new("JELLYGIT")
            .font(style::semibold(text::FS_11))
            .color(p.accent),
    );
    ui.add_space(space::SP_3);
    ui.label(
        RichText::new("Nothing open.")
            .font(style::semibold(text::FS_24))
            .color(p.fg_primary),
    );
    ui.add_space(space::SP_3);
    ui.label(
        RichText::new(
            "Open a repository that is already on this machine, or clone one \
             that is not.",
        )
        .font(style::ui(text::FS_13))
        .color(p.fg_secondary),
    );
}

/// The two buttons. Opening leads: somebody who has used git on this machine
/// before has far more repositories on it than they are about to clone.
fn ways_in(ui: &mut egui::Ui, p: &Palette) -> Option<Action> {
    ui.horizontal(|ui| {
        let opened = widgets::button(
            ui,
            p,
            widgets::Variant::Primary,
            widgets::Size::Medium,
            Some(Icon::Folder),
            "Open a repository…",
            true,
        )
        .on_hover_text("Open a repository  ·  Ctrl+O")
        .clicked();

        let cloned = widgets::button(
            ui,
            p,
            widgets::Variant::Secondary,
            widgets::Size::Medium,
            Some(Icon::Cloud),
            "Clone from a remote…",
            true,
        )
        .clicked();

        // Opening wins where both fire in one frame, for the same reason it
        // leads: it is the more specific of the two answers.
        if opened {
            Some(Action::Browse)
        } else {
            cloned.then_some(Action::Clone)
        }
    })
    .inner
}

/// What has been opened before, newest first.
///
/// Left out entirely when there is nothing in it. A heading over an empty
/// space reads as something that failed to load, and on a first run there is
/// genuinely nothing to have been recent — the two buttons above are the whole
/// screen, which is the right shape for a window that has never opened
/// anything.
fn previously(ui: &mut egui::Ui, p: &Palette, recent: &[PathBuf]) -> Option<Action> {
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

    let home = recent::home();
    let mut opened = None;
    for path in recent {
        let entry = recent::describe(path, home.as_deref());
        if widgets::recent_row(ui, p, &entry)
            .on_hover_text(path.display().to_string())
            .clicked()
        {
            opened = Some(Action::Open(path.clone()));
        }
    }

    opened
}
