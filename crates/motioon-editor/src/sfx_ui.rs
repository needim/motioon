//! Sound effects: the left panel's Sound effects tab, where a sound described in words is made
//! with ElevenLabs and put where sounds go in (the playhead, every marker or the nearest beat),
//! as agents do with `generate_sfx`; and listening to an audio layer on its own.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{AnyElement, Context, Entity, SharedString, div, prelude::*, px};
use motioon_model::{LayerId, LayerKind, Time};

use crate::editor::{Editor, JobDone};
use crate::focus::{FocusItem as _, KitNoTabs as _};
use crate::shape_ui::ShapeMenu;
use crate::theme;
use gpui_kit::component::input::InputState;

/// Where the effect goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SfxTarget {
    Playhead,
    /// Every marker of the composition.
    Markers,
    /// Beat nearest to the playhead (the ones found with "Find beats").
    Beat,
}

impl SfxTarget {
    const ALL: [SfxTarget; 3] = [SfxTarget::Playhead, SfxTarget::Markers, SfxTarget::Beat];

    fn id(self) -> &'static str {
        match self {
            SfxTarget::Playhead => "playhead",
            SfxTarget::Markers => "markers",
            SfxTarget::Beat => "beat",
        }
    }

    fn label(self) -> &'static str {
        match self {
            SfxTarget::Playhead => "Playhead",
            SfxTarget::Markers => "Markers",
            SfxTarget::Beat => "Nearest beat",
        }
    }
}

pub struct SfxBrowser {
    /// The sound to make, in words ("a soft whoosh").
    pub description: Entity<InputState>,
    pub target: SfxTarget,
    /// Decoded audio of the files listened to, by path.
    cache: HashMap<String, Arc<Vec<f32>>>,
    _description: gpui::Subscription,
}

impl SfxBrowser {
    pub fn new(window: &mut gpui::Window, cx: &mut Context<Editor>) -> Self {
        let description = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Describe a sound: a soft whoosh, a door")
        });
        // The button follows what is typed.
        let sub = cx.observe(&description, |_, _, cx| cx.notify());
        Self {
            description,
            target: SfxTarget::Playhead,
            cache: HashMap::new(),
            _description: sub,
        }
    }
}

impl Editor {
    /// Moments where the effect lands, based on the selected target.
    fn sfx_cues(&self) -> Result<Vec<Time>, String> {
        let comp = self.open_comp(&self.base).ok_or("No main composition")?;
        match self.sfx.target {
            SfxTarget::Playhead => Ok(vec![self.time()]),
            SfxTarget::Markers => {
                if comp.markers.is_empty() {
                    return Err(
                        "No markers in the composition: add markers to the timeline first (M)"
                            .into(),
                    );
                }
                Ok(comp.markers.iter().map(|m| m.time).collect())
            }
            SfxTarget::Beat => {
                let beats = self.saved_beats(self.selection.as_ref());
                let now = self.t;
                let best = beats
                    .into_iter()
                    .min_by(|a, b| (a - now).abs().total_cmp(&(b - now).abs()))
                    .ok_or("No beats: select a music layer and click \"Find beats\" first")?;
                Ok(vec![Time::from_secs_f64(best)])
            }
        }
    }

    pub fn sfx_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let description = self.sfx.description.read(cx).value().trim().to_string();
        let field = div()
            .flex_1()
            .min_w_0()
            .h(px(32.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .child(theme::icon("sparkles", 13.).text_color(theme::faint()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .kit_no_tabs()
                    .child(crate::kit_field::input(&self.sfx.description, 13.)),
            );
        let target_menu = (self.shape.menu == Some(ShapeMenu::SfxTarget)).then(|| {
            SfxTarget::ALL
                .iter()
                .map(|&t| {
                    let id = format!("sfx-target-{}", t.id());
                    Editor::menu_row(
                        SharedString::from(id.clone()),
                        div().size(px(4.)).into_any_element(),
                        t.label().into(),
                        "",
                        self.sfx.target == t,
                    )
                    .relative()
                    .child(crate::debug_control::target(id.clone()))
                    .focus_item(&self.focus_items, id, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sfx.target = t;
                        this.shape.menu = None;
                        cx.notify();
                    }))
                    .into_any_element()
                })
                .collect::<Vec<_>>()
        });
        let target = {
            let menu = ShapeMenu::SfxTarget;
            let trigger = crate::shape_ui::dropdown(
                "sfx-target",
                theme::icon("arrow-down-to-line", 13.)
                    .text_color(theme::muted())
                    .into_any_element(),
                self.sfx.target.label(),
            )
            .tooltip(theme::tooltip("Where a sound goes in"))
            .child(self.menu_anchor(&menu));
            div().w(px(124.)).flex_none().child(self.popup_menu_sized(
                "sfx-target-menu",
                trigger,
                target_menu,
                gpui::size(px(160.), px(200.)),
                Editor::set_shape_menu(menu),
                cx,
            ))
        };
        let header = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(field)
            .child(target);
        let note = |text: &'static str| {
            div()
                .text_size(px(theme::TEXT_XS))
                .line_height(px(16.))
                .text_color(theme::muted())
                .child(text)
                .into_any_element()
        };
        let body: Vec<AnyElement> = if motioon_media::elevenlabs::has_api_key() {
            let ready = !description.is_empty() && self.job.is_none();
            vec![
                theme::labelled_button(
                    "sfx-generate",
                    "sparkles",
                    "Make with ElevenLabs",
                    ready,
                )
                .tooltip(
                    "A new sound from the words above, put where sounds go in (spends ElevenLabs credits)",
                )
                .w_full()
                .justify_center()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !description.is_empty() {
                        this.generate_sfx(description.clone());
                    }
                    cx.notify();
                }))
                .into_any_element(),
                note("Describe the source, the action and the space: \u{201c}short airy whoosh, close\u{201d}, \u{201c}soft UI pop\u{201d}."),
            ]
        } else {
            vec![
                note(
                    "Sound effects are made with ElevenLabs. Connect it once for every workspace on the Integrations page",
                ),
                theme::labelled_button(
                    "sfx-integrations",
                    "tab-integrations",
                    "Open Integrations",
                    true,
                )
                .w_full()
                .justify_center()
                .on_click(|_, _, cx| crate::home_integrations::open_integrations(cx))
                .into_any_element(),
            ]
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(header)
            .children(body)
            .into_any_element()
    }

    /// Makes a sound from `description` with ElevenLabs and puts it where sounds go in, its
    /// onset on each cue (one undo step), as agents do with `generate_sfx`.
    pub fn generate_sfx(&mut self, description: String) {
        let cues = match self.sfx_cues() {
            Ok(c) => c,
            Err(e) => {
                self.notify_error(e);
                return;
            }
        };
        let comp = self.comp_id();
        self.spawn_job("Making the sound", move |project, bundle| {
            let comp = project
                .composition(&comp)
                .ok_or_else(|| anyhow::anyhow!("no composition '{comp}'"))?;
            let request = motioon_media::elevenlabs::SoundRequest {
                description: description.clone(),
                ..Default::default()
            };
            let made = motioon_media::generated_sfx_commands(
                &project, &bundle, comp, &request, &cues, None, None,
            )?;
            Ok(JobDone::message(format!(
                "Added \u{201c}{description}\u{201d}: {:.1} s, made by ElevenLabs",
                made.file.dur_s
            ))
            .edit(format!("Sound effect: {description}"), made.commands))
        });
    }

    /// Plays an audio layer on its own: the layer's own file, its trim (`trim_in`, duration) and
    /// the volume at its start.
    pub fn preview_layer_audio(&mut self, id: &LayerId) {
        let Some(bundle) = self.bundle.clone() else {
            return;
        };
        let Some((comp, i)) = self.base.find_layer(id) else {
            return;
        };
        let layer = &comp.layers[i];
        let LayerKind::Audio(a) = &layer.kind else {
            return;
        };
        let Some(asset) = self.base.assets.iter().find(|x| x.id == a.asset) else {
            return;
        };
        let path = bundle.join(&asset.path);
        let (trim, dur, volume) = (
            a.trim_in.as_secs_f64(),
            layer.duration.map(|d| d.as_secs_f64()),
            a.volume.sample(Time::ZERO) as f32,
        );
        self.preview_file(&path, trim, dur, volume);
    }

    /// Plays `dur` of the file from second `from` at `volume` (the decoded audio is cached).
    fn preview_file(&mut self, path: &std::path::Path, from: f64, dur: Option<f64>, volume: f32) {
        let key = path.to_string_lossy().to_string();
        let (trim, path) = (from, path);
        let pcm = match self.sfx.cache.get(&key) {
            Some(p) => p.clone(),
            None => match motioon_media::decode_audio(path) {
                Ok(p) => {
                    let p = Arc::new(p.samples);
                    self.sfx.cache.insert(key, p.clone());
                    p
                }
                Err(e) => {
                    self.notify_error(format!("{e:#}"));
                    return;
                }
            },
        };
        let rate = motioon_media::SAMPLE_RATE as f64;
        let from = ((trim * rate) as usize * 2).min(pcm.len());
        let to = dur.map_or(pcm.len(), |d| {
            (((trim + d) * rate) as usize * 2).min(pcm.len())
        });
        let slice: Vec<f32> = pcm[from..to.max(from)].iter().map(|v| v * volume).collect();
        if let Some(player) = &self.player {
            player.preview(Arc::new(slice));
        }
    }

    /// The "Listen" button in the inspector.
    pub fn audio_preview_button(&self, id: &LayerId, cx: &mut Context<Self>) -> AnyElement {
        let id = id.clone();
        div()
            .id("layer-audio-preview")
            .h(px(26.))
            .pl(px(8.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .border_1()
            .border_color(theme::border())
            .text_size(px(theme::TEXT_XS))
            .text_color(theme::fg2())
            .hover(|s| s.bg(theme::hover()).text_color(theme::fg()))
            .child(theme::icon("play-filled", 10.).text_color(theme::accent()))
            .child("Listen")
            .tooltip(theme::tooltip("Play this layer's audio solo"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.preview_layer_audio(&id);
                cx.notify();
            }))
            .into_any_element()
    }
}
