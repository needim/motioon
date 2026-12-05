//! The start window's pieces, drawn with the editor's tokens (`theme.rs`) so the start window
//! and the editor read as one app: pill buttons, chips, state badges, panels, the composer the
//! agent is asked through, and the sparkle that marks what the agent says.

use gpui::{AnyElement, Entity, FontWeight, Rgba, SharedString, div, prelude::*, px};

use crate::home_data::{Built, State, StripScene};
use crate::theme;
use gpui_kit::component::ThemeStyled;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Filled with the text color: the one thing to do next.
    Primary,
    /// Outlined.
    Secondary,
    /// Text only.
    Ghost,
}

/// What the start window's own buttons are made of: gpui-base's unstyled Button, which makes
/// it a Tab stop that runs on Enter or Space and is named `label` for assistive technology,
/// drawn in the start window's look, with [`ring`] when the keys focus it.
pub fn pressable(id: SharedString, label: SharedString) -> gpui_kit::base::Button {
    gpui_kit::base::Button::new(gpui::ElementId::Name(id.clone()))
        .accessibility_label(label)
        .relative()
        .child(crate::debug_control::target(id.to_string()))
        // From the leading edge, as a `div` lays out (gpui-base centers by default); the
        // buttons that center their label say so.
        .justify_start()
        .focus_visible(ring)
        // A press runs it without taking the keys, as a button does on the Mac: the focus
        // stays where it was (the window, for ⌘Z), and a button that goes away with its
        // press leaves nothing focused that is no longer there. Tab still reaches it.
        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
            window.prevent_default()
        })
}

/// The keys' focus on a [`pressable`]: the theme's focus ring drawn inside its edge, as
/// gpui-kit's tabs draw theirs, so it takes no room and nothing around it clips it. A
/// pressable that changes more on focus (a button shown only on hover) starts from this.
pub fn ring(style: gpui::StyleRefinement) -> gpui::StyleRefinement {
    style.shadow(vec![gpui::BoxShadow {
        color: theme::focus_ring().into(),
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: true,
    }])
}

/// `element` with the look `look` was given (its size, padding, type): a value drawn as text
/// and the box it is edited in share one look, built once on a `div`.
pub fn looking_like<E: Styled>(mut element: E, mut look: gpui::Div) -> E {
    use gpui::Refineable as _;
    let style = look.style().clone();
    element.style().refine(&style);
    element
}

/// A button, 30 high, with the start window's 8 px corners.
pub fn btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    kind: Kind,
) -> gpui_kit::base::Button {
    let label: SharedString = label.into();
    btn_look(pressable(id.into(), label.clone()), label, kind)
}

/// [`btn`] for a [`control`], which makes it a Tab stop and names it.
pub fn btn_area(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    kind: Kind,
) -> gpui::Stateful<gpui::Div> {
    btn_look(area(id.into()), label.into(), kind)
}

/// An element a [`control`] makes pressable: its id, and the target tests find it by.
fn area(id: SharedString) -> gpui::Stateful<gpui::Div> {
    div()
        .id(gpui::ElementId::Name(id.clone()))
        .relative()
        .child(crate::debug_control::target(id.to_string()))
}

fn btn_look<E: Styled + StatefulInteractiveElement + ParentElement + FluentBuilder>(
    element: E,
    label: SharedString,
    kind: Kind,
) -> E {
    element
        .flex_none()
        .h(px(30.))
        .px(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(8.))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .when(kind == Kind::Primary, |d| {
            d.bg(theme::fg())
                .text_color(theme::bg())
                .hover(|s| s.opacity(0.9))
                .active(|s| s.opacity(0.78))
        })
        .when(kind == Kind::Secondary, |d| {
            d.border_1()
                .border_color(theme::border())
                .text_color(theme::fg())
                .hover(|s| s.bg(theme::hover()))
        })
        .when(kind == Kind::Ghost, |d| {
            d.text_color(theme::fg2()).hover(|s| s.bg(theme::hover()))
        })
        .when(kind != Kind::Primary, |d| {
            d.active(|s| s.bg(theme::pressed()))
        })
        .child(label)
}

/// A smaller button (26 high) for suggestions: on the surface, framed.
pub fn small_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    filled: bool,
) -> gpui_kit::base::Button {
    let label: SharedString = label.into();
    pressable(id.into(), label.clone())
        .flex_none()
        .h(px(26.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(theme::TEXT_XS))
        .when(filled, |d| {
            d.bg(theme::card())
                .text_color(theme::fg())
                .hover(|s| s.bg(theme::hover()))
        })
        .when(!filled, |d| {
            d.bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .text_color(theme::fg2())
                .hover(|s| s.bg(theme::hover()))
        })
        .active(|s| s.bg(theme::pressed()))
        .child(label)
}

/// A format's id as people read it: a preset's ratio ("9x16" → "9:16", "9x16-2" too), a size
/// of its own as its pixels ("2000x2000" → "2000×2000", not a ratio no one says), else the id.
pub fn format_label(id: &str) -> String {
    let base = id.split('-').next().unwrap_or(id);
    if motioon_model::FORMAT_PRESETS.iter().any(|p| p.id == base) {
        return base.replace('x', ":");
    }
    match base.split_once('x') {
        Some((w, h)) if w.parse::<u32>().is_ok() && h.parse::<u32>().is_ok() => format!("{w}×{h}"),
        _ => id.to_string(),
    }
}

/// A format label on a cover: "9:16".
pub fn format_tag(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .px(px(6.))
        .rounded_full()
        .bg(theme::picture_chip())
        .text_color(theme::on_picture_chip())
        .font_family(theme::MONO)
        .text_size(px(10.5))
        .line_height(px(16.))
        .child(text.into())
}

/// A project's state as a badge, in its colors.
impl State {
    pub fn badge(self) -> gpui_kit::component::tag::Tag {
        let (fg, bg) = match self {
            State::Storyboard => (theme::fg2(), theme::raised()),
            State::Building => (theme::accent_text(), theme::accent_bg()),
            State::NeedsYou => (theme::warn(), theme::warn_bg()),
            State::Ready => (theme::success(), theme::success_bg()),
            State::Failed => (theme::danger_text(), theme::danger_bg()),
        };
        theme::badge(self.label(), fg, bg)
    }
}

/// What a project's card shows: its cover (the first scene's words on a brand color, its
/// formats), its name and state, its scenes and a line about it.
#[derive(Clone, Debug)]
pub struct ProjectCard {
    /// The project's file name, which names its card and its delete button.
    pub stem: String,
    pub name: String,
    pub cover: String,
    pub cover_bg: Rgba,
    pub family: Option<String>,
    /// The formats' ids ("9x16").
    pub formats: Vec<String>,
    pub state: State,
    pub scenes: Vec<StripScene>,
    pub note: String,
}

/// A project's card on the Projects page; `on_delete` runs its delete button, which shows
/// while the pointer is on the card or the keys are on the button. The page makes the card
/// a [`control`] that opens the project.
pub fn project_card(
    card: &ProjectCard,
    on_delete: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let stem = &card.stem;
    // Named for the project, not its place: the cards are filtered and reordered.
    let group = SharedString::from(format!("card:{stem}"));
    div()
        .id(SharedString::from(format!("project-card:{stem}")))
        .group(group.clone())
        .relative()
        .child(crate::debug_control::target(format!("project:{stem}")))
        // As tall as the row's tallest card (one with scenes has a strip the others do not).
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(px(12.))
        // Not clipped: the focus ring is drawn outside the card; the picture clips its own corners.
        .bg(theme::surface())
        .border_1()
        .border_color(if card.state == State::Building {
            theme::accent()
        } else {
            theme::border()
        })
        .hover(|s| s.border_color(theme::control_border()))
        .child(
            div()
                .h(px(116.))
                .px(px(16.))
                .py(px(14.))
                .flex()
                .flex_col()
                .justify_between()
                .rounded_t(px(11.))
                .overflow_hidden()
                .bg(card.cover_bg)
                .text_color(theme::ink_on(card.cover_bg))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        // Delete, there when the pointer is on the card.
                        .child(
                            pressable(
                                SharedString::from(format!("project-delete:{stem}")),
                                "Delete project…".into(),
                            )
                            .size(px(22.))
                            .justify_center()
                            .rounded(px(6.))
                            .bg(theme::picture_chip())
                            .opacity(0.)
                            .group_hover(group.clone(), |s| s.opacity(1.))
                            // Shown to the keys as to the pointer: not hidden while focused.
                            .focus_visible(|s| ring(s).opacity(1.))
                            .tooltip(theme::tooltip("Delete project…"))
                            .child(theme::icon("trash-2", 12.).text_color(theme::on_picture_chip()))
                            // The press deletes; it does not open the project too.
                            .on_click(move |event, window, cx| {
                                cx.stop_propagation();
                                on_delete(event, window, cx);
                            }),
                        )
                        .child(div().flex_1())
                        .children(card.formats.iter().map(|id| format_tag(format_label(id)))),
                )
                .child(
                    div()
                        .when_some(card.family.clone(), |d, f| {
                            d.font_family(SharedString::from(f))
                        })
                        .text_size(px(26.))
                        .font_weight(FontWeight::BOLD)
                        .lines(2, 28.)
                        .child(card.cover.clone()),
                ),
        )
        .child(
            div()
                .px(px(14.))
                .pt(px(12.))
                .pb(px(14.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .lines(2, 18.)
                                .child(card.name.clone()),
                        )
                        .child(card.state.badge().flex_none()),
                )
                .when(!card.scenes.is_empty(), |d| {
                    d.child(scene_strip(&card.scenes, 20.))
                })
                .child(
                    div()
                        .min_h(px(32.))
                        .flex()
                        .gap(px(6.))
                        .child(mark(12.).flex_none().mt(px(2.)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(11.5))
                                .text_color(theme::muted())
                                .lines(2, 16.)
                                .child(card.note.clone()),
                        ),
                ),
        )
}

/// A workspace in the strip's workspace menu: its initial in its brand's square (`square`),
/// ringed when it is the one shown (`on`), its name and a fact ("3 projects", "2 waiting").
/// The menu makes it a [`control`] that opens the workspace.
pub fn workspace_row(
    i: usize,
    path: &std::path::Path,
    name: &str,
    fact: &str,
    on: bool,
    square: impl IntoElement,
) -> gpui::Stateful<gpui::Div> {
    // The workspace shown has a ring around its initial.
    let square = div().flex_none().child(square);
    let square = if on {
        div()
            .flex_none()
            .p(px(1.5))
            .m(px(-3.5))
            .rounded(px(8.))
            .border_2()
            .border_color(theme::accent_text())
            .child(square)
    } else {
        square
    };
    div()
        .id(SharedString::from(format!("ws-menu-{i}")))
        .relative()
        .child(crate::debug_control::target(format!("ws-menu:{i}")))
        .child(crate::debug_control::target(format!(
            "ws-path:{}",
            path.display()
        )))
        .flex_none()
        .h(px(36.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(8.))
        .text_size(px(12.5))
        .when(!on, |d| d.text_color(theme::fg2()))
        .map(|d| theme::menu_row_fill(d, on))
        .child(square)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(on, |d| {
                    d.font_weight(FontWeight::MEDIUM).text_color(theme::fg())
                })
                .child(name.to_string()),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(11.))
                .text_color(if on { theme::fg2() } else { theme::muted() })
                .child(fact.to_string()),
        )
}

/// A raised panel: surface fill, thin border, large radius.
pub fn panel() -> gpui::Div {
    div()
        .rounded(px(theme::RADIUS_LG))
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
}

/// A section title (13 Medium).
pub fn title(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::fg())
        .child(text.into())
}

/// A page title (18 Semibold).
pub fn h1(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(18.))
        .line_height(px(24.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::fg())
        .child(text.into())
}

/// A muted line under a title.
pub fn note(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(theme::TEXT_XS))
        .line_height(px(16.))
        .text_color(theme::muted())
        .child(text.into())
}

/// The mark of what the agent does or says.
pub fn sparkle(size: f32) -> gpui::Svg {
    theme::icon("sparkles", size).text_color(theme::accent_text())
}

/// A text box of several lines (its text `size` px) in a frame; a click anywhere in it puts
/// the cursor in it. Tab and ⇧Tab go on to the page's next and previous stop.
pub fn boxed(
    home: &crate::home::Home,
    label: &'static str,
    target: &'static str,
    (input, size): (&Entity<gpui_kit::component::input::TextareaState>, f32),
    min_h: f32,
    cx: &gpui::App,
) -> AnyElement {
    use crate::focus::KitField as _;
    let focus_input = input.clone();
    div()
        .id(target)
        .relative()
        .child(crate::debug_control::target(target))
        .child(crate::accessibility::owned_text(
            input.clone(),
            ("Storyboard", target, label),
            Some(home.storyboard_scroll.clone()),
            cx,
        ))
        .min_h(px(min_h))
        // The field lays out at most eight lines and scrolls the rest inside: clipped here,
        // so it never draws past the box.
        .overflow_hidden()
        // The kit pads a text area's lines by 4 px at the sides and none above.
        .px(px(6.))
        .py(px(10.))
        .rounded(px(theme::RADIUS))
        .bg(theme::card())
        .border_1()
        .border_color(theme::border())
        .cursor_text()
        .on_click(move |_, window, cx| {
            window.focus(&gpui::Focusable::focus_handle(focus_input.read(cx), cx), cx)
        })
        .kit_tabs()
        // Its accessibility node is the box's own (`owned_text`, which scrolls the page to it).
        .child(
            crate::kit_field::area(input, size).role(gpui_kit::base::RoleOverride::Presentational),
        )
        .into_any_element()
}

/// A small square of a color.
pub fn swatch(color: Rgba, size: f32) -> gpui::Div {
    div().flex_none().size(px(size)).rounded(px(4.)).bg(color)
}

#[cfg(test)]
mod label_tests {

    #[test]
    fn a_format_is_named_by_its_ratio_or_by_its_own_size() {
        assert_eq!(super::format_label("9x16"), "9:16");
        assert_eq!(super::format_label("1x1-2"), "1:1");
        assert_eq!(super::format_label("2000x2000"), "2000×2000");
        assert_eq!(super::format_label("billboard"), "billboard");
    }
}

/// Scenes side by side, as long as they last: built ones filled, the one being built in the
/// accent, the rest dashed.
pub fn scene_strip(scenes: &[StripScene], height: f32) -> gpui::Div {
    div()
        .flex()
        .gap(px(2.))
        .h(px(height))
        .children(scenes.iter().map(|s| strip_cell(s, height)))
}

/// One scene of a [`scene_strip`], as wide as it is long.
pub fn strip_cell(s: &StripScene, height: f32) -> gpui::Div {
    {
        let base = div()
            .flex_grow(1.)
            .flex_basis(px(0.))
            .min_w_0()
            .px(px(5.))
            .overflow_hidden()
            .whitespace_nowrap()
            // A name cut short says so; the storyboard shows it whole.
            .text_ellipsis()
            .rounded(px(4.))
            .text_size(px(10.5))
            .line_height(px(height - 2.))
            .border_1();
        // Lengths weigh the widths (GPUI's flex grow is a float).
        let base = base.flex_grow_ratio(s.secs.max(0.3) as f32);
        match s.look {
            Built::Done => base
                .bg(theme::selected())
                .border_color(theme::selected())
                .text_color(theme::fg()),
            Built::Building => base
                .bg(theme::accent_bg_strong())
                .border_color(theme::accent())
                .text_color(theme::fg()),
            Built::Written => base
                .border_dashed()
                .border_color(theme::control_border())
                .text_color(theme::muted()),
        }
        .child(s.name.clone())
    }
}

/// Text that wraps and shows at most `lines` lines of `line_h` each, its last line ending in
/// an ellipsis when there is more (GPUI clamps wrapped text to the width it lays out at).
pub trait Lines: Styled + Sized {
    fn lines(self, lines: usize, line_h: f32) -> Self {
        self.min_w_0()
            .line_height(px(line_h))
            .max_h(px(line_h * lines as f32))
            .text_ellipsis()
            .line_clamp(lines)
    }
}

impl<T: Styled> Lines for T {}

/// `flex-grow` with a weight (GPUI's `flex_grow` sets 1).
pub trait FlexGrowRatio {
    fn flex_grow_ratio(self, ratio: f32) -> Self;
}

impl<T: Styled> FlexGrowRatio for T {
    fn flex_grow_ratio(mut self, ratio: f32) -> Self {
        self.style().flex_grow = Some(ratio);
        self
    }
}

/// A page that scrolls: a plain box with the page's column inside. A scrolling flex column
/// shrank its children to fit, and a child that clips or scrolls itself (a list, a text field,
/// a clipped card) gave way, so the page ended short of its last lines.
///
/// Room for the agent bar, which floats over the window's foot, is kept under the last line.
pub fn scrolling(id: &'static str, page: impl IntoElement) -> AnyElement {
    div()
        .id(id)
        .size_full()
        .mt(-RING_ROOM)
        .overflow_y_scroll()
        .child(div().pt(RING_ROOM).child(page))
        .child(div().h(px(crate::agent_bar_view::BAR_ROOM)))
        .into_any_element()
}

/// The room a scrolled page leaves above its first row, so a control there shows its whole
/// focus ring (gpui-kit draws it 3 px outside the control, and the scroll clips): the scroll
/// starts that much higher, so the page stays where it was.
const RING_ROOM: gpui::Pixels = px(4.);

/// An answer to the agent's question, 28 high: the first one filled, the others framed.
pub fn answer_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    primary: bool,
) -> gpui_kit::base::Button {
    let label: SharedString = label.into();
    answer_look(pressable(id.into(), label.clone()), label, primary)
}

/// [`answer_btn`] for a [`control`], which makes it a Tab stop and names it.
pub fn answer_area(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    primary: bool,
) -> gpui::Stateful<gpui::Div> {
    answer_look(area(id.into()), label.into(), primary)
}

fn answer_look<E: Styled + StatefulInteractiveElement + ParentElement + FluentBuilder>(
    element: E,
    label: SharedString,
    primary: bool,
) -> E {
    element
        .flex_none()
        .h(px(28.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .when(primary, |d| {
            d.bg(theme::fg())
                .text_color(theme::bg())
                .hover(|s| s.opacity(0.9))
        })
        .when(!primary, |d| {
            d.border_1()
                .border_color(theme::control_border())
                .text_color(theme::fg())
                .hover(|s| s.bg(theme::hover()))
                .active(|s| s.bg(theme::pressed()))
        })
        .when(primary, |d| d.active(|s| s.opacity(0.78)))
        .child(label)
}

/// A quiet command in a card or a line (Undo, Edit, Render again): gpui-kit's ghost Button,
/// small, so it is a Tab stop with the kit's focus ring and runs on Enter or Space. A command
/// never looks like a link: links are for web pages.
pub fn ghost_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::{Sizable as _, button::ButtonVariants as _};
    let id: SharedString = id.into();
    gpui_kit::component::button::Button::new(gpui::ElementId::Name(id.clone()))
        .ghost()
        .small()
        .label(label)
        .relative()
        .child(crate::debug_control::target(id.to_string()))
}

/// A segmented control: a framed row of choices (`seg_item`), the editor's strip.
pub fn seg(id: impl Into<gpui::ElementId>) -> theme::Segmented {
    theme::segmented(id)
}

/// A choice of a [`seg`], found by the scenarios by its `id`.
pub fn seg_item(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
) -> gpui_kit::component::tab::Tab {
    let id: SharedString = id.into();
    theme::tab(label, on).child(crate::debug_control::target(id.to_string()))
}

/// A row of choices that fills its width (download options, effort): 28 high, unframed.
pub fn seg_fill() -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(2.))
        .h(px(28.))
        .p(px(2.))
        .rounded(px(8.))
        .bg(theme::card())
}

/// A choice of a [`seg_fill`].
pub fn seg_fill_item(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    let id: SharedString = id.into();
    div()
        .id(gpui::ElementId::Name(id.clone()))
        .relative()
        .child(crate::debug_control::target(id.to_string()))
        .flex_1()
        .h(px(24.))
        .px(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_size(px(11.5))
        .when(on, |d| {
            d.bg(theme::selected())
                .text_color(theme::fg())
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!on, |d| {
            d.text_color(theme::muted()).hover(|s| s.bg(theme::hover()))
        })
        .active(|s| s.bg(theme::pressed()))
        .child(label.into())
}

/// The agent's mark (a four-pointed star), in the accent's text color.
pub fn mark(size: f32) -> gpui::Svg {
    theme::icon("agent-mark", size).text_color(theme::accent_text())
}

/// A page's title row: the title, then what follows it; 20 / 24 / 16 around it. As tall as
/// a button whether or not it has one, so the title is at the same place on every page.
pub fn page_header(title: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex_none()
        .h(px(32. + 20. + 16.))
        .px(px(24.))
        .pt(px(20.))
        .pb(px(16.))
        .flex()
        .items_center()
        .gap(px(12.))
        .child(
            div()
                .relative()
                .child(crate::debug_control::target("page-title"))
                .child(h1(title)),
        )
}

/// Equal columns that wrap into rows: each child takes `1 / n` of the width, `gap` apart.
/// (GPUI's grid gave the rows of cards no height.)
pub fn columns(n: usize, gap: f32, children: impl IntoIterator<Item = AnyElement>) -> gpui::Div {
    let half = gap / 2.;
    div()
        .mx(px(-half))
        .flex()
        .flex_wrap()
        .children(children.into_iter().map(move |c| {
            div()
                .w(gpui::relative(1. / n as f32))
                .px(px(half))
                .pb(px(gap))
                .flex()
                .flex_col()
                .child(c)
        }))
}

/// A fixed-height grid keeps its scroll extent while building just the rows near the viewport.
#[derive(Clone, Default)]
pub(crate) struct GridWindow {
    range: std::rc::Rc<std::cell::Cell<(usize, usize)>>,
}

impl GridWindow {
    pub(crate) fn rows(&self, count: usize) -> std::ops::Range<usize> {
        if eager_grid() {
            return 0..count;
        }
        let (start, end) = self.range.get();
        let end = if end == 0 { 12 } else { end };
        start.min(count)..end.min(count)
    }

    pub(crate) fn measure(
        &self,
        scroll: gpui::ScrollHandle,
        height: f32,
        count: usize,
    ) -> impl IntoElement {
        let range = self.range.clone();
        gpui::canvas(
            move |bounds, window, _| {
                let clip = scroll.bounds();
                let view = f32::from(clip.size.height);
                if view <= 0. {
                    return;
                }
                let y = f32::from(clip.top() - bounds.top());
                let start = ((y - view) / height).floor().max(0.) as usize;
                let end = ((y + 2. * view) / height).ceil().max(1.) as usize;
                let next = (start.min(count), end.min(count));
                if range.replace(next) != next {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

fn eager_grid() -> bool {
    crate::debug_control::launch().eager_grid
}

pub(crate) fn scrolling_with(
    id: &'static str,
    scroll: &gpui::ScrollHandle,
    page: impl IntoElement,
) -> AnyElement {
    div()
        .id(id)
        .size_full()
        .mt(-RING_ROOM)
        .overflow_y_scroll()
        .track_scroll(scroll)
        .child(div().pt(RING_ROOM).child(page))
        .child(div().h(px(crate::agent_bar_view::BAR_ROOM)))
        .into_any_element()
}

pub(crate) fn compact_filename(name: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let parts = name.graphemes(true).collect::<Vec<_>>();
    if parts.len() <= 28 {
        return name.into();
    }
    format!(
        "{}…{}",
        parts[..11].concat(),
        parts[parts.len() - 14..].concat()
    )
}

/// Shares one action between mouse, keyboard and the native accessibility tree.
pub(crate) fn control(
    element: gpui::Stateful<gpui::Div>,
    home: &mut crate::home::Home,
    window: &gpui::Window,
    cx: &mut Context<crate::home::Home>,
    labels: (
        &'static str,
        impl Into<String>,
        impl Into<String>,
        Option<bool>,
    ),
    action: impl Fn(&mut crate::home::Home, &mut gpui::Window, &mut Context<crate::home::Home>)
    + 'static,
) -> gpui::Stateful<gpui::Div> {
    let action = std::rc::Rc::new(action);
    let click_action = action.clone();
    accessible(element, home, window, cx, labels, action)
        .on_click(cx.listener(move |home, _, window, cx| click_action(home, window, cx)))
}

/// A [`control`] that is the trigger of a popover (`crate::popover`): the popover takes the
/// press, Enter and Space, and opens or closes on them, so `action` is only the
/// accessibility node's (VoiceOver's press). The control keeps its focus, Tab stop and ring:
/// focused when the menu opens, it is where the popover gives the focus back.
pub(crate) fn popover_trigger(
    element: gpui::Stateful<gpui::Div>,
    home: &mut crate::home::Home,
    window: &gpui::Window,
    cx: &mut Context<crate::home::Home>,
    labels: (
        &'static str,
        impl Into<String>,
        impl Into<String>,
        Option<bool>,
    ),
    action: impl Fn(&mut crate::home::Home, &mut gpui::Window, &mut Context<crate::home::Home>)
    + 'static,
) -> gpui::Stateful<gpui::Div> {
    accessible(element, home, window, cx, labels, std::rc::Rc::new(action))
}

/// The control's focus (a Tab stop, kept in `control_focus` by its id), the scroll that
/// brings it into view when the keys reach it, and its accessibility node running `action`.
fn accessible<
    F: Fn(&mut crate::home::Home, &mut gpui::Window, &mut Context<crate::home::Home>) + 'static,
>(
    element: gpui::Stateful<gpui::Div>,
    home: &mut crate::home::Home,
    window: &gpui::Window,
    cx: &mut Context<crate::home::Home>,
    (group, id, label, selected): (
        &'static str,
        impl Into<String>,
        impl Into<String>,
        Option<bool>,
    ),
    action: std::rc::Rc<F>,
) -> gpui::Stateful<gpui::Div> {
    let id = id.into();
    let focus = home
        .control_focus
        .entry(id.clone())
        .or_insert_with(|| cx.focus_handle().tab_stop(true))
        .clone();
    let scroll = match group {
        "Brand" => Some(home.brand.scroll.clone()),
        "Projects" => Some(home.projects.scroll.clone()),
        "Skills" => Some(home.skills.scroll.clone()),
        "Storyboard" => Some(home.storyboard_scroll.clone()),
        "Download options" => Some(home.result.download_scroll.clone()),
        "Media" => Some(home.media.scroll.clone()),
        "Components" => Some(home.components.scroll.clone()),
        _ => None,
    };
    let keyboard_scroll = scroll.clone().map(|scroll| {
        let focus = focus.clone();
        let target = home.reveal_focus.clone();
        gpui::canvas(
            move |bounds, window, _| {
                if focus.is_focused(window) && target.borrow().as_ref() == Some(&focus) {
                    target.borrow_mut().take();
                    let before = scroll.offset();
                    let mut offset = before;
                    // With its focus ring in view too.
                    let (top, bottom) = (bounds.top() - RING_ROOM, bounds.bottom() + RING_ROOM);
                    if top < scroll.bounds().top() {
                        offset.y += scroll.bounds().top() - top;
                    } else if bottom > scroll.bounds().bottom() {
                        offset.y += scroll.bounds().bottom() - bottom;
                    }
                    offset.y = offset.y.clamp(-scroll.max_offset().y, px(0.));
                    if offset != before {
                        scroll.set_offset(offset);
                        window.request_animation_frame();
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    });
    // The ring is for the keys, as on the web (:focus-visible): a click focuses quietly.
    let ring = focus.is_focused(window) && window.last_input_was_keyboard();
    element
        .relative()
        .track_focus(&focus)
        .when(ring, |element| {
            element
                .focus_ring_style(window, cx)
                .child(crate::debug_control::target("focus-ring"))
        })
        .children(keyboard_scroll)
        .child(crate::accessibility::owned_button(
            cx,
            (group, id, label.into(), selected),
            scroll,
            action,
        ))
}
