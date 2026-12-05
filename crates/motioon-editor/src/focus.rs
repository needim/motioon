//! Keyboard focus, the same in every window. Tab and ⇧Tab are gpui-kit's: its `Root` moves the
//! focus through the window's tab stops and, while the focus is inside a focus trap, among the
//! trap's stops only, round at its ends, so the keys never wander to the page behind a menu or
//! a modal. A menu or a modal is made a trap with [`MenuTrap::menu_trap`] on its container:
//! every tab stop drawn inside it belongs to it, with nothing listed by hand.
//!
//! The kit's trap holds the keys once the focus is inside it. The editor's menus open with the
//! focus left where it was, where the keys still reach the window (⌘Z, the shortcuts), so the
//! window's root view gives the focus to an open menu when Tab or an arrow is pressed beside it
//! ([`into_menu`]): the one piece the kit lacks, a trap that is open without the focus. When the
//! focus is in something that is no longer drawn (the menu closed under a chosen row), it goes
//! back to the root view ([`return_when_lost`]), as a page takes the focus back on the web.
//!
//! A row of a menu is made a stop with [`FocusItem::focus_item`], as on the web: Tab, ⇧Tab
//! and the arrow keys go from row to row inside the menu, and Enter or Space chooses the
//! focused one (GPUI clicks a focused element on those keys), without the window's own
//! shortcuts for them (the next layer, play) running too.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, Context, Element, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement,
    KeyBinding, MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled,
    Subscription, WeakFocusHandle, Window, actions,
};
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::input::{IndentInline, InputState, OutdentInline, TextareaState};

actions!(focus, [FocusNext, FocusPrev]);

/// The keys of a focused menu row: the arrows step like Tab (which the kit's root takes).
pub fn key_bindings() -> Vec<KeyBinding> {
    let row = Some("FocusItem");
    vec![
        KeyBinding::new("down", FocusNext, row),
        KeyBinding::new("up", FocusPrev, row),
    ]
}

/// The names gpui-kit's root gives its Tab and ⇧Tab actions. Their types are private to
/// gpui-base, so a step that is not a Tab key (an arrow on a menu row, Tab in a text area)
/// builds them by name; a test checks the names still build.
const ROOT_TAB: &str = "root::Tab";
const ROOT_TAB_PREV: &str = "root::TabPrev";

thread_local! {
    /// The containers of the menus and modals drawn so far, in the order they were last drawn.
    /// Which of them are open is read from the window's last frame (see [`open_menu`]).
    static MENUS: RefCell<Vec<WeakFocusHandle>> = const { RefCell::new(Vec::new()) };
}

fn remember(container: &FocusHandle) {
    MENUS.with(|menus| {
        let mut menus = menus.borrow_mut();
        menus.retain(|m| m.upgrade().is_some_and(|m| m != *container));
        menus.push(container.downgrade());
    });
}

fn menus() -> Vec<FocusHandle> {
    MENUS.with(|menus| menus.borrow().iter().filter_map(|m| m.upgrade()).collect())
}

/// Makes an element the container of a trap (gpui-kit's): Tab stays among the tab stops inside
/// it while it is drawn and holds the focus. `container` is kept by the view, so it is the same
/// from one frame to the next. A press on its background does not take the focus (as on the
/// web): when the menu closes, the focus is still where the keys reach the window.
pub trait MenuTrap:
    InteractiveElement + ParentElement + Styled + Element + Sized + 'static
{
    fn menu_trap<I: Into<ElementId>>(
        self,
        id: I,
        container: &FocusHandle,
    ) -> impl IntoElement + StatefulInteractiveElement + ParentElement + Styled + use<Self, I> {
        remember(container);
        self.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .focus_trap(id, container)
    }
}

impl<E: InteractiveElement + ParentElement + Styled + Element + 'static> MenuTrap for E {}

/// The menu or modal drawn in the window's last frame under `root` (the window's view), the
/// last drawn if several are.
fn open_menu(root: &FocusHandle, window: &Window) -> Option<FocusHandle> {
    menus()
        .into_iter()
        .rev()
        .find(|m| m != root && root.contains(m, window))
}

fn in_menu(window: &Window, cx: &App) -> bool {
    menus().iter().any(|m| m.contains_focused(window, cx))
}

/// Tab, ⇧Tab (`back`) or an arrow pressed in the window's root view (`root`) while a menu or a
/// modal is open: the focus goes on to its next (or previous) stop, from outside it into it.
/// False, and nothing done, when none is open.
pub fn into_menu(root: &FocusHandle, back: bool, window: &mut Window, cx: &mut App) -> bool {
    if !in_menu(window, cx) {
        let Some(menu) = open_menu(root, window) else {
            return false;
        };
        window.focus(&menu, cx);
    }
    step(back, window, cx);
    true
}

/// Moves the focus one stop on (back, with `back`) as Tab does, through gpui-kit's root: inside
/// the trap that holds the focus, round at its ends.
pub fn step(back: bool, window: &mut Window, cx: &mut App) {
    let Some(focused) = window.focused(cx) else {
        return;
    };
    match cx.build_action(if back { ROOT_TAB_PREV } else { ROOT_TAB }, None) {
        Ok(tab) => focused.dispatch_action(tab.as_ref(), window, cx),
        Err(_) if back => window.focus_prev(cx),
        Err(_) => window.focus_next(cx),
    }
    select_kit_field(window, cx);
}

/// Gives the focus back to `root` (the window's view) when what had it is no longer drawn: the
/// keys reach the window again (⌘Z, the shortcuts) instead of a row that is gone.
pub fn return_when_lost<V: 'static>(
    root: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Subscription {
    let root = root.clone();
    cx.on_focus_lost(window, move |_, window, cx| window.focus(&root, cx))
}

/// The focus handles of a view's menu rows, by the row's id: the same handle every frame, so a
/// focused row stays focused while the menu is drawn again.
#[derive(Clone, Default)]
pub struct FocusMap(Rc<RefCell<std::collections::HashMap<SharedString, FocusHandle>>>);

impl FocusMap {
    pub fn get(&self, key: impl Into<SharedString>, cx: &mut App) -> FocusHandle {
        self.0
            .borrow_mut()
            .entry(key.into())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// A gpui-kit button made a row of a menu (see [`FocusItem`]): the button keeps the map's
    /// handle, so it stays focused while the menu is drawn again, and the arrows step on from
    /// it. The kit button draws its own focus ring and keeps a press from taking the focus.
    pub fn button(
        &self,
        button: gpui_kit::component::button::Button,
        key: impl Into<SharedString>,
        cx: &mut App,
    ) -> gpui_kit::component::button::Button {
        button
            .track_focus(&self.get(key, cx))
            .key_context("FocusItem")
            .on_action(|_: &FocusNext, window, cx| step(false, window, cx))
            .on_action(|_: &FocusPrev, window, cx| step(true, window, cx))
    }

    /// The handle of a menu's container (a trap): not a stop itself.
    pub fn container(&self, key: impl Into<SharedString>, cx: &mut App) -> FocusHandle {
        let key: SharedString = format!("{}#container", key.into()).into();
        self.0
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }
}

/// Makes an element a row of a menu that the keys reach (see the module).
pub trait FocusItem: InteractiveElement + Styled + Sized {
    fn focus_item(self, map: &FocusMap, key: impl Into<SharedString>, cx: &mut App) -> Self {
        let handle = map.get(key, cx);
        self.track_focus(&handle)
            // Only the keys give a row the focus, as on the web: clicked, the menu closes and
            // the focus stays where it was (with the window, where ⌘Z and the rest still go).
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .key_context("FocusItem")
            .on_action(|_: &FocusNext, window, cx| step(false, window, cx))
            .on_action(|_: &FocusPrev, window, cx| step(true, window, cx))
            .focus(|s| s.bg(crate::theme::hover()))
    }
}

impl<E: InteractiveElement + Styled> FocusItem for E {}

thread_local! {
    /// gpui-kit's fields that select their text when Tab brings the focus to them: with the
    /// handle that tells which one has it.
    static KIT_FIELDS: RefCell<Vec<(WeakFocusHandle, Selector)>> = const { RefCell::new(Vec::new()) };
    /// What had the focus as the Tab key being handled came in.
    static BEFORE_TAB: RefCell<Option<FocusHandle>> = const { RefCell::new(None) };
}

type Selector = Rc<dyn Fn(&mut Window, &mut App)>;

/// Watches the Tab key in every window: a gpui-kit field it brings the focus to has its text
/// selected (see [`select_when_tabbed`]). Called once, as the app starts.
pub fn init(cx: &mut App) {
    let is_tab = |event: &gpui::KeystrokeEvent| {
        let m = event.keystroke.modifiers;
        event.keystroke.key == "tab" && !m.platform && !m.control && !m.alt
    };
    cx.intercept_keystrokes(move |event, window, cx| {
        if is_tab(event) {
            BEFORE_TAB.with(|b| *b.borrow_mut() = window.focused(cx));
        }
    })
    .detach();
    cx.observe_keystrokes(move |event, window, cx| {
        if is_tab(event) {
            let before = BEFORE_TAB.with(|b| b.borrow_mut().take());
            if window.focused(cx) != before {
                select_kit_field(window, cx);
            }
        }
    })
    .detach();
}

/// A gpui-kit field reached with Tab has its text selected, so typing replaces it (as in a
/// form), while a click keeps the caret where it lands. Done after the key and not on the kit's
/// focus event, which a window that is not the key window (as in the tests) does not send.
pub fn select_when_tabbed(input: &Entity<InputState>, cx: &App) {
    let weak = input.downgrade();
    register(
        &gpui::Focusable::focus_handle(input.read(cx), cx),
        move |window, cx| {
            let _ = weak.update(cx, |input, cx| input.select_all(window, cx));
        },
    );
}

/// [`select_when_tabbed`] for a text area.
pub fn select_area_when_tabbed(input: &Entity<TextareaState>, cx: &App) {
    let weak = input.downgrade();
    register(
        &gpui::Focusable::focus_handle(input.read(cx), cx),
        move |window, cx| {
            let _ = weak.update(cx, |input, cx| input.select_all(window, cx));
        },
    );
}

fn register(handle: &FocusHandle, select: impl Fn(&mut Window, &mut App) + 'static) {
    KIT_FIELDS.with(|fields| {
        let mut fields = fields.borrow_mut();
        // Fields that are gone (a menu's, made again each time it opens) are forgotten.
        fields.retain(|(h, _)| h.upgrade().is_some());
        fields.push((handle.downgrade(), Rc::new(select)));
    });
}

/// Selects the text of the gpui-kit field that has the focus, if it is one.
fn select_kit_field(window: &mut Window, cx: &mut App) {
    let Some(focused) = window.focused(cx) else {
        return;
    };
    let select = KIT_FIELDS.with(|f| {
        f.borrow()
            .iter()
            .find(|(h, _)| *h == focused)
            .map(|(_, s)| s.clone())
    });
    if let Some(select) = select {
        select(window, cx);
    }
}

/// Tab and ⇧Tab in a gpui-kit text area inside the element go to the window's next and previous
/// stop, as in a single-line field, instead of indenting its line.
pub trait KitField: InteractiveElement + Sized {
    fn kit_tabs(self) -> Self {
        self.capture_action(|_: &IndentInline, window, cx| {
            cx.stop_propagation();
            step(false, window, cx);
        })
        .capture_action(|_: &OutdentInline, window, cx| {
            cx.stop_propagation();
            step(true, window, cx);
        })
    }
}

impl<E: InteractiveElement> KitField for E {}

/// Tab and ⇧Tab do nothing in a gpui-kit field inside the element, as in the editor's own
/// fields that are not tab stops (a search in a side panel, a note): the kit would otherwise
/// indent a text area or move the focus out of where the person types.
pub trait KitNoTabs: InteractiveElement + Sized {
    fn kit_no_tabs(self) -> Self {
        self.capture_action(|_: &IndentInline, _, cx| cx.stop_propagation())
            .capture_action(|_: &OutdentInline, _, cx| cx.stop_propagation())
    }
}

impl<E: InteractiveElement> KitNoTabs for E {}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn gpui_kits_root_tab_actions_build_by_name(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            assert!(cx.build_action(ROOT_TAB, None).is_ok());
            assert!(cx.build_action(ROOT_TAB_PREV, None).is_ok());
        });
    }
}
