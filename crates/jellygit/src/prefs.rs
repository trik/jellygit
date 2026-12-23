//! The Settings screen: three pages of rows, each a title, a line on what it
//! does, and its control at the right. Every change is applied to every tab
//! and saved at once.

use std::collections::HashMap;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::settings::{Density, DetailSide, FileView, Settings, Theme};
use jg_app::tokens::{radius, space, text};

use crate::app::JellyApp;
use crate::assets::Icon;
use crate::theme::{ActivePalette as _, CODE_FONT};
use crate::ui::{self, Title};

/// One page of the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    General,
    Appearance,
    Performance,
}

impl Page {
    const ALL: [Page; 3] = [Page::General, Page::Appearance, Page::Performance];

    fn label(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Appearance => "Appearance",
            Page::Performance => "Performance",
        }
    }
}

/// A typed field: how it reads the setting into text, and how it puts a
/// value it can parse back. Text that does not parse is simply not taken.
struct Field {
    key: &'static str,
    read: fn(&Settings) -> String,
    write: fn(&mut Settings, &str) -> bool,
}

const FIELDS: [Field; 6] = [
    Field {
        key: "initial-branch",
        read: |s| s.initial_branch.clone(),
        write: |s, t| {
            s.initial_branch = t.to_owned();
            true
        },
    },
    Field {
        key: "diff-context",
        read: |s| s.options.diff_context.to_string(),
        write: |s, t| t.trim().parse().map(|n| s.options.diff_context = n).is_ok(),
    },
    Field {
        key: "conflict-context",
        read: |s| s.conflict_context.to_string(),
        write: |s, t| t.trim().parse().map(|n| s.conflict_context = n).is_ok(),
    },
    Field {
        key: "history-limit",
        read: |s| s.history_limit.to_string(),
        write: |s, t| t.trim().parse().map(|n| s.history_limit = n).is_ok(),
    },
    Field {
        key: "countable-mb",
        read: |s| (s.options.countable_bytes >> 20).to_string(),
        write: |s, t| {
            t.trim()
                .parse::<u64>()
                .map(|mb| s.options.countable_bytes = mb << 20)
                .is_ok()
        },
    },
    Field {
        key: "countable-untracked",
        read: |s| s.options.countable_untracked.to_string(),
        write: |s, t| {
            t.trim()
                .parse()
                .map(|n| s.options.countable_untracked = n)
                .is_ok()
        },
    },
];

/// The screen's own state: which page, and the text fields once made.
#[derive(Default)]
pub struct Prefs {
    pub page: Page,
    fields: HashMap<&'static str, Entity<InputState>>,
}

impl JellyApp {
    /// Change the settings with `change`, and if anything changed, put it in
    /// force everywhere and save it.
    pub fn set(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let old = self.settings.clone();
        change(&mut self.settings);
        if self.settings == old {
            return;
        }
        if self.saves {
            self.settings.save();
        }
        if self.settings.theme != old.theme {
            crate::theme::apply(self.settings.theme, cx);
        }
        let new = self.settings.clone();
        for tab in &self.tabs {
            tab.update(cx, |t, cx| t.apply_settings(&old, &new, cx));
        }
        cx.notify();
    }

    /// The text field for `key`, made the first time it is drawn.
    fn field(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(f) = self.prefs.fields.get(key) {
            return f.clone();
        }
        let field = FIELDS.iter().find(|f| f.key == key).expect("a known field");
        let value = (field.read)(&self.settings);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        let write = field.write;
        self.subscriptions.push(
            cx.subscribe_in(&input, window, move |app, input, e, _, cx| {
                if matches!(e, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    // Parsed against a copy first: what does not parse is not
                    // taken, and leaves the setting as it was.
                    let mut tried = app.settings.clone();
                    if write(&mut tried, &text) {
                        app.set(|s| *s = tried, cx);
                    }
                }
            }),
        );
        self.prefs.fields.insert(key, input.clone());
        input
    }

    pub fn settings_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let page = self.prefs.page;
        let pages =
            v_flex()
                .p(px(space::SP_3))
                .gap(px(space::SP_1))
                .children(Page::ALL.into_iter().map(|pg| {
                    let on = pg == page;
                    div()
                        .id(SharedString::from(format!("page-{}", pg.label())))
                        .cursor_pointer()
                        .test_support()
                        .px(px(space::SP_5))
                        .py(px(space::SP_3))
                        .rounded(px(f32::from(radius::SM)))
                        .text_color(if on { p.fg_primary } else { p.fg_secondary })
                        .when(on, |r| r.bg(p.bg_selected).font_weight(FontWeight::MEDIUM))
                        .when(!on, |r| r.hover(|r| r.bg(p.bg_hover)))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.prefs.page = pg;
                            cx.notify();
                        }))
                        .child(pg.label())
                }));
        let rows: Vec<AnyElement> = match page {
            Page::General => self.general(window, cx),
            Page::Appearance => self.appearance(cx),
            Page::Performance => self.performance(window, cx),
        };
        let body = v_flex()
            .id("settings-rows")
            .size_full()
            .overflow_y_scroll()
            .px(px(space::SP_6))
            .children(rows);
        h_flex()
            .size_full()
            .p(px(space::SP_4))
            .gap(px(space::SP_4))
            .items_start()
            .child(
                div().w(px(200.)).h_full().flex_none().child(ui::panel(
                    Title::Label("Settings".into()),
                    Button::new("settings-close")
                        .cursor_pointer()
                        .ghost()
                        .xsmall()
                        .icon(Icon::X.kit())
                        .tooltip("Close settings  ·  Esc")
                        .on_click(cx.listener(|app, _, _, cx| app.show(None, cx))),
                    pages,
                    cx,
                )),
            )
            .child(div().flex_1().h_full().min_w_0().child(ui::panel(
                Title::Label(page.label().into()),
                div(),
                body,
                cx,
            )))
            .into_any_element()
    }

    fn general(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = self.settings.clone();
        vec![
            row(
                "Ask how to reconcile a pull",
                "A branch that has moved on both sides cannot be fast-forwarded. Off always rebases instead of asking.",
                self.toggle("pull-asks", s.pull_asks, |s, on| s.pull_asks = on, cx),
                cx,
            ),
            row(
                "Clone submodules",
                "When cloning a repository, clone the submodules it records too, and theirs. Can also be changed on the Clone screen.",
                self.toggle(
                    "clone-submodules-setting",
                    s.clone_submodules,
                    |s, on| s.clone_submodules = on,
                    cx,
                ),
                cx,
            ),
            row(
                "First branch of a new repository",
                "What `main` is called when jellygit creates a repository. Cleared, git decides — out of its own `init.defaultBranch`.",
                self.text_field("initial-branch", 140., window, cx),
                cx,
            ),
            row(
                "Prune on fetch",
                "Also drop remote branches that have been deleted on the remote. git does not, by default.",
                self.toggle(
                    "fetch-prunes",
                    s.options.fetch_prunes,
                    |s, on| s.options.fetch_prunes = on,
                    cx,
                ),
                cx,
            ),
            row(
                "Context lines in a diff",
                "Unchanged lines kept either side of each change. git uses 3.",
                self.text_field("diff-context", 90., window, cx),
                cx,
            ),
            row(
                "Context lines around a conflict",
                "How much of the file to show around each conflict on the Conflicts screen.",
                self.text_field("conflict-context", 90., window, cx),
                cx,
            ),
            row(
                "Conflict view",
                "Which of the two opens first. Side by side shows each conflict on its own; inline shows the whole file with the conflicts tinted in place.",
                self.choice(
                    "conflict-view",
                    [
                        ("Side by side", s.conflict_view == FileView::SideBySide),
                        ("Inline", s.conflict_view == FileView::Inline),
                    ],
                    |s, i| {
                        s.conflict_view = if i == 0 {
                            FileView::SideBySide
                        } else {
                            FileView::Inline
                        }
                    },
                    cx,
                ),
                cx,
            ),
        ]
    }

    fn appearance(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = *cx.palette();
        let s = self.settings.clone();
        let swatches = h_flex()
            .gap(px(space::SP_2))
            .children(p.lanes.all().iter().map(|c| {
                div()
                    .size(px(22.))
                    .rounded(px(f32::from(radius::SM)))
                    .bg(*c)
            }));
        vec![
            row(
                "Theme",
                "Also on the toolbar, where it is one click away from anywhere.",
                self.choice(
                    "theme",
                    [
                        ("Light", s.theme == Theme::Light),
                        ("Dark", s.theme == Theme::Dark),
                    ],
                    |s, i| s.theme = if i == 0 { Theme::Light } else { Theme::Dark },
                    cx,
                ),
                cx,
            ),
            row(
                "Graph row height",
                "28 px is the design system's density. 34 px is easier to hit with a trackpad.",
                self.choice(
                    "density",
                    [
                        ("28 px", s.density == Density::Compact),
                        ("34 px", s.density == Density::Comfortable),
                    ],
                    |s, i| {
                        s.density = if i == 0 {
                            Density::Compact
                        } else {
                            Density::Comfortable
                        }
                    },
                    cx,
                ),
                cx,
            ),
            row(
                "Commit detail",
                "Where the selected commit opens beside the history. Right is what the design asks for and suits a wide window; below suits a tall one.",
                self.choice(
                    "detail-side",
                    [
                        ("Right", s.detail_side == DetailSide::Right),
                        ("Below", s.detail_side == DetailSide::Bottom),
                    ],
                    |s, i| {
                        s.detail_side = if i == 0 {
                            DetailSide::Right
                        } else {
                            DetailSide::Bottom
                        }
                    },
                    cx,
                ),
                cx,
            ),
            row("Lane palette", "", swatches.into_any_element(), cx),
        ]
    }

    fn performance(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = *cx.palette();
        let s = self.settings.clone();
        let watch_error = self
            .tabs
            .get(self.current)
            .and_then(|t| t.read(cx).watch_error.clone());
        let mut rows = vec![
            row(
                "History window",
                "How many commits are read. Bounds the work on a repository far larger than the one being looked at; takes effect on the next refresh.",
                self.text_field("history-limit", 90., window, cx),
                cx,
            ),
            row(
                "Watch the repository for changes",
                "Refreshes on its own when a file changes or a branch moves, so an edit made in another window or a commit made in a terminal shows up without pressing Refresh. Off falls back to the Refresh button.",
                self.toggle("watch-files", s.watch_files, |s, on| s.watch_files = on, cx),
                cx,
            ),
        ];
        if let Some(why) = watch_error.filter(|_| s.watch_files) {
            rows.push(
                div()
                    .py(px(space::SP_3))
                    .text_size(px(text::FS_11))
                    .text_color(p.warning)
                    .child(SharedString::from(format!(
                        "Not watching this repository — {why}"
                    )))
                    .into_any_element(),
            );
        }
        rows.extend([
            row(
                "List untracked directories file by file",
                "Off reports an untracked directory as one entry, which is faster on a repository with a large untracked tree — but its files cannot then be staged one at a time.",
                self.toggle("untracked-all", s.options.untracked_all, |s, on| s.options.untracked_all = on, cx),
                cx,
            ),
            row(
                "Count lines in files up to (MB)",
                "A file larger than this is listed without its +/− count rather than read on every refresh.",
                self.text_field("countable-mb", 90., window, cx),
                cx,
            ),
            row(
                "Count at most this many untracked files",
                "Past this, untracked files are listed without counts. A list that long is not being read row by row.",
                self.text_field("countable-untracked", 90., window, cx),
                cx,
            ),
        ]);
        rows
    }

    fn toggle(
        &self,
        id: &'static str,
        on: bool,
        set: fn(&mut Settings, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Switch::new(id)
            .cursor_pointer()
            .checked(on)
            .on_click(cx.listener(move |app, checked: &bool, _, cx| {
                let checked = *checked;
                app.set(|s| set(s, checked), cx);
            }))
            .into_any_element()
    }

    /// Two choices side by side, the one in force picked out.
    fn choice(
        &self,
        id: &'static str,
        options: [(&'static str, bool); 2],
        set: fn(&mut Settings, usize),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .gap(px(space::SP_1))
            .children(options.into_iter().enumerate().map(|(i, (label, on))| {
                let b = Button::new(SharedString::from(format!("{id}-{i}")))
                    .cursor_pointer()
                    .small()
                    .label(label);
                (if on { b.primary() } else { b.ghost() })
                    .on_click(cx.listener(move |app, _, _, cx| app.set(|s| set(s, i), cx)))
            }))
            .into_any_element()
    }

    fn text_field(
        &mut self,
        key: &'static str,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.field(key, window, cx);
        div()
            .id(key)
            .test_support()
            .w(px(width))
            .font_family(CODE_FONT)
            .child(Input::new(&input))
            .into_any_element()
    }
}

/// A row: the title and what it does at the left, the control at the right.
fn row(title: &'static str, hint: &'static str, control: AnyElement, cx: &App) -> AnyElement {
    let p = cx.palette();
    h_flex()
        .py(px(space::SP_4))
        .gap(px(space::SP_6))
        .border_b_1()
        .border_color(p.border_subtle)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(space::SP_1))
                .child(div().text_size(px(text::FS_13)).child(title))
                .when(!hint.is_empty(), |c| {
                    c.child(
                        div()
                            .text_size(px(text::FS_12))
                            .text_color(p.fg_secondary)
                            .child(hint),
                    )
                }),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}
