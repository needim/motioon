//! Animatable properties and keyframes.
//!
//! JSON format:
//! - Static: `1.0`, `[540, 960]`, `"#ff00aa"`
//! - Animated: `{"keyframes": [{"t": "0s", "v": 0, "ease": "easeOutCubic"}, {"t": "1s", "v": 1}]}`
//!
//! Keyframe times are relative to the layer's start.

use serde::{Deserialize, Serialize};

use crate::easing::Easing;
use crate::time::Time;
use crate::value::Animatable;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Property<T> {
    Animated {
        keyframes: Vec<Keyframe<T>>,
    },
    /// Bound to a variable or brand color: `{"var": "price"}`, `{"var": "brand.primary"}`.
    /// Resolved to a static value by `Project::for_format` before rendering.
    Bound {
        var: String,
    },
    Static(T),
}

/// Deriving `untagged` swallows error messages ("did not match any variant").
/// Instead we tell the formats apart ourselves and pass on the real error.
impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for Property<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let value = serde_json::Value::deserialize(d)?;
        if let serde_json::Value::Object(map) = &value
            && map.len() == 1
            && let Some(serde_json::Value::String(var)) = map.get("var")
        {
            return Ok(Property::Bound { var: var.clone() });
        }
        if let serde_json::Value::Object(map) = &value
            && map.contains_key("keyframes")
        {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Animated<T> {
                keyframes: Vec<Keyframe<T>>,
            }
            let a: Animated<T> = serde_json::from_value(value)
                .map_err(|e| D::Error::custom(format!("animated property: {e}")))?;
            return Ok(Property::Animated {
                keyframes: a.keyframes,
            });
        }
        serde_json::from_value(value)
            .map(Property::Static)
            .map_err(D::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe<T> {
    /// Read as "time" too, and the value as "value", the easing as "easing": the words agents
    /// reach for. Always written "t", "v", "ease".
    #[serde(alias = "time")]
    pub t: Time,
    #[serde(alias = "value")]
    pub v: T,
    /// Easing of the transition from this keyframe to the next one.
    #[serde(default, skip_serializing_if = "is_linear", alias = "easing")]
    pub ease: Easing,
}

fn is_linear(e: &Easing) -> bool {
    *e == Easing::Linear
}

impl<T> From<T> for Property<T> {
    fn from(v: T) -> Self {
        Property::Static(v)
    }
}

impl<T: Animatable> Property<T> {
    /// Value at layer-local time `t`.
    pub fn sample(&self, t: Time) -> T {
        match self {
            Property::Static(v) => v.clone(),
            Property::Animated { keyframes } => sample_keyframes(keyframes, t),
            Property::Bound { .. } => T::default(),
        }
    }

    pub fn is_animated(&self) -> bool {
        matches!(self, Property::Animated { .. })
    }

    /// Sorts keyframes by time (keyframes at the same time keep their order).
    pub fn normalize(&mut self) {
        if let Property::Animated { keyframes } = self {
            keyframes.sort_by_key(|k| k.t);
        }
    }
}

fn sample_keyframes<T: Animatable>(keys: &[Keyframe<T>], t: Time) -> T {
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
        panic!("an animated property must have at least one keyframe (validate catches this)");
    };
    if t <= first.t {
        return first.v.clone();
    }
    if t >= last.t {
        return last.v.clone();
    }
    // First keyframe after t; forms a segment with the one before it.
    let i = keys.partition_point(|k| k.t <= t);
    let (a, b) = (&keys[i - 1], &keys[i]);
    let span = (b.t - a.t).0;
    if span == 0 {
        return b.v.clone();
    }
    let u = (t - a.t).0 as f64 / span as f64;
    a.v.lerp(&b.v, a.ease.apply(u))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Vec2;

    fn secs(s: f64) -> Time {
        Time::from_secs_f64(s)
    }

    #[test]
    fn a_property_is_a_bare_value_or_keyframes_eased_between() {
        let p: Property<f64> = serde_json::from_str("0.5").unwrap();
        assert_eq!(p, Property::Static(0.5));

        let p: Property<Vec2> = serde_json::from_str(
            r#"{"keyframes":[{"t":"0s","v":[0,0],"ease":"easeOutCubic"},{"t":"1s","v":[100,50]}]}"#,
        )
        .unwrap();
        assert!(p.is_animated());
        assert_eq!(p.sample(secs(-1.0)), Vec2::new(0.0, 0.0));
        assert_eq!(p.sample(secs(2.0)), Vec2::new(100.0, 50.0));
        let mid = p.sample(secs(0.5));
        assert!(
            mid.x > 50.0,
            "easeOut should be ahead of linear at the midpoint: {mid:?}"
        );

        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Property<Vec2>>(&json).unwrap(), p);
    }

    #[test]
    fn a_hold_keyframe_keeps_its_value_until_the_next_one() {
        let p = Property::Animated {
            keyframes: vec![
                Keyframe {
                    t: secs(0.0),
                    v: 0.0,
                    ease: Easing::Linear,
                },
                Keyframe {
                    t: secs(1.0),
                    v: 10.0,
                    ease: Easing::Hold,
                },
                Keyframe {
                    t: secs(2.0),
                    v: 20.0,
                    ease: Easing::Linear,
                },
            ],
        };
        assert!((p.sample(secs(0.25)) - 2.5).abs() < 1e-9);
        assert_eq!(p.sample(secs(1.0)), 10.0);
        assert_eq!(p.sample(secs(1.9)), 10.0);
        assert_eq!(p.sample(secs(2.0)), 20.0);
    }
}

#[cfg(test)]
mod keyframe_word_tests {
    use super::*;

    #[test]
    fn a_keyframe_written_with_time_value_and_easing_reads_and_saves_as_t_v_and_ease() {
        let p: Property<f64> = serde_json::from_value(serde_json::json!({"keyframes": [
            {"time": "0s", "value": 0.0, "easing": "easeOutCubic"},
            {"t": "1s", "v": 1.0}
        ]}))
        .unwrap();
        let saved = serde_json::to_value(&p).unwrap();
        assert_eq!(saved["keyframes"][0]["t"], "0s");
        assert_eq!(saved["keyframes"][0]["v"], 0.0);
        assert!(saved["keyframes"][0].get("ease").is_some());
        assert!(saved["keyframes"][0].get("value").is_none());
    }
}
