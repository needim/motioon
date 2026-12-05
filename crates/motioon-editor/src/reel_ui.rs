//! Platform UI on the canvas: for the format's safe area, the chosen platform's (TikTok,
//! Instagram Reels, YouTube Shorts, stories) top bar, right-hand buttons and counts, and the
//! bottom username / caption / music row are drawn over the video, so you can see whether
//! something important ends up underneath. Canvas only: not part of the document or the export,
//! and it receives no mouse events. No logos or platform imagery; it mimics the layout and the
//! space taken, and the sample texts are made up.
//!
//! Measurements are in 1080×1920 design units; scaled to the canvas width.

use gpui::{AnyElement, Div, FontWeight, Hsla, Pixels, div, linear_color_stop, linear_gradient};
use gpui::{prelude::*, px, rgb, rgba};
use motioon_model::{Format, SafePreset};

use crate::editor::Editor;
use crate::theme;

/// Platform layouts whose UI can be drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReelKind {
    TikTok,
    Reels,
    Shorts,
    /// Instagram and Facebook stories share the same layout.
    InstagramStory,
    TikTokStory,
    WhatsAppStatus,
}

impl ReelKind {
    /// The format's platform layout: if its safe area is a platform preset (`SafePreset::of`).
    pub fn of(format: &Format) -> Option<Self> {
        Self::from_preset(SafePreset::of(format)?.id)
    }

    /// Platform layout of a safe area preset (post presets have none).
    pub fn from_preset(id: &str) -> Option<Self> {
        Some(match id {
            "tiktok" => Self::TikTok,
            "reels" => Self::Reels,
            "shorts" => Self::Shorts,
            "instagram_story" => Self::InstagramStory,
            "tiktok_story" => Self::TikTokStory,
            "whatsapp_status" => Self::WhatsAppStatus,
            _ => return None,
        })
    }
}

/// Design unit → pixel scale.
#[derive(Clone, Copy)]
struct U(f32);

impl U {
    fn px(self, v: f32) -> Pixels {
        px(v * self.0)
    }
}

fn white() -> Hsla {
    rgb(0xffffff).into()
}

fn dim() -> Hsla {
    rgba(0xffffffb3).into()
}

/// Box placed at point (x, y).
fn at(u: U, x: f32, y: f32) -> Div {
    div().absolute().left(u.px(x)).top(u.px(y))
}

fn text(u: U, s: impl Into<gpui::SharedString>, size: f32, bold: bool) -> Div {
    div()
        .text_size(u.px(size))
        .line_height(u.px(size * 1.25))
        .text_color(white())
        .when(bold, |d| d.font_weight(FontWeight::SEMIBOLD))
        .whitespace_nowrap()
        .child(s.into())
}

fn icon(u: U, name: &'static str, size: f32) -> impl IntoElement {
    theme::icon(name, size * u.0).text_color(white())
}

/// Icon + count below it in the right column (centered at `x`).
fn action(u: U, x: f32, y: f32, name: &'static str, size: f32, count: &'static str) -> Div {
    at(u, x - 80., y)
        .w(u.px(160.))
        .flex()
        .flex_col()
        .items_center()
        .gap(u.px(6.))
        .child(icon(u, name, size))
        .when(!count.is_empty(), |d| d.child(text(u, count, 30., true)))
}

fn circle(u: U, x: f32, y: f32, d: f32, color: u32) -> Div {
    at(u, x - d / 2., y - d / 2.)
        .size(u.px(d))
        .rounded_full()
        .bg(rgb(color))
}

/// Top and bottom dimming (what apps add to keep text readable).
fn scrims(u: U, top: f32, bottom: f32) -> [Div; 2] {
    let shade = |a: u32| rgba(a);
    [
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(u.px(top))
            .bg(linear_gradient(
                180.,
                linear_color_stop(shade(0x00000066), 0.),
                linear_color_stop(shade(0x00000000), 1.),
            )),
        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(u.px(bottom))
            .bg(linear_gradient(
                0.,
                linear_color_stop(shade(0x00000080), 0.),
                linear_color_stop(shade(0x00000000), 1.),
            )),
    ]
}

/// Bottom navigation bar (`h` tall, opaque). If `labels` is empty, icons only.
/// The item at index `plus` is drawn as the center "create" button.
fn nav(u: U, h: f32, items: &[(&'static str, &'static str)], plus: Option<usize>) -> Div {
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .h(u.px(h))
        .bg(rgb(0x000000))
        .flex()
        .items_center()
        .justify_around()
        .children(items.iter().enumerate().map(|(i, (name, label))| {
            if plus == Some(i) {
                return div()
                    .w(u.px(110.))
                    .h(u.px(70.))
                    .rounded(u.px(18.))
                    .bg(white())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(theme::icon("plus", 44. * u.0).text_color(rgb(0x000000)))
                    .into_any_element();
            }
            div()
                .w(u.px(150.))
                .flex()
                .flex_col()
                .items_center()
                .gap(u.px(6.))
                .child(icon(u, name, 58.))
                .when(!label.is_empty(), |d| {
                    d.child(text(u, *label, 24., i == 0).when(i != 0, |t| t.text_color(dim())))
                })
                .into_any_element()
        }))
}

/// Right column: buttons stacked upward from `bottom` at `step` intervals around `center_x`
/// (the end of the list at the bottom).
fn column(
    u: U,
    center_x: f32,
    bottom: f32,
    step: f32,
    items: Vec<(&'static str, f32, &'static str)>,
) -> Vec<AnyElement> {
    let n = items.len() as f32;
    items
        .into_iter()
        .enumerate()
        .map(|(i, (name, size, count))| {
            action(
                u,
                center_x,
                bottom - (n - i as f32) * step,
                name,
                size,
                count,
            )
            .into_any_element()
        })
        .collect()
}

// The layouts are built from the `SafeArea::preset` values: the top bar stays within the top
// inset, the right column within the right inset, the bottom block (name, caption, music,
// navigation bar) within the bottom inset. If the values change, the positions here must be updated too.

/// TikTok feed: safe area top 160, right 150, bottom 480.
fn tiktok(u: U) -> Vec<AnyElement> {
    let mut v: Vec<AnyElement> = scrims(u, 260., 640.)
        .into_iter()
        .map(|d| d.into_any_element())
        .collect();
    v.extend([
        at(u, 44., 52.).child(icon(u, "ui-tv", 60.)).into_any_element(),
        div()
            .absolute()
            .top(u.px(52.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .gap(u.px(56.))
            .child(text(u, "Following", 40., true).text_color(dim()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(u.px(10.))
                    .child(text(u, "For You", 40., true))
                    .child(div().w(u.px(56.)).h(u.px(6.)).rounded_full().bg(white())),
            )
            .into_any_element(),
        at(u, 976., 52.).child(icon(u, "ui-search", 60.)).into_any_element(),
        // Profile (with a plus badge).
        circle(u, 1005., 1000., 96., 0x8b5cf6)
            .border(u.px(4.))
            .border_color(white())
            .into_any_element(),
        circle(u, 1005., 1048., 38., 0xfe2c55)
            .flex()
            .items_center()
            .justify_center()
            .child(icon(u, "plus", 26.))
            .into_any_element(),
        // Spinning record.
        circle(u, 1005., 1705., 84., 0x2a2a2e)
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(u.px(38.)).rounded_full().bg(rgb(0x8b5cf6)))
            .into_any_element(),
        at(u, 40., 1478.)
            .child(text(u, "@motioon", 38., true))
            .into_any_element(),
        at(u, 40., 1536.)
            .w(u.px(860.))
            .text_size(u.px(34.))
            .line_height(u.px(44.))
            .text_color(white())
            .child("Motion design in minutes. Save the template, try it with your brand #motion #design #reels")
            .into_any_element(),
        at(u, 40., 1684.)
            .flex()
            .items_center()
            .gap(u.px(14.))
            .child(icon(u, "ui-music", 32.))
            .child(text(u, "original sound — motioon", 30., false))
            .into_any_element(),
        nav(
            u,
            140.,
            &[
                ("ui-home-solid", "Home"),
                ("ui-friends", "Friends"),
                ("plus", ""),
                ("ui-inbox", "Inbox"),
                ("ui-user", "Profile"),
            ],
            Some(2),
        )
        .into_any_element(),
    ]);
    v.extend(column(
        u,
        1005.,
        1650.,
        138.,
        vec![
            ("ui-heart-solid", 76., "25.1K"),
            ("ui-comment-solid", 70., "1,862"),
            ("ui-bookmark-solid", 66., "3,420"),
            ("ui-share-solid", 70., "971"),
        ],
    ));
    v
}

/// Instagram Reels: safe area top 200, right 140, bottom 420.
fn reels(u: U) -> Vec<AnyElement> {
    let mut v: Vec<AnyElement> = scrims(u, 280., 600.)
        .into_iter()
        .map(|d| d.into_any_element())
        .collect();
    v.extend([
        at(u, 36., 80.)
            .child(icon(u, "chevron-left", 60.))
            .into_any_element(),
        div()
            .absolute()
            .top(u.px(78.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(text(u, "Reels", 48., true))
            .into_any_element(),
        at(u, 980., 80.)
            .child(icon(u, "ui-camera", 62.))
            .into_any_element(),
        at(u, 970., 1665.)
            .size(u.px(80.))
            .rounded(u.px(16.))
            .border(u.px(4.))
            .border_color(white())
            .bg(rgb(0x8b5cf6))
            .into_any_element(),
        circle(u, 76., 1555., 72., 0x8b5cf6).into_any_element(),
        at(u, 130., 1532.)
            .flex()
            .items_center()
            .gap(u.px(20.))
            .child(text(u, "motioon", 36., true))
            .child(
                div()
                    .px(u.px(20.))
                    .py(u.px(4.))
                    .rounded(u.px(12.))
                    .border(u.px(3.))
                    .border_color(white())
                    .child(text(u, "Follow", 30., true)),
            )
            .into_any_element(),
        at(u, 40., 1610.)
            .w(u.px(860.))
            .child(text(
                u,
                "Motion design in minutes. Made on a Mac…",
                34.,
                false,
            ))
            .into_any_element(),
        at(u, 40., 1668.)
            .flex()
            .items_center()
            .gap(u.px(12.))
            .child(icon(u, "ui-music", 30.))
            .child(text(u, "motioon · Original audio", 28., false))
            .into_any_element(),
        nav(
            u,
            150.,
            &[
                ("ui-home-solid", ""),
                ("ui-play-square", ""),
                ("ui-send", ""),
                ("ui-search", ""),
                ("ui-user", ""),
            ],
            None,
        )
        .into_any_element(),
    ]);
    v.extend(column(
        u,
        1010.,
        1660.,
        122.,
        vec![
            ("ui-heart", 68., "2,504"),
            ("ui-comment", 64., "186"),
            ("ui-repeat", 64., "342"),
            ("ui-send", 62., "97"),
            ("ui-more", 56., ""),
        ],
    ));
    v
}

/// YouTube Shorts: safe area top 180, right 150, bottom 400.
fn shorts(u: U) -> Vec<AnyElement> {
    let mut v: Vec<AnyElement> = scrims(u, 240., 560.)
        .into_iter()
        .map(|d| d.into_any_element())
        .collect();
    v.extend([
        at(u, 860., 70.)
            .child(icon(u, "ui-search", 58.))
            .into_any_element(),
        at(u, 970., 70.)
            .child(icon(u, "ui-more-vertical", 58.))
            .into_any_element(),
        at(u, 966., 1652.)
            .size(u.px(78.))
            .rounded(u.px(14.))
            .bg(rgb(0x8b5cf6))
            .into_any_element(),
        circle(u, 70., 1572., 60., 0x8b5cf6).into_any_element(),
        at(u, 118., 1550.)
            .flex()
            .items_center()
            .gap(u.px(20.))
            .child(text(u, "@motioon", 34., true))
            .child(
                div()
                    .px(u.px(24.))
                    .py(u.px(6.))
                    .rounded_full()
                    .bg(white())
                    .text_size(u.px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0x0f0f0f))
                    .child("Subscribe"),
            )
            .into_any_element(),
        at(u, 40., 1622.)
            .w(u.px(860.))
            .child(text(u, "Motion design in minutes #shorts", 34., false))
            .into_any_element(),
        at(u, 40., 1682.)
            .flex()
            .items_center()
            .gap(u.px(12.))
            .child(icon(u, "ui-music", 28.))
            .child(text(u, "Original sound · motioon", 28., false))
            .into_any_element(),
        nav(
            u,
            150.,
            &[
                ("ui-home-solid", "Home"),
                ("ui-play-square", "Shorts"),
                ("plus", ""),
                ("ui-subs", "Subscriptions"),
                ("ui-user", "You"),
            ],
            Some(2),
        )
        .into_any_element(),
    ]);
    v.extend(column(
        u,
        1005.,
        1640.,
        124.,
        vec![
            ("ui-thumbs-up", 64., "12K"),
            ("ui-thumbs-down", 64., "Dislike"),
            ("ui-comment-solid", 62., "348"),
            ("ui-share-arrow", 62., "Share"),
            ("ui-repeat", 60., "Remix"),
        ],
    ));
    v
}

/// Stories: progress bars and profile at the top, a reply field at the bottom depending on the platform.
fn story(u: U, kind: ReelKind) -> Vec<AnyElement> {
    let mut v: Vec<AnyElement> = scrims(u, 260., 320.)
        .into_iter()
        .map(|d| d.into_any_element())
        .collect();
    v.push(
        div()
            .absolute()
            .top(u.px(28.))
            .left(u.px(24.))
            .right(u.px(24.))
            .flex()
            .gap(u.px(8.))
            .children((0..3).map(|i| {
                div().flex_1().h(u.px(6.)).rounded_full().bg(if i == 0 {
                    white()
                } else {
                    rgba(0xffffff59).into()
                })
            }))
            .into_any_element(),
    );
    v.extend([
        circle(u, 76., 108., 72., 0x8b5cf6).into_any_element(),
        at(u, 130., 84.)
            .flex()
            .items_center()
            .gap(u.px(14.))
            .child(text(u, "motioon", 34., true))
            .child(text(u, "2h", 32., false).text_color(dim()))
            .into_any_element(),
        at(u, 880., 80.)
            .child(icon(u, "ui-more", 56.))
            .into_any_element(),
        at(u, 980., 80.)
            .child(icon(u, "ui-close", 56.))
            .into_any_element(),
    ]);
    let pill = |placeholder: &'static str, w: f32| {
        at(u, 40., 1780.)
            .w(u.px(w))
            .h(u.px(92.))
            .px(u.px(36.))
            .flex()
            .items_center()
            .rounded_full()
            .border(u.px(3.))
            .border_color(dim())
            .child(text(u, placeholder, 34., false))
    };
    match kind {
        ReelKind::WhatsAppStatus => v.extend([
            div()
                .absolute()
                .top(u.px(1640.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(text(u, "Our new video is out!", 36., false))
                .into_any_element(),
            div()
                .absolute()
                .bottom(u.px(60.))
                .left_0()
                .right_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(u.px(6.))
                .child(icon(u, "chevron-up", 54.))
                .child(text(u, "Reply", 34., true))
                .into_any_element(),
        ]),
        ReelKind::TikTokStory => v.extend([
            at(u, 40., 1650.)
                .child(text(u, "New episode out", 36., false))
                .into_any_element(),
            pill("Add comment…", 840.).into_any_element(),
            at(u, 920., 1795.)
                .child(icon(u, "ui-heart", 64.))
                .into_any_element(),
        ]),
        _ => v.extend([
            pill("Send message", 760.).into_any_element(),
            at(u, 850., 1795.)
                .child(icon(u, "ui-heart", 64.))
                .into_any_element(),
            at(u, 960., 1795.)
                .child(icon(u, "ui-send", 64.))
                .into_any_element(),
        ]),
    }
    v
}

/// Logos of a safe area option's platforms (`SAFE_PRESETS`).
pub fn safe_logos(preset: &str) -> &'static [&'static str] {
    match preset {
        "reels" => &["instagram"],
        "tiktok" | "tiktok_story" => &["tiktok"],
        "shorts" => &["youtube"],
        "instagram_story" => &["instagram", "facebook"],
        "whatsapp_status" => &["whatsapp"],
        "feed" | "square" => &["instagram", "facebook", "linkedin"],
        _ => &[],
    }
}

/// The platform's UI over a picture `width` points wide (the canvas's, the Result page's).
pub fn platform_ui(kind: ReelKind, width: f32) -> Vec<AnyElement> {
    let u = U(width / 1080.);
    match kind {
        ReelKind::TikTok => tiktok(u),
        ReelKind::Reels => reels(u),
        ReelKind::Shorts => shorts(u),
        _ => story(u, kind),
    }
}

impl Editor {
    /// Platform layout of the selected format's safe area (none means the UI can't be drawn).
    pub fn reel_kind(&self) -> Option<ReelKind> {
        ReelKind::of(self.format())
    }

    /// Is the platform UI drawn when the safe area is shown and it is enabled?
    pub fn reel_on(&self) -> bool {
        self.show_safe && self.reel_ui && self.reel_kind().is_some()
    }

    /// Platform UI over the canvas (if enabled in the safe area menu).
    pub fn reel_overlay(&self) -> Option<AnyElement> {
        if !self.reel_on() {
            return None;
        }
        let kind = self.reel_kind()?;
        let (fit, area) = (self.picture_rect_now()?, self.canvas_area.get()?);
        let children = platform_ui(kind, f32::from(fit.size.width));
        Some(
            div()
                .absolute()
                .left(fit.origin.x - area.origin.x)
                .top(fit.origin.y - area.origin.y)
                .w(fit.size.width)
                .h(fit.size.height)
                .rounded(px(4.))
                .overflow_hidden()
                .child(crate::debug_control::target("platform-ui"))
                .children(children)
                .into_any_element(),
        )
    }
}
