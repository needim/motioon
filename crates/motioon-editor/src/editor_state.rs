//! Per-project editor state: `.cache/editor.json` in the project bundle (personal, not
//! committed to git, does not touch the document or the undo history).
//!
//! Stored: window size and position, panel sizes, whether the left panel is open, aspect
//! ratio locks, the selection, the precomps that are open, the canvas view (zoom and offset), snapping and
//! scrubbing. Without a record, global preferences (`prefs`) or defaults are used. Read and
//! written as the preferences are (`prefs::read_object`, `prefs::change_object`).

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

/// State file path from the project file or bundle path.
pub fn file_for(project: &Path) -> Option<PathBuf> {
    let bundle = motioon_model::bundle_dir(project);
    Some(
        bundle
            .join(motioon_model::bundle::CACHE_DIR)
            .join("editor.json"),
    )
}

pub fn read(project: &Path) -> Map<String, Value> {
    file_for(project).map_or_else(Map::new, |f| crate::prefs::read_object(&f))
}

/// Writes one key (the others are kept).
pub fn write(project: &Path, key: &str, value: Value) {
    if let Some(file) = file_for(project) {
        crate::prefs::change_object(&file, |state| {
            state.insert(key.into(), value);
        });
    }
}

/// What the editor last wrote to the project's editor state, so it writes again only what
/// changed: the window (and a changed window not written yet, which waits a moment), the
/// selection, and the open precomps (their layers).
#[derive(Default)]
pub struct Written {
    pub window: Option<SavedWindow>,
    pub pending_window: Option<(SavedWindow, std::time::Instant)>,
    pub selection: Option<motioon_model::LayerId>,
    pub comp_path: Vec<motioon_model::LayerId>,
}

/// Saved window: (x, y, width, height, fullscreen).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SavedWindow {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub maximized: bool,
}

pub fn window(project: &Path) -> Option<SavedWindow> {
    SavedWindow::from_json(read(project).get("window")?)
}

impl SavedWindow {
    /// Where `window` is now, as it is saved.
    pub fn of(window: &gpui::Window) -> SavedWindow {
        let (b, maximized) = match window.window_bounds() {
            gpui::WindowBounds::Windowed(b) => (b, false),
            gpui::WindowBounds::Maximized(b) | gpui::WindowBounds::Fullscreen(b) => (b, true),
        };
        SavedWindow {
            x: f32::from(b.origin.x).round(),
            y: f32::from(b.origin.y).round(),
            w: f32::from(b.size.width).round(),
            h: f32::from(b.size.height).round(),
            maximized,
        }
    }

    pub(crate) fn from_json(w: &Value) -> Option<SavedWindow> {
        let f = |k: &str| w.get(k).and_then(Value::as_f64).map(|v| v as f32);
        Some(SavedWindow {
            x: f("x")?,
            y: f("y")?,
            w: f("w")?,
            h: f("h")?,
            maximized: w.get("maximized").and_then(Value::as_bool).unwrap_or(false),
        })
    }

    pub(crate) fn to_json(self) -> Value {
        json!({ "x": self.x, "y": self.y, "w": self.w, "h": self.h, "maximized": self.maximized })
    }
}

pub fn save_window(project: &Path, s: SavedWindow) {
    write(project, "window", s.to_json());
}
