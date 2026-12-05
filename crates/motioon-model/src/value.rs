//! Animatable value types: number, 2D vector, color.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// `v` rounded to `places` decimals: how precisely a value edited by hand or measured is kept
/// in the document (2 for a handle dragged, 3 for a position or a measured time).
pub fn round_to(v: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (v * scale).round() / scale
}

/// Linear interpolation between two values.
/// `Default`: the neutral value used if a bound (`{"var": ...}`) but not yet resolved property
/// is sampled. Bindings are always resolved before rendering.
pub trait Animatable: Clone + Default {
    fn lerp(&self, to: &Self, t: f64) -> Self;
}

impl Animatable for f64 {
    fn lerp(&self, to: &Self, t: f64) -> Self {
        self + (to - self) * t
    }
}

/// Written in JSON as `[x, y]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "[f64; 2]", into = "[f64; 2]")]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    pub const fn splat(v: f64) -> Self {
        Self { x: v, y: v }
    }
}

impl From<[f64; 2]> for Vec2 {
    fn from([x, y]: [f64; 2]) -> Self {
        Self { x, y }
    }
}

impl From<Vec2> for [f64; 2] {
    fn from(v: Vec2) -> Self {
        [v.x, v.y]
    }
}

impl Animatable for Vec2 {
    fn lerp(&self, to: &Self, t: f64) -> Self {
        Vec2::new(self.x.lerp(&to.x, t), self.y.lerp(&to.y, t))
    }
}

/// sRGB, straight (non-premultiplied) alpha. In JSON: `"#rrggbb"` or `"#rrggbbaa"`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// [`Color::PAPER`] as `0xrrggbb`, for a window that draws from integers.
pub const PAPER_RGB: u32 = 0xf4efe6;
/// [`Color::INK`] as `0xrrggbb`.
pub const INK_RGB: u32 = 0x16130f;

impl Default for Color {
    fn default() -> Self {
        Color::TRANSPARENT
    }
}

impl Color {
    pub const BLACK: Color = Color::rgba(0.0, 0.0, 0.0, 1.0);
    pub const WHITE: Color = Color::rgba(1.0, 1.0, 1.0, 1.0);
    pub const TRANSPARENT: Color = Color::rgba(0.0, 0.0, 0.0, 0.0);

    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    /// An opaque colour from `0xrrggbb`.
    pub const fn from_rgb(hex: u32) -> Self {
        Self::rgba(
            ((hex >> 16) & 0xff) as f32 / 255.0,
            ((hex >> 8) & 0xff) as f32 / 255.0,
            (hex & 0xff) as f32 / 255.0,
            1.0,
        )
    }

    /// Relative luminance (WCAG): the brightness the eye sees, from linear light.
    pub fn luminance(&self) -> f32 {
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// The contrast ratio (WCAG) between two colours, 1 to 21.
    pub fn contrast(&self, other: &Color) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Of `dark` and `light`, the one that reads better on this colour.
    pub fn legible(&self, dark: Color, light: Color) -> Color {
        if self.contrast(&dark) >= self.contrast(&light) {
            dark
        } else {
            light
        }
    }

    /// The ink that reads on this ground: [`INK`](Self::INK) or [`PAPER`](Self::PAPER).
    pub fn ink(&self) -> Color {
        self.legible(Color::INK, Color::PAPER)
    }

    /// Warm paper: the ground a logo for light grounds is shown on, and text on dark grounds.
    pub const PAPER: Color = Color::from_rgb(PAPER_RGB);
    /// Near-black: the ground a logo for dark grounds is shown on, and text on light grounds.
    pub const INK: Color = Color::from_rgb(INK_RGB);

    /// A colour as a person or a command line types it: hex with or without the `#`. The
    /// flag says whether the text gave an alpha (4 or 8 digits); without one the colour is
    /// opaque, and a caller changing a colour keeps the alpha it had.
    pub fn parse_typed(text: &str) -> Result<(Color, bool), ParseColorError> {
        let hex = text.trim();
        let digits = hex.strip_prefix('#').unwrap_or(hex);
        let color = format!("#{digits}")
            .parse()
            .map_err(|_| ParseColorError(text.to_string()))?;
        Ok((color, matches!(digits.len(), 4 | 8)))
    }
}

impl Animatable for Color {
    fn lerp(&self, to: &Self, t: f64) -> Self {
        let t = t as f32;
        let l = |a: f32, b: f32| a + (b - a) * t;
        Color::rgba(
            l(self.r, to.r),
            l(self.g, to.g),
            l(self.b, to.b),
            l(self.a, to.a),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid color '{0}': expected \"#rgb\", \"#rrggbb\" or \"#rrggbbaa\"")]
pub struct ParseColorError(pub String);

impl FromStr for Color {
    type Err = ParseColorError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseColorError(s.to_string());
        let hex = s.trim().strip_prefix('#').ok_or_else(err)?;
        let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8).ok_or_else(err);
        let bytes = hex.as_bytes();
        let channels: Vec<u8> = match bytes.len() {
            3 | 4 => bytes
                .iter()
                .map(|&c| digit(c).map(|d| d * 17))
                .collect::<Result<_, _>>()?,
            6 | 8 => bytes
                .chunks(2)
                .map(|p| Ok(digit(p[0])? * 16 + digit(p[1])?))
                .collect::<Result<_, _>>()?,
            _ => return Err(err()),
        };
        let f = |i: usize| channels.get(i).map_or(1.0, |&v| v as f32 / 255.0);
        Ok(Color::rgba(f(0), f(1), f(2), f(3)))
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        write!(f, "#{:02x}{:02x}{:02x}", b(self.r), b(self.g), b(self.b))?;
        if b(self.a) != 255 {
            write!(f, "{:02x}", b(self.a))?;
        }
        Ok(())
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_is_read_from_hex_and_written_in_lower_case() {
        assert_eq!("#fff".parse::<Color>().unwrap(), Color::WHITE);
        assert_eq!("#000000".parse::<Color>().unwrap(), Color::BLACK);
        let c: Color = "#8b5cf680".parse().unwrap();
        assert_eq!(c.to_string(), "#8b5cf680");
        assert_eq!("#8B5CF6".parse::<Color>().unwrap().to_string(), "#8b5cf6");
        assert!("8b5cf6".parse::<Color>().is_err());
        assert!("#12345".parse::<Color>().is_err());
    }

    #[test]
    fn a_vec2_is_saved_as_an_array_of_two_numbers() {
        let v: Vec2 = serde_json::from_str("[1.5, -2]").unwrap();
        assert_eq!(v, Vec2::new(1.5, -2.0));
        assert_eq!(serde_json::to_string(&v).unwrap(), "[1.5,-2.0]");
    }

    #[test]
    fn the_ink_on_a_ground_is_the_one_with_more_contrast() {
        assert_eq!(Color::WHITE.ink(), Color::INK);
        assert_eq!(Color::BLACK.ink(), Color::PAPER);
        assert_eq!(Color::from_rgb(0xff5a36).ink(), Color::INK);
        assert_eq!(Color::from_rgb(0x2050a0).ink(), Color::PAPER);
        assert_eq!(Color::PAPER.to_string(), "#f4efe6");
        assert_eq!(Color::INK.to_string(), "#16130f");
    }
}
