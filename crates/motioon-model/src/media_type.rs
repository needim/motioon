//! The kinds of media file the app reads, by extension and by MIME type: one table for
//! downloads (which type a response is, which name it is saved under), for imports and for
//! the renderer (an SVG is drawn from its paths, not decoded).

use std::path::Path;

use crate::AssetKind;

/// A media file type: its extension, its MIME type and what kind of asset it makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaType {
    pub ext: &'static str,
    pub mime: &'static str,
    pub kind: AssetKind,
}

const fn row(ext: &'static str, mime: &'static str, kind: AssetKind) -> MediaType {
    MediaType { ext, mime, kind }
}

/// Every media type the app reads. The first row of a MIME type gives the extension a file
/// of that type is saved under ("image/jpeg" → "jpg").
pub const MEDIA_TYPES: &[MediaType] = &[
    row("png", "image/png", AssetKind::Image),
    row("jpg", "image/jpeg", AssetKind::Image),
    row("jpeg", "image/jpeg", AssetKind::Image),
    row("webp", "image/webp", AssetKind::Image),
    row("gif", "image/gif", AssetKind::Image),
    row("svg", "image/svg+xml", AssetKind::Image),
    row("heic", "image/heic", AssetKind::Image),
    row("avif", "image/avif", AssetKind::Image),
    row("tiff", "image/tiff", AssetKind::Image),
    row("mp4", "video/mp4", AssetKind::Video),
    row("mov", "video/quicktime", AssetKind::Video),
    row("m4v", "video/x-m4v", AssetKind::Video),
    row("webm", "video/webm", AssetKind::Video),
    row("mp3", "audio/mpeg", AssetKind::Audio),
    row("wav", "audio/wav", AssetKind::Audio),
    row("m4a", "audio/mp4", AssetKind::Audio),
    row("aac", "audio/aac", AssetKind::Audio),
    row("aiff", "audio/aiff", AssetKind::Audio),
];

/// The type of a `Content-Type` value ("image/png; charset=…" reads as "image/png").
pub fn for_mime(content_type: &str) -> Option<&'static MediaType> {
    let mime = content_type.split(';').next().unwrap_or_default().trim();
    MEDIA_TYPES
        .iter()
        .find(|t| t.mime.eq_ignore_ascii_case(mime))
}

/// The type of a file name's extension, in any case.
pub fn for_ext(ext: &str) -> Option<&'static MediaType> {
    MEDIA_TYPES.iter().find(|t| t.ext.eq_ignore_ascii_case(ext))
}

/// The type of a file, by its extension.
pub fn for_path(path: &Path) -> Option<&'static MediaType> {
    for_ext(path.extension()?.to_str()?)
}

/// The type of a file by its first bytes (512 are enough), for the image formats whose
/// signature says which they are; `None` for anything else (video and audio containers are
/// left to the `Content-Type` or the name). An SVG is text that has an `<svg` element and is
/// not an HTML page.
pub fn sniff(head: &[u8]) -> Option<&'static MediaType> {
    let brand = head
        .get(4..8)
        .filter(|b| *b == b"ftyp")
        .and(head.get(8..12));
    let ext = match head {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xff, 0xd8, 0xff, ..] => "jpg",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "webp",
        [b'I', b'I', b'*', 0, ..] | [b'M', b'M', 0, b'*', ..] => "tiff",
        _ if matches!(brand, Some(b"avif" | b"avis")) => "avif",
        _ if matches!(brand, Some(b"heic" | b"heix")) => "heic",
        _ => {
            let text = String::from_utf8_lossy(&head[..head.len().min(512)]).to_ascii_lowercase();
            if text.contains("<svg") && !text.contains("<html") {
                "svg"
            } else {
                return None;
            }
        }
    };
    for_ext(ext)
}

/// Whether `path` is an image the app reads (by its name).
pub fn is_image(path: &Path) -> bool {
    for_path(path).is_some_and(|t| t.kind == AssetKind::Image)
}

/// Whether `path` is an SVG (by its name: macOS's image reader does not know the format).
pub fn is_svg(path: &Path) -> bool {
    for_path(path).is_some_and(|t| t.ext == "svg")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_images_the_app_reads_are_images() {
        assert!(is_image(Path::new("a/Logo.PNG")) && is_image(Path::new("shot.heic")));
        assert!(is_image(Path::new("mark.svg")));
        assert!(!is_image(Path::new("clip.mp4")) && !is_image(Path::new("notes.txt")));
    }

    #[test]
    fn a_mime_type_saves_under_its_first_extension_and_reads_back_as_the_same_kind() {
        assert_eq!(for_mime("image/jpeg; charset=binary").unwrap().ext, "jpg");
        assert_eq!(for_mime("Video/QuickTime").unwrap().ext, "mov");
        assert!(for_mime("text/html").is_none());
        for t in MEDIA_TYPES {
            let canonical = for_mime(t.mime).unwrap();
            assert_eq!(for_ext(canonical.ext).unwrap().kind, t.kind, "{}", t.ext);
        }
        assert!(is_svg(Path::new("logo.SVG")));
        assert!(!is_svg(Path::new("logo.png")));
    }

    #[test]
    fn a_download_is_known_by_its_first_bytes() {
        let ext = |head: &[u8]| sniff(head).map(|t| t.ext);
        assert_eq!(ext(b"\x89PNG\r\n\x1a\n...."), Some("png"));
        assert_eq!(ext(b"\xff\xd8\xff\xe0"), Some("jpg"));
        assert_eq!(ext(b"GIF89a"), Some("gif"));
        assert_eq!(ext(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(ext(b"II*\0...."), Some("tiff"));
        assert_eq!(ext(b"\0\0\0\x1cftypavif"), Some("avif"));
        assert_eq!(ext(b"\0\0\0\x18ftypheic"), Some("heic"));
        assert_eq!(ext(b"<?xml version=\"1.0\"?><svg xmlns=\"\">"), Some("svg"));
        assert_eq!(ext(b"<!doctype html><html><svg></svg>"), None);
        assert_eq!(ext(b"\0\0\0\x18ftypisom"), None);
        assert_eq!(ext(b""), None);
    }
}
