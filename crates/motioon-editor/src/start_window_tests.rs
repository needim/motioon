//! The start window driven headless, as gpui-kit's UI integration tests drive a window
//! (`#[gpui_kit::test]`): the real `Home` in a test window, pressed with the pointer and the
//! keys, checked against what it writes to its workspace. A scenario that opened the start
//! window in a background window took seconds; one here takes a fraction of a second.
//!
//! It speaks the scenarios' language: controls are found by their `debug_control` targets
//! (`nav-media`, `ws-media:<file>`) and driven by the same commands (`target-click`, `key`,
//! `type`, `wheel`, `redraw`), sent as the window's own pointer, wheel and key events.
//!
//! The start window reads its workspaces and preferences from `HOME`, which is the process's,
//! and the targets are kept for the process too: each test holds [`serial`]'s lock, so they run
//! one at a time, each with a home of its own.
//!
//! Not every scenario runs here. Work on threads of the editor's own that report back through
//! GPUI (a component's still) trips the test scheduler; menus in a popover take Tab and Escape
//! differently from a real window; a project's own screen does not come up. Those stay in
//! `tests/scenarios.rs`.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use gpui::{
    AppContext as _, Bounds, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, PlatformInput, ScrollDelta, ScrollEvent, TestAppContext, Window, WindowBounds,
    WindowOptions, point, px, size,
};
use gpui_kit::test::TestWindowExt as _;

use crate::home::Home;

static SERIAL: Mutex<()> = Mutex::new(());

thread_local! {
    /// Whether this thread holds [`SERIAL`] (a test that opens a second start window).
    static HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The lock every test that sets `HOME` or reads the targets holds while it runs. A test that
/// already holds it (it opens the start window again) goes on.
pub(crate) struct Serial(Option<MutexGuard<'static, ()>>);

impl Drop for Serial {
    fn drop(&mut self) {
        if self.0.take().is_some() {
            HELD.with(|h| h.set(false));
        }
    }
}

pub(crate) fn serial() -> Serial {
    if HELD.with(|h| h.get()) {
        return Serial(None);
    }
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    HELD.with(|h| h.set(true));
    Serial(Some(guard))
}

/// A home of its own beside a test's folder (`dir`), with the left panel open and the tips
/// seen, as the scenarios' `Ui::home` makes it.
pub(crate) fn test_home(dir: &std::path::Path) -> PathBuf {
    let home = dir
        .parent()
        .expect("the folder is in the test's folder")
        .join("home");
    let prefs = home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME);
    if !prefs.join("ui.json").exists() {
        std::fs::create_dir_all(&prefs).unwrap();
        std::fs::write(
            prefs.join("ui.json"),
            r#"{"left_open": true, "tips_done": true}"#,
        )
        .unwrap();
    }
    home
}

/// Any path or string as an environment value.
pub(crate) fn os(v: impl AsRef<std::ffi::OsStr>) -> std::ffi::OsString {
    v.as_ref().to_os_string()
}

/// A start window in a headless window.
pub(crate) struct StartWindow {
    pub window: gpui::AnyWindowHandle,
    env: Vec<&'static str>,
    _lock: Serial,
}

impl StartWindow {
    /// The start window on a home a test made itself (`HOME` is `home`), with `env` set and
    /// the window `size` big, as a scenario started the editor.
    pub fn open_at(
        cx: &mut TestAppContext,
        home: &std::path::Path,
        env: &[(&'static str, std::ffi::OsString)],
        size_wh: (f32, f32),
    ) -> StartWindow {
        let lock = serial();
        crate::debug_control::forget_targets();
        // SAFETY: the lock keeps every other test that reads these (the start window tests and
        // the gallery's) waiting until this one is done.
        unsafe {
            std::env::set_var("HOME", home);
            for (k, v) in env {
                std::env::set_var(k, v);
            }
        }
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::bind_keys(cx);
        });
        let (w, h) = size_wh;
        let (window, _) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(w), px(h)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    let view = cx.new(|cx| Home::new(window, cx));
                    window.focus(&gpui::Focusable::focus_handle(view.read(cx), cx), cx);
                    view
                },
            )
            .expect("the start window opens")
        });
        let start = StartWindow {
            window,
            env: env.iter().map(|(k, _)| *k).collect(),
            _lock: lock,
        };
        start.send(cx, "redraw");
        start
    }

    fn with_window<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut Window, &mut gpui::App) -> R,
    ) -> R {
        cx.update_window(self.window, |_, window, cx| f(window, cx))
            .unwrap()
    }

    /// Where the target `name` is, if it was drawn in the last frame.
    pub fn try_bounds(&self, cx: &mut TestAppContext, name: &str) -> Option<[f64; 4]> {
        self.with_window(cx, |window, cx| {
            window.render_frame(cx);
            crate::debug_control::bounds_in(window, name).map(|b| {
                [
                    f64::from(b.origin.x),
                    f64::from(b.origin.y),
                    f64::from(b.size.width),
                    f64::from(b.size.height),
                ]
            })
        })
    }

    /// Where the target `name` is, waiting for it as the control file did (20 times, 50 ms
    /// apart): a real window draws on its own between two commands, and work on other threads
    /// (a project loading, a still drawn) finishes meanwhile; a headless one draws when asked.
    pub fn bounds(&self, cx: &mut TestAppContext, name: &str) -> [f64; 4] {
        for _ in 0..20 {
            if let Some(b) = self.try_bounds(cx, name) {
                return b;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            cx.run_until_parked();
            self.with_window(cx, |window, _| window.refresh());
        }
        self.try_bounds(cx, name)
            .unwrap_or_else(|| panic!("nothing called {name} is on screen"))
    }

    /// A point of the target `name`: `fx`, `fy` of its box (its middle by default).
    fn point_of(
        &self,
        cx: &mut TestAppContext,
        name: &str,
        fx: Option<&&str>,
        fy: Option<&&str>,
    ) -> gpui::Point<Pixels> {
        let [x, y, w, h] = self.bounds(cx, name);
        let f = |v: Option<&&str>| v.map_or(0.5, |v| v.parse::<f64>().expect("a fraction"));
        point(px((x + w * f(fx)) as f32), px((y + h * f(fy)) as f32))
    }

    /// One command of the scenarios' control file, then the window's work done.
    pub fn send(&self, cx: &mut TestAppContext, command: &str) {
        let parts: Vec<&str> = command.split_whitespace().collect();
        match parts.as_slice() {
            ["redraw"] => {}
            ["frames", n] => {
                let n: usize = n.parse().unwrap();
                self.with_window(cx, |window, cx| {
                    for _ in 0..n {
                        window.refresh();
                        window.render_frame(cx);
                    }
                });
            }
            [
                verb @ ("target-click" | "target-dblclick" | "target-rclick"),
                name,
                rest @ ..,
            ] => {
                let at = self.point_of(cx, name, rest.first(), rest.get(1));
                let (button, count) = match *verb {
                    "target-dblclick" => (MouseButton::Left, 2),
                    "target-rclick" => (MouseButton::Right, 1),
                    _ => (MouseButton::Left, 1),
                };
                self.click_at(cx, at, button, count);
            }
            ["click", x, y] => {
                let at = point(px(x.parse().unwrap()), px(y.parse().unwrap()));
                self.click_at(cx, at, MouseButton::Left, 1);
            }
            ["drag", x1, y1, x2, y2, ..] => {
                let from = point(px(x1.parse().unwrap()), px(y1.parse().unwrap()));
                let to = point(px(x2.parse().unwrap()), px(y2.parse().unwrap()));
                self.drag(cx, from, to);
            }
            ["target-drag", name, fx1, fy1, fx2, fy2] => {
                let from = self.point_of(cx, name, Some(fx1), Some(fy1));
                let to = self.point_of(cx, name, Some(fx2), Some(fy2));
                self.drag(cx, from, to);
            }
            ["mdown", x, y, ..] => {
                let at = point(px(x.parse().unwrap()), px(y.parse().unwrap()));
                self.move_to(cx, at);
                self.dispatch(
                    cx,
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: at,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                );
            }
            ["mdrag", x, y] => {
                let at = point(px(x.parse().unwrap()), px(y.parse().unwrap()));
                self.dispatch(
                    cx,
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: at,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::default(),
                    }),
                );
            }
            ["mup", x, y] => {
                let at = point(px(x.parse().unwrap()), px(y.parse().unwrap()));
                self.dispatch(
                    cx,
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: at,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                    }),
                );
            }
            ["target-move", name, rest @ ..] => {
                let at = self.point_of(cx, name, rest.first(), rest.get(1));
                self.move_to(cx, at);
            }
            ["move", x, y] => {
                let at = point(px(x.parse().unwrap()), px(y.parse().unwrap()));
                self.move_to(cx, at);
            }
            ["target-wheel", name, lines, rest @ ..] => {
                let at = self.point_of(cx, name, rest.first(), rest.get(1));
                self.wheel(cx, at, lines.parse().unwrap());
            }
            ["wheel", x, y, lines] => {
                let at = point(px(x.parse().unwrap()), px(y.parse().unwrap()));
                self.wheel(cx, at, lines.parse().unwrap());
            }
            ["key", key] => {
                let key = key.to_string();
                self.with_window(cx, |window, cx| window.press(&key, cx));
            }
            ["type", ..] => {
                let text = command.strip_prefix("type ").unwrap_or("").to_string();
                self.with_window(cx, |window, cx| window.input(&text, cx));
            }
            _ => panic!("the headless start window does not know the command {command:?}"),
        }
        cx.run_until_parked();
        self.with_window(cx, |window, cx| {
            window.refresh();
            window.render_frame(cx);
        });
    }

    fn dispatch(&self, cx: &mut TestAppContext, event: PlatformInput) {
        self.with_window(cx, |window, cx| {
            window.dispatch_event(event, cx);
            window.render_frame(cx);
        });
    }

    fn click_at(
        &self,
        cx: &mut TestAppContext,
        at: gpui::Point<Pixels>,
        button: MouseButton,
        count: usize,
    ) {
        self.move_to(cx, at);
        for click in 1..=count {
            self.dispatch(
                cx,
                PlatformInput::MouseDown(MouseDownEvent {
                    button,
                    position: at,
                    modifiers: Modifiers::default(),
                    click_count: click,
                    first_mouse: false,
                }),
            );
            self.dispatch(
                cx,
                PlatformInput::MouseUp(MouseUpEvent {
                    button,
                    position: at,
                    modifiers: Modifiers::default(),
                    click_count: click,
                }),
            );
        }
    }

    /// A press at `from`, moved in steps to `to` and let go there.
    fn drag(&self, cx: &mut TestAppContext, from: gpui::Point<Pixels>, to: gpui::Point<Pixels>) {
        self.move_to(cx, from);
        self.dispatch(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: from,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
        );
        for step in 1..=8 {
            let t = step as f32 / 8.;
            let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
            self.dispatch(
                cx,
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: at,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::default(),
                }),
            );
        }
        self.dispatch(
            cx,
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: to,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        );
    }

    fn move_to(&self, cx: &mut TestAppContext, at: gpui::Point<Pixels>) {
        self.dispatch(
            cx,
            PlatformInput::MouseMove(MouseMoveEvent {
                position: at,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
        );
    }

    /// A notched wheel of `lines` steps at `at` (negative scrolls the content up), as the
    /// control file's `wheel`.
    fn wheel(&self, cx: &mut TestAppContext, at: gpui::Point<Pixels>, lines: f32) {
        self.move_to(cx, at);
        self.dispatch(
            cx,
            PlatformInput::Scroll(ScrollEvent {
                position: at,
                delta: ScrollDelta::Lines(point(0., lines)),
                modifiers: Modifiers::default(),
                touch_phase: gpui::TouchPhase::Moved,
                source: Default::default(),
            }),
        );
    }
}

impl Drop for StartWindow {
    fn drop(&mut self) {
        // SAFETY: still under the lock (it is released after this).
        unsafe {
            for k in &self.env {
                std::env::remove_var(k);
            }
        }
    }
}
