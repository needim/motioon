//! Rhythm analysis: onset curve, tempo and beat times.
//!
//! Method: positive change of short-window log energy in three frequency bands (bass, mid,
//! treble) → onset curve. Tempo from the curve's autocorrelation (60–200 BPM, slightly
//! favoring around 120 BPM); beats via dynamic programming (Ellis 2007): the sequence that
//! both lands on strong onsets and fits the tempo is chosen.

use crate::audio::{CHANNELS, Pcm, SAMPLE_RATE};

/// Curve resolution: 512 samples ≈ 10.7 ms.
const HOP: usize = 512;
const WINDOW: usize = 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct BeatAnalysis {
    /// Beats per minute.
    pub tempo: f64,
    /// Beat times (seconds, from the start of the source).
    pub beats: Vec<f64>,
    /// Distinct onsets (percussive sounds, note entries; seconds).
    pub onsets: Vec<f64>,
    /// Relative strength of each beat (0..1): for picking accents.
    pub strengths: Vec<f64>,
}

impl BeatAnalysis {
    /// Is there a distinct, regular rhythm? (Median of the beat strengths; stays low for speech
    /// or arrhythmic audio.)
    pub fn is_rhythmic(&self) -> bool {
        if self.strengths.len() < 4 {
            return false;
        }
        let mut s = self.strengths.clone();
        s.sort_by(f64::total_cmp);
        s[s.len() / 2] >= 0.3
    }
}

/// Simple second-order filter (RBJ).
#[derive(Clone, Copy)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn lowpass(freq: f32, q: f32) -> Self {
        let w = 2.0 * std::f32::consts::PI * freq / SAMPLE_RATE as f32;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b: [(1.0 - c) / 2.0 / a0, (1.0 - c) / a0, (1.0 - c) / 2.0 / a0],
            a: [-2.0 * c / a0, (1.0 - alpha) / a0],
            z: [0.0; 2],
        }
    }

    fn highpass(freq: f32, q: f32) -> Self {
        let w = 2.0 * std::f32::consts::PI * freq / SAMPLE_RATE as f32;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b: [(1.0 + c) / 2.0 / a0, -(1.0 + c) / a0, (1.0 + c) / 2.0 / a0],
            a: [-2.0 * c / a0, (1.0 - alpha) / a0],
            z: [0.0; 2],
        }
    }

    fn process(&mut self, x: f32) -> f32 {
        // Direct form II (transposed).
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// Onset curve: one value every `HOP` samples.
fn onset_envelope(mono: &[f32]) -> Vec<f32> {
    let q = std::f32::consts::FRAC_1_SQRT_2;
    let mut low = Biquad::lowpass(150.0, q);
    let (mut mid_hp, mut mid_lp) = (Biquad::highpass(150.0, q), Biquad::lowpass(2500.0, q));
    let mut high = Biquad::highpass(2500.0, q);
    let bands: Vec<[f32; 3]> = mono
        .iter()
        .map(|&x| {
            [
                low.process(x),
                mid_lp.process(mid_hp.process(x)),
                high.process(x),
            ]
        })
        .collect();

    let frames = bands.len().saturating_sub(WINDOW) / HOP + 1;
    let mut prev = [0.0f32; 3];
    let mut env = Vec::with_capacity(frames);
    for f in 0..frames {
        let start = f * HOP;
        let end = (start + WINDOW).min(bands.len());
        let mut energy = [0.0f32; 3];
        for s in &bands[start..end] {
            for b in 0..3 {
                energy[b] += s[b] * s[b];
            }
        }
        let mut flux = 0.0;
        // The bass band is decisive for beats: weighted a bit more.
        let weight = [1.5f32, 1.0, 0.8];
        for b in 0..3 {
            let e = (1.0 + 1000.0 * energy[b] / WINDOW as f32).ln();
            if f > 0 {
                flux += weight[b] * (e - prev[b]).max(0.0);
            }
            prev[b] = e;
        }
        env.push(flux);
    }
    // Subtract the local mean (suppress slowly varying noise), normalize.
    let half = 8;
    let mut out: Vec<f32> = (0..env.len())
        .map(|i| {
            let a = i.saturating_sub(half);
            let b = (i + half + 1).min(env.len());
            let mean = env[a..b].iter().sum::<f32>() / (b - a) as f32;
            (env[i] - mean).max(0.0)
        })
        .collect();
    let max = out.iter().cloned().fold(0.0f32, f32::max);
    if max > 0.0 {
        for v in &mut out {
            *v /= max;
        }
    }
    out
}

fn frame_rate() -> f64 {
    SAMPLE_RATE as f64 / HOP as f64
}

/// Tempo (BPM): the strongest period of the autocorrelation; around 120 BPM is favored with
/// a log-normal weight (reduces half/double tempo confusion).
fn estimate_tempo(env: &[f32]) -> f64 {
    let fr = frame_rate();
    let min_lag = (fr * 60.0 / 200.0).floor() as usize;
    let max_lag = ((fr * 60.0 / 60.0).ceil() as usize).min(env.len().saturating_sub(1));
    if max_lag <= min_lag {
        return 120.0;
    }
    let mut best = (0.0f64, 120.0f64);
    for lag in min_lag..=max_lag {
        let mut sum = 0.0f64;
        for i in lag..env.len() {
            sum += env[i] as f64 * env[i - lag] as f64;
        }
        // Also count the double period: the true tempo is usually strong at both.
        if 2 * lag < env.len() {
            let mut s2 = 0.0f64;
            for i in 2 * lag..env.len() {
                s2 += env[i] as f64 * env[i - 2 * lag] as f64;
            }
            sum += 0.5 * s2;
        }
        let bpm = 60.0 * fr / lag as f64;
        let prior = (-0.5 * ((bpm / 120.0).log2() / 0.9).powi(2)).exp();
        let score = sum / (env.len() - lag) as f64 * prior;
        if score > best.0 {
            best = (score, bpm);
        }
    }
    // Instead of parabolic refinement, round the BPM to 0.5 (so it stays readable).
    (best.1 * 2.0).round() / 2.0
}

/// Beat sequence via dynamic programming.
fn track_beats(env: &[f32], tempo: f64) -> Vec<usize> {
    if env.is_empty() {
        return Vec::new();
    }
    let period = frame_rate() * 60.0 / tempo;
    let tightness = 100.0;
    let n = env.len();
    let mut score = vec![0.0f64; n];
    let mut back = vec![usize::MAX; n];
    for i in 0..n {
        let lo = (i as f64 - 2.0 * period).floor().max(0.0) as usize;
        let hi = (i as f64 - period / 2.0).floor();
        let mut best = (0.0f64, usize::MAX);
        if hi >= 0.0 {
            let top = (hi as usize).min(i.saturating_sub(1));
            for (j, &prev) in score.iter().enumerate().take(top + 1).skip(lo) {
                let gap = (i - j) as f64;
                let penalty = -tightness * (gap / period).ln().powi(2);
                let s = prev + penalty;
                if best.1 == usize::MAX || s > best.0 {
                    best = (s, j);
                }
            }
        }
        score[i] = env[i] as f64 + if best.1 == usize::MAX { 0.0 } else { best.0 };
        back[i] = best.1;
    }
    // Walk back from the best point within the last period.
    let tail = (n as f64 - period).max(0.0) as usize;
    let mut i = (tail..n)
        .max_by(|&a, &b| score[a].total_cmp(&score[b]))
        .unwrap_or(n - 1);
    let mut beats = vec![i];
    while back[i] != usize::MAX {
        i = back[i];
        beats.push(i);
    }
    beats.reverse();
    beats
}

/// Distinct onsets: local peaks of the curve (above the threshold, at least 50 ms apart).
fn pick_onsets(env: &[f32]) -> Vec<usize> {
    let min_gap = (0.05 * frame_rate()).ceil() as usize;
    let mut out: Vec<usize> = Vec::new();
    for i in 1..env.len().saturating_sub(1) {
        if env[i] >= 0.2 && env[i] >= env[i - 1] && env[i] > env[i + 1] {
            if let Some(&last) = out.last()
                && i - last < min_gap
            {
                if env[i] > env[last] {
                    *out.last_mut().unwrap() = i;
                }
                continue;
            }
            out.push(i);
        }
    }
    out
}

pub fn analyze_beats(pcm: &Pcm) -> BeatAnalysis {
    let mono: Vec<f32> = pcm
        .samples
        .as_chunks::<{ CHANNELS as usize }>()
        .0
        .iter()
        .map(|c| (c[0] + c[1]) * 0.5)
        .collect();
    let env = onset_envelope(&mono);
    let tempo = estimate_tempo(&env);
    // Middle of the curve window: time = frame × HOP + WINDOW/2.
    let to_secs =
        |f: usize| motioon_model::round_to((f * HOP + WINDOW / 2) as f64 / SAMPLE_RATE as f64, 3);
    let beat_frames = track_beats(&env, tempo);
    let strengths = beat_frames
        .iter()
        .map(|&f| {
            // The strongest value within ±2 frames of the beat time.
            let a = f.saturating_sub(2);
            let b = (f + 3).min(env.len());
            env[a..b].iter().cloned().fold(0.0f32, f32::max) as f64
        })
        .map(|s| motioon_model::round_to(s, 2))
        .collect();
    let beats: Vec<f64> = beat_frames.into_iter().map(to_secs).collect();
    // The coarse tempo is limited by the lag resolution; refine it from the mean beat interval.
    let tempo = if beats.len() >= 4 {
        let span = beats[beats.len() - 1] - beats[0];
        let refined = 60.0 * (beats.len() - 1) as f64 / span;
        if (refined / tempo - 1.0).abs() < 0.05 {
            (refined * 2.0).round() / 2.0
        } else {
            tempo
        }
    } else {
        tempo
    };
    BeatAnalysis {
        tempo,
        beats,
        onsets: pick_onsets(&env).into_iter().map(to_secs).collect(),
        strengths,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Synthetic audio with beats at a given BPM: a bass "kick" (damped sine with rising frequency) + light noise.
    fn click_track(bpm: f64, seconds: f64, offset: f64) -> Pcm {
        let n = (seconds * SAMPLE_RATE as f64) as usize;
        let period = 60.0 / bpm;
        let mut samples = Vec::with_capacity(n * 2);
        let mut seed = 1u32;
        for i in 0..n {
            let t = i as f64 / SAMPLE_RATE as f64;
            let since = (t - offset).rem_euclid(period);
            let kick = if t >= offset {
                (2.0 * std::f64::consts::PI * 60.0 * since).sin() * (-since * 25.0).exp()
            } else {
                0.0
            };
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 9) as f64 / (1u32 << 23) as f64 - 0.5;
            let s = (0.8 * kick + 0.02 * noise) as f32;
            samples.push(s);
            samples.push(s);
        }
        Pcm { samples }
    }

    #[test]
    fn finds_tempo_and_beats_of_a_click_track() {
        for bpm in [90.0, 120.0, 128.0] {
            let a = analyze_beats(&click_track(bpm, 10.0, 0.25));
            assert!((a.tempo - bpm).abs() <= 1.5, "{bpm}: {}", a.tempo);
            let period = 60.0 / bpm;
            // Each beat must be within 30 ms of a real beat.
            for b in &a.beats {
                let k = ((b - 0.25) / period).round();
                assert!((b - (0.25 + k * period)).abs() < 0.03, "{bpm}: {b}");
            }
            assert!(
                a.beats.len() as f64 >= 9.0 * bpm / 60.0,
                "{bpm}: {} beats",
                a.beats.len()
            );
        }
    }
}
