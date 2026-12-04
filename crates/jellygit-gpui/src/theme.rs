//! The design system in GPUI's terms.
//!
//! Two things are set from the same tokens: jellygit's own [`Palette`], which
//! everything drawn here paints with, and gpui-kit's theme, so that the
//! library's components — inputs, buttons, lists, the diff — come out in
//! jellygit's colours rather than the library's.

use gpui_kit::component::theme::{Theme as KitTheme, ThemeMode};
use gpui_kit::{App, Global, Hsla, px, rgba};
use jg_app::tokens::{self, Theme};

/// The palette, already in GPUI's colour type. See [`tokens::Palette`].
pub type Palette = tokens::Palette<Hsla>;

/// The UI face and the code face, as the egui app embeds them.
pub const UI_FONT: &str = "Hanken Grotesk";
pub const CODE_FONT: &str = "JetBrains Mono";

/// A design-system colour as GPUI paints it.
pub fn hsla(c: tokens::Color) -> Hsla {
    rgba(c.rgb() << 8 | u32::from(c.a())).into()
}

pub fn palette(theme: Theme) -> Palette {
    tokens::Palette::new(theme).map(hsla)
}

/// The palette in force, as a global the views read from.
struct Current(Palette);

impl Global for Current {}

/// The palette in force, from any context.
pub trait ActivePalette {
    fn palette(&self) -> &Palette;
}

impl ActivePalette for App {
    fn palette(&self) -> &Palette {
        &self.global::<Current>().0
    }
}

/// Load the faces the design system names. Once, at startup.
pub fn load_fonts(cx: &App) {
    macro_rules! font {
        ($file:literal) => {
            std::borrow::Cow::Borrowed(
                &include_bytes!(concat!("../../jellygit/assets/fonts/", $file))[..],
            )
        };
    }
    cx.text_system()
        .add_fonts(vec![
            font!("HankenGrotesk-Regular.ttf"),
            font!("HankenGrotesk-Medium.ttf"),
            font!("HankenGrotesk-SemiBold.ttf"),
            font!("HankenGrotesk-Bold.ttf"),
            font!("JetBrainsMono-Regular.ttf"),
            font!("JetBrainsMono-Medium.ttf"),
            font!("JetBrainsMono-SemiBold.ttf"),
            font!("JetBrainsMono-Bold.ttf"),
        ])
        .expect("the bundled fonts are valid");
}

/// Put `theme` in force: our palette, and gpui-kit's theme painted with it.
pub fn apply(theme: Theme, cx: &mut App) {
    let mode = match theme {
        Theme::Light => ThemeMode::Light,
        Theme::Dark => ThemeMode::Dark,
    };
    KitTheme::change(mode, None, cx);

    let p = palette(theme);
    cx.set_global(Current(p));

    let kit = KitTheme::global_mut(cx);
    kit.font_family = UI_FONT.into();
    kit.mono_font_family = CODE_FONT.into();
    kit.font_size = px(13.);
    kit.mono_font_size = px(12.);

    kit.background = p.bg_app;
    kit.foreground = p.fg_primary;
    kit.border = p.border_subtle;
    kit.input = p.border_default;
    kit.ring = p.accent;
    kit.caret = p.accent;
    kit.selection = p.accent_soft;
    kit.muted = p.bg_sunken;
    kit.muted_foreground = p.fg_muted;
    kit.overlay = p.bg_sunken.opacity(0.6);
    kit.window_border = p.border_subtle;

    kit.primary = p.accent;
    kit.primary_hover = p.accent_hover;
    kit.primary_active = p.accent_hover;
    kit.primary_foreground = p.accent_fg;
    kit.secondary = p.bg_raised;
    kit.secondary_hover = p.bg_hover;
    kit.secondary_active = p.bg_active;
    kit.secondary_foreground = p.fg_primary;
    kit.accent = p.bg_hover;
    kit.accent_foreground = p.fg_primary;

    kit.button = p.bg_raised;
    kit.button_hover = p.bg_hover;
    kit.button_active = p.bg_active;
    kit.button_foreground = p.fg_primary;
    kit.button_primary = p.accent;
    kit.button_primary_hover = p.accent_hover;
    kit.button_primary_active = p.accent_hover;
    kit.button_primary_foreground = p.accent_fg;

    kit.popover = p.bg_raised;
    kit.popover_foreground = p.fg_primary;
    // Through `colors`: the theme has a `list` of its own, its list settings.
    kit.colors.list = p.bg_surface;
    kit.list_hover = p.bg_hover;
    kit.list_active = p.bg_selected;
    kit.list_active_border = p.accent;

    kit.danger = p.danger;
    kit.success = p.success;
    kit.warning = p.warning;
    kit.info = p.info;

    kit.title_bar = p.bg_surface;
    kit.title_bar_border = p.border_subtle;
    kit.status_bar = p.bg_surface;
    kit.status_bar_border = p.border_subtle;
    kit.tab_bar = p.bg_surface;
    kit.tab = p.bg_surface;
    kit.tab_active = p.bg_app;
    kit.tab_foreground = p.fg_secondary;
    kit.tab_active_foreground = p.fg_primary;
    kit.sidebar = p.bg_surface;
    kit.sidebar_foreground = p.fg_primary;
    kit.sidebar_border = p.border_subtle;
    kit.scrollbar_thumb = p.border_default;
    kit.scrollbar_thumb_hover = p.fg_muted;

    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A translucent token keeps its alpha on the way into GPUI: the
    /// conversion is the one place that could flatten the jelly fills.
    #[test]
    fn a_translucent_token_stays_translucent() {
        let shared = tokens::Palette::new(Theme::Dark).bg_selected;
        let ours = palette(Theme::Dark).bg_selected;
        assert!((ours.a - f32::from(shared.a()) / 255.0).abs() < 0.01);
        assert!(ours.a < 1.0);
    }

    #[test]
    fn an_opaque_token_comes_through_as_the_same_colour() {
        let c = hsla(tokens::Palette::new(Theme::Dark).accent);
        let back = gpui_kit::Rgba::from(c);
        let byte = |f: f32| (f * 255.0).round() as u32;
        assert_eq!(
            byte(back.r) << 16 | byte(back.g) << 8 | byte(back.b),
            tokens::Palette::new(Theme::Dark).accent.rgb()
        );
        assert_eq!(back.a, 1.0);
    }
}
