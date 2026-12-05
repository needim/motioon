//! The brand's logo on the Brand page: one for light backgrounds and one for dark, each shown
//! on the ground it is made for. A logo is picked from the workspace's images, chosen from
//! this Mac or dropped on its place; a file not in the media yet is added to it, in the same
//! undo step (as `set_logo` does for an agent).

use std::path::{Path, PathBuf};

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};

use crate::focus::{FocusItem as _, MenuTrap as _};
use crate::home::Home;
use crate::home_ui::Lines;
use crate::theme;

/// Which of the two logos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LogoSlot {
    /// For light backgrounds: `Logo::file`.
    Light,
    /// For dark backgrounds: `Logo::on_dark`.
    Dark,
}

impl LogoSlot {
    fn key(self) -> &'static str {
        match self {
            LogoSlot::Light => "file",
            LogoSlot::Dark => "on_dark",
        }
    }

    fn about(self) -> &'static str {
        match self {
            LogoSlot::Light => "The logo, for light backgrounds",
            LogoSlot::Dark => "The logo, for dark backgrounds",
        }
    }

    fn of(self, logo: &motioon_model::workspace::Logo) -> &str {
        match self {
            LogoSlot::Light => &logo.file,
            LogoSlot::Dark => &logo.on_dark,
        }
    }

    fn set(self, logo: &mut motioon_model::workspace::Logo, file: String) {
        match self {
            LogoSlot::Light => logo.file = file,
            LogoSlot::Dark => logo.on_dark = file,
        }
    }
}

/// The grounds the two logos are shown on: the same as on the agent's brand board.
use crate::theme::{DARK_GROUND, LIGHT_GROUND};

impl Home {
    /// Makes a file of the workspace's media the logo ("" removes it), as one undo step.
    pub(crate) fn set_logo(&mut self, slot: LogoSlot, file: String) {
        self.brand.logo_menu = None;
        self.change_workspace("Logo", |w| {
            slot.set(&mut w.logo, file);
            Ok(())
        });
    }

    /// Makes a file from this Mac the logo: copied into the workspace's media first, in the
    /// same undo step. Only an image is taken.
    pub(crate) fn set_logo_from_file(&mut self, slot: LogoSlot, path: &Path) {
        self.brand.logo_menu = None;
        let Some(dir) = self.current().map(|e| e.path.clone()) else {
            return;
        };
        match motioon_media::probe(path) {
            Ok(info) if info.kind == motioon_media::MediaKind::Image => {}
            Ok(_) => {
                self.error = Some(format!("Not a logo: {} is not an image", path.display()));
                return;
            }
            Err(e) => {
                self.error = Some(format!("Not a logo: {e:#}"));
                return;
            }
        }
        let item = match motioon_media::workspace_media_item(
            &dir,
            path,
            slot.about().into(),
            vec!["logo".into()],
        ) {
            Ok(i) => i,
            Err(e) => {
                self.error = Some(format!("The logo was not added: {e:#}"));
                return;
            }
        };
        self.change_workspace("Logo", |w| {
            slot.set(&mut w.logo, item.file.clone());
            w.media.push(item);
            Ok(())
        });
    }

    fn choose_logo_file(&mut self, slot: LogoSlot, cx: &mut Context<Self>) {
        self.brand.logo_menu = None;
        let rx = crate::system::pick_paths(
            cx,
            gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Use as Logo".into()),
            },
        );
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.first()
            {
                let _ = this.update(cx, |home, cx| {
                    home.set_logo_from_file(slot, path);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Files dropped on the window while the pointer was over a logo's place: the first image
    /// becomes that logo.
    pub(crate) fn drop_logo(&mut self, slot: LogoSlot, paths: &[PathBuf]) {
        match paths
            .iter()
            .find(|p| motioon_model::media_type::is_image(p))
        {
            Some(p) => self.set_logo_from_file(slot, p),
            None => self.error = Some("Not a logo: drop an image (PNG, JPEG, SVG…)".into()),
        }
    }

    /// The Logo card: the two logos side by side.
    pub(crate) fn logo_card(
        &mut self,
        w: &motioon_model::workspace::Workspace,
        dir: &Path,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .gap(px(10.))
            .child(self.logo_slot(LogoSlot::Light, w, dir, cx))
            .child(self.logo_slot(LogoSlot::Dark, w, dir, cx))
    }

    fn logo_slot(
        &mut self,
        slot: LogoSlot,
        w: &motioon_model::workspace::Workspace,
        dir: &Path,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let file = slot.of(&w.logo).to_string();
        let path = dir
            .join(motioon_model::bundle::WORKSPACE_MEDIA_DIR)
            .join(&file);
        let picture = (!file.is_empty())
            .then(|| self.thumbs.image(path.clone(), 160))
            .flatten();
        let failed = !file.is_empty() && self.thumbs.image_failed(&path, 160);
        let dropping = self.brand.logo_drop == Some(slot);
        let open = self.brand.logo_menu == Some(slot);
        let tile = logo_tile(
            slot.key(),
            slot == LogoSlot::Dark,
            &file,
            picture,
            failed,
            dropping,
            open,
        )
        // Over this place while files are dragged over the window: the drop is the logo's.
        .on_drag_move::<gpui::ExternalPaths>(cx.listener(
            move |this, ev: &gpui::DragMoveEvent<gpui::ExternalPaths>, _, cx| {
                let inside = ev.bounds.contains(&ev.event.position);
                if inside && this.brand.logo_drop != Some(slot) {
                    this.brand.logo_drop = Some(slot);
                    cx.notify();
                } else if !inside && this.brand.logo_drop == Some(slot) {
                    this.brand.logo_drop = None;
                    cx.notify();
                }
            },
        ));
        let menu = open.then(|| self.logo_menu_el(slot, w, dir, &file, cx));
        let home = cx.entity().downgrade();
        // A press on the place opens and closes its menu; a press outside or Escape closes it.
        let tile = crate::popover::press_focuses(tile, &self.focus).into_any_element();
        let tile = crate::popover::popover(
            SharedString::from(format!("ds-logo-popover:{}", slot.key())),
            open,
            menu,
            tile,
            move |open, cx| {
                let _ = home.update(cx, |this, cx| {
                    if open {
                        this.brand.logo_menu = Some(slot);
                    } else if this.brand.logo_menu == Some(slot) {
                        this.brand.logo_menu = None;
                    }
                    cx.notify();
                });
            },
        )
        .offset(px(6.));
        logo_place(tile, slot == LogoSlot::Dark, &file).into_any_element()
    }

    /// What a click on a logo's place offers: the workspace's images, a file from this Mac,
    /// and taking the logo away.
    fn logo_menu_el(
        &mut self,
        slot: LogoSlot,
        w: &motioon_model::workspace::Workspace,
        dir: &Path,
        current: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = |id: String, selected: bool| {
            let row = div()
                .id(SharedString::from(id.clone()))
                .relative()
                .child(crate::debug_control::target(id))
                .h(px(32.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .text_size(px(12.));
            theme::menu_row_fill(row, selected)
        };
        // Every row a stop of the menu: Tab and the arrows go through them, Enter chooses.
        let items = self.focus_items.clone();
        let mut list = div().flex().flex_col().gap(px(theme::MENU_GAP));
        let images: Vec<&motioon_model::workspace::MediaItem> = w
            .media
            .iter()
            .filter(|m| m.kind == motioon_model::AssetKind::Image)
            .collect();
        if images.is_empty() {
            list = list.child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(11.5))
                    .text_color(theme::muted())
                    .child("No images in Media yet"),
            );
        } else {
            list = list.child(
                div()
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(2.))
                    .text_size(px(11.))
                    .text_color(theme::muted())
                    .child("From media"),
            );
        }
        for m in images {
            let thumb = self.thumbs.image(
                dir.join(motioon_model::bundle::WORKSPACE_MEDIA_DIR)
                    .join(&m.file),
                48,
            );
            let file = m.file.clone();
            list = list.child(
                row(
                    format!("ds-logo-pick:{}:{}", slot.key(), m.file),
                    m.file == current,
                )
                .child(
                    div()
                        .flex_none()
                        .size(px(22.))
                        .rounded(px(4.))
                        .overflow_hidden()
                        .bg(theme::card())
                        .children(thumb.map(|img| {
                            gpui::img(img)
                                .size_full()
                                .rounded(px(4.))
                                .object_fit(gpui::ObjectFit::Contain)
                        })),
                )
                .child(div().flex_1().min_w_0().lines(1, 16.).child(m.file.clone()))
                .focus_item(
                    &items,
                    format!("ds-logo-pick:{}:{}", slot.key(), m.file),
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_logo(slot, file.clone());
                    cx.notify();
                })),
            );
        }
        list = list
            .child(div().my(px(4.)).h(px(1.)).bg(theme::border()))
            .child(
                row(format!("ds-logo-choose:{}", slot.key()), false)
                    .child(theme::icon("folder-open", 13.).text_color(theme::fg2()))
                    .child("Choose a file…")
                    .focus_item(&items, format!("ds-logo-choose:{}", slot.key()), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_logo_file(slot, cx);
                        cx.notify();
                    })),
            );
        if !current.is_empty() {
            list = list.child(
                row(format!("ds-logo-remove:{}", slot.key()), false)
                    .text_color(theme::danger_text())
                    .child(theme::icon("trash-2", 13.).text_color(theme::danger_text()))
                    .child("Remove")
                    .focus_item(&items, format!("ds-logo-remove:{}", slot.key()), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_logo(slot, String::new());
                        cx.notify();
                    })),
            );
        }
        div()
            .id(SharedString::from(format!("ds-logo-menu:{}", slot.key())))
            .menu_trap(
                SharedString::from(format!("ds-logo-menu:{}", slot.key())),
                &items.container(format!("ds-logo-menu:{}", slot.key()), cx),
            )
            .relative()
            .child(crate::debug_control::target(format!(
                "ds-logo-menu:{}",
                slot.key()
            )))
            .w(px(240.))
            .max_h(px(280.))
            .overflow_y_scroll()
            .p(px(4.))
            .rounded(px(10.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_md()
            .child(list)
            .into_any_element()
    }
}

/// The place of a logo on the Brand page: its `tile` and, under it, the ground it is for
/// (`dark`) and its file.
pub(crate) fn logo_place(tile: impl IntoElement, dark: bool, file: &str) -> gpui::Div {
    let label = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .flex_none()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .child(if dark { "On dark" } else { "On light" }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(theme::MONO)
                .text_size(px(11.))
                .text_color(theme::muted())
                .lines(1, 16.)
                .child(if file.is_empty() {
                    "not set".to_string()
                } else {
                    file.to_string()
                }),
        );
    div()
        .flex_1()
        .min_w_0()
        .relative()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(tile)
        .child(label)
}

/// A logo on its ground (`dark` or light): its `picture`, or why there is none (no file,
/// one that could not be read, one being read); in the accent while a file is dragged over it
/// (`dropping`) or its menu is `open`. `key` names it ("light", "dark").
pub(crate) fn logo_tile(
    key: &str,
    dark: bool,
    file: &str,
    picture: Option<std::sync::Arc<gpui::RenderImage>>,
    failed: bool,
    dropping: bool,
    open: bool,
) -> gpui::Stateful<gpui::Div> {
    let lit = dropping || open;
    let (ground, faint) = if dark {
        (gpui::rgb(DARK_GROUND), theme::half(LIGHT_GROUND))
    } else {
        (gpui::rgb(LIGHT_GROUND), theme::half(DARK_GROUND))
    };
    let target = format!("ds-logo:{key}");
    div()
        .id(SharedString::from(target.clone()))
        .relative()
        .child(crate::debug_control::target(target))
        .h(px(88.))
        .p(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.))
        .bg(ground)
        .border_1()
        .when(lit, |d| d.border_color(theme::accent()))
        .when(!lit, |d| d.border_color(theme::border()))
        .when(file.is_empty(), |d| d.border_dashed())
        .child(match picture {
            Some(img) => gpui::img(img)
                .size_full()
                .object_fit(gpui::ObjectFit::Contain)
                .into_any_element(),
            None if failed => div()
                .relative()
                .w_full()
                .min_w_0()
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_center()
                .text_color(faint)
                .child(crate::debug_control::target(format!(
                    "ds-logo-unavailable:{key}"
                )))
                .child("Preview unavailable (click to choose another)")
                .into_any_element(),
            None if !file.is_empty() => div()
                .text_size(px(11.))
                .text_color(faint)
                .child("Loading…")
                .into_any_element(),
            None => div()
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_center()
                .text_color(faint)
                .child(if dropping {
                    "Drop to use it"
                } else {
                    "Drop a logo here\nor click to choose"
                })
                .into_any_element(),
        })
}
