//! Composition background: the left panel's Background tab (ready-made colors and gradients with
//! the brand's colors first, the fill, and an image or video from the project); the inspector
//! shows it as one row that opens the tab. The background is not a layer; it fills the canvas on
//! its own in every format.
//!
//! Color fields reuse the layers' ones with a `ColorRef::Background` target, which
//! `color_of` / `set_color_edit` route to composition commands.

use gpui::{
    AnyElement, Context, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px,
};
use motioon_model::{AssetKind, Color, Command, PaintKind, Time, inspect};
use serde_json::{Value, json};

use crate::editor::Editor;
use crate::focus::FocusItem as _;
use crate::shape_ui::ShapeMenu;
use crate::theme;

const PALETTE: [&str; 12] = [
    "#000000", "#0b0b14", "#1f2937", "#6b7280", "#e5e7eb", "#ffffff", "#7c3aed", "#2563eb",
    "#0ea5e9", "#10b981", "#f59e0b", "#ef4444",
];

/// Preset gradients: (name, stop colors, vertical?).
const GRADIENTS: [(&str, [&str; 2], bool); 6] = [
    ("Night", ["#1e1b4b", "#0b0b14"], true),
    ("Purple", ["#7c3aed", "#db2777"], false),
    ("Ocean", ["#0ea5e9", "#1e3a8a"], true),
    ("Sunset", ["#f97316", "#be185d"], false),
    ("Mint", ["#10b981", "#064e3b"], true),
    ("Pastel", ["#fde68a", "#fbcfe8"], false),
];

impl Editor {
    /// The open composition's background, always in full form (`{"fill": ..., "media": ...}`).
    fn bg_json(&self) -> Option<Value> {
        let comp = self.base.composition(&self.comp_id())?;
        let b = &comp.background;
        let mut v = json!({"fill": serde_json::to_value(&b.fill).ok()?});
        if let Some(m) = &b.media {
            v["media"] = serde_json::to_value(m).ok()?;
        }
        Some(v)
    }

    fn bg_set(&mut self, label: &str, value: Value) {
        let cmd = Command::SetCompValue {
            comp: self.comp_id(),
            path: "background".into(),
            value,
        };
        self.run(label, [cmd]);
    }

    fn bg_edit(&mut self, label: &str, f: impl FnOnce(&mut Value)) {
        if let Some(mut v) = self.bg_json() {
            f(&mut v);
            self.bg_set(label, v);
        }
    }

    /// Current value of one of the background's color fields (`fill.color`, `fill.stops.0.color`).
    pub(crate) fn bg_color(&self, path: &str) -> Option<Color> {
        // From the project with display bindings resolved (the brand color if bound to one).
        let comp = self.project.composition(&self.comp_id())?;
        let v = json!({"fill": serde_json::to_value(&comp.background.fill).ok()?});
        let raw = motioon_model::path::get(&v, path)?.clone();
        let p: motioon_model::Property<Color> = serde_json::from_value(raw).ok()?;
        Some(p.sample(self.time()))
    }

    /// Command that sets one of the background's color fields to `hex` (the keyframe at that time if animated).
    pub(crate) fn bg_color_cmd(&self, path: &str, hex: &str) -> Option<Command> {
        let mut v = self.bg_json()?;
        let slot = motioon_model::path::get_mut(&mut v, path)?;
        *slot = inspect::with_value_at(slot, self.time(), Value::String(hex.into()));
        Some(Command::SetCompValue {
            comp: self.comp_id(),
            path: "background".into(),
            value: v,
        })
    }

    fn bg_color_field(
        &self,
        path: &str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let value = self.bg_color(path).map(|c| Value::String(c.to_string()));
        let target = crate::color_picker::ColorRef::Background(path.to_string());
        self.color_field(target, label, value, cx)
    }

    /// A small square of the background's fill: its color, or its gradient's first and last.
    fn bg_swatch(&self, bg: &motioon_model::Background) -> gpui::Div {
        let base = div()
            .size(px(16.))
            .flex_none()
            .rounded(px(4.))
            .border_1()
            .border_color(theme::border());
        let stops = bg.fill.kind.stops();
        match &bg.fill.kind {
            PaintKind::Solid { .. } => base.bg(theme::doc_color(&bg.color_at(self.time()))),
            _ if stops.len() >= 2 => base.bg(linear_gradient(
                90.,
                linear_color_stop(theme::doc_color(&stops[0].color.sample(Time::ZERO)), 0.),
                linear_color_stop(
                    theme::doc_color(&stops[stops.len() - 1].color.sample(Time::ZERO)),
                    1.,
                ),
            )),
            _ => base,
        }
    }

    /// The inspector's Background row while no layer is selected: what the background is,
    /// and a click opens the left panel's Background tab, where it is changed.
    pub fn background_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(comp) = self.base.composition(&self.comp_id()) else {
            return div().into_any_element();
        };
        let bg = &comp.background;
        let what = match (&bg.fill.kind, &bg.media) {
            (_, Some(m)) => self
                .base
                .assets
                .iter()
                .find(|a| a.id == m.asset)
                .map_or(m.asset.to_string(), |a| a.name.clone()),
            (PaintKind::Solid { .. }, None) => bg.color_at(self.time()).to_string(),
            (k, None) => fill_label(k.entry()).to_string(),
        };
        div()
            .id("inspector-background")
            .relative()
            .child(crate::debug_control::target("inspector-background"))
            .w_full()
            .h(px(32.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .hover(|s| s.bg(theme::hover()))
            .cursor_pointer()
            .tooltip(theme::tooltip(crate::commands::with_keys(
                "Change the background in the left panel",
                crate::commands::left_tab_command(crate::editor::LeftTab::Background),
                cx,
            )))
            .child(self.bg_swatch(bg))
            .child(
                div()
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::muted())
                    .child("Background"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(12.5))
                    .text_color(theme::fg())
                    .child(what),
            )
            .child(theme::icon("chevron-right", 14.).text_color(theme::faint()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_left(crate::editor::LeftTab::Background);
                cx.notify();
            }))
            .into_any_element()
    }

    /// The left panel's Background tab: ready-made colors and gradients first, then the fill
    /// itself and an image or video under it.
    pub fn background_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(comp) = self.base.composition(&self.comp_id()) else {
            return div().into_any_element();
        };
        let bg = comp.background.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(crate::ui::sub_label("Presets"));
        rows.push(self.bg_presets(cx));
        rows.push(crate::ui::sub_label("Fill"));

        // Fill type.
        let kind = (bg.fill.kind.id(), fill_label(bg.fill.kind.entry()));
        let open = self.shape.menu.as_ref() == Some(&ShapeMenu::BgFill);
        let swatch = self.bg_swatch(&bg);
        let trigger = crate::shape_ui::dropdown("bg-fill", swatch.into_any_element(), kind.1);
        let menu = open.then(|| self.bg_fill_rows(kind.0, cx));
        rows.push(
            self.shape_dropdown(ShapeMenu::BgFill, trigger, menu, 220., cx)
                .into_any_element(),
        );
        match &bg.fill.kind {
            PaintKind::Solid { .. } => rows.push(self.bg_color_field("fill.color", "Color", cx)),
            k => {
                if let PaintKind::Linear { .. } = k {
                    rows.push(self.bg_direction(cx));
                }
                let n = k.stops().len();
                for j in 0..n {
                    let field = self.bg_color_field(&format!("fill.stops.{j}.color"), "Color", cx);
                    rows.push(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_1().min_w_0().child(field))
                            .when(n > 2, |d| {
                                d.child(
                                    crate::shape_ui::mini_btn(
                                        format!("bg-stop-{j}-remove"),
                                        "minus",
                                        "Remove stop",
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.bg_edit("Remove stop", |v| {
                                                if let Some(Value::Array(s)) =
                                                    v.pointer_mut("/fill/stops")
                                                {
                                                    s.remove(j);
                                                    respace(s);
                                                }
                                            });
                                            cx.notify();
                                        },
                                    )),
                                )
                            })
                            .into_any_element(),
                    );
                }
                rows.push(
                    div()
                        .id("bg-stop-add")
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::muted())
                        .hover(|s| theme::state_text(s, theme::fg2(), Some(theme::TEXT_XS), None))
                        .child(theme::icon("plus", 12.).text_color(theme::muted()))
                        .child("Add color")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.bg_edit("Add color", |v| {
                                if let Some(Value::Array(s)) = v.pointer_mut("/fill/stops") {
                                    let c = s
                                        .last()
                                        .and_then(|x| x.get("color").cloned())
                                        .unwrap_or(json!("#ffffff"));
                                    s.push(json!({"position": 1.0, "color": c}));
                                    respace(s);
                                }
                            });
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }

        // Image / video: a part of the same background, under its fill.
        rows.push(crate::ui::sub_label("Image or video"));
        match &bg.media {
            None => {
                let open = self.shape.menu.as_ref() == Some(&ShapeMenu::BgMedia);
                let trigger = crate::shape_ui::dropdown(
                    "bg-media",
                    theme::icon("image", 14.)
                        .text_color(theme::muted())
                        .into_any_element(),
                    "Choose image or video",
                );
                let menu = open.then(|| self.bg_media_rows(cx));
                rows.push(
                    self.shape_dropdown(ShapeMenu::BgMedia, trigger, menu, 240., cx)
                        .into_any_element(),
                );
            }
            Some(m) => {
                let asset = self.base.assets.iter().find(|a| a.id == m.asset);
                let name = asset.map_or(m.asset.to_string(), |a| a.name.clone());
                let is_video = asset.is_some_and(|a| a.kind == AssetKind::Video);
                rows.push(
                    div()
                        .w_full()
                        .h(px(32.))
                        .pl(px(10.))
                        .pr(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(theme::RADIUS))
                        .bg(theme::card())
                        .text_size(px(12.5))
                        .child(
                            theme::icon(if is_video { "film" } else { "image" }, 14.)
                                .text_color(theme::muted()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(theme::fg())
                                .child(name),
                        )
                        .child(
                            crate::shape_ui::mini_btn("bg-media-remove", "minus", "Remove media")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.bg_edit("Remove background media", |v| {
                                        if let Some(o) = v.as_object_mut() {
                                            o.remove("media");
                                        }
                                    });
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                );
                let fit = if m.fit == motioon_model::Fit::Contain {
                    "contain"
                } else {
                    "cover"
                };
                rows.push(self.bg_segments(
                    "bg-fit",
                    &[("cover", "Fill"), ("contain", "Fit")],
                    fit,
                    |v, s| v["media"]["fit"] = json!(s),
                    "Fit mode",
                    cx,
                ));
                if m.fit == motioon_model::Fit::Contain {
                    let on = m.blur_fill;
                    rows.push(
                        crate::shape_ui::check_row("bg-blur", "Blur-fill empty space", on)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.bg_edit("Blur fill", |v| v["media"]["blur_fill"] = json!(!on));
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                let dim = match m.dim.sample(self.time()) {
                    d if d <= 0.05 => "0",
                    d if d <= 0.3 => "0.2",
                    d if d <= 0.5 => "0.4",
                    _ => "0.6",
                };
                rows.push(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::muted())
                        .child("Dim")
                        .into_any_element(),
                );
                rows.push(self.bg_segments(
                    "bg-dim",
                    &[
                        ("0", "None"),
                        ("0.2", "20%"),
                        ("0.4", "40%"),
                        ("0.6", "60%"),
                    ],
                    dim,
                    |v, s| v["media"]["dim"] = json!(s.parse::<f64>().unwrap_or(0.0)),
                    "Dim",
                    cx,
                ));
                if is_video {
                    let on = !matches!(m.volume, motioon_model::Property::Static(v) if v <= 0.0);
                    rows.push(self.bg_segments(
                        "bg-sound",
                        &[("0", "Muted"), ("1", "Sound on")],
                        if on { "1" } else { "0" },
                        |v, s| v["media"]["volume"] = json!(s.parse::<f64>().unwrap_or(0.0)),
                        "Video audio",
                        cx,
                    ));
                }
            }
        }
        div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(rows)
            .into_any_element()
    }

    fn bg_segments(
        &self,
        id: &'static str,
        items: &[(&'static str, &'static str)],
        current: &str,
        apply: fn(&mut Value, &str),
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        crate::shape_ui::segments(
            id,
            items,
            current,
            move |this, value| this.bg_edit(label, |v| apply(v, value)),
            cx,
        )
    }

    /// Direction of the linear gradient (start → end).
    fn bg_direction(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self
            .bg_json()
            .and_then(|v| {
                let s = v.pointer("/fill/start")?.clone();
                let e = v.pointer("/fill/end")?.clone();
                Some(match (s, e) {
                    (s, e) if s == json!([0.5, 0.0]) && e == json!([0.5, 1.0]) => "down",
                    (s, e) if s == json!([0.0, 0.5]) && e == json!([1.0, 0.5]) => "right",
                    (s, e) if s == json!([0.0, 0.0]) && e == json!([1.0, 1.0]) => "diag",
                    (s, e) if s == json!([0.0, 1.0]) && e == json!([1.0, 0.0]) => "up",
                    _ => "",
                })
            })
            .unwrap_or("");
        crate::shape_ui::segments(
            "bg-dir",
            &[("down", "↓"), ("right", "→"), ("diag", "↘"), ("up", "↗")],
            current,
            |this, d| {
                let (s, e) = match d {
                    "down" => ([0.5, 0.0], [0.5, 1.0]),
                    "right" => ([0.0, 0.5], [1.0, 0.5]),
                    "diag" => ([0.0, 0.0], [1.0, 1.0]),
                    _ => ([0.0, 1.0], [1.0, 0.0]),
                };
                this.bg_edit("Gradient direction", |v| {
                    v["fill"]["start"] = json!(s);
                    v["fill"]["end"] = json!(e);
                });
            },
            cx,
        )
    }

    fn bg_fill_rows(&self, current: &'static str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        PaintKind::NAMES
            .iter()
            .map(|n| {
                let (ty, name) = (n.id, fill_label(n));
                Editor::menu_row(
                    SharedString::from(format!("bg-fill-{ty}")),
                    div().size(px(4.)).into_any_element(),
                    name.to_string(),
                    "",
                    ty == current,
                )
                .focus_item(&self.focus_items, format!("bg-fill-{ty}"), cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shape.menu = None;
                    if ty != current {
                        let t = this.time();
                        this.bg_edit("Background fill", |v| {
                            let paint: motioon_model::Paint =
                                serde_json::from_value(v["fill"].clone()).unwrap_or_else(|_| motioon_model::Paint::solid(Color::BLACK));
                            let c = match &paint.kind {
                                PaintKind::Solid { color } => color.sample(t),
                                k => k.stops().first().map_or(Color::BLACK, |s| s.color.sample(t)),
                            };
                            let stops = match &paint.kind {
                                PaintKind::Solid { .. } => json!([
                                    {"position": 0.0, "color": c.to_string()},
                                    {"position": 1.0, "color": "#000000"}
                                ]),
                                _ => v["fill"]["stops"].clone(),
                            };
                            v["fill"] = match ty {
                                "solid" => json!({"type": "solid", "color": c.to_string()}),
                                "linear" => json!({"type": "linear", "start": [0.5, 0.0], "end": [0.5, 1.0], "stops": stops}),
                                other => json!({"type": other, "stops": stops}),
                            };
                        });
                    }
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect()
    }

    fn visual_assets(&self) -> Vec<(motioon_model::AssetId, String, bool)> {
        self.base
            .assets
            .iter()
            .filter(|a| matches!(a.kind, AssetKind::Image | AssetKind::Video))
            .map(|a| (a.id.clone(), a.name.clone(), a.kind == AssetKind::Video))
            .collect()
    }

    fn set_bg_media(&mut self, asset: &motioon_model::AssetId) {
        let id = asset.to_string();
        self.bg_edit("Background media", |v| {
            let keep = v.get("media").cloned().unwrap_or(json!({}));
            let mut m =
                json!({"asset": id, "fit": keep.get("fit").cloned().unwrap_or(json!("cover"))});
            for k in ["blur_fill", "dim"] {
                if let Some(x) = keep.get(k) {
                    m[k] = x.clone();
                }
            }
            v["media"] = m;
        });
    }

    fn bg_media_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let assets = self.visual_assets();
        if assets.is_empty() {
            vec![
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::muted())
                    .child("No images or videos in the project. Add some from the Media tab or by dragging them onto the window.")
                    .into_any_element(),
            ]
        } else {
            assets
                .into_iter()
                .map(|(id, name, video)| {
                    Editor::menu_row(
                        SharedString::from(format!("bg-asset-{id}")),
                        theme::icon(if video { "film" } else { "image" }, 13.)
                            .text_color(theme::muted())
                            .into_any_element(),
                        name,
                        "",
                        false,
                    )
                    .focus_item(&self.focus_items, format!("bg-asset-{id}"), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shape.menu = None;
                        this.set_bg_media(&id);
                        cx.notify();
                    }))
                    .into_any_element()
                })
                .collect()
        }
    }

    /// Ready-made backgrounds, one click each: the brand colors (bound, so the background
    /// follows the brand), a palette and a few gradients, as compact swatches.
    fn bg_presets(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self
            .base
            .composition(&self.comp_id())
            .map(|c| c.background.clone())
            .unwrap_or_default();
        let current_solid = current.solid().and_then(|c| match c {
            motioon_model::Property::Static(c) => Some(c.to_string()),
            _ => None,
        });
        let swatch = |id: SharedString, selected: bool, tip: String| {
            div()
                .relative()
                .child(crate::debug_control::target(id.to_string()))
                .id(id)
                .h(px(22.))
                .rounded(px(theme::RADIUS))
                .border_1()
                .border_color(if selected {
                    theme::accent()
                } else {
                    theme::border()
                })
                .when(selected, |d| d.border_2())
                .cursor_pointer()
                .tooltip(theme::tooltip(tip))
        };
        let mut colors: Vec<AnyElement> = Vec::new();
        for c in &self.base.effective_brand(&self.inherited).colors {
            let selected =
                current.solid() == Some(&motioon_model::Property::Bound { var: c.var_id() });
            let var = c.var_id();
            colors.push(
                swatch(
                    SharedString::from(format!("bg-brand-{}", c.id)),
                    selected,
                    format!("Brand color: {}", c.id),
                )
                .bg(theme::hex_color(&c.value.to_string()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.bg_set("Background color", json!({"var": var}));
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        for (i, hex) in PALETTE.iter().enumerate() {
            colors.push(
                swatch(
                    SharedString::from(format!("bg-color-{i}")),
                    current_solid.as_deref() == Some(*hex),
                    hex.to_string(),
                )
                .bg(theme::hex_color(hex))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.bg_set("Background color", json!(hex));
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        let gradients: Vec<AnyElement> = GRADIENTS
            .iter()
            .enumerate()
            .map(|(i, (name, [a, b], vertical))| {
                let (a, b, vertical) = (a.to_string(), b.to_string(), *vertical);
                swatch(
                    SharedString::from(format!("bg-grad-{i}")),
                    false,
                    format!("{name} gradient"),
                )
                .bg(linear_gradient(
                    if vertical { 180. } else { 135. },
                    linear_color_stop(theme::hex_color(&a), 0.),
                    linear_color_stop(theme::hex_color(&b), 1.),
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (s, e) = if vertical {
                        ([0.5, 0.0], [0.5, 1.0])
                    } else {
                        ([0.0, 0.0], [1.0, 1.0])
                    };
                    this.bg_set(
                        "Background gradient",
                        json!({"fill": {"type": "linear", "start": s, "end": e, "stops": [
                            {"position": 0.0, "color": a}, {"position": 1.0, "color": b}
                        ]}}),
                    );
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().grid().grid_cols(8).gap(px(4.)).children(colors))
            .child(div().grid().grid_cols(6).gap(px(4.)).children(gradients))
            .into_any_element()
    }
}

/// Spreads the stops at equal intervals.
fn respace(stops: &mut [Value]) {
    let n = stops.len();
    for (i, s) in stops.iter_mut().enumerate() {
        s["position"] = json!(if n > 1 {
            i as f64 / (n - 1) as f64
        } else {
            0.0
        });
    }
}

/// A background fill's name: a gradient says it is one ("Linear gradient").
fn fill_label(n: &motioon_model::Name) -> String {
    if n.id == "solid" {
        n.label.to_string()
    } else {
        format!("{} gradient", n.label)
    }
}
