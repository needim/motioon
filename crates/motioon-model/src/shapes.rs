//! Shape layers: rectangle, ellipse, polygon, star, and path (line, arrow, pen).
//! The fields follow Figma's shape properties (Plugin API: `RectangleNode`,
//! `EllipseNode.arcData`, `PolygonNode`, `StarNode`, `VectorNetwork`, `Paint`,
//! `StrokeCap`, `variableWidthStrokeProperties`).
//!
//! Numeric fields edited in the Inspector are written even at their default value (path-based
//! editing and adding keyframes require the field to be present in the JSON).
//!
//! JSON examples:
//! - `{"kind": "shape", "shape": {"type": "rect", "size": [400, 240], "corners": {"top_left": 32}, "smoothing": 0.6}, "fills": ["#7c5cff"]}`
//! - `{"kind": "shape", "shape": {"type": "path", "points": [{"position": [0, 0]}, {"position": [400, 0]}]}, "strokes": ["#ffffff"], "stroke": {"width": 8, "end_cap": "triangle_arrow"}}`
//!
//! The legacy format (`"fill": "#color"`, `"stroke": {"color": ..., "width": ...}`) is converted
//! to `fills[0]` / `strokes[0]` when read; the `fill` and `stroke.color` paths are also
//! redirected to the same places when editing (`alias_read`, `alias_write`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::{center, is_true, one, origin, yes, zero};
use crate::property::Property;
use crate::value::{Color, Vec2};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "ShapeLayerRepr")]
pub struct ShapeLayer {
    pub shape: Shape,
    /// Fills, drawn bottom to top.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fills: Vec<Paint>,
    /// Stroke paints, drawn bottom to top; weight and style live in `stroke` (shared by all).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<Paint>,
    /// Always written (at least `width`), so paths like `stroke.width` can be edited.
    #[serde(default)]
    pub stroke: StrokeStyle,
}

impl ShapeLayer {
    /// A shape with a single solid fill.
    pub fn filled(shape: Shape, color: Color) -> Self {
        Self {
            shape,
            fills: vec![Paint::solid(color)],
            strokes: Vec::new(),
            stroke: StrokeStyle::default(),
        }
    }
}

#[derive(Deserialize)]
struct ShapeLayerRepr {
    shape: Shape,
    #[serde(default)]
    fills: Vec<Paint>,
    #[serde(default)]
    strokes: Vec<Paint>,
    #[serde(default)]
    stroke: StrokeRepr,
    /// Legacy format: a single fill color.
    #[serde(default)]
    fill: Option<Property<Color>>,
}

#[derive(Deserialize, Default)]
struct StrokeRepr {
    #[serde(flatten)]
    style: StrokeStyle,
    /// Legacy format: a single stroke color.
    #[serde(default)]
    color: Option<Property<Color>>,
}

/// Writes the legacy single-color field to the first solid color in the paint list (prepends one if absent).
fn put_first_color(paints: &mut Vec<Paint>, color: Property<Color>) {
    match paints.first_mut() {
        Some(Paint {
            kind: PaintKind::Solid { color: c },
            ..
        }) => *c = color,
        _ => paints.insert(0, Paint::from_color(color)),
    }
}

impl From<ShapeLayerRepr> for ShapeLayer {
    fn from(r: ShapeLayerRepr) -> Self {
        let mut fills = r.fills;
        let mut strokes = r.strokes;
        if let Some(c) = r.fill {
            put_first_color(&mut fills, c);
        }
        if let Some(c) = r.stroke.color {
            put_first_color(&mut strokes, c);
        }
        Self {
            shape: r.shape,
            fills,
            strokes,
            stroke: r.stroke.style,
        }
    }
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Shape {
    Rect {
        size: Property<Vec2>,
        /// Radius of all four corners (`corners` is used instead if given).
        #[serde(default = "zero")]
        radius: Property<f64>,
        /// Per-corner radius.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        corners: Option<Box<Corners>>,
        /// Corner smoothing (Figma "corner smoothing"), 0..1; iOS ≈ 0.6.
        #[serde(default = "zero")]
        smoothing: Property<f64>,
    },
    Ellipse {
        size: Property<Vec2>,
        /// Arc start (degrees; 0 is right, increasing clockwise).
        #[serde(default = "zero")]
        start: Property<f64>,
        /// Arc end (degrees). 360 is a full ellipse.
        #[serde(default = "full_turn")]
        end: Property<f64>,
        /// Inner radius ratio (0..1): 0 is solid, 0.5 is a ring.
        #[serde(default = "zero")]
        inner: Property<f64>,
    },
    /// Regular polygon fitted to the box; first vertex at the top.
    Polygon {
        size: Property<Vec2>,
        /// Number of sides (≥ 3, rounded).
        #[serde(default = "three")]
        sides: Property<f64>,
        #[serde(default = "zero")]
        radius: Property<f64>,
    },
    /// Star fitted to the box; first point at the top.
    Star {
        size: Property<Vec2>,
        /// Number of points (≥ 3, rounded).
        #[serde(default = "five")]
        points: Property<f64>,
        /// Inner radius ratio (0..1); 1 gives a regular polygon.
        #[serde(default = "star_inner")]
        inner: Property<f64>,
        #[serde(default = "zero")]
        radius: Property<f64>,
    },
    /// A path made of points: line (two points), arrow (arrow end cap), pen-drawn curve.
    /// Coordinates are layer-local pixels; the content box is the bounds of the points.
    Path {
        points: Vec<PathPoint>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        closed: bool,
    },
}

crate::names::named!(Shape {
    Rect => "rect", "Rectangle", "";
    Ellipse => "ellipse", "Ellipse", "";
    Polygon => "polygon", "Polygon", "";
    Star => "star", "Star", "";
    Path => "path", "Path", "";
});

impl Shape {
    /// A polygon's sides and a star's points.
    pub const SIDES: crate::Limits = crate::Limits::new(3.0, 100.0);

    /// Yields each property with its path under `prefix` (`shape` on a shape layer).
    pub fn visit(&self, prefix: &str, f: &mut dyn FnMut(String, PropRef)) {
        use PropRef::*;
        match self {
            Shape::Rect {
                size,
                radius,
                corners,
                smoothing,
            } => {
                f(format!("{prefix}.size"), Vec2(size));
                f(format!("{prefix}.radius"), F64(radius));
                if let Some(c) = corners {
                    f(format!("{prefix}.corners.top_left"), F64(&c.top_left));
                    f(format!("{prefix}.corners.top_right"), F64(&c.top_right));
                    f(
                        format!("{prefix}.corners.bottom_right"),
                        F64(&c.bottom_right),
                    );
                    f(format!("{prefix}.corners.bottom_left"), F64(&c.bottom_left));
                }
                f(format!("{prefix}.smoothing"), F64(smoothing));
            }
            Shape::Ellipse {
                size,
                start,
                end,
                inner,
            } => {
                f(format!("{prefix}.size"), Vec2(size));
                f(format!("{prefix}.start"), F64(start));
                f(format!("{prefix}.end"), F64(end));
                f(format!("{prefix}.inner"), F64(inner));
            }
            Shape::Polygon {
                size,
                sides,
                radius,
            } => {
                f(format!("{prefix}.size"), Vec2(size));
                f(format!("{prefix}.sides"), F64(sides));
                f(format!("{prefix}.radius"), F64(radius));
            }
            Shape::Star {
                size,
                points,
                inner,
                radius,
            } => {
                f(format!("{prefix}.size"), Vec2(size));
                f(format!("{prefix}.points"), F64(points));
                f(format!("{prefix}.inner"), F64(inner));
                f(format!("{prefix}.radius"), F64(radius));
            }
            Shape::Path { points, .. } => {
                for (i, p) in points.iter().enumerate() {
                    f(format!("{prefix}.points.{i}.position"), Vec2(&p.position));
                    f(format!("{prefix}.points.{i}.handle_in"), Vec2(&p.handle_in));
                    f(
                        format!("{prefix}.points.{i}.handle_out"),
                        Vec2(&p.handle_out),
                    );
                    f(format!("{prefix}.points.{i}.radius"), F64(&p.radius));
                }
            }
        }
    }

    /// Sorts keyframes by time.
    pub fn normalize(&mut self) {
        match self {
            Shape::Rect {
                size,
                radius,
                corners,
                smoothing,
            } => {
                size.normalize();
                radius.normalize();
                smoothing.normalize();
                if let Some(c) = corners {
                    for p in [
                        &mut c.top_left,
                        &mut c.top_right,
                        &mut c.bottom_right,
                        &mut c.bottom_left,
                    ] {
                        p.normalize();
                    }
                }
            }
            Shape::Ellipse {
                size,
                start,
                end,
                inner,
            } => {
                size.normalize();
                for p in [start, end, inner] {
                    p.normalize();
                }
            }
            Shape::Polygon {
                size,
                sides,
                radius,
            } => {
                size.normalize();
                sides.normalize();
                radius.normalize();
            }
            Shape::Star {
                size,
                points,
                inner,
                radius,
            } => {
                size.normalize();
                for p in [points, inner, radius] {
                    p.normalize();
                }
            }
            Shape::Path { points, .. } => {
                for p in points {
                    p.position.normalize();
                    p.handle_in.normalize();
                    p.handle_out.normalize();
                    p.radius.normalize();
                }
            }
        }
    }

    /// Value range problems (`path`, description) under `lp` (the shape's own path).
    pub fn issues(&self, lp: &str, issue: &mut dyn FnMut(String, String)) {
        let mut range = |path: &str, p: &Property<f64>, lo: f64, hi: f64| {
            if let Property::Static(v) = p
                && !(lo..=hi).contains(v)
            {
                issue(
                    format!("{lp}.{path}"),
                    format!("{v} is out of range ({lo}..{hi})"),
                );
            }
        };
        match self {
            Shape::Rect { smoothing, .. } => range("smoothing", smoothing, 0.0, 1.0),
            Shape::Ellipse { inner, .. } => range("inner", inner, 0.0, 1.0),
            Shape::Polygon { sides, .. } => {
                range("sides", sides, Shape::SIDES.min, Shape::SIDES.max)
            }
            Shape::Star { points, inner, .. } => {
                range("points", points, Shape::SIDES.min, Shape::SIDES.max);
                range("inner", inner, 0.0, 1.0);
            }
            Shape::Path { points, .. } => {
                if points.len() < 2 {
                    issue(
                        format!("{lp}.points"),
                        "a path must have at least two points".into(),
                    );
                }
            }
        }
    }

    /// Type name shown in the UI and MCP (`rect`, `ellipse`, ...).
    pub fn type_name(&self) -> &'static str {
        match self {
            Shape::Rect { .. } => "rect",
            Shape::Ellipse { .. } => "ellipse",
            Shape::Polygon { .. } => "polygon",
            Shape::Star { .. } => "star",
            Shape::Path { .. } => "path",
        }
    }

    /// Open two-point path (line / arrow).
    pub fn line(from: Vec2, to: Vec2) -> Self {
        Shape::Path {
            points: vec![PathPoint::at(from), PathPoint::at(to)],
            closed: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Corners {
    #[serde(default = "zero")]
    pub top_left: Property<f64>,
    #[serde(default = "zero")]
    pub top_right: Property<f64>,
    #[serde(default = "zero")]
    pub bottom_right: Property<f64>,
    #[serde(default = "zero")]
    pub bottom_left: Property<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathPoint {
    pub position: Property<Vec2>,
    /// Incoming curve handle, relative to the point (0,0: corner).
    #[serde(default = "origin", skip_serializing_if = "is_origin")]
    pub handle_in: Property<Vec2>,
    /// Outgoing curve handle, relative to the point.
    #[serde(default = "origin", skip_serializing_if = "is_origin")]
    pub handle_out: Property<Vec2>,
    /// Whether the handles are linked while editing (Figma `handleMirroring`).
    #[serde(default, skip_serializing_if = "Mirroring::is_none")]
    pub mirroring: Mirroring,
    /// Corner radius (only at points with straight segments on both sides).
    #[serde(default = "zero", skip_serializing_if = "is_zero")]
    pub radius: Property<f64>,
}

impl PathPoint {
    pub fn at(p: Vec2) -> Self {
        Self {
            position: Property::Static(p),
            handle_in: origin(),
            handle_out: origin(),
            mirroring: Mirroring::None,
            radius: zero(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mirroring {
    /// Handles are independent.
    #[default]
    None,
    /// Same direction, independent lengths.
    Angle,
    /// Same direction and equal length.
    AngleAndLength,
}

impl Mirroring {
    fn is_none(&self) -> bool {
        *self == Mirroring::None
    }
}

// ---------------------------------------------------------------------------
// Paints
// ---------------------------------------------------------------------------

/// Fill or stroke paint. In JSON it can also be written as just a color: `"#ff0000"`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Paint {
    #[serde(flatten)]
    pub kind: PaintKind,
    pub opacity: Property<f64>,
    #[serde(skip_serializing_if = "is_true")]
    pub visible: bool,
    /// How this paint mixes with the paints under it and what is under the layer (Figma's
    /// fill blend): normal paints over them.
    #[serde(skip_serializing_if = "crate::document::BlendMode::is_normal")]
    pub blend: crate::document::BlendMode,
}

impl Paint {
    /// Sorts keyframes and stops.
    pub fn normalize(&mut self) {
        self.opacity.normalize();
        match &mut self.kind {
            PaintKind::Solid { color } => color.normalize(),
            PaintKind::Linear { start, end, stops } => {
                start.normalize();
                end.normalize();
                normalize_stops(stops);
            }
            PaintKind::Radial {
                center,
                radius,
                stops,
            }
            | PaintKind::Diamond {
                center,
                radius,
                stops,
            } => {
                center.normalize();
                radius.normalize();
                normalize_stops(stops);
            }
            PaintKind::Angular {
                center,
                angle,
                stops,
            } => {
                center.normalize();
                angle.normalize();
                normalize_stops(stops);
            }
        }
    }

    pub fn solid(color: Color) -> Self {
        Self::from_color(Property::Static(color))
    }

    pub fn from_color(color: Property<Color>) -> Self {
        Self {
            kind: PaintKind::Solid { color },
            opacity: one(),
            visible: true,
            blend: Default::default(),
        }
    }
}

/// Gradient positions are normalized to the shape's bounding box (0..1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PaintKind {
    Solid {
        color: Property<Color>,
    },
    Linear {
        #[serde(default = "left_mid")]
        start: Property<Vec2>,
        #[serde(default = "right_mid")]
        end: Property<Vec2>,
        stops: Vec<ColorStop>,
    },
    Radial {
        #[serde(default = "center")]
        center: Property<Vec2>,
        /// Horizontal and vertical radius (one number for both, as agents often write it).
        #[serde(default = "center", deserialize_with = "radius_or_number")]
        radius: Property<Vec2>,
        stops: Vec<ColorStop>,
    },
    /// Gradient sweeping around the center (conic).
    Angular {
        #[serde(default = "center")]
        center: Property<Vec2>,
        /// Start angle (degrees; 0 is right, clockwise).
        #[serde(default = "zero")]
        angle: Property<f64>,
        stops: Vec<ColorStop>,
    },
    /// Diamond gradient. Approximated with an elliptical radial gradient when drawing.
    Diamond {
        #[serde(default = "center")]
        center: Property<Vec2>,
        #[serde(default = "center", deserialize_with = "radius_or_number")]
        radius: Property<Vec2>,
        stops: Vec<ColorStop>,
    },
}

/// A gradient's radius: `[x, y]` (or keyframes of them), or one number for a circle.
fn radius_or_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Property<Vec2>, D::Error> {
    // Read as a value first, so a wrong radius is refused with the property's own error.
    let v = Value::deserialize(d)?;
    match v.as_f64() {
        Some(r) => Ok(Property::Static(Vec2::new(r, r))),
        None => serde_json::from_value(v).map_err(serde::de::Error::custom),
    }
}

crate::names::named!(PaintKind {
    Solid => "solid", "Solid", "one color";
    Linear => "linear", "Linear", "a gradient along a line";
    Radial => "radial", "Radial", "a gradient out from a center";
    Angular => "angular", "Angular", "a gradient around a center";
    Diamond => "diamond", "Diamond", "a gradient out from a center in a diamond";
});

impl PaintKind {
    pub fn stops(&self) -> &[ColorStop] {
        match self {
            PaintKind::Solid { .. } => &[],
            PaintKind::Linear { stops, .. }
            | PaintKind::Radial { stops, .. }
            | PaintKind::Angular { stops, .. }
            | PaintKind::Diamond { stops, .. } => stops,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorStop {
    /// 0..1
    pub position: f64,
    pub color: Property<Color>,
}

#[derive(Deserialize)]
struct PaintFull {
    #[serde(flatten)]
    kind: PaintKind,
    #[serde(default = "one")]
    opacity: Property<f64>,
    #[serde(default = "yes")]
    visible: bool,
    #[serde(default)]
    blend: crate::document::BlendMode,
}

impl<'de> Deserialize<'de> for Paint {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let value = Value::deserialize(d)?;
        if let Value::Object(map) = &value
            && map.contains_key("type")
        {
            let p: PaintFull = serde_json::from_value(value).map_err(D::Error::custom)?;
            return Ok(Paint {
                kind: p.kind,
                opacity: p.opacity,
                visible: p.visible,
                blend: p.blend,
            });
        }
        let color: Property<Color> = serde_json::from_value(value).map_err(|e| {
            D::Error::custom(format!(
                "paint: expected a color (\"#rrggbb\") or {{\"type\": \"solid|linear|radial|angular|diamond\", ...}} ({e})"
            ))
        })?;
        Ok(Paint::from_color(color))
    }
}

// ---------------------------------------------------------------------------
// Stroke
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StrokeStyle {
    pub width: Property<f64>,
    #[serde(skip_serializing_if = "StrokeAlign::is_center")]
    pub align: StrokeAlign,
    #[serde(skip_serializing_if = "StrokeJoin::is_miter")]
    pub join: StrokeJoin,
    #[serde(skip_serializing_if = "is_default_miter")]
    pub miter_limit: f64,
    /// Start cap of an open path. On closed shapes it also sets the dash ends
    /// (`round` / `square`).
    #[serde(skip_serializing_if = "StrokeCap::is_none")]
    pub start_cap: StrokeCap,
    #[serde(skip_serializing_if = "StrokeCap::is_none")]
    pub end_cap: StrokeCap,
    /// Dashes: alternating dash and gap lengths (pixels).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dash: Vec<f64>,
    /// Dash offset (animated for "marching ants").
    pub dash_offset: Property<f64>,
    pub trim_start: Property<f64>,
    pub trim_end: Property<f64>,
    /// Per-side weight (rectangle only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sides: Option<Box<Sides>>,
    /// Preset variable-width profile (on open and closed paths, center-aligned stroke).
    #[serde(skip_serializing_if = "WidthProfile::is_uniform")]
    pub width_profile: WidthProfile,
    /// Custom profile: width points along the path (`width_profile: custom`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub width_points: Vec<WidthPoint>,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            width: Property::Static(1.0),
            align: StrokeAlign::Center,
            join: StrokeJoin::Miter,
            miter_limit: DEFAULT_MITER,
            start_cap: StrokeCap::None,
            end_cap: StrokeCap::None,
            dash: Vec::new(),
            dash_offset: zero(),
            trim_start: zero(),
            trim_end: Property::Static(1.0),
            sides: None,
            width_profile: WidthProfile::Uniform,
            width_points: Vec::new(),
        }
    }
}

impl StrokeStyle {
    /// Points of the width profile (position 0..1, multiple of the weight); empty if uniform.
    pub fn profile(&self) -> Vec<WidthPoint> {
        let p = |position, width| WidthPoint { position, width };
        if !self.width_points.is_empty() {
            return self.width_points.clone();
        }
        match self.width_profile {
            WidthProfile::Uniform | WidthProfile::Custom => Vec::new(),
            WidthProfile::Wedge => vec![p(0.0, 1.0), p(1.0, 0.0)],
            WidthProfile::Taper => vec![p(0.0, 1.0), p(0.5, 0.8), p(1.0, 0.0)],
            WidthProfile::QuarterTaper => vec![p(0.0, 1.0), p(0.75, 1.0), p(1.0, 0.0)],
            WidthProfile::Eye => vec![p(0.0, 0.0), p(0.5, 1.0), p(1.0, 0.0)],
            WidthProfile::MirroredTaper => {
                vec![p(0.0, 0.0), p(0.25, 1.0), p(0.75, 1.0), p(1.0, 0.0)]
            }
        }
    }
}

const DEFAULT_MITER: f64 = 4.0;

fn is_default_miter(v: &f64) -> bool {
    *v == DEFAULT_MITER
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeAlign {
    #[default]
    Center,
    Inside,
    Outside,
}

impl StrokeAlign {
    fn is_center(&self) -> bool {
        *self == StrokeAlign::Center
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeJoin {
    #[default]
    Miter,
    Bevel,
    Round,
}

impl StrokeJoin {
    fn is_miter(&self) -> bool {
        *self == StrokeJoin::Miter
    }
}

/// Path end cap. Figma equivalents: `line_arrow` = ARROW_LINES, `triangle_arrow` =
/// ARROW_EQUILATERAL, `reversed_triangle` = TRIANGLE_FILLED, `circle_arrow` =
/// CIRCLE_FILLED, `diamond_arrow` = DIAMOND_FILLED.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeCap {
    #[default]
    None,
    Round,
    Square,
    LineArrow,
    TriangleArrow,
    ReversedTriangle,
    CircleArrow,
    DiamondArrow,
}

crate::names::named!(all StrokeCap {
    None => "none", "None", "";
    Round => "round", "Round", "";
    Square => "square", "Square", "";
    LineArrow => "line_arrow", "Line arrow", "";
    TriangleArrow => "triangle_arrow", "Triangle arrow", "";
    ReversedTriangle => "reversed_triangle", "Reversed triangle", "";
    CircleArrow => "circle_arrow", "Circle arrow", "";
    DiamondArrow => "diamond_arrow", "Diamond arrow", "";
});

impl StrokeCap {
    fn is_none(&self) -> bool {
        *self == StrokeCap::None
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sides {
    #[serde(default = "zero")]
    pub top: Property<f64>,
    #[serde(default = "zero")]
    pub right: Property<f64>,
    #[serde(default = "zero")]
    pub bottom: Property<f64>,
    #[serde(default = "zero")]
    pub left: Property<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidthProfile {
    #[default]
    Uniform,
    Wedge,
    Taper,
    QuarterTaper,
    Eye,
    MirroredTaper,
    Custom,
}

crate::names::named!(all WidthProfile {
    Uniform => "uniform", "Uniform", "";
    Wedge => "wedge", "Wedge", "";
    Taper => "taper", "Taper", "";
    QuarterTaper => "quarter_taper", "Quarter taper", "";
    Eye => "eye", "Eye", "";
    MirroredTaper => "mirrored_taper", "Mirrored taper", "";
    Custom => "custom", "Custom", "set by width_points";
});

impl WidthProfile {
    fn is_uniform(&self) -> bool {
        *self == WidthProfile::Uniform
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WidthPoint {
    /// Position along the path (0..1).
    pub position: f64,
    /// Multiple of the stroke weight.
    pub width: f64,
}

// ---------------------------------------------------------------------------
// Walking properties (normalize, validation, animation list)
// ---------------------------------------------------------------------------

/// Reference to an animatable property in a shape layer.
pub enum PropRef<'a> {
    F64(&'a Property<f64>),
    Vec2(&'a Property<Vec2>),
    Color(&'a Property<Color>),
}

impl PropRef<'_> {
    pub fn is_animated(&self) -> bool {
        match self {
            PropRef::F64(p) => p.is_animated(),
            PropRef::Vec2(p) => p.is_animated(),
            PropRef::Color(p) => p.is_animated(),
        }
    }
}

impl ShapeLayer {
    /// Yields each property together with its `set_layer_value` path.
    pub fn visit(&self, f: &mut dyn FnMut(String, PropRef)) {
        use PropRef::*;
        self.shape.visit("shape", f);
        for (list, name) in [(&self.fills, "fills"), (&self.strokes, "strokes")] {
            for (i, p) in list.iter().enumerate() {
                visit_paint(p, &format!("{name}.{i}"), f);
            }
        }
        let s = &self.stroke;
        f("stroke.width".into(), F64(&s.width));
        f("stroke.dash_offset".into(), F64(&s.dash_offset));
        f("stroke.trim_start".into(), F64(&s.trim_start));
        f("stroke.trim_end".into(), F64(&s.trim_end));
        if let Some(sd) = &s.sides {
            f("stroke.sides.top".into(), F64(&sd.top));
            f("stroke.sides.right".into(), F64(&sd.right));
            f("stroke.sides.bottom".into(), F64(&sd.bottom));
            f("stroke.sides.left".into(), F64(&sd.left));
        }
    }

    /// Sorts keyframes by time.
    pub fn normalize(&mut self) {
        self.shape.normalize();
        for p in self.fills.iter_mut().chain(self.strokes.iter_mut()) {
            p.normalize();
        }
        let s = &mut self.stroke;
        s.width.normalize();
        s.dash_offset.normalize();
        s.trim_start.normalize();
        s.trim_end.normalize();
        if let Some(sd) = &mut s.sides {
            for p in [&mut sd.top, &mut sd.right, &mut sd.bottom, &mut sd.left] {
                p.normalize();
            }
        }
        s.width_points
            .sort_by(|a, b| a.position.total_cmp(&b.position));
    }

    /// Value range problems (`path`, description); keyframe order is checked in `Project::validate`.
    pub fn issues(&self, lp: &str, issue: &mut dyn FnMut(String, String)) {
        self.shape.issues(&format!("{lp}.shape"), issue);
        paint_issues(&self.fills, "fills", lp, issue);
        paint_issues(&self.strokes, "strokes", lp, issue);
        let s = &self.stroke;
        if s.dash.iter().any(|d| *d < 0.0)
            || (!s.dash.is_empty() && s.dash.iter().all(|d| *d == 0.0))
        {
            issue(
                format!("{lp}.stroke.dash"),
                "dash lengths must be positive".into(),
            );
        }
        if s.width_points
            .iter()
            .any(|w| !(0.0..=1.0).contains(&w.position) || w.width < 0.0)
        {
            issue(
                format!("{lp}.stroke.width_points"),
                "width point: position must be 0..1 and weight ≥ 0".into(),
            );
        }
        if s.sides.is_some() && !matches!(self.shape, Shape::Rect { .. }) {
            issue(
                format!("{lp}.stroke.sides"),
                "per-side stroke weight only applies to rectangles".into(),
            );
        }
    }
}

/// Value range problems of a paint list (shared by shapes and text).
pub(crate) fn paint_issues(
    list: &[Paint],
    name: &str,
    lp: &str,
    issue: &mut dyn FnMut(String, String),
) {
    for (i, p) in list.iter().enumerate() {
        let stops = p.kind.stops();
        if !matches!(p.kind, PaintKind::Solid { .. }) && stops.is_empty() {
            issue(
                format!("{lp}.{name}.{i}.stops"),
                "a gradient must have at least one color stop".into(),
            );
        }
        if stops.iter().any(|s| !(0.0..=1.0).contains(&s.position)) {
            issue(
                format!("{lp}.{name}.{i}.stops"),
                "stop positions must be between 0 and 1".into(),
            );
        }
    }
}

pub(crate) fn visit_paint(p: &Paint, base: &str, f: &mut dyn FnMut(String, PropRef)) {
    use PropRef::*;
    f(format!("{base}.opacity"), F64(&p.opacity));
    let stops = |stops: &[ColorStop], f: &mut dyn FnMut(String, PropRef)| {
        for (i, s) in stops.iter().enumerate() {
            f(format!("{base}.stops.{i}.color"), Color(&s.color));
        }
    };
    match &p.kind {
        PaintKind::Solid { color } => f(format!("{base}.color"), Color(color)),
        PaintKind::Linear {
            start,
            end,
            stops: s,
        } => {
            f(format!("{base}.start"), Vec2(start));
            f(format!("{base}.end"), Vec2(end));
            stops(s, f);
        }
        PaintKind::Radial {
            center,
            radius,
            stops: s,
        }
        | PaintKind::Diamond {
            center,
            radius,
            stops: s,
        } => {
            f(format!("{base}.center"), Vec2(center));
            f(format!("{base}.radius"), Vec2(radius));
            stops(s, f);
        }
        PaintKind::Angular {
            center,
            angle,
            stops: s,
        } => {
            f(format!("{base}.center"), Vec2(center));
            f(format!("{base}.angle"), F64(angle));
            stops(s, f);
        }
    }
}

fn normalize_stops(stops: &mut [ColorStop]) {
    for s in stops.iter_mut() {
        s.color.normalize();
    }
    stops.sort_by(|a, b| a.position.total_cmp(&b.position));
}

// ---------------------------------------------------------------------------
// Legacy paths
// ---------------------------------------------------------------------------

/// Legacy paths when reading: `fill` → `fills.0.color`, `stroke.color` → `strokes.0.color`
/// (shapes); `color` → `fills.0.color` (text). `kind` is the layer's kind (`LayerKind::id`).
pub fn alias_read<'a>(kind: &str, path: &'a str) -> &'a str {
    match (kind, path) {
        ("shape", "fill") | ("text", "color") => "fills.0.color",
        ("shape", "stroke.color") => "strokes.0.color",
        _ => path,
    }
}

/// The paint list a legacy path is redirected to (`None`: not a legacy path).
pub fn alias_list(kind: &str, path: &str) -> Option<&'static str> {
    match (kind, path) {
        ("shape", "fill") | ("text", "color") => Some("fills"),
        ("shape", "stroke.color") => Some("strokes"),
        _ => None,
    }
}

/// Legacy paths when writing: `layer` is the JSON of a layer of `kind` (`LayerKind::id`). The
/// returned (path, value) is where to write.
/// - If the paint list is empty or the first paint is not a solid color, a solid color is prepended.
/// - `null` (delete) removes the first solid color from the list.
///
/// Returned unchanged for paths that are not legacy ones.
pub fn alias_write(kind: &str, layer: &mut Value, path: &str, value: Value) -> (String, Value) {
    let Some(list) = alias_list(kind, path) else {
        return (path.to_string(), value);
    };
    let Some(obj) = layer.as_object_mut() else {
        return (path.to_string(), value);
    };
    let paints = obj.entry(list).or_insert_with(|| Value::Array(Vec::new()));
    let Value::Array(arr) = paints else {
        return (path.to_string(), value);
    };
    let first_solid = arr
        .first()
        .is_some_and(|p| p.get("type").and_then(Value::as_str) == Some("solid"));
    if value.is_null() {
        let mut rest = arr.clone();
        if first_solid {
            rest.remove(0);
        }
        return (list.to_string(), Value::Array(rest));
    }
    if !first_solid {
        arr.insert(0, serde_json::json!({"type": "solid", "color": "#000000"}));
    }
    (format!("{list}.0.color"), value)
}

// ---------------------------------------------------------------------------
// Defaults
// ---------------------------------------------------------------------------

fn three() -> Property<f64> {
    Property::Static(3.0)
}
fn five() -> Property<f64> {
    Property::Static(5.0)
}
fn star_inner() -> Property<f64> {
    Property::Static(0.382)
}
fn full_turn() -> Property<f64> {
    Property::Static(360.0)
}
fn left_mid() -> Property<Vec2> {
    Property::Static(Vec2::new(0.0, 0.5))
}
fn right_mid() -> Property<Vec2> {
    Property::Static(Vec2::new(1.0, 0.5))
}
fn is_zero(p: &Property<f64>) -> bool {
    *p == zero()
}
fn is_origin(p: &Property<Vec2>) -> bool {
    *p == origin()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gradient_radius_of_one_number_is_a_circle() {
        let p: Paint = serde_json::from_value(serde_json::json!({"type": "radial", "radius": 0.7,
            "stops": [{"position": 0, "color": "#000000"}, {"position": 1, "color": "#ffffff"}]}))
        .unwrap();
        let PaintKind::Radial { radius, .. } = &p.kind else {
            panic!("radial")
        };
        assert_eq!(*radius, Property::Static(Vec2::new(0.7, 0.7)));
        let bad =
            serde_json::from_value::<Paint>(serde_json::json!({"type": "radial", "radius": "big",
            "stops": []}));
        assert!(bad.is_err());
    }
    use serde_json::json;

    fn parse(v: Value) -> ShapeLayer {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn an_old_single_fill_and_stroke_is_read_and_written_as_paint_lists() {
        let s = parse(json!({
            "shape": {"type": "rect", "size": [10, 10], "radius": 2},
            "fill": "#ff0000",
            "stroke": {"color": "#00ff00", "width": 3}
        }));
        assert_eq!(s.fills, vec![Paint::solid("#ff0000".parse().unwrap())]);
        assert_eq!(s.strokes, vec![Paint::solid("#00ff00".parse().unwrap())]);
        assert_eq!(s.stroke.width, Property::Static(3.0));
        // Written in the new format and read back unchanged.
        let out = serde_json::to_value(&s).unwrap();
        assert_eq!(
            out["fills"],
            json!([{"type": "solid", "color": "#ff0000", "opacity": 1.0}])
        );
        assert_eq!(out["stroke"]["width"], json!(3.0));
        assert!(out.get("fill").is_none());
        assert_eq!(parse(out), s);
    }

    #[test]
    fn a_paint_is_a_bare_color_or_a_gradient_and_anything_else_is_refused() {
        let s = parse(json!({
            "shape": {"type": "star", "size": [100, 100]},
            "fills": ["#ffffff", {"type": "linear", "stops": [
                {"position": 0, "color": "#000000"}, {"position": 1, "color": "#ffffff"}
            ], "opacity": 0.5}]
        }));
        assert_eq!(s.fills.len(), 2);
        assert!(matches!(s.fills[1].kind, PaintKind::Linear { .. }));
        assert_eq!(s.fills[1].opacity, Property::Static(0.5));
        let Shape::Star { points, inner, .. } = &s.shape else {
            panic!()
        };
        assert_eq!((points, inner), (&five(), &star_inner()));
        let err = serde_json::from_value::<ShapeLayer>(json!({
            "shape": {"type": "rect", "size": [1, 1]}, "fills": [42]
        }))
        .unwrap_err()
        .to_string();
        assert!(err.contains("paint"), "{err}");
    }

    #[test]
    fn a_path_and_its_stroke_options_survive_saving() {
        let s = parse(json!({
            "shape": {"type": "path", "points": [
                {"position": [0, 0]},
                {"position": [100, 50], "handle_in": [-20, 0], "handle_out": [20, 0], "mirroring": "angle_and_length"},
                {"position": [200, 0], "radius": 8}
            ]},
            "strokes": ["#ffffff"],
            "stroke": {"width": 6, "align": "center", "join": "round", "start_cap": "circle_arrow",
                       "end_cap": "triangle_arrow", "dash": [10, 4], "width_profile": "eye"}
        }));
        let Shape::Path { points, closed } = &s.shape else {
            panic!()
        };
        assert_eq!(points.len(), 3);
        assert!(!closed);
        assert_eq!(points[1].mirroring, Mirroring::AngleAndLength);
        assert_eq!(s.stroke.end_cap, StrokeCap::TriangleArrow);
        assert_eq!(s.stroke.profile().len(), 3);
        let back = parse(serde_json::to_value(&s).unwrap());
        assert_eq!(back, s);
    }

    #[test]
    fn an_old_fill_or_stroke_path_reaches_the_first_paint() {
        let mut layer = json!({"kind": "shape", "shape": {"type": "rect", "size": [1, 1]}});
        assert_eq!(
            alias_write("shape", &mut layer, "fill", json!("#ffffff")),
            ("fills.0.color".to_string(), json!("#ffffff"))
        );
        assert_eq!(layer["fills"][0]["type"], "solid");
        assert_eq!(
            alias_write("shape", &mut layer, "fill", Value::Null),
            ("fills".to_string(), json!([]))
        );
        assert_eq!(alias_read("shape", "stroke.color"), "strokes.0.color");
        assert_eq!(alias_read("text", "color"), "fills.0.color");
        assert_eq!(alias_read("captions", "color"), "color");
        let mut text = json!({"kind": "text"});
        assert_eq!(alias_write("text", &mut text, "fill", json!(1)).0, "fill");
    }
}
