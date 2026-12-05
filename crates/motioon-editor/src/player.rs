//! Audio preview: mixes the composition in the background and plays it on the default output
//! device. During playback the audio device is the clock; the picture follows it.
//!
//! The mix is made in chunks of half a second around where it plays (the chunk playing and
//! a few seconds ahead), not for the whole composition: memory stays the same for an hour
//! as for ten seconds, and after an edit the sound is back as soon as one chunk is mixed.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use motioon_media::{Mixer, SAMPLE_RATE};
use motioon_model::LockExt;
use motioon_model::Project;

/// State shared with the audio thread.
struct Shared {
    /// The mixed chunks there are, by number (48 kHz interleaved stereo, [`CHUNK`] samples).
    mix: Mutex<HashMap<u64, Arc<Vec<f32>>>>,
    /// Composition duration (samples); the loop point.
    length: AtomicU64,
    /// Playback position: source sample × 2^16 (fractional, for resampling).
    pos: AtomicU64,
    playing: AtomicBool,
    /// One-shot preview sound (sound effects browser): plays independently of playback.
    preview: Mutex<Option<Arc<Vec<f32>>>>,
    /// Preview position (source sample × 2^16).
    preview_pos: AtomicU64,
}

const FRAC: f64 = 65536.0;
/// Samples in a chunk of the mix: half a second.
const CHUNK: u64 = SAMPLE_RATE as u64 / 2;
/// Chunks mixed ahead of the one playing.
const AHEAD: u64 = 6;

struct MixRequest {
    project: Project,
    root: PathBuf,
    /// The composition to mix (the one open in the editor; may be a precomp).
    comp: motioon_model::CompId,
}

pub struct Player {
    shared: Arc<Shared>,
    _stream: cpal::Stream,
    requests: Sender<MixRequest>,
}

impl Player {
    /// Opens the default output device. `None` if there is no device (the editor runs silent).
    pub fn new() -> Option<Self> {
        let host = cpal::default_host();
        let device = host.default_output_device()?;
        let config = device.default_output_config().ok()?;
        let channels = config.channels() as usize;
        let ratio = SAMPLE_RATE as f64 / config.sample_rate() as f64;
        let step = (ratio * FRAC).round() as u64;

        let shared = Arc::new(Shared {
            mix: Mutex::new(HashMap::new()),
            length: AtomicU64::new(0),
            pos: AtomicU64::new(0),
            playing: AtomicBool::new(false),
            preview: Mutex::new(None),
            preview_pos: AtomicU64::new(0),
        });
        let s = shared.clone();
        let stream = device
            .build_output_stream::<f32, _, _>(
                config.config(),
                move |out: &mut [f32], _| {
                    out.fill(0.0);
                    mix_preview(&s, out, channels, step);
                    if !s.playing.load(Ordering::Relaxed) {
                        return;
                    }
                    // Do not wait on the lock in the audio thread: skip this buffer if the mix
                    // thread is putting a chunk in (it holds the lock only for that).
                    let Ok(mix) = s.mix.try_lock() else {
                        return;
                    };
                    let len = s.length.load(Ordering::Relaxed);
                    if len == 0 {
                        return;
                    }
                    let mut pos = s.pos.load(Ordering::Relaxed);
                    for frame in out.chunks_mut(channels) {
                        let i = pos >> 16;
                        let k = (pos & 0xFFFF) as f32 / FRAC as f32;
                        // A chunk not mixed yet is silence.
                        let at = |f: u64, c: usize| sample(&mix, f, c);
                        let next = if i + 1 >= len { 0 } else { i + 1 };
                        let l = at(i, 0) + (at(next, 0) - at(i, 0)) * k;
                        let r = at(i, 1) + (at(next, 1) - at(i, 1)) * k;
                        match frame.len() {
                            1 => frame[0] += (l + r) * 0.5,
                            _ => {
                                frame[0] += l;
                                frame[1] += r;
                            }
                        }
                        pos += step;
                        if (pos >> 16) >= len {
                            pos -= len << 16;
                        }
                    }
                    s.pos.store(pos, Ordering::Relaxed);
                },
                |e| eprintln!("motioon: audio output error: {e}"),
                None,
            )
            .map_err(|e| eprintln!("motioon: couldn't open audio output: {e}"))
            .ok()?;
        stream.play().ok()?;

        let (requests, rx) = channel();
        let s = shared.clone();
        std::thread::Builder::new()
            .name("motioon-mix".into())
            .spawn(move || mix_thread(rx, s))
            .ok()?;

        Some(Self {
            shared,
            _stream: stream,
            requests,
        })
    }

    /// While playing: the peak of each channel over the last 50 ms played (0..1), for the
    /// level meter.
    pub fn levels(&self) -> Option<[f32; 2]> {
        if !self.shared.playing.load(Ordering::Relaxed) {
            return None;
        }
        let mix = self.shared.mix.try_lock().ok()?;
        let end = self.shared.pos.load(Ordering::Relaxed) >> 16;
        let start = end.saturating_sub(SAMPLE_RATE as u64 / 20);
        let mut peak = [0.0f32; 2];
        for f in start..end {
            peak[0] = peak[0].max(sample(&mix, f, 0).abs());
            peak[1] = peak[1].max(sample(&mix, f, 1).abs());
        }
        Some(peak)
    }

    /// The project changed: rebuild the mix in the background.
    pub fn update(&self, project: &Project, root: PathBuf, comp: motioon_model::CompId) {
        let _ = self.requests.send(MixRequest {
            project: project.clone(),
            root,
            comp,
        });
    }

    pub fn set_playing(&self, playing: bool) {
        self.shared.playing.store(playing, Ordering::Relaxed);
    }

    pub fn seek(&self, seconds: f64) {
        let frames = (seconds.max(0.0) * SAMPLE_RATE as f64 * FRAC) as u64;
        self.shared.pos.store(frames, Ordering::Relaxed);
    }

    /// Playback position (seconds).
    pub fn time(&self) -> f64 {
        (self.shared.pos.load(Ordering::Relaxed) as f64 / FRAC) / SAMPLE_RATE as f64
    }

    /// Plays a short sound (48 kHz interleaved stereo) from the start; cuts off the previous preview.
    pub fn preview(&self, pcm: Arc<Vec<f32>>) {
        *self.shared.preview.locked() = Some(pcm);
        self.shared.preview_pos.store(0, Ordering::Relaxed);
    }

    /// Is the mix length known (can it be used as the clock)?
    pub fn ready(&self) -> bool {
        self.shared.length.load(Ordering::Relaxed) > 0
    }
}

/// Adds the preview sound to the output; releases it when done.
fn mix_preview(s: &Shared, out: &mut [f32], channels: usize, step: u64) {
    let Ok(mut slot) = s.preview.try_lock() else {
        return;
    };
    let Some(pcm) = slot.as_ref() else {
        return;
    };
    let frames = (pcm.len() / 2) as u64;
    let mut pos = s.preview_pos.load(Ordering::Relaxed);
    for frame in out.chunks_mut(channels) {
        let i = pos >> 16;
        if i >= frames {
            *slot = None;
            return;
        }
        let (l, r) = (pcm[(i * 2) as usize], pcm[(i * 2 + 1) as usize]);
        match frame.len() {
            1 => frame[0] += (l + r) * 0.5,
            _ => {
                frame[0] += l;
                frame[1] += r;
            }
        }
        pos += step;
    }
    s.preview_pos.store(pos, Ordering::Relaxed);
}

/// Sample `f` of channel `c` of the mix, from the chunks there are (0 where there is none).
fn sample(mix: &HashMap<u64, Arc<Vec<f32>>>, f: u64, c: usize) -> f32 {
    mix.get(&(f / CHUNK))
        .and_then(|chunk| chunk.get(((f % CHUNK) * 2) as usize + c))
        .copied()
        .unwrap_or(0.0)
}

/// The chunks wanted while the playhead is in chunk `at` of `count`: that one and [`AHEAD`]
/// after it, around the loop point.
fn wanted(at: u64, count: u64) -> Vec<u64> {
    (0..=AHEAD.min(count.saturating_sub(1)))
        .map(|i| (at + i) % count.max(1))
        .collect()
}

fn mix_thread(rx: Receiver<MixRequest>, shared: Arc<Shared>) {
    let mut mixer: Option<(PathBuf, Mixer)> = None;
    let mut current: Option<MixRequest> = None;
    // A request taken while chunks were being mixed.
    let mut taken: Option<MixRequest> = None;
    loop {
        // A new request (an edit) starts the chunks again; without one, the chunks follow
        // the playhead.
        let wait = if current.is_some() {
            Duration::from_millis(15)
        } else {
            Duration::from_secs(3600)
        };
        let next = match taken.take() {
            Some(req) => Ok(req),
            None => rx.recv_timeout(wait),
        };
        match next {
            Ok(mut req) => {
                while let Ok(newer) = rx.try_recv() {
                    req = newer;
                }
                if mixer.as_ref().is_none_or(|(root, _)| *root != req.root) {
                    mixer = Some((req.root.clone(), Mixer::new(&req.root)));
                }
                let length = req
                    .project
                    .composition(&req.comp)
                    .or_else(|| req.project.main_composition())
                    .map_or(0, |c| motioon_media::to_frames(c.duration).max(0) as u64);
                shared.mix.locked().clear();
                shared.length.store(length, Ordering::Relaxed);
                current = Some(req);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
        let (Some(req), Some((_, m))) = (current.as_ref(), mixer.as_mut()) else {
            continue;
        };
        let Some(comp) = req
            .project
            .composition(&req.comp)
            .or_else(|| req.project.main_composition())
        else {
            continue;
        };
        let length = shared.length.load(Ordering::Relaxed);
        if length == 0 || !req.project.has_sound(comp) {
            continue;
        }
        let count = length.div_ceil(CHUNK);
        let at = ((shared.pos.load(Ordering::Relaxed) >> 16) / CHUNK).min(count - 1);
        let want = wanted(at, count);
        shared.mix.locked().retain(|i, _| want.contains(i));
        for i in want {
            if shared.mix.locked().contains_key(&i) {
                continue;
            }
            let frames = CHUNK.min(length - i * CHUNK) as usize;
            let chunk = m.mix(&req.project, comp, (i * CHUNK) as i64, frames);
            shared.mix.locked().insert(i, Arc::new(chunk));
            // An edit or a jump (a seek, the loop) since: the chunks wanted now first.
            if let Ok(req) = rx.try_recv() {
                taken = Some(req);
                break;
            }
            if ((shared.pos.load(Ordering::Relaxed) >> 16) / CHUNK).min(count - 1) != at {
                break;
            }
        }
    }
}

/// Timeline waveforms: [`WAVE_RATE`] peak values per second per source.
/// Files are decoded in the background; returns `None` until ready.
#[derive(Default, Clone)]
pub struct Waveforms {
    cache: Arc<Mutex<std::collections::HashMap<PathBuf, Option<Peaks>>>>,
}

type Peaks = Arc<Vec<f32>>;

pub const WAVE_RATE: f64 = 100.0;

impl Waveforms {
    pub fn get(&self, path: PathBuf) -> Option<Arc<Vec<f32>>> {
        let mut cache = self.cache.locked();
        if let Some(entry) = cache.get(&path) {
            return entry.clone();
        }
        cache.insert(path.clone(), None);
        let me = self.clone();
        std::thread::spawn(move || {
            let peaks = motioon_media::decode_audio(&path).ok().map(|pcm| {
                let buckets = (pcm.duration() * WAVE_RATE).ceil().max(1.0) as usize;
                let to = (buckets as f64 / WAVE_RATE * SAMPLE_RATE as f64) as i64;
                Arc::new(motioon_media::peaks(&pcm, 0, to, buckets))
            });
            me.cache.locked().insert(path, peaks);
        });
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chunks_wanted_follow_the_playhead_around_the_loop() {
        assert_eq!(wanted(0, 100), vec![0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(wanted(98, 100), vec![98, 99, 0, 1, 2, 3, 4]);
        // A composition shorter than the window: each chunk once.
        assert_eq!(wanted(1, 3), vec![1, 2, 0]);
    }

    #[test]
    fn a_sample_is_read_from_its_chunk_and_is_silence_where_none_is_mixed() {
        let mut mix = HashMap::new();
        let mut chunk = vec![0.0f32; CHUNK as usize * 2];
        chunk[2] = 0.5;
        chunk[3] = -0.25;
        mix.insert(1, Arc::new(chunk));
        assert_eq!(sample(&mix, CHUNK + 1, 0), 0.5);
        assert_eq!(sample(&mix, CHUNK + 1, 1), -0.25);
        assert_eq!(sample(&mix, 5, 0), 0.0);
        assert_eq!(sample(&mix, 2 * CHUNK + 1, 0), 0.0);
    }
}
