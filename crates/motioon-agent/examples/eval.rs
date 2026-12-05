//! Agent quality evaluation: runs every prompt in `evals/prompts.json` against a real agent,
//! each in a fresh project, and reports what came out. Run it when the tools, the docs the
//! agents read, the instructions or the presets change, and compare with the previous report.
//!
//! cargo run --release -p motioon-agent --example eval -- claude
//! cargo run --release -p motioon-agent --example eval -- codex --only title-card,countdown
//! cargo run --release -p motioon-agent --example eval -- claude --model <model>
//!
//! cargo run --release -p motioon-agent --example eval -- claude --rescore target/evals/<run>
//!
//! (Uses up the user's Claude / Codex usage: one agent turn per prompt. `--rescore` checks the
//! projects of an earlier run again without asking the agent.)
//!
//! Per prompt it records the time, the tool calls and how many failed, whether the document
//! is valid, the layout check, and the prompt's own expectations (texts that must be there,
//! layers, animation, duration...). The report, each resulting `project.json` and a contact
//! sheet per prompt go to `target/evals/<agent>-<time>/`: the numbers catch regressions, the
//! contact sheets are for looking at.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use motioon_agent::{AgentEvent, AgentKind, PromptImage, StopReason};
use motioon_model::{Brand, LayerKind, Project, Session, productions};
use motioon_production::conversation::Conversation;
use serde_json::{Value, json};

/// One agent turn may take this long before the case counts as timed out.
const TIMEOUT: Duration = Duration::from_secs(420);

struct Outcome {
    id: String,
    seconds: f32,
    /// The agent's context at the end of the turn, in tokens, when it says: what the case
    /// cost it to read (the prompt, the tools' answers, its own words).
    context: Option<u64>,
    tool_calls: usize,
    tool_errors: usize,
    rejected: usize,
    stop: String,
    layers: usize,
    layout_issues: usize,
    review_comp: String,
    review_formats: Vec<String>,
    review_status: String,
    layout_details: Vec<motioon_mcp::layout::LayoutIssue>,
    /// Failed checks, in words. Empty: the case passed.
    failures: Vec<String>,
    reply: String,
    /// The tools called, in order, by their titles (a failed one marked), to see why a case
    /// took more calls than it should.
    calls: Vec<String>,
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let kind = args
        .next()
        .and_then(|id| id.parse().ok())
        .unwrap_or(AgentKind::Claude);
    let (mut only, mut model): (Option<Vec<String>>, Option<String>) = (None, None);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--only" => {
                only = args
                    .next()
                    .map(|v| v.split(',').map(str::to_string).collect())
            }
            "--model" => model = args.next(),
            "--rescore" => {
                let dir = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--rescore <report dir>"))?;
                return rescore(Path::new(&dir));
            }
            other => anyhow::bail!("unknown argument: {other}"),
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cases: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(root.join("evals/prompts.json"))?)?;
    let cases: Vec<Value> = cases
        .into_iter()
        .filter(|c| {
            only.as_ref()
                .is_none_or(|ids| ids.iter().any(|id| c["id"] == json!(id)))
        })
        .collect();
    anyhow::ensure!(!cases.is_empty(), "no prompts selected");
    motioon_production::conversation::discover(kind)?;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let out = root
        .join("../../target/evals")
        .join(format!("{}-{stamp}", kind.id()));
    std::fs::create_dir_all(&out)?;
    // What an agent deletes goes to a folder of the run, not this Mac's Trash.
    motioon_media::set_trash_folder(Some(out.join("trash")));

    let mut outcomes = Vec::new();
    // Cases this Mac can't run here, with why: speech recognition asked for by a process with
    // no permission ends the whole process, and every case after it with it.
    let mut skipped: Vec<(String, &str)> = Vec::new();
    for case in &cases {
        let id = case["id"].as_str().unwrap_or("case").to_string();
        println!("== {id}");
        let needs = |what: &str| {
            case["needs"]
                .as_array()
                .is_some_and(|n| n.iter().any(|v| v == what))
        };
        if needs("speech") && !motioon_media::speech_allowed() {
            let why = "needs the speech recognition permission (allow it for this terminal in System Settings › Privacy & Security › Speech Recognition)";
            println!("   skipped: {why}");
            skipped.push((id, why));
            continue;
        }
        if needs("elevenlabs") && !motioon_media::elevenlabs::has_api_key() {
            let why = "needs ElevenLabs connected (Integrations in the start window, or ELEVENLABS_API_KEY)";
            println!("   skipped: {why}");
            skipped.push((id, why));
            continue;
        }
        let outcome = run_case(kind, model.as_deref(), case, &id, &out, root)?;
        println!(
            "   {} in {:.0}s, {} tool calls ({} failed), {} layers{}{}",
            if outcome.failures.is_empty() {
                "ok"
            } else {
                "FAILED"
            },
            outcome.seconds,
            outcome.tool_calls,
            outcome.tool_errors,
            outcome.layers,
            outcome
                .context
                .map(|c| format!(", context {c} tokens"))
                .unwrap_or_default(),
            outcome
                .failures
                .iter()
                .map(|f| format!("\n   - {f}"))
                .collect::<String>()
        );
        outcomes.push(outcome);
    }

    let passed = outcomes.iter().filter(|o| o.failures.is_empty()).count();
    let mut md = format!(
        "# Agent evaluation: {} ({passed}/{} passed)\n\n| Prompt | Result | Time | Tool calls | Failed calls | Layers | Review composition (formats) | Review status | Layout issues |\n|---|---|---|---|---|---|---|---|---|\n",
        kind.label(),
        outcomes.len()
    );
    for o in &outcomes {
        md.push_str(&format!(
            "| {} | {} | {:.0}s | {} | {} | {} | {} ({}) | {} | {} |\n",
            o.id,
            if o.failures.is_empty() {
                "ok"
            } else {
                "FAILED"
            },
            o.seconds,
            o.tool_calls,
            o.tool_errors,
            o.layers,
            o.review_comp,
            o.review_formats.join(", "),
            o.review_status,
            o.layout_issues
        ));
    }
    if !skipped.is_empty() {
        md.push_str("\nSkipped:\n");
        for (id, why) in &skipped {
            md.push_str(&format!("- {id}: {why}\n"));
        }
    }
    for o in outcomes.iter().filter(|o| !o.failures.is_empty()) {
        md.push_str(&format!("\n## {}\n", o.id));
        for f in &o.failures {
            md.push_str(&format!("- {f}\n"));
        }
        md.push_str(&format!("\nAgent's reply: {}\n", o.reply.trim()));
    }
    std::fs::write(out.join("report.md"), &md)?;
    let rows: Vec<Value> = outcomes
        .iter()
        .map(|o| {
            json!({
                "id": o.id, "passed": o.failures.is_empty(), "seconds": o.seconds,
                "context_tokens": o.context,
                "tool_calls": o.tool_calls, "tool_errors": o.tool_errors,
                "rejected_permissions": o.rejected, "stop": o.stop, "layers": o.layers,
                "review_comp": o.review_comp, "review_formats": o.review_formats,
                "review_status": o.review_status, "layout_issues": o.layout_issues,
                "layout_details": o.layout_details, "failures": o.failures, "calls": o.calls,
            })
        })
        .collect();
    std::fs::write(
        out.join("report.json"),
        serde_json::to_string_pretty(
            &json!({ "agent": kind.label(), "model": model, "cases": rows }),
        )?,
    )?;
    println!(
        "\n{passed}/{} passed{}. Report: {}",
        outcomes.len(),
        if skipped.is_empty() {
            String::new()
        } else {
            format!(", {} skipped", skipped.len())
        },
        out.join("report.md").display()
    );
    if passed < outcomes.len() {
        std::process::exit(1);
    }
    Ok(())
}

/// Checks the projects of an earlier run again, without asking the agent: for when the
/// expectations in prompts.json or the checks themselves changed.
fn rescore(dir: &Path) -> anyhow::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cases: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(root.join("evals/prompts.json"))?)?;
    let report: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("report.json"))?)?;
    let (mut passed, mut total) = (0, 0);
    for case in &cases {
        let id = case["id"].as_str().unwrap_or("case");
        let bundle = bundle_dir(dir, id, case);
        if !bundle.exists() {
            continue;
        }
        total += 1;
        let row = report["cases"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["id"] == json!(id)))
            .cloned()
            .unwrap_or_default();
        let loaded = motioon_model::Loaded::open(&bundle)?;
        let (after, inherited) = (&loaded.project, loaded.inherited());
        let before = if case["start"] == json!("long") {
            Project::load(&root.join("../../tests/fixtures/long.motioon"), None)?
        } else if case["start"] == json!("fixture") {
            let mut p = Project::load(&root.join("../../tests/fixtures/full.motioon"), None)?;
            if let Some(generators) = case.get("generators") {
                p.generators = serde_json::from_value(generators.clone())?;
            }
            p
        } else {
            serde_json::from_value(empty_project())?
        };
        let mut failures: Vec<String> = Vec::new();
        let errors = row["tool_errors"].as_u64().unwrap_or(0);
        if errors > case["expect"]["allowed_tool_errors"].as_u64().unwrap_or(0) {
            failures.push(format!("{errors} tool call(s) failed"));
        }
        for issue in after.validate(inherited) {
            failures.push(format!("invalid document: {issue}"));
        }
        let calls = row["tool_calls"].as_u64().unwrap_or(0) as usize;
        check(
            &case["expect"],
            &before,
            after,
            inherited,
            calls,
            &mut failures,
        );
        check_workspace(&case["expect"], &bundle, after, &mut failures);
        check_versions(&case["expect"], &bundle, &mut failures);
        check_motion_decision(&case["expect"], &bundle, &mut failures);
        if case["expect"]["clean_text_layout"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
        {
            let session = Arc::new(Mutex::new(Session::open(&bundle)?));
            let review =
                motioon_mcp::MotioonServer::shared(session).review(case["review_comp"].as_str());
            failures.extend(review.errors.iter().cloned());
            check_text_layout(&case["expect"], after, inherited, &review, &mut failures);
            println!(
                "       review {} [{}]: {}, {} layout issue(s)",
                review.composition,
                review.formats.join(", "),
                review.status(),
                review.layout_issues
            );
        }
        if failures.is_empty() {
            passed += 1;
        }
        println!(
            "{} {id}{}",
            if failures.is_empty() {
                "ok    "
            } else {
                "FAILED"
            },
            failures
                .iter()
                .map(|f| format!("\n       - {f}"))
                .collect::<String>()
        );
    }
    println!("\n{passed}/{total} passed (rescored, the agent was not asked again)");
    anyhow::ensure!(
        passed == total,
        "{} rescored case(s) failed",
        total - passed
    );
    Ok(())
}

/// An empty vertical project: what a user starts from.
fn empty_project() -> Value {
    let vertical = motioon_model::Format {
        id: "9x16".into(),
        name: "Vertical".into(),
        width: 1080,
        height: 1920,
        safe_area: None,
        overrides: Vec::new(),
        enabled: true,
    };
    let mut project = motioon_model::Project::new(
        "Eval",
        vec![vertical],
        motioon_model::Time::from_secs_f64(5.0),
    );
    project.compositions[0].background =
        serde_json::from_value(json!("#0b0b12")).expect("a color is a background");
    serde_json::to_value(&project).expect("a project is serializable")
}

fn run_case(
    kind: AgentKind,
    model: Option<&str>,
    case: &Value,
    id: &str,
    out: &Path,
    root: &Path,
) -> anyhow::Result<Outcome> {
    let dir: PathBuf = bundle_dir(out, id, case);
    if let Some(ws) = case.get("workspace") {
        // The project is in a workspace that already has this name, design system,
        // guidelines and skills (`workspace`: {"name", "design_system", "guidelines", "skills"}).
        let space = dir
            .ancestors()
            .nth(2)
            .expect("projects/ is under the workspace");
        let info = motioon_model::workspace::WorkspaceInfo {
            name: ws["name"].as_str().unwrap_or("Workspace").into(),
            about: ws["about"].as_str().unwrap_or_default().into(),
            ..Default::default()
        };
        motioon_model::workspace::create(space, info).map_err(|e| anyhow::anyhow!(e))?;
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(
            space.join(motioon_model::bundle::WORKSPACE_FILE),
        )?)?;
        if let Some(d) = ws.get("design_system") {
            doc["design_system"] = d.clone();
        }
        // Shared media copied from the test project's assets ({"file", "from", "description"}),
        // and the design system's other tokens as written. One without a description gets
        // what the app sees and hears in it, as a file added in the app does.
        for m in ws["media"].as_array().into_iter().flatten() {
            let file = m["file"].as_str().unwrap_or_default();
            std::fs::create_dir_all(space.join(motioon_model::bundle::WORKSPACE_MEDIA_DIR))?;
            let to = space
                .join(motioon_model::bundle::WORKSPACE_MEDIA_DIR)
                .join(file);
            std::fs::copy(
                root.join("../../tests/fixtures/full.motioon/assets")
                    .join(m["from"].as_str().unwrap_or_default()),
                &to,
            )?;
            let item = match m["description"].as_str() {
                Some(_) => {
                    json!({"file": file, "kind": "image", "description": m["description"], "width": 1, "height": 1})
                }
                None => {
                    let info = motioon_media::probe(&to)?;
                    let seen = motioon_media::describe_media(&to, &info);
                    serde_json::to_value(motioon_media::media_item(
                        file.into(),
                        &info,
                        String::new(),
                        Vec::new(),
                        seen,
                    ))?
                }
            };
            doc["media"]
                .as_array_mut()
                .map(|a| a.push(item.clone()))
                .unwrap_or_else(|| doc["media"] = json!([item]));
        }
        // The logo, as the design system writes it ({"file", "on_dark", "clear_space"}).
        if let Some(logo) = ws.get("logo") {
            doc["logo"] = logo.clone();
        }
        // Skills copied from the app library and changed since (`forked_skills`: {"id" or
        // "id@version": a line the workspace added}), recorded with the version they were
        // copied from (the library's current one unless named).
        for (key, added) in ws["forked_skills"].as_object().into_iter().flatten() {
            let item = motioon_model::library::item(key).map_err(|e| anyhow::anyhow!(e))?;
            let (id, tag) = (
                item.id,
                if key.contains('@') {
                    key.clone()
                } else {
                    item.tag()
                },
            );
            let text = motioon_model::library::text_at(&tag)
                .ok_or_else(|| anyhow::anyhow!("the library keeps no {tag}"))?;
            let generator = motioon_model::library::generator_at(&tag).unwrap_or_default();
            std::fs::create_dir_all(space.join(motioon_model::bundle::SKILLS_DIR).join(id))?;
            std::fs::write(
                space
                    .join(motioon_model::bundle::SKILLS_DIR)
                    .join(id)
                    .join(motioon_model::bundle::SKILL_FILE),
                format!(
                    "{}\n{}\n",
                    text.trim_end(),
                    added.as_str().unwrap_or_default()
                ),
            )?;
            if !generator.is_empty() {
                std::fs::write(
                    space
                        .join(motioon_model::bundle::SKILLS_DIR)
                        .join(id)
                        .join(motioon_model::bundle::SKILL_GENERATOR),
                    generator,
                )?;
            }
            let entry = json!({"id": id, "forked_from": tag});
            doc["skills"]
                .as_array_mut()
                .map(|a| a.push(entry.clone()))
                .unwrap_or_else(|| doc["skills"] = json!([entry]));
        }
        for key in ["logo", "captions", "motion", "sound"] {
            if let Some(v) = ws.get(key) {
                doc[key] = v.clone();
            }
        }
        std::fs::write(
            space.join(motioon_model::bundle::WORKSPACE_FILE),
            serde_json::to_string_pretty(&doc)?,
        )?;
        if let Some(text) = ws["guidelines"].as_str() {
            std::fs::write(space.join(motioon_model::bundle::GUIDELINES_FILE), text)?;
        }
        // Skills: {"id": text of its SKILL.md}.
        for (id, text) in ws["skills"].as_object().into_iter().flatten() {
            std::fs::create_dir_all(space.join(motioon_model::bundle::SKILLS_DIR).join(id))?;
            std::fs::write(
                space
                    .join(motioon_model::bundle::SKILLS_DIR)
                    .join(id)
                    .join(motioon_model::bundle::SKILL_FILE),
                text.as_str().unwrap_or_default(),
            )?;
        }
    }
    std::fs::create_dir_all(&dir)?;
    if case["start"] == json!("fixture") {
        // The test project, with its assets, so media layers still resolve.
        motioon_model::bundle::copy_project(&root.join("../../tests/fixtures/full.motioon"), &dir)?;
    } else if case["start"] == json!("long") {
        // A five-minute how-to: 50 titles on 50 cards, one step every 6 seconds.
        motioon_model::bundle::copy_project(&root.join("../../tests/fixtures/long.motioon"), &dir)?;
    } else {
        std::fs::write(
            dir.join(motioon_model::bundle::PROJECT_FILE),
            serde_json::to_string_pretty(&empty_project())?,
        )?;
    }
    // A video exported earlier, made with these design tokens (`exported_with`): the
    // project's history of exports, as an export writes it.
    if let Some(tokens) = case.get("exported_with") {
        let history = json!([{"file": dir.with_extension("mp4"), "format": "9x16", "at": 1, "tokens": tokens}]);
        std::fs::write(
            dir.join(motioon_model::bundle::EXPORTS_FILE),
            serde_json::to_string_pretty(&history)?,
        )?;
    }
    // Versions of the video already made: {"id": "20261113-090000"}, each an edit that is a
    // copy of the project, with its record.
    for v in case["versions"].as_array().into_iter().flatten() {
        let id = v["id"].as_str().unwrap_or("20261113-090000");
        let made = productions::version_dir(&dir, id);
        let edit = productions::edit_bundle(&made);
        // The project as it is, not the versions already copied into it.
        motioon_model::bundle::copy_project(&dir, &edit)?;
        version_record(id, edit, None).save(&made)?;
    }
    if let Some(generators) = case.get("generators") {
        // Scripts the project already has saved (as if an earlier turn had made them).
        let file = dir.join(motioon_model::bundle::PROJECT_FILE);
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
        doc["generators"] = generators.clone();
        std::fs::write(&file, serde_json::to_string_pretty(&doc)?)?;
    }
    if let Some(ids) = case.get("setup_formats").and_then(Value::as_array) {
        // Preset formats the project already has (e.g. "16x9" next to the fixture's two).
        let file = dir.join(motioon_model::bundle::PROJECT_FILE);
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
        for id in ids.iter().filter_map(Value::as_str) {
            let preset = motioon_model::FormatPreset::find(id)
                .ok_or_else(|| anyhow::anyhow!("setup_formats: no preset '{id}'"))?;
            doc["formats"]
                .as_array_mut()
                .ok_or_else(|| anyhow::anyhow!("the project has no formats list"))?
                .push(serde_json::to_value(preset.format(id))?);
        }
        std::fs::write(&file, serde_json::to_string_pretty(&doc)?)?;
    }
    if let Some(layers) = case.get("setup_layers").and_then(Value::as_array) {
        // Layers the project already has ({"comp", "index", "layer"}), e.g. a word left under
        // a picture for the agent to find.
        let file = dir.join(motioon_model::bundle::PROJECT_FILE);
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
        for l in layers {
            let comp = doc["compositions"]
                .as_array_mut()
                .and_then(|cs| cs.iter_mut().find(|c| c["id"] == l["comp"]))
                .ok_or_else(|| anyhow::anyhow!("setup_layers: no composition {}", l["comp"]))?;
            let list = comp["layers"]
                .as_array_mut()
                .ok_or_else(|| anyhow::anyhow!("setup_layers: no layers list"))?;
            let at = l["index"]
                .as_u64()
                .map_or(list.len(), |i| (i as usize).min(list.len()));
            list.insert(at, l["layer"].clone());
        }
        std::fs::write(&file, serde_json::to_string_pretty(&doc)?)?;
    }
    if let Some(text) = case.get("storyboard").and_then(Value::as_str) {
        // The storyboard the project already has, with its scenes on the timeline (`scenes`).
        std::fs::write(dir.join(motioon_model::bundle::STORYBOARD_FILE), text)?;
        if let Some(scenes) = case.get("scenes") {
            let file = dir.join(motioon_model::bundle::PROJECT_FILE);
            let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().into_iter().flatten() {
                if comp["id"] == main {
                    comp["scenes"] = scenes.clone();
                }
            }
            std::fs::write(&file, serde_json::to_string_pretty(&doc)?)?;
        }
    }
    if let Some(name) = case.get("local_file").and_then(Value::as_str) {
        // A file the user has lying next to the project (import_file may read it there): a
        // picture, or `local_file_source` from tests/fixtures.
        let source = match case.get("local_file_source").and_then(Value::as_str) {
            Some(rel) => root.join("../../tests/fixtures").join(rel),
            None => root.join("../motioon-engine/tests/golden/hello_1000ms.png"),
        };
        std::fs::copy(source, out.join(name))?;
    }
    // Images attached to the message, as the editor attaches them: copied into the
    // project's chat/attachments, sent as images, their paths named in the message.
    let mut images = Vec::new();
    let mut attached = Vec::new();
    for rel in case
        .get("attach")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let rel = rel.as_str().unwrap_or_default();
        let source = root.join("../../tests/fixtures").join(rel);
        let name = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let to = dir.join("chat/attachments").join(&name);
        std::fs::create_dir_all(to.parent().expect("has a folder"))?;
        std::fs::copy(&source, &to)?;
        let mime = motioon_model::media_type::for_path(&to)
            .filter(|t| t.kind == motioon_model::AssetKind::Image)
            .ok_or_else(|| anyhow::anyhow!("attach: {name} is not an image the app reads"))?
            .mime;
        images.push(PromptImage {
            mime: mime.into(),
            data: std::fs::read(&to)?,
        });
        attached.push(format!("chat/attachments/{name}"));
    }
    // A finished version of the video that Review has checked (`reviewed_version`: {"layers",
    // "finding"}: layers added to the main composition first, and the kind of finding to hand
    // over). The project is its edit, its record holds the report, and `{finding}` in the
    // prompt becomes the editor's Fix request for that finding, id and all.
    let mut fix = String::new();
    if let Some(version) = case.get("reviewed_version") {
        let file = dir.join(motioon_model::bundle::PROJECT_FILE);
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
        let main = doc["main"].clone();
        for comp in doc["compositions"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .filter(|c| c["id"] == main)
        {
            if let Some(layers) = comp["layers"].as_array_mut() {
                layers.extend(version["layers"].as_array().into_iter().flatten().cloned());
            }
        }
        std::fs::write(&file, serde_json::to_string_pretty(&doc)?)?;
        let session = Arc::new(Mutex::new(Session::open(&dir)?));
        let args = motioon_mcp::MotionReviewArgs::default();
        let (report, _) = motioon_mcp::MotioonServer::shared(session)
            .motion_review(args, || false)
            .map_err(|e| anyhow::anyhow!(e))?;
        let kind = version["finding"].as_str();
        let finding = report
            .findings
            .iter()
            .find(|f| kind.is_none_or(|k| f.kind == k))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "reviewed_version: the review found no {} finding",
                    kind.unwrap_or("")
                )
            })?;
        fix = format!(
            "Inspect Checks finding {} in {} at {}: {}. Call record_motion_decision with its id and the evidence before editing. If you confirm an unintended issue, fix only that issue and check the result again.",
            finding.key(),
            finding.format,
            finding.at,
            finding.detail
        );
        let made = dir.parent().expect("the edit is in its version's folder");
        version_record("20261113-090000", dir.clone(), Some(report)).save(made)?;
    }
    let session = Arc::new(Mutex::new(Session::open(&dir)?));
    if let Some(view) = case.get("editor") {
        // What the user has selected in the editor when asking ("this one").
        let selected = view["selected"].as_array().into_iter().flatten();
        session
            .lock()
            .unwrap()
            .set_editor_view(motioon_model::EditorView {
                selected: selected.filter_map(Value::as_str).map(Into::into).collect(),
                playhead: view["playhead"].as_str().unwrap_or("0s").parse()?,
                format: None,
                comp: None,
                jobs: Vec::new(),
            });
    }
    let before = session.lock().unwrap().project().clone();

    let mut conversation = Conversation::start(session.clone(), kind, None)?;
    conversation.set_model(model.map(str::to_string));
    // A case with an `answer` plays the person in the editor: ask_user is answered with it.
    if let Some(answer) = case.get("answer").and_then(Value::as_str) {
        let answer = answer.to_string();
        conversation.questions().answer_with(move |q| {
            q.choices
                .iter()
                .find(|c| c.label.to_lowercase().contains(&answer.to_lowercase()))
                .map(|c| motioon_mcp::Answer::Chose(c.label.clone()))
                .unwrap_or_else(|| motioon_mcp::Answer::Wrote(answer.clone()))
        });
    }

    let mut prompt = case["prompt"]
        .as_str()
        .unwrap_or_default()
        .replace("{finding}", &fix);
    if !attached.is_empty() {
        prompt = format!(
            "[Editor context: Attached image(s), saved in the project: {} (import_file adds one to the video).]\n\n{prompt}",
            attached.join(", ")
        );
    }
    let started = Instant::now();
    let deadline = started + TIMEOUT;
    let (mut reply, mut errors) = (String::new(), Vec::<String>::new());
    let mut context = None;
    // How the turn ended: the agent's stop reason, or why it was cut off. Like the editor
    // without the user's consent, only motioon tools run (the conversation refuses others).
    conversation.request("AI: eval", prompt, images);
    let stop: Result<StopReason, &str> = loop {
        match conversation.next(deadline) {
            Some(AgentEvent::MessageChunk(t)) => reply.push_str(&t),
            Some(AgentEvent::Usage { used, .. }) => context = Some(used),
            Some(AgentEvent::TurnEnded { stop }) => break Ok(stop),
            Some(AgentEvent::Error(e)) => errors.push(e),
            Some(AgentEvent::Exited) => break Err("agent exited"),
            Some(_) => {}
            None => {
                conversation.cancel();
                break Err("timed out");
            }
        }
    };
    let seconds = started.elapsed().as_secs_f32();
    conversation.end_group();
    let calls = conversation.calls().clone();
    // Checked with the renderer the agent used.
    let review = conversation.server().review(case["review_comp"].as_str());
    drop(conversation);

    let (project, inherited) = {
        let s = session.lock().unwrap();
        (s.project().clone(), s.inherited().clone())
    };
    if let Some(png) = &review.contact_sheet {
        std::fs::write(out.join(format!("{id}.png")), png)?;
    }
    std::fs::write(out.join(format!("{id}.layout.txt")), &review.layout)?;

    let mut failures = review.errors.clone();
    // Layout warnings stay visible; only explicitly named text is required to be clean.
    let ended_well = stop == Ok(StopReason::EndTurn);
    let stop = match &stop {
        Ok(reason) => reason.name(),
        Err(why) => why,
    }
    .to_string();
    if !ended_well {
        failures.push(format!("the turn did not end normally: {stop}"));
    }
    for e in &errors {
        failures.push(format!("agent error: {e}"));
    }
    // A case may allow some refused calls: `allowed_tool_errors` in prompts.json.
    let allowed = case["expect"]["allowed_tool_errors"].as_u64().unwrap_or(0) as usize;
    let failed = calls.failed();
    if failed.len() > allowed {
        failures.push(format!(
            "{} tool call(s) failed: {}",
            failed.len(),
            failed.join(", ")
        ));
    }
    for issue in project.validate(&inherited) {
        failures.push(format!("invalid document: {issue}"));
    }
    check(
        &case["expect"],
        &before,
        &project,
        &inherited,
        calls.count(),
        &mut failures,
    );
    check_workspace(&case["expect"], &dir, &project, &mut failures);
    check_versions(&case["expect"], &dir, &mut failures);
    check_motion_decision(&case["expect"], &dir, &mut failures);
    check_text_layout(
        &case["expect"],
        &project,
        &inherited,
        &review,
        &mut failures,
    );
    if let Some(want) = case["expect"]["project_name"].as_str()
        && project.name != want
    {
        failures.push(format!(
            "the project is called \"{}\", expected \"{want}\"",
            project.name
        ));
    }
    // A layer drawn over every other of its composition's top level (`on_top`: {comp, layer}),
    // however it got there (arrange_layer, or move_layer in apply_ops).
    if let (Some(comp), Some(layer)) = (
        case["expect"]["on_top"]["comp"].as_str(),
        case["expect"]["on_top"]["layer"].as_str(),
    ) {
        let top = project
            .composition(&comp.into())
            .and_then(|c| c.layers.iter().rev().find(|l| l.parent.is_none()))
            .map(|l| l.id.0.clone());
        if top.as_deref() != Some(layer) {
            failures.push(format!(
                "\"{layer}\" is not on top of {comp} (the top is {})",
                top.unwrap_or_default()
            ));
        }
    }
    // What the agent says back (an answer only a picture holds, say), any case.
    for want in case["expect"]["reply_contains"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !reply.to_lowercase().contains(&want.to_lowercase()) {
            failures.push(format!("the reply does not say \"{want}\""));
        }
    }
    if case["expect"]["asked"].as_bool() == Some(true) && !calls.used("ask_user") {
        failures.push("the agent did not ask the user (ask_user)".into());
    }
    for tool in case["expect"]["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str())
    {
        // "a|b": either of them (what matters is that it looked, not by which tool).
        if !tool.split('|').any(|t| calls.used(t)) {
            failures.push(format!(
                "the agent did not use {}",
                tool.replace('|', " or ")
            ));
        }
    }
    if let Some(sizes) = case["expect"]["exported_sizes"].as_array() {
        check_exports(sizes, out, started, &mut failures);
    }
    // Exported again during the run: a newer entry in the project's history of exports.
    if case["expect"]["exported_again"] == json!(true) {
        let again = motioon_model::exports::history(&dir)
            .unwrap_or_default()
            .iter()
            .any(|e| e.at > 1);
        if !again {
            failures.push("the video was not exported again (export_video)".into());
        }
    }
    if let Some(ext) = case["expect"]["exported_ext"].as_str() {
        let since = std::time::SystemTime::now() - started.elapsed();
        let written = std::fs::read_dir(out)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .any(|p| {
                p.extension().is_some_and(|e| e == ext)
                    && std::fs::metadata(&p)
                        .and_then(|m| m.modified())
                        .is_ok_and(|t| t >= since)
            });
        if !written {
            failures.push(format!("no .{ext} file was exported"));
        }
    }

    // The logo placed and nothing inside its clear space (`logo_clear`): the logo a layer of
    // the main composition, so an empty video does not pass, and no layout issue of the kind.
    if case["expect"]["logo_clear"] == json!(true) {
        let file = case["workspace"]["logo"]["file"]
            .as_str()
            .unwrap_or_default();
        let placed = project.main_composition().is_some_and(|c| {
            c.layers.iter().any(|l| match &l.kind {
                LayerKind::Image(i) => project
                    .asset(&i.asset)
                    .is_some_and(|a| a.path.ends_with(file)),
                _ => false,
            })
        });
        if !placed {
            failures.push(format!(
                "the logo ({file}) is not a layer of the main composition"
            ));
        }
        let inside: Vec<String> = review
            .issues
            .iter()
            .filter(|i| i.kind == motioon_mcp::layout::IssueKind::LogoClearSpace)
            .map(|i| format!("{}: {} by {} px", i.format, i.layer, i.amount_px))
            .collect();
        if !inside.is_empty() {
            failures.push(format!(
                "inside the logo's clear space: {}",
                inside.join(", ")
            ));
        }
    }
    Ok(Outcome {
        id: id.to_string(),
        seconds,
        context,
        tool_calls: calls.count(),
        tool_errors: failed.len(),
        rejected: calls.rejected(),
        stop,
        layers: project.compositions.iter().map(|c| c.layers.len()).sum(),
        layout_issues: review.layout_issues,
        review_status: review.status().into(),
        review_comp: review.composition,
        review_formats: review.formats,
        layout_details: review.issues,
        failures,
        reply,
        calls: calls
            .each()
            .map(|(title, failed)| {
                if failed {
                    format!("{title} (failed)")
                } else {
                    title.to_string()
                }
            })
            .collect(),
    })
}

/// Only named text in the reviewed composition is graded; unrelated fixture warnings stay warnings.
fn check_text_layout(
    expect: &Value,
    project: &Project,
    inherited: &Brand,
    review: &motioon_mcp::Review,
    failures: &mut Vec<String>,
) {
    let targets: Vec<&str> = expect["clean_text_layout"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if targets.is_empty() {
        return;
    }
    if !review.layout_complete || review.formats.is_empty() {
        failures.push(format!(
            "text layout was not checked in any enabled format of {}",
            review.composition
        ));
        return;
    }
    let plain = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    for target in targets {
        let mut found = false;
        for format in &review.formats {
            let (resolved, _) = project.for_format(&format.as_str().into(), inherited);
            let Some(comp) = resolved.composition(&review.composition.as_str().into()) else {
                continue;
            };
            for layer in &comp.layers {
                let LayerKind::Text(text) = &layer.kind else {
                    continue;
                };
                if plain(&text.text) != plain(target) {
                    continue;
                }
                found = true;
                for issue in review
                    .issues
                    .iter()
                    .filter(|i| i.format == *format && i.layer == layer.id.0)
                {
                    failures.push(format!(
                        "text \"{target}\" in {}/{format}, layer {}: {} {:.0} px",
                        review.composition,
                        issue.layer,
                        issue.kind.description(),
                        issue.amount_px
                    ));
                }
            }
        }
        if !found {
            failures.push(format!(
                "no text layer matches \"{target}\" in the enabled formats of {}",
                review.composition
            ));
        }
    }
}

/// The prompt's own expectations (`expect` in prompts.json) against the result.
fn check(
    expect: &Value,
    before: &Project,
    after: &Project,
    inherited: &Brand,
    tool_calls: usize,
    failures: &mut Vec<String>,
) {
    let layers: Vec<&motioon_model::Layer> =
        after.compositions.iter().flat_map(|c| &c.layers).collect();
    let as_json: Vec<Value> = layers
        .iter()
        .map(|l| serde_json::to_value(l).unwrap_or_default())
        .collect();
    // Texts as they are shown: `{{name}}` with the variable's value.
    let mut shown_doc = after.clone();
    shown_doc.resolve_bindings(inherited);
    let texts: Vec<&str> = shown_doc
        .compositions
        .iter()
        .flat_map(|c| &c.layers)
        .filter_map(|l| match &l.kind {
            LayerKind::Text(t) => Some(t.text.as_str()),
            _ => None,
        })
        .collect();

    // The wording matters, not the styling: agents set titles in capitals and break lines.
    let plain = |t: &str| {
        t.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    for wanted in expect["text"].as_array().into_iter().flatten() {
        let wanted = wanted.as_str().unwrap_or_default();
        // In one layer, or split over several ("NEW EPISODE" + "FRIDAY"): every word is shown.
        let all = plain(&texts.join(" "));
        let shown = texts.iter().any(|t| plain(t).contains(&plain(wanted)))
            || plain(wanted).split(' ').all(|word| all.contains(word));
        if !shown {
            failures.push(format!("no text layer contains \"{wanted}\""));
        }
    }
    if let Some(min) = expect["min_layers"].as_u64()
        && (layers.len() as u64) < min
    {
        failures.push(format!(
            "{} layer(s), expected at least {min}",
            layers.len()
        ));
    }
    if let Some(min) = expect["min_animated"].as_u64() {
        let animated = as_json
            .iter()
            .filter(|l| {
                let text = l.to_string();
                text.contains("\"keyframes\"")
                    || l["animators"].as_array().is_some_and(|a| !a.is_empty())
                    || l["expressions"].as_array().is_some_and(|a| !a.is_empty())
            })
            .count() as u64;
        if animated < min {
            failures.push(format!(
                "{animated} animated layer(s), expected at least {min}"
            ));
        }
    }
    if let Some(range) = expect["duration"].as_array()
        && let (Some(lo), Some(hi)) = (range[0].as_f64(), range[1].as_f64())
    {
        let d = after
            .main_composition()
            .map(|c| c.duration.as_secs_f64())
            .unwrap_or(0.0);
        if d < lo || d > hi {
            failures.push(format!("duration is {d:.1}s, expected {lo}–{hi}s"));
        }
    }
    for kind in expect["kinds"].as_array().into_iter().flatten() {
        if !as_json.iter().any(|l| &l["kind"] == kind) {
            failures.push(format!("no {kind} layer"));
        }
    }
    // Like `kinds`, but in the main composition only: the test project already has every kind
    // of layer somewhere.
    for kind in expect["main_kinds"].as_array().into_iter().flatten() {
        let found = after.main_composition().is_some_and(|c| {
            c.layers
                .iter()
                .any(|l| &serde_json::to_value(l).unwrap_or_default()["kind"] == kind)
        });
        if !found {
            failures.push(format!("no {kind} layer in the main composition"));
        }
    }
    // A picture behind the main scene: a layer, or the composition's own background media
    // (which fills every format without overrides, so agents rightly prefer it).
    if expect["main_picture"] == json!(true) {
        let found = after.main_composition().is_some_and(|c| {
            let background = serde_json::to_value(&c.background).unwrap_or_default();
            !background["media"].is_null()
                || c.layers
                    .iter()
                    .any(|l| matches!(l.kind, LayerKind::Image(_) | LayerKind::Video(_)))
        });
        if !found {
            failures.push("no picture in the main composition (layer or background)".into());
        }
    }
    // A script was kept for running again, and its parameters hold the data.
    if expect["saved_script"] == json!(true) && after.generators.is_empty() {
        failures.push("no script was saved (run_script save_as)".into());
    }
    if let Some(wanted) = expect["script_params"].as_array() {
        let params: String = after
            .generators
            .iter()
            .map(|g| g.params.to_string())
            .collect();
        for value in wanted.iter().filter_map(Value::as_str) {
            if !params.contains(value) {
                failures.push(format!("no saved script has {value} in its parameters"));
            }
        }
    }
    if expect["no_script"] == json!(true) && !after.generators.is_empty() {
        failures.push("a saved script is still there (remove_generator)".into());
    }
    // A file was brought into the project: an asset whose file name has this in it.
    if let Some(name) = expect["new_asset"].as_str() {
        let new = after
            .assets
            .iter()
            .any(|a| a.path.contains(name) && before.assets.iter().all(|b| b.id != a.id));
        if !new {
            failures.push(format!("no new asset from \"{name}\" (import_file)"));
        }
    }
    // The layers the request was about changed, and nothing else did ("this one").
    if let Some(wanted) = expect["only_changed"].as_array() {
        let wanted: Vec<&str> = wanted.iter().filter_map(Value::as_str).collect();
        let old: Vec<&motioon_model::Layer> =
            before.compositions.iter().flat_map(|c| &c.layers).collect();
        for layer in &layers {
            let same = old
                .iter()
                .find(|o| o.id == layer.id)
                .is_some_and(|o| o == layer);
            let id = layer.id.0.as_str();
            match (wanted.contains(&id), same) {
                (true, true) => failures.push(format!("layer \"{id}\" was not changed")),
                (false, false) => failures.push(format!("layer \"{id}\" was changed or added")),
                _ => {}
            }
        }
    }
    // A change made in one format alone: that format's override of the path holds `contains`,
    // and the layer itself (what the other formats show) is as it was.
    if let Some(want) = expect["format_override"].as_object() {
        let (format, layer, path) = (
            want["format"].as_str().unwrap_or_default(),
            want["layer"].as_str().unwrap_or_default(),
            want["path"].as_str().unwrap_or_default(),
        );
        let needle = want["contains"].as_str().unwrap_or_default();
        let held = after
            .formats
            .iter()
            .find(|f| f.id.0 == format)
            .and_then(|f| {
                f.overrides
                    .iter()
                    .find(|o| o.layer.0 == layer && o.path == path)
            })
            .is_some_and(|o| o.value.to_string().contains(needle));
        if !held {
            failures.push(format!(
                "{format} has no override of {layer}.{path} with \"{needle}\""
            ));
        }
        let find = |p: &Project| -> Option<motioon_model::Layer> {
            let (c, i) = p.find_layer(&layer.into())?;
            Some(c.layers[i].clone())
        };
        if find(after) != find(before) {
            failures.push(format!(
                "{layer} itself changed: the other formats show the change too"
            ));
        }
    }
    // Variables that must hold a value (a component filled in): id → text it contains.
    if let Some(vars) = expect["vars"].as_object() {
        for (id, want) in vars {
            let want = want.as_str().unwrap_or_default();
            let has = after
                .variables
                .iter()
                .find(|v| &v.id == id)
                .is_some_and(|v| {
                    serde_json::to_value(&v.value).is_ok_and(|j| j.to_string().contains(want))
                });
            if !has {
                failures.push(format!("variable {id} does not hold \"{want}\""));
            }
        }
    }
    // Something the layer's own JSON must contain: a binding, a variable placeholder.
    for want in expect["json"].as_array().into_iter().flatten() {
        // "contains": a text, or a list of texts of which one is enough (two ways to do it).
        let id = want["layer"].as_str();
        let needles: Vec<&str> = match &want["contains"] {
            Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
            v => vec![v.as_str().unwrap_or("")],
        };
        let needle = needles.join("\" or \"");
        let found = as_json
            .iter()
            .filter(|l| id.is_none_or(|id| l["id"] == json!(id)))
            .any(|l| {
                let text = l.to_string();
                needles.iter().any(|n| text.contains(n))
            });
        if !found {
            failures.push(format!(
                "layer {} does not contain \"{needle}\"",
                id.unwrap_or("(any)")
            ));
        }
    }
    for effect in expect["effects"].as_array().into_iter().flatten() {
        let name = effect.as_str().unwrap_or_default();
        if !layers
            .iter()
            .any(|l| l.effects.iter().any(|e| e.kind.id() == name))
        {
            failures.push(format!("no layer has a {name} effect"));
        }
    }
    if expect["styled_text"] == json!(true) {
        // One text with a styled part, or the highlight as a text layer of its own color.
        let spans = layers
            .iter()
            .any(|l| matches!(&l.kind, LayerKind::Text(t) if !t.spans.is_empty()));
        let colors: std::collections::HashSet<String> = as_json
            .iter()
            .filter(|l| l["kind"] == json!("text"))
            .map(|l| l["fills"].to_string())
            .collect();
        if !spans && colors.len() < 2 {
            failures.push("the highlighted part does not look different from the rest".into());
        }
    }
    if let Some(want) = expect["caption_lines"].as_u64() {
        // A captions layer with timed lines (an imported subtitle file), as many as the file has.
        let found: Vec<usize> = layers
            .iter()
            .filter_map(|l| match &l.kind {
                LayerKind::Captions(c) if !c.cues.is_empty() => Some(c.cues.len()),
                _ => None,
            })
            .collect();
        if !found.contains(&(want as usize)) {
            failures.push(format!(
                "caption layers with lines: {found:?}, expected one with {want}"
            ));
        }
    }
    if let Some(kind) = expect["masked"].as_str() {
        // A mask of that kind ("any" for any) with at least one layer showing through it.
        let ok = after.compositions.iter().any(|c| {
            let siblings = motioon_model::mask::sibling_masks(c);
            c.layers.iter().enumerate().any(|(i, l)| {
                l.mask
                    .is_some_and(|k| kind == "any" || format!("{k:?}").eq_ignore_ascii_case(kind))
                    && siblings.contains(&Some(i))
            })
        });
        if !ok {
            failures.push(format!("no {kind} mask with a layer under it"));
        }
    }
    if let Some(min) = expect["min_formats"].as_u64()
        && (after.formats.len() as u64) < min
    {
        failures.push(format!(
            "{} format(s), expected at least {min}",
            after.formats.len()
        ));
    }
    if let Some(ids) = expect["formats_off"].as_array() {
        // Turned off, not deleted: still there, off, with the overrides it had.
        for id in ids.iter().filter_map(Value::as_str) {
            let had = before.format(&id.into()).map_or(0, |f| f.overrides.len());
            match after.format(&id.into()) {
                None => failures.push(format!("format {id} was deleted, not turned off")),
                Some(f) if f.enabled => failures.push(format!("format {id} is still on")),
                Some(f) if f.overrides.len() != had => failures.push(format!(
                    "format {id} has {} override(s), had {had}",
                    f.overrides.len()
                )),
                Some(_) => {}
            }
        }
    }
    check_storyboard(expect, after, failures);
    check_craft(expect, after, failures);
    if let Some(max) = expect["max_tool_calls"].as_u64()
        && tool_calls as u64 > max
    {
        failures.push(format!("{tool_calls} tool calls, expected at most {max}"));
    }
    if let Some(allowed) = expect["unchanged_except"].as_array() {
        let allowed: Vec<&str> = allowed.iter().filter_map(Value::as_str).collect();
        let old: Vec<&motioon_model::Layer> =
            before.compositions.iter().flat_map(|c| &c.layers).collect();
        if old.len() != layers.len() {
            failures.push(format!(
                "layer count changed: {} → {}",
                old.len(),
                layers.len()
            ));
        }
        for layer in old {
            if allowed.contains(&layer.id.0.as_str()) {
                continue;
            }
            if !layers.contains(&layer) {
                failures.push(format!("layer \"{}\" was changed", layer.id));
            }
        }
    }
}

/// The record of a version already made, in 9:16, as a production writes it.
fn version_record(
    id: &str,
    bundle: PathBuf,
    motion_review: Option<productions::MotionReview>,
) -> productions::Record {
    let story = motioon_model::FormatPreset::find("9x16")
        .expect("a preset")
        .format("9x16");
    productions::Record {
        id: id.into(),
        phase: productions::Phase::Done,
        started: 1,
        finished: None,
        bundle,
        formats: vec![productions::FormatRecord::from_format(&story)],
        agent: Default::default(),
        motion_review,
        error: None,
    }
}

/// Where a case's project is: `<id>.motioon` in the run's folder, or inside a workspace
/// (`<id>.motioonspace/projects/<id>.motioon`) when the case has one.
fn bundle_dir(out: &Path, id: &str, case: &Value) -> PathBuf {
    if case.get("reviewed_version").is_some() {
        // The edit of a finished version, as the editor opens it to fix a finding.
        productions::edit_bundle(&productions::version_dir(
            &out.join(format!("{id}.motioon")),
            "20261113-090000",
        ))
    } else if case.get("workspace").is_some() || case["expect"].get("workspace_colors").is_some() {
        out.join(format!("{id}.motioonspace/projects/{id}.motioon"))
    } else {
        out.join(format!("{id}.motioon"))
    }
}

/// How many versions of the video are left (`versions_left`), and which ids must be gone
/// (`versions_gone`).
fn check_versions(expect: &Value, bundle: &Path, failures: &mut Vec<String>) {
    let ids: Vec<String> = productions::list(bundle)
        .into_iter()
        .map(|(dir, _)| {
            dir.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    if let Some(n) = expect["versions_left"].as_u64()
        && ids.len() as u64 != n
    {
        failures.push(format!(
            "{} version(s) left, expected {n}: {}",
            ids.len(),
            ids.join(", ")
        ));
    }
    for gone in expect["versions_gone"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if ids.iter().any(|i| i == gone) {
            failures.push(format!("version {gone} is still there"));
        }
    }
}

/// The decisions recorded on a reviewed version's findings (`motion_decision`: the ones
/// accepted, e.g. ["confirmed"]): at least one must be there, and each one of them.
fn check_motion_decision(expect: &Value, bundle: &Path, failures: &mut Vec<String>) {
    let Some(wanted) = expect["motion_decision"].as_array() else {
        return;
    };
    let dir =
        motioon_model::productions::review_dir(bundle.parent().unwrap_or(bundle), "decisions");
    let decisions: Vec<String> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| serde_json::from_slice::<Value>(&std::fs::read(e.path()).ok()?).ok())
        .map(|d| d["decision"].as_str().unwrap_or_default().to_string())
        .collect();
    if decisions.is_empty() {
        failures.push("no decision was recorded on the finding (record_motion_decision)".into());
    }
    for decision in decisions
        .iter()
        .filter(|d| !wanted.iter().any(|w| w == d.as_str()))
    {
        failures.push(format!(
            "the finding was recorded as {decision}, expected one of {wanted:?}"
        ));
    }
}

/// The workspace expectations: how many colors and type roles its design system has at least
/// (`workspace_colors`, `workspace_fonts`), words its guidelines must contain
/// (`guidelines_contains`), how many components and skills it has at least
/// (`workspace_components`, `workspace_skills`), the logo's files (`workspace_logo`: {"file",
/// "on_dark"}), the shared media's exact list or required files (`workspace_media`, `workspace_media_includes`), and how many layers are bound to the brand at least
/// (`brand_bindings`: a color `{"var": "brand.…"}` or a font `{"brand": …}`).
fn check_workspace(expect: &Value, bundle: &Path, after: &Project, failures: &mut Vec<String>) {
    let wants = [
        "workspace_colors",
        "workspace_fonts",
        "guidelines_contains",
        "workspace_components",
        "workspace_skills",
        "workspace_logo",
        "workspace_media",
        "workspace_media_includes",
        "skill_contains",
    ];
    if wants.iter().any(|k| expect.get(*k).is_some()) {
        let Some(dir) = motioon_model::workspace::find(bundle) else {
            failures.push("the project is not in a workspace".into());
            return;
        };
        let ws = match motioon_model::workspace::Workspace::load(&dir) {
            Ok(w) => w,
            Err(e) => {
                failures.push(format!("the workspace does not load: {e}"));
                return;
            }
        };
        if let Some(min) = expect["workspace_colors"].as_u64()
            && (ws.design_system.colors.len() as u64) < min
        {
            failures.push(format!(
                "the design system has {} color(s), expected at least {min}",
                ws.design_system.colors.len()
            ));
        }
        if let Some(min) = expect["workspace_fonts"].as_u64()
            && (ws.design_system.fonts.len() as u64) < min
        {
            failures.push(format!(
                "the design system has {} type role(s), expected at least {min}",
                ws.design_system.fonts.len()
            ));
        }
        // A type role's size the design system must hold (`workspace_type_sizes`: {"heading": 120}).
        for (id, want) in expect["workspace_type_sizes"]
            .as_object()
            .into_iter()
            .flatten()
        {
            let got = ws.design_system.font(id).and_then(|f| f.size);
            if got != want.as_f64() {
                failures.push(format!(
                    "type role {id} has size {got:?} in the design system, expected {want}"
                ));
            }
        }
        if let Some(min) = expect["workspace_components"].as_u64()
            && (ws.components.len() as u64) < min
        {
            failures.push(format!(
                "the workspace has {} component(s), expected at least {min}",
                ws.components.len()
            ));
        }
        // Text a skill must still hold (`skill_contains`: {"id": ["…"]}).
        for (id, wanted) in expect["skill_contains"].as_object().into_iter().flatten() {
            let text = ws
                .skills
                .iter()
                .find(|k| k.id == *id)
                .map(|k| k.text.clone())
                .unwrap_or_default();
            for w in wanted
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !text.contains(w) {
                    failures.push(format!("skill '{id}' no longer says \"{w}\""));
                }
            }
        }
        if let Some(min) = expect["workspace_skills"].as_u64()
            && (ws.skills.len() as u64) < min
        {
            failures.push(format!(
                "the workspace has {} skill(s), expected at least {min}",
                ws.skills.len()
            ));
        }
        for (key, got) in [("file", &ws.logo.file), ("on_dark", &ws.logo.on_dark)] {
            if let Some(want) = expect["workspace_logo"][key].as_str()
                && got != want
            {
                failures.push(format!(
                    "the logo's {key} is \"{got}\", expected \"{want}\""
                ));
            }
        }
        // The files the shared media must hold, no more (`workspace_media`).
        if let Some(want) = expect["workspace_media"].as_array() {
            let want: Vec<&str> = want.iter().filter_map(Value::as_str).collect();
            let got: Vec<&str> = ws.media.iter().map(|m| m.file.as_str()).collect();
            if got != want {
                failures.push(format!("the shared media is {got:?}, expected {want:?}"));
            }
        }
        for file in expect["workspace_media_includes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !ws.media.iter().any(|item| item.file == file) {
                failures.push(format!("the shared media does not contain {file:?}"));
            }
        }
        let text = ws.guidelines.to_lowercase();
        for want in expect["guidelines_contains"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !text.contains(&want.to_lowercase()) {
                failures.push(format!("the guidelines do not say \"{want}\""));
            }
        }
    }
    if let Some(min) = expect["brand_bindings"].as_u64() {
        let bound = after
            .compositions
            .iter()
            .flat_map(|c| &c.layers)
            .filter(|l| {
                let j = serde_json::to_string(l).unwrap_or_default();
                j.contains("\"var\":\"brand.") || j.contains("\"brand\":\"")
            })
            .count() as u64;
        if bound < min {
            failures.push(format!(
                "{bound} layer(s) bound to the brand, expected at least {min}"
            ));
        }
    }
}

/// Taste, as far as the document shows it: the brief states a direction
/// (`storyboard_direction`: true: Idea, Look, Rhythm and Banned), and the main composition
/// has at most so many craft findings of each kind (`craft_max`: {"still": 0,
/// "repeated_entrance": 0, "banned_move": 0}), measured as check_craft measures them.
fn check_craft(expect: &Value, after: &Project, failures: &mut Vec<String>) {
    use motioon_model::{craft, storyboard};
    if expect["storyboard_direction"].as_bool() == Some(true) {
        let missing = storyboard::direction(&after.storyboard).missing();
        if !missing.is_empty() {
            failures.push(format!("the brief has no {} line", missing.join(", ")));
        }
    }
    let Some(limits) = expect["craft_max"].as_object() else {
        return;
    };
    let Some(comp) = after.main_composition() else {
        failures.push("no main composition to judge the craft of".into());
        return;
    };
    let direction = storyboard::direction(&after.storyboard);
    let mut options = craft::CraftOptions {
        banned: direction.banned,
        ..Default::default()
    };
    if let Some(hold) = craft::max_hold(&direction.rhythm) {
        options.max_still = hold;
    }
    let findings = craft::review(after, comp, &options);
    for (kind, max) in limits {
        let max = max.as_u64().unwrap_or(0) as usize;
        let found: Vec<&craft::CraftFinding> =
            findings.iter().filter(|f| f.kind.id() == kind).collect();
        if found.len() > max {
            failures.push(format!(
                "{} {kind} finding(s), expected at most {max}: {}",
                found.len(),
                found
                    .iter()
                    .map(|f| f.detail.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }
    }
}

/// The storyboard expectations: how many scenes it has (`storyboard_scenes`) and how many of
/// them are on the timeline (`placed_scenes`), words it must contain (`storyboard_contains`),
/// scenes that must still be in it and on the timeline (`scenes_kept`), and how long placed
/// scenes are (`scene_lengths`: {"Hook": [1.7, 2.3]}).
fn check_storyboard(expect: &Value, after: &Project, failures: &mut Vec<String>) {
    use motioon_model::storyboard;
    let written = storyboard::scenes(&after.storyboard);
    let ranges = after
        .main_composition()
        .map(storyboard::ranges)
        .unwrap_or_default();
    if let Some(min) = expect["storyboard_scenes"].as_u64()
        && (written.len() as u64) < min
    {
        failures.push(format!(
            "the storyboard has {} scene(s), expected at least {min}",
            written.len()
        ));
    }
    if let Some(min) = expect["placed_scenes"].as_u64() {
        let placed = written
            .iter()
            .filter(|s| ranges.iter().any(|(n, ..)| *n == s.name))
            .count();
        if (placed as u64) < min {
            failures.push(format!(
                "{placed} storyboard scene(s) on the timeline, expected at least {min}"
            ));
        }
    }
    let text = after.storyboard.to_lowercase();
    for want in expect["storyboard_contains"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !text.contains(&want.to_lowercase()) {
            failures.push(format!("the storyboard does not say \"{want}\""));
        }
    }
    for name in expect["scenes_kept"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let kept = written.iter().any(|s| s.name == name)
            && ranges.iter().any(|(n, a, b)| *n == name && b > a);
        if !kept {
            failures.push(format!(
                "scene \"{name}\" is no longer in the storyboard and on the timeline"
            ));
        }
    }
    for (name, range) in expect["scene_lengths"].as_object().into_iter().flatten() {
        let (lo, hi) = (
            range[0].as_f64().unwrap_or(0.0),
            range[1].as_f64().unwrap_or(f64::MAX),
        );
        match ranges.iter().find(|(n, ..)| n == name) {
            Some((_, a, b)) => {
                let len = (*b - *a).as_secs_f64();
                if len < lo || len > hi {
                    failures.push(format!(
                        "scene \"{name}\" is {len:.2}s, expected {lo}–{hi}s"
                    ));
                }
            }
            None => failures.push(format!("scene \"{name}\" is not on the timeline")),
        }
    }
}

/// `exported_sizes`: the .mp4 files written next to the project during this case, by size
/// ([[1080, 1920], ...] in any order).
fn check_exports(sizes: &[Value], out: &Path, started: Instant, failures: &mut Vec<String>) {
    let since = std::time::SystemTime::now() - started.elapsed();
    let mut found: Vec<(u32, u32)> = std::fs::read_dir(out)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "mp4"))
        .filter(|p| {
            std::fs::metadata(p)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t >= since)
        })
        .filter_map(|p| motioon_media::probe(&p).ok())
        .map(|i| (i.width, i.height))
        .collect();
    let mut want: Vec<(u32, u32)> = sizes
        .iter()
        .filter_map(|s| Some((s[0].as_u64()? as u32, s[1].as_u64()? as u32)))
        .collect();
    found.sort();
    want.sort();
    if found != want {
        failures.push(format!("exported {found:?}, expected {want:?}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use motioon_mcp::layout::{IssueKind, LayoutIssue};

    fn project_and_review() -> (Project, motioon_mcp::Review) {
        let mut doc = empty_project();
        doc["formats"].as_array_mut().unwrap().push(json!({
            "id":"1x1", "name":"Square", "width":1080, "height":1080
        }));
        doc["compositions"][0]["layers"] = json!([
            {"id":"other-focus", "kind":"text", "text":"FOCUS", "size":100}
        ]);
        doc["compositions"].as_array_mut().unwrap().push(json!({
            "id":"media", "name":"Media", "duration":"4s", "layers":[
                {"id":"new-focus", "kind":"text", "text":"  Focus\n", "size":100},
                {"id":"legacy", "kind":"text", "text":"Existing fixture", "size":100}
            ]
        }));
        let issues = vec![
            LayoutIssue {
                format: "9x16".into(),
                layer: "legacy".into(),
                kind: IssueKind::OutsideCanvas,
                amount_px: 300.0,
                first_at: motioon_model::Time::ZERO,
                with: None,
                edge: None,
                shift: None,
                position: None,
                by: None,
                crowded: false,
            },
            LayoutIssue {
                format: "1x1".into(),
                layer: "new-focus".into(),
                kind: IssueKind::TextOutsideSafeArea,
                amount_px: 21.0,
                first_at: motioon_model::Time::ZERO,
                with: None,
                edge: None,
                shift: None,
                position: None,
                by: None,
                crowded: false,
            },
        ];
        (
            serde_json::from_value(doc).unwrap(),
            motioon_mcp::Review {
                composition: "media".into(),
                layout: "human wording is not parsed".into(),
                layout_issues: issues.len(),
                formats: vec!["9x16".into(), "1x1".into()],
                issues,
                layout_complete: true,
                contact_sheet: None,
                errors: Vec::new(),
            },
        )
    }

    #[test]
    fn target_text_layout_fails_without_penalizing_existing_fixture_warnings() {
        let (project, mut review) = project_and_review();
        let expect = json!({"clean_text_layout":["FOCUS"]});
        let mut failures = Vec::new();
        check_text_layout(&expect, &project, Brand::empty(), &review, &mut failures);
        assert_eq!(failures.len(), 1);
        assert!(
            failures[0].contains("media/1x1") && failures[0].contains("21 px"),
            "{failures:?}"
        );
        review.issues.retain(|i| i.layer == "legacy");
        failures.clear();
        check_text_layout(&expect, &project, Brand::empty(), &review, &mut failures);
        assert!(
            failures.is_empty(),
            "fixture warnings are not target-text failures"
        );
        let (_, review) = project_and_review();
        check_text_layout(&json!({}), &project, Brand::empty(), &review, &mut failures);
        assert!(failures.is_empty(), "the rubric is opt-in");
    }

    #[test]
    fn text_layout_requires_its_composition_and_checks_only_reviewed_formats() {
        let (mut project, mut review) = project_and_review();
        let expect = json!({"clean_text_layout":["FOCUS"]});
        let mut failures = Vec::new();
        review.formats = vec!["9x16".into()];
        check_text_layout(&expect, &project, Brand::empty(), &review, &mut failures);
        assert!(
            failures.is_empty(),
            "unreviewed formats are not silently graded"
        );
        project
            .compositions
            .iter_mut()
            .find(|c| c.id.0 == "media")
            .unwrap()
            .layers
            .retain(|l| l.id.0 != "new-focus");
        check_text_layout(&expect, &project, Brand::empty(), &review, &mut failures);
        assert_eq!(failures.len(), 1);
        assert!(
            failures[0].contains("no text layer matches"),
            "same text in main is outside this review"
        );
        failures.clear();
        review.layout_complete = false;
        check_text_layout(&expect, &project, Brand::empty(), &review, &mut failures);
        assert_eq!(failures.len(), 1);
        assert!(failures[0].contains("was not checked"));
        failures.clear();
        review.layout_complete = true;
        review.formats.clear();
        check_text_layout(&expect, &project, Brand::empty(), &review, &mut failures);
        assert_eq!(review.status(), "no_enabled_formats");
        assert!(failures[0].contains("was not checked"));
    }
}
