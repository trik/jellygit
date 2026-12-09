//! The design system's building blocks that every screen uses.

use gpui_kit::component::h_flex;
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    deferred, div, px,
};
use jg_app::tokens::{radius, space, text};

use crate::assets::Icon;
use crate::theme::{ActivePalette as _, CODE_FONT};

/// The height of a panel's header band.
pub const HEADER_H: f32 = 34.0;

/// What a panel's header says.
pub enum Title {
    /// A name for a region: capsed, as the design system draws it.
    Label(SharedString),
    /// Something the user typed — a path — shown as written.
    Path(SharedString),
}

/// The design system's `Panel`: a bordered, rounded surface with a title band
/// and its actions at the right. Every region of every screen sits in one.
pub fn panel(title: Title, actions: impl IntoElement, body: impl IntoElement, cx: &App) -> Div {
    let p = cx.palette();
    let shown = match title {
        Title::Label(text) => div()
            .font_weight(FontWeight::SEMIBOLD)
            .child(SharedString::from(text.to_uppercase())),
        Title::Path(path) => div().font_family(CODE_FONT).child(path),
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(p.bg_surface)
        .border_1()
        .border_color(p.border_subtle)
        .rounded(px(f32::from(radius::LG)))
        .child(
            h_flex()
                .h(px(HEADER_H))
                .flex_none()
                .pl(px(space::SP_5))
                .pr(px(space::SP_4))
                .gap(px(space::SP_4))
                .border_b_1()
                .border_color(p.border_subtle)
                .text_size(px(text::FS_12))
                .text_color(p.fg_muted)
                .child(shown.flex_1().min_w_0().truncate())
                .child(h_flex().flex_none().gap(px(space::SP_2)).child(actions)),
        )
        .child(div().flex_1().min_h_0().child(body))
}

/// A bare glyph that does something: the design system's `IconButton`.
pub fn icon_button(id: impl Into<ElementId>, icon: Icon, cx: &App) -> Stateful<Div> {
    let p = cx.palette();
    div()
        .id(id)
        .flex_none()
        .p(px(space::SP_2))
        .rounded(px(f32::from(radius::SM)))
        .hover(|b| b.bg(p.bg_hover))
        .active(|b| b.bg(p.bg_active))
        .child(icon.el(14.0, p.fg_secondary))
}

/// A bar standing where text has not arrived yet, so an unread row does not
/// read as a commit with no message.
pub fn skeleton(width: f32, cx: &App) -> AnyElement {
    div()
        .w(px(width))
        .h(px(8.0))
        .flex_none()
        .rounded(px(f32::from(radius::XS)))
        .bg(cx.palette().fg_muted.opacity(0.18))
        .into_any_element()
}

/// A dialog's card, with its title: what goes in it is the caller's.
pub fn card(title: impl Into<SharedString>) -> Div {
    div()
        .w(px(440.))
        .flex()
        .flex_col()
        .gap(px(space::SP_5))
        .child(
            div()
                .text_size(px(text::FS_15))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
}

/// `card` over the dimmed screen, drawn above everything else.
pub fn modal(card: Div, cx: &App) -> AnyElement {
    let p = cx.palette();
    deferred(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(p.bg_sunken.opacity(0.6))
            .child(
                card.p(px(space::SP_7))
                    .bg(p.bg_raised)
                    .border_1()
                    .border_color(p.border_default)
                    .rounded(px(f32::from(radius::LG)))
                    .shadow_lg(),
            ),
    )
    .with_priority(2)
    .into_any_element()
}
