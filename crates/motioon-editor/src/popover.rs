//! Menus open in gpui-kit's popover (its unstyled one, from gpui-base): it places the menu
//! by its trigger, closes it on a press outside or Escape, gives it the focus while open
//! and the focus back when it closes. What the menu holds and how it looks stay the
//! editor's.

use gpui::{AnyElement, App, ElementId, FocusHandle, InteractiveElement, MouseButton, Window};
use gpui_kit::base::Popover;

/// A popover held open by the caller's state (`open`), which `on_change` keeps in step with
/// what the person does (a press on the trigger, outside, or Escape).
pub fn popover(
    id: impl Into<ElementId>,
    open: bool,
    menu: Option<AnyElement>,
    trigger: AnyElement,
    on_change: impl Fn(bool, &mut App) + 'static,
) -> Popover {
    popover_in(id, open, menu, trigger, move |open, _, cx| {
        on_change(open, cx)
    })
}

/// [`popover`] whose `on_change` gets the window too: a menu that makes gpui-kit fields as it
/// opens needs it for them.
pub fn popover_in(
    id: impl Into<ElementId>,
    open: bool,
    menu: Option<AnyElement>,
    trigger: AnyElement,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Popover {
    let popover = Popover::new(id)
        .open(open)
        // `trigger_with` is marked hidden in gpui-base, as the hook for presentation layers
        // built on it (gpui-component's own popover uses it): check it on each gpui-kit update.
        .trigger_with(move |_, _, _| trigger)
        .on_open_change(move |open, window, cx| on_change(*open, window, cx));
    match menu {
        Some(menu) => popover.content(move |_, _, _| menu),
        None => popover,
    }
}

/// A press on `trigger` gives the keys to `page` first, as a press anywhere on the page does:
/// the popover keeps the press from reaching the page, and when it closes it gives the focus
/// back to where it was at the press (the start window's shortcuts, ⌘Z, need the page's).
pub fn press_focuses<E: InteractiveElement>(trigger: E, page: &FocusHandle) -> E {
    let page = page.clone();
    trigger.on_mouse_down(MouseButton::Left, move |_, window, cx| {
        window.focus(&page, cx)
    })
}
