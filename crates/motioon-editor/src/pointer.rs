//! Cursor while changing a value by dragging (like Figma): at a screen edge it re-enters from
//! the opposite edge, and on release it returns to where it started. Done with macOS CoreGraphics
//! since GPUI does not move the cursor. Coordinates are CoreGraphics global points (top left).
//!
//! Disabled during automated testing (`MOTIOON_DEBUG_CONTROL`): the real cursor belongs to the user.

use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSPoint, NSRect};

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWarpMouseCursorPosition(point: CGPoint) -> i32;
    fn CGAssociateMouseAndMouseCursorPosition(connected: u8) -> i32;
}

/// Screen bounds: left, right, top, bottom (CoreGraphics points).
type ScreenBounds = (f64, f64, f64, f64);

/// Cursor position and screen where the drag started (left, right, top, bottom; CoreGraphics).
/// Wrapping is done against this screen's edges: if another monitor is next to it the cursor
/// would move over there, so it never catches on the current screen's edge.
#[derive(Clone, Copy, Debug)]
pub struct Scrub {
    origin: (f64, f64),
    screen: ScreenBounds,
}

/// The real pointer is moved only when nothing drives the editor (`debug_control`).
fn enabled() -> bool {
    !crate::debug_control::enabled()
}

/// The cursor's global position and the bounds of its screen (left, right, top, bottom; CoreGraphics).
fn cursor_and_screen() -> Option<((f64, f64), ScreenBounds)> {
    // SAFETY: AppKit class methods; called on the main thread.
    unsafe {
        let loc: NSPoint = msg_send![class!(NSEvent), mouseLocation];
        let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
        let count: usize = msg_send![screens, count];
        if count == 0 {
            return None;
        }
        // In AppKit y goes bottom-up relative to the first screen; in CoreGraphics top-down.
        let first: *mut AnyObject = msg_send![screens, objectAtIndex: 0usize];
        let primary: NSRect = msg_send![first, frame];
        let h = primary.size.height;
        let cursor = (loc.x, h - loc.y);
        let bounds = |f: NSRect| {
            (
                f.origin.x,
                f.origin.x + f.size.width,
                h - (f.origin.y + f.size.height),
                h - f.origin.y,
            )
        };
        for i in 0..count {
            let s: *mut AnyObject = msg_send![screens, objectAtIndex: i];
            let f: NSRect = msg_send![s, frame];
            if loc.x >= f.origin.x
                && loc.x <= f.origin.x + f.size.width
                && loc.y >= f.origin.y
                && loc.y <= f.origin.y + f.size.height
            {
                return Some((cursor, bounds(f)));
            }
        }
        Some((cursor, bounds(primary)))
    }
}

fn warp(x: f64, y: f64) {
    // SAFETY: CoreGraphics; re-associating removes the brief event suppression after a
    // warp (otherwise the cursor freezes for ~0.25 s).
    unsafe {
        CGWarpMouseCursorPosition(CGPoint { x, y });
        CGAssociateMouseAndMouseCursorPosition(1);
    }
}

/// How close to the edge before wrapping (points).
const EDGE: f64 = 2.0;

/// The new `x` on the opposite edge if `x` touched the screen's `[left, right]` edge or went
/// past it (onto a side monitor).
fn wrapped_x(x: f64, (left, right): (f64, f64)) -> Option<f64> {
    if right - left < EDGE * 4.0 {
        return None;
    }
    if x >= right - EDGE {
        Some(left + EDGE + 1.0)
    } else if x <= left + EDGE {
        Some(right - EDGE - 1.0)
    } else {
        None
    }
}

impl Scrub {
    /// Drag started: the cursor position is recorded.
    pub fn begin() -> Option<Self> {
        if !enabled() {
            return None;
        }
        cursor_and_screen().map(|(origin, screen)| Self { origin, screen })
    }

    /// If the cursor is at the right / left edge of the screen, moves it to the opposite edge; if
    /// moved, returns the horizontal shift (new − old, points). The caller shifts the drag start
    /// by this amount so the value keeps changing seamlessly.
    pub fn wrap(&self) -> Option<f64> {
        let ((x, y), _) = cursor_and_screen()?;
        let (left, right, top, bottom) = self.screen;
        let to = wrapped_x(x, (left, right))?;
        // If the side monitor has a different height, keep the cursor within the starting screen.
        warp(to, y.clamp(top + 1.0, bottom - 1.0));
        Some(to - x)
    }

    /// Drag ended: the cursor returns to where it started.
    pub fn end(self) {
        warp(self.origin.0, self.origin.1);
    }
}

/// Hides the system cursor, or shows it again: while the editor draws a cursor of its own
/// (rotating a layer; macOS has no such cursor). AppKit counts hides and shows, so the
/// state is kept here and each change is sent once. Never during automated testing.
pub fn hide_cursor(hidden: bool) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static HIDDEN: AtomicBool = AtomicBool::new(false);
    if crate::debug_control::enabled() || HIDDEN.swap(hidden, Ordering::Relaxed) == hidden {
        return;
    }
    // SAFETY: class methods of NSCursor, called on the main thread (from a draw).
    unsafe {
        if hidden {
            let _: () = msg_send![class!(NSCursor), hide];
        } else {
            let _: () = msg_send![class!(NSCursor), unhide];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scrub_past_either_screen_edge_wraps_the_pointer_round() {
        let screen = (0.0, 1440.0);
        assert_eq!(wrapped_x(700.0, screen), None);
        assert_eq!(wrapped_x(1439.0, screen), Some(3.0));
        assert_eq!(wrapped_x(0.5, screen), Some(1437.0));
        // Second screen (on the right).
        assert_eq!(wrapped_x(3000.0, (1440.0, 3000.0)), Some(1443.0));
        // Moved off the starting screen onto the monitor on the right / left.
        assert_eq!(wrapped_x(2000.0, screen), Some(3.0));
        assert_eq!(wrapped_x(-300.0, (0.0, 1440.0)), Some(1437.0));
    }
}
