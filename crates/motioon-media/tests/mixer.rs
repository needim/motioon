use std::path::PathBuf;

use motioon_media::{Mixer, SAMPLE_RATE, decode_audio, peaks};
use motioon_model::Project;
use serde_json::json;

fn bundle() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon")
}

fn project(layers: serde_json::Value, extra_comps: serde_json::Value) -> Project {
    let mut comps = vec![json!({"id": "main", "duration": "4s", "layers": layers})];
    comps.extend(extra_comps.as_array().cloned().unwrap_or_default());
    let p: Project = serde_json::from_value(json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "formats": [{"id": "f", "width": 100, "height": 100}],
        "assets": [{"id": "beat", "path": "assets/beat.m4a", "kind": "audio", "duration": "8s"}],
        "main": "main",
        "compositions": comps
    }))
    .unwrap();
    assert!(
        p.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        p.validate(motioon_model::Brand::empty())
    );
    p
}

fn peak(buf: &[f32], from_s: f64, to_s: f64) -> f32 {
    let (a, b) = (
        (from_s * SAMPLE_RATE as f64) as usize * 2,
        (to_s * SAMPLE_RATE as f64) as usize * 2,
    );
    buf[a..b.min(buf.len())]
        .iter()
        .fold(0.0f32, |m, s| m.max(s.abs()))
}

#[test]
fn places_sources_on_the_timeline_with_volume() {
    let source = decode_audio(&bundle().join("assets/beat.m4a")).unwrap();
    let src_peak = peak(&source.samples, 0.0, 4.0);

    let p = project(
        json!([{"id": "m", "kind": "audio", "asset": "beat", "start": "1s", "volume": 0.5}]),
        json!([]),
    );
    let comp = p.main_composition().unwrap();
    let mut mixer = Mixer::new(bundle());
    let out = mixer.mix_all(&p, comp);
    assert_eq!(out.len(), 4 * SAMPLE_RATE as usize * 2);
    assert_eq!(peak(&out, 0.0, 0.99), 0.0, "silent before the layer starts");
    let p1 = peak(&out, 1.0, 4.0);
    assert!(
        (p1 - src_peak * 0.5).abs() < 0.05,
        "{p1} vs {}",
        src_peak * 0.5
    );
}

#[test]
fn a_trimmed_looping_sound_wraps_to_its_start_under_a_volume_fade() {
    // trim_in 7.5 s + loop: after 0.5 s the source wraps to the start, there must still be sound.
    let p = project(
        json!([{"id": "m", "kind": "audio", "asset": "beat", "trim_in": "7.5s", "loop": true,
                "volume": {"keyframes": [{"t": "0s", "v": 0}, {"t": "2s", "v": 1}]}}]),
        json!([]),
    );
    let mut mixer = Mixer::new(bundle());
    let out = mixer.mix_all(&p, p.main_composition().unwrap());
    assert!(
        peak(&out, 0.0, 0.05) < 0.05,
        "near silent at the start of the fade-in"
    );
    assert!(
        peak(&out, 3.0, 4.0) > 0.3,
        "audio continues thanks to looping"
    );
}

#[test]
fn precomp_audio_is_offset_by_the_precomp_layer() {
    let p = project(
        json!([{"id": "pc", "kind": "precomp", "comp": "sound", "start": "2s"}]),
        json!([{"id": "sound", "duration": "4s", "layers": [{"id": "m", "kind": "audio", "asset": "beat"}]}]),
    );
    let mut mixer = Mixer::new(bundle());
    let out = mixer.mix_all(&p, p.main_composition().unwrap());
    assert_eq!(peak(&out, 0.0, 1.99), 0.0);
    assert!(peak(&out, 2.0, 4.0) > 0.3);
    assert!(p.has_sound(p.main_composition().unwrap()));
}

#[test]
fn a_waveform_s_peaks_show_where_the_beats_are() {
    let source = decode_audio(&bundle().join("assets/beat.m4a")).unwrap();
    let w = peaks(&source, 0, 2 * SAMPLE_RATE as i64, 8);
    assert_eq!(w.len(), 8);
    // 120 BPM: a kick every 0.5 s (2 chunks); kick chunks are louder.
    assert!(w[2] > w[1] * 1.5, "{w:?}");
}

#[test]
fn the_beat_fixture_reads_as_120_bpm_and_speech_as_without_rhythm() {
    let pcm = decode_audio(&bundle().join("assets/beat.m4a")).unwrap();
    let a = motioon_media::analyze_beats(&pcm);
    println!("tempo {} beats {:?}", a.tempo, a.beats);
    assert_eq!(a.tempo, 120.0);
    // Beats are 0.5 s apart and land on the kicks (0, 0.5, 1...).
    for b in &a.beats {
        assert!((b - (b * 2.0).round() / 2.0).abs() < 0.04, "{b}");
    }
    assert!(a.beats.len() >= 14, "{}", a.beats.len());
    assert!(a.is_rhythmic());
    // Speech: no distinct rhythm.
    let voice = decode_audio(&bundle().join("assets/voice.m4a")).unwrap();
    assert!(!motioon_media::analyze_beats(&voice).is_rhythmic());
}

#[test]
fn fade_in_and_fade_out_shape_the_sound() {
    // The same layer with and without fades: 0.5 s to 3.5 s of the composition.
    let layer = |fades: serde_json::Value| {
        let mut l = json!({"id": "m", "kind": "audio", "asset": "beat",
                           "start": "0.5s", "duration": "3s"});
        for (k, v) in fades.as_object().unwrap() {
            l[k.as_str()] = v.clone();
        }
        project(json!([l]), json!([]))
    };
    let mix = |p: &Project| Mixer::new(bundle()).mix_all(p, p.main_composition().unwrap());
    let plain = mix(&layer(json!({})));
    let faded = mix(&layer(json!({"fade_in": "1s", "fade_out": "1s"})));

    // Rising at the start: next to nothing right after it starts, most of the way up in
    // the middle of the fade (the curve is quick at first).
    assert!(
        peak(&faded, 0.5, 0.52) < 0.05,
        "{}",
        peak(&faded, 0.5, 0.52)
    );
    let half = peak(&faded, 0.9, 1.1) / peak(&plain, 0.9, 1.1).max(1e-6);
    assert!((0.5..0.9).contains(&half), "{half}");
    // Untouched between the fades.
    assert_eq!(peak(&faded, 1.6, 2.4), peak(&plain, 1.6, 2.4));
    // Falling to nothing at the layer's end.
    let half = peak(&faded, 2.9, 3.1) / peak(&plain, 2.9, 3.1).max(1e-6);
    assert!((0.5..0.9).contains(&half), "{half}");
    assert!(
        peak(&faded, 3.48, 3.5) < 0.05,
        "{}",
        peak(&faded, 3.48, 3.5)
    );

    // Written only when set, and read back.
    let p = layer(json!({"fade_in": "1s"}));
    let json = serde_json::to_value(&p).unwrap();
    let l = &json["compositions"][0]["layers"][0];
    assert_eq!(l["fade_in"], "1s");
    assert!(l.get("fade_out").is_none(), "{l}");
    let again: Project = serde_json::from_value(json).unwrap();
    assert_eq!(again, p);

    // The defaults are sine-shaped: half way through either fade the level is about 0.71.
    use motioon_model::{Easing, fade_gain, fade_in_ease, fade_out_ease};
    let (ease_in, ease_out) = (fade_in_ease(), fade_out_ease());
    let gain = |at: f64, e_in: &Easing, e_out: &Easing| fade_gain(at, 3.0, 1.0, 1.0, e_in, e_out);
    assert!((gain(0.5, &ease_in, &ease_out) - 0.707).abs() < 0.02);
    assert!((gain(2.5, &ease_in, &ease_out) - 0.707).abs() < 0.02);
    assert_eq!(
        (
            gain(0.0, &ease_in, &ease_out),
            gain(3.0, &ease_in, &ease_out)
        ),
        (0.0, 0.0)
    );
    assert_eq!(gain(1.5, &ease_in, &ease_out), 1.0);
    assert_eq!(fade_gain(1.5, 3.0, 0.0, 0.0, &ease_in, &ease_out), 1.0);
    // Each fade has its own easing, as between two keyframes: linear in, held out (full
    // until the very end).
    assert_eq!(gain(0.5, &Easing::Linear, &Easing::Hold), 0.5);
    assert_eq!(gain(2.9, &Easing::Linear, &Easing::Hold), 1.0);
    assert_eq!(gain(2.5, &Easing::Hold, &Easing::Linear), 0.5);

    // The easings are part of the layer, written only when they are not the defaults, and
    // the mix follows them: a fade in that starts slowly is quieter half way.
    let slow = layer(json!({"fade_in": "1s", "fade_in_ease": "easeInCubic"}));
    let written = serde_json::to_value(&slow).unwrap();
    let l = &written["compositions"][0]["layers"][0];
    assert_eq!(l["fade_in_ease"], "easeInCubic");
    assert!(l.get("fade_out_ease").is_none(), "{l}");
    let smooth = layer(json!({"fade_in": "1s"}));
    assert!(peak(&mix(&slow), 0.9, 1.1) < peak(&mix(&smooth), 0.9, 1.1) * 0.5);
}

#[test]
fn a_faster_sound_plays_more_of_its_source_and_ends_sooner() {
    let source = decode_audio(&bundle().join("assets/beat.m4a")).unwrap();
    // Twice as fast: one second in, the mix is at the source's second two.
    let p = project(
        json!([{"id": "m", "kind": "audio", "asset": "beat", "speed": 2}]),
        json!([]),
    );
    let out = Mixer::new(bundle()).mix_all(&p, p.main_composition().unwrap());
    let at = |buf: &[f32], s: f64| buf[(s * SAMPLE_RATE as f64) as usize * 2];
    for s in [0.5, 1.0, 1.7] {
        assert!(
            (at(&out, s) - at(&source.samples, s * 2.0)).abs() < 1e-4,
            "at {s}s"
        );
    }
    // Four times as fast: the 8 s source is over after 2 s.
    let p = project(
        json!([{"id": "m", "kind": "audio", "asset": "beat", "speed": 4}]),
        json!([]),
    );
    let out = Mixer::new(bundle()).mix_all(&p, p.main_composition().unwrap());
    assert!(peak(&out, 0.0, 1.9) > 0.3);
    assert_eq!(
        peak(&out, 2.05, 4.0),
        0.0,
        "silent once the source has run out"
    );
}

#[test]
fn a_precomp_played_faster_or_looped_plays_its_sound_the_same_way() {
    let source = decode_audio(&bundle().join("assets/beat.m4a")).unwrap();
    let at = |buf: &[f32], s: f64| buf[(s * SAMPLE_RATE as f64) as usize * 2];
    let inner = |duration: &str| {
        json!([{"id": "inner", "duration": duration, "layers": [
        {"id": "m", "kind": "audio", "asset": "beat"}]}])
    };
    // Twice as fast: one second in, the sound is two seconds into the source.
    let p = project(
        json!([{"id": "pc", "kind": "precomp", "comp": "inner", "speed": 2}]),
        inner("8s"),
    );
    let out = Mixer::new(bundle()).mix_all(&p, p.main_composition().unwrap());
    for s in [0.5, 1.0, 1.7] {
        assert!(
            (at(&out, s) - at(&source.samples, s * 2.0)).abs() < 1e-4,
            "faster, at {s}s"
        );
    }
    // A one second composition looped: at 2.5 s it is half a second into it again.
    let p = project(
        json!([{"id": "pc", "kind": "precomp", "comp": "inner", "loop": true}]),
        inner("1s"),
    );
    let out = Mixer::new(bundle()).mix_all(&p, p.main_composition().unwrap());
    for s in [0.3, 1.3, 2.5, 3.9] {
        assert!(
            (at(&out, s) - at(&source.samples, s % 1.0)).abs() < 1e-4,
            "looped, at {s}s"
        );
    }
}

#[test]
fn slowed_sound_keeps_its_pitch_when_asked() {
    let dir = tone_bundle("pitch-keep", 440.0);
    let rate = SAMPLE_RATE;
    let pitch = |keep: bool| -> f64 {
        let p: Project = serde_json::from_value(json!({
            "schema_version": motioon_model::SCHEMA_VERSION,
            "formats": [{"id": "f", "width": 100, "height": 100}],
            "assets": [{"id": "tone", "path": "tone.wav", "kind": "audio", "duration": "2s"}],
            "main": "main",
            "compositions": [{"id": "main", "duration": "3s", "layers": [
                {"id": "m", "kind": "audio", "asset": "tone", "speed": 0.5, "keep_pitch": keep}]}]
        }))
        .unwrap();
        let out = Mixer::new(&dir).mix_all(&p, p.main_composition().unwrap());
        // Rising zero crossings of the left channel over one second in the middle.
        let left: Vec<f32> = out
            .chunks(2)
            .map(|c| c[0])
            .skip(rate as usize)
            .take(rate as usize)
            .collect();
        let crossings = left
            .windows(2)
            .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
            .count() as f64;
        // How steady the tone stays: the quietest stretch against the loudest (grains out
        // of phase cancel each other and the sound dips).
        let levels: Vec<f32> = left
            .chunks(480)
            .map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt())
            .collect();
        let steady = levels.iter().cloned().fold(f32::MAX, f32::min)
            / levels.iter().cloned().fold(0.0, f32::max);
        if keep {
            assert!(steady > 0.85, "the kept-pitch tone dips: {steady}");
            // Mixed in chunks (playing) or from the middle (a seek): the same sound.
            let comp = p.main_composition().unwrap();
            let mut chunked = Mixer::new(&dir);
            let parts: Vec<f32> = (0..3)
                .flat_map(|i| chunked.mix(&p, comp, i * rate as i64, rate as usize))
                .collect();
            assert_eq!(parts, out, "chunks differ from the whole");
            let seek = Mixer::new(&dir).mix(&p, comp, rate as i64 + 777, 4800);
            let at = (rate as usize + 777) * 2;
            assert_eq!(
                seek,
                out[at..at + 9600],
                "a seek differs from playing through"
            );
        }
        crossings
    };
    let (kept, followed) = (pitch(true), pitch(false));
    let _ = std::fs::remove_dir_all(&dir);
    assert!((kept - 440.0).abs() < 25.0, "kept: {kept} Hz");
    assert!(
        (followed - 220.0).abs() < 10.0,
        "followed the speed: {followed} Hz"
    );
}

/// A bundle with `tone.wav`: two seconds of a sine at `freq` Hz (-12 dBFS, mono).
fn tone_bundle(name: &str, freq: f64) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("motioon-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let rate = SAMPLE_RATE;
    let samples: Vec<i16> = (0..rate * 2)
        .map(|i| ((i as f64 / rate as f64 * freq * std::f64::consts::TAU).sin() * 8000.0) as i16)
        .collect();
    let data_len = (samples.len() * 2) as u32;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    for v in [1u16, 1] {
        wav.extend_from_slice(&v.to_le_bytes());
    }
    for v in [rate, rate * 2] {
        wav.extend_from_slice(&v.to_le_bytes());
    }
    for v in [2u16, 16] {
        wav.extend_from_slice(&v.to_le_bytes());
    }
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in &samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(dir.join("tone.wav"), wav).unwrap();
    dir
}

#[test]
fn the_equalizer_turns_its_band_up_and_chunks_agree() {
    let dir = tone_bundle("eq", 100.0);
    let mix = |eq: serde_json::Value| -> (Project, Vec<f32>) {
        let p: Project = serde_json::from_value(json!({
            "schema_version": motioon_model::SCHEMA_VERSION,
            "formats": [{"id": "f", "width": 100, "height": 100}],
            "assets": [{"id": "tone", "path": "tone.wav", "kind": "audio", "duration": "2s"}],
            "main": "main",
            "compositions": [{"id": "main", "duration": "2s", "layers": [
                {"id": "m", "kind": "audio", "asset": "tone", "eq": eq}]}]
        }))
        .unwrap();
        let out = Mixer::new(&dir).mix_all(&p, p.main_composition().unwrap());
        (p, out)
    };
    let (_, flat) = mix(serde_json::Value::Null);
    let (_, treble) = mix(json!({"high": 12}));
    let (p, bass) = mix(json!({"low": 12}));
    let (f, b, t) = (
        peak(&flat, 0.5, 1.5),
        peak(&bass, 0.5, 1.5),
        peak(&treble, 0.5, 1.5),
    );
    assert!(b > f * 3.0, "the bass is up: {f} → {b}");
    assert!((t - f).abs() < f * 0.1, "100 Hz is not treble: {f} → {t}");
    // Mixed in chunks: the filters start where playing through would have them.
    let comp = p.main_composition().unwrap();
    let mut chunked = Mixer::new(&dir);
    let parts: Vec<f32> = (0..4)
        .flat_map(|i| chunked.mix(&p, comp, i * 24_000, 24_000))
        .collect();
    let worst = parts
        .iter()
        .zip(&bass)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 2e-3, "chunks differ by {worst}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_reverb_rings_on_after_the_sound_and_chunks_agree() {
    let dir = tone_bundle("reverb", 440.0);
    let project = |sound: serde_json::Value| -> Project {
        let mut layer = json!({"id": "m", "kind": "audio", "asset": "tone", "duration": "1s"});
        for (k, v) in sound.as_object().unwrap() {
            layer[k] = v.clone();
        }
        serde_json::from_value(json!({
            "schema_version": motioon_model::SCHEMA_VERSION,
            "formats": [{"id": "f", "width": 100, "height": 100}],
            "assets": [{"id": "tone", "path": "tone.wav", "kind": "audio", "duration": "2s"}],
            "main": "main",
            "compositions": [{"id": "main", "duration": "3s", "layers": [layer]}]
        }))
        .unwrap()
    };
    let dry = project(json!({}));
    let wet = project(json!({"reverb": {"mix": 0.5, "size": 0.8}}));
    assert!(
        wet.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        wet.validate(motioon_model::Brand::empty())
    );
    let d = Mixer::new(&dir).mix_all(&dry, dry.main_composition().unwrap());
    let w = Mixer::new(&dir).mix_all(&wet, wet.main_composition().unwrap());
    assert!(peak(&d, 1.2, 1.5) < 1e-6, "dry: silent after the layer");
    assert!(
        peak(&w, 1.2, 1.5) > 0.01,
        "wet: the room rings on: {}",
        peak(&w, 1.2, 1.5)
    );
    // Mixed in chunks (playing, exporting): the same sound.
    let comp = wet.main_composition().unwrap();
    let mut chunked = Mixer::new(&dir);
    let parts: Vec<f32> = (0..6)
        .flat_map(|i| chunked.mix(&wet, comp, i * 24_000, 24_000))
        .collect();
    assert_eq!(parts, w[..parts.len()], "chunks differ from the whole");
    // From the middle (a seek): the tail before it is run first.
    let seek = Mixer::new(&dir).mix(&wet, comp, 60_000, 4800);
    let worst = seek
        .iter()
        .zip(&w[120_000..])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-3, "a seek differs by {worst}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_compressor_turns_a_loud_sound_down_and_chunks_agree() {
    let dir = tone_bundle("compressor", 440.0);
    let mix = |sound: serde_json::Value| -> (Project, Vec<f32>) {
        let p: Project = serde_json::from_value(json!({
            "schema_version": motioon_model::SCHEMA_VERSION,
            "formats": [{"id": "f", "width": 100, "height": 100}],
            "assets": [{"id": "tone", "path": "tone.wav", "kind": "audio", "duration": "2s"}],
            "main": "main",
            "compositions": [{"id": "main", "duration": "2s", "layers": [
                {"id": "m", "kind": "audio", "asset": "tone", "compressor": sound}]}]
        }))
        .unwrap();
        let out = Mixer::new(&dir).mix_all(&p, p.main_composition().unwrap());
        (p, out)
    };
    let (_, plain) = mix(serde_json::Value::Null);
    let (p, squeezed) = mix(json!({"threshold": -30, "ratio": 8, "makeup": 0}));
    let (a, b) = (peak(&plain, 0.5, 1.5), peak(&squeezed, 0.5, 1.5));
    // -12 dBFS, 18 dB over: through as about 2.
    assert!(b < a * 0.25, "turned down: {a} → {b}");
    let comp = p.main_composition().unwrap();
    let mut chunked = Mixer::new(&dir);
    let parts: Vec<f32> = (0..4)
        .flat_map(|i| chunked.mix(&p, comp, i * 24_000, 24_000))
        .collect();
    assert_eq!(parts, squeezed, "chunks differ from the whole");
    // `true` means the defaults.
    let on: Project = serde_json::from_value(json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "formats": [{"id": "f", "width": 100, "height": 100}],
        "assets": [{"id": "tone", "path": "tone.wav", "kind": "audio", "duration": "2s"}],
        "main": "main",
        "compositions": [{"id": "main", "duration": "2s", "layers": [
            {"id": "m", "kind": "audio", "asset": "tone", "compressor": true, "reverb": true}]}]
    }))
    .unwrap();
    let motioon_model::LayerKind::Audio(a) = &on.compositions[0].layers[0].kind else {
        panic!()
    };
    assert_eq!(a.compressor, Some(motioon_model::Compressor::default()));
    assert_eq!(a.reverb, Some(motioon_model::Reverb::default()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Rising zero crossings of the left channel over the second from 0.5 s: the tone's
/// frequency in Hz.
fn frequency(out: &[f32]) -> f64 {
    let left: Vec<f32> = out
        .chunks(2)
        .map(|c| c[0])
        .skip(SAMPLE_RATE as usize / 2)
        .take(SAMPLE_RATE as usize)
        .collect();
    left.windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count() as f64
}

#[test]
fn a_sound_is_shifted_in_pitch_with_its_speed_kept() {
    let dir = tone_bundle("pitch-shift", 440.0);
    let mixed = |pitch: f64| -> Vec<f32> {
        let p: Project = serde_json::from_value(json!({
            "schema_version": motioon_model::SCHEMA_VERSION,
            "formats": [{"id": "f", "width": 100, "height": 100}],
            "assets": [{"id": "tone", "path": "tone.wav", "kind": "audio", "duration": "2s"}],
            "main": "main",
            "compositions": [{"id": "main", "duration": "2s", "layers": [
                {"id": "m", "kind": "audio", "asset": "tone", "pitch": pitch}]}]
        }))
        .unwrap();
        Mixer::new(&dir).mix_all(&p, p.main_composition().unwrap())
    };
    // An octave up and down, and a fifth: the tone follows, within a few hertz.
    for (pitch, want) in [(0.0, 440.0), (12.0, 880.0), (-12.0, 220.0), (7.0, 659.3)] {
        let got = frequency(&mixed(pitch));
        assert!(
            (got - want).abs() < want * 0.03,
            "{pitch} semitones: {got} Hz, not {want}"
        );
    }
    // Mixed in chunks, as an export and the editor's playback mix it: the same sound.
    let p: Project = serde_json::from_value(json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "formats": [{"id": "f", "width": 100, "height": 100}],
        "assets": [{"id": "tone", "path": "tone.wav", "kind": "audio", "duration": "2s"}],
        "main": "main",
        "compositions": [{"id": "main", "duration": "2s", "layers": [
            {"id": "m", "kind": "audio", "asset": "tone", "pitch": -5}]}]
    }))
    .unwrap();
    let comp = p.main_composition().unwrap();
    let whole = Mixer::new(&dir).mix_all(&p, comp);
    let mut chunked = Mixer::new(&dir);
    let half = SAMPLE_RATE as usize;
    let parts: Vec<f32> = (0..2)
        .flat_map(|i| chunked.mix(&p, comp, (i * half) as i64, half))
        .collect();
    assert_eq!(parts, whole, "chunks differ from the whole");
    // Its length is kept: still sounding near the end of its two seconds.
    let up = mixed(12.0);
    let tail = &up[(SAMPLE_RATE as usize * 19 / 10) * 2..(SAMPLE_RATE as usize * 2 - 100) * 2];
    assert!(
        tail.iter().any(|v| v.abs() > 0.05),
        "the shifted tone ends early"
    );
}
