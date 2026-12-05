//! Timeline navigation and selection: marquee selection on the track area, animated zoom
//! (keeping a point fixed) and following the playhead during playback.
//!
//! Marquee rules: dragging on empty track space draws a rectangle. On release, if it covers
//! keyframe diamonds (property rows, or the summary diamonds of collapsed layer rows, which
//! stand for every property's keyframe at that time), those keyframes and their layers are
//! selected; otherwise the layers whose bars it touches are selected (none: clears the
//! selection). ⇧ adds to the current selection. A press without dragging moves the playhead.

use std::time::Instant;

use gpui::{AppContext as _, Bounds, Context, Entity, Pixels, Point, Subscription, Window, px};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use motioon_model::{LayerId, inspect};

use crate::editor::{Drag, Editor, KeyRef, key_tolerance};

/// Length of the zoom animation.
const ZOOM_SECS: f64 = 0.15;
/// Movement (px) after which a press on the track area becomes a marquee.
const MARQUEE_SLOP: f32 = 3.0;

/// A running zoom animation: the visible range (first second, length) goes from `from` to
/// `to`. Both ends keep the same anchor moment at the same screen point, and since start and
/// length are interpolated with the same factor, the anchor stays fixed throughout.
pub struct ZoomAnim {
    from: (f64, f64),
    to: (f64, f64),
    started: Instant,
}

/// On-screen positions of the layer rows on the timeline.
pub type LayerRows = std::rc::Rc<std::cell::RefCell<Vec<(LayerId, Bounds<Pixels>)>>>;

/// On-screen positions of the property rows (layer, property path) on the timeline;
/// refilled every frame like `LayerRows`.
pub type TrackRows = std::rc::Rc<std::cell::RefCell<Vec<(LayerId, String, Bounds<Pixels>)>>>;

/// How the timeline is viewed: its zoom and first visible second, the running zoom
/// animation, whether it follows the playhead, the zoom slider in the playback bar, and the
/// rows as last drawn.
pub struct TimelineView {
    /// Zoom (1 = the whole composition fits) and the first visible second.
    pub zoom: f64,
    pub start: f64,
    anim: Option<ZoomAnim>,
    /// The timeline was scrolled by hand during playback: stop following the playhead.
    pub follow_paused: bool,
    /// The timeline's length while the composition's end is dragged: held at what it was
    /// when the drag began, so the scale does not change under the pointer.
    pub span_hold: Option<f64>,
    /// The zoom slider in the playback bar (gpui-kit's; see `kit_slider`). It holds the part
    /// of the way along (0–1): the zoom it stands for is logarithmic up to a maximum that
    /// follows the composition's length (`zoom_fraction`).
    pub zoom_slider: Entity<SliderState>,
    _zoom_slider: Subscription,
    /// On-screen positions of the layer rows (for drag reordering) and of the property rows
    /// (for marquee selection), refilled every frame.
    pub layer_rows: LayerRows,
    pub track_rows: TrackRows,
}

impl TimelineView {
    pub fn new(cx: &mut Context<Editor>) -> Self {
        // A step of 0 leaves the slider continuous.
        let zoom_slider = cx.new(|_| SliderState::new().min(0.).max(1.).step(0.));
        let subscription = cx.subscribe(
            &zoom_slider,
            |this: &mut Editor, _, event: &SliderEvent, cx| {
                if let SliderEvent::Change(value) = event {
                    this.zoom_slider_changed(value.end() as f64);
                    cx.notify();
                }
            },
        );
        Self {
            zoom: 1.0,
            start: 0.0,
            anim: None,
            follow_paused: false,
            span_hold: None,
            zoom_slider,
            _zoom_slider: subscription,
            layer_rows: Default::default(),
            track_rows: Default::default(),
        }
    }

    pub fn zooming(&self) -> bool {
        self.anim.is_some()
    }
}

impl Editor {
    /// The zoom slider moved: a press on the track animates there, a drag follows at once.
    /// A change with no press (VoiceOver's increment) animates too.
    fn zoom_slider_changed(&mut self, frac: f64) {
        match self.drag.as_mut() {
            Some(Drag::Zoom { moved }) if *moved => self.zoom_to_fraction(frac),
            Some(Drag::Zoom { moved }) => {
                *moved = true;
                self.animate_view(|this| this.zoom_to_fraction(frac));
            }
            _ => self.animate_view(|this| this.zoom_to_fraction(frac)),
        }
    }

    /// Puts the zoom slider where the timeline is: the zoom buttons, a pinch and the keys
    /// move it as well as a drag does. Only a value that differs is written, since a
    /// written state draws the window again.
    pub(crate) fn sync_zoom_slider(&self, window: &mut Window, cx: &mut Context<Self>) {
        let zoom = self.zoom_fraction() as f32;
        let slider = &self.timeline_view.zoom_slider;
        if (slider.read(cx).value().end() - zoom).abs() > 1e-4 {
            slider.update(cx, |s, cx| s.set_value(zoom, window, cx));
        }
    }

    // -----------------------------------------------------------------------
    // Zoom
    // -----------------------------------------------------------------------

    /// Applies a view change (`change` edits the view's `zoom` / `start`) as a short animation.
    /// Repeated calls while animating build on the target, so quick clicks accumulate.
    /// Instant with Reduce Motion.
    pub fn animate_view(&mut self, change: impl FnOnce(&mut Self)) {
        let from = self.view();
        if let Some(anim) = self.timeline_view.anim.take() {
            self.set_view(anim.to);
        }
        change(self);
        let to = self.view();
        let same = (to.0 - from.0).abs() < 1e-9 && (to.1 - from.1).abs() < 1e-9;
        if crate::theme::reduce_motion() || same {
            return;
        }
        self.set_view(from);
        self.timeline_view.anim = Some(ZoomAnim {
            from,
            to,
            started: Instant::now(),
        });
    }

    /// Zooms by `factor` with an animation; the moment at `anchor` (0–1 of the track width)
    /// stays in place.
    pub fn zoom_timeline_animated(&mut self, factor: f64, anchor: f64) {
        self.animate_view(|this| this.zoom_timeline(factor, anchor));
    }

    /// Zoom to Fit: the whole composition is visible (animated).
    pub fn zoom_to_fit(&mut self) {
        self.animate_view(Self::fit_timeline);
    }

    /// Stops a running zoom animation where it is (direct manipulation takes over).
    pub fn stop_zoom_anim(&mut self) {
        self.timeline_view.anim = None;
    }

    /// Advances the zoom animation; called before drawing the timeline.
    pub fn tick_zoom_anim(&mut self) {
        let Some(anim) = &self.timeline_view.anim else {
            return;
        };
        let k = (anim.started.elapsed().as_secs_f64() / ZOOM_SECS).min(1.0);
        let (from, to) = (anim.from, anim.to);
        if k >= 1.0 || crate::theme::reduce_motion() {
            self.timeline_view.anim = None;
            self.set_view(to);
            return;
        }
        // Ease out (cubic).
        let e = 1.0 - (1.0 - k).powi(3);
        let lerp = |a: f64, b: f64| a + (b - a) * e;
        self.set_view((lerp(from.0, to.0), lerp(from.1, to.1)));
    }

    /// Sets the visible range (first second, length).
    fn set_view(&mut self, (start, len): (f64, f64)) {
        self.timeline_view.zoom = (self.tl_span() / len.max(1e-9)).max(1.0);
        self.timeline_view.start = start;
    }

    // -----------------------------------------------------------------------
    // Follow playhead
    // -----------------------------------------------------------------------

    /// During playback, turns the page when the playhead leaves the visible range (the new
    /// page starts at the playhead, like Premiere's page scroll). Paused once the user scrolls
    /// the timeline by hand, until playback stops and starts again.
    pub fn follow_playhead(&mut self) {
        if !self.playing {
            self.timeline_view.follow_paused = false;
            return;
        }
        if self.timeline_view.follow_paused
            || self.timeline_view.anim.is_some()
            || self.timeline_view.zoom <= 1.0
        {
            return;
        }
        let (v0, len) = self.view();
        if self.t < v0 || self.t > v0 + len {
            self.timeline_view.start = self.t;
        }
    }

    // -----------------------------------------------------------------------
    // Marquee selection
    // -----------------------------------------------------------------------

    /// Press on empty track space: starts a marquee (`add`: ⇧ adds to the selection).
    pub fn start_marquee(&mut self, pos: Point<Pixels>, add: bool) {
        self.canvas_keys = false;
        self.drag = Some(Drag::Marquee {
            origin: pos,
            current: pos,
            add,
            moved: false,
        });
    }

    /// Marquee rectangle in window coordinates, clipped to the rows' track area; `None`
    /// while not dragging a marquee (or before it moved).
    pub fn marquee_rect(&self) -> Option<Bounds<Pixels>> {
        let Some(Drag::Marquee {
            origin,
            current,
            moved: true,
            ..
        }) = &self.drag
        else {
            return None;
        };
        let track = self.track_bounds.get()?;
        let root = self.timeline_bounds.get()?;
        let (min_x, max_x) = (track.left(), track.right());
        let (min_y, max_y) = (track.bottom(), root.bottom());
        let x0 = origin.x.min(current.x).clamp(min_x, max_x);
        let x1 = origin.x.max(current.x).clamp(min_x, max_x);
        let y0 = origin.y.min(current.y).clamp(min_y, max_y);
        let y1 = origin.y.max(current.y).clamp(min_y, max_y);
        Some(Bounds::from_corners(
            gpui::point(x0, y0),
            gpui::point(x1, y1),
        ))
    }

    pub(crate) fn marquee_move(&mut self, pos: Point<Pixels>) {
        if let Some(Drag::Marquee {
            origin,
            current,
            moved,
            ..
        }) = self.drag.as_mut()
        {
            *current = pos;
            if !*moved
                && (f32::from(pos.x - origin.x).abs() > MARQUEE_SLOP
                    || f32::from(pos.y - origin.y).abs() > MARQUEE_SLOP)
            {
                *moved = true;
            }
        }
    }

    /// Release: selects what the rectangle covers, or (a click) moves the playhead.
    pub(crate) fn marquee_end(&mut self, origin: Point<Pixels>, add: bool, moved: bool) {
        let rect = self.marquee_rect();
        self.drag = None;
        if !moved {
            if !add {
                self.selected_keys.clear();
            }
            self.start_scrub(origin);
            self.drag = None;
            return;
        }
        let Some(rect) = rect else {
            return;
        };
        let (keys, layers) = self.marquee_hits(rect);
        self.segment = None;
        if !keys.is_empty() {
            let mut key_layers: Vec<LayerId> = Vec::new();
            for k in &keys {
                if !key_layers.contains(&k.layer) {
                    key_layers.push(k.layer.clone());
                }
            }
            if add {
                for k in keys {
                    if !self.selected_keys.contains(&k) {
                        self.selected_keys.push(k);
                    }
                }
            } else {
                self.selected_keys = keys;
            }
            self.select_layers(self.in_timeline_order(key_layers), add);
        } else {
            if !add {
                self.selected_keys.clear();
            }
            self.select_layers(self.in_timeline_order(layers), add);
        }
    }

    /// Keyframes and layer bars inside the rectangle (window coordinates).
    fn marquee_hits(&self, rect: Bounds<Pixels>) -> (Vec<KeyRef>, Vec<LayerId>) {
        let (Some(track), Some(comp)) = (self.track_bounds.get(), self.open_comp(&self.project))
        else {
            return (Vec::new(), Vec::new());
        };
        let (v0, vlen) = self.display_view();
        let w = f32::from(track.size.width) as f64;
        let x_of = |secs: f64| track.origin.x + px(((secs - v0) / vlen * w) as f32);
        let x_in = |secs: f64| {
            let x = x_of(secs);
            x >= rect.left() && x <= rect.right()
        };
        let y_in = |b: &Bounds<Pixels>| {
            let y = b.center().y;
            y >= rect.top() && y <= rect.bottom()
        };
        let tol = key_tolerance().0;
        let mut keys: Vec<KeyRef> = Vec::new();
        let mut push = |k: KeyRef| {
            if !keys.contains(&k) {
                keys.push(k);
            }
        };
        // Property rows: each diamond is one keyframe.
        for (id, path, b) in self.timeline_view.track_rows.borrow().iter() {
            let Some(layer) = comp.layer(id) else {
                continue;
            };
            if !y_in(b) {
                continue;
            }
            let props = inspect::animated_properties(layer);
            let Some((_, times)) = props.iter().find(|(p, _)| p == path) else {
                continue;
            };
            for t in times {
                if x_in((layer.start + *t).as_secs_f64()) {
                    push(KeyRef {
                        layer: id.clone(),
                        path: path.clone(),
                        t: *t,
                    });
                }
            }
        }
        // Layer rows: summary diamonds (collapsed rows only) and bars.
        let mut layers = Vec::new();
        for (id, b) in self.timeline_view.layer_rows.borrow().iter() {
            let Some(layer) = comp.layer(id) else {
                continue;
            };
            if !self.expanded.contains(id) && y_in(b) {
                let summary = inspect::keyframe_times(layer);
                let props = inspect::animated_properties(layer);
                for st in summary
                    .iter()
                    .filter(|st| x_in((layer.start + **st).as_secs_f64()))
                {
                    for (path, times) in &props {
                        for t in times.iter().filter(|t| (t.0 - st.0).abs() <= tol) {
                            push(KeyRef {
                                layer: id.clone(),
                                path: path.clone(),
                                t: *t,
                            });
                        }
                    }
                }
            }
            let (start, end) = layer.visible_span(comp.duration);
            let (start, end) = (start.as_secs_f64(), end.as_secs_f64());
            let (bx0, bx1) = (x_of(start), x_of(end));
            let (by0, by1) = (b.top() + px(5.), b.bottom() - px(5.));
            if bx1 >= rect.left()
                && bx0 <= rect.right()
                && by1 >= rect.top()
                && by0 <= rect.bottom()
            {
                layers.push(id.clone());
            }
        }
        (keys, layers)
    }

    /// Orders layers as the timeline shows them (topmost first).
    fn in_timeline_order(&self, mut ids: Vec<LayerId>) -> Vec<LayerId> {
        if let Some(comp) = self.open_comp(&self.project) {
            let pos = |id: &LayerId| comp.layers.iter().position(|l| l.id == *id);
            ids.sort_by_key(|id| std::cmp::Reverse(pos(id)));
        }
        ids
    }
}
