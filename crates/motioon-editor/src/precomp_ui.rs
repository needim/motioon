//! Entering precomps: the editor shows and edits a single composition at a time
//! (canvas, timeline, inspector, markers, audio). A double click on a precomp layer (its
//! row in the timeline, or the layer on the canvas) enters it. Entered precomps are kept
//! as a path; you exit via the path bar above the canvas or with Esc.
//!
//! Time inside a precomp counts from the layer's start: on entering, the playhead is
//! converted to `t - start`, and back again on exit.

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};
use motioon_model::naming::{SlugStyle, slug, unique_id};
use motioon_model::{CompId, Composition, Layer, LayerId, LayerKind, LockExt, Project};

use crate::editor::Editor;
use crate::theme;

/// An entered precomp.
#[derive(Clone, Debug)]
pub struct OpenComp {
    pub comp: CompId,
    /// The entered precomp layer (in the parent composition).
    pub layer: LayerId,
    /// The layer's start in the parent composition (s): time inside = time outside − this.
    pub offset: f64,
}

/// The precomps that were open when the project was last closed (`comp_path` in the
/// project's editor state: the precomp layers entered, outermost first), as far as each
/// is still a precomp layer of the composition before it.
pub fn restore_path(project: &Project, saved: Option<&serde_json::Value>) -> Vec<OpenComp> {
    let mut path = Vec::new();
    let mut parent = project.main.clone();
    let layers = saved.and_then(|v| v.as_array()).into_iter().flatten();
    for id in layers.filter_map(|v| v.as_str()) {
        let layer = LayerId::from(id);
        let Some(l) = project.composition(&parent).and_then(|c| c.layer(&layer)) else {
            break;
        };
        let LayerKind::Precomp(p) = &l.kind else {
            break;
        };
        if project.composition(&p.comp).is_none() {
            break;
        }
        parent = p.comp.clone();
        path.push(OpenComp {
            comp: p.comp.clone(),
            layer,
            offset: l.start.as_secs_f64(),
        });
    }
    path
}

impl Editor {
    /// Writes the open precomps to the project's editor state if they changed (the same
    /// composition is open when the project is opened again).
    pub fn track_comp_path(&mut self) {
        if self
            .comp_path
            .iter()
            .map(|o| &o.layer)
            .eq(self.written.comp_path.iter())
        {
            return;
        }
        self.written.comp_path = self.comp_path.iter().map(|o| o.layer.clone()).collect();
        let value: Vec<&str> = self
            .written
            .comp_path
            .iter()
            .map(|id| id.0.as_str())
            .collect();
        crate::editor_state::write(&self.project_path, "comp_path", serde_json::json!(value));
    }

    /// ID of the open composition.
    pub fn comp_id(&self) -> CompId {
        self.comp_path
            .last()
            .map(|o| o.comp.clone())
            .unwrap_or_else(|| self.base.main.clone())
    }

    /// The open composition (from `self.project` or `self.base`).
    pub fn open_comp<'a>(&self, project: &'a Project) -> Option<&'a Composition> {
        match self.comp_path.last() {
            Some(o) => project
                .composition(&o.comp)
                .or_else(|| project.main_composition()),
            None => project.main_composition(),
        }
    }

    /// Enters a precomp layer in the open composition.
    pub fn enter_precomp(&mut self, layer: &LayerId) {
        let Some(comp) = self.open_comp(&self.base) else {
            return;
        };
        let Some(l) = comp.layer(layer) else {
            return;
        };
        let LayerKind::Precomp(p) = &l.kind else {
            return;
        };
        let Some(inner) = self.base.composition(&p.comp) else {
            self.notify_error(format!("No composition '{}'", p.comp));
            return;
        };
        let offset = l.start.as_secs_f64();
        let inner_dur = inner.duration.as_secs_f64();
        self.comp_path.push(OpenComp {
            comp: p.comp.clone(),
            layer: layer.clone(),
            offset,
        });
        self.after_comp_change();
        self.t = (self.t - offset).clamp(0.0, inner_dur);
    }

    /// Shows a layer wherever it is: opens the precomps that lead to its composition (from the
    /// main composition) and selects it. Returns false if the layer no longer exists.
    pub fn reveal_layer(&mut self, id: &LayerId) -> bool {
        let Some((comp, _)) = self.base.find_layer(id) else {
            return false;
        };
        let target = comp.id.clone();
        if self.comp_id() != target {
            // Breadth-first from the main composition through precomp layers.
            let mut queue: std::collections::VecDeque<(motioon_model::CompId, Vec<LayerId>)> =
                std::collections::VecDeque::from([(self.base.main.clone(), Vec::new())]);
            let mut seen = vec![self.base.main.clone()];
            let mut route = None;
            while let Some((c, path)) = queue.pop_front() {
                if c == target {
                    route = Some(path);
                    break;
                }
                let Some(comp) = self.base.composition(&c) else {
                    continue;
                };
                for l in &comp.layers {
                    if let LayerKind::Precomp(p) = &l.kind
                        && !seen.contains(&p.comp)
                    {
                        seen.push(p.comp.clone());
                        let mut next = path.clone();
                        next.push(l.id.clone());
                        queue.push_back((p.comp.clone(), next));
                    }
                }
            }
            let Some(route) = route else {
                return false;
            };
            self.exit_precomp(0);
            for layer in &route {
                self.enter_precomp(layer);
            }
        }
        self.select_only(id.clone());
        true
    }

    /// Exits so that the first `depth` precomps stay open (0 = main composition).
    /// The outermost precomp layer exited is selected.
    pub fn exit_precomp(&mut self, depth: usize) {
        if depth >= self.comp_path.len() {
            return;
        }
        let closed: Vec<OpenComp> = self.comp_path.drain(depth..).collect();
        let offset: f64 = closed.iter().map(|o| o.offset).sum();
        self.after_comp_change();
        self.t = (self.t + offset).clamp(0.0, self.duration());
        if let Some(first) = closed.first() {
            self.select_only(first.layer.clone());
        }
    }

    fn after_comp_change(&mut self) {
        self.playing = false;
        self.focus_layer = None;
        self.selection = None;
        self.multi.clear();
        self.selected_keys.clear();
        self.segment = None;
        self.editing = None;
        self.drag = None;
    }

    /// When the document changes (undo, delete), exits precomps that no longer exist.
    pub fn validate_comp_path(&mut self) {
        let mut parent = self.base.main.clone();
        let mut keep = 0;
        for o in &self.comp_path {
            let ok = self.base.composition(&parent).is_some_and(|c| {
                c.layer(&o.layer)
                    .is_some_and(|l| matches!(&l.kind, LayerKind::Precomp(p) if p.comp == o.comp))
            }) && self.base.composition(&o.comp).is_some();
            if !ok {
                break;
            }
            parent = o.comp.clone();
            keep += 1;
        }
        if keep < self.comp_path.len() {
            let offset: f64 = self.comp_path[keep..].iter().map(|o| o.offset).sum();
            self.comp_path.truncate(keep);
            self.t += offset;
        }
    }

    fn comp_label(&self, id: &CompId) -> String {
        self.base
            .composition(id)
            .map(|c| {
                if c.name.is_empty() {
                    c.id.to_string()
                } else {
                    c.name.clone()
                }
            })
            .unwrap_or_else(|| id.to_string())
    }

    /// Path bar above the canvas (only while inside a precomp).
    pub fn comp_breadcrumb(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.comp_path.is_empty() {
            return None;
        }
        let mut items: Vec<AnyElement> = Vec::new();
        let ids: Vec<CompId> = std::iter::once(self.base.main.clone())
            .chain(self.comp_path.iter().map(|o| o.comp.clone()))
            .collect();
        let last = ids.len() - 1;
        for (depth, id) in ids.iter().enumerate() {
            if depth > 0 {
                items.push(
                    theme::icon("chevron-right", 12.)
                        .text_color(theme::faint())
                        .into_any_element(),
                );
            }
            let label = self.comp_label(id);
            let current = depth == last;
            items.push(
                div()
                    .id(SharedString::from(format!("comp-crumb-{depth}")))
                    .px(px(8.))
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded(px(6.))
                    .text_size(px(theme::TEXT_XS))
                    .font_weight(FontWeight::MEDIUM)
                    .when(depth == 0, |d| {
                        d.child(theme::icon("film", 12.).text_color(theme::muted()))
                    })
                    .when(depth > 0, |d| {
                        d.child(theme::icon("layers", 12.).text_color(theme::muted()))
                    })
                    .child(label)
                    .when(current, |d| d.text_color(theme::fg()))
                    .when(!current, |d| {
                        d.text_color(theme::muted())
                            .hover(|s| s.bg(theme::hover()).text_color(theme::fg()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.exit_precomp(depth);
                                cx.notify();
                            }))
                    })
                    .into_any_element(),
            );
        }
        Some(
            div()
                .id("comp-breadcrumb")
                .flex()
                .items_center()
                .gap(px(2.))
                .p(px(3.))
                .rounded(px(theme::RADIUS))
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .shadow_md()
                // Should not be handled as a click on the canvas (deselect).
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(items)
                .child(
                    div()
                        .id("comp-exit")
                        .ml(px(4.))
                        .px(px(8.))
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(6.))
                        .bg(theme::card())
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::fg2())
                        .hover(|s| s.bg(theme::hover()).text_color(theme::fg()))
                        .child("Exit")
                        .child(theme::kbd(crate::commands::key_text(
                            &crate::commands::Deselect,
                            cx,
                        )))
                        .tooltip(theme::tooltip("Back to parent composition"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let depth = this.comp_path.len().saturating_sub(1);
                            this.exit_precomp(depth);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// Saves the open composition, or with `at_scene` the storyboard scene the playhead is in,
    /// as a component of the workspace, for every project of it.
    pub(crate) fn save_visible_component(&mut self, at_scene: bool) {
        let Some((runtime, tools)) = self.tools() else {
            self.notify_error("Components need the built-in server, which is not running");
            return;
        };
        let Some(comp) = self.open_comp(&self.base) else {
            return;
        };
        let scene = at_scene
            .then(|| {
                comp.scenes
                    .iter()
                    .rev()
                    .find(|scene| scene.start <= self.time())
                    .map(|scene| scene.name.clone())
            })
            .flatten();
        if at_scene && scene.is_none() {
            self.notify_error("Place the playhead in a named storyboard scene");
            return;
        }
        let label = scene.as_deref().unwrap_or(if comp.name.is_empty() {
            &comp.id.0
        } else {
            &comp.name
        });
        // Component ids are ASCII: Turkish and accented letters are folded.
        let mut id = slug(label, SlugStyle::Id, "component");
        if let Some(workspace) = self.session.locked().workspace() {
            let components = &workspace.workspace().components;
            id = unique_id(&id, |id| components.iter().any(|c| c.id == id));
        }
        // What the agent reads of it: the scene's first line in the storyboard (what it is
        // for), or where it came from, so a component saved by hand is never undescribed.
        let project = if self.base.name.is_empty() {
            "this project".to_string()
        } else {
            self.base.name.clone()
        };
        let written = scene.as_ref().and_then(|name| {
            motioon_model::storyboard::scenes(&self.base.storyboard)
                .into_iter()
                .find(|s| &s.name == name)
                .and_then(|s| {
                    s.body
                        .lines()
                        .map(str::trim)
                        .find(|l| !l.is_empty())
                        .map(|l| l.trim_start_matches("Purpose:").trim().to_string())
                })
                .filter(|l| !l.is_empty())
        });
        let about = written.unwrap_or_else(|| match &scene {
            Some(name) => {
                format!("The \u{201c}{name}\u{201d} scene of {project}, saved from the editor.")
            }
            None => format!("{label} of {project}, saved from the editor."),
        });
        match runtime.block_on(tools.save_workspace_component(
            comp.id.0.clone(),
            id.clone(),
            scene,
            about,
        )) {
            Ok(_) => self.notify_done(format!(
                "Saved component {id}: in Components, for every project of the workspace"
            )),
            Err(e) => self.notify_error(e),
        }
    }

    /// Inspector rows of a precomp layer: the composition it contains and "Enter".
    pub fn precomp_inspector_rows(
        &self,
        layer: &Layer,
        comp: &CompId,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (name, note) = match self.base.composition(comp) {
            Some(c) => (
                self.comp_label(comp),
                format!(
                    "{} · {}",
                    crate::theme::count(c.layers.len(), "layer"),
                    c.duration
                ),
            ),
            None => (format!("No composition '{comp}'"), String::new()),
        };
        let id = layer.id.clone();
        let enter = theme::icon_button(
            "precomp-enter",
            "arrow-right-to-line",
            "Enter composition (or double-click it in the timeline)",
            true,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.enter_precomp(&id);
            cx.notify();
        }))
        .into_any_element();
        let mut rows = vec![theme::info_row("layers", name, note, Some(enter))];
        // A composition that shows a workspace component live: its layers follow the
        // component, so they are changed there, or here once it is detached.
        if let Some(component) = self
            .base
            .composition(comp)
            .and_then(|c| c.component.clone())
        {
            let target = comp.clone();
            let detach = theme::icon_button(
                "precomp-detach",
                "link-2",
                "Detach: make it this project's own",
                true,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let command = motioon_model::Command::LinkComponent {
                    comp: target.clone(),
                    component: None,
                };
                this.run("Detach component", [command]);
                cx.notify();
            }))
            .into_any_element();
            rows.push(theme::info_row(
                "shapes",
                format!("Workspace component · {component}"),
                "Live: it follows the component. Detach to change it here.",
                Some(detach),
            ));
        }
        let sources = {
            let session = self.session.locked();
            session
                .workspace()
                .and_then(|ws| {
                    let c = self.base.composition(comp)?;
                    let source = ws.workspace().components.iter().find(|entry| {
                        c.component.as_deref() == Some(entry.id.as_str()) && entry.packaged
                    })?;
                    // A packaged component that does not read has no assets to offer here;
                    // linking it reports why (`apply_components`).
                    motioon_model::workspace::read_component(source).ok()
                })
                .map(|doc| doc.assets)
                .unwrap_or_default()
        };
        for source in sources
            .iter()
            .filter(|asset| asset.kind != motioon_model::AssetKind::Font)
        {
            let candidates = self.base.assets.iter().filter(|asset| {
                asset.kind == source.kind
                    && !motioon_model::component_package::is_inner_asset(&asset.id)
            });
            for asset in candidates.take(12) {
                let (comp, source, asset_id) =
                    (comp.0.clone(), source.id.0.clone(), asset.id.0.clone());
                let label = format!("Use {} for {}", asset.name, source);
                rows.push(
                    div()
                        .id(SharedString::from(format!(
                            "component-media-{source}-{asset_id}"
                        )))
                        .text_size(px(11.))
                        .px(px(5.))
                        .py(px(3.))
                        .hover(|d| d.bg(theme::hover()))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let Some((runtime, tools)) = this.tools() else {
                                this.notify_error(
                                    "Components need the built-in server, which is not running",
                                );
                                return;
                            };
                            match runtime.block_on(tools.replace_component_media(
                                comp.clone(),
                                source.clone(),
                                Some(asset_id.clone()),
                            )) {
                                Ok(_) => this.sync_from_session(),
                                Err(e) => this.notify_error(e),
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }
        rows
    }
}
