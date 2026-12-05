//! Variable binding (like in Figma): the button next to a field opens a searchable picker,
//! a bound field shows as a chip with the variable's name; × breaks the binding.

use gpui::{
    Anchor, AnyElement, Context, MouseButton, MouseDownEvent, SharedString, div, prelude::*, px,
};
use motioon_model::{Layer, LayerId};
use serde_json::Value;

use gpui::{Entity, Subscription, Window};
use gpui_kit::component::input::{InputEvent, InputState};

use crate::color_picker::ColorRef;
use crate::editor::{Editor, InlineTarget, VarKind, VarPicker};
use crate::focus::{FocusItem as _, MenuTrap as _};
use crate::theme;
use crate::theme::Appear as _;

/// The variable picker: which field it is open for, its search and its list's scroll.
pub struct VarPickerUi {
    pub open: Option<VarPicker>,
    pub search: Entity<InputState>,
    list_scroll: gpui::ScrollHandle,
    _search: Subscription,
}

impl VarPickerUi {
    pub fn new(window: &mut Window, cx: &mut gpui::Context<Editor>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search variables"));
        // A stop of its menu's trap: reached with Tab, its text is selected.
        crate::focus::select_when_tabbed(&search, cx);
        // Enter in search: bind to the first matching variable (Esc: `var_picker_popup`).
        let subscription = cx.subscribe(
            &search,
            |this: &mut Editor, input, event: &InputEvent, cx| {
                let query = input.read(cx).value().to_string();
                if !crate::kit_field::submits(event, &query) {
                    return;
                }
                if let Some(kind) = this.vars.open.as_ref().map(|p| p.kind)
                    && let Some((id, ..)) = this.var_candidates(kind, &query).into_iter().next()
                {
                    this.bind_var(&id);
                }
                cx.notify();
            },
        );
        Self {
            open: None,
            search,
            list_scroll: gpui::ScrollHandle::new(),
            _search: subscription,
        }
    }

    /// Whether the search box has the focus while the picker is closed.
    pub fn focus_hidden(&self, window: &Window, cx: &gpui::App) -> bool {
        self.open.is_none() && crate::kit_field::focused(&self.search, window, cx)
    }
}

fn swatch(hex: &str, size: f32) -> impl IntoElement {
    crate::color_picker::color_swatch(hex, size, 4.)
}

/// Variable type icon (a color swatch for colors).
fn kind_icon(kind: VarKind, color: Option<&str>) -> AnyElement {
    match (kind, color) {
        (_, Some(hex)) => swatch(hex, 14.).into_any_element(),
        (VarKind::Number, _) => theme::icon("hash", 13.)
            .text_color(theme::muted())
            .into_any_element(),
        _ => theme::icon("type", 13.)
            .text_color(theme::muted())
            .into_any_element(),
    }
}

impl Editor {
    /// Variable button next to a field; a dropdown below it while the picker is open.
    pub fn bind_button(
        &self,
        layer: &LayerId,
        path: &str,
        kind: VarKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bound = self.bound_var(layer, path).is_some();
        let open = self
            .vars
            .open
            .as_ref()
            .is_some_and(|p| &p.layer == layer && p.path == path);
        if self.vars.open.is_none() {
            // Opened again, the list starts at its top.
            self.vars
                .list_scroll
                .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        }
        let (l, p) = (layer.clone(), path.to_string());
        let editor = cx.entity().downgrade();
        // Opened, the focus goes to the search above the list.
        let search = gpui::Focusable::focus_handle(self.vars.search.read(cx), cx);
        crate::popover::popover_in(
            SharedString::from(format!("bind-popover-{layer}-{path}")),
            open,
            open.then(|| self.var_picker_popup(kind, cx)),
            div()
                .id(SharedString::from(format!("bind-{layer}-{path}")))
                .relative()
                .child(crate::debug_control::target(format!("bind-{layer}-{path}")))
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme::RADIUS))
                .when(bound || open, |d| d.bg(theme::accent_bg()))
                .when(!bound && !open, |d| d.hover(|s| s.bg(theme::hover())))
                .child(theme::icon("braces", 13.).text_color(if bound || open {
                    theme::accent()
                } else {
                    theme::faint()
                }))
                .into_any_element(),
            move |open, window, cx| {
                let _ = editor.update(cx, |this, cx| {
                    let this_one = this
                        .vars
                        .open
                        .as_ref()
                        .is_some_and(|x| x.layer == l && x.path == p);
                    if open {
                        this.start_var_picker(l.clone(), p.clone(), kind, window, cx);
                    } else if this_one {
                        this.vars.open = None;
                    }
                    cx.notify();
                });
            },
        )
        .track_focus(&search)
        .anchor(Anchor::TopRight)
        .offset(px(4.))
        .flex_none()
        .into_any_element()
    }

    /// Searchable variable picker (compatible variables, "create new variable" at the end).
    fn var_picker_popup(&self, kind: VarKind, cx: &mut Context<Self>) -> AnyElement {
        let query = self.vars.search.read(cx).value().to_string();
        let items = self.var_candidates(kind, &query);
        let current = self
            .vars
            .open
            .as_ref()
            .and_then(|p| self.bound_var(&p.layer, &p.path));
        let (vars, brand): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|(id, ..)| !motioon_model::VarRef::is_brand(id));
        let row = |(id, name, value, is_color): (String, String, String, bool),
                   cx: &mut Context<Self>| {
            let selected = current.as_deref() == Some(id.as_str());
            div()
                .id(SharedString::from(format!("var-item-{id}")))
                .relative()
                .child(crate::debug_control::target(format!("var-item-{id}")))
                .focus_item(&self.focus_items, format!("var-item-{id}"), cx)
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(theme::RADIUS))
                .text_size(px(12.5))
                .map(|d| theme::menu_row_fill(d, selected))
                .child(kind_icon(
                    // Number variables are listed for text fields too: with a # icon.
                    if !is_color && value.parse::<f64>().is_ok() {
                        VarKind::Number
                    } else {
                        kind
                    },
                    is_color.then_some(value.as_str()),
                ))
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
                    div()
                        .max_w(px(110.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(11.5))
                        .text_color(theme::faint())
                        .child(if is_color {
                            value.trim_start_matches('#').to_uppercase()
                        } else {
                            value.replace('\n', " ↵ ")
                        }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.bind_var(&id);
                    cx.notify();
                }))
                .into_any_element()
        };
        let group = |title: &'static str| {
            div()
                .px(px(10.))
                .pt(px(8.))
                .pb(px(4.))
                .text_size(px(11.5))
                .text_color(theme::muted())
                .child(title)
                .into_any_element()
        };
        let empty = vars.is_empty() && brand.is_empty();
        let mut list: Vec<AnyElement> = Vec::new();
        if !vars.is_empty() {
            list.push(group("Variables"));
            list.extend(vars.into_iter().map(|v| row(v, cx)));
        }
        if !brand.is_empty() {
            list.push(group(if kind == VarKind::Number {
                "Brand type sizes"
            } else {
                "Brand colors"
            }));
            list.extend(brand.into_iter().map(|v| row(v, cx)));
        }
        if empty {
            list.push(
                div()
                    .px(px(10.))
                    .py(px(10.))
                    .text_size(px(11.5))
                    .text_color(theme::faint())
                    .child(if query.trim().is_empty() {
                        "No variables fit this field."
                    } else {
                        "No matching variables."
                    })
                    .into_any_element(),
            );
        }
        div()
            .id("var-picker")
            .menu_trap("var-picker", &self.focus_items.container("var-picker", cx))
            .w(px(280.))
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .child(
                div()
                    .h(px(40.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(theme::border())
                    .text_size(px(12.5))
                    .child(theme::icon("search", 13.).text_color(theme::muted()))
                    // Esc in the search closes the list (gpui-kit's field passes it on);
                    // Tab goes on to the list's rows.
                    .on_action(cx.listener(
                        |this, _: &gpui_kit::component::input::Escape, _, cx| {
                            this.vars.open = None;
                            this.pending_focus = Some(crate::editor::PendingFocus::Editor);
                            cx.notify();
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .relative()
                            .child(crate::debug_control::target("var-search"))
                            .child(crate::kit_field::input(&self.vars.search, 13.)),
                    )
                    .child(
                        self.focus_items
                            .button(
                                theme::icon_button("var-picker-close", "x", "Close", true),
                                "var-picker-close",
                                cx,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.vars.open = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("var-picker-list")
                    .max_h(px(280.))
                    .overflow_y_scroll()
                    .track_scroll(&self.vars.list_scroll)
                    .p(px(4.))
                    .child(theme::menu_rows(list))
                    .child(crate::smooth_scroll::scrollbar(
                        "var-list-scrollbar",
                        &self.vars.list_scroll,
                    )),
            )
            // New variable from the field's current value.
            .child(
                div()
                    .id("var-create")
                    // gpui doesn't clip to rounded corners: keep the hover
                    // background from overflowing the box's bottom corners.
                    .rounded_b(px(theme::RADIUS_LG - 1.))
                    .h(px(36.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(theme::border())
                    .text_size(px(12.))
                    .text_color(theme::muted())
                    .hover(|s| s.bg(theme::hover()).text_color(theme::fg2()))
                    .focus_item(&self.focus_items, "var-create", cx)
                    .child(theme::icon("plus", 12.).text_color(theme::muted()))
                    .child("Create a new variable from this value")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.create_var_from_field();
                        cx.notify();
                    })),
            )
            .popup_in("var-picker-in", true)
    }

    /// Chip of a bound field: the variable's name, value and a × that breaks the binding.
    /// A number field that binds (a text's size): the field, or a chip when bound, with the
    /// variable button beside it.
    pub(crate) fn bindable_number(
        &self,
        field: AnyElement,
        layer: &LayerId,
        path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = match self.bound_var(layer, path) {
            Some(var) => self.var_chip(layer, path, &var, VarKind::Number, cx),
            None => field,
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(div().flex_1().min_w_0().flex().child(content))
            .child(self.bind_button(layer, path, VarKind::Number, cx))
            .into_any_element()
    }

    fn var_chip(
        &self,
        layer: &LayerId,
        path: &str,
        var_id: &str,
        kind: VarKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (name, value) = self
            .var_label(var_id)
            .unwrap_or_else(|| (var_id.to_string(), "undefined".into()));
        let is_color = kind == VarKind::Color;
        let (l, p) = (layer.clone(), path.to_string());
        div()
            .flex_1()
            .min_w_0()
            .h(px(24.))
            .pl(px(6.))
            .pr(px(2.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(5.))
            .bg(theme::accent_bg())
            .border_1()
            .border_color(theme::accent_bg_strong())
            .text_size(px(12.5))
            .child(kind_icon(kind, is_color.then_some(value.as_str())))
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
                div()
                    .max_w(px(90.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(11.))
                    .text_color(theme::muted())
                    .child(if is_color {
                        value.trim_start_matches('#').to_uppercase()
                    } else {
                        value.replace('\n', " ↵ ")
                    }),
            )
            .child(
                div()
                    .id(SharedString::from(format!("detach-{layer}-{path}")))
                    .relative()
                    .child(crate::debug_control::target(format!(
                        "detach-{layer}-{path}"
                    )))
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .hover(|s| s.bg(theme::hover()))
                    .child(theme::icon("x", 11.).text_color(theme::muted()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.detach_var(&l, &p);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Field row: label, value (or a chip if bound) and a variable button on the right inside the
    /// field. Like Figma, the button only shows when hovering the row; it is always visible while
    /// bound or while the picker is open (`keep_bind`).
    fn bindable_row(
        &self,
        glyph: Option<crate::presentation::Glyph>,
        label: &'static str,
        value: AnyElement,
        bind: AnyElement,
        keep_bind: bool,
    ) -> AnyElement {
        div()
            .id(SharedString::from(format!("row-{label}")))
            .group("bind-row")
            .w_full()
            .flex_none()
            .h(px(32.))
            .pl(px(10.))
            // The color button has its own padding (6 px): ~10 px in total.
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .text_size(px(12.5))
            .child(div().flex_none().child(theme::field_label(glyph, label)))
            .child(value)
            .child(
                div()
                    .flex_none()
                    .when(!keep_bind, |d| {
                        d.invisible().group_hover("bind-row", |s| s.visible())
                    })
                    .child(bind),
            )
            .into_any_element()
    }

    /// Should the variable button always be visible (bound or picker open)?
    fn bind_active(&self, layer: &LayerId, path: &str) -> bool {
        self.bound_var(layer, path).is_some()
            || self
                .vars
                .open
                .as_ref()
                .is_some_and(|p| &p.layer == layer && p.path == path)
    }

    /// Text layer content: edited in place or bound to a text variable.
    pub fn text_content_row(&self, layer: &Layer, cx: &mut Context<Self>) -> AnyElement {
        let value = match self.bound_var(&layer.id, "text") {
            Some(var) => self.var_chip(&layer.id, "text", &var, VarKind::Text, cx),
            None => {
                let raw = self
                    .raw_value(&layer.id, "text")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                return self.text_area_row(layer, raw, cx);
            }
        };
        let bind = self.bind_button(&layer.id, "text", VarKind::Text, cx);
        let keep = self.bind_active(&layer.id, "text");
        self.bindable_row(
            crate::presentation::field_glyph("text", None),
            "Content",
            value,
            bind,
            keep,
        )
    }

    /// The text of a layer, with its lines: as tall as it needs to be, edited in place
    /// (⇧↵ starts a line, ↵ is done).
    fn text_area_row(&self, layer: &Layer, raw: String, cx: &mut Context<Self>) -> AnyElement {
        let target = InlineTarget::LayerText(layer.id.clone());
        let editing = self.inline_edit.as_ref() == Some(&target);
        // Joins the Inspector's Tab order.
        self.field_order
            .borrow_mut()
            .push(crate::editor::TabStop::Inline(
                target.clone(),
                raw.clone(),
                12.5,
            ));
        let body = if editing {
            div()
                .w_full()
                .px(px(5.))
                .py(px(3.))
                .rounded(px(5.))
                .bg(theme::bg())
                .border_1()
                .border_color(theme::accent())
                .map(|d| theme::with_focus_ring(d, self.key_focus))
                .child(self.inline_box(cx))
                .into_any_element()
        } else {
            let text = raw.clone();
            div()
                .id(SharedString::from(format!("inline-{target:?}")))
                .relative()
                .child(crate::debug_control::target("text-content"))
                .w_full()
                .px(px(6.))
                .py(px(4.))
                .rounded(px(5.))
                .cursor_text()
                .text_color(theme::fg())
                .hover(|s| s.bg(theme::hover()))
                // One element per line: an empty line keeps its height.
                .children(raw.split('\n').map(|line| {
                    div()
                        .w_full()
                        .min_h(px(18.))
                        .line_height(px(18.))
                        .child(line.to_string())
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        this.begin_inline(target.clone(), text.clone(), 12.5, window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .into_any_element()
        };
        let bind = self.bind_button(&layer.id, "text", VarKind::Text, cx);
        let keep = self.bind_active(&layer.id, "text");
        // One row: the label, the text beside it (growing downwards with its lines), the
        // variable button. The label and the button stay level with the first line.
        let edge = |child: AnyElement| {
            div()
                .flex_none()
                .h(px(26.))
                .flex()
                .items_center()
                .child(child)
        };
        div()
            .id("row-Content")
            .relative()
            .child(crate::accessibility::control(
                cx,
                "Inspector",
                Some(self.inspector_scroll.clone()),
                format!("{}:content", layer.id),
                "Text content",
                crate::accessibility::Value::Text(if editing {
                    self.inline_input.text(cx)
                } else {
                    raw.clone()
                }),
                {
                    let layer = layer.id.clone();
                    let target = InlineTarget::LayerText(layer.clone());
                    let original = raw.clone();
                    move |editor, input, window, cx| {
                        if editor.right_tab != crate::editor::RightTab::Inspector
                            || editor.selection.as_ref() != Some(&layer)
                            || editor.bound_var(&layer, "text").is_some()
                        {
                            return;
                        }
                        match input {
                            crate::accessibility::Input::Press => {
                                editor.begin_inline(
                                    target.clone(),
                                    original.clone(),
                                    12.5,
                                    window,
                                    cx,
                                );
                                editor.key_focus = true;
                            }
                            crate::accessibility::Input::Set(text) => {
                                editor.begin_inline(target.clone(), text, 12.5, window, cx);
                                editor.commit_inline(cx);
                                window.focus(&editor.focus, cx);
                            }
                            _ => {}
                        }
                    }
                },
            ))
            .group("bind-row")
            .w_full()
            .flex_none()
            .min_h(px(32.))
            .pl(px(10.))
            .pr(px(4.))
            .py(px(3.))
            .flex()
            .items_start()
            .gap(px(8.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .text_size(px(12.5))
            .child(edge(theme::field_label(
                crate::presentation::field_glyph("text", None),
                "Content",
            )))
            .child(div().flex_1().min_w_0().child(body))
            .child(edge(bind).when(!keep, |d| {
                d.invisible().group_hover("bind-row", |s| s.visible())
            }))
            .into_any_element()
    }

    /// Color field: swatch + hex, or a chip if bound; variable button next to it.
    pub fn color_field(
        &self,
        target: ColorRef,
        label: &'static str,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = self.color_content(&target, value, false, cx);
        // Only a layer's colors bind here: the background's are bound through the brand
        // colors in the left panel.
        let (bind, keep) = match &target {
            ColorRef::Layer(layer, path) => (
                self.bind_button(layer, path, VarKind::Color, cx),
                self.bind_active(layer, path),
            ),
            _ => (div().into_any_element(), false),
        };
        let glyph = match &target {
            ColorRef::Layer(_, path) | ColorRef::Background(path) => {
                crate::presentation::field_glyph(path, None)
            }
            _ => None,
        };
        self.bindable_row(glyph, label, content, bind, keep)
    }

    /// Color value: swatch + hex + opacity (click opens the picker), or a variable chip if bound.
    /// Fill / stroke rows also use this in their own boxes.
    pub fn color_content(
        &self,
        target: &ColorRef,
        value: Option<Value>,
        spread: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bound = match target {
            ColorRef::Layer(layer, path) => self
                .bound_var(layer, path)
                .map(|var| (layer, path.as_str(), var)),
            _ => None,
        };
        match bound {
            Some((layer, path, var)) => self.var_chip(layer, path, &var, VarKind::Color, cx),
            None => {
                let hex = value
                    .as_ref()
                    .and_then(Value::as_str)
                    .unwrap_or("#000000")
                    .to_string();
                // Color box and hex: clicking opens the color picker.
                let open = self.picker.is_open_for(target);
                // A picker opened from the canvas style bar stays there.
                let trigger = self
                    .picker
                    .open
                    .as_ref()
                    .filter(|p| !p.pinned())
                    .map(|p| p.trigger.clone());
                // The picker starts on the color the row shows.
                let shown = hex.parse().unwrap_or(motioon_model::Color::BLACK);
                let pick = target.clone();
                // `spread`: swatch + hex on the left, opacity on the right (Figma's paint row);
                // otherwise both are right-aligned (labeled field).
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .when(spread, |d| d.justify_between())
                    .when(!spread, |d| d.justify_end())
                    .child(
                        div()
                            .id(SharedString::from(format!("color-{target:?}")))
                            .relative()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(6.))
                            .h(px(26.))
                            .rounded(px(5.))
                            .when(open, |d| d.bg(theme::hover()))
                            .hover(|s| s.bg(theme::hover()))
                            // Colors that differ across a multi-selection: an empty swatch and
                            // "Mixed"; a picked color goes to every layer.
                            .map(|d| {
                                if self.color_mixed(target).0 {
                                    d.child(
                                        div()
                                            .size(px(16.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(theme::border())
                                            .bg(theme::raised()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(theme::muted())
                                            .child(crate::editor::MIXED),
                                    )
                                } else {
                                    d.child(swatch(&hex, 16.)).child(
                                        theme::num(div())
                                            .text_size(px(11.5))
                                            .text_color(theme::fg())
                                            .child(hex.chars().take(7).collect::<String>()),
                                    )
                                }
                            })
                            // The position is measured on every paint: in the right place on the frame the picker opens.
                            .child({
                                let cell = trigger.filter(|_| open);
                                let map = self.popups.triggers.clone();
                                let key = target.trigger_key();
                                gpui::canvas(
                                    move |b, _, _| {
                                        if let Some(c) = &cell {
                                            c.set(Some(b));
                                        }
                                        map.borrow_mut().insert(key.clone(), b);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_color_picker(pick.clone(), shown);
                                cx.notify();
                            })),
                    )
                    // Opacity (like in Figma): changes on drag, typed on click.
                    .child({
                        let alpha = hex.parse::<motioon_model::Color>().map_or(1.0, |c| c.a);
                        div().ml(px(2.)).mr(px(4.)).child(self.alpha_field(
                            target.clone(),
                            alpha,
                            cx,
                        ))
                    })
                    .when(open, |d| d.children(self.color_picker_popup(cx)))
                    .into_any_element()
            }
        }
    }

    /// Text editable in place (same behavior as in the project panel).
    pub(crate) fn inline_text(
        &self,
        target: InlineTarget,
        shown: String,
        edit_text: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editing = self.inline_edit.as_ref() == Some(&target);
        // Joins the Inspector's Tab order.
        self.field_order
            .borrow_mut()
            .push(crate::editor::TabStop::Inline(
                target.clone(),
                edit_text.clone(),
                12.5,
            ));
        let base = div()
            .id(SharedString::from(format!("inline-{target:?}")))
            .flex_1()
            .min_w_0()
            .h(px(24.))
            .px(px(6.))
            .flex()
            .items_center()
            .rounded(px(5.))
            .text_size(px(12.5));
        if editing {
            // Subtract the text box's own padding (4px) + border (1px): the text
            // doesn't shift when switching to editing.
            return base
                .px(px(1.))
                .bg(theme::bg())
                .border_1()
                .border_color(theme::accent())
                .map(|d| theme::with_focus_ring(d, self.key_focus))
                .child(div().flex_1().min_w_0().child(self.inline_box(cx)))
                .into_any_element();
        }
        base.cursor_text()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_color(theme::fg())
            .hover(|s| s.bg(theme::hover()))
            // One line: a line break in the value is shown as a mark, not as a second
            // line cut off by the box.
            .child(shown.replace('\n', " ↵ "))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    this.begin_inline(target.clone(), edit_text.clone(), 12.5, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}
