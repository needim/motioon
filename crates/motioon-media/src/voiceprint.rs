//! Telling voices apart in one recording with a model of each speaker's voice.
//!
//! Each 10 ms of a word becomes a voiceprint frame: 19 mel-frequency cepstral coefficients
//! (the shape of the spectrum's envelope, which follows the throat and mouth that made it,
//! not the note sung), less the recording's mean (the microphone and the room). Two people
//! whose voices sit at the same pitch still differ here.
//!
//! The speakers are found as people talk: they take turns at pauses and sentence ends. Each
//! phrase (the words between them) gets a voiceprint: a model of how voices sound in this
//! recording (a mixture of Gaussians over every voiced frame, a universal background model)
//! adapted to the phrase's frames, which compares the same kinds of sound from phrase to
//! phrase. Phrases are grouped by their voiceprints and pitch, bottom up; the grouping whose
//! groups stand apart best is the speakers, or one speaker when none stands apart enough.

/// Rate the voice is looked at (Hz): speech's formants are below 8 kHz.
const RATE: f64 = 16_000.0;
/// A frame of 25 ms every 10 ms.
const FRAME: usize = 400;
const HOP: usize = 160;
const FFT: usize = 512;
const MELS: usize = 26;
/// Coefficients kept (the first, the loudness, is left out).
const COEFFS: usize = 19;

/// A speaker for each word, numbered in the order they first speak; all
/// `Some(0)` when there is one voice. `mono` is at `rate` Hz; `spans` are the words' times in
/// seconds, `texts` their text (a sentence's end allows a change of speaker).
pub(crate) fn speakers(
    mono: &[f32],
    rate: f64,
    spans: &[(f64, f64)],
    texts: &[&str],
    most: usize,
) -> Vec<Option<usize>> {
    let one = vec![Some(0); spans.len()];
    if most < 2 || spans.len() < 2 {
        return one;
    }
    let voice = downsample(mono, rate);
    let frames = mfcc_frames(&voice);
    let words: Vec<Word> = spans
        .iter()
        .map(|&s| Word::of(&frames, &voice, s))
        .collect();
    // Phrases: the words between pauses and sentence ends. People take turns at those.
    let switch_at = |w: usize| {
        spans[w].0 - spans[w - 1].1 >= 0.25 || texts[w - 1].trim_end().ends_with(['.', '?', '!'])
    };
    let mut phrases: Vec<Vec<usize>> = vec![vec![0]];
    for w in 1..words.len() {
        if switch_at(w) {
            phrases.push(Vec::new());
        }
        phrases.last_mut().expect("a phrase").push(w);
    }
    let all: Vec<&[f64; COEFFS]> = words.iter().flat_map(|w| &w.frames).collect();
    let Some(ubm) = Ubm::train(&all) else {
        return one;
    };
    let voices: Vec<Voice> = phrases.iter().map(|p| Voice::of(&ubm, &words, p)).collect();
    // Phrases long enough to judge (a second of voice) are grouped; the others are placed
    // after.
    let judged: Vec<usize> = (0..phrases.len())
        .filter(|&p| voices[p].frames >= 100)
        .collect();
    if judged.len() < 2 {
        return one;
    }
    // How far apart two phrases' voices are: their voiceprints (in units of the typical
    // distance between phrases here) and their pitch (2 semitones count as much).
    let mut typical: Vec<f64> = judged
        .iter()
        .flat_map(|&a| judged.iter().filter(move |&&b| b > a).map(move |&b| (a, b)))
        .map(|(a, b)| dist2(&voices[a].print, &voices[b].print).sqrt())
        .collect();
    typical.sort_by(f64::total_cmp);
    let typical = typical[typical.len() / 2].max(1e-9);
    let apart = |a: &Voice, b: &Voice| {
        let print = dist2(&a.print, &b.print).sqrt() / typical;
        let pitch = match (a.pitch, b.pitch) {
            (Some(x), Some(y)) => (x - y).abs() / (2.0f64.ln() / 6.0),
            _ => 0.0,
        };
        (print * print + pitch * pitch).sqrt()
    };
    let d: Vec<Vec<f64>> = judged
        .iter()
        .map(|&a| {
            judged
                .iter()
                .map(|&b| apart(&voices[a], &voices[b]))
                .collect()
        })
        .collect();
    // Grouped bottom up (the two groups nearest on average joined each time); of the
    // groupings into 2..=most, the one whose groups stand apart best (silhouette), if they
    // do at all.
    let mut groups: Vec<Vec<usize>> = (0..judged.len()).map(|i| vec![i]).collect();
    let mut best: Option<(f64, Vec<Vec<usize>>)> = None;
    while groups.len() > 1 {
        if groups.len() <= most {
            let score = silhouette(&d, &groups);
            if score > SEPARATE && best.as_ref().is_none_or(|(s, _)| score > *s) {
                best = Some((score, groups.clone()));
            }
        }
        let avg = |x: &[usize], y: &[usize]| {
            x.iter()
                .flat_map(|&i| y.iter().map(move |&j| (i, j)))
                .map(|(i, j)| d[i][j])
                .sum::<f64>()
                / (x.len() * y.len()) as f64
        };
        let (i, j) = (0..groups.len())
            .flat_map(|i| (i + 1..groups.len()).map(move |j| (i, j)))
            .min_by(|x, y| {
                avg(&groups[x.0], &groups[x.1]).total_cmp(&avg(&groups[y.0], &groups[y.1]))
            })
            .expect("two groups");
        let joined = groups.remove(j);
        groups[i].extend(joined);
    }
    // Two phrases only: nothing to measure their voiceprints' distance against; two people
    // when their pitch is three semitones apart or more.
    if judged.len() == 2 {
        let apart = match (voices[judged[0]].pitch, voices[judged[1]].pitch) {
            (Some(a), Some(b)) => (a - b).abs() >= 3.0 * 2.0f64.ln() / 12.0,
            _ => false,
        };
        best = apart.then(|| (1.0, vec![vec![0], vec![1]]));
    }
    let Some((_, groups)) = best else {
        return one;
    };
    let mut speaker_of = vec![None; phrases.len()];
    for (s, g) in groups.iter().enumerate() {
        for &i in g {
            speaker_of[judged[i]] = Some(s);
        }
    }
    // A short phrase has too little voice to judge (a word said higher for emphasis is
    // another voice by its pitch). One that runs on into the next phrase (no sentence end,
    // a short pause) is the next one's speaker, as people go on more than they hand over
    // mid-sentence; another goes with the group nearest its pitch, or without a pitch with
    // the phrase nearest it in time.
    let pitch_of = |g: &Vec<usize>| {
        let known: Vec<f64> = g.iter().filter_map(|&i| voices[judged[i]].pitch).collect();
        (!known.is_empty()).then(|| known.iter().sum::<f64>() / known.len() as f64)
    };
    for p in (0..phrases.len()).rev() {
        if speaker_of[p].is_some() {
            continue;
        }
        let last = *phrases[p].last().expect("a word");
        let runs_on = p + 1 < phrases.len()
            && !texts[last].trim_end().ends_with(['.', '?', '!'])
            && spans[phrases[p + 1][0]].0 - spans[last].1 < 0.6;
        speaker_of[p] = if runs_on { speaker_of[p + 1] } else { None }
            .or_else(|| {
                let own = voices[p].pitch?;
                (0..groups.len())
                    .filter_map(|g| pitch_of(&groups[g]).map(|m| (g, (m - own).abs())))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(g, _)| g)
            })
            .or_else(|| {
                let start = |q: usize| spans[phrases[q][0]].0;
                let nearest = judged.iter().copied().min_by(|&a, &b| {
                    (start(a) - start(p))
                        .abs()
                        .total_cmp(&(start(b) - start(p)).abs())
                })?;
                speaker_of[nearest]
            });
    }
    let mut order: Vec<usize> = Vec::new();
    let mut out = vec![Some(0); words.len()];
    for (p, phrase) in phrases.iter().enumerate() {
        let s = speaker_of[p].unwrap_or(0);
        let n = order.iter().position(|&o| o == s).unwrap_or_else(|| {
            order.push(s);
            order.len() - 1
        });
        for &w in phrase {
            out[w] = Some(n);
        }
    }
    out
}

/// Groups that stand apart less than this (mean silhouette) are one voice: one person's
/// phrases are each other's nearest by a little (about 0.15 in the tests: questions higher than
/// answers), two people's by a lot (0.4 for two voices a semitone apart).
const SEPARATE: f64 = 0.25;

/// How well the groups stand apart: for each point, how much nearer it is to its own group
/// than to the next one (-1..1), averaged.
fn silhouette(d: &[Vec<f64>], groups: &[Vec<usize>]) -> f64 {
    let mut total = 0.0;
    let mut n = 0;
    for (g, members) in groups.iter().enumerate() {
        for &i in members {
            if members.len() < 2 {
                n += 1;
                continue;
            }
            let own = members
                .iter()
                .filter(|&&j| j != i)
                .map(|&j| d[i][j])
                .sum::<f64>()
                / (members.len() - 1) as f64;
            let other = groups
                .iter()
                .enumerate()
                .filter(|(h, _)| *h != g)
                .map(|(_, m)| m.iter().map(|&j| d[i][j]).sum::<f64>() / m.len() as f64)
                .fold(f64::MAX, f64::min);
            total += (other - own) / own.max(other).max(1e-9);
            n += 1;
        }
    }
    total / n.max(1) as f64
}

/// A phrase's voice: its voiceprint (the background model adapted to its frames), its pitch
/// (the median of its words', log Hz) and how many voiced frames it has.
struct Voice {
    print: Vec<f64>,
    pitch: Option<f64>,
    frames: usize,
}

impl Voice {
    fn of(ubm: &Ubm, words: &[Word], phrase: &[usize]) -> Self {
        let frames: Vec<&[f64; COEFFS]> = phrase.iter().flat_map(|&w| &words[w].frames).collect();
        let mut pitches: Vec<f64> = phrase.iter().filter_map(|&w| words[w].pitch).collect();
        pitches.sort_by(f64::total_cmp);
        Self {
            print: ubm.supervector(&frames),
            pitch: pitches.get(pitches.len() / 2).copied(),
            frames: frames.len(),
        }
    }
}

/// A word's voiceprint frames and its pitch (log Hz).
struct Word {
    frames: Vec<[f64; COEFFS]>,
    pitch: Option<f64>,
}

impl Word {
    fn of(frames: &Frames, voice: &[f32], (a, b): (f64, f64)) -> Self {
        let (i, j) = (
            (a * RATE / HOP as f64) as usize,
            ((b * RATE / HOP as f64) as usize).min(frames.coeffs.len()),
        );
        let picked: Vec<[f64; COEFFS]> = (i..j)
            .filter(|&f| frames.voiced[f])
            .map(|f| frames.coeffs[f])
            .collect();
        // The pitch over the word (40 ms frames of the 16 kHz voice).
        let (s, e) = ((a * RATE) as usize, ((b * RATE) as usize).min(voice.len()));
        let mut pitches: Vec<f64> = (s..e.saturating_sub(PITCH_FRAME))
            .step_by(PITCH_FRAME / 2)
            .filter_map(|k| pitch(&voice[k..k + PITCH_FRAME]))
            .collect();
        pitches.sort_by(f64::total_cmp);
        Self {
            frames: picked,
            pitch: pitches.get(pitches.len() / 2).map(|p| p.ln()),
        }
    }
}

/// A model of how voices in general sound in this recording: a mixture of Gaussians over
/// the voiced frames of every word (a universal background model). Each component stands for
/// a kind of sound (a vowel, a hiss); a speaker is how their sounds of each kind differ from
/// everyone's.
struct Ubm {
    weights: Vec<f64>,
    means: Vec<[f64; COEFFS]>,
    vars: Vec<[f64; COEFFS]>,
}

/// Components of the background model.
const COMPONENTS: usize = 16;
/// How much a speaker's own frames count against the background model when its means are
/// adapted (MAP's relevance factor).
const RELEVANCE: f64 = 8.0;

impl Ubm {
    /// Trained with EM from evenly picked starting frames.
    fn train(frames: &[&[f64; COEFFS]]) -> Option<Self> {
        if frames.len() < COMPONENTS * 10 {
            return None;
        }
        let mut global_var = [0.0; COEFFS];
        for d in 0..COEFFS {
            let m = frames.iter().map(|f| f[d]).sum::<f64>() / frames.len() as f64;
            global_var[d] = (frames.iter().map(|f| (f[d] - m).powi(2)).sum::<f64>()
                / frames.len() as f64)
                .max(1e-3);
        }
        let mut ubm = Ubm {
            weights: vec![1.0 / COMPONENTS as f64; COMPONENTS],
            means: (0..COMPONENTS)
                .map(|k| *frames[k * frames.len() / COMPONENTS])
                .collect(),
            vars: vec![global_var; COMPONENTS],
        };
        for _ in 0..12 {
            let mut n = [0.0; COMPONENTS];
            let mut sx = [[0.0; COEFFS]; COMPONENTS];
            let mut sxx = [[0.0; COEFFS]; COMPONENTS];
            for f in frames {
                let post = ubm.posteriors(f);
                for k in 0..COMPONENTS {
                    n[k] += post[k];
                    for d in 0..COEFFS {
                        sx[k][d] += post[k] * f[d];
                        sxx[k][d] += post[k] * f[d] * f[d];
                    }
                }
            }
            for k in 0..COMPONENTS {
                if n[k] < 1.0 {
                    continue;
                }
                ubm.weights[k] = n[k] / frames.len() as f64;
                for d in 0..COEFFS {
                    let m = sx[k][d] / n[k];
                    ubm.means[k][d] = m;
                    ubm.vars[k][d] = (sxx[k][d] / n[k] - m * m).max(global_var[d] * 0.01);
                }
            }
        }
        Some(ubm)
    }

    /// How much each component accounts for the frame.
    fn posteriors(&self, f: &[f64; COEFFS]) -> [f64; COMPONENTS] {
        let mut log = [0.0; COMPONENTS];
        for (k, l) in log.iter_mut().enumerate() {
            *l = self.weights[k].max(1e-12).ln()
                - 0.5
                    * (0..COEFFS)
                        .map(|d| {
                            (f[d] - self.means[k][d]).powi(2) / self.vars[k][d]
                                + self.vars[k][d].ln()
                        })
                        .sum::<f64>();
        }
        let max = log.iter().copied().fold(f64::MIN, f64::max);
        let sum: f64 = log.iter().map(|l| (l - max).exp()).sum();
        let mut out = [0.0; COMPONENTS];
        for k in 0..COMPONENTS {
            out[k] = (log[k] - max).exp() / sum;
        }
        out
    }

    /// A voice from these frames: the background model's means moved toward them (MAP), as
    /// one long vector scaled by the background's spread and weights, so the distance between
    /// two of them compares the same kinds of sound.
    fn supervector(&self, frames: &[&[f64; COEFFS]]) -> Vec<f64> {
        let mut n = [0.0; COMPONENTS];
        let mut sx = [[0.0; COEFFS]; COMPONENTS];
        for f in frames {
            let post = self.posteriors(f);
            for k in 0..COMPONENTS {
                n[k] += post[k];
                for (s, x) in sx[k].iter_mut().zip(f.iter()) {
                    *s += post[k] * x;
                }
            }
        }
        let mut out = Vec::with_capacity(COMPONENTS * COEFFS);
        for k in 0..COMPONENTS {
            let alpha = n[k] / (n[k] + RELEVANCE);
            for (d, sum) in sx[k].iter().enumerate() {
                let own = if n[k] > 0.0 {
                    sum / n[k]
                } else {
                    self.means[k][d]
                };
                let adapted = alpha * own + (1.0 - alpha) * self.means[k][d];
                out.push((adapted - self.means[k][d]) * (self.weights[k] / self.vars[k][d]).sqrt());
            }
        }
        out
    }
}

fn dist2(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

/// The voice at 16 kHz (averaging, which also keeps out what is above 8 kHz well enough
/// for speech).
fn downsample(mono: &[f32], rate: f64) -> Vec<f32> {
    let step = rate / RATE;
    let n = (mono.len() as f64 / step) as usize;
    (0..n)
        .map(|i| {
            let (a, b) = (
                (i as f64 * step) as usize,
                (((i + 1) as f64 * step) as usize).min(mono.len()),
            );
            mono[a..b.max(a + 1).min(mono.len())].iter().sum::<f32>() / (b - a).max(1) as f32
        })
        .collect()
}

/// The voiceprint of every frame of the recording, and which frames have a voice in them
/// (louder than the quiet of the recording).
struct Frames {
    coeffs: Vec<[f64; COEFFS]>,
    voiced: Vec<bool>,
}

fn mfcc_frames(voice: &[f32]) -> Frames {
    let filters = mel_filters();
    let window: Vec<f64> = (0..FRAME)
        .map(|i| 0.54 - 0.46 * (std::f64::consts::TAU * i as f64 / (FRAME - 1) as f64).cos())
        .collect();
    let mut coeffs = Vec::new();
    let mut energy = Vec::new();
    let mut re = vec![0.0f64; FFT];
    let mut im = vec![0.0f64; FFT];
    let mut start = 0;
    while start + FRAME <= voice.len() {
        let frame = &voice[start..start + FRAME];
        re.fill(0.0);
        im.fill(0.0);
        // Pre-emphasis (the high end of a voice is weaker), then the window.
        for i in 0..FRAME {
            let prev = if i > 0 { frame[i - 1] } else { 0.0 };
            re[i] = (frame[i] - 0.97 * prev) as f64 * window[i];
        }
        fft(&mut re, &mut im);
        let power: Vec<f64> = (0..=FFT / 2)
            .map(|k| re[k] * re[k] + im[k] * im[k])
            .collect();
        energy.push(power.iter().sum::<f64>());
        let mels: Vec<f64> = filters
            .iter()
            .map(|f| (f.iter().map(|&(k, w)| power[k] * w).sum::<f64>() + 1e-10).ln())
            .collect();
        let mut c = [0.0; COEFFS];
        for (n, out) in c.iter_mut().enumerate() {
            let q = (n + 1) as f64;
            *out = mels
                .iter()
                .enumerate()
                .map(|(m, v)| v * (std::f64::consts::PI * q * (m as f64 + 0.5) / MELS as f64).cos())
                .sum();
        }
        coeffs.push(c);
        start += HOP;
    }
    // Voiced: within 30 dB of the loud end of the recording and above its quiet.
    let mut sorted: Vec<f64> = energy.iter().map(|e| (e + 1e-12).log10() * 10.0).collect();
    let db = sorted.clone();
    sorted.sort_by(f64::total_cmp);
    let (quiet, loud) = (
        sorted.get(sorted.len() / 10).copied().unwrap_or(-120.0),
        sorted.get(sorted.len() * 98 / 100).copied().unwrap_or(0.0),
    );
    let threshold = (quiet + 10.0).max(loud - 30.0);
    let voiced: Vec<bool> = db.iter().map(|d| *d >= threshold).collect();
    // The recording's mean taken away: the microphone and the room, not the voice.
    let n = voiced.iter().filter(|v| **v).count().max(1) as f64;
    let mut mean = [0.0; COEFFS];
    for (c, _) in coeffs.iter().zip(&voiced).filter(|(_, v)| **v) {
        for d in 0..COEFFS {
            mean[d] += c[d] / n;
        }
    }
    for c in &mut coeffs {
        for d in 0..COEFFS {
            c[d] -= mean[d];
        }
    }
    Frames { coeffs, voiced }
}

/// Triangular filters on the mel scale from 100 Hz to 7.6 kHz: (FFT bin, weight) each.
fn mel_filters() -> Vec<Vec<(usize, f64)>> {
    let mel = |f: f64| 2595.0 * (1.0 + f / 700.0).log10();
    let hz = |m: f64| 700.0 * (10f64.powf(m / 2595.0) - 1.0);
    let (lo, hi) = (mel(100.0), mel(7600.0));
    let points: Vec<f64> = (0..MELS + 2)
        .map(|i| hz(lo + (hi - lo) * i as f64 / (MELS + 1) as f64) * FFT as f64 / RATE)
        .collect();
    (0..MELS)
        .map(|m| {
            let (a, c, b) = (points[m], points[m + 1], points[m + 2]);
            (a.ceil() as usize..=b.floor() as usize)
                .filter(|&k| k <= FFT / 2)
                .map(|k| {
                    let k_f = k as f64;
                    let w = if k_f <= c {
                        (k_f - a) / (c - a).max(1e-9)
                    } else {
                        (b - k_f) / (b - c).max(1e-9)
                    };
                    (k, w.max(0.0))
                })
                .collect()
        })
        .collect()
}

/// In-place radix-2 FFT (`re.len()` a power of two).
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -std::f64::consts::TAU / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (angle * k as f64).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// A pitch frame at 16 kHz (40 ms).
const PITCH_FRAME: usize = 640;

/// The fundamental frequency (70–400 Hz) of a stretch of the 16 kHz voice, by
/// autocorrelation; `None` when it has none (silence, noise, a consonant). The shortest
/// period nearly as good as the best is taken: twice the period matches as well, and would
/// put the voice an octave low.
fn pitch(w: &[f32]) -> Option<f64> {
    let energy: f32 = w.iter().map(|v| v * v).sum();
    if energy / (w.len() as f32) < 1e-5 {
        return None;
    }
    let (lo, hi) = ((RATE / 400.0) as usize, (RATE / 70.0) as usize);
    let n = w.len() - hi;
    let corr = |lag: usize| -> f32 { (0..n).map(|i| w[i] * w[i + lag]).sum() };
    let zero = corr(0);
    let all: Vec<f32> = (lo..hi).map(corr).collect();
    let best = all.iter().copied().fold(f32::MIN, f32::max);
    if best <= zero * 0.3 {
        return None;
    }
    let lag = (1..all.len() - 1)
        .find(|&i| all[i] >= best * 0.9 && all[i] >= all[i - 1] && all[i] >= all[i + 1])
        .unwrap_or_else(|| all.iter().position(|&c| c == best).unwrap_or(0));
    Some(RATE / (lo + lag) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_and_a_high_voice_have_their_pitch() {
        let voice = |f: f64| -> Vec<f32> {
            (0..PITCH_FRAME)
                .map(|i| {
                    let t = i as f64 / RATE;
                    // A voice-like tone: the fundamental and two harmonics.
                    ((t * f * std::f64::consts::TAU).sin() * 0.3
                        + (t * f * 2.0 * std::f64::consts::TAU).sin() * 0.15
                        + (t * f * 3.0 * std::f64::consts::TAU).sin() * 0.08)
                        as f32
                })
                .collect()
        };
        let (low, high) = (pitch(&voice(110.0)).unwrap(), pitch(&voice(220.0)).unwrap());
        assert!(
            (low - 110.0).abs() < 4.0 && (high - 220.0).abs() < 8.0,
            "{low} {high}"
        );
        assert_eq!(pitch(&[0.0; PITCH_FRAME]), None);
    }

    #[test]
    fn the_fft_finds_a_tone_in_its_bin() {
        let mut re: Vec<f64> = (0..FFT)
            .map(|i| (std::f64::consts::TAU * 32.0 * i as f64 / FFT as f64).cos())
            .collect();
        let mut im = vec![0.0; FFT];
        fft(&mut re, &mut im);
        let power: Vec<f64> = (0..FFT / 2).map(|k| re[k].hypot(im[k])).collect();
        let peak = (0..FFT / 2)
            .max_by(|a, b| power[*a].total_cmp(&power[*b]))
            .unwrap();
        assert_eq!(peak, 32);
    }
}

#[cfg(test)]
mod dialogue {
    use super::*;

    /// A turn of a voice of this Mac, as 48 kHz mono.
    fn say(text: &str, voice: &str, dir: &std::path::Path, n: usize) -> Vec<f32> {
        let path = dir.join(format!("{n}.m4a"));
        crate::speak(text, Some(voice), Some(180), &path).unwrap();
        crate::decode_audio(&path)
            .unwrap()
            .samples
            .chunks(2)
            .map(|c| (c[0] + c[1]) * 0.5)
            .collect()
    }

    fn median_pitch(mono: &[f32]) -> f64 {
        let v = downsample(mono, 48_000.0);
        let mut p: Vec<f64> = (0..v.len().saturating_sub(PITCH_FRAME))
            .step_by(PITCH_FRAME / 2)
            .filter_map(|k| pitch(&v[k..k + PITCH_FRAME]))
            .collect();
        p.sort_by(f64::total_cmp);
        p.get(p.len() / 2).copied().unwrap_or(0.0)
    }

    /// Two men of this Mac whose voices sit closest in pitch take turns; each word goes to
    /// who said it.
    #[test]
    fn two_voices_alike_in_pitch_are_told_apart() {
        let dir = std::env::temp_dir().join(format!("motioon-voiceprint-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let all = crate::voices();
        let men: Vec<&str> = [
            "Daniel",
            "Rishi",
            "Eddy (English (US))",
            "Reed (English (US))",
            "Rocko (English (US))",
            "Aman (English (India))",
            "Grandpa (English (US))",
        ]
        .into_iter()
        .filter(|n| all.iter().any(|v| v.name == *n))
        .collect();
        if men.len() < 2 {
            eprintln!("skipped: fewer than two of the voices are on this Mac");
            return;
        }
        let probe: Vec<(String, f64)> = men
            .iter()
            .enumerate()
            .map(|(i, m)| {
                (
                    m.to_string(),
                    median_pitch(&say(
                        "This is how I usually sound when I talk.",
                        m,
                        &dir,
                        100 + i,
                    )),
                )
            })
            .collect();
        let (a, b) = probe
            .iter()
            .flat_map(|x| probe.iter().map(move |y| (x, y)))
            .filter(|(x, y)| x.0 < y.0)
            .min_by(|x, y| (x.0.1 - x.1.1).abs().total_cmp(&(y.0.1 - y.1.1).abs()))
            .unwrap();
        eprintln!("{} at {:.0} Hz, {} at {:.0} Hz", a.0, a.1, b.0, b.1);
        let lines = [
            "Welcome back to the show, today we talk about making short films on a phone.",
            "Thanks for having me, I have been shooting everything on my phone for two years now.",
            "What changed for you when you stopped carrying a big camera around?",
            "Honestly I just started filming more, because the camera was always in my pocket.",
            "And what about sound, do people forget about it when they start?",
            "Always, a cheap microphone matters more than a better lens in my experience.",
        ];
        let mut mono = Vec::new();
        let mut spans = Vec::new();
        let mut texts = Vec::new();
        let mut truth = Vec::new();
        for (n, line) in lines.iter().enumerate() {
            let who = if n % 2 == 0 { &a.0 } else { &b.0 };
            let turn = say(line, who, &dir, n);
            let start = mono.len() as f64 / 48_000.0;
            let len = turn.len() as f64 / 48_000.0;
            mono.extend(turn);
            mono.extend(std::iter::repeat_n(0.0, 48_000 * 2 / 5));
            // Pseudo-words: the turn in pieces of a third of a second.
            let words = (len / 0.33).floor().max(1.0) as usize;
            for k in 0..words {
                let t = start + k as f64 * len / words as f64;
                spans.push((t, t + len / words as f64));
                texts.push(if k + 1 == words { "word." } else { "word" });
                truth.push(n % 2);
            }
        }
        let found = speakers(&mono, 48_000.0, &spans, &texts, 2);
        let right = found
            .iter()
            .zip(&truth)
            .filter(|(f, t)| **f == Some(**t))
            .count();
        let _ = std::fs::remove_dir_all(&dir);
        eprintln!("{right} of {} words", truth.len());
        assert!(
            right as f64 >= truth.len() as f64 * 0.9,
            "{right} of {} words right: {found:?}",
            truth.len()
        );
    }

    #[test]
    fn one_voice_is_one_speaker() {
        let dir =
            std::env::temp_dir().join(format!("motioon-voiceprint-one-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let Some(v) = crate::voice_for("en_US") else {
            return;
        };
        let lines = [
            "Welcome back to the show, today we talk about making short films on a phone.",
            "What changed for you when you stopped carrying a big camera around?",
            "And what about sound, do people forget about it when they start?",
            "A cheap microphone matters more than a better lens in my experience.",
        ];
        let mut mono = Vec::new();
        let mut spans = Vec::new();
        for (n, line) in lines.iter().enumerate() {
            let turn = say(line, &v.name, &dir, n);
            let start = mono.len() as f64 / 48_000.0;
            let len = turn.len() as f64 / 48_000.0;
            mono.extend(turn);
            mono.extend(std::iter::repeat_n(0.0, 48_000 * 2 / 5));
            let words = (len / 0.33).floor().max(1.0) as usize;
            for k in 0..words {
                let t = start + k as f64 * len / words as f64;
                spans.push((t, t + len / words as f64));
            }
        }
        let texts = vec!["word"; spans.len()];
        let found = speakers(&mono, 48_000.0, &spans, &texts, 2);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(found.iter().all(|s| *s == Some(0)), "{found:?}");
    }
}
