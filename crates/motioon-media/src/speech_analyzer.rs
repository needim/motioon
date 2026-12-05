//! SpeechAnalyzer (macOS 26 and later) through a small Swift program the library carries in
//! itself (`speech_analyzer.swift`, compiled by `build.rs`): the API is Swift only. It hears
//! a whole dialogue in one pass and fillers like "um", needs no permission, and downloads a
//! language's model the first time. Languages it cannot do here (Turkish, for one) are left
//! to SFSpeechRecognizer.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::speech::{SpokenWord, Transcript};

static PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/motioon-speech"));

#[derive(serde::Deserialize)]
struct Out {
    language: String,
    words: Vec<OutWord>,
}

#[derive(serde::Deserialize)]
struct OutWord {
    text: String,
    start: f64,
    duration: f64,
    confidence: f64,
}

/// The program on disk, written there the first time (named for its contents, so a newer
/// build writes its own).
fn program() -> Result<Option<PathBuf>> {
    if PROGRAM.is_empty() {
        return Ok(None);
    }
    // FNV-1a: stable across builds and Rust versions.
    let hash = PROGRAM.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    });
    let path = std::env::temp_dir().join(format!("motioon-speech-{hash:016x}"));
    if !path.is_file() {
        use std::os::unix::fs::PermissionsExt;
        let partial = path.with_extension(format!("{}", std::process::id()));
        std::fs::write(&partial, PROGRAM).context("could not write the speech program")?;
        std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&partial, &path)?;
    }
    Ok(Some(path))
}

/// The transcript of `path` in `locale` (`None`: the user's language). `Ok(None)` when
/// SpeechAnalyzer is not there or cannot do the language.
pub(crate) fn transcribe(
    path: &Path,
    locale: Option<&str>,
    hints: &[String],
) -> Result<Option<Transcript>> {
    let Some(program) = program()? else {
        return Ok(None);
    };
    let out = Command::new(program)
        .arg(path)
        .arg(locale.unwrap_or(""))
        .args(hints)
        .output()
        .context("could not run the speech program")?;
    match out.status.code() {
        Some(0) => {}
        Some(3) => return Ok(None),
        _ => bail!(
            "speech recognition failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
    let parsed: Out = serde_json::from_slice(&out.stdout)
        .context("the speech program's answer could not be read")?;
    Ok(Some(Transcript {
        language: parsed.language,
        words: parsed
            .words
            .into_iter()
            .map(|w| SpokenWord {
                text: w.text,
                start: w.start,
                duration: w.duration,
                confidence: w.confidence as f32,
            })
            .collect(),
    }))
}
