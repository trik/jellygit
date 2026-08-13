//! Colours.
//!
//! The graph palette is the one part of the theme that carries meaning rather
//! than decoration: adjacent branch lines have to stay distinguishable when
//! they run side by side, at a stroke less than two pixels wide.

use egui::Color32;

/// Branch line colours, indexed by [`jg_graph::Row::color`].
///
/// Ten hues spread around the wheel, kept at similar lightness and saturation
/// so no single branch shouts louder than the rest, and ordered so that
/// consecutively allocated lanes — which are the ones most likely to sit
/// next to each other — land far apart in hue.
pub const GRAPH: [Color32; 10] = [
    Color32::from_rgb(0x4A, 0x9E, 0xFF), // blue
    Color32::from_rgb(0xF2, 0x7A, 0x3D), // orange
    Color32::from_rgb(0x5C, 0xC9, 0x7A), // green
    Color32::from_rgb(0xE0, 0x5C, 0x8A), // pink
    Color32::from_rgb(0xB4, 0x8E, 0xF5), // violet
    Color32::from_rgb(0xE8, 0xC5, 0x4D), // yellow
    Color32::from_rgb(0x45, 0xC4, 0xC4), // teal
    Color32::from_rgb(0xF0, 0x6C, 0x6C), // red
    Color32::from_rgb(0x8E, 0xB8, 0x5C), // olive
    Color32::from_rgb(0x9A, 0x9A, 0xC8), // periwinkle
];

pub const ADDED: Color32 = Color32::from_rgb(0x5C, 0xC9, 0x7A);
pub const REMOVED: Color32 = Color32::from_rgb(0xF0, 0x6C, 0x6C);
pub const HUNK: Color32 = Color32::from_rgb(0x7A, 0x8A, 0xA8);

pub const LOCAL_BRANCH: Color32 = Color32::from_rgb(0x4A, 0x9E, 0xFF);
pub const REMOTE_BRANCH: Color32 = Color32::from_rgb(0x8A, 0x93, 0xA8);
pub const TAG: Color32 = Color32::from_rgb(0xE8, 0xC5, 0x4D);
pub const HEAD: Color32 = Color32::from_rgb(0x5C, 0xC9, 0x7A);

#[cfg(test)]
mod tests {
    use super::*;

    /// The layout hands out colour indices modulo `PALETTE_LEN`, so the palette
    /// has to have at least that many entries or indices would wrap early and
    /// two lanes would share a colour sooner than intended.
    #[test]
    fn the_palette_covers_every_index_the_layout_can_produce() {
        assert_eq!(GRAPH.len(), usize::from(jg_graph::PALETTE_LEN));
    }

    /// Neighbouring lanes get consecutive colour indices, so consecutive
    /// entries are the pair most likely to be seen side by side.
    #[test]
    fn consecutive_colours_are_distinguishable() {
        let distance = |a: Color32, b: Color32| {
            let d = |x: u8, y: u8| (f32::from(x) - f32::from(y)).powi(2);
            (d(a.r(), b.r()) + d(a.g(), b.g()) + d(a.b(), b.b())).sqrt()
        };

        for pair in GRAPH.windows(2) {
            assert!(
                distance(pair[0], pair[1]) > 90.0,
                "{:?} and {:?} are too close to tell apart in a thin line",
                pair[0],
                pair[1]
            );
        }
    }

    /// A dark UI is the default, so every line colour has to stay legible
    /// against it.
    #[test]
    fn graph_colours_are_bright_enough_for_a_dark_background() {
        for color in GRAPH {
            let luma = 0.2126 * f32::from(color.r())
                + 0.7152 * f32::from(color.g())
                + 0.0722 * f32::from(color.b());
            assert!(
                luma > 90.0,
                "{color:?} is too dark to read on a dark background"
            );
        }
    }
}
