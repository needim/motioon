//! The start window's pages: Welcome, Workspaces ("What are we making?"), a workspace's
//! sidebar, and its Overview, Projects and Design system pages. Drawn after the design
//! canvas "motioon design system" with the editor's tokens.

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};

use crate::home::{Home, WsTab, short};
use crate::home_data::State;
use crate::home_data::{ProjectInfo, brand_look};
use crate::home_ui::{self, Kind, Lines, btn, note, panel, sparkle, swatch, title};
use crate::theme;

/// The sample brand's colors in the onboarding's drawing of a brand board: its primary and
/// accent (shown as swatches and as the hex an agent would read off a site).
const SAMPLE_PRIMARY: u32 = 0xff5a36;
const SAMPLE_ACCENT: u32 = 0xff7a2e;

/// A sample color as the brand board writes it.
fn sample_hex(c: u32) -> String {
    format!("#{c:06X}")
}

/// What the Projects page holds while the window is open.
#[derive(Default)]
pub(crate) struct ProjectsPage {
    /// The projects shown: all, or those in one state.
    pub(crate) filter: Option<State>,
    pub(crate) scroll: gpui::ScrollHandle,
}

impl Home {
    fn error_line(&self) -> Option<AnyElement> {
        self.error.as_ref().map(|e| {
            div()
                .relative()
                .child(crate::debug_control::target("home-error"))
                .text_size(px(12.))
                .text_color(theme::danger_text())
                .child(e.clone())
                .into_any_element()
        })
    }

    // ---- Welcome ----

    pub(crate) fn welcome(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // Opened from a workspace's menu ("New workspace from a link"): a way back to it.
        // At the top left, with the workspace's mark: where the window came from.
        // One that does not load is gone back to as well (its page says why).
        let back = self
            .current()
            .map(|e| (e.path.clone(), e.workspace.clone(), e.name()))
            .map(|(dir, w, name)| {
                div()
                    .id("welcome-back")
                    .relative()
                    .child(crate::debug_control::target("welcome-back"))
                    .h(px(32.))
                    .pl(px(4.))
                    .pr(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(8.))
                    .hover(|s| s.bg(theme::hover()))
                    .occlude()
                    .child(theme::icon("chevron-left", 13.).text_color(theme::muted()))
                    .child(self.workspace_mark(Some(&dir), w.as_ref(), 22.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("Back to {name}")),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let i = this.selected;
                        this.open_workspace(i, WsTab::Projects);
                        cx.notify();
                    }))
                    .into_any_element()
            });
        // Its menu opens just under it, over the page.
        let agent = self.agent_button(true, cx);
        let (input, go_id, go_label): (
            gpui::Entity<gpui_kit::component::input::InputState>,
            &'static str,
            &'static str,
        ) = if self.name_only {
            (self.name.clone(), "welcome-create", "Make the workspace")
        } else {
            (self.link.clone(), "welcome-draft", "Draft the brand")
        };
        let focus_input = input.clone();
        // Nothing to make a workspace from yet: the button says so instead of an error after.
        let empty = input.read(cx).value().trim().is_empty();
        let entry = div().relative().child(
            div()
                .id(if self.name_only {
                    "welcome-name"
                } else {
                    "welcome-link"
                })
                .relative()
                .child(crate::debug_control::target(if self.name_only {
                    "welcome-name"
                } else {
                    "welcome-link"
                }))
                .p(px(6.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .rounded(px(12.))
                .bg(theme::surface())
                .border_1()
                .border_color(theme::focus_ring())
                .cursor_text()
                .on_click(move |_, window, cx| {
                    window.focus(&gpui::Focusable::focus_handle(focus_input.read(cx), cx), cx)
                })
                .child(
                    div()
                        .pl(px(8.))
                        .pr(px(4.))
                        .h(px(36.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(home_ui::mark(15.))
                        .child(div().flex_1().min_w_0().child(
                            crate::kit_field::input(&input, 14.).aria_label(if self.name_only {
                                "Brand name"
                            } else {
                                "Brand link"
                            }),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().relative().child(agent))
                        .child(div().flex_1())
                        .child({
                            use gpui_kit::component::{
                                Disableable as _, Sizable as _, button::ButtonVariants as _,
                            };
                            gpui_kit::component::button::Button::new(go_id)
                                .primary()
                                .small()
                                .label(go_label)
                                .disabled(empty)
                                .when(empty, |b| {
                                    b.tooltip(if self.name_only {
                                        "Type the brand's name first"
                                    } else {
                                        "Paste a link to the brand's site or a social page first"
                                    })
                                })
                                .relative()
                                .child(crate::debug_control::target(go_id))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if this.name_only {
                                        this.create_from_name(window, cx);
                                    } else {
                                        this.create_from_link(window, cx);
                                    }
                                    cx.notify();
                                }))
                        }),
                ),
        );
        // Commands of the app, not web pages: quiet buttons, not links.
        let link = |id: &'static str, label: &'static str| home_ui::ghost_btn(id, label);
        let dot = || div().flex_none().text_color(theme::faint()).child("·");
        // What happens next, each step with a small picture of it.
        let pic = |content: gpui::Div| {
            div()
                .h(px(96.))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(12.))
                .bg(theme::surface())
                .child(content)
        };
        let sw = |c: u32| {
            div()
                .flex_none()
                .size(px(22.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme::border())
                .bg(gpui::rgb(c))
        };
        let read = pic(div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(6.))
            .child(
                div()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(theme::raised())
                    .font_family(theme::MONO)
                    .text_size(px(10.5))
                    .text_color(theme::muted())
                    .child("acme.example"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(sw(SAMPLE_PRIMARY))
                    .child(sw(theme::DARK_GROUND))
                    .child(sw(theme::LIGHT_GROUND))
                    .child(
                        div()
                            .size(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme::border())
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .child("Aa"),
                    ),
            ));
        // The welcome's pictures show an example brand: its oranges and its paper are the
        // example's content, not the app's colors, so they are written out (not theme roles).
        let ask = pic(div()
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .rounded(px(8.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .child(home_ui::mark(11.))
                    .child("Which orange is the brand?"),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .h(px(22.))
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .rounded(px(6.))
                            .bg(theme::card())
                            .border_1()
                            .border_color(theme::accent())
                            .font_family(theme::MONO)
                            .text_size(px(10.5))
                            .child(
                                div()
                                    .size(px(10.))
                                    .rounded(px(3.))
                                    .bg(gpui::rgb(SAMPLE_PRIMARY)),
                            )
                            .child(sample_hex(SAMPLE_PRIMARY)),
                    )
                    .child(
                        div()
                            .h(px(22.))
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .rounded(px(6.))
                            .bg(theme::card())
                            .font_family(theme::MONO)
                            .text_size(px(10.5))
                            .text_color(theme::muted())
                            .child(
                                div()
                                    .size(px(10.))
                                    .rounded(px(3.))
                                    .bg(gpui::rgb(SAMPLE_ACCENT)),
                            )
                            .child(sample_hex(SAMPLE_ACCENT)),
                    ),
            ));
        let board = pic(div()
            .w(px(120.))
            .h(px(68.))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .rounded(px(6.))
            .bg(theme::light_ground())
            .text_color(theme::dark_ground())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(9.))
                            .font_weight(FontWeight::BOLD)
                            .child("ACME"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .size(px(8.))
                                    .rounded(px(3.))
                                    .bg(gpui::rgb(SAMPLE_PRIMARY)),
                            )
                            .child(div().size(px(8.)).rounded(px(3.)).bg(theme::dark_ground())),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(px(14.))
                    .font_weight(FontWeight::BOLD)
                    .child("Make it move."),
            )
            .child(div().flex_1())
            .child(
                div()
                    .h(px(3.))
                    .w(px(48.))
                    .rounded(px(2.))
                    .bg(gpui::rgb(SAMPLE_PRIMARY)),
            ));
        let steps: [(gpui::Div, &str, &str, &str); 3] = [
            (
                read,
                "01",
                "It reads the brand",
                "Colors, fonts, logos and the way the brand talks, from the pages you give it.",
            ),
            (
                ask,
                "02",
                "It asks what it cannot decide",
                "Two oranges on the site, no dark logo: a short question instead of a guess.",
            ),
            (
                board,
                "03",
                "You both judge one board",
                "Colors, type, logo and a sample title. Change it by saying so.",
            ),
        ];
        let mut row = div().w_full().flex().items_start().gap(px(8.));
        for (i, (picture, n, head, body)) in steps.into_iter().enumerate() {
            if i > 0 {
                row = row.child(
                    div()
                        .flex_none()
                        .h(px(96.))
                        .flex()
                        .items_center()
                        .child(theme::icon("chevron-right", 14.).text_color(theme::faint())),
                );
            }
            row = row.child(
                div()
                    .flex_1()
                    .flex_basis(px(0.))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(picture)
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(8.))
                            .child(
                                div()
                                    .font_family(theme::MONO)
                                    .text_size(px(11.))
                                    .text_color(theme::accent_text())
                                    .child(n),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(head),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(theme::muted())
                            .child(body),
                    ),
            );
        }
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .h(px(48.))
                    .pl(px(crate::home_shell::LIGHTS + 12.))
                    .pr(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .bg(theme::surface())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(match back {
                        Some(back) => back,
                        None => div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child("motioon").into_any_element(),
                    }),
            )
            .child(div().flex_1().min_h_0().child(crate::home_ui::scrolling(
                "welcome",
                div()
                    .min_h_full()
                    .pt(px(48.))
                    .px(px(24.))
                    .pb(px(72.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(40.))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(640.))
                            .flex()
                            .flex_col()
                            .gap(px(20.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(home_ui::mark(36.).mb(px(6.)))
                                    .child(div().flex().gap(px(7.)).text_size(px(26.)).line_height(px(32.)).font_weight(FontWeight::SEMIBOLD).child("Which").child(div().text_color(theme::accent()).child("brand")).child("are we making videos for?"))
                                    .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(theme::muted()).text_center().child("A workspace holds a brand: its colors, type, motion, sound and media, and every video made with them."))
                                    .child(div().text_size(px(12.5)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).child(if self.name_only { "Name it, and set the brand later." } else { "Paste a link and the agent drafts it." })),
                            )
                            .child(entry)
                            .children(self.error_line())
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .justify_center()
                                    .items_center()
                                    .gap(px(8.))
                                    .text_size(px(12.))
                                    .text_color(theme::muted())
                                    .child(if self.name_only { "Have a link?" } else { "No link?" })
                                    .child(link("welcome-name-only", if self.name_only { "Start from a link" } else { "Start with a name" }).on_click(cx.listener(|this, _, _, cx| {
                                        this.name_only = !this.name_only;
                                        this.error = None;
                                        cx.notify();
                                    })))
                                    .child(dot())
                                    .child(link("welcome-open", "Open a workspace folder").on_click(cx.listener(|this, _, _, cx| this.open_other(cx))))
                                    .child(dot())
                                    .child(link("welcome-open-project", "Open a project on its own").on_click(cx.listener(|this, _, _, cx| this.open_other(cx)))),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .max_w(px(860.))
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .child(div().flex().items_center().gap(px(12.)).child(div().flex_none().text_size(px(11.5)).text_color(theme::muted()).child("What happens next")).child(div().flex_1().h(px(1.)).bg(theme::border())))
                            .child(row),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(11.5))
                            .text_color(theme::faint())
                            .child(format!("Workspaces are folders on this Mac, in {}.", short(&self.location)))
                            .child(
                                home_ui::ghost_btn("welcome-location", "Change…")
                                    .on_click(cx.listener(|this, _, _, cx| this.choose_location(cx))),
                            ),
                    ),
            )))
            .into_any_element()
    }

    // ---- Projects ----

    /// "New project": the bar's next words make a new video.
    pub(crate) fn new_project(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.bar.new_video = true;
        window.focus(
            &gpui::Focusable::focus_handle(self.bar.input.read(cx), cx),
            cx,
        );
    }

    pub(crate) fn projects_tab(
        &mut self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let infos = self.project_infos(cx);
        if infos.is_empty() {
            return self.first_video(cx);
        }
        let ground = self
            .current()
            .and_then(|e| e.workspace.as_ref())
            .map(|w| brand_look(&w.design_system))
            .unwrap_or((theme::raised(), Vec::new(), None));
        let filter = self.projects.filter;
        let filters: [(Option<State>, &str); 4] = [
            (None, "All"),
            (Some(State::Storyboard), "Storyboard"),
            (Some(State::Building), "Building"),
            (Some(State::Ready), "Ready"),
        ];
        let seg = home_ui::seg("project-filter")
            .focus_on_press(&self.focus)
            .children(filters.map(|(f, label)| {
                home_ui::seg_item(format!("filter-{label}"), label, filter == f).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.projects.filter = f;
                        cx.notify();
                    }),
                )
            }));
        let mut cards: Vec<AnyElement> = Vec::new();
        let shown: Vec<ProjectInfo> = infos
            .into_iter()
            .filter(|i| {
                filter.is_none_or(|f| {
                    f == i.state || (f == State::Building && i.state == State::NeedsYou)
                })
            })
            .collect();
        let empty = shown.is_empty();
        for (i, info) in shown.into_iter().enumerate() {
            cards.push(self.project_card(i, &info, &ground, window, cx));
        }
        let grid = home_ui::columns(4, 16., cards);
        div()
            .size_full()
            .flex()
            .flex_col()
            .pt(px(4.))
            .child(
                home_ui::page_header("Projects")
                    .child(div().flex_1())
                    .child(seg)
                    .child(
                        btn("projects-new", "New project", Kind::Secondary).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.new_project(window, cx);
                                cx.notify();
                            },
                        )),
                    ),
            )
            .children(
                self.error_line()
                    .map(|e| div().px(px(24.)).pb(px(12.)).child(e)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(crate::home_ui::scrolling_with(
                        "projects-grid",
                        &self.projects.scroll,
                        div()
                            .px(px(24.))
                            .pb(px(16.))
                            .when(empty, |d| d.child(note("No project is here right now.")))
                            .child(grid),
                    )),
            )
            .into_any_element()
    }

    /// A workspace with no video yet: its brand as drafted, starts to pick, and what to bring in.
    fn first_video(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(w) = self.current().and_then(|e| e.workspace.clone()) else {
            return div()
                .child(note("The workspace's folder is missing."))
                .into_any_element();
        };
        let (ground, colors, family) = brand_look(&w.design_system);
        let (primary, _) = crate::home_data::brand_mark(&w.design_system);
        let ink = theme::ink_on(ground);
        let fonts = w.design_system.fonts.iter().map(|f| f.family.clone()).fold(
            Vec::<String>::new(),
            |mut v, f| {
                if !v.contains(&f) {
                    v.push(f);
                }
                v
            },
        );
        let has_brand = !w.design_system.colors.is_empty() || !w.design_system.fonts.is_empty();
        let motion = [w.motion.easing.clone(), w.sound.music.clone()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let sep = || div().flex_none().w(px(1.)).h(px(20.)).bg(theme::border());
        let face =
            |d: gpui::Div| d.when_some(family.clone(), |d, f| d.font_family(SharedString::from(f)));
        let source_summary = w.links.first().map(|link| {
            let host = link
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_start_matches("www.")
                .split('/')
                .next()
                .unwrap_or(link);
            match w.links.len() {
                1 => format!("Drafted from {host}"),
                n => format!("Drafted from {host} + {}", n - 1),
            }
        });
        let brand = div()
            .flex_none()
            .w_full()
            .max_w(px(860.))
            .h(px(56.))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(16.))
            .rounded(px(12.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .child(self.workspace_mark(self.current().map(|e| e.path.as_path()), Some(&w), 28.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(if has_brand {
                                format!("{} brand is ready", w.name)
                            } else {
                                format!("{} has no brand yet", w.name)
                            }),
                    )
                    .child(
                        div()
                            .id("first-brand-sources")
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .when(!w.links.is_empty(), |d| {
                                d.tooltip(theme::tooltip(w.links.join("\n")))
                            })
                            .child(source_summary.unwrap_or_else(|| {
                                "Set it by hand, or ask the agent below".into()
                            })),
                    ),
            )
            .when(!colors.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .children(colors.iter().take(4).map(|c| {
                            swatch(*c, 18.)
                                .rounded(px(4.))
                                .border_1()
                                .border_color(theme::border())
                        })),
                )
            })
            .when(!fonts.is_empty() && self.window_w >= 640., |d| {
                d.child(sep())
                    .child(
                        face(
                            div()
                                .flex_none()
                                .text_size(px(15.))
                                .font_weight(FontWeight::BOLD),
                        )
                        .child("Aa"),
                    )
                    .child(
                        div()
                            .flex_shrink(1.)
                            .min_w_0()
                            .max_w(px(180.))
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child(fonts.join(", ")),
                    )
            })
            .when(!motion.is_empty() && self.window_w >= 920., |d| {
                d.child(sep()).child(
                    div()
                        .flex_shrink(1.)
                        .min_w_0()
                        .max_w(px(180.))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child(motion),
                )
            })
            .child(
                home_ui::ghost_btn(
                    "first-review",
                    if has_brand { "Review" } else { "Set it up" },
                )
                .flex_none()
                .text_size(px(12.))
                .pl(px(6.))
                .on_click(cx.listener(|this, _, _, cx| {
                    let i = this.selected;
                    this.open_workspace(i, WsTab::Design);
                    cx.notify();
                })),
            );
        let link = w
            .links
            .first()
            .map(|l| {
                l.trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_start_matches("www.")
                    .trim_end_matches('/')
                    .to_string()
            })
            .unwrap_or_default();
        let upper = w.name.to_uppercase();
        // Three starts, each drawn in the brand: a tall teaser, a wide announcement, a square sting.
        let tall = face(
            div()
                .w(px(104.))
                .h(px(184.))
                .p(px(10.))
                .flex()
                .flex_col()
                .justify_between()
                .rounded(px(6.))
                .bg(ink)
                .text_color(ground),
        )
        .child(
            div()
                .text_size(px(8.))
                .font_weight(FontWeight::BOLD)
                .child(upper.clone()),
        )
        .child(
            div()
                .text_size(px(17.))
                .line_height(px(18.))
                .font_weight(FontWeight::BOLD)
                .child("Editing is slow."),
        )
        .child(div().h(px(3.)).w(px(36.)).rounded(px(2.)).bg(primary));
        let wide = face(
            div()
                .relative()
                .w(px(224.))
                .h(px(126.))
                .p(px(12.))
                .flex()
                .flex_col()
                .justify_between()
                .rounded(px(6.))
                .bg(ground)
                .text_color(ink),
        )
        .child(crate::debug_control::target("first-announcement"))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(8.))
                        .font_weight(FontWeight::BOLD)
                        .lines(2, 10.)
                        .child(crate::debug_control::target("first-announcement-brand"))
                        .child(upper),
                )
                .child(div().flex_none().size(px(8.)).rounded_full().bg(primary)),
        )
        .child(
            div()
                .text_size(px(18.))
                .line_height(px(19.))
                .font_weight(FontWeight::BOLD)
                .child("New: one edit, every format."),
        )
        .child(div().text_size(px(9.)).opacity(0.6).child(link));
        let initial: String = w
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_default();
        let square = div()
            .size(px(124.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .bg(primary)
            .child(
                face(
                    div()
                        .size(px(56.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(12.))
                        .bg(ground)
                        .text_color(ink)
                        .text_size(px(30.))
                        .font_weight(FontWeight::BOLD),
                )
                .child(initial),
            );
        let starts: [(gpui::Div, &str, &str, &str, &str); 3] = [
            (
                tall,
                "Launch film",
                "15s",
                "Reels, Shorts · 9:16",
                "A 15s launch film: one continuous take where every scene grows out of the last, our product doing the one thing it is for, and the sign-up growing out of the final shape, with something changing on every beat",
            ),
            (
                wide,
                "Product in motion",
                "20s",
                "YouTube, site · 16:9",
                "A 20s product film: our newest feature at work, a cursor using the real product while the camera pushes into each moment that matters, cut to the music, one proof, then the call to action",
            ),
            (
                square,
                "Brand sting",
                "4s",
                "Any format · 1:1",
                "A 4s brand sting: one shape from our logo springs in on the beat and morphs into the full mark, with our sound and no fade-in",
            ),
        ];
        let cards = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .children(
                starts
                    .into_iter()
                    .enumerate()
                    .map(|(i, (pic, name, len, fmt, ask))| {
                        let ask = ask.to_string();
                        div()
                            .id(SharedString::from(format!("first-{i}")))
                            .relative()
                            .child(crate::debug_control::target(format!("first:{i}")))
                            .flex_none()
                            .w(px(252.))
                            .p(px(10.))
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .rounded(px(12.))
                            .bg(theme::surface())
                            .border_1()
                            .border_color(theme::border())
                            .hover(|s| s.border_color(theme::control_border()))
                            .child(
                                div()
                                    .h(px(188.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(8.))
                                    .bg(theme::bg())
                                    .child(pic),
                            )
                            .child(
                                div()
                                    .px(px(2.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(name),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::MONO)
                                                    .text_size(px(11.))
                                                    .text_color(theme::muted())
                                                    .child(len),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(theme::muted())
                                            .child(fmt),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.start_video(ask.clone(), Vec::new(), window, cx);
                                cx.notify();
                            }))
                    }),
            );
        let link = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .relative()
                .child(crate::debug_control::target(id))
                .flex_none()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::fg2())
                .underline()
                .hover(|s| s.text_color(theme::fg()))
                .child(label)
        };
        let dot = || div().flex_none().text_color(theme::faint()).child("·");
        crate::home_ui::scrolling(
            "first",
            div()
                .min_h_full()
                .p(px(24.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(28.))
                .child(brand)
                .child(div().flex().flex_col().items_center().gap(px(6.)).child(div().text_size(px(22.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child("What is the first video?")).child(div().text_size(px(12.5)).line_height(px(18.)).text_color(theme::muted()).child("Pick a start and the agent writes the storyboard, or describe your own below.")))
                .children(self.error_line())
                .child(cards)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .text_size(px(12.))
                        .text_color(theme::muted())
                        .child("Bring things in:")
                        .child(link("first-media", "Add logos, footage, music").on_click(cx.listener(|this, _, _, cx| {
                            let i = this.selected;
                            this.open_workspace(i, WsTab::Media);
                            cx.notify();
                        })))
                        .child(dot())
                        .child(link("first-components", "Fork the starter components").on_click(cx.listener(|this, _, _, cx| {
                            let i = this.selected;
                            this.open_workspace(i, WsTab::Library);
                            cx.notify();
                        })))
                        .child(dot())
                        .child(link("first-move", "Move a project in").on_click(cx.listener(|this, _, _, cx| {
                            this.open_other(cx);
                            cx.notify();
                        }))),
                ),
        )
    }

    /// "Since you were last here": what the agent changed, from the kept conversations, the
    /// newest first; a change of the conversation going on can be undone here.
    fn since_last(&mut self, workspace: &std::path::Path, cx: &mut Context<Self>) -> AnyElement {
        struct Row {
            age: String,
            text: String,
            place: String,
            undo: Option<usize>,
        }
        let mut rows: Vec<Row> = Vec::new();
        if let Some(pr) = self
            .running
            .read(cx)
            .productions()
            .find(|(p, pr)| !pr.finished() && p.starts_with(workspace))
            .map(|(p, _)| p.clone())
        {
            let name = crate::home_data::ProjectInfo::read(&pr, None).name;
            rows.push(Row {
                age: "now".into(),
                text: format!("Building {name}"),
                place: "Making the video".into(),
                undo: None,
            });
        }
        let files = crate::agent_bar::conversations(workspace);
        let live_file = self.talk(cx).and_then(|_| files.last().cloned());
        for file in files.iter().rev() {
            let age = std::fs::metadata(file)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| crate::assistant::ago(d.as_secs()))
                .unwrap_or_default();
            let live = live_file.as_ref() == Some(file);
            let entries = if live {
                self.talk(cx)
                    .map(|c| c.entries().to_vec())
                    .unwrap_or_default()
            } else {
                motioon_production::chat::read_log(file)
            };
            let mut asked = String::new();
            let mut found = Vec::new();
            for e in entries {
                match e {
                    motioon_production::chat::Entry::You(t) => {
                        asked = crate::agent_bar::shown_words(&t)
                            .lines()
                            .next()
                            .unwrap_or("")
                            .to_string()
                    }
                    motioon_production::chat::Entry::Changed {
                        label,
                        undone: false,
                        turn,
                    } => found.push(Row {
                        age: age.clone(),
                        text: asked.clone(),
                        place: format!("{} · {label}", crate::agent_bar::place_of(file)),
                        undo: turn.filter(|_| live),
                    }),
                    _ => {}
                }
            }
            rows.extend(found.into_iter().rev());
            if rows.len() >= 8 {
                break;
            }
        }
        let mut list = div().flex().flex_col();
        if rows.is_empty() {
            list = list.child(
                div()
                    .py(px(10.))
                    .border_t_1()
                    .border_color(theme::card())
                    .text_size(px(12.))
                    .text_color(theme::muted())
                    .child("Nothing yet. What the agent changes shows here."),
            );
        }
        for (i, r) in rows.into_iter().take(8).enumerate() {
            list = list.child(
                div()
                    .py(px(10.))
                    .flex()
                    .gap(px(10.))
                    .border_t_1()
                    .border_color(theme::card())
                    .child(
                        div()
                            .flex_none()
                            .w(px(72.))
                            .whitespace_nowrap()
                            .font_family(theme::MONO)
                            .text_size(px(11.))
                            .line_height(px(17.))
                            .text_color(theme::faint())
                            .child(r.age),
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
                                    .text_size(px(12.))
                                    .line_height(px(17.))
                                    .lines(2, 17.)
                                    .child(r.text),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme::muted())
                                    .child(r.place),
                            ),
                    )
                    .children(r.undo.map(|turn| {
                        home_ui::ghost_btn(format!("since-undo-{i}"), "Undo").on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.undo_turn(turn, cx);
                                cx.notify();
                            },
                        ))
                    })),
            );
        }
        div()
            // A width of its own, so its texts are measured as wide as they are drawn.
            .flex_none()
            .w(px(348.))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(12.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(title("Since you were last here"))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child("Every step can be undone"),
                    ),
            )
            .child(list)
            .into_any_element()
    }

    fn project_card(
        &mut self,
        i: usize,
        info: &ProjectInfo,
        look: &(gpui::Rgba, Vec<gpui::Rgba>, Option<String>),
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (ground, colors, family) = look;
        // Covers take turns through the brand's colors, so projects tell apart at a glance.
        let bg = if colors.len() > 1 {
            colors[i % colors.len()]
        } else {
            *ground
        };
        let path = info.path.clone();
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let doomed = path.clone();
        let card = home_ui::project_card(
            &home_ui::ProjectCard {
                stem: stem.clone(),
                name: info.name.clone(),
                cover: info.cover_text(),
                cover_bg: bg,
                family: family.clone(),
                formats: info.formats.iter().map(|(id, _, _)| id.clone()).collect(),
                state: info.state,
                scenes: info.scenes.clone(),
                note: info.note.clone(),
            },
            cx.listener(move |this, _, window, cx| {
                this.delete_project(doomed.clone(), window, cx);
            }),
        );
        home_ui::control(
            card,
            self,
            window,
            cx,
            (
                "Projects",
                format!("project:{stem}"),
                format!("{}, {}", info.name, info.state.label()),
                None,
            ),
            move |this, window, cx| {
                this.open_screen(&path, window, cx);
                // The card leaves the keyboard tree when its project opens.
                window.focus(&this.focus, cx);
                cx.notify();
            },
        )
        .into_any_element()
    }

    // ---- Overview ----

    /// A workspace on the list that does not load (its folder gone from here, its file
    /// unreadable): why, and the ways on.
    pub(crate) fn unloaded_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(entry) = self.current() else {
            return div().into_any_element();
        };
        let (name, path) = (entry.name(), entry.path.clone());
        // The path is shown under it once.
        let why = entry.error.clone().unwrap_or_default();
        let file = format!(
            "{}: ",
            path.join(motioon_model::bundle::WORKSPACE_FILE).display()
        );
        let why = why
            .strip_prefix(&file)
            .map(|w| format!("{} {w}", motioon_model::bundle::WORKSPACE_FILE))
            .unwrap_or(why);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(460.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(crate::home_ui::h1(format!("{name} can't be opened")))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(18.))
                            .text_color(theme::fg2())
                            .child(format!("Its workspace could not be read: {why}")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .font_family(theme::MONO)
                            .child(crate::home::short(&path)),
                    )
                    .child(
                        div()
                            .pt(px(6.))
                            .flex()
                            .gap(px(8.))
                            .child(
                                btn("unloaded-forget", "Remove from the list", Kind::Primary)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        // Its folder, if there is one, is left alone.
                                        motioon_model::workspace::forget(&path);
                                        this.session = None;
                                        this.end_ws_chat(cx);
                                        this.reload();
                                        match this
                                            .entries
                                            .iter()
                                            .position(|e| e.workspace.is_some())
                                        {
                                            Some(i) => this.open_workspace(i, WsTab::Projects),
                                            None if this.entries.is_empty() => {
                                                this.screen = crate::home::Screen::Welcome
                                            }
                                            None => this.open_workspace(0, WsTab::Projects),
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                btn("unloaded-open", "Open a workspace folder…", Kind::Secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_other(cx);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn overview_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let infos = self.project_infos(cx);
        let brand_call = self.empty_brand(false, cx);
        let Some(entry) = self.current() else {
            return div().into_any_element();
        };
        let Some(w) = entry.workspace.clone() else {
            return div()
                .child(note("The workspace's folder is missing."))
                .into_any_element();
        };
        let path = entry.path.clone();
        let (ground, colors, family) = brand_look(&w.design_system);
        let building = infos.iter().filter(|i| i.state == State::Building).count();
        let label = |t: &'static str| {
            div()
                .text_size(px(11.5))
                .text_color(theme::muted())
                .child(t)
        };
        let value_box = |v: String| {
            div()
                .min_h(px(32.))
                .px(px(10.))
                .py(px(7.))
                .rounded(px(8.))
                .bg(theme::card())
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(if v.is_empty() {
                            theme::faint()
                        } else {
                            theme::fg()
                        })
                        .lines(3, 18.)
                        .child(if v.is_empty() {
                            "Not said yet".to_string()
                        } else {
                            v
                        }),
                )
        };
        let pill = |t: String, mono: bool| {
            div()
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(theme::card())
                .text_size(px(if mono { 11. } else { 11.5 }))
                .when(mono, |d| d.font_family(theme::MONO))
                .child(t)
        };
        let field = |l: &'static str, v: gpui::Div| {
            div().flex().flex_col().gap(px(6.)).child(label(l)).child(v)
        };
        let links = w
            .links
            .iter()
            .map(|l| {
                l.trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_start_matches("www.")
                    .trim_end_matches('/')
                    .to_string()
            })
            .collect::<Vec<_>>();
        let knows = div()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(12.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .child(div().flex().flex_wrap().items_baseline().gap(px(8.)).child(title("What the agent knows")).child(div().text_size(px(11.5)).text_color(theme::muted()).child("Read before every storyboard")))
            .child(
                home_ui::columns(2, 12., [
                    field("About", value_box(w.about.clone())).into_any_element(),
                    field("Audience", value_box(w.audience.clone())).into_any_element(),
                    field("Platforms", div().flex().flex_wrap().items_center().gap(px(6.)).children(w.platforms.iter().map(|p| pill(p.clone(), false))).when(w.platforms.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(theme::faint()).child("None yet")))).into_any_element(),
                    field(
                        "Links the brand was read from",
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .children(links.iter().cloned().map(|l| pill(l, true)))
                            // Nothing to read again until there is a link.
                            .when(links.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(theme::faint()).child("None yet")))
                            .when(!links.is_empty(), |d| d.child(home_ui::ghost_btn("overview-reread", "Read them again").px(px(6.)).on_click(cx.listener(|this, _, _, cx| {
                                this.ws_send("Read our site and social pages again (the workspace's links) and update the brand: the design system, the guidelines and what the brand is. Say what changed.".into(), cx);
                                this.bar.sheet = crate::agent_bar::Sheet::Open;
                                cx.notify();
                            })))),
                    )
                    .into_any_element(),
                ]).mb(px(-12.)),
            );
        let stat = |id: &'static str,
                    n: String,
                    label: &'static str,
                    sub: String,
                    sub_color: gpui::Rgba,
                    tab: WsTab| {
            div()
                .id(id)
                .relative()
                .child(crate::debug_control::target(id))
                .min_w_0()
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .rounded(px(12.))
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .hover(|s| s.border_color(theme::control_border()))
                .child(
                    div()
                        .font_family(theme::MONO)
                        .text_size(px(22.))
                        .line_height(px(28.))
                        .child(n),
                )
                .child(div().text_size(px(12.5)).child(label))
                .child(div().text_size(px(11.5)).text_color(sub_color).child(sub))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let i = this.selected;
                    this.open_workspace(i, tab);
                    cx.notify();
                }))
        };
        let undescribed = w
            .media
            .iter()
            .filter(|m| m.description.trim().is_empty())
            .count();
        let ink = theme::ink_on(ground);
        let stats = home_ui::columns(
            4,
            16.,
            [
                stat(
                    "stat-projects",
                    infos.len().to_string(),
                    "Projects",
                    if building > 0 {
                        format!("{building} being built")
                    } else {
                        "None being built".into()
                    },
                    if building > 0 {
                        theme::accent_text()
                    } else {
                        theme::muted()
                    },
                    WsTab::Projects,
                )
                .into_any_element(),
                stat(
                    "stat-components",
                    w.components.len().to_string(),
                    "Components",
                    "Live in every project".into(),
                    theme::muted(),
                    WsTab::Components,
                )
                .into_any_element(),
                stat(
                    "stat-media",
                    w.media.len().to_string(),
                    "Media",
                    if undescribed > 0 {
                        format!("{undescribed} not described")
                    } else {
                        "All described".into()
                    },
                    if undescribed > 0 {
                        theme::warn()
                    } else {
                        theme::muted()
                    },
                    WsTab::Media,
                )
                .into_any_element(),
                div()
                    .id("stat-design")
                    .relative()
                    .child(crate::debug_control::target("stat-design"))
                    .min_w_0()
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded(px(12.))
                    .bg(ground)
                    .text_color(ink)
                    .border_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .when_some(family, |d, f| d.font_family(SharedString::from(f)))
                            .text_size(px(22.))
                            .line_height(px(28.))
                            .font_weight(FontWeight::BOLD)
                            .child("Aa"),
                    )
                    .child(
                        div().flex().gap(px(4.)).children(
                            colors
                                .into_iter()
                                .take(4)
                                .map(|c| swatch(c, 14.).rounded(px(4.))),
                        ),
                    )
                    .child(div().text_size(px(11.5)).child("Design system"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let i = this.selected;
                        this.open_workspace(i, WsTab::Design);
                        cx.notify();
                    }))
                    .into_any_element(),
            ],
        )
        .mb(px(-16.));
        let skills = div()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(12.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .child(div().flex().items_baseline().gap(px(8.)).child(title("Skills")).child(div().flex_1().text_size(px(11.5)).text_color(theme::muted()).child("Ways of working the agent follows. A storyboard's brief names one.")))
            .child(home_ui::columns(2, 12., w.skills.iter().map(|s| {
                let about = motioon_model::library::frontmatter(&s.text, "description").unwrap_or_default();
                let origin = crate::presentation::capitalize(&s.origin());
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .rounded(px(8.))
                    .bg(theme::card())
                    .child(div().font_family(theme::MONO).text_size(px(12.)).child(s.id.clone()))
                    .child(div().text_size(px(11.5)).line_height(px(16.)).text_color(theme::muted()).lines(2, 16.).child(format!("{about} {origin}.")))
                    .into_any_element()
            })).mb(px(-12.)))
            .when(w.skills.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(theme::muted()).child("None yet: fork one from the app library, or teach the agent one in the bar.")));
        let reveal = path.clone();
        let since = self.since_last(&path, cx);
        let title_el = self.editable_title(
            crate::home_design::Field::WorkspaceName,
            w.name.clone(),
            "overview-title",
            (self.window_w - 300.).clamp(120., 320.),
            cx,
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .pt(px(4.))
            .child(
                div()
                    .flex_none()
                    .px(px(24.))
                    .pt(px(20.))
                    .pb(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(self.workspace_mark(
                        self.current().map(|e| e.path.as_path()),
                        Some(&w),
                        32.,
                    ))
                    .child(
                        div()
                            .flex_shrink(1.)
                            .min_w_0()
                            .flex()
                            .items_baseline()
                            .gap(px(10.))
                            .child(title_el)
                            .child(
                                div()
                                    .min_w_0()
                                    .font_family(theme::MONO)
                                    .text_size(px(11.))
                                    .text_color(theme::muted())
                                    .lines(1, 16.)
                                    .child(crate::home::short_tail(&path, 64)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        btn("overview-finder", "Show in Finder", Kind::Secondary)
                            .on_click(move |_, _, _| crate::system::reveal(&reveal)),
                    )
                    .child(
                        btn("overview-delete", "Delete workspace…", Kind::Ghost).on_click(
                            cx.listener(|this, _, window, cx| {
                                let i = this.selected;
                                this.delete_workspace(i, window, cx);
                            }),
                        ),
                    ),
            )
            .child(
                div().flex_1().min_h_0().child(crate::home_ui::scrolling(
                    "overview",
                    div()
                        .px(px(24.))
                        .pb(px(16.))
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap(px(16.))
                        .child(
                            div()
                                .flex_grow(1.)
                                .flex_basis(px(520.))
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(16.))
                                .children(self.error_line())
                                .children(brand_call)
                                .child(knows)
                                .child(stats)
                                .child(skills),
                        )
                        .child(since),
                )),
            )
            .into_any_element()
    }

    /// While the workspace knows nothing of its brand: what to do about it, first on the page.
    pub(crate) fn empty_brand(
        &self,
        on_design: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let w = self.current()?.workspace.as_ref()?;
        let empty = w.design_system.colors.is_empty()
            && w.design_system.fonts.is_empty()
            && w.about.trim().is_empty();
        empty.then(|| {
            panel()
                .p(px(16.))
                .flex()
                .items_center()
                .gap(px(16.))
                .bg(theme::accent_bg())
                .border_color(theme::accent())
                .child(sparkle(16.).flex_none())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(title("This workspace has no brand yet"))
                        .child(note(if on_design {
                            "The assistant can draft the colors, type, motion and voice from the brand's site, asking what it cannot tell. Or set them yourself below."
                        } else {
                            "The assistant can draft the colors, type, motion and voice from the brand's site, asking what it cannot tell. Or set them yourself on the Design system page."
                        })),
                )
                .child(btn("brand-draft", "Draft it with the assistant", Kind::Primary).flex_none().on_click(cx.listener(|this, _, _, cx| {
                    this.ws_send("Help me set up this workspace's brand. Ask me for its site or social pages first if the workspace has no links, then draft the design system (colors, type, motion, sound), the guidelines and what the brand is, and show me the brand board.".into(), cx);
                    this.bar.sheet = crate::agent_bar::Sheet::Open;
                    cx.notify();
                })))
                .when(!on_design, |d| {
                    d.child(btn("brand-by-hand", "Set it by hand", Kind::Secondary).flex_none().on_click(cx.listener(|this, _, _, cx| {
                        let i = this.selected;
                        this.open_workspace(i, WsTab::Design);
                        cx.notify();
                    })))
                })
                .into_any_element()
        })
    }

    // ---- Design system ----

    pub(crate) fn design_tab(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let from = self
            .current()
            .and_then(|e| e.workspace.as_ref())
            .and_then(|w| w.links.first().cloned())
            .map(|l| {
                l.trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_start_matches("www.")
                    .trim_end_matches('/')
                    .to_string()
            });
        let undo = self.workspace_undo_label();
        let scroll = self.brand.scroll.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .pt(px(4.))
            .child(
                home_ui::page_header("Design system")
                    .child(note(match from {
                        Some(f) => format!("Drafted from {f} · every project follows it live"),
                        None => "Every project follows it live".to_string(),
                    }))
                    .child(div().flex_1())
                    .children(undo.map(|label| {
                        btn("ds-undo", "Undo", Kind::Secondary)
                            .tooltip(theme::tooltip(format!("Undo: {label}")))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.undo_workspace();
                                cx.notify();
                            }))
                    })),
            )
            .children(
                self.error_line()
                    .map(|e| div().px(px(24.)).pb(px(12.)).child(e)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(crate::home_ui::scrolling_with(
                        "design",
                        &scroll,
                        div()
                            .px(px(24.))
                            .pb(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .children(self.empty_brand(true, cx))
                            .child(self.design_view(window, cx)),
                    )),
            )
            .into_any_element()
    }
}
