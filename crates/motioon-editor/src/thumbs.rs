//! Thumbnails for the timeline: images themselves, frames from videos.
//!
//! Decoding is slow, so it is done sequentially on a single background thread; returns `None`
//! for a thumbnail that is not ready (the editor asks again on periodic redraw). Results stay
//! in the cache while their file is unchanged: one written or replaced since (a logo saved a
//! moment after it was named, a file of the same name put in its place) is read again.

use std::collections::{HashMap, VecDeque};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui::RenderImage;
use motioon_model::LockExt;

/// (file, source time in ms — -1 for images, pixel height)
type Key = (PathBuf, i64, u32);

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: Option<std::time::SystemTime>,
    size: u64,
    device: u64,
    inode: u64,
    changed: (i64, i64),
}

/// A replacement can retain the old modification time; file identity and change time
/// keep the thumbnail in sync with what now lives at the path (`None`: not there).
fn modified(path: &std::path::Path) -> Option<FileStamp> {
    let m = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: m.modified().ok(),
        size: m.len(),
        device: m.dev(),
        inode: m.ino(),
        changed: (m.ctime(), m.ctime_nsec()),
    })
}

#[derive(Default)]
struct State {
    /// Each picture with its file's identity when it was read (a failure too).
    done: HashMap<Key, (Option<FileStamp>, Option<Arc<RenderImage>>)>,
    /// Pictures cropped to the shape of a box (`cover`): by the picture and the box's
    /// width to height, in thousandths.
    cropped: HashMap<(gpui::ImageId, u32), Arc<RenderImage>>,
    queue: VecDeque<Key>,
    worker: bool,
    in_flight: Option<Key>,
}

#[derive(Clone, Default)]
pub struct Thumbs {
    state: Arc<Mutex<State>>,
}

/// At most this many thumbnails in the cache (old entries are not evicted; at the limit new
/// ones are not requested and the most recently requested take priority).
const MAX_QUEUE: usize = 64;

impl Thumbs {
    /// Are thumbnails being loaded in the background (polling continues so they get drawn when done)?
    pub fn busy(&self) -> bool {
        self.state.locked().worker
    }

    pub fn image(&self, path: PathBuf, height: u32) -> Option<Arc<RenderImage>> {
        self.get((path, -1, height))
    }

    /// The video frame at `seconds` (the caller rounds the time: same frame, same entry).
    pub fn video_frame(
        &self,
        path: PathBuf,
        seconds: f64,
        height: u32,
    ) -> Option<Arc<RenderImage>> {
        self.get((path, (seconds.max(0.0) * 1000.0).round() as i64, height))
    }

    /// A completed decode failure for this file, rather than a picture still loading.
    pub fn image_failed(&self, path: &Path, height: u32) -> bool {
        self.failed(&(path.to_path_buf(), -1, height))
    }

    pub fn video_frame_failed(&self, path: &Path, seconds: f64, height: u32) -> bool {
        self.failed(&(
            path.to_path_buf(),
            (seconds.max(0.0) * 1000.0).round() as i64,
            height,
        ))
    }

    fn failed(&self, key: &Key) -> bool {
        let now = modified(&key.0);
        self.state
            .locked()
            .done
            .get(key)
            .is_some_and(|(when, image)| *when == now && image.is_none())
    }

    /// `image` filling its box as `object-fit: cover` does, with the box's corners rounded by
    /// `radius`. GPUI rounds a fitted picture's own bounds, which reach past the box when it
    /// covers it, and clips only to a rectangle: its corners would show square. So the
    /// picture is cropped to the box's shape where it is drawn, and drawn exactly in it.
    pub fn cover(
        &self,
        image: Arc<RenderImage>,
        radius: gpui::Corners<gpui::Pixels>,
    ) -> impl gpui::IntoElement {
        use gpui::Styled as _;
        let me = self.clone();
        gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                if bw <= 0. || bh <= 0. {
                    return;
                }
                let picture = me.cropped(&image, bw / bh);
                let radius = radius.clamp_radii_for_quad_size(bounds.size);
                let _ = window.paint_image(bounds, bounds, radius, picture, 0, false);
            },
        )
        .size_full()
    }

    /// `image`'s middle, cut to `aspect` (width / height); made once for each.
    fn cropped(&self, image: &Arc<RenderImage>, aspect: f32) -> Arc<RenderImage> {
        // Allocations can be reused after a source picture changes; image IDs cannot.
        let key = (image.id, (aspect * 1000.).round() as u32);
        if let Some(hit) = self.state.locked().cropped.get(&key) {
            return hit.clone();
        }
        let size = image.size(0);
        let (w, h) = (size.width.0.max(1) as u32, size.height.0.max(1) as u32);
        let (cw, ch) = if w as f32 / h as f32 > aspect {
            (((h as f32 * aspect).round() as u32).clamp(1, w), h)
        } else {
            (w, ((w as f32 / aspect).round() as u32).clamp(1, h))
        };
        let (x0, y0) = ((w - cw) / 2, (h - ch) / 2);
        let made = image.as_bytes(0).and_then(|bytes| {
            let mut out = Vec::with_capacity((cw * ch * 4) as usize);
            for y in y0..y0 + ch {
                let start = ((y * w + x0) * 4) as usize;
                out.extend_from_slice(bytes.get(start..start + (cw * 4) as usize)?);
            }
            image::RgbaImage::from_raw(cw, ch, out)
                .map(|buf| Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
        });
        let picture = made.unwrap_or_else(|| image.clone());
        self.state.locked().cropped.insert(key, picture.clone());
        picture
    }

    fn get(&self, key: Key) -> Option<Arc<RenderImage>> {
        let now = modified(&key.0);
        let mut st = self.state.locked();
        if let Some((when, hit)) = st.done.get(&key) {
            if *when == now {
                return hit.clone();
            }
            // Changed (or there now): read again; the old picture stands in meanwhile.
            let old = hit.clone();
            if st.in_flight.as_ref() != Some(&key) && !st.queue.contains(&key) {
                st.queue.push_front(key);
                st.queue.truncate(MAX_QUEUE);
            }
            if !st.worker {
                st.worker = true;
                let me = self.clone();
                std::thread::spawn(move || me.work());
            }
            return old;
        }
        if st.in_flight.as_ref() != Some(&key) && !st.queue.contains(&key) {
            // Most recent request first: frames visible while scrolling or zooming should not wait.
            st.queue.push_front(key);
            st.queue.truncate(MAX_QUEUE);
        }
        if !st.worker {
            st.worker = true;
            let me = self.clone();
            std::thread::spawn(move || me.work());
        }
        None
    }

    fn work(self) {
        loop {
            let key = {
                let mut st = self.state.locked();
                match st.queue.pop_front() {
                    Some(k) => {
                        st.in_flight = Some(k.clone());
                        k
                    }
                    None => {
                        st.worker = false;
                        return;
                    }
                }
            };
            crate::debug_control::count("thumbnails");
            let (path, ms, height) = key.clone();
            let when = modified(&path);
            // Height fixed, width by aspect ratio (at most 4×).
            let max = (height.saturating_mul(4), height);
            let picture = if ms < 0 {
                motioon_media::decode_image(&path, Some(max))
            } else {
                motioon_media::video_frame(&path, ms as f64 / 1000.0, max)
            };
            let image = picture.ok().and_then(|p| {
                // gpui expects BGRA; the decoder gives RGBA.
                let mut bgra = p.rgba;
                for px in bgra.as_chunks_mut::<4>().0 {
                    px.swap(0, 2);
                }
                image::RgbaImage::from_raw(p.width, p.height, bgra)
                    .map(|buf| Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
            });
            let mut st = self.state.locked();
            st.done.insert(key, (when, image));
            st.in_flight = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_a_picture_refreshes_thumbnails_even_when_its_timestamp_is_preserved() {
        let dir =
            std::env::temp_dir().join(format!("motioon-thumbs-replaced-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("picture.png");
        let replacement = dir.join("replacement.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]))
            .save(&file)
            .unwrap();
        let original_time = std::fs::metadata(&file).unwrap().modified().unwrap();
        let thumbs = Thumbs::default();
        let original = settled(&thumbs, &file).unwrap();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 255, 0, 255]))
            .save(&replacement)
            .unwrap();
        std::fs::File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(original_time))
            .unwrap();
        std::fs::rename(&replacement, &file).unwrap();
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            original_time
        );
        let start = std::time::Instant::now();
        loop {
            let current = thumbs.image(file.clone(), 64);
            if current
                .as_ref()
                .is_some_and(|image| image.as_bytes(0) != original.as_bytes(0))
            {
                break;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(3),
                "the replaced picture still shows the old pixels"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_new_picture_cannot_reuse_an_older_pictures_cached_crop() {
        let thumbs = Thumbs::default();
        let make = |color| {
            RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_pixel(
                8,
                8,
                image::Rgba(color),
            ))])
        };
        let mut picture = Arc::new(make([0, 0, 255, 255]));
        let first = thumbs.cropped(&picture, 2.0);
        // Reuse the allocation deterministically, as an allocator may after the old
        // source image is released. This new picture has its own GPUI image identity.
        *Arc::get_mut(&mut picture).unwrap() = make([0, 255, 0, 255]);
        let changed = thumbs.cropped(&picture, 2.0);
        assert_ne!(first.as_bytes(0), changed.as_bytes(0));
        assert!(
            changed
                .as_bytes(0)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| *pixel == [0, 255, 0, 255])
        );
        assert!(
            Arc::ptr_eq(&changed, &thumbs.cropped(&picture, 2.0)),
            "an unchanged picture should reuse its crop"
        );
    }

    /// Asks for `path` until the cache has settled on an answer (`None` when the file is not
    /// there or does not read).
    fn settled(thumbs: &Thumbs, path: &std::path::Path) -> Option<Arc<RenderImage>> {
        let started = std::time::Instant::now();
        loop {
            let got = thumbs.image(path.to_path_buf(), 64);
            if got.is_some()
                || (!thumbs.busy() && started.elapsed() > std::time::Duration::from_millis(200))
            {
                return got;
            }
            assert!(
                started.elapsed() < std::time::Duration::from_secs(10),
                "the picture was not read"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn a_picture_named_before_its_file_is_written_shows_once_it_is_there() {
        let dir = std::env::temp_dir().join(format!("motioon-thumbs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("logo.png");
        let thumbs = Thumbs::default();
        assert!(
            !thumbs.image_failed(&file, 64),
            "an unrequested picture is not a decode failure"
        );
        assert!(
            settled(&thumbs, &file).is_none(),
            "a missing file gave a picture"
        );
        assert!(
            thumbs.image_failed(&file, 64),
            "a completed failure is distinguishable from loading"
        );
        let poster = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/assets/poster.png");
        std::fs::copy(poster, &file).unwrap();
        assert!(
            !thumbs.image_failed(&file, 64),
            "a restored file is no longer a current failure"
        );
        assert!(
            settled(&thumbs, &file).is_some(),
            "the file written since was not read"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
