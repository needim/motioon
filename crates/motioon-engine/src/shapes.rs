//! Geometry and drawing of shape layers: rectangle with corner smoothing (Figma
//! "corner smoothing"), arc, polygon, star, path; fill / stroke paints
//! (solid, gradients), stroke alignment, dashes, arrowheads and variable stroke width.
//!
//! Geometry is in content coordinates: bounding box (0, 0)–`size`. Gradient positions
//! are normalized to this box.

use std::f64::consts::{PI, SQRT_2};

use motioon_model::{
    Color, Paint, PaintKind, PathPoint, Shape, ShapeLayer, StrokeAlign, StrokeCap, StrokeJoin,
    Time, WidthPoint,
};
use vello::Scene;
use vello::kurbo::{
    self, Affine, Arc, BezPath, Ellipse, PathEl, PathSeg, Point, Rect, RoundedRect,
    RoundedRectRadii, Shape as _, Stroke, SvgArc, Vec2,
};
use vello::kurbo::{ParamCurve, ParamCurveArclen};
use vello::peniko::{self, Brush, Fill, Gradient};

/// Shape ready to draw (a sample at one moment).
pub(crate) struct ShapeDraw {
    path: BezPath,
    fill_rule: Fill,
    pub(crate) size: Vec2,
    /// For paths, the offset from local coordinates to the content box (top-left of the bounds); 0 for others.
    pub(crate) origin: Vec2,
    closed: bool,
    fills: Fills,
    strokes: Fills,
    width: f64,
    align: StrokeAlign,
    join: kurbo::Join,
    miter_limit: f64,
    start_cap: StrokeCap,
    end_cap: StrokeCap,
    dash: Vec<f64>,
    dash_offset: f64,
    /// Per-side stroke weight for rectangles: top, right, bottom, left.
    sides: Option<[f64; 4]>,
    /// Corner radii of the rectangle (clockwise from top left) and its smoothing.
    rect: Option<([f64; 4], f64)>,
    profile: Vec<WidthPoint>,
    trim: Option<(f64, f64)>,
}

impl ShapeDraw {
    /// The filled outline (what a vector mask clips to), whatever the fills are.
    pub(crate) fn outline(&self) -> (Fill, &BezPath) {
        (self.fill_rule, &self.path)
    }
}

pub(crate) fn resolve(s: &ShapeLayer, t: Time) -> ShapeDraw {
    let (raw, fill_rule, rect) = geometry(&s.shape, t);
    let closed = !matches!(&s.shape, Shape::Path { closed: false, .. });
    let content = content_box(&s.shape, &raw).unwrap_or(Rect::ZERO);
    let origin = content.origin().to_vec2();
    let path = if origin == Vec2::ZERO {
        raw
    } else {
        Affine::translate(-origin) * raw
    };
    let size = content.size().to_vec2();
    let st = &s.stroke;
    ShapeDraw {
        path,
        fill_rule,
        size,
        origin,
        closed,
        fills: fill_brushes(&s.fills, size, t),
        strokes: fill_brushes(&s.strokes, size, t),
        width: st.width.sample(t).max(0.0),
        align: st.align,
        join: match st.join {
            StrokeJoin::Miter => kurbo::Join::Miter,
            StrokeJoin::Bevel => kurbo::Join::Bevel,
            StrokeJoin::Round => kurbo::Join::Round,
        },
        miter_limit: st.miter_limit.max(1.0),
        start_cap: st.start_cap,
        end_cap: st.end_cap,
        dash: st.dash.clone(),
        dash_offset: st.dash_offset.sample(t),
        sides: st.sides.as_ref().map(|sd| {
            [
                sd.top.sample(t).max(0.0),
                sd.right.sample(t).max(0.0),
                sd.bottom.sample(t).max(0.0),
                sd.left.sample(t).max(0.0),
            ]
        }),
        rect,
        profile: st.profile(),
        trim: matches!(s.shape, Shape::Path { .. }).then(|| {
            (
                st.trim_start.sample(t).clamp(0.0, 1.0),
                st.trim_end.sample(t).clamp(0.0, 1.0),
            )
        }),
    }
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// The shape's path in local coordinates (variable stroke width is computed along this path).
pub fn shape_path(shape: &Shape, t: Time) -> BezPath {
    geometry(shape, t).0
}

/// The shape's bounds in local coordinates (for paths, the area covered by points and curves).
pub fn path_bounds(shape: &Shape, t: Time) -> Option<Rect> {
    let (raw, _, _) = geometry(shape, t);
    (!raw.elements().is_empty()).then(|| raw.bounding_box())
}

/// A shape's content box at `t`, in its layer's local coordinates: what its anchor point and
/// its gradients are measured against. `None` when the shape draws nothing.
pub fn shape_content_box(shape: &Shape, t: Time) -> Option<Rect> {
    content_box(shape, &geometry(shape, t).0)
}

/// A path's content box is the bounds of its points; the other shapes are drawn from (0, 0),
/// so theirs starts there.
fn content_box(shape: &Shape, raw: &BezPath) -> Option<Rect> {
    if raw.elements().is_empty() {
        return None;
    }
    let bounds = raw.bounding_box();
    Some(match shape {
        Shape::Path { .. } => bounds,
        _ => Rect::new(0.0, 0.0, bounds.x1.max(0.0), bounds.y1.max(0.0)),
    })
}

/// The line a text on this shape runs along (`TextPath`), in local coordinates, whether it
/// closes on itself, and the shape's box: an ellipse's whole box even for an arc, so texts on
/// the arcs of one circle line up, a path's the bounds of its line. An ellipse is only its arc
/// (a partial one is not closed to its center).
pub(crate) fn text_line(shape: &Shape, t: Time) -> (BezPath, bool, Rect) {
    let size_box = |size: &motioon_model::Property<motioon_model::Vec2>| {
        let v = size.sample(t);
        Rect::new(0.0, 0.0, v.x.max(0.0), v.y.max(0.0))
    };
    match shape {
        Shape::Ellipse {
            size, start, end, ..
        } => {
            let rect = size_box(size);
            let a0 = start.sample(t);
            let sweep = (end.sample(t) - a0).clamp(-360.0, 360.0);
            let center = rect.center();
            let radii = Vec2::new(rect.width() / 2.0, rect.height() / 2.0);
            let a = a0.to_radians();
            let mut path = BezPath::new();
            path.move_to(center + Vec2::new(radii.x * a.cos(), radii.y * a.sin()));
            path.extend(Arc::new(center, radii, a, sweep.to_radians(), 0.0).append_iter(0.1));
            (path, sweep.abs() >= 360.0 - 1e-6, rect)
        }
        Shape::Path { points, closed } => {
            let path = bezier_path(points, *closed, t);
            let rect = if path.elements().is_empty() {
                Rect::ZERO
            } else {
                path.bounding_box()
            };
            (path, *closed, rect)
        }
        Shape::Rect { size, .. } | Shape::Polygon { size, .. } | Shape::Star { size, .. } => {
            (geometry(shape, t).0, true, size_box(size))
        }
    }
}

/// The content box of a text on a path with this shape (`TextPath`), in the shape's own
/// coordinates: an ellipse's whole box, a path's bounds, the others' size.
pub fn text_path_box(shape: &Shape, t: Time) -> Rect {
    text_line(shape, t).2
}

type RectInfo = Option<([f64; 4], f64)>;

fn geometry(shape: &Shape, t: Time) -> (BezPath, Fill, RectInfo) {
    let size_of = |s: &motioon_model::Property<motioon_model::Vec2>| {
        let v = s.sample(t);
        (v.x.max(0.0), v.y.max(0.0))
    };
    match shape {
        Shape::Rect {
            size,
            radius,
            corners,
            smoothing,
        } => {
            let (w, h) = size_of(size);
            let r = match corners {
                Some(c) => [
                    c.top_left.sample(t),
                    c.top_right.sample(t),
                    c.bottom_right.sample(t),
                    c.bottom_left.sample(t),
                ],
                None => [radius.sample(t); 4],
            }
            .map(|r| r.max(0.0));
            let s = smoothing.sample(t).clamp(0.0, 1.0);
            (
                rounded_rect(Rect::new(0.0, 0.0, w, h), r, s),
                Fill::NonZero,
                Some((r, s)),
            )
        }
        Shape::Ellipse {
            size,
            start,
            end,
            inner,
        } => {
            let (w, h) = size_of(size);
            let (path, rule) = ellipse_arc(
                w,
                h,
                start.sample(t),
                end.sample(t),
                inner.sample(t).clamp(0.0, 1.0),
            );
            (path, rule, None)
        }
        Shape::Polygon {
            size,
            sides,
            radius,
        } => {
            let (w, h) = size_of(size);
            let n = Shape::SIDES.clamp(sides.sample(t).round()) as usize;
            let pts: Vec<Point> = (0..n)
                .map(|i| polar(1.0, -90.0 + 360.0 * i as f64 / n as f64))
                .collect();
            let pts = fit(&pts, w, h);
            let r = radius.sample(t).max(0.0);
            (
                rounded_polyline(&pts, &vec![r; n], true),
                Fill::NonZero,
                None,
            )
        }
        Shape::Star {
            size,
            points,
            inner,
            radius,
        } => {
            let (w, h) = size_of(size);
            let n = Shape::SIDES.clamp(points.sample(t).round()) as usize;
            let k = inner.sample(t).clamp(0.0, 1.0);
            let pts: Vec<Point> = (0..2 * n)
                .map(|i| {
                    let r = if i % 2 == 0 { 1.0 } else { k };
                    polar(r, -90.0 + 180.0 * i as f64 / n as f64)
                })
                .collect();
            // Outer corners fit inside the box (like Figma).
            let outer: Vec<Point> = pts.iter().step_by(2).copied().collect();
            let pts = fit_by(&pts, &outer, w, h);
            let r = radius.sample(t).max(0.0);
            (
                rounded_polyline(&pts, &vec![r; 2 * n], true),
                Fill::NonZero,
                None,
            )
        }
        Shape::Path { points, closed } => (bezier_path(points, *closed, t), Fill::NonZero, None),
    }
}

fn polar(r: f64, deg: f64) -> Point {
    let a = deg.to_radians();
    Point::new(r * a.cos(), r * a.sin())
}

/// Scales the points so that their bounding box is (0,0)–(w,h).
fn fit(pts: &[Point], w: f64, h: f64) -> Vec<Point> {
    fit_by(pts, pts, w, h)
}

fn fit_by(pts: &[Point], frame: &[Point], w: f64, h: f64) -> Vec<Point> {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in frame {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    let sx = if x1 > x0 { w / (x1 - x0) } else { 0.0 };
    let sy = if y1 > y0 { h / (y1 - y0) } else { 0.0 };
    pts.iter()
        .map(|p| Point::new((p.x - x0) * sx, (p.y - y0) * sy))
        .collect()
}

/// Rectangle with per-corner radii and optional smoothing.
/// Corners: top left, top right, bottom right, bottom left.
pub(crate) fn rounded_rect(rect: Rect, r: [f64; 4], smoothing: f64) -> BezPath {
    let (w, h) = (rect.width().max(0.0), rect.height().max(0.0));
    let budget = w.min(h) / 2.0;
    if smoothing <= 0.0 || r.iter().all(|r| *r <= 0.0) {
        let c = |v: f64| v.min(budget).max(0.0);
        return RoundedRect::from_rect(
            rect,
            RoundedRectRadii::new(c(r[0]), c(r[1]), c(r[2]), c(r[3])),
        )
        .to_path(0.1);
    }
    let o = rect.origin();
    let corners = [
        // (corner point, incoming direction, outgoing direction)
        (
            o + Vec2::new(w, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 1.0),
        ),
        (
            o + Vec2::new(w, h),
            Vec2::new(0.0, 1.0),
            Vec2::new(-1.0, 0.0),
        ),
        (
            o + Vec2::new(0.0, h),
            Vec2::new(-1.0, 0.0),
            Vec2::new(0.0, -1.0),
        ),
        (o, Vec2::new(0.0, -1.0), Vec2::new(1.0, 0.0)),
    ];
    // Radius order follows the corner order: top right, bottom right, bottom left, top left.
    let radii = [r[1], r[2], r[3], r[0]];
    let params: Vec<Squircle> = radii
        .iter()
        .map(|r| Squircle::new(*r, smoothing, budget))
        .collect();
    let mut path = BezPath::new();
    // Start from the end of the top-left corner.
    path.move_to(o + Vec2::new(params[3].p, 0.0));
    for (i, (c, e1, e2)) in corners.iter().enumerate() {
        let q = &params[i];
        path.line_to(*c - *e1 * q.p);
        q.draw(&mut path, *c, *e1, *e2);
    }
    path.close_path();
    path
}

/// Figma's corner smoothing curve (see "Desperately seeking squircles"):
/// a shortened circular arc between two cubic curves.
struct Squircle {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    p: f64,
    arc: f64,
    r: f64,
}

impl Squircle {
    fn new(radius: f64, smoothing: f64, budget: f64) -> Self {
        let r = radius.clamp(0.0, budget);
        if r <= 0.0 {
            return Self {
                a: 0.0,
                b: 0.0,
                c: 0.0,
                d: 0.0,
                p: 0.0,
                arc: 0.0,
                r: 0.0,
            };
        }
        let mut s = smoothing;
        let mut p = (1.0 + s) * r;
        let max_s = budget / r - 1.0;
        s = s.min(max_s).max(0.0);
        p = p.min(budget);
        let arc_measure = 90.0 * (1.0 - s);
        let arc = (arc_measure / 2.0).to_radians().sin() * r * SQRT_2;
        let alpha = (90.0 - arc_measure) / 2.0;
        let p3_to_p4 = r * (alpha / 2.0).to_radians().tan();
        let beta = 45.0 * s;
        let c = p3_to_p4 * beta.to_radians().cos();
        let d = c * beta.to_radians().tan();
        let b = (p - arc - c - d) / 3.0;
        let a = 2.0 * b;
        Self {
            a,
            b,
            c,
            d,
            p,
            arc,
            r,
        }
    }

    /// Draws the corner; the path is at `c - e1·p` and ends at `c + e2·p`.
    fn draw(&self, path: &mut BezPath, c: Point, e1: Vec2, e2: Vec2) {
        if self.r <= 0.0 {
            path.line_to(c);
            return;
        }
        let Self {
            a,
            b,
            c: cc,
            d,
            p,
            arc,
            r,
        } = *self;
        let s = c - e1 * p;
        let p3 = s + e1 * (a + b + cc) + e2 * d;
        path.curve_to(s + e1 * a, s + e1 * (a + b), p3);
        let p4 = p3 + e1 * arc + e2 * arc;
        let svg = SvgArc {
            from: p3,
            to: p4,
            radii: Vec2::new(r, r),
            x_rotation: 0.0,
            large_arc: false,
            sweep: true,
        };
        match Arc::from_svg_arc(&svg) {
            Some(arc) => arc.to_cubic_beziers(0.1, |p1, p2, p| path.curve_to(p1, p2, p)),
            None => path.line_to(p4),
        }
        path.curve_to(
            p4 + e1 * d + e2 * cc,
            p4 + e1 * d + e2 * (b + cc),
            p4 + e1 * d + e2 * (a + b + cc),
        );
    }
}

/// Ellipse or arc: angles in degrees (0 = right, clockwise); `inner` is the inner radius ratio.
fn ellipse_arc(w: f64, h: f64, start: f64, end: f64, inner: f64) -> (BezPath, Fill) {
    let rect = Rect::new(0.0, 0.0, w, h);
    let center = rect.center();
    let radii = Vec2::new(w / 2.0, h / 2.0);
    let sweep = (end - start).clamp(-360.0, 360.0);
    let full = sweep.abs() >= 360.0 - 1e-6;
    if full {
        let mut path = Ellipse::from_rect(rect).to_path(0.1);
        if inner > 0.0 {
            let hole = Ellipse::new(center, radii * inner, 0.0).to_path(0.1);
            path.extend(hole.reverse_subpaths());
        }
        return (path, Fill::NonZero);
    }
    let (a0, sw) = (start.to_radians(), sweep.to_radians());
    let outer = Arc::new(center, radii, a0, sw, 0.0);
    let mut path = BezPath::new();
    path.move_to(center + Vec2::new(radii.x * a0.cos(), radii.y * a0.sin()));
    path.extend(outer.append_iter(0.1));
    if inner > 0.0 {
        let ri = radii * inner;
        let a1 = a0 + sw;
        path.line_to(center + Vec2::new(ri.x * a1.cos(), ri.y * a1.sin()));
        path.extend(Arc::new(center, ri, a1, -sw, 0.0).append_iter(0.1));
    } else {
        path.line_to(center);
    }
    path.close_path();
    (path, Fill::NonZero)
}

/// Polygon (closed) or polyline (open) with rounded corners.
fn rounded_polyline(pts: &[Point], radii: &[f64], closed: bool) -> BezPath {
    let n = pts.len();
    let mut path = BezPath::new();
    if n < 2 {
        return path;
    }
    let corner = |i: usize| -> Option<(Point, Point, Point, Point)> {
        if !closed && (i == 0 || i == n - 1) {
            return None;
        }
        round_corner(pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n], radii[i])
    };
    let corners: Vec<_> = (0..n).map(corner).collect();
    let start = match corners[0] {
        Some((_, _, _, b)) if closed => b,
        _ => pts[0],
    };
    path.move_to(start);
    let last = if closed { n } else { n - 1 };
    for step in 1..=last {
        let i = step % n;
        match corners[i] {
            Some((a, c1, c2, b)) => {
                path.line_to(a);
                path.curve_to(c1, c2, b);
            }
            None => path.line_to(pts[i]),
        }
    }
    if closed {
        path.close_path();
    }
    path
}

/// Curve that rounds corner `v` with radius `r`: (start, control 1, control 2, end).
fn round_corner(
    prev: Point,
    v: Point,
    next: Point,
    r: f64,
) -> Option<(Point, Point, Point, Point)> {
    if r <= 0.0 {
        return None;
    }
    let (d1, d2) = (prev - v, next - v);
    let (l1, l2) = (d1.hypot(), d2.hypot());
    if l1 < 1e-9 || l2 < 1e-9 {
        return None;
    }
    let (u1, u2) = (d1 / l1, d2 / l2);
    let theta = u1.dot(u2).clamp(-1.0, 1.0).acos();
    if theta < 1e-6 || (PI - theta) < 1e-6 {
        return None;
    }
    let half = (theta / 2.0).tan();
    let t = (r / half).min(l1 / 2.0).min(l2 / 2.0);
    let r = t * half;
    let phi = PI - theta;
    let k = 4.0 / 3.0 * (phi / 4.0).tan() * r;
    let (a, b) = (v + u1 * t, v + u2 * t);
    Some((a, a - u1 * k, b - u2 * k, b))
}

/// Path from points and handles; the corner radius is applied at points that are straight on both sides.
fn bezier_path(points: &[PathPoint], closed: bool, t: Time) -> BezPath {
    let n = points.len();
    let mut path = BezPath::new();
    if n == 0 {
        return path;
    }
    let p: Vec<Point> = points
        .iter()
        .map(|q| {
            let v = q.position.sample(t);
            Point::new(v.x, v.y)
        })
        .collect();
    let hin: Vec<Vec2> = points
        .iter()
        .map(|q| {
            let v = q.handle_in.sample(t);
            Vec2::new(v.x, v.y)
        })
        .collect();
    let hout: Vec<Vec2> = points
        .iter()
        .map(|q| {
            let v = q.handle_out.sample(t);
            Vec2::new(v.x, v.y)
        })
        .collect();
    let zero = |v: Vec2| v.hypot2() < 1e-12;
    // Is the segment i → i+1 straight?
    let straight = |i: usize| zero(hout[i]) && zero(hin[(i + 1) % n]);
    let corners: Vec<Option<(Point, Point, Point, Point)>> = (0..n)
        .map(|i| {
            let has_prev = closed || i > 0;
            let has_next = closed || i + 1 < n;
            if !has_prev || !has_next || n < 3 && !closed {
                return None;
            }
            let pi = (i + n - 1) % n;
            if !straight(pi) || !straight(i) {
                return None;
            }
            round_corner(p[pi], p[i], p[(i + 1) % n], points[i].radius.sample(t))
        })
        .collect();
    let entry = |i: usize| corners[i].map_or(p[i], |c| c.0);
    let exit = |i: usize| corners[i].map_or(p[i], |c| c.3);
    path.move_to(exit(0));
    let segs = if closed { n } else { n - 1 };
    for i in 0..segs {
        let j = (i + 1) % n;
        if straight(i) {
            path.line_to(entry(j));
        } else {
            path.curve_to(p[i] + hout[i], p[j] + hin[j], p[j]);
        }
        if let Some((_, c1, c2, b)) = corners[j]
            && (closed || j + 1 < n)
        {
            path.curve_to(c1, c2, b);
        }
    }
    if closed {
        path.close_path();
    }
    path
}

// ---------------------------------------------------------------------------
// Paints
// ---------------------------------------------------------------------------

pub(crate) fn to_peniko(c: Color) -> peniko::Color {
    peniko::Color::new([c.r, c.g, c.b, c.a])
}

pub(crate) fn brush(p: &Paint, size: Vec2, t: Time) -> Option<(Brush, Option<Affine>)> {
    let alpha = p.opacity.sample(t).clamp(0.0, 1.0) as f32;
    if alpha <= 0.0 {
        return None;
    }
    let at = |v: &motioon_model::Property<motioon_model::Vec2>| {
        let v = v.sample(t);
        Point::new(v.x * size.x, v.y * size.y)
    };
    let stops = |list: &[motioon_model::ColorStop]| -> Vec<(f32, peniko::Color)> {
        list.iter()
            .map(|s| {
                (
                    s.position.clamp(0.0, 1.0) as f32,
                    to_peniko(s.color.sample(t)),
                )
            })
            .collect()
    };
    let gradient = |g: Gradient, list: &[motioon_model::ColorStop]| {
        Brush::Gradient(g.with_stops(stops(list).as_slice()).multiply_alpha(alpha))
    };
    Some(match &p.kind {
        PaintKind::Solid { color } => {
            let c = color.sample(t);
            (Brush::Solid(to_peniko(c.with_alpha(c.a * alpha))), None)
        }
        PaintKind::Linear { start, end, stops } => (
            gradient(Gradient::new_linear(at(start), at(end)), stops),
            None,
        ),
        // Elliptical: a unit circular gradient, scaled to the radii by the brush transform.
        // Diamond gradients are drawn this way too (approximately).
        PaintKind::Radial {
            center,
            radius,
            stops,
        }
        | PaintKind::Diamond {
            center,
            radius,
            stops,
        } => {
            let c = at(center);
            let r = radius.sample(t);
            let (rx, ry) = ((r.x * size.x).max(1e-6), (r.y * size.y).max(1e-6));
            (
                gradient(Gradient::new_radial((0.0, 0.0), 1.0), stops),
                Some(Affine::translate(c.to_vec2()) * Affine::scale_non_uniform(rx, ry)),
            )
        }
        PaintKind::Angular {
            center,
            angle,
            stops,
        } => {
            let a = angle.sample(t).to_radians() as f32;
            (
                gradient(
                    Gradient::new_sweep(at(center), a, a + std::f32::consts::TAU),
                    stops,
                ),
                None,
            )
        }
    })
}

/// Fill brushes, bottom to top, each with how it mixes with what is under it.
pub(crate) type Fills = Vec<(Brush, Option<Affine>, motioon_model::BlendMode)>;

/// The visible fills of `list` as brushes over a content box of `size` at `t`.
pub(crate) fn fill_brushes(list: &[Paint], size: Vec2, t: Time) -> Fills {
    list.iter()
        .filter(|p| p.visible)
        .filter_map(|p| brush(p, size, t).map(|(b, bx)| (b, bx, p.blend)))
        .collect()
}

/// Where the layers of a pass-through precomp may draw: its box (where it is drawn), or for
/// one inside another, where their boxes meet (a convex polygon on the canvas).
#[derive(Clone, Debug)]
pub(crate) enum PassArea {
    Box(Affine, kurbo::Rect),
    Meet(Vec<kurbo::Point>),
}

impl PassArea {
    /// Its corners on the canvas.
    pub(crate) fn corners(&self) -> Vec<kurbo::Point> {
        match self {
            PassArea::Box(at, r) => quad(*at, *r),
            PassArea::Meet(points) => points.clone(),
        }
    }

    /// The area of a pass-through precomp's `inner` box drawn inside this one.
    pub(crate) fn within(&self, inner: PassArea) -> PassArea {
        PassArea::Meet(convex_meet(&inner.corners(), &self.corners()))
    }

    /// Whether `p` (on the canvas) is inside.
    pub(crate) fn contains(&self, p: kurbo::Point) -> bool {
        match self {
            PassArea::Box(at, r) => {
                let q = at.inverse() * p;
                q.x >= r.x0 && q.x <= r.x1 && q.y >= r.y0 && q.y <= r.y1
            }
            PassArea::Meet(points) => {
                // Inside a convex polygon: on the same side of every edge.
                let side = |i: usize| {
                    let (a, b) = (points[i], points[(i + 1) % points.len()]);
                    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
                };
                let sides: Vec<f64> = (0..points.len()).map(side).collect();
                points.len() >= 3
                    && (sides.iter().all(|s| *s >= -1e-6) || sides.iter().all(|s| *s <= 1e-6))
            }
        }
    }

    /// A clip to it (`push_clip_layer`).
    pub(crate) fn push_clip(&self, scene: &mut Scene) {
        match self {
            PassArea::Box(at, r) => scene.push_clip_layer(Fill::NonZero, *at, r),
            PassArea::Meet(points) => {
                scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &polygon(points))
            }
        }
    }

    /// A group clipped to it, mixed by `mode` at `alpha`.
    pub(crate) fn push_layer(&self, scene: &mut Scene, mode: peniko::BlendMode, alpha: f32) {
        match self {
            PassArea::Box(at, r) => scene.push_layer(Fill::NonZero, mode, alpha, *at, r),
            PassArea::Meet(points) => scene.push_layer(
                Fill::NonZero,
                mode,
                alpha,
                Affine::IDENTITY,
                &polygon(points),
            ),
        }
    }
}

thread_local! {
    /// The pass-through area the layer being drawn is in, when the layer is drawn paint by
    /// paint (it blends, and goes past the area): each paint is clipped to it on its own, so
    /// no clip ever holds a blend (vello #1198).
    static PASS: std::cell::RefCell<Option<PassArea>> = const { std::cell::RefCell::new(None) };
}

/// The pass-through area paints are clipped to (see `PASS`) while it lives; the one before
/// comes back when it is dropped, an error on the way included.
pub(crate) struct PassClip(Option<PassArea>);

impl PassClip {
    pub(crate) fn set(clip: Option<PassArea>) -> Self {
        PassClip(PASS.with(|p| p.replace(clip)))
    }
}

impl Drop for PassClip {
    fn drop(&mut self) {
        let before = self.0.take();
        PASS.with(|p| p.replace(before));
    }
}

/// Draws with `draw`, clipped to the pass-through area when there is one.
pub(crate) fn clipped_to_pass(scene: &mut Scene, draw: impl FnOnce(&mut Scene)) {
    match PASS.with(|p| p.borrow().clone()) {
        None => draw(scene),
        Some(area) => {
            area.push_clip(scene);
            draw(scene);
            scene.pop_layer();
        }
    }
}

/// Draws with `draw`, mixed with what is under it by `blend` (a layer of its own over the
/// scene drawn so far); a normal paint is drawn as it is. The layer covers only `clip` (where
/// it is, and a box that holds everything `draw` paints): a blend layer over the whole frame
/// costs every tile of it, once per paint. In a pass-through box, the layer covers where
/// that box and the paint's meet.
pub(crate) fn blended(
    scene: &mut Scene,
    blend: motioon_model::BlendMode,
    clip: impl FnOnce() -> (Affine, kurbo::Rect),
    draw: impl FnOnce(&mut Scene),
) {
    if blend.is_normal() {
        clipped_to_pass(scene, draw);
        return;
    }
    let (at, area) = clip();
    let mode = crate::compositor::to_blend(blend);
    match PASS.with(|p| p.borrow().clone()) {
        None => scene.push_layer(Fill::NonZero, mode, 1.0, at, &area),
        Some(pass) => {
            let meet = convex_meet(&quad(at, area), &pass.corners());
            scene.push_layer(Fill::NonZero, mode, 1.0, Affine::IDENTITY, &polygon(&meet));
        }
    }
    draw(scene);
    scene.pop_layer();
}

/// A box's corners where `at` puts them.
fn quad(at: Affine, r: kurbo::Rect) -> Vec<kurbo::Point> {
    [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)]
        .into_iter()
        .map(|(x, y)| at * kurbo::Point::new(x, y))
        .collect()
}

/// Where two convex polygons overlap (Sutherland–Hodgman: `subject` cut by each edge of
/// `clip`), as a polygon; empty when they don't.
pub(crate) fn convex_meet(subject: &[kurbo::Point], clip: &[kurbo::Point]) -> Vec<kurbo::Point> {
    let cross = |a: kurbo::Point, b: kurbo::Point, p: kurbo::Point| {
        (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
    };
    // Which side is inside, from the clip polygon's winding.
    let area: f64 = (0..clip.len())
        .map(|i| {
            let (a, b) = (clip[i], clip[(i + 1) % clip.len()]);
            a.x * b.y - b.x * a.y
        })
        .sum();
    let side = if area >= 0.0 { 1.0 } else { -1.0 };
    let mut out: Vec<kurbo::Point> = subject.to_vec();
    for i in 0..clip.len() {
        let (a, b) = (clip[i], clip[(i + 1) % clip.len()]);
        let input = std::mem::take(&mut out);
        for j in 0..input.len() {
            let (p, q) = (input[j], input[(j + 1) % input.len()]);
            let (dp, dq) = (side * cross(a, b, p), side * cross(a, b, q));
            if dp >= 0.0 {
                out.push(p);
            }
            if (dp >= 0.0) != (dq >= 0.0) {
                let k = dp / (dp - dq);
                out.push(p + (q - p) * k);
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

/// A closed path through `points`.
fn polygon(points: &[kurbo::Point]) -> kurbo::BezPath {
    let mut path = kurbo::BezPath::new();
    for (i, p) in points.iter().enumerate() {
        if i == 0 {
            path.move_to(*p);
        } else {
            path.line_to(*p);
        }
    }
    path.close_path();
    path
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

pub(crate) fn draw(scene: &mut Scene, xf: Affine, s: &ShapeDraw) {
    for (b, bx, blend) in &s.fills {
        blended(
            scene,
            *blend,
            || (xf, s.path.bounding_box().inflate(1.0, 1.0)),
            |scene| scene.fill(s.fill_rule, xf, b, *bx, &s.path),
        );
    }
    // Strokes that all draw normally are drawn together as they always were; a blended one
    // is drawn on its own (clip and arrowheads included) in a group mixed with what is under.
    if s.strokes.iter().all(|(_, _, blend)| blend.is_normal()) {
        let all: Vec<(Brush, Option<Affine>)> = s
            .strokes
            .iter()
            .map(|(b, bx, _)| (b.clone(), *bx))
            .collect();
        clipped_to_pass(scene, |scene| draw_strokes(scene, xf, s, &all));
    } else {
        // The outline reaches past the path by its weight (twice that outside, arrowheads
        // further): a generous margin, the layer only has to hold it.
        let margin = s.width * 6.0 + 4.0;
        for (b, bx, blend) in &s.strokes {
            blended(
                scene,
                *blend,
                || (xf, s.path.bounding_box().inflate(margin, margin)),
                |scene| draw_strokes(scene, xf, s, &[(b.clone(), *bx)]),
            );
        }
    }
}

/// The shape's outline in `strokes` (its weight, alignment, dashes, caps and arrowheads).
fn draw_strokes(scene: &mut Scene, xf: Affine, s: &ShapeDraw, strokes: &[(Brush, Option<Affine>)]) {
    let (trimmed, offset) = match s.trim {
        Some((start, end)) if start >= end => return,
        Some((start, end)) if start > 0.0 || end < 1.0 => {
            let (path, offset) = trim_path(&s.path, start, end);
            (Some(path), offset)
        }
        _ => (None, 0.0),
    };
    let closed = s.closed && trimmed.is_none();
    let path = trimmed.as_ref().unwrap_or(&s.path);
    if strokes.is_empty() || path.elements().is_empty() {
        return;
    }
    if let (Some(sides), Some((r, sm))) = (s.sides, s.rect) {
        let band = side_band(s.size, r, sm, sides, s.align);
        for (b, bx) in strokes {
            scene.fill(Fill::EvenOdd, xf, b, *bx, &band);
        }
        return;
    }
    if s.width <= 0.0 {
        return;
    }
    let arrows =
        |cap: StrokeCap| !matches!(cap, StrokeCap::None | StrokeCap::Round | StrokeCap::Square);
    if !s.profile.is_empty() {
        let profile = if let Some((start, end)) = s.trim.filter(|_| trimmed.is_some()) {
            let at = |x: f64| {
                let i = s.profile.partition_point(|p| p.position < x);
                match (i.checked_sub(1).map(|i| &s.profile[i]), s.profile.get(i)) {
                    (Some(a), Some(b)) if b.position > a.position => {
                        a.width + (b.width - a.width) * (x - a.position) / (b.position - a.position)
                    }
                    (Some(a), _) => a.width,
                    (_, Some(b)) => b.width,
                    _ => 1.0,
                }
            };
            let mut range = vec![WidthPoint {
                position: 0.0,
                width: at(start),
            }];
            range.extend(
                s.profile
                    .iter()
                    .filter(|p| p.position > start && p.position < end)
                    .map(|p| WidthPoint {
                        position: (p.position - start) / (end - start),
                        width: p.width,
                    }),
            );
            range.push(WidthPoint {
                position: 1.0,
                width: at(end),
            });
            range
        } else {
            s.profile.clone()
        };
        let outline = variable_outline(path, s.width, &profile);
        for (b, bx) in strokes {
            scene.fill(Fill::NonZero, xf, b, *bx, &outline);
        }
    } else {
        let kcap = |c: StrokeCap| match c {
            StrokeCap::Round => kurbo::Cap::Round,
            StrokeCap::Square => kurbo::Cap::Square,
            _ => kurbo::Cap::Butt,
        };
        let mut stroke = Stroke::new(s.width)
            .with_join(s.join)
            .with_miter_limit(s.miter_limit);
        if closed {
            // On a closed shape the cap is only visible with dashes.
            stroke = stroke.with_caps(kcap(s.start_cap));
        } else {
            stroke = stroke
                .with_start_cap(kcap(s.start_cap))
                .with_end_cap(kcap(s.end_cap));
        }
        if !s.dash.is_empty() && s.dash.iter().any(|d| *d > 0.0) {
            stroke = stroke.with_dashes(s.dash_offset + offset, s.dash.iter().copied());
        }
        let align = if closed { s.align } else { StrokeAlign::Center };
        match align {
            StrokeAlign::Center => {
                for (b, bx) in strokes {
                    stroke_path(scene, &stroke, xf, b, *bx, path);
                }
            }
            StrokeAlign::Inside | StrokeAlign::Outside => {
                // Drawn at twice the weight and clipped to the inside / outside of the shape.
                let mut wide = stroke.clone();
                wide.width = s.width * 2.0;
                if align == StrokeAlign::Inside {
                    scene.push_clip_layer(s.fill_rule, xf, path);
                } else {
                    let mut clip = s
                        .path
                        .bounding_box()
                        .inflate(s.width * 3.0 + 1.0, s.width * 3.0 + 1.0)
                        .to_path(0.1);
                    clip.extend(s.path.iter());
                    scene.push_clip_layer(Fill::EvenOdd, xf, &clip);
                }
                for (b, bx) in strokes {
                    stroke_path(scene, &wide, xf, b, *bx, path);
                }
                scene.pop_layer();
            }
        }
    }
    if !closed && (arrows(s.start_cap) || arrows(s.end_cap)) {
        let ends = end_tangents(path);
        let w = s.width.max(0.5);
        for (cap, end) in [(s.start_cap, ends.0), (s.end_cap, ends.1)] {
            let Some((tip, dir)) = end else { continue };
            if !arrows(cap) {
                continue;
            }
            let (shape, filled) = marker(cap, tip, dir, w);
            for (b, bx) in strokes {
                if filled {
                    scene.fill(Fill::NonZero, xf, b, *bx, &shape);
                } else {
                    let st = Stroke::new(w)
                        .with_join(kurbo::Join::Miter)
                        .with_caps(kurbo::Cap::Butt);
                    stroke_path(scene, &st, xf, b, *bx, &shape);
                }
            }
        }
    }
}

fn trim_path(path: &BezPath, start: f64, end: f64) -> (BezPath, f64) {
    let accuracy = 0.001;
    let segments: Vec<_> = path.segments().map(|s| (s, s.arclen(accuracy))).collect();
    let total: f64 = segments.iter().map(|(_, length)| length).sum();
    let (from, to) = (total * start, total * end);
    let mut distance = 0.0;
    let mut result = BezPath::new();
    for (segment, length) in segments {
        if length > 0.0 && distance < to && distance + length > from {
            let a = segment.inv_arclen((from - distance).clamp(0.0, length), accuracy);
            let b = segment.inv_arclen((to - distance).clamp(0.0, length), accuracy);
            let portion = segment.subsegment(a..b);
            if result.elements().is_empty() {
                result.move_to(portion.start());
            }
            result.push(portion.as_path_el());
        }
        distance += length;
    }
    (result, from)
}

/// Strokes a path. Miter joins are expanded into an outline on the CPU (kurbo) and filled
/// instead of using vello's GPU stroker: its miter test compares an unnormalized cross product
/// with a fixed threshold (`TANGENT_THRESH²` = 1e-12 in `flatten.wgsl`), so a nearly collinear
/// join between long segments passes it. One example is a rounded-rect corner curve meeting a
/// 1400 px edge with float noise such as -3.6e-15. The miter point then flies off, and the stray
/// edge fills the tile rows all the way to the right edge of the frame. Round and bevel joins
/// have no such division and stay on the GPU.
pub(crate) fn stroke_path(
    scene: &mut Scene,
    stroke: &Stroke,
    xf: Affine,
    brush: &Brush,
    brush_xf: Option<Affine>,
    path: &BezPath,
) {
    if stroke.join != kurbo::Join::Miter {
        scene.stroke(stroke, xf, brush, brush_xf, path);
        return;
    }
    // About 0.05 px of error after the transform.
    let scale = xf.determinant().abs().sqrt().max(1e-6);
    let tolerance = (0.05 / scale).clamp(1e-4, 1.0);
    let outline = kurbo::stroke(
        path.iter(),
        stroke,
        &kurbo::StrokeOpts::default(),
        tolerance,
    );
    scene.fill(Fill::NonZero, xf, brush, brush_xf, &outline);
}

/// End point and outward-facing direction.
type End = Option<(Point, Vec2)>;

/// Ends of an open path and their outward-facing directions: (start, end).
fn end_tangents(path: &BezPath) -> (End, End) {
    let segs: Vec<PathSeg> = path.segments().collect();
    let dir = |v: Vec2| (v.hypot2() > 1e-12).then(|| v.normalize());
    let start = segs.first().and_then(|s| {
        let (p0, rest) = match s {
            PathSeg::Line(l) => (l.p0, vec![l.p1]),
            PathSeg::Quad(q) => (q.p0, vec![q.p1, q.p2]),
            PathSeg::Cubic(c) => (c.p0, vec![c.p1, c.p2, c.p3]),
        };
        rest.iter().find_map(|q| dir(p0 - *q)).map(|d| (p0, d))
    });
    let end = segs.last().and_then(|s| {
        let (p3, rest) = match s {
            PathSeg::Line(l) => (l.p1, vec![l.p0]),
            PathSeg::Quad(q) => (q.p2, vec![q.p1, q.p0]),
            PathSeg::Cubic(c) => (c.p3, vec![c.p2, c.p1, c.p0]),
        };
        rest.iter().find_map(|q| dir(p3 - *q)).map(|d| (p3, d))
    });
    (start, end)
}

/// End marker: `tip` is the end point, `dir` the outward unit direction. (shape, is filled)
fn marker(cap: StrokeCap, tip: Point, dir: Vec2, w: f64) -> (BezPath, bool) {
    let n = Vec2::new(-dir.y, dir.x);
    let m = 2.5 * w + 3.0;
    let mut p = BezPath::new();
    match cap {
        StrokeCap::LineArrow => {
            let back = -dir * (m * 1.2);
            let a = 40f64.to_radians();
            let wing = |s: f64| tip + back * a.cos() + n * (s * m * 1.2 * a.sin());
            // The cap is placed half the weight further out so the inner corner covers the line end.
            let tip2 = tip + dir * (w * 0.5);
            p.move_to(wing(1.0));
            p.line_to(tip2);
            p.line_to(wing(-1.0));
            (p, false)
        }
        StrokeCap::TriangleArrow => {
            let side = m * 1.5;
            let base = tip - dir * (side * 3f64.sqrt() / 2.0);
            p.move_to(tip + dir * (w * 0.25));
            p.line_to(base + n * (side / 2.0));
            p.line_to(base - n * (side / 2.0));
            p.close_path();
            (p, true)
        }
        StrokeCap::ReversedTriangle => {
            let side = m * 1.5;
            let apex = tip - dir * (side * 3f64.sqrt() / 2.0);
            p.move_to(apex);
            p.line_to(tip + n * (side / 2.0));
            p.line_to(tip - n * (side / 2.0));
            p.close_path();
            (p, true)
        }
        StrokeCap::CircleArrow => (
            Ellipse::new(tip, Vec2::splat(m * 0.7), 0.0).to_path(0.1),
            true,
        ),
        StrokeCap::DiamondArrow => {
            let r = m * 0.8;
            p.move_to(tip + dir * r);
            p.line_to(tip + n * r);
            p.line_to(tip - dir * r);
            p.line_to(tip - n * r);
            p.close_path();
            (p, true)
        }
        StrokeCap::None | StrokeCap::Round | StrokeCap::Square => (p, true),
    }
}

/// Outline of a variable-width stroke (gets filled).
fn variable_outline(path: &BezPath, width: f64, profile: &[WidthPoint]) -> BezPath {
    let mut subpaths: Vec<(Vec<Point>, bool)> = Vec::new();
    kurbo::flatten(path.iter(), 0.25, |el| match el {
        PathEl::MoveTo(p) => subpaths.push((vec![p], false)),
        PathEl::LineTo(p) => {
            if let Some((v, _)) = subpaths.last_mut()
                && v.last().is_none_or(|q| (*q - p).hypot2() > 1e-12)
            {
                v.push(p);
            }
        }
        PathEl::ClosePath => {
            if let Some((v, c)) = subpaths.last_mut() {
                *c = true;
                if v.len() > 1 && (v[0] - v[v.len() - 1]).hypot2() < 1e-12 {
                    v.pop();
                }
            }
        }
        _ => {}
    });
    let mut out = BezPath::new();
    for (pts, closed) in subpaths {
        let n = pts.len();
        if n < 2 {
            continue;
        }
        // Length along the path.
        let mut len = vec![0.0; n];
        for i in 1..n {
            len[i] = len[i - 1] + (pts[i] - pts[i - 1]).hypot();
        }
        let total = len[n - 1]
            + if closed {
                (pts[0] - pts[n - 1]).hypot()
            } else {
                0.0
            };
        if total <= 0.0 {
            continue;
        }
        let tangent = |i: usize| -> Vec2 {
            let prev = if i > 0 {
                Some(pts[i - 1])
            } else if closed {
                Some(pts[n - 1])
            } else {
                None
            };
            let next = if i + 1 < n {
                Some(pts[i + 1])
            } else if closed {
                Some(pts[0])
            } else {
                None
            };
            let d = match (prev, next) {
                (Some(a), Some(b)) => (pts[i] - a).normalize() + (b - pts[i]).normalize(),
                (None, Some(b)) => b - pts[i],
                (Some(a), None) => pts[i] - a,
                _ => Vec2::new(1.0, 0.0),
            };
            if d.hypot2() < 1e-12 {
                Vec2::new(1.0, 0.0)
            } else {
                d.normalize()
            }
        };
        let side = |i: usize, s: f64| {
            let d = tangent(i);
            let half = width * profile_at(profile, len[i] / total) / 2.0;
            pts[i] + Vec2::new(-d.y, d.x) * (half * s)
        };
        if closed {
            out.move_to(side(0, 1.0));
            for i in 1..n {
                out.line_to(side(i, 1.0));
            }
            out.close_path();
            out.move_to(side(n - 1, -1.0));
            for i in (0..n - 1).rev() {
                out.line_to(side(i, -1.0));
            }
            out.close_path();
        } else {
            out.move_to(side(0, 1.0));
            for i in 1..n {
                out.line_to(side(i, 1.0));
            }
            for i in (0..n).rev() {
                out.line_to(side(i, -1.0));
            }
            out.close_path();
        }
    }
    out
}

/// Width multiplier at position `t` (0..1) of the profile; smooth transition between points.
fn profile_at(profile: &[WidthPoint], t: f64) -> f64 {
    let (Some(first), Some(last)) = (profile.first(), profile.last()) else {
        return 1.0;
    };
    if t <= first.position {
        return first.width;
    }
    if t >= last.position {
        return last.width;
    }
    for w in profile.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t <= b.position {
            let span = (b.position - a.position).max(1e-9);
            let u = (t - a.position) / span;
            let u = u * u * (3.0 - 2.0 * u);
            return a.width + (b.width - a.width) * u;
        }
    }
    last.width
}

/// Rectangle stroke with per-side weights: between the outer and inner bounds (even-odd fill).
fn side_band(size: Vec2, r: [f64; 4], sm: f64, sides: [f64; 4], align: StrokeAlign) -> BezPath {
    let [top, right, bottom, left] = sides;
    let (outer_k, inner_k) = match align {
        StrokeAlign::Inside => (0.0, 1.0),
        StrokeAlign::Center => (0.5, 0.5),
        StrokeAlign::Outside => (1.0, 0.0),
    };
    let rect = Rect::new(0.0, 0.0, size.x, size.y);
    let grow = |k: f64| {
        Rect::new(
            rect.x0 - left * k,
            rect.y0 - top * k,
            rect.x1 + right * k,
            rect.y1 + bottom * k,
        )
    };
    // The corner radius grows / shrinks by the larger of the adjacent side weights.
    let adj = [
        top.max(left),
        top.max(right),
        bottom.max(right),
        bottom.max(left),
    ];
    let radii = |k: f64| {
        let mut out = r;
        for i in 0..4 {
            out[i] = if r[i] > 0.0 {
                (r[i] + adj[i] * k).max(0.0)
            } else {
                0.0
            };
        }
        out
    };
    let outer = rounded_rect(grow(outer_k), radii(outer_k), sm);
    let inner_rect = grow(-inner_k);
    let mut band = outer;
    if inner_rect.width() > 0.0 && inner_rect.height() > 0.0 {
        band.extend(rounded_rect(inner_rect, radii(-inner_k), sm).iter());
    }
    band
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_uses_distance_across_uneven_path_segments() {
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((20.0, 0.0));
        path.line_to((20.0, 80.0));
        let (trimmed, offset) = trim_path(&path, 0.1, 0.5);
        assert_eq!(offset, 10.0);
        assert_eq!(
            trimmed.elements(),
            &[
                PathEl::MoveTo(Point::new(10.0, 0.0)),
                PathEl::LineTo(Point::new(20.0, 0.0)),
                PathEl::LineTo(Point::new(20.0, 30.0)),
            ]
        );
    }

    #[test]
    fn squircle_corner_ends_on_the_edges() {
        // A smoothed corner must be tangent to the sides and stay inside the rectangle.
        let p = rounded_rect(Rect::new(0.0, 0.0, 200.0, 100.0), [30.0; 4], 0.6);
        let b = p.bounding_box();
        assert!((b.x0).abs() < 1e-6 && (b.y0).abs() < 1e-6, "{b:?}");
        assert!(
            (b.x1 - 200.0).abs() < 1e-6 && (b.y1 - 100.0).abs() < 1e-6,
            "{b:?}"
        );
        // Smoothing starts the curve earlier along the sides (the point on the diagonal stays
        // on the same circle): the area shrinks slightly.
        let plain = rounded_rect(Rect::new(0.0, 0.0, 200.0, 100.0), [30.0; 4], 0.0);
        let (a, b) = (p.area().abs(), plain.area().abs());
        assert!(a < b && a > b - 4.0 * 30.0 * 30.0, "{a} {b}");
    }

    #[test]
    fn polygon_and_star_fill_their_box() {
        let poly = Shape::Polygon {
            size: motioon_model::Property::Static(motioon_model::Vec2::new(100.0, 80.0)),
            sides: motioon_model::Property::Static(3.0),
            radius: motioon_model::Property::Static(0.0),
        };
        let (p, _, _) = geometry(&poly, Time::ZERO);
        let b = p.bounding_box();
        assert!((b.width() - 100.0).abs() < 1e-6 && (b.height() - 80.0).abs() < 1e-6);
        let star = Shape::Star {
            size: motioon_model::Property::Static(motioon_model::Vec2::new(100.0, 100.0)),
            points: motioon_model::Property::Static(5.0),
            inner: motioon_model::Property::Static(0.4),
            radius: motioon_model::Property::Static(4.0),
        };
        let (p, _, _) = geometry(&star, Time::ZERO);
        let b = p.bounding_box();
        assert!(b.width() <= 100.0 + 1e-6 && b.height() <= 100.0 + 1e-6);
    }

    #[test]
    fn a_variable_width_stroke_follows_its_width_profile() {
        let p = [
            WidthPoint {
                position: 0.0,
                width: 0.0,
            },
            WidthPoint {
                position: 1.0,
                width: 1.0,
            },
        ];
        assert_eq!(profile_at(&p, 0.0), 0.0);
        assert!((profile_at(&p, 0.5) - 0.5).abs() < 1e-9);
        assert_eq!(profile_at(&p, 1.0), 1.0);
        let mut line = BezPath::new();
        line.move_to((0.0, 0.0));
        line.line_to((100.0, 0.0));
        let o = variable_outline(&line, 10.0, &p);
        let b = o.bounding_box();
        assert!((b.height() - 10.0).abs() < 0.5, "{b:?}");
    }
}
