//! The agent bar: one box at the bottom center of every screen of the start window, the only
//! place the person talks to the agent. What it says comes up in a sheet above the bar and
//! folds away again; the screen behind never moves. The bar talks to the open project's
//! assistant, or with no project open to the workspace's own. A chip says what the words are
//! about (the project, the scene at the playhead, the page); images go with a message
//! (pasted, dropped or picked); the agent, its model and its effort are chosen in its menu.
//! While the agent works, what is sent waits for the turn to end. Every conversation is kept
//! in the workspace (`conversations/`), and the whole of them can be read and searched.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui::{App, Context, Entity, prelude::*};
use motioon_agent::{AgentKind, ConfigSelect};
use motioon_model::Session;
use motioon_production::chat::{Entry, ProjectChat};

use crate::home::{Home, Screen, WsTab};
use crate::project_screen::ProjectTab;
use crate::running::{Asker, Talk, Waiting};

/// What is shown above the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sheet {
    /// Only the bar (and a one-line result, questions, suggestions).
    Folded,
    /// The current turn of the conversation over the screen.
    Open,
    /// Every conversation of the workspace, searchable.
    Whole,
}

/// Where images going with a message wait until it is sent, in the app's support folder
/// (made when the first one is kept there).
fn attachments_dir() -> Result<PathBuf, String> {
    motioon_model::bundle::app_support_dir()
        .map(|d| d.join("attachments"))
        .ok_or_else(|| "no home folder to keep it in".to_string())
}

/// Why a conversation could not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TalkError {
    /// The agent's adapter is not installed; the agent menu has an Install action.
    NotInstalled(AgentKind),
    Failed(String),
}

impl std::fmt::Display for TalkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TalkError::NotInstalled(kind) => write!(
                f,
                "{} is not installed: open the agent menu and choose Install",
                kind.label()
            ),
            TalkError::Failed(why) => f.write_str(why),
        }
    }
}

impl From<String> for TalkError {
    fn from(why: String) -> Self {
        TalkError::Failed(why)
    }
}

/// How the person's words begin when a chip says what they are about: a line the agent reads
/// and [`shown_words`] leaves out.
const ABOUT: &str = "(About ";

/// The person's words as the agent gets them, led by what they are `about` (the chip).
pub(crate) fn about_words(about: &str, words: &str) -> String {
    format!("{ABOUT}{about}.)\n{words}")
}

/// The person's words as they are shown: without the line that tells the agent what they are
/// about (the chip says it).
pub fn shown_words(t: &str) -> &str {
    match t.strip_prefix(ABOUT) {
        Some(rest) => rest.split_once('\n').map_or(t, |(_, words)| words),
        None => t,
    }
}

/// What an agent offers: its models, its efforts (the choice's id and the values), and the
/// names of what is chosen ("Sonnet 5.5", "Medium").
type Offers = (
    Vec<(String, String)>,
    Option<(String, Vec<(String, String)>)>,
    Option<(String, Option<String>)>,
);

/// How a chip of the bar starts: a workspace's initial (its brand color, ink, letter), an
/// icon, nothing, or the plus of a new video.
pub enum ChipLook {
    /// The workspace's color, ink and initial, or its logo on the logo's ground.
    Workspace(
        gpui::Rgba,
        gpui::Rgba,
        String,
        Option<(std::sync::Arc<gpui::RenderImage>, gpui::Rgba)>,
    ),
    Icon(&'static str),
    Plain,
    New,
}

/// A chip saying what the words are about.
pub struct Chip {
    pub look: ChipLook,
    pub label: String,
}

pub struct Bar {
    pub input: Entity<gpui_kit::component::input::TextareaState>,
    pub sheet: Sheet,
    /// How many lines of the conversation the person has seen.
    pub seen: usize,
    /// Images going with the next message.
    pub images: Vec<PathBuf>,
    /// The words make a new project ("New project").
    pub new_video: bool,
    pub menu: bool,
    /// The tops of the bar and of its agent button, measured: the agent menu opens above the
    /// whole bar, not over its field.
    pub tops: std::rc::Rc<std::cell::Cell<[Option<gpui::Pixels>; 2]>>,
    /// Earlier turns are shown in the sheet too.
    pub earlier: bool,
    /// The groups of tool calls the person opened or folded, by where they start.
    pub tool_groups: std::collections::HashSet<usize>,
    /// The line over the bar closed by the person: how long the conversation was then (a new
    /// line, after more is said, shows again).
    pub line_closed: Option<usize>,
    pub scroll: crate::chat_view::ChatScroll,
    pub find: Entity<gpui_kit::component::input::InputState>,
    /// Files are dragged over the window: how many of them are images.
    pub dropping: Option<usize>,
    /// Where a new conversation was asked for (a project's file, a workspace's folder): the
    /// one kept before is not gone on with there.
    pub fresh: std::collections::HashSet<PathBuf>,
    /// The agent whose adapter is being installed (Install in the agent menu).
    pub installing: Option<AgentKind>,
    /// The conversation kept for a place, shown before its agent is started: the place, when
    /// it was read, its lines.
    pub kept: Option<(PathBuf, std::time::Instant, Vec<Entry>)>,
}

impl Bar {
    pub fn new(window: &mut gpui::Window, cx: &mut Context<Home>) -> Bar {
        Bar {
            // As the editor's chat field: the words wrap and the field grows; ↵ sends, ⇧↵
            // starts a new line; pasted images go with the message (`bar_box`).
            input: cx.new(|cx| {
                gpui_kit::component::input::TextareaState::new(window, cx)
                    .placeholder("Describe a new video, or say what to change")
                    .auto_grow(1, 8)
                    .submit_on_enter(true)
            }),
            sheet: Sheet::Folded,
            seen: 0,
            images: Vec::new(),
            new_video: false,
            menu: false,
            tops: Default::default(),
            earlier: false,
            tool_groups: Default::default(),
            line_closed: None,
            scroll: Default::default(),
            find: cx.new(|cx| {
                gpui_kit::component::input::InputState::new(window, cx)
                    .placeholder("Find in the conversations")
            }),
            dropping: None,
            fresh: Default::default(),
            installing: None,
            kept: None,
        }
    }
}

type ReadySeen =
    std::sync::Mutex<std::collections::HashMap<&'static str, (std::time::Instant, bool)>>;

/// What [`agent_ready`] last found, and when.
fn ready_seen() -> &'static ReadySeen {
    static SEEN: std::sync::OnceLock<ReadySeen> = std::sync::OnceLock::new();
    SEEN.get_or_init(Default::default)
}

/// Asked again at once next time: an adapter was just installed.
pub fn forget_agent_ready() {
    if let Ok(mut m) = ready_seen().lock() {
        m.clear();
    }
}

/// Whether `kind`'s adapter is installed, asked at most every few seconds (the bar is drawn
/// many times a second).
pub fn agent_ready(kind: AgentKind) -> bool {
    let seen = ready_seen();
    let key = kind.id();
    if let Some((at, ready)) = seen.lock().ok().and_then(|m| m.get(key).copied())
        && at.elapsed() < std::time::Duration::from_secs(5)
    {
        return ready;
    }
    let ready = motioon_production::conversation::discover(kind).is_ok();
    if let Ok(mut m) = seen.lock() {
        m.insert(key, (std::time::Instant::now(), ready));
    }
    ready
}

pub fn send_to(chat: &mut ProjectChat, text: String, images: &[PathBuf]) {
    let names: Vec<String> = images
        .iter()
        .map(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .collect();
    chat.send_with_named(text, crate::chat_images::prompt_images(images), &names);
}

/// The conversations kept in a workspace, newest last.
pub fn conversations(workspace: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(workspace.join("conversations"))
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "json"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// What a conversation held in `held` (a project's file, or a workspace's folder) is kept
/// under: the project's file name, or "workspace".
fn held_name(held: &Path) -> String {
    if held
        .extension()
        .is_some_and(|e| e == motioon_model::bundle::PROJECT_EXTENSION)
    {
        held.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        "workspace".into()
    }
}

/// The workspace a conversation held in `held` is kept in: the folder itself when it is a
/// workspace (`workspace::find` looks only above a path).
fn workspace_of(held: &Path) -> Option<PathBuf> {
    if motioon_model::workspace::is_workspace(held) {
        Some(held.to_path_buf())
    } else {
        motioon_model::workspace::find(held)
    }
}

/// The conversation kept last for `held`, to go on with when the app is opened again.
pub(crate) fn last_conversation(held: &Path) -> Option<PathBuf> {
    let ws = workspace_of(held)?;
    let name = held_name(held);
    conversations(&ws)
        .into_iter()
        .rev()
        .find(|f| held_in(f) == name)
}

/// Where a conversation was held ("workspace", or a project's file name), from its file name.
fn held_in(file: &Path) -> String {
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    stem.split_once('-')
        .map(|(_, w)| w.to_string())
        .unwrap_or(stem)
}

/// "Today", "Yesterday", "3 days ago" for a file's time.
pub(crate) fn when(file: &Path) -> String {
    let Some(age) = std::fs::metadata(file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
    else {
        return String::new();
    };
    match age.as_secs() / 86_400 {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        d => format!("{d} days ago"),
    }
}

/// Where a conversation was held, to be read: "Workspace", or the project's name.
pub(crate) fn place_of(file: &Path) -> String {
    let held = held_in(file);
    if held == "workspace" {
        return "Workspace".into();
    }
    crate::presentation::capitalize(&held.replace('-', " "))
}

impl Home {
    /// Starts an agent conversation on `session`, with the bar's agent, model and effort, kept
    /// in the workspace's `conversations/` under `held` (the project, or the workspace).
    pub(crate) fn start_talk(
        &self,
        session: Arc<Mutex<Session>>,
        context: &str,
        held: &Path,
    ) -> Result<ProjectChat, TalkError> {
        let choice = crate::prefs::agent();
        let kind = choice.kind();
        let mut chat = ProjectChat::start(session, kind, context).map_err(|e| {
            // The app has an Install action; the adapter's terminal command is for CLI users.
            match e.downcast_ref::<motioon_agent::NotReady>() {
                Some(n) if matches!(n.missing, motioon_agent::Missing::NoAdapter { .. }) => {
                    TalkError::NotInstalled(kind)
                }
                _ => TalkError::Failed(format!("{e:#}")),
            }
        })?;
        // The conversation kept last goes on, unless a new one was asked for.
        let kept = (!self.bar.fresh.contains(held))
            .then(|| last_conversation(held))
            .flatten();
        if let Some(file) = kept {
            chat = chat
                .continuing(motioon_production::chat::read_log(&file))
                .with_log(file);
        } else if let Some(ws) = workspace_of(held) {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            chat = chat.with_log(
                ws.join("conversations")
                    .join(format!("{secs}-{}.json", held_name(held))),
            );
        }
        chat.set_model(crate::prefs::model_for(kind));
        if let Some(e) = &choice.effort {
            // The effort's id as the agent said it last, else as it is known to name it.
            let id = choice
                .efforts
                .get(kind.id())
                .map_or(kind.effort_option(), |(id, _)| id.as_str())
                .to_string();
            chat.set_option(&id, e);
        }
        Ok(chat)
    }

    /// Where the bar's conversation is held: the open project's file, or the workspace's folder.
    pub(crate) fn held(&self) -> Option<PathBuf> {
        match &self.project {
            Some(p) => Some(p.path.clone()),
            None => self.current().map(|e| e.path.clone()),
        }
    }

    fn production_entries(&self, cx: &App) -> Vec<Entry> {
        let Some(project) = self.project.as_ref() else {
            return Vec::new();
        };
        self.production_of(&project.path, cx)
            .map_or_else(Vec::new, |production| production.activity())
    }

    /// The lines of the bar's conversation: the agent's, or before it is started, those of
    /// the conversation kept last there (read again at most once a second).
    pub(crate) fn bar_entries(&mut self, cx: &App) -> Vec<Entry> {
        let production = self.production_entries(cx);
        if let Some(c) = self.talk(cx) {
            let mut entries = c.entries().to_vec();
            let boundary = self.project.as_ref().map_or(entries.len(), |p| {
                p.production_chat_boundary.min(entries.len())
            });
            entries.splice(boundary..boundary, production);
            return entries;
        }
        let Some(held) = self.held() else {
            return Vec::new();
        };
        if self.bar.fresh.contains(&held) {
            return Vec::new();
        }
        let stale = self
            .bar
            .kept
            .as_ref()
            .is_none_or(|(at, read, _)| *at != held || read.elapsed().as_secs() >= 1);
        if stale {
            let lines = last_conversation(&held)
                .map(|f| motioon_production::chat::read_log(&f))
                .unwrap_or_default();
            // Read back for another place: seen already, not news.
            if self.bar.kept.as_ref().is_none_or(|(at, _, _)| *at != held) {
                self.bar.seen = lines.len();
            }
            self.bar.kept = Some((held, std::time::Instant::now(), lines));
        }
        if production.is_empty() {
            self.bar
                .kept
                .as_ref()
                .map(|(_, _, l)| l.clone())
                .unwrap_or_default()
        } else {
            production
        }
    }

    /// Where the bar talks: the open project's conversation, or the workspace's assistant
    /// (while it is the shown workspace's, or drafting).
    pub(crate) fn talk_place(&self) -> Option<Talk> {
        if let Some(p) = &self.project {
            return Some(Talk::Project(p.path.clone()));
        }
        let dir = self.current().map(|e| e.path.clone());
        self.ws_chat
            .as_ref()
            .filter(|c| Some(&c.dir) == dir.as_ref() || self.screen == Screen::Drafting)
            .map(|c| Talk::Workspace(c.dir.clone()))
    }

    /// The conversation the bar talks to: the open project's, or the workspace's.
    pub(crate) fn talk<'a>(&self, cx: &'a App) -> Option<&'a ProjectChat> {
        let place = self.talk_place()?;
        self.running.read(cx).chat(&place)
    }

    /// Changes the conversation the bar talks to, if there is one.
    pub(crate) fn with_talk<R>(
        &self,
        cx: &mut App,
        change: impl FnOnce(&mut ProjectChat) -> R,
    ) -> Option<R> {
        let place = self.talk_place()?;
        self.running.update(cx, |r, cx| {
            let out = r.chat_mut(&place).map(change);
            cx.notify();
            out
        })
    }

    /// The production building the open project, while it builds.
    pub(crate) fn building(&self, cx: &App) -> Option<motioon_production::Production> {
        let p = self.project.as_ref()?;
        self.running
            .read(cx)
            .production(&p.path)
            .filter(|pr| !pr.finished())
    }

    /// The questions waiting where the bar talks: the open project's production's first, then
    /// the conversation's.
    pub(crate) fn bar_questions(&self, cx: &App) -> Vec<Waiting> {
        let production = self
            .project
            .as_ref()
            .map(|p| Asker::Production(p.path.clone()));
        let chat = self.talk_place().map(Asker::Chat);
        self.running
            .read(cx)
            .waiting(None)
            .into_iter()
            .filter(|w| Some(&w.asker) == production.as_ref() || Some(&w.asker) == chat.as_ref())
            .collect()
    }

    /// Answers a question of the agent, wherever it came from.
    pub(crate) fn answer(&mut self, asker: &Asker, id: u64, text: &str, cx: &mut App) {
        self.running
            .update(cx, |r, cx| r.answer(asker, id, text, cx));
    }

    /// The bar's words make a new video: after "New project", or in a workspace with none yet.
    pub(crate) fn makes_video(&self) -> bool {
        self.bar.new_video
            || (self.project.is_none()
                && self.screen == Screen::Workspace(WsTab::Projects)
                && self.current().is_some_and(|e| e.projects.is_empty()))
    }

    /// What the words are about: the chips shown, and the line the agent is told.
    pub(crate) fn bar_context(&self) -> (Vec<Chip>, Option<String>) {
        let chip = |look: ChipLook, label: String| Chip { look, label };
        if self.makes_video() {
            return (vec![chip(ChipLook::New, "New video".into())], None);
        }
        let ws = self.current().and_then(|e| e.workspace.as_ref());
        let ws_chip = || {
            ws.map(|w| {
                let (bg, ink) = crate::home_data::brand_mark(&w.design_system);
                let initial: String = w
                    .name
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().collect())
                    .unwrap_or_default();
                let logo = self.current().and_then(|e| {
                    let (file, ground) = crate::home_shell::logo_for_window(w)?;
                    Some((
                        self.thumbs.image(
                            e.path
                                .join(motioon_model::bundle::WORKSPACE_MEDIA_DIR)
                                .join(file),
                            64,
                        )?,
                        ground,
                    ))
                });
                chip(ChipLook::Workspace(bg, ink, initial, logo), w.name.clone())
            })
        };
        let ws_name = ws.map(|w| w.name.clone()).unwrap_or_default();
        if let Some(p) = &self.project {
            let name = p.name();
            let mut chips = vec![chip(ChipLook::Icon("film"), name.clone())];
            let about = match (p.tab, &self.preview) {
                (ProjectTab::Result, Some(v)) => {
                    // A scene lasts until the next one starts.
                    let scene = v
                        .project
                        .main_composition()
                        .and_then(|c| c.scenes.iter().rfind(|s| s.start.as_secs_f64() <= v.t))
                        .map(|s| s.name.clone());
                    let at = crate::presentation::clock(v.t);
                    if let Some(s) = &scene {
                        chips.push(chip(ChipLook::Plain, s.clone()));
                    }
                    chips.push(chip(ChipLook::Plain, at.clone()));
                    format!(
                        "the video of {name}{} at {at} in {}",
                        scene.map(|s| format!(", scene {s}")).unwrap_or_default(),
                        crate::home_ui::format_label(&v.format)
                    )
                }
                _ => match &p.editing {
                    Some(scene) => {
                        chips.push(chip(ChipLook::Plain, scene.clone()));
                        format!("the scene {scene} of the storyboard of {name}")
                    }
                    None => format!("the project {name}"),
                },
            };
            return (chips, Some(about));
        }
        let (chips, about) = match self.screen {
            Screen::Drafting => (
                vec![chip(ChipLook::Icon("brand-board"), "Brand board".into())],
                "the brand being drafted".to_string(),
            ),
            Screen::Workspace(WsTab::Design) => (
                vec![chip(ChipLook::Icon("tab-brand"), "Brand".into())],
                format!("{ws_name}'s design system"),
            ),
            Screen::Workspace(WsTab::Media) => (
                vec![chip(ChipLook::Icon("tab-media"), "Media".into())],
                format!("{ws_name}'s shared media"),
            ),
            Screen::Workspace(WsTab::Components) => (
                vec![chip(ChipLook::Icon("tab-components"), "Components".into())],
                format!("{ws_name}'s components"),
            ),
            Screen::Workspace(WsTab::Skills) => match &self.skills.open {
                Some(s) => (
                    vec![chip(ChipLook::Icon("tab-skills"), s.clone())],
                    format!("the skill {s}"),
                ),
                None => (
                    vec![chip(ChipLook::Icon("tab-skills"), "Skills".into())],
                    format!("{ws_name}'s skills"),
                ),
            },
            Screen::Workspace(WsTab::Library) => (
                vec![chip(ChipLook::Icon("tab-library"), "App library".into())],
                "the app library".to_string(),
            ),
            Screen::Workspace(WsTab::Integrations) => (
                vec![chip(
                    ChipLook::Icon("tab-integrations"),
                    "Integrations".into(),
                )],
                "motioon's integrations (list_integrations)".to_string(),
            ),
            Screen::Workspace(_) => (
                ws_chip().into_iter().collect(),
                format!("the workspace {ws_name}"),
            ),
            Screen::Welcome => (Vec::new(), String::new()),
        };
        (chips, Some(about).filter(|a| !a.is_empty()))
    }

    /// What is being built, for the bar's chip: "Problem · 2 of 5".
    pub(crate) fn working_label(&mut self, cx: &App) -> Option<String> {
        self.building(cx)?;
        // The scenes as they were read last (at most a second ago): the bar is drawn many
        // times a second.
        let open = self.project.as_ref().map(|p| p.path.clone());
        let infos = self.project_infos(cx);
        let scenes = infos
            .iter()
            .find(|i| Some(&i.path) == open.as_ref())
            .map(|i| i.scenes.clone())
            .unwrap_or_default();
        let built = scenes
            .iter()
            .filter(|s| s.look == crate::home_data::Built::Done)
            .count();
        let total = scenes.len().max(1);
        let scene = scenes
            .get(built)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "The video".into());
        Some(format!("{scene} · {} of {total}", (built + 1).min(total)))
    }

    /// Undoes what a turn of the conversation changed.
    pub(crate) fn undo_turn(&mut self, turn: usize, cx: &mut App) {
        if let Some(Err(e)) = self.with_talk(cx, |c| c.undo_turn(turn)) {
            self.error = Some(format!("Could not undo: {e}"));
        }
        self.infos = None;
    }

    /// The bar's words go: a new project, an answer to the question waiting, or a message.
    pub(crate) fn bar_send(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let text = self.bar.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.bar
            .input
            .update(cx, |i, cx| i.set_value("", window, cx));
        let images = std::mem::take(&mut self.bar.images);
        if self.makes_video() {
            self.bar.new_video = false;
            self.start_video(text, images, window, cx);
            self.bar.sheet = Sheet::Open;
            return;
        }
        if let Some(w) = self.bar_questions(cx).into_iter().next() {
            self.answer(&w.asker, w.question.id, &text, cx);
            return;
        }
        let text = match self.bar_context().1 {
            Some(about) => about_words(&about, &text),
            None => text,
        };
        if self.project.is_some() {
            self.send_chat(text, images, cx);
        } else {
            self.ws_send_with(text, images, cx);
        }
        self.bar.sheet = Sheet::Open;
        self.bar.earlier = false;
        self.bar.scroll.handle.scroll_to_bottom();
    }

    /// Sends a suggestion as if it were typed.
    pub(crate) fn bar_say(
        &mut self,
        text: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.bar
            .input
            .update(cx, |i, cx| i.set_value(text, window, cx));
        self.bar_send(window, cx);
    }

    /// Stops what the agent does: the build, or the turn.
    pub(crate) fn bar_stop(&mut self, cx: &App) {
        if let Some(pr) = self.building(cx) {
            pr.cancel();
        } else if let Some(c) = self.talk(cx) {
            c.cancel();
        }
    }

    /// Images picked with the + button.
    pub(crate) fn pick_images(&mut self, cx: &mut Context<Self>) {
        let rx = crate::system::pick_paths(
            cx,
            gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some("Attach".into()),
            },
        );
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |home, cx| {
                    home.attach(paths, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Files given to the bar: images go with the next message; footage, music and fonts go
    /// to the workspace's media.
    pub(crate) fn attach(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let (images, other): (Vec<PathBuf>, Vec<PathBuf>) = paths
            .into_iter()
            .partition(|p| crate::chat_images::is_attachable(p));
        for p in images {
            self.keep_image(attachments_dir().and_then(|dir| crate::chat_images::store(&p, &dir)));
        }
        if !other.is_empty() {
            self.add_media_files(&other, cx);
        }
    }

    /// An image kept for the next message, or the line saying why it is not.
    fn keep_image(&mut self, stored: Result<PathBuf, String>) {
        match stored {
            Ok(path) => self.bar.images.push(path),
            Err(e) => self.error = Some(format!("Not attached: {e}")),
        }
    }

    /// An image pasted into the bar: kept in the app's support folder until sent, as the
    /// editor keeps one (no larger than it is sent at).
    pub(crate) fn attach_bytes(&mut self, bytes: &[u8], ext: &str) {
        self.keep_image(
            attachments_dir()
                .and_then(|dir| crate::chat_images::store_bytes(bytes, "pasted", ext, &dir)),
        );
    }

    /// The frame of the result at the playhead, as an image going with the next message.
    pub(crate) fn attach_frame(&mut self) {
        let Some(v) = self.preview.as_ref() else {
            return;
        };
        let Some(image) = v.shown_image() else { return };
        let size = image.size(0);
        let (w, h) = (size.width.0 as u32, size.height.0 as u32);
        let mut rgba = image.as_bytes(0).map(|b| b.to_vec()).unwrap_or_default();
        for p in rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        let Some(img) = image::RgbaImage::from_raw(w, h, rgba) else {
            return;
        };
        let stem = format!(
            "frame-{}",
            crate::presentation::clock(v.t).replace(':', "m")
        );
        let mut png = std::io::Cursor::new(Vec::new());
        let stored = img
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| format!("the frame could not be kept: {e}"))
            .and_then(|()| attachments_dir())
            .and_then(|dir| crate::chat_images::store_bytes(png.get_ref(), &stem, "png", &dir));
        self.keep_image(stored);
    }

    /// Picks an agent for the conversations that start from now on (the ones going on are
    /// left: a new one starts with it).
    /// Installs `kind`'s adapter in the background, on the person's click only (Install in
    /// the agent menu): the same as the editor's Assistant, `motioon_agent::InstallPlan`.
    pub(crate) fn install_agent(&mut self, kind: AgentKind, cx: &mut Context<Self>) {
        if self.bar.installing.is_some() {
            return;
        }
        let Some(support) = motioon_model::bundle::app_support_dir() else {
            self.error = Some("Couldn't install: no home folder".into());
            return;
        };
        self.bar.installing = Some(kind);
        let plan = motioon_agent::InstallPlan::new(kind, &support);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { plan.run() })
                .await;
            this.update(cx, |this, cx| {
                this.bar.installing = None;
                forget_agent_ready();
                if let Err(e) = result {
                    this.error = Some(format!("Couldn't install {}: {e}", kind.label()));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn choose_agent(&mut self, kind: AgentKind, cx: &mut App) {
        if crate::prefs::agent().kind() == kind {
            return;
        }
        crate::prefs::choose_agent(kind);
        self.new_conversation(cx);
    }

    pub(crate) fn choose_option(&mut self, id: String, value: String, effort: bool, cx: &mut App) {
        if effort {
            crate::prefs::update_agent(|c| c.effort = Some(value.clone()));
        } else {
            crate::prefs::choose_model(crate::prefs::agent().kind(), &value);
        }
        self.with_talk(cx, |c| c.set_option(&id, &value));
    }

    /// The next message starts a new conversation.
    pub(crate) fn new_conversation(&mut self, cx: &mut App) {
        if let Some(held) = self.held() {
            self.bar.fresh.insert(held);
        }
        self.bar.kept = None;
        if let Some(p) = &self.project {
            let talk = Talk::Project(p.path.clone());
            self.running.update(cx, |r, cx| r.end_chat(&talk, cx));
        } else {
            self.end_ws_chat(cx);
        }
        self.bar.seen = 0;
        self.bar.sheet = Sheet::Folded;
    }

    /// What the agent offers now (or offered last time) for `kind`: models and efforts.
    pub(crate) fn offers(&mut self, cx: &App) -> Offers {
        let id = crate::prefs::agent().kind().id().to_string();
        let live: Vec<ConfigSelect> = self
            .talk(cx)
            .map(|c| c.options().to_vec())
            .unwrap_or_default();
        let live_model = live.iter().find(|o| o.id == motioon_agent::MODEL);
        let live_effort = live.iter().find(|o| o.is_effort());
        // What the agent offers now is kept for its menus before it is connected next time.
        let choice = crate::prefs::update_agent(|c| {
            if let Some(m) = live_model {
                c.models.insert(id.clone(), m.options.clone());
            }
            if let Some(e) = live_effort {
                c.efforts
                    .insert(id.clone(), (e.id.clone(), e.options.clone()));
            }
        });
        let current_model = live_model
            .map(|o| o.current.clone())
            .or_else(|| crate::prefs::model_for(choice.kind()));
        let current_effort = live_effort
            .map(|o| o.current.clone())
            .or_else(|| choice.effort.clone());
        let models = choice.models.get(&id).cloned().unwrap_or_default();
        let efforts = choice.efforts.get(&id).cloned();
        let label = |list: &[(String, String)], v: &Option<String>| {
            v.as_ref()
                .and_then(|v| list.iter().find(|(x, _)| x == v).map(|(_, n)| n.clone()))
        };
        // "Default (recommended)" reads as "Default"; an effort left at its default is not said.
        let model = label(&models, &current_model)
            .or(current_model)
            .map(|m| m.replace(" (recommended)", ""));
        let effort = efforts
            .as_ref()
            .and_then(|(_, l)| label(l, &current_effort))
            .filter(|e| e != "Default");
        (models, efforts, model.map(|m| (m, effort)))
    }
}

/// The bar's input events: Enter sends (a pasted image goes with the message: `bar_box`).
pub fn subscribe(
    home: &Home,
    window: &mut gpui::Window,
    cx: &mut Context<Home>,
) -> Vec<gpui::Subscription> {
    // Esc reaches the page (`player_keys`), which closes what is open over it.
    vec![cx.subscribe_in(
        &home.bar.input,
        window,
        |this: &mut Home, _, event: &gpui_kit::component::input::InputEvent, window, cx| {
            if crate::kit_field::sends(event) {
                this.bar_send(window, cx);
                cx.notify();
            }
        },
    )]
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_line_saying_what_words_are_about_is_not_shown() {
        let sent = super::about_words("Scene 2", "Make it shorter\nand brighter");
        // Kept in conversation logs as the agent got it.
        assert_eq!(sent, "(About Scene 2.)\nMake it shorter\nand brighter");
        assert_eq!(super::shown_words(&sent), "Make it shorter\nand brighter");
        assert_eq!(super::shown_words("Make it shorter"), "Make it shorter");
    }

    #[test]
    fn a_conversation_file_says_where_it_was_held() {
        assert_eq!(
            super::held_in(std::path::Path::new(
                "/w/conversations/1700000000-launch-teaser.json"
            )),
            "launch-teaser"
        );
        assert_eq!(
            super::held_in(std::path::Path::new(
                "/w/conversations/1700000000-workspace.json"
            )),
            "workspace"
        );
    }
}
