//! The Jellygit design system, ported to Rust.
//!
//! Mirrors the token files of the *Jellygit Design System* project. The CSS
//! defines raw ramps once and layers semantic aliases over them per theme; this
//! keeps that shape, because it is what makes the two themes stay in step.
//!
//! Values are copied deliberately rather than generated. There are few enough
//! that a build step would cost more than it saves, and the tests below pin the
//! properties that actually matter — that the two themes define the same
//! surface, and that the lane colours stay legible.

// Each scale is ported whole, including steps nothing uses yet. A token module
// that only holds what today's screens happen to need stops being the design
// system and becomes a list of magic numbers, and the next screen reinvents the
// gaps.
#![allow(dead_code)]

use egui::Color32;

/// `#RRGGBB` at compile time, so the ramps below read like the CSS they mirror.
const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// `#RRGGBB` with an alpha fraction, for the translucent "jelly" fills.
///
/// Not premultiplied: these are painted over varying backgrounds, so they have
/// to blend at paint time rather than being flattened here. Not `const`,
/// because the unmultiplied constructor is not — which is why the ramps above
/// are all opaque and only the palettes use this.
fn hexa(rgb: u32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (rgb >> 16) as u8,
        (rgb >> 8) as u8,
        rgb as u8,
        (alpha * 255.0) as u8,
    )
}

/// Raw colour ramps. Semantic aliases in [`Palette`] point at these; nothing
/// outside this module should reach for a ramp directly.
pub mod ramp {
    use super::{Color32, hex};

    // Grape — primary brand.
    pub const GRAPE_100: Color32 = hex(0xE7E1FF);
    pub const GRAPE_200: Color32 = hex(0xCFC3FF);
    pub const GRAPE_300: Color32 = hex(0xB2A0FF);
    pub const GRAPE_400: Color32 = hex(0x957CFC);
    pub const GRAPE_500: Color32 = hex(0x7A5AF8);
    pub const GRAPE_600: Color32 = hex(0x6440E4);
    pub const GRAPE_700: Color32 = hex(0x4F30BC);

    // Coral — secondary.
    pub const CORAL_300: Color32 = hex(0xFF9E84);
    pub const CORAL_400: Color32 = hex(0xFF7A5C);

    // Slate — blue-shifted neutrals.
    pub const SLATE_0: Color32 = hex(0xFFFFFF);
    pub const SLATE_50: Color32 = hex(0xF5F5FA);
    pub const SLATE_100: Color32 = hex(0xEDEDF4);
    pub const SLATE_200: Color32 = hex(0xE0E0EB);
    pub const SLATE_300: Color32 = hex(0xC7C7D6);
    pub const SLATE_400: Color32 = hex(0x9C9CB0);
    pub const SLATE_500: Color32 = hex(0x74748A);
    pub const SLATE_600: Color32 = hex(0x55556A);
    pub const SLATE_850: Color32 = hex(0x212129);
    pub const SLATE_900: Color32 = hex(0x191921);
    pub const SLATE_950: Color32 = hex(0x121218);

    /// Lane 6's hue, which is deliberately *not* one of the greens below.
    ///
    /// It used to be `GREEN_500`/`GREEN_400` — the same bytes as the success
    /// colour and the diff's own add stripe — so a branch was drawn in the
    /// colour that means "this line was added". A lime rather than an emerald
    /// keeps a green-family hue in the ramp while standing 157 (light) and 135
    /// (dark) clear of the nearest green.
    pub const LIME_500: Color32 = hex(0x93B901);
    pub const LIME_400: Color32 = hex(0xBBE139);

    // Semantic hues — git states.
    pub const GREEN_300: Color32 = hex(0x6EE7A8);
    pub const GREEN_400: Color32 = hex(0x34D07E);
    pub const GREEN_500: Color32 = hex(0x17A85F);
    pub const GREEN_700: Color32 = hex(0x0C6C3D);
    pub const AMBER_400: Color32 = hex(0xF5B23C);
    pub const AMBER_500: Color32 = hex(0xD9931B);
    pub const RED_300: Color32 = hex(0xFF9C9C);
    pub const RED_400: Color32 = hex(0xF4666B);
    pub const RED_500: Color32 = hex(0xDC3A45);
    pub const RED_700: Color32 = hex(0x9B1F28);
    pub const CYAN_400: Color32 = hex(0x35C6E0);
    pub const CYAN_500: Color32 = hex(0x0FA3BF);
}

/// Spacing scale, on a 4px base. Product density lives in `SP_2`–`SP_5`.
pub mod space {
    pub const SP_1: f32 = 2.0;
    pub const SP_2: f32 = 4.0;
    pub const SP_3: f32 = 6.0;
    pub const SP_4: f32 = 8.0;
    pub const SP_5: f32 = 12.0;
    pub const SP_6: f32 = 16.0;
    pub const SP_7: f32 = 20.0;
    pub const SP_8: f32 = 24.0;
    pub const SP_9: f32 = 32.0;
}

/// Chrome metrics. The design system calls these load-bearing for the app kit,
/// so they are the sizes the window is actually built from.
pub mod chrome {
    pub const TOOLBAR_H: f32 = 44.0;
    pub const STATUSBAR_H: f32 = 26.0;
    pub const SIDEBAR_W: f32 = 264.0;
    pub const ROW_H: f32 = 28.0;
    pub const ROW_H_COMFORTABLE: f32 = 34.0;
    /// Horizontal distance between adjacent graph lanes.
    pub const LANE_W: f32 = 14.0;
}

/// Corner radii. Softly rounded — never pill-shaped panels, never square slabs.
pub mod radius {
    pub const XS: u8 = 3;
    pub const SM: u8 = 5;
    pub const MD: u8 = 7;
    pub const LG: u8 = 10;
    pub const PILL: u8 = 255;
}

/// Type sizes. Product surfaces live in 11–15px; the ramp goes on well past
/// this, but the sizes above are for marketing pages that are not built here.
pub mod text {
    pub const FS_11: f32 = 11.0;
    pub const FS_12: f32 = 12.0;
    pub const FS_13: f32 = 13.0;
    pub const FS_14: f32 = 14.0;
    pub const FS_15: f32 = 15.0;
    pub const FS_17: f32 = 17.0;
    /// The one size above the product range the app uses: the Clone screen's
    /// heading, which the design system sets at `--fs-24`.
    pub const FS_24: f32 = 24.0;

    /// Line height for UI text.
    pub const LH_UI: f32 = 1.4;
    /// Line height for code and diffs, which need more room to be scannable.
    pub const LH_CODE: f32 = 1.5;
}

/// Which of the two themes is in force.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    Light,
    #[default]
    Dark,
}

impl Theme {
    pub fn toggled(self) -> Self {
        match self {
            Theme::Light => Theme::Dark,
            Theme::Dark => Theme::Light,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Theme::Light => "Light",
            Theme::Dark => "Dark",
        }
    }
}

/// Branch-lane colours: eight hues, cycled by lane index.
///
/// Kept apart from [`Palette`] on purpose. The design system is explicit that
/// lane colour comes from this ramp and never from the semantic one, so that a
/// branch never reads as an error.
#[derive(Clone, Copy, Debug)]
pub struct Lanes([Color32; LANE_COUNT]);

/// Number of lane hues. [`jg_graph::PALETTE_LEN`] must agree with this, which
/// the tests check.
pub const LANE_COUNT: usize = 8;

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
///
/// Resolving up front means no call site has to know which theme is active, and
/// adding a colour to one theme without the other stops compiling.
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
        match theme {
            Theme::Light => Self::light(),
            Theme::Dark => Self::dark(),
        }
    }

    pub fn light() -> Self {
        use ramp::*;
        Self {
            theme: Theme::Light,

            bg_app: SLATE_50,
            bg_surface: SLATE_0,
            bg_raised: SLATE_0,
            bg_sunken: SLATE_100,
            bg_hover: hexa(0x191921, 0.045),
            bg_active: hexa(0x191921, 0.075),
            bg_selected: hexa(0x7A5AF8, 0.14),

            fg_primary: SLATE_900,
            fg_secondary: SLATE_600,
            fg_muted: SLATE_400,

            border_subtle: SLATE_200,
            border_default: SLATE_300,

            accent: GRAPE_500,
            accent_hover: GRAPE_600,
            accent_fg: SLATE_0,
            accent_soft: hexa(0x7A5AF8, 0.14),

            success: GREEN_500,
            warning: AMBER_500,
            danger: RED_500,
            info: CYAN_500,
            danger_bg: hexa(0xF4666B, 0.14),

            diff_add_bg: hexa(0x34D07E, 0.13),
            diff_add_fg: GREEN_700,
            diff_add_gutter: hexa(0x34D07E, 0.30),
            diff_del_bg: hexa(0xF4666B, 0.13),
            diff_del_fg: RED_700,
            diff_del_gutter: hexa(0xF4666B, 0.30),
            diff_ctx_fg: SLATE_500,

            lanes: Lanes([
                hex(0x7A5AF8),
                hex(0xFF7A5C),
                hex(0x0FA3BF),
                hex(0xE0568F),
                hex(0x4C8DFF),
                ramp::LIME_500,
                hex(0xB07CE8),
                hex(0xD9931B),
            ]),
            lane_dim: 0.42,
        }
    }

    pub fn dark() -> Self {
        use ramp::*;
        Self {
            theme: Theme::Dark,

            bg_app: SLATE_950,
            bg_surface: SLATE_900,
            bg_raised: SLATE_850,
            bg_sunken: hex(0x0D0D12),
            bg_hover: hexa(0xFFFFFF, 0.055),
            bg_active: hexa(0xFFFFFF, 0.09),
            bg_selected: hexa(0x7A5AF8, 0.20),

            fg_primary: hex(0xECECF4),
            fg_secondary: hex(0xA5A5BA),
            fg_muted: hex(0x6E6E85),

            border_subtle: hexa(0xFFFFFF, 0.07),
            border_default: hexa(0xFFFFFF, 0.13),

            accent: GRAPE_400,
            accent_hover: GRAPE_300,
            accent_fg: hex(0x14101F),
            accent_soft: hexa(0x7A5AF8, 0.20),

            success: GREEN_400,
            warning: AMBER_400,
            danger: RED_400,
            info: CYAN_400,
            danger_bg: hexa(0xF4666B, 0.18),

            diff_add_bg: hexa(0x34D07E, 0.15),
            diff_add_fg: GREEN_300,
            diff_add_gutter: hexa(0x34D07E, 0.38),
            diff_del_bg: hexa(0xF4666B, 0.15),
            diff_del_fg: RED_300,
            diff_del_gutter: hexa(0xF4666B, 0.38),
            diff_ctx_fg: hex(0x6E6E85),

            lanes: Lanes([
                hex(0x957CFC),
                hex(0xFF9E84),
                hex(0x35C6E0),
                hex(0xF27CAB),
                hex(0x79A9FF),
                ramp::LIME_400,
                hex(0xC79BF5),
                hex(0xF5B23C),
            ]),
            lane_dim: 0.38,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ramp::{GREEN_300, GREEN_400, GREEN_500, GREEN_700, RED_400};
    use super::*;

    fn luma(c: Color32) -> f32 {
        0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b())
    }

    fn distance(a: Color32, b: Color32) -> f32 {
        let d = |x: u8, y: u8| (f32::from(x) - f32::from(y)).powi(2);
        (d(a.r(), b.r()) + d(a.g(), b.g()) + d(a.b(), b.b())).sqrt()
    }

    fn both() -> [Palette; 2] {
        [Palette::light(), Palette::dark()]
    }

    #[test]
    fn a_theme_resolves_to_its_own_palette() {
        assert_eq!(Palette::new(Theme::Light).theme, Theme::Light);
        assert_eq!(Palette::new(Theme::Dark).theme, Theme::Dark);
    }

    #[test]
    fn toggling_twice_returns_to_the_start() {
        assert_eq!(Theme::Dark.toggled(), Theme::Light);
        assert_eq!(Theme::Dark.toggled().toggled(), Theme::Dark);
    }

    /// The layout hands out lane indices modulo its own palette length. If the
    /// two disagree, either colours repeat sooner than intended or an index
    /// runs off the end of the ramp.
    #[test]
    fn the_lane_ramp_matches_what_the_layout_hands_out() {
        assert_eq!(LANE_COUNT, usize::from(jg_graph::PALETTE_LEN));
    }

    #[test]
    fn lane_colours_cycle_rather_than_running_off_the_end() {
        for palette in both() {
            assert_eq!(palette.lanes.get(0), palette.lanes.get(8));
            assert_eq!(palette.lanes.get(3), palette.lanes.get(11));
            // Must not panic for any index the layout can produce.
            let _ = palette.lanes.get(u16::MAX);
        }
    }

    /// Lanes are allocated in order, so neighbouring branches get neighbouring
    /// ramp entries — the pair most likely to be seen side by side.
    #[test]
    fn consecutive_lane_colours_are_distinguishable() {
        for palette in both() {
            for pair in palette.lanes.all().windows(2) {
                assert!(
                    distance(pair[0], pair[1]) > 90.0,
                    "{:?}: {:?} and {:?} are too close to tell apart at a 2px stroke",
                    palette.theme,
                    pair[0],
                    pair[1]
                );
            }
        }
    }

    /// Lane colours have to carry against whichever background they sit on, or a
    /// branch line disappears on one theme.
    #[test]
    fn lane_colours_carry_against_their_own_background() {
        for palette in both() {
            let background = luma(palette.bg_surface);
            for lane in palette.lanes.all() {
                assert!(
                    (luma(*lane) - background).abs() > 45.0,
                    "{:?}: {lane:?} is too close in lightness to the background it is drawn on",
                    palette.theme
                );
            }
        }
    }

    /// Every colour in the palette that means *added* or *removed*, *good* or
    /// *bad*. A lane colour is arbitrary — it identifies a line of development
    /// and nothing more — so being one of these is a lie about the lane.
    fn semantic(p: &Palette) -> [Color32; 6] {
        [
            p.success,
            p.danger,
            p.diff_add_fg,
            p.diff_del_fg,
            GREEN_400,
            RED_400,
        ]
    }

    /// The one thing that is indefensible rather than merely close: a lane
    /// drawn in exactly the colour the diff uses for *added*.
    ///
    /// It was, until 2026-08-23 — lane 6 was `#34D07E` on dark, which is
    /// `GREEN_400`, which is the success green and the diff's own stripe. Not
    /// similar to it; the same bytes.
    #[test]
    fn no_lane_is_a_semantic_colour() {
        for palette in both() {
            for (n, lane) in palette.lanes.all().iter().enumerate() {
                for meaning in semantic(&palette) {
                    assert_ne!(
                        *lane,
                        meaning,
                        "{:?}: lane {} is a semantic colour, so a branch reads as a verdict",
                        palette.theme,
                        n + 1
                    );
                }
            }
        }
    }

    /// Green is the strongest colour signal in the interface — it means a line
    /// was added — and the commit detail pane puts an avatar and its ref badges
    /// directly above a file list of green `+N`. No lane may be near it.
    ///
    /// The floor is 80 because lane 3 is a teal and genuinely sits 86 from the
    /// nearest green; anything stricter would be asserting that the ramp has no
    /// cool colours in it. The red side is deliberately *not* asserted — see
    /// the note below.
    #[test]
    fn no_lane_is_confusable_with_the_diff_green() {
        let greens = [GREEN_300, GREEN_400, GREEN_500, GREEN_700];

        for palette in both() {
            for (n, lane) in palette.lanes.all().iter().enumerate() {
                for green in greens {
                    assert!(
                        distance(*lane, green) > 80.0,
                        "{:?}: lane {} sits {:.0} from a diff green",
                        palette.theme,
                        n + 1,
                        distance(*lane, green)
                    );
                }
            }
        }
    }

    // NOTE: the red side is deliberately not asserted, and `graph.css`'s claim
    // that the ramp was "chosen for ... distance from the add/delete green +
    // red used in diffs" is only half true even now. Lane 2 (coral) sits
    // CIEDE2000 8.7 from the diff's `−` text on dark and lane 4 (pink) 13.9.
    //
    // That is not an oversight left to fix later: it was measured, and the
    // rule as stated is not satisfiable. Lanes have to be light enough to read
    // on their own background, which pins them to a narrow band; the diffs
    // claim the green and the red; eight hues over what is left then collide
    // with each other. Holding every lane 25 away from every diff colour fails
    // on both themes, and the best ramp that holds 22 is muddy
    // (`#6E5629`, `#84915C`). A search that keeps each lane near its original
    // hue does worse still — it makes lane 6 orange on light and pink on dark,
    // so a lane would change colour between themes, which destroys the one
    // thing a lane colour is for.
    //
    // So: a warm lane near a red is accepted and readable. A lane that *is*
    // the green is not, and that is what the two tests above hold.

    /// Text has to be readable on the surface it is drawn on. Primary text is
    /// held to a stricter separation than muted text, which is muted by design.
    #[test]
    fn foreground_colours_separate_from_their_background() {
        for palette in both() {
            let background = luma(palette.bg_surface);
            for (name, fg, floor) in [
                ("primary", palette.fg_primary, 120.0),
                ("secondary", palette.fg_secondary, 60.0),
                ("muted", palette.fg_muted, 40.0),
            ] {
                assert!(
                    (luma(fg) - background).abs() > floor,
                    "{:?}: {name} text does not separate from the surface",
                    palette.theme
                );
            }
        }
    }

    /// The two themes are inversions of each other; if one stops being lighter
    /// than the other, something has been pasted into the wrong constructor.
    #[test]
    fn light_is_lighter_than_dark() {
        assert!(luma(Palette::light().bg_app) > luma(Palette::dark().bg_app));
        assert!(luma(Palette::light().fg_primary) < luma(Palette::dark().fg_primary));
    }

    /// The translucent fills are meant to tint what is behind them. Fully
    /// opaque ones would cover the row highlight and the graph lines.
    #[test]
    fn jelly_fills_stay_translucent() {
        for palette in both() {
            for (name, fill) in [
                ("selection", palette.bg_selected),
                ("accent-soft", palette.accent_soft),
                ("diff-add", palette.diff_add_bg),
                ("diff-delete", palette.diff_del_bg),
            ] {
                assert!(
                    fill.a() < 255,
                    "{:?}: the {name} fill is opaque and would hide what it sits on",
                    palette.theme
                );
            }
        }
    }

    #[test]
    fn dimmed_lanes_stay_visible() {
        for palette in both() {
            assert!(
                (0.25..0.6).contains(&palette.lane_dim),
                "{:?}: dimming would erase the lane rather than de-emphasise it",
                palette.theme
            );
        }
    }
}
