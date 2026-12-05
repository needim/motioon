//! The Keyboard Shortcuts sheet (Help ▸ Keyboard Shortcuts, ⌘/) and the short list in the
//! empty inspector, both drawn from `commands::SHEET` with the keys of the keymap.

use gpui::{AnyElement, App, Context, FontWeight, Window, div, prelude::*, px};

use crate::command_palette::score;
use crate::commands::{SHEET, SheetRow};
use crate::editor::Editor;
use crate::theme;

/// One shortcut row: label on the left, keycaps on the right.
pub fn row(sc: &SheetRow, cx: &App) -> gpui::Div {
    div()
        .h(px(28.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(
            div()
                .min_w_0()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::muted())
                .child(sc.label),
        )
        .child(theme::kbd_group(&sc.caps(cx)))
}

impl Editor {
    /// The Keyboard Shortcuts sheet: a searchable list grouped by area.
    pub(crate) fn shortcuts_sheet(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self.overlays.sheet_input.read(cx).value().to_string();
        let query = query.trim();
        let mut groups: Vec<(&'static str, Vec<AnyElement>)> = Vec::new();
        for sc in SHEET {
            if !query.is_empty() {
                let text = format!("{} {} {}", sc.label, sc.area, sc.caps(cx).join(" "));
                if score(query, &text).is_none() {
                    continue;
                }
            }
            let el = row(sc, cx).px(px(4.)).into_any_element();
            match groups.iter_mut().find(|(a, _)| *a == sc.area) {
                Some((_, rows)) => rows.push(el),
                None => groups.push((sc.area, vec![el])),
            }
        }
        let empty = groups.is_empty();
        let max_h = (f32::from(window.viewport_size().height) - 180.).clamp(240., 620.);
        let body = div()
            .id("shortcuts-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.overlays.sheet_scroll)
            .px(px(16.))
            .pb(px(12.))
            .flex()
            .flex_col()
            .children(groups.into_iter().map(|(area, rows)| {
                div()
                    .flex()
                    .flex_col()
                    .pt(px(10.))
                    .child(crate::command_palette::section_header(area))
                    .children(rows)
            }))
            .when(empty, |d| {
                d.child(
                    div()
                        .py(px(24.))
                        .text_center()
                        .text_size(px(theme::TEXT_SM))
                        .text_color(theme::muted())
                        .child("No matching shortcuts"),
                )
            })
            .child(crate::smooth_scroll::scrollbar(
                "shortcuts-scrollbar",
                &self.overlays.sheet_scroll,
            ));
        let card = div()
            .w(px(520.))
            .max_h(px(max_h))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(16.))
                    .pt(px(14.))
                    .pb(px(10.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::fg())
                            .child("Keyboard Shortcuts"),
                    )
                    .child(
                        theme::quiet_icon_button("shortcuts-close", "x", "Close  Esc").on_click(
                            cx.listener(|this, _, window, cx| {
                                this.close_overlay(window, cx);
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(16.))
                    .pb(px(6.))
                    // Esc in the search closes the sheet (gpui-kit's field passes it on).
                    .on_action(cx.listener(
                        |this, _: &gpui_kit::component::input::Escape, window, cx| {
                            this.close_overlay(window, cx);
                        },
                    ))
                    .child(crate::command_palette::search_field(
                        &self.overlays.sheet_input,
                        13.,
                    )),
            )
            .child(div().flex_none().h(px(1.)).bg(theme::divider()))
            .child(body);
        self.overlay_frame(card, cx)
    }
}
