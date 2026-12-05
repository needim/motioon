//! "Off brand" in the Project panel: what `check_brand` finds in the open composition, in the
//! agent's words, and one button that binds what is the brand's (one undo step). A row
//! selects its layer.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use motioon_mcp::brand_check::{self, Rules};
use motioon_model::LockExt as _;

use crate::editor::Editor;
use crate::theme;

impl Editor {
    /// The open composition against the brand; empty when it is on brand or there is no brand.
    fn off_brand(&self) -> Vec<brand_check::Finding> {
        let brand = self.base.effective_brand(&self.inherited);
        let (transition, banned, captions) = {
            let s = self.session.locked();
            let ws = s.workspace().map(|w| w.workspace());
            (
                ws.map(|w| w.motion.transition.clone()).unwrap_or_default(),
                ws.map(|w| w.motion.banned.clone()).unwrap_or_default(),
                ws.map(|w| w.captions.clone()).filter(|c| !c.is_empty()),
            )
        };
        let rules = Rules {
            transition: &transition,
            banned: &banned,
            captions: captions.as_ref(),
        };
        brand_check::check(&self.base, &brand, &rules, Some(&self.comp_id())).findings
    }

    /// The section's rows: its header with "Bind", then a row per finding.
    pub(crate) fn off_brand_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let found = self.off_brand();
        if found.is_empty() {
            return Vec::new();
        }
        let fixes: Vec<serde_json::Value> = found.iter().filter_map(|f| f.fix.clone()).collect();
        let bind = theme::labelled_button("brand-bind", "link-2", "Bind", !fixes.is_empty())
            .on_click(cx.listener(move |this, _, _, cx| {
                let commands: Vec<motioon_model::Command> = fixes
                    .iter()
                    .filter_map(|f| brand_check::fix_commands(&this.base, f))
                    .flatten()
                    .collect();
                if let Err(e) = this.try_run("Bind to the brand", commands) {
                    this.notify_error(format!("Could not bind to the brand: {e}"));
                }
                cx.notify();
            }));
        // A closed list under a header that says how many and binds them all; a row is a
        // finding in the agent's words, opened only when looked into.
        let open = self.off_brand_open;
        let count = found.len();
        let header = div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .child(div().h(px(1.)).mx(px(-12.)).bg(theme::border()))
            .child(
                div()
                    .h(px(crate::project_ui::COMPACT_ROW_H))
                    .pt(px(crate::project_ui::ROW_GAP))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .id("off-brand-toggle")
                            .relative()
                            .child(crate::debug_control::target("off-brand"))
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(13.))
                            .text_color(theme::fg())
                            // The title first, lined up with the other sections' titles;
                            // the chevron after it says the list opens.
                            .child(format!("Off brand · {count}"))
                            .child(
                                theme::icon(if open { "chevron-down" } else { "chevron-right" }, 13.)
                                    .text_color(theme::muted()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.off_brand_open = !this.off_brand_open;
                                cx.notify();
                            })),
                    )
                    .child(bind.tooltip(
                        "Bind the colors, fonts, transitions and captions that are the brand's (one undo step)",
                    )),
            )
            .into_any_element();
        let mut rows = vec![header];
        if !open {
            return rows;
        }
        for (i, f) in found.into_iter().enumerate() {
            let layer = motioon_model::LayerId::from(f.layer.as_str());
            rows.push(
                div()
                    .id(SharedString::from(format!("off-brand-{i}")))
                    .w_full()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(theme::RADIUS))
                    .hover(|s| s.bg(theme::hover()))
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(theme::fg())
                                    .child(f.layer.clone()),
                            )
                            .child(div().min_w_0().child(f.what.clone())),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_layers(vec![layer.clone()], false);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        rows
    }
}
