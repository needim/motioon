//! Sound effects: placing a sound so its sync point lands on a moment (the start, onset, for
//! hits and clicks; the peak for whooshes and risers). The sounds are made with ElevenLabs
//! from a description (`generated_sfx_commands`) or are the project's own audio files.

use std::path::Path;

use anyhow::{Result, ensure};
use motioon_model::naming::{SlugStyle, slug};
use motioon_model::{AssetId, AudioLayer, Command, Composition, Layer, LayerId, Project, Time};
use serde::Deserialize;

use crate::audio::{CHANNELS, SAMPLE_RATE, decode_audio};

/// Sync point: which moment of the sound lands on the marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SfxAlign {
    /// The moment the sound starts (hit, click, pop).
    Onset,
    /// The loudest moment (whoosh, riser).
    Peak,
    /// The start of the file.
    Start,
}

impl SfxAlign {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "onset" => Some(Self::Onset),
            "peak" => Some(Self::Peak),
            "start" => Some(Self::Start),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Onset => "onset",
            Self::Peak => "peak",
            Self::Start => "start",
        }
    }
}

/// Default level of a sound effect: turned down a bit so it does not shout over the music.
pub const DEFAULT_VOLUME: f64 = 0.8;

/// A sound effect imported into the project: its length and where its sync points are.
#[derive(Clone, Debug)]
pub struct SfxFile {
    /// Path relative to the package.
    pub path: String,
    pub dur_s: f64,
    pub onset_s: f64,
    pub peak_s: f64,
}

impl SfxFile {
    /// Where in the file the sound's sync point is (seconds): the moment placed on the cue.
    pub fn sync(&self, align: SfxAlign) -> f64 {
        match align {
            SfxAlign::Onset => self.onset_s,
            SfxAlign::Peak => self.peak_s,
            SfxAlign::Start => 0.0,
        }
    }
}

/// Onset and peak time (s) of a sound, from its mono RMS envelopes: the first moment the
/// 1 ms window (0.25 ms step) comes within 30 dB of its maximum, and the middle of the window
/// where the 5 ms window (1 ms step) is largest.
pub fn sync_points(samples: &[f32]) -> (f64, f64) {
    let ch = CHANNELS as usize;
    let sr = SAMPLE_RATE as usize;
    let mono: Vec<f64> = samples
        .chunks(ch)
        .map(|f| f.iter().map(|&v| v as f64).sum::<f64>() / f.len() as f64)
        .collect();
    let mut cum = Vec::with_capacity(mono.len() + 1);
    cum.push(0.0);
    for v in &mono {
        cum.push(cum.last().unwrap() + v * v);
    }
    let env = |win: usize, hop: usize| -> Vec<(usize, f64)> {
        let last = mono.len().saturating_sub(win) + 1;
        (0..last.max(1))
            .step_by(hop)
            .map(|s| {
                let e = (cum[(s + win).min(mono.len())] - cum[s]) / win as f64;
                (s, e.max(0.0).sqrt())
            })
            .collect()
    };
    let e1 = env(sr / 1000, sr / 4000);
    let max1 = e1.iter().fold(0f64, |m, &(_, v)| m.max(v));
    let floor = max1 * 10f64.powf(-30.0 / 20.0);
    let onset = e1.iter().find(|&&(_, v)| v >= floor).map_or(0, |&(s, _)| s);
    let w5 = sr / 200;
    let e5 = env(w5, sr / 1000);
    let peak = e5
        .iter()
        .fold((0, -1f64), |b, &(s, v)| if v > b.1 { (s, v) } else { b })
        .0;
    (onset as f64 / sr as f64, (peak + w5 / 2) as f64 / sr as f64)
}

/// A sound effect made by ElevenLabs from a description and placed in a composition.
pub struct GeneratedSfx {
    /// The asset and a layer per cue: one undo step.
    pub commands: Vec<Command>,
    pub layers: Vec<LayerId>,
    /// The sound's length and where its onset and peak are in it (seconds).
    pub file: SfxFile,
}

/// Makes the sound with ElevenLabs, brings it into the bundle (`assets/`) and puts it on each
/// of `cues` so its sync point (`align`: the onset by default) lands there,. A looping sound is laid over the rest of the composition.
pub fn generated_sfx_commands(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    request: &crate::elevenlabs::SoundRequest,
    cues: &[Time],
    align: Option<SfxAlign>,
    volume: Option<f64>,
) -> Result<GeneratedSfx> {
    request.check()?;
    ensure!(!cues.is_empty(), "there is no moment to put the sound at");
    for at in cues {
        ensure!(
            *at >= Time::ZERO && *at <= comp.duration,
            "{at} is outside the composition (0–{})",
            comp.duration
        );
    }
    let description = request.description.trim();
    let stem = slug(description, SlugStyle::Id, "sound");
    let stem: String = stem.chars().take(40).collect();
    let stem = stem.trim_end_matches('-');
    // Made outside the bundle, so that importing copies it into assets/.
    let dir = tempfile::Builder::new()
        .prefix("motioon-sound-")
        .tempdir()?;
    let made = dir.path().join(format!("sfx-{stem}.mp3"));
    crate::elevenlabs::sound_effect(request, &made)?;
    let taken: Vec<AssetId> = project.assets.iter().map(|a| a.id.clone()).collect();
    let mut asset = crate::import_file(bundle, &made, &taken)?;
    let name: String = description.chars().take(60).collect();
    asset.name = name.clone();
    let pcm = decode_audio(&bundle.join(&asset.path))?;
    let (onset_s, peak_s) = sync_points(&pcm.samples);
    let file = SfxFile {
        path: asset.path.clone(),
        dur_s: pcm.duration(),
        onset_s,
        peak_s,
    };
    let align = align.unwrap_or(SfxAlign::Onset);
    let asset_id = asset.id.clone();
    let mut commands = vec![Command::AddAsset {
        asset: Box::new(asset),
    }];
    let mut layers = Vec::new();
    for at in cues {
        let start = at.as_secs_f64() - file.sync(align);
        let trim = (-start).max(0.0);
        let start = start.max(0.0);
        let end = if request.looping {
            comp.duration.as_secs_f64()
        } else {
            (start + file.dur_s - trim).min(comp.duration.as_secs_f64())
        };
        ensure!(end > start, "no room in the composition at {at}");
        let id = crate::import::free_layer_id(project, &commands, &format!("sfx-{stem}"));
        let mut layer = Layer::new(
            name.clone(),
            motioon_model::LayerKind::Audio(AudioLayer {
                trim_in: Time::from_secs_f64(trim).rounded_to_ms(),
                volume: volume.unwrap_or(DEFAULT_VOLUME).into(),
                looping: request.looping,
                ..AudioLayer::new(asset_id.clone())
            }),
        );
        layer.id = id.as_str().into();
        layer.start = Time::from_secs_f64(start).rounded_to_ms();
        layer.duration = Some(Time::from_secs_f64(end - start).rounded_to_ms());
        layers.push(layer.id.clone());
        commands.push(Command::AddLayer {
            comp: comp.id.clone(),
            index: None,
            overrides: Vec::new(),
            layer: Box::new(layer),
        });
    }
    Ok(GeneratedSfx {
        commands,
        layers,
        file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_s_onset_is_where_it_starts_and_its_peak_where_it_is_loudest() {
        let sr = SAMPLE_RATE as usize;
        let ch = CHANNELS as usize;
        // 100 ms of silence, then a 10 ms burst that rises to its loudest at 105 ms.
        let mut samples = vec![0f32; sr / 5 * ch];
        for i in 0..sr / 100 {
            let level = 1.0 - ((i as f32) - (sr / 200) as f32).abs() / (sr / 200) as f32;
            for c in 0..ch {
                samples[(sr / 10 + i) * ch + c] = level * if i % 2 == 0 { 1.0 } else { -1.0 };
            }
        }
        let (onset, peak) = sync_points(&samples);
        assert!((onset - 0.1).abs() < 0.003, "{onset}");
        assert!((peak - 0.105).abs() < 0.004, "{peak}");
    }
}
