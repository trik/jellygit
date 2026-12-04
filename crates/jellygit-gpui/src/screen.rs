//! A tab's screen: the toolbar over the sidebar, history and commit, and the
//! status bar under them.

use gpui_kit::component::input::Input;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::settings::DetailSide;
use jg_app::tokens::{chrome, radius, space, text};

use crate::assets::Icon;
use crate::tab::{Event, State, Tab};
use crate::theme::{ActivePalette as _, CODE_FONT};
use crate::ui;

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
                    div()
                        .size_full()
                        .p(px(space::SP_4))
                        .pr_0()
                        .child(self.sidebar(cx)),
                );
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
            State::NotARepository(at) => note(
                format!("There is no repository at {}.", at.display()),
                p.fg_secondary,
            ),
            State::Failed(message) => note(message.to_string(), p.danger),
            State::Empty => div().into_any_element(),
        };

        v_flex()
            .size_full()
            .child(self.toolbar(window, cx))
            .child(div().flex_1().min_h_0().child(body))
            .child(self.status_bar(cx))
    }
}

impl Tab {
    fn toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let search = self.search_input(window, cx);
        let label = self.search.label();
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
                                    .text_color(p.fg_muted)
                                    .child(SharedString::from(label)),
                            )
                            .child(
                                ui::icon_button("search-up", Icon::Up, cx).on_click(
                                    cx.listener(|tab, _, _, cx| tab.step_search(false, cx)),
                                ),
                            )
                            .child(
                                ui::icon_button("search-down", Icon::Down, cx).on_click(
                                    cx.listener(|tab, _, _, cx| tab.step_search(true, cx)),
                                ),
                            )
                        }),
                )
                .child(
                    ui::icon_button("refresh", Icon::Refresh, cx)
                        .test_support()
                        .on_click(cx.listener(|tab, _, _, _| tab.reload())),
                )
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

    fn status_bar(&self, cx: &App) -> impl IntoElement {
        let p = cx.palette();
        let summary: SharedString = match self.loaded() {
            Some(l) => format!(
                "{}  ·  {} commits",
                l.head.branch.as_deref().unwrap_or("detached"),
                l.commits.len()
            )
            .into(),
            None => "".into(),
        };
        h_flex()
            .h(px(chrome::STATUSBAR_H))
            .flex_none()
            .px(px(space::SP_5))
            .bg(p.bg_surface)
            .border_t_1()
            .border_color(p.border_subtle)
            .text_size(px(text::FS_11))
            .text_color(p.fg_muted)
            .child(div().font_family(CODE_FONT).child(summary))
    }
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
