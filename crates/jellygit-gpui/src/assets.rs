//! The icons, and where GPUI finds them.
//!
//! The design system's own glyphs, the same SVGs the egui app draws, are served
//! under `jellygit/`; everything else is asked of gpui-kit's assets, which its
//! components draw their own icons from.

use std::borrow::Cow;

use gpui_kit::{
    AnyElement, AssetSource, Hsla, IntoElement, Result, SharedString, Styled as _, px, svg,
};

/// One of the design system's glyphs. The whole set, as the tokens are: a
/// glyph no screen here draws yet is still part of the design system.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Branch,
    Check,
    Chevron,
    ChevronDown,
    Clock,
    Cloud,
    Commit,
    Down,
    Eye,
    EyeOff,
    File,
    Folder,
    History,
    Merge,
    Plus,
    Refresh,
    Search,
    Settings,
    Stash,
    Tag,
    Up,
    Warn,
    X,
}

macro_rules! glyphs {
    ($($icon:ident => $file:literal),* $(,)?) => {
        impl Icon {
            fn file(self) -> &'static str {
                match self {
                    $(Icon::$icon => $file,)*
                }
            }
        }

        /// The SVG for `name`, one of the files above.
        fn glyph(name: &str) -> Option<&'static [u8]> {
            match name {
                $($file => Some(include_bytes!(concat!("../../jellygit/assets/icons/", $file))),)*
                _ => None,
            }
        }
    };
}

glyphs! {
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

impl Icon {
    /// The glyph as gpui-kit's components take one, for a button.
    pub fn kit(self) -> gpui_kit::component::Icon {
        gpui_kit::component::Icon::empty().path(format!("jellygit/{}", self.file()))
    }

    /// The glyph at `size`, in `color`.
    pub fn el(self, size: f32, color: Hsla) -> AnyElement {
        svg()
            .path(format!("jellygit/{}", self.file()))
            .size(px(size))
            .flex_none()
            .text_color(color)
            .into_any_element()
    }
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path.strip_prefix("jellygit/") {
            Some(name) => Ok(glyph(name).map(Cow::Borrowed)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_is_served() {
        for icon in [Icon::Branch, Icon::Tag, Icon::Cloud, Icon::X, Icon::EyeOff] {
            let svg = Assets
                .load(&format!("jellygit/{}", icon.file()))
                .unwrap()
                .unwrap_or_else(|| panic!("{icon:?} is missing"));
            assert!(svg.starts_with(b"<svg") || svg.windows(4).any(|w| w == b"<svg"));
        }
    }

    #[test]
    fn anything_else_is_gpui_kits() {
        assert!(Assets.load("jellygit/nothing.svg").unwrap().is_none());
        assert!(Assets.load("icons/check.svg").unwrap().is_some());
    }
}
