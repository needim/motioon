//! Headless end-to-end trial: opens a copy of the sample project with the embedded MCP server,
//! sends a single request to the chosen agent and prints the events.
//!
//! cargo run -p motioon-agent --example one_shot -- claude "Request"
//! `MOTIOON_RESUME=<session>` tries to resume the previous session.
//! (Uses up the user's Claude / Codex usage.)

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use motioon_agent::{AgentEvent, AgentKind, MODEL};
use motioon_model::Session;
use motioon_production::conversation::Conversation;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    let kind = args
        .next()
        .and_then(|id| id.parse().ok())
        .unwrap_or(AgentKind::Claude);
    let prompt = args.next().unwrap_or_else(|| {
        "Set the text of the title layer (title) to 'Hello Agent'. Don't change anything else."
            .into()
    });
    let model = args.next();

    let dir = std::env::temp_dir().join(format!("motioon-agent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/project.json"),
        dir.join(motioon_model::bundle::PROJECT_FILE),
    )?;
    let session = Arc::new(Mutex::new(Session::open(&dir)?));

    let mut conversation =
        Conversation::start(session.clone(), kind, std::env::var("MOTIOON_RESUME").ok())?;
    if let Some(spec) = conversation.spec() {
        println!("agent: {:?}\n  cli: {}", kind, spec.cli.display());
    }
    println!("mcp: {}", conversation.url().unwrap_or_default());
    conversation.set_model(model);
    conversation.request("AI: one shot", prompt, Vec::new());

    let started = Instant::now();
    let deadline = started + Duration::from_secs(240);
    let mut text = String::new();
    loop {
        let Some(ev) = conversation.next(deadline) else {
            anyhow::bail!("timed out");
        };
        match &ev {
            AgentEvent::Ready {
                agent: name,
                session_id,
                resumed,
                ..
            } => {
                println!(
                    "[{:>5.1}s] ready: {name} (session {session_id}, resumed: {resumed})",
                    started.elapsed().as_secs_f32()
                );
            }
            AgentEvent::MessageChunk(t) => text.push_str(t),
            AgentEvent::ThoughtChunk(_) => {}
            AgentEvent::Plan(steps) => println!("[plan] {steps:?}"),
            AgentEvent::Commands(c) => println!("[commands] {}", c.len()),
            AgentEvent::Usage { used, size, cost } => {
                println!("[usage] {used}/{size} {cost:?}")
            }
            AgentEvent::ToolCall { title, status, .. } => {
                println!(
                    "[{:>5.1}s] tool: {title} ({status:?})",
                    started.elapsed().as_secs_f32()
                )
            }
            AgentEvent::ToolUpdate {
                title,
                status,
                images,
                ..
            } => {
                for i in images {
                    println!(
                        "[{:>5.1}s]   ▣ image {} ({} bytes)",
                        started.elapsed().as_secs_f32(),
                        i.mime,
                        i.data.len()
                    );
                }
                if let Some(s) = status {
                    println!(
                        "[{:>5.1}s]   → {} {s:?}",
                        started.elapsed().as_secs_f32(),
                        title.clone().unwrap_or_default()
                    )
                }
            }
            // Non-motioon tools are refused without asking (by the conversation).
            AgentEvent::PermissionRequest { title, .. } => {
                println!("  REJECTED: {title}");
            }
            AgentEvent::TurnEnded { stop } => {
                conversation.end_group();
                println!(
                    "[{:>5.1}s] turn ended: {}",
                    started.elapsed().as_secs_f32(),
                    stop.name()
                );
                println!("reply: {}", text.trim());
                let s = session.lock().unwrap();
                let (comp, i) = s.project().find_layer(&"title".into()).unwrap();
                if let motioon_model::LayerKind::Text(t) = &comp.layers[i].kind {
                    println!("title.text = {:?}", t.text);
                }
                println!("can undo: {}", s.can_undo());
                return Ok(());
            }
            AgentEvent::Options(options) => {
                for o in options {
                    if o.id == MODEL {
                        let names: Vec<&str> = o.options.iter().map(|(v, _)| v.as_str()).collect();
                        println!("models: {} (options: {})", o.current, names.join(", "));
                    } else {
                        println!("[option] {} = {}", o.id, o.current);
                    }
                }
            }
            AgentEvent::Error(e) => println!("ERROR: {e}"),
            AgentEvent::Exited => anyhow::bail!("agent exited"),
        }
    }
}
