//! The start window, shown when the editor is started without a project. The person works
//! here and the agent builds; the editor is opened last, to fine-tune. Its screens:
//!
//! - **Welcome**, while the app knows no workspace (or a new one is made): a link to the
//!   brand, or only a name.
//! - **Drafting**: the agent drafts a new workspace's brand from its link.
//! - **A workspace**: a strip at the top (the workspace's menu, its pages as tabs, the
//!   questions waiting) and the chosen page; a project opens inside it on its storyboard
//!   (`project_screen.rs`) and its result (`result_view.rs`).
//!
//! On every screen but Welcome the agent bar (`agent_bar.rs`) floats at the bottom: the one
//! place the person talks to the agent.
//!
//! Opening the editor starts it again on the project (one project per process; its MCP
//! server serves that one).

use std::path::{Path, PathBuf};

use gpui::{AnyElement, App, Context, Entity, FocusHandle, Focusable, Window, div, prelude::*, px};
use motioon_model::workspace::{self, Workspace, WorkspaceInfo};

use crate::home_data::ProjectInfo;
use crate::theme;
use gpui_kit::component::input::{InputEvent, InputState};

/// A workspace on the list: where it is and what it holds (`None` when its folder is gone or
/// does not load).
pub(crate) struct Entry {
    pub(crate) path: PathBuf,
    pub(crate) workspace: Option<Workspace>,
    /// Why it does not load.
    pub(crate) error: Option<String>,
    pub(crate) projects: Vec<PathBuf>,
}

impl Entry {
    /// What it is called: its name, or its folder's when it does not load.
    pub(crate) fn name(&self) -> String {
        self.workspace
            .as_ref()
            .map(|w| w.name.clone())
            .unwrap_or_else(|| {
                self.path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Workspace".into())
            })
    }
}

/// What the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Welcome,
    /// The brand of a new workspace being drafted by its assistant.
    Drafting,
    Workspace(WsTab),
}

/// A page of a workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WsTab {
    Overview,
    Projects,
    Design,
    Media,
    Components,
    Skills,
    Library,
    /// The app's integrations (not the workspace's: the same page in every workspace).
    Integrations,
}

pub struct Home {
    pub(crate) focus: FocusHandle,
    announced_waiting: usize,
    announced_productions:
        std::collections::HashMap<PathBuf, (PathBuf, motioon_model::productions::Phase)>,
    pub(crate) reveal_focus: std::rc::Rc<std::cell::RefCell<Option<FocusHandle>>>,
    /// Gives the focus back to the page when what had it is no longer drawn.
    _focus_lost: gpui::Subscription,
    /// The containers of the Preview's format menu and of the reference trim, as traps.
    pub(crate) format_menu_focus: FocusHandle,
    pub(crate) reference_focus: FocusHandle,
    /// The reference trim's own focus, as a modal (`crate::dialog`).
    pub(crate) reference_dialog: FocusHandle,
    /// The focus handles of the menus' rows and containers (`crate::focus`).
    pub(crate) focus_items: crate::focus::FocusMap,
    pub(crate) control_focus: std::collections::HashMap<String, FocusHandle>,
    pub(crate) entries: Vec<Entry>,
    /// The workspace shown (an index in `entries`).
    pub(crate) selected: usize,
    pub(crate) screen: Screen,
    /// Welcome: the brand's link, or only its name.
    pub(crate) link: Entity<InputState>,
    pub(crate) name: Entity<InputState>,
    pub(crate) name_only: bool,
    /// The folder new workspaces go into.
    pub(crate) location: PathBuf,
    /// The formats a new video starts in.
    pub(crate) formats: Vec<&'static str>,
    /// The agent bar at the bottom of the screens.
    pub(crate) bar: crate::agent_bar::Bar,
    /// The popup of the top strip open (in its popover).
    pub(crate) popup: Option<crate::home_shell::Popup>,
    /// The project open, on its storyboard or its result.
    pub(crate) project: Option<crate::project_screen::ProjectScreen>,
    /// Views kept while another page is shown: unsent drafts and running work belong to
    /// their project, not to the currently selected tab.
    pub(crate) project_views:
        std::collections::HashMap<PathBuf, crate::project_screen::ProjectView>,
    /// Folders waiting for download cleanup before deletion; overlapping requests share it.
    pub(crate) pending_deletions: std::collections::HashSet<PathBuf>,
    /// The work running in this process: productions, downloads, the conversations and
    /// their questions (observed: this window is drawn again when it moves).
    pub(crate) running: Entity<crate::running::Running>,
    /// This window, which owns the work it starts (closing it stops that work).
    pub(crate) window_id: gpui::WindowId,
    /// The edit being watched on a project's result.
    pub(crate) preview: Option<crate::result_view::Preview>,
    pub(crate) error: Option<String>,
    /// The workspace shown, open for changes (with its undo history).
    pub(crate) session: Option<motioon_model::workspace::WorkspaceSession>,
    pub(crate) workspace_sessions:
        std::collections::HashMap<PathBuf, motioon_model::workspace::WorkspaceSession>,
    /// The projects of the workspace shown, read from disk now and then (not every frame).
    pub(crate) infos: Option<(std::time::Instant, PathBuf, Vec<ProjectInfo>)>,
    /// Pictures of media files, made in the background.
    pub(crate) thumbs: crate::thumbs::Thumbs,
    /// The window's width when it was last drawn: pages that deal cards into columns by hand
    /// (the Brand page) count their columns from it.
    pub(crate) window_w: f32,
    /// Words selected in the agent's conversation (as in the editor's chat).
    pub(crate) text_sel: crate::text_select::TextSel,
    /// The workspace's own assistant.
    pub(crate) ws_chat: Option<crate::home_assistant::WorkspaceChat>,
    pub(crate) projects: crate::home_screens::ProjectsPage,
    pub(crate) brand: crate::home_design::BrandPage,
    /// The Result page's own choices (the edit watched is `preview`).
    pub(crate) result: crate::result_view::ResultPage,
    /// The Components page (and the components played from the Library page).
    pub(crate) components: crate::home_library::ComponentsPage,
    pub(crate) skills: crate::home_library::SkillsPage,
    pub(crate) library: crate::home_library::LibraryPage,
    pub(crate) integrations: crate::home_integrations::IntegrationsPage,
    pub(crate) media: crate::home_media::MediaPage,
    pub(crate) storyboard_scroll: gpui::ScrollHandle,
    _subscriptions: Vec<gpui::Subscription>,
    /// Leaving the field being edited (a click elsewhere) keeps what was typed.
    pub(crate) edit_blur: Option<gpui::Subscription>,
}

/// Where workspaces go unless the person picks another folder.
fn default_location() -> PathBuf {
    motioon_model::bundle::home_dir()
        .unwrap_or_default()
        .join("motioon")
}

/// A document the start window's pages change: a project's session or a workspace's.
pub(crate) trait Edited {
    type Command;
    fn execute(&mut self, label: String, commands: Vec<Self::Command>) -> Result<(), String>;
}

impl Edited for motioon_model::Session {
    type Command = motioon_model::Command;
    fn execute(&mut self, label: String, commands: Vec<Self::Command>) -> Result<(), String> {
        motioon_model::Session::execute(self, label, commands).map_err(|e| e.to_string())
    }
}

impl Edited for workspace::WorkspaceSession {
    type Command = workspace::WorkspaceCommand;
    fn execute(&mut self, label: String, commands: Vec<Self::Command>) -> Result<(), String> {
        workspace::WorkspaceSession::execute(self, label, commands)
    }
}

/// The start window's one way to change a document: `commands` as one undo step named
/// `label`. A refusal is said in `message`, the line of the page the change was made on, in
/// the model's words as the editor's toast says it; a change that goes through takes an
/// earlier message of that line away, since what it said is behind. `false` when refused
/// (nothing changed then).
pub(crate) fn run<D: Edited>(
    doc: &mut D,
    label: impl Into<String>,
    commands: Vec<D::Command>,
    message: &mut Option<String>,
) -> bool {
    match doc.execute(label.into(), commands) {
        Ok(()) => {
            *message = None;
            true
        }
        Err(e) => {
            *message = Some(e);
            false
        }
    }
}

/// A path with the home folder written as `~`.
pub(crate) fn short(path: &Path) -> String {
    let home = motioon_model::bundle::home_dir();
    match home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// A path for a line that may be short of room: [`short`], and past `max` characters its
/// start and its last folders with "…" between (the end names the folder).
pub(crate) fn short_tail(path: &Path, max: usize) -> String {
    let full = short(path);
    if full.chars().count() <= max {
        return full;
    }
    let head = if full.starts_with('~') { "~" } else { "" };
    let mut tail: Vec<&str> = Vec::new();
    let mut len = head.len() + 2;
    for part in full.rsplit('/') {
        if !tail.is_empty() && len + part.len() + 1 > max {
            break;
        }
        len += part.len() + 1;
        tail.push(part);
    }
    tail.reverse();
    format!("{head}/…/{}", tail.join("/"))
}

/// Starts the app again in a new process with these arguments (`--show <project>`), and ends
/// this one: when the last window closes. Tests read what would have started
/// (`system::opened`).
pub fn relaunch_with(path: Option<&Path>, args: &[String], cx: &mut gpui::App) {
    if crate::system::opened(path, args) {
        return;
    }
    use std::os::unix::process::CommandExt;

    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    if let Some(p) = path {
        cmd.arg(p);
    }
    cmd.args(args);
    // The new editor outlives this one, and the terminal this one was started from: in a
    // group of its own, so ending the command that started us does not end it too, and with
    // its output in a log file, since that terminal may be gone.
    cmd.process_group(0).stdin(std::process::Stdio::null());
    if let Some(log) = log_file() {
        if let Ok(out) = log.try_clone() {
            cmd.stdout(out);
        }
        cmd.stderr(log);
    }
    if cmd.spawn().is_ok() {
        crate::shutdown::quit(cx);
    }
}

/// Opens a project or a made video's edit in an editor window of this process, at the
/// format and moment given. This window stays, and what it is making goes on: the agent
/// writes to disk and the editor takes in changes made outside it. Tests read what would
/// have opened, as the command line would say it (`system::opened`).
pub fn open_editor_here(path: &Path, at: crate::EditorAt, cx: &mut gpui::App) {
    if crate::system::opened(Some(path), &at.args()) {
        return;
    }
    crate::open_editor(cx, path.to_path_buf(), at);
}

pub fn start_window(cx: &gpui::App) -> Option<crate::root::Win<Home>> {
    crate::root::all::<Home>(cx).into_iter().next()
}

/// `editor.log` in the app's support folder, for an editor started by another one.
fn log_file() -> Option<std::fs::File> {
    let dir = motioon_model::bundle::app_support_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("editor.log"))
        .ok()
}

/// A name for a workspace from a link to its site: "https://www.acme.example/about" → "Acme".
fn name_from_link(link: &str) -> String {
    let host = link
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_start_matches("www.");
    let host = host.split(['/', '?', '#']).next().unwrap_or(host);
    let word = host.split('.').next().unwrap_or(host);
    if word.is_empty() {
        return "Workspace".into();
    }
    crate::presentation::capitalize(word)
}

/// A project name from what the video is: its first phrase, up to its first colon, comma,
/// dash or full stop ("A 15s launch teaser: the problem…" → "A 15s launch teaser"), at most
/// eight words, never ending on a word that leads into the rest ("A 15 s teaser for the beta
/// launch of our app" → "A 15 s teaser for the beta launch").
fn name_from_description(text: &str) -> String {
    const LEADING: &[&str] = &[
        "a", "an", "the", "for", "of", "to", "and", "or", "with", "in", "on", "at", "by", "about",
        "from", "that", "which", "its", "our", "your", "their",
    ];
    // A mark ends the phrase only when a space follows it: "1:1" and "15.5 s" stay whole.
    let mut text = format!("{} ", text.trim());
    for mark in [": ", ", ", "; ", ". ", "! ", "? ", " — ", " – ", " - "] {
        text = text.replace(mark, "\n");
    }
    let first = text.lines().find(|p| !p.trim().is_empty()).unwrap_or("");
    let mut words: Vec<&str> = first.split_whitespace().take(8).collect();
    while words.len() > 1
        && words
            .last()
            .is_some_and(|w| LEADING.contains(&w.to_lowercase().as_str()))
    {
        words.pop();
    }
    let name = words.join(" ");
    if name.is_empty() {
        return "Untitled video".into();
    }
    crate::presentation::capitalize(&name)
}

impl Home {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let mut home = Home {
            focus: focus.clone(),
            entries: Vec::new(),
            selected: 0,
            screen: Screen::Welcome,
            link: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("A site or a social page, like acme.example")
            }),
            name: cx.new(|cx| InputState::new(window, cx).placeholder("The brand's name")),
            name_only: false,
            location: default_location(),
            bar: crate::agent_bar::Bar::new(window, cx),
            popup: None,
            formats: vec!["9x16", "16x9"],
            project: None,
            project_views: Default::default(),
            pending_deletions: Default::default(),
            running: crate::running::handle(cx),
            window_id: window.window_handle().window_id(),
            preview: None,
            error: None,
            session: None,
            workspace_sessions: Default::default(),
            infos: None,
            thumbs: Default::default(),
            window_w: 1200.,
            text_sel: Default::default(),
            ws_chat: None,
            media: crate::home_media::MediaPage::new(window, cx),
            projects: Default::default(),
            brand: crate::home_design::BrandPage::new(window, cx),
            result: crate::result_view::ResultPage::new(),
            components: crate::home_library::ComponentsPage::new(cx),
            skills: Default::default(),
            library: Default::default(),
            integrations: Default::default(),
            announced_waiting: 0,
            announced_productions: Default::default(),
            reveal_focus: Default::default(),
            _focus_lost: crate::focus::return_when_lost(&focus, window, cx),
            format_menu_focus: cx.focus_handle(),
            reference_focus: cx.focus_handle(),
            reference_dialog: cx.focus_handle(),
            focus_items: Default::default(),
            control_focus: Default::default(),
            storyboard_scroll: Default::default(),
            _subscriptions: Vec::new(),
            edit_blur: None,
        };
        // Enter in a brand value's box keeps it (even empty: the value then says so); Esc is
        // the box's own (`home_design::inline_box`).
        let [submit_line, submit_area] =
            home.brand
                .edit_input
                .subscribe(window, cx, |this: &mut Home, event, _, cx| {
                    if crate::kit_field::sends(event) {
                        this.commit_edit(cx);
                        cx.notify();
                    }
                });
        // Enter in Welcome's box makes the workspace; Esc reaches the page (`player_keys`).
        let link = cx.subscribe_in(
            &home.link,
            window,
            |this: &mut Home, input, event: &InputEvent, window, cx| {
                if crate::kit_field::submits(event, &input.read(cx).value()) {
                    this.create_from_link(window, cx);
                }
                // Its button follows what is typed (off while the box is empty).
                cx.notify();
            },
        );
        let name = cx.subscribe_in(
            &home.name,
            window,
            |this: &mut Home, input, event: &InputEvent, window, cx| {
                if crate::kit_field::submits(event, &input.read(cx).value()) {
                    this.create_from_name(window, cx);
                }
                // Its button follows what is typed (off while the box is empty).
                cx.notify();
            },
        );
        home._subscriptions = vec![submit_line, submit_area, link, name];
        home._subscriptions
            .extend(crate::agent_bar::subscribe(&home, window, cx));
        // gpui-kit's boxes, reached with Tab: their text selected, so typing replaces it.
        for input in [&home.media.find, &home.link, &home.name, &home.bar.find] {
            crate::focus::select_when_tabbed(input, cx);
        }
        crate::focus::select_area_when_tabbed(&home.bar.input, cx);
        crate::focus::select_area_when_tabbed(&home.brand.guidelines, cx);
        // What runs in this process (productions, downloads, the conversations): drawn again
        // when it moves.
        let running = cx.observe(&home.running, |_, _, cx| cx.notify());
        home._subscriptions.push(running);
        // A control Tab brings the focus to is scrolled into view (`home_ui::control`).
        let tabbed = cx.observe_keystrokes(|this: &mut Home, event, window, cx| {
            if event.keystroke.key == "tab" {
                *this.reveal_focus.borrow_mut() = window.focused(cx);
                cx.notify();
            }
        });
        home._subscriptions.push(tabbed);
        // The preview and the component playing, pictures being made, and the documents shown
        // changed on disk: none of them says when it moves, so they are looked at often
        // enough to play the preview smoothly.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(33))
                    .await;
                let alive = this.update(cx, |home, cx| {
                    let moving = home.video_busy() || home.thumbs.busy();
                    let workspace_changed = home.follow_workspace_assistant();
                    if home.poll_project(cx) || moving || workspace_changed {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        home.reload();
        // The workspace opened last opens again, on its projects: the last that still loads.
        if !home.entries.is_empty() {
            let i = home
                .entries
                .iter()
                .position(|e| e.workspace.is_some())
                .unwrap_or(0);
            home.open_workspace(i, WsTab::Projects);
        }
        home
    }

    /// Reads the list of workspaces and what each holds again.
    pub(crate) fn reload(&mut self) {
        // The list is in the order workspaces were opened: the one shown is found again by its path.
        let shown = self.entries.get(self.selected).map(|e| e.path.clone());
        let known = workspace::known().unwrap_or_else(|e| {
            self.error = Some(format!("Could not read the list of workspaces: {e}"));
            Vec::new()
        });
        self.entries = known
            .into_iter()
            .filter(|k| {
                // A folder deleted (where its parent still is) is taken off the list; one on a
                // disk not there now stays, to be found again when it is back.
                let deleted = !k.path.exists() && k.path.parent().is_some_and(Path::exists);
                if deleted {
                    workspace::forget(&k.path);
                }
                !deleted
            })
            .map(|k| {
                let (workspace, error) = match Workspace::load(&k.path) {
                    Ok(w) => (Some(w), None),
                    Err(e) if !k.path.exists() => {
                        (None, Some(format!("its folder is not there ({e})")))
                    }
                    Err(e) => (None, Some(e)),
                };
                Entry {
                    workspace,
                    error,
                    projects: workspace::projects(&k.path),
                    path: k.path,
                }
            })
            .collect();
        self.selected = shown
            .and_then(|p| self.entries.iter().position(|e| e.path == p))
            .unwrap_or(self.selected)
            .min(self.entries.len().saturating_sub(1));
        self.infos = None;
    }

    /// The workspace shown.
    pub(crate) fn current(&self) -> Option<&Entry> {
        self.entries.get(self.selected)
    }

    /// Opens a project's screen inside its workspace (the start screen opened on it, as after
    /// its editor was closed).
    pub(crate) fn show_project(
        &mut self,
        project: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dir) = workspace::find(project) {
            workspace::remember(&dir);
            self.reload();
            if let Some(i) = self.entry_index(&dir) {
                self.open_workspace(i, WsTab::Projects);
            }
        }
        self.open_screen(project, window, cx);
    }

    /// The listed workspace at `dir`, however the path is spelled.
    fn entry_index(&self, dir: &Path) -> Option<usize> {
        let dir = crate::running::canonical(dir);
        self.entries
            .iter()
            .position(|e| crate::running::canonical(&e.path) == dir)
    }

    pub(crate) fn open_workspace(&mut self, index: usize, tab: WsTab) {
        self.leave_project();
        if index != self.selected {
            self.retain_workspace_session();
            self.infos = None;
        }
        self.selected = index;
        self.brand.edit = None;
        self.popup = None;
        self.bar.new_video = false;
        self.screen = Screen::Workspace(tab);
        if let Some(e) = self.entries.get(index) {
            workspace::remember(&e.path);
        }
    }

    /// The projects of the workspace shown, read again at most once a second.
    pub(crate) fn project_infos(&mut self, cx: &App) -> Vec<ProjectInfo> {
        let Some(entry) = self.entries.get(self.selected) else {
            return Vec::new();
        };
        let fresh = self.infos.as_ref().is_some_and(|(at, path, _)| {
            *path == entry.path && at.elapsed() < std::time::Duration::from_secs(1)
        });
        if !fresh {
            let projects = workspace::projects(&entry.path);
            let running = self.running.read(cx);
            let infos = projects
                .iter()
                .map(|p| ProjectInfo::read(p, running.production(p).as_ref()))
                .collect();
            self.infos = Some((std::time::Instant::now(), entry.path.clone(), infos));
        }
        self.infos
            .as_ref()
            .map(|(_, _, i)| i.clone())
            .unwrap_or_default()
    }

    /// Makes a workspace folder and shows it.
    fn make_workspace(&mut self, info: WorkspaceInfo) -> bool {
        let dir = self
            .location
            .join(format!("{}.{}", info.name, workspace::EXTENSION));
        match std::fs::create_dir_all(&self.location)
            .map_err(|e| e.to_string())
            .and_then(|_| workspace::create(&dir, info))
        {
            Ok(dir) => {
                workspace::remember(&dir);
                self.error = None;
                self.reload();
                if let Some(i) = self.entry_index(&dir) {
                    self.open_workspace(i, WsTab::Overview);
                }
                true
            }
            Err(e) => {
                self.error = Some(format!("Could not make the workspace: {e}"));
                false
            }
        }
    }

    /// "Draft the brand": a workspace named after the site, with the link to read it from.
    pub(crate) fn create_from_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.read(cx).value().trim().to_string();
        if link.is_empty() {
            self.error = Some("Paste a link to the brand's site or a social page".into());
            return;
        }
        let info = WorkspaceInfo {
            name: name_from_link(&link),
            links: vec![link.clone()],
            ..Default::default()
        };
        if self.make_workspace(info) {
            self.link.update(cx, |i, cx| i.set_value("", window, cx));
            self.draft_brand(link, cx);
        }
    }

    /// "Start with only a name".
    pub(crate) fn create_from_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.error = Some("Give the workspace a name".into());
            return;
        }
        if self.make_workspace(WorkspaceInfo {
            name,
            ..Default::default()
        }) {
            self.name.update(cx, |i, cx| i.set_value("", window, cx));
            self.name_only = false;
        }
    }

    /// A new video described in a line: a project in the shown workspace, in the chosen
    /// formats, opened on its storyboard while the agent writes it from the description (and
    /// the images given with it).
    pub(crate) fn start_video(
        &mut self,
        text: String,
        images: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim().to_string();
        if text.is_empty() {
            self.error = Some("Describe the video in a line or two".into());
            return;
        }
        let ws = self.selected;
        let Some(entry) = self.entries.get(ws) else {
            return;
        };
        let formats: Vec<String> = self.formats.iter().map(|f| f.to_string()).collect();
        // A second video with the same first words gets a number.
        let name =
            motioon_model::naming::unique_id_joined(&name_from_description(&text), " ", |name| {
                workspace::project_bundle(&entry.path, name).exists()
            });
        match workspace::create_project(&entry.path, &name, &formats, 15.0, "") {
            Ok(path) => {
                self.error = None;
                // The list is ordered by when each was opened: read again it may have moved,
                // and `reload` finds the one shown again by its folder.
                self.reload();
                self.open_workspace(self.selected, WsTab::Projects);
                self.open_screen(&path, window, cx);
                if let Some(p) = self.project.as_ref() {
                    p.brief.update(cx, |i, cx| i.set_value(text, window, cx));
                }
                self.write_with_ai(images, cx);
            }
            Err(e) => self.error = Some(format!("Could not make the project: {e}")),
        }
    }

    /// Opens a project in the editor (a process of its own).
    pub(crate) fn open_project(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(dir) = workspace::find(path) {
            workspace::remember(&dir);
        }
        open_editor_here(path, crate::EditorAt::default(), cx);
    }

    /// "Open a folder": a workspace folder is added to the list, a project is opened.
    pub(crate) fn open_other(&mut self, cx: &mut Context<Self>) {
        let rx = crate::system::pick_paths(
            cx,
            gpui::PathPromptOptions {
                files: true,
                directories: true,
                multiple: false,
                prompt: Some("Open".into()),
            },
        );
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |home, cx| {
                    if workspace::is_workspace(&path) {
                        workspace::remember(&path);
                        home.reload();
                        if let Some(i) = home.entry_index(&path) {
                            home.open_workspace(i, WsTab::Overview);
                        }
                    } else if path.extension().is_some_and(|e| {
                        e == motioon_model::bundle::PROJECT_EXTENSION || e == "json"
                    }) {
                        home.open_project(&path, cx);
                    } else {
                        home.error =
                            Some(format!("{} is not a workspace or a project", short(&path)));
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn choose_location(&mut self, cx: &mut Context<Self>) {
        let rx = crate::system::pick_paths(
            cx,
            gpui::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Put Workspaces Here".into()),
            },
        );
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(folder) = paths.into_iter().next()
            {
                let _ = this.update(cx, |home, cx| {
                    home.location = folder;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn announce_status(&mut self, window: &Window, cx: &App) {
        use motioon_model::productions::Phase;
        let waiting = self.all_waiting(cx).len();
        if waiting > self.announced_waiting {
            crate::accessibility::announce(window, "The assistant is waiting for your answer");
        }
        self.announced_waiting = waiting;
        let running = self.running.read(cx);
        for (path, production) in running.productions() {
            let phase = production.record().phase;
            let current = (production.dir.clone(), phase);
            if self.announced_productions.get(path) != Some(&current) {
                match phase {
                    Phase::Done => {
                        crate::accessibility::announce(window, "Video production completed")
                    }
                    Phase::Failed => {
                        crate::accessibility::announce(window, "Video production stopped")
                    }
                    _ => {}
                }
                self.announced_productions.insert(path.clone(), current);
            }
        }
        self.announced_productions
            .retain(|path, _| running.production(path).is_some());
    }
}

impl Focusable for Home {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window_w = f32::from(window.viewport_size().width);
        self.restore_project_focus(window, cx);
        self.announce_status(window, cx);
        // A modal closed (by its x, Save, Esc or a press beside it) gives the keys back to the
        // window, from inside it as from a control of it.
        let trimming = self.project.as_ref().is_some_and(|p| {
            p.reference_range.is_some() && p.tab == crate::project_screen::ProjectTab::Storyboard
        });
        let playing_large = self.playing_large();
        let media_open = self.media.open.is_some()
            && self.project.is_none()
            && self.screen == Screen::Workspace(WsTab::Media);
        let closed = [
            (trimming, &self.reference_dialog),
            (playing_large, &self.components.dialog),
            (media_open, &self.media.dialog),
        ];
        if closed
            .iter()
            .any(|(open, dialog)| !open && dialog.contains_focused(window, cx))
        {
            window.focus(&self.focus, cx);
        }
        if self.popup == Some(crate::home_shell::Popup::Waiting) && self.all_waiting(cx).is_empty()
        {
            self.popup = None;
            window.focus(&self.focus, cx);
        }
        if self.brand.edit.is_none() && self.brand.edit_input.is_focused(window, cx) {
            // Enter and Escape end typing; subsequent shortcuts belong to the workspace.
            window.focus(&self.focus, cx);
        }
        // The Integrations page is the app's: it shows with no workspace too.
        if self.entries.is_empty()
            && !matches!(
                self.screen,
                Screen::Welcome | Screen::Workspace(WsTab::Integrations)
            )
        {
            self.screen = Screen::Welcome;
        }
        let body: AnyElement = match self.screen {
            Screen::Welcome => self.welcome(cx),
            Screen::Drafting => {
                let page = self.drafting(cx);
                self.with_bar(page, window, cx)
            }
            // No workspace yet: the page alone, with a way back.
            Screen::Workspace(WsTab::Integrations) if self.entries.is_empty() => {
                self.integrations_tab(window, cx)
            }
            // A workspace that does not load: why, and the ways on; no agent to talk to.
            Screen::Workspace(tab)
                if tab != WsTab::Integrations
                    && self.project.is_none()
                    && self.current().is_some_and(|e| e.workspace.is_none()) =>
            {
                let main = self.unloaded_page(cx);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(self.top_strip(window, cx))
                    .child(div().flex_1().min_h_0().child(main))
                    .into_any_element()
            }
            Screen::Workspace(tab) => {
                let main = if self.project.is_some() {
                    self.project_view(window, cx)
                } else {
                    match tab {
                        WsTab::Overview => self.overview_tab(cx),
                        WsTab::Projects => self.projects_tab(window, cx),
                        WsTab::Design => self.design_tab(window, cx),
                        WsTab::Media => self.media_tab(window, cx),
                        WsTab::Components => self.components_tab(window, cx),
                        WsTab::Skills => self.skills_tab(window, cx),
                        WsTab::Library => self.library_tab(window, cx),
                        WsTab::Integrations => self.integrations_tab(window, cx),
                    }
                };
                let page = div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(self.top_strip(window, cx))
                    .child(div().flex_1().min_h_0().child(main))
                    .into_any_element();
                // Integrations reached from a workspace that does not load: no agent there.
                if tab == WsTab::Integrations
                    && self.current().is_some_and(|e| e.workspace.is_none())
                {
                    page
                } else {
                    self.with_bar(page, window, cx)
                }
            }
        };
        div()
            .relative()
            .size_full()
            .bg(theme::bg())
            .text_color(theme::fg())
            .text_size(px(12.5))
            .track_focus(&self.focus)
            // Any press clears the words selected in the conversation; a press on its words
            // starts a new selection right after (bubble phase).
            .capture_any_mouse_down(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                this.text_sel.clear();
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let m = event.keystroke.modifiers;
                let key = event.keystroke.key.as_str();
                // ↑ and ↓ into an open menu (its rows take them from there; Tab is gpui-kit's).
                // (macOS sends the arrows with the function flag.)
                if matches!(key, "up" | "down")
                    && !(m.platform || m.control || m.alt || m.shift)
                    && crate::focus::into_menu(&this.focus, key == "up", window, cx)
                {
                    *this.reveal_focus.borrow_mut() = window.focused(cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(Self::copy_keys))
            .on_key_down(cx.listener(Self::player_keys))
            .on_action(
                cx.listener(|_, _: &crate::commands::CloseWindow, window, cx| {
                    crate::shutdown::close(window, cx)
                }),
            )
            .key_context("Home")
            .map(|root| crate::commands::listen_home(root, cx))
            .child(body)
            .child(crate::theme::tooltip_events())
            .when(crate::shutdown::closing(window), |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(58.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .relative()
                                .child(crate::debug_control::target("window-close-pending"))
                                .px(px(16.))
                                .py(px(9.))
                                .rounded(px(8.))
                                .bg(theme::surface())
                                .border_1()
                                .border_color(theme::border())
                                .text_color(theme::muted())
                                .child("Stopping background work before closing…"),
                        ),
                )
            })
            .when(!self.pending_deletions.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(58.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .relative()
                                .child(crate::debug_control::target("home-delete-pending"))
                                .px(px(16.))
                                .py(px(9.))
                                .rounded(px(8.))
                                .bg(theme::surface())
                                .border_1()
                                .border_color(theme::border())
                                .text_color(theme::muted())
                                .child("Stopping downloads before deletion…"),
                        ),
                )
            })
    }
}

impl Home {
    /// Whether the window's own commands (⌘Z, ⌘C) have the keys: no text field has them. A
    /// button or a card that was pressed keeps the focus (as a Tab stop does) and lets them
    /// through; a field's ⌘Z is its own.
    pub(crate) fn window_keys_free(&self, window: &Window, cx: &App) -> bool {
        window.focused(cx).is_none_or(|f| f == self.focus)
            || !window.context_stack().iter().any(|c| c.contains("Input"))
    }

    /// ⌘C copies the words selected in the conversation, while no field has the keyboard.
    fn copy_keys(&mut self, ev: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.key != "c" || !k.modifiers.platform || !self.window_keys_free(window, cx) {
            return;
        }
        if let Some(text) = self.text_sel.selected_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            cx.stop_propagation();
        }
    }

    /// Esc closes what is open over the page, the topmost first: a menu, then the
    /// conversation, then a component shown large. `true` if something closed.
    pub(crate) fn close_topmost(&mut self) -> bool {
        if self.result.safe_menu {
            self.result.safe_menu = false;
        } else if self.brand.logo_menu.is_some() {
            self.brand.logo_menu = None;
        } else if let Some(v) = self.preview.as_mut().filter(|v| v.versions_open) {
            v.versions_open = false;
        } else if self.bar.menu {
            self.bar.menu = false;
        } else if self.popup.is_some() {
            self.popup = None;
        } else if matches!(
            self.bar.sheet,
            crate::agent_bar::Sheet::Open | crate::agent_bar::Sheet::Whole
        ) {
            self.bar.sheet = crate::agent_bar::Sheet::Folded;
        } else if self.components.big {
            self.components.big = false;
        } else if let Some(p) = self
            .project
            .as_mut()
            .filter(|p| p.reference_range.is_some())
        {
            p.reference_range = None;
        } else if let Some(v) = self.preview.as_mut().filter(|v| v.format_picker.is_some()) {
            v.format_picker = None;
        } else {
            return false;
        }
        true
    }

    /// Esc closes what is open over the page; on a component played large ← and → go to
    /// the previous and the next one of the page. (Space and ⇧Space are the play commands':
    /// `toggle_play`, `play_from_start`.)
    fn player_keys(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &ev.keystroke;
        let m = k.modifiers;
        let popup = self.popup;
        let had_trap = self
            .project
            .as_ref()
            .is_some_and(|p| p.reference_range.is_some())
            || self
                .preview
                .as_ref()
                .is_some_and(|v| v.format_picker.is_some());
        if k.key == "escape"
            && !(m.platform || m.control || m.alt || m.function || m.shift)
            && self.close_topmost()
        {
            if self.popup != popup
                && let Some(popup) = popup
            {
                // The popover gives the focus back to the trigger only from inside the menu;
                // an Escape that reaches the page (the focused answer is gone) does it here.
                self.focus_popup_trigger(popup, window, cx);
            } else if had_trap {
                // Its boxes are gone: the keys go to the window again.
                window.focus(&self.focus, cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.playing_large() && !(m.platform || m.control || m.alt || m.function) {
            match k.key.as_str() {
                "escape" => self.components.big = false,
                "left" => {
                    self.step_gallery(-1);
                }
                "right" => {
                    self.step_gallery(1);
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// A component of the Components or Library page is played large, over the page.
    fn playing_large(&self) -> bool {
        self.components.big
            && self.project.is_none()
            && matches!(
                self.screen,
                Screen::Workspace(WsTab::Components | WsTab::Library)
            )
    }

    /// Whether the Result page's player has the keys, as in a player: it is shown and no
    /// field or control has the focus (a space typed in the bar is a space, a focused
    /// button's Space presses it).
    fn player_has_keys(&self, window: &Window, cx: &App) -> bool {
        self.project
            .as_ref()
            .is_some_and(|p| p.tab == crate::project_screen::ProjectTab::Result)
            && window.focused(cx).is_none_or(|f| f == self.focus)
    }

    /// Whether the component played large has the keys: no control of its view has the
    /// focus (a focused button's Space presses it).
    fn large_player_has_keys(&self, window: &Window, cx: &App) -> bool {
        self.playing_large()
            && window
                .focused(cx)
                .is_none_or(|f| f == self.focus || f == self.components.dialog)
    }

    /// Play / Pause (Space): the component played large, or the Result page's video.
    pub(crate) fn toggle_play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.large_player_has_keys(window, cx) {
            if let Some(p) = self.components.player.as_mut() {
                p.playing = !p.playing;
            }
            return;
        }
        let has_keys = self.player_has_keys(window, cx);
        match self.preview.as_mut().filter(|_| has_keys) {
            Some(v) => v.playing = !v.playing,
            None => cx.propagate(),
        }
    }

    /// Play from Start (⇧Space): the component played large, or the Result page's video.
    pub(crate) fn play_from_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.large_player_has_keys(window, cx) {
            if let Some(p) = self.components.player.as_mut() {
                p.t = 0.0;
                p.playing = true;
            }
            return;
        }
        if self.player_has_keys(window, cx) && self.preview.is_some() {
            self.restart_preview();
        } else {
            cx.propagate();
        }
    }

    /// The Result page's video played from its start, the moment under the pointer let go.
    pub(crate) fn restart_preview(&mut self) {
        if let Some(v) = self.preview.as_mut() {
            v.hover = None;
            v.t = 0.0;
            v.playing = true;
        }
    }

    /// Scrubbing (S) on the Result page.
    pub(crate) fn scrubbing_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.player_has_keys(window, cx) {
            self.toggle_scrubbing();
        } else {
            cx.propagate();
        }
    }

    /// The command palette's keys (⌘K) put the cursor in the agent bar, as its hint says.
    pub(crate) fn focus_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = gpui::Focusable::focus_handle(self.bar.input.read(cx), cx);
        window.focus(&input, cx);
    }
}

#[cfg(test)]
mod name_tests {
    use super::name_from_description as name;

    #[test]
    fn a_new_video_is_named_for_its_first_phrase_not_half_a_sentence() {
        assert_eq!(
            name("A 15s launch teaser: the problem, the product solving it, and where to sign up"),
            "A 15s launch teaser"
        );
        assert_eq!(
            name("a 15 s teaser for the beta launch of our new app with music"),
            "A 15 s teaser for the beta launch"
        );
        assert_eq!(
            name("A 20s demo for the savings goals: show a goal filling up"),
            "A 20s demo for the savings goals"
        );
        assert_eq!(
            name("Product demo in 1:1, 20 seconds"),
            "Product demo in 1:1"
        );
        assert_eq!(name("A 15.5 s reel. Bright colors"), "A 15.5 s reel");
        assert_eq!(name("   "), "Untitled video");
    }
}

#[cfg(test)]
mod tail_tests {
    #[test]
    fn a_long_path_keeps_its_last_folders() {
        let p = std::path::Path::new("/tmp/a/very/deep/folder/that/keeps/going/Deep.motioonspace");
        let t = super::short_tail(p, 40);
        assert!(
            t.starts_with("/…/")
                && t.ends_with("going/Deep.motioonspace")
                && t.chars().count() <= 40,
            "{t}"
        );
        assert_eq!(
            super::short_tail(std::path::Path::new("/tmp/x"), 40),
            "/tmp/x"
        );
    }
}
