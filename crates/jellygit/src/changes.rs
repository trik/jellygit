//! The Changes screen: the working tree, staged and not, the commit box, and
//! the selected file's diff with a button on each hunk and a tick on each
//! line that can be staged on its own.

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::diff::{
    Diff, DiffDecoration, DiffGutterMarker, DiffHunkSeparator, DiffLinePosition, DiffLineRange,
    DiffSide,
};
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::changes::{SUMMARY_BUDGET, Side, letter, split_path};
use jg_app::tokens::{radius, space, text};
use jg_git::{FileStatus, Patch, PatchLineKind, StatusEntry};

use crate::assets::Icon;
use crate::tab::Tab;
use crate::theme::{ActivePalette as _, CODE_FONT, Palette};
use crate::ui::Off as _;
use crate::ui::{self, Title};
use crate::work::{ListRow, WorkDiff, hunk_of};

actions!(changes, [CommitNow]);

/// Ctrl+Enter, while the Changes screen has focus.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        primary!("enter"),
        CommitNow,
        Some("Changes"),
    )]);
}

const ROW_H: f32 = 26.0;
/// The working-tree column, at the design system's width.
const COLUMN_W: f32 = 340.0;
/// Room for the commit box under the file lists.
const COMMIT_H: f32 = 230.0;
/// How many paths the discard dialog lists before saying how many more.
const LISTED: usize = 8;

impl Tab {
    pub fn changes_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        if self.work.status.is_none() {
            return note("Reading the working tree…", p.fg_muted);
        }
        let column = v_resizable("changes-column")
            .child(resizable_panel().child(self.working_tree(cx)))
            .child(
                resizable_panel().size(px(COMMIT_H)).child(
                    div()
                        .size_full()
                        .pt(px(space::SP_4))
                        .child(self.commit_box(window, cx)),
                ),
            );
        let screen = h_resizable("changes")
            .child(resizable_panel().size(px(COLUMN_W)).child(column))
            .child(
                resizable_panel().child(
                    div()
                        .size_full()
                        .pl(px(space::SP_4))
                        .child(self.work_diff(cx)),
                ),
            );
        // Ctrl+Enter commits from anywhere on the screen, the message box
        // included — which is where it is usually pressed.
        div()
            .size_full()
            .key_context("Changes")
            .on_action(cx.listener(|tab, _: &CommitNow, _, cx| tab.commit(cx)))
            .child(screen)
            .into_any_element()
    }

    fn working_tree(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let clean = self.work.status.as_ref().is_none_or(|s| s.is_clean());
        let busy = self.busy;
        let actions = h_flex()
            .gap(px(space::SP_2))
            .child(
                ui::icon_button("refresh-tree", Icon::Refresh, cx)
                    .test_support()
                    .on_click(
                        cx.listener(|tab, _, _, _| {
                            tab.worker.send(jg_app::worker::Request::Status)
                        }),
                    ),
            )
            .child(
                Button::new("stash")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .label("Stash")
                    .tooltip("Put the working tree aside for now")
                    .off(clean || busy)
                    .on_click(cx.listener(|tab, _, window, cx| tab.open_stash_dialog(window, cx))),
            );
        // One virtual list for both halves, so only the rows on screen are
        // built however many files there are.
        let list = uniform_list(
            "worktree",
            self.work.lists.len(),
            cx.processor(Self::list_rows),
        )
        .size_full();
        ui::panel(Title::Label("Working tree".into()), actions, list, cx).into_any_element()
    }

    fn list_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(status) = self.work.status.clone() else {
            return Vec::new();
        };
        range
            .map(|i| match self.work.lists.row(i) {
                ListRow::Heading(side) => self.heading(side, cx),
                ListRow::Nothing(_) => {
                    let p = cx.palette();
                    div()
                        .h(px(ROW_H))
                        .w_full()
                        .px(px(space::SP_5))
                        .flex()
                        .items_center()
                        .text_size(px(text::FS_12))
                        .text_color(p.fg_muted)
                        .child("Nothing here.")
                        .into_any_element()
                }
                ListRow::File(side, e) => {
                    let order = match side {
                        Side::Staged => self.work.lists.staged_paths.clone(),
                        Side::Unstaged => self.work.lists.unstaged_paths.clone(),
                    };
                    self.file_row(side, e, &status.entries[e], order, cx)
                }
            })
            .collect()
    }

    /// A half's heading: its name and count, and the button that moves all
    /// of it.
    fn heading(&mut self, side: Side, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let (title, verb, count) = match side {
            Side::Staged => ("Staged", "Unstage all", self.work.lists.staged.len()),
            Side::Unstaged => ("Unstaged", "Stage all", self.work.lists.unstaged.len()),
        };
        let busy = self.busy;
        // Only once there is more than one: a single file has its own
        // right-click, and a button always there would be clutter.
        let picked = match side {
            Side::Unstaged => {
                let order: Vec<&str> = self
                    .work
                    .lists
                    .unstaged_paths
                    .iter()
                    .map(String::as_str)
                    .collect();
                self.work.state.targets_on(side, &order)
            }
            Side::Staged => Vec::new(),
        };
        let discard = (picked.len() > 1).then(|| {
            let n = picked.len();
            div()
                .id("discard-picked")
                .test_support()
                .px(px(space::SP_3))
                .rounded(px(f32::from(radius::XS)))
                .font_weight(FontWeight::NORMAL)
                .when(!busy, |b| {
                    b.text_color(p.fg_secondary)
                        .cursor_pointer()
                        .hover(|b| b.bg(p.bg_hover).text_color(p.danger))
                        .on_click(
                            cx.listener(move |tab, _, _, cx| tab.ask_discard(picked.clone(), cx)),
                        )
                })
                .child(SharedString::from(format!("Discard {n}…")))
        });
        h_flex()
            .h(px(ROW_H))
            .w_full()
            .px(px(space::SP_5))
            .bg(p.bg_sunken)
            .text_size(px(text::FS_11))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.fg_muted)
            .child(div().flex_1().child(SharedString::from(format!(
                "{} · {count}",
                title.to_uppercase()
            ))))
            .children(discard)
            .child(
                div()
                    .id(SharedString::from(format!("all-{title}")))
                    .test_support()
                    .px(px(space::SP_3))
                    .rounded(px(f32::from(radius::XS)))
                    .font_weight(FontWeight::NORMAL)
                    .when(count > 0 && !busy, |b| {
                        b.text_color(p.fg_secondary)
                            .cursor_pointer()
                            .hover(|b| b.bg(p.bg_hover).text_color(p.fg_primary))
                            .on_click(cx.listener(move |tab, _, _, cx| {
                                let write = match side {
                                    Side::Staged => jg_app::worker::Write::UnstageAll,
                                    Side::Unstaged => jg_app::worker::Write::StageAll,
                                };
                                tab.write(write, cx);
                            }))
                    })
                    .child(verb),
            )
            .into_any_element()
    }

    fn file_row(
        &mut self,
        side: Side,
        i: usize,
        entry: &StatusEntry,
        order: Rc<Vec<String>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = *cx.palette();
        let path = entry.path.clone();
        let shown = self
            .work
            .state
            .selection
            .as_ref()
            .is_some_and(|s| s.side == side && s.path == path);
        // While several are picked out, they are what is highlighted.
        let selected = if self.work.state.has_marks_on(side) {
            self.work.state.is_marked(side, &path)
        } else {
            shown
        };
        let (dir, name) = split_path(&path);
        let (dir, name) = (dir.to_owned(), name.to_owned());
        let color = status_color(&p, entry, side);
        // A submodule's `+1 −1` is the two lines of its gitlink: what changed
        // is which commit is pinned, so the word goes where the count would.
        let lines = match (entry.submodule, side) {
            (Some(_), _) => None,
            (None, Side::Staged) => entry.index_lines,
            (None, Side::Unstaged) => entry.worktree_lines,
        };
        let is_submodule = entry.submodule.is_some();
        let tip = SharedString::from(file_tip(entry));
        let id = SharedString::from(format!("{}-{i}", side_key(side)));
        let busy = self.busy;
        let tab = cx.entity().downgrade();

        let checkbox = {
            let order = order.clone();
            let path = path.clone();
            div()
                .id(SharedString::from(format!("{id}-box")))
                .test_support()
                .size(px(13.))
                .flex_none()
                .rounded(px(f32::from(radius::XS)))
                .border_1()
                .border_color(if side == Side::Staged {
                    p.accent
                } else {
                    p.border_default
                })
                .when(side == Side::Staged, |b| {
                    b.bg(p.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::Check.el(10., p.accent_fg))
                })
                .when(!busy, |b| {
                    b.cursor_pointer()
                        .hover(|b| b.border_color(p.accent))
                        .on_click(cx.listener(move |tab, _, _, cx| {
                            cx.stop_propagation();
                            let order: Vec<&str> = order.iter().map(String::as_str).collect();
                            let targets = tab.work.state.targets(side, &order, &path);
                            tab.move_files(side, targets, cx);
                        }))
                })
        };

        h_flex()
            .id(id.clone())
            .test_support()
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            .h(px(ROW_H))
            .w_full()
            .flex_none()
            .px(px(space::SP_5))
            .gap(px(space::SP_4))
            .when(selected, |r| r.bg(p.bg_selected))
            .when(!selected, |r| r.hover(|r| r.bg(p.bg_hover)))
            .on_click(cx.listener({
                let order = order.clone();
                let path = path.clone();
                move |tab, e: &ClickEvent, _, cx| {
                    let m = e.modifiers();
                    let command = m.secondary(cx);
                    tab.click_file(side, &order, &path, m.shift, command, cx);
                }
            }))
            .child(checkbox)
            .child(
                div()
                    .w(px(12.))
                    .flex_none()
                    .font_family(CODE_FONT)
                    .text_size(px(text::FS_11))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(SharedString::from(letter(entry, side).to_string())),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .font_family(CODE_FONT)
                    .text_size(px(text::FS_12))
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
            .when(is_submodule, |r| {
                r.child(
                    div()
                        .flex_none()
                        .text_size(px(text::FS_11))
                        .text_color(p.fg_muted)
                        .child("submodule"),
                )
            })
            .children(lines.map(|l| {
                h_flex()
                    .flex_none()
                    .gap(px(space::SP_2))
                    .font_family(CODE_FONT)
                    .text_size(px(text::FS_11))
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
            .context_menu(move |menu, _, cx| {
                // What a right-click acts on: everything picked out, when this
                // is one of them, and otherwise just this file.
                let targets = tab
                    .upgrade()
                    .map(|t| {
                        let order: Vec<&str> = order.iter().map(String::as_str).collect();
                        t.read(cx).work.state.targets(side, &order, &path)
                    })
                    .unwrap_or_default();
                let n = targets.len();
                let what = if n == 1 {
                    "this file".to_owned()
                } else {
                    format!("{n} files")
                };
                let (verb, moved) = match side {
                    Side::Staged => (format!("Unstage {what}"), targets.clone()),
                    Side::Unstaged => (format!("Stage {what}"), targets.clone()),
                };
                let on_move = {
                    let tab = tab.clone();
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        if let Some(t) = tab.upgrade() {
                            t.update(cx, |t, cx| t.move_files(side, moved.clone(), cx));
                        }
                    }
                };
                let mut menu = menu.item(PopupMenuItem::new(verb).disabled(busy).on_click(on_move));
                if side == Side::Unstaged {
                    let tab = tab.clone();
                    menu = menu.separator().item(
                        PopupMenuItem::new(format!("Discard {what}…"))
                            .danger()
                            .disabled(busy)
                            .on_click(move |_, _, cx| {
                                if let Some(t) = tab.upgrade() {
                                    t.update(cx, |t, cx| t.ask_discard(targets.clone(), cx));
                                }
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    fn commit_box(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let (summary, body) = self.message_boxes(window, cx);
        if std::mem::take(&mut self.clear_boxes_later) {
            summary.update(cx, |i, cx| i.set_value("", window, cx));
            body.update(cx, |i, cx| i.set_value("", window, cx));
        }
        let blocked = self.commit_blocked();
        let staged = self.work.lists.staged.len();
        let typed = self.work.state.summary.chars().count();
        let amend = self.work.state.amend;
        let label = if amend {
            "Amend".to_owned()
        } else if staged == 1 {
            "Commit 1 file".to_owned()
        } else {
            format!("Commit {staged} files")
        };
        let inner = v_flex()
            .p(px(space::SP_5))
            .gap(px(space::SP_4))
            .child(
                div()
                    .id("summary")
                    .test_support()
                    .child(Input::new(&summary)),
            )
            .child(div().id("body").test_support().child(Textarea::new(&body)))
            .child(
                h_flex()
                    .gap(px(space::SP_5))
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .text_size(px(text::FS_11))
                            .text_color(if typed > SUMMARY_BUDGET {
                                p.warning
                            } else {
                                p.fg_muted
                            })
                            .child(SharedString::from(format!("{typed} / {SUMMARY_BUDGET}"))),
                    )
                    .child(
                        Checkbox::new("amend")
                            .cursor_pointer()
                            .label("Amend")
                            .tooltip(
                                "Replace the last commit instead of adding one. Rewrites \
                                 history: a commit already pushed will need a forced push.",
                            )
                            .checked(amend)
                            .on_click(cx.listener(|tab, checked: &bool, window, cx| {
                                tab.set_amend(*checked, window, cx)
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("commit")
                            .cursor_pointer()
                            .primary()
                            .label(label)
                            .off(blocked.is_some() || self.busy)
                            .on_click(cx.listener(|tab, _, _, cx| tab.commit(cx))),
                    ),
            )
            .children(blocked.map(|b| {
                div()
                    .text_size(px(text::FS_12))
                    .text_color(p.fg_muted)
                    .child(b.message())
            }));
        ui::panel(Title::Label("Commit".into()), div(), inner, cx).into_any_element()
    }

    fn work_diff(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let selection = self.work.state.selection.clone();
        let title = selection
            .as_ref()
            .map_or("Diff".to_owned(), |s| s.path.clone());
        let discard = selection
            .as_ref()
            .filter(|s| s.side == Side::Unstaged)
            .map(|s| {
                let path = s.path.clone();
                Button::new("discard")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .label("Discard…")
                    .off(self.busy)
                    .on_click(
                        cx.listener(move |tab, _, _, cx| tab.ask_discard(vec![path.clone()], cx)),
                    )
            });
        let facts = selection.as_ref().map(|s| {
            let side = match s.side {
                Side::Staged => "staged",
                Side::Unstaged => "not staged",
            };
            match self
                .work
                .state
                .patch
                .as_ref()
                .filter(|p| !p.hunks.is_empty())
            {
                Some(patch) => format!(
                    "{} · {side}",
                    jg_app::changes::plural(patch.hunks.len(), "hunk", "hunks")
                ),
                None => side.to_owned(),
            }
        });
        let body = match (&selection, &self.work.diff) {
            (None, _) => note("Pick a file to see what changed.", p.fg_muted),
            (Some(_), None) => note("reading the diff…", p.fg_muted),
            (Some(_), Some(WorkDiff::Binary)) => {
                note("A binary file: there are no lines to show.", p.fg_muted)
            }
            (Some(_), Some(WorkDiff::Empty)) => note("No changes to the text.", p.fg_muted),
            (Some(_), Some(WorkDiff::Unreadable(why))) => {
                note(format!("This diff could not be shown: {why}"), p.danger)
            }
            (Some(_), Some(WorkDiff::Whole(state))) => Diff::new(state)
                .line_number(true)
                .soft_wrap(self.wrap)
                .into_any_element(),
            (Some(selection), Some(WorkDiff::Hunks { state, files })) => {
                let patch = self.work.state.patch.clone().unwrap_or_default();
                self.hunks_view(state.clone(), files.clone(), &patch, selection.side, cx)
            }
        };
        ui::panel(
            match selection {
                Some(_) => Title::Path(title.into()),
                None => Title::Label(title.into()),
            },
            h_flex()
                .gap(px(space::SP_2))
                .children(facts.map(|f| {
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(text::FS_11))
                        .text_color(p.fg_muted)
                        .child(SharedString::from(f))
                }))
                .child(self.wrap_toggle(cx))
                .children(discard),
            body,
            cx,
        )
        .into_any_element()
    }

    /// A patch hunk by hunk: each hunk's header carries the button that moves
    /// it, and each changed line of a hunk that can be divided a tick that
    /// picks it out instead.
    fn hunks_view(
        &mut self,
        state: Entity<gpui_kit::component::diff::DiffState>,
        files: Vec<SharedString>,
        patch: &Patch,
        side: Side,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = *cx.palette();
        let picked = &self.work.state.picked;
        let n_picked = picked.len();
        let verb = match side {
            Side::Staged => "Unstage",
            Side::Unstaged => "Stage",
        };

        let mut markers = Vec::new();
        let mut decorations = Vec::new();
        let mut ticked: HashSet<SharedString> = HashSet::new();
        for (h, hunk) in patch.hunks.iter().enumerate() {
            if !hunk.divisible() {
                continue;
            }
            for (l, line) in hunk.lines.iter().enumerate() {
                let at = match line.kind {
                    PatchLineKind::Added => line.new.map(|n| (DiffSide::Modified, n)),
                    PatchLineKind::Removed => line.old.map(|n| (DiffSide::Original, n)),
                    _ => None,
                };
                let Some((side, number)) = at else { continue };
                let id = SharedString::from(format!("pick-{h}-{l}"));
                markers.push(
                    DiffGutterMarker::new(
                        id.clone(),
                        DiffLinePosition::new(files[h].clone(), side, number as usize),
                    )
                    .with_label(format!("Pick line {number}")),
                );
                if picked.has(h, l) {
                    ticked.insert(id);
                    decorations.push(
                        DiffDecoration::new(DiffLineRange::new(
                            files[h].clone(),
                            side,
                            number as usize,
                            number as usize,
                        ))
                        .with_background(p.accent_soft),
                    );
                }
            }
        }
        let headers: Rc<Vec<String>> = Rc::new(
            patch
                .hunks
                .iter()
                .map(|h| format!("@@ -{} +{} @@{}", h.old_start, h.new_start, h.section))
                .collect(),
        );
        let ticked = Rc::new(ticked);
        let busy = self.busy;
        let tab = cx.entity().downgrade();
        let tab2 = tab.clone();

        Diff::new(&state)
            .line_number(true)
            .soft_wrap(self.wrap)
            .hunk_separator(DiffHunkSeparator::Simple)
            .render_header(move |file, _, cx| {
                let p = cx.palette();
                let h = hunk_of(file.path()).unwrap_or_default();
                let label = if n_picked == 0 {
                    verb.to_owned()
                } else {
                    format!("{verb} {n_picked}")
                };
                let tab = tab.clone();
                h_flex()
                    .w_full()
                    .gap(px(space::SP_4))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(CODE_FONT)
                            .text_size(px(text::FS_11))
                            .text_color(p.fg_muted)
                            .child(SharedString::from(
                                headers.get(h).cloned().unwrap_or_default(),
                            )),
                    )
                    .child(
                        Button::new(("hunk", h))
                            .cursor_pointer()
                            .small()
                            .label(label)
                            .off(busy)
                            .on_click(move |_, _, cx| {
                                if let Some(t) = tab.upgrade() {
                                    t.update(cx, |t, cx| t.move_hunk(h, cx));
                                }
                            }),
                    )
            })
            .gutter_markers(markers)
            .render_gutter_marker(move |marker, _, cx| {
                let p = cx.palette();
                let on = ticked.contains(&SharedString::from(marker.id().to_string()));
                let pick = marker
                    .id()
                    .to_string()
                    .strip_prefix("pick-")
                    .and_then(|s| s.split_once('-'))
                    .and_then(|(h, l)| Some((h.parse::<usize>().ok()?, l.parse::<usize>().ok()?)));
                let tab = tab2.clone();
                div()
                    .id(marker.id().clone())
                    .test_support()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(f32::from(radius::XS)))
                    .cursor_pointer()
                    .hover(|b| b.bg(p.bg_hover))
                    .child(Icon::Check.el(
                        10.,
                        if on {
                            p.accent
                        } else {
                            p.fg_muted.opacity(0.5)
                        },
                    ))
                    .on_click(move |_, _, cx| {
                        if let (Some(t), Some((h, l))) = (tab.upgrade(), pick) {
                            t.update(cx, |t, cx| t.toggle_line(h, l, cx));
                        }
                    })
            })
            .decorations(decorations)
            .into_any_element()
    }

    /// The discard question, over the screen, while one is pending.
    pub fn discard_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = *cx.palette();
        let paths = self.work.state.pending_discard.clone()?;
        let more = paths.len().saturating_sub(LISTED);
        let card = ui::card("Discard changes?")
            .child(
                div()
                    .text_size(px(text::FS_12))
                    .text_color(p.fg_secondary)
                    .child("What is thrown away is not in any commit, and cannot be brought back."),
            )
            .child(
                v_flex()
                    .font_family(CODE_FONT)
                    .text_size(px(text::FS_12))
                    .children(
                        paths
                            .iter()
                            .take(LISTED)
                            .map(|p| SharedString::from(p.clone())),
                    )
                    .when(more > 0, |l| {
                        l.child(SharedString::from(format!("and {more} more")))
                    }),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(space::SP_4))
                    .child(
                        Button::new("discard-cancel")
                            .cursor_pointer()
                            .label("Cancel")
                            .on_click(cx.listener(|t, _, _, cx| t.answer_discard(false, cx))),
                    )
                    .child(
                        Button::new("discard-confirm")
                            .cursor_pointer()
                            .danger()
                            .label("Discard")
                            .on_click(cx.listener(|t, _, _, cx| t.answer_discard(true, cx))),
                    ),
            );
        Some(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx))
    }

    /// The stash dialog, while it is open.
    pub fn stash_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let stashing = self.work.stashing.as_ref()?;
        let message = stashing.message.clone()?;
        let (untracked, staged) = (stashing.untracked, stashing.staged);
        let card = ui::card("Stash changes")
            .child(
                div()
                    .id("stash-message")
                    .test_support()
                    .child(Input::new(&message)),
            )
            .child(
                Checkbox::new("stash-staged")
                    .cursor_pointer()
                    .label("Only what is staged")
                    .checked(staged)
                    .on_click(cx.listener(|t, c: &bool, _, cx| {
                        if let Some(s) = &mut t.work.stashing {
                            s.staged = *c;
                        }
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("stash-untracked")
                    .cursor_pointer()
                    .label("Take untracked files too")
                    .checked(untracked && !staged)
                    .off(staged)
                    .on_click(cx.listener(|t, c: &bool, _, cx| {
                        if let Some(s) = &mut t.work.stashing {
                            s.untracked = *c;
                        }
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(space::SP_4))
                    .child(
                        Button::new("stash-cancel")
                            .cursor_pointer()
                            .label("Cancel")
                            .on_click(cx.listener(|t, _, _, cx| t.answer_stash(false, cx))),
                    )
                    .child(
                        Button::new("stash-confirm")
                            .cursor_pointer()
                            .primary()
                            .label("Stash")
                            .on_click(cx.listener(|t, _, _, cx| t.answer_stash(true, cx))),
                    ),
            );
        Some(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx))
    }
}

fn side_key(side: Side) -> &'static str {
    match side {
        Side::Staged => "staged",
        Side::Unstaged => "unstaged",
    }
}

/// Colour for a status letter, from the semantic ramp: here a red genuinely
/// means "gone" rather than "error".
fn status_color(p: &Palette, entry: &StatusEntry, side: Side) -> Hsla {
    if entry.conflicted {
        return p.danger;
    }
    let status = match side {
        Side::Staged => entry.index,
        Side::Unstaged => entry.worktree,
    };
    match status {
        FileStatus::Added | FileStatus::Untracked => p.success,
        FileStatus::Deleted => p.danger,
        FileStatus::Renamed | FileStatus::Copied => p.info,
        _ => p.warning,
    }
}

fn note(message: impl Into<SharedString>, color: Hsla) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(text::FS_12))
        .text_color(color)
        .child(message.into())
        .into_any_element()
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;

/// A file row's tooltip: its whole path, where it was renamed from, and for a
/// submodule what a commit here would and would not carry.
fn file_tip(entry: &StatusEntry) -> String {
    match (&entry.from, entry.submodule) {
        (Some(from), _) => format!("{}\nrenamed from {from}", entry.path),
        // Committing records the pointer and nothing else: work left inside
        // is work this commit will not carry.
        (None, Some(sub)) => {
            let mut tip = format!("{}\nsubmodule", entry.path);
            if sub.commit_changed {
                tip.push_str("\nthe commit it is pinned at has moved");
            }
            if sub.modified {
                tip.push_str(
                    "\nit has modified files inside it, which this commit will not record",
                );
            }
            if sub.untracked {
                tip.push_str("\nit has untracked files inside it");
            }
            tip
        }
        (None, None) => entry.path.clone(),
    }
}
