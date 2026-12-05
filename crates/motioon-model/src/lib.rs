//! motioon document model: the single source of truth.
//!
//! This crate does not depend on any rendering, media, or UI code.

pub mod background;
pub mod bundle;
pub mod camera;
pub mod caption_looks;
pub mod captions;
pub mod clip;
pub mod command;
pub mod component_package;
pub mod craft;
pub mod debug;
pub mod document;
pub mod easing;
pub mod effects;
pub mod exports;
pub mod formats;
pub mod generators;
pub mod insertion;
pub mod inspect;
pub mod layer_ops;
pub mod library;
pub mod mask;
pub mod media_type;
pub mod merge;
pub mod migrate;
pub mod morph;
pub mod motion;
pub mod names;
pub mod naming;
pub mod particles;
pub mod path;
pub mod productions;
pub mod property;
pub mod session;
pub mod shapes;
pub mod speed;
pub mod srt;
pub mod storyboard;
pub mod sync;
pub mod text_anim;
pub mod time;
pub mod timing;
pub mod transition;
pub mod value;
pub mod workspace;

use std::path::{Path, PathBuf};

pub use background::{Background, BackgroundMedia, Fit};
pub use bundle::{bundle_dir, project_file};
pub use caption_looks::{CAPTION_LOOKS, CaptionLook, CaptionPlace, caption_changes, caption_look};
pub use captions::{
    CaptionCue, CaptionEntrance, CaptionFrame, CaptionStyle, CaptionWord, CaptionsLayer,
    EntranceBy, EntranceKind, WordLook,
};
pub use clip::{MAX_PARENT_DEPTH, MAX_PRECOMP_DEPTH, MediaClip};
pub use command::{Command, CommandError, History, LayerOverride};
pub use document::*;
pub use easing::{Easing, EasingPreset};
pub use effects::{
    EFFECTS, Effect, EffectDef, EffectKind, EffectParam, EffectSpace, SHADER_EFFECT,
};
pub use formats::{SizedFormat, ratio_label};
pub use insertion::{insert_component, insert_document, linked_composition};
pub use migrate::MigrateError;
pub use names::{Name, Named};
pub use particles::{PARTICLE_PRESETS, Particle, ParticleLayer, ParticleShape, particle_preset};
pub use property::{Keyframe, Property};
pub use session::{ApplyError, EditorView, Session};
pub use speed::{SPEED, SpeedMap, source_offset};
pub use sync::LockExt;
pub use text_anim::{
    TEXT_PRESETS, TextAnimator, TextDirection, TextOrder, TextUnit, preset_of, text_preset,
};
pub use time::{Fps, Time};
pub use transition::{Transition, TransitionKind};
pub use value::{Animatable, Color, INK_RGB, PAPER_RGB, Vec2, round_to};

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    // The field is deliberately not named `source`: thiserror treats that as the cause chain and
    // the message would appear twice when printed with `{:#}`.
    #[error("{path}: could not be read: {error}")]
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error("{path}: could not parse JSON: {error}")]
    Parse {
        path: PathBuf,
        error: serde_json::Error,
    },
    #[error("{path}: {error}")]
    Migrate { path: PathBuf, error: MigrateError },
    #[error("{path}: invalid document:\n  {}", issues.iter().map(|i| i.to_string()).collect::<Vec<_>>().join("\n  "))]
    Invalid { path: PathBuf, issues: Vec<Issue> },
}

impl LoadError {
    /// The file that could not be read (the document, or its storyboard).
    pub fn path(&self) -> &Path {
        match self {
            LoadError::Io { path, .. }
            | LoadError::Parse { path, .. }
            | LoadError::Migrate { path, .. }
            | LoadError::Invalid { path, .. } => path,
        }
    }
}

/// Why a document's text does not read as a project (a [`LoadError`] without the path, for
/// a document that is not a file of its own: a workspace component's).
#[derive(Debug, thiserror::Error)]
pub enum DocError {
    #[error("could not parse JSON: {0}")]
    Parse(#[from] serde_json::Error),
    #[error(transparent)]
    Migrate(#[from] MigrateError),
}

impl DocError {
    /// The same reason, for the document at `path`.
    fn at(self, path: PathBuf) -> LoadError {
        match self {
            DocError::Parse(error) => LoadError::Parse { path, error },
            DocError::Migrate(error) => LoadError::Migrate { path, error },
        }
    }
}

/// A document's JSON brought up to this version of motioon ([`migrate::migrate`]), with the
/// version it was upgraded from (`None` when it was current).
fn upgraded(text: &str) -> Result<(serde_json::Value, Option<u32>), DocError> {
    let mut raw: serde_json::Value = serde_json::from_str(text)?;
    let from = migrate::migrate(&mut raw)?;
    Ok((raw, from))
}

/// Reads a document's text as a project of this version of motioon: the project and the
/// version it was upgraded from (`None` when it was current). Not normalized or validated:
/// [`Project::load`] does that for a project file.
pub fn read_document(text: &str) -> Result<(Project, Option<u32>), DocError> {
    let (raw, from) = upgraded(text)?;
    let project = match from {
        // Current version: parse the text itself, so errors keep their line numbers.
        None => serde_json::from_str(text)?,
        Some(_) => serde_json::from_value(raw)?,
    };
    Ok((project, from))
}

/// A project as it is shown, read by one who does not keep it open (export, a render, a
/// list of projects): the document with the workspace it is in, whose design system is the
/// brand kit its `brand.…` bindings read ([`Loaded::inherited`]). An open project is a
/// [`Session`], which holds both the same way.
pub struct Loaded {
    pub project: Project,
    pub workspace: Option<workspace::Workspace>,
}

impl Loaded {
    /// Loads the project at `path` with the workspace found above it (see
    /// [`workspace::open_around`]: a workspace that cannot be read is reported, and the
    /// project loads as if on its own).
    pub fn open(path: &Path) -> Result<Loaded, LoadError> {
        let file = project_file(path);
        let workspace = workspace::open_around(&file, |dir| {
            workspace::Workspace::load(dir).map(|w| (dir.to_path_buf(), w))
        });
        let project = Project::load(&file, workspace.as_ref().map(|(d, w)| (d.as_path(), w)))?;
        Ok(Loaded {
            project,
            workspace: workspace.map(|(_, w)| w),
        })
    }

    /// The workspace's design system, under the project's own brand kit.
    pub fn inherited(&self) -> &Brand {
        self.workspace
            .as_ref()
            .map_or(Brand::empty(), |w| &w.design_system)
    }
}

/// What a list of projects shows of one, read without loading it: its name, its formats that
/// are on and the scenes placed on its main composition. The document is upgraded as
/// [`Project::load`] upgrades it (in memory: nothing is written; one that cannot be upgraded is
/// read as it is), and what it does not have is left empty rather than refused, so a card
/// still shows a project that does not load.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectSummary {
    /// As the document has it (may be empty).
    pub name: String,
    /// (id, width, height) of each format that is on, in order.
    pub formats: Vec<(String, u32, u32)>,
    /// The names of the scenes placed on the main composition, in order.
    pub placed_scenes: Vec<String>,
}

impl ProjectSummary {
    pub fn read(bundle: &Path) -> Result<ProjectSummary, LoadError> {
        #[derive(serde::Deserialize)]
        struct Doc {
            #[serde(default)]
            name: String,
            #[serde(default)]
            formats: Vec<FormatDoc>,
            #[serde(default)]
            main: Option<String>,
            #[serde(default)]
            compositions: Vec<CompDoc>,
        }
        #[derive(serde::Deserialize)]
        struct FormatDoc {
            #[serde(default)]
            id: String,
            #[serde(default)]
            width: u32,
            #[serde(default)]
            height: u32,
            #[serde(default)]
            enabled: Option<bool>,
        }
        #[derive(serde::Deserialize)]
        struct CompDoc {
            #[serde(default)]
            id: String,
            #[serde(default)]
            scenes: Vec<SceneDoc>,
        }
        #[derive(serde::Deserialize)]
        struct SceneDoc {
            #[serde(default)]
            name: Option<String>,
        }
        let file = project_file(bundle);
        let text = std::fs::read_to_string(&file).map_err(|error| LoadError::Io {
            path: file.clone(),
            error,
        })?;
        let parse = |error| LoadError::Parse {
            path: file.clone(),
            error,
        };
        let raw = match upgraded(&text) {
            Ok((raw, _)) => raw,
            // A document that cannot be upgraded (one from a newer motioon) is read as it is.
            Err(DocError::Migrate(_)) => serde_json::from_str(&text).map_err(parse)?,
            Err(DocError::Parse(error)) => return Err(parse(error)),
        };
        let doc: Doc = serde_json::from_value(raw).map_err(parse)?;
        let placed_scenes = doc
            .compositions
            .into_iter()
            .find(|c| doc.main.as_deref() == Some(c.id.as_str()))
            .map(|c| c.scenes.into_iter().filter_map(|s| s.name).collect())
            .unwrap_or_default();
        Ok(ProjectSummary {
            name: doc.name,
            formats: doc
                .formats
                .into_iter()
                .filter(|f| f.enabled != Some(false))
                .map(|f| (f.id, f.width, f.height))
                .collect(),
            placed_scenes,
        })
    }
}

impl Project {
    /// Loads a project bundle or JSON file, normalizes it, and validates it. `workspace` is
    /// the one it is in (its folder and contents), already loaded by whoever holds it (a
    /// [`Session`], [`Loaded::open`]): its components are put into the compositions that show
    /// them live, and its design system is the brand kit validation reads. Nothing here reads
    /// the workspace from disk.
    pub fn load(
        path: &Path,
        workspace: Option<(&Path, &workspace::Workspace)>,
    ) -> Result<Project, LoadError> {
        let file = project_file(path);
        let text = std::fs::read_to_string(&file).map_err(|error| LoadError::Io {
            path: file.clone(),
            error,
        })?;
        let (mut project, from) = read_document(&text).map_err(|e| e.at(file.clone()))?;
        if let Some(from) = from {
            // The upgraded document replaces the file on the next save: keep the original
            // next to it (once), in case an older motioon still needs it.
            let backup = file.with_extension(format!("v{from}.json"));
            if !backup.exists()
                && let Err(e) = std::fs::copy(&file, &backup)
            {
                eprintln!(
                    "motioon: could not keep the version {from} original of {} as {}: {e}. Saving replaces the only copy an older motioon reads.",
                    file.display(),
                    backup.display()
                );
            }
        }
        project.storyboard = storyboard::read(&file).map_err(|error| LoadError::Io {
            path: storyboard::file_for(&file),
            error,
        })?;
        if let Some((dir, w)) = workspace {
            workspace::apply_components(&mut project, w, (dir, file.parent()));
        }
        project.normalize();
        let inherited = workspace.map_or(Brand::empty(), |(_, w)| &w.design_system);
        let issues = project.validate(inherited);
        if !issues.is_empty() {
            return Err(LoadError::Invalid { path: file, issues });
        }
        Ok(project)
    }

    /// Saves the document atomically ([`bundle::write_atomic`]): a failed save leaves the
    /// previous file untouched.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let file = project_file(path);
        let mut text = serde_json::to_string_pretty(self).expect("document is always serializable");
        text.push('\n');
        bundle::write_atomic(&file, text)?;
        storyboard::write(&file, &self.storyboard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_that_does_not_read_says_why() {
        let newer = r#"{"schema_version": 999, "name": "x"}"#;
        let error = read_document(newer).err().unwrap();
        assert!(matches!(error, DocError::Migrate(_)), "{error}");
        assert!(error.to_string().contains("newer motioon"), "{error}");
        let broken = read_document("{\n  \"name\": }").err().unwrap();
        assert!(broken.to_string().contains("line 2"), "{broken}");
    }

    #[test]
    fn a_summary_says_what_the_loaded_project_says() {
        let bundle =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        let summary = ProjectSummary::read(&bundle).unwrap();
        // Read, not opened: the fixture is never written (a migration would keep a backup).
        let text = std::fs::read_to_string(bundle.join(crate::bundle::PROJECT_FILE)).unwrap();
        let project = read_document(&text).unwrap().0;
        assert_eq!(summary.name, project.name);
        let on: Vec<(String, u32, u32)> = project
            .formats
            .iter()
            .filter(|f| f.enabled)
            .map(|f| (f.id.0.clone(), f.width, f.height))
            .collect();
        assert_eq!(summary.formats, on);
        let placed: Vec<String> = project
            .composition(&project.main)
            .map(|c| c.scenes.iter().map(|s| s.name.clone()).collect())
            .unwrap_or_default();
        assert_eq!(summary.placed_scenes, placed);
    }

    #[test]
    fn a_summary_of_a_document_missing_parts_leaves_them_empty() {
        let dir = std::env::temp_dir().join(format!("motioon-summary-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(bundle::PROJECT_FILE),
            r#"{"formats": [{"id": "16x9", "width": 1920, "height": 1080}, {"id": "1x1", "enabled": false}]}"#,
        )
        .unwrap();
        let summary = ProjectSummary::read(&dir).unwrap();
        assert_eq!(summary.name, "");
        assert_eq!(summary.formats, [("16x9".to_string(), 1920, 1080)]);
        assert!(summary.placed_scenes.is_empty());
        // One from a newer motioon, which cannot be upgraded, still shows its name.
        std::fs::write(
            dir.join(bundle::PROJECT_FILE),
            r#"{"schema_version": 999999, "name": "Later"}"#,
        )
        .unwrap();
        assert_eq!(ProjectSummary::read(&dir).unwrap().name, "Later");
        let _ = std::fs::remove_dir_all(dir);
    }
}
