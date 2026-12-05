//! The editor's sliders (the timeline zoom, a sound's volume, the color picker's tracks) on
//! gpui-kit's slider: the kit keeps the value, maps the pointer to it, drags the thumb and
//! publishes the accessibility node; the panel that owns a slider writes what it says to the
//! timeline or the document (`timeline_nav`, the Inspector, `color_picker`).
//!
//! The pieces are gpui-base's (root, track, indicator, thumb) put together here rather than
//! gpui-component's styled `Slider`: that one places its thumb with offsets made for a 16 px
//! rem, off centre at the editor's 12 px, and has no room for the volume's 100% notch.

use gpui::{
    AnyElement, App, Entity, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    relative,
};
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::slider::SliderState;

/// Diameter of a slider's thumb.
const THUMB: f32 = 14.;

/// Height of a color track, and the diameter of its thumb.
pub const COLOR_TRACK: f32 = 12.;

/// A slider drawn the editor's way: a 4 px track in `track` filled with the theme's slider bar
/// color up to a round thumb, and an optional notch at `notch` (a part of the track). `on_press` runs
/// before the kit sees a press, so the editor can open its edit; the press goes no further
/// than the slider. `target` names it for the debug control: its bounds are the track the
/// value is measured along.
pub fn slider(
    state: &Entity<SliderState>,
    label: &'static str,
    target: &'static str,
    track: Hsla,
    notch: Option<(f32, Hsla)>,
    on_press: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (bar, thumb) = (theme.tokens.slider_bar, theme.tokens.slider_thumb);
    let at = state.read(cx).percentage().end;
    // The value is measured along the indicator, which stops half a thumb short of each end
    // so the thumb stays on the track; the track and its filled part are drawn to the ends.
    let indicator = SliderIndicator::new(state)
        .relative()
        .w_full()
        .h(px(4.))
        .child(crate::debug_control::target(target))
        .child(
            div()
                .absolute()
                .left(px(-THUMB / 2.))
                .right(relative(1. - at))
                .top_0()
                .h_full()
                .rounded_full()
                .bg(bar),
        )
        .children(notch.map(|(at, color)| {
            div()
                .absolute()
                .left(relative(at))
                .top(px(-4.))
                .w(px(2.))
                .h(px(12.))
                .ml(px(-1.))
                .rounded_full()
                .bg(color)
        }))
        .child(
            SliderThumb::new(state)
                .absolute()
                .left(relative(at))
                .ml(px(-THUMB / 2.))
                .top(px((4. - THUMB) / 2.))
                .size(px(THUMB))
                .rounded_full()
                .bg(thumb)
                .border_2()
                .border_color(bar),
        );
    div()
        .w_full()
        // The kit's track leaves a press to bubble on, to whatever is under the slider.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .capture_any_mouse_down(move |ev, window, cx| {
            if ev.button == MouseButton::Left {
                on_press(ev, window, cx);
            }
        })
        .child(
            Slider::new(state)
                .accessibility_label(label)
                .w_full()
                .child(
                    SliderTrack::new(state)
                        .flex()
                        .items_center()
                        .w_full()
                        .h(px(24.))
                        // The thumb's middle reaches both ends of the track without leaving it.
                        .relative()
                        .px(px(THUMB / 2.))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .h(px(4.))
                                .rounded_full()
                                .bg(track),
                        )
                        .child(indicator),
                ),
        )
        .into_any_element()
}

/// A slider over a picture of what it picks (the color picker's hue and opacity tracks): the
/// `track` fills a bar [`COLOR_TRACK`] px tall and is drawn under the thumb, a ring in the switch's
/// thumb color (white in both appearances, so it shows on any color) filled with `fill`. The
/// value runs from the thumb's middle half a thumb in from either end, so the thumb stays on
/// the bar; `track` lines its picture up with that run. `on_press` runs before the kit sees a
/// press, as on [`slider`]. `target` names the run for the debug control.
pub fn color_track(
    state: &Entity<SliderState>,
    label: &'static str,
    target: &'static str,
    track: AnyElement,
    fill: Option<Hsla>,
    on_press: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let height = COLOR_TRACK;
    let ring = cx.theme().tokens.switch_thumb;
    let at = state.read(cx).percentage().end;
    let indicator = SliderIndicator::new(state)
        .relative()
        .w_full()
        .h_full()
        .child(crate::debug_control::target(target))
        .child(
            SliderThumb::new(state)
                .absolute()
                .left(relative(at))
                .ml(px(-height / 2.))
                .top_0()
                .size(px(height))
                .rounded_full()
                .border_2()
                .border_color(ring)
                .shadow_sm()
                .when_some(fill, |d, fill| d.bg(fill)),
        );
    div()
        .w_full()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .capture_any_mouse_down(move |ev, window, cx| {
            if ev.button == MouseButton::Left {
                on_press(ev, window, cx);
            }
        })
        .child(
            Slider::new(state)
                .accessibility_label(label)
                .w_full()
                .child(
                    SliderTrack::new(state)
                        .relative()
                        .w_full()
                        .h(px(height))
                        .px(px(height / 2.))
                        .child(div().absolute().inset_0().child(track))
                        .child(indicator),
                ),
        )
        .into_any_element()
}
