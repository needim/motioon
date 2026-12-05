//! Layer selection: the primary selection, the multi-selection and how clicks change them.

use super::*;

/// A character of a text layer: its byte range in the text and its box in layer coordinates.
type CharBox = (std::ops::Range<usize>, kurbo::Rect);

impl Editor {
    /// The text layer `id` with its place on the canvas and the box of each character, if it
    /// is a text layer shown right now.
    fn text_boxes(&mut self, id: &LayerId) -> Option<(String, Affine, Vec<CharBox>)> {
        let world = self
            .geometry
            .iter()
            .find(|g| &g.id == id && g.active)?
            .world;
        let local = self.layer_local(id)?;
        let (comp, i) = self.project.find_layer(id)?;
        let motioon_model::LayerKind::Text(text) = &comp.layers[i].kind else {
            return None;
        };
        let text = text.clone();
        let boxes = self.compositor.text_char_boxes(&text, local);
        Some((text.text, world, boxes))
    }

    /// The byte offset in the text nearest to `p` (composition coordinates): before the
    /// character under the cursor's left half, after it under the right half.
    fn text_offset_at(&mut self, id: &LayerId, p: kurbo::Point) -> Option<usize> {
        let (_, world, boxes) = self.text_boxes(id)?;
        if world.determinant().abs() < 1e-12 {
            return None;
        }
        let q = world.inverse() * p;
        // The line under the cursor first, then the nearest character on it.
        let (range, rect) = boxes.iter().min_by(|(_, a), (_, b)| {
            let d = |r: &kurbo::Rect| {
                let dy = (r.y0 - q.y).max(q.y - r.y1).max(0.0);
                let dx = (r.x0 - q.x).max(q.x - r.x1).max(0.0);
                dy * 1000.0 + dx
            };
            d(a).total_cmp(&d(b))
        })?;
        Some(if q.x < rect.center().x {
            range.start
        } else {
            range.end
        })
    }

    /// Double click on a text layer: selects the word under the cursor and starts selecting
    /// on the canvas (drag for another part, click elsewhere to stop).
    pub(super) fn begin_text_pick(&mut self, id: &LayerId, p: kurbo::Point) -> bool {
        let Some(at) = self.text_offset_at(id, p) else {
            return false;
        };
        let Some((text, _, _)) = self.text_boxes(id) else {
            return false;
        };
        let word = |c: char| c.is_alphanumeric() || c == '\'' || c == '%';
        let start = text[..at]
            .char_indices()
            .rev()
            .take_while(|(_, c)| word(*c))
            .last()
            .map_or(at, |(i, _)| i);
        let end = text[at..]
            .char_indices()
            .find(|(_, c)| !word(*c))
            .map_or(text.len(), |(i, _)| at + i);
        self.text_pick = Some(TextPick {
            layer: id.clone(),
            anchor: start,
            head: end,
            dragging: false,
            typing: false,
            from_canvas: true,
            refocus: true,
        });
        self.notify_status("Text selected: type to replace it, drag for another part");
        true
    }

    /// A press on the canvas while text is being selected. `true` if it started a new
    /// selection in the text; outside the text the selection ends and the press is handled
    /// as usual.
    pub(super) fn text_pick_mouse_down(&mut self, p: kurbo::Point) -> bool {
        let Some(pick) = self.text_pick.clone() else {
            return false;
        };
        let inside = self.selection.as_ref() == Some(&pick.layer)
            && self
                .geometry
                .iter()
                .any(|g| g.id == pick.layer && g.active && g.contains(p));
        match inside
            .then(|| self.text_offset_at(&pick.layer, p))
            .flatten()
        {
            Some(at) => {
                self.text_pick = Some(TextPick {
                    anchor: at,
                    head: at,
                    dragging: true,
                    from_canvas: true,
                    refocus: true,
                    ..pick
                });
                true
            }
            None => {
                self.text_pick = None;
                false
            }
        }
    }

    /// Extends the selection while the button is down.
    pub(super) fn text_pick_drag(&mut self, pos: Point<Pixels>) -> bool {
        let Some(pick) = self.text_pick.clone().filter(|p| p.dragging) else {
            return false;
        };
        if let Some(p) = self.screen_to_comp(pos)
            && let Some(at) = self.text_offset_at(&pick.layer, p)
        {
            self.text_pick = Some(TextPick {
                head: at,
                from_canvas: true,
                ..pick
            });
        }
        true
    }

    /// Keeps the canvas text selection and the layer's text box in step, once per draw (before
    /// `sync_inline`): opens the box when a selection starts, so typing edits the text right
    /// where it is selected; moves the selection between the two; shows what is typed on the
    /// canvas as a preview (written when the box closes, taken back by Escape).
    pub fn sync_text_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut pick) = self.text_pick.clone() else {
            return;
        };
        let before = pick.range();
        let target = InlineTarget::LayerText(pick.layer.clone());
        let editing = self.inline_edit.as_ref() == Some(&target);
        // The box was closed (Enter, a click elsewhere): the selection ends with it.
        if pick.typing && !editing {
            self.text_pick = None;
            return;
        }
        let shown =
            self.project
                .find_layer(&pick.layer)
                .and_then(|(c, i)| match &c.layers[i].kind {
                    motioon_model::LayerKind::Text(t) => Some(t.text.clone()),
                    _ => None,
                });
        let Some(shown) = shown else {
            self.text_pick = None;
            return;
        };
        if !pick.typing {
            // Text that comes from a variable is not typed over here: selection only.
            let raw = self
                .raw_value(&pick.layer, "text")
                .and_then(|v| v.as_str().map(str::to_string));
            if raw.as_deref() != Some(shown.as_str()) {
                return;
            }
            self.open_inline(target, shown.clone(), 12.5, window, cx);
            pick.typing = true;
            pick.from_canvas = true;
            pick.refocus = true;
        }
        let focus = self.inline_input.focus_handle(cx);
        if pick.refocus {
            window.focus(&focus, cx);
            pick.refocus = false;
        }
        if pick.from_canvas {
            let range = pick.range();
            self.inline_input.set_selection(range, cx);
            pick.from_canvas = false;
        } else {
            let range = self.inline_input.selected_range(cx);
            (pick.anchor, pick.head) = (range.start, range.end);
        }
        if pick.range() != before {
            self.caret_since = Instant::now();
        }
        self.text_pick = Some(pick.clone());
        // What is typed shows on the canvas at once. A text layer cannot be empty: while
        // everything is deleted the canvas shows nothing (a zero-width space stands in).
        let mut typed = self.inline_input.text(cx);
        if typed.is_empty() {
            typed = "\u{200b}".into();
        }
        if typed != shown {
            self.caret_since = Instant::now();
            if self
                .preview([Edit::set(&pick.layer, "text", typed.into())])
                .is_some()
            {
                self.sync_from_session();
            }
        }
    }

    /// The styled part that covers exactly the text selected on the canvas, if there is one,
    /// and where it is in the layer's list.
    pub fn picked_span(&self) -> Option<(usize, motioon_model::TextSpan)> {
        let pick = self.text_pick.as_ref()?;
        let (comp, i) = self.project.find_layer(&pick.layer)?;
        let motioon_model::LayerKind::Text(t) = &comp.layers[i].kind else {
            return None;
        };
        let (at, part) = self.picked_text(&pick.layer, &t.text)?;
        t.spans
            .iter()
            .enumerate()
            .find(|(_, s)| s.pattern == part && s.ranges(&t.text).iter().any(|r| r.start == at))
            .map(|(i, s)| (i, s.clone()))
    }

    /// Writes what was typed on the canvas so far, as a step of its own. Typing is only a
    /// preview until the box closes, and any other edit starts again from the document: a
    /// style applied to typed text would be applied to the text before it (a second line
    /// just typed would vanish for a moment, or for as long as a color is being picked).
    fn commit_typed_text(&mut self) {
        let Some(pick) = self.text_pick.clone().filter(|p| p.typing) else {
            return;
        };
        if !self.session.locked().is_previewing() {
            return;
        }
        // The document as shown: it has the typed text.
        let typed =
            self.project
                .find_layer(&pick.layer)
                .and_then(|(c, i)| match &c.layers[i].kind {
                    motioon_model::LayerKind::Text(t) => Some(t.text.clone()),
                    _ => None,
                });
        let Some(typed) = typed else {
            return;
        };
        if self.run("Text", [Edit::set(&pick.layer, "text", typed.into())]) {
            self.sync_from_session();
        }
    }

    /// The layer's styled parts with the text selected on the canvas changed: the part that
    /// covers it is changed (and removed when nothing is left of it), or a new one is added.
    /// The layer, and the new list as a value for its `spans`.
    pub(crate) fn picked_spans_with(
        &self,
        change: impl FnOnce(&mut motioon_model::TextSpan),
    ) -> Option<(LayerId, Value)> {
        let pick = self.text_pick.as_ref()?;
        let (comp, i) = self.project.find_layer(&pick.layer)?;
        let motioon_model::LayerKind::Text(t) = &comp.layers[i].kind else {
            return None;
        };
        let (at, part) = self.picked_text(&pick.layer, &t.text)?;
        let spans = self.spans_with_part(&pick.layer, &part, at, change)?;
        Some((pick.layer.clone(), spans))
    }

    /// The styled part of a text layer that covers `part` at byte `at`, if there is one.
    pub(crate) fn span_at(
        &self,
        layer: &LayerId,
        part: &str,
        at: usize,
    ) -> Option<(usize, motioon_model::TextSpan)> {
        let (comp, i) = self.project.find_layer(layer)?;
        let motioon_model::LayerKind::Text(t) = &comp.layers[i].kind else {
            return None;
        };
        t.spans
            .iter()
            .enumerate()
            .find(|(_, s)| s.pattern == part && s.ranges(&t.text).iter().any(|r| r.start == at))
            .map(|(i, s)| (i, s.clone()))
    }

    /// [`Self::picked_spans_with`] for a part of the text given by what it says and where
    /// it starts, so it works after the selection on the canvas is gone (a color picker
    /// that was opened on it).
    pub(crate) fn spans_with_part(
        &self,
        layer: &LayerId,
        part: &str,
        at: usize,
        change: impl FnOnce(&mut motioon_model::TextSpan),
    ) -> Option<Value> {
        let (comp, i) = self.project.find_layer(layer)?;
        let motioon_model::LayerKind::Text(t) = &comp.layers[i].kind else {
            return None;
        };
        if !t.text[at.min(t.text.len())..].starts_with(part) || part.is_empty() {
            return None;
        }
        let part = part.to_string();
        let mut spans = t.spans.clone();
        let index = match self.span_at(layer, &part, at) {
            Some((index, _)) => index,
            None => {
                // That very place, when the same words appear more than once.
                let places: Vec<usize> = t.text.match_indices(&part).map(|(i, _)| i).collect();
                let occurrence = places
                    .iter()
                    .position(|i| *i == at)
                    .filter(|_| places.len() > 1);
                spans.push(motioon_model::TextSpan {
                    pattern: part,
                    occurrence,
                    ..Default::default()
                });
                spans.len() - 1
            }
        };
        change(&mut spans[index]);
        if spans[index].is_plain() {
            spans.remove(index);
        }
        Some(serde_json::to_value(spans).expect("serializable"))
    }

    /// Changes the look of the text selected on the canvas (see [`Self::picked_spans_with`]).
    pub fn style_picked(&mut self, change: fn(&mut motioon_model::TextSpan)) {
        self.commit_typed_text();
        let Some((layer, spans)) = self.picked_spans_with(change) else {
            return;
        };
        if self.selection.as_ref() == Some(&layer) {
            self.set_layer_field("Styled text", "spans", spans);
        }
    }

    /// The color button of the canvas style bar: opens the color picker on the selected
    /// text, by the button. Nothing changes until a color is picked: the picker starts on
    /// the color the text has now, and the first pick gives the selection a color of its own.
    pub fn open_picked_color(&mut self) {
        self.commit_typed_text();
        let Some(layer) = self.text_pick.as_ref().map(|p| p.layer.clone()) else {
            return;
        };
        let target = crate::color_picker::ColorRef::TextSelection(layer.clone());
        let Some(color) = self.color_of(&target) else {
            return;
        };
        // The picker opens where its color box is: here that is the button in the bar.
        let at = self
            .popups
            .triggers
            .borrow()
            .get("text-style-color")
            .copied();
        if let Some(at) = at {
            self.popups
                .triggers
                .borrow_mut()
                .insert(target.trigger_key(), at);
        }
        // Which part of the text it is for: the selection may be gone by the first pick (a
        // press in the picker is a press outside the text).
        let part = self
            .project
            .find_layer(&layer)
            .and_then(|(c, i)| match &c.layers[i].kind {
                motioon_model::LayerKind::Text(t) => self.picked_text(&layer, &t.text),
                _ => None,
            });
        self.toggle_color_picker(target, color);
        // It stays by the bar: the Inspector's own color row must not pull it over.
        if let Some(picker) = self.picker.open.as_mut() {
            picker.pin(part);
        }
    }

    /// ↑/↓ while typing on the canvas: moves the cursor to the nearest character on the
    /// line above or below (to the start / end of the text from the first / last line).
    /// `extend` keeps the other end of the selection where it is.
    pub fn text_pick_vertical(&mut self, up: bool, extend: bool) {
        let Some(pick) = self.text_pick.clone().filter(|p| p.typing) else {
            return;
        };
        let Some((text, _, boxes)) = self.text_boxes(&pick.layer) else {
            return;
        };
        let at = pick.head;
        // Where the cursor is: the left edge of the character after it, or the right edge
        // of the one before.
        let here = boxes
            .iter()
            .find(|(r, _)| r.start == at)
            .map(|(_, b)| (b.x0, b.y0))
            .or_else(|| {
                boxes
                    .iter()
                    .rev()
                    .find(|(r, _)| r.end <= at)
                    .map(|(_, b)| (b.x1, b.y0))
            });
        let Some((x, y)) = here else {
            return;
        };
        let mut lines: Vec<f64> = boxes.iter().map(|(_, b)| b.y0).collect();
        lines.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        let line = lines.iter().position(|l| (*l - y).abs() < 0.5).unwrap_or(0);
        let target = if up {
            line.checked_sub(1)
        } else {
            Some(line + 1)
        }
        .and_then(|i| lines.get(i).copied());
        let head = match target {
            Some(ly) => boxes
                .iter()
                .filter(|(_, b)| (b.y0 - ly).abs() < 0.5)
                .min_by(|(_, a), (_, b)| {
                    (a.center().x - x)
                        .abs()
                        .total_cmp(&(b.center().x - x).abs())
                })
                .map_or(at, |(r, b)| if x < b.center().x { r.start } else { r.end }),
            None if up => 0,
            None => text.len(),
        };
        self.text_pick = Some(TextPick {
            anchor: if extend { pick.anchor } else { head },
            head,
            from_canvas: true,
            ..pick
        });
        self.caret_since = Instant::now();
    }

    /// Is the canvas text cursor in the lit half of its blink? Always while it was just moved.
    pub(super) fn caret_lit(&self) -> bool {
        // With reduced motion the cursor stays lit, like in the text fields.
        crate::theme::reduce_motion()
            || (self.caret_since.elapsed().as_millis() / 530).is_multiple_of(2)
    }

    /// What the highlight of the canvas text selection needs: the layer, its text, its local
    /// time and the selected byte range. The selection belongs to the selected layer and ends
    /// with it.
    pub(super) fn text_pick_target(
        &mut self,
    ) -> Option<(
        LayerId,
        motioon_model::TextLayer,
        Time,
        std::ops::Range<usize>,
        bool,
    )> {
        let pick = self.text_pick.clone()?;
        if self.selection.as_ref() != Some(&pick.layer) {
            self.text_pick = None;
            return None;
        }
        let local = self.layer_local(&pick.layer)?;
        let (comp, i) = self.project.find_layer(&pick.layer)?;
        let motioon_model::LayerKind::Text(text) = &comp.layers[i].kind else {
            return None;
        };
        Some((
            pick.layer.clone(),
            text.clone(),
            local,
            pick.range(),
            pick.typing,
        ))
    }

    /// While text is being selected on the canvas: is `pos` over that text layer? There the
    /// cursor is a text cursor, since a press selects instead of moving the layer.
    pub fn over_picked_text(&self, pos: Point<Pixels>) -> bool {
        let Some(pick) = &self.text_pick else {
            return false;
        };
        pick.dragging
            || self.screen_to_comp(pos).is_some_and(|p| {
                self.geometry
                    .iter()
                    .any(|g| g.id == pick.layer && g.active && g.contains(p))
            })
    }

    /// The text selected on the canvas in layer `id`: where it starts and the text itself.
    pub fn picked_text(&self, id: &LayerId, text: &str) -> Option<(usize, String)> {
        let pick = self.text_pick.as_ref().filter(|p| &p.layer == id)?;
        let range = pick.range();
        let part = text.get(range.clone())?;
        (!part.trim().is_empty()).then(|| (range.start, part.to_string()))
    }

    pub fn is_selected(&self, id: &LayerId) -> bool {
        self.selection.as_ref() == Some(id) || self.multi.contains(id)
    }

    /// Selected layers, in draw order in the main composition.
    pub fn selected_layers(&self) -> Vec<LayerId> {
        let Some(comp) = self.open_comp(&self.base) else {
            return Vec::new();
        };
        comp.layers
            .iter()
            .filter(|l| self.is_selected(&l.id))
            .map(|l| l.id.clone())
            .collect()
    }

    /// After a plain click picked a different layer (canvas or timeline): show the Inspector, as
    /// the user is now working on that layer. ⇧ / ⌘ clicks keep the Assistant open, so layers
    /// can be added to the chat's context.
    pub fn show_inspector_for_pick(&mut self, before: Option<LayerId>, mods: gpui::Modifiers) {
        if self.right_tab == RightTab::Assistant
            && !mods.shift
            && !mods.platform
            && self.selection.is_some()
            && self.selection != before
        {
            self.right_tab = RightTab::Inspector;
        }
    }

    pub fn select_only(&mut self, id: LayerId) {
        self.multi.clear();
        self.selection = Some(id);
        self.multi_anchor = self.selection.clone();
    }

    /// Selects these layers, the first one primary (the `select a,b` control command).
    pub fn select_list(&mut self, ids: Vec<LayerId>) {
        let mut ids = ids.into_iter();
        self.selection = ids.next();
        self.multi = ids.collect();
        self.multi_anchor = self.selection.clone();
    }

    /// Selected layers (primary first), whichever composition they are in. For the
    /// Assistant's context and the badges in the prompt field.
    pub fn selection_in_order(&self) -> Vec<LayerId> {
        self.selection
            .iter()
            .chain(self.multi.iter())
            .cloned()
            .collect()
    }

    /// Removes a layer from the selection; if it is the primary, the most recently added becomes primary.
    pub fn deselect(&mut self, id: &LayerId) {
        if self.selection.as_ref() == Some(id) {
            self.selection = self.multi.pop();
        } else {
            self.multi.retain(|l| l != id);
        }
        self.multi_anchor = self.selection.clone();
    }

    /// Selects nothing: no layer, no keyframe, no text on the canvas, no point being
    /// edited. (Escape gets here one step at a time; the toolbar button at once.)
    pub fn deselect_all(&mut self) {
        self.selection = None;
        self.multi.clear();
        self.multi_anchor = None;
        self.selected_keys.clear();
        self.segment = None;
        self.text_pick = None;
        self.path_edit = None;
        self.width_edit = None;
        self.picker.open = None;
    }

    /// Makes one of the selected layers primary (the others stay selected).
    pub fn focus_in_selection(&mut self, id: &LayerId) {
        if self.selection.as_ref() == Some(id) {
            return;
        }
        self.multi.retain(|l| l != id);
        if let Some(prev) = self.selection.take() {
            self.multi.push(prev);
        }
        self.selection = Some(id.clone());
        self.multi_anchor = self.selection.clone();
    }

    /// Click on the timeline: ⌘ adds to / removes from the selection, ⇧ selects the range from the
    /// primary to this layer (in list order), with no modifier selects only it.
    pub fn select_click(&mut self, id: LayerId, modifiers: gpui::Modifiers) {
        self.canvas_keys = false;
        if modifiers.shift
            && let Some(primary) = self.selection.clone()
            && let Some(comp) = self.open_comp(&self.base)
        {
            let order: Vec<LayerId> = comp.layers.iter().map(|l| l.id.clone()).collect();
            let (Some(a), Some(b)) = (
                order.iter().position(|l| *l == primary),
                order.iter().position(|l| *l == id),
            ) else {
                return self.select_only(id);
            };
            let (lo, hi) = (a.min(b), a.max(b));
            self.multi = order[lo..=hi]
                .iter()
                .filter(|l| **l != id)
                .cloned()
                .collect();
            self.selection = Some(id);
        } else if modifiers.platform {
            if self.is_selected(&id) {
                if self.selection.as_ref() == Some(&id) {
                    self.selection = self.multi.pop();
                } else {
                    self.multi.retain(|l| *l != id);
                }
            } else {
                if let Some(prev) = self.selection.take() {
                    self.multi.push(prev);
                }
                self.selection = Some(id);
            }
        } else {
            return self.select_only(id);
        }
        self.multi_anchor = self.selection.clone();
    }

    /// Selects these layers (the first becomes primary); `add` keeps the current selection
    /// (and its primary). An empty list without `add` clears the selection.
    pub fn select_layers(&mut self, ids: Vec<LayerId>, add: bool) {
        self.canvas_keys = false;
        if !add {
            self.selection = None;
            self.multi.clear();
        }
        for id in ids {
            if self.is_selected(&id) {
                continue;
            }
            if self.selection.is_none() {
                self.selection = Some(id);
            } else {
                self.multi.push(id);
            }
        }
        self.multi_anchor = self.selection.clone();
    }

    /// Drops the multi-selection if the primary selection changed some other way; removes
    /// deleted layers. Called on every draw.
    pub fn sync_multi(&mut self) {
        if self.selection != self.multi_anchor || self.selection.is_none() {
            self.multi.clear();
            self.multi_anchor = self.selection.clone();
        }
        let base = &self.base;
        self.multi.retain(|l| base.find_layer(l).is_some());
    }
}
