//! Undo history: a popover from the history button next to undo / redo in the canvas footer
//! (also View ▸ Undo History). It lists the session's steps, newest on top; clicking a step
//! undoes or redoes to just after it, clicking "Opened" undoes everything.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};

use crate::editor::Editor;
use crate::focus::FocusItem as _;
use crate::theme;
use motioon_model::LockExt;

impl Editor {
    /// The history button and, when open, its popover.
    pub(crate) fn undo_history_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.overlays.history_open;
        let trigger = theme::icon_button("undo-history", "history", "Undo history", true)
            .relative()
            .when(open, |d| d.bg(theme::hover()));
        let set_open = |this: &mut Editor, open: bool, _: &mut Context<Editor>| {
            this.overlays.history_open = open
        };
        if !open {
            return self
                .upward_menu("history-menu", trigger, None, 260., set_open, cx)
                .into_any_element();
        }
        let (undo, redo) = self.session.locked().history_labels();
        let current = undo.len();
        // Steps in order: position k (1-based) is the state after step k; 0 is the opened file.
        let steps: Vec<String> = undo.into_iter().chain(redo).collect();
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            div()
                .px(px(8.))
                .pt(px(4.))
                .pb(px(6.))
                .text_size(px(11.))
                .text_color(theme::muted())
                .child(if steps.is_empty() {
                    "No changes yet"
                } else {
                    "Click a step to go back to it"
                })
                .into_any_element(),
        );
        for k in (0..=steps.len()).rev() {
            let label = if k == 0 {
                "Opened".to_string()
            } else {
                steps[k - 1].clone()
            };
            let undone = k > current;
            let row = Editor::menu_row(
                SharedString::from(format!("history-{k}")),
                theme::icon(if k == 0 { "folder-open" } else { "history" }, 13.)
                    .text_color(if undone {
                        theme::faint()
                    } else {
                        theme::muted()
                    })
                    .into_any_element(),
                label,
                if undone { "Undone" } else { "" },
                k == current,
            )
            .relative()
            .child(crate::debug_control::target(format!("history-step:{k}")))
            .when(undone, |d| d.text_color(theme::muted()))
            .focus_item(&self.focus_items, format!("history-{k}"), cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.go_to_history(k);
                this.overlays.history_open = false;
                cx.notify();
            }));
            rows.push(row.into_any_element());
        }
        self.upward_menu("history-menu", trigger, Some(rows), 260., set_open, cx)
            .into_any_element()
    }

    /// Undoes or redoes until `position` steps are applied.
    pub fn go_to_history(&mut self, position: usize) {
        let current = self.session.locked().history_labels().0.len();
        if position < current {
            for _ in position..current {
                self.undo();
            }
        } else {
            for _ in current..position {
                self.redo();
            }
        }
    }
}
