use std::path::PathBuf;

/// Real speech recognition: requires permission and a downloaded Turkish model, so it
/// runs with `MOTIOON_SPEECH_TEST=1`.
#[test]
fn transcribes_turkish_voice_with_word_timings() {
    if std::env::var("MOTIOON_SPEECH_TEST").is_err() {
        eprintln!("skipped (run with MOTIOON_SPEECH_TEST=1)");
        return;
    }
    motioon_media::become_responsible_process();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/voice.m4a");
    let t = motioon_media::transcribe(&path, Some("tr-TR"), &["motioon".into()]).unwrap();
    assert_eq!(t.language, "tr-TR");
    let words = t.words;
    for w in &words {
        println!(
            "{:6.2} {:5.2} {:.2} {}",
            w.start, w.duration, w.confidence, w.text
        );
    }
    assert!(words.len() > 5);
    assert!(words.windows(2).all(|w| w[0].start <= w[1].start));
}

/// Two people, one after the other (two voices of this Mac with a pause between): the
/// recognizer starts again at the second and gives only it as its final result, so the first
/// is transcribed on its own. Both are heard.
#[test]
fn both_speakers_of_a_dialogue_are_transcribed() {
    if std::env::var("MOTIOON_SPEECH_TEST").is_err() {
        eprintln!("skipped (run with MOTIOON_SPEECH_TEST=1)");
        return;
    }
    motioon_media::become_responsible_process();
    let dir = std::env::temp_dir().join(format!("motioon-dialogue-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The best English voice, and a plain one of another person.
    let a = motioon_media::voice_for("en_US").expect("an English voice");
    let all = motioon_media::voices();
    let b = ["Samantha", "Daniel", "Karen", "Moira", "Rishi", "Tessa"]
        .iter()
        .find_map(|name| all.iter().find(|v| v.name == *name && v.name != a.name))
        .cloned()
        .unwrap_or_else(|| a.clone());
    let (a, b) = (&a, &b);
    let say = |text: &str, voice: &motioon_media::Voice, file: &str| {
        let path = dir.join(file);
        motioon_media::speak(text, Some(&voice.name), Some(170), &path).unwrap();
        motioon_media::decode_audio(&path).unwrap().samples
    };
    let mut both = say(
        "Good morning, what brings you to the studio today?",
        a,
        "a.m4a",
    );
    both.extend(std::iter::repeat_n(0.0f32, 48_000 * 2 * 2));
    both.extend(say("Thanks for having me, I make short films.", b, "b.m4a"));
    // Stereo 48 kHz as 16-bit mono WAV.
    let mono: Vec<i16> = both
        .chunks(2)
        .map(|c| ((c[0] + c[1]) * 0.5 * 32767.0) as i16)
        .collect();
    let data = (mono.len() * 2) as u32;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&[1, 0, 1, 0]);
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&96_000u32.to_le_bytes());
    wav.extend_from_slice(&[2, 0, 16, 0]);
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for s in mono {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    let file = dir.join("dialogue.wav");
    std::fs::write(&file, wav).unwrap();
    let t = motioon_media::transcribe(&file, Some("en-US"), &[]).unwrap();
    let text = t
        .words
        .iter()
        .map(|w| w.text.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(text.contains("morning") && text.contains("films"), "{text}");
    assert!(
        t.words.windows(2).all(|w| w[0].start <= w[1].start),
        "in order"
    );
}
