//! The design system's shared pieces, translated.
//!
//! For eleven milestones this port had no component layer at all, on the
//! grounds that in immediate mode a "component" is usually a few lines and
//! wrapping one against a single call site is designing in the dark. That was
//! the right call while it held. It stopped holding once every screen wanted a
//! button with an icon in it and the interface had drifted into being text and
//! nothing else — so the pieces the design system actually names live here, and
//! screens call them rather than each inventing a rectangle.

use egui::{Align, Align2, Color32, Layout, Response, RichText, Sense, Ui, Vec2, pos2, vec2};

use crate::icons::{self, Icon};
use crate::style;
use crate::tokens::{Palette, radius, space, text};

/// The design system's `Button` variants, which differ in how loudly they ask
/// to be pressed rather than in what they do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// The one thing this screen is for. One per screen, at most.
    Primary,
    /// Everything else with a border around it.
    Secondary,
    /// Available, but not asking: no fill and no border until hovered.
    Ghost,
    /// Destructive, and drawn so nobody presses it by accident.
    Danger,
}

impl Variant {
    /// Fill, text and border, before hover.
    fn colors(self, p: &Palette) -> (Color32, Color32, Color32) {
        match self {
            Variant::Primary => (p.accent, p.accent_fg, Color32::TRANSPARENT),
            Variant::Secondary => (p.bg_surface, p.fg_primary, p.border_default),
            Variant::Ghost => (Color32::TRANSPARENT, p.fg_secondary, Color32::TRANSPARENT),
            Variant::Danger => (p.danger, Color32::WHITE, Color32::TRANSPARENT),
        }
    }
}

/// The design system's `BTN_S` scale: height, horizontal padding, type size and
/// the gap between an icon and its label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// Actions that sit inside a pane rather than commanding one.
    Small,
    /// The toolbar, and anything asking to be pressed.
    Medium,
}

impl Size {
    fn metrics(self) -> (f32, f32, f32, f32) {
        match self {
            Size::Small => (24.0, 8.0, text::FS_12, 5.0),
            Size::Medium => (30.0, 12.0, text::FS_13, 6.0),
        }
    }
}

/// A button, with an optional icon before its label.
pub fn button(
    ui: &mut Ui,
    p: &Palette,
    variant: Variant,
    size: Size,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
) -> Response {
    let (height, pad, fs, gap) = size.metrics();
    let font = style::medium(fs);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let icon_w = icon.map(|_| icons::size::BUTTON + gap).unwrap_or_default();
    let (rect, response) = ui.allocate_exact_size(
        vec2(pad * 2.0 + icon_w + galley.rect.width(), height),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );

    let (mut fill, mut fg, border) = variant.colors(p);
    if !enabled {
        // The design system fades a disabled button rather than recolouring it,
        // so it still reads as the same control.
        fill = fill.gamma_multiply(0.45);
        fg = fg.gamma_multiply(0.45);
    } else if response.hovered() {
        fill = match variant {
            Variant::Primary => p.accent_hover,
            Variant::Danger => p.danger,
            _ => p.bg_hover,
        };
    }

    let painter = ui.painter();
    painter.rect(
        rect,
        radius::MD,
        fill,
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let mut x = rect.min.x + pad;
    if let Some(icon) = icon {
        let at = egui::Rect::from_center_size(
            pos2(x + icons::size::BUTTON / 2.0, rect.center().y),
            Vec2::splat(icons::size::BUTTON),
        );
        icons::image(icon, icons::size::BUTTON, fg).paint_at(ui, at);
        x += icons::size::BUTTON + gap;
    }
    ui.painter().galley(
        pos2(x, rect.center().y - galley.rect.height() / 2.0),
        galley,
        fg,
    );

    response
}

/// A square button with no label, for an action whose glyph is the whole
/// message. The design system gives it a tooltip rather than text.
pub fn icon_button(ui: &mut Ui, p: &Palette, icon: Icon, active: bool) -> Response {
    const PX: f32 = 28.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(PX), Sense::click());

    let fill = if active {
        p.bg_selected
    } else if response.hovered() {
        p.bg_hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, radius::MD, fill);

    let tint = if active { p.accent } else { p.fg_secondary };
    let at = egui::Rect::from_center_size(rect.center(), Vec2::splat(icons::size::ACTION));
    icons::image(icon, icons::size::ACTION, tint).paint_at(ui, at);

    response
}

/// A `Badge`: a pill of count or state, in one of the semantic tones.
pub fn pill(ui: &Ui, at: egui::Rect, text: &str, tone: Color32, soft: Color32) -> f32 {
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), style::semibold(11.0), Color32::PLACEHOLDER);
    let w = galley.rect.width() + 14.0;
    let rect = egui::Rect::from_min_size(at.min, vec2(w, 18.0));
    ui.painter().rect_filled(rect, radius::PILL, soft);
    ui.painter().galley(
        pos2(
            rect.min.x + 7.0,
            rect.center().y - galley.rect.height() / 2.0,
        ),
        galley,
        tone,
    );
    w
}

/// Initials for an author, as the design system's `Avatar` derives them: the
/// first letter of the first two words.
pub fn initials(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

/// Which lane colour an author gets, from the design system's own hash — so the
/// same person is the same colour in every list, without storing anything.
pub fn author_lane(name: &str) -> u16 {
    let mut h: u32 = 0;
    for byte in name.bytes() {
        h = h.wrapping_mul(31).wrapping_add(byte as u32);
    }
    (h % 8) as u16
}

/// A circle of initials, in `color` — which the caller resolves so that a row
/// the search has faded fades its avatar with everything else on it.
pub fn avatar(painter: &egui::Painter, center: egui::Pos2, size: f32, name: &str, color: Color32) {
    painter.circle_filled(center, size / 2.0, color.gamma_multiply(0.22));
    painter.text(
        center,
        Align2::CENTER_CENTER,
        initials(name),
        style::semibold((size * 0.42).round()),
        color,
    );
}

/// A row in one of the sidebar's lists: 26px tall, an icon, a label, and a rule
/// inside the left edge when it is the one selected.
pub fn sidebar_row(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    label: &str,
    badge: Option<(String, Color32, Color32)>,
    active: bool,
) -> Response {
    const H: f32 = 26.0;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::click());

    if active {
        ui.painter().rect_filled(rect, radius::XS, p.bg_selected);
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.min, vec2(2.0, rect.height())),
            0,
            p.accent,
        );
    } else if response.hovered() {
        ui.painter().rect_filled(rect, radius::XS, p.bg_hover);
    }

    let fg = if active { p.fg_primary } else { p.fg_secondary };
    let x = rect.min.x + space::SP_3;
    let at = egui::Rect::from_center_size(
        pos2(x + icons::size::SCREEN / 2.0, rect.center().y),
        Vec2::splat(icons::size::SCREEN),
    );
    icons::image(icon, icons::size::SCREEN, fg).paint_at(ui, at);

    ui.painter().text(
        pos2(x + icons::size::SCREEN + 7.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        if active {
            style::medium(text::FS_12)
        } else {
            style::ui(text::FS_12)
        },
        fg,
    );

    if let Some((text, tone, soft)) = badge {
        let w = ui
            .painter()
            .layout_no_wrap(text.clone(), style::semibold(11.0), Color32::PLACEHOLDER)
            .rect
            .width()
            + 14.0;
        pill(
            ui,
            egui::Rect::from_min_size(
                pos2(rect.max.x - space::SP_3 - w, rect.center().y - 9.0),
                vec2(w, 18.0),
            ),
            &text,
            tone,
            soft,
        );
    }

    response
}

/// The design system's `Panel`: a bordered, rounded surface with an uppercase
/// title bar and its actions at the right.
///
/// This is what the port has been missing more than any single control. The
/// design frames every region of every screen in one of these, and drawing them
/// flat instead — separated by rules and whitespace alone — is most of why the
/// interface read as bare next to its own mockups. A panel says *this content
/// is one thing*, which a separator only implies.
pub fn panel<R>(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    actions: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    const HEADER_H: f32 = 34.0;

    egui::Frame::new()
        .fill(p.bg_surface)
        .stroke(egui::Stroke::new(1.0, p.border_subtle))
        .corner_radius(radius::LG)
        .show(ui, |ui| {
            // The header is a fixed band, so a long title or a tall action
            // cannot push the content down and leave the panels beside each
            // other misaligned.
            ui.spacing_mut().item_spacing.y = 0.0;
            let width = ui.available_width();
            ui.allocate_ui(vec2(width, HEADER_H), |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add_space(space::SP_4);
                    ui.label(
                        RichText::new(title.to_uppercase())
                            .font(style::semibold(text::FS_12))
                            .color(p.fg_muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(space::SP_2);
                        actions(ui);
                    });
                });
            });

            // The rule under it, drawn edge to edge rather than inset, so the
            // header reads as a band across the panel and not as a box inside
            // one.
            let y = ui.cursor().min.y;
            ui.painter().hline(
                ui.max_rect().x_range(),
                y,
                egui::Stroke::new(1.0, p.border_subtle),
            );
            ui.add_space(1.0);

            body(ui)
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_are_the_first_letters_of_the_first_two_words() {
        assert_eq!(initials("Ada Lovelace"), "AL");
        assert_eq!(initials("Grace Brewster Murray Hopper"), "GB");
    }

    #[test]
    fn one_name_gives_one_letter() {
        assert_eq!(initials("Marco"), "M");
    }

    #[test]
    fn nobody_gives_nothing_rather_than_panicking() {
        assert_eq!(initials(""), "");
        assert_eq!(initials("   "), "");
    }

    #[test]
    fn initials_are_upper_case_however_the_name_was_written() {
        assert_eq!(initials("ada lovelace"), "AL");
    }

    #[test]
    fn a_name_that_is_not_ascii_still_gives_an_initial() {
        assert_eq!(initials("Ólafur Þórðarson"), "ÓÞ");
    }

    #[test]
    fn the_same_author_always_gets_the_same_lane() {
        assert_eq!(author_lane("Ada Lovelace"), author_lane("Ada Lovelace"));
    }

    #[test]
    fn a_lane_is_always_one_the_palette_has() {
        for name in ["Ada", "Grace Hopper", "", "Ólafur"] {
            assert!(author_lane(name) < 8, "{name} fell outside the ramp");
        }
    }
}
