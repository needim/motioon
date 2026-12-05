//! Talking with an agent about a project without the editor, for the screens before the
//! editor (the storyboard): a [`Conversation`] on the project's session, kept as lines a
//! person reads. The screen calls [`ProjectChat::poll`] while it is shown; what was said, the
//! tools being used and the questions the agent asks are read from it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Result, bail};
use motioon_agent::{AgentEvent, AgentKind, ConfigSelect, PromptImage, ToolStatus};
use motioon_mcp::Question;
use motioon_model::Session;

use crate::conversation::Conversation;

/// What the chat is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatStatus {
    /// The agent is starting (the first start installs its adapter and can take a while).
    Starting,
    Ready,
    /// Working on a message.
    Busy,
    Failed(String),
}

/// One line of the chat.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    You(String),
    Agent(String),
    /// A tool the agent used, by what it did ("Wrote the storyboard"), and whether it went well.
    /// `name` is the motioon tool it was (`None` for another tool, or a line of an older log).
    Tool {
        id: String,
        name: Option<String>,
        title: String,
        status: ToolStatus,
    },
    Error(String),
    /// A turn that changed something, said in a line ("Storyboard changed"); `turn` is its
    /// index for [`ProjectChat::undo_turn`] (`None` once it can no longer be undone from here:
    /// read back from a log, or the conversation moved to another document), `undone` once it
    /// was undone.
    Changed {
        label: String,
        turn: Option<usize>,
        undone: bool,
    },
}

impl Entry {
    /// A tool call, from the agent's title for it: the motioon tool it is and what it did.
    pub fn tool(id: String, title: &str, status: ToolStatus) -> Entry {
        Entry::Tool {
            id,
            name: motioon_agent::motioon_tool(title).map(str::to_string),
            title: tool_label(title),
            status,
        }
    }

    /// A newer title of a tool call. A motioon tool call keeps its name and words when the
    /// newer title does not name a motioon tool.
    pub fn retitle(&mut self, new: &str) {
        if let Entry::Tool { name, title, .. } = self {
            match motioon_agent::motioon_tool(new) {
                Some(tool) => {
                    *name = Some(tool.to_string());
                    *title = tool_label(new);
                }
                None if name.is_none() => *title = tool_label(new),
                None => {}
            }
        }
    }

    /// Takes an agent's event into the lines of a conversation: its words added to what it is
    /// saying, a tool it calls as a line of its own, a newer title or status of that call on
    /// its line. `false` for any other event.
    pub fn take_in(entries: &mut Vec<Entry>, event: &AgentEvent) -> bool {
        match event {
            AgentEvent::MessageChunk(t) => match entries.last_mut() {
                Some(Entry::Agent(text)) => text.push_str(t),
                _ => entries.push(Entry::Agent(t.clone())),
            },
            AgentEvent::ToolCall { id, title, status } => {
                entries.push(Entry::tool(id.clone(), title, *status));
            }
            AgentEvent::ToolUpdate {
                id, title, status, ..
            } => {
                let found = entries
                    .iter_mut()
                    .rev()
                    .find(|e| matches!(e, Entry::Tool { id: i, .. } if i == id));
                if let Some(entry) = found {
                    if let Some(title) = title {
                        entry.retitle(title);
                    }
                    if let (Entry::Tool { status: s, .. }, Some(status)) = (entry, status) {
                        *s = *status;
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// How much there is to show: grows as the chat goes on (a list follows its newest line by it).
    pub fn size(&self) -> usize {
        match self {
            Entry::You(t) | Entry::Agent(t) | Entry::Error(t) => t.len(),
            Entry::Tool { title, .. } => title.len(),
            Entry::Changed { label, .. } => label.len(),
        }
    }
}

/// A message waiting to be sent, on the document that was shown when it was written.
struct Pending {
    text: String,
    shown: String,
    images: Vec<PromptImage>,
    target: PathBuf,
    note: Option<String>,
}

/// Only adjacent messages for one document can become one turn. A later message for an
/// earlier document must stay behind the intervening turn, in the order it was sent.
fn next_pending(waiting: &mut Vec<Pending>) -> Option<Pending> {
    let target = &waiting.first()?.target;
    let count = waiting.iter().take_while(|p| p.target == *target).count();
    let mut group = waiting.drain(..count);
    let mut pending = group.next()?;
    for next in group {
        pending.text.push_str("\n\n");
        pending.text.push_str(&next.text);
        pending.shown.push_str("\n\n");
        pending.shown.push_str(&next.shown);
        pending.images.extend(next.images);
        if pending.note.is_none() {
            pending.note = next.note;
        }
    }
    Some(pending)
}

/// Where a turn started: how deep undo went and what the storyboard and the workspace were.
struct TurnStart {
    depth: usize,
    project: motioon_model::Project,
    workspace: u64,
    revision: u64,
}

/// What a turn did, for undoing it: the undo depth before and after, and the document as it
/// began and as the turn left it (when the steps cannot be counted back, the document still
/// can be put back).
#[derive(Clone)]
struct Turn {
    before: usize,
    after: usize,
    start: Box<motioon_model::Project>,
    end: Box<motioon_model::Project>,
    /// The turn changed the workspace's brand: only counting the steps back undoes that.
    brand: bool,
}

/// Undoes what turn `t` did in `s`. When the steps after it are still the turn's own, they
/// are undone one by one; when they no longer add up (the turn's group was split by a reload,
/// another step was counted) but the document is still what the turn left, the document it
/// began from is put back as one step. Refuses when the document was changed after the turn.
fn undo_turn_in(s: &mut Session, t: &Turn) -> Result<(), String> {
    // What is on disk now: a change made elsewhere since the turn must not be overwritten, so
    // a document that can't be read again is not undone into.
    s.refresh()
        .map_err(|e| format!("the project could not be read again: {e}"))?;
    if s.undo_depth() == t.after {
        for _ in t.before..t.after {
            s.undo()?;
        }
        return Ok(());
    }
    if t.brand {
        return Err("the brand was changed after it: undo it on the Brand page".into());
    }
    if s.project() != &*t.end {
        return Err(
            "the video was changed after it: ask the agent to undo it, or undo in the editor"
                .into(),
        );
    }
    s.restore("Undo the agent's turn", (*t.start).clone());
    Ok(())
}

/// An agent working on a project's session.
pub struct ProjectChat {
    conversation: Conversation,
    status: ChatStatus,
    entries: Vec<Entry>,
    /// Messages sent before the agent was ready or while it works, sent when it is free.
    queued: Vec<Pending>,
    /// Said before the person's first message, so the agent knows where it is.
    context: String,
    told: bool,
    kind: AgentKind,
    /// The session's choices (model, effort) as the agent last said them.
    options: Vec<ConfigSelect>,
    /// Whether the agent looks at images (unknown until it is ready).
    images: Option<bool>,
    turn: Option<TurnStart>,
    turns: Vec<Turn>,
    /// The file the conversation is kept in, written as it goes.
    log: Option<PathBuf>,
    /// The last write of the log failed (said once in the conversation, until one succeeds).
    log_failed: bool,
    /// Said with the next message: the document open changed (see [`ProjectChat::switch`]).
    note: Option<String>,
}

impl ProjectChat {
    /// Starts an agent on `session`. `context` says what this screen is for ("only the
    /// storyboard is written here"); it goes with the first message.
    pub fn start(
        session: Arc<Mutex<Session>>,
        kind: AgentKind,
        context: impl Into<String>,
    ) -> Result<ProjectChat> {
        let conversation = Conversation::start(session, kind, None)?;
        // Questions are shown on the screen: ask_user waits for the person.
        conversation.questions().attend();
        Ok(ProjectChat {
            conversation,
            status: ChatStatus::Starting,
            entries: Vec::new(),
            queued: Vec::new(),
            context: context.into(),
            told: false,
            kind,
            options: Vec::new(),
            images: None,
            turn: None,
            turns: Vec::new(),
            log: None,
            log_failed: false,
            note: None,
        })
    }

    /// Keeps the conversation in `file` (written after every change, read back with
    /// [`read_log`]). A file there that can't be read is kept aside under another name
    /// rather than written over.
    pub fn with_log(mut self, file: PathBuf) -> Self {
        if let Some(Err(_)) = parse_log(&file)
            && let Err(e) = motioon_model::bundle::set_aside(&file)
        {
            // Not written over either way: without a file of its own it is not kept.
            self.entries.push(Entry::Error(format!(
                "This conversation is not kept: an earlier one that can't be read is in its file ({e})"
            )));
            return self;
        }
        self.log = Some(file);
        self
    }

    /// Goes on with a conversation kept earlier (`read_log`): its lines are shown first, and
    /// the agent, which starts with no memory of it, is told its last words with the next
    /// message. Changes in it can no longer be undone from here.
    pub fn continuing(mut self, earlier: Vec<Entry>) -> Self {
        let recap: Vec<String> = earlier
            .iter()
            .filter_map(|e| match e {
                Entry::You(t) => Some(format!("The person: {}", short(t, 400))),
                Entry::Agent(t) => Some(format!("You: {}", short(t, 400))),
                _ => None,
            })
            .collect();
        if !recap.is_empty() {
            let last = &recap[recap.len().saturating_sub(8)..];
            self.note = Some(format!(
                "This conversation began earlier, before the app was opened again; you do not remember it. Its last lines:\n{}",
                last.join("\n")
            ));
        }
        self.entries = earlier;
        self
    }

    pub fn kind(&self) -> AgentKind {
        self.kind
    }

    /// The session's choices with a list of values (model, effort).
    pub fn options(&self) -> &[ConfigSelect] {
        &self.options
    }

    /// The session the agent works in, when it is the one of the project at `path`: a change
    /// made next to the chat then goes through the agent's session, not a second one open on
    /// the same files.
    pub fn session_at(&self, path: &Path) -> Option<Arc<Mutex<Session>>> {
        (self.path() == path).then(|| self.conversation.session().clone())
    }

    /// The document the agent works on (its session's bundle).
    pub fn path(&self) -> PathBuf {
        self.conversation
            .session()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .path()
            .to_path_buf()
    }

    /// The agent goes on in the same conversation on another document (a project, or the edit
    /// of a video made from it): its session opens `path`, and `note` is said with the next
    /// message so it knows. Changes made before cannot be undone from here any more.
    pub fn switch(&mut self, path: &Path, note: impl Into<String>) -> Result<()> {
        if self.status == ChatStatus::Busy {
            bail!(
                "the agent is working: finish or stop its turn before changing documents; nothing was changed"
            );
        }
        self.conversation.open(path)?;
        self.turns.clear();
        for e in &mut self.entries {
            if let Entry::Changed { turn, .. } = e {
                *turn = None;
            }
        }
        // Said with what is already to be said (an earlier conversation's last lines).
        let note = note.into();
        self.note = Some(match self.note.take() {
            Some(before) => format!("{before}\n\n{note}"),
            None => note,
        });
        Ok(())
    }

    /// Changes a session choice (`model`, `effort`): before the first message too.
    pub fn set_option(&mut self, id: &str, value: &str) {
        if let Some(o) = self.options.iter_mut().find(|o| o.id == id) {
            o.current = value.to_string();
        }
        self.conversation.set_option(id, value);
    }

    /// The agent's own model (`None`: its default), set before the first message
    /// ([`Conversation::set_model`]).
    pub fn set_model(&mut self, model: Option<String>) {
        if let Some(model) = &model
            && let Some(o) = self
                .options
                .iter_mut()
                .find(|o| o.id == motioon_agent::MODEL)
        {
            o.current = model.clone();
        }
        self.conversation.set_model(model);
    }

    /// Whether the agent looks at images (`None` until it has started).
    pub fn sees_images(&self) -> Option<bool> {
        self.images
    }

    /// Messages waiting for the agent to finish what it does.
    pub fn queued(&self) -> usize {
        self.queued.len()
    }

    /// Submitted words waiting for their own turn, separate from the current conversation.
    pub fn queued_messages(&self) -> impl Iterator<Item = &str> {
        self.queued.iter().map(|p| p.shown.as_str())
    }

    /// Undoes what turn `turn` changed, when nothing was done after it; says why not otherwise.
    pub fn undo_turn(&mut self, turn: usize) -> Result<(), String> {
        let Some(t) = self.turns.get(turn).cloned() else {
            return Err("no such change".into());
        };
        let done = if matches!(self.status, ChatStatus::Busy) {
            // Its steps would be undone under the agent while it is still changing the video.
            Err("the agent is working: undo once it is done".to_string())
        } else {
            let mut s = self
                .conversation
                .session()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            undo_turn_in(&mut s, &t)
        };
        if let Err(e) = done {
            // Said in the conversation, where the Undo was pressed.
            self.entries.push(Entry::Error(format!("Not undone: {e}")));
            self.save_log();
            return Err(e);
        }
        for e in &mut self.entries {
            if let Entry::Changed {
                turn: i, undone, ..
            } = e
                && *i == Some(turn)
            {
                *undone = true;
            }
        }
        self.save_log();
        Ok(())
    }

    pub fn status(&self) -> &ChatStatus {
        &self.status
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Questions the agent is waiting on (`ask_user`).
    pub fn questions(&self) -> Vec<Question> {
        self.conversation.questions().waiting()
    }

    /// Answers a question with one of its choices or the person's own words.
    pub fn answer(&mut self, id: u64, text: &str) {
        if self.conversation.questions().answer_text(id, text) {
            self.entries.push(Entry::You(text.to_string()));
        }
    }

    /// The agent's questions are answered by `respond` as they are asked, not shown (a run
    /// that plays the person).
    pub fn answer_with(
        &self,
        respond: impl Fn(&Question) -> motioon_mcp::Answer + Send + Sync + 'static,
    ) {
        self.conversation.questions().answer_with(respond);
    }

    /// Sends a message (queued until the agent is ready and free).
    pub fn send(&mut self, text: impl Into<String>) {
        self.send_with_named(text, Vec::new(), &[]);
    }

    /// Sends a message with images (named in the chat by `names`).
    pub fn send_with_named(
        &mut self,
        text: impl Into<String>,
        images: Vec<PromptImage>,
        names: &[String],
    ) {
        let path = self.path();
        let target = std::fs::canonicalize(&path).unwrap_or(path);
        self.enqueue(
            Pending {
                text: text.into(),
                shown: String::new(),
                images,
                target,
                note: None,
            },
            names,
        );
    }

    /// Sends on `path` when the agent is free, without retargeting its in-flight tools.
    /// `note` tells the next turn which document the person was looking at.
    pub fn send_with_named_at(
        &mut self,
        path: &Path,
        note: impl Into<String>,
        text: impl Into<String>,
        images: Vec<PromptImage>,
        names: &[String],
    ) {
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.enqueue(
            Pending {
                text: text.into(),
                shown: String::new(),
                images,
                target,
                note: Some(note.into()),
            },
            names,
        );
    }

    fn enqueue(&mut self, mut pending: Pending, names: &[String]) {
        let text = &pending.text;
        pending.shown = if names.is_empty() {
            text.clone()
        } else {
            format!("{text}\n· {}", names.join(" · "))
        };
        self.queued.push(pending);
        if self.status == ChatStatus::Ready {
            self.flush_queue();
        }
        self.save_log();
    }

    /// Stops what the agent is doing.
    pub fn cancel(&self) {
        self.conversation.questions().dismiss_all();
        self.conversation.cancel();
    }

    fn prompt(&mut self, p: Pending) {
        // A queued request begins a displayed turn only when it is actually dispatched.
        // Until then, later chunks still belong beside the current request.
        self.entries.push(Entry::You(p.shown));
        let on = self.path();
        if std::fs::canonicalize(&on).unwrap_or(on) != p.target {
            if let Err(e) = self.switch(
                &p.target,
                p.note.unwrap_or_else(|| "The open document changed".into()),
            ) {
                self.entries
                    .push(Entry::Error(format!("Message not sent: {e}")));
                self.save_log();
                return;
            }
        } else if let Some(note) = p.note {
            self.note = Some(match self.note.take() {
                Some(before) => format!("{before}\n\n{note}"),
                None => note,
            });
        }
        let text = match self.note.take() {
            Some(note) => format!("[{note}]\n\n{}", p.text),
            None => p.text,
        };
        let text = if self.told {
            text
        } else {
            format!("[{}]\n\n{text}", self.context)
        };
        self.told = true;
        self.status = ChatStatus::Busy;
        let s = self
            .conversation
            .session()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.turn = Some(TurnStart {
            depth: s.undo_depth(),
            project: s.project().clone(),
            workspace: s.workspace().map_or(0, |w| w.revision()),
            revision: s.revision(),
        });
        drop(s);
        // All the agent changes in one turn is one undo step. Images go only to an agent
        // that looks at them; one that does not gets their names.
        if p.images.is_empty() || self.images != Some(false) {
            self.conversation.request("AI: storyboard", text, p.images);
        } else {
            self.conversation.request(
                "AI: storyboard",
                format!(
                    "{text}\n\n({} image(s) were attached, but this agent does not take images.)",
                    p.images.len()
                ),
                Vec::new(),
            );
        }
    }

    /// The next waiting messages for one document, as one turn.
    fn flush_queue(&mut self) {
        while self.status == ChatStatus::Ready {
            let Some(pending) = next_pending(&mut self.queued) else {
                break;
            };
            self.prompt(pending);
        }
    }

    /// The turn ended: its changes are one undo step, said in a line when there are any.
    fn end_turn(&mut self) {
        self.conversation.end_group();
        let s = self
            .conversation
            .session()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(start) = self.turn.take() else {
            return;
        };
        let depth = s.undo_depth();
        if s.revision() == start.revision || depth <= start.depth {
            return;
        }
        let brand = s.workspace().map_or(0, |w| w.revision()) != start.workspace;
        let end = Box::new(s.project().clone());
        let label = if brand {
            "Brand changed"
        } else if s.project().storyboard != start.project.storyboard {
            "Storyboard changed"
        } else {
            "Video changed"
        };
        drop(s);
        self.turns.push(Turn {
            before: start.depth,
            after: depth,
            start: Box::new(start.project),
            end,
            brand,
        });
        self.entries.push(Entry::Changed {
            label: label.into(),
            turn: Some(self.turns.len() - 1),
            undone: false,
        });
    }

    /// Writes the conversation to its file, when it has one. A failed write is said in the
    /// conversation, once until a write succeeds.
    fn save_log(&mut self) {
        let Some(file) = &self.log else { return };
        let lines: Vec<serde_json::Value> = self
            .entries
            .iter()
            .map(entry_json)
            .chain(
                self.queued
                    .iter()
                    .map(|p| serde_json::json!({"queued": p.shown})),
            )
            .collect();
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                let text = serde_json::to_string_pretty(&lines).map_err(std::io::Error::other)?;
                // Atomic: a quit in the middle of a write leaves the last whole log, not a
                // truncated one that the next start would move aside as unreadable.
                motioon_model::bundle::write_atomic(file, text)
            });
        match written {
            Ok(()) => self.log_failed = false,
            Err(e) if !self.log_failed => {
                self.log_failed = true;
                self.entries.push(Entry::Error(format!(
                    "The conversation could not be saved: {e}"
                )));
            }
            Err(_) => {}
        }
    }

    /// Takes in what the agent did since the last call. `true` if anything changed.
    pub fn poll(&mut self) -> bool {
        let events = self.conversation.poll();
        self.take(events)
    }

    /// Waits until the agent does something or `deadline` passes, and takes it in (for a
    /// conversation with no screen calling [`ProjectChat::poll`]). `true` if anything changed.
    pub fn wait(&mut self, deadline: Instant) -> bool {
        let Some(first) = self.conversation.next(deadline) else {
            return false;
        };
        let mut events = vec![first];
        events.extend(self.conversation.poll());
        self.take(events)
    }

    fn take(&mut self, events: Vec<AgentEvent>) -> bool {
        let changed = !events.is_empty();
        for ev in events {
            if Entry::take_in(&mut self.entries, &ev) {
                continue;
            }
            match ev {
                AgentEvent::Ready { images, .. } => {
                    self.status = ChatStatus::Ready;
                    self.images = Some(images);
                    self.flush_queue();
                }
                AgentEvent::Options(options) => self.options = options,
                AgentEvent::TurnEnded { .. } => {
                    self.conversation.questions().dismiss_all();
                    self.end_turn();
                    self.status = ChatStatus::Ready;
                    self.flush_queue();
                }
                AgentEvent::Error(e) => {
                    self.entries.push(Entry::Error(e.clone()));
                    // A failed prompt also emits TurnEnded. Advancing here would start
                    // a queued turn, then end that new turn on the old one's event.
                    if self.status == ChatStatus::Starting {
                        self.status = ChatStatus::Failed(e);
                    }
                }
                AgentEvent::Exited => {
                    self.conversation.questions().dismiss_all();
                    self.end_turn();
                    self.status = ChatStatus::Failed("the agent stopped".into());
                }
                _ => {}
            }
        }
        if changed {
            self.save_log();
        }
        changed
    }
}

/// A line of the chat as it is kept on disk.
fn entry_json(e: &Entry) -> serde_json::Value {
    use serde_json::json;
    match e {
        Entry::You(t) => json!({"you": t}),
        Entry::Agent(t) => json!({"agent": t}),
        Entry::Error(t) => json!({"error": t}),
        Entry::Tool {
            name,
            title,
            status,
            ..
        } => {
            json!({"tool": title, "name": name, "failed": *status == ToolStatus::Failed})
        }
        Entry::Changed { label, undone, .. } => json!({"changed": label, "undone": undone}),
    }
}

/// `text` cut to at most `n` characters, at a character boundary.
fn short(text: &str, n: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}

/// The lines of the conversation kept in `file`: `None` when there is none, an error when
/// it can't be read.
fn parse_log(file: &Path) -> Option<Result<Vec<serde_json::Value>, String>> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => return Some(Err(e.to_string())),
    };
    Some(serde_json::from_str(&text).map_err(|e| e.to_string()))
}

/// The conversation kept in `file` (none when there is no file). One that can't be read is a
/// single error line saying so.
pub fn read_log(file: &Path) -> Vec<Entry> {
    let lines = match parse_log(file) {
        None => return Vec::new(),
        Some(Ok(lines)) => lines,
        Some(Err(e)) => {
            return vec![Entry::Error(format!(
                "An earlier conversation could not be read: {e}"
            ))];
        }
    };
    let s = |v: &serde_json::Value| v.as_str().map(str::to_string);
    lines
        .iter()
        .filter_map(|l| {
            Some(if let Some(t) = l.get("you").and_then(s) {
                Entry::You(t)
            } else if let Some(t) = l.get("agent").and_then(s) {
                Entry::Agent(t)
            } else if let Some(t) = l.get("error").and_then(s) {
                Entry::Error(t)
            } else if let Some(t) = l.get("queued").and_then(s) {
                Entry::Error(format!("Unsent queued request: {t}"))
            } else if let Some(t) = l.get("tool").and_then(s) {
                let failed = l.get("failed").and_then(|v| v.as_bool()).unwrap_or(false);
                Entry::Tool {
                    id: String::new(),
                    // A line written before names were kept: the tool whose words it has.
                    name: l.get("name").and_then(s).or_else(|| {
                        motioon_mcp::tools::TOOLS
                            .iter()
                            .find(|tool| tool.done == t)
                            .map(|tool| tool.name.to_string())
                    }),
                    title: t,
                    status: if failed {
                        ToolStatus::Failed
                    } else {
                        ToolStatus::Done
                    },
                }
            } else {
                let label = l.get("changed").and_then(s)?;
                Entry::Changed {
                    label,
                    turn: None,
                    undone: l.get("undone").and_then(|v| v.as_bool()).unwrap_or(false),
                }
            })
        })
        .collect()
}

/// What a tool call is shown as: "mcp__motioon__write_storyboard" → "Wrote the storyboard"
/// (the words of motioon's tool catalog); another tool by its own title.
pub fn tool_label(title: &str) -> String {
    match motioon_agent::motioon_tool(title) {
        Some(name) => tool_done(name),
        None => title.trim().to_string(),
    }
}

/// What a call of the motioon tool `name` is shown as (a tool the catalog does not know, by
/// its name in words).
pub fn tool_done(name: &str) -> String {
    motioon_mcp::tools::tool(name).map_or_else(|| name.replace('_', " "), |t| t.done.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_messages_keep_their_document_and_order() {
        let message = |target: &str, text: &str| Pending {
            text: text.into(),
            shown: text.into(),
            images: Vec::new(),
            target: target.into(),
            note: Some(format!("On {target}")),
        };
        let mut queue = vec![
            message("edit-a", "First on A"),
            message("edit-a", "More on A"),
            message("edit-b", "Then B"),
            message("edit-a", "Back to A"),
        ];
        let first = next_pending(&mut queue).unwrap();
        assert_eq!(first.target, PathBuf::from("edit-a"));
        assert_eq!(first.text, "First on A\n\nMore on A");
        assert_eq!(first.shown, "First on A\n\nMore on A");
        assert_eq!(first.note.as_deref(), Some("On edit-a"));
        let second = next_pending(&mut queue).unwrap();
        assert_eq!(second.target, PathBuf::from("edit-b"));
        assert_eq!(second.text, "Then B");
        let third = next_pending(&mut queue).unwrap();
        assert_eq!(third.target, PathBuf::from("edit-a"));
        assert_eq!(third.text, "Back to A");
        assert!(next_pending(&mut queue).is_none());
    }

    #[test]
    fn a_kept_conversation_reads_back_line_by_line() {
        let dir = std::env::temp_dir().join(format!("motioon-chatlog-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("1-workspace.json");
        let entries = [
            Entry::You("Make it 10s".into()),
            Entry::Tool {
                id: "1".into(),
                name: Some("edit_storyboard".into()),
                title: "Changed the storyboard".into(),
                status: ToolStatus::Done,
            },
            Entry::Agent("Done.".into()),
            Entry::Changed {
                label: "Storyboard changed".into(),
                turn: Some(0),
                undone: true,
            },
        ];
        let lines: Vec<serde_json::Value> = entries.iter().map(entry_json).collect();
        std::fs::write(&file, serde_json::to_string(&lines).unwrap()).unwrap();
        let back = read_log(&file);
        assert_eq!(back.len(), 4);
        assert_eq!(back[0], Entry::You("Make it 10s".into()));
        // A change read back cannot be undone from the file: its turn is gone.
        assert_eq!(
            back[3],
            Entry::Changed {
                label: "Storyboard changed".into(),
                turn: None,
                undone: true
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_log_that_cant_be_read_reads_back_as_one_line_saying_so() {
        let dir = std::env::temp_dir().join(format!("motioon-bad-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("conversation.json");
        assert_eq!(read_log(&file), Vec::new(), "no file: no conversation");
        std::fs::write(&file, "[{\"you\": ").unwrap();
        let back = read_log(&file);
        assert!(
            matches!(back.as_slice(), [Entry::Error(e)] if e.starts_with("An earlier conversation could not be read")),
            "{back:?}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn queued_words_read_back_as_unsent_after_the_app_closes() {
        let dir = std::env::temp_dir().join(format!("motioon-queued-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("conversation.json");
        std::fs::write(&file, r#"[{"you":"Current request"},{"agent":"Working"},{"queued":"Make the next scene brighter"}]"#).unwrap();
        let back = read_log(&file);
        assert_eq!(
            back,
            vec![
                Entry::You("Current request".into()),
                Entry::Agent("Working".into()),
                Entry::Error("Unsent queued request: Make the next scene brighter".into())
            ]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A session on a copy of the test project, and a turn of two changes in it.
    fn turn_in_a_session() -> (Session, Turn, std::path::PathBuf) {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("motioon-undo-turn-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/project.json");
        std::fs::copy(src, dir.join("project.json")).unwrap();
        let mut s = Session::open(&dir).unwrap();
        let set = |v: &str| motioon_model::Command::SetLayerValue {
            layer: "title".into(),
            path: "text".into(),
            value: serde_json::json!(v),
        };
        let (before, start) = (s.undo_depth(), s.project().clone());
        s.begin_group("AI: storyboard");
        s.execute("a", vec![set("A")]).unwrap();
        s.execute("b", vec![set("B")]).unwrap();
        s.end_group();
        let turn = Turn {
            before,
            after: s.undo_depth(),
            start: Box::new(start),
            end: Box::new(s.project().clone()),
            brand: false,
        };
        (s, turn, dir)
    }

    #[test]
    fn a_turn_is_undone_by_its_steps() {
        let (mut s, t, dir) = turn_in_a_session();
        undo_turn_in(&mut s, &t).unwrap();
        assert_eq!(s.project(), &*t.start);
        assert_eq!(s.undo_depth(), t.before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_turn_whose_steps_no_longer_add_up_is_undone_by_its_document() {
        let (mut s, mut t, dir) = turn_in_a_session();
        // As when a reload split the turn's group, or another step was counted after it.
        t.after += 1;
        undo_turn_in(&mut s, &t).unwrap();
        assert_eq!(s.project(), &*t.start);
        assert_eq!(
            &motioon_model::Project::load(&dir, None).unwrap(),
            &*t.start
        );
        // Undoing that brings the turn back.
        s.undo().unwrap();
        assert_eq!(s.project(), &*t.end);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_turn_changed_after_is_not_undone() {
        let (mut s, t, dir) = turn_in_a_session();
        let set = motioon_model::Command::SetLayerValue {
            layer: "title".into(),
            path: "text".into(),
            value: serde_json::json!("C"),
        };
        s.execute("c", vec![set]).unwrap();
        let now = s.project().clone();
        let e = undo_turn_in(&mut s, &t).unwrap_err();
        assert!(e.contains("changed after it"), "{e}");
        assert_eq!(s.project(), &now);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tool_calls_read_as_what_they_do() {
        assert_eq!(
            tool_label("mcp__motioon__write_storyboard"),
            "Wrote the storyboard"
        );
        assert_eq!(
            tool_label("mcp__motioon__check_layout"),
            "Checked the layout"
        );
        // Codex's names read the same.
        assert_eq!(
            tool_label("mcp.motioon.get_workspace"),
            "Read the workspace"
        );
        assert_eq!(
            tool_label("mcp.motioon_session.analyze_beats"),
            "Analyzed the beats"
        );
        // Another tool reads as its own title.
        assert_eq!(tool_label("Read file 'notes.txt'"), "Read file 'notes.txt'");
    }
}
