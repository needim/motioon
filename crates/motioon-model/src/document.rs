//! Document structure: project, formats, compositions, layers.

use std::collections::{HashMap, HashSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::easing::Easing;
use crate::property::Property;
pub use crate::shapes::{
    ColorStop, Corners, Mirroring, Paint, PaintKind, PathPoint, Shape, ShapeLayer, Sides,
    StrokeAlign, StrokeCap, StrokeJoin, StrokeStyle, WidthPoint, WidthProfile,
};
use crate::time::Time;
use crate::value::{Color, Vec2};

pub const SCHEMA_VERSION: u32 = 17;

macro_rules! id_type {
    ($name:ident) => {
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// A new, unique ID (ULID).
            pub fn generate() -> Self {
                Self(ulid::Ulid::generate().to_string().to_lowercase())
            }
        }

        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                Self(s.to_string())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

id_type!(LayerId);
id_type!(CompId);
id_type!(FormatId);
id_type!(AssetId);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    #[serde(default)]
    pub name: String,
    pub formats: Vec<Format>,
    /// The project's variables: properties bind with `{"var": id}`, texts use `{{id}}`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    /// Brand kit: colors are used with `{"var": "brand.<id>"}`, fonts with `"font": {"brand": "<id>"}`.
    #[serde(default, skip_serializing_if = "Brand::is_empty")]
    pub brand: Brand,
    /// Files in the project bundle (image, video, audio, font).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<Asset>,
    /// Scripts that built layers and were kept to be run again (see [`Generator`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub generators: Vec<Generator>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<Reference>,
    pub compositions: Vec<Composition>,
    pub main: CompId,
    /// The story the video tells, as markdown: a brief, then a `## ` heading per scene (see
    /// [`crate::storyboard`]). Kept in a file of its own next to the document
    /// (`storyboard.md` in a bundle), not in `project.json`, so people can edit it anywhere.
    #[serde(skip)]
    pub storyboard: String,
}

/// Source material for visual analysis, separate from the timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub id: String,
    pub asset: AssetId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub from: Time,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Time>,
    #[serde(default)]
    pub note: String,
}

/// A script that built some of the layers, kept so it can be run again with other
/// parameters ("the same chart with this year's numbers"). A rerun replaces the layers the
/// last run added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Generator {
    pub id: String,
    /// The JavaScript function body (gets `project` and `params`, returns ops or layers).
    pub code: String,
    /// The parameters of the last run.
    #[serde(default)]
    pub params: serde_json::Value,
    /// Seed for `Math.random` (default 1).
    #[serde(default = "one_u32")]
    pub seed: u32,
    /// The layers the last run added: the next run replaces them.
    #[serde(default)]
    pub layers: Vec<LayerId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<crate::generators::Parameter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

fn one_u32() -> u32 {
    1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub id: AssetId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Path relative to the project bundle, e.g. `"assets/clip.mp4"`. Can't escape the bundle.
    pub path: String,
    pub kind: AssetKind,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<Time>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_audio: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Image,
    Video,
    Audio,
    /// A font file (TTF / OTF) shipped with the project: its families can be used in text like
    /// installed fonts (`font.family`, brand fonts). `name` is the family name.
    Font,
}

crate::names::named!(all AssetKind {
    Image => "image", "Image", "";
    Video => "video", "Video", "";
    Audio => "audio", "Audio", "";
    Font => "font", "Font", "";
});

impl AssetKind {
    /// The kind a word names, as agents write it: its id, its plural ("images"), or "sound"
    /// for audio.
    pub fn from_word(word: &str) -> Option<AssetKind> {
        let word = word.trim().to_lowercase();
        match word.strip_suffix('s').unwrap_or(&word) {
            "sound" => Some(AssetKind::Audio),
            id => AssetKind::from_id(id),
        }
    }
}

/// A place that uses an asset ([`Project::asset_users`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetUse {
    /// A layer of a composition that shows or plays it: `comp/layer`.
    Layer(CompId, LayerId),
    /// A text or captions layer in the family of a font asset: `comp/layer`.
    Font(CompId, LayerId),
    /// A composition's background: `comp background`.
    Background(CompId),
    /// A reference (source material for analysis): `reference id`.
    Reference(String),
}

impl AssetUse {
    /// Whether the use keeps the asset from being removed: everything that points at it by
    /// id. A text in a font's family is drawn without the file too (in an installed font of
    /// that family, or a fallback), so it does not.
    pub fn holds(&self) -> bool {
        !matches!(self, AssetUse::Font(..))
    }
}

impl fmt::Display for AssetUse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AssetUse::Layer(comp, layer) | AssetUse::Font(comp, layer) => {
                write!(f, "{comp}/{layer}")
            }
            AssetUse::Background(comp) => write!(f, "{comp} background"),
            AssetUse::Reference(id) => write!(f, "reference {id}"),
        }
    }
}

impl Asset {
    /// Whether the path is safe: relative, with no `..`.
    pub fn path_is_safe(&self) -> bool {
        let p = std::path::Path::new(&self.path);
        !self.path.is_empty()
            && p.is_relative()
            && p.components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(flatten)]
    pub value: VarValue,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum VarValue {
    Text(String),
    Color(Color),
    Number(f64),
}

impl VarValue {
    /// The value as the JSON of a property bound to it.
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            VarValue::Text(t) => serde_json::Value::String(t.clone()),
            VarValue::Color(c) => serde_json::Value::String(c.to_string()),
            VarValue::Number(n) => serde_json::json!(n),
        }
    }

    /// A new value of this variable's type from text as a person or a command line types
    /// it (the inverse of [`VarValue::as_text`]): a text as it is; a number as `number` reads
    /// it (`str::parse`, or a calculator), refused unless finite; a colour as
    /// [`Color::parse_typed`] reads it, keeping this value's alpha when the text gives none.
    pub fn parse_like(
        &self,
        text: &str,
        number: impl FnOnce(&str) -> Option<f64>,
    ) -> Result<VarValue, String> {
        match self {
            VarValue::Text(_) => Ok(VarValue::Text(text.to_string())),
            VarValue::Number(_) => number(text)
                .filter(|n| n.is_finite())
                .map(VarValue::Number)
                .ok_or_else(|| format!("'{text}' is not a number")),
            VarValue::Color(current) => {
                let (mut color, alpha) = Color::parse_typed(text)
                    .map_err(|_| format!("'{text}' is not a valid color"))?;
                if !alpha {
                    color.a = current.a;
                }
                Ok(VarValue::Color(color))
            }
        }
    }

    /// The form written into text.
    pub fn as_text(&self) -> String {
        match self {
            VarValue::Text(t) => t.clone(),
            VarValue::Color(c) => c.to_string(),
            VarValue::Number(n) if n.fract() == 0.0 => format!("{}", *n as i64),
            VarValue::Number(n) => format!("{n}"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Brand {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<BrandColor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<BrandFont>,
}

static EMPTY_BRAND: Brand = Brand {
    colors: Vec::new(),
    fonts: Vec::new(),
};

impl Brand {
    /// No colors and no fonts: what a project outside a workspace inherits.
    pub fn empty() -> &'static Brand {
        &EMPTY_BRAND
    }

    pub fn is_empty(&self) -> bool {
        self.colors.is_empty() && self.fonts.is_empty()
    }

    /// This kit over `base` (a project's own kit over its workspace's design system): the same
    /// id replaces in place, a new one is added after the inherited ones.
    pub fn over(&self, base: &Brand) -> Brand {
        if base.is_empty() {
            return self.clone();
        }
        let mut out = base.clone();
        for c in &self.colors {
            match out.colors.iter_mut().find(|o| o.id == c.id) {
                Some(o) => *o = c.clone(),
                None => out.colors.push(c.clone()),
            }
        }
        for f in &self.fonts {
            match out.fonts.iter_mut().find(|o| o.id == f.id) {
                // An override without a size of its own keeps the base's: texts bound to the
                // role's size go on following it.
                Some(o) => {
                    let size = f.size.or(o.size);
                    *o = f.clone();
                    o.size = size;
                }
                None => out.fonts.push(f.clone()),
            }
        }
        out
    }

    pub fn color(&self, id: &str) -> Option<&BrandColor> {
        self.colors.iter().find(|c| c.id == id)
    }

    pub fn font(&self, id: &str) -> Option<&BrandFont> {
        self.fonts.iter().find(|f| f.id == id)
    }

    /// The first colour whose id holds one of `keys` (case-insensitive), trying the keys in
    /// order.
    fn color_named(&self, keys: &[&str]) -> Option<&BrandColor> {
        keys.iter().find_map(|key| {
            self.colors
                .iter()
                .find(|c| c.id.to_lowercase().contains(key))
        })
    }

    /// The colour the brand is shown on: one named for a background ("background", "surface",
    /// "paper", "bg"), else its first colour.
    pub fn ground(&self) -> Option<&BrandColor> {
        self.color_named(&["background", "surface", "paper", "bg"])
            .or(self.colors.first())
    }

    /// The brand's own colour: one named "primary", "accent" or "brand", else its first colour
    /// that is not the ground, else the ground.
    pub fn mark(&self) -> Option<&BrandColor> {
        let ground = self.ground();
        self.color_named(&["primary", "accent", "brand"])
            .or_else(|| {
                self.colors
                    .iter()
                    .find(|c| ground.is_none_or(|g| g.value != c.value))
            })
            .or(ground)
    }

    /// The font of a type role: one whose id names the role, else the first font.
    pub fn role_font(&self, role: FontRole) -> Option<&BrandFont> {
        let keys: &[&str] = match role {
            FontRole::Display => &["display", "heading", "title"],
            FontRole::Heading => &["heading", "title", "display"],
            FontRole::Body => &["body", "text"],
        };
        keys.iter()
            .find_map(|key| {
                self.fonts
                    .iter()
                    .find(|f| f.id.to_lowercase().contains(key))
            })
            .or(self.fonts.first())
    }
}

/// A role a brand's font is guessed for from its id ([`Brand::role_font`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontRole {
    /// The biggest type: a title card, a brand's name.
    Display,
    /// A scene's heading.
    Heading,
    /// Running text.
    Body,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrandColor {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub value: Color,
}

/// How a variable id names a brand color: `brand.<id>`.
const BRAND_VAR_PREFIX: &str = "brand.";

impl BrandColor {
    /// The variable id that binds this color (`{"var": "brand.<id>"}`).
    pub fn var_id(&self) -> String {
        format!("{BRAND_VAR_PREFIX}{}", self.id)
    }
}

/// What a variable id (`{"var": …}`, `{{…}}`) names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VarRef<'a> {
    /// A color of the brand kit, by its id (`brand.<id>`).
    Brand(&'a str),
    /// A variable of the project, by its id.
    Variable(&'a str),
}

impl<'a> VarRef<'a> {
    pub fn parse(id: &'a str) -> VarRef<'a> {
        match id.strip_prefix(BRAND_VAR_PREFIX) {
            Some(color) => VarRef::Brand(color),
            None => VarRef::Variable(id),
        }
    }

    pub fn is_brand(id: &str) -> bool {
        matches!(VarRef::parse(id), VarRef::Brand(_))
    }
}

/// Brand font (e.g. `heading`, `body`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrandFont {
    pub id: String,
    pub family: String,
    #[serde(default = "default_weight")]
    pub weight: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    /// The role's type size, in pixels where the format's shorter side is 1080 (scaled with
    /// it in a format of another size). A text binds it with `"size": {"var":
    /// "brand.<role>.size"}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
}

/// The shorter side of a format the brand's type sizes are given at.
pub const TYPE_SIZE_BASE: f64 = 1080.0;

/// How a variable id names a brand font's size: `brand.<role>.size`.
const BRAND_SIZE_SUFFIX: &str = ".size";

/// Layer fields that are about where things sit and how large they are: what changes from
/// one format to another. Edited in a format other than the main one ([`Command::SetInFormat`]),
/// these stay in that format; everything else (effects, colors, text, fonts, timing) is the
/// layer's own, the same in every format.
///
/// [`Command::SetInFormat`]: crate::Command::SetInFormat
pub const LAYOUT_PATHS: &[&str] = &[
    "transform",
    "layout",
    "shape.size",
    "size",
    "max_width",
    "emitter",
];

/// Is `path` (or a part of it, like `transform.position.keyframes`) a layout value?
pub fn is_layout_path(path: &str) -> bool {
    LAYOUT_PATHS.iter().any(|p| crate::path::is_under(path, p))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Format {
    pub id: FormatId,
    #[serde(default)]
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Edges covered by the platform UI (pixels). A preset name can also be given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safe_area: Option<SafeArea>,
    /// Values specific to this format: override layer fields (including whole properties).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<Override>,
    /// Off: the format stays in the document with its overrides, but is not shown, checked
    /// or exported until it is turned on again. The main (first) format is always on.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

impl crate::path::Patch for Format {
    /// `SetFormatValue` changes these; overrides have commands of their own.
    const WRITABLE: crate::path::Writable =
        crate::path::Writable::Only(&["name", "width", "height", "safe_area", "enabled"]);
    type Kept = Vec<Override>;
    fn take_kept(&mut self) -> Vec<Override> {
        std::mem::take(&mut self.overrides)
    }
    fn put_kept(&mut self, kept: Vec<Override>) {
        self.overrides = kept;
    }
}

/// An override of one layer field in one format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Override {
    pub layer: LayerId,
    /// Same path format as `set_layer_value`, e.g. `"transform.position"`, `"size"`.
    pub path: String,
    pub value: serde_json::Value,
}

/// Collects the springs in `value` (at `path`) that play linearly, as issues.
pub(crate) fn linear_springs(value: &serde_json::Value, path: &mut String, out: &mut Vec<Issue>) {
    let len = path.len();
    match value {
        serde_json::Value::String(text) if text.starts_with("spring") => {
            if let Ok(easing) = text.parse::<Easing>()
                && easing.plays_linear()
            {
                out.push(Issue {
                    path: path.clone(),
                    message: format!(
                        "{easing} never settles (mass, stiffness and damping must be above 0), so it would play as linear. Use a damping above 0, e.g. spring(1, 180, 14)"
                    ),
                });
            }
        }
        serde_json::Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                // By id where the item has one (a layer, a composition), so the path still
                // names it after items are added before it.
                match item.get("id").and_then(serde_json::Value::as_str) {
                    Some(id) => path.push_str(&format!("[{id}]")),
                    None => path.push_str(&format!("[{i}]")),
                }
                linear_springs(item, path, out);
                path.truncate(len);
            }
        }
        serde_json::Value::Object(map) => {
            for (key, item) in map {
                if !path.is_empty() {
                    path.push('.');
                }
                path.push_str(key);
                linear_springs(item, path, out);
                path.truncate(len);
            }
        }
        _ => {}
    }
}

/// What a layer value names when it is an id (`"parent"` a layer, `"comp"` a composition,
/// `"asset"` an asset): copying layers under new ids, or a component's into a project,
/// rewrites these values too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdRef {
    Layer,
    Comp,
    Asset,
}

impl IdRef {
    /// What the value at layer path `path` names, if it is an id.
    pub fn of_path(path: &str) -> Option<IdRef> {
        match path {
            "parent" => Some(IdRef::Layer),
            "comp" => Some(IdRef::Comp),
            "asset" => Some(IdRef::Asset),
            _ => None,
        }
    }

    /// Rewrites `value`, the value at layer path `path`, when it is an id `rename` gives a
    /// new one for. `true` when it did.
    pub fn remap(
        path: &str,
        value: &mut serde_json::Value,
        rename: impl FnOnce(IdRef, &str) -> Option<String>,
    ) -> bool {
        let renamed = IdRef::of_path(path)
            .zip(value.as_str())
            .and_then(|(kind, id)| rename(kind, id));
        if let Some(id) = &renamed {
            *value = serde_json::Value::from(id.as_str());
        }
        renamed.is_some()
    }
}

/// Safe area margins (pixels).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SafeArea {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl SafeArea {
    pub const NONE: SafeArea = SafeArea {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };

    /// The insets of the safe area preset `name` at `width` (presets are relative to a width
    /// of 1080 pixels), whatever the format's ratio. `SafePreset::resolve` also checks the ratio.
    pub fn preset(name: &str, width: u32) -> Option<SafeArea> {
        SafePreset::find(name).map(|p| p.insets(width))
    }
}

/// A safe area preset: the edges a platform's UI covers on an organic (non-ad) post, relative
/// to a width of 1080 pixels (scaled for other widths), and the aspect ratio it is for.
/// Platforms don't publish official pixel values; the values are the midpoint of third-party
/// measurements (2026), and the editor's platform UI mock (`reel_ui.rs`) is laid out according
/// to them. Ads need larger margins (Meta Reels ad: top 14%, bottom 35%, sides 6%; TikTok
/// In-Feed ad: bottom ~660).
#[derive(Clone, Copy, Debug)]
pub struct SafePreset {
    /// The name in the document (`"safe_area": "reels"`).
    pub id: &'static str,
    /// The name people see.
    pub name: &'static str,
    /// Aspect ratio (width, height); `None` fits every size.
    pub ratio: Option<(u32, u32)>,
    /// Top, right, bottom, left at a width of 1080.
    edges: (f64, f64, f64, f64),
    /// The previous version's values, still recognized as this preset.
    legacy: Option<(f64, f64, f64, f64)>,
    /// Offered in menus and lists. The others are still read and accepted: one that has the
    /// same values as a listed one, and `none`.
    pub listed: bool,
}

const fn sp(
    id: &'static str,
    name: &'static str,
    ratio: (u32, u32),
    edges: (f64, f64, f64, f64),
) -> SafePreset {
    SafePreset {
        id,
        name,
        ratio: Some(ratio),
        edges,
        legacy: None,
        listed: true,
    }
}

impl SafePreset {
    const fn legacy(self, edges: (f64, f64, f64, f64)) -> SafePreset {
        SafePreset {
            legacy: Some(edges),
            ..self
        }
    }

    const fn unlisted(self) -> SafePreset {
        SafePreset {
            listed: false,
            ..self
        }
    }
}

/// Every safe area preset. Feed videos lose tabs at the top, a like / comment column on the
/// right, and the name, caption, music and navigation bar at the bottom; stories lose the
/// progress bar and profile at the top and the reply field at the bottom, the right side empty.
pub const SAFE_PRESETS: &[SafePreset] = &[
    sp(
        "reels",
        "Instagram Reels",
        (9, 16),
        (200.0, 140.0, 420.0, 60.0),
    )
    .legacy((220.0, 120.0, 420.0, 60.0)),
    sp("tiktok", "TikTok", (9, 16), (160.0, 150.0, 480.0, 60.0))
        .legacy((160.0, 140.0, 480.0, 60.0)),
    sp(
        "shorts",
        "YouTube Shorts",
        (9, 16),
        (180.0, 150.0, 400.0, 60.0),
    )
    .legacy((180.0, 140.0, 380.0, 60.0)),
    sp(
        "instagram_story",
        "Instagram / Facebook story",
        (9, 16),
        (250.0, 60.0, 250.0, 60.0),
    )
    .legacy((250.0, 60.0, 340.0, 60.0)),
    sp(
        "tiktok_story",
        "TikTok story",
        (9, 16),
        (200.0, 60.0, 320.0, 60.0),
    ),
    sp(
        "whatsapp_status",
        "WhatsApp status",
        (9, 16),
        (250.0, 60.0, 320.0, 60.0),
    )
    .legacy((250.0, 60.0, 400.0, 60.0)),
    sp(
        "feed",
        "Post (Instagram, Facebook, LinkedIn)",
        (4, 5),
        (60.0, 60.0, 60.0, 60.0),
    ),
    sp(
        "square",
        "Post (Instagram, Facebook, LinkedIn)",
        (1, 1),
        (60.0, 60.0, 60.0, 60.0),
    ),
    // The same values as `instagram_story`, which the menus offer for both.
    sp(
        "facebook_story",
        "Facebook story",
        (9, 16),
        (250.0, 60.0, 250.0, 60.0),
    )
    .unlisted(),
    SafePreset {
        id: "none",
        name: "None",
        ratio: None,
        edges: (0.0, 0.0, 0.0, 0.0),
        legacy: None,
        listed: false,
    },
];

impl SafePreset {
    /// The preset with this document name, listed or not.
    pub fn find(id: &str) -> Option<&'static SafePreset> {
        SAFE_PRESETS.iter().find(|p| p.id == id)
    }

    /// Every document name, as error messages list them.
    pub fn options() -> String {
        SAFE_PRESETS
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Is `width`×`height` in this option's ratio?
    pub fn fits(&self, width: u32, height: u32) -> bool {
        self.ratio
            .is_none_or(|(w, h)| width as u64 * h as u64 == height as u64 * w as u64)
    }

    /// The listed options that fit this size.
    pub fn for_size(width: u32, height: u32) -> impl Iterator<Item = &'static SafePreset> {
        SAFE_PRESETS
            .iter()
            .filter(move |p| p.listed && p.fits(width, height))
    }

    /// The safe area a format of `width`×`height` gets from the preset `name`: the one rule
    /// for every place a preset is set by name. The preset must exist and be for the format's
    /// ratio (`none` is for every ratio); the error lists the names that would do.
    pub fn resolve(name: &str, width: u32, height: u32) -> Result<SafeArea, String> {
        let Some(preset) = Self::find(name) else {
            return Err(format!(
                "unknown safe area preset '{name}'. Options: {}",
                Self::options()
            ));
        };
        if !preset.fits(width, height) {
            let (w, h) = preset.ratio.unwrap_or_default();
            let platforms: Vec<&str> = SAFE_PRESETS
                .iter()
                .filter(|p| p.ratio.is_some() && p.fits(width, height))
                .map(|p| p.id)
                .collect();
            return Err(if platforms.is_empty() {
                format!(
                    "safe area preset '{name}' is for {w}:{h}, not {width}×{height}; no platform preset fits this size: use \"none\" or insets {{\"top\", \"right\", \"bottom\", \"left\"}}"
                )
            } else {
                format!(
                    "safe area preset '{name}' is for {w}:{h}, not {width}×{height}. Options for this size: {}, none",
                    platforms.join(", ")
                )
            });
        }
        Ok(preset.insets(width))
    }

    /// This option's margins at width `width`.
    pub fn insets(&self, width: u32) -> SafeArea {
        scaled(self.edges, width)
    }

    /// Which option is the format's safe area (with half-pixel tolerance)? Formats saved with
    /// previous versions' values are recognized too.
    pub fn of(format: &Format) -> Option<&'static SafePreset> {
        let a = format.safe_area?;
        let near = |b: SafeArea| {
            (a.top - b.top).abs() < 0.5
                && (a.right - b.right).abs() < 0.5
                && (a.bottom - b.bottom).abs() < 0.5
                && (a.left - b.left).abs() < 0.5
        };
        Self::for_size(format.width, format.height).find(|p| {
            near(p.insets(format.width))
                || p.legacy
                    .is_some_and(|edges| near(scaled(edges, format.width)))
        })
    }
}

/// Edges at a width of 1080 scaled to `width`.
fn scaled((top, right, bottom, left): (f64, f64, f64, f64), width: u32) -> SafeArea {
    let s = width as f64 / 1080.0;
    SafeArea {
        top: top * s,
        right: right * s,
        bottom: bottom * s,
        left: left * s,
    }
}

/// Preset format: one per resolution. The safe area doesn't come with the format; it is chosen
/// later per platform (`SAFE_PRESETS`). The editor's "+" menu and MCP `add_format`
/// (`"preset"`) use the same list; name and size are fixed.
#[derive(Clone, Copy, Debug)]
pub struct FormatPreset {
    pub id: &'static str,
    pub name: &'static str,
    /// Ratio label, e.g. "9:16".
    pub ratio: &'static str,
    pub width: u32,
    pub height: u32,
    /// Compatible platforms (description in the menu).
    pub fits: &'static str,
}

const fn fp(
    id: &'static str,
    name: &'static str,
    ratio: &'static str,
    width: u32,
    height: u32,
    fits: &'static str,
) -> FormatPreset {
    FormatPreset {
        id,
        name,
        ratio,
        width,
        height,
        fits,
    }
}

pub const FORMAT_PRESETS: &[FormatPreset] = &[
    fp(
        "9x16",
        "Vertical",
        "9:16",
        1080,
        1920,
        "Reels, TikTok, YouTube Shorts, Instagram / Facebook / TikTok story, WhatsApp status",
    ),
    fp(
        "4x5",
        "Portrait",
        "4:5",
        1080,
        1350,
        "Instagram, Facebook and LinkedIn posts",
    ),
    fp(
        "1x1",
        "Square",
        "1:1",
        1080,
        1080,
        "Instagram, Facebook, LinkedIn and X posts",
    ),
    fp(
        "16x9",
        "Landscape",
        "16:9",
        1920,
        1080,
        "YouTube videos, X and LinkedIn posts",
    ),
    fp(
        "4x3",
        "Classic",
        "4:3",
        1440,
        1080,
        "Presentations and older screens",
    ),
];

impl FormatPreset {
    pub fn find(id: &str) -> Option<&'static FormatPreset> {
        FORMAT_PRESETS.iter().find(|p| p.id == id)
    }

    /// Every preset id, as error messages list them.
    pub fn options() -> String {
        FORMAT_PRESETS
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Is the format at this preset's resolution?
    pub fn matches(&self, f: &Format) -> bool {
        f.width == self.width && f.height == self.height
    }

    /// A format from this preset (with the given `id`), without a safe area.
    pub fn format(&self, id: &str) -> Format {
        Format {
            id: FormatId::from(id),
            name: self.name.to_string(),
            width: self.width,
            height: self.height,
            safe_area: None,
            overrides: Vec::new(),
            enabled: true,
        }
    }
}

impl<'de> Deserialize<'de> for SafeArea {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Preset(String),
            Insets {
                top: f64,
                right: f64,
                bottom: f64,
                left: f64,
            },
        }
        match Repr::deserialize(d)? {
            // Presets are relative to a width of 1080; scaling by the format's width happens
            // in `Format::safe_rect`, not here, so 1080 is assumed since it isn't known here.
            Repr::Preset(name) => SafeArea::preset(&name, 1080).ok_or_else(|| {
                serde::de::Error::custom(format!(
                    "unknown safe area preset '{name}'. Options: {}",
                    SafePreset::options()
                ))
            }),
            Repr::Insets {
                top,
                right,
                bottom,
                left,
            } => Ok(SafeArea {
                top,
                right,
                bottom,
                left,
            }),
        }
    }
}

impl Format {
    /// Does it have a non-zero safe area?
    pub fn has_safe_area(&self) -> bool {
        self.safe_area.is_some_and(|a| a != SafeArea::NONE)
    }

    /// Safe area rectangle: (left, top, right, bottom).
    pub fn safe_rect(&self) -> (f64, f64, f64, f64) {
        let a = self.safe_area.unwrap_or(SafeArea::NONE);
        (
            a.left,
            a.top,
            self.width as f64 - a.right,
            self.height as f64 - a.bottom,
        )
    }
}

/// Cross-format placement for root layers: the anchor point sits at an edge or the center of
/// the chosen area; `transform.position` becomes an offset from this point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default)]
    pub h: HAlign,
    #[serde(default)]
    pub v: VAlign,
    #[serde(default)]
    pub area: LayoutArea,
}

impl Layout {
    /// Centered on the format's canvas, in every format: how a precomp of a scene, a
    /// library or workspace component sits (it shows the whole canvas).
    pub fn centered_on_canvas() -> Layout {
        Layout {
            h: HAlign::Center,
            v: VAlign::Center,
            area: LayoutArea::Canvas,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HAlign {
    /// No horizontal constraint: `position.x` is absolute.
    #[default]
    None,
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VAlign {
    #[default]
    None,
    Top,
    Center,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutArea {
    /// The format's safe area (the whole canvas if none).
    #[default]
    Safe,
    Canvas,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Composition {
    pub id: CompId,
    #[serde(default)]
    pub name: String,
    pub duration: Time,
    #[serde(default = "default_background")]
    pub background: crate::background::Background,
    #[serde(default)]
    pub layers: Vec<Layer>,
    /// Timeline markers (moments like beats or scene changes). They don't affect rendering;
    /// in the editor they are snap targets and navigation points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    /// The storyboard's scenes placed on the timeline, in time order: each one lasts until the
    /// next one starts (the last until the end). A scene's name is its storyboard heading.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<Scene>,
    /// The workspace component this composition shows live: its layers, length and
    /// background follow the component's (see `workspace::apply_components`). The file keeps
    /// the last copy, so the project still opens on its own. `None`: the project's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seamless_loop: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub motion_cues: Vec<MotionCue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_values: Option<crate::component_package::Values>,
    /// Packaged compositions retain the background when used inside another composition.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub draw_nested_background: bool,
}

impl crate::path::Patch for Composition {
    /// `SetCompValue` changes these; layers are changed with the layer commands.
    const WRITABLE: crate::path::Writable = crate::path::Writable::Only(&[
        "name",
        "duration",
        "background",
        "markers",
        "scenes",
        "seamless_loop",
        "motion_cues",
    ]);
    type Kept = Vec<Layer>;
    fn take_kept(&mut self) -> Vec<Layer> {
        std::mem::take(&mut self.layers)
    }
    fn put_kept(&mut self, kept: Vec<Layer>) {
        self.layers = kept;
    }
}

/// An authored relationship between a visual event and an audio source's sync point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotionCue {
    pub id: String,
    pub at: Time,
    pub audio: LayerId,
    #[serde(default)]
    pub offset: Time,
}

/// Where a storyboard scene begins on the timeline (see [`Composition::scenes`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub name: String,
    pub start: Time,
}

/// A named moment on the timeline.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub time: Time,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Free-form note (e.g. "logo comes in here", "music drop").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The flag's color; if absent, the editor's default marker color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

fn default_background() -> crate::background::Background {
    crate::background::Background::default()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: LayerId,
    /// A number is taken as its digits, as for a text's `text`.
    #[serde(default, deserialize_with = "text_of")]
    pub name: String,
    #[serde(flatten)]
    pub kind: LayerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<LayerId>,
    /// Start on the composition timeline.
    #[serde(default)]
    pub start: Time,
    /// How long it stays visible. If absent, until the end of the composition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<Time>,
    #[serde(default)]
    pub transform: Transform,
    #[serde(default = "one")]
    pub opacity: Property<f64>,
    #[serde(default, skip_serializing_if = "BlendMode::is_normal")]
    pub blend: BlendMode,
    /// The layer is a mask (Figma's "Use as mask"): it is not drawn itself but decides
    /// where the layers above it with the same parent show, up to the next mask among them
    /// (`mask::runs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<MaskKind>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Only applies to root layers (without a parent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    /// Effects applied in order (blur, glow, shadow...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<crate::effects::Effect>,
    /// Property expressions: the value is computed every frame by a JS expression
    /// (`wiggle(2, 30)`, `loop()`). Keyframes become the expression's `value`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expressions: Vec<Expression>,
    /// Motion blur: while the layer moves, it is drawn smeared along its path over the time
    /// a camera's shutter is open. `true` in a document means the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_blur: Option<MotionBlur>,
    /// How the layer comes in at its start (a fade, a slide…), over its own animation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_in: Option<crate::transition::Transition>,
    /// How the layer goes at its end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_out: Option<crate::transition::Transition>,
}

impl crate::path::Patch for Layer {
    /// A layer's id and kind say which layer it is; everything else may change.
    const WRITABLE: crate::path::Writable = crate::path::Writable::AllBut(&["id", "kind"]);
    type Kept = ();
    fn take_kept(&mut self) {}
    fn put_kept(&mut self, (): ()) {}
}

/// How a layer is blurred while it moves.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MotionBlur {
    /// The shutter angle of a 30 fps camera, in degrees: 180 is how film looks, 360 twice as
    /// long a smear, 90 half. Centered on the frame's moment.
    pub angle: f64,
    /// How many moments the smear is made of (2–32).
    pub samples: u32,
}

impl Default for MotionBlur {
    fn default() -> Self {
        Self {
            angle: 180.0,
            samples: 12,
        }
    }
}

impl MotionBlur {
    /// How long the shutter is open, in seconds.
    pub fn shutter(&self) -> f64 {
        self.angle.clamp(0.0, 720.0) / 360.0 / 30.0
    }
}

impl<'de> Deserialize<'de> for MotionBlur {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // `true` (the defaults) or the fields, each optional.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            On(bool),
            Fields {
                #[serde(default)]
                angle: Option<f64>,
                #[serde(default)]
                samples: Option<u32>,
            },
        }
        let base = MotionBlur::default();
        match Repr::deserialize(d)? {
            Repr::On(true) => Ok(base),
            Repr::On(false) => Err(serde::de::Error::custom(
                "motion_blur: false is written by leaving it out (null)",
            )),
            Repr::Fields { angle, samples } => Ok(MotionBlur {
                angle: angle.unwrap_or(base.angle),
                samples: samples.unwrap_or(base.samples),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Expression {
    /// Property path: `transform.position`, `opacity`, `effects.0.radius`...
    pub path: String,
    pub code: String,
    /// A disabled expression is skipped.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

// Serde defaults shared by the document's types (shapes, effects, background too).
pub(crate) fn yes() -> bool {
    true
}
pub(crate) fn is_true(b: &bool) -> bool {
    *b
}

pub(crate) fn one() -> Property<f64> {
    Property::Static(1.0)
}

pub(crate) fn zero() -> Property<f64> {
    Property::Static(0.0)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LayerKind {
    /// A layer with no content, used only as a parent.
    Null,
    Shape(ShapeLayer),
    Text(TextLayer),
    /// Image asset. The content box is the image's natural size.
    Image(ImageLayer),
    /// Video asset. The content box is the video's natural size; its audio, if any, goes into the mix.
    Video(VideoLayer),
    /// Audio only (music, voice-over, sound effect). Has no picture.
    Audio(AudioLayer),
    /// Captions: word-timed (made from speech, can be corrected by hand), or timed lines
    /// imported from an .srt file.
    Captions(crate::captions::CaptionsLayer),
    /// Particle emitter (confetti, snow, sparks...). The layer's position is the emitter's center.
    Particles(crate::particles::ParticleLayer),
    /// A layer containing another composition (a reusable piece, a component).
    /// The content box is the size of the format's canvas; inner time counts from the layer's start.
    Precomp(PrecompLayer),
}

crate::names::named!(LayerKind {
    Shape => "shape", "Shape", "rectangle, ellipse, polygon, star or path";
    Text => "text", "Text", "";
    Image => "image", "Image", "an image asset";
    Video => "video", "Video", "a video asset";
    Audio => "audio", "Audio", "an audio asset; has no picture";
    Captions => "captions", "Captions", "word-timed captions";
    Particles => "particles", "Particles", "a particle emitter";
    Precomp => "precomp", "Composition", "another composition placed as a layer";
    Null => "null", "Group", "no content; only a parent";
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageLayer {
    pub asset: AssetId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoLayer {
    pub asset: AssetId,
    /// Point in the source video to start from (the frame shown at the layer's start).
    #[serde(default)]
    pub trim_in: Time,
    /// Loop back to the start when the source ends (otherwise holds the last frame).
    #[serde(default, rename = "loop", skip_serializing_if = "std::ops::Not::not")]
    pub looping: bool,
    /// Playback speed (1 as recorded, 0.5 slow motion, 2 twice as fast, 0 holds still;
    /// up to 16). Animated, it is a speed ramp. The sound's pitch follows it unless
    /// `keep_pitch`.
    #[serde(default = "one", skip_serializing_if = "crate::speed::is_normal_speed")]
    pub speed: Property<f64>,
    /// At another speed, the sound keeps its pitch (a voice still sounds like itself)
    /// instead of rising and falling with the speed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_pitch: bool,
    /// The sound's pitch shifted by semitones (-12..12; 0 as recorded), its speed kept: a
    /// voice deeper or higher.
    #[serde(default, skip_serializing_if = "unshifted")]
    pub pitch: f64,
    /// The beats found in its sound (`analyze_beats`, "Find beats"), in seconds of the
    /// source: they stay on the music when the layer is moved, trimmed or sped up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beats: Vec<f64>,
    /// Bass, middle and treble turned up or down (dB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eq: Option<Eq>,
    /// Evens the level out: what is louder than the threshold is turned down. `true` in a
    /// document means the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compressor: Option<Compressor>,
    /// The sound in a room: a tail of reflections after it. `true` means the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb: Option<Reverb>,
    /// Level of the video's own audio (0 = muted, 1 = as is). Animatable.
    /// Always written: the editor and tools read / write the field by path.
    #[serde(default = "one")]
    pub volume: Property<f64>,
    /// The sound rises from silence over this long at the layer's start.
    #[serde(default, skip_serializing_if = "time_is_zero")]
    pub fade_in: Time,
    /// The sound falls to silence over this long before it ends.
    #[serde(default, skip_serializing_if = "time_is_zero")]
    pub fade_out: Time,
    /// How the level rises during the fade in: an easing, as between two keyframes (from
    /// silence to full). Default `easeOutSine`: quick at first, levelling off.
    #[serde(default = "fade_in_ease", skip_serializing_if = "is_fade_in_ease")]
    pub fade_in_ease: Easing,
    /// How the level falls during the fade out (from full to silence). Default
    /// `easeInSine`: gently at first, then quicker; the fade in's shape, mirrored.
    #[serde(default = "fade_out_ease", skip_serializing_if = "is_fade_out_ease")]
    pub fade_out_ease: Easing,
}

pub(crate) fn time_is_zero(t: &Time) -> bool {
    *t == Time::ZERO
}

/// The easing a fade in has unless it is given one.
pub fn fade_in_ease() -> Easing {
    "easeOutSine".parse().expect("a preset")
}

/// The easing a fade out has unless it is given one.
pub fn fade_out_ease() -> Easing {
    "easeInSine".parse().expect("a preset")
}

fn is_fade_in_ease(e: &Easing) -> bool {
    *e == fade_in_ease()
}

fn is_fade_out_ease(e: &Easing) -> bool {
    *e == fade_out_ease()
}

/// How loud a fading sound is `at` seconds after it starts, when it lasts `len` seconds:
/// 0..1, on top of the layer's `volume`. Each fade is eased like the stretch between two
/// keyframes: the fade in from silence to full over `fade_in` seconds with `ease_in`, the
/// fade out from full to silence over the last `fade_out` seconds with `ease_out`. (An
/// easing that overshoots, a spring, is held between silence and full.) The mixer applies
/// it and the timeline draws it.
pub fn fade_gain(
    at: f64,
    len: f64,
    fade_in: f64,
    fade_out: f64,
    ease_in: &Easing,
    ease_out: &Easing,
) -> f64 {
    let rise = if fade_in > 0.0 {
        ease_in
            .apply((at / fade_in).clamp(0.0, 1.0))
            .clamp(0.0, 1.0)
    } else {
        1.0
    };
    let fall = if fade_out > 0.0 {
        let through = ((at - (len - fade_out)) / fade_out).clamp(0.0, 1.0);
        (1.0 - ease_out.apply(through)).clamp(0.0, 1.0)
    } else {
        1.0
    };
    rise * fall
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioLayer {
    pub asset: AssetId,
    /// Point in the source to start from.
    #[serde(default)]
    pub trim_in: Time,
    /// Loop back to the start when the source ends (otherwise goes silent).
    #[serde(default, rename = "loop", skip_serializing_if = "std::ops::Not::not")]
    pub looping: bool,
    /// Playback speed (1 as recorded, 0.5 slow motion, 2 twice as fast, 0 holds still;
    /// up to 16). Animated, it is a speed ramp. The sound's pitch follows it unless
    /// `keep_pitch`.
    #[serde(default = "one", skip_serializing_if = "crate::speed::is_normal_speed")]
    pub speed: Property<f64>,
    /// At another speed, the sound keeps its pitch (a voice still sounds like itself)
    /// instead of rising and falling with the speed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_pitch: bool,
    /// The sound's pitch shifted by semitones (-12..12; 0 as recorded), its speed kept: a
    /// voice deeper or higher.
    #[serde(default, skip_serializing_if = "unshifted")]
    pub pitch: f64,
    /// The beats found in its sound (`analyze_beats`, "Find beats"), in seconds of the
    /// source: they stay on the music when the layer is moved, trimmed or sped up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beats: Vec<f64>,
    /// Bass, middle and treble turned up or down (dB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eq: Option<Eq>,
    /// Evens the level out: what is louder than the threshold is turned down. `true` in a
    /// document means the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compressor: Option<Compressor>,
    /// The sound in a room: a tail of reflections after it. `true` means the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb: Option<Reverb>,
    /// Volume (0..1, above that amplifies). Animatable: ducking, swells. For a plain fade
    /// at the start or the end use `fade_in` / `fade_out`.
    #[serde(default = "one")]
    pub volume: Property<f64>,
    /// The sound rises from silence over this long at the layer's start.
    #[serde(default, skip_serializing_if = "time_is_zero")]
    pub fade_in: Time,
    /// The sound falls to silence over this long before it ends (the layer's end, or the
    /// end of the source if that comes first).
    #[serde(default, skip_serializing_if = "time_is_zero")]
    pub fade_out: Time,
    /// How the level rises during the fade in: an easing, as between two keyframes (from
    /// silence to full). Default `easeOutSine`: quick at first, levelling off.
    #[serde(default = "fade_in_ease", skip_serializing_if = "is_fade_in_ease")]
    pub fade_in_ease: Easing,
    /// How the level falls during the fade out (from full to silence). Default
    /// `easeInSine`: gently at first, then quicker; the fade in's shape, mirrored.
    #[serde(default = "fade_out_ease", skip_serializing_if = "is_fade_out_ease")]
    pub fade_out_ease: Easing,
}

/// The values a number of the document may take: what validation accepts, what the media
/// side plays, and how far an Inspector field goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub min: f64,
    pub max: f64,
}

impl Limits {
    pub const fn new(min: f64, max: f64) -> Self {
        Self { min, max }
    }

    /// `v` inside the limits.
    pub fn clamp(self, v: f64) -> f64 {
        v.clamp(self.min, self.max)
    }

    /// Whether `v` is inside the limits (NaN is not).
    pub fn contains(self, v: f64) -> bool {
        (self.min..=self.max).contains(&v)
    }
}

/// A three-band equalizer: each band turned up or down in dB (-24..24); 0 leaves it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Eq {
    /// Below about 150 Hz: rumble, body, the kick.
    #[serde(default)]
    pub low: f64,
    /// Around 1.2 kHz: voices, presence.
    #[serde(default)]
    pub mid: f64,
    /// Above about 6 kHz: air, hiss, sibilance.
    #[serde(default)]
    pub high: f64,
}

impl Eq {
    /// Each band, in dB.
    pub const BAND: Limits = Limits::new(-24.0, 24.0);
}

/// A compressor: above `threshold` the level rises only 1/`ratio` as fast, so loud and quiet
/// parts come closer (a voice that is easy to follow, music that sits still under it).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Compressor {
    /// dBFS where it starts to turn down (-60..0).
    pub threshold: f64,
    /// How much it turns down above the threshold: 4 lets 4 dB over through as 1 (1..20).
    pub ratio: f64,
    /// How fast it turns down once the sound gets loud, in ms (0.1..200).
    pub attack: f64,
    /// How fast it lets go once the sound gets quiet again, in ms (10..2000).
    pub release: f64,
    /// Turned up after, in dB (0..24): the level the turning down took away.
    pub makeup: f64,
}

impl Compressor {
    /// dBFS.
    pub const THRESHOLD: Limits = Limits::new(-60.0, 0.0);
    pub const RATIO: Limits = Limits::new(1.0, 20.0);
    /// ms.
    pub const ATTACK: Limits = Limits::new(0.1, 200.0);
    /// ms.
    pub const RELEASE: Limits = Limits::new(10.0, 2000.0);
    /// dB.
    pub const MAKEUP: Limits = Limits::new(0.0, 24.0);
}

impl Default for Compressor {
    /// For a voice: gentle, and turned back up by about what it takes away.
    fn default() -> Self {
        Self {
            threshold: -20.0,
            ratio: 3.0,
            attack: 10.0,
            release: 150.0,
            makeup: 4.0,
        }
    }
}

impl<'de> Deserialize<'de> for Compressor {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // `true` (the defaults) or the fields, each optional.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            On(bool),
            Fields {
                threshold: Option<f64>,
                ratio: Option<f64>,
                attack: Option<f64>,
                release: Option<f64>,
                makeup: Option<f64>,
            },
        }
        let base = Compressor::default();
        match Repr::deserialize(d)? {
            Repr::On(true) => Ok(base),
            Repr::On(false) => Err(serde::de::Error::custom(
                "compressor: false is written by leaving it out (null)",
            )),
            Repr::Fields {
                threshold,
                ratio,
                attack,
                release,
                makeup,
            } => Ok(Compressor {
                threshold: threshold.unwrap_or(base.threshold),
                ratio: ratio.unwrap_or(base.ratio),
                attack: attack.unwrap_or(base.attack),
                release: release.unwrap_or(base.release),
                makeup: makeup.unwrap_or(base.makeup),
            }),
        }
    }
}

/// A reverb: the sound as if in a room, the dry sound mixed with its reflections.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Reverb {
    /// How much of the reflections is heard against the dry sound (0..1).
    pub mix: f64,
    /// The room: 0 a small room, 1 a hall with a long tail (0..1).
    pub size: f64,
    /// How soon the high end of the tail dies away: 0 bright, 1 dark (0..1).
    pub damping: f64,
}

impl Default for Reverb {
    fn default() -> Self {
        Self {
            mix: 0.2,
            size: 0.5,
            damping: 0.5,
        }
    }
}

impl Reverb {
    /// Each of its numbers (mix, size, damping).
    pub const AMOUNT: Limits = Limits::new(0.0, 1.0);

    /// The delays of the mixer's comb filters (Freeverb's), in samples at 44.1 kHz.
    pub const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];

    /// How much of each echo the comb filters feed back: the room's size, 0.7 (a small room)
    /// to 0.98 (a hall).
    pub fn feedback(&self) -> f64 {
        0.7 + 0.28 * Self::AMOUNT.clamp(self.size)
    }

    /// How long the tail rings after the sound, in seconds (until it is 60 dB down; at most 8).
    pub fn tail(&self) -> f64 {
        // The comb filters' mean delay (~31 ms) and their feedback.
        let mean = Self::COMBS.iter().sum::<usize>() as f64 / Self::COMBS.len() as f64 / 44_100.0;
        (-3.0 * mean / self.feedback().log10()).min(8.0)
    }
}

impl<'de> Deserialize<'de> for Reverb {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            On(bool),
            Fields {
                mix: Option<f64>,
                size: Option<f64>,
                damping: Option<f64>,
            },
        }
        let base = Reverb::default();
        match Repr::deserialize(d)? {
            Repr::On(true) => Ok(base),
            Repr::On(false) => Err(serde::de::Error::custom(
                "reverb: false is written by leaving it out (null)",
            )),
            Repr::Fields { mix, size, damping } => Ok(Reverb {
                mix: mix.unwrap_or(base.mix),
                size: size.unwrap_or(base.size),
                damping: damping.unwrap_or(base.damping),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrecompLayer {
    pub comp: CompId,
    #[serde(default)]
    pub in_point: Time,
    /// How fast the composition inside plays (0.5 half speed, 2 twice as fast): time
    /// stretching. Its sound follows.
    #[serde(default = "one_f64", skip_serializing_if = "is_one_f64")]
    pub speed: f64,
    /// Starts again from its beginning when it ends (otherwise it holds its last moment).
    #[serde(default, rename = "loop", skip_serializing_if = "std::ops::Not::not")]
    pub looping: bool,
}

fn one_f64() -> f64 {
    1.0
}
fn is_one_f64(v: &f64) -> bool {
    *v == 1.0
}

impl PrecompLayer {
    /// A precomp of `comp` that plays as it is.
    pub fn of(comp: CompId) -> Self {
        Self {
            comp,
            in_point: Time::ZERO,
            speed: 1.0,
            looping: false,
        }
    }

    /// How fast the composition inside plays: its speed, kept within [`crate::SPEED`].
    /// Its picture ([`Self::inner_time`]) and its sound (the mixer) both follow it.
    pub fn rate(&self) -> f64 {
        crate::SPEED.clamp(self.speed)
    }

    /// The time inside the composition at `local` of the precomp layer, for a composition
    /// `length` long.
    pub fn inner_time(&self, local: Time, length: Time) -> Time {
        let at = self.in_point + Time::from_secs_f64(local.as_secs_f64() * self.rate());
        if self.looping && length > Time::ZERO {
            Time(at.0.rem_euclid(length.0))
        } else {
            at
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    /// Anchor point normalized to the content bounds (0..1). Default is the center.
    #[serde(default = "center")]
    pub anchor: Property<Vec2>,
    /// Position in pixels in the parent's (otherwise the composition's) coordinates.
    #[serde(default = "origin")]
    pub position: Property<Vec2>,
    #[serde(default = "unit_scale")]
    pub scale: Property<Vec2>,
    /// Degrees, clockwise.
    #[serde(default = "zero")]
    pub rotation: Property<f64>,
}

pub(crate) fn center() -> Property<Vec2> {
    Property::Static(Vec2::splat(0.5))
}
pub(crate) fn origin() -> Property<Vec2> {
    Property::Static(Vec2::splat(0.0))
}
fn unit_scale() -> Property<Vec2> {
    Property::Static(Vec2::splat(1.0))
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            anchor: center(),
            position: origin(),
            scale: unit_scale(),
            rotation: zero(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    /// A precomp only: no picture of its own, its layers blend with what is under it (Figma's
    /// default for groups). Opacity below 1, effects or a mask make it Normal.
    PassThrough,
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Add,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    pub fn is_normal(&self) -> bool {
        *self == BlendMode::Normal
    }

    pub fn is_pass_through(&self) -> bool {
        *self == BlendMode::PassThrough
    }

    /// The modes in Figma's groups, as the editor's menu shows them (a divider between groups).
    pub const GROUPS: [&'static [BlendMode]; 6] = [
        &[BlendMode::PassThrough, BlendMode::Normal],
        &[BlendMode::Darken, BlendMode::Multiply, BlendMode::ColorBurn],
        &[
            BlendMode::Lighten,
            BlendMode::Screen,
            BlendMode::Add,
            BlendMode::ColorDodge,
        ],
        &[
            BlendMode::Overlay,
            BlendMode::SoftLight,
            BlendMode::HardLight,
        ],
        &[BlendMode::Difference, BlendMode::Exclusion],
        &[
            BlendMode::Hue,
            BlendMode::Saturation,
            BlendMode::Color,
            BlendMode::Luminosity,
        ],
    ];
}

crate::names::named!(all BlendMode {
    PassThrough => "pass_through", "Pass through", "precomps only: its layers blend with what is under it";
    Normal => "normal", "Normal", "";
    Darken => "darken", "Darken", "";
    Multiply => "multiply", "Multiply", "";
    ColorBurn => "color_burn", "Color burn", "";
    Lighten => "lighten", "Lighten", "";
    Screen => "screen", "Screen", "";
    Add => "add", "Plus lighter", "";
    ColorDodge => "color_dodge", "Color dodge", "";
    Overlay => "overlay", "Overlay", "";
    SoftLight => "soft_light", "Soft light", "";
    HardLight => "hard_light", "Hard light", "";
    Difference => "difference", "Difference", "";
    Exclusion => "exclusion", "Exclusion", "";
    Hue => "hue", "Hue", "";
    Saturation => "saturation", "Saturation", "";
    Color => "color", "Color", "";
    Luminosity => "luminosity", "Luminosity", "";
});

/// How a mask layer decides what shows of the layers it masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskKind {
    /// Where the mask has color, by how opaque it is (its opacity and effects count: a
    /// blurred mask gives a soft edge).
    Alpha,
    /// Inside the mask's outline, whatever its fill (shapes, images, precomps; other
    /// layers fall back to their alpha at full opacity).
    Vector,
    /// By how bright the mask is: white shows, black hides.
    Luminance,
}

crate::names::named!(all MaskKind {
    Alpha => "alpha", "Alpha", "by the mask's opacity (its own opacity and effects count)";
    Vector => "vector", "Vector", "inside the mask's outline whatever its fill";
    Luminance => "luminance", "Luminance", "white shows, black hides";
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub color: Property<Color>,
    pub width: Property<f64>,
}

/// A text field read from a string, or from a number or a yes/no as written.
fn text_of<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    use serde::de::Error;
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => Ok(s),
        serde_json::Value::Number(n) => Ok(n.to_string()),
        serde_json::Value::Bool(b) => Ok(b.to_string()),
        other => Err(D::Error::custom(format!(
            "text must be a string (or a number), not {other}"
        ))),
    }
}

/// Text layer. Fills and strokes use the same paints as shapes (solid color or gradient;
/// gradient positions are relative to the text's content box). `fills` may be empty
/// (outline-only text). The legacy single color (`"color": "#fff"`) is read into `fills[0]`, and
/// the `color` path is redirected there when editing (`shapes::alias_read` / `alias_write`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "TextLayerRepr", into = "TextLayerOut")]
pub struct TextLayer {
    pub text: String,
    pub font: FontSpec,
    pub size: Property<f64>,
    /// Fills, drawn bottom to top.
    pub fills: Vec<Paint>,
    /// Stroke paints, drawn bottom to top; weight and alignment live in `stroke`.
    pub strokes: Vec<Paint>,
    pub stroke: TextStroke,
    pub align: TextAlign,
    /// Line height as a multiple of the font size.
    #[serde(default = "line_height")]
    pub line_height: f64,
    /// Letter spacing in pixels.
    #[serde(default = "zero")]
    pub letter_spacing: Property<f64>,
    /// Line wrap width. If absent, lines break only at `\n`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<f64>,
    /// Per-letter / per-word / per-line animations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub animators: Vec<crate::text_anim::TextAnimator>,
    /// Parts of the text with their own look (a highlighted word, a bold number). Later spans
    /// win where they overlap.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<TextSpan>,
    /// A line under or through the text, in the text's own paint.
    pub decoration: TextDecoration,
    /// Shows the text in capitals, small letters or with each word capitalized; `text`
    /// itself stays as written.
    pub case: TextCase,
    /// Every digit as wide as the others (the font's `tnum` feature), so a counter, a clock
    /// or a column of figures does not shift as its numbers change.
    pub tabular_numbers: bool,
    /// Bends the text along an arc: the degrees of a circle one line spans. Positive arches
    /// the text up (its ends lower than its middle), negative bends it down; 360 closes it
    /// into a circle. 0 is straight. Within -360..360.
    #[serde(default = "zero")]
    pub curve: Property<f64>,
    /// Lays the text along a shape's outline instead of a straight line (not with `curve`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<TextPath>,
}

/// The line a text runs along: a shape in the layer's own coordinates, as a shape layer has
/// it. The first line's baseline lies on the outline, the other lines below it; a text longer
/// than an open outline runs on past its ends in a straight line. An ellipse is only its arc
/// (`start`..`end`, clockwise from the right); the other shapes their whole outline, starting
/// where they start (a rectangle at its top left corner, a polygon at its top).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextPath {
    pub shape: crate::shapes::Shape,
    /// Moves the text along the outline, as a part of its length (0.25: a quarter of the way;
    /// around a closed outline it comes back round). Where it starts from is the text's
    /// alignment: left at the outline's start, center in its middle, right at its end.
    #[serde(default = "zero")]
    pub offset: Property<f64>,
    /// Runs the text the other way along the outline, on its other side (inside a circle
    /// instead of outside).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip: bool,
}

/// The largest bend of a text, in degrees: a full circle.
pub const TEXT_CURVE_MAX: f64 = 360.0;

/// A line drawn with the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextDecoration {
    #[default]
    None,
    Underline,
    Strikethrough,
}

crate::names::named!(all TextDecoration {
    None => "none", "None", "";
    Underline => "underline", "Underline", "";
    Strikethrough => "strikethrough", "Strikethrough", "";
});

/// How the letters of a text are shown, whatever case they were typed in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextCase {
    #[default]
    None,
    Upper,
    Lower,
    /// The first letter of each word in capitals.
    Title,
}

crate::names::named!(all TextCase {
    None => "none", "As typed", "";
    Upper => "upper", "Uppercase", "";
    Lower => "lower", "Lowercase", "";
    Title => "title", "Title case", "";
});

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// A part of a text layer's text that looks different from the rest. The part is found by
/// its content, not by position, so it keeps working when the text is edited or filled in
/// from a variable; if the text no longer contains it, the span does nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TextSpan {
    /// The text to restyle, matched exactly (case-sensitive).
    #[serde(rename = "match")]
    pub pattern: String,
    /// Which occurrence (0 = first). Absent: every occurrence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<usize>,
    /// Replaces the layer's fills for this part: a color, or bound to a variable or a brand
    /// color ({"var": "brand.accent"}), so a highlighted word follows the brand. A plain hex,
    /// as files before it hold, reads as the color itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Property<Color>>,
    /// 100..900
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// Size as a multiple of the layer's size (1.5 = half again as large).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// A line under or through this part, whatever the layer has (`none` takes the
    /// layer's line away here).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoration: Option<TextDecoration>,
    /// The case this part is shown in, whatever the layer's is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case: Option<TextCase>,
}

impl TextSpan {
    /// Does it change nothing (no look set at all)? Such a span is not kept.
    pub fn is_plain(&self) -> bool {
        self.color.is_none()
            && self.weight.is_none()
            && self.italic.is_none()
            && self.family.is_none()
            && self.scale.is_none()
            && self.decoration.is_none()
            && self.case.is_none()
    }

    /// Byte ranges of `text` this span applies to.
    pub fn ranges(&self, text: &str) -> Vec<std::ops::Range<usize>> {
        if self.pattern.is_empty() {
            return Vec::new();
        }
        text.match_indices(&self.pattern)
            .enumerate()
            .filter(|(n, _)| self.occurrence.is_none_or(|o| o == *n))
            .map(|(_, (start, found))| start..start + found.len())
            .collect()
    }

    /// How many times the text contains the match (whatever `occurrence` says).
    pub fn occurrences(&self, text: &str) -> usize {
        if self.pattern.is_empty() {
            0
        } else {
            text.match_indices(&self.pattern).count()
        }
    }

    fn has_style(&self) -> bool {
        !self.is_plain()
    }
}

/// Text outline. Defaults: outside (the fill is not thinned), round joins (miter makes spikes on
/// glyph corners and is not offered for text; a `miter` value is drawn round).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStroke {
    pub width: Property<f64>,
    #[serde(skip_serializing_if = "is_outside")]
    pub align: StrokeAlign,
    #[serde(skip_serializing_if = "is_round")]
    pub join: StrokeJoin,
}

impl Default for TextStroke {
    fn default() -> Self {
        Self {
            width: Property::Static(2.0),
            align: StrokeAlign::Outside,
            join: StrokeJoin::Round,
        }
    }
}

fn is_outside(a: &StrokeAlign) -> bool {
    *a == StrokeAlign::Outside
}
fn is_round(j: &StrokeJoin) -> bool {
    *j == StrokeJoin::Round
}

impl TextLayer {
    /// The text as it is drawn: `text` in the layer's `case`. Every character keeps its
    /// place and its length in bytes (a letter whose other case is longer or shorter, like
    /// "ß", stays as it is), so positions in `text` (styled parts, animation units, the
    /// cursor on the canvas) mean the same in both.
    pub fn shown_text(&self) -> std::borrow::Cow<'_, str> {
        let styled = self.spans.iter().any(|s| s.case.is_some());
        if self.case == TextCase::None && !styled {
            return std::borrow::Cow::Borrowed(&self.text);
        }
        // The case of each byte: the layer's, or that of the last styled part over it.
        let mut cases = vec![self.case; self.text.len()];
        for span in &self.spans {
            if let Some(case) = span.case {
                for range in span.ranges(&self.text) {
                    cases[range].fill(case);
                }
            }
        }
        let same_size = |from: char, to: Option<char>, more: bool| match to {
            Some(to) if !more && to.len_utf8() == from.len_utf8() => to,
            _ => from,
        };
        // A text layer has no language: Unicode's upper case (an `i` stays `I`, as `İ`
        // would not keep its place either).
        let upper = |c: char| {
            let mut u = crate::naming::upper(c, None);
            same_size(c, u.next(), u.next().is_some())
        };
        let lower = |c: char| {
            let mut l = c.to_lowercase();
            same_size(c, l.next(), l.next().is_some())
        };
        let mut word_start = true;
        let shown: String = self
            .text
            .char_indices()
            .map(|(at, c)| {
                let first = word_start;
                word_start = !c.is_alphanumeric() && c != '\'' && c != '’';
                match cases[at] {
                    TextCase::Upper => upper(c),
                    TextCase::Lower => lower(c),
                    TextCase::Title if first => upper(c),
                    _ => c,
                }
            })
            .collect();
        std::borrow::Cow::Owned(shown)
    }

    /// Yields each animatable paint / stroke property with its `set_layer_value` path
    /// (`fills.0.color`, `strokes.0.stops.1.color`, `stroke.width`, ...).
    pub fn visit_paints(&self, f: &mut dyn FnMut(String, crate::shapes::PropRef)) {
        for (list, name) in [(&self.fills, "fills"), (&self.strokes, "strokes")] {
            for (i, p) in list.iter().enumerate() {
                crate::shapes::visit_paint(p, &format!("{name}.{i}"), f);
            }
        }
        if !self.strokes.is_empty() {
            f(
                "stroke.width".into(),
                crate::shapes::PropRef::F64(&self.stroke.width),
            );
        }
    }

    /// The first solid fill's color (white if there is none): for places that need a single
    /// color, such as thumbnails and captions converted from text.
    pub fn primary_color(&self) -> Property<Color> {
        self.fills
            .iter()
            .find_map(|p| match &p.kind {
                PaintKind::Solid { color } => Some(color.clone()),
                _ => None,
            })
            .unwrap_or(Property::Static(Color::WHITE))
    }
}

/// Reading form: also accepts the legacy `color`; without `fills` and `color` the text is white.
#[derive(Deserialize)]
struct TextLayerRepr {
    /// A number or a yes/no is taken as its text ("40" for a bar's value): scripts and
    /// agents often write the value itself.
    #[serde(deserialize_with = "text_of")]
    text: String,
    #[serde(default)]
    font: FontSpec,
    size: Property<f64>,
    #[serde(default)]
    fills: Option<Vec<Paint>>,
    #[serde(default)]
    strokes: Vec<Paint>,
    #[serde(default)]
    stroke: TextStroke,
    /// Legacy format: a single fill color.
    #[serde(default)]
    color: Option<Property<Color>>,
    #[serde(default)]
    align: TextAlign,
    #[serde(default = "line_height")]
    line_height: f64,
    #[serde(default = "zero")]
    letter_spacing: Property<f64>,
    #[serde(default)]
    max_width: Option<f64>,
    #[serde(default)]
    animators: Vec<crate::text_anim::TextAnimator>,
    #[serde(default)]
    spans: Vec<TextSpan>,
    #[serde(default)]
    decoration: TextDecoration,
    #[serde(default)]
    case: TextCase,
    #[serde(default)]
    tabular_numbers: bool,
    #[serde(default = "zero")]
    curve: Property<f64>,
    #[serde(default)]
    path: Option<TextPath>,
}

impl From<TextLayerRepr> for TextLayer {
    fn from(r: TextLayerRepr) -> Self {
        let mut fills = r.fills.unwrap_or_default();
        match r.color {
            Some(c) => match fills.first_mut() {
                Some(Paint {
                    kind: PaintKind::Solid { color },
                    ..
                }) => *color = c,
                _ => fills.insert(0, Paint::from_color(c)),
            },
            // Neither `fills` nor `color`: white text (the old default).
            None if fills.is_empty() && r.strokes.is_empty() => {
                fills.push(Paint::solid(Color::WHITE));
            }
            None => {}
        }
        Self {
            text: r.text,
            font: r.font,
            size: r.size,
            fills,
            strokes: r.strokes,
            stroke: r.stroke,
            align: r.align,
            line_height: r.line_height,
            letter_spacing: r.letter_spacing,
            // No width at all is written as none: a text cannot wrap at zero.
            max_width: r.max_width.filter(|w| *w > 0.0),
            animators: r.animators,
            spans: r.spans,
            decoration: r.decoration,
            case: r.case,
            tabular_numbers: r.tabular_numbers,
            curve: r.curve,
            path: r.path,
        }
    }
}

/// Writing form: `fills` is always written (an empty list means no fill); `stroke` is written
/// only with stroke paints, and then in full, so paths like `stroke.width` can be edited.
#[derive(Serialize)]
struct TextLayerOut {
    text: String,
    font: FontSpec,
    size: Property<f64>,
    fills: Vec<Paint>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    strokes: Vec<Paint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stroke: Option<TextStrokeOut>,
    align: TextAlign,
    line_height: f64,
    letter_spacing: Property<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_width: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    animators: Vec<crate::text_anim::TextAnimator>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    spans: Vec<TextSpan>,
    #[serde(skip_serializing_if = "is_default")]
    decoration: TextDecoration,
    #[serde(skip_serializing_if = "is_default")]
    case: TextCase,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    tabular_numbers: bool,
    /// Written only when the text is bent (or the bend is animated).
    #[serde(skip_serializing_if = "is_zero")]
    curve: Property<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<TextPath>,
}

fn is_zero(p: &Property<f64>) -> bool {
    matches!(p, Property::Static(v) if *v == 0.0)
}

#[derive(Serialize)]
struct TextStrokeOut {
    width: Property<f64>,
    align: StrokeAlign,
    join: StrokeJoin,
}

impl From<TextLayer> for TextLayerOut {
    fn from(t: TextLayer) -> Self {
        let stroke = (!t.strokes.is_empty()).then_some(TextStrokeOut {
            width: t.stroke.width,
            align: t.stroke.align,
            join: t.stroke.join,
        });
        Self {
            text: t.text,
            font: t.font,
            size: t.size,
            fills: t.fills,
            strokes: t.strokes,
            stroke,
            align: t.align,
            line_height: t.line_height,
            letter_spacing: t.letter_spacing,
            max_width: t.max_width,
            animators: t.animators,
            spans: t.spans,
            decoration: t.decoration,
            case: t.case,
            tabular_numbers: t.tabular_numbers,
            curve: t.curve,
            path: t.path,
        }
    }
}
fn line_height() -> f64 {
    1.2
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "FontSpecRepr", into = "FontSpecOut")]
pub struct FontSpec {
    /// Use a brand font: `family` and `italic` come from the brand kit, and so does
    /// `weight` unless `own_weight` is set.
    pub brand: Option<String>,
    pub family: String,
    /// 100..900
    pub weight: f32,
    pub italic: bool,
    /// With a brand font: `weight` is the layer's own, not the brand's
    /// (`{"brand": "heading", "weight": 600}`).
    pub own_weight: bool,
}

/// Reading form. With `brand`, a `weight` given without a `family` is the layer's own
/// weight. (Documents written before that could be said carry the default family and weight
/// next to `brand`; those mean nothing and are read as the brand's.)
#[derive(Deserialize)]
struct FontSpecRepr {
    #[serde(default)]
    brand: Option<String>,
    #[serde(default)]
    family: Option<String>,
    #[serde(default)]
    weight: Option<f32>,
    #[serde(default)]
    italic: bool,
}

impl From<FontSpecRepr> for FontSpec {
    fn from(r: FontSpecRepr) -> Self {
        Self {
            own_weight: r.brand.is_some() && r.weight.is_some() && r.family.is_none(),
            brand: r.brand,
            family: r.family.unwrap_or_else(default_family),
            weight: r.weight.unwrap_or_else(default_weight),
            italic: r.italic,
        }
    }
}

/// Writing form: a brand font is written as its role (and the layer's own weight, if it
/// has one); anything else as family, weight and italic.
#[derive(Serialize)]
struct FontSpecOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    brand: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    weight: Option<f32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    italic: bool,
}

impl From<FontSpec> for FontSpecOut {
    fn from(f: FontSpec) -> Self {
        if f.brand.is_some() {
            Self {
                brand: f.brand,
                family: None,
                weight: f.own_weight.then_some(f.weight),
                italic: false,
            }
        } else {
            Self {
                brand: None,
                family: Some(f.family),
                weight: Some(f.weight),
                italic: f.italic,
            }
        }
    }
}

fn default_family() -> String {
    "Helvetica Neue".into()
}
fn default_weight() -> f32 {
    400.0
}

impl Default for FontSpec {
    fn default() -> Self {
        Self {
            brand: None,
            family: default_family(),
            weight: default_weight(),
            italic: false,
            own_weight: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

crate::names::named!(all TextAlign {
    Left => "left", "Left", "";
    Center => "center", "Center", "";
    Right => "right", "Right", "";
});

// ---------------------------------------------------------------------------
// Access helpers
// ---------------------------------------------------------------------------

impl Project {
    /// An empty project called `name` in `formats` (the first is the main one): one
    /// composition, `"main"`, `duration` long.
    pub fn new(name: impl Into<String>, formats: Vec<Format>, duration: Time) -> Project {
        Project {
            schema_version: SCHEMA_VERSION,
            name: name.into(),
            formats,
            variables: Vec::new(),
            brand: Brand::default(),
            assets: Vec::new(),
            generators: Vec::new(),
            references: Vec::new(),
            compositions: vec![Composition {
                id: "main".into(),
                name: "Main".into(),
                duration,
                background: default_background(),
                layers: Vec::new(),
                markers: Vec::new(),
                scenes: Vec::new(),
                component: None,
                seamless_loop: false,
                motion_cues: Vec::new(),
                component_values: None,
                draw_nested_background: false,
            }],
            main: "main".into(),
            storyboard: String::new(),
        }
    }

    pub fn composition(&self, id: &CompId) -> Option<&Composition> {
        self.compositions.iter().find(|c| &c.id == id)
    }

    pub fn composition_mut(&mut self, id: &CompId) -> Option<&mut Composition> {
        self.compositions.iter_mut().find(|c| &c.id == id)
    }

    pub fn main_composition(&self) -> Option<&Composition> {
        self.composition(&self.main)
    }

    /// The composition `id`, or the main one without an id; an error names the one missing.
    pub fn composition_or_main(&self, id: Option<&CompId>) -> Result<&Composition, String> {
        let id = id.unwrap_or(&self.main);
        self.composition(id)
            .ok_or_else(|| format!("composition not found: {id}"))
    }

    pub fn asset(&self, id: &AssetId) -> Option<&Asset> {
        self.assets.iter().find(|a| &a.id == id)
    }

    /// Everything that uses asset `id`: the layers that show or play it (for a font, the
    /// text and captions layers in its family), the compositions with it as their
    /// background, and the references to it. An asset none of them holds
    /// ([`AssetUse::holds`]) can be removed.
    pub fn asset_users(&self, id: &AssetId) -> Vec<AssetUse> {
        let font = self
            .asset(id)
            .filter(|a| a.kind == AssetKind::Font)
            .map(|a| a.name.as_str());
        let in_family = |family: &str| font.is_some_and(|f| family.eq_ignore_ascii_case(f));
        let mut out = Vec::new();
        for comp in &self.compositions {
            if comp
                .background
                .media
                .as_ref()
                .is_some_and(|m| &m.asset == id)
            {
                out.push(AssetUse::Background(comp.id.clone()));
            }
            for l in &comp.layers {
                let (comp, layer) = (comp.id.clone(), l.id.clone());
                match &l.kind {
                    LayerKind::Image(i) if &i.asset == id => {
                        out.push(AssetUse::Layer(comp, layer));
                    }
                    LayerKind::Text(t) if in_family(&t.font.family) => {
                        out.push(AssetUse::Font(comp, layer));
                    }
                    LayerKind::Captions(c) if in_family(&c.font.family) => {
                        out.push(AssetUse::Font(comp, layer));
                    }
                    _ if l.clip().is_some_and(|c| c.asset == id) => {
                        out.push(AssetUse::Layer(comp, layer));
                    }
                    _ => {}
                }
            }
        }
        out.extend(
            self.references
                .iter()
                .filter(|r| &r.asset == id)
                .map(|r| AssetUse::Reference(r.id.clone())),
        );
        out
    }

    pub fn format(&self, id: &FormatId) -> Option<&Format> {
        self.formats.iter().find(|f| &f.id == id)
    }

    /// Finds the layer and the composition containing it.
    pub fn find_layer(&self, id: &LayerId) -> Option<(&Composition, usize)> {
        self.compositions
            .iter()
            .find_map(|c| c.layers.iter().position(|l| &l.id == id).map(|i| (c, i)))
    }

    /// A layer id no layer of the project has: `base`, else `base-2`, `base-3`, …
    pub fn unique_layer_id(&self, base: &str) -> String {
        crate::naming::unique_id(base, |id| self.find_layer(&id.into()).is_some())
    }

    pub fn find_layer_mut(&mut self, id: &LayerId) -> Option<&mut Layer> {
        self.compositions
            .iter_mut()
            .find_map(|c| c.layers.iter_mut().find(|l| &l.id == id))
    }

    /// The document with the format's overrides applied and its bindings resolved, brand
    /// bindings reading the project's own kit over `inherited` (its workspace's design system,
    /// [`Brand::empty`] outside a workspace). Overrides that can't be applied (e.g. belonging to
    /// a deleted layer) are skipped and returned with explanations in the second value.
    pub fn for_format(&self, id: &FormatId, inherited: &Brand) -> (Project, Vec<String>) {
        let (mut out, mut skipped) = self.apply_overrides(id);
        let short = self.format(id).map(|f| f64::from(f.width.min(f.height)));
        skipped.extend(out.resolve_bindings_at(inherited, short));
        (out, skipped)
    }

    /// Applies only the format's overrides (bindings are not resolved).
    pub fn apply_overrides(&self, id: &FormatId) -> (Project, Vec<String>) {
        let mut out = self.clone();
        let mut skipped = Vec::new();
        if let Some(format) = self.format(id) {
            for o in &format.overrides {
                let cmd = crate::command::Command::SetLayerValue {
                    layer: o.layer.clone(),
                    path: o.path.clone(),
                    value: o.value.clone(),
                };
                if let Err(e) = crate::command::apply(&mut out, cmd) {
                    skipped.push(format!("{} / {}.{}: {e}", format.id, o.layer, o.path));
                }
            }
        }
        (out, skipped)
    }

    /// The brand kit the project uses: its own colors and fonts over `inherited`, its
    /// workspace's design system ([`Brand::over`]).
    pub fn effective_brand(&self, inherited: &Brand) -> Brand {
        self.brand.over(inherited)
    }

    /// The value of a variable or brand color (`brand.<id>`), brand colors read from the
    /// project's own kit over `inherited`.
    pub fn lookup_var(&self, id: &str, inherited: &Brand) -> Option<VarValue> {
        let short = self
            .formats
            .first()
            .map_or(TYPE_SIZE_BASE, |f| f64::from(f.width.min(f.height)));
        lookup(&self.variables, &self.effective_brand(inherited), id, short)
    }

    /// Converts `{"var": ...}` bindings, `{{id}}` placeholders in texts, and brand fonts to
    /// static values. Returns the unresolvable ones with explanations.
    pub fn resolve_bindings(&mut self, inherited: &Brand) -> Vec<String> {
        self.resolve_bindings_at(inherited, None)
    }

    /// [`Project::resolve_bindings`] for a format whose shorter side is `short` (the main
    /// format's when `None`): brand type sizes scale with it.
    pub fn resolve_bindings_at(&mut self, inherited: &Brand, short: Option<f64>) -> Vec<String> {
        if self.variables.is_empty()
            && self.brand.is_empty()
            && inherited.is_empty()
            && !self.has_bindings()
        {
            return Vec::new();
        }
        let mut problems = Vec::new();
        let short = short.unwrap_or_else(|| {
            self.formats
                .first()
                .map_or(TYPE_SIZE_BASE, |f| f64::from(f.width.min(f.height)))
        });
        let lookup = Lookup {
            variables: self.variables.clone(),
            brand: self.effective_brand(inherited),
            short,
        };
        for comp in &mut self.compositions {
            // Background: the fill color and gradient stops can be bound.
            if let Ok(mut json) = serde_json::to_value(&comp.background) {
                let bp = format!("{}.background", comp.id);
                resolve_json(&mut json, &lookup, &bp, "", &mut problems);
                match serde_json::from_value(json) {
                    Ok(b) => comp.background = b,
                    Err(e) => problems.push(format!("{bp}: binding result is invalid: {e}")),
                }
            }
            for layer in &mut comp.layers {
                let Ok(mut json) = serde_json::to_value(&*layer) else {
                    continue;
                };
                let lp = format!("{}.{}", comp.id, layer.id);
                resolve_json(&mut json, &lookup, &lp, "", &mut problems);
                match serde_json::from_value::<Layer>(json) {
                    Ok(mut l) => {
                        l.normalize();
                        *layer = l;
                    }
                    Err(e) => problems.push(format!("{lp}: binding result is invalid: {e}")),
                }
            }
        }
        problems
    }

    fn has_bindings(&self) -> bool {
        serde_json::to_string(&self.compositions)
            .map(|s| s.contains("\"var\":") || s.contains("{{") || s.contains("\"brand\":"))
            .unwrap_or(false)
    }

    /// Sorts the keyframes of all animated properties.
    pub fn normalize(&mut self) {
        for comp in &mut self.compositions {
            comp.background.normalize();
            comp.scenes.sort_by_key(|s| s.start);
            for layer in &mut comp.layers {
                layer.normalize();
            }
        }
    }
}

impl Composition {
    pub fn layer(&self, id: &LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| &l.id == id)
    }
}

impl Layer {
    pub fn new(name: impl Into<String>, kind: LayerKind) -> Self {
        Self {
            id: LayerId::generate(),
            name: name.into(),
            kind,
            parent: None,
            start: Time::ZERO,
            duration: None,
            transform: Transform::default(),
            opacity: one(),
            blend: BlendMode::Normal,
            mask: None,
            hidden: false,
            layout: None,
            effects: Vec::new(),
            expressions: Vec::new(),
            motion_blur: None,
            transition_in: None,
            transition_out: None,
        }
    }

    /// Whether `local` (time from the layer's start) is within the layer's own span. Without
    /// a duration the layer lasts to the composition's end, which is not known here: true.
    pub fn covers(&self, local: Time) -> bool {
        local >= Time::ZERO && self.duration.is_none_or(|d| local < d)
    }

    pub fn is_active(&self, t: Time, comp_duration: Time) -> bool {
        !self.hidden && t >= self.start && t < self.end(comp_duration)
    }

    /// Where the layer ends on the timeline of its composition (`comp_duration` long): after
    /// its duration, or at the composition's end when it has none. Not cut at the
    /// composition's end.
    pub fn end(&self, comp_duration: Time) -> Time {
        self.duration.map_or(comp_duration, |d| self.start + d)
    }

    /// Where the layer ends when it has a duration of its own (`None`: it lasts to the end
    /// of its composition, whatever that is).
    pub fn fixed_end(&self) -> Option<Time> {
        self.duration.map(|d| self.start + d)
    }

    /// How long the layer lasts from its start: its duration, or up to the composition's end.
    pub fn length(&self, comp_duration: Time) -> Time {
        self.end(comp_duration) - self.start
    }

    /// The part of the composition the layer is on: its start, and its end cut at the
    /// composition's end. (A layer that starts after the composition ends has an end before
    /// its start.)
    pub fn visible_span(&self, comp_duration: Time) -> (Time, Time) {
        (self.start, self.end(comp_duration).min(comp_duration))
    }

    pub fn normalize(&mut self) {
        let tr = &mut self.transform;
        tr.anchor.normalize();
        tr.position.normalize();
        tr.scale.normalize();
        tr.rotation.normalize();
        self.opacity.normalize();
        for e in &mut self.effects {
            e.kind.normalize();
        }
        match &mut self.kind {
            LayerKind::Null => {}
            LayerKind::Shape(s) => s.normalize(),
            LayerKind::Text(t) => {
                t.size.normalize();
                for p in t.fills.iter_mut().chain(t.strokes.iter_mut()) {
                    p.normalize();
                }
                t.stroke.width.normalize();
                t.letter_spacing.normalize();
                t.curve.normalize();
                if let Some(p) = &mut t.path {
                    p.shape.normalize();
                    p.offset.normalize();
                }
            }
            LayerKind::Precomp(_) | LayerKind::Image(_) => {}
            LayerKind::Video(v) => v.volume.normalize(),
            LayerKind::Audio(a) => a.volume.normalize(),
            LayerKind::Particles(_) => {}
            LayerKind::Captions(c) => {
                c.size.normalize();
                c.color.normalize();
                c.highlight.normalize();
                if let Some(st) = &mut c.stroke {
                    st.color.normalize();
                    st.width.normalize();
                }
                c.words.sort_by_key(|w| w.t);
            }
        }
    }
}

/// What bindings read: the variables and the brand kit in effect.
struct Lookup {
    variables: Vec<Variable>,
    brand: Brand,
    /// The shorter side of the format resolved for, which brand type sizes scale with.
    short: f64,
}

/// The value of variable `id`, or of brand color `brand.<id>` in `brand`.
fn lookup(variables: &[Variable], brand: &Brand, id: &str, short: f64) -> Option<VarValue> {
    match VarRef::parse(id) {
        // A type role's size, scaled to the format: `brand.heading.size`.
        VarRef::Brand(c) if c.ends_with(BRAND_SIZE_SUFFIX) && brand.color(c).is_none() => {
            let role = c.strip_suffix(BRAND_SIZE_SUFFIX)?;
            let size = brand.font(role)?.size?;
            Some(VarValue::Number((size * short / TYPE_SIZE_BASE).round()))
        }
        VarRef::Brand(c) => brand.color(c).map(|b| VarValue::Color(b.value)),
        VarRef::Variable(id) => variables
            .iter()
            .find(|v| v.id == id)
            .map(|v| v.value.clone()),
    }
}

impl Lookup {
    fn var(&self, id: &str) -> Option<VarValue> {
        lookup(&self.variables, &self.brand, id, self.short)
    }
}

/// Why binding `id` finds nothing, and what can be bound: a type role without a size says
/// so and how to give it one; otherwise the names there are.
fn missing_binding(p: &Lookup, id: &str) -> String {
    if let VarRef::Brand(c) = VarRef::parse(id)
        && let Some(role) = c.strip_suffix(BRAND_SIZE_SUFFIX)
        && p.brand.font(role).is_some()
    {
        return format!(
            "the brand type role '{role}' has no size, so '{id}' is not set: give the role a size (the design system or the brand kit), or the layer a size of its own"
        );
    }
    let mut names: Vec<String> = p.variables.iter().map(|v| v.id.clone()).collect();
    names.extend(p.brand.colors.iter().map(|c| format!("brand.{}", c.id)));
    names.extend(
        p.brand
            .fonts
            .iter()
            .filter(|f| f.size.is_some())
            .map(|f| format!("brand.{}{BRAND_SIZE_SUFFIX}", f.id)),
    );
    if names.is_empty() {
        format!("no variable, brand color or brand type size named '{id}' (the project has none)")
    } else {
        format!(
            "no variable, brand color or brand type size named '{id}'. Options: {}",
            names.join(", ")
        )
    }
}

/// Resolves bindings in the JSON tree (helper for `resolve_bindings`).
fn resolve_json(
    v: &mut serde_json::Value,
    p: &Lookup,
    lp: &str,
    path: &str,
    problems: &mut Vec<String>,
) {
    use serde_json::Value;
    match v {
        Value::Object(map) => {
            // Property binding: {"var": "id"}
            if map.len() == 1
                && let Some(Value::String(id)) = map.get("var")
            {
                match p.var(id) {
                    Some(val) => *v = val.to_json(),
                    None => problems.push(format!("{lp}.{path}: {}", missing_binding(p, id))),
                }
                return;
            }
            // Brand font: "font": {"brand": "heading", ...}
            if path.ends_with("font")
                && let Some(Value::String(role)) = map.get("brand").cloned()
            {
                match p.brand.font(&role) {
                    Some(f) => {
                        map.insert("family".into(), Value::String(f.family.clone()));
                        // The layer's own weight, if it has one, stays.
                        map.entry("weight").or_insert(serde_json::json!(f.weight));
                        map.insert("italic".into(), Value::Bool(f.italic));
                        map.remove("brand");
                    }
                    None => problems.push(format!("{lp}.{path}: no brand font named '{role}'")),
                }
            }
            for (k, child) in map.iter_mut() {
                let child_path = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                resolve_json(child, p, lp, &child_path, problems);
            }
        }
        Value::Array(items) => {
            for item in items {
                resolve_json(item, p, lp, path, problems);
            }
        }
        Value::String(s) if path == "text" && s.contains("{{") => {
            *s = interpolate(s, p, &format!("{lp}.text"), problems);
        }
        _ => {}
    }
}

/// Replaces `{{id}}` placeholders with variable values.
fn interpolate(s: &str, p: &Lookup, at: &str, problems: &mut Vec<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let id = after[..end].trim();
        match p.var(id) {
            Some(v) => out.push_str(&v.as_text()),
            None => {
                problems.push(format!("{at}: no variable for '{{{{{id}}}}}'"));
                out.push_str(&rest[start..start + 2 + end + 2]);
            }
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// Where the problem is, e.g. `compositions[main].layers[title].transform.position`.
    pub path: String,
    pub message: String,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl Project {
    /// Effect parameters set outside the values they take. Not part of [`Project::validate`]:
    /// documents written before the ranges were known still load (the renderer clamps them);
    /// [`crate::Session::execute`] refuses an edit that adds one.
    pub fn effect_range_issues(&self) -> Vec<Issue> {
        let mut issues = Vec::new();
        for comp in &self.compositions {
            for l in &comp.layers {
                for (i, e) in l.effects.iter().enumerate() {
                    for (param, message) in e.kind.range_issues() {
                        issues.push(Issue {
                            path: format!(
                                "compositions[{}].layers[{}].effects[{i}].{param}",
                                comp.id, l.id
                            ),
                            message,
                        });
                    }
                }
            }
        }
        issues
    }

    /// Each spring easing that plays linearly ([`Easing::plays_linear`]): a document may hold
    /// one, an edit that adds one is refused (see `Session::check`).
    pub fn linear_spring_issues(&self) -> Vec<Issue> {
        let mut issues = Vec::new();
        let json = serde_json::to_value(self).expect("document is always serializable");
        linear_springs(&json, &mut String::new(), &mut issues);
        issues
    }

    /// Checks the document's consistency, brand bindings against the project's own kit over
    /// `inherited` (its workspace's design system). Empty list = valid.
    pub fn validate(&self, inherited: &Brand) -> Vec<Issue> {
        let mut issues = Vec::new();
        let mut issue = |path: String, message: String| issues.push(Issue { path, message });

        if self.schema_version != SCHEMA_VERSION {
            issue(
                "schema_version".into(),
                format!(
                    "supported version is {SCHEMA_VERSION}, document has {}",
                    self.schema_version
                ),
            );
        }
        if self.formats.is_empty() {
            issue("formats".into(), "at least one format is required".into());
        }
        if let Some(main) = self.main_format().filter(|f| !f.enabled) {
            issue(
                format!("formats[{}].enabled", main.id),
                "the main (first) format can't be turned off".into(),
            );
        }
        let mut format_ids = HashSet::new();
        for f in &self.formats {
            if !format_ids.insert(&f.id) {
                issue(format!("formats[{}]", f.id), "duplicate format ID".into());
            }
            for o in &f.overrides {
                if self.find_layer(&o.layer).is_none() {
                    continue;
                }
                let mut trial = self.clone();
                let cmd = crate::command::Command::SetLayerValue {
                    layer: o.layer.clone(),
                    path: o.path.clone(),
                    value: o.value.clone(),
                };
                if let Err(e) = crate::command::apply(&mut trial, cmd) {
                    issue(
                        format!("formats[{}].overrides[{}.{}]", f.id, o.layer, o.path),
                        e.to_string(),
                    );
                }
            }
            if f.overrides.iter().any(|o| o.path == "parent") {
                let effective = self.apply_overrides(&f.id).0;
                for comp in &effective.compositions {
                    for (layer, message) in parent_issues(comp) {
                        issue(
                            format!(
                                "formats[{}].compositions[{}].layers[{layer}].parent",
                                f.id, comp.id
                            ),
                            message,
                        );
                    }
                }
            }
            if f.width == 0 || f.height == 0 || f.width % 2 != 0 || f.height % 2 != 0 {
                issue(
                    format!("formats[{}]", f.id),
                    "width and height must be positive even numbers (required by H.264)".into(),
                );
            }
        }
        if self.composition(&self.main).is_none() {
            issue(
                "main".into(),
                format!("no composition named '{}'", self.main),
            );
        }

        // Assets: unique, safe paths; layers must point to an existing asset of the right type.
        let mut asset_ids = HashSet::new();
        for a in &self.assets {
            if !asset_ids.insert(&a.id) {
                issue(format!("assets[{}]", a.id), "duplicate asset ID".into());
            }
            if !a.path_is_safe() {
                issue(
                    format!("assets[{}].path", a.id),
                    "path must be relative to the project bundle and must not contain '..'".into(),
                );
            }
        }
        let mut reference_ids = HashSet::new();
        for reference in &self.references {
            let path = format!("references[{}]", reference.id);
            if reference.id.trim().is_empty() || !reference_ids.insert(&reference.id) {
                issue(
                    path.clone(),
                    "reference IDs must be nonempty and unique".into(),
                );
            }
            match self.asset(&reference.asset) {
                Some(asset) if asset.kind == AssetKind::Image => {
                    if reference.from != Time::ZERO || reference.to.is_some() {
                        issue(path, "a still image cannot have a time range".into());
                    }
                }
                Some(asset) if asset.kind == AssetKind::Video => {
                    if asset.duration.is_none_or(|duration| {
                        reference.from < Time::ZERO
                            || reference.to.unwrap_or(duration) <= reference.from
                            || reference.to.is_some_and(|to| to > duration)
                    }) {
                        issue(
                            path,
                            "video range must be inside the source and nonempty".into(),
                        );
                    }
                }
                _ => issue(
                    path,
                    "reference must point to an existing image or video asset".into(),
                ),
            }
        }
        for comp in &self.compositions {
            for l in &comp.layers {
                for (i, e) in l.effects.iter().enumerate() {
                    let at = format!("compositions[{}].layers[{}].effects[{i}]", comp.id, l.id);
                    if let (Some(a), Some(b)) = (e.start, e.end)
                        && a >= b
                    {
                        issue(at.clone(), "effect start must be before its end".into());
                    }
                }
                // Only a precomp has layers of its own to pass through.
                if l.blend.is_pass_through() && !matches!(l.kind, LayerKind::Precomp(_)) {
                    issue(
                        format!("compositions[{}].layers[{}].blend", comp.id, l.id),
                        format!(
                            "pass_through is for a precomp; a {} layer blends with a mode of its own (normal, multiply, screen, …)",
                            l.kind.id()
                        ),
                    );
                }
                let paints = match &l.kind {
                    LayerKind::Shape(s) => Some((&s.fills, &s.strokes)),
                    LayerKind::Text(t) => Some((&t.fills, &t.strokes)),
                    _ => None,
                };
                for (list, paints) in paints
                    .into_iter()
                    .flat_map(|(f, s)| [("fills", f), ("strokes", s)])
                {
                    for (i, p) in paints.iter().enumerate() {
                        if p.blend.is_pass_through() {
                            issue(
                                format!(
                                    "compositions[{}].layers[{}].{list}[{i}].blend",
                                    comp.id, l.id
                                ),
                                format!(
                                    "pass_through is for a precomp, not a {} (normal, multiply, screen, …)",
                                    if list == "fills" { "fill" } else { "stroke" }
                                ),
                            );
                        }
                    }
                }
                if let Some(c) = l.clip()
                    && !(c.pitch.is_finite() && (-12.0..=12.0).contains(&c.pitch))
                {
                    issue(
                        format!("compositions[{}].layers[{}].pitch", comp.id, l.id),
                        format!("pitch {} is not between -12 and 12 semitones", c.pitch),
                    );
                }
                let (id, want) = match &l.kind {
                    LayerKind::Image(i) => (&i.asset, AssetKind::Image),
                    LayerKind::Video(v) => (&v.asset, AssetKind::Video),
                    LayerKind::Audio(a) => {
                        // An audio layer can use an audio asset or a video with sound.
                        match self.asset(&a.asset) {
                            None => issue(
                                format!("compositions[{}].layers[{}]", comp.id, l.id),
                                format!("no asset named '{}'", a.asset),
                            ),
                            Some(asset) if !asset.has_sound() => issue(
                                format!("compositions[{}].layers[{}]", comp.id, l.id),
                                format!("asset '{}' has no audio", a.asset),
                            ),
                            _ => {}
                        }
                        continue;
                    }
                    _ => continue,
                };
                match self.asset(id) {
                    None => issue(
                        format!("compositions[{}].layers[{}]", comp.id, l.id),
                        format!("no asset named '{id}'"),
                    ),
                    Some(a) if a.kind != want => issue(
                        format!("compositions[{}].layers[{}]", comp.id, l.id),
                        format!(
                            "asset '{id}' is {:?}, but the layer expects {:?}",
                            a.kind, want
                        ),
                    ),
                    _ => {}
                }
            }
        }

        // Bindings must be resolvable.
        for problem in self.clone().resolve_bindings(inherited) {
            issue("bindings".into(), problem);
        }
        let mut var_ids = HashSet::new();
        for v in &self.variables {
            if !var_ids.insert(&v.id) || VarRef::is_brand(&v.id) {
                issue(
                    format!("variables[{}]", v.id),
                    "variable ID is duplicated or starts with 'brand.'".into(),
                );
            }
        }
        // Precomps: must point to an existing composition and must not form a cycle.
        let refs = |c: &Composition| -> Vec<CompId> {
            c.layers
                .iter()
                .filter_map(|l| match &l.kind {
                    LayerKind::Precomp(p) => Some(p.comp.clone()),
                    _ => None,
                })
                .collect()
        };
        for comp in &self.compositions {
            for r in refs(comp) {
                if self.composition(&r).is_none() {
                    issue(
                        format!("compositions[{}]", comp.id),
                        format!("precomp composition '{r}' does not exist"),
                    );
                }
            }
            // Depth-first cycle search
            let mut stack = vec![(comp.id.clone(), 0usize)];
            let mut steps = 0;
            while let Some((id, depth)) = stack.pop() {
                steps += 1;
                if depth > 0 && id == comp.id {
                    issue(
                        format!("compositions[{}]", comp.id),
                        "precomps form a cycle".into(),
                    );
                    break;
                }
                if depth > 32 || steps > 10_000 {
                    break;
                }
                if let Some(c) = self.composition(&id) {
                    stack.extend(refs(c).into_iter().map(|r| (r, depth + 1)));
                }
            }
        }

        let mut comp_ids = HashSet::new();
        let mut layer_ids = HashSet::new();
        for comp in &self.compositions {
            let cp = format!("compositions[{}]", comp.id);
            if !comp_ids.insert(&comp.id) {
                issue(cp.clone(), "duplicate composition ID".into());
            }
            if comp.duration <= Time::ZERO {
                issue(format!("{cp}.duration"), "duration must be positive".into());
            }
            let mut scene_names = HashSet::new();
            for s in &comp.scenes {
                if s.name.trim().is_empty() {
                    issue(format!("{cp}.scenes"), "a scene needs a name".into());
                } else if !scene_names.insert(s.name.as_str()) {
                    issue(
                        format!("{cp}.scenes"),
                        format!("two scenes are named '{}'", s.name),
                    );
                }
                if s.start < Time::ZERO {
                    issue(
                        format!("{cp}.scenes"),
                        format!("scene '{}' starts before 0", s.name),
                    );
                }
            }
            {
                let bp = format!("{cp}.background");
                let b = &comp.background;
                let mut probe = crate::shapes::ShapeLayer::filled(
                    crate::shapes::Shape::Rect {
                        size: Property::Static(crate::value::Vec2::splat(1.0)),
                        radius: Property::Static(0.0),
                        corners: None,
                        smoothing: Property::Static(0.0),
                    },
                    Color::BLACK,
                );
                probe.fills = vec![b.fill.clone()];
                probe.visit(&mut |path, p| {
                    if !path.starts_with("fills.") {
                        return;
                    }
                    let path = format!("{bp}.fill{}", &path["fills.0".len()..]);
                    check_prop(p, &path, &mut issue);
                });
                if let Some(m) = &b.media {
                    check_keyframes(&m.dim, &format!("{bp}.media.dim"), &mut issue);
                    check_keyframes(&m.volume, &format!("{bp}.media.volume"), &mut issue);
                    if !self.assets.iter().any(|a| a.id == m.asset) {
                        issue(
                            format!("{bp}.media.asset"),
                            format!("no asset named '{}'", m.asset),
                        );
                    }
                }
            }

            for (layer, message) in parent_issues(comp) {
                issue(format!("{cp}.layers[{layer}].parent"), message);
            }
            for layer in &comp.layers {
                let lp = format!("{cp}.layers[{}]", layer.id);
                if !layer_ids.insert(&layer.id) {
                    issue(
                        lp.clone(),
                        "duplicate layer ID (IDs must be unique across the project)".into(),
                    );
                }
                if let Some(d) = layer.duration
                    && d <= Time::ZERO
                {
                    issue(format!("{lp}.duration"), "duration must be positive".into());
                }
                if layer.mask.is_some() && !layer.is_drawn() {
                    issue(
                        format!("{lp}.mask"),
                        "an audio layer draws nothing, so it can't be a mask".into(),
                    );
                }
                for (i, e) in layer.expressions.iter().enumerate() {
                    let ep = format!("{lp}.expressions[{i}]");
                    if e.code.trim().is_empty() {
                        issue(format!("{ep}.code"), "expression is empty".into());
                    }
                    match crate::inspect::sample_layer_property(layer, &e.path, Time::ZERO) {
                        Ok(serde_json::Value::Number(_)) => {}
                        Ok(serde_json::Value::Array(a)) if a.len() == 2 => {}
                        Ok(_) => issue(
                            format!("{ep}.path"),
                            format!(
                                "'{}' is not a number or [x, y] property (expressions only work on these)",
                                e.path
                            ),
                        ),
                        Err(msg) => issue(format!("{ep}.path"), msg),
                    }
                    if layer.expressions[..i].iter().any(|o| o.path == e.path) {
                        issue(
                            format!("{ep}.path"),
                            format!("'{}' has more than one expression", e.path),
                        );
                    }
                }
                for (i, e) in layer.effects.iter().enumerate() {
                    let mut k = e.kind.clone();
                    for p in k.numbers_mut() {
                        check_keyframes(p, &format!("{lp}.effects[{i}]"), &mut issue);
                    }
                }
                layer.each_animated(&lp, &mut issue);
            }
        }
        issues
    }
}

/// Parent graphs are checked after all of a format's overrides have been applied too:
/// individually valid parent assignments can form a cycle together.
pub(crate) fn parent_issues(comp: &Composition) -> Vec<(LayerId, String)> {
    let parents: HashMap<&LayerId, Option<&LayerId>> = comp
        .layers
        .iter()
        .map(|l| (&l.id, l.parent.as_ref()))
        .collect();
    let mut issues = Vec::new();
    for layer in &comp.layers {
        let Some(parent) = &layer.parent else {
            continue;
        };
        if !parents.contains_key(parent) {
            issues.push((
                layer.id.clone(),
                format!("'{parent}' is not in this composition"),
            ));
            continue;
        }
        let mut seen = HashSet::from([&layer.id]);
        let mut current = Some(parent);
        while let Some(parent) = current {
            if !seen.insert(parent) {
                issues.push((layer.id.clone(), "parent chain forms a cycle".into()));
                break;
            }
            current = parents.get(parent).copied().flatten();
        }
    }
    issues
}

/// [`check_keyframes`] on a property a typed visitor hands over.
fn check_prop(p: crate::shapes::PropRef, path: &str, issue: &mut impl FnMut(String, String)) {
    match p {
        crate::shapes::PropRef::F64(p) => check_keyframes(p, path, issue),
        crate::shapes::PropRef::Vec2(p) => check_keyframes(p, path, issue),
        crate::shapes::PropRef::Color(p) => check_keyframes(p, path, issue),
    }
}

fn check_keyframes<T>(p: &Property<T>, path: &str, issue: &mut impl FnMut(String, String)) {
    if let Property::Animated { keyframes } = p {
        if keyframes.is_empty() {
            issue(
                path.into(),
                "an animated property must have at least one keyframe".into(),
            );
        }
        if keyframes.windows(2).any(|w| w[0].t > w[1].t) {
            issue(path.into(), "keyframes must be sorted by time".into());
        }
    }
}

impl Layer {
    fn each_animated(&self, lp: &str, issue: &mut impl FnMut(String, String)) {
        let tr = &self.transform;
        check_keyframes(&tr.anchor, &format!("{lp}.transform.anchor"), issue);
        check_keyframes(&tr.position, &format!("{lp}.transform.position"), issue);
        check_keyframes(&tr.scale, &format!("{lp}.transform.scale"), issue);
        check_keyframes(&tr.rotation, &format!("{lp}.transform.rotation"), issue);
        check_keyframes(&self.opacity, &format!("{lp}.opacity"), issue);
        for (name, tr) in [
            ("transition_in", &self.transition_in),
            ("transition_out", &self.transition_out),
        ] {
            if let Some(tr) = tr {
                let d = tr.duration.as_secs_f64();
                if !(d > 0.0 && d <= crate::transition::MAX_DURATION) {
                    issue(
                        format!("{lp}.{name}.duration"),
                        format!(
                            "must be more than 0 and at most {} seconds (0.3 to 0.8 is usual)",
                            crate::transition::MAX_DURATION
                        ),
                    );
                }
            }
        }
        if let Some(mb) = &self.motion_blur {
            if !(2..=32).contains(&mb.samples) {
                issue(
                    format!("{lp}.motion_blur.samples"),
                    "must be between 2 and 32".into(),
                );
            }
            if !(0.0..=720.0).contains(&mb.angle) {
                issue(
                    format!("{lp}.motion_blur.angle"),
                    "must be between 0 and 720 degrees (180 is natural)".into(),
                );
            }
        }
        match &self.kind {
            LayerKind::Null => {}
            LayerKind::Shape(s) => {
                s.visit(&mut |path, p| {
                    let path = format!("{lp}.{path}");
                    check_prop(p, &path, issue);
                });
                s.issues(lp, &mut |a, b| issue(a, b));
            }
            LayerKind::Text(t) => {
                if t.text.is_empty() {
                    issue(format!("{lp}.text"), "text is empty".into());
                }
                check_keyframes(&t.size, &format!("{lp}.size"), issue);
                t.visit_paints(&mut |path, prop| {
                    let path = format!("{lp}.{path}");
                    check_prop(prop, &path, issue);
                });
                crate::shapes::paint_issues(&t.fills, "fills", lp, &mut |a, b| issue(a, b));
                crate::shapes::paint_issues(&t.strokes, "strokes", lp, &mut |a, b| issue(a, b));
                check_keyframes(&t.letter_spacing, &format!("{lp}.letter_spacing"), issue);
                check_keyframes(&t.curve, &format!("{lp}.curve"), issue);
                let curves: Vec<f64> = match &t.curve {
                    Property::Static(v) => vec![*v],
                    Property::Animated { keyframes } => keyframes.iter().map(|k| k.v).collect(),
                    Property::Bound { .. } => Vec::new(),
                };
                if let Some(path) = &t.path {
                    let pp = format!("{lp}.path");
                    path.shape.visit(&format!("{pp}.shape"), &mut |path, prop| {
                        check_prop(prop, &path, issue)
                    });
                    path.shape
                        .issues(&format!("{pp}.shape"), &mut |a, b| issue(a, b));
                    check_keyframes(&path.offset, &format!("{pp}.offset"), issue);
                    if t.curve != Property::Static(0.0) {
                        issue(
                            format!("{lp}.curve"),
                            "a text on a path is not curved as well: set curve to 0 or remove the path".into(),
                        );
                    }
                }
                if curves
                    .iter()
                    .any(|v| v.is_nan() || v.abs() > TEXT_CURVE_MAX)
                {
                    issue(
                        format!("{lp}.curve"),
                        "curve must be -360..360 degrees (0: straight, 180: a half circle, 360: a full circle)".into(),
                    );
                }
                for (i, span) in t.spans.iter().enumerate() {
                    let sp = format!("{lp}.spans[{i}]");
                    if span.pattern.is_empty() {
                        issue(format!("{sp}.match"), "match is empty".into());
                    }
                    if !span.has_style() {
                        issue(
                            sp.clone(),
                            "set at least one of color, weight, italic, family, scale, decoration, case"
                                .into(),
                        );
                    }
                    if span.weight.is_some_and(|w| !(1.0..=1000.0).contains(&w)) {
                        issue(format!("{sp}.weight"), "weight must be 1..1000".into());
                    }
                    if span.scale.is_some_and(|s| !(s > 0.0 && s <= 20.0)) {
                        issue(
                            format!("{sp}.scale"),
                            "scale must be above 0 (up to 20)".into(),
                        );
                    }
                }
                for (i, a) in t.animators.iter().enumerate() {
                    if a.duration <= Time::ZERO {
                        issue(
                            format!("{lp}.animators[{i}].duration"),
                            "duration must be positive".into(),
                        );
                    }
                    if a.stagger < Time::ZERO || a.delay < Time::ZERO {
                        issue(
                            format!("{lp}.animators[{i}]"),
                            "delay and stagger cannot be negative".into(),
                        );
                    }
                }
            }
            LayerKind::Precomp(p) => {
                if !crate::SPEED.contains(p.speed) {
                    issue(
                        format!("{lp}.speed"),
                        format!("must be between 0 and {}", crate::SPEED.max),
                    );
                }
            }
            LayerKind::Image(_) => {}
            LayerKind::Video(VideoLayer {
                volume,
                fade_in,
                fade_out,
                speed,
                eq,
                compressor,
                reverb,
                ..
            })
            | LayerKind::Audio(AudioLayer {
                volume,
                fade_in,
                fade_out,
                speed,
                eq,
                compressor,
                reverb,
                ..
            }) => {
                if let Some(e) = eq
                    && [e.low, e.mid, e.high]
                        .iter()
                        .any(|g| !Eq::BAND.contains(*g))
                {
                    issue(
                        format!("{lp}.eq"),
                        format!(
                            "each band is between {} and {} dB",
                            Eq::BAND.min,
                            Eq::BAND.max
                        ),
                    );
                }
                if let Some(c) = compressor {
                    for (name, v, range) in [
                        ("threshold", c.threshold, Compressor::THRESHOLD),
                        ("ratio", c.ratio, Compressor::RATIO),
                        ("attack", c.attack, Compressor::ATTACK),
                        ("release", c.release, Compressor::RELEASE),
                        ("makeup", c.makeup, Compressor::MAKEUP),
                    ] {
                        if !range.contains(v) {
                            issue(
                                format!("{lp}.compressor.{name}"),
                                format!("must be between {} and {}", range.min, range.max),
                            );
                        }
                    }
                }
                if let Some(r) = reverb {
                    for (name, v) in [("mix", r.mix), ("size", r.size), ("damping", r.damping)] {
                        if !Reverb::AMOUNT.contains(v) {
                            issue(
                                format!("{lp}.reverb.{name}"),
                                format!(
                                    "must be between {} and {}",
                                    Reverb::AMOUNT.min,
                                    Reverb::AMOUNT.max
                                ),
                            );
                        }
                    }
                }
                check_keyframes(volume, &format!("{lp}.volume"), issue);
                check_keyframes(speed, &format!("{lp}.speed"), issue);
                if crate::speed::out_of_range(speed).is_some() {
                    issue(
                        format!("{lp}.speed"),
                        format!("must be between 0 and {}", crate::SPEED.max),
                    );
                }
                for (name, fade) in [("fade_in", fade_in), ("fade_out", fade_out)] {
                    if *fade < Time::ZERO {
                        issue(format!("{lp}.{name}"), "must not be negative".into());
                    }
                }
            }
            LayerKind::Particles(p) => {
                if !(p.rate >= 0.0 && p.rate <= 2000.0) {
                    issue(format!("{lp}.rate"), "must be between 0 and 2000".into());
                }
                if !(p.lifetime > 0.0 && p.lifetime <= 60.0) {
                    issue(format!("{lp}.lifetime"), "must be between 0 and 60s".into());
                }
                if p.burst > 5000 || p.max > 10000 {
                    issue(
                        lp.to_string(),
                        "burst can be at most 5000, max at most 10000".into(),
                    );
                }
            }
            LayerKind::Captions(c) => {
                if c.words.is_empty() && c.cues.is_empty() {
                    issue(
                        format!("{lp}.words"),
                        "captions have no words or cues".into(),
                    );
                }
                for (i, cue) in c.cues.iter().enumerate() {
                    if cue.d < Time::ZERO || cue.t < Time::ZERO {
                        issue(
                            format!("{lp}.cues[{i}]"),
                            "time and duration cannot be negative".into(),
                        );
                    }
                }
                for (i, w) in c.words.iter().enumerate() {
                    if w.text.trim().is_empty() {
                        issue(format!("{lp}.words[{i}].text"), "word is empty".into());
                    }
                    if w.d < Time::ZERO || w.t < Time::ZERO {
                        issue(
                            format!("{lp}.words[{i}]"),
                            "time and duration cannot be negative".into(),
                        );
                    }
                }
                if c.max_words == 0 {
                    issue(format!("{lp}.max_words"), "must be at least 1".into());
                }
                check_keyframes(&c.size, &format!("{lp}.size"), issue);
                check_keyframes(&c.color, &format!("{lp}.color"), issue);
                check_keyframes(&c.highlight, &format!("{lp}.highlight"), issue);
            }
        }
    }
}

fn unshifted(semitones: &f64) -> bool {
    *semitones == 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_written_as_a_number_reads_as_its_digits() {
        let layer: Layer = serde_json::from_value(serde_json::json!(
            {"id": "value", "kind": "text", "text": 40, "size": 80}
        ))
        .unwrap();
        let LayerKind::Text(t) = &layer.kind else {
            panic!("a text")
        };
        assert_eq!(t.text, "40");
        let wrong = serde_json::from_value::<Layer>(serde_json::json!(
            {"id": "value", "kind": "text", "text": [1, 2], "size": 80}
        ));
        assert!(
            wrong
                .unwrap_err()
                .to_string()
                .contains("text must be a string")
        );
    }

    #[test]
    fn a_typed_variable_value_is_read_by_the_variables_type() {
        let text = VarValue::Text("a".into());
        assert_eq!(
            text.parse_like(" two words ", |_| None),
            Ok(VarValue::Text(" two words ".into()))
        );
        let number = VarValue::Number(1.0);
        assert_eq!(
            number.parse_like("2.5", |t| t.parse().ok()),
            Ok(VarValue::Number(2.5))
        );
        assert_eq!(
            number.parse_like("NaN", |t| t.parse().ok()),
            Err("'NaN' is not a number".into())
        );
        let half = VarValue::Color(Color::rgba(0.0, 0.0, 0.0, 0.5));
        // Without alpha the colour keeps its own; with it, the typed one.
        assert_eq!(
            half.parse_like("ff0000", |_| None),
            Ok(VarValue::Color(Color::rgba(1.0, 0.0, 0.0, 0.5)))
        );
        assert_eq!(
            half.parse_like("#ff0000ff", |_| None),
            Ok(VarValue::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)))
        );
        assert_eq!(
            half.parse_like("red", |_| None),
            Err("'red' is not a valid color".into())
        );
    }

    #[test]
    fn a_markers_note_and_color_are_saved_and_empty_ones_left_out() {
        let m: Marker = serde_json::from_value(serde_json::json!({
            "time": "1.5s", "name": "Logo", "note": "flash here", "color": "#f87171"
        }))
        .unwrap();
        assert_eq!(m.note, "flash here");
        assert!(m.color.is_some());
        let back = serde_json::to_value(&m).unwrap();
        assert_eq!(back["color"], "#f87171");
        // Empty fields are not written.
        let plain = serde_json::to_value(Marker::default()).unwrap();
        assert!(plain.get("note").is_none() && plain.get("color").is_none());
    }

    #[test]
    fn text_span_ranges_follow_the_text() {
        let span = |occurrence| TextSpan {
            pattern: "20%".into(),
            occurrence,
            color: Some(Property::Static(Color::WHITE)),
            weight: None,
            italic: None,
            family: None,
            scale: None,
            ..Default::default()
        };
        let text = "20% off, yes 20%";
        assert_eq!(span(None).ranges(text), vec![0..3, 13..16]);
        assert_eq!(span(Some(1)).occurrences(text), 2);
        assert_eq!(span(Some(1)).ranges(text), vec![13..16]);
        assert!(span(Some(2)).ranges(text).is_empty());
        // The text was edited or filled in from a variable: the span moves with its words.
        assert_eq!(span(None).ranges("Şimdi 20% indirim"), vec![7..10]);
        assert!(span(None).ranges("no discount").is_empty());
    }

    #[test]
    fn a_brands_roles_are_guessed_from_its_ids() {
        let brand: Brand = serde_json::from_value(serde_json::json!({
            "colors": [
                {"id": "primary", "value": "#ff5a36"},
                {"id": "paper-bg", "value": "#f4efe6"},
            ],
            "fonts": [
                {"id": "body", "family": "Inter"},
                {"id": "display", "family": "Fraunces"},
            ],
        }))
        .unwrap();
        assert_eq!(brand.ground().unwrap().id, "paper-bg");
        assert_eq!(brand.mark().unwrap().id, "primary");
        assert_eq!(
            brand.role_font(FontRole::Display).unwrap().family,
            "Fraunces"
        );
        assert_eq!(brand.role_font(FontRole::Body).unwrap().family, "Inter");

        let plain: Brand = serde_json::from_value(serde_json::json!({
            "colors": [{"id": "a", "value": "#111111"}, {"id": "b", "value": "#eeeeee"}],
        }))
        .unwrap();
        assert_eq!(plain.ground().unwrap().id, "a");
        assert_eq!(plain.mark().unwrap().id, "b");
        assert!(plain.role_font(FontRole::Heading).is_none());
    }
}
