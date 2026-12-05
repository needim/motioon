use std::path::PathBuf;

use motioon_media::{EncoderOptions, SAMPLE_RATE, VideoEncoder, decode_audio, probe};

fn asset(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets")
        .join(name)
}

#[test]
fn audio_decodes_at_its_length_and_level_whatever_its_source_rate() {
    // Source: mono 22 kHz speech → must be converted to 48 kHz stereo.
    let pcm = decode_audio(&asset("voice.m4a")).unwrap();
    assert!((pcm.duration() - 7.07).abs() < 0.1, "{}", pcm.duration());
    let peak = pcm.samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(peak > 0.1 && peak <= 1.0, "{peak}");

    let beat = decode_audio(&asset("beat.m4a")).unwrap();
    assert!((beat.duration() - 8.0).abs() < 0.05, "{}", beat.duration());
    // 120 BPM: a kick every 0.5 s. The start of the first beat is louder than the gap between two beats.
    let rms = |from: f64, to: f64| {
        let (a, b) = (
            (from * SAMPLE_RATE as f64) as usize * 2,
            (to * SAMPLE_RATE as f64) as usize * 2,
        );
        (beat.samples[a..b].iter().map(|s| s * s).sum::<f32>() / (b - a) as f32).sqrt()
    };
    assert!(
        rms(0.5, 0.6) > 3.0 * rms(0.85, 0.95),
        "{} vs {}",
        rms(0.5, 0.6),
        rms(0.85, 0.95)
    );

    assert!(probe(&asset("beat.m4a")).unwrap().has_audio);
}

#[test]
fn an_encoded_video_carries_its_audio() {
    let beat = decode_audio(&asset("beat.m4a")).unwrap();
    let out = std::env::temp_dir().join(format!("motioon-audio-{}.mp4", std::process::id()));
    let fps = 30u32;
    let mut enc = VideoEncoder::create(
        &out,
        EncoderOptions {
            width: 64,
            height: 64,
            fps_num: fps,
            fps_den: 1,
            bitrate: None,
            audio: true,
            keyframe_every: None,
            codec: Default::default(),
        },
    )
    .unwrap();
    let frame = vec![128u8; 64 * 64 * 4];
    // The fixture fits in one audio buffer. Finish this input so AVAssetWriter can
    // drain the video without waiting for the test to supply another audio buffer.
    enc.push_audio(&beat.samples[..2 * SAMPLE_RATE as usize * 2])
        .unwrap();
    enc.finish_audio();
    for _ in 0..60 {
        enc.push_bgra(&frame).unwrap();
    }
    enc.finish().unwrap();
    let info = probe(&out).unwrap();
    assert!(info.has_audio, "output should have an audio track");
    assert!(
        (info.duration.unwrap() - 2.0).abs() < 0.1,
        "{:?}",
        info.duration
    );
    let back = decode_audio(&out).unwrap();
    assert!((back.duration() - 2.0).abs() < 0.1, "{}", back.duration());
    let peak = back.samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(peak > 0.3, "encoded audio should not be silent: {peak}");
    let _ = std::fs::remove_file(out);
}
