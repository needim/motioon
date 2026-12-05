//! A compressor and a reverb for a layer's sound, run by the mixer after the equalizer
//! (compressor before the volume, reverb after it, so a fade fades into the room).

use motioon_model::{Compressor as CompressorSettings, Reverb as ReverbSettings};

/// A feed-forward compressor, both channels turned down together (by the louder one), with a
/// soft knee of 6 dB.
pub(crate) struct Compressor {
    threshold: f64,
    ratio: f64,
    attack: f64,
    release: f64,
    makeup: f64,
    /// The gain now, in dB (0 or below).
    gain: f64,
}

const KNEE: f64 = 6.0;

impl Compressor {
    pub(crate) fn new(c: CompressorSettings, rate: f64) -> Self {
        let coef = |ms: f64| (-1.0 / (ms.max(0.01) / 1000.0 * rate)).exp();
        Self {
            threshold: CompressorSettings::THRESHOLD.clamp(c.threshold),
            ratio: CompressorSettings::RATIO.clamp(c.ratio),
            attack: coef(CompressorSettings::ATTACK.clamp(c.attack)),
            release: coef(CompressorSettings::RELEASE.clamp(c.release)),
            makeup: CompressorSettings::MAKEUP.clamp(c.makeup),
            gain: 0.0,
        }
    }

    /// The gain the level `db` calls for (dB, 0 or below).
    fn target(&self, db: f64) -> f64 {
        let over = db - self.threshold;
        let slope = 1.0 / self.ratio - 1.0;
        if 2.0 * over < -KNEE {
            0.0
        } else if 2.0 * over.abs() <= KNEE {
            slope * (over + KNEE / 2.0).powi(2) / (2.0 * KNEE)
        } else {
            slope * over
        }
    }

    pub(crate) fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let level = x[0].abs().max(x[1].abs()) as f64;
        let target = self.target(20.0 * (level + 1e-9).log10());
        // Down at the attack's pace, back up at the release's.
        let coef = if target < self.gain {
            self.attack
        } else {
            self.release
        };
        self.gain = coef * self.gain + (1.0 - coef) * target;
        let g = 10f64.powf((self.gain + self.makeup) / 20.0) as f32;
        [x[0] * g, x[1] * g]
    }
}

/// Freeverb (Jezar's): eight comb filters with damping in parallel, then four all-pass
/// filters, each channel's delays a little longer on the right for width.
pub(crate) struct Reverb {
    mix: f32,
    feedback: f32,
    damp: f32,
    combs: [[Comb; 8]; 2],
    allpasses: [[Allpass; 4]; 2],
}

struct Comb {
    buf: Vec<f32>,
    at: usize,
    store: f32,
}

struct Allpass {
    buf: Vec<f32>,
    at: usize,
}

/// Freeverb's delays at 44.1 kHz (the combs' are the model's, which reckons the tail from
/// them), and the right channel's extra.
const COMBS: [usize; 8] = ReverbSettings::COMBS;
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;

impl Reverb {
    pub(crate) fn new(r: ReverbSettings, rate: f64) -> Self {
        let scale = |n: usize| ((n as f64 * rate / 44_100.0).round() as usize).max(1);
        let combs = |extra: usize| {
            COMBS.map(|n| Comb {
                buf: vec![0.0; scale(n + extra)],
                at: 0,
                store: 0.0,
            })
        };
        let allpasses = |extra: usize| {
            ALLPASSES.map(|n| Allpass {
                buf: vec![0.0; scale(n + extra)],
                at: 0,
            })
        };
        Self {
            mix: ReverbSettings::AMOUNT.clamp(r.mix) as f32,
            feedback: r.feedback() as f32,
            damp: (0.4 * ReverbSettings::AMOUNT.clamp(r.damping)) as f32,
            combs: [combs(0), combs(SPREAD)],
            allpasses: [allpasses(0), allpasses(SPREAD)],
        }
    }

    pub(crate) fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        // Freeverb's fixed input gain, and its wet gain that brings the tail to about the
        // dry level.
        let input = (x[0] + x[1]) * 0.015;
        let mut out = [0.0f32; 2];
        for c in 0..2 {
            let mut sum = 0.0;
            for comb in &mut self.combs[c] {
                let y = comb.buf[comb.at];
                comb.store = y * (1.0 - self.damp) + comb.store * self.damp;
                comb.buf[comb.at] = input + comb.store * self.feedback;
                comb.at = (comb.at + 1) % comb.buf.len();
                sum += y;
            }
            for ap in &mut self.allpasses[c] {
                let b = ap.buf[ap.at];
                ap.buf[ap.at] = sum + b * 0.5;
                ap.at = (ap.at + 1) % ap.buf.len();
                sum = b - sum;
            }
            out[c] = x[c] * (1.0 - self.mix) + sum * 3.0 * self.mix;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn a_compressor_brings_loud_and_quiet_closer() {
        let settings = CompressorSettings {
            threshold: -30.0,
            ratio: 4.0,
            attack: 5.0,
            release: 100.0,
            makeup: 0.0,
        };
        let mut c = Compressor::new(settings, 48_000.0);
        let tone = |amp: f32, n: usize| (0..n).map(move |i| (i as f32 * 0.05).sin() * amp);
        let quiet: Vec<f32> = tone(0.01, 48_000).map(|v| c.run([v, v])[0]).collect();
        let loud: Vec<f32> = tone(0.5, 48_000).map(|v| c.run([v, v])[0]).collect();
        let before = 20.0 * (0.5f32 / 0.01).log10();
        let after = 20.0 * (rms(&loud[24_000..]) / rms(&quiet[24_000..])).log10();
        // -40 dB is under the threshold, -6 dB 24 dB over it: through as 6.
        assert!(
            after < before - 15.0,
            "{before} dB apart before, {after} after"
        );
        assert!(
            (rms(&quiet[24_000..]) / (0.01 / 2f32.sqrt()) - 1.0).abs() < 0.05,
            "quiet passes as it is"
        );
    }

    #[test]
    fn a_reverb_rings_after_the_sound_stops_and_a_bigger_room_longer() {
        let ring = |size: f64| {
            let mut r = Reverb::new(
                ReverbSettings {
                    mix: 0.5,
                    size,
                    damping: 0.3,
                },
                48_000.0,
            );
            let mut out = Vec::new();
            for i in 0..96_000 {
                let x = if i < 4800 {
                    (i as f32 * 0.07).sin() * 0.5
                } else {
                    0.0
                };
                out.push(r.run([x, x])[0]);
            }
            rms(&out[24_000..48_000])
        };
        let (small, big) = (ring(0.2), ring(0.9));
        assert!(small > 1e-4, "a tail after the sound: {small}");
        assert!(
            big > small * 3.0,
            "a bigger room rings longer: {small} vs {big}"
        );
    }
}
