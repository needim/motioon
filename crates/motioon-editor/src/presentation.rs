//! How the editor shows named things. The document's names come from the model's tables
//! (`motioon_model::names`, `EFFECTS`, `TEXT_PRESETS`); what is here is what only the editor
//! has: the icons, the short forms some narrow controls use, and the Inspector labels' glyphs.
//! Every table of model values is a `match` on the model's enum, or, for the presets the model
//! lists by name, checked against the model by a test, so a new value in the model cannot go
//! without one. The small text forms every page writes are here too: a first letter in
//! capitals and a time as a clock.

use motioon_model::path::Unit;
use motioon_model::{
    AssetKind, EffectKind, Layer, LayerKind, Shape, StrokeCap, TextCase, TextDecoration,
};

/// `text` with its first letter in capitals ("confetti" → "Confetti"); empty stays empty.
pub fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A fraction as a whole percentage: "40%".
pub fn percent(fraction: f64) -> String {
    show(Unit::Percent, fraction, Digits::Fixed(0))
}

/// How many decimals a number is written with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Digits {
    /// Always this many: "12.0".
    Fixed(usize),
    /// Up to this many, the zeros at the end left out: "1.2", "3".
    Upto(usize),
}

impl Digits {
    /// How a value in `unit` is written where nothing says otherwise (a timeline row): a
    /// whole percentage, a level in tenths of a decibel, whole milliseconds, else up to two
    /// decimals.
    pub const fn of(unit: Unit) -> Digits {
        match unit {
            Unit::Percent | Unit::Ms => Digits::Fixed(0),
            Unit::Db => Digits::Fixed(1),
            Unit::Degrees | Unit::Seconds | Unit::Plain => Digits::Upto(2),
        }
    }
}

/// The one way the editor writes a number: rounded to `digits`, and never "-0".
pub fn number(n: f64, digits: Digits) -> String {
    let (places, trim) = match digits {
        Digits::Fixed(p) => (p, false),
        Digits::Upto(p) => (p, true),
    };
    let mut text = format!("{n:.places$}");
    if trim && text.contains('.') {
        text = text.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    // A value that rounds to nothing has no sign.
    if text.starts_with('-') && text[1..].chars().all(|c| c == '0' || c == '.') {
        text.remove(0);
    }
    text
}

/// The mark written after a value in `unit` ("%", "°", " dB"); typed values may leave out the
/// space.
pub fn unit_mark(unit: Unit) -> &'static str {
    match unit {
        Unit::Percent => "%",
        Unit::Degrees => "°",
        Unit::Db => " dB",
        Unit::Ms => "ms",
        Unit::Seconds => "s",
        Unit::Plain => "",
    }
}

/// `v` written in `unit`: a fraction as a percentage ("40%"), an angle with its degree sign,
/// a level with its sign when it raises ("+1.5 dB"), a time in seconds as the document writes
/// it ("1.25s", to the millisecond).
pub fn show(unit: Unit, v: f64, digits: Digits) -> String {
    match unit {
        Unit::Percent => format!("{}%", number(v * 100.0, digits)),
        Unit::Db => format!(
            "{}{}{}",
            if v > 0.0 { "+" } else { "" },
            number(v, digits),
            unit_mark(unit)
        ),
        Unit::Seconds => motioon_model::Time::from_millis((v * 1000.0).round() as i64).to_string(),
        _ => format!("{}{}", number(v, digits), unit_mark(unit)),
    }
}

/// A moment as minutes, seconds and tenths: "0:04.2".
pub fn clock(t: f64) -> String {
    clock_padded(t, 0)
}

/// [`clock`] with the minutes right-aligned in `minute_digits` places, so a clock that runs
/// does not move what follows it.
pub fn clock_padded(t: f64, minute_digits: usize) -> String {
    let tenths = (t.max(0.0) * 10.0).round() as u64;
    format!(
        "{:>minute_digits$}:{:02}.{}",
        tenths / 600,
        tenths / 10 % 60,
        tenths % 10
    )
}

/// A length in whole minutes and seconds: "3:07" (rounded, so 59.8 s is "1:00").
pub fn duration(seconds: f64) -> String {
    let seconds = seconds.max(0.).round() as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Icon and UI name of a text animation preset (`TEXT_PRESETS` name).
pub fn text_preset_look(name: &str) -> (&'static str, &'static str) {
    let label = motioon_model::text_preset(name).map_or("Custom", |p| p.label);
    (text_preset_icon(name).unwrap_or("type"), label)
}

fn text_preset_icon(name: &str) -> Option<&'static str> {
    Some(match name {
        "fade_in_by_char" => "lbl-opacity",
        "typewriter" => "ta-typewriter",
        "rise_by_word" => "ta-rise",
        "pop_by_char" => "ta-pop",
        "drop_by_char" => "ta-drop",
        "slide_in_by_line" => "ta-slide",
        "zoom_in_by_word" => "ta-zoom",
        "blur_in_by_word" => "fx-blur",
        "glow_in_by_char" => "fx-glow",
        "fade_out_by_word" => "ta-fade-out",
        _ => return None,
    })
}

/// Icon of an effect (`EFFECTS` name, or `shader`).
pub fn effect_icon(name: &str) -> &'static str {
    effect_icon_of(name).unwrap_or("wand-sparkles")
}

fn effect_icon_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "blur" => "fx-blur",
        "glow" => "fx-glow",
        "goo" => "fx-goo",
        "drop_shadow" => "fx-shadow",
        "color_grade" => "fx-grade",
        "chromatic_aberration" => "fx-chroma",
        "grain" => "fx-grain",
        "vignette" => "fx-vignette",
        "wave" => "fx-wave",
        "shader" => "wand-sparkles",
        _ => return None,
    })
}

/// What an effect is called in a row: a shader goes by its own name (a layer may have
/// several), a built-in effect by its kind (`short`: the kind as the document writes it,
/// as the timeline shows it; otherwise the UI name).
pub fn effect_title(kind: &EffectKind, short: bool) -> String {
    match kind {
        EffectKind::Shader { name, .. } => name.clone(),
        _ if short => kind.id().to_string(),
        _ => kind.label().to_string(),
    }
}

pub fn cap_icon(cap: StrokeCap) -> &'static str {
    match cap {
        StrokeCap::None => "cap-none",
        StrokeCap::Round => "cap-round",
        StrokeCap::Square => "cap-square",
        StrokeCap::LineArrow => "cap-line-arrow",
        StrokeCap::TriangleArrow => "cap-triangle",
        StrokeCap::ReversedTriangle => "cap-reversed",
        StrokeCap::CircleArrow => "cap-circle",
        StrokeCap::DiamondArrow => "cap-diamond",
    }
}

/// The text decorations as the Inspector's segments name them (narrow: "Strike").
pub fn decoration_short(d: TextDecoration) -> &'static str {
    match d {
        TextDecoration::Strikethrough => "Strike",
        _ => d.label(),
    }
}

/// The text cases as the Inspector's segments show them: a sample of each.
pub fn case_short(c: TextCase) -> &'static str {
    match c {
        TextCase::None => "As typed",
        TextCase::Upper => "AG",
        TextCase::Lower => "ag",
        TextCase::Title => "Ag",
    }
}

/// The caption entrance choices: off, then the entrance kinds. Bounce is left out, as it
/// was when the choices were made: it is the emoji's pop, and seven segments do not fit the
/// panel; agents can still set it.
pub fn entrance_segments() -> Vec<(&'static str, &'static str)> {
    use motioon_model::EntranceKind;
    std::iter::once(("off", "Off"))
        .chain(
            EntranceKind::ALL
                .iter()
                .filter(|k| **k != EntranceKind::Bounce)
                .map(|k| (k.id(), k.label())),
        )
        .collect()
}

/// Icon of a kind of asset, where it has no picture.
pub fn asset_icon(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Image => "image",
        AssetKind::Video => "film",
        AssetKind::Audio => "music",
        AssetKind::Font => "type",
    }
}

/// A 2-point open path is drawn and named as a line.
fn is_line(shape: &Shape) -> bool {
    matches!(shape, Shape::Path { points, closed } if points.len() == 2 && !closed)
}

/// What a layer is called by its kind ("Rectangle", "Text", "Group").
pub fn layer_label(l: &Layer) -> &'static str {
    match &l.kind {
        LayerKind::Shape(s) if is_line(&s.shape) => "Line",
        LayerKind::Shape(s) => s.shape.label(),
        kind => kind.label(),
    }
}

pub fn layer_icon(l: &Layer) -> &'static str {
    match &l.kind {
        LayerKind::Null => "circle-dashed",
        LayerKind::Shape(s) if is_line(&s.shape) => "el-line",
        LayerKind::Shape(s) => match &s.shape {
            Shape::Rect { .. } => "square",
            Shape::Ellipse { .. } => "circle",
            Shape::Polygon { .. } => "triangle",
            Shape::Star { .. } => "star",
            Shape::Path { .. } => "spline",
        },
        LayerKind::Text(_) => "type",
        LayerKind::Precomp(_) => "layers",
        LayerKind::Image(_) => "image",
        LayerKind::Video(_) => "film",
        LayerKind::Audio(_) => "music",
        LayerKind::Captions(_) => "captions",
        LayerKind::Particles(_) => "sparkles",
    }
}

/// Short form of a field label (like Figma): an icon or a single letter. The full name becomes the tooltip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Icon(&'static str),
    Letter(&'static str),
}

/// The icon or letter of the Inspector field that edits `path` (`component` of an `[x, y]`
/// value), by what the value is: a fill's opacity looks like the layer's. A field with none
/// shows its name. A shader's own parameters (`effects.0.params.*`) are named by the shader,
/// so they have none.
pub fn field_glyph(path: &str, component: Option<usize>) -> Option<Glyph> {
    use Glyph::*;
    let axis = |c: usize| Letter(if c == 0 { "X" } else { "Y" });
    let exact = match (path, component) {
        ("start", _) => Some(Icon("lbl-clock")),
        ("transform.position", Some(c)) => Some(axis(c)),
        ("transform.scale", Some(0)) => Some(Icon("lbl-scale-x")),
        ("transform.scale", Some(_)) => Some(Icon("lbl-scale-y")),
        ("shape.size", Some(0)) => Some(Letter("W")),
        ("shape.size", Some(_)) => Some(Letter("H")),
        ("shape.radius", _) => Some(Icon("lbl-corner")),
        ("shape.corners.top_left", _) => Some(Icon("lbl-corner-tl")),
        ("shape.corners.top_right", _) => Some(Icon("lbl-corner-tr")),
        ("shape.corners.bottom_right", _) => Some(Icon("lbl-corner-br")),
        ("shape.corners.bottom_left", _) => Some(Icon("lbl-corner-bl")),
        ("shape.smoothing", _) => Some(Icon("lbl-smooth")),
        ("stroke.width", _) => Some(Icon("lbl-stroke")),
        ("size", _) => Some(Icon("lbl-size")),
        ("text", _) => Some(Icon("type")),
        _ => None,
    };
    if exact.is_some() || path.contains(".params.") {
        return exact;
    }
    // The value of a list item or a text animator: by its own name.
    let segments: Vec<&str> = path.split('.').collect();
    let (last, parent) = match segments.as_slice() {
        [.., parent, last] => (*last, Some(*parent)),
        [last] => (*last, None),
        [] => return None,
    };
    let in_stops = segments.len() >= 3 && segments[segments.len() - 3] == "stops";
    Some(match (parent, last, component) {
        (_, "opacity", _) => Icon("lbl-opacity"),
        (_, "rotation" | "angle", _) => Icon("lbl-angle"),
        (_, "color", _) => Icon("lbl-color"),
        // A text animator's offset, an effect's.
        (Some("from"), "position", Some(c)) | (_, "offset", Some(c)) => axis(c),
        // A gradient stop's place along it.
        (_, "position", None) if in_stops => Icon("lbl-stop"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The formats the Inspector wrote by hand before every field went through [`show`]: the
    /// same text, except that a value rounding to nothing has no sign.
    #[test]
    fn numbers_are_written_as_the_fields_wrote_them() {
        let unsigned = |s: String| match s.strip_prefix('-') {
            Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_string(),
            _ => s,
        };
        let values = [
            0.0, -0.0, -0.001, 0.004, 0.005, 0.125, 0.5, 1.0, 1.2, 1.25, -2.5, 12.34567, 45.0,
            -90.06, 359.95, 1234.5, 100000.0,
        ];
        for v in values {
            for places in 0..4 {
                assert_eq!(
                    number(v, Digits::Fixed(places)),
                    unsigned(format!("{v:.places$}"))
                );
            }
            // The Inspector's plain number (two decimals, trimmed) and a text animator's (one).
            let two = format!("{v:.2}");
            let two = two.trim_end_matches('0').trim_end_matches('.');
            assert_eq!(number(v, Digits::Upto(2)), unsigned(two.to_string()));
            let one = format!("{v:.1}");
            assert_eq!(
                number(v, Digits::Upto(1)),
                unsigned(one.trim_end_matches(".0").to_string())
            );
            assert_eq!(
                show(Unit::Percent, v, Digits::Fixed(0)),
                unsigned(format!("{:.0}", v * 100.0)) + "%"
            );
            assert_eq!(
                show(Unit::Degrees, v, Digits::Fixed(1)),
                unsigned(format!("{v:.1}")) + "°"
            );
            assert_eq!(
                show(Unit::Db, v, Digits::Fixed(1)),
                format!(
                    "{}{} dB",
                    if v > 0.0 { "+" } else { "" },
                    unsigned(format!("{v:.1}"))
                )
            );
            assert_eq!(
                show(Unit::Ms, v, Digits::Fixed(0)),
                unsigned(format!("{v:.0}")) + "ms"
            );
        }
        let t = motioon_model::Time::from_secs_f64(1.2504);
        assert_eq!(
            show(Unit::Seconds, t.as_secs_f64(), Digits::of(Unit::Seconds)),
            t.rounded_to_ms().to_string()
        );
    }

    #[test]
    fn a_field_glyph_follows_the_value_not_its_label() {
        use Glyph::*;
        assert_eq!(
            field_glyph("transform.position", Some(1)),
            Some(Letter("Y"))
        );
        assert_eq!(
            field_glyph("fills.0.stops.1.position", None),
            Some(Icon("lbl-stop"))
        );
        assert_eq!(
            field_glyph("animators.0.from.position", Some(0)),
            Some(Letter("X"))
        );
        assert_eq!(field_glyph("effects.2.offset", Some(1)), Some(Letter("Y")));
        assert_eq!(
            field_glyph("fills.1.opacity", None),
            Some(Icon("lbl-opacity"))
        );
        assert_eq!(
            field_glyph("fill.stops.0.color", None),
            Some(Icon("lbl-color"))
        );
        // A path's point is not a layer's position; a grain's size is not a text's.
        assert_eq!(field_glyph("shape.points.0.position", Some(0)), None);
        assert_eq!(field_glyph("effects.0.size", None), None);
        assert_eq!(field_glyph("effects.0.params.angle", None), None);
        assert_eq!(field_glyph("path.offset", None), None);
    }

    #[test]
    fn a_time_reads_as_minutes_and_tenths() {
        assert_eq!(clock(4.2), "0:04.2");
        assert_eq!(clock(75.0), "1:15.0");
        assert_eq!(clock(59.96), "1:00.0");
        assert_eq!(clock_padded(4.2, 2), " 0:04.2");
    }

    #[test]
    fn rounded_durations_carry_seconds_into_minutes() {
        assert_eq!(duration(0.), "0:00");
        assert_eq!(duration(59.4), "0:59");
        assert_eq!(duration(59.8), "1:00");
        assert_eq!(duration(119.8), "2:00");
    }

    #[test]
    fn a_first_letter_is_put_in_capitals_whatever_its_alphabet() {
        assert_eq!(capitalize("launch teaser"), "Launch teaser");
        assert_eq!(capitalize("élan"), "Élan");
        assert_eq!(capitalize(""), "");
    }

    fn registered(icon: &str) -> bool {
        crate::icons::icon(icon).is_some()
    }

    #[test]
    fn every_text_preset_and_effect_of_the_model_has_its_own_icon() {
        for p in motioon_model::TEXT_PRESETS {
            let icon = text_preset_icon(p.name).unwrap_or_else(|| panic!("{}", p.name));
            assert!(registered(icon), "{icon}");
        }
        let shader = &motioon_model::SHADER_EFFECT;
        for e in motioon_model::EFFECTS.iter().chain([shader]) {
            let icon = effect_icon_of(e.name.id).unwrap_or_else(|| panic!("{}", e.name.id));
            assert!(registered(icon), "{icon}");
        }
        for &cap in StrokeCap::ALL {
            assert!(registered(cap_icon(cap)), "{}", cap_icon(cap));
        }
    }

    #[test]
    fn every_platform_safe_area_has_its_logos_and_vertical_ones_their_platform_ui() {
        for p in motioon_model::SAFE_PRESETS.iter().filter(|p| p.listed) {
            assert!(!crate::reel_ui::safe_logos(p.id).is_empty(), "{}", p.id);
            let post = matches!(p.id, "feed" | "square");
            assert_eq!(
                crate::reel_ui::ReelKind::from_preset(p.id).is_some(),
                !post,
                "{}",
                p.id
            );
        }
    }
}
