//! The videos made from a project's storyboard without the editor (`motioon-production` makes
//! them): where they are in the project bundle, and their record. Here, below every crate that
//! reads them (mcp lists and deletes versions, the editor shows them), so the layout and the
//! record have one owner.
//!
//! ```text
//! launch.motioon/productions/20261112-153000/
//! ├── production.json   # the record: phase, each format's layout check, what the agent did
//! ├── reviews/          # motion review reports and their evidence; decisions on findings
//! ├── work.motioon/     # the copy of the project the agent works in, while it works
//! └── edit.motioon/     # the edit, published when the agent is done (opens in the editor)
//! ```

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Brand, Format, Project, Time};

/// The folder of a project bundle that holds its productions.
pub const PRODUCTIONS_DIR: &str = "productions";
/// A production's record, in its folder.
pub const RECORD_FILE: &str = "production.json";
/// The published edit of a production, in its folder.
pub const EDIT_BUNDLE: &str = "edit.motioon";
/// The copy of the project the agent works in, in its folder; renamed to [`EDIT_BUNDLE`] when
/// the edit is published.
pub const WORK_BUNDLE: &str = "work.motioon";
/// Motion review reports and their evidence, in a production's folder.
pub const REVIEWS_DIR: &str = "reviews";

/// `<project>/productions`.
pub fn productions_dir(project: &Path) -> PathBuf {
    project.join(PRODUCTIONS_DIR)
}

/// The folder of production `id` of `project`.
pub fn version_dir(project: &Path, id: &str) -> PathBuf {
    productions_dir(project).join(id)
}

/// The edit of the production in `dir`.
pub fn edit_bundle(dir: &Path) -> PathBuf {
    dir.join(EDIT_BUNDLE)
}

/// The work copy of the production in `dir`.
pub fn work_bundle(dir: &Path) -> PathBuf {
    dir.join(WORK_BUNDLE)
}

/// The record of the production in `dir`.
pub fn record_file(dir: &Path) -> PathBuf {
    dir.join(RECORD_FILE)
}

/// The folder of one motion review of the production in `dir` (`"1"`, `"2"`…, or `"manual"`
/// for one asked for on a finished edit).
pub fn review_dir(dir: &Path, name: &str) -> PathBuf {
    dir.join(REVIEWS_DIR).join(name)
}

/// Where a decision on a finding of a motion review is kept, for the report with
/// `fingerprint`. `None` when either is not a 16-digit hex value (they name a file).
pub fn decision_file(dir: &Path, fingerprint: &str, key: &str) -> Option<PathBuf> {
    let valid = |s: &str| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit());
    (valid(fingerprint) && valid(key))
        .then(|| review_dir(dir, "decisions").join(format!("{fingerprint}-{key}.json")))
}

/// What was decided about a finding of a motion review.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Confirmed,
    FalseAlarm,
    Inconclusive,
}

impl Decision {
    pub const ALL: [Decision; 3] = [
        Decision::Confirmed,
        Decision::FalseAlarm,
        Decision::Inconclusive,
    ];

    /// As it is written in the decision's file.
    pub fn id(self) -> &'static str {
        match self {
            Decision::Confirmed => "confirmed",
            Decision::FalseAlarm => "false_alarm",
            Decision::Inconclusive => "inconclusive",
        }
    }
}

/// A decision on a finding with its reason: the file at [`decision_file`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FindingDecision {
    pub decision: Decision,
    pub reason: String,
}

/// The decision kept on `finding` of the report with `fingerprint`, in the production at
/// `dir`; `None` when there is none (or it does not read).
pub fn finding_decision(
    dir: &Path,
    fingerprint: &str,
    finding: &Finding,
) -> Option<FindingDecision> {
    let path = decision_file(dir, fingerprint, &finding.key())?;
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// For a production's folder (`<project>/productions/<id>`): its project and its id.
pub fn production_folder(dir: &Path) -> Option<(PathBuf, String)> {
    let productions = dir.parent()?;
    if productions.file_name()? != PRODUCTIONS_DIR {
        return None;
    }
    Some((
        productions.parent()?.to_path_buf(),
        dir.file_name()?.to_string_lossy().into_owned(),
    ))
}

/// The project a path belongs to: for a production's folder, its edit, its work copy or
/// anything in them, the project bundle it was made from; otherwise the bundle the path is
/// (or, for a file, the folder it is in). Only a project bundle (`.motioon`) counts as the
/// project above a production, so a folder of the person's named "productions" higher up is
/// not taken for one.
pub fn project_of(path: &Path) -> PathBuf {
    let start = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    start
        .ancestors()
        .find_map(|dir| {
            let (project, _) = production_folder(dir)?;
            project
                .extension()
                .is_some_and(|e| e == crate::bundle::PROJECT_EXTENSION)
                .then_some(project)
        })
        .unwrap_or_else(|| start.to_path_buf())
}

/// The project a document belongs to, and the version it is when it is a version's edit
/// (`<project>/productions/<id>/edit.motioon`, or its `project.json`). A work copy is not a
/// version yet: it is its own project until it is published.
pub fn owner(path: &Path) -> (PathBuf, Option<String>) {
    let dir = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    if dir.file_name().is_some_and(|n| n == EDIT_BUNDLE)
        && let Some((project, id)) = dir.parent().and_then(production_folder)
    {
        return (project, Some(id));
    }
    (dir.to_path_buf(), None)
}

/// A production id from a moment (seconds since 1970, UTC): "20261112-153000".
pub fn new_id(secs: u64) -> String {
    let secs = secs as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Civil date from days since 1970 (Howard Hinnant's algorithm).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// When a production was started, read from its id ([`new_id`]; a "-2" after it is ignored).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdTime {
    pub year: u32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

impl IdTime {
    pub fn parse(id: &str) -> Option<IdTime> {
        let b = id.as_bytes();
        if b.len() < 13 || b[8] != b'-' {
            return None;
        }
        let n = |r: std::ops::Range<usize>| id.get(r)?.parse::<u32>().ok();
        Some(IdTime {
            year: n(0..4)?,
            month: n(4..6)?,
            day: n(6..8)?,
            hour: n(9..11)?,
            minute: n(11..13)?,
        })
    }

    /// "13.11 08:59".
    pub fn short(&self) -> String {
        format!(
            "{:02}.{:02} {:02}:{:02}",
            self.day, self.month, self.hour, self.minute
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Preparing,
    Building,
    Reviewing,
    Refining,
    Done,
    Failed,
}

crate::names::named!(all Phase {
    Preparing => "preparing", "Preparing", "copying the project, setting its formats";
    Building => "building", "Building", "the agent is building the edit";
    Reviewing => "reviewing", "Reviewing", "the motion of the edit is reviewed";
    Refining => "refining", "Refining", "the agent repairs what the review found";
    Done => "done", "Done", "the edit is published";
    Failed => "failed", "Failed", "it stopped before the edit was published";
});

/// The formats a production is offered in, by what people post them as: a format preset's id
/// and its label, in the order they are offered.
pub const TARGETS: &[(&str, &str)] = &[
    ("16x9", "YouTube Video"),
    ("9x16", "Instagram Story"),
    ("1x1", "X / Twitter Post"),
];

/// One format of a production.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FormatRecord {
    /// The format's id in the edit.
    pub id: String,
    pub label: String,
    pub width: u32,
    pub height: u32,
    /// What the layout check finds in this format (nothing outside the canvas or the safe
    /// area, no text too small, when it is laid out for its frame), and how many issues.
    #[serde(default)]
    pub layout_issues: usize,
    #[serde(default)]
    pub layout: String,
    /// Values of the edit changed for this format only (its own layout).
    #[serde(default)]
    pub overrides: usize,
    /// The file it was last exported to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exported: Option<PathBuf>,
}

impl FormatRecord {
    /// A format of the edit, not checked yet. Its label is what people post a format of its
    /// size as ([`TARGETS`]: "Instagram Story"), or the format's own name.
    pub fn from_format(format: &Format) -> FormatRecord {
        let label = TARGETS
            .iter()
            .find(|(id, _)| crate::FormatPreset::find(id).is_some_and(|p| p.matches(format)))
            .map_or_else(|| format.name.clone(), |(_, label)| label.to_string());
        FormatRecord {
            id: format.id.0.clone(),
            label,
            width: format.width,
            height: format.height,
            layout_issues: 0,
            layout: String::new(),
            overrides: format.overrides.len(),
            exported: None,
        }
    }
}

/// What the agent did.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AgentRecord {
    pub kind: String,
    pub tool_calls: usize,
    /// Calls the server refused, by title.
    #[serde(default)]
    pub failed_calls: Vec<String>,
    /// Why its turn ended ("EndTurn", "timed out"…).
    #[serde(default)]
    pub stop: String,
    /// What it said at the end.
    #[serde(default)]
    pub reply: String,
    /// The tools it used, in order, by title ("write_storyboard", "apply_ops").
    #[serde(default)]
    pub steps: Vec<String>,
    /// The errors the agent or its adapter reported, as they came (kept here for whoever looks
    /// into a failure; the person is told in plain words).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
    /// How many times a turn cut off by an error was sent again.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub retries: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// `production.json`: the state of a production, written after every step.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub phase: Phase,
    /// Seconds since 1970.
    pub started: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<u64>,
    /// The editable bundle (there once the agent is done).
    pub bundle: PathBuf,
    pub formats: Vec<FormatRecord>,
    #[serde(default)]
    pub agent: AgentRecord,
    #[serde(default)]
    pub motion_review: Option<MotionReview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error("{path}: could not be read: {error}")]
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error("{path}: could not parse: {error}")]
    Parse {
        path: PathBuf,
        error: serde_json::Error,
    },
}

impl Record {
    /// The record of the production in `dir`.
    pub fn load(dir: &Path) -> Result<Record, RecordError> {
        let path = record_file(dir);
        let text = std::fs::read_to_string(&path).map_err(|error| RecordError::Io {
            path: path.clone(),
            error,
        })?;
        serde_json::from_str(&text).map_err(|error| RecordError::Parse { path, error })
    }

    /// Writes the record of the production in `dir` ([`crate::bundle::write_atomic`]).
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::bundle::write_atomic(&record_file(dir), text)
    }
}

/// The productions of a project with their folders, the newest first (by when they started,
/// then by id). A folder without a readable record is not one ([`scan`] says which are not).
pub fn list(project: &Path) -> Vec<(PathBuf, Record)> {
    scan(project).0
}

/// [`list`], with the folders whose record is there but can't be read, and why.
pub fn scan(project: &Path) -> (Vec<(PathBuf, Record)>, Vec<RecordError>) {
    let mut out = Vec::new();
    let mut unreadable = Vec::new();
    let entries = std::fs::read_dir(productions_dir(project));
    for e in entries.into_iter().flatten().flatten() {
        let dir = e.path();
        if !record_file(&dir).exists() {
            continue;
        }
        match Record::load(&dir) {
            Ok(r) => out.push((dir, r)),
            Err(error) => unreadable.push(error),
        }
    }
    out.sort_by(|(a, ra), (b, rb)| {
        rb.started
            .cmp(&ra.started)
            .then_with(|| b.file_name().cmp(&a.file_name()))
    });
    (out, unreadable)
}

/// A candidate problem a motion review found, for an agent or a person to judge.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finding {
    pub kind: String,
    pub format: String,
    pub at: Time,
    pub layers: Vec<String>,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<ReadingEvidence>,
}

impl Finding {
    /// The finding's id: what an agent names it by, and the name of its decision's file.
    pub fn key(&self) -> String {
        let mut h = DefaultHasher::new();
        (&self.kind, &self.format, self.at, &self.layers).hash(&mut h);
        format!("{:016x}", h.finish())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReadingEvidence {
    pub from: Time,
    pub to: Time,
    pub words: usize,
    pub required_seconds: f64,
    pub opacity_threshold: f64,
}

/// A motion review of an edit (computed by mcp's `review_motion`), kept in its record.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MotionReview {
    pub fingerprint: String,
    pub composition: String,
    pub from: Time,
    pub to: Time,
    pub formats: Vec<String>,
    pub findings: Vec<Finding>,
    pub missing: Vec<String>,
    pub samples: Vec<Time>,
    pub editorial: Vec<String>,
    #[serde(default)]
    pub mix: Vec<MixMeasurement>,
}

impl MotionReview {
    /// Whether it reviewed the edit as it is now (nothing changed since).
    pub fn is_current(&self, project: &Project, inherited: &Brand, root: &Path) -> bool {
        self.fingerprint == review_fingerprint(project, inherited, root)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MixMeasurement {
    pub format: String,
    pub integrated_lufs: Option<f64>,
    pub peak_dbfs: Option<f64>,
}

/// What a motion review saw of an edit: the document, its brand, its storyboard and the files
/// it uses (by size and time). `inherited` is the brand kit of the project's workspace: a
/// change to it changes the edit. Stored in the record and compared later; it uses the
/// standard library's hasher, so a toolchain that changes that hasher makes stored reviews
/// read as stale (they are run again).
pub fn review_fingerprint(project: &Project, inherited: &Brand, root: &Path) -> String {
    let mut h = DefaultHasher::new();
    serde_json::to_vec(project).unwrap_or_default().hash(&mut h);
    serde_json::to_vec(&project.effective_brand(inherited))
        .unwrap_or_default()
        .hash(&mut h);
    project.storyboard.hash(&mut h);
    let mut paths: Vec<_> = project.assets.iter().map(|a| root.join(&a.path)).collect();
    if let Ok(files) = std::fs::read_dir(root.join(crate::bundle::SHADERS_DIR)) {
        paths.extend(files.flatten().map(|entry| entry.path()));
    }
    paths.sort();
    for path in paths {
        path.strip_prefix(root).unwrap_or(&path).hash(&mut h);
        if let Ok(meta) = std::fs::metadata(&path) {
            meta.len().hash(&mut h);
            meta.modified().ok().hash(&mut h);
        }
    }
    format!("{:016x}", h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/production-record.json")
    }

    #[test]
    fn a_record_written_before_the_move_reads_and_writes_back_the_same() {
        let text = std::fs::read_to_string(fixture()).unwrap();
        let record: Record = serde_json::from_str(&text).unwrap();
        assert_eq!(record.phase, Phase::Done);
        assert_eq!(record.formats[1].layout_issues, 2);
        assert_eq!(
            record.motion_review.as_ref().unwrap().findings[0]
                .reading
                .as_ref()
                .unwrap()
                .words,
            4
        );
        assert_eq!(serde_json::to_string_pretty(&record).unwrap(), text);
    }

    #[test]
    fn a_short_record_as_tests_and_evals_write_it_reads() {
        let record: Record = serde_json::from_value(serde_json::json!({
            "id": "20261113-090000", "phase": "building", "started": 1,
            "bundle": "/p.motioon/productions/20261113-090000/edit.motioon",
            "formats": [{"id": "9x16", "label": "Instagram Story", "width": 1080, "height": 1920}]
        }))
        .unwrap();
        assert_eq!(record.phase, Phase::Building);
        assert!(record.motion_review.is_none() && record.agent.steps.is_empty());
    }

    #[test]
    fn phases_are_named_as_the_record_writes_them() {
        crate::names::assert_serde(Phase::ALL);
    }

    #[test]
    fn a_saved_record_is_listed_newest_first_with_its_folder() {
        let root = std::env::temp_dir().join(format!("motioon-productions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("a.motioon");
        let text = std::fs::read_to_string(fixture()).unwrap();
        let base: Record = serde_json::from_str(&text).unwrap();
        for (id, started) in [
            ("20261113-090000", 5),
            ("20261113-090000-2", 5),
            ("20261112-090000", 9),
        ] {
            let dir = version_dir(&project, id);
            std::fs::create_dir_all(&dir).unwrap();
            Record {
                id: id.into(),
                started,
                ..base.clone()
            }
            .save(&dir)
            .unwrap();
        }
        std::fs::create_dir_all(version_dir(&project, "not-one")).unwrap();
        let ids: Vec<String> = list(&project).into_iter().map(|(_, r)| r.id).collect();
        assert_eq!(
            ids,
            ["20261112-090000", "20261113-090000-2", "20261113-090000"]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_edit_belongs_to_its_project_as_a_version_and_a_work_copy_only_to_its_project() {
        let project = Path::new("/w/launch.motioon");
        let dir = version_dir(project, "20261113-090000");
        assert_eq!(
            owner(&edit_bundle(&dir)),
            (project.to_path_buf(), Some("20261113-090000".into()))
        );
        assert_eq!(owner(project), (project.to_path_buf(), None));
        assert_eq!(owner(&work_bundle(&dir)), (work_bundle(&dir), None));
        for inside in [dir.clone(), edit_bundle(&dir), work_bundle(&dir)] {
            assert_eq!(project_of(&inside), project, "{}", inside.display());
        }
        assert_eq!(project_of(project), project);
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        assert_eq!(
            project_of(&fixture.join(crate::bundle::PROJECT_FILE)),
            fixture
        );
        // A project folder without the extension still has versions.
        let plain = Path::new("/w/launch");
        let edit = edit_bundle(&version_dir(plain, "20261113-090000"));
        assert_eq!(
            owner(&edit),
            (plain.to_path_buf(), Some("20261113-090000".into()))
        );
        // A folder named "productions" above a project does not make it a production.
        let kept = Path::new("/Users/me/productions/2026/launch.motioon");
        assert_eq!(project_of(kept), kept);
    }

    #[test]
    fn production_ids_read_back_as_the_time_they_were_made() {
        let id = new_id(1_763_024_340);
        assert_eq!(id, "20251113-085900");
        let t = IdTime::parse(&format!("{id}-2")).unwrap();
        assert_eq!(t.short(), "13.11 08:59");
        assert_eq!(t.year, 2025);
        assert!(IdTime::parse("manual").is_none());
    }

    #[test]
    fn a_format_is_labelled_by_what_people_post_it_as_whatever_its_id() {
        for (id, _) in TARGETS {
            assert!(crate::FormatPreset::find(id).is_some(), "{id}");
        }
        let story = crate::FormatPreset::find("9x16").unwrap().format("9x16-2");
        assert_eq!(FormatRecord::from_format(&story).label, "Instagram Story");
        let portrait = crate::FormatPreset::find("4x5").unwrap().format("4x5");
        assert_eq!(FormatRecord::from_format(&portrait).label, "Portrait");
    }
}
