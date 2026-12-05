//! motioon command-line tool: headless rendering and validation.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use motioon_media::{BatchOutcome, ExportJob, export_batch, export_video, parse_fps, plan_batch};
use motioon_model::{CompId, FormatId, Fps, LayerKind, Project, Time};

#[derive(Parser)]
#[command(name = "motioon", version, about = "motioon headless rendering tool")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args)]
struct Target {
    /// Project bundle (Name.motioon/) or project.json
    project: PathBuf,
    /// Composition ID (default: the project's main composition)
    #[arg(long)]
    comp: Option<String>,
    /// Format ID (default: the first format)
    #[arg(long)]
    format: Option<String>,
    /// Resolution multiplier (e.g. 0.5 = half resolution)
    #[arg(long, default_value_t = 1.0)]
    scale: f64,
    /// A project variable: --var product="Iced Latte" (can be given multiple times)
    #[arg(long = "var", value_name = "ID=VALUE")]
    vars: Vec<String>,
}

/// Applies `--var id=value` assignments to the project; the value is interpreted according to the variable's type.
fn apply_vars(project: &mut Project, vars: &[String]) -> Result<()> {
    use motioon_model::Variable;
    for kv in vars {
        let (id, raw) = kv
            .split_once('=')
            .ok_or_else(|| anyhow!("--var must be in the form 'id=value': {kv}"))?;
        let existing = project
            .variables
            .iter()
            .find(|v| v.id == id)
            .ok_or_else(|| {
                let known: Vec<&str> = project.variables.iter().map(|v| v.id.as_str()).collect();
                anyhow!("no variable named '{id}'. Variables: {}", known.join(", "))
            })?;
        let value = existing
            .value
            .parse_like(raw, |text| text.parse().ok())
            .map_err(|e| anyhow!("'{id}': {e}"))?;
        let variable = Variable {
            id: id.to_string(),
            name: existing.name.clone(),
            value,
        };
        motioon_model::command::apply(project, motioon_model::Command::SetVariable { variable })?;
    }
    Ok(())
}

#[derive(Subcommand)]
enum Command {
    /// Renders the composition to a video file (or one per format with --formats)
    Render {
        #[command(flatten)]
        target: Target,
        /// Output file (.mp4, .mov for ProRes); not with --formats
        #[arg(
            short,
            long,
            required_unless_present = "formats",
            conflicts_with = "formats"
        )]
        output: Option<PathBuf>,
        /// Several formats at once: "9x16,1x1,16x9" or "all" (the formats that are on). One
        /// file per format,
        /// "<project>-<format>.mp4" in --out-dir; a name already taken gets "-2"
        #[arg(long, value_delimiter = ',', conflicts_with = "format")]
        formats: Vec<String>,
        /// Folder for --formats (default: the current folder)
        #[arg(long, requires = "formats")]
        out_dir: Option<PathBuf>,
        /// Frame rate: "30", "60" or "30000/1001"
        #[arg(long, default_value = "30")]
        fps: String,
        /// bit/s (default: based on resolution)
        #[arg(long)]
        bitrate: Option<u32>,
        /// h264 (plays everywhere), hevc (smaller) or prores4444 (.mov with transparency:
        /// the composition's background is left out)
        #[arg(long, default_value = "h264")]
        codec: String,
    },
    /// Saves a single frame as PNG
    Frame {
        #[command(flatten)]
        target: Target,
        /// Time, e.g. "1.5s", "250ms", "00:02.000"
        #[arg(long, default_value = "0s")]
        at: String,
        /// Output file (.png)
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Loads and validates the project
    Validate { project: PathBuf },
    /// Exposes the project to AI agents as an MCP server (stdin/stdout)
    Mcp { project: PathBuf },
    /// Imports image / video / audio files into the project as assets
    Import {
        project: PathBuf,
        /// Files to import (an .srt becomes a captions layer)
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Also add images and videos to the main composition as layers
        #[arg(long)]
        layer: bool,
    },
    /// Write a captions layer as an .srt subtitle file
    ExportSrt {
        project: PathBuf,
        /// The captions layer
        #[arg(long)]
        layer: String,
        /// Output file (.srt)
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Generate a captions layer from the speech in an audio/video layer (on device)
    Captions {
        project: PathBuf,
        /// Layer containing the speech (in the main composition)
        #[arg(long)]
        layer: String,
        /// Language: tr-TR, en-US... (default: system language)
        #[arg(long)]
        locale: Option<String>,
        /// Style: pop, highlight, karaoke, box, reveal
        #[arg(long, default_value = "pop")]
        style: String,
        /// Hard-to-recognize proper name (repeatable): --hint motioon
        #[arg(long)]
        hint: Vec<String>,
    },
    /// Say what the app sees and hears in media files: the description and tags a file gets
    /// when it joins a workspace's shared media
    Describe { files: Vec<PathBuf> },
    /// Print the tempo and beat times (composition seconds) of an audio/video layer
    Beats {
        project: PathBuf,
        #[arg(long)]
        layer: String,
    },
    /// Reframe a video layer for a format by tracking the subject (as that format's overrides)
    Reframe {
        project: PathBuf,
        #[arg(long)]
        layer: String,
        /// Target format ID
        #[arg(long)]
        format: String,
    },
    /// Lift the subject of an image layer off its background and add it as a new aligned layer on top
    Lift {
        project: PathBuf,
        #[arg(long)]
        layer: String,
    },
}

fn main() {
    // For the speech recognition permission (unbundled binary): see motioon_media::become_responsible_process.
    motioon_media::become_responsible_process();
    if let Err(err) = run(Cli::parse()) {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Mcp { project } => tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?
            .block_on(motioon_mcp::serve_stdio(project)),
        Command::Import {
            project,
            files,
            layer,
        } => import(&project, &files, layer),
        Command::ExportSrt {
            project,
            layer,
            output,
        } => export_srt(&project, &layer, &output),
        Command::Captions {
            project,
            layer,
            locale,
            style,
            hint,
        } => captions(&project, &layer, locale, &style, hint),
        Command::Describe { files } => {
            for file in files {
                let seen = motioon_media::describe_path(&file)?;
                println!(
                    "{}: {} [{}]",
                    file.display(),
                    seen.description,
                    seen.tags.join(", ")
                );
            }
            Ok(())
        }
        Command::Beats { project, layer } => {
            let p = motioon_model::Loaded::open(&project)?.project;
            let comp = p.main_composition().context("no main composition")?;
            let (a, _) = motioon_media::beats_for_layer(
                &p,
                &motioon_model::bundle_dir(&project),
                comp,
                &layer.as_str().into(),
            )?;
            println!("tempo: {} BPM, {} beats", a.tempo, a.beats.len());
            if !a.is_rhythmic() {
                println!("warning: no clear rhythm (may be speech or non-rhythmic audio)");
            }
            let list: Vec<String> = a
                .beats
                .iter()
                .zip(&a.strengths)
                .map(|(t, s)| format!("{t:.3}s ({s:.2})"))
                .collect();
            println!("beats: {}", list.join(", "));
            Ok(())
        }
        Command::Reframe {
            project,
            layer,
            format,
        } => {
            let mut session = motioon_model::Session::open(&project)?;
            let p = session.project().clone();
            let comp = p.main_composition().context("no main composition")?;
            let f = p
                .format_or_list(&format.as_str().into())
                .map_err(anyhow::Error::msg)?;
            let (commands, path, samples) = motioon_media::reframe_commands(
                &p,
                &motioon_model::bundle_dir(&project),
                comp,
                &layer.as_str().into(),
                f,
            )?;
            session
                .execute("Reframe", commands)
                .map_err(|e| anyhow!("{e}"))?;
            println!(
                "subject found in {samples} frames; scale {}, {} position keyframes (written to format '{format}')",
                path.scale,
                path.keys.len()
            );
            Ok(())
        }
        Command::Lift { project, layer } => {
            let mut session = motioon_model::Session::open(&project)?;
            let p = session.project().clone();
            let comp = p.main_composition().context("no main composition")?;
            let (commands, id) = motioon_media::lift_subject_commands(
                &p,
                &motioon_model::bundle_dir(&project),
                comp,
                &layer.as_str().into(),
            )?;
            session
                .execute("Lift subject", commands)
                .map_err(|e| anyhow!("{e}"))?;
            println!("added layer '{id}' (subject, transparent background)");
            Ok(())
        }
        Command::Validate { project } => {
            let p = motioon_model::Loaded::open(&project)?.project;
            let comps = p.compositions.len();
            let layers: usize = p.compositions.iter().map(|c| c.layers.len()).sum();
            println!(
                "valid: {comps} compositions, {layers} layers, {} formats",
                p.formats.len()
            );
            Ok(())
        }
        Command::Frame { target, at, output } => {
            let t: Time = at.parse()?;
            let job = job_for(&target)?;
            job.render_frame(t, motioon_media::PixelOrder::Rgba)?
                .save(&output)
                .with_context(|| format!("could not write {}", output.display()))?;
            println!(
                "{} ({}×{}, t={t})",
                output.display(),
                job.frame.size.0,
                job.frame.size.1
            );
            Ok(())
        }
        Command::Render {
            target,
            output,
            formats,
            out_dir,
            fps,
            bitrate,
            codec,
        } => {
            let fps = parse_fps(&fps)?;
            let codec = motioon_media::Codec::parse(&codec)?;
            match output {
                Some(output) => {
                    let mut job = job_for(&target)?;
                    job.codec = codec;
                    render_video(&job, fps, bitrate, &output)
                }
                None => render_formats(&target, &formats, out_dir, fps, bitrate, codec),
            }
        }
    }
}

/// The project (with its workspace) with `--var` values applied, and the bundle its asset
/// paths are relative to.
fn load_target(target: &Target) -> Result<(motioon_model::Loaded, PathBuf)> {
    let mut loaded = motioon_model::Loaded::open(&target.project)?;
    apply_vars(&mut loaded.project, &target.vars)?;
    Ok((loaded, motioon_model::bundle_dir(&target.project)))
}

fn job_for(target: &Target) -> Result<ExportJob> {
    let (loaded, root) = load_target(target)?;
    let format = target.format.clone().map(FormatId);
    let (job, skipped) = ExportJob::new(
        &loaded.project,
        loaded.inherited(),
        root,
        format.as_ref(),
        target.comp.clone().map(CompId),
        target.scale,
    )?;
    for s in skipped {
        eprintln!("warning: could not apply override: {s}");
    }
    Ok(job)
}

fn import(project: &Path, files: &[PathBuf], with_layer: bool) -> Result<()> {
    use motioon_media::Imported;
    let mut session = motioon_model::Session::open(project)?;
    let p = session.project().clone();
    let place = motioon_media::Placement::main(&p).context("the project has no formats")?;
    let import = motioon_media::import_commands(
        &p,
        &motioon_model::bundle_dir(project),
        files,
        place,
        with_layer,
    );
    // A file that can't be read stops the whole import before anything is changed.
    for (f, result) in &import.files {
        match result {
            Ok(Imported::Media { asset, .. }) => println!(
                "{} → {} ({:?}, {}×{}{})",
                f.display(),
                asset.id,
                asset.kind,
                asset.width,
                asset.height,
                asset.duration.map(|d| format!(", {d}")).unwrap_or_default()
            ),
            Ok(Imported::Subtitles { layer, lines, .. }) => {
                println!("{} → captions layer {layer} ({lines} lines)", f.display())
            }
            Err(e) => bail!("{}: {e:#}", f.display()),
        }
    }
    session
        .execute("Import", import.commands)
        .map_err(|e| anyhow!("{e}"))?;
    Ok(())
}

fn export_srt(project: &Path, id: &str, output: &Path) -> Result<()> {
    let p = motioon_model::Loaded::open(project)?.project;
    let (comp, i) = p
        .find_layer(&id.into())
        .with_context(|| format!("no layer '{id}'"))?;
    let layer = &comp.layers[i];
    let LayerKind::Captions(c) = &layer.kind else {
        bail!("'{id}' is not a captions layer");
    };
    let lines = c.lines();
    std::fs::write(output, motioon_model::srt::write(&lines, layer.start))
        .with_context(|| format!("could not write {}", output.display()))?;
    println!("{}: {} lines", output.display(), lines.len());
    Ok(())
}

fn captions(
    project: &Path,
    source: &str,
    locale: Option<String>,
    style: &str,
    hints: Vec<String>,
) -> Result<()> {
    use motioon_model::{CaptionStyle, Command as Cmd, LayerId, Session};
    let style = CaptionStyle::from_id(style)
        .ok_or_else(|| anyhow!("unknown style '{style}' ({})", CaptionStyle::options()))?;
    let mut session = Session::open(project)?;
    let bundle = motioon_model::bundle_dir(project);
    let p = session.project().clone();
    let comp = p.main_composition().context("no main composition")?;
    let id = p.unique_layer_id("captions");
    let layer = motioon_media::captions_for_layer(
        &p,
        &bundle,
        comp,
        &LayerId::from(source),
        p.main_format().context("the project has no formats")?,
        &motioon_media::CaptionOptions {
            locale,
            hints,
            style,
        },
        &id,
    )?;
    let LayerKind::Captions(c) = &layer.kind else {
        unreachable!()
    };
    println!(
        "{} words ({}): {}",
        c.words.len(),
        c.language.as_deref().unwrap_or("?"),
        c.transcript()
    );
    session
        .execute(
            "Generate captions",
            vec![Cmd::AddLayer {
                comp: comp.id.clone(),
                index: None,
                overrides: Vec::new(),
                layer: Box::new(layer),
            }],
        )
        .map_err(|e| anyhow!("{e}"))?;
    println!("added layer '{id}'");
    Ok(())
}

fn render_video(job: &ExportJob, fps: Fps, bitrate: Option<u32>, output: &Path) -> Result<()> {
    let mut last_report = Instant::now();
    let stats = export_video(
        job,
        fps,
        bitrate,
        output,
        Some(&job.root),
        &mut |done, total| {
            if last_report.elapsed() > Duration::from_secs(1) {
                eprintln!("  {done}/{total} frames");
                last_report = Instant::now();
            }
            true
        },
    )?;
    if let Some(e) = &stats.unrecorded {
        eprintln!("warning: not added to the project's history of exports: {e}");
    }
    let duration = job.frame_count(fps)? as f64 / fps.as_f64();
    println!(
        "{}: {} frames, {}×{} @ {} fps, {:.1} MB",
        output.display(),
        stats.frames,
        job.frame.size.0,
        job.frame.size.1,
        fps.as_f64(),
        stats.bytes as f64 / 1e6
    );
    println!(
        "time: {:.2}s total (render {:.2}s, encode {:.2}s) — {:.1}× real time",
        stats.total.as_secs_f64(),
        stats.render.as_secs_f64(),
        stats.encode.as_secs_f64(),
        duration / stats.total.as_secs_f64()
    );
    Ok(())
}

/// `render --formats`: every format from one load of the project, one after another; a
/// format that fails doesn't stop the others, and the command fails at the end if any did.
fn render_formats(
    target: &Target,
    formats: &[String],
    out_dir: Option<PathBuf>,
    fps: Fps,
    bitrate: Option<u32>,
    codec: motioon_media::Codec,
) -> Result<()> {
    let (loaded, root) = load_target(target)?;
    let project = &loaded.project;
    let ids = project.formats_named(formats);
    let folder = out_dir.unwrap_or_else(|| PathBuf::from("."));
    let items = plan_batch(
        project,
        loaded.inherited(),
        root.clone(),
        &ids,
        &motioon_media::BatchSettings {
            comp: target.comp.clone().map(CompId),
            scale: target.scale,
            codec,
        },
        &folder,
        &project.name,
    )?;
    let mut last_report = Instant::now();
    let outcomes = export_batch(&items, fps, bitrate, Some(&root), &mut |p| {
        if p.done == 0 {
            eprintln!(
                "{}/{} · {}",
                p.index + 1,
                p.count,
                items[p.index].job.frame.format.id.0
            );
        } else if last_report.elapsed() > Duration::from_secs(1) {
            eprintln!("  {}/{} frames", p.done, p.total);
            last_report = Instant::now();
        }
        true
    });
    let mut failed = 0;
    for (item, outcome) in items.iter().zip(&outcomes) {
        for s in &item.skipped {
            eprintln!(
                "warning: {}: could not apply override: {s}",
                item.job.frame.format.id.0
            );
        }
        match outcome {
            BatchOutcome::Done(stats) => {
                println!(
                    "{}: {} frames, {}×{} @ {} fps, {:.1} MB",
                    stats.output.display(),
                    stats.frames,
                    item.job.frame.size.0,
                    item.job.frame.size.1,
                    fps.as_f64(),
                    stats.bytes as f64 / 1e6
                );
                if let Some(e) = &stats.unrecorded {
                    eprintln!("warning: not added to the project's history of exports: {e}");
                }
            }
            BatchOutcome::Failed(e) => {
                failed += 1;
                eprintln!("error: {}: {e}", item.job.frame.format.id.0);
            }
            BatchOutcome::Cancelled | BatchOutcome::NotStarted => failed += 1,
        }
    }
    if failed > 0 {
        bail!("{failed} of {} formats failed", items.len());
    }
    Ok(())
}
