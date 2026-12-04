//! The design system's tokens, in egui's colour type.
//!
//! The tokens themselves live in [`jg_app::tokens`], shared with the GPUI front
//! end. This turns a resolved palette into `Color32`s once per theme change, so
//! the rest of this crate keeps drawing with egui's own type.

use egui::Color32;

pub use jg_app::tokens::{LANE_COUNT, Theme, chrome, radius, space, text};

/// A design-system colour as egui paints it.
fn color(c: jg_app::tokens::Color) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), c.a())
}

/// Branch-lane colours: eight hues, cycled by lane index. See
/// [`jg_app::tokens::Lanes`].
#[derive(Clone, Copy, Debug)]
pub struct Lanes([Color32; LANE_COUNT]);

impl Lanes {
    /// Lane colour for a lane index, cycling every [`LANE_COUNT`].
    pub fn get(&self, lane: u16) -> Color32 {
        self.0[usize::from(lane) % LANE_COUNT]
    }

    pub fn all(&self) -> &[Color32; LANE_COUNT] {
        &self.0
    }
}

/// Every semantic colour the app draws with, already resolved for one theme.
/// See [`jg_app::tokens::Palette`] for what each one is for.
// Whole, as the shared one is: a colour no screen here draws with yet is still
// part of the design system.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub theme: Theme,

    pub bg_app: Color32,
    pub bg_surface: Color32,
    pub bg_raised: Color32,
    pub bg_sunken: Color32,
    pub bg_hover: Color32,
    pub bg_active: Color32,
    pub bg_selected: Color32,

    pub fg_primary: Color32,
    pub fg_secondary: Color32,
    pub fg_muted: Color32,

    pub border_subtle: Color32,
    pub border_default: Color32,

    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_fg: Color32,
    pub accent_soft: Color32,

    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub info: Color32,
    pub danger_bg: Color32,

    pub diff_add_bg: Color32,
    pub diff_add_fg: Color32,
    pub diff_add_gutter: Color32,
    pub diff_del_bg: Color32,
    pub diff_del_fg: Color32,
    pub diff_del_gutter: Color32,
    pub diff_ctx_fg: Color32,

    pub lanes: Lanes,
    /// Opacity for lanes that are not the one under the cursor.
    pub lane_dim: f32,
}

impl Palette {
    pub fn new(theme: Theme) -> Self {
        // Taken apart field by field, without `..`, so a colour added to the
        // shared palette fails to compile here until it is carried over.
        let jg_app::tokens::Palette {
            theme,
            bg_app,
            bg_surface,
            bg_raised,
            bg_sunken,
            bg_hover,
            bg_active,
            bg_selected,
            fg_primary,
            fg_secondary,
            fg_muted,
            border_subtle,
            border_default,
            accent,
            accent_hover,
            accent_fg,
            accent_soft,
            success,
            warning,
            danger,
            info,
            danger_bg,
            diff_add_bg,
            diff_add_fg,
            diff_add_gutter,
            diff_del_bg,
            diff_del_fg,
            diff_del_gutter,
            diff_ctx_fg,
            lanes,
            lane_dim,
        } = jg_app::tokens::Palette::new(theme);

        Self {
            theme,
            bg_app: color(bg_app),
            bg_surface: color(bg_surface),
            bg_raised: color(bg_raised),
            bg_sunken: color(bg_sunken),
            bg_hover: color(bg_hover),
            bg_active: color(bg_active),
            bg_selected: color(bg_selected),
            fg_primary: color(fg_primary),
            fg_secondary: color(fg_secondary),
            fg_muted: color(fg_muted),
            border_subtle: color(border_subtle),
            border_default: color(border_default),
            accent: color(accent),
            accent_hover: color(accent_hover),
            accent_fg: color(accent_fg),
            accent_soft: color(accent_soft),
            success: color(success),
            warning: color(warning),
            danger: color(danger),
            info: color(info),
            danger_bg: color(danger_bg),
            diff_add_bg: color(diff_add_bg),
            diff_add_fg: color(diff_add_fg),
            diff_add_gutter: color(diff_add_gutter),
            diff_del_bg: color(diff_del_bg),
            diff_del_fg: color(diff_del_fg),
            diff_del_gutter: color(diff_del_gutter),
            diff_ctx_fg: color(diff_ctx_fg),
            lanes: Lanes(lanes.all().map(color)),
            lane_dim,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The translucent fills keep their alpha on the way into egui, unmultiplied
    /// — the conversion is the one place that could flatten them.
    #[test]
    fn a_translucent_token_stays_translucent_in_egui() {
        let shared = jg_app::tokens::Palette::new(Theme::Dark).bg_selected;
        let ours = Palette::new(Theme::Dark).bg_selected;
        assert_eq!(ours.to_srgba_unmultiplied()[3], shared.a());
        assert!(ours.a() < 255);
    }
}
