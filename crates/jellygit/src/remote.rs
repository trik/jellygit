//! Fetch, pull and push: the toolbar's buttons, the two questions a push or a
//! pull can come back with, and the fetch a tab makes when it comes to the
//! front after a while.
//!
//! Which remote is meant, when a fetch is overdue and how a divergence is put
//! into words are `jg_app::remote`.

use gpui_kit::component::button::{Button, ButtonVariants as _, DropdownButton};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::remote::{Diverged, STALE_AFTER, acting_on};
use jg_app::tokens::text;
use jg_app::worker::Write;
use jg_git::Integrate;

use crate::assets::Icon;
use crate::tab::Tab;
use crate::theme::ActivePalette as _;
use crate::ui;
use crate::ui::Off as _;

/// The remote side of a tab.
#[derive(Default)]
pub struct Remote {
    /// The remote the user picked, for this session only: writing it to the
    /// repository's config would change what a plain `git push` does.
    pub chosen: Option<String>,
    /// A push the remote refused, as (remote, branch), until answered.
    pub rejected: Option<(String, String)>,
    /// A pull that found both sides moved, until answered.
    pub diverged: Option<Diverged>,
    /// Look at how long ago the remote was fetched, once the tab is free to.
    pub fetch_due: bool,
    /// Whether a diverged pull asks how to reconcile it: the app's setting.
    pub pull_asks: bool,
    /// A write to send as soon as the one out lands. A diverged pull that is
    /// not to ask rebases, but the pull is still out when it says so.
    pub queued: Option<Write>,
}

impl Tab {
    /// The remote actions are taken against, as git would choose it unless
    /// the user picked another.
    pub fn acting_remote(&self) -> Option<String> {
        let loaded = self.loaded()?;
        acting_on(
            &loaded.remotes,
            loaded.default_remote.as_deref(),
            self.remote.chosen.as_deref(),
        )
        .map(str::to_owned)
    }

    /// What push and pull act on: a remote, and a branch to name. A detached
    /// HEAD has no branch, and without a remote there is nowhere to go.
    pub fn remote_target(&self) -> Option<(String, String)> {
        let branch = self.loaded()?.head.branch.clone()?;
        Some((self.acting_remote()?, branch))
    }

    pub fn fetch(&mut self, cx: &mut Context<Self>) {
        if let Some((remote, _)) = self.remote_target() {
            self.write(Write::Fetch(remote), cx);
        }
    }

    pub fn pull(&mut self, cx: &mut Context<Self>) {
        if let Some((remote, branch)) = self.remote_target() {
            self.write(Write::Pull { remote, branch }, cx);
        }
    }

    pub fn push(&mut self, force: bool, cx: &mut Context<Self>) {
        if let Some((remote, branch)) = self.remote_target() {
            self.write(
                Write::Push {
                    remote,
                    branch,
                    // Harmless when an upstream is set, and what was meant
                    // when it is not.
                    set_upstream: true,
                    force,
                },
                cx,
            );
        }
    }

    pub fn answer_rejected(&mut self, force: bool, cx: &mut Context<Self>) {
        if let Some((remote, branch)) = self.remote.rejected.take()
            && force
        {
            self.write(
                Write::Push {
                    remote,
                    branch,
                    set_upstream: false,
                    force: true,
                },
                cx,
            );
        }
        cx.notify();
    }

    /// Reconcile a diverged pull, or leave the branch as it is.
    pub fn answer_diverged(&mut self, how: Option<Integrate>, cx: &mut Context<Self>) {
        if let Some(diverged) = self.remote.diverged.take()
            && let Some(how) = how
        {
            self.write(integrate(&diverged, how), cx);
        }
        cx.notify();
    }

    /// A pull found both sides moved. Asked about, or rebased when the setting
    /// says not to ask — once the pull itself has landed.
    pub fn diverged(&mut self, diverged: Diverged) {
        if self.remote.pull_asks {
            self.remote.diverged = Some(diverged);
            self.focus_dialog = true;
        } else {
            self.remote.queued = Some(integrate(&diverged, Integrate::Rebase));
        }
    }

    /// Send the write held back for the one that has just landed.
    pub fn send_queued(&mut self, cx: &mut Context<Self>) {
        if let Some(write) = self.remote.queued.take() {
            self.write(write, cx);
        }
    }

    /// Fetch if the remote has not been fetched for a while, so a repository
    /// come back to shows what happened on the remote meanwhile. Read off
    /// `FETCH_HEAD`, which git rewrites on every fetch: one from a terminal
    /// counts too, and it is known across restarts.
    pub fn fetch_if_stale(&mut self, cx: &mut Context<Self>) {
        if !self.remote.fetch_due || self.busy {
            return;
        }
        let Some(loaded) = self.loaded() else { return };
        let fetched = std::fs::metadata(loaded.git_dir.join("FETCH_HEAD"))
            .and_then(|m| m.modified())
            .ok();
        let remote = self.acting_remote();
        self.remote.fetch_due = false;
        let stale = fetched
            .and_then(|at| at.elapsed().ok())
            .is_none_or(|ago| ago >= STALE_AFTER);
        if let Some(remote) = remote.filter(|_| stale) {
            self.write(Write::Fetch(remote), cx);
        }
    }

    /// The toolbar's remote controls: which remote, Fetch, Pull, Push with
    /// its menu, and Refresh.
    pub fn remote_buttons(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(loaded) = self.loaded() else {
            return div().into_any_element();
        };
        let remotes = loaded.remotes.clone();
        let branch = loaded.head.branch.clone();
        let remote = self.acting_remote();
        let enabled = remote.is_some() && branch.is_some() && !self.busy;
        let at = |verb: &str| -> SharedString {
            match (&remote, &branch) {
                (Some(r), Some(b)) => format!("{verb} {b} — {r}"),
                _ => format!("{verb} — nothing to {} against", verb.to_lowercase()),
            }
            .into()
        };
        let tip = |text: SharedString| {
            move |w: &mut Window, cx: &mut App| Tooltip::new(text.clone()).build(w, cx)
        };
        let pull_tip: SharedString = format!(
            "{} — fast-forward, or ask how to reconcile a divergence",
            at("Pull")
        )
        .into();
        let fetch_tip: SharedString = match &remote {
            Some(r) => format!("Fetch {r}").into(),
            None => "No remote is configured".into(),
        };
        let push_tip = at("Push");
        let tab = cx.entity().downgrade();

        h_flex()
            .gap(px(jg_app::tokens::space::SP_3))
            .when(remotes.len() >= 2 && remote.is_some(), |row| {
                row.child(self.remote_picker(&remotes, remote.clone().unwrap_or_default(), cx))
            })
            .child(
                Button::new("fetch")
                    .cursor_pointer()
                    .outline()
                    .icon(Icon::Down.kit())
                    .label("Fetch")
                    .off(!enabled)
                    .tooltip(fetch_tip)
                    .on_click(cx.listener(|tab, _, _, cx| tab.fetch(cx))),
            )
            .child(
                Button::new("pull")
                    .cursor_pointer()
                    .outline()
                    .icon(Icon::Down.kit())
                    .label("Pull")
                    .off(!enabled)
                    .tooltip(pull_tip)
                    .on_click(cx.listener(|tab, _, _, cx| tab.pull(cx))),
            )
            .child(
                DropdownButton::new("push")
                    .cursor_pointer()
                    .button(
                        Button::new("push-main")
                            .cursor_pointer()
                            .primary()
                            .icon(Icon::Up.kit())
                            .label("Push")
                            .tooltip(push_tip)
                            .on_click(cx.listener(|tab, _, _, cx| tab.push(false, cx))),
                    )
                    .off(!enabled)
                    .menu_accessibility_label("More ways to push")
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                        let (a, b) = (tab.clone(), tab.clone());
                        menu.item(PopupMenuItem::new("Push").on_click(move |_, _, cx| {
                            if let Some(t) = a.upgrade() {
                                t.update(cx, |t, cx| t.push(false, cx));
                            }
                        }))
                        .item(
                            PopupMenuItem::new("Push forced").on_click(move |_, _, cx| {
                                if let Some(t) = b.upgrade() {
                                    t.update(cx, |t, cx| t.push(true, cx));
                                }
                            }),
                        )
                    }),
            )
            .child(
                ui::icon_button("refresh", Icon::Refresh, cx)
                    .test_support()
                    .tooltip(tip("Read the history and the working tree again".into()))
                    .on_click(cx.listener(|tab, _, _, _| tab.reload())),
            )
            .into_any_element()
    }

    fn remote_picker(
        &mut self,
        remotes: &[String],
        current: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = cx.entity().downgrade();
        let remotes = remotes.to_vec();
        Button::new("remote-picker")
            .cursor_pointer()
            .ghost()
            .small()
            .label(current.clone())
            .tooltip("Which remote to fetch, pull and push against")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                for remote in &remotes {
                    let tab = tab.clone();
                    let name = remote.clone();
                    menu = menu.item(
                        PopupMenuItem::new(remote.clone())
                            .checked(*remote == current)
                            .on_click(move |_, _, cx| {
                                if let Some(t) = tab.upgrade() {
                                    t.update(cx, |t, cx| {
                                        t.remote.chosen = Some(name.clone());
                                        cx.notify();
                                    });
                                }
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    /// "The push was rejected", while it is being asked.
    pub fn rejected_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = *cx.palette();
        let (remote, branch) = self.remote.rejected.clone()?;
        let busy = self.busy;
        let card = ui::card("The push was rejected")
            .child(
                div()
                    .text_size(px(text::FS_12))
                    .text_color(p.fg_secondary)
                    .child(SharedString::from(format!(
                        "{remote}/{branch} has commits that {branch} does not, usually because {branch} was rebased or amended after it was pushed."
                    ))),
            )
            .child(
                div()
                    .text_size(px(text::FS_11))
                    .text_color(p.fg_muted)
                    .child("A force push replaces them with this branch. Nothing has been changed yet."),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(jg_app::tokens::space::SP_4))
                    .child(Button::new("rejected-cancel").cursor_pointer().label("Cancel").on_click(cx.listener(|t, _, _, cx| t.answer_rejected(false, cx))))
                    .child(
                        Button::new("rejected-force").cursor_pointer()
                            .danger()
                            .label("Force push")
                            .off(busy)
                            .on_click(cx.listener(|t, _, _, cx| t.answer_rejected(true, cx))),
                    ),
            );
        Some(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx))
    }

    /// "The branches have diverged", while it is being asked.
    pub fn diverged_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = *cx.palette();
        let diverged = self.remote.diverged.clone()?;
        let upstream: SharedString = diverged.upstream().into();
        let card = ui::card("The branches have diverged")
            .child(
                div()
                    .text_size(px(text::FS_13))
                    .text_color(p.fg_secondary)
                    .child(SharedString::from(diverged.summary())),
            )
            .child(
                div()
                    .text_size(px(text::FS_11))
                    .text_color(p.fg_muted)
                    .child("Nothing has been changed yet."),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(jg_app::tokens::space::SP_4))
                    .child(
                        Button::new("diverged-cancel").cursor_pointer()
                            .ghost()
                            .label("Cancel")
                            .tooltip("Leave the branch as it is; what was fetched stays fetched")
                            .on_click(cx.listener(|t, _, _, cx| t.answer_diverged(None, cx))),
                    )
                    .child(
                        Button::new("diverged-merge").cursor_pointer()
                            .icon(Icon::Merge.kit())
                            .label("Merge")
                            .tooltip("Join the two with a merge commit, leaving both sides as they are")
                            .on_click(cx.listener(|t, _, _, cx| t.answer_diverged(Some(Integrate::Merge), cx))),
                    )
                    .child(
                        Button::new("diverged-rebase").cursor_pointer()
                            .primary()
                            .label("Rebase and fast-forward")
                            .tooltip(format!(
                                    "Replay your commits on top of {upstream}, leaving the history linear"
                                ))
                            .on_click(cx.listener(|t, _, _, cx| t.answer_diverged(Some(Integrate::Rebase), cx))),
                    ),
            );
        Some(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx))
    }
}

fn integrate(diverged: &Diverged, how: Integrate) -> Write {
    Write::Integrate {
        onto: diverged.onto,
        how,
        label: diverged.upstream(),
    }
}

#[cfg(test)]
#[path = "remote_tests.rs"]
mod tests;
