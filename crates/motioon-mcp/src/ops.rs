//! Turning `apply_ops` operations and generator results into model commands, and describing what went wrong.

use super::*;

pub(super) fn describe_apply_error(
    e: &ApplyError,
    commands: &[Command],
    origins: &[Option<usize>],
) -> String {
    match e.index {
        Some(i) => {
            let name = commands.get(i).map_or_else(|| "?".into(), Command::op);
            match origins.get(i).copied().flatten() {
                Some(op) => format!("op #{op} ({name}): {}. No changes were applied.", e.message),
                // A command the tool adds to the agent's ops (saving the script that made them).
                None => format!("{name}: {}. No changes were applied.", e.message),
            }
        }
        None => format!("{}\nNo changes were applied.", e.message),
    }
}

/// What an `apply_ops` operation is read against: the document as the operations before it in
/// the same batch left it (a layer an earlier operation adds is there, with all its fields).
pub(super) struct Batch<'a> {
    /// The document before the batch.
    pub original: &'a Project,
    /// The document with the batch's earlier operations applied.
    pub draft: &'a Project,
    pub inherited: &'a Brand,
    pub motion: &'a motioon_model::workspace::Motion,
}

/// Expands the `apply_text_preset` operation into a `set_layer_value` (or, if it has a format,
/// `set_override`) command.
pub(super) fn expand_text_preset(
    obj: &serde_json::Map<String, Value>,
    project: &Project,
) -> Result<Value, String> {
    let get = |k: &str| obj.get(k).and_then(Value::as_str);
    let layer = get("layer").ok_or("`layer` is required")?;
    let name = get("preset").ok_or("`preset` is required")?;
    let names = || {
        motioon_model::TEXT_PRESETS
            .iter()
            .map(|p| p.name)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let preset = motioon_model::text_preset(name)
        .ok_or_else(|| format!("unknown text preset '{name}'. Options: {}", names()))?;
    let existing: Vec<motioon_model::TextAnimator> = match project.find_layer(&layer.into()) {
        Some((comp, i)) => match &comp.layers[i].kind {
            LayerKind::Text(text) => text.animators.clone(),
            _ => return Err(format!("'{layer}' is not a text layer")),
        },
        None => return Err(format!("layer not found: {layer}")),
    };
    let time = |k: &str| -> Result<Option<Time>, String> {
        get(k)
            .map(|v| v.parse::<Time>().map_err(|e| e.to_string()))
            .transpose()
    };
    let (delay, stagger, duration) = (time("delay")?, time("stagger")?, time("duration")?);
    let ease = get("ease")
        .map(|v| {
            v.parse::<motioon_model::Easing>()
                .map_err(|e| e.to_string())
        })
        .transpose()?;
    let mut animators = preset.animators();
    for a in &mut animators {
        if let Some(d) = delay {
            a.delay = d;
        }
        if let Some(s) = stagger {
            a.stagger = s;
        }
        if let Some(d) = duration {
            a.duration = d;
        }
        if let Some(e) = ease {
            a.ease = e;
        }
    }
    if obj.get("append").and_then(Value::as_bool).unwrap_or(false) {
        let mut all = existing;
        all.extend(animators);
        animators = all;
    }
    let value = serde_json::to_value(animators).map_err(|e| e.to_string())?;
    Ok(match get("format") {
        Some(f) if !project.is_main_format(&f.into()) => {
            serde_json::json!({
                "op": "set_override", "format": f, "layer": layer, "path": "animators", "value": value
            })
        }
        _ => serde_json::json!({
            "op": "set_layer_value", "layer": layer, "path": "animators", "value": value
        }),
    })
}

/// What is wrong with an `entrance` that does not read: the field at fault and why, when it
/// is an object (serde's own message for the whole names no field: the entrance reads as a
/// kind or as fields), else the value.
fn entrance_fault(raw: &Value) -> String {
    use motioon_model::{EntranceBy, EntranceKind, Time};
    fn fault<T: serde::de::DeserializeOwned>(v: &Value) -> Option<String> {
        serde_json::from_value::<T>(v.clone())
            .err()
            .map(|e| e.to_string())
    }
    let Value::Object(fields) = raw else {
        return format!("unknown entrance {raw}");
    };
    fields
        .iter()
        .find_map(|(name, v)| {
            let why = match name.as_str() {
                "kind" => fault::<EntranceKind>(v),
                "by" => fault::<EntranceBy>(v),
                "duration" => fault::<Time>(v),
                _ => None,
            }?;
            Some(format!("entrance {name} {v}: {why}"))
        })
        .unwrap_or_else(|| format!("unknown entrance {raw}"))
}

/// Expands `style_captions` (a ready-made look and/or a position for a captions layer) into
/// the `set_layer_value` operations it is made of: a list, applied as one step.
pub(super) fn expand_style_captions(
    obj: &serde_json::Map<String, Value>,
    project: &Project,
) -> Result<Value, String> {
    let get = |k: &str| obj.get(k).and_then(Value::as_str);
    let layer = get("layer").ok_or("`layer` is required")?;
    let look = get("look").map(motioon_model::caption_look).transpose()?;
    let place = get("position")
        .map(motioon_model::CaptionPlace::from_name)
        .transpose()?;
    // How words come in: a kind, its fields, or null for none.
    let entrance = match obj.get("entrance") {
        None => None,
        Some(Value::Null) => Some(Value::Null),
        Some(raw) => {
            let e: motioon_model::CaptionEntrance = serde_json::from_value(raw.clone()).map_err(|_| {
                format!("{}. Options: {} (or {{\"kind\": ..., \"by\": \"word\" | \"page\", \"duration\": \"0.2s\"}}, null for none); nothing was changed", entrance_fault(raw), motioon_model::EntranceKind::options())
            })?;
            Some(serde_json::to_value(e).map_err(|e| e.to_string())?)
        }
    };
    if look.is_none() && place.is_none() && entrance.is_none() {
        return Err("give `look`, `position` and/or `entrance`; nothing was changed".into());
    }
    let captions = match project.find_layer(&layer.into()) {
        Some((comp, i)) => match &comp.layers[i].kind {
            LayerKind::Captions(c) => c,
            _ => return Err(format!("'{layer}' is not a captions layer")),
        },
        None => return Err(format!("layer not found: {layer}")),
    };
    let format = project.main_format().ok_or("the project has no formats")?;
    let mut ops: Vec<Value> = motioon_model::caption_changes(look, place, format, captions)
        .into_iter()
        .map(|(path, value)| {
            serde_json::json!({"op": "set_layer_value", "layer": layer, "path": path, "value": value})
        })
        .collect();
    if let Some(value) = entrance {
        ops.push(serde_json::json!({"op": "set_layer_value", "layer": layer, "path": "entrance", "value": value}));
    }
    Ok(Value::Array(ops))
}

/// `set_speed` (a number, or keyframes for a speed ramp) as the commands that set the speed
/// of a video or audio layer and the duration that plays the same part of its source at that
/// speed, with the captions made from it retimed (the model's [`set_speed`]).
///
/// [`set_speed`]: motioon_model::layer_ops::set_speed
fn set_speed(
    obj: &serde_json::Map<String, Value>,
    project: &Project,
) -> Result<Vec<Command>, String> {
    let layer = obj
        .get("layer")
        .and_then(Value::as_str)
        .ok_or("`layer` is required")?;
    let raw = obj.get("speed").ok_or(
        "`speed` is required: a number (0.5 slow motion, 2 twice as fast) or keyframes for a ramp",
    )?;
    // Keyframes may come as a bare list.
    let raw = match raw {
        Value::Array(keys) => serde_json::json!({ "keyframes": keys }),
        other => other.clone(),
    };
    let speed: motioon_model::Property<f64> = serde_json::from_value(raw)
        .map_err(|e| format!("speed: {e} (a number, or keyframes like [{{\"t\": \"0s\", \"v\": 1}}, {{\"t\": \"1s\", \"v\": 0.3}}])"))?;
    let mut commands = motioon_model::layer_ops::set_speed(project, &layer.into(), speed)?.commands;
    // A voice sped up or slowed still sounding like itself.
    if let Some(keep) = obj.get("keep_pitch") {
        let keep = keep
            .as_bool()
            .ok_or("keep_pitch is true or false; nothing was changed")?;
        commands.push(Command::SetLayerValue {
            layer: layer.into(),
            path: "keep_pitch".into(),
            value: Value::Bool(keep),
        });
    }
    Ok(commands)
}

/// Operation `index` of an `apply_ops` batch as the commands it stands for, read against the
/// batch so far. Some operations stand for several commands (style_captions, set_speed,
/// apply_motion, beat_sync, camera, morph). A refusal names the operation as the agent sent
/// it ("op #2 (apply_text_preset): …"), whatever it stands for.
pub(super) fn prepare_op(index: usize, op: Value, batch: &Batch) -> Result<Vec<Command>, String> {
    // Some clients send each operation as JSON text instead of an object.
    let op = match op
        .as_str()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .filter(Value::is_object)
    {
        Some(parsed) => parsed,
        None => op,
    };
    let kind = op
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let op = layer_named_by_id(&kind, op);
    let prepared = match (kind.as_str(), op.as_object()) {
        ("apply_motion", _) => serde_json::from_value(op)
            .map_err(|e| e.to_string())
            .and_then(|request| {
                motioon_model::motion::commands(batch.draft, batch.inherited, batch.motion, request)
            })
            .map_err(|e| format!("{e}; nothing changed")),
        ("camera", _) => serde_json::from_value(op)
            .map_err(|e| format!("could not be read: {e}. Written like: {}", crate::docs::op_examples("camera").join(" or ")))
            .and_then(|request| motioon_model::camera::commands(batch.draft, batch.inherited, request))
            .map_err(|e| format!("{e}; nothing changed")),
        ("morph", _) => serde_json::from_value(op)
            .map_err(|e| format!("could not be read: {e}. Written like: {}", crate::docs::op_examples("morph").join(" or ")))
            .and_then(|request| motioon_model::morph::commands(batch.draft, request))
            .map_err(|e| format!("{e}; nothing changed")),
        ("beat_sync", Some(obj)) => beat_sync(obj, batch.draft),
        ("set_speed", Some(obj)) => set_speed(obj, batch.draft),
        // Gone with the templates: the same pieces are the library's components now.
        ("insert_template", _) => Err(
            "insert_template is gone: use the library (list_library, then use_component with its id) instead; nothing was changed".into(),
        ),
        ("place_asset", Some(obj)) => place_asset(obj, batch.draft),
        ("transition", Some(obj)) => transition(obj, batch),
        _ => expand_op(op, batch).and_then(|expanded| {
            let parts = match expanded {
                Value::Array(parts) => parts,
                one => vec![one],
            };
            parts
                .into_iter()
                .map(|raw| serde_json::from_value(raw).map_err(|e| parse_refusal(&kind, &e)))
                .collect()
        }),
    };
    prepared.map_err(|e| match kind.as_str() {
        "" => format!("op #{index}: {e}"),
        kind => format!("op #{index} ({kind}): {e}"),
    })
}

/// An operation on a layer named by `"id"` where it is written `"layer"` (`{"op":
/// "remove_layer", "id": "subtitle"}`, as agents often write it): read as `"layer"`. Only for
/// operations that have no `"id"` of their own.
fn layer_named_by_id(kind: &str, mut op: Value) -> Value {
    if crate::docs::names_a_layer_only(kind)
        && let Some(obj) = op.as_object_mut()
        && !obj.contains_key("layer")
        && obj.get("id").is_some_and(Value::is_string)
        && let Some(id) = obj.remove("id")
    {
        obj.insert("layer".into(), id);
    }
    op
}

/// Why an operation could not be read, with how the operation the agent sent is written.
fn parse_refusal(kind: &str, error: &serde_json::Error) -> String {
    if kind.is_empty() {
        return "every operation needs `op`, its name (get_docs topic \"ops\" lists them); \
                nothing was changed"
            .into();
    }
    match crate::docs::op_examples(kind).as_slice() {
        [] => format!("could not be read: {error} (get_docs topic \"ops\"); nothing was changed"),
        examples => format!(
            "could not be read: {error}. Written like: {}; nothing was changed",
            examples.join(" or ")
        ),
    }
}

/// Moving a layer on the saved beats of a music layer: keyframes, as one operation.
/// `{"op": "transition", "at": 3 | "3s" | "<scene>", "kind"?: "fade", "duration"?: 0.5,
/// "comp"?, "from"?: [ids], "to"?: [ids], "ease"?}`: a transition at a cut
/// ([`motioon_model::transition::at_cut`]). Without a kind, the design system's transition
/// words name it, else a fade.
fn transition(obj: &serde_json::Map<String, Value>, batch: &Batch) -> Result<Vec<Command>, String> {
    use motioon_model::transition::{Cut, TransitionKind, at_cut, default_duration};
    let project = batch.draft;
    let options = || {
        format!(
            "Options: {} (crossfade, push and zoom are read too)",
            TransitionKind::options()
        )
    };
    let kind = match obj.get("kind").or_else(|| obj.get("type")) {
        Some(Value::String(k)) => TransitionKind::from_words(k)
            .ok_or_else(|| format!("unknown transition kind '{k}'. {}", options()))?,
        Some(other) => return Err(format!("`kind` must be a name, got {other}. {}", options())),
        None => {
            TransitionKind::from_words(&batch.motion.transition).unwrap_or(TransitionKind::Fade)
        }
    };
    let time = |k: &str| -> Result<Option<Time>, String> {
        match obj.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Number(n)) => Ok(n.as_f64().map(Time::from_secs_f64)),
            Some(Value::String(s)) => s
                .parse::<Time>()
                .map(Some)
                .map_err(|e| format!("`{k}`: {e}")),
            Some(other) => Err(format!("`{k}` must be seconds, got {other}")),
        }
    };
    let duration = time("duration")?.unwrap_or_else(default_duration);
    let comp_id = obj
        .get("comp")
        .and_then(Value::as_str)
        .map(motioon_model::CompId::from)
        .unwrap_or_else(|| project.main.clone());
    let comp = project
        .composition(&comp_id)
        .ok_or_else(|| format!("no composition '{comp_id}'"))?;
    let at = match obj.get("at").or_else(|| obj.get("time")) {
        Some(Value::String(s)) if s.parse::<Time>().is_err() => comp
            .scenes
            .iter()
            .find(|sc| sc.name.eq_ignore_ascii_case(s.trim()))
            .map(|sc| sc.start)
            .ok_or_else(|| {
                let names: Vec<&str> = comp.scenes.iter().map(|sc| sc.name.as_str()).collect();
                if names.is_empty() {
                    format!("`at` '{s}' is not a time, and {comp_id} has no scenes")
                } else {
                    format!(
                        "`at` '{s}' is not a time or a scene of {comp_id}. Scenes: {}",
                        names.join(", ")
                    )
                }
            })?,
        None => {
            return Err(
                "`at` is required: the cut, in seconds (3 or \"3s\") or a scene's name (where it starts)"
                    .into(),
            );
        }
        Some(_) => time(if obj.contains_key("at") { "at" } else { "time" })?.unwrap_or_default(),
    };
    let ids = |k: &str| -> Result<Option<Vec<motioon_model::LayerId>>, String> {
        match obj.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(one)) => Ok(Some(vec![one.as_str().into()])),
            Some(Value::Array(list)) => list
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(Into::into)
                        .ok_or_else(|| format!("`{k}` lists layer ids, got {v}"))
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(other) => Err(format!("`{k}` lists layer ids, got {other}")),
        }
    };
    let ease = match obj.get("ease") {
        Some(Value::String(e)) => Some(e.parse().map_err(|e| format!("`ease`: {e}"))?),
        _ => None,
    };
    let edit = at_cut(
        project,
        &Cut {
            comp: comp_id,
            at,
            kind,
            duration,
            ease,
            outgoing: ids("from")?,
            incoming: ids("to")?,
        },
    )?;
    Ok(edit.commands)
}

fn beat_sync(
    obj: &serde_json::Map<String, Value>,
    project: &Project,
) -> Result<Vec<Command>, String> {
    let get = |k: &str| obj.get(k).and_then(Value::as_str);
    let layer = get("layer").ok_or("`layer` is required (what moves)")?;
    let music = get("music").ok_or("`music` is required (the layer whose beats it follows)")?;
    let style = motioon_model::layer_ops::BeatStyle::from_name(get("style").unwrap_or("pulse"))?;
    let every = obj.get("every").and_then(Value::as_u64).unwrap_or(1) as usize;
    let amount = obj.get("amount").and_then(Value::as_f64);
    let edit = motioon_model::layer_ops::beat_sync(
        project,
        &layer.into(),
        &music.into(),
        style,
        every,
        amount,
    )?;
    Ok(edit.commands)
}

/// The operations that are written another way than their command: conveniences filled in
/// (for `add_layer`, the main composition when `comp` is not given and a unique ID derived
/// from the name when `layer.id` is not), or one operation as the several it stands for.
fn expand_op(mut op: Value, batch: &Batch) -> Result<Value, String> {
    let project = batch.draft;
    let Some(obj) = op.as_object_mut() else {
        return Ok(op);
    };
    let kind = obj
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    match kind.as_str() {
        // A composition written beside the op rather than in `composition` ({"op":
        // "add_composition", "id": "intro", "duration": "3s", "layers": [...]}), or its id
        // given as the op's `id` / `comp`: read as the one form.
        "add_composition" => {
            if !obj.contains_key("composition") {
                let mut composition = serde_json::Map::new();
                for key in obj
                    .keys()
                    .filter(|k| *k != "op")
                    .cloned()
                    .collect::<Vec<_>>()
                {
                    if let Some(v) = obj.remove(&key) {
                        composition.insert(key, v);
                    }
                }
                obj.insert("composition".into(), Value::Object(composition));
            }
            let named = obj.get("id").or_else(|| obj.get("comp")).cloned();
            if let (Some(Value::Object(c)), Some(id)) = (obj.get_mut("composition"), named)
                && !c.contains_key("id")
            {
                c.insert("id".into(), id);
            }
            obj.remove("id");
            obj.remove("comp");
            return Ok(op);
        }
        // A scene is named by its heading; agents often copy the heading with its length
        // ("Hook · 2 s") or call the field `scene`.
        "set_scene" => {
            if !obj.contains_key("name")
                && let Some(v) = obj.remove("scene")
            {
                obj.insert("name".into(), v);
            }
            for key in ["name", "rename"] {
                if let Some(Value::String(n)) = obj.get(key) {
                    let clean = motioon_model::storyboard::scene_name(n);
                    obj.insert(key.into(), Value::String(clean));
                }
            }
            return Ok(op);
        }
        // A value for one format, sent as set_layer_value with a `format` (unknown to it, so
        // it would change every format): that format's own value, as set_override sets it.
        // In the main format it is the layer's value.
        "set_layer_value" if obj.contains_key("format") => {
            let format = obj
                .get("format")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !project.formats.iter().any(|f| f.id.0 == format) {
                let ids: Vec<&str> = project.formats.iter().map(|f| f.id.0.as_str()).collect();
                return Err(format!(
                    "unknown format '{format}'. Options: {}",
                    ids.join(", ")
                ));
            }
            if project.formats.first().is_some_and(|f| f.id.0 == format) {
                obj.remove("format");
            } else {
                obj.insert("op".into(), Value::String("set_override".into()));
            }
            return Ok(op);
        }
        "set_keyframe" | "remove_keyframe" => return expand_keyframe(&kind, obj, project),
        "set_pitch" => return expand_set_pitch(obj, project),
        "nudge" => return expand_nudge(obj, project),
        "move_keyframes" => return expand_move_keyframes(obj, project),
        "copy_keyframes" => return expand_copy_keyframes(obj, project),
        "apply_text_preset" => return expand_text_preset(obj, project),
        "style_captions" => return expand_style_captions(obj, project),
        "put_text_on_path" => return expand_text_on_path(obj, project),
        // {"op": "add_format", "preset": "9x16", "id"?: ..., "safe_area"?: "reels"} → from a
        // preset resolution; the safe area platform preset is given separately.
        "add_format" if !obj.contains_key("format") => {
            let Some(name) = obj.remove("preset") else {
                return Err("add_format needs \"format\" or \"preset\"".into());
            };
            let name = name.as_str().unwrap_or_default().to_string();
            let preset = motioon_model::FormatPreset::find(&name).ok_or_else(|| {
                format!(
                    "unknown format preset '{name}' (one of: {})",
                    motioon_model::FormatPreset::options()
                )
            })?;
            let id = obj
                .remove("id")
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| preset.id.to_string());
            let mut format = preset.format(&id);
            if let Some(safe) = obj.remove("safe_area") {
                let name = safe.as_str().unwrap_or_default();
                format.safe_area = Some(motioon_model::SafePreset::resolve(
                    name,
                    format.width,
                    format.height,
                )?);
            }
            let format = serde_json::to_value(format).map_err(|e| e.to_string())?;
            obj.insert("format".into(), format);
        }
        // {"op": "set_variable", "id": ..., "type": ..., "value": ...} → {"variable": {...}}
        "set_variable" if !obj.contains_key("variable") => {
            let mut variable = serde_json::Map::new();
            for k in ["id", "name", "type", "value"] {
                if let Some(v) = obj.remove(k) {
                    variable.insert(k.into(), v);
                }
            }
            if !variable.contains_key("type")
                && let Some(id) = variable.get("id").and_then(Value::as_str)
                && let Some(existing) = project.variables.iter().find(|v| v.id == id)
            {
                let ty = serde_json::to_value(&existing.value)
                    .ok()
                    .and_then(|v| v.get("type").cloned());
                if let Some(ty) = ty {
                    variable.insert("type".into(), ty);
                }
            }
            obj.insert("variable".into(), Value::Object(variable));
        }
        _ => {}
    }
    if matches!(kind.as_str(), "add_layer" | "set_comp_value") && !obj.contains_key("comp") {
        obj.insert("comp".into(), Value::String(project.main.0.clone()));
    }
    if kind == "add_layer"
        && let Some(layer) = obj.get_mut("layer").and_then(Value::as_object_mut)
    {
        // Particle preset: {"kind": "particles", "preset": "confetti", ...} — the given fields override the preset.
        if layer.get("kind").and_then(Value::as_str) == Some("particles")
            && let Some(name) = layer.get("preset").and_then(Value::as_str)
        {
            let preset = motioon_model::particle_preset(name).ok_or_else(|| {
                let names: Vec<&str> = motioon_model::PARTICLE_PRESETS
                    .iter()
                    .map(|p| p.name)
                    .collect();
                format!("unknown particle preset '{name}' ({})", names.join(", "))
            })?;
            if let Value::Object(defaults) =
                serde_json::to_value(preset.layer()).map_err(|e| e.to_string())?
            {
                for (k, v) in defaults {
                    layer.entry(k).or_insert(v);
                }
            }
        }
        if !layer.contains_key("id") {
            let name = layer.get("name").and_then(Value::as_str).unwrap_or("layer");
            let base = slug(name, SlugStyle::Id, "layer");
            // Free in the batch so far and before it: a layer the batch removes keeps its id
            // to itself (a script run again gets new ids beside the old ones it replaces).
            let id = unique_id(&base, |id| {
                project.find_layer(&id.into()).is_some()
                    || batch.original.find_layer(&id.into()).is_some()
            });
            layer.insert("id".into(), Value::String(id));
        }
    }
    Ok(op)
}

/// On the post-change document `trial`, runs the expressions of layers that have them at a
/// few moments; catches syntax and type errors before applying.
pub(super) fn check_expressions(trial: &Project, commands: &[Command]) -> Result<(), String> {
    let touches = commands
        .iter()
        .any(|c| serde_json::to_string(c).is_ok_and(|s| s.contains("expressions")));
    if !touches {
        return Ok(());
    }
    let errors: Vec<String> = motioon_script::check_expressions(trial)
        .into_iter()
        .map(|e| format!("{}.{} ({}): {}", e.layer, e.path, e.code, e.message))
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "expression error, nothing changed:\n{}",
            errors.join("\n")
        ))
    }
}

/// The custom shaders the commands put on layers (the names they write), built from their
/// files in `bundle`: a missing or broken one is refused with why, as an expression is. A
/// shader the batch does not name is not checked, so one broken elsewhere refuses nothing.
pub(super) fn check_shaders(bundle: &Path, commands: &[Command]) -> Result<(), String> {
    fn names(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => {
                if o.get("type").and_then(Value::as_str) == Some("shader")
                    && let Some(name) = o.get("name").and_then(Value::as_str)
                    && !out.iter().any(|n| n == name)
                {
                    out.push(name.to_string());
                }
                o.values().for_each(|v| names(v, out));
            }
            Value::Array(a) => a.iter().for_each(|v| names(v, out)),
            _ => {}
        }
    }
    let mut written = Vec::new();
    for c in commands {
        if let Ok(v) = serde_json::to_value(c) {
            names(&v, &mut written);
        }
    }
    let errors: Vec<String> = written
        .iter()
        .filter_map(|name| motioon_engine::custom_shader::load(bundle, name).err())
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "shader error, nothing changed (write_shader writes or fixes a shader):\n{}",
            errors.join("\n")
        ))
    }
}

/// The project view given to the script: structure and IDs (not the full document; no large values).
/// Brand colors and fonts are the project's own over `inherited`, its workspace's.
pub(super) fn script_view(project: &Project, inherited: &Brand) -> Value {
    json!({
        "name": project.name,
        "main": project.main,
        "formats": project.formats.iter().map(|f| json!({
            "id": f.id, "width": f.width, "height": f.height, "safe": f.safe_rect(),
            "enabled": f.enabled,
        })).collect::<Vec<_>>(),
        "brand": project.effective_brand(inherited),
        "variables": project.variables,
        "assets": project.assets.iter().map(|a| json!({
            "id": a.id, "kind": a.kind, "width": a.width, "height": a.height, "duration": a.duration,
        })).collect::<Vec<_>>(),
        "compositions": project.compositions.iter().map(|c| json!({
            "id": c.id, "duration": c.duration.as_secs_f64(), "motion_cues": c.motion_cues,
            "layers": c.layers.iter().map(|l| json!({
                "id": l.id, "name": l.name, "kind": l.kind.id(),
                "start": l.start.as_secs_f64(),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

/// Turns a generator result into an op list: `{"op": ...}` as is, layer objects
/// (those with a `kind` field) become `add_layer`.
pub(super) fn generator_ops(result: Value) -> Result<Vec<Value>, String> {
    let Value::Array(items) = result else {
        return Err("the script must return an array (ops or layers): `return [...]`".into());
    };
    items
        .into_iter()
        .enumerate()
        .map(|(i, v)| match &v {
            Value::Object(o) if o.contains_key("op") => Ok(v),
            Value::Object(o) if o.contains_key("kind") => {
                Ok(json!({"op": "add_layer", "layer": v}))
            }
            _ => Err(format!(
                "array item #{i} is neither an op nor a layer (no \"op\" or \"kind\" field)"
            )),
        })
        .collect()
}

/// Moves every keyframe in `v` (any depth) later by `delay`.
fn retime(v: &mut Value, delay: motioon_model::Time) {
    if delay == motioon_model::Time::ZERO {
        return;
    }
    motioon_model::path::for_each_property_mut(v, &mut |p| {
        *p = motioon_model::timing::shift_property(p, delay)
    });
}

/// `put_text_on_path`: a text laid along a shape layer's outline, where that shape is. The
/// text takes a copy of the shape (later edits to the shape layer do not follow) and a
/// transform that puts the copy over the original; the shape layer is left as it is.
pub(super) fn expand_text_on_path(
    obj: &serde_json::Map<String, Value>,
    project: &Project,
) -> Result<Value, String> {
    use motioon_model::{Layer, LayerKind, Property, Vec2};
    let get = |k: &str| obj.get(k).and_then(Value::as_str);
    let text_id = get("layer").ok_or("`layer` is required (the text to lay along the path)")?;
    let path_id = get("path_layer").or_else(|| get("path")).ok_or(
        "`path_layer` is required (the shape layer whose outline the text follows); nothing was changed",
    )?;
    let find = |id: &str| -> Option<Layer> {
        project
            .find_layer(&id.into())
            .map(|(c, i)| c.layers[i].clone())
    };
    let text = find(text_id).ok_or_else(|| {
        format!("put_text_on_path: layer not found: {text_id}; nothing was changed")
    })?;
    let shape_layer = find(path_id).ok_or_else(|| {
        format!("put_text_on_path: layer not found: {path_id}; nothing was changed")
    })?;
    let LayerKind::Text(_) = &text.kind else {
        return Err(format!(
            "put_text_on_path: '{text_id}' is not a text layer (only a text can follow a path); nothing was changed"
        ));
    };
    let LayerKind::Shape(shape) = &shape_layer.kind else {
        return Err(format!(
            "put_text_on_path: '{path_id}' is not a shape layer: give a path, ellipse, rect, polygon or star layer as path_layer; nothing was changed"
        ));
    };
    if text.parent != shape_layer.parent {
        return Err(format!(
            "put_text_on_path: '{text_id}' and '{path_id}' have different parents, so their positions mean different things: give them the same parent first; nothing was changed"
        ));
    }
    let tr = &shape_layer.transform;
    let at_start = motioon_model::Time::ZERO;
    // A local point p lands at `position + rotate·scale (p - a)`, `a` the layer's anchor point
    // in local coordinates. The text's anchor goes in the middle of its box (the shape's box
    // as a text on a path has it), so its position moves by the difference of the two `a`.
    let anchor = tr.anchor.sample(at_start);
    let shape_anchor = motioon_engine::shape_content_box(&shape.shape, at_start)
        .map_or(Vec2::new(0.0, 0.0), |b| {
            Vec2::new(b.x0 + anchor.x * b.width(), b.y0 + anchor.y * b.height())
        });
    let text_box = motioon_engine::text_path_box(&shape.shape, at_start);
    let scale = tr.scale.sample(at_start);
    let (sin, cos) = tr.rotation.sample(at_start).to_radians().sin_cos();
    let local = Vec2::new(
        (text_box.center().x - shape_anchor.x) * scale.x,
        (text_box.center().y - shape_anchor.y) * scale.y,
    );
    let shift = Vec2::new(local.x * cos - local.y * sin, local.x * sin + local.y * cos);
    let mut position = tr.position.clone();
    match &mut position {
        Property::Static(p) => *p = Vec2::new(p.x + shift.x, p.y + shift.y),
        Property::Animated { keyframes } => {
            for k in keyframes {
                k.v = Vec2::new(k.v.x + shift.x, k.v.y + shift.y);
            }
        }
        Property::Bound { .. } => {}
    }
    // Keyframe times count from the layer's start, so the copied animation is moved by the
    // difference of the two starts to keep happening when it happened on the shape layer.
    let delay = shape_layer.start - text.start;
    let to = |v: Result<Value, serde_json::Error>| {
        v.map(|mut v| {
            retime(&mut v, delay);
            v
        })
        .map_err(|e| e.to_string())
    };
    let path = serde_json::json!({
        "shape": to(serde_json::to_value(&shape.shape))?,
        "offset": obj.get("offset").cloned().unwrap_or(Value::from(0.0)),
        "flip": obj.get("flip").and_then(Value::as_bool).unwrap_or(false),
    });
    let set = |p: &str, value: Value| serde_json::json!({"op": "set_layer_value", "layer": text_id, "path": p, "value": value});
    Ok(Value::Array(vec![
        set("path", path),
        // A text on a path is not bent along an arc as well.
        set("curve", Value::from(0.0)),
        set("transform.anchor", serde_json::json!([0.5, 0.5])),
        set("transform.position", to(serde_json::to_value(&position))?),
        set(
            "transform.rotation",
            to(serde_json::to_value(&tr.rotation))?,
        ),
        set("transform.scale", to(serde_json::to_value(&tr.scale))?),
    ]))
}

/// `set_keyframe` / `remove_keyframe`: one keyframe of a property at a time (layer-local, as
/// keyframe times are), as the `set_layer_value` of the property's new keyframes. Without a
/// value, set_keyframe holds the value the property has there (the editor's ◇ button).
fn expand_keyframe(
    kind: &str,
    obj: &mut serde_json::Map<String, Value>,
    project: &Project,
) -> Result<Value, String> {
    let text = |key: &str| obj.get(key).and_then(Value::as_str).map(str::to_string);
    let layer_id = text("layer").ok_or("`layer` is required")?;
    let path =
        text("path").ok_or("`path` is required, e.g. \"opacity\" or \"transform.position\"")?;
    let at = match obj.get("t") {
        Some(Value::String(s)) => s.parse::<Time>().map_err(|e| format!("`t`: {e}"))?,
        Some(Value::Number(n)) => Time::from_secs_f64(n.as_f64().unwrap_or(0.0)),
        _ => {
            return Err(
                "`t` is required: the time relative to the layer's start, e.g. \"1.2s\"".into(),
            );
        }
    };
    let (comp, i) = project
        .find_layer(&layer_id.as_str().into())
        .ok_or_else(|| format!("no layer '{layer_id}'"))?;
    let layer = &comp.layers[i];
    let base = motioon_model::inspect::layer_value(layer, &path)
        .ok_or_else(|| format!("layer '{layer_id}' has no value at '{path}'"))?;
    if base.get("var").is_some() {
        return Err(format!(
            "{layer_id}.{path} is bound to a variable: change the variable, or set a value first to unbind it"
        ));
    }
    // Keyframes a millisecond apart are the same moment.
    let tolerance = Time::from_millis(1);
    let times = motioon_model::inspect::property_key_times(&base);
    let value = if kind == "remove_keyframe" {
        if motioon_model::inspect::keyframe_at(&base, at, tolerance).is_none() {
            let list: Vec<String> = times.iter().map(ToString::to_string).collect();
            return Err(format!(
                "{layer_id}.{path} has no keyframe at {at} (its keyframes: {})",
                if list.is_empty() {
                    "none, it is not animated".to_string()
                } else {
                    list.join(", ")
                }
            ));
        }
        motioon_model::inspect::remove_keyframes(&base, &[at], tolerance)
    } else {
        // Keyframes write their value as "v": agents send it that way too.
        let new = match obj.get("value").or_else(|| obj.get("v")) {
            Some(v) if !v.is_null() => v.clone(),
            _ => motioon_model::inspect::sample_layer_property(layer, &path, at)?,
        };
        let mut value = if base.get("keyframes").is_some() {
            motioon_model::inspect::with_value_at(&base, at, new)
        } else if at > Time::ZERO {
            // A static property becomes an animation from its value to the new one.
            serde_json::json!({"keyframes": [{"t": "0s", "v": base}, {"t": at.to_string(), "v": new}]})
        } else {
            serde_json::json!({"keyframes": [{"t": at.to_string(), "v": new}]})
        };
        if let Some(ease) = obj.get("ease").filter(|e| !e.is_null())
            && let Some(keys) = value.get_mut("keyframes").and_then(Value::as_array_mut)
            && let Some(key) = keys.iter_mut().find(|k| {
                k.get("t")
                    .and_then(Value::as_str)
                    .and_then(|t| t.parse::<Time>().ok())
                    .is_some_and(|t| (t.0 - at.0).abs() <= tolerance.0)
            })
        {
            key["ease"] = ease.clone();
        }
        value
    };
    Ok(
        serde_json::json!({"op": "set_layer_value", "layer": layer_id, "path": path, "value": value}),
    )
}

/// A time field of an operation: "1.2s" or a number of seconds; `None` when it is not given.
fn time_field(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<Time>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => s
            .parse::<Time>()
            .map(Some)
            .map_err(|e| format!("`{key}`: {e}")),
        Some(Value::Number(n)) => Ok(Some(Time::from_secs_f64(n.as_f64().unwrap_or(0.0)))),
        Some(other) => Err(format!("`{key}` is a time like \"1.2s\", not {other}")),
    }
}

/// The keyframe times of `property` within `from`..=`to` (all without them).
fn keys_within(property: &Value, from: Option<Time>, to: Option<Time>) -> Vec<Time> {
    motioon_model::inspect::property_key_times(property)
        .into_iter()
        .filter(|t| from.is_none_or(|f| *t >= f) && to.is_none_or(|e| *t <= e))
        .collect()
}

/// `move_keyframes`: the keyframes of layers (every animated property, or `paths`) within a
/// window moved by `by`, as the editor's drag of selected keys does; one set_layer_value per
/// property.
fn expand_move_keyframes(
    obj: &mut serde_json::Map<String, Value>,
    project: &Project,
) -> Result<Value, String> {
    let by =
        time_field(obj, "by")?.ok_or("`by` is required: how far, e.g. \"0.5s\" or \"-0.25s\"")?;
    let (from, to) = (time_field(obj, "from")?, time_field(obj, "to")?);
    let mut layers: Vec<String> = Vec::new();
    if let Some(l) = obj.get("layer").and_then(Value::as_str) {
        layers.push(l.to_string());
    }
    for l in obj
        .get("layers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(l) = l.as_str() {
            layers.push(l.to_string());
        }
    }
    if layers.is_empty() {
        return Err("`layer` (or `layers`) is required".into());
    }
    let wanted: Vec<String> = obj
        .get("paths")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(str::to_string))
        .chain(obj.get("path").and_then(Value::as_str).map(str::to_string))
        .collect();
    let tolerance = Time::from_millis(1);
    let mut out = Vec::new();
    for id in &layers {
        let (comp, i) = project
            .find_layer(&id.as_str().into())
            .ok_or_else(|| format!("no layer '{id}'"))?;
        let layer = &comp.layers[i];
        let animated = motioon_model::inspect::animated_properties(layer);
        let paths: Vec<String> = if wanted.is_empty() {
            animated.iter().map(|(p, _)| p.clone()).collect()
        } else {
            for p in &wanted {
                if !animated.iter().any(|(a, _)| a == p) {
                    let list: Vec<&str> = animated.iter().map(|(a, _)| a.as_str()).collect();
                    return Err(format!(
                        "{id}.{p} has no keyframes (animated: {})",
                        if list.is_empty() {
                            "nothing".to_string()
                        } else {
                            list.join(", ")
                        }
                    ));
                }
            }
            wanted.clone()
        };
        for path in paths {
            let Some(base) = motioon_model::inspect::layer_value(layer, &path) else {
                continue;
            };
            let times = keys_within(&base, from, to);
            if times.is_empty() {
                continue;
            }
            let value = motioon_model::inspect::move_keyframes(&base, &times, by, tolerance);
            out.push(serde_json::json!({"op": "set_layer_value", "layer": id, "path": path, "value": value}));
        }
    }
    if out.is_empty() {
        return Err("no keyframe in that window: nothing to move".into());
    }
    Ok(Value::Array(out))
}

/// `copy_keyframes`: the keyframes of one property (within a window) put on a property of a
/// layer (the same, or another) starting at `at`, their spacing kept, as the editor's copy and
/// paste at the playhead does; keyframes already at those moments are replaced.
fn expand_copy_keyframes(
    obj: &mut serde_json::Map<String, Value>,
    project: &Project,
) -> Result<Value, String> {
    let text = |key: &str| obj.get(key).and_then(Value::as_str).map(str::to_string);
    let from_layer = text("layer").ok_or("`layer` is required: where the keyframes are")?;
    let path = text("path").ok_or("`path` is required, e.g. \"transform.scale\"")?;
    let to_layer = text("to_layer").unwrap_or_else(|| from_layer.clone());
    let to_path = text("to_path").unwrap_or_else(|| path.clone());
    let at = time_field(obj, "at")?
        .ok_or("`at` is required: where the first keyframe goes, from the target layer's start")?;
    let (from, to) = (time_field(obj, "from")?, time_field(obj, "to")?);
    let (comp, i) = project
        .find_layer(&from_layer.as_str().into())
        .ok_or_else(|| format!("no layer '{from_layer}'"))?;
    let source = motioon_model::inspect::layer_value(&comp.layers[i], &path)
        .ok_or_else(|| format!("layer '{from_layer}' has no value at '{path}'"))?;
    let times = keys_within(&source, from, to);
    let Some(first) = times.first().copied() else {
        return Err(format!(
            "{from_layer}.{path} has no keyframes there to copy"
        ));
    };
    let keys: Vec<Value> = source["keyframes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|k| {
            k.get("t")
                .and_then(Value::as_str)
                .and_then(|t| t.parse::<Time>().ok())
                .is_some_and(|t| times.contains(&t))
        })
        .map(|k| {
            let t: Time = k["t"]
                .as_str()
                .and_then(|t| t.parse().ok())
                .unwrap_or(first);
            let mut k = k.clone();
            k["t"] = Value::from(Time(at.0 + t.0 - first.0).to_string());
            k
        })
        .collect();
    let (comp, i) = project
        .find_layer(&to_layer.as_str().into())
        .ok_or_else(|| format!("no layer '{to_layer}'"))?;
    let target = motioon_model::inspect::layer_value(&comp.layers[i], &to_path)
        .ok_or_else(|| format!("layer '{to_layer}' has no value at '{to_path}'"))?;
    if target.get("var").is_some() {
        return Err(format!("{to_layer}.{to_path} is bound to a variable"));
    }
    let value = motioon_model::inspect::put_keyframes(&target, &keys, Time::from_millis(1));
    Ok(
        serde_json::json!({"op": "set_layer_value", "layer": to_layer, "path": to_path, "value": value}),
    )
}

/// `place_asset`: a layer of an asset the project has, on top of a composition (the main one
/// by default) from a time, fitted to a format (the main one by default), as the editor's
/// "add to the timeline at the playhead" does.
fn place_asset(
    obj: &serde_json::Map<String, Value>,
    project: &Project,
) -> Result<Vec<Command>, String> {
    let asset_id = obj
        .get("asset")
        .and_then(Value::as_str)
        .ok_or("`asset` is required: an asset id (list_assets)")?;
    let Some(asset) = project.assets.iter().find(|a| a.id.0 == asset_id) else {
        let ids: Vec<&str> = project.assets.iter().map(|a| a.id.0.as_str()).collect();
        return Err(format!(
            "no asset '{asset_id}'. Options: {}",
            if ids.is_empty() {
                "none (import_file or import_url brings one)".to_string()
            } else {
                ids.join(", ")
            }
        ));
    };
    let comp: motioon_model::CompId = obj
        .get("comp")
        .and_then(Value::as_str)
        .map(Into::into)
        .unwrap_or_else(|| project.main.clone());
    if project.composition(&comp).is_none() {
        let ids: Vec<&str> = project
            .compositions
            .iter()
            .map(|c| c.id.0.as_str())
            .collect();
        return Err(format!(
            "no composition '{comp}'. Options: {}",
            ids.join(", ")
        ));
    }
    let format = match obj.get("format").and_then(Value::as_str) {
        Some(f) => project
            .formats
            .iter()
            .find(|x| x.id.0 == f)
            .ok_or_else(|| {
                let ids: Vec<&str> = project.formats.iter().map(|x| x.id.0.as_str()).collect();
                format!("unknown format '{f}'. Options: {}", ids.join(", "))
            })?,
        None => project.main_format().ok_or("the project has no format")?,
    };
    let start = time_field(obj, "at")?.unwrap_or(Time::ZERO);
    let place = motioon_media::Placement {
        comp: &comp,
        format,
        start,
    };
    let mut command =
        motioon_media::place_asset_command(project, asset, place).ok_or_else(|| {
            format!("'{asset_id}' is a font: it has no layer (text uses its family in font.family)")
        })?;
    // Where in the draw order, as add_layer takes it (default on top).
    if let (Some(at), Command::AddLayer { index, .. }) =
        (obj.get("index").and_then(Value::as_u64), &mut command)
    {
        *index = Some(at as usize);
    }
    // The id the agent asked for, when no layer has it.
    if let (Some(id), Command::AddLayer { layer, .. }) =
        (obj.get("id").and_then(Value::as_str), &mut command)
    {
        if project.find_layer(&id.into()).is_some() {
            return Err(format!("there is already a layer '{id}': pick another id"));
        }
        layer.id = id.into();
    }
    Ok(vec![command])
}

/// `set_pitch`: a video's or a sound's pitch shifted by semitones, its speed kept, as the
/// `set_layer_value` of its `pitch`; refused outside -12..12 or on a layer with no sound.
/// `{"op": "nudge", "layer": "title", "by": [0, 40], "format"?: "1x1"}`: the layer's position
/// moved by `by`, still or keyframed (every keyframe moved alike), as the `set_layer_value`
/// that writes it: in `format` (what it shows there, its own override or the main one) when
/// one is named.
fn expand_nudge(
    obj: &mut serde_json::Map<String, Value>,
    project: &Project,
) -> Result<Value, String> {
    let layer = obj
        .get("layer")
        .and_then(Value::as_str)
        .ok_or("`layer` is required: the layer to move")?
        .to_string();
    let by = obj
        .get("by")
        .and_then(Value::as_array)
        .and_then(|a| Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)))
        .ok_or("`by` is required: [dx, dy] in pixels, e.g. [0, 40] to move it 40 px down")?;
    let format = obj
        .get("format")
        .and_then(Value::as_str)
        .map(str::to_string);
    let moved = motioon_model::layer_ops::nudged_position(
        project,
        &layer.as_str().into(),
        by,
        format.as_deref().map(Into::into).as_ref(),
    )?;
    // In a format: written there alone, as set_layer_value with "format" is.
    Ok(match format {
        Some(f) => {
            serde_json::json!({"op": "set_override", "format": f, "layer": layer, "path": "transform.position", "value": moved})
        }
        None => {
            serde_json::json!({"op": "set_layer_value", "layer": layer, "path": "transform.position", "value": moved})
        }
    })
}

fn expand_set_pitch(
    obj: &mut serde_json::Map<String, Value>,
    project: &Project,
) -> Result<Value, String> {
    let layer = obj
        .get("layer")
        .and_then(Value::as_str)
        .ok_or("`layer` is required: a video or audio layer")?
        .to_string();
    let semitones = obj
        .get("semitones")
        .or_else(|| obj.get("pitch"))
        .and_then(Value::as_f64)
        .ok_or("`semitones` is required: -12..12, e.g. -3 for a deeper voice, 0 as recorded")?;
    if !(-12.0..=12.0).contains(&semitones) {
        return Err(format!(
            "pitch {semitones} is outside -12..12 semitones (12 is an octave)"
        ));
    }
    let (comp, i) = project
        .find_layer(&layer.as_str().into())
        .ok_or_else(|| format!("no layer '{layer}'"))?;
    if comp.layers[i].clip().is_none() {
        return Err(format!("'{layer}' is not a video or audio layer"));
    }
    Ok(
        serde_json::json!({"op": "set_layer_value", "layer": layer, "path": "pitch", "value": semitones}),
    )
}
