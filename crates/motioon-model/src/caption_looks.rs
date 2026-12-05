//! Ready-made looks for captions (the editor's grid of looks, `add_captions` / the
//! `style_captions` operation for agents) and where captions sit on the canvas.
//!
//! A look is a set of a captions layer's own fields: how words are animated, the font, the
//! size (for the format), the colors, the outline, uppercase, how many words show at once,
//! and the layer's effects (a glow for neon). Applying one is plain `set_layer_value`
//! changes, so it is undone, saved and checked like any other edit. The fonts are ones every
//! Mac has.

use serde_json::{Value, json};

use crate::Format;
use crate::captions::CaptionStyle;
use crate::document::{FontSpec, Stroke};
use crate::property::Property;
use crate::value::Color;

#[derive(Clone, Copy, Debug)]
pub struct CaptionLook {
    pub id: &'static str,
    pub name: &'static str,
    pub style: CaptionStyle,
    pub family: &'static str,
    pub weight: f32,
    pub italic: bool,
    /// Font size as a share of the format's shorter side.
    pub size: f64,
    pub color: u32,
    pub highlight: u32,
    /// Outline color and width as a share of the font size.
    pub stroke: Option<(u32, f64)>,
    pub uppercase: bool,
    pub max_words: u32,
    /// A glow's color. With `shadow` it makes the layer's effects; a look with neither sets
    /// them to `[]`, taking earlier ones off.
    pub glow: Option<u32>,
    pub shadow: bool,
}

const fn look(
    id: &'static str,
    name: &'static str,
    style: CaptionStyle,
    family: &'static str,
    weight: f32,
) -> CaptionLook {
    CaptionLook {
        id,
        name,
        style,
        family,
        weight,
        italic: false,
        size: 0.075,
        color: 0xffffff,
        highlight: 0xffd91a,
        stroke: None,
        uppercase: false,
        max_words: 3,
        glow: None,
        shadow: false,
    }
}

/// Every look, in the order the editor shows them. The first is what new captions get.
pub const CAPTION_LOOKS: &[CaptionLook] = &[
    CaptionLook {
        stroke: Some((0x000000, 0.09)),
        ..look(
            "classic",
            "Classic",
            CaptionStyle::Pop,
            "Helvetica Neue",
            800.0,
        )
    },
    CaptionLook {
        uppercase: true,
        max_words: 2,
        size: 0.085,
        stroke: Some((0x000000, 0.1)),
        highlight: 0xffe600,
        ..look("bold", "Bold", CaptionStyle::Pop, "Avenir Next", 900.0)
    },
    CaptionLook {
        highlight: 0xff2d87,
        max_words: 3,
        ..look("box", "Box", CaptionStyle::Box, "Avenir Next", 800.0)
    },
    CaptionLook {
        highlight: 0x7c4dff,
        uppercase: true,
        size: 0.07,
        ..look(
            "purple",
            "Purple",
            CaptionStyle::Box,
            "DIN Condensed",
            700.0,
        )
    },
    CaptionLook {
        highlight: 0x3ddc84,
        stroke: Some((0x000000, 0.08)),
        ..look("karaoke", "Karaoke", CaptionStyle::Karaoke, "Futura", 700.0)
    },
    CaptionLook {
        uppercase: true,
        max_words: 1,
        size: 0.11,
        stroke: Some((0x000000, 0.12)),
        ..look("impact", "Impact", CaptionStyle::Pop, "Impact", 400.0)
    },
    CaptionLook {
        highlight: 0x5ef2ff,
        glow: Some(0x5ef2ff),
        ..look("neon", "Neon", CaptionStyle::Highlight, "Futura", 500.0)
    },
    CaptionLook {
        highlight: 0xffffff,
        max_words: 6,
        size: 0.055,
        shadow: true,
        ..look(
            "minimal",
            "Minimal",
            CaptionStyle::Reveal,
            "Helvetica Neue",
            500.0,
        )
    },
    CaptionLook {
        highlight: 0xffffff,
        max_words: 8,
        size: 0.05,
        stroke: Some((0x000000, 0.06)),
        ..look(
            "subtitle",
            "Subtitle",
            CaptionStyle::Highlight,
            "Helvetica Neue",
            600.0,
        )
    },
    CaptionLook {
        highlight: 0xffd91a,
        max_words: 5,
        size: 0.06,
        ..look(
            "typewriter",
            "Typewriter",
            CaptionStyle::Reveal,
            "American Typewriter",
            600.0,
        )
    },
    CaptionLook {
        italic: true,
        highlight: 0xf5c26b,
        shadow: true,
        ..look("serif", "Serif", CaptionStyle::Karaoke, "Didot", 700.0)
    },
    CaptionLook {
        highlight: 0xff7a1a,
        uppercase: true,
        stroke: Some((0x1a1a1a, 0.1)),
        ..look("comic", "Comic", CaptionStyle::Pop, "Chalkboard SE", 700.0)
    },
    CaptionLook {
        color: 0xffd91a,
        highlight: 0xffffff,
        uppercase: true,
        size: 0.08,
        stroke: Some((0x000000, 0.09)),
        ..look(
            "yellow",
            "Yellow",
            CaptionStyle::Highlight,
            "Arial Black",
            900.0,
        )
    },
    CaptionLook {
        highlight: 0x9be564,
        max_words: 4,
        size: 0.06,
        shadow: true,
        ..look("mono", "Mono", CaptionStyle::Karaoke, "Courier New", 700.0)
    },
    CaptionLook {
        color: 0xfff6e5,
        highlight: 0xff5a36,
        uppercase: true,
        size: 0.08,
        ..look("retro", "Retro", CaptionStyle::Box, "Rockwell", 700.0)
    },
];

/// A look by id, or the list of ids for a refusal.
pub fn caption_look(id: &str) -> Result<&'static CaptionLook, String> {
    CAPTION_LOOKS.iter().find(|l| l.id == id).ok_or_else(|| {
        format!(
            "unknown caption look '{id}'. Options: {}",
            CAPTION_LOOKS
                .iter()
                .map(|l| l.id)
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

fn color(rgb: u32) -> Color {
    Color::rgba(
        ((rgb >> 16) & 0xff) as f32 / 255.0,
        ((rgb >> 8) & 0xff) as f32 / 255.0,
        (rgb & 0xff) as f32 / 255.0,
        1.0,
    )
}

impl CaptionLook {
    /// The font size for a format.
    pub fn size_for(&self, format: &Format) -> f64 {
        (format.width.min(format.height) as f64 * self.size).round()
    }

    /// The captions layer's fields this look sets, as `(path, value)` for `set_layer_value`.
    pub fn values(&self, format: &Format) -> Vec<(&'static str, Value)> {
        let size = self.size_for(format);
        let font = FontSpec {
            brand: None,
            family: self.family.into(),
            weight: self.weight,
            italic: self.italic,
            own_weight: false,
        };
        let stroke = self.stroke.map(|(c, w)| Stroke {
            color: Property::Static(color(c)),
            width: Property::Static((size * w).round().max(1.0)),
        });
        let mut effects = Vec::new();
        if let Some(c) = self.glow {
            effects.push(json!({"type": "glow", "radius": (size * 0.35).round(), "intensity": 0.9, "color": color(c).to_string()}));
        }
        if self.shadow {
            effects.push(json!({"type": "drop_shadow", "color": "#000000", "offset": [0.0, (size * 0.06).round()], "blur": (size * 0.15).round(), "opacity": 0.7}));
        }
        vec![
            ("style", to_json(&self.style)),
            ("font", to_json(&font)),
            ("size", json!(size)),
            ("color", json!(color(self.color).to_string())),
            ("highlight", json!(color(self.highlight).to_string())),
            ("stroke", stroke.map_or(Value::Null, |s| to_json(&s))),
            ("uppercase", json!(self.uppercase)),
            ("max_words", json!(self.max_words)),
            ("effects", Value::Array(effects)),
        ]
    }
}

/// Where captions sit: at the bottom, the middle or the top of the format's safe area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionPlace {
    Bottom,
    Middle,
    Top,
}

crate::names::named!(all CaptionPlace {
    Bottom => "bottom", "Bottom", "";
    Middle => "middle", "Middle", "";
    Top => "top", "Top", "";
});

impl CaptionPlace {
    pub fn from_name(name: &str) -> Result<CaptionPlace, String> {
        Self::from_id(name).ok_or_else(|| {
            format!(
                "unknown caption position '{name}'. Options: {}",
                Self::options()
            )
        })
    }

    /// The layer fields that put captions of font size `size` there (`layout`, the anchor and
    /// the position). At the bottom the text grows upwards, at the top downwards, so a page
    /// with more lines stays clear of the edge it is near.
    pub fn values(self, size: f64) -> Vec<(&'static str, Value)> {
        let gap = (size * 0.6).round();
        let (v, anchor_y, y) = match self {
            CaptionPlace::Bottom => ("bottom", 1.0, -gap),
            CaptionPlace::Middle => ("center", 0.5, 0.0),
            CaptionPlace::Top => ("top", 0.0, gap),
        };
        vec![
            ("layout", json!({"h": "center", "v": v, "area": "safe"})),
            ("transform.anchor", json!([0.5, anchor_y])),
            ("transform.position", json!([0.0, y])),
        ]
    }

    /// Where a layer's captions are now (from its layout), bottom if it has none.
    pub fn of(layer: &crate::Layer) -> CaptionPlace {
        match layer.layout.map(|l| l.v) {
            Some(crate::VAlign::Top) => CaptionPlace::Top,
            Some(crate::VAlign::Center) => CaptionPlace::Middle,
            _ => CaptionPlace::Bottom,
        }
    }
}

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("serializable")
}

/// The `(path, value)` changes that give `captions` a look and/or a position. Without a
/// look the position keeps the layer's font size.
pub fn caption_changes(
    look: Option<&CaptionLook>,
    place: Option<CaptionPlace>,
    format: &Format,
    captions: &crate::captions::CaptionsLayer,
) -> Vec<(&'static str, Value)> {
    let mut out = look.map(|l| l.values(format)).unwrap_or_default();
    if let Some(place) = place {
        let size = look.map_or_else(|| captions.placement_size(), |l| l.size_for(format));
        out.extend(place.values(size));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, apply};

    fn project_with_captions() -> crate::Project {
        serde_json::from_value(json!({
            "schema_version": crate::SCHEMA_VERSION,
            "name": "t", "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "width": 1080, "height": 1920, "duration": "3s", "layers": [
                {"id": "cc", "kind": "captions", "words": [{"text": "hello", "t": "0s", "d": "0.5s"}]}
            ]}]
        }))
        .unwrap()
    }

    #[test]
    fn every_look_applies_to_a_captions_layer() {
        let format: Format =
            serde_json::from_value(json!({"id": "9x16", "width": 1080, "height": 1920})).unwrap();
        for look in CAPTION_LOOKS {
            let mut p = project_with_captions();
            for (path, value) in look.values(&format) {
                apply(
                    &mut p,
                    Command::SetLayerValue {
                        layer: "cc".into(),
                        path: path.into(),
                        value,
                    },
                )
                .unwrap_or_else(|e| panic!("{}: {path}: {e}", look.id));
            }
            assert!(
                p.validate(crate::Brand::empty()).is_empty(),
                "{}: {:?}",
                look.id,
                p.validate(crate::Brand::empty())
            );
        }
    }

    #[test]
    fn every_place_applies_and_is_read_back() {
        for &place in CaptionPlace::ALL {
            let mut p = project_with_captions();
            for (path, value) in place.values(72.0) {
                apply(
                    &mut p,
                    Command::SetLayerValue {
                        layer: "cc".into(),
                        path: path.into(),
                        value,
                    },
                )
                .unwrap();
            }
            let (comp, i) = p.find_layer(&"cc".into()).unwrap();
            assert_eq!(CaptionPlace::of(&comp.layers[i]), place);
        }
    }

    #[test]
    fn an_unknown_look_names_the_options() {
        let e = caption_look("flying").unwrap_err();
        assert!(e.contains("flying") && e.contains("classic"), "{e}");
    }
}
