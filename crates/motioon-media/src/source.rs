//! AVFoundation / ImageIO implementation of the engine's `MediaSource` interface.

use std::collections::{HashMap, VecDeque};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use motioon_engine::MediaSource;
use vello::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};

use crate::decode::{Picture, decode_image, video_frame};
use crate::frames::frame_in_order;
use motioon_model::LockExt;

type ImageKey = (PathBuf, (u32, u32));
type FrameKey = (PathBuf, i64, (u32, u32));
#[derive(Clone, Copy, PartialEq, Eq)]
struct ImageStamp {
    length: u64,
    modified: Option<SystemTime>,
    identity: (u64, u64),
    changed: (i64, i64),
}

struct CachedImage {
    picture: Option<ImageData>,
    stamp: Option<ImageStamp>,
}

fn image_stamp(path: &Path) -> Option<ImageStamp> {
    std::fs::metadata(path).ok().map(|m| ImageStamp {
        length: m.len(),
        modified: m.modified().ok(),
        // Atomic replacements can keep both the length and the modification time.
        identity: (m.dev(), m.ino()),
        changed: (m.ctime(), m.ctime_nsec()),
    })
}

const IMAGE_REFRESH_INTERVAL: Duration = Duration::from_millis(250);

/// Cached media source. Images are cached in full, video frames for the last
/// `FRAME_CACHE` frames.
#[derive(Default)]
pub struct AvMediaSource {
    images: Mutex<HashMap<ImageKey, CachedImage>>,
    image_checked: Mutex<Option<Instant>>,
    image_revision: AtomicU64,
    frames: Mutex<VecDeque<(FrameKey, ImageData)>>,
    /// While scrubbing, video frames are read on a thread of their own (see `set_scrubbing`).
    scrubbing: AtomicBool,
    scrub: Arc<Scrub>,
    scrub_thread: Mutex<bool>,
    /// Videos and their proxies (see `proxy.rs`), and whether to read them.
    proxies: Mutex<HashMap<PathBuf, PathBuf>>,
    use_proxies: AtomicBool,
}

/// What the scrubbing thread shares with the source.
#[derive(Default)]
struct Scrub {
    /// The frames asked for and not read yet: one per video, the latest replaces the one
    /// before it.
    wanted: Mutex<Vec<FrameKey>>,
    wake: Condvar,
    /// Read and not yet moved to the cache.
    done: Mutex<Vec<(FrameKey, ImageData)>>,
    /// Frames read so far: a change means there is something new to draw.
    arrived: AtomicU64,
    reading: AtomicBool,
    closed: AtomicBool,
}

/// Reads one video frame: in order where the video can be read that way (the next frame
/// costs one decode); otherwise, and if that fails, each frame on its own.
fn read_frame(key: &FrameKey) -> Option<ImageData> {
    let (path, ms, max) = key;
    let seconds = *ms as f64 / 1000.0;
    let decoded = match frame_in_order(path, seconds, *max) {
        Ok(Some(p)) => Ok(p),
        Ok(None) | Err(_) => video_frame(path, seconds, *max),
    };
    match decoded {
        Ok(p) => Some(to_image_data(p)),
        Err(e) => {
            eprintln!("motioon: {e:#}");
            None
        }
    }
}

impl Scrub {
    fn run(&self) {
        loop {
            let key = {
                let mut wanted = self.wanted.locked();
                loop {
                    if self.closed.load(Ordering::Relaxed) {
                        return;
                    }
                    if !wanted.is_empty() {
                        self.reading.store(true, Ordering::Relaxed);
                        break wanted.remove(0);
                    }
                    wanted = self
                        .wake
                        .wait(wanted)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            };
            if let Some(img) = read_frame(&key) {
                self.done.locked().push((key, img));
            }
            self.arrived.fetch_add(1, Ordering::Relaxed);
            self.reading.store(false, Ordering::Relaxed);
        }
    }
}

impl Drop for AvMediaSource {
    fn drop(&mut self) {
        self.scrub.closed.store(true, Ordering::Relaxed);
        self.scrub.wake.notify_all();
    }
}

const FRAME_CACHE: usize = 24;

fn to_image_data(p: Picture) -> ImageData {
    ImageData {
        data: Blob::new(Arc::new(p.rgba)),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
        width: p.width,
        height: p.height,
    }
}

impl AvMediaSource {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Scrubbing jumps around in a video, and a jump is read again from the keyframe before
    /// it: with keyframes seconds apart that is 100 ms and more, too long to wait for while
    /// the pointer moves. With this on, `video_frame` does not wait: a frame that is not in
    /// the cache is read on a thread and the video's last picture stands in until it is
    /// there (`arrived` changes then). Only the newest request of a video is read.
    pub fn set_scrubbing(&self, on: bool) {
        self.scrubbing.store(on, Ordering::Relaxed);
    }

    /// The proxies there are: (video, proxy). Replaces the ones given before.
    pub fn set_proxies(&self, proxies: impl IntoIterator<Item = (PathBuf, PathBuf)>) {
        *self.proxies.locked() = proxies.into_iter().collect();
    }

    /// Whether frames of a video with a proxy are read from the proxy: on while the time
    /// moves, off for a still frame at full quality.
    pub fn use_proxies(&self, on: bool) {
        self.use_proxies.store(on, Ordering::Relaxed);
    }

    /// New scrub frames and changed image files invalidate even a paused preview.
    pub fn arrived(&self) -> u64 {
        self.refresh_images_at(Instant::now());
        self.scrub
            .arrived
            .load(Ordering::Relaxed)
            .wrapping_add(self.image_revision.load(Ordering::Relaxed))
    }

    /// Whether a frame asked for while scrubbing is still being read.
    pub fn pending(&self) -> bool {
        self.scrub.reading.load(Ordering::Relaxed) || !self.scrub.wanted.locked().is_empty()
    }

    fn cache(&self, key: FrameKey, img: ImageData) {
        let mut frames = self.frames.locked();
        if frames.len() >= FRAME_CACHE {
            frames.pop_front();
        }
        frames.push_back((key, img));
    }

    fn image_with(
        &self,
        path: &Path,
        max: (u32, u32),
        decode: impl FnOnce() -> Option<ImageData>,
    ) -> Option<ImageData> {
        self.refresh_images_at(Instant::now());
        let key = (path.to_path_buf(), max);
        let stamp = if let Some(hit) = self.images.locked().get(&key) {
            if let Some(picture) = &hit.picture {
                return Some(picture.clone());
            }
            // A restored or repaired file should recover without reopening the project.
            // Keep unchanged failures cached so a corrupt image is not decoded every frame.
            let stamp = image_stamp(path);
            if stamp == hit.stamp {
                return None;
            }
            stamp
        } else {
            image_stamp(path)
        };
        let picture = decode();
        self.images.locked().insert(
            key,
            CachedImage {
                picture: picture.clone(),
                stamp,
            },
        );
        picture
    }

    fn refresh_images_at(&self, now: Instant) {
        let mut checked = self.image_checked.locked();
        if checked.is_some_and(|last| now.saturating_duration_since(last) < IMAGE_REFRESH_INTERVAL)
        {
            return;
        }
        *checked = Some(now);
        drop(checked);
        let mut images = self.images.locked();
        let before = images.len();
        // Check each file once per interval, even if it is cached at several sizes.
        // Rendering an unchanged frame keeps the decoded pixels without per-frame I/O.
        let mut stamps = HashMap::new();
        images.retain(|(path, _), image| {
            image.stamp
                == *stamps
                    .entry(path.clone())
                    .or_insert_with(|| image_stamp(path))
        });
        if images.len() != before {
            self.image_revision.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Asks the scrubbing thread for a frame; the video's newest picture meanwhile.
    fn scrub_frame(&self, key: FrameKey) -> Option<ImageData> {
        let stand_in = self
            .frames
            .locked()
            .iter()
            .rev()
            .find(|(k, _)| k.0 == key.0 && k.2 == key.2)
            .map(|(_, img)| img.clone());
        // Nothing of this video yet: wait for the frame this once.
        let stand_in = stand_in?;
        {
            let mut started = self.scrub_thread.locked();
            if !*started {
                let scrub = self.scrub.clone();
                // Marked as started only once it runs: one that could not start is tried
                // again with the next frame.
                match std::thread::Builder::new()
                    .name("motioon-scrub".into())
                    .spawn(move || scrub.run())
                {
                    Ok(_) => *started = true,
                    Err(e) => eprintln!("motioon: the scrubbing thread could not start: {e}"),
                }
            }
        }
        let mut wanted = self.scrub.wanted.locked();
        wanted.retain(|k| !(k.0 == key.0 && k.2 == key.2));
        wanted.push(key);
        self.scrub.wake.notify_one();
        Some(stand_in)
    }
}

/// The most videos [`warm_up`] opens.
const WARM_UP_VIDEOS: usize = 8;

/// Reads a small first frame of each video on a thread of its own, so the first frame drawn
/// of one does not wait. The first video frame read in a process costs 150–400 ms (starting
/// AVFoundation), each video's first one some tens more; when a project opens, that was paid
/// by the first jump or by the playhead reaching a video. Errors are left to the frame read
/// later, which says them.
pub fn warm_up(videos: Vec<PathBuf>) {
    if videos.is_empty() {
        return;
    }
    let started = std::thread::Builder::new()
        .name("motioon-warm-up".into())
        .spawn(move || {
            for video in videos.into_iter().take(WARM_UP_VIDEOS) {
                let _ = crate::decode::video_frame(&video, 0.0, (64, 64));
            }
        });
    if let Err(e) = started {
        eprintln!("motioon: the thread that opens the videos could not start: {e}");
    }
}

impl MediaSource for AvMediaSource {
    fn image(&self, path: &Path, max: (u32, u32)) -> Option<ImageData> {
        self.image_with(path, max, || match decode_image(path, Some(max)) {
            Ok(p) => Some(to_image_data(p)),
            Err(e) => {
                eprintln!("motioon: could not read image: {e:#}");
                None
            }
        })
    }

    fn video_frame(&self, path: &Path, seconds: f64, max: (u32, u32)) -> Option<ImageData> {
        let proxy = if self.use_proxies.load(Ordering::Relaxed) {
            self.proxies.locked().get(path).cloned()
        } else {
            None
        };
        let path = proxy.as_deref().unwrap_or(path);
        // Time rounded to milliseconds as the cache key (the caller rounds to the frame rate).
        let key = (path.to_path_buf(), (seconds * 1000.0).round() as i64, max);
        // What the scrubbing thread has read since.
        for (k, img) in std::mem::take(&mut *self.scrub.done.locked()) {
            self.cache(k, img);
        }
        if let Some((_, img)) = self.frames.locked().iter().find(|(k, _)| *k == key) {
            return Some(img.clone());
        }
        if self.scrubbing.load(Ordering::Relaxed)
            && let Some(stand_in) = self.scrub_frame(key.clone())
        {
            return Some(stand_in);
        }
        let img = read_frame(&key)?;
        self.cache(key, img.clone());
        Some(img)
    }
}

#[cfg(test)]
mod image_recovery_tests {
    use super::*;

    struct TestImage(PathBuf);

    impl TestImage {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "motioon-image-recovery-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir.join("poster.png"))
        }

        fn restore(&self) {
            let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/full.motioon/assets/poster.png");
            std::fs::copy(fixture, &self.0).unwrap();
        }
    }

    impl Drop for TestImage {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    #[test]
    fn missing_images_recover_when_the_file_appears() {
        let image = TestImage::new();
        let media = AvMediaSource::default();
        assert!(media.image(&image.0, (64, 64)).is_none());
        assert!(
            media
                .image_with(&image.0, (64, 64), || panic!(
                    "an unchanged missing file must not decode again"
                ))
                .is_none()
        );
        image.restore();
        assert!(media.image(&image.0, (64, 64)).is_some());
        assert!(
            media
                .image_with(&image.0, (64, 64), || panic!(
                    "a successful image must stay cached"
                ))
                .is_some()
        );
    }

    #[test]
    fn corrupt_images_recover_when_the_file_is_repaired() {
        let image = TestImage::new();
        std::fs::write(&image.0, b"not an image").unwrap();
        let media = AvMediaSource::default();
        assert!(media.image(&image.0, (64, 64)).is_none());
        assert!(
            media
                .image_with(&image.0, (64, 64), || panic!(
                    "an unchanged corrupt file must not decode again"
                ))
                .is_none()
        );
        image.restore();
        assert!(media.image(&image.0, (64, 64)).is_some());
    }

    #[test]
    fn loaded_images_refresh_after_an_atomic_file_replacement() {
        let image = TestImage::new();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]))
            .save(&image.0)
            .unwrap();
        let media = AvMediaSource::default();
        let first = media.image(&image.0, (64, 64)).unwrap();
        let before = media.arrived();
        let checked = media.image_checked.locked().unwrap();
        let changed = image.0.with_file_name("replacement.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 255, 0, 255]))
            .save(&changed)
            .unwrap();
        let modified = std::fs::metadata(&image.0).unwrap().modified().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&changed)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        std::fs::rename(changed, &image.0).unwrap();

        media.refresh_images_at(checked + IMAGE_REFRESH_INTERVAL / 2);
        assert_eq!(
            media.image_revision.load(Ordering::Relaxed),
            before,
            "the file check is throttled"
        );
        media.refresh_images_at(checked + IMAGE_REFRESH_INTERVAL);
        assert!(
            media.arrived() > before,
            "a paused preview must know its image changed"
        );
        let after = media.image(&image.0, (64, 64)).unwrap();
        assert_ne!(first.data.data(), after.data.data());
        assert_eq!(&after.data.data()[..4], &[0, 255, 0, 255]);
        assert!(
            media
                .image_with(&image.0, (64, 64), || panic!(
                    "unchanged pixels must stay cached"
                ))
                .is_some()
        );
    }

    #[test]
    fn removing_and_restoring_a_loaded_image_invalidates_every_cached_size() {
        let image = TestImage::new();
        image.restore();
        let media = AvMediaSource::default();
        let first = media.image(&image.0, (64, 64)).unwrap();
        assert!(media.image(&image.0, (128, 128)).is_some());
        let before = media.arrived();
        let checked = media.image_checked.locked().unwrap();
        std::fs::remove_file(&image.0).unwrap();
        media.refresh_images_at(checked + IMAGE_REFRESH_INTERVAL);
        assert!(media.arrived() > before);
        assert!(media.image(&image.0, (64, 64)).is_none());
        assert!(media.image(&image.0, (128, 128)).is_none());
        image.restore();
        media.refresh_images_at(checked + IMAGE_REFRESH_INTERVAL * 2);
        assert_eq!(
            media.image(&image.0, (64, 64)).unwrap().data.data(),
            first.data.data()
        );
        assert!(media.image(&image.0, (128, 128)).is_some());
    }
}
