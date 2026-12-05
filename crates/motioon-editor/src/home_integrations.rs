//! The Integrations page of the start window: the outside services motioon works with
//! (`motioon_media::integrations`), each with what it adds and its connection. They are the
//! app's on this Mac, not a workspace's: the page is the same in every workspace (its button
//! sits beside App library, apart from the workspace's own pages), and the editor's
//! Integrations button at its top right opens it. Agents see what is connected with
//! `list_integrations`; a key is only ever pasted here.

use std::collections::HashMap;

use gpui::{AnyElement, Context, Entity, FontWeight, SharedString, Window, div, prelude::*, px};
use gpui_kit::component::input::InputState;
use motioon_media::integrations::{self, Integration};

use crate::home::{Home, Screen, WsTab};
use crate::home_ui::{self, Kind};
use crate::theme;

/// The page's state: the key fields and what last happened.
#[derive(Default)]
pub struct IntegrationsPage {
    /// Where each integration's key is pasted (masked), made when first shown.
    keys: HashMap<&'static str, Entity<InputState>>,
    /// The integration whose key is being checked.
    checking: Option<&'static str>,
    /// What last happened to an integration: done, or why not.
    said: Option<(&'static str, Result<String, String>)>,
}

/// The icon on an integration's card.
fn icon(id: &str) -> &'static str {
    match id {
        "elevenlabs" => "audio-waveform",
        _ => "tab-integrations",
    }
}

impl Home {
    /// Shows the Integrations page, from any screen.
    pub(crate) fn show_integrations(&mut self) {
        let i = self.selected;
        self.open_workspace(i, WsTab::Integrations);
    }

    pub(crate) fn integrations_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cards: Vec<AnyElement> = integrations::INTEGRATIONS
            .iter()
            .copied()
            .map(|i| self.integration_card(i, window, cx))
            .collect();
        let body = div()
            .max_w(px(720.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(cards)
            .child(home_ui::note(
                "Integrations belong to motioon on this Mac, not to a workspace: every workspace and project uses them, and so do the agents, which see what is connected but never a key.",
            ));
        // With no workspace there is no strip to leave the page by.
        let back = self.entries.is_empty().then(|| {
            home_ui::btn("integrations-back", "Back", Kind::Secondary).on_click(cx.listener(
                |this, _, _, cx| {
                    this.screen = Screen::Welcome;
                    cx.notify();
                },
            ))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .pt(px(4.))
            .child(
                home_ui::page_header("Integrations")
                    .child(
                        home_ui::note("Services motioon works with, through your own accounts")
                            .flex_1()
                            .min_w_0(),
                    )
                    .children(back),
            )
            .child(div().flex_1().min_h_0().child(home_ui::scrolling(
                "integrations",
                div().px(px(24.)).pb(px(16.)).child(body),
            )))
            .into_any_element()
    }

    /// A card: what the integration is and adds, whether it is connected, and connecting
    /// (a key field) or disconnecting it.
    fn integration_card(
        &mut self,
        integration: &'static Integration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = integration.id;
        let connected = integrations::connected(integration);
        let field = self
            .integrations
            .keys
            .entry(id)
            .or_insert_with(|| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(format!("Paste your {} API key", integration.name))
                        .masked(true)
                })
            })
            .clone();
        let checking = self.integrations.checking == Some(id);
        let said = self
            .integrations
            .said
            .as_ref()
            .filter(|(i, _)| *i == id)
            .map(|(_, r)| r.clone());

        let status = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(theme::TEXT_XS))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if connected {
                theme::fg()
            } else {
                theme::muted()
            })
            .child(div().size(px(7.)).rounded_full().bg(if connected {
                theme::success()
            } else {
                theme::border()
            }))
            .child(if connected {
                "Connected"
            } else {
                "Not connected"
            });
        let head = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .size(px(36.))
                    .flex_none()
                    .rounded(px(10.))
                    .bg(theme::card())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(theme::icon(icon(id), 18.).text_color(theme::fg())),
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
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(integration.name),
                    )
                    .child(home_ui::note(integration.about)),
            )
            .child(status);
        let gives = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(integration.gives.iter().map(|g| {
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(theme::fg2())
                    .child(
                        div()
                            .pt(px(7.))
                            .flex_none()
                            .child(div().size(px(4.)).rounded_full().bg(theme::muted())),
                    )
                    .child(div().flex_1().min_w_0().child(*g))
            }));
        let connection: AnyElement = if connected {
            let from_env = integrations::from_environment(integration);
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    home_ui::note(if from_env {
                        format!(
                            "The key comes from {} in the environment",
                            integration.key_env
                        )
                    } else {
                        "The key is in this Mac's Keychain".to_string()
                    })
                    .flex_1()
                    .min_w_0(),
                )
                .when(!from_env, |d| {
                    d.child(
                        home_ui::btn(
                            format!("integration-disconnect:{id}"),
                            "Disconnect",
                            Kind::Secondary,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.disconnect_integration(integration);
                            cx.notify();
                        })),
                    )
                })
                .into_any_element()
        } else {
            let focus = field.clone();
            let target = format!("integration-key:{id}");
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .id(SharedString::from(target.clone()))
                                .relative()
                                .child(crate::debug_control::target(target))
                                .flex_1()
                                .min_w_0()
                                .h(px(32.))
                                .px(px(8.))
                                .flex()
                                .items_center()
                                .rounded(px(8.))
                                .bg(theme::bg())
                                .border_1()
                                .border_color(theme::border())
                                .cursor_text()
                                // The whole box takes the key, not only its text.
                                .on_click(move |_, window, cx| {
                                    window.focus(
                                        &gpui::Focusable::focus_handle(focus.read(cx), cx),
                                        cx,
                                    )
                                })
                                .child(crate::kit_field::input(&field, 13.).aria_label("API key")),
                        )
                        .child(
                            home_ui::btn(
                                format!("integration-connect:{id}"),
                                if checking { "Checking…" } else { "Connect" },
                                Kind::Primary,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.connect_integration(integration, window, cx);
                                cx.notify();
                            })),
                        ),
                )
                .child(home_ui::note(format!(
                    "Make a key at {}. It is checked with {} and kept in this Mac's Keychain; what you make with it spends your {} credits.",
                    integration.key_url.trim_start_matches("https://"),
                    integration.name,
                    integration.name
                )))
                .into_any_element()
        };
        let target = format!("integration:{id}");
        div()
            .id(SharedString::from(target.clone()))
            .relative()
            .child(crate::debug_control::target(target))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .rounded(px(12.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .child(head)
            .child(gives)
            .child(connection)
            .children(said.map(|r| {
                match r {
                    Ok(text) => home_ui::note(text),
                    Err(e) => div()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(theme::danger_text())
                        .child(e),
                }
            }))
            .into_any_element()
    }

    /// Checks the pasted key with the service and keeps it in the Keychain; the field is
    /// emptied once it is kept.
    fn connect_integration(
        &mut self,
        integration: &'static Integration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.integrations.checking.is_some() {
            return;
        }
        let Some(field) = self.integrations.keys.get(integration.id).cloned() else {
            return;
        };
        let key = field.read(cx).value().trim().to_string();
        if key.is_empty() {
            self.integrations.said = Some((
                integration.id,
                Err(format!("Paste your {} API key first", integration.name)),
            ));
            return;
        }
        self.integrations.checking = Some(integration.id);
        self.integrations.said = None;
        let task = cx.background_spawn(async move {
            integrations::connect(integration, &key).map_err(|e| format!("{e:#}"))
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.integrations.checking = None;
                let said = match done {
                    Ok(()) => {
                        field.update(cx, |f, cx| f.set_value("", window, cx));
                        Ok(format!("{} is connected", integration.name))
                    }
                    Err(e) => Err(format!("Not connected: {e}")),
                };
                this.integrations.said = Some((integration.id, said));
                cx.notify();
            });
        })
        .detach();
    }

    /// Removes the key from the Keychain.
    fn disconnect_integration(&mut self, integration: &'static Integration) {
        let said = match integrations::disconnect(integration) {
            Ok(()) => Ok(format!(
                "{} is disconnected: its key is removed from this Mac's Keychain",
                integration.name
            )),
            Err(e) => Err(format!("{e:#}")),
        };
        self.integrations.said = Some((integration.id, said));
    }
}

/// Shows the Integrations page in the start window of this process, opening one when there is
/// none (the editor's Integrations button, and its Voiceover section's link).
pub fn open_integrations(cx: &mut gpui::App) {
    if crate::home::start_window(cx).is_none() {
        crate::open_home(cx, None);
    }
    if let Some(w) = crate::home::start_window(cx) {
        let _ = w.update(cx, |home, window, cx| {
            home.show_integrations();
            crate::windows::activate(window);
            cx.notify();
        });
    }
}
