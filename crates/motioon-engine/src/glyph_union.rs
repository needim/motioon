//! Glyph outlines as one shape per glyph, for text outlines.
//!
//! Many fonts (most of Google Fonts) build a glyph from overlapping parts: an "N" is two stems
//! and a diagonal, each its own contour. Filling hides the overlaps, but stroking the contours
//! draws the edges that run through the inside of the letter. Outlines drawn on top of the
//! fill (center, inside) therefore stroke the union of the contours instead.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use i_overlay::core::fill_rule::FillRule;
use i_overlay::float::simplify::SimplifyShape;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::types::F2Dot14;
use skrifa::{FontRef, GlyphId, MetadataProvider};
use vello::kurbo::{self, BezPath, PathEl};

/// Outlines are extracted at this size and scaled down to one em, so the flattening
/// tolerance below is a fraction of a pixel at any text size we draw.
const EM: f64 = 1000.0;
const TOLERANCE: f64 = 0.05;
/// Outlines kept per thread; the cache is cleared when it grows past this.
const CACHE: usize = 4096;

type Key = (u64, u32, u32, Vec<i16>);

thread_local! {
    static OUTLINES: RefCell<HashMap<Key, Option<Arc<BezPath>>>> = RefCell::new(HashMap::new());
}

/// The glyph's outline with overlapping contours merged: y up, one em = 1.0, origin at the
/// glyph's origin. `None` if the glyph has no outline (bitmap or color glyphs, spaces).
pub fn outline(font: &parley::FontData, glyph: u32, coords: &[i16]) -> Option<Arc<BezPath>> {
    let key = (font.data.id(), font.index, glyph, coords.to_vec());
    OUTLINES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(hit) = cache.get(&key) {
            return hit.clone();
        }
        if cache.len() >= CACHE {
            cache.clear();
        }
        let built = build(font, glyph, coords).map(Arc::new);
        cache.insert(key, built.clone());
        built
    })
}

fn build(font: &parley::FontData, glyph: u32, coords: &[i16]) -> Option<BezPath> {
    let font = FontRef::from_index(font.data.as_ref(), font.index).ok()?;
    let outline = font.outline_glyphs().get(GlyphId::new(glyph))?;
    let coords: Vec<F2Dot14> = coords.iter().map(|c| F2Dot14::from_bits(*c)).collect();
    let mut pen = Pen(BezPath::new());
    let settings = DrawSettings::unhinted(Size::new(EM as f32), LocationRef::new(&coords));
    outline.draw(settings, &mut pen).ok()?;
    let raw = pen.0;
    if raw.is_empty() {
        return None;
    }
    Some(kurbo::Affine::scale(1.0 / EM) * union(&raw).unwrap_or(raw))
}

/// Merges the contours of `path` (non-zero fill) into non-overlapping polygons.
fn union(path: &BezPath) -> Option<BezPath> {
    let mut contours: Vec<Vec<[f64; 2]>> = Vec::new();
    kurbo::flatten(path, TOLERANCE, |el| match el {
        PathEl::MoveTo(p) => contours.push(vec![[p.x, p.y]]),
        PathEl::LineTo(p) => {
            if let Some(c) = contours.last_mut() {
                c.push([p.x, p.y]);
            }
        }
        _ => {}
    });
    contours.retain(|c| c.len() >= 3);
    if contours.is_empty() {
        return None;
    }
    let shapes = contours.simplify_shape(FillRule::NonZero);
    let mut out = BezPath::new();
    for contour in shapes.iter().flatten() {
        let mut points = contour.iter();
        let Some(first) = points.next() else {
            continue;
        };
        out.move_to((first[0], first[1]));
        for p in points {
            out.line_to((p[0], p[1]));
        }
        out.close_path();
    }
    (!out.is_empty()).then_some(out)
}

struct Pen(BezPath);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((x as f64, y as f64));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((x as f64, y as f64));
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0
            .quad_to((cx0 as f64, cy0 as f64), (x as f64, y as f64));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.curve_to(
            (cx0 as f64, cy0 as f64),
            (cx1 as f64, cy1 as f64),
            (x as f64, y as f64),
        );
    }
    fn close(&mut self) {
        self.0.close_path();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vello::kurbo::{ParamCurveNearest, Rect, Shape};

    #[test]
    fn overlapping_contours_become_one_outline() {
        // Two overlapping squares, like a stem and a bar of a letter.
        let mut path = Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1);
        path.extend(Rect::new(5.0, 5.0, 15.0, 15.0).to_path(0.1));
        let merged = union(&path).unwrap();
        let moves = merged
            .elements()
            .iter()
            .filter(|e| matches!(e, PathEl::MoveTo(_)))
            .count();
        assert_eq!(moves, 1);
        // 100 + 100 - 25 overlap.
        assert!((merged.area().abs() - 175.0).abs() < 1e-6);
        // No edge is left inside the merged shape: (7, 7) is in the overlap.
        let inside = merged
            .segments()
            .any(|s| s.nearest(kurbo::Point::new(7.0, 7.0), 1e-6).distance_sq < 1.0);
        assert!(!inside);
    }

    #[test]
    fn a_letter_s_counter_stays_a_hole_after_the_union() {
        let mut path = Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1);
        // Opposite winding: a hole, like the counter of an "O".
        path.extend(
            Rect::new(3.0, 3.0, 7.0, 7.0)
                .to_path(0.1)
                .reverse_subpaths(),
        );
        let merged = union(&path).unwrap();
        assert!((merged.area().abs() - 84.0).abs() < 1e-6);
    }
}
