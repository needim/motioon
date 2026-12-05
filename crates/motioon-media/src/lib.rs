//! motioon media layer (macOS): AVFoundation / VideoToolbox / Core Video.
//!
//! Video encoding (H.264, HEVC, ProRes 4444), image/video reading. The codecs are part of the
//! operating system.

mod analysis;
mod audio;
pub use analysis::{AudioLevels, beats_for_layer, levels_for_layer, lift_subject_commands};
mod beats;
pub use beats::{BeatAnalysis, analyze_beats};
mod captions;
pub use captions::{
    CaptionOptions, captions_for_composition, captions_for_layer, captions_from_srt,
};
mod decode;
mod describe;
/// ElevenLabs: speech with word timings, the account's voices, sound effects (network).
pub mod elevenlabs;
/// The app's integrations (outside services, with the person's account; not a workspace's).
pub mod integrations;
pub use describe::{Facts, Seen, describe_media, describe_path};
mod export;
mod frame;
pub use frame::{Backdrop, FrameDrawer, Framing};
pub use motioon_engine::PixelOrder;
mod frames;
pub use export::{
    BatchItem, BatchOutcome, BatchProgress, BatchSettings, Cancelled, EXPORT_PRESETS, ExportJob,
    ExportPreset, ExportStats, FPS_CHOICES, SCALES, export_batch, export_preset, export_stem,
    export_video, parse_fps, plan_batch, scale_label,
};
mod import;
mod mixer;
mod proxy;
mod sound_fx;
mod speech_analyzer;
mod voiceprint;
pub use audio::{CHANNELS, Pcm, SAMPLE_RATE, decode_audio};
pub use mixer::{Mixer, peaks, to_frames};
pub use proxy::{Proxies, ProxyState, make_proxy, needs_proxy, proxy_path};
mod reframe;
mod sfx;
pub use sfx::{
    DEFAULT_VOLUME, GeneratedSfx, SfxAlign, SfxFile, generated_sfx_commands, sync_points,
};
mod responsible;
pub use reframe::{fit_blur_commands, reframe_commands};
mod loudness;
mod pin;
mod source;
mod speakers;
mod speech;
mod tighten;
mod vision;
mod voice;
mod web;
pub use decode::{MediaInfo, MediaKind, Picture, decode_image, font_family, probe, video_frame};
pub use frames::frame_in_order;
pub use import::{
    FileList, Import, Imported, Placement, add_asset_commands, added_layer, check_reference,
    files_in, import_commands, import_file, is_subtitles, place_asset_command,
};
pub use loudness::{
    CompLoudness, Loudness, SOCIAL_LUFS, comp_loudness, measure as measure_loudness,
    normalize_commands, soft_limit,
};
pub use pin::{PinOptions, PinPoint, Pinned, pin_commands};
pub use responsible::become_responsible_process;
pub use source::{AvMediaSource, warm_up};
pub use speakers::{Speakers, ToldApartBy, speaker_commands};
pub use speech::{
    SpokenWord, Transcript, speech_allowed, speech_authorization, speech_languages, transcribe,
};
pub use tighten::{TightenOptions, Tightened, tighten_commands};
pub use vision::{
    SubjectKind, SubjectSample, find_subject_in_image, lift_subject, lift_video_subject,
    track_layer_subject, track_subject,
};
pub use voice::{Speech, Voice, Voiceover, speak, voice_for, voiceover_commands, voices};
pub use web::{
    AddedFont, ColorUse, FontSource, FontUse, SiteInfo, add_google_font, download_workspace_media,
    font_family_name, import_reference_url, import_url, inspect_website,
};

use std::path::Path;
use std::ptr::NonNull;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use block2::RcBlock;
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterInputPixelBufferAdaptor, AVAssetWriterStatus,
    AVFileTypeMPEG4, AVFileTypeQuickTimeMovie, AVMediaTypeVideo, AVVideoAverageBitRateKey,
    AVVideoCodecKey, AVVideoCodecTypeAppleProRes4444, AVVideoCodecTypeH264, AVVideoCodecTypeHEVC,
    AVVideoColorPrimaries_ITU_R_709_2, AVVideoColorPrimariesKey, AVVideoColorPropertiesKey,
    AVVideoCompressionPropertiesKey, AVVideoHeightKey, AVVideoMaxKeyFrameIntervalKey,
    AVVideoProfileLevelH264HighAutoLevel, AVVideoProfileLevelKey,
    AVVideoTransferFunction_ITU_R_709_2, AVVideoTransferFunctionKey, AVVideoWidthKey,
    AVVideoYCbCrMatrix_ITU_R_709_2, AVVideoYCbCrMatrixKey,
};
use objc2_core_foundation::{CFRetained, CFString};
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferPool,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA, kCVReturnSuccess,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

#[derive(Clone, Copy, Debug)]
pub struct EncoderOptions {
    pub width: u32,
    pub height: u32,
    /// Frame rate, rational: `fps_num / fps_den`.
    pub fps_num: u32,
    pub fps_den: u32,
    /// bits/s. If unset, chosen based on resolution and fps.
    pub bitrate: Option<u32>,
    /// Add an AAC audio track (48 kHz stereo; data is supplied with `push_audio`).
    pub audio: bool,
    /// A keyframe at least every this many frames (`None`: every two seconds). Fewer frames
    /// between keyframes make jumping in the file cheaper and the file larger.
    pub keyframe_every: Option<u32>,
    pub codec: Codec,
}

/// How the picture is compressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Codec {
    /// H.264 in MP4: plays everywhere.
    #[default]
    H264,
    /// HEVC (H.265) in MP4: about half the size at the same quality; Apple devices, most
    /// phones and browsers.
    Hevc,
    /// ProRes 4444 in a QuickTime movie, with transparency: where nothing is drawn stays
    /// see-through (the background is left out), for putting it over other video in an
    /// editing program. Large files.
    ProRes4444,
}

impl Codec {
    pub const ALL: [Codec; 3] = [Codec::H264, Codec::Hevc, Codec::ProRes4444];

    pub fn id(self) -> &'static str {
        match self {
            Codec::H264 => "h264",
            Codec::Hevc => "hevc",
            Codec::ProRes4444 => "prores4444",
        }
    }

    /// The codec with this id ("h265" and "prores" too); an error lists them.
    pub fn parse(id: &str) -> Result<Self> {
        match id
            .trim()
            .to_lowercase()
            .replace([' ', '-', '_', '.'], "")
            .as_str()
        {
            "h264" | "avc" => Ok(Codec::H264),
            "hevc" | "h265" => Ok(Codec::Hevc),
            "prores4444" | "prores" | "prores4444alpha" => Ok(Codec::ProRes4444),
            _ => bail!("unknown codec '{id}'. Options: h264, hevc, prores4444"),
        }
    }

    /// Its name as people know it: "H.264", "HEVC", "ProRes 4444".
    pub fn label(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::Hevc => "HEVC",
            Codec::ProRes4444 => "ProRes 4444",
        }
    }

    /// What to choose it for, in a sentence, under a choice of codec.
    pub fn note(self) -> &'static str {
        match self {
            Codec::H264 => {
                "Plays everywhere. HEVC is about half the size; ProRes keeps transparency."
            }
            Codec::Hevc => "About half the size of H.264; Apple devices, most phones and browsers.",
            Codec::ProRes4444 => {
                "Keeps transparency (the background is left out), for another editing program. Large files."
            }
        }
    }

    /// The file's extension: "mp4", or "mov" for ProRes.
    pub fn extension(self) -> &'static str {
        match self {
            Codec::ProRes4444 => "mov",
            _ => "mp4",
        }
    }

    pub fn has_alpha(self) -> bool {
        self == Codec::ProRes4444
    }
}

impl EncoderOptions {
    fn bitrate(&self) -> u32 {
        self.bitrate.unwrap_or_else(|| {
            // ~0.15 bits/pixel: ~9.3 Mbit/s for 1080×1920@30.
            let pixels_per_sec =
                self.width as f64 * self.height as f64 * self.fps_num as f64 / self.fps_den as f64;
            (pixels_per_sec * 0.15) as u32
        })
    }
}

/// Takes BGRA frames and writes a video file in the codec of its options (H.264 or HEVC in
/// MP4, ProRes 4444 in a QuickTime movie).
pub struct VideoEncoder {
    writer: Retained<AVAssetWriter>,
    input: Retained<AVAssetWriterInput>,
    adaptor: Retained<AVAssetWriterInputPixelBufferAdaptor>,
    options: EncoderOptions,
    frame_index: i64,
    audio_input: Option<Retained<AVAssetWriterInput>>,
    audio_frames: i64,
    audio_finished: bool,
}

fn key(s: &'static Option<&'static NSString>, name: &str) -> Result<&'static NSString> {
    s.ok_or_else(|| anyhow!("AVFoundation constant not found: {name}"))
}

fn cf_key(s: &'static CFString) -> &'static NSString {
    // CFString and NSString are "toll-free bridged": the same object.
    unsafe { &*(s as *const CFString as *const NSString) }
}

fn dict(entries: &[(&NSString, &AnyObject)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<&NSString> = entries.iter().map(|(k, _)| *k).collect();
    let values: Vec<&AnyObject> = entries.iter().map(|(_, v)| *v).collect();
    NSDictionary::from_slices(&keys, &values)
}

fn ns_error(err: &objc2_foundation::NSError) -> String {
    err.localizedDescription().to_string()
}

impl VideoEncoder {
    pub fn create(path: &Path, options: EncoderOptions) -> Result<Self> {
        ensure!(
            options.width > 0
                && options.height > 0
                && options.width.is_multiple_of(2)
                && options.height.is_multiple_of(2),
            "the video's width and height must be positive even numbers ({}×{})",
            options.width,
            options.height
        );
        ensure!(options.fps_num > 0 && options.fps_den > 0, "invalid fps");
        if path.exists() {
            std::fs::remove_file(path)
                .with_context(|| format!("could not delete {}", path.display()))?;
        }
        let abs = std::path::absolute(path)?;

        unsafe {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&abs.to_string_lossy()));
            let file_type = match options.codec {
                Codec::ProRes4444 => AVFileTypeQuickTimeMovie,
                _ => AVFileTypeMPEG4,
            }
            .ok_or_else(|| anyhow!("file type constant missing"))?;
            let writer =
                AVAssetWriter::initWithURL_fileType_error(AVAssetWriter::alloc(), &url, file_type)
                    .map_err(|e| anyhow!("could not create AVAssetWriter: {}", ns_error(&e)))?;

            let width = NSNumber::new_u32(options.width);
            let height = NSNumber::new_u32(options.height);
            let bitrate = NSNumber::new_u32(options.bitrate());
            let keyframe_interval = NSNumber::new_u32(
                options
                    .keyframe_every
                    .unwrap_or((options.fps_num / options.fps_den).max(1) * 2)
                    .max(1),
            );
            let mut compression_keys: Vec<(&NSString, &AnyObject)> = vec![
                (key(&AVVideoAverageBitRateKey, "AverageBitRate")?, &bitrate),
                (
                    key(&AVVideoMaxKeyFrameIntervalKey, "MaxKeyFrameInterval")?,
                    &keyframe_interval,
                ),
            ];
            if options.codec == Codec::H264 {
                compression_keys.push((
                    key(&AVVideoProfileLevelKey, "ProfileLevel")?,
                    key(&AVVideoProfileLevelH264HighAutoLevel, "H264HighAutoLevel")?,
                ));
            }
            let compression = dict(&compression_keys);
            let color = dict(&[
                (
                    key(&AVVideoColorPrimariesKey, "ColorPrimaries")?,
                    key(&AVVideoColorPrimaries_ITU_R_709_2, "709 primaries")?,
                ),
                (
                    key(&AVVideoTransferFunctionKey, "TransferFunction")?,
                    key(&AVVideoTransferFunction_ITU_R_709_2, "709 transfer")?,
                ),
                (
                    key(&AVVideoYCbCrMatrixKey, "YCbCrMatrix")?,
                    key(&AVVideoYCbCrMatrix_ITU_R_709_2, "709 matrix")?,
                ),
            ]);
            let codec: &NSString = match options.codec {
                Codec::H264 => AVVideoCodecTypeH264,
                Codec::Hevc => AVVideoCodecTypeHEVC,
                Codec::ProRes4444 => AVVideoCodecTypeAppleProRes4444,
            }
            .ok_or_else(|| anyhow!("codec constant missing"))?;
            let mut settings_keys: Vec<(&NSString, &AnyObject)> = vec![
                (key(&AVVideoCodecKey, "Codec")?, codec),
                (key(&AVVideoWidthKey, "Width")?, &width),
                (key(&AVVideoHeightKey, "Height")?, &height),
                (key(&AVVideoColorPropertiesKey, "ColorProperties")?, &color),
            ];
            // ProRes has a quality of its own: no bitrate or keyframes (every frame is one).
            if options.codec != Codec::ProRes4444 {
                settings_keys.push((
                    key(&AVVideoCompressionPropertiesKey, "CompressionProperties")?,
                    &compression,
                ));
            }
            let settings = dict(&settings_keys);

            let media_type = AVMediaTypeVideo.ok_or_else(|| anyhow!("AVMediaTypeVideo missing"))?;
            let input = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                media_type,
                Some(&settings),
            );
            input.setExpectsMediaDataInRealTime(false);

            let pixel_format = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
            let attrs = dict(&[
                (cf_key(kCVPixelBufferPixelFormatTypeKey), &pixel_format),
                (cf_key(kCVPixelBufferWidthKey), &width),
                (cf_key(kCVPixelBufferHeightKey), &height),
            ]);
            let adaptor = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(
                &input,
                Some(&attrs),
            );

            ensure!(
                writer.canAddInput(&input),
                "could not start writing: the video track cannot be added"
            );
            writer.addInput(&input);

            let audio_input = if options.audio {
                let format = NSNumber::new_u32(0x6161_6320); // kAudioFormatMPEG4AAC
                let rate = NSNumber::new_f64(audio::SAMPLE_RATE as f64);
                let channels = NSNumber::new_u32(audio::CHANNELS);
                let bitrate = NSNumber::new_u32(192_000);
                let k = |v: &'static Option<&'static NSString>, n: &str| key(v, n);
                let settings = dict(&[
                    (k(&objc2_avf_audio::AVFormatIDKey, "FormatID")?, &format),
                    (k(&objc2_avf_audio::AVSampleRateKey, "SampleRate")?, &rate),
                    (
                        k(&objc2_avf_audio::AVNumberOfChannelsKey, "Channels")?,
                        &channels,
                    ),
                    (
                        k(&objc2_avf_audio::AVEncoderBitRateKey, "BitRate")?,
                        &bitrate,
                    ),
                ]);
                let media = objc2_av_foundation::AVMediaTypeAudio
                    .ok_or_else(|| anyhow!("AVMediaTypeAudio missing"))?;
                let a = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                    media,
                    Some(&settings),
                );
                a.setExpectsMediaDataInRealTime(false);
                ensure!(
                    writer.canAddInput(&a),
                    "could not start writing: the audio track cannot be added"
                );
                writer.addInput(&a);
                Some(a)
            } else {
                None
            };

            if !writer.startWriting() {
                let reason = writer.error().map(|e| ns_error(&e)).unwrap_or_default();
                bail!("could not start writing: {reason}");
            }
            writer.startSessionAtSourceTime(CMTime::new(0, options.fps_num as i32));

            Ok(Self {
                writer,
                input,
                adaptor,
                options,
                frame_index: 0,
                audio_input,
                audio_frames: 0,
                audio_finished: false,
            })
        }
    }

    pub fn video_ready(&self) -> bool {
        unsafe { self.input.isReadyForMoreMediaData() }
    }

    /// All audio has been supplied: the writer should stop waiting for audio (otherwise the
    /// remaining video frames get stuck waiting for more audio).
    pub fn finish_audio(&mut self) {
        if let Some(a) = &self.audio_input
            && !self.audio_finished
        {
            unsafe { a.markAsFinished() };
            self.audio_finished = true;
        }
    }

    /// Is the audio input accepting new data? (`false` if there is no audio track)
    pub fn audio_ready(&self) -> bool {
        self.audio_input
            .as_ref()
            .is_some_and(|a| unsafe { a.isReadyForMoreMediaData() })
    }

    fn failure(&self) -> anyhow::Error {
        let reason = unsafe { self.writer.error() }
            .map(|e| ns_error(&e))
            .unwrap_or_else(|| "unknown error".into());
        anyhow!("encode failed: {reason}")
    }

    /// Appends a frame. `bgra` must be `width*height*4` bytes with no row padding.
    pub fn push_bgra(&mut self, bgra: &[u8]) -> Result<()> {
        let (w, h) = (self.options.width as usize, self.options.height as usize);
        ensure!(
            bgra.len() == w * h * 4,
            "wrong frame size: {} bytes",
            bgra.len()
        );

        unsafe {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !self.input.isReadyForMoreMediaData() {
                if self.writer.status() == AVAssetWriterStatus::Failed {
                    return Err(self.failure());
                }
                ensure!(
                    Instant::now() < deadline,
                    "encoder has not accepted a new frame for 10 seconds (frame {}, audio {:.3}s, audio input ready: {:?})",
                    self.frame_index,
                    self.audio_frames as f64 / audio::SAMPLE_RATE as f64,
                    self.audio_input
                        .as_ref()
                        .map(|a| a.isReadyForMoreMediaData())
                );
                std::thread::sleep(Duration::from_millis(1));
            }

            let pool = self
                .adaptor
                .pixelBufferPool()
                .ok_or_else(|| self.failure())?;
            let mut raw: *mut CVPixelBuffer = std::ptr::null_mut();
            let rc = CVPixelBufferPool::create_pixel_buffer(None, &pool, NonNull::from(&mut raw));
            ensure!(
                rc == kCVReturnSuccess && !raw.is_null(),
                "could not get pixel buffer (CVReturn {rc})"
            );
            let buffer: CFRetained<CVPixelBuffer> =
                CFRetained::from_raw(NonNull::new_unchecked(raw));

            ensure!(
                CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::empty())
                    == kCVReturnSuccess,
                "could not lock pixel buffer"
            );
            let base = CVPixelBufferGetBaseAddress(&buffer) as *mut u8;
            let stride = CVPixelBufferGetBytesPerRow(&buffer);
            let row = w * 4;
            for y in 0..h {
                std::ptr::copy_nonoverlapping(
                    bgra.as_ptr().add(y * row),
                    base.add(y * stride),
                    row,
                );
            }
            CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::empty());

            // value / timescale seconds: frame * den / num
            let time = CMTime::new(
                self.frame_index * self.options.fps_den as i64,
                self.options.fps_num as i32,
            );
            if !self
                .adaptor
                .appendPixelBuffer_withPresentationTime(&buffer, time)
            {
                return Err(self.failure());
            }
        }
        self.frame_index += 1;
        Ok(())
    }

    /// Appends audio: interleaved stereo 48 kHz float. Must be supplied in chunks close to
    /// the video frame times (AVAssetWriter writes the tracks interleaved).
    pub fn push_audio(&mut self, pcm: &[f32]) -> Result<()> {
        let Some(input) = &self.audio_input else {
            bail!("encoder was created without an audio track");
        };
        ensure!(!self.audio_finished, "audio track already finished");
        if pcm.is_empty() {
            return Ok(());
        }
        let buffer = audio::sample_buffer(pcm, self.audio_frames)?;
        unsafe {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !input.isReadyForMoreMediaData() {
                if self.writer.status() == AVAssetWriterStatus::Failed {
                    return Err(self.failure());
                }
                ensure!(
                    Instant::now() < deadline,
                    "audio encoder has not accepted data for 10 seconds"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            if !input.appendSampleBuffer(&buffer) {
                return Err(self.failure());
            }
        }
        self.audio_frames += (pcm.len() / audio::CHANNELS as usize) as i64;
        Ok(())
    }

    /// Closes the file and waits for writing to finish.
    pub fn finish(self) -> Result<()> {
        unsafe {
            self.input.markAsFinished();
            if !self.audio_finished
                && let Some(a) = &self.audio_input
            {
                a.markAsFinished();
            }
            let (tx, rx) = mpsc::channel::<()>();
            let block = RcBlock::new(move || {
                let _ = tx.send(());
            });
            self.writer.finishWritingWithCompletionHandler(&block);
            rx.recv_timeout(Duration::from_secs(120))
                .map_err(|_| anyhow!("finishing the file did not complete within 120 seconds"))?;
            match self.writer.status() {
                AVAssetWriterStatus::Completed => Ok(()),
                _ => Err(self.failure()),
            }
        }
    }
}

/// Copies a file into a workspace's shared media (`<dir>/media/`) and says what it is: its
/// kind, size and length, read from the file. The caller puts the item in the workspace's
/// media with a command, so it is one undo step with whatever else changed. For a file whose
/// role says what it is (a logo); what is in other files is [`describe_media`].
pub fn workspace_media_item(
    dir: &Path,
    src: &Path,
    description: String,
    tags: Vec<String>,
) -> Result<motioon_model::workspace::MediaItem> {
    let info =
        probe(src).with_context(|| format!("{} is not media this app reads", src.display()))?;
    let seen = Seen::default();
    let file = motioon_model::workspace::copy_into_media(dir, src).map_err(|e| anyhow!(e))?;
    Ok(media_item(file, &info, description, tags, seen))
}

/// A workspace media item for `file` (its name in `media/`): the caller's description, or
/// what the app saw in it when there is none (marked `auto_described`); the caller's tags
/// and the app's.
pub fn media_item(
    file: String,
    info: &MediaInfo,
    description: String,
    mut tags: Vec<String>,
    seen: Seen,
) -> motioon_model::workspace::MediaItem {
    let kind = info.kind.into();
    let auto_described = description.trim().is_empty() && !seen.description.is_empty();
    let description = if auto_described {
        seen.description
    } else {
        description
    };
    for t in seen.tags {
        if !tags.iter().any(|have| have.eq_ignore_ascii_case(&t)) {
            tags.push(t);
        }
    }
    motioon_model::workspace::MediaItem {
        file,
        kind,
        description,
        tags,
        width: info.width,
        height: info.height,
        duration: info.duration,
        auto_described,
    }
}

/// Where [`move_to_trash`] puts things in this process instead of the Trash.
static TRASH_FOLDER: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

/// Has [`move_to_trash`] move things into `folder` instead of the Trash, for this process
/// (`None`: the Trash again). For tests and evaluation runs, which must not fill this Mac's
/// Trash; the editor sets it at launch from `MOTIOON_DEBUG_TRASH`.
pub fn set_trash_folder(folder: Option<std::path::PathBuf>) {
    *TRASH_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = folder;
}

/// Moves a file or folder to the Trash (it can be put back from there), or into the folder
/// given to [`set_trash_folder`].
pub fn move_to_trash(path: &std::path::Path) -> std::result::Result<(), String> {
    let folder = TRASH_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if let Some(dir) = folder {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let name = path.file_name().ok_or("no name")?;
        return std::fs::rename(path, dir.join(name)).map_err(|e| e.to_string());
    }
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|e| e.localizedDescription().to_string())
}
