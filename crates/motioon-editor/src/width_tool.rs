//! Variable width tool (Figma's "width tool"): width points on the stroke. Opened with
//! "Edit width points on canvas" in the Inspector; Esc, double-clicking an empty spot,
//! or selecting another layer closes it.
//!
//! - Click on the stroke: a new point at that position with the current width; drag to set the width.
//! - Diamonds on both sides of a point: width (equal on both sides). Middle dot: slide it
//!   along the path. ⌫: delete the selected point.
//!
//! If a preset profile is selected, it is expanded into points on the first edit (`width_profile: custom`).
//! Position is 0..1 along the flattened length of the path (same computation as the engine).

use gpui::Pixels;
use gpui::Point as GPoint;
use motioon_model::{Command, Layer, LayerId, LayerKind, ShapeLayer, WidthPoint};
use serde_json::{Value, json};
use vello::kurbo::{self, Affine, PathEl, Point};

use crate::editor::{Edit, Editor};
use crate::path_edit::Overlay;

#[derive(Clone, Debug, PartialEq)]
pub struct WidthEdit {
    pub layer: LayerId,
    pub point: Option<usize>,
}

/// The flattened path (local coordinates) and cumulative lengths.
#[derive(Clone, Debug)]
struct Polyline {
    pts: Vec<Point>,
    len: Vec<f64>,
}

impl Polyline {
    fn of(path: &kurbo::BezPath) -> Option<Self> {
        let mut pts: Vec<Point> = Vec::new();
        let mut closed = false;
        let mut started = false;
        kurbo::flatten(path.iter(), 0.25, |el| match el {
            PathEl::MoveTo(p) if !started => {
                started = true;
                pts.push(p);
            }
            PathEl::MoveTo(_) => started = true,
            PathEl::LineTo(p) if !closed => {
                if pts.last().is_none_or(|q| (*q - p).hypot2() > 1e-12) {
                    pts.push(p);
                }
            }
            PathEl::ClosePath if !closed => closed = true,
            _ => {}
        });
        // Only the first subpath; if closed, the segment back to the start counts too.
        if closed && let Some(first) = pts.first().copied() {
            pts.push(first);
        }
        if pts.len() < 2 {
            return None;
        }
        let mut len = vec![0.0; pts.len()];
        for i in 1..pts.len() {
            len[i] = len[i - 1] + (pts[i] - pts[i - 1]).hypot();
        }
        (len[len.len() - 1] > 0.0).then_some(Self { pts, len })
    }

    fn total(&self) -> f64 {
        self.len[self.len.len() - 1]
    }

    /// Point and unit normal at position `u` (0..1).
    fn at(&self, u: f64) -> (Point, kurbo::Vec2) {
        let d = u.clamp(0.0, 1.0) * self.total();
        let i = self
            .len
            .windows(2)
            .position(|w| d <= w[1])
            .unwrap_or(self.len.len() - 2);
        let (a, b) = (self.pts[i], self.pts[i + 1]);
        let span = (self.len[i + 1] - self.len[i]).max(1e-9);
        let p = a.lerp(b, ((d - self.len[i]) / span).clamp(0.0, 1.0));
        let t = (b - a).normalize();
        (p, kurbo::Vec2::new(-t.y, t.x))
    }

    /// Nearest position to `p` and its distance.
    fn nearest(&self, p: Point) -> (f64, f64) {
        let mut best = (0.0, f64::MAX);
        for i in 0..self.pts.len() - 1 {
            let (a, b) = (self.pts[i], self.pts[i + 1]);
            let ab = b - a;
            let k = ((p - a).dot(ab) / ab.hypot2().max(1e-12)).clamp(0.0, 1.0);
            let q = a + ab * k;
            let dist = (p - q).hypot();
            if dist < best.1 {
                best = ((self.len[i] + k * ab.hypot()) / self.total(), dist);
            }
        }
        best
    }
}

/// State at the start of a drag.
#[derive(Clone, Debug)]
pub struct WidthCtx {
    layer: LayerId,
    line: Polyline,
    world: Affine,
    origin: kurbo::Vec2,
    /// Stroke width (at that moment).
    width: f64,
    points: Vec<WidthPoint>,
}

#[derive(Clone, Debug)]
pub enum WidthDrag {
    /// Width (diamond) or position (middle dot).
    Point {
        ctx: WidthCtx,
        index: usize,
        along: bool,
        pending: Option<Vec<Command>>,
    },
}

impl WidthCtx {
    fn to_comp(&self, p: Point) -> Point {
        self.world * (p - self.origin)
    }

    fn to_local(&self, p: Point) -> Point {
        self.world.inverse() * p + self.origin
    }

    /// The point's center and its two sides (in composition coordinates).
    fn handles(&self, w: &WidthPoint) -> (Point, Point, Point) {
        let (p, n) = self.line.at(w.position);
        let half = self.width * w.width / 2.0;
        (
            self.to_comp(p),
            self.to_comp(p + n * half),
            self.to_comp(p - n * half),
        )
    }

    /// Width multiplier of the profile at position `u` (same smooth transition as the engine).
    fn factor_at(&self, u: f64) -> f64 {
        let p = &self.points;
        let (Some(first), Some(last)) = (p.first(), p.last()) else {
            return 1.0;
        };
        if u <= first.position {
            return first.width;
        }
        if u >= last.position {
            return last.width;
        }
        for w in p.windows(2) {
            if u <= w[1].position {
                let span = (w[1].position - w[0].position).max(1e-9);
                let k = (u - w[0].position) / span;
                let k = k * k * (3.0 - 2.0 * k);
                return w[0].width + (w[1].width - w[0].width) * k;
            }
        }
        last.width
    }
}

impl Editor {
    /// Opens the width tool (on a shape layer with a stroke).
    pub fn enter_width_edit(&mut self, id: &LayerId) {
        let ok = self.project.find_layer(id).is_some_and(
            |(c, i)| matches!(&c.layers[i].kind, LayerKind::Shape(s) if !s.strokes.is_empty()),
        );
        if ok {
            self.path_edit = None;
            self.pen = None;
            self.selection = Some(id.clone());
            self.width_edit = Some(WidthEdit {
                layer: id.clone(),
                point: None,
            });
            self.notify_status(
                "Width: click the stroke to add a point, drag diamonds, ⌫ to delete, Esc to exit",
            );
        }
    }

    fn width_ctx(&self, id: &LayerId) -> Option<WidthCtx> {
        let (c, i) = self.project.find_layer(id)?;
        let layer: &Layer = &c.layers[i];
        let LayerKind::Shape(s) = &layer.kind else {
            return None;
        };
        let s: &ShapeLayer = s;
        let g = self.geometry.iter().find(|g| &g.id == id && g.active)?;
        let local = self.layer_local(id)?;
        let path = motioon_engine::shape_path(&s.shape, local);
        let mut points = s.stroke.profile();
        if points.is_empty() {
            points = vec![
                WidthPoint {
                    position: 0.0,
                    width: 1.0,
                },
                WidthPoint {
                    position: 1.0,
                    width: 1.0,
                },
            ];
        }
        Some(WidthCtx {
            layer: id.clone(),
            line: Polyline::of(&path)?,
            world: g.world,
            origin: g.origin,
            width: s.stroke.width.sample(local).max(0.5),
            points,
        })
    }

    fn width_edits(&self, ctx: &WidthCtx, mut points: Vec<WidthPoint>) -> Vec<Edit> {
        points.sort_by(|a, b| a.position.total_cmp(&b.position));
        let list: Vec<Value> = points
            .iter()
            .map(|w| json!({"position": motioon_model::round_to(w.position, 3), "width": motioon_model::round_to(w.width, 3)}))
            .collect();
        vec![
            Edit::set(&ctx.layer, "stroke.width_profile", json!("custom")),
            Edit::set(&ctx.layer, "stroke.width_points", Value::Array(list)),
        ]
    }

    fn screen_gap(&self, a: Point, b: GPoint<Pixels>) -> f32 {
        self.comp_to_screen(a)
            .map(|s| f32::from((s.x - b.x).abs().max((s.y - b.y).abs())))
            .unwrap_or(f32::MAX)
    }

    /// The canvas was pressed while the width tool is open. `true`: the event was handled.
    pub fn width_mouse_down(&mut self, pos: GPoint<Pixels>, p: Point, clicks: usize) -> bool {
        let Some(edit) = self.width_edit.clone() else {
            return false;
        };
        let Some(ctx) = self.width_ctx(&edit.layer) else {
            self.width_edit = None;
            return false;
        };
        let select = |this: &mut Self, i: Option<usize>| {
            this.width_edit = Some(WidthEdit {
                layer: edit.layer.clone(),
                point: i,
            });
        };
        // Existing points: diamonds set the width, the middle dot the position.
        // Nearest target; if a diamond and the center overlap (thin spot), width takes precedence.
        let hit = ctx
            .points
            .iter()
            .enumerate()
            .flat_map(|(i, w)| {
                let (c, a, b) = ctx.handles(w);
                [
                    (i, false, self.screen_gap(a, pos)),
                    (i, false, self.screen_gap(b, pos)),
                    (i, true, self.screen_gap(c, pos) + 0.5),
                ]
            })
            .filter(|h| h.2 <= 7.0)
            .min_by(|x, y| x.2.total_cmp(&y.2));
        if let Some((i, along, _)) = hit {
            select(self, Some(i));
            self.width_drag = Some(WidthDrag::Point {
                ctx,
                index: i,
                along,
                pending: None,
            });
            return true;
        }
        // On the stroke: a new point.
        let local = ctx.to_local(p);
        let (u, _) = ctx.line.nearest(local);
        let (on, n) = ctx.line.at(u);
        let half = ctx.width * ctx.factor_at(u) / 2.0;
        let near = self.screen_gap(ctx.to_comp(on), pos) <= 8.0
            || self.screen_gap(ctx.to_comp(on + n * half), pos) <= 8.0
            || ((local - on).hypot() <= half);
        if near {
            let mut points = ctx.points.clone();
            points.push(WidthPoint {
                position: u,
                width: ctx.factor_at(u),
            });
            points.sort_by(|a, b| a.position.total_cmp(&b.position));
            let index = points.iter().position(|w| w.position == u).unwrap_or(0);
            let edits = self.width_edits(&ctx, points.clone());
            if !self.run("Add width point", edits) {
                return true;
            }
            self.sync_from_session();
            select(self, Some(index));
            let ctx = WidthCtx { points, ..ctx };
            self.width_drag = Some(WidthDrag::Point {
                ctx,
                index,
                along: false,
                pending: None,
            });
            return true;
        }
        if clicks >= 2 {
            self.width_edit = None;
        } else {
            select(self, None);
        }
        true
    }

    pub fn width_drag_move(&mut self, pos: GPoint<Pixels>) {
        let Some(p) = self.screen_to_comp(pos) else {
            return;
        };
        let Some(WidthDrag::Point {
            ctx, index, along, ..
        }) = self.width_drag.clone()
        else {
            return;
        };
        let local = ctx.to_local(p);
        let mut points = ctx.points.clone();
        let Some(w) = points.get_mut(index) else {
            return;
        };
        if along {
            // Stays between the neighboring points.
            let lo = index.checked_sub(1).map_or(0.0, |i| ctx.points[i].position);
            let hi = ctx.points.get(index + 1).map_or(1.0, |n| n.position);
            w.position = ctx.line.nearest(local).0.clamp(lo, hi);
        } else {
            let (on, n) = ctx.line.at(w.position);
            let half = (local - on).dot(n).abs();
            w.width = (2.0 * half / ctx.width).max(0.0);
        }
        let edits = self.width_edits(&ctx, points);
        if let Some(cmds) = self.preview(edits)
            && let Some(WidthDrag::Point { pending, .. }) = self.width_drag.as_mut()
        {
            *pending = Some(cmds);
        }
    }

    pub fn width_drag_end(&mut self) {
        let Some(WidthDrag::Point { pending, along, .. }) = self.width_drag.take() else {
            return;
        };
        let label = if along { "Slide width point" } else { "Width" };
        // No change to run (a press without a move) only drops the preview.
        self.run(label, pending.into_iter().flatten());
    }

    /// Deletes the selected width point. `true`: the tool was open (so the layer is not deleted).
    pub fn width_delete_point(&mut self) -> bool {
        let Some(edit) = self.width_edit.clone() else {
            return false;
        };
        let (Some(i), Some(ctx)) = (edit.point, self.width_ctx(&edit.layer)) else {
            return true;
        };
        if i >= ctx.points.len() {
            return true;
        }
        let mut points = ctx.points.clone();
        points.remove(i);
        let edits = if points.is_empty() {
            vec![
                Edit::set(&ctx.layer, "stroke.width_profile", json!("uniform")),
                Edit::set(&ctx.layer, "stroke.width_points", json!([])),
            ]
        } else {
            self.width_edits(&ctx, points)
        };
        self.run("Delete width point", edits);
        self.width_edit = Some(WidthEdit {
            layer: edit.layer,
            point: None,
        });
        true
    }

    /// Canvas layer of the width tool.
    pub fn width_overlay(&self) -> Option<Overlay> {
        let edit = self.width_edit.as_ref()?;
        let ctx = self.width_ctx(&edit.layer)?;
        let mut o = Overlay::default();
        for (k, p) in ctx.line.pts.iter().enumerate() {
            if k == 0 {
                o.path.move_to(ctx.to_comp(*p));
            } else {
                o.path.line_to(ctx.to_comp(*p));
            }
        }
        for (i, w) in ctx.points.iter().enumerate() {
            let (c, a, b) = ctx.handles(w);
            o.points.push((c, edit.point == Some(i)));
            o.handles.push((c, a));
            o.handles.push((c, b));
        }
        Some(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_along_a_path_and_the_nearest_one_to_the_pointer_are_found_by_length() {
        let mut path = kurbo::BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((100.0, 0.0));
        path.line_to((100.0, 100.0));
        let l = Polyline::of(&path).unwrap();
        assert!((l.total() - 200.0).abs() < 1e-6);
        let (p, n) = l.at(0.25);
        assert!((p - Point::new(50.0, 0.0)).hypot() < 1e-6);
        assert!((n - kurbo::Vec2::new(0.0, 1.0)).hypot() < 1e-6);
        let (u, d) = l.nearest(Point::new(110.0, 50.0));
        assert!((u - 0.75).abs() < 1e-6 && (d - 10.0).abs() < 1e-6);
    }
}
