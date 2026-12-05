//! What agents are told about the workspace a project is in (`get_workspace`, the line in
//! `get_overview`).

use std::path::Path;

use motioon_model::workspace::{self, WorkspaceSession};

/// The line `get_overview` starts with in a workspace.
pub(super) fn overview_line(ws: &WorkspaceSession) -> String {
    let w = ws.workspace();
    let d = &w.design_system;
    format!(
        "Workspace: {} ({} project(s); design system: {} color(s), {} type role(s); guidelines: {}). get_workspace tells more; brand changes for every project go through set_design_system.\n",
        w.name,
        workspace::projects(ws.dir()).len(),
        d.colors.len(),
        d.fonts.len(),
        if w.guidelines.trim().is_empty() {
            "none"
        } else {
            "get_guidelines"
        },
    )
}

/// `get_workspace`: what the workspace is, what is in it, and which project is open.
pub(super) fn report(ws: &WorkspaceSession, open: &Path) -> String {
    let w = ws.workspace();
    let dir = ws.dir();
    let mut out = format!("Workspace \"{}\" at {}\n", w.name, dir.display());
    if !w.about.is_empty() {
        out.push_str(&format!("About: {}\n", w.about));
    }
    if !w.audience.is_empty() {
        out.push_str(&format!("Audience: {}\n", w.audience));
    }
    if !w.platforms.is_empty() {
        out.push_str(&format!("Platforms: {}\n", w.platforms.join(", ")));
    }
    if !w.links.is_empty() {
        out.push_str(&format!("Links: {}\n", w.links.join(", ")));
    }
    let d = &w.design_system;
    if d.is_empty() {
        out.push_str("Design system: empty. Read the links with inspect_website and set it with set_design_system.\n");
    } else {
        let colors: Vec<String> = d
            .colors
            .iter()
            .map(|c| format!("{} {}", c.id, c.value))
            .collect();
        let fonts: Vec<String> = d
            .fonts
            .iter()
            .map(|f| format!("{} {} {}", f.id, f.family, f.weight))
            .collect();
        out.push_str(&format!(
            "Design system: colors {}; type {} (get_design_system).\n",
            colors.join(", "),
            fonts.join(", ")
        ));
    }
    out.push_str(if w.guidelines.trim().is_empty() {
        "Guidelines: none yet (write_guidelines).\n"
    } else {
        "Guidelines: written (get_guidelines). Follow them.\n"
    });
    out.push_str(&format!(
        "Shared media: {} file(s) (list_workspace_media); components: {} (list_components); skills: {} (list_skills).\n",
        w.media.len(),
        w.components.len(),
        w.skills.len()
    ));
    let open = std::fs::canonicalize(open).unwrap_or_else(|_| open.to_path_buf());
    let projects = workspace::projects(dir);
    if projects.is_empty() {
        out.push_str("Projects: none.\n");
    } else {
        out.push_str("Projects:\n");
        for p in projects {
            let here = std::fs::canonicalize(&p).is_ok_and(|c| c == open);
            let name = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            out.push_str(&format!(
                "  {name}{}\n",
                if here {
                    " (open: the one these tools change)"
                } else {
                    ""
                }
            ));
        }
    }
    out
}

/// The motion and sound tokens, for `get_design_system`.
pub(super) fn motion_and_sound(w: &motioon_model::workspace::Workspace) -> String {
    let m = &w.motion;
    let s = &w.sound;
    let mut out = String::new();
    if m.is_empty() {
        out.push_str("Motion: not set (set_design_system motion: easing, enter, exit, text_animation, transition, personality, banned).\n");
    } else {
        if !w.motion.roles.is_empty() {
            out.push_str(&format!(
                "Motion roles: {}\n",
                serde_json::json!(w.motion.roles)
            ));
        }
        out.push_str("Motion (the brand's base timing and character: keep its easing and pace, and vary the moves within it; every element entering the same way is a template, not a brand):\n");
        if !m.personality.is_empty() {
            out.push_str(&format!("- personality: {}\n", m.personality));
        }
        if !m.easing.is_empty() {
            out.push_str(&format!("- easing: {}\n", m.easing));
        }
        if let Some(v) = m.enter {
            out.push_str(&format!("- enter: {v} s\n"));
        }
        if let Some(v) = m.exit {
            out.push_str(&format!("- exit: {v} s\n"));
        }
        if !m.text_animation.is_empty() {
            out.push_str(&format!("- text animation: {}\n", m.text_animation));
        }
        if !m.transition.is_empty() {
            out.push_str(&format!("- transitions: {}\n", m.transition));
        }
        if !m.banned.is_empty() {
            out.push_str(&format!(
                "- banned (never use; start every brief's Banned line from these): {}\n",
                m.banned.join(", ")
            ));
        }
    }
    if s.is_empty() {
        out.push_str("Sound: not set (set_design_system sound: whoosh, pop, music, loudness).\n");
    } else {
        out.push_str("Sound:\n");
        if !s.whoosh.is_empty() {
            out.push_str(&format!(
                "- whoosh (cuts, moves): {} (generate_sfx)\n",
                s.whoosh
            ));
        }
        if !s.pop.is_empty() {
            out.push_str(&format!(
                "- pop (something appears): {} (generate_sfx)\n",
                s.pop
            ));
        }
        if !s.music.is_empty() {
            out.push_str(&format!("- music: {}\n", s.music));
        }
        if let Some(l) = s.loudness {
            out.push_str(&format!("- loudness: {l} LUFS\n"));
        }
    }
    let l = &w.logo;
    if l.is_empty() {
        out.push_str(
            "Logo: not set (set_logo: file for light backgrounds, on_dark for dark ones).\n",
        );
    } else {
        out.push_str("Logo (bring it in with use_workspace_media; never recolor or stretch it):\n");
        if !l.file.is_empty() {
            out.push_str(&format!("- on light backgrounds: {}\n", l.file));
        }
        if !l.on_dark.is_empty() {
            out.push_str(&format!("- on dark backgrounds: {}\n", l.on_dark));
        }
        if let Some(c) = l.clear_space {
            out.push_str(&format!(
                "- clear space: {c} of its height on each side (no text or shape inside; check_layout reports it)\n"
            ));
        }
    }
    let c = &w.captions;
    if c.is_empty() {
        out.push_str("Captions: not set (set_design_system captions: look, position).\n");
    } else {
        out.push_str(&format!(
            "Captions: {}{} (add_captions uses them unless told otherwise)\n",
            if c.look.is_empty() {
                "the default look".to_string()
            } else {
                format!("look {}", c.look)
            },
            if c.position.is_empty() {
                String::new()
            } else {
                format!(", at the {}", c.position)
            }
        ));
    }
    out
}

/// `list_workspace_media`.
pub(super) fn media_list(
    w: &motioon_model::workspace::Workspace,
    query: Option<&str>,
    kind: Option<motioon_model::AssetKind>,
) -> String {
    let shown: Vec<&motioon_model::workspace::MediaItem> = w
        .media
        .iter()
        .filter(|m| query.is_none_or(|q| m.matches(q)))
        .filter(|m| kind.is_none_or(|k| m.kind == k))
        .collect();
    if w.media.is_empty() {
        return "The workspace has no shared media yet. add_workspace_media adds a file (from this Mac or a project asset) with what is in it.".into();
    }
    if shown.is_empty() {
        return format!(
            "Nothing in the workspace's {} media file(s) matches. Try fewer words, or list them all without a query.",
            w.media.len()
        );
    }
    let mut out = format!(
        "{} of {} file(s) in the workspace's media:\n",
        shown.len(),
        w.media.len()
    );
    for m in shown {
        let size = if m.width > 0 {
            format!(", {}×{}", m.width, m.height)
        } else {
            String::new()
        };
        let len = m
            .duration
            .map(|d| format!(", {d:.1} s"))
            .unwrap_or_default();
        let tags = if m.tags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", m.tags.join(", "))
        };
        let what = if m.description.is_empty() {
            "not described yet (describe_workspace_media)".to_string()
        } else if m.auto_described {
            format!("seen by the app: {}", m.description)
        } else {
            m.description.clone()
        };
        out.push_str(
            &format!("- {} ({:?}{size}{len}): {what}{tags}\n", m.file, m.kind).to_string(),
        );
    }
    out.push_str("Bring one into the project with use_workspace_media(file).");
    out
}

/// A document of one frame showing the brand: what `render_brand_board` renders. `dir` is the
/// workspace's folder, where the logo's files are.
pub(super) fn brand_board(
    w: &motioon_model::workspace::Workspace,
    dir: &std::path::Path,
) -> Result<motioon_model::Project, String> {
    use serde_json::json;
    let d = &w.design_system;
    let ground = d
        .ground()
        .map(|c| c.value)
        .unwrap_or(motioon_model::Color::PAPER);
    let ink = ground.ink().to_string();
    let ink = ink.as_str();
    let font = |role: motioon_model::FontRole, weight: f32| match d.role_font(role) {
        Some(f) => {
            json!({"family": f.family, "weight": if weight > 0.0 { weight } else { f.weight }})
        }
        None => {
            json!({"family": "Helvetica Neue", "weight": if weight > 0.0 { weight } else { 400.0 }})
        }
    };
    let text = |id: &str, t: &str, size: f64, f: serde_json::Value, x: f64, y: f64| json!({"id": id, "kind": "text", "text": t, "font": f, "size": size, "color": ink, "align": "center", "transform": {"position": [x, y]}});
    let mut layers = vec![
        json!({"id": "ground", "kind": "shape", "shape": {"type": "rect", "size": [1920, 1080]}, "fill": ground.to_string(), "transform": {"position": [960, 540]}}),
    ];
    layers.push(text(
        "name",
        &w.name,
        64.0,
        font(motioon_model::FontRole::Display, 0.0),
        960.0,
        150.0,
    ));
    // The logo on a light card at the left, the one for dark backgrounds on a dark card at the
    // right: each on the ground it is made for, whatever the brand's own ground is.
    let mut assets = Vec::new();
    for (i, (file, card, x)) in [
        (&w.logo.file, motioon_model::Color::PAPER, 230.0),
        (&w.logo.on_dark, motioon_model::Color::INK, 1690.0),
    ]
    .into_iter()
    .enumerate()
    {
        if file.is_empty() {
            continue;
        }
        let path = dir
            .join(motioon_model::bundle::WORKSPACE_MEDIA_DIR)
            .join(file);
        let Ok(info) = motioon_media::probe(&path) else {
            continue;
        };
        if info.width == 0 || info.height == 0 {
            continue;
        }
        let id = format!("logo-{i}");
        let scale = (260.0 / info.width as f64).min(110.0 / info.height as f64);
        assets.push(json!({"id": id, "path": path.to_string_lossy(), "kind": "image", "width": info.width, "height": info.height}));
        layers.push(json!({"id": format!("{id}-card"), "kind": "shape", "shape": {"type": "rect", "size": [320, 160], "radius": 20}, "fill": card.to_string(), "stroke": {"color": ink, "width": 2}, "transform": {"position": [x, 150]}}));
        layers.push(json!({"id": id, "kind": "image", "asset": id, "transform": {"position": [x, 150], "scale": [scale, scale]}}));
    }
    let n = d.colors.len().max(1) as f64;
    for (i, c) in d.colors.iter().take(8).enumerate() {
        let x = 960.0 + (i as f64 - (n.min(8.0) - 1.0) / 2.0) * 200.0;
        layers.push(json!({"id": format!("swatch-{i}"), "kind": "shape", "shape": {"type": "rect", "size": [160, 160], "radius": 20}, "fill": c.value.to_string(), "stroke": {"color": ink, "width": 2}, "transform": {"position": [x, 380]}}));
        layers.push(text(
            &format!("swatch-label-{i}"),
            &format!("{}\n{}", c.id, c.value),
            24.0,
            font(motioon_model::FontRole::Body, 400.0),
            x,
            515.0,
        ));
    }
    layers.push(text(
        "display",
        "Display",
        120.0,
        font(motioon_model::FontRole::Display, 0.0),
        960.0,
        690.0,
    ));
    layers.push(text(
        "heading",
        "Heading for a scene",
        56.0,
        font(motioon_model::FontRole::Heading, 0.0),
        960.0,
        810.0,
    ));
    layers.push(text(
        "body",
        "The way the brand talks, set in its body type.",
        32.0,
        font(motioon_model::FontRole::Body, 0.0),
        960.0,
        885.0,
    ));
    let m = &w.motion;
    let s = &w.sound;
    let mut line = Vec::new();
    if !m.easing.is_empty() {
        line.push(format!("motion {}", m.easing));
    }
    if let Some(e) = m.enter {
        line.push(format!("in {e} s"));
    }
    if !m.text_animation.is_empty() {
        line.push(m.text_animation.replace('_', " "));
    }
    if !s.pop.is_empty() {
        line.push(format!("pop {}", s.pop));
    }
    if let Some(l) = s.loudness {
        line.push(format!("{l} LUFS"));
    }
    if line.is_empty() {
        line.push("Motion and sound not set yet".into());
    }
    layers.push(text(
        "tokens",
        &line.join("  ·  "),
        26.0,
        font(motioon_model::FontRole::Body, 400.0),
        960.0,
        985.0,
    ));
    let board = motioon_model::Format {
        id: "board".into(),
        name: String::new(),
        width: 1920,
        height: 1080,
        safe_area: None,
        overrides: Vec::new(),
        enabled: true,
    };
    let mut project = motioon_model::Project::new(
        format!("{} brand board", w.name),
        vec![board],
        motioon_model::Time::from_secs_f64(1.0),
    );
    project.assets = serde_json::from_value(json!(assets)).map_err(|e| e.to_string())?;
    project.compositions[0].layers =
        serde_json::from_value(json!(layers)).map_err(|e| e.to_string())?;
    Ok(project)
}

/// `list_library`: what the app library has, what the workspace forked, what has an update.
pub(super) fn library_list(
    w: &motioon_model::workspace::Workspace,
    kind: Option<motioon_model::library::ItemKind>,
) -> String {
    use motioon_model::library::{ForkState, fork_state, items};
    let mut out = String::from(
        "The app library (ships with motioon; fork_from_library copies an item into the workspace):\n",
    );
    for i in items()
        .into_iter()
        .filter(|i| kind.is_none_or(|k| i.kind == k))
    {
        let state = match fork_state(w, &i) {
            ForkState::Behind(v) => format!(
                "in the workspace as {}@{v}: update available (fork_from_library with update)",
                i.id
            ),
            ForkState::Current => "in the workspace".into(),
            ForkState::NotForked => "not forked".into(),
        };
        out.push_str(&format!(
            "- {} ({}): {} — {state}\n",
            i.tag(),
            i.kind.label(),
            i.about
        ));
    }
    out
}

/// `list_components`.
pub(super) fn components_list(
    w: &motioon_model::workspace::Workspace,
    project: &motioon_model::Project,
) -> String {
    if w.components.is_empty() {
        return "The workspace has no components yet. fork_from_library copies one from the app library (list_library), save_component makes one from a composition of a project.".into();
    }
    let mut out = format!(
        "{} component(s), shared by the workspace's projects; use_component puts one into the project:\n",
        w.components.len()
    );
    for c in &w.components {
        let doc = motioon_model::workspace::read_component(c).ok();
        let vars = doc
            .as_ref()
            .map(|d| {
                d.variables
                    .iter()
                    .map(|v| v.id.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let length = doc
            .as_ref()
            .and_then(|d| d.main_composition().map(|m| m.duration.to_string()))
            .unwrap_or_default();
        let origin = c.origin();
        let live: Vec<String> = project
            .compositions
            .iter()
            .filter(|p| p.component.as_deref() == Some(c.id.as_str()))
            .map(|p| p.id.to_string())
            .collect();
        let here = if live.is_empty() {
            String::new()
        } else {
            format!("; live in this project as {}", live.join(", "))
        };
        out.push_str(&format!(
            "- {} \"{}\" ({length}; variables: {}; {origin}{here}){}\n",
            c.id,
            c.name,
            if vars.is_empty() { "none".into() } else { vars },
            if c.about.is_empty() {
                String::new()
            } else {
                format!(": {}", c.about)
            }
        ));
    }
    out
}

/// `list_skills`.
pub(super) fn skills_list(w: &motioon_model::workspace::Workspace) -> String {
    if w.skills.is_empty() {
        return "The workspace has no skills yet. fork_from_library copies one from the app library (list_library); write_skill writes one.".into();
    }
    let mut out = format!(
        "{} skill(s) (ways of working; read one with get_skill before writing a storyboard that names it):\n",
        w.skills.len()
    );
    for s in &w.skills {
        let about = motioon_model::library::frontmatter(&s.text, "description").unwrap_or_default();
        let origin = s
            .forked_from
            .as_ref()
            .map(|f| format!(" (forked from {f})"))
            .unwrap_or_default();
        let generator = if s.generator.trim().is_empty() {
            String::new()
        } else {
            format!(" Carries a generator (use_generator \"skill:{}\").", s.id)
        };
        out.push_str(&format!("- {}{origin}: {about}{generator}\n", s.id));
    }
    out
}

/// The `params.<name>` a generator's code reads, in the order it first reads them, so an
/// agent knows what to pass without reading the script.
pub(super) fn params_read(code: &str) -> String {
    let mut names: Vec<&str> = Vec::new();
    let mut rest = code;
    while let Some(at) = rest.find("params.") {
        let tail = &rest[at + 7..];
        let end = tail
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(tail.len());
        let name = &tail[..end];
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
        rest = &tail[end..];
    }
    if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    }
}
