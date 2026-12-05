//! The layout check in the editor: the same check an agent runs (`check_layout`, through
//! `motioon_mcp::layout`), on the document as it is after each change and on the composition
//! open on the canvas, shown as a badge by the format picker. Its list says what the agent reads, in the same words; a row takes the
//! person to the format, the layer and the moment it was first seen at.

use gpui::{AnyElement, Context, FontWeight, SharedString, Task, div, prelude::*, px};
use motioon_mcp::layout::{self, IssueKind, LayoutIssue, OnShape};
use motioon_model::LayerId;

use crate::editor::Editor;
use crate::focus::{FocusItem as _, MenuTrap as _};
use crate::theme;
use crate::theme::Appear as _;
use crate::theme::GroupTooltip as _;

/// What the editor knows of the layout check.
#[derive(Default)]
pub struct LayoutState {
    /// The document revision and the composition the issues are for.
    checked: Option<(u64, motioon_model::CompId)>,
    /// A check under way, for the revision it was started at.
    running: Option<(u64, Task<()>)>,
    pub issues: Vec<LayoutIssue>,
    /// Texts a thin shape crosses: told to the agent as fine if meant, so listed quietly and
    /// not counted.
    pub on_shapes: Vec<OnShape>,
    pub open: bool,
    /// The layer of the issue under the pointer in the list, outlined on the canvas.
    pub hover: Option<LayerId>,
}

impl Editor {
    /// Starts a check when the document changed since the last one, unless one is still running:
    /// then the newest revision is checked when it ends, so a quick run of edits costs a check
    /// or two rather than one each.
    pub(crate) fn track_layout(&mut self, cx: &mut Context<Self>) {
        let Ok(revision) = self.session.try_lock().map(|s| s.revision()) else {
            return;
        };
        // The composition open on the canvas: inside a precomp, its own layers, as
        // check_layout with `comp` does.
        let comp = self.comp_id();
        let wanted = (revision, comp.clone());
        if self.layout.checked.as_ref() == Some(&wanted) || self.layout.running.is_some() {
            return;
        }
        let mut project = self.base.clone();
        project.main = comp;
        let inherited = self.inherited.clone();
        let bundle = motioon_model::bundle_dir(&self.project_path);
        let task = cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let formats = layout::enabled_formats(&project);
                    layout::check_bundle(&project, &inherited, &bundle, &formats)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.layout.running = None;
                this.layout.checked = Some(wanted);
                // A document the check cannot read (no main composition) has nothing to show.
                let (issues, on_shapes) = found
                    .map(|r| (r.check.issues, r.check.on_shapes))
                    .unwrap_or_default();
                this.layout.issues = issues;
                this.layout.on_shapes = on_shapes;
                if this.layout.issues.is_empty() && this.layout.on_shapes.is_empty() {
                    this.layout.open = false;
                }
                cx.notify();
            });
        });
        self.layout.running = Some((revision, task));
    }

    /// The badge by the format picker: how many issues the check found, opening their list.
    /// With no issues but texts on thin shapes, a quiet badge for those notes. Nothing when
    /// there is neither.
    /// `compact`: the window is narrow, so the badge is the warning and the count alone (the
    /// words in its tooltip), leaving the format tabs room.
    pub(crate) fn layout_badge(
        &mut self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let count = self.layout.issues.len();
        let notes = self.layout.on_shapes.len();
        if count == 0 && notes == 0 {
            return None;
        }
        let quiet = count == 0;
        let words = match (count, notes) {
            (0, 1) => "1 text on a shape".to_string(),
            (0, n) => format!("{n} texts on shapes"),
            (1, _) => "1 layout issue".to_string(),
            (n, _) => format!("{n} layout issues"),
        };
        let tip = if compact {
            format!("{words}: what an agent's layout check finds")
        } else {
            "What an agent's layout check finds".to_string()
        };
        let open = self.layout.open;
        let editor = cx.entity().downgrade();
        let button = div()
            .id("layout-issues")
            .group_tooltip("toolbar", tip)
            .flex_none()
            .relative()
            .child(crate::debug_control::target("layout-issues"))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .h(px(28.))
            .rounded_full()
            .bg(if open {
                theme::raised()
            } else if quiet {
                theme::card()
            } else {
                theme::warn_bg()
            })
            .hover(|s| s.bg(theme::hover()))
            .text_size(px(theme::TEXT_XS))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if quiet { theme::muted() } else { theme::warn() })
            .when(!quiet, |d| {
                d.child(theme::icon("triangle-alert", 13.).text_color(theme::warn()))
            })
            .child(if compact {
                (count.max(notes)).to_string()
            } else {
                words
            })
            .into_any_element();
        let menu = open.then(|| self.layout_menu(cx));
        Some(
            crate::popover::popover("layout-popover", open, menu, button, move |open, cx| {
                let _ = editor.update(cx, |this, cx| {
                    this.layout.open = open;
                    if !open {
                        this.layout.hover = None;
                    }
                    cx.notify();
                });
            })
            .anchor(gpui::Anchor::TopLeft)
            .offset(px(6.))
            .flex_none()
            .into_any_element(),
        )
    }

    fn layout_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut items: Vec<AnyElement> = Vec::new();
        let mut format: Option<&str> = None;
        for issue in &self.layout.issues {
            // A heading for each format, as the agent's report groups them.
            if format != Some(issue.format.as_str()) {
                format = Some(&issue.format);
                let name = self
                    .base
                    .format(&issue.format.as_str().into())
                    .map_or(issue.format.clone(), |f| f.display_name().to_string());
                items.push(
                    div()
                        .px(px(10.))
                        .pt(px(6.))
                        .pb(px(2.))
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child(name)
                        .into_any_element(),
                );
            }
            items.push(self.layout_row(issue, cx));
        }
        // What the agent is told as fine if meant, after the issues and apart from them.
        if !self.layout.on_shapes.is_empty() {
            items.push(
                div()
                    .px(px(10.))
                    .pt(px(8.))
                    .pb(px(2.))
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .child("On a thin shape (fine if meant)")
                    .into_any_element(),
            );
            for note in &self.layout.on_shapes {
                items.push(self.on_shape_row(note, cx));
            }
        }
        div()
            .id("layout-menu")
            .menu_trap(
                "layout-menu",
                &self.focus_items.container("layout-menu", cx),
            )
            .w(px(360.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .child(theme::menu_rows(items))
            .popup_in("layout-menu-in", true)
    }

    fn layout_row(&self, issue: &LayoutIssue, cx: &mut Context<Self>) -> AnyElement {
        let id = SharedString::from(format!(
            "layout-issue:{}:{}:{}",
            issue.format,
            issue.layer,
            kind_id(issue.kind)
        ));
        let layer = LayerId::from(issue.layer.as_str());
        let name = self
            .base
            .find_layer(&layer)
            .map(|(c, i)| c.layers[i].name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| issue.layer.clone());
        let (format, at) = (issue.format.clone(), issue.first_at);
        let hovered = layer.clone();
        // The move the agent is told, as a button: the same position, in the issue's format.
        // A keyframed position is moved by the same amount at every keyframe (`nudge`).
        let fix_move = match (issue.position, issue.by) {
            (Some(p), _) => Some(FixMove::To(p)),
            (None, Some(by)) => Some(FixMove::By(by)),
            (None, None) => None,
        };
        let words = issue.move_words();
        let crowded = issue.crowded;
        let fix = fix_move.map(|fix_move| {
            let (layer, format) = (layer.clone(), issue.format.clone());
            let words = words.clone();
            let fix_id = format!("{id}:fix");
            div()
                .id(SharedString::from(fix_id.clone()))
                .relative()
                .child(crate::debug_control::target(fix_id))
                .flex_none()
                .px(px(8.))
                .h(px(22.))
                .flex()
                .items_center()
                .rounded(px(theme::RADIUS))
                .bg(theme::card())
                .hover(|s| s.bg(theme::raised()))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::fg())
                // What Fix does, in the words the agent is told.
                .tooltip(theme::tooltip({
                    let mut tip = match (fix_move, words.as_deref()) {
                        (FixMove::To(_), Some(words)) => format!("Move it {words} in this format"),
                        (FixMove::By(_), Some(words)) => {
                            format!("Move it {words} in this format, its motion kept")
                        }
                        (_, None) => "Move it as the check suggests".to_string(),
                    };
                    // As the agent is told: the move clears this issue, not every one.
                    if crowded {
                        tip.push_str(" (no spot clear of the other texts: it may land on one)");
                    }
                    tip
                }))
                .child("Fix")
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let format_id: motioon_model::FormatId = format.as_str().into();
                    let value = match fix_move {
                        FixMove::To([x, y]) => Ok(serde_json::json!([x, y])),
                        FixMove::By([x, y]) => {
                            let own = this.base.formats.first().is_some_and(|f| f.id != format_id);
                            motioon_model::layer_ops::nudged_position(
                                &this.base,
                                &layer,
                                (x, y),
                                own.then_some(&format_id),
                            )
                        }
                    };
                    match value {
                        Ok(value) => {
                            this.set_format(format_id);
                            this.run(
                                "Fix layout",
                                [crate::editor::Edit::set(
                                    &layer,
                                    "transform.position",
                                    value,
                                )],
                            );
                        }
                        Err(e) => this.notify_error(format!("Not fixed: {e}")),
                    }
                    cx.notify();
                }))
        });
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::fg())
                    .child(name),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .child(describe(issue)),
            );
        div()
            .id(id.clone())
            .relative()
            .child(crate::debug_control::target(id.to_string()))
            .px(px(10.))
            .py(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(theme::RADIUS))
            .hover(|s| s.bg(theme::hover()))
            .active(|s| s.bg(theme::pressed()))
            .focus_item(&self.focus_items, id.to_string(), cx)
            .child(text)
            .children(fix)
            // Pointed at, the layer is outlined on the canvas.
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.layout.hover = Some(hovered.clone());
                } else if this.layout.hover.as_ref() == Some(&hovered) {
                    this.layout.hover = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.layout.open = false;
                this.layout.hover = None;
                this.set_format(format.as_str().into());
                this.select_list(vec![layer.clone()]);
                this.t = at.as_secs_f64();
                cx.notify();
            }))
            .into_any_element()
    }
}

impl Editor {
    /// A text a thin shape crosses, in a row quieter than an issue's: a click takes the person
    /// to the format and the text, pointing at it outlines the text.
    fn on_shape_row(&self, note: &OnShape, cx: &mut Context<Self>) -> AnyElement {
        let id = SharedString::from(format!(
            "layout-on-shape:{}:{}:{}",
            note.format, note.text, note.shape
        ));
        let name_of = |id: &str| {
            self.base
                .find_layer(&LayerId::from(id))
                .map(|(c, i)| c.layers[i].name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| id.to_string())
        };
        let format_name = self
            .base
            .format(&note.format.as_str().into())
            .map_or(note.format.clone(), |f| f.display_name().to_string());
        let words = format!(
            "{} sits on {} · {format_name}",
            name_of(&note.text),
            name_of(&note.shape)
        );
        let layer = LayerId::from(note.text.as_str());
        let hovered = layer.clone();
        let format = note.format.clone();
        div()
            .id(id.clone())
            .relative()
            .child(crate::debug_control::target(id.to_string()))
            .px(px(10.))
            .py(px(4.))
            .rounded(px(theme::RADIUS))
            .hover(|s| s.bg(theme::hover()))
            .active(|s| s.bg(theme::pressed()))
            .focus_item(&self.focus_items, id.to_string(), cx)
            .text_size(px(11.5))
            .text_color(theme::muted())
            .child(words)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.layout.hover = Some(hovered.clone());
                } else if this.layout.hover.as_ref() == Some(&hovered) {
                    this.layout.hover = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.layout.open = false;
                this.layout.hover = None;
                this.set_format(format.as_str().into());
                this.select_list(vec![layer.clone()]);
                cx.notify();
            }))
            .into_any_element()
    }
}

/// The issue in the agent's words: what, by how much, where and since when.
fn describe(issue: &LayoutIssue) -> String {
    let amount = match issue.kind {
        IssueKind::SmallText | IssueKind::TextCovered => format!("{:.0}", issue.amount_px),
        _ => format!("{:.0} px", issue.amount_px),
    };
    let mut s = format!("{} {amount}", issue.kind.description());
    if let Some(edge) = &issue.edge {
        s.push_str(&format!(" ({edge})"));
    }
    if let Some(with) = &issue.with {
        s.push_str(&format!(", with {with}"));
    }
    s.push_str(&format!(", from {:.1}s", issue.first_at.as_secs_f64()));
    s
}

/// The kind as the agent's JSON names it, for a row's target.
fn kind_id(kind: IssueKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The move a row's Fix makes: to a position, or by an amount (a keyframed one).
#[derive(Clone, Copy)]
enum FixMove {
    To([f64; 2]),
    By([f64; 2]),
}
