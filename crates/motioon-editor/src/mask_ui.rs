//! Blend modes and masks in the editor: the Blend dropdown (a mode previews on the canvas
//! while it is hovered, as in Figma), "Use as mask" with its kind, the "Masked by" note on a
//! masked layer, and ⌃⌘M / the layer menu for the selection. All of it edits `blend` and
//! `mask` on the layer, like an agent does.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use motioon_model::{BlendMode, Layer, MaskKind};
use serde_json::{Value, json};

use crate::editor::{Edit, Editor};
use crate::focus::FocusItem as _;
use crate::shape_ui::{ShapeMenu, check_row, dropdown, segments};
use crate::theme;

impl Editor {
    /// The Blend dropdown of the selected layers.
    pub(crate) fn blend_dropdown(&self, layer: &Layer, cx: &mut Context<Self>) -> AnyElement {
        let open = self.shape.menu.as_ref() == Some(&ShapeMenu::Blend);
        let current = layer.blend;
        let trigger = dropdown(
            "blend-mode",
            theme::icon("blend", 14.)
                .text_color(theme::muted())
                .into_any_element(),
            current.label(),
        )
        .relative()
        .child(self.menu_anchor(&ShapeMenu::Blend));
        let rows = open.then(|| self.blend_rows(layer, None, current, cx));
        // Every mode at once (Figma's list), under the dropdown and as wide as it.
        let width = self.menu_width(&format!("menu:{:?}", ShapeMenu::Blend));
        let set_open = Editor::set_shape_menu(ShapeMenu::Blend);
        self.popup_menu_sized(
            "blend-menu",
            trigger,
            rows,
            gpui::size(width, px(520.)),
            move |this, open, cx| {
                this.blend_preview = None;
                set_open(this, open, cx);
            },
            cx,
        )
        .into_any_element()
    }

    /// Every mode in Figma's groups, for the layer (`fill` None) or one of its fills.
    pub(crate) fn blend_rows(
        &self,
        layer: &Layer,
        fill: Option<(crate::shape_ui::PaintList, usize)>,
        current: BlendMode,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (group, &mode) in BlendMode::GROUPS
            .iter()
            .enumerate()
            .flat_map(|(g, modes)| modes.iter().map(move |m| (g, m)))
        {
            // Pass through is a precomp's: a fill or another layer has no layers to pass on.
            if mode.is_pass_through()
                && (fill.is_some() || !matches!(layer.kind, motioon_model::LayerKind::Precomp(_)))
            {
                continue;
            }
            // A divider before the first mode of each group after the first.
            if group > 0 && BlendMode::GROUPS[group][0] == mode {
                rows.push(
                    div()
                        .my(px(4.))
                        .mx(px(-4.))
                        .h(px(1.))
                        .bg(theme::divider())
                        .into_any_element(),
                );
            }
            let (name, label) = (mode.id(), mode.label());
            let id = layer.id.clone();
            let hovered = id.clone();
            rows.push(
                Editor::menu_row(
                    SharedString::from(format!("blend-{name}")),
                    div().size(px(4.)).into_any_element(),
                    label.to_string(),
                    "",
                    mode == current,
                )
                // A mode people don't know by its name says what it does.
                .when(mode.is_pass_through(), |row| {
                    row.tooltip(theme::tooltip(
                        "The precomp's layers blend with what is under it, each on its own (as a group in Figma)",
                    ))
                })
                // Hovering a mode shows it on the canvas without changing the document.
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if *over {
                        this.blend_preview = Some((hovered.clone(), fill, mode));
                    } else if this.blend_preview == Some((hovered.clone(), fill, mode)) {
                        this.blend_preview = None;
                    }
                    cx.notify();
                }))
                .focus_item(&self.focus_items, format!("blend-{name}"), cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shape.menu = None;
                    this.blend_preview = None;
                    match fill {
                        None => this.set_selected_layers_field(
                            &format!("Blend: {label}"),
                            "blend",
                            json!(name),
                            Some(&id),
                        ),
                        Some((list, i)) => this.set_shape_value(
                            &id,
                            &format!("{} blend: {label}", list.title()),
                            vec![(format!("{list}.{i}.blend"), json!(name))],
                        ),
                    }
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        rows
    }

    /// Motion blur on or off for the selected layers (the defaults: a film camera's shutter;
    /// other angles come from the agent or JSON).
    pub(crate) fn motion_blur_rows(
        &self,
        layer: &Layer,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !layer.is_drawn() || layer.mask.is_some() {
            return Vec::new();
        }
        // A setting of the layer, in its Layer section: a check turns it on (a film camera's
        // shutter) and off; once on, how long the smear is and how smooth.
        let on = layer.motion_blur.is_some();
        let mut rows = vec![
            crate::shape_ui::check_row("motion-blur", "Motion blur", on)
                .relative()
                .child(crate::debug_control::target("motion-blur"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let value = if on { Value::Null } else { Value::Bool(true) };
                    this.set_selected_layers_field("Motion blur", "motion_blur", value, None);
                    cx.notify();
                }))
                .into_any_element(),
        ];
        let Some(mb) = layer.motion_blur else {
            return rows;
        };
        // How long the smear is (the shutter of a 30 fps camera) and how smooth.
        let nearest = |options: &[(&'static str, &'static str)], v: f64| {
            options
                .iter()
                .min_by(|a, b| {
                    let d = |o: &&(&str, &str)| (o.0.parse::<f64>().unwrap_or(0.0) - v).abs();
                    d(a).total_cmp(&d(b))
                })
                .map_or("", |o| o.0)
        };
        const SHUTTER: [(&str, &str); 4] = [
            ("90", "Light"),
            ("180", "Film"),
            ("270", "Long"),
            ("360", "Strong"),
        ];
        const SAMPLES: [(&str, &str); 3] = [("6", "Fast"), ("12", "Smooth"), ("24", "Finest")];
        rows.push(crate::ui::section_plain("Smear").into_any_element());
        rows.push(crate::shape_ui::segments(
            "motion-blur-angle",
            &SHUTTER,
            nearest(&SHUTTER, mb.angle),
            |this, value| {
                let angle: f64 = value.parse().unwrap_or(180.0);
                this.set_selected_layers_field(
                    "Motion blur",
                    "motion_blur.angle",
                    Value::from(angle),
                    None,
                );
            },
            cx,
        ));
        rows.push(crate::ui::section_plain("Quality").into_any_element());
        rows.push(crate::shape_ui::segments(
            "motion-blur-samples",
            &SAMPLES,
            nearest(&SAMPLES, mb.samples as f64),
            |this, value| {
                let samples: u32 = value.parse().unwrap_or(12);
                this.set_selected_layers_field(
                    "Motion blur",
                    "motion_blur.samples",
                    Value::from(samples),
                    None,
                );
            },
            cx,
        ));
        rows
    }

    /// "Use as mask" and its kind; on a masked layer, which mask it shows through.
    pub(crate) fn mask_rows(&self, layer: &Layer, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !layer.is_drawn() {
            return Vec::new();
        }
        let Some(comp) = self.open_comp(&self.base) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        let on = layer.mask.is_some();
        rows.push(
            check_row("use-as-mask", "Use as mask", on)
                .child(div().flex_1())
                .child(theme::kbd(crate::commands::key_text(
                    &crate::commands::UseAsMask,
                    cx,
                )))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_mask_selection();
                    cx.notify();
                }))
                .into_any_element(),
        );
        if let Some(kind) = layer.mask {
            let current = kind.id();
            let items: Vec<(&'static str, &'static str)> =
                MaskKind::ALL.iter().map(|k| (k.id(), k.label())).collect();
            rows.push(segments(
                "mask-kind",
                &items,
                current,
                |this, v| {
                    this.set_selected_layers_field("Mask kind", "mask", Value::from(v), None);
                },
                cx,
            ));
            let masked = motioon_model::mask::masked_by(comp, &layer.id).len();
            let note = match (kind, masked) {
                (_, 0) => {
                    "Nothing above it to mask: move layers above it in the timeline.".to_string()
                }
                (MaskKind::Alpha, n) => {
                    format!(
                        "Masks {} above it by its opacity.",
                        crate::theme::count(n, "layer")
                    )
                }
                (MaskKind::Vector, n) => {
                    format!(
                        "Masks {} above it by its outline.",
                        crate::theme::count(n, "layer")
                    )
                }
                (MaskKind::Luminance, n) => format!(
                    "Masks {} above it: white shows, black hides.",
                    crate::theme::count(n, "layer")
                ),
            };
            rows.push(
                div()
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .child(note)
                    .into_any_element(),
            );
        } else if let Some(mask) = self.mask_over(layer) {
            // This layer shows through a mask: say which, and offer to go to it.
            let target = mask.id.clone();
            rows.push(theme::info_row(
                "mask",
                format!(
                    "Masked by {}",
                    if mask.name.is_empty() {
                        mask.id.0.as_str()
                    } else {
                        mask.name.as_str()
                    }
                ),
                String::new(),
                Some(
                    theme::icon_button("go-to-mask", "chevron-right", "Select the mask", true)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_only(target.clone());
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
            ));
        }
        rows
    }

    /// The mask right below `layer` among its siblings, if any.
    pub(crate) fn mask_over(&self, layer: &Layer) -> Option<&Layer> {
        let comp = self.open_comp(&self.base)?;
        let index = comp.layers.iter().position(|l| l.id == layer.id)?;
        let siblings = motioon_model::mask::sibling_masks(comp);
        siblings
            .get(index)
            .copied()
            .flatten()
            .map(|m| &comp.layers[m])
    }

    /// Use the selected layers as masks, or release them if they all are already.
    pub fn toggle_mask_selection(&mut self) {
        let Some(comp) = self.open_comp(&self.base) else {
            return;
        };
        let ids: Vec<_> = self
            .selected_layers()
            .into_iter()
            .filter(|id| comp.layer(id).is_some_and(Layer::is_drawn))
            .collect();
        if ids.is_empty() {
            return;
        }
        let release = ids
            .iter()
            .all(|id| comp.layer(id).is_some_and(|l| l.mask.is_some()));
        let edits: Vec<_> = ids
            .iter()
            .filter(|id| comp.layer(id).is_some_and(|l| l.mask.is_some() == release))
            .map(|id| {
                Edit::set(
                    id,
                    "mask",
                    if release { Value::Null } else { json!("alpha") },
                )
            })
            .collect();
        let label = if release {
            "Release mask"
        } else {
            "Use as mask"
        };
        self.run(label, edits);
    }

    /// Sets a field on every selected layer (or on `only`) in one undo step.
    pub(crate) fn set_selected_layers_field(
        &mut self,
        label: &str,
        path: &str,
        value: Value,
        only: Option<&motioon_model::LayerId>,
    ) {
        let mut ids = self.selected_layers();
        if let Some(id) = only
            && !ids.contains(id)
        {
            ids = vec![id.clone()];
        }
        let edits: Vec<_> = ids
            .iter()
            .map(|id| Edit::set(id, path, value.clone()))
            .collect();
        if edits.is_empty() {
            return;
        }
        self.run(label, edits);
    }
}
