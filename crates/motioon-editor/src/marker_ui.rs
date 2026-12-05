//! Marker edit box: opens on double-click (or right-click) on a flag in the ruler; assigns
//! name, note and color. The color choice applies immediately; name and note are saved in a
//! single undo step when the box closes (Save, Enter, click outside, Esc); Cancel discards them.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, Entity, FontWeight, Pixels, Point, SharedString, Window, div,
    prelude::*, px, rgb, size,
};
use motioon_model::{Color, Marker, Time};

use crate::editor::Editor;
use crate::focus::KitNoTabs as _;
use crate::theme;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};

/// Open edit box.
pub struct MarkerEdit {
    pub index: usize,
    /// Time of the marker being edited (if the list changes some other way, the marker is found by it).
    pub time: Time,
    pub anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// The markers' popovers: the edit box (with its name and note boxes, gpui-kit's) and the
/// popover shown while the pointer is on a flag. Enter in either box saves and closes the
/// edit box, as Esc does (`marker_editor`); in the note ⇧↵ starts a new line.
pub struct Markers {
    pub edit: Option<MarkerEdit>,
    name: Entity<InputState>,
    note: Entity<TextareaState>,
    /// A click outside asked to close the edit box (saving happens on the next draw, which
    /// has a window).
    pub close_requested: bool,
    pub pop: Option<MarkerPop>,
    _inputs: [gpui::Subscription; 2],
}

impl Markers {
    pub fn new(window: &mut gpui::Window, cx: &mut Context<Editor>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name (e.g. Logo intro)"));
        let note = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Note")
                .auto_grow(1, 8)
                .submit_on_enter(true)
        });
        let subs = [
            cx.subscribe(&name, |this: &mut Editor, input, event: &InputEvent, cx| {
                if crate::kit_field::submits(event, &input.read(cx).value()) {
                    this.close_marker_edit(cx);
                    cx.notify();
                }
            }),
            cx.subscribe(&note, |this: &mut Editor, input, event: &InputEvent, cx| {
                if crate::kit_field::submits(event, &input.read(cx).value()) {
                    this.close_marker_edit(cx);
                    cx.notify();
                }
            }),
        ];
        Self {
            edit: None,
            name,
            note,
            close_requested: false,
            pop: None,
            _inputs: subs,
        }
    }
}

/// Flag colors: the first is the editor default (no color assigned).
const PALETTE: [(Option<u32>, &str); 9] = [
    (None, "Default"),
    (Some(0xf87171), "Red"),
    (Some(0xfb923c), "Orange"),
    (Some(0xfacc15), "Yellow"),
    (Some(0x4ade80), "Green"),
    (Some(0x2dd4bf), "Teal"),
    (Some(0x60a5fa), "Blue"),
    (Some(0xf472b6), "Pink"),
    (Some(0x9ca3af), "Gray"),
];

/// The marker's on-screen color.
pub fn marker_color(m: &Marker) -> gpui::Rgba {
    m.color.map_or(theme::marker(), |c| theme::doc_color(&c))
}

impl Editor {
    fn current_markers(&self) -> Vec<Marker> {
        self.open_comp(&self.base)
            .map(|c| c.markers.clone())
            .unwrap_or_default()
    }

    /// Index of the marker being edited in the list (verified by its time).
    fn edited_index(&self, markers: &[Marker]) -> Option<usize> {
        let edit = self.markers.edit.as_ref()?;
        match markers.get(edit.index) {
            Some(m) if m.time == edit.time => Some(edit.index),
            _ => markers.iter().position(|m| m.time == edit.time),
        }
    }

    /// The marker the playhead is on (within half a frame).
    pub fn marker_at_playhead(&self) -> Option<usize> {
        let t = self.time();
        let half = Time::from_secs_f64(crate::editor::FRAME / 2.0).0;
        self.current_markers()
            .iter()
            .position(|m| (m.time.0 - t.0).abs() <= half)
    }

    /// Opens the edit box next to the flag.
    pub fn open_marker_edit(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_marker_edit(cx);
        let markers = self.current_markers();
        let Some(m) = markers.get(index) else {
            return;
        };
        self.markers
            .name
            .update(cx, |i, cx| i.set_value(m.name.clone(), window, cx));
        self.markers
            .note
            .update(cx, |i, cx| i.set_value(m.note.clone(), window, cx));
        self.markers.edit = Some(MarkerEdit {
            index,
            time: m.time,
            anchor: Rc::new(Cell::new(Some(Bounds::new(at, size(px(1.), px(1.)))))),
        });
        let focus = gpui::Focusable::focus_handle(self.markers.name.read(cx), cx);
        window.focus(&focus, cx);
    }

    /// Closes the box; saves if the name or note changed.
    pub fn close_marker_edit(&mut self, cx: &mut Context<Self>) {
        if self.markers.edit.is_none() {
            return;
        }
        let name = self.markers.name.read(cx).value().trim().to_string();
        let note = self.markers.note.read(cx).value().trim().to_string();
        let mut markers = self.current_markers();
        if let Some(i) = self.edited_index(&markers)
            && (markers[i].name != name || markers[i].note != note)
        {
            markers[i].name = name;
            markers[i].note = note;
            self.markers.edit = None;
            self.run_markers("Edit marker", markers);
        }
        self.markers.edit = None;
    }

    /// Closes the box without saving the name and note (the color applies at once).
    pub fn cancel_marker_edit(&mut self) {
        self.markers.edit = None;
    }

    fn set_marker_color(&mut self, color: Option<Color>) {
        let mut markers = self.current_markers();
        if let Some(i) = self.edited_index(&markers)
            && markers[i].color != color
        {
            markers[i].color = color;
            self.run_markers("Marker color", markers);
        }
    }

    fn delete_edited_marker(&mut self) {
        let markers = self.current_markers();
        if let Some(i) = self.edited_index(&markers) {
            self.markers.edit = None;
            self.remove_marker(i);
        }
    }

    /// The edit box, if open (above the timeline, next to the flag).
    pub fn marker_editor(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edit = self.markers.edit.as_ref()?;
        let markers = self.current_markers();
        let m = markers.get(self.edited_index(&markers)?)?.clone();
        let label = |text: &'static str| {
            div()
                .text_size(px(11.5))
                .text_color(theme::muted())
                .child(text)
        };
        let field = |id: &'static str, focus: gpui::FocusHandle, input: AnyElement, h: f32| {
            div()
                .id(id)
                .w_full()
                .cursor_text()
                // Clicking an empty spot in the box also focuses the text box.
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |_, _, window, cx| window.focus(&focus, cx)),
                )
                // Esc saves and closes the box (gpui-kit's field passes it on).
                .on_action(
                    cx.listener(|this, _: &gpui_kit::component::input::Escape, _, cx| {
                        this.close_marker_edit(cx);
                        cx.notify();
                    }),
                )
                .kit_no_tabs()
                .min_h(px(h))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(theme::RADIUS))
                .bg(theme::card())
                .text_size(px(12.5))
                .child(input)
        };
        let name_focus = gpui::Focusable::focus_handle(self.markers.name.read(cx), cx);
        let note_focus = gpui::Focusable::focus_handle(self.markers.note.read(cx), cx);
        let name = crate::kit_field::input(&self.markers.name, 13.)
            .aria_label("Marker name")
            .into_any_element();
        // The kit pads a text area's lines by 4 and 0; the box's padding is set for 4 and 2.
        let note = div()
            .py(px(2.))
            .child(crate::kit_field::area(&self.markers.note, 13.).aria_label("Marker note"))
            .into_any_element();
        let current = m.color.map(|c| theme::doc_color(&c));
        let swatches = PALETTE.iter().enumerate().map(|(i, &(hex, name))| {
            let selected = current == hex.map(rgb);
            let fill = hex.map_or(theme::marker(), rgb);
            div()
                .id(SharedString::from(format!("marker-color-{i}")))
                .size(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if selected {
                    theme::fg()
                } else {
                    gpui::transparent_black().into()
                })
                .tooltip(theme::tooltip(name))
                .child(div().size(px(14.)).rounded_full().bg(fill))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_marker_color(hex.map(|h| theme::to_doc_color(rgb(h))));
                    cx.notify();
                }))
        });
        let rows = vec![
            div()
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(theme::icon("flag", 13.).text_color(marker_color(&m)))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::fg())
                                .child("Marker"),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::muted())
                                .child(theme::mixed(m.time.to_string())),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(label("Name"))
                        .child(field("marker-name", name_focus, name, 32.)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(label("Note"))
                        .child(field("marker-note", note_focus, note, 64.)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(label("Color"))
                        .child(div().flex().flex_wrap().gap(px(4.)).children(swatches)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pt(px(2.))
                        .child(
                            theme::icon_button(
                                "marker-delete",
                                "trash-2",
                                "Delete marker (⌥-click the flag)",
                                true,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.delete_edited_marker();
                                cx.notify();
                            })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .id("marker-cancel")
                                        .h(px(28.))
                                        .px(px(12.))
                                        .flex()
                                        .items_center()
                                        .rounded(px(theme::RADIUS))
                                        .text_size(px(12.5))
                                        .text_color(theme::fg2())
                                        .hover(|s| s.bg(theme::hover()))
                                        .active(|s| s.bg(theme::pressed()))
                                        .tooltip(theme::tooltip("Discard name and note changes"))
                                        .child("Cancel")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_marker_edit();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("marker-save")
                                        .h(px(28.))
                                        .px(px(12.))
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .rounded(px(theme::RADIUS))
                                        .bg(theme::accent())
                                        .hover(|s| s.bg(theme::accent_hover()))
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::on_accent())
                                        .tooltip(theme::tooltip("Save (↩)"))
                                        .child("Save")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_marker_edit(cx);
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        ];
        Some(self.popup_at(
            "marker-editor",
            &edit.anchor.clone(),
            260.,
            rows,
            |this| this.markers.close_requested = true,
            cx,
        ))
    }
}

/// The popover that opens while the pointer is on a marker flag: name, time and note with
/// Edit and Delete. It stays open while the pointer moves onto it (a short grace period covers
/// the gap from the flag).
#[derive(Clone, Copy)]
pub struct MarkerPop {
    pub index: usize,
    /// Under the flag (window coordinates).
    pub at: Point<Pixels>,
    pub over_flag: bool,
    pub over_pop: bool,
}

/// How long the popover waits after the pointer leaves before closing.
const POP_GRACE_MS: u64 = 220;

impl Editor {
    /// The pointer entered or left flag `index`; `at` is the flag's bottom-left corner.
    pub fn marker_flag_hover(
        &mut self,
        index: usize,
        hovered: bool,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if hovered {
            // Not while dragging a marker or editing one.
            if self.drag.is_some() || self.markers.edit.is_some() {
                return;
            }
            let over_pop = self
                .markers
                .pop
                .is_some_and(|p| p.index == index && p.over_pop);
            self.markers.pop = Some(MarkerPop {
                index,
                at,
                over_flag: true,
                over_pop,
            });
        } else if let Some(p) = self.markers.pop.as_mut()
            && p.index == index
        {
            p.over_flag = false;
            self.close_marker_pop_later(cx);
        }
        cx.notify();
    }

    fn close_marker_pop_later(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(POP_GRACE_MS))
                .await;
            let _ = this.update(cx, |e, cx| {
                if e.markers.pop.is_some_and(|p| !p.over_flag && !p.over_pop) {
                    e.markers.pop = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The hover popover, if open.
    pub fn marker_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use gpui::{Anchor, anchored, deferred, point};
        let pop = self.markers.pop?;
        if self.markers.edit.is_some() || self.drag.is_some() {
            return None;
        }
        let m = self.current_markers().get(pop.index)?.clone();
        let index = pop.index;
        let docked = self.marker_at_playhead() == Some(index);
        let name = if m.name.is_empty() {
            "Marker".to_string()
        } else {
            m.name.clone()
        };
        let button = |id: &'static str, icon: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex_1()
                .h(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .rounded(px(theme::RADIUS))
                .bg(theme::card())
                .hover(|s| s.bg(theme::hover()))
                .active(|s| s.bg(theme::pressed()))
                .text_size(px(12.))
                .text_color(theme::fg())
                .child(theme::icon(icon, 13.).text_color(theme::fg2()))
                .child(label)
        };
        let at = pop.at;
        let card =
            div()
                .id("marker-pop")
                .occlude()
                .w(px(240.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(theme::RADIUS_LG))
                .bg(theme::raised())
                .border_1()
                .border_color(theme::border())
                .shadow_lg()
                .text_size(px(12.))
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if let Some(p) = this.markers.pop.as_mut() {
                        p.over_pop = *hovered;
                        if !*hovered {
                            this.close_marker_pop_later(cx);
                        }
                    }
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(theme::icon("flag", 12.).text_color(marker_color(&m)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::fg())
                                .child(name),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(theme::muted())
                                .child(theme::mixed(m.time.to_string())),
                        ),
                )
                .when(!m.note.is_empty(), |d| {
                    d.child(
                        div()
                            .text_color(theme::fg2())
                            .line_height(px(17.))
                            .child(m.note.clone()),
                    )
                })
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            button("marker-pop-edit", "pen-line", "Edit").on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.markers.pop = None;
                                    this.open_marker_edit(index, at, window, cx);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(button("marker-pop-delete", "trash-2", "Delete").on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.markers.pop = None;
                                this.remove_marker(index);
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(if docked {
                            "Under the playhead. Double-click to edit"
                        } else {
                            "Click the flag to go to it, drag to move it"
                        }),
                );
        Some(
            deferred(
                anchored()
                    .position(at + point(px(-8.), px(4.)))
                    .anchor(Anchor::TopLeft)
                    .snap_to_window_with_margin(px(8.))
                    .child(theme::appear("marker-pop-in", card, -4.0, 110)),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
