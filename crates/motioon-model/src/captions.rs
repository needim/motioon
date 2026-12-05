//! Captions: word-timed transcript, paging, and highlight styles; or timed lines from an
//! .srt file.
//!
//! A caption layer holds either words (automatic captions, timed relative to the layer start:
//! at any moment one "page" of a few words is on screen and the word being spoken is
//! highlighted per the style), or cues (imported subtitles: each line is shown for its own
//! time, as written; its words have no timing, so nothing is highlighted).

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::document::{FontSpec, Format, Stroke, TextAlign, TextLayer};
use crate::property::Property;
use crate::shapes::{Paint, StrokeAlign, StrokeJoin};
use crate::time::Time;
use crate::value::Color;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptionWord {
    pub text: String,
    /// When the word starts (relative to the layer start).
    pub t: Time,
    /// How long it is spoken.
    pub d: Time,
    /// An emoji shown after the word, popping in as it is spoken ("🔥").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
    /// Who says it (0, 1…): the word takes that speaker's color (`speakers`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<usize>,
}

/// How words come onto the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntranceKind {
    /// Grows from small with a little overshoot.
    #[default]
    Pop,
    /// Rises from below as it fades in.
    Rise,
    /// Comes down from above as it fades in.
    Drop,
    /// Slides in from the left.
    Slide,
    /// Fades in.
    Fade,
    /// Springs in, overshooting more than pop.
    Bounce,
}

crate::names::named!(all EntranceKind {
    Pop => "pop", "Pop", "grows from small with a little overshoot";
    Rise => "rise", "Rise", "rises from below as it fades in";
    Drop => "drop", "Drop", "comes down from above as it fades in";
    Slide => "slide", "Slide", "slides in from the left";
    Fade => "fade", "Fade", "fades in";
    Bounce => "bounce", "Bounce", "springs in, overshooting more than pop";
});

/// Which words come in together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntranceBy {
    /// Each word as it is spoken (not shown before).
    #[default]
    Word,
    /// The page's words one after the other as the page comes up.
    Page,
}

/// The entrance of caption words. In a document either a kind ("pop") or the fields.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CaptionEntrance {
    pub kind: EntranceKind,
    pub by: EntranceBy,
    /// How long one word takes to come in.
    pub duration: Time,
}

impl<'de> Deserialize<'de> for CaptionEntrance {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Kind(EntranceKind),
            Fields {
                #[serde(default)]
                kind: EntranceKind,
                #[serde(default)]
                by: EntranceBy,
                #[serde(default)]
                duration: Option<Time>,
            },
        }
        Ok(match Repr::deserialize(d)? {
            Repr::Kind(kind) => CaptionEntrance {
                kind,
                by: EntranceBy::Word,
                duration: ENTRANCE,
            },
            Repr::Fields { kind, by, duration } => CaptionEntrance {
                kind,
                by,
                duration: duration.unwrap_or(ENTRANCE),
            },
        })
    }
}

/// How long a word's entrance takes unless given.
const ENTRANCE: Time = Time(crate::time::FLICKS_PER_SECOND / 5);
/// Between two words of a page coming in together.
const ENTRANCE_STAGGER: f64 = 0.06;
/// How long an emoji takes to pop in.
const EMOJI_POP: f64 = 0.25;

/// A caption line with its own timing (a block of an .srt file): shown from `t` for `d`
/// (relative to the layer start), with its line breaks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptionCue {
    pub t: Time,
    pub d: Time,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionStyle {
    /// The spoken word is in the highlight color and grows slightly.
    #[default]
    Pop,
    /// Only the spoken word is in the highlight color.
    Highlight,
    /// Words already spoken stay in the highlight color (karaoke).
    Karaoke,
    /// A box in the highlight color behind the spoken word.
    Box,
    /// Words appear as they are spoken.
    Reveal,
}

crate::names::named!(all CaptionStyle {
    Pop => "pop", "Pop", "the spoken word in the highlight color, slightly larger";
    Highlight => "highlight", "Highlight", "the spoken word in the highlight color";
    Karaoke => "karaoke", "Karaoke", "words already spoken stay in the highlight color";
    Box => "box", "Box",
        "a box in the highlight color behind the spoken word (white text works best)";
    Reveal => "reveal", "Reveal", "words appear as they are spoken";
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptionsLayer {
    /// Word-timed transcript (automatic captions). Empty when the layer has `cues`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<CaptionWord>,
    /// Timed lines (imported .srt). When there are any, they are what is shown and `words`,
    /// `style` and `max_words` are not used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cues: Vec<CaptionCue>,
    #[serde(default)]
    pub style: CaptionStyle,
    #[serde(default = "caption_font")]
    pub font: FontSpec,
    #[serde(default = "caption_size")]
    pub size: Property<f64>,
    #[serde(default = "white")]
    pub color: Property<Color>,
    /// Highlight color (spoken word or box).
    #[serde(default = "yellow")]
    pub highlight: Property<Color>,
    /// Letter stroke (the thick outline in social media captions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Stroke>,
    /// Maximum number of words on a page.
    #[serde(default = "max_words")]
    pub max_words: u32,
    /// Line wrap width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<f64>,
    #[serde(default = "center")]
    pub align: TextAlign,
    #[serde(default = "line_height")]
    pub line_height: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uppercase: bool,
    /// Language of the transcript ("tr-TR"); used for uppercasing (i → İ).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// How words come onto the screen (none: they are there with their page).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrance: Option<CaptionEntrance>,
    /// A color for each speaker: a word with a `speaker` is in that color instead of `color`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub speakers: Vec<Color>,
}

fn caption_font() -> FontSpec {
    FontSpec {
        brand: None,
        family: "Helvetica Neue".into(),
        weight: 800.0,
        italic: false,
        own_weight: false,
    }
}
fn caption_size() -> Property<f64> {
    Property::Static(72.0)
}
fn white() -> Property<Color> {
    Property::Static(Color::WHITE)
}
fn yellow() -> Property<Color> {
    Property::Static(Color::rgba(1.0, 0.85, 0.1, 1.0))
}
fn max_words() -> u32 {
    3
}
fn center() -> TextAlign {
    TextAlign::Center
}
fn line_height() -> f64 {
    1.15
}

/// A new page starts after this much silence.
const PAGE_GAP: f64 = 0.6;
/// After speech ends, the page stays on screen this much longer.
const LINGER: f64 = 0.4;
/// Grow amount and duration for the pop style.
const POP_SCALE: f64 = 0.08;
const POP_TIME: f64 = 0.08;

/// How a word currently looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WordLook {
    pub color: Color,
    pub scale: f64,
    pub opacity: f64,
    /// Color of the box drawn behind the word.
    pub boxed: Option<Color>,
    /// Moved from its place by this much (pixels), while it comes in.
    pub offset: [f64; 2],
}

/// The page currently on screen: the text, plus each word's byte range and appearance.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptionFrame {
    pub text: String,
    pub words: Vec<(Range<usize>, WordLook)>,
}

impl CaptionsLayer {
    /// Space added between the words of a caption, as a share of the font size: captions are
    /// read at a glance.
    pub const WORD_SPACING: f64 = 0.12;
    /// The outline (`stroke`) is drawn outside the letters, with round joins, so it never
    /// eats into them.
    pub const OUTLINE: (StrokeAlign, StrokeJoin) = (StrokeAlign::Outside, StrokeJoin::Round);

    /// Captions in the default look, sized for `format`: bold white with a black outline,
    /// wrapping at 80% of its width, otherwise as a document without those fields has them.
    pub fn for_format(format: &Format, style: CaptionStyle) -> CaptionsLayer {
        let width = format.width as f64;
        let size = (width.min(format.height as f64) * 0.075).round();
        let defaults: CaptionsLayer = serde_json::from_value(serde_json::json!({}))
            .expect("every field of a captions layer has a default");
        CaptionsLayer {
            style,
            size: Property::Static(size),
            stroke: Some(Stroke {
                color: Property::Static(Color::rgba(0.0, 0.0, 0.0, 1.0)),
                width: Property::Static((size * 0.09).round()),
            }),
            max_width: Some((width * 0.8).round()),
            ..defaults
        }
    }

    /// The font size a position is worked out from: the size, or 72 when it is animated.
    pub fn placement_size(&self) -> f64 {
        match &self.size {
            Property::Static(s) => *s,
            _ => 72.0,
        }
    }

    /// A page of the captions (`frame`) as the text layer it is laid out and drawn as: its
    /// font, size, color, alignment, line height and wrap width. (The words' own looks, the
    /// outline and the word spacing are drawn on top of it: [`Self::OUTLINE`],
    /// [`Self::WORD_SPACING`].)
    pub fn text_layer(&self, frame: &CaptionFrame) -> TextLayer {
        TextLayer {
            text: frame.text.clone(),
            font: self.font.clone(),
            size: self.size.clone(),
            fills: vec![Paint::from_color(self.color.clone())],
            strokes: Vec::new(),
            stroke: Default::default(),
            align: self.align,
            line_height: self.line_height,
            letter_spacing: 0.0.into(),
            max_width: self.max_width,
            animators: Vec::new(),
            spans: Vec::new(),
            decoration: Default::default(),
            case: Default::default(),
            tabular_numbers: false,
            curve: 0.0.into(),
            path: None,
        }
    }

    /// Splits the words into pages: at most `max_words` words; a long silence or the end of a
    /// sentence starts a new page.
    pub fn pages(&self) -> Vec<Range<usize>> {
        let max = self.max_words.max(1) as usize;
        let mut pages = Vec::new();
        let mut start = 0;
        for i in 0..self.words.len() {
            let w = &self.words[i];
            let count = i + 1 - start;
            let next = self.words.get(i + 1);
            let gap = next.is_some_and(|n| (n.t - (w.t + w.d)).as_secs_f64() > PAGE_GAP);
            let sentence_end = w.text.trim_end().ends_with(['.', '!', '?', '…']);
            if next.is_none() || count >= max || gap || sentence_end {
                pages.push(start..i + 1);
                start = i + 1;
            }
        }
        pages
    }

    /// The range during which the page stays on screen: from its first word until the next page,
    /// or (if there is silence in between) until shortly after speech ends.
    fn page_span(&self, pages: &[Range<usize>], p: usize) -> (Time, Time) {
        let page = &pages[p];
        let first = &self.words[page.start];
        let last = &self.words[page.end - 1];
        let spoken_end = last.t + last.d;
        let linger = spoken_end + Time::from_secs_f64(LINGER);
        let end = match pages.get(p + 1) {
            Some(next) => {
                let next_t = self.words[next.start].t;
                if (next_t - spoken_end).as_secs_f64() > PAGE_GAP {
                    linger.min(next_t)
                } else {
                    next_t
                }
            }
            None => linger,
        };
        (first.t, end.max(spoken_end))
    }

    /// The page visible at layer-local time `local` (`None` if there is none).
    pub fn frame_at(&self, local: Time) -> Option<CaptionFrame> {
        self.frame_with(
            local,
            self.color.sample(local),
            self.highlight.sample(local),
        )
    }

    fn frame_with(&self, local: Time, color: Color, highlight: Color) -> Option<CaptionFrame> {
        if !self.cues.is_empty() {
            return self.cue_frame(local, color);
        }
        let pages = self.pages();
        let p = (0..pages.len()).find(|&p| {
            let (a, b) = self.page_span(&pages, p);
            a <= local && local < b
        })?;
        let page = pages[p].clone();
        let page_start = self.page_span(&pages, p).0;
        let size = self.size.sample(local);
        // Active word: the last word that has started (also shows the last spoken one during silence).
        let active = page.clone().rev().find(|&i| self.words[i].t <= local);

        let mut text = String::new();
        let mut words = Vec::new();
        for (n, i) in page.enumerate() {
            if !text.is_empty() {
                text.push(' ');
            }
            let display = self.display_text(&self.words[i].text);
            let range = text.len()..text.len() + display.len();
            text.push_str(&display);

            let w = &self.words[i];
            let spoken = w.t <= local;
            let is_active = Some(i) == active;
            // Its speaker's color, when the words have speakers.
            let own = w
                .speaker
                .and_then(|k| self.speakers.get(k))
                .copied()
                .unwrap_or(color);
            let mut look = WordLook {
                color: own,
                scale: 1.0,
                opacity: 1.0,
                boxed: None,
                offset: [0.0, 0.0],
            };
            match self.style {
                CaptionStyle::Pop => {
                    if is_active {
                        look.color = highlight;
                        let k = ((local - w.t).as_secs_f64() / POP_TIME).clamp(0.0, 1.0);
                        look.scale = 1.0
                            + POP_SCALE
                                * crate::easing::Easing::CubicBezier([0.34, 1.56, 0.64, 1.0])
                                    .apply(k);
                    }
                }
                CaptionStyle::Highlight => {
                    if is_active {
                        look.color = highlight;
                    }
                }
                CaptionStyle::Karaoke => {
                    if spoken {
                        look.color = highlight;
                    }
                }
                CaptionStyle::Box => {
                    if is_active {
                        look.boxed = Some(highlight);
                    }
                }
                CaptionStyle::Reveal => {
                    if !spoken {
                        look.opacity = 0.0;
                    } else if is_active {
                        look.color = highlight;
                    }
                }
            }
            if let Some(e) = &self.entrance {
                let from = match e.by {
                    EntranceBy::Word => w.t,
                    EntranceBy::Page => {
                        page_start + Time::from_secs_f64(n as f64 * ENTRANCE_STAGGER)
                    }
                };
                enter(
                    &mut look,
                    e.kind,
                    (local - from).as_secs_f64(),
                    e.duration.as_secs_f64(),
                    size,
                );
            }
            words.push((range, look));
            // The word's emoji, after it, popping in as the word is said.
            if let Some(emoji) = w.emoji.as_deref().filter(|e| !e.trim().is_empty()) {
                text.push(' ');
                let range = text.len()..text.len() + emoji.len();
                text.push_str(emoji);
                let mut look = WordLook {
                    color,
                    scale: 1.0,
                    opacity: 1.0,
                    boxed: None,
                    offset: [0.0, 0.0],
                };
                enter(
                    &mut look,
                    EntranceKind::Bounce,
                    (local - w.t).as_secs_f64(),
                    EMOJI_POP,
                    size,
                );
                words.push((range, look));
            }
        }
        Some(CaptionFrame { text, words })
    }

    /// The cues on screen at `local`, one under the other when they overlap, in the base
    /// color: their words have no timing to highlight.
    fn cue_frame(&self, local: Time, color: Color) -> Option<CaptionFrame> {
        let mut text = String::new();
        for c in self
            .cues
            .iter()
            .filter(|c| c.t <= local && local < c.t + c.d)
        {
            let shown = strip_tags(&c.text);
            if shown.trim().is_empty() {
                continue;
            }
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&self.display_text(&shown));
        }
        if text.is_empty() {
            return None;
        }
        let look = WordLook {
            color,
            scale: 1.0,
            opacity: 1.0,
            boxed: None,
            offset: [0.0, 0.0],
        };
        let mut words = Vec::new();
        let mut at = 0;
        for piece in text.split_inclusive(char::is_whitespace) {
            let word = piece.trim_end();
            if !word.is_empty() {
                words.push((at..at + word.len(), look));
            }
            at += piece.len();
        }
        Some(CaptionFrame { text, words })
    }

    /// The captions as timed lines: the cues, or for word-timed captions the pages as they
    /// are shown (each page from its first word until it leaves the screen).
    pub fn lines(&self) -> Vec<CaptionCue> {
        if !self.cues.is_empty() {
            return self.cues.clone();
        }
        let pages = self.pages();
        (0..pages.len())
            .map(|p| {
                let (a, b) = self.page_span(&pages, p);
                CaptionCue {
                    t: a,
                    d: b - a,
                    // A word's emoji stands after it, as it is shown.
                    text: self.words[pages[p].clone()]
                        .iter()
                        .map(|w| match &w.emoji {
                            Some(e) => format!("{} {e}", w.text),
                            None => w.text.clone(),
                        })
                        .collect::<Vec<_>>()
                        .join(" "),
                }
            })
            .collect()
    }

    /// The text as displayed: in upper case (by its language, see [`crate::naming::upper`])
    /// when the option is on.
    pub fn display_text(&self, word: &str) -> String {
        if !self.uppercase {
            return word.to_string();
        }
        word.chars()
            .flat_map(|c| crate::naming::upper(c, self.language.as_deref()))
            .collect()
    }

    /// When the words end (for adjusting the layer duration).
    pub fn end(&self) -> Time {
        if !self.cues.is_empty() {
            return self
                .cues
                .iter()
                .map(|c| c.t + c.d)
                .max()
                .unwrap_or(Time::ZERO);
        }
        let pages = self.pages();
        if pages.is_empty() {
            return Time::ZERO;
        }
        self.page_span(&pages, pages.len() - 1).1
    }

    /// The transcript as plain text (words separated by spaces; cues one per line).
    pub fn transcript(&self) -> String {
        if !self.cues.is_empty() {
            return self
                .cues
                .iter()
                .map(|c| c.text.replace('\n', " "))
                .collect::<Vec<_>>()
                .join("\n");
        }
        self.words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Retypes line `index` as the captions show it (a page of words, or a cue), keeping its
    /// time: the same number of words keep their own times, a different number share the
    /// line's time by length. An empty text takes the line out. `false` if there is no such
    /// line.
    pub fn retext_line(&mut self, index: usize, text: &str) -> bool {
        if !self.cues.is_empty() {
            if index >= self.cues.len() {
                return false;
            }
            if text.trim().is_empty() {
                self.cues.remove(index);
            } else {
                self.cues[index].text = text.trim().to_string();
            }
            return true;
        }
        let Some(range) = self.pages().get(index).cloned() else {
            return false;
        };
        let mut page = CaptionsLayer {
            words: self.words[range.clone()].to_vec(),
            ..self.clone()
        };
        let words = if text.split_whitespace().next().is_none() {
            Vec::new()
        } else {
            page.retext(text);
            page.words
        };
        self.words.splice(range, words);
        true
    }

    /// Corrects the words' text while keeping the timing. If the word count is unchanged, replaces
    /// word by word; otherwise the old time range is distributed proportionally across the new words.
    pub fn retext(&mut self, text: &str) {
        // A piece that is only emoji belongs to the word before it.
        let mut new: Vec<(&str, Option<String>)> = Vec::new();
        for piece in text.split_whitespace() {
            match new.last_mut() {
                Some((_, emoji)) if is_emoji(piece) => {
                    *emoji = Some(match emoji.take() {
                        Some(e) => format!("{e}{piece}"),
                        None => piece.to_string(),
                    })
                }
                _ => new.push((piece, None)),
            }
        }
        if new.is_empty() || self.words.is_empty() {
            return;
        }
        if new.len() == self.words.len() {
            for (w, (n, emoji)) in self.words.iter_mut().zip(new) {
                w.text = n.to_string();
                w.emoji = emoji;
            }
            return;
        }
        // Redistribute the times by character length.
        let start = self.words[0].t;
        let last = self.words.last().expect("not empty");
        let total = (last.t + last.d - start).as_secs_f64().max(0.01);
        let chars: usize = new.iter().map(|(w, _)| w.chars().count().max(1)).sum();
        let mut at = 0.0;
        self.words = new
            .into_iter()
            .map(|(n, emoji)| {
                let share = total * n.chars().count().max(1) as f64 / chars as f64;
                let w = CaptionWord {
                    text: n.to_string(),
                    t: start + Time::from_secs_f64(at),
                    d: Time::from_secs_f64(share * 0.9),
                    emoji,
                    speaker: None,
                };
                at += share;
                w
            })
            .collect();
    }
}

/// Whether a piece of typed text is an emoji (or several) rather than a word: no letters or
/// digits, and a pictograph or symbol in it.
fn is_emoji(piece: &str) -> bool {
    !piece.chars().any(char::is_alphanumeric) && piece.chars().any(|c| c as u32 >= 0x2190)
}

/// The text of an .srt line without its formatting tags (`<i>`, `</b>`, `<font ...>`,
/// `{\an8}`), which a player reads but does not show.
fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let close = match c {
            '<' if chars
                .peek()
                .is_some_and(|n| n.is_ascii_alphabetic() || *n == '/') =>
            {
                '>'
            }
            '{' if chars.peek() == Some(&'\\') => '}',
            _ => {
                out.push(c);
                continue;
            }
        };
        for n in chars.by_ref() {
            if n == close {
                break;
            }
        }
    }
    out
}

/// A word `since` seconds into an entrance of `len` seconds (before it: not shown yet).
fn enter(look: &mut WordLook, kind: EntranceKind, since: f64, len: f64, size: f64) {
    if since < 0.0 {
        look.opacity = 0.0;
        return;
    }
    let k = if len > 0.0 {
        (since / len).clamp(0.0, 1.0)
    } else {
        1.0
    };
    if k >= 1.0 {
        return;
    }
    let out = crate::easing::Easing::CubicBezier([0.22, 1.0, 0.36, 1.0]).apply(k);
    let back =
        |overshoot: f64| crate::easing::Easing::CubicBezier([0.34, overshoot, 0.64, 1.0]).apply(k);
    let fade = (k * 2.5).min(1.0);
    match kind {
        EntranceKind::Pop => {
            look.scale *= 0.4 + 0.6 * back(1.56);
            look.opacity *= fade;
        }
        EntranceKind::Bounce => {
            look.scale *= 0.2 + 0.8 * back(2.2);
            look.opacity *= fade;
        }
        EntranceKind::Rise => {
            look.offset[1] += (1.0 - out) * size * 0.5;
            look.opacity *= out;
        }
        EntranceKind::Drop => {
            look.offset[1] -= (1.0 - out) * size * 0.5;
            look.opacity *= out;
        }
        EntranceKind::Slide => {
            look.offset[0] -= (1.0 - out) * size * 0.8;
            look.opacity *= out;
        }
        EntranceKind::Fade => look.opacity *= out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(words: &[(&str, f64, f64)]) -> CaptionsLayer {
        serde_json::from_value(serde_json::json!({
            "words": words.iter().map(|(t, a, d)| serde_json::json!({"text": t, "t": format!("{a}s"), "d": format!("{d}s")})).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    #[test]
    fn each_speaker_has_a_color_and_the_spoken_word_still_its_highlight() {
        let mut l = layer(&[("hi", 0.0, 0.3), ("there", 0.4, 0.3), ("you", 0.8, 0.3)]);
        l.style = CaptionStyle::Highlight;
        l.speakers = vec![
            Color::rgba(1.0, 0.0, 0.0, 1.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ];
        l.words[0].speaker = Some(0);
        l.words[1].speaker = Some(1);
        let f = l.frame_at(Time::from_secs_f64(0.9)).unwrap();
        let colors: Vec<Color> = f.words.iter().map(|(_, look)| look.color).collect();
        assert_eq!(colors[0], l.speakers[0]);
        assert_eq!(colors[1], l.speakers[1]);
        // "you" has no speaker and is the one being said: the highlight.
        assert_eq!(colors[2], l.highlight.sample(Time::ZERO));
    }

    #[test]
    fn words_come_in_as_they_are_said_and_their_emoji_after_them() {
        let mut l = layer(&[("so", 0.0, 0.3), ("hot", 0.4, 0.3), ("today", 0.8, 0.4)]);
        l.words[1].emoji = Some("🔥".into());
        l.entrance = serde_json::from_value(serde_json::json!("rise")).unwrap();
        let look = |l: &CaptionsLayer, at: f64, word: &str| {
            let f = l.frame_at(Time::from_secs_f64(at)).unwrap();
            let (_, look) = f
                .words
                .iter()
                .find(|(r, _)| &f.text[r.clone()] == word)
                .cloned()
                .unwrap();
            (f.text.clone(), look)
        };
        // The emoji stands after its word.
        let (text, before) = look(&l, 0.2, "hot");
        assert_eq!(text, "so hot 🔥 today");
        assert_eq!(before.opacity, 0.0, "not said yet");
        assert_eq!(look(&l, 0.2, "🔥").1.opacity, 0.0);
        // Coming in: below its place and fading in; then in place.
        let (_, coming) = look(&l, 0.45, "hot");
        assert!(
            coming.offset[1] > 0.0 && coming.opacity > 0.0 && coming.opacity < 1.0,
            "{coming:?}"
        );
        assert_eq!(look(&l, 0.7, "hot").1.offset, [0.0, 0.0]);
        assert!(look(&l, 0.75, "🔥").1.opacity > 0.9);
        // By page: all of the page's words come in one after the other from its start.
        l.entrance =
            serde_json::from_value(serde_json::json!({"kind": "pop", "by": "page"})).unwrap();
        let (_, last) = look(&l, 0.2, "today");
        assert!(last.opacity > 0.0, "{last:?}");
        // Written back as the fields.
        let json = serde_json::to_value(&l).unwrap();
        assert_eq!(json["entrance"]["kind"], "pop");
        assert_eq!(json["words"][1]["emoji"], "🔥");
        assert!(json["words"][0].get("emoji").is_none());
        // The transcript shows the emoji after its word, and typing one after a word gives
        // it that word.
        assert_eq!(l.lines()[0].text, "so hot 🔥 today");
        assert!(l.retext_line(0, "so hot today 😍"));
        let emoji: Vec<Option<&str>> = l.words.iter().map(|w| w.emoji.as_deref()).collect();
        assert_eq!(emoji, vec![None, None, Some("😍")]);
        assert!(!is_emoji("-") && !is_emoji("2x") && is_emoji("🔥🔥"));
    }

    #[test]
    fn pages_break_on_count_gap_and_sentence_end() {
        let l = layer(&[
            ("Hello.", 0.0, 0.5),
            ("this", 0.6, 0.2),
            ("is", 0.8, 0.2),
            ("a", 1.0, 0.4),
            ("video", 1.4, 0.4),
            ("later", 3.0, 0.4),
        ]);
        assert_eq!(l.pages(), vec![0..1, 1..4, 4..5, 5..6]);
        // During silence the page stays briefly, then disappears.
        assert!(l.frame_at(Time::from_secs_f64(2.0)).is_some());
        assert!(l.frame_at(Time::from_secs_f64(2.5)).is_none());
        assert_eq!(l.frame_at(Time::from_secs_f64(3.1)).unwrap().text, "later");
    }

    #[test]
    fn the_word_being_said_is_highlighted_and_larger() {
        let l = layer(&[("one", 0.0, 0.3), ("two", 0.3, 0.3), ("three", 0.6, 0.3)]);
        let f = l.frame_at(Time::from_secs_f64(0.45)).unwrap();
        assert_eq!(f.text, "one two three");
        assert_eq!(&f.text[f.words[1].0.clone()], "two");
        let yellow = l.highlight.sample(Time::ZERO);
        assert_eq!(f.words[1].1.color, yellow);
        assert_ne!(f.words[0].1.color, yellow);
        assert!(f.words[1].1.scale > 1.0);
    }

    #[test]
    fn turkish_captions_upper_case_by_turkish_rules_and_retyped_words_keep_their_order() {
        let mut l = layer(&[("istanbul", 0.0, 0.5), ("ılık", 0.5, 0.5)]);
        l.uppercase = true;
        l.language = Some("tr-TR".into());
        assert_eq!(l.frame_at(Time::ZERO).unwrap().text, "İSTANBUL ILIK");
        l.retext("İstanbul çok ılık");
        assert_eq!(l.words.len(), 3);
        assert_eq!(l.words[0].t, Time::ZERO);
        assert!(l.words[2].t > l.words[1].t);
    }

    fn cues(list: &[(f64, f64, &str)]) -> CaptionsLayer {
        let mut l = layer(&[]);
        l.cues = list
            .iter()
            .map(|&(t, d, text)| CaptionCue {
                t: Time::from_secs_f64(t),
                d: Time::from_secs_f64(d),
                text: text.into(),
            })
            .collect();
        l
    }

    #[test]
    fn cues_show_for_their_own_time_with_their_line_breaks() {
        let l = cues(&[
            (1.0, 1.0, "İlk satır,\n<i>ikinci</i> satır"),
            (3.0, 2.0, "boşluktan sonra"),
            (4.0, 2.0, "üst üste"),
        ]);
        assert!(l.frame_at(Time::from_secs_f64(0.5)).is_none());
        let f = l.frame_at(Time::from_secs_f64(1.5)).unwrap();
        assert_eq!(f.text, "İlk satır,\nikinci satır");
        // Nothing is highlighted: the words have no timing.
        assert!(
            f.words
                .iter()
                .all(|(_, look)| look.color == l.color.sample(Time::ZERO))
        );
        // The gap stays empty; overlapping cues are stacked.
        assert!(l.frame_at(Time::from_secs_f64(2.5)).is_none());
        assert_eq!(
            l.frame_at(Time::from_secs_f64(4.5)).unwrap().text,
            "boşluktan sonra\nüst üste"
        );
        assert_eq!(l.end(), Time::from_secs_f64(6.0));
        assert_eq!(l.lines().len(), 3);
    }

    #[test]
    fn word_captions_become_lines_as_their_pages_are_shown() {
        let l = layer(&[
            ("one", 0.0, 0.3),
            ("two", 0.3, 0.3),
            ("three", 0.6, 0.3),
            ("later", 3.0, 0.4),
        ]);
        let lines = l.lines();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "one two three");
        assert_eq!(lines[0].t, Time::ZERO);
        // The page stays a moment after the last word, then the next starts at its first word.
        assert_eq!(lines[0].t + lines[0].d, Time::from_secs_f64(1.3));
        assert_eq!(lines[1].t, Time::from_secs_f64(3.0));
    }

    #[test]
    fn cues_survive_saving_and_loading() {
        let l = cues(&[(0.5, 1.25, "iki\nsatır")]);
        let json = serde_json::to_value(&l).unwrap();
        assert!(json.get("words").is_none(), "{json}");
        let back: CaptionsLayer = serde_json::from_value(json).unwrap();
        assert_eq!(back.cues, l.cues);
        assert!(back.words.is_empty());
    }

    #[test]
    fn a_line_is_retyped_and_keeps_its_time() {
        let w = |text: &str, t: f64, d: f64| CaptionWord {
            text: text.into(),
            t: Time::from_secs_f64(t),
            d: Time::from_secs_f64(d),
            emoji: None,
            speaker: None,
        };
        let mut c = CaptionsLayer {
            words: vec![
                w("helo", 0.0, 0.3),
                w("wrld", 0.3, 0.3),
                w("again", 2.0, 0.4),
            ],
            max_words: 2,
            ..serde_json::from_value(serde_json::json!({})).unwrap()
        };
        assert_eq!(c.pages().len(), 2);
        // Same count: each word keeps its time.
        assert!(c.retext_line(0, "hello world"));
        assert_eq!(
            (c.words[0].text.as_str(), c.words[1].t),
            ("hello", Time::from_secs_f64(0.3))
        );
        // More words: they share the line's time, and the next line is untouched.
        assert!(c.retext_line(0, "hello there world"));
        assert_eq!(c.words.len(), 4);
        assert!(c.words[2].t + c.words[2].d <= Time::from_secs_f64(0.6));
        assert_eq!(c.words[3].text, "again");
        // Empty: the line goes (the last one; three words made the first line two pages).
        let last = c.pages().len() - 1;
        assert!(c.retext_line(last, " "));
        assert!(c.words.iter().all(|w| w.text != "again"));
        assert!(!c.retext_line(9, "x"));
    }
}
