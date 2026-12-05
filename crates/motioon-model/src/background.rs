//! The composition's background: a fill (color or gradient) and an optional image / video.
//! It is not a layer: it fills the canvas in every format on its own and can't be selected or moved.
//!
//! JSON:
//! - `"background": "#0b0b14"` (legacy format; a color or `{"var": "brand.dark"}`)
//! - `"background": {"fill": {"type": "linear", "stops": [...]}}`
//! - `"background": {"fill": "#000000", "media": {"asset": "clip", "fit": "contain", "blur_fill": true, "dim": 0.3}}`
//!
//! Written in the legacy format (a single color) when there is only a solid color.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::{AssetId, time_is_zero, zero};
use crate::property::Property;
use crate::shapes::{Paint, PaintKind};
use crate::time::Time;
use crate::value::Color;

#[derive(Clone, Debug, PartialEq)]
pub struct Background {
    /// Paint filling the canvas (solid color or gradient; positions are 0..1 relative to the canvas).
    pub fill: Paint,
    /// Image or video on top of the fill.
    pub media: Option<BackgroundMedia>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackgroundMedia {
    pub asset: AssetId,
    #[serde(default)]
    pub fit: Fit,
    /// With `contain`, fill the remaining space with a blurred, enlarged copy of the same image.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blur_fill: bool,
    /// Dimming (0..1) so the content on top stays readable.
    #[serde(default = "zero")]
    pub dim: Property<f64>,
    /// Point in the video to start from; the video loops for the length of the composition.
    #[serde(default, skip_serializing_if = "time_is_zero")]
    pub trim_in: Time,
    /// Video volume (0 = muted, the default).
    #[serde(default = "zero")]
    pub volume: Property<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// Fills the canvas; the overflow is cropped.
    #[default]
    Cover,
    /// Fully visible; the empty space shows the fill (or the blur fill).
    Contain,
}

impl Default for Background {
    fn default() -> Self {
        Self::color(Color::BLACK)
    }
}

impl Background {
    pub fn color(c: Color) -> Self {
        Self {
            fill: Paint::solid(c),
            media: None,
        }
    }

    /// Representative color of the fill at `t` (the solid color or the first stop): for picking a
    /// readable text color and for the summary.
    pub fn color_at(&self, t: Time) -> Color {
        match &self.fill.kind {
            PaintKind::Solid { color } => color.sample(t),
            k => k
                .stops()
                .first()
                .map_or(Color::BLACK, |s| s.color.sample(t)),
        }
    }

    /// The fill's color when the background is nothing but that color: a visible, fully
    /// opaque solid fill and no media (it is then saved as a plain color).
    pub fn solid(&self) -> Option<&Property<Color>> {
        match (&self.fill.kind, &self.media) {
            (PaintKind::Solid { color }, None)
                if self.fill.visible && self.fill.opacity == Property::Static(1.0) =>
            {
                Some(color)
            }
            _ => None,
        }
    }

    pub fn normalize(&mut self) {
        self.fill.normalize();
        if let Some(m) = &mut self.media {
            m.dim.normalize();
            m.volume.normalize();
        }
    }
}

impl Serialize for Background {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if let Some(c) = self.solid() {
            return c.serialize(s);
        }
        #[derive(Serialize)]
        struct Full<'a> {
            fill: &'a Paint,
            #[serde(skip_serializing_if = "Option::is_none")]
            media: &'a Option<BackgroundMedia>,
        }
        Full {
            fill: &self.fill,
            media: &self.media,
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for Background {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let value = Value::deserialize(d)?;
        let is_full = value
            .as_object()
            .is_some_and(|m| m.contains_key("fill") || m.contains_key("media"));
        if is_full {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Full {
                #[serde(default = "black")]
                fill: Paint,
                #[serde(default)]
                media: Option<BackgroundMedia>,
            }
            fn black() -> Paint {
                Paint::solid(Color::BLACK)
            }
            let f: Full = serde_json::from_value(value)
                .map_err(|e| D::Error::custom(format!("background: {e}")))?;
            return Ok(Self {
                fill: f.fill,
                media: f.media,
            });
        }
        // Legacy format: a color property (static, animated, or bound).
        let color: Property<Color> = serde_json::from_value(value).map_err(|e| {
            D::Error::custom(format!(
                "background: expected a color or {{\"fill\": ..., \"media\": ...}} ({e})"
            ))
        })?;
        Ok(Self {
            fill: Paint::from_color(color),
            media: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_plain_or_variable_color_background_is_saved_as_it_was_written() {
        let b: Background = serde_json::from_value(json!("#0b0b14")).unwrap();
        assert_eq!(b.color_at(Time::ZERO), "#0b0b14".parse().unwrap());
        assert_eq!(serde_json::to_value(&b).unwrap(), json!("#0b0b14"));
        let bound: Background = serde_json::from_value(json!({"var": "brand.dark"})).unwrap();
        assert_eq!(
            serde_json::to_value(&bound).unwrap(),
            json!({"var": "brand.dark"})
        );
    }

    #[test]
    fn a_gradient_and_media_background_reads_back_and_an_unknown_field_is_refused() {
        let b: Background = serde_json::from_value(json!({
            "fill": {"type": "linear", "stops": [
                {"position": 0, "color": "#ff0000"}, {"position": 1, "color": "#0000ff"}
            ]},
            "media": {"asset": "clip", "fit": "contain", "blur_fill": true, "dim": 0.3}
        }))
        .unwrap();
        let m = b.media.as_ref().unwrap();
        assert_eq!(m.fit, Fit::Contain);
        assert!(m.blur_fill);
        assert_eq!(m.volume, Property::Static(0.0));
        assert_eq!(b.color_at(Time::ZERO), "#ff0000".parse().unwrap());
        let back: Background = serde_json::from_value(serde_json::to_value(&b).unwrap()).unwrap();
        assert_eq!(back, b);
        let err = serde_json::from_value::<Background>(json!({"fill": "#fff", "nope": 1}))
            .unwrap_err()
            .to_string();
        assert!(err.contains("background"), "{err}");
    }
}
