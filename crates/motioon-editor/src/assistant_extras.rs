//! What the agent tells the chat besides its words: its plan for the turn (a checklist
//! above the message box), its slash commands (a list while a `/` command is being typed)
//! and how full its context is and what the session cost (a note under the message box).

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use motioon_agent::PlanStatus;

use crate::editor::Editor;
use crate::theme;

impl Editor {
    /// The agent's plan: each step with a mark for how far it is. Hidden when it has none.
    pub(crate) fn plan_card(&self) -> Option<AnyElement> {
        let plan = &self.assistant.plan;
        if plan.is_empty() {
            return None;
        }
        let done = plan
            .iter()
            .filter(|(_, s)| *s == PlanStatus::Completed)
            .count();
        Some(
            div()
                .relative()
                .child(crate::debug_control::target("agent-plan"))
                .flex_none()
                .mb(px(8.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .rounded(px(theme::RADIUS_LG))
                .bg(theme::card())
                .border_1()
                .border_color(theme::border())
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::muted())
                        .child("Plan")
                        .child(format!("{done} of {}", plan.len())),
                )
                .children(plan.iter().map(|(step, status)| {
                    let (icon, color) = match status {
                        PlanStatus::Completed => ("check", theme::success()),
                        PlanStatus::InProgress => ("loader", theme::accent_text()),
                        PlanStatus::Pending => ("circle", theme::faint()),
                    };
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .text_size(px(12.5))
                        .line_height(px(17.))
                        .text_color(match status {
                            PlanStatus::Completed => theme::muted(),
                            PlanStatus::InProgress => theme::fg(),
                            PlanStatus::Pending => theme::fg2(),
                        })
                        .child(
                            div()
                                .pt(px(2.))
                                .child(theme::icon(icon, 12.).text_color(color)),
                        )
                        .child(div().flex_1().min_w_0().child(step.clone()))
                }))
                .into_any_element(),
        )
    }

    /// While a `/command` is being typed: the agent's commands that start with it, a click
    /// puts one in the box.
    pub(crate) fn command_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.assistant.input.read(cx).value().to_string();
        let typed = text.strip_prefix('/')?;
        if typed.contains(char::is_whitespace) || self.assistant.commands.is_empty() {
            return None;
        }
        let matches: Vec<&(String, String)> = self
            .assistant
            .commands
            .iter()
            .filter(|(name, _)| name.starts_with(typed))
            .take(8)
            .collect();
        if matches.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .pb(px(4.))
                .border_b_1()
                .border_color(theme::border())
                .children(matches.into_iter().enumerate().map(|(i, (name, about))| {
                    let insert = format!("/{name} ");
                    div()
                        .id(("slash-command", i))
                        .relative()
                        .child(crate::debug_control::target(format!(
                            "slash-command:{name}"
                        )))
                        .px(px(6.))
                        .py(px(4.))
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .rounded(px(theme::RADIUS))
                        .hover(|s| s.bg(theme::hover()))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.5))
                                .text_color(theme::fg())
                                .child(SharedString::from(format!("/{name}"))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::muted())
                                .child(about.clone()),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let insert = insert.clone();
                            this.assistant
                                .input
                                .update(cx, |i, cx| i.set_value(insert, window, cx));
                            let focus =
                                gpui::Focusable::focus_handle(this.assistant.input.read(cx), cx);
                            window.focus(&focus, cx);
                            cx.notify();
                        }))
                }))
                .into_any_element(),
        )
    }

    /// How full the agent's context is, and the session's cost when the agent says.
    pub(crate) fn usage_note(&self) -> Option<AnyElement> {
        let (used, size, cost) = self.assistant.usage.as_ref()?;
        if *size == 0 {
            return None;
        }
        let share = *used as f64 / *size as f64;
        let mut text = format!("{} of context", crate::presentation::percent(share));
        if let Some((amount, currency)) = cost {
            let sign = if currency == "USD" {
                "$".to_string()
            } else {
                format!("{currency} ")
            };
            text.push_str(&format!(" · {sign}{amount:.2}"));
        }
        Some(
            div()
                .flex_none()
                .text_size(px(11.))
                .text_color(if (share * 100.0).round() >= 80.0 {
                    theme::warn()
                } else {
                    theme::faint()
                })
                .child(text)
                .into_any_element(),
        )
    }
}

impl Editor {
    /// Picks up the questions agents ask; a new one brings the chat to the front.
    pub(crate) fn poll_questions(&mut self) {
        let Some(handle) = &self.mcp else {
            return;
        };
        let waiting = handle.questions.waiting();
        let known: Vec<u64> = self.assistant.questions.iter().map(|q| q.id).collect();
        if waiting.iter().any(|q| !known.contains(&q.id)) {
            self.right_tab = crate::editor::RightTab::Assistant;
        }
        self.assistant.questions = waiting;
    }

    /// Answers a question: the agent gets it, and the chat keeps the question and the answer.
    pub(crate) fn answer_question(
        &mut self,
        q: &motioon_mcp::Question,
        answer: motioon_mcp::Answer,
    ) {
        let Some(handle) = &self.mcp else {
            return;
        };
        let said = match &answer {
            motioon_mcp::Answer::Chose(label) | motioon_mcp::Answer::Wrote(label) => {
                Some(label.clone())
            }
            motioon_mcp::Answer::Skipped => None,
        };
        if !handle.questions.answer(q.id, answer) {
            return;
        }
        self.assistant.questions.retain(|o| o.id != q.id);
        self.assistant
            .push(crate::assistant::ChatItem::Info(format!(
                "Asked: {}",
                q.text
            )));
        if let Some(text) = said {
            self.assistant.push(crate::assistant::ChatItem::User(
                text,
                Vec::new(),
                Vec::new(),
            ));
        }
        self.save_chat();
    }

    /// The question an agent is waiting on: a button per choice, Skip, and (when it takes the
    /// user's own words) a hint that the message box answers it.
    pub(crate) fn question_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let q = self.assistant.questions.first()?.clone();
        let skip = q.clone();
        Some(
            div()
                .relative()
                .child(crate::debug_control::target("agent-question"))
                .flex_none()
                .mb(px(8.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .rounded(px(theme::RADIUS_LG))
                .bg(theme::card())
                .border_1()
                .border_color(theme::accent())
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .child(div().pt(px(2.)).child(
                            theme::icon("circle-help", 14.).text_color(theme::accent_text()),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .text_color(theme::fg())
                                .child(q.text.clone()),
                        ),
                )
                .children(q.choices.iter().enumerate().map(|(i, choice)| {
                    let (question, label) = (q.clone(), choice.label.clone());
                    div()
                        .id(("question-choice", i))
                        .relative()
                        .child(crate::debug_control::target(format!(
                            "question-choice:{}",
                            choice.label
                        )))
                        .px(px(10.))
                        .py(px(7.))
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .rounded(px(theme::RADIUS))
                        .bg(theme::raised())
                        .border_1()
                        .border_color(theme::border())
                        .hover(|s| s.bg(theme::hover()))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(theme::fg())
                                .child(choice.label.clone()),
                        )
                        .when_some(choice.detail.clone(), |d, detail| {
                            d.child(
                                div()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::muted())
                                    .child(detail),
                            )
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.answer_question(
                                &question,
                                motioon_mcp::Answer::Chose(label.clone()),
                            );
                            cx.notify();
                        }))
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::muted())
                        .child(if q.other {
                            "Or write your own answer below."
                        } else {
                            ""
                        })
                        .child(
                            div()
                                .id("question-skip")
                                .relative()
                                .child(crate::debug_control::target("question-skip"))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS))
                                .hover(|s| s.bg(theme::hover()).text_color(theme::fg2()))
                                .child("Skip")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.answer_question(&skip, motioon_mcp::Answer::Skipped);
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}

impl Editor {
    /// Development: a question as an agent would ask it (the `ask` control command).
    pub fn debug_ask(&mut self, spec: &str) {
        let (Some(handle), Some(bundle)) = (&self.mcp, self.bundle.clone()) else {
            return;
        };
        let mut parts = spec.split('|');
        let text = parts.next().unwrap_or("Which one?").to_string();
        let choices = parts
            .map(|label| motioon_mcp::Choice {
                label: label.to_string(),
                detail: None,
            })
            .collect();
        let (_, answer) = handle.questions.ask(text, choices, true);
        std::thread::spawn(move || {
            if let Ok(answer) = answer.blocking_recv() {
                let dir = bundle.join(motioon_model::bundle::CACHE_DIR);
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(dir.join("answer.txt"), format!("{answer:?}"));
            }
        });
    }
}
