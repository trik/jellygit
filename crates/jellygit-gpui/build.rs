//! The application icon, rendered from the design system's SVGs so that they
//! stay the only copy of the mark in the repository. They live with the egui
//! app for now, and move here when it goes.
//!
//! Two things come out of it: a 256px PNG the window shows in its title bar
//! and the taskbar, and — on Windows — an `.ico` linked into the executable,
//! which is what Explorer, a shortcut and the Start menu show before the
//! program has ever run.

use std::path::{Path, PathBuf};

use resvg::{tiny_skia, usvg};

/// Which drawing each size is made from. The design's rule: the glowing mark
/// above 40px, the flat one at or below, and the favicon — heavier strokes, so
/// the tentacles survive — at the smallest sizes.
const SIZES: &[(u32, &str)] = &[
    (16, "favicon.svg"),
    (20, "favicon.svg"),
    (24, "favicon.svg"),
    (32, "logo-flat.svg"),
    (40, "logo-flat.svg"),
    (48, "logo.svg"),
    (64, "logo.svg"),
    (128, "logo.svg"),
    (256, "logo.svg"),
];

fn main() {
    let logo = Path::new("../jellygit/assets/logo");
    println!("cargo::rerun-if-changed={}", logo.display());
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));

    let images: Vec<(u32, Vec<u8>)> = SIZES
        .iter()
        .map(|&(size, file)| (size, render(&logo.join(file), size)))
        .collect();

    let largest = &images.last().expect("at least one size").1;
    std::fs::write(out.join("icon-256.png"), largest).expect("write the window icon");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let ico = out.join("jellygit.ico");
        std::fs::write(&ico, ico_file(&images)).expect("write the icon file");
        let rc = out.join("jellygit.rc");
        // Forward slashes: the resource compiler reads backslashes in a
        // quoted string as escapes.
        let path = ico.display().to_string().replace('\\', "/");
        std::fs::write(&rc, format!("1 ICON \"{path}\"\n")).expect("write the resource script");
        embed_resource::compile(&rc, embed_resource::NONE)
            .manifest_optional()
            .expect("compile the icon into the executable");
    }
}

/// `file` drawn at `size` pixels square, as a PNG.
fn render(file: &Path, size: u32) -> Vec<u8> {
    let svg = std::fs::read(file).unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default())
        .unwrap_or_else(|e| panic!("parse {}: {e}", file.display()));
    let mut pixmap = tiny_skia::Pixmap::new(size, size).expect("a non-empty size");
    let scale = size as f32 / tree.size().width().max(tree.size().height());
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().expect("encode the icon")
}

/// An `.ico` holding each image as a PNG, which every Windows since Vista
/// reads: a six-byte header, a sixteen-byte entry per image, then the images.
fn ico_file(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // an icon, not a cursor
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());

    let mut offset = 6 + 16 * images.len() as u32;
    for (size, png) in images {
        // A side of 256 does not fit the byte it goes in, and is written 0.
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in images {
        out.extend_from_slice(png);
    }
    out
}
