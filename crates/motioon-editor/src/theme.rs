//! Visual language: color tokens and small shared components.
//!
//! Reference: beautifului.dev — slightly cool grays; thin borders; a single accent; pill-shaped
//! segmented controls; 12–13 px text, calm hierarchy. Following Apple's HIG, the colors follow the
//! system: light / dark appearance, the accent color and "Increase contrast" (see `system.rs`);
//! text keeps at least 4.5:1 contrast.

use gpui::{AnyElement, FontWeight, Rgba, SharedString, Svg, div, prelude::*, px, rgb, rgba, svg};
use gpui_kit::component::tab::{Tab, TabBar};

// ---- Appearance (follows the system, HIG) ----

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static DARK: AtomicBool = AtomicBool::new(true);
static HIGH_CONTRAST: AtomicBool = AtomicBool::new(false);
static REDUCE_MOTION: AtomicBool = AtomicBool::new(false);
/// The system accent color (0xRRGGBB); `NO_ACCENT` until read.
static ACCENT: AtomicU32 = AtomicU32::new(NO_ACCENT);
const NO_ACCENT: u32 = u32::MAX;

/// The system settings the colors follow: light / dark appearance, "Increase contrast",
/// "Reduce motion" and the accent color. Returns whether anything changed.
pub fn set_system(
    dark: bool,
    high_contrast: bool,
    reduce_motion: bool,
    accent: Option<u32>,
) -> bool {
    let accent = accent.unwrap_or(NO_ACCENT);
    // `|` (not `||`): every value is stored.
    (DARK.swap(dark, Ordering::Relaxed) != dark)
        | (HIGH_CONTRAST.swap(high_contrast, Ordering::Relaxed) != high_contrast)
        | (REDUCE_MOTION.swap(reduce_motion, Ordering::Relaxed) != reduce_motion)
        | (ACCENT.swap(accent, Ordering::Relaxed) != accent)
}

pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

/// "Reduce motion" (Accessibility): UI animations (spinners, shimmer, smooth scrolling) stop.
/// `system::refresh` hands the same value to gpui (`App::set_reduce_motion`), which gpui's
/// animations and gpui-kit's components read; this copy is for code that has no `App`.
pub fn reduce_motion() -> bool {
    REDUCE_MOTION.load(Ordering::Relaxed)
}

fn high_contrast() -> bool {
    HIGH_CONTRAST.load(Ordering::Relaxed)
}

fn pick(dark: u32, light: u32) -> Rgba {
    rgb(if is_dark() { dark } else { light })
}

/// A color with a dark and a light value: the one source for a token that other colors are
/// computed from (the accent text is checked against the surfaces).
#[derive(Clone, Copy)]
struct Tone {
    dark: u32,
    light: u32,
}

impl Tone {
    const fn of(self, dark: bool) -> u32 {
        if dark { self.dark } else { self.light }
    }
    fn now(self) -> Rgba {
        rgb(self.of(is_dark()))
    }
}

fn with_alpha(c: u32, a: u8) -> Rgba {
    rgba((c << 8) | a as u32)
}

/// Mixes `c` towards `to` by `t` (0..1).
fn mix(c: u32, to: u32, t: f32) -> u32 {
    let ch = |v: u32, s: u32| ((v >> s) & 0xff) as f32;
    let m = |s: u32| (ch(c, s) + (ch(to, s) - ch(c, s)) * t).round() as u32;
    (m(16) << 16) | (m(8) << 8) | m(0)
}

/// The accent as 0xRRGGBB: the system accent color if known, else blue.
fn accent_rgb() -> u32 {
    match ACCENT.load(Ordering::Relaxed) {
        NO_ACCENT => {
            if is_dark() {
                0x3d9aff
            } else {
                0x0a6cff
            }
        }
        c => c,
    }
}

// ---- Surfaces ----
const BG: Tone = Tone {
    dark: 0x151618,
    light: 0xececee,
};
const SURFACE: Tone = Tone {
    dark: 0x1b1c1e,
    light: 0xf7f7f8,
};
const CARD: Tone = Tone {
    dark: 0x232427,
    light: 0xebebee,
};
const RAISED: Tone = Tone {
    dark: 0x2b2c2f,
    light: 0xffffff,
};
const SELECTED: Tone = Tone {
    dark: 0x3d3f44,
    light: 0xffffff,
};
const HOVER: Tone = Tone {
    dark: 0x313236,
    light: 0xe0e0e4,
};
const PRESSED: Tone = Tone {
    dark: 0x3b3c41,
    light: 0xd3d3d8,
};
/// The agent bar: a card in the dark look; white (a raised surface) in the light one, where a
/// card's gray is the window's own and the bar would not show.
const BAR: Tone = Tone {
    dark: CARD.dark,
    light: RAISED.light,
};
/// A chip on the agent bar: the surface a step off [`BAR`] in either look.
const BAR_CHIP: Tone = Tone {
    dark: RAISED.dark,
    light: CARD.light,
};
/// Between list rows: a card's gray in the dark look, a line lighter than a card in the light.
const DIVIDER: Tone = Tone {
    dark: CARD.dark,
    light: 0xe6e6ea,
};
/// The alpha of [`accent_bg_strong`] over the surface under it.
const ACCENT_BG_STRONG_ALPHA: (u8, u8) = (0x4d, 0x40);

/// Window background (around the canvas).
pub fn bg() -> Rgba {
    BG.now()
}
/// Panels (toolbar, inspector, timeline).
pub fn surface() -> Rgba {
    SURFACE.now()
}
/// Card, field, button background.
pub fn card() -> Rgba {
    CARD.now()
}
/// The agent bar ([`BAR`]).
pub fn bar_bg() -> Rgba {
    BAR.now()
}
/// A chip on the agent bar (what the words are about): a step off [`bar_bg`].
pub fn bar_chip() -> Rgba {
    BAR_CHIP.now()
}
/// One level up (selected segment, dropdown menu).
pub fn raised() -> Rgba {
    RAISED.now()
}
/// Background of the selected item in segmented controls (noticeably lighter than the container).
pub fn selected() -> Rgba {
    SELECTED.now()
}
pub fn hover() -> Rgba {
    HOVER.now()
}
/// Background of a control while the mouse is down on it (a step past `hover`).
pub fn pressed() -> Rgba {
    PRESSED.now()
}
pub fn border() -> Rgba {
    if high_contrast() {
        pick(0x6a6d74, 0x8e8e93)
    } else {
        pick(0x2e3033, 0xd9d9de)
    }
}
/// Edge of a control that has to be seen on any surface even when empty (an unticked
/// checkbox): `border` is made to almost disappear on popovers and cards.
pub fn control_border() -> Rgba {
    if high_contrast() {
        pick(0x9a9da4, 0x6c6c72)
    } else {
        pick(0x5c5f66, 0xb0b0b6)
    }
}
/// A label or a small button laid over a picture (a card's kind, size, play-large button):
/// dark and the same in either look, since the picture under it is.
pub fn picture_chip() -> Rgba {
    rgba(0x151618d1)
}
/// Text and icons on a [`picture_chip`].
pub fn on_picture_chip() -> Rgba {
    rgb(0xf2f3f4)
}
/// The warm paper a logo for light grounds is shown on, and the text drawn on dark grounds.
pub const LIGHT_GROUND: u32 = motioon_model::PAPER_RGB;
/// The near-black a logo for dark grounds is shown on, and the text drawn on light grounds.
pub const DARK_GROUND: u32 = motioon_model::INK_RGB;
pub fn light_ground() -> Rgba {
    rgb(LIGHT_GROUND)
}
pub fn dark_ground() -> Rgba {
    rgb(DARK_GROUND)
}
/// A ground's color at half strength (a hint drawn on the other ground).
pub fn half(ground: u32) -> Rgba {
    with_alpha(ground, 0x80)
}
/// Backdrop dimming the window behind a modal overlay (command palette, shortcuts).
pub fn scrim() -> Rgba {
    if is_dark() {
        rgba(0x00000066)
    } else {
        rgba(0x0000002e)
    }
}

/// Very subtle divider (between list rows).
pub fn divider() -> Rgba {
    DIVIDER.now()
}

// ---- Text ----
// Text colors keep at least 4.5:1 contrast on panels and cards (HIG / WCAG AA for small text);
// `disabled` is for unavailable controls, where lower contrast is expected.
pub fn fg() -> Rgba {
    pick(0xf2f3f4, 0x1d1d1f)
}
pub fn fg2() -> Rgba {
    pick(0xc8cacf, 0x3a3a3f)
}
pub fn muted() -> Rgba {
    if high_contrast() {
        return fg2();
    }
    pick(0x9a9da4, 0x5c5c62)
}
/// Tertiary text (hints, units, captions).
pub fn faint() -> Rgba {
    if high_contrast() {
        return pick(0xb4b7bd, 0x4a4a50);
    }
    pick(0x878a91, 0x6c6c72)
}
/// Unavailable controls (disabled buttons and icons).
pub fn disabled() -> Rgba {
    pick(0x5f6268, 0xa8a8ad)
}

// ---- Accent and states ----
pub fn accent() -> Rgba {
    rgb(accent_rgb())
}
pub fn accent_hover() -> Rgba {
    rgb(mix(
        accent_rgb(),
        if is_dark() { 0xffffff } else { 0x000000 },
        0.12,
    ))
}
/// Accent button while the mouse is down on it (darker, like macOS).
pub fn accent_pressed() -> Rgba {
    rgb(mix(
        accent_rgb(),
        0x000000,
        if is_dark() { 0.12 } else { 0.18 },
    ))
}
/// Keyboard focus ring around a field (macOS style: a soft accent band outside the border).
pub fn focus_ring() -> Rgba {
    with_alpha(accent_rgb(), if is_dark() { 0x80 } else { 0x66 })
}
/// Text in the accent color (readable on the panels).
pub fn accent_text() -> Rgba {
    rgb(accent_text_rgb(accent_rgb(), is_dark()))
}

/// A document color (a design system value, a fill) as the window draws it. The one way a
/// model `Color` becomes a gpui color; [`to_doc_color`] is the way back.
pub fn doc_color(c: &motioon_model::Color) -> Rgba {
    gpui::Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

/// A gpui color as a document color (a palette swatch the person picks).
pub fn to_doc_color(c: Rgba) -> motioon_model::Color {
    motioon_model::Color::rgba(c.r, c.g, c.b, c.a)
}

/// A color written `#rrggbb[aa]` (a preset, a value typed as text) as the window draws it; one
/// that does not parse is drawn black.
pub fn hex_color(hex: &str) -> Rgba {
    doc_color(&hex.parse().unwrap_or(motioon_model::Color::BLACK))
}

/// The more legible of the two inks ([`motioon_model::Color::ink`]).
pub fn ink_on(bg: Rgba) -> Rgba {
    doc_color(&to_doc_color(bg).ink())
}

fn luminance(c: Rgba) -> f32 {
    to_doc_color(c).luminance()
}

/// The grounds accent text is drawn on: every surface, and a card under the strong accent tint.
fn accent_text_surfaces(accent: u32, dark: bool) -> [u32; 8] {
    let [bg, panel, card, raised, selected, hover, pressed] =
        [BG, SURFACE, CARD, RAISED, SELECTED, HOVER, PRESSED].map(|t| t.of(dark));
    let alpha = if dark {
        ACCENT_BG_STRONG_ALPHA.0
    } else {
        ACCENT_BG_STRONG_ALPHA.1
    };
    [
        bg,
        panel,
        card,
        raised,
        selected,
        hover,
        pressed,
        mix(card, accent, alpha as f32 / 255.),
    ]
}

fn accent_text_rgb(accent: u32, dark: bool) -> u32 {
    let to = if dark { 0xffffff } else { 0x000000 };
    let grounds = accent_text_surfaces(accent, dark).map(|surface| luminance(rgb(surface)));
    let readable = |color| {
        let ink = luminance(rgb(color));
        grounds
            .iter()
            .all(|ground| (ink.max(*ground) + 0.05) / (ink.min(*ground) + 0.05) >= 4.5)
    };
    let mut low = if dark { 0.45 } else { 0.2 };
    let initial = mix(accent, to, low);
    if readable(initial) {
        return initial;
    }
    // Keep the accent hue and the existing treatment when it is already legible. Only
    // text moves farther toward its ink color; fills and focus rings keep the accent.
    let mut high = 1.;
    for _ in 0..10 {
        let mid = (low + high) / 2.;
        if readable(mix(accent, to, mid)) {
            high = mid;
        } else {
            low = mid;
        }
    }
    mix(accent, to, high)
}

/// Accent-tinted background (selected row, chip).
pub fn accent_bg() -> Rgba {
    with_alpha(accent_rgb(), if is_dark() { 0x26 } else { 0x1f })
}
// ---- Menus ----

/// The room between the rows of a menu, so the row chosen and the one under the pointer never
/// run together.
pub const MENU_GAP: f32 = 1.;

/// The fill of a menu's chosen row: the accent, faintly, never the gray of the row under the
/// pointer ([`hover`]).
pub fn menu_selected() -> Rgba {
    accent_bg()
}

/// The chosen row under the pointer: a step past [`menu_selected`].
pub fn menu_selected_hover() -> Rgba {
    with_alpha(accent_rgb(), if is_dark() { 0x3a } else { 0x30 })
}

/// A menu's rows in a column, [`MENU_GAP`] apart. Inside a menu that scrolls, the column
/// keeps each row its height (a scrolling flex column shrinks its children).
pub fn menu_rows(rows: impl IntoIterator<Item = impl IntoElement>) -> gpui::Div {
    div().flex().flex_col().gap(px(MENU_GAP)).children(rows)
}

/// A menu row's fill: the chosen one ([`menu_selected`]) set apart from the one under the
/// pointer ([`hover`]); pressed, a step past either.
pub fn menu_row_fill<E: gpui::InteractiveElement + Styled>(el: E, selected: bool) -> E {
    if selected {
        el.bg(menu_selected())
            .hover(|s| s.bg(menu_selected_hover()))
    } else {
        el.hover(|s| s.bg(hover()))
    }
}

pub fn accent_bg_strong() -> Rgba {
    let (dark, light) = ACCENT_BG_STRONG_ALPHA;
    with_alpha(accent_rgb(), if is_dark() { dark } else { light })
}
pub fn success() -> Rgba {
    pick(0x3cbb72, 0x1f8f4f)
}
pub fn success_bg() -> Rgba {
    if is_dark() {
        rgba(0x3cbb7226)
    } else {
        rgba(0x1f8f4f1f)
    }
}
pub fn warn() -> Rgba {
    pick(0xf5b544, 0xb26b00)
}
pub fn warn_bg() -> Rgba {
    if is_dark() {
        rgba(0xf5b5441f)
    } else {
        rgba(0xb26b001f)
    }
}
pub fn danger() -> Rgba {
    pick(0xee5c61, 0xd63a40)
}
pub fn danger_text() -> Rgba {
    pick(0xf7a3a6, 0xb4262c)
}
pub fn danger_bg() -> Rgba {
    if is_dark() {
        rgba(0xee5c6126)
    } else {
        rgba(0xd63a401f)
    }
}
/// Keyframe diamonds.
pub fn keyframe() -> Rgba {
    pick(0xb7bac0, 0x5f6268)
}
/// Timeline markers (purple: distinct from keyframes, rhythm and the playhead).
pub fn marker() -> Rgba {
    pick(0xa78bfa, 0x7c4dff)
}
/// Canvas smart guides and ⌥ distance lines (magenta, distinct from the accent selection frame
/// and the yellow safe area). Also the label pills' background: white text on it keeps 5.7:1.
pub fn canvas_guide() -> Rgba {
    pick(0xe0245e, 0xe0245e)
}
/// The outline, handles and size tag of the layer selected on the canvas.
pub fn canvas_selection() -> Rgba {
    pick(0x0d99ff, 0x0d99ff)
}
/// Guide line showing the moment the magnet snapped to: the safe area's yellow in the dark
/// look, a deeper one on light panels.
pub fn snap_guide() -> Rgba {
    pick(SAFE_AREA, 0xd9a400)
}
/// Text selection background.
pub fn selection() -> Rgba {
    with_alpha(accent_rgb(), if is_dark() { 0x55 } else { 0x40 })
}
/// Keyframe summary on the layer row: faded amber so it is not confused with the
/// white edge handles.
pub fn keyframe_summary(selected: bool) -> Rgba {
    match (is_dark(), selected) {
        (true, true) => rgba(0xf5b544b3),
        (true, false) => rgba(0xf5b54473),
        (false, true) => rgba(0xc27c00e6),
        (false, false) => rgba(0xc27c00a6),
    }
}

/// A layer's bar on the timeline (unselected).
pub fn track_bar() -> Rgba {
    pick(0x2b2c2f, 0xdcdce2)
}

/// Text and icons on a saturated fill: the accent, danger, success, the canvas marks
/// ([`canvas_guide`], [`canvas_selection`]) and a light-on-dark marker playhead.
pub fn on_accent() -> Rgba {
    rgb(0xffffff)
}
/// Text and icons on a light fill that is not the theme's ([`warn`], a light marker color).
pub fn on_light_fill() -> Rgba {
    rgb(0x111111)
}
/// The ink of a light marker color's playhead glyph (yellow, green, teal).
pub fn on_marker_light() -> Rgba {
    rgb(0x1a1a1a)
}
/// The knob of a switch or a slider, the same in either look.
pub fn thumb() -> Rgba {
    rgb(0xffffff)
}

// ---- Handles over pictures ----
// Drawn over the canvas and the timeline's thumbnails, so the same in either look.

/// The fill of a drag handle (a layer's corners on the canvas, a timeline bar's trim pills).
pub fn handle_fill() -> Rgba {
    rgb(0xffffff)
}
/// The dark edge of a trim pill, so it shows on light pictures too.
pub fn handle_edge() -> Rgba {
    rgba(0x000000b3)
}
/// The band behind a trim pill while the pointer is over it.
pub fn handle_hover() -> Rgba {
    rgba(0xffffff33)
}
/// The inside of a fade handle's ring.
pub fn fade_handle_fill() -> Rgba {
    rgb(0x0b1220)
}
/// What a fade takes away, darkened on the bar.
pub fn fade_shade() -> Rgba {
    rgba(0x000000a6)
}
/// A fade's arc on the bar.
pub fn fade_arc() -> Rgba {
    rgba(0xffffffd9)
}
/// The rotate cursor (own drawing): its arrow and the light edge around it.
pub fn cursor_ink() -> Rgba {
    rgb(0x111111)
}
pub fn cursor_halo() -> Rgba {
    rgb(0xffffff)
}
/// A small button laid over a thumbnail (an attachment's remove): darker than
/// [`picture_chip`], since the thumbnail is small and busy.
pub fn picture_badge() -> Rgba {
    rgba(0x000000aa)
}
/// The icon on a [`picture_badge`].
pub fn on_picture_badge() -> Rgba {
    rgb(0xffffff)
}

// ---- Previews ----

/// The ground of a caption look's preview: dark in either look, since the captions it shows
/// are made for video.
pub fn caption_look_bg() -> Rgba {
    rgb(0x2a2b2f)
}
pub fn caption_look_hover() -> Rgba {
    rgb(0x34353a)
}
/// The grounds a component is previewed on (`component_preview::Ground`).
pub fn preview_dark() -> Rgba {
    rgb(0x111214)
}
pub fn preview_light() -> Rgba {
    rgb(0xf5f5f6)
}
/// The two squares of the transparency checkerboard behind a component preview.
pub fn preview_checker() -> (Rgba, Rgba) {
    (rgb(0xffffff), rgb(0xd9d9dc))
}

// ---- Metrics ----
pub const RADIUS: f32 = 8.0;
pub const RADIUS_LG: f32 = 12.0;
pub const TEXT_SM: f32 = 12.0;
pub const TEXT_XS: f32 = 11.5;
pub const MONO: &str = "Menlo";

/// Applies the digit font to an element that shows numbers: the same Menlo as the toolbar duration.
/// Menlo is monospaced, so digits are tabular: the width does not jump when the value changes.
pub fn num<E: Styled>(e: E) -> E {
    e.font_family(MONO)
}

/// Draws numbers inside text with the digit font and the rest with the UI font
/// ("4 steps · 12s"). Color, size and weight come from the parent (hover included).
pub fn mixed(text: impl AsRef<str>) -> gpui::Div {
    let chars: Vec<char> = text.as_ref().chars().collect();
    let numeric = |i: usize| -> bool {
        let c = chars[i];
        c.is_ascii_digit()
            || (matches!(c, '.' | ',' | ':' | '×')
                && i > 0
                && chars[i - 1].is_ascii_digit()
                && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()))
    };
    let mut parts: Vec<(bool, String)> = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        let is_num = numeric(i);
        match parts.last_mut() {
            Some((n, s)) if *n == is_num => s.push(c),
            _ => parts.push((is_num, c.to_string())),
        }
    }
    div()
        .flex()
        .items_baseline()
        .whitespace_nowrap()
        .children(parts.into_iter().map(|(is_num, s)| {
            // Spaces are turned into margins so they are not lost at run boundaries.
            let lead = s.starts_with(' ');
            let trail = s.ends_with(' ');
            let d = div()
                .when(lead, |d| d.pl(px(3.5)))
                .when(trail, |d| d.pr(px(3.5)))
                .child(s.trim().to_string());
            if is_num { num(d) } else { d }
        }))
}

// ---- Components ----

/// A pill-shaped choice standing on its own (not in a strip): gpui-kit's ghost `Button`,
/// selected or not. The selected one is one level up, the others muted.
pub fn pill(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    selected: bool,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::{Selectable as _, button::ButtonVariants as _};
    let label: SharedString = label.into();
    gpui_kit::component::button::Button::new(gpui::ElementId::Name(id.into()))
        .ghost()
        .selected(selected)
        .key_context(PRESSABLE)
        .accessibility_label(label.clone())
        .h(px(24.))
        .px(px(9.))
        .py(px(3.))
        .rounded(px(12.))
        .when(selected, |b| b.bg(self::selected()))
        .text_color(if selected { fg() } else { muted() })
        .child(
            div()
                .text_size(px(TEXT_XS))
                .font_weight(FontWeight::MEDIUM)
                .child(label),
        )
}

/// A hover / pressed text color that keeps the element's font. GPUI replaces (doesn't merge) an
/// element's text style in its state styles, so `.hover(|s| s.text_color(..))` alone drops the
/// element's own font size and weight (the text would jump to the inherited size).
pub fn state_text(
    s: gpui::StyleRefinement,
    color: impl Into<gpui::Hsla>,
    size: Option<f32>,
    weight: Option<FontWeight>,
) -> gpui::StyleRefinement {
    let s = s.text_color(color);
    let s = match size {
        Some(size) => s.text_size(px(size)),
        None => s,
    };
    match weight {
        Some(w) => s.font_weight(w),
        None => s,
    }
}

/// The color of a piece of code (scripts and shaders).
pub fn syntax(kind: crate::code_highlight::Syntax) -> Rgba {
    use crate::code_highlight::Syntax::*;
    match kind {
        Comment => pick(0x6f737b, 0x8a8f98),
        String => pick(0x9ece6a, 0x3f7d1c),
        Number => pick(0xff9e64, 0xb4530c),
        Keyword => pick(0xc792ea, 0x8a3fc2),
        Function => pick(0x82aaff, 0x2459c4),
        Type => pick(0x5fd7d7, 0x0e7b7b),
        Constant => pick(0xf78c6c, 0xb43d1f),
        Property => pick(0xd8dee9, 0x3b4252),
    }
}

/// An on/off switch (shown only: the row it sits in takes the click). `locked`: shown, but
/// it can't be changed. gpui-kit's `Switch`: its track and thumb, in the accent.
pub fn switch(id: impl Into<gpui::ElementId>, on: bool, locked: bool) -> impl IntoElement {
    use gpui_kit::component::{Disableable, Sizable, switch::Switch};
    Switch::new(id)
        .checked(on)
        .disabled(locked)
        .small()
        .color(accent())
        // The row is the control: a click on the switch is the row's, and Tab stops there.
        .tab_stop(false)
        .flex_none()
}

/// A strip of choices, one of them (or none) chosen: gpui-kit's segmented tabs, small, framed
/// like a card. The chosen one is the [`tab`] made selected; the strip's indicator slides to it.
/// `id` is unique in the window: the strip keeps where its tabs were under it.
pub fn segmented(id: impl Into<gpui::ElementId>) -> Segmented {
    use gpui_kit::component::Sizable as _;
    Segmented {
        bar: TabBar::new(id)
            .segmented()
            .small()
            .border_1()
            .border_color(border()),
        tabs: Vec::new(),
        focus: None,
    }
}

/// See [`segmented`].
pub struct Segmented {
    bar: TabBar,
    tabs: Vec<Tab>,
    focus: Option<gpui::FocusHandle>,
}

impl Segmented {
    pub fn child(mut self, tab: Tab) -> Self {
        self.tabs.push(tab);
        self
    }

    pub fn children(mut self, tabs: impl IntoIterator<Item = Tab>) -> Self {
        self.tabs.extend(tabs);
        self
    }

    /// Scrolls the tabs with `handle` when they do not fit.
    pub fn track_scroll(mut self, handle: &gpui::ScrollHandle) -> Self {
        self.bar = self.bar.track_scroll(handle);
        self
    }

    /// Placed at the strip's end, after the tabs (they scroll, it stays).
    pub fn suffix(mut self, suffix: impl IntoElement) -> Self {
        self.bar = self.bar.suffix(suffix).last_empty_space(div());
        self
    }

    /// A press on a tab gives the focus to `handle` (the window's own), as a press anywhere
    /// else in the window does: a text field being edited is left, its edit kept. gpui-kit's
    /// tabs keep the press to themselves, so the window would not see it.
    pub fn focus_on_press(mut self, handle: &gpui::FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    /// The widest a tab grows; a longer label ends in an ellipsis.
    pub fn max_tab_width(mut self, width: f32) -> Self {
        self.bar = self.bar.max_width(px(width));
        self
    }
}

impl Styled for Segmented {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.bar.style()
    }
}

impl IntoElement for Segmented {
    type Element = crate::kit_theme::SelectedScope;

    fn into_element(self) -> Self::Element {
        use gpui_kit::component::Selectable as _;
        let chosen = self.tabs.iter().position(|t| t.is_selected());
        let focus = self.focus;
        let tabs = self.tabs.into_iter().map(|tab| match &focus {
            Some(handle) => {
                let handle = handle.clone();
                // Before the press reaches the tab, which stops it there.
                tab.capture_any_mouse_down(move |ev, window, cx| {
                    if ev.button == gpui::MouseButton::Left {
                        window.focus(&handle, cx);
                    }
                })
            }
            None => tab,
        });
        let bar = self.bar.children(tabs);
        let bar = match chosen {
            Some(ix) => bar.selected_index(ix),
            None => bar,
        };
        crate::kit_theme::SelectedScope(bar.into_any_element())
    }
}

/// A choice of a [`segmented`] strip. The label is its accessible name too. Its text is
/// set here rather than by the kit's sizes, which follow the 12 px rem and come out smaller.
pub fn tab(label: impl Into<SharedString>, selected: bool) -> Tab {
    let label = label.into();
    tab_with(label.clone(), selected, tab_label(label))
}

/// A choice of a [`segmented`] strip with an icon before its label.
pub fn tab_icon(name: &'static str, label: impl Into<SharedString>, selected: bool) -> Tab {
    let label = label.into();
    let icon = icon(name, 12.).text_color(if selected { fg() } else { muted() });
    tab_with(
        label.clone(),
        selected,
        div()
            .flex()
            .items_center()
            .gap(px(5.))
            .child(icon)
            .child(tab_label(label)),
    )
}

/// A choice of a [`segmented`] strip that shows `content` and is called `label`.
pub fn tab_with(label: impl Into<SharedString>, selected: bool, content: impl IntoElement) -> Tab {
    use gpui_kit::component::Selectable as _;
    Tab::new()
        .aria_label(label)
        .selected(selected)
        .child(content)
}

/// The label of a tab: shrinks to an ellipsis when the strip caps the tab's width.
fn tab_label(label: SharedString) -> gpui::Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(TEXT_XS))
        .font_weight(FontWeight::MEDIUM)
        .child(label)
}

/// Short help bubble (tooltip). The caller sets its position (e.g. left of the button).
pub fn tooltip_bubble(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex_none()
        .whitespace_nowrap()
        .px(px(8.))
        .py(px(4.))
        .rounded(px(6.))
        .bg(raised())
        .border_1()
        .border_color(border())
        .shadow_md()
        .text_size(px(TEXT_XS))
        .text_color(fg())
        .child(text.into())
}

/// Constructor for `.tooltip(theme::tooltip("…"))`: gpui-kit's tooltip, in the motioon theme.
pub fn tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |window, cx| {
        gpui_kit::component::tooltip::Tooltip::new(text.clone())
            .text_size(px(TEXT_XS))
            .build(window, cx)
    }
}

/// A keycap: gpui-kit's `Kbd` showing one key as the editor writes it (`commands::key_caps`:
/// "⌘", "Space", "Esc"), framed and one level up so it reads on any panel.
pub fn kbd(key: impl Into<SharedString>) -> gpui_kit::component::kbd::Kbd {
    let key: SharedString = key.into();
    gpui_kit::component::kbd::Kbd::new(gpui::Keystroke {
        key: key.to_string(),
        ..Default::default()
    })
    .flex()
    .items_center()
    .justify_center()
    .h(px(20.))
    .min_w(px(20.))
    .px(px(5.))
    .py(px(0.))
    .rounded(px(4.))
    .bg(raised())
    .border_1()
    .border_color(border())
    .text_size(px(11.))
    .font_weight(FontWeight::MEDIUM)
    .text_color(fg2())
}

/// Key combination: keys side by side (e.g. ⇧ ⌘ Z).
pub fn kbd_group<K: Clone + Into<SharedString>>(keys: &[K]) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(3.))
        .children(keys.iter().map(|k| kbd(k.clone())))
}

/// A small status chip: gpui-kit's `Tag` in `fg_color` on `bg_color`, fully rounded. Its
/// one-pixel edge is the fill's own color, so the chip is the fill and nothing more.
pub fn badge(
    label: impl Into<SharedString>,
    fg_color: Rgba,
    bg_color: Rgba,
) -> gpui_kit::component::tag::Tag {
    gpui_kit::component::tag::Tag::custom(bg_color.into(), fg_color.into(), bg_color.into())
        .rounded_full()
        .px(px(5.))
        .py(px(0.))
        .text_size(px(10.5))
        // The window's own line height (the kit's chip is tighter), so the chip keeps its height.
        .line_height(gpui::phi())
        .font_weight(FontWeight::MEDIUM)
        .child(mixed(label.into()))
}

/// Icon (`assets/icons/<name>.svg`, Hugeicons). It takes no color from the element around it
/// (GPUI paints an svg in its own text color only): give it one with `.text_color(...)`, or
/// it is not drawn.
pub fn icon(name: &str, size: f32) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(px(size))
        .flex_none()
}

/// A platform logo in its own colors (`icons::LOGOS`), in the theme's variant when it has
/// a light and a dark one, scaled by its own [`crate::icons::Logo::scale`] in a `size` box.
pub fn logo(name: &str, size: f32) -> gpui::Div {
    let themed = format!("{name}-{}", if is_dark() { "dark" } else { "light" });
    let (key, scale) = match crate::icons::logo(&themed).or_else(|| crate::icons::logo(name)) {
        Some(l) => (l.name, l.scale),
        None => (name, 1.0),
    };
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            gpui::img(gpui::ImageSource::Resource(gpui::Resource::Embedded(
                SharedString::from(format!("logos/{key}.svg")),
            )))
            .size(px(size * scale))
            .flex_none(),
        )
}

/// A field's label: its icon or letter (fixed width) when it has one
/// ([`crate::presentation::field_glyph`]), otherwise its name.
pub fn field_label(glyph: Option<crate::presentation::Glyph>, label: &'static str) -> AnyElement {
    use crate::presentation::Glyph;
    match glyph {
        Some(Glyph::Icon(name)) => div()
            .w(px(16.))
            .flex()
            .justify_center()
            .child(icon(name, 14.).text_color(muted()))
            .into_any_element(),
        Some(Glyph::Letter(l)) => div()
            .w(px(16.))
            .flex()
            .justify_center()
            .text_color(muted())
            .font_weight(FontWeight::MEDIUM)
            .child(l)
            .into_any_element(),
        None => div().text_color(muted()).child(label).into_any_element(),
    }
}

/// gpui-kit's loading spinner (its `loader` is the Hugeicons one, `icons::KIT_ICONS`),
/// `size` px in `color`, turning at an even speed. It stands still under Reduce motion.
pub fn spinner(size: f32, color: Rgba) -> gpui_kit::component::spinner::Spinner {
    use gpui_kit::component::Sizable as _;
    gpui_kit::component::spinner::Spinner::new()
        .with_size(px(size))
        .color(color.into())
        .ease(|t| t)
}

// ---- Motion ----
// Short ease-out transitions for things that appear (popups, revealed sections, tooltips, toasts).
// Disappearing stays instant (macOS menus). With "Reduce motion" the end state shows at once.
// Each transition runs when its element first appears: gpui keeps an animation's start time in
// element state, which is dropped on a frame the element isn't drawn, so reopening restarts it.

/// Popup / menu open time.
pub const POPUP_MS: u64 = 120;
/// Revealed section (expand) time.
pub const REVEAL_MS: u64 = 150;

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// Fades `el` in while sliding it `dy` px into place (negative: comes down from above). `el` is
/// moved with a relative offset, so the layout around it doesn't shift.
pub fn appear<E: IntoElement + Styled + 'static>(
    id: impl Into<gpui::ElementId>,
    el: E,
    dy: f32,
    ms: u64,
) -> AnyElement {
    use gpui::{Animation, AnimationExt};
    if reduce_motion() {
        return el.into_any_element();
    }
    el.with_animation(
        id,
        Animation::new(std::time::Duration::from_millis(ms)).with_easing(ease_out),
        move |el, t| {
            let mut el = el.opacity(t);
            if dy != 0.0 {
                el = el.relative().top(px(dy * (1.0 - t)));
            }
            el
        },
    )
    .into_any_element()
}

/// Popup / dropdown / menu box opening: fades in and slides 4 px away from its trigger
/// (`below`: it opens below the trigger, so it comes down).
pub fn popup_in<E: IntoElement + Styled + 'static>(
    id: impl Into<gpui::ElementId>,
    el: E,
    below: bool,
) -> AnyElement {
    appear(id, el, if below { -4.0 } else { 4.0 }, POPUP_MS)
}

/// Method forms of [`popup_in`] and [`reveal`], for the end of an element's builder chain.
pub trait Appear: IntoElement + Styled + Sized + 'static {
    fn popup_in(self, id: impl Into<gpui::ElementId>, below: bool) -> AnyElement {
        popup_in(id, self, below)
    }
    fn reveal(self, id: impl Into<gpui::ElementId>) -> AnyElement {
        reveal(id, self)
    }
}

impl<E: IntoElement + Styled + 'static> Appear for E {}

/// Content revealed by expanding a section: fades in and slides down 4 px.
pub fn reveal<E: IntoElement + Styled + 'static>(
    id: impl Into<gpui::ElementId>,
    el: E,
) -> AnyElement {
    appear(id, el, -4.0, REVEAL_MS)
}

/// macOS-style keyboard focus ring (3 px accent band just outside the border) when `on`.
pub fn with_focus_ring<E: Styled>(el: E, on: bool) -> E {
    if !on {
        return el;
    }
    el.shadow(vec![gpui::BoxShadow {
        color: focus_ring().into(),
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(3.),
        inset: false,
    }])
}

/// An icon of the set as gpui-kit draws it: in the color of the text around it, so a kit
/// control's states (hover, disabled) reach it.
fn kit_icon(name: &'static str, size: f32) -> gpui_kit::component::Icon {
    use gpui_kit::component::Sizable as _;
    gpui_kit::component::Icon::empty()
        .path(format!("icons/{name}.svg"))
        .with_size(px(size))
}

/// The editor's icon button: gpui-kit's ghost `Button`, 28 square with a 15 px icon, named
/// and explained by `label` (its accessible name and its tooltip). It is a Tab stop that runs
/// on Enter or Space; `enabled` off, it is dimmed and does nothing. The scenarios find it by
/// its `id`.
pub fn icon_button(
    id: impl Into<SharedString>,
    icon: &'static str,
    label: impl Into<SharedString>,
    enabled: bool,
) -> gpui_kit::component::button::Button {
    kit_icon_button(id.into(), icon, 28., 15., label.into(), enabled).text_color(if enabled {
        fg2()
    } else {
        disabled()
    })
}

/// An [`icon_button`] that runs a command: `name` is its accessible name, and its tooltip is
/// the name with the command's keys ("Undo  ⌘Z").
pub fn command_button(
    id: impl Into<SharedString>,
    icon: &'static str,
    name: &str,
    action: &dyn gpui::Action,
    enabled: bool,
    cx: &gpui::App,
) -> gpui_kit::component::button::Button {
    icon_button(id, icon, name.to_string(), enabled)
        .tooltip(crate::commands::with_keys(name, action, cx))
}

/// A quieter [`icon_button`] for a row's own action (remove, listen): 26 square with a 14 px
/// icon, faint until the pointer is on it.
pub fn quiet_icon_button(
    id: impl Into<SharedString>,
    icon: &'static str,
    label: impl Into<SharedString>,
) -> gpui_kit::component::button::Button {
    kit_icon_button(id.into(), icon, 26., 14., label.into(), true).text_color(faint())
}

/// The key context of the editor's kit buttons: a focused one takes Space and Enter, which
/// the editor's own shortcuts for them (play, the next layer) leave alone there.
pub const PRESSABLE: &str = "Pressable";

fn kit_icon_button(
    id: SharedString,
    icon: &'static str,
    size: f32,
    icon_size: f32,
    label: SharedString,
    enabled: bool,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::{Disableable as _, button::ButtonVariants as _};
    gpui_kit::component::button::Button::new(gpui::ElementId::Name(id.clone()))
        .ghost()
        .disabled(!enabled)
        .key_context(PRESSABLE)
        .accessibility_label(label.clone())
        .tooltip(label)
        .relative()
        .flex_none()
        .size(px(size))
        .p_0()
        .rounded(px(RADIUS))
        .child(kit_icon(icon, icon_size))
        .child(crate::debug_control::target(id.to_string()))
}

/// A button with an icon and a label: gpui-kit's secondary `Button` in the box of the
/// Inspector's fields and dropdowns (32 high, card fill, no outline).
pub fn labelled_button(
    id: impl Into<SharedString>,
    icon: &'static str,
    label: impl Into<SharedString>,
    enabled: bool,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::{Disableable as _, button::ButtonVariants as _};
    let id: SharedString = id.into();
    let label: SharedString = label.into();
    gpui_kit::component::button::Button::new(gpui::ElementId::Name(id.clone()))
        .secondary()
        .disabled(!enabled)
        .key_context(PRESSABLE)
        .accessibility_label(label.clone())
        .relative()
        .flex_none()
        .h(px(32.))
        .px(px(10.))
        .rounded(px(RADIUS))
        .text_color(if enabled { fg() } else { disabled() })
        .child(
            // Its own text size: the kit sets the size of a button's content by the button's.
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.5))
                .child(kit_icon(icon, 14.).text_color(if enabled { fg2() } else { disabled() }))
                .child(label),
        )
        .child(crate::debug_control::target(id.to_string()))
}

/// Read-only Inspector row in the field style: an icon, a value and a muted note on the right
/// (an image's asset, a precomp's composition). `action` goes at the far right.
pub fn info_row(
    name: &'static str,
    value: impl Into<SharedString>,
    note: impl Into<SharedString>,
    action: Option<AnyElement>,
) -> AnyElement {
    let note = note.into();
    div()
        .w_full()
        .flex_none()
        .h(px(32.))
        .pl(px(10.))
        .pr(px(if action.is_some() { 4. } else { 10. }))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(RADIUS))
        .bg(card())
        .text_size(px(12.5))
        .child(icon(name, 14.).text_color(muted()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(fg())
                .child(value.into()),
        )
        .when(!note.is_empty(), |d| {
            d.child(div().flex_none().text_color(muted()).child(note))
        })
        .children(action)
        .into_any_element()
}

/// The yellow of the safe area: its frame on the canvas (`draw_safe_area`) and its tags.
pub const SAFE_AREA: u32 = 0xfacc15;
pub fn safe_area() -> Rgba {
    rgb(SAFE_AREA)
}
/// The alpha of the black laid over what is outside the safe area.
pub const SAFE_SHADE_ALPHA: u8 = 110;
/// The alpha of the safe area's dashed frame.
pub const SAFE_LINE_ALPHA: u8 = 200;
pub fn safe_shade() -> Rgba {
    with_alpha(0x000000, SAFE_SHADE_ALPHA)
}
pub fn safe_line() -> Rgba {
    with_alpha(SAFE_AREA, SAFE_LINE_ALPHA)
}

#[cfg(test)]
mod accent_tests {
    use super::*;

    #[test]
    fn medium_gray_and_bright_red_use_dark_ink() {
        assert_eq!(ink_on(gpui::rgb(0x888888)), gpui::rgb(0x16130f));
        assert_eq!(ink_on(gpui::rgb(0xff0000)), gpui::rgb(0x16130f));
        assert_eq!(ink_on(gpui::rgb(0xffffff)), gpui::rgb(0x16130f));
        assert_eq!(ink_on(gpui::rgb(0x101827)), gpui::rgb(0xf4efe6));
    }

    #[test]
    fn accent_labels_stay_readable_on_panels_and_tinted_cards() {
        for dark in [false, true] {
            for accent in [
                0xf8c800, 0x888888, 0x2563eb, 0xff0000, 0x00ff00, 0x000000, 0xffffff,
            ] {
                let ink = accent_text_rgb(accent, dark);
                for surface in accent_text_surfaces(accent, dark) {
                    assert!(
                        to_doc_color(rgb(ink)).contrast(&to_doc_color(rgb(surface))) >= 4.5,
                        "accent {accent:06x}, dark={dark}, ink={ink:06x}, surface={surface:06x}"
                    );
                }
            }
        }
        assert_ne!(accent_text_rgb(0xf8c800, false), mix(0xf8c800, 0, 0.2));
        assert_eq!(
            accent_text_rgb(0xf8c800, true),
            mix(0xf8c800, 0xffffff, 0.45)
        );
    }
}

/// Tooltip state is local to a window and shared by the controls in each group.
#[derive(Default)]
struct TooltipNav {
    generation: u64,
    current: Option<(&'static str, SharedString)>,
    visible: bool,
    instant: bool,
    warm: Option<(&'static str, std::time::Instant)>,
}

thread_local! {
    static TOOLTIP_NAV: std::cell::RefCell<std::collections::HashMap<gpui::WindowId, TooltipNav>> = Default::default();
}

pub(crate) fn dismiss_group_tooltip(window: &mut gpui::Window) {
    if TOOLTIP_NAV
        .with_borrow_mut(|all| all.remove(&window.window_handle().window_id()))
        .is_some()
    {
        window.refresh();
    }
}

pub(crate) trait GroupTooltip: Sized {
    fn group_tooltip(self, group: &'static str, label: impl Into<SharedString>) -> Self;
}

impl GroupTooltip for gpui::Stateful<gpui::Div> {
    fn group_tooltip(self, group: &'static str, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        let hover_label = label.clone();
        self.relative()
            .on_hover(move |hover, window, cx| {
                let key = window.window_handle().window_id();
                let target = (group, hover_label.clone());
                let seq = TOOLTIP_NAV.with_borrow_mut(|all| {
                    let nav = all.entry(key).or_default();
                    if !*hover {
                        if nav.current.as_ref() == Some(&target) {
                            if nav.visible {
                                nav.warm = Some((group, std::time::Instant::now()));
                            }
                            nav.current = None;
                            nav.visible = false;
                        }
                        return None;
                    }
                    nav.visible = nav
                        .warm
                        .is_some_and(|(g, t)| g == group && t.elapsed().as_millis() < 500)
                        || (nav.visible && nav.current.as_ref().is_some_and(|(g, _)| *g == group));
                    nav.instant = nav.visible;
                    nav.current = Some(target.clone());
                    static NEXT: std::sync::atomic::AtomicU64 =
                        std::sync::atomic::AtomicU64::new(0);
                    nav.generation = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    (!nav.visible).then_some(nav.generation)
                });
                window.refresh();
                if let Some(seq) = seq {
                    window
                        .spawn(cx, async move |cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(500))
                                .await;
                            let _ = cx.update(|window, _| {
                                let show = TOOLTIP_NAV.with_borrow_mut(|all| {
                                    let Some(nav) = all.get_mut(&key) else {
                                        return false;
                                    };
                                    if nav.generation != seq
                                        || nav.current.as_ref() != Some(&target)
                                    {
                                        return false;
                                    }
                                    nav.visible = true;
                                    true
                                });
                                if show {
                                    window.refresh();
                                }
                            });
                        })
                        .detach();
                }
            })
            .child(
                gpui::canvas(
                    move |bounds, window, cx| {
                        let id = window.window_handle().window_id();
                        let instant = TOOLTIP_NAV.with_borrow(|all| {
                            all.get(&id)
                                .filter(|nav| {
                                    nav.visible
                                        && nav
                                            .current
                                            .as_ref()
                                            .is_some_and(|(g, s)| *g == group && s == &label)
                                })
                                .map(|nav| nav.instant)
                        });
                        if let Some(instant) = instant
                            && window.is_window_active()
                            && bounds
                                .intersect(&window.content_mask().bounds)
                                .contains(&window.mouse_position())
                        {
                            let label = label.clone();
                            window.set_tooltip(gpui::AnyTooltip {
                                view: cx.new(|_| GroupTooltipView(label, instant)).into(),
                                mouse_position: window.mouse_position(),
                                check_visible_and_update: std::rc::Rc::new(|_, _, _| true),
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
    }
}

struct GroupTooltipView(SharedString, bool);

impl gpui::Render for GroupTooltipView {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let bubble = tooltip_bubble(self.0.clone())
            .whitespace_normal()
            .max_w(px((f32::from(window.viewport_size().width).min(300.)
                - 16.)
                .max(1.)));
        if self.1 {
            bubble.into_any_element()
        } else {
            appear("group-tooltip", bubble, 0., 90)
        }
    }
}

pub(crate) fn tooltip_events() -> impl IntoElement {
    gpui::canvas(
        |_, window, _| {
            if !window.is_window_active() {
                let id = window.window_handle().window_id();
                TOOLTIP_NAV.with_borrow_mut(|all| all.remove(&id));
            }
        },
        |_, _, window, _| {
            window.on_mouse_event(|_: &gpui::MouseDownEvent, phase, window, _| {
                if phase.capture() {
                    dismiss_group_tooltip(window);
                }
            });
            window.on_key_event(|event: &gpui::KeyDownEvent, phase, window, _| {
                if phase.capture() && event.keystroke.key == "escape" {
                    dismiss_group_tooltip(window);
                }
            });
        },
    )
    .absolute()
    .size_full()
}

/// A count and its noun, singular for one: `count(1, "line")` is "1 line", `count(10,
/// "line")` "10 lines" (every noun the editor counts takes an s).
pub fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}
