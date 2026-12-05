//! Talks with an agent about a project without the editor, as the storyboard screen does:
//! a new project in a temporary workspace, a brief sent, the storyboard the agent writes
//! printed with what it did.
//!
//! ```text
//! cargo run --release -p motioon-production --example chat -- [claude|codex]
//! ```
//!
//! `MOTIOON_CHAT_PROMPT` sends another message in place of the brief.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use motioon_agent::AgentKind;
use motioon_mcp::Answer;
use motioon_model::Session;
use motioon_model::workspace::{self, WorkspaceInfo};
use motioon_production::chat::{ChatStatus, Entry, ProjectChat};

fn main() -> Result<()> {
    let kind = std::env::args()
        .skip(1)
        .find_map(|a| a.parse().ok())
        .unwrap_or(AgentKind::Claude);
    let root = std::env::temp_dir().join(format!("motioon-chat-{}", std::process::id()));
    std::fs::create_dir_all(&root)?;
    let space = workspace::create(
        &root.join("Night Owl"),
        WorkspaceInfo {
            name: "Night Owl".into(),
            ..Default::default()
        },
    )
    .map_err(|e| anyhow::anyhow!(e))?;
    let project = workspace::create_project(
        &space,
        "First ad",
        &["9x16".into(), "16x9".into()],
        10.0,
        "",
    )
    .map_err(|e| anyhow::anyhow!(e))?;
    let session = Arc::new(Mutex::new(Session::open(&project)?));
    let mut chat = ProjectChat::start(
        session.clone(),
        kind,
        "motioon storyboard screen: write and change only the storyboard here; do not build layers.",
    )?;
    // `MOTIOON_CHAT_PROMPT` in place of the brief (to try another request).
    let brief = "Write the storyboard for this video.\nBrief: a 10 second ad for Night Owl cold brew, for students who study late. End with: Order tonight.\nFormats: 9x16, 16x9.\nDo not ask me anything: decide yourself.";
    chat.send(std::env::var("MOTIOON_CHAT_PROMPT").unwrap_or_else(|_| brief.to_string()));
    // A question is answered with its first choice, as a person would click it.
    let asked = Arc::new(AtomicBool::new(false));
    let noted = asked.clone();
    chat.answer_with(move |q| {
        noted.store(true, Ordering::Relaxed);
        Answer::Chose(
            q.choices
                .first()
                .map(|c| c.label.clone())
                .unwrap_or_else(|| "You decide.".into()),
        )
    });
    let deadline = Instant::now() + Duration::from_secs(300);
    while chat.wait(deadline) {
        let done = matches!(chat.status(), ChatStatus::Ready)
            && chat.entries().iter().any(|e| matches!(e, Entry::Agent(_)));
        if done || matches!(chat.status(), ChatStatus::Failed(_)) {
            break;
        }
    }
    let answered = asked.load(Ordering::Relaxed);
    for e in chat.entries() {
        match e {
            Entry::You(t) => println!("you: {t}"),
            Entry::Agent(t) => println!("agent: {t}"),
            Entry::Tool { title, status, .. } => println!("  · {title} ({status:?})"),
            Entry::Error(t) => println!("error: {t}"),
            Entry::Changed { label, .. } => println!("  = {label}"),
        }
    }
    let text = session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .project()
        .storyboard
        .clone();
    println!(
        "\n--- storyboard.md ({} scene(s)){}\n{text}",
        motioon_model::storyboard::scenes(&text).len(),
        if answered {
            ", after answering a question"
        } else {
            ""
        }
    );
    let layers = session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .project()
        .main_composition()
        .map_or(0, |c| c.layers.len());
    if motioon_model::storyboard::scenes(&text).len() < 2 {
        bail!(
            "the agent did not write a storyboard with scenes ({:?})",
            chat.status()
        );
    }
    if layers > 0 {
        bail!("the agent built {layers} layer(s) on the storyboard screen");
    }
    println!("ok");
    Ok(())
}
