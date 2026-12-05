//! Project panel (in the inspector when no layer is selected): scripts, shaders,
//! variables and brand kit.
//! Values are edited in place on click (Enter or clicking elsewhere applies, Esc cancels).

use gpui::{
    AnyElement, Context, FontWeight, MouseButton, MouseDownEvent, SharedString, div, prelude::*, px,
};
use motioon_model::{LockExt, VarValue};

use crate::code_window::CodeKey;
use crate::editor::{Editor, InlineTarget};
use crate::focus::FocusItem as _;
use crate::theme;

/// Minimum width of the value column in color rows: swatch (22) + hex (~58) + percent (~52).
const COLOR_VALUE_MIN: f32 = 136.;

fn swatch(hex: &str) -> impl IntoElement {
    crate::color_picker::color_swatch(hex, 16., 4.)
}

/// Section header. `first`: the panel's first section (no divider above). `empty`: nothing
/// under it yet, so a compact, quiet row as the inspector's empty optional sections are.
/// Longer than this, a value may not fit its row: its tooltip shows it whole.
const LONG_VALUE: usize = 10;

/// Space between the Project panel's rows.
pub(crate) const ROW_GAP: f32 = 6.0;
/// Height of a compact section header, from the hairline above it to where the gap begins.
pub(crate) const COMPACT_ROW_H: f32 = 36.0;

/// A section's header; an empty section is one compact row whose title says in its tooltip
/// what goes there (`about`).
fn header(
    title: &'static str,
    about: &'static str,
    actions: Vec<AnyElement>,
    first: bool,
    empty: bool,
) -> AnyElement {
    if empty {
        return div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .when(!first, |d| {
                d.child(div().h(px(1.)).mx(px(-12.)).bg(theme::border()))
            })
            // Space above the title equal to the gap below the row: the title sits midway
            // between its hairline and the next one instead of hugging the one above.
            .child(
                div()
                    .h(px(COMPACT_ROW_H))
                    .when(!first, |d| d.pt(px(ROW_GAP)))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .id(SharedString::from(format!("section-{title}")))
                            .flex_1()
                            .text_size(px(13.))
                            .text_color(theme::muted())
                            .tooltip(theme::tooltip(about))
                            .child(title),
                    )
                    .children(actions),
            )
            .into_any_element();
    }
    div()
        .w_full()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(10.))
        .when(!first, |d| {
            d.mt(px(6.))
                .child(div().h(px(1.)).mx(px(-12.)).bg(theme::border()))
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .pt(px(4.))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::fg())
                        .child(title),
                )
                .children(actions),
        )
        .into_any_element()
}

impl Editor {
    /// Value editable in place: a text box while editing, otherwise clickable text.
    pub(crate) fn inline_value(
        &self,
        target: InlineTarget,
        shown: String,
        edit_text: String,
        mono: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editing = self.inline_edit.as_ref() == Some(&target);
        let id = SharedString::from(format!("inline-{target:?}"));
        let base = div()
            .id(id.clone())
            .relative()
            .child(crate::debug_control::target(id.to_string()))
            .flex_1()
            .min_w_0()
            .h(px(24.))
            .px(px(6.))
            .flex()
            .items_center()
            .rounded(px(5.))
            .text_size(px(12.5))
            .when(mono, |d| d.map(theme::num).text_size(px(12.)));
        if editing {
            // The text box's own padding (4px) + border (1px) is subtracted: the text does not
            // shift when switching to editing.
            return base
                .px(px(1.))
                .bg(theme::bg())
                .border_1()
                .border_color(theme::accent())
                .map(|d| theme::with_focus_ring(d, self.key_focus))
                .child(div().flex_1().min_w_0().child(self.inline_box(cx)))
                .into_any_element();
        }
        // One line: a line break in the value is shown as a mark, not as a second line cut
        // off by the box. A value too long for its box ends in an ellipsis and shows whole
        // in its tooltip.
        let line = shown.replace('\n', " ↵ ");
        let long = line.chars().count() > LONG_VALUE;
        let full = line.clone();
        base.cursor_text()
            .overflow_hidden()
            .text_color(theme::fg())
            .hover(|s| s.bg(theme::hover()))
            .when(long, |d| d.tooltip(theme::tooltip(full)))
            // In a block of the row's width: text straight in the flex row has no width to
            // be cut at, and lost its end without the ellipsis.
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(line),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    let size = if mono { 12. } else { 12.5 };
                    this.begin_inline(target.clone(), edit_text.clone(), size, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// The workspace the project is in: its name, links, and whether its design system is empty.
    pub(crate) fn workspace_brief(&self) -> Option<(String, Vec<String>, bool)> {
        let session = self.session.locked();
        let w = session.workspace()?.workspace();
        Some((w.name.clone(), w.links.clone(), w.design_system.is_empty()))
    }

    /// Under the brand header in a workspace: where the values below come from, and, while the
    /// workspace has no design system yet, a button that has the assistant make it.
    fn workspace_note(
        &self,
        name: &str,
        links: &[String],
        empty: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = if empty {
            format!(
                "The workspace \"{name}\" has no design system yet. Every project of it will use the one made here."
            )
        } else {
            format!(
                "From the workspace \"{name}\", shared by its projects. The assistant changes them for every project; Override changes one for this project only."
            )
        };
        let busy = matches!(self.assistant.status, crate::assistant::AgentStatus::Busy);
        let prompt = if links.is_empty() {
            "Make the design system of this workspace: ask me about the brand with ask_user (colors, fonts, voice), then set_design_system and write_guidelines.".to_string()
        } else {
            format!(
                "Make the design system of this workspace from {}: read them with inspect_website, then set_design_system (color and type roles), add_font for the families, and write_guidelines with the brand's voice.",
                links.join(", ")
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(theme::TEXT_XS))
                    .line_height(px(16.))
                    .text_color(theme::muted())
                    .child(text),
            )
            .when(empty, |d| {
                d.child(
                    theme::labelled_button(
                        "workspace-design-ai",
                        "sparkles",
                        "Make it with AI",
                        !busy,
                    )
                    .w_full()
                    .justify_center()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_assistant(&prompt, window, cx);
                        cx.notify();
                    })),
                )
            })
            .into_any_element()
    }

    /// A value the project gets from its workspace: shown, not edited here; Override copies it
    /// into the project's own brand kit, where it can be changed for this project only.
    fn inherited_row(
        &self,
        id: String,
        label: String,
        value: AnyElement,
        cx: &mut Context<Self>,
        on_override: impl Fn(&mut Editor) + 'static,
    ) -> AnyElement {
        let cell = || div().flex_1().min_w_0().flex().items_center();
        div()
            .w_full()
            .flex_none()
            .min_h(px(32.))
            .pl(px(8.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(theme::RADIUS))
            .border_1()
            .border_color(theme::border())
            // The name takes the room the value leaves: workspace values are short to show.
            .child(
                cell().child(
                    div()
                        .px(px(6.))
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(theme::fg2())
                        .child(label),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(150.))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .child(value),
            )
            .child(
                div()
                    .id(SharedString::from(format!("override-{id}")))
                    .relative()
                    .child(crate::debug_control::target(format!("override:{id}")))
                    .flex_none()
                    .px(px(8.))
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .rounded(px(theme::RADIUS))
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::fg2())
                    .hover(|s| s.bg(theme::hover()))
                    .tooltip(theme::tooltip("Change it for this project only"))
                    .child("Override")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.inline_edit = None;
                        on_override(this);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Row card: content + a delete button on the right.
    /// All rows share the same two-column structure: name on the left, value on the right (equal
    /// width), delete button at the far right. This keeps the values aligned vertically.
    /// `value_min`: minimum width of the value column (color: so swatch + hex + percent fit; the
    /// name column shrinks if needed).
    fn item_row(
        &self,
        id: String,
        label: AnyElement,
        value: AnyElement,
        value_min: Option<f32>,
        cx: &mut Context<Self>,
        on_remove: impl Fn(&mut Editor) + 'static,
    ) -> AnyElement {
        let cell = || div().flex_1().min_w_0().flex().items_center();
        div()
            .w_full()
            .flex_none()
            .min_h(px(32.))
            .pl(px(8.))
            // The delete button (26 px) is centered under the header's + button (28 px).
            .pr(px(1.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .child(cell().child(label))
            .child(
                cell()
                    .when_some(value_min, |d, m| d.min_w(px(m)))
                    .child(value),
            )
            .child(
                theme::quiet_icon_button(
                    SharedString::from(format!("remove-{id}")),
                    "trash-2",
                    "Delete",
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.inline_edit = None;
                    on_remove(this);
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    /// The line of a saved script: open / close, its name, what it has, run again, delete.
    /// Closed, a script is one line, so a project with many stays short.
    fn script_row(
        &self,
        g: &motioon_model::Generator,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = g.params.as_object().map_or(0, |o| o.len());
        let summary = match (count, g.layers.len()) {
            (0, layers) => crate::theme::count(layers, "layer"),
            (params, layers) => format!(
                "{} · {}",
                crate::theme::count(params, "parameter"),
                crate::theme::count(layers, "layer")
            ),
        };
        let (toggle_id, run_id, remove_id) = (g.id.clone(), g.id.clone(), g.id.clone());
        div()
            .id(SharedString::from(format!("script-{}", g.id)))
            .relative()
            .child(crate::debug_control::target(format!(
                "script-toggle:{}",
                g.id
            )))
            .w_full()
            .flex_none()
            .min_h(px(32.))
            .pl(px(6.))
            .pr(px(1.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .hover(|s| s.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.commit_inline(cx);
                if !this.scripts_open.remove(&toggle_id) {
                    this.scripts_open.insert(toggle_id.clone());
                }
                cx.notify();
            }))
            .child(
                theme::icon(
                    if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    12.,
                )
                .text_color(theme::muted()),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(4.))
                    .text_size(px(12.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::fg())
                    .child(g.id.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .child(summary),
            )
            .child(
                theme::icon_button(
                    crate::ui::intern(&format!("script-run-{}", g.id)),
                    "replay",
                    "Run again",
                    true,
                )
                .relative()
                .child(crate::debug_control::target(format!("script-run:{}", g.id)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.commit_inline(cx);
                    this.rerun_script(&run_id, None);
                    cx.stop_propagation();
                    cx.notify();
                })),
            )
            .child(
                theme::quiet_icon_button(
                    SharedString::from(format!("remove-script-{}", g.id)),
                    "trash-2",
                    "Forget this script (its layers stay)",
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.inline_edit = None;
                    this.remove_script(&remove_id);
                    cx.stop_propagation();
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    /// The line of a shader: open / close, its name, delete. A layer uses it as one of its
    /// effects (`{"type": "shader", "name": …}`; "Add effect" in the Inspector lists them).
    fn shader_row(
        &self,
        name: &str,
        lines: usize,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let toggle = CodeKey::Shader(name.to_string()).to_string();
        div()
            .id(SharedString::from(format!("shader-{name}")))
            .relative()
            .child(crate::debug_control::target(format!(
                "shader-toggle:{name}"
            )))
            .w_full()
            .flex_none()
            .min_h(px(32.))
            .pl(px(6.))
            .pr(px(1.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .hover(|s| s.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.commit_inline(cx);
                if !this.scripts_open.remove(&toggle) {
                    this.scripts_open.insert(toggle.clone());
                }
                cx.notify();
            }))
            .child(
                theme::icon(
                    if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    12.,
                )
                .text_color(theme::muted()),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(4.))
                    .text_size(px(12.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::fg())
                    .child(name.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .child(crate::theme::count(lines, "line")),
            )
            .child({
                let name = name.to_string();
                theme::quiet_icon_button(
                    SharedString::from(format!("remove-shader-{name}")),
                    "trash-2",
                    "Delete this shader",
                )
                .relative()
                .child(crate::debug_control::target(format!(
                    "shader-remove:{name}"
                )))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.commit_inline(cx);
                    this.remove_shader(&name, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
            })
            .into_any_element()
    }

    /// The code of a saved script or a shader: shown as it is (colored), with a button that
    /// opens it in a window of its own to edit.
    fn script_code(&self, key: CodeKey, code: &str, cx: &mut Context<Self>) -> AnyElement {
        let label = |text: &'static str| {
            div()
                .flex_1()
                .text_size(px(11.5))
                .text_color(theme::muted())
                .child(text)
        };
        let frame = || {
            div()
                .w_full()
                .flex_none()
                .pl(px(20.))
                .pr(px(4.))
                .py(px(4.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .rounded(px(theme::RADIUS))
                .bg(theme::card())
        };
        let lang = key.lang();
        let (edit_id, shown) = (key.clone(), code.to_string());
        let key = key.to_string();
        let code = shown.clone();
        frame()
            .child(
                div().flex().items_center().child(label("Code")).child(
                    theme::icon_button(
                        crate::ui::intern(&format!("script-edit-{key}")),
                        "pen-line",
                        "Edit the code (in its own window)",
                        true,
                    )
                    .relative()
                    .child(crate::debug_control::target(format!("script-edit:{key}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.commit_inline(cx);
                        this.open_code_window(edit_id.clone(), code.clone(), cx);
                        cx.notify();
                    })),
                ),
            )
            .child(
                self.smooth.nested_scroll(
                    &format!("script-code-{key}"),
                    div()
                        .id(SharedString::from(format!("script-code-{key}")))
                        .w_full()
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .px(px(6.))
                        .py(px(4.))
                        .rounded(px(5.))
                        .bg(theme::raised())
                        .font_family("Menlo")
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(theme::fg2())
                        .children(code_lines(lang, shown.trim_matches('\n'))),
                ),
            )
            .into_any_element()
    }

    /// One parameter of a saved script: its name and its value, edited as what it is. A
    /// switch for yes / no, a number or a text typed in place, a list typed with commas
    /// ("40, 72, 55"); only nested values fall back to JSON.
    fn script_param_row(
        &self,
        script: &str,
        key: &str,
        value: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use serde_json::Value;
        let target = InlineTarget::ScriptParam(script.to_string(), key.to_string());
        let label = self
            .base
            .generators
            .iter()
            .find(|g| g.id == script)
            .and_then(|g| g.parameters.iter().find(|p| p.id == key))
            .map_or_else(
                || key.to_string(),
                |p| match &p.unit {
                    Some(unit) => format!("{} ({unit})", p.label),
                    None => p.label.clone(),
                },
            );
        let editor: AnyElement = match value {
            Value::Bool(on) => {
                let (on, script, key) = (*on, script.to_string(), key.to_string());
                div()
                    .id(SharedString::from(format!("script-param-{script}-{key}")))
                    .relative()
                    .child(crate::debug_control::target(format!(
                        "script-param:{script}:{key}"
                    )))
                    .h(px(24.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .text_size(px(12.))
                    .bg(if on {
                        theme::accent_bg()
                    } else {
                        theme::raised()
                    })
                    .text_color(if on {
                        theme::accent_text()
                    } else {
                        theme::fg2()
                    })
                    .child(if on { "On" } else { "Off" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.commit_inline(cx);
                        this.put_script_param(&script, &key, Value::Bool(!on));
                        cx.notify();
                    }))
                    .into_any_element()
            }
            other => {
                let text = crate::editor::param_text(other);
                // A color: a hex, or the name of a brand color or a color variable
                // ("brand.primary"). It gets the color picker, and the project's colors to
                // pick a name from.
                let color = self.script_color(script, key);
                let name = other.as_str().filter(|s| !s.starts_with('#'));
                match (color, name) {
                    // A hex: swatch, hex and opacity, like a fill (click opens the picker).
                    (Some(c), None) => {
                        let target = crate::color_picker::ColorRef::Script(
                            script.to_string(),
                            key.to_string(),
                        );
                        div()
                            .relative()
                            .child(crate::debug_control::target(format!(
                                "script-param:{script}:{key}"
                            )))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .child(self.color_content(
                                &target,
                                Some(Value::String(c.to_string())),
                                true,
                                cx,
                            ))
                            .into_any_element()
                    }
                    // A name: its swatch and the name, typed like any text.
                    (color, _) => div()
                        .relative()
                        .child(crate::debug_control::target(format!(
                            "script-param:{script}:{key}"
                        )))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when_some(color, |d, c| d.child(swatch(&c.to_string())))
                        .child(self.inline_value(target, text.clone(), text, other.is_number(), cx))
                        .into_any_element(),
                }
            }
        };
        // Under a color parameter: the project's own colors, to bind it to one by a click.
        let is_color = self.script_color(script, key).is_some();
        let named: Vec<(String, String, motioon_model::Color)> = if is_color {
            self.base
                .effective_brand(&self.inherited)
                .colors
                .iter()
                .map(|c| (c.var_id(), c.name.clone(), c.value))
                .chain(self.base.variables.iter().filter_map(|v| match &v.value {
                    VarValue::Color(c) => Some((v.id.clone(), v.name.clone(), *c)),
                    _ => None,
                }))
                .collect()
        } else {
            Vec::new()
        };
        let current = value.as_str().unwrap_or_default().to_string();
        let palette = (!named.is_empty()).then(|| {
            div()
                .w_full()
                .flex_none()
                .pl(px(26.))
                .pb(px(2.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .children(named.into_iter().map(|(id, label, c)| {
                    let (script, key, pick) = (script.to_string(), key.to_string(), id.clone());
                    let on = current == id;
                    div()
                        .id(SharedString::from(format!(
                            "script-color-{script}-{key}-{id}"
                        )))
                        .relative()
                        .child(crate::debug_control::target(format!(
                            "script-color:{script}:{key}:{id}"
                        )))
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border_2()
                        .border_color(if on { theme::accent() } else { theme::card() })
                        .tooltip(theme::tooltip(crate::ui::intern(&if label.is_empty() {
                            id.clone()
                        } else {
                            format!("{label} ({id})")
                        })))
                        .child(div().size(px(14.)).rounded_full().bg(theme::doc_color(&c)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.commit_inline(cx);
                            this.picker.open = None;
                            this.put_script_param(&script, &key, Value::String(pick.clone()));
                            cx.notify();
                        }))
                }))
        });
        let cell = || div().flex_1().min_w_0().flex().items_center();
        let row = div()
            .w_full()
            .flex_none()
            .min_h(px(32.))
            // Under its script: indented, and without a delete button of its own.
            .pl(px(20.))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .child(
                cell().child(
                    div()
                        .px(px(6.))
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(theme::fg2())
                        .child(label),
                ),
            )
            .child(cell().child(editor))
            .into_any_element();
        match palette {
            Some(palette) => div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(row)
                .child(palette)
                .into_any_element(),
            None => row,
        }
    }

    /// Color value: swatch + editable hex (same for variables and brand colors).
    /// Opacity is separate from the hex, shown next to it as a percent (drag, or click and type).
    fn color_value(&self, target: InlineTarget, hex: &str, cx: &mut Context<Self>) -> AnyElement {
        use crate::color_picker::ColorRef;
        let shown: String = hex
            .trim_start_matches('#')
            .to_uppercase()
            .chars()
            .take(6)
            .collect();
        let alpha = hex.parse::<motioon_model::Color>().map_or(1.0, |c| c.a);
        let r = match &target {
            InlineTarget::Var(id) => Some(ColorRef::Var(id.clone())),
            InlineTarget::BrandColor(id) => Some(ColorRef::Brand(id.clone())),
            _ => None,
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .child(div().pl(px(6.)).flex_none().child(swatch(hex)))
            .child(self.inline_value(target, shown.clone(), shown, true, cx))
            .children(r.map(|r| self.alpha_field(r, alpha, cx)))
            .into_any_element()
    }

    /// The "+" button in a section header.
    fn add_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
        on_add: impl Fn(&mut Editor) + 'static,
    ) -> gpui_kit::component::button::Button {
        let tip = match id {
            "add-brand-color" => "Add brand color",
            "add-brand-font" => "Add brand font",
            "add-script" => "New script",
            "add-shader" => "New shader",
            _ => "Add",
        };
        theme::icon_button(id, "plus", tip, true).on_click(cx.listener(move |this, _, _, cx| {
            on_add(this);
            cx.notify();
        }))
    }

    /// Adding a variable: "+" and the type menu that opens below it (Text / Color / Number).
    fn add_variable_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.var_add_menu;
        let trigger = theme::icon_button("add-var", "plus", "Add variable", true)
            .relative()
            .when(open, |d| d.bg(theme::hover()));
        let set_open =
            |this: &mut Editor, open: bool, _: &mut Context<Editor>| this.var_add_menu = open;
        if !open {
            return self
                .popup_menu("add-var-menu", trigger, None, 160., set_open, cx)
                .into_any_element();
        }
        let kinds = [
            ("text", "type", "Text"),
            ("color", "", "Color"),
            ("number", "hash", "Number"),
        ];
        let rows = kinds
            .into_iter()
            .map(|(kind, icon, label)| {
                let lead = if icon.is_empty() {
                    div()
                        .size(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().size(px(11.)).rounded(px(3.)).bg(theme::accent()))
                        .into_any_element()
                } else {
                    theme::icon(icon, 14.)
                        .text_color(theme::muted())
                        .into_any_element()
                };
                Editor::menu_row(
                    format!("add-var-{kind}").into(),
                    lead,
                    label.to_string(),
                    "",
                    false,
                )
                .focus_item(&self.focus_items, format!("add-var-{kind}"), cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.var_add_menu = false;
                    this.add_variable(kind);
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect();
        self.popup_menu("add-var-menu", trigger, Some(rows), 160., set_open, cx)
            .into_any_element()
    }

    /// Project panel shown in the inspector when no layer is selected.
    pub fn project_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.base;
        let mut rows: Vec<AnyElement> = Vec::new();

        rows.push(header(
            "Brand colors",
            "The brand's colors: layers bound to one change with it",
            vec![
                theme::icon_button(
                    "brand-from-site",
                    "globe",
                    "Read colors and fonts from a website",
                    self.job.is_none(),
                )
                .relative()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.begin_inline(InlineTarget::BrandSite, String::new(), 12.5, window, cx);
                    cx.notify();
                }))
                .into_any_element(),
                self.add_button("add-brand-color", cx, |e| e.add_brand_item(false))
                    .into_any_element(),
            ],
            true,
            p.brand.colors.is_empty() && self.inherited.colors.is_empty(),
        ));
        if self.inline_edit == Some(InlineTarget::BrandSite) {
            rows.push(
                div()
                    .w_full()
                    .flex_none()
                    .min_h(px(32.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(theme::RADIUS))
                    .bg(theme::card())
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.5))
                            .text_color(theme::muted())
                            .child("Website"),
                    )
                    .child(self.inline_value(
                        InlineTarget::BrandSite,
                        String::new(),
                        String::new(),
                        false,
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        for c in &p.brand.colors {
            let name = if c.name.is_empty() {
                c.id.clone()
            } else {
                c.name.clone()
            };
            let label = self.inline_value(
                InlineTarget::BrandColorName(c.id.clone()),
                name,
                c.name.clone(),
                false,
                cx,
            );
            let value = self.color_value(
                InlineTarget::BrandColor(c.id.clone()),
                &c.value.to_string(),
                cx,
            );
            let id = c.id.clone();
            rows.push(self.item_row(
                format!("brand-{}", c.id),
                label,
                value,
                Some(COLOR_VALUE_MIN),
                cx,
                move |e| e.remove_brand_item(&id),
            ));
        }

        if let Some((name, links, empty)) = self.workspace_brief() {
            rows.push(self.workspace_note(&name, &links, empty, cx));
        }
        for c in self
            .inherited
            .colors
            .iter()
            .filter(|c| p.brand.color(&c.id).is_none())
        {
            let name = if c.name.is_empty() {
                c.id.clone()
            } else {
                c.name.clone()
            };
            let hex = c.value.to_string();
            let value = div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(swatch(&hex))
                .child(
                    theme::num(div().text_size(px(12.)))
                        .text_color(theme::fg2())
                        .child(hex),
                )
                .into_any_element();
            let color = c.clone();
            rows.push(self.inherited_row(
                format!("ws-color-{}", c.id),
                name,
                value,
                cx,
                move |e| {
                    let mut brand = e.base.brand.clone();
                    brand.colors.push(color.clone());
                    e.run(
                        "Override brand color",
                        [motioon_model::Command::SetBrand { brand }],
                    );
                },
            ));
        }

        rows.push(header(
            "Brand fonts",
            "The brand's typefaces, by role: heading, body",
            vec![
                self.add_button("add-brand-font", cx, |e| e.add_brand_item(true))
                    .into_any_element(),
            ],
            false,
            p.brand.fonts.is_empty() && self.inherited.fonts.is_empty(),
        ));
        let in_project = |family: &str| {
            p.assets.iter().any(|a| {
                a.kind == motioon_model::AssetKind::Font && a.name.eq_ignore_ascii_case(family)
            })
        };
        let installed = |family: &str| self.fonts.is_installed(family);
        for f in &p.brand.fonts {
            // Role name (heading, body…) in the name column; family and weight in the value column.
            let label = div()
                .px(px(6.))
                .truncate()
                .text_size(px(12.5))
                .text_color(theme::fg())
                .child(f.id.clone())
                .into_any_element();
            let value = div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(4.))
                // The family name is shown in its own font.
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .font_family(SharedString::from(f.family.clone()))
                        .child(self.inline_value(
                            InlineTarget::FontFamily(f.id.clone()),
                            f.family.clone(),
                            f.family.clone(),
                            false,
                            cx,
                        )),
                )
                .child(div().w(px(44.)).flex_none().flex().child(self.inline_value(
                    InlineTarget::FontWeight(f.id.clone()),
                    format!("{}", f.weight),
                    format!("{}", f.weight),
                    true,
                    cx,
                )))
                // Its type size, px at a 1080 px shorter side ("—": none).
                .child(div().w(px(40.)).flex_none().flex().child(self.inline_value(
                    InlineTarget::FontSize(f.id.clone()),
                    f.size.map_or("—".into(), |px| format!("{px}")),
                    f.size.map_or(String::new(), |px| format!("{px}")),
                    true,
                    cx,
                )))
                // A family that is neither in the project nor installed on this Mac can be
                // fetched from Google Fonts.
                .when(!in_project(&f.family) && !installed(&f.family), |d| {
                    let role = f.id.clone();
                    d.child(
                        theme::icon_button(
                            crate::ui::intern(&format!("font-fetch-{}", f.id)),
                            "arrow-down",
                            "Get this family from Google Fonts",
                            self.job.is_none(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.commit_inline(cx);
                            this.fetch_brand_font(&role);
                            cx.notify();
                        })),
                    )
                })
                .into_any_element();
            let id = f.id.clone();
            rows.push(
                self.item_row(format!("font-{}", f.id), label, value, None, cx, move |e| {
                    e.remove_brand_item(&id)
                }),
            );
        }

        for f in self
            .inherited
            .fonts
            .iter()
            .filter(|f| p.brand.font(&f.id).is_none())
        {
            let value = div()
                .truncate()
                .text_size(px(12.5))
                .text_color(theme::fg2())
                .font_family(SharedString::from(f.family.clone()))
                .child(format!("{} {}", f.family, f.weight))
                .into_any_element();
            let font = f.clone();
            rows.push(self.inherited_row(
                format!("ws-font-{}", f.id),
                f.id.clone(),
                value,
                cx,
                move |e| {
                    let mut brand = e.base.brand.clone();
                    brand.fonts.push(font.clone());
                    e.run(
                        "Override brand font",
                        [motioon_model::Command::SetBrand { brand }],
                    );
                },
            ));
        }
        rows.extend(self.off_brand_rows(cx));
        rows.push(header(
            "Variables",
            "Values that layers bind to, changed in one place",
            vec![self.add_variable_menu(cx)],
            false,
            p.variables.is_empty(),
        ));
        for v in &p.variables {
            let name = if v.name.is_empty() {
                v.id.clone()
            } else {
                v.name.clone()
            };
            let label = self.inline_value(
                InlineTarget::VarName(v.id.clone()),
                name,
                v.name.clone(),
                false,
                cx,
            );
            let target = InlineTarget::Var(v.id.clone());
            let value = match &v.value {
                VarValue::Color(c) => self.color_value(target, &c.to_string(), cx),
                VarValue::Number(n) => {
                    self.inline_value(target, format!("{n}"), format!("{n}"), true, cx)
                }
                VarValue::Text(t) => self.inline_value(target, t.clone(), t.clone(), false, cx),
            };
            let id = v.id.clone();
            let value_min = matches!(v.value, VarValue::Color(_)).then_some(COLOR_VALUE_MIN);
            rows.push(self.item_row(
                format!("var-{}", v.id),
                label,
                value,
                value_min,
                cx,
                move |e| e.remove_variable(id.clone()),
            ));
        }

        // Saved by the Assistant (run_script save_as) or written here. Changing the parameters
        // runs the script again: its layers are replaced. (The library's generators are in
        // Elements.)
        rows.push(header(
            "Scripts",
            "Code that makes layers; run again, it replaces them",
            vec![
                self.add_button("add-script", cx, |e| e.new_script())
                    .relative()
                    .child(crate::debug_control::target("add-script"))
                    .into_any_element(),
            ],
            false,
            p.generators.is_empty(),
        ));
        for g in &p.generators {
            let open = self.scripts_open.contains(&g.id);
            rows.push(self.script_row(g, open, cx));
            if !open {
                continue;
            }
            // Parameters that are a set of named values get a row each; anything else is
            // edited as JSON.
            match g.params.as_object().filter(|o| !o.is_empty()) {
                Some(fields) => {
                    for (key, param) in fields {
                        rows.push(self.script_param_row(&g.id, key, param, cx));
                    }
                }
                None if !g.params.is_null() && g.params != serde_json::json!({}) => {
                    let params = g.params.to_string();
                    rows.push(
                        div()
                            .w_full()
                            .flex_none()
                            .min_h(px(32.))
                            .pl(px(20.))
                            .pr(px(8.))
                            .flex()
                            .items_center()
                            .rounded(px(theme::RADIUS))
                            .bg(theme::card())
                            .child(self.inline_value(
                                InlineTarget::ScriptParams(g.id.clone()),
                                params.clone(),
                                params,
                                true,
                                cx,
                            ))
                            .into_any_element(),
                    );
                }
                // No parameters at all: nothing to show.
                None => {}
            }
            rows.push(self.script_code(CodeKey::Script(g.id.clone()), &g.code, cx));
        }

        // WGSL written here or by the Assistant (write_shader). Not "effects": that is
        // what a layer has, and a shader is one of the things an effect can be.
        rows.push(header(
            "Shaders",
            "WGSL effects of this project, used from a layer's Add effect",
            vec![
                self.add_button("add-shader", cx, |e| e.new_shader())
                    .relative()
                    .child(crate::debug_control::target("add-shader"))
                    .into_any_element(),
            ],
            false,
            self.shaders.is_empty(),
        ));
        for shader in &self.shaders {
            let key = CodeKey::Shader(shader.name.clone());
            let open = self.scripts_open.contains(&key.to_string());
            let lines = shader.code.as_ref().map_or(0, |c| c.lines().count());
            rows.push(self.shader_row(&shader.name, lines, open, cx));
            match &shader.code {
                Ok(code) if open => rows.push(self.script_code(key, code, cx)),
                Ok(_) => {}
                // Said whether open or not: the layers using it are not drawn with it either.
                Err(e) => rows.push(
                    div()
                        .w_full()
                        .pl(px(20.))
                        .pr(px(4.))
                        .text_size(px(11.5))
                        .text_color(theme::danger_text())
                        .child(format!(
                            "Could not read {}: {e}",
                            motioon_model::bundle::shader_file(&shader.name)
                        ))
                        .into_any_element(),
                ),
            }
        }

        // Nothing defined at all: say what the tab is for above the sections' + buttons.
        let nothing = p.brand.colors.is_empty()
            && self.inherited.colors.is_empty()
            && p.brand.fonts.is_empty()
            && self.inherited.fonts.is_empty()
            && p.variables.is_empty()
            && p.generators.is_empty()
            && self.shaders.is_empty()
            && self.inline_edit.is_none();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .when(nothing, |d| {
                d.child(crate::ui::empty_state(
                    "braces",
                    "Nothing defined yet",
                    "The brand's colors and fonts, variables, scripts and shaders of this video. Add one with +, or read a brand from a website with the globe.",
                    Vec::new(),
                ))
            })
            .children(rows)
            .into_any_element()
    }
}

/// The lines of a script's or shader's code, colored as in its code window: one element per
/// line, so the lines keep their indentation.
fn code_lines(lang: crate::code_highlight::CodeLang, code: &str) -> Vec<AnyElement> {
    let colors = crate::code_highlight::highlight(lang, code);
    let mut start = 0;
    code.split('\n')
        .map(|line| {
            let range = start..start + line.len();
            start = range.end + 1;
            // The colored pieces on this line, from its own start.
            let highlights: Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> = colors
                .iter()
                .filter(|(r, _)| r.start < range.end && r.end > range.start)
                .map(|(r, kind)| {
                    let from = r.start.max(range.start) - range.start;
                    let to = r.end.min(range.end) - range.start;
                    let color: gpui::Hsla = theme::syntax(*kind).into();
                    (
                        from..to,
                        gpui::HighlightStyle {
                            color: Some(color),
                            ..Default::default()
                        },
                    )
                })
                .collect();
            div()
                .w_full()
                .min_h(px(16.))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(
                    gpui::StyledText::new(SharedString::from(line.to_string()))
                        .with_highlights(highlights),
                )
                .into_any_element()
        })
        .collect()
}
