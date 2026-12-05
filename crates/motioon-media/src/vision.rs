//! Image analysis (Vision, on device): subject tracking and separating the subject from the background.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};
use objc2::AnyThread;
use objc2_core_graphics::CGImage;
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelFormatType_32BGRA,
    kCVPixelFormatType_32RGBA, kCVReturnSuccess,
};
use objc2_foundation::{NSArray, NSDictionary};
use objc2_vision::{
    VNDetectFaceRectanglesRequest, VNDetectHumanRectanglesRequest,
    VNGenerateAttentionBasedSaliencyImageRequest, VNGenerateForegroundInstanceMaskRequest,
    VNImageRequestHandler, VNRequest,
};

use crate::decode::{image_cgimage, probe, video_cgimage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubjectKind {
    Face,
    Person,
    Salient,
}

/// The subject at one moment: a normalized rectangle (top-left corner origin, 0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubjectSample {
    /// Time in the source file (seconds).
    pub t: f64,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub kind: SubjectKind,
}

impl SubjectSample {
    /// The point the frame should focus on (normalized).
    pub fn focus(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

pub(crate) fn handler(image: &CGImage) -> objc2::rc::Retained<VNImageRequestHandler> {
    unsafe {
        VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            image,
            &NSDictionary::new(),
        )
    }
}

/// Normalized rectangle (x, y, w, h) and subject kind.
type Detection = (f64, f64, f64, f64, SubjectKind);

/// The main subject in the image: the largest face, otherwise a human (upper body), otherwise a salient region.
fn detect_subject(image: &CGImage) -> Result<Option<Detection>> {
    unsafe {
        let face = VNDetectFaceRectanglesRequest::new();
        let human = VNDetectHumanRectanglesRequest::new();
        human.setUpperBodyOnly(true);
        let saliency = VNGenerateAttentionBasedSaliencyImageRequest::new();
        let requests: [&VNRequest; 3] = [&face, &human, &saliency];
        handler(image)
            .performRequests_error(&NSArray::from_slice(&requests))
            .map_err(|e| anyhow!("image analysis failed: {}", e.localizedDescription()))?;

        // Vision: normalized, bottom-left corner origin → convert to top-left.
        let flip = |r: objc2_core_foundation::CGRect| {
            (
                r.origin.x,
                1.0 - r.origin.y - r.size.height,
                r.size.width,
                r.size.height,
            )
        };
        let largest = |rects: Vec<(f64, f64, f64, f64)>| {
            rects
                .into_iter()
                .max_by(|a, b| (a.2 * a.3).total_cmp(&(b.2 * b.3)))
        };
        if let Some(faces) = face.results() {
            let rects: Vec<_> = faces
                .iter()
                .filter(|f| f.confidence() > 0.5)
                .map(|f| flip(f.boundingBox()))
                .collect();
            if let Some((x, y, w, h)) = largest(rects) {
                return Ok(Some((x, y, w, h, SubjectKind::Face)));
            }
        }
        if let Some(people) = human.results() {
            let rects: Vec<_> = people.iter().map(|p| flip(p.boundingBox())).collect();
            if let Some((x, y, w, h)) = largest(rects) {
                return Ok(Some((x, y, w, h, SubjectKind::Person)));
            }
        }
        if let Some(obs) = saliency.results().and_then(|r| r.firstObject())
            && let Some(objects) = obs.salientObjects()
        {
            // Union of the salient regions.
            let mut acc: Option<(f64, f64, f64, f64)> = None;
            for o in objects.iter() {
                let (x, y, w, h) = flip(o.boundingBox());
                acc = Some(match acc {
                    None => (x, y, x + w, y + h),
                    Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x + w), d.max(y + h)),
                });
            }
            if let Some((a, b, c, d)) = acc {
                return Ok(Some((a, b, c - a, d - b, SubjectKind::Salient)));
            }
        }
        Ok(None)
    }
}

/// `track_subject` over the stretch a video layer plays (`length` seconds of layer time from
/// `trim`, at `speed`), with each sample's time given as `trim` + layer time, so callers that
/// count from the in-point need not know the speed.
pub fn track_layer_subject(
    path: &Path,
    trim: f64,
    speed: &motioon_model::Property<f64>,
    length: f64,
    step: f64,
) -> Result<Vec<SubjectSample>> {
    let map = motioon_model::SpeedMap::new(speed, length);
    let mut samples = track_subject(path, trim, trim + map.source(length), step)?;
    for s in &mut samples {
        s.t = trim + map.local(s.t - trim).unwrap_or(length);
    }
    Ok(samples)
}

/// Finds the subject in a video every `step` seconds from `from` to `to` (source seconds).
/// Moments with no subject are skipped.
pub fn track_subject(path: &Path, from: f64, to: f64, step: f64) -> Result<Vec<SubjectSample>> {
    let info = probe(path)?;
    ensure!(
        info.kind == crate::MediaKind::Video,
        "{} is not a video",
        path.display()
    );
    let duration = info.duration.unwrap_or(0.0);
    let to = to.min(duration - 0.01).max(from);
    let step = step.max(0.05);
    let mut out = Vec::new();
    let mut read_any = false;
    let mut last_err = None;
    let mut t = from.max(0.0);
    while t <= to + 1e-9 {
        // The video track may be shorter than the file's total duration: skip a frame that cannot be read.
        match video_cgimage(path, t, (640, 640)) {
            Ok(image) => {
                read_any = true;
                if let Some((x, y, w, h, kind)) = detect_subject(&image)? {
                    out.push(SubjectSample {
                        t,
                        x,
                        y,
                        w,
                        h,
                        kind,
                    });
                }
            }
            Err(e) => last_err = Some(e),
        }
        t += step;
    }
    if !read_any && let Some(e) = last_err {
        return Err(e);
    }
    Ok(out)
}

/// Finds the subject in an image (single frame).
pub fn find_subject_in_image(path: &Path) -> Result<Option<SubjectSample>> {
    let image = image_cgimage(path)?;
    Ok(
        detect_subject(&image)?.map(|(x, y, w, h, kind)| SubjectSample {
            t: 0.0,
            x,
            y,
            w,
            h,
            kind,
        }),
    )
}

/// The subject of one picture as Vision cuts it out: its pixels where the subject is,
/// transparent elsewhere, premultiplied RGBA at `w`×`h`.
struct SubjectMask {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

impl SubjectMask {
    /// How much of the pixel at (`x`, `y`) is the subject (0 to 255).
    fn alpha(&self, x: usize, y: usize) -> u8 {
        self.rgba[(y * self.w + x) * 4 + 3]
    }
}

/// Finds the subject in a picture and reads its cut-out, or `None` when it has none.
fn subject_mask(image: &CGImage) -> Result<Option<SubjectMask>> {
    unsafe {
        let request = VNGenerateForegroundInstanceMaskRequest::new();
        let handler = handler(image);
        let requests: [&VNRequest; 1] = [&request];
        handler
            .performRequests_error(&NSArray::from_slice(&requests))
            .map_err(|e| anyhow!("could not find the subject: {}", e.localizedDescription()))?;
        let Some(obs) = request.results().and_then(|r| r.firstObject()) else {
            return Ok(None);
        };
        let buffer = obs
            .generateMaskedImageOfInstances_fromRequestHandler_croppedToInstancesExtent_error(
                &obs.allInstances(),
                &handler,
                false,
            )
            .map_err(|e| {
                anyhow!(
                    "could not create subject mask: {}",
                    e.localizedDescription()
                )
            })?;
        ensure!(
            CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly)
                == kCVReturnSuccess,
            "could not lock pixel buffer"
        );
        let (w, h) = (
            CVPixelBufferGetWidth(&buffer),
            CVPixelBufferGetHeight(&buffer),
        );
        let stride = CVPixelBufferGetBytesPerRow(&buffer);
        let format = CVPixelBufferGetPixelFormatType(&buffer);
        let base = CVPixelBufferGetBaseAddress(&buffer) as *const u8;
        let result = (|| -> Result<Vec<u8>> {
            ensure!(!base.is_null(), "no pixel data");
            let bgra = match format {
                f if f == kCVPixelFormatType_32BGRA => true,
                f if f == kCVPixelFormatType_32RGBA => false,
                other => bail!("unexpected pixel format: {other:#x}"),
            };
            ensure!(w * 4 <= stride, "pixel rows shorter than the mask is wide");
            let mut rgba = vec![0u8; w * h * 4];
            for row in 0..h {
                let src = std::slice::from_raw_parts(base.add(row * stride), w * 4);
                let dst = &mut rgba[row * w * 4..(row + 1) * w * 4];
                for (d, s) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src.as_chunks::<4>().0)
                {
                    *d = if bgra { [s[2], s[1], s[0], s[3]] } else { *s };
                }
            }
            Ok(rgba)
        })();
        CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly);
        Ok(Some(SubjectMask {
            w,
            h,
            rgba: result?,
        }))
    }
}

/// The subject of a video, frame by frame, as a matte video written to `out`: white where the
/// subject is, black elsewhere, as long as the video and at its frame rate (at most 30), so
/// a layer of it lines up with the video's layer through trims, speed and loops. Used as a
/// luminance mask over a copy of the video, it shows only the subject. `progress(done, of)`
/// returns `false` to stop.
pub fn lift_video_subject(
    path: &Path,
    out: &Path,
    progress: &mut dyn FnMut(usize, usize) -> bool,
) -> Result<(u32, u32)> {
    let info = crate::probe(path)?;
    ensure!(
        info.kind == crate::MediaKind::Video,
        "{} is not a video",
        path.display()
    );
    let duration = info.duration.unwrap_or(0.0);
    ensure!(duration > 0.0, "the video has no length");
    let fps = info.fps.unwrap_or(30.0).clamp(1.0, 30.0).round() as u32;
    let even = |v: u32| (v / 2 * 2).max(2);
    let (w, h) = (even(info.width), even(info.height));
    let frames = (duration * fps as f64).floor().max(1.0) as usize;
    let mut encoder = crate::VideoEncoder::create(
        out,
        crate::EncoderOptions {
            width: w,
            height: h,
            fps_num: fps,
            fps_den: 1,
            bitrate: None,
            audio: false,
            keyframe_every: None,
            codec: crate::Codec::H264,
        },
    )?;
    // Opaque black: no subject.
    let mut bgra = [0, 0, 0, 255].repeat((w * h) as usize);
    let mut undecoded = 0;
    let mut first_error = None;
    for n in 0..frames {
        if !progress(n, frames) {
            bail!("stopped");
        }
        let t = n as f64 / fps as f64;
        match video_cgimage(path, t, (w, h)) {
            Ok(image) => match subject_mask(&image)? {
                Some(mask) => {
                    // The mask at the frame's size (nearest pixel), opaque, gray = alpha.
                    for y in 0..h as usize {
                        let sy = (y * mask.h / h as usize).min(mask.h - 1);
                        for x in 0..w as usize {
                            let sx = (x * mask.w / w as usize).min(mask.w - 1);
                            let a = mask.alpha(sx, sy);
                            let i = (y * w as usize + x) * 4;
                            bgra[i..i + 4].copy_from_slice(&[a, a, a, 255]);
                        }
                    }
                }
                None => {
                    for px in bgra.as_chunks_mut::<4>().0 {
                        *px = [0, 0, 0, 255];
                    }
                }
            },
            // A frame that does not decode (past the end of a video track shorter than the
            // file, say) keeps the matte of the frame before it, as the video holds its last
            // picture.
            Err(error) => {
                undecoded += 1;
                first_error.get_or_insert(error);
            }
        }
        encoder.push_bgra(&bgra)?;
    }
    if undecoded == frames
        && let Some(error) = first_error
    {
        return Err(error.context("no frame of the video could be read"));
    }
    encoder.finish()?;
    Ok((w, h))
}

/// Separates the subject (person, animal, object) in an image from the background and writes it
/// to `out` as a same-sized PNG with a transparent background. It stays exactly aligned with the original.
pub fn lift_subject(path: &Path, out: &Path) -> Result<(u32, u32)> {
    let image = image_cgimage(path)?;
    let mask = subject_mask(&image)?.context("no subject to lift was found in the image")?;
    let mut rgba = mask.rgba;
    for px in rgba.as_chunks_mut::<4>().0 {
        // Premultiplied → straight alpha (PNG).
        let a = px[3] as u32;
        for c in &mut px[..3] {
            *c = (*c as u32 * 255 + a / 2)
                .checked_div(a)
                .map_or(0, |v| v.min(255) as u8);
        }
    }
    image::save_buffer(
        out,
        &rgba,
        mask.w as u32,
        mask.h as u32,
        image::ColorType::Rgba8,
    )
    .with_context(|| format!("could not write {}", out.display()))?;
    Ok((mask.w as u32, mask.h as u32))
}
