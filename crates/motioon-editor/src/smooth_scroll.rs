//! Smooth scrolling for the mouse wheel, and the scroll bar of a scroll area.
//!
//! Classic (notched) wheels send scrolling in "lines"; gpui applies it in a single frame and
//! the content jumps step by step. Here those events are intercepted and applied smoothly
//! (decelerating) over a few frames to the scroll area under the cursor.
//! Pixel-precise trackpad scrolling is left to gpui as is.
//!
//! A view owns a [`SmoothScroll`], puts its [`SmoothScroll::listener`] at its root and
//! [`SmoothScroll::areas`] after its panels, calls [`SmoothScroll::step`] as it is drawn, and
//! each scroll area says it is one with [`SmoothScroll::area`] (only those take the wheel).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, DispatchPhase, EntityId, Hitbox, HitboxBehavior, IntoElement, Pixels,
    ScrollDelta, ScrollEvent, ScrollHandle, Styled, Window, canvas, px,
};

/// This fraction of the remaining distance is applied each frame (decelerating motion).
const EASE: f32 = 0.28;

#[derive(Default)]
pub struct SmoothScroll {
    /// The scrolled area and the vertical distance waiting to be applied (with gpui's sign).
    pending: Rc<RefCell<Option<(ScrollHandle, f32)>>>,
    /// The scroll areas drawn this frame with a hitbox each (see [`SmoothScroll::areas`]):
    /// an area under a menu or popover that occludes it is not a target, the wheel belongs
    /// to what is on top.
    reachable: Rc<RefCell<Vec<(ScrollHandle, Hitbox)>>>,
    /// Scroll areas drawn this frame, with the part of the window they can be seen in: they
    /// say so themselves ([`SmoothScroll::area`]).
    drawn: Rc<RefCell<Vec<Area>>>,
    /// The handles of the lists nested in the panels, by name (see `nested_scroll`).
    lists: RefCell<HashMap<String, ScrollHandle>>,
}

/// A scroll area and the part of the window it can be seen in.
type Area = (ScrollHandle, Bounds<Pixels>);

impl SmoothScroll {
    pub fn is_animating(&self) -> bool {
        self.pending.borrow().is_some()
    }

    /// The scroll handle of the list named `key` (its scroll position is kept by it).
    pub fn list(&self, key: &str) -> ScrollHandle {
        self.lists
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }
}

/// A wheel event in lines: added to the (innermost) area under the cursor. Returns `false` if there is no target, and the event is left to gpui.
fn push(
    pending: &RefCell<Option<(ScrollHandle, f32)>>,
    reachable: &RefCell<Vec<(ScrollHandle, Hitbox)>>,
    ev: &ScrollEvent,
    line_height: f32,
    window: &Window,
) -> bool {
    let ScrollDelta::Lines(lines) = ev.delta else {
        return false;
    };
    if lines.y == 0.0 || lines.x != 0.0 || ev.modifiers.platform || ev.modifiers.control {
        return false;
    }
    let reachable = reachable.borrow();
    // The innermost: the smallest seen part under the pointer (a list in the Inspector
    // before the Inspector).
    let Some(target) = reachable
        .iter()
        .filter(|(_, hitbox)| {
            hitbox.bounds.contains(&ev.position) && hitbox.should_handle_scroll(window)
        })
        .min_by(|(_, a), (_, b)| {
            let area = |h: &Hitbox| {
                let s = h.bounds.size;
                f32::from(s.width) * f32::from(s.height)
            };
            area(a).total_cmp(&area(b))
        })
        .map(|(h, _)| h)
        .cloned()
    else {
        return false;
    };
    drop(reachable);
    let dy = lines.y * line_height;
    let mut pending = pending.borrow_mut();
    *pending = match pending.take() {
        // Consecutive steps on the same area accumulate (spinning fast speeds it up).
        Some((h, rest)) if h.bounds() == target.bounds() && rest.signum() == dy.signum() => {
            Some((h, rest + dy))
        }
        _ => Some((target, dy)),
    };
    true
}

impl SmoothScroll {
    /// An invisible element that gives each area drawn this frame a hitbox, so that a menu
    /// drawn over it (`occlude`, deferred) takes the wheel. It goes after the panels and
    /// before the window overlays: what is drawn later covers the areas, what is drawn
    /// earlier does not.
    pub fn areas(&self) -> AnyElement {
        let reachable = self.reachable.clone();
        let drawn = self.drawn.clone();
        canvas(
            move |_, window, _| {
                let mut reachable = reachable.borrow_mut();
                reachable.clear();
                // The areas drawn this frame (they are prepainted before this, being in the
                // panels), cut to where they can be seen.
                for (handle, clip) in drawn.borrow_mut().drain(..) {
                    let seen = handle.bounds().intersect(&clip);
                    if seen.size.width > px(0.) && seen.size.height > px(0.) {
                        let hitbox = window.insert_hitbox(seen, HitboxBehavior::Normal);
                        reachable.push((handle, hitbox));
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// Put inside a scroll area (a panel, or a list in the Inspector): the wheel over it
    /// scrolls it, the innermost one under the pointer. Draws nothing.
    pub fn area(&self, handle: &ScrollHandle) -> AnyElement {
        let (handle, drawn) = (handle.clone(), self.drawn.clone());
        canvas(
            move |_, window, _| {
                let clip = window.content_mask().bounds;
                drawn.borrow_mut().push((handle, clip));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// One frame of progress: applies part of the remaining distance.
    pub fn step(&self) {
        let mut pending = self.pending.borrow_mut();
        let Some((handle, rest)) = pending.take() else {
            return;
        };
        // Reduce motion: the whole distance at once.
        let step = if rest.abs() < 1.0 || crate::theme::reduce_motion() {
            rest
        } else {
            rest * EASE
        };
        let mut offset = handle.offset();
        let max = f32::from(handle.max_offset().y);
        let before = f32::from(offset.y);
        let after = (before + step).clamp(-max, 0.0);
        offset.y = px(after);
        handle.set_offset(offset);
        let rest = rest - step;
        // Stop at the edge or when the distance runs out.
        if rest.abs() >= 0.5 && after != before {
            *pending = Some((handle, rest));
        }
    }

    /// Invisible element listening for wheel events in the capture phase (once, at the root
    /// of the view `owner`, which is drawn again while a scroll runs).
    pub fn listener(&self, owner: EntityId) -> AnyElement {
        let (pending, reachable) = (self.pending.clone(), self.reachable.clone());
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let (pending, reachable) = (pending.clone(), reachable.clone());
                let line_height = f32::from(window.line_height());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if push(&pending, &reachable, ev, line_height, window) {
                        cx.notify(owner);
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    /// A scrolling list inside one of the panels (the transcript in the Inspector, a script's
    /// code in the left panel): the wheel and the trackpad over it scroll it, not the panel
    /// around it. `key` names the list (its scroll position is kept by it); `list` is the
    /// list itself, with `overflow_y_scroll` and its height limit.
    pub fn nested_scroll(&self, key: &str, list: gpui::Stateful<gpui::Div>) -> AnyElement {
        use gpui::{InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _};
        let handle = self.list(key);
        let scrolls = handle.clone();
        gpui::div()
            .relative()
            // A trackpad's scroll (which GPUI applies itself) stops at a list that can scroll.
            .on_scroll(move |_: &ScrollEvent, _, cx| {
                if scrolls.max_offset().y > px(0.) {
                    cx.stop_propagation();
                }
            })
            .child(
                list.track_scroll(&handle)
                    .child(self.area(&handle))
                    .child(scrollbar(
                        gpui::SharedString::from(format!("{key}-scrollbar")),
                        &handle,
                    )),
            )
            .into_any_element()
    }
}

/// gpui-kit's scrollbar over the scroll area that `handle` tracks, put as the area's last
/// child: it draws over the area's right edge, shows while the area scrolls (or, with the
/// system set to always show scroll bars, while the pointer is over it) and is dragged or
/// clicked to scroll. It moves the handle, so the wheel's smooth scrolling and the bar agree.
/// Narrower than the kit's 16 px, so the strip it takes presses in when shown stays within
/// a panel's 12 px padding.
pub fn scrollbar(id: impl Into<gpui::SharedString>, handle: &ScrollHandle) -> AnyElement {
    use gpui::prelude::*;
    use gpui_kit::component::scroll::Scrollbar;
    let id: gpui::SharedString = id.into();
    let bar = Scrollbar::vertical(handle).id(id.clone()).styles(|s| {
        s.track(|t| t.width(px(10.)))
            .thumb(|t| t.width(px(4.)).inset(px(3.)))
            .thumb_hover(|t| t.width(px(6.)).inset(px(2.)))
            .thumb_active(|t| t.width(px(6.)).inset(px(2.)))
    });
    // Over the whole box, as the bar is: a list longer than its box is found by tests as
    // `scrollbar:<id>`.
    let scrolls = handle.max_offset().y > px(0.);
    gpui::div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .child(bar)
        .when(scrolls, |d| {
            d.child(crate::debug_control::target(format!("scrollbar:{id}")))
        })
        .into_any_element()
}
