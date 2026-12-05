//! Exporting a composition as a video file: the command line, the editor and MCP use the same
//! path.
//!
//! Frames are rendered in order and encoded with the job's codec (H.264, HEVC or ProRes 4444),
//! while audio is mixed and encoded to AAC.
//! Progress is reported through a callback; if the callback returns `false`, the export is
//! cancelled and the partial file is deleted.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use motioon_engine::PixelOrder;
use motioon_model::naming::{SlugStyle, slug, unique_id};
use motioon_model::{Brand, CompId, Format, FormatId, Fps, Project, Time};

use crate::frame::{Backdrop, FrameDrawer, Framing};
use crate::{Codec, EncoderOptions, Mixer, VideoEncoder, to_frames};

/// A ready-made way to export: which shape of format it is for, the resolution, the frame
/// rate and the quality, named for where the video goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExportPreset {
    pub id: &'static str,
    pub name: &'static str,
    /// What it is for, in a few words.
    pub note: &'static str,
    /// Width:height of the formats it fits, best first (empty: any format).
    pub aspects: &'static [(u32, u32)],
    pub scale: f64,
    pub fps: u32,
    /// Video bitrate in Mbit/s (`None`: the encoder's choice for the size).
    pub mbps: Option<f64>,
}

/// The sizes an export or a download is made at (a multiplier of the format's pixels), as
/// the choices name them.
pub const SCALES: [(f64, &str); 3] = [(0.5, "½×"), (1.0, "1×"), (2.0, "2×")];
/// The frame rates an export or a download is made at.
pub const FPS_CHOICES: [u32; 3] = [24, 30, 60];

/// A size as the choices name it: the nearest of [`SCALES`], between two the one nearer the
/// format's own size.
pub fn scale_label(scale: f64) -> &'static str {
    let off = |s: f64, from: f64| (s - from).abs();
    SCALES
        .iter()
        .min_by(|a, b| {
            off(a.0, scale)
                .total_cmp(&off(b.0, scale))
                .then(off(a.0, 1.0).total_cmp(&off(b.0, 1.0)))
        })
        .map_or("1×", |&(_, name)| name)
}

pub const EXPORT_PRESETS: [ExportPreset; 6] = [
    ExportPreset {
        id: "social",
        name: "TikTok · Reels · Shorts",
        note: "vertical, 30 fps, high quality",
        aspects: &[(9, 16)],
        scale: 1.0,
        fps: 30,
        mbps: Some(14.0),
    },
    ExportPreset {
        id: "youtube",
        name: "YouTube",
        note: "landscape, 30 fps",
        aspects: &[(16, 9)],
        scale: 1.0,
        fps: 30,
        mbps: Some(16.0),
    },
    ExportPreset {
        id: "feed",
        name: "Instagram feed",
        note: "4:5 or square, 30 fps",
        aspects: &[(4, 5), (1, 1)],
        scale: 1.0,
        fps: 30,
        mbps: Some(10.0),
    },
    ExportPreset {
        id: "smooth",
        name: "Smooth motion",
        note: "60 fps, any format",
        aspects: &[],
        scale: 1.0,
        fps: 60,
        mbps: Some(20.0),
    },
    ExportPreset {
        id: "review",
        name: "Quick review",
        note: "half size, small file to send",
        aspects: &[],
        scale: 0.5,
        fps: 24,
        mbps: Some(3.0),
    },
    ExportPreset {
        id: "master",
        name: "Master",
        note: "twice the size, for editing elsewhere",
        aspects: &[],
        scale: 2.0,
        fps: 30,
        mbps: Some(40.0),
    },
];

/// The preset with this id; an error lists them.
pub fn export_preset(id: &str) -> Result<&'static ExportPreset> {
    EXPORT_PRESETS.iter().find(|p| p.id == id).ok_or_else(|| {
        let ids: Vec<&str> = EXPORT_PRESETS.iter().map(|p| p.id).collect();
        anyhow!("unknown export preset '{id}'. Options: {}", ids.join(", "))
    })
}

impl ExportPreset {
    /// The format of the project it fits: the one on canvas if it fits, else the first one
    /// that is on and fits (`None` when no format has its shape).
    pub fn format_for<'p>(
        &self,
        project: &'p Project,
        current: Option<&FormatId>,
    ) -> Option<&'p Format> {
        let fits = |f: &Format| {
            self.aspects.is_empty()
                || self.aspects.iter().any(|&(w, h)| {
                    (f.width as f64 / f.height as f64 - w as f64 / h as f64).abs() < 0.01
                })
        };
        let rank = |f: &Format| {
            self.aspects
                .iter()
                .position(|&(w, h)| {
                    (f.width as f64 / f.height as f64 - w as f64 / h as f64).abs() < 0.01
                })
                .unwrap_or(0)
        };
        if let Some(f) = current
            .and_then(|id| project.format(id))
            .filter(|f| fits(f) && rank(f) == 0)
        {
            return Some(f);
        }
        project
            .formats
            .iter()
            .filter(|f| f.enabled && fits(f))
            .min_by_key(|f| rank(f))
    }

    /// Bits per second for the encoder.
    pub fn bitrate(&self) -> Option<u32> {
        self.mbps.map(|m| (m * 1_000_000.0) as u32)
    }
}

/// A job prepared for rendering: what its frames show and at what size, where its media is
/// and how it is compressed.
#[derive(Clone)]
pub struct ExportJob {
    pub frame: Framing,
    /// Project package that asset paths are relative to.
    pub root: PathBuf,
    /// How the picture is compressed (H.264 unless set). With transparency (ProRes 4444)
    /// the composition's background is left out.
    pub codec: Codec,
}

impl ExportJob {
    /// Without `format`, the main format; `scale` is the resolution multiplier (0–4]. The
    /// second value is the overrides that could not be applied. `inherited` is the brand kit
    /// of the project's workspace, under its own.
    pub fn new(
        project: &Project,
        inherited: &Brand,
        root: PathBuf,
        format: Option<&FormatId>,
        comp: Option<CompId>,
        scale: f64,
    ) -> Result<(Self, Vec<String>)> {
        let (frame, skipped) = Framing::new(project, inherited, format, comp, scale)?;
        Ok((
            Self {
                frame,
                root,
                codec: Codec::H264,
            },
            skipped,
        ))
    }

    /// What shows where nothing is drawn: nothing when the codec keeps transparency.
    fn backdrop(&self) -> Backdrop {
        if self.codec.has_alpha() {
            Backdrop::Transparent
        } else {
            Backdrop::Opaque
        }
    }

    /// A drawer for the job's frames, reading its media.
    fn drawer(&self, order: PixelOrder) -> FrameDrawer {
        let mut drawer = FrameDrawer::new(order);
        drawer.set_root(&self.root);
        drawer
    }

    /// Number of frames in the composition (including the last partial frame).
    pub fn frame_count(&self, fps: Fps) -> Result<i64> {
        let comp = self.frame.composition()?;
        let mut frames = comp.duration.to_frame(fps);
        if Time::from_frame(frames, fps) < comp.duration {
            frames += 1;
        }
        Ok(frames)
    }

    /// Renders a single frame, its pixels in `order`.
    pub fn render_frame(&self, t: Time, order: PixelOrder) -> Result<image::RgbaImage> {
        self.drawer(order).draw(&self.frame, t, self.backdrop())
    }
}

/// Summary of an export.
#[derive(Clone, Debug)]
pub struct ExportStats {
    /// The published file (a batch may choose another name if one was taken meanwhile).
    pub output: PathBuf,
    pub frames: i64,
    pub bytes: u64,
    pub total: Duration,
    pub render: Duration,
    pub encode: Duration,
    /// Why the file is not in the project's history of exports (`None`: it is, or no history
    /// was asked for).
    pub unrecorded: Option<String>,
}

/// Error of a cancelled export (distinguished with `err.is::<Cancelled>()`).
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("export cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// Writes the composition to the `output` file in the job's codec. `progress(done, total)` is called
/// after every frame and before publication; if it returns `false`, the export stops and
/// a [`Cancelled`] error is returned. The old file stays until its replacement is complete.
/// The file written goes into the history of exports of the project at `history` (a bundle;
/// `None` for a file that is not one of its videos), with the design system it was made with.
pub fn export_video(
    job: &ExportJob,
    fps: Fps,
    bitrate: Option<u32>,
    output: &Path,
    history: Option<&Path>,
    progress: &mut dyn FnMut(i64, i64) -> bool,
) -> Result<ExportStats> {
    let mut stats = export_staged(job, fps, bitrate, output, true, progress)?;
    stats.unrecorded = record(
        history,
        &[(stats.output.clone(), job.frame.format.id.0.clone())],
    );
    Ok(stats)
}

/// Adds the files written to the history of exports of the project at `history`; why it
/// could not, if it could not.
fn record(history: Option<&Path>, files: &[(PathBuf, String)]) -> Option<String> {
    motioon_model::exports::record(history?, files)
        .err()
        .map(|e| e.to_string())
}

/// Only this invocation owns these paths. A process crash may leave its hidden directory,
/// but never a partial file at the final name. Do not scan or delete other export folders.
struct StagedExport {
    dir: PathBuf,
    file: PathBuf,
}

impl StagedExport {
    fn new(output: &Path) -> Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let parent = output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent)
            .with_context(|| format!("could not create {}", parent.display()))?;
        let name = output.file_name().context("the export needs a file name")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        loop {
            let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = parent.join(format!(
                ".motioon-export-{}-{stamp}-{next}",
                std::process::id()
            ));
            match std::fs::create_dir(&dir) {
                Ok(()) => {
                    return Ok(Self {
                        file: dir.join(name),
                        dir,
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(e).with_context(|| {
                        format!("could not stage export in {}", parent.display())
                    });
                }
            }
        }
    }

    fn publish(&self, output: &Path, replace: bool) -> Result<PathBuf> {
        if replace {
            std::fs::rename(&self.file, output)
                .with_context(|| format!("could not publish {}", output.display()))?;
            return Ok(output.to_path_buf());
        }
        // A batch planned before another worker finished may have picked the same name.
        // An exclusive rename publishes atomically without replacing that file.
        let mut candidate = output.to_path_buf();
        let stem = output
            .file_stem()
            .context("the export needs a file name")?
            .to_string_lossy();
        let extension = output
            .extension()
            .map(|s| format!(".{}", s.to_string_lossy()))
            .unwrap_or_default();
        let mut number = 2;
        loop {
            match rename_new(&self.file, &candidate) {
                Ok(()) => return Ok(candidate),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    candidate = output.with_file_name(format!("{stem}-{number}{extension}"));
                    number += 1;
                }
                Err(e) => {
                    return Err(e)
                        .with_context(|| format!("could not publish {}", candidate.display()));
                }
            }
        }
    }
}

fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let from = std::ffi::CString::new(from.as_os_str().as_bytes())?;
    let to = std::ffi::CString::new(to.as_os_str().as_bytes())?;
    // Publication must not require hard-link support from the destination volume.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

impl Drop for StagedExport {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
        let _ = std::fs::remove_dir(&self.dir);
    }
}

fn export_staged(
    job: &ExportJob,
    fps: Fps,
    bitrate: Option<u32>,
    output: &Path,
    replace: bool,
    progress: &mut dyn FnMut(i64, i64) -> bool,
) -> Result<ExportStats> {
    let staged = StagedExport::new(output)?;
    let mut stats = encode(job, fps, bitrate, &staged.file, progress)?;
    // Cancellation can arrive while the encoder finishes its container after the last frame.
    if !progress(stats.frames, stats.frames) {
        return Err(Cancelled.into());
    }
    stats.output = staged.publish(output, replace)?;
    Ok(stats)
}

fn encode(
    job: &ExportJob,
    fps: Fps,
    bitrate: Option<u32>,
    output: &Path,
    progress: &mut dyn FnMut(i64, i64) -> bool,
) -> Result<ExportStats> {
    let comp = job.frame.composition()?;
    let ext = output
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if job.codec == Codec::ProRes4444 && ext != "mov" {
        bail!("ProRes 4444 is written to a .mov file, not .{ext}");
    }
    let frames = job.frame_count(fps)?;
    if let Some(dir) = output.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("could not create {}", dir.display()))?;
    }

    let mut drawer = job.drawer(PixelOrder::Bgra);
    let backdrop = job.backdrop();
    let has_audio = job.frame.project.has_sound(comp);
    let mut encoder = VideoEncoder::create(
        output,
        EncoderOptions {
            width: job.frame.size.0,
            height: job.frame.size.1,
            fps_num: fps.num,
            fps_den: fps.den,
            bitrate,
            audio: has_audio,
            keyframe_every: None,
            codec: job.codec,
        },
    )?;
    let mut mixer = Mixer::new(&job.root);
    let audio_end = to_frames(comp.duration);
    let mut audio_pushed = 0i64;
    /// How far audio runs ahead of video (in samples): at least 0.25 s, at most 3 s;
    /// in 0.1 s chunks when needed.
    const AUDIO_LEAD: i64 = crate::SAMPLE_RATE as i64 / 4;
    const AUDIO_MAX_LEAD: i64 = crate::SAMPLE_RATE as i64 * 3;
    const AUDIO_CHUNK: i64 = crate::SAMPLE_RATE as i64 / 10;

    let started = Instant::now();
    let mut render_time = Duration::ZERO;
    let mut encode_time = Duration::ZERO;
    let mut bgra = Vec::new();
    for i in 0..frames {
        let t = Time::from_frame(i, fps);
        let r0 = Instant::now();
        drawer
            .draw_into(&job.frame, t, backdrop, &mut bgra)
            .with_context(|| format!("could not render frame {i} (t={t})"))?;
        let r1 = Instant::now();
        if has_audio {
            // Audio must run ahead of video: when interleaving tracks, AVAssetWriter waits for
            // the track that is behind. Supply audio up to at least the end of this frame plus a
            // small margin; if the video input is still not ready (the H.264 encoder may buffer
            // frames), keep feeding small chunks while the audio input is ready.
            let mut push_until =
                |encoder: &mut VideoEncoder, pushed: &mut i64, until: i64| -> Result<()> {
                    let until = until.min(audio_end);
                    if until > *pushed {
                        let pcm = mixer.mix(
                            &job.frame.project,
                            comp,
                            *pushed,
                            (until - *pushed) as usize,
                        );
                        encoder.push_audio(&pcm)?;
                        *pushed = until;
                    }
                    Ok(())
                };
            let frame_end = to_frames(Time::from_frame(i + 1, fps));
            push_until(&mut encoder, &mut audio_pushed, frame_end + AUDIO_LEAD)?;
            let started = Instant::now();
            while !encoder.video_ready()
                && encoder.audio_ready()
                && audio_pushed < audio_end.min(frame_end + AUDIO_MAX_LEAD)
                && started.elapsed() < Duration::from_secs(10)
            {
                let next = audio_pushed + AUDIO_CHUNK;
                push_until(&mut encoder, &mut audio_pushed, next)?;
            }
            if audio_pushed >= audio_end {
                encoder.finish_audio();
            }
        }
        encoder.push_bgra(&bgra)?;
        render_time += r1 - r0;
        encode_time += r1.elapsed();
        if !progress(i + 1, frames) {
            return Err(Cancelled.into());
        }
    }
    let f0 = Instant::now();
    encoder.finish()?;
    encode_time += f0.elapsed();

    Ok(ExportStats {
        output: output.to_path_buf(),
        frames,
        bytes: std::fs::metadata(output).map(|m| m.len()).unwrap_or(0),
        total: started.elapsed(),
        render: render_time,
        encode: encode_time,
        unrecorded: None,
    })
}

/// What every file of a multi-format export shares.
#[derive(Clone, Debug)]
pub struct BatchSettings {
    /// The composition (`None`: the main one).
    pub comp: Option<CompId>,
    /// Multiplier of each format's size.
    pub scale: f64,
    pub codec: Codec,
}

impl BatchSettings {
    /// The main composition at `scale`, as H.264.
    pub fn new(scale: f64) -> Self {
        Self {
            comp: None,
            scale,
            codec: Codec::H264,
        }
    }
}

/// One file of a multi-format export: a format's job and where it goes.
#[derive(Clone)]
pub struct BatchItem {
    pub job: ExportJob,
    pub output: PathBuf,
    /// Explicit single-file saves may replace the chosen file; planned batches never do.
    pub replace: bool,
    /// Overrides of this format that could not be applied.
    pub skipped: Vec<String>,
}

/// What happened to one file of a multi-format export.
#[derive(Clone, Debug)]
pub enum BatchOutcome {
    Done(ExportStats),
    Failed(String),
    /// Stopped while this file was being written; its partial file was deleted.
    Cancelled,
    /// Not started because the export was cancelled earlier.
    NotStarted,
}

/// Progress of a multi-format export: file `index` of `count` (from 0), frames `done` of `total`.
#[derive(Clone, Copy, Debug)]
pub struct BatchProgress {
    pub index: usize,
    pub count: usize,
    pub done: i64,
    pub total: i64,
}

/// The name of an exported file without its extension, the same whoever exports:
/// "<project>-<part>" with each made of its letters and digits; the part is the format of a
/// video, the layer of captions ("Demo (final)", "9x16" → "Demo-final-9x16"; a project
/// without a name is "motioon").
pub fn export_stem(project_name: &str, part: &str) -> String {
    let word = |s: &str| slug(s, SlugStyle::Export, "motioon");
    format!("{}-{}", word(project_name), word(part))
}

/// Prepares one file per format in `formats` (all from the same snapshot of `project`), named
/// "<base>-<format>.mp4" (".mov" for ProRes) in `folder`, each with the settings' codec. A name that is already taken, on disk or by an earlier
/// format of the same export, gets "-2", "-3", … so nothing is overwritten. Fails before
/// anything is written if a format is unknown, the list is empty or the folder can't be made.
pub fn plan_batch(
    project: &Project,
    inherited: &Brand,
    root: PathBuf,
    formats: &[FormatId],
    settings: &BatchSettings,
    folder: &Path,
    base: &str,
) -> Result<Vec<BatchItem>> {
    let BatchSettings { comp, scale, codec } = settings.clone();
    if formats.is_empty() {
        bail!("no formats to export");
    }
    let mut seen: Vec<&FormatId> = Vec::new();
    for id in formats {
        project.format_or_list(id).map_err(anyhow::Error::msg)?;
        if seen.contains(&id) {
            bail!("format listed twice: {}", id.0);
        }
        seen.push(id);
    }
    std::fs::create_dir_all(folder)
        .with_context(|| format!("could not create {}", folder.display()))?;
    if !folder.is_dir() {
        bail!("not a folder: {}", folder.display());
    }
    let mut items: Vec<BatchItem> = Vec::new();
    for id in formats {
        let (mut job, skipped) = ExportJob::new(
            project,
            inherited,
            root.clone(),
            Some(id),
            comp.clone(),
            scale,
        )?;
        job.codec = codec;
        let ext = codec.extension();
        let stem = unique_id(&export_stem(base, &id.0), |stem| {
            let output = folder.join(format!("{stem}.{ext}"));
            output.exists() || items.iter().any(|i| i.output == output)
        });
        let output = folder.join(format!("{stem}.{ext}"));
        items.push(BatchItem {
            job,
            output,
            replace: false,
            skipped,
        });
    }
    Ok(items)
}

/// Exports the items one after another. A file that fails doesn't stop the others; its error
/// is in its outcome. If `progress` returns `false`, the file being written is deleted, the
/// finished ones are kept and the rest are not started. The files written go into the history
/// of exports of the project at `history` together, as [`export_video`]'s do.
pub fn export_batch(
    items: &[BatchItem],
    fps: Fps,
    bitrate: Option<u32>,
    history: Option<&Path>,
    progress: &mut dyn FnMut(BatchProgress) -> bool,
) -> Vec<BatchOutcome> {
    let count = items.len();
    let mut outcomes = Vec::with_capacity(count);
    let mut cancelled = false;
    for (index, item) in items.iter().enumerate() {
        if cancelled {
            outcomes.push(BatchOutcome::NotStarted);
            continue;
        }
        if !progress(BatchProgress {
            index,
            count,
            done: 0,
            total: item.job.frame_count(fps).unwrap_or(0),
        }) {
            cancelled = true;
            outcomes.push(BatchOutcome::NotStarted);
            continue;
        }
        let r = export_staged(
            &item.job,
            fps,
            bitrate,
            &item.output,
            item.replace,
            &mut |done, total| {
                progress(BatchProgress {
                    index,
                    count,
                    done,
                    total,
                })
            },
        );
        outcomes.push(match r {
            Ok(stats) => BatchOutcome::Done(stats),
            Err(e) if e.is::<Cancelled>() => {
                cancelled = true;
                BatchOutcome::Cancelled
            }
            Err(e) => BatchOutcome::Failed(format!("{e:#}")),
        });
    }
    let written: Vec<(PathBuf, String)> = items
        .iter()
        .zip(&outcomes)
        .filter_map(|(item, o)| match o {
            BatchOutcome::Done(stats) => {
                Some((stats.output.clone(), item.job.frame.format.id.0.clone()))
            }
            _ => None,
        })
        .collect();
    if let Some(error) = record(history, &written) {
        for o in &mut outcomes {
            if let BatchOutcome::Done(stats) = o {
                stats.unrecorded = Some(error.clone());
            }
        }
    }
    outcomes
}

/// "30", "60" or "30000/1001".
pub fn parse_fps(s: &str) -> Result<Fps> {
    let (num, den) = match s.split_once('/') {
        Some((n, d)) => (n.trim().parse()?, d.trim().parse()?),
        None => (s.trim().parse()?, 1),
    };
    if num == 0 || den == 0 {
        bail!("invalid fps: {s}");
    }
    Ok(Fps::new(num, den))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_size_is_named_by_the_nearest_choice() {
        assert_eq!(super::scale_label(0.5), "½×");
        assert_eq!(super::scale_label(0.7), "½×");
        assert_eq!(super::scale_label(0.75), "1×");
        assert_eq!(super::scale_label(1.0), "1×");
        assert_eq!(super::scale_label(1.5), "1×");
        assert_eq!(super::scale_label(1.6), "2×");
        assert_eq!(super::scale_label(2.0), "2×");
    }

    use super::*;

    #[test]
    fn a_cancelled_export_leaves_no_partial_file() {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/project.json");
        let project = Project::load(&src, None).unwrap();
        let root = src.parent().unwrap().to_path_buf();
        let (job, _) = ExportJob::new(&project, Brand::empty(), root, None, None, 0.1).unwrap();
        let out = std::env::temp_dir().join(format!("motioon-cancel-{}.mp4", std::process::id()));
        let err = export_video(&job, Fps::new(10, 1), None, &out, None, &mut |done, _| {
            done < 3
        })
        .unwrap_err();
        assert!(err.is::<Cancelled>());
        assert!(!out.exists());
    }

    #[test]
    fn a_frame_rate_reads_as_a_fraction_and_zero_is_refused() {
        assert_eq!(parse_fps("30000/1001").unwrap(), Fps::new(30000, 1001));
        assert!(parse_fps("0").is_err());
    }

    fn fixture() -> (Project, PathBuf) {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/project.json");
        let project = Project::load(&src, None).unwrap();
        (project, src.parent().unwrap().to_path_buf())
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("motioon-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_prores_export_leaves_the_background_out_and_keeps_the_layers() {
        let (mut project, root) = fixture();
        // One box in the middle over a background color.
        let w = project.formats[0].width as f64;
        let h = project.formats[0].height as f64;
        let comp = project
            .compositions
            .iter_mut()
            .find(|c| c.id == project.main)
            .unwrap();
        comp.layers =
            vec![serde_json::from_value(serde_json::json!({
            "id": "box", "kind": "shape", "shape": {"type": "rect", "size": [w / 2.0, h / 2.0]},
            "fill": "#ff0000", "transform": {"position": [w / 2.0, h / 2.0]}
        }))
        .unwrap()];
        comp.duration = Time::from_millis(500);
        let (mut job, _) =
            ExportJob::new(&project, Brand::empty(), root, None, None, 0.25).unwrap();
        job.codec = Codec::ProRes4444;
        let dir = scratch("prores");
        std::fs::create_dir_all(&dir).unwrap();
        let wrong = dir.join("a.mp4");
        let err =
            export_video(&job, Fps::new(10, 1), None, &wrong, None, &mut |_, _| true).unwrap_err();
        assert!(err.to_string().contains(".mov"), "{err}");
        let out = dir.join("a.mov");
        export_video(&job, Fps::new(10, 1), None, &out, None, &mut |_, _| true).unwrap();
        let p = crate::video_frame(&out, 0.4, job.frame.size).unwrap();
        let alpha = |x: u32, y: u32| p.rgba[((y * p.width + x) * 4 + 3) as usize];
        assert_eq!(alpha(1, 1), 0, "the corner is see-through");
        let mid = p.rgba[(((p.height / 2) * p.width + p.width / 2) * 4) as usize..][..4].to_vec();
        assert!(mid[3] == 255 && mid[0] > 200, "the box is there: {mid:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_export_writes_each_format_at_its_own_size() {
        let (mut project, root) = fixture();
        let wide = motioon_model::FormatPreset::find("16x9")
            .unwrap()
            .format("16x9");
        motioon_model::command::apply(
            &mut project,
            motioon_model::Command::AddFormat {
                index: None,
                format: Box::new(wide),
            },
        )
        .unwrap();
        let dir = scratch("batch-three");
        let ids: Vec<FormatId> = ["9x16", "1x1", "16x9"].map(FormatId::from).to_vec();
        let items = plan_batch(
            &project,
            Brand::empty(),
            root,
            &ids,
            &BatchSettings::new(0.1),
            &dir,
            "demo",
        )
        .unwrap();
        let outcomes = export_batch(&items, Fps::new(5, 1), None, None, &mut |_| true);
        let sizes: Vec<(u32, u32)> = items
            .iter()
            .zip(&outcomes)
            .map(|(item, outcome)| {
                assert!(matches!(outcome, BatchOutcome::Done(_)), "{outcome:?}");
                let info = crate::probe(&item.output).unwrap();
                (info.width, info.height)
            })
            .collect();
        assert_eq!(sizes, vec![(108, 192), (108, 108), (192, 108)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_export_goes_into_the_projects_history_or_says_why_not() {
        let (mut project, root) = fixture();
        project
            .compositions
            .iter_mut()
            .find(|c| c.id == project.main)
            .unwrap()
            .duration = Time::from_millis(200);
        // The history goes into a project of its own, not the fixture.
        let bundle = scratch("history").join("p.motioon");
        std::fs::create_dir_all(&bundle).unwrap();
        project.save(&bundle).unwrap();
        let ids = vec![project.formats[0].id.clone()];
        let plan = |name: &str| {
            plan_batch(
                &project,
                Brand::empty(),
                root.clone(),
                &ids,
                &BatchSettings::new(0.1),
                &bundle.with_extension(name),
                "demo",
            )
            .unwrap()
        };
        let outcomes = export_batch(
            &plan("out"),
            Fps::whole(5),
            None,
            Some(&bundle),
            &mut |_| true,
        );
        let BatchOutcome::Done(stats) = &outcomes[0] else {
            panic!("{outcomes:?}")
        };
        assert_eq!(stats.unrecorded, None);
        let history = motioon_model::exports::history(&bundle).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].file, stats.output);

        // A history that can't be read is kept, and the file's outcome says so.
        let file = bundle.join(motioon_model::bundle::EXPORTS_FILE);
        std::fs::write(&file, "not json").unwrap();
        let outcomes = export_batch(
            &plan("again"),
            Fps::whole(5),
            None,
            Some(&bundle),
            &mut |_| true,
        );
        let BatchOutcome::Done(stats) = &outcomes[0] else {
            panic!("{outcomes:?}")
        };
        assert!(stats.unrecorded.is_some());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "not json");
        let _ = std::fs::remove_dir_all(bundle.parent().unwrap());
    }

    #[test]
    fn a_batch_never_overwrites_an_existing_file() {
        let (project, root) = fixture();
        let dir = scratch("batch-names");
        std::fs::create_dir_all(&dir).unwrap();
        let taken = dir.join("demo-9x16.mp4");
        std::fs::write(&taken, b"keep").unwrap();
        let ids: Vec<FormatId> = project.formats.iter().map(|f| f.id.clone()).collect();
        let items = plan_batch(
            &project,
            Brand::empty(),
            root,
            &ids,
            &BatchSettings::new(0.1),
            &dir,
            "demo",
        )
        .unwrap();
        assert_eq!(items.len(), ids.len());
        assert_eq!(items[0].output, dir.join("demo-9x16-2.mp4"));
        assert_eq!(std::fs::read(&taken).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_batch_refuses_unknown_formats_before_writing_anything() {
        let (project, root) = fixture();
        let dir = scratch("batch-unknown");
        let ids = vec![project.formats[0].id.clone(), FormatId::from("nope")];
        let Err(err) = plan_batch(
            &project,
            Brand::empty(),
            root,
            &ids,
            &BatchSettings::new(0.1),
            &dir,
            "demo",
        ) else {
            panic!("an unknown format was accepted");
        };
        assert!(err.to_string().contains("Formats:"), "{err}");
        assert!(!dir.exists());
    }

    #[test]
    fn cancelling_a_batch_keeps_the_finished_files() {
        let (project, root) = fixture();
        assert!(project.formats.len() >= 2, "the fixture needs two formats");
        let dir = scratch("batch-cancel");
        let ids: Vec<FormatId> = project.formats.iter().map(|f| f.id.clone()).collect();
        let items = plan_batch(
            &project,
            Brand::empty(),
            root,
            &ids,
            &BatchSettings::new(0.1),
            &dir,
            "demo",
        )
        .unwrap();
        // Cancel a few frames into the second file.
        let outcomes = export_batch(&items, Fps::new(10, 1), None, None, &mut |p| {
            !(p.index == 1 && p.done >= 3)
        });
        assert!(matches!(outcomes[0], BatchOutcome::Done(_)));
        assert!(matches!(outcomes[1], BatchOutcome::Cancelled));
        assert!(
            outcomes[2..]
                .iter()
                .all(|o| matches!(o, BatchOutcome::NotStarted))
        );
        assert!(std::fs::metadata(&items[0].output).unwrap().len() > 0);
        assert!(!items[1].output.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_replacement_keeps_the_old_file_until_encoding_and_final_cancellation_checks_finish() {
        let (mut project, root) = fixture();
        project
            .compositions
            .iter_mut()
            .find(|c| c.id == project.main)
            .unwrap()
            .duration = Time::from_millis(500);
        let (job, _) = ExportJob::new(&project, Brand::empty(), root, None, None, 0.1).unwrap();
        let dir = scratch("staged-replacement");
        std::fs::create_dir_all(&dir).unwrap();
        let output = dir.join("video.mp4");
        let old = b"the previously completed file";
        std::fs::write(&output, old).unwrap();
        let mut final_callbacks = 0;
        let error = export_video(
            &job,
            Fps::whole(2),
            None,
            &output,
            None,
            &mut |done, total| {
                assert_eq!(std::fs::read(&output).unwrap(), old);
                if done == total {
                    final_callbacks += 1;
                }
                final_callbacks < 2
            },
        )
        .unwrap_err();
        assert!(error.is::<Cancelled>(), "{error:#}");
        assert_eq!(std::fs::read(&output).unwrap(), old);
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "owned staging is cleaned after cancellation"
        );
        let stats = export_video(&job, Fps::whole(2), None, &output, None, &mut |_, _| {
            assert_eq!(std::fs::read(&output).unwrap(), old);
            true
        })
        .unwrap();
        assert_eq!(stats.output, output);
        assert_eq!(crate::probe(&output).unwrap().width, 108);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_created_while_a_batch_renders_is_preserved_and_the_actual_path_is_returned() {
        let (mut project, root) = fixture();
        project
            .compositions
            .iter_mut()
            .find(|c| c.id == project.main)
            .unwrap()
            .duration = Time::from_millis(500);
        let dir = scratch("staged-batch-collision");
        let items = plan_batch(
            &project,
            Brand::empty(),
            root,
            &[project.formats[0].id.clone()],
            &BatchSettings::new(0.1),
            &dir,
            "video",
        )
        .unwrap();
        let requested = &items[0].output;
        let outcomes = export_batch(&items, Fps::whole(2), None, None, &mut |progress| {
            if progress.done == 0 {
                std::fs::write(requested, b"another export finished first").unwrap();
            }
            true
        });
        let BatchOutcome::Done(stats) = &outcomes[0] else {
            panic!("{outcomes:?}")
        };
        assert_ne!(&stats.output, requested);
        assert_eq!(
            std::fs::read(requested).unwrap(),
            b"another export finished first"
        );
        assert_eq!(crate::probe(&stats.output).unwrap().width, 108);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn simultaneous_publications_keep_both_files_under_distinct_names() {
        let dir = scratch("staged-simultaneous");
        let output = dir.join("video.mp4");
        let barrier = std::sync::Barrier::new(2);
        let publish = |bytes: &[u8]| {
            let staged = StagedExport::new(&output).unwrap();
            std::fs::write(&staged.file, bytes).unwrap();
            barrier.wait();
            staged.publish(&output, false).unwrap()
        };
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| publish(b"first completed export"));
            let second = scope.spawn(|| publish(b"second completed export"));
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_ne!(first, second);
        assert_eq!(std::fs::read(first).unwrap(), b"first completed export");
        assert_eq!(std::fs::read(second).unwrap(), b"second completed export");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
