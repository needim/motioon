//! Color picker for the color fields in the Inspector: saturation/brightness square, hue and
//! opacity tracks, and hex field. Previews live while dragging, a single undo step on release;
//! if the color is animated, the keyframe at the playhead is updated or added.
//!
//! The tracks are gpui-kit sliders (`kit_slider::color_track`), as gpui-kit's own picker draws
//! its tracks; the rest is the editor's. The kit's `ColorPickerState` is not used: it holds the
//! color as HSL sliders with no square, commits every step of a drag, and opens in its own
//! popover from its own button.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, Hsla, MouseButton, MouseDownEvent, Pixels, Point, Rgba,
    SharedString, canvas, div, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb,
};
use motioon_model::{Color, LayerId};
use serde_json::Value;

use gpui::{Entity, Subscription, Window};
use gpui_kit::component::slider::{SliderEvent, SliderState};

use crate::editor::{Drag, Edit, Editor, InlineTarget};
use crate::theme;

const SV_W: f32 = 216.;
const SV_H: f32 = 150.;
const HUE_H: f32 = crate::kit_slider::COLOR_TRACK;
/// The hue stops one notch before 1, where it would wrap back to red.
const HUE_MAX: f32 = 0.9999;

/// What a color control changes: a color field of a layer, of the open composition's
/// background, a color parameter of a saved script, the color of the text selected on the
/// canvas, a brand color, or a color variable.
#[derive(Clone, Debug, PartialEq)]
pub enum ColorRef {
    /// A layer's color field (`fills.0.color`).
    Layer(LayerId, String),
    /// One of the open composition's background colors (`fill.color`, `fill.stops.0.color`).
    Background(String),
    /// A color parameter of a saved script: its id and the parameter's name.
    Script(String, String),
    /// The text selected on the canvas in this layer. Read, it is the color that text has
    /// (its styled part's, or the layer's own); written, it gives the selection a styled
    /// part with that color.
    TextSelection(LayerId),
    Brand(String),
    Var(String),
}

impl ColorRef {
    pub fn layer(layer: &LayerId, path: &str) -> Self {
        Self::Layer(layer.clone(), path.to_string())
    }

    /// Where the place that opens a picker on this color writes its bounds
    /// (`Popups::triggers`).
    pub fn trigger_key(&self) -> String {
        format!("color:{self:?}")
    }
}

/// The open color picker: what it colors, the color as HSV (0–1) and alpha, and where it
/// opens.
pub struct ColorPicker {
    target: ColorRef,
    hsv: [f32; 3],
    alpha: f32,
    /// Position of the color box that opened it (opens below the window; clicking the box doesn't close it).
    pub trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Opened from somewhere other than its color row (the canvas style bar): that place
    /// keeps `trigger` up to date, the row leaves it alone.
    pinned: bool,
    /// For [`ColorRef::TextSelection`]: the part of the text it colors (where it starts,
    /// what it says), since the selection may be gone by the first pick.
    part: Option<(usize, String)>,
    sv: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// The color picker and its hue and opacity tracks (gpui-kit's; see `kit_slider`).
pub struct ColorPickerUi {
    pub open: Option<ColorPicker>,
    hue: Entity<SliderState>,
    alpha: Entity<SliderState>,
    _tracks: [Subscription; 2],
}

impl ColorPickerUi {
    pub fn new(cx: &mut Context<Editor>) -> Self {
        // A step of 0 leaves the hue continuous, as the square is.
        let hue = cx.new(|_| SliderState::new().min(0.).max(HUE_MAX).step(0.));
        let alpha = cx.new(|_| SliderState::new().min(0.).max(1.).step(0.01));
        let tracks = [
            (hue.clone(), PickArea::Hue),
            (alpha.clone(), PickArea::Alpha),
        ]
        .map(|(state, area)| {
            cx.subscribe(
                &state,
                move |this: &mut Editor, _, event: &SliderEvent, cx| {
                    if let SliderEvent::Change(value) = event {
                        this.picker_track_changed(area, value.end());
                        cx.notify();
                    }
                },
            )
        });
        Self {
            open: None,
            hue,
            alpha,
            _tracks: tracks,
        }
    }

    /// Whether the open picker is the one for `target`.
    pub fn is_open_for(&self, target: &ColorRef) -> bool {
        self.open.as_ref().is_some_and(|p| &p.target == target)
    }
}

/// Part of the picker being dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PickArea {
    Sv,
    Hue,
    Alpha,
}

pub fn rgb_to_hsv(r: f32, g: f32, b: f32) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d <= f32::EPSILON {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max <= f32::EPSILON { 0.0 } else { d / max };
    [h, s, max]
}

pub fn hsv_to_rgb([h, s, v]: [f32; 3]) -> (f32, f32, f32) {
    let h6 = (h.rem_euclid(1.0)) * 6.0;
    let c = v * s;
    let x = c * (1.0 - (h6 % 2.0 - 1.0).abs());
    let (r, g, b) = match h6 as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    (r + m, g + m, b + m)
}

impl ColorPicker {
    pub fn new(target: ColorRef, color: Color) -> Self {
        let mut picker = Self {
            target,
            hsv: [0.0; 3],
            alpha: 1.0,
            trigger: Rc::new(Cell::new(None)),
            pinned: false,
            part: None,
            sv: Rc::new(Cell::new(None)),
        };
        picker.set_color(color);
        picker
    }

    pub fn target(&self) -> &ColorRef {
        &self.target
    }

    /// Whether it was opened away from a color row (see `pinned`).
    pub fn pinned(&self) -> bool {
        self.pinned
    }

    /// Keeps it where its opener (the canvas style bar) puts it, coloring `part` of the
    /// selected text.
    pub fn pin(&mut self, part: Option<(usize, String)>) {
        self.pinned = true;
        self.part = part;
    }

    /// Shows `color` (a typed hex, an undo, another layer's color).
    pub fn set_color(&mut self, color: Color) {
        self.hsv = rgb_to_hsv(color.r, color.g, color.b);
        self.alpha = color.a;
    }

    /// Shows the opacity `alpha`, keeping the color.
    pub fn set_alpha(&mut self, alpha: f32) {
        self.alpha = alpha;
    }

    /// The color it shows.
    pub fn color(&self) -> Color {
        let (r, g, b) = hsv_to_rgb(self.hsv);
        Color {
            r,
            g,
            b,
            a: self.alpha,
        }
    }

    /// Updates the saturation and brightness from the mouse position in the square.
    pub fn pick_sv(&mut self, pos: Point<Pixels>) {
        if let Some(b) = self.sv.get() {
            let x =
                (f32::from(pos.x - b.origin.x) / f32::from(b.size.width).max(1.0)).clamp(0.0, 1.0);
            let y =
                (f32::from(pos.y - b.origin.y) / f32::from(b.size.height).max(1.0)).clamp(0.0, 1.0);
            self.hsv[1] = x;
            self.hsv[2] = 1.0 - y;
        }
    }

    /// Takes a value from a track: the hue (0–1), or the opacity in 1% steps.
    fn set_track(&mut self, area: PickArea, value: f32) {
        match area {
            PickArea::Hue => self.hsv[0] = value.clamp(0.0, HUE_MAX),
            PickArea::Alpha => self.alpha = (value.clamp(0.0, 1.0) * 100.0).round() / 100.0,
            PickArea::Sv => {}
        }
    }
}

fn hue_color(h: f32) -> Hsla {
    let (r, g, b) = hsv_to_rgb([h, 1.0, 1.0]);
    Rgba { r, g, b, a: 1.0 }.into()
}

/// Checkerboard pattern to show transparency (`size`-pixel squares). `radius`: the container's
/// corner radius; since gpui `overflow_hidden` only clips rectangles, the background and the
/// corner squares are rounded themselves.
pub fn checker(w: f32, h: f32, size: f32, radius: f32) -> gpui::Div {
    // Squares divide the box exactly: the last column/row doesn't overflow, corner squares sit exactly in the corners.
    let cols = ((w / size).round() as usize).max(2);
    let rows = ((h / size).round() as usize).max(1);
    let (cw, ch) = (w / cols as f32, h / rows as f32);
    let r = px(radius);
    div()
        .absolute()
        .size_full()
        .flex()
        .flex_col()
        .rounded(r)
        .bg(rgb(0xffffff))
        .children((0..rows).map(move |row| {
            div().flex().children((0..cols).map(move |col| {
                div()
                    .w(px(cw))
                    .h(px(ch))
                    .flex_none()
                    .when((row + col) % 2 == 1, |d| d.bg(rgb(0xc8c8c8)))
                    .when(row == 0 && col == 0, |d| d.rounded_tl(r))
                    .when(row == 0 && col == cols - 1, |d| d.rounded_tr(r))
                    .when(row == rows - 1 && col == 0, |d| d.rounded_bl(r))
                    .when(row == rows - 1 && col == cols - 1, |d| d.rounded_br(r))
            }))
        }))
}

/// Color swatch: the color over a checkerboard pattern so transparency shows (`#rrggbb[aa]`).
pub fn color_swatch(hex: &str, size: f32, radius: f32) -> gpui::Div {
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .rounded(px(radius))
        .overflow_hidden()
        .border_1()
        .border_color(theme::hover())
        .child(checker(
            size - 2.,
            size - 2.,
            (size / 4.).round().max(3.),
            radius - 1.,
        ))
        .child(
            div()
                .absolute()
                .size_full()
                .rounded(px(radius - 1.))
                .bg(theme::hex_color(hex)),
        )
}

impl Editor {
    /// A color parameter of a saved script: a hex, or the name of a brand color or color
    /// variable.
    pub fn script_color(&self, script: &str, key: &str) -> Option<Color> {
        let g = self.base.generators.iter().find(|g| g.id == script)?;
        let value = g.params.get(key)?.as_str()?;
        if value.starts_with('#') {
            return value.parse().ok();
        }
        match self.base.lookup_var(value, &self.inherited)? {
            motioon_model::VarValue::Color(c) => Some(c),
            _ => None,
        }
    }

    /// The color a part of a text shows (its span's), a binding read from the variables and
    /// the brand kit, a keyframed one at `local`.
    pub fn span_color(
        &self,
        color: &motioon_model::Property<Color>,
        local: motioon_model::Time,
    ) -> Option<Color> {
        match color {
            motioon_model::Property::Bound { var } => {
                match self.base.lookup_var(var, &self.inherited)? {
                    motioon_model::VarValue::Color(c) => Some(c),
                    _ => None,
                }
            }
            p => Some(p.sample(local)),
        }
    }

    /// Value of one of a layer's color fields at the playhead.
    pub fn layer_color(&self, layer: &LayerId, path: &str) -> Option<Color> {
        let (comp, i) = self.project.find_layer(layer)?;
        let local = self.layer_local(layer)?;
        let v = motioon_model::inspect::sample_layer_property(&comp.layers[i], path, local).ok()?;
        v.as_str()?.parse().ok()
    }

    /// The color of the text selected on the canvas in `layer`: the part the picker was
    /// opened on, or (before it opens) the live selection; the layer's own color where the
    /// part has none.
    fn selection_color(&self, layer: &LayerId) -> Option<Color> {
        let (comp, i) = self.project.find_layer(layer)?;
        let local = self.layer_local(layer)?;
        let part = self.picker.open.as_ref().and_then(|p| p.part.clone());
        let span = match &part {
            Some((at, text)) => self.span_at(layer, text, *at),
            None => self.picked_span(),
        };
        if let Some(color) = span
            .and_then(|(_, s)| s.color)
            .and_then(|c| self.span_color(&c, local))
        {
            return Some(color);
        }
        match &comp.layers[i].kind {
            motioon_model::LayerKind::Text(t) => Some(t.primary_color().sample(local)),
            _ => None,
        }
    }

    /// The color box was clicked: open the picker on `color` (close it if it is open on the
    /// same target).
    pub fn toggle_color_picker(&mut self, target: ColorRef, color: Color) {
        if self.picker.is_open_for(&target) {
            self.picker.open = None;
            return;
        }
        let picker = ColorPicker::new(target, color);
        picker.trigger.set(
            self.popups
                .triggers
                .borrow()
                .get(&picker.target.trigger_key())
                .copied(),
        );
        self.picker.open = Some(picker);
    }

    /// The targets a change to this color is written to: with a multi-selection, every
    /// selected layer for the primary's first fill when all of them have a solid first fill;
    /// otherwise just this one.
    pub fn color_targets(&self, target: &ColorRef) -> Vec<ColorRef> {
        let ColorRef::Layer(layer, path) = target else {
            return vec![target.clone()];
        };
        if path != "fills.0.color"
            || self.multi.is_empty()
            || self.selection.as_ref() != Some(layer)
        {
            return vec![target.clone()];
        }
        let all = self.selection_in_order();
        let solid = |id: &LayerId| {
            let Some((comp, i)) = self.project.find_layer(id) else {
                return false;
            };
            let fills = match &comp.layers[i].kind {
                motioon_model::LayerKind::Shape(s) => &s.fills,
                motioon_model::LayerKind::Text(t) => &t.fills,
                _ => return false,
            };
            matches!(
                fills.first().map(|p| &p.kind),
                Some(motioon_model::PaintKind::Solid { .. })
            ) && self.bound_var(id, path).is_none()
        };
        if all.iter().all(solid) {
            all.iter().map(|id| ColorRef::layer(id, path)).collect()
        } else {
            vec![target.clone()]
        }
    }

    /// The edits that set a color to `c` on every target (see [`Self::color_targets`]).
    pub fn color_edits(&self, target: &ColorRef, c: Color) -> Vec<Edit> {
        self.color_targets(target)
            .iter()
            .filter_map(|t| self.set_color_edit(t, c))
            .collect()
    }

    /// The edits that set the referenced color's opacity (each selected layer keeps its own
    /// color).
    pub fn alpha_edits(&self, target: &ColorRef, alpha: f32) -> Vec<Edit> {
        self.color_targets(target)
            .iter()
            .filter_map(|t| {
                let c = self.color_of(t)?.with_alpha(alpha);
                self.set_color_edit(t, c)
            })
            .collect()
    }

    /// For a color shared by a multi-selection: whether the colors (ignoring opacity) and
    /// the opacities differ across the layers.
    pub fn color_mixed(&self, target: &ColorRef) -> (bool, bool) {
        let colors: Vec<Color> = self
            .color_targets(target)
            .iter()
            .filter_map(|t| self.color_of(t))
            .collect();
        let Some(first) = colors.first() else {
            return (false, false);
        };
        let rgb = colors
            .iter()
            .any(|c| c.with_alpha(1.0).to_string() != first.with_alpha(1.0).to_string());
        let alpha = colors.iter().any(|c| (c.a - first.a).abs() > 0.001);
        (rgb, alpha)
    }

    /// Current value of the referenced color (at the playhead, if animated).
    pub fn color_of(&self, target: &ColorRef) -> Option<Color> {
        match target {
            ColorRef::Layer(layer, path) => self.layer_color(layer, path),
            ColorRef::Background(path) => self.bg_color(path),
            ColorRef::Script(script, key) => self.script_color(script, key),
            ColorRef::TextSelection(layer) => self.selection_color(layer),
            ColorRef::Brand(id) => self
                .base
                .effective_brand(&self.inherited)
                .colors
                .iter()
                .find(|c| &c.id == id)
                .map(|c| c.value),
            ColorRef::Var(id) => self.base.variables.iter().find_map(|v| match &v.value {
                motioon_model::VarValue::Color(c) if &v.id == id => Some(*c),
                _ => None,
            }),
        }
    }

    /// The edit that sets the referenced color to `c` (a keyframe at the playhead if
    /// animated).
    pub fn set_color_edit(&self, target: &ColorRef, c: Color) -> Option<Edit> {
        match target {
            ColorRef::Layer(layer, path) => {
                let (comp, i) = self.project.find_layer(layer)?;
                let base = motioon_model::inspect::layer_value(&comp.layers[i], path)?;
                let local = self.layer_local(layer)?;
                let value = motioon_model::inspect::with_value_at(
                    &base,
                    local,
                    Value::String(c.to_string()),
                );
                Some(Edit::set(layer, path, value))
            }
            ColorRef::Background(path) => self.bg_color_cmd(path, &c.to_string()).map(Edit::from),
            ColorRef::Script(script, key) => {
                // The parameter is stored at once; the script runs again when the edit is
                // over (see `Editor::flush_script_rerun`).
                let mut generator = self
                    .base
                    .generators
                    .iter()
                    .find(|g| &g.id == script)?
                    .clone();
                generator.params[key.as_str()] = Value::String(c.to_string());
                self.script_rerun.set(Some(script.clone()));
                Some(motioon_model::Command::SetGenerator { generator }.into())
            }
            ColorRef::TextSelection(layer) => {
                let (at, part) = self.picker.open.as_ref()?.part.clone()?;
                let spans = self.spans_with_part(layer, &part, at, |s| {
                    s.color = Some(motioon_model::Property::Static(c))
                })?;
                Some(Edit::set(layer, "spans", spans))
            }
            ColorRef::Brand(id) => {
                let mut brand = self.base.brand.clone();
                brand.colors.iter_mut().find(|b| &b.id == id)?.value = c;
                Some(motioon_model::Command::SetBrand { brand }.into())
            }
            ColorRef::Var(id) => {
                let mut v = self.base.variables.iter().find(|v| &v.id == id)?.clone();
                v.value = motioon_model::VarValue::Color(c);
                Some(motioon_model::Command::SetVariable { variable: v }.into())
            }
        }
    }

    /// If the open color picker shows this color, sync its opacity.
    pub fn sync_picker_alpha(&mut self, target: &ColorRef, alpha: f32) {
        if let Some(p) = self.picker.open.as_mut().filter(|p| &p.target == target) {
            p.set_alpha(alpha);
        }
    }

    /// The opacity percentage was pressed: horizontal drag changes the opacity (0.5% per pixel).
    pub fn start_color_alpha(&mut self, target: ColorRef, pos: Point<Pixels>) {
        let base = self.color_of(&target).map_or(1.0, |c| c.a);
        self.drag = Some(Drag::ColorAlpha {
            target,
            start_x: pos.x,
            base,
            moved: false,
            pending: None,
        });
        self.scrub = crate::pointer::Scrub::begin();
    }

    pub fn color_alpha_move(&mut self, pos: Point<Pixels>) {
        let Some(Drag::ColorAlpha {
            target,
            start_x,
            base,
            moved,
            ..
        }) = self.drag.as_mut()
        else {
            return;
        };
        let dx = f32::from(pos.x - *start_x);
        if !*moved && dx.abs() < 3.0 {
            return;
        }
        *moved = true;
        let alpha = ((*base + dx * 0.005) * 100.0).round().clamp(0.0, 100.0) / 100.0;
        let target = target.clone();
        self.sync_picker_alpha(&target, alpha);
        let edits = self.alpha_edits(&target, alpha);
        if edits.is_empty() {
            return;
        }
        if let Some(cmds) = self.preview(edits)
            && let Some(Drag::ColorAlpha { pending, .. }) = self.drag.as_mut()
        {
            *pending = Some(cmds);
        }
    }

    /// Opacity percentage: changes on drag, typed on click.
    pub fn alpha_field(&self, r: ColorRef, alpha: f32, cx: &mut Context<Self>) -> AnyElement {
        let target = InlineTarget::ColorAlpha(r.clone());
        // Opacities that differ across a multi-selection: "Mixed" (typing starts empty).
        let mixed = self.color_mixed(&r).1;
        let pct = if mixed {
            String::new()
        } else {
            format!("{:.0}", alpha * 100.0)
        };
        // The opacity of a color in the Inspector, the picker or a script's parameters joins
        // the Tab order (the left panel's brand colors and variables do not).
        if !matches!(r, ColorRef::Brand(_) | ColorRef::Var(_)) {
            self.field_order
                .borrow_mut()
                .push(crate::editor::TabStop::Inline(
                    target.clone(),
                    pct.clone(),
                    12.,
                ));
        }
        if self.inline_edit.as_ref() == Some(&target) {
            return div()
                .w(px(46.))
                .flex_none()
                .child(self.inline_value(target, pct.clone(), pct, true, cx))
                .into_any_element();
        }
        let id = SharedString::from(format!("alpha-{r:?}"));
        div()
            .id(id)
            .flex_none()
            .h(px(24.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(2.))
            .rounded(px(5.))
            .cursor_ew_resize()
            .hover(|s| s.bg(theme::hover()))
            .when(mixed, |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::muted())
                        .child(crate::editor::MIXED),
                )
            })
            .when(!mixed, |d| {
                d.child(
                    theme::num(div())
                        .text_size(px(12.))
                        .text_color(theme::fg())
                        .child(pct),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child("%"),
                )
            })
            .tooltip(theme::tooltip("Opacity: drag, or click and type"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.start_color_alpha(r.clone(), ev.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// Pressed in the square: jump to that point and start dragging.
    pub fn start_color_pick(&mut self, pos: Point<Pixels>) {
        self.drag = Some(Drag::Color {
            area: PickArea::Sv,
            pending: None,
        });
        self.color_pick_move(pos);
    }

    /// While dragging in the square: update the color and preview it. The tracks follow the
    /// pointer themselves (`picker_track_changed`).
    pub fn color_pick_move(&mut self, pos: Point<Pixels>) {
        if !matches!(
            self.drag,
            Some(Drag::Color {
                area: PickArea::Sv,
                ..
            })
        ) {
            return;
        }
        let Some(picker) = self.picker.open.as_mut() else {
            return;
        };
        picker.pick_sv(pos);
        self.preview_pick();
    }

    /// A track moved: previewed while the button is down, one undo step on release
    /// (`mouse_up`). A change with no press (VoiceOver's increment) is a step of its own.
    fn picker_track_changed(&mut self, area: PickArea, value: f32) {
        let Some(picker) = self.picker.open.as_mut() else {
            return;
        };
        picker.set_track(area, value);
        let pressed = matches!(self.drag, Some(Drag::Color { area: a, .. }) if a == area);
        if !pressed {
            self.drag = Some(Drag::Color {
                area,
                pending: None,
            });
        }
        self.preview_pick();
        if !pressed {
            self.mouse_up();
        }
    }

    /// Puts the tracks where the open picker's color is: a typed hex, the opacity field and
    /// another picker move them as well as a drag does. Only a value that differs is written.
    pub(crate) fn sync_picker_sliders(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.picker.open.as_ref() else {
            return;
        };
        for (state, value) in [(&self.picker.hue, p.hsv[0]), (&self.picker.alpha, p.alpha)] {
            if (state.read(cx).value().end() - value).abs() > 1e-4 {
                state.update(cx, |s, cx| s.set_value(value, window, cx));
            }
        }
    }

    /// Previews the open picker's color on what it colors; the release writes it.
    fn preview_pick(&mut self) {
        let Some(picker) = self.picker.open.as_ref() else {
            return;
        };
        let edits = self.color_edits(&picker.target, picker.color());
        if edits.is_empty() {
            return;
        }
        if let Some(cmds) = self.preview(edits)
            && let Some(Drag::Color { pending, .. }) = self.drag.as_mut()
        {
            *pending = Some(cmds);
        }
    }

    /// A track was pressed: the drag its changes preview, written on release.
    fn start_track(&mut self, area: PickArea) {
        self.drag = Some(Drag::Color {
            area,
            pending: None,
        });
    }

    /// The open picker's window (added inside the color row; drawn deferred).
    pub fn color_picker_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.picker.open.as_ref()?;
        let [h, s, v] = p.hsv;
        let sv_cell = p.sv.clone();
        let alpha = p.alpha;
        let hex = p.color().to_string();
        let white = Rgba {
            r: 1.,
            g: 1.,
            b: 1.,
            a: 1.,
        };
        let black = Rgba {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 1.,
        };
        let clear = |c: Rgba| Rgba { a: 0., ..c };
        // Saturation (white to pure hue from left to right) and brightness (to black from top to bottom).
        let sv = div()
            .id("picker-sv")
            .relative()
            .w(px(SV_W))
            .h(px(SV_H))
            .rounded(px(6.))
            .overflow_hidden()
            .cursor_crosshair()
            .bg(hue_color(h))
            .child(div().absolute().size_full().bg(linear_gradient(
                90.,
                linear_color_stop(white, 0.),
                linear_color_stop(clear(white), 1.),
            )))
            .child(div().absolute().size_full().bg(linear_gradient(
                180.,
                linear_color_stop(clear(black), 0.),
                linear_color_stop(black, 1.),
            )))
            .child(
                canvas(
                    move |b, window, _| {
                        sv_cell.set(Some(b));
                        crate::debug_control::mark(window, "color-sv", b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(s))
                    .top(relative(1. - v))
                    .ml(px(-6.))
                    .mt(px(-6.))
                    .size(px(12.))
                    .rounded_full()
                    .border_2()
                    .border_color(theme::thumb())
                    .shadow_sm(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.start_color_pick(ev.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        // The tracks' pictures line up with the slider's run, which starts and ends half a
        // thumb in from the bar's ends (`kit_slider::color_track`).
        let inset = HUE_H / 2.;
        let run = |at: f32| (inset + at * (SV_W - 2. * inset)) / SV_W;
        // Hue: six segments, each a two-stop gradient, red past both ends.
        let stops = [0., 1. / 6., 2. / 6., 3. / 6., 4. / 6., 5. / 6., 1.];
        let hue_track = div()
            .size_full()
            .rounded_full()
            .overflow_hidden()
            .bg(hue_color(0.))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(inset))
                    .right(px(inset))
                    .flex()
                    .children(stops.windows(2).map(|w| {
                        div().flex_1().h_full().bg(linear_gradient(
                            90.,
                            linear_color_stop(hue_color(w[0]), 0.),
                            linear_color_stop(hue_color(w[1] - 0.0001), 1.),
                        ))
                    })),
            )
            .into_any_element();
        let editor = cx.entity().downgrade();
        let hue = crate::kit_slider::color_track(
            &self.picker.hue,
            "Hue",
            "color-hue",
            hue_track,
            Some(hue_color(h)),
            move |_, _, cx| {
                let _ = editor.update(cx, |this, _| this.start_track(PickArea::Hue));
            },
            cx,
        );
        // Opacity: from transparent to full color over a checkerboard pattern.
        let (r, g, b) = hsv_to_rgb([h, s, v]);
        let solid = Rgba { r, g, b, a: 1.0 };
        let alpha_track = div()
            .relative()
            .size_full()
            .rounded_full()
            .overflow_hidden()
            .child(checker(SV_W, HUE_H, HUE_H / 2., HUE_H / 2.))
            .child(
                div()
                    .absolute()
                    .size_full()
                    .rounded_full()
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(Rgba { a: 0.0, ..solid }, run(0.)),
                        linear_color_stop(solid, run(1.)),
                    )),
            )
            .into_any_element();
        let editor = cx.entity().downgrade();
        let alpha_bar = crate::kit_slider::color_track(
            &self.picker.alpha,
            "Opacity",
            "color-alpha",
            alpha_track,
            None,
            move |_, _, cx| {
                let _ = editor.update(cx, |this, _| this.start_track(PickArea::Alpha));
            },
            cx,
        );
        // Hex: typed on click (Enter / clicking outside applies). Opacity is in a separate box.
        let target = InlineTarget::Color(p.target.clone());
        let shown: String = hex
            .trim_start_matches('#')
            .to_uppercase()
            .chars()
            .take(6)
            .collect();
        let alpha_field = self.alpha_field(p.target.clone(), alpha, cx);
        let hex_row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(color_swatch(&hex, 24., 5.))
            .child(div().flex_1().min_w_0().child(self.inline_value(
                target,
                shown.clone(),
                shown,
                true,
                cx,
            )))
            .child(alpha_field);
        // Since the window covers what's below it, the drag is tracked and ended here too.
        let content = div()
            .relative()
            .child(crate::debug_control::target("color-picker"))
            .p(px(4.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                if matches!(
                    this.drag,
                    Some(Drag::Color { .. } | Drag::ColorAlpha { .. })
                ) {
                    this.mouse_move(ev.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseUpEvent, _, cx| {
                    if matches!(
                        this.drag,
                        Some(Drag::Color { .. } | Drag::ColorAlpha { .. })
                    ) {
                        this.mouse_up();
                        cx.notify();
                    }
                }),
            )
            .children(self.paint_type_row(&p.target, cx))
            .child(sv)
            // As wide as the square, which the tracks' pictures are measured for.
            .child(div().w(px(SV_W)).child(hue))
            .child(div().w(px(SV_W)).child(alpha_bar))
            .child(hex_row)
            .into_any_element();
        // Not in a popover as the menus are: it opens below a place the opener measures (the
        // style bar's button stretched down past the selected text), from the keyboard too.
        Some(self.popup_at(
            "color-picker",
            &p.trigger,
            SV_W + 16.,
            vec![content],
            |e| e.picker.open = None,
            cx,
        ))
    }
}

impl Editor {
    /// If a shape paint's color is being edited, a type selector above the picker (like Figma):
    /// switching from solid color to a gradient happens here.
    fn paint_type_row(&self, target: &ColorRef, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ColorRef::Layer(layer, path) = target else {
            return None;
        };
        let parts: Vec<&str> = path.split('.').collect();
        let [list, index, "color"] = parts.as_slice() else {
            return None;
        };
        let list = crate::shape_ui::PaintList::of_key(list)?;
        let i: usize = index.parse().ok()?;
        Some(
            theme::segmented("paint-kind")
                .focus_on_press(&self.focus)
                .w_full()
                .children(motioon_model::PaintKind::NAMES.iter().map(|n| {
                    let (ty, name) = (n.id, n.label);
                    let id = layer.clone();
                    theme::tab(name, ty == "solid")
                        .flex_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.picker.open = None;
                            if ty != "solid" {
                                this.set_paint_type(&id, list, i, ty);
                            }
                            cx.notify();
                        }))
                }))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_picked_as_hue_saturation_and_value_is_the_same_color() {
        for (r, g, b) in [(1., 0., 0.), (0.2, 0.6, 0.9), (0.5, 0.5, 0.5), (0., 0., 0.)] {
            let (r2, g2, b2) = hsv_to_rgb(rgb_to_hsv(r, g, b));
            assert!((r - r2).abs() < 1e-4 && (g - g2).abs() < 1e-4 && (b - b2).abs() < 1e-4);
        }
    }
}
