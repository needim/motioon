//! Regression: a miter-joined stroke on a large rounded rectangle must not leak outside the
//! shape. vello's GPU stroker computed a runaway miter point for the nearly collinear join
//! between a corner curve and a long edge, painting a band to the right edge of the frame
//! (seen on the hello example's app window). See `shapes::stroke_path`.

use motioon_engine::{Compositor, FrameRenderer, PixelOrder};
use motioon_model::{Project, Time};

#[test]
fn a_miter_stroke_on_a_rounded_rect_paints_nothing_outside_it() {
    let project: Project = serde_json::from_value(serde_json::json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "name": "stroke join",
        "formats": [{ "id": "16x9", "name": "Landscape", "width": 1920, "height": 1080 }],
        "main": "main",
        "compositions": [{
            "id": "main",
            "name": "Main",
            "duration": "1s",
            "background": "#000000",
            "layers": [{
                "id": "win",
                "name": "Window",
                "kind": "shape",
                "shape": { "type": "rect", "size": [1440.0, 780.0], "radius": 20.0 },
                "fill": "#ffffff",
                "stroke": { "color": "#e4e4ec", "width": 2.0 },
                "transform": { "anchor": [0.5, 0.5], "position": [960.0, 590.0] }
            }]
        }]
    }))
    .expect("project");
    let comp = project.main_composition().unwrap();
    let (w, h) = (1920usize, 1080usize);
    let mut renderer = FrameRenderer::new(w as u32, h as u32).unwrap();
    let mut compositor = Compositor::new();
    let mut bgra = Vec::new();
    renderer
        .render(
            PixelOrder::Bgra,
            |s| compositor.build_scene(s, &project, comp, &project.formats[0], Time::ZERO, 1.0),
            &mut bgra,
        )
        .unwrap();
    // The shape spans x 240..1680, y 200..980 (+1 px of stroke). Everything right of it and
    // above / below it must stay black.
    let mut leaked = 0;
    for y in 0..h {
        for x in 0..w {
            let inside = (236..=1684).contains(&x) && (196..=984).contains(&y);
            if inside {
                continue;
            }
            let i = (y * w + x) * 4;
            if bgra[i] as u32 + bgra[i + 1] as u32 + bgra[i + 2] as u32 > 60 {
                leaked += 1;
            }
        }
    }
    assert_eq!(leaked, 0, "{leaked} pixels painted outside the shape");
}
