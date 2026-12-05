//! The component gallery (`motioon-editor --gallery`): every control the start window is
//! built from, in each of its kinds and states, in one window. A person looks at them side
//! by side in the light and dark looks; the scenarios drive it through the control file and
//! take its picture; the tests below press each one with the pointer and the keys, as
//! gpui-kit's UI integration tests do, to show that it runs, takes the focus from Tab and not
//! from a press, and that a disabled one does nothing.
//!
//! Each control has an id of its own (`gallery-…`), and the line at the foot names the last
//! one that ran (`gallery-pressed`).

use gpui::{AnyElement, App, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::slider::SliderState;
use gpui_kit::component::{
    WindowExt as _,
    input::{InputState, TextareaState},
    notification::{Notification, NotificationType},
};

use crate::home_data::{Built, StripScene};
use crate::home_ui::{self, Kind};
use crate::theme;

/// The gallery's window: what was pressed last and the choices made in it.
pub struct Gallery {
    /// The window's own focus, where Tab starts from (as the start window's).
    focus: gpui::FocusHandle,
    pressed: Option<SharedString>,
    segment: usize,
    fill: usize,
    switch_on: bool,
    pill: usize,
    icon_tab: usize,
    /// A one-line field and one of several lines, as the start window's.
    name: gpui::Entity<InputState>,
    brief: gpui::Entity<TextareaState>,
    volume: gpui::Entity<SliderState>,
    /// Whether the example menu is open (its popover keeps this in step).
    menu_open: bool,
    /// Whether the example modal is open, and the focus it holds while it is.
    dialog_open: bool,
    dialog_focus: gpui::FocusHandle,
    /// The agent bar's field in each of the bars shown (a field is drawn in one place).
    messages: [gpui::Entity<TextareaState>; 3],
    /// Whether the conversation's tool calls are unfolded.
    tools_open: bool,
    /// The box a Brand page value is typed into.
    edit_input: crate::kit_field::EditBox,
    /// The workspace the Brand page's pieces are drawn for.
    workspace: motioon_model::workspace::Workspace,
    scroll: gpui::ScrollHandle,
}

impl Gallery {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Gallery {
        Gallery {
            focus: cx.focus_handle(),
            pressed: None,
            segment: 0,
            fill: 1,
            switch_on: true,
            pill: 0,
            icon_tab: 0,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Name the video")),
            brief: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("Describe a new video, or say what to change")
                    .auto_grow(2, 6)
            }),
            volume: cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(crate::ui::inspector::VOLUME_MAX as f32)
                    .step(0.01)
                    .default_value(1.)
            }),
            menu_open: false,
            dialog_open: false,
            dialog_focus: cx.focus_handle(),
            messages: [
                "Describe a new video, or say what to change",
                "Add to the queue",
                "Connect Claude to talk to the agent",
            ]
            .map(|placeholder| {
                cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder(placeholder)
                        .auto_grow(1, 8)
                })
            }),
            tools_open: false,
            edit_input: {
                let input = crate::kit_field::EditBox::new("Color name", window, cx);
                input.set_text("Ember", window, cx);
                input
            },
            workspace: sample_workspace(),
            scroll: gpui::ScrollHandle::new(),
        }
    }

    /// The line at the foot: what ran last, for the eye and for the tests.
    fn status(&self) -> SharedString {
        match &self.pressed {
            Some(id) => format!("Pressed: {id}").into(),
            None => "Nothing pressed yet".into(),
        }
    }

    fn press(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.pressed = Some(id.into());
        cx.notify();
    }

    /// Fields: the start window's frame around gpui-kit's fields, empty and written in.
    fn fields(&self) -> AnyElement {
        let frame = |target: &'static str, field: AnyElement| {
            div()
                .id(target)
                .relative()
                .child(crate::debug_control::target(target))
                .w(px(320.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(theme::RADIUS))
                .bg(theme::card())
                .border_1()
                .border_color(theme::border())
                .child(field)
        };
        section(
            "Fields",
            vec![
                row(
                    "kit_field::input: one line",
                    frame(
                        "gallery-name",
                        crate::kit_field::input(&self.name, 13.).into_any_element(),
                    ),
                ),
                row(
                    "kit_field::area: grows to six lines",
                    frame(
                        "gallery-brief",
                        crate::kit_field::area(&self.brief, 13.).into_any_element(),
                    ),
                ),
                row(
                    "info_row: read only, with an action",
                    div().w(px(320.)).child(theme::info_row(
                        "image",
                        "cover.png",
                        "1920×1080",
                        Some(
                            theme::icon_button("gallery-info-action", "open-editor", "Open", true)
                                .into_any_element(),
                        ),
                    )),
                ),
            ],
        )
    }

    /// A menu in the start window's popover and a modal in its dialog, each opened here.
    fn menus(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let gallery = cx.entity().downgrade();
        let menu = self.menu_open.then(|| {
            let item = |id: &'static str, icon: &'static str, label: &'static str| {
                home_ui::pressable(id.into(), label.into())
                    .h(px(32.))
                    .px(px(8.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(8.))
                    .text_size(px(12.5))
                    .text_color(theme::fg2())
                    .hover(|s| s.bg(theme::hover()))
                    .child(theme::icon(icon, 15.).text_color(theme::muted()))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu_open = false;
                        this.press(id, cx);
                    }))
            };
            div()
                .id("gallery-menu")
                .w(px(220.))
                .p(px(4.))
                .flex()
                .flex_col()
                .gap(px(1.))
                .rounded(px(12.))
                .bg(theme::raised())
                .border_1()
                .border_color(theme::border())
                .shadow_lg()
                .child(item("gallery-menu-rename", "pen-line", "Rename"))
                .child(item("gallery-menu-duplicate", "copy", "Duplicate"))
                .child(div().flex_none().my(px(3.)).h(px(1.)).bg(theme::border()))
                .child(item("gallery-menu-delete", "trash-2", "Delete"))
                .into_any_element()
        });
        let trigger = home_ui::btn("gallery-menu-open", "Actions", Kind::Secondary)
            .child(theme::icon("chevron-down", 12.).text_color(theme::muted()));
        let popover = crate::popover::popover(
            "gallery-menu-popover",
            self.menu_open,
            menu,
            trigger.into_any_element(),
            move |open, cx| {
                let _ = gallery.update(cx, |this, cx| {
                    this.menu_open = open;
                    cx.notify();
                });
            },
        )
        .offset(px(6.));
        let open_dialog = home_ui::btn(
            "gallery-dialog-open",
            "Delete the project…",
            Kind::Secondary,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.dialog_open = true;
            window.focus(&this.dialog_focus, cx);
            cx.notify();
        }));
        let gallery = cx.entity().downgrade();
        let close = move |_: &mut Window, cx: &mut App| {
            let _ = gallery.update(cx, |this, cx| {
                this.dialog_open = false;
                cx.notify();
            });
        };
        let panel = home_ui::panel()
            .id("gallery-dialog")
            .test_support()
            .w(px(360.))
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .bg(theme::raised())
            .shadow_lg()
            .child(home_ui::title("Delete “Launch teaser”?"))
            .child(home_ui::note("Its storyboard and renders go to the Trash."))
            .child(
                div()
                    .pt(px(8.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        home_ui::btn("gallery-dialog-cancel", "Cancel", Kind::Ghost).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.dialog_open = false;
                                this.press("gallery-dialog-cancel", cx);
                            }),
                        ),
                    )
                    .child(
                        home_ui::btn("gallery-dialog-delete", "Delete", Kind::Primary).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.dialog_open = false;
                                this.press("gallery-dialog-delete", cx);
                            }),
                        ),
                    ),
            );
        let modal = crate::dialog::modal(
            self.dialog_open,
            "Delete the project",
            &self.dialog_focus,
            window,
            cx,
            close,
            // The popup takes the presses inside it; a press beside it closes the modal.
            |dialog| dialog.popup(gpui_kit::base::DialogPopup::new().child(panel)),
        );
        section(
            "Menus and dialogs",
            vec![
                row("popover: a menu under its trigger", popover),
                row(
                    "dialog::modal: a question before a deletion",
                    div().child(open_dialog).child(modal),
                ),
            ],
        )
    }

    /// Toasts (gpui-kit's notifications, as the editor shows them), the badges' tones and the
    /// spinner.
    fn feedback(&self, cx: &mut Context<Self>) -> AnyElement {
        let toast =
            |id: &'static str, label: &'static str, kind: NotificationType, text: &'static str| {
                home_ui::small_btn(id, label, false).on_click(cx.listener(
                    move |this, _, window, cx| {
                        let (title, detail) = crate::toast_ui::headline(text);
                        let note = Notification::new()
                            .with_type(kind)
                            .title(title)
                            .when_some(detail, |note, detail| note.message(detail));
                        window.push_notification(note, cx);
                        this.press(id, cx);
                    },
                ))
            };
        section(
            "Feedback",
            vec![
                row(
                    "toast: info, done, warning, error",
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(toast("gallery-toast-info", "Info", NotificationType::Info, "Focus off"))
                        .child(toast(
                            "gallery-toast-done",
                            "Done",
                            NotificationType::Success,
                            "Deleted 3 layers",
                        ))
                        .child(toast(
                            "gallery-toast-warning",
                            "Warning",
                            NotificationType::Warning,
                            "The main format can't be deleted: make another one the main first",
                        ))
                        .child(toast(
                            "gallery-toast-error",
                            "Error",
                            NotificationType::Error,
                            "Captions failed: the speech recognizer is not allowed (System Settings › Privacy)",
                        )),
                ),
                row(
                    "badge: accent, success, warning, danger",
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(theme::badge("Update", theme::accent_text(), theme::accent_bg_strong()))
                        .child(theme::badge("Ready", theme::success(), theme::success_bg()))
                        .child(theme::badge("2 waiting", theme::warn(), theme::warn_bg()))
                        .child(theme::badge("Failed", theme::danger_text(), theme::danger_bg())),
                ),
                row(
                    "spinner: muted, accent",
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(theme::spinner(14., theme::muted()))
                        .child(theme::spinner(14., theme::accent_text())),
                ),
            ],
        )
    }

    /// The pieces of the start window's pages, drawn by the same functions the pages use, on
    /// made-up projects: project cards in each state, workspace menu rows, storyboard scenes,
    /// the agent's question and media cards.
    fn pages(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        macro_rules! pressed {
            ($id:literal) => {
                cx.listener(|this: &mut Gallery, _, _, cx| this.press($id, cx))
            };
        }
        let scene = |name: &str, secs: f64, look: Built| StripScene {
            name: name.into(),
            secs,
            look,
        };
        let card = |stem: &str,
                    name: &str,
                    cover: &str,
                    bg: u32,
                    formats: &[&str],
                    state: crate::home_data::State,
                    scenes: Vec<StripScene>,
                    note: &str| home_ui::ProjectCard {
            stem: stem.into(),
            name: name.into(),
            cover: cover.into(),
            cover_bg: gpui::rgb(bg),
            family: None,
            formats: formats.iter().map(|f| f.to_string()).collect(),
            state,
            scenes,
            note: note.into(),
        };
        let cards = [
            card(
                "gallery-card-storyboard",
                "Launch teaser",
                "Meet the new app",
                0x1f3a5f,
                &["9x16"],
                crate::home_data::State::Storyboard,
                vec![],
                "Four scenes written: make the video when they read right",
            ),
            card(
                "gallery-card-building",
                "Weekly recap",
                "Five things that shipped",
                0xf2c14e,
                &["9x16", "1x1"],
                crate::home_data::State::Building,
                vec![
                    scene("Hook", 2., Built::Done),
                    scene("List", 4., Built::Building),
                    scene("Close", 2., Built::Written),
                ],
                "Building the second scene of three",
            ),
            card(
                "gallery-card-needs",
                "Onboarding",
                "Your first project",
                0xe4572e,
                &["16x9"],
                crate::home_data::State::NeedsYou,
                vec![
                    scene("Intro", 3., Built::Done),
                    scene("Steps", 5., Built::Written),
                ],
                "Asks: keep the music or go without?",
            ),
            card(
                "gallery-card-ready",
                "Product tour with a name long enough to take two lines",
                "Everything in one place",
                0xf4efe6,
                &["9x16", "1x1", "16x9"],
                crate::home_data::State::Ready,
                vec![
                    scene("Hook", 2., Built::Done),
                    scene("Tour", 6., Built::Done),
                    scene("Call", 2., Built::Done),
                ],
                "Ready in three formats: download them from the project",
            ),
            card(
                "gallery-card-failed",
                "Hiring",
                "Join the team",
                0x2e294e,
                &["9x16"],
                crate::home_data::State::Failed,
                vec![
                    scene("Team", 3., Built::Done),
                    scene("Roles", 3., Built::Written),
                ],
                crate::home_data::INTERRUPTED,
            ),
        ]
        .into_iter()
        .map(|c| {
            home_ui::project_card(&c, pressed!("gallery-card-delete"))
                .test_support()
                .on_click(pressed!("gallery-card"))
                .into_any_element()
        });
        let projects = section(
            "Projects page",
            vec![row(
                "project_card: storyboard, building, needs you, ready, stopped",
                div().w(px(620.)).child(home_ui::columns(3, 16., cards)),
            )],
        );
        let menu = section(
            "Workspace menu",
            vec![row(
                "workspace_row: the one shown, another",
                div()
                    .w(px(300.))
                    .p(px(4.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .rounded(px(12.))
                    .bg(theme::raised())
                    .border_1()
                    .border_color(theme::border())
                    .child(
                        home_ui::workspace_row(
                            0,
                            std::path::Path::new("/gallery/acme"),
                            "Acme",
                            "3 projects",
                            true,
                            crate::home_shell::initial_square(None, 22.),
                        )
                        .on_click(pressed!("gallery-ws-row")),
                    )
                    .child(
                        home_ui::workspace_row(
                            1,
                            std::path::Path::new("/gallery/side-project"),
                            "Side project with a long name that is cut short",
                            "2 waiting",
                            false,
                            crate::home_shell::initial_square(None, 22.),
                        )
                        .on_click(pressed!("gallery-ws-row")),
                    ),
            )],
        );
        let brand = gpui::rgb(0xe4572e);
        let storyboard = section(
            "Storyboard",
            vec![row(
                "scene_row: built, building, written with and without a priority",
                div()
                    .w(px(560.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        crate::project_screen::scene_row(
                            0,
                            "Hook",
                            "2s".into(),
                            "Stop scrolling".into(),
                            Built::Done,
                            "",
                            brand,
                        )
                        .on_click(pressed!("gallery-scene")),
                    )
                    .child(crate::project_screen::scene_row(
                        1,
                        "Problem",
                        "3s".into(),
                        "Editing takes all week".into(),
                        Built::Building,
                        "",
                        brand,
                    ))
                    .child(crate::project_screen::scene_row(
                        2,
                        "Solution with a long name",
                        "3.5s".into(),
                        "One prompt, every format, ready before lunch".into(),
                        Built::Written,
                        "must",
                        brand,
                    ))
                    .child(crate::project_screen::scene_row(
                        3,
                        "Call to action",
                        "2s".into(),
                        "Try it free".into(),
                        Built::Written,
                        "",
                        brand,
                    )),
            )],
        );
        let question = section(
            "Agent",
            vec![row(
                "question_card: the agent asks, the first answer filled",
                div().w(px(420.)).child(crate::agent_bar_view::question_card(
                    "The brief asks for 15 seconds, the scenes add up to 18. Shorten the tour or keep it?",
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            home_ui::answer_btn("gallery-answer-shorten", "Shorten the tour", true)
                                .on_click(pressed!("gallery-answer-shorten")),
                        )
                        .child(
                            home_ui::answer_btn("gallery-answer-keep", "Keep 18 seconds", false)
                                .on_click(pressed!("gallery-answer-keep")),
                        ),
                )),
            )],
        );
        let icon = |name: &'static str| {
            theme::icon(name, 22.)
                .text_color(theme::muted())
                .into_any_element()
        };
        let logo = || {
            div()
                .size(px(44.))
                .rounded_full()
                .bg(gpui::rgb(0xe4572e))
                .into_any_element()
        };
        let tags = |t: &[&str]| t.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        let media = [
            crate::home_media::media_card(
                "logo-dark.svg",
                "512×512".into(),
                "The round mark in orange, for dark grounds",
                &tags(&["logo", "dark"]),
                false,
                logo(),
                Some(theme::dark_ground()),
            ),
            crate::home_media::media_card(
                "logo-light.svg",
                "512×512".into(),
                "The round mark in orange, for light grounds",
                &tags(&["logo"]),
                true,
                logo(),
                Some(theme::light_ground()),
            ),
            crate::home_media::media_card(
                "a-very-long-file-name-from-the-camera-2026-11-17-take-04.mov",
                "0:42".into(),
                "",
                &[],
                false,
                icon("film"),
                None,
            ),
            crate::home_media::media_card(
                "theme.mp3",
                "2:10".into(),
                "Upbeat synth loop, 120 bpm, builds at 0:30",
                &tags(&["music", "upbeat"]),
                false,
                icon("music"),
                None,
            ),
        ]
        .into_iter()
        .map(|c| c.on_click(pressed!("gallery-media")).into_any_element());
        let media = section(
            "Media page",
            vec![row(
                "media_card: logos on their grounds (one open), not described, sound",
                div().w(px(620.)).child(home_ui::columns(4, 12., media)),
            )],
        );
        vec![projects, menu, storyboard, question, media]
    }

    /// The agent bar and its conversation, drawn by the functions the start window draws them
    /// with: what could be asked, the lines over the folded bar, the conversation, earlier
    /// turns, and the bar idle, at work, and with no agent and an answer waiting.
    fn agent_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::agent_bar::{Chip, ChipLook};
        use crate::agent_bar_view as bar;
        macro_rules! pressed {
            ($id:literal) => {
                cx.listener(|this: &mut Gallery, _, _, cx| this.press($id, cx))
            };
        }
        let undo = |id: &'static str| {
            home_ui::ghost_btn(id, "Undo")
                .on_click(cx.listener(move |this, _, _, cx| this.press(id, cx)))
                .into_any_element()
        };
        let tools = vec![
            crate::chat_view::ToolRow {
                icon: "file-search",
                verb: "Read the brief".into(),
                status: motioon_agent::ToolStatus::Done,
            },
            crate::chat_view::ToolRow {
                icon: "pen-line",
                verb: "Wrote storyboard".into(),
                status: motioon_agent::ToolStatus::Done,
            },
            crate::chat_view::ToolRow {
                icon: "scan",
                verb: "Checked the layout".into(),
                status: motioon_agent::ToolStatus::Failed,
            },
        ];
        let conversation = div()
            .w(px(460.))
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .overflow_hidden()
            .child(bar::sheet_header(
                pressed!("gallery-sheet-history"),
                pressed!("gallery-sheet-fold"),
            ))
            .child(
                div()
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(bar::you_line(
                        "Make it shorter, and put the price in the last scene",
                        None,
                    ))
                    .child(crate::chat_view::tool_group(
                        "gallery-tools",
                        0,
                        tools,
                        self.tools_open,
                        cx.listener(|this, _, _, cx| {
                            this.tools_open = !this.tools_open;
                            cx.notify();
                        }),
                    ))
                    .child(bar::agent_line(
                        "Cut the **tour** to 6 seconds and added the price to *Call to action*:\n\n- Hook: 2s\n- Tour: 6s\n- Call to action: 2s, with `$9 a month`",
                        None,
                    ))
                    .child(bar::change_line(
                        "Storyboard changed",
                        false,
                        vec![undo("gallery-change-undo")],
                    ))
                    .child(bar::change_line("Captions added", true, vec![]))
                    .child(bar::error_line(
                        "The agent stopped: the connection was lost (it may be offline)",
                    )),
            );
        let chip = |label: &str, look: ChipLook| Chip {
            look,
            label: label.into(),
        };
        let chips = vec![
            bar::chip_el(
                0,
                chip(
                    "Acme",
                    ChipLook::Workspace(gpui::rgb(0xe4572e), gpui::rgb(0xffffff), "A".into(), None),
                ),
            ),
            bar::chip_el(1, chip("Launch teaser", ChipLook::Icon("film"))),
            bar::chip_el(2, chip("Scene 2", ChipLook::Plain)),
        ];
        let field = |i: usize| {
            bar::bar_input(
                &self.messages[i],
                crate::kit_field::area(&self.messages[i], 13.5).aria_label("Message"),
            )
        };
        let idle = div().id("gallery-bar-idle").w(px(560.)).child(
            bar::bar_frame(false).child(field(0)).child(
                bar::bar_row()
                    .child(bar::attach_button().on_click(pressed!("gallery-bar-attach")))
                    .child(
                        bar::agent_button(
                            Some("claude"),
                            "Opus".into(),
                            Some("high".into()),
                            false,
                        )
                        .on_click(pressed!("gallery-bar-agent")),
                    )
                    .child(bar::bar_chips(chips))
                    .child(bar::shortcut_hint(cx))
                    .child(bar::send_button(false)),
            ),
        );
        let working = div().id("gallery-bar-working").w(px(560.)).child(
            bar::bar_frame(true).child(field(1)).child(
                bar::bar_row()
                    .child(bar::attach_button())
                    .child(bar::agent_button(
                        Some("claude"),
                        "Opus".into(),
                        Some("high".into()),
                        false,
                    ))
                    .child(bar::bar_chips(vec![
                        bar::working_chip("Building scene 2 of 3").into_any_element(),
                    ]))
                    .child(bar::queue_note(2).on_click(pressed!("gallery-bar-queue")))
                    .child(bar::stop_button().on_click(pressed!("gallery-bar-stop")))
                    .child(bar::send_button(true).on_click(pressed!("gallery-bar-send"))),
            ),
        );
        let unread = div().id("gallery-bar-unread").w(px(560.)).child(
            bar::bar_frame(false).child(field(2)).child(
                bar::bar_row()
                    .child(bar::attach_button())
                    .child(bar::agent_button(None, String::new(), None, false))
                    .child(bar::unread_pill().on_click(pressed!("gallery-bar-unread")))
                    .child(bar::bar_chips(vec![]))
                    .child(bar::history_button().on_click(pressed!("gallery-bar-history")))
                    .child(bar::shortcut_hint(cx))
                    .child(bar::send_button(false)),
            ),
        );
        section(
            "Agent bar",
            vec![
                row(
                    "suggestion: what could be asked here",
                    div().flex().flex_wrap().gap(px(6.)).children(
                        ["Make a Reels version", "What changed?", "Check the layout"]
                            .into_iter()
                            .enumerate()
                            .map(|(i, text)| {
                                bar::suggestion(i, text).on_click(pressed!("gallery-suggestion"))
                            }),
                    ),
                ),
                row(
                    "working_line: over the folded bar",
                    div().w(px(460.)).flex().child(
                        bar::working_line("Building…", Some("Wrote storyboard".into()))
                            .on_click(pressed!("gallery-working-line")),
                    ),
                ),
                row(
                    "result_line: a change, Undo, close",
                    bar::result_line(
                        "Storyboard changed",
                        false,
                        vec![undo("gallery-line-undo")],
                        pressed!("gallery-line-show"),
                        pressed!("gallery-line-close"),
                    ),
                ),
                row(
                    "the conversation: words, tool calls, answer, changes, an error",
                    conversation,
                ),
                row(
                    "turn_row: earlier turns, one undoable",
                    div()
                        .w(px(460.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(bar::turn_row(
                            "Write the storyboard from the brief",
                            "Storyboard changed",
                            Some(undo("gallery-turn-undo")),
                        ))
                        .child(bar::turn_row(
                            "Which music fits a product tour best?",
                            "Answered",
                            None,
                        )),
                ),
                row("bar: idle, about the project and a scene", idle),
                row("bar: at work, two messages queued", working),
                row("bar: no agent, an answer waiting", unread),
            ],
        )
    }

    /// The pieces of the Brand, Components, Skills and library pages, the result screen, and
    /// the agent menu and images, drawn by the functions those draw them with.
    fn more_pages(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use crate::home_design as design;
        use crate::home_library as library;
        use crate::result_view as result;
        macro_rules! pressed {
            ($id:literal) => {
                cx.listener(|this: &mut Gallery, _, _, cx| this.press($id, cx))
            };
        }
        let w = &self.workspace;
        let d = &w.design_system;
        // ---- Brand ----
        let mut colors = design::brand_card("Colors", "each named, bound by layers");
        for (i, c) in d.colors.iter().enumerate() {
            let hex = c.value.to_string();
            // The first color's name is being typed.
            let name: AnyElement = if i == 0 {
                design::inline_box(
                    design::small_frame(false),
                    format!("ds-color-name:{}", c.id),
                    6.,
                    &self.edit_input,
                )
                .into_any_element()
            } else {
                design::editable_small_value(
                    format!("ds-color-name:{}", c.id),
                    if c.name.is_empty() {
                        c.id.clone()
                    } else {
                        c.name.clone()
                    },
                    false,
                )
                .on_click(pressed!("gallery-ds-value"))
                .into_any_element()
            };
            colors = colors.child(design::color_row(
                &hex,
                name,
                design::editable_small_value(format!("ds-color-value:{}", c.id), hex.clone(), true)
                    .on_click(pressed!("gallery-ds-value")),
                design::remove_button(format!("ds-remove-color:{}", c.id))
                    .on_click(pressed!("gallery-ds-remove")),
            ));
        }
        colors = colors.child(
            design::add_button("ds-add-color", "Color").on_click(pressed!("gallery-ds-add")),
        );
        let mut fonts =
            design::brand_card("Type", "a role, its family, weight and size (px at 1080)");
        for (i, f) in d.fonts.iter().enumerate() {
            let size = [20., 16., 13., 11.5].get(i).copied().unwrap_or(12.);
            fonts = fonts.child(design::font_row(
                f,
                size,
                design::editable_small_value(
                    format!("ds-font-family:{}", f.id),
                    f.family.clone(),
                    true,
                ),
                design::editable_small_value(
                    format!("ds-font-weight:{}", f.id),
                    format!("{}", f.weight),
                    true,
                ),
                design::editable_small_value(
                    format!("ds-font-size:{}", f.id),
                    f.size.map_or("—".into(), |px| format!("{px}")),
                    true,
                ),
                design::remove_button(format!("ds-remove-font:{}", f.id)),
            ));
        }
        let motion = design::brand_card_with(
            "Motion",
            "how things come and go",
            Some(
                theme::quiet_icon_button("ds-reason", "circle-help", "Why these choices?")
                    .my(px(-6.))
                    .mr(px(-6.))
                    .into_any_element(),
            ),
        )
        .child(design::token_row(
            "Easing",
            design::editable_small_value("ds-token:easing", "ease-out-cubic", false),
        ))
        .child(design::token_row(
            "Enter",
            design::editable_small_value("ds-token:enter", "0.4s", false),
        ))
        .child(design::token_row(
            "Transition",
            design::editable_small_value("ds-token:transition", "Not set", false),
        ));
        let logos = design::brand_card("Logo", "one for light grounds, one for dark").child(
            div()
                .flex()
                .gap(px(10.))
                .child(crate::home_logo::logo_place(
                    crate::home_logo::logo_tile("light", false, "", None, false, false, false),
                    false,
                    "",
                ))
                .child(crate::home_logo::logo_place(
                    crate::home_logo::logo_tile(
                        "dark",
                        true,
                        "logo-dark.svg",
                        None,
                        true,
                        false,
                        false,
                    ),
                    true,
                    "logo-dark.svg",
                )),
        );
        let brand = section(
            "Brand page",
            vec![
                row(
                    "brand_board: the frame both judge",
                    div()
                        .w(px(460.))
                        .child(crate::home_assistant::brand_board(w, None, false)),
                ),
                row(
                    "brand_card: colors, one name being typed",
                    div().w(px(360.)).child(colors),
                ),
                row("brand_card: type roles", div().w(px(360.)).child(fonts)),
                row("brand_card: tokens", div().w(px(360.)).child(motion)),
                row(
                    "logo_tile: empty, unreadable",
                    div().w(px(360.)).child(logos),
                ),
                row(
                    "editable_value: a longer value",
                    div().w(px(360.)).flex().child(design::editable_value(
                        "gallery-value",
                        "Warm and direct. Short sentences, no jargon; numbers when they help.",
                    )),
                ),
            ],
        );
        // ---- Components, Skills, library ----
        let component =
            |id: &str, name: &str, facts: &str, origin: &str, behind: bool, on: bool| {
                library::component_card(
                    &library::ComponentCard {
                        id: id.into(),
                        name: name.into(),
                        facts: facts.into(),
                        origin: origin.into(),
                        behind,
                        on,
                    },
                    library::component_sample(Some(w), id, name, 110.)
                        .rounded_t(px(11.))
                        .overflow_hidden()
                        .into_any_element(),
                )
                .test_support()
                .on_click(pressed!("gallery-component"))
                .into_any_element()
            };
        let components = home_ui::columns(
            3,
            16.,
            [
                component(
                    "lower-third",
                    "Lower third",
                    "4.0s · 2 variables",
                    "Forked from lower-third@2",
                    true,
                    true,
                ),
                component(
                    "cta-end",
                    "End card",
                    "3.0s",
                    "Made in the workspace",
                    false,
                    false,
                ),
                component(
                    "opening-title",
                    "Opening title",
                    "2.5s · 1 variable",
                    "From the brand board",
                    false,
                    false,
                ),
            ],
        );
        let skills = div()
            .w(px(320.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(library::skill_card(
                "product-tour",
                "Walk through the product screen by screen: a hook, three features with their screenshots, the price, a call to action.".into(),
                "Forked from product-tour · 2 storyboards".into(),
                true,
                true,
            ))
            .child(library::skill_card(
                "weekly-recap",
                "Five things that shipped this week, one scene each.".into(),
                "Written in this workspace · 1 storyboard · with a generator".into(),
                false,
                false,
            ));
        let library_card =
            |id: &str, skill: bool, note: &str, current: bool, fork: Option<&str>| {
                let card = library::LibraryCard {
                    id: id.into(),
                    name: id.replace('-', " "),
                    skill,
                    kind_version: format!("{} · v2", if skill { "Skill" } else { "Component" }),
                    about: "Ready to fork into the workspace, then changed as it needs.".into(),
                    note: note.into(),
                    current,
                    on: false,
                };
                library::library_card(
                    &card,
                    (!skill).then(|| {
                        library::component_sample(Some(w), id, &card.name, 96.).into_any_element()
                    }),
                    fork.map(|label| {
                        library::fork_button(id, label.into(), pressed!("gallery-library-fork"))
                            .into_any_element()
                    }),
                )
                .test_support()
                .on_click(pressed!("gallery-library-card"))
                .into_any_element()
            };
        let library_cards = home_ui::columns(
            3,
            16.,
            [
                library_card("name-tag", false, "", false, Some("Fork")),
                library_card(
                    "cta-button",
                    false,
                    "Yours is v1",
                    false,
                    Some("Update to v2"),
                ),
                library_card("product-tour", true, "In the workspace", true, None),
            ],
        );
        let library_section = section(
            "Components, Skills and library",
            vec![
                row(
                    "component_card: behind and open, made here, from the brand",
                    div().w(px(620.)).child(components),
                ),
                row("skill_card: open with an update, with a generator", skills),
                row(
                    "library_card: to fork, to update, in the workspace",
                    div().w(px(620.)).child(library_cards),
                ),
            ],
        );
        // ---- Result screen ----
        let codec = motioon_media::Codec::H264;
        let formats = || {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(result::format_row(
                    "9x16",
                    1080,
                    1920,
                    (1080, 1920),
                    true,
                    0,
                ))
                .child(result::format_row(
                    "1x1",
                    1080,
                    1080,
                    (1080, 1080),
                    false,
                    2,
                ))
                .child(result::format_row(
                    "billboard",
                    2000,
                    600,
                    (2000, 600),
                    true,
                    0,
                ))
        };
        let fill = |values: &[&'static str], on: usize| {
            home_ui::seg_fill().children(
                values
                    .iter()
                    .enumerate()
                    .map(|(i, v)| home_ui::seg_fill_item(format!("gallery-dl:{v}"), *v, i == on)),
            )
        };
        let download = |export: Option<crate::running::ExportState>, current: Option<String>| {
            result::download_card(
                current.is_some(),
                result::download_summary(codec, 30, 1.0),
                formats(),
                [
                    (
                        "Size",
                        fill(&motioon_media::SCALES.map(|(_, name)| name), 1),
                    ),
                    ("Frame rate", fill(&["24", "30", "60"], 1)),
                    (
                        "Codec",
                        fill(&motioon_media::Codec::ALL.map(|c| c.label()), 0),
                    ),
                ],
                codec,
                current,
                result::download_action(
                    export.as_ref(),
                    result::download_button("Download 2 files".into())
                        .test_support()
                        .on_click(pressed!("gallery-download"))
                        .into_any_element(),
                ),
            )
        };
        let finding =
            |i: usize, detail: &str, reading: Option<&str>, decision: Option<&str>, fixed: bool| {
                result::finding_row(
                    i,
                    result::Finding {
                        format: "9:16".into(),
                        at: "00:00:04.200".into(),
                        detail: detail.into(),
                        reading: reading.map(str::to_string),
                        decision: decision.map(str::to_string),
                    },
                    home_ui::ghost_btn(
                        SharedString::from(format!("gallery-finding-preview-{i}")),
                        "Preview",
                    )
                    .into_any_element(),
                    (!fixed).then(|| {
                        home_ui::ghost_btn(
                            SharedString::from(format!("gallery-finding-fix-{i}")),
                            "Fix",
                        )
                        .into_any_element()
                    }),
                )
            };
        let checks = result::result_card()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(home_ui::title("Checks"))
                    .child(
                        result::review_again_button(false)
                            .on_click(pressed!("gallery-review-again")),
                    ),
            )
            .child(home_ui::note(
                "Storyboard timing matches: Hook, Tour and Call to action",
            ))
            .child(result::check_row(
                0,
                "1:1".into(),
                "The price runs off the right edge in the last scene.".into(),
                "Fix",
                pressed!("gallery-check-fix"),
            ))
            .child(result::check_row(
                1,
                "Tour · 6.4s".into(),
                "The storyboard says 6s.".into(),
                "Keep",
                pressed!("gallery-check-keep"),
            ))
            .child(result::motion_heading(
                "Motion sampled in 2 formats.".into(),
            ))
            .child(finding(
                0,
                "Candidate · the headline is read for 0.6s",
                Some("Reading time · 00:00:03.600 to 00:00:04.200 · 7 words · 60% opacity"),
                None,
                false,
            ))
            .child(finding(
                1,
                "False alarm · a flash between scenes",
                None,
                Some("It is the brand's own cut, on purpose."),
                true,
            ));
        let result_section = section(
            "Result screen",
            vec![
                row(
                    "download_card: formats, options, the button",
                    div()
                        .id("gallery-dl-idle")
                        .w(px(340.))
                        .child(download(None, None)),
                ),
                row(
                    "download_card: a download running, the next one set",
                    div().id("gallery-dl-running").w(px(340.)).child(download(
                        Some(crate::running::ExportState::Running(0.42)),
                        Some("9:16 (1080×1920) · 30 fps · H.264".into()),
                    )),
                ),
                row(
                    "download_action: saved, failed, canceled",
                    div().w(px(340.)).flex().flex_col().gap(px(12.)).children(
                        [
                            crate::running::ExportState::Done(
                                "/Users/you/Movies/launch-teaser-9x16.mp4".into(),
                            ),
                            crate::running::ExportState::Failed("the disk is full".into()),
                            crate::running::ExportState::Cancelled,
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, export)| {
                            div()
                                .id(("gallery-export", i))
                                .child(result::download_action(
                                    Some(&export),
                                    result::download_button("Download 9:16".into())
                                        .into_any_element(),
                                ))
                        }),
                    ),
                ),
                row(
                    "checks: things to look at, the motion review",
                    div().w(px(340.)).child(checks),
                ),
            ],
        );
        // ---- Agent menu, images ----
        use crate::agent_bar_view as bar;
        let mut agents = bar::agents_column();
        for (id, logo, label, ready, on) in [
            ("claude", "claude", "Claude", true, true),
            ("codex", "codex", "Codex", false, false),
        ] {
            agents = agents.child(
                bar::agent_choice(id, logo, label, ready, on)
                    .on_click(pressed!("gallery-agent-choice")),
            );
        }
        let models = bar::models_list(None)
            .child(bar::model_choice("opus", "Opus", true).on_click(pressed!("gallery-model")))
            .child(bar::model_choice("sonnet", "Sonnet", false).on_click(pressed!("gallery-model")))
            .child(bar::model_choice("haiku", "Haiku", false).on_click(pressed!("gallery-model")));
        let efforts = ["low", "medium", "high"]
            .into_iter()
            .map(|e| bar::effort_choice(e, e, e == "high", false).into_any_element())
            .collect();
        let menu = bar::agent_menu_panel(
            agents,
            bar::options_column(models).child(bar::effort_section(false, efforts)),
        );
        // The agent chosen has not started yet: no models to choose, no effort.
        let waiting = bar::agent_menu_panel(
            bar::agents_column()
                .child(bar::agent_choice("claude", "claude", "Claude", true, false))
                .child(bar::agent_choice("codex", "codex", "Codex", true, true)),
            bar::options_column(bar::models_list(Some(bar::NoModels::NotStarted))),
        );
        // Neither agent installed: both offer Install, and the models wait for it.
        let none_installed = bar::agent_menu_panel(
            bar::agents_column()
                .child(bar::agent_choice("claude", "claude", "Claude", false, true))
                .child(bar::agent_choice("codex", "codex", "Codex", false, false)),
            bar::options_column(bar::models_list(Some(bar::NoModels::NotInstalled(
                "Claude",
            )))),
        );
        // A message sent with no agent installed: why it could not start, over the bar.
        let not_started = div()
            .w(px(460.))
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .overflow_hidden()
            .child(bar::sheet_header(|_, _, _| {}, |_, _, _| {}))
            .child(
                div()
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(bar::start_error_line(
                        &crate::agent_bar::TalkError::NotInstalled(
                            motioon_agent::AgentKind::Claude,
                        ),
                    ))
                    .child(bar::you_line(
                        "Make a 15 second teaser from the brief",
                        None,
                    )),
            );
        // More than three levels of effort (Codex has five): they wrap, each its own choice.
        let wrapped = bar::agent_menu_panel(
            bar::agents_column()
                .child(bar::agent_choice("claude", "claude", "Claude", true, false))
                .child(bar::agent_choice("codex", "codex", "Codex", true, true)),
            bar::options_column(
                bar::models_list(None).child(bar::model_choice("gpt-5", "GPT-5", true)),
            )
            .child(bar::effort_section(
                true,
                ["minimal", "low", "medium", "high", "xhigh"]
                    .into_iter()
                    .map(|e| bar::effort_choice(e, e, e == "medium", true).into_any_element())
                    .collect(),
            )),
        );
        let images = div()
            .flex()
            .gap(px(10.))
            .child(bar::attached_image(
                0,
                "screenshot-pricing.png",
                Some(div().size_full().bg(gpui::rgb(0x2e294e)).into_any_element()),
                pressed!("gallery-image-off"),
            ))
            .child(bar::attached_image(
                1,
                "frame-0m04.png",
                Some(div().size_full().bg(gpui::rgb(0xf2c14e)).into_any_element()),
                pressed!("gallery-image-off"),
            ))
            .child(bar::attached_image(
                2,
                "still-loading.jpg",
                None,
                pressed!("gallery-image-off"),
            ));
        let menu_section = section(
            "Agent menu and images",
            vec![
                row(
                    "agent_menu_panel: agents, models, effort",
                    div().id("gallery-agent-menu").child(menu),
                ),
                row(
                    "agent_menu_panel: the agent not started, no models yet",
                    div().id("gallery-agent-menu-waiting").child(waiting),
                ),
                row(
                    "agent_menu_panel: no agent installed",
                    div().id("gallery-agent-menu-none").child(none_installed),
                ),
                row(
                    "start_error_line: a message sent with no agent installed",
                    div().id("gallery-agent-not-started").child(not_started),
                ),
                row(
                    "agent_menu_panel: five levels of effort, wrapped",
                    div().id("gallery-agent-menu-wrapped").child(wrapped),
                ),
                row(
                    "attached_image: a picture, a frame of the video, one being read",
                    images,
                ),
            ],
        );
        vec![brand, library_section, result_section, menu_section]
    }

    /// The pieces a page is laid out with: its header, panels, and columns that wrap.
    fn layout(&self) -> AnyElement {
        let card = |name: &'static str, fact: &'static str| {
            home_ui::panel()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(home_ui::title(name))
                .child(home_ui::note(fact))
                .into_any_element()
        };
        section(
            "Layout",
            vec![
                row(
                    "page_header: a title and its action",
                    div()
                        .w(px(420.))
                        .border_1()
                        .border_color(theme::divider())
                        .rounded(px(8.))
                        .child(
                            home_ui::page_header("Projects")
                                .child(div().flex_1())
                                .child(home_ui::btn(
                                    "gallery-header-new",
                                    "New video",
                                    Kind::Primary,
                                )),
                        ),
                ),
                row(
                    "columns(3) of panels",
                    div().w(px(420.)).child(home_ui::columns(
                        3,
                        12.,
                        [
                            card("Launch teaser", "3 formats"),
                            card("Weekly recap", "Waiting for you"),
                            card("Onboarding", "Draft"),
                            card("Product tour", "Rendering"),
                        ],
                    )),
                ),
            ],
        )
    }
}

impl gpui::Focusable for Gallery {
    fn focus_handle(&self, _: &App) -> gpui::FocusHandle {
        self.focus.clone()
    }
}

/// A section of the gallery: its title and its rows.
fn section(name: &'static str, rows: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(home_ui::title(name))
        .children(rows)
        .into_any_element()
}

/// A row: what the control is (and in what state), and the control.
fn row(what: &'static str, control: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(
            div()
                .flex_none()
                .w(px(220.))
                .text_size(px(12.))
                .text_color(theme::muted())
                .child(what),
        )
        .child(div().flex().items_center().gap(px(8.)).child(control))
        .into_any_element()
}

/// `make`'s element on the two grounds it is laid over in the app (a light cover and a dark
/// one): chips drawn for a picture are judged on one, not on the window's background.
fn on_grounds(make: impl Fn() -> gpui::Div) -> gpui::Div {
    let ground = |color| div().p(px(10.)).rounded(px(8.)).bg(color).child(make());
    div()
        .flex()
        .gap(px(8.))
        .child(ground(theme::light_ground()))
        .child(ground(theme::dark_ground()))
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A button of the gallery that, run, names itself in the status line.
        macro_rules! pressed {
            ($id:literal) => {
                cx.listener(|this: &mut Gallery, _, _, cx| this.press($id, cx))
            };
        }
        let buttons = section(
            "Buttons",
            vec![
                row(
                    "btn: primary, secondary, ghost",
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            home_ui::btn("gallery-btn-primary", "Make the video", Kind::Primary)
                                .on_click(pressed!("gallery-btn-primary")),
                        )
                        .child(
                            home_ui::btn(
                                "gallery-btn-secondary",
                                "Open in editor",
                                Kind::Secondary,
                            )
                            .on_click(pressed!("gallery-btn-secondary")),
                        )
                        .child(
                            home_ui::btn("gallery-btn-ghost", "Cancel", Kind::Ghost)
                                .on_click(pressed!("gallery-btn-ghost")),
                        ),
                ),
                row(
                    "small_btn: filled, framed",
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            home_ui::small_btn("gallery-small-filled", "A Reels version", true)
                                .on_click(pressed!("gallery-small-filled")),
                        )
                        .child(
                            home_ui::small_btn("gallery-small-framed", "What changed?", false)
                                .on_click(pressed!("gallery-small-framed")),
                        ),
                ),
                row(
                    "answer_btn: first, other",
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            home_ui::answer_btn("gallery-answer-first", "Yes, start there", true)
                                .on_click(pressed!("gallery-answer-first")),
                        )
                        .child(
                            home_ui::answer_btn("gallery-answer-other", "Not now", false)
                                .on_click(pressed!("gallery-answer-other")),
                        ),
                ),
                row(
                    "ghost_btn (gpui-kit's ghost Button)",
                    home_ui::ghost_btn("gallery-ghost", "Render again")
                        .on_click(pressed!("gallery-ghost")),
                ),
                row(
                    "icon_button: enabled, disabled; quiet_icon_button",
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            theme::icon_button("gallery-icon", "history", "History", true)
                                .on_click(pressed!("gallery-icon")),
                        )
                        .child(
                            theme::icon_button("gallery-icon-off", "trash-2", "Remove", false)
                                .on_click(pressed!("gallery-icon-off")),
                        )
                        .child(theme::quiet_icon_button(
                            "gallery-quiet-icon",
                            "trash-2",
                            "Remove",
                        )),
                ),
                row(
                    "labelled_button: enabled, disabled",
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(theme::labelled_button(
                            "gallery-labelled",
                            "image",
                            "Add media",
                            true,
                        ))
                        .child(theme::labelled_button(
                            "gallery-labelled-off",
                            "image",
                            "Add media",
                            false,
                        )),
                ),
            ],
        );
        let segment = self.segment;
        let fill = self.fill;
        let pill = self.pill;
        let icon_tab = self.icon_tab;
        let choices = section(
            "Choices",
            vec![
                row(
                    "seg: segmented tabs",
                    home_ui::seg("gallery-seg").children(
                        ["Dark", "Light", "Checker"]
                            .into_iter()
                            .enumerate()
                            .map(|(ix, label)| {
                                home_ui::seg_item(
                                    format!("gallery-seg:{label}"),
                                    label,
                                    ix == segment,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.segment = ix;
                                        cx.notify();
                                    },
                                ))
                            }),
                    ),
                ),
                row(
                    "seg_fill: a row that fills",
                    home_ui::seg_fill().w(px(240.)).children(
                        ["½×", "1×", "2×"]
                            .into_iter()
                            .enumerate()
                            .map(|(ix, label)| {
                                home_ui::seg_fill_item(
                                    format!("gallery-fill:{ix}"),
                                    label,
                                    ix == fill,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.fill = ix;
                                        cx.notify();
                                    },
                                ))
                            }),
                    ),
                ),
                row(
                    "tab_icon: a strip with icons",
                    home_ui::seg("gallery-icon-seg").children(
                        [
                            ("rectangle-horizontal", "Landscape"),
                            ("rectangle-vertical", "Portrait"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(ix, (icon, label))| {
                            theme::tab_icon(icon, label, ix == icon_tab)
                                .child(crate::debug_control::target(format!(
                                    "gallery-icon-seg:{label}"
                                )))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.icon_tab = ix;
                                    cx.notify();
                                }))
                        }),
                    ),
                ),
                row(
                    "pill: one chosen among others",
                    div().flex().gap(px(4.)).children(
                        ["All", "Video", "Image", "Sound"]
                            .into_iter()
                            .enumerate()
                            .map(|(ix, label)| {
                                theme::pill(format!("gallery-pill:{label}"), label, ix == pill)
                                    .relative()
                                    .child(crate::debug_control::target(format!(
                                        "gallery-pill:{label}"
                                    )))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.pill = ix;
                                        cx.notify();
                                    }))
                            }),
                    ),
                ),
                row(
                    "kit_slider::slider: with the 100% notch",
                    div().w(px(200.)).child(crate::kit_slider::slider(
                        &self.volume,
                        "Volume",
                        "gallery-slider",
                        theme::raised().into(),
                        Some((
                            (1.0 / crate::ui::inspector::VOLUME_MAX) as f32,
                            theme::muted().into(),
                        )),
                        |_, _, _| {},
                        cx,
                    )),
                ),
                row(
                    "switch: on, off, locked",
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(
                            div()
                                .id("gallery-switch")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.switch_on = !this.switch_on;
                                    cx.notify();
                                }))
                                .child(theme::switch("gallery-switch-on", self.switch_on, false)),
                        )
                        .child(theme::switch("gallery-switch-off", false, false))
                        .child(theme::switch("gallery-switch-locked", true, true)),
                ),
            ],
        );
        let labels = section(
            "Labels and text",
            vec![
                row(
                    "h1, title, note",
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(home_ui::h1("Design system"))
                        .child(home_ui::title("Brand board"))
                        .child(home_ui::note("Every project follows it live")),
                ),
                row(
                    "format_tag, on a cover's light and dark grounds",
                    on_grounds(|| {
                        div()
                            .flex()
                            .gap(px(4.))
                            .child(home_ui::format_tag("9:16"))
                            .child(home_ui::format_tag("1:1"))
                            .child(home_ui::format_tag("16:9"))
                    }),
                ),
                row(
                    "kbd, kbd_group",
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(theme::kbd("esc"))
                        .child(theme::kbd_group(&["⌘", "K"]))
                        .child(theme::kbd_group(&["⇧", "⌘", "Z"])),
                ),
                row("tooltip_bubble", theme::tooltip_bubble("Undo (⌘Z)")),
                row(
                    "mixed: digits in the digit font",
                    div()
                        .text_size(px(12.))
                        .child(theme::mixed("4 scenes · 12s · 1920×1080")),
                ),
                row(
                    "field_label: icon, letter, word",
                    div()
                        .flex()
                        .gap(px(10.))
                        .text_size(px(12.))
                        .child(theme::field_label(
                            crate::presentation::field_glyph("opacity", None),
                            "Opacity",
                        ))
                        .child(theme::field_label(
                            crate::presentation::field_glyph("shape.size", Some(0)),
                            "Width",
                        ))
                        .child(theme::field_label(None, "Volume")),
                ),
                row(
                    "logo: agents and platforms",
                    div().flex().gap(px(10.)).children(
                        [
                            "claude",
                            "codex",
                            "instagram",
                            "tiktok",
                            "youtube",
                            "linkedin",
                            "x",
                        ]
                        .into_iter()
                        .map(|name| theme::logo(name, 18.)),
                    ),
                ),
                row(
                    "swatch, initial_square",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(home_ui::swatch(theme::accent(), 16.))
                        .child(home_ui::swatch(theme::success(), 16.))
                        .child(home_ui::swatch(theme::warn(), 16.))
                        .child(home_ui::swatch(theme::fg(), 16.))
                        .child(div().w(px(8.)))
                        .child(crate::home_shell::initial_square(None, 22.))
                        .child(crate::home_shell::initial_square(None, 32.)),
                ),
                row(
                    "mark, sparkle",
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(home_ui::mark(14.))
                        .child(home_ui::sparkle(14.)),
                ),
                row(
                    "a chip over a picture's light and dark",
                    on_grounds(|| {
                        div()
                            .px(px(6.))
                            .rounded_full()
                            .bg(theme::picture_chip())
                            .text_color(theme::on_picture_chip())
                            .text_size(px(10.5))
                            .child("1920×1080")
                    }),
                ),
            ],
        );
        let scenes = [
            StripScene {
                name: "Hook".into(),
                secs: 2.0,
                look: Built::Done,
            },
            StripScene {
                name: "Problem".into(),
                secs: 3.0,
                look: Built::Building,
            },
            StripScene {
                name: "Solution with a long name".into(),
                secs: 3.0,
                look: Built::Written,
            },
            StripScene {
                name: "Call to action".into(),
                secs: 2.0,
                look: Built::Written,
            },
        ];
        let strip = section(
            "Scene strip",
            vec![row(
                "done, building, written; a name cut short",
                div().w(px(320.)).child(home_ui::scene_strip(&scenes, 20.)),
            )],
        );
        let fields = self.fields();
        let menus = self.menus(window, cx);
        let feedback = self.feedback(cx);
        let layout = self.layout();
        let pages = self.pages(cx);
        let agent_bar = self.agent_bar(cx);
        let more = self.more_pages(cx);
        let status = self.status();
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .text_color(theme::fg())
            .child(
                div()
                    .id("gallery-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .p(px(24.))
                            .pt(px(48.))
                            .flex()
                            .flex_col()
                            .gap(px(28.))
                            .child(home_ui::h1("Components"))
                            .child(buttons)
                            .child(choices)
                            .child(fields)
                            .child(menus)
                            .child(feedback)
                            .child(labels)
                            .child(strip)
                            .child(layout)
                            .children(pages)
                            .child(agent_bar)
                            .children(more),
                    ),
            )
            .child(
                div()
                    .id("gallery-pressed")
                    .test_support()
                    .role(gpui::Role::Status)
                    .aria_label(status.clone())
                    .relative()
                    .child(crate::debug_control::target("gallery-pressed"))
                    .flex_none()
                    .px(px(24.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(theme::border())
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(status),
            )
    }
}

/// The made-up workspace the Brand page's pieces are drawn for: a few colors and type roles.
fn sample_workspace() -> motioon_model::workspace::Workspace {
    serde_json::from_value(serde_json::json!({
        "schema_version": motioon_model::workspace::WORKSPACE_SCHEMA_VERSION,
        "name": "Acme",
        "design_system": {
            "colors": [
                {"id": "primary", "name": "Ember", "value": "#e4572e"},
                {"id": "ground", "name": "Night", "value": "#1f2430"},
                {"id": "accent", "name": "", "value": "#f2c14e"},
                {"id": "paper", "name": "Paper", "value": "#f4efe6"}
            ],
            "fonts": [
                {"id": "display", "family": "Georgia", "weight": 700},
                {"id": "heading", "family": "Helvetica Neue", "weight": 600},
                {"id": "body", "family": "Helvetica Neue", "weight": 400},
                {"id": "caption", "family": "Menlo", "weight": 400}
            ]
        }
    }))
    .expect("the gallery's workspace is a workspace")
}

/// Opens the gallery in a window of its own, as the start window opens (in the back under
/// `MOTIOON_DEBUG_BACKGROUND`, driven by `MOTIOON_DEBUG_CONTROL`).
pub(crate) fn open(cx: &mut App) {
    let kind = crate::windows::Kind {
        title: "motioon components".into(),
        size: (900., 820.),
        min: None,
        place: crate::windows::Place::Centered,
        traffic_lights: (18., 18.),
        control: crate::windows::Control::Given,
    };
    let opened = crate::windows::open(cx, kind, |window, cx| {
        let view = cx.new(|cx| Gallery::new(window, cx));
        window.focus(&gpui::Focusable::focus_handle(view.read(cx), cx), cx);
        view
    });
    if let Err(e) = opened {
        eprintln!("motioon: could not open the component gallery: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::Gallery;
    use gpui::{
        AppContext as _, Bounds, Entity, TestAppContext, WindowBounds, WindowOptions, px, size,
    };
    use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};

    /// A press and its release at the middle of `bounds` (for a control found by its label).
    fn press_at(window: &mut gpui::Window, bounds: Bounds<gpui::Pixels>, cx: &mut gpui::App) {
        let at = bounds.center();
        window.pointer_down(at, gpui::MouseButton::Left, cx);
        window.pointer_up(at, gpui::MouseButton::Left, cx);
    }

    /// The gallery in a headless window, as gpui-kit opens one (its Root moves Tab along), tall
    /// enough for every control the tests press: one out of view cannot be pressed.
    fn open(cx: &mut TestAppContext) -> (gpui::AnyWindowHandle, Entity<Gallery>) {
        open_sized(cx, 1300.)
    }

    /// [`open`] in a window `height` tall.
    fn open_sized(
        cx: &mut TestAppContext,
        height: f32,
    ) -> (gpui::AnyWindowHandle, Entity<Gallery>) {
        // The targets the bar's tests look for are an earlier test window's too.
        crate::debug_control::forget_targets();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(900.), px(height)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    let view = cx.new(|cx| Gallery::new(window, cx));
                    window.focus(&gpui::Focusable::focus_handle(view.read(cx), cx), cx);
                    view
                },
            )
            .expect("the gallery opens")
        })
    }

    const BUTTONS: [&str; 13] = [
        "gallery-btn-primary",
        "gallery-btn-secondary",
        "gallery-btn-ghost",
        "gallery-small-filled",
        "gallery-small-framed",
        "gallery-answer-first",
        "gallery-answer-other",
        "gallery-ghost",
        "gallery-icon",
        "gallery-toast-info",
        "gallery-toast-done",
        "gallery-toast-warning",
        "gallery-toast-error",
    ];

    #[gpui_kit::test]
    fn every_button_runs_when_pressed(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        let (window, _) = open(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find("gallery-pressed").label(),
                Some("Nothing pressed yet")
            );
            for id in BUTTONS {
                window.click(id, cx);
                assert_eq!(
                    window.find("gallery-pressed").label(),
                    Some(format!("Pressed: {id}").as_str()),
                    "a press on {id} did not run it"
                );
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn every_button_is_reached_by_tab_and_run_by_enter(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        let (window, _) = open(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            for id in BUTTONS {
                let mut reached = false;
                for _ in 0..40 {
                    window.press("tab", cx);
                    if window.find(id).focused() == Some(true) {
                        reached = true;
                        break;
                    }
                }
                assert!(reached, "Tab never reached {id}");
                window.press("enter", cx);
                assert_eq!(
                    window.find("gallery-pressed").label(),
                    Some(format!("Pressed: {id}").as_str()),
                    "Enter on {id} did not run it"
                );
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_press_leaves_the_focus_where_it_was(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        let (window, _) = open(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("gallery-btn-primary", cx);
            assert_ne!(
                window.find("gallery-btn-primary").focused(),
                Some(true),
                "a press took the focus, as a button on the Mac does not"
            );
        })
        .unwrap();
    }

    /// An editor icon button with the keys: Space runs it, and the editor's own Space (play)
    /// does not run as well.
    struct KeysProbe {
        root: gpui::FocusHandle,
        button: gpui::FocusHandle,
        clicks: std::rc::Rc<std::cell::Cell<u32>>,
        plays: std::rc::Rc<std::cell::Cell<u32>>,
    }

    impl gpui::Render for KeysProbe {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};
            let (clicks, plays) = (self.clicks.clone(), self.plays.clone());
            gpui::div()
                .size_full()
                .key_context("Editor")
                .track_focus(&self.root)
                .on_action(move |_: &crate::commands::TogglePlay, _, _| plays.set(plays.get() + 1))
                .child(
                    crate::theme::icon_button("probe-zoom", "zoom-in", "Zoom in", true)
                        .track_focus(&self.button)
                        .on_click(move |_, _, _| clicks.set(clicks.get() + 1)),
                )
        }
    }

    #[gpui_kit::test]
    fn space_on_a_focused_icon_button_runs_it_and_not_play(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        cx.update(gpui_kit::init);
        cx.update(|cx| cx.bind_keys(crate::commands::key_bindings(|_| true)));
        let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
        let plays = std::rc::Rc::new(std::cell::Cell::new(0));
        let (c, p) = (clicks.clone(), plays.clone());
        let (window, _) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    let view = cx.new(|cx| KeysProbe {
                        root: cx.focus_handle(),
                        button: cx.focus_handle().tab_stop(true),
                        clicks: c,
                        plays: p,
                    });
                    let button = view.read(cx).button.clone();
                    window.focus(&button, cx);
                    view
                })
            })
            .expect("the probe opens");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.press("space", cx);
        })
        .unwrap();
        assert_eq!(clicks.get(), 1, "Space did not run the focused button");
        assert_eq!(plays.get(), 0, "Space also ran the editor's play");
    }

    #[gpui_kit::test]
    fn a_disabled_button_does_nothing(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        let (window, _) = open(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("gallery-icon-off").disabled(), Some(true));
            window.click("gallery-icon-off", cx);
            assert_eq!(
                window.find("gallery-pressed").label(),
                Some("Nothing pressed yet")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_menu_opens_under_its_trigger_and_a_row_runs_and_closes_it(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        let (window, _) = open(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("gallery-menu-duplicate").is_none());
            window.click("gallery-menu-open", cx);
            window.render_frame(cx);
            let trigger = window.find("gallery-menu-open").bounds();
            let row = window.find("gallery-menu-duplicate").bounds();
            assert!(
                row.top() >= trigger.bottom(),
                "the menu is not under its trigger"
            );
            window.click("gallery-menu-duplicate", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("gallery-pressed").label(),
                Some("Pressed: gallery-menu-duplicate")
            );
            assert!(window.try_find("gallery-menu-duplicate").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_modal_closes_on_escape_or_an_answer_not_on_a_press_inside_it(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        let (window, _) = open(cx);
        // The dialog takes its place and the focus in effects run after the press: each step
        // is its own update, with what it set off run in between.
        fn step(
            cx: &mut TestAppContext,
            window: gpui::AnyWindowHandle,
            f: impl FnOnce(&mut gpui::Window, &mut gpui::App),
        ) {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                f(window, cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
        step(cx, window, |window, cx| {
            window.click("gallery-dialog-open", cx)
        });
        step(cx, window, |window, _| {
            assert!(window.try_find("gallery-dialog-delete").is_some())
        });
        step(cx, window, |window, cx| window.press("escape", cx));
        step(cx, window, |window, _| {
            assert!(window.try_find("gallery-dialog-delete").is_none())
        });
        step(cx, window, |window, cx| {
            window.click("gallery-dialog-open", cx)
        });
        step(cx, window, |window, cx| window.click("gallery-dialog", cx));
        step(cx, window, |window, _| {
            assert!(
                window.try_find("gallery-dialog-delete").is_some(),
                "a press on the modal's own text closed it"
            )
        });
        step(cx, window, |window, cx| {
            window.click("gallery-dialog-delete", cx)
        });
        step(cx, window, |window, _| {
            assert_eq!(
                window.find("gallery-pressed").label(),
                Some("Pressed: gallery-dialog-delete")
            );
            assert!(window.try_find("gallery-dialog-delete").is_none());
        });
    }

    #[gpui_kit::test]
    fn a_field_takes_what_is_typed_in_it(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        let (window, _) = open(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let field = window.find_by_label("Name the video").bounds();
            press_at(window, field, cx);
            window.input("Launch teaser", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find_by_label("Name the video").value(),
                Some("Launch teaser")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_slider_follows_a_drag(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        let (window, gallery) = open(cx);
        let before = cx.update(|cx| gallery.read(cx).volume.read(cx).value().end());
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let track = window.find_by_label("Volume").bounds();
            let from = track.center();
            let to = gpui::point(track.right() - px(2.), from.y);
            window.drag(from, to, cx);
            window.render_frame(cx);
        })
        .unwrap();
        let after = cx.update(|cx| gallery.read(cx).volume.read(cx).value().end());
        assert!(
            after > before,
            "a drag to the right left the volume at {after}"
        );
    }

    #[gpui_kit::test]
    fn a_project_cards_delete_button_deletes_without_opening_the_project(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        // The page pieces are at the gallery's foot.
        let (window, _) = open_sized(cx, 5200.);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("project-card:gallery-card-ready", cx);
            assert_eq!(
                window.find("gallery-pressed").label(),
                Some("Pressed: gallery-card")
            );
            window.click("project-delete:gallery-card-ready", cx);
            assert_eq!(
                window.find("gallery-pressed").label(),
                Some("Pressed: gallery-card-delete"),
                "the delete button opened the project too, or did nothing"
            );
            for id in ["gallery-answer-shorten", "gallery-answer-keep"] {
                window.click(id, cx);
                assert_eq!(
                    window.find("gallery-pressed").label(),
                    Some(format!("Pressed: {id}").as_str())
                );
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_agent_bars_controls_run_when_pressed(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        // The agent bar is at the gallery's foot.
        let (window, gallery) = open_sized(cx, 8000.);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // Found by their targets, as the scenarios find them: each is in one bar only.
            for (target, pressed) in [
                ("bar-stop", "gallery-bar-stop"),
                ("bar-queue", "gallery-bar-queue"),
                ("bar-unread", "gallery-bar-unread"),
                ("bar-line-close", "gallery-line-close"),
                ("bar-working-line", "gallery-working-line"),
            ] {
                let bounds = crate::debug_control::bounds_in(window, target)
                    .unwrap_or_else(|| panic!("nothing called {target} is drawn"));
                press_at(window, bounds, cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find("gallery-pressed").label(),
                    Some(format!("Pressed: {pressed}").as_str()),
                    "a press on {target} did not run it"
                );
            }
            window.click("gallery-line-undo", cx);
            assert_eq!(
                window.find("gallery-pressed").label(),
                Some("Pressed: gallery-line-undo")
            );
        })
        .unwrap();
        // The conversation's tool calls unfold on a press on their header.
        cx.update_window(window, |_, window, cx| {
            let header = crate::debug_control::bounds_in(window, "gallery-tools:0")
                .expect("the tool calls' header is drawn");
            press_at(window, header, cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.update(|cx| assert!(gallery.read(cx).tools_open));
    }

    #[gpui_kit::test]
    fn a_cards_own_buttons_do_not_open_the_card(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        // The library, Components and result pieces are near the gallery's foot.
        let (window, _) = open_sized(cx, 16000.);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            for (id, pressed) in [
                ("library-name-tag", "gallery-library-card"),
                ("library-fork:name-tag", "gallery-library-fork"),
                ("result-download", "gallery-download"),
                ("component-lower-third", "gallery-component"),
                ("ds-remove-color:primary", "gallery-ds-remove"),
                ("ds-add-color", "gallery-ds-add"),
            ] {
                window.click(id, cx);
                assert_eq!(
                    window.find("gallery-pressed").label(),
                    Some(format!("Pressed: {pressed}").as_str()),
                    "a press on {id} ran something else"
                );
            }
            // The check's button is a plain element: found by its target, as the scenarios do.
            let bounds = crate::debug_control::bounds_in(window, "check:0")
                .expect("the first check's button is drawn");
            press_at(window, bounds, cx);
            window.render_frame(cx);
            assert_eq!(
                window.find("gallery-pressed").label(),
                Some("Pressed: gallery-check-fix")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_segmented_choice_and_a_switch_change_with_a_press(cx: &mut TestAppContext) {
        let _serial = crate::start_window_tests::serial();
        let (window, _) = open(cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // gpui-kit's tabs are known by their label; the switch by its id.
            let light = window.find_by_label("Light").bounds();
            press_at(window, light, cx);
            let switch = window.find("gallery-switch-on").bounds();
            press_at(window, switch, cx);
            window.render_frame(cx);
            assert_eq!(
                window.find_by_label("Light").selected(),
                Some(true),
                "the segmented choice did not move to Light"
            );
            assert_eq!(
                window.find("gallery-switch-on").checked(),
                Some(false),
                "the switch did not turn off"
            );
        })
        .unwrap();
    }
}
