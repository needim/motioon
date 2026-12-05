//! Proxy media: a smaller copy of a large video for the editor to play and scrub.
//!
//! A 4K video costs a large decode for every frame, and a file with keyframes seconds apart
//! costs a decode of every frame since the last keyframe for every jump. The proxy is H.264
//! at most [`PROXY_EDGE`] pixels on its long side with a keyframe every few frames, kept in
//! the project's `.cache/proxies/`. The editor shows it while the time moves (playing,
//! scrubbing) and the original when it stands still; exports and agents' frames always read
//! the original. A proxy is not part of the document: deleting `.cache` loses nothing.

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use motioon_model::LockExt;

use crate::decode::{probe, video_frame};
use crate::frames::{frame_in_order, has_alpha};
use crate::{EncoderOptions, MediaKind, VideoEncoder};

/// The proxy's long side in pixels; a video no larger than this needs none.
pub const PROXY_EDGE: u32 = 1280;
/// A keyframe every this many frames: a jump decodes at most this many.
const KEYFRAME_EVERY: u32 = 10;

pub fn needs_proxy(width: u32, height: u32) -> bool {
    width.max(height) > PROXY_EDGE
}

/// Where the proxy of `video` in the project `bundle` is kept. The name carries the file's
/// size and modification time, so a replaced file gets a proxy of its own.
pub fn proxy_path(bundle: &Path, video: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(video).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    video.file_name().hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().hash(&mut h);
    let stem = video.file_stem()?.to_string_lossy();
    Some(
        bundle
            .join(motioon_model::bundle::PROXIES_DIR)
            .join(format!("{stem}-{:016x}.mp4", h.finish())),
    )
}

/// Writes the proxy of `video` to `out` (through a temporary file, so a half-written proxy is
/// never taken for one). `progress` gets 0–1 and returns false to stop.
pub fn make_proxy(video: &Path, out: &Path, mut progress: impl FnMut(f64) -> bool) -> Result<()> {
    let info = probe(video)?;
    if info.kind != MediaKind::Video {
        bail!("{} is not a video", video.display());
    }
    let fps = info.fps.filter(|f| *f > 0.0).unwrap_or(30.0) as f64;
    let duration = info.duration.context("the video has no duration")?;
    let scale = (PROXY_EDGE as f64 / info.width.max(info.height) as f64).min(1.0);
    let max = (
        ((info.width as f64 * scale).round() as u32).max(2),
        ((info.height as f64 * scale).round() as u32).max(2),
    );
    let frames = (duration * fps).floor().max(1.0) as u64;
    let read = |seconds: f64| match frame_in_order(video, seconds, max) {
        Ok(Some(p)) => Ok(p),
        Ok(None) | Err(_) => video_frame(video, seconds, max),
    };
    let first = read(0.0)?;
    // H.264 wants even sides: a pixel row or column may be left out.
    let (w, h) = (first.width & !1, first.height & !1);
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("could not create {}", dir.display()))?;
    }
    let partial = out.with_extension("part.mp4");
    let fps_num = (fps * 1000.0).round() as u32;
    let mut encoder = VideoEncoder::create(
        &partial,
        EncoderOptions {
            width: w,
            height: h,
            fps_num,
            fps_den: 1000,
            // ~0.1 bits a pixel: small, and plenty for a picture that is moving.
            bitrate: Some(((w * h) as f64 * fps * 0.1) as u32),
            audio: false,
            keyframe_every: Some(KEYFRAME_EVERY),
            codec: crate::Codec::H264,
        },
    )?;
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    let mut picture = Some(first);
    for i in 0..frames {
        let p = match picture.take() {
            Some(p) => p,
            None => read(i as f64 / fps)?,
        };
        let row = p.width as usize * 4;
        for y in 0..(h.min(p.height)) as usize {
            for x in 0..(w.min(p.width)) as usize {
                let s = y * row + x * 4;
                let d = (y * w as usize + x) * 4;
                bgra[d..d + 4].copy_from_slice(&[p.rgba[s + 2], p.rgba[s + 1], p.rgba[s], 255]);
            }
        }
        encoder.push_bgra(&bgra)?;
        if !progress((i + 1) as f64 / frames as f64) {
            drop(encoder);
            let _ = std::fs::remove_file(&partial);
            bail!("stopped");
        }
    }
    encoder.finish()?;
    std::fs::rename(&partial, out)
        .with_context(|| format!("could not move the proxy to {}", out.display()))?;
    Ok(())
}

/// Where the proxy of a video stands.
#[derive(Clone, Debug, PartialEq)]
pub enum ProxyState {
    /// Small enough, or with transparency the proxy could not keep.
    NotNeeded,
    Waiting,
    /// Being written: how far, 0–1.
    Making(f64),
    Ready(PathBuf),
    Failed(String),
}

#[derive(Default)]
struct State {
    videos: HashMap<PathBuf, ProxyState>,
    queue: VecDeque<PathBuf>,
    worker: bool,
    /// Counts proxies that became ready: a change means there is one more to use.
    ready: u64,
}

/// Makes the proxies of a project's videos one after another on a thread of its own.
#[derive(Clone)]
pub struct Proxies {
    bundle: PathBuf,
    state: Arc<Mutex<State>>,
}

impl Proxies {
    pub fn new(bundle: impl Into<PathBuf>) -> Self {
        Self {
            bundle: bundle.into(),
            state: Default::default(),
        }
    }

    /// Asks for the proxy of each of these videos (absolute paths); the ones already asked
    /// for are left as they are. A proxy already on disk is ready at once.
    pub fn want(&self, videos: impl IntoIterator<Item = PathBuf>) {
        let mut st = self.state.locked();
        for video in videos {
            if st.videos.contains_key(&video) {
                continue;
            }
            if let Some(path) = proxy_path(&self.bundle, &video).filter(|p| p.is_file()) {
                st.videos.insert(video, ProxyState::Ready(path));
                st.ready += 1;
                continue;
            }
            st.videos.insert(video.clone(), ProxyState::Waiting);
            st.queue.push_back(video);
        }
        if !st.queue.is_empty() && !st.worker {
            let me = self.clone();
            // Marked as running only once it runs: a thread that could not start is tried
            // again on the next request.
            match std::thread::Builder::new()
                .name("motioon-proxies".into())
                .spawn(move || me.work())
            {
                Ok(_) => st.worker = true,
                Err(e) => eprintln!("motioon: the proxy worker could not start: {e}"),
            }
        }
    }

    /// The state of the proxy of `video`, if it was asked for.
    pub fn state(&self, video: &Path) -> Option<ProxyState> {
        self.state.locked().videos.get(video).cloned()
    }

    /// Every video asked for and its proxy's state.
    pub fn states(&self) -> Vec<(PathBuf, ProxyState)> {
        let mut v: Vec<_> = self
            .state
            .locked()
            .videos
            .iter()
            .map(|(k, s)| (k.clone(), s.clone()))
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// The proxies ready to use: (video, proxy).
    pub fn ready(&self) -> Vec<(PathBuf, PathBuf)> {
        self.state
            .locked()
            .videos
            .iter()
            .filter_map(|(v, s)| match s {
                ProxyState::Ready(p) => Some((v.clone(), p.clone())),
                _ => None,
            })
            .collect()
    }

    /// Counts the proxies that became ready so far.
    pub fn ready_count(&self) -> u64 {
        self.state.locked().ready
    }

    /// Whether a proxy is being made or waits for its turn.
    pub fn busy(&self) -> bool {
        self.state.locked().worker
    }

    fn set(&self, video: &Path, state: ProxyState) {
        let mut st = self.state.locked();
        if matches!(state, ProxyState::Ready(_)) {
            st.ready += 1;
        }
        st.videos.insert(video.to_path_buf(), state);
    }

    fn work(self) {
        loop {
            let video = {
                let mut st = self.state.locked();
                match st.queue.pop_front() {
                    Some(v) => v,
                    None => {
                        st.worker = false;
                        return;
                    }
                }
            };
            let needed = probe(&video).map(|i| {
                i.kind == MediaKind::Video && needs_proxy(i.width, i.height) && !has_alpha(&video)
            });
            let state = match needed {
                Ok(false) => ProxyState::NotNeeded,
                Err(e) => ProxyState::Failed(format!("{e:#}")),
                Ok(true) => match proxy_path(&self.bundle, &video) {
                    None => ProxyState::Failed("the video cannot be read".into()),
                    Some(out) => {
                        let mut last = 0.0;
                        let made = make_proxy(&video, &out, |p| {
                            if p - last >= 0.01 {
                                last = p;
                                self.set(&video, ProxyState::Making(p));
                            }
                            true
                        });
                        match made {
                            Ok(()) => ProxyState::Ready(out),
                            Err(e) => ProxyState::Failed(format!("{e:#}")),
                        }
                    }
                },
            };
            self.set(&video, state);
        }
    }
}
