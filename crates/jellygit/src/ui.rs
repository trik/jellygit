//! The design system's building blocks that every screen uses.

use gpui_kit::component::Disableable;
use gpui_kit::component::h_flex;
use gpui_kit::{
    AnyElement, App, Div, ElementId, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyBinding, MouseButton, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, actions, deferred, div, px,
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

/// What a control that can be switched off does with the pointer. Every
/// button here asks for the hand when it is built; switched off, it gives it
/// back, so a hand only ever means a click will do something.
pub trait Off: Disableable + gpui_kit::Styled + Sized {
    fn off(self, disabled: bool) -> Self {
        let this = self.disabled(disabled);
        if disabled {
            this.cursor_default()
        } else {
            this
        }
    }
}

impl<T: Disableable + gpui_kit::Styled + Sized> Off for T {}

/// A bare glyph that does something: the design system's `IconButton`.
pub fn icon_button(id: impl Into<ElementId>, icon: Icon, cx: &App) -> Stateful<Div> {
    let p = cx.palette();
    div()
        .id(id)
        .flex_none()
        .p(px(space::SP_2))
        .rounded(px(f32::from(radius::SM)))
        .cursor_pointer()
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
pub fn modal(
    card: Div,
    focus: &FocusHandle,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let p = cx.palette();
    let dismiss = std::rc::Rc::new(dismiss);
    let on_escape = dismiss.clone();
    deferred(
        div()
            .id("modal-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(p.bg_sunken.opacity(0.6))
            .occlude()
            // A click beside the card puts the dialog away, as Cancel does.
            .on_mouse_down(MouseButton::Left, move |_, window, cx| dismiss(window, cx))
            // The context on a wrapper of its own: a card may have its own
            // (the palette does), and an element has only one.
            .child(
                div()
                    .track_focus(focus)
                    .key_context("Modal")
                    .on_action(move |_: &Dismiss, window, cx| on_escape(window, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        card.p(px(space::SP_7))
                            .bg(p.bg_raised)
                            .border_1()
                            .border_color(p.border_default)
                            .rounded(px(f32::from(radius::LG)))
                            .shadow_lg(),
                    ),
            ),
    )
    .with_priority(2)
    .into_any_element()
}

actions!(modal, [Dismiss]);

/// Escape, inside a dialog.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, Some("Modal")),
        // Wherever the focus is: the tab or the app puts away what is open.
        KeyBinding::new("escape", Dismiss, None),
    ]);
}

/// Give an open dialog the focus where nothing has it, so that Escape has
/// somewhere to go. Only then: on the frame a dialog first appears, the tree
/// asked is the last frame's, without the dialog's own text box in it, and
/// taking the focus from that box would lose what is typed.
pub fn hold_focus(focus: &FocusHandle, window: &mut Window, cx: &mut App) {
    if window.focused(cx).is_none() {
        window.focus(focus, cx);
    }
}
