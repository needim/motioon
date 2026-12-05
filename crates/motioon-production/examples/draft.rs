//! The workspace's assistant drafting a brand from a link, as the start window's "Draft the
//! brand" does, with no window: the design system, guidelines and what the brand is, printed.
//!
//! ```text
//! cargo run --release -p motioon-production --example draft -- https://example.com [claude|codex]
//! ```

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use motioon_agent::AgentKind;
use motioon_model::Session;
use motioon_model::workspace::{self, Workspace, WorkspaceInfo};
use motioon_production::chat::{ChatStatus, Entry, ProjectChat};

fn main() -> Result<()> {
    let link = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "https://example.com".into());
    let kind = std::env::args()
        .skip(1)
        .find_map(|a| a.parse().ok())
        .unwrap_or(AgentKind::Claude);
    let root = std::env::temp_dir().join(format!("motioon-draft-{}", std::process::id()));
    std::fs::create_dir_all(&root)?;
    let space = workspace::create(
        &root.join("Brand"),
        WorkspaceInfo {
            name: "Brand".into(),
            links: vec![link.clone()],
            ..Default::default()
        },
    )
    .map_err(|e| anyhow::anyhow!(e))?;
    println!("workspace: {}", space.display());
    let project = workspace::assistant_project(&space).map_err(|e| anyhow::anyhow!(e))?;
    let session = Arc::new(Mutex::new(Session::open(&project)?));
    let mut chat = ProjectChat::start(
        session,
        kind,
        "motioon workspace screen: change the workspace with its tools; do not build videos here.",
    )?;
    chat.send(format!(
        "Draft this workspace's brand from {link}. Read it with inspect_website. Then: set_design_system with color roles (background, primary, accent, ink; named; a film moves through grounds, so beside the main ground give a light one and a field color, a saturated color a whole frame can be) \
         and type roles (display, heading, body), using families installed on this Mac or Google Fonts (list_fonts); the motion and sound that fit the brand; \
         write_guidelines; set_workspace_info (about, audience, platforms). Do not ask me anything: decide. End with render_brand_board and say in two lines what you decided."
    ));
    let deadline = Instant::now() + Duration::from_secs(400);
    while chat.wait(deadline) {
        if matches!(chat.status(), ChatStatus::Ready)
            && chat.entries().iter().any(|e| matches!(e, Entry::Agent(_)))
        {
            break;
        }
        if let ChatStatus::Failed(e) = chat.status() {
            bail!("the assistant stopped: {e}");
        }
    }
    for e in chat.entries() {
        match e {
            Entry::Tool { title, status, .. } => println!("  · {title} ({status:?})"),
            Entry::Agent(t) => println!("agent: {t}"),
            Entry::Error(t) => println!("error: {t}"),
            Entry::Changed { label, .. } => println!("  = {label}"),
            Entry::You(_) => {}
        }
    }
    let w = Workspace::load(&space).map_err(|e| anyhow::anyhow!(e))?;
    println!(
        "\n{}\n--- guidelines.md\n{}",
        serde_json::to_string_pretty(&w)?,
        w.guidelines
    );
    if w.design_system.colors.is_empty()
        || w.design_system.fonts.is_empty()
        || w.guidelines.trim().is_empty()
    {
        bail!("the brand was not drafted: colors, type or guidelines are missing");
    }
    println!("ok");
    Ok(())
}
