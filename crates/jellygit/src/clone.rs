//! The Clone screen: a remote URL and where to put it, the clone's progress,
//! and the way into what it made.
//!
//! A clone runs on a worker of its own rather than a tab's, so a long one
//! holds up no repository and Cancel always reaches the clone it was meant for.

use std::path::PathBuf;

use futures::StreamExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::present::{expand, thousands};
use jg_app::tokens::{radius, space, text};
use jg_app::worker::{Reply, Request, Worker};
use jg_git::Progress;

use crate::app::JellyApp;
use crate::assets::Icon;
use crate::theme::{ActivePalette as _, CODE_FONT};
use crate::ui::Off as _;

#[derive(Default)]
pub enum CloneState {
    #[default]
    Idle,
    Running(Option<Progress>),
    /// Down, at this path; with what did not go to plan on the way, if
    /// anything did — submodules that could not be cloned.
    Done(PathBuf, Option<String>),
    Failed(String),
}

#[derive(Default)]
pub struct Cloning {
    pub state: CloneState,
    url: Option<Entity<InputState>>,
    into: Option<Entity<InputState>>,
    worker: Option<Worker>,
    _replies: Option<Task<()>>,
}

impl JellyApp {
    /// The two boxes, made the first time the screen is drawn.
    fn clone_boxes(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Entity<InputState>) {
        if let (Some(u), Some(i)) = (&self.cloning.url, &self.cloning.into) {
            return (u.clone(), i.clone());
        }
        let url = cx
            .new(|cx| InputState::new(window, cx).placeholder("https://github.com/owner/repo.git"));
        let into = cx.new(|cx| InputState::new(window, cx));
        // Editing either after a clone ended starts again.
        for input in [&url, &into] {
            self.subscriptions
                .push(cx.subscribe_in(input, window, |app, _, e, _, cx| {
                    if matches!(e, InputEvent::Change)
                        && matches!(
                            app.cloning.state,
                            CloneState::Done(..) | CloneState::Failed(_)
                        )
                    {
                        app.cloning.state = CloneState::Idle;
                    }
                    cx.notify();
                }));
        }
        self.cloning.url = Some(url.clone());
        self.cloning.into = Some(into.clone());
        (url, into)
    }

    fn clone_url(&self, cx: &App) -> String {
        self.cloning
            .url
            .as_ref()
            .map(|u| u.read(cx).value().trim().to_owned())
            .unwrap_or_default()
    }

    /// Where the clone goes: what was typed, or the remote's name beside the
    /// most recent repository.
    fn destination(&self, cx: &App) -> Option<PathBuf> {
        let typed = self
            .cloning
            .into
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if !typed.is_empty() {
            return Some(expand(&typed));
        }
        let name = jg_git::destination(&self.clone_url(cx))?;
        Some(match self.recent.parent() {
            Some(base) => base.join(name),
            None => PathBuf::from(name),
        })
    }

    fn start_clone(&mut self, cx: &mut Context<Self>) {
        let url = self.clone_url(cx);
        let Some(into) = self.destination(cx).filter(|_| !url.is_empty()) else {
            return;
        };
        let (wake, mut woken) = futures::channel::mpsc::unbounded::<()>();
        let worker = Worker::spawn(move || {
            let _ = wake.unbounded_send(());
        });
        worker.send(Request::Clone {
            url,
            into,
            submodules: self.settings.clone_submodules,
        });
        self.cloning._replies = Some(cx.spawn(async move |this, cx| {
            while woken.next().await.is_some() {
                while woken.try_recv().is_ok() {}
                if this.update(cx, |app, cx| app.clone_replies(cx)).is_err() {
                    break;
                }
            }
        }));
        self.cloning.worker = Some(worker);
        self.cloning.state = CloneState::Running(None);
        cx.notify();
    }

    fn clone_replies(&mut self, cx: &mut Context<Self>) {
        let Some(worker) = &self.cloning.worker else {
            return;
        };
        let replies: Vec<Reply> = worker.drain().collect();
        for reply in replies {
            match reply {
                Reply::Cloning(progress) => {
                    self.cloning.state = CloneState::Running(Some(progress))
                }
                Reply::Cloned { path, note } => self.cloning.state = CloneState::Done(path, note),
                // Stopping on request is not a failure.
                Reply::CloneEnded(None) => self.cloning.state = CloneState::Idle,
                Reply::CloneEnded(Some(why)) => self.cloning.state = CloneState::Failed(why),
                _ => {}
            }
        }
        cx.notify();
    }

    fn cancel_clone(&mut self) {
        if let Some(worker) = &self.cloning.worker {
            worker.send(Request::CancelClone);
        }
    }

    /// The folder picker, from the Clone screen: a repository opens, any other
    /// folder becomes where the clone goes.
    fn browse_for_clone(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |app, cx| {
                    if path.join(".git").exists() {
                        app.show(None, cx);
                        app.open(path, cx);
                    } else {
                        // Into the box on the next draw, which has the window
                        // a text box needs to be changed.
                        app.pending_into = Some(path.display().to_string());
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn clone_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let (url, into) = self.clone_boxes(window, cx);
        if let Some(path) = self.pending_into.take() {
            into.update(cx, |i, cx| i.set_value(path, window, cx));
        }
        let destination = self.destination(cx);
        into.update(cx, |i, cx| {
            let hint = destination
                .as_ref()
                .map(|d| d.display().to_string())
                .unwrap_or_default();
            i.set_placeholder(hint, window, cx);
        });
        let running = matches!(self.cloning.state, CloneState::Running(_));
        let ready = !self.clone_url(cx).is_empty() && destination.is_some();
        let label = |s: &'static str| {
            div()
                .text_size(px(text::FS_12))
                .text_color(p.fg_secondary)
                .child(s)
        };

        let state: AnyElement = match &self.cloning.state {
            CloneState::Running(progress) => {
                let (phase, count, fraction, rate) = match progress {
                    Some(pr) => (
                        pr.phase.clone(),
                        format!("{} / {}", thousands(pr.done), thousands(pr.total)),
                        pr.fraction(),
                        pr.rate.clone(),
                    ),
                    None => ("Connecting".to_owned(), String::new(), 0.0, None),
                };
                v_flex()
                    .gap(px(space::SP_3))
                    .child(
                        h_flex()
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(text::FS_12))
                                    .child(SharedString::from(phase)),
                            )
                            .child(
                                div()
                                    .font_family(CODE_FONT)
                                    .text_size(px(text::FS_11))
                                    .text_color(p.fg_muted)
                                    .child(SharedString::from(count)),
                            ),
                    )
                    .child(
                        div()
                            .h(px(8.))
                            .w_full()
                            .rounded_full()
                            .bg(p.bg_sunken)
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(p.accent)
                                    .w(relative(fraction.clamp(0.0, 1.0))),
                            ),
                    )
                    .child(
                        h_flex()
                            .children(rate.map(|r| {
                                div()
                                    .flex_1()
                                    .font_family(CODE_FONT)
                                    .text_size(px(text::FS_12))
                                    .text_color(p.fg_muted)
                                    .child(SharedString::from(r))
                            }))
                            .child(div().flex_1())
                            .child(
                                Button::new("clone-cancel")
                                    .cursor_pointer()
                                    .outline()
                                    .icon(Icon::X.kit())
                                    .label("Cancel")
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.cancel_clone();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            CloneState::Done(path, note) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let path = path.clone();
                v_flex()
                    .gap(px(space::SP_4))
                    .child(callout(
                        &format!("Cloned into {name}"),
                        &path.display().to_string(),
                        p.success,
                        &p,
                    ))
                    .children(note.as_ref().map(|why| {
                        callout(
                            "Not everything came down",
                            &format!("{why}\nRight-click a submodule in the sidebar to try again."),
                            p.warning,
                            &p,
                        )
                    }))
                    .child(
                        Button::new("clone-open")
                            .cursor_pointer()
                            .primary()
                            .icon(Icon::Cloud.kit())
                            .label(format!("Open {name}"))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.cloning.state = CloneState::Idle;
                                app.show(None, cx);
                                app.open(path.clone(), cx);
                            })),
                    )
                    .into_any_element()
            }
            CloneState::Failed(why) => v_flex()
                .gap(px(space::SP_4))
                .child(callout("That did not work", why, p.danger, &p))
                .child(self.idle_buttons(ready, cx))
                .into_any_element(),
            CloneState::Idle => self.idle_buttons(ready, cx),
        };

        let form = v_flex()
            .w(px(520.))
            .gap(px(space::SP_5))
            .child(div().text_size(px(text::FS_11)).font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child("CLONE A REPOSITORY"))
            .child(div().text_size(px(text::FS_24)).font_weight(FontWeight::SEMIBOLD).child("Point Jellygit at a remote."))
            .child(
                div()
                    .text_size(px(text::FS_13))
                    .text_color(p.fg_secondary)
                    .child("The graph starts drawing as objects land. You do not wait for the clone to finish to look at history."),
            )
            .child(label("Remote URL"))
            .child(div().id("clone-url").test_support().font_family(CODE_FONT).child(Input::new(&url).disabled(running)))
            .child(label("Local path"))
            .child(
                h_flex()
                    .gap(px(space::SP_3))
                    .child(div().id("clone-into").test_support().flex_1().font_family(CODE_FONT).child(Input::new(&into).disabled(running)))
                    .child(
                        Button::new("clone-browse").cursor_pointer()
                            .outline()
                            .icon(Icon::Folder.kit())
                            .label("Browse")
                            .off(running)
                            .on_click(cx.listener(|app, _, _, cx| app.browse_for_clone(cx))),
                    ),
            )
            .child(
                Checkbox::new("clone-submodules").cursor_pointer()
                    .label("Clone submodules too")
                    .tooltip(
                        "Once the repository is down, clone the submodules it records, \
                         and theirs. One that cannot be reached does not undo the clone.",
                    )
                    .checked(self.settings.clone_submodules)
                    .off(running)
                    .on_click(cx.listener(|app, checked: &bool, _, cx| {
                        let checked = *checked;
                        app.set(|s| s.clone_submodules = checked, cx);
                    })),
            )
            .child(state)
            .children(self.recent_rows("Open this repository", cx));
        div()
            .id("clone-screen")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .pt(px(space::SP_9))
            .child(form)
            .into_any_element()
    }

    fn idle_buttons(&mut self, ready: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let back: &'static str = if self
            .tabs
            .get(self.current)
            .is_some_and(|t| t.read(cx).path.is_none())
        {
            "Back to the welcome screen  ·  Esc"
        } else {
            "Back to the repository  ·  Esc"
        };
        h_flex()
            .gap(px(space::SP_4))
            .child(
                Button::new("clone-start")
                    .cursor_pointer()
                    .primary()
                    .icon(Icon::Cloud.kit())
                    .label("Clone")
                    .off(!ready)
                    .when(!ready, |b| b.tooltip("A remote URL is needed first"))
                    .on_click(cx.listener(|app, _, _, cx| app.start_clone(cx))),
            )
            .child(
                Button::new("clone-existing")
                    .cursor_pointer()
                    .outline()
                    .icon(Icon::Folder.kit())
                    .label("Open existing folder")
                    .on_click(cx.listener(|app, _, _, cx| app.browse_for_clone(cx))),
            )
            .child(
                Button::new("clone-back")
                    .cursor_pointer()
                    .ghost()
                    .label("Back")
                    .tooltip(back)
                    .on_click(cx.listener(|app, _, _, cx| app.show(None, cx))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(text::FS_11))
                    .text_color(p.fg_muted)
                    .child("Open recent  Ctrl+O"),
            )
            .into_any_element()
    }
}

/// A titled note in `color`, with its body set as code.
fn callout(title: &str, body: &str, color: Hsla, p: &crate::theme::Palette) -> Div {
    v_flex()
        .p(px(space::SP_5))
        .gap(px(space::SP_2))
        .rounded(px(f32::from(radius::MD)))
        .bg(color.opacity(0.12))
        .border_1()
        .border_color(color.opacity(0.4))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .font_family(CODE_FONT)
                .text_size(px(text::FS_11))
                .text_color(p.fg_secondary)
                .child(SharedString::from(body.to_owned())),
        )
}
