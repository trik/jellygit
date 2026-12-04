//! Applies the design system to egui: fonts, text styles, and visuals.
//!
//! egui has no notion of font weight — a family is one face. So each weight the
//! design system asks for is registered as its own named family, and the
//! helpers below name the roles rather than the weights, so call sites ask for
//! "a strong label" instead of "600".

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
    Visuals,
};

use crate::tokens::{Palette, radius, space, text};

/// Named families for the weights beyond regular.
const UI_MEDIUM: &str = "ui-medium";
const UI_SEMIBOLD: &str = "ui-semibold";
const UI_BOLD: &str = "ui-bold";
const MONO_BOLD: &str = "mono-bold";

/// Hanken Grotesk for UI, JetBrains Mono for hashes, dates and diffs.
///
/// Embedded rather than loaded from the system: the design system pins these
/// two families, and a git client that silently falls back to whatever is
/// installed would render differently on every machine.
pub fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();

    let mut install = |name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(
            name.to_owned(),
            std::sync::Arc::new(FontData::from_static(bytes)),
        );
    };

    install(
        "hanken-regular",
        include_bytes!("../assets/fonts/HankenGrotesk-Regular.ttf"),
    );
    install(
        "hanken-medium",
        include_bytes!("../assets/fonts/HankenGrotesk-Medium.ttf"),
    );
    install(
        "hanken-semibold",
        include_bytes!("../assets/fonts/HankenGrotesk-SemiBold.ttf"),
    );
    install(
        "hanken-bold",
        include_bytes!("../assets/fonts/HankenGrotesk-Bold.ttf"),
    );
    install(
        "jetbrains-regular",
        include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    );
    install(
        "jetbrains-bold",
        include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
    );

    // The built-in families keep egui's own fallbacks appended behind ours, so
    // glyphs the design fonts lack still render instead of becoming tofu.
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "hanken-regular".to_owned());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .insert(0, "jetbrains-regular".to_owned());

    for (family, primary) in [
        (UI_MEDIUM, "hanken-medium"),
        (UI_SEMIBOLD, "hanken-semibold"),
        (UI_BOLD, "hanken-bold"),
        (MONO_BOLD, "jetbrains-bold"),
    ] {
        // Regular is appended as a fallback for the same reason.
        let fallback = if family == MONO_BOLD {
            "jetbrains-regular"
        } else {
            "hanken-regular"
        };
        fonts.families.insert(
            FontFamily::Name(family.into()),
            vec![primary.to_owned(), fallback.to_owned()],
        );
    }

    fonts
}

/// Regular UI text at `size`.
pub fn ui(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Slightly heavier than body text — for column headings and the active branch.
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(UI_MEDIUM.into()))
}

/// For titles and anything that has to win against a busy row.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(UI_SEMIBOLD.into()))
}

/// Registered because the design system asks for the weight; the product
/// surfaces currently top out at semibold.
#[allow(dead_code)]
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(UI_BOLD.into()))
}

/// Hashes, dates, ref names and diff bodies.
pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn mono_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MONO_BOLD.into()))
}

/// Install the text-style ramp. Product surfaces live in 11–15px.
pub fn text_styles(style: &mut egui::Style) {
    style.text_styles = [
        (TextStyle::Heading, ui(text::FS_17)),
        (TextStyle::Body, ui(text::FS_13)),
        (TextStyle::Button, ui(text::FS_13)),
        (TextStyle::Small, ui(text::FS_11)),
        (TextStyle::Monospace, mono(text::FS_12)),
    ]
    .into();
}

/// Translate a [`Palette`] into egui's visuals.
///
/// egui's widget states are named for interaction (`inactive`, `hovered`,
/// `active`) rather than for elevation, so the mapping is deliberate rather
/// than mechanical: `noninteractive` carries the surface and the separator
/// lines, and the three interactive states carry the hover and press fills.
pub fn visuals(p: &Palette) -> Visuals {
    let mut v = if p.theme == crate::tokens::Theme::Dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    v.panel_fill = p.bg_surface;
    v.window_fill = p.bg_raised;
    v.extreme_bg_color = p.bg_sunken;
    v.faint_bg_color = p.bg_hover;
    v.override_text_color = Some(p.fg_primary);

    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.bg_selected;
    v.selection.stroke = Stroke::new(1.0, p.accent);

    let rounding = CornerRadius::same(radius::SM);
    v.widgets.noninteractive.bg_fill = p.bg_surface;
    v.widgets.noninteractive.weak_bg_fill = p.bg_surface;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.fg_secondary);
    v.widgets.noninteractive.corner_radius = rounding;

    v.widgets.inactive.bg_fill = p.bg_hover;
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.fg_primary);
    v.widgets.inactive.corner_radius = rounding;

    v.widgets.hovered.bg_fill = p.bg_hover;
    v.widgets.hovered.weak_bg_fill = p.bg_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_default);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.fg_primary);
    v.widgets.hovered.corner_radius = rounding;

    v.widgets.active.bg_fill = p.bg_active;
    v.widgets.active.weak_bg_fill = p.bg_active;
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0, p.fg_primary);
    v.widgets.active.corner_radius = rounding;

    v.widgets.open.bg_fill = p.bg_active;
    v.widgets.open.weak_bg_fill = p.bg_active;
    v.widgets.open.bg_stroke = Stroke::new(1.0, p.border_default);
    v.widgets.open.fg_stroke = Stroke::new(1.0, p.fg_primary);
    v.widgets.open.corner_radius = rounding;

    // Elevation is rare in this app; a flat separator reads better than a
    // drop shadow on a dense list.
    v.window_stroke = Stroke::new(1.0, p.border_subtle);
    v.window_corner_radius = CornerRadius::same(radius::LG);
    v.popup_shadow.color = Color32::TRANSPARENT;
    v.window_shadow.color = Color32::TRANSPARENT;

    v
}

/// Apply everything to a context.
pub fn apply(ctx: &egui::Context, p: &Palette) {
    ctx.set_visuals(visuals(p));
    // `all_styles_mut` rather than the per-theme setter: the palette already
    // decides which theme is in force, so both of egui's style slots should
    // carry the same ramp and spacing.
    ctx.all_styles_mut(|style| {
        text_styles(style);
        style.spacing.item_spacing = egui::vec2(space::SP_4, space::SP_2);
        style.spacing.button_padding = egui::vec2(space::SP_4, space::SP_2);
        style.spacing.menu_margin = egui::Margin::same(space::SP_2 as i8);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::Theme;

    #[test]
    fn the_design_fonts_take_precedence_over_egui_defaults() {
        let fonts = fonts();

        assert_eq!(
            fonts.families[&FontFamily::Proportional][0],
            "hanken-regular"
        );
        assert_eq!(
            fonts.families[&FontFamily::Monospace][0],
            "jetbrains-regular"
        );
    }

    /// egui's own fallbacks must stay behind ours, or any glyph the design
    /// fonts lack renders as a tofu box — which is exactly the bug that showed
    /// up the first time this app was run.
    #[test]
    fn egui_fallbacks_are_kept_behind_the_design_fonts() {
        let fonts = fonts();

        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            assert!(
                fonts.families[&family].len() > 1,
                "{family:?} has no fallback behind the design font"
            );
        }
    }

    #[test]
    fn every_named_weight_resolves_to_a_registered_face() {
        let fonts = fonts();

        for family in [UI_MEDIUM, UI_SEMIBOLD, UI_BOLD, MONO_BOLD] {
            let faces = &fonts.families[&FontFamily::Name(family.into())];
            assert!(!faces.is_empty(), "{family} registers no face");
            for face in faces {
                assert!(
                    fonts.font_data.contains_key(face),
                    "{family} names missing face {face}"
                );
            }
        }
    }

    #[test]
    fn the_text_ramp_stays_in_product_sizes() {
        let mut style = egui::Style::default();
        text_styles(&mut style);

        for (name, id) in &style.text_styles {
            assert!(
                (text::FS_11..=text::FS_17).contains(&id.size),
                "{name:?} at {}px is outside the product range",
                id.size
            );
        }
    }

    #[test]
    fn body_and_monospace_use_different_families() {
        assert_ne!(ui(13.0).family, mono(13.0).family);
    }

    /// Each theme's visuals have to come from that theme's palette, or one of
    /// them silently renders with the other's surfaces.
    #[test]
    fn visuals_follow_the_palette_they_were_built_from() {
        for palette in [
            Palette::new(crate::tokens::Theme::Light),
            Palette::new(crate::tokens::Theme::Dark),
        ] {
            let v = visuals(&palette);

            assert_eq!(v.panel_fill, palette.bg_surface);
            assert_eq!(v.override_text_color, Some(palette.fg_primary));
            assert_eq!(v.selection.bg_fill, palette.bg_selected);
        }
    }

    #[test]
    fn the_two_themes_produce_different_visuals() {
        assert_ne!(
            visuals(&Palette::new(crate::tokens::Theme::Light)).panel_fill,
            visuals(&Palette::new(crate::tokens::Theme::Dark)).panel_fill
        );
    }

    #[test]
    fn dark_visuals_are_reported_as_dark() {
        assert!(visuals(&Palette::new(Theme::Dark)).dark_mode);
        assert!(!visuals(&Palette::new(Theme::Light)).dark_mode);
    }
}
