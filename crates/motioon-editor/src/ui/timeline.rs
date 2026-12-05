//! The timeline: ruler, playhead, layer rows with their keyframe tracks, effect rows, media strips and waveforms.

use super::*;
use gpui_kit::component::menu::ContextMenuExt as _;

/// How far in from the bar's side a fade dot is when there is no fade: on the top edge
/// where the rounded corner ends. The trim handles are below it, in the middle of the side.
pub(super) const FADE_INSET: f32 = 6.0;

/// Where the two fade dots of a bar are, from its left edge in pixels: where the fade in
/// ends and where the fade out begins. They never sit on top of each other: when the two
/// fades meet (or one fills the bar) the dots stay side by side, so both can still be seen
/// and grabbed, each a little short of where its fade really ends.
pub(super) fn fade_dots(bar_px: f32, len: f64, fade_in: f64, fade_out: f64) -> (f32, f32) {
    let inset = FADE_INSET.min(bar_px / 2.0 - 7.0).max(0.0);
    let x_in = ((fade_in / len) as f32 * bar_px).max(inset);
    let x_out = ((1.0 - (fade_out / len) as f32) * bar_px).min(bar_px - inset);
    // A dot is 9 px across; with a little air between them.
    let gap = 12.0f32.min(bar_px - 2.0 * inset).max(0.0);
    if x_out - x_in >= gap {
        return (x_in, x_out);
    }
    // Too close: apart around the point where they meet, without leaving the bar.
    let middle = ((x_in + x_out) / 2.0).clamp(
        inset + gap / 2.0,
        (bar_px - inset - gap / 2.0).max(inset + gap / 2.0),
    );
    (middle - gap / 2.0, middle + gap / 2.0)
}

/// Draws a sound's fades over its bar: for each (silent corner, dot, easing, is it the
/// fade out), the first two in pixels from the bar's left edge, the part the fade takes
/// away darkened above an arc that follows the easing. Everything is kept inside the bar's
/// border and its rounded corners: the bar clips its content to a rectangle only, so a
/// square corner or the end of a line would stick out of the round ones.
fn paint_fades(
    b: gpui::Bounds<gpui::Pixels>,
    arcs: &[(f32, f32, motioon_model::Easing, bool)],
    window: &mut gpui::Window,
) {
    use gpui::{PathBuilder, point};
    // Inside the 1 px border; the corners one less than the bar's 6.
    const R: f32 = 5.0;
    let (left, top) = (f32::from(b.origin.x) + 1.0, f32::from(b.origin.y) + 1.0);
    let (right, bottom) = (
        f32::from(b.origin.x + b.size.width) - 1.0,
        f32::from(b.origin.y + b.size.height) - 1.0,
    );
    // A point moved into the rounded rectangle if it is outside it.
    let fit = |x: f32, y: f32| {
        let (x, y) = (x.clamp(left, right), y.clamp(top, bottom));
        let cx = if x < left + R {
            Some(left + R)
        } else if x > right - R {
            Some(right - R)
        } else {
            None
        };
        let cy = if y < top + R {
            Some(top + R)
        } else if y > bottom - R {
            Some(bottom - R)
        } else {
            None
        };
        if let (Some(cx), Some(cy)) = (cx, cy) {
            let (dx, dy) = (x - cx, y - cy);
            let d = (dx * dx + dy * dy).sqrt();
            if d > R {
                return point(px(cx + dx / d * R), px(cy + dy / d * R));
            }
        }
        point(px(x), px(y))
    };
    const STEPS: usize = 24;
    for (silent, full, ease, out) in arcs {
        let (silent, full) = (f32::from(b.origin.x) + silent, f32::from(b.origin.x) + full);
        // Which way the fade runs: +1 from the left corner, -1 from the right one.
        let dir = if full >= silent { 1.0 } else { -1.0 };
        let at = |i: usize| {
            // `u` runs from the silent corner to the dot. In time the fade in runs the
            // same way; the fade out runs from the dot to the corner, from full to silence.
            let u = i as f32 / STEPS as f32;
            let level = if *out {
                1.0 - ease.apply(1.0 - u as f64)
            } else {
                ease.apply(u as f64)
            };
            let level = level.clamp(0.0, 1.0) as f32;
            fit(
                silent + (full - silent) * u,
                bottom - (bottom - top) * level,
            )
        };
        // What the fade takes away: above the arc, out to the bar's side, round its
        // top corner.
        let mut area = PathBuilder::fill();
        area.move_to(fit(silent, top + R));
        for k in 1..=4 {
            let turn = k as f32 / 4.0 * std::f32::consts::FRAC_PI_2;
            area.line_to(fit(
                silent + dir * (R - R * turn.cos()),
                top + R - R * turn.sin(),
            ));
        }
        area.line_to(fit(full, top));
        for i in (0..=STEPS).rev() {
            area.line_to(at(i));
        }
        area.close();
        if let Ok(path) = area.build() {
            window.paint_path(path, theme::fade_shade());
        }
        let mut arc = PathBuilder::stroke(px(1.5));
        arc.move_to(at(0));
        for i in 1..=STEPS {
            arc.line_to(at(i));
        }
        if let Ok(path) = arc.build() {
            window.paint_path(path, theme::fade_arc());
        }
    }
}

/// Where a layer's bar starts in its track row, from the row's top (pixels).
pub(super) const BAR_TOP: f32 = 5.0;

impl Editor {
    pub(super) fn timeline(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let duration = self.duration();
        self.tick_zoom_anim();
        self.follow_playhead();
        // Visible range: when zoomed in, positions are computed relative to this window.
        // Draw window: padded on both sides so keyframes at the edges are not clipped.
        let view = self.display_view();
        let (v0, vlen) = view;
        let frac = |secs: f64| ((secs - v0) / vlen) as f32;
        let playhead = frac(self.playhead_time());
        let track_cell = self.track_bounds.clone();
        let Some(comp) = self.open_comp(&self.project).cloned() else {
            return div().into_any_element();
        };

        // Ruler: the tick interval is chosen so at least ~70 px remain between ticks.
        let mut ticks: Vec<AnyElement> = Vec::new();
        let width = self
            .track_bounds
            .get()
            .map_or(800.0, |b| f32::from(b.size.width) as f64);
        let step = [0.1, 0.2, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0]
            .into_iter()
            .find(|st| st * width / vlen >= 70.0)
            .unwrap_or(60.0);
        let mut s = ((v0 / step).floor() * step).max(0.0);
        // Past the end too: the room there is where the end is dragged to.
        while s <= v0 + vlen + 1e-9 {
            let label = motioon_model::Time::from_secs_f64(s)
                .rounded_to_ms()
                .to_string();
            ticks.push(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(frac(s)))
                    // Clear of the playhead's handle (about 14 px wide, centered on its
                    // time), which covered the label it stood on ("0s" at the start).
                    .pl(px(10.))
                    .pt(px(9.))
                    .border_l_1()
                    .border_color(theme::border())
                    .map(theme::num)
                    .text_size(px(10.5))
                    .text_color(theme::faint())
                    .child(label)
                    .into_any_element(),
            );
            s = ((s + step) / step).round() * step;
        }
        let layer_count = comp.layers.len();
        // While the filter has words: how many rows it leaves.
        let filtered = self.layer_filter.active().then(|| {
            comp.layers
                .iter()
                .filter(|l| self.layer_filter.shows(l))
                .count()
        });
        // The marker the playhead sits on docks into the playhead's handle (the handle shows
        // the flag), so its own flag is not drawn.
        let docked = self.marker_at_playhead();
        let docked_marker = docked.map(|i| (i, crate::marker_ui::marker_color(&comp.markers[i])));
        // Markers: a flag above the ruler; clicking jumps there, dragging moves it,
        // ⌥-clicking deletes it.
        let marker_flags: Vec<AnyElement> = comp
            .markers
            .iter()
            .enumerate()
            .filter(|(i, m)| {
                Some(*i) != docked && (-0.02..=1.02).contains(&frac(m.time.as_secs_f64()))
            })
            .map(|(i, m)| {
                let flag_color = crate::marker_ui::marker_color(m);
                // A flag the playhead's handle would half cover ducks into a pip on the
                // ruler's top edge, above the handle (the flag spans -2..10 px around its
                // line, the handle ±9 px around the playhead).
                let dx = (frac(m.time.as_secs_f64()) - playhead) * width as f32;
                let ducked = (-19.0..11.0).contains(&dx);
                div()
                    .id(("marker", i))
                    .absolute()
                    .top(px(-1.))
                    .left(relative(frac(m.time.as_secs_f64())))
                    // The icon's stem (4/24 of the width) should sit on the marker line.
                    .ml(px(-2.))
                    .size(px(12.))
                    .child(if ducked {
                        div()
                            .absolute()
                            .top(px(1.))
                            .left_0()
                            .w(px(5.))
                            .h(px(3.))
                            .rounded(px(1.5))
                            .bg(flag_color)
                            .into_any_element()
                    } else {
                        theme::icon("flag", 12.)
                            .text_color(flag_color)
                            .into_any_element()
                    })
                    // A popover (not a tooltip) so the pointer can move onto its buttons.
                    .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                        let at = window.mouse_position() + gpui::point(px(0.), px(10.));
                        this.marker_flag_hover(i, *hovered, at, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            this.open_marker_edit(i, ev.position, window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            if ev.click_count == 2 {
                                this.drag = None;
                                this.open_marker_edit(i, ev.position, window, cx);
                                cx.stop_propagation();
                                cx.notify();
                                return;
                            }
                            window.focus(&this.focus, cx);
                            if ev.modifiers.alt {
                                this.remove_marker(i);
                            } else {
                                this.start_marker_drag(i, ev.position);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let ruler = div()
            .flex()
            .h(px(28.))
            .flex_none()
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .w(px(NAME_COL))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(12.))
                    .border_r_1()
                    .border_color(theme::border())
                    .text_size(px(theme::TEXT_XS))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::muted())
                    .child("Layers")
                    .child(theme::badge(
                        match filtered {
                            Some(n) => format!("{n} of {layer_count}"),
                            None => layer_count.to_string(),
                        },
                        theme::muted(),
                        theme::card(),
                    ))
                    .child(div().flex_1())
                    .child(self.layer_filter.field()),
            )
            .child(
                div()
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.start_scrub(ev.position);
                            cx.notify();
                        }),
                    )
                    .child(
                        canvas(move |b, _, _| track_cell.set(Some(b)), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(crate::debug_control::target("tl-ruler"))
                    .children(ticks)
                    .children(marker_flags)
                    .children(self.marker_editor(cx))
                    .children(self.marker_popover(cx)),
            );

        // Storyboard scenes: a band under the ruler, one piece per scene with its name; a
        // click moves the playhead to the scene's start.
        let scene_row = (!comp.scenes.is_empty()).then(|| {
            let t = self.playhead_time();
            let pieces: Vec<AnyElement> = motioon_model::storyboard::ranges(&comp)
                .into_iter()
                .enumerate()
                .filter(|(_, (_, a, b))| {
                    frac(b.as_secs_f64()) >= 0.0 && frac(a.as_secs_f64()) <= 1.0
                })
                .map(|(i, (name, a, b))| {
                    let (x0, x1) = (frac(a.as_secs_f64()), frac(b.as_secs_f64()));
                    let current = t >= a.as_secs_f64() && t < b.as_secs_f64();
                    let start = a.as_secs_f64();
                    div()
                        .id(("scene", i))
                        .absolute()
                        .top(px(3.))
                        .bottom(px(3.))
                        .left(relative(x0))
                        .w(relative((x1 - x0).max(0.0)))
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .rounded(px(theme::RADIUS))
                        .border_l_2()
                        .border_color(theme::accent())
                        .bg(if current {
                            theme::accent_bg_strong()
                        } else {
                            theme::accent_bg()
                        })
                        .text_size(px(10.5))
                        .text_color(if current { theme::fg() } else { theme::fg2() })
                        .whitespace_nowrap()
                        .child(crate::debug_control::target(format!("tl-scene:{name}")))
                        .child(name.to_string())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                window.focus(&this.focus, cx);
                                this.playing = false;
                                this.t = start;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .into_any_element()
                })
                .collect();
            div()
                .flex()
                .h(px(22.))
                .flex_none()
                .border_b_1()
                .border_color(theme::border())
                .child(
                    div()
                        .w(px(NAME_COL))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(12.))
                        .border_r_1()
                        .border_color(theme::border())
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::muted())
                        .child("Scenes"),
                )
                .child(div().flex_1().relative().overflow_hidden().children(pieces))
        });

        // Rows: the topmost layer at the top. Their positions are collected every frame
        // for drag reordering.
        self.timeline_view.layer_rows.borrow_mut().clear();
        self.timeline_view.track_rows.borrow_mut().clear();
        let reorder_target = match &self.drag {
            Some(crate::editor::Drag::Reorder {
                active: true,
                target,
                ..
            }) => target.clone(),
            _ => None,
        };
        // Which mask each layer shows through (by index), for the mark after its name.
        let masks = motioon_model::mask::sibling_masks(&comp);
        // Only the rows in view (and a few around them) are built: a row costs the same
        // whether or not it shows, and a composition can have hundreds. The rows out of view
        // are an empty box of their height, so the list is as long and scrolls the same.
        self.scroll_timeline_to_reveal(&comp);
        self.clamp_timeline_scroll(&comp);
        let shown = {
            let top = -f32::from(self.timeline_scroll.offset().y);
            let margin = 4.0 * ROW_H;
            (top - margin)..(top + self.panes.timeline + margin)
        };
        // The visual list is virtualized. Publish layer names separately so an
        // accessibility client can reach any layer without scrolling first.
        let ax_layers = {
            let mut y = 0.;
            let mut controls = Vec::with_capacity(comp.layers.len());
            for layer in comp.layers.iter().rev() {
                if !self.layer_filter.shows(layer) {
                    continue;
                }
                let name = if layer.name.is_empty() {
                    &layer.id.0
                } else {
                    &layer.name
                };
                let selected = self.is_selected(&layer.id);
                let visibility = if layer.hidden {
                    "hidden layer"
                } else {
                    "layer"
                };
                let label = format!("{name}, {visibility}");
                let id = layer.id.clone();
                let comp_id = comp.id.clone();
                let control = crate::accessibility::button(
                    cx,
                    "Timeline",
                    Some(self.timeline_scroll.clone()),
                    format!("layer:{id}"),
                    label,
                    crate::accessibility::Value::Row { selected },
                    move |editor, window, cx| {
                        if editor.comp_id() != comp_id
                            || !editor
                                .open_comp(&editor.project)
                                .is_some_and(|open| open.layer(&id).is_some())
                        {
                            return;
                        }
                        editor.commit_field_edit(cx);
                        editor.commit_inline(cx);
                        editor.select_click(id.clone(), gpui::Modifiers::default());
                        editor.reveal_in_timeline = Some(id.clone());
                        editor.right_tab = crate::editor::RightTab::Inspector;
                        window.focus(&editor.focus, cx);
                    },
                );
                controls.push(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(y))
                        .w(px(NAME_COL))
                        .h(px(own_row_height(layer)))
                        .child(control),
                );
                y += self.timeline_rows_height(layer);
            }
            // The visual rows determine scroll size. These layout anchors consume no space.
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_0()
                .h_0()
                .children(controls)
        };
        let gap_box = |h: f32| div().flex_none().h(px(h)).into_any_element();
        let hide_keys = crate::commands::key_text(&crate::commands::ToggleHidden, cx);
        // Where the next row starts, and the height of the rows left out since the last one built.
        let (mut next_top, mut gap) = (0.0f32, 0.0f32);
        let mut rows: Vec<AnyElement> = comp
            .layers
            .iter()
            .enumerate()
            .rev()
            .flat_map(|(index, layer)| {
                let height = self.timeline_rows_height(layer);
                if height == 0.0 {
                    return Vec::new();
                }
                let top = next_top;
                next_top += height;
                if top + height < shown.start || top > shown.end {
                    gap += height;
                    return Vec::new();
                }
                let selected = self.is_selected(&layer.id);
                let masked_by = masks[index].map(|m| {
                    let l = &comp.layers[m];
                    if l.name.is_empty() {
                        l.id.to_string()
                    } else {
                        l.name.clone()
                    }
                });
                let expanded = self.expanded.contains(&layer.id);
                // Expandable: layers with keyframes or effects, and sounds (their fades have
                // rows of their own).
                let has_keys = self.is_expandable(layer);
                let (start, end) = layer.visible_span(comp.duration);
                let (start, end) = (start.as_secs_f64(), end.as_secs_f64());
                let (l, w) = (frac(start), ((end - start).max(0.0) / vlen) as f32);
                // Rows are in draw order; since parenting is independent of it, the parent's name is
                // shown in the row instead of indentation (a child may sit far from its parent).
                let depth = 0;
                let parent_name = layer.parent.as_ref().map(|p| {
                    comp.layer(p).map_or(p.to_string(), |l| {
                        if l.name.is_empty() {
                            l.id.to_string()
                        } else {
                            l.name.clone()
                        }
                    })
                });
                let is_media = matches!(
                    layer.kind,
                    LayerKind::Audio(_) | LayerKind::Image(_) | LayerKind::Video(_)
                );
                let row_h = if is_media { MEDIA_ROW_H } else { ROW_H };
                let keys: Vec<AnyElement> = inspect::keyframe_times(layer)
                    .into_iter()
                    .map(|kt| {
                        let at = frac((layer.start + kt).as_secs_f64());
                        // The icon sits exactly on the time and vertically centered in the row.
                        div()
                            .absolute()
                            .top(px((row_h - 10.) / 2.))
                            .left(relative(at))
                            .ml(px(-5.))
                            .size(px(10.))
                            .child(
                                theme::icon("diamond-filled", 10.)
                                    .text_color(theme::keyframe_summary(selected)),
                            )
                            .into_any_element()
                    })
                    .collect();
                // Inside the bar: waveform, image thumbnails or video frames.
                let track_w = self
                    .track_bounds
                    .get()
                    .map_or(800.0, |b| f32::from(b.size.width));
                let strip = self.layer_media_strip(
                    layer,
                    end - start,
                    (track_w * l, track_w * w),
                    track_w,
                    row_h - 12.,
                );
                let is_precomp = matches!(layer.kind, LayerKind::Precomp(_));
                let id_name = layer.id.clone();
                let id_bar = layer.id.clone();
                let bar_color: Hsla = if selected {
                    theme::accent_bg_strong().into()
                } else {
                    theme::track_bar().into()
                };
                let id_expand = layer.id.clone();
                let id_eye = layer.id.clone();
                let id_reorder = layer.id.clone();
                let id_menu = layer.id.clone();
                let hidden = layer.hidden;
                let row_group = SharedString::from(format!("row-{}", layer.id));
                let rows_cell = self.timeline_view.layer_rows.clone();
                let row_id = layer.id.clone();
                // Drop line: above this row (in front) or below it (behind).
                let drop_line = reorder_target
                    .as_ref()
                    .filter(|(id, _)| *id == layer.id)
                    .map(|(_, in_front)| *in_front);
                let editor = cx.entity().downgrade();
                let row = div()
                    .id(SharedString::from(format!("layer-row-{}", layer.id)))
                    .group(row_group.clone())
                    .relative()
                    .child(crate::debug_control::target(format!("row:{}", layer.id)))
                    // Right click (name column or bar area): the layer's context menu, opened
                    // by gpui-kit after this (so not stopped here) for the selection this makes.
                    // The focus moves to the editor first: the menu gives it back to what had it.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.select_for_layer_menu(&id_menu);
                            cx.notify();
                        }),
                    )
                    .child(
                        canvas(
                            move |b, _, _| rows_cell.borrow_mut().push((row_id.clone(), b)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .when_some(drop_line, |d, in_front| {
                        d.child(
                            div()
                                .child(crate::debug_control::target("drop-line"))
                                .absolute()
                                .left_0()
                                .right_0()
                                .h(px(2.))
                                .when(in_front, |d| d.top(px(-1.)))
                                .when(!in_front, |d| d.bottom(px(-1.)))
                                .bg(theme::accent()),
                        )
                    })
                    .flex()
                    .h(px(row_h))
                    .flex_none()
                    .border_b_1()
                    .border_color(theme::divider())
                    .when(selected, |d| d.bg(theme::accent_bg()))
                    .when(!selected, |d| d.hover(|s| s.bg(theme::card())))
                    .child(
                        div()
                            .id(SharedString::from(format!("name-{}", layer.id)))
                            .relative()
                            .w(px(NAME_COL))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .pl(px(4.))
                            .pr(px(10.))
                            .border_r_1()
                            .border_color(theme::border())
                            .text_size(px(theme::TEXT_SM))
                            .text_color(if hidden {
                                theme::faint()
                            } else if selected {
                                theme::fg()
                            } else {
                                theme::fg2()
                            })
                            // Expand/collapse property rows (only on animated layers).
                            .child(
                                div()
                                    .id(intern(&format!("expand-{}", layer.id)))
                                    .relative()
                                    .child(crate::debug_control::target(format!(
                                        "expand:{}",
                                        layer.id
                                    )))
                                    .flex_none()
                                    .size(px(16.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .when(has_keys, |d| {
                                        d.hover(|s| s.bg(theme::hover()))
                                            .child(
                                                theme::icon(
                                                    if expanded {
                                                        "chevron-down"
                                                    } else {
                                                        "chevron-right"
                                                    },
                                                    12.,
                                                )
                                                .text_color(theme::faint()),
                                            )
                                            // Not a press on the row: that starts a reorder drag,
                                            // and this click keeps its release from the window.
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_expanded(&id_expand);
                                                cx.stop_propagation();
                                                cx.notify();
                                            }))
                                    }),
                            )
                            // A mask shows the mask icon in place of its kind.
                            .child(
                                theme::icon(
                                    if layer.mask.is_some() {
                                        "mask"
                                    } else {
                                        crate::presentation::layer_icon(layer)
                                    },
                                    13.,
                                )
                                .text_color(if selected {
                                    theme::accent_text()
                                } else if layer.mask.is_some() {
                                    theme::fg2()
                                } else {
                                    theme::faint()
                                }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(if layer.name.is_empty() {
                                        layer.id.to_string()
                                    } else {
                                        layer.name.clone()
                                    }),
                            )
                            // Shown through a mask: a small mask mark, named in the tooltip.
                            .when_some(masked_by, |d, mask| {
                                d.child(
                                    div()
                                        .id(intern(&format!("masked-{}", layer.id)))
                                        .flex_none()
                                        .child(theme::icon("mask", 11.).text_color(theme::faint()))
                                        .tooltip(theme::tooltip(format!("Masked by {mask}"))),
                                )
                            })
                            // Its parent: link icon and name (on the right, dimmed).
                            .when_some(parent_name, |d, parent| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .max_w(px(96.))
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .text_size(px(11.))
                                        .text_color(theme::faint())
                                        .child(
                                            theme::icon("link-2", 11.).text_color(theme::faint()),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(parent),
                                        ),
                                )
                            })
                            // Show / hide: always when hidden, otherwise while hovering the row.
                            .child(
                                div()
                                    .id(intern(&format!("eye-{}", layer.id)))
                                    .flex_none()
                                    .size(px(20.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .hover(|s| s.bg(theme::hover()))
                                    .tooltip(theme::tooltip(format!(
                                        "{}  {hide_keys}",
                                        if hidden { "Show" } else { "Hide" }
                                    )))
                                    .when(!hidden, |d| {
                                        d.invisible()
                                            .group_hover(row_group.clone(), |s| s.visible())
                                    })
                                    .child(
                                        theme::icon(if hidden { "eye-off" } else { "eye" }, 13.)
                                            .text_color(theme::muted()),
                                    )
                                    // As the expand arrow: no reorder drag from here.
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_hidden(&id_eye);
                                        cx.stop_propagation();
                                        cx.notify();
                                    })),
                            )
                            // Press and drag to reorder; a short click selects.
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                                    this.start_reorder(id_reorder.clone(), ev.position);
                                }),
                            )
                            .on_click(cx.listener(
                                move |this, ev: &gpui::ClickEvent, window, cx| {
                                    window.focus(&this.focus, cx);
                                    // Double-click on a precomp enters it.
                                    if ev.click_count() == 2 && is_precomp {
                                        this.enter_precomp(&id_name);
                                        return;
                                    }
                                    let before = this.selection.clone();
                                    this.select_click(id_name.clone(), ev.modifiers());
                                    this.show_inspector_for_pick(before, ev.modifiers());
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .relative()
                            .overflow_hidden()
                            // The fade dots show while the pointer is over the row.
                            .group(SharedString::from(format!("track-{}", layer.id)))
                            // Empty track space: marquee selection (a click moves the playhead).
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                    window.focus(&this.focus, cx);
                                    this.start_marquee(ev.position, ev.modifiers.shift);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("bar-{}", layer.id)))
                                    .group(SharedString::from(format!("bar-{}", layer.id)))
                                    .absolute()
                                    .top(px(BAR_TOP))
                                    .bottom(px(5.))
                                    .left(relative(l))
                                    .w(relative(w))
                                    .rounded(px(6.))
                                    .bg(bar_color)
                                    .when(hidden, |d| d.opacity(0.35))
                                    .border_1()
                                    .border_color(if selected {
                                        theme::accent()
                                    } else {
                                        theme::border()
                                    })
                                    .overflow_hidden()
                                    .when_some(strip, |d, strip| d.child(strip))
                                    .cursor_grab()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, ev: &MouseDownEvent, window, cx| {
                                                window.focus(&this.focus, cx);
                                                // Double-click on a precomp enters it.
                                                if ev.click_count == 2 && is_precomp {
                                                    this.enter_precomp(&id_bar);
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                    return;
                                                }
                                                // ⌘ / ⇧: add to selection (no dragging).
                                                if ev.modifiers.platform || ev.modifiers.shift {
                                                    this.select_click(id_bar.clone(), ev.modifiers);
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                    return;
                                                }
                                                let before = this.selection.clone();
                                                this.start_layer_time(id_bar.clone(), ev.position);
                                                this.show_inspector_for_pick(before, ev.modifiers);
                                                cx.stop_propagation();
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    // Its transitions: a shaded part at each end, as long
                                    // as the transition is.
                                    .children(
                                        [
                                            layer.transition_in.as_ref().map(|t| (t, false)),
                                            layer.transition_out.as_ref().map(|t| (t, true)),
                                        ]
                                        .into_iter()
                                        .flatten()
                                        .map(|(t, out)| {
                                            let part = (t.duration.as_secs_f64()
                                                / (end - start).max(1e-6))
                                            .clamp(0.0, 1.0)
                                                as f32;
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .w(relative(part))
                                                .when(out, |d| d.right_0())
                                                .when(!out, |d| d.left_0())
                                                .bg(theme::fg())
                                                .opacity(0.14)
                                        }),
                                    )
                                    // Grab the edges to trim / extend.
                                    .child(self.layer_edge_handle(
                                        &layer.id,
                                        RangeEdge::Start,
                                        selected,
                                        cx,
                                    ))
                                    .child(self.layer_edge_handle(
                                        &layer.id,
                                        RangeEdge::End,
                                        selected,
                                        cx,
                                    ))
                                    // A sound's fades, drawn over its bar the way iMovie
                                    // does: the part the fade takes away is darkened under
                                    // an arc that shows the level rising to full and
                                    // falling from it, and each arc ends in the dot that
                                    // is dragged to change it.
                                    .children(self.layer_fades(layer).into_iter().flat_map(
                                        |(fade_in, fade_out)| {
                                            let bar_px = track_w * w;
                                            let len = (end - start).max(1e-6);
                                            // Without a fade the dots are in the bar's top
                                            // corners; they stay apart on a short bar.
                                            let (x_in, x_out) =
                                                fade_dots(bar_px, len, fade_in, fade_out);
                                            // (the silent corner, the dot, its easing,
                                            // is it the fade out) of each fade.
                                            let (ease_in, ease_out) = self.layer_fade_eases(layer);
                                            let arcs: Vec<(f32, f32, motioon_model::Easing, bool)> =
                                                [
                                                    (fade_in > 0.0)
                                                        .then_some((0.0, x_in, ease_in, false)),
                                                    (fade_out > 0.0)
                                                        .then_some((bar_px, x_out, ease_out, true)),
                                                ]
                                                .into_iter()
                                                .flatten()
                                                .collect();
                                            let drawing = gpui::canvas(
                                                |_, _, _| {},
                                                move |b, _, window, _| {
                                                    paint_fades(b, &arcs, window);
                                                },
                                            )
                                            // Pinned to the bar's corner: without it an
                                            // absolute child sits where the flow would put
                                            // it, under the waveform.
                                            .absolute()
                                            .top_0()
                                            .left_0()
                                            .size_full()
                                            .into_any_element();
                                            [drawing]
                                        },
                                    )),
                            )
                            // The dots that are dragged to change the fades sit on the
                            // bar's top edge, half outside it: they are children of the
                            // track, not of the bar (which clips what is in it).
                            .children(self.layer_fades(layer).into_iter().flat_map(
                                |(fade_in, fade_out)| {
                                    let (bar_left, bar_px) = (track_w * l, track_w * w);
                                    let len = (end - start).max(1e-6);
                                    let (x_in, x_out) = fade_dots(bar_px, len, fade_in, fade_out);
                                    [
                                        self.fade_handle(
                                            &layer.id,
                                            false,
                                            bar_left + x_in,
                                            fade_in,
                                            selected,
                                            cx,
                                        ),
                                        self.fade_handle(
                                            &layer.id,
                                            true,
                                            bar_left + x_out,
                                            fade_out,
                                            selected,
                                            cx,
                                        ),
                                    ]
                                },
                            ))
                            .when(!expanded, |d| d.children(keys))
                            .children(
                                motioon_model::layer_ops::beat_times(&self.project, &layer.id)
                                    .into_iter()
                                    .map(|b| {
                                        div()
                                            .absolute()
                                            .top(px(2.))
                                            .bottom(px(2.))
                                            .left(relative(frac(b)))
                                            .w(px(1.))
                                            .bg(theme::warn())
                                            .opacity(0.8)
                                    }),
                            ),
                    )
                    .context_menu({
                        let id = layer.id.clone();
                        move |menu, _, cx| match editor.upgrade() {
                            Some(this) => this.read(cx).layer_menu(&id, menu, &editor, cx),
                            None => menu,
                        }
                    })
                    .into_any_element();
                let mut out = Vec::new();
                if gap > 0.0 {
                    out.push(gap_box(std::mem::take(&mut gap)));
                }
                out.push(row);
                if expanded {
                    let props = inspect::animated_properties(layer);
                    // First the layer's own properties, then each effect with its parameters below.
                    for (path, times) in props.iter().filter(|(p, _)| !p.starts_with("effects.")) {
                        out.push(self.track_row(layer, depth, path, times, view, cx));
                    }
                    // A sound's fades, each on a row like a keyframed value: where it
                    // starts and ends, and its easing between them.
                    if self.layer_fades(layer).is_some() {
                        out.push(self.fade_row(layer, depth, false, view, cx));
                        out.push(self.fade_row(layer, depth, true, view, cx));
                    }
                    for i in 0..layer.effects.len() {
                        out.push(self.effect_row(layer, i, depth, view, cx));
                        let prefix = format!("effects.{i}.");
                        for (path, times) in props.iter().filter(|(p, _)| p.starts_with(&prefix)) {
                            out.push(self.track_row(layer, depth + 1, path, times, view, cx));
                        }
                    }
                }
                out
            })
            .collect();
        if gap > 0.0 {
            rows.push(gap_box(gap));
        }

        div()
            .h(px(self.panes.timeline))
            .flex_none()
            .relative()
            // ⌘ + scroll: zoom keeping the moment under the cursor fixed; horizontal scroll
            // (or ⇧ + scroll): navigate the timeline. Vertical scroll scrolls the rows.
            // Listened to in the capture phase so the row list does not scroll vertically first.
            .child({
                let this = cx.entity().downgrade();
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        window.on_mouse_event(move |ev: &ScrollEvent, phase, _, cx| {
                            if phase != gpui::DispatchPhase::Capture
                                || !bounds.contains(&ev.position)
                            {
                                return;
                            }
                            let d = ev.delta.pixel_delta(px(16.));
                            let (dx, dy) = (f32::from(d.x) as f64, f32::from(d.y) as f64);
                            let zoom = ev.modifiers.platform || ev.modifiers.control;
                            let pan = !zoom && (ev.modifiers.shift || dx.abs() > dy.abs());
                            if !zoom && !pan {
                                return;
                            }
                            let handled = this
                                .update(cx, |this, cx| {
                                    let Some(b) = this.track_bounds.get() else {
                                        return false;
                                    };
                                    let width = f32::from(b.size.width) as f64;
                                    if zoom {
                                        let anchor = (f32::from(ev.position.x - b.origin.x) as f64
                                            / width)
                                            .clamp(0.0, 1.0);
                                        let factor = (-dy * 0.01).exp();
                                        // Mouse wheel notches animate; trackpad deltas are
                                        // already continuous, so they apply at once.
                                        if matches!(ev.delta, gpui::ScrollDelta::Lines(_)) {
                                            this.zoom_timeline_animated(factor, anchor);
                                        } else {
                                            this.stop_zoom_anim();
                                            this.zoom_timeline(factor, anchor);
                                        }
                                    } else {
                                        let delta = if dx.abs() > dy.abs() { dx } else { dy };
                                        let len = this.display_view().1;
                                        this.pan_timeline(-delta / width * len);
                                    }
                                    cx.notify();
                                    true
                                })
                                .unwrap_or(false);
                            if handled {
                                cx.stop_propagation();
                            }
                        });
                    },
                )
                .absolute()
                .size_full()
            })
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .child(crate::debug_control::target("timeline"))
            // Scrubbing: runs only while the timeline is what the pointer is over (a menu
            // above it takes the moves).
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.hover_scrub_to(ev.position) {
                    cx.notify();
                }
            }))
            .child({
                let cell = self.timeline_bounds.clone();
                let this = cx.entity().downgrade();
                canvas(
                    move |b, _, _| cell.set(Some(b)),
                    // The timeline is at the window's bottom edge: a pointer that leaves
                    // the window from it sends no further move, so the scrub ends here.
                    move |_, _, window, _| {
                        window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, _, cx| {
                            if phase != gpui::DispatchPhase::Bubble {
                                return;
                            }
                            let _ = this.update(cx, |this, cx| {
                                if this.end_hover_scrub() {
                                    cx.notify();
                                }
                            });
                        });
                    },
                )
                .absolute()
                .size_full()
            })
            .child(ruler)
            .children(scene_row)
            .child(
                div()
                    .id("timeline-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.timeline_scroll)
                    .child(self.smooth.area(&self.timeline_scroll))
                    // Empty space below the rows: marquee selection on the track side.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            let on_track = this
                                .track_bounds
                                .get()
                                .is_some_and(|b| ev.position.x >= b.left());
                            if this.drag.is_none() && on_track {
                                window.focus(&this.focus, cx);
                                this.start_marquee(ev.position, ev.modifiers.shift);
                                cx.notify();
                            }
                        }),
                    )
                    .children(rows)
                    .child(ax_layers)
                    .child(crate::smooth_scroll::scrollbar(
                        "timeline-scrollbar",
                        &self.timeline_scroll,
                    )),
            )
            .when_some(self.marquee_overlay(), |d, m| d.child(m))
            // Playhead: a single line above the rows and borders; its head extends slightly
            // above the ruler (so it does not cover the time labels).
            .children(self.timeline_guides(&comp, view, docked))
            .children(self.comp_end_overlay(duration, view, cx))
            .when_some(
                self.playhead_overlay(playhead, docked_marker, cx),
                |d, p| d.child(p),
            )
            .children(self.timeline_drop_overlay())
            .into_any_element()
    }

    /// Scrolls the rows just enough that the layer picked on the canvas has its own row in
    /// view (its property rows may stay below the edge).
    fn scroll_timeline_to_reveal(&mut self, comp: &motioon_model::Composition) {
        let Some(id) = self.reveal_in_timeline.take() else {
            return;
        };
        let view = f32::from(self.timeline_scroll.bounds().size.height);
        let Some(index) = comp.layers.iter().position(|l| l.id == id) else {
            return;
        };
        if view <= 0.0 {
            return;
        }
        // The topmost layer is the first row.
        let top: f32 = comp.layers[index + 1..]
            .iter()
            .map(|l| self.timeline_rows_height(l))
            .sum();
        let own = own_row_height(&comp.layers[index]);
        let mut offset = self.timeline_scroll.offset();
        let scrolled = -f32::from(offset.y);
        let to = if top < scrolled {
            top
        } else if top + own > scrolled + view {
            top + own - view
        } else {
            return;
        };
        offset.y = px(-to);
        self.timeline_scroll.set_offset(offset);
    }

    /// Rows that got shorter (collapsed, deleted) can leave the scroll past the new end. GPUI
    /// pulls it back only while laying out, after the rows to build were chosen from the old
    /// offset: for a frame the top of the list would be empty boxes. So it is pulled back here,
    /// before they are chosen.
    fn clamp_timeline_scroll(&mut self, comp: &motioon_model::Composition) {
        let view = f32::from(self.timeline_scroll.bounds().size.height);
        if view <= 0.0 {
            return;
        }
        let total: f32 = comp
            .layers
            .iter()
            .map(|l| self.timeline_rows_height(l))
            .sum();
        let max = (total - view).max(0.0);
        let mut offset = self.timeline_scroll.offset();
        if -f32::from(offset.y) > max {
            offset.y = px(-max);
            self.timeline_scroll.set_offset(offset);
        }
    }

    /// The height a layer takes in the timeline: its row and, when it is expanded, a row for
    /// each animated property, each fade of a sound and each effect. Must agree with the
    /// rows `timeline` builds, or the list would jump as rows scroll into view.
    fn timeline_rows_height(&self, layer: &Layer) -> f32 {
        // Left out by the Layers filter: no room, so every row below moves up with it.
        if !self.layer_filter.shows(layer) {
            return 0.0;
        }
        let own = own_row_height(layer);
        if !self.expanded.contains(&layer.id) {
            return own;
        }
        // Every animated property has a row (an effect's are under the effect's own row).
        let below = inspect::animated_properties(layer).len()
            + layer.effects.len()
            + if self.layer_fades(layer).is_some() {
                2
            } else {
                0
            };
        own + below as f32 * TRACK_H
    }

    /// Marquee selection rectangle (accent border, light accent fill); does not block the mouse.
    pub(super) fn marquee_overlay(&self) -> Option<AnyElement> {
        let r = self.marquee_rect()?;
        let root = self.timeline_bounds.get()?;
        Some(
            div()
                .absolute()
                .left(r.origin.x - root.origin.x)
                .top(r.origin.y - root.origin.y)
                .w(r.size.width)
                .h(r.size.height)
                .border_1()
                .border_color(theme::accent())
                .bg(theme::accent_bg())
                .into_any_element(),
        )
    }

    /// The composition's end: the time after it is shaded across the ruler and the rows, and
    /// a grip on the ruler drags it (how long the composition is).
    fn comp_end_overlay(
        &self,
        duration: f64,
        (v0, vlen): (f64, f64),
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (Some(track), Some(root)) = (self.track_bounds.get(), self.timeline_bounds.get())
        else {
            return Vec::new();
        };
        let frac = ((duration - v0) / vlen) as f32;
        if frac > 1.0 {
            return Vec::new();
        }
        let left = f32::from(track.origin.x - root.origin.x);
        let width = f32::from(track.size.width);
        let x = left + width * frac.max(0.0);
        let top = f32::from(track.origin.y - root.origin.y);
        let dragging = matches!(self.drag, Some(crate::editor::Drag::CompEnd { .. }));
        let mut out = vec![
            div()
                .absolute()
                .top(px(top))
                .bottom_0()
                .left(px(x))
                .w(px((left + width - x).max(0.0)))
                .bg(theme::bg())
                .opacity(0.55)
                .into_any_element(),
        ];
        if frac < 0.0 {
            return out;
        }
        const GRIP_W: f32 = 9.0;
        out.push(
            div()
                .absolute()
                .top(px(top))
                .bottom_0()
                .left(px(x))
                .w(px(1.))
                .bg(if dragging {
                    theme::accent()
                } else {
                    theme::muted()
                })
                .into_any_element(),
        );
        out.push(
            div()
                .id("comp-end")
                .absolute()
                .top(px(top + 7.))
                .left(px(x - GRIP_W / 2.0))
                .w(px(GRIP_W))
                .h(px(16.))
                .child(crate::debug_control::target("comp-end"))
                .rounded(px(3.))
                .bg(if dragging {
                    theme::accent()
                } else {
                    theme::muted()
                })
                .hover(|s| s.bg(theme::fg2()))
                .cursor_ew_resize()
                .tooltip(theme::tooltip("Composition end: drag to change its length"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.start_comp_end(ev.position);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .into_any_element(),
        );
        out
    }

    /// Thin lines running across the rows: markers (dimmed purple) and, while dragging, the
    /// moment the magnet snapped to (yellow). Does not block the mouse.
    pub(super) fn timeline_guides(
        &self,
        comp: &motioon_model::Composition,
        (v0, vlen): (f64, f64),
        docked: Option<usize>,
    ) -> Vec<AnyElement> {
        let (Some(track), Some(root)) = (self.track_bounds.get(), self.timeline_bounds.get())
        else {
            return Vec::new();
        };
        let x_of = |secs: f64| {
            let frac = ((secs - v0) / vlen) as f32;
            (0.0..=1.0).contains(&frac).then(|| {
                f32::from(track.origin.x - root.origin.x) + f32::from(track.size.width) * frac
            })
        };
        // The marker line comes down from the ruler's top edge: the flag's stem starts there.
        let ruler_top = f32::from(track.origin.y - root.origin.y);
        let line = |x: f32, color: Rgba, opacity: f32, top: f32| {
            div()
                .absolute()
                .top(px(top))
                .bottom_0()
                .left(px(x))
                .w(px(1.))
                .bg(color)
                .opacity(opacity)
                .into_any_element()
        };
        let mut out: Vec<AnyElement> = comp
            .markers
            .iter()
            .enumerate()
            // The docked marker's line is the playhead's.
            .filter(|(i, _)| Some(*i) != docked)
            .filter_map(|(_, m)| {
                Some((
                    x_of(m.time.as_secs_f64())?,
                    crate::marker_ui::marker_color(m),
                ))
            })
            .map(|(x, color)| line(x, color, 0.35, ruler_top))
            .collect();
        if let Some(x) = self.snap_guide.and_then(x_of) {
            out.push(line(x, theme::snap_guide(), 0.9, 0.0));
        }
        // Scrubbing: the moment shown, while the playhead waits where it was.
        if let Some(x) = self.hover_scrub.and_then(|(_, shown)| x_of(shown)) {
            out.push(line(x, theme::fg(), 0.55, ruler_top));
        }
        out
    }

    /// Playhead layer: a line across the whole timeline and a draggable handle in the
    /// ruler (white grip icon, with a tip below connecting to the line).
    /// The position is computed from the previous frame's track area.
    /// On a marker (`docked`: its index and color) the handle carries the marker: a flag
    /// instead of the grip, the tip in the marker's color, and the marker's popover on hover.
    pub(super) fn playhead_overlay(
        &self,
        frac: f32,
        docked: Option<(usize, Rgba)>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (track, root) = (self.track_bounds.get()?, self.timeline_bounds.get()?);
        if !(-0.001..=1.001).contains(&frac) {
            return None;
        }
        let x = f32::from(track.origin.x - root.origin.x) + f32::from(track.size.width) * frac;
        // Handle dimensions: box and the tip below it.
        const W: f32 = 18.0;
        const BOX: f32 = 15.0;
        const TIP: f32 = 5.0;
        const TOP: f32 = 4.0;
        // Docked, the whole playhead (handle, tip and line) wears the marker's color.
        let color = docked.map_or(theme::accent(), |(_, c)| c);
        let hover_color = docked.map_or(theme::accent_hover(), |(_, c)| c);
        // Light marker colors (yellow, green, teal) need a dark glyph.
        let glyph = if 0.299 * color.r + 0.587 * color.g + 0.114 * color.b > 0.62 {
            theme::on_marker_light()
        } else {
            theme::on_accent()
        };
        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(x - W / 2.0))
                .w(px(W))
                // Line (does not block clicks).
                .child(
                    div()
                        .absolute()
                        .top(px(TOP + BOX))
                        .bottom_0()
                        .left(px((W - 1.0) / 2.0))
                        .w(px(1.))
                        .bg(color),
                )
                // Tip: a small triangle below the box connecting to the line.
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, window, _| {
                            let o = b.origin;
                            let at = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
                            let mut path = gpui::PathBuilder::fill();
                            path.move_to(at(W / 2.0 - 4.5, 0.));
                            path.line_to(at(W / 2.0 + 4.5, 0.));
                            path.line_to(at(W / 2.0, TIP));
                            path.close();
                            if let Ok(p) = path.build() {
                                window.paint_path(p, color);
                            }
                        },
                    )
                    .absolute()
                    .top(px(TOP + BOX - 0.5))
                    .left_0()
                    .w(px(W))
                    .h(px(TIP)),
                )
                // Handle: click and drag to move the playhead.
                .child(
                    div()
                        .id("playhead-grip")
                        .absolute()
                        .top(px(TOP))
                        .left_0()
                        .w(px(W))
                        .h(px(BOX))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .bg(color)
                        .cursor_ew_resize()
                        .hover(move |s| s.bg(hover_color))
                        .child(
                            theme::icon(
                                if docked.is_some() {
                                    "flag"
                                } else {
                                    "grip-horizontal"
                                },
                                if docked.is_some() { 11. } else { 12. },
                            )
                            .text_color(glyph),
                        )
                        // Docked: the handle stands in for the flag, so it opens the
                        // marker's popover too.
                        .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                            let at = window.mouse_position() + point(px(0.), px(10.));
                            if let (true, Some((i, _))) = (*hovered, docked) {
                                this.marker_flag_hover(i, true, at, cx);
                            } else if let Some(p) = this.markers.pop
                                && p.over_flag
                            {
                                this.marker_flag_hover(p.index, false, at, cx);
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                // If the head is on a marker (clicking a flag jumps there),
                                // double-click opens that marker's box.
                                if ev.click_count == 2
                                    && let Some(i) = this.marker_at_playhead()
                                {
                                    this.drag = None;
                                    this.open_marker_edit(i, ev.position, window, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                    return;
                                }
                                window.focus(&this.focus, cx);
                                this.markers.pop = None;
                                this.grab_playhead();
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                if let Some(i) = this.marker_at_playhead() {
                                    this.open_marker_edit(i, ev.position, window, cx);
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
                .into_any_element(),
        )
    }

    /// An effect row in the timeline: name, toggle, and the bar of the range where it is active
    /// (the body moves, the edges trim).
    pub(super) fn effect_row(
        &self,
        layer: &Layer,
        index: usize,
        depth: usize,
        view: (f64, f64),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let effect = &layer.effects[index];
        let enabled = effect.enabled;
        let (s0, e0) = self
            .effect_range(&layer.id, index)
            .unwrap_or((0.0, self.duration()));
        let len = self.layer_len(&layer.id).unwrap_or(self.duration());
        let start = layer.start.as_secs_f64();
        let (l, w) = (
            ((start + s0 - view.0) / view.1) as f32,
            ((e0 - s0).max(0.0) / view.1) as f32,
        );
        let whole = s0 <= 0.0 && e0 >= len;
        let range_text = if whole {
            "all".to_string()
        } else {
            format!(
                "{} – {}",
                motioon_model::Time::from_secs_f64(s0).rounded_to_ms(),
                motioon_model::Time::from_secs_f64(e0).rounded_to_ms()
            )
        };
        let grip = |edge: RangeEdge, id: String| {
            let layer_id = layer.id.clone();
            div()
                .id(SharedString::from(id))
                .absolute()
                .top_0()
                .bottom_0()
                .w(px(8.))
                .when(edge == RangeEdge::Start, |d| d.left_0())
                .when(edge == RangeEdge::End, |d| d.right_0())
                .cursor_ew_resize()
                .flex()
                .items_center()
                .justify_center()
                .child(div().w(px(2.)).h(px(8.)).rounded(px(1.)).bg(theme::fg2()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.start_effect_range(layer_id.clone(), index, edge, ev.position);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        };
        let toggle_layer = layer.id.clone();
        let move_layer = layer.id.clone();
        div()
            .flex()
            .h(px(TRACK_H))
            .flex_none()
            .border_b_1()
            .border_color(theme::divider())
            .hover(|s| s.bg(theme::card()))
            .child(
                div()
                    .w(px(NAME_COL))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(40. + depth as f32 * 14.))
                    .pr(px(6.))
                    .border_r_1()
                    .border_color(theme::border())
                    .text_size(px(theme::TEXT_XS))
                    .child(theme::icon("wand-sparkles", 12.).text_color(if enabled {
                        theme::accent_text()
                    } else {
                        theme::faint()
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(if enabled {
                                theme::fg2()
                            } else {
                                theme::faint()
                            })
                            .child(crate::presentation::effect_title(&effect.kind, true)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(theme::muted())
                            .child(theme::mixed(range_text)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("fx-eye-{}-{index}", layer.id)))
                            .flex_none()
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .hover(|s| s.bg(theme::hover()))
                            .child(
                                theme::icon(if enabled { "eye" } else { "eye-off" }, 12.)
                                    .text_color(theme::faint()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selection = Some(toggle_layer.clone());
                                this.set_layer_field(
                                    "Toggle effect",
                                    &format!("effects.{index}.enabled"),
                                    Value::Bool(!enabled),
                                );
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.start_marquee(ev.position, ev.modifiers.shift);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("fx-range-{}-{index}", layer.id)))
                            .absolute()
                            .top(px(5.))
                            .bottom(px(5.))
                            .left(relative(l))
                            .w(relative(w))
                            .rounded(px(5.))
                            .bg(if enabled {
                                theme::accent_bg()
                            } else {
                                theme::card()
                            })
                            .border_1()
                            .border_color(if enabled {
                                theme::accent_bg_strong()
                            } else {
                                theme::border()
                            })
                            .cursor_grab()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    window.focus(&this.focus, cx);
                                    this.start_effect_range(
                                        move_layer.clone(),
                                        index,
                                        RangeEdge::Move,
                                        ev.position,
                                    );
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(grip(RangeEdge::Start, format!("fx-s-{}-{index}", layer.id)))
                            .child(grip(RangeEdge::End, format!("fx-e-{}-{index}", layer.id))),
                    ),
            )
            .into_any_element()
    }

    /// A fade's row under a sound's layer: its name and length, and on the track the fade
    /// as a transition between two diamonds, from silence to full (or back), with its
    /// easing in the middle. The diamond at the full end is the one that is dragged (the
    /// same as the dot on the bar); the easing opens the easing editor on the fade. They
    /// look like keyframes, but they stay with the layer's start and end when it is
    /// trimmed or moved.
    pub(super) fn fade_row(
        &self,
        layer: &Layer,
        depth: usize,
        out: bool,
        view: (f64, f64),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (fade_in, fade_out) = self.layer_fades(layer).unwrap_or((0.0, 0.0));
        let (ease_in, ease_out) = self.layer_fade_eases(layer);
        let len = self.layer_len(&layer.id).unwrap_or(self.duration());
        let (path, fade, ease) = if out {
            ("fade_out", fade_out, ease_out)
        } else {
            ("fade_in", fade_in, ease_in)
        };
        // Layer-local seconds of the silent end and the full end.
        let (silent, full) = if out {
            (len, len - fade_out)
        } else {
            (0.0, fade_in)
        };
        let start = layer.start.as_secs_f64();
        let pos = |t: f64| ((start + t - view.0) / view.1) as f32;
        let on = self
            .segment
            .as_ref()
            .is_some_and(|s| s.layer == layer.id && s.path == path);
        let diamond = |fill: gpui::Rgba, edge: gpui::Rgba| {
            div()
                .absolute()
                .top(px((TRACK_H - 15.) / 2.))
                .ml(px(-7.5))
                .size(px(15.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    theme::icon("diamond-filled", 11.)
                        .absolute()
                        .text_color(fill),
                )
                .child(theme::icon("diamond", 11.).absolute().text_color(edge))
        };
        let mut marks: Vec<AnyElement> = Vec::new();
        if fade > 0.0 {
            let (a, b) = (pos(silent.min(full)), pos(silent.max(full)));
            marks.push(
                div()
                    .absolute()
                    .top(px(TRACK_H / 2. - 0.5))
                    .h(px(1.))
                    .left(relative(a))
                    .w(relative(b - a))
                    .bg(theme::warn())
                    .opacity(0.6)
                    .into_any_element(),
            );
            // The silent end: where the layer starts or ends, not something to drag.
            marks.push(
                diamond(theme::surface(), theme::warn())
                    .left(relative(pos(silent)))
                    .opacity(0.7)
                    .into_any_element(),
            );
            let seg_layer = layer.id.clone();
            marks.push(
                div()
                    .id(SharedString::from(format!("fade-seg-{}-{path}", layer.id)))
                    .absolute()
                    .top(px((TRACK_H - 16.) / 2.))
                    .left(relative((a + b) / 2.))
                    .ml(px(-9.))
                    .w(px(18.))
                    .h(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .bg(if on { theme::warn() } else { theme::surface() })
                    .border_1()
                    .border_color(theme::warn())
                    .child(crate::debug_control::target(format!("fade-seg:{path}")))
                    .child(crate::easing_ui::mini_curve(
                        ease,
                        if on {
                            theme::on_light_fill().into()
                        } else {
                            theme::warn().into()
                        },
                        12.,
                    ))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_segment(seg_layer.clone(), path.to_string(), 0);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        // The full end: dragged to make the fade longer or shorter.
        let drag_layer = layer.id.clone();
        marks.push(
            diamond(theme::warn(), theme::warn())
                .id(SharedString::from(format!("fade-key-{}-{path}", layer.id)))
                .left(relative(pos(full)))
                .cursor_ew_resize()
                .child(crate::debug_control::target(format!("fade-key:{path}")))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.start_fade(drag_layer.clone(), out, ev.position);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .into_any_element(),
        );
        div()
            .flex()
            .h(px(TRACK_H))
            .flex_none()
            .border_b_1()
            .border_color(theme::divider())
            .hover(|s| s.bg(theme::card()))
            .child(
                div()
                    .w(px(NAME_COL))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .pl(px(40. + depth as f32 * 14.))
                    .pr(px(10.))
                    .border_r_1()
                    .border_color(theme::border())
                    .text_size(px(theme::TEXT_XS))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(theme::muted())
                            .child(if out { "Fade out" } else { "Fade in" }),
                    )
                    .child(
                        theme::num(div())
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(theme::fg2())
                            .child(
                                motioon_model::Time::from_secs_f64(fade)
                                    .rounded_to_ms()
                                    .to_string(),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.start_marquee(ev.position, ev.modifiers.shift);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .children(marks),
            )
            .into_any_element()
    }

    /// A property row in the timeline: name, value, ‹ ◇ › and keyframes.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn track_row(
        &self,
        layer: &Layer,
        depth: usize,
        path: &str,
        times: &[Time],
        view: (f64, f64),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let local = self.time() - layer.start;
        let tol = key_tolerance().0;
        let on_key = |t: &Time| (t.0 - local.0).abs() <= tol;
        let at_key = times.iter().any(on_key);
        let shown = inspect::sample_layer_property(layer, path, local)
            .map(|v| track_value(path, &v))
            .unwrap_or_default();
        let pos = |t: Time| (((layer.start + t).as_secs_f64() - view.0) / view.1) as f32;
        let key_id = |what: &str| SharedString::from(format!("kf-{what}-{}-{path}", layer.id));
        let nav = |id: SharedString, icon: &'static str, active: bool| {
            div()
                .id(id)
                .flex_none()
                .size(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .hover(|s| s.bg(theme::hover()))
                .child(theme::icon(icon, 12.).text_color(if active {
                    theme::accent()
                } else {
                    theme::faint()
                }))
        };
        let (id_prev, id_next, id_toggle) = (layer.id.clone(), layer.id.clone(), layer.id.clone());
        let (p_prev, p_next, p_toggle) = (path.to_string(), path.to_string(), path.to_string());

        let mut marks: Vec<AnyElement> = Vec::new();
        // Each transition's easing (the keyframe's `ease` field).
        let eases: Vec<motioon_model::Easing> = inspect::layer_value(layer, path)
            .and_then(|p| p.get("keyframes").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .map(|k| {
                k.get("ease")
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_default()
            })
            .collect();
        let selected_seg = self
            .segment
            .as_ref()
            .filter(|s| s.layer == layer.id && s.path == path)
            .map(|s| s.index);
        // Connecting lines between keyframes.
        for w in times.windows(2) {
            marks.push(
                div()
                    .absolute()
                    .top(px(TRACK_H / 2. - 0.5))
                    .h(px(1.))
                    .left(relative(pos(w[0])))
                    .w(relative(pos(w[1]) - pos(w[0])))
                    .bg(theme::accent())
                    .opacity(0.5)
                    .into_any_element(),
            );
        }
        // Transition chips: clicking opens the easing editor in the inspector.
        for (i, w) in times.windows(2).enumerate() {
            let ease = eases.get(i).cloned().unwrap_or_default();
            let on = selected_seg == Some(i);
            let (seg_layer, seg_path) = (layer.id.clone(), path.to_string());
            marks.push(
                div()
                    .id(SharedString::from(format!("seg-{}-{path}-{i}", layer.id)))
                    .child(crate::debug_control::target(format!(
                        "segment:{}:{path}:{i}",
                        layer.id
                    )))
                    .absolute()
                    .top(px((TRACK_H - 16.) / 2.))
                    .left(relative((pos(w[0]) + pos(w[1])) / 2.))
                    .ml(px(-9.))
                    .w(px(18.))
                    .h(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .bg(if on {
                        theme::accent()
                    } else {
                        theme::surface()
                    })
                    .border_1()
                    .border_color(theme::accent())
                    .child(crate::easing_ui::mini_curve(
                        ease,
                        if on {
                            theme::fg().into()
                        } else {
                            theme::accent().into()
                        },
                        12.,
                    ))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_segment(seg_layer.clone(), seg_path.clone(), i);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        for (i, t) in times.iter().enumerate() {
            let key = KeyRef {
                layer: layer.id.clone(),
                path: path.to_string(),
                t: *t,
            };
            let selected = self.selected_keys.contains(&key);
            let filled = on_key(t);
            // Selected: filled blue with a white border; at the playhead: filled blue; others: hollow.
            let (fill, edge) = match (selected, filled) {
                (true, _) => (theme::accent(), theme::fg()),
                (false, true) => (theme::accent(), theme::accent()),
                (false, false) => (theme::surface(), theme::accent()),
            };
            marks.push(
                div()
                    .id(SharedString::from(format!("key-{}-{path}-{i}", layer.id)))
                    .absolute()
                    .top(px((TRACK_H - 15.) / 2.))
                    .left(relative(pos(*t)))
                    .ml(px(-7.5))
                    .size(px(15.))
                    .child(crate::debug_control::target(format!(
                        "key:{}:{path}:{i}",
                        layer.id
                    )))
                    .flex()
                    .items_center()
                    .justify_center()
                    // The line should not show through the diamond.
                    .child(
                        theme::icon("diamond-filled", 11.)
                            .absolute()
                            .text_color(fill),
                    )
                    .child(theme::icon("diamond", 11.).absolute().text_color(edge))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.press_key(key.clone(), ev.modifiers.shift, ev.position);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            );
        }

        let rows_cell = self.timeline_view.track_rows.clone();
        let (row_layer, row_path) = (layer.id.clone(), path.to_string());
        div()
            .relative()
            .child(
                canvas(
                    move |b, _, _| {
                        rows_cell
                            .borrow_mut()
                            .push((row_layer.clone(), row_path.clone(), b))
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .flex()
            .h(px(TRACK_H))
            .flex_none()
            .border_b_1()
            .border_color(theme::divider())
            .hover(|s| s.bg(theme::card()))
            .child(
                div()
                    .w(px(NAME_COL))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .pl(px(40. + depth as f32 * 14.))
                    .pr(px(6.))
                    .border_r_1()
                    .border_color(theme::border())
                    .text_size(px(theme::TEXT_XS))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(theme::muted())
                            .child(
                                // Only the parameter name below the effect header.
                                match path
                                    .strip_prefix("effects.")
                                    .and_then(|r| r.split_once('.'))
                                {
                                    Some((_, param)) => param.to_string(),
                                    None => track_label(layer, path),
                                },
                            ),
                    )
                    .child(
                        theme::num(div())
                            .flex_none()
                            .mr(px(4.))
                            .text_size(px(11.))
                            .text_color(theme::fg2())
                            .child(shown),
                    )
                    .child(
                        nav(key_id("prev"), "chevron-left", false).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.jump_keyframe(&id_prev, &p_prev, -1);
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        nav(
                            key_id("toggle"),
                            if at_key { "diamond-filled" } else { "diamond" },
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_keyframe(&id_toggle, &p_toggle);
                            cx.notify();
                        })),
                    )
                    .child(
                        nav(key_id("next"), "chevron-right", false).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.jump_keyframe(&id_next, &p_next, 1);
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            // Marquee selection; a click clears the keyframe selection (without
                            // ⇧) and moves the playhead.
                            window.focus(&this.focus, cx);
                            this.start_marquee(ev.position, ev.modifiers.shift);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .children(marks),
            )
            .into_any_element()
    }

    /// Inside of a media layer bar: waveform for audio, repeated thumbnail for images,
    /// frame strip for video (with a waveform below if it has audio). `bar` is the bar's
    /// (left, width) in pixels within the track, `track_w` the track width, `inner_h` the
    /// content height.
    ///
    /// Thumbnails are placed only for the visible part of the bar, at their real positions
    /// in the bar: when zoomed in the bar can be much longer than the screen.
    pub(super) fn layer_media_strip(
        &self,
        layer: &Layer,
        visible: f64,
        bar: (f32, f32),
        track_w: f32,
        inner_h: f32,
    ) -> Option<AnyElement> {
        let (bar_left, bar_px) = bar;
        // Waveform only for the visible part of the bar, one bar per ~3 pixels.
        let x0 = (-bar_left).max(0.0);
        let x1 = (track_w - bar_left).min(bar_px);
        let wave = || {
            if x1 <= x0 || bar_px <= 0.0 {
                return None;
            }
            let from = x0 as f64 / bar_px as f64 * visible;
            let to = x1 as f64 / bar_px as f64 * visible;
            let bars = (((x1 - x0) / 3.0).round() as usize).clamp(1, 1200);
            let mut peaks = self.layer_waveform(layer, from, to, bars)?;
            // The fades show in the waveform: it rises at the start and falls at the end.
            if let Some((fade_in, fade_out)) = self.layer_fades(layer).filter(|f| *f != (0.0, 0.0))
            {
                let span = (to - from) / peaks.len().max(1) as f64;
                let (ease_in, ease_out) = self.layer_fade_eases(layer);
                for (j, p) in peaks.iter_mut().enumerate() {
                    let at = from + (j as f64 + 0.5) * span;
                    *p *= motioon_model::fade_gain(
                        at, visible, fade_in, fade_out, &ease_in, &ease_out,
                    ) as f32;
                }
            }
            Some(peaks)
        };
        let wave_el = |peaks: Vec<f32>| {
            div().size_full().relative().child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(x0))
                    .w(px(x1 - x0))
                    .flex()
                    .items_center()
                    .gap(px(1.))
                    .children(peaks.into_iter().map(|p| {
                        div()
                            .flex_1()
                            .h(relative(p.max(0.04)))
                            .bg(theme::keyframe())
                            .opacity(0.7)
                    })),
            )
        };
        // Thumbnails are decoded at twice the screen pixel height (Retina).
        let thumb_px = (inner_h * 2.0).round() as u32;
        let tiles =
            |tile_h: f32, aspect: f32, frame: &dyn Fn(usize, f32) -> Option<Arc<RenderImage>>| {
                let tile_w = (tile_h * aspect).max(8.0);
                let total = (bar_px / tile_w).ceil().max(1.0) as usize;
                // Visible range: tiles that fall within [0, track_w] of the track.
                let first = ((-bar_left / tile_w).floor().max(0.0) as usize).min(total);
                let last = (((track_w - bar_left) / tile_w).ceil().max(0.0) as usize).min(total);
                div()
                    .w_full()
                    .h(px(tile_h))
                    .relative()
                    .overflow_hidden()
                    .children((first..last).map(|i| {
                        let cell = div()
                            .absolute()
                            .top_0()
                            .left(px(i as f32 * tile_w))
                            .w(px(tile_w))
                            .h_full();
                        match frame(i, tile_w) {
                            Some(image) => cell
                                .child(img(image).size_full().object_fit(gpui::ObjectFit::Cover)),
                            None => cell,
                        }
                    }))
            };
        // A precomp shows what is inside it: a thin bar for each of its layers (in a few
        // lanes), where they play in its time (its speed and loop applied).
        if let LayerKind::Precomp(p) = &layer.kind {
            let child = self.project.composition(&p.comp)?;
            let speed = p.rate().max(0.01);
            let length = child.duration.as_secs_f64() / speed;
            let shown: Vec<&Layer> = child.layers.iter().filter(|l| !l.hidden).collect();
            if shown.is_empty() || length <= 0.0 || visible <= 0.0 {
                return None;
            }
            let lanes = shown.len().min(5);
            let lane_h = (inner_h / lanes as f32).max(2.0);
            let repeats = if p.looping {
                (visible / length).ceil() as usize
            } else {
                1
            };
            let x = |t: f64| bar_px * (t / visible) as f32;
            let mut bars = Vec::new();
            for r in 0..repeats.min(200) {
                let base = r as f64 * length;
                for (i, l) in shown.iter().enumerate() {
                    let a = base + l.start.as_secs_f64() / speed;
                    let b = base + l.visible_span(child.duration).1.as_secs_f64() / speed;
                    let (a, b) = (a.min(visible), b.min(visible).min(base + length));
                    if b <= a {
                        continue;
                    }
                    bars.push(
                        div()
                            .absolute()
                            .left(px(x(a)))
                            .w(px((x(b) - x(a)).max(2.0)))
                            .top(px((i % lanes) as f32 * lane_h + 1.0))
                            .h(px((lane_h - 2.0).max(1.0)))
                            .rounded(px(1.))
                            .bg(theme::keyframe())
                            .opacity(0.45),
                    );
                }
                // Where it starts again.
                if r > 0 {
                    bars.push(
                        div()
                            .absolute()
                            .left(px(x(base)))
                            .top_0()
                            .bottom_0()
                            .w(px(1.))
                            .bg(theme::fg())
                            .opacity(0.5),
                    );
                }
            }
            return Some(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .child(crate::debug_control::target(format!(
                        "precomp-strip:{}",
                        layer.id
                    )))
                    .children(bars)
                    .into_any_element(),
            );
        }
        let bundle = self.bundle.as_ref()?;
        match &layer.kind {
            LayerKind::Audio(_) => wave().map(|w| wave_el(w).into_any_element()),
            LayerKind::Image(i) => {
                let a = self.project.asset(&i.asset)?;
                let aspect = a.width.max(1) as f32 / a.height.max(1) as f32;
                let path = bundle.join(&a.path);
                let thumb = self.thumbs.image(path, thumb_px);
                Some(
                    tiles(inner_h, aspect, &|_, _| thumb.clone())
                        .opacity(0.9)
                        .into_any_element(),
                )
            }
            LayerKind::Video(v) => {
                let a = self.project.asset(&v.asset)?;
                let aspect = a.width.max(1) as f32 / a.height.max(1) as f32;
                let path = bundle.join(&a.path);
                let clip = layer.clip()?;
                // If its audio is off (e.g. moved to a separate layer), no waveform is shown.
                let muted = v.volume == motioon_model::Property::Static(0.0);
                let wave = if a.has_sound() && !muted {
                    wave()
                } else {
                    None
                };
                // If it has audio, the strip is on top and the waveform below.
                let strip_h = if wave.is_some() {
                    (inner_h * 0.62).round()
                } else {
                    inner_h
                };
                let trim = clip.trim_in.as_secs_f64();
                let speed = clip.speed_map(visible);
                let frame = |i: usize, tile_w: f32| {
                    let local = (i as f64 + 0.5) * tile_w as f64 / bar_px.max(1.0) as f64 * visible;
                    let src = clip.picture_time(trim + speed.source(local), a);
                    // Round to a quarter second: the same frames are reused while zooming.
                    let src = (src * 4.0).round() / 4.0;
                    self.thumbs.video_frame(path.clone(), src, thumb_px)
                };
                Some(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .child(tiles(strip_h, aspect, &frame).opacity(0.9))
                        .when_some(wave, |d, w| {
                            d.child(div().flex_1().min_h_0().child(wave_el(w)))
                        })
                        .into_any_element(),
                )
            }
            _ => None,
        }
    }

    /// Waveform for an audio/video layer bar (0..1 peak values; trim and loop applied).
    /// `bars` peak values for the layer-local `[from, to)` range (each bar is the maximum of
    /// the range it covers).
    pub(super) fn layer_waveform(
        &self,
        layer: &Layer,
        from: f64,
        to: f64,
        bars: usize,
    ) -> Option<Vec<f32>> {
        let clip = layer.clip()?;
        let (trim, looping) = (clip.trim_in, clip.looping);
        let speed = clip.speed_map(to.max(0.0));
        let a = self.project.asset(clip.asset)?;
        if !a.has_sound() {
            return None;
        }
        let peaks = self.waveforms.get(self.bundle.as_ref()?.join(&a.path))?;
        let rate = crate::player::WAVE_RATE;
        let len = peaks.len() as f64 / rate;
        let bars = bars.max(1);
        let span = (to - from).max(0.0) / bars as f64;
        let at = |t: f64| {
            let mut t = trim.as_secs_f64() + speed.source(t);
            if looping && len > 0.0 {
                t = t.rem_euclid(len);
            }
            (t * rate).max(0.0) as usize
        };
        Some(
            (0..bars)
                .map(|j| {
                    let a = at(from + j as f64 * span);
                    let b = at(from + (j as f64 + 1.0) * span).max(a + 1);
                    // When looping, b < a is possible at the wrap point: only a for that bar.
                    let b = if b < a { a + 1 } else { b };
                    peaks
                        .get(a..b.min(peaks.len()))
                        .and_then(|s| s.iter().copied().reduce(f32::max))
                        .unwrap_or(0.0)
                })
                .collect(),
        )
    }
}

/// The height of a layer's own row, without the rows of its properties.
fn own_row_height(layer: &Layer) -> f32 {
    let is_media = matches!(
        layer.kind,
        LayerKind::Audio(_) | LayerKind::Image(_) | LayerKind::Video(_)
    );
    if is_media { MEDIA_ROW_H } else { ROW_H }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_dots_are_in_the_corners_and_never_on_top_of_each_other() {
        let near = |got: (f32, f32), want: (f32, f32)| {
            assert!(
                (got.0 - want.0).abs() < 0.01 && (got.1 - want.1).abs() < 0.01,
                "{got:?} is not {want:?}"
            );
        };
        // No fades: the top corners of a 300 px bar.
        near(
            fade_dots(300.0, 3.0, 0.0, 0.0),
            (FADE_INSET, 300.0 - FADE_INSET),
        );
        // A second each of three: a third of the way in from each side.
        near(fade_dots(300.0, 3.0, 1.0, 1.0), (100.0, 200.0));
        // The fade in fills the bar: its dot stops beside the other one.
        near(
            fade_dots(300.0, 3.0, 3.0, 0.0),
            (300.0 - FADE_INSET - 12.0, 300.0 - FADE_INSET),
        );
        // The two meet in the middle: side by side around that point.
        near(fade_dots(300.0, 3.0, 1.5, 1.5), (144.0, 156.0));
        // A bar too short for both: still in order, inside the bar.
        let (a, b) = fade_dots(16.0, 3.0, 0.0, 0.0);
        assert!(0.0 <= a && a <= b && b <= 16.0, "{a} {b}");
    }
}
