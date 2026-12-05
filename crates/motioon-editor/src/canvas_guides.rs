//! Canvas smart guides and measurements.
//!
//! While a layer is moved on the canvas its bounds snap to the edges and centers of the other
//! visible layers and of the composition, and thin guide lines show the alignments. Holding ⌥
//! with a selection shows the distances to the hovered layer (or the composition). Everything
//! here works in composition coordinates with axis-aligned bounds (rotated layers use the box
//! around their corners); drawing converts to screen space so lines stay 1 px at any zoom.
//!
//! Also the drop highlights shown while files are dragged over the window.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Bounds, FontWeight, Hsla, IntoElement, ParentElement, Pixels, Point,
    SharedString, Styled, TextRun, Window, canvas, div, point, px, size,
};
use vello::kurbo::{self, Rect, Vec2};

use crate::editor::{DropZone, Editor};
use crate::theme;

impl Editor {
    /// Snap guides while moving, ⌥ measurements while hovering: drawn above the picture.
    /// Draws nothing that takes the mouse.
    pub(crate) fn canvas_guides_overlay(&self) -> Option<AnyElement> {
        let guides = self.canvas_guides.clone();
        let measures = self.canvas_measures();
        if guides.is_empty() && measures.is_none() {
            return None;
        }
        let fit_cell = self.canvas_fit.clone();
        let width = self.format().width.max(1) as f64;
        let color: Hsla = theme::canvas_guide().into();
        let text: Hsla = theme::on_accent().into();
        Some(
            canvas(
                |_, _, _| (),
                move |_, _, window, cx| {
                    let Some(fit) = fit_cell.get() else {
                        return;
                    };
                    let view = View {
                        fit,
                        scale: f32::from(fit.size.width) as f64 / width,
                    };
                    paint_guides(window, view, &guides, color);
                    if let Some((target, m)) = &measures {
                        paint_measures(window, cx, view, *target, m, color, text);
                    }
                },
            )
            .absolute()
            .size_full()
            .into_any_element(),
        )
    }

    /// The outlined layer's box, its corner handles, its anchor and its size, and the points
    /// being edited, drawn above the picture (in screen pixels, as on the picture) so they
    /// show beyond the edges of the composition, where the picture ends. Draws nothing that
    /// takes the mouse.
    pub(crate) fn canvas_selection_overlay(&self) -> Option<AnyElement> {
        let g = self.outlined.clone();
        // Points being edited (a path's, the pen's, a stroke's widths).
        let edit = (!self.clean_preview)
            .then(|| self.path_overlay().or_else(|| self.width_overlay()))
            .flatten();
        // The layer of the layout issue under the pointer in the badge's list.
        let issue = self
            .layout
            .hover
            .as_ref()
            .and_then(|id| self.geometry.iter().find(|g| &g.id == id && g.active))
            .cloned();
        if g.is_none() && edit.is_none() && issue.is_none() {
            return None;
        }
        let fit_cell = self.canvas_fit.clone();
        let width = self.format().width.max(1) as f64;
        Some(
            canvas(
                |_, _, _| (),
                move |area, _, window, cx| {
                    let Some(fit) = fit_cell.get() else {
                        return;
                    };
                    let view = View {
                        fit,
                        scale: f32::from(fit.size.width) as f64 / width,
                    };
                    crate::debug_control::mark(window, "canvas-picture", fit);
                    // Beyond the picture, but not over the panels around the canvas.
                    crate::debug_control::mark(window, "canvas-overlay", area);
                    window.with_content_mask(Some(gpui::ContentMask { bounds: area }), |window| {
                        if let Some(g) = &g {
                            paint_selection(window, cx, view, g);
                        }
                        if let Some(g) = &issue {
                            paint_issue(window, view, g);
                        }
                        if let Some(o) = &edit {
                            paint_edit(window, view, o);
                        }
                    });
                },
            )
            // Over the whole canvas area: without a corner, an absolute element stays where
            // the flow puts it, under the picture.
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    /// Drop highlight on the canvas: files dropped anywhere outside the Media panel and the
    /// timeline land here.
    pub(crate) fn canvas_drop_overlay(&self) -> Option<AnyElement> {
        let zone = self.file_drag?;
        let active = matches!(zone, DropZone::Canvas | DropZone::Window);
        Some(
            drop_frame(active, active.then_some("Drop to add to canvas"))
                .absolute()
                .top(px(8.))
                .left(px(8.))
                .right(px(8.))
                .bottom(px(8.))
                .into_any_element(),
        )
    }

    /// Drop highlight on the Assistant's chat (images dropped there are attached to the
    /// message being written).
    pub(crate) fn chat_drop_overlay(&self) -> Option<AnyElement> {
        if self.right_tab != crate::editor::RightTab::Assistant {
            return None;
        }
        let active = self.file_drag? == DropZone::Chat;
        Some(
            drop_frame(active, active.then_some("Drop images to attach"))
                .absolute()
                .top(px(52.))
                .left(px(6.))
                .right(px(6.))
                .bottom(px(6.))
                .into_any_element(),
        )
    }

    /// Drop highlight on the Media panel (files dropped there are only added to the media).
    pub(crate) fn media_drop_overlay(&self) -> Option<AnyElement> {
        let active = self.file_drag? == DropZone::Media;
        Some(
            drop_frame(active, active.then_some("Drop to add to media"))
                .absolute()
                .top(px(6.))
                .left(px(6.))
                .right(px(6.))
                .bottom(px(6.))
                .into_any_element(),
        )
    }

    /// Drop highlight on the timeline: new layers go on top, shown as a band above the rows.
    pub(crate) fn timeline_drop_overlay(&self) -> Option<AnyElement> {
        let active = self.file_drag? == DropZone::Timeline;
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom_0()
                .child(
                    drop_frame(active, active.then_some("Drop to add as new layers on top"))
                        .size_full(),
                )
                .when(active, |d| {
                    // Below the 28 px ruler and its border: where the new top row appears.
                    d.child(
                        div()
                            .absolute()
                            .top(px(28.))
                            .left_0()
                            .right_0()
                            .h(px(3.))
                            .bg(theme::accent()),
                    )
                })
                .into_any_element(),
        )
    }
}

/// A drop target frame: a faint outline for every target while files are dragged, a strong
/// one with a hint for the target under the pointer. Has no mouse handlers (does not block).
fn drop_frame(active: bool, hint: Option<&'static str>) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme::RADIUS_LG))
        .border_2()
        .border_color(if active {
            theme::accent()
        } else {
            theme::accent_bg_strong()
        })
        .when(active, |d| d.bg(theme::accent_bg()))
        .when_some(hint, |d, hint| {
            d.child(
                div()
                    .h(px(30.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded_full()
                    .bg(theme::accent())
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::on_accent())
                    .child(theme::icon("plus", 14.).text_color(theme::on_accent()))
                    .child(hint),
            )
        })
}

/// Snap distance in screen pixels.
pub const SNAP_PX: f64 = 5.0;
/// Two coordinates closer than this (composition pixels) count as aligned.
const ALIGNED: f64 = 0.02;

/// An alignment line: vertical at `x = at` (from `y = from` to `to`) or horizontal at `y = at`.
#[derive(Clone, Debug, PartialEq)]
pub struct Guide {
    pub vertical: bool,
    pub at: f64,
    pub from: f64,
    pub to: f64,
}

/// A distance line between two points with its length (composition pixels). `aux` lines are the
/// thin extensions to a target that does not overlap the selection on the other axis (no label).
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    pub a: kurbo::Point,
    pub b: kurbo::Point,
    pub value: f64,
    pub aux: bool,
}

/// Axis-aligned box around the points.
pub fn bounds_of(points: impl IntoIterator<Item = kurbo::Point>) -> Option<Rect> {
    let mut it = points.into_iter();
    let first = it.next()?;
    Some(it.fold(Rect::from_points(first, first), |r, p| r.union_pt(p)))
}

fn xs(r: &Rect) -> [f64; 3] {
    [r.x0, (r.x0 + r.x1) / 2.0, r.x1]
}

fn ys(r: &Rect) -> [f64; 3] {
    [r.y0, (r.y0 + r.y1) / 2.0, r.y1]
}

/// The smallest offset (within `tol`) that aligns one of `cands` with one of `targets`.
fn best_offset(
    cands: [f64; 3],
    targets: impl Iterator<Item = f64> + Clone,
    tol: f64,
) -> Option<f64> {
    let mut best: Option<f64> = None;
    for c in cands {
        for t in targets.clone() {
            let off = t - c;
            if off.abs() <= tol && best.is_none_or(|b| off.abs() < b.abs()) {
                best = Some(off);
            }
        }
    }
    best
}

/// Snaps `moved` (the dragged selection's bounds) to the targets and the composition.
/// Returns the correction to add to the move and the guides to draw at the snapped position.
/// `tol` is the snap distance in composition pixels.
pub fn snap(moved: Rect, targets: &[Rect], comp: Rect, tol: f64) -> (Vec2, Vec<Guide>) {
    let all: Vec<Rect> = std::iter::once(comp)
        .chain(targets.iter().copied())
        .collect();
    let dx = best_offset(xs(&moved), all.iter().flat_map(xs), tol).unwrap_or(0.0);
    let dy = best_offset(ys(&moved), all.iter().flat_map(ys), tol).unwrap_or(0.0);
    let r = moved + Vec2::new(dx, dy);
    (Vec2::new(dx, dy), guides(r, &all))
}

/// Guides for every edge or center of `r` that lines up with one of `all`; lines at the same
/// position are merged and span both boxes.
fn guides(r: Rect, all: &[Rect]) -> Vec<Guide> {
    let mut out: Vec<Guide> = Vec::new();
    let mut add = |vertical: bool, at: f64, from: f64, to: f64| match out
        .iter_mut()
        .find(|g| g.vertical == vertical && (g.at - at).abs() < ALIGNED)
    {
        Some(g) => {
            g.from = g.from.min(from);
            g.to = g.to.max(to);
        }
        None => out.push(Guide {
            vertical,
            at,
            from,
            to,
        }),
    };
    for t in all {
        for c in xs(&r) {
            if xs(t).iter().any(|v| (v - c).abs() < ALIGNED) {
                add(true, c, r.y0.min(t.y0), r.y1.max(t.y1));
            }
        }
        for c in ys(&r) {
            if ys(t).iter().any(|v| (v - c).abs() < ALIGNED) {
                add(false, c, r.x0.min(t.x0), r.x1.max(t.x1));
            }
        }
    }
    out
}

/// Distances between the selection `s` and the target `t` (Figma style): the gap when they are
/// apart on an axis; the edge-to-edge distances when one contains the other or they overlap.
pub fn measure(s: Rect, t: Rect) -> Vec<Measure> {
    let mut out = Vec::new();
    let overlap_x = s.x0 < t.x1 && t.x0 < s.x1;
    let overlap_y = s.y0 < t.y1 && t.y0 < s.y1;
    // `horizontal`: lines along x, placed at a y; otherwise along y, placed at an x.
    for horizontal in [true, false] {
        let (s0, s1, t0, t1) = if horizontal {
            (s.x0, s.x1, t.x0, t.x1)
        } else {
            (s.y0, s.y1, t.y0, t.y1)
        };
        // The other axis: where the line runs, and the target's extent there.
        let (o_s0, o_s1, o_t0, o_t1) = if horizontal {
            (s.y0, s.y1, t.y0, t.y1)
        } else {
            (s.x0, s.x1, t.x0, t.x1)
        };
        let shared = o_s0.max(o_t0) <= o_s1.min(o_t1);
        let at = if shared {
            (o_s0.max(o_t0) + o_s1.min(o_t1)) / 2.0
        } else {
            (o_s0 + o_s1) / 2.0
        };
        let pt = |along: f64, across: f64| {
            if horizontal {
                kurbo::Point::new(along, across)
            } else {
                kurbo::Point::new(across, along)
            }
        };
        let line = |a: f64, b: f64, out: &mut Vec<Measure>| {
            if (b - a).abs() > ALIGNED {
                out.push(Measure {
                    a: pt(a.min(b), at),
                    b: pt(a.max(b), at),
                    value: (b - a).abs(),
                    aux: false,
                });
            }
        };
        let gap = if s1 <= t0 {
            Some((s1, t0))
        } else if t1 <= s0 {
            Some((t1, s0))
        } else {
            None
        };
        match gap {
            Some((a, b)) => {
                line(a, b, &mut out);
                // The target is off to the side: extend its edge to the distance line.
                if !shared {
                    let edge = if s1 <= t0 { t0 } else { t1 };
                    let near = if at < o_t0 { o_t0 } else { o_t1 };
                    out.push(Measure {
                        a: pt(edge, at),
                        b: pt(edge, near),
                        value: 0.0,
                        aux: true,
                    });
                }
            }
            // Overlapping on this axis: edge-to-edge distances, only when the boxes also
            // overlap on the other axis (otherwise the gap there says it all).
            None if overlap_x && overlap_y => {
                line(s0, t0, &mut out);
                line(s1, t1, &mut out);
            }
            None => {}
        }
    }
    out
}

/// A distance as a label: whole pixels without decimals, otherwise one decimal.
pub fn label(v: f64) -> String {
    let r = motioon_model::round_to(v, 1);
    if (r - r.round()).abs() < 1e-9 {
        format!("{}", r.round() as i64)
    } else {
        format!("{r:.1}")
    }
}

/// Maps composition coordinates into the window.
#[derive(Clone, Copy)]
pub struct View {
    pub fit: Bounds<Pixels>,
    /// Screen pixels per composition pixel.
    pub scale: f64,
}

impl View {
    fn x(&self, x: f64) -> f32 {
        f32::from(self.fit.origin.x) + (x * self.scale) as f32
    }
    fn y(&self, y: f64) -> f32 {
        f32::from(self.fit.origin.y) + (y * self.scale) as f32
    }
}

/// Rounds a logical coordinate so a 1 px line covers whole device pixels.
fn crisp(v: f32, scale_factor: f32) -> f32 {
    (v * scale_factor).round() / scale_factor
}

/// A 1 px line in screen space.
fn hline(window: &mut Window, x0: f32, x1: f32, y: f32, color: Hsla) {
    let sf = window.scale_factor();
    let y = crisp(y, sf) - 0.5;
    let (x0, x1) = (crisp(x0.min(x1), sf), crisp(x0.max(x1), sf));
    window.paint_quad(gpui::fill(
        Bounds::new(point(px(x0), px(y)), size(px((x1 - x0).max(1.0)), px(1.))),
        color,
    ));
}

fn vline(window: &mut Window, x: f32, y0: f32, y1: f32, color: Hsla) {
    let sf = window.scale_factor();
    let x = crisp(x, sf) - 0.5;
    let (y0, y1) = (crisp(y0.min(y1), sf), crisp(y0.max(y1), sf));
    window.paint_quad(gpui::fill(
        Bounds::new(point(px(x), px(y0)), size(px(1.), px((y1 - y0).max(1.0)))),
        color,
    ));
}

/// Draws snap guides (thin lines across the alignments).
pub fn paint_guides(window: &mut Window, view: View, guides: &[Guide], color: Hsla) {
    for g in guides {
        if g.vertical {
            vline(window, view.x(g.at), view.y(g.from), view.y(g.to), color);
        } else {
            hline(window, view.x(g.from), view.x(g.to), view.y(g.at), color);
        }
    }
}

/// Draws the measured target's outline, the distance lines and their labels (pills with the
/// distance in composition pixels).
pub fn paint_measures(
    window: &mut Window,
    cx: &mut App,
    view: View,
    target: Option<Rect>,
    measures: &[Measure],
    color: Hsla,
    text: Hsla,
) {
    if let Some(t) = target {
        let (x0, y0, x1, y1) = (view.x(t.x0), view.y(t.y0), view.x(t.x1), view.y(t.y1));
        hline(window, x0, x1, y0, color);
        hline(window, x0, x1, y1, color);
        vline(window, x0, y0, y1, color);
        vline(window, x1, y0, y1, color);
    }
    for m in measures {
        let (ax, ay, bx, by) = (view.x(m.a.x), view.y(m.a.y), view.x(m.b.x), view.y(m.b.y));
        let horizontal = (ay - by).abs() < 0.01;
        let faded = Hsla {
            a: color.a * 0.6,
            ..color
        };
        if horizontal {
            hline(window, ax, bx, ay, if m.aux { faded } else { color });
        } else {
            vline(window, ax, ay, by, if m.aux { faded } else { color });
        }
    }
    // Labels last so lines never cross them.
    for m in measures.iter().filter(|m| !m.aux) {
        let (ax, ay, bx, by) = (view.x(m.a.x), view.y(m.a.y), view.x(m.b.x), view.y(m.b.y));
        let horizontal = (ay - by).abs() < 0.01;
        let font_size = px(11.);
        let s: SharedString = label(m.value).into();
        let run = TextRun {
            len: s.len(),
            font: window.text_style().font(),
            color: text,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_line(s, font_size, &[run], None);
        let (w, h) = (f32::from(shaped.width) + 10.0, 17.0);
        let (mx, my) = ((ax + bx) / 2.0, (ay + by) / 2.0);
        // Next to the line: below a horizontal one, right of a vertical one.
        let origin: Point<Pixels> = if horizontal {
            point(px(mx - w / 2.0), px(my + 4.0))
        } else {
            point(px(mx + 4.0), px(my - h / 2.0))
        };
        let sf = window.scale_factor();
        let origin = point(
            px(crisp(f32::from(origin.x), sf)),
            px(crisp(f32::from(origin.y), sf)),
        );
        window.paint_quad(
            gpui::fill(Bounds::new(origin, size(px(w), px(h))), color).corner_radii(px(4.)),
        );
        let _ = shaped.paint(
            point(origin.x + px(5.), origin.y),
            px(h),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

/// A closed or open line through `points`, `width` pixels wide.
fn stroke_line(
    window: &mut Window,
    points: &[Point<Pixels>],
    closed: bool,
    width: f32,
    color: Hsla,
) {
    let Some((first, rest)) = points.split_first() else {
        return;
    };
    let mut p = gpui::PathBuilder::stroke(px(width));
    p.move_to(*first);
    for q in rest {
        p.line_to(*q);
    }
    if closed {
        p.close();
    }
    if let Ok(p) = p.build() {
        window.paint_path(p, color);
    }
}

/// The inside of the shape `points` go round.
fn fill_shape(window: &mut Window, points: &[Point<Pixels>], color: Hsla) {
    let Some((first, rest)) = points.split_first() else {
        return;
    };
    let mut p = gpui::PathBuilder::fill();
    p.move_to(*first);
    for q in rest {
        p.line_to(*q);
    }
    p.close();
    if let Ok(p) = p.build() {
        window.paint_path(p, color);
    }
}

/// Points round a circle, for drawing it as a line.
fn circle(center: Point<Pixels>, radius: f32) -> Vec<Point<Pixels>> {
    const STEPS: usize = 24;
    (0..STEPS)
        .map(|k| {
            let t = k as f32 / STEPS as f32 * std::f32::consts::TAU;
            point(
                center.x + px(radius * t.cos()),
                center.y + px(radius * t.sin()),
            )
        })
        .collect()
}

/// Points being edited: the line through them, each point's handles (a line to a diamond),
/// the points (filled when selected) and the pen's ring for closing a path.
fn paint_edit(window: &mut Window, view: View, o: &crate::path_edit::Overlay) {
    let accent: Hsla = theme::canvas_selection().into();
    let white: Hsla = theme::handle_fill().into();
    let at = |p: kurbo::Point| point(px(view.x(p.x)), px(view.y(p.y)));
    // The line, flattened at a fraction of a screen pixel.
    let mut pieces: Vec<Vec<Point<Pixels>>> = Vec::new();
    let mut closed = Vec::new();
    kurbo::flatten(&o.path, 0.25 / view.scale.max(1e-6), |el| match el {
        kurbo::PathEl::MoveTo(p) => {
            pieces.push(vec![at(p)]);
            closed.push(false);
        }
        kurbo::PathEl::LineTo(p) => {
            if let Some(last) = pieces.last_mut() {
                last.push(at(p));
            }
        }
        kurbo::PathEl::ClosePath => {
            if let Some(c) = closed.last_mut() {
                *c = true;
            }
        }
        _ => {}
    });
    for (piece, closed) in pieces.iter().zip(closed) {
        stroke_line(window, piece, closed, 1.5, accent);
    }
    for (p, tip) in &o.handles {
        let (p, tip) = (at(*p), at(*tip));
        stroke_line(window, &[p, tip], false, 1.0, accent);
        let d = px(3.5);
        let diamond = [
            point(tip.x, tip.y - d),
            point(tip.x + d, tip.y),
            point(tip.x, tip.y + d),
            point(tip.x - d, tip.y),
        ];
        fill_shape(window, &diamond, white);
        stroke_line(window, &diamond, true, 1.2, accent);
    }
    for (i, (p, selected)) in o.points.iter().enumerate() {
        let c = at(*p);
        crate::debug_control::mark(
            window,
            format!("edit-point-{i}"),
            Bounds::new(point(c.x - px(4.5), c.y - px(4.5)), size(px(9.), px(9.))),
        );
        let ring = circle(c, 4.5);
        fill_shape(window, &ring, if *selected { accent } else { white });
        stroke_line(window, &ring, true, 1.5, accent);
    }
    if let Some(p) = o.close_hint {
        stroke_line(window, &circle(at(p), 8.0), true, 1.5, accent);
    }
}

/// A layer's box (turned with it), white square handles at its corners, its anchor as a
/// ring with a cross, and its size in a tag under its lowest edge.
/// A layer with a layout issue: its box in the warning color, a little outside it so a
/// selection frame on the same layer still shows.
fn paint_issue(window: &mut Window, view: View, g: &motioon_engine::LayerGeometry) {
    let warn: Hsla = theme::warn().into();
    let at = |p: kurbo::Point| point(px(view.x(p.x)), px(view.y(p.y)));
    let c = g.corners().map(at);
    let (x0, x1) = c.iter().fold((f32::MAX, f32::MIN), |(a, b), p| {
        (a.min(f32::from(p.x)), b.max(f32::from(p.x)))
    });
    let (y0, y1) = c.iter().fold((f32::MAX, f32::MIN), |(a, b), p| {
        (a.min(f32::from(p.y)), b.max(f32::from(p.y)))
    });
    crate::debug_control::mark(
        window,
        "layout-highlight",
        Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))),
    );
    stroke_line(window, &c, true, 2.5, warn);
}

fn paint_selection(
    window: &mut Window,
    cx: &mut App,
    view: View,
    g: &motioon_engine::LayerGeometry,
) {
    let accent: Hsla = theme::canvas_selection().into();
    let white: Hsla = theme::handle_fill().into();
    let at = |p: kurbo::Point| point(px(view.x(p.x)), px(view.y(p.y)));
    let c = g.corners();
    stroke_line(window, &c.map(at), true, 1.5, accent);
    // Square handles, turned with the box.
    let turn = (c[1].y - c[0].y).atan2(c[1].x - c[0].x) as f32;
    let (sin, cos) = turn.sin_cos();
    let h = 4.0_f32;
    for (i, corner) in c.into_iter().enumerate() {
        let o = at(corner);
        crate::debug_control::mark(
            window,
            format!("selection-corner-{i}"),
            Bounds::new(
                point(o.x - px(h), o.y - px(h)),
                size(px(2.0 * h), px(2.0 * h)),
            ),
        );
        let square = [(-h, -h), (h, -h), (h, h), (-h, h)]
            .map(|(x, y)| point(o.x + px(x * cos - y * sin), o.y + px(x * sin + y * cos)));
        fill_shape(window, &square, white);
        stroke_line(window, &square, true, 1.5, accent);
    }
    // The anchor: a ring and a cross.
    let a = at(g.anchor_point());
    stroke_line(window, &circle(a, 4.0), true, 1.5, white);
    let arm = px(7.0);
    stroke_line(
        window,
        &[point(a.x - arm, a.y), point(a.x + arm, a.y)],
        false,
        1.0,
        white,
    );
    stroke_line(
        window,
        &[point(a.x, a.y - arm), point(a.x, a.y + arm)],
        false,
        1.0,
        white,
    );

    // The size, under the box's lowest point on screen.
    let (w, h) = ((c[1] - c[0]).hypot(), (c[2] - c[1]).hypot());
    if w < 1e-6 && h < 1e-6 {
        return;
    }
    let s: SharedString = format!("{w:.0} × {h:.0}").into();
    let run = TextRun {
        len: s.len(),
        font: gpui::Font {
            weight: FontWeight::SEMIBOLD,
            ..window.text_style().font()
        },
        color: white,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window.text_system().shape_line(s, px(11.), &[run], None);
    let (tw, th) = (f32::from(shaped.width) + 12.0, 18.0);
    let bottom = c.iter().map(|p| view.y(p.y)).fold(f32::MIN, f32::max);
    let center = (c.iter().map(|p| view.x(p.x)).fold(f32::MAX, f32::min)
        + c.iter().map(|p| view.x(p.x)).fold(f32::MIN, f32::max))
        / 2.0;
    let sf = window.scale_factor();
    let origin = point(
        px(crisp(center - tw / 2.0, sf)),
        px(crisp(bottom + 8.0, sf)),
    );
    window.paint_quad(
        gpui::fill(Bounds::new(origin, size(px(tw), px(th))), accent).corner_radii(px(4.)),
    );
    let _ = shaped.paint(
        point(origin.x + px(6.), origin.y),
        px(th),
        gpui::TextAlign::Left,
        None,
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMP: Rect = Rect::new(0.0, 0.0, 1000.0, 500.0);

    #[test]
    fn snaps_to_composition_center() {
        // 100 wide box whose center is 3 px right of the composition center.
        let moved = Rect::new(453.0, 10.0, 553.0, 60.0);
        let (d, g) = snap(moved, &[], COMP, 5.0);
        assert_eq!(d.x, -3.0);
        assert_eq!(d.y, 0.0);
        assert!(
            g.iter()
                .any(|g| g.vertical && g.at == 500.0 && g.from == 0.0 && g.to == 500.0)
        );
    }

    #[test]
    fn snaps_edges_to_other_layers_within_tolerance() {
        let other = Rect::new(200.0, 300.0, 300.0, 400.0);
        // Left edge 4 px right of the other's right edge; top 2 px below its top.
        let moved = Rect::new(304.0, 302.0, 354.0, 352.0);
        let (d, g) = snap(moved, &[other], COMP, 5.0);
        assert_eq!((d.x, d.y), (-4.0, -2.0));
        let v = g.iter().find(|g| g.vertical && g.at == 300.0).unwrap();
        assert_eq!((v.from, v.to), (300.0, 400.0));
        assert!(g.iter().any(|g| !g.vertical && g.at == 300.0));
        // Out of range: no snap.
        let (d, _) = snap(moved + Vec2::new(10.0, 10.0), &[other], COMP, 5.0);
        assert_eq!((d.x, d.y), (0.0, 0.0));
    }

    #[test]
    fn measures_gap_and_containment() {
        let s = Rect::new(100.0, 100.0, 200.0, 200.0);
        // Target to the right, overlapping vertically: one horizontal gap line.
        let m = measure(s, Rect::new(260.0, 150.0, 300.0, 250.0));
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].value, 60.0);
        assert_eq!(m[0].a.y, 175.0);
        // Contained in the composition: four edge distances.
        let m = measure(s, COMP);
        let mut v: Vec<f64> = m.iter().map(|m| m.value).collect();
        v.sort_by(f64::total_cmp);
        assert_eq!(v, vec![100.0, 100.0, 300.0, 800.0]);
        // Diagonal: a gap on each axis plus extension lines.
        let m = measure(s, Rect::new(300.0, 300.0, 350.0, 350.0));
        assert_eq!(m.iter().filter(|m| !m.aux).count(), 2);
        assert_eq!(m.iter().filter(|m| m.aux).count(), 2);
    }

    #[test]
    fn a_measured_distance_reads_as_a_whole_number_or_one_decimal() {
        assert_eq!(label(12.0), "12");
        assert_eq!(label(12.04), "12");
        assert_eq!(label(12.25), "12.3");
    }
}
