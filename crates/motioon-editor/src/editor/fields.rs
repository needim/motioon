//! Inspector fields: inline text editing, number fields (drag, type, Tab, nudge), sliders and writing their values to the document.

use super::*;
use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, div,
    prelude::FluentBuilder as _,
};

/// Plain numbers a layer can be without, edited in an Inspector field all the same.
const OPTIONAL_NUMBERS: [&str; 2] = ["max_width", "duration"];

gpui::actions!(
    inspector_field,
    [
        StepUp,
        StepDown,
        StepUpMore,
        StepDownMore,
        StepUpFine,
        StepDownFine,
        NextField,
        PrevField
    ]
);

/// The keys of the boxes values are typed into in place, over gpui-kit's own for its field
/// (bound later, so they win): in an Inspector number field ↑/↓ change the value (⇧ ×10, ⌥
/// ×0.1); in canvas text being typed on they move the caret between the layer's lines (⇧
/// extends the selection); in both and in any value edited in place, Tab and ⇧Tab write it and
/// open the next or the previous field.
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    use gpui::KeyBinding;
    let mut keys = Vec::new();
    for ctx in ["InspectorField > Input", "CanvasText > Input"] {
        keys.extend([
            KeyBinding::new("up", StepUp, Some(ctx)),
            KeyBinding::new("down", StepDown, Some(ctx)),
            KeyBinding::new("shift-up", StepUpMore, Some(ctx)),
            KeyBinding::new("shift-down", StepDownMore, Some(ctx)),
            KeyBinding::new("alt-up", StepUpFine, Some(ctx)),
            KeyBinding::new("alt-down", StepDownFine, Some(ctx)),
        ]);
    }
    for ctx in ["InspectorField > Input", "InlineEdit > Input"] {
        keys.extend([
            KeyBinding::new("tab", NextField, Some(ctx)),
            KeyBinding::new("shift-tab", PrevField, Some(ctx)),
        ]);
    }
    keys
}

fn on_key<A: gpui::Action>(
    cx: &mut Context<Editor>,
    f: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) -> impl Fn(&A, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |this, _: &A, window, cx| f(this, window, cx))
}

use gpui_kit::component::input::Escape;

impl Editor {
    /// Starts editing a value in place (the text field is focused with the text selected).
    pub fn begin_inline(
        &mut self,
        target: InlineTarget,
        text: String,
        text_size: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_inline(target, text, text_size, window, cx);
        let focus = self.inline_input.focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// Opens in-place editing (the previous one is written); focusing is the caller's job.
    pub(super) fn open_inline(
        &mut self,
        target: InlineTarget,
        text: String,
        text_size: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_inline(cx);
        self.key_focus = false;
        // Font size matches the display (so the size does not change on focus). The text of a
        // layer can have several lines: ⇧↵ starts one while it is edited.
        let lines = matches!(target, InlineTarget::LayerText(_));
        self.inline_edit = Some(target);
        self.inline_input.open(
            &text,
            crate::kit_field::Look::field(text_size, lines),
            window,
            cx,
        );
        self.inline_had_focus = true;
    }

    /// Esc in the box of a value edited in place: the edit ends, nothing written.
    fn cancel_inline(&mut self, cx: &mut Context<Self>) {
        // A color popup can sit over canvas text whose input still owns focus.
        // Dismiss that popup first, keeping the underlying text draft intact.
        if self.picker.open.take().is_some() {
            if matches!(
                self.inline_edit,
                Some(InlineTarget::Color(..) | InlineTarget::ColorAlpha(..))
            ) {
                self.inline_edit = None;
            }
            cx.notify();
            return;
        }
        // Typing on the canvas is shown as a preview: Escape takes it back.
        if self.text_pick.take().is_some_and(|p| p.typing) {
            self.session.locked().end_preview();
        }
        self.inline_edit = None;
        cx.notify();
    }

    /// The box a value is edited in place in, with its keys: Esc cancels, Tab goes on to the
    /// next field, and on canvas text being typed on ↑/↓ move between the layer's lines.
    pub fn inline_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let typing = self.text_pick.as_ref().is_some_and(|p| p.typing);
        let vertical = |up: bool, extend: bool| {
            move |this: &mut Editor, _: &mut Window, cx: &mut Context<Editor>| {
                this.text_pick_vertical(up, extend);
                cx.notify();
            }
        };
        let tab = |back: bool| {
            move |this: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
                if let Some(t) = this.inline_edit.clone() {
                    this.tab_from(&TabStop::Inline(t, String::new(), 0.0), back, window, cx);
                    cx.notify();
                }
            }
        };
        let canvas = div()
            .when(typing, |d| d.key_context("CanvasText"))
            .child(self.inline_input.element());
        div()
            .key_context("InlineEdit")
            .on_action(on_key::<Escape>(cx, |this, _, cx| this.cancel_inline(cx)))
            .on_action(on_key::<NextField>(cx, tab(false)))
            .on_action(on_key::<PrevField>(cx, tab(true)))
            .on_action(on_key::<StepUp>(cx, vertical(true, false)))
            .on_action(on_key::<StepDown>(cx, vertical(false, false)))
            .on_action(on_key::<StepUpMore>(cx, vertical(true, true)))
            .on_action(on_key::<StepDownMore>(cx, vertical(false, true)))
            .on_action(on_key::<StepUpFine>(cx, vertical(true, false)))
            .on_action(on_key::<StepDownFine>(cx, vertical(false, false)))
            .child(canvas)
            .into_any_element()
    }

    /// The Inspector's number box, with its keys: ↑/↓ change the value (⇧ ×10, ⌥ ×0.1), the
    /// field staying open; Tab and ⇧Tab write it and open the next field once the Inspector
    /// redraws; Esc closes it, nothing written.
    pub fn field_box(input: &crate::kit_field::EditBox, cx: &mut Context<Self>) -> AnyElement {
        let nudge = |delta: f64| {
            move |this: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
                this.nudge_field(delta, window, cx);
                cx.notify();
            }
        };
        let tab = |back: bool| {
            move |this: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
                if let Some(e) = this.editing.as_ref() {
                    let from = TabStop::Field(e.spec.clone(), String::new());
                    this.tab_from(&from, back, window, cx);
                    cx.notify();
                }
            }
        };
        div()
            .key_context("InspectorField")
            .on_action(on_key::<Escape>(cx, |this, _, cx| {
                this.editing = None;
                cx.notify();
            }))
            .on_action(on_key::<NextField>(cx, tab(false)))
            .on_action(on_key::<PrevField>(cx, tab(true)))
            .on_action(on_key::<StepUp>(cx, nudge(1.0)))
            .on_action(on_key::<StepDown>(cx, nudge(-1.0)))
            .on_action(on_key::<StepUpMore>(cx, nudge(10.0)))
            .on_action(on_key::<StepDownMore>(cx, nudge(-10.0)))
            .on_action(on_key::<StepUpFine>(cx, nudge(0.1)))
            .on_action(on_key::<StepDownFine>(cx, nudge(-0.1)))
            .child(input.element())
            .into_any_element()
    }

    /// In-place editing is applied when it loses focus (a click elsewhere).
    pub fn sync_inline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.inline_input.is_focused(window, cx);
        let blurred = std::mem::replace(&mut self.inline_had_focus, focused) && !focused;
        if blurred && self.inline_edit.is_some() {
            self.commit_inline(cx);
        }
        // Enter or Escape can remove the input while it still owns the focus. Return it
        // to the editor so the next shortcut applies to the document, not a hidden field.
        if focused && self.inline_edit.is_none() {
            window.focus(&self.focus, cx);
            self.inline_had_focus = false;
        }
    }

    /// A search or size input can disappear after choosing an item or clicking outside.
    /// Only return its focus when it is hidden; a newly clicked input keeps its focus.
    pub fn sync_popup_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        let hidden = self.fonts.focus_hidden(window, cx)
            || self.vars.focus_hidden(window, cx)
            || self.format_bar.focus_hidden(window, cx);
        if hidden {
            window.focus(&self.focus, cx);
        }
    }

    /// Writes the in-place edited value to the document.
    pub fn commit_inline(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.inline_edit.take() else {
            return;
        };
        let text = self.inline_input.text(cx).trim().to_string();
        // A hex typed without alpha (3 / 6 digits) keeps the current opacity.
        let typed_color = motioon_model::Color::parse_typed(&text).ok();
        let keeps_alpha = typed_color.is_some_and(|(_, alpha)| !alpha);
        if let InlineTarget::ColorAlpha(r) = &target {
            // Left empty (a Mixed opacity): nothing changes.
            if text.is_empty() {
                return;
            }
            let Some(n) = crate::calc::eval(text.trim_end_matches('%').trim()) else {
                self.notify_error(format!("'{text}' is not a number"));
                return;
            };
            let a = (n / 100.0).clamp(0.0, 1.0) as f32;
            self.sync_picker_alpha(r, a);
            let edits = self.alpha_edits(r, a);
            self.run("Color opacity", edits);
            return;
        }
        if let InlineTarget::Color(r) = &target {
            let Some((c, _)) = typed_color else {
                self.notify_error(format!("'{text}' is not a valid color"));
                return;
            };
            if let Some(p) = self.picker.open.as_mut() {
                p.set_color(c);
            }
            // Every target (a multi-selection's fills) keeps its own opacity if none was typed.
            let edits: Vec<Edit> = self
                .color_targets(r)
                .iter()
                .filter_map(|t| {
                    let mut c = c;
                    if keeps_alpha && let Some(cur) = self.color_of(t) {
                        c.a = cur.a;
                    }
                    self.set_color_edit(t, c)
                })
                .collect();
            if keeps_alpha
                && let (Some(cur), Some(p)) = (self.color_of(r), self.picker.open.as_mut())
            {
                p.set_alpha(cur.a);
            }
            self.run("Color", edits);
            return;
        }
        if let InlineTarget::BrandSite = &target {
            if !text.is_empty() {
                self.brand_from_site(text);
            }
            return;
        }
        if let InlineTarget::ScriptParam(id, key) = &target {
            self.set_script_param(id, key, &text);
            return;
        }
        if let InlineTarget::ScriptParams(id) = &target {
            match serde_json::from_str::<Value>(&text) {
                Ok(params) => self.rerun_script(id, Some(params)),
                Err(e) => self.notify_error(format!("The parameters are not valid JSON: {e}")),
            }
            return;
        }
        if let InlineTarget::SpanMatch(layer, index) = &target {
            // An empty match would style nothing: keep the old one.
            if !text.is_empty() {
                let path = format!("spans.{index}.match");
                let cmd = Command::SetLayerValue {
                    layer: layer.clone(),
                    path,
                    value: Value::String(text),
                };
                self.run("Styled text", [cmd]);
            }
            return;
        }
        if let InlineTarget::CaptionLine(layer, index) = &target {
            // The line retyped in the captions as they stand, its time kept; empty takes it out.
            let Some(motioon_model::LayerKind::Captions(mut cap)) = self
                .base
                .find_layer(layer)
                .map(|(c, i)| c.layers[i].kind.clone())
            else {
                return;
            };
            let words = cap.cues.is_empty();
            if !cap.retext_line(*index, &text) {
                return;
            }
            let (path, value) = if words {
                ("words", serde_json::to_value(&cap.words))
            } else {
                ("cues", serde_json::to_value(&cap.cues))
            };
            if let Ok(value) = value {
                self.run("Edit captions", [Edit::set(layer, path, value)]);
            }
            return;
        }
        if let InlineTarget::LayerText(layer) = &target {
            self.run("Text", [Edit::set(layer, "text", Value::String(text))]);
            return;
        }
        let p = &self.base;
        let cmd = match &target {
            InlineTarget::Var(id) | InlineTarget::VarName(id) => {
                let Some(mut v) = p.variables.iter().find(|v| &v.id == id).cloned() else {
                    return;
                };
                if matches!(target, InlineTarget::VarName(_)) {
                    v.name = text.clone();
                } else {
                    v.value = match v.value.parse_like(&text, crate::calc::eval) {
                        Ok(value) => value,
                        Err(e) => {
                            self.notify_error(e);
                            return;
                        }
                    };
                }
                Command::SetVariable { variable: v }
            }
            InlineTarget::BrandColor(id) | InlineTarget::BrandColorName(id) => {
                let mut brand = p.brand.clone();
                let Some(c) = brand.colors.iter_mut().find(|c| &c.id == id) else {
                    return;
                };
                if matches!(target, InlineTarget::BrandColorName(_)) {
                    c.name = text.clone();
                } else {
                    match typed_color {
                        Some((mut v, _)) => {
                            if keeps_alpha {
                                v.a = c.value.a;
                            }
                            c.value = v
                        }
                        None => {
                            self.notify_error(format!("'{text}' is not a valid color"));
                            return;
                        }
                    }
                }
                Command::SetBrand { brand }
            }
            InlineTarget::LayerText(_)
            | InlineTarget::CaptionLine(..)
            | InlineTarget::SpanMatch(..)
            | InlineTarget::ScriptParams(_)
            | InlineTarget::ScriptParam(..)
            | InlineTarget::Color(..)
            | InlineTarget::BrandSite
            | InlineTarget::ColorAlpha(..) => return,
            InlineTarget::FontSize(id) => {
                let mut brand = p.brand.clone();
                // A role the project takes from its workspace becomes its own to size it.
                if brand.font(id).is_none() {
                    let Some(f) = self.inherited.font(id) else {
                        return;
                    };
                    brand.fonts.push(f.clone());
                }
                let Some(f) = brand.fonts.iter_mut().find(|f| &f.id == id) else {
                    return;
                };
                if text.trim().is_empty() {
                    f.size = None;
                } else {
                    match crate::calc::eval(text.trim_end_matches("px").trim()) {
                        Some(px) if px > 0.0 && px <= motioon_model::TYPE_SIZE_BASE / 2.0 => {
                            f.size = Some(px)
                        }
                        _ => {
                            self.notify_error(format!(
                                "'{text}' is not a type size: more than 0 and at most 540 px at a 1080 px shorter side"
                            ));
                            return;
                        }
                    }
                }
                Command::SetBrand { brand }
            }
            InlineTarget::FontFamily(id) | InlineTarget::FontWeight(id) => {
                let mut brand = p.brand.clone();
                let Some(f) = brand.fonts.iter_mut().find(|f| &f.id == id) else {
                    return;
                };
                if matches!(target, InlineTarget::FontFamily(_)) {
                    if text.is_empty() {
                        return;
                    }
                    f.family = text.clone();
                } else {
                    match crate::calc::eval(&text) {
                        Some(w) => f.weight = (w as f32).clamp(100.0, 1000.0),
                        None => {
                            self.notify_error(format!("'{text}' is not a number"));
                            return;
                        }
                    }
                }
                Command::SetBrand { brand }
            }
        };
        self.run("Project value", [cmd]);
    }

    /// The field's unresolved value: the override in this format if there is one, otherwise the document value.
    /// (Layer bindings in the Inspector arrive resolved.)
    pub fn raw_value(&self, layer: &LayerId, path: &str) -> Option<Value> {
        if !self.is_primary_format()
            && let Some(o) = self
                .format()
                .overrides
                .iter()
                .find(|o| &o.layer == layer && o.path == path)
        {
            return Some(o.value.clone());
        }
        let (comp, i) = self.base.find_layer(layer)?;
        inspect::layer_value(&comp.layers[i], path)
    }

    pub fn start_field(&mut self, spec: FieldSpec, pos: Point<Pixels>) {
        // The anchor is not changed by dragging (the position compensation cannot be previewed
        // with a single command): by typing or with the 3×3 grid.
        if spec.path == "transform.anchor" {
            return;
        }
        let targets: Vec<FieldTarget> = self
            .field_targets(&spec)
            .iter()
            .filter_map(|owner| self.field_target(owner, &spec))
            .collect();
        if targets.is_empty() {
            return;
        }
        self.drag = Some(Drag::Field {
            spec,
            start_x: pos.x,
            delta: 0.0,
            targets,
            slider: false,
            pending: None,
        });
        self.scrub = crate::pointer::Scrub::begin();
    }

    /// What a field edit writes to: the open composition for its fields while nothing is
    /// selected (they are the Inspector's then); for a layer's, the whole multi-selection
    /// (primary first) for the fields it shares, otherwise the primary only.
    pub fn field_targets(&self, spec: &FieldSpec) -> Vec<FieldOwner> {
        if spec.composition {
            return match self.selection {
                None => vec![FieldOwner::Composition],
                Some(_) => Vec::new(),
            };
        }
        let Some(primary) = self.selection.clone() else {
            return Vec::new();
        };
        if self.multi.is_empty() || !SHARED_FIELDS.contains(&spec.path) {
            return vec![FieldOwner::Layer(primary)];
        }
        self.selection_in_order()
            .into_iter()
            .filter(|id| {
                *id == primary
                    || self
                        .project
                        .find_layer(id)
                        .is_some_and(|(c, i)| shares_field(&c.layers[i], spec.path))
            })
            .map(FieldOwner::Layer)
            .collect()
    }

    pub(super) fn field_target(&self, owner: &FieldOwner, spec: &FieldSpec) -> Option<FieldTarget> {
        let FieldOwner::Layer(id) = owner else {
            return Some(FieldTarget {
                owner: FieldOwner::Composition,
                base: Value::Null,
                value: self.comp_field(spec.path)?,
                local: Time::ZERO,
                ratio: None,
            });
        };
        let (comp, i) = self.project.find_layer(id)?;
        let layer = &comp.layers[i];
        let local = self.layer_local(id)?;
        let base = inspect::layer_value(layer, spec.path)?;
        let value = field_number(layer, spec, local)?;
        Some(FieldTarget {
            owner: owner.clone(),
            base,
            value,
            local,
            ratio: self.lock_ratio(id, spec, local),
        })
    }

    /// The edit that sets field `spec` of `owner` from `target` (what it has now, `None`
    /// when there is nothing to read) to `to` of its number.
    fn owner_edit(
        &self,
        owner: &FieldOwner,
        spec: &FieldSpec,
        target: Option<FieldTarget>,
        to: &impl Fn(f64) -> f64,
    ) -> Option<Edit> {
        match owner {
            FieldOwner::Composition => self.comp_field_command(spec.path, to(target?.value)),
            FieldOwner::Layer(id) => field_edit(&self.project, id, spec, target, to),
        }
    }

    /// The open composition's number for its field `path`.
    pub(super) fn comp_field(&self, path: &str) -> Option<f64> {
        let comp = self.open_comp(&self.base)?;
        match path {
            COMP_DURATION => Some(comp.duration.as_secs_f64()),
            _ => None,
        }
    }

    /// The command that sets the open composition's field `path` to `value`.
    fn comp_field_command(&self, path: &str, value: f64) -> Option<Edit> {
        match path {
            // At least a tenth of a second.
            COMP_DURATION => Some(
                super::timeline_ops::comp_duration_cmd(
                    self.comp_id(),
                    value.max(super::timeline_ops::MIN_DURATION),
                )
                .into(),
            ),
            _ => None,
        }
    }

    /// While dragging a field's label: previews the new value on every target. A slider's
    /// drag takes its value from the slider instead (`slide_field`).
    pub(super) fn field_drag_move(&mut self, pos: Point<Pixels>) {
        let mods = self.drag_mods;
        let Some(Drag::Field {
            spec,
            start_x,
            delta,
            targets,
            slider: false,
            ..
        }) = self.drag.as_mut()
        else {
            return;
        };
        let dx = f32::from(pos.x - *start_x) as f64;
        *start_x = pos.x;
        *delta += dx * spec.step * scrub_factor(mods);
        // Stop once every layer is at a limit: reversing then responds at once.
        let lo = targets
            .iter()
            .map(|t| t.value)
            .fold(f64::INFINITY, f64::min);
        let hi = targets
            .iter()
            .map(|t| t.value)
            .fold(f64::NEG_INFINITY, f64::max);
        if let Some(min) = spec.min {
            *delta = delta.max(min - hi);
        }
        if let Some(max) = spec.max {
            *delta = delta.min(max - lo);
        }
        self.preview_field(None);
    }

    /// A slider's drag reached `value`: previews it on every target, in 1% steps (for ratios
    /// like volume) and held at 1 (the original value) when close, so it can be found on a
    /// wide range.
    pub(crate) fn slide_field(&mut self, value: f64) {
        let Some(Drag::Field {
            spec, slider: true, ..
        }) = &self.drag
        else {
            return;
        };
        let (lo, hi) = (spec.min.unwrap_or(0.0), spec.max.unwrap_or(1.0));
        let v = motioon_model::round_to(value.clamp(lo, hi), 2);
        let snap = (hi - lo) * 0.02;
        let v = if lo < 1.0 && hi > 1.0 && (v - 1.0).abs() <= snap {
            1.0
        } else {
            v
        };
        self.preview_field(Some(v));
    }

    /// Previews the field drag on every target: at `absolute`, or each at its own start
    /// value plus the drag's change.
    fn preview_field(&mut self, absolute: Option<f64>) {
        let Some(Drag::Field {
            spec,
            delta,
            targets,
            ..
        }) = &self.drag
        else {
            return;
        };
        let (spec, delta, targets) = (spec.clone(), *delta, targets.clone());
        let to = |now: f64| absolute.unwrap_or(now + delta);
        let edits: Vec<Edit> = targets
            .iter()
            .filter_map(|t| self.owner_edit(&t.owner, &spec, Some(t.clone()), &to))
            .collect();
        if edits.is_empty() {
            return;
        }
        if let Some(cmds) = self.preview(edits)
            && let Some(Drag::Field { pending, .. }) = self.drag.as_mut()
        {
            *pending = Some(cmds);
        }
    }

    /// Editing with a slider, from its press: the slider's values are previewed
    /// (`slide_field`), a single undo step on release, a keyframe at the playhead if animated.
    pub fn start_slider(&mut self, spec: FieldSpec, pos: Point<Pixels>) {
        self.start_field(spec, pos);
        // On a slider the value comes from the slider: the cursor is not moved.
        self.scrub = None;
        if let Some(Drag::Field { slider, .. }) = self.drag.as_mut() {
            *slider = true;
        }
    }

    /// Development (the `field` control command): opens the selected layer's field `path`
    /// (`spec` is `path;component;display;text;save`), types the text and, when `save` is 1,
    /// saves it.
    pub fn debug_field(
        &mut self,
        spec: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let [path, comp, display, text, commit] = spec.split(';').collect::<Vec<_>>()[..] else {
            return Err("expected path;component;display;text;save".into());
        };
        let field = FieldSpec {
            is_time: path == "start" || path == COMP_DURATION,
            composition: path == COMP_DURATION,
            ..FieldSpec::new(
                Box::leak(path.to_string().into_boxed_str()),
                comp.parse().ok(),
                1.0,
                "debug",
            )
        };
        self.begin_field_edit(field, display, window, cx);
        self.field_input.set_text(text, window, cx);
        if commit == "1" {
            self.commit_field_edit(cx);
        }
        Ok(())
    }

    /// Value field clicked: open the field for editing (the previous edit is saved).
    pub fn begin_field_edit(
        &mut self,
        spec: FieldSpec,
        display: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_field(spec, display, window, cx) {
            let focus = self.field_input.focus_handle(cx);
            window.focus(&focus, cx);
        }
    }

    /// Text, scale and unit to put in the field: the number shown, in the field's unit.
    pub(super) fn field_text(spec: &FieldSpec, display: &str) -> (String, f64, &'static str) {
        let (scale, suffix) = spec.typed_as();
        let trimmed = display.trim();
        // Mixed values (`Mixed%`, ...) open empty: what is typed is set on every layer.
        let text = match trimmed.strip_prefix(MIXED) {
            Some(_) => String::new(),
            None => trimmed
                .strip_suffix(suffix)
                .unwrap_or(trimmed)
                .trim()
                .to_string(),
        };
        (text, scale, suffix)
    }

    /// Opens the field for editing (the previous edit is written); focusing is the caller's job.
    pub(super) fn open_field(
        &mut self,
        spec: FieldSpec,
        display: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.commit_field_edit(cx);
        self.key_focus = false;
        let targets = self.field_targets(&spec);
        let Some(owner) = targets.first().cloned() else {
            return false;
        };
        let (text, scale, suffix) = Self::field_text(&spec, display);
        self.field_input
            .open(&text, crate::kit_field::Look::field(12., false), window, cx);
        self.editing = Some(FieldEdit {
            owner,
            targets,
            spec,
            scale,
            suffix,
            had_focus: false,
            original: text,
        });
        true
    }

    /// Tab / ⇧Tab: writes the open field and immediately opens the next / previous field in
    /// the order from the last draw (focus at the start of the next draw).
    pub fn tab_from(
        &mut self,
        from: &TabStop,
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let order = self.field_order.borrow().clone();
        let n = order.len();
        let next = order
            .iter()
            .position(|s| s.same(from))
            .map(|i| order[if back { (i + n - 1) % n } else { (i + 1) % n }].clone());
        match next {
            Some(TabStop::Field(spec, display)) => {
                self.commit_inline(cx);
                if self.open_field(spec, &display, window, cx) {
                    self.pending_focus = Some(PendingFocus::Field);
                    self.key_focus = true;
                }
            }
            Some(TabStop::Inline(target, text, size)) => {
                self.commit_field_edit(cx);
                self.open_inline(target, text, size, window, cx);
                self.pending_focus = Some(PendingFocus::Inline);
                self.key_focus = true;
            }
            None => {
                self.commit_field_edit(cx);
                self.commit_inline(cx);
            }
        }
    }

    /// If the open field was not changed by hand and the Inspector shows another value (e.g.
    /// a height changed via the aspect lock), updates the field with the new value.
    pub fn refresh_open_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.editing.as_ref() else {
            return;
        };
        if self.field_input.text(cx) != edit.original {
            return;
        }
        let from = TabStop::Field(edit.spec.clone(), String::new());
        let fresh = self.field_order.borrow().iter().find_map(|s| match s {
            TabStop::Field(spec, display) if s.same(&from) => {
                Some(Self::field_text(spec, display).0)
            }
            _ => None,
        });
        if let Some(text) = fresh.filter(|t| *t != edit.original) {
            self.field_input.set_text_selected(&text, window, cx);
            if let Some(e) = self.editing.as_mut() {
                e.original = text;
            }
        }
    }

    /// Changes the edited field's value by `delta` (in display units: px, %, °)
    /// and writes it; the field stays open, the new value is selected.
    pub fn nudge_field(&mut self, delta: f64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.editing.as_ref() else {
            return;
        };
        let (targets, spec, scale) = (edit.targets.clone(), edit.spec.clone(), edit.scale);
        let text = self.field_input.text(cx);
        let Some(v) = crate::calc::eval(&text) else {
            // Mixed (empty field): each layer's own value changes by `delta`.
            if text.trim().is_empty() && targets.len() > 1 {
                self.set_field_values(&targets, &spec, |v| v + delta / scale);
            }
            return;
        };
        let mut shown = v + delta;
        // Limits are in display units (×100 for percentage fields).
        if let Some(min) = spec.min {
            shown = shown.max(min * scale);
        }
        if let Some(max) = spec.max {
            shown = shown.min(max * scale);
        }
        let shown = motioon_model::round_to(shown, 3);
        self.field_input
            .set_text_selected(&format!("{shown}"), window, cx);
        self.set_field_values(&targets, &spec, |_| shown / scale);
    }

    /// Evaluates and writes the edited field's text (`10+20` → 30). Unchanged if invalid.
    pub fn commit_field_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.editing.take() else {
            return;
        };
        let text = self.field_input.text(cx);
        if text == edit.original {
            return;
        }
        let Some(shown) = crate::calc::eval(&text) else {
            if !text.trim().is_empty() {
                self.notify_error(format!("'{text}' is not a number or expression"));
            }
            return;
        };
        self.set_field_values(&edit.targets, &edit.spec, |_| shown / edit.scale);
    }

    /// Sets a field on every target as a single undo step; `to` gives a target's new value
    /// from its current one.
    pub fn set_field_values(
        &mut self,
        targets: &[FieldOwner],
        spec: &FieldSpec,
        to: impl Fn(f64) -> f64,
    ) {
        if spec.path == "transform.anchor" {
            if let (Some(FieldOwner::Layer(id)), Some(c)) = (targets.first(), spec.component)
                && let Some(now) = self.anchor_now(id)
            {
                let v = to(if c == 0 { now.0 } else { now.1 });
                let to = if c == 0 { (v, now.1) } else { (now.0, v) };
                let before = self.session.locked().revision();
                self.set_anchor(&id.clone(), to);
                let changed = self.session.locked().revision() != before;
                if changed {
                    self.pause_selection_outline();
                }
            }
            return;
        }
        let edits: Vec<Edit> = targets
            .iter()
            .filter_map(|owner| {
                let target = self.field_target(owner, spec);
                self.owner_edit(owner, spec, target, &to)
            })
            .collect();
        if edits.is_empty() {
            return;
        }
        let on_layers = targets.iter().any(|t| matches!(t, FieldOwner::Layer(_)));
        if self.run(spec.label, edits) && on_layers {
            self.pause_selection_outline();
        }
    }

    /// Expand/collapse a layer's property rows on the timeline.
    pub fn toggle_expanded(&mut self, id: &LayerId) {
        if !self.expanded.remove(id) {
            self.expanded.insert(id.clone());
        }
    }

    /// Does a layer have rows to expand into: keyframes, effects, or a sound's fades.
    pub fn is_expandable(&self, layer: &motioon_model::Layer) -> bool {
        !inspect::keyframe_times(layer).is_empty()
            || !layer.effects.is_empty()
            || self.layer_fades(layer).is_some()
    }

    /// Expand/collapse from the layer menu: every selected layer that has rows goes the way
    /// of the one the menu was opened on (collapsed if it was expanded, else expanded).
    pub fn toggle_expanded_selection(&mut self, id: &LayerId) {
        let expand = !self.expanded.contains(id);
        let Some(comp) = self.open_comp(&self.base) else {
            return;
        };
        let mut ids: Vec<LayerId> = comp
            .layers
            .iter()
            .filter(|l| self.is_selected(&l.id) && self.is_expandable(l))
            .map(|l| l.id.clone())
            .collect();
        if !ids.contains(id) {
            ids.push(id.clone());
        }
        for id in ids {
            if expand {
                self.expanded.insert(id);
            } else {
                self.expanded.remove(&id);
            }
        }
    }

    /// Changes a field of the selected layer as a single undo step.
    /// Returns whether the edit was applied.
    pub fn set_layer_field(&mut self, label: &str, path: &str, value: Value) -> bool {
        let Some(id) = self.selection.clone() else {
            return false;
        };
        self.run(label, [Edit::set(&id, path, value)])
    }
}

/// The edit the Inspector makes when field `spec` of layer `id` is set from `target`
/// (what the layer has now, `None` when it has nothing to read) to `to` of its number.
pub(crate) fn field_edit(
    project: &Project,
    id: &LayerId,
    spec: &FieldSpec,
    target: Option<FieldTarget>,
    to: &impl Fn(f64) -> f64,
) -> Option<Edit> {
    // A number the layer may not have at all yet (a text's wrap width): there is nothing to
    // read, the typed value is written as it is.
    let Some(t) = target else {
        return OPTIONAL_NUMBERS
            .contains(&spec.path)
            .then(|| Edit::set(id, spec.path, Value::from(to(0.0))));
    };
    let value = field_value(project, id, spec, &t.base, t.local, to(t.value), t.ratio)?;
    // The first band set on a sound with no equalizer yet: the equalizer with it.
    if let Some(band) = spec.path.strip_prefix("eq.")
        && project.find_layer(id).is_some_and(|(c, i)| {
            motioon_model::inspect::layer_value(&c.layers[i], "eq").is_none_or(|v| v.is_null())
        })
    {
        return Some(Edit::set(id, "eq", serde_json::json!({ band: value })));
    }
    Some(Edit::set(id, spec.path, value))
}
