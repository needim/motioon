//! Playback speed of video and audio layers: how layer time (what the composition plays)
//! maps to source time (what the file holds). A static speed is a straight line (2 plays
//! twice as fast, 0.5 is slow motion, 0 holds the frame); an animated one is a speed ramp,
//! and the source time is the area under the speed curve.

use crate::property::Property;
use crate::time::Time;

/// A layer's speed: 0 holds the frame, 16 is the fastest it plays.
pub const SPEED: crate::Limits = crate::Limits::new(0.0, 16.0);

/// The first value of `speed` (its number, or a keyframe's) outside [`SPEED`].
pub fn out_of_range(speed: &Property<f64>) -> Option<f64> {
    let speeds: Vec<f64> = match speed {
        Property::Static(s) => vec![*s],
        Property::Animated { keyframes } => keyframes.iter().map(|k| k.v).collect(),
        Property::Bound { .. } => Vec::new(),
    };
    speeds.into_iter().find(|s| !SPEED.contains(*s))
}

/// Integration step of a ramp (seconds of layer time).
const STEP: f64 = 1.0 / 240.0;

/// Layer time → source time for one layer, ready to be asked many times (the mixer asks for
/// every sample).
#[derive(Clone, Debug)]
pub struct SpeedMap {
    /// A speed that does not change.
    constant: Option<f64>,
    /// For a ramp: source seconds at every `STEP` of layer time, from 0.
    cum: Vec<f64>,
    /// The speed after the last step (held beyond it).
    last: f64,
}

fn clamp(s: f64) -> f64 {
    if s.is_finite() { SPEED.clamp(s) } else { 1.0 }
}

impl SpeedMap {
    /// The map for `speed` over the first `length` seconds of the layer (later times go on at
    /// the speed it ends with).
    pub fn new(speed: &Property<f64>, length: f64) -> Self {
        match speed {
            Property::Animated { .. } => {
                let n = (length.max(0.0) / STEP).ceil() as usize + 1;
                let mut cum = Vec::with_capacity(n + 1);
                let mut at = 0.0;
                let mut prev = clamp(speed.sample(Time::ZERO));
                cum.push(0.0);
                for k in 1..=n {
                    let next = clamp(speed.sample(Time::from_secs_f64(k as f64 * STEP)));
                    at += (prev + next) / 2.0 * STEP;
                    cum.push(at);
                    prev = next;
                }
                Self {
                    constant: None,
                    cum,
                    last: prev,
                }
            }
            other => Self {
                constant: Some(clamp(other.sample(Time::ZERO))),
                cum: Vec::new(),
                last: 1.0,
            },
        }
    }

    /// Seconds of source played by `local` seconds of the layer.
    pub fn source(&self, local: f64) -> f64 {
        if let Some(s) = self.constant {
            return local * s;
        }
        if local <= 0.0 {
            return local * self.cum.get(1).map_or(1.0, |c| c / STEP);
        }
        let i = local / STEP;
        let k = i.floor() as usize;
        if k + 1 >= self.cum.len() {
            let end = (self.cum.len() - 1) as f64 * STEP;
            return self.cum[self.cum.len() - 1] + (local - end) * self.last;
        }
        let f = i - k as f64;
        self.cum[k] + (self.cum[k + 1] - self.cum[k]) * f
    }

    /// The first layer time at which `source` seconds of the source have played (`None` if
    /// they never are: the speed drops to 0 before).
    pub fn local(&self, source: f64) -> Option<f64> {
        if source <= 0.0 {
            return Some(0.0);
        }
        if let Some(s) = self.constant {
            return (s > 0.0).then(|| source / s);
        }
        let total = self.cum[self.cum.len() - 1];
        if source > total {
            let end = (self.cum.len() - 1) as f64 * STEP;
            return (self.last > 0.0).then(|| end + (source - total) / self.last);
        }
        let k = self.cum.partition_point(|&c| c < source).max(1);
        let (a, b) = (self.cum[k - 1], self.cum[k]);
        let f = if b > a { (source - a) / (b - a) } else { 0.0 };
        Some((k - 1) as f64 * STEP + f * STEP)
    }

    /// Whether it plays at 1× all along.
    pub fn is_normal(&self) -> bool {
        self.constant == Some(1.0)
    }
}

/// The source time played by `local` of a layer with this speed (from its in-point).
pub fn source_offset(speed: &Property<f64>, local: Time) -> Time {
    let secs = local.as_secs_f64();
    match speed {
        Property::Animated { .. } => Time::from_secs_f64(SpeedMap::new(speed, secs).source(secs)),
        other => Time::from_secs_f64(secs * clamp(other.sample(Time::ZERO))),
    }
}

/// Whether a speed is plain 1× (written out only when it is not).
pub fn is_normal_speed(speed: &Property<f64>) -> bool {
    matches!(speed, Property::Static(s) if *s == 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp() -> Property<f64> {
        // 1× for a second, then easing linearly to 3× at 2s.
        serde_json::from_value(serde_json::json!({"keyframes": [
            {"t": "1s", "v": 1.0}, {"t": "2s", "v": 3.0}
        ]}))
        .unwrap()
    }

    #[test]
    fn a_precomp_plays_its_composition_faster_and_loops_it() {
        let s = Time::from_secs_f64;
        let mut p = crate::PrecompLayer::of("inner".into());
        p.speed = 2.0;
        assert_eq!(p.inner_time(s(1.5), s(10.0)), s(3.0));
        p.looping = true;
        assert_eq!(p.inner_time(s(1.5), s(2.0)), s(1.0));
        p.in_point = s(0.5);
        assert_eq!(p.inner_time(s(1.5), s(2.0)), s(1.5));
    }

    #[test]
    fn a_steady_speed_scales_time_and_back() {
        let m = SpeedMap::new(&Property::Static(0.5), 10.0);
        assert_eq!(m.source(4.0), 2.0);
        assert_eq!(m.local(2.0), Some(4.0));
        let still = SpeedMap::new(&Property::Static(0.0), 10.0);
        assert_eq!((still.source(3.0), still.local(1.0)), (0.0, None));
    }

    #[test]
    fn a_ramp_plays_the_area_under_its_speed() {
        let m = SpeedMap::new(&ramp(), 3.0);
        // 1s at 1×, then a linear rise 1→3 (area 2), then 3× after.
        assert!((m.source(1.0) - 1.0).abs() < 1e-3);
        assert!((m.source(2.0) - 3.0).abs() < 1e-3);
        assert!((m.source(4.0) - 9.0).abs() < 1e-3, "{}", m.source(4.0));
        assert!((m.local(3.0).unwrap() - 2.0).abs() < 1e-3);
        assert!(
            (source_offset(&ramp(), Time::from_secs_f64(2.0)).as_secs_f64() - 3.0).abs() < 1e-3
        );
    }
}
