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

    /// Fill under the pointer.
    fn hover_fill(self, p: &Palette) -> Color32 {
        match self {
            Variant::Primary => p.accent_hover,
            Variant::Danger => p.danger,
            _ => p.bg_hover,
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
        fill = variant.hover_fill(p);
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

/// A [`button`] with a menu arrow inside it at the right, past a hairline:
/// two click targets drawn as one control, each lighting up on its own.
///
/// Returns the button's response, then the arrow's, for a menu to hang from.
pub fn split_button(
    ui: &mut Ui,
    p: &Palette,
    variant: Variant,
    size: Size,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
) -> (Response, Response) {
    let (height, pad, fs, gap) = size.metrics();
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), style::medium(fs), Color32::PLACEHOLDER);
    let icon_w = icon.map(|_| icons::size::BUTTON + gap).unwrap_or_default();
    let main_w = pad * 2.0 + icon_w + galley.rect.width();
    let arrow_w = icons::size::BUTTON + pad;

    let (rect, _) = ui.allocate_exact_size(vec2(main_w + arrow_w, height), Sense::hover());
    let main_rect = egui::Rect::from_min_size(rect.min, vec2(main_w, height));
    let arrow_rect = egui::Rect::from_min_max(pos2(main_rect.max.x, rect.min.y), rect.max);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let main = ui.interact(main_rect, ui.id().with(("split", label)), sense);
    let arrow = ui.interact(arrow_rect, ui.id().with(("split-arrow", label)), sense);

    let (mut fill, mut fg, border) = variant.colors(p);
    if !enabled {
        fill = fill.gamma_multiply(0.45);
        fg = fg.gamma_multiply(0.45);
    }
    let painter = ui.painter();
    painter.rect(
        rect,
        radius::MD,
        fill,
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    // Only the half under the pointer lights up, rounded on its outer side
    // alone, so it is plain which of the two a click will reach.
    let left = egui::CornerRadius {
        nw: radius::MD,
        sw: radius::MD,
        ne: 0,
        se: 0,
    };
    let right = egui::CornerRadius {
        nw: 0,
        sw: 0,
        ne: radius::MD,
        se: radius::MD,
    };
    if enabled && main.hovered() {
        painter.rect_filled(main_rect, left, variant.hover_fill(p));
    } else if enabled && arrow.hovered() {
        painter.rect_filled(arrow_rect, right, variant.hover_fill(p));
    }
    painter.vline(
        main_rect.max.x,
        (rect.min.y + 7.0)..=(rect.max.y - 7.0),
        egui::Stroke::new(1.0, fg.gamma_multiply(0.35)),
    );

    let mut x = main_rect.min.x + pad;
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
    let at = egui::Rect::from_center_size(arrow_rect.center(), Vec2::splat(icons::size::BUTTON));
    icons::image(Icon::ChevronDown, icons::size::BUTTON, fg).paint_at(ui, at);

    (main, arrow)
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
///
/// The icon is optional because the design system's settings tabs are this row
/// without one — same height, same selected treatment, same accent rule — and
/// writing that out a second time would be two copies of the thing to keep
/// agreeing.
pub fn sidebar_row(
    ui: &mut Ui,
    p: &Palette,
    icon: Option<Icon>,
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
    let mut text_x = x + space::SP_3;
    if let Some(icon) = icon {
        let at = egui::Rect::from_center_size(
            pos2(x + icons::size::SCREEN / 2.0, rect.center().y),
            Vec2::splat(icons::size::SCREEN),
        );
        icons::image(icon, icons::size::SCREEN, fg).paint_at(ui, at);
        text_x = x + icons::size::SCREEN + 7.0;
    }

    ui.painter().text(
        pos2(text_x, rect.center().y),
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

/// A ref in one of the sidebar's lists: its name, in the colour of what it is,
/// on a chip that hugs it.
///
/// Drawn by hand rather than with `ui.selectable_label` because that one
/// changes size: egui gives a button *without* a frame two pixels less than the
/// same button with one, and a selectable label has no frame until it is
/// selected or pointed at. So every ref grew as the pointer crossed it and the
/// sections below it stepped down — reported as the hover highlight "adding
/// padding". The chip here is allocated at one height in every state and only
/// its fill changes.
pub fn ref_row(ui: &mut Ui, p: &Palette, name: &str, color: Color32, head: bool) -> Response {
    const H: f32 = 24.0;
    const PAD_X: f32 = space::SP_4;

    // Mono, and the exact name git prints — a ref is an identifier the user
    // will retype, not prose. Branch names get long, so one name is one row,
    // truncated: the list stays scannable instead of reflowing as names wrap.
    let mut job = egui::text::LayoutJob::single_section(
        name.to_owned(),
        egui::TextFormat {
            font_id: if head {
                style::mono_bold(text::FS_12)
            } else {
                style::mono(text::FS_12)
            },
            color,
            ..Default::default()
        },
    );
    job.wrap =
        egui::text::TextWrapping::truncate_at_width((ui.available_width() - 2.0 * PAD_X).max(0.0));
    let galley = ui.painter().layout_job(job);

    // Hugging the name rather than filling the sidebar, because a ref is a
    // chip: the width says how long the name is, which is worth seeing.
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.rect.width() + 2.0 * PAD_X, H), Sense::click());

    if head {
        ui.painter().rect_filled(rect, radius::SM, p.bg_selected);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, radius::SM, p.bg_hover);
    }
    ui.painter().galley(
        pos2(
            rect.min.x + PAD_X,
            rect.center().y - galley.rect.height() / 2.0,
        ),
        galley,
        color,
    );

    response
}

/// How far each level of a ref folder steps in.
pub const INDENT: f32 = space::SP_5;

/// Height of a row in the refs lists, folder or ref.
const LINE_H: f32 = 24.0;

/// What a row in the refs lists was asked to do, besides its own click.
pub struct RefLine {
    /// The ref's chip: a click selects, a right-click opens what can be done.
    pub response: Response,
    /// The eye at the end of the row was clicked.
    pub toggled: bool,
}

/// A ref in the refs lists: [`ref_row`]'s chip, `indent` in from the left, and
/// an eye at the end that hides it from the history or brings it back.
///
/// `hidden` is `None` for a ref that cannot be hidden — the checked-out
/// branch, whose commits are drawn whatever is hidden. A hidden ref is faded
/// and keeps its eye showing, so what is missing from the graph is never
/// missing from the sidebar too; a shown one offers its eye only under the
/// pointer.
pub fn ref_line(
    ui: &mut Ui,
    p: &Palette,
    name: &str,
    color: Color32,
    head: bool,
    indent: f32,
    hidden: Option<bool>,
) -> RefLine {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), LINE_H), Sense::hover());
    let chip = egui::Rect::from_min_max(
        pos2(row.min.x + indent, row.min.y),
        pos2(row.max.x - LINE_H - eye_gap(ui), row.max.y),
    );
    let color = if hidden == Some(true) {
        color.gamma_multiply(0.4)
    } else {
        color
    };
    let response = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(chip)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| ref_row(ui, p, name, color, head),
        )
        .inner;
    let (toggled, _) = eye(ui, p, row, response.id.with("eye"), hidden);

    RefLine { response, toggled }
}

/// What a folder row was asked to do.
pub struct FolderLine {
    /// The row was clicked: fold it away, or bring it back.
    pub folded: bool,
    /// The eye was clicked: hide everything in it, or show it all again.
    pub toggled: bool,
}

/// A folder of refs sharing a prefix: a chevron, a folder, the prefix's last
/// segment, and an eye for everything under it. `hidden` is whether all of it
/// is hidden — anything less offers to hide the rest.
pub fn folder_line(
    ui: &mut Ui,
    p: &Palette,
    name: &str,
    indent: f32,
    open: bool,
    hidden: bool,
) -> FolderLine {
    let (row, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), LINE_H), Sense::click());

    // Resolved before the row is drawn, so a click on the eye is not also a
    // click that folds the row under it.
    let (toggled, over_eye) = eye(ui, p, row, response.id.with("eye"), Some(hidden));

    let hovered = response.hovered() && !over_eye;
    if hovered {
        ui.painter().rect_filled(row, radius::SM, p.bg_hover);
    }
    let mut fg = if hovered {
        p.fg_primary
    } else {
        p.fg_secondary
    };
    if hidden {
        fg = fg.gamma_multiply(0.4);
    }

    let glyph = icons::size::ROW;
    let mut x = row.min.x + indent + space::SP_2;
    for icon in [
        if open {
            Icon::ChevronDown
        } else {
            Icon::Chevron
        },
        Icon::Folder,
    ] {
        let at =
            egui::Rect::from_center_size(pos2(x + glyph / 2.0, row.center().y), Vec2::splat(glyph));
        icons::image(icon, glyph, fg).paint_at(ui, at);
        x += glyph + space::SP_2;
    }
    // Mono, as the refs under it are: it is the first part of their names.
    ui.painter()
        .with_clip_rect(egui::Rect::from_min_max(
            row.min,
            pos2(row.max.x - LINE_H - eye_gap(ui), row.max.y),
        ))
        .text(
            pos2(x, row.center().y),
            Align2::LEFT_CENTER,
            name,
            style::mono(text::FS_12),
            fg,
        );

    FolderLine {
        folded: response.clicked() && !over_eye,
        toggled,
    }
}

/// How far the eye stands in from the end of its row.
///
/// The sidebar's scroll bar floats over the right edge of the list rather than
/// taking room beside it, so an eye drawn at the very end sat under the bar,
/// and a click meant for it could land on the bar and scroll the list instead.
fn eye_gap(ui: &Ui) -> f32 {
    let scroll = &ui.spacing().scroll;
    scroll.bar_width + scroll.bar_outer_margin + space::SP_2
}

/// The eye at the end of a refs row: open while what it stands for is in the
/// history, struck through while it is hidden. Returns whether it was clicked,
/// and whether the pointer is on it.
fn eye(
    ui: &mut Ui,
    p: &Palette,
    row: egui::Rect,
    id: egui::Id,
    hidden: Option<bool>,
) -> (bool, bool) {
    let Some(hidden) = hidden else {
        return (false, false);
    };
    if !hidden && !ui.rect_contains_pointer(row) {
        return (false, false);
    }

    let at = egui::Rect::from_center_size(
        pos2(row.right() - eye_gap(ui) - LINE_H / 2.0, row.center().y),
        Vec2::splat(LINE_H - 4.0),
    );
    let hit = ui
        .interact(at, id, Sense::click())
        .on_hover_text(if hidden {
            "Show in the history"
        } else {
            "Hide from the history"
        });
    if hit.hovered() {
        ui.painter().rect_filled(at, radius::XS, p.bg_hover);
    }
    let tint = if hit.hovered() {
        p.fg_primary
    } else {
        p.fg_muted
    };
    let glyph = icons::size::ROW;
    icons::image(if hidden { Icon::EyeOff } else { Icon::Eye }, glyph, tint).paint_at(
        ui,
        egui::Rect::from_center_size(at.center(), Vec2::splat(glyph)),
    );

    (hit.clicked(), hit.hovered())
}

/// One of the sidebar's sections, boxed: its heading and its list on a card
/// of their own, so that where one section ends and the next begins is drawn
/// rather than left to the spacing — which, with folders open inside folders,
/// it stopped being.
pub fn section_box<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(p.bg_raised)
        .stroke(egui::Stroke::new(1.0, p.border_subtle))
        .corner_radius(radius::MD)
        .inner_margin(egui::Margin::same(space::SP_2 as i8))
        .outer_margin(egui::Margin::symmetric(space::SP_3 as i8, 0))
        .show(ui, |ui| {
            // The whole width, folded or not, so the boxes down the sidebar
            // line up rather than each being as wide as its heading.
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A heading over one of the sidebar's lists: a chevron saying whether it is
/// folded, the icon for what is in it, and its name. Clicking anywhere on it
/// folds or unfolds the list.
///
/// `action` is a control belonging to the section — the `+` on `BRANCHES` —
/// which this draws at the right of its *own* rectangle rather than leaving
/// the caller to place beside it. That is deliberate, and was learnt the hard
/// way: a heading that takes `available_width` with a sibling button next to
/// it makes the row wider than the panel, an `egui` panel grows to fit its
/// content and stores the result, and the sidebar ratcheted a few pixels wider
/// every frame until it had swallowed the window. One widget owning the row
/// cannot overflow it.
///
/// `hidden` puts the refs lists' eye on the heading, for everything in the
/// section at once; `None` leaves it off. Where both are given the eye sits
/// to the left of the action.
///
/// What a heading was asked to do.
pub struct Heading {
    /// The heading itself was clicked: fold the list away, or bring it back.
    pub folded: bool,
    /// Its trailing action was clicked.
    pub acted: bool,
    /// Its eye was clicked: hide everything in the section, or show it again.
    pub toggled: bool,
    /// The heading's own rectangle, for a context menu on it — which is where
    /// what can be done to a *remote* lives, there being nothing else on
    /// screen that stands for one.
    pub response: Response,
}

/// Returns what the heading was asked to do.
pub fn section_header(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    title: Title<'_>,
    open: bool,
    action: Option<(Icon, &str)>,
    hidden: Option<bool>,
) -> Heading {
    const H: f32 = 22.0;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::click());

    // The action is resolved before either is drawn, so that a click on the
    // `+` is not also a click on the heading under it.
    let (acted, over_action) = match action {
        None => (false, false),
        Some((glyph, hint)) => {
            let at = egui::Rect::from_center_size(
                pos2(rect.right() - space::SP_2 - H / 2.0, rect.center().y),
                Vec2::splat(H),
            );
            let hit = ui
                .interact(at, response.id.with("action"), Sense::click())
                .on_hover_text(hint);
            if hit.hovered() {
                ui.painter().rect_filled(at, radius::XS, p.bg_hover);
            }
            let tint = if hit.hovered() {
                p.fg_primary
            } else {
                p.fg_muted
            };
            icons::image(glyph, icons::size::ROW, tint).paint_at(
                ui,
                egui::Rect::from_center_size(at.center(), Vec2::splat(icons::size::ROW)),
            );
            (hit.clicked(), hit.hovered())
        }
    };

    let eye_row = if action.is_some() {
        egui::Rect::from_min_max(rect.min, pos2(rect.max.x - space::SP_2 - H, rect.max.y))
    } else {
        rect
    };
    let (toggled, over_eye) = eye(ui, p, eye_row, response.id.with("eye"), hidden);
    let over_action = over_action || over_eye;

    let hovered = response.hovered() && !over_action;
    if hovered {
        ui.painter().rect_filled(rect, radius::XS, p.bg_hover);
    }
    // A heading is not a row you select, so it stays muted until pointed at —
    // which is also the only cue that it is something to click.
    let fg = if hovered { p.fg_secondary } else { p.fg_muted };

    let glyph = icons::size::ROW;
    let mut x = rect.min.x + space::SP_2;
    for glyph_icon in [
        if open {
            Icon::ChevronDown
        } else {
            Icon::Chevron
        },
        icon,
    ] {
        let at = egui::Rect::from_center_size(
            pos2(x + glyph / 2.0, rect.center().y),
            Vec2::splat(glyph),
        );
        icons::image(glyph_icon, glyph, fg).paint_at(ui, at);
        x += glyph + space::SP_2;
    }

    // Clipped to the row, so a long name stops at the edge rather than running
    // out over whatever is beside the panel.
    ui.painter().with_clip_rect(rect).text(
        pos2(x, rect.center().y),
        Align2::LEFT_CENTER,
        title.shown(),
        style::medium(text::FS_11),
        fg,
    );

    Heading {
        folded: response.clicked() && !over_action,
        acted,
        toggled,
        response,
    }
}

/// One repository in a recent list: a folder at the head, its name, where it
/// lives, and a chevron at the tail saying that clicking goes somewhere.
///
/// Shared by the Welcome and Clone screens rather than drawn twice. They are
/// the same list of the same thing, and two of these would drift the moment
/// one of them grew a column.
pub fn recent_row(ui: &mut Ui, p: &Palette, entry: &crate::recent::Entry) -> Response {
    const H: f32 = 30.0;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::click());

    if response.hovered() {
        ui.painter()
            .rect_filled(rect, radius::SM as f32, p.bg_hover);
    }

    let middle = rect.center().y;
    let glyph = icons::size::BUTTON;
    let folder = egui::Rect::from_center_size(
        pos2(rect.left() + space::SP_4 + glyph / 2.0, middle),
        vec2(glyph, glyph),
    );
    icons::image(Icon::Folder, glyph, p.fg_muted).paint_at(ui, folder);
    let chevron = egui::Rect::from_center_size(
        pos2(rect.right() - space::SP_4 - glyph / 2.0, middle),
        vec2(glyph, glyph),
    );
    icons::image(Icon::Chevron, glyph, p.fg_muted).paint_at(ui, chevron);

    let painter = ui.painter();
    let name_end = painter
        .text(
            pos2(folder.right() + space::SP_3, middle),
            Align2::LEFT_CENTER,
            &entry.name,
            style::ui(text::FS_13),
            p.fg_primary,
        )
        .right();
    // Clipped short of the chevron rather than laid out freely: a deep path is
    // long, and the two would otherwise overlap in a narrow window.
    painter
        .with_clip_rect(egui::Rect::from_min_max(
            pos2(name_end, rect.top()),
            pos2(chevron.left() - space::SP_3, rect.bottom()),
        ))
        .text(
            pos2(name_end + space::SP_5, middle),
            Align2::LEFT_CENTER,
            &entry.parent,
            style::mono(text::FS_11),
            p.fg_muted,
        );

    response
}

/// The design system's `SegmentedControl`: a sunken track with the chosen
/// option raised out of it. Returns `true` when the choice changed.
///
/// Always the `sm` scale, because that is the only one the app kit ever asks
/// for — `HistoryScreen` and `SettingsScreen` both pass `size="sm"`, and the
/// `md` variant's 28px segment would not fit a 34px panel header anyway.
///
/// It lays itself out left to right explicitly rather than inheriting the
/// caller's direction. Two of the three call sites sit in a right-to-left
/// layout, where inheriting would render `Remote | Local | All` — readable
/// enough to survive review and wrong for anybody trying to use it.
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: &Palette,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    const TRACK_PAD: f32 = 2.0;
    const GAP: f32 = 2.0;
    const SEG_PAD: f32 = 10.0;
    const SEG_H: f32 = 24.0;

    let widths: Vec<f32> = options
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap((*label).to_owned(), style::ui(text::FS_12), Color32::WHITE)
                .rect
                .width()
                + SEG_PAD * 2.0
        })
        .collect();

    let track_w =
        widths.iter().sum::<f32>() + GAP * options.len().saturating_sub(1) as f32 + TRACK_PAD * 2.0;
    let (track, response) = ui.allocate_exact_size(
        vec2(track_w, SEG_H + TRACK_PAD * 2.0),
        Sense::click_and_drag(),
    );

    ui.painter().rect(
        track,
        radius::MD,
        p.bg_sunken,
        egui::Stroke::new(1.0, p.border_subtle),
        egui::StrokeKind::Inside,
    );

    let mut changed = false;
    let mut x = track.min.x + TRACK_PAD;
    for ((option, label), width) in options.iter().zip(&widths) {
        let seg = egui::Rect::from_min_size(pos2(x, track.min.y + TRACK_PAD), vec2(*width, SEG_H));
        let on = *value == *option;
        let hovered = response
            .hover_pos()
            .is_some_and(|at| seg.x_range().contains(at.x));

        if on {
            ui.painter().rect_filled(seg, radius::SM, p.bg_surface);
        } else if hovered {
            ui.painter().rect_filled(seg, radius::SM, p.bg_hover);
        }
        ui.painter().text(
            seg.center(),
            Align2::CENTER_CENTER,
            label,
            if on {
                style::medium(text::FS_12)
            } else {
                style::ui(text::FS_12)
            },
            if on { p.fg_primary } else { p.fg_secondary },
        );

        // Hit-tested against the one response rather than a widget each: the
        // segments share a track, and giving each its own id would mean
        // inventing ids that stay stable as the labels change.
        if response.clicked()
            && response
                .interact_pointer_pos()
                .is_some_and(|at| seg.x_range().contains(at.x))
            && !on
        {
            *value = *option;
            changed = true;
        }

        x += width + GAP;
    }

    changed
}

/// The design system's `padded` panel body, for content that is a form rather
/// than a list. A list runs to the panel's edges; anything else is inset.
pub fn padded<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .inner_margin(egui::Margin::same(space::SP_5 as i8))
        .show(ui, body)
        .inner
}

/// What a panel calls itself.
///
/// The design system's `Panel` sets `text-transform: uppercase` on its title
/// and then passes a file path to it on three of its own screens. That is fine
/// in a mockup full of short names and wrong the moment a real path arrives:
/// `SRC/RENDER/LANE.RS` names no file on a case-sensitive filesystem, and a
/// path is the one label here the reader may need to retype. So a title says
/// which kind it is, and paths are left as they were written — and set in the
/// mono face, as every other path in this app is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Title<'a> {
    /// A name for a region: capsed, as the design system draws it.
    Label(&'a str),
    /// Something the user typed and may have to retype — a file path, the name
    /// of a remote — shown exactly as it is written.
    Path(&'a str),
}

impl Title<'_> {
    /// The text as it appears.
    fn shown(&self) -> String {
        match self {
            Title::Label(text) => text.to_uppercase(),
            Title::Path(path) => (*path).to_owned(),
        }
    }

    fn font(&self) -> egui::FontId {
        match self {
            Title::Label(_) => style::semibold(text::FS_12),
            Title::Path(_) => style::mono(text::FS_12),
        }
    }
}

/// The height of a panel's header band. Public because a screen that stacks two
/// panels has to budget for their chrome before it can divide the room.
pub const HEADER_H: f32 = 34.0;

/// The design system's `Panel`: a bordered, rounded surface with a title bar
/// and its actions at the right.
///
/// This is what the port has been missing more than any single control. The
/// design frames every region of every screen in one of these, and drawing them
/// flat instead — separated by rules and whitespace alone — is most of why the
/// interface read as bare next to its own mockups. A panel says *this content
/// is one thing*, which a separator only implies.
pub fn panel<R>(
    ui: &mut Ui,
    p: &Palette,
    title: Title<'_>,
    actions: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    egui::Frame::new()
        .fill(p.bg_surface)
        .stroke(egui::Stroke::new(1.0, p.border_subtle))
        .corner_radius(radius::LG)
        .show(ui, |ui| {
            // A panel is a column — header, rule, body — whatever the caller's
            // layout was. Without saying so it inherits it, and a panel placed
            // in a horizontal row lays its body out *beside* its header rather
            // than under it: off the panel, off the screen, and silent. The
            // frame still draws, the title still draws, and the content is
            // simply not where anybody is looking.
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                // The header is a fixed band, so a long title or a tall action
                // cannot push the content down and leave the panels beside each
                // other misaligned.
                ui.spacing_mut().item_spacing.y = 0.0;
                let width = ui.available_width();
                ui.allocate_ui(vec2(width, HEADER_H), |ui| {
                    // The actions are laid out first, from the right, and the title
                    // takes what they leave. The other way round — which is how
                    // this read while every title was a short label — lets a long
                    // one push the actions past the right edge, where they do not
                    // disappear but draw over each other.
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(space::SP_4);
                        actions(ui);
                        ui.add_space(space::SP_4);

                        let rest = ui.available_width().max(0.0);
                        ui.allocate_ui_with_layout(
                            vec2(rest, HEADER_H),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.add_space(space::SP_5);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(title.shown())
                                            .font(title.font())
                                            .color(p.fg_muted),
                                    )
                                    .truncate(),
                                );
                            },
                        );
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

                let out = body(ui);

                // A panel frames the region it was given, not the content that
                // happens to be in it — `flex:1, minHeight:0` in every one of the
                // design system's own screens. Without this an empty or short body
                // leaves a stub of a box adrift in the middle of the pane.
                let left = ui.available_height();
                if left > 0.0 {
                    ui.allocate_space(vec2(ui.available_width(), left));
                }

                out
            })
            .inner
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
    fn a_label_takes_the_design_systems_caps_treatment() {
        assert_eq!(Title::Label("Working tree").shown(), "WORKING TREE");
    }

    #[test]
    fn a_path_keeps_its_case_because_a_path_is_case_sensitive() {
        // The design system's `Panel` capitalises its title unconditionally,
        // and three of its own screens pass a file path to it. `SRC/LANE.RS`
        // names nothing: this is where a style stops being a style.
        assert_eq!(
            Title::Path("src/render/Lane.rs").shown(),
            "src/render/Lane.rs"
        );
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

    /// Runs the row headlessly for a few frames and reports the rectangle it
    /// took and whether the pointer was on it. Three frames because egui
    /// resolves hovering against what was laid out on the frame before.
    fn probe(pointer: Option<egui::Pos2>, head: bool) -> (egui::Rect, bool) {
        let ctx = egui::Context::default();
        ctx.set_fonts(style::fonts());
        let p = Palette::new(crate::tokens::Theme::Dark);
        // Under the app's own style, not egui's: the size of a button here
        // depends on the border width of the state it is in, and this app
        // gives its states different borders from the ones egui ships.
        style::apply(&ctx, &p);
        let mut seen = (egui::Rect::NOTHING, false);

        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(280.0, 600.0),
                )),
                events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
                ..Default::default()
            };
            // The output owns a texture delta that panics if it is dropped
            // unapplied — there is no painter here to hand it to.
            let mut out = ctx.run_ui(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let r = ref_row(ui, &p, "origin/main", Color32::WHITE, head);
                    seen = (r.rect, r.hovered());
                });
            });
            out.textures_delta.clear();
        }

        seen
    }

    /// `padded` is what a panel body that is prose rather than a list wraps
    /// itself in — the commit detail's head, a diff's "pick a file" note — so
    /// the inset it applies is worth pinning down.
    #[test]
    fn padded_insets_its_body_by_the_design_systems_body_spacing() {
        let ctx = egui::Context::default();
        ctx.set_fonts(style::fonts());
        style::apply(&ctx, &Palette::new(crate::tokens::Theme::Dark));
        let (mut outer, mut inner) = (egui::Rect::NOTHING, egui::Rect::NOTHING);

        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(400.0, 300.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    outer = ui.max_rect();
                    padded(ui, |ui| inner = ui.label("a sentence").rect);
                });
            },
        );
        out.textures_delta.clear();

        assert_eq!(inner.min.x - outer.min.x, space::SP_5);
        assert_eq!(inner.min.y - outer.min.y, space::SP_5);
    }

    /// The list must not move under the pointer. A row that is taller when it
    /// is hovered steps every section below it down as the pointer crosses it.
    #[test]
    fn a_ref_row_is_the_same_height_pointed_at_or_not() {
        let (cold, cold_hovered) = probe(None, false);
        let (warm, warm_hovered) = probe(Some(pos2(30.0, 20.0)), false);

        assert!(!cold_hovered);
        assert!(warm_hovered, "the probe never landed on the row");
        assert_eq!(cold.height(), warm.height());
    }

    /// And the branch that happens to be checked out sits at the same height
    /// as the ones that do not, or the list steps at the head.
    #[test]
    fn a_ref_row_is_the_same_height_whether_or_not_it_is_head() {
        assert_eq!(probe(None, false).0.height(), probe(None, true).0.height());
    }
}
