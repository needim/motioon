//! Assistant panel: chat with the user's Claude / Codex (over ACP).
//!
//! All changes the agent makes during a turn are collected into a single undo step.

use crate::focus::FocusItem as _;
use crate::focus::MenuTrap as _;
use crate::theme;
use crate::theme::Appear as _;
use std::time::Instant;

use gpui::{
    AnyElement, Context, Entity, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ScrollHandle, Window, div, prelude::*, px,
};
use motioon_agent::{AgentEvent, AgentKind, MODEL, PermissionChoice, StopReason, ToolStatus};
use motioon_production::conversation::Conversation;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::editor::Editor;

/// Where popups open: the last measured places of their triggers (key: trigger id), so a
/// popover is drawn in the right place on the frame it opens with no waiting for
/// measurement; and how many draws in a row the place of a `popup_at` has not been measured.
#[derive(Default)]
pub struct Popups {
    pub triggers: std::rc::Rc<
        std::cell::RefCell<std::collections::HashMap<String, gpui::Bounds<gpui::Pixels>>>,
    >,
    waits: std::cell::Cell<u8>,
}
use crate::focus::KitNoTabs as _;
use gpui_kit::component::input::TextareaState;
use motioon_model::LockExt;

/// A layer that was selected when a message was sent (shown as a chip on the message).
#[derive(Clone, Serialize, Deserialize)]
pub struct SentLayer {
    pub name: String,
    pub icon: String,
    /// The layer's id: clicking the chip selects it (absent in chats saved before).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

pub enum ChatItem {
    /// The agent's adapter is not installed: a card with Install (not saved with the chat).
    NotInstalled(AgentKind),
    /// The user's message, the layers selected when it was sent, and the images attached
    /// to it (paths in the project bundle, `chat/attachments/…`).
    User(String, Vec<SentLayer>, Vec<String>),
    Assistant(String),
    Tool {
        id: String,
        title: String,
        status: ToolStatus,
        /// Images in its result (a frame, a contact sheet), saved in the bundle
        /// (`chat/frames/…`).
        images: Vec<String>,
    },
    /// Permission request for a non-motioon tool; options are shown until it is answered.
    Permission {
        id: u64,
        title: String,
        choices: Vec<PermissionChoice>,
        /// The answer given: (option name, whether it was allowed).
        answer: Option<(String, bool)>,
    },
    Info(String),
    Error(String),
    /// The agent's thinking stream (timed, expandable).
    Thinking {
        text: String,
        started: Instant,
        ended: Option<Instant>,
        open: bool,
    },
    /// Turn summary: duration, tool count and undo label.
    TurnDone {
        secs: f32,
        tools: usize,
        cancelled: bool,
        label: String,
    },
}

#[derive(Clone, PartialEq)]
pub enum AgentStatus {
    Off,
    Starting,
    Ready(String),
    Busy,
    Failed(String),
}

/// Context used and its size (tokens), and the session's cost so far (amount, currency).
pub type Usage = (u64, u64, Option<(f64, String)>);

pub struct Assistant {
    pub kind: AgentKind,
    pub agent: Option<Conversation>,
    pub status: AgentStatus,
    pub chat: Vec<ChatItem>,
    pub models: Option<(String, Vec<(String, String)>)>,
    /// A message waiting for the agent to be ready, with its images.
    pub pending: Option<(String, Vec<motioon_agent::PromptImage>)>,
    /// Images attached to the message being written (paths in the bundle).
    pub attachments: Vec<PathBuf>,
    /// Whether the connected agent takes images (`None` before it is ready).
    pub images_ok: Option<bool>,
    /// The agent's plan for the current turn (kept until the next message).
    pub plan: Vec<(String, motioon_agent::PlanStatus)>,
    /// The agent's slash commands: name and what it does.
    pub commands: Vec<(String, String)>,
    /// Context used and its size (tokens), and the session's cost so far.
    pub usage: Option<Usage>,
    /// Questions an agent is waiting on (`ask_user`), oldest first.
    pub questions: Vec<motioon_mcp::Question>,
    pub input: Entity<TextareaState>,
    pub scroll: ScrollHandle,
    /// Text selection in the chat (drag / double / triple click, ⌘C).
    pub text_sel: crate::text_select::TextSel,
    pub models_open: bool,
    turn_started: Option<Instant>,
    /// This turn's undo label ("AI: …").
    turn_label: String,
    /// Tool groups the user collapsed/expanded (index of the group's first item).
    pub toggled_groups: std::collections::HashSet<usize>,
    /// The agent session id (saved so it can be resumed when the project is reopened).
    pub session_id: Option<String>,
    /// Other agents' sessions (agent id → session id): kept when switching between agents.
    pub other_sessions: std::collections::HashMap<String, String>,
    /// File the chat is saved to (`chat/history.json` in the project bundle).
    pub history_file: Option<PathBuf>,
    /// The last write of the chat failed (and was said): said again only after one succeeds.
    save_failed: bool,
    /// If the previous session couldn't be resumed, a summary of the history is added to the next message.
    inject_history: bool,
    /// Whether the provider (Claude/Codex) menu is open (the model menu's is `models_open`).
    pub provider_menu: bool,
    /// The agent whose adapter is being installed (Install on the not-installed card).
    pub installing: Option<AgentKind>,
    /// The not-installed card's "run it yourself" is open.
    pub install_manual: bool,
    /// Whether the chat history menu is open.
    pub history_menu: bool,
}

impl Assistant {
    pub fn dismiss_menu(&mut self) -> bool {
        for open in [
            &mut self.models_open,
            &mut self.provider_menu,
            &mut self.history_menu,
        ] {
            if std::mem::take(open) {
                return true;
            }
        }
        false
    }

    pub fn new(input: Entity<TextareaState>) -> Self {
        Self {
            kind: AgentKind::Claude,
            agent: None,
            status: AgentStatus::Off,
            chat: Vec::new(),
            models: None,
            pending: None,
            attachments: Vec::new(),
            images_ok: None,
            plan: Vec::new(),
            commands: Vec::new(),
            usage: None,
            questions: Vec::new(),
            input,
            scroll: ScrollHandle::new(),
            text_sel: Default::default(),
            models_open: false,
            turn_started: None,
            turn_label: String::new(),
            toggled_groups: Default::default(),
            session_id: None,
            other_sessions: Default::default(),
            history_file: None,
            save_failed: false,
            inject_history: false,
            history_menu: false,
            provider_menu: false,
            installing: None,
            install_manual: false,
        }
    }

    /// Loads the saved chat (starts empty if none).
    pub fn load_history(&mut self, bundle: Option<PathBuf>) {
        let Some(file) =
            bundle.map(|b| b.join(motioon_model::bundle::CHAT_DIR).join("history.json"))
        else {
            return;
        };
        self.load_history_file(file);
    }

    fn load_history_file(&mut self, file: PathBuf) {
        // A saved chat that does not read is not written over by the next save: it is kept
        // aside, and the chat says where.
        if let Some(moved) = set_aside_if_unreadable(&file) {
            match moved {
                Ok(aside) => self.chat.push(ChatItem::Error(format!(
                    "The saved chat could not be read: it is kept as {}",
                    aside.display()
                ))),
                Err(e) => {
                    self.chat.push(ChatItem::Error(format!(
                        "The saved chat could not be read, and this chat is not saved: {e}"
                    )));
                    return;
                }
            }
        }
        if let Some((kind, session, others, chat)) = read_history(&file) {
            if let Some(kind) = kind {
                self.kind = kind;
            }
            self.session_id = session;
            self.other_sessions = others;
            self.chat = chat;
            if !self.chat.is_empty() {
                self.scroll.scroll_to_bottom();
            }
        }
        self.history_file = Some(file);
    }

    /// Archived chats (for the history menu).
    pub fn archived(&self) -> Vec<ArchivedChat> {
        self.history_file
            .as_deref()
            .map(list_archive)
            .unwrap_or_default()
    }

    /// Writes the chat to the project bundle (deletes the file if empty). The error says
    /// which file was not written.
    pub fn save_history(&self) -> Result<(), String> {
        let Some(file) = &self.history_file else {
            return Ok(());
        };
        write_history(
            file,
            self.kind,
            self.session_id.as_deref(),
            &self.other_sessions,
            &self.chat,
        )
        .map_err(|e| format!("The chat was not saved: {}: {e}", file.display()))
    }

    /// Closes unanswered permission requests as "cancelled" (the turn stopped or the agent closed).
    fn close_permissions(&mut self) {
        for item in &mut self.chat {
            if let ChatItem::Permission { answer, .. } = item
                && answer.is_none()
            {
                *answer = Some(("Cancelled".into(), false));
            }
        }
    }

    /// Short transcript of the previous conversation (as context for a session that couldn't be resumed).
    fn transcript(&self) -> String {
        transcript(&self.chat)
    }

    pub(crate) fn push(&mut self, item: ChatItem) {
        // Thinking ended: something else arrived.
        if !matches!(item, ChatItem::Thinking { .. }) {
            self.end_thinking();
        }
        self.chat.push(item);
        self.scroll.scroll_to_bottom();
    }

    fn end_thinking(&mut self) {
        if let Some(ChatItem::Thinking { ended, .. }) = self.chat.last_mut()
            && ended.is_none()
        {
            *ended = Some(Instant::now());
        }
    }
}

/// Short transcript of the conversation: excluding the last user message, the newest ~6000 characters.
fn transcript(chat: &[ChatItem]) -> String {
    // Excluding the last user message (the one being sent now).
    let upto = chat
        .iter()
        .rposition(|i| matches!(i, ChatItem::User(..)))
        .unwrap_or(chat.len());
    let mut lines: Vec<String> = chat[..upto]
        .iter()
        .filter_map(|i| match i {
            ChatItem::User(t, ..) => {
                Some(format!("User: {}", t.chars().take(600).collect::<String>()))
            }
            ChatItem::Assistant(t) => Some(format!(
                "Assistant: {}",
                t.chars().take(600).collect::<String>()
            )),
            _ => None,
        })
        .collect();
    let mut total = 0;
    let mut keep = Vec::new();
    while let Some(l) = lines.pop() {
        total += l.len();
        if total > 6000 {
            break;
        }
        keep.push(l);
    }
    keep.reverse();
    keep.join("\n")
}

// No longer shown; kept so these notes are dropped from older saved chats.
const LOADED_INFO: &str = "Previous chat loaded.";
const RESUMED_INFO: &str = "Previous session resumed.";
const NOT_RESUMED_INFO: &str = "Couldn't resume the previous session; a summary of the conversation will be sent with your next message.";

/// A saved chat: its agent, its session id, the other agents' sessions and its items.
type History = (
    Option<AgentKind>,
    Option<String>,
    std::collections::HashMap<String, String>,
    Vec<ChatItem>,
);

/// The agent a saved chat names: by its id, or by its label in chats saved before ids.
fn saved_agent(name: &str) -> Option<AgentKind> {
    name.parse()
        .ok()
        .or_else(|| AgentKind::ALL.into_iter().find(|k| k.label() == name))
}

fn read_history(file: &std::path::Path) -> Option<History> {
    let saved: SavedChat = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let kind = saved_agent(&saved.agent);
    let others = saved
        .other_sessions
        .into_iter()
        .map(|(agent, session)| match saved_agent(&agent) {
            Some(kind) => (kind.id().to_string(), session),
            None => (agent, session),
        })
        .collect();
    let chat = saved
        .items
        .into_iter()
        // Tool-less turn summaries and startup notes from old saves are not shown.
        .filter(|i| match i {
            SavedItem::TurnDone {
                tools: 0,
                cancelled: false,
                ..
            } => false,
            SavedItem::Info { text } => {
                ![LOADED_INFO, RESUMED_INFO, NOT_RESUMED_INFO].contains(&text.as_str())
            }
            _ => true,
        })
        .map(SavedItem::into_item)
        .collect();
    Some((kind, saved.session_id, others, chat))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// An archived chat (a row in the history menu).
#[derive(Clone, Debug, PartialEq)]
pub struct ArchivedChat {
    /// File name (without extension): `chat/archive/<id>.json`.
    pub id: String,
    pub title: String,
    pub messages: usize,
    pub updated: u64,
}

/// Archive folder next to the active chat file.
fn archive_dir(history: &std::path::Path) -> Option<PathBuf> {
    Some(history.parent()?.join("archive"))
}

/// Moves the active chat to the archive; returns its id in the archive, or `None` when there
/// is no chat to move. On an error the chat stays where it is.
fn archive_current(history: &std::path::Path) -> std::io::Result<Option<String>> {
    if !history.is_file() {
        return Ok(None);
    }
    let Some(dir) = archive_dir(history) else {
        return Ok(None);
    };
    std::fs::create_dir_all(&dir)?;
    let mut millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    // A rename replaces a file already there: two archives in one millisecond get two names.
    while dir.join(format!("{millis}.json")).exists() {
        millis += 1;
    }
    let id = format!("{millis}");
    std::fs::rename(history, dir.join(format!("{id}.json")))?;
    Ok(Some(id))
}

/// Moves a chat file that is there but does not read to a name of its own beside it
/// (`history.unreadable.json`, numbered when taken); `None` when there is nothing to move.
fn set_aside_if_unreadable(file: &std::path::Path) -> Option<std::io::Result<PathBuf>> {
    (file.exists() && read_history(file).is_none()).then(|| motioon_model::bundle::set_aside(file))
}

/// Makes the archived chat `id` the active one, the active one archived first. When the
/// active chat cannot be archived, nothing is moved.
fn open_archived_file(history: &std::path::Path, id: &str) -> std::io::Result<()> {
    let src = archive_dir(history)
        .map(|d| d.join(format!("{id}.json")))
        .filter(|src| src.is_file())
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no archived chat {id}"),
            )
        })?;
    archive_current(history)?;
    std::fs::rename(&src, history)
}

/// Archived chats, newest first.
fn list_archive(history: &std::path::Path) -> Vec<ArchivedChat> {
    let Some(dir) = archive_dir(history) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<ArchivedChat> = entries
        .filter_map(|e| {
            let path = e.ok()?.path();
            if path.extension()? != "json" {
                return None;
            }
            let id = path.file_stem()?.to_str()?.to_string();
            let saved: SavedChat =
                serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            let title = saved
                .items
                .iter()
                .find_map(|i| match i {
                    SavedItem::User { text, .. } => {
                        Some(text.lines().next().unwrap_or("").to_string())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| "Untitled chat".into());
            let messages = saved
                .items
                .iter()
                .filter(|i| matches!(i, SavedItem::User { .. } | SavedItem::Assistant { .. }))
                .count();
            Some(ArchivedChat {
                id,
                title,
                messages,
                updated: saved.updated,
            })
        })
        .collect();
    out.sort_by(|a, b| b.updated.cmp(&a.updated).then(b.id.cmp(&a.id)));
    out
}

/// "just now", "5 min ago", "3 h ago", "2 d ago"…
pub fn ago(secs: u64) -> String {
    let d = now_secs().saturating_sub(secs);
    match d {
        _ if secs == 0 => String::new(),
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", d / 60),
        3600..86_400 => format!("{} h ago", d / 3600),
        86_400..604_800 => format!("{} d ago", d / 86_400),
        _ => format!("{} w ago", d / 604_800),
    }
}

/// Writes the chat atomically; deletes the file if there are no items to save.
fn write_history(
    file: &std::path::Path,
    kind: AgentKind,
    session: Option<&str>,
    others: &std::collections::HashMap<String, String>,
    chat: &[ChatItem],
) -> std::io::Result<()> {
    let items: Vec<SavedItem> = chat.iter().filter_map(SavedItem::from_item).collect();
    if items.is_empty() {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let saved = SavedChat {
        agent: kind.id().to_string(),
        session_id: session.map(str::to_string),
        other_sessions: others.clone(),
        updated: now_secs(),
        items,
    };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(&saved).map_err(std::io::Error::other)?;
    motioon_model::bundle::write_atomic(file, text)
}

/// Chat stored in the project bundle (`chat/history.json`).
#[derive(Serialize, Deserialize)]
struct SavedChat {
    /// The agent's id (`AgentKind::id`; its label in chats saved before), and the other
    /// agents' sessions by the same.
    agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    other_sessions: std::collections::HashMap<String, String>,
    /// Time of the last save (Unix seconds): sorting and "… ago" in the history menu.
    #[serde(default)]
    updated: u64,
    items: Vec<SavedItem>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum SavedItem {
    User {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        layers: Vec<SentLayer>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<String>,
    },
    Assistant {
        text: String,
    },
    Tool {
        title: String,
        ok: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<String>,
    },
    Permission {
        title: String,
        answer: String,
        allowed: bool,
    },
    Info {
        text: String,
    },
    Error {
        text: String,
    },
    Thinking {
        text: String,
        secs: f32,
    },
    TurnDone {
        secs: f32,
        tools: usize,
        cancelled: bool,
    },
}

impl SavedItem {
    fn from_item(item: &ChatItem) -> Option<Self> {
        Some(match item {
            ChatItem::User(t, layers, images) => SavedItem::User {
                text: t.clone(),
                layers: layers.clone(),
                images: images.clone(),
            },
            ChatItem::Assistant(t) => SavedItem::Assistant { text: t.clone() },
            ChatItem::Tool {
                title,
                status,
                images,
                ..
            } => SavedItem::Tool {
                title: title.clone(),
                ok: !matches!(status, ToolStatus::Failed),
                images: images.clone(),
            },
            ChatItem::Permission { title, answer, .. } => {
                let (answer, allowed) = answer.clone().unwrap_or(("Not answered".into(), false));
                SavedItem::Permission {
                    title: title.clone(),
                    answer,
                    allowed,
                }
            }
            // Open-specific info notes are not saved (they are re-added on every open).
            ChatItem::Info(t)
                if [LOADED_INFO, RESUMED_INFO, NOT_RESUMED_INFO].contains(&t.as_str()) =>
            {
                return None;
            }
            ChatItem::Info(t) => SavedItem::Info { text: t.clone() },
            ChatItem::NotInstalled(_) => return None,
            ChatItem::Error(t) => SavedItem::Error { text: t.clone() },
            ChatItem::Thinking {
                text,
                started,
                ended,
                ..
            } => SavedItem::Thinking {
                text: text.clone(),
                secs: ended
                    .unwrap_or_else(Instant::now)
                    .duration_since(*started)
                    .as_secs_f32(),
            },
            ChatItem::TurnDone {
                secs,
                tools,
                cancelled,
                ..
            } => SavedItem::TurnDone {
                secs: *secs,
                tools: *tools,
                cancelled: *cancelled,
            },
        })
    }

    fn into_item(self) -> ChatItem {
        match self {
            SavedItem::User {
                text,
                layers,
                images,
            } => ChatItem::User(text, layers, images),
            SavedItem::Assistant { text } => ChatItem::Assistant(text),
            SavedItem::Tool { title, ok, images } => ChatItem::Tool {
                id: String::new(),
                images,
                title,
                status: if ok {
                    ToolStatus::Done
                } else {
                    ToolStatus::Failed
                },
            },
            SavedItem::Permission {
                title,
                answer,
                allowed,
            } => ChatItem::Permission {
                id: 0,
                title,
                choices: Vec::new(),
                answer: Some((answer, allowed)),
            },
            SavedItem::Info { text } => ChatItem::Info(text),
            SavedItem::Error { text } => ChatItem::Error(text),
            SavedItem::Thinking { text, secs } => {
                let now = Instant::now();
                ChatItem::Thinking {
                    text,
                    started: now - std::time::Duration::from_secs_f32(secs.max(0.0)),
                    ended: Some(now),
                    open: false,
                }
            }
            // There is no undo history in a new session: the label is empty, "Undo" doesn't show.
            SavedItem::TurnDone {
                secs,
                tools,
                cancelled,
            } => ChatItem::TurnDone {
                secs,
                tools,
                cancelled,
                label: String::new(),
            },
        }
    }
}

/// Codex writes some of its warnings into the message text; don't show them in the chat.
fn clean(text: &str) -> String {
    text.lines()
        .filter(|l| !l.trim_start().starts_with("Warning:"))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn connection_error(text: &str) -> bool {
    text.starts_with("Incoming transport closed:")
        || text.starts_with("Internal error: \"Process exited with")
}

impl Editor {
    /// The agent's adapter is not installed: what Install does (the package, the folder) and,
    /// for whoever prefers it, the command to run instead.
    fn not_installed_card(&self, kind: AgentKind, cx: &mut Context<Self>) -> AnyElement {
        let support = motioon_model::bundle::app_support_dir().unwrap_or_default();
        let plan = motioon_agent::InstallPlan::new(kind, &support);
        let busy = self.assistant.installing == Some(kind);
        let open = self.assistant.install_manual;
        // Framed, not filled: the Install button keeps its own fill against it.
        div()
            .mt(px(8.))
            .p(px(12.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .rounded(px(theme::RADIUS))
            .border_1()
            .border_color(theme::border())
            .child(
                div()
                    .text_size(px(theme::TEXT_SM))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::fg())
                    .child(format!("{} isn't installed yet", kind.label())),
            )
            .child(
                div()
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::muted())
                    .child(format!(
                        "motioon talks to it through a small adapter, {}.",
                        plan.package
                    )),
            )
            .child(
                theme::labelled_button(
                    "assistant-install",
                    "arrow-down-to-line",
                    if busy {
                        "Installing…".to_string()
                    } else {
                        format!("Install {}", kind.label())
                    },
                    !busy,
                )
                .tooltip(format!(
                    "Runs npm install --omit=optional --save-exact {} in {}",
                    plan.spec(),
                    plan.folder.display()
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.install_adapter(kind, cx);
                    cx.notify();
                })),
            )
            .child(crate::ui::disclosure(
                "assistant-install-manual",
                "Run it yourself",
                open,
                |this, _| this.assistant.install_manual = !this.assistant.install_manual,
                if open {
                    vec![
                        div()
                            .p(px(8.))
                            .rounded(px(theme::RADIUS))
                            .bg(theme::card())
                            .map(theme::num)
                            .text_size(px(11.5))
                            .text_color(theme::fg2())
                            .child(plan.command())
                            .into_any_element(),
                    ]
                } else {
                    Vec::new()
                },
                cx,
            ))
            .into_any_element()
    }

    /// Installs `kind`'s adapter in the background (on the person's click only), then takes
    /// the card away; a failure is said in the chat in npm's words.
    fn install_adapter(&mut self, kind: AgentKind, cx: &mut Context<Self>) {
        if self.assistant.installing.is_some() {
            return;
        }
        let Some(support) = motioon_model::bundle::app_support_dir() else {
            self.assistant
                .push(ChatItem::Error("Couldn't install: no home folder".into()));
            return;
        };
        self.assistant.installing = Some(kind);
        let plan = motioon_agent::InstallPlan::new(kind, &support);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { plan.run() })
                .await;
            this.update(cx, |this, cx| {
                this.assistant.installing = None;
                match result {
                    Ok(()) => {
                        this.assistant
                            .chat
                            .retain(|i| !matches!(i, ChatItem::NotInstalled(_)));
                        this.assistant.push(ChatItem::Info(format!(
                            "{} is installed: send a message to start",
                            kind.label()
                        )));
                    }
                    Err(e) => this
                        .assistant
                        .push(ChatItem::Error(format!("Couldn't install: {e}"))),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Right side of the tab row (on the assistant tab): chat history and new chat.
    pub fn assistant_header_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        // Icon only in a narrow panel (to leave room for the tabs).
        let compact = self.panes.right < 390.0;
        let new_chat = if compact {
            theme::icon_button("new-chat", "plus", "New chat", true)
        } else {
            theme::labelled_button("new-chat", "plus", "New chat", true)
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.history_button(cx))
            .child(
                new_chat
                    .relative()
                    .child(crate::debug_control::target("assistant-new-chat"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.new_chat();
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// An agent's status dot color and short status (empty if not selected).
    fn provider_state(&self, kind: AgentKind) -> (gpui::Rgba, &'static str) {
        if kind != self.assistant.kind {
            return (theme::faint(), "");
        }
        match self.assistant.status {
            AgentStatus::Ready(_) => (theme::success(), "connected"),
            AgentStatus::Busy => (theme::accent(), "working"),
            AgentStatus::Starting => (theme::accent(), "connecting…"),
            AgentStatus::Failed(_) => (theme::danger_text(), "couldn't connect"),
            AgentStatus::Off => (theme::faint(), "not connected"),
        }
    }

    /// `popup_menu` opening above its trigger, aligned to its left edge (the pickers below
    /// the chat box, the undo history in the canvas footer).
    pub(crate) fn upward_menu(
        &self,
        id: impl Into<gpui::SharedString>,
        trigger: impl IntoElement,
        rows: Option<Vec<AnyElement>>,
        width: f32,
        set_open: impl Fn(&mut Editor, bool, &mut Context<Editor>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Popover {
        let id = id.into();
        let menu =
            rows.map(|rows| self.menu_box(&id, rows, gpui::size(px(width), px(320.)), false, cx));
        self.menu_popover(&id, trigger, menu, false, set_open, cx)
    }

    /// Dropdown opened from `trigger`, below it and aligned to its right edge. `rows` is
    /// `None` while it is closed; `set_open` keeps the owner's state in step with the
    /// trigger, a press outside and Escape. `id` is unique per trigger: the popover's state
    /// is kept under it.
    pub(crate) fn popup_menu(
        &self,
        id: impl Into<gpui::SharedString>,
        trigger: impl IntoElement,
        rows: Option<Vec<AnyElement>>,
        width: f32,
        set_open: impl Fn(&mut Editor, bool, &mut Context<Editor>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Popover {
        self.popup_menu_sized(
            id,
            trigger,
            rows,
            gpui::size(px(width), px(320.)),
            set_open,
            cx,
        )
    }

    /// `popup_menu` with a height limit of its own: `size` is its width and the height past
    /// which it scrolls (a dropdown's list under the dropdown, as wide as it: the width from
    /// `menu_width`).
    pub(crate) fn popup_menu_sized(
        &self,
        id: impl Into<gpui::SharedString>,
        trigger: impl IntoElement,
        rows: Option<Vec<AnyElement>>,
        size: gpui::Size<gpui::Pixels>,
        set_open: impl Fn(&mut Editor, bool, &mut Context<Editor>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Popover {
        let id = id.into();
        let menu = rows.map(|rows| self.menu_box(&id, rows, size, true, cx));
        self.menu_popover(&id, trigger, menu, true, set_open, cx)
    }

    /// The box of a dropdown: its rows, scrolled past `size.height`.
    fn menu_box(
        &self,
        id: &gpui::SharedString,
        rows: Vec<AnyElement>,
        size: gpui::Size<gpui::Pixels>,
        below: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Tab and the arrows stay among its rows (those made `focus_item`).
        let container = self.focus_items.container(id.clone(), cx);
        div()
            .id(id.clone())
            .menu_trap(id.clone(), &container)
            .w(size.width)
            .max_h(size.height)
            .overflow_y_scroll()
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .child(theme::menu_rows(rows))
            .popup_in(gpui::SharedString::from(format!("{id}-in")), below)
            .into_any_element()
    }

    /// The popover a dropdown opens in: below `trigger` aligned to its right edge, or above
    /// it aligned to its left edge.
    fn menu_popover(
        &self,
        id: &gpui::SharedString,
        trigger: impl IntoElement,
        menu: Option<AnyElement>,
        below: bool,
        set_open: impl Fn(&mut Editor, bool, &mut Context<Editor>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::Popover {
        let editor = cx.entity().downgrade();
        // Opened, the focus goes to the menu's own box (a trap), not to the popover's: when a
        // choice takes the trigger away with the menu (Background media: the dropdown gives
        // way to the chosen image), the popover is not drawn again to give the focus back, and
        // the trap's clearing does it instead. Held by the popover's handle, the focus would
        // stay on nothing and ⌘Z and the shortcuts would not reach the window.
        let container = self.focus_items.container(id.clone(), cx);
        crate::popover::popover(
            gpui::SharedString::from(format!("{id}-popover")),
            menu.is_some(),
            menu,
            trigger.into_any_element(),
            move |open, cx| {
                let _ = editor.update(cx, |editor, cx| {
                    set_open(editor, open, cx);
                    cx.notify();
                });
            },
        )
        .track_focus(&container)
        .anchor(if below {
            gpui::Anchor::TopRight
        } else {
            gpui::Anchor::BottomLeft
        })
        .offset(px(if below { 4. } else { 6. }))
    }

    /// A box opened below a place rather than from a trigger element (a marker flag, the
    /// color picker's swatch or the style bar's button stretched down past the selected
    /// text): aligned to the right edge of `at`, measured by whoever opens it. A press
    /// outside it, not on `at`, closes it (`close`).
    pub(crate) fn popup_at(
        &self,
        id: &'static str,
        at: &std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
        width: f32,
        rows: Vec<AnyElement>,
        close: impl Fn(&mut Editor) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use gpui::{Anchor, anchored, deferred, point};
        // The place may not be measured yet on the frame it opens: don't draw on that frame,
        // so it doesn't flash in the top-left corner; on the next it opens in the right place.
        let Some(b) = at.get() else {
            // If the place is never drawn, avoid endless repainting: wait a few frames.
            let waits = self.popups.waits.get();
            if waits < 3 {
                self.popups.waits.set(waits + 1);
                cx.notify();
            }
            return div().into_any_element();
        };
        self.popups.waits.set(0);
        let at = at.clone();
        let menu = self.menu_box(&id.into(), rows, gpui::size(px(width), px(320.)), true, cx);
        deferred(
            anchored()
                .position(b.bottom_right() + point(px(0.), px(4.)))
                .anchor(Anchor::TopRight)
                .snap_to_window_with_margin(px(8.))
                .child(
                    div()
                        .occlude()
                        .on_mouse_down_out(cx.listener(
                            move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                if crate::editor::on_trigger(&at, ev.position) {
                                    return;
                                }
                                close(this);
                                cx.notify();
                            },
                        ))
                        .child(menu),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }

    /// The width of the trigger `key` was measured at (`Popups::triggers`), for a dropdown's
    /// list as wide as the dropdown.
    pub(crate) fn menu_width(&self, key: &str) -> gpui::Pixels {
        self.popups
            .triggers
            .borrow()
            .get(key)
            .map_or(px(200.), |b| b.size.width)
    }

    /// Menu row: icon on the left, name, a dimmed description on the right and a check if selected.
    pub(crate) fn menu_row(
        id: gpui::SharedString,
        lead: AnyElement,
        name: String,
        note: &str,
        selected: bool,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id.clone())
            .relative()
            .child(crate::debug_control::target(id.to_string()))
            .h(px(30.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(theme::RADIUS))
            .text_size(px(12.5))
            .text_color(if selected { theme::fg() } else { theme::fg2() })
            .map(|d| theme::menu_row_fill(d, selected))
            .active(|s| s.bg(theme::pressed()))
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(name),
            )
            .when(!note.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(note.to_string()),
                )
            })
            .when(selected, |d| {
                d.child(theme::icon("check", 12.).text_color(theme::accent()))
            })
    }

    /// Provider picker: its dot shows the connection status ("● Claude ⌄").
    fn provider_dropdown(&self, cx: &mut Context<Self>) -> AnyElement {
        let kind = self.assistant.kind;
        let (dot, _) = self.provider_state(kind);
        let open = self.assistant.provider_menu;
        let trigger = div()
            .id("provider-toggle")
            .relative()
            .child(crate::debug_control::target("assistant-provider"))
            .flex_none()
            .px(px(8.))
            .h(px(24.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded_full()
            .text_size(px(theme::TEXT_XS))
            .text_color(theme::fg2())
            .when(open, |d| d.bg(theme::hover()))
            .hover(|s| s.bg(theme::hover()).text_color(theme::fg()))
            .child(div().size(px(7.)).rounded_full().bg(dot))
            .child(kind.label())
            .child(theme::icon("chevron-down", 12.).text_color(theme::muted()));
        let rows = open.then(|| {
            AgentKind::ALL
                .into_iter()
                .map(|k| {
                    let (dot, note) = self.provider_state(k);
                    Self::menu_row(
                        format!("provider-{}", k.label()).into(),
                        div().size(px(7.)).rounded_full().bg(dot).into_any_element(),
                        k.label().to_string(),
                        note,
                        k == kind,
                    )
                    .relative()
                    .child(crate::debug_control::target(format!(
                        "assistant-provider:{}",
                        k.label()
                    )))
                    .focus_item(&self.focus_items, format!("provider-{}", k.label()), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.assistant.provider_menu = false;
                        this.switch_agent(k);
                        cx.notify();
                    }))
                    .into_any_element()
                })
                .collect()
        });
        self.upward_menu(
            "provider-menu",
            trigger,
            rows,
            200.,
            |this, open, _| {
                this.assistant.provider_menu = open;
                // One picker at a time.
                if open {
                    this.assistant.models_open = false;
                }
            },
            cx,
        )
        .flex_none()
        .into_any_element()
    }

    /// Model picker (the models the agent offers).
    fn model_dropdown(&self, name: String, cx: &mut Context<Self>) -> AnyElement {
        let open = self.assistant.models_open;
        let trigger = div()
            .id("model-toggle")
            .relative()
            .min_w_0()
            .flex_shrink(1.)
            .px(px(8.))
            .h(px(24.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded_full()
            .text_size(px(theme::TEXT_XS))
            .text_color(theme::muted())
            .when(open, |d| d.bg(theme::hover()))
            .hover(|s| s.bg(theme::hover()).text_color(theme::fg()))
            .child(div().min_w_0().truncate().child(name))
            .child(theme::icon("chevron-down", 12.).text_color(theme::muted()));
        let rows = self
            .assistant
            .models
            .clone()
            .filter(|_| open)
            .map(|(current, options)| {
                options
                    .into_iter()
                    .map(|(value, label)| {
                        let v = value.clone();
                        Self::menu_row(
                            format!("model-{value}").into(),
                            div().w(px(0.)).into_any_element(),
                            label,
                            "",
                            value == current,
                        )
                        .focus_item(&self.focus_items, format!("model-{value}"), cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(agent) = &mut this.assistant.agent {
                                agent.set_option(MODEL, &v);
                            }
                            crate::prefs::choose_model(this.assistant.kind, &v);
                            this.assistant.models_open = false;
                            cx.notify();
                        }))
                        .into_any_element()
                    })
                    .collect()
            });
        self.upward_menu(
            "model-menu",
            trigger,
            rows,
            260.,
            |this, open, _| {
                this.assistant.models_open = open;
                if open {
                    this.assistant.provider_menu = false;
                }
            },
            cx,
        )
        // The picker gives way first when the row is narrow.
        .min_w_0()
        .flex_shrink(1.)
        .into_any_element()
    }

    /// Chat history button and menu: archived chats, opening and deleting.
    fn history_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.assistant.history_menu;
        let button = div()
            .id("chat-history")
            .relative()
            .child(crate::debug_control::target("assistant-history"))
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(theme::RADIUS))
            .when(open, |d| d.bg(theme::raised()))
            .hover(|s| s.bg(theme::hover()))
            .child(theme::icon("history", 14.).text_color(theme::muted()));
        let menu = open.then(|| self.history_menu(cx));
        let editor = cx.entity().downgrade();
        crate::popover::popover(
            "chat-history-popover",
            open,
            menu,
            button.into_any_element(),
            move |open, cx| {
                let _ = editor.update(cx, |editor, cx| {
                    editor.assistant.history_menu = open;
                    cx.notify();
                });
            },
        )
        .anchor(gpui::Anchor::TopRight)
        .offset(px(6.))
        .into_any_element()
    }

    /// The archived chats, each opened or deleted from its row.
    fn history_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let items = self.assistant.archived();
        let rows: Vec<AnyElement> = if items.is_empty() {
            vec![
                div()
                    .px(px(12.))
                    .py(px(14.))
                    .text_size(px(12.))
                    .text_color(theme::faint())
                    .child("No previous chats. \"New chat\" moves the current chat here.")
                    .into_any_element(),
            ]
        } else {
            items
                .into_iter()
                .map(|c| {
                    let (open_id, del_id) = (c.id.clone(), c.id.clone());
                    div()
                        .id(gpui::SharedString::from(format!("archived-{}", c.id)))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(theme::RADIUS))
                        .hover(|s| s.bg(theme::hover()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(theme::fg())
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .child(c.title.clone()),
                                )
                                .child(div().text_size(px(11.)).text_color(theme::faint()).child(
                                    theme::mixed(format!(
                                        "{} messages · {}",
                                        c.messages,
                                        ago(c.updated)
                                    )),
                                )),
                        )
                        .child(
                            self.focus_items
                                .button(
                                    theme::icon_button(
                                        gpui::SharedString::from(format!("archived-del-{}", c.id)),
                                        "trash-2",
                                        "Delete chat",
                                        true,
                                    ),
                                    format!("archived-del-{}", c.id),
                                    cx,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_archived(&del_id);
                                    cx.stop_propagation();
                                    cx.notify();
                                })),
                        )
                        .focus_item(&self.focus_items, format!("archived-{}", c.id), cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_archived(&open_id);
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect()
        };
        div()
            .id("chat-history-menu")
            .menu_trap(
                "chat-history-menu",
                &self.focus_items.container("chat-history-menu", cx),
            )
            .w(px(300.))
            .max_h(px(360.))
            .overflow_y_scroll()
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .child(
                div()
                    .relative()
                    .child(crate::debug_control::target("assistant-history-menu"))
                    .px(px(10.))
                    .pt(px(6.))
                    .pb(px(4.))
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .child("Previous chats"),
            )
            .child(theme::menu_rows(rows))
            .popup_in("chat-history-menu-in", true)
            .into_any_element()
    }

    /// Agent status in the right panel's tab row (with a dot, like the MCP button):
    /// "Codex connected", "Assistant is working", "Couldn't connect to Claude"…
    pub fn assistant_status_pill(&self) -> AnyElement {
        let name = self.assistant.kind.label();
        let (dot, text, color) = match &self.assistant.status {
            AgentStatus::Ready(_) => (theme::success(), format!("{name} connected"), theme::fg2()),
            AgentStatus::Busy => (
                theme::accent(),
                "Assistant is working".to_string(),
                theme::accent_text(),
            ),
            AgentStatus::Starting => (
                theme::accent(),
                format!("Connecting to {name}…"),
                theme::muted(),
            ),
            AgentStatus::Failed(_) => (
                theme::danger_text(),
                format!("Couldn't connect to {name}"),
                theme::danger_text(),
            ),
            AgentStatus::Off => (
                theme::faint(),
                format!("{name} not connected"),
                theme::muted(),
            ),
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .h(px(26.))
            .rounded_full()
            .bg(theme::card())
            .border_1()
            .border_color(theme::border())
            .text_size(px(theme::TEXT_XS))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .child(div().size(px(7.)).rounded_full().bg(dot))
            .child(text)
            .into_any_element()
    }

    /// Starts the selected agent (if needed).
    fn ensure_agent(&mut self) -> bool {
        if self.assistant.agent.is_some() {
            return true;
        }
        let Some(mcp) = &self.mcp else {
            self.assistant.status = AgentStatus::Failed("MCP server isn't running".into());
            self.assistant.push(ChatItem::Error(
                "Couldn't start the assistant: MCP server isn't running.".into(),
            ));
            return false;
        };
        let Some(runtime) = self.runtime_handle() else {
            self.assistant.status = AgentStatus::Failed("no runtime".into());
            self.assistant.push(ChatItem::Error(
                "Couldn't start the assistant: no runtime.".into(),
            ));
            return false;
        };
        let resume = self.assistant.session_id.clone();
        match Conversation::attach(
            self.session.clone(),
            mcp,
            &runtime,
            self.assistant.kind,
            resume,
        ) {
            Ok(mut conversation) => {
                conversation.set_model(crate::prefs::model_for(self.assistant.kind));
                self.assistant.agent = Some(conversation);
                self.assistant.status = AgentStatus::Starting;
                true
            }
            Err(not_ready) => {
                let why = not_ready.missing.to_string();
                self.assistant.status = AgentStatus::Failed(why.clone());
                // The adapter missing has its own card, with Install, not a command to copy.
                if matches!(not_ready.missing, motioon_agent::Missing::NoAdapter { .. }) {
                    let kind = self.assistant.kind;
                    self.assistant
                        .chat
                        .retain(|i| !matches!(i, ChatItem::NotInstalled(_)));
                    self.assistant.push(ChatItem::NotInstalled(kind));
                } else {
                    self.assistant.push(ChatItem::Error(why));
                }
                false
            }
        }
    }

    pub fn submit_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // While an agent waits on a question that takes the user's own words, what is sent
        // answers it.
        if let Some(q) = self
            .assistant
            .questions
            .first()
            .filter(|q| q.other)
            .cloned()
        {
            let text = self.assistant.input.read(cx).value().trim().to_string();
            if !text.is_empty() {
                self.assistant
                    .input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.answer_question(&q, motioon_mcp::Answer::Wrote(text));
                return;
            }
        }
        let text = self.assistant.input.read(cx).value().trim().to_string();
        // Images alone are a message too ("this", with a screenshot).
        if text.is_empty() && self.assistant.attachments.is_empty() {
            return;
        }
        if matches!(self.assistant.status, AgentStatus::Busy)
            || (matches!(self.assistant.status, AgentStatus::Starting)
                && self.assistant.pending.is_some())
        {
            self.assistant.push(ChatItem::Info(
                "The assistant is still working; wait for it to finish or stop it.".into(),
            ));
            return;
        }
        // A refused send must leave the draft intact, including while the first prompt
        // waits for the agent to connect.
        self.assistant
            .input
            .update(cx, |i, cx| i.set_value("", window, cx));
        let layers = self
            .chip_layers()
            .into_iter()
            .map(|(id, name, icon)| SentLayer {
                name,
                icon: icon.to_string(),
                id: Some(id.to_string()),
            })
            .collect();
        self.assistant.plan.clear();
        let attached = std::mem::take(&mut self.assistant.attachments);
        let shown: Vec<String> = attached
            .iter()
            .filter_map(|p| self.bundle_relative(p))
            .collect();
        self.assistant
            .push(ChatItem::User(text.clone(), layers, shown.clone()));
        self.save_chat();

        // Context: playhead and selected layer (for expressions like "this", "here").
        let mut context = format!("Playhead: {:.2}s.", self.t);
        let selected: Vec<String> = self
            .selection_in_order()
            .iter()
            .filter_map(|id| self.project.find_layer(id))
            .map(|(comp, i)| {
                let l = &comp.layers[i];
                format!("id \"{}\" (\"{}\")", l.id, l.name)
            })
            .collect();
        match selected.len() {
            0 => context.push_str(" No layer selected."),
            1 => context.push_str(&format!(" Selected layer: {}.", selected[0])),
            _ => context.push_str(&format!(
                " Selected layers (primary first): {}.",
                selected.join(", ")
            )),
        }
        // The images go as images; their files are named too, so the agent can put one in
        // the video (import_file).
        if !shown.is_empty() {
            context.push_str(&format!(
                " Attached {}, saved in the project: {} (import_file adds one to the video).",
                if shown.len() == 1 { "image" } else { "images" },
                shown.join(", ")
            ));
        }
        let images = crate::chat_images::prompt_images(&attached);
        let prompt = format!("[Editor context: {context}]\n\n{text}");

        if !self.ensure_agent() {
            return;
        }
        let label: String = text.chars().take(40).collect();
        self.assistant.turn_label = format!("AI: {label}");
        if let Some(agent) = &mut self.assistant.agent {
            agent.begin_group(self.assistant.turn_label.clone());
        }
        self.assistant.turn_started = Some(Instant::now());
        match &self.assistant.agent {
            Some(_) if matches!(self.assistant.status, AgentStatus::Ready(_)) => {
                let prompt = self.with_history(prompt);
                if let Some(agent) = &self.assistant.agent {
                    agent.send(prompt, images);
                }
                self.assistant.status = AgentStatus::Busy;
            }
            _ => self.assistant.pending = Some((prompt, images)),
        }
    }

    /// If the previous session couldn't be resumed, adds a summary of the conversation to the message (once).
    fn with_history(&mut self, prompt: String) -> String {
        if !std::mem::take(&mut self.assistant.inject_history) {
            return prompt;
        }
        let past = self.assistant.transcript();
        if past.is_empty() {
            return prompt;
        }
        format!(
            "<previous-conversation>\nThis is the earlier conversation with the user in this project (the session could not be resumed):\n{past}\n</previous-conversation>\n\n{prompt}"
        )
    }

    /// Answers a permission request (the card's buttons).
    pub fn answer_permission(&mut self, id: u64, choice: &PermissionChoice) {
        if let Some(agent) = &self.assistant.agent {
            agent.answer_permission(id, Some(choice.id.clone()));
        }
        for item in &mut self.assistant.chat {
            if let ChatItem::Permission { id: i, answer, .. } = item
                && *i == id
            {
                *answer = Some((choice.name.clone(), choice.allow));
            }
        }
        self.save_chat();
    }

    fn close_group(&mut self) {
        if let Some(agent) = &mut self.assistant.agent {
            agent.end_group();
        }
    }

    /// Processes events from the agent into the chat (every frame).
    pub fn poll_agent(&mut self) {
        self.poll_questions();
        let events = match &mut self.assistant.agent {
            Some(a) => a.poll(),
            None => return,
        };
        for ev in events {
            match ev {
                AgentEvent::Ready {
                    session_id,
                    resumed,
                    images,
                    ..
                } => {
                    self.assistant.images_ok = Some(images);
                    // Short agent name in the badge instead of the adapter's package name.
                    self.assistant.status =
                        AgentStatus::Ready(self.assistant.kind.label().to_string());
                    let had_history = self
                        .assistant
                        .chat
                        .iter()
                        .any(|i| matches!(i, ChatItem::Assistant(_)));
                    if !resumed && had_history && self.assistant.session_id.is_some() {
                        // The session couldn't be resumed: the agent doesn't remember the history, send its summary.
                        self.assistant.inject_history = true;
                        self.assistant.push(ChatItem::Info(NOT_RESUMED_INFO.into()));
                    }
                    self.assistant.session_id = Some(session_id);
                    self.save_chat();
                    if let Some((p, images)) = self.assistant.pending.take() {
                        let p = self.with_history(p);
                        if let Some(a) = &self.assistant.agent {
                            a.send(p, images);
                            self.assistant.status = AgentStatus::Busy;
                        }
                    }
                }
                // The start window's bar chooses the effort; here only the model is shown.
                AgentEvent::Options(choices) => {
                    let Some(model) = choices.into_iter().find(|o| o.id == MODEL) else {
                        continue;
                    };
                    self.assistant.models = Some((model.current, model.options))
                }
                AgentEvent::MessageChunk(t) => match self.assistant.chat.last_mut() {
                    Some(ChatItem::Assistant(s)) => {
                        s.push_str(&t);
                        self.assistant.scroll.scroll_to_bottom();
                    }
                    _ => self.assistant.push(ChatItem::Assistant(t)),
                },
                AgentEvent::ThoughtChunk(t) => match self.assistant.chat.last_mut() {
                    Some(ChatItem::Thinking {
                        text, ended: None, ..
                    }) => {
                        text.push_str(&t);
                        self.assistant.scroll.scroll_to_bottom();
                    }
                    _ => self.assistant.push(ChatItem::Thinking {
                        text: t,
                        started: Instant::now(),
                        ended: None,
                        open: false,
                    }),
                },
                AgentEvent::Plan(steps) => self.assistant.plan = steps,
                AgentEvent::Commands(commands) => self.assistant.commands = commands,
                AgentEvent::Usage { used, size, cost } => {
                    self.assistant.usage = Some((used, size, cost))
                }
                AgentEvent::ToolCall { id, title, status } => self.assistant.push(ChatItem::Tool {
                    id,
                    title,
                    status,
                    images: Vec::new(),
                }),
                AgentEvent::ToolUpdate {
                    id,
                    title,
                    status,
                    images,
                } => {
                    // What the agent looked at, kept with the chat.
                    let saved = self.save_frames(&images);
                    for item in self.assistant.chat.iter_mut().rev() {
                        if let ChatItem::Tool {
                            id: i,
                            title: t,
                            status: s,
                            images: kept,
                        } = item
                            && *i == id
                        {
                            kept.extend(saved);
                            if let Some(nt) = title.clone().filter(|x| !x.is_empty()) {
                                *t = nt;
                            }
                            if let Some(ns) = status {
                                *s = ns;
                            }
                            break;
                        }
                    }
                }
                AgentEvent::PermissionRequest { id, title, choices } => {
                    self.assistant.push(ChatItem::Permission {
                        id,
                        title,
                        choices,
                        answer: None,
                    })
                }
                AgentEvent::TurnEnded { stop } => {
                    self.close_group();
                    self.assistant.status = AgentStatus::Ready(self.assistant.kind.label().into());
                    let secs = self
                        .assistant
                        .turn_started
                        .take()
                        .map_or(0.0, |s| s.elapsed().as_secs_f32());
                    // Tool calls in this turn: the ones after the last user message.
                    let tools = self
                        .assistant
                        .chat
                        .iter()
                        .rev()
                        .take_while(|i| !matches!(i, ChatItem::User(..)))
                        .filter(|i| matches!(i, ChatItem::Tool { .. }))
                        .count();
                    let label = self.assistant.turn_label.clone();
                    let cancelled = stop == StopReason::Cancelled;
                    self.assistant.close_permissions();
                    // Summary only if the agent did something (used a tool) or the turn
                    // was stopped: "Done" under a plain answer is unnecessary.
                    if tools > 0 || cancelled {
                        self.assistant.push(ChatItem::TurnDone {
                            secs,
                            tools,
                            cancelled,
                            label,
                        });
                    } else {
                        self.assistant.end_thinking();
                    }
                    self.save_chat();
                }
                AgentEvent::Error(e) => self.assistant.push(ChatItem::Error(e)),
                AgentEvent::Exited => {
                    self.close_group();
                    self.assistant.close_permissions();
                    self.assistant.agent = None;
                    self.assistant.models = None;
                    if !matches!(self.assistant.status, AgentStatus::Failed(_)) {
                        self.assistant.status = AgentStatus::Failed("Agent process exited".into());
                    }
                }
            }
        }
    }

    fn switch_agent(&mut self, kind: AgentKind) {
        if self.assistant.kind == kind && self.assistant.agent.is_some() {
            return;
        }
        // Each agent's session is stored separately; switching back resumes where it left off. If it has
        // no session, a summary of the conversation is added to the first message.
        if self.assistant.kind != kind {
            let a = &mut self.assistant;
            if let Some(id) = a.session_id.take() {
                a.other_sessions.insert(a.kind.id().to_string(), id);
            }
            a.session_id = a.other_sessions.remove(kind.id());
            a.inject_history = a.session_id.is_none()
                && a.chat.iter().any(|i| matches!(i, ChatItem::Assistant(_)));
        }
        self.close_group();
        self.assistant.agent = None;
        self.assistant.models = None;
        self.assistant.models_open = false;
        self.assistant.kind = kind;
        self.assistant.status = AgentStatus::Off;
        self.save_chat();
        // Connect to the selected agent right away (for the model list and status).
        self.ensure_agent();
    }

    /// Releases the agent and resets the chat state (doesn't touch files).
    fn reset_chat_state(&mut self) {
        self.close_group();
        let a = &mut self.assistant;
        a.agent = None;
        a.models = None;
        a.models_open = false;
        a.history_menu = false;
        a.chat.clear();
        a.toggled_groups.clear();
        a.status = AgentStatus::Off;
        a.session_id = None;
        a.other_sessions.clear();
        a.inject_history = false;
        a.pending = None;
    }

    /// Writes the chat to the project bundle; a failure is said in a toast, once until a write
    /// succeeds (the chat is written after every turn).
    pub(crate) fn save_chat(&mut self) {
        match self.assistant.save_history() {
            Ok(()) => self.assistant.save_failed = false,
            Err(e) => {
                if !std::mem::replace(&mut self.assistant.save_failed, true) {
                    self.notify_error(e);
                }
            }
        }
    }

    /// New chat: the current chat is moved to the archive (can be reopened from the history
    /// menu). When it cannot be saved or moved, it stays open and the toast says why.
    fn new_chat(&mut self) {
        if let Err(e) = self.assistant.save_history() {
            self.notify_error(format!("{e} (it stays open)"));
            return;
        }
        if let Some(file) = &self.assistant.history_file
            && let Err(e) = archive_current(file)
        {
            self.notify_error(format!(
                "The chat was not archived: {}: {e} (it stays open)",
                file.display()
            ));
            return;
        }
        self.reset_chat_state();
    }

    /// Opens a chat from the archive; the current chat is moved to the archive. The agent session
    /// resumes where it left off (connects on its own while the tab is open). When the current
    /// chat cannot be saved or archived, nothing changes and the toast says why.
    pub fn open_archived(&mut self, id: &str) {
        let Some(file) = self.assistant.history_file.clone() else {
            return;
        };
        if let Err(e) = self.assistant.save_history() {
            self.notify_error(format!("{e} (it stays open)"));
            return;
        }
        if let Err(e) = open_archived_file(&file, id) {
            self.notify_error(format!(
                "The archived chat was not opened: {e} (the current chat stays open)"
            ));
            return;
        }
        self.reset_chat_state();
        self.assistant.load_history_file(file);
    }

    pub fn delete_archived(&mut self, id: &str) {
        if let Some(dir) = self.assistant.history_file.as_deref().and_then(archive_dir)
            && let Err(e) = std::fs::remove_file(dir.join(format!("{id}.json")))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            self.notify_error(format!("The archived chat was not deleted: {e}"));
        }
    }

    pub fn assistant_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // Connect to the agent automatically when the tab opens (doesn't retry on error;
        // switching agents or a new chat retries).
        if self.assistant.agent.is_none() && self.assistant.status == AgentStatus::Off {
            self.ensure_agent();
        }
        let a = &self.assistant;
        let busy = matches!(a.status, AgentStatus::Busy | AgentStatus::Starting);
        let ready = !a.input.read(cx).value().trim().is_empty() || !a.attachments.is_empty();

        // Model selection: below the prompt bar; clicking opens the list.
        let model_list = a.models.clone();
        let model_label = model_list.as_ref().map(|(current, options)| {
            options
                .iter()
                .find(|(v, _)| v == current)
                .map_or(current.clone(), |(_, n)| n.clone())
        });

        let items = self.chat_items(cx);
        let a = &self.assistant;

        let empty = a.chat.is_empty();
        let send = if busy {
            div()
                .id("stop")
                .relative()
                .child(crate::debug_control::target("assistant-stop"))
                .flex_none()
                .size(px(28.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme::raised())
                .border_1()
                .border_color(theme::border())
                .hover(|s| s.bg(theme::hover()))
                .child(theme::icon("square", 11.).text_color(theme::fg()))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(agent) = &this.assistant.agent {
                        agent.cancel();
                    }
                    cx.notify();
                }))
        } else {
            div()
                .id("send")
                .relative()
                .child(crate::debug_control::target("assistant-send"))
                .flex_none()
                .size(px(28.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                // Nothing typed and no image: a press sends nothing (`submit_prompt`).
                .when(ready, |d| {
                    d.bg(theme::accent())
                        .hover(|s| s.bg(theme::accent_hover()))
                        .active(|s| s.bg(theme::accent_pressed()))
                        .child(theme::icon("arrow-up", 15.).text_color(theme::on_accent()))
                })
                .when(!ready, |d| {
                    d.bg(theme::card())
                        .child(theme::icon("arrow-up", 15.).text_color(theme::faint()))
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.submit_prompt(window, cx);
                    cx.notify();
                }))
        };

        let suggestions = [
            "Animate the title in letter by letter",
            "Add a soft shadow to the selected layer",
            "Give the background a gentle floating motion",
            "Generate captions from speech and apply the pop style",
        ];

        // The messages fade into the panel at the header and above the message box, as the
        // workspace's pages fade behind its agent bar, instead of being cut off at an edge.
        let fade = |top: bool| {
            let clear = gpui::Rgba {
                a: 0.,
                ..theme::surface()
            };
            let (from, to) = if top {
                (theme::surface(), clear)
            } else {
                (clear, theme::surface())
            };
            div()
                .absolute()
                .left_0()
                .right_0()
                .h(px(if top { 16. } else { 24. }))
                .when(top, |d| d.top_0())
                .when(!top, |d| d.bottom_0())
                .bg(gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(from, 0.),
                    gpui::linear_color_stop(to, 1.),
                ))
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div().flex_1().min_h_0().relative().flex().flex_col().child(
                    div()
                        .id("chat")
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .pt(px(12.))
                        .pb(px(16.))
                        .overflow_y_scroll()
                        .track_scroll(&a.scroll)
                        .child(self.smooth.area(&a.scroll))
                        // Text selection (the root's capture handler clears it on every click first).
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                if this.assistant.text_sel.mouse_down(ev.position, ev.click_count) {
                                    // ⌘C goes to the editor (copy), not to the prompt field.
                                    window.focus(&this.focus, cx);
                                }
                                cx.notify();
                            }),
                        )
                        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                            let sel = &this.assistant.text_sel;
                            if !sel.is_dragging() {
                                return;
                            }
                            if ev.pressed_button == Some(MouseButton::Left) {
                                sel.drag_to(ev.position);
                            } else {
                                sel.end_drag();
                            }
                            cx.notify();
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseUpEvent, _, _| {
                                this.assistant.text_sel.end_drag()
                            }),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseUpEvent, _, _| {
                                this.assistant.text_sel.end_drag()
                            }),
                        )
                        .when(empty, |d| {
                            d.child(
                                div()
                                    .mt(px(8.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::fg())
                                            .child(format!("Edit your video with {}", a.kind.label())),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::TEXT_SM))
                                            .line_height(px(18.))
                                            .text_color(theme::muted())
                                            .child(format!("Changes apply live; undo a whole assistant turn with a single {}.", crate::commands::key_text(&crate::commands::Undo, cx))),
                                    )
                                    .child(div().flex().flex_col().gap(px(6.)).children(suggestions.into_iter().enumerate().map(|(i, s)| {
                                        div()
                                            .id(("suggestion", i))
                                            .hover(|st| st.bg(theme::hover()).text_color(theme::fg()))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                // Write the suggestion into the prompt box; the user edits and sends it.
                                                this.assistant.input.update(cx, |input, cx| input.set_value(s, window, cx));
                                                let focus = gpui::Focusable::focus_handle(this.assistant.input.read(cx), cx);
                                                window.focus(&focus, cx);
                                                cx.notify();
                                            }))
                                            .px(px(10.))
                                            .py(px(7.))
                                            .rounded(px(theme::RADIUS))
                                            .bg(theme::card())
                                            .border_1()
                                            .border_color(theme::border())
                                            .text_size(px(theme::TEXT_SM))
                                            .text_color(theme::fg2())
                                            .child(s)
                                    }))),
                            )
                        })
                        .children(items.into_iter().map(|e| div().flex_none().child(e)))
                        .child(crate::smooth_scroll::scrollbar("chat-scrollbar", &a.scroll)),
                )
                .child(fade(true))
                .child(fade(false)),
            )
            // The agent's plan for this turn, then what it asks, above the message box.
            .children(self.plan_card())
            .children(self.question_card(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .p(px(8.))
                    .rounded(px(14.))
                    .bg(theme::card())
                    .border_1()
                    .border_color(theme::border())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when_some(self.command_menu(cx), |d, menu| d.child(menu))
                    .when_some(self.attachment_strip(cx), |d, strip| d.child(strip))
                    .when_some(self.selection_chips(cx), |d, chips| d.child(chips))
                    .child(
                        // The hint is drawn over the empty field with icons for ⏎ and ⇧ (the
                        // font's arrow glyphs don't sit on the text baseline).
                        div()
                            .relative()
                            .child(crate::debug_control::target("assistant-input"))
                            // Esc closes the command list (gpui-kit's field passes it on).
                            .on_action(cx.listener(|this, _: &gpui_kit::component::input::Escape, _, cx| {
                                if this.assistant.dismiss_menu() {
                                    cx.notify();
                                }
                            }))
                            .kit_no_tabs()
                            // The kit pads a text area's lines by 4 and 0; this box's were 4 and 2.
                            .child(div().py(px(2.)).child(
                                crate::kit_field::area(&a.input, 13.).aria_label("Message").on_paste({
                                    let editor = cx.entity().downgrade();
                                    move |item, _, cx| {
                                        let Some(pasted) = crate::kit_field::pasted_media(item) else { return false };
                                        let _ = editor.update(cx, |this, cx| {
                                            match pasted {
                                                crate::kit_field::Pasted::Files(files) => this.attach_images(&files),
                                                crate::kit_field::Pasted::Image(bytes, ext) => this.attach_image_bytes(&bytes, ext),
                                            }
                                            cx.notify();
                                        });
                                        true
                                    }
                                }),
                            ))
                            .when(a.input.read(cx).value().is_empty(), |d| {
                                d.child(prompt_hint())
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(self.attach_button(cx))
                            .child(self.provider_dropdown(cx))
                            .when_some(model_label, |d, name| d.child(self.model_dropdown(name, cx)))
                            .child(div().flex_1())
                            .children(self.usage_note())
                            .child(send),
                    )
            )
            .into_any_element()
    }
}

impl Editor {
    /// Selected layers in selection order (the ones added first, the primary last):
    /// ID, name and kind icon.
    fn chip_layers(&self) -> Vec<(motioon_model::document::LayerId, String, &'static str)> {
        let mut order = self.selection_in_order();
        if !order.is_empty() {
            order.rotate_left(1);
        }
        order
            .into_iter()
            .filter_map(|id| {
                let (comp, i) = self.project.find_layer(&id)?;
                let l = &comp.layers[i];
                // Unnamed layers (common inside compositions) show their id, as elsewhere.
                let name = if l.name.is_empty() {
                    l.id.to_string()
                } else {
                    l.name.clone()
                };
                Some((id, name, crate::presentation::layer_icon(l)))
            })
            .collect()
    }

    /// Selected layer badges above the prompt box: they go to the agent as context;
    /// x removes from the selection.
    fn selection_chips(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let layers = self.chip_layers();
        if layers.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .children(layers.into_iter().enumerate().map(|(i, (id, name, icon))| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .h(px(22.))
                        .pl(px(6.))
                        .pr(px(2.))
                        .max_w(px(180.))
                        .rounded(px(6.))
                        .bg(theme::raised())
                        .border_1()
                        .border_color(theme::border())
                        .text_size(px(theme::TEXT_SM))
                        .text_color(theme::fg2())
                        .child(
                            theme::icon(icon, 12.)
                                .flex_none()
                                .text_color(theme::muted()),
                        )
                        .child(div().min_w_0().truncate().child(name))
                        .child(
                            div()
                                .id(("chip-x", i))
                                .flex_none()
                                .size(px(16.))
                                .rounded(px(4.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(theme::hover()))
                                .child(theme::icon("x", 10.).text_color(theme::muted()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.deselect(&id);
                                    cx.notify();
                                })),
                        )
                }))
                .into_any_element(),
        )
    }
}

/// Icon and verb of a tool call, by its title (the same words the start window shows).
fn tool_meta(title: &str) -> (&'static str, String) {
    (
        crate::chat_view::tool_icon(motioon_agent::motioon_tool(title)),
        motioon_production::chat::tool_label(title),
    )
}

/// Loading indicator: a light moving around a 3×3 pixel grid + shimmering text + elapsed time.
fn loader(label: &str, elapsed: f32) -> AnyElement {
    // A cell moving in snake order with a two-cell trail.
    const ORDER: [usize; 9] = [0, 1, 2, 5, 4, 3, 6, 7, 8];
    // Reduce motion: the grid and the text stand still (the elapsed time still counts).
    let motion = if crate::theme::reduce_motion() {
        0.0
    } else {
        elapsed
    };
    let step = (motion * 12.0) as usize;
    let cells = (0..9).map(|cell| {
        let pos = ORDER.iter().position(|&c| c == cell).unwrap_or(0);
        let age = (step + 9 - pos) % 9;
        let o = match age {
            0 => 1.0,
            1 => 0.6,
            2 => 0.35,
            _ => 0.15,
        };
        div()
            .size(px(3.5))
            .rounded(px(0.5))
            .bg(theme::fg2())
            .opacity(o)
    });
    let grid = div()
        .w(px(14.5))
        .flex()
        .flex_wrap()
        .gap(px(1.))
        .children(cells);
    let shimmer = 0.55 + 0.45 * (motion * 3.0).sin().abs();
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .py(px(2.))
        .child(grid)
        .child(
            div()
                .text_size(px(13.))
                .text_color(theme::fg2())
                .opacity(shimmer)
                .child(label.to_string()),
        )
        .child(
            theme::num(div())
                .text_size(px(11.))
                .text_color(theme::faint())
                .child(format!("{elapsed:.1}s")),
        )
        .into_any_element()
}

impl Editor {
    /// Development: a sample chat to view the UI (the `chat done|busy|stream` control command).
    pub fn debug_chat(&mut self, mode: &str) {
        use std::time::Duration;
        let ago = |s: u64| Instant::now() - Duration::from_secs(s);
        let a = &mut self.assistant;
        a.chat.clear();
        a.chat.push(ChatItem::User(
            "Add a glow to the title and spring-scale the card".into(),
            vec![
                SentLayer {
                    name: "Title".into(),
                    icon: "type".into(),
                    id: None,
                },
                SentLayer {
                    name: "Card".into(),
                    icon: "square".into(),
                    id: None,
                },
            ],
            Vec::new(),
        ));
        a.chat.push(ChatItem::Thinking {
            text: "The title layer is 'title'. I should check the existing effects first; if there's no glow I'll add one and animate its intensity from 0 to 1.2. Spring easing on scale fits the card.".into(),
            started: ago(9),
            ended: Some(ago(5)),
            open: mode == "done",
        });
        let tool = |id: &str, title: &str, status| ChatItem::Tool {
            id: id.into(),
            title: title.into(),
            status,
            images: Vec::new(),
        };
        a.chat
            .push(tool("1", "mcp__motioon__get_layers", ToolStatus::Done));
        a.chat
            .push(tool("2", "mcp__motioon__apply_ops", ToolStatus::Done));
        a.chat.push(tool(
            "3",
            "mcp__motioon__render_contact_sheet",
            if mode == "done" {
                ToolStatus::Done
            } else {
                ToolStatus::Running
            },
        ));
        match mode {
            "done" => {
                a.chat.push(ChatItem::Assistant("I rebuilt the animation with a **clean, elegant** design.\n\n**New design (5s):**\n- **Background:** Dark base, a subtle `vignette` and fine film grain.\n- **0.2s:** The \"WITH AI\" label appears letter by letter.\n- **0.35s:** \"motioon\" *comes into focus* from a blur.\n\n### Check\n1. Reviewed frames in 9:16 and 1:1.\n2. Text stays inside the safe area.\n\nI can change the colors if you like.".into()));
                a.chat.push(ChatItem::TurnDone {
                    secs: 14.0,
                    tools: 3,
                    cancelled: false,
                    label: "AI: debug".into(),
                });
                a.scroll.scroll_to_bottom();
                a.status = AgentStatus::Ready("Claude".into());
            }
            "perm" => {
                a.chat.push(ChatItem::Permission {
                    id: 1,
                    title: "Bash: ls ~/Desktop".into(),
                    choices: vec![
                        PermissionChoice {
                            id: "allow".into(),
                            name: "Allow".into(),
                            allow: true,
                            always: false,
                        },
                        PermissionChoice {
                            id: "always".into(),
                            name: "Always allow".into(),
                            allow: true,
                            always: true,
                        },
                        PermissionChoice {
                            id: "reject".into(),
                            name: "Reject".into(),
                            allow: false,
                            always: false,
                        },
                    ],
                    answer: None,
                });
                a.chat.push(ChatItem::Permission {
                    id: 2,
                    title: "Edit: project.json".into(),
                    choices: Vec::new(),
                    answer: Some(("Reject".into(), false)),
                });
                a.status = AgentStatus::Busy;
                a.turn_started = Some(ago(6));
            }
            "stream" => {
                a.chat.push(ChatItem::Assistant(
                    "I added an orange glow to the title; at 0.5s".into(),
                ));
                a.status = AgentStatus::Busy;
                a.turn_started = Some(ago(8));
            }
            _ => {
                a.status = AgentStatus::Busy;
                a.turn_started = Some(ago(4));
            }
        }
        // A plan, the context's use, the agent's commands and, from the project's first
        // image, a frame the agent looked at.
        use motioon_agent::PlanStatus::*;
        a.plan = vec![
            ("Read the project".into(), Completed),
            ("Add a glow to the title".into(), Completed),
            ("Spring-scale the card".into(), InProgress),
            ("Check a frame of each format".into(), Pending),
        ];
        a.usage = Some((61_000, 200_000, Some((0.42, "USD".into()))));
        a.commands = vec![
            (
                "compact".into(),
                "Clear the conversation history but keep a summary".into(),
            ),
            ("context".into(), "Show what the context holds".into()),
        ];
        let image = self
            .base
            .assets
            .iter()
            .find(|x| x.kind == motioon_model::AssetKind::Image);
        let bytes = image
            .zip(self.bundle.as_ref())
            .and_then(|(x, b)| std::fs::read(b.join(&x.path)).ok());
        if let Some(data) = bytes {
            let frames = self.save_frames(&[motioon_agent::PromptImage {
                mime: "image/png".into(),
                data,
            }]);
            if let Some(ChatItem::Tool { images, .. }) = self
                .assistant
                .chat
                .iter_mut()
                .rev()
                .find(|i| matches!(i, ChatItem::Tool { .. }))
            {
                *images = frames;
            }
        }
    }

    /// Permission card: the agent wants a non-motioon tool; the user chooses.
    fn permission_card(
        &self,
        id: u64,
        title: &str,
        choices: &[PermissionChoice],
        answer: Option<&(String, bool)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Allow once first, then always allow, then reject.
        let mut ordered: Vec<PermissionChoice> = choices.to_vec();
        ordered.sort_by_key(|c| (!c.allow, c.always));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(theme::RADIUS_LG))
            .bg(theme::card())
            .border_1()
            .border_color(if answer.is_none() {
                theme::warn()
            } else {
                theme::border()
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::fg())
                    .child(theme::icon("wrench", 13.).text_color(theme::warn()))
                    .child("The agent wants to use a tool"),
            )
            .child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(theme::RADIUS))
                    .bg(theme::bg())
                    .font_family(theme::MONO)
                    .text_size(px(11.5))
                    .text_color(theme::fg2())
                    .child(if title.is_empty() {
                        "(unnamed tool)".to_string()
                    } else {
                        title.to_string()
                    }),
            )
            .child(match answer {
                Some((name, allowed)) => div()
                    .flex()
                    .child(theme::badge(
                        name.clone(),
                        if *allowed {
                            theme::success()
                        } else {
                            theme::muted()
                        },
                        if *allowed {
                            theme::success_bg()
                        } else {
                            theme::raised()
                        },
                    ))
                    .into_any_element(),
                None => div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(ordered.into_iter().enumerate().map(|(i, c)| {
                        let primary = i == 0 && c.allow;
                        div()
                            .id(gpui::SharedString::from(format!("perm-{id}-{}", c.id)))
                            .h(px(26.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .when(primary, |d| {
                                d.bg(theme::accent()).text_color(theme::on_accent())
                            })
                            .when(!primary, |d| {
                                d.bg(theme::raised())
                                    .text_color(theme::fg2())
                                    .border_1()
                                    .border_color(theme::border())
                                    .hover(|s| s.bg(theme::hover()))
                            })
                            .child(c.name.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.answer_permission(id, &c);
                                cx.notify();
                            }))
                    }))
                    .into_any_element(),
            })
            .into_any_element()
    }

    /// Chat items: consecutive tool calls in a collapsible group; thinking is expandable;
    /// a summary at the end of the turn; a loading indicator and stream cursor while working.
    fn chat_items(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let a = &self.assistant;
        let chat = &a.chat;
        let busy = matches!(a.status, AgentStatus::Busy | AgentStatus::Starting);
        let undo_label = self.session.locked().undo_label().map(str::to_string);
        let now = Instant::now();
        a.text_sel.begin_frame();
        let select = |msg: usize| {
            Some(crate::markdown::Selectable {
                sel: &a.text_sel,
                msg,
            })
        };
        let mut out: Vec<AnyElement> = Vec::new();
        let mut i = 0;
        while i < chat.len() {
            let last = i + 1 == chat.len();
            match &chat[i] {
                ChatItem::Tool { .. } => {
                    let start = i;
                    while i < chat.len() && matches!(chat[i], ChatItem::Tool { .. }) {
                        i += 1;
                    }
                    out.push(self.tool_group(start, &chat[start..i], cx));
                    continue;
                }
                ChatItem::User(t, layers, images) => out.push(
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(4.))
                        .when(!layers.is_empty(), |d| {
                            d.child(
                                div()
                                    .max_w(px(270.))
                                    .flex()
                                    .flex_wrap()
                                    .justify_end()
                                    .gap(px(4.))
                                    .children(layers.iter().enumerate().map(|(k, l)| {
                                        let target =
                                            l.id.clone()
                                                .map(|s| motioon_model::LayerId::from(s.as_str()));
                                        // Layers that still exist can be selected from here.
                                        let live = target
                                            .as_ref()
                                            .is_some_and(|id| self.base.find_layer(id).is_some());
                                        div()
                                            .id(gpui::SharedString::from(format!(
                                                "sent-chip-{i}-{k}"
                                            )))
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .h(px(20.))
                                            .px(px(6.))
                                            .max_w(px(160.))
                                            .rounded(px(6.))
                                            .bg(theme::raised())
                                            .border_1()
                                            .border_color(theme::border())
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::fg2())
                                            .child(
                                                theme::icon(&l.icon, 11.)
                                                    .text_color(theme::muted()),
                                            )
                                            .child(div().min_w_0().truncate().child(l.name.clone()))
                                            .when_some(target.filter(|_| live), |d, id| {
                                                d.hover(|s| s.bg(theme::hover()))
                                                    .tooltip(theme::tooltip("Select layer"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if this.reveal_layer(&id) {
                                                            this.right_tab =
                                                                crate::editor::RightTab::Inspector;
                                                        }
                                                        cx.notify();
                                                    }))
                                            })
                                    })),
                            )
                        })
                        .children(self.sent_images(i, images))
                        // Images alone are a message: no empty bubble under them.
                        .when(!t.is_empty(), |d| {
                            d.child(
                                div()
                                    .max_w(px(270.))
                                    .px(px(12.))
                                    .py(px(8.))
                                    .rounded(px(theme::RADIUS_LG))
                                    .bg(theme::raised())
                                    .border_1()
                                    .border_color(theme::border())
                                    .text_size(px(13.))
                                    .text_color(theme::fg())
                                    .cursor_text()
                                    .child(crate::markdown::selectable_text(
                                        t.clone(),
                                        Vec::new(),
                                        select(i),
                                        0,
                                    )),
                            )
                        })
                        .into_any_element(),
                ),
                ChatItem::Assistant(t) => {
                    let streaming = busy && last;
                    // The cursor blinks at the end of the text (inline).
                    let blink = ((now.duration_since(a_started(a)).as_secs_f32() * 2.0) as u32)
                        .is_multiple_of(2);
                    let caret = streaming.then_some(if blink { " ▍" } else { "  " });
                    out.push(crate::markdown::render(&clean(t), caret, select(i)));
                }
                ChatItem::Thinking {
                    text,
                    started,
                    ended,
                    open,
                } => {
                    let open = *open;
                    let done = ended.is_some();
                    let secs = ended.unwrap_or(now).duration_since(*started).as_secs_f32();
                    let index = i;
                    // The digit is a separate piece so it takes the parent's (hover-dependent) color.
                    let header_label = if done {
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(4.))
                            .child("Thought for")
                            .child(theme::num(div()).child(format!("{:.0}", secs.max(1.0))))
                            .child("s")
                    } else {
                        div().child("Thinking…")
                    };
                    let shimmer = if done || crate::theme::reduce_motion() {
                        1.0
                    } else {
                        0.55 + 0.45 * (secs * 3.0).sin().abs()
                    };
                    out.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id(("thinking", index))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .text_size(px(13.))
                                    .text_color(theme::muted())
                                    .hover(|s| theme::state_text(s, theme::fg2(), Some(13.), None))
                                    .child(theme::icon("sparkles", 13.).text_color(theme::muted()))
                                    .child(div().opacity(shimmer).child(header_label))
                                    .child(
                                        theme::icon(
                                            if open { "chevron-up" } else { "chevron-down" },
                                            12.,
                                        )
                                        .text_color(theme::faint()),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(ChatItem::Thinking { open, .. }) =
                                            this.assistant.chat.get_mut(index)
                                        {
                                            *open = !*open;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .when(open, |d| {
                                d.child(
                                    div()
                                        .ml(px(6.))
                                        .pl(px(12.))
                                        .border_l_1()
                                        .border_color(theme::border())
                                        .text_size(px(12.))
                                        .line_height(px(18.))
                                        .text_color(theme::muted())
                                        .child(text.trim().to_string())
                                        .reveal(("thinking-text", index)),
                                )
                            })
                            .into_any_element(),
                    );
                }
                ChatItem::TurnDone {
                    secs,
                    tools,
                    cancelled,
                    label,
                } => {
                    let can_undo = last && undo_label.as_deref() == Some(label.as_str()) && !busy;
                    let (icon, icon_fg, icon_bg, title) = if *cancelled {
                        ("square", theme::muted(), theme::raised(), "Stopped")
                    } else {
                        ("check", theme::success(), theme::success_bg(), "Done")
                    };
                    out.push(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .mt(px(4.))
                            .pl(px(6.))
                            .pr(px(6.))
                            .h(px(36.))
                            .rounded_full()
                            .bg(theme::card())
                            .border_1()
                            .border_color(theme::border())
                            .child(
                                div()
                                    .size(px(22.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(icon_bg)
                                    .child(theme::icon(icon, 12.).text_color(icon_fg)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::fg())
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme::muted())
                                    .child(theme::mixed(format!("{tools} steps · {secs:.0}s"))),
                            )
                            .when(can_undo, |d| {
                                d.child(
                                    div()
                                        .id("undo-turn")
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .px(px(9.))
                                        .h(px(24.))
                                        .rounded_full()
                                        .bg(theme::raised())
                                        .text_size(px(11.5))
                                        .text_color(theme::fg2())
                                        .hover(|s| s.bg(theme::hover()).text_color(theme::fg()))
                                        .child(theme::icon("undo-2", 12.).text_color(theme::fg2()))
                                        .child("Undo")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.undo();
                                            cx.notify();
                                        })),
                                )
                            })
                            .into_any_element(),
                    );
                }
                ChatItem::Permission {
                    id,
                    title,
                    choices,
                    answer,
                } => out.push(self.permission_card(*id, title, choices, answer.as_ref(), cx)),
                ChatItem::NotInstalled(kind) => out.push(self.not_installed_card(*kind, cx)),
                ChatItem::Info(t) => out.push(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::faint())
                        .child(t.clone())
                        .into_any_element(),
                ),
                ChatItem::Error(t) => {
                    let disconnected = connection_error(t);
                    // A process exit can report both a closed transport and its exit status.
                    // Keep both diagnostics in history, but show one recovery instruction.
                    let repeated = disconnected
                        && i > 0
                        && matches!(&chat[i - 1], ChatItem::Error(previous) if connection_error(previous));
                    if !repeated {
                        out.push(
                            div()
                                .id(("chat-error", i))
                                .p(px(10.))
                                .rounded(px(theme::RADIUS))
                                .bg(theme::danger_bg())
                                .border_1()
                                .border_color(theme::danger())
                                .text_size(px(theme::TEXT_SM))
                                .text_color(theme::danger_text())
                                .when(disconnected, |d| d.tooltip(theme::tooltip(t.clone())))
                                .child(if disconnected {
                                    "Assistant disconnected: send a message to reconnect"
                                        .to_string()
                                } else {
                                    t.clone()
                                })
                                .into_any_element(),
                        );
                    }
                }
            }
            i += 1;
        }
        // The agent is working but not writing/thinking yet: loading indicator.
        let waiting = busy
            && !matches!(
                chat.last(),
                Some(ChatItem::Assistant(_)) | Some(ChatItem::Thinking { ended: None, .. })
            );
        if waiting {
            let elapsed = a.turn_started.map_or(0.0, |s| s.elapsed().as_secs_f32());
            let label = if matches!(a.status, AgentStatus::Starting) {
                "Starting"
            } else {
                "Thinking"
            };
            out.push(loader(label, elapsed));
        }
        out
    }

    /// Consecutive tool calls: header (collapsible) + rows, and the frames the agent looked at
    /// (open or not: they are what it is judging).
    fn tool_group(&self, start: usize, tools: &[ChatItem], cx: &mut Context<Self>) -> AnyElement {
        let rows = tools
            .iter()
            .filter_map(|t| match t {
                ChatItem::Tool { title, status, .. } => {
                    let (icon, verb) = tool_meta(title);
                    Some(crate::chat_view::ToolRow {
                        icon,
                        verb,
                        status: *status,
                    })
                }
                _ => None,
            })
            .collect();
        let toggled = self.assistant.toggled_groups.contains(&start);
        crate::chat_view::tool_group(
            "tool-group",
            start,
            rows,
            toggled,
            cx.listener(move |this, _, _, cx| {
                let set = &mut this.assistant.toggled_groups;
                if !set.remove(&start) {
                    set.insert(start);
                }
                cx.notify();
            }),
        )
        .children(self.tool_frames(start, tools))
        .into_any_element()
    }
}

/// A fixed start instant for the cursor blink.
fn a_started(a: &Assistant) -> Instant {
    a.turn_started
        .unwrap_or_else(|| *BLINK_EPOCH.get_or_init(Instant::now))
}

static BLINK_EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// "⏎ to send, ⇧⏎ for a new line" over the empty prompt field.
fn prompt_hint() -> AnyElement {
    let key = |name: &str| theme::icon(name, 14.).text_color(theme::faint());
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(20.))
        .flex()
        .items_center()
        .gap(px(3.))
        // The prompt field's text size, so the hint reads like a placeholder.
        .text_size(px(13.))
        .text_color(theme::faint())
        .child(key("key-return"))
        .child(div().mr(px(1.)).child("to send,"))
        .child(
            div()
                .flex_none()
                .flex()
                .child(key("key-shift"))
                .child(key("key-return")),
        )
        .child("for a new line")
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_agents_name_for_a_tool_shows_the_same_row() {
        let apply = tool_meta("mcp__motioon__apply_ops");
        assert_eq!(tool_meta("mcp.motioon.apply_ops"), apply);
        assert_eq!(tool_meta("mcp.motioon_session.apply_ops"), apply);
        assert_eq!(tool_meta("mcp__motioon_session__apply_ops"), apply);
    }

    #[test]
    fn a_chat_saved_with_agents_by_their_labels_reads_back() {
        let dir = std::env::temp_dir().join(format!("motioon-chat-labels-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("history.json");
        let old = serde_json::json!({
            "agent": AgentKind::Codex.label(),
            "session_id": "s-codex",
            "other_sessions": {AgentKind::Claude.label(): "s-claude"},
            "items": [{"type": "user", "text": "Hello"}],
        });
        std::fs::write(&file, old.to_string()).unwrap();
        let (kind, session, others, _) = read_history(&file).unwrap();
        assert_eq!(kind, Some(AgentKind::Codex));
        assert_eq!(session.as_deref(), Some("s-codex"));
        assert_eq!(
            others.get(AgentKind::Claude.id()).map(String::as_str),
            Some("s-claude")
        );
        // Written again by id.
        write_history(
            &file,
            AgentKind::Codex,
            session.as_deref(),
            &others,
            &[ChatItem::User("Hello".into(), Vec::new(), Vec::new())],
        )
        .unwrap();
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(saved["agent"], AgentKind::Codex.id());
        assert_eq!(saved["other_sessions"][AgentKind::Claude.id()], "s-claude");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_chat_reads_back_as_it_was_saved_and_is_archived_and_emptied() {
        let dir = std::env::temp_dir().join(format!("motioon-chat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir
            .join(motioon_model::bundle::CHAT_DIR)
            .join("history.json");
        let chat = vec![
            ChatItem::User(
                "Make the title bigger".into(),
                vec![SentLayer {
                    name: "Title".into(),
                    icon: "type".into(),
                    id: None,
                }],
                vec!["chat/attachments/a.png".into()],
            ),
            ChatItem::Thinking {
                text: "thinking".into(),
                started: Instant::now(),
                ended: Some(Instant::now()),
                open: false,
            },
            ChatItem::Tool {
                id: "t1".into(),
                title: "apply_ops".into(),
                status: ToolStatus::Done,
                images: vec!["chat/frames/1-0.png".into()],
            },
            ChatItem::Permission {
                id: 3,
                title: "Bash: ls".into(),
                choices: Vec::new(),
                answer: Some(("Deny".into(), false)),
            },
            ChatItem::Assistant("Done, **made it bigger**.".into()),
            ChatItem::TurnDone {
                secs: 4.0,
                tools: 1,
                cancelled: false,
                label: "AI: Make the title bigger".into(),
            },
            ChatItem::Info(LOADED_INFO.into()),
        ];
        let mut others = std::collections::HashMap::new();
        others.insert(AgentKind::Claude.id().to_string(), "sess-0".to_string());
        write_history(&file, AgentKind::Codex, Some("sess-1"), &others, &chat).unwrap();
        let (kind, session, back_others, mut back) =
            read_history(&file).expect("the history reads back");
        assert_eq!(
            back_others.get(AgentKind::Claude.id()).map(String::as_str),
            Some("sess-0")
        );
        assert_eq!(kind, Some(AgentKind::Codex));
        assert_eq!(session.as_deref(), Some("sess-1"));
        // Loading info is not saved.
        assert_eq!(back.len(), 6);
        assert!(matches!(&back[4], ChatItem::Assistant(t) if t.contains("made it bigger")));
        // The layers selected when the message was sent are kept.
        assert!(
            matches!(&back[0], ChatItem::User(_, l, _) if l.len() == 1 && l[0].name == "Title" && l[0].icon == "type")
        );
        assert!(
            matches!(&back[3], ChatItem::Permission { answer: Some((n, false)), .. } if n == "Deny")
        );
        // Transcript: excluding the last user message (the one being sent now).
        assert!(transcript(&back).is_empty());
        back.push(ChatItem::User(
            "Change the color".into(),
            Vec::new(),
            Vec::new(),
        ));
        let t = transcript(&back);
        assert!(
            t.contains("User: Make the title bigger") && t.contains("Assistant: Done"),
            "{t}"
        );
        assert!(!t.contains("Change the color"));

        // Archive: the active chat is moved, shown in the list with its title and message count.
        let id = archive_current(&file)
            .unwrap()
            .expect("the chat is archived");
        assert!(!file.exists());
        let list = list_archive(&file);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, id);
        assert_eq!(list[0].title, "Make the title bigger");
        assert_eq!(list[0].messages, 2);
        // Reopen: from the archive to the active file.
        open_archived_file(&file, &id).unwrap();
        assert!(file.is_file() && list_archive(&file).is_empty());

        // When an empty chat is saved, the file is deleted.
        write_history(&file, AgentKind::Codex, None, &Default::default(), &[]).unwrap();
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_chat_that_cannot_be_archived_stays_where_it_is_and_says_why() {
        let dir = std::env::temp_dir().join(format!("motioon-chat-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir
            .join(motioon_model::bundle::CHAT_DIR)
            .join("history.json");
        let chat = [ChatItem::User("Keep me".into(), Vec::new(), Vec::new())];
        write_history(&file, AgentKind::Claude, None, &Default::default(), &chat).unwrap();
        let archive = archive_dir(&file).unwrap();
        std::fs::create_dir_all(&archive).unwrap();
        std::fs::write(
            archive.join("1.json"),
            "{\"agent\":\"claude\",\"items\":[]}",
        )
        .unwrap();
        // The archive folder takes no new file: the current chat cannot be moved there.
        let mut perms = std::fs::metadata(&archive).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o555);
        std::fs::set_permissions(&archive, perms.clone()).unwrap();
        assert!(archive_current(&file).is_err());
        assert!(open_archived_file(&file, "1").is_err());
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
        std::fs::set_permissions(&archive, perms).unwrap();
        // The current chat is still the active one, as it was.
        let (_, _, _, back) = read_history(&file).unwrap();
        assert!(matches!(&back[..], [ChatItem::User(t, ..)] if t == "Keep me"));
        // A chat file that does not read is kept aside, not written over by the next save.
        std::fs::write(&file, "{ not a chat").unwrap();
        let aside = set_aside_if_unreadable(&file).unwrap().unwrap();
        assert!(!file.exists() && aside.ends_with("history.unreadable.json"));
        assert_eq!(
            std::fs::read_to_string(file.with_file_name("history.unreadable.json")).unwrap(),
            "{ not a chat"
        );
        write_history(&file, AgentKind::Claude, None, &Default::default(), &chat).unwrap();
        // An archived chat that is not there is said, and nothing moves either.
        assert!(open_archived_file(&file, "missing").is_err());
        assert!(file.is_file());
        // Two archives in the same millisecond keep both.
        let first = archive_current(&file).unwrap().unwrap();
        write_history(&file, AgentKind::Claude, None, &Default::default(), &chat).unwrap();
        let second = archive_current(&file).unwrap().unwrap();
        assert_ne!(first, second);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
