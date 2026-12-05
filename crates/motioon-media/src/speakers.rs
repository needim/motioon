//! Who says each word of a captions layer, so each speaker's words can take a color of their
//! own. On this Mac, without a diarization model: with two or more layers of sound (a
//! microphone each), a word is the speaker's whose layer rises most above its own usual level
//! while it is said; with one recording, the voices are told apart by a model of each voice
//! (`voiceprint.rs`), phrase by phrase. Muted layers and copies of a sound are not
//! microphones.

use std::path::Path;

use anyhow::{Context, Result, bail};
use motioon_model::{Color, Command, Composition, LayerId, LayerKind, Project};

pub struct Speakers {
    pub commands: Vec<Command>,
    /// How many speakers the words were given.
    pub count: usize,
    /// How the speakers were told apart.
    pub by: ToldApartBy,
}

/// How [`speaker_commands`] told the speakers apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToldApartBy {
    /// Which layer of sound speaks (a layer of sound each).
    Layers,
    /// The sound of the voices (a model of each voice).
    Voice,
}

impl ToldApartBy {
    /// One word for it: "layers", "voice".
    pub fn name(self) -> &'static str {
        match self {
            ToldApartBy::Layers => "layers",
            ToldApartBy::Voice => "voice",
        }
    }

    /// What it listened to, as a phrase: "which layer of sound speaks".
    pub fn describe(self) -> &'static str {
        match self {
            ToldApartBy::Layers => "which layer of sound speaks",
            ToldApartBy::Voice => "the sound of the voices",
        }
    }
}

/// Colors for speakers 2, 3, 4 (the first keeps the layer's color).
const MORE: [(f32, f32, f32); 3] = [(0.30, 0.79, 0.94), (1.0, 0.56, 0.67), (0.66, 0.90, 0.29)];

/// Gives each word of captions layer `id` a speaker (at most `most`) and the layer a color for
/// each speaker it has none for yet.
pub fn speaker_commands(
    project: &Project,
    bundle: &Path,
    id: &LayerId,
    most: usize,
) -> Result<Speakers> {
    let (comp, i) = project
        .find_layer(id)
        .with_context(|| format!("no layer '{id}'"))?;
    let layer = &comp.layers[i];
    let LayerKind::Captions(cap) = &layer.kind else {
        bail!("'{id}' is not a captions layer");
    };
    if cap.words.is_empty() {
        bail!("'{id}' has lines without word times (subtitles): there is nothing to tell apart");
    }
    let most = most.clamp(1, 4);
    // Each word's span on the composition's timeline.
    let spans: Vec<(f64, f64)> = cap
        .words
        .iter()
        .map(|w| {
            let a = (layer.start + w.t).as_secs_f64();
            (a, a + w.d.as_secs_f64().max(0.05))
        })
        .collect();
    // The layers that are heard, each sound once: a muted video whose sound was detached to
    // a layer of its own, or a copy of a layer, is not another microphone.
    let mut heard: Vec<(
        LayerId,
        (
            motioon_model::AssetId,
            motioon_model::Time,
            motioon_model::Time,
        ),
    )> = Vec::new();
    for l in comp.layers.iter().filter(|l| !l.hidden) {
        let Some(clip) = l.clip().filter(|c| c.has_sound(project)) else {
            continue;
        };
        if *clip.volume == motioon_model::Property::Static(0.0) {
            continue;
        }
        let same = (clip.asset.clone(), clip.trim_in, l.start);
        if heard.iter().all(|(_, s)| *s != same) {
            heard.push((l.id.clone(), same));
        }
    }
    // Music is not a speaker: a layer with a clear beat is left out (its beats saved, or
    // found now).
    let sounds: Vec<LayerId> = heard
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| {
            let saved = !motioon_model::layer_ops::beat_times(project, id).is_empty();
            let rhythmic = saved
                || crate::beats_for_layer(project, bundle, comp, id)
                    .is_ok_and(|(b, _)| b.is_rhythmic());
            !rhythmic
        })
        .collect();
    let (assigned, by) = if sounds.len() >= 2 && most >= 2 {
        (
            by_layers(project, bundle, comp, &sounds, &spans, most)?,
            ToldApartBy::Layers,
        )
    } else {
        // The voices alone, without the music and effects under them when they are known.
        let mut voices = comp.clone();
        if !sounds.is_empty() {
            for l in &mut voices.layers {
                let sound = matches!(
                    l.kind,
                    LayerKind::Audio(_) | LayerKind::Video(_) | LayerKind::Precomp(_)
                );
                if sound && !sounds.contains(&l.id) {
                    l.hidden = true;
                }
            }
            voices.background.media = None;
        }
        let texts: Vec<&str> = cap.words.iter().map(|w| w.text.as_str()).collect();
        (
            by_voice(project, bundle, &voices, &spans, &texts, most),
            ToldApartBy::Voice,
        )
    };
    let count = assigned.iter().flatten().max().map_or(0, |m| m + 1);
    let mut words = cap.words.clone();
    for (w, s) in words.iter_mut().zip(&assigned) {
        w.speaker = if count > 1 { *s } else { None };
    }
    let mut commands = vec![Command::SetLayerValue {
        layer: id.clone(),
        path: "words".into(),
        value: serde_json::to_value(&words)?,
    }];
    if count > 1 && cap.speakers.len() < count {
        let mut colors = cap.speakers.clone();
        while colors.len() < count {
            colors.push(match colors.len() {
                0 => cap.color.sample(motioon_model::Time::ZERO),
                n => {
                    let (r, g, b) = MORE[(n - 1) % MORE.len()];
                    Color::rgba(r, g, b, 1.0)
                }
            });
        }
        commands.push(Command::SetLayerValue {
            layer: id.clone(),
            path: "speakers".into(),
            value: serde_json::to_value(&colors)?,
        });
    }
    Ok(Speakers {
        commands,
        count: count.max(1),
        by,
    })
}

/// A speaker per word from the layer that rises most above its own median level while the
/// word is said; speakers numbered in the order they first speak.
fn by_layers(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    sounds: &[LayerId],
    spans: &[(f64, f64)],
    most: usize,
) -> Result<Vec<Option<usize>>> {
    let step = 0.05;
    let levels: Vec<crate::AudioLevels> = sounds
        .iter()
        .map(|l| crate::levels_for_layer(project, bundle, comp, l, Some(step)))
        .collect::<Result<_>>()?;
    let medians: Vec<f32> = levels
        .iter()
        .map(|l| {
            let mut d = l.db.clone();
            d.sort_by(f32::total_cmp);
            d.get(d.len() / 2).copied().unwrap_or(-90.0)
        })
        .collect();
    let mut order: Vec<usize> = Vec::new();
    Ok(spans
        .iter()
        .map(|&(a, b)| {
            let rise = |k: usize| -> f32 {
                let l = &levels[k];
                let (i, j) = (
                    ((a - l.start) / l.step).floor().max(0.0) as usize,
                    ((b - l.start) / l.step).ceil().max(0.0) as usize,
                );
                let part = l.db.get(i..j.min(l.db.len())).unwrap_or(&[]);
                if part.is_empty() {
                    return f32::MIN;
                }
                part.iter().sum::<f32>() / part.len() as f32 - medians[k]
            };
            let best = (0..levels.len()).max_by(|x, y| rise(*x).total_cmp(&rise(*y)))?;
            let n = match order.iter().position(|&k| k == best) {
                Some(n) => n,
                None if order.len() < most => {
                    order.push(best);
                    order.len() - 1
                }
                None => most - 1,
            };
            Some(n)
        })
        .collect())
}

/// A speaker per word from the sound of the voice (see `voiceprint.rs`): a model of each
/// speaker's voice, from the voiceprint of their phrases and their pitch.
fn by_voice(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    spans: &[(f64, f64)],
    texts: &[&str],
    most: usize,
) -> Vec<Option<usize>> {
    let mix = crate::Mixer::new(bundle).mix_all(project, comp);
    let mono: Vec<f32> = mix
        .chunks(2)
        .map(|c| (c[0] + c.get(1).copied().unwrap_or(0.0)) * 0.5)
        .collect();
    crate::voiceprint::speakers(&mono, crate::SAMPLE_RATE as f64, spans, texts, most)
}
