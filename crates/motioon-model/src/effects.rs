//! Layer effects: each layer has an effect stack applied in order.
//! Parameters are animatable properties; the Inspector and the AI read the same definition.

use serde::{Deserialize, Serialize};

use crate::document::{is_true, one, yes, zero};
use crate::names::Name;
use crate::property::Property;
use crate::time::Time;
use crate::value::{Color, Vec2};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    #[serde(flatten)]
    pub kind: EffectKind,
    /// A disabled effect is skipped (for comparing without deleting it).
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// When the effect starts (layer-local). If absent, from the start of the layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Time>,
    /// When the effect ends (layer-local, exclusive). If absent, until the end of the layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Time>,
    /// Whose coordinates its sizes, directions and patterns are in: the canvas's (as drawn on
    /// screen) or the layer's own, so they move, turn and scale with it.
    #[serde(default, skip_serializing_if = "EffectSpace::is_canvas")]
    pub space: EffectSpace,
}

/// Where an effect's pixels, angles and patterns are measured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectSpace {
    /// Canvas pixels: a grain or wave stays where it is on screen while the layer moves under
    /// it, and a shadow falls the same way whatever the layer's rotation.
    #[default]
    Canvas,
    /// The layer's own coordinates: the effect moves, turns and scales with the layer (as
    /// Figma's effects do).
    Layer,
}

impl EffectSpace {
    pub const ALL: [EffectSpace; 2] = [EffectSpace::Canvas, EffectSpace::Layer];

    pub fn is_canvas(&self) -> bool {
        *self == EffectSpace::Canvas
    }

    pub fn id(self) -> &'static str {
        match self {
            EffectSpace::Canvas => "canvas",
            EffectSpace::Layer => "layer",
        }
    }
}

impl Effect {
    pub fn new(kind: EffectKind) -> Self {
        Effect {
            kind,
            enabled: true,
            start: None,
            end: None,
            space: EffectSpace::Canvas,
        }
    }

    /// Whether the effect applies at `local` (layer-local) time: enabled and within its range.
    pub fn active_at(&self, local: Time) -> bool {
        self.enabled && self.start.is_none_or(|s| local >= s) && self.end.is_none_or(|e| local < e)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EffectKind {
    /// Gaussian blur. `radius` in pixels (at canvas resolution).
    Blur {
        #[serde(default = "d_blur")]
        radius: Property<f64>,
    },
    /// Glow: a blurred copy added on top.
    Glow {
        #[serde(default = "d_glow_radius")]
        radius: Property<f64>,
        #[serde(default = "one")]
        intensity: Property<f64>,
        /// If given, the glow is tinted this color; otherwise the layer's own colors.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<Property<Color>>,
    },
    /// Goo: shapes close together melt into one like liquid (a blur, then a hard edge where
    /// the blur is `threshold` opaque). On a precomp of shapes: blobs that merge and split as
    /// they move, a drop that pinches off, a toolbar that grows out of a bubble.
    Goo {
        #[serde(default = "d_goo_radius")]
        radius: Property<f64>,
        #[serde(default = "half")]
        threshold: Property<f64>,
    },
    /// Shadow: the layer's shape, offset, blurred, and colored, underneath it.
    DropShadow {
        #[serde(default = "d_shadow_color")]
        color: Property<Color>,
        #[serde(default = "d_shadow_offset")]
        offset: Property<Vec2>,
        #[serde(default = "d_shadow_blur")]
        blur: Property<f64>,
        #[serde(default = "d_shadow_opacity")]
        opacity: Property<f64>,
    },
    /// Color adjustment. 0 = no change (exposure in EV, hue in degrees).
    ColorGrade {
        #[serde(default = "zero")]
        exposure: Property<f64>,
        #[serde(default = "zero")]
        contrast: Property<f64>,
        #[serde(default = "zero")]
        saturation: Property<f64>,
        #[serde(default = "zero")]
        hue: Property<f64>,
        /// Temperature: + warm (orange), − cool (blue).
        #[serde(default = "zero")]
        temperature: Property<f64>,
    },
    /// Color channel separation (RGB shift). `amount` in pixels.
    ChromaticAberration {
        #[serde(default = "d_chroma")]
        amount: Property<f64>,
        #[serde(default = "zero")]
        angle: Property<f64>,
    },
    /// Film grain. Changes every frame.
    Grain {
        #[serde(default = "d_grain")]
        amount: Property<f64>,
        #[serde(default = "one")]
        size: Property<f64>,
    },
    /// Darkening the edges (relative to the area the layer covers; the canvas for a full-screen background).
    Vignette {
        #[serde(default = "d_vignette")]
        amount: Property<f64>,
        #[serde(default = "d_softness")]
        softness: Property<f64>,
    },
    /// Wave distortion: displaces the image with a sine wave.
    Wave {
        #[serde(default = "d_wave_amp")]
        amplitude: Property<f64>,
        #[serde(default = "d_wavelength")]
        wavelength: Property<f64>,
        /// Speed in wavelengths per second.
        #[serde(default = "one")]
        speed: Property<f64>,
        /// Direction the wave travels (degrees; 0 = horizontal displacement, vertical travel).
        #[serde(default = "zero")]
        angle: Property<f64>,
    },
    /// Custom WGSL effect in the project (`shaders/<name>.wgsl`, written with `write_shader`).
    Shader {
        name: String,
        /// Parameters the shader declares with `// @param`; omitted ones use their default.
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        params: std::collections::BTreeMap<String, Property<f64>>,
        /// How far (pixels) the effect may extend beyond the layer, e.g. for distortion or glow.
        #[serde(default, skip_serializing_if = "is_zero")]
        padding: f64,
    },
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn d_blur() -> Property<f64> {
    Property::Static(12.0)
}
fn d_glow_radius() -> Property<f64> {
    Property::Static(24.0)
}
fn d_goo_radius() -> Property<f64> {
    Property::Static(16.0)
}
fn half() -> Property<f64> {
    Property::Static(0.5)
}
fn d_shadow_color() -> Property<Color> {
    Property::Static(Color::rgba(0.0, 0.0, 0.0, 1.0))
}
fn d_shadow_offset() -> Property<Vec2> {
    Property::Static(Vec2::new(0.0, 12.0))
}
fn d_shadow_blur() -> Property<f64> {
    Property::Static(24.0)
}
fn d_shadow_opacity() -> Property<f64> {
    Property::Static(0.5)
}
fn d_chroma() -> Property<f64> {
    Property::Static(6.0)
}
fn d_grain() -> Property<f64> {
    Property::Static(0.08)
}
fn d_vignette() -> Property<f64> {
    Property::Static(0.4)
}
fn d_softness() -> Property<f64> {
    Property::Static(0.5)
}
fn d_wave_amp() -> Property<f64> {
    Property::Static(12.0)
}
fn d_wavelength() -> Property<f64> {
    Property::Static(200.0)
}

/// A parameter of an effect: its name in the document, the name people see and the values it
/// takes (the renderer clamps to them, validation refuses others, agents are told them).
/// Defaults are the document's own (`EffectKind::default_of`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectParam {
    pub id: &'static str,
    pub label: &'static str,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

const fn param(id: &'static str, label: &'static str) -> EffectParam {
    EffectParam {
        id,
        label,
        min: None,
        max: None,
    }
}

impl EffectParam {
    const fn at_least(self, min: f64) -> Self {
        Self {
            min: Some(min),
            ..self
        }
    }

    const fn within(self, min: f64, max: f64) -> Self {
        Self {
            min: Some(min),
            max: Some(max),
            ..self
        }
    }

    /// `v` inside the parameter's values.
    pub fn clamp(&self, v: f64) -> f64 {
        let v = self.min.map_or(v, |min| v.max(min));
        self.max.map_or(v, |max| v.min(max))
    }

    /// Whether `v` is one of the parameter's values.
    pub fn allows(&self, v: f64) -> bool {
        self.min.is_none_or(|min| v >= min) && self.max.is_none_or(|max| v <= max)
    }

    /// Its values as people and agents read them ("-1..3", "≥ 0"); `None` for any number.
    pub fn range(&self) -> Option<String> {
        match (self.min, self.max) {
            (Some(min), Some(max)) => Some(format!("{min}..{max}")),
            (Some(min), None) => Some(format!("≥ {min}")),
            (None, Some(max)) => Some(format!("≤ {max}")),
            (None, None) => None,
        }
    }
}

/// A blur's σ per pixel of its `radius`: radius ≈ 2σ, so that "radius" is close to the
/// visible width of the blur.
pub const BLUR_SIGMA_PER_RADIUS: f64 = 0.5;
/// How far a blur reaches beyond what it blurs, per pixel of radius: the renderer's kernel
/// samples about 3σ.
pub const BLUR_REACH_PER_RADIUS: f64 = BLUR_SIGMA_PER_RADIUS * 3.0;

/// A built-in effect: its names (`about` is what it does, for agents) and its parameters, in
/// the order the Inspector shows them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectDef {
    pub name: Name,
    pub params: &'static [EffectParam],
}

const fn def(
    id: &'static str,
    label: &'static str,
    about: &'static str,
    params: &'static [EffectParam],
) -> EffectDef {
    EffectDef {
        name: Name { id, label, about },
        params,
    }
}

/// The built-in effects (a custom shader is not one: it is added by its file, see
/// [`SHADER_EFFECT`]).
pub const EFFECTS: &[EffectDef] = &[
    def(
        "blur",
        "Blur",
        "Gaussian blur",
        &[param("radius", "Radius").at_least(0.0)],
    ),
    def(
        "glow",
        "Glow",
        "soft glow added on top (optionally tinted)",
        &[
            param("radius", "Radius").at_least(0.0),
            param("intensity", "Intensity").at_least(0.0),
            param("color", "Color"),
        ],
    ),
    def(
        "goo",
        "Goo",
        "shapes close together melt into one like liquid (blur + a hard edge); put it on a precomp of shapes",
        &[
            param("radius", "Radius").at_least(0.0),
            param("threshold", "Threshold").within(0.05, 0.95),
        ],
    ),
    def(
        "drop_shadow",
        "Drop shadow",
        "shadow of the layer's shape below it",
        &[
            param("color", "Color"),
            param("offset", "Offset"),
            param("blur", "Blur").at_least(0.0),
            param("opacity", "Opacity").within(0.0, 1.0),
        ],
    ),
    def(
        "color_grade",
        "Color grade",
        "exposure (EV), contrast, saturation, hue (deg), temperature; 0 = unchanged",
        &[
            param("exposure", "Exposure"),
            param("contrast", "Contrast").within(-1.0, 3.0),
            param("saturation", "Saturation").within(-1.0, 3.0),
            param("hue", "Hue"),
            param("temperature", "Temperature").within(-3.0, 3.0),
        ],
    ),
    def(
        "chromatic_aberration",
        "Chromatic aberration",
        "RGB channel split (px)",
        &[param("amount", "Amount"), param("angle", "Angle")],
    ),
    def(
        "grain",
        "Grain",
        "animated film grain",
        // "Size" is the text size label in the Inspector; grain's has its own name.
        &[
            param("amount", "Amount").within(0.0, 1.0),
            param("size", "Grain size"),
        ],
    ),
    def(
        "vignette",
        "Vignette",
        "darkens toward the edges of the layer (use on a full-canvas background)",
        &[
            param("amount", "Amount").within(0.0, 1.0),
            param("softness", "Softness").within(0.01, 1.0),
        ],
    ),
    def(
        "wave",
        "Wave",
        "sine-wave distortion",
        &[
            param("amplitude", "Amplitude"),
            param("wavelength", "Wavelength"),
            param("speed", "Speed"),
            param("angle", "Angle"),
        ],
    ),
];

/// A custom shader effect; its parameters are the shader's own.
pub const SHADER_EFFECT: EffectDef = def(
    "shader",
    "Custom shader",
    "a WGSL shader of the project (shaders/<name>.wgsl)",
    &[],
);

impl EffectDef {
    /// The built-in effect with this document name.
    pub fn find(id: &str) -> Option<&'static EffectDef> {
        EFFECTS.iter().find(|e| e.name.id == id)
    }

    /// The parameter with this document name.
    pub fn param(&self, id: &str) -> Option<&'static EffectParam> {
        self.params.iter().find(|p| p.id == id)
    }

    /// `v` inside the values of parameter `id` (as it is when the effect has no such
    /// parameter).
    pub fn clamp(&self, id: &str, v: f64) -> f64 {
        self.param(id).map_or(v, |p| p.clamp(v))
    }

    /// The values its parameters take, for agents ("contrast -1..3, saturation -1..3");
    /// empty when any number goes.
    pub fn ranges(&self) -> String {
        self.params
            .iter()
            .filter_map(|p| Some(format!("{} {}", p.id, p.range()?)))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl EffectKind {
    /// The effect's names and parameters.
    pub fn def(&self) -> &'static EffectDef {
        let id = match self {
            EffectKind::Blur { .. } => "blur",
            EffectKind::Glow { .. } => "glow",
            EffectKind::Goo { .. } => "goo",
            EffectKind::DropShadow { .. } => "drop_shadow",
            EffectKind::ColorGrade { .. } => "color_grade",
            EffectKind::ChromaticAberration { .. } => "chromatic_aberration",
            EffectKind::Grain { .. } => "grain",
            EffectKind::Vignette { .. } => "vignette",
            EffectKind::Wave { .. } => "wave",
            EffectKind::Shader { .. } => return &SHADER_EFFECT,
        };
        EffectDef::find(id).expect("every built-in effect is in EFFECTS")
    }

    /// The name in the document ("drop_shadow").
    pub fn id(&self) -> &'static str {
        self.def().name.id
    }

    /// The name people see ("Drop shadow").
    pub fn label(&self) -> &'static str {
        self.def().name.label
    }

    /// An effect with default parameters (`"blur"` → `Blur { radius: 12 }`).
    pub fn default_of(name: &str) -> Option<EffectKind> {
        serde_json::from_value(serde_json::json!({ "type": name })).ok()
    }

    /// The numeric parameters of a built-in effect with their document names (a shader's
    /// parameters are its own: none here).
    pub fn named_numbers(&self) -> Vec<(&'static str, &Property<f64>)> {
        match self {
            EffectKind::Blur { radius } => vec![("radius", radius)],
            EffectKind::Glow {
                radius, intensity, ..
            } => vec![("radius", radius), ("intensity", intensity)],
            EffectKind::Goo { radius, threshold } => {
                vec![("radius", radius), ("threshold", threshold)]
            }
            EffectKind::DropShadow { blur, opacity, .. } => {
                vec![("blur", blur), ("opacity", opacity)]
            }
            EffectKind::ColorGrade {
                exposure,
                contrast,
                saturation,
                hue,
                temperature,
            } => vec![
                ("exposure", exposure),
                ("contrast", contrast),
                ("saturation", saturation),
                ("hue", hue),
                ("temperature", temperature),
            ],
            EffectKind::ChromaticAberration { amount, angle } => {
                vec![("amount", amount), ("angle", angle)]
            }
            EffectKind::Grain { amount, size } => vec![("amount", amount), ("size", size)],
            EffectKind::Vignette { amount, softness } => {
                vec![("amount", amount), ("softness", softness)]
            }
            EffectKind::Wave {
                amplitude,
                wavelength,
                speed,
                angle,
            } => vec![
                ("amplitude", amplitude),
                ("wavelength", wavelength),
                ("speed", speed),
                ("angle", angle),
            ],
            EffectKind::Shader { .. } => Vec::new(),
        }
    }

    /// Its parameters set outside their values, as "contrast is 5 (it takes -1..3)", static
    /// values and keyframes alike.
    pub fn range_issues(&self) -> Vec<(&'static str, String)> {
        let def = self.def();
        let mut out = Vec::new();
        for (id, prop) in self.named_numbers() {
            let Some(p) = def.param(id) else { continue };
            let bad = match prop {
                Property::Static(v) => (!p.allows(*v)).then_some(*v),
                Property::Animated { keyframes } => {
                    keyframes.iter().map(|k| k.v).find(|v| !p.allows(*v))
                }
                // A variable's value is checked where it is bound.
                Property::Bound { .. } => None,
            };
            if let (Some(v), Some(range)) = (bad, p.range()) {
                out.push((id, format!("{id} is {v} (it takes {range})")));
            }
        }
        out
    }

    /// The numeric properties, static or animated (for keyframe sorting and validation).
    pub fn numbers_mut(&mut self) -> Vec<&mut Property<f64>> {
        match self {
            EffectKind::Blur { radius } => vec![radius],
            EffectKind::Glow {
                radius, intensity, ..
            } => vec![radius, intensity],
            EffectKind::Goo { radius, threshold } => vec![radius, threshold],
            EffectKind::DropShadow { blur, opacity, .. } => vec![blur, opacity],
            EffectKind::ColorGrade {
                exposure,
                contrast,
                saturation,
                hue,
                temperature,
            } => vec![exposure, contrast, saturation, hue, temperature],
            EffectKind::ChromaticAberration { amount, angle } => vec![amount, angle],
            EffectKind::Grain { amount, size } => vec![amount, size],
            EffectKind::Vignette { amount, softness } => vec![amount, softness],
            EffectKind::Wave {
                amplitude,
                wavelength,
                speed,
                angle,
            } => vec![amplitude, wavelength, speed, angle],
            EffectKind::Shader { params, .. } => params.values_mut().collect(),
        }
    }

    pub fn normalize(&mut self) {
        for p in self.numbers_mut() {
            p.normalize();
        }
        match self {
            EffectKind::Glow { color: Some(c), .. } => c.normalize(),
            EffectKind::DropShadow { color, offset, .. } => {
                color.normalize();
                offset.normalize();
            }
            _ => {}
        }
    }

    /// The largest distance the effect may extend beyond the layer content (pixels, at `local` time).
    pub fn bleed(&self, local: crate::time::Time) -> f64 {
        match self {
            EffectKind::Blur { radius } => radius.sample(local).abs() * BLUR_REACH_PER_RADIUS,
            EffectKind::Glow { radius, .. } => radius.sample(local).abs() * BLUR_REACH_PER_RADIUS,
            // The hard edge sits inside the blur, about one radius out at most.
            EffectKind::Goo { radius, .. } => radius.sample(local).abs(),
            EffectKind::DropShadow { offset, blur, .. } => {
                let o = offset.sample(local);
                o.x.abs().max(o.y.abs()) + blur.sample(local).abs() * BLUR_REACH_PER_RADIUS
            }
            EffectKind::ChromaticAberration { amount, .. } => amount.sample(local).abs(),
            EffectKind::Wave { amplitude, .. } => amplitude.sample(local).abs(),
            EffectKind::Shader { padding, .. } => padding.abs(),
            _ => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_effect_in_the_layers_space_says_so_and_one_on_the_canvas_says_nothing() {
        let e: Effect =
            serde_json::from_value(serde_json::json!({"type": "grain", "space": "layer"})).unwrap();
        assert_eq!(e.space, EffectSpace::Layer);
        let back = serde_json::to_value(&e).unwrap();
        assert_eq!(back["space"], "layer");
        assert_eq!(serde_json::from_value::<Effect>(back).unwrap(), e);
        let canvas = serde_json::to_value(Effect::new(e.kind.clone())).unwrap();
        assert!(canvas.get("space").is_none(), "{canvas}");
    }

    #[test]
    fn an_effect_is_on_unless_written_off_and_on_is_not_written() {
        let e: Effect =
            serde_json::from_value(serde_json::json!({"type": "glow", "radius": 40})).unwrap();
        assert!(e.enabled);
        assert_eq!(e.kind.id(), "glow");
        let back = serde_json::to_value(&e).unwrap();
        assert_eq!(back["type"], "glow");
        assert!(back.get("enabled").is_none());
        let off: Effect =
            serde_json::from_value(serde_json::json!({"type": "blur", "enabled": false})).unwrap();
        assert!(!off.enabled);
    }

    #[test]
    fn every_effect_is_in_the_catalog_under_its_document_name() {
        // Each built-in row reads as that effect, written back under the same name.
        for e in EFFECTS {
            let k = EffectKind::default_of(e.name.id).unwrap_or_else(|| panic!("{}", e.name.id));
            assert_eq!(k.def(), e);
            let v = serde_json::to_value(Effect::new(k)).unwrap();
            assert_eq!(v["type"], e.name.id);
        }
        let shader: Effect =
            serde_json::from_value(serde_json::json!({"type": "shader", "name": "x"})).unwrap();
        assert_eq!(shader.kind.def(), &SHADER_EFFECT);
        // Parameters are fields of the effect: each one is written with its default (glow's
        // tint is optional and has none).
        for e in EFFECTS {
            let v = serde_json::to_value(EffectKind::default_of(e.name.id).unwrap()).unwrap();
            for p in e.params {
                let optional = (e.name.id, p.id) == ("glow", "color");
                assert!(optional || v.get(p.id).is_some(), "{}.{}", e.name.id, p.id);
            }
        }
    }

    #[test]
    fn a_value_outside_what_a_parameter_takes_is_named_with_its_range() {
        let k: EffectKind = serde_json::from_value(serde_json::json!({
            "type": "color_grade", "contrast": 3, "saturation": {"keyframes": [
                {"t": "0s", "v": 0}, {"t": "1s", "v": -2}
            ]}
        }))
        .unwrap();
        assert_eq!(
            k.range_issues(),
            vec![(
                "saturation",
                "saturation is -2 (it takes -1..3)".to_string()
            )]
        );
        assert_eq!(k.def().clamp("contrast", 7.0), 3.0);
        assert_eq!(k.def().clamp("hue", 720.0), 720.0);
        assert_eq!(
            k.def().ranges(),
            "contrast -1..3, saturation -1..3, temperature -3..3"
        );
    }

    #[test]
    fn an_effect_with_a_time_range_shows_only_inside_it() {
        let e: Effect = serde_json::from_value(
            serde_json::json!({"type": "blur", "radius": 8, "start": "0.3s", "end": "0.8s"}),
        )
        .unwrap();
        let at = |ms| e.active_at(Time::from_millis(ms));
        assert!(!at(200) && at(300) && at(700) && !at(800));
        let back = serde_json::to_value(&e).unwrap();
        assert_eq!(
            (back["start"].clone(), back["end"].clone()),
            ("0.3s".into(), "0.8s".into())
        );
        // If no range is given, it spans the whole layer; the fields are not written.
        let all = Effect::new(EffectKind::default_of("blur").unwrap());
        assert!(all.active_at(Time::ZERO) && all.active_at(Time::from_millis(99_000)));
        assert!(serde_json::to_value(&all).unwrap().get("start").is_none());
    }
}
