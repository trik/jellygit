//! The selected commit: who wrote it and when, its message, the files it
//! changed, and the diff of the one picked.

use gpui_kit::base::SelectableText;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::Diff;
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::present::{format_date, short_hash};
use jg_app::tokens::{space, text};
use jg_git::{ChangeKind, Commit, Stash};

use crate::assets::Icon;
use crate::tab::{Event, Shown, Tab};
use crate::theme::{ActivePalette as _, CODE_FONT};
use crate::ui::{self, Title};

const FILE_ROW_H: f32 = 22.0;

impl Tab {
    pub fn detail_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let close = ui::icon_button("close-detail", Icon::X, cx)
            .test_support()
            .tooltip(|w, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Close the detail").build(w, cx)
            })
            .on_click(cx.listener(|tab, _, _, cx| tab.close_detail(cx)));

        // A stash is a commit on top of the one it was made on, so below its
        // own header it is shown exactly as a commit is.
        let stash = self
            .shown_stash
            .and_then(|id| self.stashes.iter().find(|s| s.id == Some(id)).cloned());
        let (title, header, buttons) = match (
            &stash,
            self.selected
                .and_then(|i| self.loaded()?.commits.get(i).cloned()),
        ) {
            (Some(stash), _) => (
                "Stash",
                self.stash_header(stash, cx),
                self.stash_buttons(stash, cx),
            ),
            (None, Some(commit)) => (
                "Commit",
                self.commit_header(&commit, cx),
                self.commit_buttons(commit.id, cx),
            ),
            (None, None) => return div().into_any_element(),
        };

        let body = v_flex()
            .size_full()
            .child(header)
            .child(
                div()
                    .flex_none()
                    .px(px(space::SP_6))
                    .pb(px(space::SP_5))
                    .child(buttons),
            )
            .child(div().h(px(1.)).flex_none().bg(p.border_subtle))
            .child(
                div().flex_1().min_h_0().child(
                    v_resizable("detail-split")
                        .child(resizable_panel().size(px(160.)).child(self.file_list(cx)))
                        .child(resizable_panel().child(self.diff_view(cx))),
                ),
            );

        let actions = h_flex()
            .gap(px(space::SP_2))
            .child(self.wrap_toggle(cx))
            .child(close);
        ui::panel(Title::Label(title.into()), actions, body, cx).into_any_element()
    }

    /// Wrap long lines in every diff, or scroll them sideways: a setting, so
    /// it holds in every tab and for next time.
    pub fn wrap_toggle(&self, cx: &mut Context<Self>) -> Button {
        let b = Button::new("wrap").cursor_pointer().small().label("Wrap");
        (if self.wrap { b.outline() } else { b.ghost() })
            .tooltip(if self.wrap {
                "Long lines wrap. Click to scroll them sideways instead."
            } else {
                "Long lines scroll sideways. Click to wrap them instead."
            })
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::ToggleWrap)))
    }

    /// Each line here is selectable text: drag across it, then copy, as egui's
    /// labels allowed. gpui-kit's root draws the selection and binds the copy.
    fn commit_header(&self, commit: &Commit, cx: &App) -> AnyElement {
        let p = cx.palette();
        let details = commit.details.clone();
        v_flex()
            .flex_none()
            .p(px(space::SP_6))
            .gap(px(space::SP_3))
            .child(
                div()
                    .text_size(px(text::FS_15))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SelectableText::new(
                        "commit-summary",
                        details
                            .as_ref()
                            .map_or("…".to_owned(), |d| d.summary.clone()),
                    )),
            )
            .child(
                h_flex()
                    .gap(px(space::SP_4))
                    .flex_wrap()
                    .text_size(px(text::FS_12))
                    .child(
                        div()
                            .id("hash")
                            .test_support()
                            .font_family(CODE_FONT)
                            .text_color(p.accent)
                            .child(SelectableText::new("commit-hash", short_hash(&commit.id))),
                    )
                    .children(details.as_ref().map(|d| {
                        div().text_color(p.fg_secondary).child(SelectableText::new(
                            "commit-author",
                            format!("{} <{}>", d.author_name, d.author_email),
                        ))
                    }))
                    .children(details.as_ref().map(|d| {
                        div()
                            .font_family(CODE_FONT)
                            .text_color(p.fg_muted)
                            .child(SelectableText::new("commit-date", format_date(d.time)))
                    })),
            )
            .when_some(details.filter(|d| !d.body.is_empty()), |h, d| {
                h.child(
                    div()
                        .id("commit-body")
                        .max_h(px(90.))
                        .overflow_y_scroll()
                        .text_size(px(text::FS_12))
                        .text_color(p.fg_secondary)
                        .child(SelectableText::new("commit-body-text", d.body)),
                )
            })
            .into_any_element()
    }

    /// What a stash is: its message, the branch it was made on, and when.
    fn stash_header(&self, stash: &Stash, cx: &App) -> AnyElement {
        let p = cx.palette();
        v_flex()
            .flex_none()
            .p(px(space::SP_6))
            .gap(px(space::SP_3))
            .child(
                div()
                    .text_size(px(text::FS_15))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SelectableText::new("stash-message", stash.message.clone())),
            )
            .child(
                h_flex()
                    .gap(px(space::SP_4))
                    .flex_wrap()
                    .text_size(px(text::FS_12))
                    .child(div().font_family(CODE_FONT).text_color(p.accent).child(
                        SelectableText::new("stash-ref", format!("stash@{{{}}}", stash.index)),
                    ))
                    .children(stash.branch.clone().map(|b| {
                        div()
                            .text_color(p.fg_secondary)
                            .child(SelectableText::new("stash-branch", format!("on {b}")))
                    }))
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .text_color(p.fg_muted)
                            .child(SelectableText::new("stash-date", format_date(stash.time))),
                    ),
            )
            .into_any_element()
    }

    fn file_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let Some(changes) = self.detail.changes.clone() else {
            return note("reading changes…", p.fg_muted);
        };
        if changes.is_empty() {
            return note("No file changes.", p.fg_muted);
        }
        let rows = changes.into_iter().enumerate().map(|(i, change)| {
            let (mark, color) = match change.kind {
                ChangeKind::Added => ("+", p.success),
                ChangeKind::Deleted => ("-", p.danger),
                ChangeKind::Modified => ("~", p.info),
                ChangeKind::Renamed { .. } => (">", p.warning),
            };
            let selected = self.detail.file.as_deref() == Some(change.path.as_str());
            let (dir, name) = match change.path.rfind('/') {
                Some(at) => change.path.split_at(at + 1),
                None => ("", change.path.as_str()),
            };
            let (dir, name) = (dir.to_owned(), name.to_owned());
            let path = change.path.clone();
            let tip = SharedString::from(match &change.kind {
                ChangeKind::Renamed { from } => format!("{}\nrenamed from {from}", change.path),
                _ => change.path.clone(),
            });
            h_flex()
                .id(("file", i))
                .test_support()
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                })
                .h(px(FILE_ROW_H))
                .flex_none()
                .px(px(space::SP_5))
                .gap(px(space::SP_4))
                .font_family(CODE_FONT)
                .text_size(px(text::FS_11))
                .when(selected, |r| r.bg(p.bg_selected))
                .when(!selected, |r| r.hover(|r| r.bg(p.bg_hover)))
                .on_click(cx.listener(move |tab, _, _, cx| tab.select_file(path.clone(), cx)))
                .child(div().w(px(8.)).flex_none().text_color(color).child(mark))
                // The folders give way before the name does: a long path
                // shortens its directory and keeps the file name whole.
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_shrink(1.)
                                .min_w_0()
                                .text_color(p.fg_muted)
                                .truncate()
                                .child(SharedString::from(dir)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(color)
                                .child(SharedString::from(name)),
                        ),
                )
                .children(change.lines.map(|l| {
                    h_flex()
                        .flex_none()
                        .gap(px(space::SP_2))
                        .child(
                            div()
                                .text_color(p.success)
                                .child(SharedString::from(format!("+{}", l.added))),
                        )
                        .child(
                            div()
                                .text_color(p.danger)
                                .child(SharedString::from(format!("-{}", l.removed))),
                        )
                }))
        });
        v_flex()
            .id("files")
            .size_full()
            .overflow_y_scroll()
            .children(rows)
            .into_any_element()
    }

    fn diff_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        match &self.detail.diff {
            Some(Shown::Diff(state)) => Diff::new(state)
                .line_number(true)
                .soft_wrap(self.wrap)
                .into_any_element(),
            Some(Shown::Binary) => note("A binary file: there are no lines to show.", p.fg_muted),
            Some(Shown::Empty) => note("No changes to the text.", p.fg_muted),
            Some(Shown::Unreadable(why)) => {
                note(format!("This diff could not be shown: {why}"), p.danger)
            }
            None if self.detail.file.is_some() => note("reading the diff…", p.fg_muted),
            None => div().into_any_element(),
        }
    }
}

fn note(message: impl Into<SharedString>, color: Hsla) -> AnyElement {
    div()
        .p(px(space::SP_6))
        .text_size(px(text::FS_12))
        .text_color(color)
        .child(message.into())
        .into_any_element()
}
