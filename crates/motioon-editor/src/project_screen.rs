//! The storyboard screen: a project on the start screen, before (and instead of) the editor.
//! The brief and the media to use, the scene cards of the markdown storyboard, the formats,
//! and the assistant writing the storyboard with the person. A person's edits are `Session`
//! commands (`SetStoryboard` through `storyboard::replace_commands`); the assistant's go
//! through `write_storyboard` / `edit_storyboard` on the same session (`ProjectChat`). The
//! editor is a separate step ("Open in editor").

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, SharedString, Window, div, prelude::*, px,
};

use motioon_model::storyboard::{BriefFacts, StoryScene, brief_facts, scene_fields};
use motioon_model::{Command, Session, Time, storyboard};

use crate::focus::MenuTrap as _;
use crate::home::Home;
use crate::home_data::{Built, ProjectInfo};
use crate::home_ui::{self, Kind, btn, note, panel, small_btn, title};
use crate::running::Talk;
use crate::theme;
use gpui_kit::component::input::{EditorState, InputState, TextareaState};

/// What the project's assistant is told before the person's first message. One conversation
/// goes on through the project's steps; a note with a message says which document is open.
const CONTEXT: &str = "motioon project screen: the person makes this video with you, step by step: the storyboard, then \
the video made from it, then its result. A note in brackets with a message says which document is open. \
On the storyboard (the project is open): write and change only the storyboard (write_storyboard, edit_storyboard; \
get_workspace and get_guidelines for the brand, list_assets for the media). If the workspace has a skill for this kind \
of video (list_skills), read it with get_skill, follow it and name it in the brief as a \"Skill: <id>\" line; do not \
build layers there, the video is made from the storyboard afterwards. Every storyboard starts with its direction \
(Idea, Look, Rhythm, Banned; get_docs topic craft): when the brief leaves it open, offer two or three directions that \
differ in idea (ask_user) before writing the scenes. Each scene's Visual line opens with its shots (Type, Macro, \
Fly-through, Wall, Hero, Split, Data, Field; never one kind twice in a row) and says how it comes out of the one before. On the result (the made video's edit is open): \
change the video as asked with apply_ops and the other editing tools: add a format (an add_format operation with a \
preset such as 1x1, then lay the layers out for it and run check_layout), retime, restyle, replace media; keep it true \
to the storyboard, and check your work with render_contact_sheet. The video may have been made several times: \
After an explicit reusable design correction, read get_guidelines and use propose_brand_rule after applying the edit; skip one-off changes. \
list_versions shows the versions and which one is open, delete_version removes one. Ask with ask_user only what you cannot decide.";

/// The notes that say which document the conversation is on.
const ON_STORYBOARD: &str = "Now on the storyboard: the project is open";
const ON_RESULT: &str = "Now on the result: the made video's edit is open, not the project";

/// Fonts stay available to text and the agent, but are not footage chosen for a storyboard.
fn video_media(project: &motioon_model::Project) -> impl Iterator<Item = &motioon_model::Asset> {
    project.assets.iter().filter(|a| {
        a.kind != motioon_model::AssetKind::Font
            && !project.references.iter().any(|r| r.asset == a.id)
    })
}

pub struct ProjectScreen {
    pub path: PathBuf,
    pub session: Arc<Mutex<Session>>,
    revision: u64,
    pub(crate) chat_error: Option<crate::agent_bar::TalkError>,
    pub(crate) production_chat_boundary: usize,
    /// The revision of the made video's edit when the conversation last worked on it.
    edit_revision: u64,
    pub brief: Entity<TextareaState>,
    /// The media chosen for the video (`None`: all; an empty list: no media).
    pub media: Option<Vec<String>>,
    /// The box a reference's URL is typed in: made when the screen is first drawn (gpui-kit's
    /// field needs the window).
    reference_input: Option<Entity<InputState>>,
    pub(crate) reference_range: Option<ReferenceRange>,
    /// The scene whose text is being changed (in `scene_input`).
    pub(crate) editing: Option<String>,
    scene_input: Entity<TextareaState>,
    /// The scene shown open (the others are rows); `None`: the one being built, else the first.
    pub(crate) open_scene: Option<String>,
    /// The whole storyboard as text, being changed.
    pub(crate) text_mode: bool,
    /// gpui-kit's code editor (`kit_field::code_state`, Markdown: not colored, Enter keeping
    /// the indentation): made when the text is first opened (it needs the window).
    text_input: Option<Entity<EditorState>>,
    error: Option<String>,
    /// The storyboard or the result.
    pub tab: ProjectTab,
    /// A version's choices and download outlive its player when another version is shown.
    pub(crate) preview_states: std::collections::HashMap<PathBuf, crate::result_view::PreviewState>,
    _subscriptions: Vec<gpui::Subscription>,
}

pub(crate) struct ReferenceRange {
    id: String,
    times: [Entity<InputState>; 2],
    at: Time,
    drag: Option<Option<usize>>,
    playing_since: Option<std::time::Instant>,
    last_frame: std::cell::RefCell<Option<Arc<gpui::RenderImage>>>,
}

impl ReferenceRange {
    fn values(&self, cx: &Context<Home>) -> Option<[Time; 2]> {
        Some([
            self.times[0].read(cx).value().trim().parse().ok()?,
            self.times[1].read(cx).value().trim().parse().ok()?,
        ])
    }

    fn seek(&mut self, time: Time, duration: Time, window: &mut Window, cx: &mut Context<Home>) {
        self.playing_since = None;
        self.at = time;
        if let Some(Some(handle)) = self.drag {
            let [from, to] = self.values(cx).unwrap_or([Time::ZERO, duration]);
            let step = Time::from_secs_f64(0.001);
            let time = if handle == 0 {
                time.min((to - step).max(Time::ZERO))
            } else {
                time.max((from + step).min(duration))
            };
            self.at = time;
            self.times[handle].update(cx, |input, cx| {
                input.set_value(time.to_string(), window, cx)
            });
        }
    }
}

pub(crate) struct ProjectView {
    pub screen: ProjectScreen,
    pub preview: Option<crate::result_view::Preview>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectTab {
    Storyboard,
    Result,
}

impl ProjectScreen {
    /// The project's name (its file's name when it has none).
    pub fn name(&self) -> String {
        let name = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .project()
            .name
            .clone();
        if name.is_empty() {
            self.path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            name
        }
    }

    /// Takes in changes made to the document elsewhere and, `chat_on` being the document the
    /// conversation works on, to the made video's edit. `true` if it must be drawn again.
    fn poll(&mut self, chat_on: Option<PathBuf>) -> bool {
        let p = self;
        let mut changed = false;
        // The made video changed by the agent: its formats and their layout read again (the
        // preview reads the edit again by itself).
        if let Some(on) = chat_on
            && on
                .file_name()
                .is_some_and(|n| n == motioon_model::productions::EDIT_BUNDLE)
            && let Some(dir) = on.parent()
            && let Ok(meta) = std::fs::metadata(motioon_model::project_file(&on))
            && let Ok(t) = meta.modified()
        {
            let stamp = t
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            if stamp != p.edit_revision {
                if p.edit_revision != 0 {
                    if let Err(e) = motioon_production::refresh(dir) {
                        p.error = Some(format!("The formats were not checked again: {e:#}"));
                    }
                    changed = true;
                }
                p.edit_revision = stamp;
            }
        }
        let mut s = p.session.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = s.refresh() {
            // Said once while it lasts: this runs on every poll.
            let error = format!("The project was not read again: {e}");
            if p.error.as_ref() != Some(&error) {
                p.error = Some(error);
                changed = true;
            }
        }
        if s.revision() != p.revision {
            p.revision = s.revision();
            changed = true;
        }
        changed
    }
}

impl Home {
    /// Inputs kept with a draft must stop receiving keys once their screen or editor closes.
    pub(crate) fn restore_project_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = |input: &Entity<TextareaState>| {
            gpui::Focusable::focus_handle(input.read(cx), cx).is_focused(window)
        };
        let text_focused = |input: &Option<Entity<EditorState>>| {
            input
                .as_ref()
                .is_some_and(|i| gpui::Focusable::focus_handle(i.read(cx), cx).is_focused(window))
        };
        let hidden = self.project_views.values().any(|v| {
            focused(&v.screen.brief)
                || focused(&v.screen.scene_input)
                || text_focused(&v.screen.text_input)
        }) || self.project.as_ref().is_some_and(|p| {
            (p.editing.is_none() && focused(&p.scene_input))
                || (!p.text_mode && text_focused(&p.text_input))
                || (focused(&p.brief)
                    && !storyboard::scenes(
                        &p.session
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .project()
                            .storyboard,
                    )
                    .is_empty())
        });
        if hidden {
            window.focus(&self.focus, cx);
        }
    }

    /// Undo (or redo) on the open project's storyboard, which owns its history while it is
    /// shown and no video is being made. `false` if it is not.
    pub(crate) fn step_storyboard_history(&mut self, redo: bool, cx: &App) -> bool {
        if self.building(cx).is_some() {
            return false;
        }
        let Some(p) = self
            .project
            .as_mut()
            .filter(|p| p.tab == ProjectTab::Storyboard)
        else {
            return false;
        };
        let mut session = p.session.lock().unwrap_or_else(|e| e.into_inner());
        p.error = if redo { session.redo() } else { session.undo() }.err();
        drop(session);
        self.infos = None;
        true
    }

    /// Keep inputs, conversations and downloads when navigating away from a project.
    pub(crate) fn leave_project(&mut self) {
        if let Some(screen) = self.project.take() {
            let mut preview = self.preview.take();
            if let Some(v) = preview.as_mut() {
                v.playing = false;
                v.scrubbing = false;
                v.end_hover();
                // A cached player is no longer ticked, so stop its audio before parking it.
                v.tick();
            }
            self.project_views
                .insert(screen.path.clone(), ProjectView { screen, preview });
        }
    }

    /// Opens a project on the storyboard screen.
    pub(crate) fn open_screen(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Finder/CLI paths and workspace cards can use different spellings of the same
        // bundle (for example /var and /private/var). They must share one screen and draft.
        let canonical = crate::running::canonical(path);
        let path = canonical.as_path();
        if self.project.as_ref().is_some_and(|p| p.path == path) {
            return;
        }
        if let Some(dir) = motioon_model::workspace::find(path) {
            motioon_model::workspace::remember(&dir);
        }
        if let Some(view) = self.project_views.remove(path)
            && motioon_model::project_file(path).is_file()
        {
            self.leave_project();
            self.project = Some(view.screen);
            self.preview = view.preview;
            self.poll_project(cx);
            return;
        }
        let session = match Session::open(path) {
            Ok(s) => Arc::new(Mutex::new(s)),
            Err(e) => {
                self.error = Some(format!("Could not open the project: {e}"));
                return;
            }
        };
        // ↵ is done (the scene's text saved), ⇧↵ starts a line; up to eight lines, then the
        // box scrolls. Reached with Tab, its text is selected.
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder(placeholder)
                    .auto_grow(1, 8)
                    .submit_on_enter(true)
            });
            crate::focus::select_area_when_tabbed(&input, cx);
            input
        };
        let scene_input = input("", window, cx);
        let brief = input(
            "What is the video? Its goal, who watches it, how long, the call to action",
            window,
            cx,
        );
        let save_scene = cx.subscribe(&scene_input, |this: &mut Home, input, event, cx| {
            if crate::kit_field::submits(event, &input.read(cx).value()) {
                this.save_scene(cx);
                cx.notify();
            }
        });
        self.leave_project();
        self.project = Some(ProjectScreen {
            path: path.to_path_buf(),
            session,
            revision: 0,
            chat_error: None,
            production_chat_boundary: 0,
            edit_revision: 0,
            brief,
            media: None,
            reference_input: None,
            reference_range: None,
            editing: None,
            scene_input,
            open_scene: None,
            text_mode: false,
            text_input: None,
            error: None,
            // A project with a video made opens on it; one still being written, on its storyboard.
            tab: if motioon_model::productions::list(path)
                .first()
                .is_some_and(|(_, r)| r.phase == motioon_model::productions::Phase::Done)
            {
                ProjectTab::Result
            } else {
                ProjectTab::Storyboard
            },
            preview_states: Default::default(),
            _subscriptions: vec![save_scene],
        });
        self.preview = None;
    }

    /// Takes in changes made to the documents of the project screens elsewhere (by their
    /// conversations among others). `true` if the screen must be drawn again.
    pub(crate) fn poll_project(&mut self, cx: &gpui::App) -> bool {
        let running = self.running.read(cx);
        let chat_on = |path: &std::path::Path| {
            running
                .chat(&Talk::Project(path.to_path_buf()))
                .map(|c| c.path())
        };
        let mut changed = false;
        if let Some(p) = self.project.as_mut() {
            changed |= p.poll(chat_on(&p.path));
        }
        for view in self.project_views.values_mut() {
            changed |= view.screen.poll(chat_on(&view.screen.path));
        }
        changed
    }

    /// Sends `text` and `images` to the project's assistant (started on the first message), on
    /// the document of the step shown: the project, or on the Result tab the video shown.
    pub(crate) fn send_chat(
        &mut self,
        text: String,
        images: Vec<std::path::PathBuf>,
        cx: &mut gpui::App,
    ) {
        if text.trim().is_empty() {
            return;
        }
        let Some(p) = self.project.as_ref() else {
            return;
        };
        let (target, note) = match (p.tab, self.preview.as_ref()) {
            (ProjectTab::Result, Some(v)) => {
                (motioon_model::productions::edit_bundle(&v.dir), ON_RESULT)
            }
            _ => (p.path.clone(), ON_STORYBOARD),
        };
        let talk = Talk::Project(p.path.clone());
        if self.running.read(cx).chat(&talk).is_none() {
            // A session of its own on the document: the screen's follows its changes on disk.
            // The conversation is kept under the project's name, whichever step it began on.
            let project = p.path.clone();
            let preview_session = self
                .preview
                .as_mut()
                .filter(|v| v.bundle == target)
                .and_then(|v| v.editor_session.clone());
            let started = preview_session
                .map_or_else(
                    || {
                        Session::open(&target)
                            .map(|s| Arc::new(Mutex::new(s)))
                            .map_err(|e| crate::agent_bar::TalkError::Failed(e.to_string()))
                    },
                    Ok,
                )
                .and_then(|session| self.start_talk(session, CONTEXT, &project));
            let Some(p) = self.project.as_mut() else {
                return;
            };
            match started {
                Ok(c) => {
                    p.chat_error = None;
                    let (owner, place) = (Some(self.window_id), p.name());
                    self.running
                        .update(cx, |r, cx| r.add_chat(owner, talk.clone(), place, c, cx));
                }
                Err(e) => {
                    p.chat_error = Some(e);
                    return;
                }
            }
        }
        self.running.update(cx, |r, cx| {
            let Some(chat) = r.chat_mut(&talk) else {
                return;
            };
            let names: Vec<String> = images
                .iter()
                .map(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                })
                .collect();
            chat.send_with_named_at(
                &target,
                note,
                text,
                crate::chat_images::prompt_images(&images),
                &names,
            );
            cx.notify();
        });
    }

    /// "Write the storyboard": the brief, the media and the formats, sent to the assistant.
    pub(crate) fn write_with_ai(&mut self, images: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(p) = self.project.as_ref() else {
            return;
        };
        let brief = p.brief.read(cx).value().trim().to_string();
        let project = p
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .project()
            .clone();
        let formats: Vec<String> = project
            .formats
            .iter()
            .filter(|f| f.enabled)
            .map(|f| format!("{} ({}×{})", f.display_name(), f.width, f.height))
            .collect();
        let media: Vec<String> = video_media(&project)
            .filter(|a| p.media.as_ref().is_none_or(|ids| ids.contains(&a.id.0)))
            .map(|a| format!("{} ({:?} \"{}\")", a.id, a.kind, a.name).to_lowercase())
            .collect();
        let mut text = String::from("Write the storyboard for this video.");
        if !brief.is_empty() {
            text.push_str(&format!("\nBrief: {brief}"));
        }
        text.push_str(&format!("\nFormats: {}.", formats.join(", ")));
        if p.media.as_ref().is_some_and(|ids| ids.is_empty()) {
            text.push_str("\nMedia to use: none. Do not use project media in this video.");
        } else if !media.is_empty() {
            text.push_str(&format!("\nMedia to use: {}.", media.join("; ")));
        }
        text.push_str("\nRead get_docs topic craft first. Start with the direction (Idea, Look, Rhythm, Banned): unless my brief already sets it, offer me two or three directions that differ in idea, not wording, with ask_user, then write the scenes to the one I pick, each Visual line opening with its shots and no shot kind twice in a row.");
        text.push_str("\nAsk me (ask_user) only what you cannot decide from this.");
        if let Some(file) = &crate::debug_control::launch().storyboard_prompt {
            let _ = std::fs::write(file, &text);
            return;
        }
        self.send_chat(text, images, cx);
    }

    fn begin_scene(
        &mut self,
        name: String,
        body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // While a video is made from it, the storyboard stays as it is (see `storyboard_tab`).
        if self.building(cx).is_some() {
            return;
        }
        let Some(p) = self.project.as_mut() else {
            return;
        };
        p.editing = Some(name);
        p.scene_input.update(cx, |i, cx| {
            i.set_value(body, window, cx);
            let end = i.value().len();
            i.set_selected_range(end..end, cx);
        });
        let handle = gpui::Focusable::focus_handle(p.scene_input.read(cx), cx);
        window.focus(&handle, cx);
        // A click elsewhere keeps the scene's new text, as Enter does.
        self.edit_blur = Some(cx.on_blur(&handle, window, |this, _, cx| {
            this.edit_blur = None;
            this.save_scene(cx);
            cx.notify();
        }));
    }

    /// A scene card's new text goes into the storyboard, as one undo step.
    fn save_scene(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.project.as_mut() else {
            return;
        };
        let Some(name) = p.editing.take() else { return };
        let new = p.scene_input.read(cx).value().trim().to_string();
        let mut s = p.session.lock().unwrap_or_else(|e| e.into_inner());
        let text = s.project().storyboard.clone();
        let Some(scene) = storyboard::scenes(&text)
            .into_iter()
            .find(|x| x.name == name)
        else {
            return;
        };
        if scene.body == new {
            return;
        }
        let next = if scene.body.is_empty() {
            storyboard::edit(
                &text,
                &format!("## {}\n", scene.heading),
                &format!("## {}\n{new}\n", scene.heading),
            )
        } else {
            storyboard::edit(&text, &scene.body, &new)
        };
        match next {
            Ok(next) => {
                let commands = storyboard::replace_commands(s.project(), next);
                crate::home::run(&mut *s, "Storyboard", commands, &mut p.error);
            }
            Err(e) => p.error = Some(format!("{e} (change it in the text instead)")),
        }
    }

    /// "Open in editor": the video made last, at the format and the moment shown (the video
    /// is built in its own edit, not in the project); the project itself before one is made.
    pub(crate) fn open_in_editor(&mut self, project: &std::path::Path, cx: &mut Context<Self>) {
        // The video shown (the one being made is its work copy, followed live: the agent's
        // changes come in, and when it is done the editor goes on in the edit).
        if let Some(v) = self
            .preview
            .as_ref()
            .filter(|v| motioon_model::productions::project_of(&v.dir) == project)
        {
            let at = crate::EditorAt {
                format: Some(v.format.clone()),
                at: Some(v.t),
            };
            crate::home::open_editor_here(&v.bundle, at, cx);
            return;
        }
        // From the storyboard while a video is made: that video, as far as it is built.
        if let Some(work) = self
            .production_of(project, cx)
            .filter(|p| !p.finished())
            .map(|p| motioon_model::productions::work_bundle(&p.dir))
            .filter(|w| w.exists())
        {
            crate::home::open_editor_here(&work, crate::EditorAt::default(), cx);
            return;
        }
        let made = motioon_model::productions::list(project)
            .into_iter()
            .find(|(_, r)| r.phase == motioon_model::productions::Phase::Done && r.bundle.exists())
            .map(|(_, r)| r.bundle);
        match made {
            Some(bundle) => crate::home::open_editor_here(&bundle, crate::EditorAt::default(), cx),
            None => self.open_project(project, cx),
        }
    }

    /// The brief says the video follows `skill` (`None`: no skill).
    fn set_skill(&mut self, skill: Option<&str>, cx: &gpui::App) {
        // While a video is made from it, the storyboard stays as it is (see `storyboard_tab`).
        if self.building(cx).is_some() {
            return;
        }
        let Some(p) = self.project.as_mut() else {
            return;
        };
        let mut s = p.session.lock().unwrap_or_else(|e| e.into_inner());
        let next = storyboard::with_skill(&s.project().storyboard, skill);
        let commands = storyboard::replace_commands(s.project(), next);
        crate::home::run(&mut *s, "Skill", commands, &mut p.error);
    }

    /// The storyboard as text: `load` puts the storyboard as it is now in the box, with the
    /// cursor at its start (otherwise the box keeps what was typed in it).
    fn open_text(&mut self, load: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.project.as_mut() else {
            return;
        };
        let input = p.text_input.get_or_insert_with(|| {
            cx.new(|cx| {
                crate::kit_field::code_state(crate::code_highlight::CodeLang::Markdown, window, cx)
            })
        });
        if load {
            let text = p
                .session
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .project()
                .storyboard
                .clone();
            input.update(cx, |i, cx| i.set_value(text, window, cx));
        }
        p.text_mode = true;
    }

    fn save_text(&mut self, cx: &mut Context<Self>) {
        // While a video is made from it, the storyboard stays as it is (see `storyboard_tab`).
        if self.building(cx).is_some() {
            return;
        }
        let Some(p) = self.project.as_mut() else {
            return;
        };
        let Some(input) = p.text_input.as_ref() else {
            return;
        };
        let text = input.read(cx).value().to_string();
        let mut s = p.session.lock().unwrap_or_else(|e| e.into_inner());
        let commands = storyboard::replace_commands(s.project(), text);
        if crate::home::run(&mut *s, "Storyboard", commands, &mut p.error) {
            p.text_mode = false;
        }
    }

    /// "Add media…": files from this Mac copied into the project, chosen for the video.
    fn add_media(&mut self, cx: &mut Context<Self>) {
        let rx = crate::system::pick_paths(
            cx,
            gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some("Add".into()),
            },
        );
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |home, cx| {
                    home.import_media(&paths);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn import_media(&mut self, paths: &[PathBuf]) {
        let Some(p) = self.project.as_mut() else {
            return;
        };
        let mut s = p.session.lock().unwrap_or_else(|e| e.into_inner());
        let bundle = s.path().to_path_buf();
        let mut taken: Vec<_> = s.project().assets.iter().map(|a| a.id.clone()).collect();
        let mut commands = Vec::new();
        // A file that could not be copied is said even when the others are added.
        let mut not_copied = None;
        for path in paths {
            match motioon_media::import_file(&bundle, path, &taken) {
                Ok(asset) => {
                    taken.push(asset.id.clone());
                    if asset.kind != motioon_model::AssetKind::Font
                        && let Some(media) = p.media.as_mut()
                    {
                        media.push(asset.id.0.clone());
                    }
                    commands.push(Command::AddAsset {
                        asset: Box::new(asset),
                    });
                }
                Err(e) => not_copied = Some(format!("{}: {e:#}", path.display())),
            }
        }
        let refused =
            !commands.is_empty() && !crate::home::run(&mut *s, "Add media", commands, &mut p.error);
        if !refused && not_copied.is_some() {
            p.error = not_copied;
        }
    }

    /// Turns a format on or off for this project (the main one stays).
    fn toggle_format(&mut self, preset: &str, cx: &gpui::App) {
        // While a video is made from it, the storyboard stays as it is (see `storyboard_tab`).
        if self.building(cx).is_some() {
            return;
        }
        let Some(p) = self.project.as_mut() else {
            return;
        };
        let project = p
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .project()
            .clone();
        let mut on: Vec<String> = motioon_model::productions::TARGETS
            .iter()
            .filter(|(id, _)| {
                let preset = motioon_model::FormatPreset::find(id).expect("a preset");
                project
                    .formats
                    .iter()
                    .any(|f| f.enabled && preset.matches(f))
            })
            .map(|(id, _)| id.to_string())
            .collect();
        if on.iter().any(|x| x == preset) {
            if on.len() > 1 {
                on.retain(|x| x != preset);
            }
        } else {
            on.push(preset.to_string());
        }
        // Said as `home::run` says an edit's outcome: the refusal, or nothing.
        p.error = motioon_production::set_formats(&p.session, &on)
            .err()
            .map(|e| format!("{e:#}"));
    }

    /// The project open: where it is, what it is, its three steps and what to do next; then
    /// the storyboard or the result.
    pub(crate) fn project_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(p) = self.project.as_mut()
            && p.reference_input.is_none()
        {
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder("Direct image or video URL"));
            crate::focus::select_when_tabbed(&input, cx);
            p.reference_input = Some(input);
        }
        let Some(p) = self.project.as_ref() else {
            return div().into_any_element();
        };
        let path = p.path.clone();
        let tab = p.tab;
        let text_mode = p.text_mode;
        let production = self.production_of(&path, cx);
        let info = ProjectInfo::read(&path, production.as_ref());
        let project = p
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .project()
            .clone();
        let working = production.is_some_and(|pr| !pr.finished());
        let has_scenes = !storyboard::scenes(&project.storyboard).is_empty();
        let made = info
            .latest
            .as_ref()
            .is_some_and(|(_, r)| r.phase == motioon_model::productions::Phase::Done);
        // Each page has its mark: a check once its part is done (the storyboard written, the
        // video made), its number before; the Preview's turns while the video is being made.
        let mark = |n: &'static str, done: bool, spinning: bool| {
            if spinning {
                div()
                    .flex_none()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(theme::spinner(14., theme::accent()))
            } else if done {
                div()
                    .flex_none()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme::success_bg())
                    .child(theme::icon("check", 11.).text_color(theme::success()))
            } else {
                div()
                    .flex_none()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(theme::control_border())
                    .text_color(theme::muted())
                    .text_size(px(10.5))
                    .child(n)
            }
        };
        let mut project_tab = |id, n, label, selected, done, spinning, next| {
            let button = div()
                .id(id)
                .relative()
                .child(crate::debug_control::target(id))
                .h(px(32.))
                .pl(px(7.))
                .pr(px(13.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_full()
                .border_1()
                .border_color(if selected {
                    theme::accent()
                } else {
                    gpui::rgba(0)
                })
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .when(selected, |d| {
                    d.bg(theme::accent_bg()).text_color(theme::fg())
                })
                .when(!selected, |d| {
                    d.text_color(theme::muted()).hover(|d| d.bg(theme::hover()))
                })
                .child(mark(n, done, spinning))
                .child(label);
            home_ui::control(
                button,
                self,
                window,
                cx,
                ("Project pages", id, label, Some(selected)),
                move |this, _, cx| {
                    if let Some(p) = this.project.as_mut() {
                        p.tab = next;
                    }
                    cx.notify();
                },
            )
        };
        let steps = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(project_tab(
                "ptab-storyboard",
                "1",
                "Storyboard",
                tab == ProjectTab::Storyboard,
                has_scenes,
                false,
                ProjectTab::Storyboard,
            ))
            .child(div().flex_none().w(px(20.)).h(px(1.)).bg(if has_scenes {
                theme::success()
            } else {
                theme::control_border()
            }))
            .child(project_tab(
                "ptab-result",
                "2",
                "Preview",
                tab == ProjectTab::Result,
                made && !working,
                working,
                ProjectTab::Result,
            ));
        let editor_path = path.clone();
        let open_editor = |this: &mut Self, kind: Kind, cx: &mut Context<Self>| {
            let button = home_ui::btn_area("project-open-editor", "Open in editor", kind).child(
                theme::icon("open-editor", 13.).text_color(if kind == Kind::Primary {
                    theme::bg()
                } else {
                    theme::fg()
                }),
            );
            home_ui::control(
                button,
                this,
                window,
                cx,
                (
                    "Project steps",
                    "project-open-editor",
                    "Open in editor",
                    None,
                ),
                move |this, _, cx| {
                    this.open_in_editor(&editor_path, cx);
                    cx.notify();
                },
            )
        };
        let mut actions = div().flex_none().flex().items_center().gap(px(8.));
        match tab {
            ProjectTab::Result => {
                // The download box's button is this step's commit; opening the editor is not.
                actions = actions
                    .children(self.versions_button(cx))
                    .child(open_editor(self, Kind::Secondary, cx));
            }
            // While a video is made, it plays on the Result step as far as it is built.
            ProjectTab::Storyboard if working => {
                actions = actions.child(open_editor(self, Kind::Secondary, cx)).child(
                    btn("project-play-built", "Watch it being made", Kind::Primary).on_click(
                        cx.listener(|this, _, _, cx| {
                            if let Some(p) = this.project.as_mut() {
                                p.tab = ProjectTab::Result;
                            }
                            cx.notify();
                        }),
                    ),
                );
            }
            ProjectTab::Storyboard => {
                if has_scenes {
                    let view =
                        |id: &'static str, icon: &'static str, label: &'static str, on: bool| {
                            div()
                                .id(id)
                                .relative()
                                .child(crate::debug_control::target(id))
                                .h(px(26.))
                                .pl(px(8.))
                                .pr(px(10.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .rounded(px(6.))
                                .text_size(px(12.))
                                .when(on, |d| {
                                    d.bg(theme::selected())
                                        .text_color(theme::fg())
                                        .font_weight(FontWeight::MEDIUM)
                                })
                                .when(!on, |d| {
                                    d.text_color(theme::muted()).hover(|s| s.bg(theme::hover()))
                                })
                                .child(theme::icon(icon, 13.).text_color(if on {
                                    theme::fg()
                                } else {
                                    theme::muted()
                                }))
                                .child(label)
                        };
                    actions = actions.child(
                        div()
                            .h(px(30.))
                            .p(px(2.))
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .rounded(px(8.))
                            .bg(theme::card())
                            .child(
                                view("project-cards", "layers", "Cards", !text_mode).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(p) = this.project.as_mut() {
                                            p.text_mode = false;
                                        }
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(view("project-text", "type", "Text", text_mode).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.open_text(true, window, cx);
                                    cx.notify();
                                }),
                            )),
                    );
                }
                actions = actions
                    .child(open_editor(self, Kind::Secondary, cx))
                    .child(if made {
                        div().into_any_element()
                    } else if has_scenes {
                        crate::home_ui::control(
                            home_ui::btn_area("project-generate", "Make the video", Kind::Primary),
                            self,
                            window,
                            cx,
                            ("Project steps", "project-generate", "Make the video", None),
                            |this, _, cx| {
                                this.generate(cx);
                                cx.notify();
                            },
                        )
                        .into_any_element()
                    } else {
                        div()
                            .text_color(theme::disabled())
                            .bg(theme::card())
                            .rounded(px(8.))
                            .px(px(14.))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .id("project-generate")
                            .child("Make the video")
                            .tooltip(theme::tooltip("Write the storyboard first"))
                            .into_any_element()
                    });
                if made {
                    // Each one is a version of its own, made from the storyboard as it is now; the
                    // ones made before stay as they are.
                    actions = actions.child(crate::home_ui::control(
                        home_ui::btn_area("project-generate", "Make a new version", Kind::Primary),
                        self,
                        window,
                        cx,
                        (
                            "Project steps",
                            "project-generate",
                            "Make a new version",
                            None,
                        ),
                        |this, _, cx| {
                            this.generate(cx);
                            cx.notify();
                        },
                    ));
                }
            }
        }
        let length: f64 = storyboard::scenes(&project.storyboard)
            .iter()
            .filter_map(|s| s.length.map(|l| l.as_secs_f64()))
            .sum();
        let on_formats: Vec<String> = project
            .formats
            .iter()
            .filter(|f| f.enabled)
            .map(|f| f.ratio_label())
            .collect();
        let skill = storyboard::skill(&project.storyboard);
        let meta = [
            (length > 0.0).then(|| format!("{}s", trim_secs(length))),
            (!on_formats.is_empty()).then(|| on_formats.join(", ")),
            skill,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let width = f32::from(window.viewport_size().width);
        let title_width = if width < 650. {
            width - 48.
        } else if width < 980. {
            width - 490.
        } else {
            (width - 280.) / 2.
        };
        let title_el = self.editable_title(
            crate::home_design::Field::ProjectName,
            info.name.clone(),
            "project-title",
            title_width,
            cx,
        );
        let identity = div()
            .flex_1()
            .flex_basis(px(0.))
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.))
            .child(
                div()
                    .id("project-back")
                    .relative()
                    .child(crate::debug_control::target("project-back"))
                    // The chevron's empty space hangs into the margin: the word lines up with the title.
                    .ml(px(-4.))
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .hover(|s| s.text_color(theme::fg()))
                    .child(theme::icon("chevron-left", 11.).text_color(theme::muted()))
                    .child("Projects")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.leave_project();
                        this.infos = None;
                        cx.notify();
                    })),
            )
            .child(div().w_full().min_w_0().flex().child(title_el))
            // Duration and formats get their own line so a long title does not
            // squeeze them out when the storyboard actions are visible.
            .child(
                div()
                    .id("project-meta")
                    .w_full()
                    .min_w_0()
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .line_height(px(16.))
                    .max_h(px(16.))
                    .overflow_hidden()
                    .tooltip(theme::tooltip(meta.clone()))
                    .child(meta),
            );
        let header = div()
            .flex_none()
            .px(px(24.))
            .pt(px(12.))
            .pb(px(14.))
            .flex()
            .gap(px(16.));
        let header = if width < 650. {
            header.flex_col().gap(px(10.)).child(identity).child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(8.))
                    .child(steps)
                    .child(actions),
            )
        } else if width < 980. {
            // Give the project name and back link real room even with all actions visible.
            header
                .flex_col()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .child(identity)
                        .child(actions),
                )
                .child(div().w_full().flex().justify_center().child(steps))
        } else {
            // The equal side columns keep the steps centered when the window has room.
            header.items_center().child(identity).child(steps).child(
                div()
                    .flex_1()
                    .flex_basis(px(0.))
                    .flex()
                    .justify_end()
                    .child(actions),
            )
        };
        let body = match tab {
            ProjectTab::Storyboard => {
                project_body_scroll(self.storyboard_tab(&project, &info, window, cx))
                    .track_scroll(&self.storyboard_scroll)
                    .into_any_element()
            }
            ProjectTab::Result => self.result_tab(&info, window, cx),
        };
        let trim = (tab == ProjectTab::Storyboard)
            .then(|| self.reference_modal(&project, window, cx))
            .flatten();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .pt(px(4.))
            .child(header)
            .child(
                // The Result player measures from the fixed top of the page's viewport.
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        self.result
                            .probe
                            .watch(|p, b, _| p.body_top.set(f32::from(b.origin.y))),
                    )
                    .child(body),
            )
            .children(trim)
            .into_any_element()
    }

    fn storyboard_tab(
        &mut self,
        project: &motioon_model::Project,
        info: &ProjectInfo,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // While a video is made from the storyboard it stays as it is: a scene added or
        // changed now would be in the storyboard and not in the video, and the two would
        // disagree. Stopping the build makes it changeable again.
        let locked = self.building(cx).is_some();
        if locked && let Some(p) = self.project.as_mut() {
            p.text_mode = false;
            p.editing = None;
        }
        let Some(p) = self.project.as_ref() else {
            return div().into_any_element();
        };
        let text = project.storyboard.clone();
        let scenes = storyboard::scenes(&text);
        let facts = brief_facts(&text);
        let error = p.error.clone().map(|e| {
            div()
                .text_size(px(12.))
                .text_color(theme::danger_text())
                .child(e)
        });
        if p.text_mode {
            // The storyboard as its file: the scenes and their lengths beside it.
            let total: f64 = scenes
                .iter()
                .filter_map(|s| s.length.map(|l| l.as_secs_f64()))
                .sum();
            let list = div()
                .flex_none()
                .w(px(260.))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(12.))
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .child("Scenes"),
                )
                .children(scenes.iter().map(|s| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(12.))
                        .child(div().text_color(theme::fg2()).child(s.name.clone()))
                        .child(
                            div()
                                .font_family(theme::MONO)
                                .text_size(px(11.))
                                .text_color(theme::muted())
                                .child(
                                    s.length
                                        .map(|l| format!("{}s", trim_secs(l.as_secs_f64())))
                                        .unwrap_or_default(),
                                ),
                        )
                }))
                .child(div().h(px(1.)).bg(theme::border()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(12.))
                        .child(div().font_weight(FontWeight::MEDIUM).child("Total"))
                        .child(
                            div()
                                .font_family(theme::MONO)
                                .text_size(px(11.))
                                .child(format!("{}s", trim_secs(total))),
                        ),
                );
            let editor = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .rounded(px(12.))
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .overflow_hidden()
                .child(
                    div()
                        .h(px(40.))
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .border_b_1()
                        .border_color(theme::border())
                        .child(div().font_family(theme::MONO).text_size(px(11.5)).child(motioon_model::bundle::STORYBOARD_FILE))
                        .child(div().flex_1().text_size(px(11.5)).text_color(theme::muted()).child("The agent reads this file. Keep the ## lines; write the rest any way."))
                        .child(btn("project-text-save", "Save", Kind::Primary).h(px(26.)).on_click(cx.listener(|this, _, _, cx| {
                            this.save_text(cx);
                            cx.notify();
                        }))),
                )
                // A column, so the box takes the whole width (in a row it shrank to nothing).
                .child(div().h(px(520.)).p(px(6.)).flex().flex_col().children(p.text_input.as_ref().map(|input| text_box(input, cx))));
            return div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .children(error)
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(16.))
                        .child(list)
                        .child(editor),
                )
                .into_any_element();
        }
        // No storyboard yet: the brief, and the agent writes it.
        if scenes.is_empty() {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .children(error)
                .child(
                    panel()
                        .p(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(title("Brief"))
                        .child(note("What the video is for, who watches it, how long, how it ends. A line or two is enough: the agent asks the rest."))
                        .child(home_ui::boxed(self, "Video brief", "project-brief", (&p.brief, 13.), 72., cx))
                        .child(div().flex().items_center().gap(px(8.)).child(note("Formats")).child(self.format_toggles(project, cx)))
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(btn("project-write", "Write the storyboard", Kind::Primary).on_click(cx.listener(|this, _, _, cx| {
                                    this.write_with_ai(Vec::new(), cx);
                                    cx.notify();
                                })))
                                .child(btn("project-text", "Write it myself", Kind::Secondary).on_click(cx.listener(|this, _, window, cx| {
                                    this.open_text(false, window, cx);
                                    cx.notify();
                                }))),
                        ),
                )
                .child(self.media_row(project, cx))
                .child(self.references(project, cx))
                .into_any_element();
        }
        let open = p
            .open_scene
            .clone()
            .filter(|o| scenes.iter().any(|s| s.name == *o))
            .or_else(|| {
                // The scene being built, else the first.
                info.scenes
                    .iter()
                    .position(|s| s.look == Built::Building)
                    .and_then(|i| scenes.get(i))
                    .or(scenes.first())
                    .map(|s| s.name.clone())
            });
        let (ground, ink, family) = p
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .workspace()
            .map(|w| {
                let (g, _, f) = crate::home_data::brand_look(&w.workspace().design_system);
                (g, theme::ink_on(g), f)
            })
            .unwrap_or((theme::raised(), theme::fg(), None));
        let brief_col = self.brief_column(&facts, project, cx);
        let mut list = div().flex_1().min_w_0().flex().flex_col().gap(px(8.)).children(error).when(locked, |d| {
            d.child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(10.))
                    .bg(theme::accent_bg())
                    .text_size(px(12.))
                    .line_height(px(17.))
                    // It is being worked on, not shut: the spinner the bar shows while it is made.
                    .child(theme::spinner(13., theme::accent()))
                    .child(div().flex_1().min_w_0().text_color(theme::fg2()).child("The video is being made from this storyboard, so it can't be changed now. Stop to change it, or make another version after."))
                    .child(crate::home_ui::ghost_btn("storyboard-stop", "Stop").on_click(cx.listener(|this, _, _, cx| {
                        this.bar_stop(cx);
                        cx.notify();
                    }))),
            )
        });
        let tall = project
            .formats
            .iter()
            .find(|f| f.enabled)
            .is_none_or(|f| f.height >= f.width);
        for (i, scene) in scenes.iter().enumerate() {
            let look = info.scenes.get(i).map(|s| s.look).unwrap_or(Built::Written);
            let card = if open.as_deref() == Some(scene.name.as_str()) {
                self.scene_open(
                    i,
                    (scene, tall),
                    look,
                    (ground, ink, family.clone()),
                    window,
                    cx,
                )
            } else {
                self.scene_row(i, scene, look, (ground, ink, family.clone()), window, cx)
            };
            list = list.child(card);
        }
        list = list.when(!locked, |l| {
            l.child(
                div()
                    .id("project-add-scene")
                    .relative()
                    .child(crate::debug_control::target("project-add-scene"))
                    .h(px(40.))
                    .pl(px(12.))
                    .pr(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(12.))
                    .border_1()
                    .border_dashed()
                    .border_color(theme::control_border())
                    .text_size(px(12.))
                    .text_color(theme::muted())
                    .hover(|s| s.bg(theme::hover()))
                    .child(theme::icon("plus", 13.).text_color(theme::muted()))
                    .child("Add a scene")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.add_scene(cx);
                        cx.notify();
                    })),
            )
        });
        div()
            .flex()
            .items_start()
            .gap(px(16.))
            .child(brief_col)
            .child(list.when(!locked, |list| list.child(self.references(project, cx))))
            .into_any_element()
    }

    /// The scene `name` out of the storyboard, as one change of the project.
    pub(crate) fn take_out_scene(&mut self, name: &str, cx: &gpui::App) {
        // While a video is made from it, the storyboard stays as it is (see `storyboard_tab`).
        if self.building(cx).is_some() {
            return;
        }
        let Some(p) = self.project.as_mut() else {
            return;
        };
        let mut s = p.session.lock().unwrap_or_else(|e| e.into_inner());
        let Some(next) = storyboard::without_scene(&s.project().storyboard, name) else {
            return;
        };
        let commands = storyboard::replace_commands(s.project(), next);
        crate::home::run(
            &mut *s,
            format!("Remove scene {name}"),
            commands,
            &mut p.error,
        );
        drop(s);
        if p.open_scene.as_deref() == Some(name) {
            p.open_scene = None;
        }
        if p.editing.as_deref() == Some(name) {
            p.editing = None;
        }
    }

    /// A new scene at the end of the storyboard, opened to be written.
    fn add_scene(&mut self, cx: &gpui::App) {
        // While a video is made from it, the storyboard stays as it is (see `storyboard_tab`).
        if self.building(cx).is_some() {
            return;
        }
        let Some(p) = self.project.as_mut() else {
            return;
        };
        let mut s = p.session.lock().unwrap_or_else(|e| e.into_inner());
        let text = s.project().storyboard.clone();
        let n = storyboard::scenes(&text).len() + 1;
        let name = format!("Scene {n}");
        let next = format!("{}\n\n## {name} · 2s\n", text.trim_end());
        let commands = storyboard::replace_commands(s.project(), next);
        crate::home::run(&mut *s, "Add a scene", commands, &mut p.error);
        drop(s);
        p.open_scene = Some(name);
    }

    /// The brief as the agent reads it: a label over each value, the formats, the skill, the
    /// media chosen.
    fn brief_column(
        &mut self,
        facts: &BriefFacts,
        project: &motioon_model::Project,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locked = self.building(cx).is_some();
        let Some(p) = self.project.as_ref() else {
            return div().into_any_element();
        };
        let skills: Vec<(String, String)> = p
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .workspace()
            .map(|ws| {
                ws.workspace()
                    .skills
                    .iter()
                    .map(|s| {
                        (
                            s.id.clone(),
                            motioon_model::library::frontmatter(&s.text, "description")
                                .unwrap_or_default(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let followed = storyboard::skill(&project.storyboard);
        let field = |label: String, value: gpui::AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme::muted())
                        .child(label),
                )
                .child(value)
        };
        let text = |v: String| {
            div()
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(theme::fg2())
                .child(v)
                .into_any_element()
        };
        let mut col = div()
            .id("project-brief")
            .relative()
            .child(crate::debug_control::target("project-brief"))
            .flex_none()
            .w(px(260.))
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
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Brief"),
                    )
                    .when(!locked, |d| {
                        d.child(
                            home_ui::ghost_btn("brief-edit", "Edit").on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.open_text(true, window, cx);
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            );
        let goal = if facts.goal.is_empty() {
            facts.title.clone()
        } else {
            facts.goal.clone()
        };
        if !goal.is_empty() {
            col = col.child(field(
                "Goal".into(),
                text(crate::home_data::tight_seconds(&goal)),
            ));
        }
        for c in &facts.chips {
            let (label, value) = c
                .split_once(':')
                .map(|(l, v)| (l.trim().to_string(), v.trim().to_string()))
                .unwrap_or(("Note".into(), c.clone()));
            if label.eq_ignore_ascii_case("skill") {
                continue;
            }
            let label = if label.eq_ignore_ascii_case("audience") {
                "For".to_string()
            } else {
                label
            };
            col = col.child(field(label, text(crate::home_data::tight_seconds(&value))));
        }
        let formats = self.format_toggles(project, cx);
        col = col.child(field("Formats".into(), formats.into_any_element()));
        if !skills.is_empty() {
            let chip = |id: Option<String>,
                        label: String,
                        about: String,
                        on: bool,
                        cx: &mut Context<Self>| {
                let target = format!("brief-skill:{}", id.as_deref().unwrap_or("none"));
                div()
                    .id(SharedString::from(target.clone()))
                    .relative()
                    .child(crate::debug_control::target(target))
                    .h(px(22.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .text_size(px(11.5))
                    .when(on, |d| {
                        d.bg(theme::accent_bg())
                            .text_color(theme::accent_text())
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(!on, |d| {
                        d.text_color(theme::muted()).hover(|s| s.bg(theme::hover()))
                    })
                    .when(!about.is_empty(), |d| d.tooltip(theme::tooltip(about)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_skill(id.as_deref(), cx);
                        cx.notify();
                    }))
            };
            let mut row = div().flex().flex_wrap().gap(px(4.));
            for (id, about) in &skills {
                let on = followed.as_deref() == Some(id.as_str());
                row = row.child(chip(Some(id.clone()), id.clone(), about.clone(), on, cx));
            }
            row = row.child(chip(
                None,
                "none".into(),
                String::new(),
                followed.is_none(),
                cx,
            ));
            col = col.child(field("Skill".into(), row.into_any_element()));
        }
        // The media chosen, as small squares; + brings more in.
        let chosen: Vec<&motioon_model::Asset> = video_media(project)
            .filter(|a| p.media.as_ref().is_none_or(|ids| ids.contains(&a.id.0)))
            .collect();
        let media = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .children(chosen.into_iter().take(6).map(|a| {
                div()
                    .size(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(theme::card())
                    .id(SharedString::from(format!("brief-asset-{}", a.id)))
                    .tooltip(theme::tooltip(if a.name.is_empty() {
                        a.id.0.clone()
                    } else {
                        a.name.clone()
                    }))
                    .child(
                        theme::icon(crate::presentation::asset_icon(a.kind), 14.)
                            .text_color(theme::fg2()),
                    )
            }))
            .child(
                div()
                    .id("brief-media")
                    .relative()
                    .child(crate::debug_control::target("brief-media"))
                    .size(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_dashed()
                    .border_color(theme::control_border())
                    .hover(|s| s.bg(theme::hover()))
                    .tooltip(theme::tooltip("Add media…"))
                    .child(theme::icon("plus", 13.).text_color(theme::muted()))
                    .on_click(cx.listener(|this, _, _, cx| this.add_media(cx))),
            );
        col = col.child(field(
            "Media for this video".into(),
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(note("These files can be used in this video."))
                .child(media)
                .into_any_element(),
        ));
        col.child(
            div()
                .font_family(theme::MONO)
                .text_size(px(10.5))
                .text_color(theme::faint())
                .child(motioon_model::bundle::STORYBOARD_FILE),
        )
        .into_any_element()
    }

    /// The formats, each turned on and off.
    fn format_toggles(
        &self,
        project: &motioon_model::Project,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div().flex().flex_wrap().gap(px(4.)).children(
            motioon_model::productions::TARGETS
                .iter()
                .map(|&(id, label)| {
                    let preset = motioon_model::FormatPreset::find(id).expect("a preset");
                    let on = project
                        .formats
                        .iter()
                        .any(|f| f.enabled && preset.matches(f));
                    div()
                        .id(SharedString::from(format!("pfmt-{id}")))
                        .relative()
                        .child(crate::debug_control::target(format!("project-format:{id}")))
                        .h(px(22.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .font_family(theme::MONO)
                        .text_size(px(11.))
                        .when(on, |d| {
                            d.bg(theme::selected())
                                .text_color(theme::fg())
                                .border_1()
                                .border_color(theme::border())
                        })
                        .when(!on, |d| {
                            d.text_color(theme::muted())
                                .border_1()
                                .border_dashed()
                                .border_color(theme::control_border())
                        })
                        .tooltip(theme::tooltip(label))
                        .child(crate::home_ui::format_label(id))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_format(id, cx);
                            cx.notify();
                        }))
                }),
        )
    }

    /// The scene opened: its frame, its number and name, its length and priority, its fields.
    /// A click writes it.
    fn scene_open(
        &mut self,
        i: usize,
        (scene, tall): (&StoryScene, bool),
        look: Built,
        brand: (gpui::Rgba, gpui::Rgba, Option<String>),
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locked = self.building(cx).is_some();
        let Some(p) = self.project.as_ref() else {
            return div().into_any_element();
        };
        let editing = p.editing.as_deref() == Some(scene.name.as_str());
        let f = scene_fields(scene);
        let length = scene
            .length
            .map(|l| format!("{}s", trim_secs(l.as_secs_f64())))
            .unwrap_or_default();
        let (ground, ink, family) = brand;
        let words = crate::home_data::shown_words(&f.on_screen).unwrap_or_default();
        let (fw, fh) = if tall { (90., 160.) } else { (160., 90.) };
        // The frame: the brand's ground once built, a dashed outline before.
        let frame = div()
            .flex_none()
            .w(px(fw))
            .h(px(fh))
            .p(px(8.))
            .flex()
            .flex_col()
            .justify_end()
            .rounded(px(6.))
            .overflow_hidden()
            .when(look == Built::Written, |d| {
                d.border_1()
                    .border_dashed()
                    .border_color(theme::control_border())
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .text_color(theme::muted())
                            .child(words.clone()),
                    )
            })
            .when(look != Built::Written, |d| {
                d.bg(ground).text_color(ink).child(
                    div()
                        .when_some(family, |d, f| d.font_family(SharedString::from(f)))
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(10.))
                        .line_height(px(11.))
                        .child(words.clone()),
                )
            });
        let row = |label: &'static str, value: String| {
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .child(
                    div()
                        .flex_none()
                        .w(px(64.))
                        .text_size(px(11.5))
                        .line_height(px(18.))
                        .text_color(theme::muted())
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .text_color(theme::fg())
                        .child(value),
                )
        };
        let (name, body) = (scene.name.clone(), scene.body.clone());
        let mut fields_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(number(i, true))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(scene.name.clone()),
                    )
                    .when(!length.is_empty(), |d| {
                        d.child(
                            div()
                                .font_family(theme::MONO)
                                .text_size(px(11.5))
                                .text_color(theme::muted())
                                .child(length.clone()),
                        )
                    })
                    .child(div().flex_1())
                    .child(status(look, &f.priority))
                    .when(!locked, |d| {
                        d.child({
                            let (name, has_text) =
                                (scene.name.clone(), !scene.body.trim().is_empty());
                            // By its number: a name may have spaces, which a control line splits at.
                            let id = format!("scene-remove:{}", i + 1);
                            div()
                                .id(SharedString::from(id.clone()))
                                .relative()
                                .child(crate::debug_control::target(id))
                                .size(px(22.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .hover(|s| s.bg(theme::hover()))
                                .tooltip(theme::tooltip("Remove scene"))
                                .child(theme::icon("trash-2", 13.).text_color(theme::muted()))
                                // Not a click on the card (which opens its text to be changed).
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.remove_scene(name.clone(), has_text, window, cx);
                                    cx.notify();
                                }))
                        })
                    }),
            );
        if editing {
            fields_col = fields_col
                .child(
                    div()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            // A click outside keeps the scene's new text, as Enter does.
                            this.save_scene(cx);
                            cx.notify();
                        }))
                        .child(home_ui::boxed(
                            self,
                            "Scene text",
                            "scene-box",
                            // The size the scene's lines are shown at.
                            (&p.scene_input, 12.5),
                            96.,
                            cx,
                        )),
                )
                .child(note("Enter saves; ⇧↵ starts a new line."));
        } else {
            let has = !(f.purpose.is_empty()
                && f.visual.is_empty()
                && f.on_screen.is_empty()
                && f.audio.is_empty()
                && f.rest.is_empty());
            fields_col =
                fields_col
                    // Descriptions write seconds as the editor does; "On screen" is the video's own text.
                    .when(!f.purpose.is_empty(), |d| {
                        d.child(row("Purpose", crate::home_data::tight_seconds(&f.purpose)))
                    })
                    .when(!f.on_screen.is_empty(), |d| {
                        d.child(row("On screen", words.clone()))
                    })
                    .when(!f.visual.is_empty(), |d| {
                        d.child(row("Visual", crate::home_data::tight_seconds(&f.visual)))
                    })
                    .when(!f.audio.is_empty(), |d| {
                        d.child(row("Audio", crate::home_data::tight_seconds(&f.audio)))
                    })
                    .when(!f.rest.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.5))
                                .line_height(px(18.))
                                .text_color(theme::fg2())
                                .child(f.rest.clone()),
                        )
                    })
                    .when(!has, |d| {
                        d.child(div().text_size(px(12.5)).text_color(theme::muted()).child(
                            if locked {
                                "Nothing written yet"
                            } else {
                                "Nothing written yet: click to write it"
                            },
                        ))
                    });
        }
        let card = div()
            .id(SharedString::from(format!("scene-{i}")))
            .relative()
            .child(crate::debug_control::target(format!(
                "scene:{}",
                scene.name
            )))
            .p(px(14.))
            .flex()
            .items_start()
            .gap(px(16.))
            .rounded(px(12.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::accent())
            .when(!editing && !locked, |d| d.cursor_text())
            .child(frame)
            .child(fields_col);
        if editing || locked {
            card.into_any_element()
        } else {
            crate::home_ui::control(
                card,
                self,
                window,
                cx,
                (
                    "Storyboard",
                    format!("scene-{i}"),
                    format!("Edit scene: {name}"),
                    Some(true),
                ),
                move |this, window, cx| {
                    this.begin_scene(name.clone(), body.clone(), window, cx);
                    cx.notify();
                },
            )
            .into_any_element()
        }
    }

    /// A scene folded into a row: number, picture, name, length, its words, its state. A
    /// click opens it.
    fn scene_row(
        &mut self,
        i: usize,
        scene: &StoryScene,
        look: Built,
        brand: (gpui::Rgba, gpui::Rgba, Option<String>),
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let f = scene_fields(scene);
        let length = scene
            .length
            .map(|l| format!("{}s", trim_secs(l.as_secs_f64())))
            .unwrap_or_default();
        let words =
            crate::home_data::shown_words(&f.on_screen).unwrap_or_else(|| f.purpose.clone());
        let name = scene.name.clone();
        let row = scene_row(i, &scene.name, length, words, look, &f.priority, brand.0);
        crate::home_ui::control(
            row,
            self,
            window,
            cx,
            ("Storyboard", format!("scene-{i}"), scene.name.clone(), None),
            move |this, _, cx| {
                if let Some(p) = this.project.as_mut() {
                    p.open_scene = Some(name.clone());
                    p.editing = None;
                }
                cx.notify();
            },
        )
        .into_any_element()
    }

    /// Adds a visual reference from a URL or a picked file, through the MCP server's
    /// `add_visual_reference`; a failure shows on the screen. Nothing while a video is made.
    fn add_reference_source(
        &mut self,
        source: String,
        picked_file: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if source.trim().is_empty() || self.building(cx).is_some() {
            return;
        }
        let Some(p) = self.project.as_ref() else {
            return;
        };
        let session = p.session.clone();
        let path = p.path.clone();
        let task = cx.background_executor().spawn(async move {
            let id = {
                let s = session.lock().unwrap_or_else(|e| e.into_inner());
                let mut n = s.project().references.len() + 1;
                while s
                    .project()
                    .references
                    .iter()
                    .any(|r| r.id == format!("reference-{n}"))
                {
                    n += 1;
                }
                format!("reference-{n}")
            };
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            // No editor here: a server of its own for this one call.
            runtime.block_on(
                motioon_mcp::MotioonServer::shared(session).add_visual_reference(
                    id,
                    source,
                    picked_file,
                ),
            )
        });
        cx.spawn_in(window, async move |home, cx| {
            let result = task.await;
            let _ = home.update_in(cx, |this, window, cx| {
                if let Some(p) = this.project.as_mut().filter(|p| p.path == path) {
                    p.error = result.err();
                    if p.error.is_none()
                        && let Some(input) = &p.reference_input
                    {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn analyze_reference(&mut self, id: &str, cx: &mut Context<Self>) {
        self.send_chat(format!("Inspect reference '{id}' with inspect_reference. Write its useful visual guidance into the storyboard brief. Use timestamped evidence for motion observations, and keep the reference separate from the footage."), Vec::new(), cx);
        self.bar.sheet = crate::agent_bar::Sheet::Open;
        cx.notify();
    }

    pub(crate) fn reference_playing(&self) -> bool {
        self.project.as_ref().is_some_and(|p| {
            p.tab == ProjectTab::Storyboard
                && p.reference_range
                    .as_ref()
                    .is_some_and(|r| r.playing_since.is_some())
        })
    }

    /// The part of a video reference the agent looks at, chosen over the page: the video as
    /// large as the window lets it, the part between two handles on its time bar (dragged, or
    /// typed), played on a loop; saved, or saved and analyzed. Esc or a click beside it cancels.
    fn reference_modal(
        &self,
        project: &motioon_model::Project,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use gpui::{Bounds, MouseButton, Pixels, relative};
        use std::{cell::Cell, rc::Rc};
        let p = self.project.as_ref()?;
        let range = p.reference_range.as_ref()?;
        let reference = project.references.iter().find(|r| r.id == range.id)?;
        let asset = project.asset(&reference.asset)?;
        let duration = asset.duration.filter(|t| *t > Time::ZERO)?;
        let path = p.path.join(&asset.path);
        let name = if asset.name.is_empty() {
            reference.id.clone()
        } else {
            crate::home_ui::compact_filename(&asset.name)
        };
        let shown_w = (f32::from(window.viewport_size().width) - 160.).clamp(320., 760.);
        let shown_h = (shown_w * 9. / 16.)
            .min(f32::from(window.viewport_size().height) - 300.)
            .max(160.);
        let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Default::default();
        let values = range.values(cx);
        let valid =
            values.filter(|[from, to]| *from >= Time::ZERO && *from < *to && *to <= duration);
        let [from, to] = valid.unwrap_or([Time::ZERO, duration]);
        let fraction =
            move |at: Time| (at.as_secs_f64() / duration.as_secs_f64()).clamp(0., 1.) as f32;
        let seek = move |x: Pixels, b: Bounds<Pixels>| {
            let share = f64::from((x - b.origin.x) / b.size.width.max(px(1.))).clamp(0., 1.);
            Time::from_secs_f64(duration.as_secs_f64() * share)
        };
        let id = range.id.clone();
        let playing = range.playing_since.is_some();
        let at = range
            .playing_since
            .zip(valid)
            .map_or(range.at, |(since, [from, to])| {
                from + Time::from_secs_f64(
                    since.elapsed().as_secs_f64() % (to - from).as_secs_f64(),
                )
            });
        let seconds = at
            .min((duration - Time::from_secs_f64(0.001)).max(Time::ZERO))
            .as_secs_f64();
        if let Some(image) =
            self.thumbs
                .video_frame(path, (seconds * 12.).floor() / 12., (shown_h * 2.) as u32)
        {
            range.last_frame.replace(Some(image));
        }
        let image = range.last_frame.borrow().clone();
        let close = |this: &mut Home, cx: &mut Context<Home>| {
            if let Some(p) = this.project.as_mut() {
                p.reference_range = None;
            }
            cx.notify();
        };
        let home = cx.entity().downgrade();
        let close_on_dismiss = move |_: &mut Window, cx: &mut gpui::App| {
            let _ = home.update(cx, |this, cx| close(this, cx));
        };
        let label = format!("The part of {name} the agent looks at");
        // Saves the part (one undo step), then analyzes it when asked.
        let save = move |this: &mut Home, analyze: bool, cx: &mut Context<Home>| {
            let Some([from, to]) = valid else { return };
            let Some(p) = this.project.as_mut() else {
                return;
            };
            {
                let mut s = p.session.lock().unwrap_or_else(|e| e.into_inner());
                let mut references = s.project().references.clone();
                let Some(reference) = references.iter_mut().find(|r| r.id == id) else {
                    return;
                };
                if reference.from != from || reference.to.unwrap_or(duration) != to {
                    reference.from = from;
                    reference.to = Some(to);
                    let set = vec![Command::SetReferences { references }];
                    if !crate::home::run(&mut *s, "Set reference range", set, &mut p.error) {
                        cx.notify();
                        return;
                    }
                }
            }
            p.reference_range = None;
            if analyze {
                this.analyze_reference(&id, cx);
            }
            cx.notify();
        };
        let save_too = save.clone();
        let track = {
            let watch = bounds.clone();
            let pressed = bounds.clone();
            div()
                .id("reference-trim-track")
                .relative()
                .child(crate::debug_control::target("reference-trim-track"))
                .w_full()
                .h(px(28.))
                .rounded(px(6.))
                .bg(theme::card())
                .child(
                    gpui::canvas(move |b, _, _| watch.set(Some(b)), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(fraction(from)))
                        .w(relative(fraction(to) - fraction(from)))
                        .rounded(px(6.))
                        .bg(theme::accent_bg_strong())
                        .border_1()
                        .border_color(theme::accent()),
                )
                .children([from, to].map(|t| {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(fraction(t)))
                        .ml(px(-4.))
                        .w(px(8.))
                        .rounded(px(3.))
                        .bg(theme::accent())
                }))
                .child(
                    div()
                        .absolute()
                        .top(px(-3.))
                        .bottom(px(-3.))
                        .left(relative(fraction(at)))
                        .ml(px(-1.))
                        .w(px(2.))
                        .rounded_full()
                        .bg(theme::fg()),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                        if let Some((b, range)) = pressed.get().zip(
                            this.project
                                .as_mut()
                                .and_then(|p| p.reference_range.as_mut()),
                        ) {
                            let t = seek(ev.position.x, b);
                            // A handle within 12 px is taken; elsewhere the press only moves the playhead.
                            let distance = |time| {
                                (fraction(time) - fraction(t)).abs() * f32::from(b.size.width)
                            };
                            let distances = [distance(from), distance(to)];
                            let nearest = usize::from(distances[1] < distances[0]);
                            range.drag = Some((distances[nearest] <= 12.).then_some(nearest));
                            range.seek(t, duration, window, cx);
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }),
                )
        };
        let time_box = |label: &'static str, input: &Entity<InputState>| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(note(label))
                .child(
                    div()
                        .w(px(84.))
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(px(theme::RADIUS))
                        .bg(theme::card())
                        .border_1()
                        .border_color(theme::border())
                        .map(theme::num)
                        .child(crate::kit_field::input(input, 12.)),
                )
        };
        let held = bounds.clone();
        let panel = div()
            .id("reference-trim")
            // Tab stays among its boxes while it is open.
            .menu_trap("reference-trim", &self.reference_focus)
            .w(px(shown_w + 32.))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(14.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            // Held on the bar, a handle or the playhead follows the pointer over the whole panel.
            .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, window, cx| {
                if let Some((b, range)) = held.get().zip(this.project.as_mut().and_then(|p| p.reference_range.as_mut()))
                    && range.drag.is_some()
                {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        range.seek(seek(ev.position.x, b), duration, window, cx);
                    } else {
                        range.drag = None;
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| {
                if let Some(range) = this.project.as_mut().and_then(|p| p.reference_range.as_mut()) {
                    range.drag = None;
                }
            }))
            .child(div().flex().items_center().gap(px(12.))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                    .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).truncate().child(name))
                    .child(note("The part of the video the agent looks at")))
                .child(theme::icon_button("reference-trim-close", "x", "Cancel (Esc)", true).relative()
                    .on_click(cx.listener(move |this, _, _, cx| close(this, cx)))))
            .child(div().w(px(shown_w)).h(px(shown_h)).flex().items_center().justify_center().rounded(px(10.)).overflow_hidden().bg(gpui::black())
                .when_some(image, |d, image| d.child(gpui::img(image).max_w(px(shown_w)).h(px(shown_h)).object_fit(gpui::ObjectFit::Contain))))
            .child(div().flex().items_center().gap(px(10.))
                .child(theme::icon_button("play-reference-range", if playing { "pause-filled" } else { "play-filled" }, if playing { "Pause" } else { "Play the part" }, valid.is_some())
                    .relative()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(r) = this.project.as_mut().and_then(|p| p.reference_range.as_mut()) {
                            r.at = at;
                            r.playing_since = (!playing && valid.is_some()).then(std::time::Instant::now);
                        }
                        cx.notify();
                    })))
                .child(div().flex_1().min_w_0().child(track))
                .child(div().flex_none().font_family(theme::MONO).text_size(px(11.5)).text_color(theme::muted())
                    .child(format!("{} / {}", crate::presentation::clock(at.as_secs_f64()), crate::presentation::clock(duration.as_secs_f64())))))
            .child(div().flex().flex_wrap().items_center().gap(px(12.))
                .child(time_box("Start", &range.times[0]))
                .child(time_box("End", &range.times[1]))
                .child(div().flex_1())
                .child(crate::home_ui::btn("save-reference-range", "Save", crate::home_ui::Kind::Secondary)
                    .relative().child(crate::debug_control::target("save-reference-range"))
                    .when(valid.is_none(), |d| d.opacity(0.5))
                    .on_click(cx.listener(move |this, _, _, cx| save(this, false, cx))))
                .child(crate::home_ui::btn("analyze-reference-range", "Save and analyze", crate::home_ui::Kind::Primary)
                    .relative().child(crate::debug_control::target("analyze-reference-range"))
                    .when(valid.is_none(), |d| d.opacity(0.5))
                    .on_click(cx.listener(move |this, _, _, cx| save_too(this, true, cx)))))
            .when(values.is_some() && valid.is_none(), |d| d.child(div().text_size(px(11.5)).text_color(theme::danger_text())
                .child(format!("The part must start before it ends, within 0s – {duration} (nothing is saved until it does)"))));
        Some(crate::dialog::modal(
            true,
            label,
            &self.reference_dialog,
            window,
            cx,
            close_on_dismiss,
            |dialog| dialog.popup(gpui_kit::base::DialogPopup::new().child(panel)),
        ))
    }

    fn references(&self, project: &motioon_model::Project, cx: &mut Context<Self>) -> AnyElement {
        let Some(p) = self.project.as_ref() else {
            return div().into_any_element();
        };
        // A row per reference, as the media rows look: its still, its name and what part of it
        // counts, then what can be done with it.
        let sources = project
            .references
            .iter()
            .filter_map(|r| project.asset(&r.asset).map(|a| (r, a)))
            .map(|(r, a)| {
                let id = r.id.clone();
                let analyze = id.clone();
                let remove = id.clone();
                let duration = a
                    .duration
                    .filter(|t| a.kind == motioon_model::AssetKind::Video && *t > Time::ZERO);
                let name = if a.name.is_empty() {
                    r.id.clone()
                } else {
                    crate::home_ui::compact_filename(&a.name)
                };
                let path = p.path.join(&a.path);
                let still = if a.kind == motioon_model::AssetKind::Video {
                    self.thumbs.video_frame(path, r.from.as_secs_f64(), 80)
                } else {
                    self.thumbs.image(path, 80)
                };
                let detail = match duration {
                    Some(duration) => format!("Video · {} – {}", r.from, r.to.unwrap_or(duration)),
                    None => "Image".to_string(),
                };
                let trim = duration.map(|duration| {
                    let id = id.clone();
                    let (from, to) = (r.from, r.to.unwrap_or(duration));
                    theme::icon_button(
                        SharedString::from(format!("range-{id}")),
                        "scissors",
                        "Choose the part the agent looks at",
                        true,
                    )
                    .relative()
                    .child(crate::debug_control::target(format!("range-{id}")))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(p) = this.project.as_mut() {
                            window.focus(&this.reference_dialog, cx);
                            let times = [(from, "Start"), (to, "End")].map(|(time, label)| {
                                let input = cx.new(|cx| {
                                    InputState::new(window, cx)
                                        .placeholder(label)
                                        .default_value(time.to_string())
                                });
                                // Stops of the trim's trap: reached with Tab, their text is selected.
                                crate::focus::select_when_tabbed(&input, cx);
                                input
                            });
                            p.reference_range = Some(ReferenceRange {
                                id: id.clone(),
                                times,
                                at: from,
                                drag: None,
                                playing_since: None,
                                last_frame: Default::default(),
                            });
                        }
                        cx.notify();
                    }))
                });
                div()
                    .id(SharedString::from(format!("reference-{id}")))
                    .h(px(56.))
                    .pl(px(8.))
                    .pr(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(10.))
                    .bg(theme::card())
                    .child(
                        div()
                            .flex_none()
                            .w(px(72.))
                            .h(px(40.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .overflow_hidden()
                            .bg(gpui::black())
                            .when_some(still, |d, image| {
                                d.child(
                                    gpui::img(image)
                                        .w(px(72.))
                                        .h(px(40.))
                                        .object_fit(gpui::ObjectFit::Cover),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_size(px(12.5)).truncate().child(name))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme::muted())
                                    .font_family(theme::MONO)
                                    .child(detail),
                            ),
                    )
                    .child(
                        small_btn(format!("analyze-{id}"), "Analyze", false).on_click(
                            cx.listener(move |this, _, _, cx| this.analyze_reference(&analyze, cx)),
                        ),
                    )
                    .children(trim)
                    .child(
                        theme::icon_button(
                            SharedString::from(format!("remove-ref-{id}")),
                            "trash-2",
                            "Remove the reference",
                            true,
                        )
                        .relative()
                        .child(crate::debug_control::target(format!("remove-ref-{id}")))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(p) = this.project.as_mut() {
                                let mut s = p.session.lock().unwrap_or_else(|e| e.into_inner());
                                let references = s
                                    .project()
                                    .references
                                    .iter()
                                    .filter(|r| r.id != remove)
                                    .cloned()
                                    .collect();
                                crate::home::run(
                                    &mut *s,
                                    "Remove reference",
                                    vec![Command::SetReferences { references }],
                                    &mut p.error,
                                );
                            }
                            cx.notify();
                        })),
                    )
            })
            .collect::<Vec<_>>();
        let input = p.reference_input.clone();
        let field = input
            .as_ref()
            .map(|input| crate::kit_field::input(input, 12.).aria_label("Reference URL"));
        panel().p(px(16.)).flex().flex_col().gap(px(10.)).child(title("References"))
            .child(note("Images or videos that guide the look and motion. The agent reads them; they are not in the video."))
            .children(sources)
            .child(div().flex().items_center().gap(px(8.))
                .child(small_btn("reference-file", "Add file…", false).on_click(cx.listener(|_, _, window, cx| {
                    let rx = crate::system::pick_paths(cx, gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Add reference".into()) });
                    cx.spawn_in(window, async move |this, cx| {
                        if let Ok(Ok(Some(paths))) = rx.await && let Some(path) = paths.first() {
                            let _ = this.update_in(cx, |home, window, cx| home.add_reference_source(path.to_string_lossy().into_owned(), true, window, cx));
                        }
                    }).detach();
                })))
                .child(div().flex_1().min_w(px(140.)).h(px(28.)).px(px(8.)).flex().items_center().rounded(px(theme::RADIUS))
                    .bg(theme::card()).border_1().border_color(theme::border()).children(field))
                .child(small_btn("reference-url", "Add URL", false).on_click(cx.listener(move |this, _, window, cx| {
                    let url = input.as_ref().map(|input| input.read(cx).value().trim().to_owned()).unwrap_or_default();
                    this.add_reference_source(url, false, window, cx);
                }))))
            .into_any_element()
    }

    fn media_row(
        &mut self,
        project: &motioon_model::Project,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(p) = self.project.as_ref() else {
            return div().into_any_element();
        };
        let mut row = div().flex().flex_wrap().gap(px(8.));
        for a in video_media(project) {
            let chosen = p.media.as_ref().is_none_or(|ids| ids.contains(&a.id.0));
            let id = a.id.0.clone();
            row = row.child(
                div()
                    .id(SharedString::from(format!("media-{}", a.id)))
                    .relative()
                    .child(crate::debug_control::target(format!("media:{}", a.id)))
                    .h(px(26.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded_full()
                    .border_1()
                    .border_color(if chosen {
                        theme::accent()
                    } else {
                        theme::border()
                    })
                    .bg(if chosen {
                        theme::accent_bg()
                    } else {
                        theme::bg()
                    })
                    .text_size(px(theme::TEXT_XS))
                    .text_color(if chosen { theme::fg() } else { theme::muted() })
                    .child(
                        theme::icon(crate::presentation::asset_icon(a.kind), 12.)
                            .text_color(if chosen { theme::fg() } else { theme::muted() }),
                    )
                    .child(if a.name.is_empty() {
                        a.id.0.clone()
                    } else {
                        a.name.clone()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.building(cx).is_some() {
                            return;
                        }
                        if let Some(p) = this.project.as_mut() {
                            let all: Vec<String> = video_media(
                                p.session
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .project(),
                            )
                            .map(|a| a.id.0.clone())
                            .collect();
                            let media = p.media.get_or_insert(all);
                            if media.contains(&id) {
                                media.retain(|m| *m != id);
                            } else {
                                media.push(id.clone());
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        row = row.child(
            small_btn("project-add-media", "Add media…", false)
                .on_click(cx.listener(|this, _, _, cx| this.add_media(cx))),
        );
        // The workspace's media not in the project yet: a click brings one in, chosen.
        let shared: Vec<(std::path::PathBuf, String, String)> =
            motioon_model::workspace::find(&p.path)
                .and_then(|d| {
                    motioon_model::workspace::Workspace::load(&d)
                        .ok()
                        .map(|w| (d, w))
                })
                .map(|(d, w)| {
                    w.media
                        .iter()
                        .filter(|m| m.kind != motioon_model::AssetKind::Font)
                        .filter(|m| !project.assets.iter().any(|a| a.path.ends_with(&m.file)))
                        .map(|m| {
                            (
                                d.join(motioon_model::bundle::WORKSPACE_MEDIA_DIR)
                                    .join(&m.file),
                                m.file.clone(),
                                m.description.clone(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
        let mut from_ws = div().flex().flex_wrap().gap(px(8.));
        for (i, (path, file, desc)) in shared.iter().cloned().enumerate() {
            from_ws = from_ws.child(
                small_btn(format!("ws-media-use-{i}"), format!("+ {file}"), false)
                    .tooltip(theme::tooltip(if desc.is_empty() {
                        "Bring it into this project".to_string()
                    } else {
                        desc
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.import_media(std::slice::from_ref(&path));
                        cx.notify();
                    })),
            );
        }
        panel()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(title("Media for this video"))
            .child(note(
                "Add logos, footage, screen recordings and music to use in the finished video.",
            ))
            .child(row)
            .when(!shared.is_empty(), |d| {
                d.child(note("From the workspace")).child(from_ws)
            })
            .into_any_element()
    }
}

/// A scene of the storyboard, closed: its number, a swatch of the brand's `color` (dashed
/// while it is only written), its name and length, the words it shows and where it is at
/// (`look`, else its `priority`). The storyboard makes it a control that opens the scene.
pub(crate) fn scene_row(
    i: usize,
    name: &str,
    length: String,
    words: String,
    look: Built,
    priority: &str,
    color: gpui::Rgba,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(format!("scene-{i}")))
        .relative()
        .child(crate::debug_control::target(format!("scene:{name}")))
        .h(px(56.))
        .px(px(14.))
        .flex()
        .items_center()
        .gap(px(12.))
        .rounded(px(12.))
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
        .hover(|s| s.border_color(theme::control_border()))
        .child(number(i, false))
        .child(
            div()
                .flex_none()
                .w(px(22.))
                .h(px(40.))
                .rounded(px(4.))
                .when(look == Built::Written, |d| {
                    d.border_1()
                        .border_dashed()
                        .border_color(theme::control_border())
                })
                .when(look != Built::Written, |d| d.bg(color)),
        )
        .child(
            div()
                .flex_none()
                .w(px(112.))
                .truncate()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .child(name.to_string()),
        )
        .child(
            div()
                .flex_none()
                .w(px(28.))
                .font_family(theme::MONO)
                .text_size(px(11.))
                .text_color(theme::muted())
                .child(length),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.))
                .text_color(theme::fg2())
                .child(words),
        )
        .child(status(look, priority))
}

fn number(i: usize, open: bool) -> gpui::Div {
    div()
        .flex_none()
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .when(open, |d| {
            d.bg(theme::accent()).text_color(theme::on_accent())
        })
        .when(!open, |d| d.bg(theme::raised()).text_color(theme::fg2()))
        .child((i + 1).to_string())
}

/// What a scene is at: built, being built, next (while a video is made), else its priority.
fn status(look: Built, priority: &str) -> AnyElement {
    let text = |t: &str, c: gpui::Rgba| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(11.5))
            .text_color(c)
            .child(t.to_string())
            .into_any_element()
    };
    match look {
        Built::Done => text("Built", theme::success()),
        Built::Building => text("Building", theme::accent_text()),
        Built::Written if priority.is_empty() => div().into_any_element(),
        Built::Written => div()
            .flex_none()
            .px(px(6.))
            .rounded_full()
            .bg(theme::raised())
            .text_size(px(10.5))
            .line_height(px(16.))
            .text_color(theme::fg2())
            .child(crate::presentation::capitalize(priority))
            .into_any_element(),
    }
}

/// "2", "2.5" (seconds without trailing zeros).
fn trim_secs(s: f64) -> String {
    let t = format!("{s:.2}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The storyboard's text box: the editor's card around gpui-kit's code editor, which fills it
/// and scrolls inside.
fn text_box(input: &Entity<EditorState>, cx: &App) -> AnyElement {
    let focus_input = input.clone();
    let font = gpui_kit::component::ActiveTheme::theme(cx)
        .font_family
        .clone();
    div()
        .id("project-text-box")
        .relative()
        .child(crate::debug_control::target("project-text-box"))
        .flex_1()
        .min_h_0()
        .px(px(10.))
        .py(px(8.))
        .rounded(px(theme::RADIUS))
        .bg(theme::card())
        .border_1()
        .border_color(theme::border())
        .cursor_text()
        .on_click(move |_, window, cx| {
            window.focus(&gpui::Focusable::focus_handle(focus_input.read(cx), cx), cx)
        })
        .child(crate::kit_field::code(input, 13., font).aria_label("Storyboard text"))
        .into_any_element()
}

pub(crate) fn project_body_scroll(body: impl IntoElement) -> gpui::Stateful<gpui::Div> {
    div()
        .id("project-body")
        .size_full()
        .overflow_y_scroll()
        .px(px(24.))
        .pb(px(crate::agent_bar_view::BAR_ROOM))
        .child(body)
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
