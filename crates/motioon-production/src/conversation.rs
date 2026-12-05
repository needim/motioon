//! One conversation with an agent: the agent started on a session through an MCP server,
//! what it is sent, its events waited for, and the bookkeeping every conversation needs (its
//! tool calls, the permissions it may not have, one undo step per request). A production, the
//! start window's chat ([`crate::chat::ProjectChat`]) and the agent crate's eval and one-shot
//! examples start one with a server of its own and no one to ask ([`Conversation::start`]);
//! the editor's assistant attaches one to the editor's server, which outside clients share,
//! and asks the person about other tools ([`Conversation::attach`]).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Result;
use motioon_agent::{
    AgentEvent, AgentHandle, AgentKind, AgentSpec, McpEndpoint, NotReady, PromptImage, ToolStatus,
};
use motioon_mcp::{HttpHandle, MotioonServer, Questions};
use motioon_model::Session;

/// The agent end of a conversation: the ACP agent, or a scripted one in tests.
pub trait Agent {
    /// Waits for the next event until `deadline`; `None` once it has passed or when woken.
    fn next(&self, deadline: Instant) -> Option<AgentEvent>;
    /// The events that have arrived, without waiting.
    fn poll(&self) -> Vec<AgentEvent>;
    fn prompt_with(&self, text: String, images: Vec<PromptImage>);
    fn cancel(&self);
    fn answer_permission(&self, id: u64, choice: Option<String>);
    fn set_option(&self, id: &str, value: &str);
    /// Ends a wait in [`Agent::next`] from another thread.
    fn waker(&self) -> Waker;
}

impl Agent for AgentHandle {
    fn next(&self, deadline: Instant) -> Option<AgentEvent> {
        AgentHandle::next(self, deadline)
    }
    fn poll(&self) -> Vec<AgentEvent> {
        AgentHandle::poll(self)
    }
    fn prompt_with(&self, text: String, images: Vec<PromptImage>) {
        AgentHandle::prompt_with(self, text, images);
    }
    fn cancel(&self) {
        AgentHandle::cancel(self);
    }
    fn answer_permission(&self, id: u64, choice: Option<String>) {
        AgentHandle::answer_permission(self, id, choice);
    }
    fn set_option(&self, id: &str, value: &str) {
        AgentHandle::set_option(self, id, value);
    }
    fn waker(&self) -> Waker {
        let waker = AgentHandle::waker(self);
        Box::new(move || waker.wake())
    }
}

/// Ends a wait for an agent's next event ([`Agent::waker`]).
pub type Waker = Box<dyn Fn() + Send + Sync>;

/// Wakes a conversation waiting for its agent ([`Conversation::next`]) from another thread,
/// whichever agent it has by then, so it looks again at whether it should go on.
#[derive(Clone, Default)]
pub struct Wake(Arc<Mutex<Option<Waker>>>);

impl Wake {
    pub fn wake(&self) {
        if let Some(wake) = &*self.0.lock().unwrap_or_else(|e| e.into_inner()) {
            wake();
        }
    }

    fn set(&self, wake: Waker) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(wake);
    }
}

/// The tool calls of a conversation: each call once, those that failed, what each one was
/// titled last, and how many permission requests were refused (or, when someone is asked,
/// made).
#[derive(Clone, Debug, Default)]
pub struct Calls {
    ids: Vec<String>,
    failed: Vec<String>,
    titles: HashMap<String, String>,
    rejected: usize,
}

impl Calls {
    fn take_in(&mut self, event: &AgentEvent) {
        let (id, title, failed) = match event {
            AgentEvent::ToolCall { id, title, status } => {
                if !self.ids.contains(id) {
                    self.ids.push(id.clone());
                }
                (id, Some(title), *status == ToolStatus::Failed)
            }
            AgentEvent::ToolUpdate {
                id, title, status, ..
            } => (id, title.as_ref(), *status == Some(ToolStatus::Failed)),
            AgentEvent::PermissionRequest { .. } => {
                self.rejected += 1;
                return;
            }
            _ => return,
        };
        if let Some(title) = title {
            self.titles.insert(id.clone(), title.clone());
        }
        if failed && !self.failed.contains(id) {
            self.failed.push(id.clone());
        }
    }

    /// How many tools were called.
    pub fn count(&self) -> usize {
        self.ids.len()
    }

    /// The calls in order, each by its title (empty when it had none) and whether it failed.
    pub fn each(&self) -> impl Iterator<Item = (&str, bool)> {
        self.ids
            .iter()
            .map(|id| (self.title(id).unwrap_or_default(), self.failed.contains(id)))
    }

    /// The calls that failed, each by its title, or its id when it had none.
    pub fn failed(&self) -> Vec<String> {
        self.failed
            .iter()
            .map(|id| self.title(id).unwrap_or(id).to_string())
            .collect()
    }

    /// Whether motioon's tool `tool` was called (by its exact name: `run_script` is not
    /// `rerun_script`).
    pub fn used(&self, tool: &str) -> bool {
        self.titles
            .values()
            .any(|t| motioon_agent::motioon_tool(t) == Some(tool))
    }

    /// How many permission requests were refused (or made, when someone is asked).
    pub fn rejected(&self) -> usize {
        self.rejected
    }

    fn title(&self, id: &str) -> Option<&str> {
        self.titles.get(id).map(String::as_str)
    }
}

/// The agent `kind`, ready to start with the adapters installed in the app's folder, or what
/// it is missing (a home folder for that folder too).
pub fn discover(kind: AgentKind) -> Result<AgentSpec, NotReady> {
    let support = motioon_model::bundle::app_support_dir().ok_or(NotReady {
        kind,
        missing: motioon_agent::Missing::NoHome,
    })?;
    motioon_agent::discover(kind, &support)
}

/// The MCP server a conversation's agent talks to, on a runtime of its own. Dropped after the
/// agent, and the server before its runtime.
struct Server {
    http: HttpHandle,
    spec: AgentSpec,
    _runtime: tokio::runtime::Runtime,
}

/// An agent working on a session through an MCP server (its own, or one it is attached to).
pub struct Conversation<A: Agent = AgentHandle> {
    agent: A,
    spawn: Box<dyn FnMut() -> A + Send>,
    /// The server started for this conversation ([`Conversation::start`]).
    own: Option<Server>,
    /// The server the agent talks to, for in-process calls of the same tools (one session and
    /// one renderer shared with the agent).
    server: MotioonServer,
    session: Arc<Mutex<Session>>,
    questions: Questions,
    /// Someone answers the agent's permission requests ([`Conversation::answer_permission`]);
    /// otherwise they are refused.
    asks: bool,
    model: Option<String>,
    group_open: bool,
    wake: Wake,
    calls: Calls,
}

impl Conversation {
    /// Starts an agent of `kind` on `session`, through a server on this computer only, with a
    /// token of its own. `resume` is a session of the agent's to go on with, when it can. An
    /// agent that cannot start says why ([`motioon_agent::NotReady`]).
    pub fn start(
        session: Arc<Mutex<Session>>,
        kind: AgentKind,
        resume: Option<String>,
    ) -> Result<Conversation> {
        let spec = discover(kind)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let token = motioon_mcp::new_token();
        let http = runtime.block_on(motioon_mcp::serve_http(
            session.clone(),
            "127.0.0.1:0".parse()?,
            token.clone(),
        ))?;
        let endpoint = McpEndpoint {
            url: http.url(),
            token,
            token_env: motioon_mcp::TOKEN_ENV.into(),
        };
        let (handle, launch) = (runtime.handle().clone(), spec.clone());
        let mut resume = resume;
        // Only the first agent goes on with an earlier session; one started again is new.
        let spawn =
            move || motioon_agent::start(launch.clone(), &handle, endpoint.clone(), resume.take());
        let mut conversation = Conversation::with_agent(session, http.questions.clone(), spawn);
        conversation.server = http.server().clone();
        conversation.own = Some(Server {
            http,
            spec,
            _runtime: runtime,
        });
        Ok(conversation)
    }

    /// Starts an agent of `kind` on `session` through `http`, a server someone else keeps on
    /// `runtime` (the editor's, which outside clients share). The agent's requests to use any
    /// other tool are passed on to be answered ([`Conversation::answer_permission`]).
    pub fn attach(
        session: Arc<Mutex<Session>>,
        http: &HttpHandle,
        runtime: &tokio::runtime::Handle,
        kind: AgentKind,
        resume: Option<String>,
    ) -> Result<Conversation, NotReady> {
        let spec = discover(kind)?;
        let endpoint = McpEndpoint {
            url: http.url(),
            token: http.token.clone(),
            token_env: motioon_mcp::TOKEN_ENV.into(),
        };
        let runtime = runtime.clone();
        let mut resume = resume;
        let spawn =
            move || motioon_agent::start(spec.clone(), &runtime, endpoint.clone(), resume.take());
        let mut conversation = Conversation::with_agent(session, http.questions.clone(), spawn);
        conversation.server = http.server().clone();
        conversation.asks = true;
        Ok(conversation)
    }

    /// The agent that was started, as found.
    pub fn spec(&self) -> Option<&AgentSpec> {
        self.own.as_ref().map(|s| &s.spec)
    }

    /// Where the conversation's MCP server listens.
    pub fn url(&self) -> Option<String> {
        self.own.as_ref().map(|s| s.http.url())
    }
}

impl<A: Agent> Conversation<A> {
    /// A conversation with the agents `spawn` starts (one now, another on [`Self::restart`]),
    /// whose questions go through `questions`. Its in-process server is one of its own on
    /// `session` until the agent's is given ([`Conversation::start`], [`Conversation::attach`]).
    pub(crate) fn with_agent(
        session: Arc<Mutex<Session>>,
        questions: Questions,
        mut spawn: impl FnMut() -> A + Send + 'static,
    ) -> Self {
        let agent = spawn();
        let wake = Wake::default();
        wake.set(agent.waker());
        Conversation {
            agent,
            spawn: Box::new(spawn),
            own: None,
            server: MotioonServer::shared(session.clone()).with_questions(questions.clone()),
            session,
            questions,
            asks: false,
            model: None,
            group_open: false,
            wake,
            calls: Calls::default(),
        }
    }

    /// Wakes of this conversation go through `wake` too (shared with whoever stops it).
    pub fn woken_by(mut self, wake: Wake) -> Self {
        wake.set(self.agent.waker());
        self.wake = wake;
        self
    }

    /// A new agent takes over on the same session and server (the one before was stuck or
    /// gone), with the model chosen. It is told nothing yet; the undo step of the request it
    /// takes over stays open, so what it is sent ([`Conversation::send`]) belongs to it.
    pub fn restart(&mut self) {
        self.agent = (self.spawn)();
        self.wake.set(self.agent.waker());
        if let Some(model) = &self.model {
            self.agent.set_option(motioon_agent::MODEL, model);
        }
    }

    /// The agent's own model (`None`: its default), for this agent and any started again.
    /// Set before the first request, it is in use from the first request on: what the agent
    /// is told waits until it is ready, in the order it was told.
    pub fn set_model(&mut self, model: Option<String>) {
        if let Some(model) = &model {
            self.agent.set_option(motioon_agent::MODEL, model);
        }
        self.model = model;
    }

    /// Changes a session choice of the agent (an id and a value from `AgentEvent::Options`).
    /// A model chosen this way is the one an agent started again gets too.
    pub fn set_option(&mut self, id: &str, value: &str) {
        if id == motioon_agent::MODEL {
            self.model = Some(value.to_string());
        }
        self.agent.set_option(id, value);
    }

    pub fn session(&self) -> &Arc<Mutex<Session>> {
        &self.session
    }

    /// The server the agent talks to, for running the same tools in-process (a motion
    /// review) with the agent's session and renderer.
    pub fn server(&self) -> &MotioonServer {
        &self.server
    }

    /// The agent's questions (`ask_user`): no one answers them unless someone attends.
    pub fn questions(&self) -> &Questions {
        &self.questions
    }

    /// The tool calls so far.
    pub fn calls(&self) -> &Calls {
        &self.calls
    }

    /// The agent goes on in the same conversation on the project at `path`: the session is
    /// that document from now on (the server follows it).
    pub fn open(&self, path: &Path) -> Result<()> {
        let next = Session::open(path).map_err(|e| anyhow::anyhow!("{e}"))?;
        *self.session.lock().unwrap_or_else(|e| e.into_inner()) = next;
        Ok(())
    }

    /// What the agent changes from now on is one undo step named `label` (the step open
    /// before ends).
    pub fn begin_group(&mut self, label: impl Into<String>) {
        self.session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .begin_group(label);
        self.group_open = true;
    }

    /// Ends the undo step open, if one is.
    pub fn end_group(&mut self) {
        if std::mem::take(&mut self.group_open) {
            self.session
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .end_group();
        }
    }

    /// Asks the agent for something: what it changes for it is one undo step named `label`.
    /// It can be sent at once: an agent still starting takes it once it is ready.
    pub fn request(
        &mut self,
        label: impl Into<String>,
        text: impl Into<String>,
        images: Vec<PromptImage>,
    ) {
        self.begin_group(label);
        self.send(text, images);
    }

    /// Sends a message, with images, to the agent, in the undo step open (the next part of a
    /// request, or one taken over after [`Conversation::restart`]). Like a request, it waits
    /// until the agent is ready.
    pub fn send(&self, text: impl Into<String>, images: Vec<PromptImage>) {
        self.agent.prompt_with(text.into(), images);
    }

    /// Answers a permission request passed on ([`Conversation::attach`]): the id of the
    /// option chosen, or `None` to cancel it.
    pub fn answer_permission(&self, id: u64, choice: Option<String>) {
        self.agent.answer_permission(id, choice);
    }

    /// Stops what the agent is doing (its turn ends as cancelled).
    pub fn cancel(&self) {
        self.agent.cancel();
    }

    /// Waits for the agent's next event until `deadline`: `None` once it has passed, or
    /// sooner when woken ([`Wake`]).
    pub fn next(&mut self, deadline: Instant) -> Option<AgentEvent> {
        let event = self.agent.next(deadline)?;
        self.take_in(&event);
        Some(event)
    }

    /// The events that have arrived, without waiting.
    pub fn poll(&mut self) -> Vec<AgentEvent> {
        let events = self.agent.poll();
        for event in &events {
            self.take_in(event);
        }
        events
    }

    /// The bookkeeping of every event. Only motioon's own tools (and reading the web, which
    /// the agent allows itself) run unasked: any other tool the agent asks for is refused when
    /// no one is there to allow it.
    fn take_in(&mut self, event: &AgentEvent) {
        self.calls.take_in(event);
        if let AgentEvent::PermissionRequest { id, choices, .. } = event
            && !self.asks
        {
            let reject = choices.iter().find(|c| !c.allow).map(|c| c.id.clone());
            self.agent.answer_permission(*id, reject);
        }
    }
}

impl<A: Agent> Drop for Conversation<A> {
    /// A conversation ended mid-request leaves no undo step open on a session others keep.
    fn drop(&mut self) {
        self.end_group();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_call_is_counted_once_and_named_by_its_last_title() {
        let mut calls = Calls::default();
        let call = |id: &str, title: &str, status| AgentEvent::ToolCall {
            id: id.into(),
            title: title.into(),
            status,
        };
        let update = |id: &str, title: Option<&str>, status| AgentEvent::ToolUpdate {
            id: id.into(),
            title: title.map(str::to_string),
            status,
            images: Vec::new(),
        };
        for event in [
            call("1", "Apply ops", ToolStatus::Pending),
            update("1", Some("mcp__motioon__apply_ops"), None),
            call("1", "mcp__motioon__apply_ops", ToolStatus::Running),
            call("2", "mcp__motioon__render_frame", ToolStatus::Pending),
            update("2", None, Some(ToolStatus::Failed)),
            update("2", None, Some(ToolStatus::Failed)),
            update("3", None, Some(ToolStatus::Failed)),
        ] {
            calls.take_in(&event);
        }
        assert_eq!(calls.count(), 2);
        assert_eq!(
            calls.each().collect::<Vec<_>>(),
            [
                ("mcp__motioon__apply_ops", false),
                ("mcp__motioon__render_frame", true)
            ]
        );
        // An update of a call never announced still counts as failed, by its id.
        assert_eq!(calls.failed(), ["mcp__motioon__render_frame", "3"]);
        assert!(calls.used("render_frame"));
        assert!(!calls.used("render"), "a name is matched whole");
    }
}
