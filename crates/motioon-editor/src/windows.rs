//! Opening the app's windows (the start window, a project's editor, a code window, the
//! component gallery) the one way: the place they were last when a display shows it, the
//! transparent title bar with the traffic lights inside the window, colors following the
//! system's appearance, and the seams tests drive them through: a window in the back that
//! takes no focus (`MOTIOON_DEBUG_BACKGROUND`), another size (`MOTIOON_DEBUG_WINDOW=WxH`) and
//! a control file (`MOTIOON_DEBUG_CONTROL`).

use std::path::PathBuf;

use gpui::{
    App, Bounds, Entity, SharedString, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions, px, size,
};

use crate::editor_state::SavedWindow;
use crate::root::Root;

/// A kind of window and how it opens.
pub(crate) struct Kind {
    pub title: SharedString,
    /// The size it opens at, centered, when nothing else says.
    pub size: (f32, f32),
    pub min: Option<(f32, f32)>,
    pub place: Place,
    /// Where the traffic lights sit, from the window's top left.
    pub traffic_lights: (f32, f32),
    pub control: Control,
}

/// Where a window opens.
pub(crate) enum Place {
    /// Its size, centered.
    Centered,
    /// Where it was last (when a display shows that place), else its size centered. A test
    /// size (`MOTIOON_DEBUG_WINDOW`) wins over both.
    Remembered(Option<SavedWindow>),
}

/// The control file of a window a test drives (`MOTIOON_DEBUG_CONTROL=<path>`).
pub(crate) enum Control {
    /// The path given.
    Given,
    /// The path given with a suffix (`.code`): a window that opens beside another.
    Suffix(&'static str),
    /// A project's editor: the path given, or, when the start window is open, a file of its
    /// own (`<path>.editor`, then `.editor-2`, …), since a shared queue would send input to
    /// the wrong window.
    Editor,
}

/// Whether windows open in the back without taking focus (`MOTIOON_DEBUG_BACKGROUND`): so
/// automated tests do not take over the person's keyboard and screen.
pub(crate) fn background() -> bool {
    crate::debug_control::launch().background
}

/// Brings `window` to the front, unless windows stay in the back ([`background`]).
pub(crate) fn activate(window: &mut Window) {
    if !background() {
        window.activate_window();
    }
}

/// Opens a window of `kind` with the view `build` makes. The view focuses what it wants and
/// says what its close button does itself.
pub(crate) fn open<V: 'static>(
    cx: &mut App,
    kind: Kind,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> anyhow::Result<WindowHandle<Root>>
where
    Entity<V>: Into<gpui::AnyView>,
{
    let background = background();
    let default = || WindowBounds::Windowed(Bounds::centered(None, size_of(kind.size), cx));
    let bounds = match kind.place {
        Place::Centered => default(),
        Place::Remembered(saved) => {
            let min = kind.min.unwrap_or((0., 0.));
            let asked = crate::debug_control::launch()
                .window
                .as_deref()
                .and_then(|v| debug_window_size(v, min));
            match asked {
                // A test size works even without an active display.
                Some(asked) => WindowBounds::Windowed(Bounds::centered(None, size_of(asked), cx)),
                None => saved
                    .and_then(|s| visible(s, min, cx))
                    .unwrap_or_else(default),
            }
        }
    };
    let control = kind.control;
    cx.open_window(
        WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: kind.min.map(size_of),
            // The system bar is hidden; the traffic lights sit inside the window's own top.
            titlebar: Some(TitlebarOptions {
                title: Some(kind.title),
                appears_transparent: true,
                traffic_light_position: Some(gpui::point(
                    px(kind.traffic_lights.0),
                    px(kind.traffic_lights.1),
                )),
            }),
            focus: !background,
            ..Default::default()
        },
        move |window, cx| {
            if background {
                send_window_to_back(window);
            }
            if let Some(path) = control_file(control, cx) {
                crate::debug_control::start(window, cx, path);
            }
            // Colors follow the system (appearance, accent, contrast, motion): read now and
            // again whenever the appearance changes.
            crate::system::refresh(window, cx);
            window
                .observe_window_appearance(|window, cx| {
                    crate::system::refresh(window, cx);
                    window.refresh();
                })
                .detach();
            let view = build(window, cx);
            crate::root::wrap(view, window, cx)
        },
    )
}

fn size_of((w, h): (f32, f32)) -> gpui::Size<gpui::Pixels> {
    size(px(w), px(h))
}

/// The saved place, no smaller than `min`, when a connected display shows it.
fn visible(s: SavedWindow, min: (f32, f32), cx: &App) -> Option<WindowBounds> {
    let b = Bounds::new(
        gpui::point(px(s.x), px(s.y)),
        size(px(s.w.max(min.0)), px(s.h.max(min.1))),
    );
    cx.displays()
        .iter()
        .any(|d| d.bounds().intersects(&b))
        .then_some(if s.maximized {
            WindowBounds::Maximized(b)
        } else {
            WindowBounds::Windowed(b)
        })
}

fn control_file(control: Control, cx: &App) -> Option<PathBuf> {
    let mut path = crate::debug_control::control_path()?.clone();
    match control {
        Control::Given => {}
        Control::Suffix(suffix) => path.as_mut_os_string().push(suffix),
        Control::Editor => {
            if crate::home::start_window(cx).is_some() {
                static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                path.as_mut_os_string().push(if n == 0 {
                    ".editor".to_string()
                } else {
                    format!(".editor-{}", n + 1)
                });
            }
        }
    }
    Some(path)
}

/// Sends the window behind all windows (for automated tests; it can still be captured with
/// `screencapture -l`).
fn send_window_to_back(window: &Window) {
    if let Some(w) = crate::system::ns_window(window) {
        // SAFETY: main thread; valid NSWindow.
        unsafe {
            let _: () = objc2::msg_send![
                w,
                orderBack: std::ptr::null_mut::<objc2::runtime::AnyObject>()
            ];
        }
    }
}

/// Test window sizes must be finite, positive, and no smaller than the window allows.
fn debug_window_size(value: &str, minimum: (f32, f32)) -> Option<(f32, f32)> {
    let (w, h) = value.split_once('x')?;
    let (w, h) = (w.parse::<f32>().ok()?, h.parse::<f32>().ok()?);
    (w.is_finite() && h.is_finite() && w > 0. && h > 0.)
        .then(|| (w.max(minimum.0), h.max(minimum.1)))
}

#[cfg(test)]
mod tests {
    use super::debug_window_size;

    #[test]
    fn debug_window_sizes_reject_invalid_values_and_respect_minimums() {
        assert_eq!(
            debug_window_size("960x620", (960., 620.)),
            Some((960., 620.))
        );
        assert_eq!(
            debug_window_size("240x180", (960., 620.)),
            Some((960., 620.))
        );
        assert_eq!(
            debug_window_size("1920x1080", (960., 620.)),
            Some((1920., 1080.))
        );
        for value in [
            "0x620",
            "960x0",
            "-1x620",
            "NaNx620",
            "960xinf",
            "960",
            "960x620x1",
            "badx620",
        ] {
            assert_eq!(debug_window_size(value, (960., 620.)), None, "{value}");
        }
    }
}
