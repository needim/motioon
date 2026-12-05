//! Reading a video's frames in order, for playback and export.
//!
//! `AVAssetImageGenerator` (see `decode::video_frame`) decodes again from the last keyframe for
//! every frame it is asked for: with keyframes seconds apart, one frame costs tens of
//! milliseconds. Here a reader stays open per video and steps forward, so the next frame
//! costs one decode; only a jump (a seek, a loop, playing backwards) starts again from a
//! keyframe.
//!
//! AVFoundation objects cannot be shared across threads: the readers are kept per thread.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

use anyhow::{Context, Result, anyhow, bail, ensure};
use objc2::rc::Retained;
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVAssetTrack,
    AVMediaCharacteristicContainsAlphaChannel, AVMediaTypeVideo, AVURLAsset,
};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGImage;
use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeRange, kCMTimePositiveInfinity};
use objc2_core_video::{
    CVPixelBuffer, kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::NSNumber;

use crate::decode::{Picture, file_url, picture_from_cgimage};
use crate::{cf_key, dict};

/// Readers kept open on a thread: enough for a few videos playing at once (or the same
/// video at several places), each holding a decoder.
const MAX_READERS: usize = 6;
/// Further ahead than this, starting again at the new time is cheaper than decoding the
/// frames in between.
const STEP_AHEAD: f64 = 2.0;
/// Frame times are compared with this tolerance (seconds).
const EPS: f64 = 0.0005;

type Frame = (f64, Retained<CMSampleBuffer>);

struct Reader {
    path: PathBuf,
    max: (u32, u32),
    track: Retained<AVAssetTrack>,
    asset: Retained<AVURLAsset>,
    /// The size frames are read at (the video's own size, within `max`).
    size: (usize, usize),
    /// Seconds one frame lasts.
    frame: f64,
    reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderTrackOutput>,
    /// The frame showing at the time last asked for, and the one after it (read to know
    /// where the current one ends).
    current: Option<Frame>,
    next: Option<Frame>,
    ended: bool,
    /// When it was last used (a counter): the one unused the longest makes room.
    used: u64,
}

thread_local! {
    static READERS: RefCell<(u64, Vec<Reader>)> = const { RefCell::new((0, Vec::new())) };
}

/// The frame of the video showing at `seconds`, read in order when the time moves forward.
/// `None`: this video is not read this way (it is rotated or has transparency); use
/// `decode::video_frame`.
pub fn frame_in_order(path: &Path, seconds: f64, max: (u32, u32)) -> Result<Option<Picture>> {
    let seconds = seconds.max(0.0);
    READERS.with(|cell| {
        let (clock, readers) = &mut *cell.borrow_mut();
        *clock += 1;
        // A reader of this video that is at this time or shortly before it.
        let near = readers.iter().position(|r| {
            r.path == path
                && r.max == max
                && r.current
                    .as_ref()
                    .is_some_and(|(at, _)| *at <= seconds + EPS && seconds - *at <= STEP_AHEAD)
        });
        let i = match near {
            Some(i) => i,
            None => {
                // One of this video that is elsewhere starts again here, unless it is in use
                // too (the same video on two layers): then, and for a new video, a new one.
                let idle = readers
                    .iter()
                    .position(|r| r.path == path && r.max == max && r.used + 1 < *clock);
                match idle {
                    Some(i) => {
                        readers[i].seek(seconds)?;
                        i
                    }
                    None => {
                        let Some(reader) = Reader::open(path, max, seconds)? else {
                            return Ok(None);
                        };
                        if readers.len() >= MAX_READERS
                            && let Some(oldest) =
                                (0..readers.len()).min_by_key(|&i| readers[i].used)
                        {
                            readers.swap_remove(oldest);
                        }
                        readers.push(reader);
                        readers.len() - 1
                    }
                }
            }
        };
        let reader = &mut readers[i];
        reader.used = *clock;
        match reader.frame_at(seconds) {
            Ok(picture) => Ok(Some(picture)),
            Err(e) => {
                // A reader that failed is not asked again.
                readers.swap_remove(i);
                Err(e)
            }
        }
    })
}

/// Whether the video has transparency (H.264 has none to keep).
#[allow(deprecated)]
pub(crate) fn has_alpha(path: &Path) -> bool {
    unsafe {
        let Ok(url) = file_url(path) else {
            return false;
        };
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let Some(media) = AVMediaTypeVideo else {
            return false;
        };
        let tracks = asset.tracksWithMediaType(media);
        tracks.firstObject().is_some_and(|track| {
            AVMediaCharacteristicContainsAlphaChannel
                .is_some_and(|c| track.hasMediaCharacteristic(c))
        })
    }
}

impl Reader {
    #[allow(deprecated)]
    fn open(path: &Path, max: (u32, u32), seconds: f64) -> Result<Option<Self>> {
        unsafe {
            let asset = AVURLAsset::URLAssetWithURL_options(&*file_url(path)?, None);
            let tracks = asset.tracksWithMediaType(AVMediaTypeVideo.context("AVMediaTypeVideo")?);
            let track = tracks
                .firstObject()
                .ok_or_else(|| anyhow!("no video in {}", path.display()))?;
            // The reader gives the frames as they are stored: a rotated video (a phone's)
            // and one with transparency are left to the image generator, which handles both.
            let t = track.preferredTransform();
            let upright = t.a == 1.0 && t.b == 0.0 && t.c == 0.0 && t.d == 1.0;
            let alpha = AVMediaCharacteristicContainsAlphaChannel
                .is_some_and(|c| track.hasMediaCharacteristic(c));
            if !upright || alpha {
                return Ok(None);
            }
            let natural = track.naturalSize();
            ensure!(
                natural.width >= 1.0 && natural.height >= 1.0,
                "empty video: {}",
                path.display()
            );
            let scale = (max.0 as f64 / natural.width)
                .min(max.1 as f64 / natural.height)
                .min(1.0);
            let size = (
                ((natural.width * scale).round() as usize).max(1),
                ((natural.height * scale).round() as usize).max(1),
            );
            let rate = track.nominalFrameRate() as f64;
            let frame = if rate > 0.0 { 1.0 / rate } else { 1.0 / 30.0 };
            let (reader, output) = start(&asset, &track, size, seconds - 2.0 * frame)?;
            Ok(Some(Self {
                path: path.to_path_buf(),
                max,
                track,
                asset,
                size,
                frame,
                reader,
                output,
                current: None,
                next: None,
                ended: false,
                used: 0,
            }))
        }
    }

    fn seek(&mut self, seconds: f64) -> Result<()> {
        unsafe { self.reader.cancelReading() };
        // A little before the time: the frame showing at `seconds` starts at or before it.
        let (reader, output) = start(
            &self.asset,
            &self.track,
            self.size,
            seconds - 2.0 * self.frame,
        )?;
        self.reader = reader;
        self.output = output;
        self.current = None;
        self.next = None;
        self.ended = false;
        Ok(())
    }

    fn read(&mut self) -> Result<Option<Frame>> {
        unsafe {
            while let Some(buffer) = self.output.copyNextSampleBuffer() {
                let at = buffer.presentation_time_stamp().seconds();
                // A buffer without an image marks a gap, not a frame.
                if at.is_finite() && buffer.image_buffer().is_some() {
                    return Ok(Some((at, buffer)));
                }
            }
            if self.reader.status() == AVAssetReaderStatus::Failed {
                let reason = self
                    .reader
                    .error()
                    .map(|e| e.localizedDescription().to_string())
                    .unwrap_or_default();
                bail!("could not read video {}: {reason}", self.path.display());
            }
        }
        Ok(None)
    }

    /// Steps forward to the frame showing at `seconds`: the last one starting at or before it
    /// (the first one, before the video's first frame; the last one, after its end).
    fn frame_at(&mut self, seconds: f64) -> Result<Picture> {
        loop {
            if self.next.is_none() && !self.ended {
                self.next = self.read()?;
                self.ended = self.next.is_none();
            }
            match &self.next {
                Some((at, _)) if *at <= seconds + EPS || self.current.is_none() => {
                    self.current = self.next.take();
                }
                _ => break,
            }
        }
        let (_, buffer) = self
            .current
            .as_ref()
            .ok_or_else(|| anyhow!("no frame at {seconds:.3}s in {}", self.path.display()))?;
        picture(buffer)
    }
}

/// A reader of `track` giving BGRA frames of `size` from `seconds` on.
fn start(
    asset: &AVURLAsset,
    track: &AVAssetTrack,
    size: (usize, usize),
    seconds: f64,
) -> Result<(Retained<AVAssetReader>, Retained<AVAssetReaderTrackOutput>)> {
    unsafe {
        let reader = AVAssetReader::assetReaderWithAsset_error(asset)
            .map_err(|e| anyhow!("could not read video: {}", e.localizedDescription()))?;
        let format = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
        let (width, height) = (NSNumber::new_usize(size.0), NSNumber::new_usize(size.1));
        let settings = dict(&[
            (cf_key(kCVPixelBufferPixelFormatTypeKey), &format),
            (cf_key(kCVPixelBufferWidthKey), &width),
            (cf_key(kCVPixelBufferHeightKey), &height),
        ]);
        let output = AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
            track,
            Some(&settings),
        );
        output.setAlwaysCopiesSampleData(false);
        ensure!(reader.canAddOutput(&output), "cannot add video output");
        reader.addOutput(&output);
        reader.setTimeRange(CMTimeRange {
            start: CMTime::new((seconds.max(0.0) * 600.0).floor() as i64, 600),
            duration: kCMTimePositiveInfinity,
        });
        ensure!(reader.startReading(), "could not start reading video");
        Ok((reader, output))
    }
}

#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {
    fn VTCreateCGImageFromCVPixelBuffer(
        pixel_buffer: &CVPixelBuffer,
        options: *const std::ffi::c_void,
        image_out: *mut *mut CGImage,
    ) -> i32;
}

/// The frame's pixels, through a CGImage like the image generator's frames: the colors come
/// out the same whichever way a frame was read.
fn picture(buffer: &CMSampleBuffer) -> Result<Picture> {
    unsafe {
        let pixels = buffer
            .image_buffer()
            .ok_or_else(|| anyhow!("video frame without an image"))?;
        let mut raw: *mut CGImage = std::ptr::null_mut();
        let status = VTCreateCGImageFromCVPixelBuffer(&pixels, std::ptr::null(), &mut raw);
        let image: CFRetained<CGImage> = NonNull::new(raw)
            .filter(|_| status == 0)
            .map(|p| CFRetained::from_raw(p))
            .ok_or_else(|| anyhow!("could not read video frame ({status})"))?;
        picture_from_cgimage(&image, None)
    }
}
