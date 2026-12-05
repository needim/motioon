//! Layer timing edits: trimming the start (split and "trim left" are built on top of
//! this).
//!
//! Layers have no separate in-point; content runs on layer-local time counted from the
//! layer's start. So trimming `d` off the start means moving the start `d` later and shifting
//! everything layer-local (keyframes, effect ranges, media in-point, caption words) `d`
//! earlier: the remaining part looks the same on screen at the same moments.
//!
//! Limitations: a precomp's inner time, the particle simulation, and expressions using `time`
//! count again from the new start.

use serde_json::Value;

use crate::document::{Layer, LayerKind};
use crate::path::{for_each_property_mut, key_time};
use crate::property::Property;
use crate::time::Time;
use crate::value::{Color, Vec2};

/// No new key is added if there is a key this close to the keyframe.
const TOLERANCE: Time = Time(705_600); // 1 ms

/// Value (JSON) of an animated property at time `d`. For unknown types, the value of the last
/// key before `d`.
fn sample_at(raw: &Value, d: Time) -> Option<Value> {
    if let Ok(p) = serde_json::from_value::<Property<f64>>(raw.clone()) {
        return serde_json::to_value(p.sample(d)).ok();
    }
    if let Ok(p) = serde_json::from_value::<Property<Vec2>>(raw.clone()) {
        return serde_json::to_value(p.sample(d)).ok();
    }
    if let Ok(p) = serde_json::from_value::<Property<Color>>(raw.clone()) {
        return serde_json::to_value(p.sample(d)).ok();
    }
    raw.get("keyframes")?
        .as_array()?
        .iter()
        .rfind(|k| key_time(k).is_some_and(|t| t <= d))
        .and_then(|k| k.get("v").cloned())
}

/// A property (JSON) with `d` trimmed off its start. Static values stay as they are. For an
/// animated property, keys before `d` are dropped; if there is no key at `d`, the value at that
/// moment is added as a key at the new start (0) (with the easing of the previous key).
/// If no keys remain, the property becomes static at that value.
pub fn trim_property_start(raw: &Value, d: Time) -> Value {
    let Some(keys) = raw.get("keyframes").and_then(Value::as_array) else {
        return raw.clone();
    };
    if d <= Time::ZERO {
        return raw.clone();
    }
    let has_key_at_cut = keys
        .iter()
        .any(|k| key_time(k).is_some_and(|t| (t.0 - d.0).abs() <= TOLERANCE.0));
    let before: Vec<&Value> = keys
        .iter()
        .filter(|k| key_time(k).is_some_and(|t| t.0 < d.0 - TOLERANCE.0))
        .collect();
    let remaining = keys
        .iter()
        .filter(|k| key_time(k).is_some_and(|t| t.0 >= d.0 - TOLERANCE.0))
        .count();
    if remaining == 0 {
        return sample_at(raw, d).unwrap_or_else(|| raw.clone());
    }
    let mut out: Vec<Value> = Vec::new();
    if !has_key_at_cut
        && let Some(prev) = before.last()
        && let Some(v) = sample_at(raw, d)
    {
        let mut key = serde_json::json!({ "t": Time::ZERO.to_string(), "v": v });
        if let Some(ease) = prev.get("ease") {
            key["ease"] = ease.clone();
        }
        out.push(key);
    }
    for k in keys {
        let Some(t) = key_time(k) else { continue };
        if t.0 < d.0 - TOLERANCE.0 {
            continue;
        }
        let mut k = k.clone();
        k["t"] = Value::from(Time((t.0 - d.0).max(0)).to_string());
        out.push(k);
    }
    serde_json::json!({ "keyframes": out })
}

/// A copy of the layer with `d` trimmed off its start (the remaining part looks the same on
/// screen at the same moments). `d` must be shorter than the layer's duration.
pub fn trim_layer_start(layer: &Layer, d: Time) -> Layer {
    if d <= Time::ZERO {
        return layer.clone();
    }
    // Keyframes are trimmed on the JSON, regardless of type.
    let mut json = serde_json::to_value(layer).expect("layer is always serializable");
    for_each_property_mut(&mut json, &mut |p| *p = trim_property_start(p, d));
    let mut out: Layer = serde_json::from_value(json).unwrap_or_else(|_| layer.clone());

    out.start = layer.start + d;
    out.duration = layer.duration.map(|dur| Time((dur.0 - d.0).max(0)));
    // The source moves on by what `d` of the layer played (at its speed, before the cut).
    let played = layer
        .clip()
        .map_or(d, |c| crate::speed::source_offset(c.speed, d));
    let shift = |t: Time| Time(t.0 - d.0);
    for e in &mut out.effects {
        let start = e.start.map(shift);
        let end = e.end.map(shift);
        e.start = start.filter(|s| s.0 > 0);
        // An effect lying entirely in the cut part never becomes active.
        e.end = end.map(|x| Time(x.0.max(0)));
    }
    match &mut out.kind {
        LayerKind::Video(v) => v.trim_in = v.trim_in + played,
        LayerKind::Audio(a) => a.trim_in = a.trim_in + played,
        LayerKind::Captions(c) => {
            c.words.retain(|w| w.t.0 + w.d.0 > d.0);
            for w in &mut c.words {
                let t = shift(w.t);
                if t.0 < 0 {
                    // A word cut in half is shown at the new start for its remaining duration.
                    w.d = Time(w.d.0 + t.0);
                    w.t = Time::ZERO;
                } else {
                    w.t = t;
                }
            }
            // Cues the same way: a line cut in half stays for the rest of its time.
            c.cues.retain(|q| q.t.0 + q.d.0 > d.0);
            for q in &mut c.cues {
                let t = shift(q.t);
                if t.0 < 0 {
                    q.d = Time(q.d.0 + t.0);
                    q.t = Time::ZERO;
                } else {
                    q.t = t;
                }
            }
        }
        _ => {}
    }
    out
}

/// Shifts a property's (JSON) keyframes `d` later (when extending the start).
pub fn shift_property(raw: &Value, d: Time) -> Value {
    let Some(keys) = raw.get("keyframes").and_then(Value::as_array) else {
        return raw.clone();
    };
    let keys: Vec<Value> = keys
        .iter()
        .map(|k| {
            let mut k = k.clone();
            if let Some(t) = key_time(&k) {
                k["t"] = Value::from(Time(t.0 + d.0).to_string());
            }
            k
        })
        .collect();
    serde_json::json!({ "keyframes": keys })
}

/// Extends the layer's start `d` earlier (the inverse of trimming the start): the start is `d`
/// earlier, everything layer-local is shifted `d` later; for video and audio the source in-point
/// decreases by `d` (the previously cut part comes back). The caller ensures `d ≤ trim_in` for
/// media. In the new part, properties hold the first keyframe's value.
pub fn extend_layer_start(layer: &Layer, d: Time) -> Layer {
    if d <= Time::ZERO {
        return layer.clone();
    }
    let mut json = serde_json::to_value(layer).expect("layer is always serializable");
    for_each_property_mut(&mut json, &mut |p| *p = shift_property(p, d));
    let mut out: Layer = serde_json::from_value(json).unwrap_or_else(|_| layer.clone());
    out.start = Time((layer.start.0 - d.0).max(0));
    out.duration = layer.duration.map(|dur| dur + d);
    // The part brought back plays at the speed the layer starts with.
    let back = |speed: &crate::Property<f64>| {
        Time::from_secs_f64(d.as_secs_f64() * crate::SPEED.clamp(speed.sample(Time::ZERO)))
    };
    for e in &mut out.effects {
        // An effect without a start began at the layer's start: not in the new part.
        e.start = Some(e.start.unwrap_or(Time::ZERO) + d);
        e.end = e.end.map(|x| x + d);
    }
    match &mut out.kind {
        LayerKind::Video(v) => v.trim_in = Time((v.trim_in.0 - back(&v.speed).0).max(0)),
        LayerKind::Audio(a) => a.trim_in = Time((a.trim_in.0 - back(&a.speed).0).max(0)),
        LayerKind::Captions(c) => {
            for w in &mut c.words {
                w.t = w.t + d;
            }
            for q in &mut c.cues {
                q.t = q.t + d;
            }
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn secs(s: f64) -> Time {
        Time::from_secs_f64(s)
    }

    #[test]
    fn trimming_the_start_keeps_the_value_at_the_cut_as_the_first_keyframe() {
        let p = json!({ "keyframes": [
            { "t": "0s", "v": 0.0 },
            { "t": "2s", "v": 100.0 },
            { "t": "3s", "v": 50.0 }
        ]});
        let out = trim_property_start(&p, secs(1.0));
        let keys = out["keyframes"].as_array().unwrap();
        assert_eq!(keys.len(), 3);
        assert_eq!(key_time(&keys[0]), Some(Time::ZERO));
        assert_eq!(keys[0]["v"], json!(50.0));
        assert_eq!(key_time(&keys[1]), Some(secs(1.0)));
        assert_eq!(key_time(&keys[2]), Some(secs(2.0)));
    }

    #[test]
    fn trimming_at_a_keyframe_keeps_it_and_leaves_a_static_value_alone() {
        let p = json!({ "keyframes": [
            { "t": "0s", "v": [0.0, 0.0] },
            { "t": "1s", "v": [10.0, 20.0] }
        ]});
        let out = trim_property_start(&p, secs(1.0));
        let keys = out["keyframes"].as_array().unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(key_time(&keys[0]), Some(Time::ZERO));
        assert_eq!(trim_property_start(&json!(5.0), secs(1.0)), json!(5.0));
    }

    #[test]
    fn extending_the_start_keeps_the_look_and_leaves_effects_out_of_the_new_part() {
        let mut layer: Layer = serde_json::from_value(json!({
            "id": "v", "kind": "video", "asset": "clip", "trim_in": "1.5s",
            "start": "2s", "duration": "3s",
            "opacity": { "keyframes": [ { "t": "0s", "v": 0.0 }, { "t": "1s", "v": 1.0 } ] },
            "effects": [ { "type": "blur", "radius": 4.0 } ]
        }))
        .unwrap();
        layer.normalize();
        let out = extend_layer_start(&layer, secs(1.0));
        assert_eq!(out.start, secs(1.0));
        assert_eq!(out.duration, Some(secs(4.0)));
        let LayerKind::Video(v) = &out.kind else {
            panic!()
        };
        assert_eq!(v.trim_in, secs(0.5));
        // The look at the old start time is the same; the effect is not in the new part.
        assert_eq!(out.opacity.sample(secs(1.0)), 0.0);
        assert_eq!(out.opacity.sample(secs(2.0)), 1.0);
        assert_eq!(out.effects[0].start, Some(secs(1.0)));
    }

    #[test]
    fn trimming_past_every_keyframe_leaves_the_last_value() {
        let p = json!({ "keyframes": [
            { "t": "0s", "v": 0.0 },
            { "t": "1s", "v": 10.0 }
        ]});
        assert_eq!(trim_property_start(&p, secs(2.0)), json!(10.0));
    }

    #[test]
    fn trimming_a_layers_start_moves_its_media_effects_and_keyframes_with_the_cut() {
        let mut layer: Layer = serde_json::from_value(json!({
            "id": "v",
            "kind": "video",
            "asset": "clip",
            "trim_in": "0.5s",
            "start": "1s",
            "duration": "4s",
            "opacity": { "keyframes": [ { "t": "0s", "v": 0.0 }, { "t": "2s", "v": 1.0 } ] },
            "effects": [ { "type": "blur", "radius": 4.0, "start": "0.5s", "end": "3s" } ]
        }))
        .unwrap();
        layer.normalize();
        let out = trim_layer_start(&layer, secs(1.0));
        assert_eq!(out.start, secs(2.0));
        assert_eq!(out.duration, Some(secs(3.0)));
        let LayerKind::Video(v) = &out.kind else {
            panic!("expected a video")
        };
        assert_eq!(v.trim_in, secs(1.5));
        assert_eq!(out.effects[0].start, None);
        assert_eq!(out.effects[0].end, Some(secs(2.0)));
        // The opacity at the cut (0.5) is preserved at the new start.
        assert_eq!(out.opacity.sample(Time::ZERO), 0.5);
        assert_eq!(out.opacity.sample(secs(1.0)), 1.0);
    }
}
