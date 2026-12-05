//! The canvas area: the preview with its overlays, the format picker, the safe-area menu and the footer (playback, layer edit buttons, zoom).

use super::*;
use crate::commands::{self, with_keys};
use crate::focus::{FocusItem as _, MenuTrap as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};

/// The canvas area's own menus: the safe-area button's menu, and the pick menu
/// (the layers under a right press) with the row under the pointer, outlined on the canvas.
#[derive(Default)]
pub struct CanvasChrome {
    pub safe_menu: bool,
    /// Where the canvas was last right-pressed over a layer: the pick menu lists the layers
    /// under it.
    pub pick_at: Option<gpui::Point<gpui::Pixels>>,
    pub menu_hover: Option<motioon_model::LayerId>,
}

impl Editor {
    /// The bar below the canvas: safe area on the left, playback and duration in the middle,
    /// undo / redo on the right.
    pub(super) fn canvas_footer(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (can_undo, can_redo) = {
            let s = self.session.locked();
            (s.can_undo(), s.can_redo())
        };
        let time = |s: f64| {
            let s = s.max(0.0);
            format!("{:02}:{:05.2}", (s / 60.0).floor() as u32, s % 60.0)
        };
        use crate::accessibility::{Input, Value, button, control};
        let toggle_label = if self.playing { "Pause" } else { "Play" };
        let (toggle, restart) = (
            commands::editor_run(&commands::TogglePlay),
            commands::editor_run(&commands::RestartPlay),
        );
        let playback = div()
            .relative()
            .child(crate::debug_control::target("footer-playback"))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                // Restart: jump to the start and play (also while playing; the audio clock
                // re-seeks because `t` changed).
                theme::command_button(
                    "to-start",
                    "replay",
                    "Play from start",
                    &commands::RestartPlay,
                    true,
                    cx,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    restart(this, window, cx);
                    cx.notify();
                })),
            )
            .child(
                div()
                    .id("play")
                    .relative()
                    .child(button(
                        cx,
                        "Playback",
                        None,
                        "play",
                        toggle_label,
                        Value::Button { selected: None },
                        toggle,
                    ))
                    .tooltip(theme::tooltip(with_keys(
                        if self.playing { "Pause" } else { "Play" },
                        &commands::TogglePlay,
                        cx,
                    )))
                    .size(px(30.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(theme::accent())
                    .hover(|s| s.bg(theme::accent_hover()))
                    .active(|s| s.bg(theme::accent_pressed()))
                    .child(
                        theme::icon(
                            if self.playing {
                                "pause-filled"
                            } else {
                                "play-filled"
                            },
                            14.,
                        )
                        .text_color(theme::on_accent()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        toggle(this, window, cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .relative()
                    .child(control(
                        cx,
                        "Playback",
                        None,
                        "playhead",
                        "Playhead, seconds",
                        Value::Slider {
                            seconds: self.playhead_time(),
                            duration: self.duration(),
                        },
                        |editor, input, _, _| match input {
                            Input::Step(direction) => editor.step(direction),
                            Input::Set(seconds) => {
                                if let Ok(seconds) = seconds.parse::<f64>()
                                    && seconds.is_finite()
                                {
                                    editor.playing = false;
                                    editor.hover_scrub = None;
                                    editor.t = seconds.clamp(0., editor.duration());
                                    let (start, length) = editor.view();
                                    if editor.t < start || editor.t > start + length {
                                        editor.timeline_view.start = editor.t;
                                    }
                                }
                            }
                            Input::Press | Input::ScrollIntoView => {}
                        },
                    ))
                    .ml(px(8.))
                    .flex()
                    .items_baseline()
                    .gap(px(6.))
                    .map(theme::num)
                    .text_size(px(12.))
                    .child(div().text_color(theme::fg()).child(time(self.t)))
                    .child(
                        div()
                            .text_color(theme::faint())
                            .child(format!("/ {}", time(self.duration()))),
                    ),
            )
            .children(self.level_meter());
        let actions = div()
            .relative()
            .child(crate::debug_control::target("footer-actions"))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(2.))
            .child(
                theme::command_button("undo", "undo-2", "Undo", &commands::Undo, can_undo, cx)
                    .on_click(cx.listener(|this, _, _, _| this.undo())),
            )
            .child(
                theme::command_button("redo", "redo-2", "Redo", &commands::Redo, can_redo, cx)
                    .on_click(cx.listener(|this, _, _, _| this.redo())),
            )
            .child(self.undo_history_button(cx))
            .child(div().w(px(1.)).h(px(18.)).mx(px(6.)).bg(theme::border()))
            .child(self.zoom_controls(cx));
        let bar = div()
            .flex_none()
            .flex()
            .px(px(14.))
            .border_t_1()
            .border_color(theme::border())
            .bg(theme::surface());
        // The meter and editing controls need separate rows in narrow windows.
        // Keeping every control avoids making the audio meter overlap undo and redo.
        if f32::from(window.viewport_size().width) < 1100. {
            bar.flex_col()
                .gap(px(4.))
                .py(px(6.))
                .child(div().flex().items_center().justify_center().child(playback))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(self.layer_edit_buttons(cx))
                        .child(actions),
                )
                .into_any_element()
        } else {
            bar.h(px(48.))
                .items_center()
                .gap(px(12.))
                .child(self.layer_edit_buttons(cx))
                .child(playback)
                .child(actions)
                .into_any_element()
        }
    }

    /// A fade handle of a sound's bar on the timeline (like iMovie's): a dot at the top of
    /// the bar where the fade in ends or the fade out begins; dragging it inwards makes the
    /// fade longer. `at`: its place from the track's left edge in pixels (it is a child of
    /// the track row). Without a fade the two are in the bar's top corners, above the trim
    /// handles in the middle of its sides. Appears on hovering the row (always when
    /// selected, or when the fade is not zero).
    pub(super) fn fade_handle(
        &self,
        id: &motioon_model::LayerId,
        out: bool,
        at: f32,
        fade: f64,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bar_group = SharedString::from(format!("track-{id}"));
        let layer = id.clone();
        let name = if out { "fade-out" } else { "fade-in" };
        let tip = format!(
            "{}: {}",
            if out { "Fade out" } else { "Fade in" },
            motioon_model::Time::from_millis((fade * 1000.0).round() as i64)
        );
        div()
            .id(SharedString::from(format!("{name}-{id}")))
            .absolute()
            // Its middle is on the bar's top edge, where the fade's arc ends.
            .top(px(super::timeline::BAR_TOP - 6.))
            .left(px(at - 6.))
            .size(px(12.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_ew_resize()
            .tooltip(theme::tooltip(crate::ui::intern(&tip)))
            .child(crate::debug_control::target(format!("{name}:{id}")))
            // A ring, not a filled dot: told apart at a glance from the trim handles (white
            // pills) it sits next to in the corners.
            .child(
                div()
                    .size(px(9.))
                    .rounded_full()
                    .bg(theme::fade_handle_fill())
                    .border_2()
                    .border_color(theme::warn())
                    .shadow_sm()
                    .opacity(if selected || fade > 0.0 { 1. } else { 0. })
                    .group_hover(bar_group, |s| s.opacity(1.)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.start_fade(layer.clone(), out, ev.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// Handle on the left or right edge of a timeline bar. Appears on hovering the bar
    /// (always when selected); its background is highlighted while over the handle;
    /// dragging trims / extends the layer.
    pub(super) fn layer_edge_handle(
        &self,
        id: &motioon_model::LayerId,
        edge: RangeEdge,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let end = matches!(edge, RangeEdge::End);
        let bar_group = SharedString::from(format!("bar-{id}"));
        let layer = id.clone();
        div()
            .id(SharedString::from(format!("edge-{id}-{end}")))
            .absolute()
            .top_0()
            .bottom_0()
            .when(end, |d| d.right_0().rounded_r(px(5.)))
            .when(!end, |d| d.left_0().rounded_l(px(5.)))
            .w(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_ew_resize()
            // White fill + dark border: visible on images, video frames and the selected (blue)
            // bar too.
            .hover(|s| s.bg(theme::handle_hover()))
            .child(
                div()
                    .w(px(5.))
                    .h(relative(0.6))
                    .rounded_full()
                    .bg(theme::handle_fill())
                    .border_1()
                    .border_color(theme::handle_edge())
                    .shadow_sm()
                    .opacity(if selected { 1. } else { 0. })
                    .group_hover(bar_group, |s| s.opacity(1.)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.start_layer_edge(layer.clone(), edge, ev.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// Duplicate, delete, split, trim left and trim right buttons for the selected layer.
    pub(super) fn layer_edit_buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let has = self.selection.is_some();
        let cut = has && self.can_cut_selection();
        let button = |id: &'static str,
                      icon: &'static str,
                      name: &str,
                      command: &dyn gpui::Action,
                      enabled: bool,
                      action: fn(&mut Editor),
                      cx: &mut Context<Self>| {
            theme::command_button(id, icon, name, command, enabled, cx)
                .relative()
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        action(this);
                        cx.notify();
                    }))
                })
        };
        div()
            .relative()
            .child(crate::debug_control::target("footer-edits"))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(button(
                "layer-duplicate",
                "copy",
                "Duplicate",
                &commands::DuplicateLayer,
                has,
                Editor::duplicate_selection,
                cx,
            ))
            .child(button(
                "layer-remove",
                "trash-2",
                "Delete",
                &commands::DeleteLayer,
                has,
                Editor::delete_selection,
                cx,
            ))
            .child(button(
                "layer-ripple-delete",
                "ripple-delete",
                "Ripple delete",
                &commands::RippleDelete,
                has,
                Editor::ripple_delete_selection,
                cx,
            ))
            .child(div().w(px(1.)).h(px(18.)).mx(px(6.)).bg(theme::border()))
            .child(button(
                "layer-split",
                "scissors",
                "Split at playhead",
                &commands::SplitLayer,
                cut,
                Editor::split_selection,
                cx,
            ))
            .child(button(
                "layer-trim-start",
                "arrow-left-to-line",
                "Trim start (drop before)",
                &commands::TrimLayerStart,
                cut,
                Editor::trim_selection_start,
                cx,
            ))
            .child(button(
                "layer-trim-end",
                "arrow-right-to-line",
                "Trim end (drop after)",
                &commands::TrimLayerEnd,
                cut,
                Editor::trim_selection_end,
                cx,
            ))
            .child(div().w(px(1.)).h(px(18.)).mx(px(6.)).bg(theme::border()))
            .child(
                button(
                    "layer-deselect",
                    "deselect",
                    "Deselect",
                    &commands::Deselect,
                    has,
                    Editor::deselect_all,
                    cx,
                )
                .relative()
                .child(crate::debug_control::target("layer-deselect")),
            )
            // Focus: only the selected layer (and what is inside it) is shown and can be
            // picked. Lit while it is on; it can be turned off without a selection.
            .child({
                let on = self.focus_layer.is_some();
                button(
                    "layer-focus",
                    "focus",
                    if on {
                        "Leave focus"
                    } else {
                        "Focus on this layer"
                    },
                    &commands::ToggleFocus,
                    has || on,
                    Editor::toggle_focus,
                    cx,
                )
                .relative()
                .child(crate::debug_control::target("layer-focus"))
                .when(on, |d| d.bg(theme::accent_bg()))
            })
            // Only while a single video with audio is selected.
            .when(self.multi.is_empty() && self.can_detach_audio(), |d| {
                d.child(div().w(px(1.)).h(px(18.)).mx(px(6.)).bg(theme::border()))
                    .child(
                        theme::icon_button(
                            "layer-detach-audio",
                            "unlink-2",
                            "Detach audio to layer",
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.detach_audio_selection();
                            cx.notify();
                        })),
                    )
            })
            .when(!self.multi.is_empty(), |d| {
                d.child(div().w(px(1.)).h(px(18.)).mx(px(6.)).bg(theme::border()))
                    .child(
                        div()
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::muted())
                            .child(format!("{} layers selected", self.multi.len() + 1)),
                    )
            })
            .into_any_element()
    }

    /// Timeline zoom: zoom out, slider, zoom in, fit.
    /// (⌘ + scroll works too.)
    pub(super) fn zoom_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let editor = cx.entity().downgrade();
        let slider = div().w(px(96.)).child(crate::kit_slider::slider(
            &self.timeline_view.zoom_slider,
            "Timeline zoom",
            "tl-zoom-slider",
            theme::card().into(),
            None,
            move |_, _, cx| {
                let _ = editor.update(cx, |this, cx| {
                    this.drag = Some(crate::editor::Drag::Zoom { moved: false });
                    cx.notify();
                });
            },
            cx,
        ));
        let anchor = |this: &Editor| {
            // If the playhead is visible, zoom around it.
            let (v0, len) = this.view();
            ((this.t - v0) / len).clamp(0.0, 1.0)
        };
        let snapping = self.snapping;
        let scrubbing = self.scrubbing;
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                theme::command_button(
                    "tl-marker",
                    "flag",
                    "Add / remove marker",
                    &commands::ToggleMarker,
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_marker_at_playhead();
                    cx.notify();
                })),
            )
            .child(
                div()
                    .id("tl-magnet")
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme::RADIUS))
                    .when(snapping, |d| d.bg(theme::selected()))
                    .hover(|s| s.bg(theme::card()))
                    .child(theme::icon("magnet", 15.).text_color(if snapping {
                        theme::accent_text()
                    } else {
                        theme::fg2()
                    }))
                    .tooltip(theme::tooltip(with_keys(
                        if snapping {
                            "Snapping on"
                        } else {
                            "Snapping off"
                        },
                        &commands::ToggleSnapping,
                        cx,
                    )))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_snapping();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("tl-scrubbing")
                    .relative()
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme::RADIUS))
                    .when(scrubbing, |d| d.bg(theme::selected()))
                    .hover(|s| s.bg(theme::card()))
                    .child(theme::icon("scrub", 15.).text_color(if scrubbing {
                        theme::accent_text()
                    } else {
                        theme::fg2()
                    }))
                    .child(crate::debug_control::target("tl-scrubbing"))
                    .tooltip(theme::tooltip(with_keys(
                        if scrubbing {
                            "Scrubbing on: the frame follows the pointer over the timeline"
                        } else {
                            "Scrubbing off: turn on to see the frame under the pointer"
                        },
                        &commands::ToggleScrubbing,
                        cx,
                    )))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_scrubbing();
                        cx.notify();
                    })),
            )
            .child(div().w(px(1.)).h(px(18.)).mx(px(4.)).bg(theme::border()))
            .child(
                theme::icon_button(
                    "tl-zoom-out",
                    "zoom-out",
                    "Zoom out  ⌘ + scroll",
                    self.timeline_view.zoom > 1.0,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.animate_view(|this| {
                        let a = anchor(this);
                        this.zoom_timeline(0.5, a);
                    });
                    cx.notify();
                })),
            )
            .child(slider)
            .child(
                theme::icon_button("tl-zoom-in", "zoom-in", "Zoom in  ⌘ + scroll", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.animate_view(|this| {
                            let a = anchor(this);
                            this.zoom_timeline(2.0, a);
                        });
                        cx.notify();
                    }),
                ),
            )
            .child(
                theme::command_button(
                    "tl-fit",
                    "arrow-right-left",
                    "Zoom to Fit",
                    &commands::ZoomToFit,
                    self.timeline_view.zoom > 1.0,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.zoom_to_fit();
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    /// Format picker: the project's formats, and the gear that opens the format settings
    /// (which sizes the project has, each with a switch).
    pub(super) fn format_picker(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        // Formats turned off have no pill (the gear's settings turn them on).
        // Named as the Preview names them: a preset's size by its ratio (9:16), any other size
        // by its pixels; the name and the size are in the tooltip. Two formats of one ratio
        // are told apart by their pixels.
        let enabled: Vec<&motioon_model::Format> =
            self.base.formats.iter().filter(|f| f.enabled).collect();
        let ratio_of = |f: &motioon_model::Format| {
            motioon_model::FORMAT_PRESETS
                .iter()
                .find(|p| p.width == f.width && p.height == f.height)
                .map(|p| p.ratio)
        };
        let formats: Vec<(motioon_model::FormatId, String, String)> = enabled
            .iter()
            .map(|f| {
                let pixels = format!("{}×{}", f.width, f.height);
                let label = match ratio_of(f) {
                    Some(r) if enabled.iter().filter(|o| ratio_of(o) == Some(r)).count() == 1 => {
                        r.to_string()
                    }
                    _ => pixels.clone(),
                };
                let tip = if f.name.is_empty() || f.name == pixels {
                    pixels
                } else {
                    format!("{} · {pixels}", f.name)
                };
                (f.id.clone(), label, tip)
            })
            .collect();
        let existing = self.base.formats.clone();
        let seen = (self.format_id.clone(), formats.len());
        if self.format_bar.seen.as_ref() != Some(&seen) {
            if let Some(index) = formats.iter().position(|(id, _, _)| id == &self.format_id) {
                self.format_bar.scroll.scroll_to_item(index);
            }
            self.format_bar.seen = Some(seen);
        }
        let main_size = existing.first().map(|f| (f.width, f.height));
        // Format settings: every preset size and the custom ones, each with a switch. It
        // opens in a popover below the gear (`format-add`), which places it and closes it,
        // and stays where it opened: a pill switched on or off moves the gear, not the menu.
        let gear_now = self.format_bar.gear.get().map(|b| b.bottom_left());
        if !self.format_bar.menu {
            self.format_bar.menu_at = None;
            // Opened again, it starts at its top.
            self.format_bar
                .menu_scroll
                .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        } else if self.format_bar.menu_at.is_none() {
            self.format_bar.menu_at = gear_now;
        }
        let shift = self
            .format_bar
            .menu_at
            .zip(gear_now)
            .map_or(px(0.), |(at, now)| at.x - now.x);
        let menu = self.format_bar.menu.then(|| {
            div()
                .relative()
                .left(shift)
                .child(crate::debug_control::target("format-popup"))
                .child(
                    div()
                        .id("format-menu")
                        // Tab stays among its boxes while it is open.
                        .menu_trap("format-menu", &self.format_bar.menu_focus)
                        .w(px(320.))
                        // Leave both 8px window margins and the 6px gap below the gear.
                        // The remembered sizes have no limit: past this, the menu scrolls.
                        .max_h(px(620.).min(window.viewport_size().height - px(22.)))
                        .overflow_y_scroll()
                        .track_scroll(&self.format_bar.menu_scroll)
                        .p(px(4.))
                        .rounded(px(theme::RADIUS_LG))
                        .bg(theme::raised())
                        .border_1()
                        .border_color(theme::border())
                        .shadow_lg()
                        .child(
                            theme::menu_rows(motioon_model::FORMAT_PRESETS.iter().enumerate().map(
                                |(i, p)| {
                                    // One row per resolution; what it is for and the platforms below.
                                    let (w, h) = (p.width, p.height);
                                    let on = existing.iter().any(|f| f.enabled && p.matches(f));
                                    let locked = main_size == Some((w, h));
                                    format_row(FormatRow {
                                        id: ("format-preset", i).into(),
                                        target: format!("format-preset:{}", p.id),
                                        size: (w, h),
                                        title: p.name.into(),
                                        numeric: false,
                                        ratio: p.ratio.into(),
                                        detail: Some(format!("{w}×{h}")),
                                        note: format_note(p.id),
                                        logos: format_logos(p.id),
                                        on,
                                        locked,
                                        remove: None,
                                    })
                                    .when(!locked, |d| {
                                        d.focus_item(
                                            &self.focus_items,
                                            format!("format-preset:{}", p.id),
                                            cx,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.toggle_sized_format(w, h, |this| {
                                                    this.add_format(i)
                                                });
                                                cx.notify();
                                            }),
                                        )
                                    })
                                },
                            ))
                            .children(self.custom_sizes_rows(cx))
                            .child(self.custom_format_row(cx)),
                        )
                        .child(crate::smooth_scroll::scrollbar(
                            "format-menu-scrollbar",
                            &self.format_bar.menu_scroll,
                        ))
                        .popup_in("format-menu-in", true),
                )
                .into_any_element()
        });
        div()
            .relative()
            .child(crate::debug_control::target("toolbar-formats"))
            .min_w_0()
            .max_w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            // gpui-kit's tabs scroll sideways when they do not fit (a mouse wheel too), and
            // keep the gear at the strip's end.
            .child(
                div()
                    .relative()
                    .min_w_0()
                    .max_w_full()
                    .child(crate::debug_control::target("format-tabs"))
                    .child(
                        theme::segmented("format-tabs")
                            .focus_on_press(&self.focus)
                            .min_w_0()
                            .max_w_full()
                            .track_scroll(&self.format_bar.scroll)
                            .max_tab_width(180.)
                            .children(formats.into_iter().map(|(id, label, tip)| {
                                let selected = id == self.format_id;
                                let target = id.clone();
                                theme::tab(label, selected)
                                    .tooltip(theme::tooltip(tip))
                                    .child(crate::debug_control::target(format!("format:{id}")))
                                    .when(selected, |d| {
                                        d.child(crate::debug_control::target("format-active"))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_format(target.clone());
                                        cx.notify();
                                    }))
                            }))
                            .suffix(div().flex_none().child({
                                let cell = self.format_bar.gear.clone();
                                let gear = div()
                                    .id("format-add")
                                    .relative()
                                    .child(crate::debug_control::target("format-add"))
                                    .child(
                                        canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {})
                                            .absolute()
                                            .size_full(),
                                    )
                                    .size(px(24.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .hover(|s| s.bg(theme::hover()))
                                    .tooltip(theme::tooltip(
                                        "Formats: the sizes this project is made in",
                                    ))
                                    .child(theme::icon("settings", 14.).text_color(theme::muted()));
                                let editor = cx.entity().downgrade();
                                crate::popover::popover(
                                    "format-popover",
                                    self.format_bar.menu,
                                    menu,
                                    gear.into_any_element(),
                                    move |open, cx| {
                                        let _ = editor.update(cx, |editor, cx| {
                                            editor.format_bar.menu = open;
                                            cx.notify();
                                        });
                                    },
                                )
                                .offset(px(6.))
                            })),
                    ),
            )
            .into_any_element()
    }

    /// Sizes no preset has: the project's own (an agent may have made them) and those added
    /// on this machine in any project, most recent first. Each has a switch; the × forgets a
    /// remembered size.
    fn custom_sizes_rows(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let is_preset = |w: u32, h: u32| {
            motioon_model::FORMAT_PRESETS
                .iter()
                .any(|p| p.width == w && p.height == h)
        };
        let mut sizes: Vec<(u32, u32)> = self
            .base
            .formats
            .iter()
            .map(|f| (f.width, f.height))
            .filter(|&(w, h)| !is_preset(w, h))
            .collect();
        let remembered = crate::prefs::custom_sizes();
        for &size in &remembered {
            if !sizes.contains(&size) {
                sizes.push(size);
            }
        }
        sizes.dedup();
        if sizes.is_empty() {
            return None;
        }
        let main_size = self.base.main_format().map(|f| (f.width, f.height));
        let rows = sizes.into_iter().enumerate().map(|(i, (w, h))| {
            let on = self
                .base
                .formats
                .iter()
                .any(|f| f.enabled && f.width == w && f.height == h);
            let locked = main_size == Some((w, h));
            let remove = remembered.contains(&(w, h)).then(|| {
                div()
                    .id(("format-recent-remove", i))
                    .relative()
                    .child(crate::debug_control::target(format!(
                        "format-recent-remove:{w}x{h}"
                    )))
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .hover(|s| s.bg(theme::raised()))
                    .tooltip(theme::tooltip(
                        "Forget this size (the project keeps its format)",
                    ))
                    .child(theme::icon("x", 10.).text_color(theme::muted()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .focus_item(
                        &self.focus_items,
                        format!("format-recent-remove:{w}x{h}"),
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.forget_custom_size((w, h));
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .into_any_element()
            });
            format_row(FormatRow {
                id: ("format-recent", i).into(),
                target: format!("format-recent:{w}x{h}"),
                size: (w, h),
                title: format!("{w}×{h}").into(),
                numeric: true,
                ratio: motioon_model::ratio_label(w, h).into(),
                detail: None,
                note: None,
                logos: &[],
                on,
                locked,
                remove,
            })
            .when(!locked, |d| {
                d.focus_item(&self.focus_items, format!("format-recent:{w}x{h}"), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_sized_format(w, h, |this| {
                            this.add_sized_format(w, h);
                        });
                        cx.notify();
                    }))
            })
        });
        Some(
            div()
                .mt(px(4.))
                .pt(px(6.))
                .border_t_1()
                .border_color(theme::border())
                .child(
                    div()
                        .px(px(8.))
                        .pb(px(4.))
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::muted())
                        .child("Custom sizes"),
                )
                .children(rows)
                .into_any_element(),
        )
    }

    /// The last row of the add-format menu: any size, typed (Enter in a box adds it too).
    fn custom_format_row(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .mt(px(4.))
            .pt(px(8.))
            .px(px(8.))
            .pb(px(6.))
            .border_t_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::muted())
                    .child("Add a size (pixels)"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    // Esc in a box closes the menu (gpui-kit's field passes it on).
                    .on_action(cx.listener(
                        |this, _: &gpui_kit::component::input::Escape, _, cx| {
                            this.format_bar.menu = false;
                            this.pending_focus = Some(crate::editor::PendingFocus::Editor);
                            cx.notify();
                        },
                    ))
                    .child(size_box("format-width", &self.format_bar.width))
                    .child(div().text_color(theme::faint()).child("×"))
                    .child(size_box("format-height", &self.format_bar.height))
                    .child(
                        div()
                            .id("format-custom-add")
                            .relative()
                            .child(crate::debug_control::target("format-custom-add"))
                            .h(px(28.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(theme::RADIUS))
                            .bg(theme::card())
                            .text_size(px(12.))
                            .text_color(theme::fg2())
                            .hover(|s| s.bg(theme::hover()).text_color(theme::fg()))
                            .child("Add")
                            .focus_item(&self.focus_items, "format-custom-add", cx)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_custom_format(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    /// Safe area menu: hide, platforms matching the format's ratio, and platform UI.
    pub(super) fn safe_menu_view(
        &self,
        options: &[&'static motioon_model::SafePreset],
        current: Option<&'static str>,
        show_safe: bool,
        reel_on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Logos sit in a slot as wide as the widest option's, so the names line up.
        let slot = options
            .iter()
            .map(|p| crate::reel_ui::safe_logos(p.id).len())
            .max()
            .unwrap_or(0) as f32;
        let slot = (slot * 14. + (slot - 1.).max(0.) * 3.).max(0.);
        let row = |id: SharedString,
                   label: SharedString,
                   checked: bool,
                   logos: &[&str],
                   cx: &mut Context<Self>| {
            div()
                .id(id.clone())
                .relative()
                .child(crate::debug_control::target(id.to_string()))
                .focus_item(&self.focus_items, id.clone(), cx)
                .min_h(px(28.))
                .px(px(8.))
                .py(px(4.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(theme::RADIUS))
                .text_size(px(12.5))
                .text_color(theme::fg2())
                .map(|d| theme::menu_row_fill(d, checked))
                .active(|s| s.bg(theme::pressed()))
                .child(div().w(px(12.)).flex_none().when(checked, |d| {
                    d.child(theme::icon("check", 12.).text_color(theme::accent()))
                }))
                .when(!logos.is_empty(), |d| {
                    d.child(
                        div()
                            .w(px(slot))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(3.))
                            .children(logos.iter().map(|l| theme::logo(l, 14.))),
                    )
                })
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(crate::debug_control::target(format!("{id}-label")))
                        .child(label),
                )
        };
        let mut rows: Vec<AnyElement> = vec![
            row("safe-hide".into(), "Hide".into(), !show_safe, &[], cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_safe = false;
                    this.canvas_chrome.safe_menu = false;
                    crate::prefs::set(crate::prefs::SHOW_SAFE, &false);
                    cx.notify();
                }))
                .into_any_element(),
        ];
        for p in options.iter().copied() {
            rows.push(
                row(
                    SharedString::from(format!("safe-{}", p.id)),
                    p.name.into(),
                    show_safe && current == Some(p.id),
                    crate::reel_ui::safe_logos(p.id),
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.canvas_chrome.safe_menu = false;
                    this.set_safe_preset(p);
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        // A safe area in the format that matches no platform option (entered manually).
        if current.is_none() && self.format().has_safe_area() {
            rows.push(
                row("safe-custom".into(), "Custom".into(), show_safe, &[], cx)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_safe = true;
                        this.canvas_chrome.safe_menu = false;
                        crate::prefs::set(crate::prefs::SHOW_SAFE, &true);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        // Platform UI: only while showing a platform whose UI can be drawn.
        let ui_ok = show_safe && self.reel_kind().is_some();
        rows.push(
            div()
                .my(px(4.))
                .h(px(1.))
                .bg(theme::border())
                .into_any_element(),
        );
        rows.push(
            div()
                .id("safe-ui")
                .h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(theme::RADIUS))
                .text_size(px(12.5))
                .when(ui_ok, |d| {
                    d.focus_item(&self.focus_items, "safe-ui", cx)
                        .text_color(theme::fg2())
                        .hover(|s| s.bg(theme::hover()))
                        .active(|s| s.bg(theme::pressed()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reel_ui = !this.reel_ui;
                            crate::prefs::set(crate::prefs::REEL_UI, &this.reel_ui);
                            cx.notify();
                        }))
                })
                .when(!ui_ok, |d| d.text_color(theme::faint()))
                .child(div().w(px(12.)).flex_none().when(reel_on, |d| {
                    d.child(theme::icon("check", 12.).text_color(theme::accent()))
                }))
                .child(div().flex_1().child("Platform UI"))
                .into_any_element(),
        );
        // Placed, dismissed and given the focus by the popover it opens in (`toggle-safe`).
        div()
            .id("safe-menu")
            .menu_trap("safe-menu", &self.focus_items.container("safe-menu", cx))
            .relative()
            .child(crate::debug_control::target("safe-menu"))
            // As wide as its longest platform name (cut past 380), as the Preview's.
            .min_w(px(220.))
            .max_w(px(380.))
            .p(px(4.))
            .rounded(px(theme::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(2.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::faint())
                    .child("Safe area"),
            )
            .child(theme::menu_rows(rows))
            .popup_in("safe-menu-in", true)
            .into_any_element()
    }

    /// Color, bold and italic for the text selected on the canvas, floating above it. A
    /// button changes the styled part that covers the selection, or starts one.
    fn text_style_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pick = self
            .text_pick
            .as_ref()
            .filter(|p| !p.dragging && p.anchor != p.head)?;
        let at = self.comp_to_screen(self.text_pick_anchor?)?;
        let area = self.canvas_area.get()?;
        let look = self.picked_span().map(|(_, s)| s);
        let local = self.layer_local(&pick.layer).unwrap_or_default();
        let (colored, bold, italic) = (
            look.as_ref()
                .and_then(|s| s.color.as_ref())
                .and_then(|c| self.span_color(c, local)),
            look.as_ref()
                .is_some_and(|s| s.weight.is_some_and(|w| w >= 600.0)),
            look.as_ref().is_some_and(|s| s.italic == Some(true)),
        );
        let (underline, caps) = (
            look.as_ref()
                .is_some_and(|s| s.decoration == Some(motioon_model::TextDecoration::Underline)),
            look.as_ref()
                .is_some_and(|s| s.case == Some(motioon_model::TextCase::Upper)),
        );
        const W: f32 = 184.0;
        let button = |id: &'static str,
                      label: &'static str,
                      on: bool,
                      tip: &'static str,
                      change: fn(&mut motioon_model::TextSpan),
                      cx: &mut Context<Self>| {
            preset_chip(id, label, on)
                .w(px(32.))
                .px(px(0.))
                .justify_center()
                .relative()
                .child(crate::debug_control::target(id))
                .tooltip(theme::tooltip(tip))
                // A press here is not a press on the canvas, and the typing goes on.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.style_picked(change);
                    cx.notify();
                }))
        };
        // The color the selected text has now (its own, or the layer's).
        let swatch = colored
            .or_else(|| {
                self.color_of(&crate::color_picker::ColorRef::TextSelection(
                    pick.layer.clone(),
                ))
            })
            .unwrap_or(motioon_model::Color::WHITE);
        Some(
            gpui::deferred(
                div()
                    .id("text-style-bar")
                    .absolute()
                    .left(at.x - area.origin.x - px(W / 2.))
                    .top((at.y - area.origin.y - px(46.)).max(px(4.)))
                    .w(px(W))
                    .p(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(theme::RADIUS + 2.))
                    .bg(theme::surface())
                    .border_1()
                    .border_color(theme::border())
                    .shadow_md()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("text-style-color")
                            .flex_none()
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(theme::RADIUS))
                            .bg(if colored.is_some() {
                                theme::accent_bg()
                            } else {
                                theme::card()
                            })
                            .hover(|s| s.bg(theme::hover()))
                            .tooltip(theme::tooltip(if colored.is_some() {
                                "Color (⌥ click removes it)"
                            } else {
                                "Give this text its own color"
                            }))
                            .relative()
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded(px(4.))
                                    .bg(theme::doc_color(&swatch)),
                            )
                            .child(crate::debug_control::target("pick-color"))
                            // Where the color picker opens: from this button's left edge, under
                            // the selected text (so the text stays visible while picking).
                            .child({
                                let map = self.popups.triggers.clone();
                                let below = self
                                    .text_pick_below
                                    .and_then(|p| self.comp_to_screen(p))
                                    .map(|p| p.y);
                                let open = self
                                    .picker
                                    .open
                                    .as_ref()
                                    .filter(|p| p.pinned())
                                    .map(|p| p.trigger.clone());
                                gpui::canvas(
                                    move |b, _, _| {
                                        let bottom = below.unwrap_or(b.origin.y + b.size.height);
                                        let anchor = Bounds::new(
                                            b.origin,
                                            gpui::size(
                                                px(232.),
                                                (bottom - b.origin.y).max(b.size.height),
                                            ),
                                        );
                                        map.borrow_mut().insert("text-style-color".into(), anchor);
                                        if let Some(trigger) = &open {
                                            trigger.set(Some(anchor));
                                        }
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full()
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                                if ev.modifiers().alt {
                                    this.picker.open = None;
                                    this.style_picked(|s| s.color = None);
                                } else {
                                    this.open_picked_color();
                                }
                                cx.notify();
                            })),
                    )
                    .child(button(
                        "pick-bold",
                        "B",
                        bold,
                        "Bold",
                        |s| {
                            s.weight = match s.weight {
                                Some(w) if w >= 600.0 => None,
                                _ => Some(800.0),
                            }
                        },
                        cx,
                    ))
                    .child(button(
                        "pick-italic",
                        "I",
                        italic,
                        "Italic",
                        |s| {
                            s.italic = match s.italic {
                                Some(true) => None,
                                _ => Some(true),
                            }
                        },
                        cx,
                    ))
                    .child(button(
                        "pick-underline",
                        "U",
                        underline,
                        "Underline",
                        |s| {
                            s.decoration = match s.decoration {
                                Some(motioon_model::TextDecoration::Underline) => None,
                                _ => Some(motioon_model::TextDecoration::Underline),
                            }
                        },
                        cx,
                    ))
                    .child(button(
                        "pick-caps",
                        "AA",
                        caps,
                        "Capitals",
                        |s| {
                            s.case = match s.case {
                                Some(motioon_model::TextCase::Upper) => None,
                                _ => Some(motioon_model::TextCase::Upper),
                            }
                        },
                        cx,
                    )),
            )
            .into_any_element(),
        )
    }

    /// The canvas zoom menu, opened from its chip.
    fn canvas_menu_view(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.canvas_view.zoom_menu?;
        // The zoom commands of the table: their titles, icons and keys, run as their keys run
        // them.
        let choices = [
            ("fit", &commands::CanvasZoomFit as &dyn gpui::Action, true),
            ("actual", &commands::CanvasZoomActual, true),
            (
                "selection",
                &commands::CanvasZoomSelection,
                self.selection_bounds().is_some(),
            ),
        ];
        let rows: Vec<_> = choices
            .into_iter()
            .map(|(id, action, enabled)| {
                let key = format!("canvas-zoom-{id}");
                let command = commands::command_of(action).expect("a command of the table");
                let run = commands::editor_run(action);
                let row =
                    crate::context_menu::Row::command(key.clone(), command, cx).enabled(enabled);
                div()
                    .id(SharedString::from(key.clone()))
                    .px(px(6.))
                    .rounded(px(theme::RADIUS))
                    .flex()
                    .child(row.content())
                    .when(enabled, |d| {
                        d.hover(|s| s.bg(theme::hover()))
                            .focus_item(&self.focus_items, key, cx)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                run(this, window, cx);
                                this.close_canvas_menu();
                                cx.notify();
                            }))
                    })
                    .into_any_element()
            })
            .collect();
        let viewport = window.viewport_size();
        let at = point(
            at.x.clamp(px(8.), viewport.width - px(8.)),
            at.y.clamp(px(8.), viewport.height - px(8.)),
        );
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .id("canvas-menu")
                            .menu_trap(
                                "canvas-menu",
                                &self.focus_items.container("canvas-menu", cx),
                            )
                            .occlude()
                            .w(px(232.))
                            .p(px(4.))
                            .flex()
                            .flex_col()
                            .rounded(px(theme::RADIUS_LG))
                            .bg(theme::raised())
                            .border_1()
                            .border_color(theme::border())
                            .shadow_lg()
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                if this.close_canvas_menu() {
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .child(theme::menu_rows(rows)),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// The canvas's right-click menu, gpui-kit's context menu: the layers under the press, front
    /// first, to select one that is behind another. The row under the pointer is outlined on
    /// the canvas while the menu is open.
    fn canvas_pick_menu(
        &self,
        menu: PopupMenu,
        viewport: gpui::Size<gpui::Pixels>,
        editor: &gpui::WeakEntity<Editor>,
    ) -> PopupMenu {
        use crate::context_menu::{Row, heading};
        let Some(at) = self.canvas_chrome.pick_at else {
            return menu;
        };
        let composition = self.comp_id();
        let mut menu = menu
            .min_w(px(232.))
            .max_w(px(232.))
            .scrollable(true)
            .max_h((viewport.height - px(52.)).min(px(320.)))
            .item(heading("Select layer"));
        for layer in self.canvas_layers_at(at) {
            let id = layer.id.clone();
            let hover = id.clone();
            let label = if layer.name.is_empty() {
                id.to_string()
            } else {
                layer.name.clone()
            };
            let comp = composition.clone();
            let hovered = editor.clone();
            menu = menu.item(
                Row::new(
                    format!("canvas-pick:{id}"),
                    crate::presentation::layer_icon(layer),
                    label,
                )
                .item_with(
                    editor,
                    move |d| {
                        let hovered = hovered.clone();
                        let hover = hover.clone();
                        d.on_hover(move |over: &bool, _, cx| {
                            let _ = hovered.update(cx, |this, cx| {
                                if *over {
                                    this.canvas_chrome.menu_hover = Some(hover.clone());
                                } else if this.canvas_chrome.menu_hover.as_ref() == Some(&hover) {
                                    this.canvas_chrome.menu_hover = None;
                                }
                                cx.notify();
                            });
                        })
                    },
                    move |this, window, cx| {
                        this.canvas_chrome.menu_hover = None;
                        if this.comp_id() == comp
                            && this.canvas_layers_at(at).any(|layer| layer.id == id)
                        {
                            this.select_click(id.clone(), gpui::Modifiers::default());
                            this.right_tab = RightTab::Inspector;
                            this.reveal_in_timeline = Some(id.clone());
                            window.focus(&this.focus, cx);
                        }
                    },
                ),
            );
        }
        menu
    }

    /// Leave room for the composition breadcrumb and the focus badge.
    fn picture_overlays(&self) -> bool {
        !self.comp_path.is_empty() || self.focus_layer.is_some()
    }

    /// Where the picture is drawn this frame: from the canvas area (which a format switch
    /// or a zoom does not change) and the current format and view, rather than the
    /// rectangle the last frame drew, which is a frame behind them.
    pub(crate) fn picture_rect_now(&self) -> Option<Bounds<gpui::Pixels>> {
        let area = self.canvas_area.get()?;
        let f = self.format();
        let aspect = f.width as f32 / f.height.max(1) as f32;
        let (zoom, pan) = (self.canvas_view.zoom as f32, self.canvas_view.pan);
        Some(picture_rect(
            area,
            aspect,
            self.picture_overlays(),
            zoom,
            pan,
        ))
    }

    pub(super) fn canvas_area(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let image = self.image.clone();
        let fit_cell = self.canvas_fit.clone();
        let area_cell = self.canvas_area.clone();
        let (zoom, pan) = (self.canvas_view.zoom as f32, self.canvas_view.pan);
        let fitted = self.canvas_fitted();
        let clean = self.clean_preview;
        let zoom_label = self.canvas_zoom_label();
        let aspect = {
            let f = self.format();
            f.width as f32 / f.height as f32
        };
        let error = self
            .load_error
            .clone()
            .or_else(|| self.save_error.as_ref().map(|e| format!("Not saved: {e}")))
            .or_else(|| self.render_error.clone());
        // Safe area: platforms matching the format's ratio are chosen from the menu; if none match
        // (and the format has no safe area) the button is disabled.
        let options: Vec<&'static motioon_model::SafePreset> = {
            let f = self.format();
            motioon_model::SafePreset::for_size(f.width, f.height).collect()
        };
        let safe_enabled = !options.is_empty() || self.format().has_safe_area();
        let current = motioon_model::SafePreset::of(self.format()).map(|p| p.id);
        let show_safe = self.show_safe && self.format().has_safe_area();
        let reel_on = self.reel_on();
        let overlays = self.picture_overlays();

        // Driven by a control file: where each layer is, so a script can name it (marked
        // when the canvas is drawn, below, with its window).
        let mut layer_targets: Vec<(String, Bounds<gpui::Pixels>)> = Vec::new();
        if crate::debug_control::enabled() {
            for g in self.geometry.iter().filter(|g| g.active && g.has_content) {
                let corners: Vec<_> = g
                    .corners()
                    .iter()
                    .filter_map(|c| self.comp_to_screen(*c))
                    .collect();
                if corners.len() == 4 {
                    let min = |f: fn(&gpui::Point<gpui::Pixels>) -> gpui::Pixels| {
                        corners.iter().map(f).fold(px(f32::MAX), |a, b| a.min(b))
                    };
                    let max = |f: fn(&gpui::Point<gpui::Pixels>) -> gpui::Pixels| {
                        corners.iter().map(f).fold(px(f32::MIN), |a, b| a.max(b))
                    };
                    let (x0, y0) = (min(|p| p.x), min(|p| p.y));
                    layer_targets.push((
                        format!("layer:{}", g.id),
                        Bounds::new(
                            point(x0, y0),
                            gpui::size(max(|p| p.x) - x0, max(|p| p.y) - y0),
                        ),
                    ));
                }
            }
        }

        // Selecting text on the canvas: a text cursor over that text.
        let text_cursor = self.pointer.is_some_and(|p| self.over_picked_text(p));
        // Rotating: the system has no cursor for it, so it is hidden and one is drawn at
        // the pointer, turned so that it curves around the layer.
        let area_origin = self.canvas_area.get().map(|a| a.origin);
        let rotate_cursor = self
            .rotate_cursor()
            .zip(area_origin)
            .map(|((pos, turn), origin)| {
                let arrow = |name: &'static str, color: gpui::Rgba| {
                    theme::icon(name, 24.)
                        .absolute()
                        .text_color(color)
                        .with_transformation(gpui::Transformation::rotate(gpui::radians(turn)))
                };
                gpui::deferred(
                    div()
                        .absolute()
                        .left(pos.x - origin.x - px(12.))
                        .top(pos.y - origin.y - px(12.))
                        .size(px(24.))
                        .child(arrow("rotate-cursor-halo", theme::cursor_halo()))
                        .child(arrow("rotate-cursor", theme::cursor_ink())),
                )
                .with_priority(3)
            });
        crate::pointer::hide_cursor(rotate_cursor.is_some());

        div()
            .id("canvas")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .relative()
            .when(!layer_targets.is_empty(), |d| {
                d.child(
                    canvas(
                        move |_, window, _| {
                            for (name, b) in &layer_targets {
                                crate::debug_control::mark(window, name.clone(), *b);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_0(),
                )
            })
            // The picture first: zoomed in it fills the area, and everything else here (the
            // safe area button, the path bar, the zoom chip) is drawn above it.
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let rect = picture_rect(bounds, aspect, overlays, zoom, pan);
                        // Drawn from the previous frame's rectangle (the platform UI, the
                        // guides): another frame when it changed, so they catch up at once.
                        if fit_cell.get() != Some(rect) {
                            window.request_animation_frame();
                        }
                        fit_cell.set(Some(rect));
                        area_cell.set(Some(bounds));
                        if let Some(image) = image {
                            // Zoomed in, the picture is larger than the area: only the
                            // part inside it is drawn.
                            window.with_content_mask(
                                Some(gpui::ContentMask { bounds }),
                                |window| {
                                    let _ = window.paint_image(
                                        rect,
                                        rect,
                                        Corners::all(px(4.)),
                                        image,
                                        0,
                                        false,
                                    );
                                },
                            );
                        }
                    },
                )
                .size_full(),
            )
            .when(text_cursor, |d| d.cursor_text())
            .when_some(rotate_cursor, |d, cursor| d.child(cursor))
            .when_some(
                self.handle_cursor().filter(|_| !text_cursor),
                |d, cursor| d.cursor(cursor),
            )
            .when_some(
                (!clean).then(|| self.text_style_bar(cx)).flatten(),
                |d, bar| d.child(bar),
            )
            // The picker opened from the style bar has no color row of its own to live in.
            .when(
                self.picker.open.as_ref().is_some_and(|p| {
                    matches!(p.target(), crate::color_picker::ColorRef::TextSelection(_))
                }),
                |d| d.children(self.color_picker_popup(cx)),
            )
            // Safe area toggle at the top right (icon only; yellow when on).
            .child({
                let button = div()
                    .id("toggle-safe")
                    .child(crate::debug_control::target("toggle-safe"))
                    .size(px(SAFE_BTN))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme::RADIUS))
                    .border_1()
                    .border_color(theme::border())
                    .bg(if show_safe || self.canvas_chrome.safe_menu {
                        theme::raised()
                    } else {
                        theme::surface()
                    })
                    .when(safe_enabled, |d| d.hover(|s| s.bg(theme::hover())))
                    .when(!safe_enabled, |d| d.opacity(0.45))
                    .child(
                        theme::icon(
                            if reel_on {
                                "rectangle-vertical"
                            } else {
                                "scan"
                            },
                            16.,
                        )
                        .text_color(if reel_on {
                            theme::accent()
                        } else if show_safe {
                            theme::safe_area()
                        } else {
                            theme::muted()
                        }),
                    )
                    // Not over its own open menu.
                    .when(!self.canvas_chrome.safe_menu, |d| {
                        d.tooltip(theme::tooltip(if safe_enabled {
                            "Safe area"
                        } else {
                            "No safe area for this resolution"
                        }))
                    });
                let open = self.canvas_chrome.safe_menu && safe_enabled;
                let menu =
                    open.then(|| self.safe_menu_view(&options, current, show_safe, reel_on, cx));
                let editor = cx.entity().downgrade();
                // The press opens and closes it (and is not a click on the canvas: the
                // popover keeps it); a press outside or Escape closes it.
                crate::popover::popover(
                    "safe-popover",
                    open,
                    menu,
                    button.into_any_element(),
                    move |open, cx| {
                        let _ = editor.update(cx, |editor, cx| {
                            editor.canvas_chrome.safe_menu = open && safe_enabled;
                            cx.notify();
                        });
                    },
                )
                .anchor(gpui::Anchor::TopRight)
                .offset(px(6.))
                .absolute()
                .top(px(SAFE_BTN_INSET))
                .right(px(SAFE_BTN_INSET))
            })
            // Asset dragged from the Media tab: new layer at the playhead.
            .drag_over::<crate::media_ui::AssetDrag>(|s, _, _, _| s.bg(theme::accent_bg()))
            .on_drop(
                cx.listener(|this, drag: &crate::media_ui::AssetDrag, _, cx| {
                    this.add_asset_layer(&drag.id);
                    cx.notify();
                }),
            )
            // ⌘ + scroll zooms at the pointer (as on the timeline); scrolling moves the picture.
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                let d = ev.delta.pixel_delta(px(16.));
                if ev.modifiers.platform || ev.modifiers.control {
                    this.zoom_canvas((-f32::from(d.y) as f64 * 0.01).exp(), ev.position);
                } else {
                    this.pan_canvas(f32::from(d.x), f32::from(d.y));
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    let before = this.selection.clone();
                    this.canvas_mouse_down(ev.position, ev.click_count);
                    this.show_inspector_for_pick(before, ev.modifiers);
                    cx.notify();
                }),
            )
            // A right press over layers opens the pick menu (gpui-kit's, after this); over none,
            // or in the clean preview, it is stopped here so no empty menu takes the focus.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.close_canvas_menu();
                    if !this.clean_preview && this.canvas_layers_at(ev.position).next().is_some() {
                        this.canvas_chrome.pick_at = Some(ev.position);
                        window.focus(&this.focus, cx);
                    } else {
                        cx.stop_propagation();
                    }
                    cx.notify();
                }),
            )
            // The zoom menu is anchored to the chip.
            .child(
                div()
                    .id("canvas-zoom")
                    .absolute()
                    .bottom(Editor::ZOOM_CHIP_INSET)
                    .right(Editor::ZOOM_CHIP_INSET)
                    .h(px(22.))
                    .px(px(7.))
                    .flex()
                    .items_center()
                    .rounded(px(theme::RADIUS))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .text_size(px(theme::TEXT_XS))
                    .text_color(if fitted { theme::muted() } else { theme::fg() })
                    .hover(|s| s.bg(theme::hover()))
                    .child(zoom_label)
                    .child(crate::debug_control::target("canvas-zoom"))
                    .tooltip(theme::tooltip("Canvas zoom"))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                        this.close_canvas_menu();
                        this.canvas_view.zoom_menu = Some(ev.position());
                        cx.notify();
                    })),
            )
            // Added after the canvas so it is drawn above the picture.
            .children(self.canvas_selection_overlay())
            .children((!clean).then(|| self.canvas_guides_overlay()).flatten())
            .children(self.canvas_drop_overlay())
            .children((!clean).then(|| self.reel_overlay()).flatten())
            .children(self.canvas_menu_view(window, cx))
            .children(self.comp_breadcrumb(cx).map(|crumb| {
                div()
                    .absolute()
                    .top(px(SAFE_BTN_INSET))
                    .left(px(SAFE_BTN_INSET))
                    .child(crumb)
            }))
            .children(self.focus_badge(cx).map(|badge| {
                div()
                    .absolute()
                    .bottom(px(SAFE_BTN_INSET))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(badge)
            }))
            .when_some(error, |d, err| {
                d.child(
                    div()
                        .absolute()
                        .top_3()
                        .left_3()
                        .right_3()
                        .p_3()
                        .rounded_md()
                        .bg(theme::danger_bg())
                        .border_1()
                        .border_color(theme::danger())
                        .text_size(px(12.))
                        .text_color(theme::danger_text())
                        .child(err),
                )
            })
            .context_menu({
                let editor = cx.entity().downgrade();
                move |menu, window, cx| {
                    // Nothing tells a row's hover that the menu closed: its own dismissal
                    // (Escape, a press outside, a choice) clears the outline.
                    let on_close = editor.clone();
                    cx.defer_in(window, move |_, _, cx| {
                        cx.subscribe_self(move |_, _: &gpui::DismissEvent, cx| {
                            let _ = on_close.update(cx, |this, cx| {
                                this.canvas_chrome.menu_hover = None;
                                cx.notify();
                            });
                        })
                        .detach();
                    });
                    match editor.upgrade() {
                        Some(this) => {
                            this.read(cx)
                                .canvas_pick_menu(menu, window.viewport_size(), &editor)
                        }
                        None => menu,
                    }
                }
            })
            .into_any_element()
    }
}

/// Logos of the platforms a format preset suits (`FormatPreset::fits`), in the same order.
pub(crate) fn format_logos(preset: &str) -> &'static [&'static str] {
    match preset {
        "9x16" => &["instagram", "tiktok", "youtube", "facebook", "whatsapp"],
        "4x5" => &["instagram", "facebook", "linkedin"],
        "1x1" => &["instagram", "facebook", "linkedin", "x"],
        "16x9" => &["youtube", "x", "linkedin"],
        _ => &[],
    }
}

/// Where the picture is drawn in the canvas area (`bounds`): fitted with a margin, clear of
/// the path bar / focus label (`overlays`) and the safe area button, then zoomed about its
/// center and moved by `pan`.
pub(crate) fn picture_rect(
    bounds: Bounds<gpui::Pixels>,
    aspect: f32,
    overlays: bool,
    zoom: f32,
    pan: (f32, f32),
) -> Bounds<gpui::Pixels> {
    // Centered canvas; `ph`/`pv` are the horizontal and vertical margins.
    let fit_with = |ph: gpui::Pixels, pv: gpui::Pixels| {
        let avail = size(bounds.size.width - ph * 2., bounds.size.height - pv * 2.);
        let fit = if avail.width / avail.height > aspect {
            size(avail.height * aspect, avail.height)
        } else {
            size(avail.width, avail.width / aspect)
        };
        let origin = point(
            bounds.origin.x + (bounds.size.width - fit.width) / 2.,
            bounds.origin.y + (bounds.size.height - fit.height) / 2.,
        );
        Bounds::new(origin, fit)
    };
    let pad = px(20.);
    let mut rect = fit_with(pad, pad);
    // Path bar / focus label: space at top and bottom equal to their height.
    let bar_clear = px(SAFE_BTN_INSET * 2. + SAFE_BTN);
    if overlays
        && (rect.top() < bounds.top() + bar_clear || rect.bottom() > bounds.bottom() - bar_clear)
    {
        rect = fit_with(pad, bar_clear);
    }
    // Must not go under the safe area button at the top right: on overlap, the larger of
    // the two options leaving room the size of the button, either at the sides or at
    // top and bottom.
    {
        let clear = px(SAFE_BTN_INSET * 2. + SAFE_BTN);
        let under_button =
            rect.right() > bounds.right() - clear && rect.top() < bounds.top() + clear;
        if under_button {
            let a = fit_with(clear, pad);
            let b = fit_with(pad, clear);
            rect = if a.size.width >= b.size.width { a } else { b };
        }
    }
    let center = rect.center() + point(px(pan.0), px(pan.1));
    Bounds::centered_at(
        center,
        size(rect.size.width * zoom, rect.size.height * zoom),
    )
}

/// One size in the add-format menu (a preset or a remembered custom size).
pub(crate) struct FormatRow {
    pub(crate) id: gpui::ElementId,
    pub(crate) target: String,
    pub(crate) size: (u32, u32),
    pub(crate) title: SharedString,
    /// The title is a size (`1200×628`): in the number font.
    pub(crate) numeric: bool,
    pub(crate) ratio: SharedString,
    /// After the ratio, faint (the pixel size of a preset).
    pub(crate) detail: Option<String>,
    /// What the size is for, under the title.
    pub(crate) note: Option<&'static str>,
    pub(crate) logos: &'static [&'static str],
    /// The project has a format of this size (the switch is on).
    pub(crate) on: bool,
    /// The main format's size: always on.
    pub(crate) locked: bool,
    /// Shown on hover before the switch (forgetting a remembered size).
    pub(crate) remove: Option<AnyElement>,
}

/// A row of the add-format menu. Every row has the same columns, so the frame, the title and
/// the "Added" mark line up whatever the row holds.
pub(crate) fn format_row(row: FormatRow) -> gpui::Stateful<gpui::Div> {
    let (w, h) = row.size;
    let long = w.max(h).max(1) as f32;
    let group = SharedString::from(format!("{}-row", row.target));
    // A frame drawn at the size's real aspect ratio (the longer side is 14 px): filled in
    // the accent when the project has the size.
    let frame = div()
        .w(px(14. * w as f32 / long))
        .h(px(14. * h as f32 / long))
        .rounded(px(2.5))
        .border(px(1.5))
        .when(row.on, |d| {
            d.border_color(theme::accent()).bg(theme::accent_bg())
        })
        .when(!row.on, |d| d.border_color(theme::muted()));
    let ratio = theme::num(div())
        .flex_none()
        .px(px(5.))
        .h(px(16.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .bg(theme::card())
        .text_size(px(10.5))
        .text_color(theme::fg2())
        .child(row.ratio);
    // The right end of the title line: the × that forgets a remembered size (on hover), then
    // the switch. The same width on every row, so the switches line up.
    let end = div()
        .h(px(20.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(div().w(px(18.)).when_some(row.remove, |d, remove| {
            d.child(
                div()
                    .invisible()
                    .group_hover(group.clone(), |s| s.visible())
                    .child(remove),
            )
        }))
        .child(theme::switch(
            (row.id.clone(), "switch"),
            row.on,
            row.locked,
        ));
    let title = div()
        .h(px(20.))
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(12.5))
                .text_color(theme::fg())
                .when(row.numeric, |d| d.map(theme::num))
                .child(row.title),
        )
        .child(ratio)
        .when_some(row.detail, |d, detail| {
            d.child(
                theme::num(div())
                    .text_size(px(11.))
                    .text_color(theme::faint())
                    .child(detail),
            )
        })
        .child(div().flex_1())
        .child(end);
    div()
        .id(row.id)
        .relative()
        .child(crate::debug_control::target(row.target))
        .group(group)
        .py(px(6.))
        .px(px(8.))
        .flex()
        .items_start()
        .gap(px(10.))
        .rounded(px(theme::RADIUS))
        // The whole row is the switch; the main format's size stays on.
        .when(!row.locked, |d| {
            d.hover(|s| s.bg(theme::hover()))
                .active(|s| s.bg(theme::pressed()))
        })
        .when(row.locked, |d| {
            d.tooltip(theme::tooltip("The main format: always on"))
        })
        .child(
            div()
                .h(px(20.))
                .w(px(14.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(frame),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(title)
                .when_some(row.note, |d, note| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(theme::muted())
                            .child(note),
                    )
                })
                .when(!row.logos.is_empty(), |d| {
                    d.child(
                        div()
                            .pt(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .children(row.logos.iter().map(|l| theme::logo(l, 14.))),
                    )
                }),
        )
}

/// What a preset size is for, in the add-format menu (the logos below name the platforms).
pub(crate) fn format_note(preset: &str) -> Option<&'static str> {
    Some(match preset {
        "9x16" => "Reels, TikTok, Shorts and stories",
        "4x5" => "Feed posts that take more of the screen",
        "1x1" => "Feed posts on every platform",
        "16x9" => "YouTube and full-screen video",
        "4x3" => "Presentations and older screens",
        _ => return None,
    })
}

impl Editor {
    /// A level meter of the sound, a bar per channel (dB from -48 to 0; amber above -6, red
    /// above -1 where the limiter works). Its room is kept while stopped (empty bars), so
    /// pressing play moves nothing around it.
    fn level_meter(&self) -> Option<AnyElement> {
        let player = self.player.as_ref()?;
        let levels = player.levels().unwrap_or([0.0; 2]);
        let bar = |peak: f32| {
            let db = 20.0 * peak.max(1e-6).log10();
            let share = ((db + 48.0) / 48.0).clamp(0.0, 1.0);
            let color: gpui::Hsla = if db > -1.0 {
                theme::danger().into()
            } else if db > -6.0 {
                theme::warn().into()
            } else {
                theme::success().into()
            };
            div()
                .w(px(64.))
                .h(px(3.))
                .rounded_full()
                .bg(theme::card())
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(share))
                        .rounded_full()
                        .bg(color),
                )
        };
        Some(
            div()
                .id("level-meter")
                .ml(px(10.))
                .py(px(4.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .relative()
                // Two thin bars with no word: what they are is in the tooltip.
                .tooltip(theme::tooltip(
                    "Sound level, left and right (yellow from −6 dB, red from −1 dB)",
                ))
                .child(crate::debug_control::target("level-meter"))
                .child(bar(levels[0]))
                .child(bar(levels[1]))
                .into_any_element(),
        )
    }
}

/// A box of the add-a-size row (the editor's format menu, the Preview's): gpui-kit's field in
/// the menu's own frame (`kit_field`). Tab goes on to the menu's next stop. The field's
/// accessibility label is its placeholder (Width, Height).
pub fn size_box(
    name: &'static str,
    input: &gpui::Entity<gpui_kit::component::input::InputState>,
) -> gpui::Div {
    div()
        .relative()
        .child(crate::debug_control::target(name))
        .flex_1()
        .min_w_0()
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(theme::RADIUS))
        .bg(theme::card())
        .border_1()
        .border_color(theme::border())
        .map(theme::num)
        .child(crate::kit_field::input(input, 12.))
}
