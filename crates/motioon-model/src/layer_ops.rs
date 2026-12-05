//! Layer editing operations: duplicate, split, trim left and trim right.
//!
//! No operation modifies the project; each produces the list of [`Command`]s to apply (the
//! editor and the AI tools use the same path, applied as a single undo step).
//! Operations also cover the layer's child layers (those parented to it, nested):
//! - duplicating copies the whole subtree with new IDs;
//! - splitting splits every layer spanning the cut time, and the second parts' parents are
//!   linked to the second parts; child layers starting after the cut are also moved to the
//!   second part;
//! - trimming left / right applies to every layer spanning the cut time.
//!
//! Times are in the time of the composition containing the base layer. Global timing
//! edits remove the same local interval from each format, preserving format start offsets.

use serde_json::Value;

use crate::command::{Command, LayerOverride};
use crate::document::{Composition, IdRef, Layer, LayerId, Project};
use crate::path::{LayerTree, Patch};
use crate::time::Time;
use crate::timing::{extend_layer_start, trim_layer_start};

/// The result of an operation: the commands to apply and the ID of the newly created main layer (if any).
#[derive(Debug, Clone)]
pub struct LayerEdit {
    pub commands: Vec<Command>,
    pub new_layer: Option<LayerId>,
}

fn comp_of<'a>(project: &'a Project, id: &LayerId) -> Result<&'a Composition, String> {
    project
        .find_layer(id)
        .map(|(c, _)| c)
        .ok_or_else(|| format!("layer not found: {id}"))
}

/// The layer and all its child layers (nested), in composition order.
fn subtree(comp: &Composition, root: &LayerId) -> Vec<Layer> {
    let mut ids = vec![root.clone()];
    loop {
        let before = ids.len();
        for l in &comp.layers {
            if l.parent.as_ref().is_some_and(|p| ids.contains(p)) && !ids.contains(&l.id) {
                ids.push(l.id.clone());
            }
        }
        if ids.len() == before {
            break;
        }
    }
    comp.layers
        .iter()
        .filter(|l| ids.contains(&l.id))
        .cloned()
        .collect()
}

/// Sorts so that parents come before children (so the parent is ready when inserting).
fn parents_first(mut layers: Vec<Layer>) -> Vec<Layer> {
    let mut out: Vec<Layer> = Vec::new();
    while !layers.is_empty() {
        let ready = layers
            .iter()
            .position(|l| {
                l.parent
                    .as_ref()
                    .is_none_or(|p| !layers.iter().any(|o| &o.id == p))
            })
            .unwrap_or(0);
        out.push(layers.remove(ready));
    }
    out
}

fn overrides_of(project: &Project, id: &LayerId) -> Vec<LayerOverride> {
    project
        .formats
        .iter()
        .flat_map(|f| {
            f.overrides
                .iter()
                .filter(|o| &o.layer == id)
                .map(|o| LayerOverride {
                    format: f.id.clone(),
                    path: o.path.clone(),
                    value: o.value.clone(),
                })
        })
        .collect()
}

/// The copy's id of a layer `map` copies, for an override value naming a layer.
fn copied_layer(kind: IdRef, id: &str, map: &[(LayerId, LayerId)]) -> Option<String> {
    let (_, copy) = map
        .iter()
        .find(|(old, _)| kind == IdRef::Layer && old.0 == id)?;
    Some(copy.0.clone())
}

/// Points the copies' overrides that name a copied layer at its copy.
fn remap_copied_layers(overrides: &mut [LayerOverride], map: &[(LayerId, LayerId)]) {
    for o in overrides {
        IdRef::remap(&o.path, &mut o.value, |kind, id| {
            copied_layer(kind, id, map)
        });
    }
}

/// The fields that hold layer-local times besides keyframes.
const TIMING_FIELDS: [&str; 4] = ["effects", "speed", "words", "cues"];

/// The layer's JSON with its timing fields written even where the document leaves them out at
/// their defaults, so two layers compare field by field.
fn timing_json(layer: &Layer) -> Value {
    let tree = LayerTree::of(layer);
    let mut value = tree.json().clone();
    for field in TIMING_FIELDS {
        if let Some(v) = tree.get(field) {
            value[field] = v;
        }
    }
    value
}

fn comparable_timing(layer: &Layer) -> Value {
    let mut value = timing_json(layer);
    // An effect without a start and one starting at zero have the same active interval.
    if let Some(effects) = value["effects"].as_array_mut() {
        for effect in effects {
            if effect.get("start").is_none() {
                effect["start"] = Value::from("0s");
            }
        }
    }
    value
}

fn trim_variant_start(layer: &Layer, delta: Time) -> Layer {
    let mut trimmed = trim_layer_start(layer, delta);
    if let Some(duration) = layer.duration
        && delta >= duration
    {
        // This format has already ended. Keep the shared layer valid but absent from
        // this format, instead of creating a zero-length layer or extending its content.
        trimmed.duration = Some(duration);
        trimmed.hidden = true;
    }
    trimmed
}

/// Edit the effective layer, not each override in isolation: media trim depends on its
/// format's speed, and captions/effects contain local times as well as property keyframes.
fn edited_overrides(
    project: &Project,
    layer: &Layer,
    edited: &Layer,
    edit: impl Fn(&Layer) -> Layer,
) -> Result<Vec<LayerOverride>, String> {
    let mut result = Vec::new();
    for format in &project.formats {
        let original: Vec<_> = format
            .overrides
            .iter()
            .filter(|o| o.layer == layer.id)
            .collect();
        if original.is_empty() {
            continue;
        }
        let effective = project.apply_overrides(&format.id).0;
        let (comp, index) = effective.find_layer(&layer.id).ok_or("layer not found")?;
        let before = &comp.layers[index];
        let wanted = edit(before);
        let mut inherited = project.clone();
        *inherited
            .find_layer_mut(&layer.id)
            .ok_or("layer not found")? = edited.clone();
        let mut overrides = Vec::new();
        for o in original {
            let old = LayerTree::of(before).get(&o.path);
            let new = LayerTree::of(&wanted).get(&o.path);
            let value = if old == new {
                o.value.clone()
            } else if new.is_none() && o.path.starts_with("effects.") && o.path.ends_with(".start")
            {
                Value::from("0s")
            } else {
                new.unwrap_or(Value::Null)
            };
            crate::command::apply(
                &mut inherited,
                Command::SetLayerValue {
                    layer: layer.id.clone(),
                    path: o.path.clone(),
                    value: value.clone(),
                },
            )
            .map_err(|e| e.to_string())?;
            overrides.push(LayerOverride {
                format: format.id.clone(),
                path: o.path.clone(),
                value,
            });
        }
        let (comp, index) = inherited.find_layer(&layer.id).ok_or("layer not found")?;
        let actual = comparable_timing(&comp.layers[index]);
        let desired = comparable_timing(&wanted);
        let desired_raw = timing_json(&wanted);
        for (path, value) in desired.as_object().expect("layer is an object") {
            if !<Layer as Patch>::WRITABLE.allows(path) || actual.get(path) == Some(value) {
                continue;
            }
            // Existing paths keep their inheritance. Only coupled fields that those paths
            // cannot express need another override (for example trim_in from a speed ramp).
            overrides.retain(|o| !crate::path::is_under(&o.path, path));
            overrides.push(LayerOverride {
                format: format.id.clone(),
                path: path.clone(),
                value: desired_raw[path].clone(),
            });
        }
        result.extend(overrides);
    }
    Ok(result)
}

/// An unused ID: `<root>-2`, `<root>-3`... (`taken` also counts as occupied).
fn fresh_id(project: &Project, base: &LayerId, taken: &[LayerId]) -> LayerId {
    let root = base
        .0
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .trim_end_matches('-');
    let root = if root.is_empty() { "layer" } else { root };
    let id = crate::naming::numbered_id(root, |id| {
        let id = LayerId::from(id);
        project.find_layer(&id).is_some() || taken.contains(&id)
    });
    LayerId::from(id.as_str())
}

/// Whether `t` is inside the layer (not at the ends).
fn crosses(layer: &Layer, comp: &Composition, t: Time) -> bool {
    let (s, e) = (layer.start, layer.end(comp.duration));
    t.0 > s.0 && t.0 < e.0
}

/// Whether the layer can be cut at `t` (whether the layer spans that moment).
/// A layer's position moved by `by` (px), still or keyframed (every keyframe alike), as it
/// is shown in `format` (its own override there, or the main one) when one is named: the
/// value to write to `transform.position`. Refused, with why, for a position a variable or an
/// expression decides.
pub fn nudged_position(
    project: &Project,
    layer: &LayerId,
    by: (f64, f64),
    format: Option<&crate::document::FormatId>,
) -> Result<Value, String> {
    let shown = match format {
        Some(f) => {
            if project.format(f).is_none() {
                let ids: Vec<String> = project.formats.iter().map(|f| f.id.0.clone()).collect();
                return Err(format!("unknown format '{f}'. Options: {}", ids.join(", ")));
            }
            project.apply_overrides(f).0
        }
        None => project.clone(),
    };
    let (comp, i) = shown
        .find_layer(layer)
        .ok_or_else(|| format!("no layer '{layer}'"))?;
    let position =
        serde_json::to_value(&comp.layers[i].transform.position).map_err(|e| e.to_string())?;
    let shift = |v: &Value| -> Option<Value> {
        let a = v.as_array()?;
        Some(serde_json::json!([
            a.first()?.as_f64()? + by.0,
            a.get(1)?.as_f64()? + by.1
        ]))
    };
    let moved = match &position {
        Value::Array(_) => shift(&position),
        Value::Object(map) if map.contains_key("keyframes") => {
            let mut out = position.clone();
            let mut ok = true;
            if let Some(keys) = out["keyframes"].as_array_mut() {
                for key in keys.iter_mut() {
                    match shift(&key["v"]) {
                        Some(v) => key["v"] = v,
                        None => ok = false,
                    }
                }
            }
            ok.then_some(out)
        }
        _ => None,
    };
    moved.ok_or_else(|| {
        format!(
            "'{layer}''s position is bound ({position}): a variable or an expression decides it, so it can't be moved by an amount; change what it is bound to"
        )
    })
}

pub fn can_cut(project: &Project, layer: &LayerId, t: Time) -> bool {
    let Ok(comp) = comp_of(project, layer) else {
        return false;
    };
    comp.layer(layer).is_some_and(|l| crosses(l, comp, t))
}

/// Commands that insert new layers in order: each copy goes directly above its original.
/// `pairs`: (original ID, layer to insert, overrides) — parent first.
fn add_after_originals(
    comp: &Composition,
    pairs: Vec<(LayerId, Layer, Vec<LayerOverride>)>,
) -> Vec<Command> {
    // Indices shift during insertion; find the right index by simulating the list.
    let mut order: Vec<LayerId> = comp.layers.iter().map(|l| l.id.clone()).collect();
    pairs
        .into_iter()
        .map(|(orig, layer, overrides)| {
            let at = order
                .iter()
                .position(|id| *id == orig)
                .map_or(order.len(), |i| i + 1);
            order.insert(at, layer.id.clone());
            Command::AddLayer {
                comp: comp.id.clone(),
                index: Some(at),
                layer: Box::new(layer),
                overrides,
            }
        })
        .collect()
}

/// Duplicates the layer together with its child layers (copies go directly above the originals).
pub fn duplicate(project: &Project, layer: &LayerId) -> Result<LayerEdit, String> {
    let comp = comp_of(project, layer)?;
    let tree = parents_first(subtree(comp, layer));
    let mut taken: Vec<LayerId> = Vec::new();
    let mut map: Vec<(LayerId, LayerId)> = Vec::new();
    for l in &tree {
        let id = fresh_id(project, &l.id, &taken);
        taken.push(id.clone());
        map.push((l.id.clone(), id));
    }
    let mapped = |id: &LayerId| map.iter().find(|(o, _)| o == id).map(|(_, n)| n.clone());
    let pairs = tree
        .iter()
        .map(|l| {
            let mut copy = l.clone();
            copy.id = mapped(&l.id).expect("just mapped");
            if let Some(p) = &l.parent {
                copy.parent = Some(mapped(p).unwrap_or_else(|| p.clone()));
            }
            if &l.id == layer && !copy.name.is_empty() {
                copy.name = format!("{} copy", copy.name);
            }
            let mut overrides = overrides_of(project, &l.id);
            remap_copied_layers(&mut overrides, &map);
            (l.id.clone(), copy, overrides)
        })
        .collect();
    Ok(LayerEdit {
        commands: add_after_originals(comp, pairs),
        new_layer: mapped(layer),
    })
}

fn set_duration(layer: &Layer, end: Time) -> Command {
    Command::SetLayerValue {
        layer: layer.id.clone(),
        path: "duration".into(),
        value: Value::from(Time(end.0 - layer.start.0).to_string()),
    }
}

/// Splits the layer (and its child layers spanning the cut time) at `t`. The second part
/// continues as a new layer from where it left off; the look doesn't change.
pub fn split(project: &Project, layer: &LayerId, t: Time) -> Result<LayerEdit, String> {
    let comp = comp_of(project, layer)?;
    let root = comp.layer(layer).ok_or("layer not found")?;
    if !crosses(root, comp, t) {
        return Err("playhead is not inside the layer".into());
    }
    let tree = parents_first(subtree(comp, layer));
    let cut: Vec<&Layer> = tree.iter().filter(|l| crosses(l, comp, t)).collect();

    let mut taken: Vec<LayerId> = Vec::new();
    let mut map: Vec<(LayerId, LayerId)> = Vec::new();
    for l in &cut {
        let id = fresh_id(project, &l.id, &taken);
        taken.push(id.clone());
        map.push((l.id.clone(), id));
    }
    let mapped = |id: &LayerId| map.iter().find(|(o, _)| o == id).map(|(_, n)| n.clone());

    let mut commands = Vec::new();
    for l in &cut {
        commands.extend(trim_end_one(project, l, Time(t.0 - l.start.0))?);
        // A cut is not an end: the first part goes on into the second, which takes the
        // transition out, and starts with no transition in.
        if l.transition_out.is_some() {
            commands.push(Command::SetLayerValue {
                layer: l.id.clone(),
                path: "transition_out".into(),
                value: Value::Null,
            });
        }
    }
    let pairs = cut
        .iter()
        .map(|l| {
            let d = Time(t.0 - l.start.0);
            let mut second = trim_layer_start(l, d);
            second.transition_in = None;
            let mut overrides = edited_overrides(project, l, &second, |variant| {
                trim_variant_start(variant, d)
            })?;
            second.id = mapped(&l.id).expect("just mapped");
            if let Some(p) = &l.parent {
                second.parent = Some(mapped(p).unwrap_or_else(|| p.clone()));
            }
            remap_copied_layers(&mut overrides, &map);
            Ok((l.id.clone(), second, overrides))
        })
        .collect::<Result<Vec<_>, String>>()?;
    commands.extend(add_after_originals(comp, pairs));
    // Child layers starting after the cut move to their parent's second part.
    for l in &tree {
        if l.start.0 >= t.0 {
            if let Some(p) = &l.parent
                && let Some(np) = mapped(p)
            {
                commands.push(Command::SetLayerValue {
                    layer: l.id.clone(),
                    path: "parent".into(),
                    value: Value::from(np.0.clone()),
                });
            }
            for mut o in overrides_of(project, &l.id) {
                if IdRef::remap(&o.path, &mut o.value, |kind, id| {
                    copied_layer(kind, id, &map)
                }) {
                    commands.push(Command::SetOverride {
                        format: o.format,
                        layer: l.id.clone(),
                        path: o.path,
                        value: o.value,
                    });
                }
            }
        }
    }
    Ok(LayerEdit {
        commands,
        new_layer: mapped(layer),
    })
}

/// Commands that write trimming `d` off a single layer's start (changed fields and overrides).
fn trim_start_one(project: &Project, layer: &Layer, d: Time) -> Result<Vec<Command>, String> {
    rewrite_one(project, layer, &trim_layer_start(layer, d), |variant| {
        trim_variant_start(variant, d)
    })
}

fn trim_end_one(project: &Project, layer: &Layer, duration: Time) -> Result<Vec<Command>, String> {
    let edit = |variant: &Layer| {
        let mut out = variant.clone();
        out.duration = Some(
            variant
                .duration
                .map_or(duration, |existing| existing.min(duration)),
        );
        out
    };
    rewrite_one(project, layer, &edit(layer), edit)
}

/// Commands that turn the layer into `new`: changed top-level fields are written one by one,
/// formats are transformed as effective layers, preserving their relative timing and overrides.
fn rewrite_one(
    project: &Project,
    layer: &Layer,
    new_layer: &Layer,
    edit: impl Fn(&Layer) -> Layer,
) -> Result<Vec<Command>, String> {
    let (Ok(Value::Object(old)), Ok(Value::Object(new))) =
        (serde_json::to_value(layer), serde_json::to_value(new_layer))
    else {
        return Ok(Vec::new());
    };
    let skip = |k: &str| !<Layer as Patch>::WRITABLE.allows(k);
    let mut commands: Vec<Command> = new
        .iter()
        .filter(|(k, v)| !skip(k) && old.get(*k) != Some(*v))
        .map(|(k, v)| Command::SetLayerValue {
            layer: layer.id.clone(),
            path: k.clone(),
            value: v.clone(),
        })
        .collect();
    // Fields absent from the new state are cleared.
    commands.extend(
        old.keys()
            .filter(|k| !new.contains_key(*k) && !skip(k))
            .map(|k| Command::SetLayerValue {
                layer: layer.id.clone(),
                path: k.clone(),
                value: Value::Null,
            }),
    );
    let previous = overrides_of(project, &layer.id);
    let updated = edited_overrides(project, layer, new_layer, edit)?;
    // Remove replaced nested paths before writing a containing override, so their order
    // cannot override the newly calculated field on the next load.
    for o in &previous {
        if !updated
            .iter()
            .any(|u| u.format == o.format && u.path == o.path)
        {
            commands.push(Command::SetOverride {
                format: o.format.clone(),
                layer: layer.id.clone(),
                path: o.path.clone(),
                value: Value::Null,
            });
        }
    }
    for o in updated {
        if !previous
            .iter()
            .any(|p| p.format == o.format && p.path == o.path && p.value == o.value)
        {
            commands.push(Command::SetOverride {
                format: o.format,
                layer: layer.id.clone(),
                path: o.path,
                value: o.value,
            });
        }
    }
    Ok(commands)
}

/// Drops the part of the layer (and its child layers spanning `t`) before `t`.
pub fn trim_start(project: &Project, layer: &LayerId, t: Time) -> Result<LayerEdit, String> {
    let comp = comp_of(project, layer)?;
    let root = comp.layer(layer).ok_or("layer not found")?;
    if !crosses(root, comp, t) {
        return Err("playhead is not inside the layer".into());
    }
    let mut commands = Vec::new();
    for l in subtree(comp, layer).iter().filter(|l| crosses(l, comp, t)) {
        commands.extend(trim_start_one(project, l, Time(t.0 - l.start.0))?);
    }
    Ok(LayerEdit {
        commands,
        new_layer: None,
    })
}

/// Drops the part of the layer (and its child layers spanning `t`) after `t`.
pub fn trim_end(project: &Project, layer: &LayerId, t: Time) -> Result<LayerEdit, String> {
    let comp = comp_of(project, layer)?;
    let root = comp.layer(layer).ok_or("layer not found")?;
    if !crosses(root, comp, t) {
        return Err("playhead is not inside the layer".into());
    }
    let mut commands = Vec::new();
    for l in subtree(comp, layer).iter().filter(|l| crosses(l, comp, t)) {
        commands.extend(trim_end_one(project, l, Time(t.0 - l.start.0))?);
    }
    Ok(LayerEdit {
        commands,
        new_layer: None,
    })
}

/// Moves the audio of a video layer with sound to a separate audio layer: the new layer carries
/// the same file, start, duration, trim, loop, and volume (with its animation), and the video's
/// own audio is muted. The new layer is placed directly below the video.
pub fn detach_audio(project: &Project, layer: &LayerId) -> Result<LayerEdit, String> {
    use crate::document::{AudioLayer, LayerKind};
    let comp = comp_of(project, layer)?;
    let index = comp
        .layers
        .iter()
        .position(|l| &l.id == layer)
        .ok_or("layer not found")?;
    let video = &comp.layers[index];
    let LayerKind::Video(v) = &video.kind else {
        return Err("only video layers can have their audio detached".into());
    };
    let has_audio = project.asset(&v.asset).is_some_and(|a| a.has_sound());
    if !has_audio {
        return Err("this video has no audio".into());
    }
    if v.volume == crate::property::Property::Static(0.0) {
        return Err("the video is already muted (its audio may already be detached)".into());
    }
    let name = if video.name.is_empty() {
        format!("{} (audio)", video.id)
    } else {
        format!("{} (audio)", video.name)
    };
    let mut audio = Layer::new(
        name,
        LayerKind::Audio(AudioLayer {
            asset: v.asset.clone(),
            trim_in: v.trim_in,
            looping: v.looping,
            speed: v.speed.clone(),
            keep_pitch: v.keep_pitch,
            pitch: v.pitch,
            beats: v.beats.clone(),
            eq: v.eq,
            compressor: v.compressor,
            reverb: v.reverb,
            volume: v.volume.clone(),
            fade_in: v.fade_in,
            fade_out: v.fade_out,
            fade_in_ease: v.fade_in_ease,
            fade_out_ease: v.fade_out_ease,
        }),
    );
    let wanted: LayerId = format!("{}-audio", layer.0).as_str().into();
    audio.id = if project.find_layer(&wanted).is_none() {
        wanted
    } else {
        fresh_id(project, &wanted, &[])
    };
    audio.start = video.start;
    audio.duration = video.duration;
    let id = audio.id.clone();
    Ok(LayerEdit {
        commands: vec![
            Command::AddLayer {
                comp: comp.id.clone(),
                index: Some(index),
                layer: Box::new(audio),
                overrides: Vec::new(),
            },
            Command::SetLayerValue {
                layer: video.id.clone(),
                path: "volume".into(),
                value: Value::from(0.0),
            },
        ],
        new_layer: Some(id),
    })
}

/// Minimum layer duration (one frame at 30 fps).
const MIN_LEN: Time = Time(crate::time::FLICKS_PER_SECOND / 30);

/// How far non-looping video and audio can reach, in layer time at its speed: before its
/// start (the trimmed part of the source) and after it (what is left of the source).
fn media_room(project: &Project, layer: &Layer) -> Option<(Time, Time)> {
    let clip = layer.clip()?;
    let (asset, trim, speed) = (clip.asset, clip.trim_in, clip.speed);
    if clip.looping {
        return None;
    }
    let total = project.asset(asset)?.duration?;
    let left = (total.0 - trim.0).max(0);
    let first = crate::SPEED.clamp(speed.sample(Time::ZERO));
    let before = if first > 0.0 {
        Time::from_secs_f64(trim.as_secs_f64() / first)
    } else {
        Time::ZERO
    };
    let reach = Time(left).as_secs_f64();
    // Long enough a map for the source to run out at the slowest speed it is sure to reach.
    let map = crate::SpeedMap::new(speed, reach / first.max(0.05) + 1.0);
    let after = map
        .local(reach)
        .map_or(Time(i64::MAX / 4), Time::from_secs_f64);
    Some((before, after))
}

/// Moves the layer's start to `t` while its end stays put (trimming or extending from the left
/// edge). Inward: like trim left (with child layers). Outward: the content stays in place, and for
/// video and audio the previously trimmed part comes back (at most up to the start of the source).
/// The time is clamped to the limits; returns an empty command list if nothing changes.
pub fn set_in(project: &Project, layer: &LayerId, t: Time) -> Result<LayerEdit, String> {
    let comp = comp_of(project, layer)?;
    let l = comp.layer(layer).ok_or("layer not found")?;
    let (s, e) = (l.start, l.end(comp.duration));
    let mut t = Time(t.0.min(e.0 - MIN_LEN.0).max(0));
    if let Some((trim, _)) = media_room(project, l) {
        t = Time(t.0.max(s.0 - trim.0));
    }
    let commands = if t.0 > s.0 {
        return trim_start(project, layer, t);
    } else if t.0 < s.0 {
        let d = Time(s.0 - t.0);
        rewrite_one(project, l, &extend_layer_start(l, d), |variant| {
            extend_layer_start(variant, d)
        })?
    } else {
        Vec::new()
    };
    Ok(LayerEdit {
        commands,
        new_layer: None,
    })
}

/// Moves the layer's end to `t` (trimming or extending from the right edge). Inward: like trim
/// right (with child layers). Outward: up to the end of the composition and, for non-looping
/// media, the end of the source.
pub fn set_out(project: &Project, layer: &LayerId, t: Time) -> Result<LayerEdit, String> {
    let comp = comp_of(project, layer)?;
    let l = comp.layer(layer).ok_or("layer not found")?;
    let (s, e) = (l.start, l.end(comp.duration));
    let mut t = Time(t.0.max(s.0 + MIN_LEN.0).min(comp.duration.0));
    if let Some((_, room)) = media_room(project, l) {
        t = Time(t.0.min(s.0 + room.0));
    }
    let commands = if t.0 < e.0 {
        return trim_end(project, layer, t);
    } else if t.0 > e.0 {
        vec![set_duration(l, t)]
    } else {
        Vec::new()
    };
    Ok(LayerEdit {
        commands,
        new_layer: None,
    })
}

/// The layer's new place in the draw order.
#[derive(Debug, Clone, PartialEq)]
pub enum Reorder {
    /// One forward (above the layer above it).
    Forward,
    Backward,
    ToFront,
    ToBack,
    /// Directly in front of (`true`) or behind (`false`) another layer.
    Next(LayerId, bool),
}

/// Moves the layer together with its child layers (as a block, keeping their relative order) in
/// the draw order. The start of the list is the back, the end is the front. Returns empty if nothing changes.
pub fn reorder(project: &Project, layer: &LayerId, to: Reorder) -> Result<LayerEdit, String> {
    let comp = comp_of(project, layer)?;
    let block: Vec<LayerId> = subtree(comp, layer).into_iter().map(|l| l.id).collect();
    let order: Vec<LayerId> = comp.layers.iter().map(|l| l.id.clone()).collect();
    let rest: Vec<LayerId> = order
        .iter()
        .filter(|id| !block.contains(id))
        .cloned()
        .collect();
    // The block's current place: the number of (non-block) layers in front of it.
    let first = order
        .iter()
        .position(|id| block.contains(id))
        .ok_or("layer not found")?;
    let here = order[..first]
        .iter()
        .filter(|id| !block.contains(id))
        .count();
    let at = match to {
        Reorder::Forward => (here + 1).min(rest.len()),
        Reorder::Backward => here.saturating_sub(1),
        Reorder::ToFront => rest.len(),
        Reorder::ToBack => 0,
        Reorder::Next(anchor, in_front) => {
            if block.contains(&anchor) {
                here
            } else {
                let p = rest
                    .iter()
                    .position(|id| *id == anchor)
                    .ok_or_else(|| format!("layer not found: {anchor}"))?;
                if in_front { p + 1 } else { p }
            }
        }
    };
    let mut target = rest;
    for (k, id) in block.iter().enumerate() {
        target.insert(at + k, id.clone());
    }
    // Reach the target order with MoveLayer steps (each step simulating the list).
    let mut current = order;
    let mut commands = Vec::new();
    for (i, id) in target.iter().enumerate() {
        if current[i] != *id {
            let from = current.iter().position(|x| x == id).expect("same layers");
            let moved = current.remove(from);
            current.insert(i, moved);
            commands.push(Command::MoveLayer {
                layer: id.clone(),
                index: i,
            });
        }
    }
    Ok(LayerEdit {
        commands,
        new_layer: None,
    })
}

// ---- Multiple layers ----

/// Removes from the selection layers whose (nested) parent is also selected, so operations that
/// cover the subtree (duplicate, reorder, move) don't process the same layer twice. Order is kept.
pub fn top_level(project: &Project, ids: &[LayerId]) -> Vec<LayerId> {
    let ancestor_selected = |id: &LayerId| {
        let Some((comp, _)) = project.find_layer(id) else {
            return false;
        };
        let mut cur = comp.layer(id).and_then(|l| l.parent.clone());
        let mut guard = 0;
        while let Some(p) = cur {
            if ids.contains(&p) {
                return true;
            }
            guard += 1;
            if guard > comp.layers.len() {
                break;
            }
            cur = comp.layer(&p).and_then(|l| l.parent.clone());
        }
        false
    };
    ids.iter()
        .filter(|id| !ancestor_selected(id))
        .cloned()
        .collect()
}

/// Applies the same operation to the layers in turn: each layer's commands are produced from the
/// result of the previous one, and all become a single undo step. Newly created layers are returned too.
pub fn for_each(
    project: &Project,
    ids: &[LayerId],
    op: impl Fn(&Project, &LayerId) -> Result<LayerEdit, String>,
) -> Result<(Vec<Command>, Vec<LayerId>), String> {
    let mut trial = project.clone();
    let mut commands = Vec::new();
    let mut created = Vec::new();
    for id in ids {
        if trial.find_layer(id).is_none() {
            continue;
        }
        let edit = op(&trial, id)?;
        for c in &edit.commands {
            crate::command::apply(&mut trial, c.clone()).map_err(|e| e.to_string())?;
        }
        commands.extend(edit.commands);
        created.extend(edit.new_layer);
    }
    Ok((commands, created))
}

/// Deletes the layers; child layers are deleted before their parents. A parent with an unselected
/// child layer can't be deleted (the command fails).
pub fn remove(project: &Project, ids: &[LayerId]) -> Result<LayerEdit, String> {
    let depth = |id: &LayerId| {
        let Some((comp, _)) = project.find_layer(id) else {
            return 0;
        };
        let mut d = 0;
        let mut cur = comp.layer(id).and_then(|l| l.parent.clone());
        while let Some(p) = cur {
            d += 1;
            if d > comp.layers.len() {
                break;
            }
            cur = comp.layer(&p).and_then(|l| l.parent.clone());
        }
        d
    };
    let mut order: Vec<LayerId> = ids
        .iter()
        .filter(|id| project.find_layer(id).is_some())
        .cloned()
        .collect();
    order.sort_by_key(|id| std::cmp::Reverse(depth(id)));
    order.dedup();
    let commands: Vec<Command> = order
        .into_iter()
        .map(|layer| Command::RemoveLayer { layer })
        .collect();
    // Check up front whether it can be applied (e.g. an unselected child layer).
    let mut trial = project.clone();
    for c in &commands {
        crate::command::apply(&mut trial, c.clone()).map_err(|e| e.to_string())?;
    }
    Ok(LayerEdit {
        commands,
        new_layer: None,
    })
}

/// Deletes the layers and closes the gap they leave. The gap is the time covered by the deleted
/// layers (those with a set duration) that no other layer partially spans: layers that fully
/// cover the gap (background, music) don't count as obstacles and are shortened if their duration
/// is set. Layers starting after the gap shift earlier by the gap's length, and the composition
/// gets that much shorter. For removing one of several back-to-back scenes.
pub fn ripple_delete(project: &Project, ids: &[LayerId]) -> Result<LayerEdit, String> {
    let first = ids.first().ok_or("no layer selected")?;
    let comp_id = comp_of(project, first)?.id.clone();
    let comp = project
        .composition(&comp_id)
        .ok_or("composition not found")?;
    // Deleted ranges (only those with a set duration), merged.
    let mut gaps: Vec<(Time, Time)> = ids
        .iter()
        .filter_map(|id| comp.layer(id))
        .filter(|l| l.duration.is_some())
        .map(|l| {
            let (a, b) = (l.start, l.end(comp.duration));
            (a, b.min(comp.duration))
        })
        .filter(|(a, b)| b > a)
        .collect();
    gaps.sort();
    let mut merged: Vec<(Time, Time)> = Vec::new();
    for (a, b) in gaps {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }

    let removal = remove(project, ids)?;
    let mut trial = project.clone();
    let mut commands = Vec::new();
    for c in removal.commands {
        crate::command::apply(&mut trial, c.clone()).map_err(|e| e.to_string())?;
        commands.push(c);
    }
    // Remove from the gaps the parts that remaining layers partially span.
    let mut free: Vec<(Time, Time)> = Vec::new();
    {
        let comp = trial.composition(&comp_id).expect("just found");
        for (a, b) in merged {
            let mut blocks: Vec<(Time, Time)> = comp
                .layers
                .iter()
                .map(|l| (l.start, l.end(comp.duration)))
                .filter(|&(s, e)| s < b && e > a && !(s <= a && e >= b))
                .collect();
            blocks.sort();
            let mut cur = a;
            for (s, e) in blocks {
                if s > cur {
                    free.push((cur, s.min(b)));
                }
                cur = cur.max(e);
                if cur >= b {
                    break;
                }
            }
            if cur < b {
                free.push((cur, b));
            }
        }
    }
    // Back to front: closing an earlier gap doesn't disturb the times of later ones.
    free.sort();
    for (a, b) in free.into_iter().rev() {
        let comp = trial.composition(&comp_id).expect("just found");
        let len = Time(b.0 - a.0);
        let mut step = Vec::new();
        for l in &comp.layers {
            let (s, e) = (l.start, l.end(comp.duration));
            if s >= b {
                step.push(Command::SetLayerValue {
                    layer: l.id.clone(),
                    path: "start".into(),
                    value: Value::from(Time(s.0 - len.0).to_string()),
                });
            } else if s <= a && e >= b && l.duration.is_some() {
                step.push(set_duration(l, Time(e.0 - len.0)));
            }
        }
        step.extend(scenes_without(comp, a, b));
        // The composition stays at least one frame (1/60 s) long.
        let new_duration = Time((comp.duration.0 - len.0).max(Time::from_millis(17).0));
        step.push(Command::SetCompValue {
            comp: comp_id.clone(),
            path: "duration".into(),
            value: Value::from(new_duration.to_string()),
        });
        for c in step {
            crate::command::apply(&mut trial, c.clone()).map_err(|e| e.to_string())?;
            commands.push(c);
        }
    }
    Ok(LayerEdit {
        commands,
        new_layer: None,
    })
}

/// The saved beats of a video or audio layer on its composition's timeline (seconds), where
/// they play now: through its in-point, speed and loop, within the time it is shown.
pub fn beat_times(project: &Project, layer: &LayerId) -> Vec<f64> {
    let Some((comp, i)) = project.find_layer(layer) else {
        return Vec::new();
    };
    let l = &comp.layers[i];
    let Some(clip) = l.clip() else {
        return Vec::new();
    };
    let (beats, trim, speed, looping, asset) = (
        clip.beats,
        clip.trim_in,
        clip.speed,
        clip.looping,
        clip.asset,
    );
    if beats.is_empty() {
        return Vec::new();
    }
    let (s, e) = (l.start, l.end(comp.duration));
    let length = Time(e.0 - s.0).as_secs_f64();
    let map = crate::SpeedMap::new(speed, length);
    let played = map.source(length);
    let source = project
        .asset(asset)
        .and_then(|a| a.duration)
        .map(|d| d.as_secs_f64());
    let repeats = match source {
        Some(len) if looping && len > 0.0 => {
            ((trim.as_secs_f64() + played) / len).ceil() as usize + 1
        }
        _ => 1,
    };
    let mut out = Vec::new();
    for r in 0..repeats {
        for b in beats {
            let from_in = b + r as f64 * source.unwrap_or(0.0) - trim.as_secs_f64();
            if from_in < -1e-6 {
                continue;
            }
            if let Some(local) = map.local(from_in).filter(|t| *t < length) {
                out.push(s.as_secs_f64() + local);
            }
        }
    }
    out.sort_by(f64::total_cmp);
    out
}

/// How a layer moves on the beat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeatStyle {
    /// Grows a little and settles.
    Pulse,
    /// Jumps up and comes down.
    Bounce,
    /// A short shake sideways.
    Shake,
    /// Dims for a moment.
    Blink,
}

crate::names::named!(all BeatStyle {
    Pulse => "pulse", "Pulse", "grows a little and settles";
    Bounce => "bounce", "Bounce", "jumps up and comes down";
    Shake => "shake", "Shake", "a short shake sideways";
    Blink => "blink", "Blink", "dims for a moment";
});

impl BeatStyle {
    pub fn from_name(name: &str) -> Result<Self, String> {
        Self::from_id(name)
            .ok_or_else(|| format!("unknown beat style '{name}'. Options: {}", Self::options()))
    }

    /// How much, unless given: scale share, pixels or opacity taken away.
    pub fn default_amount(self) -> f64 {
        match self {
            BeatStyle::Pulse => 0.08,
            BeatStyle::Bounce => 30.0,
            BeatStyle::Shake => 14.0,
            BeatStyle::Blink => 0.6,
        }
    }
}

/// Keyframes that move `layer` on every `every`-th beat of `music` (its saved beats) while it
/// is shown: one undo step. The property it moves (scale, position or opacity) must not be
/// animated already; its still value is where it comes back to.
pub fn beat_sync(
    project: &Project,
    layer: &LayerId,
    music: &LayerId,
    style: BeatStyle,
    every: usize,
    amount: Option<f64>,
) -> Result<LayerEdit, String> {
    let comp = comp_of(project, layer)?;
    let l = comp.layer(layer).ok_or("layer not found")?;
    let beats = beat_times(project, music);
    if beats.is_empty() {
        return Err(format!(
            "'{music}' has no saved beats: run analyze_beats(layer: \"{music}\") first"
        ));
    }
    let (s, e) = (l.start, l.end(comp.duration));
    let every = every.max(1);
    let amount = amount.unwrap_or(style.default_amount());
    let path = match style {
        BeatStyle::Pulse => "transform.scale",
        BeatStyle::Bounce | BeatStyle::Shake => "transform.position",
        BeatStyle::Blink => "opacity",
    };
    let still = crate::inspect::layer_value(l, path).ok_or("no such value")?;
    if still.get("keyframes").is_some() {
        return Err(format!(
            "'{layer}' already has keyframes on {path}: move it on the beat with another style, or remove them first"
        ));
    }
    let fmt = |t: f64| Time::from_secs_f64(t.max(0.0)).to_string();
    let mut keys = vec![serde_json::json!({"t": "0s", "v": still})];
    let hit = 0.03;
    let settle = 0.2;
    for b in beats.iter().step_by(every) {
        let local = b - s.as_secs_f64();
        if local < hit || *b >= e.as_secs_f64() {
            continue;
        }
        let peak = match style {
            BeatStyle::Pulse => {
                let v: Vec<f64> = serde_json::from_value(still.clone()).unwrap_or(vec![1.0, 1.0]);
                serde_json::json!([v[0] * (1.0 + amount), v[1] * (1.0 + amount)])
            }
            BeatStyle::Bounce => {
                let v: Vec<f64> = serde_json::from_value(still.clone()).unwrap_or(vec![0.0, 0.0]);
                serde_json::json!([v[0], v[1] - amount])
            }
            BeatStyle::Shake => {
                let v: Vec<f64> = serde_json::from_value(still.clone()).unwrap_or(vec![0.0, 0.0]);
                serde_json::json!([v[0] + amount, v[1]])
            }
            BeatStyle::Blink => {
                let v = still.as_f64().unwrap_or(1.0);
                serde_json::json!((v * (1.0 - amount)).max(0.0))
            }
        };
        keys.push(serde_json::json!({"t": fmt(local - hit), "v": still}));
        keys.push(serde_json::json!({"t": fmt(local), "v": peak, "ease": "easeOutCubic"}));
        if style == BeatStyle::Shake {
            let v: Vec<f64> = serde_json::from_value(still.clone()).unwrap_or(vec![0.0, 0.0]);
            keys.push(serde_json::json!({"t": fmt(local + settle * 0.35), "v": [v[0] - amount * 0.6, v[1]], "ease": "easeOutCubic"}));
        }
        keys.push(serde_json::json!({"t": fmt(local + settle), "v": still}));
    }
    if keys.len() == 1 {
        return Err(format!(
            "no beat of '{music}' falls while '{layer}' is shown"
        ));
    }
    // Keyframes in order; a beat closer than the settle time to the next one overlaps it,
    // so later keys win.
    keys.sort_by(|a, b| {
        let t = |k: &serde_json::Value| crate::path::key_time(k).unwrap_or(Time::ZERO);
        t(a).cmp(&t(b))
    });
    keys.dedup_by(|a, b| a["t"] == b["t"]);
    Ok(LayerEdit {
        commands: vec![Command::SetLayerValue {
            layer: layer.clone(),
            path: path.into(),
            value: serde_json::json!({ "keyframes": keys }),
        }],
        new_layer: None,
    })
}

/// The command that moves a composition's storyboard scenes when the time from `a` to `b`
/// is taken out: later scenes move earlier with what follows them, and a scene that began
/// inside the cut begins where it was. `None` when no scene moves.
fn scenes_without(comp: &Composition, a: Time, b: Time) -> Option<Command> {
    let len = Time(b.0 - a.0);
    let mut scenes = comp.scenes.clone();
    for s in &mut scenes {
        s.start = if s.start <= a {
            s.start
        } else if s.start >= b {
            Time(s.start.0 - len.0)
        } else {
            a
        };
    }
    (scenes != comp.scenes).then(|| Command::SetCompValue {
        comp: comp.id.clone(),
        path: "scenes".into(),
        value: serde_json::to_value(&scenes).expect("scenes are serializable"),
    })
}

/// Takes the time from `a` to `b` out of a composition (see `cut_ranges`).
fn remove_time(
    project: &Project,
    comp_id: &crate::document::CompId,
    a: Time,
    b: Time,
) -> Result<LayerEdit, String> {
    let comp = project
        .composition(comp_id)
        .ok_or("composition not found")?;
    let len = Time(b.0 - a.0);
    let map = |t: Time| {
        if t <= a {
            t
        } else if t >= b {
            Time(t.0 - len.0)
        } else {
            a
        }
    };
    let frame = Time::from_millis(17);
    let mut commands = Vec::new();
    for l in &comp.layers {
        let (s, e) = (l.start, l.end(comp.duration));
        let start = map(s);
        if start != s {
            commands.push(Command::SetLayerValue {
                layer: l.id.clone(),
                path: "start".into(),
                value: Value::from(start.to_string()),
            });
        }
        if let Some(d) = l.duration {
            // One that starts inside the cut keeps its length; others lose what was cut.
            let end = if s > a && s < b {
                start + d
            } else {
                map(e).max(start + frame)
            };
            if Time(end.0 - start.0) != d {
                commands.push(Command::SetLayerValue {
                    layer: l.id.clone(),
                    path: "duration".into(),
                    value: Value::from(Time(end.0 - start.0).to_string()),
                });
            }
        }
        if let crate::document::LayerKind::Captions(c) = &l.kind {
            let words: Vec<crate::captions::CaptionWord> = c
                .words
                .iter()
                .filter(|w| {
                    // Words said inside the cut are cut with it.
                    let at = s + w.t;
                    !(at >= a && at + w.d <= b)
                })
                .map(|w| crate::captions::CaptionWord {
                    t: Time(map(s + w.t).0 - start.0).max(Time::ZERO),
                    ..w.clone()
                })
                .collect();
            if words != c.words {
                commands.push(Command::SetLayerValue {
                    layer: l.id.clone(),
                    path: "words".into(),
                    value: serde_json::to_value(&words).map_err(|e| e.to_string())?,
                });
            }
        }
    }
    commands.extend(scenes_without(comp, a, b));
    commands.push(Command::SetCompValue {
        comp: comp_id.clone(),
        path: "duration".into(),
        value: Value::from(Time((comp.duration.0 - len.0).max(frame.0)).to_string()),
    });
    Ok(LayerEdit {
        commands,
        new_layer: None,
    })
}

/// Sets the playback speed of a video or audio layer (a number, or keyframes for a ramp) and
/// makes it as long as it takes to play the same part of its source at the new speed, so the
/// clip still ends where it did in the source. One undo step.
pub fn set_speed(
    project: &Project,
    layer: &LayerId,
    speed: crate::Property<f64>,
) -> Result<LayerEdit, String> {
    use crate::document::LayerKind;
    if let Some(bad) = crate::speed::out_of_range(&speed) {
        return Err(format!(
            "speed {bad} is out of range: 0 (hold) to {} (0.5 is half speed); nothing was changed",
            crate::SPEED.max
        ));
    }
    let comp = comp_of(project, layer)?;
    let l = comp.layer(layer).ok_or("layer not found")?;
    let precomp_speed;
    let old = match (&l.kind, l.clip()) {
        (_, Some(clip)) => clip.speed,
        (LayerKind::Precomp(p), None) => {
            if speed.is_animated() {
                return Err("a precomp takes one speed for all of it, not a ramp (ramp the media inside it)".into());
            }
            precomp_speed = crate::Property::Static(p.speed);
            &precomp_speed
        }
        _ => {
            return Err(format!(
                "'{layer}' is not a video, audio or precomp layer: only they have a speed"
            ));
        }
    };
    let (s, e) = (l.start, l.end(comp.duration));
    let length = Time(e.0 - s.0).as_secs_f64();
    // The part of the source the layer plays now…
    let played = crate::SpeedMap::new(old, length).source(length);
    // …and how long the new speed takes for it (still frames hold: then the length stays).
    let first = crate::SPEED.clamp(speed.sample(Time::ZERO)).max(0.05);
    let map = crate::SpeedMap::new(&speed, played / first + 1.0);
    let new_length = map
        .local(played)
        .unwrap_or(length)
        .max(MIN_LEN.as_secs_f64());
    let mut commands = vec![Command::SetLayerValue {
        layer: layer.clone(),
        path: "speed".into(),
        value: serde_json::to_value(&speed).map_err(|e| e.to_string())?,
    }];
    if l.duration.is_some() || (new_length - length).abs() > 1e-3 {
        commands.push(Command::SetLayerValue {
            layer: layer.clone(),
            path: "duration".into(),
            value: Value::from(Time::from_secs_f64(new_length).to_string()),
        });
    }
    // Captions made from it (they start with it) keep up: each word at the moment its sound
    // now plays.
    let before = crate::SpeedMap::new(old, length);
    for c in comp
        .layers
        .iter()
        .filter(|c| c.start == l.start && c.id != l.id)
    {
        let crate::document::LayerKind::Captions(cap) = &c.kind else {
            continue;
        };
        if cap.words.is_empty() {
            continue;
        }
        let at = |t: Time| {
            Time::from_secs_f64(
                map.local(before.source(t.as_secs_f64()))
                    .unwrap_or(t.as_secs_f64()),
            )
        };
        let words: Vec<crate::captions::CaptionWord> = cap
            .words
            .iter()
            .map(|w| {
                let (t, end) = (at(w.t), at(w.t + w.d));
                crate::captions::CaptionWord {
                    t,
                    d: Time(end.0 - t.0).max(Time::from_millis(10)),
                    ..w.clone()
                }
            })
            .collect();
        commands.push(Command::SetLayerValue {
            layer: c.id.clone(),
            path: "words".into(),
            value: serde_json::to_value(&words).map_err(|e| e.to_string())?,
        });
        if let Some(d) = c.duration {
            commands.push(Command::SetLayerValue {
                layer: c.id.clone(),
                path: "duration".into(),
                value: Value::from(at(d).to_string()),
            });
        }
    }
    Ok(LayerEdit {
        commands,
        new_layer: None,
    })
}

/// Cuts stretches of composition time out of a layer and closes each gap: how silences and
/// filler words are taken out of a voice. The time is taken out of the whole composition:
/// what comes after a cut moves earlier by its length, a layer that starts inside a cut
/// starts where it was made, layers across it get shorter, captions words move with the
/// voice, and the composition gets shorter. The ranges are clipped to the layer and merged;
/// returns the commands and the time taken out.
pub fn cut_ranges(
    project: &Project,
    layer: &LayerId,
    ranges: &[(Time, Time)],
) -> Result<(LayerEdit, Time), String> {
    let comp = comp_of(project, layer)?;
    let l = comp.layer(layer).ok_or("layer not found")?;
    let (start, end) = (l.start, l.end(comp.duration));
    let comp_id = comp.id.clone();
    let mut cuts: Vec<(Time, Time)> = ranges
        .iter()
        .map(|&(a, b)| (a.max(start), b.min(end)))
        .filter(|(a, b)| b > a)
        .collect();
    cuts.sort();
    let mut merged: Vec<(Time, Time)> = Vec::new();
    for (a, b) in cuts {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    if merged.is_empty() {
        return Err("nothing to cut inside the layer".into());
    }
    let before = comp.duration;
    let mut trial = project.clone();
    let mut commands = Vec::new();
    let mut step = |trial: &mut Project, edit: LayerEdit| -> Result<Option<LayerId>, String> {
        for c in &edit.commands {
            crate::command::apply(trial, c.clone()).map_err(|e| e.to_string())?;
        }
        commands.extend(edit.commands);
        Ok(edit.new_layer)
    };
    // Back to front: the layer keeps its id for what comes before each cut, and closing a
    // later gap leaves earlier times where they are.
    let mut head = Some(layer.clone());
    for (a, b) in merged.into_iter().rev() {
        let Some(piece) = head.clone() else { break };
        if b < end && can_cut(&trial, &piece, b) {
            let e = split(&trial, &piece, b)?;
            step(&mut trial, e)?;
        }
        let middle = if a > start && can_cut(&trial, &piece, a) {
            let e = split(&trial, &piece, a)?;
            step(&mut trial, e)?.ok_or("the cut made no layer")?
        } else {
            // The cut starts the layer: what is left of it is after the cut.
            head = None;
            piece
        };
        let comp = trial.composition(&comp_id).ok_or("composition not found")?;
        let gone: Vec<LayerId> = subtree(comp, &middle).into_iter().map(|l| l.id).collect();
        let e = remove(&trial, &gone)?;
        step(&mut trial, e)?;
        let e = remove_time(&trial, &comp_id, a, b)?;
        step(&mut trial, e)?;
    }
    let after = trial.composition(&comp_id).map_or(before, |c| c.duration);
    Ok((
        LayerEdit {
            commands,
            new_layer: None,
        },
        Time(before.0 - after.0),
    ))
}

/// Moves a layer's anchor (its transform origin, 0..1 of its content box) to `to` at layer-local
/// `local` without the layer moving on screen: the position is shifted by the distance the
/// anchor moved, through the layer's `size` (its content box), scale and rotation. An animated
/// anchor gets the keyframe there. Returns the values to set (anchor, and position unless the
/// anchor did not move) and whether the position could follow (not when bound to a variable).
pub fn anchor_values(
    layer: &crate::Layer,
    local: Time,
    to: (f64, f64),
    size: (f64, f64),
) -> Result<(Vec<(String, serde_json::Value)>, bool), String> {
    use serde_json::{Value, json};
    let base =
        crate::inspect::layer_value(layer, "transform.anchor").ok_or("the layer has no anchor")?;
    if base.get("var").is_some() {
        return Err("its anchor is bound to a variable".into());
    }
    let now = crate::inspect::sample_layer_property(layer, "transform.anchor", local)?;
    let from = (
        now.get(0).and_then(Value::as_f64).unwrap_or(0.5),
        now.get(1).and_then(Value::as_f64).unwrap_or(0.5),
    );
    let to = (crate::round_to(to.0, 3), crate::round_to(to.1, 3));
    if (to.0 - from.0).abs() < 1e-9 && (to.1 - from.1).abs() < 1e-9 {
        return Ok((Vec::new(), true));
    }
    let mut values = vec![(
        "transform.anchor".to_string(),
        crate::inspect::with_value_at(&base, local, json!([to.0, to.1])),
    )];
    let scale = layer.transform.scale.sample(local);
    let rot = layer.transform.rotation.sample(local).to_radians();
    let (lx, ly) = (
        (to.0 - from.0) * size.0 * scale.x,
        (to.1 - from.1) * size.1 * scale.y,
    );
    let (dx, dy) = (
        lx * rot.cos() - ly * rot.sin(),
        lx * rot.sin() + ly * rot.cos(),
    );
    if dx.abs() < 1e-6 && dy.abs() < 1e-6 {
        return Ok((values, true));
    }
    let shift = |v: &Value| -> Option<Value> {
        let a = v.as_array()?;
        Some(json!([
            crate::round_to(a.first()?.as_f64()? + dx, 3),
            crate::round_to(a.get(1)?.as_f64()? + dy, 3)
        ]))
    };
    let position = crate::inspect::layer_value(layer, "transform.position");
    let shifted = position.as_ref().and_then(|p| {
        if p.is_array() {
            return shift(p);
        }
        let mut out = p.clone();
        let keys = out.get_mut("keyframes")?.as_array_mut()?;
        for k in keys {
            let v = shift(k.get("v")?)?;
            k["v"] = v;
        }
        Some(out)
    });
    match shifted {
        Some(v) => {
            values.push(("transform.position".to_string(), v));
            Ok((values, true))
        }
        None => Ok((values, false)),
    }
}

/// The text paths made to a text's size: `width` is its length laid straight, `size` its font
/// size. "circle": round a circle a little longer than the text, its middle at the top;
/// "top_arc" / "bottom_arc": the half of such a circle the text fills (the bottom one read
/// upright, inside); "wave": a wave a little longer than the text. `None` for another name.
pub fn text_path_shape(kind: &str, width: f64, size: f64) -> Option<serde_json::Value> {
    use serde_json::json;
    let width = width.max(size);
    let round = |v: f64| crate::round_to(v, 1);
    Some(match kind {
        "circle" => {
            let d = round((width * 1.15 / std::f64::consts::PI).max(size * 2.0));
            json!({"shape": {"type": "ellipse", "size": [d, d], "start": 90, "end": 450}})
        }
        "top_arc" | "bottom_arc" => {
            // Half a circle whose length is a little more than the text's.
            let d = round((width * 2.3 / std::f64::consts::PI).max(size * 2.0));
            let (start, end, flip) = if kind == "top_arc" {
                (180, 360, false)
            } else {
                (0, 180, true)
            };
            json!({"shape": {"type": "ellipse", "size": [d, d], "start": start, "end": end}, "flip": flip})
        }
        "wave" => {
            let (w, a) = (round(width * 1.1), round(size * 0.6));
            let k = round(w / 6.0);
            json!({"shape": {"type": "path", "points": [
                {"position": [0, a], "handle_out": [k, -2.0 * a]},
                {"position": [round(w / 2.0), a], "handle_in": [-k, 2.0 * a], "handle_out": [k, -2.0 * a], "mirroring": "angle_and_length"},
                {"position": [w, a], "handle_in": [-k, 2.0 * a]}
            ]}})
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_anchor_moves_with_the_position_following_still_keyed_or_not_at_all() {
        let layer = |position: serde_json::Value| -> crate::Layer {
            serde_json::from_value(serde_json::json!({
                "id": "card", "kind": "null",
                "transform": {"position": position, "anchor": [0.5, 0.5]}
            }))
            .unwrap()
        };
        // A 200 × 100 box: the anchor to the bottom moves the position 50 down.
        let (values, followed) = anchor_values(
            &layer(serde_json::json!([10, 20])),
            Time::ZERO,
            (0.5, 1.0),
            (200.0, 100.0),
        )
        .unwrap();
        assert!(followed);
        assert_eq!(
            values[0],
            ("transform.anchor".into(), serde_json::json!([0.5, 1.0]))
        );
        assert_eq!(
            values[1],
            ("transform.position".into(), serde_json::json!([10.0, 70.0]))
        );
        let keyed = serde_json::json!({"keyframes": [{"t": "0s", "v": [0, 0]}, {"t": "1s", "v": [100, 50], "ease": "easeOutCubic"}]});
        let (values, _) =
            anchor_values(&layer(keyed), Time::ZERO, (1.0, 0.5), (200.0, 100.0)).unwrap();
        assert_eq!(
            values[1].1["keyframes"][1]["v"],
            serde_json::json!([200.0, 50.0])
        );
        assert_eq!(values[1].1["keyframes"][1]["ease"], "easeOutCubic");
        let (values, followed) = anchor_values(
            &layer(serde_json::json!({"var": "spot"})),
            Time::ZERO,
            (0.0, 0.0),
            (200.0, 100.0),
        )
        .unwrap();
        assert!(!followed && values.len() == 1);
    }
    use crate::command::apply;
    use crate::inspect::layer_value;
    use serde_json::json;

    fn project() -> Project {
        serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "name": "t",
            "main": "main",
            "formats": [ { "id": "9x16", "width": 1080, "height": 1920 } ],
            "compositions": [ {
                "id": "main",
                "duration": "4s",
                "layers": [
                    { "id": "card", "kind": "shape", "shape": { "type": "rect", "size": [100, 100] },
                      "opacity": { "keyframes": [ { "t": "0s", "v": 0.0 }, { "t": "2s", "v": 1.0 } ] } },
                    { "id": "title", "kind": "text", "text": "a", "size": 40.0, "parent": "card", "start": "0.5s" },
                    { "id": "late", "kind": "text", "text": "b", "size": 40.0, "parent": "card", "start": "3s" },
                    { "id": "other", "kind": "text", "text": "c", "size": 40.0 }
                ]
            } ]
        }))
        .expect("test project")
    }

    fn run(p: &mut Project, edit: LayerEdit) {
        for c in edit.commands {
            apply(p, c).expect("command should apply");
        }
    }

    fn ids(p: &Project) -> Vec<String> {
        p.main_composition()
            .unwrap()
            .layers
            .iter()
            .map(|l| l.id.0.clone())
            .collect()
    }

    #[test]
    fn a_selected_child_of_a_selected_parent_is_handled_through_its_parent() {
        let p = project();
        let ids: Vec<LayerId> = vec!["title".into(), "card".into(), "other".into()];
        assert_eq!(
            top_level(&p, &ids),
            vec![LayerId::from("card"), LayerId::from("other")]
        );
    }

    #[test]
    fn several_layers_are_duplicated_in_one_go_with_their_children() {
        let mut p = project();
        let (commands, created) =
            for_each(&p, &["card".into(), "other".into()], duplicate).unwrap();
        assert_eq!(
            created,
            vec![LayerId::from("card-2"), LayerId::from("other-2")]
        );
        for c in commands {
            apply(&mut p, c).unwrap();
        }
        assert!(p.find_layer(&"late-2".into()).is_some());
        assert!(p.find_layer(&"other-2".into()).is_some());
    }

    #[test]
    fn a_parent_is_removed_with_its_selected_children_and_refused_with_unselected_ones() {
        let mut p = project();
        let e = remove(&p, &["card".into(), "title".into(), "late".into()]).unwrap();
        run(&mut p, e);
        assert_eq!(ids(&p), ["other"]);
        // Not deleted if it has an unselected child layer.
        assert!(remove(&project(), &["card".into()]).is_err());
    }

    #[test]
    fn a_new_speed_keeps_the_part_of_the_source_and_cuts_follow_it() {
        let mut p: Project = serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "name": "t",
            "main": "main",
            "formats": [ { "id": "9x16", "width": 1080, "height": 1920 } ],
            "assets": [ { "id": "clip", "name": "clip.mp4", "path": "assets/clip.mp4", "kind": "video",
                          "width": 270, "height": 480, "duration": "10s" } ],
            "compositions": [ { "id": "main", "duration": "20s", "layers": [
                { "id": "v", "kind": "video", "asset": "clip", "trim_in": "1s", "duration": "4s" },
                { "id": "cc", "kind": "captions", "duration": "4s",
                  "words": [{ "text": "hi", "t": "1s", "d": "0.5s" }] }
            ] } ]
        }))
        .unwrap();
        let s = Time::from_secs_f64;
        let video = |p: &Project| {
            let (c, i) = p.find_layer(&"v".into()).unwrap();
            let l = c.layers[i].clone();
            let crate::document::LayerKind::Video(v) = l.kind.clone() else {
                panic!()
            };
            (l, v)
        };
        // Half speed: the same 4s of source take 8s.
        let e = set_speed(&p, &"v".into(), 0.5.into()).unwrap();
        run(&mut p, e);
        let (l, v) = video(&p);
        assert_eq!((l.duration, v.speed.clone()), (Some(s(8.0)), 0.5.into()));
        // Its captions follow: the word said at 1s is now at 2s.
        let (c, i) = p.find_layer(&"cc".into()).unwrap();
        let crate::document::LayerKind::Captions(cap) = &c.layers[i].kind else {
            panic!()
        };
        assert_eq!(
            (cap.words[0].t, cap.words[0].d, c.layers[i].duration),
            (s(2.0), s(1.0), Some(s(8.0)))
        );
        // Split at 2s: the second part starts 1s further into the source.
        let e = split(&p, &"v".into(), s(2.0)).unwrap();
        let second = e.new_layer.clone().unwrap();
        run(&mut p, e);
        let (c, i) = p.find_layer(&second).unwrap();
        let crate::document::LayerKind::Video(v2) = &c.layers[i].kind else {
            panic!()
        };
        assert_eq!(v2.trim_in, s(2.0));
        // Saved and read back.
        let json = serde_json::to_value(&p).unwrap();
        let back: Project = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(video(&back).1.speed, 0.5.into());
        assert!(
            !json.to_string().contains("\"speed\":1"),
            "1× is not written"
        );
        let err = set_speed(&p, &"v".into(), 20.0.into()).unwrap_err();
        assert!(
            err.contains("20 is out of range") && err.contains("nothing was changed"),
            "{err}"
        );
        assert!(set_speed(&p, &"nope".into(), 2.0.into()).is_err());
    }

    #[test]
    fn saved_beats_play_where_the_layer_is_and_a_layer_pulses_on_them() {
        let p: Project = serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "name": "t", "main": "main",
            "formats": [ { "id": "9x16", "width": 1080, "height": 1920 } ],
            "assets": [ { "id": "beat", "name": "b", "path": "b.m4a", "kind": "audio", "duration": "8s" } ],
            "compositions": [ { "id": "main", "duration": "6s", "layers": [
                { "id": "music", "kind": "audio", "asset": "beat", "start": "1s", "trim_in": "0.5s",
                  "speed": 2, "beats": [0.5, 1.5, 2.5, 3.5, 20.0] },
                { "id": "title", "kind": "text", "text": "a", "size": 40.0 }
            ] } ]
        }))
        .unwrap();
        // From the in-point at twice the speed: 0s, 0.5s, 1s, 1.5s after the layer's start.
        assert_eq!(beat_times(&p, &"music".into()), vec![1.0, 1.5, 2.0, 2.5]);
        let e = beat_sync(
            &p,
            &"title".into(),
            &"music".into(),
            BeatStyle::Pulse,
            2,
            None,
        )
        .unwrap();
        let mut q = p.clone();
        run(&mut q, e);
        let (c, i) = q.find_layer(&"title".into()).unwrap();
        let s = Time::from_secs_f64;
        let scale = |t: f64| c.layers[i].transform.scale.sample(s(t)).x;
        assert!(
            (scale(1.0) - 1.08).abs() < 1e-6 && (scale(2.0) - 1.08).abs() < 1e-6,
            "every second beat"
        );
        assert!((scale(1.5) - 1.0).abs() < 1e-6 && (scale(3.0) - 1.0).abs() < 1e-6);
        // Not twice on the same value, and not without beats.
        assert!(
            beat_sync(
                &q,
                &"title".into(),
                &"music".into(),
                BeatStyle::Pulse,
                1,
                None
            )
            .unwrap_err()
            .contains("already")
        );
        assert!(
            beat_sync(
                &p,
                &"music".into(),
                &"title".into(),
                BeatStyle::Blink,
                1,
                None
            )
            .unwrap_err()
            .contains("analyze_beats")
        );
    }

    #[test]
    fn stretches_cut_out_of_a_layer_close_up_behind_it() {
        let mut p: Project = serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "name": "t",
            "main": "main",
            "formats": [ { "id": "9x16", "width": 1080, "height": 1920 } ],
            "compositions": [ { "id": "main", "duration": "10s", "layers": [
                { "id": "bg", "kind": "null", "duration": "10s" },
                { "id": "voice", "kind": "text", "text": "v", "size": 40.0, "duration": "8s" },
                { "id": "end", "kind": "text", "text": "e", "size": 40.0, "start": "8s", "duration": "2s" },
                { "id": "title", "kind": "text", "text": "t", "size": 40.0, "start": "3.5s", "duration": "1s" },
                { "id": "cc", "kind": "captions", "duration": "8s", "words": [
                    { "text": "a", "t": "1.5s", "d": "0.5s" },
                    { "text": "um", "t": "3.2s", "d": "0.3s" },
                    { "text": "b", "t": "5.5s", "d": "0.5s" }
                ] }
            ] } ]
        }))
        .unwrap();
        let s = Time::from_secs_f64;
        // One at the start, two in the middle (overlapping), one past the end of the layer.
        let (edit, taken) = cut_ranges(
            &p,
            &"voice".into(),
            &[
                (s(0.0), s(1.0)),
                (s(3.0), s(4.0)),
                (s(3.5), s(5.0)),
                (s(7.5), s(9.0)),
            ],
        )
        .unwrap();
        run(&mut p, edit);
        assert_eq!(taken, s(3.5));
        let comp = p.main_composition().unwrap();
        assert_eq!(comp.duration, s(6.5));
        // Voice pieces back to back from 0s: 1–3s, 5–7.5s.
        let mut pieces: Vec<(Time, Time)> = comp
            .layers
            .iter()
            .filter(|l| l.id.0.starts_with("voice"))
            .map(|l| (l.start, l.duration.unwrap()))
            .collect();
        pieces.sort();
        assert_eq!(pieces, vec![(s(0.0), s(2.0)), (s(2.0), s(2.5))]);
        let (c, i) = p.find_layer(&"end".into()).unwrap();
        assert_eq!(c.layers[i].start, s(4.5));
        // Started inside a cut: where the cut was made, as long as before.
        let (c, i) = p.find_layer(&"title".into()).unwrap();
        assert_eq!(
            (c.layers[i].start, c.layers[i].duration),
            (s(2.0), Some(s(1.0)))
        );
        // The captions follow the voice; the word said in the cut is gone.
        let (c, i) = p.find_layer(&"cc".into()).unwrap();
        let crate::document::LayerKind::Captions(cc) = &c.layers[i].kind else {
            panic!()
        };
        let words: Vec<(&str, Time)> = cc.words.iter().map(|w| (w.text.as_str(), w.t)).collect();
        assert_eq!(words, vec![("a", s(0.5)), ("b", s(2.5))]);
        assert_eq!(c.layers[i].duration, Some(s(4.5)));
        assert!(
            cut_ranges(&p, &"end".into(), &[(s(0.0), s(1.0))]).is_err(),
            "outside the layer"
        );
    }

    #[test]
    fn a_ripple_delete_moves_later_layers_into_the_gap() {
        let mut p: Project = serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "name": "t",
            "main": "main",
            "formats": [ { "id": "9x16", "width": 1080, "height": 1920 } ],
            "compositions": [ { "id": "main", "duration": "6s", "layers": [
                { "id": "bg", "kind": "null", "duration": "6s" },
                { "id": "a", "kind": "text", "text": "a", "size": 40.0, "duration": "2s" },
                { "id": "b", "kind": "text", "text": "b", "size": 40.0, "start": "2s", "duration": "2s" },
                { "id": "c", "kind": "text", "text": "c", "size": 40.0, "start": "4s", "duration": "2s" }
            ] } ]
        }))
        .unwrap();
        let e = ripple_delete(&p, &["b".into()]).unwrap();
        run(&mut p, e);
        let get = |p: &Project, id: &str| {
            let (c, i) = p.find_layer(&id.into()).unwrap();
            c.layers[i].clone()
        };
        let comp = p.main_composition().unwrap();
        assert_eq!(comp.duration, Time::from_secs_f64(4.0));
        assert!(p.find_layer(&"b".into()).is_none());
        // c shifts earlier by the gap; a stays in place; bg gets shorter.
        assert_eq!(get(&p, "c").start, Time::from_secs_f64(2.0));
        assert_eq!(get(&p, "a").start, Time::ZERO);
        assert_eq!(get(&p, "bg").duration, Some(Time::from_secs_f64(4.0)));
    }

    #[test]
    fn scenes_follow_the_time_a_ripple_delete_takes_out() {
        let mut p: Project = serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "name": "t",
            "main": "main",
            "formats": [ { "id": "9x16", "width": 1080, "height": 1920 } ],
            "compositions": [ { "id": "main", "duration": "6s",
                "scenes": [ { "name": "Hook", "start": "0s" }, { "name": "Problem", "start": "2s" },
                            { "name": "Fix", "start": "3s" }, { "name": "CTA", "start": "4s" } ],
                "layers": [
                { "id": "a", "kind": "text", "text": "a", "size": 40.0, "duration": "2s" },
                { "id": "b", "kind": "text", "text": "b", "size": 40.0, "start": "2s", "duration": "2s" },
                { "id": "c", "kind": "text", "text": "c", "size": 40.0, "start": "4s", "duration": "2s" }
            ] } ]
        }))
        .unwrap();
        let e = ripple_delete(&p, &["b".into()]).unwrap();
        run(&mut p, e);
        let starts: Vec<(&str, Time)> = p
            .main_composition()
            .unwrap()
            .scenes
            .iter()
            .map(|s| (s.name.as_str(), s.start))
            .collect();
        let s = Time::from_secs_f64;
        // The scenes that were in the gap begin where it was; the one after moves with "c".
        assert_eq!(
            starts,
            vec![
                ("Hook", s(0.0)),
                ("Problem", s(2.0)),
                ("Fix", s(2.0)),
                ("CTA", s(2.0))
            ]
        );
    }

    #[test]
    fn ripple_delete_keeps_time_where_others_play() {
        let p: Project = serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "name": "t",
            "main": "main",
            "formats": [ { "id": "9x16", "width": 1080, "height": 1920 } ],
            "compositions": [ { "id": "main", "duration": "6s", "layers": [
                { "id": "music", "kind": "null", "duration": "6s" },
                { "id": "a", "kind": "null", "duration": "2s" },
                { "id": "b", "kind": "null", "start": "2s", "duration": "2s" },
                { "id": "over", "kind": "null", "start": "3s", "duration": "2s" },
                { "id": "c", "kind": "null", "start": "5s", "duration": "1s" }
            ] } ]
        }))
        .unwrap();
        // The music covers the whole duration: deleting doesn't collapse the composition (other layers continue).
        let mut q = p.clone();
        run(&mut q, ripple_delete(&p, &["music".into()]).unwrap());
        assert_eq!(
            q.main_composition().unwrap().duration,
            Time::from_secs_f64(6.0)
        );
        // b's 3–4 s is covered by "over": only 2–3 s is closed.
        let mut q = p.clone();
        run(&mut q, ripple_delete(&p, &["b".into()]).unwrap());
        let comp = q.main_composition().unwrap();
        assert_eq!(comp.duration, Time::from_secs_f64(5.0));
        assert_eq!(
            comp.layer(&"over".into()).unwrap().start,
            Time::from_secs_f64(2.0)
        );
        assert_eq!(
            comp.layer(&"c".into()).unwrap().start,
            Time::from_secs_f64(4.0)
        );
        assert_eq!(
            comp.layer(&"music".into()).unwrap().duration,
            Some(Time::from_secs_f64(5.0))
        );
    }

    #[test]
    fn a_duplicate_brings_its_children_each_next_to_its_original() {
        let mut p = project();
        let edit = duplicate(&p, &"card".into()).unwrap();
        assert_eq!(edit.new_layer, Some("card-2".into()));
        run(&mut p, edit);
        assert_eq!(
            ids(&p),
            [
                "card", "card-2", "title", "title-2", "late", "late-2", "other"
            ]
        );
        let (c, i) = p.find_layer(&"title-2".into()).unwrap();
        assert_eq!(c.layers[i].parent, Some("card-2".into()));
    }

    #[test]
    fn duplicating_a_subtree_remaps_internal_format_parents_only() {
        let mut p = project();
        p.formats.push(
            serde_json::from_value(json!({"id":"square", "width":1080, "height":1080,
            "overrides":[{"layer":"title", "path":"parent", "value":"late"},
                {"layer":"card", "path":"parent", "value":"other"}]}))
            .unwrap(),
        );
        let before = p.clone();
        let mut history = crate::History::default();
        let edit = duplicate(&p, &"card".into()).unwrap();
        history.execute(&mut p, "Duplicate", edit.commands).unwrap();
        let after = p.clone();
        let (square, skipped) = p.apply_overrides(&"square".into());
        assert!(skipped.is_empty(), "{skipped:?}");
        let comp = square.main_composition().unwrap();
        assert_eq!(
            comp.layer(&"title-2".into()).unwrap().parent,
            Some("late-2".into())
        );
        assert_eq!(
            comp.layer(&"card-2".into()).unwrap().parent,
            Some("other".into())
        );
        assert_eq!(
            comp.layer(&"title".into()).unwrap().parent,
            Some("late".into())
        );
        history.undo(&mut p).unwrap();
        assert_eq!(p, before);
        assert!(!history.can_undo());
        history.redo(&mut p).unwrap();
        assert_eq!(p, after);
    }

    #[test]
    fn splitting_a_parent_remaps_late_children_in_every_format() {
        let mut p = project();
        p.compositions[0].layers.push(
            serde_json::from_value(json!({"id":"grandchild", "kind":"null",
            "parent":"late", "start":"3.2s", "duration":"0.5s"}))
            .unwrap(),
        );
        p.formats.push(
            serde_json::from_value(json!({"id":"square", "width":1080, "height":1080,
            "overrides":[{"layer":"late", "path":"parent", "value":"card"},
                {"layer":"grandchild", "path":"parent", "value":"card"}]}))
            .unwrap(),
        );
        let before = p.clone();
        let edit = split(&p, &"card".into(), Time::from_secs_f64(1.0)).unwrap();
        let mut history = crate::History::default();
        history.execute(&mut p, "Split", edit.commands).unwrap();
        let after = p.clone();
        assert_eq!(layer_in(&p, "square", "late").parent, Some("card-2".into()));
        assert_eq!(
            layer_in(&p, "square", "grandchild").parent,
            Some("card-2".into())
        );
        assert_eq!(
            layer_in(&p, "9x16", "grandchild").parent,
            Some("late".into())
        );
        history.undo(&mut p).unwrap();
        assert_eq!(p, before);
        history.redo(&mut p).unwrap();
        assert_eq!(p, after);
    }

    fn format_media_project(kind: &str, speed: Value) -> Project {
        serde_json::from_value(json!({
            "schema_version":crate::SCHEMA_VERSION, "name":"Timing variants", "main":"main",
            "variables":[{"id":"alpha", "type":"number", "value":0.75}],
            "assets":[{"id":"clip", "kind":kind, "path":"assets/clip.mp4", "duration":"8s"}],
            "formats":[{"id":"base", "width":1080, "height":1920},
                {"id":"square", "width":1080, "height":1080, "overrides":[
                    {"layer":"clip", "path":"trim_in", "value":"0.6s"},
                    {"layer":"clip", "path":"speed", "value":speed},
                    {"layer":"clip", "path":"start", "value":"0.4s"},
                    {"layer":"clip", "path":"duration", "value":"3.4s"},
                    {"layer":"clip", "path":"opacity", "value":{"var":"alpha"}},
                    {"layer":"clip", "path":"transform.position", "value":[80,90]}]},
                {"id":"wide", "width":1920, "height":1080}],
            "compositions":[{"id":"main", "duration":"5s", "layers":[
                {"id":"group", "kind":"null", "duration":"4s"},
                {"id":"clip", "kind":kind, "asset":"clip", "parent":"group", "duration":"4s",
                    "trim_in":"0.2s", "speed":1.25, "loop":true}]}]
        }))
        .unwrap()
    }

    fn layer_in(p: &Project, format: &str, id: &str) -> Layer {
        let (view, skipped) = p.apply_overrides(&format.into());
        assert!(skipped.is_empty(), "{skipped:?}");
        let (comp, index) = view.find_layer(&id.into()).unwrap();
        comp.layers[index].clone()
    }

    fn ordered_overrides(mut p: Project) -> Project {
        for format in &mut p.formats {
            format
                .overrides
                .sort_by(|a, b| (&a.layer.0, &a.path).cmp(&(&b.layer.0, &b.path)));
        }
        p
    }

    #[test]
    fn media_cuts_preserve_format_speed_offsets_and_inheritance() {
        let secs = Time::from_secs_f64;
        for kind in ["video", "audio"] {
            for splitting in [false, true] {
                let mut p = format_media_project(kind, json!(0.5));
                let before = p.clone();
                let edit = if splitting {
                    split(&p, &"group".into(), secs(2.0))
                } else {
                    trim_start(&p, &"group".into(), secs(2.0))
                }
                .unwrap();
                let mut history = crate::History::default();
                history.execute(&mut p, "Cut", edit.commands).unwrap();
                let after = p.clone();
                let id = if splitting { "clip-2" } else { "clip" };
                let base = layer_in(&p, "base", id);
                let square = layer_in(&p, "square", id);
                assert_eq!(layer_value(&base, "trim_in"), Some(json!("2.7s")));
                assert_eq!(layer_value(&square, "trim_in"), Some(json!("1.6s")));
                assert_eq!(square.start, secs(2.4));
                assert_eq!(square.duration, Some(secs(1.4)));
                assert_eq!(
                    layer_value(&square, "opacity"),
                    Some(json!({"var":"alpha"}))
                );
                assert_eq!(
                    square.parent,
                    Some(if splitting { "group-2" } else { "group" }.into())
                );
                if splitting {
                    assert_eq!(layer_in(&p, "square", "clip").duration, Some(secs(2.0)));
                }
                assert!(p.format(&"wide".into()).unwrap().overrides.is_empty());
                let mut changed = p.clone();
                apply(
                    &mut changed,
                    Command::SetLayerValue {
                        layer: id.into(),
                        path: "transform.scale".into(),
                        value: json!([2, 3]),
                    },
                )
                .unwrap();
                let inherited = layer_in(&changed, "square", id);
                assert_eq!(
                    layer_value(&inherited, "transform.scale"),
                    Some(json!([2.0, 3.0]))
                );
                assert_eq!(
                    layer_value(&inherited, "transform.position"),
                    Some(json!([80.0, 90.0]))
                );
                history.undo(&mut p).unwrap();
                assert_eq!(ordered_overrides(p.clone()), ordered_overrides(before));
                assert!(!history.can_undo());
                history.redo(&mut p).unwrap();
                assert_eq!(ordered_overrides(p), ordered_overrides(after));
            }
        }
    }

    #[test]
    fn cutting_a_format_speed_ramp_keeps_its_normal_speed_and_source_time() {
        for kind in ["video", "audio"] {
            let mut p = format_media_project(
                kind,
                json!({"keyframes":[
                {"t":"0s", "v":0.5}, {"t":"1s", "v":1.0}]}),
            );
            let edit = split(&p, &"group".into(), Time::from_secs_f64(2.0)).unwrap();
            run(&mut p, edit);
            let second = layer_in(&p, "square", "clip-2");
            assert_eq!(layer_value(&second, "speed"), Some(json!(1.0)));
            // 0.75 source seconds in the ramp, then one at normal speed, plus its trim_in of 0.6 s.
            assert_eq!(layer_value(&second, "trim_in"), Some(json!("2.35s")));
        }
    }

    #[test]
    fn format_edge_trims_preserve_offsets_and_source_continuity() {
        let secs = Time::from_secs_f64;
        let mut p = format_media_project("video", json!(0.5));
        let edit = trim_end(&p, &"group".into(), secs(2.0)).unwrap();
        run(&mut p, edit);
        let square = layer_in(&p, "square", "clip");
        assert_eq!(square.start, secs(0.4));
        assert_eq!(square.duration, Some(secs(2.0)));
        assert_eq!(layer_value(&square, "trim_in"), Some(json!("0.6s")));

        let mut p = format_media_project("video", json!(0.5));
        let edit = trim_start(&p, &"group".into(), secs(2.0)).unwrap();
        run(&mut p, edit);
        let edit = set_in(&p, &"clip".into(), secs(1.0)).unwrap();
        run(&mut p, edit);
        let square = layer_in(&p, "square", "clip");
        assert_eq!(square.start, secs(1.4));
        assert_eq!(square.duration, Some(secs(2.4)));
        assert_eq!(layer_value(&square, "trim_in"), Some(json!("1.1s")));
    }

    #[test]
    fn cutting_after_a_shorter_format_ends_does_not_extend_or_zero_its_layers() {
        let secs = Time::from_secs_f64;
        for duration in [1.0, 2.0] {
            for operation in [split, trim_start, trim_end] {
                let mut p = format_media_project("video", json!(0.5));
                p.formats[1]
                    .overrides
                    .iter_mut()
                    .find(|o| o.layer.0 == "clip" && o.path == "duration")
                    .unwrap()
                    .value = json!(secs(duration).to_string());
                let before = p.clone();
                let edit = operation(&p, &"group".into(), secs(2.0)).unwrap();
                let second = edit.new_layer.is_some();
                let mut history = crate::History::default();
                history.execute(&mut p, "Cut", edit.commands).unwrap();
                let id = if second { "clip-2" } else { "clip" };
                let remainder = layer_in(&p, "square", id);
                assert!(remainder.duration.is_some_and(|d| d > Time::ZERO));
                if remainder.start == secs(2.4) {
                    assert!(
                        remainder.hidden,
                        "no content remains beyond this format's end"
                    );
                    assert_eq!(remainder.duration, Some(secs(duration)));
                } else {
                    assert_eq!(
                        remainder.duration,
                        Some(secs(duration)),
                        "trimming the end must never extend it"
                    );
                }
                if second {
                    assert_eq!(
                        layer_in(&p, "square", "clip").duration,
                        Some(secs(duration))
                    );
                }
                let effective = p.apply_overrides(&"square".into()).0;
                assert!(effective.validate(crate::Brand::empty()).is_empty());
                history.undo(&mut p).unwrap();
                assert_eq!(ordered_overrides(p), ordered_overrides(before));
            }
        }
    }

    #[test]
    fn trimming_format_caption_and_effect_times_keeps_the_remaining_content() {
        let mut p = project();
        let captions: Layer =
            serde_json::from_value(json!({"id":"captions", "kind":"captions", "duration":"4s",
            "words":[{"text":"base", "t":"2.2s", "d":"0.5s"}],
            "effects":[{"type":"blur", "radius":2, "start":"0.5s", "end":"3s"}]}))
            .unwrap();
        p.compositions[0].layers.push(captions);
        p.formats.push(
            serde_json::from_value(json!({"id":"square", "width":1080, "height":1080,
            "overrides":[{"layer":"captions", "path":"words", "value":[
                {"text":"gone", "t":"0s", "d":"1s"}, {"text":"kept", "t":"1.5s", "d":"1s"}]},
                {"layer":"captions", "path":"effects.0.start", "value":"1.5s"},
                {"layer":"captions", "path":"effects.0.end", "value":"3.5s"}]}))
            .unwrap(),
        );
        let edit = trim_start(&p, &"captions".into(), Time::from_secs_f64(2.0)).unwrap();
        run(&mut p, edit);
        let square = layer_in(&p, "square", "captions");
        let crate::LayerKind::Captions(captions) = &square.kind else {
            panic!("captions")
        };
        assert_eq!(captions.words.len(), 1);
        assert_eq!(captions.words[0].text, "kept");
        assert_eq!(captions.words[0].t, Time::ZERO);
        assert_eq!(captions.words[0].d, Time::from_secs_f64(0.5));
        assert!(square.effects[0].active_at(Time::ZERO));
        assert!(!square.effects[0].active_at(Time::from_secs_f64(1.5)));
    }

    #[test]
    fn split_cuts_crossing_children_and_moves_later_ones() {
        let mut p = project();
        let t = Time::from_secs_f64(1.0);
        let e = split(&p, &"card".into(), t).unwrap();
        run(&mut p, e);
        let get = |p: &Project, id: &str| {
            let (c, i) = p.find_layer(&id.into()).unwrap();
            c.layers[i].clone()
        };
        assert_eq!(get(&p, "card").duration, Some(t));
        let second = get(&p, "card-2");
        assert_eq!(second.start, t);
        assert_eq!(second.opacity.sample(Time::ZERO), 0.5);
        // title spans 1 s: it is split, and its second part is linked to card-2.
        assert_eq!(get(&p, "title").duration, Some(Time::from_secs_f64(0.5)));
        assert_eq!(get(&p, "title-2").parent, Some("card-2".into()));
        // late starts after the cut: not split, moved to card-2.
        assert!(p.find_layer(&"late-2".into()).is_none());
        assert_eq!(get(&p, "late").parent, Some("card-2".into()));
    }

    #[test]
    fn a_split_layer_comes_in_on_its_first_part_and_goes_on_its_second() {
        let mut p = project();
        let tr = |kind| Some(crate::Transition::new(kind, Time::from_millis(300)));
        let card = p.compositions[0]
            .layers
            .iter_mut()
            .find(|l| l.id.0 == "card")
            .unwrap();
        card.transition_in = tr(crate::TransitionKind::Fade);
        card.transition_out = tr(crate::TransitionKind::SlideLeft);
        let e = split(&p, &"card".into(), Time::from_secs_f64(1.0)).unwrap();
        run(&mut p, e);
        let get = |id: &str| {
            let (c, i) = p.find_layer(&id.into()).unwrap();
            c.layers[i].clone()
        };
        let (first, second) = (get("card"), get("card-2"));
        assert_eq!(first.transition_in, tr(crate::TransitionKind::Fade));
        assert_eq!(first.transition_out, None);
        assert_eq!(second.transition_in, None);
        assert_eq!(second.transition_out, tr(crate::TransitionKind::SlideLeft));
    }

    #[test]
    fn detached_audio_plays_from_a_new_layer_and_the_video_goes_silent() {
        let mut p: Project = serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "name": "t",
            "main": "main",
            "formats": [ { "id": "9x16", "width": 1080, "height": 1920 } ],
            "assets": [ { "id": "clip", "path": "assets/clip.mp4", "kind": "video",
                          "width": 1080, "height": 1920, "duration": "4s", "has_audio": true } ],
            "compositions": [ { "id": "main", "duration": "4s", "layers": [
                { "id": "v", "name": "Clip", "kind": "video", "asset": "clip",
                  "trim_in": "1s", "start": "0.5s", "duration": "2s", "volume": 0.8 }
            ] } ]
        }))
        .unwrap();
        let e = detach_audio(&p, &"v".into()).unwrap();
        assert_eq!(e.new_layer, Some("v-audio".into()));
        run(&mut p, e);
        let comp = p.main_composition().unwrap();
        assert_eq!(ids(&p), ["v-audio", "v"]);
        let a = comp.layer(&"v-audio".into()).unwrap();
        assert_eq!(a.name, "Clip (audio)");
        assert_eq!(a.start, Time::from_secs_f64(0.5));
        assert_eq!(a.duration, Some(Time::from_secs_f64(2.0)));
        let crate::document::LayerKind::Audio(audio) = &a.kind else {
            panic!("expected an audio layer")
        };
        assert_eq!(audio.trim_in, Time::from_secs_f64(1.0));
        assert_eq!(audio.volume.sample(Time::ZERO), 0.8);
        let crate::document::LayerKind::Video(v) = &comp.layer(&"v".into()).unwrap().kind else {
            panic!()
        };
        assert_eq!(v.volume.sample(Time::ZERO), 0.0);
        // Detaching a second time is rejected.
        assert!(detach_audio(&p, &"v".into()).is_err());
    }

    #[test]
    fn an_edge_drag_stops_at_the_source_and_leaves_at_least_a_frame() {
        let mut p: Project = serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION, "name": "t", "main": "main",
            "formats": [ { "id": "9x16", "width": 1080, "height": 1920 } ],
            "assets": [ { "id": "clip", "path": "assets/clip.mp4", "kind": "video",
                          "width": 1080, "height": 1920, "duration": "4s" } ],
            "compositions": [ { "id": "main", "duration": "10s", "layers": [
                { "id": "v", "kind": "video", "asset": "clip",
                  "trim_in": "1s", "start": "2s", "duration": "2s" }
            ] } ]
        }))
        .unwrap();
        let get = |p: &Project| p.main_composition().unwrap().layers[0].clone();
        // Extending left stops at the start of the source (trim_in 1 s → at most 1 s earlier).
        let e = set_in(&p, &"v".into(), Time::ZERO).unwrap();
        run(&mut p, e);
        let l = get(&p);
        assert_eq!(l.start, Time::from_secs_f64(1.0));
        assert_eq!(l.duration, Some(Time::from_secs_f64(3.0)));
        // Extending right stops at the end of the source (4 s source, from 0 s: 1 + 4 = 5 s).
        let e = set_out(&p, &"v".into(), Time::from_secs_f64(9.0)).unwrap();
        run(&mut p, e);
        assert_eq!(get(&p).duration, Some(Time::from_secs_f64(4.0)));
        // Dragging inward trims; at least one frame remains.
        let e = set_out(&p, &"v".into(), Time::ZERO).unwrap();
        run(&mut p, e);
        assert_eq!(get(&p).duration, Some(MIN_LEN));
    }

    #[test]
    fn a_reordered_layer_moves_with_its_children() {
        // Order: card, title(card), late(card), other — put the card block in front.
        let mut p = project();
        let e = reorder(&p, &"card".into(), Reorder::ToFront).unwrap();
        run(&mut p, e);
        assert_eq!(ids(&p), ["other", "card", "title", "late"]);
        // One backward: behind other.
        let e = reorder(&p, &"card".into(), Reorder::Backward).unwrap();
        run(&mut p, e);
        assert_eq!(ids(&p), ["card", "title", "late", "other"]);
        // Already at the back: no change.
        assert!(
            reorder(&p, &"card".into(), Reorder::ToBack)
                .unwrap()
                .commands
                .is_empty()
        );
        // A single layer, in front of another layer.
        let e = reorder(&p, &"other".into(), Reorder::Next("card".into(), true)).unwrap();
        run(&mut p, e);
        assert_eq!(ids(&p), ["card", "other", "title", "late"]);
    }

    #[test]
    fn a_trim_cuts_the_children_it_crosses_too() {
        let mut p = project();
        let t = Time::from_secs_f64(1.0);
        let e = trim_end(&p, &"card".into(), t).unwrap();
        run(&mut p, e);
        let (c, _) = p.find_layer(&"card".into()).unwrap();
        assert_eq!(c.layer(&"card".into()).unwrap().duration, Some(t));
        assert_eq!(
            c.layer(&"title".into()).unwrap().duration,
            Some(Time::from_secs_f64(0.5))
        );
        assert_eq!(c.layer(&"late".into()).unwrap().duration, None);

        let mut p = project();
        let e = trim_start(&p, &"card".into(), t).unwrap();
        run(&mut p, e);
        let (c, _) = p.find_layer(&"card".into()).unwrap();
        assert_eq!(c.layer(&"card".into()).unwrap().start, t);
        assert_eq!(c.layer(&"title".into()).unwrap().start, t);
        assert!(split(&p, &"other".into(), Time::ZERO).is_err());
    }
}
