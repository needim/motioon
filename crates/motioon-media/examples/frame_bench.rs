//! Measures what a preview frame costs, the way the editor produces one while playing:
//! layer geometry, building the scene, rendering, reading the pixels back.
//!
//!   cargo run --release -p motioon-media --example frame_bench -- <project.motioon> [comp] [fps] [passes]
//!
//! `-` for the composition is the main one. With more than one pass the composition is played
//! again and each pass is reported: the first also pays for what is set up once.
//!
//! Prints the mean of each stage in milliseconds, and the slowest frames.
//!
//! With `MOTIOON_BENCH_PROXIES=1` the project's large videos get their proxies first (made
//! once, kept in `.cache/proxies/`) and frames are read from them, as the editor does while
//! playing.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use motioon_engine::{Compositor, FrameRenderer, PixelOrder};
use motioon_media::AvMediaSource;
use motioon_model::{CompId, Time};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(
        args.next()
            .expect("usage: frame_bench <project> [comp] [fps] [passes]"),
    );
    let comp_id: Option<CompId> = args.next().filter(|c| c != "-").map(|c| c.as_str().into());
    let fps: f64 = args.next().and_then(|f| f.parse().ok()).unwrap_or(60.0);
    let passes: usize = args.next().and_then(|f| f.parse().ok()).unwrap_or(1);

    let project = motioon_model::Loaded::open(&root)?.project;
    let comp = project
        .composition_or_main(comp_id.as_ref())
        .map_err(anyhow::Error::msg)?;
    let format = project
        .main_format()
        .ok_or_else(|| anyhow::anyhow!("the project has no formats"))?;
    let mut renderer = FrameRenderer::new(format.width, format.height)?;
    let mut compositor = Compositor::new();
    let media = AvMediaSource::new();
    if std::env::var_os("MOTIOON_BENCH_PROXIES").is_some() {
        let proxies = motioon_media::Proxies::new(&root);
        let videos = project
            .assets
            .iter()
            .filter(|a| a.kind == motioon_model::AssetKind::Video);
        proxies.want(videos.map(|a| root.join(&a.path)));
        let started = Instant::now();
        while proxies.busy() {
            std::thread::sleep(Duration::from_millis(20));
        }
        for (video, state) in proxies.states() {
            println!("proxy {}: {state:?}", video.display());
        }
        println!("proxies in {:.1} s", started.elapsed().as_secs_f64());
        media.set_proxies(proxies.ready());
        media.use_proxies(true);
    }
    compositor.set_media(&root, media);

    let frames = (comp.duration.as_secs_f64() * fps).floor() as usize;
    let mut bgra = Vec::new();
    for pass in 0..passes {
        let (mut geometry, mut build, mut render, mut readback) = (
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
            Duration::ZERO,
        );
        let (mut effect_layers, mut effects_reused) = (0usize, 0usize);
        let mut slowest: Vec<(Duration, f64)> = Vec::new();
        // The first frame compiles shaders and loads fonts: rendered once more, not counted.
        for (n, i) in std::iter::once(0)
            .chain(0..frames)
            .enumerate()
            .skip(usize::from(pass > 0))
        {
            let seconds = i as f64 / fps;
            let t = Time::from_secs_f64(seconds);
            let t0 = Instant::now();
            compositor.layer_geometry(&project, comp, format, t)?;
            let g = t0.elapsed();
            let timings = renderer.render(
                PixelOrder::Bgra,
                |scene| compositor.build_scene(scene, &project, comp, format, t, 1.0),
                &mut bgra,
            )?;
            if n == 0 {
                continue;
            }
            geometry += g;
            build += timings.build;
            render += timings.render;
            readback += timings.readback;
            effect_layers += timings.effect_layers;
            effects_reused += timings.effects_reused;
            slowest.push((t0.elapsed(), seconds));
        }
        let n = slowest.len().max(1) as f64;
        let ms = |d: Duration| d.as_secs_f64() * 1000.0 / n;
        let total = ms(geometry) + ms(build) + ms(render) + ms(readback);
        println!(
            "{} frames at {}x{}: {:.2} ms/frame ({:.0} fps)",
            slowest.len(),
            format.width,
            format.height,
            total,
            1000.0 / total
        );
        println!(
            "  geometry {:.2}  build {:.2}  render {:.2}  readback {:.2}",
            ms(geometry),
            ms(build),
            ms(render),
            ms(readback)
        );
        if effect_layers > 0 {
            println!(
                "  layers with effects: {effect_layers}, {effects_reused} reused from the frame before"
            );
        }
        slowest.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (d, s) in slowest.iter().take(5) {
            println!("  slowest: {:.1} ms at {:.3}s", d.as_secs_f64() * 1000.0, s);
        }
    }
    Ok(())
}
