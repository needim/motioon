//! Golden image tests: render the scenes of the test project (`tests/fixtures/full.motioon`)
//! at given moments and compare them with reference PNGs within a tolerance.
//! The examples (`examples/`) are not used in tests; they can be changed freely.
//!
//! To regenerate the references:
//!   MOTIOON_UPDATE_GOLDEN=1 cargo test -p motioon-engine --test golden
//!
//! Text is drawn with the fonts in the test project (`assets/fonts`, Figtree), not with a
//! system font, so the references don't change with the macOS version.

use std::path::{Path, PathBuf};

use motioon_engine::{Compositor, FrameRenderer, PixelOrder};
use motioon_model::{Project, Time};

const SCALE: f64 = 0.5;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Test project containing every feature.
fn fixture_dir() -> PathBuf {
    root().join("../../tests/fixtures/full.motioon")
}

/// Test project with composition `name` as the main composition (each scene is a separate composition).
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

/// A compositor that reads the test project's fonts. Without the bundle the text would fall
/// back to a system font and the references would depend on the macOS version.
fn compositor() -> Compositor {
    let mut c = Compositor::new();
    c.set_asset_root(fixture_dir());
    c
}

fn render(
    project: &Project,
    renderer: &mut FrameRenderer,
    compositor: &mut Compositor,
    t: Time,
) -> Vec<u8> {
    let comp = project.main_composition().unwrap();
    let mut bgra = Vec::new();
    renderer
        .render(
            PixelOrder::Rgba,
            |s| compositor.build_scene(s, project, comp, &project.formats[0], t, SCALE),
            &mut bgra,
        )
        .unwrap();
    bgra
}

struct Diff {
    mean: f64,
    max: u8,
    /// Fraction of pixels whose channel difference is greater than 16.
    bad_ratio: f64,
}

fn diff(a: &[u8], b: &[u8]) -> Diff {
    assert_eq!(a.len(), b.len());
    let mut sum = 0u64;
    let mut max = 0u8;
    let mut bad = 0usize;
    for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        let d = pa
            .iter()
            .zip(pb)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap();
        sum += pa
            .iter()
            .zip(pb)
            .map(|(x, y)| x.abs_diff(*y) as u64)
            .sum::<u64>();
        max = max.max(d);
        if d > 16 {
            bad += 1;
        }
    }
    Diff {
        mean: sum as f64 / a.len() as f64,
        max,
        bad_ratio: bad as f64 / (a.len() / 4) as f64,
    }
}

fn check(name: &str, rgba: &[u8], (w, h): (u32, u32), out_dir: &Path) {
    let golden = root().join("tests/golden").join(format!("{name}.png"));
    if std::env::var_os("MOTIOON_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
        image::save_buffer(&golden, rgba, w, h, image::ColorType::Rgba8).unwrap();
        return;
    }
    let expected = image::open(&golden)
        .unwrap_or_else(|e| {
            panic!(
                "could not read {} ({e}); generate it with MOTIOON_UPDATE_GOLDEN=1",
                golden.display()
            )
        })
        .to_rgba8();
    assert_eq!(expected.dimensions(), (w, h), "{name}: size differs");
    let d = diff(rgba, expected.as_raw());
    if d.mean > 0.5 || d.bad_ratio > 0.002 {
        let actual = out_dir.join(format!("{name}.actual.png"));
        image::save_buffer(&actual, rgba, w, h, image::ColorType::Rgba8).unwrap();
        panic!(
            "{name}: differs from reference (mean {:.3}, max {}, bad pixel ratio {:.4}). Output: {}",
            d.mean,
            d.max,
            d.bad_ratio,
            actual.display()
        );
    }
}

#[test]
fn hello_example_matches_golden_frames() {
    let project = scene("main");
    let format = &project.formats[0];
    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut compositor = compositor();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();

    for (name, at) in [
        ("hello_0000ms", "0s"),
        ("hello_0400ms", "0.4s"),
        ("hello_1000ms", "1s"),
        ("hello_2500ms", "2.5s"),
        ("hello_3900ms", "3.9s"),
    ] {
        let rgba = render(
            &project,
            &mut renderer,
            &mut compositor,
            at.parse().unwrap(),
        );
        check(name, &rgba, size, &out_dir);
    }
    // The text above was drawn with the project's own font files, not a system fallback.
    assert_eq!(compositor.loaded_fonts(), 3);
}

#[test]
fn rendering_is_deterministic() {
    let project = scene("main");
    let mut renderer = FrameRenderer::new(540, 960).unwrap();
    let mut compositor = compositor();
    let t: Time = "1.234s".parse().unwrap();
    let a = render(&project, &mut renderer, &mut compositor, t);
    let _ = render(
        &project,
        &mut renderer,
        &mut compositor,
        "3s".parse().unwrap(),
    );
    let b = render(&project, &mut renderer, &mut compositor, t);
    // Due to the parallel accumulation order on the GPU, vello can occasionally produce
    // ±1 differences in a few stray pixels; bit-exact output is not guaranteed (see ARCHITECTURE.md §4).
    let d = diff(&a, &b);
    assert!(
        d.max <= 2 && d.bad_ratio == 0.0 && d.mean < 0.001,
        "two renders of the same time should look identical (max diff {}, mean {:.5})",
        d.max,
        d.mean
    );
}

#[test]
fn effects_reused_from_the_frame_before_look_the_same_and_follow_changes() {
    let mut project = scene("fx");
    let mut renderer = FrameRenderer::new(540, 960).unwrap();
    let mut compositor = compositor();
    let (t1, t2): (Time, Time) = ("3.5s".parse().unwrap(), "1s".parse().unwrap());
    // Each frame as a renderer that has never drawn anything would draw it.
    let fresh = |project: &Project, t: Time| {
        render(
            project,
            &mut FrameRenderer::new(540, 960).unwrap(),
            &mut self::compositor(),
            t,
        )
    };
    let same = |a: &[u8], b: &[u8], what: &str| {
        let d = diff(a, b);
        assert!(
            d.max <= 2 && d.bad_ratio == 0.0,
            "{what}: max diff {}, mean {:.5}",
            d.max,
            d.mean
        );
    };
    let timed =
        |renderer: &mut FrameRenderer, compositor: &mut Compositor, project: &Project, t: Time| {
            let comp = project.main_composition().unwrap();
            let mut bgra = Vec::new();
            let timings = renderer
                .render(
                    PixelOrder::Rgba,
                    |s| compositor.build_scene(s, project, comp, &project.formats[0], t, SCALE),
                    &mut bgra,
                )
                .unwrap();
            (bgra, timings)
        };
    let (first, _) = timed(&mut renderer, &mut compositor, &project, t1);
    let (again, timings) = timed(&mut renderer, &mut compositor, &project, t1);
    assert!(timings.effects_reused > 0, "nothing reused: {timings:?}");
    same(&first, &again, "the same frame again");
    same(&again, &fresh(&project, t1), "reused against fresh");
    let (other, _) = timed(&mut renderer, &mut compositor, &project, t2);
    same(&other, &fresh(&project, t2), "another moment");
    // A changed effect value is drawn anew, not taken from the frame before.
    timed(&mut renderer, &mut compositor, &project, t1);
    let (_, before) = timed(&mut renderer, &mut compositor, &project, t1);
    assert_eq!(
        before.effects_reused, before.effect_layers,
        "a still frame drawn again reuses all"
    );
    let main = project.main.clone();
    let comp_mut = project
        .compositions
        .iter_mut()
        .find(|c| c.id == main)
        .unwrap();
    let layer = comp_mut
        .layers
        .iter_mut()
        .find(|l| !l.effects.is_empty())
        .unwrap();
    layer.effects[0].enabled = false;
    let (changed, after) = timed(&mut renderer, &mut compositor, &project, t1);
    assert_eq!(
        after.effects_reused,
        before.effects_reused - 1,
        "only the changed layer is drawn anew"
    );
    same(&changed, &fresh(&project, t1), "after an effect changed");
}

#[test]
fn a_click_picks_the_topmost_visible_layer_with_content_under_it() {
    use motioon_engine::hit_test;
    use vello::kurbo::Point;
    let project = scene("main");
    let comp = project.main_composition().unwrap();
    let mut compositor = compositor();
    let t: Time = "2.5s".parse().unwrap();
    let geo = compositor
        .layer_geometry(&project, comp, &project.formats[0], t)
        .unwrap();
    assert_eq!(geo.len(), comp.layers.len());

    let card = geo.iter().find(|g| g.id.0 == "card").unwrap();
    assert_eq!((card.size.x, card.size.y), (800.0, 820.0));
    // After 0.8 s the card is centered at (540, 850): top-left corner (140, 440).
    let c = card.corners()[0];
    assert!(
        (c.x - 140.0).abs() < 1e-6 && (c.y - 440.0).abs() < 1e-6,
        "{c:?}"
    );

    // The title text is inside the card, near the top: clicking the middle of the title selects the title.
    let title = geo.iter().find(|g| g.id.0 == "title").unwrap();
    assert_eq!(hit_test(&geo, title.anchor_point()).unwrap().id.0, "title");
    // An empty corner of the card: the card.
    assert_eq!(
        hit_test(&geo, Point::new(160.0, 1240.0)).unwrap().id.0,
        "card"
    );
    // The button is invisible before 1.4 s: at the same point, the background glow or nothing instead.
    let early = compositor
        .layer_geometry(&project, comp, &project.formats[0], "1s".parse().unwrap())
        .unwrap();
    let cta = early.iter().find(|g| g.id.0 == "cta").unwrap();
    assert!(!cta.active);
    assert_ne!(
        hit_test(&early, Point::new(540.0, 1400.0)).map(|g| g.id.0.as_str()),
        Some("cta")
    );
    // Null layers are not clickable.
    assert!(
        !geo.iter()
            .find(|g| g.id.0 == "spinner")
            .unwrap()
            .has_content
    );
}

#[test]
fn a_layout_constraint_places_a_layer_in_the_square_safe_area_and_not_in_9x16() {
    use vello::kurbo::Point;
    let project = scene("main");
    let (square, skipped) = project.for_format(&"1x1".into(), motioon_model::Brand::empty());
    assert!(skipped.is_empty(), "{skipped:?}");
    let format = square.format(&"1x1".into()).unwrap().clone();
    let comp = square.main_composition().unwrap();
    let mut compositor = compositor();

    // Button: bottom-center of the safe area via the layout constraint + (0, -80) offset.
    // Square safe area: 60 px margin → bottom edge 1020, button center y = 940.
    let geo = compositor
        .layer_geometry(&square, comp, &format, "2.5s".parse().unwrap())
        .unwrap();
    let cta = geo.iter().find(|g| g.id.0 == "cta").unwrap();
    let a = cta.anchor_point();
    assert!(
        (a.x - 540.0).abs() < 1e-6 && (a.y - 940.0).abs() < 1e-6,
        "{a:?}"
    );
    // In 9:16 the same layer has no layout constraint: it must stay at its old absolute position.
    let tall = project.main_composition().unwrap();
    let geo = compositor
        .layer_geometry(&project, tall, &project.formats[0], "2.5s".parse().unwrap())
        .unwrap();
    let cta = geo.iter().find(|g| g.id.0 == "cta").unwrap();
    assert_eq!(cta.anchor_point(), Point::new(540.0, 1400.0));

    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    for (name, at) in [("square_1000ms", "1s"), ("square_2500ms", "2.5s")] {
        let t: Time = at.parse().unwrap();
        let mut px = Vec::new();
        renderer
            .render(
                PixelOrder::Rgba,
                |s| compositor.build_scene(s, &square, comp, &format, t, SCALE),
                &mut px,
            )
            .unwrap();
        check(name, &px, size, &out_dir);
    }
}

#[test]
fn text_animators_match_golden_frames() {
    let project = scene("text");
    let format = project.formats[0].clone();
    let comp = project.main_composition().unwrap();
    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut compositor = compositor();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    for (name, at) in [
        ("text_0500ms", "0.5s"),
        ("text_1150ms", "1.15s"),
        ("text_3500ms", "3.5s"),
    ] {
        let t: Time = at.parse().unwrap();
        let mut px = Vec::new();
        renderer
            .render(
                PixelOrder::Rgba,
                |s| compositor.build_scene(s, &project, comp, &format, t, SCALE),
                &mut px,
            )
            .unwrap();
        check(name, &px, size, &out_dir);
    }
}

#[test]
fn variables_and_precomp_match_golden_frames() {
    use motioon_model::{Command, command};
    let mut project = scene("promo");
    let mut compositor = compositor();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();

    let mut render = |project: &Project, name: &str| -> Vec<u8> {
        let (resolved, problems) =
            project.for_format(&project.formats[0].id, motioon_model::Brand::empty());
        assert!(problems.is_empty(), "{problems:?}");
        let format = resolved.formats[0].clone();
        let comp = resolved.main_composition().unwrap();
        let size = (
            (format.width as f64 * SCALE) as u32,
            (format.height as f64 * SCALE) as u32,
        );
        let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
        let mut px = Vec::new();
        let t: Time = "3.2s".parse().unwrap();
        renderer
            .render(
                PixelOrder::Rgba,
                |s| compositor.build_scene(s, &resolved, comp, &format, t, SCALE),
                &mut px,
            )
            .unwrap();
        check(name, &px, size, &out_dir);
        px
    };

    let a = render(&project, "promo_default_3200ms");
    for (id, value) in [
        ("product", "\"Buzlu Matcha Latte\""),
        ("accent", "\"#4ade80\""),
        ("price", "74"),
    ] {
        let ty = if id == "price" {
            "number"
        } else if id == "accent" {
            "color"
        } else {
            "text"
        };
        let variable = serde_json::from_str(&format!(
            r#"{{"id": "{id}", "type": "{ty}", "value": {value}}}"#
        ))
        .unwrap();
        command::apply(&mut project, Command::SetVariable { variable }).unwrap();
    }
    let b = render(&project, "promo_variant_3200ms");
    let changed = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(x, y)| x != y)
        .count();
    assert!(
        changed > 10_000,
        "variables should change the render ({changed} pixels differ)"
    );
}

#[test]
fn captions_match_golden_frames() {
    // Audio layers draw nothing; captions and the other layers need no media source.
    let mut project = scene("audio");
    let format = project.formats[0].clone();
    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut compositor = compositor();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    for (name, at) in [
        ("captions_pop_1300ms", "1.3s"),
        ("captions_pop_3900ms", "3.9s"),
    ] {
        let px = render(
            &project,
            &mut renderer,
            &mut compositor,
            at.parse().unwrap(),
        );
        check(name, &px, size, &out_dir);
    }
    // Box style + Turkish uppercase.
    for layer in &mut project.composition_mut(&"audio".into()).unwrap().layers {
        if let motioon_model::LayerKind::Captions(c) = &mut layer.kind {
            c.style = motioon_model::CaptionStyle::Box;
            c.uppercase = true;
        }
    }
    let px = render(
        &project,
        &mut renderer,
        &mut compositor,
        "3.9s".parse().unwrap(),
    );
    check("captions_box_3900ms", &px, size, &out_dir);
}

#[test]
fn effects_and_particles_match_golden_frames() {
    let project = scene("fx");
    let format = project.formats[0].clone();
    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut compositor = compositor();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    // Rendering the same frame twice must give the same result (particles and effects are deterministic).
    let a = render(
        &project,
        &mut renderer,
        &mut compositor,
        "1s".parse().unwrap(),
    );
    let b = render(
        &project,
        &mut renderer,
        &mut compositor,
        "1s".parse().unwrap(),
    );
    let d = diff(&a, &b);
    assert!(d.bad_ratio < 0.001, "re-render differs: {:.4}", d.bad_ratio);
    for (name, at) in [("fx_1000ms", "1s"), ("fx_1800ms", "1.8s")] {
        let px = render(
            &project,
            &mut renderer,
            &mut compositor,
            at.parse().unwrap(),
        );
        check(name, &px, size, &out_dir);
    }
}

#[test]
fn expressions_move_layers_and_a_broken_one_is_reported_and_leaves_the_value() {
    let project: Project = serde_json::from_value(serde_json::json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "formats": [{"id": "f", "width": 1000, "height": 1000}],
        "main": "main",
        "compositions": [{"id": "main", "duration": "5s", "layers": [
            {"id": "loop", "kind": "shape", "shape": {"type": "rect", "size": [10, 10]},
             "transform": {"position": {"keyframes": [{"t": "0s", "v": [0, 0]}, {"t": "1s", "v": [100, 0]}]}},
             "expressions": [{"path": "transform.position", "code": "loop()"}]},
            {"id": "wiggle", "kind": "shape", "shape": {"type": "rect", "size": [10, 10]},
             "transform": {"position": [500, 500]},
             "expressions": [{"path": "transform.position", "code": "wiggle(3, 40)"},
                             {"path": "transform.rotation", "code": "t * 90"}]},
            {"id": "broken", "kind": "shape", "shape": {"type": "rect", "size": [10, 10]},
             "transform": {"position": [7, 7]},
             "expressions": [{"path": "transform.position", "code": "nope()"}]}
        ]}]
    }))
    .unwrap();
    assert!(
        project.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        project.validate(motioon_model::Brand::empty())
    );
    let comp = project.main_composition().unwrap();
    let format = project.formats[0].clone();
    let mut c = compositor();
    let at = |c: &mut Compositor, id: &str, t: &str| {
        let geo = c
            .layer_geometry(&project, comp, &format, t.parse().unwrap())
            .unwrap();
        geo.into_iter()
            .find(|g| g.id.0 == id)
            .unwrap()
            .anchor_point()
    };
    // loop(): 1.25 s ≈ 0.25 s.
    let p = at(&mut c, "loop", "1.25s");
    assert!((p.x - 25.0).abs() < 1e-6, "{p:?}");
    // wiggle: within ±40 and changing over time.
    let a = at(&mut c, "wiggle", "1s");
    let b = at(&mut c, "wiggle", "1.3s");
    assert!(a != b);
    assert!(
        (a.x - 500.0).abs() <= 40.0 && (a.y - 500.0).abs() <= 40.0,
        "{a:?}"
    );
    // Invalid expression: the value does not change, the error is reported.
    let p = at(&mut c, "broken", "1s");
    assert_eq!((p.x, p.y), (7.0, 7.0));
    assert!(
        c.render_errors()
            .iter()
            .any(|(id, _, msg)| id.0 == "broken" && msg.contains("nope"))
    );
}

#[test]
fn scripts_expressions_and_custom_shader_match_golden_frames() {
    let root_dir = fixture_dir();
    // The bars are bound to a brand color: resolve the bindings (the CLI and editor do the same).
    let mut project = scene("chart");
    assert!(
        project
            .resolve_bindings(motioon_model::Brand::empty())
            .is_empty()
    );
    let format = project.formats[0].clone();
    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut compositor = compositor();
    // Custom shaders are read from the shaders/ folder in the project package.
    compositor.set_media(&root_dir, std::sync::Arc::new(NoMedia));
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    for (name, at) in [("chart_0500ms", "0.5s"), ("chart_2500ms", "2.5s")] {
        let px = render(
            &project,
            &mut renderer,
            &mut compositor,
            at.parse().unwrap(),
        );
        check(name, &px, size, &out_dir);
    }
    assert!(
        compositor.render_errors().is_empty(),
        "{:?}",
        compositor.render_errors()
    );
}

struct NoMedia;
impl motioon_engine::MediaSource for NoMedia {
    fn image(&self, _: &std::path::Path, _: (u32, u32)) -> Option<vello::peniko::ImageData> {
        None
    }
    fn video_frame(
        &self,
        _: &std::path::Path,
        _: f64,
        _: (u32, u32),
    ) -> Option<vello::peniko::ImageData> {
        None
    }
}

#[test]
fn shapes_match_golden_frames() {
    // Corner smoothing, arc, polygon, star, paths, arrowheads, dashes, per-side
    // stroke weight, variable stroke width, gradients and stroke alignment.
    let project = scene("shapes");
    assert!(
        project.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        project.validate(motioon_model::Brand::empty())
    );
    let format = project.formats[0].clone();
    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut compositor = compositor();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    for (name, at) in [("shapes_0000ms", "0s"), ("shapes_1000ms", "1s")] {
        let px = render(
            &project,
            &mut renderer,
            &mut compositor,
            at.parse().unwrap(),
        );
        check(name, &px, size, &out_dir);
    }
}

#[test]
fn masks_and_blend_modes_match_golden_frames() {
    // Alpha (a gradient inside text), vector (a half-transparent circle shows everything in
    // its outline), luminance (black hides, white shows), a blurred mask (a soft edge), a
    // mask inside a parent, and the hue / saturation / color / luminosity blend modes.
    let project = scene("masks");
    assert!(
        project.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        project.validate(motioon_model::Brand::empty())
    );
    let format = project.formats[0].clone();
    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut compositor = compositor();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    let px = render(&project, &mut renderer, &mut compositor, Time::ZERO);
    check("masks_0000ms", &px, size, &out_dir);
}

#[test]
fn text_fills_and_strokes_match_golden_frames() {
    // Gradient fills, outside / center / inside outlines, outline-only text, bevel joins and an
    // animated gradient text with tight letter spacing (outlines never cover a neighbour's fill).
    let project = scene("textfx");
    assert!(
        project.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        project.validate(motioon_model::Brand::empty())
    );
    let format = project.formats[0].clone();
    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut compositor = compositor();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    for (name, at) in [("textfx_0300ms", "0.3s"), ("textfx_1500ms", "1.5s")] {
        let px = render(
            &project,
            &mut renderer,
            &mut compositor,
            at.parse().unwrap(),
        );
        check(name, &px, size, &out_dir);
    }
}

#[test]
fn text_spans_restyle_the_matching_part() {
    // "motioon" in white; the span colors "oo" red and leaves the rest alone.
    let plain = scene("main");
    let mut styled = plain.clone();
    motioon_model::command::apply(
        &mut styled,
        motioon_model::Command::SetLayerValue {
            layer: "title".into(),
            path: "spans".into(),
            value: serde_json::json!([{"match": "oo", "color": "#ff0000"}]),
        },
    )
    .unwrap();
    assert!(
        styled.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        styled.validate(motioon_model::Brand::empty())
    );

    let format = plain.formats[0].clone();
    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut compositor = compositor();
    let at: Time = "2.5s".parse().unwrap();
    let red = |px: &[u8]| {
        px.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
            .count()
    };
    let white = |px: &[u8]| {
        px.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 240 && p[1] > 240 && p[2] > 240)
            .count()
    };
    let before = render(&plain, &mut renderer, &mut compositor, at);
    let after = render(&styled, &mut renderer, &mut compositor, at);
    assert_eq!(red(&before), 0);
    assert!(red(&after) > 500, "red pixels: {}", red(&after));
    // The other letters keep the layer's fill; only part of the white turned red.
    assert!(white(&after) > white(&before) / 3);
    assert!(white(&after) < white(&before));

    // A span whose text is not there does nothing.
    let mut missing = plain.clone();
    motioon_model::command::apply(
        &mut missing,
        motioon_model::Command::SetLayerValue {
            layer: "title".into(),
            path: "spans".into(),
            value: serde_json::json!([{"match": "zzz", "color": "#ff0000"}]),
        },
    )
    .unwrap();
    let same = render(&missing, &mut renderer, &mut compositor, at);
    assert_eq!(red(&same), 0);
}

#[test]
fn char_boxes_follow_the_text_with_styled_parts() {
    use motioon_model::LayerKind;
    let mut project = scene("main");
    let set = |project: &mut Project, path: &str, value: serde_json::Value| {
        motioon_model::command::apply(
            project,
            motioon_model::Command::SetLayerValue {
                layer: "title".into(),
                path: path.into(),
                value,
            },
        )
        .unwrap();
    };
    set(&mut project, "text", serde_json::json!("Textexter"));
    let boxes = |project: &Project| {
        let (comp, i) = project.find_layer(&"title".into()).unwrap();
        let LayerKind::Text(text) = &comp.layers[i].kind else {
            panic!("title is text")
        };
        compositor().text_char_boxes(text, "2.5s".parse().unwrap())
    };
    // Every character once, left to right, none on top of another.
    let check = |list: &[(std::ops::Range<usize>, vello::kurbo::Rect)]| {
        let ranges: Vec<_> = list.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, (0..9).map(|i| i..i + 1).collect::<Vec<_>>());
        for pair in list.windows(2) {
            assert!(pair[0].1.x1 <= pair[1].1.x0 + 1e-3, "{pair:?}");
        }
    };
    let plain = boxes(&project);
    check(&plain);

    // A styled part in the middle splits the line into three glyph runs.
    set(
        &mut project,
        "spans",
        serde_json::json!([{"match": "tex", "color": "#ff0000", "italic": true}]),
    );
    let styled = boxes(&project);
    check(&styled);
    // The text is about as wide as before (the italic part differs a little).
    let width = |list: &[(std::ops::Range<usize>, vello::kurbo::Rect)]| list.last().unwrap().1.x1;
    assert!((width(&styled) - width(&plain)).abs() < width(&plain) * 0.1);
}

#[test]
fn a_selection_on_a_bent_text_is_one_band_round_the_line() {
    use motioon_model::LayerKind;
    use vello::kurbo::Shape;
    let mut project = scene("main");
    for (path, value) in [
        ("text", serde_json::json!("Example text long form")),
        ("curve", serde_json::json!(200)),
    ] {
        motioon_model::command::apply(
            &mut project,
            motioon_model::Command::SetLayerValue {
                layer: "title".into(),
                path: path.into(),
                value,
            },
        )
        .unwrap();
    }
    let (comp, i) = project.find_layer(&"title".into()).unwrap();
    let LayerKind::Text(text) = &comp.layers[i].kind else {
        panic!("title is text")
    };
    let at = "2.5s".parse().unwrap();
    let mut c = compositor();
    // "long form": the last nine characters.
    let selected = 13..22;
    let bands = c.text_selection_shapes(text, at, selected.clone());
    assert_eq!(bands.len(), 1, "one line, one band");
    // The middle of every selected character is in it, and of no other one.
    for (range, rect) in c.text_char_boxes(text, at) {
        let inside = bands[0].contains(rect.center());
        let picked = range.start >= selected.start && range.end <= selected.end;
        assert_eq!(inside, picked, "character {range:?} at {rect:?}");
    }
}

#[test]
fn the_cursor_on_a_bent_text_is_a_thin_bar_turned_with_the_line() {
    use motioon_model::LayerKind;
    use vello::kurbo::Shape;
    let mut project = scene("main");
    for (path, value) in [
        ("text", serde_json::json!("Example text long form")),
        ("curve", serde_json::json!(200)),
    ] {
        motioon_model::command::apply(
            &mut project,
            motioon_model::Command::SetLayerValue {
                layer: "title".into(),
                path: path.into(),
                value,
            },
        )
        .unwrap();
    }
    let (comp, i) = project.find_layer(&"title".into()).unwrap();
    let LayerKind::Text(text) = &comp.layers[i].kind else {
        panic!("title is text")
    };
    let at = "2.5s".parse().unwrap();
    let mut c = compositor();
    // Between "fo" and "rm", far round the arc: the line there is steep.
    let bar = c.text_caret_shape(text, at, 19, 2.0);
    let around = c.text_caret(text, at, 19, 2.0);
    let height = {
        let straight = c.text_caret_shape(
            &motioon_model::TextLayer {
                curve: 0.0.into(),
                ..text.clone()
            },
            at,
            19,
            2.0,
        );
        straight.bounding_box().height()
    };
    // As thin as it is wide, all of its line's height, inside the box around it, which a
    // turned bar does not fill.
    assert!(
        (bar.area().abs() - 2.0 * height).abs() < 0.05 * 2.0 * height,
        "area {} for a bar 2 × {height}",
        bar.area()
    );
    assert!(around.inflate(0.01, 0.01).contains_rect(bar.bounding_box()));
    assert!(around.area() > 4.0 * bar.area().abs(), "{around:?}");
}

#[test]
fn styled_parts_keep_the_text_animation() {
    // One layer that rises in word by word, with a styled word in the middle.
    let mut project = scene("text");
    for comp in &mut project.compositions {
        comp.layers.retain(|l| l.id.0 == "text-rise");
    }
    motioon_model::command::apply(
        &mut project,
        motioon_model::Command::SetLayerValue {
            layer: "text-rise".into(),
            path: "spans".into(),
            value: serde_json::json!([{"match": "kelime", "color": "#ff0000", "weight": 900}]),
        },
    )
    .unwrap();
    let format = project.formats[0].clone();
    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut compositor = compositor();
    // Pixels that differ from the frame before the layer starts: the text drawn so far.
    let empty = render(
        &project,
        &mut renderer,
        &mut compositor,
        "0.1s".parse().unwrap(),
    );
    let mut drawn = |at: &str| {
        let frame = render(
            &project,
            &mut renderer,
            &mut compositor,
            at.parse().unwrap(),
        );
        frame
            .as_chunks::<4>()
            .0
            .iter()
            .zip(empty.as_chunks::<4>().0)
            .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 24))
            .count()
    };
    let (early, done) = (drawn("0.65s"), drawn("3s"));
    assert!(done > 1000, "the text is drawn in the end: {done}");
    // 0.1 s after the layer starts only the first word has begun to appear.
    assert!(
        early * 4 < done,
        "still animating at 0.65s: {early} of {done}"
    );
}

#[test]
fn text_decoration_and_case_are_drawn() {
    let plain = scene("main");
    let with = |changes: &[(&str, serde_json::Value)]| {
        let mut project = plain.clone();
        for (path, value) in changes {
            motioon_model::command::apply(
                &mut project,
                motioon_model::Command::SetLayerValue {
                    layer: "title".into(),
                    path: (*path).into(),
                    value: value.clone(),
                },
            )
            .unwrap();
        }
        assert!(
            project.validate(motioon_model::Brand::empty()).is_empty(),
            "{:?}",
            project.validate(motioon_model::Brand::empty())
        );
        project
    };
    let format = plain.formats[0].clone();
    let size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(size.0, size.1).unwrap();
    let mut drawing = compositor();
    let at: Time = "2.5s".parse().unwrap();
    let white = |px: &[u8]| {
        px.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 240 && p[1] > 240 && p[2] > 240)
            .count()
    };
    let before = white(&render(&plain, &mut renderer, &mut drawing, at));

    // A line under or through the text: more of the text's paint on screen.
    for line in ["underline", "strikethrough"] {
        let project = with(&[("decoration", serde_json::json!(line))]);
        let after = white(&render(&project, &mut renderer, &mut drawing, at));
        assert!(after > before + before / 20, "{line}: {before} -> {after}");
    }
    // A styled part with a line of its own: less of it than under the whole text, and the
    // layer's line can be taken away from a part.
    let whole = white(&render(
        &with(&[("decoration", serde_json::json!("underline"))]),
        &mut renderer,
        &mut drawing,
        at,
    ));
    let part = white(&render(
        &with(&[(
            "spans",
            serde_json::json!([{"match": "oo", "decoration": "underline"}]),
        )]),
        &mut renderer,
        &mut drawing,
        at,
    ));
    assert!(part > before && part < whole, "{before} < {part} < {whole}");
    let without = white(&render(
        &with(&[
            ("decoration", serde_json::json!("underline")),
            (
                "spans",
                serde_json::json!([{"match": "oo", "decoration": "none"}]),
            ),
        ]),
        &mut renderer,
        &mut drawing,
        at,
    ));
    assert!(
        without > before && without < whole,
        "{before} < {without} < {whole}"
    );

    // Capitals take more room than small letters.
    let upper = with(&[("case", serde_json::json!("upper"))]);
    let after = white(&render(&upper, &mut renderer, &mut drawing, at));
    assert!(after > before + before / 20, "upper: {before} -> {after}");
}

#[test]
fn the_caret_has_a_place_on_every_line() {
    use motioon_model::LayerKind;
    let project = scene("main");
    let (comp, i) = project.find_layer(&"title".into()).unwrap();
    let LayerKind::Text(text) = &comp.layers[i].kind else {
        panic!("title is text")
    };
    let at: Time = "2.5s".parse().unwrap();
    let mut c = compositor();
    let mut caret = |content: &str, offset: usize| {
        let mut text = text.clone();
        text.text = content.into();
        c.text_caret(&text, at, offset, 2.0)
    };
    // In a line: left of the next letter, as tall as the line.
    let start = caret("ab", 0);
    let middle = caret("ab", 1);
    let end = caret("ab", 2);
    assert!(
        start.x0 < middle.x0 && middle.x0 < end.x0,
        "{start:?} {middle:?} {end:?}"
    );
    assert!((start.y0 - end.y0).abs() < 1e-3 && start.height() > 10.0);

    // After a line break: on the next line, even when that line is still empty.
    let first = caret("ab\n", 2);
    let empty = caret("ab\n", 3);
    assert!(empty.y0 >= first.y1 - 1.0, "{first:?} {empty:?}");
    assert!(empty.height() > 10.0, "{empty:?}");
    // An empty line between two others, and the start of the line after it.
    let between = caret("ab\n\ncd", 3);
    let last = caret("ab\n\ncd", 4);
    assert!(
        between.y0 >= first.y1 - 1.0 && last.y0 >= between.y1 - 1.0,
        "{between:?} {last:?}"
    );
}

#[test]
fn tabular_numbers_give_every_digit_the_same_width() {
    use motioon_model::LayerKind;
    let project = scene("main");
    let (comp, i) = project.find_layer(&"title".into()).unwrap();
    let LayerKind::Text(text) = &comp.layers[i].kind else {
        panic!("title is text")
    };
    let at: Time = "2.5s".parse().unwrap();
    let mut c = compositor();
    let mut width = |content: &str, tabular: bool| {
        let mut text = text.clone();
        text.text = content.into();
        text.tabular_numbers = tabular;
        c.text_caret(&text, at, content.len(), 2.0).x0 - c.text_caret(&text, at, 0, 2.0).x0
    };
    // The system font's figures are proportional: a 1 is narrower than a 0.
    let (ones, zeros) = (width("1111", false), width("0000", false));
    assert!(zeros - ones > 1.0, "proportional: {ones} vs {zeros}");
    let (ones, zeros) = (width("1111", true), width("0000", true));
    assert!((zeros - ones).abs() < 0.01, "tabular: {ones} vs {zeros}");
}

#[test]
fn a_moving_layer_with_motion_blur_is_smeared_and_a_still_one_is_not() {
    // A white square crossing a black frame fast (1000 px a second), and one standing still.
    let project = |blur: bool| -> Project {
        let mb = if blur {
            serde_json::json!(true)
        } else {
            serde_json::Value::Null
        };
        serde_json::from_value(serde_json::json!({
            "schema_version": motioon_model::SCHEMA_VERSION,
            "name": "t", "main": "main",
            "formats": [{"id": "f", "width": 400, "height": 200}],
            "compositions": [{"id": "main", "duration": "1s", "background": "#000000", "layers": [
                {"id": "fast", "kind": "shape", "shape": {"type": "rect", "size": [40, 40]}, "fill": "#ffffff",
                 "motion_blur": mb,
                 "transform": {"position": {"keyframes": [{"t": "0s", "v": [0, 50]}, {"t": "1s", "v": [1000, 50]}]}}},
                {"id": "still", "kind": "shape", "shape": {"type": "rect", "size": [40, 40]}, "fill": "#ffffff",
                 "motion_blur": mb, "transform": {"position": [200, 150]}}
            ]}]
        }))
        .unwrap()
    };
    let mut renderer = FrameRenderer::new(400, 200).unwrap();
    let frame = |p: &Project, renderer: &mut FrameRenderer| {
        let comp = p.main_composition().unwrap();
        let mut bgra = Vec::new();
        renderer
            .render(
                PixelOrder::Bgra,
                |s| {
                    Compositor::new().build_scene(
                        s,
                        p,
                        comp,
                        &p.formats[0],
                        "0.2s".parse().unwrap(),
                        1.0,
                    )
                },
                &mut bgra,
            )
            .unwrap();
        bgra
    };
    let (sharp, blurred) = (
        frame(&project(false), &mut renderer),
        frame(&project(true), &mut renderer),
    );
    let grey = |px: &[u8], y: usize| -> usize {
        (0..400)
            .filter(|x| (20..235).contains(&px[(y * 400 + x) * 4 + 1]))
            .count()
    };
    // The moving square: a hard edge without blur, a ramp of greys with it (1/60 s at
    // 1000 px/s smears about 17 px on each side).
    assert!(grey(&sharp, 50) <= 2, "{}", grey(&sharp, 50));
    assert!(grey(&blurred, 50) >= 20, "{}", grey(&blurred, 50));
    // The still square is the same with and without.
    let d = diff(
        &sharp[150 * 1600..160 * 1600],
        &blurred[150 * 1600..160 * 1600],
    );
    assert!(d.max <= 2, "the still square changed: {}", d.max);
}

/// Counts the video frames asked for.
#[derive(Default)]
struct CountingMedia(std::sync::atomic::AtomicUsize);
impl motioon_engine::MediaSource for CountingMedia {
    fn image(&self, _: &std::path::Path, _: (u32, u32)) -> Option<vello::peniko::ImageData> {
        None
    }
    fn video_frame(
        &self,
        _: &std::path::Path,
        _: f64,
        _: (u32, u32),
    ) -> Option<vello::peniko::ImageData> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        None
    }
}

#[test]
fn a_video_cut_into_pieces_reads_only_the_frame_of_the_piece_showing() {
    let mut project = scene("main");
    let comp = project
        .compositions
        .iter_mut()
        .find(|c| c.id == project.main)
        .unwrap();
    comp.layers.clear();
    // Three pieces of one clip one after another, as cutting pauses leaves them.
    for (i, (start, trim)) in [(0.0, 0.0), (1.0, 1.5), (2.0, 3.0)].into_iter().enumerate() {
        let layer: motioon_model::Layer = serde_json::from_value(serde_json::json!({
            "id": format!("piece-{i}"),
            "kind": "video",
            "asset": "clip",
            "start": format!("{start}s"),
            "trim_in": format!("{trim}s"),
            "duration": "1s",
        }))
        .unwrap();
        comp.layers.push(layer);
    }
    let media = std::sync::Arc::new(CountingMedia::default());
    let mut compositor = compositor();
    compositor.set_media(fixture_dir(), media.clone());
    let format = project.formats[0].clone();
    let comp = project.main_composition().unwrap();
    let reads = || media.0.load(std::sync::atomic::Ordering::Relaxed);
    // Drawn: one frame read per moment, the piece showing then.
    let mut renderer = FrameRenderer::new(270, 480).unwrap();
    for ms in [100, 1100, 2100] {
        render(
            &project,
            &mut renderer,
            &mut compositor,
            Time::from_millis(ms),
        );
    }
    assert_eq!(reads(), 3);
    // Boxes only (a layout check, the canvas's handles): a video's size is enough, no frame
    // is read.
    for ms in [100, 1100, 2100] {
        compositor
            .layer_geometry(&project, comp, &format, Time::from_millis(ms))
            .unwrap();
    }
    assert_eq!(reads(), 3, "working out boxes read video frames");
}

#[test]
fn a_line_of_words_blurring_in_together_is_drawn_with_the_rest_of_the_frame() {
    // A title, and under it a long line whose words come in blurred, many of them at once: the
    // frame once came out empty here (a group per blurred copy, each over the whole frame).
    let words = "So the next person who joins the team does not need to ask Sam anything at all";
    let project: Project = serde_json::from_value(serde_json::json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "name": "t", "main": "main",
        "formats": [{"id": "f", "width": 1080, "height": 1920}],
        "compositions": [{"id": "main", "duration": "3s", "background": "#ffffff", "layers": [
            {"id": "title", "kind": "text", "text": "Open", "size": 160, "fills": [{"type": "solid", "color": "#000000"}],
             "transform": {"position": [540, 700]}},
            {"id": "line", "kind": "text", "text": words, "size": 46, "fills": [{"type": "solid", "color": "#000000"}], "max_width": 900,
             "transform": {"position": [540, 1000]},
             "animators": [{"unit": "word", "direction": "in", "stagger": "0.02s", "duration": "1s",
                            "from": {"opacity": 0.0, "blur": 10.0}}]}
        ]}]
    }))
    .unwrap();
    let mut renderer = FrameRenderer::new(1080, 1920).unwrap();
    let comp = project.main_composition().unwrap();
    let mut rgba = Vec::new();
    renderer
        .render(
            PixelOrder::Rgba,
            |s| {
                Compositor::new().build_scene(
                    s,
                    &project,
                    comp,
                    &project.formats[0],
                    "0.5s".parse().unwrap(),
                    1.0,
                )
            },
            &mut rgba,
        )
        .unwrap();
    if let Some(out) = std::env::var_os("MOTIOON_BLUR_OUT") {
        image::save_buffer(out, &rgba, 1080, 1920, image::ColorType::Rgba8).unwrap();
    }
    // The background is white: a frame that failed to render comes out black.
    assert!(rgba[1] > 200, "the frame was not rendered");
    let dark = |y0: usize, y1: usize, below: u8| {
        (y0..y1)
            .flat_map(|y| (0..1080).map(move |x| (y, x)))
            .filter(|(y, x)| rgba[(y * 1080 + x) * 4 + 1] < below)
            .count()
    };
    assert!(
        dark(620, 760, 60) > 2000,
        "the title is drawn: {}",
        dark(620, 760, 60)
    );
    assert!(
        dark(940, 1100, 240) > 2000,
        "the blurred words are drawn: {}",
        dark(940, 1100, 240)
    );
}

#[test]
fn a_moving_layer_with_a_shadow_and_motion_blur_runs_its_shadow_once_a_frame() {
    // Each moment of the shutter ran the layer's effects again: twelve shadows a frame for one
    // card, and a scene of six cards flying in took over a hundred milliseconds a frame.
    let project: Project = serde_json::from_value(serde_json::json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "name": "t", "main": "main",
        "formats": [{"id": "f", "width": 400, "height": 200}],
        "compositions": [{"id": "main", "duration": "1s", "background": "#000000", "layers": [
            {"id": "card", "kind": "shape", "shape": {"type": "rect", "size": [60, 40]}, "fill": "#ffffff",
             "motion_blur": true,
             "effects": [{"type": "drop_shadow", "color": "#ff0000", "offset": [0, 8], "blur": 10, "opacity": 1.0}],
             "transform": {"position": {"keyframes": [{"t": "0s", "v": [0, 100]}, {"t": "1s", "v": [1000, 100]}]}}}
        ]}]
    }))
    .unwrap();
    let mut renderer = FrameRenderer::new(400, 200).unwrap();
    let comp = project.main_composition().unwrap();
    let mut bgra = Vec::new();
    let timings = renderer
        .render(
            PixelOrder::Bgra,
            |s| {
                Compositor::new().build_scene(
                    s,
                    &project,
                    comp,
                    &project.formats[0],
                    "0.2s".parse().unwrap(),
                    1.0,
                )
            },
            &mut bgra,
        )
        .unwrap();
    assert_eq!(timings.effect_layers, 1);
    // Still smeared: greys across the card's moving edges, and its shadow drawn.
    let row = |y: usize| (0..400).map(move |x| (x, y));
    let greys = row(100)
        .filter(|&(x, y)| (20..235).contains(&bgra[(y * 400 + x) * 4 + 1]))
        .count();
    assert!(greys >= 20, "{greys}");
    let red = (0..200)
        .flat_map(row)
        .filter(|&(x, y)| bgra[(y * 400 + x) * 4 + 2] > 60 && bgra[(y * 400 + x) * 4 + 1] < 40)
        .count();
    assert!(red > 50, "the shadow is drawn: {red}");
}

/// A 64×64 red picture for every image asset.
struct RedMedia(vello::peniko::ImageData);
impl motioon_engine::MediaSource for RedMedia {
    fn image(&self, _: &std::path::Path, _: (u32, u32)) -> Option<vello::peniko::ImageData> {
        Some(self.0.clone())
    }
    fn video_frame(
        &self,
        _: &std::path::Path,
        _: f64,
        _: (u32, u32),
    ) -> Option<vello::peniko::ImageData> {
        None
    }
}

#[test]
fn a_picture_shows_again_after_a_frame_with_only_flat_shapes() {
    // A frame with nothing but flat-colored shapes made the renderer let go of its image atlas
    // while it still counted the picture as loaded, and the picture was not drawn again.
    let red = vello::peniko::ImageData {
        data: vello::peniko::Blob::new(std::sync::Arc::new([255u8, 0, 0, 255].repeat(64 * 64))),
        format: vello::peniko::ImageFormat::Rgba8,
        alpha_type: vello::peniko::ImageAlphaType::Alpha,
        width: 64,
        height: 64,
    };
    let project: Project = serde_json::from_value(serde_json::json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "name": "t", "main": "main",
        "formats": [{"id": "f", "width": 200, "height": 200}],
        "assets": [{"id": "logo", "kind": "image", "path": "logo.png", "width": 64, "height": 64}],
        "compositions": [{"id": "main", "duration": "3s", "background": "#000000", "layers": [
            {"id": "box", "kind": "shape", "shape": {"type": "rect", "size": [40, 40]}, "fill": "#ffffff",
             "start": "1s", "duration": "1s", "transform": {"position": [100, 100]}},
            {"id": "logo", "kind": "image", "asset": "logo", "duration": "1s", "transform": {"position": [100, 100]}}
        ]}]
    }))
    .unwrap();
    let mut renderer = FrameRenderer::new(200, 200).unwrap();
    let mut compositor = Compositor::new();
    compositor.set_media(std::env::temp_dir(), std::sync::Arc::new(RedMedia(red)));
    let comp = project.main_composition().unwrap();
    let mut bgra = Vec::new();
    let mut red_at = |ms: i64| {
        renderer
            .render(
                PixelOrder::Bgra,
                |s| {
                    compositor.build_scene(
                        s,
                        &project,
                        comp,
                        &project.formats[0],
                        Time::from_millis(ms),
                        1.0,
                    )
                },
                &mut bgra,
            )
            .unwrap();
        bgra.chunks(4).filter(|p| p[2] > 200 && p[1] < 50).count()
    };
    assert!(red_at(500) > 3000, "the picture, the first time");
    assert_eq!(red_at(1500), 0, "only the white box");
    assert!(red_at(500) > 3000, "the picture again: {}", red_at(500));
}

/// Remembers the sizes pictures were asked at.
struct SizedMedia(std::sync::Mutex<Vec<(u32, u32)>>);
impl motioon_engine::MediaSource for SizedMedia {
    fn image(&self, _: &std::path::Path, max: (u32, u32)) -> Option<vello::peniko::ImageData> {
        self.0.lock().unwrap().push(max);
        let side = max.0.min(1024);
        Some(vello::peniko::ImageData {
            data: vello::peniko::Blob::new(std::sync::Arc::new(
                [255u8, 0, 0, 255].repeat((side * side) as usize),
            )),
            format: vello::peniko::ImageFormat::Rgba8,
            alpha_type: vello::peniko::ImageAlphaType::Alpha,
            width: side,
            height: side,
        })
    }
    fn video_frame(
        &self,
        _: &std::path::Path,
        _: f64,
        _: (u32, u32),
    ) -> Option<vello::peniko::ImageData> {
        None
    }
}

#[test]
fn a_picture_drawn_much_smaller_is_read_at_about_that_size() {
    // A 1024 px logo drawn at 12 % was sampled from the full picture, and its thin lines
    // flickered as it moved: it is read again at 128 px, a power of two above 123.
    let project: Project = serde_json::from_value(serde_json::json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "name": "t", "main": "main",
        "formats": [{"id": "f", "width": 1080, "height": 1080}],
        "assets": [{"id": "logo", "kind": "image", "path": "logo.png", "width": 1024, "height": 1024}],
        "compositions": [{"id": "main", "duration": "1s", "background": "#000000", "layers": [
            {"id": "logo", "kind": "image", "asset": "logo", "transform": {"position": [540, 540], "scale": [0.12, 0.12]}}
        ]}]
    }))
    .unwrap();
    let media = std::sync::Arc::new(SizedMedia(Default::default()));
    let mut renderer = FrameRenderer::new(1080, 1080).unwrap();
    let mut compositor = Compositor::new();
    compositor.set_media(std::env::temp_dir(), media.clone());
    let comp = project.main_composition().unwrap();
    let mut bgra = Vec::new();
    renderer
        .render(
            PixelOrder::Bgra,
            |s| compositor.build_scene(s, &project, comp, &project.formats[0], Time::ZERO, 1.0),
            &mut bgra,
        )
        .unwrap();
    assert!(
        media.0.lock().unwrap().contains(&(128, 128)),
        "{:?}",
        media.0.lock().unwrap()
    );
    let red = bgra.chunks(4).filter(|p| p[2] > 200 && p[1] < 50).count();
    assert!(
        (14_000..16_500).contains(&red),
        "drawn at its size: {red} red pixels"
    );
}

/// The test project with its main composition holding only `layers` (the project's fonts stay).
fn scene_with(layers: serde_json::Value) -> Project {
    let mut doc = serde_json::to_value(scene("main")).unwrap();
    for comp in doc["compositions"].as_array_mut().unwrap() {
        if comp["id"] == "main" {
            comp["layers"] = layers.clone();
            comp["background"] = "#1e1b4b".into();
        }
    }
    serde_json::from_value(doc).unwrap()
}

#[test]
fn curved_text_bends_along_an_arc_and_its_box_follows() {
    // An arch with a gradient and an outline, a smile with an underline over two lines, and a
    // full circle.
    let text = |id: &str, text: &str, size: f64, curve: f64, y: f64| {
        serde_json::json!({
            "id": id, "kind": "text", "text": text, "size": size, "curve": curve,
            "font": {"family": "Figtree", "weight": 800}, "align": "center",
            "transform": {"position": [540, y]}, "fills": ["#ffffff"]
        })
    };
    let mut arch = text("arch", "MOTIOON CURVES", 120.0, 120.0, 380.0);
    arch["fills"] = serde_json::json!([{"type": "linear", "start": [0, 0.5], "end": [1, 0.5],
        "stops": [{"position": 0, "color": "#fde047"}, {"position": 1, "color": "#f97316"}]}]);
    arch["strokes"] = serde_json::json!(["#111111"]);
    arch["stroke"] = serde_json::json!({"width": 8});
    let mut smile = text(
        "smile",
        "bent the other way\nand underlined",
        80.0,
        -90.0,
        900.0,
    );
    smile["decoration"] = "underline".into();
    let circle = text("circle", "AROUND AND AROUND AND ", 64.0, 360.0, 1460.0);
    let straight = text("straight", "AROUND AND AROUND AND ", 64.0, 0.0, 1800.0);
    let project = scene_with(serde_json::json!([arch, smile, circle, straight]));
    assert!(
        project.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        project.validate(motioon_model::Brand::empty())
    );

    let comp = project.main_composition().unwrap();
    let mut compositor = compositor();
    let geo = compositor
        .layer_geometry(&project, comp, &project.formats[0], Time::ZERO)
        .unwrap();
    let size = |id: &str| geo.iter().find(|g| g.id.0 == id).unwrap().size;
    // Closed into a circle, the text's box is about as tall as it is wide, and far narrower
    // than the same text straight.
    let (circle, straight) = (size("circle"), size("straight"));
    assert!(
        (circle.x - circle.y).abs() < circle.x * 0.1,
        "circle box {circle:?}"
    );
    assert!(circle.x < straight.x * 0.5, "{circle:?} vs {straight:?}");
    // An arch is taller than its straight line.
    assert!(size("arch").y > 200.0, "arch box {:?}", size("arch"));

    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    let px = render(&project, &mut renderer, &mut compositor, Time::ZERO);
    check("curved_text", &px, px_size, &out_dir);
}

#[test]
fn a_text_starting_to_bend_keeps_its_box() {
    // A left-aligned text in a wider wrap box: the box must not jump to the letters as the
    // bend leaves 0 (the first moment of a bend animated from straight).
    let geometry = |curve: f64| {
        let project = scene_with(serde_json::json!([{
            "id": "t", "kind": "text", "text": "short", "size": 80, "curve": curve,
            "font": {"family": "Figtree", "weight": 800}, "align": "left", "max_width": 900,
            "transform": {"position": [540, 960]}, "fills": ["#ffffff"]
        }]));
        let comp = project.main_composition().unwrap();
        let geo = compositor()
            .layer_geometry(&project, comp, &project.formats[0], Time::ZERO)
            .unwrap();
        geo[0].corners()
    };
    let (straight, bent) = (geometry(0.0), geometry(0.05));
    for (a, b) in straight.iter().zip(&bent) {
        assert!((*a - *b).hypot() < 1.0, "{straight:?} vs {bent:?}");
    }
}

#[test]
fn curved_text_animates_its_letters_along_the_arc() {
    // Letters popping in one by one along an arch, mid-way, with a centered outline and an
    // inside one; and a full circle turning shut as its bend is animated.
    let pop = serde_json::json!({
        "id": "pop", "kind": "text", "text": "POP POP POP POP", "size": 110, "curve": 200,
        "font": {"family": "Figtree", "weight": 800}, "align": "center",
        "transform": {"position": [540, 520]}, "fills": ["#fde047"],
        "strokes": ["#111111"], "stroke": {"width": 6, "align": "center"},
        "animators": [{"unit": "char", "stagger": "60ms", "duration": "500ms",
            "ease": "easeOutBack", "from": {"opacity": 0, "scale": 0.3, "position": [0, -60]}}]
    });
    let closing = serde_json::json!({
        "id": "closing", "kind": "text", "text": "OPEN • AND • SHUT • ", "size": 70,
        "curve": {"keyframes": [{"t": "0s", "v": 0}, {"t": "1s", "v": 360}]},
        "font": {"family": "Figtree", "weight": 800}, "align": "center",
        "transform": {"position": [540, 1350]}, "fills": ["#ffffff"],
        "strokes": ["#f97316"], "stroke": {"width": 5, "align": "inside"}
    });
    let project = scene_with(serde_json::json!([pop, closing]));
    assert!(
        project.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        project.validate(motioon_model::Brand::empty())
    );
    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let mut compositor = compositor();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    let px = render(
        &project,
        &mut renderer,
        &mut compositor,
        "0.6s".parse().unwrap(),
    );
    check("curved_text_animated", &px, px_size, &out_dir);
}

/// A text layer laid along `path`, at `pos`.
fn text_on_path(
    id: &str,
    text: &str,
    size: f64,
    pos: [f64; 2],
    path: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "id": id, "kind": "text", "text": text, "size": size,
        "font": {"family": "Figtree", "weight": 800}, "align": "center",
        "transform": {"position": pos}, "fills": ["#ffffff"], "path": path
    })
}

#[test]
fn text_runs_along_a_path_an_arc_and_a_shape() {
    let wave = serde_json::json!({"shape": {"type": "path", "points": [
        {"position": [0, 100], "handle_out": [160, -160]},
        {"position": [440, 100], "handle_in": [-160, 160], "handle_out": [160, -160]},
        {"position": [880, 100], "handle_in": [-160, 160]}
    ]}});
    let mut on_wave = text_on_path(
        "wave",
        "riding the wave from one end to the other",
        54.0,
        [540.0, 260.0],
        wave,
    );
    on_wave["align"] = "left".into();
    on_wave["decoration"] = "underline".into();
    // A badge: the top arc reads along the outside, the bottom one, flipped, along the inside;
    // both on the same circle at the same position.
    let circle = |start: f64, end: f64, flip: bool| {
        serde_json::json!({"shape": {"type": "ellipse", "size": [560, 560], "start": start, "end": end},
            "flip": flip})
    };
    let mut top = text_on_path(
        "top",
        "MOTIOON STUDIO",
        72.0,
        [540.0, 860.0],
        circle(180.0, 360.0, false),
    );
    top["fills"] = serde_json::json!(["#fde047"]);
    let bottom = text_on_path(
        "bottom",
        "EST. 2026",
        60.0,
        [540.0, 860.0],
        circle(0.0, 180.0, true),
    );
    let ring = serde_json::json!({"id": "ring", "kind": "shape", "transform": {"position": [540, 860]},
        "shape": {"type": "ellipse", "size": [560, 560]}, "fills": [],
        "strokes": ["#6366f1"], "stroke": {"width": 3}});
    // Around a rounded rectangle, moved a little along, with a second line below the first.
    let rect = serde_json::json!({"shape": {"type": "rect", "size": [700, 260], "radius": 60},
        "offset": 0.1});
    let mut around = text_on_path(
        "around",
        "AROUND THE BOX • AROUND THE BOX\nsecond line",
        48.0,
        [540.0, 1500.0],
        rect,
    );
    around["align"] = "left".into();
    let project = scene_with(serde_json::json!([on_wave, ring, top, bottom, around]));
    assert!(
        project.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        project.validate(motioon_model::Brand::empty())
    );

    let comp = project.main_composition().unwrap();
    let mut compositor = compositor();
    let geo = compositor
        .layer_geometry(&project, comp, &project.formats[0], Time::ZERO)
        .unwrap();
    let g = |id: &str| geo.iter().find(|g| g.id.0 == id).unwrap().clone();
    // The two arcs of the badge and the ring drawn as a shape: the same position puts their
    // circles in one place (the box is the whole ellipse's, as the ring has it).
    let center = |id: &str| {
        let g = g(id);
        g.world * vello::kurbo::Point::new(g.size.x / 2.0, g.size.y / 2.0)
    };
    for id in ["top", "bottom"] {
        assert!(
            (center(id) - center("ring")).hypot() < 1.0,
            "{id}: {:?}",
            center(id)
        );
    }
    // The path's points are at `world * (p - origin)`: the wave starts at its first point.
    let w = g("wave");
    let start = w.world * (vello::kurbo::Point::new(0.0, 100.0) - w.origin);
    assert!(w.contains(start), "{start:?}");

    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    let px = render(&project, &mut renderer, &mut compositor, Time::ZERO);
    check("text_on_path", &px, px_size, &out_dir);
}

#[test]
fn a_text_moving_along_a_closed_path_keeps_its_box_and_an_overlong_one_stays_inside_it() {
    let geometry = |text: &str, path: serde_json::Value| {
        let project = scene_with(serde_json::json!([text_on_path(
            "t",
            text,
            60.0,
            [540.0, 960.0],
            path
        )]));
        assert!(
            project.validate(motioon_model::Brand::empty()).is_empty(),
            "{:?}",
            project.validate(motioon_model::Brand::empty())
        );
        let comp = project.main_composition().unwrap();
        compositor()
            .layer_geometry(&project, comp, &project.formats[0], Time::ZERO)
            .unwrap()[0]
            .clone()
    };
    let circle = |offset: f64| serde_json::json!({"shape": {"type": "ellipse", "size": [500, 500]}, "offset": offset});
    let (a, b) = (
        geometry("ROUND AND ROUND", circle(0.0)),
        geometry("ROUND AND ROUND", circle(0.5)),
    );
    for (p, q) in a.corners().iter().zip(&b.corners()) {
        assert!(
            (*p - *q).hypot() < 1.0,
            "{:?} vs {:?}",
            a.corners(),
            b.corners()
        );
    }

    // The box is the shape's; where the letters are is told apart, for the layout check.
    assert!(
        (a.size.x - 500.0).abs() < 1e-6 && (a.size.y - 500.0).abs() < 1e-6,
        "{:?}",
        a.size
    );
    let ink = a.ink.expect("letters around the circle");
    assert!(ink.y0 < 0.0, "outside the circle's top: {ink:?}");

    // Far longer than its line: the text runs on past the end, and that is where it draws.
    let short = serde_json::json!({"shape": {"type": "path", "points": [
        {"position": [0, 0]}, {"position": [200, 0]}]}});
    let long = geometry(
        "this text is much longer than the short line it sits on",
        short,
    );
    let drawn = long.drawn_corners();
    assert!(drawn[1].x - drawn[0].x > 1000.0, "{drawn:?}");
}

#[test]
fn a_fill_blends_with_the_fills_under_it_and_the_layers_below() {
    // A band of color, and over it: a box whose cyan fill multiplies the yellow one under it
    // (green), a box screened onto the band, and a word in difference.
    let band = serde_json::json!({
        "id": "blend-band", "kind": "shape", "shape": {"type": "rect", "size": [1080, 700]},
        "transform": {"position": [540, 960]},
        "fills": [{"type": "linear", "start": [0, 0.5], "end": [1, 0.5],
            "stops": [{"position": 0, "color": "#f97316"}, {"position": 1, "color": "#2563eb"}]}]
    });
    let multiplied = serde_json::json!({
        "id": "blend-multiplied", "kind": "shape", "shape": {"type": "rect", "size": [300, 300]},
        "transform": {"position": [270, 400]},
        "fills": ["#ffff00", {"type": "solid", "color": "#00ffff", "blend": "multiply"}]
    });
    let screened = serde_json::json!({
        "id": "blend-screened", "kind": "shape", "shape": {"type": "rect", "size": [300, 300]},
        "transform": {"position": [800, 960]},
        "fills": [{"type": "solid", "color": "#7c3aed", "blend": "screen"}]
    });
    let word = serde_json::json!({
        "id": "blend-word", "kind": "text", "text": "BLEND", "size": 200,
        "font": {"family": "Figtree", "weight": 800}, "align": "center",
        "transform": {"position": [400, 1000]},
        "fills": [{"type": "solid", "color": "#ffffff", "blend": "difference"}]
    });
    // An outline only, white in difference: the band shows inverted under it.
    let outlined = serde_json::json!({
        "id": "blend-outline", "kind": "shape", "shape": {"type": "rect", "size": [300, 200]},
        "transform": {"position": [540, 1150]}, "fills": [],
        "strokes": [{"type": "solid", "color": "#ffffff", "blend": "difference"}],
        "stroke": {"width": 40}
    });
    let project = scene_with(serde_json::json!([
        band, multiplied, screened, word, outlined
    ]));
    let issues = project.validate(motioon_model::Brand::empty());
    assert!(issues.is_empty(), "{issues:?}");
    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let mut compositor = compositor();
    let px = render(&project, &mut renderer, &mut compositor, Time::ZERO);
    // Yellow times cyan is green, in the middle of the multiplied box.
    let at = |x: f64, y: f64| {
        let (x, y) = ((x * SCALE) as usize, (y * SCALE) as usize);
        let i = (y * px_size.0 as usize + x) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    let green = at(270.0, 400.0);
    assert!(
        green[0] < 10 && green[1] > 245 && green[2] < 10,
        "{green:?}"
    );
    // The outline's left edge over the band: the band's color turned around by white
    // (the band next to it, at 330, is not).
    let band_there = at(330.0, 1150.0);
    let under = at(390.0, 1150.0);
    for c in 0..3 {
        assert!(
            (under[c] as i32 - (255 - band_there[c] as i32)).abs() < 30,
            "outline {under:?} over band {band_there:?}"
        );
    }
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    check("fill_blend", &px, px_size, &out_dir);
}

#[test]
fn an_effect_on_the_layer_turns_and_scales_with_it_and_one_on_the_canvas_does_not() {
    // Two boxes turned a quarter turn with the same shadow 80 below: on the layer the shadow
    // turns with the box (to its side), on the canvas it stays below. Under them a card turned
    // and scaled whose wave, vignette and grain are worked out on the card.
    let shadow = |space: &str| {
        serde_json::json!([{"type": "drop_shadow", "color": "#facc15", "offset": [0, 80],
            "blur": 0, "opacity": 1, "space": space}])
    };
    let turned = |id: &str, x: f64, space: &str| {
        serde_json::json!({
            "id": id, "kind": "shape", "shape": {"type": "rect", "size": [240, 240]},
            "transform": {"position": [x, 500], "rotation": 90},
            "fills": ["#2563eb"], "effects": shadow(space)
        })
    };
    let card = serde_json::json!({
        "id": "space-card", "kind": "shape", "shape": {"type": "rect", "size": [600, 360]},
        "transform": {"position": [540, 1300], "rotation": -20, "scale": [0.8, 0.8]},
        "fills": [{"type": "linear", "start": [0, 0.5], "end": [1, 0.5],
            "stops": [{"position": 0, "color": "#f472b6"}, {"position": 1, "color": "#22d3ee"}]}],
        "effects": [
            {"type": "wave", "amplitude": 16, "wavelength": 140, "speed": 0, "space": "layer"},
            {"type": "vignette", "amount": 0.8, "space": "layer"},
            {"type": "grain", "amount": 0.2, "size": 8, "space": "layer"}
        ]
    });
    let project = scene_with(serde_json::json!([
        turned("space-layer", 300.0, "layer"),
        turned("space-canvas", 780.0, "canvas"),
        card
    ]));
    let issues = project.validate(motioon_model::Brand::empty());
    assert!(issues.is_empty(), "{issues:?}");
    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let mut compositor = compositor();
    let px = render(&project, &mut renderer, &mut compositor, Time::ZERO);
    let yellow = |x: f64, y: f64| {
        let (x, y) = ((x * SCALE) as usize, (y * SCALE) as usize);
        let i = (y * px_size.0 as usize + x) * 4;
        px[i] > 150 && px[i + 1] > 150 && px[i + 2] < 100
    };
    // On the canvas: below the box (its bottom edge at 620, the shadow's at 700).
    assert!(yellow(780.0, 660.0), "the canvas shadow falls below");
    // On the layer: not below, but beside the box (80 to one side).
    assert!(!yellow(300.0, 660.0), "the layer's shadow is not below");
    assert!(
        yellow(130.0, 500.0) || yellow(470.0, 500.0),
        "the layer's shadow turned to the box's side"
    );
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    check("effect_space", &px, px_size, &out_dir);
}

#[test]
fn a_blending_layer_in_a_precomp_mixes_with_the_precomps_own_layers() {
    // In a precomp: a yellow band and over it a cyan box in multiply (green where they meet).
    // The precomp sits over a red band of the main composition, so what is under the precomp
    // must not reach the box: inside, the precomp's layers are a picture of their own.
    let mut doc = serde_json::to_value(scene_with(serde_json::json!([
        {"id": "pc-under", "kind": "shape", "shape": {"type": "rect", "size": [1080, 600]},
         "transform": {"position": [540, 960]}, "fills": ["#ff0000"]},
        {"id": "pc-group", "kind": "precomp", "comp": "pc-inner",
         "transform": {"position": [540, 960]}}
    ])))
    .unwrap();
    doc["compositions"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "pc-inner", "duration": "4s", "layers": [
                {"id": "pc-band", "kind": "shape", "shape": {"type": "rect", "size": [800, 300]},
                 "transform": {"position": [540, 960]}, "fills": ["#ffff00"]},
                {"id": "pc-box", "kind": "shape", "shape": {"type": "rect", "size": [200, 600]},
                 "transform": {"position": [540, 960]}, "fills": ["#00ffff"], "blend": "multiply"}
            ]
        }));
    let project: Project = serde_json::from_value(doc).unwrap();
    let issues = project.validate(motioon_model::Brand::empty());
    assert!(issues.is_empty(), "{issues:?}");
    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let mut compositor = compositor();
    let px = render(&project, &mut renderer, &mut compositor, Time::ZERO);
    let at = |x: f64, y: f64| {
        let (x, y) = ((x * SCALE) as usize, (y * SCALE) as usize);
        let i = (y * px_size.0 as usize + x) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    // The box over the yellow band: yellow times cyan.
    let met = at(540.0, 960.0);
    // The box past the band, over the red of the main composition: the precomp's own
    // transparent pixels times cyan is cyan; red would show through as black.
    let past = at(540.0, 960.0 - 250.0);
    eprintln!("met {met:?} past {past:?}");
    assert!(met[0] < 10 && met[1] > 245 && met[2] < 10, "{met:?}");
    assert!(past[0] < 10 && past[1] > 245 && past[2] > 245, "{past:?}");
}

#[test]
fn a_pass_through_precomp_lets_its_layers_blend_with_what_is_under_it() {
    // The same precomp twice over a red band: a yellow band, a tall cyan box in multiply and a
    // white bar wider than the precomp. Normal (left): the box multiplies only the precomp's
    // own band, cyan where the precomp has nothing. Pass through (right): it multiplies the
    // red under the precomp too (black there). Both clip the bar to their box.
    let group = |id: &str, x: f64, blend: &str| {
        serde_json::json!({"id": id, "kind": "precomp", "comp": "pt-inner", "blend": blend,
            "transform": {"position": [x, 960], "scale": [0.45, 0.45]}})
    };
    let mut doc = serde_json::to_value(scene_with(serde_json::json!([
        {"id": "pt-under", "kind": "shape", "shape": {"type": "rect", "size": [1080, 700]},
         "transform": {"position": [540, 960]}, "fills": ["#ff0000"]},
        group("pt-normal", 270.0, "normal"),
        group("pt-through", 810.0, "pass_through")
    ])))
    .unwrap();
    doc["compositions"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "pt-inner", "duration": "4s", "layers": [
                {"id": "pt-band", "kind": "shape", "shape": {"type": "rect", "size": [1080, 300]},
                 "transform": {"position": [540, 960]}, "fills": ["#ffff00"]},
                {"id": "pt-box", "kind": "shape", "shape": {"type": "rect", "size": [300, 1900]},
                 "transform": {"position": [540, 960]}, "fills": ["#00ffff"], "blend": "multiply"},
                {"id": "pt-bar", "kind": "shape", "shape": {"type": "rect", "size": [3000, 100]},
                 "transform": {"position": [540, 1600]}, "fills": ["#ffffff"]}
            ]
        }));
    let project: Project = serde_json::from_value(doc).unwrap();
    let issues = project.validate(motioon_model::Brand::empty());
    assert!(issues.is_empty(), "{issues:?}");
    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let mut compositor = compositor();
    let px = render(&project, &mut renderer, &mut compositor, Time::ZERO);
    let at = |x: f64, y: f64| {
        let (x, y) = ((x * SCALE) as usize, (y * SCALE) as usize);
        let i = (y * px_size.0 as usize + x) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    // Over the precomp's own band, both: yellow times cyan.
    for x in [270.0, 810.0] {
        let met = at(x, 960.0);
        assert!(met[0] < 10 && met[1] > 245 && met[2] < 10, "{x}: {met:?}");
    }
    // Over the red only.
    let normal = at(270.0, 1140.0);
    assert!(
        normal[0] < 10 && normal[1] > 245 && normal[2] > 245,
        "normal: {normal:?}"
    );
    let through = at(810.0, 1140.0);
    assert!(through.iter().all(|&c| c < 10), "pass through: {through:?}");
    // Between the two boxes the bar is clipped away: the red shows.
    let between = at(540.0, 960.0 + 640.0 * 0.45);
    assert!(between[0] > 245 && between[1] < 10, "clipped: {between:?}");
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    check("pass_through", &px, px_size, &out_dir);
}

#[test]
fn a_custom_shader_draws_on_the_layer_through_layer_pos() {
    // Stripes worked out with layer_pos on a card turned 30° and scaled to half: they run
    // across the card's own width, 40 of its units each (20 px on screen), turned with it.
    let bundle = std::env::temp_dir().join(format!("motioon-shader-space-{}", std::process::id()));
    std::fs::create_dir_all(bundle.join("shaders")).unwrap();
    std::fs::write(
        bundle.join("shaders/stripes.wgsl"),
        "// @param width 40\n\
         fn effect(pos: vec2<f32>) -> vec4<f32> {\n\
             let c = sample(pos);\n\
             let q = layer_pos(pos);\n\
             let bright = step(0.5, fract(q.x / width()));\n\
             // area_pos takes the place on the layer back to the pixel.\n\
             let same = sample(area_pos(q));\n\
             return vec4<f32>(same.rgb * (0.4 + 0.6 * bright), c.a);\n\
         }\n",
    )
    .unwrap();
    let project = scene_with(serde_json::json!([
        {"id": "striped", "kind": "shape", "shape": {"type": "rect", "size": [600, 400]},
         "transform": {"position": [540, 700], "rotation": 30, "scale": [0.5, 0.5]},
         "fills": ["#ffffff"],
         "effects": [{"type": "shader", "name": "stripes", "space": "layer"}]}
    ]));
    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let mut compositor = Compositor::new();
    compositor.set_asset_root(bundle.clone());
    let px = render(&project, &mut renderer, &mut compositor, Time::ZERO);
    let _ = std::fs::remove_dir_all(&bundle);
    assert!(
        compositor.render_errors().is_empty(),
        "{:?}",
        compositor.render_errors()
    );
    // A point of the card at its own (x, 200), from its center (300, 200), on screen.
    let on_card = |x: f64| {
        let (s, c) = 30f64.to_radians().sin_cos();
        let d = (x - 300.0) * 0.5;
        let (sx, sy) = (540.0 + d * c, 700.0 + d * s);
        let i = ((sy * SCALE) as usize * px_size.0 as usize + (sx * SCALE) as usize) * 4;
        px[i] as i32
    };
    // Bright from 300 to 320 on the card, dark from 320 to 340.
    let (bright, dark) = (on_card(310.0), on_card(330.0));
    assert!(bright > 230 && dark < 130, "bright {bright}, dark {dark}");
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    check("shader_space", &px, px_size, &out_dir);
}

/// Renders `layers` as the main composition, with `extra` compositions, at time zero.
fn render_layers(layers: serde_json::Value, extra: &[serde_json::Value]) -> (Vec<u8>, (u32, u32)) {
    render_project(&layers_project(layers, extra))
}

/// `layers` as the main composition of a valid project, with `extra` compositions.
fn layers_project(layers: serde_json::Value, extra: &[serde_json::Value]) -> Project {
    let mut doc = serde_json::to_value(scene_with(layers)).unwrap();
    for comp in extra {
        doc["compositions"]
            .as_array_mut()
            .unwrap()
            .push(comp.clone());
    }
    let project: Project = serde_json::from_value(doc).unwrap();
    let issues = project.validate(motioon_model::Brand::empty());
    assert!(issues.is_empty(), "{issues:?}");
    project
}

/// The project's main composition at time zero, in its first format.
fn render_project(project: &Project) -> (Vec<u8>, (u32, u32)) {
    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let mut compositor = compositor();
    (
        render(project, &mut renderer, &mut compositor, Time::ZERO),
        px_size,
    )
}

#[test]
fn a_pass_through_precomp_with_blended_paints_comes_back_from_a_save_the_same() {
    // Every blend this night added, in one document: a passing precomp, inside it a shape
    // with a blended fill and a blended stroke, over a layer it blends with. Saved and loaded,
    // the document and its frame are the same.
    let inner = serde_json::json!({"id": "rt-inner", "duration": "4s", "layers": [
        {"id": "rt-card", "kind": "shape", "shape": {"type": "rect", "size": [500, 300], "radius": 30},
         "transform": {"position": [540, 960]},
         "fills": ["#334155", {"type": "solid", "color": "#22c55e", "opacity": 0.8, "blend": "screen"}],
         "strokes": [{"type": "solid", "color": "#f97316", "blend": "difference"}],
         "stroke": {"width": 12}}
    ]});
    let project = layers_project(
        serde_json::json!([
            {"id": "rt-under", "kind": "shape", "shape": {"type": "ellipse", "size": [420, 420]},
             "transform": {"position": [540, 960]}, "fills": ["#e11d48"]},
            {"id": "rt-group", "kind": "precomp", "comp": "rt-inner", "blend": "pass_through",
             "transform": {"position": [540, 960]}}
        ]),
        &[inner],
    );
    let dir = std::env::temp_dir().join(format!("motioon-roundtrip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("project.json");
    project.save(&file).unwrap();
    let loaded = Project::load(&file, None).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let saved = serde_json::to_value(&project).unwrap();
    assert_eq!(serde_json::to_value(&loaded).unwrap(), saved);
    let text = saved.to_string();
    for kept in ["\"pass_through\"", "\"screen\"", "\"difference\""] {
        assert!(text.contains(kept), "{kept} lost on save: {text}");
    }
    let (before, size) = render_project(&project);
    let (after, _) = render_project(&loaded);
    assert!(
        before == after,
        "the loaded document draws differently ({size:?})"
    );
}

#[test]
fn a_blended_fill_inside_a_pass_through_precomp_stays_on_its_shape() {
    // A green circle screened onto the dark background, inside a passing precomp. Once its
    // blend layer covered the whole frame and the frame came out white.
    let inner = serde_json::json!({"id": "pt-blend-inner", "duration": "4s", "layers": [
        {"id": "pt-blend-dot", "kind": "shape", "shape": {"type": "ellipse", "size": [200, 200]},
         "transform": {"position": [540, 960]},
         "fills": [{"type": "solid", "color": "#00ff00", "blend": "screen"}]}
    ]});
    let (px, (w, _)) = render_layers(
        serde_json::json!([{"id": "pt-blend-group", "kind": "precomp", "comp": "pt-blend-inner",
            "blend": "pass_through", "transform": {"position": [540, 960]}}]),
        &[inner],
    );
    let at = |x: f64, y: f64| {
        let i = (((y * SCALE) as usize) * w as usize + (x * SCALE) as usize) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    // The background (#1e1b4b) everywhere but the circle.
    for (x, y) in [(60.0, 60.0), (1000.0, 1800.0), (540.0, 600.0)] {
        assert_eq!(at(x, y), [0x1e, 0x1b, 0x4b], "background at {x},{y}");
    }
    // The circle: green screened over it.
    let dot = at(540.0, 960.0);
    assert!(dot[1] > 245 && dot[0] < 60 && dot[2] > 60, "{dot:?}");
}

#[test]
fn a_precomp_of_plain_layers_draws_like_the_layers_themselves() {
    // Layers that blend nothing: in a precomp or straight in the composition, the same frame.
    let layers = serde_json::json!([
        {"id": "pl-card", "kind": "shape", "shape": {"type": "rect", "size": [600, 400], "radius": 40},
         "transform": {"position": [540, 900], "rotation": 12},
         "fills": [{"type": "linear", "start": [0, 0], "end": [1, 1],
            "stops": [{"position": 0, "color": "#f97316"}, {"position": 1, "color": "#2563eb"}]}],
         "strokes": ["#ffffff"], "stroke": {"width": 8}},
        {"id": "pl-dot", "kind": "shape", "shape": {"type": "ellipse", "size": [160, 160]},
         "transform": {"position": [700, 820]}, "opacity": 0.7, "fills": ["#22c55e"]}
    ]);
    let (flat, size) = render_layers(layers.clone(), &[]);
    let (nested, _) = render_layers(
        serde_json::json!([{"id": "pl-group", "kind": "precomp", "comp": "pl-inner",
            "transform": {"position": [540, 960]}}]),
        &[serde_json::json!({"id": "pl-inner", "duration": "4s", "layers": layers})],
    );
    let off = flat
        .iter()
        .zip(&nested)
        .filter(|(a, b)| (**a as i32 - **b as i32).abs() > 1)
        .count();
    assert_eq!(
        off,
        0,
        "{off} of {} bytes differ by more than 1 ({size:?})",
        flat.len()
    );
}

#[test]
fn a_blending_layer_past_a_pass_through_box_blends_inside_it_and_is_cut_at_its_edge() {
    // A passing precomp at half size over red. Inside it a green circle screened, sitting on
    // the box's right edge, and a blue bar wider than the box. Inside the box the circle
    // screens the red (yellow); past the edge neither it nor the bar is drawn.
    let inner = serde_json::json!({"id": "pt-edge-inner", "duration": "4s", "layers": [
        {"id": "pt-edge-dot", "kind": "shape", "shape": {"type": "ellipse", "size": [400, 400]},
         "transform": {"position": [1080, 960]},
         "fills": [{"type": "solid", "color": "#00ff00", "blend": "screen"}]},
        {"id": "pt-edge-bar", "kind": "shape", "shape": {"type": "rect", "size": [3000, 40]},
         "transform": {"position": [540, 1400]}, "fills": ["#0000ff"]}
    ]});
    let (px, (w, _)) = render_layers(
        serde_json::json!([
            {"id": "pt-edge-red", "kind": "shape", "shape": {"type": "rect", "size": [1080, 1920]},
             "transform": {"position": [540, 960]}, "fills": ["#ff0000"]},
            {"id": "pt-edge-group", "kind": "precomp", "comp": "pt-edge-inner",
             "blend": "pass_through", "transform": {"position": [540, 960], "scale": [0.5, 0.5]}}
        ]),
        &[inner],
    );
    let at = |x: f64, y: f64| {
        let i = (((y * SCALE) as usize) * w as usize + (x * SCALE) as usize) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    // The box runs from x 270 to 810. The circle's center is on its right edge.
    assert_eq!(
        at(760.0, 960.0),
        [255, 255, 0],
        "screened over the red inside the box"
    );
    assert_eq!(at(860.0, 960.0), [255, 0, 0], "cut at the box's edge");
    // The bar, at y 1180: inside the box, past it.
    assert_eq!(at(540.0, 1180.0), [0, 0, 255], "the bar inside the box");
    assert_eq!(
        at(900.0, 1180.0),
        [255, 0, 0],
        "the bar cut at the box's edge"
    );
}

#[test]
fn a_blended_fill_of_a_text_with_an_inside_outline_still_blends_with_what_is_under_it() {
    // A text in multiply over a yellow band, once without an outline and once with an
    // outline inside the letters: inside a letter, away from the outline, both multiply.
    let word = |id: &str, y: f64, outline: bool| {
        let mut t = serde_json::json!({
            "id": id, "kind": "text", "text": "IIII", "size": 300,
            "font": {"family": "Figtree", "weight": 900}, "align": "center",
            "transform": {"position": [540, y]},
            "fills": [{"type": "solid", "color": "#00ffff", "blend": "multiply"}]
        });
        if outline {
            t["strokes"] = serde_json::json!(["#ff00ff"]);
            t["stroke"] = serde_json::json!({"width": 6, "align": "inside"});
        }
        t
    };
    let (px, (w, _)) = render_layers(
        serde_json::json!([
            {"id": "io-band", "kind": "shape", "shape": {"type": "rect", "size": [1080, 1920]},
             "transform": {"position": [540, 960]}, "fills": ["#ffff00"]},
            word("io-plain", 600.0, false),
            word("io-outlined", 1200.0, true)
        ]),
        &[],
    );
    let at = |x: f64, y: f64| {
        let i = (((y * SCALE) as usize) * w as usize + (x * SCALE) as usize) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    // Find a column inside a letter of the plain word: green (yellow times cyan).
    let x = (300..780)
        .map(|x| x as f64)
        .find(|&x| at(x, 600.0)[0] < 30 && at(x + 6.0, 600.0)[0] < 30 && at(x - 6.0, 600.0)[0] < 30)
        .expect("a letter's stem in the plain word");
    let plain = at(x, 600.0);
    assert!(plain[1] > 220 && plain[2] < 40, "plain multiply: {plain:?}");
    let outlined = at(x, 1200.0);
    assert!(
        outlined[0] < 40 && outlined[1] > 220 && outlined[2] < 40,
        "with an inside outline the fill still multiplies: {outlined:?}"
    );
    // And the outline is there, inside the letters.
    let magenta = (300..780).any(|x| {
        let p = at(x as f64, 1200.0);
        p[0] > 200 && p[1] < 80 && p[2] > 200
    });
    assert!(magenta, "the inside outline is drawn");
}

#[test]
fn a_pass_through_precomp_inside_another_is_cut_at_both_boxes() {
    // An outer passing precomp at half size holds an inner passing precomp moved right, which
    // holds a blue bar across the whole canvas. Where the inner box reaches past the outer
    // one, the bar must not show.
    let inner = serde_json::json!({"id": "nest-inner", "duration": "4s", "layers": [
        {"id": "nest-bar", "kind": "shape", "shape": {"type": "rect", "size": [1080, 200]},
         "transform": {"position": [540, 960]}, "fills": ["#0000ff"]}
    ]});
    let outer = serde_json::json!({"id": "nest-outer", "duration": "4s", "layers": [
        {"id": "nest-in", "kind": "precomp", "comp": "nest-inner", "blend": "pass_through",
         "transform": {"position": [1040, 960]}}
    ]});
    let (px, (w, _)) = render_layers(
        serde_json::json!([
            {"id": "nest-out", "kind": "precomp", "comp": "nest-outer", "blend": "pass_through",
             "transform": {"position": [540, 960], "scale": [0.5, 0.5]}}
        ]),
        &[inner, outer],
    );
    let at = |x: f64, y: f64| {
        let i = (((y * SCALE) as usize) * w as usize + (x * SCALE) as usize) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    // The outer box spans x 270..810 on screen; the inner one (moved 500 right inside it, at
    // half size) reaches to about 1060.
    assert_eq!(at(700.0, 960.0), [0, 0, 255], "the bar inside both boxes");
    assert_eq!(
        at(900.0, 960.0),
        [0x1e, 0x1b, 0x4b],
        "past the outer box: background"
    );
}

#[test]
fn a_blended_outline_inside_a_text_blends_with_what_is_under_it() {
    // A white outline inside the letters in difference, over a yellow band: where the outline
    // is, white minus yellow is blue (as a difference does), not white.
    let (px, (w, _)) = render_layers(
        serde_json::json!([
            {"id": "ib-band", "kind": "shape", "shape": {"type": "rect", "size": [1080, 1920]},
             "transform": {"position": [540, 960]}, "fills": ["#ffff00"]},
            {"id": "ib-word", "kind": "text", "text": "IIII", "size": 300,
             "font": {"family": "Figtree", "weight": 900}, "align": "center",
             "transform": {"position": [540, 900]}, "fills": [],
             "strokes": [{"type": "solid", "color": "#ffffff", "blend": "difference"}],
             "stroke": {"width": 14, "align": "inside"}}
        ]),
        &[],
    );
    let at = |x: f64, y: f64| {
        let i = (((y * SCALE) as usize) * w as usize + (x * SCALE) as usize) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    let row: Vec<[u8; 3]> = (200..880).map(|x| at(x as f64, 900.0)).collect();
    assert!(
        row.iter().any(|p| p[0] < 40 && p[1] < 40 && p[2] > 215),
        "the outline in difference turns the yellow blue somewhere along the letters"
    );
    assert!(
        !row.iter().any(|p| p.iter().all(|c| *c > 230)),
        "no plain white outline"
    );
}

#[test]
fn a_crossfade_and_a_push_at_a_cut_show_both_sides_halfway() {
    // At 1.5 s, halfway through one-second transitions at a cut at 1 s. Top half: red going
    // on under blue fading in (a crossfade). Bottom half: green pushed out to the left by
    // yellow coming in from the right.
    let band = |id: &str, color: &str, y: f64, start: f64, extra: serde_json::Value| {
        let mut l = serde_json::json!({
            "id": id, "kind": "shape", "shape": {"type": "rect", "size": [1080, 960]},
            "transform": {"position": [540, y]}, "fills": [color],
            "start": start, "duration": 2,
        });
        l.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        l
    };
    let linear = |kind: &str| serde_json::json!({"kind": kind, "duration": 1, "ease": "linear"});
    let project = layers_project(
        serde_json::json!([
            band("red", "#ff0000", 480.0, 0.0, serde_json::json!({})),
            band(
                "blue",
                "#0000ff",
                480.0,
                1.0,
                serde_json::json!({"transition_in": linear("fade")})
            ),
            band(
                "green",
                "#00ff00",
                1440.0,
                0.0,
                serde_json::json!({"transition_out": linear("slide_left")})
            ),
            band(
                "yellow",
                "#ffff00",
                1440.0,
                1.0,
                serde_json::json!({"transition_in": linear("slide_left")})
            ),
        ]),
        &[],
    );
    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let mut compositor = compositor();
    let px = render(
        &project,
        &mut renderer,
        &mut compositor,
        Time::from_secs_f64(1.5),
    );
    let at = |x: f64, y: f64| {
        let (x, y) = ((x * SCALE) as usize, (y * SCALE) as usize);
        let i = (y * px_size.0 as usize + x) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    let mixed = at(540.0, 480.0);
    assert!(
        (100..160).contains(&mixed[0]) && mixed[1] < 10 && (100..160).contains(&mixed[2]),
        "half blue over red: {mixed:?}"
    );
    let left = at(270.0, 1440.0);
    let right = at(810.0, 1440.0);
    assert!(
        left[0] < 10 && left[1] > 245,
        "green on the left half: {left:?}"
    );
    assert!(
        right[0] > 245 && right[1] > 245 && right[2] < 10,
        "yellow on the right: {right:?}"
    );
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    check("transitions", &px, px_size, &out_dir);
}

#[test]
fn a_wipe_shows_the_part_of_the_frame_its_edge_has_crossed() {
    // At 1.5 s, half way through a one-second wipe to the left at a cut at 1 s: blue has
    // covered the right half of red; a disc on it is cut by the same edge.
    let project = layers_project(
        serde_json::json!([
            {"id": "wipe-red", "kind": "shape", "shape": {"type": "rect", "size": [1080, 1920]},
                "transform": {"position": [540, 960]}, "fills": ["#ff0000"], "duration": 2},
            {"id": "wipe-blue", "kind": "shape", "shape": {"type": "rect", "size": [1080, 1920]},
                "transform": {"position": [540, 960]}, "fills": ["#0000ff"],
                "start": 1, "duration": 2,
                "transition_in": {"kind": "wipe_left", "duration": 1, "ease": "linear"}},
            {"id": "wipe-disc", "kind": "shape", "shape": {"type": "ellipse", "size": [400, 400]},
                "transform": {"position": [540, 960]}, "fills": ["#ffff00"],
                "start": 1, "duration": 2,
                "transition_in": {"kind": "wipe_left", "duration": 1, "ease": "linear"}},
        ]),
        &[],
    );
    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let mut compositor = compositor();
    let px = render(
        &project,
        &mut renderer,
        &mut compositor,
        Time::from_secs_f64(1.5),
    );
    let at = |x: f64, y: f64| {
        let (x, y) = ((x * SCALE) as usize, (y * SCALE) as usize);
        let i = (y * px_size.0 as usize + x) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    assert_eq!(at(270.0, 300.0), [255, 0, 0], "red still on the left");
    assert_eq!(at(810.0, 300.0), [0, 0, 255], "blue on the right");
    assert_eq!(
        at(500.0, 960.0),
        [255, 0, 0],
        "the disc's left half not shown yet"
    );
    assert_eq!(at(580.0, 960.0), [255, 255, 0], "its right half shown");
    let out_dir = std::env::temp_dir().join("motioon-golden");
    std::fs::create_dir_all(&out_dir).unwrap();
    check("transition_wipe", &px, px_size, &out_dir);
}

#[test]
fn a_blending_layer_under_a_wipe_still_blends_with_what_is_below() {
    // Half way through a wipe to the left, a yellow rectangle multiplied over blue: where it
    // shows (the right half) it is black, blue times yellow; where it does not yet, blue.
    let project = layers_project(
        serde_json::json!([
            {"id": "wb-under", "kind": "shape", "shape": {"type": "rect", "size": [1080, 1920]},
                "transform": {"position": [540, 960]}, "fills": ["#0000ff"]},
            {"id": "wb-over", "kind": "shape", "shape": {"type": "rect", "size": [1080, 1000]},
                "transform": {"position": [540, 500]}, "fills": ["#ffff00"], "blend": "multiply",
                "transition_in": {"kind": "wipe_left", "duration": 1, "ease": "linear"}},
            {"id": "wb-paint", "kind": "shape", "shape": {"type": "rect", "size": [1080, 400]},
                "transform": {"position": [540, 1600]},
                "fills": [{"type": "solid", "color": "#ffff00", "blend": "multiply"}],
                "transition_in": {"kind": "wipe_left", "duration": 1, "ease": "linear"}},
            {"id": "wb-group", "kind": "precomp", "comp": "wb-inner", "blend": "pass_through",
                "transform": {"position": [540, 960]},
                "transition_in": {"kind": "wipe_left", "duration": 1, "ease": "linear"}},
        ]),
        &[
            serde_json::json!({"id": "wb-inner", "duration": "4s", "layers": [
                {"id": "wb-inner-box", "kind": "shape", "shape": {"type": "rect", "size": [1080, 300]},
                    "transform": {"position": [540, 1150]}, "fills": ["#ffff00"], "blend": "multiply"}
            ]}),
        ],
    );
    let format = project.formats[0].clone();
    let px_size = (
        (format.width as f64 * SCALE) as u32,
        (format.height as f64 * SCALE) as u32,
    );
    let mut renderer = FrameRenderer::new(px_size.0, px_size.1).unwrap();
    let mut compositor = compositor();
    let px = render(
        &project,
        &mut renderer,
        &mut compositor,
        Time::from_secs_f64(0.5),
    );
    let at = |x: f64, y: f64| {
        let (x, y) = ((x * SCALE) as usize, (y * SCALE) as usize);
        let i = (y * px_size.0 as usize + x) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    assert_eq!(at(270.0, 300.0), [0, 0, 255], "not wiped in yet: blue");
    assert_eq!(
        at(810.0, 300.0),
        [0, 0, 0],
        "the layer's blend: blue times yellow"
    );
    assert_eq!(
        at(270.0, 1600.0),
        [0, 0, 255],
        "a blended fill not wiped in yet: blue"
    );
    assert_eq!(
        at(810.0, 1600.0),
        [0, 0, 0],
        "a blended fill wiped in blends too"
    );
    // A pass-through precomp's layer blends with what is under the precomp, wiped or not.
    assert_eq!(at(270.0, 1150.0), [0, 0, 255], "the group not wiped in yet");
    assert_eq!(at(810.0, 1150.0), [0, 0, 0], "its multiplied box over blue");
}
