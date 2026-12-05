//! What reading a video frame costs where the editor reads one: a jump to a moment, a frame
//! after the one before (playing), small steps back and forth and longer steps (scrubbing,
//! where the scrubbing thread reads each frame asked for), from the video and from its proxy.
//!
//! cargo run --release -p motioon-media --example seek_bench -- <video> [width height]
//!
//! The size is the preview's (default 540×960). A proxy is made next to the video the first
//! time when the video needs one, and kept.

use std::path::PathBuf;
use std::time::Instant;

use motioon_engine::MediaSource;
use motioon_media::{AvMediaSource, make_proxy, needs_proxy, probe};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let video = PathBuf::from(args.get(1).expect("a video file"));
    let max = (
        args.get(2).and_then(|w| w.parse().ok()).unwrap_or(540),
        args.get(3).and_then(|h| h.parse().ok()).unwrap_or(960),
    );
    let info = probe(&video)?;
    let length = info.duration.unwrap_or(10.0);
    println!(
        "{} {}x{}, {length:.0}s, read at {}x{}",
        video.display(),
        info.width,
        info.height,
        max.0,
        max.1
    );
    run("original", &video, None, length, max);
    if needs_proxy(info.width, info.height) {
        let proxy = video.with_extension("proxy.mp4");
        if !proxy.exists() {
            let made = Instant::now();
            make_proxy(&video, &proxy, |_| true)?;
            println!("proxy made in {:.1}s", made.elapsed().as_secs_f64());
        }
        run("proxy", &video, Some(proxy), length, max);
    }
    Ok(())
}

/// The moments read in each pattern, from a fixed seed so runs compare.
fn patterns(length: f64) -> Vec<(&'static str, Vec<f64>)> {
    let mut seed = 7u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let start = length * 0.37;
    vec![
        ("jump", (0..40).map(|_| next() * (length - 1.0)).collect()),
        ("play", (0..60).map(|i| start + i as f64 / 30.0).collect()),
        (
            "scrub ±1 frame",
            (0..60)
                .map(|i| start + if i % 2 == 0 { 0.0 } else { 1.0 / 30.0 } + i as f64 / 300.0)
                .collect(),
        ),
        (
            "scrub back",
            (0..60).map(|i| start - i as f64 / 30.0).collect(),
        ),
        (
            "scrub 0.25s steps",
            (0..40).map(|i| start + i as f64 * 0.25).collect(),
        ),
    ]
}

fn run(name: &str, video: &std::path::Path, proxy: Option<PathBuf>, length: f64, max: (u32, u32)) {
    for (pattern, moments) in patterns(length) {
        // A new source each time: nothing cached from the pattern before.
        let source = AvMediaSource::default();
        if let Some(p) = &proxy {
            source.set_proxies([(video.to_path_buf(), p.clone())]);
            source.use_proxies(true);
        }
        let mut times: Vec<f64> = moments
            .iter()
            .map(|&s| {
                let t = Instant::now();
                // Inside the video, its last frame at most.
                let s = s.clamp(0.0, length - 1.0 / 30.0);
                let frame = source.video_frame(video, (s * 30.0).round() / 30.0, max);
                assert!(frame.is_some(), "no frame at {s:.3}s");
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        let first = times[0];
        times.sort_by(f64::total_cmp);
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        println!(
            "{name:9} {pattern:18} mean {mean:6.1} ms  median {:6.1}  slowest {:6.1}  first {first:6.1}",
            times[times.len() / 2],
            times[times.len() - 1],
        );
    }
}
