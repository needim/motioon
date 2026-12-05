//! An open project session: the document, undo history, and disk sync.
//!
//! The editor and the MCP server share the same session (`Arc<Mutex<Session>>`), so the
//! user's and the AI's changes merge into a single undo stack.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::bundle::{DiskWatch, OnDisk};
use crate::command::{self, Command, History};
use crate::document::Project;
use crate::workspace::{WorkspaceCommand, WorkspaceSession};
use crate::{LoadError, project_file};

/// Why a command group could not be applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyError {
    /// Index of the failing command; `None` when the resulting document is invalid.
    pub index: Option<usize>,
    pub message: String,
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.index {
            Some(i) => write!(f, "op #{i}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for ApplyError {}

/// What the person at the editor is looking at, so an agent asked to "make this bigger"
/// knows what "this" is. The editor keeps it current; nothing else writes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditorView {
    /// The selected layers, in the order they were picked.
    pub selected: Vec<crate::LayerId>,
    pub playhead: crate::Time,
    /// The format the canvas shows.
    pub format: Option<crate::FormatId>,
    /// The composition that is open (the main one, or a precomp the user stepped into).
    pub comp: Option<crate::CompId>,
    /// Long jobs the editor is running ("Captions"), so they are not started twice.
    pub jobs: Vec<String>,
}

pub struct Session {
    path: PathBuf,
    /// The document file, resolved once when the session opens. Resolving it again on every
    /// save would turn a bundle that was moved away into a plain file at the bundle's path.
    file: PathBuf,
    project: Project,
    history: History,
    /// The document file and the storyboard file as last seen on disk.
    on_disk: DiskWatch,
    revision: u64,
    /// The document's starting state during live edits such as dragging.
    preview_base: Option<Project>,
    /// Why the last save failed; `None` once a save succeeds again.
    save_error: Option<String>,
    /// Why the document, changed on disk, could not be read again, and the file that could
    /// not be read; `None` once it is read or saved over.
    load_error: Option<(String, PathBuf)>,
    editor_view: Option<EditorView>,
    /// The workspace the project is in, with its own undo history.
    workspace: Option<WorkspaceSession>,
    /// Which history each undoable step is in, oldest first, so undo goes back through the
    /// project's and the workspace's changes in the order they were made.
    order: Vec<Which>,
    redo_order: Vec<Which>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Project,
    Workspace,
}

fn watch(file: &Path) -> DiskWatch {
    DiskWatch::new(file.to_path_buf(), crate::storyboard::file_for(file))
}

impl Session {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, LoadError> {
        let path = path.into();
        let file = project_file(&path);
        // The workspace first: the document is loaded (and validated) with its brand kit
        // and live components.
        let workspace = crate::workspace::open_around(&file, |dir| WorkspaceSession::open(dir));
        let project = Project::load(&file, workspace.as_ref().map(|w| (w.dir(), w.workspace())))?;
        Ok(Self {
            workspace,
            order: Vec::new(),
            redo_order: Vec::new(),
            on_disk: watch(&file),
            path,
            file,
            project,
            history: History::default(),
            revision: 0,
            preview_base: None,
            save_error: None,
            load_error: None,
            editor_view: None,
        })
    }

    /// What the editor shows right now, if an editor has the project open (see [`EditorView`]).
    pub fn editor_view(&self) -> Option<&EditorView> {
        self.editor_view.as_ref()
    }

    /// The editor says what it shows. Not part of the document: not saved, not undone.
    pub fn set_editor_view(&mut self, view: EditorView) {
        self.editor_view = Some(view);
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// The workspace the project is in, if it is in one.
    pub fn workspace(&self) -> Option<&WorkspaceSession> {
        self.workspace.as_ref()
    }

    /// The brand kit the project inherits: its workspace's design system as it is now
    /// ([`Brand::empty`](crate::Brand::empty) outside a workspace). What `for_format`,
    /// `effective_brand` and `validate` take with [`Session::project`].
    pub fn inherited(&self) -> &crate::Brand {
        self.workspace
            .as_ref()
            .map_or(crate::Brand::empty(), |w| &w.workspace().design_system)
    }

    /// Changes the project's workspace as one undo step of the workspace's history; the
    /// editor's undo goes back through it in turn with the project's own steps.
    pub fn execute_workspace(
        &mut self,
        label: impl Into<String>,
        commands: Vec<WorkspaceCommand>,
    ) -> Result<(), String> {
        let Some(ws) = self.workspace.as_mut() else {
            return Err("this project is not in a workspace. Nothing was changed.".into());
        };
        let before = ws.revision();
        ws.execute(label, commands)?;
        if ws.revision() != before {
            self.order.push(Which::Workspace);
            self.redo_order.clear();
            // The project reads the workspace (its brand kit, its components): it looks
            // different now.
            self.revision += 1;
            self.sync_components();
        }
        Ok(())
    }

    /// [`WorkspaceSession::remove_media`] for the project's workspace, as one undo step of the
    /// workspace's history.
    pub fn remove_workspace_media(
        &mut self,
        label: impl Into<String>,
        file: &str,
    ) -> Result<crate::workspace::MediaRemoved, String> {
        let Some(ws) = self.workspace.as_ref() else {
            return Err("this project is not in a workspace. Nothing was changed.".into());
        };
        let (commands, was_logo) = crate::workspace::remove_media(ws.workspace(), file)?;
        let dir = ws.dir().to_path_buf();
        self.execute_workspace(label, commands)?;
        Ok(crate::workspace::MediaRemoved {
            was_logo,
            set_aside: crate::workspace::set_media_aside(&dir, file),
        })
    }

    /// Puts the workspace's components into the compositions that show them live.
    fn sync_components(&mut self) {
        let Some(ws) = &self.workspace else { return };
        let roots = (ws.dir(), self.file.parent());
        if crate::workspace::apply_components(&mut self.project, ws.workspace(), roots) {
            if let Some(base) = self.preview_base.as_mut() {
                crate::workspace::apply_components(base, ws.workspace(), roots);
            }
            self.revision += 1;
        }
    }

    /// The history the next undo goes to.
    fn next_undo(&self) -> Option<Which> {
        let ws = self.workspace.as_ref().is_some_and(|w| w.can_undo());
        match self.order.last() {
            Some(Which::Workspace) if ws => Some(Which::Workspace),
            _ if self.history.can_undo() => Some(Which::Project),
            _ if ws => Some(Which::Workspace),
            _ => None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The bundle was moved to `to` (a made video's work copy published as its edit): the
    /// session goes on there, with its document and its undo history. Changes made since the
    /// move (by whoever moved it) are read on the next `refresh`.
    pub fn moved_to(&mut self, to: impl Into<PathBuf>) {
        let to = to.into();
        self.file = project_file(&to);
        self.path = to;
        // The version on disk is taken as unseen, so a refresh reads what was published.
        self.on_disk
            .moved_to(self.file.clone(), crate::storyboard::file_for(&self.file));
        self.save_error = None;
        self.load_error = None;
    }

    /// Incremented on every document change; the UI uses it for redraws and caching.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Set while the document in memory is newer than the file: the last save failed
    /// (disk full, no permission, the bundle was moved). The next change tries again.
    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    /// Why what is on disk could not be read again (the document, else its workspace), while
    /// it lasts: the document in memory is then not the file. Kept until the file is read or
    /// this session saves over it, not cleared by the next change.
    pub fn load_error(&self) -> Option<String> {
        self.load_error
            .as_ref()
            .map(|(e, _)| e.clone())
            .or_else(|| {
                self.workspace
                    .as_ref()?
                    .load_error()
                    .map(|e| format!("The workspace could not be read again: {e}"))
            })
    }

    /// Saves again after a failed save. `true` if the file is up to date.
    pub fn retry_save(&mut self) -> bool {
        if self.save_error.is_some() && self.preview_base.is_none() {
            self.save();
        }
        self.save_error.is_none()
    }

    pub fn can_undo(&self) -> bool {
        self.next_undo().is_some()
    }

    /// Label of the step to be undone (e.g. "AI: …").
    pub fn undo_label(&self) -> Option<&str> {
        match self.next_undo()? {
            Which::Workspace => self.workspace.as_ref()?.undo_label(),
            Which::Project => self.history.undo_label(),
        }
    }

    /// How many steps undo can go back, the project's and the workspace's together: a turn
    /// of an agent that made `n` steps is undone by `n` undos while this is what it left.
    pub fn undo_depth(&self) -> usize {
        self.order.len()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo() || self.workspace.as_ref().is_some_and(|w| w.can_redo())
    }

    /// The layers the last `steps` undo steps of the document changed.
    pub fn recent_layers(&self, steps: usize) -> std::collections::HashSet<String> {
        self.history
            .recent_layers(steps, |id| self.project.find_layer(&id.into()).is_some())
    }

    /// Labels of the undoable steps (oldest first) and of the redoable ones (next redo first).
    pub fn history_labels(&self) -> (Vec<String>, Vec<String>) {
        let (undo, redo) = self.history.labels();
        let owned = |v: Vec<&str>| v.into_iter().map(str::to_string).collect();
        (owned(undo), owned(redo))
    }

    /// Tries the commands without changing the document: reports which command would fail and
    /// why, or whether the result would be invalid.
    pub fn check(&self, commands: &[Command]) -> Result<(), ApplyError> {
        let mut trial = self.project.clone();
        for (i, c) in commands.iter().enumerate() {
            command::apply(&mut trial, c.clone()).map_err(|e| ApplyError {
                index: Some(i),
                message: e.to_string(),
            })?;
        }
        // A composition that shows a workspace component live is the component: a change to
        // it would be undone by the next sync, so it is refused with what to do instead.
        if let Some(ws) = &self.workspace {
            let mut synced = trial.clone();
            crate::workspace::apply_components(&mut synced, ws.workspace(), (ws.dir(), None));
            for c in trial.compositions.iter().filter(|c| c.component.is_some()) {
                let nested = crate::component_package::inner_comp_prefix(&c.id);
                let internal = |id: &crate::CompId| id == &c.id || id.0.starts_with(&nested);
                let overwritten = trial.compositions.iter().any(|part| {
                    internal(&part.id) && synced.composition(&part.id).is_some_and(|s| s != part)
                }) || synced
                    .compositions
                    .iter()
                    .any(|part| internal(&part.id) && trial.composition(&part.id).is_none());
                let layer_prefix = crate::component_package::inner_layer_prefix(&c.id);
                let override_changed =
                    trial
                        .formats
                        .iter()
                        .zip(&synced.formats)
                        .any(|(before, after)| {
                            let extra = |a: &crate::Format, b: &crate::Format| {
                                a.overrides.iter().any(|entry| {
                                    entry.layer.0.starts_with(&layer_prefix)
                                        && !b.overrides.contains(entry)
                                })
                            };
                            let changed = self.project.format(&before.id).is_none_or(|current| {
                                extra(current, before) || extra(before, current)
                            });
                            changed && (extra(before, after) || extra(after, before))
                        });
                if overwritten || override_changed {
                    return Err(ApplyError {
                        index: None,
                        message: format!(
                            "composition '{}' shows the workspace component '{}' live, so it changes with the component, not on its own. Detach it first (detach_component) to change it in this project only, or change the component for every project (save_component with update). Nothing was changed.",
                            c.id,
                            c.component.as_deref().unwrap_or_default()
                        ),
                    });
                }
            }
        }
        let mut issues = trial.validate(self.inherited());
        // An effect value outside its range is refused when an edit sets it; one the document
        // already had stays (it loads, and draws clamped).
        let before = self.project.effect_range_issues();
        issues.extend(
            trial
                .effect_range_issues()
                .into_iter()
                .filter(|i| !before.contains(i)),
        );
        // So is a spring that would play linearly (it never settles). Only commands that
        // carry one can add one, so the document is searched only then.
        let mut carried = Vec::new();
        let sent = serde_json::to_value(commands).expect("commands are always serializable");
        crate::document::linear_springs(&sent, &mut String::new(), &mut carried);
        if !carried.is_empty() {
            let before = self.project.linear_spring_issues();
            issues.extend(
                trial
                    .linear_spring_issues()
                    .into_iter()
                    .filter(|i| !before.contains(i)),
            );
        }
        if !issues.is_empty() {
            let list: Vec<String> = issues.iter().map(|i| format!("- {i}")).collect();
            return Err(ApplyError {
                index: None,
                message: format!(
                    "the resulting document would be invalid:\n{}",
                    list.join("\n")
                ),
            });
        }
        Ok(())
    }

    /// Applies commands atomically, records them as a single undo step, and writes to
    /// disk. The same for a person at the editor and for an agent: either may change any
    /// value, and each change can be undone.
    pub fn execute(
        &mut self,
        label: impl Into<String>,
        commands: Vec<Command>,
    ) -> Result<(), ApplyError> {
        self.end_preview();
        self.check(&commands)?;
        self.apply(label, commands)
    }

    fn apply(
        &mut self,
        label: impl Into<String>,
        commands: Vec<Command>,
    ) -> Result<(), ApplyError> {
        let steps = self.history.labels().0.len();
        self.history
            .execute(&mut self.project, label, commands)
            .map_err(|e| ApplyError {
                index: None,
                message: e.to_string(),
            })?;
        // Inside a group the change joins the step already there.
        if self.history.labels().0.len() != steps {
            self.order.push(Which::Project);
            self.redo_order.clear();
        }
        self.changed();
        Ok(())
    }

    pub fn undo(&mut self) -> Result<Option<String>, String> {
        self.end_preview();
        let Some(which) = self.next_undo() else {
            return Ok(None);
        };
        if let Some(i) = self.order.iter().rposition(|w| *w == which) {
            self.order.remove(i);
        }
        self.redo_order.push(which);
        let label = match which {
            Which::Workspace => self.workspace.as_mut().and_then(|w| w.undo()),
            Which::Project => self
                .history
                .undo(&mut self.project)
                .map_err(|e| e.to_string())?,
        };
        if label.is_some() {
            self.changed();
        }
        Ok(label)
    }

    pub fn redo(&mut self) -> Result<Option<String>, String> {
        self.end_preview();
        let ws = self.workspace.as_ref().is_some_and(|w| w.can_redo());
        let which = match self.redo_order.last() {
            Some(Which::Workspace) if ws => Which::Workspace,
            _ if self.history.can_redo() => Which::Project,
            _ if ws => Which::Workspace,
            _ => return Ok(None),
        };
        if let Some(i) = self.redo_order.iter().rposition(|w| *w == which) {
            self.redo_order.remove(i);
        }
        self.order.push(which);
        let label = match which {
            Which::Workspace => self.workspace.as_mut().and_then(|w| w.redo()),
            Which::Project => self
                .history
                .redo(&mut self.project)
                .map_err(|e| e.to_string())?,
        };
        if label.is_some() {
            self.changed();
        }
        Ok(label)
    }

    /// Puts back a whole earlier document as one undo step named `label` (an agent's turn
    /// undone when its steps can no longer be counted back). Nothing happens when the document
    /// is already that one.
    pub fn restore(&mut self, label: impl Into<String>, project: Project) {
        self.end_preview();
        if project == self.project {
            return;
        }
        let before = std::mem::replace(&mut self.project, project);
        self.history.record_replaced(label, before);
        self.order.push(Which::Project);
        self.redo_order.clear();
        self.changed();
    }

    /// Starts a group: all changes until [`Session::end_group`] (e.g. all `apply_ops` calls
    /// in one AI turn) become a single undo step.
    pub fn begin_group(&mut self, label: impl Into<String>) {
        self.history.begin_group(label);
    }

    pub fn end_group(&mut self) {
        self.history.end_group();
    }

    /// Live edit: modifies the document with `commands` relative to the preview start.
    /// Not recorded in history and not saved to disk. When done, call [`Session::execute`]
    /// (commit) or [`Session::end_preview`] (cancel).
    pub fn preview(&mut self, commands: Vec<Command>) -> Result<(), ApplyError> {
        let base = self
            .preview_base
            .get_or_insert_with(|| self.project.clone())
            .clone();
        let mut next = base;
        for (i, c) in commands.into_iter().enumerate() {
            command::apply(&mut next, c).map_err(|e| ApplyError {
                index: Some(i),
                message: e.to_string(),
            })?;
        }
        self.project = next;
        self.revision += 1;
        Ok(())
    }

    /// Cancels the preview and restores the document to its pre-preview state.
    pub fn end_preview(&mut self) {
        if let Some(base) = self.preview_base.take() {
            self.project = base;
            self.revision += 1;
        }
    }

    pub fn is_previewing(&self) -> bool {
        self.preview_base.is_some()
    }

    /// Reloads the document if its file or its storyboard was changed externally. The reload
    /// becomes an undo step ("External change"), so the history up to it is kept and the
    /// reload itself can be undone. Returns `true` if the document changed.
    pub fn refresh(&mut self) -> Result<bool, LoadError> {
        // With unsaved changes the document in memory wins: loading the file now would
        // replace them with an older document. `retry_save` writes them out instead.
        if self.preview_base.is_some() || self.save_error.is_some() {
            return Ok(false);
        }
        let mut workspace_changed = false;
        if let Some(ws) = self.workspace.as_mut() {
            // A failure is kept on the workspace session (`load_error`).
            if let Ok(true) = ws.refresh() {
                workspace_changed = true;
                self.order.push(Which::Workspace);
                self.redo_order.clear();
                self.revision += 1;
                self.sync_components();
            }
        }
        Ok(self.refresh_project()? || workspace_changed)
    }

    fn refresh_project(&mut self) -> Result<bool, LoadError> {
        // The time is taken as seen even when loading fails, so the same broken file is not
        // read again and again.
        match self.on_disk.poll() {
            OnDisk::Same => return Ok(false),
            OnDisk::Changed => {}
            OnDisk::Missing => {
                // There is nothing to reload: the document in memory is the only copy, and it
                // is unsaved.
                self.save_error
                    .get_or_insert_with(|| format!("{} is missing", self.file.display()));
                return Ok(false);
            }
        }
        let ws = self.workspace.as_ref().map(|w| (w.dir(), w.workspace()));
        let loaded = Project::load(&self.file, ws)
            .inspect_err(|e| self.load_error = Some((e.to_string(), e.path().to_path_buf())))?;
        self.load_error = None;
        if loaded == self.project {
            return Ok(false);
        }
        let before = std::mem::replace(&mut self.project, loaded);
        self.history.record_replaced("External change", before);
        self.order.push(Which::Project);
        self.redo_order.clear();
        self.revision += 1;
        Ok(true)
    }

    fn changed(&mut self) {
        self.revision += 1;
        // Undoing a project step can bring back an older copy of a live component.
        self.sync_components();
        self.save();
    }

    fn save(&mut self) {
        // What is on disk could not be read: it may be someone's edit, half done. It is kept
        // beside the file rather than written over; when it cannot be, nothing is written.
        if let Some((_, unreadable)) = &self.load_error
            && unreadable.exists()
        {
            match crate::bundle::set_aside(unreadable) {
                Ok(aside) => eprintln!(
                    "motioon: {} could not be read; kept as {} and saved over",
                    unreadable.display(),
                    aside.display()
                ),
                Err(e) => {
                    self.save_error = Some(format!(
                        "could not save: {} could not be read, and could not be kept aside ({e}); \
                         nothing was written over it",
                        unreadable.display()
                    ));
                    return;
                }
            }
        }
        self.save_error = match self.project.save(&self.file) {
            Ok(()) => {
                self.load_error = None;
                None
            }
            Err(e) => {
                let message = format!("could not save {}: {e}", self.file.display());
                // Retries repeat the same failure: log it once.
                if self.save_error.as_deref() != Some(&message) {
                    eprintln!("motioon: {message}");
                }
                Some(message)
            }
        };
        self.on_disk.seen_now();
    }
}
