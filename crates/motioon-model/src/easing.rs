//! Easing functions.
//!
//! Written in JSON as readable text:
//! `"linear"`, `"hold"`, `"easeOutCubic"`, `"cubicBezier(0.4, 0, 0.2, 1)"`, `"spring(1, 180, 14)"`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Easing {
    #[default]
    Linear,
    /// The value stays constant until the next keyframe.
    Hold,
    CubicBezier([f64; 4]),
    /// Physical spring. Fitted to the segment duration (see [`spring_progress`]).
    Spring {
        mass: f64,
        stiffness: f64,
        damping: f64,
    },
    Preset(EasingPreset),
}

/// Named preset easings (CSS / easings.net cubic bezier equivalents).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EasingPreset(u8);

const PRESETS: &[(&str, [f64; 4])] = &[
    ("ease", [0.25, 0.1, 0.25, 1.0]),
    ("easeIn", [0.42, 0.0, 1.0, 1.0]),
    ("easeOut", [0.0, 0.0, 0.58, 1.0]),
    ("easeInOut", [0.42, 0.0, 0.58, 1.0]),
    ("easeInSine", [0.12, 0.0, 0.39, 0.0]),
    ("easeOutSine", [0.61, 1.0, 0.88, 1.0]),
    ("easeInOutSine", [0.37, 0.0, 0.63, 1.0]),
    ("easeInQuad", [0.11, 0.0, 0.5, 0.0]),
    ("easeOutQuad", [0.5, 1.0, 0.89, 1.0]),
    ("easeInOutQuad", [0.45, 0.0, 0.55, 1.0]),
    ("easeInCubic", [0.32, 0.0, 0.67, 0.0]),
    ("easeOutCubic", [0.33, 1.0, 0.68, 1.0]),
    ("easeInOutCubic", [0.65, 0.0, 0.35, 1.0]),
    ("easeInQuart", [0.5, 0.0, 0.75, 0.0]),
    ("easeOutQuart", [0.25, 1.0, 0.5, 1.0]),
    ("easeInOutQuart", [0.76, 0.0, 0.24, 1.0]),
    ("easeInQuint", [0.64, 0.0, 0.78, 0.0]),
    ("easeOutQuint", [0.22, 1.0, 0.36, 1.0]),
    ("easeInOutQuint", [0.83, 0.0, 0.17, 1.0]),
    ("easeInExpo", [0.7, 0.0, 0.84, 0.0]),
    ("easeOutExpo", [0.16, 1.0, 0.3, 1.0]),
    ("easeInOutExpo", [0.87, 0.0, 0.13, 1.0]),
    ("easeInCirc", [0.55, 0.0, 1.0, 0.45]),
    ("easeOutCirc", [0.0, 0.55, 0.45, 1.0]),
    ("easeInOutCirc", [0.85, 0.0, 0.15, 1.0]),
    ("easeInBack", [0.36, 0.0, 0.66, -0.56]),
    ("easeOutBack", [0.34, 1.56, 0.64, 1.0]),
    ("easeInOutBack", [0.68, -0.6, 0.32, 1.6]),
];

impl EasingPreset {
    pub fn by_name(name: &str) -> Option<Self> {
        PRESETS
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|i| EasingPreset(i as u8))
    }

    pub fn name(self) -> &'static str {
        PRESETS[self.0 as usize].0
    }

    pub fn bezier(self) -> [f64; 4] {
        PRESETS[self.0 as usize].1
    }

    pub fn all() -> impl Iterator<Item = EasingPreset> {
        (0..PRESETS.len()).map(|i| EasingPreset(i as u8))
    }
}

impl Easing {
    /// Maps segment progress `u` ∈ [0, 1] to eased progress.
    /// The result may overshoot [0, 1] (back, spring).
    pub fn apply(&self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        match *self {
            Easing::Linear => u,
            Easing::Hold => {
                if u >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Easing::CubicBezier(p) => cubic_bezier(p, u),
            Easing::Preset(preset) => cubic_bezier(preset.bezier(), u),
            Easing::Spring {
                mass,
                stiffness,
                damping,
            } => spring_progress(mass, stiffness, damping, u),
        }
    }
}

/// CSS `cubic-bezier(x1, y1, x2, y2)`: Newton + bisection for x, then y.
fn cubic_bezier([x1, y1, x2, y2]: [f64; 4], x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let (cx, bx) = (3.0 * x1, 3.0 * (x2 - x1) - 3.0 * x1);
    let ax = 1.0 - cx - bx;
    let (cy, by) = (3.0 * y1, 3.0 * (y2 - y1) - 3.0 * y1);
    let ay = 1.0 - cy - by;
    let sample_x = |t: f64| ((ax * t + bx) * t + cx) * t;
    let sample_dx = |t: f64| (3.0 * ax * t + 2.0 * bx) * t + cx;
    let sample_y = |t: f64| ((ay * t + by) * t + cy) * t;

    let mut t = x;
    for _ in 0..8 {
        let err = sample_x(t) - x;
        if err.abs() < 1e-7 {
            return sample_y(t);
        }
        let d = sample_dx(t);
        if d.abs() < 1e-6 {
            break;
        }
        t -= err / d;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    t = x;
    for _ in 0..60 {
        let v = sample_x(t);
        if (v - x).abs() < 1e-7 {
            break;
        }
        if v < x {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) / 2.0;
    }
    sample_y(t)
}

/// Damped spring from 0 to 1 with zero initial velocity; position as a function of time.
fn spring_position(mass: f64, stiffness: f64, damping: f64, t: f64) -> f64 {
    let w0 = (stiffness / mass).sqrt();
    let zeta = damping / (2.0 * (stiffness * mass).sqrt());
    if zeta < 1.0 {
        let wd = w0 * (1.0 - zeta * zeta).sqrt();
        1.0 - (-zeta * w0 * t).exp() * ((wd * t).cos() + (zeta * w0 / wd) * (wd * t).sin())
    } else if (zeta - 1.0).abs() < 1e-9 {
        1.0 - (-w0 * t).exp() * (1.0 + w0 * t)
    } else {
        let s = (zeta * zeta - 1.0).sqrt();
        let (r1, r2) = (-w0 * (zeta - s), -w0 * (zeta + s));
        1.0 - (r2 * (r1 * t).exp() - r1 * (r2 * t).exp()) / (r2 - r1)
    }
}

/// Time (seconds) for the spring to settle within ±0.001 of 1.
fn spring_settle_time(mass: f64, stiffness: f64, damping: f64) -> f64 {
    const EPS: f64 = 1e-3;
    let w0 = (stiffness / mass).sqrt();
    let zeta = damping / (2.0 * (stiffness * mass).sqrt());
    if zeta < 1.0 {
        // Envelope: A·e^(-ζω0·t), A = sqrt(1 + (ζω0/ωd)²)
        let wd = w0 * (1.0 - zeta * zeta).sqrt();
        let a = (1.0 + (zeta * w0 / wd).powi(2)).sqrt();
        ((a / EPS).ln() / (zeta * w0)).max(1e-3)
    } else {
        // With over/critical damping the error decreases monotonically: bisection.
        let (mut lo, mut hi) = (0.0, 600.0);
        for _ in 0..60 {
            let mid = (lo + hi) / 2.0;
            if 1.0 - spring_position(mass, stiffness, damping, mid) > EPS {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi.max(1e-3)
    }
}

/// Whether a spring of these parameters plays as one: finite, with mass, stiffness and
/// damping above 0. Any other runs its segment linearly: an undamped spring never settles.
/// A document may still hold one (the parser reads damping 0, and older documents have it),
/// but an edit that adds one is refused ([`Easing::plays_linear`]).
pub fn spring_plays(mass: f64, stiffness: f64, damping: f64) -> bool {
    [mass, stiffness, damping]
        .iter()
        .all(|v| v.is_finite() && *v > 0.0)
}

impl Easing {
    /// A spring that does not play as one ([`spring_plays`]) and runs linearly instead.
    pub fn plays_linear(&self) -> bool {
        matches!(
            *self,
            Easing::Spring { mass, stiffness, damping } if !spring_plays(mass, stiffness, damping)
        )
    }
}

/// Fits the spring curve into the [0, 1] segment: u=0 → 0, u=1 → exactly 1,
/// with the oscillation and overshoot in between preserved.
pub fn spring_progress(mass: f64, stiffness: f64, damping: f64, u: f64) -> f64 {
    if !spring_plays(mass, stiffness, damping) {
        return u;
    }
    let settle = spring_settle_time(mass, stiffness, damping);
    let end = spring_position(mass, stiffness, damping, settle);
    spring_position(mass, stiffness, damping, u * settle) + (1.0 - end) * u
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "invalid easing '{0}'. Examples: \"linear\", \"hold\", \"easeOutCubic\", \"cubicBezier(0.4, 0, 0.2, 1)\", \"spring(1, 180, 14)\""
)]
pub struct ParseEasingError(pub String);

fn parse_args(s: &str, name: &str) -> Option<Vec<f64>> {
    let rest = s.strip_prefix(name)?.trim();
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
    inner
        .split(',')
        .map(|p| p.trim().parse::<f64>().ok())
        .collect()
}

impl FromStr for Easing {
    type Err = ParseEasingError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim();
        let err = || ParseEasingError(s.to_string());
        match t {
            "linear" => return Ok(Easing::Linear),
            "hold" => return Ok(Easing::Hold),
            _ => {}
        }
        if t.starts_with("cubicBezier") {
            let a = parse_args(t, "cubicBezier").ok_or_else(err)?;
            let [x1, y1, x2, y2] = a[..] else {
                return Err(err());
            };
            if !(0.0..=1.0).contains(&x1) || !(0.0..=1.0).contains(&x2) {
                return Err(err());
            }
            return Ok(Easing::CubicBezier([x1, y1, x2, y2]));
        }
        if t.starts_with("spring") {
            let a = parse_args(t, "spring").ok_or_else(err)?;
            let [mass, stiffness, damping] = a[..] else {
                return Err(err());
            };
            // What a saved document may hold: wider than what plays (see `spring_plays`).
            if mass <= 0.0 || stiffness <= 0.0 || damping < 0.0 {
                return Err(err());
            }
            return Ok(Easing::Spring {
                mass,
                stiffness,
                damping,
            });
        }
        EasingPreset::by_name(t).map(Easing::Preset).ok_or_else(err)
    }
}

impl fmt::Display for Easing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Easing::Linear => f.write_str("linear"),
            Easing::Hold => f.write_str("hold"),
            Easing::CubicBezier([a, b, c, d]) => write!(f, "cubicBezier({a}, {b}, {c}, {d})"),
            Easing::Spring {
                mass,
                stiffness,
                damping,
            } => write!(f, "spring({mass}, {stiffness}, {damping})"),
            Easing::Preset(p) => f.write_str(p.name()),
        }
    }
}

impl Serialize for Easing {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Easing {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn every_easing_starts_at_0_and_ends_at_1() {
        let all: Vec<Easing> = [
            "linear",
            "easeOutCubic",
            "easeInOutBack",
            "cubicBezier(0.4, 0, 0.2, 1)",
            "spring(1, 180, 14)",
            "spring(1, 100, 40)",
        ]
        .iter()
        .map(|s| s.parse().unwrap())
        .chain(EasingPreset::all().map(Easing::Preset))
        .collect();
        for e in all {
            assert!(close(e.apply(0.0), 0.0), "{e} u=0");
            assert!(close(e.apply(1.0), 1.0), "{e} u=1");
        }
    }

    #[test]
    fn a_cubic_bezier_eases_as_css_does() {
        // CSS "ease" is approximately 0.8024 at u=0.5.
        let ease: Easing = "ease".parse().unwrap();
        assert!((ease.apply(0.5) - 0.8024).abs() < 1e-3);
        let lin: Easing = "cubicBezier(0.25, 0.25, 0.75, 0.75)".parse().unwrap();
        assert!(close(lin.apply(0.3), 0.3));
    }

    #[test]
    fn a_lightly_damped_spring_overshoots() {
        let e: Easing = "spring(1, 180, 8)".parse().unwrap();
        let peak = (1..100)
            .map(|i| e.apply(i as f64 / 100.0))
            .fold(0.0, f64::max);
        assert!(peak > 1.05, "peak={peak}");
    }

    #[test]
    fn hold_keeps_the_start_value_until_the_end() {
        assert_eq!(Easing::Hold.apply(0.99), 0.0);
        assert_eq!(Easing::Hold.apply(1.0), 1.0);
    }

    #[test]
    fn an_easing_is_written_as_it_was_read_and_an_unknown_one_is_refused() {
        for s in [
            "linear",
            "hold",
            "easeOutBack",
            "cubicBezier(0.4, 0, 0.2, 1)",
            "spring(1, 180, 14)",
        ] {
            let e: Easing = s.parse().unwrap();
            assert_eq!(e.to_string(), s);
        }
        assert!("bounceOut".parse::<Easing>().is_err());
        assert!("cubicBezier(2, 0, 0.2, 1)".parse::<Easing>().is_err());
    }
}
