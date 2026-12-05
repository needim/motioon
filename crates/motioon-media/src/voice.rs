//! Speech from text: the system's voices (`say`, on this Mac, written as an AAC file) or an
//! ElevenLabs voice (`elevenlabs`, an MP3 with its words' times next to it). Either becomes
//! the project's audio like any imported sound (a voiceover).

use std::path::Path;

use anyhow::{Context, Result, bail};

#[derive(Clone, Debug, PartialEq)]
pub struct Voice {
    /// As `say -v` takes it: "Samantha", "Yelda (Turkish (Türkiye))".
    pub name: String,
    /// "en_US", "tr_TR".
    pub locale: String,
}

/// Voices made for fun (bells, robots, whispers): never picked for a language.
const NOVELTY: &[&str] = &[
    "Albert",
    "Bad News",
    "Bahh",
    "Bells",
    "Boing",
    "Bubbles",
    "Cellos",
    "Good News",
    "Jester",
    "Organ",
    "Superstar",
    "Trinoids",
    "Whisper",
    "Wobble",
    "Zarvox",
    "Fred",
    "Junior",
    "Ralph",
    "Kathy",
];

/// The voices installed, as `say -v ?` lists them (each once).
pub fn voices() -> Vec<Voice> {
    let Ok(out) = std::process::Command::new("say").args(["-v", "?"]).output() else {
        return Vec::new();
    };
    let mut voices: Vec<Voice> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        // "Yelda (Turkish (Türkiye)) tr_TR    # Merhaba, benim adım Yelda."
        let head = line.split('#').next().unwrap_or("").trim_end();
        let Some((name, locale)) = head.rsplit_once(char::is_whitespace) else {
            continue;
        };
        let voice = Voice {
            name: name.trim().to_string(),
            locale: locale.to_string(),
        };
        if !voice.name.is_empty() && !voices.contains(&voice) {
            voices.push(voice);
        }
    }
    voices
}

/// The best voice for a language ("tr", "en_GB", "en-US"): a Premium one, then an Enhanced
/// one, then any that is not a novelty.
pub fn voice_for(language: &str) -> Option<Voice> {
    let wanted = language.replace('-', "_").to_lowercase();
    let matches = |v: &Voice| {
        let locale = v.locale.to_lowercase();
        locale == wanted || locale.split('_').next() == Some(wanted.as_str())
    };
    let candidates: Vec<Voice> = voices()
        .into_iter()
        .filter(|v| matches(v) && !NOVELTY.contains(&v.name.as_str()))
        .collect();
    let rank = |v: &Voice| {
        if v.name.contains("Premium") {
            0
        } else if v.name.contains("Enhanced") {
            1
        } else {
            2
        }
    };
    candidates.into_iter().min_by_key(rank)
}

/// Speaks `text` into `out` (AAC in an .m4a file) with `voice` (the system's voice if
/// none) at `rate` words a minute (the voice's own pace if none).
pub fn speak(text: &str, voice: Option<&str>, rate: Option<u32>, out: &Path) -> Result<()> {
    if text.trim().is_empty() {
        bail!("there is no text to speak");
    }
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).context("no folder for the voiceover")?;
    }
    let mut cmd = std::process::Command::new("say");
    cmd.args(["--file-format=m4af", "--data-format=aac", "-o"])
        .arg(out);
    if let Some(v) = voice {
        cmd.args(["-v", v]);
    }
    if let Some(r) = rate {
        cmd.args(["-r", &r.clamp(80, 400).to_string()]);
    }
    let result = cmd
        .arg("--")
        .arg(text)
        .output()
        .context("`say` could not be run")?;
    if !result.status.success() || !out.is_file() {
        let why = String::from_utf8_lossy(&result.stderr).trim().to_string();
        bail!(
            "the voice could not speak the text{}",
            if why.is_empty() {
                String::new()
            } else {
                format!(": {why}")
            }
        );
    }
    Ok(())
}

/// What a voiceover says, and with which voice.
#[derive(Clone, Copy, Debug)]
pub enum Speech<'a> {
    /// A voice of this Mac (`say`, on device): by name, or the system's; words a minute.
    Mac {
        text: &'a str,
        voice: Option<&'a str>,
        rate: Option<u32>,
    },
    /// A voice of the person's ElevenLabs account, which gives the time of every word.
    ElevenLabs(&'a crate::elevenlabs::SpeechRequest),
}

/// A voiceover made: the commands that add it (its asset and an audio layer named
/// "Voiceover" at `start` on top of `comp`, one undo step), the layer's id and its length.
pub struct Voiceover {
    pub commands: Vec<motioon_model::Command>,
    pub layer: String,
    pub length: Option<motioon_model::Time>,
    /// How many words of the script came with their times (an ElevenLabs voice): captions
    /// made from the layer take them rather than recognizing the speech.
    pub timed_words: Option<usize>,
}

/// Speaks the text and imports it into the bundle as a voiceover in `comp`. An ElevenLabs
/// voice's word timings are written next to the audio in the bundle.
pub fn voiceover_commands(
    project: &motioon_model::Project,
    bundle: &Path,
    comp: &motioon_model::CompId,
    speech: Speech,
    start: motioon_model::Time,
) -> Result<Voiceover> {
    // Fitted to the main format, in the composition asked for, at `start`.
    let place = crate::Placement {
        comp,
        start,
        ..crate::Placement::main(project).context("the project has no format")?
    };
    let taken: Vec<motioon_model::AssetId> = project.assets.iter().map(|a| a.id.clone()).collect();
    // Spoken outside the bundle, so that importing copies it into assets/ (a file already
    // in the bundle would be used where it is).
    let dir = tempfile::Builder::new()
        .prefix("motioon-voiceover-")
        .tempdir()?;
    let (file, spoken) = match speech {
        Speech::Mac { text, voice, rate } => {
            let file = dir.path().join("voiceover.m4a");
            speak(text, voice, rate, &file)?;
            (file, None)
        }
        Speech::ElevenLabs(request) => {
            let file = dir.path().join("voiceover.mp3");
            let spoken = crate::elevenlabs::speak(request, &file)?;
            (file, Some(spoken))
        }
    };
    let asset = crate::import_file(bundle, &file, &taken)?;
    if let Some(spoken) = &spoken {
        crate::elevenlabs::write_spoken_words(&bundle.join(&asset.path), spoken)?;
    }
    let length = asset.duration;
    let (mut commands, layer) = crate::add_asset_commands(project, asset, Some(place));
    let layer = layer.context("the spoken file could not be used")?;
    for c in &mut commands {
        if let motioon_model::Command::AddLayer { layer, .. } = c {
            layer.name = "Voiceover".into();
        }
    }
    Ok(Voiceover {
        commands,
        layer: layer.0,
        length,
        timed_words: spoken.map(|s| s.words.len()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_voices_are_listed_and_one_is_picked_for_a_language() {
        let all = voices();
        assert!(!all.is_empty(), "no voices");
        let en = voice_for("en").expect("an English voice");
        assert!(en.locale.starts_with("en"), "{en:?}");
        assert!(!NOVELTY.contains(&en.name.as_str()), "{en:?}");
        assert!(voice_for("xx").is_none());
    }

    #[test]
    fn text_is_spoken_into_a_file() {
        let out = std::env::temp_dir().join(format!("motioon-voice-{}.m4a", std::process::id()));
        let voice = voice_for("en").map(|v| v.name);
        speak("Hello from motioon.", voice.as_deref(), Some(200), &out).unwrap();
        let pcm = crate::audio::decode_audio(&out).unwrap();
        assert!(
            pcm.duration() > 0.5 && pcm.duration() < 5.0,
            "{}",
            pcm.duration()
        );
        let _ = std::fs::remove_file(out);
    }
}
