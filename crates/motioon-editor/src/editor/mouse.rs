//! Pointer handling on the canvas and across the window: coordinate conversion, picking, moving, scaling, and the drag state machine (move / up).

use super::*;

impl Editor {
    pub(crate) fn view_scale(&self) -> Option<(Bounds<Pixels>, f64)> {
        let fit = self.canvas_fit.get()?;
        let format = self.format();
        Some((fit, f32::from(fit.size.width) as f64 / format.width as f64))
    }

    pub(crate) fn screen_to_comp(&self, p: Point<Pixels>) -> Option<kurbo::Point> {
        let (fit, s) = self.view_scale()?;
        Some(kurbo::Point::new(
            f32::from(p.x - fit.origin.x) as f64 / s,
            f32::from(p.y - fit.origin.y) as f64 / s,
        ))
    }

    pub(crate) fn comp_to_screen(&self, p: kurbo::Point) -> Option<Point<Pixels>> {
        let (fit, s) = self.view_scale()?;
        Some(Point::new(
            fit.origin.x + gpui::px((p.x * s) as f32),
            fit.origin.y + gpui::px((p.y * s) as f32),
        ))
    }

    pub fn layer_local(&self, id: &LayerId) -> Option<Time> {
        let (comp, i) = self.project.find_layer(id)?;
        Some(self.time() - comp.layers[i].start)
    }

    pub fn canvas_mouse_down(&mut self, pos: Point<Pixels>, clicks: usize) {
        self.canvas_keys = true;
        let Some(p) = self.screen_to_comp(pos) else {
            return;
        };
        // The pen and path editing use the canvas themselves.
        if self.pen.is_some() {
            self.pen_mouse_down(p, clicks);
            return;
        }
        if self.path_mouse_down(pos, p, clicks) || self.width_mouse_down(pos, p, clicks) {
            return;
        }

        // Selecting text on the canvas: a press in the text starts a new selection.
        if self.text_pick_mouse_down(p) {
            return;
        }

        // First, the selection frame: its corners, its edges, and just outside a corner.
        if let Some((handle, g)) = self.handle_at(pos) {
            let id = g.id.clone();
            match handle {
                Handle::Corner(_) => self.start_scale(&id, &g, pos, None),
                Handle::Edge(edge) => self.start_scale(&id, &g, pos, Some(edge)),
                Handle::Rotate(_) => self.start_rotate(&id, &g, pos),
            }
            // An edge the anchor sits on cannot scale: the press falls through to a move.
            if self.drag.is_some() {
                return;
            }
        }

        // If the selected layer is at the clicked point it stays selected even if another layer
        // is above it (so it is easy to select from the timeline and drag on the canvas). In focus
        // mode only the focused layer and its children can be selected.
        let keep = self.focus_set();
        let allowed = |g: &&LayerGeometry| {
            g.active
                && g.has_content
                && g.contains(p)
                && keep.as_ref().is_none_or(|k| k.contains(&g.id))
        };
        let preferred = self
            .selection
            .as_ref()
            .and_then(|sel| self.geometry.iter().find(|g| &g.id == sel))
            .filter(allowed)
            .or_else(|| {
                // The other layers of a multi-selection: pressing one moves them all.
                self.geometry
                    .iter()
                    .rev()
                    .filter(|g| self.multi.contains(&g.id))
                    .find(allowed)
            })
            .map(|g| g.id.clone());
        let hit = preferred.or_else(|| {
            self.geometry
                .iter()
                .rev()
                .find(allowed)
                .map(|g| g.id.clone())
        });
        match hit {
            // Double click on the selected layer: into it (a precomp, a word of a text, a
            // path's points).
            Some(id) if clicks >= 2 && self.selection.as_ref() == Some(&id) => {
                let precomp = self
                    .open_comp(&self.base)
                    .and_then(|c| c.layer(&id))
                    .is_some_and(|l| matches!(l.kind, motioon_model::LayerKind::Precomp(_)));
                if precomp {
                    // A precomp: enter it, as a double click on its row in the timeline does.
                    self.enter_precomp(&id);
                } else if !self.begin_text_pick(&id, p) {
                    // A text layer: select the word under the cursor. A path: edit its points.
                    self.enter_path_edit(&id);
                }
            }
            Some(id) => {
                // Pressing a layer of a multi-selection keeps the selection (they move together).
                if self.multi.contains(&id) {
                    self.focus_in_selection(&id);
                } else if self.selection.as_ref() != Some(&id) {
                    self.select_only(id.clone());
                }
                self.reveal_in_timeline = Some(id.clone());
                self.start_move(&id, p);
            }
            None => self.selection = None,
        }
    }

    pub(super) fn start_move(&mut self, id: &LayerId, mouse: kurbo::Point) {
        let ids = if self.multi.is_empty() {
            vec![id.clone()]
        } else {
            motioon_model::layer_ops::top_level(&self.base, &self.selected_layers())
        };
        let members: Vec<MoveMember> = ids.iter().filter_map(|id| self.move_member(id)).collect();
        if members.is_empty() {
            return;
        }
        // Snapping: the selection's bounds against the other visible layers (layers moving
        // along with a parent do not count).
        let moving: Vec<LayerId> = members.iter().map(|m| m.layer.clone()).collect();
        let boxed = |g: &LayerGeometry| crate::canvas_guides::bounds_of(g.corners());
        let start_bounds = self
            .geometry
            .iter()
            .filter(|g| g.active && g.has_content && self.moves_with(&g.id, &moving))
            .filter_map(boxed)
            .reduce(|a, b| a.union(b));
        let targets = self
            .geometry
            .iter()
            .filter(|g| g.active && g.has_content && !self.moves_with(&g.id, &moving))
            .filter_map(boxed)
            .collect();
        self.drag = Some(Drag::Move {
            layer: id.clone(),
            members,
            start_mouse: mouse,
            start_bounds,
            targets,
            pending: Vec::new(),
        });
    }

    pub(super) fn move_member(&self, id: &LayerId) -> Option<MoveMember> {
        let (comp, i) = self.project.find_layer(id)?;
        let layer = &comp.layers[i];
        let local = self.layer_local(id)?;
        let base = inspect::layer_value(layer, "transform.position")?;
        let pos = layer.transform.position.sample(local);
        // Position is in the parent's content coordinates; convert the mouse movement there.
        let to_parent = layer
            .parent
            .as_ref()
            .and_then(|p| self.geometry.iter().find(|g| &g.id == p))
            .map(|g| {
                let c = g.world.inverse().as_coeffs();
                Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
            })
            .unwrap_or(Affine::IDENTITY);
        Some(MoveMember {
            layer: id.clone(),
            start_pos: (pos.x, pos.y),
            to_parent,
            base,
            local,
        })
    }

    /// Whether the layer is one of `ids` or a descendant of one (it moves with them).
    pub(super) fn moves_with(&self, id: &LayerId, ids: &[LayerId]) -> bool {
        let mut cur = Some(id.clone());
        // Bounded walk: a broken parent chain must not loop forever.
        for _ in 0..64 {
            let Some(c) = cur else { return false };
            if ids.contains(&c) {
                return true;
            }
            cur = self
                .project
                .find_layer(&c)
                .and_then(|(comp, i)| comp.layers[i].parent.clone());
        }
        false
    }

    /// Bounds of the selected layers (and their children) on the canvas, axis-aligned.
    pub(crate) fn selection_bounds(&self) -> Option<kurbo::Rect> {
        let ids = self.selection_in_order();
        if ids.is_empty() {
            return None;
        }
        self.geometry
            .iter()
            .filter(|g| g.active && g.has_content && self.moves_with(&g.id, &ids))
            .filter_map(|g| crate::canvas_guides::bounds_of(g.corners()))
            .reduce(|a, b| a.union(b))
    }

    /// ⌥ measurement: the hovered layer's bounds (None: the composition) and the distance
    /// lines to the selection. Only while ⌥ is held over the canvas with a selection.
    pub fn canvas_measures(
        &self,
    ) -> Option<(Option<kurbo::Rect>, Vec<crate::canvas_guides::Measure>)> {
        let m = self.mods;
        if !m.alt || m.platform || m.control || m.shift || self.drag.is_some() {
            return None;
        }
        if self.pen.is_some() || self.path_edit.is_some() || self.width_edit.is_some() {
            return None;
        }
        let pointer = self.pointer?;
        if !self.canvas_area.get()?.contains(&pointer) {
            return None;
        }
        let sel = self.selection_bounds()?;
        let ids = self.selection_in_order();
        let p = self.screen_to_comp(pointer)?;
        let format = self.format();
        let comp = kurbo::Rect::new(0.0, 0.0, format.width as f64, format.height as f64);
        let hovered = self
            .geometry
            .iter()
            .rev()
            .find(|g| g.active && g.has_content && g.contains(p) && !self.moves_with(&g.id, &ids))
            .and_then(|g| crate::canvas_guides::bounds_of(g.corners()));
        let target = hovered.unwrap_or(comp);
        Some((hovered, crate::canvas_guides::measure(sel, target)))
    }

    /// Where files dropped at this window point would land.
    pub fn drop_zone_at(&self, p: Point<Pixels>) -> DropZone {
        let inside =
            |cell: &Rc<Cell<Option<Bounds<Pixels>>>>| cell.get().is_some_and(|b| b.contains(&p));
        if self.left_open && self.left_tab == LeftTab::Media && inside(&self.left_panel_bounds) {
            DropZone::Media
        } else if self.right_tab == crate::editor::RightTab::Assistant
            && inside(&self.right_panel_bounds)
        {
            DropZone::Chat
        } else if inside(&self.timeline_bounds) {
            DropZone::Timeline
        } else if inside(&self.canvas_area) {
            DropZone::Canvas
        } else {
            DropZone::Window
        }
    }

    /// Records the pointer and modifiers; returns whether the canvas overlay needs a redraw.
    pub fn track_pointer(&mut self, pos: Point<Pixels>, mods: gpui::Modifiers) -> bool {
        let before = self.mods;
        // While dragging, GPUI repeats the last drag event (with the modifiers of that moment)
        // when the mouse rests: the modifiers come only from key events then.
        if self.drag.is_none() {
            self.mods = mods;
        }
        // Entering or leaving the text being selected changes the cursor.
        let over_text = self.pointer.is_some_and(|p| self.over_picked_text(p));
        self.pointer = Some(pos);
        // So does a handle of the selection frame (kept while it is dragged).
        let handle = match &self.drag {
            Some(Drag::Scale { .. } | Drag::Rotate { .. }) => self.canvas_handle,
            Some(_) => None,
            None => self.handle_at(pos).map(|(h, _)| h),
        };
        let handle_changed = handle != self.canvas_handle;
        self.canvas_handle = handle;
        before.alt != mods.alt
            || mods.alt
            || handle_changed
            // The rotate cursor is drawn by the editor: it follows every move.
            || matches!(handle, Some(Handle::Rotate(_)))
            || over_text != self.over_picked_text(pos)
    }

    /// Modifier keys changed: a move in progress snaps again (⌘ turns snapping off).
    pub fn modifiers_changed(&mut self, mods: gpui::Modifiers) {
        let snap_changed = self.mods.platform != mods.platform;
        self.mods = mods;
        if snap_changed
            && matches!(self.drag, Some(Drag::Move { .. }))
            && let Some(p) = self.pointer
        {
            self.mouse_move(p);
        }
    }

    /// The part of the selection frame at a point of the window, with the layer's geometry:
    /// a corner (within 8 px), an edge (within 6 px), or the ring just outside a corner.
    pub fn handle_at(&self, pos: Point<Pixels>) -> Option<(Handle, LayerGeometry)> {
        if self.clean_preview
            || !self.selection_outline_visible()
            || self.text_pick.is_some()
            || self.path_edit.is_some()
            || self.width_edit.is_some()
            || self.pen.is_some()
        {
            return None;
        }
        // The frame's handles reach a little past the picture, but never past the canvas:
        // over a panel, the toolbar or the timeline the pointer belongs to them.
        if !self.canvas_area.get()?.contains(&pos) {
            return None;
        }
        let sel = self.selection.as_ref()?;
        let g = self
            .geometry
            .iter()
            .find(|g| &g.id == sel && g.active)?
            .clone();
        let mut corners = [(0.0, 0.0); 4];
        for (i, c) in g.corners().into_iter().enumerate() {
            let s = self.comp_to_screen(c)?;
            corners[i] = (f32::from(s.x) as f64, f32::from(s.y) as f64);
        }
        let p = (f32::from(pos.x) as f64, f32::from(pos.y) as f64);
        let far = |a: (f64, f64)| ((a.0 - p.0).powi(2) + (a.1 - p.1).powi(2)).sqrt();
        if let Some(i) =
            (0..4).find(|&i| (corners[i].0 - p.0).abs().max((corners[i].1 - p.1).abs()) <= 8.0)
        {
            return Some((Handle::Corner(i), g));
        }
        // Distance to the edge from corner `i` to the next one.
        let to_edge = |i: usize| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = (dx * dx + dy * dy).max(1e-9);
            let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
            far((a.0 + t * dx, a.1 + t * dy))
        };
        if let Some(i) = (0..4).find(|&i| to_edge(i) <= 6.0) {
            return Some((Handle::Edge(i), g));
        }
        let inside = self.screen_to_comp(pos).is_some_and(|c| g.contains(c));
        if !inside && let Some(i) = (0..4).find(|&i| far(corners[i]) <= 26.0) {
            return Some((Handle::Rotate(i), g));
        }
        None
    }

    /// The cursor for the part of the selection frame under the pointer: a resize arrow
    /// along the way the handle moves (the frame may be turned), a crosshair for rotating.
    pub fn handle_cursor(&self) -> Option<gpui::CursorStyle> {
        use gpui::CursorStyle;
        let handle = self.canvas_handle?;
        let sel = self.selection.as_ref()?;
        let g = self.geometry.iter().find(|g| &g.id == sel && g.active)?;
        let c = g.corners();
        let center = c[0].midpoint(c[2]);
        let way = match handle {
            // The editor draws this one itself (see `rotate_cursor`).
            Handle::Rotate(_) => return None,
            Handle::Corner(i) => c[i] - center,
            Handle::Edge(i) => c[i].midpoint(c[(i + 1) % 4]) - center,
        };
        // Which of the four arrows is closest (the screen's y points down).
        let turn = way.y.atan2(way.x).to_degrees().rem_euclid(180.0);
        Some(match ((turn + 22.5) / 45.0) as usize % 4 {
            0 => CursorStyle::ResizeLeftRight,
            1 => CursorStyle::ResizeUpLeftDownRight,
            2 => CursorStyle::ResizeUpDown,
            _ => CursorStyle::ResizeUpRightDownLeft,
        })
    }

    /// Where the rotate cursor is drawn and how it is turned, while the pointer is just
    /// outside a corner of the selection frame or a layer is being rotated: the pointer (in
    /// the window) and the direction from the layer's middle to it, in radians. The arrow
    /// curves around the layer.
    pub fn rotate_cursor(&self) -> Option<(Point<Pixels>, f32)> {
        let Some(Handle::Rotate(_)) = self.canvas_handle else {
            return None;
        };
        let pos = self.pointer?;
        // A pointer that left the canvas without a move reaching the editor (a panel kept
        // it) has no rotate cursor; while turning a layer it follows the pointer anywhere.
        if !matches!(self.drag, Some(Drag::Rotate { .. }))
            && !self.canvas_area.get()?.contains(&pos)
        {
            return None;
        }
        let sel = self.selection.as_ref()?;
        let g = self.geometry.iter().find(|g| &g.id == sel && g.active)?;
        let c = g.corners();
        let middle = self.comp_to_screen(c[0].midpoint(c[2]))?;
        let (dx, dy) = (f32::from(pos.x - middle.x), f32::from(pos.y - middle.y));
        Some((pos, dy.atan2(dx)))
    }

    /// Starts turning the layer around its anchor.
    pub(super) fn start_rotate(&mut self, id: &LayerId, g: &LayerGeometry, mouse: Point<Pixels>) {
        let Some((comp, i)) = self.project.find_layer(id) else {
            return;
        };
        let layer = &comp.layers[i];
        let (Some(local), Some(base), Some(anchor)) = (
            self.layer_local(id),
            inspect::layer_value(layer, "transform.rotation"),
            self.comp_to_screen(g.anchor_point()),
        ) else {
            return;
        };
        self.drag = Some(Drag::Rotate {
            layer: id.clone(),
            anchor,
            start_angle: angle_deg(anchor, mouse),
            start_rotation: layer.transform.rotation.sample(local),
            base,
            local,
            pending: None,
        });
    }

    /// Starts scaling from a corner (`edge` is `None`: both ways, in proportion) or from an
    /// edge (only across it).
    pub(super) fn start_scale(
        &mut self,
        id: &LayerId,
        g: &LayerGeometry,
        mouse: Point<Pixels>,
        edge: Option<usize>,
    ) {
        let Some((comp, i)) = self.project.find_layer(id) else {
            return;
        };
        let layer = &comp.layers[i];
        let Some(local) = self.layer_local(id) else {
            return;
        };
        let Some(base) = inspect::layer_value(layer, "transform.scale") else {
            return;
        };
        let Some(anchor) = self.comp_to_screen(g.anchor_point()) else {
            return;
        };
        let s = layer.transform.scale.sample(local);
        let axis = match edge {
            None => None,
            Some(edge) => {
                // The top and bottom edges scale the layer's y, the sides its x; "across"
                // is the direction of the neighbouring edge on screen.
                let is_x = edge % 2 == 1;
                let c = g.corners();
                let (from, to) = if is_x { (c[0], c[1]) } else { (c[0], c[3]) };
                let (Some(from), Some(to)) = (self.comp_to_screen(from), self.comp_to_screen(to))
                else {
                    return;
                };
                let (dx, dy) = (
                    f32::from(to.x - from.x) as f64,
                    f32::from(to.y - from.y) as f64,
                );
                let len = (dx * dx + dy * dy).sqrt();
                if len < 1e-6 {
                    return;
                }
                let dir = (dx / len, dy / len);
                let along = f32::from(mouse.x - anchor.x) as f64 * dir.0
                    + f32::from(mouse.y - anchor.y) as f64 * dir.1;
                // The anchor is on this edge: there is nothing to scale against.
                if along.abs() < 4.0 {
                    return;
                }
                Some((dir, along, is_x))
            }
        };
        self.drag = Some(Drag::Scale {
            layer: id.clone(),
            anchor,
            axis,
            start_dist: dist(anchor, mouse).max(1.0),
            start_scale: (s.x, s.y),
            base,
            local,
            pending: None,
        });
    }

    pub fn mouse_move(&mut self, pos: Point<Pixels>) {
        if self.path_drag.is_some() {
            self.path_drag_move(pos);
            return;
        }
        if self.width_drag.is_some() {
            self.width_drag_move(pos);
            return;
        }
        if self.text_pick_drag(pos) {
            return;
        }
        if self.pen.is_some() {
            self.pen_hover(pos);
        }
        // While dragging a value, if the cursor is at the screen edge it moves to the opposite edge;
        // the start and this event's position shift by the same amount so the value continues seamlessly.
        let mut pos = pos;
        if let Some(d) = self.scrub.as_ref().and_then(|s| s.wrap()) {
            let d = gpui::px(d as f32);
            match self.drag.as_mut() {
                Some(Drag::Field { start_x, .. } | Drag::ColorAlpha { start_x, .. }) => {
                    *start_x += d;
                    pos.x += d;
                }
                _ => self.scrub = None,
            }
        }
        if matches!(self.drag, Some(Drag::Scrub)) {
            self.scrub_to(pos.x);
            return;
        }
        if matches!(self.drag, Some(Drag::Field { .. })) {
            self.field_drag_move(pos);
            return;
        }
        // The zoom slider follows the pointer itself (`kit_slider`).
        if matches!(self.drag, Some(Drag::Zoom { .. })) {
            return;
        }
        if matches!(self.drag, Some(Drag::Marquee { .. })) {
            self.marquee_move(pos);
            return;
        }
        if matches!(self.drag, Some(Drag::Color { .. })) {
            self.color_pick_move(pos);
            return;
        }
        if matches!(self.drag, Some(Drag::ColorAlpha { .. })) {
            self.color_alpha_move(pos);
            return;
        }
        if let Some(Drag::Reorder {
            start_y,
            active,
            target,
            ..
        }) = self.drag.as_mut()
        {
            if !*active && f32::from(pos.y - *start_y).abs() > 4.0 {
                *active = true;
            }
            if *active {
                // Row under the cursor: upper half = in front, lower half = behind.
                *target = self
                    .timeline_view
                    .layer_rows
                    .borrow()
                    .iter()
                    .find(|(_, b)| pos.y >= b.top() && pos.y < b.bottom())
                    .map(|(id, b)| (id.clone(), pos.y < b.center().y));
            }
            return;
        }
        if let Some(Drag::Marker {
            index,
            start_x,
            orig,
            moved,
            ..
        }) = &self.drag
        {
            let Some(b) = self.track_bounds.get() else {
                return;
            };
            let dx = f32::from(pos.x - *start_x);
            if !*moved && dx.abs() < 3.0 {
                return;
            }
            let index = *index;
            let view = self.display_view().1;
            let raw = (orig + dx as f64 / f32::from(b.size.width) as f64 * view)
                .clamp(0.0, self.duration());
            // Snaps to the playhead and layer ends, not to other markers.
            let magnet = self.magnet(&[raw], &[]);
            let at = match magnet {
                Some((_, k)) => k,
                None => snap_frame(raw),
            };
            self.snap_guide = magnet.map(|(_, k)| k);
            let Some(mut markers) = self.open_comp(&self.base).map(|c| c.markers.clone()) else {
                return;
            };
            if let Some(m) = markers.get_mut(index) {
                m.time = Time::from_secs_f64(at);
            }
            let Some(cmd) = self.markers_cmd(markers) else {
                return;
            };
            let shown = self.preview([cmd]);
            if let Some(Drag::Marker { moved, pending, .. }) = self.drag.as_mut() {
                *moved = true;
                if let Some(cmds) = shown {
                    *pending = cmds.into_iter().next();
                }
            }
            return;
        }
        if let Some(Drag::LayerTime {
            start_x, layers, ..
        }) = &self.drag
        {
            let Some(b) = self.track_bounds.get() else {
                return;
            };
            let view = self.display_view().1;
            let dt = f32::from(pos.x - *start_x) as f64 / f32::from(b.size.width) as f64 * view;
            // The earliest-starting layer does not go below 0.
            let min_start = layers
                .iter()
                .map(|(_, s, _)| s.as_secs_f64())
                .fold(f64::INFINITY, f64::min);
            let dt = dt.max(-min_start);
            // If the start or end of the shifted layers nears a target it snaps; otherwise to the frame.
            let ends: Vec<f64> = layers
                .iter()
                .flat_map(|(_, s, d)| {
                    let s = s.as_secs_f64() + dt;
                    std::iter::once(s).chain(d.map(|d| s + d.as_secs_f64()))
                })
                .collect();
            let ids: Vec<LayerId> = layers.iter().map(|(l, _, _)| l.clone()).collect();
            let magnet = self.magnet(&ends, &ids);
            let dt = match magnet {
                Some((d, _)) => dt + d,
                None => {
                    let first = layers.first().map_or(0.0, |(_, s, _)| s.as_secs_f64());
                    snap_frame(first + dt) - first
                }
            }
            .max(-min_start);
            self.snap_guide = magnet.map(|(_, k)| k);
            let edits: Vec<Edit> = layers
                .iter()
                .map(|(l, s, _)| {
                    let t = Time::from_millis(((s.as_secs_f64() + dt) * 1000.0).round() as i64);
                    Edit::set(l, "start", json!(t.to_string()))
                })
                .collect();
            let moved = dt.abs() > 1e-9;
            if let Some(commands) = self.preview(edits)
                && let Some(Drag::LayerTime { pending, .. }) = self.drag.as_mut()
            {
                *pending = moved.then_some(commands);
            }
            return;
        }
        if let Some(Drag::CompEnd { .. }) = &self.drag {
            self.comp_end_move(pos);
            return;
        }
        if let Some(Drag::LayerEdge {
            layer,
            edge,
            start_x,
            orig,
            project,
            ..
        }) = &self.drag
        {
            let Some(b) = self.track_bounds.get() else {
                return;
            };
            let view = self.display_view().1;
            let width = f32::from(b.size.width) as f64;
            let raw = orig + f32::from(pos.x - *start_x) as f64 / width * view;
            // Snaps to a magnet target (if within 6 px), otherwise to the frame.
            let magnet = self.magnet(&[raw], std::slice::from_ref(layer));
            let at = match magnet {
                Some((_, k)) => k,
                None => snap_frame(raw),
            };
            self.snap_guide = magnet.map(|(_, k)| k);
            let t = Time::from_secs_f64(at.max(0.0));
            let edit = match edge {
                RangeEdge::End => motioon_model::layer_ops::set_out(project, layer, t),
                _ => motioon_model::layer_ops::set_in(project, layer, t),
            };
            let commands = match edit {
                Ok(e) => e.commands,
                Err(e) => {
                    self.notify_error(e);
                    return;
                }
            };
            if let Some(commands) = self.preview(commands)
                && let Some(Drag::LayerEdge { pending, .. }) = self.drag.as_mut()
            {
                *pending = (!commands.is_empty()).then_some(commands);
            }
            return;
        }
        if let Some(Drag::Resize { pane, start, orig }) = self.drag {
            // The right panel grows when dragged left, the timeline when dragged up.
            match pane {
                // The left panel grows when dragged right.
                Pane::Left => {
                    self.panes.left = (orig + f32::from(pos.x) - start).max(PaneSizes::LEFT_MIN)
                }
                Pane::Right => {
                    self.panes.right = (orig + start - f32::from(pos.x)).max(PaneSizes::RIGHT_MIN)
                }
                Pane::Timeline => {
                    self.panes.timeline =
                        (orig + start - f32::from(pos.y)).max(PaneSizes::TIMELINE_MIN)
                }
            }
            return;
        }
        if let Some(Drag::EffectRange {
            layer,
            index,
            edge,
            start_x,
            orig,
            len,
            layer_start,
            base,
            ..
        }) = &self.drag
        {
            let Some(b) = self.track_bounds.get() else {
                return;
            };
            // Pixel ↔ second: based on the visible range on the timeline.
            let duration = self.display_view().1;
            let width = f32::from(b.size.width) as f64;
            let d = f32::from(pos.x - *start_x) as f64 / width * duration;
            // Snap to the frame and (if within 6 px) the playhead; returns local seconds.
            let snap = |local: f64| {
                let global = snap_frame(layer_start + local);
                let global = if ((global - self.t) / duration * width).abs() < 6.0 {
                    self.t
                } else {
                    global
                };
                global - layer_start
            };
            let (o0, o1, len) = (orig.0, orig.1, *len);
            let (s0, e0) = match edge {
                RangeEdge::Move => {
                    let w = o1 - o0;
                    let s0 = snap(o0 + d).clamp(0.0, (len - w).max(0.0));
                    (s0, s0 + w)
                }
                RangeEdge::Start => (snap(o0 + d).clamp(0.0, o1 - FRAME), o1),
                RangeEdge::End => (o0, snap(o1 + d).clamp(o0 + FRAME, len)),
            };
            let mut value = base.clone();
            let t = |v: f64| Value::from(Time::from_secs_f64(v).to_string());
            if let Some(obj) = value.as_object_mut() {
                if s0 <= FRAME / 2.0 {
                    obj.remove("start");
                } else {
                    obj.insert("start".into(), t(s0));
                }
                if e0 >= len - FRAME / 2.0 {
                    obj.remove("end");
                } else {
                    obj.insert("end".into(), t(e0));
                }
            }
            let edit = Edit::set(layer, format!("effects.{index}"), value);
            if let Some(cmds) = self.preview([edit])
                && let Some(Drag::EffectRange { pending, .. }) = self.drag.as_mut()
            {
                *pending = cmds.into_iter().next();
            }
            return;
        }
        if let Some(Drag::Fade {
            layer,
            out,
            start_x,
            orig,
            room,
            ..
        }) = &self.drag
        {
            let Some(b) = self.track_bounds.get() else {
                return;
            };
            // Pixel ↔ second: based on the visible range on the timeline.
            let duration = self.display_view().1;
            let width = f32::from(b.size.width) as f64;
            let d = f32::from(pos.x - *start_x) as f64 / width * duration;
            // Inwards is longer: to the right for the fade in, to the left for the fade out.
            let fade = if *out { orig - d } else { orig + d };
            let fade = snap_frame(fade).clamp(0.0, room.max(0.0));
            let path = if *out { "fade_out" } else { "fade_in" };
            // Written to the millisecond, like a layer's start: a frame is not a whole
            // number of them, and the exact value would be written in the document's own
            // unit ("540960000fl"), which nobody can read.
            let value = Value::from(Time::from_millis((fade * 1000.0).round() as i64).to_string());
            let edit = Edit::set(layer, path, value);
            if let Some(cmds) = self.preview([edit])
                && let Some(Drag::Fade { pending, .. }) = self.drag.as_mut()
            {
                *pending = cmds.into_iter().next();
            }
            return;
        }
        if let Some(Drag::Keys {
            start_x,
            anchor,
            groups,
            min_dt,
            ..
        }) = &self.drag
        {
            let Some(b) = self.track_bounds.get() else {
                return;
            };
            // Pixel ↔ second: based on the visible range on the timeline.
            let duration = self.display_view().1;
            let width = f32::from(b.size.width) as f64;
            let dx = f32::from(pos.x - *start_x) as f64;
            // Snaps to a magnet target (playhead, marker, layer end) or to the frame.
            let raw = anchor + dx / width * duration;
            let magnet = self.magnet(&[raw], &[]);
            let at = match magnet {
                Some((_, k)) => k,
                None => snap_frame(raw),
            };
            self.snap_guide = magnet.map(|(_, k)| k);
            let dt_secs = (at - anchor).max(*min_dt);
            let dt = Time::from_secs_f64(dt_secs);
            let edits: Vec<Edit> = groups
                .iter()
                .map(|(layer, path, base, times)| {
                    let value = inspect::move_keyframes(base, times, dt, key_tolerance());
                    Edit::set(layer, path, value)
                })
                .collect();
            if let Some(cmds) = self.preview(edits)
                && let Some(Drag::Keys { pending, dt: d, .. }) = self.drag.as_mut()
            {
                *d = dt;
                *pending = (dt != Time::ZERO).then_some(cmds);
            }
            return;
        }
        if let Some(Drag::EaseHandle {
            handle,
            start,
            start_mouse,
            unit: Some((across, up)),
            ..
        }) = &self.drag
        {
            // In the value graph: the handle follows the cursor in the graph's own scale.
            let (handle, mut p) = (*handle, *start);
            let dx = f32::from(pos.x - start_mouse.x) as f64 / across;
            let dy = f32::from(start_mouse.y - pos.y) as f64 / up;
            p[handle * 2] = motioon_model::round_to((p[handle * 2] + dx).clamp(0.0, 1.0), 2);
            p[handle * 2 + 1] =
                motioon_model::round_to((p[handle * 2 + 1] + dy).clamp(-2.0, 3.0), 2);
            self.preview_ease(Easing::CubicBezier(p));
            return;
        }
        if let Some(Drag::EaseHandle {
            handle,
            start,
            start_mouse,
            ..
        }) = &self.drag
        {
            let (handle, mut p) = (*handle, *start);
            let Some(plot) = self.ease.plot.get() else {
                return;
            };
            // Do not overflow the area: the cursor is clamped inside it.
            let (a, sq) = (plot.area, plot.square);
            let y = pos.y.clamp(
                a.origin.y + gpui::px(6.),
                a.origin.y + a.size.height - gpui::px(6.),
            );
            let dx = f32::from(pos.x - start_mouse.x) as f64 / f32::from(sq.size.width) as f64;
            let dy = f32::from(y - start_mouse.y) as f64 / f32::from(sq.size.height) as f64;
            p[handle * 2] = motioon_model::round_to((p[handle * 2] + dx).clamp(0.0, 1.0), 2);
            p[handle * 2 + 1] = motioon_model::round_to(p[handle * 2 + 1] - dy, 2);
            self.preview_ease(Easing::CubicBezier(p));
            return;
        }
        if let Some(Drag::ValuePoint {
            key,
            components,
            start_mouse,
            start_time,
            property,
            per_px,
            ..
        }) = &self.drag
        {
            let Some(seg) = self.segment.clone() else {
                return;
            };
            // Up is more. Sideways only once it is clearly meant, so a value drag keeps its time.
            let dy = f32::from(start_mouse.y - pos.y) as f64;
            let dx = f32::from(pos.x - start_mouse.x) as f64;
            let dx = if dx.abs() < 6.0 {
                0.0
            } else {
                dx - 6.0 * dx.signum()
            };
            let mut moved = property.clone();
            for (component, start_value) in components {
                let Some(next) = crate::easing_ui::with_key_moved(
                    &moved,
                    *key,
                    *component,
                    start_value + dy * per_px.0,
                    start_time + dx * per_px.1,
                ) else {
                    return;
                };
                moved = next;
            }
            let edit = Edit::set(&seg.layer, &seg.path, moved);
            if let Some(cmds) = self.preview([edit])
                && let Some(Drag::ValuePoint { pending, .. }) = self.drag.as_mut()
            {
                *pending = cmds.into_iter().next();
            }
            return;
        }
        if let Some(Drag::EaseBounce { start_y, start, .. }) = &self.drag {
            // Dragging up increases the bounce.
            let dy = f32::from(*start_y - pos.y) as f64;
            let b = motioon_model::round_to((start + dy / 250.0).clamp(0.0, 0.9), 2);
            self.preview_ease(crate::easing_ui::spring_from_bounce(b));
            return;
        }
        if matches!(self.drag, Some(Drag::Move { .. })) {
            self.move_drag(pos);
            return;
        }
        let shift = self.mods.shift;
        let Some(drag) = self.drag.as_ref() else {
            return;
        };
        let edit = match drag {
            Drag::Scrub
            | Drag::LayerTime { .. }
            | Drag::Marker { .. }
            | Drag::Zoom { .. }
            | Drag::Marquee { .. }
            | Drag::Reorder { .. }
            | Drag::Color { .. }
            | Drag::ColorAlpha { .. }
            | Drag::LayerEdge { .. }
            | Drag::CompEnd { .. }
            | Drag::Resize { .. }
            | Drag::Keys { .. }
            | Drag::Fade { .. }
            | Drag::EffectRange { .. }
            | Drag::EaseHandle { .. }
            | Drag::EaseBounce { .. }
            | Drag::ValuePoint { .. }
            | Drag::Field { .. }
            | Drag::Move { .. } => {
                unreachable!()
            }
            Drag::Rotate {
                layer,
                anchor,
                start_angle,
                start_rotation,
                base,
                local,
                ..
            } => {
                // The turn since the start, the short way round.
                let mut turn = angle_deg(*anchor, pos) - *start_angle;
                turn -= (turn / 360.0).round() * 360.0;
                let mut rotation = *start_rotation + turn;
                if shift {
                    rotation = (rotation / 15.0).round() * 15.0;
                }
                Edit::set(
                    layer,
                    "transform.rotation",
                    inspect::with_value_at(
                        base,
                        *local,
                        json!(motioon_model::round_to(rotation, 3)),
                    ),
                )
            }
            Drag::Scale {
                layer,
                anchor,
                start_dist,
                start_scale,
                axis,
                base,
                local,
                ..
            } => {
                let value = match axis {
                    None => {
                        let f = dist(*anchor, pos) / *start_dist;
                        json!([
                            motioon_model::round_to(start_scale.0 * f, 3),
                            motioon_model::round_to(start_scale.1 * f, 3)
                        ])
                    }
                    Some((dir, start, is_x)) => {
                        let along = f32::from(pos.x - anchor.x) as f64 * dir.0
                            + f32::from(pos.y - anchor.y) as f64 * dir.1;
                        let f = along / *start;
                        if *is_x {
                            json!([
                                motioon_model::round_to(start_scale.0 * f, 3),
                                motioon_model::round_to(start_scale.1, 3)
                            ])
                        } else {
                            json!([
                                motioon_model::round_to(start_scale.0, 3),
                                motioon_model::round_to(start_scale.1 * f, 3)
                            ])
                        }
                    }
                };
                Edit::set(
                    layer,
                    "transform.scale",
                    inspect::with_value_at(base, *local, value),
                )
            }
        };
        if let Some(cmds) = self.preview([edit])
            && let Some(Drag::Rotate { pending, .. } | Drag::Scale { pending, .. }) =
                self.drag.as_mut()
        {
            *pending = cmds.into_iter().next();
        }
    }

    /// Moves the dragged layers, snapping the selection's bounds to the other layers and the
    /// composition (unless snapping is off or ⌘ is held).
    pub(super) fn move_drag(&mut self, pos: Point<Pixels>) {
        let (Some(p), Some((_, s))) = (self.screen_to_comp(pos), self.view_scale()) else {
            return;
        };
        let format = self.format();
        let comp = kurbo::Rect::new(0.0, 0.0, format.width as f64, format.height as f64);
        let snap_on = self.snapping && !self.mods.platform;
        let Some(Drag::Move {
            members,
            start_mouse,
            start_bounds,
            targets,
            ..
        }) = self.drag.as_ref()
        else {
            return;
        };
        let mut d = kurbo::Vec2::new(p.x - start_mouse.x, p.y - start_mouse.y);
        let mut guides = Vec::new();
        if snap_on && let Some(b) = *start_bounds {
            let (fix, g) =
                crate::canvas_guides::snap(b + d, targets, comp, crate::canvas_guides::SNAP_PX / s);
            d += fix;
            guides = g;
        }
        let edits: Vec<Edit> = members
            .iter()
            .map(|m| {
                let dd = m.to_parent * kurbo::Point::new(d.x, d.y);
                let value = json!([
                    motioon_model::round_to(m.start_pos.0 + dd.x, 2),
                    motioon_model::round_to(m.start_pos.1 + dd.y, 2)
                ]);
                Edit::set(
                    &m.layer,
                    "transform.position",
                    inspect::with_value_at(&m.base, m.local, value),
                )
            })
            .collect();
        self.canvas_guides = guides;
        if let Some(commands) = self.preview(edits)
            && let Some(Drag::Move { pending, .. }) = self.drag.as_mut()
        {
            *pending = commands;
        }
    }

    /// Previews the dragged easing (a single undo step on release).
    pub(super) fn preview_ease(&mut self, ease: Easing) {
        let Some(edit) = self.segment_ease_edit(&ease) else {
            return;
        };
        if let Some(cmds) = self.preview([edit])
            && let Some(Drag::EaseHandle { pending, .. } | Drag::EaseBounce { pending, .. }) =
                self.drag.as_mut()
        {
            *pending = cmds.into_iter().next();
        }
    }

    pub fn mouse_up(&mut self) {
        if let Some(pick) = self.text_pick.as_mut().filter(|p| p.dragging) {
            pick.dragging = false;
            return;
        }
        if self.path_drag.is_some() {
            self.path_drag_end();
            return;
        }
        if self.width_drag.is_some() {
            self.width_drag_end();
            return;
        }
        self.snap_guide = None;
        self.canvas_guides.clear();
        // Value drag finished: the cursor returns to where it started.
        if let Some(scrub) = self.scrub.take() {
            scrub.end();
        }
        let Some(drag) = self.drag.take() else { return };
        if let Drag::Marquee {
            origin, add, moved, ..
        } = drag
        {
            // Put back for `marquee_rect` (cleared there).
            self.drag = Some(drag);
            return self.marquee_end(origin, add, moved);
        }
        if let Drag::Move {
            layer,
            members,
            pending,
            ..
        } = drag
        {
            if pending.is_empty() {
                self.session.locked().end_preview();
                // A click (no drag) on a layer of a multi-selection selects only that layer.
                if members.len() > 1 {
                    self.select_only(layer);
                }
                return;
            }
            self.run("Move", pending);
            return;
        }
        if let Drag::Reorder {
            layer,
            active: true,
            target: Some((anchor, in_front)),
            ..
        } = drag
        {
            self.reorder_layer(
                &layer,
                motioon_model::layer_ops::Reorder::Next(anchor, in_front),
            );
            self.selection = Some(layer);
            return;
        }
        if let Drag::Reorder { .. } = drag {
            return;
        }
        if let Drag::Marker {
            index,
            moved,
            pending,
            ..
        } = drag
        {
            match pending.filter(|_| moved) {
                Some(cmd) => {
                    self.run("Move marker", [cmd]);
                }
                None => {
                    self.session.locked().end_preview();
                    // Click: the playhead goes to the marker.
                    if let Some(m) = self
                        .open_comp(&self.project)
                        .and_then(|c| c.markers.get(index))
                    {
                        self.playing = false;
                        self.t = m.time.as_secs_f64();
                    }
                }
            }
            return;
        }
        if let Drag::LayerTime {
            pending, layers, ..
        } = drag
        {
            let label = if layers.len() > 1 {
                "Shift layers"
            } else {
                "Retime"
            };
            // Nothing to run (no move) only drops the preview.
            self.run(label, pending.into_iter().flatten());
            return;
        }
        if let Drag::CompEnd { pending, .. } = drag {
            // The timeline takes its length from the new duration again.
            self.timeline_view.span_hold = None;
            self.run("Duration", pending);
            return;
        }
        if let Drag::LayerEdge { pending, edge, .. } = drag {
            let label = match edge {
                RangeEdge::End => "Right edge",
                _ => "Left edge",
            };
            self.run(label, pending.into_iter().flatten());
            return;
        }
        // A field drag is a single undo step, however many layers it changed.
        if let Drag::Field {
            spec,
            pending,
            targets,
            ..
        } = drag
        {
            let on_layers = targets
                .iter()
                .any(|t| matches!(t.owner, crate::editor::FieldOwner::Layer(_)));
            match pending {
                Some(cmds) => {
                    if self.run(spec.label, cmds) && on_layers {
                        self.pause_selection_outline();
                    }
                }
                None => self.session.locked().end_preview(),
            }
            return;
        }
        if let Drag::Keys { pending, dt, .. } = drag {
            match pending {
                Some(cmds) => {
                    if self.run("Move keyframes", cmds) {
                        for k in &mut self.selected_keys {
                            k.t = Time((k.t.0 + dt.0).max(0));
                        }
                        self.segment = None;
                    }
                }
                None => self.session.locked().end_preview(),
            }
            return;
        }
        let (label, pending) = match drag {
            Drag::Scrub
            | Drag::Zoom { .. }
            | Drag::Marquee { .. }
            | Drag::LayerEdge { .. }
            | Drag::CompEnd { .. }
            | Drag::Reorder { .. } => return,
            Drag::Keys { .. } | Drag::Move { .. } => unreachable!(),
            Drag::Resize { .. } => {
                self.save_panes();
                return;
            }
            Drag::Scale { pending, .. } => ("Scale", pending.map(|c| vec![c])),
            Drag::Rotate { pending, .. } => ("Rotate", pending.map(|c| vec![c])),
            Drag::LayerTime { .. } | Drag::Marker { .. } => unreachable!(),
            Drag::EffectRange { pending, .. } => ("Effect range", pending.map(|c| vec![c])),
            Drag::Fade { pending, out, .. } => (
                if out { "Fade out" } else { "Fade in" },
                pending.map(|c| vec![c]),
            ),
            Drag::Field { .. } => unreachable!(),
            Drag::Color { pending, .. } => ("Color", pending),
            Drag::ColorAlpha {
                target,
                moved: false,
                base,
                ..
            } => {
                // Click: edit by typing (on the next draw, since it needs a window). Opacities
                // that differ across a multi-selection open empty.
                let text = if self.color_mixed(&target).1 {
                    String::new()
                } else {
                    format!("{:.0}", base * 100.0)
                };
                self.pending_inline = Some((InlineTarget::ColorAlpha(target), text));
                return;
            }
            Drag::ColorAlpha { pending, .. } => ("Color opacity", pending),
            Drag::EaseHandle { pending, .. } | Drag::EaseBounce { pending, .. } => {
                self.ease.frozen = None;
                self.ease.value_frozen = None;
                ("Easing", pending.map(|c| vec![c]))
            }
            Drag::ValuePoint { pending, .. } => {
                self.ease.value_frozen = None;
                ("Keyframe", pending.map(|c| vec![c]))
            }
        };
        // Nothing to run (a press without a move) only drops the preview.
        self.run(label, pending.into_iter().flatten());
    }
}

/// The direction from `from` to `to` on screen, in degrees (clockwise, like a layer's
/// rotation).
fn angle_deg(from: Point<Pixels>, to: Point<Pixels>) -> f64 {
    let (dx, dy) = (
        f32::from(to.x - from.x) as f64,
        f32::from(to.y - from.y) as f64,
    );
    dy.atan2(dx).to_degrees()
}
