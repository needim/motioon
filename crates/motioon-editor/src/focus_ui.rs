//! Canvas document. Focus mode: the selected layer (and its children) stay in color; other layers
//! are drawn gray and dark on the canvas and cannot be clicked. The document does not change: a
//! temporary color adjustment effect is added only to a copy of the document for the canvas.

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};
use motioon_model::{
    CompId, Effect, EffectKind, Layer, LayerId, LayerKind, PrecompLayer, Project, Time, Vec2,
};

/// ID prefix of the background layers and compositions added to the canvas.
pub const BACKDROP: &str = "__backdrop";

use crate::editor::Editor;
use crate::theme;

/// Cached focus view: for which document revision, format, composition and layer.
pub struct FocusView {
    key: (u64, String, String, Option<LayerId>),
    pub project: Arc<Project>,
}

impl Editor {
    /// The focused layer and all its children (via parent links).
    pub fn focus_set(&self) -> Option<HashSet<LayerId>> {
        let focus = self.focus_layer.as_ref()?;
        let comp = self.open_comp(&self.project)?;
        let mut keep: HashSet<LayerId> = HashSet::from([focus.clone()]);
        loop {
            let before = keep.len();
            for l in &comp.layers {
                if l.parent.as_ref().is_some_and(|p| keep.contains(p)) {
                    keep.insert(l.id.clone());
                }
            }
            if keep.len() == before {
                break;
            }
        }
        Some(keep)
    }

    /// The document to draw on the canvas, if it differs from `self.project`: in focus mode other
    /// layers are gray; inside a precomp, the layers below the precomp in the parent compositions
    /// (background) are drawn at the very bottom with their context. The document does not change; the result is cached.
    pub fn preview_project(&mut self) -> Option<Arc<Project>> {
        if self.focus_layer.is_none() && self.comp_path.is_empty() {
            return None;
        }
        // If a layer outside the focus is selected (from the timeline), the focus moves to it.
        if let Some(keep) = self.focus_set()
            && let Some(sel) = self.selection.clone()
            && !keep.contains(&sel)
            && self
                .open_comp(&self.project)
                .is_some_and(|c| c.layer(&sel).is_some())
        {
            self.focus_layer = Some(sel);
        }
        let key = (
            self.revision,
            self.format_id.0.clone(),
            self.comp_path
                .iter()
                .map(|o| format!("{}@{}", o.layer, o.offset))
                .collect::<Vec<_>>()
                .join("/"),
            self.focus_layer.clone(),
        );
        if let Some(v) = &self.focus_view
            && v.key == key
        {
            return Some(v.project.clone());
        }
        let mut project = self.project.clone();
        let comp_id = self.comp_id();
        if let Some(backdrop) = self.backdrop_layer(&mut project)
            && let Some(comp) = project.compositions.iter_mut().find(|c| c.id == comp_id)
        {
            comp.layers.insert(0, backdrop);
        }
        if let Some(keep) = self.focus_set()
            && let Some(comp) = project.compositions.iter_mut().find(|c| c.id == comp_id)
        {
            for l in comp.layers.iter_mut().filter(|l| !keep.contains(&l.id)) {
                if matches!(l.kind, LayerKind::Audio(_) | LayerKind::Null) {
                    continue;
                }
                l.effects.push(Effect::new(EffectKind::ColorGrade {
                    exposure: (-1.3).into(),
                    contrast: (-0.35).into(),
                    saturation: (-1.0).into(),
                    hue: 0.0.into(),
                    temperature: 0.0.into(),
                }));
            }
        }
        let project = Arc::new(project);
        self.focus_view = Some(FocusView {
            key,
            project: project.clone(),
        });
        Some(project)
    }

    /// Background layer placed at the bottom of the open composition while inside a precomp: for
    /// each parent level, a copy of the composition with the entered precomp layer and those above
    /// it hidden (chained), timed to match the parent composition's time.
    fn backdrop_layer(&self, project: &mut Project) -> Option<Layer> {
        let mut below: Option<Layer> = None;
        let mut parent = self.base.main.clone();
        for (depth, o) in self.comp_path.iter().enumerate() {
            let mut comp = project.composition(&parent)?.clone();
            let idx = comp.layers.iter().position(|l| l.id == o.layer)?;
            for l in &mut comp.layers[idx..] {
                l.hidden = true;
            }
            if let Some(b) = below.take() {
                comp.layers.insert(0, b);
            }
            let id = CompId::from(format!("{BACKDROP}-{depth}").as_str());
            comp.id = id.clone();
            project.compositions.push(comp);
            let mut layer = Layer::new(
                "Background (parent composition)",
                LayerKind::Precomp(PrecompLayer::of(id)),
            );
            layer.id = LayerId::from(format!("{BACKDROP}-{depth}").as_str());
            // The content box is the canvas itself: top left corner at (0,0).
            layer.transform.anchor = Vec2::new(0.0, 0.0).into();
            layer.transform.position = Vec2::new(0.0, 0.0).into();
            // Time inside = t − start = the parent composition's time.
            layer.start = Time::from_secs_f64(-o.offset);
            below = Some(layer);
            parent = o.comp.clone();
        }
        below
    }

    /// F: focus on the selected layer / exit focus.
    pub fn toggle_focus(&mut self) {
        if self.focus_layer.take().is_some() {
            self.notify_switch("focus", "Focus off");
            return;
        }
        let Some(sel) = self.selection.clone() else {
            self.notify_warning("Select a layer to focus first");
            return;
        };
        if !self.multi.is_empty() {
            self.notify_warning("Focus shows one layer: select only that one");
            return;
        }
        let name = self
            .project
            .find_layer(&sel)
            .map(|(c, i)| c.layers[i].name.clone())
            .unwrap_or_default();
        self.focus_layer = Some(sel);
        self.notify_switch("focus", format!("Focus: {name} (F or Esc to exit)"));
    }

    /// Focus label above the canvas.
    pub fn focus_badge(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focus = self.focus_layer.as_ref()?;
        let name = self
            .project
            .find_layer(focus)
            .map(|(c, i)| {
                let l = &c.layers[i];
                if l.name.is_empty() {
                    l.id.to_string()
                } else {
                    l.name.clone()
                }
            })
            .unwrap_or_else(|| focus.to_string());
        Some(
            div()
                .id("focus-badge")
                .relative()
                .child(crate::debug_control::target("focus-badge"))
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(30.))
                .pl(px(10.))
                .pr(px(4.))
                .rounded_full()
                .bg(theme::surface())
                .border_1()
                .border_color(theme::accent())
                .shadow_md()
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(theme::icon("focus", 13.).text_color(theme::accent()))
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::muted())
                        .child("Focus"),
                )
                .child(
                    div()
                        .max_w(px(180.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::fg())
                        .child(name),
                )
                .child(
                    div()
                        .id("focus-exit")
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .hover(|s| s.bg(theme::hover()))
                        .child(theme::icon("x", 12.).text_color(theme::muted()))
                        .tooltip(theme::tooltip("Exit focus (F)"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.focus_layer = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}
