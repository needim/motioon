//! A workspace's Media page: the files every project of the brand shares (`media/`), each
//! with what is in it and its tags, so an agent finds "the dark logo" by asking
//! (`list_workspace_media`). Adding a file copies it into `media/`; describing it is a
//! workspace command, undone like any other.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use motioon_model::workspace::{self, MediaItem};

use crate::home::Home;
use crate::home_design::Field;
use crate::home_ui::{Kind, Lines, btn, note, title};
use crate::theme;

/// The height of a row of media cards, the gap under a card included.
pub(crate) const MEDIA_ROW: f32 = 205.;

/// What the Media page holds while the window is open.
pub(crate) struct MediaPage {
    /// What is searched for.
    pub(crate) find: gpui::Entity<gpui_kit::component::input::InputState>,
    /// The group shown, or all of them.
    pub(crate) group: Option<MediaGroup>,
    /// Files being looked at before they join the media (`add_media_files`).
    pub(crate) adding: usize,
    pub(crate) index: MediaIndex,
    pub(crate) scroll: gpui::ScrollHandle,
    /// The rows of each group's grid that are built (in `MediaGroup::ALL` order).
    pub(crate) grids: [crate::home_ui::GridWindow; MediaGroup::ALL.len()],
    /// The file open in the media view and the projects that use it (read when it opened).
    pub(crate) open: Option<(String, Vec<String>)>,
    /// The media view's own focus (the keys stay in it while it is open).
    pub(crate) dialog: gpui::FocusHandle,
}

impl MediaPage {
    pub(crate) fn new(window: &mut gpui::Window, cx: &mut Context<Home>) -> Self {
        MediaPage {
            find: cx.new(|cx| {
                gpui_kit::component::input::InputState::new(window, cx)
                    .placeholder("Find media by describing it")
            }),
            group: None,
            adding: 0,
            index: Default::default(),
            scroll: Default::default(),
            grids: Default::default(),
            open: None,
            dialog: cx.focus_handle(),
        }
    }
}

/// A group of the Media page, in the order the page shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaGroup {
    Logos,
    Images,
    Footage,
    Music,
    SoundEffects,
    Fonts,
}

impl MediaGroup {
    pub(crate) const ALL: [MediaGroup; 6] = [
        MediaGroup::Logos,
        MediaGroup::Images,
        MediaGroup::Footage,
        MediaGroup::Music,
        MediaGroup::SoundEffects,
        MediaGroup::Fonts,
    ];

    /// Audio shorter than this is a sound effect, longer is music.
    const SOUND_EFFECT_SECS: f64 = 15.;

    pub(crate) fn label(self) -> &'static str {
        match self {
            MediaGroup::Logos => "Logos",
            MediaGroup::Images => "Images",
            MediaGroup::Footage => "Footage",
            MediaGroup::Music => "Music",
            MediaGroup::SoundEffects => "Sound effects",
            MediaGroup::Fonts => "Fonts",
        }
    }

    /// The group a file is in; `words` are its name, description and tags in lower case (a
    /// picture that says "logo" is a logo).
    fn of(m: &MediaItem, words: &str) -> MediaGroup {
        use motioon_model::AssetKind;
        match m.kind {
            AssetKind::Video => MediaGroup::Footage,
            AssetKind::Audio if m.duration.is_some_and(|d| d < Self::SOUND_EFFECT_SECS) => {
                MediaGroup::SoundEffects
            }
            AssetKind::Audio => MediaGroup::Music,
            AssetKind::Font => MediaGroup::Fonts,
            _ if words.contains("logo") => MediaGroup::Logos,
            _ => MediaGroup::Images,
        }
    }

    /// Its place in [`MediaGroup::ALL`].
    fn index(self) -> usize {
        self as usize
    }
}

/// A file of the workspace's media on the Media page: its `picture` (a thumbnail, a logo on
/// its `ground`, or its kind's icon) with its size or length (`fact`) over it, its name, what
/// the agent sees in it and its tags. `on`: the one open in its view. The page makes it a
/// control that opens the file.
pub(crate) fn media_card(
    file: &str,
    fact: String,
    description: &str,
    tags: &[String],
    on: bool,
    picture: AnyElement,
    ground: Option<gpui::Rgba>,
) -> gpui::Stateful<gpui::Div> {
    let tag = |t: String| {
        div()
            .px(px(6.))
            .rounded_full()
            .bg(theme::picture_chip())
            .text_color(theme::on_picture_chip())
            .text_size(px(10.5))
            .line_height(px(16.))
            .child(t)
    };
    div()
        .id(SharedString::from(format!("media-card-{file}")))
        .relative()
        .child(crate::debug_control::target(format!("ws-media:{file}")))
        .h(px(MEDIA_ROW - 12.))
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(px(12.))
        // Not clipped: the focus ring is drawn outside the card; the picture clips its own corners.
        .bg(theme::surface())
        .border_1()
        .border_color(if on { theme::accent() } else { theme::border() })
        .hover(|s| s.border_color(theme::control_border()))
        .child(
            div()
                .relative()
                .h(px(84.))
                .rounded_t(px(11.))
                .overflow_hidden()
                .bg(theme::card())
                .flex()
                .items_center()
                .justify_center()
                .when_some(ground, |d, ground| d.bg(ground))
                .child(picture)
                .child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .left(px(8.))
                        .right(px(8.))
                        .flex()
                        // Its kind is the section's heading: the card says only
                        // its size or length.
                        .justify_end()
                        .when(!fact.is_empty(), |d| {
                            d.child(tag(fact).font_family(theme::MONO))
                        }),
                ),
        )
        .child(
            div()
                .pt(px(10.))
                .px(px(12.))
                .pb(px(12.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .lines(1, 16.)
                        .child(crate::home_ui::compact_filename(file)),
                )
                .child(
                    div()
                        .min_h(px(48.))
                        .text_size(px(11.5))
                        .text_color(if description.is_empty() {
                            theme::faint()
                        } else {
                            theme::muted()
                        })
                        .lines(3, 16.)
                        .child(if description.is_empty() {
                            "Not described yet".to_string()
                        } else {
                            description.to_string()
                        }),
                )
                .when(!tags.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme::fg2())
                            .lines(1, 15.)
                            .child(tags.join(" · ")),
                    )
                }),
        )
}

impl Home {
    /// "Add media…": files or folders from this Mac copied into the workspace's media.
    fn add_workspace_media(&mut self, cx: &mut Context<Self>) {
        let rx = crate::system::pick_paths(
            cx,
            gpui::PathPromptOptions {
                files: true,
                directories: true,
                multiple: true,
                prompt: Some("Add".into()),
            },
        );
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |home, cx| {
                    home.add_media_files(&paths, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Files or folders from this Mac copied into the workspace's media, each with what the
    /// app sees and hears in it (`motioon_media::describe_media`), as one undo step. Looking
    /// takes a while for a folder of videos, so it runs off the window's thread; the Media page
    /// says how many files are being looked at meanwhile.
    pub(crate) fn add_media_files(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        let Some(dir) = self.current().map(|e| e.path.clone()) else {
            return;
        };
        // A folder brings what is in it; files in it that are not media are passed over.
        let files = motioon_media::files_in(paths);
        if files.files.is_empty() {
            return;
        }
        self.media.adding += files.files.len();
        let count = files.files.len();
        let into = dir.clone();
        let task = cx.background_spawn(async move {
            let mut items = Vec::new();
            let mut errors = Vec::new();
            let mut skipped = 0;
            for path in &files.files {
                let info = match motioon_media::probe(path) {
                    Ok(i) => i,
                    Err(e) => {
                        if files.from_folder(path) {
                            skipped += 1;
                        } else {
                            errors.push(format!(
                                "{}: not media this app reads ({e:#})",
                                path.display()
                            ));
                        }
                        continue;
                    }
                };
                let seen = motioon_media::describe_media(path, &info);
                match workspace::copy_into_media(&dir, path) {
                    Ok(file) => items.push(motioon_media::media_item(
                        file,
                        &info,
                        String::new(),
                        Vec::new(),
                        seen,
                    )),
                    Err(e) => errors.push(e),
                }
            }
            (items, errors, skipped)
        });
        cx.spawn(async move |this, cx| {
            let (items, errors, skipped) = task.await;
            let _ = this.update(cx, |home, cx| {
                home.media.adding = home.media.adding.saturating_sub(count);
                // What did not go in is said after the edit, which clears the line when it
                // succeeds (a refusal of the edit says that instead).
                let note = if skipped > 0 {
                    Some(format!(
                        "Added {}: {skipped} in the folder are not media this app reads",
                        crate::theme::count(items.len(), "file")
                    ))
                } else {
                    errors.into_iter().last()
                };
                let edited = if items.is_empty() {
                    true
                } else if home.workspace_path().as_deref() == Some(into.as_path()) {
                    home.change_workspace("Add media", |w| {
                        w.media.extend(items);
                        Ok(())
                    })
                } else {
                    // Another workspace was opened while the files were looked at: they go
                    // on the list of the one they were copied into, with its own undo.
                    let session = match home.workspace_sessions.remove(&into) {
                        Some(s) => Ok(s),
                        None => workspace::WorkspaceSession::open(&into),
                    };
                    match session {
                        Ok(mut session) => {
                            let mut media = session.workspace().media.clone();
                            media.extend(items);
                            let set = vec![workspace::WorkspaceCommand::SetMedia { media }];
                            let done =
                                crate::home::run(&mut session, "Add media", set, &mut home.error);
                            home.workspace_sessions.insert(into.clone(), session);
                            done
                        }
                        Err(e) => {
                            home.error = Some(format!(
                                "The media was copied but not added to {}: {e}",
                                into.display()
                            ));
                            false
                        }
                    }
                };
                if edited && note.is_some() {
                    home.error = note;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn media_tab(
        &mut self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.current() else {
            return div().into_any_element();
        };
        let dir = entry.path.clone();
        let media = entry
            .workspace
            .as_ref()
            .map(|w| w.media.clone())
            .unwrap_or_default();
        // The logo made for dark grounds is shown on one; the others on a light one.
        let on_dark = entry
            .workspace
            .as_ref()
            .map(|w| w.logo.on_dark.clone())
            .unwrap_or_default();
        let find = self.media.find.read(cx).value().trim().to_lowercase();
        // Undo here takes back a change of the media (or the logo) only: a component forked
        // last is undone where components are, not from this page.
        let undo = self
            .workspace_undo_label()
            .filter(|l| l.to_lowercase().contains("media") || l == "Logo");
        let groups_data = self.media.index.get(&media, &find, self.media.group);
        let undescribed = groups_data.undescribed;
        let adding = self.media.adding;
        let present = &groups_data.present;
        let kind_now = self.media.group;
        let filters = div().flex().flex_wrap().gap(px(6.)).children(
            std::iter::once(None)
                .chain(present.iter().map(|k| Some(*k)))
                .map(|k| {
                    let on = kind_now == k;
                    let label = k.map_or("All", MediaGroup::label);
                    div()
                        .id(SharedString::from(format!("media-kind-{label}")))
                        .relative()
                        .child(crate::debug_control::target(format!("media-kind:{label}")))
                        .px(px(10.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .when(on, |d| d.bg(theme::selected()).text_color(theme::fg()))
                        .when(!on, |d| {
                            d.text_color(theme::muted()).hover(|s| s.bg(theme::hover()))
                        })
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.media.group = k;
                            cx.notify();
                        }))
                }),
        );
        let open_file = self.media.open.as_ref().map(|(f, _)| f.clone());
        let mut groups = div().flex().flex_col().gap(px(12.));
        if media.is_empty() {
            groups = groups.child(
                div()
                    .p(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .rounded(px(12.))
                    .border_1()
                    .border_dashed()
                    .border_color(theme::control_border())
                    .child(title("No shared media yet"))
                    .child(note("Add the logos, footage, music and sounds every video of the brand may use, or drop them on the window. Each is described as it comes in, so the agent finds it by asking.")),
            );
        } else if groups_data.count == 0 {
            groups = groups.child(note("Nothing here says that. Ask the agent in the bar: it looks at what is in each file."));
        }
        for kind in MediaGroup::ALL {
            let group = kind.index();
            let items = &groups_data.groups[group];
            if items.is_empty() {
                continue;
            }
            let mut cards: Vec<AnyElement> = Vec::new();
            let n = 4;
            let count = items.len().div_ceil(n);
            let rows = self.media.grids[group].rows(count);
            for &index in &items[(rows.start * n).min(items.len())..(rows.end * n).min(items.len())]
            {
                let m = &media[index];
                let path = dir
                    .join(motioon_model::bundle::WORKSPACE_MEDIA_DIR)
                    .join(&m.file);
                let thumb = match m.kind {
                    motioon_model::AssetKind::Image => self.thumbs.image(path, 200),
                    motioon_model::AssetKind::Video => self.thumbs.video_frame(path, 0.5, 200),
                    _ => None,
                };
                let icon = crate::presentation::asset_icon(m.kind);
                let has_thumb = thumb.is_some();
                let fact = match (m.width, m.duration) {
                    (_, Some(d)) => crate::presentation::duration(d),
                    (w, None) if w > 0 => format!("{}×{}", m.width, m.height),
                    _ => String::new(),
                };
                let on = open_file.as_deref() == Some(m.file.as_str());
                let file = m.file.clone();
                let picture = match thumb {
                    // A logo whole, on its ground: cut to the box it is a shape nobody
                    // recognizes.
                    Some(img) if kind == MediaGroup::Logos => gpui::img(img)
                        .h(px(52.))
                        .max_w(gpui::relative(0.8))
                        .object_fit(gpui::ObjectFit::Contain)
                        .into_any_element(),
                    // Rounded as the card is (see `Thumbs::cover`).
                    Some(img) => self
                        .thumbs
                        .cover(
                            img,
                            gpui::Corners {
                                top_left: px(11.),
                                top_right: px(11.),
                                bottom_left: px(0.),
                                bottom_right: px(0.),
                            },
                        )
                        .into_any_element(),
                    None => theme::icon(icon, 22.)
                        .text_color(theme::muted())
                        .into_any_element(),
                };
                let ground = (kind == MediaGroup::Logos && has_thumb).then(|| {
                    if !on_dark.is_empty() && m.file == on_dark {
                        theme::dark_ground()
                    } else {
                        theme::light_ground()
                    }
                });
                let card = media_card(&m.file, fact, &m.description, &m.tags, on, picture, ground);
                cards.push(
                    crate::home_ui::control(
                        card,
                        self,
                        window,
                        cx,
                        (
                            "Media",
                            format!("ws-media:{}", m.file),
                            m.file.clone(),
                            Some(on),
                        ),
                        move |this, window, cx| {
                            this.open_media(&file);
                            window.focus(&this.media.dialog, cx);
                            cx.notify();
                        },
                    )
                    .into_any_element(),
                );
            }
            groups = groups.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child(kind.label()),
                    )
                    .child(
                        div()
                            .relative()
                            .h(px(MEDIA_ROW * count as f32))
                            .child(self.media.grids[group].measure(
                                self.media.scroll.clone(),
                                MEDIA_ROW,
                                count,
                            ))
                            .child(
                                div()
                                    .pt(px(MEDIA_ROW * rows.start as f32))
                                    .child(crate::home_ui::columns(n, 12., cards)),
                            ),
                    ),
            );
        }
        let view = self.media_view(&dir, &media, window, cx);
        let count = groups_data.count;
        let focus = self.media.find.clone();
        let page =
            div()
                .size_full()
                .flex()
                .flex_col()
                .pt(px(4.))
                .child(
                    crate::home_ui::page_header("Media")
                        .child(note("Described on import, so it can be found by asking"))
                        .child(div().flex_1())
                        .when(adding > 0, |d| {
                            d.child(div().text_size(px(11.5)).text_color(theme::fg2()).child(
                                format!("Looking at {}…", crate::theme::count(adding, "file")),
                            ))
                        })
                        .when(adding == 0 && undescribed > 0, |d| {
                            d.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme::fg2())
                                    .child(format!("{undescribed} not described")),
                            )
                        })
                        // The workspace's last change undone here too (a file taken out comes back).
                        .children(undo.map(|label| {
                            btn("ws-media-undo", "Undo", Kind::Secondary)
                                .tooltip(theme::tooltip(format!("Undo: {label}")))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.undo_workspace();
                                    cx.notify();
                                }))
                        }))
                        .child(
                            btn("ws-media-add", "Add media…", Kind::Secondary).on_click(
                                cx.listener(|this, _, _, cx| this.add_workspace_media(cx)),
                            ),
                        ),
                )
                // Nothing to find or to filter while there is nothing.
                .when(!media.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .px(px(24.))
                            .pb(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(
                                div()
                                    .id("media-find")
                                    .relative()
                                    .child(crate::debug_control::target("media-find"))
                                    .h(px(40.))
                                    .px(px(12.))
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .rounded(px(8.))
                                    .bg(theme::card())
                                    .border_1()
                                    .border_color(theme::border())
                                    .cursor_text()
                                    .on_click(move |_, window, cx| {
                                        window.focus(
                                            &gpui::Focusable::focus_handle(focus.read(cx), cx),
                                            cx,
                                        )
                                    })
                                    .child(theme::icon("search", 13.).text_color(theme::muted()))
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            crate::kit_field::input(&self.media.find, 13.)
                                                .aria_label("Find media"),
                                        ),
                                    )
                                    .when(!find.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .text_size(px(11.5))
                                                .text_color(theme::muted())
                                                .child(format!(
                                                    "{count} match{} by what is said of it",
                                                    if count == 1 { "" } else { "es" }
                                                )),
                                        )
                                    }),
                            )
                            .child(filters),
                    )
                })
                .children(self.error.clone().map(|e| {
                    div()
                        .px(px(24.))
                        .pb(px(8.))
                        .text_size(px(12.))
                        .text_color(theme::danger_text())
                        .child(e)
                }))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(crate::home_ui::scrolling_with(
                            "media",
                            &self.media.scroll,
                            div()
                                .px(px(24.))
                                .pb(px(16.))
                                .flex()
                                .flex_wrap()
                                .items_start()
                                .gap(px(16.))
                                .child(
                                    div()
                                        .flex_grow(1.)
                                        .flex_basis(px(520.))
                                        .min_w_0()
                                        .child(groups),
                                ),
                        )),
                );
        div()
            .relative()
            .size_full()
            .child(page)
            .children(view)
            .into_any_element()
    }

    /// Opens a file of the shared media in its view, with the projects that use it.
    fn open_media(&mut self, file: &str) {
        let Some(dir) = self.current().map(|e| e.path.clone()) else {
            return;
        };
        let used: Vec<String> = motioon_model::workspace::projects(&dir)
            .iter()
            .filter_map(|p| motioon_model::Loaded::open(p).ok())
            .filter(|l| l.project.assets.iter().any(|a| a.path.ends_with(file)))
            .map(|l| l.project.name)
            .collect();
        self.media.open = Some((file.to_string(), used));
    }

    /// The file open in a view over the page: its picture as large as the window lets it,
    /// and beside it what it is, what the agent sees in it, its tags, where it is used, and
    /// what can be done with it. Esc or a press beside it closes it.
    fn media_view(
        &mut self,
        dir: &std::path::Path,
        media: &[motioon_model::workspace::MediaItem],
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (file, used) = self.media.open.clone()?;
        let m = media.iter().find(|m| m.file == file)?.clone();
        let path = dir
            .join(motioon_model::bundle::WORKSPACE_MEDIA_DIR)
            .join(&m.file);
        let thumb = match m.kind {
            motioon_model::AssetKind::Image => self.thumbs.image(path.clone(), 1024),
            motioon_model::AssetKind::Video => self.thumbs.video_frame(path.clone(), 0.5, 1024),
            _ => None,
        };
        let failed = match m.kind {
            motioon_model::AssetKind::Image => self.thumbs.image_failed(&path, 1024),
            motioon_model::AssetKind::Video => self.thumbs.video_frame_failed(&path, 0.5, 1024),
            _ => false,
        };
        let facts = [
            m.duration.map(crate::presentation::duration),
            (m.width > 0).then(|| format!("{}×{}", m.width, m.height)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let tags = m.tags.join(", ");
        let ask = format!(
            "Use {} from the workspace's media in a video: suggest where it fits best.",
            m.file
        );
        let again = format!(
            "Look at {} in the workspace's media again and describe what is in it (describe_workspace_media).",
            m.file
        );
        const SIDE_W: f32 = 300.;
        let room_w = (f32::from(window.viewport_size().width) - 160. - SIDE_W - 16.).max(280.);
        let room_h = (f32::from(window.viewport_size().height) - 260.).max(240.);
        let picture = div()
            .id("media-view-picture")
            .relative()
            .flex_none()
            .w(px(room_w))
            .h(px(room_h))
            .rounded(px(10.))
            .overflow_hidden()
            .bg(theme::card())
            .flex()
            .items_center()
            .justify_center()
            .child(match thumb {
                Some(img) => div()
                    .relative()
                    .size_full()
                    .child(crate::debug_control::target("media-preview-ready"))
                    // An img's intrinsic aspect can grow its percentage height past this
                    // box. Fit the picture to the measured box, including portrait media.
                    .child(
                        gpui::canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                let fitted =
                                    gpui::ObjectFit::Contain.get_bounds(bounds, img.size(0));
                                crate::debug_control::mark(window, "media-preview-picture", fitted);
                                let corners = gpui::Corners::all(px(10.))
                                    .clamp_radii_for_quad_size(fitted.size);
                                let _ = window.paint_image(
                                    fitted,
                                    fitted,
                                    corners,
                                    img.clone(),
                                    0,
                                    false,
                                );
                            },
                        )
                        .size_full(),
                    )
                    .into_any_element(),
                None if failed => div()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .px(px(12.))
                    .text_size(px(12.))
                    .text_center()
                    .text_color(theme::muted())
                    .child(crate::debug_control::target("media-preview-unavailable"))
                    .child("Preview unavailable: restore the file or add it again")
                    .into_any_element(),
                // Still being read: a picture is coming. Sound and fonts have none: their icon.
                None if matches!(
                    m.kind,
                    motioon_model::AssetKind::Image | motioon_model::AssetKind::Video
                ) =>
                {
                    theme::spinner(16., theme::muted()).into_any_element()
                }
                None => theme::icon(crate::presentation::asset_icon(m.kind), 40.)
                    .text_color(theme::muted())
                    .into_any_element(),
            });
        let close = |this: &mut Home, cx: &mut Context<Home>| {
            this.media.open = None;
            cx.notify();
        };
        let side = div()
            .id("media-view-side")
            .relative()
            .child(crate::debug_control::target("media-view-side"))
            .flex_none()
            .w(px(SIDE_W))
            .max_h(px(room_h))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .font_family(theme::MONO)
                    .text_size(px(11.))
                    .text_color(theme::muted())
                    .child(facts),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_size(px(11.5)).text_color(theme::muted()).child("What the agent sees"))
                    .child(div().rounded(px(8.)).bg(theme::card()).flex().child(self.editable(Field::MediaDescription(m.file.clone()), if m.description.is_empty() { "Say what is in it".into() } else { m.description.clone() }, m.description.clone(), format!("ws-media-desc:{}", m.file), cx)))
                    .child(div().text_size(px(11.5)).line_height(px(16.)).text_color(theme::muted()).child(if m.auto_described { "What the app saw and heard on import; change it and the agent finds the file by your words." } else { "Change it and the agent finds the file by your words." })),
            )
            .child(div().rounded(px(8.)).bg(theme::card()).flex().child(self.editable(Field::MediaTags(m.file.clone()), if tags.is_empty() { "Tags".into() } else { tags.clone() }, tags, format!("ws-media-tags:{}", m.file), cx)))
            .when(!used.is_empty(), |d| d.child(div().flex().flex_col().gap(px(4.)).child(div().text_size(px(11.5)).text_color(theme::muted()).child("Used in")).children(used.iter().map(|u| div().text_size(px(12.)).child(u.clone())))))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    // The agent answers in the bar: the view closes for it.
                    .child(btn("media-use", "Use in a video", Kind::Primary).h(px(28.)).on_click(cx.listener(move |this, _, window, cx| {
                        this.ws_send(ask.clone(), cx);
                        this.bar.sheet = crate::agent_bar::Sheet::Open;
                        this.media.open = None;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    })))
                    .child(btn("media-describe", "Describe again", Kind::Secondary).h(px(28.)).on_click(cx.listener(move |this, _, window, cx| {
                        this.ws_send(again.clone(), cx);
                        this.bar.sheet = crate::agent_bar::Sheet::Open;
                        this.media.open = None;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }))),
            )
            .child(div().flex().child(crate::home_ui::answer_btn(format!("media-remove:{}", m.file), "Remove from the workspace", false).on_click(cx.listener({
                let file = m.file.clone();
                move |this, _, window, cx| {
                    this.remove_media(file.clone(), window, cx);
                    this.media.open = None;
                    window.focus(&this.focus, cx);
                }
            }))));
        let panel = div()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(14.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            // A press inside is not one beside it (which closes).
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .lines(1, 20.)
                            .child(m.file.clone()),
                    )
                    .child(
                        theme::icon_button("media-view-close", "x", "Close (Esc)", true)
                            .relative()
                            .on_click(cx.listener(move |this, _, _, cx| close(this, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(16.))
                    .child(picture)
                    .child(side),
            );
        let home = cx.entity().downgrade();
        Some(crate::dialog::modal(
            true,
            m.file.clone(),
            &self.media.dialog,
            window,
            cx,
            move |_, cx| {
                let _ = home.update(cx, |this, cx| close(this, cx));
            },
            |dialog| dialog.child(panel),
        ))
    }
}

#[derive(Default)]
pub(crate) struct MediaIndex {
    source: Vec<MediaItem>,
    search: String,
    filter: Option<MediaGroup>,
    result: std::rc::Rc<MediaGroups>,
}

#[derive(Default)]
struct MediaGroups {
    /// The files of each group shown (in `MediaGroup::ALL` order).
    groups: [Vec<usize>; MediaGroup::ALL.len()],
    /// The groups that have a file, whether shown or not.
    present: Vec<MediaGroup>,
    undescribed: usize,
    count: usize,
}

impl MediaIndex {
    fn get(
        &mut self,
        media: &[MediaItem],
        search: &str,
        filter: Option<MediaGroup>,
    ) -> std::rc::Rc<MediaGroups> {
        if self.source != media || self.search != search || self.filter != filter {
            let mut result = MediaGroups::default();
            let mut present = [false; MediaGroup::ALL.len()];
            for (i, m) in media.iter().enumerate() {
                let words =
                    format!("{} {} {}", m.file, m.description, m.tags.join(" ")).to_lowercase();
                let group = MediaGroup::of(m, &words);
                let slot = group.index();
                present[slot] = true;
                result.undescribed += usize::from(m.description.trim().is_empty());
                if filter.is_none_or(|shown| shown == group)
                    && search.split_whitespace().all(|word| words.contains(word))
                {
                    result.groups[slot].push(i);
                    result.count += 1;
                }
            }
            result.present = MediaGroup::ALL
                .into_iter()
                .filter(|g| present[g.index()])
                .collect();
            if self.source != media {
                self.source = media.to_vec();
            }
            self.search = search.into();
            self.filter = filter;
            self.result = std::rc::Rc::new(result);
        }
        self.result.clone()
    }
}
