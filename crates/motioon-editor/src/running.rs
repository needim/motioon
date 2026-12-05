//! The work running in this process beyond any one view: videos being made, downloads of
//! made videos, the editor's exports, and the start window's conversations with the agent,
//! with the questions they wait on. One owner ([`Running`], an entity held in a global),
//! observed by what shows the work (the start window, an editor's "being made" pill), and
//! stopped and waited for by closing a window, quitting and deleting a project.
//!
//! Productions, downloads and conversations run on threads of their own that offer no
//! callback, so one tick polls them (every 33 ms, only while there is something to poll) and
//! notifies the observers when something moved. Waiting for work to stop polls too (every
//! 16 ms): render cleanup reports its end only through the state it leaves.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Context, Entity, Global, Task, WindowId};
use motioon_mcp::Question;
use motioon_production::Production;
use motioon_production::chat::ProjectChat;

use crate::export_ui::ExportTask;

/// How often the running work is looked at while there is some.
const TICK: Duration = Duration::from_millis(33);
/// How often waiting for work to stop looks again.
const WAIT_POLL: Duration = Duration::from_millis(16);
/// How long closing waits for a production's agent to acknowledge it was stopped. Agent
/// cancellation normally acknowledges on its next 100 ms poll; an unresponsive adapter must
/// not keep the app from closing (the unpublished production shows as stopped on reopening).
/// Render and download cleanup have no time limit: they remove unfinished files.
const PRODUCTION_STOP: Duration = Duration::from_secs(5);

/// A download of a made video: where it is going, as far as it has got.
#[derive(Clone, Debug)]
pub enum ExportState {
    Running(f32),
    Done(PathBuf),
    Failed(String),
    Cancelling,
    Cancelled,
}

impl ExportState {
    /// Still writing, or removing what it wrote after being stopped.
    pub fn busy(&self) -> bool {
        matches!(self, ExportState::Running(_) | ExportState::Cancelling)
    }
}

/// A conversation of the start window: the open project's, or the workspace's assistant.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Talk {
    Project(PathBuf),
    Workspace(PathBuf),
}

impl Talk {
    fn path(&self) -> &Path {
        match self {
            Talk::Project(p) | Talk::Workspace(p) => p,
        }
    }
}

/// Who asks a question: a production (by its project) or a conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asker {
    Production(PathBuf),
    Chat(Talk),
}

impl Asker {
    /// The project the question is about (`None` for the workspace's assistant).
    pub(crate) fn project(&self) -> Option<&Path> {
        match self {
            Asker::Production(p) | Asker::Chat(Talk::Project(p)) => Some(p),
            Asker::Chat(Talk::Workspace(_)) => None,
        }
    }
}

/// A question of the agent's waiting for the person, and where it was asked.
#[derive(Clone, Debug)]
pub(crate) struct Waiting {
    pub(crate) asker: Asker,
    /// The project's name, or "Brand" for the workspace's assistant.
    pub(crate) place: String,
    pub(crate) question: Question,
}

/// A video being made, as the editor shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Making {
    pub project: PathBuf,
    pub built: usize,
    pub total: usize,
    pub step: String,
}

/// What is stopped and waited for.
#[derive(Clone, Debug)]
pub(crate) enum Scope {
    /// Everything (quitting).
    All,
    /// What a window started (closing it).
    Window(WindowId),
    /// What works on a folder: a project, its versions, a workspace (deleting it).
    Under(PathBuf),
}

struct Owned<T> {
    owner: Option<WindowId>,
    work: T,
}

struct Download {
    dir: PathBuf,
    state: Arc<Mutex<ExportState>>,
}

impl Download {
    fn state(&self) -> Option<ExportState> {
        self.state.lock().ok().map(|s| s.clone())
    }
}

struct Chat {
    owner: Option<WindowId>,
    chat: ProjectChat,
    place: String,
}

pub(crate) struct Running {
    /// By project: kept when finished, as the last one made there.
    productions: HashMap<PathBuf, Owned<Production>>,
    downloads: Vec<Owned<Download>>,
    exports: Vec<Owned<Arc<ExportTask>>>,
    chats: HashMap<Talk, Chat>,
    making: Vec<Making>,
    ticking: bool,
    ticks: u32,
    /// Something was moving at the last tick (its end is drawn once more).
    moving: bool,
}

struct RunningGlobal(Entity<Running>);

impl Global for RunningGlobal {}

/// The running work of this process (made on first use).
pub(crate) fn handle(cx: &mut App) -> Entity<Running> {
    if let Some(g) = cx.try_global::<RunningGlobal>() {
        return g.0.clone();
    }
    let running = cx.new(|_| Running {
        productions: HashMap::new(),
        downloads: Vec::new(),
        exports: Vec::new(),
        chats: HashMap::new(),
        making: Vec::new(),
        ticking: false,
        ticks: 0,
        moving: false,
    });
    cx.set_global(RunningGlobal(running.clone()));
    running
}

/// The video being made of `bundle`'s project (the project itself, or a made video's edit).
pub(crate) fn making(cx: &App, bundle: &Path) -> Option<Making> {
    let project = motioon_model::productions::project_of(bundle);
    // Development: one shown as being made (`DebugLaunch::making`).
    if let Some(v) = &crate::debug_control::launch().making {
        let (count, step) = v.split_once(' ').unwrap_or((v.as_str(), ""));
        let (built, total) = count
            .split_once('/')
            .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
            .unwrap_or((0, 0));
        return Some(Making {
            project,
            built,
            total,
            step: step.to_string(),
        });
    }
    let running = cx.try_global::<RunningGlobal>()?.0.read(cx);
    let project = canonical(&project);
    running
        .making
        .iter()
        .find(|m| canonical(&m.project) == project)
        .cloned()
}

/// `p` as the file system names it, or as it is when it cannot be read.
pub(crate) fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// How far a production is: the scenes of the storyboard it is made of placed in the copy the
/// agent works in, of how many (all the storyboard's when the copy has none yet).
fn progress(project: &Path, production: &Production) -> (usize, usize) {
    use motioon_model::{ProjectSummary, bundle, productions, storyboard};
    let work = productions::work_bundle(&production.dir);
    let written =
        storyboard::scenes(&storyboard::read(&bundle::project_file(project)).unwrap_or_default());
    let in_build =
        storyboard::scenes(&storyboard::read(&bundle::project_file(&work)).unwrap_or_default());
    let placed = ProjectSummary::read(&work)
        .map(|s| s.placed_scenes)
        .unwrap_or_default();
    let built = written.iter().filter(|s| placed.contains(&s.name)).count();
    let total = if in_build.is_empty() {
        written.len()
    } else {
        in_build.len()
    };
    (built, total)
}

impl Running {
    // ---- Productions ----

    /// A production started by the window `owner`, for `project` (replacing the last one there).
    pub(crate) fn add_production(
        &mut self,
        owner: Option<WindowId>,
        project: PathBuf,
        production: Production,
        cx: &mut Context<Self>,
    ) {
        self.productions.insert(
            project,
            Owned {
                owner,
                work: production,
            },
        );
        self.ticks = 0;
        self.start_ticking(cx);
        cx.notify();
    }

    /// The production running for (or made last of) `project` in this process.
    pub(crate) fn production(&self, project: &Path) -> Option<Production> {
        self.productions.get(project).map(|p| p.work.clone())
    }

    /// The productions of this process, by project, finished ones too.
    pub(crate) fn productions(&self) -> impl Iterator<Item = (&PathBuf, &Production)> {
        self.productions.iter().map(|(path, p)| (path, &p.work))
    }

    // ---- Downloads and exports ----

    /// A download of the made video in `dir` started by the window `owner`.
    pub(crate) fn add_download(
        &mut self,
        owner: Option<WindowId>,
        dir: PathBuf,
        state: Arc<Mutex<ExportState>>,
        cx: &mut Context<Self>,
    ) {
        self.downloads.push(Owned {
            owner,
            work: Download { dir, state },
        });
        self.start_ticking(cx);
        cx.notify();
    }

    /// An export of the editor in the window `owner`.
    pub(crate) fn add_export(&mut self, owner: Option<WindowId>, task: Arc<ExportTask>) {
        self.exports.retain(|e| e.work.running());
        self.exports.push(Owned { owner, work: task });
    }

    // ---- Conversations and questions ----

    /// The conversation at `talk`, if one is going on.
    pub(crate) fn chat(&self, talk: &Talk) -> Option<&ProjectChat> {
        self.chats.get(talk).map(|c| &c.chat)
    }

    pub(crate) fn chat_mut(&mut self, talk: &Talk) -> Option<&mut ProjectChat> {
        self.chats.get_mut(talk).map(|c| &mut c.chat)
    }

    /// A conversation started at `talk` by the window `owner`; `place` names it where its
    /// questions are listed. The workspace's assistant talks about one workspace at a time:
    /// one started for another workspace ends the one before.
    pub(crate) fn add_chat(
        &mut self,
        owner: Option<WindowId>,
        talk: Talk,
        place: String,
        chat: ProjectChat,
        cx: &mut Context<Self>,
    ) {
        if matches!(talk, Talk::Workspace(_)) {
            self.chats
                .retain(|t, _| !matches!(t, Talk::Workspace(_)) || *t == talk);
        }
        self.chats.insert(talk, Chat { owner, chat, place });
        self.start_ticking(cx);
        cx.notify();
    }

    /// Ends the conversation at `talk` (the next message starts a new one).
    pub(crate) fn end_chat(&mut self, talk: &Talk, cx: &mut Context<Self>) {
        if self.chats.remove(talk).is_some() {
            cx.notify();
        }
    }

    /// Ends the conversations of the window `owner` (it closed).
    pub(crate) fn end_chats_of(&mut self, owner: WindowId, cx: &mut Context<Self>) {
        let before = self.chats.len();
        self.chats.retain(|_, c| c.owner != Some(owner));
        if self.chats.len() != before {
            cx.notify();
        }
    }

    /// The questions waiting for the person: the productions' first, then the conversations'.
    /// With `workspace`, only those about its projects and its own assistant.
    pub(crate) fn waiting(&self, workspace: Option<&Path>) -> Vec<Waiting> {
        let workspace = workspace.map(canonical);
        let inside = |path: &Path| {
            workspace
                .as_ref()
                .is_none_or(|w| canonical(path).starts_with(w))
        };
        let mut out = Vec::new();
        let mut productions: Vec<_> = self
            .productions
            .iter()
            .filter(|(path, _)| inside(path))
            .collect();
        productions.sort_by(|a, b| a.0.cmp(b.0));
        for (path, p) in productions {
            let place = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            out.extend(p.work.questions().into_iter().map(|question| Waiting {
                asker: Asker::Production(path.clone()),
                place: place.clone(),
                question,
            }));
        }
        let mut chats: Vec<_> = self
            .chats
            .iter()
            .filter(|(talk, _)| inside(talk.path()))
            .collect();
        // The projects' conversations before the workspace's assistant.
        chats.sort_by_key(|(talk, _)| {
            (
                matches!(talk, Talk::Workspace(_)),
                talk.path().to_path_buf(),
            )
        });
        for (talk, c) in chats {
            out.extend(c.chat.questions().into_iter().map(|question| Waiting {
                asker: Asker::Chat(talk.clone()),
                place: c.place.clone(),
                question,
            }));
        }
        out
    }

    /// Answers a question with one of its choices' label or the person's own words.
    pub(crate) fn answer(&mut self, asker: &Asker, id: u64, text: &str, cx: &mut Context<Self>) {
        match asker {
            Asker::Production(project) => {
                if let Some(p) = self.productions.get(project) {
                    p.work.answer(id, text);
                }
            }
            Asker::Chat(talk) => {
                if let Some(c) = self.chats.get_mut(talk) {
                    c.chat.answer(id, text);
                }
            }
        }
        cx.notify();
    }

    // ---- Stopping ----

    /// Stops the work in `scope`: productions are cancelled, downloads and exports told to
    /// stop (they remove what they wrote). Conversations are not stopped: they end with
    /// their window ([`Running::end_chats_of`]), or with [`Running::forget_under`].
    pub(crate) fn cancel(&mut self, scope: &Scope) {
        for p in self
            .productions
            .iter()
            .filter(|(path, p)| p.owned_in(scope, path))
        {
            if !p.1.work.finished() {
                p.1.work.cancel();
            }
        }
        for d in self
            .downloads
            .iter()
            .filter(|d| d.owned_in(scope, &d.work.dir))
        {
            if let Ok(mut state) = d.work.state.lock()
                && matches!(*state, ExportState::Running(_))
            {
                *state = ExportState::Cancelling;
            }
        }
        for e in self.exports.iter().filter(|e| e.in_window(scope)) {
            e.work.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Whether work in `scope` is still stopping. A production counts only until
    /// [`PRODUCTION_STOP`] after `since`.
    fn stopping(&self, scope: &Scope, since: Instant) -> bool {
        let downloads = self
            .downloads
            .iter()
            .filter(|d| d.owned_in(scope, &d.work.dir))
            .any(|d| d.work.state().is_some_and(|s| s.busy()));
        let exports = self
            .exports
            .iter()
            .filter(|e| e.in_window(scope))
            .any(|e| e.work.running());
        let productions = since.elapsed() < PRODUCTION_STOP
            && self
                .productions
                .iter()
                .filter(|(path, p)| p.owned_in(scope, path))
                .any(|(_, p)| !p.work.finished());
        downloads || exports || productions
    }

    /// Stops the work in `scope` and resolves once it has stopped. Work started while waiting
    /// is stopped too.
    pub(crate) fn wait_idle(running: &Entity<Running>, scope: Scope, cx: &mut App) -> Task<()> {
        let running = running.clone();
        let since = Instant::now();
        cx.spawn(async move |cx| {
            loop {
                let stopping = running.update(cx, |r, cx| {
                    r.cancel(&scope);
                    let stopping = r.stopping(&scope, since);
                    if stopping {
                        // What is stopping shows it ("Canceling download…").
                        cx.notify();
                    }
                    stopping
                });
                if !stopping {
                    break;
                }
                cx.background_executor().timer(WAIT_POLL).await;
            }
        })
    }

    /// Drops what works on `dir` once it has stopped (a project or workspace deleted): its
    /// productions (cancelled), downloads and conversations.
    pub(crate) fn forget_under(&mut self, dir: &Path, cx: &mut Context<Self>) {
        self.cancel(&Scope::Under(dir.to_path_buf()));
        self.productions.retain(|path, _| !path.starts_with(dir));
        self.downloads.retain(|d| !d.work.dir.starts_with(dir));
        self.chats.retain(|talk, _| !talk.path().starts_with(dir));
        self.making.retain(|m| !m.project.starts_with(dir));
        cx.notify();
    }

    // ---- The tick ----

    fn start_ticking(&mut self, cx: &mut Context<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let go = this.update(cx, |r, cx| r.tick(cx)).unwrap_or(false);
                if !go {
                    break;
                }
            }
        })
        .detach();
    }

    /// Looks at the running work; observers are notified when something moved. `false` once
    /// there is nothing left to look at.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        for c in self.chats.values_mut() {
            changed |= c.chat.poll();
        }
        self.downloads
            .retain(|d| d.work.state().is_some_and(|s| s.busy()));
        let producing = self.productions.values().any(|p| !p.work.finished());
        // While a video is made or downloaded it is drawn as it goes (the preview plays what is
        // built, the progress moves); once more when it ends.
        let moving = producing || !self.downloads.is_empty();
        changed |= moving || self.moving;
        self.moving = moving;
        // What is being made, read from disk once a second.
        if self.ticks.is_multiple_of(30) {
            let making: Vec<Making> = self
                .productions
                .iter()
                .filter(|(_, p)| !p.work.finished())
                .map(|(path, p)| {
                    let (built, total) = progress(path, &p.work);
                    Making {
                        project: path.clone(),
                        built,
                        total,
                        step: p
                            .work
                            .record()
                            .agent
                            .steps
                            .last()
                            .cloned()
                            .unwrap_or_default(),
                    }
                })
                .collect();
            if making != self.making {
                self.making = making;
                changed = true;
            }
        }
        self.ticks = self.ticks.wrapping_add(1);
        if changed {
            cx.notify();
        }
        let more = !self.chats.is_empty() || moving || !self.making.is_empty();
        if !more {
            self.ticking = false;
        }
        more
    }
}

impl<T> Owned<T> {
    fn owned_in(&self, scope: &Scope, path: &Path) -> bool {
        match scope {
            Scope::All => true,
            Scope::Window(id) => self.owner == Some(*id),
            Scope::Under(dir) => path.starts_with(dir),
        }
    }

    fn in_window(&self, scope: &Scope) -> bool {
        match scope {
            Scope::All => true,
            Scope::Window(id) => self.owner == Some(*id),
            Scope::Under(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use std::sync::atomic::AtomicBool;

    fn download(state: ExportState) -> Arc<Mutex<ExportState>> {
        Arc::new(Mutex::new(state))
    }

    fn state(of: &Arc<Mutex<ExportState>>) -> ExportState {
        of.lock().unwrap().clone()
    }

    /// Waits for `scope` to stop; the flag is set once it has.
    fn wait(running: &Entity<Running>, scope: Scope, cx: &mut TestAppContext) -> Arc<AtomicBool> {
        let stopped = cx.update(|cx| Running::wait_idle(running, scope, cx));
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        cx.spawn(|_| async move {
            stopped.await;
            flag.store(true, Ordering::Relaxed);
        })
        .detach();
        done
    }

    #[gpui_kit::test]
    fn deleting_a_folder_waits_for_its_downloads_to_clean_up_and_leaves_the_others(
        cx: &mut TestAppContext,
    ) {
        let running = cx.update(handle);
        let (inside, beside) = (
            download(ExportState::Running(0.5)),
            download(ExportState::Running(0.5)),
        );
        cx.update(|cx| {
            running.update(cx, |r, cx| {
                r.add_download(
                    None,
                    "/w/a.motioon/productions/1".into(),
                    inside.clone(),
                    cx,
                );
                r.add_download(
                    None,
                    "/w/b.motioon/productions/1".into(),
                    beside.clone(),
                    cx,
                );
            })
        });
        let done = wait(&running, Scope::Under("/w/a.motioon".into()), cx);
        cx.run_until_parked();
        assert!(matches!(state(&inside), ExportState::Cancelling));
        assert!(matches!(state(&beside), ExportState::Running(_)));
        assert!(
            !done.load(Ordering::Relaxed),
            "the worker has not cleaned up yet"
        );

        // The worker removes its unfinished file and says so.
        *inside.lock().unwrap() = ExportState::Cancelled;
        cx.executor().advance_clock(WAIT_POLL * 2);
        cx.run_until_parked();
        assert!(done.load(Ordering::Relaxed));
        assert!(matches!(state(&beside), ExportState::Running(_)));
    }

    #[gpui_kit::test]
    fn quitting_also_stops_a_download_started_while_it_waits(cx: &mut TestAppContext) {
        let running = cx.update(handle);
        let first = download(ExportState::Running(0.1));
        cx.update(|cx| {
            running.update(cx, |r, cx| {
                r.add_download(None, "/w/a".into(), first.clone(), cx)
            })
        });
        let done = wait(&running, Scope::All, cx);
        cx.run_until_parked();
        let late = download(ExportState::Running(0.0));
        cx.update(|cx| {
            running.update(cx, |r, cx| {
                r.add_download(None, "/w/b".into(), late.clone(), cx)
            })
        });
        *first.lock().unwrap() = ExportState::Cancelled;
        cx.executor().advance_clock(WAIT_POLL * 2);
        cx.run_until_parked();
        assert!(matches!(state(&late), ExportState::Cancelling));
        assert!(!done.load(Ordering::Relaxed));
        *late.lock().unwrap() = ExportState::Cancelled;
        cx.executor().advance_clock(WAIT_POLL * 2);
        cx.run_until_parked();
        assert!(done.load(Ordering::Relaxed));
    }
}
