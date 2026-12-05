//! Reusing what a layer's effects produced on the frame before.
//!
//! A layer with effects is drawn into a scene of its own, rendered into a texture and run
//! through its effect passes (`effects.rs`) every frame. When nothing about it changed (the
//! same drawing, the same effect values, the same size) the texture from the frame before
//! already holds the result, and the work is skipped: a title with a shadow that stands
//! still, a blurred photo, a graded still.
//!
//! The key is a hash of the layer's encoded scene (every path, glyph, transform, color and
//! image it draws, an image by its id: a new video frame is a new image), its effects with
//! their current values, and the size. Anything that changes the pixels changes one of these,
//! so there is nothing to invalidate by hand. A layer whose scene holds the result of another
//! layer's effects (effects inside a precomp) takes that layer's key into its own.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use vello::Scene;
use vello::low_level::vello_encoding::Patch;

use crate::effects::GpuEffect;

/// The key of one layer with effects. `done`: keys of the layers rendered before it in this
/// frame, by the id of their placeholder image.
pub(crate) fn job_key(
    scene: &Scene,
    effects: &[GpuEffect],
    size: (u32, u32),
    done: &HashMap<u64, u64>,
) -> u64 {
    let mut h = DefaultHasher::new();
    size.hash(&mut h);
    for e in effects {
        match e {
            // The source is known by its hash; the rest by value.
            GpuEffect::Custom {
                key,
                params,
                time,
                scale,
                ..
            } => (
                *key,
                params.map(f32::to_bits),
                time.to_bits(),
                scale.to_bits(),
            )
                .hash(&mut h),
            other => format!("{other:?}").hash(&mut h),
        }
    }
    let e = scene.encoding();
    e.path_tags.iter().for_each(|t| t.0.hash(&mut h));
    e.path_data.hash(&mut h);
    e.draw_tags.iter().for_each(|t| t.0.hash(&mut h));
    e.draw_data.hash(&mut h);
    for t in &e.transforms {
        (t.matrix.map(f32::to_bits), t.translation.map(f32::to_bits)).hash(&mut h);
    }
    format!("{:?}", e.styles).hash(&mut h);
    (e.n_paths, e.n_path_segments, e.n_clips, e.n_open_clips).hash(&mut h);
    let r = &e.resources;
    format!("{:?}", r.color_stops).hash(&mut h);
    for g in &r.glyphs {
        (g.id, g.x.to_bits(), g.y.to_bits()).hash(&mut h);
    }
    for run in &r.glyph_runs {
        (
            run.font.data.id(),
            run.font.index,
            run.font_size.to_bits(),
            run.hint,
        )
            .hash(&mut h);
        format!(
            "{:?}{:?}{:?}{:?}{:?}",
            run.transform, run.glyph_transform, run.brush_transform, run.style, run.font_embolden
        )
        .hash(&mut h);
        (run.glyphs.clone(), run.normalized_coords.clone()).hash(&mut h);
    }
    r.normalized_coords.iter().for_each(|c| c.hash(&mut h));
    for p in &r.patches {
        match p {
            Patch::Ramp {
                draw_data_offset,
                stops,
                extend,
                interpolation_alpha_space,
            } => {
                (0u8, draw_data_offset, stops.clone()).hash(&mut h);
                format!("{extend:?}{interpolation_alpha_space:?}").hash(&mut h);
            }
            Patch::GlyphRun { index } => (1u8, index).hash(&mut h),
            Patch::Image {
                draw_data_offset,
                image,
            } => {
                let id = image.data.id();
                (2u8, draw_data_offset, id, image.width, image.height).hash(&mut h);
                format!("{:?}{:?}", image.format, image.alpha_type).hash(&mut h);
                // Another layer's effects drawn in here: what they hold now.
                done.get(&id).hash(&mut h);
            }
        }
    }
    h.finish()
}
