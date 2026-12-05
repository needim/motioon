//! A camera over a composition: a group (null) layer that every free layer hangs from, its
//! keyframes written so a chosen point or layer comes to the middle of the frame at a chosen
//! zoom. What screen-recording tools do with a zoom to the cursor, and what a launch film does
//! with a push into a detail, as ordinary layer edits: the person sees one "Camera" layer
//! with position, scale and rotation keys, and changes them like any other.
//!
//! The camera is a null, which has no box, so its position is where its children's origin
//! goes: a child drawn at `p` lands at `position + zoom · rotate(p)`. To put a focus `F` at the
//! frame's middle `C`, the camera sits at `C − zoom · rotate(F)`. Each format has its own
//! middle and its own layout, so the position is written for each (an override where it
//! differs from the main format's).
//!
//! Layers pinned to the safe area (`layout`) and captions are left out: they stay on the
//! screen as the camera moves, like a heads-up display.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::command::Command;
use crate::document::{Brand, CompId, Layer, LayerId, LayerKind, Project};
use crate::time::Time;
use crate::value::Vec2;

/// Where a camera key looks: a layer of the composition (its anchor point) or a point.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Focus {
    Layer(String),
    Point([f64; 2]),
}

/// One moment of the camera.
#[derive(Clone, Debug, Deserialize)]
pub struct CameraKey {
    /// Composition time.
    pub t: Time,
    /// What comes to the middle of the frame; absent: the frame's own middle (no move).
    #[serde(default)]
    pub focus: Option<Focus>,
    /// 1 is the frame as laid out; 2 is twice as close.
    #[serde(default = "one")]
    pub zoom: f64,
    /// A tilt in degrees (clockwise).
    #[serde(default)]
    pub rotation: Option<f64>,
    /// How the camera moves from this key to the next.
    #[serde(default)]
    pub ease: Option<String>,
}

fn one() -> f64 {
    1.0
}

/// The `camera` operation.
#[derive(Clone, Debug, Deserialize)]
pub struct CameraRequest {
    /// The composition (default: the main one).
    #[serde(default)]
    pub comp: Option<CompId>,
    /// The camera layer's id (default "camera"); made when it is not there.
    #[serde(default)]
    pub camera: Option<LayerId>,
    pub keys: Vec<CameraKey>,
}

/// The default easing of a camera move: a dolly that starts and lands softly.
pub const DEFAULT_EASE: &str = "easeInOutCubic";

/// The commands the `camera` operation stands for. `inherited` is the brand kit the project
/// is laid out with (each format's positions are read with it).
pub fn commands(
    project: &Project,
    inherited: &Brand,
    request: CameraRequest,
) -> Result<Vec<Command>, String> {
    let comp = match &request.comp {
        Some(id) => project
            .composition(id)
            .ok_or_else(|| format!("no composition '{id}'"))?,
        None => project
            .main_composition()
            .ok_or("the project has no main composition")?,
    };
    let camera_id = request.camera.clone().unwrap_or_else(|| "camera".into());
    if request.keys.is_empty() {
        return Err(
            "camera needs keys: [{\"t\": \"0s\"}, {\"t\": \"1.2s\", \"focus\": \"button\", \"zoom\": 2}]"
                .into(),
        );
    }
    let mut keys = request.keys.clone();
    keys.sort_by_key(|k| k.t);
    for k in &keys {
        if !(k.zoom.is_finite() && k.zoom > 0.0) {
            return Err(format!("zoom must be above 0, got {}", k.zoom));
        }
        if k.t < Time::ZERO || k.t > comp.duration {
            return Err(format!(
                "key at {} is outside the composition (0s–{})",
                k.t, comp.duration
            ));
        }
        if let Some(ease) = &k.ease {
            ease.parse::<crate::Easing>().map_err(|e| e.to_string())?;
        }
        if let Some(Focus::Layer(id)) = &k.focus {
            let layer = comp
                .layer(&id.as_str().into())
                .ok_or_else(|| format!("focus '{id}' is not a layer of '{}'", comp.id))?;
            if layer.layout.is_some() {
                return Err(format!(
                    "focus '{id}' is pinned to the safe area (layout), so the camera does not move it; give a point instead"
                ));
            }
            if layer.parent.as_ref().is_some_and(|p| p != &camera_id) {
                return Err(format!(
                    "focus '{id}' is a child of '{}'; focus on that layer or give a point",
                    layer
                        .parent
                        .as_ref()
                        .map(|p| p.0.as_str())
                        .unwrap_or_default()
                ));
            }
        }
    }

    let mut out = Vec::new();
    match comp.layer(&camera_id) {
        Some(existing) if !matches!(existing.kind, LayerKind::Null) => {
            return Err(format!(
                "'{camera_id}' is not a group (null) layer; name another camera with \"camera\""
            ));
        }
        Some(_) => {}
        None => {
            if project.find_layer(&camera_id).is_some() {
                return Err(format!(
                    "'{camera_id}' is a layer of another composition; name this camera with \"camera\""
                ));
            }
            let layer: Layer = serde_json::from_value(json!({
                "id": camera_id.0, "name": "Camera", "kind": "null"
            }))
            .map_err(|e| e.to_string())?;
            out.push(Command::AddLayer {
                comp: comp.id.clone(),
                index: Some(0),
                layer: Box::new(layer),
                overrides: Vec::new(),
            });
        }
    }
    // Every free layer hangs from the camera, but sound, captions and what is pinned to the
    // safe area.
    for layer in &comp.layers {
        let free = layer.parent.is_none()
            && layer.id != camera_id
            && layer.layout.is_none()
            && !matches!(layer.kind, LayerKind::Audio(_) | LayerKind::Captions(_));
        if free {
            out.push(Command::SetLayerValue {
                layer: layer.id.clone(),
                path: "parent".into(),
                value: json!(camera_id.0),
            });
        }
    }

    let ease = |k: &CameraKey| k.ease.clone().unwrap_or_else(|| DEFAULT_EASE.into());
    let track = |values: Vec<Value>| -> Value {
        if values.len() == 1 {
            return values[0].clone();
        }
        let keys: Vec<Value> = keys
            .iter()
            .zip(values)
            .map(|(k, v)| json!({"t": k.t.to_string(), "v": v, "ease": ease(k)}))
            .collect();
        json!({ "keyframes": keys })
    };
    let rotation_of = |k: &CameraKey| k.rotation.unwrap_or(0.0);
    let positions = |format: &crate::Format| -> Result<Value, String> {
        let (resolved, _) = project.for_format(&format.id, inherited);
        let comp = resolved
            .composition(&comp.id)
            .ok_or("the composition is missing in a format")?;
        let middle = Vec2::new(
            f64::from(format.width) / 2.0,
            f64::from(format.height) / 2.0,
        );
        let mut values = Vec::new();
        for k in &keys {
            let focus = match &k.focus {
                None => middle,
                Some(Focus::Point([x, y])) => Vec2::new(*x, *y),
                Some(Focus::Layer(id)) => {
                    let layer = comp
                        .layer(&id.as_str().into())
                        .ok_or_else(|| format!("focus '{id}' is missing in a format"))?;
                    let v = crate::inspect::sample_layer_property(
                        layer,
                        "transform.position",
                        k.t - layer.start,
                    )?;
                    let p: [f64; 2] = serde_json::from_value(v).map_err(|e| e.to_string())?;
                    Vec2::new(p[0], p[1])
                }
            };
            let (sin, cos) = rotation_of(k).to_radians().sin_cos();
            let turned = Vec2::new(focus.x * cos - focus.y * sin, focus.x * sin + focus.y * cos);
            values.push(json!([
                crate::round_to(middle.x - k.zoom * turned.x, 2),
                crate::round_to(middle.y - k.zoom * turned.y, 2)
            ]));
        }
        Ok(track(values))
    };

    let main = project.main_format().ok_or("the project has no format")?;
    let main_positions = positions(main)?;
    out.push(Command::SetLayerValue {
        layer: camera_id.clone(),
        path: "transform.position".into(),
        value: main_positions.clone(),
    });
    for format in project
        .formats
        .iter()
        .filter(|f| f.enabled && f.id != main.id)
    {
        let value = positions(format)?;
        if value != main_positions {
            out.push(Command::SetOverride {
                format: format.id.clone(),
                layer: camera_id.clone(),
                path: "transform.position".into(),
                value,
            });
        }
    }
    out.push(Command::SetLayerValue {
        layer: camera_id.clone(),
        path: "transform.scale".into(),
        value: track(keys.iter().map(|k| json!([k.zoom, k.zoom])).collect()),
    });
    if keys.iter().any(|k| k.rotation.is_some()) {
        out.push(Command::SetLayerValue {
            layer: camera_id.clone(),
            path: "transform.rotation".into(),
            value: track(keys.iter().map(|k| json!(rotation_of(k))).collect()),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(mut p: Project, commands: Vec<Command>) -> Project {
        for c in commands {
            crate::command::apply(&mut p, c).unwrap();
        }
        p
    }

    fn project() -> Project {
        serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920},
                        {"id": "16x9", "width": 1920, "height": 1080}],
            "compositions": [{"id": "main", "duration": "4s", "layers": [
                {"id": "bg", "kind": "shape", "shape": {"type": "rect", "size": [1080, 1920]},
                 "transform": {"position": [540, 960]}},
                {"id": "button", "kind": "shape", "shape": {"type": "rect", "size": [300, 120]},
                 "transform": {"position": [700, 1500]}},
                {"id": "badge", "kind": "null", "layout": {"h": "right", "v": "top"}}
            ]}]
        }))
        .unwrap()
    }

    fn request(v: Value) -> CameraRequest {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn a_push_to_a_layer_brings_it_to_the_middle_at_the_zoom() {
        let p = project();
        let commands = commands(
            &p,
            &Brand::default(),
            request(json!({"keys": [{"t": "0s"}, {"t": "1s", "focus": "button", "zoom": 2}]})),
        )
        .unwrap();
        let project = &run(p, commands);
        let main = project.main_composition().unwrap();
        assert_eq!(main.layers[0].id, "camera".into());
        assert_eq!(
            main.layer(&"button".into()).unwrap().parent,
            Some("camera".into())
        );
        assert_eq!(
            main.layer(&"badge".into()).unwrap().parent,
            None,
            "pinned layers stay put"
        );
        let camera = main.layer(&"camera".into()).unwrap();
        let at = |t: f64| camera.transform.position.sample(Time::from_secs_f64(t));
        // At rest the camera changes nothing; at 1 s the button (700, 1500) is at the middle.
        assert_eq!(at(0.0), Vec2::new(0.0, 0.0));
        assert_eq!(at(1.0), Vec2::new(540.0 - 1400.0, 960.0 - 3000.0));
        // The landscape format has its own middle.
        let wide = &project.formats[1];
        let (resolved, _) = project.for_format(&wide.id, &Brand::default());
        let camera = resolved
            .main_composition()
            .unwrap()
            .layer(&"camera".into())
            .unwrap();
        assert_eq!(
            camera.transform.position.sample(Time::from_secs_f64(1.0)),
            Vec2::new(960.0 - 1400.0, 540.0 - 3000.0)
        );
    }

    #[test]
    fn a_focus_pinned_to_the_safe_area_is_refused() {
        let e = commands(
            &project(),
            &Brand::default(),
            request(json!({"keys": [{"t": "1s", "focus": "badge", "zoom": 2}]})),
        )
        .unwrap_err();
        assert!(e.contains("pinned"), "{e}");
    }
}
