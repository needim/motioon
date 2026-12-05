//! Rows of the right-click menus (a layer's, the canvas's pick list), which are gpui-kit's
//! context menu: the kit opens it at the press, moves through it with the arrows, runs a row
//! on Enter or a click, closes it on Escape or a press outside and gives the focus back to the
//! editor. A row's content is the editor's own (a kit item shows only shortcuts bound to
//! actions, and the editor's are written out): icon, name, shortcut, and a control-file target.

use gpui::{
    Context, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, WeakEntity,
    Window, div, prelude::*, px,
};
use gpui_kit::component::menu::PopupMenuItem;

use crate::editor::Editor;
use crate::theme;

/// What a row shows. `key` names its control-file target.
#[derive(Clone)]
pub struct Row {
    pub key: SharedString,
    pub icon: SharedString,
    pub label: SharedString,
    pub note: SharedString,
    pub enabled: bool,
    pub danger: bool,
}

impl Row {
    pub fn new(
        key: impl Into<SharedString>,
        icon: impl Into<SharedString>,
        label: impl Into<SharedString>,
    ) -> Self {
        Row {
            key: key.into(),
            icon: icon.into(),
            label: label.into(),
            note: SharedString::default(),
            enabled: true,
            danger: false,
        }
    }

    /// The row of a command of the table (`commands::COMMANDS`): its title, its icon and its
    /// keys, so a change to the command reaches the menu.
    pub fn command(
        key: impl Into<SharedString>,
        command: &'static crate::commands::Command,
        cx: &gpui::App,
    ) -> Self {
        Row::new(
            key,
            command.spec.icon.unwrap_or_default(),
            command.spec.title,
        )
        .note(crate::commands::key_text(&*command.action(), cx))
    }

    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = note.into();
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// The row's content, in pixels (gpui-kit's Root sets rem to 12 px).
    pub(crate) fn content(&self) -> gpui::Div {
        let color = if self.danger {
            theme::danger()
        } else {
            theme::fg2()
        };
        div()
            .relative()
            .flex_1()
            // The kit puts 1.5 px between items: rows as far apart as the editor's 28 px ones.
            .h(px(26.5))
            .px(px(2.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.5))
            .text_color(color)
            .when(!self.enabled, |d| d.opacity(0.4))
            .child(crate::debug_control::target(self.key.to_string()))
            .child(theme::icon(&self.icon, 13.).text_color(if self.danger {
                theme::danger()
            } else {
                theme::muted()
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.label.clone()),
            )
            .when(!self.note.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(self.note.clone()),
                )
            })
    }

    /// A kit menu item that runs `run` on the editor when chosen.
    pub fn item(
        self,
        editor: &WeakEntity<Editor>,
        run: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
    ) -> PopupMenuItem {
        self.item_with(editor, |d| d, run)
    }

    /// As [`Row::item`], with more on the row's content (a hover handler).
    pub fn item_with(
        self,
        editor: &WeakEntity<Editor>,
        extra: impl Fn(gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> + 'static,
        run: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
    ) -> PopupMenuItem {
        let enabled = self.enabled;
        let editor = editor.clone();
        let row = self.clone();
        PopupMenuItem::element(move |_, _| extra(row.content().id(row.key.clone())))
            .disabled(!enabled)
            .on_click(move |_, window, cx| {
                let _ = editor.update(cx, |editor, cx| {
                    run(editor, window, cx);
                    cx.notify();
                });
            })
    }
}

/// A line of small text at the top of a menu ("3 layers selected"), not a choice.
pub fn heading(text: impl Into<SharedString>) -> PopupMenuItem {
    let text = text.into();
    PopupMenuItem::element(move |_, _| {
        div()
            .px(px(2.))
            .pt(px(2.))
            .text_size(px(11.))
            .text_color(theme::faint())
            .child(text.clone())
    })
    .disabled(true)
}
