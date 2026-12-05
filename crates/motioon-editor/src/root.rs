//! The windows' root: gpui-kit's `Root` holds each window's view and draws what floats
//! over it (popovers, dialogs, notifications, tooltips). A window is found by its view
//! through it.

use gpui::{AnyView, AnyWindowHandle, App, AppContext, Context, Entity, Window, WindowHandle};
pub use gpui_kit::base::Root;

/// A window and the view its `Root` holds.
pub struct Win<V> {
    pub handle: WindowHandle<Root>,
    pub view: Entity<V>,
}

impl<V> Clone for Win<V> {
    fn clone(&self) -> Self {
        Self {
            handle: self.handle,
            view: self.view.clone(),
        }
    }
}

thread_local! {
    /// Each window's view, by window. Read without the window: a window being updated (one
    /// opening another) cannot be read, and its `Root` with it.
    static VIEWS: std::cell::RefCell<std::collections::HashMap<gpui::WindowId, AnyView>> =
        Default::default();
}

/// Lets go of a closed window's view.
pub fn forget(window: gpui::WindowId) {
    VIEWS.with(|views| views.borrow_mut().remove(&window));
}

/// The window's view when it is a `V`.
pub fn find<V: 'static>(window: AnyWindowHandle, _cx: &App) -> Option<Win<V>> {
    let handle = window.downcast::<Root>()?;
    let view = VIEWS.with(|views| views.borrow().get(&window.window_id()).cloned())?;
    Some(Win {
        handle,
        view: view.downcast::<V>().ok()?,
    })
}

/// Every open window whose view is a `V`.
pub fn all<V: 'static>(cx: &App) -> Vec<Win<V>> {
    cx.windows()
        .into_iter()
        .filter_map(|w| find(w, cx))
        .collect()
}

/// The root of a window being built around its view.
pub fn wrap<V: 'static>(view: Entity<V>, window: &mut Window, cx: &mut App) -> Entity<Root>
where
    Entity<V>: Into<gpui::AnyView>,
{
    let id = window.window_handle().window_id();
    VIEWS.with(|views| views.borrow_mut().insert(id, view.clone().into()));
    cx.new(|cx| Root::new(view, window, cx))
}

impl<V: 'static> Win<V> {
    /// Updates the view with its window, as `WindowHandle::update` does.
    pub fn update<R>(
        &self,
        cx: &mut App,
        f: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> R,
    ) -> anyhow::Result<R> {
        let view = self.view.clone();
        self.handle.update(cx, |_, window, cx| {
            view.update(cx, |v, cx| f(v, window, cx))
        })
    }

    pub fn read<'a>(&self, cx: &'a App) -> anyhow::Result<&'a V> {
        Ok(self.view.read(cx))
    }
}
