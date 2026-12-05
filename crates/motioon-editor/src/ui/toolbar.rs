//! The title bar: project menu, undo/redo, export, the app's integrations and the "connect an
//! agent" menu.

use super::*;
use crate::focus::{FocusItem as _, MenuTrap as _};
use crate::theme::GroupTooltip as _;

impl Editor {
    pub(super) fn toolbar(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let title = if self.project.name.is_empty() {
            "Untitled project".to_string()
        } else {
            self.project.name.clone()
        };
        let format = self.format().clone();

        div()
            .id("titlebar")
            .h(px(48.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            // Room for the traffic lights on the left (this toolbar is the window's title bar).
            .pl(px(TRAFFIC_LIGHTS_W))
            .pr(px(14.))
            .border_b_1()
            .border_color(theme::border())
            .bg(theme::surface())
            // Double-click on an empty spot: the behavior from system settings (zoom / minimize).
            .on_click(|ev, window, _| {
                if ev.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
            // Left: project
            .child(
                div()
                    .relative()
                    .child(crate::debug_control::target("toolbar-project"))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .size(px(22.))
                            .flex_none()
                            .rounded(px(6.))
                            .bg(theme::accent())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::on_accent())
                            .child("m"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            // Name and subtitle tight (the default line height spaces them too much).
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .line_height(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::fg())
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(px(14.))
                                    .text_color(theme::faint())
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(theme::mixed(format!(
                                        "{} · {}×{}",
                                        format.display_name(),
                                        format.width,
                                        format.height
                                    ))),
                            ),
                    ),
            )
            // Center: formats
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .max_w(px(440.))
                    .flex()
                    .justify_center()
                    .items_center()
                    .gap(px(8.))
                    .child(self.format_picker(window, cx))
                    .children(
                        self.layout_badge(
                            window.viewport_size().width < px(COMPACT_BADGE_BELOW),
                            cx,
                        ),
                    ),
            )
            // Right: stats, integrations, MCP, export (what just happened is a toast, see
            // `toast_ui`)
            .child(
                div()
                    .relative()
                    .child(crate::debug_control::target("toolbar-actions"))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.))
                    // While a video is made the pill takes the frame cost's place (both do not
                    // fit beside the formats at a usual width).
                    .children(match self.making_pill(cx) {
                        Some(pill) => Some(pill),
                        None => self.stats.shown.then(|| self.stats(cx)),
                    })
                    .child(self.integrations_button())
                    .child(self.mcp_button(cx))
                    .child(self.export_button(window, cx)),
            )
            .into_any_element()
    }

    /// While the start window makes a video of this project: how far it is, and a way to
    /// it (the video goes on whichever window is in front).
    fn making_pill(&mut self, _cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.making.clone()?;
        let label = if m.total > 0 {
            format!(
                "Making the video · {} of {}",
                (m.built + 1).min(m.total),
                m.total
            )
        } else {
            "Making the video".to_string()
        };
        let tip = if m.step.is_empty() {
            "Being made in the start window. Click to watch it there.".to_string()
        } else {
            format!(
                "Now: {}. Click to watch it in the start window.",
                m.step.replace('_', " ")
            )
        };
        Some(
            div()
                .id("editor-making")
                .relative()
                .child(crate::debug_control::target("editor-making"))
                .flex_none()
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(8.))
                .bg(theme::accent_bg())
                .border_1()
                .border_color(theme::accent())
                .text_size(px(12.))
                .text_color(theme::fg())
                .group_tooltip("toolbar", tip)
                .child(theme::spinner(12., theme::accent()))
                .child(label)
                .on_click(|_, _, cx| {
                    if let Some(w) = crate::home::start_window(cx) {
                        let _ = w.update(cx, |_, window, _| crate::windows::activate(window));
                    }
                })
                .into_any_element(),
        )
    }

    /// The app's integrations (ElevenLabs…): opens their page in the start window, as they
    /// are the app's and not this project's or its workspace's.
    fn integrations_button(&self) -> AnyElement {
        let any = motioon_media::integrations::INTEGRATIONS
            .iter()
            .any(|i| motioon_media::integrations::connected(i));
        div()
            .id("integrations-button")
            .group_tooltip(
                "toolbar",
                "motioon's integrations on this Mac (ElevenLabs voices and sound effects): connect them here",
            )
            .flex_none()
            .relative()
            .child(crate::debug_control::target("integrations-button"))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .h(px(28.))
            .rounded_full()
            .bg(theme::card())
            .border_1()
            .border_color(theme::border())
            .hover(|s| s.bg(theme::hover()))
            .text_size(px(theme::TEXT_XS))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::fg2())
            .child(theme::icon("tab-integrations", 13.).text_color(if any {
                theme::fg()
            } else {
                theme::muted()
            }))
            .child("Integrations")
            .on_click(|_, _, cx| crate::home_integrations::open_integrations(cx))
            .into_any_element()
    }

    /// The MCP button at the top right (status dot) and the connection menu.
    pub(super) fn mcp_button(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (ok, error) = match (&self.mcp, &self.mcp_error) {
            (Some(_), _) => (true, None),
            (None, e) => (false, e.clone()),
        };
        let open = self.mcp_menu;
        let editor = cx.entity().downgrade();
        // The press on the button opens and closes it; a press outside or Escape closes it.
        let popover = move |menu: Option<AnyElement>, button: AnyElement| {
            let editor = editor.clone();
            crate::popover::popover(
                "mcp-popover",
                menu.is_some(),
                menu,
                button,
                move |open, cx| {
                    let _ = editor.update(cx, |this, cx| {
                        this.mcp_menu = open;
                        // One of the two at a time.
                        if open {
                            this.export.open = false;
                        }
                        cx.notify();
                    });
                },
            )
            .anchor(gpui::Anchor::TopRight)
            .offset(px(6.))
            .flex_none()
            .into_any_element()
        };
        let button = div()
            .id("mcp-button")
            // Not a term every person knows: what it is for, in words.
            .group_tooltip(
                "toolbar",
                "Agents' connection (MCP): how Claude, Codex and others edit this project",
            )
            .flex_none()
            .relative()
            .child(crate::debug_control::target("mcp-button"))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .h(px(28.))
            .rounded_full()
            .bg(if open { theme::raised() } else { theme::card() })
            .border_1()
            .border_color(theme::border())
            .hover(|s| s.bg(theme::hover()))
            .text_size(px(theme::TEXT_XS))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::fg2())
            .child(div().size(px(7.)).rounded_full().bg(if ok {
                theme::success()
            } else {
                theme::danger_text()
            }))
            .child("MCP")
            .child(theme::icon("chevron-down", 11.).text_color(theme::muted()))
            .into_any_element();
        if !open {
            return popover(None, button);
        }

        let row = |id: &'static str,
                   icon: &'static str,
                   title: &'static str,
                   detail: String,
                   copy: String,
                   done: &'static str,
                   cx: &mut Context<Self>| {
            div()
                .id(id)
                .relative()
                .child(crate::debug_control::target(id))
                .focus_item(&self.focus_items, id, cx)
                .flex()
                .items_start()
                .gap(px(10.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(theme::RADIUS))
                .hover(|s| s.bg(theme::hover()))
                .child(
                    div()
                        .pt(px(1.))
                        .child(theme::icon(icon, 14.).text_color(theme::muted())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(theme::fg())
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme::faint())
                                .child(detail),
                        ),
                )
                .child(
                    div()
                        .pt(px(1.))
                        .child(theme::icon("copy", 12.).text_color(theme::faint())),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    this.notify_done(done);
                    this.mcp_menu = false;
                    cx.notify();
                }))
                .into_any_element()
        };

        let mut items: Vec<AnyElement> = Vec::new();
        match &self.mcp {
            Some(h) => {
                let url = h.url();
                items.push(
                    div()
                        .px(px(10.))
                        .pt(px(6.))
                        .pb(px(2.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child(div().size(px(6.)).rounded_full().bg(theme::success()))
                        .child("MCP server running")
                        .into_any_element(),
                );
                items.push(row(
                    "mcp-copy-url",
                    "link-2",
                    "Server address",
                    url.clone(),
                    url,
                    "Address copied to clipboard.",
                    cx,
                ));
                items.push(
                    div()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(theme::border())
                        .into_any_element(),
                );
                items.push(row(
                    "mcp-claude",
                    "sparkles",
                    "Connect to Claude Code",
                    "Copies the command; run it once in a terminal.".into(),
                    h.claude_add_command(),
                    "Claude Code command copied to clipboard. Run it in a terminal.",
                    cx,
                ));
                items.push(row(
                    "mcp-codex",
                    "sparkles",
                    "Connect to Codex",
                    "Copies the command; open a new terminal after running it.".into(),
                    h.codex_add_command(),
                    "Codex command copied to clipboard. Run it in a terminal.",
                    cx,
                ));
            }
            None => items.push(
                div()
                    .p(px(10.))
                    .text_size(px(12.))
                    .text_color(theme::danger_text())
                    .child(format!(
                        "Couldn't start MCP server: {}",
                        error.unwrap_or_default()
                    ))
                    .into_any_element(),
            ),
        }
        let menu = div()
            .id("mcp-menu")
            .menu_trap("mcp-menu", &self.focus_items.container("mcp-menu", cx))
            .w(px(320.))
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .child(theme::menu_rows(items))
            .popup_in("mcp-menu-in", true);
        popover(Some(menu), button)
    }
}

/// Below this window width the layout badge is its count alone, so the format tabs keep room.
const COMPACT_BADGE_BELOW: f32 = 1100.;
