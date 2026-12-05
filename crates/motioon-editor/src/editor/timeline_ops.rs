//! Timeline state and edits: view (zoom, pan, fit), scrubbing and snapping, layer timing drags, keyframes, easing segments and effect ranges.

use super::*;

impl Editor {
    /// Starts dragging from the playhead's handle (the head does not jump).
    pub fn grab_playhead(&mut self) {
        self.playing = false;
        self.drag = Some(Drag::Scrub);
    }

    pub fn start_scrub(&mut self, pos: Point<Pixels>) {
        self.canvas_keys = false;
        self.drag = Some(Drag::Scrub);
        self.scrub_to(pos.x);
    }

    /// Visible range on the timeline: (first second, length).
    pub fn view(&self) -> (f64, f64) {
        let span = self.tl_span();
        let len = span / self.timeline_view.zoom.max(1.0);
        (
            self.timeline_view.start.clamp(0.0, (span - len).max(0.0)),
            len,
        )
    }

    /// The length the timeline shows when it is not zoomed: the composition and a little
    /// room after its end, where the end can be dragged to make it longer.
    pub fn tl_span(&self) -> f64 {
        self.timeline_view
            .span_hold
            .unwrap_or_else(|| self.duration() * (1.0 + TIMELINE_TAIL))
    }

    /// Drawing window: the visible range widened by `TRACK_PAD` pixels on both sides,
    /// so keyframes on the first and last frame are not clipped at the edge of the track area.
    /// Used everywhere time is converted to pixels (and back).
    pub fn display_view(&self) -> (f64, f64) {
        let (v0, len) = self.view();
        let w = self
            .track_bounds
            .get()
            .map_or(800.0, |b| f32::from(b.size.width) as f64);
        let pad = TRACK_PAD;
        if w <= pad * 2.0 + 1.0 {
            return (v0, len);
        }
        let per_px = len / (w - 2.0 * pad);
        (v0 - pad * per_px, len + 2.0 * pad * per_px)
    }

    /// Maximum zoom: the visible range is at least 10 frames.
    pub(super) fn max_zoom(&self) -> f64 {
        (self.tl_span() / (FRAME * 10.0)).max(1.0)
    }

    /// Zooms the timeline by `factor`; the moment at the `anchor` point (0–1) stays in place.
    pub fn zoom_timeline(&mut self, factor: f64, anchor: f64) {
        let (v0, len) = self.view();
        let at = v0 + anchor.clamp(0.0, 1.0) * len;
        self.timeline_view.zoom = (self.timeline_view.zoom * factor).clamp(1.0, self.max_zoom());
        let new_len = self.tl_span() / self.timeline_view.zoom;
        self.timeline_view.start =
            (at - anchor * new_len).clamp(0.0, (self.tl_span() - new_len).max(0.0));
    }

    /// Scrolls the timeline by `secs` seconds (by hand: stops following the playhead).
    pub fn pan_timeline(&mut self, secs: f64) {
        self.stop_zoom_anim();
        if self.playing {
            self.timeline_view.follow_paused = true;
        }
        let (v0, len) = self.view();
        self.timeline_view.start = (v0 + secs).clamp(0.0, (self.tl_span() - len).max(0.0));
    }

    /// Position of the zoom slider (0–1): logarithmic, 0 = everything visible.
    pub fn zoom_fraction(&self) -> f64 {
        let max = self.max_zoom();
        if max <= 1.0 {
            return 0.0;
        }
        (self.timeline_view.zoom.max(1.0).ln() / max.ln()).clamp(0.0, 1.0)
    }

    /// Zooms to `frac` of the way along the zoom slider; the playhead stays in place if visible.
    pub fn zoom_to_fraction(&mut self, frac: f64) {
        let frac = frac.clamp(0.0, 1.0);
        let target = self.max_zoom().max(1.0).powf(frac);
        let (v0, len) = self.view();
        let anchor = ((self.t - v0) / len).clamp(0.0, 1.0);
        self.stop_zoom_anim();
        self.zoom_timeline(target / self.timeline_view.zoom.max(1.0), anchor);
    }

    /// Resets zoom (the whole composition is visible).
    pub fn fit_timeline(&mut self) {
        self.timeline_view.zoom = 1.0;
        self.timeline_view.start = 0.0;
    }

    pub(super) fn scrub_to(&mut self, x: Pixels) {
        if let Some(b) = self.track_bounds.get() {
            let frac = (f32::from(x - b.origin.x) / f32::from(b.size.width)).clamp(0.0, 1.0) as f64;
            let (v0, len) = self.display_view();
            let t = (v0 + frac * len).max(0.0);
            // If a keyframe or layer boundary is nearby (6 px), snap exactly to it: some
            // keyframes are not on frame boundaries (e.g. 4.65 s), rounding to a frame would miss them.
            let px_per_sec = f32::from(b.size.width) as f64 / len;
            let snap = self
                .snap_times()
                .into_iter()
                .map(|k| (k, ((k - t) * px_per_sec).abs()))
                .filter(|(_, d)| *d < 6.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(k, _)| k);
            self.t = match snap {
                Some(k) => k,
                None => snap_frame(t),
            };
            self.t = self.t.clamp(0.0, self.duration());
        }
    }

    /// Moments the playhead snaps to (composition seconds): all keyframes and the
    /// start/end of layers.
    pub(super) fn snap_times(&self) -> Vec<f64> {
        let Some(comp) = self.open_comp(&self.project) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for l in &comp.layers {
            let start = l.start.as_secs_f64();
            out.push(start);
            out.extend(l.fixed_end().map(Time::as_secs_f64));
            out.extend(
                inspect::keyframe_times(l)
                    .into_iter()
                    .map(|k| start + k.as_secs_f64()),
            );
        }
        out
    }

    /// The saved beats of a layer, or with none given of the selected one if it has any, else
    /// of every layer of the open composition (composition seconds).
    pub(crate) fn saved_beats(&self, layer: Option<&LayerId>) -> Vec<f64> {
        let own = layer
            .map(|id| motioon_model::layer_ops::beat_times(&self.project, id))
            .unwrap_or_default();
        if !own.is_empty() {
            return own;
        }
        let Some(comp) = self.open_comp(&self.project) else {
            return Vec::new();
        };
        comp.layers
            .iter()
            .flat_map(|l| motioon_model::layer_ops::beat_times(&self.project, &l.id))
            .collect()
    }

    /// Magnet targets (composition seconds): the composition's start and end, the
    /// playhead, markers, rhythm beats and the ends of layers other than `exclude`.
    pub(super) fn magnet_targets(&self, exclude: &[LayerId]) -> Vec<f64> {
        let Some(comp) = self.open_comp(&self.project) else {
            return Vec::new();
        };
        let mut out = vec![0.0, comp.duration.as_secs_f64(), self.t];
        out.extend(comp.markers.iter().map(|m| m.time.as_secs_f64()));
        out.extend(self.saved_beats(None));
        for l in comp.layers.iter().filter(|l| !exclude.contains(&l.id)) {
            out.push(l.start.as_secs_f64());
            out.extend(l.fixed_end().map(Time::as_secs_f64));
        }
        out
    }

    /// Among the dragged moments (e.g. a layer's start and end), finds one within 6 px on
    /// screen of a target: (shift to add, target moment). `None` if the magnet is off.
    pub fn magnet(&self, times: &[f64], exclude: &[LayerId]) -> Option<(f64, f64)> {
        if !self.snapping {
            return None;
        }
        self.magnet_among(times, &self.magnet_targets(exclude))
    }

    /// The nearest of `targets` within 6 px on screen of one of the dragged `times`.
    pub(super) fn magnet_among(&self, times: &[f64], targets: &[f64]) -> Option<(f64, f64)> {
        let b = self.track_bounds.get()?;
        let px_per_sec = f32::from(b.size.width) as f64 / self.display_view().1;
        times
            .iter()
            .flat_map(|&t| targets.iter().map(move |&k| (k - t, k)))
            .filter(|(d, _)| (d * px_per_sec).abs() < 6.0)
            .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
    }

    pub fn toggle_snapping(&mut self) {
        self.snapping = !self.snapping;
        crate::editor_state::write(&self.project_path, "snapping", json!(self.snapping));
        // One toast however often it is flipped, as with scrubbing.
        self.notify_switch(
            "snapping",
            if self.snapping {
                "Snapping on"
            } else {
                "Snapping off"
            },
        );
    }

    pub fn toggle_scrubbing(&mut self) {
        self.scrubbing = !self.scrubbing;
        if !self.scrubbing {
            self.end_hover_scrub();
        }
        crate::editor::save_scrubbing(&self.project_path, self.scrubbing);
        self.notify_switch(
            "scrubbing",
            if self.scrubbing {
                "Scrubbing on"
            } else {
                "Scrubbing off"
            },
        );
    }

    /// The pointer moved over the timeline with no button down: with scrubbing on, the
    /// frame under the pointer is shown (the playhead stays where it was and a thin line
    /// follows the pointer). `true` if the time changed.
    pub fn hover_scrub_to(&mut self, pos: Point<Pixels>) -> bool {
        let busy = self.playing
            || self.drag.is_some()
            || self.path_drag.is_some()
            || self.width_drag.is_some()
            || self.pen.is_some();
        if !self.scrubbing || busy {
            // Playing or dragging from the moment shown keeps it: nothing to go back to.
            self.hover_scrub = None;
            return false;
        }
        let (Some(track), Some(root)) = (self.track_bounds.get(), self.timeline_bounds.get())
        else {
            return false;
        };
        // The track side, from the ruler down: the layer names do not scrub.
        let over = pos.x >= track.left()
            && pos.x <= track.right()
            && pos.y >= track.top()
            && pos.y <= root.bottom();
        if !over {
            return false;
        }
        self.hover_scrub_seen = true;
        let home = self.playhead_time();
        let before = self.t;
        self.scrub_to(pos.x);
        self.hover_scrub = Some((home, self.t));
        self.t != before
    }

    /// The pointer left the timeline (or pressed a button): the playhead's own moment is
    /// shown again. `true` if a scrub was ended.
    pub fn end_hover_scrub(&mut self) -> bool {
        let Some((home, shown)) = self.hover_scrub.take() else {
            return false;
        };
        // A step, a marker jump or an agent moved the time meanwhile: that is kept.
        if self.t == shown {
            self.t = home;
        }
        true
    }

    /// Where the playhead is: the current time, or while the pointer is scrubbing, the
    /// moment it will go back to.
    pub fn playhead_time(&self) -> f64 {
        match self.hover_scrub {
            Some((home, shown)) if shown == self.t => home,
            _ => self.t,
        }
    }

    /// Grabbed by the composition's end on the ruler: the duration follows the pointer
    /// (preview; one undo step on release).
    pub fn start_comp_end(&mut self, pos: Point<Pixels>) {
        let Some(comp) = self.open_comp(&self.base) else {
            return;
        };
        self.timeline_view.span_hold = Some(self.tl_span());
        self.drag = Some(Drag::CompEnd {
            start_x: pos.x,
            orig: comp.duration.as_secs_f64(),
            pending: None,
        });
    }

    /// While the end is dragged: a new duration, snapped to the ends of layers, markers and
    /// the playhead (or to the frame), never shorter than a tenth of a second.
    pub(super) fn comp_end_move(&mut self, pos: Point<Pixels>) {
        let Some(Drag::CompEnd { start_x, orig, .. }) = &self.drag else {
            return;
        };
        let (Some(b), Some(comp)) = (self.track_bounds.get(), self.open_comp(&self.base)) else {
            return;
        };
        let width = f32::from(b.size.width) as f64;
        let raw = orig + f32::from(pos.x - *start_x) as f64 / width * self.display_view().1;
        // Not the end itself (the preview has already moved it) nor the start.
        let mut targets = self.magnet_targets(&[]);
        targets.drain(..2);
        let magnet = if self.snapping {
            self.magnet_among(&[raw], &targets)
        } else {
            None
        };
        let at = match magnet {
            Some((_, k)) => k,
            None => snap_frame(raw),
        }
        .max(MIN_DURATION);
        self.snap_guide = magnet.map(|(_, k)| k);
        let cmd = comp_duration_cmd(comp.id.clone(), at);
        if let Some(cmds) = self.preview([cmd])
            && let Some(Drag::CompEnd { pending, .. }) = self.drag.as_mut()
        {
            *pending = cmds.into_iter().next();
        }
    }

    /// Grabbed by the layer's edge: trims or extends while dragging (preview; a single undo
    /// step on release). Applies to all formats.
    pub fn start_layer_edge(&mut self, id: LayerId, edge: RangeEdge, pos: Point<Pixels>) {
        let Some((comp, i)) = self.base.find_layer(&id) else {
            return;
        };
        let l = &comp.layers[i];
        let orig = match edge {
            RangeEdge::End => l.end(comp.duration),
            _ => l.start,
        }
        .as_secs_f64();
        self.selection = Some(id.clone());
        self.drag = Some(Drag::LayerEdge {
            layer: id,
            edge,
            start_x: pos.x,
            orig,
            project: Box::new(self.base.clone()),
            pending: None,
        });
    }

    pub fn start_layer_time(&mut self, id: LayerId, pos: Point<Pixels>) {
        if self.project.find_layer(&id).is_none() {
            return;
        }
        // If it is part of a multi-selection they all shift together; otherwise only it is selected.
        if self.is_selected(&id) {
            self.focus_in_selection(&id);
        } else {
            self.select_only(id.clone());
        }
        let ids = motioon_model::layer_ops::top_level(&self.project, &self.selected_layers());
        let layers = ids
            .into_iter()
            .filter_map(|l| {
                let (comp, i) = self.project.find_layer(&l)?;
                let layer = &comp.layers[i];
                Some((l, layer.start, layer.duration))
            })
            .collect();
        self.drag = Some(Drag::LayerTime {
            start_x: pos.x,
            layers,
            pending: None,
        });
    }

    /// Adds a keyframe to the `path` property at the playhead, or removes it if one exists.
    /// If the property becomes animated for the first time, the layer's rows are expanded.
    pub fn toggle_keyframe(&mut self, id: &LayerId, path: &str) {
        let Some((comp, i)) = self.project.find_layer(id) else {
            return;
        };
        let layer = &comp.layers[i];
        let Some(local) = self.layer_local(id) else {
            return;
        };
        let Some(base) = inspect::layer_value(layer, path) else {
            return;
        };
        if base.get("var").is_some() {
            self.notify_warning("This value is bound to a variable; can't add keyframes.");
            return;
        }
        let current = match inspect::sample_layer_property(layer, path, local) {
            Ok(v) => v,
            Err(e) => {
                self.notify_error(e);
                return;
            }
        };
        let was_animated = base.get("keyframes").is_some();
        let value = inspect::toggle_keyframe(&base, local, current, key_tolerance());
        let adding = value.get("keyframes").is_some_and(|k| {
            k.as_array().map_or(0, Vec::len) > inspect::property_key_times(&base).len()
        });
        let label = if adding {
            "Add keyframe"
        } else {
            "Delete keyframe"
        };
        if self.run(label, [Edit::set(id, path, value)]) && !was_animated {
            self.expanded.insert(id.clone());
        }
    }

    /// Moves the playhead to the previous (`dir < 0`) or next keyframe of the `path` property.
    pub fn jump_keyframe(&mut self, id: &LayerId, path: &str, dir: i32) {
        let Some((comp, i)) = self.project.find_layer(id) else {
            return;
        };
        let layer = &comp.layers[i];
        let Some(local) = self.layer_local(id) else {
            return;
        };
        let times = inspect::layer_value(layer, path)
            .map(|p| inspect::property_key_times(&p))
            .unwrap_or_default();
        let tol = key_tolerance().0;
        let target = if dir < 0 {
            times.iter().rev().find(|t| t.0 < local.0 - tol)
        } else {
            times.iter().find(|t| t.0 > local.0 + tol)
        };
        if let Some(t) = target {
            self.playing = false;
            self.t = (layer.start + *t).as_secs_f64().clamp(0.0, self.duration());
        }
    }

    /// Selects a transition: the layer is selected, the easing editor opens in the Inspector.
    pub fn select_segment(&mut self, layer: LayerId, path: String, index: usize) {
        self.selection = Some(layer.clone());
        self.right_tab = RightTab::Inspector;
        // The easing editor takes the Inspector's top: scrolled down for another layer's
        // values, its preset menu was hidden under the layer's header.
        if self
            .segment
            .as_ref()
            .is_none_or(|s| s.layer != layer || s.path != path || s.index != index)
        {
            self.inspector_scroll
                .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        }
        self.segment = Some(Segment { layer, path, index });
    }

    /// The selected transition's easing and times; `None` if the transition no longer exists.
    pub fn segment_info(&self) -> Option<SegmentInfo> {
        let seg = self.segment.as_ref()?;
        if path::info(&seg.path).unit == Unit::Seconds {
            return self.fade_segment(&seg.layer, &seg.path);
        }
        let (comp, i) = self.project.find_layer(&seg.layer)?;
        let prop = inspect::layer_value(&comp.layers[i], &seg.path)?;
        let keys = prop.get("keyframes")?.as_array()?;
        let times = inspect::property_key_times(&prop);
        let ease = keys
            .get(seg.index)?
            .get("ease")
            .and_then(Value::as_str)
            .and_then(|s| s.parse().ok())
            .unwrap_or_default();
        Some(SegmentInfo {
            ease,
            from: *times.get(seg.index)?,
            to: *times.get(seg.index + 1)?,
        })
    }

    /// The edit that changes the selected transition's easing.
    pub(super) fn segment_ease_edit(&self, ease: &Easing) -> Option<Edit> {
        let seg = self.segment.as_ref()?;
        // A fade: its easing is a value of its own (`fade_in_ease`, `fade_out_ease`).
        if path::info(&seg.path).unit == Unit::Seconds {
            return Some(Edit::set(
                &seg.layer,
                format!("{}_ease", seg.path),
                json!(ease.to_string()),
            ));
        }
        let (comp, i) = self.project.find_layer(&seg.layer)?;
        let mut prop = inspect::layer_value(&comp.layers[i], &seg.path)?;
        let key = prop
            .get_mut("keyframes")?
            .get_mut(seg.index)?
            .as_object_mut()?;
        if *ease == Easing::Linear {
            key.remove("ease");
        } else {
            key.insert("ease".into(), json!(ease.to_string()));
        }
        Some(Edit::set(&seg.layer, &seg.path, prop))
    }

    /// Changes the selected transition's easing as a single undo step.
    pub fn set_segment_ease(&mut self, ease: Easing) {
        let Some(edit) = self.segment_ease_edit(&ease) else {
            return;
        };
        self.run("Easing", [edit]);
    }

    /// Starts a drag if a handle in the curve area was pressed (bezier: two handles,
    /// spring: the peak). Nothing happens if not within 14 px of a handle.
    pub fn start_ease_handle(&mut self, pos: Point<Pixels>) {
        let (Some(info), Some(plot)) = (self.segment_info(), self.ease.plot.get()) else {
            return;
        };
        let sq = plot.square;
        let at = |x: f64, y: f64| {
            (
                f32::from(sq.origin.x) as f64 + x * f32::from(sq.size.width) as f64,
                f32::from(sq.origin.y) as f64 + (1.0 - y) * f32::from(sq.size.height) as f64,
            )
        };
        let (mx, my) = (f32::from(pos.x) as f64, f32::from(pos.y) as f64);
        let dist = |(x, y): (f64, f64)| ((x - mx).powi(2) + (y - my).powi(2)).sqrt();
        const HIT: f64 = 14.0;
        let range = crate::easing_ui::plot_range(&info.ease);
        match info.ease {
            Easing::CubicBezier(_) | Easing::Preset(_) | Easing::Linear => {
                let start = crate::easing_ui::bezier_of(&info.ease).expect("curve");
                let (d0, d1) = (dist(at(start[0], start[1])), dist(at(start[2], start[3])));
                if d0.min(d1) > HIT {
                    return;
                }
                self.ease.frozen = Some(range);
                self.drag = Some(Drag::EaseHandle {
                    handle: if d0 <= d1 { 0 } else { 1 },
                    start,
                    start_mouse: pos,
                    unit: None,
                    pending: None,
                });
            }
            Easing::Spring { .. } => {
                let (u, v) = crate::easing_ui::spring_peak(&info.ease);
                if dist(at(u, v)) > HIT {
                    return;
                }
                self.ease.frozen = Some(range);
                self.drag = Some(Drag::EaseBounce {
                    start_y: pos.y,
                    start: crate::easing_ui::spring_bounce(&info.ease).unwrap_or(0.0),
                    pending: None,
                });
            }
            Easing::Hold => {}
        }
    }

    /// Double click in the value graph: on a keyframe removes it (two always stay), elsewhere
    /// adds one at that time with the value the curve has there.
    pub fn toggle_value_point(&mut self, pos: Point<Pixels>) {
        let Some(plot) = self.ease.value_plot.borrow().clone() else {
            return;
        };
        let Some(seg) = self.segment.clone() else {
            return;
        };
        let Some((comp, i)) = self.project.find_layer(&seg.layer) else {
            return;
        };
        let layer = &comp.layers[i];
        let Some(property) = inspect::layer_value(layer, &seg.path) else {
            return;
        };
        let times = inspect::property_key_times(&property);
        let near = |p: &Point<Pixels>| {
            let (dx, dy) = (f32::from(p.x - pos.x), f32::from(p.y - pos.y));
            (dx * dx + dy * dy).sqrt() <= 12.0
        };
        let on_key = plot
            .points
            .iter()
            .find(|(_, _, p)| near(p))
            .map(|(k, _, _)| *k);
        let (label, changed) = match on_key {
            Some(key) => {
                if times.len() <= 2 {
                    self.notify_warning("An animation needs two keyframes");
                    return;
                }
                let Some(at) = times.get(key) else {
                    return;
                };
                (
                    "Remove keyframe",
                    inspect::remove_keyframes(&property, &[*at], key_tolerance()),
                )
            }
            None => {
                let seconds = plot.left.1 + f32::from(pos.x - plot.left.0) as f64 * plot.per_px.1;
                let (Some(first), Some(last)) = (times.first(), times.last()) else {
                    return;
                };
                let at = Time::from_secs_f64(motioon_model::round_to(seconds, 2));
                // Between the first and the last keyframe: that is where the curve is.
                if at <= *first || at >= *last {
                    return;
                }
                let Ok(value) = inspect::sample_layer_property(layer, &seg.path, at) else {
                    return;
                };
                (
                    "Add keyframe",
                    inspect::toggle_keyframe(&property, at, value, key_tolerance()),
                )
            }
        };
        // The selected transition stays one that exists.
        let count = inspect::property_key_times(&changed).len();
        if count < 2 {
            return;
        }
        self.run(label, [Edit::set(&seg.layer, &seg.path, changed)]);
        if let Some(s) = self.segment.as_mut() {
            s.index = s.index.min(count - 2);
        }
    }

    /// Starts dragging the keyframe dot under the cursor in the value graph.
    pub fn start_value_point(&mut self, pos: Point<Pixels>) {
        let Some(plot) = self.ease.value_plot.borrow().clone() else {
            return;
        };
        let dist = |p: &Point<Pixels>| {
            let (dx, dy) = (f32::from(p.x - pos.x), f32::from(p.y - pos.y));
            (dx * dx + dy * dy).sqrt()
        };
        // The curve handles of the selected transition come first: they sit close to the
        // keyframes when the curve is nearly straight.
        if let Some((handles, unit)) = &plot.tangents
            && let Some(handle) = (0..2)
                .filter(|h| dist(&handles[*h]) <= 10.0)
                .min_by(|a, b| dist(&handles[*a]).total_cmp(&dist(&handles[*b])))
            && let Some(start) = self
                .segment_info()
                .and_then(|info| crate::easing_ui::bezier_of(&info.ease))
        {
            // The graph keeps its scale while the curve changes under it.
            if let Some(g) = self.segment.clone().and_then(|seg| {
                let (comp, i) = self.project.find_layer(&seg.layer)?;
                crate::easing_ui::value_graph(&comp.layers[i], &seg.path, 2)
            }) {
                self.ease.value_frozen = Some((g.span, g.range));
            }
            self.drag = Some(Drag::EaseHandle {
                handle,
                start,
                start_mouse: pos,
                unit: Some(*unit),
                pending: None,
            });
            return;
        }
        let Some((key, _, hit)) = plot
            .points
            .iter()
            .filter(|(_, _, p)| dist(p) <= 12.0)
            .min_by(|a, b| dist(&a.2).total_cmp(&dist(&b.2)))
            .cloned()
        else {
            return;
        };
        let Some(seg) = self.segment.clone() else {
            return;
        };
        let Some((comp, i)) = self.project.find_layer(&seg.layer) else {
            return;
        };
        let layer = &comp.layers[i];
        let Some(property) = inspect::layer_value(layer, &seg.path) else {
            return;
        };
        // Lines that run through the same dot move together: a uniform scale stays uniform.
        let on_dot = |p: &Point<Pixels>| {
            f32::from(p.x - hit.x).abs() < 1.5 && f32::from(p.y - hit.y).abs() < 1.5
        };
        let components: Vec<(usize, f64)> = plot
            .points
            .iter()
            .filter(|(k, _, p)| *k == key && on_dot(p))
            .filter_map(|(_, c, _)| Some((*c, crate::easing_ui::key_point(&property, key, *c)?.1)))
            .collect();
        let Some(start_time) = components
            .first()
            .and_then(|(c, _)| crate::easing_ui::key_point(&property, key, *c))
            .map(|(t, _)| t)
        else {
            return;
        };
        // The graph keeps its scale while dragging.
        if let Some(g) = crate::easing_ui::value_graph(layer, &seg.path, 2) {
            self.ease.value_frozen = Some((g.span, g.range));
        }
        self.drag = Some(Drag::ValuePoint {
            key,
            components,
            start_mouse: pos,
            start_time,
            property,
            per_px: plot.per_px,
            pending: None,
        });
    }

    /// Text to show in the value field.
    pub fn ease_text(&self) -> String {
        self.segment_info()
            .map(|i| ease_text_of(&i.ease))
            .unwrap_or_default()
    }

    /// Applies the text in the value field: four numbers → bezier, a single number (on a spring) → bounce.
    pub fn commit_ease_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(info) = self.segment_info() else {
            return;
        };
        let text = self.ease.input.read(cx).value().to_string();
        let shown = match parse_ease_text(&text, matches!(info.ease, Easing::Spring { .. })) {
            Some(e) => {
                self.set_segment_ease(e);
                // The document updates on the next frame; the field should show the new value right away.
                ease_text_of(&e)
            }
            None => {
                self.notify_error(format!("'{text}' is not a valid easing value"));
                ease_text_of(&info.ease)
            }
        };
        self.ease
            .input
            .update(cx, |i, cx| i.set_value(shown, window, cx));
    }

    /// Reverses a bezier (in ↔ out): (x1, y1, x2, y2) → (1-x2, 1-y2, 1-x1, 1-y1).
    pub fn reverse_ease(&mut self) {
        let Some(p) = self
            .segment_info()
            .and_then(|i| crate::easing_ui::bezier_of(&i.ease))
        else {
            return;
        };
        let r = |v: f64| motioon_model::round_to(1.0 - v, 3);
        self.set_segment_ease(Easing::CubicBezier([r(p[2]), r(p[3]), r(p[0]), r(p[1])]));
    }

    /// The layer's duration (layer-local seconds): explicit duration or until the end of the composition.
    pub fn layer_len(&self, id: &LayerId) -> Option<f64> {
        let (comp, i) = self.project.find_layer(id)?;
        let l = &comp.layers[i];
        Some(l.length(comp.duration).as_secs_f64())
    }

    /// The fades of a layer with sound, in seconds: (fade in, fade out). `None` for a layer
    /// that has none to fade (no sound, or a video whose sound is off).
    pub fn layer_fades(&self, layer: &Layer) -> Option<(f64, f64)> {
        let clip = layer.clip()?;
        let muted = matches!(layer.kind, motioon_model::LayerKind::Video(_))
            && *clip.volume == motioon_model::Property::Static(0.0);
        (clip.has_sound(&self.project) && !muted)
            .then(|| (clip.fade_in.as_secs_f64(), clip.fade_out.as_secs_f64()))
    }

    /// The easings of a layer's fades: (fade in, fade out).
    pub fn layer_fade_eases(&self, layer: &Layer) -> (Easing, Easing) {
        layer.clip().map_or_else(
            || {
                (
                    motioon_model::fade_in_ease(),
                    motioon_model::fade_out_ease(),
                )
            },
            |c| (c.fade_in_ease, c.fade_out_ease),
        )
    }

    /// A fade taken as a transition, so the easing editor works on it like on the stretch
    /// between two keyframes: its easing and when it starts and ends (layer-local).
    /// `path` is `fade_in` or `fade_out`.
    fn fade_segment(&self, layer: &LayerId, path: &str) -> Option<SegmentInfo> {
        let (comp, i) = self.project.find_layer(layer)?;
        let (fade_in, fade_out) = self.layer_fades(&comp.layers[i])?;
        let (ease_in, ease_out) = self.layer_fade_eases(&comp.layers[i]);
        let len = self.layer_len(layer)?;
        let secs = Time::from_secs_f64;
        match path {
            "fade_in" => Some(SegmentInfo {
                ease: ease_in,
                from: Time::ZERO,
                to: secs(fade_in),
            }),
            "fade_out" => Some(SegmentInfo {
                ease: ease_out,
                from: secs(len - fade_out),
                to: secs(len),
            }),
            _ => None,
        }
    }

    /// A fade handle was pressed on the timeline.
    pub fn start_fade(&mut self, id: LayerId, out: bool, pos: Point<Pixels>) {
        let Some((comp, i)) = self.project.find_layer(&id) else {
            return;
        };
        let (Some((fade_in, fade_out)), Some(len)) =
            (self.layer_fades(&comp.layers[i]), self.layer_len(&id))
        else {
            return;
        };
        let (orig, other) = if out {
            (fade_out, fade_in)
        } else {
            (fade_in, fade_out)
        };
        self.selection = Some(id.clone());
        self.drag = Some(Drag::Fade {
            layer: id,
            out,
            start_x: pos.x,
            orig,
            room: len - other,
            pending: None,
        });
    }

    /// The effect's range (layer-local seconds); the whole layer if not given.
    pub fn effect_range(&self, id: &LayerId, index: usize) -> Option<(f64, f64)> {
        let (comp, i) = self.project.find_layer(id)?;
        let e = comp.layers[i].effects.get(index)?;
        let len = self.layer_len(id)?;
        Some((
            e.start.map_or(0.0, |t| t.as_secs_f64()),
            e.end.map_or(len, |t| t.as_secs_f64()).min(len),
        ))
    }

    /// Starts dragging an effect range.
    pub fn start_effect_range(
        &mut self,
        id: LayerId,
        index: usize,
        edge: RangeEdge,
        pos: Point<Pixels>,
    ) {
        let (Some(orig), Some(len)) = (self.effect_range(&id, index), self.layer_len(&id)) else {
            return;
        };
        let Some((comp, i)) = self.project.find_layer(&id) else {
            return;
        };
        let layer_start = comp.layers[i].start.as_secs_f64();
        let Some(base) = inspect::layer_value(&comp.layers[i], &format!("effects.{index}")) else {
            return;
        };
        self.selection = Some(id.clone());
        self.drag = Some(Drag::EffectRange {
            layer: id,
            index,
            edge,
            start_x: pos.x,
            orig,
            len,
            layer_start,
            base,
            pending: None,
        });
    }

    /// A keyframe was pressed: selects it (⇧ adds to/removes from the selection) and prepares for dragging.
    pub fn press_key(&mut self, key: KeyRef, shift: bool, pos: Point<Pixels>) {
        let selected = self.selected_keys.contains(&key);
        if shift {
            if selected {
                self.selected_keys.retain(|k| *k != key);
                return;
            }
            self.selected_keys.push(key.clone());
        } else if !selected {
            self.selected_keys = vec![key.clone()];
        }
        self.selection = Some(key.layer.clone());
        let Some((comp, i)) = self.project.find_layer(&key.layer) else {
            return;
        };
        let anchor = (comp.layers[i].start + key.t).as_secs_f64();
        let mut groups: Vec<(LayerId, String, Value, Vec<Time>)> = Vec::new();
        let mut min_dt = f64::NEG_INFINITY;
        for k in &self.selected_keys {
            if let Some(g) = groups.iter_mut().find(|g| g.0 == k.layer && g.1 == k.path) {
                g.3.push(k.t);
            } else {
                let Some((c, i)) = self.project.find_layer(&k.layer) else {
                    continue;
                };
                let Some(base) = inspect::layer_value(&c.layers[i], &k.path) else {
                    continue;
                };
                groups.push((k.layer.clone(), k.path.clone(), base, vec![k.t]));
            }
            min_dt = min_dt.max(-k.t.as_secs_f64());
        }
        self.drag = Some(Drag::Keys {
            start_x: pos.x,
            anchor,
            groups,
            min_dt,
            dt: Time::ZERO,
            pending: None,
        });
    }

    /// History can move keys back to different times. Keep selection on those keys, not
    /// on their now empty positions, including when jumping several history steps.
    pub(super) fn restore_key_selection(&mut self, before: &Project, after: &Project) {
        let mut groups: Vec<Vec<KeyRef>> = Vec::new();
        for key in std::mem::take(&mut self.selected_keys) {
            match groups
                .iter_mut()
                .find(|g| g[0].layer == key.layer && g[0].path == key.path)
            {
                Some(group) => group.push(key),
                None => groups.push(vec![key]),
            }
        }
        for group in groups {
            let key = &group[0];
            let Some((old_comp, old_i)) = before.find_layer(&key.layer) else {
                continue;
            };
            let Some((new_comp, new_i)) = after.find_layer(&key.layer) else {
                continue;
            };
            let Some(old) = inspect::layer_value(&old_comp.layers[old_i], &key.path) else {
                continue;
            };
            let Some(new) = inspect::layer_value(&new_comp.layers[new_i], &key.path) else {
                continue;
            };
            let Some(old_keys) = old.get("keyframes").and_then(Value::as_array) else {
                continue;
            };
            let Some(new_keys) = new.get("keyframes").and_then(Value::as_array) else {
                continue;
            };
            let matches = key_history_matches(old_keys, new_keys);
            for key in group {
                if let Some(old_i) = inspect::keyframe_at(&old, key.t, key_tolerance())
                    && let Some(new_i) = matches[old_i]
                    && let Some(t) = path::key_time(&new_keys[new_i])
                {
                    self.selected_keys.push(KeyRef { t, ..key });
                }
            }
        }
        self.segment = None;
        if self.selected_keys.is_empty() {
            // Undoing a paste removes its selected keys. Delete must not silently switch
            // from those keys to the whole layer underneath them.
            self.selection = None;
            self.multi.clear();
            self.multi_anchor = None;
        }
    }

    /// Deletes the selected keyframes (a single undo step).
    pub fn delete_keys(&mut self) {
        let mut edits = Vec::new();
        let mut count = 0;
        let mut groups: Vec<(LayerId, String, Vec<Time>)> = Vec::new();
        for k in &self.selected_keys {
            match groups.iter_mut().find(|g| g.0 == k.layer && g.1 == k.path) {
                Some(g) => g.2.push(k.t),
                None => groups.push((k.layer.clone(), k.path.clone(), vec![k.t])),
            }
        }
        for (layer, path, times) in groups {
            let Some((c, i)) = self.project.find_layer(&layer) else {
                continue;
            };
            let Some(base) = inspect::layer_value(&c.layers[i], &path) else {
                continue;
            };
            let times: Vec<_> = times
                .into_iter()
                .filter(|t| inspect::keyframe_at(&base, *t, key_tolerance()).is_some())
                .collect();
            if times.is_empty() {
                continue;
            }
            count += times.len();
            let value = inspect::remove_keyframes(&base, &times, key_tolerance());
            edits.push(Edit::set(&layer, &path, value));
        }
        self.selected_keys.clear();
        self.segment = None;
        if edits.is_empty() {
            self.selection = None;
            self.multi.clear();
            self.multi_anchor = None;
            self.notify_status("Selected keyframes no longer exist");
            return;
        }
        if !self.run("Delete keyframe", edits) {
            return;
        }
        if count > 1 {
            self.offer_undo(format!("Deleted {count} keyframes"));
        } else {
            self.offer_undo("Deleted keyframe");
        }
    }

    /// Copies the selected keyframes (times kept relative to the first keyframe).
    pub fn copy_keys(&mut self) {
        let mut out = Vec::new();
        let mut first: Option<Time> = None;
        for k in &self.selected_keys {
            let Some((c, i)) = self.project.find_layer(&k.layer) else {
                continue;
            };
            let layer = &c.layers[i];
            let Some(base) = inspect::layer_value(layer, &k.path) else {
                continue;
            };
            let Some(idx) = inspect::keyframe_at(&base, k.t, key_tolerance()) else {
                continue;
            };
            let key = base["keyframes"][idx].clone();
            let global = layer.start + k.t;
            first = Some(first.map_or(global, |f: Time| if global < f { global } else { f }));
            out.push((k.layer.clone(), k.path.clone(), global, key));
        }
        let Some(first) = first else {
            return;
        };
        let n = out.len();
        self.key_clipboard = out
            .into_iter()
            .map(|(l, p, g, k)| (l, p, g - first, k))
            .collect();
        self.notify_done(format!("{} copied", crate::theme::count(n, "keyframe")));
    }

    /// Pastes copied keyframes at the playhead (to the same layer and properties).
    pub fn paste_keys(&mut self) {
        if self.key_clipboard.is_empty() {
            return;
        }
        let mut groups: Vec<(LayerId, String, Vec<Value>)> = Vec::new();
        let mut pasted = Vec::new();
        for (layer, path, rel, key) in &self.key_clipboard {
            let Some((c, i)) = self.project.find_layer(layer) else {
                continue;
            };
            let local = self.time() - c.layers[i].start + *rel;
            if local < Time::ZERO {
                continue;
            }
            let mut key = key.clone();
            key["t"] = Value::from(local.to_string());
            pasted.push(KeyRef {
                layer: layer.clone(),
                path: path.clone(),
                t: local,
            });
            match groups.iter_mut().find(|g| g.0 == *layer && g.1 == *path) {
                Some(g) => g.2.push(key),
                None => groups.push((layer.clone(), path.clone(), vec![key])),
            }
        }
        let mut edits = Vec::new();
        for (layer, path, keys) in groups {
            let Some((c, i)) = self.project.find_layer(&layer) else {
                continue;
            };
            let Some(base) = inspect::layer_value(&c.layers[i], &path) else {
                continue;
            };
            let value = inspect::put_keyframes(&base, &keys, key_tolerance());
            edits.push(Edit::set(&layer, &path, value));
            self.expanded.insert(layer);
        }
        if edits.is_empty() {
            return;
        }
        if self.run("Paste keyframes", edits) {
            self.selected_keys = pasted;
        }
    }

    /// If the window size / position changed, writes it to the project's editor state
    /// (`.cache/editor.json`, not the document) after half a second
    /// of quiet (called every frame; while idle there is a draw every 250 ms too).
    pub fn track_window(&mut self, window: &Window) {
        use crate::editor_state::SavedWindow;
        let now = SavedWindow::of(window);
        if self.written.window == Some(now) {
            self.written.pending_window = None;
            return;
        }
        match self.written.pending_window {
            Some((p, at)) if p == now => {
                if at.elapsed() > Duration::from_millis(500) {
                    crate::editor_state::save_window(&self.project_path, now);
                    self.written.window = Some(now);
                    self.written.pending_window = None;
                }
            }
            _ => self.written.pending_window = Some((now, Instant::now())),
        }
    }

    /// Writes the selection to the project's editor state if it changed (the same layer is
    /// selected on open).
    pub fn track_selection(&mut self) {
        if self.selection == self.written.selection {
            return;
        }
        self.written.selection = self.selection.clone();
        let value = self
            .selection
            .as_ref()
            .map_or(Value::Null, |id| Value::from(id.0.clone()));
        crate::editor_state::write(&self.project_path, "selection", value);
    }
}

/// Keys have no persistent IDs. Preserve unambiguous identities through history, but
/// drop equal-valued selections when their times change rather than selecting a different
/// key after a move, collision or paste is undone.
fn key_history_matches(before: &[Value], after: &[Value]) -> Vec<Option<usize>> {
    let payload = |key: &Value| {
        let mut key = key.clone();
        if let Some(object) = key.as_object_mut() {
            object.remove("t");
        }
        key
    };
    let old_values: Vec<_> = before.iter().map(payload).collect();
    let new_values: Vec<_> = after.iter().map(payload).collect();
    let ambiguous = |value: &Value| {
        let old: Vec<_> = before
            .iter()
            .zip(&old_values)
            .filter(|(_, v)| *v == value)
            .map(|(k, _)| k.get("t"))
            .collect();
        let new: Vec<_> = after
            .iter()
            .zip(&new_values)
            .filter(|(_, v)| *v == value)
            .map(|(k, _)| k.get("t"))
            .collect();
        (old.len() > 1 || new.len() > 1) && old != new
    };
    let skipped: Vec<_> = old_values.iter().map(ambiguous).collect();
    let mut used: Vec<_> = new_values.iter().map(ambiguous).collect();
    let mut matches = vec![None; before.len()];
    for (i, key) in before.iter().enumerate() {
        if !skipped[i]
            && let Some(j) = after
                .iter()
                .enumerate()
                .position(|(j, other)| !used[j] && key == other)
        {
            matches[i] = Some(j);
            used[j] = true;
        }
    }
    for i in 0..before.len() {
        if !skipped[i]
            && matches[i].is_none()
            && let Some(j) = new_values
                .iter()
                .enumerate()
                .position(|(j, value)| !used[j] && *value == old_values[i])
        {
            matches[i] = Some(j);
            used[j] = true;
        }
    }
    // A value edit keeps the key at its time even though its payload changed.
    for (i, key) in before.iter().enumerate() {
        if !skipped[i]
            && matches[i].is_none()
            && let Some(j) = after
                .iter()
                .enumerate()
                .position(|(j, other)| !used[j] && key.get("t") == other.get("t"))
        {
            matches[i] = Some(j);
            used[j] = true;
        }
    }
    matches
}

/// Room after the composition's end on an unzoomed timeline, as a share of its length.
pub const TIMELINE_TAIL: f64 = 0.08;

/// The shortest a composition is made from the editor (seconds).
pub const MIN_DURATION: f64 = 0.1;

/// The command that makes a composition `secs` long (to the millisecond).
pub fn comp_duration_cmd(comp: motioon_model::CompId, secs: f64) -> Command {
    Command::SetCompValue {
        comp,
        path: "duration".into(),
        value: Value::String(Time::from_secs_f64(secs).rounded_to_ms().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_keys_keep_their_selection_when_history_reorders_them() {
        let before = vec![json!({"t":"0.3s","v":0}), json!({"t":"1.1s","v":1})];
        let after = vec![json!({"t":"0.1s","v":1}), json!({"t":"0.3s","v":0})];
        assert_eq!(key_history_matches(&before, &after), vec![Some(1), Some(0)]);
        assert_eq!(key_history_matches(&after, &before), vec![Some(1), Some(0)]);
    }

    #[test]
    fn equal_keys_are_deselected_when_history_cannot_identify_them() {
        let before = vec![json!({"t":"0.3s","v":1}), json!({"t":"0.7s","v":1})];
        let after = vec![json!({"t":"0.7s","v":1}), json!({"t":"1.1s","v":1})];
        assert_eq!(key_history_matches(&before, &after), vec![None, None]);
        assert_eq!(key_history_matches(&after, &before), vec![None, None]);
        assert_eq!(
            key_history_matches(&before, &before),
            vec![Some(0), Some(1)]
        );
        let collision = vec![before[1].clone()];
        assert_eq!(key_history_matches(&collision, &before), vec![None]);
    }

    #[test]
    fn removed_keyframes_are_deselected_and_an_edited_one_stays_selected() {
        let before = vec![json!({"t":"0.3s","v":0}), json!({"t":"0.7s","v":1})];
        let after = vec![before[0].clone()];
        assert_eq!(key_history_matches(&before, &after), vec![Some(0), None]);
        assert_eq!(key_history_matches(&before, &[]), vec![None, None]);
        let edited = vec![json!({"t":"0.3s","v":0.5}), before[1].clone()];
        assert_eq!(
            key_history_matches(&before, &edited),
            vec![Some(0), Some(1)]
        );
    }
}
