//! Generates a captions layer from the speech of an audio/video layer (shared by the editor, CLI and MCP).

use std::path::Path;

use anyhow::{Context, Result, bail};
use motioon_model::{
    CaptionStyle, CaptionWord, CaptionsLayer, Composition, Format, HAlign, Layer, LayerId,
    LayerKind, Layout, LayoutArea, Project, Property, Time, VAlign, Vec2,
};

use crate::speech::{SpokenWord, Transcript, transcribe};

#[derive(Clone, Debug, Default)]
pub struct CaptionOptions {
    /// "tr-TR", "en-US"... If absent, the system language.
    pub locale: Option<String>,
    /// Hard-to-recognize proper names (brand, product).
    pub hints: Vec<String>,
    pub style: CaptionStyle,
}

/// Transcribes the speech of the `source` layer (audio or video with audio) and returns a
/// captions layer that starts at the same time and sits at the bottom of the format's safe area.
pub fn captions_for_layer(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    source: &LayerId,
    format: &Format,
    options: &CaptionOptions,
    new_id: &str,
) -> Result<Layer> {
    let layer = comp
        .layer(source)
        .with_context(|| format!("no layer '{source}'"))?;
    let Some(clip) = layer.clip() else {
        bail!("'{source}' is not an audio or video layer");
    };
    let (asset_id, trim_in) = (clip.asset, clip.trim_in);
    let asset = project
        .asset(asset_id)
        .with_context(|| format!("no asset '{asset_id}'"))?;
    if !asset.has_sound() {
        bail!("layer '{source}' has no audio");
    }
    // A voice made here with its script's times (ElevenLabs) needs no recognition: its
    // words are the script as written, timed exactly.
    let audio = bundle.join(&asset.path);
    let transcript = match crate::elevenlabs::spoken_words(&audio) {
        Some(spoken) => scripted(spoken, options),
        None => transcribe(&audio, options.locale.as_deref(), &options.hints)?,
    };

    // Convert source time to layer time (through the layer's speed); drop words that were
    // trimmed or come after the layer ends.
    let visible = layer.duration;
    let map = clip.speed_map(visible.map_or(600.0, |v| v.as_secs_f64()));
    let local = |src: f64| clip.local_time(&map, src);
    let words: Vec<CaptionWord> = transcript
        .words
        .iter()
        .filter_map(|w| {
            if w.start - trim_in.as_secs_f64() < -0.05 {
                return None;
            }
            let t = Time::from_secs_f64(local(w.start)?);
            let end = Time::from_secs_f64(
                local(w.start + w.duration).unwrap_or(t.as_secs_f64() + w.duration),
            );
            if visible.is_some_and(|v| t >= v) {
                return None;
            }
            Some((
                t.max(Time::ZERO),
                Time(end.0 - t.0).max(Time::from_millis(10)),
                w,
            ))
        })
        .flat_map(|(t, d, w)| split_word(&w.text, t, d))
        .collect();
    if words.is_empty() {
        bail!("no speech found in layer '{source}'");
    }

    let captions = CaptionsLayer {
        words,
        language: Some(transcript.language),
        ..CaptionsLayer::for_format(format, options.style)
    };
    Ok(placed(captions, new_id, layer.start))
}

/// The transcript of a voice spoken from a script: its words as written, with the times the
/// voice gave them.
fn scripted(spoken: crate::elevenlabs::Spoken, options: &CaptionOptions) -> Transcript {
    Transcript {
        language: spoken
            .language
            .or_else(|| options.locale.clone())
            .unwrap_or_else(|| "en".into()),
        words: spoken
            .words
            .into_iter()
            .map(|w| SpokenWord {
                text: w.text,
                start: w.start,
                duration: w.duration,
                confidence: 1.0,
            })
            .collect(),
    }
}

/// The one layer heard in `comp` when that is all its sound (no other layer, no background,
/// no precomp is heard): captions of the whole sound are captions of that layer.
fn only_heard_layer(project: &Project, comp: &Composition) -> Option<LayerId> {
    let mut heard = comp
        .layers
        .iter()
        .filter(|l| l.clip().is_some_and(|c| c.has_sound(project)));
    let layer = heard.next()?;
    if heard.next().is_some() {
        return None;
    }
    let mut rest = comp.clone();
    rest.layers.retain(|l| l.id != layer.id);
    (!project.has_sound(&rest)).then(|| layer.id.clone())
}

/// Captions from all the sound of a composition (every audio layer and video with sound,
/// with their volumes, as the export mixes them): the mix is written to a temporary file in
/// the bundle and transcribed once. The layer starts at 0 and lasts as long as the speech.
pub fn captions_for_composition(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    format: &Format,
    options: &CaptionOptions,
    new_id: &str,
) -> Result<Layer> {
    if !project.has_sound(comp) {
        bail!("the composition has no sound to make captions from");
    }
    // All of it one voice spoken from a script: its own word times, not recognition.
    if let Some(layer) = only_heard_layer(project, comp)
        && let Some(clip) = comp.layer(&layer).and_then(|l| l.clip())
        && let Some(asset) = project.asset(clip.asset)
        && crate::elevenlabs::spoken_words(&bundle.join(&asset.path)).is_some()
    {
        let mut captions =
            captions_for_layer(project, bundle, comp, &layer, format, options, new_id)?;
        // Timed in the composition, as captions of all the sound are.
        let start = captions.start;
        if let LayerKind::Captions(c) = &mut captions.kind {
            for w in &mut c.words {
                w.t = w.t + start;
            }
        }
        captions.duration = captions.duration.map(|d| d + start);
        captions.start = Time::ZERO;
        return Ok(captions);
    }
    let mix = crate::mixer::Mixer::new(bundle).mix_all(project, comp);
    let dir = bundle.join(motioon_model::bundle::CACHE_DIR);
    std::fs::create_dir_all(&dir).context("no folder for the mix")?;
    // A file of its own: two caption runs on the same project may overlap.
    let file = tempfile::Builder::new()
        .prefix("captions-mix-")
        .suffix(".wav")
        .tempfile_in(&dir)
        .context("no file for the mix")?;
    write_mono_wav(file.path(), &mix).context("the mix could not be written")?;
    let transcript = transcribe(file.path(), options.locale.as_deref(), &options.hints)?;
    let words: Vec<CaptionWord> = transcript
        .words
        .iter()
        .filter(|w| Time::from_secs_f64(w.start).rounded_to_ms() < comp.duration)
        .flat_map(|w| {
            split_word(
                &w.text,
                Time::from_secs_f64(w.start).rounded_to_ms(),
                Time::from_secs_f64(w.duration).rounded_to_ms(),
            )
        })
        .collect();
    if words.is_empty() {
        bail!("no speech found in the composition's sound");
    }
    let captions = CaptionsLayer {
        words,
        language: Some(transcript.language),
        ..CaptionsLayer::for_format(format, options.style)
    };
    Ok(placed(captions, new_id, Time::ZERO))
}

/// Writes interleaved stereo float samples as a 16-bit mono WAV at the mixer's rate (what
/// speech recognition needs, a quarter of the size).
pub(crate) fn write_mono_wav(path: &Path, stereo: &[f32]) -> std::io::Result<()> {
    use std::io::Write;
    let rate = crate::audio::SAMPLE_RATE;
    let samples: Vec<i16> = stereo
        .chunks(crate::audio::CHANNELS as usize)
        .map(|f| {
            let v = f.iter().sum::<f32>() / f.len() as f32;
            (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16
        })
        .collect();
    let data = (samples.len() * 2) as u32;
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    out.write_all(b"RIFF")?;
    out.write_all(&(36 + data).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16u32.to_le_bytes())?;
    out.write_all(&1u16.to_le_bytes())?; // PCM
    out.write_all(&1u16.to_le_bytes())?; // mono
    out.write_all(&rate.to_le_bytes())?;
    out.write_all(&(rate * 2).to_le_bytes())?;
    out.write_all(&2u16.to_le_bytes())?;
    out.write_all(&16u16.to_le_bytes())?;
    out.write_all(b"data")?;
    out.write_all(&data.to_le_bytes())?;
    for s in samples {
        out.write_all(&s.to_le_bytes())?;
    }
    out.flush()
}

/// Captions from an .srt file: one line per block, with its times and line breaks, at the
/// bottom of the format's safe area, starting at `start` (the file's times count from there).
/// A file with any bad block is refused as a whole, naming its line and block.
pub fn captions_from_srt(text: &str, format: &Format, new_id: &str, start: Time) -> Result<Layer> {
    let cues = motioon_model::srt::parse(text)?;
    let captions = CaptionsLayer {
        cues,
        ..CaptionsLayer::for_format(format, CaptionStyle::default())
    };
    let mut layer = placed(captions, new_id, start);
    layer.name = "Subtitles".into();
    Ok(layer)
}

/// A layer for the captions, as long as they last, at the bottom of the safe area so the
/// text grows upwards.
fn placed(captions: CaptionsLayer, new_id: &str, start: Time) -> Layer {
    let size = captions.placement_size();
    let duration = captions.end();
    let mut out = Layer::new("Captions", LayerKind::Captions(captions));
    out.id = new_id.into();
    out.start = start;
    out.duration = Some(duration);
    out.layout = Some(Layout {
        h: HAlign::Center,
        v: VAlign::Bottom,
        area: LayoutArea::Safe,
    });
    out.transform.anchor = Property::Static(Vec2::new(0.5, 1.0));
    out.transform.position = Property::Static(Vec2::new(0.0, -(size * 0.6).round()));
    out
}

/// The recognizer sometimes returns several words as one piece ("motive ile"): splits it into
/// separate words, dividing the duration by character count.
fn split_word(text: &str, t: Time, d: Time) -> Vec<CaptionWord> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    let total: usize = parts.iter().map(|p| p.chars().count().max(1)).sum();
    let mut at = 0.0;
    parts
        .iter()
        .map(|p| {
            let share = d.as_secs_f64() * p.chars().count().max(1) as f64 / total.max(1) as f64;
            let w = CaptionWord {
                text: p.to_string(),
                t: t + Time::from_secs_f64(at).rounded_to_ms(),
                d: Time::from_secs_f64(share).rounded_to_ms(),
                emoji: None,
                speaker: None,
            };
            at += share;
            w
        })
        .collect()
}
