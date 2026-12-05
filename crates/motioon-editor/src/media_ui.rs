//! The Media tab in the left panel: the project's image, video and audio assets.
//! Dragging a row onto the canvas, or "+", creates a new layer at the playhead.

use gpui::{AnyElement, Context, IntoElement, Render, SharedString, Window, div, prelude::*, px};
use motioon_model::{AssetId, AssetKind};

use crate::editor::Editor;
use crate::focus::KitNoTabs as _;
use crate::theme;

/// The asset being dragged (becomes a layer when dropped on the canvas). While dragging it
/// appears as a small label next to the cursor.
#[derive(Clone)]
pub struct AssetDrag {
    pub id: AssetId,
    pub name: SharedString,
    pub icon: &'static str,
}

impl Render for AssetDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .h(px(28.))
            .rounded_full()
            .bg(theme::raised())
            .border_1()
            .border_color(theme::accent())
            .shadow_lg()
            .text_size(px(theme::TEXT_XS))
            .text_color(theme::fg())
            .child(theme::icon(self.icon, 13.).text_color(theme::accent()))
            .child(self.name.clone())
    }
}

/// A length as people read it: "0.4 s", "12.5 s", "3:07".
fn clock(secs: f64) -> String {
    let secs = secs.max(0.0);
    if secs < 60.0 {
        return format!("{:.1}s", secs);
    }
    crate::presentation::duration(secs)
}

/// A sound effect (`assets/sfx/`, where projects kept the sounds of the old built-in bank),
/// listed apart from the media.
fn is_sound_effect(asset: &motioon_model::Asset) -> bool {
    asset.kind == AssetKind::Audio && motioon_model::bundle::is_bank_sound(&asset.path)
}

/// More media than this, and the panel can be searched by name.
const SEARCH_FROM: usize = 8;

/// The Media tab's own state: its search.
pub struct MediaTab {
    pub search: gpui::Entity<gpui_kit::component::input::InputState>,
    _search: gpui::Subscription,
}

impl MediaTab {
    pub fn new(window: &mut gpui::Window, cx: &mut Context<Editor>) -> Self {
        let search = cx.new(|cx| {
            gpui_kit::component::input::InputState::new(window, cx).placeholder("Search media")
        });
        // Filter the list while typing.
        let sub = cx.observe(&search, |_, _, cx| cx.notify());
        Self {
            search,
            _search: sub,
        }
    }
}

impl Editor {
    pub fn media_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let bundle = self.bundle_dir();
        // Fonts are not media: they show up with the brand fonts and in the font lists.
        let all: Vec<_> = self
            .base
            .assets
            .iter()
            .filter(|a| a.kind != AssetKind::Font)
            .cloned()
            .collect();
        // Searched by name once there are more than a handful.
        let searchable = all.len() > SEARCH_FROM;
        let query = self.media_tab.search.read(cx).value().trim().to_lowercase();
        let assets: Vec<_> = all
            .into_iter()
            .filter(|a| {
                !searchable
                    || query.is_empty()
                    || a.name.to_lowercase().contains(&query)
                    || a.id.0.to_lowercase().contains(&query)
            })
            .collect();

        // The panel is titled Media already: a row of what can be done with it.
        let header = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .when(searchable, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(30.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(theme::RADIUS))
                        .bg(theme::card())
                        .child(theme::icon("search", 13.).text_color(theme::faint()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .kit_no_tabs()
                                .child(crate::kit_field::input(&self.media_tab.search, 13.)),
                        ),
                )
            })
            .when(!searchable, |d| d.child(div().flex_1()))
            .child(
                theme::labelled_button("media-add", "plus", "Add files…", true)
                    .on_click(cx.listener(|this, _, _, cx| this.pick_media_files(cx))),
            );

        if self.base.assets.iter().all(|a| a.kind == AssetKind::Font) {
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(crate::ui::empty_state(
                    "image",
                    "No media yet",
                    "Drag image, video or audio files onto the window, or add them here.",
                    vec![
                        theme::labelled_button("media-add-empty", "plus", "Add files…", true)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_media_files(cx)))
                            .into_any_element(),
                    ],
                ))
                .into_any_element();
        }

        // By kind: videos, images, sounds, then the sound effects in assets/sfx/ (there can
        // be dozens), each under a quiet header with its count.
        let group_of = |a: &motioon_model::Asset| -> usize {
            match a.kind {
                _ if is_sound_effect(a) => 3,
                AssetKind::Video => 0,
                AssetKind::Image => 1,
                _ => 2,
            }
        };
        let mut assets = assets;
        assets.sort_by_key(|a| group_of(a));
        let groups: Vec<usize> = assets.iter().map(group_of).collect();
        let counts = |g: usize| groups.iter().filter(|x| **x == g).count();
        let rows = assets.into_iter().map(|asset| {
            let id = asset.id.clone();
            let icon = crate::presentation::asset_icon(asset.kind);
            let name: SharedString = if asset.name.is_empty() {
                asset.id.0.clone().into()
            } else {
                asset.name.clone().into()
            };
            let meta = {
                let dur = asset.duration.map(|d| clock(d.as_secs_f64()));
                let dims = (asset.width > 0).then(|| format!("{}×{}", asset.width, asset.height));
                let kind = match asset.kind {
                    AssetKind::Image => "Image",
                    AssetKind::Video => "Video",
                    AssetKind::Audio => "Audio",
                    AssetKind::Font => "Font",
                };
                // A large video's proxy (what the editor plays): being made, or there.
                let proxy = match (&self.proxies, &bundle, asset.kind) {
                    (Some(p), Some(b), AssetKind::Video) => match p.state(&b.join(&asset.path)) {
                        Some(motioon_media::ProxyState::Making(f)) => {
                            Some(format!("Proxy {}", crate::presentation::percent(f)))
                        }
                        Some(motioon_media::ProxyState::Waiting) => Some("Proxy soon".into()),
                        Some(motioon_media::ProxyState::Ready(_)) => Some("Proxy".into()),
                        _ => None,
                    },
                    _ => None,
                };
                [Some(kind.to_string()), dur, dims, proxy]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ")
            };
            let in_use = self.asset_in_use(&id);
            // Use the same file-aware cache as the timeline: a path-only GPUI image
            // stays cached after the underlying file is replaced or removed.
            let picture_path = bundle
                .as_ref()
                .filter(|_| asset.kind == AssetKind::Image)
                .map(|b| b.join(&asset.path));
            let picture = picture_path
                .as_ref()
                .and_then(|path| self.thumbs.image(path.clone(), 80));
            let failed = picture_path
                .as_ref()
                .is_some_and(|path| self.thumbs.image_failed(path, 80));
            let thumb = div()
                .id(SharedString::from(format!("asset-preview-{id}")))
                .relative()
                .size(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .overflow_hidden()
                .bg(theme::raised())
                .map(|d| match picture {
                    Some(picture) => d
                        .child(crate::debug_control::target(format!(
                            "asset-preview-ready:{id}"
                        )))
                        .child(self.thumbs.cover(picture, gpui::Corners::all(px(6.)))),
                    None => d
                        .child(theme::icon(icon, 16.).text_color(theme::fg2()))
                        .when(failed, |d| {
                            d.tooltip(theme::tooltip(
                                "Image unavailable: restore the file to refresh its preview",
                            ))
                            .child(crate::debug_control::target(format!(
                                "asset-preview-unavailable:{id}"
                            )))
                        }),
                });
            let drag = AssetDrag {
                id: id.clone(),
                name: name.clone(),
                icon,
            };
            let (add_id, remove_id, dbl_id) = (id.clone(), id.clone(), id.clone());
            div()
                .id(SharedString::from(format!("asset-{id}")))
                .relative()
                .child(crate::debug_control::target(format!("asset-{id}")))
                .group("asset-row")
                .w_full()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .p(px(4.))
                .rounded(px(theme::RADIUS))
                .hover(|s| s.bg(theme::hover()))
                .cursor_grab()
                .tooltip(theme::tooltip(
                    "Drag onto the canvas, or double-click to add at the playhead",
                ))
                .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
                // Double-click also adds.
                .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                    if ev.click_count() == 2 {
                        this.add_asset_layer(&dbl_id);
                        cx.notify();
                    }
                }))
                .child(thumb)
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
                                .child(name),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme::faint())
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(theme::mixed(meta)),
                        ),
                )
                // A shortcut while pointed at: dragging and double-clicking add it too.
                .child(
                    div()
                        .invisible()
                        .group_hover("asset-row", |s| s.visible())
                        .child(
                            theme::icon_button(
                                SharedString::from(format!("asset-add-{id}")),
                                "plus",
                                "Add at playhead",
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.add_asset_layer(&add_id);
                                    cx.notify();
                                },
                            )),
                        ),
                )
                // An asset in use cannot be deleted (its layers must be deleted first).
                .when(!in_use, |d| {
                    d.child(
                        theme::quiet_icon_button(
                            SharedString::from(format!("asset-remove-{id}")),
                            "trash-2",
                            "Remove unused media",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.remove_asset(&remove_id);
                            cx.notify();
                        })),
                    )
                })
        });

        const NAMES: [&str; 4] = ["Video", "Images", "Audio", "Sound effects"];
        let mut last: Option<usize> = None;
        let mut items: Vec<AnyElement> = Vec::new();
        for (row, g) in rows.zip(groups.iter().copied()) {
            if last != Some(g) {
                last = Some(g);
                items.push(
                    div()
                        .pt(px(if items.is_empty() { 2. } else { 8. }))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::muted())
                        .child(NAMES[g])
                        .child(
                            theme::num(div())
                                .text_color(theme::faint())
                                .child(counts(g).to_string()),
                        )
                        .into_any_element(),
                );
            }
            items.push(row.into_any_element());
        }
        let nothing_found = items.is_empty();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(div().pb(px(6.)).child(header))
            .children(items)
            .when(nothing_found, |d| {
                d.child(
                    div()
                        .pt(px(12.))
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::muted())
                        .child("No media with that name."),
                )
            })
            .into_any_element()
    }
}
