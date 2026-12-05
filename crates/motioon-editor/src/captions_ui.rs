//! The Captions tab of the left panel: where the words come from (all the sound, or one
//! audio or video layer), the spoken language, a ready-made look (the model's
//! `CAPTION_LOOKS`, shown as they look), the position and a few settings, and the button that
//! makes the captions. A look or setting picked while there is a captions layer (the selected
//! one, or else the topmost in the composition) is applied to it at once; it is also what the
//! next captions get. Agents do the same with `add_captions` and `style_captions`.
//!
//! Its Voiceover section speaks a script at the playhead with a voice of this Mac or of the
//! person's ElevenLabs account (connected on the app's Integrations page, which it links to),
//! as agents do with `add_voiceover` and `list_voices`.

use std::sync::OnceLock;

use gpui::{AnyElement, Context, Entity, SharedString, Window, div, prelude::*, px};
use gpui_kit::component::input::TextareaState;
use motioon_media::elevenlabs::ElevenVoice;
use motioon_model::{CAPTION_LOOKS, CaptionLook, CaptionPlace, CaptionStyle, LayerId, LayerKind};

use crate::editor::{CaptionRequest, Edit, Editor};
use crate::focus::{FocusItem as _, KitNoTabs as _};
use crate::shape_ui::ShapeMenu;
use crate::theme;

/// The tab's choices (kept while the editor is open) and what its voiceover says.
#[derive(Clone)]
pub struct CaptionsTab {
    /// One audio or video layer; `None`: all the sound.
    pub source: Option<LayerId>,
    /// "tr-TR"…; `None`: Auto-detect.
    pub locale: Option<String>,
    pub look: &'static str,
    pub place: CaptionPlace,
    /// How words come in (`None`: with their page).
    pub entrance: Option<motioon_model::EntranceKind>,
    /// A script to speak, with a button of its own: Enter starts a new line, and the box
    /// grows with it.
    voiceover: Entity<TextareaState>,
    /// The Look section is open (closed, its header names the look in use).
    pub look_open: bool,
    /// The Voiceover section is open (`None`: open while the composition has no sound, the
    /// one thing to caption then).
    pub voiceover_open: Option<bool>,
    /// Which voices speak (`None`: ElevenLabs when a key is set, else this Mac).
    pub engine: Option<VoiceEngine>,
    /// The ElevenLabs voice chosen, its id and name (`None`: one that speaks the caption
    /// language).
    pub eleven_voice: Option<(String, String)>,
    /// The account's voices, as far as they are known.
    pub eleven_voices: ElevenVoices,
}

/// Which voices the Voiceover section speaks with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceEngine {
    /// This Mac's (on device, free).
    Mac,
    /// The person's ElevenLabs account (their key and credits).
    ElevenLabs,
}

impl VoiceEngine {
    fn id(self) -> &'static str {
        match self {
            VoiceEngine::Mac => "mac",
            VoiceEngine::ElevenLabs => "elevenlabs",
        }
    }
}

/// The ElevenLabs account's voices: listed when the voice menu first opens.
#[derive(Clone, Debug, Default)]
pub enum ElevenVoices {
    #[default]
    NotListed,
    Listing,
    Listed(Vec<ElevenVoice>),
    Failed(String),
}

impl CaptionsTab {
    pub fn new(window: &mut Window, cx: &mut Context<Editor>) -> Self {
        Self {
            source: None,
            locale: None,
            look: CAPTION_LOOKS[0].id,
            place: CaptionPlace::Bottom,
            entrance: None,
            look_open: false,
            voiceover_open: None,
            voiceover: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("What the voice says")
                    .auto_grow(1, 8)
            }),
            engine: None,
            eleven_voice: None,
            eleven_voices: ElevenVoices::NotListed,
        }
    }
}

/// The languages speech recognition knows here, read once.
fn languages() -> &'static [(String, String)] {
    static LANGS: OnceLock<Vec<(String, String)>> = OnceLock::new();
    LANGS.get_or_init(motioon_media::speech_languages)
}

impl Editor {
    /// The voices the Voiceover section speaks with: as picked, else ElevenLabs when a key is
    /// set.
    pub fn voice_engine(&self) -> VoiceEngine {
        self.captions_tab
            .engine
            .unwrap_or(if motioon_media::elevenlabs::has_api_key() {
                VoiceEngine::ElevenLabs
            } else {
                VoiceEngine::Mac
            })
    }

    /// Lists the account's voices in the background: once, and again after a failure.
    fn list_eleven_voices(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.captions_tab.eleven_voices,
            ElevenVoices::Listing | ElevenVoices::Listed(_)
        ) || !motioon_media::elevenlabs::has_api_key()
        {
            return;
        }
        self.captions_tab.eleven_voices = ElevenVoices::Listing;
        let task = cx.background_spawn(async move {
            motioon_media::elevenlabs::voices(None).map_err(|e| format!("{e:#}"))
        });
        cx.spawn(async move |this, cx| {
            let listed = task.await;
            let _ = this.update(cx, |this, cx| {
                this.captions_tab.eleven_voices = match listed {
                    Ok(voices) => ElevenVoices::Listed(voices),
                    Err(e) => ElevenVoices::Failed(e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// The captions layer a look or setting is applied to: the selected one, else the topmost
    /// one in the open composition.
    fn caption_target(&self) -> Option<(LayerId, String)> {
        let comp = self.open_comp(&self.base)?;
        let is_captions = |id: &LayerId| {
            comp.layer(id)
                .filter(|l| matches!(l.kind, LayerKind::Captions(_)))
        };
        let layer = self.selection.as_ref().and_then(is_captions).or_else(|| {
            comp.layers
                .iter()
                .rev()
                .find(|l| matches!(l.kind, LayerKind::Captions(_)))
        })?;
        let name = if layer.name.is_empty() {
            layer.id.to_string()
        } else {
            layer.name.clone()
        };
        Some((layer.id.clone(), name))
    }

    /// Sets a look and/or a position on the target captions layer, as one undo step.
    fn style_target_captions(&mut self, look: Option<&CaptionLook>, place: Option<CaptionPlace>) {
        let Some((id, _)) = self.caption_target() else {
            return;
        };
        let Some(LayerKind::Captions(captions)) =
            self.project.find_layer(&id).map(|(c, i)| &c.layers[i].kind)
        else {
            return;
        };
        let edits: Vec<Edit> = motioon_model::caption_changes(look, place, self.format(), captions)
            .into_iter()
            .map(|(path, value)| Edit::set(&id, path, value))
            .collect();
        let label = if look.is_some() {
            "Caption look"
        } else {
            "Caption position"
        };
        self.run(label, edits);
    }

    /// Sets how the words of the target captions layer come in; one undo step.
    fn entrance_target_captions(&mut self, kind: Option<motioon_model::EntranceKind>) {
        let Some((id, _)) = self.caption_target() else {
            return;
        };
        let value = match kind {
            Some(kind) => serde_json::json!({"kind": kind, "by": "word", "duration": "0.2s"}),
            None => serde_json::Value::Null,
        };
        self.run("Caption entrance", [Edit::set(&id, "entrance", value)]);
    }

    /// Audio and video layers with sound in the open composition: what captions can be made
    /// from, besides all of it.
    fn caption_sources(&self) -> Vec<(LayerId, String)> {
        let Some(comp) = self.open_comp(&self.base) else {
            return Vec::new();
        };
        comp.layers
            .iter()
            .rev()
            .filter(|l| l.clip().is_some_and(|c| c.has_sound(&self.base)))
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
            .collect()
    }

    pub fn captions_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab = &self.captions_tab;
        let sources = self.caption_sources();
        let source_label = match &tab.source {
            None => "All audio".to_string(),
            Some(id) => sources
                .iter()
                .find(|(s, _)| s == id)
                .map_or_else(|| id.to_string(), |(_, n)| n.clone()),
        };
        let language_label = match &tab.locale {
            None => "Auto-detect".to_string(),
            Some(id) => languages()
                .iter()
                .find(|(l, _)| l == id)
                .map_or_else(|| id.clone(), |(_, n)| n.clone()),
        };
        let target = self.caption_target();
        let busy = self.job.is_some();

        // A list under its dropdown, as wide as it.
        let picker = |id: &'static str,
                      icon: &'static str,
                      menu: ShapeMenu,
                      label: String,
                      rows: Option<Vec<AnyElement>>,
                      max_height: f32,
                      this: &Self,
                      cx: &mut Context<Self>| {
            let trigger = crate::shape_ui::dropdown(
                id,
                theme::icon(icon, 13.)
                    .text_color(theme::muted())
                    .into_any_element(),
                label,
            )
            .relative()
            .child(crate::debug_control::target(id))
            .child(this.menu_anchor(&menu));
            let width = this.menu_width(&format!("menu:{menu:?}"));
            this.popup_menu_sized(
                format!("{id}-menu"),
                trigger,
                rows,
                gpui::size(width, px(max_height)),
                Editor::set_shape_menu(menu),
                cx,
            )
            .into_any_element()
        };
        let source_menu = (self.shape.menu == Some(ShapeMenu::CaptionSource)).then(|| {
            let mut rows = vec![
                Editor::menu_row(
                    "captions-source-all".into(),
                    div().size(px(4.)).into_any_element(),
                    "All audio".into(),
                    "",
                    tab.source.is_none(),
                )
                .relative()
                .child(crate::debug_control::target("captions-source-all"))
                .focus_item(&self.focus_items, "captions-source-all", cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.captions_tab.source = None;
                    this.shape.menu = None;
                    cx.notify();
                }))
                .into_any_element(),
            ];
            rows.extend(sources.iter().map(|(id, name)| {
                let pick = id.clone();
                Editor::menu_row(
                    SharedString::from(format!("captions-source-{id}")),
                    div().size(px(4.)).into_any_element(),
                    name.clone(),
                    "",
                    tab.source.as_ref() == Some(id),
                )
                .focus_item(&self.focus_items, format!("captions-source-{id}"), cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.captions_tab.source = Some(pick.clone());
                    this.shape.menu = None;
                    cx.notify();
                }))
                .into_any_element()
            }));
            rows
        });
        let language_menu = (self.shape.menu == Some(ShapeMenu::CaptionLanguage)).then(|| {
            let mut rows = vec![
                Editor::menu_row(
                    "captions-lang-auto".into(),
                    div().size(px(4.)).into_any_element(),
                    "Auto-detect".into(),
                    "your languages",
                    tab.locale.is_none(),
                )
                .relative()
                .child(crate::debug_control::target("captions-lang-auto"))
                .focus_item(&self.focus_items, "captions-lang-auto", cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.captions_tab.locale = None;
                    this.shape.menu = None;
                    cx.notify();
                }))
                .into_any_element(),
            ];
            rows.extend(languages().iter().map(|(id, name)| {
                let pick = id.clone();
                Editor::menu_row(
                    SharedString::from(format!("captions-lang-{id}")),
                    div().size(px(4.)).into_any_element(),
                    name.clone(),
                    "",
                    tab.locale.as_ref() == Some(id),
                )
                .focus_item(&self.focus_items, format!("captions-lang-{id}"), cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.captions_tab.locale = Some(pick.clone());
                    this.shape.menu = None;
                    cx.notify();
                }))
                .into_any_element()
            }));
            rows
        });

        let look_name = CAPTION_LOOKS
            .iter()
            .find(|l| l.id == tab.look)
            .map_or(tab.look, |l| l.name);
        let hint = match &target {
            Some((_, name)) => format!("Applies to \u{201c}{name}\u{201d} and to new captions"),
            None => "Applies to new captions".to_string(),
        };
        // Two to a row.
        let looks =
            div()
                .w_full()
                .grid()
                .grid_cols(2)
                .gap(px(8.))
                .children(CAPTION_LOOKS.iter().map(|look| {
                    let selected = look.id == tab.look;
                    let id = look.id;
                    div()
                        .id(SharedString::from(format!("caption-look-{id}")))
                        .relative()
                        .child(crate::debug_control::target(format!("caption-look:{id}")))
                        .tooltip(theme::tooltip(format!("{}: {hint}", look.name)))
                        .h(px(46.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .rounded(px(theme::RADIUS))
                        .bg(theme::caption_look_bg())
                        .border_2()
                        .border_color(if selected {
                            theme::fg()
                        } else {
                            gpui::transparent_black().into()
                        })
                        .hover(|s| s.bg(theme::caption_look_hover()))
                        .tooltip(theme::tooltip(look.name))
                        .child(look_preview(look))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.captions_tab.look = id;
                            if let Ok(look) = motioon_model::caption_look(id) {
                                this.style_target_captions(Some(look), None);
                            }
                            cx.notify();
                        }))
                }));

        let place = crate::shape_ui::segments(
            "captions-place",
            &CaptionPlace::ALL
                .iter()
                .map(|p| (p.id(), p.label()))
                .collect::<Vec<_>>(),
            tab.place.id(),
            |this, value| {
                if let Ok(place) = CaptionPlace::from_name(value) {
                    this.captions_tab.place = place;
                    this.style_target_captions(None, Some(place));
                }
            },
            cx,
        );

        let entrance_name = tab.entrance.map_or("off", |k| k.id());
        let entrance = crate::shape_ui::segments(
            "captions-entrance",
            &crate::presentation::entrance_segments(),
            entrance_name,
            |this, value| {
                let kind = motioon_model::EntranceKind::from_id(value);
                this.captions_tab.entrance = kind;
                this.entrance_target_captions(kind);
            },
            cx,
        );

        // The tab's action, a gpui-kit button as the inspector's are: not a filled black
        // pill, which outweighed everything else in the window.
        // Nothing to caption until the composition has a sound.
        let has_sound = self
            .open_comp(&self.base)
            .is_some_and(|c| self.base.has_sound(c));
        let voiceover_open = tab.voiceover_open.unwrap_or(!has_sound);
        let generate = theme::labelled_button(
            "captions-generate",
            "captions",
            if busy {
                "Making captions…"
            } else {
                "Generate captions"
            },
            !busy && has_sound,
        )
        .w_full()
        .justify_center()
        .on_click(cx.listener(|this, _, _, cx| {
            let tab = this.captions_tab.clone();
            let comp = this.comp_id();
            this.generate_captions_with(CaptionRequest {
                comp,
                source: tab.source,
                locale: tab.locale,
                look: tab.look,
                place: tab.place,
                entrance: tab.entrance,
            });
            cx.notify();
        }));

        // The voiceover: which voices, the ElevenLabs key or voice, and the button.
        let engine = self.voice_engine();
        let has_key = motioon_media::elevenlabs::has_api_key();
        let engine_row = crate::shape_ui::segments(
            "voiceover-engine",
            &[("mac", "This Mac"), ("elevenlabs", "ElevenLabs")],
            engine.id(),
            |this, value| {
                this.captions_tab.engine = Some(if value == "elevenlabs" {
                    VoiceEngine::ElevenLabs
                } else {
                    VoiceEngine::Mac
                });
            },
            cx,
        );
        let note = |text: String| {
            div()
                .text_size(px(theme::TEXT_XS))
                .line_height(px(16.))
                .text_color(theme::muted())
                .child(text)
                .into_any_element()
        };
        let eleven_rows: Vec<AnyElement> = match (engine, has_key) {
            (VoiceEngine::Mac, _) => Vec::new(),
            // Not connected: where it is connected (the app's, not this project's).
            (VoiceEngine::ElevenLabs, false) => vec![
                note("ElevenLabs is not connected. Connect it once for every workspace on the Integrations page".to_string()),
                theme::labelled_button(
                    "voiceover-integrations",
                    "tab-integrations",
                    "Open Integrations",
                    true,
                )
                .w_full()
                .justify_center()
                .on_click(|_, _, cx| crate::home_integrations::open_integrations(cx))
                .into_any_element(),
            ],
            // Connected: which voice, from the account's (listed when the menu opens).
            (VoiceEngine::ElevenLabs, true) => {
                let menu = ShapeMenu::VoiceoverVoice;
                let voice_label = tab
                    .eleven_voice
                    .as_ref()
                    .map_or_else(|| "Auto voice".to_string(), |(_, name)| name.clone());
                let dot = || div().size(px(4.)).into_any_element();
                let voice_menu = (self.shape.menu == Some(menu.clone())).then(|| {
                    let mut rows = vec![
                        Editor::menu_row(
                            "voiceover-voice-auto".into(),
                            dot(),
                            "Auto voice".into(),
                            "speaks the caption language",
                            tab.eleven_voice.is_none(),
                        )
                        .focus_item(&self.focus_items, "voiceover-voice-auto", cx)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.captions_tab.eleven_voice = None;
                            this.shape.menu = None;
                            cx.notify();
                        }))
                        .into_any_element(),
                    ];
                    let menu_note = |text: String| {
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::muted())
                            .child(text)
                            .into_any_element()
                    };
                    match &tab.eleven_voices {
                        ElevenVoices::NotListed | ElevenVoices::Listing => {
                            rows.push(menu_note("Listing your voices…".into()));
                        }
                        ElevenVoices::Failed(e) => rows.push(menu_note(e.clone())),
                        ElevenVoices::Listed(voices) => {
                            rows.extend(voices.iter().map(|v| {
                                let pick = (v.id.clone(), v.short_name().to_string());
                                let id = format!("voiceover-voice-{}", v.id);
                                let about: Vec<&str> = v
                                    .labels
                                    .iter()
                                    .map(|(_, l)| l.as_str())
                                    .filter(|l| !l.is_empty())
                                    .take(3)
                                    .collect();
                                Editor::menu_row(
                                    SharedString::from(id.clone()),
                                    dot(),
                                    v.short_name().to_string(),
                                    &about.join(", ").replace('_', " "),
                                    tab.eleven_voice.as_ref().is_some_and(|(i, _)| *i == v.id),
                                )
                                .focus_item(&self.focus_items, id, cx)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.captions_tab.eleven_voice = Some(pick.clone());
                                    this.shape.menu = None;
                                    cx.notify();
                                }))
                                .into_any_element()
                            }));
                        }
                    }
                    rows
                });
                let trigger = crate::shape_ui::dropdown(
                    "voiceover-voice",
                    theme::icon("audio-waveform", 13.)
                        .text_color(theme::muted())
                        .into_any_element(),
                    voice_label,
                )
                .relative()
                .child(crate::debug_control::target("voiceover-voice"))
                .child(self.menu_anchor(&menu));
                let width = self.menu_width(&format!("menu:{menu:?}"));
                vec![
                    self.popup_menu_sized(
                        "voiceover-voice-menu",
                        trigger,
                        voice_menu,
                        gpui::size(width, px(360.)),
                        |this: &mut Editor, open, cx: &mut Context<Editor>| {
                            Editor::set_shape_menu(ShapeMenu::VoiceoverVoice)(this, open, cx);
                            if open {
                                this.list_eleven_voices(cx);
                            }
                        },
                        cx,
                    )
                    .into_any_element(),
                ]
            }
        };
        let speak = theme::labelled_button(
            "voiceover-speak",
            "audio-waveform",
            "Speak at the playhead",
            !busy && (engine == VoiceEngine::Mac || has_key),
        )
        .tooltip(match engine {
            VoiceEngine::Mac => {
                "Spoken on this Mac in the caption language; then Generate captions times words to it"
            }
            VoiceEngine::ElevenLabs => {
                "Spoken by the ElevenLabs voice; Generate captions then takes its own word times"
            }
        })
        .w_full()
        .justify_center()
        .on_click(cx.listener(|this, _, _, cx| {
            let text = this
                .captions_tab
                .voiceover
                .read(cx)
                .value()
                .trim()
                .to_string();
            let locale = this.captions_tab.locale.clone();
            if text.is_empty() {
                this.notify_error("Voiceover: write what the voice says first".to_string());
            } else if this.voice_engine() == VoiceEngine::Mac {
                this.speak_voiceover(text, locale);
            } else if !motioon_media::elevenlabs::has_api_key() {
                this.notify_error(
                    "Voiceover: ElevenLabs is not connected (Integrations, at the top right)"
                        .to_string(),
                );
            } else {
                let voice = this.captions_tab.eleven_voice.clone();
                this.speak_voiceover_eleven(text, locale, voice);
            }
            cx.notify();
        }));

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            // Making captions: from what, in which language, where, how words come in.
            .child(crate::ui::sub_label("From"))
            .child(picker(
                "captions-source",
                "music",
                ShapeMenu::CaptionSource,
                source_label,
                source_menu,
                320.,
                self,
                cx,
            ))
            .child(crate::ui::sub_label("Language"))
            .child(picker(
                "captions-language",
                "globe",
                ShapeMenu::CaptionLanguage,
                language_label,
                language_menu,
                360.,
                self,
                cx,
            ))
            .child(crate::ui::sub_label("Position"))
            .child(place)
            .child(crate::ui::sub_label("Words come in"))
            .child(entrance)
            .child(div().pt(px(4.)).child(generate))
            .when(!has_sound, |d| {
                d.child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .line_height(px(16.))
                        .text_color(theme::muted())
                        .child("No sound yet: add a voiceover below or import audio"),
                )
            })
            // The look, closed under a header that names the one in use.
            .child(crate::ui::collapsible_section(
                "captions-look",
                format!("Look: {look_name}"),
                tab.look_open,
                |this, _| this.captions_tab.look_open = !this.captions_tab.look_open,
                if tab.look_open {
                    vec![looks.into_any_element()]
                } else {
                    Vec::new()
                },
                cx,
            ))
            // A voice spoken from text, closed until wanted.
            .child(crate::ui::collapsible_section(
                "captions-voiceover",
                "Voiceover",
                voiceover_open,
                move |this, _| this.captions_tab.voiceover_open = Some(!voiceover_open),
                if voiceover_open {
                    vec![
                        div()
                            .id("voiceover-text")
                            .relative()
                            .child(crate::debug_control::target("voiceover-text"))
                            .min_h(px(56.))
                            .cursor_text()
                            // The whole box takes the text, not only its first line.
                            .on_click(cx.listener(|this, _, window, cx| {
                                let focus = gpui::Focusable::focus_handle(
                                    this.captions_tab.voiceover.read(cx),
                                    cx,
                                );
                                window.focus(&focus, cx);
                            }))
                            // The kit's field pads its lines by 4 and 0 inside this padding.
                            .px(px(8.))
                            .py(px(8.))
                            .rounded(px(theme::RADIUS))
                            .bg(theme::card())
                            .border_1()
                            .border_color(theme::border())
                            .kit_no_tabs()
                            .child(
                                crate::kit_field::area(&self.captions_tab.voiceover, 12.5)
                                    .aria_label("Voiceover"),
                            )
                            .into_any_element(),
                        engine_row,
                    ]
                    .into_iter()
                    .chain(eleven_rows)
                    .chain([speak.into_any_element()])
                    .collect()
                } else {
                    Vec::new()
                },
                cx,
            ))
            .into_any_element()
    }
}

/// A look shown as it looks: two words in its font and colors, the second one as the spoken
/// word (its highlight color, or the box behind it). Outlines and glows are left out at this
/// size.
fn look_preview(look: &CaptionLook) -> AnyElement {
    let words = if look.max_words == 1 {
        vec!["Pick"]
    } else {
        vec!["Pick", "a", "style"]
    };
    let words: Vec<String> = words
        .into_iter()
        .map(|w| {
            if look.uppercase {
                w.to_uppercase()
            } else {
                w.to_string()
            }
        })
        .collect();
    let rgb = |c: u32| -> gpui::Hsla { gpui::rgb(c).into() };
    let spoken = if words.len() > 1 { 1 } else { 0 };
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .font_family(SharedString::from(look.family))
        .font_weight(gpui::FontWeight(look.weight))
        .when(look.italic, |d| d.italic())
        .text_size(px(15.))
        .children(words.into_iter().enumerate().map(|(i, w)| {
            let is_spoken = i == spoken;
            let boxed = is_spoken && look.style == CaptionStyle::Box;
            let color = match look.style {
                // Words still to come are not shown yet; the preview shows them dimmed.
                CaptionStyle::Reveal if i > spoken => {
                    let mut c = rgb(look.color);
                    c.a = 0.35;
                    c
                }
                CaptionStyle::Karaoke if i <= spoken => rgb(look.highlight),
                CaptionStyle::Pop | CaptionStyle::Highlight if is_spoken => rgb(look.highlight),
                _ => rgb(look.color),
            };
            div()
                .when(boxed, |d| {
                    d.px(px(3.)).rounded(px(3.)).bg(rgb(look.highlight))
                })
                .text_color(color)
                .child(w)
        }))
        .into_any_element()
}
