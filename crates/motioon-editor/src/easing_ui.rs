//! Easing visuals: the transition chip in the timeline and the easing editor in the inspector
//! (Figma layout: preset menu, Curve / Spring tabs, large curve area, value box).

use gpui::{
    AnyElement, Bounds, Context, FontWeight, Hsla, MouseButton, MouseDownEvent, PathBuilder,
    Pixels, canvas, div, point, prelude::*, px, size,
};
use motioon_model::{Easing, EasingPreset, Layer};

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{Entity, Subscription, Window};
use gpui_kit::component::input::{InputEvent, InputState};

use crate::editor::{EasePlot, Editor, SegmentInfo, ValuePlot};
use crate::focus::{FocusItem as _, KitNoTabs as _, MenuTrap as _};
use crate::theme;
use crate::theme::Appear as _;

/// Height of the curve area and the maximum width of the [0,1] range.
const PLOT_H: f32 = 300.0;
const PLOT_MAX_W: f32 = 260.0;

/// Spring presets: (name, bounce).
const SPRINGS: &[(&str, f64)] = &[
    ("Smooth", 0.0),
    ("Gentle", 0.15),
    ("Bouncy", 0.35),
    ("Very bouncy", 0.6),
];

/// The easing editor's state: the curve area and the value graph as last laid out (for
/// dragging their handles), their ranges held while a drag runs, the preset menu, and the
/// value field.
pub struct EaseEditor {
    /// Layout of the curve area (for handle dragging).
    pub plot: Rc<Cell<Option<EasePlot>>>,
    /// While dragging, the curve area's y range stays fixed (so the handle does not run from
    /// the cursor).
    pub frozen: Option<(f64, f64)>,
    /// Layout of the value graph (for dragging its keyframes).
    pub value_plot: Rc<RefCell<Option<ValuePlot>>>,
    /// While a keyframe is dragged in the value graph, its time span and value range stay
    /// fixed (so the dot does not run from the cursor).
    pub value_frozen: Option<((f64, f64), (f64, f64))>,
    /// Whether the preset menu is open.
    pub menu: bool,
    menu_scroll: gpui::ScrollHandle,
    /// The value field ("0.7, -0.4, 0.4, 1.4", or bounce for a spring), and whether it had
    /// focus on the previous frame (to apply on focus loss).
    pub input: Entity<InputState>,
    had_focus: bool,
    _input: Subscription,
}

impl EaseEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Editor>) -> Self {
        // Enter applies the value (a click elsewhere too: `sync_ease_input`); Esc puts back
        // the easing's own (`ease_box`).
        let input = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Editor, input, event: &InputEvent, window, cx| {
                if crate::kit_field::submits(event, &input.read(cx).value()) {
                    this.commit_ease_text(window, cx);
                    this.pending_focus = Some(crate::editor::PendingFocus::Editor);
                    cx.notify();
                }
            },
        );
        Self {
            plot: Rc::new(Cell::new(None)),
            frozen: None,
            value_plot: Default::default(),
            value_frozen: None,
            menu: false,
            menu_scroll: gpui::ScrollHandle::new(),
            input,
            had_focus: false,
            _input: subscription,
        }
    }
}

impl Editor {
    /// While the value field is not focused it reflects the current easing; on focus loss
    /// (a click elsewhere) the typed value is applied.
    pub fn sync_ease_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused =
            gpui::Focusable::focus_handle(self.ease.input.read(cx), cx).is_focused(window);
        let blurred = std::mem::replace(&mut self.ease.had_focus, focused) && !focused;
        if self.segment.is_none() {
            return;
        }
        let text = self.ease_text();
        let typed = self.ease.input.read(cx).value();
        if blurred && typed != text {
            self.commit_ease_text(window, cx);
        } else if !focused && typed != text {
            self.ease
                .input
                .update(cx, |i, cx| i.set_value(text, window, cx));
        }
    }
}

// ---- Easing math ----

/// Bezier points of an easing editable as a curve (linear = diagonal).
pub fn bezier_of(e: &Easing) -> Option<[f64; 4]> {
    match e {
        Easing::CubicBezier(p) => Some(*p),
        Easing::Preset(p) => Some(p.bezier()),
        Easing::Linear => Some([0.0, 0.0, 1.0, 1.0]),
        _ => None,
    }
}

/// Spring bounce: 0 (no overshoot) … 1. Since the easing is fitted to the segment duration,
/// only the damping ratio determines the curve's shape; bounce = 1 − damping ratio.
pub fn spring_bounce(e: &Easing) -> Option<f64> {
    let Easing::Spring {
        mass,
        stiffness,
        damping,
    } = *e
    else {
        return None;
    };
    let zeta = damping / (2.0 * (stiffness * mass).sqrt());
    Some(motioon_model::round_to((1.0 - zeta).clamp(0.0, 1.0), 2))
}

/// Spring easing from bounce (mass 1, stiffness 100; damping from the ratio).
pub fn spring_from_bounce(b: f64) -> Easing {
    let zeta = 1.0 - b.clamp(0.0, 0.95);
    Easing::Spring {
        mass: 1.0,
        stiffness: 100.0,
        damping: motioon_model::round_to(20.0 * zeta, 2),
    }
}

/// The curve's highest point (the spring handle sits here).
pub fn spring_peak(e: &Easing) -> (f64, f64) {
    (0..=96)
        .map(|i| {
            let u = i as f64 / 96.0;
            (u, e.apply(u))
        })
        .fold(
            (1.0, 1.0),
            |best, p| if p.1 > best.1 + 1e-9 { p } else { best },
        )
}

/// The smallest and largest value the curve takes.
fn curve_range(ease: &Easing) -> (f64, f64) {
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for i in 0..=48 {
        let v = ease.apply(i as f64 / 48.0);
        lo = lo.min(v);
        hi = hi.max(v);
    }
    (lo, hi)
}

/// The y range shown in the curve area: fits the curve and (for bezier) the handles.
pub fn plot_range(e: &Easing) -> (f64, f64) {
    let (mut lo, mut hi) = curve_range(e);
    if let Some([_, y1, _, y2]) = bezier_of(e) {
        lo = lo.min(y1).min(y2);
        hi = hi.max(y1).max(y2);
    }
    (lo, hi)
}

/// "easeOutCubic" → "Out Cubic".
fn preset_label(name: &str) -> String {
    let rest = name.strip_prefix("ease").unwrap_or(name);
    if rest.is_empty() {
        return "Ease".into();
    }
    let mut out = String::new();
    for c in rest.chars() {
        if c.is_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Name shown in the menu and on the button.
pub(crate) fn ease_name(e: &Easing) -> String {
    match e {
        Easing::Linear => "Linear".into(),
        Easing::Hold => "Hold".into(),
        Easing::Preset(p) => preset_label(p.name()),
        Easing::CubicBezier(_) => "Custom curve".into(),
        Easing::Spring { .. } => {
            let b = spring_bounce(e).unwrap_or(0.0);
            SPRINGS
                .iter()
                .find(|(_, x)| (x - b).abs() < 0.005)
                .map_or("Custom spring".into(), |(n, _)| n.to_string())
        }
    }
}

/// Easings offered where a single easing is picked (text animation): curves, then springs;
/// `current` is added to its group if it is a custom one.
pub(crate) fn ease_choices(current: &Easing) -> Vec<(String, Easing)> {
    let mut v = vec![
        ("Linear".to_string(), Easing::Linear),
        ("Hold".to_string(), Easing::Hold),
    ];
    v.extend(EasingPreset::all().map(|p| (preset_label(p.name()), Easing::Preset(p))));
    let name = ease_name(current);
    let custom = !v.iter().any(|(n, _)| *n == name) && !SPRINGS.iter().any(|(n, _)| *n == name);
    let spring = matches!(current, Easing::Spring { .. });
    // A custom curve goes last among the curves, a custom spring last among the springs.
    if custom && !spring {
        v.push((name.clone(), *current));
    }
    v.extend(
        SPRINGS
            .iter()
            .map(|(n, b)| (n.to_string(), spring_from_bounce(*b))),
    );
    if custom && spring {
        v.push((name, *current));
    }
    v
}

// ---- Drawing ----

/// Draws the easing curve onto `square` (the on-screen location of the [0,1]² square).
fn paint_curve(
    ease: &Easing,
    square: Bounds<Pixels>,
    color: Hsla,
    width: f32,
    window: &mut gpui::Window,
) {
    let at = |u: f64, v: f64| {
        point(
            square.origin.x + square.size.width * u as f32,
            square.origin.y + square.size.height * (1.0 - v) as f32,
        )
    };
    let mut path = PathBuilder::stroke(px(width));
    const N: usize = 64;
    if *ease == Easing::Hold {
        path.move_to(at(0.0, 0.0));
        path.line_to(at(1.0, 0.0));
        path.line_to(at(1.0, 1.0));
    } else {
        for i in 0..=N {
            let u = i as f64 / N as f64;
            if i == 0 {
                path.move_to(at(u, ease.apply(u)));
            } else {
                path.line_to(at(u, ease.apply(u)));
            }
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn paint_line(
    a: gpui::Point<Pixels>,
    b: gpui::Point<Pixels>,
    color: Hsla,
    width: f32,
    window: &mut gpui::Window,
) {
    let mut p = PathBuilder::stroke(px(width));
    p.move_to(a);
    p.line_to(b);
    if let Ok(p) = p.build() {
        window.paint_path(p, color);
    }
}

/// A curve handle: a hollow dot ringed in the accent color.
fn paint_handle(c: gpui::Point<Pixels>, window: &mut gpui::Window) {
    window.paint_quad(
        gpui::fill(
            Bounds::new(point(c.x - px(6.), c.y - px(6.)), size(px(12.), px(12.))),
            theme::card(),
        )
        .corner_radii(px(6.))
        .border_widths(px(2.))
        .border_color(theme::accent()),
    );
}

/// A property's value over time, sampled for drawing: one line per number in the value
/// (x and y of a position are two lines).
pub struct ValueGraph {
    /// First and last keyframe, in layer-local seconds.
    pub span: (f64, f64),
    /// `lines[component][sample]`, evenly spaced over `span`.
    pub lines: Vec<Vec<f64>>,
    /// Keyframe positions along `span`, 0..1.
    pub keys: Vec<f64>,
    /// Lowest and highest value of any line (never equal).
    pub range: (f64, f64),
}

/// Samples the animated property at `path` across all of its keyframes. `None` for values that
/// are not numbers (colors, text) and for properties with fewer than two keyframes.
pub fn value_graph(layer: &Layer, path: &str, samples: usize) -> Option<ValueGraph> {
    use motioon_model::{Time, inspect};
    let times = inspect::property_key_times(&inspect::layer_value(layer, path)?);
    let (first, last) = (times.first()?.as_secs_f64(), times.last()?.as_secs_f64());
    if times.len() < 2 || last <= first {
        return None;
    }
    let numbers = |v: serde_json::Value| -> Option<Vec<f64>> {
        match v {
            serde_json::Value::Number(n) => Some(vec![n.as_f64()?]),
            serde_json::Value::Array(a) => a.iter().map(serde_json::Value::as_f64).collect(),
            _ => None,
        }
    };
    let samples = samples.max(2);
    let mut lines: Vec<Vec<f64>> = Vec::new();
    for i in 0..samples {
        let t = first + (last - first) * i as f64 / (samples - 1) as f64;
        let value = inspect::sample_layer_property(layer, path, Time::from_secs_f64(t)).ok()?;
        let parts = numbers(value)?;
        if lines.is_empty() {
            lines = vec![Vec::with_capacity(samples); parts.len()];
        }
        if parts.len() != lines.len() {
            return None;
        }
        for (line, v) in lines.iter_mut().zip(parts) {
            line.push(v);
        }
    }
    let all = || lines.iter().flatten().copied();
    let (lo, hi) = (
        all().fold(f64::MAX, f64::min),
        all().fold(f64::MIN, f64::max),
    );
    // A flat value still gets a band to sit in the middle of.
    let range = if hi - lo < 1e-9 {
        (lo - 1.0, hi + 1.0)
    } else {
        (lo, hi)
    };
    Some(ValueGraph {
        span: (first, last),
        lines,
        keys: times
            .iter()
            .map(|t| (t.as_secs_f64() - first) / (last - first))
            .collect(),
        range,
    })
}

/// Time (layer-local seconds) and the `component`-th number of keyframe `key`.
pub fn key_point(property: &serde_json::Value, key: usize, component: usize) -> Option<(f64, f64)> {
    let k = property.get("keyframes")?.get(key)?;
    let time = motioon_model::inspect::property_key_times(property)
        .get(key)?
        .as_secs_f64();
    let value = match k.get("v")? {
        serde_json::Value::Number(n) if component == 0 => n.as_f64()?,
        serde_json::Value::Array(a) => a.get(component)?.as_f64()?,
        _ => return None,
    };
    Some((time, value))
}

/// The property with keyframe `key` at `time` (layer-local seconds) and its `component`-th
/// number set to `value`. The time stays between the neighbouring keyframes and not before
/// the layer's start, so the keyframes keep their order; values are rounded to what the
/// Inspector shows.
pub fn with_key_moved(
    property: &serde_json::Value,
    key: usize,
    component: usize,
    value: f64,
    time: f64,
) -> Option<serde_json::Value> {
    use motioon_model::Time;
    const GAP: f64 = 0.01;
    let times = motioon_model::inspect::property_key_times(property);
    let lo = if key == 0 {
        0.0
    } else {
        times.get(key - 1)?.as_secs_f64() + GAP
    };
    let hi = times
        .get(key + 1)
        .map_or(f64::MAX, |t| t.as_secs_f64() - GAP);
    let time = motioon_model::round_to(time.clamp(lo, hi.max(lo)), 2);
    let value = motioon_model::round_to(value, 3);
    let mut out = property.clone();
    let k = out.get_mut("keyframes")?.get_mut(key)?;
    match k.get_mut("v")? {
        v @ serde_json::Value::Number(_) if component == 0 => *v = serde_json::json!(value),
        serde_json::Value::Array(a) => *a.get_mut(component)? = serde_json::json!(value),
        _ => return None,
    }
    k["t"] = serde_json::json!(Time::from_secs_f64(time).to_string());
    Some(out)
}

/// Small curve icon (for the transition chip and menu rows).
pub fn mini_curve(ease: Easing, color: Hsla, size_px: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            // Let overshooting curves fit too: y range based on the curve.
            let (lo, hi) = curve_range(&ease);
            let pad = 2.0;
            let h = f32::from(bounds.size.height) - pad * 2.0;
            let w = f32::from(bounds.size.width) - pad * 2.0;
            let s = h / (hi - lo) as f32;
            let square = Bounds::new(
                point(
                    bounds.origin.x + px(pad),
                    bounds.origin.y + px(pad + (hi as f32 - 1.0) * s),
                ),
                size(px(w), px(s)),
            );
            paint_curve(&ease, square, color, 1.2, window);
        },
    )
    .size(px(size_px))
    .flex_none()
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Curve,
    Spring,
}

fn kind_of(e: &Easing) -> Kind {
    match e {
        Easing::Spring { .. } => Kind::Spring,
        _ => Kind::Curve,
    }
}

impl Editor {
    /// Easing editor, if the selected transition is on this layer.
    pub fn easing_editor(&self, layer: &Layer, cx: &mut Context<Self>) -> Option<AnyElement> {
        let seg = self.segment.as_ref().filter(|s| s.layer == layer.id)?;
        let SegmentInfo { ease, from, to } = self.segment_info()?;
        let kind = kind_of(&ease);
        let title = crate::ui::track_label(layer, &seg.path);

        // ---- Preset menu ----
        let menu_items: Vec<(String, Easing)> = match kind {
            Kind::Curve => {
                let mut v = vec![
                    ("Linear".to_string(), Easing::Linear),
                    ("Hold".to_string(), Easing::Hold),
                ];
                v.extend(EasingPreset::all().map(|p| (preset_label(p.name()), Easing::Preset(p))));
                if let Some(p) = bezier_of(&ease) {
                    v.push(("Custom curve".to_string(), Easing::CubicBezier(p)));
                }
                v
            }
            Kind::Spring => {
                let mut v: Vec<(String, Easing)> = SPRINGS
                    .iter()
                    .map(|(n, b)| (n.to_string(), spring_from_bounce(*b)))
                    .collect();
                v.push(("Custom spring".to_string(), ease));
                v
            }
        };
        let current = ease_name(&ease);
        let menu_w = self.panes.right - 24.0;
        if !self.ease.menu {
            // Opened again, the list starts at its top.
            self.ease
                .menu_scroll
                .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        }
        let menu = self.ease.menu.then(|| {
            div()
                .id("ease-menu")
                .menu_trap("ease-menu", &self.focus_items.container("ease-menu", cx))
                .w(px(menu_w))
                .max_h(px(320.))
                .overflow_y_scroll()
                .track_scroll(&self.ease.menu_scroll)
                .p(px(4.))
                .rounded(px(theme::RADIUS_LG))
                .bg(theme::raised())
                .border_1()
                .border_color(theme::border())
                .shadow_lg()
                .child(theme::menu_rows(menu_items.into_iter().enumerate().map(
                    |(i, (name, e))| {
                        let selected = name == current;
                        div()
                            .id(("ease-item", i))
                            .relative()
                            .child(crate::debug_control::target(format!("ease-item:{name}")))
                            .focus_item(&self.focus_items, format!("ease-item:{i}"), cx)
                            .h(px(30.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(theme::RADIUS))
                            .text_size(px(12.5))
                            .text_color(if selected { theme::fg() } else { theme::fg2() })
                            .map(|d| theme::menu_row_fill(d, selected))
                            .active(|s| s.bg(theme::pressed()))
                            .child(mini_curve(
                                e,
                                if selected {
                                    theme::accent().into()
                                } else {
                                    theme::muted().into()
                                },
                                16.,
                            ))
                            .child(name)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_segment_ease(e);
                                this.ease.menu = false;
                                cx.notify();
                            }))
                    },
                )))
                .child(crate::smooth_scroll::scrollbar(
                    "ease-menu-scrollbar",
                    &self.ease.menu_scroll,
                ))
                .popup_in("ease-menu-in", true)
        });
        let editor = cx.entity().downgrade();
        let dropdown = crate::popover::popover(
            "ease-popover",
            self.ease.menu,
            menu,
            div()
                .id("ease-dropdown")
                .relative()
                .child(crate::debug_control::target("ease-dropdown"))
                .w_full()
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(theme::RADIUS))
                .bg(theme::card())
                .border_1()
                .border_color(if self.ease.menu {
                    theme::accent()
                } else {
                    theme::border()
                })
                .hover(|s| s.bg(theme::hover()))
                .text_size(px(12.5))
                .child(mini_curve(ease, theme::fg2().into(), 16.))
                .child(
                    div()
                        .flex_1()
                        .text_color(theme::fg())
                        .child(current.clone()),
                )
                .child(theme::icon("chevron-down", 13.).text_color(theme::muted()))
                .into_any_element(),
            move |open, cx| {
                let _ = editor.update(cx, |this, cx| {
                    this.ease.menu = open;
                    cx.notify();
                });
            },
        )
        .offset(px(4.))
        .w_full()
        .flex_none();

        // ---- Curve / Spring tabs ----
        let tab = |label: &'static str, k: Kind, make: Easing| {
            theme::tab(label, kind == k)
                .flex_1()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let now = this.segment_info().map(|i| kind_of(&i.ease));
                    if now != Some(k) {
                        this.set_segment_ease(make);
                    }
                    cx.notify();
                }))
        };
        let tabs = theme::segmented("ease-kind")
            .focus_on_press(&self.focus)
            .w_full()
            .child(tab(
                "Curve",
                Kind::Curve,
                Easing::Preset(EasingPreset::by_name("easeInOutCubic").expect("preset easing")),
            ))
            .child(tab("Spring", Kind::Spring, spring_from_bounce(0.25)));

        // ---- Curve area ----
        let plot_cell = self.ease.plot.clone();
        let range = self.ease.frozen.unwrap_or_else(|| plot_range(&ease));
        let handles = match ease {
            Easing::Hold | Easing::Spring { .. } => None,
            e => bezier_of(&e),
        };
        let peak = (kind == Kind::Spring).then(|| spring_peak(&ease));
        let plot = div()
            .id("ease-plot")
            .w_full()
            .h(px(PLOT_H))
            .flex_none()
            .overflow_hidden()
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.start_ease_handle(ev.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    move |area, _, _| {
                        let (lo, hi) = range;
                        let w = (f32::from(area.size.width) - 64.0).min(PLOT_MAX_W);
                        let h = f32::from(area.size.height);
                        let s = w.min((h - 48.0) / (hi - lo) as f32);
                        let top = f32::from(area.origin.y) + (h - (hi - lo) as f32 * s) / 2.0;
                        let square = Bounds::new(
                            point(
                                area.center().x - px(w / 2.0),
                                px(top + (hi as f32 - 1.0) * s),
                            ),
                            size(px(w), px(s)),
                        );
                        plot_cell.set(Some(EasePlot { square, area }));
                        square
                    },
                    move |_, sq, window, _| {
                        let at = |x: f64, y: f64| {
                            point(
                                sq.origin.x + sq.size.width * x as f32,
                                sq.origin.y + sq.size.height * (1.0 - y) as f32,
                            )
                        };
                        let guide: Hsla = theme::faint().into();
                        paint_line(at(0.0, 0.0), at(1.0, 0.0), guide.opacity(0.6), 1.5, window);
                        paint_line(at(0.0, 1.0), at(1.0, 1.0), guide.opacity(0.6), 1.5, window);
                        if let Some([x1, y1, x2, y2]) = handles {
                            let blue: Hsla = theme::accent().into();
                            paint_line(at(0.0, 0.0), at(x1, y1), blue, 1.5, window);
                            paint_line(at(1.0, 1.0), at(x2, y2), blue, 1.5, window);
                        }
                        paint_curve(&ease, sq, theme::fg().into(), 2.0, window);
                        if let Some([x1, y1, x2, y2]) = handles {
                            paint_handle(at(x1, y1), window);
                            paint_handle(at(x2, y2), window);
                        }
                        if let Some((u, v)) = peak {
                            paint_handle(at(u, v), window);
                        }
                    },
                )
                .size_full(),
            );

        // ---- Value over time ----
        // The whole animation of this property, so the selected transition is seen in context:
        // how far a spring overshoots in real units, how one transition runs into the next.
        let graph = value_graph(layer, &seg.path, 160).map(|g| {
            let playhead = self.layer_local(&layer.id).map(|t| t.as_secs_f64());
            let selected = (from.as_secs_f64(), to.as_secs_f64());
            // While a keyframe is dragged the scale stays as it was.
            let ((t0, t1), (lo, hi)) = self.ease.value_frozen.unwrap_or((g.span, g.range));
            let label = format!(
                "{} … {}",
                motioon_model::round_to(g.range.0, 2),
                motioon_model::round_to(g.range.1, 2)
            );
            let plot_cell = self.ease.value_plot.clone();
            // The selected transition's curve handles, in the graph's own scale: time across,
            // the value up. Only for a curve whose value actually changes.
            let tangent = bezier_of(&ease).filter(|_| ease != Easing::Hold).and_then(|p| {
                let prop = motioon_model::inspect::layer_value(layer, &seg.path)?;
                (0..g.lines.len()).find_map(|c| {
                    let (ta, va) = key_point(&prop, seg.index, c)?;
                    let (tb, vb) = key_point(&prop, seg.index + 1, c)?;
                    ((vb - va).abs() > 1e-9 && tb > ta).then_some((p, (ta, va), (tb, vb)))
                })
            });
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child("Value over time")
                        .child(theme::num(div()).child(label)),
                )
                .child(
                    div()
                        .id("value-graph")
                        .relative()
                        .child(crate::debug_control::target("value-graph"))
                        .w_full()
                        .h(px(120.))
                        .flex_none()
                        .overflow_hidden()
                        .rounded(px(theme::RADIUS))
                        .bg(theme::card())
                        .tooltip(theme::tooltip(
                            "Drag a keyframe to change its value and time, a square handle to shape the curve. Double click the curve to add a keyframe, a keyframe to remove it.",
                        ))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                if ev.click_count >= 2 {
                                    this.toggle_value_point(ev.position);
                                } else {
                                    this.start_value_point(ev.position);
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |area, _, window, _| {
                                    let pad = px(12.);
                                    let (w, h) = (
                                        area.size.width - pad * 2.,
                                        area.size.height - pad * 2.,
                                    );
                                    let at = |t: f64, v: f64| {
                                        point(
                                            area.origin.x
                                                + pad
                                                + w * ((t - t0) / (t1 - t0)) as f32,
                                            area.origin.y
                                                + pad
                                                + h * (1.0 - (v - lo) / (hi - lo)) as f32,
                                        )
                                    };
                                    // The selected transition as a band behind the lines.
                                    let (a, b) = (at(selected.0, lo).x, at(selected.1, lo).x);
                                    window.paint_quad(gpui::fill(
                                        Bounds::new(
                                            point(a, area.origin.y),
                                            size(b - a, area.size.height),
                                        ),
                                        theme::accent_bg(),
                                    ));
                                    let mut points = Vec::new();
                                    let span = g.span.1 - g.span.0;
                                    for (n, line) in g.lines.iter().enumerate() {
                                        let last = (line.len() - 1) as f64;
                                        let mut path = PathBuilder::stroke(px(1.5));
                                        for (i, v) in line.iter().enumerate() {
                                            let p = at(g.span.0 + span * i as f64 / last, *v);
                                            if i == 0 {
                                                path.move_to(p);
                                            } else {
                                                path.line_to(p);
                                            }
                                        }
                                        // The first number in the foreground color, the rest muted.
                                        let color: Hsla = if n == 0 {
                                            theme::fg().into()
                                        } else {
                                            theme::muted().into()
                                        };
                                        if let Ok(path) = path.build() {
                                            window.paint_path(path, color);
                                        }
                                        for (key, k) in g.keys.iter().enumerate() {
                                            let i = ((k * last).round() as usize).min(line.len() - 1);
                                            let c = at(g.span.0 + span * k, line[i]);
                                            points.push((key, n, c));
                                            paint_handle(c, window);
                                        }
                                    }
                                    // Curve handles: a line from each end of the transition.
                                    let tangents = tangent.map(|(p, (ta, va), (tb, vb))| {
                                        let (dt, dv) = (tb - ta, vb - va);
                                        let ends = [at(ta, va), at(tb, vb)];
                                        let handles = [
                                            at(ta + p[0] * dt, va + p[1] * dv),
                                            at(ta + p[2] * dt, va + p[3] * dv),
                                        ];
                                        for (end, handle) in ends.iter().zip(&handles) {
                                            paint_line(*end, *handle, theme::accent().into(), 1.0, window);
                                            window.paint_quad(
                                                gpui::fill(
                                                    Bounds::new(
                                                        point(handle.x - px(4.), handle.y - px(4.)),
                                                        size(px(8.), px(8.)),
                                                    ),
                                                    theme::accent(),
                                                )
                                                .corner_radii(px(2.)),
                                            );
                                        }
                                        let per_px = (
                                            (hi - lo) / f32::from(h).max(1.0) as f64,
                                            (t1 - t0) / f32::from(w).max(1.0) as f64,
                                        );
                                        (handles, (dt / per_px.1, dv / per_px.0))
                                    });
                                    *plot_cell.borrow_mut() = Some(crate::editor::ValuePlot {
                                        tangents,
                                        left: (area.origin.x + pad, t0),
                                        per_px: (
                                            (hi - lo) / f32::from(h).max(1.0) as f64,
                                            (t1 - t0) / f32::from(w).max(1.0) as f64,
                                        ),
                                        points,
                                    });
                                    if let Some(t) = playhead.filter(|t| (t0..=t1).contains(t)) {
                                        let x = at(t, lo).x;
                                        paint_line(
                                            point(x, area.origin.y),
                                            point(x, area.origin.y + area.size.height),
                                            theme::accent().into(),
                                            1.0,
                                            window,
                                        );
                                    }
                                },
                            )
                            .size_full(),
                        ),
                )
        });

        // ---- Value box ----
        let value_row = (ease != Easing::Hold).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .h(px(32.))
                        .pl(px(10.))
                        .pr(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(theme::RADIUS))
                        .bg(theme::card())
                        .text_size(px(12.5))
                        .child(
                            theme::icon(
                                if kind == Kind::Spring {
                                    "audio-waveform"
                                } else {
                                    "spline"
                                },
                                13.,
                            )
                            .text_color(theme::muted()),
                        )
                        .child(
                            theme::num(div())
                                .flex_1()
                                .relative()
                                .child(crate::debug_control::target("ease-input"))
                                // Esc puts back the easing's own value (gpui-kit's field passes it on).
                                .on_action(cx.listener(
                                    |this, _: &gpui_kit::component::input::Escape, window, cx| {
                                        let text = this.ease_text();
                                        this.ease
                                            .input
                                            .update(cx, |i, cx| i.set_value(text, window, cx));
                                        this.pending_focus =
                                            Some(crate::editor::PendingFocus::Editor);
                                        cx.notify();
                                    },
                                ))
                                .kit_no_tabs()
                                .child(
                                    crate::kit_field::input(&self.ease.input, 13.)
                                        .aria_label("Easing value"),
                                ),
                        ),
                )
                .when(kind == Kind::Curve, |d| {
                    d.child(
                        div()
                            .id("ease-reverse")
                            .flex_none()
                            .size(px(32.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(theme::RADIUS))
                            .bg(theme::card())
                            .hover(|s| s.bg(theme::hover()))
                            .child(theme::icon("arrow-right-left", 13.).text_color(theme::muted()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reverse_ease();
                                cx.notify();
                            })),
                    )
                })
        });

        Some(
            div()
                .w_full()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_baseline()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::fg())
                                        .child("Easing"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(theme::muted())
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .child(theme::mixed(format!("{title} · {from} → {to}"))),
                                ),
                        )
                        .child(
                            theme::icon_button("ease-close", "x", "Close", true).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.segment = None;
                                    this.ease.menu = false;
                                    cx.notify();
                                }),
                            ),
                        ),
                )
                .child(dropdown)
                .child(tabs)
                .child(plot)
                .when_some(value_row, |d, r| d.child(r))
                .when_some(graph, |d, g| d.child(g))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_graph_samples_every_number_of_the_value() {
        let layer: Layer = serde_json::from_value(serde_json::json!({
            "id": "a", "kind": "null",
            "opacity": {"keyframes": [{"t": "1s", "v": 0.0}, {"t": "2s", "v": 1.0}, {"t": "4s", "v": 0.5}]},
            "transform": {"position": {"keyframes": [{"t": "0s", "v": [0, 100]}, {"t": "1s", "v": [50, 100]}]}}
        }))
        .unwrap();
        let g = value_graph(&layer, "opacity", 31).unwrap();
        assert_eq!(g.span, (1.0, 4.0));
        assert_eq!(g.lines.len(), 1);
        assert_eq!(g.lines[0].len(), 31);
        assert_eq!(
            (g.lines[0][0], g.lines[0][10], g.lines[0][30]),
            (0.0, 1.0, 0.5)
        );
        assert_eq!(g.range, (0.0, 1.0));
        assert_eq!(g.keys.len(), 3);
        assert!((g.keys[1] - 1.0 / 3.0).abs() < 1e-9);

        // Two numbers: two lines; the flat one still has a range to be drawn in.
        let g = value_graph(&layer, "transform.position", 11).unwrap();
        assert_eq!(g.lines.len(), 2);
        assert_eq!(g.range, (0.0, 100.0));
        assert!(g.lines[1].iter().all(|v| *v == 100.0));

        // Not animated, or not there: nothing to draw.
        assert!(value_graph(&layer, "transform.rotation", 11).is_none());
        assert!(value_graph(&layer, "nope", 11).is_none());
    }

    #[test]
    fn dragged_keyframes_keep_their_order() {
        let prop = serde_json::json!({"keyframes": [
            {"t": "0s", "v": [0, 100]},
            {"t": "1s", "v": [50, 100], "ease": "easeOutCubic"},
            {"t": "2s", "v": [80, 100]}
        ]});
        assert_eq!(key_point(&prop, 1, 0), Some((1.0, 50.0)));
        assert_eq!(key_point(&prop, 1, 1), Some((1.0, 100.0)));
        assert_eq!(key_point(&prop, 3, 0), None);

        // The value of one number changes; the other number and the easing stay.
        let moved = with_key_moved(&prop, 1, 0, 64.1234, 1.0).unwrap();
        assert_eq!(moved["keyframes"][1]["v"], serde_json::json!([64.123, 100]));
        assert_eq!(moved["keyframes"][1]["ease"], "easeOutCubic");
        assert_eq!(key_point(&moved, 1, 0), Some((1.0, 64.123)));

        // Time: free between the neighbours, stopped just short of them.
        let t = |p: &serde_json::Value| key_point(p, 1, 0).unwrap().0;
        assert_eq!(t(&with_key_moved(&prop, 1, 0, 50.0, 1.4).unwrap()), 1.4);
        assert_eq!(t(&with_key_moved(&prop, 1, 0, 50.0, 5.0).unwrap()), 1.99);
        assert_eq!(t(&with_key_moved(&prop, 1, 0, 50.0, -3.0).unwrap()), 0.01);
        // The first keyframe cannot go before the layer's start, the last has no limit.
        assert_eq!(
            key_point(&with_key_moved(&prop, 0, 0, 0.0, -1.0).unwrap(), 0, 0)
                .unwrap()
                .0,
            0.0
        );
        assert_eq!(
            key_point(&with_key_moved(&prop, 2, 0, 80.0, 9.0).unwrap(), 2, 0)
                .unwrap()
                .0,
            9.0
        );

        // A single number.
        let prop = serde_json::json!({"keyframes": [{"t": "0s", "v": 0.0}, {"t": "1s", "v": 1.0}]});
        let moved = with_key_moved(&prop, 1, 0, 0.5, 1.0).unwrap();
        assert_eq!(moved["keyframes"][1]["v"], serde_json::json!(0.5));
        assert!(with_key_moved(&prop, 1, 1, 0.5, 1.0).is_none());
    }

    #[test]
    fn bounce_roundtrips_and_only_shape_matters() {
        for b in [0.0, 0.25, 0.6] {
            assert_eq!(spring_bounce(&spring_from_bounce(b)), Some(b));
        }
        // Same damping ratio → same curve (since it is fitted to the segment duration).
        let a = Easing::Spring {
            mass: 1.0,
            stiffness: 120.0,
            damping: 12.0,
        };
        let b = spring_from_bounce(spring_bounce(&a).unwrap());
        for i in 0..=10 {
            let u = i as f64 / 10.0;
            assert!((a.apply(u) - b.apply(u)).abs() < 0.02, "{u}");
        }
    }
}
