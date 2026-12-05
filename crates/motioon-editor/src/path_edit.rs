//! Path editing on the canvas (Figma's vector editing) and the pen tool.
//!
//! Edit mode: opened by double-clicking a path layer (or with "Edit points" in the
//! inspector, which also edits the line a text on a path runs along); Esc or double-clicking
//! an empty spot closes it.
//! - Drag a point: move it. Drag the selected point's handles: curve; depending on the point's
//!   mirroring setting the opposite handle also rotates (angle) or keeps an equal length.
//! - Click a segment: a new point there (the curve is split, the shape is unchanged), then drag.
//! - Double-click a point: corner ↔ curve. ⌫: delete the selected point (at least two remain).
//!
//! Points are in the layer's local coordinates and the content box is the points' bounds;
//! so the shape doesn't shift when the bounds change, the layer's position is compensated in
//! the same step (Figma updates the node's x/y the same way).
//!
//! Pen: from the Elements tab. Click for a point, drag for a curve handle; clicking the first
//! point closes the path, Esc or a double-click finishes. When done, a new path layer is added.

use gpui::Pixels;
use gpui::Point as GPoint;
use motioon_model::{
    Command, Layer, LayerId, LayerKind, Mirroring, PathPoint, Shape, ShapeLayer, Time, Vec2,
    inspect,
};
use serde_json::{Value, json};
use vello::kurbo::{self, Affine, Point};

use crate::editor::{Edit, Editor};

/// Open path edit: layer and selected point.
#[derive(Clone, Debug, PartialEq)]
pub struct PathEdit {
    pub layer: LayerId,
    pub point: Option<usize>,
}

/// Path being drawn with the pen (not yet a layer); in composition coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pen {
    pub points: Vec<(Point, kurbo::Vec2)>,
    /// Rubber-band line from the last point to the cursor.
    pub hover: Option<Point>,
}

/// State at the start of a drag.
#[derive(Clone, Debug)]
pub struct EditCtx {
    layer: LayerId,
    /// Where the points are in the layer (`shape.points`, `path.shape.points`).
    points_path: &'static str,
    points: Value,
    closed: bool,
    /// `transform.position` JSON and its current value.
    pos: Value,
    pos_now: Vec2,
    anchor: Vec2,
    /// Local (content) → composition.
    world: Affine,
    origin: kurbo::Vec2,
    /// Composition displacement → parent coordinates.
    to_parent: Affine,
    local: Time,
}

#[derive(Clone, Debug)]
pub enum PathDrag {
    Point {
        ctx: EditCtx,
        index: usize,
        start_mouse: Point,
        start: Vec2,
        pending: Option<Vec<Command>>,
    },
    Handle {
        ctx: EditCtx,
        index: usize,
        out: bool,
        pending: Option<Vec<Command>>,
    },
    /// Pulling the handle of a new point with the pen.
    Pen { index: usize },
}

/// Editing layer to draw on the canvas (in composition coordinates).
#[derive(Clone, Debug, Default)]
pub struct Overlay {
    pub path: kurbo::BezPath,
    pub points: Vec<(Point, bool)>,
    /// (point, handle tip)
    pub handles: Vec<(Point, Point)>,
    /// Close marker while hovering the first point with the pen.
    pub close_hint: Option<Point>,
}

fn v2(p: kurbo::Vec2) -> Vec2 {
    Vec2::new(p.x, p.y)
}
fn kv(v: Vec2) -> kurbo::Vec2 {
    kurbo::Vec2::new(v.x, v.y)
}

fn sampled(points: &Value, local: Time) -> Vec<(Vec2, Vec2, Vec2, Mirroring)> {
    serde_json::from_value::<Vec<PathPoint>>(points.clone())
        .unwrap_or_default()
        .iter()
        .map(|p| {
            (
                p.position.sample(local),
                p.handle_in.sample(local),
                p.handle_out.sample(local),
                p.mirroring,
            )
        })
        .collect()
}

/// Writes a point's property (static, or the keyframe at that time).
fn put(points: &mut Value, i: usize, key: &str, v: Vec2, local: Time) {
    let base = points[i].get(key).cloned().unwrap_or(Value::Null);
    points[i][key] = inspect::with_value_at(
        &base,
        local,
        json!([
            motioon_model::round_to(v.x, 2),
            motioon_model::round_to(v.y, 2)
        ]),
    );
}

/// Where a layer's editable points are: a path shape layer's (`shape.points`) or the path
/// line of a text on a path (`path.shape.points`), and whether the path is closed.
pub(crate) fn editable_points(layer: &Layer) -> Option<(&'static str, bool)> {
    match &layer.kind {
        LayerKind::Shape(ShapeLayer {
            shape: Shape::Path { closed, .. },
            ..
        }) => Some(("shape.points", *closed)),
        LayerKind::Text(t) => match t.path.as_ref().map(|p| &p.shape) {
            Some(Shape::Path { closed, .. }) => Some(("path.shape.points", *closed)),
            _ => None,
        },
        _ => None,
    }
}

fn bounds(points: &Value, closed: bool, local: Time) -> Option<kurbo::Rect> {
    let points = serde_json::from_value::<Vec<PathPoint>>(points.clone()).ok()?;
    motioon_engine::shape_content_box(&Shape::Path { points, closed }, local)
}

/// Splits a cubic curve at `t`: (first part's handles, the middle point and its handles, second part).
fn split(p: [kurbo::Point; 4], t: f64) -> [kurbo::Point; 7] {
    let l = |a: Point, b: Point| a.lerp(b, t);
    let (q0, q1, q2) = (l(p[0], p[1]), l(p[1], p[2]), l(p[2], p[3]));
    let (r0, r1) = (l(q0, q1), l(q1, q2));
    let s = l(r0, r1);
    [p[0], q0, r0, s, r1, q2, p[3]]
}

impl Editor {
    /// Enter edit mode (if it is a path layer).
    pub fn enter_path_edit(&mut self, id: &LayerId) {
        let is_path = self
            .project
            .find_layer(id)
            .is_some_and(|(c, i)| editable_points(&c.layers[i]).is_some());
        if is_path {
            self.pen = None;
            self.width_edit = None;
            self.selection = Some(id.clone());
            self.path_edit = Some(PathEdit {
                layer: id.clone(),
                point: None,
            });
            self.notify_status(
                "Point editing: drag to move, click a segment to add, ⌫ to delete, Esc to exit",
            );
        }
    }

    fn layer_of(&self, id: &LayerId) -> Option<&Layer> {
        self.project.find_layer(id).map(|(c, i)| &c.layers[i])
    }

    fn edit_ctx(&self, id: &LayerId) -> Option<EditCtx> {
        let layer = self.layer_of(id)?;
        let (points_path, closed) = editable_points(layer)?;
        let g = self.geometry.iter().find(|g| &g.id == id && g.active)?;
        let local = self.layer_local(id)?;
        let to_parent = layer
            .parent
            .as_ref()
            .and_then(|p| self.geometry.iter().find(|g| &g.id == p))
            .map(|g| {
                let c = g.world.inverse().as_coeffs();
                Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
            })
            .unwrap_or(Affine::IDENTITY);
        Some(EditCtx {
            layer: id.clone(),
            points_path,
            points: inspect::layer_value(layer, points_path)?,
            closed,
            pos: inspect::layer_value(layer, "transform.position")?,
            pos_now: layer.transform.position.sample(local),
            anchor: layer.transform.anchor.sample(local),
            world: g.world,
            origin: g.origin,
            to_parent,
            local,
        })
    }

    /// Local point → composition.
    fn to_comp(ctx: &EditCtx, p: Vec2) -> Point {
        ctx.world * (Point::new(p.x, p.y) - ctx.origin)
    }

    /// Composition → local point.
    fn to_local(ctx: &EditCtx, p: Point) -> Vec2 {
        let q = ctx.world.inverse() * p + ctx.origin;
        Vec2::new(q.x, q.y)
    }

    fn screen_dist(&self, a: Point, b: GPoint<Pixels>) -> f32 {
        self.comp_to_screen(a)
            .map(|s| f32::from((s.x - b.x).abs().max((s.y - b.y).abs())))
            .unwrap_or(f32::MAX)
    }

    /// The edits for new points: the points, plus position compensation if the bounds changed.
    fn path_edits(&self, ctx: &EditCtx, points: Value) -> Vec<Edit> {
        let mut edits = Vec::new();
        if let (Some(old), Some(new)) = (
            bounds(&ctx.points, ctx.closed, ctx.local),
            bounds(&points, ctx.closed, ctx.local),
        ) {
            let r = |b: kurbo::Rect| {
                kurbo::Vec2::new(
                    b.x0 + ctx.anchor.x * b.width(),
                    b.y0 + ctx.anchor.y * b.height(),
                )
            };
            let dc = r(new) - r(old);
            if dc.hypot2() > 1e-12 {
                let c = ctx.world.as_coeffs();
                let lin = Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0]);
                let d = ctx.to_parent * (lin * Point::new(dc.x, dc.y));
                let p = json!([
                    motioon_model::round_to(ctx.pos_now.x + d.x, 2),
                    motioon_model::round_to(ctx.pos_now.y + d.y, 2)
                ]);
                edits.push(Edit::set(
                    &ctx.layer,
                    "transform.position",
                    inspect::with_value_at(&ctx.pos, ctx.local, p),
                ));
            }
        }
        edits.insert(0, Edit::set(&ctx.layer, ctx.points_path, points));
        edits
    }

    fn run_path(&mut self, label: &str, edits: Vec<Edit>) {
        self.run(label, edits);
        self.sync_from_session();
    }

    // -----------------------------------------------------------------------
    // Mouse
    // -----------------------------------------------------------------------

    /// The canvas was pressed in edit mode. `true`: the event was handled.
    pub fn path_mouse_down(&mut self, pos: GPoint<Pixels>, p: Point, clicks: usize) -> bool {
        let Some(edit) = self.path_edit.clone() else {
            return false;
        };
        let Some(ctx) = self.edit_ctx(&edit.layer) else {
            self.path_edit = None;
            return false;
        };
        let pts = sampled(&ctx.points, ctx.local);
        // Handles of the selected point.
        if let Some(i) = edit.point.filter(|i| *i < pts.len()) {
            let (at, hin, hout, _) = pts[i];
            for (out, h) in [(false, hin), (true, hout)] {
                if h.x == 0.0 && h.y == 0.0 {
                    continue;
                }
                let tip = Self::to_comp(&ctx, Vec2::new(at.x + h.x, at.y + h.y));
                if self.screen_dist(tip, pos) <= 7.0 {
                    self.path_drag = Some(PathDrag::Handle {
                        ctx,
                        index: i,
                        out,
                        pending: None,
                    });
                    return true;
                }
            }
        }
        let hit = pts
            .iter()
            .enumerate()
            .map(|(i, q)| (i, self.screen_dist(Self::to_comp(&ctx, q.0), pos)))
            .filter(|(_, d)| *d <= 8.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        if let Some(i) = hit {
            self.path_edit = Some(PathEdit {
                layer: edit.layer.clone(),
                point: Some(i),
            });
            if clicks >= 2 {
                self.toggle_smooth(&ctx, i);
                return true;
            }
            self.path_drag = Some(PathDrag::Point {
                start: pts[i].0,
                ctx,
                index: i,
                start_mouse: p,
                pending: None,
            });
            return true;
        }
        // On a segment: add a point.
        if let Some((seg, t)) = self.segment_at(&ctx, &pts, pos) {
            self.insert_point(&ctx, &pts, seg, t);
            if let Some(ctx) = self.edit_ctx(&edit.layer) {
                let pts = sampled(&ctx.points, ctx.local);
                let index = seg + 1;
                if let Some(q) = pts.get(index) {
                    self.path_edit = Some(PathEdit {
                        layer: edit.layer.clone(),
                        point: Some(index),
                    });
                    self.path_drag = Some(PathDrag::Point {
                        start: q.0,
                        ctx,
                        index,
                        start_mouse: p,
                        pending: None,
                    });
                }
            }
            return true;
        }
        // Empty spot: deselect the point; a double-click exits the mode.
        if clicks >= 2 {
            self.path_edit = None;
        } else {
            self.path_edit = Some(PathEdit {
                layer: edit.layer,
                point: None,
            });
        }
        true
    }

    /// Segment and parameter nearest to the cursor on screen (within 6 pixels).
    fn segment_at(
        &self,
        ctx: &EditCtx,
        pts: &[(Vec2, Vec2, Vec2, Mirroring)],
        pos: GPoint<Pixels>,
    ) -> Option<(usize, f64)> {
        let n = pts.len();
        let segs = if ctx.closed { n } else { n.saturating_sub(1) };
        let mut best: Option<(usize, f64, f32)> = None;
        for i in 0..segs {
            let j = (i + 1) % n;
            let c = kurbo::CubicBez::new(
                Self::to_comp(ctx, pts[i].0),
                Self::to_comp(
                    ctx,
                    Vec2::new(pts[i].0.x + pts[i].2.x, pts[i].0.y + pts[i].2.y),
                ),
                Self::to_comp(
                    ctx,
                    Vec2::new(pts[j].0.x + pts[j].1.x, pts[j].0.y + pts[j].1.y),
                ),
                Self::to_comp(ctx, pts[j].0),
            );
            for k in 1..60 {
                let t = k as f64 / 60.0;
                let d = self.screen_dist(kurbo::ParamCurve::eval(&c, t), pos);
                if best.is_none_or(|b| d < b.2) {
                    best = Some((i, t, d));
                }
            }
        }
        best.filter(|b| b.2 <= 6.0).map(|b| (b.0, b.1))
    }

    fn insert_point(
        &mut self,
        ctx: &EditCtx,
        pts: &[(Vec2, Vec2, Vec2, Mirroring)],
        i: usize,
        t: f64,
    ) {
        let n = pts.len();
        let j = (i + 1) % n;
        let k = |v: Vec2| Point::new(v.x, v.y);
        let (a, b) = (pts[i], pts[j]);
        let c = split(
            [
                k(a.0),
                k(Vec2::new(a.0.x + a.2.x, a.0.y + a.2.y)),
                k(Vec2::new(b.0.x + b.1.x, b.0.y + b.1.y)),
                k(b.0),
            ],
            t,
        );
        let straight = a.2 == Vec2::splat(0.0) && b.1 == Vec2::splat(0.0);
        let mut points = ctx.points.clone();
        let s = c[3];
        let mut new =
            json!({"position": [motioon_model::round_to(s.x, 2), motioon_model::round_to(s.y, 2)]});
        if !straight {
            put(&mut points, i, "handle_out", v2(c[1] - c[0]), ctx.local);
            put(&mut points, j, "handle_in", v2(c[5] - c[6]), ctx.local);
            new["handle_in"] = json!([
                motioon_model::round_to(c[2].x - s.x, 2),
                motioon_model::round_to(c[2].y - s.y, 2)
            ]);
            new["handle_out"] = json!([
                motioon_model::round_to(c[4].x - s.x, 2),
                motioon_model::round_to(c[4].y - s.y, 2)
            ]);
            new["mirroring"] = json!("angle");
        }
        if let Value::Array(arr) = &mut points {
            arr.insert(i + 1, new);
        }
        let edits = self.path_edits(ctx, points);
        self.run_path("Add point", edits);
    }

    /// Corner ↔ curve: if the handles are zero, smooth handles based on the neighbors, otherwise a corner.
    fn toggle_smooth(&mut self, ctx: &EditCtx, i: usize) {
        let pts = sampled(&ctx.points, ctx.local);
        let n = pts.len();
        let (at, hin, hout, _) = pts[i];
        let mut points = ctx.points.clone();
        let corner = hin != Vec2::splat(0.0) || hout != Vec2::splat(0.0);
        if corner {
            put(&mut points, i, "handle_in", Vec2::splat(0.0), ctx.local);
            put(&mut points, i, "handle_out", Vec2::splat(0.0), ctx.local);
            points[i]["mirroring"] = json!("none");
        } else {
            let prev = (ctx.closed || i > 0).then(|| pts[(i + n - 1) % n].0);
            let next = (ctx.closed || i + 1 < n).then(|| pts[(i + 1) % n].0);
            let at_k = kv(at);
            let (dir, len) = match (prev, next) {
                (Some(a), Some(b)) => (
                    kv(b) - kv(a),
                    (kv(a) - at_k).hypot().min((kv(b) - at_k).hypot()) / 3.0,
                ),
                (None, Some(b)) => (kv(b) - at_k, (kv(b) - at_k).hypot() / 3.0),
                (Some(a), None) => (at_k - kv(a), (at_k - kv(a)).hypot() / 3.0),
                _ => return,
            };
            if dir.hypot2() < 1e-12 {
                return;
            }
            let h = dir.normalize() * len;
            put(&mut points, i, "handle_in", v2(-h), ctx.local);
            put(&mut points, i, "handle_out", v2(h), ctx.local);
            points[i]["mirroring"] = json!("angle_and_length");
        }
        let edits = self.path_edits(ctx, points);
        self.run_path(
            if corner {
                "Corner point"
            } else {
                "Curve point"
            },
            edits,
        );
    }

    /// Nudges the selected point with the arrow keys while editing a path (composition pixels).
    /// `true`: was in edit mode (so the layer is not nudged).
    pub fn nudge_point(&mut self, dx: f64, dy: f64) -> bool {
        let Some(edit) = self.path_edit.clone() else {
            return false;
        };
        let Some(i) = edit.point else {
            return true;
        };
        let Some(ctx) = self.edit_ctx(&edit.layer) else {
            return true;
        };
        let pts = sampled(&ctx.points, ctx.local);
        let Some(q) = pts.get(i) else {
            return true;
        };
        let c = ctx.world.inverse().as_coeffs();
        let d = Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0]) * Point::new(dx, dy);
        let mut points = ctx.points.clone();
        put(
            &mut points,
            i,
            "position",
            Vec2::new(q.0.x + d.x, q.0.y + d.y),
            ctx.local,
        );
        let edits = self.path_edits(&ctx, points);
        self.run_path("Slide point", edits);
        true
    }

    /// Deletes the selected point. `true`: was in edit mode (so the layer is not deleted).
    pub fn path_delete_point(&mut self) -> bool {
        let Some(edit) = self.path_edit.clone() else {
            return false;
        };
        let Some(i) = edit.point else {
            return true;
        };
        let Some(ctx) = self.edit_ctx(&edit.layer) else {
            return true;
        };
        let mut points = ctx.points.clone();
        let Value::Array(arr) = &mut points else {
            return true;
        };
        if arr.len() <= 2 || i >= arr.len() {
            self.notify_warning("A path needs at least two points");
            return true;
        }
        arr.remove(i);
        let edits = self.path_edits(&ctx, points);
        self.run_path("Delete point", edits);
        self.path_edit = Some(PathEdit {
            layer: edit.layer,
            point: None,
        });
        true
    }

    /// A path drag is in progress: preview.
    pub fn path_drag_move(&mut self, pos: GPoint<Pixels>) {
        let Some(p) = self.screen_to_comp(pos) else {
            return;
        };
        let Some(drag) = self.path_drag.clone() else {
            return;
        };
        let (ctx, points) = match &drag {
            PathDrag::Pen { index } => {
                if let Some(pen) = self.pen.as_mut()
                    && let Some(pt) = pen.points.get_mut(*index)
                {
                    pt.1 = p - pt.0;
                }
                return;
            }
            PathDrag::Point {
                ctx,
                index,
                start_mouse,
                start,
                ..
            } => {
                // Mouse displacement into local coordinates.
                let a = Self::to_local(ctx, *start_mouse);
                let b = Self::to_local(ctx, p);
                let mut points = ctx.points.clone();
                let at = Vec2::new(start.x + (b.x - a.x), start.y + (b.y - a.y));
                put(&mut points, *index, "position", at, ctx.local);
                (ctx.clone(), points)
            }
            PathDrag::Handle {
                ctx, index, out, ..
            } => {
                let pts = sampled(&ctx.points, ctx.local);
                let (at, hin, hout, mirroring) = pts[*index];
                let m = Self::to_local(ctx, p);
                let h = Vec2::new(m.x - at.x, m.y - at.y);
                let other = if *out { hin } else { hout };
                let mirrored = match mirroring {
                    Mirroring::None => other,
                    Mirroring::AngleAndLength => Vec2::new(-h.x, -h.y),
                    Mirroring::Angle => {
                        let l = (other.x * other.x + other.y * other.y).sqrt();
                        let hl = (h.x * h.x + h.y * h.y).sqrt().max(1e-9);
                        Vec2::new(-h.x / hl * l, -h.y / hl * l)
                    }
                };
                let mut points = ctx.points.clone();
                let (mine, theirs) = if *out {
                    ("handle_out", "handle_in")
                } else {
                    ("handle_in", "handle_out")
                };
                put(&mut points, *index, mine, h, ctx.local);
                put(&mut points, *index, theirs, mirrored, ctx.local);
                (ctx.clone(), points)
            }
        };
        let edits = self.path_edits(&ctx, points);
        if let Some(cmds) = self.preview(edits)
            && let Some(PathDrag::Point { pending, .. } | PathDrag::Handle { pending, .. }) =
                self.path_drag.as_mut()
        {
            *pending = Some(cmds);
        }
    }

    pub fn path_drag_end(&mut self) {
        let Some(drag) = self.path_drag.take() else {
            return;
        };
        let (label, pending) = match drag {
            PathDrag::Pen { .. } => return,
            PathDrag::Point { pending, .. } => ("Move point", pending),
            PathDrag::Handle { pending, .. } => ("Curve", pending),
        };
        // No change to run (a press without a move) only drops the preview.
        self.run(label, pending.into_iter().flatten());
    }

    // -----------------------------------------------------------------------
    // Pen
    // -----------------------------------------------------------------------

    pub fn start_pen(&mut self) {
        self.path_edit = None;
        self.width_edit = None;
        self.pen = Some(Pen::default());
        self.notify_status("Pen: click for a point, drag for a curve; click the first point to close, Esc to finish");
    }

    pub fn pen_mouse_down(&mut self, p: Point, clicks: usize) {
        let Some(pen) = self.pen.as_ref() else {
            return;
        };
        let near_first = pen.points.first().is_some_and(|f| {
            self.comp_to_screen(f.0)
                .zip(self.comp_to_screen(p))
                .is_some_and(|(a, b)| f32::from((a.x - b.x).abs().max((a.y - b.y).abs())) <= 8.0)
        });
        if pen.points.len() >= 2 && near_first {
            self.finish_pen(true);
            return;
        }
        if clicks >= 2 {
            self.finish_pen(false);
            return;
        }
        let pen = self.pen.as_mut().expect("pen state was just set");
        pen.points.push((p, kurbo::Vec2::ZERO));
        self.path_drag = Some(PathDrag::Pen {
            index: pen.points.len() - 1,
        });
    }

    pub fn pen_hover(&mut self, pos: GPoint<Pixels>) {
        let p = self.screen_to_comp(pos);
        if let Some(pen) = self.pen.as_mut() {
            pen.hover = p;
        }
    }

    /// Finishes the pen: if there are at least two points, a new path layer is added.
    pub fn finish_pen(&mut self, closed: bool) {
        self.path_drag = None;
        let Some(pen) = self.pen.take() else {
            return;
        };
        if pen.points.len() < 2 {
            return;
        }
        let points: Vec<Value> = pen
            .points
            .iter()
            .map(|(p, h)| {
                let mut v = json!({"position": [motioon_model::round_to(p.x, 2), motioon_model::round_to(p.y, 2)]});
                if h.hypot2() > 1e-9 {
                    v["handle_out"] = json!([motioon_model::round_to(h.x, 2), motioon_model::round_to(h.y, 2)]);
                    v["handle_in"] = json!([motioon_model::round_to(-h.x, 2), motioon_model::round_to(-h.y, 2)]);
                    v["mirroring"] = json!("angle_and_length");
                }
                v
            })
            .collect();
        let points = Value::Array(points);
        // Points are in composition coordinates; since the anchor is centered, the position is the bounds' center.
        let Some(b) = bounds(&points, closed, Time::ZERO) else {
            return;
        };
        let ink = self.ink_color();
        let kind = json!({
            "kind": "shape",
            "shape": {"type": "path", "points": points, "closed": closed},
            "strokes": [ink],
            "stroke": {"width": 4, "join": "round", "start_cap": "round", "end_cap": "round"}
        });
        let kind: LayerKind = match serde_json::from_value(kind) {
            Ok(k) => k,
            Err(e) => {
                self.notify_error(format!("Couldn't add path: {e}"));
                return;
            }
        };
        let mut layer = Layer::new("Path", kind);
        let id = self.base.unique_layer_id("path");
        layer.id = id.as_str().into();
        layer.transform.position = Vec2::new(b.center().x, b.center().y).into();
        let t = self.time();
        if t < Time::from_secs_f64(self.duration()) {
            layer.start = t;
        }
        let new_id = layer.id.clone();
        let add = Command::AddLayer {
            comp: self.comp_id(),
            index: None,
            overrides: Vec::new(),
            layer: Box::new(layer),
        };
        if self.run("Draw with pen", [add]) {
            self.sync_from_session();
            self.select_only(new_id);
        }
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    /// Editing or pen layer (in composition coordinates).
    pub fn path_overlay(&self) -> Option<Overlay> {
        if let Some(pen) = &self.pen {
            let mut o = Overlay::default();
            for (k, (p, h)) in pen.points.iter().enumerate() {
                if k == 0 {
                    o.path.move_to(*p);
                } else {
                    let (a, ha) = pen.points[k - 1];
                    o.path.curve_to(a + ha, *p - *h, *p);
                }
                o.points.push((*p, k + 1 == pen.points.len()));
                if h.hypot2() > 1e-9 {
                    o.handles.push((*p, *p + *h));
                    o.handles.push((*p, *p - *h));
                }
            }
            if let (Some((last, h)), Some(hover)) = (pen.points.last(), pen.hover)
                && self.path_drag.is_none()
            {
                o.path.curve_to(*last + *h, hover, hover);
                if pen.points.len() >= 2
                    && self
                        .comp_to_screen(pen.points[0].0)
                        .zip(self.comp_to_screen(hover))
                        .is_some_and(|(a, b)| {
                            f32::from((a.x - b.x).abs().max((a.y - b.y).abs())) <= 8.0
                        })
                {
                    o.close_hint = Some(pen.points[0].0);
                }
            }
            return Some(o);
        }
        let edit = self.path_edit.as_ref()?;
        let ctx = self.edit_ctx(&edit.layer)?;
        let pts = sampled(&ctx.points, ctx.local);
        let n = pts.len();
        let mut o = Overlay::default();
        let at = |v: Vec2| Self::to_comp(&ctx, v);
        let add = |a: Vec2, b: Vec2| Vec2::new(a.x + b.x, a.y + b.y);
        if n > 0 {
            o.path.move_to(at(pts[0].0));
            let segs = if ctx.closed { n } else { n - 1 };
            for i in 0..segs {
                let j = (i + 1) % n;
                o.path.curve_to(
                    at(add(pts[i].0, pts[i].2)),
                    at(add(pts[j].0, pts[j].1)),
                    at(pts[j].0),
                );
            }
            if ctx.closed {
                o.path.close_path();
            }
        }
        for (i, q) in pts.iter().enumerate() {
            o.points.push((at(q.0), edit.point == Some(i)));
        }
        if let Some(i) = edit.point.filter(|i| *i < n) {
            let (p, hin, hout, _) = pts[i];
            for h in [hin, hout] {
                if h != Vec2::splat(0.0) {
                    o.handles.push((at(p), at(add(p, h))));
                }
            }
        }
        Some(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting_keeps_the_curve() {
        let c = [
            Point::new(0.0, 0.0),
            Point::new(0.0, 100.0),
            Point::new(100.0, 100.0),
            Point::new(100.0, 0.0),
        ];
        let s = split(c, 0.3);
        let whole = kurbo::CubicBez::new(c[0], c[1], c[2], c[3]);
        let first = kurbo::CubicBez::new(s[0], s[1], s[2], s[3]);
        let second = kurbo::CubicBez::new(s[3], s[4], s[5], s[6]);
        use kurbo::ParamCurve;
        for k in 0..=10 {
            let u = k as f64 / 10.0;
            assert!((first.eval(u) - whole.eval(0.3 * u)).hypot() < 1e-9);
            assert!((second.eval(u) - whole.eval(0.3 + 0.7 * u)).hypot() < 1e-9);
        }
    }

    #[test]
    fn writes_point_properties_at_keyframes() {
        let mut points = json!([{"position": [0, 0]}, {"position": {"keyframes": [
            {"t": "0s", "v": [10, 0]}, {"t": "1s", "v": [20, 0]}
        ]}}]);
        put(
            &mut points,
            0,
            "handle_out",
            Vec2::new(5.0, 0.0),
            Time::ZERO,
        );
        put(
            &mut points,
            1,
            "position",
            Vec2::new(30.0, 5.0),
            Time::from_millis(1000),
        );
        assert_eq!(points[0]["handle_out"], json!([5.0, 0.0]));
        assert_eq!(
            points[1]["position"]["keyframes"][1]["v"],
            json!([30.0, 5.0])
        );
        let s = sampled(&points, Time::from_millis(1000));
        assert_eq!(s[1].0, Vec2::new(30.0, 5.0));
    }
}
