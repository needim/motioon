//! Layer-level analyses (shared by the editor, CLI and MCP): rhythm and subject cutout.

use std::path::Path;

use anyhow::{Context, Result, bail};
use motioon_model::bundle::ASSETS_DIR;
use motioon_model::{
    Asset, AssetId, Command, Composition, ImageLayer, Layer, LayerId, LayerKind, LayerOverride,
    Project,
};

use crate::beats::{BeatAnalysis, analyze_beats};
use crate::vision::lift_subject;

/// How loud a layer is over time: one value per slice of `step` seconds.
pub struct AudioLevels {
    /// Composition time of the first slice.
    pub start: f64,
    pub step: f64,
    /// Loudness of each slice in dB below full scale (RMS; -90 is silence).
    pub db: Vec<f32>,
    /// The loudest sample. (The layer's volume is not applied: these are the source's levels.)
    pub peak_db: f32,
}

/// Loudness of an audio layer (or a video layer with sound) across its visible range, in
/// **composition** time. `step`: the slice length in seconds; `None` splits the range in 60.
pub fn levels_for_layer(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    layer: &LayerId,
    step: Option<f64>,
) -> Result<AudioLevels> {
    let l = comp
        .layer(layer)
        .with_context(|| format!("no layer '{layer}'"))?;
    let Some(clip) = l.clip() else {
        bail!("'{layer}' is not an audio or video layer");
    };
    let (asset, trim, looping) = (clip.asset, clip.trim_in, clip.looping);
    let a = project
        .asset(asset)
        .with_context(|| format!("no asset '{asset}'"))?;
    if !a.has_sound() {
        bail!("layer '{layer}' has no audio");
    }
    let pcm = crate::audio::decode_audio(&bundle.join(&a.path))?;
    let (start, end) = l.visible_span(comp.duration);
    let (start, end) = (start.as_secs_f64(), end.as_secs_f64());
    let len = pcm.duration();
    let map = clip.speed_map(end - start);
    // Without looping the sound stops where the source does.
    let end = clip
        .source_end(&map, len)
        .map_or(end, |out| end.min(start + out));
    if end <= start || len <= 0.0 {
        bail!("layer '{layer}' has no sound in the composition");
    }
    let step = step.unwrap_or((end - start) / 60.0).clamp(0.02, 10.0);
    let slices = (((end - start) / step).ceil() as usize).clamp(1, 600);
    let rate = crate::SAMPLE_RATE as f64;
    let frames = pcm.frames() as i64;
    let mut db = Vec::with_capacity(slices);
    let mut peak = 0.0f32;
    for s in 0..slices {
        let from = ((trim.as_secs_f64() + map.source(s as f64 * step)) * rate) as i64;
        let to = ((trim.as_secs_f64() + map.source((s + 1) as f64 * step)) * rate) as i64;
        let (mut sum, mut n) = (0.0f64, 0u32);
        // Every 8th frame is plenty for a level.
        let mut f = from;
        while f < to {
            let at = if looping {
                f.rem_euclid(frames.max(1))
            } else {
                f
            };
            if (0..frames).contains(&at) {
                let i = at as usize * 2;
                let v = (pcm.samples[i] + pcm.samples[i + 1]) * 0.5;
                peak = peak.max(pcm.samples[i].abs()).max(pcm.samples[i + 1].abs());
                sum += (v * v) as f64;
                n += 1;
            }
            f += 8;
        }
        let rms = if n > 0 { (sum / n as f64).sqrt() } else { 0.0 };
        db.push((20.0 * rms.max(1e-9).log10()).max(-90.0) as f32);
    }
    Ok(AudioLevels {
        start,
        step,
        db,
        peak_db: (20.0 * peak.max(1e-9).log10()).max(-90.0),
    })
}

/// Rhythm of an audio layer or a video layer with audio; times are in **composition** seconds
/// (with the layer's start and trim applied, filtered to the visible range). Also the beats in
/// seconds of the source, as the layer keeps them (`beats`).
pub fn beats_for_layer(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    layer: &LayerId,
) -> Result<(BeatAnalysis, Vec<f64>)> {
    let l = comp
        .layer(layer)
        .with_context(|| format!("no layer '{layer}'"))?;
    let Some(clip) = l.clip() else {
        bail!("'{layer}' is not an audio or video layer");
    };
    let (asset, trim, looping, speed) = (clip.asset, clip.trim_in, clip.looping, clip.speed);
    let a = project
        .asset(asset)
        .with_context(|| format!("no asset '{asset}'"))?;
    if !a.has_sound() {
        bail!("layer '{layer}' has no audio");
    }
    let pcm = crate::audio::decode_audio(&bundle.join(&a.path))?;
    let src = analyze_beats(&pcm);
    let (start, end) = l.visible_span(comp.duration);
    let (start, end) = (start.as_secs_f64(), end.as_secs_f64());
    let trim = trim.as_secs_f64();
    let len = pcm.duration();
    let map = clip.speed_map(end - start);
    let played = map.source(end - start);
    // Convert source time to composition time (repeat the source when looping), through the
    // layer's speed.
    let place = |times: &[f64]| -> Vec<(usize, f64)> {
        let mut out = Vec::new();
        let repeats = if looping && len > 0.0 {
            (played / len).ceil() as usize + 1
        } else {
            1
        };
        for r in 0..repeats {
            for (i, &t) in times.iter().enumerate() {
                // Before the in-point: trimmed off.
                let from_in = t + r as f64 * len - trim;
                let Some(local) = map.local(from_in).filter(|_| from_in >= -1e-6) else {
                    continue;
                };
                let at = start + local;
                if at >= start - 1e-6 && at < end {
                    out.push((i, motioon_model::round_to(at, 3)));
                }
            }
        }
        out.sort_by(|a, b| a.1.total_cmp(&b.1));
        out
    };
    let beats = place(&src.beats);
    // A steady speed changes the tempo too (a ramp has none of its own).
    let tempo = match speed {
        motioon_model::Property::Static(s) if *s > 0.0 => src.tempo * s,
        _ => src.tempo,
    };
    let saved = src
        .beats
        .iter()
        .map(|b| motioon_model::round_to(*b, 3))
        .collect();
    Ok((
        BeatAnalysis {
            tempo,
            strengths: beats.iter().map(|(i, _)| src.strengths[*i]).collect(),
            beats: beats.into_iter().map(|(_, t)| t).collect(),
            onsets: place(&src.onsets).into_iter().map(|(_, t)| t).collect(),
        },
        saved,
    ))
}

/// Cuts out the subject in an image layer: writes a new PNG asset with a transparent background and
/// returns commands that add an image layer right above the source, aligned with the same transform.
/// Putting text between them gives the "text behind the subject" effect. A video layer goes
/// through `lift_video_subject_commands`. The new layer is "<layer>-subject" (made unique);
/// its id is returned with the commands.
pub fn lift_subject_commands(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    layer: &LayerId,
) -> Result<(Vec<Command>, LayerId)> {
    let index = comp
        .layers
        .iter()
        .position(|l| &l.id == layer)
        .with_context(|| format!("no layer '{layer}'"))?;
    let source = &comp.layers[index];
    let new_layer_id = project.unique_layer_id(&format!("{layer}-subject"));
    let commands = if matches!(source.kind, LayerKind::Video(_)) {
        lift_video_subject_commands(project, bundle, comp, layer, &new_layer_id, &mut |_, _| {
            true
        })?
    } else {
        lift_image_subject_commands(project, bundle, comp, source, &new_layer_id)?
    };
    Ok((commands, new_layer_id.as_str().into()))
}

fn lift_image_subject_commands(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    source: &Layer,
    new_layer_id: &str,
) -> Result<Vec<Command>> {
    let layer = &source.id;
    let LayerKind::Image(img) = &source.kind else {
        bail!("'{layer}' is not an image or video layer");
    };
    let asset = project
        .asset(&img.asset)
        .with_context(|| format!("no asset '{}'", img.asset))?;

    let assets_dir = bundle.join(ASSETS_DIR);
    std::fs::create_dir_all(&assets_dir)?;
    let stem = Path::new(&asset.path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "subject".into());
    let name =
        motioon_model::bundle::free_file_name(&assets_dir, &format!("{stem}-subject"), "png");
    let out = assets_dir.join(&name);
    lift_subject(&bundle.join(&asset.path), &out)?;
    // An asset as any file imported is, as the video's matte is.
    let taken: Vec<AssetId> = project.assets.iter().map(|a| a.id.clone()).collect();
    let new_asset = crate::import_file(bundle, &out, &taken)?;
    image_subject_commands(project, comp, source, new_asset, new_layer_id)
}

fn image_subject_commands(
    project: &Project,
    comp: &Composition,
    source: &Layer,
    new_asset: Asset,
    new_layer_id: &str,
) -> Result<Vec<Command>> {
    let index = comp
        .layers
        .iter()
        .position(|l| l.id == source.id)
        .context("source layer not found")?;
    let make = |source: &Layer| {
        let mut lifted = source.clone();
        lifted.id = new_layer_id.into();
        lifted.name = format!(
            "{} (subject)",
            if source.name.is_empty() {
                &source.id.0
            } else {
                &source.name
            }
        );
        lifted.kind = LayerKind::Image(ImageLayer {
            asset: new_asset.id.clone(),
        });
        Ok(vec![lifted])
    };
    let mut layers = make(source)?;
    let mut overrides = lift_format_overrides(project, source, &layers, make)?;
    Ok(vec![
        Command::AddAsset {
            asset: Box::new(new_asset),
        },
        Command::AddLayer {
            comp: comp.id.clone(),
            index: Some(index + 1),
            overrides: overrides.remove(0),
            layer: Box::new(layers.remove(0)),
        },
    ])
}

/// The subject of a video layer, frame by frame: writes a matte video of it (white where the
/// subject is) into the bundle and returns the commands that put above the layer a group
/// (`<new_layer_id>-group`) holding, aligned with it (same transform, timing, in-point, speed
/// and loop), a luminance mask of the matte (`<new_layer_id>-matte`) and a muted copy of the
/// video it masks (`new_layer_id`): the subject alone. A layer put between the video and the
/// group is behind the subject.
pub fn lift_video_subject_commands(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    layer: &LayerId,
    new_layer_id: &str,
    progress: &mut dyn FnMut(usize, usize) -> bool,
) -> Result<Vec<Command>> {
    let index = comp
        .layers
        .iter()
        .position(|l| &l.id == layer)
        .with_context(|| format!("no layer '{layer}'"))?;
    let source = &comp.layers[index];
    let LayerKind::Video(video) = &source.kind else {
        bail!("'{layer}' is not a video layer");
    };
    let asset = project
        .asset(&video.asset)
        .with_context(|| format!("no asset '{}'", video.asset))?;
    let assets_dir = bundle.join(ASSETS_DIR);
    std::fs::create_dir_all(&assets_dir)?;
    let stem = Path::new(&asset.path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "video".into());
    let name =
        motioon_model::bundle::free_file_name(&assets_dir, &format!("{stem}-subject-matte"), "mp4");
    let out = assets_dir.join(&name);
    crate::lift_video_subject(&bundle.join(&asset.path), &out, progress)?;
    let taken: Vec<AssetId> = project.assets.iter().map(|a| a.id.clone()).collect();
    let matte_asset = crate::import_file(bundle, &out, &taken)?;
    video_subject_commands(project, comp, source, matte_asset, new_layer_id)
}

/// Keep assembly separate from Vision so every format and the resulting undo step can be checked.
fn video_subject_commands(
    project: &Project,
    comp: &Composition,
    source: &Layer,
    matte_asset: Asset,
    new_layer_id: &str,
) -> Result<Vec<Command>> {
    let index = comp
        .layers
        .iter()
        .position(|l| l.id == source.id)
        .context("source layer not found")?;
    let make = |source: &Layer| video_subject_layers(source, &matte_asset.id, new_layer_id);
    let layers = make(source)?;
    let overrides = lift_format_overrides(project, source, &layers, make)?;
    let mut commands = vec![Command::AddAsset {
        asset: Box::new(matte_asset),
    }];
    for (i, (layer, overrides)) in layers.into_iter().zip(overrides).enumerate() {
        commands.push(Command::AddLayer {
            comp: comp.id.clone(),
            index: Some(index + i + 1),
            layer: Box::new(layer),
            overrides,
        });
    }
    Ok(commands)
}

fn video_subject_layers(
    source: &Layer,
    matte_asset: &AssetId,
    new_layer_id: &str,
) -> Result<Vec<Layer>> {
    let LayerKind::Video(video) = &source.kind else {
        bail!("'{}' is not a video layer", source.id);
    };
    let label = if source.name.is_empty() {
        source.id.0.clone()
    } else {
        source.name.clone()
    };
    // The mask and the copy go under a group of their own, so the mask masks only the copy,
    // not every layer above the video. The group stands where the video's coordinates start;
    // a video placed by a layout gives the group its layout and place instead.
    let mut group = motioon_model::Layer::new(format!("{label} (subject)"), LayerKind::Null);
    group.id = format!("{new_layer_id}-group").as_str().into();
    group.parent = source.parent.clone();
    group.start = source.start;
    group.duration = source.duration;
    let mut placed = source.transform.clone();
    if source.layout.is_some() {
        group.layout = source.layout;
        group.transform.position = source.transform.position.clone();
        placed.position = motioon_model::Vec2::new(0.0, 0.0).into();
    }
    let child = |id: String, name: String| {
        let mut l = source.clone();
        l.id = id.as_str().into();
        l.name = name;
        l.parent = Some(group.id.clone());
        l.layout = None;
        l.transform = placed.clone();
        l
    };
    let mut matte = child(
        format!("{new_layer_id}-matte"),
        format!("{label} (subject mask)"),
    );
    matte.mask = Some(motioon_model::MaskKind::Luminance);
    matte.effects.clear();
    matte.kind = LayerKind::Video(motioon_model::VideoLayer {
        asset: matte_asset.clone(),
        volume: 0.0.into(),
        beats: Vec::new(),
        eq: None,
        compressor: None,
        reverb: None,
        ..video.clone()
    });
    let mut subject = child(new_layer_id.to_string(), format!("{label} (subject only)"));
    subject.kind = LayerKind::Video(motioon_model::VideoLayer {
        volume: 0.0.into(),
        beats: Vec::new(),
        ..video.clone()
    });
    Ok(vec![group, matte, subject])
}

/// A format may move placement between layout and transform, so copying individual source
/// overrides is insufficient. Assemble the same layers from that format's unresolved source.
fn lift_format_overrides(
    project: &Project,
    source: &Layer,
    layers: &[Layer],
    make: impl Fn(&Layer) -> Result<Vec<Layer>>,
) -> Result<Vec<Vec<LayerOverride>>> {
    let base: Vec<serde_json::Value> = layers
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<_, _>>()?;
    let mut overrides = vec![Vec::new(); layers.len()];
    for format in &project.formats {
        if !format.overrides.iter().any(|o| o.layer == source.id) {
            continue;
        }
        // Bindings remain expressions in the copied layer, rather than being frozen here.
        let (resolved, _) = project.apply_overrides(&format.id);
        let (comp, i) = resolved
            .find_layer(&source.id)
            .context("source layer not found")?;
        for ((base, layer), overrides) in
            base.iter().zip(make(&comp.layers[i])?).zip(&mut overrides)
        {
            let value = serde_json::to_value(layer)?;
            let fields: std::collections::BTreeSet<_> = base
                .as_object()
                .unwrap()
                .keys()
                .chain(value.as_object().unwrap().keys())
                .collect();
            for field in fields {
                if base.get(field) != value.get(field) {
                    overrides.push(LayerOverride {
                        format: format.id.clone(),
                        path: field.clone(),
                        value: value.get(field).cloned().unwrap_or(serde_json::Value::Null),
                    });
                }
            }
        }
    }
    Ok(overrides)
}

#[cfg(test)]
mod lift_tests {
    use super::*;
    use motioon_model::{History, Time};
    use serde_json::json;

    fn fixture(parented: bool) -> Project {
        serde_json::from_value(json!({
            "schema_version": motioon_model::SCHEMA_VERSION,
            "name": "Lift placement", "main": "main",
            "formats": [
                {"id": "wide", "width": 1200, "height": 800},
                {"id": "square", "width": 800, "height": 800, "overrides": [
                    {"layer": "source", "path": "transform.position", "value": {"keyframes": [
                        {"t": "0s", "v": [200, 300]}, {"t": "2s", "v": [450, 550]}]}},
                    {"layer": "source", "path": "parent", "value": if parented { json!("other-parent") } else { json!(null) }},
                    {"layer": "source", "path": "layout", "value": null},
                    {"layer": "source", "path": "volume", "value": 2.0}
                ]},
                {"id": "portrait", "width": 800, "height": 1000, "overrides": [
                    {"layer": "source", "path": "parent", "value": null},
                    {"layer": "source", "path": "layout", "value": {"h": "center", "v": "bottom"}},
                    {"layer": "source", "path": "transform.position", "value": [25, -80]},
                    {"layer": "source", "path": "transform.scale", "value": [1.5, 1.5]}
                ]}
            ],
            "assets": [{"id": "clip", "kind": "video", "path": "clip.mp4", "width": 320, "height": 180,
                "duration": "4s", "has_audio": true}],
            "compositions": [{"id": "main", "duration": "4s", "layers": [
                {"id": "parent", "kind": "null", "transform": {"position": [90, 40], "rotation": 15}},
                {"id": "other-parent", "kind": "null", "transform": {"position": [210, 100], "scale": [0.8, 0.8]}},
                {"id": "source", "kind": "video", "asset": "clip", "start": "0.4s", "duration": "2.5s",
                    "parent": if parented { json!("parent") } else { json!(null) },
                    "layout": if parented { json!(null) } else { json!({"h": "center", "v": "center"}) },
                    "transform": {"position": [40, 60], "scale": [2, 2]}, "volume": 0.7}
            ]}]
        })).unwrap()
    }

    fn assert_aligned(project: &Project, ids: &[&str]) {
        let mut compositor = motioon_engine::Compositor::new();
        for format in &project.formats {
            let (resolved, skipped) = project.for_format(&format.id, motioon_model::Brand::empty());
            assert!(skipped.is_empty(), "{skipped:?}");
            for at in [0.4, 1.4, 2.4] {
                let geometry = compositor
                    .layer_geometry(
                        &resolved,
                        resolved.main_composition().unwrap(),
                        format,
                        Time::from_secs_f64(at),
                    )
                    .unwrap();
                let source = geometry.iter().find(|g| g.id.0 == "source").unwrap();
                for id in ids {
                    let lifted = geometry.iter().find(|g| g.id.0 == *id).unwrap();
                    for (a, b) in source
                        .world
                        .as_coeffs()
                        .into_iter()
                        .zip(lifted.world.as_coeffs())
                    {
                        assert!(
                            (a - b).abs() < 1e-8,
                            "{} at {at}: {id} is displaced",
                            format.id
                        );
                    }
                    assert_eq!(source.size, lifted.size);
                    assert_eq!(source.active, lifted.active);
                }
            }
        }
    }

    #[test]
    fn lifted_video_follows_format_placement_parents_and_layout_as_one_undo_step() {
        for parented in [false, true] {
            let mut project = fixture(parented);
            let before = serde_json::to_value(&project).unwrap();
            let comp = project.main_composition().unwrap();
            let source = comp.layer(&"source".into()).unwrap();
            let mut matte = project.assets[0].clone();
            matte.id = "matte".into();
            matte.has_audio = false;
            let commands = video_subject_commands(&project, comp, source, matte, "lifted").unwrap();
            let mut history = History::default();
            history
                .execute(&mut project, "Lift subject", commands)
                .unwrap();
            assert_aligned(&project, &["lifted", "lifted-matte"]);
            for format in &project.formats {
                let (resolved, _) = project.for_format(&format.id, motioon_model::Brand::empty());
                let comp = resolved.main_composition().unwrap();
                for id in ["lifted", "lifted-matte"] {
                    let LayerKind::Video(v) = &comp.layer(&id.into()).unwrap().kind else {
                        panic!("video")
                    };
                    assert_eq!(
                        v.volume,
                        0.0.into(),
                        "format overrides must not duplicate the sound"
                    );
                }
                assert_eq!(
                    comp.layer(&"lifted-matte".into()).unwrap().mask,
                    Some(motioon_model::MaskKind::Luminance)
                );
            }
            let after = serde_json::to_value(&project).unwrap();
            assert_eq!(
                history.undo(&mut project).unwrap().as_deref(),
                Some("Lift subject")
            );
            assert_eq!(serde_json::to_value(&project).unwrap(), before);
            history.redo(&mut project).unwrap();
            assert_eq!(serde_json::to_value(&project).unwrap(), after);
        }
    }

    #[test]
    fn lifted_image_keeps_format_placement_and_its_generated_asset() {
        let mut project = fixture(true);
        project.assets[0].kind = motioon_model::AssetKind::Image;
        project.find_layer_mut(&"source".into()).unwrap().kind = LayerKind::Image(ImageLayer {
            asset: "clip".into(),
        });
        project.formats[1].overrides.retain(|o| o.path != "volume");
        let comp = project.main_composition().unwrap();
        let source = comp.layer(&"source".into()).unwrap();
        let mut asset = project.assets[0].clone();
        asset.id = "cutout".into();
        let commands = image_subject_commands(&project, comp, source, asset, "lifted").unwrap();
        History::default()
            .execute(&mut project, "Lift subject", commands)
            .unwrap();
        assert_aligned(&project, &["lifted"]);
        for format in &project.formats {
            let (resolved, _) = project.for_format(&format.id, motioon_model::Brand::empty());
            let LayerKind::Image(image) = &resolved
                .main_composition()
                .unwrap()
                .layer(&"lifted".into())
                .unwrap()
                .kind
            else {
                panic!("image")
            };
            assert_eq!(image.asset.0, "cutout");
        }
    }
}
