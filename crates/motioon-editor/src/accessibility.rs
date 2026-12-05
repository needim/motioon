//! Accessibility for the editor's custom drawn controls, published through GPUI's own tree
//! (AccessKit). Each control lays an invisible node over itself: its role, label and value,
//! and the actions assistive technology may ask of it (press, set the value, step, scroll
//! into view). gpui-kit's components publish their own nodes the same way.

use std::cell::Cell;
use std::rc::Rc;

use gpui::accesskit::{Action, ActionData};
use gpui::{
    App, Bounds, Context, Div, InteractiveElement, IntoElement, ParentElement, Pixels, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, canvas, div,
};
use objc2_foundation::NSString;

use crate::editor::Editor;

pub(crate) enum Input {
    Press,
    Set(String),
    Step(f64),
    ScrollIntoView,
}

#[derive(PartialEq)]
pub(crate) enum Value {
    /// `selected` for one of a set to choose from (a tab, a page, a card): published as a tab,
    /// which macOS reads as selected or not. `None` for a button that only acts.
    Button {
        selected: Option<bool>,
    },
    /// A row of the layer tree.
    Row {
        selected: bool,
    },
    Text(String),
    Slider {
        seconds: f64,
        duration: f64,
    },
}

/// Where the control was last laid out, and the clip it was drawn in: a control scrolled
/// out of its list is scrolled back before it acts.
type Place = Rc<Cell<Option<(Bounds<Pixels>, Bounds<Pixels>)>>>;
type Handler = Rc<dyn Fn(Input, &mut Window, &mut App)>;

/// The invisible node laid over a control.
fn node(
    group: &str,
    key: &str,
    label: String,
    value: Value,
    place: Place,
    handler: Handler,
) -> Stateful<Div> {
    let slider = matches!(value, Value::Slider { .. });
    let node = div()
        .id(SharedString::from(format!("ax:{group}:{key}")))
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .aria_label(label)
        .child(
            canvas(
                move |bounds, window, _| place.set(Some((bounds, window.content_mask().bounds))),
                |_, _, _, _| {},
            )
            .size_full(),
        );
    let node = match value {
        Value::Button { selected: None } => node.role(Role::Button),
        Value::Button {
            selected: Some(selected),
        } => node.role(Role::Tab).aria_selected(selected),
        Value::Row { selected } => node.role(Role::TreeItem).aria_selected(selected),
        Value::Text(text) => node.role(Role::TextInput).aria_value(text),
        Value::Slider { seconds, duration } => node
            .role(Role::Slider)
            .aria_numeric_value(seconds)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(duration),
    };
    let on = |input: fn(Option<&ActionData>) -> Option<Input>| {
        let handler = handler.clone();
        move |data: Option<&ActionData>, window: &mut Window, cx: &mut App| {
            if let Some(input) = input(data) {
                handler(input, window, cx);
            }
        }
    };
    let node = node
        .on_a11y_action(Action::Click, on(|_| Some(Input::Press)))
        .on_a11y_action(Action::ScrollIntoView, on(|_| Some(Input::ScrollIntoView)))
        .on_a11y_action(
            Action::SetValue,
            on(|data| match data {
                Some(ActionData::Value(text)) => Some(Input::Set(text.to_string())),
                Some(ActionData::NumericValue(n)) => Some(Input::Set(n.to_string())),
                _ => None,
            }),
        );
    if slider {
        node.on_a11y_action(Action::Increment, on(|_| Some(Input::Step(1.))))
            .on_a11y_action(Action::Decrement, on(|_| Some(Input::Step(-1.))))
    } else {
        node
    }
}

/// How far a scroll must move for a control to be inside its clip.
fn into_view(bounds: Bounds<Pixels>, clip: Bounds<Pixels>) -> Pixels {
    if bounds.top() < clip.top() {
        clip.top() - bounds.top()
    } else if bounds.bottom() > clip.bottom() {
        clip.bottom() - bounds.bottom()
    } else {
        gpui::px(0.)
    }
}

/// A control of the editor; the node follows the real control's layout. `scroll` is the area
/// it is in, scrolled to bring it into view when it is reached while clipped.
pub(crate) fn control(
    cx: &Context<Editor>,
    group: &'static str,
    scroll: Option<gpui::ScrollHandle>,
    key: impl Into<String>,
    label: impl Into<String>,
    value: Value,
    action: impl Fn(&mut Editor, Input, &mut Window, &mut Context<Editor>) + 'static,
) -> impl IntoElement {
    let editor = cx.entity().downgrade();
    let place = Place::default();
    let handler: Handler = Rc::new({
        let place = place.clone();
        move |input, window, cx| {
            let _ = editor.update(cx, |editor, cx| {
                if editor.overlays.open.is_some() || crate::shutdown::closing(window) {
                    return;
                }
                if let Some((bounds, clip)) = place.get() {
                    let clipped = !clip.contains(&bounds.origin) || bounds.bottom() > clip.bottom();
                    if let Some(scroll) = scroll
                        .as_ref()
                        .filter(|_| clipped || matches!(input, Input::ScrollIntoView))
                    {
                        let mut offset = scroll.offset();
                        offset.y = (offset.y + into_view(bounds, clip))
                            .clamp(-scroll.max_offset().y, gpui::px(0.));
                        scroll.set_offset(offset);
                    }
                }
                if !matches!(input, Input::ScrollIntoView) {
                    action(editor, input, window, cx);
                }
                cx.notify();
            });
        }
    });
    node(group, &key.into(), label.into(), value, place, handler)
}

pub(crate) fn button(
    cx: &Context<Editor>,
    group: &'static str,
    scroll: Option<gpui::ScrollHandle>,
    key: impl Into<String>,
    label: impl Into<String>,
    value: Value,
    action: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) -> impl IntoElement {
    control(
        cx,
        group,
        scroll,
        key,
        label,
        value,
        move |editor, input, window, cx| {
            if matches!(input, Input::Press) {
                action(editor, window, cx);
            }
        },
    )
}

fn reveal(scroll: &gpui::ScrollHandle, bounds: Bounds<Pixels>) {
    let mut offset = scroll.offset();
    offset.y += into_view(bounds, scroll.bounds());
    scroll.set_offset(offset);
}

/// A button of another view than the editor, scrolled into view in its own list.
pub(crate) fn owned_button<T: 'static, F: Fn(&mut T, &mut Window, &mut Context<T>) + 'static>(
    cx: &Context<T>,
    (group, key, label, selected): (&'static str, String, String, Option<bool>),
    scroll: Option<gpui::ScrollHandle>,
    action: Rc<F>,
) -> impl IntoElement + use<T, F> {
    let owner = cx.entity().downgrade();
    let place = Place::default();
    let handler: Handler = Rc::new({
        let place = place.clone();
        move |input, window, cx| {
            if crate::shutdown::closing(window)
                || !matches!(input, Input::Press | Input::ScrollIntoView)
            {
                return;
            }
            if let (Some(scroll), Some((bounds, _))) = (&scroll, place.get()) {
                reveal(scroll, bounds);
            }
            let _ = owner.update(cx, |owner, cx| {
                if matches!(input, Input::Press) {
                    action(owner, window, cx);
                }
                cx.notify();
            });
        }
    });
    node(
        group,
        &key,
        label,
        Value::Button { selected },
        place,
        handler,
    )
}

/// A text box: native text-field actions use the same input and editing state as the keys.
pub(crate) fn owned_text(
    input: gpui::Entity<gpui_kit::component::input::TextareaState>,
    (group, key, label): (&'static str, &'static str, &'static str),
    scroll: Option<gpui::ScrollHandle>,
    cx: &App,
) -> impl IntoElement {
    use gpui::Focusable as _;
    let value = Value::Text(input.read(cx).value().to_string());
    let input = input.downgrade();
    let place = Place::default();
    let handler: Handler = Rc::new({
        let place = place.clone();
        move |action, window, cx| {
            if crate::shutdown::closing(window) {
                return;
            }
            if let (Some(scroll), Some((bounds, _))) = (&scroll, place.get()) {
                reveal(scroll, bounds);
            }
            let _ = input.update(cx, |field, cx| match action {
                Input::Press => window.focus(&field.focus_handle(cx), cx),
                Input::Set(text) => field.set_value(text, window, cx),
                Input::ScrollIntoView => cx.notify(),
                Input::Step(_) => {}
            });
            window.refresh();
        }
    });
    node(group, key, label.into(), value, place, handler)
}

/// Says something to a screen reader (AccessKit has no announcement of its own here).
pub(crate) fn announce(window: &Window, text: &str) {
    use objc2_app_kit::{
        NSAccessibilityAnnouncementKey, NSAccessibilityAnnouncementRequestedNotification,
        NSAccessibilityPostNotificationWithUserInfo,
    };
    let Some(view) = crate::system::ns_view(window) else {
        return;
    };
    // SAFETY: main thread; the view is the window's content view.
    unsafe {
        let value = NSString::from_str(text).into_super().into_super();
        let info = objc2_foundation::NSDictionary::from_slices(
            &[NSAccessibilityAnnouncementKey],
            &[&*value],
        );
        NSAccessibilityPostNotificationWithUserInfo(
            &*view,
            NSAccessibilityAnnouncementRequestedNotification,
            Some(&info),
        );
    }
}
