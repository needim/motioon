//! Editor UI: toolbar, canvas, inspector and timeline.

use std::time::Duration;

use gpui::{
    AnyElement, Bounds, ClipboardItem, Context, Corners, FontWeight, Hsla, MouseButton,
    MouseDownEvent, MouseMoveEvent, RenderImage, Rgba, ScrollEvent, SharedString, Window, anchored,
    canvas, deferred, div, img, point, prelude::*, px, relative, size,
};
use motioon_model::{Layer, LayerKind, Shape, Time, inspect};
use serde_json::Value;
use std::sync::Arc;

use crate::editor::{
    Editor, FieldSpec, KeyRef, Pane, PaneSizes, RangeEdge, RightTab, key_tolerance,
};
use crate::theme;
use crate::theme::Appear as _;
use motioon_model::LockExt;

pub(crate) mod canvas;
pub(crate) mod inspector;
mod timeline;
mod toolbar;

const NAME_COL: f32 = 270.0;
/// Width of the icon strip in the left panel (visible even when the panel is closed).
const LEFT_RAIL: f32 = 48.0;
/// Height of a property row in the timeline.
const TRACK_H: f32 = 26.0;
const ROW_H: f32 = 28.0;
/// Audio, image and video rows are taller (waveform, thumbnail, frame strip).
const MEDIA_ROW_H: f32 = 45.0;

/// Inspector rows: full width or half (consecutive halves form a two-column row).
/// A lock right after a pair sits at the right of the row (aspect ratio lock).
#[derive(Default)]
struct Rows(Vec<(RowKind, AnyElement)>);

/// Width reserved on the left of the toolbar for the macOS traffic lights.
const TRAFFIC_LIGHTS_W: f32 = 96.;

/// The safe area button at the canvas's top right: its size and distance from the edge.
const SAFE_BTN: f32 = 32.;
const SAFE_BTN_INSET: f32 = 12.;

/// Diameter of the aspect ratio lock button.
const LOCK_SIZE: f32 = 22.;

#[derive(Clone, Copy, PartialEq)]
enum RowKind {
    Full,
    Half,
    Lock,
}

impl Rows {
    fn push(&mut self, e: AnyElement) {
        self.0.push((RowKind::Full, e));
    }

    fn half(&mut self, e: AnyElement) {
        self.0.push((RowKind::Half, e));
    }

    fn lock(&mut self, e: AnyElement) {
        self.0.push((RowKind::Lock, e));
    }

    fn extend(&mut self, items: impl IntoIterator<Item = AnyElement>) {
        for e in items {
            self.push(e);
        }
    }

    fn into_elements(self) -> Vec<AnyElement> {
        // The aspect ratio lock is overlaid exactly between the two fields: field widths
        // stay the same as in rows without a lock.
        let row = |a: AnyElement, b: Option<AnyElement>, lock: Option<AnyElement>| {
            div()
                .w_full()
                .flex_none()
                .relative()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().child(a))
                .child(div().flex_1().min_w_0().children(b))
                .children(lock.map(|l| {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(gpui::relative(0.5))
                        .ml(px(-LOCK_SIZE / 2.))
                        .flex()
                        .items_center()
                        .child(l)
                }))
                .into_any_element()
        };
        let mut out = Vec::new();
        let mut items = self.0.into_iter().peekable();
        while let Some((kind, e)) = items.next() {
            match kind {
                RowKind::Full => out.push(e),
                RowKind::Lock => out.push(e),
                RowKind::Half => {
                    let b = if items.peek().is_some_and(|(k, _)| *k == RowKind::Half) {
                        items.next().map(|(_, e)| e)
                    } else {
                        None
                    };
                    let lock =
                        if b.is_some() && items.peek().is_some_and(|(k, _)| *k == RowKind::Lock) {
                            items.next().map(|(_, e)| e)
                        } else {
                            None
                        };
                    out.push(row(e, b, lock));
                }
            }
        }
        out
    }
}

/// Resize handle on a panel edge: a thin blue line appears on hover.
fn resize_handle(id: &'static str, pane: Pane, cx: &mut Context<Editor>) -> AnyElement {
    let vertical = pane != Pane::Timeline;
    let line = div()
        .absolute()
        .bg(theme::accent())
        .opacity(0.0)
        .when(vertical, |d| d.top_0().bottom_0().left(px(2.)).w(px(2.)))
        .when(!vertical, |d| d.left_0().right_0().top(px(2.)).h(px(2.)));
    div()
        .id(id)
        .absolute()
        .when(vertical, |d| {
            d.top_0().bottom_0().w(px(6.)).cursor_col_resize()
        })
        // The right panel's handle is on its left edge, the left panel's on its right edge.
        .when(pane == Pane::Right, |d| d.left(px(-3.)))
        .when(pane == Pane::Left, |d| d.right(px(-3.)))
        .when(!vertical, |d| {
            d.left_0()
                .right_0()
                .top(px(-3.))
                .h(px(6.))
                .cursor_row_resize()
        })
        .group(id)
        .child(line.group_hover(id, |s| s.opacity(1.0)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.start_resize(pane, ev.position);
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .into_any_element()
}

fn is_animated(layer: &Layer, path: &str) -> bool {
    inspect::layer_value(layer, path).is_some_and(|v| v.get("keyframes").is_some())
}

/// The performance badge: whether it shows every stage, not only the frame rate and the GPU
/// time, and where it is (its stages open under it).
#[derive(Default)]
pub struct PerfBadge {
    /// In the toolbar (View ▸ Frame Cost).
    pub shown: bool,
    pub open: bool,
    button: std::rc::Rc<std::cell::Cell<Option<Bounds<gpui::Pixels>>>>,
}

impl PerfBadge {
    /// Shown when the person turned it on, or when frame costs are printed anyway.
    pub fn new() -> Self {
        Self {
            shown: crate::prefs::get(crate::prefs::SHOW_FRAME_COST)
                || crate::debug_control::launch().frame_time,
            ..Default::default()
        }
    }
}

impl Editor {
    /// Brings the panels' own controls in line with the document and the editor as the
    /// window is drawn (undo, an agent's edit or a key moves what they show): the toasts,
    /// which the window's notification list draws, the timeline zoom and volume sliders, the
    /// color picker's tracks, the easing field, and the menus' boxes that keep the focus
    /// once their menu is closed.
    fn sync_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_toasts(window, cx);
        self.sync_zoom_slider(window, cx);
        self.sync_volume_slider(window, cx);
        self.sync_picker_sliders(window, cx);
        self.sync_ease_input(window, cx);
        self.sync_popup_inputs(window, cx);
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.markers.close_requested) {
            self.close_marker_edit(cx);
        }
        if let Some((target, text)) = self.pending_inline.take() {
            self.begin_inline(target, text, 12., window, cx);
        }
        // Accessibility and accent settings have no change event here: re-read every 2 s (the
        // idle poll draws at least that often). Appearance changes arrive immediately.
        if self.system_checked.elapsed() > std::time::Duration::from_secs(2) {
            self.system_checked = std::time::Instant::now();
            if crate::system::refresh(window, cx) {
                cx.notify();
            }
        }
        self.timed_frame(window);
        self.load_ui_fonts(cx);
        self.track_window(window);
        self.track_selection();
        self.track_comp_path();
        // A changed canvas view is saved a moment later: one more frame then.
        if self.track_canvas_view() {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        self.sync_multi();
        self.track_layout(cx);
        // The file drag left the window (or was dropped elsewhere): no drop highlight.
        if self.file_drag.is_some()
            && !cx.has_active_drag()
            && crate::debug_control::launch().drop.is_none()
        {
            self.file_drag = None;
        }
        self.smooth.step();
        self.sync_panels(window, cx);
        // Every frame is drawn only while something is moving (playback, dragging, Assistant
        // response, background work). When idle the window is redrawn only on interaction and
        // periodic polling (see `Editor::new`): scrolling and the cursor stay smooth and the
        // CPU is not wasted.
        if self.needs_continuous_frames() {
            window.request_animation_frame();
        }
        self.sync_text_pick(window, cx);
        self.sync_inline(window, cx);
        // Panels must fit the window: at least ~360 px width and ~180 px height remain for the canvas.
        let view = window.viewport_size();
        let left_used = if self.left_open { self.panes.left } else { 0.0 } + LEFT_RAIL;
        let max_right = (f32::from(view.width) - 360.0 - left_used).max(PaneSizes::RIGHT_MIN);
        let max_left =
            (f32::from(view.width) - 360.0 - self.panes.right - LEFT_RAIL).max(PaneSizes::LEFT_MIN);
        self.panes.left = self.panes.left.min(max_left);
        let max_timeline =
            (f32::from(view.height) - 48.0 - 48.0 - 180.0).max(PaneSizes::TIMELINE_MIN);
        self.panes.right = self.panes.right.min(max_right);
        self.panes.timeline = self.panes.timeline.min(max_timeline);
        // Focus requested by an input or menu handler that had no window.
        match self.pending_focus.take() {
            Some(crate::editor::PendingFocus::Editor) => window.focus(&self.focus, cx),
            Some(crate::editor::PendingFocus::Field) => {
                let focus = self.field_input.focus_handle(cx);
                window.focus(&focus, cx);
            }
            Some(crate::editor::PendingFocus::Inline) => {
                let focus = self.inline_input.focus_handle(cx);
                window.focus(&focus, cx);
            }
            None => {}
        }
        // If a manually edited field lost focus, commit the value (click elsewhere, Tab...).
        let field_focused = self.field_input.is_focused(window, cx);
        if self.editing.is_some() {
            if field_focused {
                if let Some(e) = self.editing.as_mut() {
                    e.had_focus = true;
                }
            } else if self.editing.as_ref().is_some_and(|e| e.had_focus) {
                self.commit_field_edit(cx);
            }
        } else if field_focused {
            // Enter and Escape remove the number input while it still owns focus.
            // Subsequent shortcuts belong to the document once typing has ended.
            window.focus(&self.focus, cx);
        }

        // The first and the last thing painted note the time: what building, laying out and
        // painting the interface cost (see `Editor::timed_frame`).
        let frame_marks = self.frame_marks.clone();
        let paint_mark = move |last: bool| {
            let marks = frame_marks.clone();
            canvas(
                |_, _, _| {},
                move |_, _, _, _| {
                    let mut m = marks.get();
                    let now = Some(std::time::Instant::now());
                    if last {
                        m.last_paint = now;
                    } else {
                        m.first_paint = now;
                    }
                    marks.set(m);
                },
            )
            .absolute()
            .size_0()
        };
        let root = div()
            .child(self.smooth.listener(cx.entity_id()))
            .child(paint_mark(false))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .text_color(theme::fg())
            .track_focus(&self.focus)
            .key_context("Editor");
        crate::commands::listen(root, cx)
            // Since drawing is on demand, every click, release and key press requests a
            // redraw (a safeguard for handlers that change state without calling `notify`).
            // Keys bound to actions (such as Space → TogglePlay) never reach
            // `capture_key_down`; the key observer in `Editor::new` covers them.
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                // Any click clears the chat's text selection; a click on chat text starts a new
                // one right after (bubble phase).
                this.assistant.text_sel.clear();
                // A press anywhere ends an edit in place, which is written when its field loses
                // the focus. gpui-kit's controls (a button, a tab) keep a press from moving the
                // focus, so the window takes it here first; a field that is pressed takes it
                // right back as the press goes on.
                if this.inline_input.is_focused(window, cx)
                    || this.field_input.is_focused(window, cx)
                {
                    window.focus(&this.focus, cx);
                }
                // A press ends a hover scrub: the playhead is back before the click acts
                // (a click on the ruler then moves it; grabbing a layer does not).
                this.end_hover_scrub();
                cx.notify();
            }))
            .capture_any_mouse_up(cx.listener(|_, _: &gpui::MouseUpEvent, _, cx| cx.notify()))
            .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key == "v"
                    && !ev.is_held
                    && !ev.keystroke.modifiers.modified()
                    && this.focus.is_focused(window)
                    && this.overlays.open.is_none()
                    && this.text_pick.is_none()
                    && this.drag.is_none()
                {
                    this.clean_preview = true;
                    this.canvas_handle = None;
                    this.close_canvas_menu();
                    cx.stop_propagation();
                    window.prevent_default();
                }
                cx.notify();
            }))
            .capture_key_up(cx.listener(|this, ev: &gpui::KeyUpEvent, _, cx| {
                if ev.keystroke.key == "v" && std::mem::take(&mut this.clean_preview) {
                    cx.notify();
                }
            }))
            // A trackpad pinch zooms the canvas or the timeline, whichever it is over.
            .on_pinch(cx.listener(|this, ev: &gpui::PinchEvent, _, cx| {
                this.pointer = Some(ev.position);
                if this.gesture(crate::gestures::Gesture::Magnify(ev.delta as f64)) {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                // ⌥ measurements follow the pointer; ⌘ while moving turns snapping off.
                let redraw = this.track_pointer(ev.position, ev.modifiers);
                // The timeline's own handler ran first if the pointer is over it.
                let left_timeline =
                    !std::mem::take(&mut this.hover_scrub_seen) && this.end_hover_scrub();
                let redraw = redraw || left_timeline;
                // With the pen, the cursor is tracked even without dragging (rubber band line).
                if this.drag.is_some()
                    || this.path_drag.is_some()
                    || this.width_drag.is_some()
                    || this.pen.is_some()
                    || this.text_pick.as_ref().is_some_and(|p| p.dragging)
                {
                    this.drag_mods = ev.modifiers;
                    this.mouse_move(ev.position);
                    cx.notify();
                } else if redraw {
                    cx.notify();
                }
            }))
            .on_modifiers_changed(
                cx.listener(|this, ev: &gpui::ModifiersChangedEvent, _, cx| {
                    this.modifiers_changed(ev.modifiers);
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.mouse_up();
                    cx.notify();
                }),
            )
            // Files dragged over the window: highlight where they would land.
            .on_drag_move(cx.listener(
                |this, ev: &gpui::DragMoveEvent<gpui::ExternalPaths>, _, cx| {
                    let zone = Some(this.drop_zone_at(ev.event.position));
                    if this.file_drag != zone {
                        this.file_drag = zone;
                        cx.notify();
                    }
                },
            ))
            .on_drop(
                cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                    // Over the Media panel files are only added to the project's media; anywhere
                    // else they also become layers.
                    let zone = this.drop_zone_at(window.mouse_position());
                    this.file_drag = None;
                    match zone {
                        crate::editor::DropZone::Media => this.import_media(paths.paths(), false),
                        // On the chat: images for the message being written.
                        crate::editor::DropZone::Chat => this.attach_images(paths.paths()),
                        _ => this.import_files(paths.paths()),
                    }
                    cx.notify();
                }),
            )
            // While dragging, movement and release are tracked even when the cursor leaves the window
            // (element listeners only run while the cursor is over them). Needed so the cursor can
            // wrap around the screen edge during value drags. Events inside the window are handled
            // by the handlers above; here only those outside.
            .when(
                self.drag.is_some() || self.path_drag.is_some() || self.width_drag.is_some(),
                |d| {
                    let this = cx.entity().downgrade();
                    d.child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                let (moves, ups) = (this.clone(), this.clone());
                                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                                    if phase != gpui::DispatchPhase::Bubble
                                        || bounds.contains(&ev.position)
                                    {
                                        return;
                                    }
                                    let _ = moves.update(cx, |this, cx| {
                                        if this.drag.is_some()
                                            || this.path_drag.is_some()
                                            || this.width_drag.is_some()
                                            || this.text_pick.as_ref().is_some_and(|p| p.dragging)
                                        {
                                            this.drag_mods = ev.modifiers;
                                            this.mouse_move(ev.position);
                                            cx.notify();
                                        }
                                    });
                                });
                                window.on_mouse_event(
                                    move |ev: &gpui::MouseUpEvent, phase, _, cx| {
                                        if phase != gpui::DispatchPhase::Bubble
                                            || ev.button != MouseButton::Left
                                            || bounds.contains(&ev.position)
                                        {
                                            return;
                                        }
                                        let _ = ups.update(cx, |this, cx| {
                                            this.mouse_up();
                                            cx.notify();
                                        });
                                    },
                                );
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                },
            )
            .child(self.toolbar(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.left_sidebar(cx))
                    .child(self.canvas_area(window, cx))
                    .child(self.right_panel(window, cx)),
            )
            // The playback bar and timeline are a single full-width block; the resize
            // handle is on top of the block (the playback bar's top edge).
            .child(
                div()
                    .flex_none()
                    .relative()
                    .flex()
                    .flex_col()
                    .child(self.canvas_footer(window, cx))
                    .child(self.timeline(cx))
                    .child(resize_handle("resize-timeline", Pane::Timeline, cx)),
            )
            .child(self.smooth.areas())
            // Window overlays: first-run tips, then the modal command palette / shortcuts sheet.
            .children(self.tips_view(cx))
            .children(self.overlay_view(window, cx))
            .when(crate::shutdown::closing(window), |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(58.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .relative()
                                .child(crate::debug_control::target("window-close-pending"))
                                .px(px(16.))
                                .py(px(9.))
                                .rounded(px(8.))
                                .bg(theme::surface())
                                .border_1()
                                .border_color(theme::border())
                                .text_color(theme::muted())
                                .child("Stopping background work before closing…"),
                        ),
                )
            })
            .child(crate::theme::tooltip_events())
            .child(paint_mark(true))
    }
}

impl Editor {
    /// Left panel: the always-visible icon strip and the selected tab's content (closable,
    /// resizable from its edge).
    fn left_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        use crate::editor::LeftTab;
        let (open, current) = (self.left_open, self.left_tab);
        let rail = div()
            .w(px(LEFT_RAIL))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .pt(px(8.))
            .bg(theme::surface())
            .border_r_1()
            .border_color(theme::border())
            .children(LeftTab::ALL.map(|tab| {
                let active = open && tab == current;
                div()
                    .id(SharedString::from(format!("left-tab-{}", tab.label())))
                    .tooltip(theme::tooltip(crate::commands::with_keys(
                        tab.label(),
                        crate::commands::left_tab_command(tab),
                        cx,
                    )))
                    .size(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme::RADIUS))
                    .when(active, |d| d.bg(theme::accent_bg()))
                    .when(!active, |d| d.hover(|s| s.bg(theme::hover())))
                    .child(theme::icon(tab.icon(), 16.).text_color(if active {
                        theme::accent()
                    } else {
                        theme::muted()
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_left(tab);
                        cx.notify();
                    }))
            }));
        let panel = open.then(|| {
            let body = match current {
                LeftTab::Project => self.project_panel(cx),
                LeftTab::Media => self.media_panel(cx),
                LeftTab::Elements => self.elements_panel(cx),
                LeftTab::Background => self.background_panel(cx),
                LeftTab::Sfx => self.sfx_panel(cx),
                LeftTab::Captions => self.captions_panel(cx),
                LeftTab::Storyboard => self.storyboard_panel(cx),
            };
            div()
                .w(px(self.panes.left))
                .flex_none()
                .h_full()
                .relative()
                .flex()
                .flex_col()
                .bg(theme::surface())
                .border_r_1()
                .border_color(theme::border())
                .child(
                    div()
                        .h(px(44.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_between()
                        // Same 12 px inset as the body: the title lines up with the section
                        // titles, the close button with the sections' + buttons.
                        .px(px(12.))
                        .border_b_1()
                        .border_color(theme::border())
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::fg())
                                .child(current.label()),
                        )
                        .child(
                            theme::icon_button(
                                "left-close",
                                "panel-left-close",
                                "Close panel",
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.toggle_left(current);
                                    cx.notify();
                                },
                            )),
                        ),
                )
                // The scrollbar lies over the scrolling box, not in it: a full-size overlay
                // inside the padded box made its content 24 px taller than the box, so a
                // tab that fits still scrolled.
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .child(
                            div()
                                .id("left-body")
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&self.left_scroll)
                                .p(px(12.))
                                .child(self.smooth.area(&self.left_scroll))
                                .child(body),
                        )
                        .child(crate::smooth_scroll::scrollbar(
                            "left-scrollbar",
                            &self.left_scroll,
                        )),
                )
                .child({
                    let cell = self.left_panel_bounds.clone();
                    canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {})
                        .absolute()
                        .size_full()
                })
                .when(current == LeftTab::Media, |d| {
                    d.children(self.media_drop_overlay())
                })
                // Last: stays above the other elements.
                .child(resize_handle("resize-left", Pane::Left, cx))
        });
        div()
            .h_full()
            .flex_none()
            .flex()
            .child(rail)
            .children(panel)
            .into_any_element()
    }

    fn right_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let current = self.right_tab;
        // gpui-kit's tabs publish themselves to accessibility as tabs, with their label and
        // whether they are chosen.
        let tab = |id: &'static str,
                   icon: &'static str,
                   label: &'static str,
                   which: RightTab,
                   cx: &mut Context<Self>| {
            theme::tab_icon(icon, label, which == current)
                .child(crate::debug_control::target(id))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.right_tab = which;
                    cx.notify();
                }))
        };
        let tabs = theme::segmented("right-tabs")
            .focus_on_press(&self.focus)
            .child(tab(
                "tab-inspector",
                "sliders-horizontal",
                "Inspector",
                RightTab::Inspector,
                cx,
            ))
            .child(tab(
                "tab-assistant",
                "sparkles",
                "Assistant",
                RightTab::Assistant,
                cx,
            ));
        let body = match current {
            RightTab::Inspector => {
                let inspector = self.inspector(cx);
                // The open box shows the new value if it was not changed by hand (linked
                // fields such as the aspect ratio lock).
                self.refresh_open_field(window, cx);
                inspector
            }
            RightTab::Assistant => self.assistant_panel(cx),
        };
        let bounds_cell = self.right_panel_bounds.clone();
        div()
            .w(px(self.panes.right))
            .h_full()
            .flex_none()
            .relative()
            .child(
                canvas(move |b, _, _| bounds_cell.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .child(
                div()
                    .h(px(44.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(12.))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(tabs)
                    // History and new chat in the Assistant tab; in the other tab only an
                    // indicator while the Assistant is running.
                    .map(|d| match current {
                        RightTab::Assistant => d.child(self.assistant_header_actions(cx)),
                        RightTab::Inspector => d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .when(
                                    matches!(
                                        self.assistant.status,
                                        crate::assistant::AgentStatus::Busy
                                    ),
                                    |d| d.child(self.assistant_status_pill()),
                                )
                                .child(self.inspector_help(cx)),
                        ),
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    // The inspector provides its own padding (sticky header at full width); the
                    // chat runs up to the header, its messages fading under it.
                    .when(!matches!(current, RightTab::Inspector), |d| {
                        d.px(px(12.)).pb(px(12.))
                    })
                    .child(body),
            )
            // Over the chat while files are dragged over it.
            .children(self.chat_drop_overlay())
            // Last: stays above the other elements.
            .child(resize_handle("resize-right", Pane::Right, cx))
            .into_any_element()
    }

    /// Performance badge at the top right, left of MCP: canvas fps and GPU render time; a
    /// click opens it to every stage of a frame (`FrameCost`). Numbers are fixed-width (so
    /// the badge does not jitter as they change).
    pub(crate) fn stats(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.timings;
        let stat = |label: &'static str, value: String, width: f32, unit: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(div().text_color(theme::faint()).child(label))
                .child(
                    theme::num(div())
                        .w(px(width))
                        .flex()
                        .justify_end()
                        .text_color(theme::fg2())
                        .child(value),
                )
                .when(!unit.is_empty(), |d| {
                    d.child(div().ml(px(-2.)).text_color(theme::faint()).child(unit))
                })
        };
        let sep = || div().w(px(1.)).h(px(12.)).bg(theme::border());
        let ms_short = |d: Duration| format!("{:.1}", d.as_secs_f64() * 1000.0);
        // No frames are produced while idle; the numbers are only meaningful during
        // playback/dragging.
        let moving = self.needs_continuous_frames();
        let c = self.cost;
        let stage = |label: &'static str, ms: f64| {
            stat(
                label,
                if moving {
                    format!("{ms:.1}")
                } else {
                    "–".into()
                },
                28.,
                "",
            )
            .w_full()
            .justify_between()
        };
        let cell = self.stats.button.clone();
        let button = div()
            .id("perf-stats")
            .relative()
            .child(crate::debug_control::target("perf-stats"))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .h(px(28.))
            .rounded_full()
            .border_1()
            .border_color(theme::border())
            .text_size(px(theme::TEXT_XS))
            .tooltip(theme::tooltip(if self.stats.open {
                "Milliseconds per frame, stage by stage (click to close)"
            } else {
                "Frame rate and GPU time (click for every stage)"
            }))
            .child(
                canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.stats.open = !this.stats.open;
                cx.notify();
            }))
            .child(stat(
                "FPS",
                if moving {
                    format!("{:.0}", self.fps)
                } else {
                    "–".into()
                },
                16.,
                "",
            ))
            .child(sep())
            .child(stat("GPU", ms_short(t.render), 28., "ms"));
        if !self.stats.open {
            return button.into_any_element();
        }
        let at = self.stats.button.get().map_or(point(px(0.), px(0.)), |b| {
            b.bottom_right() + point(px(0.), px(6.))
        });
        let details = div()
            .id("perf-details")
            .relative()
            .child(crate::debug_control::target("perf-details"))
            .w(px(220.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(px(theme::TEXT_XS))
            .rounded(px(theme::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Milliseconds per frame"),
            )
            .child(stage("Scene", c.scene))
            .child(stage("GPU", c.gpu))
            .child(stage("Readback", c.read))
            .child(stage("Copy", c.copy))
            .child(stage("Interface", c.ui))
            .child(stage("Paint", c.paint))
            .child(stage("Rest", c.rest))
            .when(!moving, |d| {
                d.child(
                    div()
                        .text_color(theme::muted())
                        .child("Play the video to measure each stage"),
                )
            })
            .on_mouse_down_out(cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                if !crate::editor::on_trigger(&this.stats.button, ev.position) {
                    this.stats.open = false;
                    cx.notify();
                }
            }));
        div()
            .flex_none()
            .child(button)
            .child(deferred(
                anchored()
                    .position(at)
                    .anchor(gpui::Anchor::TopRight)
                    .snap_to_window_with_margin(px(8.))
                    .child(details),
            ))
            .into_any_element()
    }
}

impl Editor {
    /// Status row if a job is running.
    fn job_status(&self) -> Option<AnyElement> {
        self.job.as_ref().map(|job| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(11.5))
                .text_color(theme::accent_text())
                .child(theme::spinner(12., theme::accent_text()))
                .child(format!("{} in progress…", job.label))
                .into_any_element()
        })
    }
}

fn preset_chip(id: &'static str, label: &'static str, selected: bool) -> gpui::Stateful<gpui::Div> {
    // A choice among presets: field-style boxes, the selected one tinted with the accent.
    div()
        .id(SharedString::from(format!("preset-{id}")))
        .flex_none()
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(theme::RADIUS))
        .text_size(px(12.))
        .bg(if selected {
            theme::accent_bg()
        } else {
            theme::card()
        })
        .text_color(if selected {
            theme::accent_text()
        } else {
            theme::fg2()
        })
        .when(!selected, |d| {
            d.hover(|s| theme::state_text(s, theme::fg(), Some(12.), None).bg(theme::hover()))
                .active(|s| theme::state_text(s, theme::fg(), Some(12.), None).bg(theme::pressed()))
        })
        .child(label)
}

/// Keeps dynamic paths (`effects.0.radius`) as `&'static str`; each path is allocated once.
pub(crate) fn intern(s: &str) -> &'static str {
    static POOL: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut pool = POOL.locked();
    if let Some(found) = pool.iter().find(|p| **p == s) {
        return found;
    }
    let leaked: &'static str = Box::leak(s.to_string().into_boxed_str());
    pool.push(leaked);
    leaked
}

/// Small header of a field group within a section (Figma's "Position", "Weight").
pub(crate) fn sub_label(text: &'static str) -> AnyElement {
    div()
        .w_full()
        .flex_none()
        .mb(px(-2.))
        .text_size(px(11.5))
        .text_color(theme::muted())
        .child(text)
        .into_any_element()
}

/// Two group headers side by side (above two-column fields).
pub(crate) fn sub_labels(a: &'static str, b: &'static str) -> AnyElement {
    div()
        .w_full()
        .flex_none()
        .mb(px(-2.))
        .flex()
        .gap(px(8.))
        .text_size(px(11.5))
        .text_color(theme::muted())
        .child(div().flex_1().child(a))
        .child(div().flex_1().child(b))
        .into_any_element()
}

pub(crate) fn section(title: &'static str) -> AnyElement {
    section_with(title, true)
}

/// Section header without the divider above it: the first section of a panel, or one that
/// belongs with the one before it.
pub(crate) fn section_plain(title: &'static str) -> AnyElement {
    section_with(title, false)
}

/// Height of a compact section header (an empty optional section, a closed collapsible one),
/// from the hairline above it to where the panel's 8 px gap begins.
const COMPACT_ROW_H: f32 = 36.0;
/// Space above the title inside that height, equal to the panel's gap below it, so the title
/// sits midway between its own hairline and the next one instead of hugging the one above.
const COMPACT_ROW_PAD: f32 = 8.0;

/// An optional section's header (Stroke, Effects, Motion blur…): the full header when it has
/// content, a compact one when it is empty, so empty sections read as a quiet list of what
/// can be added rather than as sections as heavy as the ones in use.
pub(crate) fn optional_section(title: &'static str, action: AnyElement, empty: bool) -> AnyElement {
    if !empty {
        return section_action(title, action);
    }
    div()
        .w_full()
        .flex_none()
        .flex()
        .flex_col()
        .child(div().h(px(1.)).mx(px(-12.)).bg(theme::border()))
        .child(
            div()
                .h(px(COMPACT_ROW_H))
                .pt(px(COMPACT_ROW_PAD))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(theme::muted())
                        .child(title),
                )
                .child(action),
        )
        .into_any_element()
}

/// What an empty tab shows: an icon on a tile, a title, one line of what goes here, and the
/// way to add the first one under them (`actions`).
pub(crate) fn empty_state(
    icon: &'static str,
    title: &'static str,
    line: &'static str,
    actions: Vec<AnyElement>,
) -> AnyElement {
    div()
        .w_full()
        .pt(px(32.))
        .pb(px(8.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .size(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme::RADIUS_LG))
                .bg(theme::card())
                .child(theme::icon(icon, 18.).text_color(theme::fg2())),
        )
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::fg())
                .child(title),
        )
        .child(
            div()
                .max_w(px(230.))
                .text_size(px(theme::TEXT_XS))
                .line_height(px(17.))
                .text_color(theme::muted())
                .text_center()
                .child(line),
        )
        .when(!actions.is_empty(), |d| {
            d.child(div().pt(px(6.)).flex().gap(px(6.)).children(actions))
        })
        .into_any_element()
}

/// A disclosure inside a section: a header row with a chevron that opens or closes `content`
/// (gpui-kit's Collapsible), closed by default for settings used now and then.
pub(crate) fn disclosure(
    id: &'static str,
    title: impl Into<SharedString>,
    open: bool,
    on_toggle: impl Fn(&mut Editor, &mut Context<Editor>) + 'static,
    content: Vec<AnyElement>,
    cx: &mut Context<Editor>,
) -> AnyElement {
    let header = div()
        .id(id)
        .relative()
        .child(crate::debug_control::target(id))
        .w_full()
        .h(px(28.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(theme::RADIUS))
        .hover(|s| s.bg(theme::hover()))
        .text_size(px(12.5))
        .text_color(theme::muted())
        .child(
            theme::icon(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                13.,
            )
            .text_color(theme::muted()),
        )
        .child(title.into())
        .on_click(cx.listener(move |this, _, _, cx| {
            on_toggle(this, cx);
            cx.notify();
        }));
    gpui_kit::component::collapsible::Collapsible::new()
        .open(open)
        .w_full()
        .gap(px(8.))
        .child(header)
        .content(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(content),
        )
        .into_any_element()
}

/// A section closed by default: its header (a hairline, a chevron and its title) opens or
/// closes its `content` (gpui-kit's Collapsible). For tools used now and then.
pub(crate) fn collapsible_section(
    id: &'static str,
    title: impl Into<SharedString>,
    open: bool,
    on_toggle: impl Fn(&mut Editor, &mut Context<Editor>) + 'static,
    content: Vec<AnyElement>,
    cx: &mut Context<Editor>,
) -> AnyElement {
    let header = div()
        .id(id)
        .relative()
        .child(crate::debug_control::target(id))
        .w_full()
        .h(px(COMPACT_ROW_H))
        .pt(px(COMPACT_ROW_PAD))
        .flex()
        .items_center()
        .justify_between()
        .text_size(px(13.))
        .text_color(if open { theme::fg() } else { theme::muted() })
        .when(open, |d| d.font_weight(FontWeight::MEDIUM))
        .child(title.into())
        .child(
            theme::icon(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                14.,
            )
            .text_color(theme::muted()),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            on_toggle(this, cx);
            cx.notify();
        }));
    div()
        .w_full()
        .flex_none()
        .flex()
        .flex_col()
        .child(div().h(px(1.)).mx(px(-12.)).bg(theme::border()))
        .child(
            gpui_kit::component::collapsible::Collapsible::new()
                .open(open)
                .w_full()
                .gap(px(8.))
                .child(header)
                .content(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .children(content),
                ),
        )
        .into_any_element()
}

/// Section header with a button on its right.
pub(crate) fn section_action(title: &'static str, action: AnyElement) -> AnyElement {
    div()
        .w_full()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(10.))
        .mt(px(6.))
        .child(div().h(px(1.)).mx(px(-12.)).bg(theme::border()))
        .child(
            div()
                .pt(px(4.))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::fg())
                        .child(title),
                )
                .child(action),
        )
        .into_any_element()
}

/// Section header; `divider`: a divider above it extending to the panel edges (not in
/// the first section, where the header's bottom border is enough).
fn section_with(title: &'static str, divider: bool) -> AnyElement {
    div()
        .w_full()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(10.))
        .when(divider, |d| {
            d.mt(px(6.))
                .child(div().h(px(1.)).mx(px(-12.)).bg(theme::border()))
        })
        .child(
            div()
                .pt(px(4.))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::fg())
                .child(title),
        )
        .into_any_element()
}

/// Name of a property row in the timeline.
pub(crate) fn track_label(layer: &Layer, path: &str) -> String {
    let fixed = match path {
        "transform.position" => "Position",
        "transform.anchor" => "Anchor",
        "transform.scale" => "Scale",
        "transform.rotation" => "Rotation",
        "opacity" => "Opacity",
        "shape.size" | "size" => "Size",
        "shape.radius" => "Corner",
        "fill" => "Fill",
        "color" => "Color",
        "volume" => "Volume",
        "fade_in" => "Fade in",
        "fade_out" => "Fade out",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.to_string();
    }
    let parts: Vec<&str> = path.split('.').collect();
    if let ["effects", i, param, ..] = parts.as_slice()
        && let Some(e) = i.parse::<usize>().ok().and_then(|i| layer.effects.get(i))
    {
        return format!(
            "{} · {}",
            crate::presentation::effect_title(&e.kind, true),
            param
        );
    }
    path.to_string()
}

/// Value shown in a property row: in the unit the model gives the path, as the Inspector
/// writes it.
fn track_value(path: &str, v: &Value) -> String {
    let unit = motioon_model::path::info(path).unit;
    let show = |x: &Value| {
        crate::presentation::show(
            unit,
            x.as_f64().unwrap_or(0.0),
            crate::presentation::Digits::of(unit),
        )
    };
    match v {
        Value::Number(_) => show(v),
        Value::Array(a) => a.iter().map(show).collect::<Vec<_>>().join(", "),
        Value::String(c) => c.trim_start_matches('#').to_uppercase(),
        _ => String::new(),
    }
}
