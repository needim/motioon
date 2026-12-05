//! The trackpad's zoom gestures. GPUI delivers the pinch itself (`on_pinch` on the
//! editor's root); the two-finger double tap (smart magnify) it does not: AppKit sends it to
//! the window's view as `smartMagnifyWithEvent:`, which GPUI's view does not implement, so
//! the method is added to its class and hands the gesture to the handler the editor
//! installed. Everything here runs on the main thread.

use std::cell::RefCell;

use gpui::Window;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{msg_send, sel};

type Id = *mut AnyObject;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    /// A pinch step: the change in size, as a fraction (0.1 is 10 % larger).
    Magnify(f64),
    /// A double tap with two fingers.
    SmartMagnify,
}

type Handler = Box<dyn FnMut(Gesture)>;

thread_local! {
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

/// Gives a gesture to the installed handler (also how the control file sends one).
pub fn dispatch(gesture: Gesture) {
    // Taken out while it runs: the handler may be reached again from inside itself.
    let Some(mut handler) = HANDLER.with(|h| h.borrow_mut().take()) else {
        return;
    };
    handler(gesture);
    HANDLER.with(|h| {
        let mut slot = h.borrow_mut();
        if slot.is_none() {
            *slot = Some(handler);
        }
    });
}

extern "C-unwind" fn smart_magnify(_this: Id, _sel: Sel, _event: Id) {
    dispatch(Gesture::SmartMagnify);
}

/// Sends the window's two-finger double taps to `handler`. (A method GPUI's view has
/// already, as it has `magnifyWithEvent:`, is left alone by `class_addMethod`: a pinch
/// comes as GPUI's `PinchEvent`.)
pub fn install(window: &Window, handler: impl FnMut(Gesture) + 'static) {
    HANDLER.with(|h| *h.borrow_mut() = Some(Box::new(handler)));
    let Some(view) = crate::system::ns_view(window) else {
        return;
    };
    // SAFETY: `view` is the window's NSView; a method is added to its class only if the
    // class has none for the selector (`class_addMethod` leaves an existing one alone), with
    // the signature AppKit calls it with (`void, id, SEL, NSEvent *`).
    unsafe {
        let class: *const AnyClass = msg_send![view, class];
        let add = |sel: Sel, imp: extern "C-unwind" fn(Id, Sel, Id)| {
            let imp: Imp = std::mem::transmute(imp);
            objc2::ffi::class_addMethod(class.cast_mut(), sel, imp, c"v@:@".as_ptr());
        };
        add(sel!(smartMagnifyWithEvent:), smart_magnify);
    }
}
