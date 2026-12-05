//! Context menu opened by right-clicking a layer row (name or bar) in the timeline: hide / show,
//! enable / disable, solo, ordering, duplicate, split, delete, following the subject of a
//! video. Right-clicking an unselected layer selects it first; actions apply to the whole
//! selection (enable / disable and solo apply to the clicked layer). It is gpui-kit's context
//! menu on the row (`context_menu.rs`), built when it opens: each action checks again that the
//! layer is still there when it is chosen.

use gpui::{App, WeakEntity, px};
use gpui_kit::component::menu::PopupMenu;
use motioon_model::LayerKind;
use motioon_model::document::LayerId;

use crate::commands::key_text;
use crate::context_menu::{Row, heading};
use crate::editor::Editor;

#[derive(Clone)]
enum Action {
    Hide,
    Expand,
    Focus,
    Enter,
    /// A command of the table, as its keys run it.
    Command(fn(&mut Editor, &mut gpui::Window, &mut gpui::Context<Editor>)),
    DetachAudio,
    Delete,
    Mask,
    Follow,
    Beat,
    ExportSrt,
    /// A transition at the cut at this moment (the layer's start or end).
    TransitionAt(motioon_model::Time),
}

impl Editor {
    /// A layer row was right-clicked: its menu acts on the selection, so the row joins it.
    pub fn select_for_layer_menu(&mut self, id: &LayerId) {
        if !self.is_selected(id) {
            self.select_only(id.clone());
        }
    }

    fn run_layer_action(
        &mut self,
        id: &LayerId,
        action: Action,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Editor>,
    ) {
        // The menu was built when it opened: an agent may have removed the layer since.
        if self
            .open_comp(&self.base)
            .and_then(|comp| comp.layer(id))
            .is_none()
        {
            return;
        }
        match action {
            Action::Hide => self.toggle_hidden_selection(),
            Action::Expand => self.toggle_expanded_selection(id),
            Action::Focus => {
                if self.focus_layer.as_ref() != Some(id) {
                    self.focus_layer = None;
                    self.focus_in_selection(id);
                }
                self.toggle_focus();
            }
            Action::Enter => self.enter_precomp(id),
            Action::Command(run) => run(self, window, cx),
            Action::DetachAudio => self.detach_audio_selection(),
            Action::TransitionAt(at) => self.transition_at_cut(at),
            Action::Delete => {
                // Delete from the menu deletes layers (not selected keyframes).
                self.selected_keys.clear();
                self.delete_selection();
            }
            Action::Mask => self.toggle_mask_selection(),
            Action::Beat => {
                if let Some((music, _)) = self.music_with_beats(id) {
                    let edit = motioon_model::layer_ops::beat_sync(
                        &self.base,
                        id,
                        &music,
                        motioon_model::layer_ops::BeatStyle::Pulse,
                        1,
                        None,
                    );
                    match edit {
                        Ok(edit) => {
                            self.run("Pulse on the beat", edit.commands);
                        }
                        Err(e) => self.notify_error(e),
                    }
                }
            }
            Action::Follow => {
                if let Some((video, _)) = self.video_to_follow(id) {
                    self.pin_to_subject(id.clone(), video);
                }
            }
            Action::ExportSrt => self.export_srt(id),
        }
    }

    /// Writes a captions layer as an .srt file where an agent's `export_captions` writes it.
    pub(crate) fn export_srt(&mut self, id: &LayerId) {
        let bundle = motioon_model::bundle_dir(&self.project_path);
        match motioon_mcp::export_captions_to(&self.base, &bundle, &id.0, None) {
            Ok((path, _)) => self.notify_status(format!(
                "Captions exported: {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )),
            Err(e) => self.notify_error(format!(
                "Captions not exported: {}",
                e.trim_start_matches("export_captions: ")
            )),
        }
    }

    /// The music whose saved beats a layer can move on: the first layer of its composition
    /// with beats, other than itself.
    fn music_with_beats(&self, id: &LayerId) -> Option<(LayerId, String)> {
        let comp = self.open_comp(&self.base)?;
        comp.layers
            .iter()
            .filter(|l| &l.id != id)
            .find(|l| !motioon_model::layer_ops::beat_times(&self.base, &l.id).is_empty())
            .map(|l| {
                (
                    l.id.clone(),
                    if l.name.is_empty() {
                        l.id.to_string()
                    } else {
                        l.name.clone()
                    },
                )
            })
    }

    /// The video a layer can follow the subject of: the topmost video layer of its
    /// composition, for a root layer that is not itself a video or a sound.
    fn video_to_follow(&self, id: &LayerId) -> Option<(LayerId, String)> {
        let comp = self.open_comp(&self.base)?;
        let layer = comp.layer(id)?;
        if layer.parent.is_some() || matches!(layer.kind, LayerKind::Video(_) | LayerKind::Audio(_))
        {
            return None;
        }
        comp.layers
            .iter()
            .rev()
            .find(|l| matches!(l.kind, LayerKind::Video(_)))
            .map(|l| {
                (
                    l.id.clone(),
                    if l.name.is_empty() {
                        l.id.to_string()
                    } else {
                        l.name.clone()
                    },
                )
            })
    }

    /// The rows of the menu of layer `id`, onto gpui-kit's `menu`, with the keys of the
    /// commands they share.
    pub fn layer_menu(
        &self,
        id: &LayerId,
        menu: PopupMenu,
        editor: &WeakEntity<Editor>,
        cx: &App,
    ) -> PopupMenu {
        use crate::commands as c;
        let Some(comp) = self.open_comp(&self.base) else {
            return menu;
        };
        let Some(layer) = comp.layer(id) else {
            return menu;
        };
        let ids = self.selected_layers();
        let many = ids.len() > 1;
        let all_hidden = ids
            .iter()
            .all(|id| comp.layer(id).is_some_and(|l| l.hidden));
        // With several selected, any of them with rows of its own is enough.
        let expandable = ids
            .iter()
            .chain(std::iter::once(&layer.id))
            .filter_map(|id| comp.layer(id))
            .any(|l| self.is_expandable(l));
        let expanded = self.expanded.contains(&layer.id);
        let focused = self.focus_layer.as_ref() == Some(&layer.id);
        let is_precomp = matches!(layer.kind, LayerKind::Precomp(_));

        let item =
            |key: &str, icon: &str, label: String, action: Action, row: &dyn Fn(Row) -> Row| {
                let id = id.clone();
                row(Row::new(
                    format!("layer-menu-{key}"),
                    icon.to_string(),
                    label,
                ))
                .item(editor, move |this, window, cx| {
                    this.run_layer_action(&id, action.clone(), window, cx)
                })
            };
        let note = |action: &dyn gpui::Action| key_text(action, cx);
        // A row of a command: its title, icon and keys, run as its keys run it.
        let command_row_with = |key: &str, action: &dyn gpui::Action, row: &dyn Fn(Row) -> Row| {
            let command = c::command_of(action).expect("a command of the table");
            let crate::commands::Run::Editor(run) = command.spec.run else {
                unreachable!("the layer menu's commands run in the editor")
            };
            let id = id.clone();
            row(Row::command(format!("layer-menu-{key}"), command, cx)).item(
                editor,
                move |this, window, cx| {
                    this.run_layer_action(&id, Action::Command(run), window, cx)
                },
            )
        };
        let command_row =
            |key: &str, action: &dyn gpui::Action| command_row_with(key, action, &|r| r);

        let mut menu = menu.min_w(px(230.));
        if many {
            menu = menu.item(heading(format!("{} layers selected", ids.len())));
        }
        menu = menu
            .item(item(
                "hide",
                if all_hidden { "eye" } else { "eye-off" },
                if all_hidden { "Show" } else { "Hide" }.into(),
                Action::Hide,
                &|r| r.note(note(&c::ToggleHidden)),
            ))
            .item({
                let id = id.clone();
                Row::new(
                    "layer-menu-expand",
                    if expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    if expanded { "Collapse" } else { "Expand" },
                )
                .enabled(expandable)
                .item(editor, move |this, window, cx| {
                    this.run_layer_action(&id, Action::Expand, window, cx)
                })
            })
            .item({
                let id = id.clone();
                Row::new(
                    "layer-menu-focus",
                    "scan",
                    if focused { "Exit focus" } else { "Focus" },
                )
                .note(note(&c::ToggleFocus))
                // Focus shows one layer; leaving it works whatever is selected.
                .enabled(focused || !many)
                .item(editor, move |this, window, cx| {
                    this.run_layer_action(&id, Action::Focus, window, cx)
                })
            });
        // Entering opens one precomp: not offered for a selection of several.
        if is_precomp && !many {
            menu = menu.item(item(
                "enter",
                "layers",
                "Enter".into(),
                Action::Enter,
                &|r| r,
            ));
        }
        menu = menu.separator();
        for (key, command) in [
            ("up", &c::BringForward as &dyn gpui::Action),
            ("down", &c::SendBackward),
            ("top", &c::BringToFront),
            ("bottom", &c::SendToBack),
        ] {
            menu = menu.item(command_row(key, command));
        }
        menu = menu.separator();
        let all_masks = ids
            .iter()
            .all(|id| comp.layer(id).is_some_and(|l| l.mask.is_some()));
        menu = menu.item({
            let id = id.clone();
            Row::new(
                "layer-menu-mask",
                "mask",
                if all_masks {
                    "Release mask"
                } else {
                    "Use as mask"
                },
            )
            .note(note(&c::UseAsMask))
            .enabled(layer.is_drawn())
            .item(editor, move |this, window, cx| {
                this.run_layer_action(&id, Action::Mask, window, cx)
            })
        });
        if !many
            && layer.is_drawn()
            && let Some((_, name)) = self.music_with_beats(&layer.id)
        {
            menu = menu.item(item(
                "beat",
                "audio-waveform",
                format!("Pulse on the beats of \u{201c}{name}\u{201d}"),
                Action::Beat,
                &|r| r,
            ));
        }
        if !many && let Some((_, name)) = self.video_to_follow(&layer.id) {
            let id = id.clone();
            menu = menu.item(
                Row::new(
                    "layer-menu-follow",
                    "scan",
                    format!("Follow the subject of \u{201c}{name}\u{201d}"),
                )
                .enabled(self.job.is_none())
                .item(editor, move |this, window, cx| {
                    // The menu was built when it opened: an analysis may have started since.
                    if this.job.is_none() {
                        this.run_layer_action(&id, Action::Follow, window, cx);
                    }
                }),
            );
        }
        menu = menu
            .separator()
            .item(command_row("duplicate", &c::DuplicateLayer))
            .item(command_row("split", &c::SplitLayer));
        // A transition at the cut where it starts or ends, as an agent's `transition` op.
        if !many && layer.parent.is_none() {
            let kind = self.cut_transition_kind();
            let cuts = [
                (
                    "transition-start",
                    "Transition at its start",
                    Some(layer.start),
                ),
                ("transition-end", "Transition at its end", layer.fixed_end()),
            ];
            for (key, label, at) in cuts {
                let Some(at) = at.filter(|at| self.cut_edit(*at, kind).is_ok()) else {
                    continue;
                };
                menu = menu.item(item(
                    key,
                    "ta-slide",
                    format!("{label} ({})", kind.label().to_lowercase()),
                    Action::TransitionAt(at),
                    &|r| r,
                ));
            }
        }
        if !many && matches!(layer.kind, LayerKind::Captions(_)) {
            menu = menu.item(item(
                "export-srt",
                "captions",
                "Export captions as .srt".into(),
                Action::ExportSrt,
                &|r| r,
            ));
        }
        if self.can_detach_audio() {
            menu = menu.item(item(
                "detach",
                "music",
                "Detach audio".into(),
                Action::DetachAudio,
                &|r| r,
            ));
        }
        menu.separator()
            .item(item(
                "delete",
                "trash-2",
                if many { "Delete layers" } else { "Delete" }.into(),
                Action::Delete,
                &|r| r.note(note(&c::DeleteLayer)).danger(),
            ))
            .item(command_row_with("ripple", &c::RippleDelete, &|r| {
                r.danger()
            }))
    }
}
