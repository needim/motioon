//! The Inspector panel: the properties of the selected layer, and the help shown when nothing is selected.

use super::*;
use crate::editor::{Drag, Edit, Shown};
use crate::focus::KitNoTabs as _;
use crate::presentation::Digits;
use crate::shape_ui::PaintList;
use crate::theme::GroupTooltip as _;
use gpui::{Entity, Subscription};
use gpui_kit::component::input::InputState;
use gpui_kit::component::slider::{SliderEvent, SliderState};
use motioon_model::LayerId;

/// Upper limit of the volume (5 = 500%; above that may clip).
pub const VOLUME_MAX: f64 = 5.0;

/// The volume as an Inspector field: what a slider drag writes and how it is undone.
pub const VOLUME_SPEC: FieldSpec = FieldSpec {
    path: "volume",
    component: None,
    step: 0.005,
    min: Some(0.0),
    max: Some(VOLUME_MAX),
    is_time: false,
    label: "Volume",
    // The model's unit for a clip's volume (`path::info`, which is not `const`).
    unit: motioon_model::path::Unit::Percent,
    digits: crate::presentation::Digits::Fixed(0),
    composition: false,
};

/// The Inspector's own controls: the help popover in its header, a sound's volume slider,
/// and the Motion section (the minimum hold typed for a motion pass, whether the layers are
/// timed by role, and the role picked for each layer).
pub struct InspectorUi {
    pub help_menu: bool,
    /// The volume slider (gpui-kit's; see `kit_slider`).
    volume: Entity<SliderState>,
    _volume: Subscription,
    motion_hold: Entity<InputState>,
    role_timing: bool,
    roles: std::collections::HashMap<LayerId, usize>,
    /// The Sound section's equalizer, compressor and reverb are open.
    sound_effects_open: bool,
    /// The Motion recipes section is open.
    motion_open: bool,
    /// The Tools section (jobs on the layer) is open.
    tools_open: bool,
    /// A text's decoration, case and numbers are shown.
    type_more_open: bool,
}

impl InspectorUi {
    pub fn new(window: &mut Window, cx: &mut Context<Editor>) -> Self {
        let volume = cx.new(|_| SliderState::new().min(0.).max(VOLUME_MAX as f32).step(0.01));
        let subscription =
            cx.subscribe(&volume, |this: &mut Editor, _, event: &SliderEvent, cx| {
                if let SliderEvent::Change(value) = event {
                    this.volume_slider_changed(value.end() as f64);
                    cx.notify();
                }
            });
        Self {
            help_menu: false,
            volume,
            _volume: subscription,
            motion_hold: cx
                .new(|cx| InputState::new(window, cx).placeholder("Minimum hold (e.g. 500ms)")),
            role_timing: false,
            sound_effects_open: false,
            motion_open: false,
            tools_open: false,
            type_more_open: false,
            roles: Default::default(),
        }
    }
}

impl Editor {
    /// The volume slider moved: previewed while the button is down, one undo step on release
    /// (`mouse_up`). A change with no press (VoiceOver's increment) is a step of its own.
    fn volume_slider_changed(&mut self, value: f64) {
        let pressed = matches!(&self.drag, Some(Drag::Field { slider: true, .. }));
        if !pressed {
            self.start_slider(VOLUME_SPEC, gpui::point(px(0.), px(0.)));
        }
        self.slide_field(value);
        if !pressed && matches!(&self.drag, Some(Drag::Field { .. })) {
            self.mouse_up();
        }
    }

    /// Puts the volume slider where the document is: undo, an agent's edit and another
    /// selection move it as well as a drag does. Only a value that differs is written, since
    /// a written state draws the window again.
    pub(crate) fn sync_volume_slider(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(volume) = self.selected_volume() else {
            return;
        };
        let volume = volume.clamp(0.0, VOLUME_MAX) as f32;
        let slider = &self.inspector.volume;
        if (slider.read(cx).value().end() - volume).abs() > 1e-4 {
            slider.update(cx, |s, cx| s.set_value(volume, window, cx));
        }
    }

    /// The selected layer's volume at the playhead, as the Inspector shows it.
    fn selected_volume(&self) -> Option<f64> {
        let id = self.selection.as_ref()?;
        let (comp, i) = self.project.find_layer(id)?;
        let local = self.layer_local(id)?;
        inspect::sample_layer_property(&comp.layers[i], "volume", local)
            .ok()?
            .as_f64()
    }
}

/// What the Inspector's sections need to know about this draw: the selected layer, its local
/// time, the rest of the selection and the state of the field being edited.
pub(super) struct InspectorCx {
    layer: Layer,
    local: Time,
    /// Multi-selection: the selected layers (primary first) with their local times. Shared
    /// fields show the common value or Mixed, and edits go to all of them.
    group: Vec<(Layer, Time)>,
    /// Paths the active format overrides on this layer (empty on the primary format).
    overridden_paths: Vec<String>,
    fields: FieldsCx,
}

/// What every number field of this draw shares, whoever it belongs to: the field being
/// edited, its box, the Tab order.
pub(super) struct FieldsCx {
    /// The manually edited field (path, component, unit), if any.
    editing: Option<(&'static str, Option<usize>, &'static str)>,
    /// The shared text box of the field being edited.
    field_input: crate::kit_field::EditBox,
    /// A field reached with Tab shows the keyboard focus ring.
    key_focus: bool,
    /// Tab order: fields shown in this draw.
    field_order: std::rc::Rc<std::cell::RefCell<Vec<crate::editor::TabStop>>>,
    comp: motioon_model::CompId,
    /// The Inspector's scroll area (a field reached by VoiceOver is scrolled into view).
    scroll: gpui::ScrollHandle,
}

/// Whose number field a row is: a layer's, at its local time (with whether the format shown
/// overrides it), or the open composition's.
#[derive(Clone, Copy)]
enum Of<'a> {
    Layer {
        layer: &'a Layer,
        local: Time,
        overridden: bool,
    },
    Composition,
}

impl Editor {
    /// The number fields' share of this draw.
    fn fields_cx(&self) -> FieldsCx {
        FieldsCx {
            editing: self
                .editing
                .as_ref()
                .map(|e| (e.spec.path, e.spec.component, e.suffix)),
            field_input: self.field_input.clone(),
            key_focus: self.key_focus,
            field_order: self.field_order.clone(),
            comp: self.comp_id(),
            scroll: self.inspector_scroll.clone(),
        }
    }
}

impl InspectorCx {
    /// A number field of `layer`: drag the label, type the value, keyframe and override markers.
    fn field(
        &self,
        spec: FieldSpec,
        shown: impl Into<Shown>,
        cx: &mut Context<Editor>,
        layer: &Layer,
    ) -> AnyElement {
        let overridden = self.overridden_paths.iter().any(|p| p == spec.path);
        let of = Of::Layer {
            layer,
            local: self.local,
            overridden,
        };
        self.fields.field(spec, shown, cx, of)
    }
}

impl FieldsCx {
    /// A number field of `of`: drag the label, type the value; a layer's has its keyframe and
    /// override markers.
    fn field(
        &self,
        spec: FieldSpec,
        shown: impl Into<Shown>,
        cx: &mut Context<Editor>,
        of: Of,
    ) -> AnyElement {
        let display = shown.into().text(&spec);
        self.field_order
            .borrow_mut()
            .push(crate::editor::TabStop::Field(spec.clone(), display.clone()));
        let (owner, animated, key_here, overridden) = match of {
            Of::Layer {
                layer,
                local,
                overridden,
            } => {
                let animated = !spec.is_time && is_animated(layer, spec.path);
                let key_here = animated
                    && inspect::layer_value(layer, spec.path)
                        .and_then(|p| inspect::keyframe_at(&p, local, key_tolerance()))
                        .is_some();
                let owner = crate::editor::FieldOwner::Layer(layer.id.clone());
                (owner, animated, key_here, overridden)
            }
            Of::Composition => (crate::editor::FieldOwner::Composition, false, false, false),
        };
        let layer_id = match &owner {
            crate::editor::FieldOwner::Layer(id) => Some(id.clone()),
            crate::editor::FieldOwner::Composition => None,
        };
        let (key_path, key_comp, is_time) = (spec.path, spec.component, spec.is_time);
        let id = SharedString::from(format!("field-{}-{:?}", spec.path, spec.component));
        let this_editing = self
            .editing
            .filter(|(path, comp, _)| *path == spec.path && *comp == spec.component)
            .map(|(_, _, suffix)| suffix);
        let drag_spec = spec.clone();
        let ax_spec = spec.clone();
        let ax_display = display.clone();
        let ax_key = match &owner {
            crate::editor::FieldOwner::Layer(id) => id.0.clone(),
            crate::editor::FieldOwner::Composition => "composition".to_string(),
        };
        let ax_owner = owner;
        let ax_comp = self.comp.clone();
        let ax_value = if this_editing.is_some() {
            self.field_input.text(cx)
        } else {
            display.clone()
        };

        // Figma-style field: the label is a drag handle, the value is typed by hand.
        div()
            .id(id)
            .relative()
            .child(crate::accessibility::control(
                cx,
                "Inspector",
                Some(self.scroll.clone()),
                format!("{ax_key}:{}:{:?}", spec.path, spec.component),
                spec.label,
                crate::accessibility::Value::Text(ax_value),
                move |editor, input, window, cx| {
                    if editor.right_tab != crate::editor::RightTab::Inspector
                        || editor.comp_id() != ax_comp
                        || editor.field_targets(&ax_spec).first() != Some(&ax_owner)
                    {
                        return;
                    }
                    match input {
                        crate::accessibility::Input::Press => {
                            editor.begin_field_edit(ax_spec.clone(), &ax_display, window, cx);
                            editor.key_focus = true;
                        }
                        crate::accessibility::Input::Set(text) => {
                            editor.begin_field_edit(ax_spec.clone(), &ax_display, window, cx);
                            editor.field_input.set_text(&text, window, cx);
                            editor.commit_field_edit(cx);
                            window.focus(&editor.focus, cx);
                        }
                        _ => {}
                    }
                },
            ))
            .w_full()
            .h(px(32.))
            .pl(px(10.))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .border_1()
            .border_color(if this_editing.is_some() {
                theme::accent()
            } else if animated {
                theme::accent_bg_strong()
            } else {
                theme::card()
            })
            .map(|d| theme::with_focus_ring(d, self.key_focus && this_editing.is_some()))
            .when(this_editing.is_none(), |d| {
                // Full name anywhere on the field (also for icon / letter labels).
                d.hover(|s| s.bg(theme::hover()))
                    .group_tooltip("inspector", spec.label)
            })
            .text_size(px(12.5))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "label-{}-{:?}",
                        spec.path, spec.component
                    )))
                    .relative()
                    .child(crate::debug_control::target(format!(
                        "field-label-{}-{:?}",
                        spec.path, spec.component
                    )))
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .cursor_ew_resize()
                    .text_color(theme::muted())
                    .hover(|s| s.text_color(theme::fg2()))
                    // Like Figma: an icon or letter; the full name is in the field's tooltip.
                    .child(theme::field_label(spec.glyph(), spec.label))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            this.commit_field_edit(cx);
                            this.drag_mods = ev.modifiers;
                            this.start_field(drag_spec.clone(), ev.position);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .child(match this_editing {
                Some(suffix) => theme::num(div())
                    .text_size(px(12.))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Editor::field_box(&self.field_input, cx)),
                    )
                    .when(!suffix.is_empty(), |d| {
                        d.child(div().flex_none().text_color(theme::faint()).child(suffix))
                    })
                    .into_any_element(),
                None => theme::num(div())
                    .relative()
                    .child(crate::debug_control::target(format!(
                        "field-value-{}-{:?}",
                        spec.path, spec.component
                    )))
                    .text_size(px(12.))
                    .id(SharedString::from(format!(
                        "value-{}-{:?}",
                        spec.path, spec.component
                    )))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .px(px(4.))
                    .overflow_hidden()
                    .cursor_text()
                    // Values that differ across the selected layers: "Mixed", muted.
                    .map(|d| match display.strip_prefix(crate::editor::MIXED) {
                        Some(_) => d.text_color(theme::muted()).child(crate::editor::MIXED),
                        None => d.text_color(theme::fg()).child(display.clone()),
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            this.begin_field_edit(spec.clone(), &display, window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            })
            // Override marker: clicking reverts this field to its value in the main format.
            .when_some(layer_id.clone().filter(|_| overridden), |d, layer| {
                let path = key_path;
                d.child(
                    div()
                        .id(SharedString::from(format!("reset-{key_path}-{key_comp:?}")))
                        .relative()
                        .child(crate::debug_control::target(format!(
                            "reset-{key_path}-{key_comp:?}"
                        )))
                        .group("reset")
                        .flex_none()
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .hover(|s| s.bg(theme::raised()))
                        .child(
                            div()
                                .size(px(6.))
                                .rounded_full()
                                .bg(theme::warn())
                                .group_hover("reset", |s| s.invisible()),
                        )
                        .child(
                            theme::icon("rotate-ccw", 11.)
                                .absolute()
                                .text_color(theme::warn())
                                .invisible()
                                .group_hover("reset", |s| s.visible()),
                        )
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.commit_field_edit(cx);
                            this.reset_overrides(&layer, Some(path));
                            cx.notify();
                        })),
                )
            })
            // Figma's ◇: add/remove a keyframe at the playhead, on values that can be keyframed
            // (not a text animator's settings or a fade).
            .when_some(
                layer_id.filter(|_| !is_time && motioon_model::path::info(key_path).keyframes),
                |d, key_layer| {
                    let path = key_path;
                    d.child(
                        div()
                            .id(SharedString::from(format!("key-{key_path}-{key_comp:?}")))
                            .relative()
                            .child(crate::debug_control::target(format!(
                                "key-{key_path}-{key_comp:?}"
                            )))
                            .flex_none()
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .hover(|s| s.bg(theme::raised()))
                            .child(
                                theme::icon(
                                    if key_here {
                                        "diamond-filled"
                                    } else {
                                        "diamond"
                                    },
                                    11.,
                                )
                                .text_color(if animated {
                                    theme::accent()
                                } else {
                                    theme::faint()
                                }),
                            )
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.commit_field_edit(cx);
                                this.toggle_keyframe(&key_layer, path);
                                cx.notify();
                            })),
                    )
                },
            )
            .into_any_element()
    }
}

impl InspectorCx {
    /// A number field whose display comes from `fmt`: the shared value across the
    /// selection, or Mixed (with the unit, so typing still knows the scale).
    fn shared_field(&self, spec: FieldSpec, cx: &mut Context<Editor>) -> AnyElement {
        let own =
            spec.show(crate::editor::field_number(&self.layer, &spec, self.local).unwrap_or(0.0));
        let shown: Vec<String> = self
            .group
            .iter()
            .filter(|(l, _)| crate::editor::shares_field(l, spec.path))
            .filter_map(|(l, t)| crate::editor::field_number(l, &spec, *t).map(|v| spec.show(v)))
            .collect();
        let display = if shown.iter().all(|s| *s == own) {
            own
        } else {
            format!("{}{}", crate::editor::MIXED, spec.mixed_mark())
        };
        self.field(spec, Shown::Text(display), cx, &self.layer)
    }

    /// The layer's value at `path` at the playhead.
    fn sample(&self, path: &str) -> Option<Value> {
        inspect::sample_layer_property(&self.layer, path, self.local).ok()
    }
}

/// A number out of a sampled value: the value itself, or component `i` of a vector.
fn value_num(v: Option<Value>, i: Option<usize>) -> f64 {
    match (v, i) {
        (Some(Value::Number(n)), None) => n.as_f64().unwrap_or(0.0),
        (Some(Value::Array(a)), Some(i)) => a.get(i).and_then(Value::as_f64).unwrap_or(0.0),
        _ => 0.0,
    }
}

fn field_spec(
    path: &'static str,
    component: Option<usize>,
    step: f64,
    label: &'static str,
) -> FieldSpec {
    FieldSpec::new(path, component, step, label)
}

/// `spec` kept inside the model's `limits` for its value.
fn limited(spec: FieldSpec, limits: motioon_model::Limits) -> FieldSpec {
    FieldSpec {
        min: Some(limits.min),
        max: Some(limits.max),
        ..spec
    }
}

impl Editor {
    /// The "?" button in the inspector header: shows value editing tips in a popover.
    pub(super) fn inspector_help(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.inspector.help_menu;
        let trigger = theme::icon_button("inspector-help", "circle-help", "Tips", true)
            .when(open, |d| d.bg(theme::card()));
        let set_open = |this: &mut Editor, open: bool, _: &mut Context<Editor>| {
            this.inspector.help_menu = open
        };
        if !open {
            return self
                .popup_menu("inspector-help-menu", trigger, None, 280., set_open, cx)
                .into_any_element();
        }
        let tip = |icon: &'static str, title: &'static str, body: &'static str| {
            div()
                .relative()
                .child(crate::debug_control::target(format!(
                    "inspector-tip:{title}"
                )))
                .flex()
                .gap(px(10.))
                .p(px(8.))
                .child(
                    div()
                        .pt(px(1.))
                        .child(theme::icon(icon, 14.).text_color(theme::muted())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::fg())
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .line_height(px(17.))
                                .text_color(theme::muted())
                                .child(body),
                        ),
                )
                .into_any_element()
        };
        let rows = vec![
            tip(
                "arrow-right-left",
                "Drag to change",
                "Drag a value's label horizontally (⇧ faster, ⌥ finer), or click the value and type.",
            ),
            tip(
                "layers",
                "Several layers",
                "With several layers selected, shared values show once (or Mixed) and edits apply to all.",
            ),
            tip(
                "diamond-filled",
                "Keyframe",
                "Changing an animated (◆) value updates the keyframe at the playhead or adds a new one.",
            ),
        ];
        self.popup_menu(
            "inspector-help-menu",
            trigger,
            Some(rows),
            280.,
            set_open,
            cx,
        )
        .into_any_element()
    }

    /// When no layer is selected (shadcn `Empty` layout): icon, title, description,
    /// shortcuts and a link to the Definitions panel.
    pub(super) fn inspector_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        // The essential shortcuts (all of them: Help ▸ Keyboard Shortcuts, ⌘/).
        let shortcut_rows: Vec<_> = crate::commands::SHEET
            .iter()
            .filter(|s| s.essential)
            .map(|s| crate::shortcuts::row(s, cx))
            .collect();
        let left_closed = !self.left_open;
        div()
            .flex_none()
            .min_h(px(420.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(20.))
            .px(px(8.))
            .py(px(24.))
            // Title block
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .max_w(px(280.))
                    .child(
                        div()
                            .size(px(40.))
                            .mb(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(theme::RADIUS_LG))
                            .bg(theme::card())
                            .child(theme::icon("layers", 20.).text_color(theme::fg2())),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::fg())
                            .child("No layer selected"),
                    )
                    .child(
                        div()
                            .text_size(px(theme::TEXT_XS))
                            .line_height(px(18.))
                            .text_color(theme::muted())
                            .text_center()
                            .child("Click a layer on the canvas or in the timeline to edit it. Drag a file onto the window to add an image, video or audio."),
                    ),
            )
            // Shortcuts
            .child(
                div()
                    .w_full()
                    .max_w(px(300.))
                    .flex()
                    .flex_col()
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(theme::RADIUS_LG))
                    .border_1()
                    .border_color(theme::border())
                    .children(shortcut_rows)
                    .child(
                        div()
                            .id("all-shortcuts")
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .justify_between()
                            // A command (it opens the shortcuts window), so a row like the
                            // others with a hover, not a link.
                            .relative()
                            .child(crate::debug_control::target("all-shortcuts"))
                            .mx(px(-6.))
                            .px(px(6.))
                            .rounded(px(theme::RADIUS))
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::fg())
                            .hover(|s| s.bg(theme::hover()))
                            .child("All keyboard shortcuts…")
                            .child(theme::kbd_group(&crate::commands::key_caps(
                                &crate::commands::KeyboardShortcuts,
                                cx,
                            )))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(crate::commands::KeyboardShortcuts), cx)
                            }),
                    ),
            )
            // Link to Definitions
            .when(left_closed, |d| {
                d.child(
                    theme::labelled_button("open-definitions", "braces", "Open project", true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_left(crate::editor::LeftTab::Project);
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    /// With nothing selected, the composition's own values (first: how long it is).
    fn composition_inspector(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(comp) = self.open_comp(&self.base) else {
            return div().into_any_element();
        };
        let duration = self.fields_cx().field(
            FieldSpec {
                min: Some(0.1),
                is_time: true,
                ..FieldSpec::of_composition(crate::editor::COMP_DURATION, 0.01, "Duration")
            },
            comp.duration.as_secs_f64(),
            cx,
            Of::Composition,
        );
        // Its sound: how loud the mix is, and bringing it to where platforms play.
        let sound = self.base.has_sound(comp).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(crate::ui::section("Sound"))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().child(self.job_button(
                            "measure-loudness",
                            "Measure loudness",
                            cx,
                            |e| e.measure_loudness(),
                        )))
                        .child(div().flex_1().min_w_0().child(self.job_button(
                            "normalize-loudness",
                            "To \u{2212}14 LUFS",
                            cx,
                            |e| e.normalize_loudness(motioon_media::SOCIAL_LUFS),
                        ))),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child("TikTok, Reels and YouTube play at about \u{2212}14 LUFS: every sound is turned up or down together."),
                )
        });
        let linked = self.session.locked().workspace().is_some();
        let component_ids = self
            .session
            .locked()
            .workspace()
            .map(|w| {
                w.workspace()
                    .components
                    .iter()
                    .map(|c| (c.id.clone(), c.name.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let loop_on = comp.seamless_loop;
        let current = comp.id.clone();
        // A setting, not an action: it says the video is made to repeat. Nothing in playback
        // or export reads it; the motion review then also checks the end-to-start seam.
        let loop_btn = div()
            .id("seamless-loop")
            .relative()
            .child(crate::debug_control::target("seamless-loop"))
            .px(px(10.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .rounded(px(8.))
            .bg(theme::card())
            .hover(|s| s.bg(theme::hover()))
            .group_tooltip(
                "inspector",
                "The video is meant to repeat: playback and export don't change, and the motion review also checks that the last frame flows into the first",
            )
            .child(div().flex().items_center().gap(px(8.)).child(div().flex_1().text_size(px(12.5)).child("Made to loop")).child(div().relative().child(crate::debug_control::target("seamless-loop-switch")).child(theme::switch("seamless-loop-switch", loop_on, false))))
            .child(div().text_size(px(11.)).text_color(theme::muted()).child("Checks the end flows into the start"))
            .on_click(cx.listener(move |this, _, _, cx| {
                let command = motioon_model::Command::SetCompValue {
                    comp: current.clone(), path: "seamless_loop".into(), value: serde_json::json!(!loop_on),
                };
                if this.run(if loop_on { "Not made to loop" } else { "Made to loop" }, [command]) {
                    this.sync_from_session();
                }
                cx.notify();
            }));
        let components = linked.then(|| {
            // What each button saves, by name: the open composition, or the storyboard scene
            // under the playhead (none there: it says so instead of failing on a click).
            let comp_name = if comp.name.is_empty() { comp.id.0.clone() } else { comp.name.clone() };
            let scene = comp.scenes.iter().rev().find(|s| s.start <= self.time()).map(|s| s.name.clone());
            let save = |id: &'static str, label: String, enabled: bool, at_scene: bool, cx: &mut Context<Self>| {
                theme::labelled_button(id, "tab-components", label, enabled)
                    .relative()
                    .w_full()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if enabled {
                            this.save_visible_component(at_scene);
                        }
                        cx.notify();
                    }))
            };
            div().flex().flex_col().gap(px(5.)).child(crate::ui::section("Components"))
                .child(div().text_size(px(11.)).line_height(px(15.)).text_color(theme::muted()).child(
                    "Save a piece of this video to the workspace's Components, to use again in any of its projects (you, or the agent).",
                ))
                .child(save("save-composition-component", format!("Save \u{201c}{comp_name}\u{201d} as a component"), true, false, cx))
                .child(save(
                    "save-scene-component",
                    match &scene {
                        Some(name) => format!("Save scene \u{201c}{name}\u{201d} as a component"),
                        None => "Save a scene: put the playhead in one".to_string(),
                    },
                    scene.is_some(),
                    true,
                    cx,
                ))
                .children(component_ids.into_iter().map(|(id, name)| {
                    let label = format!("Insert {}", if name.is_empty() { &id } else { &name });
                    div().id(SharedString::from(format!("insert-component-{id}")))
                        .px(px(6.)).py(px(4.)).text_size(px(11.)).hover(|d| d.bg(theme::hover()))
                        .child(label).on_click(cx.listener(move |this, _, _, cx| {
                            let Some((runtime, tools)) = this.tools() else {
                                this.notify_error("Components need the built-in server, which is not running");
                                return;
                            };
                            let result = runtime.block_on(tools.insert_workspace_component(
                                this.comp_id().0, id.clone(), this.time().to_string(),
                            ));
                            match result {
                                Ok(_) => this.sync_from_session(),
                                Err(e) => this.notify_error(e),
                            }
                            cx.notify();
                        }))
                }))

        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(crate::ui::section("Composition"))
            .child(
                div()
                    .relative()
                    .child(crate::debug_control::target("comp-duration"))
                    .child(duration),
            )
            .child(loop_btn)
            .children(components)
            .children(sound)
            .into_any_element()
    }

    pub(super) fn inspector(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // The Tab order is collected from scratch on every draw.
        self.field_order.borrow_mut().clear();
        let panel = div()
            .id("inspector")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .overflow_y_scroll()
            .track_scroll(&self.inspector_scroll)
            .child(self.smooth.area(&self.inspector_scroll));

        let selected = self
            .selection
            .as_ref()
            .and_then(|id| self.project.find_layer(id))
            .map(|(comp, i)| comp.layers[i].clone());

        // The scrollbar lies over the scrolling box, not in it: a full-size overlay inside the
        // padded box made its content 24 px taller than the box, so an inspector that fits
        // still scrolled.
        let Some(layer) = selected else {
            return div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    panel
                        .child(self.composition_inspector(cx))
                        .child(self.background_row(cx))
                        .child(self.inspector_empty(cx))
                        .child(end_mark()),
                )
                .child(crate::smooth_scroll::scrollbar(
                    "inspector-scrollbar",
                    &self.inspector_scroll,
                ))
                .into_any_element();
        };

        let local = self.time() - layer.start;
        let active = self
            .open_comp(&self.project)
            .is_some_and(|comp| layer.is_active(self.time(), comp.duration));

        let mut rows = Rows::default();
        let ix = InspectorCx {
            layer: layer.clone(),
            local,
            group: if self.multi.is_empty() {
                Vec::new()
            } else {
                self.selection_in_order()
                    .iter()
                    .filter_map(|id| {
                        let (comp, i) = self.project.find_layer(id)?;
                        Some((comp.layers[i].clone(), self.layer_local(id)?))
                    })
                    .collect()
            },
            overridden_paths: if self.is_primary_format() {
                Vec::new()
            } else {
                self.format()
                    .overrides
                    .iter()
                    .filter(|o| o.layer == layer.id)
                    .map(|o| o.path.clone())
                    .collect()
            },
            fields: self.fields_cx(),
        };
        let group = &ix.group;

        if !self.is_primary_format() {
            let target = self.format().display_name().to_string();
            let count = ix.overridden_paths.len();
            let reset_id = layer.id.clone();
            rows.push(
                div()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .rounded_md()
                    .bg(theme::warn_bg())
                    .border_1()
                    .border_color(theme::warn())
                    .text_size(px(12.))
                    .text_color(theme::warn())
                    .child(format!(
                        "You're in the {target} format: position, size and scale change only here (marked with ●; click to reset); effects, colors and text change in every format."
                    ))
                    .when(count > 0, |d| {
                        d.child(
                            div()
                                .id("reset-all-overrides")
                                .relative()
                                .child(crate::debug_control::target("reset-all-overrides"))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .font_weight(FontWeight::MEDIUM)
                                .hover(|s| {
                                    theme::state_text(s, theme::fg(), None, Some(FontWeight::MEDIUM))
                                })
                                .child(theme::icon("rotate-ccw", 11.).text_color(theme::warn()))
                                .child(theme::mixed(format!(
                                    "Reset this layer's {}", crate::theme::count(count, "override")
                                )))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.reset_overrides(&reset_id, None);
                                    cx.notify();
                                })),
                        )
                    })
                    .into_any_element(),
            );
        }
        if let Some(editor) = self.easing_editor(&layer, cx) {
            rows.push(
                div()
                    .h(px(1.))
                    .mx(px(-12.))
                    .mt(px(6.))
                    .bg(theme::border())
                    .into_any_element(),
            );
            rows.push(editor);
        }
        rows.push(section_with("Timing", false));
        rows.half(ix.shared_field(
            FieldSpec {
                is_time: true,
                min: Some(0.0),
                ..field_spec("start", None, 0.01, "Start")
            },
            cx,
        ));
        // How long it lasts; without a duration of its own it runs to the composition's end.
        rows.half(ix.field(
            FieldSpec {
                is_time: true,
                min: Some(0.1),
                ..field_spec("duration", None, 0.01, "Duration")
            },
            layer.duration.map_or_else(
                || Shown::Text("To end".into()),
                |d| Shown::Value(d.as_secs_f64()),
            ),
            cx,
            &layer,
        ));
        // How fast it plays: a part of its timing for media and compositions.
        match &layer.kind {
            LayerKind::Video(v) => rows.push(self.speed_row(&layer, &v.speed, true, cx)),
            LayerKind::Audio(a) => rows.push(self.speed_row(&layer, &a.speed, true, cx)),
            LayerKind::Precomp(p) => rows.push(self.speed_row(
                &layer,
                &motioon_model::Property::Static(p.speed),
                false,
                cx,
            )),
            _ => {}
        }
        // How it comes and goes, beside when.
        if layer.is_drawn() && layer.mask.is_none() {
            rows.extend(self.transition_rows(&layer, cx));
        }

        self.inspector_transform(&ix, &mut rows, cx);
        self.inspector_kind(&ix, &mut rows, cx);
        self.inspector_effects(&ix, &mut rows, cx);
        self.inspector_expressions(&ix, &mut rows, cx);
        // Motion recipes: a choreography over the selected layers, now and then; closed until
        // asked for, and only for layers that are seen.
        let motion_open = self.inspector.motion_open;
        let mut motion: Vec<AnyElement> = Vec::new();
        if motion_open && layer.is_drawn() {
            motion.push(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(
                        crate::home_ui::small_btn(
                            "motion-role-timing",
                            "Role timing",
                            self.inspector.role_timing,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.inspector.role_timing = !this.inspector.role_timing;
                            cx.notify();
                        })),
                    )
                    // A field like the Inspector's others, not text floating beside the button.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(28.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(theme::RADIUS))
                            .bg(theme::card())
                            .kit_no_tabs()
                            .child(crate::kit_field::input(&self.inspector.motion_hold, 12.)),
                    )
                    .into_any_element(),
            );
            const ROLES: &[motioon_model::motion::MotionRole] =
                motioon_model::motion::MotionRole::ALL;
            if self.inspector.role_timing {
                for (i, id) in self.selection_in_order().into_iter().enumerate() {
                    let index = self
                        .inspector
                        .roles
                        .get(&id)
                        .copied()
                        .unwrap_or(usize::from(i != 0));
                    let name = self.project.find_layer(&id).map_or_else(
                        || id.to_string(),
                        |(c, n)| {
                            let name = &c.layers[n].name;
                            if name.is_empty() {
                                id.to_string()
                            } else {
                                name.clone()
                            }
                        },
                    );
                    motion.push(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .child(
                                crate::home_ui::small_btn(
                                    format!("motion-role:{id}"),
                                    ROLES[index].id(),
                                    false,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.inspector
                                            .roles
                                            .insert(id.clone(), (index + 1) % ROLES.len());
                                        cx.notify();
                                    },
                                )),
                            )
                            .into_any_element(),
                    );
                }
            }
            let buttons = motioon_model::motion::MotionRecipe::ALL.iter().map(|r| {
                let (recipe, about, label) = (r.id(), r.about(), r.label());
                div()
                    .id(SharedString::from(format!("motion-{recipe}")))
                    .relative()
                    .child(crate::debug_control::target(format!("motion:{recipe}")))
                    .px(px(7.))
                    .py(px(4.))
                    .rounded(px(5.))
                    .bg(theme::card())
                    .text_size(px(11.))
                    .hover(|d| d.bg(theme::hover()))
                    .group_tooltip("inspector", about)
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let hold = this.inspector.motion_hold.read(cx).value();
                        let min_hold = if hold.trim().is_empty() {
                            None
                        } else {
                            match hold.trim().parse::<Time>() {
                                Ok(value) => Some(value),
                                Err(_) => {
                                    this.notify_error(
                                        "Invalid minimum hold: enter a time such as 500ms or 1s",
                                    );
                                    cx.notify();
                                    return;
                                }
                            }
                        };
                        let from = this.time();
                        let (motion, request) = {
                            let session = this.session.locked();
                            let motion = session
                                .workspace()
                                .map(|w| w.workspace().motion.clone())
                                .unwrap_or_default();
                            let targets = this
                                .selection_in_order()
                                .into_iter()
                                .enumerate()
                                .map(|(i, layer)| {
                                    let role = this.inspector.role_timing.then(|| {
                                        let index = this
                                            .inspector
                                            .roles
                                            .get(&layer)
                                            .copied()
                                            .unwrap_or(usize::from(i != 0));
                                        ROLES[index].id().into()
                                    });
                                    motioon_model::motion::Target {
                                        layer,
                                        role,
                                        group: None,
                                    }
                                })
                                .collect();
                            let to = this.open_comp(&this.project).map_or(from, |c| {
                                (from + Time::from_secs_f64(1.2)).min(c.duration)
                            });
                            let format =
                                (!this.is_primary_format()).then(|| this.format().id.clone());
                            (
                                motion,
                                motioon_model::motion::Request {
                                    recipe: recipe.into(),
                                    targets,
                                    from,
                                    to,
                                    format,
                                    role_timing: this.inspector.role_timing,
                                    min_hold,
                                },
                            )
                        };
                        let result = motioon_model::motion::commands(
                            &this.base,
                            &this.inherited,
                            &motion,
                            request,
                        );
                        match result {
                            Ok(commands) => {
                                if this.run(label, commands) {
                                    this.sync_from_session();
                                }
                            }
                            Err(e) => this.notify_error(e),
                        }
                        cx.notify();
                    }))
            });
            motion.push(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(buttons)
                    .into_any_element(),
            );
        }
        if layer.is_drawn() {
            rows.push(crate::ui::collapsible_section(
                "motion-recipes",
                "Motion recipes",
                motion_open,
                |this, _| this.inspector.motion_open = !this.inspector.motion_open,
                motion,
                cx,
            ));
        }
        // Jobs that make something of the layer, used now and then: closed until opened.
        let tools = self.inspector_tools(&layer, cx);
        if !tools.is_empty() {
            rows.push(crate::ui::collapsible_section(
                "layer-tools",
                "Tools",
                self.inspector.tools_open,
                |this, _| this.inspector.tools_open = !this.inspector.tools_open,
                if self.inspector.tools_open {
                    tools
                } else {
                    Vec::new()
                },
                cx,
            ));
        }

        let display_name = if layer.name.is_empty() {
            layer.id.to_string()
        } else {
            layer.name.clone()
        };
        let adjust_name = display_name.clone();
        // Multi-selection: "3 layers"; the subtitle names the primary layer, whose values the
        // sections that aren't shared show.
        let many = (group.len() > 1).then_some(group.len());
        let (title, subtitle, icon) = match many {
            Some(n) => (
                format!("{n} layers"),
                SharedString::from(format!("Primary: {display_name}")),
                "layers",
            ),
            None => (
                display_name,
                crate::presentation::layer_label(&layer).into(),
                crate::presentation::layer_icon(&layer),
            ),
        };
        // The layer header is outside the scrolled content (always visible, sticky): an icon box
        // showing the type, name and type; the Assistant button on the right.
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(10.))
                    .bg(theme::card())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .size(px(34.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(theme::RADIUS_LG))
                            .bg(theme::raised())
                            .child(theme::icon(icon, 16.).text_color(theme::fg2())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::fg())
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::muted())
                                    .child(subtitle)
                                    .when(many.is_none() && layer.hidden, |d| {
                                        d.child(theme::badge(
                                            "Hidden",
                                            theme::muted(),
                                            theme::card(),
                                        ))
                                    })
                                    .when(many.is_none() && !active && !layer.hidden, |d| {
                                        d.child(theme::badge(
                                            "not visible now",
                                            theme::warn(),
                                            theme::warn_bg(),
                                        ))
                                    }),
                            ),
                    )
                    // Adjust with AI: prepares the Assistant for this layer.
                    .child(
                        div()
                            .id("adjust-ai")
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(10.))
                            .h(px(28.))
                            // A secondary action: an outline button, the inspector's
                            // emphasis left to the layer's own values.
                            .rounded(px(theme::RADIUS))
                            .border_1()
                            .border_color(theme::border())
                            .hover(|s| s.bg(theme::hover()))
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::fg())
                            .tooltip(theme::tooltip("Ask the assistant about this layer"))
                            .child(theme::icon("sparkles", 13.).text_color(theme::accent_text()))
                            .child("Prompt")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.right_tab = RightTab::Assistant;
                                let prompt = format!("Layer \"{adjust_name}\": ");
                                this.assistant
                                    .input
                                    .update(cx, |input, cx| input.set_value(prompt, window, cx));
                                let focus = gpui::Focusable::focus_handle(
                                    this.assistant.input.read(cx),
                                    cx,
                                );
                                window.focus(&focus, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(crate::debug_control::target("layer-inspector-scroll"))
                    .child(panel.children(rows.into_elements()).child(end_mark()))
                    .child(crate::smooth_scroll::scrollbar(
                        "inspector-scrollbar",
                        &self.inspector_scroll,
                    )),
            )
            .into_any_element()
    }

    /// Position, scale, rotation, anchor and opacity (not for audio layers: they are not drawn).
    fn inspector_transform(&mut self, ix: &InspectorCx, rows: &mut Rows, cx: &mut Context<Self>) {
        let layer = &ix.layer;
        let drawn = layer.is_drawn();
        // Audio layers are not drawn: transform and visual effects are meaningless.
        if drawn {
            let whole = Digits::Fixed(0);
            rows.push(section("Transform"));
            rows.push(sub_label("Position"));
            rows.half(ix.shared_field(
                field_spec("transform.position", Some(0), 1.0, "Position X").digits(whole),
                cx,
            ));
            rows.half(ix.shared_field(
                field_spec("transform.position", Some(1), 1.0, "Position Y").digits(whole),
                cx,
            ));
            rows.push(sub_label("Scale"));
            rows.half(
                ix.shared_field(field_spec("transform.scale", Some(0), 0.005, "Scale X"), cx),
            );
            rows.half(
                ix.shared_field(field_spec("transform.scale", Some(1), 0.005, "Scale Y"), cx),
            );
            rows.lock(self.ratio_lock_button(&layer.id, "transform.scale", cx));
            rows.push(sub_label("Rotation"));
            rows.half(ix.shared_field(
                field_spec("transform.rotation", None, 0.5, "Rotation").digits(Digits::Fixed(1)),
                cx,
            ));
            rows.push(sub_label("Anchor point"));
            // Anchor (transform origin): percent relative to the content box; position compensated.
            // 3×3 quick picker on the left, X and Y stacked on its right.
            let anchor = ix.sample("transform.anchor");
            let anchor_x = ix.field(
                field_spec("transform.anchor", Some(0), 0.0, "Anchor X"),
                value_num(anchor.clone(), Some(0)),
                cx,
                layer,
            );
            let anchor_y = ix.field(
                field_spec("transform.anchor", Some(1), 0.0, "Anchor Y"),
                value_num(anchor, Some(1)),
                cx,
                layer,
            );
            rows.push(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(self.anchor_grid(&layer.id, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(anchor_x)
                            .child(anchor_y),
                    )
                    .into_any_element(),
            );
            // How it is composited, apart from where it is: opacity, blend, mask, motion blur.
            rows.push(section("Layer"));
            rows.push(crate::ui::sub_labels("Opacity", "Blend"));
            rows.half(ix.shared_field(
                FieldSpec {
                    min: Some(0.0),
                    max: Some(1.0),
                    ..field_spec("opacity", None, 0.005, "Opacity")
                },
                cx,
            ));
            rows.half(self.blend_dropdown(layer, cx));
            if ix.group.len() <= 1 {
                for row in self.mask_rows(layer, cx) {
                    rows.push(row);
                }
                rows.extend(self.motion_blur_rows(layer, cx));
            }
        }
    }

    /// The section of the layer's own kind: text, shape, image, video, audio, captions, precomp or particles.
    fn inspector_kind(&mut self, ix: &InspectorCx, rows: &mut Rows, cx: &mut Context<Self>) {
        match &ix.layer.kind {
            LayerKind::Text(t) => self.inspector_text(ix, t, rows, cx),
            LayerKind::Shape(s) => self.inspector_shape(ix, s, rows, cx),
            LayerKind::Null => {}
            LayerKind::Image(i) => self.inspector_image(ix, i, rows, cx),
            LayerKind::Video(v) => self.inspector_video(ix, v, rows, cx),
            LayerKind::Audio(_) => self.inspector_audio(ix, rows, cx),
            LayerKind::Captions(cap) => self.inspector_captions(ix, cap, rows, cx),
            LayerKind::Precomp(p) => {
                rows.push(section("Precomp"));
                for row in self.precomp_inspector_rows(&ix.layer, &p.comp, cx) {
                    rows.push(row);
                }
                let (id, looping) = (ix.layer.id.clone(), p.looping);
                rows.push(
                    crate::shape_ui::check_row("precomp-loop", "Loop", looping)
                        .relative()
                        .child(crate::debug_control::target("precomp-loop"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let edit = Edit::set(&id, "loop", serde_json::Value::Bool(!looping));
                            this.run("Loop", [edit]);
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            LayerKind::Particles(part) => self.inspector_particles(ix, part, rows, cx),
        }
    }

    /// Text: size, content, fills, outline, styled parts and text animation.
    fn inspector_text(
        &mut self,
        ix: &InspectorCx,
        t: &motioon_model::TextLayer,
        rows: &mut Rows,
        cx: &mut Context<Self>,
    ) {
        let (layer, local) = (&ix.layer, ix.local);
        // The rows built in other modules take the field builder as a function.
        let field = |spec: FieldSpec, shown: Shown, cx: &mut Context<Self>, layer: &Layer| {
            ix.field(spec, shown, cx, layer)
        };
        rows.push(section("Text"));
        rows.push(self.text_content_row(layer, cx));
        // Typography, laid out the way type panels are: the family across, the style next
        // to the size, the spacing pair, then how the lines sit.
        rows.push(section("Typography"));
        // As the document has it: a brand role is a role here, not the family it stands for.
        let font = self.document_font(layer, &t.font);
        rows.push(self.font_family_row(layer, &font, cx));
        rows.half(self.font_style_box(&font, cx));
        // The size binds to a brand type size (or a number variable).
        let size = ix.field(
            FieldSpec {
                min: Some(1.0),
                ..field_spec("size", None, 0.5, "Size").digits(Digits::Fixed(0))
            },
            value_num(ix.sample("size"), None),
            cx,
            layer,
        );
        rows.half(self.bindable_number(size, &layer.id, "size", cx));
        rows.half(ix.field(
            FieldSpec {
                min: Some(0.5),
                max: Some(4.0),
                ..field_spec("line_height", None, 0.01, "Line height")
            },
            t.line_height,
            cx,
            layer,
        ));
        rows.half(ix.field(
            field_spec("letter_spacing", None, 0.1, "Spacing"),
            value_num(ix.sample("letter_spacing"), None),
            cx,
            layer,
        ));
        // Lines break at this width; without one, only where the text has a line break
        // (⇧↵ while typing). 0 takes the width away again. Alone on its row: the whole
        // width (in the row a pair sits in, so it is as tall), its long name leaving room.
        let wrap = ix.field(
            FieldSpec {
                min: Some(0.0),
                ..field_spec("max_width", None, 1.0, "Wrap width")
            },
            t.max_width
                .map_or_else(|| Shown::Text("Auto".to_string()), Shown::Value),
            cx,
            layer,
        );
        rows.push(
            div()
                .w_full()
                .flex_none()
                .flex()
                .items_center()
                .child(div().flex_1().min_w_0().child(wrap))
                .into_any_element(),
        );
        rows.push(sub_label("Alignment"));
        rows.push(crate::shape_ui::segments(
            "text-align",
            &motioon_model::TextAlign::ALL
                .iter()
                .map(|a| (a.id(), a.label()))
                .collect::<Vec<_>>(),
            t.align.id(),
            |this, value| {
                this.set_layer_field("Text alignment", "align", Value::String(value.into()));
            },
            cx,
        ));
        // Decoration, case and numbers: set now and then, behind a disclosure whose title
        // says what is set (so a set one is not hidden).
        let open = self.inspector.type_more_open;
        let mut set: Vec<&str> = Vec::new();
        if t.decoration != motioon_model::TextDecoration::None {
            set.push(crate::presentation::decoration_short(t.decoration));
        }
        if t.case != motioon_model::TextCase::None {
            set.push(crate::presentation::case_short(t.case));
        }
        if t.tabular_numbers {
            set.push("Tabular");
        }
        let title = if set.is_empty() {
            "Decoration, case, numbers".to_string()
        } else {
            format!("Decoration, case, numbers: {}", set.join(", "))
        };
        let mut more: Vec<AnyElement> = Vec::new();
        if open {
            more.push(sub_label("Decoration"));
            more.push(crate::shape_ui::segments(
                "text-decoration",
                &motioon_model::TextDecoration::ALL
                    .iter()
                    .map(|&d| (d.id(), crate::presentation::decoration_short(d)))
                    .collect::<Vec<_>>(),
                t.decoration.id(),
                |this, value| {
                    this.set_layer_field(
                        "Text decoration",
                        "decoration",
                        Value::String(value.into()),
                    );
                },
                cx,
            ));
            more.push(sub_label("Case"));
            more.push(crate::shape_ui::segments(
                "text-case",
                &motioon_model::TextCase::ALL
                    .iter()
                    .map(|&c| (c.id(), crate::presentation::case_short(c)))
                    .collect::<Vec<_>>(),
                t.case.id(),
                |this, value| {
                    this.set_layer_field("Text case", "case", Value::String(value.into()));
                },
                cx,
            ));
            // Tabular: every digit as wide, so a counting number does not shift sideways.
            more.push(sub_label("Numbers"));
            more.push(crate::shape_ui::segments(
                "text-numbers",
                &[("proportional", "Proportional"), ("tabular", "Tabular")],
                if t.tabular_numbers {
                    "tabular"
                } else {
                    "proportional"
                },
                |this, value| {
                    this.set_layer_field(
                        "Text numbers",
                        "tabular_numbers",
                        Value::Bool(value == "tabular"),
                    );
                },
                cx,
            ));
        }
        rows.push(crate::ui::disclosure(
            "type-more",
            title,
            open,
            |this, _| this.inspector.type_more_open = !this.inspector.type_more_open,
            more,
            cx,
        ));
        // Text on a path: a line to start from (an arc over the text, a circle it runs
        // round, a wave), moved along with Offset and run the other way with Direction. A
        // path's points are edited on the canvas, as a path layer's are.
        let on_points = matches!(
            t.path.as_ref().map(|p| &p.shape),
            Some(motioon_model::Shape::Path { .. })
        );
        if on_points {
            let editing = self.path_edit.as_ref().is_some_and(|e| e.layer == layer.id);
            let id = layer.id.clone();
            rows.push(section_action(
                "Path",
                crate::shape_ui::icon_toggle(
                    "text-path-edit",
                    "pen-line",
                    editing,
                    if editing {
                        crate::commands::with_keys(
                            "Finish editing",
                            &crate::commands::EditSelected,
                            cx,
                        )
                    } else {
                        "Edit points".to_string()
                    },
                )
                .child(crate::debug_control::target("text-path-edit"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if editing {
                        this.path_edit = None;
                    } else {
                        this.enter_path_edit(&id);
                    }
                    cx.notify();
                }))
                .into_any_element(),
            ));
        } else {
            rows.push(section("Path"));
        }
        rows.push(crate::shape_ui::segments(
            "text-path",
            &[
                ("none", "Straight"),
                ("arc", "Arc"),
                ("circle", "Circle"),
                ("wave", "Wave"),
            ],
            text_path_kind(t),
            |this, value| this.set_text_path(value),
            cx,
        ));
        if t.path.is_none() && t.curve != motioon_model::Property::Static(0.0) {
            // How far the arc bends, in degrees of a circle: negative the other way, 360 a
            // full circle. Animated from 0, the text bends from straight.
            rows.half(ix.field(
                FieldSpec {
                    min: Some(-motioon_model::TEXT_CURVE_MAX),
                    max: Some(motioon_model::TEXT_CURVE_MAX),
                    ..field_spec("curve", None, 1.0, "Curve")
                },
                value_num(ix.sample("curve"), None),
                cx,
                layer,
            ));
        }
        if let Some(path) = &t.path {
            rows.half(ix.field(
                field_spec("path.offset", None, 0.005, "Offset"),
                value_num(ix.sample("path.offset"), None),
                cx,
                layer,
            ));
            rows.push(sub_label("Direction"));
            rows.push(crate::shape_ui::segments(
                "text-path-direction",
                &[("along", "Along"), ("flip", "Reversed")],
                if path.flip { "flip" } else { "along" },
                |this, value| {
                    this.set_layer_field(
                        "Text path direction",
                        "path.flip",
                        Value::Bool(value == "flip"),
                    );
                },
                cx,
            ));
            for row in self.point_rows(layer, local, &field, cx) {
                rows.push(row);
            }
        }
        rows.extend(self.paint_rows(layer, PaintList::Fills, &t.fills, local, &field, cx));
        rows.extend(self.paint_rows(layer, PaintList::Strokes, &t.strokes, local, &field, cx));
        rows.extend(self.text_stroke_rows(layer, t, local, &field, cx));
        rows.extend(self.text_span_rows(layer, t, cx));
        let current = t.animators.clone();
        rows.push(crate::ui::optional_section(
            "Text animation",
            self.text_anim_button(&current, cx),
            current.is_empty(),
        ));
        if !current.is_empty() {
            // The current animation: a preset's icon and name, or "Custom" for animators
            // that match no preset (written by the assistant or by hand).
            let (icon, label) = match motioon_model::preset_of(&current) {
                Some((p, edited)) => {
                    let (icon, label) = crate::presentation::text_preset_look(p.name);
                    let label = if edited {
                        format!("{label} · Edited")
                    } else {
                        label.to_string()
                    };
                    (icon, label)
                }
                None => (
                    "type",
                    format!(
                        "Custom ({})",
                        crate::theme::count(current.len(), "animator")
                    ),
                ),
            };
            rows.push(
                div()
                    .w_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(theme::icon(icon, 14.).text_color(theme::fg2()))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::fg())
                            .child(label),
                    )
                    .child(
                        theme::icon_button(
                            "text-anim-remove",
                            "trash-2",
                            "Remove text animation",
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let before = this.doc_revision();
                            this.set_text_animators("Remove text animation", Vec::new());
                            this.offer_undo_since(before, "Removed text animation");
                            cx.notify();
                        })),
                    )
                    .into_any_element(),
            );
            rows.extend(self.text_anim_rows(layer, &current, &field, cx));
        }
    }

    /// Shape: its geometry, fills and strokes.
    fn inspector_shape(
        &mut self,
        ix: &InspectorCx,
        s: &motioon_model::ShapeLayer,
        rows: &mut Rows,
        cx: &mut Context<Self>,
    ) {
        let (layer, local) = (&ix.layer, ix.local);
        // The rows built in other modules take the field builder as a function.
        let field = |spec: FieldSpec, shown: Shown, cx: &mut Context<Self>, layer: &Layer| {
            ix.field(spec, shown, cx, layer)
        };
        rows.push(self.shape_section(layer, s, cx));
        if !matches!(s.shape, Shape::Path { .. }) {
            rows.push(sub_label("Size"));
            let sz = ix.sample("shape.size");
            rows.half(ix.field(
                FieldSpec {
                    min: Some(0.0),
                    ..field_spec("shape.size", Some(0), 1.0, "Width").digits(Digits::Fixed(0))
                },
                value_num(sz.clone(), Some(0)),
                cx,
                layer,
            ));
            rows.half(ix.field(
                FieldSpec {
                    min: Some(0.0),
                    ..field_spec("shape.size", Some(1), 1.0, "Height").digits(Digits::Fixed(0))
                },
                value_num(sz, Some(1)),
                cx,
                layer,
            ));
            rows.lock(self.ratio_lock_button(&layer.id, "shape.size", cx));
        }
        rows.extend(self.shape_rows(layer, s, local, &field, cx));
        rows.extend(self.paint_rows(layer, PaintList::Fills, &s.fills, local, &field, cx));
        rows.extend(self.paint_rows(layer, PaintList::Strokes, &s.strokes, local, &field, cx));
        rows.extend(self.stroke_rows(layer, s, local, &field, cx));
    }

    /// Image: the asset and the subject cut-out.
    fn inspector_image(
        &mut self,
        ix: &InspectorCx,
        i: &motioon_model::ImageLayer,
        rows: &mut Rows,
        cx: &mut Context<Self>,
    ) {
        let layer = &ix.layer;
        rows.push(section("Image"));
        let (name, size) = match self.project.asset(&i.asset) {
            Some(a) => (
                if a.name.is_empty() {
                    a.id.to_string()
                } else {
                    a.name.clone()
                },
                if a.width > 0 {
                    format!("{}×{}", a.width, a.height)
                } else {
                    String::new()
                },
            ),
            None => (format!("Missing asset '{}'", i.asset), String::new()),
        };
        rows.push(theme::info_row("image", name, size, None));
        let id = layer.id.clone();
        rows.push(
            self.job_button("lift", "Lift subject (remove background)", cx, move |e| {
                e.lift_layer(id.clone())
            }),
        );
        rows.extend(self.job_status());
    }

    /// Video: its sound, when it has one (its picture tools are under Tools).
    fn inspector_video(
        &mut self,
        ix: &InspectorCx,
        v: &motioon_model::VideoLayer,
        rows: &mut Rows,
        cx: &mut Context<Self>,
    ) {
        // Its sound, as an audio layer's, only when it has one.
        if self.project.asset(&v.asset).is_some_and(|a| a.has_sound()) {
            rows.push(section("Sound"));
            self.sound_rows(ix, rows, cx);
            if self.can_detach_audio() {
                rows.push(
                    theme::labelled_button(
                        "detach-audio",
                        "unlink-2",
                        "Detach audio to layer",
                        true,
                    )
                    .w_full()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.detach_audio_selection();
                        cx.notify();
                    }))
                    .into_any_element(),
                );
            }
        }
        rows.extend(self.job_status());
    }

    /// What can be made of the layer by a job: a video's subject lifted, reframed or fitted
    /// to a format, and a sound's captions, beats and cut pauses. Empty for other kinds.
    fn inspector_tools(&self, layer: &Layer, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut tools = Vec::new();
        if let LayerKind::Video(_) = &layer.kind {
            let lift = layer.id.clone();
            tools.push(self.job_button(
                "lift",
                "Lift subject (text can go behind it)",
                cx,
                move |e| e.lift_layer(lift.clone()),
            ));
            if !self.project.is_main_format(&self.format_id) && layer.parent.is_none() {
                let id = layer.id.clone();
                tools.push(self.job_button(
                    "reframe",
                    "Reframe to this format (track subject)",
                    cx,
                    move |e| e.reframe_layer(id.clone()),
                ));
                let id = layer.id.clone();
                tools.push(self.job_button(
                    "fit-blur",
                    "Fit whole over a blurred copy",
                    cx,
                    move |e| e.fit_layer_with_blur(id.clone()),
                ));
            } else if self.project.formats.len() > 1 {
                tools.push(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child("Pick another format above to reframe to it.")
                        .into_any_element(),
                );
            }
        }
        if layer.clip().is_some_and(|c| c.has_sound(&self.project)) {
            tools.push(self.audio_buttons(&layer.id, cx));
        }
        tools
    }

    /// A sound's own rows, for an audio layer and a video with sound alike: volume, pitch
    /// (and keeping it at another speed), fades, and the equalizer, compressor and reverb
    /// behind "Sound effects".
    fn sound_rows(&mut self, ix: &InspectorCx, rows: &mut Rows, cx: &mut Context<Self>) {
        let layer = &ix.layer;
        let Some(clip) = layer.clip() else {
            return;
        };
        let (speed, keep_pitch, pitch) = (clip.speed.clone(), clip.keep_pitch, clip.pitch);
        let (fades, eases) = (
            (clip.fade_in, clip.fade_out),
            (clip.fade_in_ease, clip.fade_out_ease),
        );
        let (eq, compressor, reverb) = match &layer.kind {
            LayerKind::Video(v) => (v.eq, v.compressor, v.reverb),
            LayerKind::Audio(a) => (a.eq, a.compressor, a.reverb),
            _ => return,
        };
        rows.push(self.volume_row(layer, value_num(ix.sample("volume"), None), cx));
        rows.push(self.pitch_row(layer, pitch, cx));
        rows.extend(self.keep_pitch_row(layer, &speed, keep_pitch, cx));
        self.fade_rows(ix, fades, eases, rows, cx);
        let open = self.inspector.sound_effects_open;
        let mut effects = Rows::default();
        if open {
            self.eq_rows(ix, eq, &mut effects, cx);
            self.dynamics_rows(ix, compressor, reverb, &mut effects, cx);
        }
        rows.push(crate::ui::disclosure(
            "sound-effects",
            "Equalizer, compressor, reverb",
            open,
            |this, _| this.inspector.sound_effects_open = !this.inspector.sound_effects_open,
            effects.into_elements(),
            cx,
        ));
    }

    /// Audio: its sound (as a video's) and the analysis jobs.
    fn inspector_audio(&mut self, ix: &InspectorCx, rows: &mut Rows, cx: &mut Context<Self>) {
        let layer = &ix.layer;
        rows.push(section_action(
            "Sound",
            self.audio_preview_button(&layer.id, cx),
        ));
        self.sound_rows(ix, rows, cx);
        rows.extend(self.job_status());
    }

    /// A sound's fades as numbers (the dots on its timeline bar, in seconds), and under
    /// each one that is not zero its easing: a button that opens the easing editor on that
    /// fade, as on the stretch between two keyframes.
    fn fade_rows(
        &mut self,
        ix: &InspectorCx,
        fades: (Time, Time),
        eases: (motioon_model::Easing, motioon_model::Easing),
        rows: &mut Rows,
        cx: &mut Context<Self>,
    ) {
        let layer = &ix.layer;
        for (path, label, fade) in [
            ("fade_in", "Fade in", fades.0),
            ("fade_out", "Fade out", fades.1),
        ] {
            rows.half(ix.field(
                FieldSpec {
                    min: Some(0.0),
                    ..field_spec(path, None, 0.01, label)
                },
                // To the millisecond: a fade snapped to a frame is not a whole number of them.
                fade.as_secs_f64(),
                cx,
                layer,
            ));
        }
        // A fade's easing only once there is a fade: nothing greyed out to read past.
        if fades.0 == Time::ZERO && fades.1 == Time::ZERO {
            return;
        }
        for (path, fade, ease) in [
            ("fade_in", fades.0, eases.0),
            ("fade_out", fades.1, eases.1),
        ] {
            if fade == Time::ZERO {
                // Its column kept, so the other one stays under its own fade.
                rows.half(div().into_any_element());
                continue;
            }
            let id = layer.id.clone();
            let on = self
                .segment
                .as_ref()
                .is_some_and(|s| s.layer == layer.id && s.path == path);
            let button = div()
                .id(SharedString::from(format!("fade-ease-{path}")))
                .relative()
                .child(crate::debug_control::target(format!("fade-ease:{path}")))
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(theme::RADIUS))
                .bg(if on {
                    theme::accent_bg()
                } else {
                    theme::card()
                })
                .text_size(px(12.5))
                .text_color(theme::fg())
                .hover(|s| s.bg(theme::hover()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    // Again closes the editor.
                    let open = this
                        .segment
                        .as_ref()
                        .is_some_and(|s| s.layer == id && s.path == path);
                    if open {
                        this.segment = None;
                    } else {
                        this.select_segment(id.clone(), path.to_string(), 0);
                    }
                    cx.notify();
                }))
                .child(crate::easing_ui::mini_curve(
                    ease,
                    theme::accent().into(),
                    14.,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(crate::easing_ui::ease_name(&ease)),
                );
            rows.half(button.into_any_element());
        }
    }

    /// Captions: the look of the words, the pages and the highlight.
    fn inspector_captions(
        &mut self,
        ix: &InspectorCx,
        cap: &motioon_model::CaptionsLayer,
        rows: &mut Rows,
        cx: &mut Context<Self>,
    ) {
        let layer = &ix.layer;
        rows.push(section("Captions"));
        // The same font boxes as a text layer's: the family across, the style beside the size.
        let font = self.document_font(layer, &cap.font);
        rows.push(self.font_family_row(layer, &font, cx));
        rows.half(self.font_style_box(&font, cx));
        rows.half(ix.field(
            FieldSpec {
                min: Some(1.0),
                ..field_spec("size", None, 0.5, "Size").digits(Digits::Fixed(0))
            },
            value_num(ix.sample("size"), None),
            cx,
            layer,
        ));
        rows.push(self.color_field(
            crate::color_picker::ColorRef::layer(&layer.id, "color"),
            "Color",
            ix.sample("color"),
            cx,
        ));
        // Imported subtitles (cues) have no word timing: nothing to highlight or page.
        let timed_words = cap.cues.is_empty();
        if timed_words {
            rows.push(self.color_field(
                crate::color_picker::ColorRef::layer(&layer.id, "highlight"),
                "Highlight",
                ix.sample("highlight"),
                cx,
            ));
            self.caption_word_rows(cap, rows, cx);
            // Who says each word: a color for each speaker.
            rows.push(sub_label("Speakers"));
            let id = layer.id.clone();
            rows.push(
                self.job_button("find-speakers", "Find speakers", cx, move |e| {
                    e.find_speakers(id.clone())
                }),
            );
            for (k, c) in cap.speakers.iter().enumerate() {
                let path: &'static str = Box::leak(format!("speakers.{k}").into_boxed_str());
                let label: &'static str = ["Speaker 1", "Speaker 2", "Speaker 3", "Speaker 4"]
                    .get(k)
                    .copied()
                    .unwrap_or("Speaker");
                rows.push(self.color_field(
                    crate::color_picker::ColorRef::layer(&layer.id, path),
                    label,
                    Some(serde_json::json!(c)),
                    cx,
                ));
            }
            // How the words come onto the screen (the same as in the Captions tab).
            let current = cap.entrance.map_or("off", |e| e.kind.id());
            rows.push(sub_label("Words come in"));
            rows.push(crate::shape_ui::segments(
                "cap-entrance",
                &crate::presentation::entrance_segments(),
                current,
                |this, value| {
                    let v = if value == "off" {
                        Value::Null
                    } else {
                        serde_json::json!({"kind": value, "by": "word", "duration": "0.2s"})
                    };
                    this.set_layer_field("Caption entrance", "entrance", v);
                },
                cx,
            ));
        } else {
            let upper = cap.uppercase;
            rows.push(
                crate::shape_ui::check_row("cap-upper", "Uppercase", upper)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_layer_field("Uppercase", "uppercase", Value::Bool(!upper));
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        rows.push(sub_label("Transcript"));
        rows.push(self.caption_lines(ix, cap, cx));
        rows.push(
            div()
                .text_size(px(11.5))
                .text_color(theme::muted())
                .child(if timed_words {
                    format!(
                        "{} words{}. Click a line to go to it, double-click to fix its words.",
                        cap.words.len(),
                        cap.language
                            .as_deref()
                            .map(|l| format!(" · {l}"))
                            .unwrap_or_default()
                    )
                } else {
                    format!(
                        "{} lines from a subtitle file. Click a line to go to it, double-click to edit it.",
                        cap.cues.len()
                    )
                })
                .into_any_element(),
        );
    }

    /// Style, words per page and uppercase: for captions timed word by word.
    fn caption_word_rows(
        &mut self,
        cap: &motioon_model::CaptionsLayer,
        rows: &mut Rows,
        cx: &mut Context<Self>,
    ) {
        rows.push(sub_label("Style"));
        let chips: Vec<AnyElement> = motioon_model::CaptionStyle::ALL
            .iter()
            .map(|&style| {
                let name = style.id();
                preset_chip(name, style.label(), cap.style == style)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_layer_field(
                            &format!("Caption style: {name}"),
                            "style",
                            Value::String(name.into()),
                        );
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        rows.push(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(chips)
                .into_any_element(),
        );
        let words = cap.max_words;
        let upper = cap.uppercase;
        rows.push(sub_label("Words per page"));
        rows.push(crate::shape_ui::segments(
            "cap-words",
            &[("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("5", "5")],
            &words.to_string(),
            |this, v| {
                if let Ok(n) = v.parse::<u32>() {
                    this.set_layer_field("Words per page", "max_words", Value::from(n));
                }
            },
            cx,
        ));
        rows.push(
            crate::shape_ui::check_row("cap-upper", "Uppercase", upper)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_layer_field("Uppercase", "uppercase", Value::Bool(!upper));
                    cx.notify();
                }))
                .into_any_element(),
        );
    }

    /// The captions as timed lines (the cues, or the pages of words as they are shown); a
    /// click moves the playhead to the line's start. The line on screen now is marked.
    fn caption_lines(
        &self,
        ix: &InspectorCx,
        cap: &motioon_model::CaptionsLayer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let start = ix.layer.start.as_secs_f64();
        let local = ix.local;
        let clock = crate::presentation::clock;
        let list = div()
            .id("cap-lines")
            // Its own height up to 280 px, then it scrolls: the inspector column would
            // otherwise squeeze a scrolling box to nothing.
            .flex_none()
            .max_h(px(280.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p(px(3.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .children(cap.lines().into_iter().enumerate().map(|(i, line)| {
                let now = line.t <= local && local < line.t + line.d;
                let at = start + line.t.as_secs_f64();
                let target = crate::editor::InlineTarget::CaptionLine(ix.layer.id.clone(), i);
                let editing = self.inline_edit.as_ref() == Some(&target);
                let text = line.text.clone();
                div()
                    .id(("cap-line", i))
                    .relative()
                    .flex_none()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .px(px(7.))
                    .py(px(5.))
                    .rounded(px(theme::RADIUS - 2.))
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .when(now, |d| d.bg(theme::accent_bg()))
                    .when(!now, |d| d.hover(|s| s.bg(theme::hover())))
                    .child(
                        theme::num(div())
                            .flex_none()
                            .w(px(40.))
                            .text_size(px(11.))
                            .text_color(if now {
                                theme::accent_text()
                            } else {
                                theme::faint()
                            })
                            .child(clock(at)),
                    )
                    .child(if editing {
                        // Retyped in place: Enter or a click elsewhere keeps it. The box reaches
                        // out by its border and the field's own padding (4 px across, 2 px
                        // down) and its taller line (20 px for the row's 17): the text stays
                        // where it was and the row keeps its height.
                        div()
                            .flex_1()
                            .min_w_0()
                            .mx(px(-5.))
                            .my(px(-4.5))
                            .rounded(px(4.))
                            .bg(theme::bg())
                            .border_1()
                            .border_color(theme::accent())
                            .child(self.inline_box(cx))
                            .into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(if now { theme::fg() } else { theme::fg2() })
                            .child(line.text)
                            .into_any_element()
                    })
                    .child(crate::debug_control::target(format!("cap-line-{i}")))
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                        // A click goes to the line; a double click edits it.
                        this.playing = false;
                        this.t = at.clamp(0.0, this.duration());
                        if ev.click_count() >= 2 {
                            this.begin_inline(target.clone(), text.clone(), 12., window, cx);
                        }
                        cx.notify();
                    }))
            }));
        div()
            .relative()
            .child(crate::debug_control::target("cap-lines"))
            .child(self.smooth.nested_scroll("cap-lines", list))
            .into_any_element()
    }

    /// Particles: the preset and the emitter's settings.
    fn inspector_particles(
        &mut self,
        ix: &InspectorCx,
        part: &motioon_model::ParticleLayer,
        rows: &mut Rows,
        cx: &mut Context<Self>,
    ) {
        let layer = &ix.layer;
        rows.push(section("Particles"));
        rows.push(sub_label("Preset"));
        let current = part.preset.clone();
        let chips: Vec<AnyElement> = motioon_model::PARTICLE_PRESETS
            .iter()
            .map(|preset| {
                let name = preset.name;
                preset_chip(
                    name,
                    intern(&crate::presentation::capitalize(name)),
                    current.as_deref() == Some(name),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.apply_particle_preset(name);
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect();
        rows.push(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(chips)
                .into_any_element(),
        );
        for (path, label, step, min) in [
            ("rate", "Rate", 0.5, 0.0),
            ("burst", "Burst", 1.0, 0.0),
            ("lifetime", "Lifetime (s)", 0.02, 0.05),
            ("speed", "Speed", 2.0, 0.0),
            ("spread", "Spread (°)", 0.5, 0.0),
            ("size", "Size", 0.2, 0.0),
            ("seed", "Seed", 1.0, 0.0),
        ] {
            rows.half(ix.field(
                FieldSpec {
                    min: Some(min),
                    ..field_spec(path, None, step, label)
                },
                value_num(ix.sample(path), None),
                cx,
                layer,
            ));
        }
    }

    /// Styled parts of a text (`TextLayer::spans`): the words each one matches, its color and
    /// weight, with add and delete. The same list the Assistant writes ("make 20% yellow").
    fn text_span_rows(
        &mut self,
        layer: &Layer,
        t: &motioon_model::TextLayer,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // Writes the whole list: used by add, delete and the toggles.
        let write = |this: &mut Self,
                     id: &motioon_model::LayerId,
                     label: &'static str,
                     spans: Vec<motioon_model::TextSpan>| {
            // The row may be stale: write only if the layer is still selected.
            if this.selection.as_ref() == Some(id) {
                let value = serde_json::to_value(spans).expect("serializable");
                this.set_layer_field(label, "spans", value)
            } else {
                false
            }
        };
        let (id, spans, text) = (layer.id.clone(), t.spans.clone(), t.text.clone());
        let add = theme::icon_button(
            "span-add",
            "plus",
            "Style the selected text: double click it on the canvas, or select it in the box above",
            true,
        )
        .relative()
        .on_click(cx.listener(move |this, _, _, cx| {
            // What is selected in the text box, if the box holds this layer's text and
            // the selection is a part of it (opening the box selects everything).
            // The text selected on the canvas comes first; then what is selected in the
            // text box.
            let picked = this.picked_text(&id, &text).or_else(|| {
                let input = &this.inline_input;
                input.selection(cx).filter(|(_, part)| {
                    input.text(cx) == text && *part != text && !part.trim().is_empty()
                })
            });
            this.commit_inline(cx);
            let (word, occurrence) = match picked {
                // That very place, when the same words appear more than once.
                Some((at, part)) => {
                    let places: Vec<usize> = text.match_indices(&part).map(|(i, _)| i).collect();
                    let nth = places.iter().position(|i| *i == at);
                    let occurrence = nth.filter(|_| places.len() > 1);
                    (part, occurrence)
                }
                // Nothing selected: the first word nothing styles yet; the user retypes
                // it. By hand one part is meant: the first place it appears.
                None => (
                    text.split_whitespace()
                        .find(|w| !spans.iter().any(|s| s.pattern == *w))
                        .or_else(|| text.split_whitespace().next())
                        .unwrap_or("text")
                        .to_string(),
                    Some(0),
                ),
            };
            let mut list = spans.clone();
            list.push(motioon_model::TextSpan {
                pattern: word,
                occurrence,
                color: Some(motioon_model::Property::Static(motioon_model::Color {
                    r: 0.98,
                    g: 0.8,
                    b: 0.08,
                    a: 1.0,
                })),
                ..Default::default()
            });
            write(this, &id, "Style part of the text", list);
            // The highlight would hide the new look.
            this.text_pick = None;
            cx.notify();
        }))
        .into_any_element();
        let mut out = vec![crate::ui::optional_section(
            "Styled parts",
            add,
            t.spans.is_empty(),
        )];
        for (i, span) in t.spans.iter().enumerate() {
            let found = !span.ranges(&t.text).is_empty();
            let bold = span.weight.is_some_and(|w| w >= 600.0);
            let italic = span.italic == Some(true);
            let toggle = |label: &'static str,
                          on: bool,
                          tip: &'static str,
                          change: fn(&mut motioon_model::TextSpan, bool),
                          cx: &mut Context<Self>| {
                let (id, spans) = (layer.id.clone(), t.spans.clone());
                preset_chip(intern(&format!("span-{label}-{i}")), label, on)
                    .w(px(28.))
                    .px(px(0.))
                    .justify_center()
                    .group_tooltip("inspector", tip)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.commit_inline(cx);
                        let mut list = spans.clone();
                        change(&mut list[i], !on);
                        write(this, &id, "Styled text", list);
                        cx.notify();
                    }))
            };
            let (id, spans) = (layer.id.clone(), t.spans.clone());
            // The words, the weight and slant toggles, delete.
            out.push(
                div()
                    .w_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .mt(px(4.))
                    .child(
                        div()
                            .id(SharedString::from(format!("span-words-{i}")))
                            .flex_1()
                            .min_w_0()
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .rounded(px(theme::RADIUS))
                            .bg(theme::card())
                            .when(!found, |d| d.text_color(theme::faint()))
                            .tooltip(theme::tooltip(if found {
                                "The words this style applies to"
                            } else {
                                "These words are not in the text"
                            }))
                            .child(self.inline_text(
                                crate::editor::InlineTarget::SpanMatch(layer.id.clone(), i),
                                span.pattern.clone(),
                                span.pattern.clone(),
                                cx,
                            )),
                    )
                    .child(toggle(
                        "B",
                        bold,
                        "Bold",
                        |s, on| s.weight = on.then_some(800.0),
                        cx,
                    ))
                    .child(toggle(
                        "I",
                        italic,
                        "Italic",
                        |s, on| s.italic = on.then_some(true),
                        cx,
                    ))
                    .child(toggle(
                        "U",
                        span.decoration == Some(motioon_model::TextDecoration::Underline),
                        "Underline",
                        |s, on| {
                            s.decoration = on.then_some(motioon_model::TextDecoration::Underline)
                        },
                        cx,
                    ))
                    .child(toggle(
                        "AA",
                        span.case == Some(motioon_model::TextCase::Upper),
                        "Capitals",
                        |s, on| s.case = on.then_some(motioon_model::TextCase::Upper),
                        cx,
                    ))
                    .child(
                        theme::icon_button(
                            intern(&format!("span-remove-{i}")),
                            "trash-2",
                            "Remove this style",
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.commit_inline(cx);
                            let mut list = spans.clone();
                            list.remove(i);
                            if write(this, &id, "Remove text style", list) {
                                this.offer_undo("Removed text style");
                            }
                            cx.notify();
                        })),
                    )
                    .into_any_element(),
            );
            // The words appear more than once: which of them this style applies to.
            let times = span.occurrences(&t.text);
            if times > 1 {
                // More than a handful of places is rare; the rest stay reachable through "All".
                let choices = std::iter::once(None).chain((0..times.min(6)).map(Some));
                let mut row = div()
                    .w_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child(format!("Appears {times} times")),
                    );
                for choice in choices {
                    let (id, spans) = (layer.id.clone(), t.spans.clone());
                    let label = match choice {
                        None => "All".to_string(),
                        Some(n) => (n + 1).to_string(),
                    };
                    row = row.child(
                        preset_chip(
                            intern(&format!("span-{i}-at-{label}")),
                            intern(&label),
                            span.occurrence == choice,
                        )
                        .when(choice.is_some(), |d| {
                            d.w(px(28.)).px(px(0.)).justify_center()
                        })
                        .tooltip(theme::tooltip(match choice {
                            None => "Style every place these words appear",
                            Some(_) => "Style only this place",
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.commit_inline(cx);
                            let mut list = spans.clone();
                            list[i].occurrence = choice;
                            write(this, &id, "Styled text", list);
                            cx.notify();
                        })),
                    );
                }
                out.push(row.into_any_element());
            }
            // Its color: the same swatch, hex and picker as a fill.
            let path = format!("spans.{i}.color");
            // Its JSON as written: a hex, or {"var": …} shown bound like any bound color.
            let color = span
                .color
                .as_ref()
                .and_then(|c| serde_json::to_value(c).ok());
            out.push(match color {
                Some(hex) => div()
                    .w_full()
                    .flex_none()
                    .h(px(32.))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .rounded(px(theme::RADIUS))
                    .bg(theme::card())
                    .child(self.color_content(
                        &crate::color_picker::ColorRef::layer(&layer.id, &path),
                        Some(hex),
                        true,
                        cx,
                    ))
                    .into_any_element(),
                None => {
                    let (id, spans) = (layer.id.clone(), t.spans.clone());
                    preset_chip(intern(&format!("span-color-{i}")), "Add color", false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let mut list = spans.clone();
                            list[i].color =
                                Some(motioon_model::Property::Static(motioon_model::Color {
                                    r: 0.98,
                                    g: 0.8,
                                    b: 0.08,
                                    a: 1.0,
                                }));
                            write(this, &id, "Styled text", list);
                            cx.notify();
                        }))
                        .into_any_element()
                }
            });
        }
        out
    }

    /// The effect stack (all layers with a picture).
    fn inspector_effects(&mut self, ix: &InspectorCx, rows: &mut Rows, cx: &mut Context<Self>) {
        let layer = &ix.layer;
        let drawn = layer.is_drawn();

        if drawn {
            rows.push(crate::ui::optional_section(
                "Effects",
                self.add_effect_button(cx),
                layer.effects.is_empty(),
            ));
            for (i, e) in layer.effects.iter().enumerate() {
                let name = e.kind.id();
                let enabled = e.enabled;
                let on_layer = e.space == motioon_model::EffectSpace::Layer;
                rows.push(
                    div()
                        .w_full()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .mt(px(4.))
                        .child(
                            theme::icon(crate::presentation::effect_icon(name), 14.).text_color(
                                if enabled {
                                    theme::fg2()
                                } else {
                                    theme::faint()
                                },
                            ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if enabled { theme::fg() } else { theme::faint() })
                                .child(crate::presentation::effect_title(&e.kind, false)),
                        )
                        // Where the effect is measured: linked, it moves, turns and scales with
                        // the layer; unlinked, it stays put on the canvas.
                        .child(
                            theme::icon_button(
                                intern(&format!("fx-space-{i}")),
                                if on_layer { "link-2" } else { "unlink-2" },
                                if on_layer {
                                    "Follows the layer (click to keep it on the canvas)"
                                } else {
                                    "Stays on the canvas (click to follow the layer)"
                                },
                                true,
                            )
                            .when(on_layer, |b| b.text_color(theme::accent()))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.set_layer_field(
                                        if on_layer {
                                            "Effect on the canvas"
                                        } else {
                                            "Effect follows the layer"
                                        },
                                        &format!("effects.{i}.space"),
                                        if on_layer {
                                            Value::Null
                                        } else {
                                            Value::String("layer".into())
                                        },
                                    );
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            theme::icon_button(
                                intern(&format!("fx-toggle-{i}")),
                                if enabled { "eye" } else { "eye-off" },
                                if enabled {
                                    "Disable effect"
                                } else {
                                    "Enable effect"
                                },
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.set_layer_field(
                                        "Toggle effect",
                                        &format!("effects.{i}.enabled"),
                                        Value::Bool(!enabled),
                                    );
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            theme::icon_button(
                                intern(&format!("fx-remove-{i}")),
                                "trash-2",
                                "Delete effect",
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.remove_effect(i);
                                    cx.notify();
                                },
                            )),
                        )
                        .into_any_element(),
                );
                for param in e.kind.def().params {
                    let path = intern(&format!("effects.{i}.{}", param.id));
                    let label = param.label;
                    match ix.sample(path) {
                        // The values the parameter takes bound the field: one outside them
                        // would be refused.
                        Some(Value::Number(n)) => rows.half(
                            ix.field(
                                FieldSpec {
                                    min: param.min,
                                    max: param.max,
                                    ..field_spec(
                                        path,
                                        None,
                                        0.05_f64.max(n.as_f64().unwrap_or(0.0).abs() / 200.0),
                                        label,
                                    )
                                    .digits(Digits::Fixed(2))
                                },
                                n.as_f64().unwrap_or(0.0),
                                cx,
                                layer,
                            ),
                        ),
                        Some(Value::Array(_)) => {
                            let v = ix.sample(path);
                            rows.half(
                                ix.field(
                                    field_spec(path, Some(0), 0.5, intern(&format!("{label} X")))
                                        .digits(Digits::Fixed(1)),
                                    value_num(v.clone(), Some(0)),
                                    cx,
                                    layer,
                                ),
                            );
                            rows.half(
                                ix.field(
                                    field_spec(path, Some(1), 0.5, intern(&format!("{label} Y")))
                                        .digits(Digits::Fixed(1)),
                                    value_num(v, Some(1)),
                                    cx,
                                    layer,
                                ),
                            );
                        }
                        Some(v @ Value::String(_)) => rows.push(self.color_field(
                            crate::color_picker::ColorRef::layer(&layer.id, path),
                            label,
                            Some(v),
                            cx,
                        )),
                        _ => {}
                    }
                }
                // Custom shader: parameters come from the shader file's `// @param` lines.
                if let motioon_model::EffectKind::Shader {
                    name: shader,
                    params: set,
                    ..
                } = &e.kind
                {
                    let declared = self
                        .bundle
                        .as_ref()
                        .and_then(|b| {
                            let file = motioon_model::bundle::shader_path(b, shader).ok()?;
                            std::fs::read_to_string(file).ok()
                        })
                        .map(|src| motioon_engine::custom_shader::parse_params(&src));
                    match declared {
                        None => rows.push(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::danger_text())
                                .child(format!(
                                    "{} not found",
                                    motioon_model::bundle::shader_file(shader)
                                ))
                                .into_any_element(),
                        ),
                        Some(Err(err)) => rows.push(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::danger_text())
                                .child(err)
                                .into_any_element(),
                        ),
                        Some(Ok(declared)) => {
                            rows.push(
                                div()
                                    .text_size(px(12.))
                                    .text_color(theme::muted())
                                    .child(format!("Custom shader: {shader}"))
                                    .into_any_element(),
                            );
                            let missing: Vec<(String, f64)> = declared
                                .iter()
                                .filter(|p| !set.contains_key(&p.name))
                                .map(|p| (p.name.clone(), p.default))
                                .collect();
                            for p in declared.iter().filter(|p| set.contains_key(&p.name)) {
                                let path = intern(&format!("effects.{i}.params.{}", p.name));
                                let v = value_num(ix.sample(path), None);
                                let span = match (p.min, p.max) {
                                    (Some(a), Some(b)) => (b - a).abs() / 300.0,
                                    _ => 0.01_f64.max(v.abs() / 200.0),
                                };
                                rows.half(
                                    ix.field(
                                        FieldSpec {
                                            min: p.min,
                                            max: p.max,
                                            ..field_spec(
                                                path,
                                                None,
                                                span.max(0.001),
                                                intern(&p.name),
                                            )
                                            .digits(Digits::Fixed(3))
                                        },
                                        v,
                                        cx,
                                        layer,
                                    ),
                                );
                            }
                            if !missing.is_empty() {
                                // Those missing from the parameter map: first written with their defaults.
                                let mut full: serde_json::Map<String, Value> = set
                                    .iter()
                                    .map(|(k, v)| {
                                        (k.clone(), serde_json::to_value(v).unwrap_or(Value::Null))
                                    })
                                    .collect();
                                for (k, d) in &missing {
                                    full.insert(k.clone(), Value::from(*d));
                                }
                                let names: Vec<String> =
                                    missing.iter().map(|(k, d)| format!("{k}={d}")).collect();
                                rows.push(
                                    preset_chip(
                                        intern(&format!("fx-params-{i}")),
                                        intern(&format!("Edit: {}", names.join(", "))),
                                        false,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_layer_field(
                                            "Shader parameters",
                                            &format!("effects.{i}.params"),
                                            Value::Object(full.clone()),
                                        );
                                        cx.notify();
                                    }))
                                    .into_any_element(),
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// Expressions: values computed with JS every frame (written by the AI or as JSON).
    fn inspector_expressions(&mut self, ix: &InspectorCx, rows: &mut Rows, cx: &mut Context<Self>) {
        let layer = &ix.layer;
        if !layer.expressions.is_empty() {
            rows.push(section("Expressions"));
            let errors: Vec<(String, String)> = self
                .render_errors
                .iter()
                .filter(|(id, _, _)| *id == layer.id)
                .map(|(_, p, m)| (p.clone(), m.clone()))
                .collect();
            for (i, e) in layer.expressions.iter().enumerate() {
                let enabled = e.enabled;
                // Like an effect row: the property, then show/hide and delete.
                rows.push(
                    div()
                        .w_full()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .mt(px(4.))
                        .child(theme::icon("braces", 14.).text_color(if enabled {
                            theme::fg2()
                        } else {
                            theme::faint()
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if enabled { theme::fg() } else { theme::faint() })
                                .child(track_label(layer, &e.path)),
                        )
                        .child(
                            theme::icon_button(
                                intern(&format!("ex-toggle-{i}")),
                                if enabled { "eye" } else { "eye-off" },
                                if enabled {
                                    "Disable expression"
                                } else {
                                    "Enable expression"
                                },
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.set_layer_field(
                                        "Toggle expression",
                                        &format!("expressions.{i}.enabled"),
                                        Value::Bool(!enabled),
                                    );
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            theme::icon_button(
                                intern(&format!("ex-remove-{i}")),
                                "trash-2",
                                "Delete expression",
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.remove_expression(i);
                                    cx.notify();
                                },
                            )),
                        )
                        .into_any_element(),
                );
                rows.push(
                    div()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(theme::RADIUS))
                        .bg(theme::card())
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .font_family("Menlo")
                        .text_color(if enabled {
                            theme::fg2()
                        } else {
                            theme::faint()
                        })
                        .child(e.code.clone())
                        .into_any_element(),
                );
                if let Some((_, msg)) = errors.iter().find(|(p, _)| *p == e.path) {
                    rows.push(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme::danger_text())
                            .child(msg.lines().next().unwrap_or_default().to_string())
                            .into_any_element(),
                    );
                }
            }
        }
    }

    /// Aspect ratio lock button (in the middle of the pair, overlaid between the two fields).
    pub(super) fn ratio_lock_button(
        &self,
        layer: &motioon_model::LayerId,
        path: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locked = self.ratio_locks.contains(&(layer.clone(), path));
        let layer = layer.clone();
        div()
            .id(intern(&format!("lock-{path}")))
            .flex_none()
            .size(px(LOCK_SIZE))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .when(locked, |d| d.border_color(theme::accent_bg_strong()))
            .hover(|s| s.bg(theme::card()))
            .child(
                theme::icon(if locked { "link" } else { "unlink-2" }, 12.).text_color(if locked {
                    theme::accent()
                } else {
                    theme::faint()
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_ratio_lock(layer.clone(), path);
                cx.notify();
            }))
            .into_any_element()
    }

    /// Button that starts a background analysis; looks disabled while a job is running.
    pub(super) fn job_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        start: impl Fn(&mut Editor) + 'static,
    ) -> AnyElement {
        let busy = self.job.is_some();
        let icon = match id {
            "make-captions" => "captions",
            "find-beats" => "audio-waveform",
            "reframe" => "crop",
            "lift" | "cut-pauses" | "cut-fillers" => "scissors",
            "measure-loudness" | "normalize-loudness" => "volume-2",
            "find-speakers" => "users",
            _ => "wand-sparkles",
        };
        theme::labelled_button(id, icon, label, !busy)
            .relative()
            .w_full()
            .justify_center()
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.job.is_none() {
                    start(this);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// For layers with audio: captions and beats, and cutting the pauses or the filler
    /// words out of a voice.
    pub(super) fn audio_buttons(
        &self,
        source: &motioon_model::LayerId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (a, b) = (source.clone(), source.clone());
        let (c, d) = (source.clone(), source.clone());
        let pair = |left: AnyElement, right: AnyElement| {
            div()
                .w_full()
                .flex()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().child(left))
                .child(div().flex_1().min_w_0().child(right))
        };
        // Two rows of two, equal width.
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(pair(
                self.job_button("make-captions", "Generate captions", cx, move |e| {
                    e.generate_captions(a.clone())
                }),
                self.job_button("find-beats", "Find beats", cx, move |e| {
                    e.find_beats(b.clone())
                }),
            ))
            .child(pair(
                self.job_button("cut-pauses", "Cut pauses", cx, move |e| {
                    e.cut_silences(c.clone(), false)
                }),
                self.job_button("cut-fillers", "Cut \u{201c}um\u{201d}s", cx, move |e| {
                    e.cut_silences(d.clone(), true)
                }),
            ))
            .into_any_element()
    }

    /// Bass, middle and treble of a sound, in dB (0: as it is).
    fn eq_rows(
        &self,
        ix: &InspectorCx,
        eq: Option<motioon_model::Eq>,
        rows: &mut Rows,
        cx: &mut Context<Self>,
    ) {
        let layer = &ix.layer;
        let eq = eq.unwrap_or_default();
        rows.push(sub_label("Equalizer"));
        let band = |path: &'static str, label: &'static str, v: f64, cx: &mut Context<Self>| {
            ix.field(
                limited(field_spec(path, None, 0.1, label), motioon_model::Eq::BAND),
                v,
                cx,
                layer,
            )
        };
        let (low, mid, high) = (
            band("eq.low", "Bass", eq.low, cx),
            band("eq.mid", "Mid", eq.mid, cx),
            band("eq.high", "Treble", eq.high, cx),
        );
        // A label, signed dB value and keyframe control do not fit in a third of
        // the Inspector. Keep each band readable at the minimum pane width too.
        rows.extend([low, mid, high]);
    }

    /// The compressor and the reverb of a sound: each turned on with its defaults, then its
    /// main values (the rest, attack and release, come from the agent or the defaults).
    fn dynamics_rows(
        &self,
        ix: &InspectorCx,
        compressor: Option<motioon_model::Compressor>,
        reverb: Option<motioon_model::Reverb>,
        rows: &mut Rows,
        cx: &mut Context<Self>,
    ) {
        let layer = &ix.layer;
        let toggle = |id: &'static str,
                      label: &'static str,
                      path: &'static str,
                      on: bool,
                      cx: &mut Context<Self>| {
            crate::shape_ui::check_row(id, label, on)
                .relative()
                .child(crate::debug_control::target(id))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let value = if on {
                        serde_json::Value::Null
                    } else {
                        serde_json::Value::Bool(true)
                    };
                    this.set_layer_field(label, path, value);
                    cx.notify();
                }))
                .into_any_element()
        };
        rows.push(toggle(
            "sound-compressor",
            "Compressor",
            "compressor",
            compressor.is_some(),
            cx,
        ));
        if let Some(c) = compressor {
            use motioon_model::Compressor as C;
            let field = |path: &'static str,
                         label: &'static str,
                         (limits, step): (motioon_model::Limits, f64),
                         shown: Shown,
                         cx: &mut Context<Self>| {
                ix.field(
                    limited(field_spec(path, None, step, label), limits),
                    shown,
                    cx,
                    layer,
                )
            };
            let threshold = field(
                "compressor.threshold",
                "Threshold",
                (C::THRESHOLD, 0.5),
                c.threshold.into(),
                cx,
            );
            // A ratio is written as one ("4.0:1"), which no unit of the model says.
            let ratio = field(
                "compressor.ratio",
                "Ratio",
                (C::RATIO, 0.1),
                Shown::Text(format!(
                    "{}:1",
                    crate::presentation::number(c.ratio, Digits::Fixed(1))
                )),
                cx,
            );
            let makeup = field(
                "compressor.makeup",
                "Makeup",
                (C::MAKEUP, 0.1),
                c.makeup.into(),
                cx,
            );
            rows.extend([threshold, ratio, makeup]);
        }
        rows.push(toggle(
            "sound-reverb",
            "Reverb",
            "reverb",
            reverb.is_some(),
            cx,
        ));
        if let Some(r) = reverb {
            let field =
                |path: &'static str, label: &'static str, v: f64, cx: &mut Context<Self>| {
                    ix.field(
                        limited(
                            field_spec(path, None, 0.01, label),
                            motioon_model::Reverb::AMOUNT,
                        )
                        .digits(Digits::Fixed(2)),
                        v,
                        cx,
                        layer,
                    )
                };
            let (mix, size, damping) = (
                field("reverb.mix", "Mix", r.mix, cx),
                field("reverb.size", "Room", r.size, cx),
                field("reverb.damping", "Damping", r.damping, cx),
            );
            rows.extend([mix, size, damping]);
        }
    }

    /// Speed of a video or audio layer: ready-made speeds and a ramp (normal, slow in the
    /// middle, fast at the end). A click keeps the same part of the source, so the layer gets
    /// longer or shorter (one undo step); other speeds and ramps come from the agent.
    pub(super) fn speed_row(
        &self,
        layer: &Layer,
        speed: &motioon_model::Property<f64>,
        ramp: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const SPEEDS: [(f64, &str); 5] = [
            (0.25, "0.25×"),
            (0.5, "0.5×"),
            (1.0, "1×"),
            (2.0, "2×"),
            (4.0, "4×"),
        ];
        let now = match speed {
            motioon_model::Property::Static(s) => Some(*s),
            _ => None,
        };
        let mut pills = theme::segmented("speed").focus_on_press(&self.focus);
        for (value, label) in SPEEDS {
            let id = layer.id.clone();
            pills = pills.child(
                theme::tab(label, now == Some(value))
                    .flex_1()
                    .child(crate::debug_control::target(format!("speed:{value}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_layer_speed(&id, value.into());
                        cx.notify();
                    })),
            );
        }
        let id = layer.id.clone();
        if ramp {
            pills = pills.child(
                theme::tab("Ramp", speed.is_animated())
                    .flex_1()
                    .child(crate::debug_control::target("speed:ramp"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ramp_layer_speed(&id);
                        cx.notify();
                    })),
            );
        }
        // Under its label, as wide as the panel: six choices do not fit beside it.
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(theme::TEXT_XS))
                    .child(theme::field_label(None, "Speed")),
            )
            .child(pills.w_full())
            .into_any_element()
    }

    /// "Keep pitch", while the layer plays at another speed than 1×.
    pub(super) fn keep_pitch_row(
        &self,
        layer: &Layer,
        speed: &motioon_model::Property<f64>,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if motioon_model::Property::Static(1.0) == *speed && !on {
            return None;
        }
        let id = layer.id.clone();
        Some(
            crate::shape_ui::check_row("keep-pitch", "Keep pitch", on)
                .relative()
                .child(crate::debug_control::target("keep-pitch"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let edit = Edit::set(&id, "keep_pitch", serde_json::Value::Bool(!on));
                    this.run("Keep pitch", [edit]);
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// Pitch of a video or audio layer, its speed kept: ready-made shifts in semitones (a
    /// voice deeper or higher, an octave each way); others come from the agent (set_pitch).
    pub(super) fn pitch_row(&self, layer: &Layer, now: f64, cx: &mut Context<Self>) -> AnyElement {
        const SHIFTS: [(f64, &str); 7] = [
            (-12.0, "−12"),
            (-5.0, "−5"),
            (-3.0, "−3"),
            (0.0, "0"),
            (3.0, "+3"),
            (5.0, "+5"),
            (12.0, "+12"),
        ];
        let mut pills = theme::segmented("pitch").focus_on_press(&self.focus);
        for (value, label) in SHIFTS {
            let id = layer.id.clone();
            pills = pills.child(
                theme::tab(label, now == value)
                    .flex_1()
                    .child(crate::debug_control::target(format!("pitch:{value}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run("Pitch", [Edit::set(&id, "pitch", serde_json::json!(value))]);
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(theme::TEXT_XS))
                    .id("pitch-label")
                    // The steps are semitones; the unit in words where they are explained.
                    .tooltip(theme::tooltip(
                        "In semitones: 12 is an octave, 0 as recorded",
                    ))
                    .child(theme::field_label(None, "Pitch")),
            )
            .child(pills.w_full())
            .into_any_element()
    }

    /// Volume: full-width slider (0–500 %, notch and magnet at 100%),
    /// value and keyframe button.
    /// Previewed while dragging, a single undo step on release; if animated, the keyframe at
    /// the playhead is updated or added.
    pub(super) fn volume_row(
        &self,
        layer: &Layer,
        value: f64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let local = self.layer_local(&layer.id).unwrap_or(Time::ZERO);
        let animated = is_animated(layer, "volume");
        let key_here = animated
            && inspect::layer_value(layer, "volume")
                .and_then(|p| inspect::keyframe_at(&p, local, key_tolerance()))
                .is_some();
        let editing = self.editing.as_ref().is_some_and(|e| {
            e.spec.path == "volume" && e.owner == crate::editor::FieldOwner::Layer(layer.id.clone())
        });
        let edit_spec = VOLUME_SPEC;
        let key_layer = layer.id.clone();
        let editor = cx.entity().downgrade();
        // Notch at 100% (original audio); above it is boost.
        let track = crate::kit_slider::slider(
            &self.inspector.volume,
            "Volume",
            "volume-slider",
            theme::raised().into(),
            Some(((1.0 / VOLUME_MAX) as f32, theme::muted().into())),
            move |ev, window, cx| {
                let _ = editor.update(cx, |this, cx| {
                    window.focus(&this.focus, cx);
                    this.start_slider(VOLUME_SPEC, ev.position);
                    cx.notify();
                });
            },
            cx,
        );
        div()
            .w_full()
            .h(px(40.))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .child(theme::icon("volume-2", 15.).text_color(theme::muted()))
            .child(div().flex_1().min_w_0().child(track))
            // Value: click to type (above the slider; up to 200% can also be entered).
            .child(if editing {
                theme::num(div())
                    .w(px(56.))
                    .h(px(24.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(2.))
                    .rounded(px(5.))
                    .bg(theme::bg())
                    .border_1()
                    .border_color(theme::accent())
                    .text_size(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Editor::field_box(&self.field_input, cx)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .pr(px(4.))
                            .text_color(theme::faint())
                            .child("%"),
                    )
                    .into_any_element()
            } else {
                let shown = VOLUME_SPEC.show(value);
                theme::num(div())
                    .id("volume-value")
                    .w(px(56.))
                    .h(px(24.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .px(px(6.))
                    .rounded(px(5.))
                    .cursor_text()
                    .hover(|s| s.bg(theme::raised()))
                    .text_size(px(12.))
                    .text_color(theme::fg())
                    .group_tooltip("inspector", "Click to type a value")
                    .child(shown.clone())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            this.begin_field_edit(edit_spec.clone(), &shown, window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element()
            })
            // ◇: add/remove a keyframe at the playhead (fade in/out, ducking).
            .child(
                div()
                    .id("key-volume")
                    .flex_none()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .hover(|s| s.bg(theme::raised()))
                    .group_tooltip("inspector", "Keyframe at playhead")
                    .child(
                        theme::icon(
                            if key_here {
                                "diamond-filled"
                            } else {
                                "diamond"
                            },
                            11.,
                        )
                        .text_color(if animated {
                            theme::accent()
                        } else {
                            theme::faint()
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_keyframe(&key_layer, "volume");
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

/// Which of the inspector's path choices a text's path is ("" for a shape the agent gave it
/// that is none of them).
fn text_path_kind(t: &motioon_model::TextLayer) -> &'static str {
    use motioon_model::{Property, Shape};
    match t.path.as_ref().map(|p| &p.shape) {
        // A bent text: the Arc of the Path section is its curve.
        None if t.curve != Property::Static(0.0) => "arc",
        None => "none",
        Some(Shape::Ellipse { start, end, .. }) => match (start, end) {
            (Property::Static(a), Property::Static(b)) if (b - a).abs() >= 360.0 => "circle",
            _ => "arc",
        },
        Some(Shape::Path { .. }) => "wave",
        Some(_) => "",
    }
}

impl Editor {
    /// Bends the selected text along an arc (`arc`: its curve, which animates from straight),
    /// puts it on a path made to its size (`circle`, `wave`) or lays it straight (`none`), as
    /// one undo step. A text is either curved or on a path, never both.
    pub(crate) fn set_text_path(&mut self, kind: &str) {
        use serde_json::json;
        let Some(id) = self.selection.clone() else {
            return;
        };
        let Some(text) = self
            .project
            .find_layer(&id)
            .and_then(|(c, i)| match &c.layers[i].kind {
                motioon_model::LayerKind::Text(t) => Some(t.clone()),
                _ => None,
            })
        else {
            return;
        };
        let local = self.layer_local(&id).unwrap_or_default();
        // The text's length laid straight, which the line is made to fit.
        let mut straight = text.clone();
        straight.path = None;
        straight.curve = 0.0.into();
        let boxes = self.compositor.text_char_boxes(&straight, local);
        let width = boxes.iter().map(|(_, r)| r.x1).fold(0.0_f64, f64::max)
            - boxes
                .iter()
                .map(|(_, r)| r.x0)
                .fold(f64::MAX, f64::min)
                .min(0.0);
        let size = text.size.sample(local);
        let width = width.max(size);
        let curved = text.curve != motioon_model::Property::Static(0.0);
        if kind == "arc" {
            // Over a third of a circle; a text already curved keeps its curve.
            let mut edits = Vec::new();
            if text.path.is_some() {
                edits.push(Edit::set(&id, "path", Value::Null));
            }
            if !curved {
                edits.push(Edit::set(&id, "curve", json!(120)));
            }
            if edits.is_empty() {
                return;
            }
            self.run("Text curve", edits);
            return;
        }
        // Made to the text's size (`layer_ops::text_path_shape`, as an agent's fit_text_path);
        // the offset and side it had are kept.
        let path = match motioon_model::layer_ops::text_path_shape(kind, width, size) {
            None => Value::Null,
            Some(mut path) => {
                let offset = text
                    .path
                    .as_ref()
                    .and_then(|p| serde_json::to_value(&p.offset).ok())
                    .unwrap_or(json!(0));
                path["offset"] = offset;
                path["flip"] = json!(text.path.as_ref().is_some_and(|p| p.flip));
                path
            }
        };
        let mut edits = vec![Edit::set(&id, "path", path)];
        if curved {
            edits.push(Edit::set(&id, "curve", json!(0)));
        }
        self.run("Text path", edits);
    }
}

/// Where the inspector's content ends, for the scenarios that check the scroll stops there.
fn end_mark() -> impl IntoElement {
    div()
        .relative()
        .w_full()
        .h(px(0.))
        .child(crate::debug_control::target("inspector-end"))
}
