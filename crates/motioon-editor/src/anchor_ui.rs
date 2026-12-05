//! Anchor (transform origin) is edited only from the inspector: X / Y fields and a 3×3 quick picker.
//! When the anchor changes, the position is compensated at the same time so the layer does not
//! move on screen (a single undo step). The anchor is not dragged on the canvas.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use motioon_model::{LayerId, inspect};

use crate::editor::{Edit, Editor};
use crate::theme;

impl Editor {
    /// The anchor's value at the playhead.
    pub fn anchor_now(&self, id: &LayerId) -> Option<(f64, f64)> {
        let (comp, i) = self.project.find_layer(id)?;
        let local = self.layer_local(id)?;
        let v = inspect::sample_layer_property(&comp.layers[i], "transform.anchor", local).ok()?;
        let a = v.as_array()?;
        Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
    }

    /// Moves the anchor to `to`; the position is compensated so the layer stays put on screen
    /// (`layer_ops::anchor_values`, as an agent's set_anchor). If the anchor is animated, the
    /// keyframe at the playhead changes (or is added).
    pub fn set_anchor(&mut self, id: &LayerId, to: (f64, f64)) {
        let Some((comp, i)) = self.project.find_layer(id) else {
            return;
        };
        let Some(local) = self.layer_local(id) else {
            return;
        };
        let size = self
            .geometry
            .iter()
            .find(|g| &g.id == id)
            .map(|g| (g.size.x, g.size.y))
            .unwrap_or((0.0, 0.0));
        match motioon_model::layer_ops::anchor_values(&comp.layers[i], local, to, size) {
            Ok((values, _)) if values.is_empty() => {}
            Ok((values, followed)) => {
                if !followed {
                    self.notify_status(
                        "Position is bound to a variable: anchor changed, the layer may have moved.",
                    );
                }
                let mut edits: Vec<Edit> = values
                    .into_iter()
                    .map(|(path, value)| Edit::set(id, path, value))
                    .collect();
                // Changed for every format: one that places the layer on its own keeps it put
                // too, by its own size there (as an agent's set_anchor does).
                if self.is_primary_format() {
                    edits.extend(self.anchor_in_own_formats(id, local, to));
                }
                self.run("Anchor", edits);
            }
            Err(e) => self.notify_warning(format!("Anchor can't change: {e}.")),
        }
    }

    /// The position of each other format that places `id` on its own, moved for the anchor
    /// going to `to` at layer-local `local`.
    fn anchor_in_own_formats(
        &mut self,
        id: &LayerId,
        local: motioon_model::Time,
        to: (f64, f64),
    ) -> Vec<Edit> {
        let mut edits = Vec::new();
        let formats: Vec<motioon_model::Format> =
            self.base.formats.iter().skip(1).cloned().collect();
        for f in formats {
            if !f
                .overrides
                .iter()
                .any(|o| &o.layer == id && o.path == "transform.position")
            {
                continue;
            }
            let (resolved, _) = self.base.for_format(&f.id, &self.inherited);
            let Some((comp, i)) = resolved.find_layer(id) else {
                continue;
            };
            let at = comp.layers[i].start + local;
            let size = self
                .compositor
                .layer_geometry(&resolved, comp, &f, at)
                .ok()
                .and_then(|g| g.into_iter().find(|g| &g.id == id))
                .map(|g| (g.size.x, g.size.y))
                .unwrap_or((0.0, 0.0));
            if let Ok((values, true)) =
                motioon_model::layer_ops::anchor_values(&comp.layers[i], local, to, size)
                && let Some((_, position)) =
                    values.into_iter().find(|(p, _)| p == "transform.position")
            {
                edits.push(Edit::Command(motioon_model::Command::SetOverride {
                    format: f.id.clone(),
                    layer: id.clone(),
                    path: "transform.position".into(),
                    value: position,
                }));
            }
        }
        edits
    }

    /// 3×3 quick picker: corners, edge midpoints and center.
    pub fn anchor_grid(&self, id: &LayerId, cx: &mut Context<Self>) -> AnyElement {
        let now = self.anchor_now(id);
        let cell = |x: f64, y: f64| {
            let selected =
                now.is_some_and(|(ax, ay)| (ax - x).abs() < 1e-3 && (ay - y).abs() < 1e-3);
            let id = id.clone();
            div()
                .id(SharedString::from(format!("anchor-{x}-{y}")))
                .relative()
                .child(crate::debug_control::target(format!("anchor-{x}-{y}")))
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .tooltip(theme::tooltip(format!(
                    "Anchor: {}, {}",
                    crate::presentation::percent(x),
                    crate::presentation::percent(y)
                )))
                .child(
                    div()
                        .size(px(if selected { 8. } else { 6. }))
                        .rounded_full()
                        .when(selected, |d| d.bg(theme::accent()))
                        .when(!selected, |d| {
                            d.bg(theme::faint()).hover(|s| s.bg(theme::fg2()))
                        }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_anchor(&id, (x, y));
                    cx.notify();
                }))
        };
        let rows =
            [0.0, 0.5, 1.0].map(|y| div().flex().children([0.0, 0.5, 1.0].map(|x| cell(x, y))));
        // The box is as tall as the two fields next to it (2 × 32 + 6).
        div()
            .size(px(70.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .child(
                div()
                    .p(px(3.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .into_any_element()
    }
}
