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
use jg_app::tokens::{space, text};

use crate::assets::Icon;
use crate::clone::Cloning;
use crate::palette::Palette;
use crate::prefs::Prefs;
use crate::tab::{self, State, Tab};
use crate::theme::{ActivePalette as _, CODE_FONT, UI_FONT};

/// The tab strip.
const TAB_BAR_H: f32 = 30.0;
const TAB_MAX_W: f32 = 190.0;

pub struct JellyApp {
    pub(crate) tabs: Vec<Entity<Tab>>,
    pub(crate) current: usize,
    pub(crate) settings: Settings,
    pub(crate) recent: Recent,
    /// Where each repository was scrolled to and what was selected, as the
    /// session last recorded it. Kept for the repositories not open now, so
    /// that each finds its place again when it is.
    places: BTreeMap<PathBuf, Place>,
    /// Whether the session and the recent list are written to disk. Off in
    /// tests, which must not rewrite the user's own.
    pub(crate) saves: bool,
    pub(crate) subscriptions: Vec<Subscription>,
    /// Settings or Clone, in place of the tab's own screen; `None` is the tab.
    pub(crate) screen: Option<AppScreen>,
    pub(crate) prefs: Prefs,
    pub(crate) cloning: Cloning,
    /// A folder picked for the clone, put into its box on the next draw.
    pub(crate) pending_into: Option<String>,
    pub(crate) palette: Palette,
    pub(crate) palette_focus: FocusHandle,
    palette_wanted: bool,
    /// The window's own focus, under everything else's: a key pressed with
    /// nothing in particular focused — as at startup — still reaches the
    /// window-wide shortcuts, which live on the app's root.
    root_focus: FocusHandle,
}

/// A screen that belongs to the app rather than to a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppScreen {
    Settings,
    Clone,
}

actions!(
    app,
    [
        OpenRepository,
        ShowPalette,
        NewTab,
        CloseTab,
        FindCommit,
        ShowStashes
    ]
);

/// The window-wide shortcuts.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(primary!("o"), OpenRepository, None),
        KeyBinding::new(primary!("k"), ShowPalette, None),
        KeyBinding::new(primary!("t"), NewTab, None),
        KeyBinding::new(primary!("w"), CloseTab, None),
        KeyBinding::new(primary!("f"), FindCommit, None),
        KeyBinding::new(primary!("s"), ShowStashes, None),
    ]);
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
            subscriptions: Vec::new(),
            screen: None,
            prefs: Prefs::default(),
            cloning: Cloning::default(),
            pending_into: None,
            palette: Palette::default(),
            palette_focus: cx.focus_handle(),
            palette_wanted: false,
            root_focus: cx.focus_handle(),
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
        // Where the last session left this repository, to be put back.
        let restore = path.as_ref().and_then(|p| self.places.get(p)).copied();
        let saves = self.saves;
        let tab = cx.new(|cx| Tab::new(path, restore, &settings, saves, cx));
        self.subscriptions
            .push(cx.observe(&tab, |_, _, cx| cx.notify()));
        self.subscriptions
            .push(cx.subscribe(&tab, |app, tab, event, cx| match event {
                tab::Event::Opened(path) => app.opened(&tab, path.clone(), cx),
                tab::Event::OpenAnother => app.pick_folder(cx),
                tab::Event::ToggleTheme => app.toggle_theme(cx),
                // Opened on the next draw, which has the window a text box
                // needs.
                tab::Event::ShowPalette => {
                    app.palette_wanted = true;
                    cx.notify();
                }
                tab::Event::OpenSubmodule(path) => app.open(path.clone(), cx),
                tab::Event::ToggleWrap => {
                    let wrap = !app.settings.diff_wrap;
                    app.set(|s| s.diff_wrap = wrap, cx);
                }
                tab::Event::Folded(collapsed) => app.folded(collapsed.clone(), cx),
                tab::Event::Show(screen) => app.show(Some(*screen), cx),
            }));
        self.tabs.push(tab);
        self.current = self.tabs.len() - 1;
    }

    /// Bring forward a tab with nothing open, making one if there is none:
    /// its welcome screen lists the recent repositories to pick from.
    pub(crate) fn new_tab(&mut self, cx: &mut Context<Self>) {
        self.screen = None;
        match self
            .tabs
            .iter()
            .position(|t| matches!(t.read(cx).state, State::Empty))
        {
            Some(at) => self.current = at,
            None => self.add_tab(None, cx),
        }
        self.save_session(None, cx);
        cx.notify();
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
            // An empty tab in front was only there to open something; what it
            // asked for is already open elsewhere, so it has no more use.
            let before = self.current;
            if before != at && matches!(self.tabs[before].read(cx).state, State::Empty) {
                self.tabs.remove(before);
                self.current = if at > before { at - 1 } else { at };
            } else {
                self.current = at;
            }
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

    /// Put an app screen in front, or with `None`, the tab's own again.
    pub fn show(&mut self, screen: Option<AppScreen>, cx: &mut Context<Self>) {
        self.screen = screen;
        cx.notify();
    }

    fn focus(&mut self, at: usize, cx: &mut Context<Self>) {
        // A tab clicked is a tab wanted, whatever screen was up.
        self.screen = None;
        if at < self.tabs.len() && at != self.current {
            self.current = at;
            self.tabs[at].update(cx, |tab, cx| {
                tab.remote.fetch_due = true;
                tab.fetch_if_stale(cx);
            });
            self.save_session(None, cx);
            cx.notify();
        }
    }

    /// Close the tab at `at`, leaving an empty one if it was the last. Its
    /// worker ends with it: dropping the tab drops the only sender.
    pub(crate) fn close(&mut self, at: usize, cx: &mut Context<Self>) {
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

    /// What is folded in the sidebar is one setting for every tab: one tab
    /// folding a section folds it in all of them, and for next time.
    fn folded(&mut self, collapsed: jg_app::settings::Collapsed, cx: &mut Context<Self>) {
        self.settings.collapsed = collapsed.clone();
        if self.saves {
            self.settings.save();
        }
        for tab in &self.tabs {
            tab.update(cx, |tab, cx| {
                tab.collapsed = collapsed.clone();
                cx.notify();
            });
        }
    }

    pub(crate) fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let theme = self.settings.theme.toggled();
        self.set(|s| s.theme = theme, cx);
    }

    pub(crate) fn pick_folder(&mut self, cx: &mut Context<Self>) {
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
        // Each tab's place as it is now, over what the session had.
        let mut places = self.places.clone();
        for tab in &self.tabs {
            let tab = tab.read(cx);
            if let Some(path) = &tab.path {
                places.insert(path.clone(), tab.place());
            }
        }
        Session {
            paths,
            // Among the tabs that have a path, which are the only ones written.
            current: self
                .tabs
                .iter()
                .take(self.current)
                .filter(|t| t.read(cx).path.is_some())
                .count(),
            places,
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
                .cursor_pointer()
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
                .when_some(tab.read(cx).path.clone(), |t, path| {
                    let path = SharedString::from(path.display().to_string());
                    t.tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                    })
                })
                .child(div().truncate().child(tab.read(cx).title()))
                .child(
                    div()
                        .id(("close", i))
                        .cursor_pointer()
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
                    .cursor_pointer()
                    .test_support()
                    .px(px(space::SP_5))
                    .h_full()
                    .flex()
                    .items_center()
                    .text_color(p.fg_muted)
                    .hover(|x| x.bg(p.bg_hover).text_color(p.fg_primary))
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("New tab  ·  Ctrl+T")
                            .build(w, cx)
                    })
                    .on_click(cx.listener(|app, _, _, cx| app.new_tab(cx)))
                    .child("+"),
            )
    }

    /// The recent repositories, under a heading, each opening on a click.
    pub(crate) fn recent_rows(
        &mut self,
        tip: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = *cx.palette();
        let paths: Vec<PathBuf> = self.recent.paths().iter().take(8).cloned().collect();
        if paths.is_empty() {
            return None;
        }
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        let rows = paths.into_iter().enumerate().map(|(i, path)| {
            let entry = jg_app::recent::describe(&path, home.as_deref());
            let tooltip: SharedString = if tip.is_empty() {
                path.display().to_string().into()
            } else {
                tip.into()
            };
            h_flex()
                .id(("recent", i))
                .cursor_pointer()
                .test_support()
                .h(px(30.))
                .px(px(space::SP_5))
                .gap(px(space::SP_4))
                .rounded(px(f32::from(jg_app::tokens::radius::SM)))
                .hover(|r| r.bg(p.bg_hover))
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(w, cx)
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.show(None, cx);
                    app.open(path.clone(), cx);
                }))
                .child(Icon::Folder.el(14., p.fg_muted))
                .child(
                    div()
                        .text_color(p.fg_primary)
                        .child(SharedString::from(entry.name)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(text::FS_11))
                        .font_family(CODE_FONT)
                        .text_color(p.fg_muted)
                        .child(SharedString::from(entry.parent)),
                )
        });
        Some(
            v_flex()
                .gap(px(space::SP_2))
                .pt(px(space::SP_5))
                .border_t_1()
                .border_color(p.border_subtle)
                .child(
                    div()
                        .text_size(px(text::FS_11))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.fg_muted)
                        .child("RECENT"),
                )
                .children(rows)
                .into_any_element(),
        )
    }

    /// The empty tab: open a repository already here, or clone one.
    fn welcome(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        let recent = self.recent_rows("", cx);
        div()
            .id("welcome")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .pt(px(space::SP_9))
            .child(
                v_flex()
                    .w(px(520.))
                    .gap(px(space::SP_5))
                    .child(div().text_size(px(text::FS_11)).font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child("JELLYGIT"))
                    .child(div().text_size(px(text::FS_24)).font_weight(FontWeight::SEMIBOLD).child("Open a repository."))
                    .child(
                        div()
                            .text_size(px(text::FS_13))
                            .text_color(p.fg_secondary)
                            .child("Pick one opened before, open one that is already on this machine, or clone one that is not."),
                    )
                    .child(
                        h_flex()
                            .gap(px(space::SP_4))
                            .child(
                                Button::new("open").cursor_pointer()
                                    .primary()
                                    .icon(Icon::Folder.kit())
                                    .label("Open a repository…")
                                    .tooltip("Open a repository  ·  Ctrl+O")
                                    .on_click(cx.listener(|app, _, _, cx| app.pick_folder(cx))),
                            )
                            .child(
                                Button::new("welcome-clone").cursor_pointer()
                                    .outline()
                                    .icon(Icon::Cloud.kit())
                                    .label("Clone from a remote…")
                                    .on_click(cx.listener(|app, _, _, cx| app.show(Some(AppScreen::Clone), cx))),
                            ),
                    )
                    .children(recent),
            )
            .into_any_element()
    }
}

impl Render for JellyApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let tab = self.tabs[self.current].clone();
        let screen = match (self.screen, &tab.read(cx).state) {
            (Some(AppScreen::Settings), _) => self.settings_screen(window, cx),
            (Some(AppScreen::Clone), _) => self.clone_screen(window, cx),
            (None, State::Empty) => self.welcome(cx),
            (None, _) => tab.clone().into_any_element(),
        };
        if window.focused(cx).is_none() {
            window.focus(&self.root_focus, cx);
        }
        if std::mem::take(&mut self.palette_wanted) {
            self.open_palette(window, cx);
        }
        let palette = self.palette_modal(cx);
        v_flex()
            .size_full()
            .relative()
            .track_focus(&self.root_focus)
            .on_action(cx.listener(|app, _: &OpenRepository, _, cx| app.pick_folder(cx)))
            .on_action(cx.listener(|app, _: &NewTab, _, cx| app.new_tab(cx)))
            .on_action(cx.listener(|app, _: &CloseTab, _, cx| app.close(app.current, cx)))
            .on_action(cx.listener(|app, _: &ShowStashes, _, cx| {
                app.show(None, cx);
                let tab = app.tabs[app.current].clone();
                tab.update(cx, |t, cx| t.show_stash_list(cx));
            }))
            .on_action(cx.listener(|app, _: &ShowPalette, window, cx| app.open_palette(window, cx)))
            .on_action(cx.listener(|app, _: &crate::ui::Dismiss, _, cx| {
                if app.palette.commands.open {
                    app.close_palette(cx);
                } else if app.screen.is_some() {
                    // Settings or Clone, back to the tab under it.
                    app.show(None, cx);
                }
            }))
            .on_action(cx.listener(move |app, _: &FindCommit, window, cx| {
                app.show(None, cx);
                tab.update(cx, |t, cx| t.focus_search(window, cx));
            }))
            .bg(p.bg_app)
            .text_color(p.fg_primary)
            .font_family(UI_FONT)
            .text_size(px(text::FS_13))
            .child(self.tab_bar(cx))
            .child(div().flex_1().min_h_0().child(screen))
            .children(palette)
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
