//! First-run tips: a small coach card that walks through the main areas once (left rail,
//! inspector, Assistant, command palette). Closing it or pressing Done stores `tips_done` in the
//! global preferences (`prefs::TIPS_DONE`) so it never shows again; Help ▸ Show Tips opens it any time.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::editor::Editor;
use crate::theme;

struct Tip {
    icon: &'static str,
    /// The title and the body: each `{}` is the keys of the next of `keys`, read from the
    /// keymap as every caption is (`commands::key_text`).
    title: &'static str,
    body: &'static str,
    keys: &'static [&'static dyn gpui::Action],
}

impl Tip {
    /// The title and the body with their keys.
    fn texts(&self, cx: &gpui::App) -> (String, String) {
        let mut keys = self.keys.iter();
        let mut keyed = |text: &str| {
            let mut parts = text.split("{}");
            let mut out = parts.next().unwrap_or_default().to_string();
            for part in parts {
                if let Some(action) = keys.next() {
                    out.push_str(&crate::commands::key_text(*action, cx));
                }
                out.push_str(part);
            }
            out
        };
        let title = keyed(self.title);
        (title, keyed(self.body))
    }
}

const TIPS: [Tip; 4] = [
    Tip {
        icon: "shapes",
        title: "Add media and elements",
        body: "Use the rail on the left to add text, shapes, images, video, backgrounds and sound effects. You can also drop files onto the window.",
        keys: &[],
    },
    Tip {
        icon: "sliders",
        title: "Edit in the inspector",
        body: "Select a layer to edit its properties on the right. Drag a value to change it, or click the diamond to animate it.",
        keys: &[],
    },
    Tip {
        icon: "sparkles",
        title: "Ask the Assistant",
        body: "Open the Assistant tab at the top of the right panel and describe what you want; it edits the same project and every change can be undone.",
        keys: &[],
    },
    Tip {
        icon: "search",
        title: "{} for everything",
        body: "The command palette finds any command, layer, effect or format. Press {} to see all keyboard shortcuts.",
        keys: &[
            &crate::commands::CommandPalette,
            &crate::commands::KeyboardShortcuts,
        ],
    },
];

/// Whether the tips haven't been finished yet (first launch). Automated background runs
/// (`MOTIOON_DEBUG_BACKGROUND`) skip them unless `MOTIOON_DEBUG_TIPS` is set.
pub fn first_run() -> bool {
    if crate::windows::background() && !crate::debug_control::launch().tips {
        return false;
    }
    !crate::prefs::get(crate::prefs::TIPS_DONE)
}

impl Editor {
    /// Hides the tips for good.
    fn finish_tips(&mut self) {
        self.overlays.tip = None;
        crate::prefs::set(crate::prefs::TIPS_DONE, &true);
    }

    /// The tip card, placed next to the area it describes (`None` when hidden).
    pub(crate) fn tips_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let step = self.overlays.tip?.min(TIPS.len() - 1);
        let tip = &TIPS[step];
        let (title, body) = tip.texts(cx);
        let last = step + 1 == TIPS.len();
        let left_edge = 48. + if self.left_open { self.panes.left } else { 0. } + 12.;
        let card = div()
            .id("tips")
            .absolute()
            .w(px(300.))
            .occlude()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(theme::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .map(|d| match step {
                0 => d.top(px(60.)).left(px(left_edge)),
                1 | 2 => d.top(px(60.)).right(px(self.panes.right + 12.)),
                // Centered under the toolbar.
                _ => d.top(px(60.)).left(gpui::relative(0.5)).ml(px(-150.)),
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(theme::icon(tip.icon, 15.).text_color(theme::accent_text()))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::fg())
                            .child(title),
                    )
                    .child(
                        theme::quiet_icon_button("tips-close", "x", "Close tips").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.finish_tips();
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .text_size(px(theme::TEXT_SM))
                    .line_height(px(18.))
                    .text_color(theme::fg2())
                    .child(body),
            )
            .child(
                div()
                    .pt(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.))
                            .text_color(theme::muted())
                            .child(format!("{} of {}", step + 1, TIPS.len())),
                    )
                    .when(step > 0, |d| {
                        d.child(tip_button("tips-back", "Back", false).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.overlays.tip = Some(step - 1);
                                cx.notify();
                            },
                        )))
                    })
                    .child(
                        tip_button("tips-next", if last { "Done" } else { "Next" }, true).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if last {
                                    this.finish_tips();
                                } else {
                                    this.overlays.tip = Some(step + 1);
                                }
                                cx.notify();
                            }),
                        ),
                    ),
            );
        Some(card.into_any_element())
    }
}

fn tip_button(id: &'static str, label: &'static str, primary: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(26.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(theme::RADIUS))
        .text_size(px(theme::TEXT_SM))
        .font_weight(FontWeight::MEDIUM)
        .map(|d| {
            if primary {
                d.bg(theme::accent())
                    .text_color(theme::on_accent())
                    .hover(|s| s.bg(theme::accent_hover()))
            } else {
                d.bg(theme::card())
                    .border_1()
                    .border_color(theme::border())
                    .text_color(theme::fg2())
                    .hover(|s| s.bg(theme::hover()).text_color(theme::fg()))
            }
        })
        .child(label)
}
