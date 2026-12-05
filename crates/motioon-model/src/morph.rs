//! One shape becoming another: the move that makes a launch film feel like one continuous
//! take (a dot grows into a pill, the pill into a card, the card floods the frame). Written as
//! keyframes on the shape's own fields, so the person sees and changes them like any other.
//!
//! Between a rect and an ellipse the shape is a rect throughout, rounded to a circle or a pill
//! where the ellipse would be: a rounded rect and an ellipse of the same box look alike only
//! when the box is square, so a non-square ellipse becomes a pill (the shape motion designers
//! mean by "the dot stretches into a pill"). Paths morph point by point and need the same
//! number of points.

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::command::Command;
use crate::document::{LayerId, LayerKind, Project};
use crate::property::Property;
use crate::time::Time;
use crate::value::{Color, Vec2};

/// The `morph` operation.
#[derive(Clone, Debug, Deserialize)]
pub struct MorphRequest {
    pub layer: LayerId,
    /// The shape it becomes: `{"type": "rect", "size": [600, 600], "radius": 40}`; fields left
    /// out keep their values (a type left out is the shape's own).
    pub to: Value,
    /// When the morph starts, in composition time.
    pub at: Time,
    #[serde(default)]
    pub duration: Option<Time>,
    #[serde(default)]
    pub ease: Option<String>,
    /// The fill color it ends in.
    #[serde(default)]
    pub fill: Option<String>,
}

/// The default length of a morph: half a second.
pub fn default_duration() -> Time {
    Time::from_millis(500)
}
/// The default easing: a fast start and a soft landing, as a shape settling.
pub const DEFAULT_EASE: &str = "easeInOutCubic";

const KINDS: &str = "rect ↔ rect or ellipse (the ellipse as a rect rounded to a circle or pill), ellipse ↔ ellipse, polygon ↔ polygon, star ↔ star, path ↔ path of the same number of points";

/// The commands `morph` stands for: the layer's shape (and fill) keyed from what it is at
/// `at` to `to` over the duration.
pub fn commands(project: &Project, request: MorphRequest) -> Result<Vec<Command>, String> {
    let (comp, index) = project
        .find_layer(&request.layer)
        .ok_or_else(|| format!("layer not found: {}", request.layer))?;
    let layer = &comp.layers[index];
    let LayerKind::Shape(shape) = &layer.kind else {
        return Err(format!(
            "'{}' is not a shape layer; morph changes a shape ({KINDS})",
            layer.id
        ));
    };
    let duration = request.duration.unwrap_or_else(default_duration);
    if duration <= Time::ZERO {
        return Err("duration must be above 0".into());
    }
    let ease = request.ease.clone().unwrap_or_else(|| DEFAULT_EASE.into());
    ease.parse::<crate::Easing>().map_err(|e| e.to_string())?;
    let from = request.at - layer.start;
    let to_t = from + duration;
    if from < Time::ZERO {
        return Err(format!(
            "the morph starts at {} before the layer does ({})",
            request.at, layer.start
        ));
    }
    let target = request
        .to
        .as_object()
        .ok_or("`to` is a shape: {\"type\": \"rect\", \"size\": [600, 600], \"radius\": 40}")?;
    let mut current = serde_json::to_value(&shape.shape).map_err(|e| e.to_string())?;
    let here = current["type"].as_str().unwrap_or_default().to_string();
    let wanted = target
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or(&here)
        .to_string();
    let mut target = target.clone();
    target.remove("type");
    match (here.as_str(), wanted.as_str()) {
        (a, b) if a == b && a != "path" => {}
        ("rect", "ellipse") => {
            // The ellipse as a rect: its box, rounded to a circle or pill.
            let size = vec2_at(&target, "size", &current, from)?;
            target.insert("radius".into(), json!(size.x.min(size.y) / 2.0));
            target.remove("start");
            target.remove("end");
            target.remove("inner");
        }
        ("ellipse", "rect") => {
            // The ellipse becomes the rect it looks like first, then morphs.
            let size = vec2_at(&Map::new(), "size", &current, from)?;
            current = json!({"type": "rect", "size": current["size"].clone(),
                "radius": size.x.min(size.y) / 2.0});
            target.entry("radius").or_insert(json!(0.0));
        }
        ("path", "path") => return path_commands(layer, &current, &target, from, to_t, &ease),
        (a, b) => {
            return Err(format!(
                "a {a} cannot morph into a {b}. Morphs go {KINDS}; for other pairs, scale one shape out as the other springs in at the same spot"
            ));
        }
    }
    let shape_obj = current
        .as_object_mut()
        .ok_or("the shape could not be read")?;
    for (field, value) in &target {
        let Some(property) = shape_obj.get(field).cloned() else {
            // A field the shape has at its default (absent from the document) starts there.
            let start = default_of(field);
            shape_obj.insert(
                field.clone(),
                keyed(&start, from, to_t, value.clone(), &ease)?,
            );
            continue;
        };
        shape_obj.insert(
            field.clone(),
            keyed(&property, from, to_t, value.clone(), &ease)?,
        );
    }
    let mut out = vec![Command::SetLayerValue {
        layer: layer.id.clone(),
        path: "shape".into(),
        value: current,
    }];
    if let Some(fill) = &request.fill {
        fill.parse::<Color>()
            .map_err(|_| format!("fill '{fill}' is not a color (like \"#111111\")"))?;
        let Some(paint) = shape.fills.first() else {
            return Err(format!(
                "'{}' has no fill to change; give it one first",
                layer.id
            ));
        };
        let paint = serde_json::to_value(paint).map_err(|e| e.to_string())?;
        let color = paint
            .get("color")
            .cloned()
            .ok_or("the first fill is not a solid color, so it cannot morph to one")?;
        out.push(Command::SetLayerValue {
            layer: layer.id.clone(),
            path: "fills.0.color".into(),
            value: keyed(&color, from, to_t, json!(fill), &ease)?,
        });
    }
    Ok(out)
}

/// A field's value where the document leaves it out.
fn default_of(field: &str) -> Value {
    match field {
        "end" => json!(360.0),
        "sides" => json!(3.0),
        "points" => json!(5.0),
        "inner" => json!(0.0),
        _ => json!(0.0),
    }
}

/// `property` keyed from its value at `from` to `target` at `to`, its other keys kept.
fn keyed(
    property: &Value,
    from: Time,
    to: Time,
    target: Value,
    ease: &str,
) -> Result<Value, String> {
    let start = sample(property, from)?;
    if !same_shape(&start, &target) {
        return Err(format!("{target} is not the same kind of value as {start}"));
    }
    let tol = Time::from_millis(1);
    // Keys inside the morph would fight it: they go.
    let inside: Vec<Time> = crate::inspect::property_key_times(property)
        .into_iter()
        .filter(|t| *t > from && *t < to)
        .collect();
    let cleared = crate::inspect::remove_keyframes(property, &inside, tol);
    Ok(crate::inspect::put_keyframes(
        &cleared,
        &[
            json!({"t": from.to_string(), "v": start, "ease": ease}),
            json!({"t": to.to_string(), "v": target}),
        ],
        tol,
    ))
}

fn same_shape(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(_), Value::Number(_)) | (Value::String(_), Value::String(_)) => true,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len(),
        _ => false,
    }
}

/// A number, point or color property's value at `t`.
fn sample(property: &Value, t: Time) -> Result<Value, String> {
    if let Ok(p) = serde_json::from_value::<Property<f64>>(property.clone()) {
        return Ok(json!(crate::round_to(p.sample(t), 3)));
    }
    if let Ok(p) = serde_json::from_value::<Property<Vec2>>(property.clone()) {
        let v = p.sample(t);
        return Ok(json!([crate::round_to(v.x, 3), crate::round_to(v.y, 3)]));
    }
    if let Ok(p) = serde_json::from_value::<Property<Color>>(property.clone()) {
        return Ok(json!(p.sample(t).to_string()));
    }
    Err(format!(
        "{property} cannot be morphed (a number, [x, y] or a color can)"
    ))
}

/// A point field: the target's when it gives one, else the shape's at `t`.
fn vec2_at(
    target: &Map<String, Value>,
    field: &str,
    shape: &Value,
    t: Time,
) -> Result<Vec2, String> {
    let v = match target.get(field) {
        Some(v) => v.clone(),
        None => sample(
            shape
                .get(field)
                .ok_or(format!("the shape has no {field}"))?,
            t,
        )?,
    };
    let [x, y]: [f64; 2] =
        serde_json::from_value(v).map_err(|_| format!("{field} is [width, height]"))?;
    Ok(Vec2::new(x, y))
}

/// A path's points keyed one by one: position and handles.
fn path_commands(
    layer: &crate::Layer,
    current: &Value,
    target: &Map<String, Value>,
    from: Time,
    to: Time,
    ease: &str,
) -> Result<Vec<Command>, String> {
    let points = current["points"].as_array().cloned().unwrap_or_default();
    let wanted = target
        .get("points")
        .and_then(Value::as_array)
        .ok_or("a path morphs to `points`: [{\"position\": [x, y]}, …]")?;
    if wanted.len() != points.len() {
        return Err(format!(
            "the path has {} points and the target {}: a path morphs into one of the same number of points (add or remove points first)",
            points.len(),
            wanted.len()
        ));
    }
    let mut shape = current.clone();
    for (i, (point, goal)) in points.iter().zip(wanted).enumerate() {
        let mut point = point.clone();
        for field in ["position", "handle_in", "handle_out"] {
            let Some(value) = goal.get(field) else {
                continue;
            };
            let property = point.get(field).cloned().unwrap_or(json!([0.0, 0.0]));
            point[field] = keyed(&property, from, to, value.clone(), ease)?;
        }
        shape["points"][i] = point;
    }
    Ok(vec![Command::SetLayerValue {
        layer: layer.id.clone(),
        path: "shape".into(),
        value: shape,
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(shape: Value) -> Project {
        serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "duration": "4s", "layers": [
                {"id": "dot", "kind": "shape", "shape": shape,
                 "fills": [{"type": "solid", "color": "#000000"}]}
            ]}]
        }))
        .unwrap()
    }

    fn run(mut p: Project, request: Value) -> Result<Project, String> {
        for c in commands(&p, serde_json::from_value(request).unwrap())? {
            crate::command::apply(&mut p, c).map_err(|e| e.to_string())?;
        }
        Ok(p)
    }

    fn shape_of(p: &Project) -> crate::shapes::Shape {
        let layer = &p.main_composition().unwrap().layers[0];
        let LayerKind::Shape(s) = &layer.kind else {
            panic!()
        };
        s.shape.clone()
    }

    #[test]
    fn a_dot_stretches_into_a_pill_then_a_card() {
        let p = project(json!({"type": "ellipse", "size": [80, 80]}));
        let p = run(p, json!({"layer": "dot", "to": {"type": "rect", "size": [600, 160], "radius": 80}, "at": "1s"})).unwrap();
        let crate::shapes::Shape::Rect { size, radius, .. } = shape_of(&p) else {
            panic!("the ellipse became a rect")
        };
        let t = |s: f64| Time::from_secs_f64(s);
        assert_eq!(size.sample(t(0.5)), Vec2::new(80.0, 80.0));
        assert_eq!(radius.sample(t(0.5)), 40.0, "a circle until the morph");
        assert_eq!(size.sample(t(1.5)), Vec2::new(600.0, 160.0));
        assert_eq!(radius.sample(t(1.5)), 80.0);
        let p = run(p, json!({"layer": "dot", "to": {"size": [600, 800], "radius": 32}, "at": "2s", "duration": "0.4s", "fill": "#ffffff"})).unwrap();
        let crate::shapes::Shape::Rect { size, radius, .. } = shape_of(&p) else {
            panic!()
        };
        assert_eq!(
            size.sample(t(1.5)),
            Vec2::new(600.0, 160.0),
            "the first morph is kept"
        );
        assert_eq!(size.sample(t(2.4)), Vec2::new(600.0, 800.0));
        assert_eq!(radius.sample(t(2.4)), 32.0);
    }

    #[test]
    fn shapes_that_cannot_morph_say_which_can() {
        let p = project(json!({"type": "star", "size": [80, 80]}));
        let e = run(
            p,
            json!({"layer": "dot", "to": {"type": "rect"}, "at": "0s"}),
        )
        .unwrap_err();
        assert!(
            e.contains("cannot morph") && e.contains("path ↔ path"),
            "{e}"
        );
    }
}
