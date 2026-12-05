//! The motioon editor.
//!
//! Usage: `motioon-editor [project path]` (without one: the start screen)
//!
//! - Canvas: select, move, scale with corner handles
//! - Inspector: edit numeric fields by dragging (keyframes on animated values)
//! - Timeline: playhead, layer bars, keyframes
//! - Embedded MCP server: AI agents share the same document and undo history

mod accessibility;
mod agent_bar;
mod agent_bar_view;
mod anchor_ui;
mod assistant;
mod assistant_extras;
mod background_ui;
mod binding_ui;
mod brand_check_ui;
mod calc;
mod canvas_guides;
mod canvas_view;
mod captions_ui;
mod chat_images;
mod chat_view;
mod code_highlight;
mod code_window;
mod color_picker;
mod command_palette;
mod commands;
mod component_preview;
mod context_menu;
mod debug_control;
mod dialog;
mod easing_ui;
mod editor;
mod editor_state;
mod elements_ui;
mod export_ui;
mod focus;
mod focus_ui;
mod font_ui;
mod frame_worker;
mod gallery;
mod gestures;
mod history_ui;
mod home;
mod home_assistant;
mod home_data;
mod home_delete;
mod home_design;
mod home_integrations;
mod home_library;
mod home_logo;
mod home_media;
mod home_screens;
mod home_shell;
mod home_ui;
mod icons;
mod keys;
mod kit_field;
mod kit_slider;
mod kit_theme;
mod layer_filter;
mod layer_menu;
mod layout_ui;
mod markdown;
mod marker_ui;
mod mask_ui;
mod media_ui;
mod menus;
mod path_edit;
mod player;
mod pointer;
mod popover;
mod precomp_ui;
mod prefs;
mod presentation;
mod project_screen;
mod project_ui;
mod reel_ui;
mod result_view;
mod root;
mod running;
mod scene_stills;
mod sfx_ui;
mod shape_ui;
mod shortcuts;
mod shutdown;
mod smooth_scroll;
#[cfg(test)]
mod start_window_scenarios;
#[cfg(test)]
mod start_window_tests;
mod storyboard_ui;
mod system;
mod text_select;
mod theme;
mod thumbs;
mod timeline_nav;
mod tips_ui;
mod toast_ui;
mod transition_ui;
mod ui;
mod width_tool;
mod windows;

use std::path::PathBuf;

use gpui::{App, prelude::*};

use editor::Editor;

/// Minimum window: with the left panel open, fits icon strip + left panel + canvas + right panel
/// and toolbar + canvas + playback bar + timeline.
const MIN_WINDOW: (f32, f32) = (960., 620.);

/// Where an editor opens on its project: at a format and a moment (`--format 9x16 --at 4.5`
/// on the command line). Nothing given: where the project was left.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct EditorAt {
    pub format: Option<String>,
    pub at: Option<f64>,
}

impl EditorAt {
    /// As the command line says it.
    pub fn args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(f) = &self.format {
            args.extend(["--format".to_string(), f.clone()]);
        }
        if let Some(t) = self.at {
            args.extend(["--at".to_string(), format!("{t:.3}")]);
        }
        args
    }
}

/// What the editor was started with.
struct Launch {
    path: Option<PathBuf>,
    at: EditorAt,
    /// `--show <project>`: the start screen, on that project's screen.
    show: Option<PathBuf>,
    /// `--gallery`: the component gallery (`gallery.rs`) instead of a project.
    gallery: bool,
}

impl Launch {
    fn from_args() -> Launch {
        let mut launch = Launch {
            path: None,
            at: EditorAt::default(),
            show: None,
            gallery: false,
        };
        let mut args = std::env::args_os().skip(1);
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--format") => {
                    launch.at.format = args.next().and_then(|v| v.into_string().ok())
                }
                Some("--at") => {
                    launch.at.at = args
                        .next()
                        .and_then(|v| v.to_str().and_then(|v| v.parse().ok()))
                }
                Some("--show") => launch.show = args.next().map(PathBuf::from),
                Some("--gallery") => launch.gallery = true,
                _ => launch.path = Some(PathBuf::from(arg)),
            }
        }
        launch
    }
}

/// The start screen's window (see [`home`]), on a project's screen when `show` is given.
/// It opens where it was last, as the editor's window does.
pub(crate) fn open_home(cx: &mut App, show: Option<PathBuf>) {
    let kind = windows::Kind {
        title: "motioon".into(),
        size: (1080., 720.),
        min: Some((760., 520.)),
        place: windows::Place::Remembered(prefs::start_window()),
        traffic_lights: (18., 18.),
        control: windows::Control::Given,
    };
    let opened = windows::open(cx, kind, move |window, cx| {
        let view = cx.new(|cx| home::Home::new(window, cx));
        window.on_window_should_close(cx, |window, cx| {
            shutdown::close(window, cx);
            false
        });
        // Its size and place are kept for the next start, as they change.
        view.update(cx, |_, cx| {
            cx.observe_window_bounds(window, |_, window, _| {
                prefs::save_start_window(editor_state::SavedWindow::of(window))
            })
            .detach();
        });
        if let Some(project) = show.filter(|p| p.exists()) {
            view.update(cx, |home, cx| home.show_project(&project, window, cx));
        }
        window.focus(&gpui::Focusable::focus_handle(view.read(cx), cx), cx);
        view
    });
    if let Err(e) = opened {
        eprintln!("motioon: could not open the start screen: {e}");
    }
}

/// `MOTIOON_DEBUG_IMAGES=1`: the renderer's image atlas (its size, uploads, evictions) on
/// stderr, for a picture that does not show on the canvas.
struct AtlasLog;

impl log::Log for AtlasLog {
    fn enabled(&self, meta: &log::Metadata) -> bool {
        meta.target().starts_with("vello")
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) && record.args().to_string().starts_with("image atlas") {
            eprintln!("{} {}", record.target(), record.args());
        }
    }
    fn flush(&self) {}
}

fn main() {
    let debug = debug_control::DebugLaunch::read();
    if motioon_model::debug::Debug::Images.on() {
        static LOG: AtlasLog = AtlasLog;
        if log::set_logger(&LOG).is_ok() {
            log::set_max_level(log::LevelFilter::Debug);
        }
    }
    if let Some(trash) = &debug.trash {
        motioon_media::set_trash_folder(Some(trash.clone()));
    }
    // For the speech-recognition permission (unbundled run): see motioon_media::become_responsible_process.
    motioon_media::become_responsible_process();
    // `motioon-editor [<project>] [--format <id>] [--at <seconds>]`. Without a project: the
    // start screen (workspaces and their projects). The start screen opens a made video here
    // at the format and the moment the person was watching.
    let launch = Launch::from_args();
    let path = launch.path.clone();
    let show = launch.show.clone();
    let gallery = launch.gallery;
    // The system's fonts, found while the window opens: every picture the app draws (the
    // canvas, a component's still, its player) waits for them the first time.
    std::thread::spawn(motioon_engine::compositor::find_system_fonts);

    // Accessibility is GPUI's (AccessKit): the editor's controls publish their nodes in it.
    gpui_kit::application()
        .with_assets(icons::Assets)
        .run(move |cx: &mut App| {
            // gpui-kit's theme, components and their keys, before any window.
            gpui_kit::init(cx);
            bind_keys(cx);
            cx.set_menus(menus::menus());
            system::force_appearance_from_env();
            // Which brand families this Mac can draw, for every window that shows a brand.
            home_data::know_families(cx.text_system().all_font_names());

            if gallery {
                gallery::open(cx);
                return;
            }
            let Some(path) = path.clone() else {
                open_home(cx, show.clone());
                return;
            };
            open_editor(cx, path, launch.at.clone());
        });
}

/// The app's keys and its menu actions: the editor's commands (`commands.rs`), the text
/// fields', the focus model's and the code window's. The headless start window tests bind
/// the same. Later bindings win among those of the same key context depth, so the commands
/// that work anywhere come last.
pub(crate) fn bind_keys(cx: &mut App) {
    use commands::Keys;
    cx.bind_keys(commands::key_bindings(|k| k != Keys::Anywhere));
    cx.bind_keys(editor::field_key_bindings());
    cx.bind_keys(focus::key_bindings());
    focus::init(cx);
    cx.bind_keys(code_window::key_bindings());
    cx.bind_keys(commands::key_bindings(|k| k == Keys::Anywhere));
    menus::register(cx);
}

/// A project's editor window, in this process: started on `path` at the format and the
/// moment given. The start window, when it is open, stays (and what it is making goes on).
pub(crate) fn open_editor(cx: &mut App, path: PathBuf, at: EditorAt) {
    // A project has one session and undo history, even when it is opened again from Home.
    let canonical = crate::running::canonical;
    let wanted = canonical(&path);
    let existing = root::all::<Editor>(cx).into_iter().find(|w| {
        w.read(cx).is_ok_and(|editor| {
            editor
                .session
                .lock()
                .is_ok_and(|session| canonical(session.path()) == wanted)
        })
    });
    if let Some(existing) = existing {
        let _ = existing.update(cx, |editor, window, cx| {
            // Result navigation names a moment in the main video. A plain reopen keeps
            // the person's nested composition and focus, like switching windows does.
            editor.go_to(&at);
            windows::activate(window);
            cx.notify();
        });
        return;
    }
    // Closing this project's window goes back to the start screen, on the project.
    shutdown::editor_opened(motioon_model::productions::project_of(&path));
    let shown = path.clone();
    let kind = windows::Kind {
        title: "motioon".into(),
        size: (1280., 900.),
        min: Some(MIN_WINDOW),
        place: windows::Place::Remembered(editor_state::window(&path)),
        // Inside the toolbar, vertically centered in its 48 px height.
        traffic_lights: (18., 18.),
        control: windows::Control::Editor,
    };
    let opened = windows::open(cx, kind, move |window, cx| {
        let view = cx.new(|cx| Editor::new(path, window, cx));
        window.on_window_should_close(cx, |window, cx| {
            shutdown::close(window, cx);
            false
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view.update(cx, |_, cx| {
            cx.observe_window_activation(window, |editor, window, cx| {
                if !window.is_window_active() && editor.clean_preview {
                    editor.clean_preview = false;
                    cx.notify();
                }
            })
            .detach();
        });
        // Pinch and two-finger double tap: GPUI has no events for them.
        {
            let (editor, mut app) = (view.downgrade(), cx.to_async());
            gestures::install(window, move |gesture| {
                let _ = editor.update(&mut app, |editor, cx| {
                    if editor.gesture(gesture) {
                        cx.notify();
                    }
                });
            });
        }
        // Where the person was looking when they opened it from the start screen.
        view.update(cx, |editor, _| editor.go_to(&at));
        // A test sets the editor up through its control file (`editor/debug.rs`).
        let editor = view.downgrade();
        debug_control::on_command(window, move |line, window, cx| {
            editor
                .update(cx, |editor, cx| editor.debug_command(line, window, cx))
                .unwrap_or(debug_control::Handled::NotMine)
        });
        view
    });
    if let Err(e) = opened {
        eprintln!("motioon: could not open {}: {e}", shown.display());
        return;
    }
    if !windows::background() {
        cx.activate(true);
    }
}
