//! What the editor's keys do (their bindings are in `commands.rs`): tools, nudging on the
//! canvas with the arrow keys, Enter to edit the selection, Tab to move between layers, Esc
//! and ⌫.
//!
//! Arrow keys depend on context: if the canvas was clicked last (`canvas_keys`) they nudge
//! the selected layers by 1 px (⇧ 10 px) — the selected point when editing a path —,
//! otherwise they step the playhead frame by frame (⇧ 10 frames).

use gpui::{Context, Window};
use motioon_model::{LayerKind, Shape, inspect};
use serde_json::json;
use vello::kurbo::{Affine, Point};

use crate::editor::{Edit, Editor, InlineTarget};
use crate::elements_ui::Tool;

impl Editor {
    /// Tool shortcut: the pen starts drawing, the others add the element.
    pub fn tool(&mut self, tool: Tool) {
        self.canvas_keys = true;
        match tool {
            Tool::Add(el) => self.add_element(el),
            Tool::Pen => self.start_pen(),
        }
    }

    /// ⌫: the selected point of a path or a width line, else the selection.
    pub fn delete_key(&mut self) {
        if !self.path_delete_point() && !self.width_delete_point() {
            self.delete_selection();
        }
    }

    /// ⌘C: text selected in the Assistant chat takes precedence over keyframes.
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        match self.assistant.text_sel.selected_text() {
            Some(text) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
            None => self.copy_keys(),
        }
    }

    /// ↑ / ↓: with a menu open they go into it (to its last or first row), else they nudge.
    pub fn up_down(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::focus::into_menu(&self.focus, up, window, cx) {
            self.arrow(0.0, if up { -1.0 } else { 1.0 });
        }
    }

    /// Tab / ⇧Tab: with a menu open it goes into it, as on the web; else to the next layer.
    pub fn tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::focus::into_menu(&self.focus, back, window, cx) {
            self.select_sibling(back);
        }
    }

    /// ⌘A: every layer of the open composition.
    pub fn select_all_layers(&mut self) {
        let all: Vec<_> = self
            .open_comp(&self.base)
            .map(|c| c.layers.iter().map(|l| l.id.clone()).collect())
            .unwrap_or_default();
        if let Some(last) = all.last().cloned() {
            self.select_only(last);
            self.multi = all[..all.len() - 1].to_vec();
        }
    }

    /// Esc, in order: a cancelled media drag, menus and pickers, the pen, path editing, the
    /// marker box, the transition editor, selected keyframes, focus, the precomp, and last
    /// the layer selection.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A cancelled media drag must not add a layer when the mouse is released.
        if cx.stop_active_drag(window) {
            return;
        }
        if self.assistant.dismiss_menu() {
            return;
        }
        if self.picker.open.take().is_some() || self.vars.open.take().is_some() {
            return;
        }
        for open in [
            &mut self.export.open,
            &mut self.mcp_menu,
            &mut self.format_bar.menu,
            &mut self.overlays.history_open,
            &mut self.fonts.style_menu,
            &mut self.fonts.open,
            &mut self.ease.menu,
            &mut self.var_add_menu,
            &mut self.inspector.help_menu,
            &mut self.canvas_chrome.safe_menu,
            &mut self.stats.open,
        ] {
            if std::mem::take(open) {
                return;
            }
        }
        if self.close_canvas_menu() {
            return;
        }
        if self.shape.menu.take().is_some() {
            self.blend_preview = None;
            return;
        }
        if self.pen.is_some() {
            self.finish_pen(false);
            return;
        }
        if self.path_edit.take().is_some() || self.width_edit.take().is_some() {
            return;
        }
        if self.markers.edit.is_some() {
            self.markers.close_requested = true;
            return;
        }
        if self.segment.take().is_some() {
            return;
        }
        if !self.selected_keys.is_empty() {
            self.selected_keys.clear();
            return;
        }
        // With no selection, first exit focus, then go up one composition from a precomp.
        if self.selection.is_none() && self.focus_layer.is_some() {
            self.focus_layer = None;
            return;
        }
        if self.selection.is_none() && !self.comp_path.is_empty() {
            let depth = self.comp_path.len() - 1;
            self.exit_precomp(depth);
            return;
        }
        self.selection = None;
    }

    /// Arrow key. `dx`, `dy` are composition pixels (on the canvas) or frames (in the timeline, `dx`).
    pub fn arrow(&mut self, dx: f64, dy: f64) {
        if !self.canvas_keys || (self.selection.is_none() && self.path_edit.is_none()) {
            if dx != 0.0 {
                self.step(dx);
            }
            return;
        }
        if self.nudge_point(dx, dy) {
            return;
        }
        self.nudge_layers(dx, dy);
    }

    /// Nudges the selected layers in the composition (converted to the parent's coordinates if parented).
    fn nudge_layers(&mut self, dx: f64, dy: f64) {
        let ids = motioon_model::layer_ops::top_level(&self.project, &self.selected_layers());
        let mut edits = Vec::new();
        for id in ids {
            let Some((comp, i)) = self.project.find_layer(&id) else {
                continue;
            };
            let layer = &comp.layers[i];
            let Some(local) = self.layer_local(&id) else {
                continue;
            };
            let Some(base) = inspect::layer_value(layer, "transform.position") else {
                continue;
            };
            let to_parent = layer
                .parent
                .as_ref()
                .and_then(|p| self.geometry.iter().find(|g| &g.id == p))
                .map(|g| {
                    let c = g.world.inverse().as_coeffs();
                    Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
                })
                .unwrap_or(Affine::IDENTITY);
            let d = to_parent * Point::new(dx, dy);
            let p = layer.transform.position.sample(local);
            let value = json!([
                motioon_model::round_to(p.x + d.x, 2),
                motioon_model::round_to(p.y + d.y, 2)
            ]);
            edits.push(Edit::set(
                &id,
                "transform.position",
                inspect::with_value_at(&base, local, value),
            ));
        }
        if edits.is_empty() {
            return;
        }
        self.run("Nudge", edits);
    }

    /// Enter: finish the pen, exit edit mode, or edit the selection (path → points,
    /// text → content, precomp → enter it).
    pub fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pen.is_some() {
            self.finish_pen(false);
            return;
        }
        if self.path_edit.take().is_some() || self.width_edit.take().is_some() {
            return;
        }
        let Some(id) = self.selection.clone() else {
            return;
        };
        let Some((comp, i)) = self.project.find_layer(&id) else {
            return;
        };
        match &comp.layers[i].kind {
            LayerKind::Shape(s) if matches!(s.shape, Shape::Path { .. }) => {
                self.canvas_keys = true;
                self.enter_path_edit(&id);
            }
            LayerKind::Text(t) => {
                let text = t.text.clone();
                self.begin_inline(InlineTarget::LayerText(id), text, 12.5, window, cx);
            }
            LayerKind::Precomp(_) => self.enter_precomp(&id),
            _ => {}
        }
    }

    /// Tab / ⇧Tab: selects the next / previous layer in timeline order (top to bottom).
    pub fn select_sibling(&mut self, back: bool) {
        let Some(comp) = self.open_comp(&self.base) else {
            return;
        };
        // The timeline shows the topmost (most recently drawn) layer first.
        let order: Vec<_> = comp.layers.iter().rev().map(|l| l.id.clone()).collect();
        if order.is_empty() {
            return;
        }
        let n = order.len();
        let next = match self
            .selection
            .as_ref()
            .and_then(|s| order.iter().position(|l| l == s))
        {
            Some(i) if back => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
            None if back => n - 1,
            None => 0,
        };
        self.path_edit = None;
        self.width_edit = None;
        self.select_only(order[next].clone());
    }
}
