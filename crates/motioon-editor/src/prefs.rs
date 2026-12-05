//! The app's preferences on this machine, in its support folder
//! (`motioon_model::bundle::app_support_dir`):
//!
//! - `ui.json`: panel sizes, which panels and canvas aids are on, the custom format sizes,
//!   hover scrubbing, whether the tips were seen ([`Key`]s below);
//! - `agent.json`: the agent, model and effort conversations start with, in the start
//!   window's bar and the editor's assistant alike ([`AgentChoice`]);
//! - `start-window.json`: where the start window was last ([`start_window`]).
//!
//! Every change reads the file, changes its own keys and writes it whole (atomically), so a
//! window never writes back another window's old values. A write that fails is said on stderr,
//! once a run. A file that is there but cannot be read is read as no preferences, and is not
//! written over: the next change moves it aside (`ui.unreadable.json`), says so on stderr, and
//! starts a new one. The same JSON-object files keep each project's editor state
//! (`editor_state`, in the bundle).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use motioon_agent::AgentKind;

use crate::editor_state::SavedWindow;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

/// A preference in `ui.json` holding a `T`, and what it is before one is saved.
pub(crate) struct Key<T> {
    name: &'static str,
    /// Neither read nor written by an editor driven by tests (`debug_control::enabled`).
    machine_only: bool,
    default: fn() -> T,
}

impl<T> Clone for Key<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Key<T> {}

impl<T> Key<T> {
    const fn new(name: &'static str, default: fn() -> T) -> Self {
        Key {
            name,
            machine_only: false,
            default,
        }
    }

    /// A choice a driven editor neither takes from the machine nor leaves on it.
    const fn machine_only(name: &'static str, default: fn() -> T) -> Self {
        Key {
            name,
            machine_only: true,
            default,
        }
    }

    fn skipped(self) -> bool {
        self.machine_only && crate::debug_control::enabled()
    }
}

use crate::editor::PaneSizes;
pub(crate) const LEFT_PANEL: Key<f32> = Key::new("left_panel", || PaneSizes::DEFAULT.left);
pub(crate) const RIGHT_PANEL: Key<f32> = Key::new("right_panel", || PaneSizes::DEFAULT.right);
pub(crate) const TIMELINE: Key<f32> = Key::new("timeline", || PaneSizes::DEFAULT.timeline);
pub(crate) const LEFT_OPEN: Key<bool> = Key::new("left_open", || false);
/// The safe area drawn over the picture: on until turned off.
pub(crate) const SHOW_SAFE: Key<bool> = Key::new("show_safe", || true);
/// Platform UI on the canvas ("Platform UI" mode).
/// The frame-cost badge in the toolbar (View ▸ Frame Cost): off until turned on, a readout
/// for whoever works on the editor's speed. `MOTIOON_DEBUG_FRAMETIME` shows it too.
pub(crate) const SHOW_FRAME_COST: Key<bool> = Key::new("show_frame_cost", || false);
pub(crate) const REEL_UI: Key<bool> = Key::new("reel_ui", || false);
pub(crate) const TIPS_DONE: Key<bool> = Key::new("tips_done", || false);
/// The last choice of hover scrubbing made anywhere, otherwise on. A driven editor starts
/// with it off: a pointer that strays over its window must not change the time.
pub(crate) const SCRUBBING: Key<bool> =
    Key::machine_only("scrubbing", || !crate::debug_control::enabled());
/// Custom format sizes added on this machine (`[[w, h], …]`, most recent first).
const CUSTOM_SIZES: Key<Vec<(u32, u32)>> = Key::new("custom_sizes", Vec::new);

fn ui_file() -> Option<PathBuf> {
    motioon_model::bundle::app_support_dir().map(|dir| dir.join("ui.json"))
}

/// The preference's value: the one saved (if it can be read as a `T`), else the key's default.
pub(crate) fn get<T: DeserializeOwned>(key: Key<T>) -> T {
    let saved = || {
        let value = read_object(&ui_file()?).remove(key.name)?;
        serde_json::from_value(value).ok()
    };
    match key.skipped() {
        true => None,
        false => saved(),
    }
    .unwrap_or_else(key.default)
}

/// Saves the preference (the file's other keys are kept).
pub(crate) fn set<T: Serialize>(key: Key<T>, value: &T) {
    if key.skipped() {
        return;
    }
    let (Some(file), Ok(value)) = (ui_file(), serde_json::to_value(value)) else {
        return;
    };
    change_object(&file, |o| {
        o.insert(key.name.into(), value);
    });
}

/// The custom format sizes added on this machine, most recent first.
pub(crate) fn custom_sizes() -> Vec<(u32, u32)> {
    get(CUSTOM_SIZES)
}

/// Puts `size` first among the custom sizes (once each), for the format menu of every
/// project. A size a preset has is not one of them.
pub(crate) fn remember_custom_size(size: (u32, u32)) {
    if motioon_model::FORMAT_PRESETS
        .iter()
        .any(|p| (p.width, p.height) == size)
    {
        return;
    }
    let mut sizes = custom_sizes();
    sizes.retain(|s| *s != size);
    sizes.insert(0, size);
    set(CUSTOM_SIZES, &sizes);
}

pub(crate) fn forget_custom_size(size: (u32, u32)) {
    let mut sizes = custom_sizes();
    sizes.retain(|s| *s != size);
    set(CUSTOM_SIZES, &sizes);
}

/// The agent, model and effort new conversations start with (`agent.json`), and what each
/// agent offered the last time, for its menus before it is connected.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AgentChoice {
    #[serde(default)]
    pub agent: Option<String>,
    /// The model of `agent`, by the agent's value.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    /// What each agent offered the last time: models and efforts as (value, name).
    #[serde(default)]
    pub models: std::collections::BTreeMap<String, Vec<(String, String)>>,
    #[serde(default)]
    pub efforts: std::collections::BTreeMap<String, (String, Vec<(String, String)>)>,
}

impl AgentChoice {
    pub fn kind(&self) -> AgentKind {
        self.agent
            .as_deref()
            .and_then(|id| id.parse().ok())
            .unwrap_or(AgentKind::Claude)
    }
}

fn agent_file() -> Option<PathBuf> {
    motioon_model::bundle::app_support_dir().map(|dir| dir.join("agent.json"))
}

/// The agent choice as it is saved.
pub fn agent() -> AgentChoice {
    agent_file()
        .and_then(|f| serde_json::from_value(Value::Object(read_object(&f))).ok())
        .unwrap_or_default()
}

/// Changes the agent choice and saves it (unchanged, nothing is written); the choice now.
pub fn update_agent(change: impl FnOnce(&mut AgentChoice)) -> AgentChoice {
    let before = agent();
    let mut choice = before.clone();
    change(&mut choice);
    if choice != before
        && let (Some(file), Ok(Value::Object(new))) = (agent_file(), serde_json::to_value(&choice))
    {
        // Keys of another version of the app are kept.
        change_object(&file, |o| o.extend(new));
    }
    choice
}

/// Conversations start with `kind` from now on; another agent starts at its own model and
/// effort.
pub fn choose_agent(kind: AgentKind) -> AgentChoice {
    update_agent(|c| {
        if c.kind() != kind {
            c.agent = Some(kind.id().into());
            c.model = None;
            c.effort = None;
        }
    })
}

/// `kind`'s conversations start with `model` (and `kind` is the agent chosen).
pub fn choose_model(kind: AgentKind, model: &str) {
    update_agent(|c| {
        if c.kind() != kind {
            c.agent = Some(kind.id().into());
            c.effort = None;
        }
        c.model = Some(model.to_string());
    });
}

/// The model `kind`'s conversations start with: the one chosen for it, else the one an older
/// version of the editor's assistant kept for it (`model.<agent name>` in `ui.json`).
pub fn model_for(kind: AgentKind) -> Option<String> {
    let choice = agent();
    if choice.kind() == kind && choice.model.is_some() {
        return choice.model;
    }
    let mut ui = read_object(&ui_file()?);
    match ui.remove(&format!("model.{}", kind.label()))? {
        Value::String(model) => Some(model),
        _ => None,
    }
}

fn start_window_file() -> Option<PathBuf> {
    motioon_model::bundle::app_support_dir().map(|dir| dir.join("start-window.json"))
}

/// Where the start window was last, if it was saved.
pub(crate) fn start_window() -> Option<SavedWindow> {
    SavedWindow::from_json(&Value::Object(read_object(&start_window_file()?)))
}

pub(crate) fn save_start_window(place: SavedWindow) {
    if let Some(file) = start_window_file() {
        write_json(&file, &place.to_json());
    }
}

/// Files read before, with the stamp (time and length) they had: a preference read while a
/// view draws costs a look at the file, not reading it again.
type Stamped = (
    Option<(SystemTime, u64)>,
    Result<Map<String, Value>, String>,
);
static READ: Mutex<Option<HashMap<PathBuf, Stamped>>> = Mutex::new(None);

fn stamp(file: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(file).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// A JSON object file: empty when it is missing, an error when it is there but cannot be read
/// or is not a JSON object.
fn read_file(file: &Path) -> Result<Map<String, Value>, String> {
    let stamp = stamp(file);
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    let read = read.get_or_insert_with(HashMap::new);
    if let Some((seen, object)) = read.get(file)
        && *seen == stamp
        && stamp.is_some()
    {
        return object.clone();
    }
    let object = match std::fs::read_to_string(file) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map_err(|e| e.to_string())
            .and_then(|v| match v {
                Value::Object(object) => Ok(object),
                _ => Err("not a JSON object".into()),
            }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e.to_string()),
    };
    read.insert(file.to_path_buf(), (stamp, object.clone()));
    object
}

/// A JSON object file, as preferences are read: empty when it is missing or cannot be read
/// (each preference is then its default).
pub(crate) fn read_object(file: &Path) -> Map<String, Value> {
    read_file(file).unwrap_or_default()
}

/// Reads a JSON object file, changes it and writes it back. A file that cannot be read is not
/// written over: it is moved aside first, and when it cannot be moved nothing is written.
pub(crate) fn change_object(file: &Path, change: impl FnOnce(&mut Map<String, Value>)) {
    let mut object = match read_file(file) {
        Ok(object) => object,
        Err(e) => match motioon_model::bundle::set_aside(file) {
            Ok(aside) => {
                eprintln!(
                    "motioon: {} could not be read ({e}); it is kept as {} and a new one starts",
                    file.display(),
                    aside.display()
                );
                Map::new()
            }
            Err(moved) => {
                say_not_saved(&format!(
                    "{} could not be read ({e}) nor moved aside ({moved})",
                    file.display()
                ));
                return;
            }
        },
    };
    change(&mut object);
    write_json(file, &Value::Object(object));
}

/// Says once a run that preferences were not saved, and why.
fn say_not_saved(why: &str) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        eprintln!("motioon: preferences not saved: {why}");
    }
}

/// Writes `value` to `file` (and the folder it is in); a failure is said once a run.
pub(crate) fn write_json(file: &Path, value: &Value) {
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| motioon_model::bundle::write_atomic(file, &text));
    if let Some(read) = READ.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        read.remove(file);
    }
    if let Err(e) = written {
        say_not_saved(&format!("could not write {}: {e}", file.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_keeps_the_other_keys_and_a_change_made_by_another_writer_is_read() {
        let dir = std::env::temp_dir().join(format!("motioon-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("ui.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&file, r#"{"left_open": true, "custom_sizes": [[1, 2]]}"#).unwrap();
        assert_eq!(read_object(&file)["left_open"], true);
        change_object(&file, |o| {
            o.insert("reel_ui".into(), true.into());
        });
        let object = read_object(&file);
        assert_eq!(object["left_open"], true);
        assert_eq!(object["reel_ui"], true);
        // Another window (or a test) writes the file: what it wrote is read, not what was.
        std::fs::write(&file, r#"{"left_open": false}"#).unwrap();
        assert_eq!(read_object(&file)["left_open"], false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_change_to_a_file_that_cannot_be_read_keeps_that_file_aside_instead_of_writing_over_it() {
        let dir = std::env::temp_dir().join(format!("motioon-prefs-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ui.json");
        // Half written by hand: every key in it is still the person's.
        let broken = r#"{"left_open": true, "custom_sizes": [[1, 2]"#;
        std::fs::write(&file, broken).unwrap();
        // Read first (as a view drawing would), then changed.
        assert!(read_object(&file).is_empty());
        change_object(&file, |o| {
            o.insert("reel_ui".into(), true.into());
        });
        assert_eq!(
            std::fs::read_to_string(dir.join("ui.unreadable.json")).unwrap(),
            broken
        );
        let object = read_object(&file);
        assert_eq!(object["reel_ui"], true);
        assert_eq!(object.len(), 1);
        // A second broken file gets a name of its own beside the first.
        std::fs::write(&file, "[]").unwrap();
        change_object(&file, |_| {});
        assert!(dir.join("ui.unreadable-2.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_agent_choice_is_one_record_and_the_older_model_preference_is_read_until_one_is_chosen() {
        let _lock = crate::start_window_tests::serial();
        let home = std::env::temp_dir().join(format!("motioon-prefs-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let support = home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME);
        std::fs::create_dir_all(&support).unwrap();
        // The editor's assistant kept a model per agent name in ui.json; agent.json has keys
        // of its own (another version).
        std::fs::write(support.join("ui.json"), r#"{"model.Claude": "opus"}"#).unwrap();
        std::fs::write(support.join("agent.json"), r#"{"later": 1}"#).unwrap();
        // SAFETY: the lock keeps every other test that reads HOME waiting.
        unsafe { std::env::set_var("HOME", &home) };
        assert_eq!(agent().kind(), AgentKind::Claude);
        assert_eq!(model_for(AgentKind::Claude).as_deref(), Some("opus"));
        assert_eq!(model_for(AgentKind::Codex), None);

        choose_model(AgentKind::Codex, "gpt-5");
        let choice = agent();
        assert_eq!(choice.kind(), AgentKind::Codex);
        assert_eq!(model_for(AgentKind::Codex).as_deref(), Some("gpt-5"));
        let kept = std::fs::read_to_string(support.join("agent.json")).unwrap();
        assert!(kept.contains("\"later\""), "{kept}");

        // Another agent starts at its own model.
        choose_agent(AgentKind::Claude);
        assert_eq!(agent().model, None);
        assert_eq!(model_for(AgentKind::Claude).as_deref(), Some("opus"));
        let _ = std::fs::remove_dir_all(&home);
    }
}
