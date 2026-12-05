//! Smart reframing: fits a video into a format with a different aspect ratio while keeping
//! the subject in frame. The result is written as that format's overrides
//! (the main format does not change).

use std::path::Path;

use anyhow::{Context, Result, bail};
use motioon_model::{Command, Composition, Format, LayerId, LayerKind, Project};
use serde_json::{Value, json};

use crate::vision::{SubjectKind, SubjectSample};

/// Camera path: position of the video center on the canvas (keyframes, layer-local seconds) and scale.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraPath {
    pub scale: f64,
    pub keys: Vec<(f64, (f64, f64))>,
}

/// Camera path from subject samples. `src`: the video's natural size, `dst`: the target canvas.
/// `trim_in`: the layer's start in the source (keyframe times become layer-local).
pub fn camera_path(
    samples: &[SubjectSample],
    src: (f64, f64),
    dst: (f64, f64),
    trim_in: f64,
    duration: f64,
) -> CameraPath {
    let (w, h) = src;
    let (cw, ch) = dst;
    // Fill the frame completely (cover).
    let scale = (cw / w).max(ch / h);
    let (sw, sh) = (w * scale, h * scale);
    let clamp = |x: f64, y: f64| {
        (
            x.clamp(cw - sw / 2.0, sw / 2.0),
            y.clamp(ch - sh / 2.0, sh / 2.0),
        )
    };
    let center = clamp(cw / 2.0, ch / 2.0);
    if samples.is_empty() {
        return CameraPath {
            scale,
            keys: vec![(0.0, center)],
        };
    }

    // Raw target for each sample: keep the subject focus on the canvas (a bit higher for faces).
    let raw: Vec<(f64, (f64, f64))> = samples
        .iter()
        .map(|s| {
            let (fx, fy) = s.focus();
            let target_y = if s.kind == SubjectKind::Face {
                ch * 0.42
            } else {
                ch * 0.5
            };
            let x = cw / 2.0 - (fx - 0.5) * sw;
            let y = target_y - (fy - 0.5) * sh;
            (s.t - trim_in, clamp(x, y))
        })
        .filter(|(t, _)| *t >= -0.25 && *t <= duration + 0.25)
        .collect();
    if raw.is_empty() {
        return CameraPath {
            scale,
            keys: vec![(0.0, center)],
        };
    }

    // Centered moving average (±0.75 s): removes jitter.
    let smooth: Vec<(f64, (f64, f64))> = raw
        .iter()
        .map(|&(t, _)| {
            let near: Vec<_> = raw.iter().filter(|(u, _)| (u - t).abs() <= 0.75).collect();
            let n = near.len() as f64;
            let x = near.iter().map(|(_, p)| p.0).sum::<f64>() / n;
            let y = near.iter().map(|(_, p)| p.1).sum::<f64>() / n;
            (t.clamp(0.0, duration), (x, y))
        })
        .collect();

    // Douglas–Peucker: the fewest keyframes that deviate from the path by at most 1.5% of the canvas.
    let tol = cw.min(ch) * 0.015;
    let mut keep = vec![false; smooth.len()];
    keep[0] = true;
    *keep.last_mut().unwrap() = true;
    simplify(&smooth, 0, smooth.len() - 1, tol, &mut keep);
    let mut keys: Vec<(f64, (f64, f64))> = smooth
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(p, _)| {
            (
                motioon_model::round_to(p.0, 3),
                (p.1.0.round(), p.1.1.round()),
            )
        })
        .collect();
    keys.dedup_by(|a, b| a.0 == b.0);
    if keys
        .iter()
        .all(|k| (k.1.0 - keys[0].1.0).abs() <= tol && (k.1.1 - keys[0].1.1).abs() <= tol)
    {
        keys.truncate(1);
    }
    CameraPath {
        scale: motioon_model::round_to(scale, 3),
        keys,
    }
}

fn simplify(p: &[(f64, (f64, f64))], a: usize, b: usize, tol: f64, keep: &mut [bool]) {
    if b <= a + 1 {
        return;
    }
    let (ta, pa) = p[a];
    let (tb, pb) = p[b];
    let mut worst = (0.0, a);
    for (i, &(t, q)) in p.iter().enumerate().take(b).skip(a + 1) {
        let k = if tb > ta { (t - ta) / (tb - ta) } else { 0.0 };
        let (ex, ey) = (pa.0 + (pb.0 - pa.0) * k, pa.1 + (pb.1 - pa.1) * k);
        let d = ((q.0 - ex).powi(2) + (q.1 - ey).powi(2)).sqrt();
        if d > worst.0 {
            worst = (d, i);
        }
    }
    if worst.0 > tol {
        keep[worst.1] = true;
        simplify(p, a, worst.1, tol, keep);
        simplify(p, worst.1, b, tol, keep);
    }
}

impl CameraPath {
    /// Property JSON for `transform.position`.
    pub fn position_json(&self) -> Value {
        if self.keys.len() == 1 {
            let (x, y) = self.keys[0].1;
            return json!([x, y]);
        }
        json!({
            "keyframes": self.keys.iter().map(|(t, (x, y))| json!({
                "t": format!("{t}s"), "v": [x, y], "ease": "easeInOutSine"
            })).collect::<Vec<_>>()
        })
    }
}

/// Override commands that reframe a video layer for `format` by tracking the subject.
/// The layer's position and scale change only in that format.
pub fn reframe_commands(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    layer: &LayerId,
    format: &Format,
) -> Result<(Vec<Command>, CameraPath, usize)> {
    let l = comp
        .layer(layer)
        .with_context(|| format!("no layer '{layer}'"))?;
    if l.parent.is_some() {
        bail!("'{layer}' has a parent; reframing only works on root layers");
    }
    let LayerKind::Video(v) = &l.kind else {
        bail!("'{layer}' is not a video layer");
    };
    let asset = project
        .asset(&v.asset)
        .with_context(|| format!("no asset '{}'", v.asset))?;
    let trim = v.trim_in.as_secs_f64();
    let (start, end) = l.visible_span(comp.duration);
    let duration = (end - start).as_secs_f64().max(0.0);
    let samples =
        crate::track_layer_subject(&bundle.join(&asset.path), trim, &v.speed, duration, 0.25)?;
    let path = camera_path(
        &samples,
        (asset.width.max(1) as f64, asset.height.max(1) as f64),
        (format.width as f64, format.height as f64),
        trim,
        duration,
    );
    let set = |p: &str, value: Value| Command::SetOverride {
        format: format.id.clone(),
        layer: layer.clone(),
        path: p.into(),
        value,
    };
    let mut commands = vec![
        set("transform.position", path.position_json()),
        set("transform.scale", json!([path.scale, path.scale])),
        set("transform.anchor", json!([0.5, 0.5])),
        set("transform.rotation", json!(0)),
    ];
    if l.layout.is_some() {
        commands.push(set("layout", Value::Null));
    }
    Ok((commands, path, samples.len()))
}

/// A video whose shape is far from a format's (9:16 in 16:9), shown whole in that format
/// rather than cropped: fitted inside it and centered, over a blurred, muted copy of itself
/// that fills the frame (no bars). The copy is a layer of its own right under the video, shown
/// only in that format (hidden elsewhere). Returns the commands and the copy's id.
pub fn fit_blur_commands(
    project: &Project,
    comp: &Composition,
    layer: &LayerId,
    format: &Format,
) -> Result<(Vec<Command>, LayerId)> {
    let index = comp
        .layers
        .iter()
        .position(|l| &l.id == layer)
        .with_context(|| format!("no layer '{layer}'"))?;
    let l = &comp.layers[index];
    if l.parent.is_some() {
        bail!("'{layer}' has a parent; reframing only works on root layers");
    }
    let LayerKind::Video(v) = &l.kind else {
        bail!("'{layer}' is not a video layer");
    };
    let asset = project
        .asset(&v.asset)
        .with_context(|| format!("no asset '{}'", v.asset))?;
    let (w, h) = (asset.width.max(1) as f64, asset.height.max(1) as f64);
    let (fw, fh) = (format.width as f64, format.height as f64);
    let round = |v: f64| motioon_model::round_to(v, 4);
    let contain = round((fw / w).min(fh / h));
    let cover = round((fw / w).max(fh / h));
    let center = json!([fw / 2.0, fh / 2.0]);
    let set = |id: &LayerId, p: &str, value: Value| Command::SetOverride {
        format: format.id.clone(),
        layer: id.clone(),
        path: p.into(),
        value,
    };
    let mut commands = vec![
        set(layer, "transform.position", center.clone()),
        set(layer, "transform.scale", json!([contain, contain])),
        set(layer, "transform.anchor", json!([0.5, 0.5])),
        set(layer, "transform.rotation", json!(0)),
    ];
    if l.layout.is_some() {
        commands.push(set(layer, "layout", Value::Null));
    }
    // The backdrop: the same video, muted and blurred, hidden but in this format.
    let id = LayerId(motioon_model::naming::unique_id(
        &format!("{layer}-backdrop"),
        |id| project.find_layer(&id.into()).is_some(),
    ));
    let mut backdrop = l.clone();
    backdrop.id = id.clone();
    backdrop.name = format!(
        "{} (blurred backdrop)",
        if l.name.is_empty() { &l.id.0 } else { &l.name }
    );
    backdrop.hidden = true;
    backdrop.layout = None;
    backdrop.mask = None;
    backdrop.effects = vec![motioon_model::effects::Effect::new(
        motioon_model::effects::EffectKind::Blur {
            radius: (fw.max(fh) * 0.03).round().into(),
        },
    )];
    if let LayerKind::Video(v) = &mut backdrop.kind {
        v.volume = 0.0.into();
    }
    commands.push(Command::AddLayer {
        comp: comp.id.clone(),
        index: Some(index),
        overrides: Vec::new(),
        layer: Box::new(backdrop),
    });
    commands.push(set(&id, "hidden", json!(false)));
    commands.push(set(&id, "transform.position", center));
    commands.push(set(&id, "transform.scale", json!([cover, cover])));
    commands.push(set(&id, "transform.anchor", json!([0.5, 0.5])));
    commands.push(set(&id, "transform.rotation", json!(0)));
    Ok((commands, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tall_video_is_fitted_whole_in_a_wide_format_over_a_blurred_copy() {
        let mut project: Project = serde_json::from_value(json!({
            "schema_version": motioon_model::SCHEMA_VERSION,
            "name": "t",
            "formats": [
                {"id": "9x16", "width": 1080, "height": 1920},
                {"id": "16x9", "width": 1920, "height": 1080}
            ],
            "assets": [{"id": "clip", "name": "clip", "path": "clip.mp4", "kind": "video",
                        "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "duration": "4s", "layers": [
                {"id": "title", "kind": "null"},
                {"id": "clip", "kind": "video", "asset": "clip",
                 "transform": {"position": [540, 960]}}
            ]}],
            "main": "main"
        }))
        .unwrap();
        let comp = project.main_composition().unwrap().clone();
        let wide = project.formats[1].clone();
        let (commands, id) = fit_blur_commands(&project, &comp, &"clip".into(), &wide).unwrap();
        for c in commands {
            motioon_model::command::apply(&mut project, c).unwrap();
        }
        assert_eq!(id.0, "clip-backdrop");
        let layers = &project.main_composition().unwrap().layers;
        assert_eq!(layers[1].id, id, "right under the video");
        let backdrop = serde_json::to_value(&layers[1]).unwrap();
        assert_eq!(
            backdrop["hidden"],
            json!(true),
            "hidden in the other formats"
        );
        assert_eq!(backdrop["volume"], json!(0.0), "muted");
        assert_eq!(backdrop["effects"][0]["type"], json!("blur"));
        let own = |layer: &str, path: &str| wide_overrides(&project, layer, path);
        // The video whole inside the frame (1080 / 1920 of its height), the copy filling it.
        assert_eq!(own("clip", "transform.scale"), json!([0.5625, 0.5625]));
        assert_eq!(
            own("clip-backdrop", "transform.scale"),
            json!([1.7778, 1.7778])
        );
        assert_eq!(own("clip-backdrop", "hidden"), json!(false));
        assert_eq!(own("clip", "transform.position"), json!([960.0, 540.0]));
        assert!(project.validate(motioon_model::Brand::empty()).is_empty());
    }

    fn wide_overrides(project: &Project, layer: &str, path: &str) -> Value {
        project.formats[1]
            .overrides
            .iter()
            .find(|o| o.layer.0 == layer && o.path == path)
            .map(|o| o.value.clone())
            .unwrap_or(Value::Null)
    }

    fn face(t: f64, fx: f64, fy: f64) -> SubjectSample {
        SubjectSample {
            t,
            x: fx - 0.1,
            y: fy - 0.1,
            w: 0.2,
            h: 0.2,
            kind: SubjectKind::Face,
        }
    }

    #[test]
    fn landscape_to_vertical_follows_the_face_and_stays_covered() {
        // 1920×1080 → 1080×1920: scale 1920/1080; the face moves from left to right.
        let samples: Vec<_> = (0..=16)
            .map(|i| face(i as f64 * 0.25, 0.2 + 0.6 * i as f64 / 16.0, 0.5))
            .collect();
        let p = camera_path(&samples, (1920.0, 1080.0), (1080.0, 1920.0), 0.0, 4.0);
        assert!((p.scale - 1.778).abs() < 1e-3);
        let sw = 1920.0 * p.scale;
        for (_, (x, _)) in &p.keys {
            assert!(
                *x >= 1080.0 - sw / 2.0 - 0.5 && *x <= sw / 2.0 + 0.5,
                "edge exposed: {x}"
            );
        }
        // As the face moves right, the video moves left.
        assert!(p.keys.first().unwrap().1.0 > p.keys.last().unwrap().1.0);
        assert!(
            p.keys.len() >= 2 && p.keys.len() < samples.len(),
            "{}",
            p.keys.len()
        );
    }

    #[test]
    fn steady_subject_gives_a_single_static_position() {
        let samples: Vec<_> = (0..20)
            .map(|i| face(i as f64 * 0.25, 0.5 + 0.003 * (i % 3) as f64, 0.4))
            .collect();
        let p = camera_path(&samples, (1080.0, 1920.0), (1080.0, 1080.0), 0.0, 5.0);
        assert_eq!(p.keys.len(), 1);
        assert!(p.position_json().is_array());
    }
}
