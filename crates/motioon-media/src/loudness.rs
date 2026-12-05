//! How loud a mix is, the way platforms measure it (ITU-R BS.1770 / EBU R128): K-weighted
//! mean square over 400 ms blocks overlapping by 75%, gated (absolute at -70 LUFS, then 10 LU
//! under the ungated level), as integrated loudness in LUFS; and the highest sample peak.
//! TikTok, Reels and YouTube play at about -14 LUFS: a louder mix is turned down, a quieter
//! one sounds weak next to others.

use crate::audio::SAMPLE_RATE;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loudness {
    /// Integrated loudness (LUFS); `None` for silence.
    pub integrated: Option<f64>,
    /// The highest sample (dBFS).
    pub peak_db: f64,
}

/// The loudness platforms aim at.
pub const SOCIAL_LUFS: f64 = -14.0;

/// A second-order filter (direct form I) for one channel.
#[derive(Clone, Copy)]
pub(crate) struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    pub(crate) fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Self {
            b,
            a,
            x: [0.0; 2],
            y: [0.0; 2],
        }
    }

    pub(crate) fn run(&mut self, input: f64) -> f64 {
        let out = self.b[0] * input + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [input, self.x[0]];
        self.y = [out, self.y[0]];
        out
    }

    /// RBJ shelf or peak filter: `kind` 0 low shelf, 1 peak, 2 high shelf, `gain_db` at
    /// `freq` Hz, slope/width `q`.
    pub(crate) fn rbj(kind: u8, freq: f64, gain_db: f64, q: f64, rate: f64) -> Self {
        let a = 10f64.powf(gain_db / 40.0);
        let w = std::f64::consts::TAU * freq / rate;
        let (cos, sin) = (w.cos(), w.sin());
        let alpha = sin / (2.0 * q);
        let (b0, b1, b2, a0, a1, a2) = match kind {
            0 => {
                let k = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos + k),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - k),
                    (a + 1.0) + (a - 1.0) * cos + k,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - k,
                )
            }
            2 => {
                let k = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos + k),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - k),
                    (a + 1.0) - (a - 1.0) * cos + k,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - k,
                )
            }
            _ => (
                1.0 + alpha * a,
                -2.0 * cos,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos,
                1.0 - alpha / a,
            ),
        };
        Self::new([b0 / a0, b1 / a0, b2 / a0], [a1 / a0, a2 / a0])
    }
}

/// Three bands for both channels: a low shelf at 150 Hz, a peak at 1.2 kHz, a high shelf at
/// 6 kHz.
pub(crate) struct Equalizer {
    bands: [[Biquad; 3]; 2],
}

impl Equalizer {
    pub(crate) fn new(eq: motioon_model::Eq, rate: f64) -> Self {
        let chain = || {
            [
                Biquad::rbj(0, 150.0, motioon_model::Eq::BAND.clamp(eq.low), 0.707, rate),
                Biquad::rbj(1, 1200.0, motioon_model::Eq::BAND.clamp(eq.mid), 0.9, rate),
                Biquad::rbj(
                    2,
                    6000.0,
                    motioon_model::Eq::BAND.clamp(eq.high),
                    0.707,
                    rate,
                ),
            ]
        };
        Self {
            bands: [chain(), chain()],
        }
    }

    pub(crate) fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut out = [0.0f32; 2];
        for (c, chain) in self.bands.iter_mut().enumerate() {
            out[c] = chain.iter_mut().fold(x[c] as f64, |v, b| b.run(v)) as f32;
        }
        out
    }
}

/// The K-weighting of BS.1770 at 48 kHz: a high shelf (+4 dB above ~1.5 kHz, the head) and a
/// high pass (~38 Hz).
fn k_weighting() -> [Biquad; 2] {
    [
        Biquad::new(
            [1.53512485958697, -2.69169618940638, 1.19839281085285],
            [-1.69065929318241, 0.73248077421585],
        ),
        Biquad::new([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]),
    ]
}

/// Measures interleaved stereo at 48 kHz.
pub fn measure(samples: &[f32]) -> Loudness {
    debug_assert_eq!(SAMPLE_RATE, 48_000);
    let frames = samples.len() / 2;
    let mut filters = [k_weighting(), k_weighting()];
    let mut power = Vec::with_capacity(frames);
    let mut peak = 0.0f32;
    for f in 0..frames {
        let mut sum = 0.0;
        for (c, chain) in filters.iter_mut().enumerate() {
            let x = samples[f * 2 + c];
            peak = peak.max(x.abs());
            let y = chain.iter_mut().fold(x as f64, |v, b| b.run(v));
            sum += y * y;
        }
        power.push(sum);
    }
    // 400 ms blocks every 100 ms.
    let (block, step) = (SAMPLE_RATE as usize * 4 / 10, SAMPLE_RATE as usize / 10);
    let mut prefix = vec![0.0f64; frames + 1];
    for (i, p) in power.iter().enumerate() {
        prefix[i + 1] = prefix[i] + p;
    }
    let blocks: Vec<f64> = (0..)
        .map(|k| k * step)
        .take_while(|start| start + block <= frames)
        .map(|start| (prefix[start + block] - prefix[start]) / block as f64)
        .collect();
    let lufs = |z: f64| -0.691 + 10.0 * z.max(1e-12).log10();
    let above =
        |gate: f64| -> Vec<f64> { blocks.iter().copied().filter(|z| lufs(*z) > gate).collect() };
    let absolute = above(-70.0);
    let integrated = (!absolute.is_empty()).then(|| {
        let ungated = absolute.iter().sum::<f64>() / absolute.len() as f64;
        let relative = above(lufs(ungated) - 10.0);
        let kept = if relative.is_empty() {
            absolute
        } else {
            relative
        };
        lufs(kept.iter().sum::<f64>() / kept.len() as f64)
    });
    Loudness {
        integrated,
        peak_db: 20.0 * (peak.max(1e-9) as f64).log10(),
    }
}

/// A sample beyond -3 dBFS bent smoothly toward -1 dBFS instead of cut off: the mix's
/// limiter. Its ceiling is -1 dBFS, not full scale, because the platforms re-encode the
/// sound and a peak at full scale distorts in their encoder (they ask for -1 dB true peak).
/// The same for a sample wherever it is mixed (no state), so chunks agree.
pub fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.708; // -3 dBFS
    const CEILING: f32 = 0.891; // -1 dBFS
    let a = x.abs();
    if a <= KNEE {
        return x;
    }
    let room = CEILING - KNEE;
    (KNEE + room * ((a - KNEE) / room).tanh()).copysign(x)
}

/// How loud a composition is, all of it and each layer with sound.
pub struct CompLoudness {
    pub mix: Loudness,
    /// Each layer with sound of the composition (not inside precomps) on its own.
    pub layers: Vec<(motioon_model::LayerId, Loudness)>,
}

/// Measures a composition's mix as the export makes it, and each of its layers with sound.
pub fn comp_loudness(
    project: &motioon_model::Project,
    bundle: &std::path::Path,
    comp: &motioon_model::Composition,
) -> CompLoudness {
    let mut mixer = crate::Mixer::new(bundle);
    let mix = measure(&mixer.mix_all(project, comp));
    let sounding: Vec<motioon_model::LayerId> = comp
        .layers
        .iter()
        .filter(|l| l.is_heard(project))
        .map(|l| l.id.clone())
        .collect();
    let layers = sounding
        .into_iter()
        .map(|id| {
            let mut alone = comp.clone();
            for l in &mut alone.layers {
                l.hidden = l.id != id;
            }
            alone.background.media = None;
            let l = measure(&mixer.mix_all(project, &alone));
            (id, l)
        })
        .collect();
    CompLoudness { mix, layers }
}

/// The commands that bring a composition's mix to `target` LUFS: every sound in it (and in its
/// precomps) turned up or down by the same amount, keyframed volumes keyframe by keyframe.
/// Returns them with the loudness before and the change in dB.
pub fn normalize_commands(
    project: &motioon_model::Project,
    bundle: &std::path::Path,
    comp: &motioon_model::Composition,
    target: f64,
) -> anyhow::Result<(Vec<motioon_model::Command>, Loudness, f64)> {
    use motioon_model::LayerKind;
    let mix = measure(&crate::Mixer::new(bundle).mix_all(project, comp));
    let Some(now) = mix.integrated else {
        anyhow::bail!("the composition has no sound to make louder or quieter");
    };
    let change = target - now;
    let gain = 10f64.powf(change / 20.0);
    let mut commands = Vec::new();
    let mut seen: Vec<motioon_model::CompId> = Vec::new();
    let mut todo = vec![comp.id.clone()];
    while let Some(id) = todo.pop() {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id.clone());
        let Some(c) = project.composition(&id) else {
            continue;
        };
        for l in &c.layers {
            if let LayerKind::Precomp(p) = &l.kind {
                todo.push(p.comp.clone());
                continue;
            }
            let Some(clip) = l.clip().filter(|c| c.has_sound(project)) else {
                continue;
            };
            let volume = clip.volume;
            let scaled = match volume {
                motioon_model::Property::Static(v) => {
                    serde_json::json!(motioon_model::round_to(v * gain, 3))
                }
                motioon_model::Property::Animated { keyframes } => {
                    let mut json = serde_json::to_value(keyframes)?;
                    for k in json.as_array_mut().into_iter().flatten() {
                        if let Some(v) = k["v"].as_f64() {
                            k["v"] = serde_json::json!(motioon_model::round_to(v * gain, 3));
                        }
                    }
                    serde_json::json!({ "keyframes": json })
                }
                motioon_model::Property::Bound { .. } => continue,
            };
            commands.push(motioon_model::Command::SetLayerValue {
                layer: l.id.clone(),
                path: "volume".into(),
                value: scaled,
            });
        }
    }
    Ok((commands, mix, change))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(db: f64, freq: f64, secs: f64) -> Vec<f32> {
        let amp = 10f64.powf(db / 20.0);
        (0..(SAMPLE_RATE as f64 * secs) as usize)
            .flat_map(|i| {
                let v = (amp * (std::f64::consts::TAU * freq * i as f64 / SAMPLE_RATE as f64).sin())
                    as f32;
                [v, v]
            })
            .collect()
    }

    #[test]
    fn a_tone_at_minus_20_dbfs_in_both_channels_reads_minus_20_lufs() {
        // BS.1770: a 0 dBFS 997 Hz sine in one channel reads -3.01 LUFS; in both, about 0.
        let l = measure(&tone(-20.0, 997.0, 3.0));
        let i = l.integrated.unwrap();
        assert!((i - -20.0).abs() < 0.3, "{i}");
        assert!((l.peak_db - -20.0).abs() < 0.1);
        assert_eq!(measure(&vec![0.0; 96_000]).integrated, None);
    }

    #[test]
    fn the_limiter_keeps_quiet_samples_and_bends_loud_ones_under_minus_one_dbfs() {
        assert_eq!(soft_limit(0.5), 0.5);
        assert!(soft_limit(1.8) < 0.891 && soft_limit(1.8) > 0.85);
        assert_eq!(soft_limit(-1.8), -soft_limit(1.8));
    }
}
