//! Development: a control file for driving the editor without touching the user's cursor and keyboard.
//!
//! An editor started with `MOTIOON_DEBUG_CONTROL=<path>` watches this file. Each line written to
//! the file is a command; commands are read and the file is deleted, then the number of command
//! batches processed so far is written to `<path>.done`. Events are created as macOS events
//! (NSEvent) and delivered straight to the editor window: they never go through the system input
//! queue, the cursor or focus; it works while the window is in the background and unfocused.
//! If another open window already uses a control path, the new window uses `-2`, `-3`, etc.
//! Its chosen path is printed to stderr. This also isolates several open code windows.
//! A line that could not be run is appended to `<path>.errors` with the reason.
//!
//! Commands (coordinates are points relative to the window's top left):
//!   click X Y [cmd shift alt ctrl]   dblclick X Y   rclick X Y   clickn X Y N   move X Y [mods]
//!   drag X1 Y1 X2 Y2 [mods] [hold]   dragto X1 Y1 X2 Y2 [mods]   up X Y   mods [cmd shift alt ctrl]   redraw
//!   mdown X Y [mods] / mdrag X Y / mup X Y   (a drag in steps, e.g. to take a screenshot mid-drag)
//!   key <key: escape, space, enter, backspace, tab, left, right, up, down, z, cmd-z ...>
//!   keydown KEY / keyup KEY    (a shortcut held across frames)
//!   type <text>   (the rest of the line, one key press per character)
//!   library-work  (writes thumbnails started and component stills made to <control>.work)
//!   measure-frames N  (builds N frames and records up to 400 of their times in microseconds to <control>.timing)
//!   frames N   (draws N frames one after another, as fast as they come: playback at the rate
//!              the editor can keep, where a window in the back gets no frames of its own)
//!   magnify F   smartmagnify   (trackpad gestures at the pointer: a pinch step of F, 0.5 is
//!              half as large again; a two-finger double tap)
//!   wheel X Y LINES   (a notched mouse wheel: LINES steps, negative scrolls the content up)
//!   bounds NAME   (writes the target's box, `x y w h`, to `<path>.bounds`)
//!   windows       (writes this process's open window count to `<path>.windows`)
//!   viewport      (writes this window's logical `width height` to `<path>.viewport`)
//!   close-window / quit-app   (AppKit's close button / application termination request)
//! (`drag … hold` keeps the button down for `dragto` / `up`; `mods` with no names releases them.)
//!
//! By name instead of coordinates, so a script survives layout changes (FX FY are fractions
//! of the target's box, default its center):
//!   target-click NAME [FX FY]   target-dblclick NAME [FX FY]   target-rclick NAME [FX FY]   target-drag NAME FX1 FY1 FX2 FY2
//!   target-move NAME [FX FY]    target-wheel NAME LINES [FX FY]
//!   layer-click ID [FX FY]      layer-dblclick ID [FX FY]      layer-drag ID FX1 FY1 FX2 FY2
//! A target is a piece of the UI that reports its bounds with [`target`]; a layer is its
//! box on the canvas. Used by the scenario tests (`tests/scenarios.rs`).
//!
//! A window's view can take commands of its own ([`on_command`]): the project editor's
//! (`select`, `time`, `format`, …) set it up the way a scenario starts, and are listed in
//! `editor/debug.rs`. Each runs once, when its line is read; one that has to wait for the
//! editor (its first picture) is tried again for up to ten seconds.
//!
//! What is fixed for the whole run is read once at launch ([`DebugLaunch`]).

use std::path::PathBuf;
use std::time::Duration;

use gpui::{App, AsyncWindowContext, Window};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::{NSPoint, NSRect, NSString};

type Id = *mut AnyObject;

/// The control file given at launch (`MOTIOON_DEBUG_CONTROL`), read once.
pub fn control_path() -> Option<&'static PathBuf> {
    static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| std::env::var_os("MOTIOON_DEBUG_CONTROL").map(PathBuf::from))
        .as_ref()
}

/// Is the editor being driven by a control file?
pub fn enabled() -> bool {
    // Always in the unit tests: the headless start window tests find controls by their marks.
    cfg!(test) || control_path().is_some()
}

/// Development settings given at launch (environment variables), read once in `main`.
#[derive(Default)]
pub struct DebugLaunch {
    /// `MOTIOON_DEBUG_PANES=right,bottom`: the Inspector's width and the timeline's height,
    /// in place of the saved ones.
    pub panes: Option<(f32, f32)>,
    /// `MOTIOON_DEBUG_FRAMETIME=1`: what a frame costs, on stderr once a second.
    pub frame_time: bool,
    /// `MOTIOON_DEBUG_CANVAS=1` (with a control file): each new canvas picture saved to
    /// `<control-path>.canvas.png`.
    pub canvas: bool,
    /// `MOTIOON_DEBUG_TIPS=1`: the first-run tips even in a background window.
    pub tips: bool,
    /// `MOTIOON_DEBUG_DROP=canvas|timeline|media|window`: the file drop highlight held there
    /// (a real file drag cannot be simulated).
    pub drop: Option<String>,
    /// `MOTIOON_DEBUG_MAKING="2/5 Changed the video"`: a video shown as being made.
    pub making: Option<String>,
    /// `MOTIOON_DEBUG_EAGER_GRID=1` (with a control file): library grids build every card.
    pub eager_grid: bool,
    /// `MOTIOON_DEBUG_STORYBOARD_PROMPT=<file>`: the storyboard request written there instead
    /// of being sent to the agent.
    pub storyboard_prompt: Option<PathBuf>,
    /// `MOTIOON_DEBUG_TOASTS=<file>`: each toast appended to that file, a line each.
    pub toasts: Option<PathBuf>,
    /// `MOTIOON_DEBUG_TRASH=<folder>`: what is deleted is moved there, not to the Trash.
    pub trash: Option<PathBuf>,
    /// `MOTIOON_DEBUG_BACKGROUND=1`: windows open in the back without taking the focus, so
    /// automated tests do not take over the person's keyboard and screen.
    pub background: bool,
    /// `MOTIOON_DEBUG_WINDOW=WxH`: the start window and the editor open at this size.
    pub window: Option<String>,
    /// `MOTIOON_DEBUG_APPEARANCE=light|dark`: this app's appearance, forced.
    pub appearance: Option<String>,
    /// With a control file, `MOTIOON_DEBUG_HIGH_CONTRAST=0|1`, `MOTIOON_DEBUG_REDUCE_MOTION=0|1`
    /// and `MOTIOON_DEBUG_ACCENT=RRGGBB`: the system's settings, overridden.
    pub system: (Option<bool>, Option<bool>, Option<u32>),
}

static LAUNCH: std::sync::OnceLock<DebugLaunch> = std::sync::OnceLock::new();

impl DebugLaunch {
    /// Reads the settings from the environment (once, at launch).
    pub fn read() -> &'static DebugLaunch {
        LAUNCH.get_or_init(|| {
            let var = |name: &str| std::env::var(name).ok();
            let on = |name: &str| std::env::var_os(name).is_some();
            let control = control_path().is_some();
            DebugLaunch {
                panes: var("MOTIOON_DEBUG_PANES").and_then(|s| {
                    let (r, t) = s.split_once(',')?;
                    Some((r.trim().parse().ok()?, t.trim().parse().ok()?))
                }),
                frame_time: on("MOTIOON_DEBUG_FRAMETIME"),
                canvas: control && var("MOTIOON_DEBUG_CANVAS").as_deref() == Some("1"),
                tips: on("MOTIOON_DEBUG_TIPS"),
                drop: var("MOTIOON_DEBUG_DROP"),
                making: var("MOTIOON_DEBUG_MAKING"),
                eager_grid: control && on("MOTIOON_DEBUG_EAGER_GRID"),
                storyboard_prompt: std::env::var_os("MOTIOON_DEBUG_STORYBOARD_PROMPT")
                    .map(PathBuf::from),
                toasts: std::env::var_os("MOTIOON_DEBUG_TOASTS").map(PathBuf::from),
                trash: std::env::var_os("MOTIOON_DEBUG_TRASH").map(PathBuf::from),
                background: on("MOTIOON_DEBUG_BACKGROUND"),
                window: var("MOTIOON_DEBUG_WINDOW"),
                appearance: var("MOTIOON_DEBUG_APPEARANCE"),
                system: crate::system::debug_settings(
                    control,
                    var("MOTIOON_DEBUG_HIGH_CONTRAST").as_deref(),
                    var("MOTIOON_DEBUG_REDUCE_MOTION").as_deref(),
                    var("MOTIOON_DEBUG_ACCENT").as_deref(),
                ),
            }
        })
    }
}

/// The settings given at launch; none in the unit tests, which never run `main`.
pub fn launch() -> &'static DebugLaunch {
    LAUNCH.get_or_init(DebugLaunch::default)
}

/// Work counted by name while the editor is driven (`library-work` reads them).
static COUNTS: std::sync::Mutex<Vec<(&'static str, usize)>> = std::sync::Mutex::new(Vec::new());

/// Counts one more piece of work called `name` (a thumbnail started, a still made), when the
/// editor is driven by a control file.
pub fn count(name: &'static str) {
    if !enabled() {
        return;
    }
    let mut counts = COUNTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match counts.iter_mut().find(|(n, _)| *n == name) {
        Some((_, c)) => *c += 1,
        None => counts.push((name, 1)),
    }
}

fn counted(name: &str) -> usize {
    COUNTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(0, |(_, c)| *c)
}

/// What a window's view did with a control-file line.
pub enum Handled {
    /// Not one of its commands: the line is input (or unknown).
    NotMine,
    Done,
    /// It cannot run yet (the editor has not drawn its first picture): tried again.
    NotYet(String),
    /// It cannot run: why.
    Refused(String),
}

type Handler = std::rc::Rc<dyn Fn(&str, &mut Window, &mut App) -> Handled>;

thread_local! {
    /// The commands of each window's view, by window. Control files are read on the main
    /// thread, where windows live.
    static HANDLERS: std::cell::RefCell<Vec<(u64, Handler)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Gives `window`'s control file the commands of its view: `run` is asked about every line
/// before it is taken as input.
pub fn on_command(window: &Window, run: impl Fn(&str, &mut Window, &mut App) -> Handled + 'static) {
    if !enabled() {
        return;
    }
    let id = window.window_handle().window_id().as_u64();
    HANDLERS.with_borrow_mut(|handlers| {
        handlers.retain(|(w, _)| *w != id);
        handlers.push((id, std::rc::Rc::new(run)));
    });
}

fn handle(line: &str, window: &mut Window, cx: &mut App) -> Handled {
    let id = window.window_handle().window_id().as_u64();
    let Some(run) = HANDLERS.with_borrow(|handlers| {
        handlers
            .iter()
            .find(|(w, _)| *w == id)
            .map(|(_, run)| run.clone())
    }) else {
        return Handled::NotMine;
    };
    run(line, window, cx)
}

/// Notes a line that could not be run in `<path>.errors` (and on stderr).
fn refuse(path: &std::path::Path, line: &str, why: &str) {
    use std::io::Write as _;
    eprintln!("debug-control: {line}: {why}");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(format!("{}.errors", path.display()))
    {
        let _ = writeln!(f, "{line}: {why}");
    }
}

/// A drawn target: its window, its name, its bounds in window points (x, y, width, height),
/// and when it was drawn.
struct Target {
    window: u64,
    name: String,
    rect: [f64; 4],
    at: std::time::Instant,
}

/// The targets as last drawn, of every window of the process.
static TARGETS: std::sync::Mutex<Vec<Target>> = std::sync::Mutex::new(Vec::new());

static CONTROLS: std::sync::Mutex<Vec<(u64, PathBuf)>> = std::sync::Mutex::new(Vec::new());

/// Optional canvas evidence from this app's own readback, independent of WindowServer.
/// This is the canvas, not a screenshot of the window or its controls.
pub fn save_canvas(window: &Window, bgra: &[u8], size: (u32, u32)) {
    if !enabled() {
        return;
    }
    if !launch().canvas {
        return;
    }
    let id = window.window_handle().window_id().as_u64();
    let path = CONTROLS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|(window, _)| *window == id)
        .map(|(_, path)| path.clone());
    let Some(path) = path else { return };
    let output = PathBuf::from(format!("{}.canvas.png", path.display()));
    let pending = PathBuf::from(format!("{}.canvas.pending.png", path.display()));
    let mut rgba = bgra.to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let result = image::save_buffer_with_format(
        &pending,
        &rgba,
        size.0,
        size.1,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| e.to_string())
    .and_then(|()| std::fs::rename(&pending, &output).map_err(|e| e.to_string()));
    if let Err(error) = result {
        eprintln!("debug canvas: {error}");
        let _ = std::fs::remove_file(pending);
    }
}

/// A window draws all its targets in one pass: one drawn this long before the window's
/// newest was not in its last frame (it is gone from the screen).
const SAME_FRAME: Duration = Duration::from_millis(120);

/// Reports where something is, under a name the control file can use. Nothing happens
/// unless the editor is driven by a control file.
pub fn mark(window: &gpui::Window, name: impl Into<String>, bounds: gpui::Bounds<gpui::Pixels>) {
    if !enabled() {
        return;
    }
    let id = window.window_handle().window_id().as_u64();
    let (name, b) = (name.into(), bounds);
    let rect = [
        f32::from(b.origin.x) as f64,
        f32::from(b.origin.y) as f64,
        f32::from(b.size.width) as f64,
        f32::from(b.size.height) as f64,
    ];
    let at = std::time::Instant::now();
    let mut targets = TARGETS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match targets
        .iter_mut()
        .find(|t| t.window == id && t.name == name)
    {
        Some(t) => {
            t.rect = rect;
            t.at = at;
        }
        None => targets.push(Target {
            window: id,
            name,
            rect,
            at,
        }),
    }
}

/// Where the target `name` of `window` is, if it was in the window's last frame.
fn find(window: u64, name: &str) -> Option<[f64; 4]> {
    let targets = TARGETS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let newest = targets
        .iter()
        .filter(|t| t.window == window)
        .map(|t| t.at)
        .max()?;
    targets
        .iter()
        .find(|t| t.window == window && t.name == name && newest.duration_since(t.at) < SAME_FRAME)
        .map(|t| t.rect)
}

/// Where the target `name` of `window` was in its last frame (the headless tests).
#[cfg(test)]
pub(crate) fn bounds_in(window: &gpui::Window, name: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
    let [x, y, w, h] = find(window.window_handle().window_id().as_u64(), name)?;
    Some(gpui::Bounds::new(
        gpui::point(gpui::px(x as f32), gpui::px(y as f32)),
        gpui::size(gpui::px(w as f32), gpui::px(h as f32)),
    ))
}

/// Forgets every target (a headless test's windows reuse the ids of an earlier test's).
#[cfg(test)]
pub(crate) fn forget_targets() {
    TARGETS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
}

/// An invisible child that reports the bounds of its parent under `name` (the parent must be
/// `relative`). Costs nothing unless the editor is driven by a control file.
/// Never in an element that scrolls: it is as big as that element, so it counts as content
/// and the element scrolls by its padding. Put it in a `relative()` wrapper around it.
pub fn target(name: impl Into<String>) -> impl gpui::IntoElement {
    use gpui::Styled as _;
    let name = name.into();
    // Pinned to the corner: an absolute element without an inset sits where it would flow,
    // after the siblings before it.
    gpui::canvas(
        move |b, window, _| mark(window, name.clone(), b),
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Turns a command that names its target into one with coordinates.
fn resolve(window: u64, line: &str) -> Result<String, String> {
    let p: Vec<&str> = line.split_whitespace().collect();
    let Some((kind, verb)) = p.first().and_then(|c| c.split_once('-')) else {
        return Ok(line.to_string());
    };
    if !matches!(kind, "target" | "layer")
        || !matches!(
            verb,
            "click" | "dblclick" | "rclick" | "drag" | "move" | "wheel"
        )
    {
        return Ok(line.to_string());
    }
    let name = p.get(1).ok_or("the target's name is missing")?;
    let key = if kind == "layer" {
        format!("layer:{name}")
    } else {
        name.to_string()
    };
    let [x, y, w, h] =
        find(window, &key).ok_or_else(|| format!("nothing called \"{key}\" is on screen"))?;
    let at = |i: usize, default: f64| -> Result<f64, String> {
        match p.get(i) {
            Some(v) => v.parse().map_err(|_| format!("value {i} is not a number")),
            None => Ok(default),
        }
    };
    Ok(if verb == "drag" {
        format!(
            "drag {} {} {} {}",
            x + w * at(2, 0.5)?,
            y + h * at(3, 0.5)?,
            x + w * at(4, 0.5)?,
            y + h * at(5, 0.5)?
        )
    } else if verb == "wheel" {
        let lines = p.get(2).ok_or("the number of lines is missing")?;
        format!(
            "wheel {} {} {lines}",
            x + w * at(3, 0.5)?,
            y + h * at(4, 0.5)?
        )
    } else {
        format!("{verb} {} {}", x + w * at(2, 0.5)?, y + h * at(3, 0.5)?)
    })
}

const LEFT_DOWN: usize = 1;
const LEFT_UP: usize = 2;
const MOVED: usize = 5;
const LEFT_DRAGGED: usize = 6;
const KEY_DOWN: usize = 10;
const KEY_UP: usize = 11;
const FLAGS_CHANGED: usize = 12;

const SHIFT: usize = 1 << 17;
const CONTROL: usize = 1 << 18;
const ALT: usize = 1 << 19;
const COMMAND: usize = 1 << 20;

pub fn start(window: &mut Window, cx: &mut App, path: PathBuf) {
    let (Some(target), Some(view)) = (
        crate::system::ns_window(window),
        crate::system::ns_view(window),
    ) else {
        return;
    };
    // Home can be opened after an editor, and several code windows can coexist. Their
    // requested paths may match, but a command must have exactly one recipient.
    let path = {
        let live: Vec<_> = cx
            .windows()
            .iter()
            .map(|w| w.window_id().as_u64())
            .collect();
        let mut controls = CONTROLS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        controls.retain(|(id, _)| live.contains(id));
        let mut chosen = path.clone();
        let mut suffix = 2;
        while controls.iter().any(|(_, p)| *p == chosen) {
            chosen = path.clone();
            chosen.as_mut_os_string().push(format!("-{suffix}"));
            suffix += 1;
        }
        controls.push((window.window_handle().window_id().as_u64(), chosen.clone()));
        chosen
    };
    eprintln!(
        "debug-control: window {} uses {}",
        window.window_handle().window_id().as_u64(),
        path.display()
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{}.errors", path.display()));
    let done = PathBuf::from(format!("{}.done", path.display()));
    let _ = std::fs::write(&done, "0");
    window
        .spawn(cx, async move |cx: &mut AsyncWindowContext| {
            let mut batches = 0u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                // A closed window must not consume a command when its path is reused.
                if cx.update(|_, _| ()).is_err() {
                    return;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let _ = std::fs::remove_file(&path);
                for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                    // The window was closed (a code window by ⌘W): its NSWindow and NSView
                    // are gone, and nothing may be sent to them any more.
                    if cx.update(|_, _| ()).is_err() {
                        return;
                    }
                    if line == "windows" {
                        if let Ok(count) = cx.update(|_, cx| cx.windows().len()) {
                            let _ = std::fs::write(format!("{}.windows", path.display()), count.to_string());
                        }
                        continue;
                    }
                    // The window's own pixels, controls and all (a build with `window-capture`).
                    if line == "window-capture" {
                        #[cfg(feature = "window-capture")]
                        {
                            let shot = cx.update(|window, _| window.render_to_image());
                            let out = format!("{}.window.png", path.display());
                            match shot {
                                Ok(Ok(image)) => {
                                    if let Err(e) = image.save(&out) {
                                        refuse(&path, line, &format!("{e}"));
                                    }
                                }
                                Ok(Err(e)) => refuse(&path, line, &format!("{e}")),
                                Err(_) => return,
                            }
                        }
                        #[cfg(not(feature = "window-capture"))]
                        refuse(&path, line, "build the editor with --features window-capture");
                        continue;
                    }
                    if line == "viewport" {
                        let Ok(size) = cx.update(|window, _| window.viewport_size()) else { return };
                        let text = format!("{} {}", f32::from(size.width), f32::from(size.height));
                        let _ = std::fs::write(format!("{}.viewport", path.display()), text);
                        continue;
                    }
                    if line == "close-window" || line == "quit-app" {
                        // SAFETY: this app's window is still open; AppKit handles the
                        // request on its main thread, outside a GPUI App borrow.
                        unsafe {
                            if line == "close-window" {
                                let _: () = msg_send![target, performClose: std::ptr::null_mut::<AnyObject>()];
                            } else {
                                let app: Id = msg_send![class!(NSApplication), sharedApplication];
                                let _: () = msg_send![app, terminate: std::ptr::null_mut::<AnyObject>()];
                            }
                        }
                        continue;
                    }
                    if line == "library-work" {
                        let stats = [counted("thumbnails"), counted("component-stills")];
                        let _ = std::fs::write(format!("{}.work", path.display()), format!("{stats:?}"));
                        continue;
                    }
                    if let Some(count) = line.strip_prefix("measure-frames ") {
                        let count = count.parse::<usize>().unwrap_or(0).min(400);
                        let mut micros = Vec::with_capacity(count);
                        for _ in 0..count {
                            // The frame built here, timed: GPUI holds back the frames a window
                            // in the background asks the screen for, so a frame asked for
                            // that way may not be drawn at all.
                            let Ok(took) = cx.update(|window, cx| {
                                window.refresh();
                                let started = std::time::Instant::now();
                                window.draw(cx).clear(cx);
                                started.elapsed().as_micros()
                            }) else {
                                return;
                            };
                            micros.push(took);
                        }
                        let _ = cx.update(|window, _| window.refresh());
                        // SAFETY: the controlled window was checked above on the main thread.
                        unsafe { display_now(view) };
                        let _ = std::fs::write(format!("{}.timing", path.display()), format!("{micros:?}"));
                        continue;
                    }
                    if let Some(count) = line.strip_prefix("frames ") {
                        for _ in 0..count.trim().parse::<u32>().unwrap_or(0) {
                            let _ = cx.update(|window, _| window.refresh());
                            // SAFETY: main thread; the window is open.
                            unsafe { display_now(view) };
                            // Lets the editor's own tasks run between two frames.
                            cx.background_executor()
                                .timer(Duration::from_micros(200))
                                .await;
                        }
                        continue;
                    }
                    // A pinch, where the pointer is (`move` puts it there), through GPUI's
                    // own event, as the trackpad's comes.
                    if let ["magnify", amount] = line.split_whitespace().collect::<Vec<_>>()[..]
                        && let Ok(delta) = amount.parse::<f32>()
                    {
                        let _ = cx.update(|window, cx| {
                            let pinch = gpui::PinchEvent {
                                position: window.mouse_position(),
                                delta,
                                phase: gpui::TouchPhase::Moved,
                                ..Default::default()
                            };
                            window.dispatch_event(gpui::PlatformInput::Pinch(pinch), cx);
                            window.refresh();
                        });
                        // SAFETY: main thread; the window is open.
                        unsafe { display_now(view) };
                        continue;
                    }
                    // A two-finger double tap, where the pointer is.
                    let gesture = match line.split_whitespace().collect::<Vec<_>>()[..] {
                        ["smartmagnify"] => Some(crate::gestures::Gesture::SmartMagnify),
                        _ => None,
                    };
                    if let Some(gesture) = gesture {
                        crate::gestures::dispatch(gesture);
                        let _ = cx.update(|window, _| window.refresh());
                        // SAFETY: main thread; the window is open.
                        unsafe { display_now(view) };
                        continue;
                    }
                    // The view's own commands, run once; one that has to wait for the editor
                    // is tried again, a frame drawn in between.
                    let mut handled = Handled::NotMine;
                    for _ in 0..200 {
                        let Ok(h) = cx.update(|window, cx| handle(line, window, cx)) else { return };
                        handled = h;
                        if matches!(handled, Handled::NotMine) {
                            break;
                        }
                        let _ = cx.update(|window, _| window.refresh());
                        // SAFETY: main thread; the window is open.
                        unsafe { display_now(view) };
                        if !matches!(handled, Handled::NotYet(_)) {
                            break;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(50))
                            .await;
                    }
                    match handled {
                        Handled::NotMine => {}
                        Handled::Done => continue,
                        Handled::NotYet(why) | Handled::Refused(why) => {
                            refuse(&path, line, &why);
                            continue;
                        }
                    }
                    // Events are delivered while App is not borrowed (GPUI's own handler runs).
                    // A target that was just made (a menu that opens over a few frames) may
                    // not have been drawn yet: draw and look again for up to a second.
                    let Ok(win) = cx.update(|window, _| window.window_handle().window_id().as_u64()) else { return };
                    // What is asked about is as the window is now, not as it was last drawn.
                    if line.starts_with("bounds ") {
                        let _ = cx.update(|window, _| window.refresh());
                        // SAFETY: main thread; the window is open.
                        unsafe { display_now(view) };
                    }
                    let mut resolved = resolve(win, line);
                    for _ in 0..20 {
                        if resolved.is_ok() {
                            break;
                        }
                        let _ = cx.update(|window, _| window.refresh());
                        // SAFETY: main thread; the window is open.
                        unsafe { display_now(view) };
                        cx.background_executor()
                            .timer(Duration::from_millis(50))
                            .await;
                        resolved = resolve(win, line);
                    }
                    if let Some(name) = line.strip_prefix("bounds ") {
                        let text = find(win, name.trim())
                            .map(|[x, y, w, h]| format!("{x} {y} {w} {h}"))
                            .unwrap_or_default();
                        let _ = std::fs::write(format!("{}.bounds", path.display()), text);
                        continue;
                    }
                    if let Ok(wheel) = &resolved
                        && let ["wheel", x, y, lines] = wheel.split_whitespace().collect::<Vec<_>>()[..]
                    {
                        let (Ok(x), Ok(y), Ok(lines)) =
                            (x.parse::<f64>(), y.parse::<f64>(), lines.parse::<i32>())
                        else {
                            refuse(&path, line, "not numbers");
                            continue;
                        };
                        // SAFETY: main thread; the window is open.
                        unsafe { wheel_at(target, view, x, y, lines) };
                        let _ = cx.update(|window, _| window.refresh());
                        // SAFETY: main thread; the window is open.
                        unsafe { display_now(view) };
                        continue;
                    }
                    let events = match resolved.and_then(|line| parse(&line)) {
                        Ok(e) => e,
                        Err(e) => {
                            refuse(&path, line, &e);
                            continue;
                        }
                    };
                    for ev in events {
                        if cx.update(|_, _| ()).is_err() {
                            return;
                        }
                        // SAFETY: main thread (foreground task); the window is open (checked
                        // just above: an event before this one may have closed it).
                        unsafe { send(target, view, ev) };
                        cx.background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                    }
                    if cx.update(|window, _| window.refresh()).is_err() {
                        return;
                    }
                    // A window in the back may get no display-link frames (then nothing would
                    // be presented): draw one frame through the layer.
                    // SAFETY: main thread; the window is open.
                    unsafe { display_now(view) };
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                }
                batches += 1;
                let _ = std::fs::write(&done, batches.to_string());
            }
        })
        .detach();
}

/// How far down the window's title bar reaches. A window in the back keeps a click there for
/// itself (to bring itself forward or be dragged): those are given to its view directly.
const TITLE_BAR: f64 = 52.0;

enum Ev {
    Mouse {
        kind: usize,
        x: f64,
        y: f64,
        flags: usize,
        clicks: isize,
    },
    Key {
        down: bool,
        chars: String,
        code: u16,
        flags: usize,
    },
    /// Modifier keys changed (NSEventTypeFlagsChanged).
    Flags { flags: usize },
}

fn num(parts: &[&str], i: usize) -> Result<f64, String> {
    parts
        .get(i)
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| format!("value {i} is not a number"))
}

fn flags(parts: &[&str]) -> usize {
    parts.iter().fold(0, |f, p| {
        f | match *p {
            "cmd" => COMMAND,
            "shift" => SHIFT,
            "alt" => ALT,
            "ctrl" => CONTROL,
            _ => 0,
        }
    })
}

/// Mouse-dragged events in 12 steps (the left button held).
fn drag_steps(x1: f64, y1: f64, x2: f64, y2: f64, flags: usize) -> Vec<Ev> {
    (1..=12)
        .map(|i| {
            let k = i as f64 / 12.0;
            Ev::Mouse {
                kind: LEFT_DRAGGED,
                x: x1 + (x2 - x1) * k,
                y: y1 + (y2 - y1) * k,
                flags,
                clicks: 1,
            }
        })
        .collect()
}

fn click(x: f64, y: f64, flags: usize, count: isize) -> Vec<Ev> {
    let mut out = vec![Ev::Mouse {
        kind: MOVED,
        x,
        y,
        flags,
        clicks: 0,
    }];
    for n in 1..=count {
        for kind in [LEFT_DOWN, LEFT_UP] {
            out.push(Ev::Mouse {
                kind,
                x,
                y,
                flags,
                clicks: n,
            });
        }
    }
    out
}

fn parse(line: &str) -> Result<Vec<Ev>, String> {
    let p: Vec<&str> = line.split_whitespace().collect();
    Ok(match p.first().copied() {
        Some("click") => click(num(&p, 1)?, num(&p, 2)?, flags(&p[3..]), 1),
        Some("dblclick") => click(num(&p, 1)?, num(&p, 2)?, 0, 2),
        // Right click: GPUI on macOS treats ⌃-click as a right click (the NSEvent constructor always
        // sets the button number to left, so a real right-click event cannot be created).
        Some("rclick") => click(num(&p, 1)?, num(&p, 2)?, CONTROL, 1),
        // A single click with the given click count (the second half of a real double click).
        Some("clickn") => {
            let (x, y, n) = (num(&p, 1)?, num(&p, 2)?, num(&p, 3)? as isize);
            [LEFT_DOWN, LEFT_UP]
                .into_iter()
                .map(|kind| Ev::Mouse {
                    kind,
                    x,
                    y,
                    flags: 0,
                    clicks: n,
                })
                .collect()
        }
        Some("move") => vec![Ev::Mouse {
            kind: MOVED,
            x: num(&p, 1)?,
            y: num(&p, 2)?,
            flags: flags(&p[3..]),
            clicks: 0,
        }],
        // Modifier keys pressed (or, with none, released) without moving the mouse.
        Some("mods") => vec![Ev::Flags {
            flags: flags(&p[1..]),
        }],
        // `hold`: the button stays down (continue with `dragto`, finish with `up`).
        Some("drag") => {
            let (x1, y1, x2, y2) = (num(&p, 1)?, num(&p, 2)?, num(&p, 3)?, num(&p, 4)?);
            let flags = flags(&p[5..]);
            let mut out = click(x1, y1, 0, 0);
            out.push(Ev::Mouse {
                kind: LEFT_DOWN,
                x: x1,
                y: y1,
                flags,
                clicks: 1,
            });
            out.extend(drag_steps(x1, y1, x2, y2, flags));
            if !p.contains(&"hold") {
                out.push(Ev::Mouse {
                    kind: LEFT_UP,
                    x: x2,
                    y: y2,
                    flags,
                    clicks: 1,
                });
            }
            out
        }
        // While the button is held: drag on from X1 Y1 to X2 Y2.
        Some("dragto") => {
            let (x1, y1, x2, y2) = (num(&p, 1)?, num(&p, 2)?, num(&p, 3)?, num(&p, 4)?);
            drag_steps(x1, y1, x2, y2, flags(&p[5..]))
        }
        // No input: only draws a frame.
        Some("redraw") => Vec::new(),
        Some("up") => vec![Ev::Mouse {
            kind: LEFT_UP,
            x: num(&p, 1)?,
            y: num(&p, 2)?,
            flags: flags(&p[3..]),
            clicks: 1,
        }],
        // A drag split into steps.
        Some(cmd @ ("mdown" | "mdrag" | "mup")) => vec![Ev::Mouse {
            kind: match cmd {
                "mdown" => LEFT_DOWN,
                "mdrag" => LEFT_DRAGGED,
                _ => LEFT_UP,
            },
            x: num(&p, 1)?,
            y: num(&p, 2)?,
            flags: flags(p.get(3..).unwrap_or_default()),
            clicks: 1,
        }],
        Some(command @ ("key" | "keydown" | "keyup")) => {
            let spec = p.get(1).ok_or("missing key")?;
            let mut parts: Vec<&str> = spec.split('-').collect();
            let key = parts.pop().ok_or("missing key")?;
            let flags = flags(&parts);
            let (chars, code) = match key {
                "escape" => ("\u{1b}".to_string(), 53),
                "space" => (" ".to_string(), 49),
                "enter" => ("\r".to_string(), 36),
                "backspace" => ("\u{7f}".to_string(), 51),
                "tab" => ("\t".to_string(), 48),
                "left" => ("\u{f702}".to_string(), 123),
                "right" => ("\u{f703}".to_string(), 124),
                "down" => ("\u{f701}".to_string(), 125),
                "up" => ("\u{f700}".to_string(), 126),
                "home" => ("\u{f729}".to_string(), 115),
                "end" => ("\u{f72b}".to_string(), 119),
                k if k.chars().count() == 1 => (k.to_string(), key_code(k)),
                k => return Err(format!("unknown key {k}")),
            };
            [true, false]
                .into_iter()
                .filter(|down| command == "key" || *down == (command == "keydown"))
                .map(|down| Ev::Key {
                    down,
                    chars: chars.clone(),
                    code,
                    flags,
                })
                .collect()
        }
        Some("type") => {
            let text = line
                .trim_start()
                .strip_prefix("type")
                .unwrap_or("")
                .trim_start();
            text.chars()
                .flat_map(|c| {
                    let s = c.to_string();
                    let code = if c == ' ' { 49 } else { key_code(&s) };
                    [true, false].into_iter().map(move |down| Ev::Key {
                        down,
                        chars: s.clone(),
                        code,
                        flags: 0,
                    })
                })
                .collect()
        }
        _ => return Err("unknown command".into()),
    })
}

/// Key codes of letters and digits on an ANSI keyboard (macOS virtual key codes).
fn key_code(k: &str) -> u16 {
    const KEYS: &str = "asdfhgzxcv\u{0}bqweryt123465=97-80]ou[ip\u{0}lj'k;\\,/nm.";
    let c = k.chars().next().unwrap_or(' ').to_ascii_lowercase();
    KEYS.chars().position(|x| x == c).map_or(0, |i| i as u16)
}

/// Draws and presents a frame now: GPUI does that in its view's `displayLayer:` (also used
/// during live resizing), independent of the display link.
unsafe fn display_now(view: Id) {
    unsafe {
        let responds: Bool = msg_send![view, respondsToSelector: objc2::sel!(displayLayer:)];
        if !responds.as_bool() {
            return;
        }
        let layer: Id = msg_send![view, layer];
        let _: () = msg_send![view, displayLayer: layer];
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreateScrollWheelEvent(
        source: *const std::ffi::c_void,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        ...
    ) -> *mut std::ffi::c_void;
    fn CGEventSetLocation(event: *mut std::ffi::c_void, location: CGPoint);
    fn CFRelease(cf: *const std::ffi::c_void);
}

/// A notched mouse wheel at a point of the window. A scroll NSEvent can only be made from a
/// Core Graphics event, which has no window: its location in the window is then its place on
/// the screen, so the event is placed where the window's point would be if the window sat at
/// the screen's bottom left, and handed straight to GPUI's view.
unsafe fn wheel_at(window: Id, view: Id, x: f64, y: f64, lines: i32) {
    unsafe {
        let content: Id = msg_send![window, contentView];
        let frame: NSRect = msg_send![content, frame];
        let screens: Id = msg_send![class!(NSScreen), screens];
        let primary: Id = msg_send![screens, firstObject];
        if primary.is_null() {
            return;
        }
        let screen: NSRect = msg_send![primary, frame];
        // Core Graphics measures from the top of the main screen, AppKit from its bottom.
        let from_bottom = frame.size.height - y;
        let cg = CGEventCreateScrollWheelEvent(std::ptr::null(), 1, 1, lines);
        if cg.is_null() {
            return;
        }
        CGEventSetLocation(
            cg,
            CGPoint {
                x,
                y: screen.size.height - from_bottom,
            },
        );
        let event: Id = msg_send![class!(NSEvent), eventWithCGEvent: cg];
        if !event.is_null() {
            let _: () = msg_send![view, scrollWheel: event];
        }
        CFRelease(cg);
    }
}

unsafe fn send(window: Id, view: Id, ev: Ev) {
    unsafe {
        let number: isize = msg_send![window, windowNumber];
        let content: Id = msg_send![window, contentView];
        let frame: NSRect = msg_send![content, frame];
        let null = std::ptr::null_mut::<AnyObject>();
        // GPUI takes pointer moves from a tracking area and has the window drop them
        // (`acceptsMouseMovedEvents` off), so a move goes to the view itself.
        let to_view = matches!(ev, Ev::Mouse { y, kind, .. }
            if kind == MOVED || (y < TITLE_BAR && matches!(kind, LEFT_DOWN | LEFT_UP)));
        let kind_of = match ev {
            Ev::Mouse { kind, .. } => kind,
            _ => 0,
        };
        let event: Id = match ev {
            Ev::Mouse {
                kind,
                x,
                y,
                flags,
                clicks,
            } => {
                // NSEvent location is relative to the window's bottom left.
                let loc = NSPoint::new(x, frame.size.height - y);
                msg_send![class!(NSEvent), mouseEventWithType: kind, location: loc,
                    modifierFlags: flags, timestamp: 0.0f64, windowNumber: number,
                    context: null, eventNumber: 0isize, clickCount: clicks, pressure: 1.0f32]
            }
            Ev::Key {
                down,
                chars,
                code,
                flags,
            } => {
                let s = NSString::from_str(&chars);
                msg_send![class!(NSEvent), keyEventWithType: if down { KEY_DOWN } else { KEY_UP },
                    location: NSPoint::new(0.0, 0.0), modifierFlags: flags, timestamp: 0.0f64,
                    windowNumber: number, context: null, characters: &*s,
                    charactersIgnoringModifiers: &*s, isARepeat: Bool::NO, keyCode: code]
            }
            Ev::Flags { flags } => {
                let s = NSString::from_str("");
                // Key code of a modifier that is down (⌘ 55, ⌥ 58, ⇧ 56, ⌃ 59).
                let code: u16 = [(COMMAND, 55), (ALT, 58), (SHIFT, 56), (CONTROL, 59)]
                    .into_iter()
                    .find(|(f, _)| flags & f != 0)
                    .map_or(58, |(_, c)| c);
                msg_send![class!(NSEvent), keyEventWithType: FLAGS_CHANGED,
                    location: NSPoint::new(0.0, 0.0), modifierFlags: flags, timestamp: 0.0f64,
                    windowNumber: number, context: null, characters: &*s,
                    charactersIgnoringModifiers: &*s, isARepeat: Bool::NO, keyCode: code]
            }
        };
        if event.is_null() {
            return;
        }
        if to_view {
            match kind_of {
                LEFT_DOWN => {
                    let _: () = msg_send![view, mouseDown: event];
                }
                LEFT_UP => {
                    let _: () = msg_send![view, mouseUp: event];
                }
                _ => {
                    let _: () = msg_send![view, mouseMoved: event];
                }
            }
        } else {
            let _: () = msg_send![window, sendEvent: event];
        }
    }
}
