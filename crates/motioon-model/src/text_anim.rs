//! Text animators: split the text into units (letters, words, lines) and animate each
//! unit in turn. The basic building block of social media text animations (letter-by-letter
//! reveal, word-by-word rise, line-by-line slide...).
//!
//! Each animator defines a unit's starting offsets (`from`): in the `in` direction the unit
//! goes from these offsets to its natural state, in the `out` direction from its natural
//! state to these offsets. Multiple animators are combined.

use serde::{Deserialize, Serialize};

use crate::easing::Easing;
use crate::time::Time;
use crate::value::Vec2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextUnit {
    /// Letter (grapheme); spaces are not counted.
    #[default]
    Char,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextOrder {
    #[default]
    Forward,
    Backward,
    /// From the middle out to the edges.
    Center,
    /// Deterministic shuffled order.
    Random,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextDirection {
    /// From the offsets to the natural state (entrance).
    #[default]
    In,
    /// From the natural state to the offsets (exit).
    Out,
}

/// The unit's difference at the start (entrance) or at the end (exit).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TextOffsets {
    /// Opacity multiplier (0 = invisible).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// Pixel offset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<Vec2>,
    /// Scale around the unit's own center.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// The color the unit starts in (entrance) or ends in (exit), turning into its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<crate::value::Color>,
    /// How blurred it starts (or ends), in pixels; sharp in its own state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextAnimator {
    #[serde(default)]
    pub unit: TextUnit,
    #[serde(default)]
    pub direction: TextDirection,
    /// Start time of the first unit, relative to the layer start.
    #[serde(default)]
    pub delay: Time,
    /// Delay between consecutive units.
    pub stagger: Time,
    /// Animation duration of a single unit.
    pub duration: Time,
    #[serde(default)]
    pub ease: Easing,
    #[serde(default)]
    pub order: TextOrder,
    pub from: TextOffsets,
    /// The preset this animator came from (kept after its settings are edited, so the UI can
    /// show "<preset> · Edited").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
}

/// A unit's combined transform at a given moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnitState {
    pub opacity: f64,
    pub offset: Vec2,
    pub scale: f64,
    pub rotation: f64,
    /// A color over the unit's own and how much of it shows (0..1).
    pub tint: Option<(crate::value::Color, f64)>,
    /// Blur radius in pixels.
    pub blur: f64,
}

impl UnitState {
    pub const IDENTITY: UnitState = UnitState {
        opacity: 1.0,
        offset: Vec2::new(0.0, 0.0),
        scale: 1.0,
        rotation: 0.0,
        tint: None,
        blur: 0.0,
    };

    pub fn is_identity(&self) -> bool {
        *self == UnitState::IDENTITY
    }
}

impl TextAnimator {
    /// Position in the sequence of unit number `index` (out of `count`).
    fn rank(&self, index: usize, count: usize) -> usize {
        match self.order {
            TextOrder::Forward => index,
            TextOrder::Backward => count.saturating_sub(1).saturating_sub(index),
            TextOrder::Center => {
                let mid = (count as f64 - 1.0) / 2.0;
                (index as f64 - mid).abs().round() as usize
            }
            TextOrder::Random => {
                let key = |i: usize| {
                    (i as u64)
                        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                        .rotate_left(17)
                };
                let mut ids: Vec<usize> = (0..count).collect();
                ids.sort_by_key(|&i| key(i));
                ids.iter().position(|&i| i == index).unwrap_or(index)
            }
        }
    }

    /// The animator's contribution to unit `index` at layer-local time `local` (0..1 offset ratio).
    pub fn amount(&self, index: usize, count: usize, local: Time) -> f64 {
        let start = self.delay.0 + self.stagger.0 * self.rank(index, count) as i64;
        let dur = self.duration.0.max(1);
        let u = ((local.0 - start) as f64 / dur as f64).clamp(0.0, 1.0);
        let e = self.ease.apply(u);
        match self.direction {
            TextDirection::In => 1.0 - e,
            TextDirection::Out => e,
        }
    }

    /// The animator's completion time (end of the last unit), layer-local.
    pub fn end(&self, count: usize) -> Time {
        Time(self.delay.0 + self.stagger.0 * count.saturating_sub(1) as i64 + self.duration.0)
    }
}

/// Which letter and which word each byte of a text belongs to, and how many of each there
/// are: the units animators count. A letter is a grapheme that is not whitespace; a word is
/// a run of such letters. Lines depend on how the text is laid out, so they are not here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextUnits {
    /// For each byte of the text (and one past its end), its letter's index.
    pub char_of: Vec<u32>,
    /// For each byte of the text (and one past its end), its word's index.
    pub word_of: Vec<u32>,
    /// Letters in the text (0 for an empty or blank text).
    pub chars: usize,
    /// Words in the text (0 for an empty or blank text).
    pub words: usize,
}

impl TextUnits {
    pub fn of(text: &str) -> Self {
        use unicode_segmentation::UnicodeSegmentation;
        let mut char_of = vec![0u32; text.len() + 1];
        let mut word_of = vec![0u32; text.len() + 1];
        let (mut chars, mut words) = (0usize, 0usize);
        let mut in_word = false;
        for (start, g) in text.grapheme_indices(true) {
            let ws = g.chars().all(char::is_whitespace);
            if !ws && !in_word {
                words += 1;
            }
            in_word = !ws;
            if !ws {
                chars += 1;
            }
            let (ci, wi) = (
                chars.saturating_sub(1) as u32,
                words.saturating_sub(1) as u32,
            );
            for b in start..start + g.len() {
                char_of[b] = ci;
                word_of[b] = wi;
            }
        }
        TextUnits {
            char_of,
            word_of,
            chars,
            words,
        }
    }
}

/// The combined effect of all animators on one unit.
pub fn unit_state(
    animators: &[TextAnimator],
    unit: TextUnit,
    index: usize,
    count: usize,
    local: Time,
) -> UnitState {
    let mut s = UnitState::IDENTITY;
    for a in animators.iter().filter(|a| a.unit == unit) {
        let f = a.amount(index, count, local);
        if f == 0.0 {
            continue;
        }
        if let Some(o) = a.from.opacity {
            s.opacity *= 1.0 + (o - 1.0) * f;
        }
        if let Some(p) = a.from.position {
            s.offset.x += p.x * f;
            s.offset.y += p.y * f;
        }
        if let Some(k) = a.from.scale {
            s.scale *= 1.0 + (k - 1.0) * f;
        }
        if let Some(r) = a.from.rotation {
            s.rotation += r * f;
        }
        if let Some(c) = a.from.color {
            // The strongest color wins when two animators tint the same unit.
            if s.tint.is_none_or(|(_, k)| f > k) {
                s.tint = Some((c, f));
            }
        }
        if let Some(b) = a.from.blur {
            s.blur += b.max(0.0) * f;
        }
    }
    s
}

impl UnitState {
    /// Two states on top of each other (a char's, its word's, its line's).
    pub fn combine(self, other: UnitState) -> UnitState {
        UnitState {
            opacity: self.opacity * other.opacity,
            offset: Vec2::new(
                self.offset.x + other.offset.x,
                self.offset.y + other.offset.y,
            ),
            scale: self.scale * other.scale,
            rotation: self.rotation + other.rotation,
            tint: match (self.tint, other.tint) {
                (Some(a), Some(b)) => Some(if b.1 > a.1 { b } else { a }),
                (a, b) => a.or(b),
            },
            blur: self.blur + other.blur,
        }
    }
}

/// Preset text animation.
pub struct TextPreset {
    /// The name in the document and in MCP.
    pub name: &'static str,
    /// The name people see.
    pub label: &'static str,
    pub description: &'static str,
    build: fn() -> Vec<TextAnimator>,
}

impl TextPreset {
    pub fn animators(&self) -> Vec<TextAnimator> {
        let mut list = (self.build)();
        for a in &mut list {
            a.preset = Some(self.name.to_string());
        }
        list
    }

    /// Whether `animators` are this preset unchanged (the stored preset name is ignored, so
    /// animators written before it was recorded still match).
    pub fn matches(&self, animators: &[TextAnimator]) -> bool {
        let plain = |a: &TextAnimator| TextAnimator {
            preset: None,
            ..a.clone()
        };
        let own = (self.build)();
        !animators.is_empty()
            && own.len() == animators.len()
            && own.iter().zip(animators).all(|(a, b)| plain(a) == plain(b))
    }
}

/// The preset `animators` come from and whether they were edited since: an exact match first,
/// then the recorded preset name.
pub fn preset_of(animators: &[TextAnimator]) -> Option<(&'static TextPreset, bool)> {
    if let Some(p) = TEXT_PRESETS.iter().find(|p| p.matches(animators)) {
        return Some((p, false));
    }
    let name = animators.first()?.preset.as_deref()?;
    text_preset(name).map(|p| (p, true))
}

fn anim(
    unit: TextUnit,
    stagger_ms: i64,
    duration_ms: i64,
    ease: &str,
    from: TextOffsets,
) -> TextAnimator {
    TextAnimator {
        unit,
        direction: TextDirection::In,
        delay: Time::ZERO,
        stagger: Time::from_millis(stagger_ms),
        duration: Time::from_millis(duration_ms),
        ease: ease.parse().expect("preset easing is valid"),
        order: TextOrder::Forward,
        from,
        preset: None,
    }
}

fn offsets(
    opacity: Option<f64>,
    position: Option<(f64, f64)>,
    scale: Option<f64>,
    rotation: Option<f64>,
) -> TextOffsets {
    TextOffsets {
        opacity,
        position: position.map(|(x, y)| Vec2::new(x, y)),
        scale,
        rotation,
        color: None,
        blur: None,
    }
}

pub const TEXT_PRESETS: &[TextPreset] = &[
    TextPreset {
        name: "fade_in_by_char",
        label: "Fade in by letter",
        description: "Letters fade in one after another.",
        build: || {
            vec![anim(
                TextUnit::Char,
                30,
                400,
                "easeOutCubic",
                offsets(Some(0.0), None, None, None),
            )]
        },
    },
    TextPreset {
        name: "typewriter",
        label: "Typewriter",
        description: "Letters appear instantly one by one, like typing.",
        build: || {
            vec![anim(
                TextUnit::Char,
                55,
                1,
                "hold",
                offsets(Some(0.0), None, None, None),
            )]
        },
    },
    TextPreset {
        name: "rise_by_word",
        label: "Rise by word",
        description: "Words rise 40 px and fade in, staggered.",
        build: || {
            vec![anim(
                TextUnit::Word,
                90,
                600,
                "easeOutCubic",
                offsets(Some(0.0), Some((0.0, 40.0)), None, None),
            )]
        },
    },
    TextPreset {
        name: "pop_by_char",
        label: "Pop by letter",
        description: "Letters pop in from small with a slight overshoot.",
        build: || {
            vec![anim(
                TextUnit::Char,
                35,
                450,
                "easeOutBack",
                offsets(Some(0.0), None, Some(0.3), None),
            )]
        },
    },
    TextPreset {
        name: "drop_by_char",
        label: "Drop by letter",
        description: "Letters drop from above with a springy tilt.",
        build: || {
            vec![anim(
                TextUnit::Char,
                40,
                700,
                "spring(1, 180, 12)",
                offsets(Some(0.0), Some((0.0, -60.0)), None, Some(-10.0)),
            )]
        },
    },
    TextPreset {
        name: "slide_in_by_line",
        label: "Slide in by line",
        description: "Lines slide in from the left, one after another.",
        build: || {
            vec![anim(
                TextUnit::Line,
                150,
                700,
                "easeOutQuart",
                offsets(Some(0.0), Some((-80.0, 0.0)), None, None),
            )]
        },
    },
    TextPreset {
        name: "zoom_in_by_word",
        label: "Zoom in by word",
        description: "Words zoom in from large and settle.",
        build: || {
            vec![anim(
                TextUnit::Word,
                110,
                550,
                "easeOutCubic",
                offsets(Some(0.0), None, Some(1.8), None),
            )]
        },
    },
    TextPreset {
        name: "blur_in_by_word",
        label: "Blur in by word",
        description: "Words come into focus from a blur as they fade in.",
        build: || {
            vec![anim(
                TextUnit::Word,
                90,
                600,
                "easeOutCubic",
                TextOffsets {
                    blur: Some(18.0),
                    ..offsets(Some(0.0), None, Some(1.08), None)
                },
            )]
        },
    },
    TextPreset {
        name: "glow_in_by_char",
        label: "Glow in by letter",
        description: "Letters light up warm white, then settle into their own color.",
        build: || {
            vec![anim(
                TextUnit::Char,
                35,
                700,
                "easeOutCubic",
                TextOffsets {
                    color: Some(crate::value::Color::rgba(
                        1.0,
                        235.0 / 255.0,
                        153.0 / 255.0,
                        1.0,
                    )),
                    blur: Some(6.0),
                    ..offsets(Some(0.0), None, None, None)
                },
            )]
        },
    },
    TextPreset {
        name: "fade_out_by_word",
        label: "Fade out by word",
        description: "Exit: words fade out and drift up. Set `delay` to when the exit should start.",
        build: || {
            let mut a = anim(
                TextUnit::Word,
                70,
                400,
                "easeInCubic",
                offsets(Some(0.0), Some((0.0, -30.0)), None, None),
            );
            a.direction = TextDirection::Out;
            vec![a]
        },
    },
];

pub fn text_preset(name: &str) -> Option<&'static TextPreset> {
    TEXT_PRESETS.iter().find(|p| p.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_starts_in_a_color_and_blurred_and_ends_as_it_is() {
        let a: TextAnimator = serde_json::from_value(serde_json::json!({
            "unit": "word", "stagger": "0.1s", "duration": "1s", "ease": "linear",
            "from": {"color": "#ff0000", "blur": 20}
        }))
        .unwrap();
        let at = |ms: i64| {
            unit_state(
                std::slice::from_ref(&a),
                TextUnit::Word,
                0,
                2,
                Time::from_millis(ms),
            )
        };
        let start = at(0);
        assert_eq!((start.tint.map(|(_, k)| k), start.blur), (Some(1.0), 20.0));
        let half = at(500);
        assert!(
            (half.blur - 10.0).abs() < 1e-9
                && half.tint.is_some_and(|(_, k)| (k - 0.5).abs() < 1e-9)
        );
        assert!(at(1000).is_identity());
        // A word's state on top of its letter's: blurs add up, the stronger color shows.
        let both = start.combine(half);
        assert_eq!((both.blur, both.tint.map(|(_, k)| k)), (30.0, Some(1.0)));
    }

    #[test]
    fn letters_skip_spaces_and_words_are_runs_of_letters() {
        let u = TextUnits::of("Make it\nmove");
        assert_eq!((u.chars, u.words), (10, 3));
        assert_eq!(
            u.char_of[5], 4,
            "the 'i' after the space is the fifth letter"
        );
        assert_eq!(u.word_of[8], 2, "'move' is the third word");
        let blank = TextUnits::of(" \n ");
        assert_eq!((blank.chars, blank.words), (0, 0));
    }

    fn ms(v: i64) -> Time {
        Time::from_millis(v)
    }

    #[test]
    fn a_staggered_entrance_brings_each_letter_in_after_the_one_before() {
        let a = anim(
            TextUnit::Char,
            100,
            200,
            "linear",
            offsets(Some(0.0), Some((0.0, 40.0)), None, None),
        );
        // t=0: unit 1 is starting (full offset), unit 2 has not started yet (full offset)
        assert_eq!(a.amount(0, 3, ms(0)), 1.0);
        assert_eq!(a.amount(1, 3, ms(50)), 1.0);
        // halfway through unit 1
        assert!((a.amount(0, 3, ms(100)) - 0.5).abs() < 1e-9);
        // all finished
        assert_eq!(a.amount(2, 3, ms(1000)), 0.0);
        assert_eq!(a.end(3), ms(400));

        let s = unit_state(std::slice::from_ref(&a), TextUnit::Char, 0, 3, ms(100));
        assert!((s.opacity - 0.5).abs() < 1e-9);
        assert!((s.offset.y - 20.0).abs() < 1e-9);
        assert!(
            unit_state(std::slice::from_ref(&a), TextUnit::Word, 0, 3, ms(0)).is_identity(),
            "other unit types must not be affected"
        );
    }

    #[test]
    fn a_backward_center_or_random_order_brings_every_unit_in_once() {
        let mut a = anim(TextUnit::Char, 100, 100, "linear", TextOffsets::default());
        // The place a unit comes in at: halfway into the step it starts in, it has begun to
        // move and the ones after it have not.
        let place = |a: &TextAnimator, index: usize, count: usize| {
            (0..count)
                .find(|&r| a.amount(index, count, ms(r as i64 * 100 + 50)) < 1.0)
                .unwrap()
        };
        a.order = TextOrder::Backward;
        assert_eq!(place(&a, 0, 5), 4);
        a.order = TextOrder::Center;
        assert_eq!(place(&a, 2, 5), 0);
        assert_eq!(place(&a, 0, 5), 2);
        a.order = TextOrder::Random;
        let mut ranks: Vec<usize> = (0..6).map(|i| place(&a, i, 6)).collect();
        ranks.sort();
        assert_eq!(
            ranks,
            vec![0, 1, 2, 3, 4, 5],
            "shuffled order must be a permutation"
        );
    }

    #[test]
    fn an_exit_runs_from_the_text_as_it_is_to_the_offset() {
        let mut a = anim(
            TextUnit::Word,
            0,
            100,
            "linear",
            offsets(Some(0.0), None, None, None),
        );
        a.direction = TextDirection::Out;
        assert_eq!(a.amount(0, 1, ms(0)), 0.0);
        assert_eq!(a.amount(0, 1, ms(100)), 1.0);
    }

    #[test]
    fn every_text_preset_survives_saving() {
        for p in TEXT_PRESETS {
            let json = serde_json::to_value(p.animators()).unwrap();
            let back: Vec<TextAnimator> = serde_json::from_value(json).unwrap();
            assert_eq!(back, p.animators(), "{}", p.name);
        }
        assert!(text_preset("rise_by_word").is_some());
        assert!(text_preset("missing").is_none());
    }

    #[test]
    fn a_preset_is_recognised_unnamed_and_an_edited_one_says_so() {
        let p = text_preset("rise_by_word").unwrap();
        let mut list = p.animators();
        assert_eq!(
            preset_of(&list).map(|(p, e)| (p.name, e)),
            Some(("rise_by_word", false))
        );
        // Animators saved before the name was recorded still match.
        list[0].preset = None;
        assert_eq!(
            preset_of(&list).map(|(p, e)| (p.name, e)),
            Some(("rise_by_word", false))
        );
        list[0].preset = Some("rise_by_word".into());
        list[0].stagger = ms(200);
        assert_eq!(
            preset_of(&list).map(|(p, e)| (p.name, e)),
            Some(("rise_by_word", true))
        );
        list[0].preset = None;
        assert!(preset_of(&list).is_none());
    }
}
