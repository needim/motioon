//! Particle layer: a deterministic, stateless emitter.
//!
//! Each particle's birth time and random properties are derived from `(seed, index)`; its
//! state at any moment is computed in closed form (no previous frames needed). This way the
//! timeline can jump to any moment and export matches the preview exactly.

use serde::{Deserialize, Serialize};

use crate::value::{Color, Vec2};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticleShape {
    #[default]
    Circle,
    Square,
    /// Thin rectangle whose width changes as it rotates (like paper).
    Confetti,
    Star,
    /// Line stretched along the velocity direction (spark).
    Streak,
    /// Hollow ring (bubble).
    Ring,
}

crate::names::named!(all ParticleShape {
    Circle => "circle", "Circle", "";
    Square => "square", "Square", "";
    Confetti => "confetti", "Confetti", "a thin rectangle that changes width as it turns, like paper";
    Star => "star", "Star", "";
    Streak => "streak", "Streak", "a line stretched along the movement (a spark)";
    Ring => "ring", "Ring", "a hollow ring (a bubble)";
});

/// Region where particles are born (the layer's position is the center).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EmitterShape {
    #[default]
    Point,
    /// Horizontal line (`width` pixels).
    Line {
        width: f64,
    },
    Rect {
        size: Vec2,
    },
    Circle {
        radius: f64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ParticleLayer {
    /// Informational: which preset it was generated from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    pub emitter: EmitterShape,
    /// Particles born per second.
    pub rate: f64,
    /// Particles born all at once at the start (t = 0).
    pub burst: u32,
    /// No new particles are born after this time (seconds; if absent, for the whole layer).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emit_for: Option<f64>,
    /// Lifetime (seconds) and randomness ratio (0..1).
    pub lifetime: f64,
    pub lifetime_var: f64,
    /// Initial speed (px/s) and randomness ratio.
    pub speed: f64,
    pub speed_var: f64,
    /// Direction (degrees): 0 = up, 90 = right (clockwise).
    pub direction: f64,
    /// Spread of the direction to both sides (degrees, total angle).
    pub spread: f64,
    /// Gravity (px/s²): positive y is down.
    pub gravity: Vec2,
    /// Air drag (1/s): velocity decreases by `e^(-drag·t)`.
    pub drag: f64,
    /// Size (px), randomness ratio, and multiplier at end of life.
    pub size: f64,
    pub size_var: f64,
    pub size_end: f64,
    /// Randomly chosen colors.
    pub colors: Vec<Color>,
    /// Fade-in at the start and fade-out at the end of life (fraction of lifetime, 0..0.5).
    pub fade: f64,
    /// Rotation speed (degrees/s, ± random).
    pub spin: f64,
    /// Sideways sway amplitude (px) and frequency (Hz): snow, bubbles.
    pub wobble: f64,
    pub wobble_freq: f64,
    /// Twinkle (0..1): opacity flickers quickly.
    pub twinkle: f64,
    pub shape: ParticleShape,
    pub seed: u32,
    /// At most this many particles are drawn at once.
    pub max: u32,
}

impl Default for ParticleLayer {
    fn default() -> Self {
        Self {
            preset: None,
            emitter: EmitterShape::Point,
            rate: 40.0,
            burst: 0,
            emit_for: None,
            lifetime: 2.0,
            lifetime_var: 0.3,
            speed: 300.0,
            speed_var: 0.4,
            direction: 0.0,
            spread: 60.0,
            gravity: Vec2::new(0.0, 0.0),
            drag: 0.0,
            size: 12.0,
            size_var: 0.4,
            size_end: 1.0,
            colors: vec![Color::WHITE],
            fade: 0.2,
            spin: 0.0,
            wobble: 0.0,
            wobble_freq: 1.0,
            twinkle: 0.0,
            shape: ParticleShape::Circle,
            seed: 1,
            max: 2000,
        }
    }
}

/// A particle's current state (in layer coordinates, emitter center at the origin).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    pub pos: Vec2,
    /// Velocity direction (radians; for the streak shape).
    pub heading: f64,
    pub size: f64,
    pub rotation: f64,
    /// Width multiplier produced by rotation, for confetti (-1..1).
    pub flip: f64,
    pub color: Color,
    pub opacity: f64,
}

/// Number in [0, 1) from `(seed, i, k)` (PCG-like hash).
fn rand(seed: u32, i: u64, k: u32) -> f64 {
    let mut x = (seed as u64)
        ^ i.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ ((k as u64) << 32).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 11) as f64 / (1u64 << 53) as f64
}

/// Random value in `[-1, 1]`.
fn signed(seed: u32, i: u64, k: u32) -> f64 {
    rand(seed, i, k) * 2.0 - 1.0
}

/// The shortest a particle lives (seconds), however short the lifetime asked for.
const MIN_LIFE: f64 = 0.05;

impl ParticleLayer {
    fn birth(&self, i: u64) -> f64 {
        if i < self.burst as u64 {
            0.0
        } else if self.rate > 0.0 {
            (i - self.burst as u64) as f64 / self.rate
        } else {
            f64::INFINITY
        }
    }

    /// How long particle `i` lives (seconds): the lifetime varied by up to `lifetime_var`,
    /// at least [`MIN_LIFE`].
    fn life(&self, i: u64) -> f64 {
        (self.lifetime * (1.0 + self.lifetime_var() * signed(self.seed, i, 1))).max(MIN_LIFE)
    }

    /// The longest any particle lives ([`ParticleLayer::life`] at its most).
    fn max_life(&self) -> f64 {
        (self.lifetime * (1.0 + self.lifetime_var())).max(MIN_LIFE)
    }

    fn lifetime_var(&self) -> f64 {
        self.lifetime_var.clamp(0.0, 1.0)
    }

    /// Particles alive at layer-local second `t` (oldest to youngest).
    pub fn particles_at(&self, t: f64) -> Vec<Particle> {
        if t < 0.0 {
            return Vec::new();
        }
        let max_life = self.max_life();
        let emit_end = self.emit_for.unwrap_or(f64::INFINITY);
        let continuous = if self.rate > 0.0 {
            ((t.min(emit_end) * self.rate).floor() as u64) + 1
        } else {
            0
        };
        let born = self.burst as u64 + continuous;
        // First continuous particle that may still be alive.
        let first_cont = if self.rate > 0.0 {
            (((t - max_life).max(0.0) * self.rate).floor() as u64).saturating_sub(1)
        } else {
            0
        };
        let candidates = (0..self.burst as u64).chain(self.burst as u64 + first_cont..born);
        let mut out = Vec::new();
        for i in candidates {
            let b = self.birth(i);
            if b > emit_end && i >= self.burst as u64 {
                break;
            }
            let age = t - b;
            let life = self.life(i);
            if age < 0.0 || age >= life {
                continue;
            }
            out.push(self.particle(i, age, life));
            if out.len() >= self.max as usize {
                break;
            }
        }
        out
    }

    fn particle(&self, i: u64, age: f64, life: f64) -> Particle {
        let s = self.seed;
        let origin = match self.emitter {
            EmitterShape::Point => Vec2::new(0.0, 0.0),
            EmitterShape::Line { width } => Vec2::new(signed(s, i, 2) * width / 2.0, 0.0),
            EmitterShape::Rect { size } => Vec2::new(
                signed(s, i, 2) * size.x / 2.0,
                signed(s, i, 3) * size.y / 2.0,
            ),
            EmitterShape::Circle { radius } => {
                let a = rand(s, i, 2) * std::f64::consts::TAU;
                let r = radius * rand(s, i, 3).sqrt();
                Vec2::new(a.cos() * r, a.sin() * r)
            }
        };
        // Initial velocity: 0° up, clockwise.
        let dir = (self.direction + signed(s, i, 4) * self.spread / 2.0).to_radians();
        let speed = self.speed * (1.0 + self.speed_var.clamp(0.0, 1.0) * signed(s, i, 5));
        let v = Vec2::new(dir.sin() * speed, -dir.cos() * speed);
        let g = self.gravity;
        // Closed form with linear drag: p = o + (v - g/k)(1 - e^{-kt})/k + (g/k)t
        let (pos, vel) = if self.drag > 1e-6 {
            let k = self.drag;
            let e = (-k * age).exp();
            let f = (1.0 - e) / k;
            (
                Vec2::new(
                    origin.x + (v.x - g.x / k) * f + g.x / k * age,
                    origin.y + (v.y - g.y / k) * f + g.y / k * age,
                ),
                Vec2::new((v.x - g.x / k) * e + g.x / k, (v.y - g.y / k) * e + g.y / k),
            )
        } else {
            (
                Vec2::new(
                    origin.x + v.x * age + 0.5 * g.x * age * age,
                    origin.y + v.y * age + 0.5 * g.y * age * age,
                ),
                Vec2::new(v.x + g.x * age, v.y + g.y * age),
            )
        };
        let wobble = if self.wobble != 0.0 {
            let phase = rand(s, i, 6) * std::f64::consts::TAU;
            self.wobble * (std::f64::consts::TAU * self.wobble_freq * age + phase).sin()
        } else {
            0.0
        };
        let k = (age / life).clamp(0.0, 1.0);
        let size0 = self.size * (1.0 + self.size_var.clamp(0.0, 1.0) * signed(s, i, 7));
        let size = size0 * (1.0 + (self.size_end - 1.0) * k);
        let spin = self.spin * signed(s, i, 8);
        let rotation = rand(s, i, 9) * 360.0 + spin * age;
        let flip =
            ((rand(s, i, 10) * 4.0 + 2.0) * age + rand(s, i, 11) * std::f64::consts::TAU).cos();
        let color = if self.colors.is_empty() {
            Color::WHITE
        } else {
            self.colors[(rand(s, i, 12) * self.colors.len() as f64) as usize % self.colors.len()]
        };
        let fade = self.fade.clamp(0.0, 0.5);
        let mut opacity = if fade > 0.0 {
            (k / fade).min((1.0 - k) / fade).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if self.twinkle > 0.0 {
            let f = 6.0 + rand(s, i, 13) * 8.0;
            let tw = 0.5 + 0.5 * (f * age + rand(s, i, 14) * std::f64::consts::TAU).sin();
            opacity *= 1.0 - self.twinkle.clamp(0.0, 1.0) * tw;
        }
        Particle {
            pos: Vec2::new(pos.x + wobble, pos.y),
            heading: vel.y.atan2(vel.x),
            size: size.max(0.0),
            rotation,
            flip,
            color,
            opacity,
        }
    }
}

/// Preset particle settings.
pub struct ParticlePreset {
    pub name: &'static str,
    pub description: &'static str,
    build: fn() -> ParticleLayer,
}

impl ParticlePreset {
    pub fn layer(&self) -> ParticleLayer {
        let mut l = (self.build)();
        l.preset = Some(self.name.into());
        l
    }
}

fn hex(s: &str) -> Color {
    s.parse().unwrap_or(Color::WHITE)
}

pub const PARTICLE_PRESETS: &[ParticlePreset] = &[
    ParticlePreset {
        name: "confetti",
        description: "colorful paper cannon: bursts upward from the emitter, then flutters down (place near the bottom center)",
        build: || ParticleLayer {
            emitter: EmitterShape::Line { width: 200.0 },
            rate: 0.0,
            burst: 180,
            lifetime: 3.5,
            lifetime_var: 0.3,
            speed: 2400.0,
            speed_var: 0.45,
            direction: 0.0,
            spread: 60.0,
            gravity: Vec2::new(0.0, 700.0),
            drag: 1.4,
            size: 22.0,
            size_var: 0.4,
            size_end: 1.0,
            colors: [
                "#f43f5e", "#f59e0b", "#22c55e", "#3b82f6", "#a855f7", "#fde047",
            ]
            .map(hex)
            .to_vec(),
            fade: 0.1,
            spin: 540.0,
            wobble: 30.0,
            wobble_freq: 1.2,
            shape: ParticleShape::Confetti,
            seed: 7,
            ..Default::default()
        },
    },
    ParticlePreset {
        name: "sparkle",
        description: "twinkling stars around an area (set emitter size to the object)",
        build: || ParticleLayer {
            emitter: EmitterShape::Rect {
                size: Vec2::new(600.0, 300.0),
            },
            rate: 18.0,
            lifetime: 1.2,
            lifetime_var: 0.4,
            speed: 20.0,
            spread: 360.0,
            size: 26.0,
            size_var: 0.5,
            size_end: 0.2,
            colors: ["#ffffff", "#fde68a", "#fef3c7"].map(hex).to_vec(),
            fade: 0.4,
            spin: 90.0,
            twinkle: 0.6,
            shape: ParticleShape::Star,
            seed: 3,
            ..Default::default()
        },
    },
    ParticlePreset {
        name: "snow",
        description: "gently falling snow (place above the top edge, emitter as wide as the canvas)",
        build: || ParticleLayer {
            emitter: EmitterShape::Line { width: 1300.0 },
            rate: 45.0,
            lifetime: 9.0,
            lifetime_var: 0.2,
            speed: 140.0,
            speed_var: 0.4,
            direction: 180.0,
            spread: 10.0,
            size: 9.0,
            size_var: 0.6,
            colors: vec![Color::WHITE],
            fade: 0.05,
            wobble: 40.0,
            wobble_freq: 0.4,
            shape: ParticleShape::Circle,
            seed: 11,
            ..Default::default()
        },
    },
    ParticlePreset {
        name: "sparks",
        description: "fast hot sparks shooting up and falling (fireworks, impacts)",
        build: || ParticleLayer {
            emitter: EmitterShape::Point,
            rate: 60.0,
            burst: 40,
            lifetime: 1.1,
            lifetime_var: 0.4,
            speed: 900.0,
            speed_var: 0.5,
            direction: 0.0,
            spread: 120.0,
            gravity: Vec2::new(0.0, 1400.0),
            drag: 1.2,
            size: 5.0,
            size_var: 0.4,
            size_end: 0.3,
            colors: ["#fff7ed", "#fdba74", "#fb923c", "#f97316"]
                .map(hex)
                .to_vec(),
            fade: 0.15,
            shape: ParticleShape::Streak,
            seed: 5,
            ..Default::default()
        },
    },
    ParticlePreset {
        name: "dust",
        description: "slow floating specks of light over the whole frame (ambient)",
        build: || ParticleLayer {
            emitter: EmitterShape::Rect {
                size: Vec2::new(1200.0, 2000.0),
            },
            rate: 25.0,
            burst: 60,
            lifetime: 6.0,
            lifetime_var: 0.4,
            speed: 25.0,
            speed_var: 0.6,
            spread: 360.0,
            size: 6.0,
            size_var: 0.7,
            colors: ["#ffffff", "#fef3c7"].map(hex).to_vec(),
            fade: 0.35,
            wobble: 15.0,
            wobble_freq: 0.3,
            twinkle: 0.3,
            shape: ParticleShape::Circle,
            seed: 13,
            max: 400,
            ..Default::default()
        },
    },
    ParticlePreset {
        name: "bubbles",
        description: "bubbles rising from the bottom (place below the bottom edge)",
        build: || ParticleLayer {
            emitter: EmitterShape::Line { width: 1100.0 },
            rate: 10.0,
            lifetime: 6.0,
            lifetime_var: 0.3,
            speed: 260.0,
            speed_var: 0.4,
            direction: 0.0,
            spread: 8.0,
            size: 34.0,
            size_var: 0.6,
            colors: ["#e0f2fe", "#bae6fd"].map(hex).to_vec(),
            fade: 0.1,
            wobble: 30.0,
            wobble_freq: 0.7,
            shape: ParticleShape::Ring,
            seed: 17,
            ..Default::default()
        },
    },
];

pub fn particle_preset(name: &str) -> Option<&'static ParticlePreset> {
    PARTICLE_PRESETS.iter().find(|p| p.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particles_are_the_same_every_time_fall_and_die_with_their_lifetime() {
        let l = particle_preset("confetti").unwrap().layer();
        let a = l.particles_at(1.0);
        let b = l.particles_at(1.0);
        assert_eq!(a, b);
        assert_eq!(a.len(), 180, "all confetti from the burst is alive at 1 s");
        assert!(
            l.particles_at(10.0).is_empty(),
            "all particles die when their lifetime ends"
        );
        // Gravity: it should move down over time.
        let y = |t: f64| l.particles_at(t).iter().map(|p| p.pos.y).sum::<f64>() / 180.0;
        assert!(y(2.5) > y(0.5));
    }

    #[test]
    fn a_steady_rate_keeps_a_lifetime_of_particles_alive_until_emit_for_ends() {
        let mut l = ParticleLayer {
            rate: 10.0,
            lifetime: 1.0,
            lifetime_var: 0.0,
            ..Default::default()
        };
        // At second 5, the ~10 particles born in the last 1 s are alive.
        let n = l.particles_at(5.0).len();
        assert!((9..=11).contains(&n), "{n}");
        l.emit_for = Some(2.0);
        assert!(l.particles_at(5.0).is_empty());
        assert!(!l.particles_at(2.5).is_empty());
    }

    #[test]
    fn a_lifetime_under_the_shortest_life_still_shows_every_living_particle() {
        let l = ParticleLayer {
            rate: 1000.0,
            lifetime: 0.01,
            lifetime_var: 0.0,
            max: 10000,
            ..Default::default()
        };
        // Each lives MIN_LIFE (0.05 s): the ~50 born in the last 0.05 s are alive.
        let n = l.particles_at(5.0).len();
        assert!((49..=51).contains(&n), "{n}");
    }

    #[test]
    fn every_particle_preset_survives_saving_and_shows_particles() {
        for p in PARTICLE_PRESETS {
            let l = p.layer();
            let json = serde_json::to_value(&l).unwrap();
            let back: ParticleLayer = serde_json::from_value(json).unwrap();
            assert_eq!(back, l, "{}", p.name);
            assert!(!l.particles_at(1.5).is_empty(), "{}", p.name);
        }
    }
}
