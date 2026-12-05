//! Vision trial with real images: runs with `MOTIOON_VISION_VIDEO` / `MOTIOON_VISION_IMAGE`.

use std::path::PathBuf;

#[test]
fn tracks_subject_in_a_real_video() {
    let Ok(video) = std::env::var("MOTIOON_VISION_VIDEO") else {
        eprintln!("skipped");
        return;
    };
    let t0 = std::time::Instant::now();
    let samples = motioon_media::track_subject(&PathBuf::from(video), 0.0, 12.0, 0.5).unwrap();
    println!("{} samples, {:?}", samples.len(), t0.elapsed());
    for s in &samples {
        let (fx, fy) = s.focus();
        println!(
            "{:5.2} {:?} focus ({fx:.2}, {fy:.2}) size {:.2}×{:.2}",
            s.t, s.kind, s.w, s.h
        );
    }
    assert!(!samples.is_empty());
}

#[test]
fn lifts_subject_from_a_real_image() {
    let Ok(image) = std::env::var("MOTIOON_VISION_IMAGE") else {
        eprintln!("skipped");
        return;
    };
    let out = std::env::temp_dir().join("motioon-lift.png");
    let t0 = std::time::Instant::now();
    let (w, h) = motioon_media::lift_subject(&PathBuf::from(image), &out).unwrap();
    println!("{w}×{h} → {} ({:?})", out.display(), t0.elapsed());
    let lifted = image::open(&out).unwrap().to_rgba8();
    assert_eq!(lifted.dimensions(), (w, h));
    assert!(
        lifted.pixels().any(|p| p.0[3] == 0),
        "the background is cut away"
    );
}
