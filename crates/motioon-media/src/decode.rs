//! Image and video reading (ImageIO, AVFoundation, CoreGraphics).
//!
//! Since AVFoundation objects cannot be shared across threads, video
//! readers are cached per thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use motioon_model::AssetKind;
use motioon_model::media_type::{self, is_svg};
use objc2::rc::Retained;
use objc2_av_foundation::{AVAssetImageGenerator, AVMediaTypeAudio, AVMediaTypeVideo, AVURLAsset};
use objc2_core_foundation::{CFRetained, CFURL, CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGInterpolationQuality, kCGColorSpaceSRGB,
};
use objc2_core_media::CMTime;
use objc2_foundation::{NSString, NSURL};
use objc2_image_io::CGImageSource;

/// Premultiplied RGBA8 pixel data.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
    /// A TrueType / OpenType file with a family name: its family is [`font_family`].
    Font,
}

/// The kind of asset a probed file makes.
impl From<MediaKind> for motioon_model::AssetKind {
    fn from(kind: MediaKind) -> Self {
        match kind {
            MediaKind::Image => motioon_model::AssetKind::Image,
            MediaKind::Video => motioon_model::AssetKind::Video,
            MediaKind::Audio => motioon_model::AssetKind::Audio,
            MediaKind::Font => motioon_model::AssetKind::Font,
        }
    }
}

#[derive(Clone, Debug)]
pub struct MediaInfo {
    pub kind: MediaKind,
    pub width: u32,
    pub height: u32,
    /// Seconds (absent for images).
    pub duration: Option<f64>,
    pub fps: Option<f32>,
    pub has_audio: bool,
}

pub(crate) fn file_url(path: &Path) -> Result<Retained<NSURL>> {
    let abs = std::path::absolute(path)?;
    Ok(NSURL::fileURLWithPath(&NSString::from_str(
        &abs.to_string_lossy(),
    )))
}

/// Draws a CGImage into premultiplied RGBA (downscaling to the `max` bound if needed).
pub(crate) fn picture_from_cgimage(image: &CGImage, max: Option<(u32, u32)>) -> Result<Picture> {
    let (iw, ih) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
    if iw == 0 || ih == 0 {
        bail!("empty image");
    }
    let scale = match max {
        Some((mw, mh)) => (mw as f64 / iw as f64).min(mh as f64 / ih as f64).min(1.0),
        None => 1.0,
    };
    let (w, h) = (
        ((iw as f64 * scale).round() as usize).max(1),
        ((ih as f64 * scale).round() as usize).max(1),
    );
    let mut rgba = vec![0u8; w * h * 4];
    unsafe {
        let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB));
        let ctx: CFRetained<CGContext> = CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            w,
            h,
            8,
            w * 4,
            space.as_deref(),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
        .ok_or_else(|| anyhow!("could not create bitmap context"))?;
        // Read smaller than it is: averaged well, not sampled (thin lines stay).
        if scale < 1.0 {
            CGContext::set_interpolation_quality(Some(&ctx), CGInterpolationQuality::High);
        }
        CGContext::draw_image(
            Some(&ctx),
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64)),
            Some(image),
        );
    }
    Ok(Picture {
        width: w as u32,
        height: h as u32,
        rgba,
    })
}

fn svg_tree(path: &Path) -> Result<resvg::usvg::Tree> {
    let data = std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
    resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default())
        .with_context(|| format!("{} is not an SVG this app reads", path.display()))
}

/// An SVG's size as a picture: its own, the longer side brought up to at least 1024 (an
/// icon drawn on a 24 × 24 grid is still a logo), at most 4096.
fn svg_size(tree: &resvg::usvg::Tree) -> (u32, u32) {
    let size = tree.size();
    let long = size.width().max(size.height()).max(1.0);
    let scale = (1024.0 / long).max(1.0).min(4096.0 / long);
    (
        ((size.width() * scale).round() as u32).max(1),
        ((size.height() * scale).round() as u32).max(1),
    )
}

/// An SVG drawn as a picture as large as fits in `max` (larger than its own size too: it is
/// drawn, not scaled up), or at [`svg_size`]. Sharp at any size the engine asks for.
fn decode_svg(path: &Path, max: Option<(u32, u32)>) -> Result<Picture> {
    use resvg::tiny_skia;
    let tree = svg_tree(path)?;
    let size = tree.size();
    let (w0, h0) = (size.width().max(1e-3), size.height().max(1e-3));
    let (bw, bh) = max.unwrap_or_else(|| svg_size(&tree));
    let scale = (bw as f32 / w0)
        .min(bh as f32 / h0)
        .min(motioon_engine::MAX_SVG_EDGE as f32 / w0.max(h0));
    let (w, h) = (
        ((w0 * scale).round() as u32).max(1),
        ((h0 * scale).round() as u32).max(1),
    );
    let mut pixmap = tiny_skia::Pixmap::new(w, h)
        .ok_or_else(|| anyhow!("{} is too large to draw", path.display()))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // tiny-skia's pixels are premultiplied RGBA, as the other pictures are.
    Ok(Picture {
        width: w,
        height: h,
        rgba: pixmap.take(),
    })
}

/// Reads an image file (PNG, JPEG, HEIC, WebP... anything macOS supports, and SVG).
pub fn decode_image(path: &Path, max: Option<(u32, u32)>) -> Result<Picture> {
    if is_svg(path) {
        return decode_svg(path, max);
    }
    let url = CFURL::from_file_path(std::path::absolute(path)?)
        .ok_or_else(|| anyhow!("invalid path: {}", path.display()))?;
    unsafe {
        let source = CGImageSource::with_url(&url, None)
            .ok_or_else(|| anyhow!("could not read {}", path.display()))?;
        let image = source
            .image_at_index(0, None)
            .ok_or_else(|| anyhow!("{} is not an image", path.display()))?;
        picture_from_cgimage(&image, max)
    }
}

fn image_size(path: &Path) -> Option<(u32, u32)> {
    if is_svg(path) {
        return svg_tree(path).ok().map(|t| svg_size(&t));
    }
    let url = CFURL::from_file_path(std::path::absolute(path).ok()?)?;
    unsafe {
        let source = CGImageSource::with_url(&url, None)?;
        let image = source.image_at_index(0, None)?;
        Some((
            CGImage::width(Some(&image)) as u32,
            CGImage::height(Some(&image)) as u32,
        ))
    }
}

fn apply_transform(size: CGSize, t: CGAffineTransform) -> (u32, u32) {
    // Rotation in phone videos: pass the size through the transform.
    let w = (size.width * t.a + size.height * t.c).abs();
    let h = (size.width * t.b + size.height * t.d).abs();
    (w.round() as u32, h.round() as u32)
}

/// Extracts the file's kind and basic info.
// The synchronous AVAsset APIs are deprecated but still work; the move to the async
// `load...` versions is noted in ROADMAP.md.
#[allow(deprecated)]
pub fn probe(path: &Path) -> Result<MediaInfo> {
    if !path.is_file() {
        bail!("file not found: {}", path.display());
    }
    if font_family(path).is_some() {
        return Ok(MediaInfo {
            kind: MediaKind::Font,
            width: 0,
            height: 0,
            duration: None,
            fps: None,
            has_audio: false,
        });
    }
    if let Some((width, height)) = image_size(path) {
        let is_movie = media_type::for_path(path).is_some_and(|t| t.kind == AssetKind::Video);
        if !is_movie {
            return Ok(MediaInfo {
                kind: MediaKind::Image,
                width,
                height,
                duration: None,
                fps: None,
                has_audio: false,
            });
        }
    }
    unsafe {
        let asset = AVURLAsset::URLAssetWithURL_options(&*file_url(path)?, None);
        let duration = asset.duration();
        let seconds = if duration.timescale > 0 {
            Some(duration.value as f64 / duration.timescale as f64)
        } else {
            None
        };
        let video = asset.tracksWithMediaType(AVMediaTypeVideo.context("AVMediaTypeVideo")?);
        let audio = asset.tracksWithMediaType(AVMediaTypeAudio.context("AVMediaTypeAudio")?);
        if let Some(track) = video.firstObject() {
            let (width, height) = apply_transform(track.naturalSize(), track.preferredTransform());
            return Ok(MediaInfo {
                kind: MediaKind::Video,
                width,
                height,
                duration: seconds,
                fps: Some(track.nominalFrameRate()).filter(|f| *f > 0.0),
                has_audio: audio.count() > 0,
            });
        }
        if audio.count() > 0 {
            return Ok(MediaInfo {
                kind: MediaKind::Audio,
                width: 0,
                height: 0,
                duration: seconds,
                fps: None,
                has_audio: true,
            });
        }
    }
    bail!(
        "{} is not a supported image, video, audio or font file",
        path.display()
    )
}

/// The family of a TrueType / OpenType file (`.ttf`, `.otf`, `.ttc`), read from the file
/// itself; `None` for any other file, or a font without a family name (which text layout
/// cannot use).
pub fn font_family(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 4];
    file.read_exact(&mut head).ok()?;
    if !matches!(&head, [0, 1, 0, 0] | b"OTTO" | b"true" | b"ttcf") {
        return None;
    }
    crate::web::font_family_name(&std::fs::read(path).ok()?)
}

type GeneratorCache = HashMap<(PathBuf, (u32, u32)), Retained<AVAssetImageGenerator>>;

thread_local! {
    static GENERATORS: RefCell<GeneratorCache> =
        RefCell::new(HashMap::new());
}

/// The video frame at time `seconds` (frame-accurate). `max`: the largest size.
pub fn video_frame(path: &Path, seconds: f64, max: (u32, u32)) -> Result<Picture> {
    let image = video_cgimage(path, seconds, max)?;
    picture_from_cgimage(&image, Some(max))
}

/// The video frame at time `seconds` as a CGImage (for image analysis).
#[allow(deprecated)]
pub(crate) fn video_cgimage(
    path: &Path,
    seconds: f64,
    max: (u32, u32),
) -> Result<Retained<CGImage>> {
    let key = (path.to_path_buf(), max);
    let image = GENERATORS.with(|cell| -> Result<_> {
        let mut map = cell.borrow_mut();
        if !map.contains_key(&key) {
            if map.len() > 16 {
                map.clear();
            }
            unsafe {
                let asset = AVURLAsset::URLAssetWithURL_options(&*file_url(path)?, None);
                let generator = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
                generator.setAppliesPreferredTrackTransform(true);
                let zero = CMTime::new(0, 600);
                generator.setRequestedTimeToleranceBefore(zero);
                generator.setRequestedTimeToleranceAfter(zero);
                generator.setMaximumSize(CGSize::new(max.0 as f64, max.1 as f64));
                map.insert(key.clone(), generator);
            }
        }
        let generator = &map[&key];
        let time = unsafe { CMTime::new((seconds.max(0.0) * 600.0).round() as i64, 600) };
        unsafe { generator.copyCGImageAtTime_actualTime_error(time, std::ptr::null_mut()) }.map_err(
            |e| {
                anyhow!(
                    "could not read frame ({:.3}s): {}",
                    seconds,
                    e.localizedDescription()
                )
            },
        )
    })?;
    Ok(image)
}

/// Reads an image file as a CGImage (for image analysis).
pub(crate) fn image_cgimage(path: &Path) -> Result<CFRetained<CGImage>> {
    let url = CFURL::from_file_path(std::path::absolute(path)?)
        .ok_or_else(|| anyhow!("invalid path: {}", path.display()))?;
    unsafe {
        let source = CGImageSource::with_url(&url, None)
            .ok_or_else(|| anyhow!("could not read {}", path.display()))?;
        source
            .image_at_index(0, None)
            .ok_or_else(|| anyhow!("{} is not an image", path.display()))
    }
}
