//! What the start window shows about a project, read from its files: where it is (writing,
//! building, waiting on the person, ready) and how far each scene of its storyboard is built.
//! A scene's lines and the brief's facts are read by `motioon_model::storyboard`.
//! Nothing here is stored: the storyboard, the scenes on the timeline and the production
//! records are the truth.

use std::path::{Path, PathBuf};

use gpui::Rgba;
use motioon_model::productions::{self, Phase, Record};
use motioon_model::{ProjectSummary, storyboard};
use motioon_production::Production;

use crate::theme;

/// Where a project is: what its badge says and its colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Storyboard,
    Building,
    NeedsYou,
    Ready,
    Failed,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Storyboard => "Storyboard",
            State::Building => "Building",
            State::NeedsYou => "Needs you",
            State::Ready => "Ready",
            State::Failed => "Stopped",
        }
    }
}

/// One scene in a strip of scenes: its name, how long, and how far it is.
#[derive(Clone, Debug)]
pub struct StripScene {
    pub name: String,
    pub secs: f64,
    pub look: Built,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Built {
    /// Written in the storyboard, not built yet.
    Written,
    Building,
    Done,
}

/// Seconds written as the editor writes them everywhere else, the unit next to the number:
/// "15 s" → "15s", "1.5 s" → "1.5s", "300 ms" → "300ms". Agents and people write the brief
/// both ways; a word after the number ("3 scenes") stays as it is.
pub fn tight_seconds(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == ' ' && i > 0 && chars[i - 1].is_ascii_digit() {
            let unit: String = chars[i + 1..]
                .iter()
                .take_while(|c| c.is_alphabetic())
                .collect();
            if unit == "s" || unit == "ms" {
                continue;
            }
        }
        out.push(c);
    }
    out
}

/// The scenes placed on the main composition of the project document at `bundle`.
fn placed_scenes(bundle: &Path) -> Vec<String> {
    ProjectSummary::read(bundle)
        .map(|s| s.placed_scenes)
        .unwrap_or_default()
}

/// What a video cut off before it was made says (the app closed while it was being made).
pub const INTERRUPTED: &str = "Stopped before it was done: the app was closed while it was being made. Make a new version from the storyboard.";

/// A project as the start window shows it.
#[derive(Clone, Debug)]
pub struct ProjectInfo {
    pub path: PathBuf,
    pub name: String,
    pub storyboard: String,
    pub formats: Vec<(String, u32, u32)>,
    pub state: State,
    pub scenes: Vec<StripScene>,
    /// The newest production on disk, and its folder.
    pub latest: Option<(PathBuf, Record)>,
    /// One line about it: what the agent is doing, what it asks, what is ready.
    pub note: String,
    /// While a video is made: how many scenes it is made of.
    in_build: Option<usize>,
}

impl ProjectInfo {
    /// How many scenes the video being made has (`None` when none is being made).
    pub fn building_total(&self) -> Option<usize> {
        self.in_build.filter(|n| *n > 0)
    }

    pub fn read(path: &Path, running: Option<&Production>) -> ProjectInfo {
        // What does not read is said on the card, not shown as an empty project.
        let summary = ProjectSummary::read(path);
        let mut unreadable = summary.as_ref().err().map(|e| e.to_string());
        let summary = summary.unwrap_or_default();
        let name = Some(summary.name)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| {
                path.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        let formats = summary.formats;
        let story = storyboard::read(&motioon_model::bundle::project_file(path))
            .inspect_err(|e| {
                unreadable.get_or_insert_with(|| format!("the storyboard could not be read: {e}"));
            })
            .unwrap_or_default();
        let written = storyboard::scenes(&story);
        let versions = productions::list(path);
        let latest = versions.first().cloned();
        // The video made last: a try after it that made none does not take it away.
        let made = versions
            .iter()
            .find(|(_, r)| r.phase == Phase::Done)
            .cloned();
        let live = running
            .filter(|p| !p.finished())
            .map(|p| (p.dir.clone(), p.record()));
        let questions = running.map(|p| p.questions()).unwrap_or_default();
        let state = match (&live, &latest) {
            (Some(_), _) if !questions.is_empty() => State::NeedsYou,
            (Some(_), _) => State::Building,
            (None, Some((_, r))) if r.phase == Phase::Done => State::Ready,
            (None, Some(_)) if made.is_some() => State::Ready,
            // Not running and not finished: it was cut off (the window closed while it was made).
            (None, Some((_, r))) if r.phase != Phase::Done => State::Failed,
            _ => State::Storyboard,
        };
        // Built: placed in the edit (or, while building, in the copy the agent works in).
        let placed = match (&live, &latest) {
            (Some((dir, _)), _) => placed_scenes(&productions::work_bundle(dir)),
            (None, _) if made.is_some() => made
                .as_ref()
                .map(|(dir, _)| placed_scenes(&productions::edit_bundle(dir)))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        // While a video is made, what it is made of is the storyboard as it was when it
        // started (the copy the agent works in): a scene written since waits for the next one.
        let in_build: Option<Vec<String>> = live.as_ref().map(|(dir, _)| {
            let copy = storyboard::read(&motioon_model::bundle::project_file(
                &productions::work_bundle(dir),
            ))
            .unwrap_or_default();
            storyboard::scenes(&copy)
                .into_iter()
                .map(|s| s.name)
                .collect()
        });
        let mut building_marked = false;
        let scenes = written
            .iter()
            .map(|s| {
                let building = in_build
                    .as_ref()
                    .is_some_and(|names| names.is_empty() || names.contains(&s.name));
                let look = if placed.contains(&s.name) {
                    Built::Done
                } else if building && !building_marked {
                    building_marked = true;
                    Built::Building
                } else {
                    Built::Written
                };
                StripScene {
                    name: s.name.clone(),
                    secs: s.length.map_or(2.0, |l| l.as_secs_f64()),
                    look,
                }
            })
            .collect();
        let note = match state {
            _ if let Some(e) = unreadable => format!("Could not read it: {e}"),
            State::NeedsYou => questions
                .first()
                .map(|q| q.text.clone())
                .unwrap_or_default(),
            State::Building => {
                let r = &live.as_ref().expect("building").1;
                match r.agent.steps.last() {
                    Some(step) => format!(
                        "Working: {} ({} so far)",
                        step.replace('_', " "),
                        crate::theme::count(r.agent.steps.len(), "step")
                    ),
                    None => "Getting the project ready…".into(),
                }
            }
            State::Ready if latest.as_ref().is_some_and(|(_, r)| r.phase != Phase::Done) => {
                "The last try did not make a video; the one made before is here.".into()
            }
            State::Ready => {
                let r = &made.as_ref().expect("ready").1;
                let issues: usize = r.formats.iter().map(|f| f.layout_issues).sum();
                if issues == 0 {
                    format!(
                        "{} built; every format passes the layout check.",
                        crate::theme::count(written.len(), "scene")
                    )
                } else {
                    format!(
                        "Built. The layout check has {} to look at.",
                        crate::theme::count(issues, "thing")
                    )
                }
            }
            // Its first sentence, what happened: the card has two lines (the Result page says
            // the rest).
            State::Failed => {
                let why = latest
                    .as_ref()
                    .and_then(|(_, r)| r.error.clone())
                    .unwrap_or_else(|| INTERRUPTED.into());
                why.split_once(". ")
                    .map(|(first, _)| format!("{first}."))
                    .unwrap_or(why)
            }
            State::Storyboard if written.is_empty() => {
                "No storyboard yet: describe the video and the agent writes it.".into()
            }
            State::Storyboard => format!(
                "Storyboard with {}. Read it, then make the video.",
                crate::theme::count(written.len(), "scene")
            ),
        };
        let in_build = in_build.map(|names| names.len());
        ProjectInfo {
            path: path.to_path_buf(),
            name,
            storyboard: story,
            formats,
            state,
            scenes,
            latest,
            note,
            in_build,
        }
    }

    /// The line a cover shows: the first scene's words on screen, or the project's name.
    pub fn cover_text(&self) -> String {
        storyboard::scenes(&self.storyboard)
            .first()
            .and_then(|s| shown_words(&storyboard::scene_fields(s).on_screen))
            .unwrap_or_else(|| self.name.clone())
    }
}

/// The words an "On screen" line puts on screen: the first quoted text ("…", “…”), or the line
/// itself when it is short and plain. A line that only describes ("(mono, small label) then
/// the message") gives none.
pub fn shown_words(on_screen: &str) -> Option<String> {
    let line = on_screen.trim();
    for (open, close) in [('"', '"'), ('“', '”')] {
        if let Some(a) = line.find(open) {
            let rest = &line[a + open.len_utf8()..];
            if let Some(b) = rest.find(close) {
                let quoted = rest[..b].trim();
                if quoted.chars().count() >= 3 {
                    return Some(quoted.to_string());
                }
            }
        }
    }
    let plain =
        !line.is_empty() && line.chars().count() <= 60 && !line.contains(['(', '`', '·', ':']);
    plain.then(|| line.to_string())
}

/// The font families of this Mac, read once when the app starts: a brand's family that is
/// not one of them is drawn in the window's own (GPUI draws nothing for a family it does not
/// have).
static FAMILIES: std::sync::OnceLock<std::collections::HashSet<String>> =
    std::sync::OnceLock::new();

pub fn know_families(names: Vec<String>) {
    let _ = FAMILIES.set(names.into_iter().collect());
}

/// `family` when this Mac has it.
pub fn usable_family(family: &str) -> Option<String> {
    FAMILIES
        .get()
        .is_none_or(|f| f.contains(family))
        .then(|| family.to_string())
}

/// The colors a workspace is shown in: a ground and the brand's colors (from its design
/// system), and the family of its heading role.
pub fn brand_look(design: &motioon_model::Brand) -> (Rgba, Vec<Rgba>, Option<String>) {
    let colors: Vec<Rgba> = design
        .colors
        .iter()
        .map(|c| theme::doc_color(&c.value))
        .collect();
    let ground = design
        .ground()
        .map(|c| theme::doc_color(&c.value))
        .unwrap_or(theme::raised());
    let family = design
        .role_font(motioon_model::FontRole::Display)
        .and_then(|f| usable_family(&f.family));
    (ground, colors, family)
}

/// The brand's own color ([`motioon_model::Brand::mark`]) and the ink on it: a workspace's
/// initial is set in them.
pub fn brand_mark(design: &motioon_model::Brand) -> (Rgba, Rgba) {
    let c = design
        .mark()
        .map(|c| theme::doc_color(&c.value))
        .unwrap_or(theme::raised());
    (c, theme::ink_on(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_shows_the_words_on_screen_not_their_description() {
        assert_eq!(shown_words("(mono, small label) `#client-acme` · then the message, Inter: \"Who knows what the staging server runs on?\"").as_deref(), Some("Who knows what the staging server runs on?"));
        assert_eq!(shown_words("“Stay up.”").as_deref(), Some("Stay up."));
        assert_eq!(
            shown_words("Order tonight").as_deref(),
            Some("Order tonight")
        );
        assert_eq!(shown_words("(small label) the logo, centered"), None);
    }
}

#[cfg(test)]
mod interrupted_tests {
    use super::*;

    #[test]
    fn a_video_cut_off_when_the_app_closed_shows_as_stopped_not_as_a_storyboard() {
        let root = std::env::temp_dir().join(format!("motioon-cutoff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("promo.motioon");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/project.json");
        let made = project.join("productions/20261114-100000");
        std::fs::create_dir_all(&made).unwrap();
        std::fs::copy(&fixture, project.join("project.json")).unwrap();
        // Left as it was when the app closed: building, with nothing running it.
        let record = serde_json::json!({"id": "20261114-100000", "phase": "building", "started": 1, "bundle": made.join("edit.motioon"), "formats": []});
        std::fs::write(made.join("production.json"), record.to_string()).unwrap();
        let info = ProjectInfo::read(&project, None);
        assert_eq!(info.state, State::Failed);
        assert!(INTERRUPTED.starts_with(&info.note), "{}", info.note);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_try_that_failed_after_a_made_video_leaves_the_project_ready() {
        let root = std::env::temp_dir().join(format!("motioon-failedafter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("promo.motioon");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/project.json");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::copy(&fixture, project.join("project.json")).unwrap();
        for (id, phase, started) in [
            ("20261114-090000", "done", 1),
            ("20261114-100000", "failed", 2),
        ] {
            let dir = project.join("productions").join(id);
            std::fs::create_dir_all(dir.join("edit.motioon")).unwrap();
            std::fs::copy(&fixture, dir.join("edit.motioon/project.json")).unwrap();
            let record = serde_json::json!({"id": id, "phase": phase, "started": started, "bundle": dir.join("edit.motioon"), "formats": [], "error": "the agent hit an error"});
            std::fs::write(dir.join("production.json"), record.to_string()).unwrap();
        }
        let info = ProjectInfo::read(&project, None);
        assert_eq!(info.state, State::Ready, "{}", info.note);
        assert!(info.note.contains("did not make a video"), "{}", info.note);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn seconds_in_a_brief_are_written_next_to_their_number() {
        assert_eq!(tight_seconds("15 s"), "15s");
        assert_eq!(
            tight_seconds("about 1.5 s, then 300 ms."),
            "about 1.5s, then 300ms."
        );
        assert_eq!(tight_seconds("3 scenes in 9 s"), "3 scenes in 9s");
        assert_eq!(tight_seconds("10 sec"), "10 sec");
    }
}
