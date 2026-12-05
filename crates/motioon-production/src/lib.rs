//! Making a video without the editor: an agent builds the edit from a project's storyboard in
//! a session of its own (`Session` + the MCP server + an ACP agent, no window), and the edit
//! is published as an editable bundle. Nothing is rendered to a file: the edit is a document
//! the engine plays as it is (the start screen previews it); a format becomes a file only when
//! the person exports it (`export_format`).
//!
//! A production lives in `productions/<id>/` inside the project bundle, with its record
//! (`production.json`); the layout and the record are `motioon_model::productions`'. The
//! agent works in `work.motioon/` there, a copy of the project, which becomes `edit.motioon`
//! when it is done. A new production leaves the earlier ones alone.

pub mod chat;
pub mod conversation;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use conversation::{Agent, Conversation, Wake};
use motioon_agent::{AgentEvent, AgentKind, StopReason};
use motioon_model::productions::{
    self, AgentRecord, FormatRecord, MotionReview, Phase, Record, TARGETS,
};
use motioon_model::{Brand, Command, FormatId, Loaded, Project, Session};

/// What to make.
#[derive(Clone, Debug, Default)]
pub struct Brief {
    /// Preset format ids ("16x9", "9x16", "1x1"): each is laid out for its frame.
    pub formats: Vec<String>,
    /// The media assets to use (`None`: the agent picks; an empty list: no media).
    pub media: Option<Vec<String>>,
    /// Anything else the person said.
    pub notes: String,
}

/// How to make it.
#[derive(Clone, Debug)]
pub struct Options {
    pub agent: AgentKind,
    /// A model of the agent's own (`None`: its default).
    pub model: Option<String>,
    /// How long the agent may work before it is stopped.
    pub timeout: Duration,
    /// A person may answer the agent's questions (`ask_user`) while it works, through
    /// [`Production::questions`] and [`Production::answer`]. Off: it decides alone.
    pub attended: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            agent: AgentKind::Claude,
            model: None,
            timeout: Duration::from_secs(20 * 60),
            attended: false,
        }
    }
}

/// A production running on a thread of its own: its record, read at any time.
#[derive(Clone)]
pub struct Production {
    pub dir: PathBuf,
    record: Arc<Mutex<Record>>,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    /// The agent's questions while it works (attended productions).
    questions: Arc<Mutex<Option<motioon_mcp::Questions>>>,
    activity: Arc<Mutex<Vec<chat::Entry>>>,
    /// Why the record on disk is behind the one here (its last save failed), while it is.
    unsaved: Arc<Mutex<Option<String>>>,
    /// Wakes the work waiting for its agent when it is stopped.
    wake: Wake,
    /// The MCP server its agent works through, once started: what the agent last looked at.
    server: Arc<Mutex<Option<motioon_mcp::MotioonServer>>>,
}

impl Production {
    /// The production as a conversation: the request, what the agent said and did, and how
    /// it ended.
    /// The last picture of the video its agent looked at (a frame, the contact sheet), to show
    /// with the video while it is made.
    pub fn looked(&self) -> Option<motioon_mcp::Looked> {
        self.server
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|s| s.last_looked())
    }

    pub fn activity(&self) -> Vec<chat::Entry> {
        let mut entries = vec![chat::Entry::You("Make the video".into())];
        entries.extend(
            self.activity
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .cloned(),
        );
        if let Some(e) = self
            .unsaved
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            entries.push(chat::Entry::Error(e));
        }
        if self.finished() {
            let record = self.record();
            if record.phase == Phase::Done {
                entries.push(chat::Entry::Agent(
                    "The video is ready to preview and download.".into(),
                ));
            } else if let Some(error) = record.error {
                entries.push(chat::Entry::Error(error));
            }
        }
        entries
    }

    pub fn record(&self) -> Record {
        self.record
            .lock()
            .map(|r| r.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    /// Whether it has finished (done or failed).
    pub fn finished(&self) -> bool {
        self.done.load(Ordering::Relaxed)
    }

    /// Stops it: the agent is cancelled.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.wake.wake();
    }

    /// What the agent is waiting to be told, while it works.
    pub fn questions(&self) -> Vec<motioon_mcp::Question> {
        self.questions
            .lock()
            .ok()
            .and_then(|q| q.as_ref().map(|q| q.waiting()))
            .unwrap_or_default()
    }

    /// Answers one of its questions with a choice's label or the person's own words.
    pub fn answer(&self, id: u64, text: &str) {
        if let Some(q) = self.questions.lock().ok().and_then(|q| q.clone()) {
            q.answer_text(id, text);
        }
    }

    /// Changes the record and writes it. A failed write does not stop the work: the record
    /// here stays current, and the activity says the one on disk is behind until a write
    /// succeeds.
    fn update(&self, f: impl FnOnce(&mut Record)) {
        let mut r = self.record.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut r);
        *self.unsaved.lock().unwrap_or_else(|e| e.into_inner()) = r
            .save(&self.dir)
            .err()
            .map(|e| format!("The record of this video could not be saved: {e}"));
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Starts making `brief` from the project at `project` (a bundle). Returns at once; the work
/// goes on on a thread of its own, and its record is in `productions/<id>/production.json`.
pub fn start(project: &Path, brief: Brief, options: Options) -> Result<Production> {
    if !motioon_model::project_file(project).is_file() {
        bail!("{} is not a project", project.display());
    }
    check_formats(&brief.formats)?;
    let id = motioon_model::naming::unique_id(&productions::new_id(now()), |id| {
        productions::version_dir(project, id).exists()
    });
    let dir = productions::version_dir(project, &id);
    std::fs::create_dir_all(&dir)?;
    let record = Record {
        id: dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or(id),
        phase: Phase::Preparing,
        started: now(),
        finished: None,
        bundle: productions::edit_bundle(&dir),
        formats: Vec::new(),
        agent: AgentRecord {
            kind: options.agent.id().into(),
            ..Default::default()
        },
        error: None,
        motion_review: None,
    };
    record.save(&dir)?;
    let production = Production {
        dir,
        record: Arc::new(Mutex::new(record)),
        cancel: Arc::new(AtomicBool::new(false)),
        done: Arc::new(AtomicBool::new(false)),
        questions: Default::default(),
        activity: Default::default(),
        unsaved: Default::default(),
        wake: Wake::default(),
        server: Default::default(),
    };
    let me = production.clone();
    let source = project.to_path_buf();
    std::thread::spawn(move || {
        if let Err(e) = run(&me, &source, &brief, &options) {
            me.update(|r| {
                r.phase = Phase::Failed;
                r.error = Some(format!("{e:#}"));
                r.finished = Some(now());
            });
        }
        me.done.store(true, Ordering::Relaxed);
    });
    Ok(production)
}

fn set_storyboard_duration(session: &mut Session) -> Result<()> {
    let project = session.project();
    let duration = motioon_model::storyboard::scenes(&project.storyboard)
        .into_iter()
        .map(|scene| scene.length)
        .try_fold(motioon_model::Time::ZERO, |total, length| {
            length.map(|length| total + length)
        });
    if let (Some(duration), Some(comp)) = (duration, project.main_composition())
        && duration > motioon_model::Time::ZERO
        && duration != comp.duration
    {
        let command = motioon_model::Command::SetCompValue {
            comp: comp.id.clone(),
            path: "duration".into(),
            value: serde_json::to_value(duration)?,
        };
        session.execute("Set storyboard duration", vec![command])?;
    }
    Ok(())
}

fn run(p: &Production, source: &Path, brief: &Brief, options: &Options) -> Result<()> {
    let deadline = Instant::now() + options.timeout;
    let work = productions::work_bundle(&p.dir);
    motioon_model::bundle::copy_project(source, &work).context("copying the project")?;
    let session = Arc::new(Mutex::new(Session::open(&work)?));
    set_storyboard_duration(&mut session.lock().unwrap_or_else(|e| e.into_inner()))?;
    let ids = set_formats(&session, &brief.formats)?;
    // While it is made, the version has the formats asked for; once made, those its edit has.
    let (briefed, project) = {
        let s = session.lock().unwrap_or_else(|e| e.into_inner());
        let briefed: Vec<FormatRecord> = ids
            .iter()
            .filter_map(|id| s.project().format(id).map(FormatRecord::from_format))
            .collect();
        (briefed, s.project().clone())
    };
    p.update(|r| {
        r.formats = briefed.clone();
        r.phase = Phase::Building;
    });
    let prompt = prompt(&project, brief, &briefed, options.attended);
    let outcome = build(p, &session, &prompt, options, deadline)?;
    if p.cancel.load(Ordering::Relaxed) {
        bail!("{STOPPED}");
    }
    // Out of time with something built, the agent was still building or refining it: what it
    // made is published, reviewed as it is, rather than thrown away with twenty minutes of
    // work. The review's note says it ran out of time.
    let late = matches!(outcome, Outcome::TimedOut)
        && built(session.lock().unwrap_or_else(|e| e.into_inner()).project());
    if late {
        p.update(|r| r.phase = Phase::Reviewing);
        let report = review_now(&session, &p.dir, LATE_REVIEW, Some(LATE), || {
            p.cancel.load(Ordering::Relaxed)
        })?;
        p.update(|r| r.motion_review = Some(report));
    } else if let Some(why) = unfinished(&outcome, &p.record().agent.errors) {
        bail!("{why}");
    }
    // The edit is published once the session is closed (every change is on disk by then).
    {
        let s = session.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = s.save_error() {
            bail!("the edit could not be saved: {e}");
        }
    }
    drop(session);
    // Each format's layout, judged from where the layers are (nothing is rendered).
    let loaded = Loaded::open(&work)?;
    let (project, inherited) = (&loaded.project, loaded.inherited());
    verify_motion_review(p.record().motion_review.as_ref(), project, inherited, &work)?;
    // Every briefed format is in the version: one the agent turned off would be left out of
    // it without a word.
    for f in &briefed {
        match project.format(&f.id.as_str().into()) {
            None => bail!("the edit has no format '{}'", f.id),
            Some(format) if !format.enabled => {
                bail!("the edit's format '{}' was turned off", f.id)
            }
            Some(_) => {}
        }
    }
    let formats = format_records(project, inherited, &work, &p.record().formats)?;
    if p.cancel.load(Ordering::Relaxed) {
        bail!("{STOPPED}");
    }
    // Past the deadline here, the edit is still published: the agent's turns are over and the
    // edit passed its review and checks, so the time went to waiting (a Keychain prompt, a
    // slow service), and throwing the verified video away would lose all of it.
    let bundle = productions::edit_bundle(&p.dir);
    std::fs::rename(&work, &bundle).context("publishing the edit")?;
    p.update(|r| {
        r.formats = formats;
        r.phase = Phase::Done;
        r.finished = Some(now());
    });
    Ok(())
}

fn verify_motion_review(
    report: Option<&MotionReview>,
    project: &Project,
    inherited: &Brand,
    bundle: &Path,
) -> Result<()> {
    let report = report.context("motion review did not complete; the edit was not published")?;
    if !report.is_current(project, inherited, bundle) {
        bail!("the edit changed after its motion review; the edit was not published");
    }
    Ok(())
}

/// What a production stopped by the person says.
pub const STOPPED: &str = "You stopped it before the video was done. Make a new version from the storyboard when it is ready.";

/// How many times a turn the agent's service cut off with an error (or an agent that quit) is
/// sent again before the production gives up: the first time to the same agent, then to a new
/// one on the same project. What was built stays, since it is in the project.
const RETRIES: usize = 2;

/// How many motion reviews are followed by a round of repairs; the review after the last one
/// asks only for an editorial assessment.
const REPAIR_ROUNDS: usize = 2;

/// How many of a motion review's findings the agent is asked to repair in a round.
const REPAIR_TARGETS: usize = 3;

/// The director's pass: the last repair round, where the agent judges the video as the person
/// who scrolls past it would, in each format, and fixes what would make them scroll on. What
/// a person used to ask for after watching a made video.
const DIRECTOR: &str = "Director's pass. Watch the film as a creative director who makes launch films for a living would, then as the person who scrolls past it on a phone, in every format (render_frame full size, render_transitions, the evidence below). Hold it against the amateur tells of get_docs topic \"craft\":\n\
- Two shots in a row of the same kind (the same layout, a headline beside a panel again), or one ground for the whole film.\n\
- A frame where nothing fills it or runs off it: medium-sized type, the product as a small floating panel, text too small to read on a phone.\n\
- A shot where the camera and the big things hold still while a detail ticks (a cursor, a counter).\n\
- A cut that matches nothing across it, a gap or a fade between shots.\n\
- One intensity throughout: no pattern set up and broken, no stillness before the reveal, an end no calmer than the middle.\n\
- A beat too fast to follow: a line gone before it can be read (its words / 3 seconds), a reveal with no beat before or after it. Lengthen what is read or lands, and cut what is only on its way.\n\
- The first frame not worth stopping for; the product or the brand not clear in the first shot.\n\
- The end: the mark and the action not the biggest things in the frame, a small pill under a tagline, or an end card that does not move.\n\
- A card or panel that lands empty or half-faded and fills afterwards: it reads as a page loading.\n\
- A vertical or square format that is the wide film shrunk or cropped: words that no longer fill the height, a product too small, text under the platform's UI.\n\
- An event without its sound, or a mix far from -14 LUFS (audio_loudness, normalize_loudness).\n\
- Anything the storyboard's direction promises that the film does not do.\n\
Name the three that make it look most amateur, fix them properly (a different shot, a crop into the product, a camera move, a new ground: not a nudge of the same frame), check each fix on the frame that showed it, and say what you changed and what is left. Keep the idea, the storyboard and the supplied media; do not redo the whole film.";

/// Sent before the request again after a turn was cut off: the agent goes on from what is in
/// the project rather than building it a second time.
const RESUME: &str = "Your previous turn was cut off by an error of the agent service (not by anything in the project). What you already did is in the project: look at it (get_overview) before going on, keep what is placed, and do only what is left of the request below. The request was:";

/// How the agent's work on a production ended, written to `AgentRecord::stop` by its name (the
/// agent's stop reason, "EndTurn", or the production's own, "timed out").
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    /// The agent's last turn ended, for this reason.
    Turn(StopReason),
    /// The person stopped it.
    Stopped,
    TimedOut,
    /// The agent's process quit, more often than it is restarted.
    AgentExited,
    /// The motion review could not be made.
    ReviewFailed,
    /// The final assessment, asked not to edit, changed the document after its review.
    AssessmentEdited,
}

impl Outcome {
    fn name(&self) -> &str {
        match self {
            Outcome::Turn(reason) => reason.name(),
            Outcome::Stopped => "stopped",
            Outcome::TimedOut => "timed out",
            Outcome::AgentExited => "agent exited",
            Outcome::ReviewFailed => "motion review failed",
            Outcome::AssessmentEdited => "final assessment edited the project",
        }
    }
}

/// Why the agent's turn did not make a video, if it did not: only a turn the agent ended
/// itself is one. A turn cut off (an error, the agent gone, out of time) is half a video, and
/// is not published as made. The person reads this, so it says what happened in plain words;
/// the agent's own error text stays in the record (`errors`, `AgentRecord::errors`).
fn unfinished(outcome: &Outcome, errors: &[String]) -> Option<String> {
    let why = match outcome {
        Outcome::Turn(StopReason::EndTurn) => return None,
        Outcome::Turn(StopReason::Error) => format!(
            "The agent's service kept failing ({} tries), so the video was not finished",
            RETRIES + 1
        ),
        Outcome::ReviewFailed => {
            return Some(
                errors
                    .last()
                    .map(|e| format!("Motion review failed: {e}"))
                    .unwrap_or_else(|| {
                        "Motion review failed before the edit could be published.".into()
                    }),
            );
        }
        Outcome::TimedOut => "The agent ran out of time before the video was done".into(),
        Outcome::AgentExited => format!(
            "The agent kept stopping ({} tries), so the video was not finished",
            RETRIES + 1
        ),
        Outcome::Turn(StopReason::MaxTokens | StopReason::MaxTurnRequests) => {
            "The agent reached its limit before the video was done".into()
        }
        Outcome::Turn(StopReason::Refusal) => {
            "The agent refused to go on before the video was done".into()
        }
        _ => format!(
            "The agent stopped ({}) before the video was done",
            outcome.name()
        ),
    };
    Some(format!("{why}. Make a new version from the storyboard."))
}

/// Reads a made video's edit again after it was changed (in the editor, or by an agent on the
/// result screen): its formats as they are now (one added shows; one turned off goes), each
/// one's layout checked again, what was exported kept. Returns the record as saved.
pub fn refresh(dir: &Path) -> Result<Record> {
    let mut record = Record::load(dir)?;
    let bundle = productions::edit_bundle(dir);
    let loaded = Loaded::open(&bundle)?;
    record.formats = format_records(
        &loaded.project,
        loaded.inherited(),
        &bundle,
        &record.formats,
    )?;
    record.save(dir)?;
    Ok(record)
}

/// The formats a made version has: every format its edit has turned on, the main one too, in
/// the edit's order, each with its layout checked and what `previous` says was exported.
fn format_records(
    project: &Project,
    inherited: &Brand,
    bundle: &Path,
    previous: &[FormatRecord],
) -> Result<Vec<FormatRecord>> {
    let mut formats = Vec::new();
    for f in project.formats.iter().filter(|f| f.enabled) {
        let (issues, report) = layout(project, inherited, bundle, f)?;
        let exported = previous
            .iter()
            .find(|r| r.id == f.id.0)
            .and_then(|r| r.exported.clone());
        formats.push(FormatRecord {
            layout_issues: issues,
            layout: report,
            exported,
            ..FormatRecord::from_format(f)
        });
    }
    Ok(formats)
}

/// Recheck a finished edit without changing its document.
pub fn review_version(dir: &Path) -> Result<()> {
    let mut record = Record::load(dir)?;
    if record.phase != Phase::Done {
        bail!("wait for the edit to finish before reviewing it again");
    }
    let bundle = productions::edit_bundle(dir);
    let session = Arc::new(Mutex::new(Session::open(&bundle)?));
    let report = review_now(&session, dir, "manual", None, || false)?;
    drop(session);
    let loaded = Loaded::open(&bundle)?;
    if !report.is_current(&loaded.project, loaded.inherited(), &bundle) {
        bail!("the edit changed during review; review it again");
    }
    record = Record::load(dir)?;
    record.motion_review = Some(report);
    record.save(dir)?;
    Ok(())
}

/// What the review of an edit the agent ran out of time on says, for whoever opens it.
const LATE: &str = "The agent ran out of time while it was still working on this edit: it is published as it was then, and this review is of that.";

/// Whether the agent has put anything in the video: its main composition has layers.
fn built(project: &Project) -> bool {
    project
        .main_composition()
        .is_some_and(|c| !c.layers.is_empty())
}

/// The name of the review made of an edit the agent ran out of time on.
const LATE_REVIEW: &str = "final";

/// Publishes what a production that failed had made: the agent's work copy, once it has
/// anything in it (a production that ran out of time before this fix threw it away). It is
/// reviewed as it is. Returns the record as saved.
pub fn recover(dir: &Path) -> Result<Record> {
    let mut record = Record::load(dir)?;
    if record.phase != Phase::Failed {
        bail!(
            "only a failed version is recovered; this one is {:?}",
            record.phase
        );
    }
    let work = productions::work_bundle(dir);
    if !work.join("project.json").exists() || !built(&Loaded::open(&work)?.project) {
        bail!("nothing to recover: the agent had not put anything in the video yet");
    }
    let session = Arc::new(Mutex::new(Session::open(&work)?));
    let report = review_now(&session, dir, LATE_REVIEW, Some(LATE), || false)?;
    drop(session);
    let bundle = productions::edit_bundle(dir);
    std::fs::rename(&work, &bundle).context("publishing the edit")?;
    let loaded = Loaded::open(&bundle)?;
    record.formats = format_records(
        &loaded.project,
        loaded.inherited(),
        &bundle,
        &record.formats,
    )?;
    record.motion_review = Some(report);
    record.phase = Phase::Done;
    record.error = None;
    record.save(dir)?;
    Ok(record)
}

/// A motion review of the document in `session`, kept as `reviews/<name>/`, with `note`
/// added to its editorial assessment. It gives up after 90 s, or when `stop` says so.
fn review_now(
    session: &Arc<Mutex<Session>>,
    dir: &Path,
    name: &str,
    note: Option<&str>,
    stop: impl Fn() -> bool,
) -> Result<MotionReview> {
    let deadline = Instant::now() + Duration::from_secs(90);
    let (mut report, evidence) = motioon_mcp::MotioonServer::shared(session.clone())
        .motion_review(Default::default(), || stop() || Instant::now() >= deadline)
        .map_err(anyhow::Error::msg)?;
    if let Some(note) = note {
        report.editorial.push(note.to_string());
    }
    store_review(dir, name, &report, &evidence)?;
    Ok(report)
}

/// A video is made in one or more of the formats it is offered in ([`TARGETS`]); a brief
/// with none, or with another, is refused with them.
fn check_formats(presets: &[String]) -> Result<()> {
    let options = || {
        TARGETS
            .iter()
            .map(|(id, l)| format!("{id} ({l})"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if presets.is_empty() {
        bail!("choose at least one format. Options: {}", options());
    }
    if let Some(id) = presets
        .iter()
        .find(|id| !TARGETS.iter().any(|(target, _)| target == id))
    {
        bail!("unknown format '{id}'. Options: {}", options());
    }
    Ok(())
}

/// Makes the project have the formats of the brief, turned on, and the others off (the main
/// one stays), as one undo step. Returns each preset's format id in the project, in the
/// brief's order.
pub fn set_formats(session: &Arc<Mutex<Session>>, presets: &[String]) -> Result<Vec<FormatId>> {
    check_formats(presets)?;
    let mut s = session.lock().unwrap_or_else(|e| e.into_inner());
    let project = s.project().clone();
    let mut commands = Vec::new();
    let mut ids = Vec::new();
    for preset in presets {
        let p = motioon_model::FormatPreset::find(preset)
            .with_context(|| format!("unknown format '{preset}'"))?;
        match project.add_sized_format(p.width, p.height, Some(p)) {
            motioon_model::SizedFormat::Present(id) => ids.push(id),
            motioon_model::SizedFormat::Add {
                format,
                commands: c,
                ..
            } => {
                commands.extend(c);
                ids.push(format);
            }
        }
    }
    for f in &project.formats {
        if f.enabled && !project.is_main_format(&f.id) && !ids.contains(&f.id) {
            commands.push(Command::SetFormatValue {
                format: f.id.clone(),
                path: "enabled".into(),
                value: serde_json::Value::Bool(false),
            });
        }
    }
    if !commands.is_empty() {
        s.execute("Production: formats", commands)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
    }
    Ok(ids)
}

/// What the agent is asked: the storyboard is in the project; the formats, the media and the
/// rule that no one is there to answer questions are said here.
fn prompt(project: &Project, brief: &Brief, formats: &[FormatRecord], attended: bool) -> String {
    let formats: Vec<String> = formats
        .iter()
        .map(|f| format!("{} ({}, {}×{})", f.id, f.label, f.width, f.height))
        .collect();
    let media: Vec<String> = project
        .assets
        .iter()
        .filter(|a| {
            a.kind != motioon_model::AssetKind::Font
                && brief.media.as_ref().map_or_else(
                    || {
                        !project
                            .references
                            .iter()
                            .any(|reference| reference.asset == a.id)
                    },
                    |ids| ids.contains(&a.id.0),
                )
        })
        // Ids and names as they are: the agent quotes them back.
        .map(|a| {
            format!(
                "{} ({}, \"{}\", {}×{})",
                a.id,
                a.kind.id(),
                a.name,
                a.width,
                a.height
            )
        })
        .collect();
    let mut out = format!(
        "Make this video from its storyboard, in these formats: {}.\n",
        formats.join(", ")
    );
    // A project started from the brand alone has no storyboard yet: the agent writes one
    // first, at the length the project was made with, rather than building with no plan.
    if motioon_model::storyboard::scenes(&project.storyboard).is_empty() {
        let seconds = project
            .main_composition()
            .map_or(0.0, |c| c.duration.as_secs_f64());
        out.push_str(&format!(
            "There is no storyboard yet: write one first with write_storyboard ({seconds:.0} s in all, from the workspace's brand, guidelines and what the product is), then build it.\n"
        ));
    }
    out.push_str(if attended {
        "The person is in the app: ask_user for what you cannot decide (a choice the storyboard does not settle), with short choices; decide everything else yourself.\n"
    } else {
        "No one is watching: do not ask questions (ask_user has no one to answer), decide yourself and say at the end what you decided.\n"
    });
    if brief.media.as_ref().is_some_and(|ids| ids.is_empty()) {
        out.push_str("Media to use: none. Do not use project media in this video.\n");
    } else if !media.is_empty() {
        out.push_str(&format!(
            "Media to use, already in the project: {}.\n",
            media.join("; ")
        ));
    }
    if !project.references.is_empty() {
        out.push_str("Use list_references and inspect_reference to study the supplied visual references. Record visual observations in the storyboard brief; cite source sample times for motion. References are guidance, not footage unless explicitly selected.\n");
    }
    if !brief.notes.trim().is_empty() {
        out.push_str(&format!("The person also said: {}\n", brief.notes.trim()));
    }
    let direction = motioon_model::storyboard::direction(&project.storyboard);
    if direction.is_empty() {
        out.push_str("The brief states no direction. Before building, decide one and write it into the brief with edit_storyboard: Idea (the device the whole film hangs on; write five, keep the one that works in its plainest form), Look (the grounds it moves through, type at two sizes far apart), Rhythm (tempo, shot length, longest hold, the pattern it sets up and where it breaks it) and Banned (get_docs topic \"craft\"). Find the idea in this product, not in the examples of get_docs.\n");
    } else {
        out.push_str(&format!(
            "The direction, which every scene is built to (it wins over habits and presets):\n{}\n",
            direction.lines()
        ));
    }
    if let Some(skill) = motioon_model::storyboard::skill(&project.storyboard) {
        out.push_str(&format!("The storyboard follows the workspace's skill '{skill}': read it with get_skill first and keep to it while building.\n"));
    }
    out.push_str(
        "Steps:\n\
         1. Read: get_overview, get_storyboard, get_docs topic \"craft\", and in a workspace get_workspace, get_guidelines and get_design_system (bind colors and fonts to it).\n\
         2. Plan before any layer. First the idea: it must work in its plainest form (told in two sentences, or as plain text and grey boxes); if it only works polished, find a better one. Then the shape: the pattern the film sets up and the moment it breaks it, and each beat's start and length, long enough to read (a line at least its words / 3 seconds) and with a beat before and after the reveal. Then the shots: each scene's Visual line opens with its shots (Type, Macro, Fly-through, Wall, Hero, Split, Data, Field), six to ten for 15 s, never one kind twice in a row, at least one Type and one Macro or Fly-through of the real product; the grounds change with the shots; each cut matches something across it. Name the amateur tells (get_docs topic \"craft\") your plan risks and change the plan; write it with edit_storyboard.\n\
         3. Build shot by shot in the main composition and place each scene with the set_scene operation. Build each shot's settled frame first and look at it full size (render_frame): the subject fills the frame or runs off it, type at two sizes far apart, the product cropped big enough to read. Then move it: the camera on every shot (the camera operation), entrances chosen by what each thing is, cuts on the beat, sound on every event (generate_sfx).\n\
         4. Watch it (render_contact_sheet, render_transitions) against the tells and run check_craft; fix what makes it look assembled.\n\
         5. Lay out every format, not only the main one (a vertical frame needs its own framing, see get_docs), and run check_layout for each.\n\
         6. Run check_storyboard and fix what does not match.\n\
         Do not export: the person previews the edit and exports the formats they want.",
    );
    out
}

/// Runs the agent on the session until its turn ends.
fn build(
    p: &Production,
    session: &Arc<Mutex<Session>>,
    prompt: &str,
    options: &Options,
    deadline: Instant,
) -> Result<Outcome> {
    let mut conversation =
        Conversation::start(session.clone(), options.agent, None)?.woken_by(p.wake.clone());
    conversation.set_model(options.model.clone());
    *p.server.lock().unwrap_or_else(|e| e.into_inner()) = Some(conversation.server().clone());
    if options.attended {
        conversation.questions().attend();
        if let Ok(mut q) = p.questions.lock() {
            *q = Some(conversation.questions().clone());
        }
    }
    drive(p, &mut conversation, prompt, deadline)
}

/// Drives the agent through the build, the motion reviews and the repairs, until its last
/// turn ends, and says how it ended. An agent cut off by an error is replaced by a new one
/// (`RETRIES`). What the agent does is written to the production's record as it happens.
fn drive<A: Agent>(
    p: &Production,
    conversation: &mut Conversation<A>,
    prompt: &str,
    deadline: Instant,
) -> Result<Outcome> {
    let session = conversation.session().clone();
    // The last request sent, sent again after a turn cut off by an error.
    let mut last: (String, Vec<motioon_agent::PromptImage>) = (prompt.to_string(), Vec::new());
    let mut retries = 0;
    let mut repair_round = 0;
    let mut review_number = 0;
    let mut reviewed: Option<MotionReview> = None;
    // How many tool calls the record on disk says.
    let mut recorded_calls = 0;
    // What the agent said since the last motion review was sent: its editorial assessment.
    let mut since_review = String::new();
    // What it said that the record on disk does not have yet: written at the next event that
    // is not more words, not after every chunk (each write is the whole record).
    let mut unsaved = String::new();
    conversation.request("AI: production", prompt, Vec::new());
    let outcome = 'turn: loop {
        if let Some(ev) = conversation.next(deadline) {
            chat::Entry::take_in(
                &mut p.activity.lock().unwrap_or_else(|e| e.into_inner()),
                &ev,
            );
            if !matches!(ev, AgentEvent::MessageChunk(_)) && !unsaved.is_empty() {
                let said = std::mem::take(&mut unsaved);
                p.update(|r| r.agent.reply.push_str(&said));
            }
            match ev {
                AgentEvent::MessageChunk(t) => {
                    since_review.push_str(&t);
                    unsaved.push_str(&t);
                }
                // A turn the agent's service cut off (an adapter error, the process gone) is
                // sent again: what was built is in the project, so the agent goes on from there.
                // First to the same agent; then to a new one, in case that one is stuck.
                AgentEvent::TurnEnded {
                    stop: StopReason::Error,
                } if retries < RETRIES
                    && !p.cancel.load(Ordering::Relaxed)
                    && Instant::now() < deadline =>
                {
                    retries += 1;
                    p.update(|r| r.agent.retries = retries);
                    if retries > 1 {
                        conversation.restart();
                    }
                    conversation.send(format!("{RESUME}\n\n{}", last.0), last.1.clone());
                }
                AgentEvent::Exited
                    if retries < RETRIES
                        && !p.cancel.load(Ordering::Relaxed)
                        && Instant::now() < deadline =>
                {
                    retries += 1;
                    p.update(|r| r.agent.retries = retries);
                    // A new agent takes over: the undo step of the request is still open.
                    conversation.restart();
                    conversation.send(format!("{RESUME}\n\n{}", last.0), last.1.clone());
                }
                AgentEvent::TurnEnded { stop } => {
                    if stop != StopReason::EndTurn {
                        break 'turn Outcome::Turn(stop);
                    }
                    conversation.end_group();
                    if review_number > repair_round {
                        if let Some(report) = reviewed.as_mut() {
                            let current = {
                                let s = session.lock().unwrap_or_else(|e| e.into_inner());
                                report.is_current(s.project(), s.inherited(), s.path())
                            };
                            if !current {
                                break 'turn Outcome::AssessmentEdited;
                            }
                            let editorial = since_review.trim();
                            if !editorial.is_empty() {
                                report.editorial.push(editorial.to_string());
                            }
                            p.update(|r| r.motion_review = Some(report.clone()));
                            store_review(&p.dir, &review_number.to_string(), report, &[])?;
                        }
                        break 'turn Outcome::Turn(stop);
                    }
                    p.update(|r| r.phase = Phase::Reviewing);
                    let report = conversation.server().motion_review(Default::default(), || {
                        p.cancel.load(Ordering::Relaxed) || Instant::now() >= deadline
                    });
                    let (report, evidence) = match report {
                        Ok(value) => value,
                        Err(_) if p.cancel.load(Ordering::Relaxed) => break 'turn Outcome::Stopped,
                        Err(_) if Instant::now() >= deadline => break 'turn Outcome::TimedOut,
                        Err(e) => {
                            p.update(|r| r.agent.errors.push(e.to_string()));
                            break 'turn Outcome::ReviewFailed;
                        }
                    };
                    review_number += 1;
                    let files =
                        store_review(&p.dir, &review_number.to_string(), &report, &evidence)?;
                    let mut pictures = Vec::new();
                    let mut labels = Vec::new();
                    for ((label, ..), path) in evidence.into_iter().zip(files) {
                        labels.push(label);
                        pictures.push(motioon_agent::PromptImage {
                            mime: "image/png".into(),
                            data: std::fs::read(path)?,
                        });
                    }
                    p.update(|r| r.motion_review = Some(report.clone()));
                    let mut priority: Vec<_> =
                        report.findings.iter().take(REPAIR_TARGETS).collect();
                    // A video that is correct but lifeless is not done: one target at least is
                    // about craft when the review found any.
                    let craft =
                        |f: &&motioon_model::productions::Finding| f.kind.starts_with("craft_");
                    if !priority.iter().any(craft)
                        && let Some(first) = report.findings.iter().find(craft)
                    {
                        priority.pop();
                        priority.push(first);
                    }
                    let technical = serde_json::to_string(&report)?;
                    let targets = serde_json::to_string(&priority)?;
                    let same = reviewed
                        .as_ref()
                        .is_some_and(|previous| previous.fingerprint == report.fingerprint);
                    // A repair is a request of its own (one undo step); the final assessment
                    // changes nothing. The last repair round is the director's pass: the
                    // agent judges the video as its viewer would and fixes what it finds, so
                    // what it would otherwise only list in the assessment gets done. It runs
                    // even when the round before changed nothing.
                    let director = repair_round + 1 == REPAIR_ROUNDS;
                    let (repair, instruction) = if repair_round < REPAIR_ROUNDS
                        && (!same || director)
                    {
                        repair_round += 1;
                        p.update(|r| r.phase = Phase::Refining);
                        let label = if director {
                            "AI: director's pass".to_string()
                        } else {
                            format!("AI: motion repair {repair_round}")
                        };
                        (
                            Some(label),
                            if director {
                                format!(
                                    "{DIRECTOR}\nFix the listed repair targets too, if there are any."
                                )
                            } else {
                                format!(
                                    "Inspect the evidence. Fix only confirmed issues from the {REPAIR_TARGETS} listed repair targets; if there are fewer than {REPAIR_TARGETS}, use the remaining slots for clearly evidenced editorial issues. A craft_ target is about whether the video feels directed (a frozen stretch, a static frame, a move that stops dead or jolts out of a hold, one entrance everywhere, a banned move): fix it in the spirit of the brief's direction unless the direction asks for exactly that, and say so if it does. Watch for the generic fix: a fade added to fill a gap is the problem again. Preserve the brief, supplied assets, intentional cuts and overlaps. Say what you changed and what remains. If nothing warrants repair, leave the edit unchanged."
                                )
                            },
                        )
                    } else {
                        (None, "Give an editorial assessment of unresolved issues. Do not edit the document in this final assessment.".to_string())
                    };
                    reviewed = Some(report);
                    // A line between the turns, for whoever reads the record.
                    p.update(|r| r.agent.reply.push_str("\n[Motion review]\n"));
                    since_review.clear();
                    last = (
                        format!(
                            "{instruction}\nTechnical observations (candidates are not confirmed defects): {technical}\nRepair targets: {targets}\nImages in order: {}",
                            labels.join("; ")
                        ),
                        pictures,
                    );
                    match repair {
                        Some(label) => conversation.request(label, last.0.clone(), last.1.clone()),
                        None => conversation.send(last.0.clone(), last.1.clone()),
                    }
                }
                AgentEvent::Error(e) => p.update(|r| r.agent.errors.push(e)),
                AgentEvent::Exited => break 'turn Outcome::AgentExited,
                _ => {}
            }
        }
        if p.cancel.load(Ordering::Relaxed) {
            conversation.cancel();
            break 'turn Outcome::Stopped;
        }
        if Instant::now() >= deadline {
            conversation.cancel();
            break 'turn Outcome::TimedOut;
        }
        let calls = conversation.calls();
        if calls.count() != recorded_calls {
            recorded_calls = calls.count();
            let steps = steps_of(calls);
            p.update(|r| {
                r.agent.tool_calls = recorded_calls;
                r.agent.steps = steps;
            });
        }
    };
    if !unsaved.is_empty() {
        p.update(|r| r.agent.reply.push_str(&unsaved));
    }
    conversation.end_group();
    if let Ok(mut q) = p.questions.lock() {
        *q = None;
    }
    let calls = conversation.calls();
    p.update(|r| {
        r.agent.stop = outcome.name().to_string();
        r.agent.tool_calls = calls.count();
        r.agent.steps = steps_of(calls);
        r.agent.failed_calls = calls.failed();
    });
    Ok(outcome)
}

/// The steps of a production as the start window shows them: each tool call once, by
/// motioon's tool name (or its title), in the order they were made.
fn steps_of(calls: &conversation::Calls) -> Vec<String> {
    calls
        .each()
        .map(|(title, _)| {
            motioon_agent::motioon_tool(title)
                .unwrap_or(title)
                .to_string()
        })
        .collect()
}

/// Keeps a motion review in the production in `dir` (`reviews/<name>/`): its report and its
/// evidence pictures, whose files are returned in order.
fn store_review(
    dir: &Path,
    name: &str,
    report: &MotionReview,
    evidence: &[motioon_mcp::Evidence],
) -> Result<Vec<PathBuf>> {
    let folder = productions::review_dir(dir, name);
    std::fs::create_dir_all(&folder)?;
    std::fs::write(
        folder.join("report.json"),
        serde_json::to_vec_pretty(report)?,
    )?;
    let mut files = Vec::new();
    for (i, (_, rgba, w, h)) in evidence.iter().enumerate() {
        let file = folder.join(format!("evidence-{i}.png"));
        image::save_buffer(&file, rgba, *w, *h, image::ColorType::Rgba8)?;
        files.push(file);
    }
    Ok(files)
}

/// The layout check of one format, as `check_layout` gives it to agents: how many issues, and
/// its report.
fn layout(
    project: &Project,
    inherited: &Brand,
    bundle: &Path,
    format: &motioon_model::Format,
) -> Result<(usize, String)> {
    let checked =
        motioon_mcp::layout::check_bundle(project, inherited, bundle, std::slice::from_ref(format))
            .map_err(|e| anyhow::anyhow!(e))?;
    Ok((checked.check.issues.len(), checked.text))
}

/// How a format is downloaded: its size (a share of the format's), frame rate and codec.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Download {
    pub scale: f64,
    pub fps: u32,
    pub codec: motioon_media::Codec,
}

impl Default for Download {
    fn default() -> Self {
        Download {
            scale: 1.0,
            fps: 30,
            codec: motioon_media::Codec::H264,
        }
    }
}

/// Exports one format of a finished production's edit as a video file into `folder`, at the
/// size, frame rate and codec of `how` (named after the project and the format; a name already
/// taken gets "-2"…). `progress` gets the share of frames done and returns `false` to stop (the
/// partial file is deleted). The file goes into the project's history of exports.
pub fn export_format_as(
    dir: &Path,
    id: &str,
    folder: &Path,
    how: Download,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<PathBuf> {
    let record = Record::load(dir)?;
    if !record.formats.iter().any(|f| f.id == id) {
        bail!(
            "the production has no format '{id}'. Formats: {}",
            record
                .formats
                .iter()
                .map(|f| f.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let bundle = productions::edit_bundle(dir);
    if !bundle.is_dir() {
        bail!("the production has no published edit yet");
    }
    let loaded = Loaded::open(&bundle)?;
    let project = &loaded.project;
    let format = project
        .format(&id.into())
        .with_context(|| format!("the edit has no format '{id}'"))?
        .clone();
    let settings = motioon_media::BatchSettings {
        codec: how.codec,
        ..motioon_media::BatchSettings::new(how.scale)
    };
    let items = motioon_media::plan_batch(
        project,
        loaded.inherited(),
        bundle,
        std::slice::from_ref(&format.id),
        &settings,
        folder,
        &project.name,
    )?;
    // The history is the project's, which the production belongs to, not its edit's.
    let project_bundle = productions::production_folder(dir).map(|(bundle, _)| bundle);
    let outcome = motioon_media::export_batch(
        &items,
        motioon_model::Fps::whole(how.fps.clamp(1, 120)),
        None,
        project_bundle.as_deref(),
        &mut |pr| {
            progress(if pr.total > 0 {
                pr.done as f32 / pr.total as f32
            } else {
                0.0
            })
        },
    );
    let file = match outcome.into_iter().next() {
        Some(motioon_media::BatchOutcome::Done(stats)) => {
            if let Some(e) = &stats.unrecorded {
                eprintln!(
                    "motioon: {} is not in the project's history of exports: {e}",
                    stats.output.display()
                );
            }
            stats.output
        }
        Some(motioon_media::BatchOutcome::Failed(e)) => bail!(e),
        Some(_) => bail!("stopped"),
        None => bail!("nothing was exported"),
    };
    // The person may edit formats while this renders. Keep the latest layout and format
    // list, changing only the download that just finished.
    let mut record = Record::load(dir)?;
    if let Some(f) = record.formats.iter_mut().find(|f| f.id == id) {
        f.exported = Some(file.clone());
    }
    // The download is made either way: a record that can't be written is reported, not
    // turned into a failed download.
    if let Err(e) = record.save(dir) {
        eprintln!(
            "motioon: the record of {} was not saved: {e}",
            dir.display()
        );
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_work_copy_starts_at_the_written_duration_before_any_scene_is_built() {
        let dir =
            std::env::temp_dir().join(format!("motioon-planned-duration-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        motioon_model::bundle::copy_project(&fixture, &dir).unwrap();
        let mut session = Session::open(&dir).unwrap();
        session.execute("Storyboard", vec![motioon_model::Command::SetStoryboard {
            text: "# Linear\n\n## Hook · 3 s\n\n## Feature · 6 s\n\n## Proof · 6 s\n\n## CTA · 5 s".into(),
        }]).unwrap();
        set_storyboard_duration(&mut session).unwrap();
        assert_eq!(
            session.project().main_composition().unwrap().duration,
            "20s".parse().unwrap()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_format_added_to_a_made_video_shows_in_its_record_with_its_layout_checked() {
        let dir = std::env::temp_dir().join(format!("motioon-refresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        motioon_model::bundle::copy_project(&fixture, &dir.join("edit.motioon")).unwrap();
        // Made in 9:16 only, exported once; the edit has 1:1 too (added on the result screen).
        let record = serde_json::json!({
            "id": "20261113-090000", "phase": "done", "started": 1, "finished": 2,
            "bundle": dir.join("edit.motioon"),
            "formats": [{"id": "9x16", "label": "Instagram Story", "width": 1080, "height": 1920, "exported": "/tmp/a.mp4"}],
        });
        std::fs::write(dir.join("production.json"), record.to_string()).unwrap();
        let r = refresh(&dir).unwrap();
        let ids: Vec<&str> = r.formats.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["9x16", "1x1"]);
        assert_eq!(
            r.formats[0].exported,
            Some(PathBuf::from("/tmp/a.mp4")),
            "what was exported is kept"
        );
        assert_eq!(r.formats[1].label, "X / Twitter Post");
        assert!(
            !r.formats[1].layout.is_empty(),
            "the new format's layout was checked"
        );
        assert_eq!(Record::load(&dir).unwrap().formats.len(), 2, "saved");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_video_the_agent_ran_out_of_time_building_is_recovered_with_a_review_of_it() {
        let dir = std::env::temp_dir().join(format!("motioon-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        let work = productions::work_bundle(&dir);
        motioon_model::bundle::copy_project(&fixture, &work).unwrap();
        // Out of time while it was still building: never reviewed, no scene placed.
        let record = serde_json::json!({
            "id": "20261204-143557", "phase": "failed", "started": 1, "finished": 2,
            "bundle": productions::edit_bundle(&dir), "formats": [],
            "error": "The agent ran out of time before the video was done. Make a new version from the storyboard.",
        });
        std::fs::write(productions::record_file(&dir), record.to_string()).unwrap();
        // With nothing in it, there is nothing to publish.
        let file = work.join("project.json");
        let text = std::fs::read_to_string(&file).unwrap();
        let mut empty: serde_json::Value = serde_json::from_str(&text).unwrap();
        let main = empty["main"].clone();
        for c in empty["compositions"].as_array_mut().unwrap() {
            if c["id"] == main {
                c["layers"] = serde_json::json!([]);
            }
        }
        std::fs::write(&file, empty.to_string()).unwrap();
        let refused = recover(&dir).unwrap_err().to_string();
        assert!(refused.contains("nothing to recover"), "{refused}");
        assert!(work.exists(), "a refused recovery leaves the work copy");
        std::fs::write(&file, text).unwrap();
        let r = recover(&dir).unwrap();
        assert_eq!(r.phase, Phase::Done);
        assert_eq!(r.error, None);
        assert!(!work.exists() && productions::edit_bundle(&dir).exists());
        assert!(!r.formats.is_empty(), "its formats are checked");
        let loaded = Loaded::open(&productions::edit_bundle(&dir)).unwrap();
        let review = r.motion_review.unwrap();
        verify_motion_review(
            Some(&review),
            &loaded.project,
            loaded.inherited(),
            &productions::edit_bundle(&dir),
        )
        .unwrap();
        assert!(
            review
                .editorial
                .iter()
                .any(|e| e.contains("ran out of time"))
        );
        assert!(
            recover(&dir).is_err(),
            "a version that is done is not recovered"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_turn_the_agent_did_not_end_itself_is_not_a_made_video() {
        assert_eq!(unfinished(&Outcome::Turn(StopReason::EndTurn), &[]), None);
        // The person reads a plain sentence; the agent's own error stays in the record.
        let raw = "Internal error: Claude ended the turn without returning results for tool calls: srvtoolu_013rMTgBqowk5ubgbJBNQzA3: {}";
        let why = unfinished(&Outcome::Turn(StopReason::Error), &[raw.into()]).unwrap();
        assert!(why.starts_with("The agent's service kept failing"), "{why}");
        assert!(
            !why.contains("srvtoolu") && !why.contains("Internal"),
            "{why}"
        );
        assert!(
            unfinished(&Outcome::TimedOut, &[])
                .unwrap()
                .contains("ran out of time")
        );
        assert!(unfinished(&Outcome::AgentExited, &[]).is_some());
        let why = unfinished(&Outcome::ReviewFailed, &["no composition".into()]).unwrap();
        assert_eq!(why, "Motion review failed: no composition");
        // A reason the agent crate does not name is said as the agent gave it.
        assert_eq!(
            unfinished(&Outcome::Turn(StopReason::Other("Paused".into())), &[]).unwrap(),
            "The agent stopped (Paused) before the video was done. Make a new version from the storyboard."
        );
    }

    #[test]
    fn each_way_a_production_ends_is_written_under_a_name_of_its_own() {
        let outcomes = [
            Outcome::Stopped,
            Outcome::TimedOut,
            Outcome::AgentExited,
            Outcome::ReviewFailed,
            Outcome::AssessmentEdited,
            Outcome::Turn(StopReason::EndTurn),
            Outcome::Turn(StopReason::Cancelled),
            Outcome::Turn(StopReason::MaxTokens),
            Outcome::Turn(StopReason::MaxTurnRequests),
            Outcome::Turn(StopReason::Refusal),
            Outcome::Turn(StopReason::Error),
        ];
        let names: Vec<&str> = outcomes.iter().map(|o| o.name()).collect();
        // The names production.json files hold.
        assert_eq!(
            names,
            [
                "stopped",
                "timed out",
                "agent exited",
                "motion review failed",
                "final assessment edited the project",
                "EndTurn",
                "Cancelled",
                "MaxTokens",
                "MaxTurnRequests",
                "Refusal",
                "Error"
            ]
        );
    }

    /// An agent that plays a script: each request it is sent is answered by `reply` with the
    /// events of that turn (its number counts across every agent started). Its events wait in
    /// a channel, as an ACP agent's do; a wake is an empty message on it.
    struct Scripted {
        events: std::sync::mpsc::Sender<Option<AgentEvent>>,
        arrived: std::sync::mpsc::Receiver<Option<AgentEvent>>,
        sent: Arc<Mutex<Vec<String>>>,
        reply: Arc<dyn Fn(usize) -> Vec<AgentEvent> + Send + Sync>,
    }

    impl Agent for Scripted {
        fn next(&self, deadline: Instant) -> Option<AgentEvent> {
            let wait = deadline.saturating_duration_since(Instant::now());
            self.arrived.recv_timeout(wait).ok().flatten()
        }
        fn poll(&self) -> Vec<AgentEvent> {
            self.arrived.try_iter().flatten().collect()
        }
        fn prompt_with(&self, text: String, _: Vec<motioon_agent::PromptImage>) {
            let turn = {
                let mut sent = self.sent.lock().unwrap();
                sent.push(text);
                sent.len() - 1
            };
            for event in (self.reply)(turn) {
                self.events.send(Some(event)).unwrap();
            }
        }
        fn cancel(&self) {}
        fn answer_permission(&self, _: u64, _: Option<String>) {}
        fn set_option(&self, _: &str, _: &str) {}
        fn waker(&self) -> conversation::Waker {
            let events = self.events.clone();
            Box::new(move || {
                let _ = events.send(None);
            })
        }
    }

    const CUT_OFF: &str = "Internal error: Claude ended the turn without returning results for tool calls: srvtoolu_013rMTgBqowk5ubgbJBNQzA3: {}";

    fn cut_off() -> Vec<AgentEvent> {
        vec![
            AgentEvent::Error(CUT_OFF.into()),
            AgentEvent::TurnEnded {
                stop: StopReason::Error,
            },
        ]
    }

    /// A production on a copy of the fixture, driven by a scripted agent: what it recorded,
    /// each request sent, how many agents were started, and the project's name at the end.
    fn drive_scripted(
        name: &str,
        reply: impl Fn(usize, &Production, &Arc<Mutex<Session>>) -> Vec<AgentEvent>
        + Send
        + Sync
        + 'static,
    ) -> (Outcome, AgentRecord, Vec<String>, usize, String) {
        let dir = std::env::temp_dir().join(format!("motioon-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        motioon_model::bundle::copy_project(&fixture, &dir.join("work.motioon")).unwrap();
        let session = Arc::new(Mutex::new(Session::open(dir.join("work.motioon")).unwrap()));
        let production = Production {
            dir: dir.clone(),
            record: Arc::new(Mutex::new(Record {
                id: name.into(),
                phase: Phase::Building,
                started: now(),
                finished: None,
                bundle: dir.join("edit.motioon"),
                formats: Vec::new(),
                agent: AgentRecord::default(),
                motion_review: None,
                error: None,
            })),
            cancel: Arc::new(AtomicBool::new(false)),
            done: Arc::new(AtomicBool::new(false)),
            questions: Default::default(),
            activity: Default::default(),
            unsaved: Default::default(),
            wake: Wake::default(),
            server: Default::default(),
        };
        let sent = Arc::new(Mutex::new(Vec::new()));
        let (p, s) = (production.clone(), session.clone());
        let reply: Arc<dyn Fn(usize) -> Vec<AgentEvent> + Send + Sync> =
            Arc::new(move |turn| reply(turn, &p, &s));
        let spawned = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (count, script) = (spawned.clone(), sent.clone());
        let spawn = move || {
            let n = count.fetch_add(1, Ordering::Relaxed) + 1;
            let (events, arrived) = std::sync::mpsc::channel();
            events
                .send(Some(AgentEvent::Ready {
                    agent: "scripted".into(),
                    session_id: n.to_string(),
                    resumed: false,
                    images: false,
                }))
                .unwrap();
            Scripted {
                events,
                arrived,
                sent: script.clone(),
                reply: reply.clone(),
            }
        };
        let mut conversation = Conversation::with_agent(session.clone(), Default::default(), spawn)
            .woken_by(production.wake.clone());
        let outcome = drive(
            &production,
            &mut conversation,
            "Build the video.",
            Instant::now() + Duration::from_secs(30),
        )
        .unwrap();
        let record = production.record().agent;
        drop(conversation);
        let name = session.lock().unwrap().project().name.clone();
        drop(session);
        let _ = std::fs::remove_dir_all(&dir);
        let sent = sent.lock().unwrap().clone();
        (outcome, record, sent, spawned.load(Ordering::Relaxed), name)
    }

    /// The first scene placed, then the turn cut off by the adapter.
    fn build_then_cut_off(s: &Arc<Mutex<Session>>) -> Vec<AgentEvent> {
        s.lock()
            .unwrap()
            .execute(
                "Scene 1",
                vec![Command::SetProjectName {
                    name: "Scene 1 built".into(),
                }],
            )
            .unwrap();
        cut_off()
    }

    #[test]
    fn a_turn_cut_off_by_the_agent_service_is_sent_again_and_keeps_what_was_built() {
        let (_, record, sent, spawned, name) =
            drive_scripted("cut-off-once", |turn, p, s| match turn {
                0 => build_then_cut_off(s),
                // The agent goes on; stopping here keeps the motion review out of the test.
                _ => {
                    p.cancel();
                    Vec::new()
                }
            });
        assert_eq!(sent.len(), 2, "the request was sent again: {sent:?}");
        assert!(sent[1].starts_with(RESUME), "{}", sent[1]);
        assert!(sent[1].ends_with("Build the video."), "{}", sent[1]);
        assert_eq!(spawned, 1, "the same agent goes on");
        assert_eq!(record.retries, 1);
        assert_eq!(record.stop, "stopped", "the build went on after the error");
        assert_eq!(
            name, "Scene 1 built",
            "the scene built before the error is kept"
        );
        assert_eq!(record.errors, vec![CUT_OFF.to_string()]);
        assert!(!record.reply.contains("srvtoolu"), "{}", record.reply);
    }

    #[test]
    fn stopping_a_production_ends_it_while_its_agent_works_in_silence() {
        let started = Instant::now();
        let (_, record, sent, _, _) = drive_scripted("stopped-in-silence", |_, p, _| {
            // The person stops it while the agent is still at work, saying nothing.
            let p = p.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                p.cancel();
            });
            Vec::new()
        });
        assert_eq!(sent.len(), 1);
        assert_eq!(record.stop, "stopped");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "stopped at once, not at the deadline: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_second_cut_off_turn_goes_to_a_new_agent_that_takes_over() {
        let (_, record, sent, spawned, name) =
            drive_scripted("cut-off-twice", |turn, p, s| match turn {
                0 => build_then_cut_off(s),
                1 => cut_off(),
                _ => {
                    p.cancel();
                    Vec::new()
                }
            });
        assert_eq!(spawned, 2, "a new agent took over");
        assert_eq!(sent.len(), 3, "{sent:?}");
        assert!(sent[2].starts_with(RESUME) && sent[2].ends_with("Build the video."));
        assert_eq!(record.retries, 2);
        assert_eq!(record.stop, "stopped");
        assert_eq!(name, "Scene 1 built");
    }

    #[test]
    fn a_turn_that_keeps_failing_gives_up_with_a_plain_reason_and_keeps_what_was_built() {
        let (outcome, record, sent, spawned, name) =
            drive_scripted("cut-off-always", |turn, _, s| {
                if turn == 0 {
                    build_then_cut_off(s)
                } else {
                    cut_off()
                }
            });
        assert_eq!(sent.len(), RETRIES + 1);
        assert_eq!(spawned, RETRIES);
        assert_eq!(record.stop, "Error");
        assert_eq!(record.errors.len(), RETRIES + 1);
        assert_eq!(name, "Scene 1 built");
        let why = unfinished(&outcome, &record.errors).unwrap();
        assert!(!why.contains("srvtoolu"), "{why}");
    }

    #[test]
    fn a_build_that_ends_well_is_reviewed_repaired_and_assessed() {
        let (outcome, record, sent, spawned, _) = drive_scripted("ends-well", |turn, _, _| {
            vec![
                AgentEvent::MessageChunk(format!("Turn {turn} done.")),
                AgentEvent::TurnEnded {
                    stop: StopReason::EndTurn,
                },
            ]
        });
        assert_eq!(outcome, Outcome::Turn(StopReason::EndTurn));
        assert_eq!(unfinished(&outcome, &record.errors), None);
        assert_eq!(spawned, 1);
        // The build, one repair round, the director's pass (it runs though the repair changed
        // nothing), then the final assessment.
        assert_eq!(sent.len(), 4, "{sent:?}");
        assert!(sent[1].starts_with("Inspect the evidence."), "{}", sent[1]);
        assert!(sent[2].starts_with("Director's pass."), "{}", sent[2]);
        assert!(
            sent[3].starts_with("Give an editorial assessment"),
            "{}",
            sent[3]
        );
        assert_eq!(record.stop, "EndTurn");
        assert_eq!(
            record.reply.matches("[Motion review]").count(),
            3,
            "{}",
            record.reply
        );
        assert!(record.reply.ends_with("Turn 3 done."), "{}", record.reply);
    }

    #[test]
    fn the_published_edit_requires_a_review_of_its_current_document() {
        let bundle =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        let mut project = Project::load(&bundle, None).unwrap();
        let none = Brand::empty();
        assert!(verify_motion_review(None, &project, none, &bundle).is_err());
        let report = MotionReview {
            fingerprint: productions::review_fingerprint(&project, none, &bundle),
            composition: project.main.0.clone(),
            from: motioon_model::Time::ZERO,
            to: project.main_composition().unwrap().duration,
            formats: project.formats.iter().map(|f| f.id.0.clone()).collect(),
            findings: Vec::new(),
            missing: Vec::new(),
            samples: Vec::new(),
            editorial: Vec::new(),
            mix: Vec::new(),
        };
        verify_motion_review(Some(&report), &project, none, &bundle).unwrap();
        project.storyboard.push_str("\n# Changed");
        assert!(verify_motion_review(Some(&report), &project, none, &bundle).is_err());
    }

    #[test]
    fn media_choices_distinguish_default_selection_from_no_media() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        let project = Project::load(&fixture, None).unwrap();
        let all = prompt(&project, &Brief::default(), &[], false);
        assert!(all.contains("voice (audio") && all.contains("clip (video"));
        assert!(
            !all.contains("font-figtree"),
            "fonts are available to text, not selected footage"
        );

        let selected = Brief {
            media: Some(vec!["clip".into()]),
            ..Default::default()
        };
        let selected = prompt(&project, &selected, &[], false);
        assert!(selected.contains("clip (video") && !selected.contains("voice (audio"));

        let none = Brief {
            media: Some(Vec::new()),
            ..Default::default()
        };
        let none = prompt(&project, &none, &[], false);
        assert!(none.contains("Media to use: none. Do not use project media in this video."));
        assert!(!none.contains("clip (video") && !none.contains("voice (audio"));
    }

    #[test]
    fn the_tools_a_production_agent_is_told_to_use_are_real() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        let mut project = Project::load(&fixture, None).unwrap();
        // Every part of the request said: references to study and a skill to follow.
        project.storyboard = "# Launch\n\nSkill: customer-story\n\n## Hook · 3 s".into();
        project.references.push(motioon_model::document::Reference {
            id: "look".into(),
            asset: "clip".into(),
            url: None,
            from: motioon_model::Time::ZERO,
            to: None,
            note: String::new(),
        });
        let brief = Brief {
            notes: "Keep it short.".into(),
            ..Default::default()
        };
        let mut texts = vec![RESUME.to_string(), DIRECTOR.to_string()];
        for attended in [false, true] {
            let text = prompt(&project, &brief, &[], attended);
            assert!(
                text.contains("get_skill") && text.contains("list_references"),
                "{text}"
            );
            texts.push(text);
        }
        for text in texts {
            assert_eq!(
                motioon_mcp::tools::unknown_names(&text),
                Vec::<String>::new(),
                "{text}"
            );
        }
    }

    #[test]
    fn the_brief_s_direction_goes_to_the_agent_and_a_missing_one_is_asked_for() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        let mut project = Project::load(&fixture, None).unwrap();
        project.storyboard =
            "# Launch\n\nIdea: one continuous take.\nBanned: crossfades.\n\n## Open · 2 s".into();
        let text = prompt(&project, &Brief::default(), &[], false);
        assert!(
            text.contains("Idea: one continuous take.") && text.contains("Banned: crossfades"),
            "{text}"
        );
        assert!(text.contains("check_craft"), "{text}");
        project.storyboard = "# Launch\n\n## Open · 2 s".into();
        let text = prompt(&project, &Brief::default(), &[], false);
        assert!(text.contains("states no direction"), "{text}");
        assert_eq!(
            motioon_mcp::tools::unknown_names(&text),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_project_with_no_storyboard_asks_for_one_at_its_length_first() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        let mut project = Project::load(&fixture, None).unwrap();
        project.storyboard = String::new();
        let seconds = project.main_composition().unwrap().duration.as_secs_f64();
        let text = prompt(&project, &Brief::default(), &[], false);
        assert!(
            text.contains(&format!(
                "write one first with write_storyboard ({seconds:.0} s"
            )),
            "{text}"
        );
        project.storyboard = "# Launch\n\n## Open · 2 s".into();
        let text = prompt(&project, &Brief::default(), &[], false);
        assert!(!text.contains("There is no storyboard yet"), "{text}");
    }

    #[test]
    fn a_format_added_during_a_download_stays_in_the_production() {
        let dir =
            std::env::temp_dir().join(format!("motioon-download-refresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        motioon_model::bundle::copy_project(&fixture, &dir.join("edit.motioon")).unwrap();
        let record = serde_json::json!({
            "id": "20261113-090000", "phase": "done", "started": 1, "finished": 2,
            "bundle": dir.join("edit.motioon"),
            "formats": [{"id": "9x16", "label": "Instagram Story", "width": 1080, "height": 1920}],
        });
        std::fs::write(dir.join("production.json"), record.to_string()).unwrap();
        let mut changed = false;
        let file = export_format_as(
            &dir,
            "9x16",
            &dir.join("downloads"),
            Download {
                scale: 0.1,
                fps: 1,
                ..Default::default()
            },
            &mut |_| {
                if !changed {
                    let mut session = Session::open(dir.join("edit.motioon")).unwrap();
                    let format = motioon_model::FormatPreset::find("16x9")
                        .unwrap()
                        .format("16x9");
                    session
                        .execute(
                            "Add format while downloading",
                            vec![Command::AddFormat {
                                index: None,
                                format: Box::new(format),
                            }],
                        )
                        .unwrap();
                    assert!(
                        refresh(&dir)
                            .unwrap()
                            .formats
                            .iter()
                            .any(|f| f.id == "16x9")
                    );
                    changed = true;
                }
                true
            },
        )
        .unwrap();
        let record = Record::load(&dir).unwrap();
        assert!(
            changed && record.formats.iter().any(|f| f.id == "16x9"),
            "the download replaced newer format changes"
        );
        assert_eq!(
            record
                .formats
                .iter()
                .find(|f| f.id == "9x16")
                .unwrap()
                .exported
                .as_ref(),
            Some(&file)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_download_records_its_actual_filename_after_another_file_takes_the_planned_name() {
        let dir =
            std::env::temp_dir().join(format!("motioon-download-collision-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
        motioon_model::bundle::copy_project(&fixture, &dir.join("edit.motioon")).unwrap();
        std::fs::write(
            dir.join("production.json"),
            serde_json::json!({
                "id":"20261113-090000", "phase":"done", "started":1, "finished":2,
                "bundle":dir.join("edit.motioon"),
                "formats":[{"id":"9x16", "label":"Portrait", "width":1080, "height":1920}]
            })
            .to_string(),
        )
        .unwrap();
        let project = Project::load(&dir.join("edit.motioon"), None).unwrap();
        let saved = dir.join("downloads");
        let taken = saved.join(format!(
            "{}.mp4",
            motioon_media::export_stem(&project.name, "9x16")
        ));
        let mut claimed = false;
        let file = export_format_as(
            &dir,
            "9x16",
            &saved,
            Download {
                scale: 0.1,
                fps: 1,
                ..Default::default()
            },
            &mut |_| {
                if !claimed {
                    std::fs::write(&taken, b"another completed file").unwrap();
                    claimed = true;
                }
                true
            },
        )
        .unwrap();
        assert_ne!(file, taken);
        assert_eq!(std::fs::read(taken).unwrap(), b"another completed file");
        assert_eq!(
            Record::load(&dir).unwrap().formats[0].exported,
            Some(file.clone())
        );
        assert_eq!(motioon_media::probe(&file).unwrap().width, 108);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_brief_without_formats_or_with_an_unknown_one_is_refused() {
        let dir =
            std::env::temp_dir().join(format!("motioon-production-refuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/full.motioon/project.json"),
            dir.join("project.json"),
        )
        .unwrap();
        let err = start(&dir, Brief::default(), Options::default())
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("Options: 16x9 (YouTube Video)"), "{err}");
        let brief = Brief {
            formats: vec!["21x9".into()],
            ..Default::default()
        };
        let err = start(&dir, brief, Options::default())
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("unknown format '21x9'"), "{err}");
        // A preset a video is not offered in is refused the same way.
        let brief = Brief {
            formats: vec!["4x3".into()],
            ..Default::default()
        };
        let err = start(&dir, brief, Options::default())
            .err()
            .unwrap()
            .to_string();
        assert!(
            err.contains("unknown format '4x3'. Options: 16x9 (YouTube Video)"),
            "{err}"
        );
        assert!(!dir.join("productions").exists(), "nothing was made");
    }
}
