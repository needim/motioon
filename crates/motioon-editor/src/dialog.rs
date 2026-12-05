//! The start window's modals open in gpui-kit's dialog (its unstyled one, from gpui-base): it
//! draws them over everything else, names them for accessibility clients, keeps Tab among
//! their controls while the focus is inside, and closes them on Escape or a press beside
//! them. What they hold and how they look stay the editor's, and the editor's state says
//! whether one is open.

use gpui::{
    AnyElement, App, FocusHandle, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, Styled, Window, anchored, deferred, div, point, px,
};
use gpui_kit::base::Dialog;

use crate::theme;

/// A modal held open by `open`, filled by `build` (its popup or its children, centered).
/// `focus` is the dialog's own, kept by the view: the caller gives it the focus when the modal
/// opens and takes it back when it closes. `on_close` turns the caller's state off when the
/// person closes it (Escape, or a press beside it). The start window's strip stays uncovered
/// and usable above it, as it is above the page the modal opens over.
pub fn modal(
    open: bool,
    label: impl Into<SharedString>,
    focus: &FocusHandle,
    window: &Window,
    cx: &mut App,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
    build: impl FnOnce(Dialog) -> Dialog,
) -> AnyElement {
    if !open {
        return div().into_any_element();
    }
    let top = crate::home_shell::STRIP_H;
    let viewport = window.viewport_size();
    let height = (viewport.height - px(top)).max(px(0.));
    let dialog = Dialog::new(cx)
        .open(true)
        // `focus_handle` is marked hidden in gpui-base (gpui-component's dialog passes its own
        // through it): without it the dialog makes a new handle each frame, which nothing
        // could focus. Check it on each gpui-kit update.
        .focus_handle(focus.clone())
        .accessibility_label(label)
        // Enter is the focused control's (a time box's, a button's), never "close the
        // dialog": the dialog's Confirm passes it on, so GPUI presses the focused control.
        .on_ok(|_, _, cx| {
            cx.propagate();
            false
        })
        .on_open_change(move |open, _, window, cx| {
            if !open {
                on_close(window, cx);
            }
        })
        .top(px(top))
        .h(height)
        .backdrop(div().absolute().size_full().bg(theme::scrim()));
    div()
        .absolute()
        // The dialog's backdrop takes presses but lets the pointer through to the page behind
        // it (its hover, its scrolling): this layer, drawn just under the dialog's, holds them.
        .child(
            deferred(
                anchored()
                    .position(point(px(0.), px(top)))
                    .child(div().w(viewport.width).h(height).occlude()),
            )
            .with_priority(9),
        )
        .child(build(dialog))
        .into_any_element()
}
