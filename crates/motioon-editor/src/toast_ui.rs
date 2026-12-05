//! Toasts: what just happened, at the top of the window, in the middle.
//!
//! Everything the editor has to say in passing goes here: a status ("Ran bars again"), an
//! error ("The parameters are not valid JSON"), and the offer to undo a destructive or bulk
//! edit ("Deleted 3 layers · Undo"). The newest toast is in front; older ones peek out under
//! it and unfold into a list while the pointer is over the stack. A toast goes away after a
//! few seconds (not while the pointer is over the stack), with its close button, or — for an
//! undo offer — as soon as the document changes again, since Undo would then undo something
//! else.
//!
//! A long job has one toast for its whole life: "Captions…" stays up while it runs and is
//! replaced by how it ended (toasts with the same key replace each other). A job that
//! failed stays until it is closed, since the user may have been looking elsewhere.
//!
//! [`Toasts`] is the model: the editor says things from places that have no window.
//! gpui-kit's notification list draws it: [`Editor::sync_toasts`] mirrors the model into the
//! window's list as the editor is drawn, and the list's countdown and close button take a
//! toast out of the model again.

use gpui::{Context, ElementId, SharedString, Window, prelude::*};
use gpui_kit::component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    notification::{Notification, NotificationType},
};

use crate::editor::Editor;
use motioon_model::LockExt;

/// Toasts kept at once (the oldest are dropped).
pub const KEPT: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    /// Something to know ("Focus off").
    Info,
    /// Something was done ("Deleted 3 layers", "Undone: Move layer").
    Done,
    /// Something the editor would not do, and why ("The main format can't be deleted").
    Warning,
    Error,
}

/// A message as a headline and what follows it: "Script error" / "Unexpected token in
/// expression". Messages are written as one line ("Undone: Move layer", "Captions added
/// (check the words)"); a short lead before a colon is the headline, a trailing hint in
/// parentheses goes to the second line.
pub fn headline(text: &str) -> (String, Option<String>) {
    let cap = crate::presentation::capitalize;
    let text = text.trim();
    if let Some((lead, rest)) = text.split_once(": ")
        && lead.chars().count() <= 32
        && !lead.contains(['.', '('])
        && !rest.trim().is_empty()
    {
        // "script error: Error: unexpected token" says error twice.
        let rest = rest
            .trim()
            .trim_start_matches("Error: ")
            .trim_start_matches("error: ");
        return (cap(lead), Some(cap(rest)));
    }
    if text.ends_with(')')
        && let Some(open) = text.rfind(" (")
        && open > 0
    {
        let hint = &text[open + 2..text.len() - 1];
        return (cap(&text[..open]), Some(cap(hint)));
    }
    (cap(text), None)
}

pub struct Toast {
    /// Increases with every toast: its identity on screen (the entrance plays once).
    pub id: u64,
    pub text: String,
    pub kind: ToastKind,
    /// An undo offer: the document revision right after the step. Undo applies only while
    /// the document is still at it.
    pub undo: Option<u64>,
    /// Toasts with the same key are one toast: a new one takes the place of the old.
    pub key: Option<&'static str>,
    /// Stays until it is closed or replaced.
    pub sticky: bool,
}

/// Puts a toast on the stack: in place of the one with its key, or of the last one if that
/// says the same thing; the oldest that may go are dropped past [`KEPT`].
fn place(toasts: &mut Vec<Toast>, toast: Toast) {
    if toast.key.is_some() {
        toasts.retain(|t| t.key != toast.key);
    } else if let Some(last) = toasts.last()
        && last.key.is_none()
        && last.text == toast.text
        && last.kind == toast.kind
    {
        // The same thing said twice in a row is one toast, shown again.
        toasts.pop();
    }
    toasts.push(toast);
    while toasts.len() > KEPT {
        // Sticky ones are waiting to be read: the others go first.
        let drop = toasts.iter().position(|t| !t.sticky).unwrap_or(0);
        toasts.remove(drop);
    }
}

impl Toast {
    /// Its place in the notification list: a keyed toast keeps the place of its key, so the
    /// one that replaces it is drawn in its stead.
    fn slot(&self) -> ElementId {
        match self.key {
            Some(key) => ElementId::Name(SharedString::new_static(key)),
            None => ("toast", self.id as usize).into(),
        }
    }
}

/// The toasts: the model, oldest first, and what gpui-kit's notification list has of it.
#[derive(Default)]
pub struct Toasts {
    list: Vec<Toast>,
    shown: Vec<Shown>,
    seq: u64,
}

/// A toast in the notification list: the model's toast and the place it was pushed to.
struct Shown {
    toast: u64,
    slot: ElementId,
}

impl Editor {
    fn push_toast(&mut self, kind: ToastKind, text: String, undo: Option<u64>) {
        self.put_toast(kind, text, undo, None, false);
    }

    fn put_toast(
        &mut self,
        kind: ToastKind,
        text: String,
        undo: Option<u64>,
        key: Option<&'static str>,
        sticky: bool,
    ) {
        // Tests read the toasts from a file (`DebugLaunch::toasts`), a line each.
        if let Some(file) = &crate::debug_control::launch().toasts {
            use std::io::Write as _;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)
            {
                let _ = writeln!(f, "{text}");
            }
        }
        self.toasts.seq += 1;
        place(
            &mut self.toasts.list,
            Toast {
                id: self.toasts.seq,
                text,
                kind,
                undo,
                key,
                sticky,
            },
        );
    }

    /// Says that a long job is running. Stays up until [`Editor::notify_result`] with the
    /// same key says how it ended (or [`Editor::dismiss_toast`]).
    pub fn notify_working(&mut self, key: &'static str, msg: impl Into<String>) {
        self.put_toast(ToastKind::Info, msg.into(), None, Some(key), true);
    }

    /// How the job of [`Editor::notify_working`] ended, in place of its toast. A failure
    /// stays until it is closed.
    pub fn notify_result(&mut self, key: &'static str, result: Result<String, String>) {
        match result {
            Ok(msg) => self.put_toast(ToastKind::Done, msg, None, Some(key), false),
            Err(msg) => self.put_toast(ToastKind::Error, msg, None, Some(key), true),
        }
    }

    /// Takes down the toast with this key, if it is up.
    pub fn dismiss_toast(&mut self, key: &'static str) {
        self.toasts.list.retain(|t| t.key != Some(key));
    }

    /// Says that the editor would not do something, and why.
    pub fn notify_warning(&mut self, msg: impl Into<String>) {
        self.push_toast(ToastKind::Warning, msg.into(), None);
    }

    /// Says something in passing.
    pub fn notify_status(&mut self, msg: impl Into<String>) {
        self.push_toast(ToastKind::Info, msg.into(), None);
    }

    /// Says which way a switch now is. The toasts of one switch share a key, so flipping it
    /// back and forth shows one toast, not a stack of them.
    pub fn notify_switch(&mut self, key: &'static str, msg: impl Into<String>) {
        self.put_toast(ToastKind::Info, msg.into(), None, Some(key), false);
    }

    /// Says that something was done.
    pub fn notify_done(&mut self, msg: impl Into<String>) {
        self.push_toast(ToastKind::Done, msg.into(), None);
    }

    /// Says that something did not work.
    pub fn notify_error(&mut self, msg: impl Into<String>) {
        self.push_toast(ToastKind::Error, msg.into(), None);
    }

    /// Offers Undo for the step that was just executed. One offer at a time: a new one
    /// replaces the previous (which Undo would no longer reach).
    pub fn offer_undo(&mut self, text: impl Into<String>) {
        let revision = self.session.locked().revision();
        self.toasts.list.retain(|t| t.undo.is_none());
        self.push_toast(ToastKind::Done, text.into(), Some(revision));
    }

    /// The document revision now (to pass to [`Editor::offer_undo_since`]).
    pub fn doc_revision(&self) -> u64 {
        self.session.locked().revision()
    }

    /// Offers Undo if the document changed since `before` (the edit was applied).
    pub fn offer_undo_since(&mut self, before: u64, text: impl Into<String>) {
        if self.doc_revision() != before {
            self.offer_undo(text);
        }
    }

    /// Drops the undo offers that went stale: Undo would now undo something else.
    fn drop_stale_offers(&mut self) {
        if !self.toasts.list.iter().any(|t| t.undo.is_some()) {
            return;
        }
        let Some(revision) = self.session.try_lock().ok().map(|s| s.revision()) else {
            return;
        };
        self.toasts
            .list
            .retain(|t| t.undo.is_none_or(|at| at == revision));
    }

    /// Undoes the step of an undo offer if it is still the latest change.
    fn undo_from_toast(&mut self, id: u64) {
        let Some(at) = self.toasts.list.iter().position(|t| t.id == id) else {
            return;
        };
        let toast = self.toasts.list.remove(at);
        if toast.undo == Some(self.session.locked().revision()) {
            self.undo();
        }
    }

    /// Brings the window's notification list in line with the model, after this draw (the
    /// list is the window root's, which is not changed while the editor is drawn).
    pub fn sync_toasts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_stale_offers();
        let same = self.toasts.list.len() == self.toasts.shown.len()
            && self
                .toasts
                .list
                .iter()
                .zip(&self.toasts.shown)
                .all(|(t, s)| t.id == s.toast);
        if !same {
            cx.defer_in(window, |this, window, cx| this.mirror_toasts(window, cx));
        }
    }

    fn mirror_toasts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_stale_offers();
        let shown: Vec<Shown> = self
            .toasts
            .list
            .iter()
            .map(|t| Shown {
                toast: t.id,
                slot: t.slot(),
            })
            .collect();
        // Gone from the model. A keyed toast replaced by its successor is not taken down:
        // pushing the successor to the same place replaces it.
        for gone in &self.toasts.shown {
            if !shown.iter().any(|s| s.slot == gone.slot) {
                window.remove_notification1::<Toast>(gone.slot.clone(), cx);
            }
        }
        for toast in &self.toasts.list {
            if !self.toasts.shown.iter().any(|s| s.toast == toast.id) {
                let note = self.notification(toast, cx);
                window.push_notification(note, cx);
            }
        }
        self.toasts.shown = shown;
    }

    /// A toast as gpui-kit draws it: the kind's mark, the headline, the rest on a second
    /// line, and Undo for an undo offer.
    fn notification(&self, toast: &Toast, cx: &mut Context<Self>) -> Notification {
        let id = toast.id;
        let (title, detail) = headline(&toast.text);
        let kind = match toast.kind {
            ToastKind::Info => NotificationType::Info,
            ToastKind::Done => NotificationType::Success,
            ToastKind::Warning => NotificationType::Warning,
            ToastKind::Error => NotificationType::Error,
        };
        let editor = cx.weak_entity();
        let closed = editor.clone();
        let note = Notification::new()
            .id1::<Toast>(toast.slot())
            .with_type(kind)
            .title(title)
            .when_some(detail, |note, detail| note.message(detail))
            // Its time is up or it was closed: the model lets go of it too.
            .on_close(move |_, cx| {
                let _ = closed.update(cx, |this, cx| {
                    this.toasts.list.retain(|t| t.id != id);
                    cx.notify();
                });
            })
            .when(toast.undo.is_some(), |note| {
                note.action(move |_, _, _| {
                    let editor = editor.clone();
                    Button::new("toast-undo")
                        .primary()
                        .label("Undo")
                        .relative()
                        .child(crate::debug_control::target("toast-undo"))
                        .on_click(move |_, _, cx| {
                            let _ = editor.update(cx, |this, cx| {
                                this.undo_from_toast(id);
                                cx.notify();
                            });
                        })
                })
            });
        // After `action`, which keeps a toast up: an undo offer goes away on its own too.
        note.autohide(!toast.sticky)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_split_into_a_headline_and_the_rest() {
        let h = |t: &str| {
            let (title, detail) = headline(t);
            (title, detail.unwrap_or_default())
        };
        assert_eq!(
            h("Nothing to undo"),
            ("Nothing to undo".into(), String::new())
        );
        assert_eq!(
            h("Undone: Move layer"),
            ("Undone".into(), "Move layer".into())
        );
        assert_eq!(
            h("script error: Error: unexpected token in expression: '}'"),
            (
                "Script error".into(),
                "Unexpected token in expression: '}'".into()
            )
        );
        assert_eq!(
            h("Captions added (check the words)"),
            ("Captions added".into(), "Check the words".into())
        );
        // A long lead is a sentence with a colon in it, not a headline.
        let long = "The parameters of this script could not be read as they are: bad";
        assert_eq!(h(long), (long.into(), String::new()));
    }

    fn toast(id: u64, text: &str, key: Option<&'static str>, sticky: bool) -> Toast {
        Toast {
            id,
            text: text.into(),
            kind: ToastKind::Info,
            undo: None,
            key,
            sticky,
        }
    }

    #[test]
    fn a_keyed_toast_takes_the_place_of_the_one_before_it() {
        let mut toasts = Vec::new();
        place(&mut toasts, toast(1, "Captions…", Some("job"), true));
        place(&mut toasts, toast(2, "Focus off", None, false));
        place(&mut toasts, toast(3, "Captions added", Some("job"), false));
        let ids: Vec<u64> = toasts.iter().map(|t| t.id).collect();
        assert_eq!(ids, [2, 3]);
        // The same thing twice in a row is one toast.
        place(&mut toasts, toast(4, "Focus off", None, false));
        place(&mut toasts, toast(5, "Focus off", None, false));
        assert_eq!(toasts.iter().filter(|t| t.text == "Focus off").count(), 2);
        assert_eq!(toasts.last().map(|t| t.id), Some(5));
    }

    #[test]
    fn sticky_toasts_are_the_last_to_be_dropped() {
        let mut toasts = Vec::new();
        place(&mut toasts, toast(1, "Captions failed", Some("job"), true));
        for id in 2..=(KEPT as u64 + 2) {
            place(&mut toasts, toast(id, &format!("note {id}"), None, false));
        }
        assert_eq!(toasts.len(), KEPT);
        assert!(toasts.iter().any(|t| t.id == 1));
    }
}
