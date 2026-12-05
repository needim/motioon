//! The macOS menu bar (Human Interface Guidelines: every command is in a menu, with the
//! standard App / File / Edit / View / Window menus and their usual shortcuts), made from the
//! command table (`commands.rs`), and the app-level handlers.
//!
//! Menu items show the action's key binding as their key equivalent. Commands whose shortcut has
//! no ⌘ are in the menu through a twin without a binding (`commands::FromMenu`).

use gpui::{App, Menu, MenuItem, SystemMenuType};

use crate::commands::{self, MenuName};

/// App-level handlers (no window needed).
pub fn register(cx: &mut App) {
    crate::shutdown::install(cx);
    commands::register(cx);
}

/// Back to the start screen: the workspaces and their projects. The start window of this
/// process when it is open (what it is making goes on there), else a new one.
pub fn workspaces(cx: &mut App) {
    match crate::home::start_window(cx) {
        Some(w) => {
            let _ = w.update(cx, |_, window, _| crate::windows::activate(window));
        }
        None => crate::open_home(cx, None),
    }
}

/// The standard About panel (name, version and icon from the bundle).
pub fn about_panel(_: &mut App) {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    // SAFETY: main thread (menu action); NSApplication class method and a nil sender.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, orderFrontStandardAboutPanel: std::ptr::null_mut::<AnyObject>()];
    }
}

/// The menu bar: each menu's commands in the table's order, a separator between sections,
/// and the system's Services menu after About.
pub fn menus() -> Vec<Menu> {
    let rows = commands::in_menus();
    MenuName::ALL
        .into_iter()
        .map(|menu| {
            let mut items = Vec::new();
            let mut section = None;
            for (_, s, c) in rows.iter().filter(|(m, _, _)| *m == menu) {
                if section.is_some_and(|before| before != *s) {
                    items.push(MenuItem::separator());
                    if menu == MenuName::App && section == Some(0) {
                        items.push(MenuItem::os_submenu("Services", SystemMenuType::Services));
                        items.push(MenuItem::separator());
                    }
                }
                section = Some(*s);
                items.push(MenuItem::Action {
                    name: c.spec.title.into(),
                    action: c.menu_action(),
                    os_action: c.spec.os_action,
                    checked: false,
                    disabled: false,
                });
            }
            Menu {
                name: menu.title().into(),
                disabled: false,
                items,
            }
        })
        .collect()
}
