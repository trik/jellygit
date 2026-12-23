//! The Conflicts screen: what a stopped merge, rebase, cherry-pick or revert
//! left, and the choice of side for each conflict.
//!
//! The state and its rules — the answer per hunk, the two views built from
//! them, stepping between conflicts — are `jg_app::conflicts`. This is how GPUI
//! draws them and the writes they send.

use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::changes::split_path;
use jg_app::conflicts::{Action, follow};
use jg_app::settings::FileView;
use jg_app::tokens::{radius, space, text};
use jg_app::worker::{Request, Write};
use jg_git::{Block, ObjectId, Operation, Origin, Take};

use crate::assets::Icon;
use crate::tab::Tab;
use crate::theme::{ActivePalette as _, CODE_FONT};
use crate::ui::Off as _;
use crate::ui::{self, Title};
use crate::work::View;

const ROW_H: f32 = 26.0;
/// The conflicted-file list, at the design system's width.
const LIST_W: f32 = 300.0;
const LINE_H: f32 = 18.0;
const GUTTER_W: f32 = 46.0;

impl Tab {
    /// Act on what the screen asked for.
    pub fn conflict_action(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::Select(path) => self.worker.send(Request::Conflict(path)),
            Action::Resolve { path, takes } => {
                // The parse the answers were chosen against goes with them.
                if let Some(Some(file)) = self.conflicts.file.clone() {
                    self.write(
                        Write::Resolve {
                            path,
                            file: Box::new(file),
                            takes,
                        },
                        cx,
                    );
                }
            }
            Action::TakeFile { path, take } => self.write(Write::TakeFile { path, take }, cx),
            Action::TakeSubmodule { path, commit } => {
                self.write(Write::TakeSubmodule { path, commit }, cx)
            }
            Action::Abort => self.write(Write::Abort, cx),
            Action::Resume => self.write(Write::Resume, cx),
            Action::Refresh => self.worker.send(Request::Status),
        }
        cx.notify();
    }

    /// Put the user on the Conflicts screen when conflicts appear, and take
    /// them off it once the operation is over. After a whole batch of
    /// replies: the status and what is in progress arrive separately, and
    /// deciding on either alone would be half the picture.
    pub fn follow_the_conflicts(&mut self) {
        let conflicted = self.work.status.as_ref().is_some_and(|s| s.has_conflicts());
        let stopped = conflicted || self.in_progress.is_some();
        match follow(
            self.view == View::Conflicts,
            conflicted,
            self.was_conflicted,
            stopped,
        ) {
            Some(true) => self.view = View::Conflicts,
            Some(false) => self.view = View::History,
            None => {}
        }
        self.was_conflicted = conflicted;
    }

    /// Whether the Conflicts screen has anything on it: conflicts, or an
    /// operation stopped with all of them answered.
    pub fn stopped(&self) -> bool {
        self.in_progress.is_some() || self.work.status.as_ref().is_some_and(|s| s.has_conflicts())
    }

    pub fn conflicts_screen(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let Some(status) = self.work.status.clone() else {
            return note("reading the working tree…", p.fg_muted);
        };
        let conflicted: Vec<String> = status.conflicts().map(|e| e.path.clone()).collect();
        let banner = self.banner(conflicted.len(), cx);
        if conflicted.is_empty() && self.in_progress.is_none() {
            return note("Nothing is conflicted.", p.fg_muted);
        }
        v_flex()
            .size_full()
            .gap(px(space::SP_4))
            .children(banner)
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("conflicts-panes")
                        .child(
                            resizable_panel()
                                .size(px(LIST_W))
                                .child(self.conflicted_list(conflicted, cx)),
                        )
                        .child(
                            resizable_panel().child(
                                div()
                                    .size_full()
                                    .pl(px(space::SP_4))
                                    .child(self.hunks_panel(cx)),
                            ),
                        ),
                ),
            )
            .into_any_element()
    }

    /// What is stopped, and the way on or back.
    fn banner(&mut self, conflicted: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = *cx.palette();
        let state = self.in_progress.clone()?;
        let op = state.operation.label();
        let headline = match conflicted {
            0 => format!("{op} stopped — every conflict resolved"),
            1 => format!("{op} stopped — 1 file conflicts"),
            n => format!("{op} stopped — {n} files conflict"),
        };
        let progress = state
            .progress
            .map(|(applied, total)| format!("{applied} of {total}"));
        let detail = [state.incoming.clone(), progress]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" — ");
        let busy = self.busy;
        Some(
            h_flex()
                .flex_none()
                .h(px(46.))
                .px(px(space::SP_5))
                .gap(px(space::SP_5))
                .rounded(px(f32::from(radius::MD)))
                .bg(p.danger.opacity(0.12))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(SharedString::from(headline)),
                        )
                        .when(!detail.is_empty(), |c| {
                            c.child(
                                div()
                                    .font_family(CODE_FONT)
                                    .text_size(px(text::FS_11))
                                    .text_color(p.fg_secondary)
                                    .truncate()
                                    .child(SharedString::from(detail)),
                            )
                        }),
                )
                .child(
                    Button::new("abort")
                        .cursor_pointer()
                        .small()
                        .outline()
                        .icon(Icon::X.kit())
                        .label(format!("Abort {op}"))
                        .tooltip("Put the repository back as it was")
                        .off(busy)
                        .on_click(cx.listener(|t, _, _, cx| t.conflict_action(Action::Abort, cx))),
                )
                .child(
                    Button::new("resume")
                        .cursor_pointer()
                        .small()
                        .primary()
                        .icon(Icon::Check.kit())
                        .label(format!("Continue {op}"))
                        .when(conflicted > 0, |b| {
                            b.tooltip("Resolve every conflict first")
                        })
                        .off(conflicted > 0 || busy)
                        .on_click(cx.listener(|t, _, _, cx| t.conflict_action(Action::Resume, cx))),
                )
                .into_any_element(),
        )
    }

    fn conflicted_list(&mut self, paths: Vec<String>, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let selected = self.conflicts.selected.clone();
        let rows = paths.iter().enumerate().map(|(i, path)| {
            let (dir, name) = split_path(path);
            let (dir, name, path) = (dir.to_owned(), name.to_owned(), path.clone());
            let on = selected.as_deref() == Some(path.as_str());
            h_flex()
                .id(("conflicted", i))
                .test_support()
                .h(px(ROW_H))
                .w_full()
                .flex_none()
                .px(px(space::SP_5))
                .gap(px(space::SP_4))
                .font_family(CODE_FONT)
                .text_size(px(text::FS_12))
                .when(on, |r| r.bg(p.bg_selected))
                .when(!on, |r| r.hover(|r| r.bg(p.bg_hover)))
                .on_click(cx.listener(move |t, _, _, cx| {
                    if t.conflicts.selected.as_deref() != Some(path.as_str()) {
                        let action = t.conflicts.select(&path);
                        t.conflict_action(action, cx);
                    }
                }))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.danger)
                        .child("U"),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_shrink(1.)
                                .min_w_0()
                                .truncate()
                                .text_color(p.fg_muted)
                                .child(SharedString::from(dir)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(p.fg_primary)
                                .child(SharedString::from(name)),
                        ),
                )
        });
        let refresh = ui::icon_button("refresh-conflicts", Icon::Refresh, cx)
            .test_support()
            .on_click(cx.listener(|t, _, _, cx| t.conflict_action(Action::Refresh, cx)));
        let body = v_flex()
            .id("conflicted-files")
            .size_full()
            .overflow_y_scroll()
            .children(rows);
        ui::panel(
            Title::Label(format!("Conflicted files · {}", paths.len()).into()),
            refresh,
            body,
            cx,
        )
        .into_any_element()
    }

    fn hunks_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let Some(path) = self.conflicts.selected.clone() else {
            return ui::panel(
                Title::Label("Conflict".into()),
                div(),
                note("Pick a file to resolve it.", p.fg_muted),
                cx,
            )
            .into_any_element();
        };
        let title = Title::Path(path.clone().into());
        match &self.conflicts.file {
            None => ui::panel(title, div(), note("reading the conflict…", p.fg_muted), cx)
                .into_any_element(),
            Some(None) => match self.conflicts.submodule.clone() {
                Some(sub) => self.submodule_panel(path, sub, cx),
                None => self.whole_file_panel(path, cx),
            },
            Some(Some(_)) => {
                let busy = self.busy;
                let total = self.conflicts.takes.len();
                let answered = self.conflicts.answered();
                let inline = self.conflicts.layout == FileView::Inline;
                let switch = |label: &'static str, view: FileView, cx: &mut Context<Self>| {
                    let on = (view == FileView::Inline) == inline;
                    let b = Button::new(SharedString::from(format!("view-{label}")))
                        .cursor_pointer()
                        .small()
                        .label(label);
                    (if on { b.primary() } else { b.ghost() }).on_click(cx.listener(
                        move |t, _, _, cx| {
                            t.conflicts.layout = view;
                            if view == FileView::Inline {
                                t.conflicts.scroll_to = t
                                    .conflicts
                                    .rendered
                                    .starts
                                    .get(t.conflicts.current)
                                    .copied();
                            }
                            cx.notify();
                        },
                    ))
                };
                let take_all =
                    |id: &'static str, label: &'static str, take: Take, cx: &mut Context<Self>| {
                        Button::new(id)
                            .cursor_pointer()
                            .small()
                            .outline()
                            .label(label)
                            .off(busy)
                            .on_click(cx.listener(move |t, _, _, cx| {
                                if let Some(action) = t.conflicts.take_all(take) {
                                    t.conflict_action(action, cx);
                                }
                            }))
                    };
                let actions = h_flex()
                    .gap(px(space::SP_3))
                    .child(take_all(
                        "take-all-theirs",
                        "Take all theirs",
                        Take::Theirs,
                        cx,
                    ))
                    .child(take_all("take-all-ours", "Take all ours", Take::Ours, cx))
                    .child(switch("Side by side", FileView::SideBySide, cx))
                    .child(switch("Inline", FileView::Inline, cx))
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .text_size(px(text::FS_11))
                            .text_color(if answered == total {
                                p.success
                            } else {
                                p.fg_muted
                            })
                            .child(SharedString::from(format!("{answered} / {total} hunks"))),
                    );
                let body = if inline {
                    self.inline_view(path.clone(), cx)
                } else {
                    self.side_by_side(path.clone(), cx)
                };
                ui::panel(title, actions, body, cx).into_any_element()
            }
        }
    }

    fn take(&mut self, path: &str, n: usize, take: Take, cx: &mut Context<Self>) {
        let action = self.conflicts.take(path, n, take);
        self.conflict_action(action, cx);
    }

    fn side_by_side(&mut self, path: String, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let Some(Some(file)) = self.conflicts.file.clone() else {
            return div().into_any_element();
        };
        let hunks: Vec<jg_git::Hunk> = file.hunks().cloned().collect();
        let busy = self.busy;
        let blocks = self.conflicts.rendered.blocks.clone();
        let mut out: Vec<AnyElement> = Vec::new();
        for block in blocks {
            match block {
                Block::Context(lines) => out.push(
                    v_flex()
                        .pl(px(space::SP_4))
                        .font_family(CODE_FONT)
                        .text_size(px(text::FS_12))
                        .text_color(p.diff_ctx_fg)
                        .children(
                            lines
                                .into_iter()
                                .map(|l| SharedString::from(l.trim_end_matches('\r').to_owned())),
                        )
                        .into_any_element(),
                ),
                Block::Elision(n) => out.push(
                    div()
                        .pl(px(space::SP_4))
                        .py(px(space::SP_2))
                        .font_family(CODE_FONT)
                        .text_size(px(text::FS_11))
                        .text_color(p.fg_muted)
                        .child(SharedString::from(format!("··· {n} unchanged lines")))
                        .into_any_element(),
                ),
                Block::Conflict(n) => {
                    let Some(hunk) = hunks.get(n) else { continue };
                    let taken = self.conflicts.takes.get(n).copied().flatten();
                    let took = match taken {
                        Some(Take::Ours) => Some("took ours"),
                        Some(Take::Theirs) => Some("took theirs"),
                        Some(Take::Both) => Some("took both"),
                        None => None,
                    };
                    let side =
                        |which: Take, label: &str, lines: &[String], cx: &mut Context<Self>| {
                            let ours = which == Take::Ours;
                            let (bg, tone) = if ours {
                                (p.diff_add_bg, p.success)
                            } else {
                                (p.diff_del_bg, p.danger)
                            };
                            let other = matches!(
                                (taken, which),
                                (Some(Take::Ours), Take::Theirs) | (Some(Take::Theirs), Take::Ours)
                            );
                            let picked = taken == Some(which) || taken == Some(Take::Both);
                            let path = path.clone();
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(space::SP_2))
                                .child(
                                    h_flex()
                                        .text_size(px(text::FS_11))
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_color(tone)
                                                .child(SharedString::from(label.to_owned())),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "take-{}-{n}",
                                                if ours { "ours" } else { "theirs" }
                                            )))
                                            .cursor_pointer()
                                            .ghost()
                                            .small()
                                            .label(if ours { "Take ours" } else { "Take theirs" })
                                            .off(busy)
                                            .on_click(cx.listener(move |t, _, _, cx| {
                                                t.take(&path, n, which, cx)
                                            })),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .min_h(px(LINE_H + space::SP_3))
                                        .p(px(space::SP_2))
                                        .rounded(px(f32::from(radius::SM)))
                                        .bg(if other { p.bg_sunken } else { bg })
                                        .when(picked, |b| b.border_1().border_color(tone))
                                        .font_family(CODE_FONT)
                                        .text_size(px(text::FS_12))
                                        .text_color(if other { p.fg_muted } else { p.fg_primary })
                                        .children(lines.iter().map(|l| {
                                            SharedString::from(l.trim_end_matches('\r').to_owned())
                                        })),
                                )
                        };
                    let both_path = path.clone();
                    out.push(
                        v_flex()
                            .my(px(space::SP_3))
                            .p(px(space::SP_4))
                            .gap(px(space::SP_3))
                            .rounded(px(f32::from(radius::MD)))
                            .border_1()
                            .border_color(p.border_subtle)
                            .child(
                                h_flex()
                                    .gap(px(space::SP_4))
                                    .text_size(px(text::FS_12))
                                    .child(
                                        div()
                                            .text_color(p.fg_muted)
                                            .child(SharedString::from(format!("Hunk {}", n + 1))),
                                    )
                                    .children(took.map(|t| {
                                        div()
                                            .text_color(p.success)
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(t)
                                    }))
                                    .child(div().flex_1())
                                    .child(
                                        Button::new(("take-both", n))
                                            .cursor_pointer()
                                            .ghost()
                                            .small()
                                            .label("Take both")
                                            .off(busy)
                                            .on_click(cx.listener(move |t, _, _, cx| {
                                                t.take(&both_path, n, Take::Both, cx)
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_start()
                                    .gap(px(space::SP_3))
                                    .child(side(Take::Ours, &hunk.ours_label, &hunk.ours, cx))
                                    .child(side(
                                        Take::Theirs,
                                        &hunk.theirs_label,
                                        &hunk.theirs,
                                        cx,
                                    )),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        v_flex()
            .id("conflict-hunks")
            .size_full()
            .p(px(space::SP_4))
            .overflow_y_scroll()
            .children(out)
            .into_any_element()
    }

    fn inline_view(&mut self, path: String, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let total = self.conflicts.rendered.starts.len();
        let busy = self.busy;
        if let Some(row) = self.conflicts.scroll_to.take() {
            // A two-row lead-in, so the conflict is not jammed against the top.
            self.conflict_scroll
                .scroll_to_item(row.saturating_sub(2), ScrollStrategy::Top);
        }
        let label: SharedString = if total == 0 {
            "no conflicts left".into()
        } else {
            format!("conflict {} of {total}", self.conflicts.current + 1).into()
        };
        let step = |id: &'static str,
                    glyph: &'static str,
                    tip: &'static str,
                    by: isize,
                    cx: &mut Context<Self>| {
            Button::new(id)
                .cursor_pointer()
                .ghost()
                .small()
                .label(glyph)
                .tooltip(tip)
                .off(total < 2)
                .on_click(cx.listener(move |t, _, _, cx| {
                    t.conflicts.step(by);
                    cx.notify();
                }))
        };
        let take = |id: &'static str, label: &'static str, which: Take, cx: &mut Context<Self>| {
            let path = path.clone();
            Button::new(id)
                .cursor_pointer()
                .small()
                .outline()
                .label(label)
                .off(busy || total == 0)
                .on_click(cx.listener(move |t, _, _, cx| {
                    let n = t.conflicts.current;
                    t.take(&path, n, which, cx);
                }))
        };
        let navigator = h_flex()
            .flex_none()
            .px(px(space::SP_4))
            .py(px(space::SP_3))
            .gap(px(space::SP_3))
            .border_b_1()
            .border_color(p.border_subtle)
            .child(step("conflict-up", "↑", "Previous conflict", -1, cx))
            .child(step("conflict-down", "↓", "Next conflict", 1, cx))
            .child(
                div()
                    .text_size(px(text::FS_11))
                    .text_color(p.fg_muted)
                    .child(label),
            )
            .child(div().flex_1())
            .child(take("inline-ours", "Take ours", Take::Ours, cx))
            .child(take("inline-theirs", "Take theirs", Take::Theirs, cx))
            .child(take("inline-both", "Take both", Take::Both, cx));
        let count = self.conflicts.rendered.inline.len();
        let list = uniform_list("conflict-inline", count, cx.processor(Self::inline_rows))
            .track_scroll(&self.conflict_scroll)
            .size_full();
        v_flex()
            .size_full()
            .child(navigator)
            .child(div().flex_1().min_h_0().child(list))
            .into_any_element()
    }

    fn inline_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = *cx.palette();
        let current = self.conflicts.current;
        range
            .filter_map(|i| {
                let line = self.conflicts.rendered.inline.get(i)?.clone();
                let (fill, fg) = match line.origin {
                    Origin::Context => (None, p.diff_ctx_fg),
                    Origin::Ours => (Some(p.diff_add_bg), p.diff_add_fg),
                    Origin::Theirs => (Some(p.diff_del_bg), p.diff_del_fg),
                    Origin::Base => (Some(p.bg_sunken), p.fg_muted),
                };
                let stripe = line.conflict.map(|c| {
                    if line.resolved {
                        p.success
                    } else if c == current {
                        p.accent
                    } else {
                        p.danger
                    }
                });
                Some(
                    h_flex()
                        .id(("inline", i))
                        .h(px(LINE_H))
                        .w_full()
                        .font_family(CODE_FONT)
                        .text_size(px(text::FS_12))
                        .when_some(fill, |r, f| r.bg(f))
                        .when_some(line.conflict, |r, c| {
                            r.on_click(cx.listener(move |t, _, _, cx| {
                                t.conflicts.current = c;
                                cx.notify();
                            }))
                        })
                        .child(
                            div()
                                .w(px(3.))
                                .h_full()
                                .flex_none()
                                .when_some(stripe, |s, c| s.bg(c)),
                        )
                        .child(
                            div()
                                .w(px(GUTTER_W))
                                .flex_none()
                                .flex()
                                .justify_end()
                                .pr(px(space::SP_4))
                                .text_color(p.fg_muted)
                                .child(SharedString::from((i + 1).to_string())),
                        )
                        .child(div().text_color(fg).child(SharedString::from(
                            line.text.trim_end_matches('\r').to_owned(),
                        )))
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// A conflicted file with no markers: binary, or one side removed it.
    fn whole_file_panel(&mut self, path: String, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let busy = self.busy;
        let take = |id: &'static str, label: &'static str, take: Take, cx: &mut Context<Self>| {
            let path = path.clone();
            Button::new(id)
                .cursor_pointer()
                .small()
                .outline()
                .label(label)
                .off(busy)
                .on_click(cx.listener(move |t, _, _, cx| {
                    t.conflict_action(
                        Action::TakeFile {
                            path: path.clone(),
                            take,
                        },
                        cx,
                    )
                }))
        };
        let body = v_flex()
            .p(px(space::SP_6))
            .gap(px(space::SP_5))
            .child(
                div()
                    .text_size(px(text::FS_12))
                    .text_color(p.fg_secondary)
                    .child("No conflict markers to choose between — this is a binary file, or one side removed it. Take a whole side."),
            )
            .child(
                h_flex()
                    .gap(px(space::SP_4))
                    .child(take("take-file-ours", "Take ours", Take::Ours, cx))
                    .child(take("take-file-theirs", "Take theirs", Take::Theirs, cx)),
            );
        ui::panel(Title::Path(path.clone().into()), div(), body, cx).into_any_element()
    }

    /// A submodule both sides moved: answered by picking the commit it should
    /// point at.
    fn submodule_panel(
        &mut self,
        path: String,
        sub: jg_git::SubmoduleConflict,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = *cx.palette();
        let busy = self.busy;
        let (ours_label, theirs_label) = match self.in_progress.as_ref().map(|s| s.operation) {
            Some(Operation::Rebase) => (
                "Upstream (being rebased onto)",
                "Your commit (being replayed)",
            ),
            Some(Operation::Merge) => ("This branch", "Being merged in"),
            _ => ("This branch", "Being applied"),
        };
        let short = |id: Option<ObjectId>| {
            id.map_or("deleted".to_owned(), |id| id.to_hex_with_len(7).to_string())
        };
        let row = |key: &'static str,
                   id: Option<ObjectId>,
                   label: &'static str,
                   cx: &mut Context<Self>| {
            let path = path.clone();
            h_flex()
                .gap(px(space::SP_5))
                .child(
                    Button::new(key)
                        .cursor_pointer()
                        .small()
                        .outline()
                        .label("Take")
                        .off(busy || id.is_none())
                        .on_click(cx.listener(move |t, _, _, cx| {
                            if let Some(commit) = id {
                                t.conflict_action(
                                    Action::TakeSubmodule {
                                        path: path.clone(),
                                        commit,
                                    },
                                    cx,
                                )
                            }
                        })),
                )
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(text::FS_12))
                        .child(SharedString::from(short(id))),
                )
                .child(
                    div()
                        .text_size(px(text::FS_12))
                        .text_color(p.fg_secondary)
                        .child(label),
                )
        };
        let inside = sub
            .checked_out
            .filter(|c| Some(*c) != sub.ours && Some(*c) != sub.theirs);
        let base = match sub.base {
            Some(b) => format!("Both started from {}.", short(Some(b))),
            None => "Each side added it on its own.".to_owned(),
        };
        let body = v_flex()
            .p(px(space::SP_6))
            .gap(px(space::SP_4))
            .child(
                div()
                    .text_size(px(text::FS_12))
                    .text_color(p.fg_secondary)
                    .child("Both sides moved this submodule to different commits. Pick the one it should point at."),
            )
            .child(row("take-sub-ours", sub.ours, ours_label, cx))
            .child(row("take-sub-theirs", sub.theirs, theirs_label, cx))
            .when_some(inside, |b, id| b.child(row("take-sub-inside", Some(id), "Checked out inside it now", cx)))
            .child(
                div()
                    .text_size(px(text::FS_11))
                    .text_color(p.fg_muted)
                    .child(SharedString::from(format!(
                        "{base} Taking one checks it out inside the submodule too, where it has been fetched."
                    ))),
            );
        ui::panel(
            Title::Path(path.clone().into()),
            div().text_size(px(text::FS_11)).child("submodule"),
            body,
            cx,
        )
        .into_any_element()
    }
}

fn note(message: &'static str, color: Hsla) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(text::FS_12))
        .text_color(color)
        .child(message)
        .into_any_element()
}

#[cfg(test)]
#[path = "conflicts_tests.rs"]
mod tests;
