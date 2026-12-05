//! What the editor's chat and the agent bar draw alike: a list that follows the newest line
//! unless the person scrolled up to read, and the agent's tool calls.

use gpui::{App, ClickEvent, Div, Pixels, ScrollHandle, SharedString, Window, div, prelude::*, px};
use motioon_agent::ToolStatus;
use motioon_production::chat::Entry;

use crate::theme;
use crate::theme::Appear as _;

/// The icon of a call of the motioon tool `name`, by the picture the tool catalog gives it;
/// another tool (or one not known) has a wrench.
pub fn tool_icon(name: Option<&str>) -> &'static str {
    use motioon_mcp::tools::ToolIcon::*;
    let Some(tool) = name.and_then(motioon_mcp::tools::tool) else {
        return "wrench";
    };
    match tool.icon {
        Look => "file-search",
        Edit => "pen-line",
        Code => "wrench",
        Picture => "image",
        Check => "scan",
        Sample => "sliders-horizontal",
        History => "history",
        Font => "type",
        Color => "lbl-color",
        Add => "plus",
        Listen => "volume-2",
        Film => "film",
        Undo => "undo-2",
        Redo => "redo-2",
        Captions => "captions",
        Beats => "audio-waveform",
        Sound => "sfx",
        Copy => "copy",
        Cut => "scissors",
        Layers => "layers",
        Unlink => "unlink-2",
        Crop => "crop",
        Web => "globe",
    }
}

/// A tool call in a group: its icon, what it did, how it went.
pub struct ToolRow {
    pub icon: &'static str,
    pub verb: String,
    pub status: ToolStatus,
}

/// Tool calls one after another: a header ("3 tool calls", with a spinner while one runs)
/// that opens or folds them, and a row each. Open while one runs and folded once all are
/// done, unless the person `toggled` it. `id` and `key` name it among the others drawn.
pub fn tool_group(
    id: &str,
    key: usize,
    rows: Vec<ToolRow>,
    toggled: bool,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let running = rows
        .iter()
        .any(|r| matches!(r.status, ToolStatus::Pending | ToolStatus::Running));
    let open = running != toggled;
    let count = rows.len();
    let rows: Vec<_> = rows
        .into_iter()
        .map(|r| {
            let (mark, mark_fg) = match r.status {
                ToolStatus::Pending | ToolStatus::Running => ("loader", theme::accent_text()),
                ToolStatus::Done => ("check", theme::success()),
                ToolStatus::Failed => ("x", theme::danger()),
            };
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(26.))
                .child(theme::icon(r.icon, 13.).text_color(theme::muted()))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(px(12.5))
                        .text_color(theme::fg2())
                        .child(r.verb),
                )
                .child(div().flex_1())
                .map(|d| {
                    if mark == "loader" {
                        d.child(theme::spinner(12., mark_fg))
                    } else {
                        d.child(theme::icon(mark, 12.).text_color(mark_fg))
                    }
                })
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .id(SharedString::from(format!("{id}-{key}")))
                .relative()
                .child(crate::debug_control::target(format!("{id}:{key}")))
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .text_size(px(12.))
                .text_color(theme::muted())
                .hover(|s| theme::state_text(s, theme::fg2(), Some(12.), None))
                .child(
                    theme::icon(
                        if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.,
                    )
                    .text_color(theme::faint()),
                )
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(4.))
                        .child(theme::num(div()).child(count.to_string()))
                        .child(if count == 1 {
                            "tool call"
                        } else {
                            "tool calls"
                        }),
                )
                .when(running, |d| {
                    d.child(theme::spinner(11., theme::accent_text()))
                })
                .on_click(on_toggle),
        )
        .when(open, |d| {
            d.child(
                div()
                    .pl(px(18.))
                    .flex()
                    .flex_col()
                    .children(rows)
                    .reveal(SharedString::from(format!("{id}-rows-{key}"))),
            )
        })
}

/// The scroll of a chat's list, kept at the newest line while the person is there.
pub struct ChatScroll {
    pub handle: ScrollHandle,
    /// How much there was to show the last time (entries and characters).
    seen: (usize, usize),
}

impl Default for ChatScroll {
    fn default() -> Self {
        ChatScroll {
            handle: ScrollHandle::new(),
            seen: (0, 0),
        }
    }
}

impl ChatScroll {
    /// Called with what the list shows now: when it grew and the person was at the bottom
    /// (or had not scrolled), it goes to the bottom again.
    pub fn follow(&mut self, entries: &[Entry]) {
        let size = (entries.len(), entries.iter().map(Entry::size).sum());
        if size == self.seen {
            return;
        }
        let max = self.handle.max_offset().y;
        let at_bottom = max <= Pixels::ZERO || (self.handle.offset().y + max).abs() < px(48.);
        if at_bottom || self.seen.0 == 0 {
            self.handle.scroll_to_bottom();
        }
        self.seen = size;
    }
}
