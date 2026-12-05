//! The macOS settings the UI follows (Human Interface Guidelines): light / dark appearance, the
//! accent color, "Increase contrast" and "Reduce motion" (System Settings › Accessibility ›
//! Display). Read on the main thread when the window's appearance changes and on the editor's
//! idle poll, so a change in System Settings shows up within a couple of seconds.
//!
//! Also the app's other seams with the system: its questions, file choosers and save panel,
//! starting an editor, the pasteboard and the Trash. Each one a test drives honours one
//! variable in place of the system's dialog (`MOTIOON_DEBUG_PROMPT_ANSWER`, `_PICK`,
//! `_SAVE_DIR`, `_OPENED`).

use std::path::{Path, PathBuf};

use gpui::{Window, WindowAppearance};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};

/// The exact path confirmed by AppKit. GPUI's save prompt can shorten names with
/// several extensions after the panel has checked for an existing file.
pub fn export_save_path(
    directory: &std::path::Path,
    name: &str,
) -> futures::channel::oneshot::Receiver<Option<std::path::PathBuf>> {
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;

    // Tests save in their folder without asking, as `pick_save_folder` does.
    if let Some(folder) = debug_save_dir() {
        return answered(Some(folder.join(name)));
    }

    let (tx, rx) = futures::channel::oneshot::channel();
    // SAFETY: called by the export button on the main thread. AppKit copies the
    // completion block and calls it on the main thread with the panel still alive.
    unsafe {
        let panel: *mut AnyObject = msg_send![class!(NSSavePanel), savePanel];
        if let Ok(path) = CString::new(directory.as_os_str().as_bytes()) {
            let url: *mut AnyObject = msg_send![class!(NSURL),
                fileURLWithFileSystemRepresentation: path.as_ptr(),
                isDirectory: Bool::YES,
                relativeToURL: std::ptr::null_mut::<AnyObject>()
            ];
            let _: () = msg_send![panel, setDirectoryURL: url];
        }
        let name = objc2_foundation::NSString::from_str(name);
        let _: () = msg_send![panel, setNameFieldStringValue: &*name];
        let tx = std::cell::Cell::new(Some(tx));
        let handler = block2::RcBlock::new(move |response: isize| {
            let result = (response == 1)
                .then(|| {
                    let url: *mut AnyObject = msg_send![panel, URL];
                    let file: Bool = msg_send![url, isFileURL];
                    if !file.as_bool() {
                        return None;
                    }
                    let bytes: *const std::ffi::c_char = msg_send![url, fileSystemRepresentation];
                    (!bytes.is_null()).then(|| {
                        std::path::PathBuf::from(std::ffi::OsStr::from_bytes(
                            CStr::from_ptr(bytes).to_bytes(),
                        ))
                    })
                })
                .flatten();
            if let Some(tx) = tx.take() {
                let _ = tx.send(result);
            }
        });
        let _: () = msg_send![panel, beginWithCompletionHandler: &*handler];
    }
    rx
}

/// The window's NSWindow (used on the main thread).
/// Shows `path` selected in a Finder window. Not starting `open` is not reported: it only
/// happens when the system cannot run a program at all.
pub fn reveal(path: &Path) {
    let _ = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
}

pub fn ns_window(window: &Window) -> Option<*mut AnyObject> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(h) = handle.as_raw() else {
        return None;
    };
    // SAFETY: ns_view is a valid NSView.
    let w: *mut AnyObject = unsafe { msg_send![h.ns_view.as_ptr() as *mut AnyObject, window] };
    (!w.is_null()).then_some(w)
}

/// GPUI's NSView of the window: screen reader announcements and gestures go through it.
pub fn ns_view(window: &Window) -> Option<*mut AnyObject> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(h) = handle.as_raw() else {
        return None;
    };
    Some(h.ns_view.as_ptr() as *mut AnyObject)
}

/// What a file chooser answers: the paths chosen, `None` when it was cancelled.
pub type Picked = futures::channel::oneshot::Receiver<anyhow::Result<Option<Vec<PathBuf>>>>;

/// An answer given at once, as a chooser or a question gives it later.
fn answered<T>(value: T) -> futures::channel::oneshot::Receiver<T> {
    let (tx, rx) = futures::channel::oneshot::channel();
    let _ = tx.send(value);
    rx
}

/// Asks a question in a sheet on `window` (a warning, with `buttons`): the index of the
/// button pressed. Tests answer it (`MOTIOON_DEBUG_PROMPT_ANSWER`: the index), since a window
/// in the back can't show a sheet to anybody.
pub fn ask(
    window: &mut Window,
    cx: &mut gpui::App,
    title: &str,
    detail: &str,
    buttons: &[&str],
) -> futures::channel::oneshot::Receiver<usize> {
    match std::env::var("MOTIOON_DEBUG_PROMPT_ANSWER")
        .ok()
        .and_then(|a| a.parse::<usize>().ok())
    {
        Some(a) => answered(a),
        None => window.prompt(gpui::PromptLevel::Warning, title, Some(detail), buttons, cx),
    }
}

/// The system's chooser of files or folders to open. Tests answer it (`MOTIOON_DEBUG_PICK`:
/// paths separated by ":").
pub fn pick_paths(cx: &mut gpui::App, options: gpui::PathPromptOptions) -> Picked {
    match std::env::var_os("MOTIOON_DEBUG_PICK") {
        Some(picked) => answered(Ok(Some(std::env::split_paths(&picked).collect()))),
        None => cx.prompt_for_paths(options),
    }
}

/// The folder tests save in without being asked (`MOTIOON_DEBUG_SAVE_DIR`). Like the other
/// answers tests give the system's dialogs here, it is read when the dialog would open, not
/// once at launch (`DebugLaunch`): the headless start window tests set it per test, in one
/// process.
fn debug_save_dir() -> Option<PathBuf> {
    std::env::var_os("MOTIOON_DEBUG_SAVE_DIR").map(PathBuf::from)
}

/// The system's chooser of a folder to save files in, its button saying `prompt`. Tests
/// answer it (`MOTIOON_DEBUG_SAVE_DIR`: the folder).
pub fn pick_save_folder(cx: &mut gpui::App, prompt: &str) -> Picked {
    match debug_save_dir() {
        Some(folder) => answered(Ok(Some(vec![folder]))),
        None => cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt.to_string().into()),
        }),
    }
}

/// For tests (`MOTIOON_DEBUG_OPENED`): instead of starting an editor on `path` with `args`,
/// the path and the arguments are written to that file, one per line. Whether they were.
pub fn opened(path: Option<&Path>, args: &[String]) -> bool {
    let Some(file) = std::env::var_os("MOTIOON_DEBUG_OPENED") else {
        return false;
    };
    let mut lines = vec![path.map(|p| p.display().to_string()).unwrap_or_default()];
    lines.extend(args.iter().cloned());
    if let Err(e) = std::fs::write(&file, lines.join("\n")) {
        eprintln!(
            "motioon: could not write {}: {e}",
            Path::new(&file).display()
        );
    }
    true
}

/// Reads the settings and applies them to the theme. Returns whether anything changed (the
/// caller redraws).
pub fn refresh(window: &Window, cx: &mut gpui::App) -> bool {
    let dark = matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    // SAFETY: called on the main thread; NSWorkspace and NSColor class methods with no arguments.
    let (high_contrast, reduce_motion, accent) = unsafe {
        let ws: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let hc: Bool = msg_send![ws, accessibilityDisplayShouldIncreaseContrast];
        let rm: Bool = msg_send![ws, accessibilityDisplayShouldReduceMotion];
        (hc.as_bool(), rm.as_bool(), accent_color())
    };
    // Background QA can exercise these branches without changing the person's settings.
    let (contrast_override, motion_override, accent_override) =
        crate::debug_control::launch().system;
    let changed = crate::theme::set_system(
        dark,
        contrast_override.unwrap_or(high_contrast),
        motion_override.unwrap_or(reduce_motion),
        accent_override.or(accent),
    );
    // gpui's animations and gpui-kit's components (spinner, tooltip, tabs) read gpui's own
    // flag; the editor's controls read the theme's. Both are set from the same value here.
    cx.set_reduce_motion(crate::theme::reduce_motion());
    // gpui-kit's components take the new look too (and the first one, at the first window).
    static THEMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if changed || !THEMED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        crate::kit_theme::apply(cx);
    }
    changed
}

/// With a control file: contrast and motion accept 0/1, and accent accepts RRGGBB or #RRGGBB.
pub(crate) fn debug_settings(
    enabled: bool,
    contrast: Option<&str>,
    motion: Option<&str>,
    accent: Option<&str>,
) -> (Option<bool>, Option<bool>, Option<u32>) {
    if !enabled {
        return (None, None, None);
    }
    let flag = |value| match value {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    };
    let accent = accent.and_then(|value| {
        let hex = value.strip_prefix('#').unwrap_or(value);
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(hex, 16).ok()
    });
    (flag(contrast), flag(motion), accent)
}

/// The user's accent color (System Settings › Appearance) as 0xRRGGBB in sRGB.
///
/// # Safety
/// Main thread only.
unsafe fn accent_color() -> Option<u32> {
    unsafe {
        let color: *mut AnyObject = msg_send![class!(NSColor), controlAccentColor];
        let space: *mut AnyObject = msg_send![class!(NSColorSpace), sRGBColorSpace];
        if color.is_null() || space.is_null() {
            return None;
        }
        let srgb: *mut AnyObject = msg_send![color, colorUsingColorSpace: space];
        if srgb.is_null() {
            return None;
        }
        let r: f64 = msg_send![srgb, redComponent];
        let g: f64 = msg_send![srgb, greenComponent];
        let b: f64 = msg_send![srgb, blueComponent];
        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        Some((byte(r) << 16) | (byte(g) << 8) | byte(b))
    }
}

/// Development: `MOTIOON_DEBUG_APPEARANCE=light|dark` forces this app's appearance (NSApp
/// appearance), so light mode can be checked without changing System Settings.
pub fn force_appearance_from_env() {
    let name = match crate::debug_control::launch().appearance.as_deref() {
        Some("light") => "NSAppearanceNameAqua",
        Some("dark") => "NSAppearanceNameDarkAqua",
        _ => return,
    };
    // SAFETY: main thread, before any window opens; NSAppearance named lookup with a constant name.
    unsafe {
        let name = objc2_foundation::NSString::from_str(name);
        let appearance: *mut AnyObject = msg_send![class!(NSAppearance), appearanceNamed: &*name];
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, setAppearance: appearance];
    }
}

/// Files on the pasteboard (copied in Finder): their paths. GPUI's clipboard gives only
/// their names as text.
pub fn pasteboard_files() -> Vec<std::path::PathBuf> {
    // SAFETY: a class method returning the shared pasteboard (or nil).
    let board: *mut AnyObject = unsafe { msg_send![class!(NSPasteboard), generalPasteboard] };
    files_on(board)
}

/// The file paths on a pasteboard (`board` may be nil).
fn files_on(board: *mut AnyObject) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if board.is_null() {
        return out;
    }
    // SAFETY: AppKit calls on a pasteboard object; every object is checked for nil, and the
    // UTF-8 strings are copied before the objects they belong to go.
    unsafe {
        let items: *mut AnyObject = msg_send![board, pasteboardItems];
        if items.is_null() {
            return out;
        }
        let count: usize = msg_send![items, count];
        let kind = objc2_foundation::NSString::from_str("public.file-url");
        for i in 0..count {
            let item: *mut AnyObject = msg_send![items, objectAtIndex: i];
            let text: *mut AnyObject = msg_send![item, stringForType: &*kind];
            if text.is_null() {
                continue;
            }
            let url: *mut AnyObject = msg_send![class!(NSURL), URLWithString: text];
            if url.is_null() {
                continue;
            }
            let path: *mut AnyObject = msg_send![url, path];
            if path.is_null() {
                continue;
            }
            let utf8: *const std::ffi::c_char = msg_send![path, UTF8String];
            if !utf8.is_null() {
                let p = std::ffi::CStr::from_ptr(utf8)
                    .to_string_lossy()
                    .into_owned();
                out.push(std::path::PathBuf::from(p));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_overrides_require_a_control_file_and_valid_values() {
        assert_eq!(
            debug_settings(false, Some("1"), Some("1"), Some("#F8C800")),
            (None, None, None)
        );
        assert_eq!(
            debug_settings(true, Some("1"), Some("0"), Some("#F8C800")),
            (Some(true), Some(false), Some(0xf8c800))
        );
        assert_eq!(
            debug_settings(true, Some("0"), Some("1"), Some("2563eb")),
            (Some(false), Some(true), Some(0x2563eb))
        );
        for invalid in ["", "yes", "NaN", "12345", "1234567", "+12345", "gggggg"] {
            assert_eq!(
                debug_settings(true, Some(invalid), Some(invalid), Some(invalid)),
                (None, None, None)
            );
        }
    }

    #[test]
    fn files_copied_in_finder_are_read_from_the_pasteboard() {
        // A pasteboard of the test's own: the user's clipboard is not touched.
        unsafe {
            let name = objc2_foundation::NSString::from_str(&format!(
                "motioon-test-{}",
                std::process::id()
            ));
            let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
            let _: isize = msg_send![board, clearContents];
            let path = objc2_foundation::NSString::from_str("/tmp/a logo.png");
            let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: &*path];
            let list: *mut AnyObject = msg_send![class!(NSArray), arrayWithObject: url];
            let _: Bool = msg_send![board, writeObjects: list];
            assert_eq!(
                files_on(board),
                [std::path::PathBuf::from("/tmp/a logo.png")]
            );
            let _: () = msg_send![board, releaseGlobally];
        }
    }
}
