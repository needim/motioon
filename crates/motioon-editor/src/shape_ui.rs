//! Inspector sections of a shape layer (like Figma): shape-specific fields (corners,
//! smoothing, arc, side / point count, closed path), fill and stroke paint lists
//! (type, color, gradient stops, opacity, visibility) and stroke settings (weight,
//! align, join, caps, dashes, per-side weight, variable width).

use gpui::{
    AnyElement, Context, Hsla, SharedString, Transformation, canvas, div, linear_color_stop,
    linear_gradient, prelude::*, px, radians,
};
use motioon_model::{
    Layer, LayerId, Paint, PaintKind, Shape, ShapeLayer, StrokeAlign, StrokeCap, StrokeJoin, Time,
    WidthProfile, inspect,
};
use serde_json::{Value, json};

use crate::editor::{Edit, Editor, FieldSpec};
use crate::focus::FocusItem as _;
use crate::theme;
use crate::ui::intern;

/// The Inspector's number field (the closure in ui.rs): definition, displayed text, layer.
pub(crate) type FieldFn<'a> =
    &'a dyn Fn(FieldSpec, Shown, &mut Context<Editor>, &Layer) -> AnyElement;

/// A layer's list of paints: its fills or its strokes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaintList {
    Fills,
    Strokes,
}

impl PaintList {
    /// The list's key in the layer ("fills", "strokes"), which its paths start with.
    pub(crate) fn key(self) -> &'static str {
        match self {
            PaintList::Fills => "fills",
            PaintList::Strokes => "strokes",
        }
    }

    /// The list a layer path names by its first segment.
    pub(crate) fn of_key(key: &str) -> Option<Self> {
        [PaintList::Fills, PaintList::Strokes]
            .into_iter()
            .find(|l| l.key() == key)
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            PaintList::Fills => "Fill",
            PaintList::Strokes => "Stroke",
        }
    }

    fn add_label(self) -> &'static str {
        match self {
            PaintList::Fills => "Add fill",
            PaintList::Strokes => "Add stroke",
        }
    }
}

impl std::fmt::Display for PaintList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.key())
    }
}

/// The Inspector's look sections: which of their menus is open, the text animation shown in
/// that menu's preview, and whether the Stroke section shows its advanced settings.
#[derive(Default)]
pub struct ShapeUi {
    pub menu: Option<ShapeMenu>,
    /// The preset shown in the text animation menu's preview (the last one hovered) and when
    /// its loop started.
    anim_preview: Option<(&'static str, std::time::Instant)>,
    stroke_advanced: bool,
}

/// Open shape menu.
#[derive(Clone, Debug, PartialEq)]
pub enum ShapeMenu {
    /// Paint type: list (`fills` / `strokes`) and index.
    Paint(PaintList, usize),
    StartCap,
    EndCap,
    Profile,
    Align,
    /// Background fill type and media selection.
    BgFill,
    BgMedia,
    /// Adding an effect (the Effects section's + button).
    AddEffect,
    /// Choosing the text animation preset (the Text animation section's + button).
    TextAnim,
    /// A text animator's easing (animator index).
    TextAnimEase(usize),
    Blend,
    /// A fill's or stroke's own blend mode (its list and index).
    PaintBlend(PaintList, usize),
    /// The Captions tab: what to transcribe, and in which language.
    CaptionSource,
    CaptionLanguage,
    /// The Captions tab's voiceover: which ElevenLabs voice speaks.
    VoiceoverVoice,
    /// The Sound effects tab: where an effect goes in.
    SfxTarget,
    /// A layer's transition kind: in (true) or out.
    Transition(bool),
}

use crate::editor::Shown;
use crate::presentation::Digits;

fn spec(path: &'static str, step: f64, label: &'static str) -> FieldSpec {
    FieldSpec::new(path, None, step, label)
}

fn ranged(
    path: &'static str,
    step: f64,
    label: &'static str,
    min: f64,
    max: Option<f64>,
) -> FieldSpec {
    FieldSpec {
        min: Some(min),
        max,
        ..spec(path, step, label)
    }
}

/// Row placing two fields side by side.
fn pair(a: AnyElement, b: Option<AnyElement>) -> AnyElement {
    div()
        .w_full()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(div().flex_1().min_w_0().child(a))
        .child(div().flex_1().min_w_0().children(b))
        .into_any_element()
}

/// Small preview of a paint (solid color, or a gradient of the first / last stops).
fn swatch(p: &Paint, t: Time) -> AnyElement {
    let base = div()
        .size(px(16.))
        .flex_none()
        .rounded(px(4.))
        .border_1()
        .border_color(theme::border());
    let stops = p.kind.stops();
    match &p.kind {
        PaintKind::Solid { color } => base
            .bg(theme::doc_color(&color.sample(t)))
            .into_any_element(),
        _ if stops.is_empty() => base.into_any_element(),
        _ => {
            let a: Hsla = theme::doc_color(&stops[0].color.sample(t)).into();
            let b: Hsla = theme::doc_color(&stops[stops.len() - 1].color.sample(t)).into();
            base.bg(linear_gradient(
                90.,
                linear_color_stop(a, 0.),
                linear_color_stop(b, 1.),
            ))
            .into_any_element()
        }
    }
}

/// Two group headers side by side and a small icon button on the right (like the buttons
/// next to the "Corner radius" header in Figma).
pub(crate) fn sub_labels_action(
    a: &'static str,
    b: &'static str,
    action: AnyElement,
) -> AnyElement {
    div()
        .w_full()
        .flex_none()
        .h(px(22.))
        .mb(px(-4.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(11.5))
        .text_color(theme::muted())
        .child(div().flex_1().child(a))
        .child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_between()
                .child(b)
                .child(action),
        )
        .into_any_element()
}

/// Sub-row of a paint (stops, angle): indented on the left.
fn indent(row: AnyElement) -> AnyElement {
    div().w_full().pl(px(14.)).child(row).into_any_element()
}

/// On / off icon button (highlighted background when on).
pub(crate) fn icon_toggle(
    id: impl Into<SharedString>,
    icon: &'static str,
    on: bool,
    tip: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .size(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme::RADIUS))
        .tooltip(theme::tooltip(tip))
        .when(on, |d| d.bg(theme::accent_bg()))
        .when(!on, |d| d.hover(|s| s.bg(theme::hover())))
        .active(|s| s.bg(theme::pressed()))
        .child(theme::icon(icon, 13.).text_color(if on { theme::accent() } else { theme::muted() }))
}

/// Small icon button at the end of a row.
pub(crate) fn mini_btn(
    id: impl Into<SharedString>,
    icon: &'static str,
    tip: &'static str,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .size(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme::RADIUS))
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::pressed()))
        .tooltip(theme::tooltip(tip))
        .child(theme::icon(icon, 13.).text_color(theme::muted()))
}

/// Dropdown trigger: box-styled, content on the left, chevron on the right.
pub(crate) fn dropdown(
    id: impl Into<SharedString>,
    lead: AnyElement,
    label: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    let id = id.into();
    div()
        .id(id.clone())
        .relative()
        .child(crate::debug_control::target(id.to_string()))
        .h(px(32.))
        .w_full()
        .pl(px(10.))
        .pr(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(theme::RADIUS))
        .bg(theme::card())
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::pressed()))
        .text_size(px(12.5))
        .text_color(theme::fg())
        .child(lead)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(label.into()),
        )
        .child(theme::icon("chevron-down", 12.).text_color(theme::muted()))
}

pub(crate) fn check_row(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .group("check-row")
        .h(px(26.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(12.5))
        .text_color(if on { theme::fg() } else { theme::fg2() })
        .child(checkbox(on))
        .child(label.into())
}

/// The box of a checkbox; its edge gets stronger while its row (`group("check-row")`) is
/// hovered.
pub(crate) fn checkbox(on: bool) -> gpui::Div {
    div()
        .size(px(14.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .border_1()
        .map(|d| {
            if on {
                d.border_color(theme::accent())
                    .bg(theme::accent())
                    .child(theme::icon("check", 10.).text_color(theme::on_accent()))
            } else {
                d.border_color(theme::control_border())
                    .group_hover("check-row", |s| s.border_color(theme::muted()))
            }
        })
}

/// Segmented choice (align, join): (value, name) pairs.
pub(crate) fn segments(
    id: &'static str,
    items: &[(&'static str, &'static str)],
    current: &str,
    on_pick: impl Fn(&mut Editor, &'static str) + Clone + 'static,
    cx: &mut Context<Editor>,
) -> AnyElement {
    div()
        .w_full()
        .h(px(32.))
        .p(px(2.))
        .flex()
        .gap(px(2.))
        .rounded(px(theme::RADIUS))
        .bg(theme::card())
        .children(items.iter().map(|(value, label)| {
            let selected = *value == current;
            let pick = on_pick.clone();
            let value: &'static str = value;
            div()
                .id(SharedString::from(format!("{id}-{value}")))
                .relative()
                .child(crate::debug_control::target(format!("{id}:{value}")))
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme::RADIUS - 2.))
                .text_size(px(12.))
                .when(selected, |d| d.bg(theme::raised()).text_color(theme::fg()))
                .when(!selected, |d| {
                    d.text_color(theme::muted())
                        .hover(|s| theme::state_text(s, theme::fg2(), Some(12.), None))
                        .active(|s| {
                            theme::state_text(s, theme::fg(), Some(12.), None).bg(theme::hover())
                        })
                })
                .child(*label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    pick(this, value);
                    cx.notify();
                }))
        }))
        .into_any_element()
}

impl Editor {
    /// Changes a path in a shape layer (as an override in the selected format).
    pub(crate) fn set_shape_value(
        &mut self,
        layer: &LayerId,
        label: &str,
        edits: Vec<(String, Value)>,
    ) {
        let edits: Vec<Edit> = edits
            .into_iter()
            .map(|(path, value)| Edit::set(layer, path, value))
            .collect();
        self.run(label, edits);
    }

    fn shape_json(&self, layer: &LayerId, path: &str) -> Option<Value> {
        let (comp, i) = self.project.find_layer(layer)?;
        inspect::layer_value(&comp.layers[i], path)
    }

    /// Measures a menu's trigger (`Popups::triggers`, under `menu:<menu>`), for a list as wide
    /// as its dropdown (`menu_width`).
    pub(crate) fn menu_anchor(&self, menu: &ShapeMenu) -> AnyElement {
        let map = self.popups.triggers.clone();
        let key = format!("menu:{menu:?}");
        canvas(
            move |b, _, _| {
                map.borrow_mut().insert(key.clone(), b);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// Keeps `shape_menu` in step with the popover of `menu`: opened, it is the open one;
    /// closed, none is (unless another has opened since).
    pub(crate) fn set_shape_menu(
        menu: ShapeMenu,
    ) -> impl Fn(&mut Editor, bool, &mut Context<Editor>) + 'static {
        move |this, open, _| {
            if open {
                this.shape.menu = Some(menu.clone());
            } else if this.shape.menu.as_ref() == Some(&menu) {
                this.shape.menu = None;
            }
        }
    }

    /// One of the shape menus (`ShapeMenu`), opened from `trigger`: `rows` while it is open.
    pub(crate) fn shape_dropdown(
        &self,
        menu: ShapeMenu,
        trigger: impl IntoElement,
        rows: Option<Vec<AnyElement>>,
        width: f32,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Popover {
        let id = format!("shape-menu:{menu:?}");
        self.popup_menu(id, trigger, rows, width, Self::set_shape_menu(menu), cx)
    }

    // -----------------------------------------------------------------------
    // Shape-specific fields
    // -----------------------------------------------------------------------

    /// Header of the shape section: for a path, a point-editing button on its right.
    pub(crate) fn shape_section(
        &self,
        layer: &Layer,
        s: &ShapeLayer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !matches!(s.shape, Shape::Path { .. }) {
            return crate::ui::section("Shape");
        }
        let editing = self.path_edit.as_ref().is_some_and(|e| e.layer == layer.id);
        let id = layer.id.clone();
        crate::ui::section_action(
            "Shape",
            icon_toggle(
                "path-edit",
                "pen-line",
                editing,
                crate::commands::with_keys(
                    if editing {
                        "Finish editing"
                    } else {
                        "Edit points"
                    },
                    &crate::commands::EditSelected,
                    cx,
                ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if editing {
                    this.path_edit = None;
                } else {
                    this.enter_path_edit(&id);
                }
                cx.notify();
            }))
            .into_any_element(),
        )
    }

    pub(crate) fn shape_rows(
        &self,
        layer: &Layer,
        s: &ShapeLayer,
        local: Time,
        field: FieldFn,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use crate::ui::sub_label;
        let num = |path: &str, default: f64| -> f64 {
            inspect::sample_layer_property(layer, path, local)
                .ok()
                .and_then(|v| v.as_f64())
                .unwrap_or(default)
        };
        let f = |spec: FieldSpec, v: f64, cx: &mut Context<Self>| field(spec, v.into(), cx, layer);
        let mut rows = Vec::new();
        let id = layer.id.clone();
        match &s.shape {
            Shape::Rect { corners, .. } => {
                let split = corners.is_some();
                let r = num("shape.radius", 0.0);
                let toggle = icon_toggle(
                    "corners-split",
                    "corners-split",
                    split,
                    if split { "Single radius" } else { "Radius per corner" },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let edits = if split {
                        vec![("shape.corners".to_string(), Value::Null)]
                    } else {
                        vec![(
                            "shape.corners".to_string(),
                            json!({"top_left": r, "top_right": r, "bottom_right": r, "bottom_left": r}),
                        )]
                    };
                    this.set_shape_value(&id, "Corners", edits);
                    cx.notify();
                }))
                .into_any_element();
                let corner = |p: &'static str, label: &'static str, cx: &mut Context<Self>| {
                    f(
                        ranged(p, 0.5, label, 0.0, None).digits(Digits::Fixed(0)),
                        num(p, 0.0),
                        cx,
                    )
                };
                let smoothing = |cx: &mut Context<Self>| {
                    f(
                        ranged("shape.smoothing", 0.005, "Smoothing", 0.0, Some(1.0)),
                        num("shape.smoothing", 0.0),
                        cx,
                    )
                };
                if split {
                    rows.push(sub_labels_action("Corner radius", "", toggle));
                    rows.push(pair(
                        corner("shape.corners.top_left", "Top left", cx),
                        Some(corner("shape.corners.top_right", "Top right", cx)),
                    ));
                    rows.push(pair(
                        corner("shape.corners.bottom_left", "Bottom left", cx),
                        Some(corner("shape.corners.bottom_right", "Bottom right", cx)),
                    ));
                    rows.push(crate::ui::sub_label("Corner smoothing"));
                    rows.push(pair(smoothing(cx), None));
                } else {
                    rows.push(sub_labels_action(
                        "Corner radius",
                        "Corner smoothing",
                        toggle,
                    ));
                    rows.push(pair(
                        corner("shape.radius", "Corner", cx),
                        Some(smoothing(cx)),
                    ));
                }
            }
            Shape::Ellipse { .. } => {
                rows.push(pair(
                    f(
                        spec("shape.start", 0.5, "Arc start").digits(Digits::Fixed(0)),
                        num("shape.start", 0.0),
                        cx,
                    ),
                    Some(f(
                        spec("shape.end", 0.5, "Arc end").digits(Digits::Fixed(0)),
                        num("shape.end", 360.0),
                        cx,
                    )),
                ));
                rows.push(pair(
                    f(
                        ranged("shape.inner", 0.005, "Inner radius", 0.0, Some(1.0)),
                        num("shape.inner", 0.0),
                        cx,
                    ),
                    None,
                ));
            }
            Shape::Polygon { .. } => {
                rows.push(pair(
                    f(
                        ranged(
                            "shape.sides",
                            0.05,
                            "Sides",
                            Shape::SIDES.min,
                            Some(Shape::SIDES.max),
                        )
                        .digits(Digits::Fixed(0)),
                        num("shape.sides", 3.0).round(),
                        cx,
                    ),
                    Some(f(
                        ranged("shape.radius", 0.5, "Corner", 0.0, None).digits(Digits::Fixed(0)),
                        num("shape.radius", 0.0),
                        cx,
                    )),
                ));
            }
            Shape::Star { .. } => {
                rows.push(pair(
                    f(
                        ranged(
                            "shape.points",
                            0.05,
                            "Points",
                            Shape::SIDES.min,
                            Some(Shape::SIDES.max),
                        )
                        .digits(Digits::Fixed(0)),
                        num("shape.points", 5.0).round(),
                        cx,
                    ),
                    Some(f(
                        ranged("shape.inner", 0.005, "Inner ratio", 0.0, Some(1.0)),
                        num("shape.inner", 0.382),
                        cx,
                    )),
                ));
                rows.push(sub_label("Corner radius"));
                rows.push(pair(
                    f(
                        ranged("shape.radius", 0.5, "Corner", 0.0, None).digits(Digits::Fixed(0)),
                        num("shape.radius", 0.0),
                        cx,
                    ),
                    None,
                ));
            }
            Shape::Path { closed, .. } => {
                let closed = *closed;
                rows.push(
                    check_row("path-closed", "Closed path", closed)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_shape_value(
                                &id,
                                if closed { "Open path" } else { "Close path" },
                                vec![("shape.closed".into(), json!(!closed))],
                            );
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                rows.extend(self.point_rows(layer, local, field, cx));
            }
        }
        rows
    }

    /// The point selected while a path's points are edited (a path layer's, or a text's
    /// path): its position and its two handles, each with its keyframe button. This is where
    /// a person starts animating a point; dragging it or a handle on the canvas then moves its
    /// keyframe at the playhead.
    pub(crate) fn point_rows(
        &self,
        layer: &Layer,
        local: Time,
        field: FieldFn,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(i) = self
            .path_edit
            .as_ref()
            .filter(|e| e.layer == layer.id)
            .and_then(|e| e.point)
        else {
            return Vec::new();
        };
        let Some((points, _)) = crate::path_edit::editable_points(layer) else {
            return Vec::new();
        };
        // The point, then its two handles (offsets from it), each a value of its own.
        let mut rows = Vec::new();
        for (key, title, x, y) in [
            ("position", "Point", "Point X", "Point Y"),
            ("handle_in", "Handle in", "Handle in X", "Handle in Y"),
            ("handle_out", "Handle out", "Handle out X", "Handle out Y"),
        ] {
            let path = intern(&format!("{points}.{i}.{key}"));
            let Ok(at) = inspect::sample_layer_property(layer, path, local) else {
                continue;
            };
            let coord = |c: usize| Shown::Value(at.get(c).and_then(Value::as_f64).unwrap_or(0.0));
            let axis = |c: usize, label: &'static str| FieldSpec {
                component: Some(c),
                ..spec(path, 1.0, label).digits(Digits::Fixed(0))
            };
            let heading = if key == "position" {
                intern(&format!("{title} {}", i + 1))
            } else {
                title
            };
            rows.push(crate::ui::sub_label(heading));
            rows.push(pair(
                field(axis(0, x), coord(0), cx, layer),
                Some(field(axis(1, y), coord(1), cx, layer)),
            ));
        }
        rows
    }

    // -----------------------------------------------------------------------
    // Paint lists
    // -----------------------------------------------------------------------

    /// Fill (`fills`) or stroke paints (`strokes`): header and each paint's rows.
    pub(crate) fn paint_rows(
        &self,
        layer: &Layer,
        list: PaintList,
        paints: &[Paint],
        local: Time,
        field: FieldFn,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = layer.id.clone();
        let title = list.title();
        // Like Figma, the first stroke on a closed shape is inside. Text keeps its own default
        // (outside).
        let closed = match &layer.kind {
            motioon_model::LayerKind::Shape(s) => {
                !matches!(s.shape, Shape::Path { closed: false, .. })
            }
            _ => false,
        };
        let add_id = id.clone();
        let add = theme::icon_button(format!("{list}-add"), "plus", list.add_label(), true)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.add_paint(&add_id, list, closed);
                cx.notify();
            }));
        let mut rows = vec![crate::ui::optional_section(
            title,
            add.into_any_element(),
            paints.is_empty(),
        )];
        for (i, p) in paints.iter().enumerate() {
            rows.extend(self.paint_item(layer, list, i, p, local, field, cx));
        }
        rows
    }

    fn add_paint(&mut self, layer: &LayerId, list: PaintList, closed: bool) {
        let mut paints = self
            .shape_json(layer, list.key())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let first = paints.is_empty();
        let color = match list {
            PaintList::Fills => crate::elements_ui::SHAPE_FILL,
            PaintList::Strokes => "#000000",
        };
        paints.push(json!({"type": "solid", "color": color, "opacity": 1.0}));
        let mut edits = vec![(list.to_string(), Value::Array(paints))];
        // Like Figma: on closed shapes the first stroke is inside.
        if list == PaintList::Strokes && first && closed {
            edits.push(("stroke.align".into(), json!("inside")));
        }
        self.set_shape_value(layer, list.add_label(), edits);
    }

    fn edit_paints(
        &mut self,
        layer: &LayerId,
        list: PaintList,
        label: &str,
        f: impl FnOnce(&mut Vec<Value>),
    ) {
        let Some(mut paints) = self
            .shape_json(layer, list.key())
            .and_then(|v| v.as_array().cloned())
        else {
            return;
        };
        f(&mut paints);
        self.set_shape_value(layer, label, vec![(list.to_string(), Value::Array(paints))]);
    }

    /// Changes the paint's type; colors are kept (solid → gradient: color → transparent).
    pub(crate) fn set_paint_type(&mut self, layer: &LayerId, list: PaintList, i: usize, ty: &str) {
        let t = self.time();
        self.edit_paints(layer, list, "Paint type", |paints| {
            let Some(old) = paints.get(i).cloned() else {
                return;
            };
            let Ok(p) = serde_json::from_value::<Paint>(old.clone()) else {
                return;
            };
            let opacity = old.get("opacity").cloned().unwrap_or(json!(1.0));
            let visible = old.get("visible").cloned();
            let blend = old.get("blend").cloned();
            let stops: Vec<Value> = match &p.kind {
                PaintKind::Solid { color } => {
                    let c = color.sample(t);
                    vec![
                        json!({"position": 0.0, "color": c.to_string()}),
                        json!({"position": 1.0, "color": c.with_alpha(0.0).to_string()}),
                    ]
                }
                _ => old
                    .get("stops")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            };
            let mut new = match ty {
                "solid" => {
                    let color = stops
                        .first()
                        .and_then(|s| s.get("color").cloned())
                        .unwrap_or(json!(crate::elements_ui::SHAPE_FILL));
                    json!({"type": "solid", "color": color})
                }
                other => json!({"type": other, "stops": stops}),
            };
            new["opacity"] = opacity;
            if let Some(v) = visible {
                new["visible"] = v;
            }
            if let Some(b) = blend {
                new["blend"] = b;
            }
            paints[i] = new;
        });
    }

    /// Paint box: for a solid color, swatch + hex + opacity (the type also changes in the picker);
    /// for a gradient, type menu + paint opacity with the stops below. Show / hide and remove on the right.
    #[allow(clippy::too_many_arguments)]
    fn paint_item(
        &self,
        layer: &Layer,
        list: PaintList,
        i: usize,
        p: &Paint,
        local: Time,
        field: FieldFn,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = layer.id.clone();
        let visible = p.visible;
        let (eye_id, del_id) = (id.clone(), id.clone());
        let eye = mini_btn(
            format!("{list}-{i}-eye"),
            if visible { "eye" } else { "eye-off" },
            if visible { "Hide" } else { "Show" },
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.set_shape_value(
                &eye_id,
                if visible { "Hide paint" } else { "Show paint" },
                vec![(format!("{list}.{i}.visible"), json!(!visible))],
            );
            cx.notify();
        }));
        let remove = mini_btn(format!("{list}-{i}-remove"), "minus", "Remove").on_click(
            cx.listener(move |this, _, _, cx| {
                let before = this.doc_revision();
                this.edit_paints(&del_id, list, "Remove paint", |paints| {
                    if i < paints.len() {
                        paints.remove(i);
                    }
                });
                this.offer_undo_since(
                    before,
                    match list {
                        PaintList::Fills => "Removed fill",
                        PaintList::Strokes => "Removed stroke",
                    },
                );
                cx.notify();
            }),
        );
        let body = match &p.kind {
            PaintKind::Solid { .. } => {
                let path = format!("{list}.{i}.color");
                let value = inspect::sample_layer_property(layer, &path, local).ok();
                div()
                    .h(px(32.))
                    .pl(px(4.))
                    .pr(px(4.))
                    .flex()
                    .items_center()
                    .rounded(px(theme::RADIUS))
                    .bg(theme::card())
                    .when(!visible, |d| d.opacity(0.5))
                    .child(self.color_content(
                        &crate::color_picker::ColorRef::layer(&layer.id, &path),
                        value,
                        true,
                        cx,
                    ))
                    .into_any_element()
            }
            _ => {
                let trigger =
                    dropdown(format!("{list}-{i}-type"), swatch(p, local), p.kind.label());
                let trigger = self.paint_menu(trigger, &layer.id, list, i, p, cx);
                let opacity_path = intern(&format!("{list}.{i}.opacity"));
                let opacity = field(
                    ranged(opacity_path, 0.005, "Opacity", 0.0, Some(1.0)),
                    inspect::sample_layer_property(layer, opacity_path, local)
                        .ok()
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1.0)
                        .into(),
                    cx,
                    layer,
                );
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(!visible, |d| d.opacity(0.5))
                    .child(div().flex_1().min_w_0().child(trigger))
                    .child(div().w(px(100.)).flex_none().child(opacity))
                    .into_any_element()
            }
        };
        let head = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(div().flex_1().min_w_0().mr(px(4.)).child(body))
            .child(self.paint_blend_button(layer, list, i, p.blend, cx))
            .child(eye)
            .child(remove)
            .into_any_element();
        let mut rows = vec![head];
        if !matches!(p.kind, PaintKind::Solid { .. }) {
            if let PaintKind::Angular { .. } = p.kind {
                let path = intern(&format!("{list}.{i}.angle"));
                rows.push(indent(field(
                    spec(path, 0.5, "Angle").digits(Digits::Fixed(0)),
                    inspect::sample_layer_property(layer, path, local)
                        .ok()
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0)
                        .into(),
                    cx,
                    layer,
                )));
            }
            rows.extend(self.stop_rows(layer, list, i, &p.kind, local, field, cx));
        }
        rows
    }

    /// A fill's or stroke's blend mode (Figma's paint blend): a button lit while the paint is
    /// not normal, opening the same list as the layer's Blend dropdown.
    fn paint_blend_button(
        &self,
        layer: &Layer,
        list: PaintList,
        i: usize,
        current: motioon_model::BlendMode,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let menu = ShapeMenu::PaintBlend(list, i);
        let title = list.title();
        let open = self.shape.menu.as_ref() == Some(&menu);
        let normal = current.is_normal();
        let trigger = div()
            .id(SharedString::from(format!("{list}-{i}-blend")))
            .relative()
            .size(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(theme::RADIUS))
            .hover(|s| s.bg(theme::hover()))
            .active(|s| s.bg(theme::pressed()))
            .when(!normal || open, |d| d.bg(theme::pressed()))
            .tooltip(theme::tooltip(if normal {
                format!(
                    "{title} blend mode: how it mixes with the paints under it and what is under the layer"
                )
            } else {
                format!("{title} blend: {}", current.label())
            }))
            .child(theme::icon("blend", 13.).text_color(if normal {
                theme::muted()
            } else {
                theme::fg()
            }))
            .child(crate::debug_control::target(format!("{list}-{i}-blend")));
        let rows = open.then(|| self.blend_rows(layer, Some((list, i)), current, cx));
        let set_open = Editor::set_shape_menu(menu);
        self.popup_menu_sized(
            format!("{list}-blend-menu-{i}"),
            trigger,
            rows,
            gpui::size(px(200.), px(520.)),
            move |this, open, cx| {
                this.blend_preview = None;
                set_open(this, open, cx);
            },
            cx,
        )
        .into_any_element()
    }

    fn paint_menu(
        &self,
        trigger: impl IntoElement,
        layer: &LayerId,
        list: PaintList,
        i: usize,
        p: &Paint,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Popover {
        let open = self.shape.menu.as_ref() == Some(&ShapeMenu::Paint(list, i));
        let current = p.kind.id();
        let rows = open.then(|| {
            PaintKind::NAMES
                .iter()
                .map(|n| {
                    let id = layer.clone();
                    let (ty, name) = (n.id, n.label);
                    Editor::menu_row(
                        SharedString::from(format!("paint-type-{ty}")),
                        div().size(px(14.)).into_any_element(),
                        name.to_string(),
                        "",
                        ty == current,
                    )
                    .focus_item(&self.focus_items, format!("paint-type-{ty}"), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shape.menu = None;
                        if ty != current {
                            this.set_paint_type(&id, list, i, ty);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
                })
                .collect()
        });
        self.shape_dropdown(ShapeMenu::Paint(list, i), trigger, rows, 190., cx)
    }

    /// Gradient stops (indented): position, color and remove; "Add stop" below.
    #[allow(clippy::too_many_arguments)]
    fn stop_rows(
        &self,
        layer: &Layer,
        list: PaintList,
        i: usize,
        kind: &PaintKind,
        local: Time,
        field: FieldFn,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let stops = kind.stops();
        let mut rows = Vec::new();
        for (j, s) in stops.iter().enumerate() {
            let pos_path = intern(&format!("{list}.{i}.stops.{j}.position"));
            let color_path = format!("{list}.{i}.stops.{j}.color");
            let value = inspect::sample_layer_property(layer, &color_path, local).ok();
            let id = layer.id.clone();
            let removable = stops.len() > 2;
            let color = div()
                .h(px(32.))
                .pl(px(4.))
                .pr(px(4.))
                .flex()
                .items_center()
                .rounded(px(theme::RADIUS))
                .bg(theme::card())
                .child(self.color_content(
                    &crate::color_picker::ColorRef::layer(&layer.id, &color_path),
                    value,
                    true,
                    cx,
                ));
            rows.push(indent(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().w(px(100.)).flex_none().child(field(
                        ranged(pos_path, 0.005, "Position", 0.0, Some(1.0)),
                        s.position.into(),
                        cx,
                        layer,
                    )))
                    .child(div().flex_1().min_w_0().child(color))
                    .child(div().w(px(24.)).flex_none().when(removable, |d| {
                        d.child(
                            mini_btn(
                                format!("{list}-{i}-stop-{j}-remove"),
                                "minus",
                                "Remove stop",
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.edit_paints(&id, list, "Remove stop", |paints| {
                                        if let Some(Value::Array(stops)) =
                                            paints.get_mut(i).and_then(|p| p.get_mut("stops"))
                                        {
                                            stops.remove(j);
                                        }
                                    });
                                    cx.notify();
                                },
                            )),
                        )
                    }))
                    .into_any_element(),
            ));
        }
        let id = layer.id.clone();
        rows.push(indent(
            div()
                .id(SharedString::from(format!("{list}-{i}-stop-add")))
                .h(px(22.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(11.5))
                .text_color(theme::muted())
                .hover(|s| theme::state_text(s, theme::fg2(), Some(11.5), None))
                .child(theme::icon("plus", 11.).text_color(theme::muted()))
                .child("Add stop")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_paints(&id, list, "Add stop", |paints| {
                        if let Some(Value::Array(stops)) =
                            paints.get_mut(i).and_then(|p| p.get_mut("stops"))
                        {
                            // Midway between the last two stops, with the last one's color.
                            let n = stops.len();
                            let pos = |s: &Value| {
                                s.get("position").and_then(Value::as_f64).unwrap_or(0.0)
                            };
                            let at = match n {
                                0 => 0.5,
                                1 => (pos(&stops[0]) + 1.0) / 2.0,
                                _ => (pos(&stops[n - 2]) + pos(&stops[n - 1])) / 2.0,
                            };
                            let color = stops
                                .last()
                                .and_then(|s| s.get("color").cloned())
                                .unwrap_or(json!("#ffffff"));
                            stops.insert(
                                n.saturating_sub(1),
                                json!({"position": at, "color": color}),
                            );
                        }
                    });
                    cx.notify();
                }))
                .into_any_element(),
        ));
        rows
    }

    // -----------------------------------------------------------------------
    // Stroke settings
    // -----------------------------------------------------------------------

    pub(crate) fn stroke_rows(
        &self,
        layer: &Layer,
        s: &ShapeLayer,
        local: Time,
        field: FieldFn,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use crate::ui::{sub_label, sub_labels};
        if s.strokes.is_empty() {
            return Vec::new();
        }
        let num = |path: &str, default: f64| -> f64 {
            inspect::sample_layer_property(layer, path, local)
                .ok()
                .and_then(|v| v.as_f64())
                .unwrap_or(default)
        };
        let st = &s.stroke;
        let id = layer.id.clone();
        let open = matches!(s.shape, Shape::Path { closed: false, .. });
        let is_rect = matches!(s.shape, Shape::Rect { .. });
        let mut rows = Vec::new();

        // Advanced settings (join, dashes, sides, profile) are toggled with a button.
        // When collapsed, a dot on the button if any setting differs from the default: a hidden setting exists.
        let custom = st.join != StrokeJoin::Miter
            || !st.dash.is_empty()
            || st.sides.is_some()
            || st.width_profile != WidthProfile::Uniform
            || !st.width_points.is_empty();
        let advanced = self.shape.stroke_advanced;
        let more = icon_toggle(
            "stroke-more",
            "sliders",
            advanced,
            if custom && !advanced {
                "Stroke settings (modified)"
            } else {
                "Stroke settings"
            },
        )
        .relative()
        .child(crate::debug_control::target("stroke-more"))
        .when(custom && !advanced, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(2.))
                    .right(px(2.))
                    .size(px(6.))
                    .rounded_full()
                    .bg(theme::accent()),
            )
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.shape.stroke_advanced = !this.shape.stroke_advanced;
            cx.notify();
        }));

        let width = field(
            ranged("stroke.width", 0.1, "Weight", 0.0, None).digits(Digits::Upto(1)),
            num("stroke.width", 1.0).into(),
            cx,
            layer,
        );
        if open {
            rows.push(sub_labels_action("Weight", "", more.into_any_element()));
            rows.push(pair(width, None));
        } else {
            let current = match st.align {
                StrokeAlign::Inside => "Inside",
                StrokeAlign::Center => "Center",
                StrokeAlign::Outside => "Outside",
            };
            let align = self
                .align_menu(
                    dropdown("stroke-align", div().into_any_element(), current),
                    &layer.id,
                    st.align,
                    cx,
                )
                .into_any_element();
            if st.sides.is_none() {
                rows.push(sub_labels_action(
                    "Align",
                    "Weight",
                    more.into_any_element(),
                ));
                rows.push(pair(align, Some(width)));
            } else {
                rows.push(sub_labels_action("Align", "", more.into_any_element()));
                rows.push(pair(align, None));
            }
        }

        if open {
            let cap = |which: ShapeMenu, cap: StrokeCap, cx: &mut Context<Self>| {
                let (icon, name) = (crate::presentation::cap_icon(cap), cap.label());
                let flip = which == ShapeMenu::EndCap;
                let lead = theme::icon(icon, 16.)
                    .text_color(theme::fg2())
                    .when(flip, |s| {
                        s.with_transformation(Transformation::rotate(radians(std::f32::consts::PI)))
                    })
                    .into_any_element();
                self.cap_menu(
                    dropdown(if flip { "end-cap" } else { "start-cap" }, lead, name),
                    &layer.id,
                    which,
                    cap,
                    cx,
                )
                .into_any_element()
            };
            rows.push(sub_labels("Start cap", "End cap"));
            rows.push(pair(
                cap(ShapeMenu::StartCap, st.start_cap, cx),
                Some(cap(ShapeMenu::EndCap, st.end_cap, cx)),
            ));
        }

        if !advanced {
            return rows;
        }
        // The advanced rows fade in as the section opens (closing is instant).
        let first_advanced = rows.len();

        let join = match st.join {
            StrokeJoin::Miter => "miter",
            StrokeJoin::Bevel => "bevel",
            StrokeJoin::Round => "round",
        };
        let jid = id.clone();
        rows.push(sub_label("Join"));
        rows.push(segments(
            "stroke-join",
            &[("miter", "Miter"), ("bevel", "Bevel"), ("round", "Round")],
            join,
            move |this, v| {
                this.set_shape_value(&jid, "Join", vec![("stroke.join".into(), json!(v))])
            },
            cx,
        ));

        let dashed = !st.dash.is_empty();
        let w = num("stroke.width", 1.0).max(1.0);
        let did = id.clone();
        rows.push(
            check_row("stroke-dash", "Dashed", dashed)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let value = if dashed {
                        json!([])
                    } else {
                        json!([(w * 3.0).round(), (w * 2.0).round()])
                    };
                    this.set_shape_value(&did, "Dashed", vec![("stroke.dash".into(), value)]);
                    cx.notify();
                }))
                .into_any_element(),
        );
        if dashed {
            let dash = st.dash.clone();
            let d = |k: usize| dash.get(k).copied().unwrap_or(0.0);
            let comp = |c: usize, label: &'static str| FieldSpec {
                component: Some(c),
                ..ranged("stroke.dash", 0.5, label, 0.0, None).digits(Digits::Fixed(0))
            };
            if dash.len() == 2 {
                rows.push(pair(
                    field(comp(0, "Dash"), d(0).into(), cx, layer),
                    Some(field(comp(1, "Gap"), d(1).into(), cx, layer)),
                ));
            }
            rows.push(pair(
                field(
                    spec("stroke.dash_offset", 0.5, "Offset").digits(Digits::Fixed(0)),
                    num("stroke.dash_offset", 0.0).into(),
                    cx,
                    layer,
                ),
                None,
            ));
        }

        if matches!(s.shape, Shape::Path { .. }) {
            rows.push(pair(
                field(
                    ranged("stroke.trim_start", 0.01, "Trim start", 0.0, Some(1.0))
                        .digits(Digits::Fixed(2)),
                    num("stroke.trim_start", 0.0).into(),
                    cx,
                    layer,
                ),
                Some(field(
                    ranged("stroke.trim_end", 0.01, "Trim end", 0.0, Some(1.0))
                        .digits(Digits::Fixed(2)),
                    num("stroke.trim_end", 1.0).into(),
                    cx,
                    layer,
                )),
            ));
        }

        if is_rect {
            let on = st.sides.is_some();
            let sid = id.clone();
            let w = num("stroke.width", 1.0);
            rows.push(
                check_row("stroke-sides", "Weight per side", on)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let value = if on {
                            Value::Null
                        } else {
                            json!({"top": w, "right": w, "bottom": w, "left": w})
                        };
                        this.set_shape_value(
                            &sid,
                            "Side weights",
                            vec![("stroke.sides".into(), value)],
                        );
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            if on {
                let f = |p: &'static str, label: &'static str, cx: &mut Context<Self>| {
                    field(
                        ranged(p, 0.1, label, 0.0, None).digits(Digits::Fixed(0)),
                        num(p, 0.0).into(),
                        cx,
                        layer,
                    )
                };
                rows.push(pair(
                    f("stroke.sides.top", "Top", cx),
                    Some(f("stroke.sides.bottom", "Bottom", cx)),
                ));
                rows.push(pair(
                    f("stroke.sides.left", "Left", cx),
                    Some(f("stroke.sides.right", "Right", cx)),
                ));
            }
        }

        // Variable width: profile menu and a point-editing button next to it.
        if st.sides.is_none() {
            let profile = if st.width_points.is_empty() {
                st.width_profile
            } else {
                WidthProfile::Custom
            };
            let name = profile.label();
            let editing = self.width_edit.as_ref().is_some_and(|e| e.layer == id);
            let wid = id.clone();
            let edit = icon_toggle(
                "width-edit",
                "pen-line",
                editing,
                if editing {
                    "Finish editing"
                } else {
                    "Edit width points on canvas"
                },
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if editing {
                    this.width_edit = None;
                } else {
                    this.enter_width_edit(&wid);
                }
                cx.notify();
            }))
            .into_any_element();
            let count = st.width_points.len();
            let label: SharedString = if count > 0 {
                format!("{name} · {count} points").into()
            } else {
                name.into()
            };
            rows.push(sub_labels_action("Width profile", "", edit));
            let trigger = dropdown(
                "stroke-profile",
                theme::icon("lbl-stroke", 14.)
                    .text_color(theme::muted())
                    .into_any_element(),
                label,
            );
            rows.push(
                self.profile_menu(trigger, &layer.id, profile, cx)
                    .into_any_element(),
            );
        }
        let advanced_rows = rows.split_off(first_advanced);
        rows.extend(
            advanced_rows
                .into_iter()
                .enumerate()
                .map(|(i, row)| theme::reveal(("stroke-advanced", i), div().w_full().child(row))),
        );
        rows
    }

    /// Text outline: alignment and weight, and the join (round / bevel; miter makes spikes on
    /// glyph corners and is not offered).
    pub(crate) fn text_stroke_rows(
        &self,
        layer: &Layer,
        t: &motioon_model::TextLayer,
        local: Time,
        field: FieldFn,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use crate::ui::{sub_label, sub_labels};
        if t.strokes.is_empty() {
            return Vec::new();
        }
        let st = &t.stroke;
        let width_now = inspect::sample_layer_property(layer, "stroke.width", local)
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(2.0);
        let width = field(
            ranged("stroke.width", 0.1, "Weight", 0.0, None).digits(Digits::Upto(1)),
            width_now.into(),
            cx,
            layer,
        );
        let current = match st.align {
            StrokeAlign::Inside => "Inside",
            StrokeAlign::Center => "Center",
            StrokeAlign::Outside => "Outside",
        };
        let align = self
            .align_menu(
                dropdown("stroke-align", div().into_any_element(), current),
                &layer.id,
                st.align,
                cx,
            )
            .into_any_element();
        let join = match st.join {
            StrokeJoin::Bevel => "bevel",
            _ => "round",
        };
        let jid = layer.id.clone();
        vec![
            sub_labels("Align", "Weight"),
            pair(align, Some(width)),
            sub_label("Join"),
            segments(
                "text-stroke-join",
                &[("round", "Round"), ("bevel", "Bevel")],
                join,
                move |this, v| {
                    this.set_shape_value(&jid, "Join", vec![("stroke.join".into(), json!(v))])
                },
                cx,
            ),
        ]
    }

    /// The Text animation section's + button: a menu of presets. A text has one animation, so
    /// picking one replaces the current one (marked in the list).
    pub(crate) fn text_anim_button(
        &self,
        current: &[motioon_model::TextAnimator],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.shape.menu.as_ref() == Some(&ShapeMenu::TextAnim);
        let tip = if current.is_empty() {
            "Add text animation"
        } else {
            "Change text animation"
        };
        let trigger = theme::icon_button("text-anim-add", "plus", tip, true)
            .relative()
            .when(open, |d| d.bg(theme::hover()));
        // The preview starts with the current preset (else the first).
        let start = motioon_model::preset_of(current)
            .map_or(motioon_model::TEXT_PRESETS[0].name, |(p, _)| p.name);
        let set_open = Self::set_shape_menu(ShapeMenu::TextAnim);
        let set_open = move |this: &mut Editor, open: bool, cx: &mut Context<Editor>| {
            if open {
                this.shape.anim_preview = Some((start, std::time::Instant::now()));
            }
            set_open(this, open, cx);
        };
        if !open {
            return self
                .popup_menu("text-anim-menu", trigger, None, 220., set_open, cx)
                .into_any_element();
        }
        let rows = motioon_model::TEXT_PRESETS
            .iter()
            .map(|preset| {
                let name = preset.name;
                let (icon, label) = crate::presentation::text_preset_look(name);
                let selected = preset.matches(current);
                Editor::menu_row(
                    SharedString::from(format!("anim-{name}")),
                    theme::icon(icon, 14.)
                        .text_color(theme::muted())
                        .into_any_element(),
                    label.to_string(),
                    "",
                    selected,
                )
                // Hovering a preset plays it in the preview (from the start).
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered && this.shape.anim_preview.map(|(n, _)| n) != Some(name) {
                        this.shape.anim_preview = Some((name, std::time::Instant::now()));
                        cx.notify();
                    }
                }))
                .focus_item(&self.focus_items, format!("anim-{name}"), cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shape.menu = None;
                    if let Some(p) = motioon_model::text_preset(name) {
                        this.set_text_animators(&format!("Text animation: {label}"), p.animators());
                    }
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect::<Vec<AnyElement>>();
        // The preview on top: the last hovered preset (the current one when the menu opens).
        let shown = self
            .shape
            .anim_preview
            .and_then(|(n, at)| motioon_model::text_preset(n).map(|p| (p, at)))
            .unwrap_or((&motioon_model::TEXT_PRESETS[0], std::time::Instant::now()));
        let mut rows = rows;
        rows.insert(0, text_anim_preview(&shown.0.animators(), shown.1));
        self.popup_menu("text-anim-menu", trigger, Some(rows), 220., set_open, cx)
            .into_any_element()
    }

    /// The Effects section's + button and the effect list that opens below it.
    pub(crate) fn add_effect_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.shape.menu.as_ref() == Some(&ShapeMenu::AddEffect);
        let trigger = theme::icon_button("effect-add", "plus", "Add effect", true)
            .relative()
            .when(open, |d| d.bg(theme::hover()));
        if !open {
            return self
                .shape_dropdown(ShapeMenu::AddEffect, trigger, None, 220., cx)
                .into_any_element();
        }
        let rows = motioon_model::EFFECTS
            .iter()
            .map(|e| {
                let name = e.name.id;
                Editor::menu_row(
                    SharedString::from(format!("fx-add-{name}")),
                    theme::icon(crate::presentation::effect_icon(name), 14.)
                        .text_color(theme::muted())
                        .into_any_element(),
                    e.name.label.to_string(),
                    "",
                    false,
                )
                .focus_item(&self.focus_items, format!("fx-add-{name}"), cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shape.menu = None;
                    this.add_effect(name);
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect::<Vec<AnyElement>>();
        // The project's shaders, under the built-in effects.
        let mut rows = rows;
        if !self.shaders.is_empty() {
            rows.push(
                div()
                    .h(px(1.))
                    .my(px(4.))
                    .bg(theme::border())
                    .into_any_element(),
            );
        }
        for shader in &self.shaders {
            let name = shader.name.clone();
            rows.push(
                Editor::menu_row(
                    SharedString::from(format!("fx-add-shader-{name}")),
                    theme::icon("braces", 14.)
                        .text_color(theme::muted())
                        .into_any_element(),
                    name.clone(),
                    "shader",
                    false,
                )
                .relative()
                .child(crate::debug_control::target(format!(
                    "fx-add-shader:{name}"
                )))
                .focus_item(&self.focus_items, format!("fx-add-shader-{name}"), cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shape.menu = None;
                    this.add_shader_effect(&name);
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        self.shape_dropdown(ShapeMenu::AddEffect, trigger, Some(rows), 220., cx)
            .into_any_element()
    }

    fn align_menu(
        &self,
        trigger: impl IntoElement,
        layer: &LayerId,
        current: StrokeAlign,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Popover {
        let open = self.shape.menu.as_ref() == Some(&ShapeMenu::Align);
        let items = [
            (StrokeAlign::Inside, "inside", "Inside"),
            (StrokeAlign::Center, "center", "Center"),
            (StrokeAlign::Outside, "outside", "Outside"),
        ];
        let rows = open.then(|| {
            items
                .into_iter()
                .map(|(a, value, name)| {
                    let id = layer.clone();
                    Editor::menu_row(
                        SharedString::from(format!("align-{value}")),
                        div().size(px(4.)).into_any_element(),
                        name.to_string(),
                        "",
                        a == current,
                    )
                    .focus_item(&self.focus_items, format!("align-{value}"), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shape.menu = None;
                        this.set_shape_value(
                            &id,
                            "Stroke align",
                            vec![("stroke.align".into(), json!(value))],
                        );
                        cx.notify();
                    }))
                    .into_any_element()
                })
                .collect()
        });
        self.shape_dropdown(ShapeMenu::Align, trigger, rows, 180., cx)
    }

    fn cap_menu(
        &self,
        trigger: impl IntoElement,
        layer: &LayerId,
        which: ShapeMenu,
        current: StrokeCap,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Popover {
        let end = which == ShapeMenu::EndCap;
        let path = if end {
            "stroke.end_cap"
        } else {
            "stroke.start_cap"
        };
        let open = self.shape.menu.as_ref() == Some(&which);
        let mut rows: Vec<AnyElement> = Vec::new();
        for (k, cap) in StrokeCap::ALL.iter().enumerate().filter(|_| open) {
            if k == 3 {
                rows.push(
                    div()
                        .my(px(4.))
                        .mx(px(-4.))
                        .h(px(1.))
                        .bg(theme::divider())
                        .into_any_element(),
                );
            }
            let (value, icon, name) = (cap.id(), crate::presentation::cap_icon(*cap), cap.label());
            let id = layer.clone();
            let lead = theme::icon(icon, 16.)
                .text_color(theme::fg2())
                .when(end, |s| {
                    s.with_transformation(Transformation::rotate(radians(std::f32::consts::PI)))
                })
                .into_any_element();
            rows.push(
                Editor::menu_row(
                    SharedString::from(format!("cap-{value}")),
                    lead,
                    name.to_string(),
                    "",
                    *cap == current,
                )
                .focus_item(&self.focus_items, format!("cap-{value}"), cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shape.menu = None;
                    this.set_shape_value(&id, "Cap", vec![(path.into(), json!(value))]);
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        self.shape_dropdown(which, trigger, open.then_some(rows), 200., cx)
    }

    fn profile_menu(
        &self,
        trigger: impl IntoElement,
        layer: &LayerId,
        current: WidthProfile,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Popover {
        let open = self.shape.menu.as_ref() == Some(&ShapeMenu::Profile);
        let rows = open.then(|| {
            // Custom is not picked: it is what drawing the widths makes.
            WidthProfile::ALL
                .iter()
                .filter(|p| **p != WidthProfile::Custom)
                .map(|p| {
                    let (value, name) = (p.id(), p.label());
                    let id = layer.clone();
                    Editor::menu_row(
                        SharedString::from(format!("profile-{value}")),
                        div().size(px(4.)).into_any_element(),
                        name.to_string(),
                        "",
                        *p == current,
                    )
                    .focus_item(&self.focus_items, format!("profile-{value}"), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shape.menu = None;
                        this.set_shape_value(
                            &id,
                            "Width profile",
                            vec![
                                ("stroke.width_profile".into(), json!(value)),
                                ("stroke.width_points".into(), json!([])),
                            ],
                        );
                        cx.notify();
                    }))
                    .into_any_element()
                })
                .collect()
        });
        self.shape_dropdown(ShapeMenu::Profile, trigger, rows, 220., cx)
    }
}

impl Editor {
    /// Settings of a text layer's animators (Inspector › Text animation): unit, direction,
    /// order, timing, easing and the start state. A heading per animator when there are several.
    pub(crate) fn text_anim_rows(
        &self,
        layer: &Layer,
        animators: &[motioon_model::TextAnimator],
        field: FieldFn,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use crate::ui::sub_label;
        use motioon_model::{TextDirection, TextOrder, TextUnit};
        let mut rows = Vec::new();
        let many = animators.len() > 1;
        for (i, a) in animators.iter().enumerate() {
            let p = |name: &str| intern(&format!("animators.{i}.{name}"));
            if many {
                rows.push(
                    div()
                        .w_full()
                        .flex_none()
                        .mt(px(4.))
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::fg2())
                        .child(format!("Animator {}", i + 1))
                        .into_any_element(),
                );
            }
            let pick = |label: &'static str, path: &'static str| {
                move |this: &mut Editor, value: &'static str| {
                    this.set_layer_field(label, path, json!(value));
                }
            };

            rows.push(sub_label("Animate by"));
            let unit = match a.unit {
                TextUnit::Char => "char",
                TextUnit::Word => "word",
                TextUnit::Line => "line",
            };
            rows.push(segments(
                intern(&format!("ta-unit-{i}")),
                &[("char", "Letter"), ("word", "Word"), ("line", "Line")],
                unit,
                pick("Animate by", p("unit")),
                cx,
            ));

            rows.push(sub_label("Direction"));
            let dir = match a.direction {
                TextDirection::In => "in",
                TextDirection::Out => "out",
            };
            rows.push(segments(
                intern(&format!("ta-dir-{i}")),
                &[("in", "In"), ("out", "Out")],
                dir,
                pick("Direction", p("direction")),
                cx,
            ));

            rows.push(sub_label("Order"));
            let order = match a.order {
                TextOrder::Forward => "forward",
                TextOrder::Backward => "backward",
                TextOrder::Center => "center",
                TextOrder::Random => "random",
            };
            rows.push(segments(
                intern(&format!("ta-order-{i}")),
                &[
                    ("forward", "Forward"),
                    ("backward", "Backward"),
                    ("center", "Center"),
                    ("random", "Random"),
                ],
                order,
                pick("Order", p("order")),
                cx,
            ));

            let ms = |t: Time| Shown::Value(t.as_secs_f64() * 1000.0);
            rows.push(sub_label("Timing"));
            rows.push(pair(
                field(
                    ranged(p("delay"), 5.0, "Delay", 0.0, None),
                    ms(a.delay),
                    cx,
                    layer,
                ),
                Some(field(
                    ranged(p("stagger"), 1.0, "Stagger", 0.0, None),
                    ms(a.stagger),
                    cx,
                    layer,
                )),
            ));
            let ease = dropdown(
                intern(&format!("ta-ease-{i}")),
                crate::easing_ui::mini_curve(a.ease, theme::muted().into(), 14.).into_any_element(),
                crate::easing_ui::ease_name(&a.ease),
            );
            let ease = self
                .text_anim_ease_menu(ease, i, &a.ease, cx)
                .into_any_element();
            rows.push(pair(
                field(
                    ranged(p("duration"), 5.0, "Duration", 1.0, None),
                    ms(a.duration),
                    cx,
                    layer,
                ),
                Some(ease),
            ));

            // Start state (the end state for Out): unset offsets show their neutral value.
            let f = &a.from;
            let neutral = motioon_model::text_anim::UnitState::IDENTITY;
            let pos = f.position.unwrap_or(neutral.offset);
            rows.push(sub_label(match a.direction {
                TextDirection::In => "Start state",
                TextDirection::Out => "End state",
            }));
            rows.push(pair(
                field(
                    ranged(p("from.opacity"), 0.005, "Opacity", 0.0, Some(1.0)),
                    f.opacity.unwrap_or(neutral.opacity).into(),
                    cx,
                    layer,
                ),
                Some(field(
                    ranged(p("from.scale"), 0.005, "Scale", 0.0, None),
                    f.scale.unwrap_or(neutral.scale).into(),
                    cx,
                    layer,
                )),
            ));
            rows.push(pair(
                field(
                    FieldSpec {
                        component: Some(0),
                        ..spec(p("from.position"), 0.5, "Offset X").digits(Digits::Upto(1))
                    },
                    pos.x.into(),
                    cx,
                    layer,
                ),
                Some(field(
                    FieldSpec {
                        component: Some(1),
                        ..spec(p("from.position"), 0.5, "Offset Y").digits(Digits::Upto(1))
                    },
                    pos.y.into(),
                    cx,
                    layer,
                )),
            ));
            rows.push(pair(
                field(
                    spec(p("from.rotation"), 0.5, "Rotation").digits(Digits::Upto(1)),
                    f.rotation.unwrap_or(neutral.rotation).into(),
                    cx,
                    layer,
                ),
                Some(field(
                    ranged(p("from.blur"), 0.25, "Blur", 0.0, Some(100.0)),
                    // In pixels, which no unit of the model says.
                    Shown::Text(format!(
                        "{} px",
                        crate::presentation::number(
                            f.blur.unwrap_or(neutral.blur),
                            Digits::Upto(1)
                        )
                    )),
                    cx,
                    layer,
                )),
            ));
            // A color it starts in (or ends in), turning into its own.
            let colored = f.color.is_some();
            let color_path = p("from.color");
            rows.push(
                check_row(
                    intern(&format!("ta-color-{i}")),
                    match a.direction {
                        TextDirection::In => "Start in a color",
                        TextDirection::Out => "End in a color",
                    },
                    colored,
                )
                .relative()
                .child(crate::debug_control::target(format!("ta-color-{i}")))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let value = if colored {
                        Value::Null
                    } else {
                        json!("#ffd60a")
                    };
                    this.set_layer_field("Animator color", color_path, value);
                    cx.notify();
                }))
                .into_any_element(),
            );
            if let Some(c) = f.color {
                rows.push(
                    div()
                        .w_full()
                        .h(px(32.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(theme::RADIUS))
                        .bg(theme::card())
                        .child(self.color_content(
                            &crate::color_picker::ColorRef::layer(&layer.id, p("from.color")),
                            Some(json!(c)),
                            true,
                            cx,
                        ))
                        .into_any_element(),
                );
            }
        }
        rows
    }

    fn text_anim_ease_menu(
        &self,
        trigger: impl IntoElement,
        index: usize,
        current: &motioon_model::Easing,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Popover {
        let open = self.shape.menu.as_ref() == Some(&ShapeMenu::TextAnimEase(index));
        let current_name = crate::easing_ui::ease_name(current);
        // Grouped under "Curves" and "Springs" headers (macOS menu section titles).
        let header = |title: &'static str, first: bool| {
            div()
                .px(px(8.))
                .pt(px(if first { 4. } else { 8. }))
                .pb(px(2.))
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::muted())
                .child(title)
                .into_any_element()
        };
        let mut last_spring = None;
        let mut rows: Vec<AnyElement> = Vec::new();
        for (k, (name, e)) in crate::easing_ui::ease_choices(current)
            .into_iter()
            .enumerate()
            .filter(|_| open)
        {
            let spring = matches!(e, motioon_model::Easing::Spring { .. });
            if last_spring != Some(spring) {
                rows.push(header(
                    if spring { "Springs" } else { "Curves" },
                    last_spring.is_none(),
                ));
                last_spring = Some(spring);
            }
            rows.push({
                let selected = name == current_name;
                let value = serde_json::to_value(e).expect("serializable");
                Editor::menu_row(
                    SharedString::from(format!("ta-ease-{index}-{k}")),
                    crate::easing_ui::mini_curve(
                        e,
                        if selected {
                            theme::accent().into()
                        } else {
                            theme::muted().into()
                        },
                        16.,
                    )
                    .into_any_element(),
                    name,
                    "",
                    selected,
                )
                .focus_item(&self.focus_items, format!("ta-ease-{index}-{k}"), cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shape.menu = None;
                    this.set_layer_field(
                        "Easing",
                        &format!("animators.{index}.ease"),
                        value.clone(),
                    );
                    cx.notify();
                }))
                .into_any_element()
            });
        }
        self.shape_dropdown(
            ShapeMenu::TextAnimEase(index),
            trigger,
            open.then_some(rows),
            200.,
            cx,
        )
    }
}

/// Sample text of the text animation preview: two lines, so line animations show too.
const PREVIEW_LINES: [&str; 2] = ["Make it", "move"];

/// A live, looping preview of `animators` on a sample text (Inspector › Text animation menu).
/// Opacity, offset and scale per letter, like the renderer; rotation is left out (text in the
/// UI can't rotate). With Reduce motion the end state shows.
fn text_anim_preview(
    animators: &[motioon_model::TextAnimator],
    since: std::time::Instant,
) -> AnyElement {
    use motioon_model::text_anim::{UnitState, unit_state};
    use motioon_model::{TextDirection, TextUnit};
    const SIZE: f32 = 20.;
    // Offsets are in layer pixels (texts are ~60–100 px tall); scaled down for the 20 px sample.
    const OFFSET_SCALE: f64 = 0.3;
    let units = motioon_model::text_anim::TextUnits::of(&PREVIEW_LINES.join("\n"));
    let count = |u: TextUnit| match u {
        TextUnit::Char => units.chars,
        TextUnit::Word => units.words,
        TextUnit::Line => PREVIEW_LINES.len(),
    };
    let end = animators
        .iter()
        .map(|a| a.end(count(a.unit)))
        .max()
        .unwrap_or(Time::ZERO);
    let exit = animators.iter().any(|a| a.direction == TextDirection::Out);
    // Loop: a short pause before (exits) or after (entrances) the animation.
    let pause = Time::from_millis(700);
    let period = (end.0 + pause.0).max(1);
    let local = if theme::reduce_motion() {
        if exit { Time::ZERO } else { end }
    } else {
        let period_ms = (period / Time::from_millis(1).0).max(1);
        let t = Time::from_millis(since.elapsed().as_millis() as i64 % period_ms);
        if exit { Time(t.0 - pause.0 / 2) } else { t }
    };
    let combine = |a: UnitState, b: UnitState| a.combine(b);
    let (mut ci, mut wi) = (0usize, 0usize);
    let line_rows = PREVIEW_LINES.iter().enumerate().map(|(li, line)| {
        let mut glyphs: Vec<AnyElement> = Vec::new();
        for (k, word) in line.split(' ').enumerate() {
            if k > 0 {
                glyphs.push(div().w(px(SIZE * 0.28)).into_any_element());
            }
            for ch in word.chars() {
                let st = combine(
                    combine(
                        unit_state(animators, TextUnit::Char, ci, units.chars, local),
                        unit_state(animators, TextUnit::Word, wi, units.words, local),
                    ),
                    unit_state(animators, TextUnit::Line, li, PREVIEW_LINES.len(), local),
                );
                ci += 1;
                glyphs.push(
                    div()
                        .relative()
                        .left(px((st.offset.x * OFFSET_SCALE) as f32))
                        .top(px((st.offset.y * OFFSET_SCALE) as f32))
                        .opacity(st.opacity.clamp(0.0, 1.0) as f32)
                        .text_size(px(SIZE * st.scale.max(0.0) as f32))
                        .child(ch.to_string())
                        .into_any_element(),
                );
            }
            wi += 1;
        }
        div()
            .h(px(SIZE * 1.25))
            .flex()
            .items_center()
            .justify_center()
            .children(glyphs)
    });
    let rows: Vec<_> = line_rows.collect();
    div()
        .mb(px(4.))
        .h(px(84.))
        .flex()
        .flex_col()
        .justify_center()
        .rounded(px(theme::RADIUS))
        .bg(theme::card())
        .overflow_hidden()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme::fg())
        .children(rows)
        .into_any_element()
}
