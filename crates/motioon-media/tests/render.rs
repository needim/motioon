//! End-to-end rendering of image and video layers (with a real media source).
//! To regenerate the references: MOTIOON_UPDATE_GOLDEN=1 cargo test -p motioon-media --test render

use std::path::PathBuf;

use motioon_engine::{Compositor, FrameRenderer, PixelOrder};
use motioon_media::AvMediaSource;
use motioon_model::{Project, Time};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Test project containing every feature (the examples are not used in tests).
fn fixture_dir() -> PathBuf {
    root().join("../../tests/fixtures/full.motioon")
}

fn scene(name: &str) -> Project {
    // Read, not opened: the fixture is never written (a migration would keep a backup).
    let mut p = motioon_model::read_document(
        &std::fs::read_to_string(fixture_dir().join("project.json")).unwrap(),
    )
    .unwrap()
    .0;
    p.main = name.into();
    p
}

fn render(
    project: &Project,
    bundle: &std::path::Path,
    at: &str,
    scale: f64,
) -> (Vec<u8>, (u32, u32)) {
    let (resolved, problems) =
        project.for_format(&project.formats[0].id, motioon_model::Brand::empty());
    assert!(problems.is_empty(), "{problems:?}");
    let format = resolved.formats[0].clone();
    let size = (
        (format.width as f64 * scale) as u32,
        (format.height as f64 * scale) as u32,
    );
    let mut compositor = Compositor::new();
    compositor.set_media(bundle, AvMediaSource::new());
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let comp = resolved.main_composition().unwrap();
    let t: Time = at.parse().unwrap();
    let mut px = Vec::new();
    renderer
        .render(
            PixelOrder::Rgba,
            |s| compositor.build_scene(s, &resolved, comp, &format, t, scale),
            &mut px,
        )
        .unwrap();
    (px, size)
}

#[test]
fn the_media_scene_matches_its_reference() {
    let bundle = fixture_dir();
    let project = scene("media");
    let (px, size) = render(&project, &bundle, "2.5s", 0.5);
    let golden = root().join("tests/golden/media_2500ms.png");
    if std::env::var_os("MOTIOON_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
        image::save_buffer(&golden, &px, size.0, size.1, image::ColorType::Rgba8).unwrap();
        return;
    }
    let expected = image::open(&golden)
        .expect("no reference; generate it with MOTIOON_UPDATE_GOLDEN=1")
        .to_rgba8();
    let diff: u64 = px
        .iter()
        .zip(expected.as_raw())
        .map(|(a, b)| a.abs_diff(*b) as u64)
        .sum();
    let mean = diff as f64 / px.len() as f64;
    assert!(mean < 0.5, "differs from reference (mean {mean:.3})");
}

#[test]
fn a_compositor_without_a_media_source_still_renders() {
    let project = scene("media");
    let (resolved, _) = project.for_format(&project.formats[0].id, motioon_model::Brand::empty());
    let format = resolved.formats[0].clone();
    let mut compositor = Compositor::new(); // no media source
    let mut renderer = FrameRenderer::new(270, 480).unwrap();
    let comp = resolved.main_composition().unwrap();
    let mut px = Vec::new();
    renderer
        .render(
            PixelOrder::Bgra,
            |s| compositor.build_scene(s, &resolved, comp, &format, Time::from_millis(2000), 0.25),
            &mut px,
        )
        .unwrap();
}

#[test]
fn video_time_follows_layer_time() {
    // The video plays with its layer: half a second later it shows another frame.
    let bundle = fixture_dir();
    let mut project = scene("media");
    project.composition_mut(&"media".into()).unwrap().duration = Time::from_millis(6000);
    let (a, _) = render(&project, &bundle, "1s", 0.25);
    let (b, _) = render(&project, &bundle, "1.5s", 0.25);
    assert_ne!(a, b, "video should advance");
}

/// Background: video over a gradient fill, fit + blur fill + dim; fills the canvas
/// by itself in every format (9:16 and 1:1).
#[test]
fn background_media_fills_every_format() {
    let bundle = fixture_dir();
    let mut project = scene("media");
    let main = project.main.clone();
    let comp = project.composition_mut(&main).unwrap();
    comp.layers.clear();
    comp.background = serde_json::from_value(serde_json::json!({
        "fill": {"type": "linear", "start": [0.5, 0], "end": [0.5, 1], "stops": [
            {"position": 0, "color": "#7c3aed"}, {"position": 1, "color": "#0b0b14"}]},
        "media": {"asset": "poster", "fit": "contain", "blur_fill": true, "dim": 0.2}
    }))
    .unwrap();
    for format in ["9x16", "1x1"] {
        let (resolved, problems) =
            project.for_format(&format.into(), motioon_model::Brand::empty());
        assert!(problems.is_empty(), "{problems:?}");
        let f = resolved.format(&format.into()).unwrap().clone();
        let size = ((f.width / 2), (f.height / 2));
        let mut compositor = Compositor::new();
        compositor.set_media(&bundle, AvMediaSource::new());
        let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
        let comp = resolved.main_composition().unwrap();
        let mut px = Vec::new();
        renderer
            .render(
                PixelOrder::Rgba,
                |s| compositor.build_scene(s, &resolved, comp, &f, Time::from_millis(1000), 0.5),
                &mut px,
            )
            .unwrap();
        let golden = root().join(format!("tests/golden/background_{format}.png"));
        if std::env::var_os("MOTIOON_UPDATE_GOLDEN").is_some() {
            image::save_buffer(&golden, &px, size.0, size.1, image::ColorType::Rgba8).unwrap();
            continue;
        }
        let expected = image::open(&golden)
            .expect("no reference; generate it with MOTIOON_UPDATE_GOLDEN=1")
            .to_rgba8();
        let diff: u64 = px
            .iter()
            .zip(expected.as_raw())
            .map(|(a, b)| a.abs_diff(*b) as u64)
            .sum();
        let mean = diff as f64 / px.len() as f64;
        assert!(
            mean < 0.5,
            "{format}: differs from reference (mean {mean:.3})"
        );
    }
}

/// An image with an effect, drawn after a layer whose effect has no image (a blurred glow
/// growing behind a logo with a shadow): from the second frame on the image drew empty,
/// because drawing the glow's scene threw away the effect renderer's image atlas while it
/// still counted the logo as uploaded. Seen in exported videos, not in single frames.
#[test]
fn an_image_with_an_effect_stays_drawn_after_an_effect_without_images() {
    // The two layers of the exported video where it was seen, as an agent made them.
    const LAYERS: &str = r##"[{"id": "hook-glow", "name": "Hook glow", "kind": "shape", "shape": {"type": "ellipse", "size": [760.0, 760.0], "start": 0.0, "end": 360.0, "inner": 0.0}, "fills": [{"type": "solid", "color": "#8b5cf6", "opacity": 1.0}], "stroke": {"width": 1.0, "dash_offset": 0.0}, "start": "0s", "duration": "2s", "transform": {"anchor": [0.5, 0.5], "position": [0.0, 0.0], "scale": {"keyframes": [{"t": "0s", "v": [0.6, 0.6], "ease": "easeOutCubic"}, {"t": "1.2s", "v": [1.0, 1.0]}, {"t": "1.75s", "v": [1.05, 1.05], "ease": "easeInCubic"}, {"t": "2s", "v": [0.3, 0.3]}]}, "rotation": 0.0}, "opacity": {"keyframes": [{"t": "0s", "v": 0.0, "ease": "easeOutQuad"}, {"t": "0.5s", "v": 0.35}, {"t": "1.75s", "v": 0.35, "ease": "easeInQuad"}, {"t": "2s", "v": 0.0}]}, "layout": {"h": "center", "v": "center", "area": "canvas"}, "effects": [{"type": "blur", "radius": 160.0}]}, {"id": "hook-logo", "name": "Hook logo", "kind": "image", "asset": "poster", "start": "0s", "duration": "2s", "transform": {"anchor": [0.5, 0.5], "position": [0.0, 0.0], "scale": {"keyframes": [{"t": "0.1s", "v": [0.0, 0.0], "ease": "spring(1, 200, 13)"}, {"t": "0.9s", "v": [1.5, 1.5]}, {"t": "1.75s", "v": [1.56, 1.56], "ease": "easeInBack"}, {"t": "2s", "v": [0.0, 0.0]}]}, "rotation": 0.0}, "opacity": 1.0, "layout": {"h": "center", "v": "center", "area": "safe"}, "effects": [{"type": "drop_shadow", "color": "#000000", "offset": [0.0, 24.0], "blur": 60.0, "opacity": 0.5}]}]"##;
    let project: Project = serde_json::from_value(serde_json::json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "formats": [{"id": "main", "width": 1920, "height": 1080}],
        "assets": [{"id": "poster", "path": "assets/poster.png", "kind": "image", "width": 270, "height": 480}],
        "main": "main",
        "compositions": [{"id": "main", "duration": "2s", "background": "#0b0b14", "layers": serde_json::from_str::<serde_json::Value>(LAYERS).unwrap()}]
    }))
    .unwrap();
    let size = (1920, 1080);
    let media_compositor = || {
        let mut c = Compositor::new();
        c.set_media(fixture_dir(), AvMediaSource::new());
        c
    };
    let draw = |renderer: &mut FrameRenderer, compositor: &mut Compositor, t: Time| {
        let comp = project.main_composition().unwrap();
        let mut bgra = Vec::new();
        renderer
            .render(
                PixelOrder::Bgra,
                |s| compositor.build_scene(s, &project, comp, &project.formats[0], t, 1.0),
                &mut bgra,
            )
            .unwrap();
        bgra
    };
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut compositor = media_compositor();
    // Frame after frame from the start, as an export draws them.
    let fps = motioon_model::Fps::whole(30);
    for i in 0..=36 {
        let t = Time::from_frame(i, fps);
        let frame = draw(&mut renderer, &mut compositor, t);
        if i % 12 == 0 {
            let fresh = draw(
                &mut FrameRenderer::new(size.0, size.1).unwrap(),
                &mut media_compositor(),
                t,
            );
            let differ = frame
                .chunks(4)
                .zip(fresh.chunks(4))
                .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 16))
                .count();
            let ratio = differ as f64 / (frame.len() / 4) as f64;
            assert!(
                ratio < 0.001,
                "frame {i}: {:.1}% of pixels differ from a fresh render (the image drew empty)",
                ratio * 100.0
            );
        }
    }
}
