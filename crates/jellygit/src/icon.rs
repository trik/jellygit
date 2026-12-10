//! The jellygit mark, which `build.rs` draws from the logo's SVGs, on every
//! platform the way each one wants it:
//!
//! - Windows takes the window's icon from the one `build.rs` embeds in the
//!   executable, so there is nothing to do here.
//! - X11 takes it as pixels, handed to the window as it opens.
//! - Wayland takes it from the desktop entry named by the window's app id.
//! - macOS shows the application's in the Dock: a bare binary, outside an
//!   `.app` bundle, has none until it is given one.

use std::sync::Arc;

/// The mark at 256px, as `build.rs` wrote it.
const PNG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon-256.png"));

/// What a desktop entry and the window manager know the app by.
pub const APP_ID: &str = "jellygit";

/// The mark as the pixels a window takes, for X11. `None` would only mean
/// `build.rs` wrote something other than a PNG, and a window without its icon
/// is better than no window.
pub fn pixels() -> Option<Arc<image::RgbaImage>> {
    image::load_from_memory_with_format(PNG, image::ImageFormat::Png)
        .ok()
        .map(|i| Arc::new(i.into_rgba8()))
}

/// Put the mark in the Dock. Called once the application has started, on the
/// main thread, which AppKit requires.
#[cfg(target_os = "macos")]
pub fn show_in_dock() {
    use objc2::{AllocAnyThread as _, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(PNG);
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
        return;
    };
    // SAFETY: on the main thread, as the marker proves, with an image that
    // lives as long as AppKit keeps it — it retains what it is given.
    unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&image)) };
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_mark_decodes_at_its_size() {
        let pixels = super::pixels().expect("build.rs writes a PNG");
        assert_eq!(pixels.dimensions(), (256, 256));
    }
}
