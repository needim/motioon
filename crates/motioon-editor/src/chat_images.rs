//! Images in the Assistant chat: attached by dropping files on the chat, pasting (⌘V) or
//! the image button; shown above the message box until it is sent; sent to the agent as
//! images, and kept in the project (`chat/attachments/`) so the agent can also put one in the
//! video with `import_file`. Large images are made smaller first (macOS's `sips`): an agent
//! sees no more than about 1568 px on the long side, and a smaller file costs less.

use std::path::{Path, PathBuf};

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use motioon_agent::PromptImage;

use crate::editor::Editor;
use crate::theme;

/// How tall a frame the agent looked at is shown in the chat.
const FRAME_HEIGHT: f32 = 170.0;

/// The size to draw an image at, keeping its proportions, no larger than `max_w` × `max_h`.
/// Image sizes are read once per file.
fn fitted(path: &Path, max_w: f32, max_h: f32) -> (f32, f32) {
    use std::sync::{Mutex, OnceLock};
    static SIZES: OnceLock<Mutex<std::collections::HashMap<PathBuf, (u32, u32)>>> = OnceLock::new();
    let sizes = SIZES.get_or_init(Default::default);
    let known = sizes.lock().ok().and_then(|m| m.get(path).copied());
    let (w, h) = match known.or_else(|| pixel_size(path)) {
        Some(size) => {
            if let Ok(mut m) = sizes.lock() {
                m.insert(path.to_path_buf(), size);
            }
            size
        }
        None => return (max_h, max_h),
    };
    let scale = (max_w / w.max(1) as f32).min(max_h / h.max(1) as f32);
    (w as f32 * scale, h as f32 * scale)
}

/// The longest side an attached image is sent at.
const MAX_SIDE: u32 = 1568;

/// Whether a file can go with a message as an image: a picture the app reads, which is sent
/// as PNG or JPEG. An SVG is not one (it is drawn, not read as a picture; on the start
/// window's bar it goes to the workspace's media).
pub fn is_attachable(path: &Path) -> bool {
    motioon_model::media_type::is_image(path) && !motioon_model::media_type::is_svg(path)
}

/// The attached files as images for the agent, each with the MIME type of its kind (a file
/// that can't be read, or is not an image the app reads, is left out).
pub fn prompt_images(paths: &[PathBuf]) -> Vec<PromptImage> {
    paths
        .iter()
        .filter_map(|p| {
            let mime = motioon_model::media_type::for_path(p)
                .filter(|t| t.kind == motioon_model::AssetKind::Image)?
                .mime;
            let data = std::fs::read(p).ok()?;
            Some(PromptImage {
                mime: mime.into(),
                data,
            })
        })
        .collect()
}

/// Pixel size of an image file, as `sips` reads it.
fn pixel_size(path: &Path) -> Option<(u32, u32)> {
    let out = std::process::Command::new("sips")
        .args(["-g", "pixelWidth", "-g", "pixelHeight"])
        .arg(path)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let value = |key: &str| {
        text.lines()
            .find_map(|l| l.trim().strip_prefix(key)?.trim().parse::<u32>().ok())
    };
    Some((value("pixelWidth:")?, value("pixelHeight:")?))
}

/// Keeps an image given as bytes (pasted, or a frame) in `dir` as [`store`] does, named after
/// `stem`; `ext` is its format. The error says what went wrong.
pub(crate) fn store_bytes(
    bytes: &[u8],
    stem: &str,
    ext: &str,
    dir: &Path,
) -> Result<PathBuf, String> {
    let raw = dir.join(format!(".{stem}.{ext}"));
    std::fs::create_dir_all(dir)
        .and_then(|_| std::fs::write(&raw, bytes))
        .map_err(|e| format!("the image could not be kept: {}: {e}", dir.display()))?;
    let named = dir.join(format!("{stem}.{ext}"));
    let stored = std::fs::rename(&raw, &named)
        .map_err(|e| format!("the image could not be kept: {e}"))
        .and_then(|()| store(&named, dir));
    let _ = std::fs::remove_file(&raw);
    let _ = std::fs::remove_file(&named);
    stored
}

/// Copies an image into `dir` as PNG (when it may have transparency) or JPEG, no larger than
/// [`MAX_SIDE`]; returns the new file.
pub(crate) fn store(source: &Path, dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let png = matches!(ext.as_str(), "png" | "gif" | "webp" | "tif" | "tiff");
    let stem: String = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let target = dir.join(format!(
        "{stamp}-{stem}.{}",
        if png { "png" } else { "jpg" }
    ));
    let mut cmd = std::process::Command::new("sips");
    cmd.args(["-s", "format", if png { "png" } else { "jpeg" }]);
    // Only made smaller: `-Z` would also enlarge a small image.
    if pixel_size(source).is_some_and(|(w, h)| w.max(h) > MAX_SIDE) {
        cmd.args(["-Z", &MAX_SIDE.to_string()]);
    }
    let out = cmd
        .arg(source)
        .arg("--out")
        .arg(&target)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() || !target.is_file() {
        return Err(format!(
            "{} is not an image this Mac can read",
            source.display()
        ));
    }
    Ok(target)
}

/// A square thumbnail of an attached image (its middle, 144 px), made once next to it in
/// `.thumbs/`: drawn at the box's own size it has the box's rounded corners, which a picture
/// cut to the box by "cover" would not.
pub fn thumbnail(image: &Path) -> PathBuf {
    let thumb = thumb_path(image);
    let dir = thumb.parent().unwrap_or(Path::new(".")).to_path_buf();
    if thumb.is_file() {
        return thumb;
    }
    let Some((w, h)) = pixel_size(image) else {
        return image.to_path_buf();
    };
    let side = w.min(h).to_string();
    let made = std::fs::create_dir_all(&dir).is_ok()
        && std::process::Command::new("sips")
            .args(["-s", "format", "png", "--cropToHeightWidth", &side, &side])
            .arg(image)
            .arg("--out")
            .arg(&thumb)
            .output()
            .is_ok_and(|o| o.status.success())
        && std::process::Command::new("sips")
            .args(["-z", "144", "144"])
            .arg(&thumb)
            .output()
            .is_ok_and(|o| o.status.success());
    if made { thumb } else { image.to_path_buf() }
}

/// Where an image's thumbnail is kept.
fn thumb_path(image: &Path) -> PathBuf {
    let name = image
        .file_name()
        .map_or_else(|| "thumb".into(), |n| n.to_string_lossy().into_owned());
    image
        .parent()
        .unwrap_or(Path::new("."))
        .join(".thumbs")
        .join(format!("{name}.png"))
}

impl Editor {
    fn attachments_dir(&self) -> Option<PathBuf> {
        Some(
            self.bundle
                .as_ref()?
                .join(motioon_model::bundle::CHAT_DIR)
                .join("attachments"),
        )
    }

    /// A path in the project bundle as the agent and the chat history name it.
    pub(crate) fn bundle_relative(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(self.bundle.as_ref()?).ok()?;
        Some(rel.to_string_lossy().into_owned())
    }

    /// Attaches image files to the message being written (other files are named in a toast).
    pub fn attach_images(&mut self, paths: &[PathBuf]) {
        let Some(dir) = self.attachments_dir() else {
            self.notify_error("Images can't be attached: the project is not saved in a folder");
            return;
        };
        let (images, others): (Vec<&PathBuf>, Vec<&PathBuf>) = paths
            .iter()
            .partition(|p| crate::chat_images::is_attachable(p));
        for path in images {
            match store(path, &dir) {
                Ok(stored) => self.assistant.attachments.push(stored),
                Err(e) => self.notify_error(format!("Not attached: {e}")),
            }
        }
        if let Some(first) = others.first() {
            let name = first
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            self.notify_warning(format!("Only images can be attached to a message: {name}"));
        }
    }

    /// Attaches an image from the clipboard (its bytes and format).
    pub fn attach_image_bytes(&mut self, bytes: &[u8], ext: &str) {
        let Some(dir) = self.attachments_dir() else {
            return;
        };
        match store_bytes(bytes, "pasted", ext, &dir) {
            Ok(stored) => self.assistant.attachments.push(stored),
            Err(e) => self.notify_error(format!("Not attached: {e}")),
        }
    }

    /// The images attached to the message being written, each with a × that takes it off.
    pub(crate) fn attachment_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let attached = &self.assistant.attachments;
        if attached.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(attached.iter().enumerate().map(|(i, path)| {
                    div()
                        .id(("attachment", i))
                        .relative()
                        .child(crate::debug_control::target(format!("attachment-{i}")))
                        .size(px(52.))
                        .rounded(px(8.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::raised())
                        .child(gpui::img(thumbnail(path)).size_full().rounded(px(7.)))
                        .child(
                            div()
                                .id(("attachment-x", i))
                                .child(crate::debug_control::target(format!(
                                    "attachment-remove-{i}"
                                )))
                                .absolute()
                                .top(px(2.))
                                .right(px(2.))
                                .size(px(16.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(theme::picture_badge())
                                .tooltip(theme::tooltip("Remove"))
                                .child(theme::icon("x", 10.).text_color(theme::on_picture_badge()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if i < this.assistant.attachments.len() {
                                        let path = this.assistant.attachments.remove(i);
                                        let _ = std::fs::remove_file(thumb_path(&path));
                                        let _ = std::fs::remove_file(path);
                                    }
                                    cx.notify();
                                })),
                        )
                }))
                .into_any_element(),
        )
    }

    /// The image button beside the agent picker: picks image files to attach.
    pub(crate) fn attach_button(&self, cx: &mut Context<Self>) -> AnyElement {
        // Before the agent is ready nothing is known; an agent that takes no images is told
        // the files' paths only.
        let blind = self.assistant.images_ok == Some(false);
        theme::icon_button(
            "attach-image",
            "image",
            if blind {
                "Attach images (this agent gets their files, not the pictures)"
            } else {
                "Attach images (or paste or drop them here)"
            },
            true,
        )
        .relative()
        .on_click(cx.listener(|_, _, _, cx| {
            let picked = crate::system::pick_paths(
                cx,
                gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some(SharedString::from("Attach")),
                },
            );
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(paths))) = picked.await {
                    let _ = this.update(cx, |this, cx| {
                        this.attach_images(&paths);
                        cx.notify();
                    });
                }
            })
            .detach();
        }))
        .into_any_element()
    }

    /// Keeps the images of a tool's result (a frame, a contact sheet) in the bundle's
    /// `chat/frames/`: their paths there, for the chat and its history.
    pub(crate) fn save_frames(&self, images: &[PromptImage]) -> Vec<String> {
        let Some(dir) = self
            .bundle
            .as_ref()
            .map(|b| b.join(motioon_model::bundle::CHAT_DIR).join("frames"))
        else {
            return Vec::new();
        };
        if images.is_empty() || std::fs::create_dir_all(&dir).is_err() {
            return Vec::new();
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        images
            .iter()
            .enumerate()
            .filter_map(|(k, image)| {
                let ext = if image.mime == "image/png" {
                    "png"
                } else {
                    "jpg"
                };
                let path = dir.join(format!("{stamp}-{k}.{ext}"));
                std::fs::write(&path, &image.data).ok()?;
                self.bundle_relative(&path)
            })
            .collect()
    }

    /// The frames the agent looked at in a group of tool calls, as large as the chat allows;
    /// a click opens one in Preview.
    pub(crate) fn tool_frames(
        &self,
        group: usize,
        tools: &[crate::assistant::ChatItem],
    ) -> Option<AnyElement> {
        let bundle = self.bundle.as_ref()?;
        let paths: Vec<PathBuf> = tools
            .iter()
            .filter_map(|t| match t {
                crate::assistant::ChatItem::Tool { images, .. } => Some(images),
                _ => None,
            })
            .flatten()
            .map(|p| bundle.join(p))
            .collect();
        if paths.is_empty() {
            return None;
        }
        Some(
            div()
                .pl(px(18.))
                .pt(px(4.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(paths.into_iter().enumerate().map(|(k, path)| {
                    let open = path.clone();
                    div()
                        .id(SharedString::from(format!("frame-{group}-{k}")))
                        .relative()
                        .child(crate::debug_control::target(format!("frame-{group}-{k}")))
                        .flex_none()
                        .w_full()
                        .h(px(FRAME_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(theme::tooltip("Open in Preview"))
                        // Drawn at its own proportions, as large as the box allows: sized by
                        // its pixels, as fitting it to the box drew it far larger.
                        .child({
                            let (w, h) = fitted(&path, self.panes.right - 60.0, FRAME_HEIGHT);
                            gpui::img(path).w(px(w)).h(px(h)).rounded(px(6.))
                        })
                        .on_click(move |_, _, cx| cx.open_with_system(&open))
                }))
                .into_any_element(),
        )
    }

    /// The images of a sent message, small, in the chat (`paths` are in the bundle).
    pub(crate) fn sent_images(&self, message: usize, paths: &[String]) -> Option<AnyElement> {
        let bundle = self.bundle.as_ref()?;
        if paths.is_empty() {
            return None;
        }
        Some(
            div()
                .max_w(px(270.))
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(px(4.))
                .children(paths.iter().enumerate().map(|(k, p)| {
                    div()
                        .id(SharedString::from(format!("sent-image-{message}-{k}")))
                        .size(px(72.))
                        .rounded(px(8.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::raised())
                        .child(
                            gpui::img(thumbnail(&bundle.join(p)))
                                .size_full()
                                .rounded(px(7.)),
                        )
                }))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poster() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/assets/poster.png")
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("motioon-attach-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_small_image_is_kept_at_its_size() {
        let dir = scratch("small");
        let stored = store(&poster(), &dir).unwrap();
        assert_eq!(stored.extension().and_then(|e| e.to_str()), Some("png"));
        assert_eq!(pixel_size(&stored), Some((270, 480)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_large_image_is_made_smaller() {
        let dir = scratch("large");
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.jpg");
        let made = std::process::Command::new("sips")
            .args(["-s", "format", "jpeg", "-z", "3200", "1800"])
            .arg(poster())
            .arg("--out")
            .arg(&big)
            .output()
            .unwrap();
        assert!(made.status.success());
        let stored = store(&big, &dir.join("attachments")).unwrap();
        assert_eq!(stored.extension().and_then(|e| e.to_str()), Some("jpg"));
        let (w, h) = pixel_size(&stored).unwrap();
        assert_eq!(w.max(h), MAX_SIDE, "{w}×{h}");
        let images = prompt_images(&[stored]);
        assert_eq!(images[0].mime, "image/jpeg");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_picture_goes_with_a_message_and_an_svg_does_not() {
        assert!(is_attachable(Path::new("a/Shot.PNG")) && is_attachable(Path::new("b.heic")));
        assert!(!is_attachable(Path::new("logo.svg")) && !is_attachable(Path::new("clip.mp4")));
    }

    #[test]
    fn a_thumbnail_is_the_middle_of_the_image_made_square() {
        let dir = scratch("thumb");
        let stored = store(&poster(), &dir).unwrap();
        let thumb = thumbnail(&stored);
        assert_eq!(thumb, thumb_path(&stored));
        assert_eq!(pixel_size(&thumb), Some((144, 144)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
