//! Dependency copying and per-use remapping for workspace component packages.

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::bundle::{ASSETS_DIR, PROJECT_EXTENSION, SHADERS_DIR};
use crate::{Command, CompId, Composition, IdRef, LayerId, LayerKind, Project, Time};

/// The id an instance `instance` of a component gives one of the component's compositions:
/// `<instance>::comp::<id>` (the component's main one is the instance itself). Each kind has
/// its own part, so a layer and a composition of the same name never collide.
pub fn inner_comp(instance: &CompId, id: &str) -> String {
    format!("{}{id}", inner_comp_prefix(instance))
}

/// What the ids of an instance's compositions start with.
pub fn inner_comp_prefix(instance: &CompId) -> String {
    format!("{instance}::comp::")
}

/// The id an instance gives one of the component's layers: `<instance>::layer::<id>`.
pub fn inner_layer(instance: &CompId, id: &str) -> String {
    format!("{}{id}", inner_layer_prefix(instance))
}

/// What the ids of an instance's layers start with.
pub fn inner_layer_prefix(instance: &CompId) -> String {
    format!("{instance}::layer::")
}

const INNER_ASSET: &str = "::asset::";

/// The id an instance gives an asset the component brings: `<instance>::asset::<id>::<file>`.
fn inner_asset(instance: &CompId, id: &str, file: &str) -> String {
    format!("{instance}{INNER_ASSET}{id}::{file}")
}

/// Whether an asset is one a component instance brought (not one of the project's own).
pub fn is_inner_asset(id: &crate::AssetId) -> bool {
    id.0.contains(INNER_ASSET)
}

pub fn dependency_copy(root: &Path, destination: &Path, path: &str) -> Result<String, String> {
    resolve_dependency(root, Some(destination), path)
}

// A command preflight computes the same paths as a live refresh without writing files.
fn resolve_dependency(
    root: &Path,
    destination: Option<&Path>,
    path: &str,
) -> Result<String, String> {
    let source = root
        .join(path)
        .canonicalize()
        .map_err(|e| format!("{path}: {e}"))?;
    let contained = root.canonicalize().map_err(|e| e.to_string())?;
    if !source.starts_with(contained) || !source.is_file() {
        return Err(format!(
            "dependency '{path}' is not a file inside the package"
        ));
    }
    let mut file = std::fs::File::open(&source).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 65536];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    let ext = source.extension().and_then(|s| s.to_str()).unwrap_or("bin");
    let ext = if ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        ext
    } else {
        "bin"
    };
    let folder = if path
        .strip_prefix(SHADERS_DIR)
        .is_some_and(|rest| rest.starts_with('/'))
    {
        SHADERS_DIR
    } else {
        ASSETS_DIR
    };
    let relative = format!("{folder}/{:x}.{ext}", hash.finalize());
    let Some(destination) = destination else {
        return Ok(relative);
    };
    let out = destination.join(&relative);
    if !out.is_file() {
        std::fs::create_dir_all(destination.join(folder)).map_err(|e| e.to_string())?;
        crate::bundle::copy_atomic(&source, &out).map_err(|e| e.to_string())?;
    }
    Ok(relative)
}

fn change_shaders(value: &mut Value, root: &Path, dest: Option<&Path>) -> Result<(), String> {
    match value {
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some("shader")
                && let Some(name) = map.get("name").and_then(Value::as_str)
            {
                let copied = resolve_dependency(root, dest, &crate::bundle::shader_file(name))?;
                map.insert(
                    "name".into(),
                    json!(Path::new(&copied).file_stem().and_then(|s| s.to_str())),
                );
            }
            for child in map.values_mut() {
                change_shaders(child, root, dest)?;
            }
        }
        Value::Array(values) => {
            for v in values {
                change_shaders(v, root, dest)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// `inherited` is the brand kit `source` inherits from its workspace: its values are stored
/// in the package, under the source's own.
pub fn package(
    source: &Project,
    inherited: &crate::Brand,
    id: &CompId,
    range: Option<(Time, Time)>,
    include_background_audio: bool,
    root: &Path,
    destination: &Path,
) -> Result<Project, String> {
    let main = source
        .composition(id)
        .ok_or_else(|| format!("unknown composition '{id}'"))?;
    fn visit(
        source: &Project,
        id: &CompId,
        active: &mut HashSet<CompId>,
        done: &mut HashSet<CompId>,
    ) -> Result<(), String> {
        if done.contains(id) {
            return Ok(());
        }
        if !active.insert(id.clone()) {
            return Err(format!("cyclic component dependency at '{id}'"));
        }
        let c = source
            .composition(id)
            .ok_or_else(|| format!("missing composition '{id}'"))?;
        for layer in &c.layers {
            if let LayerKind::Precomp(p) = &layer.kind {
                visit(source, &p.comp, active, done)?;
            }
        }
        active.remove(id);
        done.insert(id.clone());
        Ok(())
    }
    let mut doc = source.clone();
    // A package can render apart from its workspace. Store the current brand values as
    // defaults, while retaining bindings so linked uses still follow their workspace.
    doc.brand = source.effective_brand(inherited);
    doc.main = id.clone();
    doc.storyboard.clear();
    doc.references.clear();
    doc.generators.clear();
    let duration = main.duration;
    if let Some(c) = doc.composition_mut(id) {
        c.draw_nested_background = true;
    }
    if let Some((from, to)) = range {
        if from < Time::ZERO || to <= from || to > duration {
            return Err("scene range is invalid".into());
        }
        let c = doc.composition_mut(id).expect("source composition");
        if !include_background_audio {
            if let Some(media) = c.background.media.as_mut() {
                media.volume = 0.0.into();
            }
            let ambient: HashSet<_> = c
                .layers
                .iter()
                .filter(|l| {
                    matches!(l.kind, LayerKind::Audio(_))
                        && l.start == Time::ZERO
                        && l.duration.is_none_or(|d| d >= duration)
                })
                .map(|l| l.id.clone())
                .collect();
            c.layers.retain(|l| !ambient.contains(&l.id));
        }
        let mut keep: HashSet<_> = c
            .layers
            .iter()
            .filter(|layer| layer.start < to && layer.end(duration) > from)
            .map(|layer| layer.id.clone())
            .collect();
        let siblings = crate::mask::sibling_masks(c);
        loop {
            let before = keep.len();
            for (i, layer) in c.layers.iter().enumerate() {
                if keep.contains(&layer.id) {
                    keep.extend(layer.parent.iter().cloned());
                    keep.extend(
                        crate::mask::masks_of(c, &siblings, i)
                            .into_iter()
                            .map(|m| c.layers[m].id.clone()),
                    );
                }
            }
            if keep.len() == before {
                break;
            }
        }
        c.layers.retain(|layer| keep.contains(&layer.id));
        c.motion_cues
            .retain(|cue| cue.at >= from && cue.at < to && keep.contains(&cue.audio));
        let mut wrapper = "__scene".to_string();
        while doc.composition(&wrapper.as_str().into()).is_some() {
            wrapper.push('_');
        }
        let mut layer = crate::Layer::new(
            "Scene window",
            LayerKind::Precomp(crate::PrecompLayer {
                in_point: from,
                ..crate::PrecompLayer::of(id.clone())
            }),
        );
        while doc.find_layer(&layer.id).is_some() {
            layer.id.0.push('_');
        }
        layer.duration = Some(to - from);
        // The scene shows the format's canvas, centered on it in every format, as a
        // precomp put in from the library or a workspace does (not at its corner).
        layer.layout = Some(crate::Layout::centered_on_canvas());
        let mut c: Composition = serde_json::from_value(json!({
            "id": wrapper, "duration": to-from, "background":"#00000000"
        }))
        .map_err(|e| e.to_string())?;
        c.layers.push(layer);
        doc.main = c.id.clone();
        doc.compositions.push(c);
    }
    let mut dependencies = HashSet::new();
    visit(&doc, &doc.main, &mut HashSet::new(), &mut dependencies)?;
    doc.compositions.retain(|c| dependencies.contains(&c.id));
    for c in &mut doc.compositions {
        c.component = None;
        c.component_values = None;
        c.scenes.clear();
    }
    let known: HashSet<_> = doc
        .compositions
        .iter()
        .flat_map(|c| c.layers.iter().map(|l| l.id.clone()))
        .collect();
    for f in &mut doc.formats {
        f.overrides.retain(|o| known.contains(&o.layer));
    }
    let used =
        serde_json::to_string(&(&doc.compositions, &doc.formats)).map_err(|e| e.to_string())?;
    doc.assets
        .retain(|a| used.contains(&json!(a.id).to_string()) || a.kind == crate::AssetKind::Font);
    doc.variables.retain(|v| {
        used.contains(&json!(v.id).to_string()) || used.contains(&format!("{{{{{}}}}}", v.id))
    });
    for a in &mut doc.assets {
        a.path = dependency_copy(root, destination, &a.path)?;
    }
    let mut raw = serde_json::to_value(&doc).map_err(|e| e.to_string())?;
    change_shaders(&mut raw, root, Some(destination))?;
    doc = serde_json::from_value(raw).map_err(|e| e.to_string())?;
    validate(&doc)?;
    Ok(doc)
}

fn validate(doc: &Project) -> Result<(), String> {
    // The package carries its brand values (above): it stands apart from any workspace.
    if let Some(issue) = doc.validate(crate::Brand::empty()).first() {
        Err(format!("invalid component: {issue:?}"))
    } else {
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Values {
    #[serde(default)]
    pub assets: std::collections::BTreeMap<String, crate::AssetId>,
}

fn rename(value: &mut Value, keys: &HashMap<String, String>, variables: &HashMap<String, String>) {
    match value {
        Value::String(s) => {
            if let Some(new) = keys.get(s) {
                *s = new.clone();
            }
            for (old, new) in variables {
                *s = s.replace(&format!("{{{{{old}}}}}"), &format!("{{{{{new}}}}}"));
            }
        }
        Value::Array(list) => {
            for v in list {
                rename(v, keys, variables);
            }
        }
        Value::Object(map) => {
            for (key, value) in map {
                if key == "var" {
                    if let Some(v) = value.as_str().and_then(|s| variables.get(s)) {
                        *value = json!(v);
                    }
                } else if IdRef::of_path(key).is_some()
                    || matches!(key.as_str(), "id" | "layer" | "text")
                    || !value.is_string()
                {
                    rename(value, keys, variables);
                }
            }
        }
        _ => {}
    }
}

/// `target` is the project to put the component in and the brand it inherits from its
/// workspace.
pub fn materialize(
    target: (&mut Project, &crate::Brand),
    doc: &Project,
    component: &str,
    instance: &CompId,
    name: &str,
    values: &Values,
    roots: (&Path, &Path),
) -> Result<(), String> {
    resolve(
        target,
        doc,
        component,
        instance,
        name,
        values,
        (roots.0, Some(roots.1)),
    )
}

/// `inherited` is the brand `project` inherits from its workspace: the project is judged with
/// it once the component is in, as a binding to the workspace's design system is valid there.
pub(crate) fn resolve(
    (project, inherited): (&mut Project, &crate::Brand),
    doc: &Project,
    component: &str,
    instance: &CompId,
    name: &str,
    values: &Values,
    roots: (&Path, Option<&Path>),
) -> Result<(), String> {
    let (root, destination) = roots;
    validate(doc)?;
    let mut trial = project.clone();
    let legacy = project
        .composition(instance)
        .is_some_and(|c| c.component_values.is_none());
    let mut payload = doc.clone();
    // Keep each kind's namespace separate, even when source IDs use the same spelling.
    let comp_keys: HashMap<_, _> = doc
        .compositions
        .iter()
        .map(|c| {
            (
                c.id.0.clone(),
                if c.id == doc.main {
                    instance.0.clone()
                } else {
                    inner_comp(instance, &c.id.0)
                },
            )
        })
        .collect();
    let layer_keys: HashMap<_, _> = doc
        .compositions
        .iter()
        .flat_map(|c| c.layers.iter())
        .map(|l| {
            (
                l.id.0.clone(),
                if legacy {
                    format!("{instance}-{}", l.id)
                } else {
                    inner_layer(instance, &l.id.0)
                },
            )
        })
        .collect();
    let mut asset_keys = HashMap::new();
    for a in &mut payload.assets {
        let old = a.id.0.clone();
        if let Some(id) = values.assets.get(&old) {
            if trial.asset(id).is_none_or(|asset| asset.kind != a.kind) {
                return Err(format!(
                    "replacement for '{}' is missing or has the wrong media type",
                    a.id
                ));
            }
            asset_keys.insert(old, id.0.clone());
            continue;
        }
        a.path = resolve_dependency(root, destination, &a.path)?;
        a.id = inner_asset(instance, &old, a.path.rsplit('/').next().unwrap_or(&a.path))
            .as_str()
            .into();
        asset_keys.insert(old, a.id.0.clone());
        if trial.asset(&a.id).is_none() {
            trial.assets.push(a.clone());
        }
    }
    let variable_keys: HashMap<_, _> = payload
        .variables
        .iter_mut()
        .map(|v| {
            let old = v.id.clone();
            if !legacy {
                v.id = format!("{instance}::var::{old}");
            }
            if !trial.variables.iter().any(|item| item.id == v.id) {
                trial.variables.push(v.clone());
            }
            (old, v.id.clone())
        })
        .collect();
    let mut raw = serde_json::to_value(&payload).map_err(|e| e.to_string())?;
    change_shaders(&mut raw, root, destination)?;
    let payload: Project = serde_json::from_value(raw).map_err(|e| e.to_string())?;
    let mut update = Vec::new();
    let mut owned = HashSet::new();
    let mut pending = vec![instance.clone()];
    let prefix = inner_comp_prefix(instance);
    while let Some(id) = pending.pop() {
        if let Some(comp) = project.composition(&id)
            && owned.insert(id)
        {
            pending.extend(comp.layers.iter().filter_map(|l| match &l.kind {
                LayerKind::Precomp(p) if p.comp.0.starts_with(&prefix) => Some(p.comp.clone()),
                _ => None,
            }));
        }
    }
    for id in comp_keys.values() {
        let key = id.as_str().into();
        if project.composition(&key).is_some() && !owned.contains(&key) {
            return Err(format!("component composition id '{id}' is already in use"));
        }
    }
    for c in &payload.compositions {
        let mut c_new = c.clone();
        c_new.id = comp_keys[&c.id.0].as_str().into();
        c_new.layers.clear();
        for cue in &mut c_new.motion_cues {
            if let Some(mapped) = layer_keys.get(&cue.audio.0) {
                cue.audio = mapped.as_str().into();
            }
        }
        for l in &c.layers {
            let mut raw = serde_json::to_value(l).map_err(|e| e.to_string())?;
            rename(&mut raw, &HashMap::new(), &variable_keys);
            let mut new: crate::Layer = serde_json::from_value(raw).map_err(|e| e.to_string())?;
            new.id = layer_keys[&l.id.0].as_str().into();
            new.parent = l
                .parent
                .as_ref()
                .map(|id| layer_keys[&id.0].as_str().into());
            let swap = |a: &mut crate::AssetId| {
                if let Some(new) = asset_keys.get(&a.0) {
                    *a = new.as_str().into();
                }
            };
            match &mut new.kind {
                LayerKind::Precomp(p) => {
                    p.comp = comp_keys[&p.comp.0].as_str().into();
                }
                LayerKind::Image(a) => swap(&mut a.asset),
                LayerKind::Video(a) => swap(&mut a.asset),
                LayerKind::Audio(a) => swap(&mut a.asset),
                _ => {}
            }
            c_new.layers.push(new);
        }
        if let Some(media) = &mut c_new.background.media
            && let Some(a) = asset_keys.get(&media.asset.0)
        {
            media.asset = a.as_str().into();
        }
        if c.id == doc.main {
            c_new.name = name.into();
            c_new.component = Some(component.into());
            c_new.component_values = (!legacy).then(|| values.clone());
        }
        update.push(c_new);
    }
    for format in &mut trial.formats {
        // Preserve overrides that were authored on the wrapper, outside the component.
        let prefix = inner_layer_prefix(instance);
        if !legacy {
            format.overrides.retain(|o| !o.layer.0.starts_with(&prefix));
        }
        if let Some(src) = payload
            .formats
            .iter()
            .find(|f| (f.width, f.height) == (format.width, format.height))
        {
            for entry in &src.overrides {
                if let Some(mapped) = layer_keys.get(&entry.layer.0) {
                    let mut entry = entry.clone();
                    entry.layer = mapped.as_str().into();
                    IdRef::remap(&entry.path, &mut entry.value, |kind, id| {
                        match kind {
                            IdRef::Layer => &layer_keys,
                            IdRef::Comp => &comp_keys,
                            IdRef::Asset => &asset_keys,
                        }
                        .get(id)
                        .cloned()
                    });
                    if !matches!(
                        IdRef::of_path(&entry.path),
                        Some(IdRef::Layer | IdRef::Comp)
                    ) {
                        rename(&mut entry.value, &HashMap::new(), &variable_keys);
                    }
                    if let Some(old) = format
                        .overrides
                        .iter_mut()
                        .find(|o| o.layer == entry.layer && o.path == entry.path)
                    {
                        *old = entry;
                    } else {
                        format.overrides.push(entry);
                    }
                }
            }
        }
    }
    for c in update {
        if let Some(old) = trial.composition_mut(&c.id) {
            *old = c;
        } else {
            trial.compositions.push(c);
        }
    }
    if let Some(issue) = trial.validate(inherited).first() {
        return Err(format!("invalid component: {issue:?}"));
    }
    *project = trial;
    Ok(())
}

/// The commands that put a prepared component instance (`resolved`, the project with the
/// instance's composition `instance` and what it needs) into composition `parent` from
/// `start` as a precomp: the assets, variables, compositions and format overrides the
/// project lacks, and the precomp layer. Returns them with the layer's id.
pub fn insertion(
    project: &Project,
    resolved: Project,
    instance: &CompId,
    name: &str,
    parent: &CompId,
    start: Time,
) -> Result<(Vec<Command>, LayerId), String> {
    let mut contents = Vec::new();
    for a in resolved
        .assets
        .iter()
        .filter(|a| project.asset(&a.id).is_none())
    {
        contents.push(Command::AddAsset {
            asset: Box::new(a.clone()),
        });
    }
    for c in resolved
        .compositions
        .iter()
        .filter(|c| project.composition(&c.id).is_none())
    {
        contents.push(Command::AddComposition {
            composition: Box::new(c.clone()),
        });
    }
    for format in &resolved.formats {
        let original = project.format(&format.id).expect("same format list");
        for value in &format.overrides {
            if !original.overrides.contains(value) {
                contents.push(Command::SetOverride {
                    format: format.id.clone(),
                    layer: value.layer.clone(),
                    path: value.path.clone(),
                    value: value.value.clone(),
                });
            }
        }
    }
    let length = resolved
        .composition(instance)
        .ok_or("component instance missing")?
        .duration;
    crate::insertion::precomp_insertion(
        project,
        parent,
        start,
        crate::insertion::PrecompInsertion {
            variables: &resolved.variables,
            contents,
            comp: instance.clone(),
            length,
            layer: instance.0.as_str().into(),
            name,
        },
    )
}

pub fn root(workspace: &Path, id: &str) -> PathBuf {
    workspace
        .join(crate::bundle::COMPONENTS_DIR)
        .join(format!("{id}.{PROJECT_EXTENSION}"))
}

/// Convert a prepared, validated instance update into one undoable edit.
pub fn changes(project: &Project, resolved: Project) -> Vec<Command> {
    let mut commands = Vec::new();
    for asset in resolved
        .assets
        .iter()
        .filter(|a| project.asset(&a.id).is_none())
    {
        commands.push(Command::AddAsset {
            asset: Box::new(asset.clone()),
        });
    }
    for c in resolved
        .compositions
        .iter()
        .filter(|c| project.composition(&c.id) != Some(*c))
    {
        commands.push(Command::ReplaceComposition {
            composition: Box::new(c.clone()),
        });
    }
    for format in &resolved.formats {
        let Some(old) = project.format(&format.id) else {
            continue;
        };
        for entry in &old.overrides {
            if !format
                .overrides
                .iter()
                .any(|e| e.layer == entry.layer && e.path == entry.path)
            {
                commands.push(Command::SetOverride {
                    format: format.id.clone(),
                    layer: entry.layer.clone(),
                    path: entry.path.clone(),
                    value: Value::Null,
                });
            }
        }
        for entry in &format.overrides {
            if !old.overrides.contains(entry) {
                commands.push(Command::SetOverride {
                    format: format.id.clone(),
                    layer: entry.layer.clone(),
                    path: entry.path.clone(),
                    value: entry.value.clone(),
                });
            }
        }
    }
    commands
}
