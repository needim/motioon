//! The strip at the top of a workspace's screens: the workspace's menu (every workspace,
//! what the agent knows, a new one, a folder), the pages as tabs, and the questions waiting
//! for the person. The page fills the rest, down to the agent bar.

use crate::focus::MenuTrap as _;
use crate::theme::GroupTooltip as _;
use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};
use unicode_segmentation::UnicodeSegmentation;

use crate::home::{Home, Screen, WsTab};
use crate::home_data::brand_look;
use crate::home_ui::note;
use crate::running::Waiting;
use crate::theme;

/// Room left for the window's traffic lights (placed at 18, 18 by the start window's
/// `windows::Kind`), in every title row of the start window.
pub(crate) const LIGHTS: f32 = 84.;
/// The height of the strip at the top of a workspace's pages (the window's title bar).
pub(crate) const STRIP_H: f32 = 48.;

/// A popup of the strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popup {
    Workspaces,
    Waiting,
}

/// The workspace's logo to show in the window, and the ground it is made for: the one for dark
/// backgrounds when the window is dark (the other when there is only one).
pub(crate) fn logo_for_window(
    w: &motioon_model::workspace::Workspace,
) -> Option<(&str, gpui::Rgba)> {
    let light = (!w.logo.file.is_empty()).then(|| (w.logo.file.as_str(), theme::light_ground()));
    let dark =
        (!w.logo.on_dark.is_empty()).then(|| (w.logo.on_dark.as_str(), theme::dark_ground()));
    if theme::is_dark() {
        dark.or(light)
    } else {
        light.or(dark)
    }
}

impl Home {
    /// A workspace's mark: its logo on the ground it is made for when it has one (`dir` is the
    /// workspace's folder), else its initial in its brand's color.
    pub(crate) fn workspace_mark(
        &self,
        dir: Option<&std::path::Path>,
        w: Option<&motioon_model::workspace::Workspace>,
        size: f32,
    ) -> AnyElement {
        let logo = w.zip(dir).and_then(|(w, dir)| {
            let (file, ground) = logo_for_window(w)?;
            Some((
                self.thumbs.image(
                    dir.join(motioon_model::bundle::WORKSPACE_MEDIA_DIR)
                        .join(file),
                    64,
                )?,
                ground,
            ))
        });
        match logo {
            Some((img, ground)) => {
                let radius = px((size * 0.27).round());
                // A square mark (an app icon) fills the square, its corners rounded as the
                // initial's are; a wide or tall logo sits inside it on its ground. The picture
                // is given its size: `size_full` lets a tall one take its own height.
                let s = img.size(0);
                let square =
                    s.height.0 > 0 && (s.width.0 as f32 / s.height.0 as f32 - 1.).abs() < 0.08;
                let pad = if square { 0. } else { (size * 0.12).round() };
                div()
                    .flex_none()
                    .size(px(size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .rounded(radius)
                    .bg(ground)
                    .child(
                        gpui::img(img)
                            .size(px(size - 2. * pad))
                            .rounded(if square { radius } else { px(0.) })
                            .object_fit(gpui::ObjectFit::Contain),
                    )
                    .into_any_element()
            }
            None => initial_square(w, size).into_any_element(),
        }
    }
}

/// The square with a workspace's initial, in its brand's own color and display type.
pub fn initial_square(w: Option<&motioon_model::workspace::Workspace>, size: f32) -> gpui::Div {
    let (bg, ink, family) = match w {
        Some(w) => {
            let (c, ink) = crate::home_data::brand_mark(&w.design_system);
            (c, ink, brand_look(&w.design_system).2)
        }
        None => (theme::raised(), theme::fg(), None),
    };
    let initial = w
        .and_then(|w| w.name.trim().graphemes(true).next())
        .map(str::to_uppercase)
        .unwrap_or_else(|| "?".into());
    div()
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px((size * 0.27).round()))
        .bg(bg)
        .text_color(ink)
        .when_some(family, |d, f| d.font_family(SharedString::from(f)))
        .text_size(px((size * 0.59).round()))
        .font_weight(FontWeight::BOLD)
        .child(initial)
}

impl Home {
    /// The strip's popup `which` opened or closed in its popover: a press on its trigger,
    /// Enter or Space on it, a press outside or Escape.
    fn set_popup(&mut self, which: Popup, open: bool) {
        if open {
            self.popup = Some(which);
        } else if self.popup == Some(which) {
            self.popup = None;
        }
    }

    /// Gives the focus to the trigger of the strip's popup `which` (the window, when it is
    /// not drawn).
    pub(crate) fn focus_popup_trigger(
        &self,
        which: Popup,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        let id = match which {
            Popup::Workspaces => "ws-switch",
            Popup::Waiting => "waiting",
        };
        window.focus(self.control_focus.get(id).unwrap_or(&self.focus), cx);
    }

    /// VoiceOver's press on a popup's trigger (`trigger`, its control id): the trigger takes
    /// the focus first, so the popover gives it back there when the popup closes, as after a
    /// press or the keys.
    fn press_popup_trigger(
        &mut self,
        which: Popup,
        trigger: &str,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(focus) = self.control_focus.get(trigger) {
            window.focus(focus, cx);
        }
        let open = self.popup != Some(which);
        self.set_popup(which, open);
        cx.notify();
    }

    /// The popover of a popup of the strip, held open by `self.popup`.
    fn strip_popover(
        &mut self,
        which: Popup,
        id: &'static str,
        menu: Option<AnyElement>,
        trigger: AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Popover {
        let home = cx.entity().downgrade();
        crate::popover::popover(
            id,
            self.popup == Some(which),
            menu,
            trigger,
            move |open, cx| {
                let _ = home.update(cx, |this, cx| {
                    this.set_popup(which, open);
                    cx.notify();
                });
            },
        )
        .offset(px(6.))
    }

    /// The questions waiting in the shown workspace: the builds', and the conversations'.
    pub(crate) fn all_waiting(&self, cx: &gpui::App) -> Vec<Waiting> {
        match self.current() {
            Some(e) => self.running.read(cx).waiting(Some(&e.path)),
            None => Vec::new(),
        }
    }

    /// The strip over a workspace's pages.
    pub(crate) fn top_strip(
        &mut self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Screen::Workspace(tab) = self.screen else {
            return div().into_any_element();
        };
        let in_project = self.project.is_some();
        let Some(entry) = self.current() else {
            return div().into_any_element();
        };
        let w = entry.workspace.clone();
        let name = entry.name();
        let waiting = self.all_waiting(cx);
        // Keep every page reachable when the workspace name and tabs share a narrow strip.
        let compact = self.window_w < 980. || (!waiting.is_empty() && self.window_w < 1080.);
        let mut tab_btn =
            |id: &'static str, icon: &'static str, label: &'static str, on: bool, target: WsTab| {
                let button = div()
                    .id(id)
                    .relative()
                    .child(crate::debug_control::target(id))
                    .flex_none()
                    .h(px(30.))
                    .pl(px(10.))
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(8.))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    // A double-click on a tab is the tab's, not the title bar's (the strip zooms).
                    .occlude()
                    .group_tooltip("workspace-navigation", label)
                    .when(on, |d| d.bg(theme::selected()).text_color(theme::fg()))
                    .when(!on, |d| {
                        d.text_color(theme::muted()).hover(|s| s.bg(theme::hover()))
                    })
                    .active(|s| s.bg(theme::pressed()))
                    .child(theme::icon(icon, 14.).text_color(if on {
                        theme::fg()
                    } else {
                        theme::muted()
                    }))
                    .border_1()
                    .border_color(if on {
                        theme::control_border()
                    } else {
                        gpui::rgba(0)
                    })
                    .when(!compact, |d| d.child(label));
                crate::home_ui::control(
                    button,
                    self,
                    window,
                    cx,
                    ("Workspace pages", id, label, Some(on)),
                    move |this, _, cx| {
                        let i = this.selected;
                        this.open_workspace(i, target);
                        cx.notify();
                    },
                )
            };
        let tabs = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(tab_btn(
                "nav-projects",
                "tab-projects",
                "Projects",
                in_project || tab == WsTab::Projects,
                WsTab::Projects,
            ))
            .child(tab_btn(
                "nav-design",
                "tab-brand",
                "Brand",
                !in_project && tab == WsTab::Design,
                WsTab::Design,
            ))
            .child(tab_btn(
                "nav-components",
                "tab-components",
                "Components",
                !in_project && tab == WsTab::Components,
                WsTab::Components,
            ))
            .child(tab_btn(
                "nav-media",
                "tab-media",
                "Media",
                !in_project && tab == WsTab::Media,
                WsTab::Media,
            ))
            .child(tab_btn(
                "nav-skills",
                "tab-skills",
                "Skills",
                !in_project && tab == WsTab::Skills,
                WsTab::Skills,
            ));
        let library = tab_btn(
            "nav-library",
            "tab-library",
            "App library",
            !in_project && tab == WsTab::Library,
            WsTab::Library,
        );
        // The app's, not the workspace's: there whether or not the workspace loads.
        let integrations = tab_btn(
            "nav-integrations",
            "tab-integrations",
            "Integrations",
            !in_project && tab == WsTab::Integrations,
            WsTab::Integrations,
        );
        let open = self.popup == Some(Popup::Workspaces);
        let trigger = crate::home_ui::popover_trigger(
            div()
                .id("ws-switch")
                .relative()
                .child(crate::debug_control::target("ws-switch"))
                .h(px(32.))
                .pl(px(6.))
                .pr(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(8.))
                .hover(|s| s.bg(theme::hover()))
                .when(open, |d| d.bg(theme::hover()))
                .child(self.workspace_mark(
                    self.current().map(|e| e.path.as_path()),
                    w.as_ref(),
                    22.,
                ))
                .child(
                    div()
                        .max_w(px(if compact { 120. } else { 220. }))
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(name.clone()),
                )
                .child(theme::icon("chevron-down", 12.).text_color(theme::muted())),
            self,
            window,
            cx,
            (
                "Workspace",
                "ws-switch",
                format!("Switch workspace: {name}"),
                Some(open),
            ),
            |this, window, cx| this.press_popup_trigger(Popup::Workspaces, "ws-switch", window, cx),
        );
        let menu = open.then(|| self.workspace_menu(window, cx));
        // The popup is placed by the trigger's box, here 7 px wider on the left (moved left
        // by what is between the menu's edge and a row's mark: border 1, padding 4, the row's
        // 8, less the switch's own 6), so the rows' marks line up under the switch's.
        let switch = div().child(
            self.strip_popover(
                Popup::Workspaces,
                "ws-switch-popover",
                menu,
                trigger.into_any_element(),
                cx,
            )
            .ml(px(-7.))
            .pl(px(7.)),
        );
        let inbox = (!waiting.is_empty()).then(|| {
            let trigger = crate::home_ui::popover_trigger(
                div()
                    .id("waiting")
                    .relative()
                    .child(crate::debug_control::target("waiting"))
                    .h(px(28.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(8.))
                    .bg(theme::warn_bg())
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::warn())
                    .child(div().size(px(6.)).rounded_full().bg(theme::warn()))
                    .child(format!("{} waiting", waiting.len())),
                self,
                window,
                cx,
                (
                    "Workspace",
                    "waiting",
                    "Waiting for you",
                    Some(self.popup == Some(Popup::Waiting)),
                ),
                |this, window, cx| this.press_popup_trigger(Popup::Waiting, "waiting", window, cx),
            );
            let menu = (self.popup == Some(Popup::Waiting)).then(|| self.waiting_popup(window, cx));
            div().child(
                self.strip_popover(
                    Popup::Waiting,
                    "waiting-popover",
                    menu,
                    trigger.into_any_element(),
                    cx,
                )
                .anchor(gpui::Anchor::TopRight),
            )
        });
        div()
            .id("strip")
            .flex_none()
            .h(px(STRIP_H))
            // The strip is the window's title bar: a double-click on an empty spot zooms or
            // minimizes as the system settings say (only there: see the controls below).
            .on_click(|ev, window, _| {
                if ev.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
            .pl(px(LIGHTS))
            // The App library tab, filled when open, keeps the page's margin from the edge.
            .pr(px(16.))
            .flex()
            .items_center()
            .gap(px(12.))
            .bg(theme::surface())
            .border_b_1()
            .border_color(theme::border())
            // Its controls hide the strip behind them from the pointer: a double-click on the
            // workspace menu, a tab (each one: the row of tabs fills the strip) or the waiting
            // questions is theirs, not the title bar's.
            .child(switch.occlude())
            .when(w.is_some(), |d| {
                d.child(div().flex_none().w(px(1.)).h(px(20.)).bg(theme::border()))
            })
            // A workspace that does not load has no pages to go to.
            .child(if w.is_some() { tabs } else { div().flex_1() })
            .children(inbox.map(|i| i.occlude()))
            // What is the app's, apart from the workspace's own pages: at the far right.
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .when(w.is_some(), |d| d.child(library))
                    .child(integrations),
            )
            .into_any_element()
    }

    /// The workspace menu: every workspace, what the agent knows, a new one.
    fn workspace_menu(&mut self, window: &gpui::Window, cx: &mut Context<Self>) -> AnyElement {
        let current = self.selected;
        let rows: Vec<AnyElement> = self
            .entries
            .iter()
            .map(|e| (e.name(), e.path.clone(), e.projects.len()))
            .collect::<Vec<_>>()
            .into_iter()
            .enumerate()
            .map(|(i, (name, dir, count))| {
                let path = crate::running::canonical(&dir);
                let waiting = self.running.read(cx).waiting(Some(&dir)).len();
                let fact = if waiting > 0 {
                    format!("{waiting} waiting")
                } else {
                    crate::theme::count(count, "project")
                };
                let on = i == current;
                let square =
                    self.workspace_mark(Some(&dir), self.entries[i].workspace.as_ref(), 22.);
                let row = crate::home_ui::workspace_row(i, &path, &name, &fact, on, square);
                crate::home_ui::control(
                    row,
                    self,
                    window,
                    cx,
                    (
                        "Workspace menu",
                        format!("ws-menu:{i}"),
                        format!("{name}, {fact}"),
                        Some(on),
                    ),
                    move |this, _, cx| {
                        this.popup = None;
                        this.open_workspace(i, WsTab::Projects);
                        cx.notify();
                    },
                )
                .into_any_element()
            })
            .collect();
        let action = |id: &'static str, icon: Option<&'static str>, label: String| {
            div()
                .id(id)
                .relative()
                .child(crate::debug_control::target(id))
                .flex_none()
                .h(px(32.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(6.))
                .text_size(px(12.5))
                .hover(|s| s.bg(theme::hover()))
                .child(
                    div()
                        .flex_none()
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(match icon {
                            Some(icon) => theme::icon(icon, 14.).text_color(theme::fg()),
                            None => crate::home_ui::mark(14.),
                        }),
                )
                .child(label)
        };
        let trap = self
            .control_focus
            .entry("workspace-menu-focus".into())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        div()
            .id("ws-menu")
            .menu_trap("ws-menu", &trap)
            .w(px(300.))
            .max_h(px(480.))
            .overflow_y_scroll()
            .p(px(4.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .rounded(px(12.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .children(rows)
            .child(div().flex_none().my(px(3.)).h(px(1.)).bg(theme::border()))
            .child(crate::home_ui::control(
                action(
                    "ws-menu-settings",
                    Some("settings"),
                    "Workspace settings".into(),
                ),
                self,
                window,
                cx,
                (
                    "Workspace menu",
                    "ws-menu-settings",
                    "Workspace settings",
                    None,
                ),
                |this, _, cx| {
                    this.popup = None;
                    let i = this.selected;
                    this.open_workspace(i, WsTab::Overview);
                    cx.notify();
                },
            ))
            .child(crate::home_ui::control(
                action("ws-menu-new", None, "New workspace from a link…".into()),
                self,
                window,
                cx,
                (
                    "Workspace menu",
                    "ws-menu-new",
                    "New workspace from a link…",
                    None,
                ),
                |this, _, cx| {
                    this.popup = None;
                    this.leave_project();
                    this.screen = Screen::Welcome;
                    cx.notify();
                },
            ))
            .child(crate::home_ui::control(
                action(
                    "ws-menu-open",
                    Some("ws-folder"),
                    "Open a workspace folder…".into(),
                ),
                self,
                window,
                cx,
                (
                    "Workspace menu",
                    "ws-menu-open",
                    "Open a workspace folder…",
                    None,
                ),
                |this, _, cx| {
                    this.popup = None;
                    this.open_other(cx);
                    cx.notify();
                },
            ))
            .into_any_element()
    }

    /// "Waiting for you": the agent's questions in this workspace, answered here; the rest goes on.
    fn waiting_popup(&mut self, window: &gpui::Window, cx: &mut Context<Self>) -> AnyElement {
        let mut col = div().flex().flex_col().gap(px(6.)).child(
            div()
                .px(px(4.))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .child("Waiting for you"),
                )
                .child(note("The agent goes on with the rest")),
        );
        for (qi, w) in self.all_waiting(cx).into_iter().enumerate() {
            let Waiting {
                asker,
                place,
                question: q,
            } = w;
            let mut choices = div().flex().flex_wrap().items_center().gap(px(6.));
            for (i, ch) in q.choices.iter().enumerate() {
                let (label, id, asker) = (ch.label.clone(), q.id, asker.clone());
                choices = choices.child(crate::home_ui::control(
                    crate::home_ui::answer_area(
                        format!("waiting:{qi}:{i}"),
                        ch.label.clone(),
                        i == 0,
                    ),
                    self,
                    window,
                    cx,
                    (
                        "Waiting",
                        format!("waiting:{qi}:{i}"),
                        ch.label.clone(),
                        None,
                    ),
                    move |this, _, cx| {
                        this.running
                            .update(cx, |r, cx| r.answer(&asker, id, &label, cx));
                        cx.notify();
                    },
                ));
            }
            let open = asker.project().map(std::path::Path::to_path_buf);
            col = col.child(
                div()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .rounded(px(6.))
                    .bg(theme::card())
                    .child(
                        div()
                            .id(SharedString::from(format!("waiting-open-{qi}")))
                            .text_size(px(11.))
                            .text_color(theme::muted())
                            .hover(|s| s.text_color(theme::fg()))
                            .child(place)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                // The keys go to the page that opens (Space plays a Preview),
                                // not back to the trigger.
                                window.focus(&this.focus, cx);
                                this.popup = None;
                                if let Some(p) = &open {
                                    this.open_screen(p, window, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(18.))
                            .child(q.text.clone()),
                    )
                    .child(choices),
            );
        }
        let trap = self
            .control_focus
            .entry("waiting-menu-focus".into())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        div()
            .id("waiting-menu")
            .menu_trap("waiting-menu", &trap)
            .w(px(360.))
            .max_h(px(520.))
            .overflow_y_scroll()
            .p(px(6.))
            .rounded(px(12.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .child(col)
            .into_any_element()
    }
}
