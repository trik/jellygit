//! The window: its tabs, and the screen of the one in front.

use std::collections::BTreeMap;
use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::recent::Recent;
use jg_app::session::{self, Place, Session};
use jg_app::settings::Settings;
use jg_app::tokens::{chrome, space, text};

use crate::tab::{self, State, Tab};
use crate::theme::{ActivePalette as _, CODE_FONT, UI_FONT};

/// The tab strip, as the egui app draws it.
const TAB_BAR_H: f32 = 30.0;
const TAB_MAX_W: f32 = 190.0;

pub struct JellyApp {
    tabs: Vec<Entity<Tab>>,
    current: usize,
    settings: Settings,
    recent: Recent,
    /// Where each repository was scrolled to and what was selected, as the
    /// session last recorded it. Not tracked here yet, but kept: the egui app
    /// shares the session file, and saving without them would lose its own.
    places: BTreeMap<PathBuf, Place>,
    /// Whether the session and the recent list are written to disk. Off in
    /// tests, which must not rewrite the user's own.
    saves: bool,
    _subscriptions: Vec<Subscription>,
}

/// What the app starts from. Read from disk by `main`, made up by tests.
pub struct Startup {
    /// A repository asked for on the command line.
    pub open: Option<PathBuf>,
    pub session: Session,
    pub settings: Settings,
    pub recent: Recent,
    pub saves: bool,
}

impl Startup {
    /// What the last run left behind.
    pub fn from_disk(open: Option<PathBuf>) -> Self {
        Self {
            open,
            session: Session::load().existing(|path| path.join(".git").exists()),
            settings: Settings::load(),
            recent: Recent::load(),
            saves: true,
        }
    }
}

impl JellyApp {
    /// The tabs the last session had, plus the one asked for, if any.
    pub fn new(startup: Startup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Startup {
            open,
            session: restored,
            settings,
            recent,
            saves,
        } = startup;
        let mut app = Self {
            tabs: Vec::new(),
            current: 0,
            settings,
            recent,
            places: restored.places,
            saves,
            _subscriptions: Vec::new(),
        };

        for path in restored.paths {
            app.add_tab(Some(path), cx);
        }
        app.current = restored.current;
        if let Some(path) = open {
            app.open(path, cx);
        }
        if app.tabs.is_empty() {
            app.add_tab(None, cx);
        }
        app.current = app.current.min(app.tabs.len() - 1);

        // Written down on the way out, while the window still knows where it
        // is: by the time it has closed, there is no window to ask.
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let bounds = window.window_bounds();
            this.update(cx, |app, cx| app.save_session(Some(bounds), cx))
                .ok();
            true
        });

        app
    }

    fn add_tab(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let tab = cx.new(|cx| Tab::new(path, &settings, cx));
        self._subscriptions
            .push(cx.observe(&tab, |_, _, cx| cx.notify()));
        self._subscriptions
            .push(cx.subscribe(&tab, |app, tab, event, cx| match event {
                tab::Event::Opened(path) => app.opened(&tab, path.clone(), cx),
            }));
        self.tabs.push(tab);
        self.current = self.tabs.len() - 1;
    }

    /// Open `path`: in the tab in front if that one is empty, in a new tab
    /// otherwise, and not at all if a tab already has it — that one is
    /// brought forward instead.
    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(at) = self
            .tabs
            .iter()
            .position(|t| t.read(cx).path.as_deref() == Some(path.as_path()))
        {
            self.current = at;
        } else if let Some(tab) = self
            .tabs
            .get(self.current)
            .filter(|t| matches!(t.read(cx).state, State::Empty))
            .cloned()
        {
            tab.update(cx, |tab, cx| tab.open(&path, cx));
        } else {
            self.add_tab(Some(path), cx);
        }
        self.save_session(None, cx);
        cx.notify();
    }

    /// A tab's repository opened. git finds a repository by walking upwards,
    /// so the root may turn out to be one another tab already has: then this
    /// one goes, and that one comes forward.
    fn opened(&mut self, tab: &Entity<Tab>, path: PathBuf, cx: &mut Context<Self>) {
        // `remember` writes the list out as well.
        if self.saves {
            self.recent.remember(&path);
        }
        let has_it = |t: &Entity<Tab>, cx: &App| t.read(cx).path.as_deref() == Some(path.as_path());
        if self.tabs.iter().any(|t| t != tab && has_it(t, cx)) {
            if let Some(this) = self.tabs.iter().position(|t| t == tab) {
                self.close(this, cx);
            }
            if let Some(other) = self.tabs.iter().position(|t| has_it(t, cx)) {
                self.current = other;
            }
        }
        self.save_session(None, cx);
        cx.notify();
    }

    fn focus(&mut self, at: usize, cx: &mut Context<Self>) {
        if at < self.tabs.len() && at != self.current {
            self.current = at;
            self.save_session(None, cx);
            cx.notify();
        }
    }

    /// Close the tab at `at`, leaving an empty one if it was the last. Its
    /// worker ends with it: dropping the tab drops the only sender.
    fn close(&mut self, at: usize, cx: &mut Context<Self>) {
        if at >= self.tabs.len() {
            return;
        }
        let count = self.tabs.len();
        self.tabs.remove(at);
        if self.tabs.is_empty() {
            self.add_tab(None, cx);
        }
        self.current = session::after_closing(count, self.current, at).min(self.tabs.len() - 1);
        self.save_session(None, cx);
        cx.notify();
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update(cx, |app, cx| app.open(path, cx)).ok();
            }
        })
        .detach();
    }

    /// Write down what is open, and — when closing — where the window is.
    fn save_session(&self, bounds: Option<WindowBounds>, cx: &App) {
        if !self.saves {
            return;
        }
        let paths: Vec<PathBuf> = self
            .tabs
            .iter()
            .filter_map(|t| t.read(cx).path.clone())
            .collect();
        let before = Session::load();
        let window = bounds.map(to_session).or(before.window);
        Session {
            paths,
            current: self.current,
            places: self.places.clone(),
            window,
        }
        .save();
    }

    fn tab_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let tabs = self.tabs.iter().enumerate().map(|(i, tab)| {
            let active = i == self.current;
            h_flex()
                .id(("tab", i))
                .test_support()
                .h_full()
                .max_w(px(TAB_MAX_W))
                .px(px(space::SP_5))
                .gap(px(space::SP_3))
                .border_b_2()
                .border_color(if active { p.accent } else { p.bg_surface })
                .text_color(if active { p.fg_primary } else { p.fg_secondary })
                .when(active, |t| t.font_weight(FontWeight::SEMIBOLD))
                .hover(|t| t.bg(p.bg_hover))
                .on_click(cx.listener(move |app, _, _, cx| app.focus(i, cx)))
                .child(div().truncate().child(tab.read(cx).title()))
                .child(
                    div()
                        .id(("close", i))
                        .test_support()
                        .px_1()
                        .rounded_sm()
                        .text_color(p.fg_muted)
                        .hover(|x| x.bg(p.bg_active).text_color(p.fg_primary))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            app.close(i, cx);
                        }))
                        .child("×"),
                )
        });
        h_flex()
            .h(px(TAB_BAR_H))
            .flex_none()
            .bg(p.bg_surface)
            .border_b_1()
            .border_color(p.border_subtle)
            .text_size(px(text::FS_12))
            .children(tabs)
            .child(
                div()
                    .id("new-tab")
                    .test_support()
                    .px(px(space::SP_5))
                    .h_full()
                    .flex()
                    .items_center()
                    .text_color(p.fg_muted)
                    .hover(|x| x.bg(p.bg_hover).text_color(p.fg_primary))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.add_tab(None, cx);
                        cx.notify();
                    }))
                    .child("+"),
            )
    }

    /// What the tab in front shows, until the screens are ported.
    fn screen(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let note = |s: SharedString, color: Hsla| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(color)
                .child(s)
                .into_any_element()
        };
        let tab = self.tabs[self.current].read(cx);
        match &tab.state {
            State::Empty => self.welcome(cx),
            State::Opening => note("Reading the history…".into(), p.fg_muted),
            State::NotARepository(at) => note(
                format!("There is no repository at {}.", at.display()).into(),
                p.fg_secondary,
            ),
            State::Failed(message) => note(message.clone(), p.danger),
            State::Open(loaded) => note(
                format!(
                    "{} commits on {}",
                    loaded.commits.len(),
                    loaded.head.branch.as_deref().unwrap_or("a detached HEAD")
                )
                .into(),
                p.fg_secondary,
            ),
        }
    }

    /// The empty tab: open a folder, or one of the recent repositories.
    fn welcome(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let recent = self
            .recent
            .paths()
            .iter()
            .take(8)
            .enumerate()
            .map(|(i, path)| {
                let path = path.clone();
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                v_flex()
                    .id(("recent", i))
                    .px(px(space::SP_5))
                    .py(px(space::SP_3))
                    .rounded_md()
                    .hover(|r| r.bg(p.bg_hover))
                    .on_click(cx.listener(move |app, _, _, cx| app.open(path.clone(), cx)))
                    .child(div().text_color(p.fg_primary).child(name))
                    .child(
                        div()
                            .text_size(px(text::FS_11))
                            .font_family(CODE_FONT)
                            .text_color(p.fg_muted)
                            .child(SharedString::from(
                                self.recent.paths()[i].display().to_string(),
                            )),
                    )
            });
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .w(px(420.))
                    .gap(px(space::SP_6))
                    .child(
                        div()
                            .text_size(px(text::FS_17))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("No repository open"),
                    )
                    .child(
                        Button::new("open")
                            .primary()
                            .label("Open repository…")
                            .on_click(cx.listener(|app, _, _, cx| app.pick_folder(cx))),
                    )
                    .when(!self.recent.paths().is_empty(), |c| {
                        c.child(
                            div()
                                .text_size(px(text::FS_11))
                                .text_color(p.fg_muted)
                                .child("RECENT"),
                        )
                        .child(v_flex().children(recent))
                    }),
            )
            .into_any_element()
    }

    fn status_bar(&self, cx: &App) -> impl IntoElement {
        let p = *cx.palette();
        let tab = self.tabs[self.current].read(cx);
        let summary: SharedString = match &tab.state {
            State::Open(loaded) => format!(
                "{}  ·  {} commits",
                loaded.head.branch.as_deref().unwrap_or("detached"),
                loaded.commits.len()
            )
            .into(),
            _ => "".into(),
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

impl Render for JellyApp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        v_flex()
            .size_full()
            .bg(p.bg_app)
            .text_color(p.fg_primary)
            .font_family(UI_FONT)
            .text_size(px(text::FS_13))
            .child(self.tab_bar(cx))
            .child(div().flex_1().min_h_0().child(self.screen(cx)))
            .child(self.status_bar(cx))
    }
}

/// The window's place, as the session records it.
fn to_session(bounds: WindowBounds) -> session::Window {
    let (rect, maximized) = match bounds {
        WindowBounds::Windowed(rect) => (rect, false),
        WindowBounds::Maximized(rect) | WindowBounds::Fullscreen(rect) => (rect, true),
    };
    session::Window {
        x: f32::from(rect.origin.x).round() as i32,
        y: f32::from(rect.origin.y).round() as i32,
        width: f32::from(rect.size.width).round() as i32,
        height: f32::from(rect.size.height).round() as i32,
        maximized,
    }
}

/// Where to put the window: where the session last saw it, or centred.
pub fn window_bounds(saved: Option<session::Window>, cx: &App) -> WindowBounds {
    match saved {
        Some(w) => {
            let rect = Bounds {
                origin: point(px(w.x as f32), px(w.y as f32)),
                size: size(px(w.width as f32), px(w.height as f32)),
            };
            if w.maximized {
                WindowBounds::Maximized(rect)
            } else {
                WindowBounds::Windowed(rect)
            }
        }
        None => WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(800.)), cx)),
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
