//! Commands and undo history.
//!
//! Every change to the document is made through a [`Command`]. The user, the AI, and
//! scripts all use the same path. On success, [`apply`] returns the inverse command that
//! undoes the change; [`History`] stores these in groups.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::{
    Asset, AssetId, Brand, CompId, Composition, Format, FormatId, Layer, LayerId, LayerKind,
    Override, Project, Variable,
};
use crate::path::Patch;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Command {
    AddLayer {
        comp: CompId,
        /// Position in the draw order. If absent, added at the top (the end).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
        layer: Box<Layer>,
        /// Format overrides to add along with the layer. The inverse of `remove_layer`
        /// uses this to bring them back.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        overrides: Vec<LayerOverride>,
    },
    /// Deletes the layer and its overrides in all formats.
    RemoveLayer {
        layer: LayerId,
    },
    MoveLayer {
        layer: LayerId,
        index: usize,
    },
    /// Changes the field at `path` (e.g. `"transform.position"`) in the layer's JSON representation.
    SetLayerValue {
        layer: LayerId,
        path: String,
        value: Value,
    },
    /// Changes a composition field by path; the fields it may change are
    /// `Composition::WRITABLE` (see [`crate::path::Patch`]). Layers are changed with the
    /// layer commands, not with this one.
    SetCompValue {
        comp: CompId,
        path: String,
        value: Value,
    },
    /// Changes a layer field as seen in one format, the way a person editing in that format
    /// does: in the main format, or for a value that is not about layout (see
    /// [`crate::is_layout_path`]), the layer itself (every format); otherwise, or where the
    /// format already overrides the path, that format only.
    SetInFormat {
        format: FormatId,
        layer: LayerId,
        path: String,
        value: Value,
    },
    /// Overrides a layer field in one format. `value: null` removes the override.
    SetOverride {
        format: FormatId,
        layer: LayerId,
        path: String,
        value: Value,
    },
    /// Changes a format field by path; the fields it may change are `Format::WRITABLE` (see
    /// [`crate::path::Patch`]). For `safe_area` a preset name can also be given (see
    /// `SAFE_PRESETS`), one for the format's ratio.
    SetFormatValue {
        format: FormatId,
        path: String,
        value: Value,
    },
    AddFormat {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
        format: Box<Format>,
    },
    RemoveFormat {
        format: FormatId,
    },
    /// Adds a variable or changes its value.
    SetVariable {
        variable: Variable,
    },
    RemoveVariable {
        id: String,
    },
    /// Replaces the whole brand kit.
    SetBrand {
        brand: Brand,
    },
    /// Adds a generator, or replaces the one with the same id.
    SetGenerator {
        generator: crate::document::Generator,
    },
    RemoveGenerator {
        id: String,
    },
    AddComposition {
        composition: Box<Composition>,
    },
    /// Links a composition to a workspace component it shows live, or (`None`) detaches it:
    /// its layers stay, as the project's own.
    LinkComponent {
        comp: CompId,
        component: Option<String>,
    },
    ReplaceComposition {
        composition: Box<crate::document::Composition>,
    },
    RemoveComposition {
        comp: CompId,
    },
    /// Adds a media asset to the project (the file must already be copied into the bundle).
    AddAsset {
        asset: Box<Asset>,
    },
    /// Removes an asset that no layer uses from the list (the file is not deleted).
    RemoveAsset {
        id: AssetId,
    },
    /// Renames the project (the name shown; its folder keeps its name).
    SetProjectName {
        name: String,
    },
    /// Replaces the storyboard's text (see [`crate::storyboard`]).
    SetReferences {
        references: Vec<crate::document::Reference>,
    },
    SetStoryboard {
        text: String,
    },
    /// Places a storyboard scene on a composition's timeline (the main one if `comp` is
    /// absent), moves it (`start`), renames it (`rename`) or takes it off (`remove`).
    SetScene {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        comp: Option<CompId>,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<crate::time::Time>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rename: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove: bool,
    },
}

/// A layer's override in one format (the layer ID comes from the command).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerOverride {
    pub format: FormatId,
    pub path: String,
    pub value: Value,
}

impl Command {
    /// The operation's name as `apply_ops` writes it (`"set_layer_value"`): its serde tag.
    pub fn op(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.get("op")?.as_str().map(str::to_string))
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CommandError {
    #[error("composition not found: {0}")]
    CompositionNotFound(CompId),
    #[error("layer not found: {0}")]
    LayerNotFound(LayerId),
    #[error("layer ID already in use: {0}")]
    DuplicateLayerId(LayerId),
    #[error("cannot delete layer '{layer}': it is the parent of {children:?}")]
    HasChildren {
        layer: LayerId,
        children: Vec<LayerId>,
    },
    #[error("parent '{parent}' is not in this composition")]
    ParentNotFound { parent: LayerId },
    #[error("invalid path '{0}'")]
    InvalidPath(String),
    #[error(
        "invalid path '{path}': {list} has {len} ({items}); add one with path '{list}.{len}' and the whole item; nothing was changed"
    )]
    MissingItem {
        path: String,
        list: String,
        len: usize,
        items: String,
    },
    #[error("field '{0}' cannot be changed with this command ({1}); nothing was changed")]
    ReadOnlyPath(String, crate::path::Writable),
    #[error("invalid value for '{path}': {reason}")]
    InvalidValue { path: String, reason: String },
    #[error("format not found: {0}")]
    FormatNotFound(FormatId),
    #[error("format ID already in use: {0}")]
    DuplicateFormatId(FormatId),
    #[error("cannot delete the last format")]
    LastFormat,
    #[error("variable not found: {0}")]
    VariableNotFound(String),
    #[error("composition ID already in use: {0}")]
    DuplicateCompId(CompId),
    #[error("cannot delete composition '{0}': it is the main composition or is used by a precomp")]
    CompositionInUse(CompId),
    #[error("asset not found: {0}")]
    AssetNotFound(AssetId),
    #[error("asset '{0}' is used by {users}: take it out of them first; nothing was changed", users = .1.join(", "))]
    AssetInUse(AssetId, Vec<String>),
    #[error("{0}")]
    Scene(String),
}

/// Applies the command and returns the inverse command. On error the document is unchanged.
pub fn apply(project: &mut Project, command: Command) -> Result<Command, CommandError> {
    match command {
        Command::AddLayer {
            comp,
            index,
            layer,
            overrides,
        } => {
            if project.find_layer(&layer.id).is_some() {
                return Err(CommandError::DuplicateLayerId(layer.id.clone()));
            }
            if let Some(o) = overrides
                .iter()
                .find(|o| project.format(&o.format).is_none())
            {
                return Err(CommandError::FormatNotFound(o.format.clone()));
            }
            let c = project
                .composition_mut(&comp)
                .ok_or_else(|| CommandError::CompositionNotFound(comp.clone()))?;
            if let Some(parent) = &layer.parent
                && c.layer(parent).is_none()
            {
                return Err(CommandError::ParentNotFound {
                    parent: parent.clone(),
                });
            }
            let mut layer = layer;
            layer.normalize();
            let id = layer.id.clone();
            let index = index.unwrap_or(c.layers.len()).min(c.layers.len());
            c.layers.insert(index, *layer);
            for o in overrides {
                let f = project
                    .formats
                    .iter_mut()
                    .find(|f| f.id == o.format)
                    .expect("just checked");
                f.overrides.retain(|x| !(x.layer == id && x.path == o.path));
                f.overrides.push(Override {
                    layer: id.clone(),
                    path: o.path,
                    value: o.value,
                });
            }
            Ok(Command::RemoveLayer { layer: id })
        }

        Command::RemoveLayer { layer } => {
            let comp_id = project
                .find_layer(&layer)
                .map(|(c, _)| c.id.clone())
                .ok_or_else(|| CommandError::LayerNotFound(layer.clone()))?;
            let c = project.composition_mut(&comp_id).expect("just found");
            let children: Vec<LayerId> = c
                .layers
                .iter()
                .filter(|l| l.parent.as_ref() == Some(&layer))
                .map(|l| l.id.clone())
                .collect();
            if !children.is_empty() {
                return Err(CommandError::HasChildren { layer, children });
            }
            let index = c
                .layers
                .iter()
                .position(|l| l.id == layer)
                .expect("just found");
            let removed = c.layers.remove(index);
            // Don't leave the deleted layer's overrides orphaned; they come back on undo.
            let mut overrides = Vec::new();
            for f in &mut project.formats {
                f.overrides.retain(|o| {
                    if o.layer != layer {
                        return true;
                    }
                    overrides.push(LayerOverride {
                        format: f.id.clone(),
                        path: o.path.clone(),
                        value: o.value.clone(),
                    });
                    false
                });
            }
            Ok(Command::AddLayer {
                comp: comp_id,
                index: Some(index),
                layer: Box::new(removed),
                overrides,
            })
        }

        Command::MoveLayer { layer, index } => {
            let comp_id = project
                .find_layer(&layer)
                .map(|(c, _)| c.id.clone())
                .ok_or_else(|| CommandError::LayerNotFound(layer.clone()))?;
            let c = project.composition_mut(&comp_id).expect("just found");
            let from = c
                .layers
                .iter()
                .position(|l| l.id == layer)
                .expect("just found");
            let moved = c.layers.remove(from);
            let to = index.min(c.layers.len());
            c.layers.insert(to, moved);
            Ok(Command::MoveLayer { layer, index: from })
        }

        Command::SetLayerValue { layer, path, value } => {
            <Layer as Patch>::WRITABLE.check(&path)?;
            let (comp, index) = project
                .find_layer(&layer)
                .ok_or_else(|| CommandError::LayerNotFound(layer.clone()))?;
            let comp_id = comp.id.clone();
            let mut updated = comp.layers[index].clone();
            // Legacy paths (`fill`, `stroke.color`, text `color`) are redirected to the paint list,
            // and an item taken out of a list (`fills.0`: null) moves the ones after it; undo
            // restores the whole list either way.
            let kind = updated.kind.id();
            let list: Option<String> = crate::shapes::alias_list(kind, &path)
                .map(str::to_string)
                .or_else(|| crate::path::removed_from(&path, &value));
            let mut old_list = Value::Null;
            let mut old = crate::path::patch(
                &mut updated,
                &path,
                |json| {
                    if let Some(l) = &list {
                        old_list = crate::path::get(json, l).cloned().unwrap_or(Value::Null);
                    }
                    let (target, value) = crate::shapes::alias_write(kind, json, &path, value);
                    crate::path::set(json, &target, value)
                },
                |l| {
                    l.normalize();
                    Ok(())
                },
            )?;
            let path = match list {
                Some(list) => {
                    old = old_list;
                    list
                }
                None => path,
            };

            if path == "parent"
                && let Some(parent) = &updated.parent
            {
                let comp = project.composition(&comp_id).expect("just found");
                if comp.layer(parent).is_none() {
                    return Err(CommandError::ParentNotFound {
                        parent: parent.clone(),
                    });
                }
            }

            *project.find_layer_mut(&layer).expect("just found") = updated;
            Ok(Command::SetLayerValue {
                layer,
                path,
                value: old,
            })
        }

        Command::SetCompValue { comp, path, value } => apply_comp_value(project, comp, path, value),

        Command::SetInFormat {
            format,
            layer,
            path,
            value,
        } => {
            let index = project
                .formats
                .iter()
                .position(|f| f.id == format)
                .ok_or_else(|| CommandError::FormatNotFound(format.clone()))?;
            let covered = project.formats[index]
                .overrides
                .iter()
                .any(|o| o.layer == layer && crate::path::is_under(&path, &o.path));
            let cmd = if index > 0 && (crate::is_layout_path(&path) || covered) {
                Command::SetOverride {
                    format,
                    layer,
                    path,
                    value,
                }
            } else {
                Command::SetLayerValue { layer, path, value }
            };
            apply(project, cmd)
        }

        Command::SetOverride {
            format,
            layer,
            path,
            value,
        } => {
            <Layer as Patch>::WRITABLE.check(&path)?;
            // Deleting (`null`) an orphaned override is allowed even without the layer.
            // Undo doesn't bring it back: an override without a layer does nothing anyway.
            let orphan = project.find_layer(&layer).is_none();
            if orphan && !value.is_null() {
                return Err(CommandError::LayerNotFound(layer));
            }
            let Some(fmt) = project.format(&format) else {
                return Err(CommandError::FormatNotFound(format));
            };
            // A parent of the path already overridden (a whole list of effects, a whole
            // property): the value goes inside that override. A separate one would depend on
            // the order of the two, and its path is checked against a layer that may not
            // have the item at all (an effect only this format adds).
            let parent = (!value.is_null())
                .then(|| {
                    fmt.overrides.iter().rposition(|o| {
                        o.layer == layer && o.path != path && crate::path::is_under(&path, &o.path)
                    })
                })
                .flatten();
            if let Some(i) = parent {
                let o = &fmt.overrides[i];
                let mut whole = o.value.clone();
                crate::path::set(&mut whole, &path[o.path.len() + 1..], value)
                    .map_err(|_| CommandError::InvalidPath(path.clone()))?;
                let mut trial = project.clone();
                apply(
                    &mut trial,
                    Command::SetLayerValue {
                        layer: layer.clone(),
                        path: o.path.clone(),
                        value: whole.clone(),
                    },
                )?;
                let parent_path = o.path.clone();
                let f = project
                    .formats
                    .iter_mut()
                    .find(|f| f.id == format)
                    .expect("just found");
                let old = std::mem::replace(&mut f.overrides[i].value, whole);
                return Ok(Command::SetOverride {
                    format,
                    layer,
                    path: parent_path,
                    value: old,
                });
            }
            if !value.is_null() {
                let mut trial = project.apply_overrides(&format).0;
                apply(
                    &mut trial,
                    Command::SetLayerValue {
                        layer: layer.clone(),
                        path: path.clone(),
                        value: value.clone(),
                    },
                )?;
            }
            let f = project
                .formats
                .iter_mut()
                .find(|f| f.id == format)
                .expect("just found");
            let pos = f
                .overrides
                .iter()
                .position(|o| o.layer == layer && o.path == path);
            let old = pos
                .map(|i| f.overrides[i].value.clone())
                .unwrap_or(Value::Null);
            match (pos, value.is_null()) {
                (Some(i), true) => {
                    f.overrides.remove(i);
                }
                (Some(i), false) => f.overrides[i].value = value,
                (None, false) => f.overrides.push(Override {
                    layer: layer.clone(),
                    path: path.clone(),
                    value,
                }),
                (None, true) => {}
            }
            Ok(Command::SetOverride {
                format,
                layer,
                path,
                value: if orphan { Value::Null } else { old },
            })
        }

        Command::SetFormatValue {
            format,
            path,
            value,
        } => {
            <Format as Patch>::WRITABLE.check(&path)?;
            let index = project
                .formats
                .iter()
                .position(|f| f.id == format)
                .ok_or_else(|| CommandError::FormatNotFound(format.clone()))?;
            if path == "enabled" {
                // A plain switch (true when the field is missing), so undo gives back a bool.
                let on = value.as_bool().ok_or_else(|| CommandError::InvalidValue {
                    path: path.clone(),
                    reason: format!("{value} is not true or false; nothing was changed"),
                })?;
                if index == 0 {
                    crate::formats::keep_main_format_on(on, &path, || {
                        format!(
                            "'{format}' is the main (first) format and is always on; nothing was changed"
                        )
                    })?;
                }
                let f = &mut project.formats[index];
                let old = std::mem::replace(&mut f.enabled, on);
                return Ok(Command::SetFormatValue {
                    format,
                    path,
                    value: Value::Bool(old),
                });
            }
            let f = &mut project.formats[index];
            let mut value = value;
            if path == "safe_area"
                && let Value::String(name) = &value
            {
                let area = crate::document::SafePreset::resolve(name, f.width, f.height).map_err(
                    |reason| CommandError::InvalidValue {
                        path: path.clone(),
                        reason,
                    },
                )?;
                value = serde_json::to_value(area).expect("serializable");
            }
            let old = crate::path::patch(
                f,
                &path,
                |json| crate::path::set(json, &path, value),
                |_| Ok(()),
            )?;
            Ok(Command::SetFormatValue {
                format,
                path,
                value: old,
            })
        }

        Command::AddFormat { index, format } => {
            if project.format(&format.id).is_some() {
                return Err(CommandError::DuplicateFormatId(format.id.clone()));
            }
            let id = format.id.clone();
            let index = index
                .unwrap_or(project.formats.len())
                .min(project.formats.len());
            if index == 0 {
                crate::formats::keep_main_format_on(format.enabled, "formats", || {
                    format!(
                        "'{id}' would be the main (first) format, which is always on: add it on, or after the main format; nothing was changed"
                    )
                })?;
            }
            project.formats.insert(index, *format);
            Ok(Command::RemoveFormat { format: id })
        }

        Command::SetVariable { variable } => {
            if variable.id.is_empty() || crate::VarRef::is_brand(&variable.id) {
                return Err(CommandError::InvalidValue {
                    path: "variable.id".into(),
                    reason: "cannot be empty or start with 'brand.'".into(),
                });
            }
            match project.variables.iter_mut().find(|v| v.id == variable.id) {
                Some(existing) => {
                    let old = std::mem::replace(existing, variable);
                    Ok(Command::SetVariable { variable: old })
                }
                None => {
                    let id = variable.id.clone();
                    project.variables.push(variable);
                    Ok(Command::RemoveVariable { id })
                }
            }
        }

        Command::RemoveVariable { id } => {
            let i = project
                .variables
                .iter()
                .position(|v| v.id == id)
                .ok_or_else(|| CommandError::VariableNotFound(id.clone()))?;
            let removed = project.variables.remove(i);
            Ok(Command::SetVariable { variable: removed })
        }

        Command::SetGenerator { generator } => {
            if generator.id.is_empty() {
                return Err(CommandError::InvalidValue {
                    path: "generator.id".into(),
                    reason: "the id is empty".into(),
                });
            }
            match project.generators.iter_mut().find(|g| g.id == generator.id) {
                Some(slot) => {
                    let old = std::mem::replace(slot, generator);
                    Ok(Command::SetGenerator { generator: old })
                }
                None => {
                    let id = generator.id.clone();
                    project.generators.push(generator);
                    Ok(Command::RemoveGenerator { id })
                }
            }
        }

        Command::RemoveGenerator { id } => {
            let i = project
                .generators
                .iter()
                .position(|g| g.id == id)
                .ok_or_else(|| CommandError::InvalidValue {
                    path: "generator.id".into(),
                    reason: format!("no generator named '{id}'"),
                })?;
            let removed = project.generators.remove(i);
            Ok(Command::SetGenerator { generator: removed })
        }

        Command::SetBrand { brand } => {
            let old = std::mem::replace(&mut project.brand, brand);
            Ok(Command::SetBrand { brand: old })
        }

        Command::AddComposition { composition } => {
            if project.composition(&composition.id).is_some() {
                return Err(CommandError::DuplicateCompId(composition.id.clone()));
            }
            if let Some(l) = composition
                .layers
                .iter()
                .find(|l| project.find_layer(&l.id).is_some())
            {
                return Err(CommandError::DuplicateLayerId(l.id.clone()));
            }
            let id = composition.id.clone();
            let mut composition = composition;
            for l in &mut composition.layers {
                l.normalize();
            }
            project.compositions.push(*composition);
            Ok(Command::RemoveComposition { comp: id })
        }

        Command::ReplaceComposition { composition } => {
            if let Some(old) = project.composition_mut(&composition.id) {
                let prior = std::mem::replace(old, *composition);
                Ok(Command::ReplaceComposition {
                    composition: Box::new(prior),
                })
            } else {
                apply(project, Command::AddComposition { composition })
            }
        }

        Command::LinkComponent { comp, component } => {
            let c = project
                .composition_mut(&comp)
                .ok_or_else(|| CommandError::CompositionNotFound(comp.clone()))?;
            let before = std::mem::replace(&mut c.component, component);
            Ok(Command::LinkComponent {
                comp,
                component: before,
            })
        }

        Command::RemoveComposition { comp } => {
            let used = project.main == comp
                || project.compositions.iter().any(|c| {
                    c.layers
                        .iter()
                        .any(|l| matches!(&l.kind, LayerKind::Precomp(p) if p.comp == comp))
                });
            if used {
                return Err(CommandError::CompositionInUse(comp));
            }
            let i = project
                .compositions
                .iter()
                .position(|c| c.id == comp)
                .ok_or_else(|| CommandError::CompositionNotFound(comp.clone()))?;
            let removed = project.compositions.remove(i);
            Ok(Command::AddComposition {
                composition: Box::new(removed),
            })
        }

        Command::AddAsset { asset } => {
            if project.asset(&asset.id).is_some() {
                return Err(CommandError::InvalidValue {
                    path: "asset.id".into(),
                    reason: format!("'{}' is already in use", asset.id),
                });
            }
            if !asset.path_is_safe() {
                return Err(CommandError::InvalidValue {
                    path: "asset.path".into(),
                    reason: "must be relative to the project bundle and must not contain '..'"
                        .into(),
                });
            }
            let id = asset.id.clone();
            project.assets.push(*asset);
            Ok(Command::RemoveAsset { id })
        }

        Command::RemoveAsset { id } => {
            let users: Vec<String> = project
                .asset_users(&id)
                .iter()
                .filter(|u| u.holds())
                .map(ToString::to_string)
                .collect();
            if !users.is_empty() {
                return Err(CommandError::AssetInUse(id, users));
            }
            let i = project
                .assets
                .iter()
                .position(|a| a.id == id)
                .ok_or_else(|| CommandError::AssetNotFound(id.clone()))?;
            let removed = project.assets.remove(i);
            Ok(Command::AddAsset {
                asset: Box::new(removed),
            })
        }

        Command::SetProjectName { name } => {
            let name = name.trim().to_string();
            if name.is_empty() {
                return Err(CommandError::InvalidValue {
                    path: "name".into(),
                    reason: "a project's name cannot be empty".into(),
                });
            }
            Ok(Command::SetProjectName {
                name: std::mem::replace(&mut project.name, name),
            })
        }

        Command::SetReferences { references } => Ok(Command::SetReferences {
            references: std::mem::replace(&mut project.references, references),
        }),
        Command::SetStoryboard { text } => Ok(Command::SetStoryboard {
            text: std::mem::replace(&mut project.storyboard, text),
        }),

        Command::SetScene {
            comp,
            name,
            start,
            rename,
            remove,
        } => {
            let comp = comp.unwrap_or_else(|| project.main.clone());
            let c = project
                .composition_mut(&comp)
                .ok_or_else(|| CommandError::CompositionNotFound(comp.clone()))?;
            let before = serde_json::to_value(&c.scenes).expect("scenes are serializable");
            let names = |c: &crate::document::Composition| {
                if c.scenes.is_empty() {
                    "none".to_string()
                } else {
                    c.scenes
                        .iter()
                        .map(|s| s.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            };
            let found = c.scenes.iter().position(|s| s.name == name);
            if remove {
                let i = found.ok_or_else(|| {
                    CommandError::Scene(format!(
                        "no scene '{name}' to remove (scenes: {})",
                        names(c)
                    ))
                })?;
                c.scenes.remove(i);
            } else {
                if let Some(to) = &rename {
                    if to.trim().is_empty() {
                        return Err(CommandError::Scene(
                            "a scene's new name cannot be empty".into(),
                        ));
                    }
                    if to != &name && c.scenes.iter().any(|s| &s.name == to) {
                        return Err(CommandError::Scene(format!(
                            "there is already a scene '{to}'"
                        )));
                    }
                }
                if let Some(t) = start
                    && t < crate::time::Time::ZERO
                {
                    return Err(CommandError::Scene(format!(
                        "scene '{name}' cannot start before 0"
                    )));
                }
                match found {
                    Some(i) => {
                        if let Some(t) = start {
                            c.scenes[i].start = t;
                        }
                        if let Some(to) = rename {
                            c.scenes[i].name = to;
                        }
                    }
                    None => {
                        let Some(t) = start else {
                            return Err(CommandError::Scene(format!(
                                "scene '{name}' is not on the timeline yet: give `start` to place it (scenes: {})",
                                names(c)
                            )));
                        };
                        if name.trim().is_empty() {
                            return Err(CommandError::Scene("a scene needs a name".into()));
                        }
                        c.scenes.push(crate::document::Scene {
                            name: rename.unwrap_or(name),
                            start: t,
                        });
                    }
                }
                c.scenes.sort_by_key(|s| s.start);
            }
            Ok(Command::SetCompValue {
                comp,
                path: "scenes".into(),
                value: before,
            })
        }

        Command::RemoveFormat { format } => {
            let index = project
                .formats
                .iter()
                .position(|f| f.id == format)
                .ok_or_else(|| CommandError::FormatNotFound(format.clone()))?;
            if project.formats.len() == 1 {
                return Err(CommandError::LastFormat);
            }
            if index == 0 {
                let next = &project.formats[1];
                crate::formats::keep_main_format_on(next.enabled, "formats", || {
                    format!(
                        "removing '{format}' would make '{}' the main format, and it is off: turn it on first (set_format_value \"enabled\": true); nothing was changed",
                        next.id
                    )
                })?;
            }
            let removed = project.formats.remove(index);
            Ok(Command::AddFormat {
                index: Some(index),
                format: Box::new(removed),
            })
        }
    }
}

fn apply_comp_value(
    project: &mut Project,
    comp: CompId,
    path: String,
    value: Value,
) -> Result<Command, CommandError> {
    <Composition as Patch>::WRITABLE.check(&path)?;
    let c = project
        .composition_mut(&comp)
        .ok_or_else(|| CommandError::CompositionNotFound(comp.clone()))?;
    let list = crate::path::removed_from(&path, &value);
    let old = crate::path::patch(
        c,
        &path,
        |json| {
            let whole = list
                .as_deref()
                .map(|l| crate::path::get(json, l).cloned().unwrap_or(Value::Null));
            let old = crate::path::set(json, &path, value)?;
            Ok(whole.unwrap_or(old))
        },
        |updated| {
            if updated.duration <= crate::time::Time::ZERO {
                return Err(CommandError::InvalidValue {
                    path: path.clone(),
                    reason: "duration must be positive".into(),
                });
            }
            updated.background.normalize();
            updated.markers.sort_by_key(|m| m.time);
            updated.scenes.sort_by_key(|s| s.start);
            Ok(())
        },
    )?;
    Ok(Command::SetCompValue {
        comp,
        path: list.unwrap_or(path),
        value: old,
    })
}

#[derive(Clone, Debug)]
struct Entry {
    label: String,
    step: Step,
}

#[derive(Clone, Debug)]
enum Step {
    /// Inverse commands in application order; applied back to front when undoing.
    Commands(Vec<Command>),
    /// The whole document before an external change or a command whose inverse cannot
    /// represent the old value exactly. Undo and redo swap it with the current document.
    Snapshot(Box<Project>),
}

impl Step {
    /// Applies the step to `project` and returns the step that reverts it.
    fn revert(self, project: &mut Project) -> Result<Step, CommandError> {
        Ok(match self {
            Step::Commands(inverses) => apply_all(project, inverses.into_iter().rev().collect())?,
            Step::Snapshot(mut snapshot) => {
                std::mem::swap(project, &mut *snapshot);
                Step::Snapshot(snapshot)
            }
        })
    }
}

/// Grouped undo/redo history. A group is a single user step
/// (e.g. one AI turn).
#[derive(Clone, Debug, Default)]
pub struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    /// Open group: all `execute` calls during it merge into a single step.
    group: Option<String>,
    /// Does the open group have an entry on the undo stack?
    group_started: bool,
}

impl History {
    /// Applies the commands atomically: if one fails, the earlier ones are undone.
    pub fn execute(
        &mut self,
        project: &mut Project,
        label: impl Into<String>,
        commands: Vec<Command>,
    ) -> Result<(), CommandError> {
        if commands.is_empty() {
            return Ok(());
        }
        let step = apply_all(project, commands)?;
        self.redo.clear();
        match &self.group {
            Some(group) => {
                let open = match self.undo.last_mut() {
                    Some(entry) if self.group_started => Some(&mut entry.step),
                    _ => None,
                };
                match open {
                    Some(open) => match (open, step) {
                        (Step::Commands(open), Step::Commands(next)) => open.extend(next),
                        (open @ Step::Commands(_), Step::Snapshot(mut before)) => {
                            // Promote the complete group, including its earlier commands.
                            if let Step::Commands(inverses) = open {
                                apply_all(&mut before, inverses.iter().rev().cloned().collect())
                                    .expect("earlier commands in the group must be reversible");
                            }
                            *open = Step::Snapshot(before);
                        }
                        // The first snapshot already precedes every later change in the group.
                        (Step::Snapshot(_), _) => {}
                    },
                    None => {
                        self.undo.push(Entry {
                            label: group.clone(),
                            step,
                        });
                        self.group_started = true;
                    }
                }
            }
            None => self.undo.push(Entry {
                label: label.into(),
                step,
            }),
        }
        Ok(())
    }

    /// Records a change that replaced the whole document outside the command path (the file
    /// was changed on disk) as one undo step. `before` is the document as it was.
    ///
    /// Earlier steps stay valid: undoing this one brings back exactly the document they
    /// were recorded against.
    pub fn record_replaced(&mut self, label: impl Into<String>, before: Project) {
        self.redo.clear();
        // An open group continues in a new entry after this one.
        self.group_started = false;
        self.undo.push(Entry {
            label: label.into(),
            step: Step::Snapshot(Box::new(before)),
        });
    }

    /// Starts a group (e.g. one AI turn). All changes until [`History::end_group`]
    /// is called become a single undo step named `label`.
    pub fn begin_group(&mut self, label: impl Into<String>) {
        self.group = Some(label.into());
        self.group_started = false;
    }

    pub fn end_group(&mut self) {
        self.group = None;
        self.group_started = false;
    }

    /// Undoes the last group; returns the group's label.
    pub fn undo(&mut self, project: &mut Project) -> Result<Option<String>, CommandError> {
        self.group_started = false;
        let Some(entry) = self.undo.pop() else {
            return Ok(None);
        };
        let label = entry.label.clone();
        let step = entry.step.revert(project)?;
        self.redo.push(Entry {
            label: entry.label,
            step,
        });
        Ok(Some(label))
    }

    pub fn redo(&mut self, project: &mut Project) -> Result<Option<String>, CommandError> {
        self.group_started = false;
        let Some(entry) = self.redo.pop() else {
            return Ok(None);
        };
        let label = entry.label.clone();
        let step = entry.step.revert(project)?;
        self.undo.push(Entry {
            label: entry.label,
            step,
        });
        Ok(Some(label))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Label of the step to be undone.
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|e| e.label.as_str())
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Labels of the undoable steps (oldest first) and of the redoable ones (next redo first).
    pub fn labels(&self) -> (Vec<&str>, Vec<&str>) {
        (
            self.undo.iter().map(|e| e.label.as_str()).collect(),
            self.redo.iter().rev().map(|e| e.label.as_str()).collect(),
        )
    }

    /// The layers the last `steps` undo steps changed, as far as their commands name them (a
    /// step kept as a whole document names none): the ids `is_layer` takes among the values
    /// of their `layer` and `id` fields.
    pub fn recent_layers(
        &self,
        steps: usize,
        is_layer: impl Fn(&str) -> bool,
    ) -> std::collections::HashSet<String> {
        fn collect(v: &serde_json::Value, out: &mut Vec<String>) {
            match v {
                serde_json::Value::Object(map) => {
                    for (k, x) in map {
                        if let ("layer" | "id", serde_json::Value::String(s)) = (k.as_str(), x) {
                            out.push(s.clone());
                        }
                        collect(x, out);
                    }
                }
                serde_json::Value::Array(items) => items.iter().for_each(|x| collect(x, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for entry in self.undo.iter().rev().take(steps) {
            if let Step::Commands(commands) = &entry.step {
                for c in commands {
                    if let Ok(v) = serde_json::to_value(c) {
                        collect(&v, &mut found);
                    }
                }
            }
        }
        found.into_iter().filter(|id| is_layer(id)).collect()
    }
}

fn apply_all(project: &mut Project, commands: Vec<Command>) -> Result<Step, CommandError> {
    let before = project.clone();
    let mut inverses = Vec::with_capacity(commands.len());
    let mut needs_snapshot = false;
    for cmd in commands {
        // SetOverride uses null to remove an entry. A stored literal null is different
        // (for example it detaches a format's parent), so an inverse null cannot restore it.
        let override_target = match &cmd {
            Command::SetOverride {
                format,
                layer,
                path,
                ..
            } => Some((format, layer, path)),
            // An existing override routes secondary-format edits through SetOverride too.
            Command::SetInFormat {
                format,
                layer,
                path,
                ..
            } if project.main_format().is_some_and(|f| &f.id != format) => {
                Some((format, layer, path))
            }
            _ => None,
        };
        if let Some((format, layer, path)) = override_target {
            needs_snapshot |= project.format(format).is_some_and(|f| {
                f.overrides
                    .iter()
                    .any(|o| &o.layer == layer && &o.path == path && o.value.is_null())
            });
        }
        match apply(project, cmd) {
            Ok(inv) => inverses.push(inv),
            Err(e) => {
                // A partial batch can include the same lossy inverse. Restore its exact
                // starting document instead of replaying inverses during rollback.
                *project = before;
                return Err(e);
            }
        }
    }
    Ok(if needs_snapshot {
        Step::Snapshot(Box::new(before))
    } else {
        Step::Commands(inverses)
    })
}
