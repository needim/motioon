//! Edits on the selected layers: duplicate, split, trim, reorder, delete, hide, markers, text animators, effects and particle presets.

use super::*;

impl Editor {
    /// Applies a layer operation to all selected layers (a single undo step).
    /// If `top`, layers whose parent is also selected are skipped (for operations covering the subtree).
    pub(super) fn edit_selected(
        &mut self,
        label: &str,
        top: bool,
        op: impl Fn(&Project, &LayerId) -> Result<motioon_model::layer_ops::LayerEdit, String>,
    ) -> Option<Vec<LayerId>> {
        let mut ids = self.selected_layers();
        if top {
            ids = motioon_model::layer_ops::top_level(&self.base, &ids);
        }
        if ids.is_empty() {
            return None;
        }
        let (commands, created) = match motioon_model::layer_ops::for_each(&self.base, &ids, op) {
            Ok(r) => r,
            Err(e) => {
                self.notify_error(e);
                return None;
            }
        };
        if commands.is_empty() {
            return Some(created);
        }
        self.run(label, commands).then_some(created)
    }

    /// Deletes the selected layers and closes the gap they leave (later layers shift forward).
    pub fn ripple_delete_selection(&mut self) {
        let ids = self.selected_layers();
        if ids.is_empty() {
            return;
        }
        let edit = match motioon_model::layer_ops::ripple_delete(&self.base, &ids) {
            Ok(e) => e,
            Err(e) => {
                self.notify_error(e);
                return;
            }
        };
        if self.run("Ripple delete", edit.commands) {
            self.selection = None;
            self.multi.clear();
            self.offer_undo(layers_text("Ripple deleted", ids.len()));
        }
    }

    /// Hides the selected layers; shows them if all are hidden.
    pub fn toggle_hidden_selection(&mut self) {
        let ids = self.selected_layers();
        let Some(comp) = self.open_comp(&self.base) else {
            return;
        };
        let all_hidden = ids
            .iter()
            .all(|id| comp.layer(id).is_some_and(|l| l.hidden));
        let commands: Vec<Command> = ids
            .into_iter()
            .map(|layer| Command::SetLayerValue {
                layer,
                path: "hidden".into(),
                value: Value::Bool(!all_hidden),
            })
            .collect();
        if commands.is_empty() {
            return;
        }
        self.run(if all_hidden { "Show" } else { "Hide" }, commands);
    }

    pub(super) fn markers_cmd(&self, mut markers: Vec<motioon_model::Marker>) -> Option<Command> {
        let comp = self.open_comp(&self.base)?;
        markers.sort_by_key(|m| m.time);
        Some(Command::SetCompValue {
            comp: comp.id.clone(),
            path: "markers".into(),
            value: serde_json::to_value(markers).ok()?,
        })
    }

    pub(crate) fn run_markers(&mut self, label: &str, markers: Vec<motioon_model::Marker>) {
        let Some(cmd) = self.markers_cmd(markers) else {
            return;
        };
        self.run(label, [cmd]);
    }

    /// Adds a marker at the playhead; removes it if one is already there.
    pub fn toggle_marker_at_playhead(&mut self) {
        let Some(comp) = self.open_comp(&self.base) else {
            return;
        };
        let t = self.time();
        let mut markers = comp.markers.clone();
        if let Some(i) = self.marker_at_playhead() {
            markers.remove(i);
            self.run_markers("Remove marker", markers);
        } else {
            markers.push(motioon_model::Marker {
                time: t,
                ..Default::default()
            });
            self.run_markers("Add marker", markers);
        }
    }

    pub fn remove_marker(&mut self, index: usize) {
        let Some(comp) = self.open_comp(&self.base) else {
            return;
        };
        let mut markers = comp.markers.clone();
        if index < markers.len() {
            markers.remove(index);
            let before = self.doc_revision();
            self.run_markers("Remove marker", markers);
            self.offer_undo_since(before, "Removed marker");
        }
    }

    /// Moves the playhead to the previous (`dir < 0`) or next marker.
    pub fn jump_marker(&mut self, dir: i32) {
        let Some(comp) = self.open_comp(&self.project) else {
            return;
        };
        let eps = FRAME / 4.0;
        let times = comp.markers.iter().map(|m| m.time.as_secs_f64());
        let next = if dir < 0 {
            times
                .filter(|&m| m < self.t - eps)
                .fold(None, |a: Option<f64>, m| Some(a.map_or(m, |a| a.max(m))))
        } else {
            times
                .filter(|&m| m > self.t + eps)
                .fold(None, |a: Option<f64>, m| Some(a.map_or(m, |a| a.min(m))))
        };
        if let Some(m) = next {
            self.playing = false;
            self.t = m;
        }
    }

    pub fn start_marker_drag(&mut self, index: usize, pos: Point<Pixels>) {
        let Some(m) = self
            .open_comp(&self.base)
            .and_then(|c| c.markers.get(index))
        else {
            return;
        };
        self.drag = Some(Drag::Marker {
            index,
            start_x: pos.x,
            orig: m.time.as_secs_f64(),
            moved: false,
            pending: None,
        });
    }

    pub fn delete_selection(&mut self) {
        // If keyframes are selected, they are deleted first.
        if !self.selected_keys.is_empty() {
            self.delete_keys();
            return;
        }
        let ids = self.selected_layers();
        if ids.is_empty() {
            return;
        }
        let edit = match motioon_model::layer_ops::remove(&self.base, &ids) {
            Ok(e) => e,
            Err(e) => {
                self.notify_error(e);
                return;
            }
        };
        let label = if ids.len() > 1 {
            "Delete layers"
        } else {
            "Delete layer"
        };
        if self.run(label, edit.commands) {
            self.selection = None;
            self.multi.clear();
            self.offer_undo(layers_text("Deleted", ids.len()));
        }
    }

    /// Arranging the selected layer relative to the playhead (buttons in the playback bar).
    /// Times are relative to the main composition; does not work for layers in other compositions.
    /// The selected layer, its index in the main composition, the layer itself and its overrides in all formats.
    pub fn selected_for_edit(&self) -> Option<(usize, Layer, Vec<motioon_model::LayerOverride>)> {
        let id = self.selection.as_ref()?;
        let comp = self.open_comp(&self.base)?;
        let index = comp.layers.iter().position(|l| &l.id == id)?;
        let overrides = self
            .base
            .formats
            .iter()
            .flat_map(|f| {
                f.overrides.iter().filter(|o| &o.layer == id).map(|o| {
                    motioon_model::LayerOverride {
                        format: f.id.clone(),
                        path: o.path.clone(),
                        value: o.value.clone(),
                    }
                })
            })
            .collect();
        Some((index, comp.layers[index].clone(), overrides))
    }

    /// Whether the playhead is inside the selected layer (for split and trim; not at the ends).
    pub fn can_cut_selection(&self) -> bool {
        let t = self.time();
        self.selected_layers()
            .iter()
            .any(|id| motioon_model::layer_ops::can_cut(&self.base, id, t))
    }

    /// Applies a layer operation (duplicate, split, trim, detach audio) to all selected layers as a
    /// single undo step; after duplicating or detaching audio the new layers are selected.
    /// Trims skip layers that do not span the playhead.
    pub(super) fn run_layer_edit(
        &mut self,
        label: &str,
        op: fn(&Project, &LayerId, Time) -> Result<motioon_model::layer_ops::LayerEdit, String>,
    ) {
        let t = self.time();
        let cut = matches!(label, "Split" | "Trim start" | "Trim end");
        let top = matches!(label, "Duplicate");
        let created = self.edit_selected(label, top, |p, id| {
            if cut && !motioon_model::layer_ops::can_cut(p, id, t) {
                return Ok(motioon_model::layer_ops::LayerEdit {
                    commands: Vec::new(),
                    new_layer: None,
                });
            }
            op(p, id, t)
        });
        if let Some(mut created) = created
            && matches!(label, "Duplicate" | "Detach audio")
            && let Some(last) = created.pop()
        {
            self.selection = Some(last);
            self.multi = created;
            self.multi_anchor = self.selection.clone();
        }
    }

    /// Hides or shows a layer (in all formats; a hidden layer is not drawn and
    /// not exported).
    pub fn toggle_hidden(&mut self, id: &LayerId) {
        let Some((comp, i)) = self.base.find_layer(id) else {
            return;
        };
        let hidden = !comp.layers[i].hidden;
        let cmd = Command::SetLayerValue {
            layer: id.clone(),
            path: "hidden".into(),
            value: Value::Bool(hidden),
        };
        self.run(if hidden { "Hide" } else { "Show" }, [cmd]);
    }

    /// A layer name was pressed: if dragged, its order changes.
    pub fn start_reorder(&mut self, layer: LayerId, pos: Point<Pixels>) {
        self.drag = Some(Drag::Reorder {
            layer,
            start_y: pos.y,
            active: false,
            target: None,
        });
    }

    /// Sets a video or audio layer's speed, keeping the part of its source it plays (it gets
    /// longer or shorter); one undo step.
    pub fn set_layer_speed(&mut self, layer: &LayerId, speed: motioon_model::Property<f64>) {
        let edit = motioon_model::layer_ops::set_speed(&self.base, layer, speed);
        match edit {
            Ok(edit) => {
                self.run("Speed", edit.commands);
            }
            Err(e) => self.notify_error(e),
        }
    }

    /// A ready-made speed ramp over the layer as long as it is now: normal, eased down to slow
    /// motion through the middle, then fast to the end.
    pub fn ramp_layer_speed(&mut self, layer: &LayerId) {
        let Some((comp, i)) = self.base.find_layer(layer) else {
            return;
        };
        let l = &comp.layers[i];
        let length = l
            .duration
            .unwrap_or(Time(comp.duration.0 - l.start.0))
            .as_secs_f64()
            .max(0.4);
        let at = |share: f64| Time::from_secs_f64(length * share).to_string();
        let ramp = serde_json::json!({"keyframes": [
            {"t": at(0.0), "v": 1.0},
            {"t": at(0.3), "v": 0.3, "ease": "easeInOutCubic"},
            {"t": at(0.6), "v": 0.3, "ease": "easeInOutCubic"},
            {"t": at(0.8), "v": 2.0}
        ]});
        match serde_json::from_value(ramp) {
            Ok(speed) => self.set_layer_speed(layer, speed),
            Err(e) => self.notify_error(e.to_string()),
        }
    }

    /// Moves a layer (with its children) in draw order; a single undo step.
    pub fn reorder_layer(&mut self, layer: &LayerId, to: motioon_model::layer_ops::Reorder) {
        match motioon_model::layer_ops::reorder(&self.base, layer, to) {
            Ok(edit) if edit.commands.is_empty() => {}
            Ok(edit) => {
                self.run("Reorder", edit.commands);
            }
            Err(e) => self.notify_error(e),
        }
    }

    /// Moves the selected layer forward / backward (shortcuts).
    pub fn reorder_selection(&mut self, to: motioon_model::layer_ops::Reorder) {
        use motioon_model::layer_ops::Reorder;
        let mut ids = motioon_model::layer_ops::top_level(&self.base, &self.selected_layers());
        // So they do not cut in front of each other: when moving forward the frontmost goes first, when
        // moving backward the backmost first; to front / to back in reverse order (their relative order is kept).
        if matches!(to, Reorder::Forward | Reorder::ToBack) {
            ids.reverse();
        }
        let r = motioon_model::layer_ops::for_each(&self.base, &ids, |p, id| {
            let to = match &to {
                Reorder::Forward => Reorder::Forward,
                Reorder::Backward => Reorder::Backward,
                Reorder::ToFront => Reorder::ToFront,
                Reorder::ToBack => Reorder::ToBack,
                Reorder::Next(a, f) => Reorder::Next(a.clone(), *f),
            };
            motioon_model::layer_ops::reorder(p, id, to)
        });
        match r {
            Ok((commands, _)) if commands.is_empty() => {}
            Ok((commands, _)) => {
                self.run("Reorder", commands);
            }
            Err(e) => self.notify_error(e),
        }
    }

    /// Duplicates the selected layer together with its children and selects the copy.
    pub fn duplicate_selection(&mut self) {
        self.run_layer_edit("Duplicate", |p, id, _| {
            motioon_model::layer_ops::duplicate(p, id)
        });
    }

    /// Whether the selected video layer's audio can be detached (has audio and it is not muted).
    pub fn can_detach_audio(&self) -> bool {
        let Some((_, layer, _)) = self.selected_for_edit() else {
            return false;
        };
        match &layer.kind {
            motioon_model::LayerKind::Video(v) => {
                self.base.asset(&v.asset).is_some_and(|a| a.has_sound())
                    && v.volume != motioon_model::Property::Static(0.0)
            }
            _ => false,
        }
    }

    /// Moves the selected video's audio to a separate audio layer (the video is muted).
    pub fn detach_audio_selection(&mut self) {
        self.run_layer_edit("Detach audio", |p, id, _| {
            motioon_model::layer_ops::detach_audio(p, id)
        });
    }

    /// Splits the selected layer in two at the playhead (with the children spanning the cut).
    pub fn split_selection(&mut self) {
        self.run_layer_edit("Split", motioon_model::layer_ops::split);
    }

    /// Discards the part of the selected layer before the playhead.
    pub fn trim_selection_start(&mut self) {
        self.run_layer_edit("Trim start", motioon_model::layer_ops::trim_start);
    }

    /// Discards the part of the selected layer after the playhead.
    pub fn trim_selection_end(&mut self) {
        self.run_layer_edit("Trim end", motioon_model::layer_ops::trim_end);
    }

    /// Changes the animators of the selected text layer (applying / removing a preset).
    pub fn set_text_animators(&mut self, label: &str, animators: Vec<motioon_model::TextAnimator>) {
        let Some(id) = self.selection.clone() else {
            return;
        };
        let value = serde_json::to_value(animators).expect("serializable");
        self.run(label, [Edit::set(&id, "animators", value)]);
    }

    /// Adds an effect with default settings to the selected layer.
    pub fn add_effect(&mut self, name: &str) {
        let Some(id) = self.selection.clone() else {
            return;
        };
        let Some((comp, i)) = self.project.find_layer(&id) else {
            return;
        };
        let Some(kind) = motioon_model::EffectKind::default_of(name) else {
            return;
        };
        let label = format!("Add effect: {}", kind.label());
        let mut effects = comp.layers[i].effects.clone();
        effects.push(motioon_model::Effect::new(kind));
        let value = serde_json::to_value(effects).expect("serializable");
        self.set_layer_field(&label, "effects", value);
    }

    /// Adds one of the project's shaders to the selected layer's effects, with the
    /// parameters at their defaults.
    pub fn add_shader_effect(&mut self, name: &str) {
        let Some(id) = self.selection.clone() else {
            return;
        };
        let Some((comp, i)) = self.project.find_layer(&id) else {
            return;
        };
        let mut effects = comp.layers[i].effects.clone();
        effects.push(motioon_model::Effect::new(
            motioon_model::EffectKind::Shader {
                name: name.to_string(),
                params: Default::default(),
                padding: 0.0,
            },
        ));
        let value = serde_json::to_value(effects).expect("serializable");
        self.set_layer_field(&format!("Add shader: {name}"), "effects", value);
    }

    pub fn remove_expression(&mut self, index: usize) {
        let Some(id) = self.selection.clone() else {
            return;
        };
        let Some((comp, i)) = self.project.find_layer(&id) else {
            return;
        };
        let mut list = comp.layers[i].expressions.clone();
        if index < list.len() {
            list.remove(index);
            let value = serde_json::to_value(list).expect("serializable");
            if self.set_layer_field("Delete expression", "expressions", value) {
                self.offer_undo("Deleted expression");
            }
        }
    }

    pub fn remove_effect(&mut self, index: usize) {
        let Some(id) = self.selection.clone() else {
            return;
        };
        let Some((comp, i)) = self.project.find_layer(&id) else {
            return;
        };
        let mut effects = comp.layers[i].effects.clone();
        if index < effects.len() {
            effects.remove(index);
            let value = serde_json::to_value(effects).expect("serializable");
            if self.set_layer_field("Delete effect", "effects", value) {
                self.offer_undo("Deleted effect");
            }
        }
    }

    /// Applies a preset to the selected particle layer (the emitter position is kept).
    pub fn apply_particle_preset(&mut self, name: &str) {
        let Some(id) = self.selection.clone() else {
            return;
        };
        let Some(preset) = motioon_model::particle_preset(name) else {
            return;
        };
        let Value::Object(fields) = serde_json::to_value(preset.layer()).expect("serializable")
        else {
            return;
        };
        let edits: Vec<Edit> = fields
            .into_iter()
            .map(|(k, v)| Edit::set(&id, k, v))
            .collect();
        self.run(format!("Particles: {name}"), edits);
    }
}
