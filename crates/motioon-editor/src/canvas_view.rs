//! The canvas view: how far the picture is zoomed and where it sits.
//!
//! Zoom 1 is the picture fitted to the canvas area, as it opens. Zooming keeps the point
//! under the pointer where it is; scrolling moves the picture. The view is the person's
//! (kept in the project's editor state), not part of the document.

use std::time::{Duration, Instant};

use gpui::{Pixels, Point, px};
use serde_json::{Value, json};

use crate::editor::Editor;
use crate::gestures::Gesture;

pub const ZOOM_MIN: f64 = 0.1;
pub const ZOOM_MAX: f64 = 32.0;
/// One step of Zoom In / Zoom Out.
const STEP: f64 = 1.25;
/// This much of the picture stays inside the canvas area however far it is moved (px).
const KEEP: f32 = 48.0;

/// The canvas view: zoom (1 = the picture fitted to the area) and how far the picture is
/// moved from the center (screen pixels); when it last changed, until it is saved; and where
/// the zoom menu opened (from its chip).
pub struct CanvasView {
    pub zoom: f64,
    pub pan: (f32, f32),
    pub changed_at: Option<Instant>,
    pub zoom_menu: Option<Point<Pixels>>,
}

impl CanvasView {
    /// The view saved with the project.
    pub fn restore(saved: Option<&Value>) -> Self {
        let get = |k: &str| saved.and_then(|v| v.get(k)).and_then(Value::as_f64);
        let zoom = get("zoom").unwrap_or(1.0);
        let (zoom, pan) = if !zoom.is_finite() || !(ZOOM_MIN..=ZOOM_MAX).contains(&zoom) {
            (1.0, (0.0, 0.0))
        } else {
            (
                zoom,
                (
                    get("x").unwrap_or(0.0) as f32,
                    get("y").unwrap_or(0.0) as f32,
                ),
            )
        };
        Self {
            zoom,
            pan,
            changed_at: None,
            zoom_menu: None,
        }
    }
}

impl Editor {
    /// Whether the picture is as it opens: fitted and centered.
    pub fn canvas_fitted(&self) -> bool {
        self.canvas_view.zoom == 1.0 && self.canvas_view.pan == (0.0, 0.0)
    }

    /// Screen pixels per pixel of the picture, as a percentage.
    pub fn canvas_percent(&self) -> Option<f64> {
        self.view_scale().map(|(_, s)| s * 100.0)
    }

    fn canvas_center(&self) -> Option<Point<Pixels>> {
        self.canvas_area.get().map(|a| a.center())
    }

    /// Zooms by `factor`, keeping the point of the picture under `at` where it is.
    pub fn zoom_canvas(&mut self, factor: f64, at: Point<Pixels>) {
        let Some(fit) = self.canvas_fit.get() else {
            return;
        };
        let zoom = (self.canvas_view.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        let k = (zoom / self.canvas_view.zoom) as f32;
        let center = fit.center();
        // The picture's center moves away from (or towards) the fixed point as it grows.
        self.canvas_view.pan.0 += f32::from(at.x - center.x) * (1.0 - k);
        self.canvas_view.pan.1 += f32::from(at.y - center.y) * (1.0 - k);
        self.canvas_view.zoom = zoom;
        self.canvas_view_changed(fit.size.width * k, fit.size.height * k);
    }

    /// Moves the picture by this many screen pixels.
    pub fn pan_canvas(&mut self, dx: f32, dy: f32) {
        let Some(fit) = self.canvas_fit.get() else {
            return;
        };
        self.canvas_view.pan.0 += dx;
        self.canvas_view.pan.1 += dy;
        self.canvas_view_changed(fit.size.width, fit.size.height);
    }

    /// The picture cannot be moved out of sight, and the change is saved once it settles.
    fn canvas_view_changed(&mut self, width: Pixels, height: Pixels) {
        if let Some(area) = self.canvas_area.get() {
            let limit = |area: Pixels, picture: Pixels| {
                ((f32::from(area) + f32::from(picture)) / 2.0 - KEEP).max(0.0)
            };
            let (lx, ly) = (
                limit(area.size.width, width),
                limit(area.size.height, height),
            );
            self.canvas_view.pan.0 = self.canvas_view.pan.0.clamp(-lx, lx);
            self.canvas_view.pan.1 = self.canvas_view.pan.1.clamp(-ly, ly);
        }
        self.canvas_view.changed_at = Some(Instant::now());
    }

    pub fn canvas_zoom_in(&mut self) {
        if let Some(center) = self.canvas_center() {
            self.zoom_canvas(STEP, center);
        }
    }

    pub fn canvas_zoom_out(&mut self) {
        if let Some(center) = self.canvas_center() {
            self.zoom_canvas(1.0 / STEP, center);
        }
    }

    /// The whole picture, centered: as it opens.
    pub fn canvas_zoom_fit(&mut self) {
        self.canvas_view.zoom = 1.0;
        self.canvas_view.pan = (0.0, 0.0);
        self.canvas_view.changed_at = Some(Instant::now());
    }

    /// Centers the visible selection at its current animated position.
    pub fn canvas_zoom_selection(&mut self) {
        let Some(bounds) = self.selection_bounds() else {
            return;
        };
        let Some(area) = self.canvas_area.get() else {
            return;
        };
        let Some((_, scale)) = self.view_scale() else {
            return;
        };
        let fitted_scale = scale / self.canvas_view.zoom;
        let available = |size: Pixels| (f64::from(f32::from(size)) - 80.0).max(1.0);
        let target_scale = (available(area.size.width) / bounds.width().max(1.0))
            .min(available(area.size.height) / bounds.height().max(1.0));
        self.canvas_view.zoom = (target_scale / fitted_scale).clamp(ZOOM_MIN, ZOOM_MAX);
        let scale = fitted_scale * self.canvas_view.zoom;
        let center = bounds.center();
        let (width, height) = (self.format().width as f64, self.format().height as f64);
        self.canvas_view.pan = (
            ((width / 2.0 - center.x) * scale) as f32,
            ((height / 2.0 - center.y) * scale) as f32,
        );
        self.canvas_view.changed_at = Some(Instant::now());
    }

    pub fn close_canvas_menu(&mut self) -> bool {
        self.canvas_chrome.menu_hover = None;
        self.canvas_view.zoom_menu.take().is_some()
    }

    pub fn canvas_layers_at(
        &self,
        at: Point<Pixels>,
    ) -> impl Iterator<Item = &motioon_model::Layer> {
        let point = self.screen_to_comp(at);
        let focus = self.focus_set();
        let composition = self.open_comp(&self.project);
        self.geometry.iter().rev().filter_map(move |geometry| {
            if !geometry.active
                || !geometry.has_content
                || !point.is_some_and(|point| geometry.contains(point))
                || focus
                    .as_ref()
                    .is_some_and(|layers| !layers.contains(&geometry.id))
            {
                return None;
            }
            composition?.layer(&geometry.id)
        })
    }

    /// One pixel of the picture on one point of the screen, centered.
    pub fn canvas_zoom_actual(&mut self) {
        let Some((_, scale)) = self.view_scale() else {
            return;
        };
        self.canvas_view.zoom = (self.canvas_view.zoom / scale).clamp(ZOOM_MIN, ZOOM_MAX);
        self.canvas_view.pan = (0.0, 0.0);
        self.canvas_view.changed_at = Some(Instant::now());
    }

    /// A trackpad gesture, where the pointer is: over the canvas it zooms the picture, over
    /// the timeline it zooms the time. `true` if it did something.
    pub fn gesture(&mut self, gesture: Gesture) -> bool {
        let Some(pos) = self.pointer else {
            return false;
        };
        let over = |cell: &std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>>| {
            cell.get().is_some_and(|b| b.contains(&pos))
        };
        if over(&self.canvas_area) {
            match gesture {
                Gesture::Magnify(amount) => self.zoom_canvas((1.0 + amount).max(0.1), pos),
                // Fitted: closer, at the pointer. Anything else: back to the whole picture.
                Gesture::SmartMagnify if self.canvas_fitted() => self.zoom_canvas(2.0, pos),
                Gesture::SmartMagnify => self.canvas_zoom_fit(),
            }
            return true;
        }
        if over(&self.timeline_bounds)
            && let Some(track) = self.track_bounds.get()
        {
            let anchor = (f32::from(pos.x - track.origin.x) / f32::from(track.size.width))
                .clamp(0.0, 1.0) as f64;
            match gesture {
                Gesture::Magnify(amount) => {
                    self.stop_zoom_anim();
                    self.zoom_timeline((1.0 + amount).max(0.1), anchor);
                }
                Gesture::SmartMagnify if self.timeline_view.zoom > 1.0 => self.zoom_to_fit(),
                Gesture::SmartMagnify => self.zoom_timeline_animated(4.0, anchor),
            }
            return true;
        }
        false
    }

    /// Writes the view to the project's editor state once it has not changed for a moment
    /// (a pinch changes it many times a second). `true` while a change is still waiting.
    pub fn track_canvas_view(&mut self) -> bool {
        let Some(at) = self.canvas_view.changed_at else {
            return false;
        };
        if at.elapsed() < Duration::from_millis(250) {
            return true;
        }
        self.canvas_view.changed_at = None;
        crate::editor_state::write(
            &self.project_path,
            "canvas_view",
            json!({ "zoom": self.canvas_view.zoom, "x": self.canvas_view.pan.0, "y": self.canvas_view.pan.1 }),
        );
        false
    }

    pub fn canvas_zoom_label(&self) -> String {
        let fraction = self.canvas_percent().map_or(1.0, |p| p / 100.0);
        crate::presentation::percent(fraction)
    }

    /// Where the chip sits: the canvas area's bottom right corner.
    pub const ZOOM_CHIP_INSET: Pixels = px(10.);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restore(saved: Option<&Value>) -> (f64, (f32, f32)) {
        let view = CanvasView::restore(saved);
        (view.zoom, view.pan)
    }

    #[test]
    fn a_saved_view_is_restored_and_a_broken_one_is_the_fitted_view() {
        let saved = json!({ "zoom": 2.0, "x": 30.0, "y": -12.5 });
        assert_eq!(restore(Some(&saved)), (2.0, (30.0, -12.5)));
        assert_eq!(restore(None), (1.0, (0.0, 0.0)));
        assert_eq!(
            restore(Some(&json!({ "zoom": 0.0, "x": 9.0 }))),
            (1.0, (0.0, 0.0))
        );
        assert_eq!(restore(Some(&json!({ "zoom": "big" }))), (1.0, (0.0, 0.0)));
    }
}
