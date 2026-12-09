//! The command palette, on Ctrl+K: everything jellygit can do, by name.
//!
//! How a query ranks the commands, and where the cursor is, are
//! `jg_app::commands`, shared with the egui app.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::commands::{Action, Command, Commands, Scoped, Screen, matching};
use jg_app::tokens::{radius, space, text};
use jg_git::Scope;

use crate::app::{AppScreen, JellyApp};
use crate::theme::{ActivePalette as _, CODE_FONT};
use crate::ui;
use crate::work::View;

actions!(palette, [PaletteUp, PaletteDown, PaletteRun, PaletteClose]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", PaletteUp, Some("Palette")),
        KeyBinding::new("down", PaletteDown, Some("Palette")),
        KeyBinding::new("enter", PaletteRun, Some("Palette")),
        KeyBinding::new("escape", PaletteClose, Some("Palette")),
    ]);
}

const PALETTE_W: f32 = 520.0;
const PALETTE_H: f32 = 320.0;
const ROW_H: f32 = 30.0;

/// The palette's own state: the shared cursor, and the query box.
#[derive(Default)]
pub struct Palette {
    pub commands: Commands,
    input: Option<Entity<InputState>>,
}

impl JellyApp {
    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette.commands.open();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Type a command"));
        self.subscriptions
            .push(cx.subscribe_in(&input, window, |app, input, e, _, cx| {
                if matches!(e, InputEvent::Change) {
                    app.palette.commands.query = input.read(cx).value().to_string();
                    app.palette.commands.at = 0;
                    cx.notify();
                }
            }));
        input.update(cx, |i, cx| i.focus(window, cx));
        self.palette.input = Some(input);
        cx.notify();
    }

    pub(crate) fn close_palette(&mut self, cx: &mut Context<Self>) {
        self.palette.commands.close();
        self.palette.input = None;
        cx.notify();
    }

    /// Everything that can be asked for, in the order it is offered before
    /// anything is typed.
    fn catalog(&self, cx: &App) -> Vec<Command> {
        let command = |label: &str,
                       group: &'static str,
                       shortcut: Option<&'static str>,
                       action: Action| Command {
            label: label.to_owned(),
            group,
            shortcut,
            action,
        };
        let mut out = vec![
            command("Fetch", "Remote", None, Action::Fetch),
            command("Pull", "Remote", None, Action::Pull),
            command("Push", "Remote", None, Action::Push),
            command("Push forced", "Remote", None, Action::PushForced),
            command("Refresh", "Repository", None, Action::Refresh),
            command("New branch…", "Repository", None, Action::NewBranch),
            command("Stash changes…", "Repository", None, Action::Stash),
            command("Stashes", "Repository", Some("Ctrl+S"), Action::Stashes),
            command(
                "Open repository…",
                "Repository",
                Some("Ctrl+O"),
                Action::Open,
            ),
            command(
                "Open another repository in a tab",
                "Repository",
                Some("Ctrl+T"),
                Action::Open,
            ),
            command(
                "Close this tab",
                "Repository",
                Some("Ctrl+W"),
                Action::CloseTab,
            ),
            command("Find a commit", "History", Some("Ctrl+F"), Action::Find),
            command("Show All", "History", None, Action::Scope(Scoped::All)),
            command("Show Local", "History", None, Action::Scope(Scoped::Local)),
            command(
                "Show Remote",
                "History",
                None,
                Action::Scope(Scoped::Remote),
            ),
            command("Go to History", "Screen", None, Action::Go(Screen::History)),
            command("Go to Changes", "Screen", None, Action::Go(Screen::Changes)),
            command(
                "Go to Conflicts",
                "Screen",
                None,
                Action::Go(Screen::Conflicts),
            ),
            command("Go to Clone", "Screen", None, Action::Go(Screen::Clone)),
            command(
                "Go to Settings",
                "Screen",
                None,
                Action::Go(Screen::Settings),
            ),
            command(
                &format!(
                    "Switch to the {} theme",
                    self.settings.theme.toggled().label()
                ),
                "Appearance",
                None,
                Action::ToggleTheme,
            ),
        ];
        if let Some(loaded) = self
            .tabs
            .get(self.current)
            .and_then(|t| t.read(cx).loaded())
        {
            let head = loaded.head.branch.clone();
            for r in &loaded.refs {
                if r.kind == jg_git::RefKind::LocalBranch
                    && head.as_deref() != Some(r.name.as_str())
                {
                    out.push(command(
                        &r.name,
                        "Check out branch",
                        None,
                        Action::Checkout(r.name.clone()),
                    ));
                }
            }
        }
        out
    }

    fn run_command(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(cx);
        let tab = self.tabs[self.current].clone();
        match action {
            Action::Go(Screen::Clone) => self.show(Some(AppScreen::Clone), cx),
            Action::Go(Screen::Settings) => self.show(Some(AppScreen::Settings), cx),
            Action::Go(screen) => {
                self.show(None, cx);
                let view = match screen {
                    Screen::Changes => View::Changes,
                    Screen::Conflicts => View::Conflicts,
                    _ => View::History,
                };
                tab.update(cx, |t, cx| t.show_view(view, cx));
            }
            Action::Open => self.pick_folder(cx),
            Action::CloseTab => self.close(self.current, cx),
            Action::Refresh => tab.update(cx, |t, _| t.reload()),
            Action::Fetch => tab.update(cx, |t, cx| t.fetch(cx)),
            Action::Pull => tab.update(cx, |t, cx| t.pull(cx)),
            Action::Push => tab.update(cx, |t, cx| t.push(false, cx)),
            Action::PushForced => tab.update(cx, |t, cx| t.push(true, cx)),
            Action::NewBranch => tab.update(cx, |t, cx| t.name_branch_here(window, cx)),
            Action::Checkout(name) => tab.update(cx, |t, cx| {
                t.write(jg_app::worker::Write::Checkout(name), cx)
            }),
            Action::Stash => tab.update(cx, |t, cx| t.open_stash_dialog(window, cx)),
            Action::Stashes => {
                self.show(None, cx);
                tab.update(cx, |t, cx| t.show_stash_list(cx));
            }
            Action::ToggleTheme => self.toggle_theme(cx),
            Action::Find => {
                self.show(None, cx);
                tab.update(cx, |t, cx| t.focus_search(window, cx));
            }
            Action::Scope(scoped) => {
                self.show(None, cx);
                let scope = match scoped {
                    Scoped::All => Scope::All,
                    Scoped::Local => Scope::Local,
                    Scoped::Remote => Scope::Remote,
                };
                tab.update(cx, |t, cx| {
                    t.show_view(View::History, cx);
                    t.set_scope(scope, cx);
                });
            }
        }
    }

    /// The palette, while it is open.
    pub fn palette_modal(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = *cx.palette();
        let input = self.palette.input.clone()?;
        let catalog = self.catalog(cx);
        let found: Vec<Command> = matching(&catalog, &self.palette.commands.query)
            .into_iter()
            .cloned()
            .collect();
        self.palette.commands.clamp(found.len());
        let at = self.palette.commands.at;
        let rows: Vec<AnyElement> = found
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let current = i == at;
                let action = c.action.clone();
                h_flex()
                    .id(("command", i))
                    .test_support()
                    .relative()
                    .h(px(ROW_H))
                    .flex_none()
                    .px(px(space::SP_5))
                    .gap(px(space::SP_4))
                    .rounded(px(f32::from(radius::SM)))
                    .when(current, |r| {
                        r.bg(p.bg_selected).child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(6.))
                                .bottom(px(6.))
                                .w(px(2.))
                                .bg(p.accent),
                        )
                    })
                    .when(!current, |r| r.hover(|r| r.bg(p.bg_hover)))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.run_command(action.clone(), window, cx)
                    }))
                    .child(
                        div()
                            .text_size(px(text::FS_13))
                            .text_color(if current {
                                p.fg_primary
                            } else {
                                p.fg_secondary
                            })
                            .child(SharedString::from(c.label.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(text::FS_11))
                            .text_color(p.fg_muted)
                            .child(c.group),
                    )
                    .children(c.shortcut.map(|s| {
                        div()
                            .font_family(CODE_FONT)
                            .text_size(px(text::FS_11))
                            .text_color(p.fg_muted)
                            .child(s)
                    }))
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        let count = found.len();
        let card = v_flex()
            .w(px(PALETTE_W))
            .gap(px(space::SP_4))
            .key_context("Palette")
            .on_action(cx.listener(move |app, _: &PaletteUp, _, cx| {
                app.palette.commands.step(-1, count);
                cx.notify();
            }))
            .on_action(cx.listener(move |app, _: &PaletteDown, _, cx| {
                app.palette.commands.step(1, count);
                cx.notify();
            }))
            .on_action(cx.listener(move |app, _: &PaletteRun, window, cx| {
                if let Some(c) = found.get(app.palette.commands.at) {
                    app.run_command(c.action.clone(), window, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &PaletteClose, _, cx| app.close_palette(cx)))
            .child(
                div()
                    .id("palette-query")
                    .test_support()
                    .text_size(px(text::FS_15))
                    .child(Input::new(&input)),
            )
            .child(
                v_flex()
                    .id("palette-list")
                    .max_h(px(PALETTE_H))
                    .overflow_y_scroll()
                    .children(rows)
                    .when(empty, |l| {
                        l.child(
                            div()
                                .p(px(space::SP_4))
                                .text_size(px(text::FS_12))
                                .text_color(p.fg_muted)
                                .child("Nothing matches."),
                        )
                    }),
            );
        let this = cx.entity().downgrade();
        Some(ui::modal(
            card,
            &self.palette_focus,
            move |_, cx| {
                this.update(cx, |app, cx| app.close_palette(cx)).ok();
            },
            cx,
        ))
    }
}
