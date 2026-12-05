//! Closing a window or quitting stops the work it runs and waits for it to stop
//! ([`Running::wait_idle`]), so render cancellation can remove unfinished files. AppKit's
//! final quit notification is too late: GPUI gives its observers only 100 ms to finish.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AnyWindowHandle, App, Window};
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, msg_send, sel};

use crate::running::{Running, Scope};

/// The project this process's editor window shows (`None` for the start screen): closing
/// that window goes back to the start screen, on the project.
static EDITOR_PROJECT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Set when the app ends on purpose (⌘Q, or starting again on another screen): its windows
/// closing then do not bring the start screen back.
static LEAVING: AtomicBool = AtomicBool::new(false);

static READY: AtomicBool = AtomicBool::new(false);
type QuitHandler = Box<dyn FnMut()>;
thread_local! {
    static CLOSING: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
    static QUIT: RefCell<Option<QuitHandler>> = const { RefCell::new(None) };
}

pub(crate) fn closing(window: &Window) -> bool {
    LEAVING.load(Ordering::Relaxed)
        || CLOSING.with(|windows| {
            windows
                .borrow()
                .contains(&window.window_handle().window_id().as_u64())
        })
}

/// Both menu quit and AppKit's quit request enter here, before any window is destroyed.
pub(crate) fn quit(cx: &mut App) {
    if LEAVING.swap(true, Ordering::Relaxed) {
        return;
    }
    // The action may be inside a Home/Editor update. Read the owners after that borrow ends.
    cx.defer(|cx| wait(None, cx));
}

pub(crate) fn close(window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    if LEAVING.load(Ordering::Relaxed)
        || !CLOSING.with(|windows| windows.borrow_mut().insert(handle.window_id().as_u64()))
    {
        return;
    }
    cx.defer(move |cx| wait(Some(handle), cx));
}

/// Stops what the window (or, quitting, the app) runs, then closes it once that has stopped.
fn wait(only: Option<AnyWindowHandle>, cx: &mut App) {
    let scope = only.map_or(Scope::All, |w| Scope::Window(w.window_id()));
    let running = crate::running::handle(cx);
    let stopped = Running::wait_idle(&running, scope, cx);
    cx.spawn(async move |cx| {
        stopped.await;
        cx.update(|cx| finish(only, cx));
    })
    .detach();
}

fn finish(only: Option<AnyWindowHandle>, cx: &mut App) {
    if let Some(window) = only {
        // Its conversations end with it, as its views do.
        let id = window.window_id();
        crate::running::handle(cx).update(cx, |r, cx| r.end_chats_of(id, cx));
        CLOSING.with(|windows| windows.borrow_mut().remove(&window.window_id().as_u64()));
        if crate::root::find::<crate::home::Home>(window, cx).is_some() && cx.windows().len() == 1 {
            // Closing Home ends this process; closing the last editor still returns
            // to Home through the existing window-closed handler.
            LEAVING.store(true, Ordering::Relaxed);
            READY.store(true, Ordering::Relaxed);
            cx.quit();
        } else {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    } else {
        READY.store(true, Ordering::Relaxed);
        cx.quit();
    }
}

extern "C-unwind" fn should_terminate(
    _this: *mut AnyObject,
    _sel: Sel,
    _app: *mut AnyObject,
) -> usize {
    if READY.load(Ordering::Relaxed) {
        return 1; // NSTerminateNow
    }
    // AppKit invokes this on the main thread. Take the callback out for reentrancy.
    if let Some(mut quit) = QUIT.with(|slot| slot.borrow_mut().take()) {
        quit();
        QUIT.with(|slot| *slot.borrow_mut() = Some(quit));
    }
    0 // NSTerminateCancel; the coordinator sends a new request after cleanup.
}

/// An editor window opens on `project`: closing it, when it is the last window, starts the
/// start screen on that project.
pub(crate) fn editor_opened(project: PathBuf) {
    if let Ok(mut p) = EDITOR_PROJECT.lock() {
        *p = Some(project);
    }
}

pub(crate) fn install(cx: &mut App) {
    // Closing the editor's window goes back to the start screen, on the project it showed;
    // closing the start screen ends the app. ⌘Q ends it from anywhere.
    cx.on_window_closed(|cx, closed| {
        crate::root::forget(closed);
        // An editor closed while the start window is open: back to it.
        if let Some(w) = crate::home::start_window(cx) {
            let _ = w.update(cx, |_, window, _| crate::windows::activate(window));
            return;
        }
        if cx.windows().is_empty() && !LEAVING.load(Ordering::Relaxed) {
            let project = EDITOR_PROJECT.lock().ok().and_then(|p| p.clone());
            match project {
                Some(project) => crate::home::relaunch_with(
                    None,
                    &["--show".to_string(), project.display().to_string()],
                    cx,
                ),
                None => cx.quit(),
            }
        }
    })
    .detach();
    let app = cx.to_async();
    QUIT.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move || {
            app.update(quit);
        }))
    });
    // GPUI supplies applicationWillTerminate:, but not this earlier, cancellable
    // delegate method. Add only the missing method, retaining all GPUI lifecycle hooks.
    // SAFETY: this runs on AppKit's main thread; the delegate is the live NSApplication
    // delegate, and the signature is NSUInteger (id, SEL, NSApplication *).
    unsafe {
        let application: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let delegate: *mut AnyObject = msg_send![application, delegate];
        let class: *const AnyClass = msg_send![delegate, class];
        let callback: extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize =
            should_terminate;
        let implementation: Imp = std::mem::transmute(callback);
        objc2::ffi::class_addMethod(
            class.cast_mut(),
            sel!(applicationShouldTerminate:),
            implementation,
            c"Q@:@".as_ptr(),
        );
    }
}
