//! A workspace: a `.motioonspace` folder holding what stays the same from one video to the
//! next (a brand's design system, its guidelines, shared media) and the projects made with
//! it, in `projects/`. A project knows its workspace by where it is: the nearest
//! `.motioonspace` folder above it (nothing about the workspace is written into the
//! project). The design is in WORKSPACES.md.
//!
//! `workspace.json` is a document like `project.json`: a [`WorkspaceSession`] owns it, every
//! change is a [`WorkspaceCommand`] with its own undo history, it is rewritten atomically
//! after each change and reloaded as one undo step when it changes on disk.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::bundle::{
    ASSETS_DIR, CACHE_DIR, DiskWatch, GUIDELINES_FILE, OnDisk, PROJECT_EXTENSION, PROJECT_FILE,
    WORKSPACE_FILE,
};
use crate::bundle::{SKILL_FILE, SKILL_GENERATOR};
use crate::document::{Brand, Project};
use crate::naming::{SlugStyle, slug};
use crate::time::Time;

/// The version of `workspace.json` this build writes.
/// The workspace document's version. A workspace has no migrations: a field added later is
/// read as absent from an older one, and the version goes up so an older motioon refuses a
/// workspace whose new fields it would drop on save (3: a type role's `size`).
/// 4: the logo may have a clear space (`logo.clear_space`); an older motioon refuses a workspace
/// with one rather than drop the rule. A workspace of an earlier version reads as it is (a
/// missing field is unset).
pub const WORKSPACE_SCHEMA_VERSION: u32 = 4;

/// The extension of a workspace folder.
pub const EXTENSION: &str = "motioonspace";

/// The folders of a new workspace.
const FOLDERS: &[&str] = &["media", "components", "skills", "projects"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub schema_version: u32,
    pub name: String,
    /// The brand's site and social pages, where its design system was read from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// A few lines about the brand: what it makes, for whom.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub audience: String,
    /// Where its videos are posted (TikTok, YouTube, LinkedIn…).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<String>,
    /// The brand's colors and type roles. Every project of the workspace uses them as its
    /// brand kit (`{"var": "brand.<id>"}`, `"font": {"brand": "<role>"}`); a project's own
    /// brand kit overrides them id by id.
    #[serde(default, skip_serializing_if = "Brand::is_empty")]
    pub design_system: Brand,
    /// How the brand moves: one easing, how long things take to come and go, the text
    /// animation and the transition it uses. Agents follow it; nothing binds to it.
    #[serde(default, skip_serializing_if = "Motion::is_empty")]
    pub motion: Motion,
    /// How the brand sounds: its sound effects for a cut and for something appearing, its
    /// music, how loud a video is.
    #[serde(default, skip_serializing_if = "Sound::is_empty")]
    pub sound: Sound,
    /// Which files of the media are the brand's logo. Agents use it for every logo.
    #[serde(default, skip_serializing_if = "Logo::is_empty")]
    pub logo: Logo,
    /// The brand's captions: add_captions uses them unless told otherwise.
    #[serde(default, skip_serializing_if = "Captions::is_empty")]
    pub captions: Captions,
    /// The media shared by the projects (files in `media/`), with what is in each, so an agent
    /// finds "the dark logo" by asking.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<MediaItem>,
    /// Pieces shared by the projects (a lower third, a CTA button) in `components/`, each a
    /// small document like the library's components, put into a project as a precomp.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<Component>,
    /// Ways of working the agent follows: `skills/<id>/SKILL.md`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<Skill>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub generators: Vec<crate::Generator>,
    /// The brand's rules in prose (voice, do's and don'ts, logo use): `guidelines.md`.
    #[serde(skip)]
    pub guidelines: String,
}

/// A component of the workspace. Its document is `components/<id>.json`, or for a packaged
/// one `components/<id>.motioon/project.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// What it is for and how to use it: what the agent reads.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// The library item it is a copy of ("lower-third@1").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<String>,
    /// Where else it came from ("Launch teaser, composition cta").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_from: Option<String>,
    /// The document (JSON), read from and written to its file.
    #[serde(skip)]
    pub doc: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub packaged: bool,
}

impl Component {
    /// Where it came from, as a phrase: "forked from lower-third@1", what it was made from,
    /// else "made in the workspace".
    pub fn origin(&self) -> String {
        match (&self.forked_from, &self.made_from) {
            (Some(f), _) => format!("forked from {f}"),
            (None, Some(m)) => m.clone(),
            (None, None) => "made in the workspace".into(),
        }
    }
}

/// A skill of the workspace. Its text is `skills/<id>/SKILL.md`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Skill {
    pub id: String,
    /// The library item it is a copy of ("product-launch@1").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<String>,
    /// SKILL.md, read from and written to its file.
    #[serde(skip)]
    pub text: String,
    /// `generator.js` beside it, for the parts of the skill that are mechanical: a script
    /// like `run_script`'s (it gets `project` and `params`, returns operations or layers),
    /// run with `use_generator` as `skill:<id>`. Empty: none.
    #[serde(skip)]
    pub generator: String,
}

impl Skill {
    /// Where it came from, as a phrase: "forked from product-launch@1", else "written in this
    /// workspace".
    pub fn origin(&self) -> String {
        match &self.forked_from {
            Some(f) => format!("forked from {f}"),
            None => "written in this workspace".into(),
        }
    }
}

/// Motion tokens of a design system.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    /// An easing name (`easeOutCubic`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub easing: String,
    /// How long something takes to come in, and to go, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enter: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<f64>,
    /// A text animation preset (`rise`, `pop`…).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text_animation: String,
    /// How scenes change: "cut", "fade", "slide", "zoom"… in words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub transition: String,
    /// How the brand moves, in words: its character, not one value ("snappy and physical:
    /// shapes morph into the next thing and pop on springs; nothing dissolves"). The tokens
    /// above are its base timing; the moves vary within it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub personality: String,
    /// Moves the brand never uses ("crossfades", "glows"): every video's Banned line starts
    /// from these, and `check_brand` names a transition that uses one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub banned: Vec<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub roles: std::collections::BTreeMap<String, MotionRole>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MotionRole {
    pub enter: Option<f64>,
    pub exit: Option<f64>,
    pub easing: Option<String>,
    pub overshoot: Option<bool>,
}

impl Motion {
    pub fn is_empty(&self) -> bool {
        *self == Motion::default()
    }
}

/// Sound tokens of a design system.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    /// The brand's sound effects, described for `generate_sfx`: for a cut or a move ("short
    /// airy whoosh"), and for something appearing ("soft UI pop").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub whoosh: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pop: String,
    /// The brand's music, in words ("warm lo-fi, no vocals").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub music: String,
    /// How loud a finished video is, in LUFS (-14 for social).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loudness: Option<f64>,
}

impl Sound {
    pub fn is_empty(&self) -> bool {
        *self == Sound::default()
    }
}

/// The brand's logo: files of the workspace's media.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Logo {
    /// The logo for light backgrounds (the usual one).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    /// The logo for dark backgrounds, when it has one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub on_dark: String,
    /// The room kept clear around the logo, as a share of its height on each side (0.25: a
    /// quarter of the logo's height): no text or shape enters it. Unset: no rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_space: Option<f64>,
}

impl Logo {
    pub fn is_empty(&self) -> bool {
        *self == Logo::default()
    }
}

/// How the brand's captions look: a caption look (`list_presets` caption_looks) and where
/// they sit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Captions {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub look: String,
    /// bottom, middle or top.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub position: String,
}

impl Captions {
    pub fn is_empty(&self) -> bool {
        *self == Captions::default()
    }
}

/// A file of the workspace's media and what is in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaItem {
    /// The file's name in `media/`.
    pub file: String,
    pub kind: crate::AssetKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    /// Length of a video or a sound, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    /// The description is what the app saw and heard in the file when it was added (Vision's
    /// labels, the text in it, the opening words), not yet said by a person or an agent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_described: bool,
}

impl MediaItem {
    /// Whether it answers `query`: every word is in its file name, description or tags.
    pub fn matches(&self, query: &str) -> bool {
        let hay =
            format!("{} {} {}", self.file, self.description, self.tags.join(" ")).to_lowercase();
        query
            .split_whitespace()
            .all(|w| hay.contains(&w.to_lowercase()))
    }
}

/// What a workspace says about itself; changed as a whole by [`WorkspaceCommand::SetInfo`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkspaceInfo {
    pub name: String,
    pub links: Vec<String>,
    pub about: String,
    pub audience: String,
    pub platforms: Vec<String>,
}

impl Workspace {
    pub fn info(&self) -> WorkspaceInfo {
        WorkspaceInfo {
            name: self.name.clone(),
            links: self.links.clone(),
            about: self.about.clone(),
            audience: self.audience.clone(),
            platforms: self.platforms.clone(),
        }
    }

    /// What is wrong with the workspace, one line each.
    pub fn validate(&self) -> Vec<String> {
        let mut issues = Vec::new();
        if self.name.trim().is_empty() {
            issues.push("the workspace needs a name".to_string());
        }
        let mut seen = std::collections::HashSet::new();
        for c in &self.design_system.colors {
            if c.id.trim().is_empty() || !seen.insert(format!("color:{}", c.id)) {
                issues.push(format!(
                    "design system color '{}' is empty or there twice",
                    c.id
                ));
            }
        }
        if !self.motion.easing.is_empty()
            && crate::easing::EasingPreset::by_name(&self.motion.easing).is_none()
        {
            issues.push(format!(
                "motion easing '{}' is not an easing. Options: {}",
                self.motion.easing,
                crate::easing::EasingPreset::all()
                    .map(|e| e.name())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !self.motion.text_animation.is_empty()
            && crate::text_anim::text_preset(&self.motion.text_animation).is_none()
        {
            issues.push(format!(
                "motion text animation '{}' is not a text preset. Options: {}",
                self.motion.text_animation,
                crate::text_anim::TEXT_PRESETS
                    .iter()
                    .map(|p| p.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        for (what, v) in [("enter", self.motion.enter), ("exit", self.motion.exit)] {
            if v.is_some_and(|v| !(0.0..=10.0).contains(&v)) {
                issues.push(format!("motion {what} must be between 0 and 10 seconds"));
            }
        }
        for (role, motion) in &self.motion.roles {
            if crate::motion::MotionRole::from_id(role).is_none() {
                issues.push(format!("unknown motion role '{role}'"));
            }
            if motion
                .enter
                .into_iter()
                .chain(motion.exit)
                .any(|value| !(0.0..=10.0).contains(&value))
            {
                issues.push(format!("motion role '{role}' timings must be 0–10 seconds"));
            }
            if motion
                .easing
                .as_ref()
                .is_some_and(|ease| ease.parse::<crate::Easing>().is_err())
            {
                issues.push(format!("motion role '{role}' has an invalid easing"));
            }
        }
        if let Some(loudness) = self.sound.loudness
            && !loudness.is_finite()
        {
            issues.push(format!(
                "sound loudness '{loudness}' must be a finite number in LUFS (like -14)"
            ));
        }
        let ok_id = |id: &str| {
            !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        };
        let mut ids = std::collections::HashSet::new();
        for c in &self.components {
            if !ok_id(&c.id) || !ids.insert(format!("c:{}", c.id)) {
                issues.push(format!(
                    "component id '{}' is there twice or is not lower-case letters, digits and -",
                    c.id
                ));
            } else if let Err(e) = read_component(c) {
                issues.push(format!("component '{}' is not a document: {e}", c.id));
            }
        }
        for s in &self.skills {
            if !ok_id(&s.id) || !ids.insert(format!("s:{}", s.id)) {
                issues.push(format!(
                    "skill id '{}' is there twice or is not lower-case letters, digits and -",
                    s.id
                ));
            }
        }
        let mut files = std::collections::HashSet::new();
        for (what, file) in [
            ("logo", &self.logo.file),
            ("logo on dark", &self.logo.on_dark),
        ] {
            if !file.is_empty() && !self.media.iter().any(|m| &m.file == file) {
                let files: Vec<&str> = self.media.iter().map(|m| m.file.as_str()).collect();
                issues.push(format!(
                    "{what} '{file}' is not in the workspace's media (add it with add_workspace_media). Options: {}",
                    if files.is_empty() { "none yet".to_string() } else { files.join(", ") }
                ));
            }
        }
        if !self.captions.look.is_empty()
            && let Err(e) = crate::caption_looks::caption_look(&self.captions.look)
        {
            issues.push(format!("captions: {e}"));
        }
        if !self.captions.position.is_empty()
            && let Err(e) = crate::caption_looks::CaptionPlace::from_name(&self.captions.position)
        {
            issues.push(format!("captions: {e}"));
        }
        for m in &self.media {
            if !files.insert(&m.file)
                || m.file.contains('/')
                || m.file.contains("..")
                || m.file.is_empty()
            {
                issues.push(format!(
                    "media '{}' is there twice or is not a file name in media/",
                    m.file
                ));
            }
        }
        for f in &self.design_system.fonts {
            if f.id.trim().is_empty() || !seen.insert(format!("font:{}", f.id)) {
                issues.push(format!(
                    "design system font '{}' is empty or there twice",
                    f.id
                ));
            }
            if f.family.trim().is_empty() {
                issues.push(format!("design system font '{}' has no family", f.id));
            }
            if !f.weight.is_finite() {
                issues.push(format!(
                    "design system font '{}' weight '{}' must be a finite number",
                    f.id, f.weight
                ));
            }
            if let Some(size) = f.size
                && !(size > 0.0 && size <= crate::TYPE_SIZE_BASE / 2.0)
            {
                issues.push(format!(
                    "design system font '{}' size {size} must be more than 0 and at most {} px (at a 1080 px shorter side; a heading is often 80–140)",
                    f.id,
                    crate::TYPE_SIZE_BASE / 2.0
                ));
            }
        }
        issues
    }

    /// Reads `workspace.json` and `guidelines.md` of the workspace folder `dir`.
    pub fn load(dir: &Path) -> Result<Workspace, String> {
        Self::read(dir).map_err(|(message, _)| message)
    }

    /// [`Workspace::load`], with the file that could not be read beside the reason.
    fn read(dir: &Path) -> Result<Workspace, (String, PathBuf)> {
        let file = dir.join(WORKSPACE_FILE);
        let in_file = |message: String| (message, file.clone());
        let text = std::fs::read_to_string(&file)
            .map_err(|e| in_file(format!("{}: could not be read: {e}", file.display())))?;
        let mut workspace: Workspace = serde_json::from_str(&text)
            .map_err(|e| in_file(format!("{}: could not parse JSON: {e}", file.display())))?;
        if workspace.schema_version > WORKSPACE_SCHEMA_VERSION {
            return Err(in_file(format!(
                "{}: made by a newer motioon (version {}; this one reads up to {WORKSPACE_SCHEMA_VERSION})",
                file.display(),
                workspace.schema_version
            )));
        }
        workspace.schema_version = WORKSPACE_SCHEMA_VERSION;
        // The folders are the truth: files put there by hand are components and skills too.
        if let Ok(read) = std::fs::read_dir(dir.join(crate::bundle::COMPONENTS_DIR)) {
            for e in read.flatten() {
                let path = e.path();
                let Some(id) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
                    continue;
                };
                if (path.extension().is_some_and(|x| x == "json")
                    || path.extension().is_some_and(|x| x == PROJECT_EXTENSION)
                        && path.join(PROJECT_FILE).is_file())
                    && !workspace.components.iter().any(|c| c.id == id)
                {
                    workspace.components.push(Component {
                        id,
                        packaged: path.is_dir(),
                        ..Default::default()
                    });
                }
            }
        }
        let mut unreadable: Option<(String, PathBuf)> = None;
        workspace.components.retain_mut(|c| {
            let path = if c.packaged {
                crate::component_package::root(dir, &c.id).join(PROJECT_FILE)
            } else {
                dir.join(crate::bundle::COMPONENTS_DIR)
                    .join(format!("{}.json", c.id))
            };
            match std::fs::read_to_string(&path) {
                Ok(doc) => {
                    if c.name.is_empty() {
                        c.name = serde_json::from_str::<serde_json::Value>(&doc)
                            .ok()
                            .and_then(|v| v["name"].as_str().map(str::to_string))
                            .unwrap_or_else(|| c.id.clone());
                    }
                    c.doc = doc;
                    true
                }
                // Only a file that is not there is a component gone: any other read error
                // (a file not in UTF-8, no permission) fails the load, since the next save
                // would remove what the list lacks.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(e) => {
                    unreadable.get_or_insert((format!("component {}: {e}", c.id), path));
                    true
                }
            }
        });
        if let Ok(read) = std::fs::read_dir(dir.join(crate::bundle::SKILLS_DIR)) {
            for e in read.flatten() {
                let id = e.file_name().to_string_lossy().into_owned();
                if e.path().join(SKILL_FILE).is_file()
                    && !workspace.skills.iter().any(|s| s.id == id)
                {
                    workspace.skills.push(Skill {
                        id,
                        ..Default::default()
                    });
                }
            }
        }
        workspace.skills.retain_mut(|s| {
            let folder = dir.join(crate::bundle::SKILLS_DIR).join(&s.id);
            match std::fs::read_to_string(folder.join(SKILL_FILE)) {
                Ok(text) => {
                    s.text = text;
                    s.generator = match std::fs::read_to_string(folder.join(SKILL_GENERATOR)) {
                        Ok(g) => g,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                        Err(e) => {
                            unreadable.get_or_insert((
                                format!("skill {} {SKILL_GENERATOR}: {e}", s.id),
                                folder.join(SKILL_GENERATOR),
                            ));
                            String::new()
                        }
                    };
                    true
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(e) => {
                    unreadable.get_or_insert((
                        format!("skill {} {SKILL_FILE}: {e}", s.id),
                        folder.join(SKILL_FILE),
                    ));
                    true
                }
            }
        });
        if let Some((e, path)) = unreadable {
            return Err((format!("{}: {e}", dir.display()), path));
        }
        workspace.components.sort_by(|a, b| a.id.cmp(&b.id));
        workspace.skills.sort_by(|a, b| a.id.cmp(&b.id));
        workspace.guidelines = match std::fs::read_to_string(dir.join(GUIDELINES_FILE)) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                return Err((
                    format!("{}/{GUIDELINES_FILE}: {e}", dir.display()),
                    dir.join(GUIDELINES_FILE),
                ));
            }
        };
        let issues = workspace.validate();
        if !issues.is_empty() {
            return Err(in_file(format!(
                "{}: {}",
                file.display(),
                issues.join("; ")
            )));
        }
        Ok(workspace)
    }

    /// Writes `workspace.json` and `guidelines.md` atomically (an empty guidelines text
    /// removes its file).
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let mut text =
            serde_json::to_string_pretty(self).expect("workspace is always serializable");
        text.push('\n');
        let components = dir.join(crate::bundle::COMPONENTS_DIR);
        std::fs::create_dir_all(&components)?;
        for c in &self.components {
            if c.packaged {
                let root = crate::component_package::root(dir, &c.id);
                std::fs::create_dir_all(&root)?;
                crate::bundle::write_atomic(&root.join(PROJECT_FILE), &c.doc)?;
            } else {
                crate::bundle::write_atomic(&components.join(format!("{}.json", c.id)), &c.doc)?;
            }
        }
        // Publish the package pointers only once their manifests are in place. Keep the
        // legacy files available until the workspace points to their replacements.
        crate::bundle::write_atomic(&dir.join(WORKSPACE_FILE), &text)?;
        for e in std::fs::read_dir(&components)?.flatten() {
            let path = e.path();
            let id = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if path.extension().is_some_and(|x| x == "json")
                && !self.components.iter().any(|c| c.id == id && !c.packaged)
            {
                std::fs::remove_file(&path)?;
            }
            if path.extension().is_some_and(|x| x == PROJECT_EXTENSION)
                && !self.components.iter().any(|c| c.id == id && c.packaged)
            {
                let manifest = path.join(PROJECT_FILE);
                if manifest.is_file() {
                    std::fs::remove_file(manifest)?;
                }
            }
        }
        let skills = dir.join(crate::bundle::SKILLS_DIR);
        for s in &self.skills {
            std::fs::create_dir_all(skills.join(&s.id))?;
            crate::bundle::write_atomic(&skills.join(&s.id).join(SKILL_FILE), &s.text)?;
            let generator = skills.join(&s.id).join(SKILL_GENERATOR);
            if !s.generator.is_empty() {
                crate::bundle::write_atomic(&generator, &s.generator)?;
            } else if generator.is_file() {
                std::fs::remove_file(generator)?;
            }
        }
        if let Ok(read) = std::fs::read_dir(&skills) {
            for e in read.flatten() {
                let id = e.file_name().to_string_lossy().into_owned();
                // Its SKILL.md and generator (the model holds both, so an undo writes them
                // back); notes beside them stay.
                if !self.skills.iter().any(|s| s.id == id) && e.path().join(SKILL_FILE).is_file() {
                    std::fs::remove_file(e.path().join(SKILL_FILE))?;
                    let generator = e.path().join(SKILL_GENERATOR);
                    if generator.is_file() {
                        std::fs::remove_file(generator)?;
                    }
                }
            }
        }
        // A media file taken out of the list waits aside; when its record is back (an undo),
        // so is the file.
        let removed = dir.join(REMOVED_MEDIA);
        for m in &self.media {
            let here = dir.join(crate::bundle::WORKSPACE_MEDIA_DIR).join(&m.file);
            let aside = removed.join(&m.file);
            if !here.exists() && aside.is_file() {
                std::fs::create_dir_all(dir.join(crate::bundle::WORKSPACE_MEDIA_DIR))?;
                std::fs::rename(&aside, &here)?;
            }
        }
        let guidelines = dir.join(GUIDELINES_FILE);
        if self.guidelines.trim().is_empty() {
            match std::fs::remove_file(&guidelines) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            crate::bundle::write_atomic(&guidelines, &self.guidelines)
        }
    }
}

/// The workspace around the project file `file`, opened with `open`: `None` outside a
/// workspace, and `None` with the failure logged when it cannot be opened, so the project
/// still opens on its own (without the workspace's brand kit or live components). The one
/// rule for a session and a one-time read alike.
pub fn open_around<T>(file: &Path, open: impl FnOnce(&Path) -> Result<T, String>) -> Option<T> {
    let dir = find(file)?;
    match open(&dir) {
        Ok(w) => Some(w),
        Err(e) => {
            eprintln!("motioon: the project's workspace could not be opened: {e}");
            None
        }
    }
}

/// The workspace a project at `path` (a bundle or its `project.json`) belongs to: the nearest
/// `.motioonspace` folder above it that has a `workspace.json`.
pub fn find(path: &Path) -> Option<PathBuf> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    path.ancestors()
        .skip(1)
        .find(|dir| {
            dir.extension().is_some_and(|e| e == EXTENSION) && dir.join(WORKSPACE_FILE).is_file()
        })
        .map(Path::to_path_buf)
}

/// Whether `dir` is a workspace folder.
pub fn is_workspace(dir: &Path) -> bool {
    dir.join(WORKSPACE_FILE).is_file()
}

/// Makes a new workspace folder `dir` (adding `.motioonspace` when it is missing) with its
/// `workspace.json` and empty `media/`, `components/`, `skills/`, `projects/`. Refuses a
/// folder that already has something in it.
pub fn create(dir: &Path, info: WorkspaceInfo) -> Result<PathBuf, String> {
    let dir = if dir.extension().is_some_and(|e| e == EXTENSION) {
        dir.to_path_buf()
    } else {
        dir.with_extension(EXTENSION)
    };
    if dir.exists()
        && std::fs::read_dir(&dir)
            .map(|mut d| d.next().is_some())
            .unwrap_or(true)
    {
        return Err(format!(
            "{} already exists: pick another name or folder",
            dir.display()
        ));
    }
    let workspace = Workspace {
        schema_version: WORKSPACE_SCHEMA_VERSION,
        name: info.name,
        links: info.links,
        about: info.about,
        audience: info.audience,
        platforms: info.platforms,
        ..Default::default()
    };
    let issues = workspace.validate();
    if !issues.is_empty() {
        return Err(issues.join("; "));
    }
    for folder in FOLDERS {
        std::fs::create_dir_all(dir.join(folder)).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    workspace
        .save(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// Makes the compositions that show a workspace component live (`Composition::component`)
/// what the component is now: its layers, length, background and markers; the variables it
/// has that the project lacks are added. A component the workspace no longer has, or whose
/// document does not read (said once on stderr), leaves its compositions as they are. `true` if anything changed.
pub fn apply_components(
    project: &mut crate::Project,
    w: &Workspace,
    roots: (&Path, Option<&Path>),
) -> bool {
    let mut changed = false;
    let linked: Vec<(crate::CompId, String, String)> = project
        .compositions
        .iter()
        .filter_map(|c| {
            c.component
                .clone()
                .map(|k| (c.id.clone(), c.name.clone(), k))
        })
        .collect();
    for (comp, name, component) in linked {
        let Some(found) = w.components.iter().find(|c| c.id == component) else {
            continue;
        };
        let doc = match read_component(found) {
            Ok(doc) => doc,
            Err(error) => {
                report_unread(&found.id, &error);
                continue;
            }
        };
        if found.packaged {
            let (workspace, destination) = roots;
            let values = project
                .composition(&comp)
                .and_then(|c| c.component_values.clone())
                .unwrap_or_default();
            let mut next = project.clone();
            if crate::component_package::resolve(
                (&mut next, &w.design_system),
                &doc,
                &component,
                &comp,
                &name,
                &values,
                (
                    &crate::component_package::root(workspace, &component),
                    destination,
                ),
            )
            .is_ok()
                && &next != project
            {
                *project = next;
                changed = true;
            }
            continue;
        }
        if project
            .composition(&comp)
            .is_some_and(|c| c.component_values.is_some())
        {
            continue;
        }
        let Ok(fresh) = crate::insertion::linked_composition(&doc, &comp, &name, &component) else {
            continue;
        };
        if let Some(c) = project.composition_mut(&comp)
            && (c.layers != fresh.layers
                || c.duration != fresh.duration
                || c.background != fresh.background
                || c.markers != fresh.markers)
        {
            c.layers = fresh.layers;
            c.duration = fresh.duration;
            c.background = fresh.background;
            c.markers = fresh.markers;
            changed = true;
        }
        for v in &doc.variables {
            if !project.variables.iter().any(|p| p.id == v.id) {
                project.variables.push(v.clone());
                changed = true;
            }
        }
    }
    changed
}

/// A component's document, brought up to this version of motioon, or why it does not read.
pub fn read_component(c: &Component) -> Result<crate::Project, crate::DocError> {
    crate::read_document(&c.doc).map(|(doc, _)| doc)
}

/// A workspace component put into a project: the commands, the precomp layer's id, and what
/// the reply or the editor names.
pub struct ComponentUse {
    pub commands: Vec<crate::command::Command>,
    pub layer: crate::document::LayerId,
    /// A packaged component's instance (the composition showing it); `None` for one linked
    /// by its document.
    pub instance: Option<crate::document::CompId>,
    /// Its document, for its variables and sources.
    pub doc: crate::Project,
}

/// The commands that put workspace component `component` (in workspace folder `workspace`)
/// into composition `comp` of `project` from `start`, live: a packaged one as an instance of
/// its package (media and style resolved against `inherited` and the project's `bundle`), an
/// older one linked by its document. One undo step for whoever runs them.
pub fn use_component(
    project: &crate::Project,
    inherited: &crate::Brand,
    component: &Component,
    (workspace, bundle): (&std::path::Path, &std::path::Path),
    comp: &crate::document::CompId,
    start: crate::time::Time,
) -> Result<ComponentUse, String> {
    let doc = read_component(component).map_err(|e| {
        format!(
            "component '{}' is not a document this app reads ({e})",
            component.id
        )
    })?;
    let name = if component.name.is_empty() {
        component.id.clone()
    } else {
        component.name.clone()
    };
    if component.packaged {
        let id = crate::naming::unique_id(&component.id, |id| {
            project.composition(&id.into()).is_some() || project.find_layer(&id.into()).is_some()
        });
        let instance: crate::document::CompId = id.as_str().into();
        let mut resolved = project.clone();
        crate::component_package::materialize(
            (&mut resolved, inherited),
            &doc,
            &component.id,
            &instance,
            &name,
            &Default::default(),
            (
                &crate::component_package::root(workspace, &component.id),
                bundle,
            ),
        )?;
        let (commands, layer) =
            crate::component_package::insertion(project, resolved, &instance, &name, comp, start)?;
        return Ok(ComponentUse {
            commands,
            layer,
            instance: Some(instance),
            doc,
        });
    }
    let (commands, layer) =
        crate::insertion::insert_component(project, &doc, &component.id, &name, comp, start)?;
    Ok(ComponentUse {
        commands,
        layer,
        instance: None,
        doc,
    })
}

/// Says on stderr, once per component and reason, that a linked component's document does
/// not read and its compositions keep what they showed ([`apply_components`] runs on every
/// edit).
fn report_unread(component: &str, error: &crate::DocError) {
    static REPORTED: std::sync::Mutex<Option<std::collections::HashSet<String>>> =
        std::sync::Mutex::new(None);
    let message = format!(
        "the workspace component '{component}' does not read ({error}); the compositions that show it keep their last copy"
    );
    let mut reported = REPORTED.lock().unwrap_or_else(|e| e.into_inner());
    if reported
        .get_or_insert_with(std::collections::HashSet::new)
        .insert(message.clone())
    {
        eprintln!("motioon: {message}");
    }
}

/// Where a media file taken out of the workspace waits, so undoing that brings it back.
const REMOVED_MEDIA: &str = ".cache/removed-media";

/// What taking a file out of the workspace's media did
/// ([`WorkspaceSession::remove_media`], [`Session::remove_workspace_media`](crate::session::Session::remove_workspace_media)).
#[derive(Debug)]
pub struct MediaRemoved {
    /// It was the logo, which is cleared.
    pub was_logo: bool,
    /// Whether its file was moved out of `media/` (where an undo finds it again); out of the
    /// list either way.
    pub set_aside: std::io::Result<()>,
}

/// Taking `file` out of the workspace's media, as one step: its record gone, and the logo
/// cleared where it was the logo (the second value says so). Projects that use it keep their
/// own copy. The sessions run it and then set the file aside.
pub(crate) fn remove_media(
    w: &Workspace,
    file: &str,
) -> Result<(Vec<WorkspaceCommand>, bool), String> {
    if !w.media.iter().any(|m| m.file == file) {
        let files: Vec<&str> = w.media.iter().map(|m| m.file.as_str()).collect();
        return Err(format!(
            "there is no '{file}' in the workspace's media. Options: {}. Nothing was changed.",
            if files.is_empty() {
                "none".to_string()
            } else {
                files.join(", ")
            }
        ));
    }
    let media = w.media.iter().filter(|m| m.file != file).cloned().collect();
    let mut commands = vec![WorkspaceCommand::SetMedia { media }];
    let mut logo = w.logo.clone();
    let was_logo = logo.file == file || logo.on_dark == file;
    if was_logo {
        if logo.file == file {
            logo.file.clear();
        }
        if logo.on_dark == file {
            logo.on_dark.clear();
        }
        // Before the media: the logo may only name files of the media.
        commands.insert(0, WorkspaceCommand::SetLogo { logo });
    }
    Ok((commands, was_logo))
}

/// Moves a media file taken out of the list out of `media/`, where an undo finds it again.
pub(crate) fn set_media_aside(dir: &Path, file: &str) -> std::io::Result<()> {
    let here = dir.join(crate::bundle::WORKSPACE_MEDIA_DIR).join(file);
    if !here.is_file() {
        return Ok(());
    }
    let aside = dir.join(REMOVED_MEDIA);
    std::fs::create_dir_all(&aside)?;
    std::fs::rename(here, aside.join(file))
}

/// Copies a file into the workspace's `media/` (a name already taken gets "-2"…) and returns
/// the name it has there. What is in it is described with [`WorkspaceCommand::SetMedia`].
pub fn copy_into_media(dir: &Path, src: &Path) -> Result<String, String> {
    let media = dir.join(crate::bundle::WORKSPACE_MEDIA_DIR);
    std::fs::create_dir_all(&media).map_err(|e| format!("{}: {e}", media.display()))?;
    let stem = src
        .file_stem()
        .map(|s| slug(&s.to_string_lossy(), SlugStyle::Name, "untitled"))
        .unwrap_or_else(|| "media".into());
    let ext = src
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let name = crate::bundle::free_file_name(&media, &stem, &ext);
    std::fs::copy(src, media.join(&name)).map_err(|e| format!("{}: {e}", src.display()))?;
    Ok(name)
}

/// The project the workspace's own assistant works in (`.cache/assistant.motioon`): the MCP
/// server always serves a project, and this one is inside the workspace (so the workspace's
/// tools reach it) but not among its projects. Made when first asked for.
pub fn assistant_project(dir: &Path) -> Result<PathBuf, String> {
    let bundle = dir
        .join(CACHE_DIR)
        .join(format!("assistant.{PROJECT_EXTENSION}"));
    if bundle.join(PROJECT_FILE).is_file() {
        return Ok(bundle);
    }
    if !is_workspace(dir) {
        return Err(format!(
            "{} is not a workspace (no {WORKSPACE_FILE})",
            dir.display()
        ));
    }
    let format = crate::document::Format {
        id: "16x9".into(),
        name: String::new(),
        width: 1920,
        height: 1080,
        safe_area: None,
        overrides: Vec::new(),
        enabled: true,
    };
    let project = Project::new(
        "Workspace assistant",
        vec![format],
        Time::from_secs_f64(5.0),
    );
    std::fs::create_dir_all(bundle.join(ASSETS_DIR))
        .map_err(|e| format!("{}: {e}", bundle.display()))?;
    project
        .save(&bundle)
        .map_err(|e| format!("{}: {e}", bundle.display()))?;
    Ok(bundle)
}

/// The projects in a workspace's `projects/` folder, by name.
pub fn projects(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir.join(crate::bundle::PROJECTS_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|e| e == PROJECT_EXTENSION) && p.join(PROJECT_FILE).is_file()
        })
        .collect();
    out.sort();
    out
}

/// Where [`create_project`] puts the project called `name` in the workspace at `dir`:
/// `projects/<name>.motioon`, its name made fit for a folder.
pub fn project_bundle(dir: &Path, name: &str) -> PathBuf {
    dir.join(crate::bundle::PROJECTS_DIR).join(format!(
        "{}.{PROJECT_EXTENSION}",
        slug(name.trim(), SlugStyle::Name, "untitled")
    ))
}

/// Makes an empty project in the workspace's `projects/` folder: the formats given by
/// `FORMAT_PRESETS` id (the first is the main one; `16x9` when none), a main composition of
/// `seconds`, and the storyboard if one is given. Returns the bundle's path.
pub fn create_project(
    dir: &Path,
    name: &str,
    formats: &[String],
    seconds: f64,
    storyboard: &str,
) -> Result<PathBuf, String> {
    if !is_workspace(dir) {
        return Err(format!(
            "{} is not a workspace (no {WORKSPACE_FILE})",
            dir.display()
        ));
    }
    let name = name.trim();
    if name.is_empty() {
        return Err("the project needs a name".into());
    }
    let formats: Vec<String> = if formats.is_empty() {
        vec!["16x9".into()]
    } else {
        formats.to_vec()
    };
    let mut list = Vec::new();
    for id in &formats {
        let Some(preset) = crate::document::FormatPreset::find(id) else {
            return Err(format!(
                "unknown format '{id}'. Options: {}",
                crate::document::FormatPreset::options()
            ));
        };
        list.push(preset.format(id));
    }
    if !(seconds > 0.0 && seconds <= 3600.0) {
        return Err(format!(
            "length {seconds} s is not between 0 and 3600 seconds"
        ));
    }
    let bundle = project_bundle(dir, name);
    if bundle.exists() {
        return Err(format!(
            "there is already a project at {}: pick another name",
            bundle.display()
        ));
    }
    let length = Time::from_millis((seconds * 1000.0).round() as i64);
    let mut project = Project::new(name, list, length);
    project.storyboard = storyboard.to_string();
    std::fs::create_dir_all(bundle.join(ASSETS_DIR))
        .map_err(|e| format!("{}: {e}", bundle.display()))?;
    project
        .save(&bundle)
        .map_err(|e| format!("{}: {e}", bundle.display()))?;
    Ok(bundle)
}

/// A change to a workspace. Applying one returns the command that undoes it.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceCommand {
    /// Replaces the name, links, about, audience and platforms.
    SetInfo {
        info: WorkspaceInfo,
    },
    /// Replaces the design system's colors and type roles.
    SetDesignSystem {
        brand: Brand,
    },
    /// Replaces `guidelines.md`.
    SetGuidelines {
        text: String,
    },
    /// Replaces the motion tokens.
    SetMotion {
        motion: Motion,
    },
    /// Replaces the sound tokens.
    SetSound {
        sound: Sound,
    },
    SetLogo {
        logo: Logo,
    },
    SetCaptions {
        captions: Captions,
    },
    /// Replaces the media list (what is in each file; the files are in `media/`).
    SetMedia {
        media: Vec<MediaItem>,
    },
    /// Replaces the components (and their files).
    SetComponents {
        components: Vec<Component>,
    },
    /// Replaces the skills (and their SKILL.md files).
    SetSkills {
        skills: Vec<Skill>,
    },
    SetGenerators {
        generators: Vec<crate::Generator>,
    },
}

fn apply(workspace: &mut Workspace, command: WorkspaceCommand) -> WorkspaceCommand {
    match command {
        WorkspaceCommand::SetInfo { info } => {
            let old = workspace.info();
            workspace.name = info.name;
            workspace.links = info.links;
            workspace.about = info.about;
            workspace.audience = info.audience;
            workspace.platforms = info.platforms;
            WorkspaceCommand::SetInfo { info: old }
        }
        WorkspaceCommand::SetDesignSystem { brand } => {
            let old = std::mem::replace(&mut workspace.design_system, brand);
            WorkspaceCommand::SetDesignSystem { brand: old }
        }
        WorkspaceCommand::SetGuidelines { text } => {
            let old = std::mem::replace(&mut workspace.guidelines, text);
            WorkspaceCommand::SetGuidelines { text: old }
        }
        WorkspaceCommand::SetMotion { motion } => WorkspaceCommand::SetMotion {
            motion: std::mem::replace(&mut workspace.motion, motion),
        },
        WorkspaceCommand::SetSound { sound } => WorkspaceCommand::SetSound {
            sound: std::mem::replace(&mut workspace.sound, sound),
        },
        WorkspaceCommand::SetLogo { logo } => WorkspaceCommand::SetLogo {
            logo: std::mem::replace(&mut workspace.logo, logo),
        },
        WorkspaceCommand::SetCaptions { captions } => WorkspaceCommand::SetCaptions {
            captions: std::mem::replace(&mut workspace.captions, captions),
        },
        WorkspaceCommand::SetMedia { media } => WorkspaceCommand::SetMedia {
            media: std::mem::replace(&mut workspace.media, media),
        },
        WorkspaceCommand::SetComponents { components } => WorkspaceCommand::SetComponents {
            components: std::mem::replace(&mut workspace.components, components),
        },
        WorkspaceCommand::SetGenerators { generators } => WorkspaceCommand::SetGenerators {
            generators: std::mem::replace(&mut workspace.generators, generators),
        },
        WorkspaceCommand::SetSkills { skills } => WorkspaceCommand::SetSkills {
            skills: std::mem::replace(&mut workspace.skills, skills),
        },
    }
}

/// One undo step: its label and the state before (for undo) or after it (for redo). A
/// workspace document is small, so whole states are kept.
type Step = (String, Workspace);

/// An open workspace: its document, undo history and disk sync, as [`crate::Session`] is for a
/// project.
pub struct WorkspaceSession {
    dir: PathBuf,
    workspace: Workspace,
    undo: Vec<Step>,
    redo: Vec<Step>,
    on_disk: DiskWatch,
    revision: u64,
    save_error: Option<String>,
    /// Why the files changed outside could not be read again, and the file that could not,
    /// until they are read or the workspace is saved over them.
    load_error: Option<(String, PathBuf)>,
}

fn watch(dir: &Path) -> DiskWatch {
    DiskWatch::new(dir.join(WORKSPACE_FILE), dir.join(GUIDELINES_FILE))
}

impl WorkspaceSession {
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, String> {
        let dir = dir.into();
        let workspace = Workspace::load(&dir)?;
        Ok(Self {
            on_disk: watch(&dir),
            dir,
            workspace,
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
            save_error: None,
            load_error: None,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// Incremented on every change, also one from disk.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    /// Why the workspace's files, changed outside, could not be read again: set while the
    /// workspace in memory is not what is on disk because of it.
    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_ref().map(|(e, _)| e.as_str())
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|(l, _)| l.as_str())
    }

    /// Takes `file` out of the workspace's media as one undo step (the logo too, where it was
    /// the logo), then moves its file aside. Projects that use it keep their own copy.
    pub fn remove_media(
        &mut self,
        label: impl Into<String>,
        file: &str,
    ) -> Result<MediaRemoved, String> {
        let (commands, was_logo) = remove_media(&self.workspace, file)?;
        self.execute(label, commands)?;
        Ok(MediaRemoved {
            was_logo,
            set_aside: set_media_aside(&self.dir, file),
        })
    }

    /// Applies the commands as one undo step and saves, or changes nothing and says why.
    pub fn execute(
        &mut self,
        label: impl Into<String>,
        commands: Vec<WorkspaceCommand>,
    ) -> Result<(), String> {
        let mut next = self.workspace.clone();
        for c in commands {
            apply(&mut next, c);
        }
        let issues = next.validate();
        if !issues.is_empty() {
            return Err(format!(
                "the workspace would be invalid: {}. Nothing was changed.",
                issues.join("; ")
            ));
        }
        if next == self.workspace {
            return Ok(());
        }
        self.keep_unreadable_aside()?;
        if let Err(error) = next.save(&self.dir) {
            if let Err(rollback) = self.workspace.save(&self.dir) {
                let message = format!(
                    "could not save {}: {error}; could not restore the previous files: {rollback}",
                    self.dir.display()
                );
                self.save_error = Some(message.clone());
                return Err(message);
            }
            self.on_disk.seen_now();
            self.save_error = None;
            return Err(format!(
                "could not save {}: {error}. The previous workspace was kept.",
                self.dir.display()
            ));
        }
        let before = std::mem::replace(&mut self.workspace, next);
        self.undo.push((label.into(), before));
        self.redo.clear();
        self.revision += 1;
        self.on_disk.seen_now();
        self.save_error = None;
        self.load_error = None;
        Ok(())
    }

    pub fn undo(&mut self) -> Option<String> {
        let (label, before) = self.undo.pop()?;
        let after = std::mem::replace(&mut self.workspace, before);
        self.redo.push((label.clone(), after));
        self.changed();
        Some(label)
    }

    pub fn redo(&mut self) -> Option<String> {
        let (label, after) = self.redo.pop()?;
        let before = std::mem::replace(&mut self.workspace, after);
        self.undo.push((label.clone(), before));
        self.changed();
        Some(label)
    }

    /// Reloads the workspace if its files were changed outside, as one undo step ("External
    /// change"). Returns `true` if it changed.
    pub fn refresh(&mut self) -> Result<bool, String> {
        if self.save_error.is_some() {
            return Ok(false);
        }
        match self.on_disk.poll() {
            OnDisk::Same => return Ok(false),
            OnDisk::Changed => {}
            OnDisk::Missing => {
                self.save_error = Some(format!(
                    "{}/{WORKSPACE_FILE} is missing",
                    self.dir.display()
                ));
                return Ok(false);
            }
        }
        let loaded = Workspace::read(&self.dir).map_err(|(e, file)| {
            self.load_error = Some((e.clone(), file));
            e
        })?;
        self.load_error = None;
        if loaded == self.workspace {
            return Ok(false);
        }
        let before = std::mem::replace(&mut self.workspace, loaded);
        self.undo.push(("External change".into(), before));
        self.redo.clear();
        self.revision += 1;
        Ok(true)
    }

    fn changed(&mut self) {
        self.revision += 1;
        if let Err(e) = self.keep_unreadable_aside() {
            self.save_error = Some(e);
            return;
        }
        self.save_error = self
            .workspace
            .save(&self.dir)
            .err()
            .map(|e| format!("could not save {}: {e}", self.dir.display()));
        if self.save_error.is_none() {
            self.load_error = None;
        }
        self.on_disk.seen_now();
    }

    /// What is on disk could not be read: it may be someone's edit, half done. Before saving
    /// over it, it is kept beside itself (`workspace.unreadable.json`); when it cannot be,
    /// nothing may be written.
    fn keep_unreadable_aside(&mut self) -> Result<(), String> {
        let Some((_, unreadable)) = &self.load_error else {
            return Ok(());
        };
        if !unreadable.exists() {
            return Ok(());
        }
        match crate::bundle::set_aside(unreadable) {
            Ok(aside) => {
                eprintln!(
                    "motioon: {} could not be read; kept as {} and saved over",
                    unreadable.display(),
                    aside.display()
                );
                Ok(())
            }
            Err(e) => Err(format!(
                "could not save: {} could not be read, and could not be kept aside ({e}); \
                 nothing was written over it",
                unreadable.display()
            )),
        }
    }
}

/// A workspace the app has seen (`workspaces.json` in the app's support folder). The folder is
/// the truth; this is only a reminder of where it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnownWorkspace {
    pub path: PathBuf,
    /// Seconds since 1970.
    #[serde(default)]
    pub opened: u64,
}

fn known_file() -> Option<PathBuf> {
    crate::bundle::app_support_dir().map(|d| d.join("workspaces.json"))
}

/// The workspaces the app has seen, the last opened first; none when the app has not seen
/// one yet. A list that cannot be read or parsed is an error, not an empty list.
pub fn known() -> Result<Vec<KnownWorkspace>, String> {
    let Some(file) = known_file() else {
        return Ok(Vec::new());
    };
    let mut list: Vec<KnownWorkspace> = match std::fs::read_to_string(&file) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    list.sort_by_key(|k| std::cmp::Reverse(k.opened));
    Ok(list)
}

/// The list to change. One that cannot be read is not written over: it is kept aside
/// (`workspaces.unreadable.json`) and a new list starts, said on stderr; `None` when it cannot
/// be moved either (then nothing is written).
fn known_to_change() -> Option<Vec<KnownWorkspace>> {
    let e = match known() {
        Ok(list) => return Some(list),
        Err(e) => e,
    };
    let file = known_file()?;
    match crate::bundle::set_aside(&file) {
        Ok(aside) => {
            eprintln!(
                "motioon: the list of workspaces could not be read ({e}); it is kept as {} and a new one starts",
                aside.display()
            );
            Some(Vec::new())
        }
        Err(moved) => {
            eprintln!("motioon: the list of workspaces was not changed: {e} ({moved})");
            None
        }
    }
}

/// Remembers that the workspace at `dir` was opened now.
pub fn remember(dir: &Path) {
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let Some(mut list) = known_to_change() else {
        return;
    };
    list.retain(|k| k.path != dir);
    list.insert(
        0,
        KnownWorkspace {
            path: dir,
            opened: now,
        },
    );
    write_known(&list);
}

/// Takes a workspace off the list (its folder is left alone).
pub fn forget(dir: &Path) {
    // The list may hold the folder by another spelling of its path (/var or /private/var).
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let dir = canon(dir);
    let Some(mut list) = known_to_change() else {
        return;
    };
    list.retain(|k| k.path != dir && canon(&k.path) != dir);
    write_known(&list);
}

/// Writes the list; a failure is said on stderr (the folders stay where they are, only the
/// reminder of them is not kept).
fn write_known(list: &[KnownWorkspace]) {
    let Some(file) = known_file() else { return };
    let Ok(text) = serde_json::to_string_pretty(list) else {
        return;
    };
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| crate::bundle::write_atomic(&file, &text));
    if let Err(e) = written {
        eprintln!(
            "motioon: the list of workspaces was not saved: {}: {e}",
            file.display()
        );
    }
}
