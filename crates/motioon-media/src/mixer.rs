//! Audio mixer: places the audio layers and videos with audio of a composition
//! on the timeline and sums them with their volumes.
//!
//! Output format: 48 kHz, interleaved stereo float. Export, the editor preview and
//! waveforms use the same mixer.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use motioon_model::{Composition, LayerKind, Project, Property, Time, time::FLICKS_PER_SECOND};

use crate::audio::{CHANNELS, Pcm, SAMPLE_RATE, decode_audio};

const FLICKS_PER_FRAME: i64 = FLICKS_PER_SECOND / SAMPLE_RATE as i64;
/// Volume is sampled every this many samples and applied with linear interpolation in between.
const BLOCK: i64 = 256;
/// Grains of the pitch-keeping stretch: about 43 ms, half overlapping.
const GRAIN: i64 = 2048;
const GRAIN_HOP: i64 = GRAIN / 2;
/// How long an equalizer runs before a chunk to settle (about 40 ms).
const EQ_PREROLL: i64 = 2048;

/// Converts time to a number of samples (frames).
pub fn to_frames(t: Time) -> i64 {
    t.0.div_euclid(FLICKS_PER_FRAME)
}

fn to_time(frames: i64) -> Time {
    Time(frames * FLICKS_PER_FRAME)
}

/// Mixer that caches decoded audio sources.
pub struct Mixer {
    root: PathBuf,
    cache: HashMap<PathBuf, Option<Arc<Pcm>>>,
    /// Where the grains of each pitch-keeping stretch start (by `Source::key`), found once
    /// in order and kept, so the same sound is the same in every chunk mixed.
    stretch: HashMap<u64, Vec<f64>>,
    /// Each source's effects where the last chunk mixed left them (by `Source::chain_key`),
    /// and the output sample they are at: the next chunk goes on from there, as playing
    /// through would. A chunk that does not follow runs them from before itself instead.
    chains: HashMap<u64, (i64, Chain)>,
}

/// A source's equalizer, compressor and reverb, with what they hold of the sound before.
struct Chain {
    eq: Option<crate::loudness::Equalizer>,
    compressor: Option<crate::sound_fx::Compressor>,
    reverb: Option<crate::sound_fx::Reverb>,
}

impl Chain {
    fn is_empty(&self) -> bool {
        self.eq.is_none() && self.compressor.is_none() && self.reverb.is_none()
    }
}

struct Source<'a> {
    pcm: Arc<Pcm>,
    trim: i64,
    looping: bool,
    /// Layer time → source time when it does not play at 1× (the pitch follows the speed).
    speed: Option<motioon_model::SpeedMap>,
    /// Layer time per output time: other than 1 inside a precomp that is sped up or slowed.
    rate: f64,
    /// At another speed, the pitch is kept (grains) instead of following the speed.
    keep_pitch: bool,
    /// How much higher each grain is read than recorded (2^(semitones / 12); 1 as recorded):
    /// a pitch shift with the speed kept.
    pitch: f64,
    /// Bass, middle and treble.
    eq: Option<motioon_model::Eq>,
    compressor: Option<motioon_model::Compressor>,
    reverb: Option<motioon_model::Reverb>,
    /// Where its reverb has rung out (output samples): past `to`, its tail.
    tail_to: i64,
    /// What makes its stretch what it is (source, in-point, place, speed): the key of its
    /// grain starts in the mixer.
    key: u64,
    volume: &'a Property<f64>,
    /// Fade in and fade out, in samples, and the easing of each (`None`: no fades).
    fade: (i64, i64),
    fade_ease: Option<(motioon_model::Easing, motioon_model::Easing)>,
    /// The output sample where the sound ends: the layer's end, or the end of the source
    /// if it does not loop and runs out first. The fade out is measured back from here.
    end: i64,
    /// The output sample where the layer starts (zero of layer-local time).
    origin: i64,
    /// The range where it is active (output samples).
    from: i64,
    to: i64,
}

impl Source<'_> {
    /// What makes its effects' state what it is: the sound going in and the effects.
    fn chain_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.key.hash(&mut h);
        (
            self.from,
            self.to,
            self.trim,
            self.fade,
            self.end,
            self.origin,
        )
            .hash(&mut h);
        format!(
            "{:?}{:?}{:?}{:?}",
            self.eq, self.compressor, self.reverb, self.volume
        )
        .hash(&mut h);
        h.finish()
    }

    /// How far before a chunk its effects are run so they have settled.
    fn preroll(&self) -> i64 {
        let secs = |s: f64| (s * SAMPLE_RATE as f64) as i64;
        let eq = if self.eq.is_some() { EQ_PREROLL } else { 0 };
        let compressor = self.compressor.map_or(0, |c| {
            secs((motioon_model::Compressor::RELEASE.clamp(c.release) * 5.0 / 1000.0).min(2.0))
        });
        let reverb = self.reverb.map_or(0, |r| secs(r.tail()));
        eq.max(compressor).max(reverb)
    }
}

impl Mixer {
    /// `root`: project package that asset paths are relative to.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            cache: HashMap::new(),
            stretch: HashMap::new(),
            chains: HashMap::new(),
        }
    }

    /// Source audio (cached). `None` if it cannot be read (tried once).
    pub fn source(
        &mut self,
        project: &Project,
        asset: &motioon_model::AssetId,
    ) -> Option<Arc<Pcm>> {
        let a = project.asset(asset)?;
        if !a.has_sound() {
            return None;
        }
        let path = self.root.join(&a.path);
        self.cache
            .entry(path.clone())
            .or_insert_with(|| match decode_audio(&path) {
                Ok(p) => Some(Arc::new(p)),
                Err(e) => {
                    eprintln!("motioon: could not read audio: {e:#}");
                    None
                }
            })
            .clone()
    }

    /// Mixes the range `[start, start + frames)` (in samples from the start of the composition).
    pub fn mix(
        &mut self,
        project: &Project,
        comp: &Composition,
        start: i64,
        frames: usize,
    ) -> Vec<f32> {
        let mut out = vec![0.0f32; frames * CHANNELS as usize];
        let mut sources = Vec::new();
        self.collect(
            project,
            comp,
            (0, 1.0),
            (i64::MIN, i64::MAX),
            0,
            &mut sources,
        );
        let end = start + frames as i64;
        // The effects kept for a chunk after this one: the ones of sources still playing.
        let mut kept: HashMap<u64, (i64, Chain)> = HashMap::new();
        for s in &sources {
            let from = s.from.max(start);
            // The sound's own end; its reverb rings on to `tail_to`.
            let to = s.to.min(end);
            let ring_to = s.tail_to.min(end);
            if from >= ring_to {
                continue;
            }
            let src_len = s.pcm.frames() as i64;
            // Where in the source the output sample `f` reads, as a position between two
            // samples (at a speed other than 1× it falls between them).
            let position = |f: i64| -> f64 {
                match &s.speed {
                    None if s.rate == 1.0 => (s.trim + (f - s.origin)) as f64,
                    speed => {
                        let secs = (f - s.origin) as f64 * s.rate / SAMPLE_RATE as f64;
                        s.trim as f64
                            + speed.as_ref().map_or(secs, |m| m.source(secs)) * SAMPLE_RATE as f64
                    }
                }
            };
            // One stereo sample read linearly at a position (silence outside the source).
            let read = |at: f64| -> Option<[f32; 2]> {
                let mut src = at.floor() as i64;
                let frac = (at - at.floor()) as f32;
                if s.looping && src_len > 0 {
                    src = src.rem_euclid(src_len);
                }
                if src < 0 || src >= src_len {
                    return None;
                }
                let next = if s.looping {
                    (src + 1) % src_len
                } else {
                    (src + 1).min(src_len - 1)
                };
                let (i, j) = (
                    (src * CHANNELS as i64) as usize,
                    (next * CHANNELS as i64) as usize,
                );
                let mix = |c: usize| {
                    s.pcm.samples[i + c] + (s.pcm.samples[j + c] - s.pcm.samples[i + c]) * frac
                };
                Some([mix(0), mix(1)])
            };
            let normal = s.speed.is_none() && s.rate == 1.0;
            // Grains: to keep the pitch at another speed, or to shift it at any speed.
            let grains = (s.keep_pitch && !normal) || s.pitch != 1.0;
            // A pitch-keeping stretch: the grain starts this chunk needs, each where it best
            // continues the one before it (WSOLA), found in order from the first.
            let starts: &[f64] = if grains {
                let last = ((to - s.origin).max(0) / GRAIN_HOP) as usize + 1;
                let starts = self.stretch.entry(s.key).or_default();
                while starts.len() <= last {
                    let k = starts.len() as i64;
                    let nominal = position(s.origin + k * GRAIN_HOP);
                    let start = match starts.last() {
                        None => nominal,
                        Some(before) => {
                            // Where the grain before, read at its pitch, goes on.
                            let goes_on = before + GRAIN_HOP as f64 * s.pitch;
                            nominal + best_shift(&read, goes_on, nominal) as f64
                        }
                    };
                    starts.push(start);
                }
                starts
            } else {
                &[]
            };
            // The source's sound at output sample `f`, before its volume.
            let raw = |f: i64| -> Option<[f32; 2]> {
                if grains {
                    // The pitch kept: short grains, each read at 1× (or at its shift) from where the speed
                    // has got to when it starts, overlapped by half and faded (Hann
                    // windows, which add up to one). Each grain starts a little earlier or
                    // later (WSOLA) where it best continues the grain before it, so the two
                    // overlap in phase instead of cancelling.
                    let rel = (f - s.origin).max(0);
                    let mut sum = [0.0f32; 2];
                    let mut any = false;
                    for k in [rel / GRAIN_HOP - 1, rel / GRAIN_HOP] {
                        if k < 0 {
                            continue;
                        }
                        let g = k * GRAIN_HOP;
                        let within = rel - g;
                        if within >= GRAIN {
                            continue;
                        }
                        let Some(&start) = starts.get(k as usize) else {
                            continue;
                        };
                        let w = (std::f64::consts::PI * within as f64 / GRAIN as f64)
                            .sin()
                            .powi(2) as f32;
                        if let Some(x) = read(start + within as f64 * s.pitch) {
                            sum[0] += x[0] * w;
                            sum[1] += x[1] * w;
                            any = true;
                        }
                    }
                    any.then_some(sum)
                } else {
                    read(position(f))
                }
            };
            // Its effects: where the chunk before left them, or else run from a little before
            // this chunk so they have settled (a reverb's whole tail) as they would have
            // playing through.
            let chain_key = s.chain_key();
            let fresh = || Chain {
                eq: s
                    .eq
                    .map(|e| crate::loudness::Equalizer::new(e, SAMPLE_RATE as f64)),
                compressor: s
                    .compressor
                    .map(|c| crate::sound_fx::Compressor::new(c, SAMPLE_RATE as f64)),
                reverb: s
                    .reverb
                    .map(|r| crate::sound_fx::Reverb::new(r, SAMPLE_RATE as f64)),
            };
            let (mut chain, warm_from) = match self.chains.remove(&chain_key) {
                Some((at, chain)) if at == from => (chain, from),
                _ => {
                    let chain = fresh();
                    let preroll = s.preroll();
                    (
                        chain,
                        if preroll > 0 {
                            (from - preroll).max(s.from)
                        } else {
                            from
                        },
                    )
                }
            };
            let effects = !chain.is_empty();
            let mut block = warm_from;
            while block < ring_to {
                let block_end = (block + BLOCK).min(ring_to);
                let local = |f: i64| to_time(((f - s.origin) as f64 * s.rate) as i64);
                let v0 = s.volume.sample(local(block)).max(0.0) as f32;
                let v1 = s.volume.sample(local(block_end)).max(0.0) as f32;
                let span = (block_end - block) as f32;
                for f in block..block_end {
                    // The sound itself, silence once it has ended (the reverb rings on).
                    let input = if f < to { raw(f) } else { None };
                    let mut sample = match (input, effects) {
                        (Some(x), _) => x,
                        (None, true) => [0.0; 2],
                        (None, false) => continue,
                    };
                    if let Some(eq) = chain.eq.as_mut() {
                        sample = eq.run(sample);
                    }
                    if let Some(c) = chain.compressor.as_mut() {
                        sample = c.run(sample);
                    }
                    let k = (f - block) as f32 / span;
                    let mut v = v0 + (v1 - v0) * k;
                    if let Some((ease_in, ease_out)) = s.fade_ease.filter(|_| s.fade != (0, 0)) {
                        v *= motioon_model::fade_gain(
                            (f - s.origin) as f64,
                            (s.end - s.origin) as f64,
                            s.fade.0 as f64,
                            s.fade.1 as f64,
                            &ease_in,
                            &ease_out,
                        ) as f32;
                    }
                    sample = [sample[0] * v, sample[1] * v];
                    if let Some(r) = chain.reverb.as_mut() {
                        sample = r.run(sample);
                    }
                    if f < from {
                        continue;
                    }
                    let o = ((f - start) * CHANNELS as i64) as usize;
                    out[o] += sample[0];
                    out[o + 1] += sample[1];
                }
                block = block_end;
            }
            // Kept for the next chunk if it goes on from here.
            if effects && ring_to == end {
                kept.insert(chain_key, (end, chain));
            }
        }
        self.chains = kept;
        // Above -1 dBFS the limiter bends the sound under full scale instead of clipping it.
        for s in &mut out {
            *s = crate::loudness::soft_limit(*s);
        }
        out
    }

    pub fn mix_all(&mut self, project: &Project, comp: &Composition) -> Vec<f32> {
        let frames = to_frames(comp.duration).max(0) as usize;
        self.mix(project, comp, 0, frames)
    }

    fn collect<'a>(
        &mut self,
        project: &'a Project,
        comp: &'a Composition,
        // Where the composition starts (output samples) and its time per output time.
        (offset, rate): (i64, f64),
        window: (i64, i64),
        depth: usize,
        out: &mut Vec<Source<'a>>,
    ) {
        if depth > motioon_model::MAX_PRECOMP_DEPTH || rate <= 0.0 {
            return;
        }
        // Composition time → output samples (inside a precomp at another speed, stretched).
        let span = |t: Time| (to_frames(t) as f64 / rate).round() as i64;
        let comp_end = offset + span(comp.duration);
        // Background video loops for the whole composition, including packaged scenes.
        if (depth == 0 || comp.draw_nested_background)
            && let Some(m) = &comp.background.media
            && m.is_heard(project)
            && let Some(pcm) = self.source(project, &m.asset)
        {
            let (from, to) = (offset.max(window.0), comp_end.min(window.1));
            if from < to {
                out.push(Source {
                    pcm,
                    trim: to_frames(m.trim_in),
                    looping: true,
                    speed: None,
                    rate: 1.0,
                    keep_pitch: false,
                    pitch: 1.0,
                    eq: None,
                    compressor: None,
                    reverb: None,
                    tail_to: to,
                    key: 0,
                    volume: &m.volume,
                    fade: (0, 0),
                    fade_ease: None,
                    end: i64::MAX,
                    origin: offset,
                    from,
                    to,
                });
            }
        }
        for layer in comp.layers.iter().filter(|l| !l.hidden) {
            let origin = offset + span(layer.start);
            // In samples, from the start and the duration each rounded on its own: the layer's
            // end (`Layer::end`) rounded once could move it by a sample.
            let end = layer
                .duration
                .map_or(comp_end, |d| origin + span(d))
                .min(comp_end);
            let (from, to) = (origin.max(window.0), end.min(window.1));
            if from >= to {
                continue;
            }
            if let LayerKind::Precomp(p) = &layer.kind {
                let Some(child) = project.composition(&p.comp) else {
                    continue;
                };
                let inner = rate * p.rate();
                if inner <= 0.0 {
                    continue;
                }
                // A looping precomp: its composition again after every length of it.
                let length = (to_frames(child.duration) as f64 / inner).round() as i64;
                let mut start = origin - (to_frames(p.in_point) as f64 / inner).round() as i64;
                loop {
                    let piece = (
                        from.max(start),
                        if p.looping {
                            to.min(start + length)
                        } else {
                            to
                        },
                    );
                    if piece.0 < piece.1 {
                        self.collect(project, child, (start, inner), piece, depth + 1, out);
                    }
                    start += length;
                    if !p.looping || length <= 0 || start >= to {
                        break;
                    }
                }
                continue;
            }
            let Some(clip) = layer.clip() else {
                continue;
            };
            if let Some(pcm) = self.source(project, clip.asset) {
                // Where the sound itself stops (not where a precomp cuts it off).
                let layer_end = layer.duration.map_or(i64::MAX, |d| origin + span(d));
                let length = (end - origin).max(0) as f64 * rate / SAMPLE_RATE as f64;
                let map = clip.speed_map(length);
                let left = (pcm.frames() as i64 - to_frames(clip.trim_in)).max(0);
                let source_end = if clip.looping {
                    i64::MAX
                } else {
                    match map.local(left as f64 / SAMPLE_RATE as f64) {
                        Some(t) => origin + (t * SAMPLE_RATE as f64 / rate) as i64,
                        None => i64::MAX,
                    }
                };
                let sound_end = layer_end.min(source_end).min(comp_end);
                let reverb = clip.reverb.filter(|r| r.mix > 0.0);
                out.push(Source {
                    pcm,
                    trim: to_frames(clip.trim_in),
                    looping: clip.looping,
                    speed: (!map.is_normal()).then_some(map),
                    rate,
                    keep_pitch: clip.keep_pitch,
                    pitch: 2f64.powf(clip.pitch / 12.0),
                    eq: clip
                        .eq
                        .filter(|e| (e.low, e.mid, e.high) != (0.0, 0.0, 0.0)),
                    compressor: clip.compressor,
                    reverb,
                    // The tail rings on after the sound, to the end of the composition.
                    tail_to: match reverb {
                        Some(r) => (to.min(sound_end) + (r.tail() * SAMPLE_RATE as f64) as i64)
                            .min(comp_end)
                            .min(window.1)
                            .max(to),
                        None => to,
                    },
                    key: {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        (
                            clip.asset.0.as_str(),
                            to_frames(clip.trim_in),
                            origin,
                            rate.to_bits(),
                            clip.looping,
                            clip.pitch.to_bits(),
                        )
                            .hash(&mut h);
                        format!("{:?}", clip.speed).hash(&mut h);
                        h.finish()
                    },
                    volume: clip.volume,
                    fade: (span(clip.fade_in), span(clip.fade_out)),
                    fade_ease: Some((clip.fade_in_ease, clip.fade_out_ease)),
                    end: sound_end,
                    origin,
                    from,
                    to,
                });
            }
        }
    }
}

/// How many samples to move a grain that would start at `nominal` so it best continues a
/// sound that goes on at `goes_on`: the shift within ±`SEEK` whose start looks most like it
/// (cross-correlation over the overlap of the mono sound, every 2nd sample; shifts tried 4
/// samples apart, then refined around the best).
fn best_shift(read: &impl Fn(f64) -> Option<[f32; 2]>, goes_on: f64, nominal: f64) -> i64 {
    const SEEK: i64 = 320;
    const SPAN: i64 = GRAIN_HOP;
    let mono = |at: f64| read(at).map_or(0.0, |x| (x[0] + x[1]) * 0.5);
    let target: Vec<f32> = (0..SPAN)
        .step_by(2)
        .map(|i| mono(goes_on + i as f64))
        .collect();
    let score = |shift: i64| -> f32 {
        let (mut dot, mut energy) = (0.0f32, 1e-9f32);
        for (j, t) in target.iter().enumerate() {
            let v = mono(nominal + shift as f64 + (j * 2) as f64);
            dot += v * t;
            energy += v * v;
        }
        dot / energy.sqrt()
    };
    let mut best = (0, score(0));
    for shift in (-SEEK..=SEEK).step_by(4) {
        let sc = score(shift);
        if sc > best.1 {
            best = (shift, sc);
        }
    }
    for shift in best.0 - 3..=best.0 + 3 {
        let sc = score(shift);
        if sc > best.1 {
            best = (shift, sc);
        }
    }
    best.0
}

/// Peak values for a waveform: splits the source range `[from, to)` into `buckets` chunks
/// and returns the absolute peak (0..1) of each chunk.
pub fn peaks(pcm: &Pcm, from: i64, to: i64, buckets: usize) -> Vec<f32> {
    let len = pcm.frames() as i64;
    let span = (to - from).max(1);
    (0..buckets)
        .map(|b| {
            let a = from + span * b as i64 / buckets as i64;
            let z = (from + span * (b as i64 + 1) / buckets as i64).max(a + 1);
            let mut peak = 0.0f32;
            let step = ((z - a) / 64).max(1);
            let mut f = a;
            while f < z {
                if (0..len).contains(&f) {
                    let i = (f * CHANNELS as i64) as usize;
                    peak = peak.max(pcm.samples[i].abs()).max(pcm.samples[i + 1].abs());
                }
                f += step;
            }
            peak.min(1.0)
        })
        .collect()
}
