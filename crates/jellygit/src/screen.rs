//! A tab's screen: the toolbar over the sidebar, history and commit, and the
//! status bar under them.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::settings::DetailSide;
use jg_app::tokens::{chrome, radius, space, text};

use crate::app::AppScreen;
use crate::assets::Icon;
use crate::tab::{Event, State, Tab};
use crate::theme::{ActivePalette as _, CODE_FONT};
use crate::ui;
use crate::work::View;

/// The search box, at the width the design system's `HistoryScreen` gives it.
const SEARCH_W: f32 = 230.0;
/// The commit pane, at the width `HistoryScreen.jsx` gives it.
const DETAIL_W: f32 = 380.0;
/// The commit pane's height when it sits under the history.
const DETAIL_H: f32 = 280.0;

impl Render for Tab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let body = match &self.state {
            State::Open(_) => {
                let detail = (self.selected.is_some() || self.shown_stash.is_some())
                    .then(|| self.detail_pane(cx));
                let sidebar = resizable_panel().size(px(chrome::SIDEBAR_W)).child(
                    v_flex()
                        .size_full()
                        .p(px(space::SP_4))
                        .pr_0()
                        .gap(px(space::SP_4))
                        .child(self.nav(cx))
                        .child(div().flex_1().min_h_0().child(self.sidebar(cx))),
                );
                if matches!(self.view, View::Changes | View::Conflicts) {
                    let inner = match self.view {
                        View::Changes => self.changes_screen(window, cx),
                        _ => self.conflicts_screen(cx),
                    };
                    let screen = div().size_full().p(px(space::SP_4)).child(inner);
                    return self.frame(
                        // Its own id: the sizes a group remembers are per id,
                        // and History's three panes are not these two.
                        h_resizable("changes-panes")
                            .child(sidebar)
                            .child(resizable_panel().child(screen))
                            .into_any_element(),
                        window,
                        cx,
                    );
                }
                let history = div().size_full().p(px(space::SP_4)).child(self.history(cx));
                // Each placement keeps its own group id: a width restored as a
                // height would make the pane swallow the screen.
                match (detail, self.detail_side) {
                    (Some(detail), DetailSide::Bottom) => h_resizable("panes")
                        .child(sidebar)
                        .child(
                            resizable_panel().child(
                                v_resizable("history-over-detail")
                                    .child(resizable_panel().child(history))
                                    .child(resizable_panel().size(px(DETAIL_H)).child(
                                        div().size_full().p(px(space::SP_4)).pt_0().child(detail),
                                    )),
                            ),
                        )
                        .into_any_element(),
                    (detail, _) => {
                        h_resizable("panes")
                            .child(sidebar)
                            .child(resizable_panel().child(history))
                            // `child`, not `children`: on a resizable group the
                            // latter replaces the panels already added.
                            .when_some(detail, |panes, detail| {
                                panes.child(resizable_panel().size(px(DETAIL_W)).child(
                                    div().size_full().p(px(space::SP_4)).pl_0().child(detail),
                                ))
                            })
                            .into_any_element()
                    }
                }
            }
            State::Opening => note("Reading the history…", p.fg_muted),
            State::NotARepository(_) => self.offer_to_init(cx),
            State::Failed(message) => note(message.to_string(), p.danger),
            State::Empty => div().into_any_element(),
        };

        self.frame(body, window, cx)
    }
}

impl Tab {
    /// The toolbar over `body`, the status bar under it, and over all of it a
    /// failure to dismiss and any dialog that is open.
    fn frame(&mut self, body: AnyElement, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = *cx.palette();
        let error = self.error.clone().map(|message| {
            h_flex()
                .flex_none()
                .px(px(space::SP_5))
                .py(px(space::SP_3))
                .gap(px(space::SP_4))
                .bg(p.danger_bg)
                .border_b_1()
                .border_color(p.danger.opacity(0.4))
                .text_size(px(text::FS_12))
                .text_color(p.danger)
                .child(Icon::Warn.el(14., p.danger))
                .child(div().flex_1().min_w_0().child(message))
                .child(
                    ui::icon_button("dismiss-error", Icon::X, cx)
                        .test_support()
                        .on_click(cx.listener(|tab, _, _, cx| {
                            tab.error = None;
                            cx.notify();
                        })),
                )
        });
        let dialogs = [
            self.discard_dialog(cx),
            self.stash_dialog(cx),
            self.rejected_dialog(cx),
            self.diverged_dialog(cx),
            self.stash_list_dialog(cx),
        ];
        let actions = self.action_dialogs(cx);
        if dialogs.iter().any(Option::is_some) || !actions.is_empty() {
            if std::mem::take(&mut self.focus_dialog) {
                window.focus(&self.dialog_focus, cx);
            } else {
                ui::hold_focus(&self.dialog_focus, window, cx);
            }
        }
        v_flex()
            .size_full()
            .relative()
            .on_action(cx.listener(|t, _: &ui::Dismiss, window, cx| t.escape(window, cx)))
            .child(self.toolbar(window, cx))
            .children(error)
            .child(div().flex_1().min_h_0().child(body))
            .child(self.status_bar(cx))
            .children(dialogs.into_iter().flatten())
            .children(actions)
    }

    /// Where the tab is: its history, or its working tree.
    fn nav(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let changed = self.work.status.as_ref().map_or(0, |s| s.entries.len());
        let item = |id: &'static str,
                    icon: Icon,
                    label: &'static str,
                    view: View,
                    count: usize,
                    cx: &mut Context<Self>| {
            let on = self.view == view;
            h_flex()
                .id(id)
                .test_support()
                .relative()
                .h(px(28.))
                .px(px(space::SP_5))
                .gap(px(space::SP_4))
                .rounded(px(f32::from(radius::SM)))
                .text_color(if on { p.fg_primary } else { p.fg_secondary })
                .when(on, |r| {
                    r.bg(p.bg_selected).font_weight(FontWeight::MEDIUM).child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(6.))
                            .bottom(px(6.))
                            .w(px(2.))
                            .bg(p.accent),
                    )
                })
                .when(!on, |r| r.hover(|r| r.bg(p.bg_hover)))
                .on_click(cx.listener(move |tab, _, _, cx| tab.show_view(view, cx)))
                .child(icon.el(14., if on { p.accent } else { p.fg_muted }))
                .child(div().flex_1().child(label))
                .when(count > 0, |r| {
                    r.child(
                        div()
                            .px(px(space::SP_3))
                            .rounded_full()
                            .bg(p.bg_active)
                            .font_family(CODE_FONT)
                            .text_size(px(text::FS_11))
                            .child(SharedString::from(count.to_string())),
                    )
                })
        };
        let conflicted = self
            .work
            .status
            .as_ref()
            .map_or(0, |s| s.conflicts().count());
        let conflicts = self.stopped().then(|| {
            item(
                "nav-conflicts",
                Icon::Merge,
                "Conflicts",
                View::Conflicts,
                conflicted,
                cx,
            )
        });
        v_flex()
            .flex_none()
            .gap(px(space::SP_1))
            .child(item(
                "nav-history",
                Icon::History,
                "History",
                View::History,
                0,
                cx,
            ))
            .child(item(
                "nav-changes",
                Icon::Commit,
                "Changes",
                View::Changes,
                changed,
                cx,
            ))
            // Only while there is something on it.
            .children(conflicts)
            .child(app_item(
                "nav-clone",
                Icon::Cloud,
                "Clone",
                AppScreen::Clone,
                cx,
            ))
            .child(app_item(
                "nav-settings",
                Icon::Settings,
                "Settings",
                AppScreen::Settings,
                cx,
            ))
    }

    fn toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let search = self.search_input(window, cx);
        let label = self.search.label();
        let has_matches = self.search.current().is_some();
        let filling = self.filling;
        let (branch, count) = match self.loaded() {
            Some(l) => (
                l.head
                    .branch
                    .clone()
                    .unwrap_or_else(|| "detached".to_owned()),
                l.commits.len(),
            ),
            None => (String::new(), 0),
        };
        let path = self
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();

        h_flex()
            .h(px(chrome::TOOLBAR_H))
            .flex_none()
            .px(px(space::SP_5))
            .gap(px(space::SP_5))
            .bg(p.bg_surface)
            .border_b_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .id("open-another")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap(px(space::SP_3))
                    .px(px(space::SP_5))
                    .py(px(space::SP_3))
                    .rounded(px(f32::from(radius::MD)))
                    .border_1()
                    .border_color(p.border_default)
                    .hover(|b| b.bg(p.bg_hover))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::OpenAnother)))
                    .child(Icon::Folder.el(14.0, p.fg_secondary))
                    .child("Open repository…"),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(SharedString::from(path)),
            )
            .child(
                div()
                    .font_family(CODE_FONT)
                    .text_color(p.accent)
                    .child(SharedString::from(branch)),
            )
            .when(count > 0, |t| {
                t.child(
                    div()
                        .flex_none()
                        .text_size(px(text::FS_12))
                        .text_color(p.fg_muted)
                        .child(SharedString::from(format!("{count} commits"))),
                )
            })
            .child(div().flex_1())
            .when(matches!(self.state, State::Open(_)), |t| {
                t.child(
                    h_flex()
                        .gap(px(space::SP_3))
                        .child(
                            div()
                                .id("search")
                                .test_support()
                                .w(px(SEARCH_W))
                                .child(Input::new(&search)),
                        )
                        .when(!label.is_empty(), |s| {
                            s.child(
                                div()
                                    .text_size(px(text::FS_11))
                                    .text_color(if has_matches { p.fg_muted } else { p.warning })
                                    .child(SharedString::from(label)),
                            )
                            // A count over a history still being read is not
                            // the final one, and "no matches" out of it is not
                            // an answer yet.
                            .when(filling, |s| {
                                s.child(
                                    div()
                                        .text_size(px(text::FS_11))
                                        .text_color(p.fg_muted)
                                        .child("· still reading"),
                                )
                            })
                            .child(
                                ui::icon_button("search-up", Icon::Up, cx)
                                    .tooltip(|w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(
                                            "Previous match  ·  Shift+Enter",
                                        )
                                        .build(w, cx)
                                    })
                                    .on_click(
                                        cx.listener(|tab, _, _, cx| tab.step_search(false, cx)),
                                    ),
                            )
                            .child(
                                ui::icon_button("search-down", Icon::Down, cx)
                                    .tooltip(|w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(
                                            "Next match  ·  Enter",
                                        )
                                        .build(w, cx)
                                    })
                                    .on_click(
                                        cx.listener(|tab, _, _, cx| tab.step_search(true, cx)),
                                    ),
                            )
                        }),
                )
                .child(self.remote_buttons(cx))
            })
            .child(
                div()
                    .id("theme")
                    .test_support()
                    .px(px(space::SP_4))
                    .py(px(space::SP_2))
                    .rounded(px(f32::from(radius::SM)))
                    .text_color(p.fg_secondary)
                    .hover(|b| b.bg(p.bg_hover))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::ToggleTheme)))
                    .child(SharedString::from(p.theme.toggled().label())),
            )
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let summary: SharedString = match self.loaded() {
            Some(l) => format!(
                "{}  ·  {} commits",
                l.head.branch.as_deref().unwrap_or("detached"),
                l.commits.len()
            )
            .into(),
            None => "".into(),
        };
        let work: SharedString = self
            .work
            .status
            .as_ref()
            .map(|s| {
                format!(
                    "{} staged · {} not staged",
                    s.staged().count(),
                    s.unstaged().count()
                )
            })
            .unwrap_or_default()
            .into();
        let busy = self.busy;
        let note = self.note.clone();
        let conflicted = self
            .work
            .status
            .as_ref()
            .map_or(0, |s| s.conflicts().count());
        h_flex()
            .h(px(chrome::STATUSBAR_H))
            .flex_none()
            .px(px(space::SP_5))
            .bg(p.bg_surface)
            .border_t_1()
            .border_color(p.border_subtle)
            .text_size(px(text::FS_11))
            .text_color(p.fg_muted)
            .gap(px(space::SP_6))
            .child(div().font_family(CODE_FONT).child(summary))
            .child(div().child(work))
            .when(conflicted > 0, |b| {
                b.child(
                    div()
                        .text_color(p.danger)
                        .child(SharedString::from(format!("{conflicted} conflicted"))),
                )
            })
            .child(div().flex_1())
            .when(busy, |b| {
                b.child(div().text_color(p.accent).child("working…"))
            })
            .when(!busy, |b| b.children(note))
            .child(
                div()
                    .id("palette-hint")
                    .test_support()
                    .hover(|d| d.text_color(p.fg_secondary))
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(
                            "Everything jellygit can do, by name",
                        )
                        .build(w, cx)
                    })
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::ShowPalette)))
                    .child("Command palette  Ctrl+K"),
            )
    }
}

impl Tab {
    /// A folder with no repository in it: make one there, or open another.
    fn offer_to_init(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let State::NotARepository(at) = &self.state else {
            return div().into_any_element();
        };
        let at = at.clone();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(space::SP_4))
            .child(
                div()
                    .text_size(px(text::FS_15))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("No repository here"),
            )
            .child(
                div()
                    .font_family(CODE_FONT)
                    .text_size(px(text::FS_12))
                    .text_color(p.fg_secondary)
                    .child(SharedString::from(at.display().to_string())),
            )
            .child(
                div()
                    .text_size(px(text::FS_12))
                    .text_color(p.fg_muted)
                    .child("Creating one adds a .git directory. Nothing already in the folder is touched or committed."),
            )
            .child(
                h_flex()
                    .gap(px(space::SP_4))
                    .child(
                        Button::new("init")
                            .primary()
                            .icon(Icon::Plus.kit())
                            .label("Create a repository here")
                            .on_click(cx.listener(move |t, _, _, cx| t.init(at.clone(), cx))),
                    )
                    .child(
                        Button::new("open-other")
                            .outline()
                            .icon(Icon::Folder.kit())
                            .label("Open another…")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::OpenAnother))),
                    ),
            )
            .into_any_element()
    }

    /// Make a repository at `path` and open it. Its first branch is the
    /// setting, or git's own default where the setting is blank.
    fn init(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        let branch = Some(self.initial_branch.trim().to_owned()).filter(|b| !b.is_empty());
        self.state = State::Opening;
        self.worker
            .send(jg_app::worker::Request::Init { path, branch });
        cx.notify();
    }
}

/// A nav entry for one of the app's own screens, which the app puts up.
fn app_item(
    id: &'static str,
    icon: Icon,
    label: &'static str,
    screen: AppScreen,
    cx: &mut Context<Tab>,
) -> impl IntoElement {
    let p = *cx.palette();
    h_flex()
        .id(id)
        .test_support()
        .h(px(28.))
        .px(px(space::SP_5))
        .gap(px(space::SP_4))
        .rounded(px(f32::from(radius::SM)))
        .text_color(p.fg_secondary)
        .hover(|r| r.bg(p.bg_hover))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Event::Show(screen))))
        .child(icon.el(14., p.fg_muted))
        .child(label)
}

fn note(message: impl Into<SharedString>, color: Hsla) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(color)
        .child(message.into())
        .into_any_element()
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
