//! The design system's icon set.
//!
//! These are the glyphs from `ui_kits/app/kit.jsx`'s `I` object, copied out as
//! standalone SVG files with their path data untouched — 24×24, 1.5px stroke,
//! round caps and joins. Rendering them through `resvg` rather than painting
//! them by hand is the one place this port reaches for a library instead of a
//! `Painter`: a line or a circle would be a few lines of code, but the gear,
//! the folder and the tag are bezier paths that would be copied wrong sooner or
//! later, and copying them wrong is invisible until somebody looks.
//!
//! **They are stroked white on purpose.** egui tints by multiplying, and white
//! is the identity for that — so one asset serves every colour the interface
//! needs, and a glyph inherits the palette rather than pinning a colour of its
//! own.

use egui::{Color32, ImageSource, Vec2, include_image};

/// The sizes the design system draws icons at, named for where they appear.
// Ported whole, so that wanting a glyph is never a reason to go back to the
// design system and copy path data out by hand a second time.
#[allow(dead_code)]
pub mod size {
    /// Inside a `RefLabel`, beside a branch or tag name.
    pub const REF: f32 = 11.0;
    /// A row in one of the sidebar's lists.
    pub const ROW: f32 = 13.0;
    /// Beside a `Button`'s label.
    pub const BUTTON: f32 = 14.0;
    /// A screen in the sidebar's navigation.
    pub const SCREEN: f32 = 15.0;
    /// A bare `IconButton`, with no label to sit beside.
    pub const ACTION: f32 = 16.0;
}

macro_rules! icons {
    ($($variant:ident => $file:literal,)*) => {
        /// A glyph from the design system's set.
        ///
        /// All 23 are here whether or not the interface draws them yet: the set
        /// is the design system's, not this app's, and half-porting it would
        /// mean coming back for the path data every time a screen grows a
        /// button.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[allow(dead_code)]
        pub enum Icon {
            $($variant,)*
        }

        impl Icon {
            fn source(self) -> ImageSource<'static> {
                match self {
                    $(Icon::$variant => include_image!(concat!("../assets/icons/", $file)),)*
                }
            }
        }
    };
}

icons! {
    Branch => "branch.svg",
    Check => "check.svg",
    Chevron => "chevron.svg",
    ChevronDown => "chevron-down.svg",
    Clock => "clock.svg",
    Cloud => "cloud.svg",
    Commit => "commit.svg",
    Down => "down.svg",
    Eye => "eye.svg",
    EyeOff => "eye-off.svg",
    File => "file.svg",
    Folder => "folder.svg",
    Gauge => "gauge.svg",
    GitPr => "gitpr.svg",
    History => "history.svg",
    Merge => "merge.svg",
    Plus => "plus.svg",
    Refresh => "refresh.svg",
    Search => "search.svg",
    Settings => "settings.svg",
    Stash => "stash.svg",
    Tag => "tag.svg",
    Up => "up.svg",
    Warn => "warn.svg",
    X => "x.svg",
}

/// `icon` at `size`, in `color`.
pub fn image(icon: Icon, size: f32, color: Color32) -> egui::Image<'static> {
    egui::Image::new(icon.source())
        // Exact rather than fitted: these are laid out beside text on a shared
        // baseline, and a glyph that sized itself to its own aspect ratio would
        // put every row a different height.
        .fit_to_exact_size(Vec2::splat(size))
        .tint(color)
}
