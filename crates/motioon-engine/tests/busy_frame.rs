//! Regression: vello's buffers have fixed sizes, and a frame that needs more than they hold
//! (hundreds of layers across a 1080p or 4K frame: the wall of cards of a launch film) was
//! skipped whole without an error. The frame before stayed in the texture, so an export
//! repeated it: the video froze for half a second, then jumped. Such a frame is drawn again
//! in bands (see `FrameRenderer::render`).

use motioon_engine::{FrameRenderer, PixelOrder};
use vello::kurbo::{Affine, Rect};
use vello::peniko::{Color, Fill};

/// Draws `layers` rectangles over the whole frame, the last one red, and returns the frame.
fn draw(renderer: &mut FrameRenderer, layers: usize, top: Color) -> Vec<u8> {
    let mut rgba = Vec::new();
    renderer
        .render(
            PixelOrder::Rgba,
            |target| {
                let frame = Rect::new(0.0, 0.0, target.width as f64, target.height as f64);
                for i in 0..layers {
                    let grey = Color::from_rgb8((i % 200) as u8, 40, 40);
                    target
                        .scene
                        .fill(Fill::NonZero, Affine::IDENTITY, grey, None, &frame);
                }
                target
                    .scene
                    .fill(Fill::NonZero, Affine::IDENTITY, top, None, &frame);
                Ok(())
            },
            &mut rgba,
        )
        .unwrap();
    rgba
}

#[test]
fn a_frame_too_busy_for_one_pass_is_drawn_whole_and_not_the_frame_before() {
    let (w, h) = (1920u32, 1080u32);
    let mut renderer = FrameRenderer::new(w, h).unwrap();
    let blue = Color::from_rgb8(0, 0, 255);
    let red = Color::from_rgb8(255, 0, 0);
    let first = draw(&mut renderer, 1, blue);
    assert_eq!(&first[..4], &[0, 0, 255, 255]);
    // 400 layers over 8,160 tiles each need about 3.3 million tiles; vello holds 2.1 million.
    let busy = draw(&mut renderer, 400, red);
    for y in [0, h / 2, h - 1] {
        for x in [0, w / 2, w - 1] {
            let at = ((y * w + x) * 4) as usize;
            assert_eq!(
                &busy[at..at + 4],
                &[255, 0, 0, 255],
                "pixel {x},{y}: the busy frame must be drawn, not left as the frame before"
            );
        }
    }
}
