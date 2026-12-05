//! The "Elements" tab in the left panel: text and shapes (rectangle, ellipse, line, arrow,
//! polygon, star). The clicked element is added at the center of the canvas as a new layer
//! starting at the playhead and selected (a single undo step). Sizes are relative to the
//! format's short side; line and text color is chosen light or dark based on the background.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use motioon_model::LockExt as _;
use motioon_model::{Color, Command, Layer, LayerKind, Time};
use serde_json::{Value, json};

use crate::editor::Editor;
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Element {
    Text,
    Rect,
    Ellipse,
    Line,
    Arrow,
    Polygon,
    Star,
}

impl Element {
    pub fn label(self) -> &'static str {
        match self {
            Element::Text => "Text",
            Element::Rect => "Rectangle",
            Element::Ellipse => "Ellipse",
            Element::Line => "Line",
            Element::Arrow => "Arrow",
            Element::Polygon => "Polygon",
            Element::Star => "Star",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Element::Text => "type",
            Element::Rect => "square",
            Element::Ellipse => "circle",
            Element::Line => "el-line",
            Element::Arrow => "el-arrow",
            Element::Polygon => "triangle",
            Element::Star => "star",
        }
    }

    /// Root of the layer id.
    fn id(self) -> &'static str {
        match self {
            Element::Text => "text",
            Element::Rect => "rect",
            Element::Ellipse => "ellipse",
            Element::Line => "line",
            Element::Arrow => "arrow",
            Element::Polygon => "polygon",
            Element::Star => "star",
        }
    }
}

/// What a tile of the Elements tab, a row of the palette's "Add" or a tool key picks: an
/// element added as a layer, or the pen, which draws a path on the canvas.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Add(Element),
    Pen,
}

impl Tool {
    pub const ALL: [Tool; 8] = [
        Tool::Add(Element::Text),
        Tool::Add(Element::Rect),
        Tool::Add(Element::Ellipse),
        Tool::Add(Element::Line),
        Tool::Add(Element::Arrow),
        Tool::Add(Element::Polygon),
        Tool::Add(Element::Star),
        Tool::Pen,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Add(el) => el.label(),
            Tool::Pen => "Pen",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Tool::Add(el) => el.icon(),
            Tool::Pen => "pen-line",
        }
    }

    /// The tile's id in the Elements tab.
    fn tile_id(self) -> &'static str {
        match self {
            Tool::Add(el) => el.id(),
            Tool::Pen => "path",
        }
    }

    /// What the tool does, with its key when it has one.
    fn tooltip(self, cx: &gpui::App) -> String {
        let what = match self {
            Tool::Add(el) => format!("Add {}", el.label()),
            Tool::Pen => "Draw path with pen".to_string(),
        };
        match crate::commands::tool_command(self) {
            Some(c) => crate::commands::with_keys(&what, &*c.action(), cx),
            None => what,
        }
    }
}

/// Figma's default shape fill: a new shape's, and a new fill's.
pub(crate) const SHAPE_FILL: &str = "#d9d9d9";

/// The element's layer content (JSON; including `kind`). `m` is the format's short side,
/// `ink` the color that reads well on the background.
fn content(el: Element, m: f64, ink: &str, brand_font: Option<&str>) -> Value {
    let r = |v: f64| v.round();
    let shape = |shape: Value| json!({"kind": "shape", "shape": shape, "fills": [SHAPE_FILL]});
    let line = |end_cap: &str| {
        json!({
            "kind": "shape",
            "shape": {"type": "path", "points": [{"position": [0, 0]}, {"position": [r(m * 0.4), 0]}]},
            "strokes": [ink],
            "stroke": {"width": r(m * 0.006).max(2.0), "end_cap": end_cap}
        })
    };
    match el {
        Element::Text => {
            let mut t = json!({
                "kind": "text",
                "text": "Text",
                "size": r(m * 0.08),
                "color": ink,
                "align": "center"
            });
            if let Some(id) = brand_font {
                t["font"] = json!({"brand": id});
            }
            t
        }
        Element::Rect => shape(json!({"type": "rect", "size": [r(m * 0.4), r(m * 0.28)]})),
        Element::Ellipse => shape(json!({"type": "ellipse", "size": [r(m * 0.3), r(m * 0.3)]})),
        Element::Polygon => {
            shape(json!({"type": "polygon", "size": [r(m * 0.3), r(m * 0.3)], "sides": 3}))
        }
        Element::Star => {
            shape(json!({"type": "star", "size": [r(m * 0.3), r(m * 0.3)], "points": 5}))
        }
        Element::Line => line("none"),
        Element::Arrow => line("line_arrow"),
    }
}

impl Editor {
    /// Line / text color that reads on the open composition's background: dark if light, white if dark.
    pub(crate) fn ink_color(&self) -> &'static str {
        let Some(comp) = self.base.composition(&self.comp_id()) else {
            return "#ffffff";
        };
        // White on an image / video background (light text is usually placed on top).
        if comp.background.media.is_some() {
            return "#ffffff";
        }
        let bg = comp.background.color_at(Time::ZERO);
        let (dark, light) = (Color::from_rgb(0x1e1e1e), Color::WHITE);
        if bg.a > 0.5 && bg.legible(dark, light) == dark {
            "#1e1e1e"
        } else {
            "#ffffff"
        }
    }

    /// Adds the element as a new layer at the playhead, centered on the canvas, and selects it.
    pub fn add_element(&mut self, el: Element) {
        self.canvas_keys = true;
        let format = self.format().clone();
        let (w, h) = (format.width as f64, format.height as f64);
        let m = w.min(h);
        let comp_id = self.comp_id();
        let ink = self.ink_color();
        let brand = self.base.effective_brand(&self.inherited);
        let brand_font = brand
            .role_font(motioon_model::FontRole::Heading)
            .map(|f| f.id.clone());
        let kind: LayerKind =
            match serde_json::from_value(content(el, m, ink, brand_font.as_deref())) {
                Ok(k) => k,
                Err(e) => {
                    self.notify_error(format!("Couldn't add {}: {e}", el.label()));
                    return;
                }
            };
        let mut layer = Layer::new(el.label(), kind);
        let id = self.base.unique_layer_id(el.id());
        layer.id = id.as_str().into();
        layer.transform.position = motioon_model::Vec2::new(w / 2.0, h / 2.0).into();
        let t = self.time();
        if t < Time::from_secs_f64(self.duration()) {
            layer.start = t;
        }
        let new_id = layer.id.clone();
        let add = Command::AddLayer {
            comp: comp_id,
            index: None,
            overrides: Vec::new(),
            layer: Box::new(layer),
        };
        if self.run(format!("Add {}", el.label()), [add]) {
            self.select_only(new_id);
        }
    }

    /// Where a piece goes in: the playhead, or the start when the playhead is at the end.
    fn insert_at(&self) -> Time {
        if self.time() < Time::from_secs_f64(self.duration()) {
            self.time()
        } else {
            Time::ZERO
        }
    }

    /// Puts a copy of library component `id` into the open composition at the playhead, as a
    /// precomp of its own composition (one undo step), and selects it.
    pub fn use_library_component(&mut self, id: &str) {
        let comp = self.comp_id();
        match motioon_model::library::insert(&self.base, id, &comp, self.insert_at()) {
            Ok((commands, layer)) => {
                let name = motioon_model::library::component(id).map_or(id, |c| c.name);
                if self.run(format!("Use {name}"), commands) {
                    self.select_only(layer);
                }
            }
            Err(e) => self.notify_error(e),
        }
    }

    /// Puts workspace component `id` into the open composition at the playhead, live (as
    /// `use_component` does), and selects it.
    pub fn use_workspace_component(&mut self, id: &str) {
        let found = {
            let session = self.session.locked();
            session.workspace().and_then(|ws| {
                ws.workspace()
                    .components
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| (c.clone(), ws.dir().to_path_buf()))
            })
        };
        let Some((component, workspace)) = found else {
            self.notify_error(format!("Component: '{id}' is no longer in the workspace"));
            return;
        };
        let bundle = self.bundle_dir().unwrap_or_default();
        let comp = self.comp_id();
        match motioon_model::workspace::use_component(
            &self.base,
            &self.inherited,
            &component,
            (&workspace, &bundle),
            &comp,
            self.insert_at(),
        ) {
            Ok(used) => {
                let name = if component.name.is_empty() {
                    component.id.clone()
                } else {
                    component.name.clone()
                };
                if self.run(format!("Use {name}"), used.commands) {
                    self.select_only(used.layer);
                }
            }
            Err(e) => self.notify_error(format!("Component: {e}")),
        }
    }

    /// The components: the app library's (a frame of each and its name) and the workspace's
    /// (a row each); a click puts one in at the playhead.
    fn component_gallery(&self, cx: &mut Context<Self>) -> AnyElement {
        let library = div().grid().grid_cols(2).gap(px(8.)).children(
            motioon_model::library::COMPONENTS.iter().map(|c| {
                let id = c.id;
                div()
                .id(SharedString::from(format!("component-{id}")))
                .relative()
                .child(crate::debug_control::target(format!("component:{id}")))
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(6.))
                .rounded(px(theme::RADIUS_LG))
                .bg(theme::card())
                .border_1()
                .border_color(theme::border())
                .hover(|s| s.bg(theme::hover()))
                // What it is, and what putting it in does (the panel says it nowhere else).
                .tooltip(theme::tooltip(crate::ui::intern(&format!(
                    "{}. Goes in at the playhead as a copy: double-click it to change its layers",
                    c.about.trim_end_matches('.')
                ))))
                .child(
                    gpui::img(gpui::ImageSource::Resource(gpui::Resource::Embedded(
                        SharedString::from(format!("components/{id}.png")),
                    )))
                    .w_full()
                    .h(px(110.))
                    .object_fit(gpui::ObjectFit::Contain)
                    .rounded(px(theme::RADIUS)),
                )
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::fg2())
                        .child(c.name),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.use_library_component(id);
                    cx.notify();
                }))
            }),
        );
        let workspace: Vec<(String, String, String)> = self
            .session
            .locked()
            .workspace()
            .map(|ws| {
                ws.workspace()
                    .components
                    .iter()
                    .map(|c| {
                        let name = if c.name.is_empty() {
                            c.id.clone()
                        } else {
                            c.name.clone()
                        };
                        (c.id.clone(), name, c.about.clone())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let rows = workspace.into_iter().map(|(id, name, about)| {
            let tip = if about.trim().is_empty() {
                "The workspace's. Goes in at the playhead, live: it follows the component when that changes".to_string()
            } else {
                format!(
                    "{}. Goes in at the playhead, live: it follows the component when that changes",
                    about.trim().trim_end_matches('.')
                )
            };
            let target = format!("component:{id}");
            div()
                .id(SharedString::from(format!("workspace-component-{id}")))
                .relative()
                .child(crate::debug_control::target(target))
                .h(px(32.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(theme::RADIUS))
                .bg(theme::card())
                .hover(|s| s.bg(theme::hover()))
                .tooltip(theme::tooltip(tip))
                .child(theme::icon("tab-components", 14.).text_color(theme::muted()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.5))
                        .text_color(theme::fg())
                        .child(name),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.use_workspace_component(&id);
                    cx.notify();
                }))
                .into_any_element()
        });
        let rows: Vec<AnyElement> = rows.collect();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(!rows.is_empty(), |d| {
                d.child(crate::ui::sub_label("This workspace"))
                    .children(rows)
                    .child(crate::ui::sub_label("Library"))
            })
            .child(library)
            .into_any_element()
    }

    /// The library's generators (an animated chart, a process flow…): each puts its layers
    /// in from a script the project keeps, its parameters editable in Project.
    fn generator_chips(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .grid()
            .grid_cols(2)
            .gap(px(6.))
            .children(motioon_model::generators::RECIPES.iter().map(|r| {
                let (id, name, about) = (r.id, r.title, r.about);
                div()
                    .id(SharedString::from(format!("generator-{id}")))
                    .relative()
                    .child(crate::debug_control::target(format!("generator:{id}")))
                    .min_w_0()
                    .h(px(32.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(theme::RADIUS))
                    .bg(theme::card())
                    .hover(|d| d.bg(theme::hover()))
                    .tooltip(theme::tooltip(about))
                    .child(
                        theme::icon("wand-sparkles", 13.)
                            .flex_none()
                            .text_color(theme::muted()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::fg2())
                            .child(name),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.add_library_generator(id);
                        cx.notify();
                    }))
            }))
            .into_any_element()
    }

    pub fn elements_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let tile = |tool: Tool, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(format!("element-{}", tool.tile_id())))
                .h(px(60.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .rounded(px(theme::RADIUS))
                .bg(theme::card())
                .hover(|s| s.bg(theme::hover()))
                .tooltip(theme::tooltip(tool.tooltip(cx)))
                .child(theme::icon(tool.icon(), 18.).text_color(theme::fg2()))
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::fg2())
                        .child(tool.label()),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    match tool {
                        Tool::Add(el) => this.add_element(el),
                        Tool::Pen => this.start_pen(),
                    }
                    cx.notify();
                }))
                .into_any_element()
        };
        // Text and shapes in one grid (no lone tile on a row of its own), then the library's
        // generators and the components: what each does is in its tooltip, not in paragraphs.
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(crate::ui::section_plain("Text and shapes"))
            .child(
                div()
                    .grid()
                    .grid_cols(4)
                    .gap(px(6.))
                    .children(Tool::ALL.iter().map(|el| tile(*el, cx))),
            )
            .child(crate::ui::section("Generators"))
            .child(self.generator_chips(cx))
            .child(crate::ui::section("Components"))
            .child(self.component_gallery(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_element_builds_a_valid_layer() {
        for el in Tool::ALL.into_iter().filter_map(|t| match t {
            Tool::Add(el) => Some(el),
            Tool::Pen => None,
        }) {
            let kind: LayerKind =
                serde_json::from_value(content(el, 1080.0, "#ffffff", Some("heading")))
                    .unwrap_or_else(|e| panic!("{el:?}: {e}"));
            let layer = Layer::new(el.label(), kind);
            let mut issues = Vec::new();
            if let LayerKind::Shape(s) = &layer.kind {
                s.issues("l", &mut |p, m| issues.push(format!("{p}: {m}")));
            }
            assert!(issues.is_empty(), "{el:?}: {issues:?}");
        }
        let LayerKind::Shape(arrow) =
            serde_json::from_value(content(Element::Arrow, 1080.0, "#000", None)).unwrap()
        else {
            panic!()
        };
        assert_eq!(arrow.stroke.end_cap, motioon_model::StrokeCap::LineArrow);
    }
}
