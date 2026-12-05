//! Tightening a voice: the silences (from how loud it is) and filler words ("um", "eee",
//! from a transcript) of an audio or video layer, cut out with the gaps closed, as one edit.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use motioon_model::{Command, Composition, LayerId, LayerKind, Project, Time, layer_ops};

/// What to cut.
#[derive(Clone, Debug)]
pub struct TightenOptions {
    pub silences: bool,
    /// The shortest pause that is cut (seconds).
    pub min_silence: f64,
    /// Below this a slice is silence (dBFS); `None`: from the voice's own loudness.
    pub threshold_db: Option<f32>,
    /// Kept of each pause on both sides, so words are not clipped (seconds).
    pub padding: f64,
    pub fillers: bool,
    /// More words to cut (lower case, as spoken: "like", "you know").
    pub words: Vec<String>,
    /// The spoken language for the transcript ("tr-TR"); `None`: the user's.
    pub locale: Option<String>,
}

impl Default for TightenOptions {
    fn default() -> Self {
        Self {
            silences: true,
            min_silence: 0.5,
            threshold_db: None,
            padding: 0.15,
            fillers: false,
            words: Vec::new(),
            locale: None,
        }
    }
}

/// A tightened layer: the commands (one undo step) and what was cut.
#[derive(Debug)]
pub struct Tightened {
    pub commands: Vec<Command>,
    pub silences: usize,
    /// The filler words cut, in order.
    pub fillers: Vec<String>,
    /// How much shorter the composition is.
    pub taken: Time,
    /// Every pause heard, 0.1 s or longer, cut or not (start, end in composition seconds):
    /// what to say when none was long enough.
    pub pauses: Vec<(f64, f64)>,
}

/// Sounds that are only hesitations, in English and Turkish. Words that are fillers only
/// sometimes ("like", "şey", "yani") are cut when asked for by `words`.
const FILLERS: &[&str] = &[
    "um", "umm", "uh", "uhh", "uhm", "erm", "er", "hmm", "mm", "ah", "ahh", "eh", "ehm", "ıı",
    "ee", "ıh",
];

/// Whether a word of a transcript is a filler: one of `FILLERS` or of `extra`, or one letter
/// drawn out ("ııııı", "mmmm").
pub fn is_filler(word: &str, extra: &[String]) -> bool {
    let w: String = word
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '\'')
        .collect::<String>()
        .to_lowercase();
    if w.is_empty() {
        return false;
    }
    let mut chars = w.chars();
    let first = chars.next().expect("not empty");
    let drawn_out =
        w.chars().count() >= 3 && chars.all(|c| c == first) && "aeıioumh".contains(first);
    FILLERS.contains(&w.as_str()) || drawn_out || extra.iter().any(|e| e.trim().to_lowercase() == w)
}

/// The pauses of a level series: runs below `threshold` at least `min_len` long, as
/// (start, end) in composition seconds.
pub fn quiet_runs(levels: &crate::AudioLevels, threshold: f32, min_len: f64) -> Vec<(f64, f64)> {
    let mut runs = Vec::new();
    let mut from: Option<usize> = None;
    for i in 0..=levels.db.len() {
        let quiet = levels.db.get(i).is_some_and(|&d| d < threshold);
        match (quiet, from) {
            (true, None) => from = Some(i),
            (false, Some(a)) => {
                let (s, e) = (
                    levels.start + a as f64 * levels.step,
                    levels.start + i as f64 * levels.step,
                );
                if e - s >= min_len {
                    runs.push((s, e));
                }
                from = None;
            }
            _ => {}
        }
    }
    runs
}

/// Where silence starts for this voice: well under its usual loudness, never above -30 or
/// under -60 dBFS.
fn threshold_for(levels: &crate::AudioLevels) -> f32 {
    let mut loud: Vec<f32> = levels.db.iter().copied().filter(|d| *d > -80.0).collect();
    if loud.is_empty() {
        return -45.0;
    }
    loud.sort_by(f32::total_cmp);
    let voiced = loud[(loud.len() as f64 * 0.8) as usize % loud.len()];
    (voiced - 24.0).clamp(-60.0, -30.0)
}

/// Finds what to cut in the layer and returns the edit that cuts it.
pub fn tighten_commands(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    layer: &LayerId,
    options: &TightenOptions,
) -> Result<Tightened> {
    let l = comp
        .layer(layer)
        .with_context(|| format!("no layer '{layer}'"))?;
    if !matches!(l.kind, LayerKind::Audio(_) | LayerKind::Video(_)) {
        return Err(anyhow!("'{layer}' is not an audio or video layer"));
    }
    let mut ranges: Vec<(Time, Time)> = Vec::new();
    let mut silences = 0;
    let mut pauses = Vec::new();
    if options.silences {
        let levels = crate::levels_for_layer(project, bundle, comp, layer, Some(0.02))?;
        let threshold = options
            .threshold_db
            .unwrap_or_else(|| threshold_for(&levels));
        let pad = options.padding.max(0.0);
        pauses = quiet_runs(&levels, threshold, 0.1);
        for (s, e) in quiet_runs(&levels, threshold, options.min_silence.max(0.1)) {
            // A pause at the very start or end has nothing to keep on its outer side.
            let a = if s <= levels.start + 1e-6 { s } else { s + pad };
            let b = if e >= levels.start + levels.db.len() as f64 * levels.step - 1e-6 {
                e
            } else {
                e - pad
            };
            if b - a > 0.05 {
                ranges.push((Time::from_secs_f64(a), Time::from_secs_f64(b)));
                silences += 1;
            }
        }
    }
    let mut fillers = Vec::new();
    if options.fillers || !options.words.is_empty() {
        let format = project
            .formats
            .first()
            .context("the project has no format")?;
        let caption_options = crate::CaptionOptions {
            locale: options.locale.clone(),
            hints: Vec::new(),
            style: Default::default(),
        };
        let captions = crate::captions_for_layer(
            project,
            bundle,
            comp,
            layer,
            format,
            &caption_options,
            "transcript",
        )?;
        if let LayerKind::Captions(c) = &captions.kind {
            let extra: Vec<String> = if options.fillers {
                options.words.clone()
            } else {
                Vec::new()
            };
            for w in &c.words {
                let asked = options.words.iter().any(|x| {
                    x.trim()
                        .eq_ignore_ascii_case(w.text.trim_matches(|c: char| !c.is_alphanumeric()))
                });
                if asked || (options.fillers && is_filler(&w.text, &extra)) {
                    let a = captions.start + w.t - Time::from_secs_f64(0.03);
                    let b = captions.start + w.t + w.d + Time::from_secs_f64(0.03);
                    ranges.push((a, b));
                    fillers.push(w.text.clone());
                }
            }
        }
    }
    if ranges.is_empty() {
        return Ok(Tightened {
            commands: Vec::new(),
            silences: 0,
            fillers,
            taken: Time::ZERO,
            pauses,
        });
    }
    let (edit, taken) =
        layer_ops::cut_ranges(project, layer, &ranges).map_err(anyhow::Error::msg)?;
    Ok(Tightened {
        commands: edit.commands,
        silences,
        fillers,
        taken,
        pauses,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hesitations_are_told_from_words() {
        for w in ["um", "Uh,", "ııııı", "Mmmm", "eee", "hmm"] {
            assert!(is_filler(w, &[]), "{w}");
        }
        for w in ["I", "me", "he", "aaron", "şey", "bread", "oh"] {
            assert!(!is_filler(w, &[]), "{w}");
        }
        assert!(is_filler("like", &["like".into()]));
    }

    #[test]
    fn pauses_are_found_in_the_levels() {
        let db = [
            vec![-20.0f32; 10],
            vec![-70.0; 30],
            vec![-20.0; 10],
            vec![-70.0; 5],
            vec![-20.0; 5],
        ]
        .concat();
        let levels = crate::AudioLevels {
            start: 1.0,
            step: 0.02,
            db,
            peak_db: -10.0,
        };
        let runs = quiet_runs(&levels, -45.0, 0.5);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert!(
            (runs[0].0 - 1.2).abs() < 1e-9 && (runs[0].1 - 1.8).abs() < 1e-9,
            "{runs:?}"
        );
        assert!((threshold_for(&levels) - -44.0).abs() < 1e-6);
    }
}
