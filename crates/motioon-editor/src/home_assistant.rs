//! The workspace's own assistant: an agent on the workspace's assistant project
//! (`workspace::assistant_project`, inside the workspace, not among its projects), so it
//! reaches the workspace's tools (design system, guidelines, media, new projects) with no
//! video open. It drafts a new workspace's brand from a link (the Drafting screen, with the
//! brand board filling in as it decides) and answers on the Overview.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};
use motioon_model::Session;
use motioon_production::chat::{ChatStatus, Entry};

use crate::home::{Home, Screen, WsTab};
use crate::home_data::brand_look;
use crate::home_ui::{self, Kind, btn, note, swatch};
use crate::running::Talk;
use crate::theme;

/// What the workspace's assistant is told before the person's first message.
const CONTEXT: &str = "motioon workspace screen: the person talks with you about this workspace: the brand (get_workspace, set_workspace_info), \
its design system (get_design_system, set_design_system, render_brand_board), its guidelines (get_guidelines, write_guidelines), \
its shared media (list_workspace_media, add_workspace_media, describe_workspace_media) and its projects (create_project with a first storyboard). \
The project these tools say is open is the workspace's scratch space: do not build videos in it; a new video is create_project. \
Ask with ask_user only what you cannot decide.";

/// The workspace's assistant as the start window follows it: which workspace, and the
/// session it works on. The conversation itself runs in [`crate::running::Running`].
pub struct WorkspaceChat {
    pub dir: PathBuf,
    pub session: Arc<Mutex<Session>>,
    /// The link the brand is being drafted from (the Drafting screen shows it), and since when.
    pub drafting: Option<String>,
    pub drafting_since: Option<std::time::Instant>,
    revision: u64,
}

impl Home {
    /// Sends a message to the shown workspace's assistant (started on the first one).
    pub(crate) fn ws_send(&mut self, text: String, cx: &mut gpui::App) {
        self.ws_send_with(text, Vec::new(), cx);
    }

    /// [`Home::ws_send`] with images.
    pub(crate) fn ws_send_with(&mut self, text: String, images: Vec<PathBuf>, cx: &mut gpui::App) {
        let Some(dir) = self.current().map(|e| e.path.clone()) else {
            return;
        };
        let talk = Talk::Workspace(dir.clone());
        if self.ws_chat.as_ref().is_none_or(|c| c.dir != dir)
            || self.running.read(cx).chat(&talk).is_none()
        {
            let started = motioon_model::workspace::assistant_project(&dir)
                .and_then(|p| Session::open(&p).map_err(|e| e.to_string()))
                .map(|s| Arc::new(Mutex::new(s)))
                .and_then(|session| {
                    self.start_talk(session.clone(), CONTEXT, &dir)
                        .map(|chat| (session, chat))
                        .map_err(|e| e.to_string())
                });
            match started {
                Ok((session, chat)) => {
                    let owner = Some(self.window_id);
                    self.running.update(cx, |r, cx| {
                        r.add_chat(owner, talk.clone(), "Brand".into(), chat, cx)
                    });
                    self.ws_chat = Some(WorkspaceChat {
                        dir,
                        session,
                        drafting: None,
                        drafting_since: None,
                        revision: 0,
                    })
                }
                Err(e) => {
                    self.error = Some(format!("The assistant could not start: {e}"));
                    return;
                }
            }
        }
        self.running.update(cx, |r, cx| {
            if let Some(chat) = r.chat_mut(&talk) {
                crate::agent_bar::send_to(chat, text, &images);
                cx.notify();
            }
        });
    }

    /// Ends the workspace's assistant (the next message starts a new conversation).
    pub(crate) fn end_ws_chat(&mut self, cx: &mut gpui::App) {
        if let Some(c) = self.ws_chat.take() {
            self.running
                .update(cx, |r, cx| r.end_chat(&Talk::Workspace(c.dir), cx));
        }
    }

    /// Takes in what the workspace's assistant changed: the workspace is read again. `true`
    /// if it changed.
    pub(crate) fn follow_workspace_assistant(&mut self) -> bool {
        let Some(c) = self.ws_chat.as_mut() else {
            return false;
        };
        let mut changed = false;
        let revision = c
            .session
            .lock()
            .map(|s| s.workspace().map_or(0, |w| w.revision()))
            .unwrap_or(0);
        if revision != c.revision {
            c.revision = revision;
            changed = true;
            // Its changes are on disk: the pages show the workspace as it is now.
            self.retain_workspace_session();
            self.brand.guidelines_of = None;
            // The one shown stays shown: `reload` finds it by its folder (the list may be in
            // another order now).
            self.reload();
        }
        changed
    }

    /// "Draft the brand": the agent reads the link and fills in the design system,
    /// guidelines and what the brand is, while the Drafting screen shows it.
    pub(crate) fn draft_brand(&mut self, link: String, cx: &mut gpui::App) {
        self.ws_send(format!(
            "Draft this workspace's brand from {link}. Read it with inspect_website. Then: set_design_system with color roles (background, primary, accent, ink; named; a film moves through grounds, so beside the main ground give a light one and a field color, a saturated color a whole frame can be) \
             and type roles (display, heading, body), using families installed on this Mac or Google Fonts (list_fonts); the motion that fits the brand: its base timing (easing, enter, exit), a personality in words (how it moves: what morphs, what springs, what is never allowed to just dissolve; look at how the site and its product videos actually move) and the moves it bans (motion.banned: the generic ones it would never use, like crossfades between everything, blur-ins, glows); the sound that fits it; \
             write_guidelines (voice and tone, words to use and avoid, what never to do, logo use); set_workspace_info (about, audience, platforms). \
             If the site has a logo, bring it in with import_url and make it the brand's logo with set_logo (a white one as on_dark). \
             Inspect the linked official brand, product and changelog pages first, then public social pages if useful. Import a small set of real product images and direct videos into Workspace Media with import_workspace_media_url; import an official brand ZIP only from a credible brand source. Report each actual import and note any inaccessible or unsuitable sources. \
             In Guidelines include ## Design decisions with ### Motion, ### Captions and ### Sound. For each, distinguish Source (link and what it demonstrates) from Proposal (your recommendation and why). Cover easing, enter and exit, caption appearance and position, sound effects and music. Say when the source does not show a setting. \
             Ask with ask_user only what you cannot decide. Wait for its result before acting on the question. If it closes without an answer, state the chosen fallback and its reason. End with render_brand_board and summarize your decisions."
        ), cx);
        match self.ws_chat.as_mut() {
            Some(c) => {
                c.drafting = Some(link);
                c.drafting_since = Some(std::time::Instant::now());
                self.screen = Screen::Drafting;
            }
            // The agent could not start: the workspace is made, so it opens, with why.
            None => {
                let i = self.selected;
                self.open_workspace(i, WsTab::Overview);
            }
        }
    }

    /// The board the person and the agent judge together, drawn from the design system as it
    /// is now; what is not decided yet is a dashed placeholder. It is drawn inside a rounded
    /// card with a 1 px border, and rounds its own corners to the card's inside (`top`: the
    /// top ones too, when nothing is above it): GPUI's `overflow_hidden` clips to the card's
    /// box, not its rounded corners, so a square board would show at the corners.
    pub(crate) fn brand_board(
        &self,
        w: &motioon_model::workspace::Workspace,
        dir: &std::path::Path,
        top: bool,
    ) -> AnyElement {
        // The brand's logo before its name: the one made for this ground when there is one.
        let (ground, _, _) = brand_look(&w.design_system);
        let dark = theme::ink_on(ground) == theme::light_ground();
        let logo_file = if dark && !w.logo.on_dark.is_empty() {
            &w.logo.on_dark
        } else {
            &w.logo.file
        };
        let logo = (!logo_file.is_empty())
            .then(|| {
                self.thumbs.image(
                    dir.join(motioon_model::bundle::WORKSPACE_MEDIA_DIR)
                        .join(logo_file),
                    64,
                )
            })
            .flatten();
        brand_board(w, logo, top)
    }

    /// While the brand is drafted: how far it is, and the board filling in. The conversation
    /// (and what the agent asks) is in the bar.
    pub(crate) fn drafting(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(c) = self.ws_chat.as_ref() else {
            let i = self.selected;
            self.open_workspace(i, WsTab::Projects);
            return div().into_any_element();
        };
        let link = c.drafting.clone().unwrap_or_default();
        let drafting_since = c.drafting_since;
        let dir = c.dir.clone();
        let (status, entries, asking) = self
            .running
            .read(cx)
            .chat(&Talk::Workspace(dir.clone()))
            .map(|chat| {
                (
                    chat.status().clone(),
                    chat.entries().to_vec(),
                    !chat.questions().is_empty(),
                )
            })
            .unwrap_or((ChatStatus::Starting, Vec::new(), false));
        let busy = matches!(status, ChatStatus::Busy | ChatStatus::Starting);
        let failed = matches!(status, ChatStatus::Failed(_));
        let done: Vec<String> = entries
            .iter()
            .filter_map(|e| match e {
                Entry::Tool { title, status, .. } if *status == motioon_agent::ToolStatus::Done => {
                    Some(title.clone())
                }
                _ => None,
            })
            .collect();
        let ws = self
            .entries
            .iter()
            .find(|e| e.path == dir)
            .and_then(|e| e.workspace.clone());
        let name = ws.as_ref().map(|w| w.name.clone()).unwrap_or_default();
        let index = self.entries.iter().position(|e| e.path == dir);
        // Drafted: on to the first video (the brand's card on that page says it is ready, and
        // opens the brand to look it over).
        if !busy && !failed && !entries.is_empty() {
            if let Some(c) = self.ws_chat.as_mut() {
                c.drafting_since = None;
            }
            if let Some(i) = index {
                self.open_workspace(i, WsTab::Projects);
            }
            return div().into_any_element();
        }
        // What the agent is doing now, and what it has done and said, newest first.
        let now = entries.iter().rev().find_map(|e| match e {
            Entry::Tool {
                title,
                status: motioon_agent::ToolStatus::Pending | motioon_agent::ToolStatus::Running,
                ..
            } => Some(format!("{title}…")),
            _ => None,
        });
        let now = if !asking {
            now.unwrap_or_else(|| {
                if matches!(status, ChatStatus::Starting) {
                    "Starting the agent…".into()
                } else {
                    "Thinking…".into()
                }
            })
        } else {
            "Waiting for your answer…".into()
        };
        let elapsed = drafting_since
            .map(|t| crate::presentation::clock(t.elapsed().as_secs_f64()))
            .unwrap_or_default();
        let mut feed: Vec<(bool, String)> = Vec::new();
        for e in entries.iter().skip(1) {
            match e {
                Entry::Tool {
                    title,
                    status: motioon_agent::ToolStatus::Done,
                    ..
                } if feed.last().is_none_or(|(tool, t)| !*tool || t != title) => {
                    feed.push((true, title.clone()))
                }
                Entry::Agent(t) if !t.trim().is_empty() => {
                    feed.push((false, t.trim().lines().next().unwrap_or("").to_string()))
                }
                _ => {}
            }
        }
        feed.reverse();
        let feed_col =
            div()
                .flex_none()
                .w(px(280.))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(theme::RADIUS_LG))
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .child("What it has found"),
                )
                .when(feed.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::muted())
                            .child("Its steps and what it decides show up here."),
                    )
                })
                .children(feed.into_iter().take(14).map(|(tool, text)| {
                    if tool {
                        div()
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(theme::fg2())
                            .child(div().pt(px(2.)).child(
                                theme::icon("circle-check", 12.).text_color(theme::success()),
                            ))
                            .child(div().flex_1().min_w_0().child(text))
                    } else {
                        div()
                            .pl(px(20.))
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(theme::fg())
                            .child(text)
                    }
                }));
        let board = ws.as_ref().map(|w| self.brand_board(w, &dir, true));
        // The steps of a draft, each done when the agent used its tool.
        let steps: [(&str, &[&str]); 6] = [
            ("Read the site", &["Read a website"]),
            (
                "Logos",
                &[
                    "Brought in a file from the site",
                    "Added it to the workspace's media",
                ],
            ),
            ("Type roles", &["Set the colors, type, motion and sound"]),
            (
                "Motion and sound",
                &["Set the colors, type, motion and sound"],
            ),
            ("Guidelines", &["Wrote the guidelines"]),
            ("Brand board", &["Rendered the brand board"]),
        ];
        // What the board shows decides a step, where it can: a step is not done while the
        // board still says it is waiting.
        let has = |label: &str| -> Option<bool> {
            let w = ws.as_ref()?;
            Some(match label {
                "Logos" => !w.logo.file.is_empty() || !w.logo.on_dark.is_empty(),
                "Type roles" => !w.design_system.fonts.is_empty(),
                "Motion and sound" => !w.motion.is_empty() && !w.sound.is_empty(),
                _ => return None,
            })
        };
        let step_done = |label: &str, tools: &[&str]| {
            has(label).unwrap_or_else(|| tools.iter().any(|t| done.iter().any(|d| d == t)))
        };
        let next = steps
            .iter()
            .position(|(label, tools)| !step_done(label, tools));
        let chips = div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(6.))
            .children(steps.iter().enumerate().map(|(i, (label, tools))| {
                let state = if step_done(label, tools) {
                    0
                } else if busy && Some(i) == next {
                    1
                } else {
                    2
                };
                div()
                    .h(px(26.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded_full()
                    .text_size(px(11.5))
                    .when(state == 0, |d| {
                        d.bg(theme::card())
                            .text_color(theme::fg2())
                            .child(theme::icon("circle-check", 12.).text_color(theme::success()))
                    })
                    .when(state == 1, |d| {
                        d.bg(theme::accent_bg())
                            .border_1()
                            .border_color(theme::accent())
                            .text_color(theme::accent_text())
                            .child(theme::spinner(11., theme::accent()))
                    })
                    .when(state == 2, |d| {
                        d.border_1()
                            .border_dashed()
                            .border_color(theme::control_border())
                            .text_color(theme::muted())
                    })
                    .child(*label)
            }));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .h(px(48.))
                    .pl(px(96.))
                    .pr(px(16.))
                    .flex()
                    .items_center()
                    .bg(theme::surface())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(div().flex_1().min_w_0().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child("motioon"))
                    .child(div().flex().gap(px(8.)).when(busy, |d| {
                        d.child(btn("drafting-stop", "Stop", Kind::Secondary).relative().child(crate::debug_control::target("drafting-stop")).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(c) = this.ws_chat.as_ref() {
                                let talk = Talk::Workspace(c.dir.clone());
                                if let Some(chat) = this.running.read(cx).chat(&talk) {
                                    chat.cancel();
                                }
                            }
                            cx.notify();
                        })))
                    })
                    // The agent goes on drafting while the person looks around the workspace.
                    .child(btn("drafting-open", "Open the workspace", if busy { Kind::Secondary } else { Kind::Primary }).relative().child(crate::debug_control::target("drafting-open")).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(i) = index {
                            this.open_workspace(i, WsTab::Projects);
                        }
                        cx.notify();
                    })))),
            )
            .child(home_ui::scrolling(
                "drafting",
                div()
                    .px(px(24.))
                    .pt(px(28.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(6.))
                            .child(div().text_size(px(22.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child(format!("Drafting {name}")))
                            .child(note(if failed {
                                "The agent could not go on. Open the workspace and set the brand there, or ask again in the bar.".to_string()
                            } else {
                                format!("From {link}. You can leave this screen: it keeps going.")
                            })),
                    )
                    // What it does now, for how long: something moves while the person waits.
                    .when(busy, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .text_size(px(13.))
                                .child(theme::spinner(14., theme::accent()))
                                .child(div().text_color(theme::fg()).child(now))
                                .child(div().font_family(theme::MONO).text_size(px(11.5)).text_color(theme::muted()).child(elapsed))
                                .child(div().text_size(px(11.5)).text_color(theme::muted()).child("· a brand takes about two minutes")),
                        )
                    })
                    .child(chips)
                    .child(
                        div()
                            .w_full()
                            .max_w(px(1120.))
                            .flex()
                            .items_start()
                            .gap(px(16.))
                            .child(div().flex_1().min_w_0().rounded(px(theme::RADIUS_LG)).overflow_hidden().border_1().border_color(theme::border()).children(board))
                            .child(feed_col),
                    )
                    .child(div().h(px(140.))),
            ))
            .into_any_element()
    }
}

/// The brand board: the design system's colors, type, a button and the logo (`logo`, read
/// by the caller) laid out on the brand's ground, the frame a person and the agent both judge.
/// `top`: at the top of the conversation, smaller.
pub(crate) fn brand_board(
    w: &motioon_model::workspace::Workspace,
    logo: Option<std::sync::Arc<gpui::RenderImage>>,
    top: bool,
) -> AnyElement {
    let (ground, colors, family) = brand_look(&w.design_system);
    let ink = theme::ink_on(ground);
    let (primary, on_primary) = crate::home_data::brand_mark(&w.design_system);
    let body = w
        .design_system
        .role_font(motioon_model::FontRole::Body)
        .and_then(|f| crate::home_data::usable_family(&f.family));
    let face = |d: gpui::Div, f: &Option<String>| {
        d.when_some(f.clone(), |d, f| d.font_family(SharedString::from(f)))
    };
    let dashed = |label: String| {
        div()
            .flex_1()
            .h(px(48.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .border_1()
            .border_dashed()
            .border_color(ink)
            .opacity(0.6)
            .text_size(px(11.5))
            .child(label)
    };
    let ms = |v: Option<f64>| {
        v.map(|v| format!("{:.0}ms", v * 1000.))
            .unwrap_or_else(|| "?".into())
    };
    let moving = !w.motion.is_empty();
    let inside = px(theme::RADIUS_LG - 1.);
    div()
        .rounded_b(inside)
        .when(top, |d| d.rounded_t(inside))
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .bg(ground)
        .text_color(ink)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .children(logo.map(|img| {
                            gpui::img(img)
                                .h(px(32.))
                                .max_w(px(120.))
                                .object_fit(gpui::ObjectFit::Contain)
                        }))
                        .child(
                            face(
                                div().text_size(px(20.)).font_weight(FontWeight::BOLD),
                                &family,
                            )
                            .child(w.name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .children(colors.iter().take(4).map(|c| {
                            swatch(*c, 40.)
                                .rounded(px(8.))
                                .when(*c == ground, |d| d.border_1().border_color(ink))
                        })),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    face(
                        div()
                            .text_size(px(40.))
                            .line_height(px(42.))
                            .font_weight(FontWeight::BOLD),
                        &family,
                    )
                    .child("Display"),
                )
                .child(
                    face(
                        div()
                            .text_size(px(20.))
                            .line_height(px(26.))
                            .font_weight(FontWeight::MEDIUM),
                        &family,
                    )
                    .child("Heading for a scene"),
                )
                .child(
                    face(div().text_size(px(13.)).line_height(px(19.)), &body)
                        .child("Body text reads like this, calm and short."),
                )
                .child(
                    face(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM),
                        &body,
                    )
                    .child("Caption, the smallest that still reads"),
                ),
        )
        .child(if moving {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .pl(px(6.))
                        .pr(px(12.))
                        .py(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(8.))
                        .bg(ink)
                        .text_color(ground)
                        .child(
                            div()
                                .size(px(28.))
                                .rounded(px(6.))
                                .bg(primary)
                                .text_color(on_primary),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    face(
                                        div()
                                            .text_size(px(13.))
                                            .line_height(px(16.))
                                            .font_weight(FontWeight::BOLD),
                                        &family,
                                    )
                                    .child("Guest name"),
                                )
                                .child(
                                    face(div().text_size(px(10.5)).line_height(px(14.)), &body)
                                        .child("Role, company"),
                                ),
                        ),
                )
                .child(
                    div()
                        .font_family(theme::MONO)
                        .text_size(px(10.5))
                        .child(format!(
                            "in {} · out {}",
                            ms(w.motion.enter),
                            ms(w.motion.exit)
                        )),
                )
        } else {
            let sound = if w.sound.is_empty() {
                "Sound · waiting".to_string()
            } else {
                "Sound · set".to_string()
            };
            div()
                .flex()
                .gap(px(10.))
                .child(dashed("Motion · waiting".into()))
                .child(dashed(sound))
                .child(dashed("Sample title · waiting".into()))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_tools_this_screens_agent_is_told_about_are_real() {
        assert_eq!(
            motioon_mcp::tools::unknown_names(super::CONTEXT),
            Vec::<String>::new()
        );
    }
}
