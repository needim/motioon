//! Producing preview frames: the audio clock, when a new frame is needed, and rendering it.

use super::*;

impl Editor {
    /// Let the result of a numeric Inspector edit read clearly on the canvas.
    pub(super) fn pause_selection_outline(&mut self) {
        if let Some(layer) = self.selection.clone() {
            self.selection_outline_until = Some((layer, Instant::now() + Duration::from_secs(2)));
            self.canvas_handle = None;
        }
    }

    pub(super) fn selection_outline_visible(&self) -> bool {
        !matches!(
            self.drag,
            Some(Drag::Field {
                pending: Some(_),
                ..
            })
        ) && self
            .selection_outline_until
            .as_ref()
            .is_none_or(|(layer, until)| {
                self.selection.as_ref() != Some(layer) || Instant::now() >= *until
            })
    }

    /// Keeps the audio mix up to date and takes time from the audio clock while playing.
    /// `true` if the time was taken from the audio clock.
    pub(super) fn advance_with_audio(&mut self, advancing: bool) -> bool {
        let Some(player) = &self.player else {
            return false;
        };
        let key = (self.revision, self.format_id.0.clone(), self.comp_id().0);
        if self.audio_key.as_ref() != Some(&key) {
            if let Some(root) = &self.bundle {
                player.update(&self.project, root.clone(), self.comp_id());
            }
            self.audio_key = Some(key);
        }
        if !advancing || !player.ready() {
            player.set_playing(false);
            self.clock_t = None;
            self.play_warmup = None;
            return false;
        }
        // If the user (or agent) changed the time or playback just started, the audio
        // should jump there.
        if self.clock_t != Some(self.t) {
            player.seek(self.t);
            self.play_warmup = Some((Instant::now(), self.t, player.time()));
        }
        player.set_playing(true);
        let duration = self.duration();
        // Until the audio device plays its first buffer (~40 ms) the audio clock is stopped: the
        // playhead should not wait but advance right away with the wall clock. Once audio starts it syncs
        // to this position (the first few tens of ms of audio are skipped, sync is kept).
        if let Some((at, t0, a0)) = self.play_warmup {
            let wall = t0 + at.elapsed().as_secs_f64();
            if (player.time() - a0).abs() < 1e-9 && at.elapsed() < Duration::from_millis(500) {
                self.t = wall % duration;
                self.clock_t = Some(self.t);
                return true;
            }
            player.seek(wall % duration);
            self.play_warmup = None;
        }
        self.t = player.time() % duration;
        self.clock_t = Some(self.t);
        true
    }

    /// Should the idle poll request a draw this time?
    pub(super) fn poll_wants_frame(&mut self) -> bool {
        use crate::assistant::AgentStatus;
        let busy = self.job.is_some()
            || self.export.task.as_ref().is_some_and(|t| t.running())
            || matches!(
                self.assistant.status,
                AgentStatus::Starting | AgentStatus::Busy
            )
            || self.assistant.pending.is_some()
            || self.written.pending_window.is_some()
            || self.thumbs.busy()
            || self.scene_stills.busy()
            // A proxy being made: its progress is shown in the Media tab.
            || self.proxies.as_ref().is_some_and(|p| p.busy());
        // Did the document change elsewhere (MCP, agent)?
        let changed = self
            .session
            .try_lock()
            .is_ok_and(|s| s.revision() != self.revision);
        let stale = self.last_poll_frame.elapsed() >= Duration::from_secs(2);
        let trailing = std::mem::replace(&mut self.poll_was_busy, busy);
        let outline_due = self
            .selection_outline_until
            .as_ref()
            .is_some_and(|(_, until)| Instant::now() >= *until);
        if outline_due {
            self.selection_outline_until = None;
        }
        if busy || trailing || changed || stale || outline_due {
            self.last_poll_frame = Instant::now();
            return true;
        }
        false
    }

    /// Cases where every frame must be drawn (otherwise drawing is on demand).
    pub fn needs_continuous_frames(&self) -> bool {
        self.playing
            || self.drag.is_some()
            || self.smooth.is_animating()
            || self.timeline_view.zooming()
            || self.job.is_some()
            || matches!(self.assistant.status, crate::assistant::AgentStatus::Busy)
            // A file drag that leaves the window sends no mouse event: frames keep coming so
            // the drop highlight is removed once the drag is gone.
            || self.file_drag.is_some()
            // A video frame is being read for the moment scrubbed to: drawn when it is there.
            || self.media.pending()
            // The blinking cursor of the canvas text editor.
            || self.text_pick.as_ref().is_some_and(|p| p.typing && p.anchor == p.head)
            // The text animation menu's live preview.
            || (self.shape.menu == Some(crate::shape_ui::ShapeMenu::TextAnim)
                && !crate::theme::reduce_motion())
    }

    /// Starts timing a frame: first closes the one before it (how long the interface took
    /// to build and to paint, and what was left until now), then produces the canvas picture.
    /// `MOTIOON_DEBUG_FRAMETIME=1` prints the stages to stderr once a second.
    pub fn timed_frame(&mut self, window: &mut Window) {
        let now = Instant::now();
        let prev = self.frame_marks.get();
        if let (Some(start), Some(first), Some(last)) = (prev.start, prev.first_paint, prev.last_paint)
            && now.duration_since(start) < Duration::from_millis(100)
            // Hover scrubbing draws on demand, but its frames follow each other too.
            && (self.needs_continuous_frames() || self.hover_scrub.is_some())
        {
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            let ui = first.duration_since(start).saturating_sub(prev.produce);
            FrameCost::add(&mut self.cost.ui, ms(ui));
            FrameCost::add(&mut self.cost.paint, ms(last.duration_since(first)));
            FrameCost::add(&mut self.cost.rest, ms(now.duration_since(last)));
            if crate::debug_control::launch().frame_time {
                use std::sync::Mutex;
                static PRINTED: Mutex<Option<Instant>> = Mutex::new(None);
                let mut printed = PRINTED.locked();
                if printed.is_none_or(|p| now.duration_since(p) >= Duration::from_secs(1)) {
                    *printed = Some(now);
                    let c = &self.cost;
                    eprintln!(
                        "frame: {:.0} fps  scene {:.1}  gpu {:.1}  read {:.1}  copy {:.1}  ui {:.1}  paint {:.1}  rest {:.1} ms",
                        self.fps, c.scene, c.gpu, c.read, c.copy, c.ui, c.paint, c.rest
                    );
                }
            }
        }
        self.produce_frame(window);
        self.frame_marks.set(FrameMarks {
            start: Some(now),
            produce: now.elapsed(),
            first_paint: None,
            last_paint: None,
        });
    }

    pub fn produce_frame(&mut self, window: &mut Window) {
        self.poll_agent();
        self.poll_job();
        self.sync_from_session();
        self.flush_script_rerun();
        self.note_font_weights();
        let pick_target = self.text_pick_target();
        if pick_target.is_none() {
            self.text_pick_anchor = None;
            self.text_pick_below = None;
        }

        let now = Instant::now();
        if let Some(prev) = self.last_tick {
            let dt = now.duration_since(prev).as_secs_f64();
            let advancing = self.playing && !matches!(self.drag, Some(Drag::Scrub));
            if !self.advance_with_audio(advancing) && advancing {
                self.t = (self.t + dt) % self.duration();
            }
            // Frame rate is measured only from consecutive frames (sparse idle draws
            // should not drag the average down).
            if dt < 0.1 {
                self.fps = if self.fps == 0.0 {
                    1.0 / dt.max(1e-6)
                } else {
                    self.fps * 0.9 + 0.1 / dt.max(1e-6)
                };
            }
        }
        self.last_tick = Some(now);
        self.t = self.t.clamp(0.0, self.duration());

        let Some(format) = Some(self.format().clone()) else {
            return;
        };
        let focus_view = self.preview_project();
        let view: &Project = match &focus_view {
            Some(p) => p,
            None => &self.project,
        };
        // A blend mode hovered in the Blend menu: drawn on a copy, the document stays as it is.
        let blended: Option<Project> = self
            .blend_preview
            .as_ref()
            .filter(|_| {
                matches!(
                    self.shape.menu,
                    Some(
                        crate::shape_ui::ShapeMenu::Blend
                            | crate::shape_ui::ShapeMenu::PaintBlend(..)
                    )
                )
            })
            .and_then(|(id, fill, mode)| {
                let mut p = view.clone();
                let layer = p.find_layer_mut(id)?;
                match fill {
                    None => layer.blend = *mode,
                    Some((list, i)) => {
                        use crate::shape_ui::PaintList;
                        let paints = match (&mut layer.kind, list) {
                            (motioon_model::LayerKind::Shape(s), PaintList::Fills) => &mut s.fills,
                            (motioon_model::LayerKind::Shape(s), PaintList::Strokes) => {
                                &mut s.strokes
                            }
                            (motioon_model::LayerKind::Text(t), PaintList::Fills) => &mut t.fills,
                            (motioon_model::LayerKind::Text(t), PaintList::Strokes) => {
                                &mut t.strokes
                            }
                            _ => return None,
                        };
                        paints.get_mut(*i)?.blend = *mode;
                    }
                }
                Some(p)
            });
        let view: &Project = blended.as_ref().unwrap_or(view);
        let Some(comp) = self.open_comp(view) else {
            return;
        };
        let fit_w = self
            .canvas_fit
            .get()
            .map_or(540.0, |b| f32::from(b.size.width) as f64);
        let px = format.width as f64 / fit_w.max(1.0);
        // The yellow frame is drawn underneath even when the platform UI is on: so the two can be compared.
        let show_safe_rect = self.show_safe && !self.clean_preview;
        let show_selection = !self.clean_preview && self.selection_outline_visible();
        let outline = if self.clean_preview {
            None
        } else {
            self.canvas_chrome
                .menu_hover
                .as_ref()
                .or(self.selection.as_ref().filter(|_| show_selection))
        };
        // Path editing closes when the selection moves to another layer.
        if self
            .path_edit
            .as_ref()
            .is_some_and(|e| Some(&e.layer) != self.selection.as_ref())
        {
            self.path_edit = None;
        }
        if self
            .width_edit
            .as_ref()
            .is_some_and(|e| Some(&e.layer) != self.selection.as_ref())
        {
            self.width_edit = None;
        }
        let editing_path =
            self.path_edit.is_some() || self.pen.is_some() || self.width_edit.is_some();
        // Scrubbing (the pointer over the timeline, or the playhead dragged) does not wait
        // for a video frame that takes a jump to read: see `AvMediaSource::set_scrubbing`.
        // The frame after the scrub (the playhead's own moment again) is read the same way.
        let scrubbing =
            !self.playing && (self.hover_scrub.is_some() || matches!(self.drag, Some(Drag::Scrub)));
        let was_scrubbing = std::mem::replace(&mut self.was_scrubbing, scrubbing);
        self.media
            .set_scrubbing(scrubbing || was_scrubbing || self.media.pending());
        // While the time moves, large videos are read from their proxies.
        let moving = self.playing || scrubbing || was_scrubbing;
        self.update_proxies(moving);
        let key = RenderKey {
            media_arrived: self.media.arrived(),
            proxied: moving,
            revision: self.revision,
            comp_hash: {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                self.comp_id().hash(&mut h);
                self.focus_layer.hash(&mut h);
                format!("{:?}", self.blend_preview).hash(&mut h);
                h.finish()
            },
            t: self.time().0,
            clean_preview: self.clean_preview,
            selection_hash: outline.map_or(0, |s| {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                s.hash(&mut h);
                h.finish()
            }) ^ {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                format!(
                    "{:?}{:?}{:?}{:?}{}",
                    self.path_edit,
                    self.pen,
                    self.width_edit,
                    self.text_pick,
                    self.caret_lit()
                )
                .hash(&mut h);
                h.finish()
            },
            px_milli: (px * 1000.0) as i64 + if show_safe_rect { 1 } else { 0 },
        };
        if self.rendered == Some(key) && self.image.is_some() {
            return;
        }

        // At or below 1:1 on screen the picture is drawn at the format's size; zoomed past
        // it, at the size it takes on screen (in quarter steps, so a zoom does not make a new
        // renderer every tick), up to twice the format and the GPU's largest texture. While it
        // plays or the time is scrubbed, at the format's size: four times the pixels cost a
        // 60 fps frame its budget, and sharpness is for looking at a still (the frame after the
        // scrub is drawn sharp).
        let render_scale = if moving {
            1.0
        } else {
            preview_scale(
                fit_w * window.scale_factor() as f64,
                format.width,
                format.height,
            )
        };
        let size = (
            (format.width as f64 * render_scale).round() as u32,
            (format.height as f64 * render_scale).round() as u32,
        );
        self.render_size = size;
        if self.renderer.as_ref().map(|r| r.size()) != Some(size) {
            match FrameRenderer::new(size.0, size.1) {
                Ok(r) => self.renderer = Some(r),
                Err(e) => {
                    self.render_error = Some(format!("{e:#}"));
                    return;
                }
            }
        }
        let t = self.time();
        let geometry_started = Instant::now();
        match self.compositor.layer_geometry(view, comp, &format, t) {
            Ok(mut g) => {
                // The background layer added to the preview cannot be selected.
                g.retain(|g| !g.id.0.starts_with(crate::focus_ui::BACKDROP));
                self.geometry = g;
                self.render_errors = self.compositor.render_errors().to_vec();
            }
            Err(e) => {
                self.render_error = Some(format!("{e:#}"));
                return;
            }
        }
        let geometry = geometry_started.elapsed();
        // Drawn above the picture, not in it: the parts of a layer outside the composition
        // (where the picture ends) keep their outline and handles.
        self.outlined = outline
            .filter(|_| !editing_path)
            .and_then(|id| self.geometry.iter().find(|g| &g.id == id && g.active))
            .cloned();

        let show_safe = show_safe_rect;
        let caret_lit = self.caret_lit();
        let renderer = self.renderer.as_mut().expect("just created");
        let compositor = &mut self.compositor;
        // The characters selected on the canvas, as boxes in the layer's coordinates.
        let picked = pick_target.filter(|_| !self.clean_preview).and_then(
            |(id, text, local, range, typing)| {
                // This frame's geometry: the highlight follows the layer when the time changes.
                let world = self.geometry.iter().find(|g| g.id == id && g.active)?.world;
                let boxes = compositor.text_char_boxes(&text, local);
                let mut rects: Vec<kurbo::Rect> = boxes
                    .iter()
                    .filter(|(r, _)| r.start >= range.start && r.end <= range.end)
                    .map(|(_, rect)| *rect)
                    .collect();
                // Nothing selected while typing: the cursor, a thin bar where the next letter goes.
                // (Asked of the layout itself: it knows where a new or an empty line starts.)
                if rects.is_empty() && typing && caret_lit {
                    rects.push(compositor.text_caret(&text, local, range.start, 2.5 * px));
                }
                // What is highlighted: one band per line, round a bent text's line too (the
                // boxes above only place the cursor and the style bar).
                let bands = if range.is_empty() {
                    // The cursor turned with a bent line, not the box around it.
                    if rects.is_empty() {
                        Vec::new()
                    } else {
                        vec![compositor.text_caret_shape(&text, local, range.start, 2.5 * px)]
                    }
                } else {
                    compositor.text_selection_shapes(&text, local, range.clone())
                };
                Some((world, rects, bands, range.is_empty()))
            },
        );
        // The lowest point of the selection on the canvas (the text may be rotated).
        let pick_below = picked.as_ref().and_then(|(world, rects, _, caret)| {
            rects
                .iter()
                .filter(|_| !*caret)
                .flat_map(|r| [(r.x0, r.y1), (r.x1, r.y1), (r.x0, r.y0), (r.x1, r.y0)])
                .map(|(x, y)| *world * kurbo::Point::new(x, y))
                .max_by(|a, b| a.y.total_cmp(&b.y))
        });
        // Where the style bar goes: above the middle of the selection.
        let pick_anchor = picked.as_ref().and_then(|(world, rects, _, caret)| {
            let first = rects.first().filter(|_| !*caret)?;
            let last = rects.last()?;
            let top = rects.iter().map(|r| r.y0).fold(f64::MAX, f64::min);
            Some(*world * kurbo::Point::new((first.x0 + last.x1) / 2.0, top))
        });
        let result = renderer.render(
            PixelOrder::Bgra,
            |target| {
                compositor.build_scene(target, view, comp, &format, t, render_scale)?;
                let scene = &mut *target.scene;
                // What is drawn over the picture is in the format's pixels, as the picture.
                let to_target = Affine::scale(render_scale);
                if show_safe && format.has_safe_area() {
                    draw_safe_area(scene, &format, px, to_target);
                }
                // Text selected on the canvas: a translucent highlight over its characters.
                if let Some((world, _, bands, caret)) = &picked {
                    // The cursor is solid, a selection lets the letters show through.
                    let alpha = if *caret { 1.0 } else { 110.0 / 255.0 };
                    let c = crate::theme::canvas_selection();
                    let color = vello::peniko::Color::new([c.r, c.g, c.b, alpha]);
                    for band in bands {
                        scene.fill(
                            vello::peniko::Fill::NonZero,
                            to_target * *world,
                            color,
                            None,
                            band,
                        );
                    }
                }
                Ok(())
            },
            &mut self.bgra,
        );
        self.text_pick_anchor = pick_anchor;
        self.text_pick_below = pick_below;
        match result {
            Ok(timings) => {
                self.timings = timings;
                self.render_error = None;
            }
            Err(e) => {
                self.render_error = Some(format!("{e:#}"));
                return;
            }
        }
        crate::debug_control::save_canvas(window, &self.bgra, size);
        let copy_started = Instant::now();
        let buffer = image::RgbaImage::from_raw(size.0, size.1, self.bgra.clone())
            .expect("pixel buffer size mismatch");
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some(old) = self.image.replace(image) {
            let _ = window.drop_image(old);
        }
        self.rendered = Some(key);
        if self.needs_continuous_frames() || self.hover_scrub.is_some() {
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            FrameCost::add(&mut self.cost.scene, ms(geometry + self.timings.build));
            FrameCost::add(&mut self.cost.gpu, ms(self.timings.render));
            FrameCost::add(&mut self.cost.read, ms(self.timings.readback));
            FrameCost::add(&mut self.cost.copy, ms(copy_started.elapsed()));
        }
    }
}

/// The preview's pixels per format pixel for a canvas `on_screen` device pixels wide: 1 at or
/// below the format's width (exactly the format, as an export draws it), else the share it
/// takes on screen in quarter steps, at most 2 and within an 8192-pixel texture.
pub(crate) fn preview_scale(on_screen: f64, width: u32, height: u32) -> f64 {
    let width = width.max(1) as f64;
    if on_screen <= width {
        return 1.0;
    }
    let largest = 8192.0 / width.max(height.max(1) as f64);
    ((on_screen / width * 4.0).ceil() / 4.0)
        .min(2.0)
        .min(largest)
        .max(1.0)
}

#[cfg(test)]
mod preview_scale_tests {
    use super::preview_scale;

    #[test]
    fn the_preview_is_the_format_at_or_below_one_to_one_and_follows_a_zoom_past_it() {
        assert_eq!(preview_scale(500.0, 1080, 1920), 1.0);
        assert_eq!(preview_scale(1080.0, 1080, 1920), 1.0);
        assert_eq!(preview_scale(1300.0, 1080, 1920), 1.25);
        assert_eq!(preview_scale(9000.0, 1080, 1920), 2.0);
        // A very large format zoomed in stays within the largest texture.
        assert_eq!(preview_scale(20000.0, 5000, 5000), 8192.0 / 5000.0);
    }
}
