//! Makes a video without the editor and checks the result.
//!
//! ```text
//! cargo run --release -p motioon-production --example produce -- fixture [claude|codex]
//! cargo run --release -p motioon-production --example produce -- <project.motioon> 16x9,9x16,1x1 [claude|codex]
//! cargo run --release -p motioon-production --example produce -- new <workspace> 15 "a launch video" [16x9,...] [claude|codex]
//! cargo run --release -p motioon-production --example produce -- check <project.motioon/productions/id>
//! cargo run --release -p motioon-production --example produce -- export <project.motioon/productions/id> 9x16 <folder>
//! cargo run --release -p motioon-production --example produce -- recover <project.motioon/productions/id>
//! cargo run --release -p motioon-production --example produce -- fix <project.motioon/productions/id> [claude|codex]
//! ```
//!
//! `fixture` makes a workspace with a design system and a project in it with a fixed
//! storyboard, a logo and a screen recording, then asks for 16:9, 9:16 and 1:1. The check:
//! the edit is published and opens with its scenes placed, the layout check finds no text cut
//! off or too small in any format (a decorative shape past the safe area is a note), and the
//! vertical and square ones have a layout of their own (values changed for that format).
//! Nothing is rendered; `export` makes one format a file, as "Download" does, and checks its
//! size. `recover` publishes what a failed version had built. `fix` asks the agent, on the version's edit as the Preview page's assistant has it, to fix what its layout check and motion review found (or what `MOTIOON_FIX_REQUEST` asks), then checks and reviews it again. `new` makes a project with no storyboard in a workspace (one `draft` drafted, say)
//! and asks for a video of that many seconds with the words given, as a person starting from
//! the brand alone would.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, bail};
use motioon_agent::AgentKind;
use motioon_mcp::layout::IssueKind;
use motioon_model::productions::{Phase, Record};
use motioon_model::workspace::{self, WorkspaceInfo};
use motioon_model::{Command, Loaded, Session};
use motioon_production::{Brief, Options};

const STORYBOARD: &str = "# motioon launch teaser

Goal: make people try motioon. Audience: video makers on social media. Length: 9 s.
Tone: confident, quick. Call to action: \"Try motioon\".

## Hook · 2 s
Purpose: stop the scroll. Priority: must keep.
Visual: the logo pops in on the brand background.

## Demo · 4 s
Purpose: show the product working. Priority: must keep.
Visual: the screen recording, framed like a device screen, with the line \"Videos, made by talking\".

## CTA · 3 s
Purpose: get a click. Priority: must keep.
Visual: \"Try motioon\" as a big button in the accent color, the logo small under it.
";

fn fixture(root: &Path) -> Result<PathBuf> {
    let space = workspace::create(
        &root.join("motioon"),
        WorkspaceInfo {
            name: "motioon".into(),
            about: "An AI-first video editor".into(),
            ..Default::default()
        },
    )
    .map_err(|e| anyhow::anyhow!(e))?;
    let mut ws = workspace::WorkspaceSession::open(&space).map_err(|e| anyhow::anyhow!(e))?;
    let brand: motioon_model::Brand = serde_json::from_value(serde_json::json!({
        "colors": [
            {"id": "background", "name": "Night", "value": "#0b0b14"},
            {"id": "accent", "name": "Violet", "value": "#8b5cf6"},
            {"id": "ink", "name": "White", "value": "#ffffff"}
        ],
        "fonts": [
            {"id": "heading", "family": "Helvetica Neue", "weight": 700},
            {"id": "body", "family": "Helvetica Neue", "weight": 400}
        ]
    }))?;
    ws.execute(
        "Design system",
        vec![workspace::WorkspaceCommand::SetDesignSystem { brand }],
    )
    .map_err(|e| anyhow::anyhow!(e))?;
    let formats = vec!["16x9".to_string(), "9x16".to_string(), "1x1".to_string()];
    let project = workspace::create_project(&space, "Launch teaser", &formats, 9.0, STORYBOARD)
        .map_err(|e| anyhow::anyhow!(e))?;
    let assets =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon/assets");
    let mut session = Session::open(&project)?;
    let mut taken = Vec::new();
    let mut commands = Vec::new();
    for (file, name) in [("poster.png", "logo"), ("clip.mp4", "screen recording")] {
        let mut asset = motioon_media::import_file(&project, &assets.join(file), &taken)?;
        asset.name = name.into();
        taken.push(asset.id.clone());
        commands.push(Command::AddAsset {
            asset: Box::new(asset),
        });
    }
    session
        .execute("Media", commands)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(project)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let agent = args
        .iter()
        .find_map(|a| a.parse().ok())
        .unwrap_or(AgentKind::Claude);
    if args.first().map(String::as_str) == Some("export") {
        let dir = PathBuf::from(args.get(1).map(String::as_str).unwrap_or_default());
        let id = args.get(2).map(String::as_str).unwrap_or_default();
        let folder = PathBuf::from(args.get(3).map(String::as_str).unwrap_or("."));
        let file = motioon_production::export_format_as(
            &dir,
            id,
            &folder,
            motioon_production::Download::default(),
            &mut |_| true,
        )?;
        let f = Record::load(&dir)?
            .formats
            .into_iter()
            .find(|f| f.id == id)
            .expect("exported");
        let info = motioon_media::probe(&file)?;
        if (info.width, info.height) != (f.width, f.height) {
            bail!(
                "{} is {}×{}, expected {}×{}",
                file.display(),
                info.width,
                info.height,
                f.width,
                f.height
            );
        }
        println!("ok: {} ({}×{})", file.display(), info.width, info.height);
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("recover") {
        let dir = PathBuf::from(args.get(1).map(String::as_str).unwrap_or_default());
        let r = motioon_production::recover(&dir)?;
        println!("recovered: {}", r.bundle.display());
        return check(&dir, &r);
    }
    if args.first().map(String::as_str) == Some("fix") {
        let dir = PathBuf::from(args.get(1).map(String::as_str).unwrap_or_default());
        return fix(&dir, agent);
    }
    if args.first().map(String::as_str) == Some("check") {
        let dir = PathBuf::from(args.get(1).map(String::as_str).unwrap_or_default());
        let r = Record::load(&dir)?;
        return check(&dir, &r);
    }
    let mut notes = String::new();
    let (project, formats) = match args.first().map(String::as_str) {
        Some("new") => {
            let space = PathBuf::from(args.get(1).map(String::as_str).unwrap_or_default());
            let seconds: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(15.0);
            notes = args.get(3).cloned().unwrap_or_default();
            let formats: Vec<String> = args
                .get(4)
                .filter(|f| f.contains('x'))
                .map(|f| f.split(',').map(str::to_string).collect())
                .unwrap_or_else(|| vec!["16x9".to_string()]);
            let project = workspace::create_project(&space, "Launch video", &formats, seconds, "")
                .map_err(|e| anyhow::anyhow!(e))?;
            (project, formats)
        }
        Some("fixture") | None => {
            let root = std::env::temp_dir().join(format!("motioon-produce-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root)?;
            (
                fixture(&root)?,
                vec!["16x9".into(), "9x16".into(), "1x1".into()],
            )
        }
        Some(path) => {
            let formats = args
                .get(1)
                .map(|f| f.split(',').map(str::to_string).collect())
                .unwrap_or_else(|| vec!["16x9".to_string()]);
            (PathBuf::from(path), formats)
        }
    };
    println!("project: {}", project.display());
    let options = Options {
        agent,
        ..Default::default()
    };
    let production = motioon_production::start(
        &project,
        Brief {
            formats,
            notes,
            ..Default::default()
        },
        options,
    )?;
    let mut last = String::new();
    while !production.finished() {
        let r = production.record();
        let line = format!(
            "{:?}: {} tool call(s){}",
            r.phase,
            r.agent.tool_calls,
            r.formats
                .iter()
                .map(|f| format!(", {}", f.id))
                .collect::<String>()
        );
        if line != last {
            println!("{line}");
            last = line;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let r = production.record();
    println!("\n{}\n", serde_json::to_string_pretty(&r)?);
    check(&production.dir, &r)
}

/// The check of a finished production (also `produce -- check <productions/id>`, which
/// judges an earlier one again without asking the agent).
fn check(dir: &Path, r: &Record) -> Result<()> {
    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    if r.phase != Phase::Done {
        failures.push(format!(
            "the production ended {:?}: {}",
            r.phase,
            r.error.clone().unwrap_or_default()
        ));
    }
    match Session::open(&r.bundle) {
        Ok(s) => {
            let p = s.project();
            let placed = p.main_composition().map_or(0, |c| c.scenes.len());
            if placed < 3 {
                failures.push(format!(
                    "{placed} scene(s) placed on the timeline, expected 3"
                ));
            }
        }
        Err(e) => failures.push(format!("the edit does not open: {e}")),
    }
    let loaded = Loaded::open(&r.bundle).ok();
    for f in &r.formats {
        // Text cut off or too small to read is a failure; a decorative shape reaching past
        // the safe area or the edge may be on purpose (check_layout says so too).
        let format = loaded
            .as_ref()
            .and_then(|l| l.project.format(&f.id.as_str().into()).map(|x| (l, x)));
        match format {
            Some((l, format)) => {
                let checked = motioon_mcp::layout::check_bundle(
                    &l.project,
                    l.inherited(),
                    &r.bundle,
                    std::slice::from_ref(format),
                )
                .map_err(anyhow::Error::msg)?;
                for issue in checked.check.issues {
                    let line = format!(
                        "{}: {} {} {:.0}",
                        f.id,
                        issue.layer,
                        issue.kind.description(),
                        issue.amount_px
                    );
                    match issue.kind {
                        IssueKind::TextOutsideSafeArea | IssueKind::SmallText => {
                            failures.push(line)
                        }
                        IssueKind::OutsideCanvas
                        | IssueKind::OutsideSafeArea
                        | IssueKind::TextOverlap
                        | IssueKind::TextCovered
                        | IssueKind::LogoClearSpace => warnings.push(line),
                    }
                }
            }
            None => failures.push(format!("{}: the edit has no such format", f.id)),
        }
        let main = loaded
            .as_ref()
            .is_some_and(|l| l.project.is_main_format(&f.id.as_str().into()));
        if !main && f.overrides == 0 {
            failures.push(format!(
                "{} ({}) has no layout of its own: nothing was changed for it",
                f.id, f.label
            ));
        }
    }
    for w in &warnings {
        println!("note: {w}");
    }
    if !r.agent.failed_calls.is_empty() {
        println!("refused calls: {}", r.agent.failed_calls.join(", "));
    }
    if failures.is_empty() {
        println!("ok: {}", dir.display());
        Ok(())
    } else {
        for f in &failures {
            println!("FAILED: {f}");
        }
        bail!(
            "{} check(s) failed; the production is at {}",
            failures.len(),
            dir.display()
        )
    }
}

/// What the agent fixing a made video is told it is looking at.
const FIX_CONTEXT: &str = "motioon project screen, on the result: the made video's edit is open. Change it with apply_ops and the other editing tools; keep it true to the storyboard and the brand, and check your work with check_layout, render_contact_sheet and review_motion.";

/// What the agent is asked to do with a made video whose checks found problems.
const FIX_REQUEST: &str = "This video was cut off when its agent ran out of time: finish it. \
First run check_layout and fix what it reports in every format (text too small on screen \
first: make it larger or give it more room, never smaller than the format needs). Then run \
review_motion and fix its findings. Keep the story, the scenes and the look; do not start \
over. Do not ask me anything: decide yourself. End with what you changed and what is left.";

/// The agent fixes what a made version's checks found, on its edit; then its formats are
/// checked and its motion reviewed again.
fn fix(dir: &Path, agent: AgentKind) -> Result<()> {
    use motioon_production::chat::{ChatStatus, Entry, ProjectChat};
    use std::sync::{Arc, Mutex};
    let record = Record::load(dir)?;
    if record.phase != Phase::Done {
        bail!(
            "only a made version is fixed; this one is {:?}",
            record.phase
        );
    }
    let session = Arc::new(Mutex::new(Session::open(&record.bundle)?));
    let mut chat = ProjectChat::start(session.clone(), agent, FIX_CONTEXT)?;
    // `MOTIOON_FIX_REQUEST` asks for something more precise (a second pass, say).
    chat.send(std::env::var("MOTIOON_FIX_REQUEST").unwrap_or_else(|_| FIX_REQUEST.to_string()));
    // A question is answered with its first choice, as a person would click it.
    chat.answer_with(|q| {
        motioon_mcp::Answer::Chose(
            q.choices
                .first()
                .map(|c| c.label.clone())
                .unwrap_or_else(|| "You decide.".into()),
        )
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(40 * 60);
    // Tools as they are used; what the agent says once it is all said (it comes in pieces).
    let mut said = 0;
    while chat.wait(deadline) {
        let entries = chat.entries();
        for e in &entries[said.min(entries.len())..] {
            if let Entry::Tool { title, .. } = e {
                println!("  · {title}");
            }
        }
        said = entries.len();
        let done = matches!(chat.status(), ChatStatus::Ready)
            && chat.entries().iter().any(|e| matches!(e, Entry::Agent(_)));
        if done || matches!(chat.status(), ChatStatus::Failed(_)) {
            break;
        }
    }
    for e in chat.entries() {
        match e {
            Entry::Agent(t) => println!("agent: {t}"),
            Entry::Error(t) => println!("error: {t}"),
            _ => {}
        }
    }
    if let ChatStatus::Failed(e) = chat.status() {
        bail!("the agent failed: {e}");
    }
    drop(chat);
    if let Some(e) = session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .save_error()
    {
        bail!("the edit could not be saved: {e}");
    }
    drop(session);
    let record = motioon_production::refresh(dir)?;
    motioon_production::review_version(dir)?;
    let record = Record {
        motion_review: Record::load(dir)?.motion_review,
        ..record
    };
    for f in &record.formats {
        println!("{}: {} layout issue(s)", f.id, f.layout_issues);
    }
    if let Some(review) = &record.motion_review {
        println!("motion review: {} finding(s)", review.findings.len());
    }
    Ok(())
}
