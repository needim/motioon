//! Pinning a layer to what moves in a video: the subject (a face, a person, else what stands
//! out) is found in frames of the video layer, and the other layer gets position keyframes
//! that follow it on screen, through the video layer's own transform.

use std::path::Path;

use anyhow::{Context, Result, bail};
use motioon_model::{Command, Composition, Format, LayerId, LayerKind, Project, Time};
use serde_json::{Value, json};

/// Which point of the subject's box the layer follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinPoint {
    Center,
    Top,
    Bottom,
}

impl PinPoint {
    pub fn from_name(name: &str) -> Result<Self, String> {
        match name {
            "center" => Ok(Self::Center),
            "top" => Ok(Self::Top),
            "bottom" => Ok(Self::Bottom),
            other => Err(format!(
                "unknown point '{other}'. Options: center, top, bottom"
            )),
        }
    }
}

/// How a layer follows: which point of the subject, `offset` in pixels added to it, and a
/// keyframe every `step` seconds.
#[derive(Clone, Copy, Debug)]
pub struct PinOptions {
    pub point: PinPoint,
    pub offset: (f64, f64),
    pub step: f64,
}

impl Default for PinOptions {
    fn default() -> Self {
        Self {
            point: PinPoint::Center,
            offset: (0.0, 0.0),
            step: 0.2,
        }
    }
}

/// A pin made: the commands (one undo step) and how many keyframes the layer got.
pub struct Pinned {
    pub commands: Vec<Command>,
    pub keys: usize,
    /// When the subject was found and when it was last seen (composition seconds).
    pub span: (f64, f64),
}

/// Follows the subject of `video` with `target`: position keyframes in composition
/// coordinates (smoothed). `target` must be a root layer; a layout it has is cleared, so its
/// position is where it is on screen.
pub fn pin_commands(
    project: &Project,
    bundle: &Path,
    comp: &Composition,
    format: &Format,
    video: &LayerId,
    target: &LayerId,
    options: PinOptions,
) -> Result<Pinned> {
    let PinOptions {
        point,
        offset,
        step,
    } = options;
    let v = comp
        .layer(video)
        .with_context(|| format!("no layer '{video}'"))?;
    let LayerKind::Video(vl) = &v.kind else {
        bail!("'{video}' is not a video layer");
    };
    let t = comp
        .layer(target)
        .with_context(|| format!("no layer '{target}'"))?;
    if t.parent.is_some() {
        bail!("'{target}' has a parent: pin a layer without one (or its parent)");
    }
    if target == video {
        bail!("a layer cannot follow itself");
    }
    let asset = project
        .asset(&vl.asset)
        .with_context(|| format!("no asset '{}'", vl.asset))?;
    let trim = vl.trim_in.as_secs_f64();
    let (start, end) = v.visible_span(comp.duration);
    let length = (end - start).as_secs_f64().max(0.0);
    let samples = crate::track_layer_subject(
        &bundle.join(&asset.path),
        trim,
        &vl.speed,
        length,
        step.clamp(0.05, 2.0),
    )?;
    if samples.is_empty() {
        bail!("no subject was found in '{video}'");
    }
    // Where the subject's point is in the video's frame (0..1), smoothed over neighbours so the
    // layer does not shake with the detection.
    let raw: Vec<(f64, f64, f64)> = samples
        .iter()
        .map(|s| {
            let (x, _) = s.focus();
            let y = match point {
                PinPoint::Center => s.y + s.h / 2.0,
                PinPoint::Top => s.y,
                PinPoint::Bottom => s.y + s.h,
            };
            (s.t, x, y)
        })
        .collect();
    let smooth: Vec<(f64, f64, f64)> = (0..raw.len())
        .map(|i| {
            let near = &raw[i.saturating_sub(1)..(i + 2).min(raw.len())];
            let n = near.len() as f64;
            (
                raw[i].0,
                near.iter().map(|p| p.1).sum::<f64>() / n,
                near.iter().map(|p| p.2).sum::<f64>() / n,
            )
        })
        .collect();

    let mut compositor = motioon_engine::Compositor::new();
    let mut keys = Vec::new();
    for (source_t, x, y) in smooth {
        let at = Time::from_secs_f64(v.start.as_secs_f64() + source_t - trim);
        let geometry = compositor.layer_geometry(project, comp, format, at)?;
        let Some(g) = geometry.iter().find(|g| &g.id == video) else {
            continue;
        };
        let [a, b, c, d, e, f] = g.world.as_coeffs();
        let (lx, ly) = (x * g.size.x, y * g.size.y);
        let (px, py) = (
            a * lx + c * ly + e + offset.0,
            b * lx + d * ly + f + offset.1,
        );
        let local = Time(at.0 - t.start.0).max(Time::ZERO);
        keys.push(json!({"t": local.to_string(), "v": [motioon_model::round_to(px, 1), motioon_model::round_to(py, 1)]}));
    }
    if keys.is_empty() {
        bail!("'{video}' is not on screen while its subject was found");
    }
    let span = (
        v.start.as_secs_f64() + raw[0].0 - trim,
        v.start.as_secs_f64() + raw[raw.len() - 1].0 - trim,
    );
    let mut commands = Vec::new();
    if t.layout.is_some() {
        commands.push(Command::SetLayerValue {
            layer: target.clone(),
            path: "layout".into(),
            value: Value::Null,
        });
    }
    let count = keys.len();
    commands.push(Command::SetLayerValue {
        layer: target.clone(),
        path: "transform.position".into(),
        value: json!({ "keyframes": keys }),
    });
    Ok(Pinned {
        commands,
        keys: count,
        span,
    })
}
