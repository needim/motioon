//! How the agent bar is drawn (`agent_bar.rs` holds what it does): the bar at the bottom of
//! the screen, in the page's flow; above it, floating over the page, the sheet with the
//! conversation, a one-line result, the agent's questions, the agent menu and the whole
//! conversation; over the window, the drop target for images.

use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use motioon_agent::{AgentKind, ToolStatus};
use motioon_mcp::Question;
use motioon_production::chat::{ChatStatus, Entry};

use crate::agent_bar::{Chip, ChipLook, Sheet, TalkError, agent_ready, conversations, shown_words};
use crate::focus::{FocusItem as _, KitField as _, MenuTrap as _};
use crate::home::{Home, Screen, WsTab};
use crate::home_ui::{ghost_btn, mark, seg_fill, seg_fill_item};
use crate::project_screen::ProjectTab;
use crate::running::{Asker, Waiting};
use crate::theme;

/// How wide the bar is at most.
const BAR_W: f32 = 720.;

/// Room every page leaves under its last line for the bar floating over it.
pub const BAR_ROOM: f32 = 150.;

/// A turn of a conversation folded into a row: what was asked, what came of it, its change.
struct Turn {
    ask: String,
    result: String,
    change: Option<(Option<usize>, bool)>,
}

/// The turns of a conversation (each begins with the person's words).
fn turns(entries: &[Entry]) -> Vec<Turn> {
    let mut out: Vec<Turn> = Vec::new();
    for e in entries {
        match e {
            Entry::You(t) => out.push(Turn {
                ask: shown_words(t).lines().next().unwrap_or("").to_string(),
                result: String::new(),
                change: None,
            }),
            Entry::Agent(_) => {
                if let Some(t) = out.last_mut()
                    && t.result.is_empty()
                {
                    t.result = "Answered".into();
                }
            }
            Entry::Changed {
                label,
                turn,
                undone,
            } => {
                if let Some(t) = out.last_mut() {
                    t.result = if *undone {
                        format!("{label} · undone")
                    } else {
                        label.clone()
                    };
                    t.change = Some((*turn, *undone));
                }
            }
            Entry::Error(_) => {
                if let Some(t) = out.last_mut() {
                    t.result = "Stopped".into();
                }
            }
            Entry::Tool { .. } => {}
        }
    }
    out
}

impl Home {
    /// The page, the bar under it, and what floats over them.
    pub(crate) fn with_bar(
        &mut self,
        page: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entries: Vec<Entry> = self.bar_entries(cx);
        // The words drawn this frame register again for the text selection.
        self.text_sel.begin_frame();
        if self.bar.sheet == Sheet::Open {
            self.bar.seen = entries.len();
            self.bar.scroll.follow(&entries);
        }
        // Where the bar is the page's one field (a workspace's first video), it has the keys:
        // what is typed goes into it, as its look says.
        if self.makes_video() {
            let input = gpui::Focusable::focus_handle(self.bar.input.read(cx), cx);
            if window.focused(cx).is_none_or(|f| f == self.focus) && !input.is_focused(window) {
                window.focus(&input, cx);
            }
        }
        let room = f32::from(window.viewport_size().height);
        let above = self.above_bar(&entries, room, window, cx);
        let suggestions = self.suggestion_row(cx);
        let bar = self.bar_box(&entries, window, cx);
        let dropping = self.bar.dropping;
        div()
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .on_drag_move::<gpui::ExternalPaths>(cx.listener(
                |this, ev: &gpui::DragMoveEvent<gpui::ExternalPaths>, _, cx| {
                    let n = ev
                        .drag(cx)
                        .paths()
                        .iter()
                        .filter(|p| crate::chat_images::is_attachable(p))
                        .count();
                    if this.bar.dropping != Some(n) {
                        this.bar.dropping = Some(n);
                        cx.notify();
                    }
                },
            ))
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                this.bar.dropping = None;
                // Dropped on a logo's place (Brand): it becomes the logo, not something to send.
                match this.brand.logo_drop.take() {
                    Some(slot) => this.drop_logo(slot, paths.paths()),
                    None => this.attach(paths.paths().to_vec(), cx),
                }
                cx.notify();
            }))
            .child(div().flex_1().min_h_0().child(page))
            // The bar floats over the page's foot, the page fading into the window behind it:
            // the page is not cut short, and every page leaves room below its last line
            // (`BAR_ROOM`) so all of it can be scrolled above the bar.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .pt(px(28.))
                    .bg(gpui::linear_gradient(
                        180.,
                        gpui::linear_color_stop(
                            gpui::Rgba {
                                a: 0.,
                                ..theme::bg()
                            },
                            0.,
                        ),
                        gpui::linear_color_stop(theme::bg(), 0.35),
                    ))
                    .px(px(24.))
                    .pb(px(16.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(BAR_W))
                            .flex()
                            .flex_col()
                            .children(suggestions.map(|s| div().occlude().child(s)))
                            // The bar and what opens over it take the clicks on them: the
                            // buttons of the page behind were pressed through them.
                            .child(
                                div()
                                    .relative()
                                    .child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .right_0()
                                            .bottom(gpui::relative(1.))
                                            .pb(px(8.))
                                            .child(div().occlude().child(above)),
                                    )
                                    .child(div().occlude().child(bar)),
                            ),
                    ),
            )
            .when_some(
                dropping.filter(|_| self.brand.logo_drop.is_none()),
                |d, n| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(theme::scrim())
                            .on_mouse_move(cx.listener(|this, _, _, cx| {
                                this.bar.dropping = None;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .bottom(px(16.))
                                    .px(px(24.))
                                    .flex()
                                    .justify_center()
                                    .child(
                                        div()
                                            .w_full()
                                            .max_w(px(BAR_W))
                                            .p(px(6.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .rounded(px(12.))
                                            .border_1()
                                            .border_color(theme::accent())
                                            .bg(theme::accent_bg())
                                            .child(
                                                div()
                                                    .h(px(32.))
                                                    .px(px(8.))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(10.))
                                                    .child(
                                                        div()
                                                            .text_size(px(13.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .child(if n == 0 {
                                                                "Drop to add it to Media"
                                                                    .to_string()
                                                            } else {
                                                                format!(
                                                                    "Drop to attach {}",
                                                                    crate::theme::count(n, "image")
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .text_color(theme::muted())
                                                            .child(if n == 0 {
                                                                ""
                                                            } else {
                                                                "to your next message"
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .h(px(28.))
                                                    .px(px(8.))
                                                    .flex()
                                                    .items_center()
                                                    .text_size(px(11.5))
                                                    .text_color(theme::muted())
                                                    .child("Footage and music go to Media"),
                                            ),
                                    ),
                            ),
                    )
                },
            )
            .into_any_element()
    }

    /// Over the bar: the whole conversation, the sheet, the questions or a one-line result.
    fn above_bar(
        &mut self,
        entries: &[Entry],
        room: f32,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let questions = self.bar_questions(cx);
        let mut col = div().flex().flex_col().gap(px(8.));
        match self.bar.sheet {
            Sheet::Whole => col = col.child(self.whole(entries, (room - 140.).max(240.), cx)),
            Sheet::Open
                if !entries.is_empty()
                    || self.building(cx).is_some()
                    || self.talk_error().is_some()
                    || !questions.is_empty() =>
            {
                col = col.child(self.sheet_panel(
                    entries,
                    &questions,
                    (room - 220.).clamp(200., 460.),
                    window,
                    cx,
                ))
            }
            _ if !questions.is_empty() => {
                col = col.child(self.sheet_panel(
                    &[],
                    &questions,
                    (room - 220.).clamp(200., 460.),
                    window,
                    cx,
                ))
            }
            _ => {
                if let Some(line) = self
                    .working_line(entries, cx)
                    .or_else(|| self.result_line(entries, cx))
                {
                    col = col.child(line);
                }
            }
        }
        col.into_any_element()
    }

    pub(crate) fn talk_error(&self) -> Option<TalkError> {
        self.project.as_ref().and_then(|p| p.chat_error.clone())
    }

    /// What the agent could be asked here, over the bar while nothing else is.
    fn suggestion_row(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let quiet = self.bar.sheet == Sheet::Folded
            && self.bar_questions(cx).is_empty()
            && !self.bar.menu
            && self.bar.input.read(cx).value().is_empty()
            && self.bar.images.is_empty()
            && !self.makes_video();
        // A change waiting to be looked at has its line here instead (a kept conversation's too).
        let entries = self.bar_entries(cx);
        // The change line over the bar (shown for an undone change too) has the place.
        let entries_quiet = self.bar.line_closed == Some(entries.len())
            || !entries
                .iter()
                .rev()
                .take_while(|e| !matches!(e, Entry::You(_)))
                .any(|e| matches!(e, Entry::Changed { .. }));
        // While the agent works, the line saying so is over the bar instead.
        let working = self
            .talk(cx)
            .is_some_and(|c| matches!(c.status(), ChatStatus::Busy | ChatStatus::Starting));
        if !quiet || !entries_quiet || working {
            return None;
        }
        let suggestions = self.suggestions();
        if suggestions.is_empty() {
            return None;
        }
        Some(
            div()
                .pb(px(8.))
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(px(6.))
                .children(suggestions.into_iter().enumerate().map(|(i, s)| {
                    let text = s.clone();
                    suggestion(i, s).on_click(cx.listener(move |this, _, window, cx| {
                        this.bar_say(text.clone(), window, cx);
                        cx.notify();
                    }))
                }))
                .into_any_element(),
        )
    }

    /// What the agent could be asked here.
    fn suggestions(&self) -> Vec<String> {
        if let Some(p) = &self.project {
            let square = p
                .session
                .lock()
                .map(|s| {
                    s.project()
                        .formats
                        .iter()
                        .any(|f| f.enabled && f.width == f.height)
                })
                .unwrap_or(false);
            return match p.tab {
                ProjectTab::Result
                    if motioon_model::productions::list(&p.path)
                        .iter()
                        .all(|(_, r)| r.phase != motioon_model::productions::Phase::Done) =>
                {
                    Vec::new()
                }
                ProjectTab::Result => {
                    let mut out = vec!["Land the title on the beat".to_string()];
                    if !square {
                        out.push("Make a 1:1 version".into());
                    }
                    out
                }
                ProjectTab::Storyboard => {
                    vec!["Make it 10 seconds".into(), "Make it more playful".into()]
                }
            };
        }
        // Asked only where they have an answer (no "which is not described" when all are).
        let w = self.current().and_then(|e| e.workspace.as_ref());
        let made = self.infos.as_ref().is_some_and(|(_, _, infos)| {
            infos
                .iter()
                .any(|i| i.state == crate::home_data::State::Ready)
        });
        match self.screen {
            Screen::Workspace(WsTab::Projects) if made => vec![
                "A Reels version of the last video".into(),
                "What changed since the last export?".into(),
            ],
            Screen::Workspace(WsTab::Projects) => vec!["Ideas for our first video".into()],
            // Reading the site again needs a site to read.
            Screen::Workspace(WsTab::Overview) if w.is_some_and(|w| !w.links.is_empty()) => vec![
                "What is missing from this workspace?".into(),
                "Read our site again and update the brand".into(),
            ],
            Screen::Workspace(WsTab::Overview) => vec![
                "What is missing from this workspace?".into(),
                "Draft our brand from its website".into(),
            ],
            Screen::Workspace(WsTab::Design) => vec![
                "Show me the brand board".into(),
                "Is any text hard to read on its color?".into(),
            ],
            Screen::Workspace(WsTab::Components) if w.is_some_and(|w| !w.components.is_empty()) => {
                vec!["Which components are not used?".into()]
            }
            Screen::Workspace(WsTab::Components) => {
                vec!["An end card in our brand, as a component".into()]
            }
            Screen::Workspace(WsTab::Media)
                if w.is_some_and(|w| w.media.iter().any(|m| m.description.trim().is_empty())) =>
            {
                vec!["Which media is not described yet?".into()]
            }
            Screen::Workspace(WsTab::Media) if w.is_some_and(|w| w.media.is_empty()) => {
                vec!["Bring in our logo from our site".into()]
            }
            Screen::Workspace(WsTab::Media) => vec!["Which picture fits an end card?".into()],
            Screen::Workspace(WsTab::Skills) if made => {
                vec!["Write a skill from how the last video was made".into()]
            }
            Screen::Workspace(WsTab::Skills) => {
                vec!["How should our launch videos be made?".into()]
            }
            Screen::Workspace(WsTab::Library) => vec!["An end card with a QR code".into()],
            _ => Vec::new(),
        }
    }

    /// "One thing to decide": a question with its answers.
    fn question_card(
        &mut self,
        qi: usize,
        asker: &Asker,
        q: &Question,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut choices = div().flex().flex_wrap().items_center().gap(px(6.));
        for (i, ch) in q.choices.iter().enumerate() {
            let (id, label, asker) = (q.id, ch.label.clone(), asker.clone());
            let b = crate::home_ui::answer_area(
                format!("bar-answer:{qi}:{i}"),
                ch.label.clone(),
                i == 0,
            )
            .child(crate::debug_control::target(format!("bar-answer:{i}")));
            choices = choices.child(crate::home_ui::control(
                b,
                self,
                window,
                cx,
                (
                    "Assistant questions",
                    format!("bar-answer:{qi}:{i}"),
                    ch.label.clone(),
                    None,
                ),
                move |this, _, cx| {
                    this.answer(&asker, id, &label, cx);
                    cx.notify();
                },
            ));
        }
        question_card(q.text.clone(), choices)
    }

    /// While the agent works with the conversation folded away: what it is doing, in a line
    /// over the bar that opens the conversation again.
    fn working_line(&mut self, entries: &[Entry], cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.building(cx).is_none()
            && !self
                .talk(cx)
                .is_some_and(|c| matches!(c.status(), ChatStatus::Busy | ChatStatus::Starting))
        {
            return None;
        }
        // The step it is on: its last tool since the last message, or its last words.
        let doing = entries
            .iter()
            .rev()
            .take_while(|e| !matches!(e, Entry::You(_)))
            .find_map(|e| match e {
                Entry::Tool { title, .. } => Some(title.clone()),
                Entry::Agent(t) => t
                    .lines()
                    .rev()
                    .map(crate::markdown::plain)
                    .find(|l| !l.is_empty()),
                _ => None,
            });
        Some(
            div()
                .flex()
                .child(
                    working_line(
                        self.building(cx).map_or("Working…", |production| {
                            match production.record().phase {
                                motioon_model::productions::Phase::Preparing => "Preparing…",
                                motioon_model::productions::Phase::Reviewing => "Reviewing…",
                                motioon_model::productions::Phase::Refining => "Refining…",
                                _ => "Building…",
                            }
                        }),
                        doing,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.bar.sheet = Sheet::Open;
                        cx.notify();
                    })),
                )
                .into_any_element(),
        )
    }

    /// A short result while the sheet is folded: "Storyboard changed · Undo · Show the
    /// conversation". It stays until the next message.
    fn result_line(&mut self, entries: &[Entry], cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.bar.seen < entries.len() || self.bar.line_closed == Some(entries.len()) {
            return None;
        }
        let (label, turn, undone) = entries
            .iter()
            .rev()
            .take_while(|e| !matches!(e, Entry::You(_)))
            .find_map(|e| match e {
                Entry::Changed {
                    label,
                    turn,
                    undone,
                } => Some((label.clone(), *turn, *undone)),
                _ => None,
            })?;
        let n = entries.len();
        Some(
            result_line(
                &label,
                undone,
                self.change_links("bar-line", turn, undone, cx),
                cx.listener(|this, _, _, cx| {
                    this.bar.sheet = Sheet::Open;
                    cx.notify();
                }),
                cx.listener(move |this, _, _, cx| {
                    this.bar.line_closed = Some(n);
                    cx.notify();
                }),
            )
            .into_any_element(),
        )
    }

    /// "Undo" for a change the agent made (none once undone, or read from a file).
    fn change_links(
        &mut self,
        id: &str,
        turn: Option<usize>,
        undone: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(turn) = turn.filter(|_| !undone) else {
            return Vec::new();
        };
        vec![
            ghost_btn(format!("{id}-undo"), "Undo")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.undo_turn(turn, cx);
                    cx.notify();
                }))
                .into_any_element(),
        ]
    }

    /// A turn folded into a row: what was asked, what came of it, Undo.
    fn turn_row(&mut self, id: String, t: Turn, live: bool, cx: &mut Context<Self>) -> AnyElement {
        let undo = t
            .change
            .and_then(|(turn, undone)| turn.filter(|_| live && !undone));
        turn_row(
            t.ask,
            t.result,
            undo.map(|turn| {
                ghost_btn(format!("{id}-undo"), "Undo")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.undo_turn(turn, cx);
                        cx.notify();
                    }))
                    .into_any_element()
            }),
        )
        .into_any_element()
    }

    /// The lines of a turn as they are said: the person's words, the agent's steps in one line,
    /// its answer, what it changed.
    /// `base` numbers its lines for the text selection apart from other conversations shown.
    fn turn_lines(
        &mut self,
        entries: &[Entry],
        from: usize,
        base: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let sel = self.text_sel.clone();
        let select = |i: usize| {
            Some(crate::markdown::Selectable {
                sel: &sel,
                msg: base + i,
            })
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        // The tool calls one after another, as the editor's chat shows them: where they
        // start, and a row each.
        let mut steps: Option<(usize, Vec<crate::chat_view::ToolRow>)> = None;
        let flush = |rows: &mut Vec<AnyElement>,
                     steps: &mut Option<(usize, Vec<crate::chat_view::ToolRow>)>,
                     groups: &std::collections::HashSet<usize>,
                     cx: &mut Context<Self>| {
            if let Some((start, tools)) = steps.take() {
                let key = base + start;
                let toggled = groups.contains(&key);
                rows.push(
                    crate::chat_view::tool_group(
                        "bar-tools",
                        key,
                        tools,
                        toggled,
                        cx.listener(move |this, _, _, cx| {
                            if !this.bar.tool_groups.remove(&key) {
                                this.bar.tool_groups.insert(key);
                            }
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                );
            }
        };
        for (i, e) in entries.iter().enumerate().skip(from) {
            match e {
                Entry::Tool {
                    name,
                    title,
                    status,
                    ..
                } => {
                    steps
                        .get_or_insert_with(|| (i, Vec::new()))
                        .1
                        .push(crate::chat_view::ToolRow {
                            icon: crate::chat_view::tool_icon(name.as_deref()),
                            verb: title.clone(),
                            status: *status,
                        })
                }
                Entry::You(t) => {
                    flush(&mut rows, &mut steps, &self.bar.tool_groups, cx);
                    rows.push(you_line(t, select(i)).into_any_element());
                }
                Entry::Agent(t) => {
                    flush(&mut rows, &mut steps, &self.bar.tool_groups, cx);
                    rows.push(agent_line(t, select(i)).into_any_element());
                }
                Entry::Error(t) => {
                    flush(&mut rows, &mut steps, &self.bar.tool_groups, cx);
                    rows.push(error_line(t.clone()).into_any_element());
                }
                Entry::Changed {
                    label,
                    turn,
                    undone,
                } => {
                    flush(&mut rows, &mut steps, &self.bar.tool_groups, cx);
                    let links = self.change_links(&format!("bar-change-{i}"), *turn, *undone, cx);
                    rows.push(change_line(label, *undone, links).into_any_element());
                }
            }
        }
        flush(&mut rows, &mut steps, &self.bar.tool_groups, cx);
        rows
    }

    /// The sheet: the current turn (the earlier ones folded into rows on request), the build
    /// going on, the agent's questions.
    fn sheet_panel(
        &mut self,
        entries: &[Entry],
        questions: &[Waiting],
        max_h: f32,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let last_you = entries
            .iter()
            .rposition(|e| matches!(e, Entry::You(_)))
            .unwrap_or(0);
        let earlier = turns(&entries[..last_you]);
        let busy = self
            .talk(cx)
            .is_some_and(|c| matches!(c.status(), ChatStatus::Busy | ChatStatus::Starting));
        let mut list = div().flex().flex_col().gap(px(12.)).min_w_0();
        if !earlier.is_empty() {
            let n = earlier.len();
            list = list.child(
                div()
                    .id("bar-earlier")
                    .relative()
                    .child(crate::debug_control::target("bar-earlier"))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .child(
                        theme::icon(
                            if self.bar.earlier {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            11.,
                        )
                        .text_color(theme::muted()),
                    )
                    .child(crate::theme::count(n, "earlier turn"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.bar.earlier = !this.bar.earlier;
                        cx.notify();
                    })),
            );
            if self.bar.earlier {
                for (i, t) in earlier.into_iter().enumerate() {
                    let row = self.turn_row(format!("bar-turn-{i}"), t, true, cx);
                    list = list.child(row);
                }
            }
        }
        if let Some(pr) = self.building(cx) {
            let r = pr.record();
            list = list.child(div().text_size(px(13.)).line_height(px(20.)).text_color(theme::fg()).child("Building the video from the storyboard, scene by scene. It goes on when you leave this screen."));
            if !r.agent.steps.is_empty() {
                // The build's steps as the conversation's tool calls are shown.
                let rows = r
                    .agent
                    .steps
                    .iter()
                    .map(|step| {
                        // A step is a tool's name (a title in builds recorded before names).
                        let name = motioon_agent::motioon_tool(step).unwrap_or(step);
                        crate::chat_view::ToolRow {
                            icon: crate::chat_view::tool_icon(Some(name)),
                            verb: motioon_production::chat::tool_done(name),
                            status: ToolStatus::Done,
                        }
                    })
                    .collect();
                let toggled = self.bar.tool_groups.contains(&usize::MAX);
                list = list.child(crate::chat_view::tool_group(
                    "bar-build",
                    0,
                    rows,
                    toggled,
                    cx.listener(|this, _, _, cx| {
                        if !this.bar.tool_groups.remove(&usize::MAX) {
                            this.bar.tool_groups.insert(usize::MAX);
                        }
                        cx.notify();
                    }),
                ));
            }
        }
        if let Some(e) = self.talk_error() {
            list = list.child(start_error_line(&e));
        }
        if !entries.is_empty() {
            list = list.children(self.turn_lines(entries, last_you, 0, cx));
        }
        if busy {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(theme::spinner(12., theme::accent()))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child("Working…"),
                    ),
            );
        }
        for (qi, w) in questions.iter().enumerate() {
            let card = self.question_card(qi, &w.asker, &w.question, window, cx);
            list = list.child(card);
        }
        let queued: Vec<String> = self
            .talk(cx)
            .map(|c| {
                c.queued_messages()
                    .map(|t| shown_words(t).to_string())
                    .collect()
            })
            .unwrap_or_default();
        if !queued.is_empty() {
            list = list.child(
                div()
                    .pt(px(10.))
                    .border_t_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child("Queued for the next turns"),
                    )
                    .children(queued.into_iter().enumerate().map(|(i, text)| {
                        div()
                            .relative()
                            .child(crate::debug_control::target(format!("bar-queued:{i}")))
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .bg(theme::surface())
                            .text_size(px(12.5))
                            .line_height(px(18.))
                            .text_color(theme::fg2())
                            .child(text)
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .overflow_hidden()
            .child(self.sheet_header(cx))
            // The target outside the scrolling list: in it, it would count as content and let
            // the list scroll by its padding (an empty space under the last line).
            .child(
                div()
                    .relative()
                    .child(crate::debug_control::target("bar-sheet"))
                    .child(
                        self.selecting(
                            div()
                                .id("bar-sheet")
                                .max_h(px(max_h))
                                .overflow_y_scroll()
                                .track_scroll(&self.bar.scroll.handle)
                                .p(px(14.))
                                .child(list),
                            cx,
                        ),
                    ),
            )
            .into_any_element()
    }

    /// A list whose words can be selected as in the editor's chat: drag, double or triple
    /// click, ⌘C (the window's root copies; a press clears it first, see `Home::render`).
    fn selecting(
        &self,
        list: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        list.on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                if this.text_sel.mouse_down(ev.position, ev.click_count) {
                    // ⌘C goes to the window (copy), not to the bar's field.
                    window.focus(&this.focus, cx);
                }
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
            if !this.text_sel.is_dragging() {
                return;
            }
            if ev.pressed_button == Some(gpui::MouseButton::Left) {
                this.text_sel.drag_to(ev.position);
            } else {
                this.text_sel.end_drag();
            }
            cx.notify();
        }))
        .on_mouse_up(
            gpui::MouseButton::Left,
            cx.listener(|this, _: &gpui::MouseUpEvent, _, _| this.text_sel.end_drag()),
        )
        .on_mouse_up_out(
            gpui::MouseButton::Left,
            cx.listener(|this, _: &gpui::MouseUpEvent, _, _| this.text_sel.end_drag()),
        )
    }

    /// The sheet's header: the mark, "Agent", History, fold.
    fn sheet_header(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        sheet_header(
            cx.listener(|this, _, _, cx| {
                this.bar.sheet = Sheet::Whole;
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.bar.sheet = Sheet::Folded;
                cx.notify();
            }),
        )
    }

    /// The bar: images going with the message, the words, the controls.
    fn bar_box(
        &mut self,
        entries: &[Entry],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let unread = self.bar.sheet != Sheet::Open
            && self.bar.seen < entries.len()
            && entries
                .last()
                .is_some_and(|e| matches!(e, Entry::Agent(_) | Entry::Changed { .. }));
        let history = self.bar.sheet == Sheet::Folded && !unread && !entries.is_empty();
        let working = self.working_label(cx);
        let busy = working.is_some()
            || self
                .talk(cx)
                .is_some_and(|c| matches!(c.status(), ChatStatus::Busy));
        let kind = crate::prefs::agent().kind();
        let no_agent = !agent_ready(kind);
        let makes_video = self.makes_video();
        let placeholder = if makes_video {
            "Describe the video: what it is for, who watches it, how long".to_string()
        } else if no_agent {
            format!("Connect {} to talk to the agent", kind.label())
        } else if !self.bar_questions(cx).is_empty() {
            "Or write your own answer".to_string()
        } else if busy {
            "Add to the queue".to_string()
        } else {
            self.placeholder()
        };
        if self
            .bar
            .input
            .read(cx)
            .presentation()
            .placeholder()
            .as_ref()
            != placeholder.as_str()
        {
            self.bar
                .input
                .update(cx, |i, cx| i.set_placeholder(placeholder, window, cx));
        }
        let (chips, _) = self.bar_context();
        let images = (!self.bar.images.is_empty()).then(|| self.image_strip(kind, cx));
        let focus_input = self.bar.input.clone();
        let agent_button = self.agent_button(false, cx);
        let chip_els: Vec<AnyElement> = match &working {
            Some(w) => vec![working_chip(w.clone()).into_any_element()],
            None => chips
                .into_iter()
                .enumerate()
                .map(|(i, c)| chip_el(i, c))
                .collect(),
        };
        let queued = self.talk(cx).map_or(0, |c| c.queued());
        let send = home_ui_send(self, window, cx);
        let tops = self.bar.tops.clone();
        bar_frame(busy || makes_video)
            .child(
                gpui::canvas(
                    move |b, _, _| tops.set([Some(b.top()), tops.get()[1]]),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(images)
            .child(bar_input(
                &focus_input,
                crate::kit_field::area(&self.bar.input, 13.5)
                    .aria_label("Message")
                    .on_paste({
                        let home = cx.entity().downgrade();
                        move |item, _, cx| {
                            let Some(pasted) = crate::kit_field::pasted_media(item) else {
                                return false;
                            };
                            let _ = home.update(cx, |this, cx| {
                                match pasted {
                                    crate::kit_field::Pasted::Files(files) => {
                                        this.attach(files, cx)
                                    }
                                    crate::kit_field::Pasted::Image(bytes, ext) => {
                                        this.attach_bytes(&bytes, ext)
                                    }
                                }
                                cx.notify();
                            });
                            true
                        }
                    }),
            ))
            .child(
                bar_row()
                    .child(attach_button().on_click(cx.listener(|this, _, _, cx| {
                        this.pick_images(cx);
                        cx.notify();
                    })))
                    .child(agent_button)
                    .when(unread, |d| {
                        d.child(unread_pill().on_click(cx.listener(|this, _, _, cx| {
                            this.bar.sheet = Sheet::Open;
                            cx.notify();
                        })))
                    })
                    .child(bar_chips(chip_els))
                    // The conversation folded away is always a click from here, the agent
                    // working or not (an unread answer has its own pill instead).
                    .when(history, |d| {
                        d.child(history_button().on_click(cx.listener(|this, _, _, cx| {
                            this.bar.sheet = Sheet::Open;
                            cx.notify();
                        })))
                    })
                    .when(queued > 0, |d| {
                        d.child(queue_note(queued).on_click(cx.listener(|this, _, _, cx| {
                            this.bar.sheet = Sheet::Open;
                            this.bar.scroll.handle.scroll_to_bottom();
                            cx.notify();
                        })))
                    })
                    .when(busy, |d| {
                        d.child(stop_button().on_click(cx.listener(|this, _, _, cx| {
                            this.bar_stop(cx);
                            cx.notify();
                        })))
                    })
                    .when(!busy, |d| d.child(shortcut_hint(cx)))
                    .child(send),
            )
            .into_any_element()
    }

    /// The agent's button: its logo, model and effort; a press opens the menu, above it in
    /// the bar, `below` it on the welcome page.
    pub(crate) fn agent_button(&mut self, below: bool, cx: &mut Context<Self>) -> AnyElement {
        let kind = crate::prefs::agent().kind();
        let no_agent = !agent_ready(kind);
        let (_, _, shown) = self.offers(cx);
        let label = shown
            .as_ref()
            .map(|s| s.0.clone())
            .unwrap_or_else(|| kind.label().to_string());
        let button = agent_button(
            (!no_agent).then(|| kind.id()),
            label,
            shown.and_then(|s| s.1),
            self.bar.menu,
        )
        .when(!below, |d| {
            let tops = self.bar.tops.clone();
            d.child(
                gpui::canvas(
                    move |b, _, _| tops.set([tops.get()[0], Some(b.top())]),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
        })
        .into_any_element();
        let open = self.bar.menu;
        let menu = open.then(|| self.agent_menu(cx));
        let home = cx.entity().downgrade();
        // In the bar it opens 8 px above the bar (as far above the button as the bar's top is).
        let offset = match self.bar.tops.get() {
            [Some(bar), Some(button)] if !below => button - bar + px(8.),
            _ => px(6.),
        };
        crate::popover::popover("bar-agent-popover", open, menu, button, move |open, cx| {
            let _ = home.update(cx, |this, cx| {
                this.bar.menu = open;
                cx.notify();
            });
        })
        .anchor(if below {
            gpui::Anchor::TopLeft
        } else {
            gpui::Anchor::BottomLeft
        })
        .offset(offset)
        .flex_none()
        .into_any_element()
    }

    /// The images going with the next message: 64 px pictures with their names; a frame of
    /// the video carries its time.
    fn image_strip(&mut self, kind: AgentKind, cx: &mut Context<Self>) -> AnyElement {
        let blind = self.talk(cx).and_then(|c| c.sees_images()) == Some(false);
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .pt(px(4.))
                    .px(px(4.))
                    .pb(px(2.))
                    .flex()
                    .flex_wrap()
                    .gap(px(10.))
                    .children(
                        self.bar
                            .images
                            .clone()
                            .into_iter()
                            .enumerate()
                            .map(|(i, p)| {
                                let name = p
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                                attached_image(
                                    i,
                                    &name,
                                    self.thumbs.image(p.clone(), 128).map(|img| {
                                        self.thumbs
                                            .cover(img, gpui::Corners::all(px(5.)))
                                            .into_any_element()
                                    }),
                                    cx.listener(move |this, _, _, cx| {
                                        this.bar.images.retain(|x| *x != p);
                                        cx.notify();
                                    }),
                                )
                            }),
                    ),
            )
            .when(blind, |d| {
                d.child(
                    div()
                        .px(px(6.))
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child(format!(
                            "{} gets the files, not the pictures. Claude can look at them.",
                            kind.label()
                        )),
                )
            })
            .into_any_element()
    }

    /// The bar's prompt where nothing else is going on.
    fn placeholder(&self) -> String {
        if let Some(p) = &self.project {
            return match p.tab {
                ProjectTab::Result => self
                    .preview
                    .as_ref()
                    .map(|v| format!("Say what to change at {}", crate::presentation::clock(v.t)))
                    .unwrap_or_else(|| "Say what to change".into()),
                ProjectTab::Storyboard => "Change the story".into(),
            };
        }
        match self.screen {
            Screen::Drafting => "Tell the agent about the brand".into(),
            Screen::Workspace(WsTab::Design) => "Say how the brand should change".into(),
            Screen::Workspace(WsTab::Media) => "Ask for media, or drop files anywhere".into(),
            Screen::Workspace(WsTab::Components) => {
                "Describe a component, or say what to change".into()
            }
            Screen::Workspace(WsTab::Skills) => "Teach the agent a way of working".into(),
            Screen::Workspace(WsTab::Library) => {
                "Say what you need: the agent finds it here or builds it".into()
            }
            Screen::Workspace(WsTab::Overview) => {
                "Tell the agent about this brand, or ask what it is missing".into()
            }
            _ => "Describe a new video, or say what to change in any project".into(),
        }
    }

    /// The agent menu, over the bar: the agents on the left; the models (with a search) and the
    /// effort on the right.
    pub(crate) fn agent_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (models, efforts, _) = self.offers(cx);
        let choice = crate::prefs::agent();
        let kind = choice.kind();
        let live = self
            .talk(cx)
            .map(|c| c.options().to_vec())
            .unwrap_or_default();
        let model_now = live
            .iter()
            .find(|o| o.id == motioon_agent::MODEL)
            .map(|o| o.current.clone())
            .or_else(|| crate::prefs::model_for(kind));
        let effort_now = live
            .iter()
            .find(|o| o.is_effort())
            .map(|o| o.current.clone())
            .or_else(|| choice.effort.clone());
        // Every choice a stop of the menu: Tab and the arrows go through them, Enter chooses.
        let items = self.focus_items.clone();
        let mut agents = agents_column();
        for k in AgentKind::ALL {
            let ready = agent_ready(k);
            let installing = self.bar.installing == Some(k);
            let plan = motioon_agent::InstallPlan::new(
                k,
                &motioon_model::bundle::app_support_dir().unwrap_or_default(),
            );
            agents = agents.child(
                agent_choice_installing(k.id(), k.id(), k.label(), ready, k == kind, installing)
                    // Not installed: what Install runs, and where.
                    .when(!ready, |d| {
                        d.tooltip(theme::tooltip(format!(
                            "Install runs npm install --omit=optional --save-exact {} in {}",
                            plan.spec(),
                            plan.folder.display()
                        )))
                    })
                    .focus_item(&items, format!("bar-agent:{}", k.id()), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_agent(k, cx);
                        // Choosing one that is not installed installs it (the row says so).
                        if !ready {
                            this.install_agent(k, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        let mut list = models_list(models.is_empty().then(|| {
            if agent_ready(kind) {
                NoModels::NotStarted
            } else {
                NoModels::NotInstalled(kind.label())
            }
        }));
        for (value, name) in models {
            let on = model_now.as_deref() == Some(value.as_str());
            let v = value.clone();
            list = list.child(
                model_choice(&value, name, on)
                    .focus_item(&items, format!("bar-model:{value}"), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_option(motioon_agent::MODEL.into(), v.clone(), false, cx);
                        cx.notify();
                    })),
            );
        }
        let mut right = options_column(list);
        if let Some((id, levels)) = efforts {
            // Up to three levels in one segmented row; more (Codex has five) would not fit the
            // column, so they wrap, each a choice of its own.
            let wrap = levels.len() > 3;
            let items = levels.into_iter().map(|(value, name)| {
                let on = effort_now.as_deref() == Some(value.as_str());
                let (id, v) = (id.clone(), value.clone());
                effort_choice(&value, name, on, wrap)
                    .focus_item(&items, format!("bar-effort:{value}"), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_option(id.clone(), v.clone(), true, cx);
                        cx.notify();
                    }))
            });
            right = right.child(effort_section(
                wrap,
                items.map(|i| i.into_any_element()).collect(),
            ));
        }
        div()
            .flex()
            .child(
                agent_menu_panel(agents, right)
                    .menu_trap("bar-agent-menu", &items.container("bar-agent-menu", cx)),
            )
            .into_any_element()
    }

    /// Every conversation of the workspace, newest at the bottom, the finished turns folded
    /// into rows; the one going on as it was said. Searchable.
    fn whole(&mut self, live: &[Entry], height: f32, cx: &mut Context<Self>) -> AnyElement {
        let find = self.bar.find.read(cx).value().trim().to_lowercase();
        let Some(ws) = self.current().map(|e| e.path.clone()) else {
            return div().into_any_element();
        };
        let talking = self.talk(cx).is_some();
        let files = conversations(&ws);
        let count = files.len();
        let mut list = div().flex().flex_col().gap(px(8.));
        for (fi, file) in files.into_iter().enumerate() {
            let is_live = talking && fi + 1 == count;
            let entries = if is_live {
                live.to_vec()
            } else {
                motioon_production::chat::read_log(&file)
            };
            let mut rows = turns(&entries);
            // The turn going on is shown as it was said, below.
            let open_turn = is_live && find.is_empty();
            if open_turn {
                rows.pop();
            }
            rows.retain(|t| {
                find.is_empty()
                    || t.ask.to_lowercase().contains(&find)
                    || t.result.to_lowercase().contains(&find)
            });
            if rows.is_empty() && !open_turn {
                continue;
            }
            list = list.child(
                div()
                    .pt(px(6.))
                    .px(px(2.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .child(format!(
                        "{} · {}",
                        crate::agent_bar::when(&file),
                        crate::agent_bar::place_of(&file)
                    ))
                    .child(div().flex_1().h(px(1.)).bg(theme::border())),
            );
            for (i, t) in rows.into_iter().enumerate() {
                let row = self.turn_row(format!("whole-{fi}-{i}"), t, is_live, cx);
                list = list.child(row);
            }
            if open_turn {
                let last_you = entries
                    .iter()
                    .rposition(|e| matches!(e, Entry::You(_)))
                    .unwrap_or(0);
                list = list.children(self.turn_lines(&entries, last_you, (fi + 1) * 100_000, cx));
            }
        }
        div()
            .h(px(height))
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .h(px(44.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(mark(13.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child("The whole conversation"),
                    )
                    .child(
                        div()
                            .id("whole-find")
                            .relative()
                            .child(crate::debug_control::target("whole-find"))
                            .flex_1()
                            .min_w_0()
                            .mx(px(8.))
                            .h(px(28.))
                            .pl(px(8.))
                            .pr(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(8.))
                            .bg(theme::card())
                            .child(theme::icon("search", 12.).text_color(theme::muted()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(crate::kit_field::input(&self.bar.find, 13.)),
                            ),
                    )
                    .child(
                        ghost_btn("whole-new", "New conversation")
                            .text_color(theme::fg2())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.new_conversation(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        fold_btn("whole-fold", "Fold back to the sheet").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.bar.sheet = Sheet::Open;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(
                self.selecting(
                    div()
                        .id("whole-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(14.))
                        .child(list),
                    cx,
                ),
            )
            .into_any_element()
    }
}

// ---- The bar's pieces ----
//
// What the bar and its conversation are drawn with, apart from the start window's state: the
// window puts them together and gives them what they do; the component gallery shows them.

/// Something the agent could be asked here, over the bar while nothing else is.
pub(crate) fn suggestion(i: usize, text: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(format!("bar-suggest-{i}")))
        .relative()
        .child(crate::debug_control::target(format!("bar-suggest:{i}")))
        .h(px(26.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
        .text_size(px(11.5))
        .text_color(theme::fg2())
        .hover(|s| s.bg(theme::hover()))
        .child(text.into())
}

/// The line over the folded bar while the agent works: what it is at (`title`, "Building…"),
/// the step it is on, and the way back to the conversation (a press on the line).
pub(crate) fn working_line(
    title: &'static str,
    doing: Option<String>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id("bar-working-line")
        .relative()
        .child(crate::debug_control::target("bar-working-line"))
        .max_w_full()
        .min_h(px(30.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(8.))
        .bg(theme::raised())
        .border_1()
        .border_color(theme::border())
        .shadow_md()
        .text_size(px(12.))
        .hover(|s| s.bg(theme::hover()))
        .child(theme::spinner(12., theme::accent()))
        .child(div().flex_none().text_color(theme::fg()).child(title))
        .children(doing.map(|d| {
            div()
                .min_w_0()
                .truncate()
                .text_color(theme::muted())
                .child(d)
        }))
        .child(
            div()
                .flex_none()
                .text_color(theme::accent_text())
                .child("Show the conversation"),
        )
}

/// The line over the folded bar after a turn that changed something: what changed, `links`
/// (Undo), "Show the conversation" and a close button.
pub(crate) fn result_line(
    label: &str,
    undone: bool,
    links: Vec<AnyElement>,
    on_show: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_close: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Div {
    div().flex().child(
        div()
            .min_h(px(30.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(8.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_md()
            .text_size(px(12.))
            .child(mark(12.))
            .child(div().text_color(theme::fg()).child(if undone {
                format!("{label} · undone")
            } else {
                label.to_string()
            }))
            .children(links)
            .child(
                ghost_btn("bar-show", "Show the conversation")
                    .text_color(theme::fg2())
                    .on_click(on_show),
            )
            // Out of the way: the conversation stays a click away (History).
            .child(
                div()
                    .id("bar-line-close")
                    .relative()
                    .child(crate::debug_control::target("bar-line-close"))
                    .ml(px(-4.))
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .hover(|s| s.bg(theme::hover()))
                    .tooltip(theme::tooltip("Close"))
                    .child(theme::icon("x", 11.).text_color(theme::muted()))
                    .on_click(on_close),
            ),
    )
}

/// The person's words in the conversation, on the right.
pub(crate) fn you_line(text: &str, select: Option<crate::markdown::Selectable<'_>>) -> gpui::Div {
    div().flex().justify_end().child(
        div()
            .max_w(gpui::relative(0.8))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(12.))
            .bg(theme::selected())
            .text_size(px(13.))
            .line_height(px(19.))
            .child(crate::markdown::selectable_text(
                shown_words(text).to_string(),
                Vec::new(),
                select,
                0,
            )),
    )
}

/// The agent's answer in the conversation, its Markdown drawn.
pub(crate) fn agent_line(text: &str, select: Option<crate::markdown::Selectable<'_>>) -> gpui::Div {
    div()
        .min_w_0()
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(theme::fg())
        .child(crate::markdown::render(text.trim(), None, select))
}

/// What went wrong in a turn, in the conversation.
pub(crate) fn error_line(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(12.))
        .text_color(theme::danger_text())
        .child(text.into())
}

/// Why the agent could not start, in the conversation. An agent that is not installed says
/// so on its own ("Claude is not installed: open the agent menu and choose Install"); any
/// other error is led by what it stopped.
pub(crate) fn start_error_line(error: &TalkError) -> gpui::Div {
    match error {
        TalkError::NotInstalled(_) => error_line(error.to_string()),
        TalkError::Failed(why) => error_line(format!("The agent could not start: {why}")),
    }
}

/// What a turn changed, in the conversation, with `links` (Undo).
pub(crate) fn change_line(label: &str, undone: bool, links: Vec<AnyElement>) -> gpui::Div {
    div().flex().child(
        div()
            .min_h(px(26.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(8.))
            .bg(theme::accent_bg())
            .text_size(px(11.5))
            .child(div().text_color(theme::fg()).child(if undone {
                format!("{label} · undone")
            } else {
                label.to_string()
            }))
            .children(links),
    )
}

/// An earlier turn folded into a row: what was asked, what came of it, and `undo`.
pub(crate) fn turn_row(
    ask: impl Into<SharedString>,
    result: impl Into<SharedString>,
    undo: Option<AnyElement>,
) -> gpui::Div {
    div()
        .min_h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(8.))
        .bg(theme::card())
        .text_size(px(12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(theme::fg2())
                .child(ask.into()),
        )
        .child(
            div()
                .flex_none()
                .text_color(theme::muted())
                .child(result.into()),
        )
        .children(undo)
}

/// The conversation's header: the mark, "Agent", History and fold.
pub(crate) fn sheet_header(
    on_history: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_fold: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Div {
    div()
        .flex_none()
        .h(px(36.))
        .px(px(14.))
        .flex()
        .items_center()
        .gap(px(8.))
        .border_b_1()
        .border_color(theme::border())
        .child(mark(13.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .child("Agent"),
        )
        .child(
            ghost_btn("bar-history", "History")
                .text_color(theme::fg2())
                .on_click(on_history),
        )
        .child(fold_btn("bar-fold", "Hide the conversation").on_click(on_fold))
}

/// The bar's frame: the field and its controls in a card, outlined in the accent while the
/// agent works or the words will make a video (`highlight`).
pub(crate) fn bar_frame(highlight: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id("bar")
        .relative()
        .child(crate::debug_control::target("bar"))
        .p(px(6.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .rounded(px(12.))
        .bg(theme::bar_bg())
        .border_1()
        .border_color(if highlight {
            theme::accent()
        } else {
            theme::border()
        })
        .shadow_md()
}

/// The bar's field (`field`, the text area of `input`): as tall as its lines, and a press
/// anywhere in it puts the cursor in it.
pub(crate) fn bar_input(
    input: &gpui::Entity<gpui_kit::component::input::TextareaState>,
    field: impl IntoElement,
) -> gpui::Stateful<gpui::Div> {
    let input = input.clone();
    div()
        .id("bar-input")
        .relative()
        .child(crate::debug_control::target("bar-input"))
        // As tall as its lines (one at first).
        .min_h(px(32.))
        .px(px(8.))
        // The kit pads a text area's lines by 4 and 0; this box's were 4 and 2.
        .py(px(6.))
        .flex()
        .items_center()
        .cursor_text()
        .on_click(move |_, window, cx| {
            window.focus(&gpui::Focusable::focus_handle(input.read(cx), cx), cx)
        })
        .child(div().flex_1().min_w_0().kit_tabs().child(field))
}

/// The row of the bar's controls under its field.
pub(crate) fn bar_row() -> gpui::Div {
    div().flex().items_center().gap(px(6.))
}

/// What the words are about (`chips`, or the agent at work), then the room to the right.
pub(crate) fn bar_chips(chips: Vec<AnyElement>) -> impl IntoElement {
    div().flex_1().min_w_0().flex().child(
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .min_w_0()
            .overflow_hidden()
            .children(chips),
    )
}

/// The bar's button that attaches images.
pub(crate) fn attach_button() -> gpui::Stateful<gpui::Div> {
    div()
        .id("bar-attach")
        .relative()
        .child(crate::debug_control::target("bar-attach"))
        .flex_none()
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .hover(|s| s.bg(theme::hover()))
        .tooltip(theme::tooltip("Attach images (or paste or drop them here)"))
        .child(theme::icon("plus", 15.).text_color(theme::fg2()))
}

/// The agent's button in the bar: its logo (`None`: no agent connected, a warning dot), its
/// model and effort, `open` while its menu is.
pub(crate) fn agent_button(
    logo: Option<&'static str>,
    label: String,
    effort: Option<String>,
    open: bool,
) -> gpui::Stateful<gpui::Div> {
    let no_agent = logo.is_none();
    div()
        .id("bar-agent")
        .relative()
        .child(crate::debug_control::target("bar-agent"))
        .flex_none()
        .h(px(28.))
        .pl(px(5.))
        .pr(px(6.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(6.))
        .text_size(px(12.))
        .hover(|s| s.bg(theme::hover()))
        .when(open, |d| d.bg(theme::hover()))
        .child(match logo {
            None => div()
                .size(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(6.)).rounded_full().bg(theme::warn())),
            Some(logo) => theme::logo(logo, 15.).size(px(18.)),
        })
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::fg2())
                .child(if no_agent {
                    "No agent".to_string()
                } else {
                    label
                }),
        )
        .children(
            effort
                .filter(|_| !no_agent)
                .map(|e| div().text_color(theme::muted()).child(e)),
        )
        .child(theme::icon("chevrons-up-down", 12.).text_color(theme::muted()))
}

/// "1 new answer", while the conversation is folded away.
pub(crate) fn unread_pill() -> gpui::Stateful<gpui::Div> {
    div()
        .id("bar-unread")
        .relative()
        .child(crate::debug_control::target("bar-unread"))
        .flex_none()
        .h(px(26.))
        .px(px(9.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(6.))
        .bg(theme::accent_bg())
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::accent_text())
        .child(div().size(px(6.)).rounded_full().bg(theme::accent()))
        .child("1 new answer")
}

/// What the agent is doing, in place of the chips while it works.
pub(crate) fn working_chip(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex_none()
        .h(px(26.))
        .pl(px(7.))
        .pr(px(9.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded_full()
        .bg(theme::accent_bg())
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::accent_text())
        .child(theme::spinner(11., theme::accent_text()))
        .child(text.into())
}

/// The button that shows the folded conversation again.
pub(crate) fn history_button() -> gpui_kit::component::button::Button {
    theme::icon_button("bar-history", "history", "Show the conversation", true)
}

/// How many messages wait for the agent's next turns.
pub(crate) fn queue_note(queued: usize) -> gpui::Stateful<gpui::Div> {
    div()
        .id("bar-queue")
        .relative()
        .child(crate::debug_control::target("bar-queue"))
        .flex_none()
        .text_size(px(11.))
        .text_color(theme::muted())
        .tooltip(theme::tooltip("Show queued messages"))
        .child(format!("{queued} waiting"))
}

/// The button that stops the agent's turn.
pub(crate) fn stop_button() -> gpui::Stateful<gpui::Div> {
    div()
        .id("bar-stop")
        .relative()
        .child(crate::debug_control::target("bar-stop"))
        .flex_none()
        .h(px(28.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .border_1()
        .border_color(theme::control_border())
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.bg(theme::hover()))
        .child("Stop")
}

/// The shortcut that puts the cursor in the bar: the command palette's keys, which the start
/// window takes for its bar.
pub(crate) fn shortcut_hint(cx: &gpui::App) -> gpui::Div {
    div()
        .flex_none()
        .pr(px(4.))
        .font_family(theme::MONO)
        .text_size(px(11.))
        .text_color(theme::faint())
        .child(crate::commands::key_text(
            &crate::commands::CommandPalette,
            cx,
        ))
}

/// The send button: 28 px, the return arrow; filled when there are words to send (`ready`).
pub(crate) fn send_button(ready: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id("bar-send")
        .relative()
        .child(crate::debug_control::target("bar-send"))
        .flex_none()
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .tooltip(theme::tooltip("Send"))
        .when(ready, |d| {
            d.bg(theme::fg())
                .hover(|s| s.opacity(0.9))
                .active(|s| s.opacity(0.78))
                .child(theme::icon("key-return", 14.).text_color(theme::bg()))
        })
        .when(!ready, |d| {
            d.bg(theme::card())
                .child(theme::icon("key-return", 14.).text_color(theme::faint()))
        })
}

/// A choice of the agent menu, 32 high: in the hover color while it is the one chosen (`on`).
pub(crate) fn menu_choice(id: String, on: bool) -> gpui::Stateful<gpui::Div> {
    let row = div()
        .id(SharedString::from(id.clone()))
        .relative()
        .child(crate::debug_control::target(id))
        .flex_none()
        .h(px(32.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(8.))
        .text_size(px(12.5));
    theme::menu_row_fill(row, on)
}

/// A heading of the agent menu ("Agent", "Effort").
pub(crate) fn menu_section(label: &'static str) -> gpui::Div {
    div()
        .px(px(8.))
        .pt(px(6.))
        .pb(px(2.))
        .text_size(px(11.))
        .text_color(theme::muted())
        .child(label)
}

/// The agent menu's left column, under its heading: the agents.
pub(crate) fn agents_column() -> gpui::Div {
    div()
        .w(px(176.))
        .flex_none()
        .p(px(4.))
        .flex()
        .flex_col()
        .gap(px(theme::MENU_GAP))
        .border_r_1()
        .border_color(theme::border())
        .child(menu_section("Agent"))
}

/// An agent in the menu: its logo and name, dimmed with "Install" when it is not `ready`.
pub(crate) fn agent_choice(
    id: &str,
    logo: &'static str,
    label: &'static str,
    ready: bool,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    agent_choice_installing(id, logo, label, ready, on, false)
}

/// [`agent_choice`] while its adapter is being installed ("Installing…").
pub(crate) fn agent_choice_installing(
    id: &str,
    logo: &'static str,
    label: &'static str,
    ready: bool,
    on: bool,
    installing: bool,
) -> gpui::Stateful<gpui::Div> {
    menu_choice(format!("bar-agent:{id}"), on)
        .child(
            div()
                .size(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .when(!ready, |d| d.opacity(0.45))
                .child(theme::logo(logo, 15.)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(!ready, |d| d.text_color(theme::muted()))
                .child(label),
        )
        .when(!ready, |d| {
            d.child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::accent_text())
                    .child(if installing {
                        "Installing…"
                    } else {
                        "Install"
                    }),
            )
        })
}

/// Why the agent menu has no models to choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoModels {
    /// The agent chosen has not started yet: it says its models when it does.
    NotStarted,
    /// The agent chosen is not installed (`label`): it cannot start until it is.
    NotInstalled(&'static str),
}

/// The list of the agent's models, scrolled past eight; `none`: why there are none yet.
pub(crate) fn models_list(none: Option<NoModels>) -> gpui::Stateful<gpui::Div> {
    div()
        .id("bar-models")
        .flex()
        .flex_col()
        .gap(px(theme::MENU_GAP))
        .max_h(px(212.))
        .overflow_y_scroll()
        .when_some(none, |d, none| {
            d.child(
                div()
                    .relative()
                    .child(crate::debug_control::target("bar-models-none"))
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(theme::muted())
                    .child(match none {
                        NoModels::NotStarted => {
                            "The models show once the agent has started".to_string()
                        }
                        NoModels::NotInstalled(label) => {
                            format!("Install {label} to choose its model and effort")
                        }
                    }),
            )
        })
}

/// A model in the agent menu.
pub(crate) fn model_choice(
    value: &str,
    name: impl Into<SharedString>,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    menu_choice(format!("bar-model:{value}"), on).child(
        div()
            .flex_1()
            .min_w_0()
            .when(!on, |d| d.text_color(theme::fg2()))
            .child(name.into()),
    )
}

/// The agent menu's right column: the models (`list`), then the effort.
pub(crate) fn options_column(list: impl IntoElement) -> gpui::Div {
    div()
        .w(px(224.))
        .flex_none()
        .p(px(4.))
        .flex()
        .flex_col()
        .child(list)
}

/// The effort's levels under the models: up to three in one segmented row; more (Codex has
/// five) would not fit the column, so they wrap (`wrap`), each a choice of its own.
pub(crate) fn effort_section(wrap: bool, items: Vec<AnyElement>) -> gpui::Div {
    let choices = if wrap {
        div().flex().flex_wrap().gap(px(4.)).children(items)
    } else {
        div().flex().child(seg_fill().children(items))
    };
    div()
        .flex_none()
        .mt(px(4.))
        .pt(px(4.))
        .border_t_1()
        .border_color(theme::border())
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(menu_section("Effort"))
        .child(choices)
}

/// A level of the agent's effort: a choice of a segmented row, or, when the levels `wrap`
/// (more than three), a chip of its own: the chosen one in the menu's chosen fill (a
/// segment's white would not show on the menu), the others on the card color.
pub(crate) fn effort_choice(
    value: &str,
    name: impl Into<SharedString>,
    on: bool,
    wrap: bool,
) -> gpui::Stateful<gpui::Div> {
    let item = seg_fill_item(format!("bar-effort:{value}"), name, on);
    if !wrap {
        return item;
    }
    item.flex_none().bg(if on {
        theme::menu_selected()
    } else {
        theme::card()
    })
}

/// The agent menu over the bar: the `agents` beside the `options`.
pub(crate) fn agent_menu_panel(
    agents: impl IntoElement,
    options: impl IntoElement,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id("bar-agent-menu")
        .flex()
        .rounded(px(12.))
        .bg(theme::raised())
        .border_1()
        .border_color(theme::border())
        .shadow_lg()
        .overflow_hidden()
        .child(agents)
        .child(options)
}

/// An image going with the next message: its `picture` (64 px, cropped to its square) and
/// name, a frame of the video with its time ("frame-0m04.png"), and its remove button.
pub(crate) fn attached_image(
    i: usize,
    name: &str,
    picture: Option<AnyElement>,
    on_remove: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Div {
    let frame = name
        .strip_prefix("frame-")
        .and_then(|n| n.strip_suffix(".png"))
        .map(|t| t.replace('m', ":"));
    let shown = if frame.is_some() {
        "Frame".to_string()
    } else {
        name.to_string()
    };
    div()
        .flex_none()
        .relative()
        .w(px(64.))
        .mt(px(2.))
        .ml(px(2.))
        .flex()
        .flex_col()
        .gap(px(4.))
        // Cropped to its square, so its rounded corners are the square's (`Thumbs::cover`).
        .child(
            div()
                .size(px(64.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme::border())
                .bg(theme::card())
                .children(picture),
        )
        .children(frame.map(|t| {
            div()
                .absolute()
                .left(px(4.))
                .top(px(46.))
                .px(px(5.))
                .rounded(px(4.))
                .bg(theme::picture_chip())
                .font_family(theme::MONO)
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(theme::on_picture_chip())
                .child(t)
        }))
        .child(
            div()
                .truncate()
                .text_size(px(10.5))
                .text_color(theme::muted())
                .child(shown),
        )
        .child(
            div()
                .id(SharedString::from(format!("bar-image-off-{i}")))
                .relative()
                .child(crate::debug_control::target(format!("bar-image-off:{i}")))
                .absolute()
                .top(px(-6.))
                .right(px(-6.))
                .size(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(theme::raised())
                .border_1()
                .border_color(theme::border())
                .tooltip(theme::tooltip(format!("Remove {name}")))
                .child(theme::icon("x", 9.).text_color(theme::fg2()))
                .on_click(on_remove),
        )
}

/// The agent's question, waiting for an answer: what it asks, and `choices` (answer buttons,
/// the first filled) under it.
pub(crate) fn question_card(text: impl Into<SharedString>, choices: gpui::Div) -> gpui::Div {
    div()
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .rounded(px(8.))
        .bg(theme::warn_bg())
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::warn())
                .child("One thing to decide"),
        )
        .child(
            div()
                .text_size(px(12.5))
                .line_height(px(18.))
                .text_color(theme::fg())
                .child(text.into()),
        )
        .child(choices)
}

/// The 24 px button that folds the sheet.
pub(crate) fn fold_btn(id: &'static str, tip: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .child(crate::debug_control::target(id))
        .flex_none()
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .hover(|s| s.bg(theme::hover()))
        .tooltip(theme::tooltip(tip))
        .child(theme::icon("chevron-down", 13.).text_color(theme::fg2()))
}

/// The bar's send button (`send_button`), wired to `bar_send`.
fn home_ui_send(home: &mut Home, window: &gpui::Window, cx: &mut Context<Home>) -> AnyElement {
    // With nothing typed a press sends nothing (`bar_send`), so the button says so.
    let ready = !home.bar.input.read(cx).value().trim().is_empty();
    let button = send_button(ready);
    crate::home_ui::control(
        button,
        home,
        window,
        cx,
        ("Assistant", "bar-send", "Send", None),
        |this, window, cx| {
            this.bar_send(window, cx);
            cx.notify();
        },
    )
    .into_any_element()
}

/// A chip of what the words are about.
pub(crate) fn chip_el(i: usize, c: Chip) -> AnyElement {
    let lead = match &c.look {
        ChipLook::Workspace(_, _, _, Some((img, ground))) => Some(
            div()
                .flex_none()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .rounded(px(4.))
                .bg(*ground)
                .child(
                    gpui::img(img.clone())
                        .size(px(11.))
                        .object_fit(gpui::ObjectFit::Contain),
                )
                .into_any_element(),
        ),
        ChipLook::Workspace(bg, ink, initial, None) => Some(
            div()
                .flex_none()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(*bg)
                .text_color(*ink)
                .text_size(px(9.))
                .font_weight(FontWeight::BOLD)
                .child(initial.clone())
                .into_any_element(),
        ),
        ChipLook::Icon(name) => Some(
            theme::icon(name, 11.)
                .text_color(theme::fg2())
                .into_any_element(),
        ),
        ChipLook::Plain => None,
        ChipLook::New => Some(
            theme::icon("plus", 11.)
                .text_color(theme::accent_text())
                .into_any_element(),
        ),
    };
    let new = matches!(c.look, ChipLook::New);
    div()
        .id(SharedString::from(format!("bar-chip-{i}")))
        .relative()
        .child(crate::debug_control::target(if i == 0 {
            "bar-chip".to_string()
        } else {
            format!("bar-chip:{i}")
        }))
        .flex_shrink(1.)
        .min_w_0()
        .h(px(26.))
        .when(lead.is_some(), |d| d.pl(px(6.)))
        .when(lead.is_none(), |d| d.pl(px(8.)))
        .pr(px(8.))
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded_full()
        .bg(if new {
            theme::accent_bg()
        } else {
            theme::bar_chip()
        })
        .text_size(px(11.5))
        .text_color(if new {
            theme::accent_text()
        } else {
            theme::fg2()
        })
        .children(lead)
        .child(div().min_w_0().truncate().max_w(px(220.)).child(c.label))
        .into_any_element()
}
