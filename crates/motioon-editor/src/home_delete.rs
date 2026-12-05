//! Deleting a workspace or a project from the start window, after asking. A workspace can be
//! taken off the list (its folder stays) or moved to the Trash with its projects; a project
//! is moved to the Trash. Nothing is deleted for good: the Trash gives it back.

use std::path::PathBuf;

use gpui::{Context, Window};
use motioon_model::workspace;

use crate::home::{Home, Screen};
use crate::running::{Running, Scope};

/// Stops what works on `dir` (its downloads and productions) and waits for it to stop before
/// the folder goes: cleanup uses the original output path, which may be inside the folder
/// being moved, including a worker already finalizing its file. The window remains
/// responsive while it stops. `false` when another deletion overlapping it is under way.
async fn stop_work(
    this: &gpui::WeakEntity<Home>,
    cx: &mut gpui::AsyncWindowContext,
    dir: &std::path::Path,
) -> bool {
    let stopped = this
        .update(cx, |home, cx| {
            if home
                .pending_deletions
                .iter()
                .any(|p| p.starts_with(dir) || dir.starts_with(p))
            {
                return None;
            }
            home.pending_deletions.insert(dir.to_path_buf());
            cx.notify();
            Some(Running::wait_idle(
                &home.running,
                Scope::Under(dir.to_path_buf()),
                cx,
            ))
        })
        .ok()
        .flatten();
    match stopped {
        Some(stopped) => {
            stopped.await;
            true
        }
        None => false,
    }
}

impl Home {
    /// "Remove scene" on an open scene card: an empty one at once, one with text after
    /// asking. The storyboard's history can restore either one.
    pub(crate) fn remove_scene(
        &mut self,
        name: String,
        has_text: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !has_text {
            self.take_out_scene(&name, cx);
            return;
        }
        let answer = crate::system::ask(
            window,
            cx,
            &format!("Remove the scene \"{name}\"?"),
            "What is written for it goes too. A video made already keeps it.",
            &["Remove", "Cancel"],
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |home, cx| {
                home.take_out_scene(&name, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// "Remove from the workspace" on a media file, after asking: out of the list (the logo
    /// too, when it is the logo), its file set aside so Undo brings it back.
    pub(crate) fn remove_media(
        &mut self,
        file: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let logo = self
            .current()
            .and_then(|e| e.workspace.as_ref())
            .is_some_and(|w| w.logo.file == file || w.logo.on_dark == file);
        let detail = format!(
            "Projects that already use it keep their own copy.{}",
            if logo {
                " It is the workspace's logo: the logo is cleared too."
            } else {
                ""
            }
        );
        let answer = crate::system::ask(
            window,
            cx,
            &format!("Remove \"{file}\" from the workspace's media?"),
            &detail,
            &["Remove", "Cancel"],
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |home, cx| {
                if let Some(session) = home.workspace_session() {
                    // As `home::run` says an edit's outcome: the refusal, or nothing (an
                    // earlier message is behind) unless the file could not be set aside.
                    match session.remove_media("Remove media", &file) {
                        Ok(removed) => {
                            home.error = removed.set_aside.err().map(|e| {
                                format!(
                                    "Taken out of the media, but its file is still in the media folder: {e}"
                                )
                            });
                            home.media.open = None;
                        }
                        Err(e) => home.error = Some(e),
                    }
                }
                home.reload();
                cx.notify();
            });
        })
        .detach();
    }

    /// "Delete workspace…": off the list, or to the Trash with its projects.
    pub(crate) fn delete_workspace(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        let dir = entry.path.clone();
        let name = entry
            .workspace
            .as_ref()
            .map(|w| w.name.clone())
            .unwrap_or_else(|| "this workspace".into());
        let projects = workspace::projects(&dir).len();
        let detail = format!(
            "Remove from List keeps its folder, which you can open again later. Move to Trash also moves the folder, with its {}, to the Trash. Unfinished downloads stop; completed files saved elsewhere stay.",
            crate::theme::count(projects, "project")
        );
        let answer = crate::system::ask(
            window,
            cx,
            &format!("Delete the workspace \"{name}\"?"),
            &detail,
            &["Remove from List", "Move to Trash", "Cancel"],
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = answer.await else { return };
            if answer > 1 {
                return;
            }
            if !stop_work(&this, cx, &dir).await {
                return;
            }
            let _ = this.update(cx, |home, cx| {
                home.pending_deletions.remove(&dir);
                let selected = home.current().map(|e| e.path.clone());
                // What runs for its projects stops first.
                home.forget_work_under(&dir, cx);
                if home.session.as_ref().is_some_and(|s| s.dir() == dir) {
                    home.session = None;
                }
                workspace::forget(&dir);
                if answer == 1
                    && let Err(e) = motioon_media::move_to_trash(&dir)
                {
                    home.error = Some(format!("The folder could not be moved to the Trash: {e}"));
                }
                home.infos = None;
                if selected.as_ref().is_some_and(|p| p != &dir) {
                    home.reload();
                    if let Some(index) = home
                        .entries
                        .iter()
                        .position(|e| Some(&e.path) == selected.as_ref())
                    {
                        home.selected = index;
                    }
                    cx.notify();
                    return;
                }
                home.project = None;
                home.preview = None;
                home.end_ws_chat(cx);
                home.reload();
                home.selected = 0;
                if home.entries.is_empty() {
                    home.screen = Screen::Welcome;
                } else {
                    home.open_workspace(0, crate::home::WsTab::Projects);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "Delete project…": the project's folder to the Trash.
    pub(crate) fn delete_project(
        &mut self,
        project: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = motioon_model::Loaded::open(&project)
            .map(|l| l.project.name)
            .unwrap_or_else(|_| {
                project
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            });
        let answer = crate::system::ask(
            window,
            cx,
            &format!("Move the project \"{name}\" to the Trash?"),
            "Its storyboard, media and made videos go with it. Unfinished downloads stop; completed files saved elsewhere stay. You can put it back from the Trash.",
            &["Move to Trash", "Cancel"],
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = answer.await else { return };
            if answer != 0 {
                return;
            }
            if !stop_work(&this, cx, &project).await {
                return;
            }
            let _ = this.update(cx, |home, cx| {
                home.pending_deletions.remove(&project);
                home.forget_work_under(&project, cx);
                if let Err(e) = motioon_media::move_to_trash(&project) {
                    home.error = Some(format!("The project could not be moved to the Trash: {e}"));
                }
                home.infos = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// "Delete version…": a video made of the project (its edit and what was exported into it)
    /// to the Trash; the project and its storyboard stay.
    pub(crate) fn delete_version(
        &mut self,
        dir: PathBuf,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = crate::system::ask(
            window,
            cx,
            &format!("Move {label} to the Trash?"),
            "The video and its edit go; the storyboard and the other versions stay. Unfinished downloads stop; completed files saved elsewhere stay. You can put it back from the Trash.",
            &["Move to Trash", "Cancel"],
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = answer.await else { return };
            if answer != 0 {
                return;
            }
            if !stop_work(&this, cx, &dir).await {
                return;
            }
            let _ = this.update(cx, |home, cx| {
                home.pending_deletions.remove(&dir);
                if home.preview.as_ref().is_some_and(|v| v.dir == dir) {
                    home.preview = None;
                }
                if let Some(p) = home.project.as_mut() {
                    p.preview_states.remove(&dir);
                }
                for view in home.project_views.values_mut() {
                    if view.preview.as_ref().is_some_and(|v| v.dir == dir) {
                        view.preview = None;
                    }
                    view.screen.preview_states.remove(&dir);
                }
                if let Err(e) = motioon_media::move_to_trash(&dir) {
                    home.error = Some(format!("The version could not be moved to the Trash: {e}"));
                }
                home.infos = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// Drops what worked on `dir` and closes its screens, once its work has stopped.
    fn forget_work_under(&mut self, dir: &std::path::Path, cx: &mut gpui::App) {
        self.running.update(cx, |r, cx| r.forget_under(dir, cx));
        self.project_views.retain(|path, _| !path.starts_with(dir));
        if self
            .project
            .as_ref()
            .is_some_and(|p| p.path.starts_with(dir))
        {
            self.project = None;
            self.preview = None;
        }
    }
}
