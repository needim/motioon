//! The Storyboard tab of the left panel: the project's storyboard (`storyboard.md`) as one
//! card per scene, each with a frame of its middle (`scene_stills`), where it is on the
//! timeline and how long it is against the length written in its heading. A click on a placed scene moves the playhead to it; a scene not on
//! the timeline yet is placed at the playhead. The text is edited in a window of its own
//! (the one scripts use), and the assistant writes the storyboard or makes the video from it
//! with the same tools an agent outside the editor has (`write_storyboard`, `set_scene`,
//! `check_storyboard`).

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use motioon_model::{Command, Time, storyboard};

use crate::editor::{Editor, RightTab};
use crate::theme;

const WRITE_PROMPT: &str = "Write a storyboard for this project with write_storyboard: ask me what you need to know (goal, audience, platform, length, call to action) with ask_user first.";
const MAKE_PROMPT: &str = "Make the video from the storyboard: read get_docs topic craft, build it shot by shot (each shot's settled frame judged full size first, then the camera and the motion), place each scene with set_scene, then run check_craft and check_storyboard and fix what they find.";

impl Editor {
    /// Sends a message to the assistant as if it had been typed, with its tab in front.
    pub(crate) fn ask_assistant(
        &mut self,
        prompt: &str,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.right_tab = RightTab::Assistant;
        let input = self.assistant.input.clone();
        input.update(cx, |i, cx| i.set_value(prompt.to_string(), window, cx));
        self.submit_prompt(window, cx);
    }

    /// Places a scene of the storyboard on the main composition at the playhead.
    fn place_scene_here(&mut self, name: String) {
        let start = Time::from_secs_f64(self.t).rounded_to_ms();
        let command = Command::SetScene {
            comp: None,
            name,
            start: Some(start),
            rename: None,
            remove: false,
        };
        self.run("Place scene", [command]);
    }

    /// Saves the storyboard's text from its window, renaming the scenes whose headings were
    /// renamed, as `write_storyboard` does.
    pub fn try_save_storyboard(&mut self, text: &str) -> Result<String, String> {
        let commands = storyboard::replace_commands(&self.base, text.to_string());
        self.try_run("Storyboard", commands)
            .map_err(|e| e.to_string())?;
        let n = storyboard::scenes(text).len();
        Ok(format!(
            "Saved the storyboard: {}",
            crate::theme::count(n, "scene")
        ))
    }

    pub fn storyboard_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let text = self.base.storyboard.clone();
        let scenes = storyboard::scenes(&text);
        let main = self.base.main_composition();
        let ranges = main.map(storyboard::ranges).unwrap_or_default();
        let busy = matches!(self.assistant.status, crate::assistant::AgentStatus::Busy);

        // gpui-kit buttons on the theme's radius, as everywhere else in the editor; the AI
        // one is not a filled black pill, which outweighed the rest of the window.
        let button = |id: &'static str, label: &'static str, icon: &'static str| {
            theme::labelled_button(id, icon, label, !busy)
                .flex_1()
                .justify_center()
        };
        let edit = button(
            "storyboard-edit",
            if text.trim().is_empty() {
                "Write"
            } else {
                "Edit"
            },
            "pen-line",
        )
        .on_click(cx.listener(|this, _, _, cx| {
            let text = this.base.storyboard.clone();
            this.open_code_window(crate::code_window::CodeKey::Storyboard, text, cx);
        }));
        let ai = if scenes.is_empty() {
            button("storyboard-ai-write", "Write with AI", "sparkles").on_click(cx.listener(
                |this, _, window, cx| {
                    this.ask_assistant(WRITE_PROMPT, window, cx);
                    cx.notify();
                },
            ))
        } else {
            button("storyboard-make", "Make the video", "sparkles").on_click(cx.listener(
                |this, _, window, cx| {
                    this.ask_assistant(MAKE_PROMPT, window, cx);
                    cx.notify();
                },
            ))
        };

        let small = |s: String| {
            div()
                .min_w_0()
                .text_size(px(theme::TEXT_XS))
                .line_height(px(16.))
                .text_color(theme::muted())
                .child(s)
        };
        // The panel is titled already: the brief, then the scenes.
        let mut body = div().flex().flex_col().gap(px(8.)).min_w_0();
        let empty = text.trim().is_empty();
        if empty {
            // The buttons go in the empty state itself.
            return div()
                .w_full()
                .child(crate::ui::empty_state(
                    "film",
                    "No storyboard yet",
                    "The story of the video, scene by scene: the assistant reads it before every change.",
                    vec![edit.into_any_element(), ai.into_any_element()],
                ))
                .into_any_element();
        } else {
            let brief = storyboard::brief(&text);
            if !brief.is_empty() {
                let open = self.storyboard_brief_open;
                let long =
                    brief.lines().filter(|l| !l.trim().is_empty()).count() > 4 || brief.len() > 280;
                // Closed: its first lines as plain text (the scenes are what this tab is for);
                // open: all of it, in markdown.
                let preview: String = brief
                    .lines()
                    .map(|l| {
                        l.trim()
                            .trim_start_matches('#')
                            .trim_start_matches(['-', '*', ' '])
                            .replace("**", "")
                    })
                    .filter(|l| !l.is_empty())
                    .take(3)
                    .collect::<Vec<_>>()
                    .join("\n");
                body = body
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(theme::fg2())
                            .when(long && !open, |d| {
                                d.max_h(px(17. * 5.)).overflow_hidden().child(preview)
                            })
                            .when(!long || open, |d| {
                                d.child(crate::markdown::render(brief, None, None))
                            }),
                    )
                    .when(long, |d| {
                        d.child(
                            div()
                                .id("storyboard-brief-more")
                                .relative()
                                .child(crate::debug_control::target("storyboard-brief-more"))
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::accent_text())
                                .child(if open {
                                    "Show less"
                                } else {
                                    "Show all of the brief"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.storyboard_brief_open = !this.storyboard_brief_open;
                                    cx.notify();
                                })),
                        )
                    });
            }
        }
        body = body.child(div().flex().gap(px(6.)).child(edit).child(ai));

        // Each placed scene's middle, in the format on the canvas, drawn off the window's thread.
        self.scene_stills.collect();
        self.scene_stills
            .keep_only(&scenes.iter().map(|s| s.name.clone()).collect::<Vec<_>>());
        let root = self.bundle_dir();
        let format = self.format_id.clone();
        let (w, h) = self
            .base
            .format(&format)
            .map_or((16, 9), |f| (f.width, f.height));
        let thumb_h = (crate::scene_stills::HEIGHT / 2) as f32;
        let thumb_w = (thumb_h * w as f32 / h.max(1) as f32).min(thumb_h * 16. / 9.);
        let mut shared: Option<std::sync::Arc<motioon_model::Project>> = None;
        for (i, scene) in scenes.into_iter().enumerate() {
            let range = ranges.iter().find(|(n, ..)| *n == scene.name).copied();
            let (where_, long) = match range {
                Some((_, a, b)) => {
                    let len = b - a;
                    let off = scene
                        .length
                        .is_some_and(|l| (len - l).as_secs_f64().abs() > crate::editor::FRAME);
                    (
                        format!("{}–{}", a.rounded_to_ms(), b.rounded_to_ms()),
                        Some((len, off)),
                    )
                }
                None => ("Not on the timeline yet".to_string(), None),
            };
            let length = match (long, scene.length) {
                (Some((len, _)), Some(w)) => {
                    format!("{} / {}", len.rounded_to_ms(), w.rounded_to_ms())
                }
                (Some((len, _)), None) => len.rounded_to_ms().to_string(),
                (None, Some(w)) => w.rounded_to_ms().to_string(),
                (None, None) => String::new(),
            };
            let off = long.is_some_and(|(_, off)| off);
            let id = SharedString::from(format!("storyboard-scene-{i}"));
            let name = scene.name.clone();
            let start = range.map(|(_, a, _)| a);
            let current = range
                .is_some_and(|(_, a, b)| self.t >= a.as_secs_f64() && self.t < b.as_secs_f64());
            let still = match (range, &root) {
                (Some((_, a, b)), Some(root)) => {
                    use std::hash::{Hash, Hasher};
                    let mut key = std::collections::hash_map::DefaultHasher::new();
                    (
                        self.revision,
                        a.as_secs_f64().to_bits(),
                        b.as_secs_f64().to_bits(),
                        &format.0,
                    )
                        .hash(&mut key);
                    let middle = (a.as_secs_f64() + b.as_secs_f64()) / 2.;
                    let (base, inherited) = (&self.base, &self.inherited);
                    self.scene_stills.frame(
                        &scene.name,
                        key.finish(),
                        middle,
                        &format,
                        root,
                        &mut || {
                            let project = shared
                                .get_or_insert_with(|| std::sync::Arc::new(base.clone()))
                                .clone();
                            (project, inherited.clone())
                        },
                    )
                }
                _ => None,
            };
            let f = motioon_model::storyboard::scene_fields(&scene);
            // The scene the playhead is in shows all of itself; the others three lines a field.
            let row = |label: &'static str, value: String| {
                (!value.trim().is_empty()).then(|| {
                    div()
                        .min_w_0()
                        .flex()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .child(
                            div()
                                .w(px(58.))
                                .flex_none()
                                .line_height(px(17.))
                                .text_color(theme::muted())
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .line_height(px(17.))
                                .text_color(theme::fg2())
                                .when(!current, |d| d.max_h(px(17. * 3.)).overflow_hidden())
                                .child(value),
                        )
                })
            };
            let must = f.priority.to_lowercase().contains("must");
            let card = div()
                .id(id.clone())
                .relative()
                .child(crate::debug_control::target(format!(
                    "storyboard-scene:{}",
                    scene.name
                )))
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5.))
                .p(px(10.))
                .rounded(px(theme::RADIUS_LG))
                .bg(theme::card())
                .border_1()
                .border_color(if current {
                    theme::accent()
                } else {
                    theme::border()
                })
                .hover(|s| s.bg(theme::hover()))
                .tooltip(theme::tooltip(if start.is_some() {
                    "Go to this scene"
                } else {
                    "Place this scene at the playhead"
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    match start {
                        Some(t) => {
                            this.playing = false;
                            this.t = t.as_secs_f64();
                        }
                        None => this.place_scene_here(name.clone()),
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        // The scene's middle; a placed scene's place keeps its size while
                        // the frame is drawn, one not placed yet has none.
                        .when(range.is_some(), |d| {
                            d.child(
                                div()
                                    .relative()
                                    .child(crate::debug_control::target(format!(
                                        "storyboard-frame:{}",
                                        scene.name
                                    )))
                                    .flex_none()
                                    .w(px(thumb_w))
                                    .h(px(thumb_h))
                                    .rounded(px(theme::RADIUS))
                                    .overflow_hidden()
                                    .bg(theme::raised())
                                    .when_some(still, |d, image| {
                                        d.child(
                                            gpui::img(image)
                                                .size_full()
                                                .object_fit(gpui::ObjectFit::Contain),
                                        )
                                    }),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .flex()
                                        .items_start()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(12.5))
                                                .line_height(px(17.))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::fg())
                                                .child(scene.name.clone()),
                                        )
                                        .child(
                                            theme::num(
                                                div()
                                                    .flex_none()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .line_height(px(17.)),
                                            )
                                            .text_color(if off {
                                                theme::warn()
                                            } else {
                                                theme::muted()
                                            })
                                            .child(length),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.))
                                        .when(!f.priority.is_empty(), |d| {
                                            d.child(
                                                theme::badge(
                                                    f.priority.clone(),
                                                    if must { theme::fg() } else { theme::fg2() },
                                                    theme::raised(),
                                                )
                                                .flex_none(),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex_none()
                                                .text_size(px(theme::TEXT_XS))
                                                .line_height(px(16.))
                                                .text_color(theme::muted())
                                                .child(where_),
                                        ),
                                ),
                        ),
                )
                .children(row("Visual", f.visual.clone()))
                .children(row("On screen", f.on_screen.clone()))
                .children(row("Audio", f.audio.clone()))
                .when(current, |d| d.children(row("Purpose", f.purpose.clone())))
                // Free text with no labelled lines is all the card has: shown always.
                .when(
                    current
                        || (f.visual.is_empty() && f.on_screen.is_empty() && f.audio.is_empty()),
                    |d| d.children(row("Notes", f.rest.clone())),
                );
            body = body.child(card);
        }
        let stray: Vec<String> = ranges
            .iter()
            .filter(|(n, ..)| !storyboard::scenes(&text).iter().any(|s| s.name == *n))
            .map(|(n, ..)| n.to_string())
            .collect();
        if !stray.is_empty() {
            body = body.child(small(format!(
                "On the timeline but not in the storyboard: {}",
                stray.join(", ")
            )));
        }
        body.into_any_element()
    }
}
