//! Helpers for reading the document (for the AI tools and the UI).

use serde_json::Value;

use crate::document::Layer;
use crate::path::{LayerTree, key_time, properties};
use crate::property::Property;
use crate::time::Time;
use crate::value::{Color, Vec2};

/// Samples the layer's property at `path` (e.g. `"transform.position"`, `"opacity"`, `"size"`)
/// at layer-local time `local`.
/// Returns a number, `[x, y]`, or `"#rrggbb"`.
pub fn sample_layer_property(layer: &Layer, path: &str, local: Time) -> Result<Value, String> {
    let raw = layer_value(layer, path)
        .ok_or_else(|| format!("layer '{}' has no path '{path}'", layer.id))?;

    if let Ok(p) = serde_json::from_value::<Property<f64>>(raw.clone()) {
        return Ok(crate::round_to(p.sample(local), 3).into());
    }
    if let Ok(p) = serde_json::from_value::<Property<Vec2>>(raw.clone()) {
        let v = p.sample(local);
        return Ok(Value::from(vec![
            crate::round_to(v.x, 3),
            crate::round_to(v.y, 3),
        ]));
    }
    if let Ok(p) = serde_json::from_value::<Property<Color>>(raw) {
        return Ok(p.sample(local).to_string().into());
    }
    Err(format!(
        "'{path}' is not an animatable property (expected a number, [x, y] or a color)"
    ))
}

/// Writes `new` into a property's JSON representation at layer-local time `local`.
/// - Static property: the value changes directly.
/// - Animated property: the keyframe at that moment is updated; if there is none, a new
///   keyframe is added (taking its easing from the previous keyframe, so the curve keeps its character).
pub fn with_value_at(property: &Value, local: Time, new: Value) -> Value {
    let Some(keys) = property.get("keyframes").and_then(Value::as_array) else {
        return new;
    };
    const TOLERANCE_MS: i64 = 1;
    let mut keys = keys.clone();
    let tol = Time::from_millis(TOLERANCE_MS).0;
    if let Some(k) = keys
        .iter_mut()
        .find(|k| key_time(k).is_some_and(|t| (t.0 - local.0).abs() <= tol))
    {
        k["v"] = new;
    } else {
        let index = keys
            .iter()
            .position(|k| key_time(k).is_some_and(|t| t > local))
            .unwrap_or(keys.len());
        let mut key = serde_json::json!({ "t": local.to_string(), "v": new });
        if let Some(ease) = index.checked_sub(1).and_then(|i| keys[i].get("ease")) {
            key["ease"] = ease.clone();
        }
        keys.insert(index, key);
    }
    serde_json::json!({ "keyframes": keys })
}

/// Layer-local times of all keyframes in the layer (sorted, deduplicated).
pub fn keyframe_times(layer: &Layer) -> Vec<Time> {
    let tree = LayerTree::of(layer);
    let mut out: Vec<Time> = properties(tree.json())
        .into_iter()
        .flat_map(|(_, p)| property_key_times(p))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Keyframe times of a property JSON (empty if not animated).
pub fn property_key_times(property: &Value) -> Vec<Time> {
    property
        .get("keyframes")
        .and_then(Value::as_array)
        .map(|keys| keys.iter().filter_map(key_time).collect())
        .unwrap_or_default()
}

/// Index of the keyframe within `tolerance` of time `local`.
pub fn keyframe_at(property: &Value, local: Time, tolerance: Time) -> Option<usize> {
    property_key_times(property)
        .iter()
        .position(|t| (t.0 - local.0).abs() <= tolerance.0)
}

/// Adds a keyframe at the playhead, or removes the one there (the ◇ button in Figma).
/// - Static property: becomes an animation with a single keyframe holding `current`.
/// - If there is a keyframe at that moment it is deleted; if none remain, it becomes static with `current`.
/// - Otherwise one is added with `current` (taking its easing from the previous keyframe).
pub fn toggle_keyframe(property: &Value, local: Time, current: Value, tolerance: Time) -> Value {
    let Some(keys) = property.get("keyframes").and_then(Value::as_array) else {
        return serde_json::json!({ "keyframes": [{ "t": local.to_string(), "v": current }] });
    };
    match keyframe_at(property, local, tolerance) {
        Some(i) => {
            let mut keys = keys.clone();
            keys.remove(i);
            if keys.is_empty() {
                current
            } else {
                serde_json::json!({ "keyframes": keys })
            }
        }
        None => with_value_at(property, local, current),
    }
}

fn near(a: Time, b: Time, tol: Time) -> bool {
    (a.0 - b.0).abs() <= tol.0
}

fn keys_of(property: &Value) -> Vec<Value> {
    property
        .get("keyframes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Sorts keyframes by time; among those at the same moment, the earlier (priority) one is kept.
fn sorted_keys(mut keys: Vec<(bool, Value)>, tol: Time) -> Value {
    keys.sort_by_key(|(prio, k)| (key_time(k).unwrap_or(Time::ZERO), !*prio));
    let mut out: Vec<Value> = Vec::new();
    let mut last: Option<Time> = None;
    for (_, k) in keys {
        let t = key_time(&k).unwrap_or(Time::ZERO);
        if last.is_some_and(|l| near(l, t, tol)) {
            continue;
        }
        last = Some(t);
        out.push(k);
    }
    serde_json::json!({ "keyframes": out })
}

/// Shifts the keyframes at `times` by `dt` (never below 0).
/// If a shifted keyframe lands on another one, the shifted keyframe wins.
pub fn move_keyframes(property: &Value, times: &[Time], dt: Time, tol: Time) -> Value {
    let keys = keys_of(property)
        .into_iter()
        .map(|mut k| {
            let Some(t) = key_time(&k) else {
                return (false, k);
            };
            if times.iter().any(|s| near(*s, t, tol)) {
                k["t"] = Value::from(Time((t.0 + dt.0).max(0)).to_string());
                (true, k)
            } else {
                (false, k)
            }
        })
        .collect();
    sorted_keys(keys, tol)
}

/// Deletes the keyframes at `times`. If no keyframes remain, the property becomes static with
/// the value of the first deleted keyframe.
pub fn remove_keyframes(property: &Value, times: &[Time], tol: Time) -> Value {
    let all = keys_of(property);
    let (removed, kept): (Vec<Value>, Vec<Value>) = all
        .into_iter()
        .partition(|k| key_time(k).is_some_and(|t| times.iter().any(|s| near(*s, t, tol))));
    if kept.is_empty() {
        return removed
            .first()
            .and_then(|k| k.get("v").cloned())
            .unwrap_or_else(|| property.clone());
    }
    serde_json::json!({ "keyframes": kept })
}

/// Adds keyframes; replaces any keyframe at the same moment. A static property becomes animated.
pub fn put_keyframes(property: &Value, keys: &[Value], tol: Time) -> Value {
    let mut all: Vec<(bool, Value)> = keys_of(property).into_iter().map(|k| (false, k)).collect();
    all.extend(keys.iter().cloned().map(|k| (true, k)));
    sorted_keys(all, tol)
}

/// The layer's animated properties: (`set_layer_value` path, keyframe times).
/// Order: transform, opacity, other fields, effects.
pub fn animated_properties(layer: &Layer) -> Vec<(String, Vec<Time>)> {
    let tree = LayerTree::of(layer);
    let mut out: Vec<(String, Vec<Time>)> = properties(tree.json())
        .into_iter()
        .map(|(path, p)| (path, property_key_times(p)))
        .collect();
    let rank = |p: &str| -> (u8, String) {
        let r = match p {
            "transform.position" => 0,
            "transform.anchor" => 1,
            "transform.scale" => 2,
            "transform.rotation" => 3,
            "opacity" => 4,
            _ if p.starts_with("effects.") => 6,
            _ => 5,
        };
        (r, p.to_string())
    };
    out.sort_by_key(|(p, _)| rank(p));
    out
}

/// The value at `path` in the layer's JSON representation (`None` if absent): legacy paths
/// redirected, and a value the document leaves out at its default read as that default (see
/// [`crate::path::LayerTree`]).
pub fn layer_value(layer: &Layer, path: &str) -> Option<Value> {
    LayerTree::of(layer).get(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn setting_a_static_value_replaces_it() {
        assert_eq!(
            with_value_at(&json!([1, 2]), Time::ZERO, json!([3, 4])),
            json!([3, 4])
        );
    }

    #[test]
    fn a_value_set_on_a_keyframe_updates_it_and_between_keyframes_adds_one() {
        let p = json!({"keyframes": [
            {"t": "0s", "v": 0, "ease": "easeOutCubic"},
            {"t": "1s", "v": 10}
        ]});
        let updated = with_value_at(&p, Time::from_millis(1000), json!(20));
        assert_eq!(updated["keyframes"][1]["v"], json!(20));
        assert_eq!(updated["keyframes"].as_array().unwrap().len(), 2);

        let inserted = with_value_at(&p, Time::from_millis(500), json!(7));
        let keys = inserted["keyframes"].as_array().unwrap();
        assert_eq!(keys.len(), 3);
        assert_eq!(
            keys[1],
            json!({"t": "0.5s", "v": 7, "ease": "easeOutCubic"})
        );
        // The result must parse as a valid property.
        let prop: crate::Property<f64> = serde_json::from_value(inserted).unwrap();
        assert_eq!(prop.sample(Time::from_millis(500)), 7.0);

        let after = with_value_at(&p, Time::from_millis(2000), json!(3));
        assert_eq!(after["keyframes"][2]["t"], json!("2s"));
    }

    #[test]
    fn keyframes_move_in_order_without_going_below_zero_and_are_removed_or_put_by_time() {
        let tol = Time::from_millis(16);
        let p = json!({"keyframes": [
            {"t": "0s", "v": 0, "ease": "easeOut"},
            {"t": "1s", "v": 10},
            {"t": "2s", "v": 20}
        ]});
        // Keyframe at 1 s +0.5 s: order is preserved.
        let m = move_keyframes(&p, &[Time::from_millis(1000)], Time::from_millis(500), tol);
        assert_eq!(m["keyframes"][1], json!({"t": "1.5s", "v": 10}));
        // The one at 0 s moved 2 s forward: replaces the one at 2 s and goes last.
        let m = move_keyframes(&p, &[Time::ZERO], Time::from_millis(2000), tol);
        let keys = m["keyframes"].as_array().unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[1], json!({"t": "2s", "v": 0, "ease": "easeOut"}));
        // Does not go below 0 when moving backwards.
        let m = move_keyframes(
            &p,
            &[Time::from_millis(1000)],
            Time::from_millis(-5000),
            tol,
        );
        assert_eq!(
            property_key_times(&m),
            vec![Time::ZERO, Time::from_millis(2000)]
        );

        let r = remove_keyframes(&p, &[Time::from_millis(1000)], tol);
        assert_eq!(property_key_times(&r).len(), 2);
        let all: Vec<Time> = property_key_times(&p);
        assert_eq!(remove_keyframes(&p, &all, tol), json!(0));

        let put = put_keyframes(&json!(5), &[json!({"t": "0.5s", "v": 7})], tol);
        assert_eq!(put, json!({"keyframes": [{"t": "0.5s", "v": 7}]}));
        let put = put_keyframes(&p, &[json!({"t": "1s", "v": 99})], tol);
        assert_eq!(put["keyframes"][1]["v"], json!(99));
        assert_eq!(property_key_times(&put).len(), 3);
    }

    #[test]
    fn toggling_a_keyframe_adds_one_with_the_previous_ease_or_removes_the_one_nearby() {
        let tol = Time::from_millis(16);
        // Static → single keyframe.
        let a = toggle_keyframe(&json!(1.0), Time::from_millis(500), json!(1.0), tol);
        assert_eq!(a, json!({"keyframes": [{"t": "0.5s", "v": 1.0}]}));
        // Adds if absent (with the previous easing), removes if present.
        let p = json!({"keyframes": [
            {"t": "0s", "v": 0, "ease": "easeOut"},
            {"t": "1s", "v": 10}
        ]});
        let b = toggle_keyframe(&p, Time::from_millis(500), json!(5), tol);
        assert_eq!(property_key_times(&b).len(), 3);
        assert_eq!(b["keyframes"][1]["ease"], json!("easeOut"));
        let c = toggle_keyframe(&b, Time::from_millis(510), json!(5), tol);
        assert_eq!(c, p, "the nearby keyframe should be deleted");
        // Deleting the last keyframe reverts to a static value.
        let d = toggle_keyframe(&a, Time::from_millis(500), json!(1.0), tol);
        assert_eq!(d, json!(1.0));
    }

    #[test]
    fn a_path_points_unwritten_handle_reads_as_lying_on_the_point() {
        let layer: Layer = serde_json::from_value(json!({
            "id": "wave", "kind": "shape",
            "shape": {"type": "path", "points": [{"position": [0, 0]}, {"position": [100, 0]}]}
        }))
        .unwrap();
        assert_eq!(
            sample_layer_property(&layer, "shape.points.0.handle_in", Time::ZERO),
            Ok(json!([0.0, 0.0]))
        );
        assert_eq!(
            layer_value(&layer, "shape.points.1.handle_out"),
            Some(json!([0.0, 0.0]))
        );
        // Not for a point that is not there.
        assert_eq!(layer_value(&layer, "shape.points.5.handle_out"), None);
    }
}
