use std::path::PathBuf;

use motioon_media::{MediaKind, decode_image, frame_in_order, probe, video_frame};

fn asset(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets")
        .join(name)
}

#[test]
fn probing_gives_kind_size_duration_and_frame_rate_or_an_error() {
    let img = probe(&asset("poster.png")).unwrap();
    assert_eq!(
        (img.kind, img.width, img.height),
        (MediaKind::Image, 270, 480)
    );

    let vid = probe(&asset("clip.mp4")).unwrap();
    assert_eq!(
        (vid.kind, vid.width, vid.height),
        (MediaKind::Video, 270, 480)
    );
    assert!(
        (vid.duration.unwrap() - 4.0).abs() < 0.05,
        "{:?}",
        vid.duration
    );
    assert!((vid.fps.unwrap() - 30.0).abs() < 0.5, "{:?}", vid.fps);
    assert!(!vid.has_audio);

    assert!(probe(&asset("missing.mp4")).is_err());
}

#[test]
fn an_image_decodes_to_its_pixels_and_shrinks_to_fit() {
    let p = decode_image(&asset("poster.png"), None).unwrap();
    assert_eq!((p.width, p.height), (270, 480));
    assert_eq!(p.rgba.len(), 270 * 480 * 4);
    // Top-left corner: the promo component's dark background (around #1c1917), opaque.
    let px = &p.rgba[0..4];
    assert!(
        px[0] < 60 && px[1] < 60 && px[2] < 60 && px[3] == 255,
        "{px:?}"
    );
    let small = decode_image(&asset("poster.png"), Some((100, 100))).unwrap();
    assert!(small.width <= 100 && small.height <= 100);
}

#[test]
fn video_frames_are_time_accurate() {
    let a = video_frame(&asset("clip.mp4"), 0.0, (270, 480)).unwrap();
    let b = video_frame(&asset("clip.mp4"), 3.5, (270, 480)).unwrap();
    assert_eq!((a.width, a.height), (270, 480));
    // At second 0 the texts are not visible yet; at 3.5 all are visible → different content.
    let bright = |p: &motioon_media::Picture| {
        p.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|c| c[0] > 180)
            .count()
    };
    assert!(
        bright(&a) < bright(&b) / 4,
        "{} vs {}",
        bright(&a),
        bright(&b)
    );
    // The same moment twice: the same frame.
    let c = video_frame(&asset("clip.mp4"), 3.5, (270, 480)).unwrap();
    assert_eq!(b.rgba, c.rgba);
}

#[test]
fn frames_read_in_order_are_the_frames_read_one_at_a_time() {
    let clip = asset("clip.mp4");
    let max = (270, 480);
    // Playing forward, then a jump back and one ahead: each starts the reader again.
    let times = (0..20)
        .map(|i| i as f64 / 30.0)
        .chain([0.1, 3.5, 3.5 + 1.0 / 30.0]);
    for t in times {
        let ordered = frame_in_order(&clip, t, max)
            .unwrap()
            .expect("an upright, opaque video");
        let single = video_frame(&clip, t, max).unwrap();
        assert_eq!(
            (ordered.width, ordered.height),
            (single.width, single.height)
        );
        assert!(ordered.rgba == single.rgba, "the frame at {t:.3}s differs");
    }
}

#[test]
fn a_scrubbed_video_frame_does_not_wait_and_arrives_as_the_exact_frame() {
    use motioon_engine::MediaSource;
    let clip = asset("clip.mp4");
    let max = (270, 480);
    let exact = motioon_media::AvMediaSource::new();
    let first = exact.video_frame(&clip, 0.0, max).unwrap();
    let later = exact.video_frame(&clip, 3.5, max).unwrap();
    assert!(first.data.data() != later.data.data());

    let source = motioon_media::AvMediaSource::new();
    source.set_scrubbing(true);
    // Nothing of the video yet: the first frame is waited for.
    let shown = source.video_frame(&clip, 0.0, max).unwrap();
    assert!(shown.data.data() == first.data.data());
    // A jump: the picture already there stands in while the frame is read.
    let before = source.arrived();
    let stand_in = source.video_frame(&clip, 3.5, max).unwrap();
    assert!(stand_in.data.data() == first.data.data());
    let started = std::time::Instant::now();
    while source.arrived() == before {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the frame never came"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!source.pending());
    let arrived = source.video_frame(&clip, 3.5, max).unwrap();
    assert!(arrived.data.data() == later.data.data());
}

#[test]
fn a_proxy_shows_the_same_picture_and_is_read_only_while_the_time_moves() {
    use motioon_engine::MediaSource;
    let clip = asset("clip.mp4");
    let dir = std::env::temp_dir().join(format!("motioon-proxy-{}", std::process::id()));
    let out = dir.join("clip-proxy.mp4");
    motioon_media::make_proxy(&clip, &out, |_| true).unwrap();
    let info = probe(&out).unwrap();
    assert_eq!((info.width, info.height), (270, 480));
    assert!(
        (info.duration.unwrap() - 4.0).abs() < 0.1,
        "{:?}",
        info.duration
    );

    let max = (270, 480);
    let original = video_frame(&clip, 2.0, max).unwrap();
    let source = motioon_media::AvMediaSource::new();
    source.set_proxies([(clip.clone(), out.clone())]);
    source.use_proxies(true);
    let moving = source.video_frame(&clip, 2.0, max).unwrap();
    let still = video_frame(&out, 2.0, max).unwrap();
    assert!(
        moving.data.data() == still.rgba.as_slice(),
        "read from the proxy"
    );
    // Encoded again, the picture stays close to the original.
    let diff = original
        .rgba
        .iter()
        .zip(still.rgba.iter())
        .map(|(a, b)| (*a as i32 - *b as i32).abs() as f64)
        .sum::<f64>()
        / original.rgba.len() as f64;
    assert!(diff < 6.0, "mean difference {diff}");
    source.use_proxies(false);
    let stopped = source.video_frame(&clip, 2.0, max).unwrap();
    assert!(
        stopped.data.data() == original.rgba.as_slice(),
        "the original when still"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_videos_larger_than_the_proxy_get_one() {
    assert!(!motioon_media::needs_proxy(1280, 720));
    assert!(motioon_media::needs_proxy(1920, 1080));
    assert!(motioon_media::needs_proxy(1080, 1920));
}

/// A frame of solid color with transparency, written with `codec` and read back (the
/// reader gives premultiplied RGBA): what comes out at the middle pixel.
fn round_trip(
    codec: motioon_media::Codec,
    bgra: [u8; 4],
    file: &str,
) -> (Vec<u8>, motioon_media::MediaInfo) {
    let out = std::env::temp_dir().join(format!("motioon-{}-{file}", std::process::id()));
    let mut enc = motioon_media::VideoEncoder::create(
        &out,
        motioon_media::EncoderOptions {
            width: 64,
            height: 64,
            fps_num: 30,
            fps_den: 1,
            bitrate: None,
            audio: false,
            keyframe_every: None,
            codec,
        },
    )
    .unwrap();
    let frame: Vec<u8> = (0..64 * 64).flat_map(|_| bgra).collect();
    for _ in 0..10 {
        enc.push_bgra(&frame).unwrap();
    }
    enc.finish().unwrap();
    let info = probe(&out).unwrap();
    let p = video_frame(&out, 0.1, (64, 64)).unwrap();
    let mid = ((32 * 64 + 32) * 4) as usize;
    let px = p.rgba[mid..mid + 4].to_vec();
    let _ = std::fs::remove_file(&out);
    (px, info)
}

#[test]
fn prores_4444_keeps_transparency_and_hevc_writes_a_video() {
    // Half-transparent red, straight alpha (as the renderer gives it): read back
    // premultiplied, red is about half of 200.
    let (px, info) = round_trip(
        motioon_media::Codec::ProRes4444,
        [0, 0, 200, 128],
        "alpha.mov",
    );
    assert_eq!((info.width, info.height), (64, 64));
    assert!((px[3] as i32 - 128).abs() <= 3, "alpha kept: {px:?}");
    assert!(
        (px[0] as i32 - 100).abs() <= 6,
        "straight alpha in, premultiplied out: {px:?}"
    );
    let (px, info) = round_trip(motioon_media::Codec::Hevc, [0, 0, 200, 255], "hevc.mp4");
    assert_eq!(info.kind, MediaKind::Video);
    assert!((px[0] as i32 - 200).abs() <= 8 && px[3] == 255, "{px:?}");
}
