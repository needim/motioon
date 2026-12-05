//! Embedded icons (the free Hugeicons set, stroke-rounded, MIT; see
//! assets/icons/LICENSE-hugeicons.txt). Keys are the names used in the app. A selected state
//! is the same icon in the accent color; the filled ones (`-filled`, the platform UI's
//! `-solid`) are the set's outlines filled.

pub const ICONS: &[(&str, &[u8])] = &[
    // The start window (from its design).
    (
        "tab-projects",
        include_bytes!("../assets/icons/tab-projects.svg"),
    ),
    ("tab-brand", include_bytes!("../assets/icons/tab-brand.svg")),
    (
        "tab-components",
        include_bytes!("../assets/icons/tab-components.svg"),
    ),
    ("tab-media", include_bytes!("../assets/icons/tab-media.svg")),
    (
        "tab-skills",
        include_bytes!("../assets/icons/tab-skills.svg"),
    ),
    (
        "tab-library",
        include_bytes!("../assets/icons/tab-library.svg"),
    ),
    // Made from Hugeicons' plug-01.
    (
        "tab-integrations",
        include_bytes!("../assets/icons/tab-integrations.svg"),
    ),
    (
        "open-editor",
        include_bytes!("../assets/icons/open-editor.svg"),
    ),
    ("ws-folder", include_bytes!("../assets/icons/ws-folder.svg")),
    (
        "brand-board",
        include_bytes!("../assets/icons/brand-board.svg"),
    ),
    (
        "agent-mark",
        include_bytes!("../assets/icons/agent-mark.svg"),
    ),
    // Filled (play button).
    (
        "play-filled",
        include_bytes!("../assets/icons/play-filled.svg"),
    ),
    (
        "pause-filled",
        include_bytes!("../assets/icons/pause-filled.svg"),
    ),
    (
        "refresh-01",
        include_bytes!("../assets/icons/refresh-01.svg"),
    ),
    ("replay", include_bytes!("../assets/icons/replay.svg")),
    // Hugeicons `cursor-remove-selection-01`: a cursor with a minus.
    ("deselect", include_bytes!("../assets/icons/deselect.svg")),
    // The rotate cursor of the selection frame (own drawing): a curved arrow with two heads,
    // and the same shape with a heavier stroke as a light edge around it.
    (
        "rotate-cursor",
        include_bytes!("../assets/icons/rotate-cursor.svg"),
    ),
    (
        "rotate-cursor-halo",
        include_bytes!("../assets/icons/rotate-cursor-halo.svg"),
    ),
    // Key symbols (⏎, ⇧) drawn as icons so they line up with the text.
    (
        "key-return",
        include_bytes!("../assets/icons/key-return.svg"),
    ),
    ("key-shift", include_bytes!("../assets/icons/key-shift.svg")),
    ("shapes", include_bytes!("../assets/icons/shapes.svg")),
    (
        "background",
        include_bytes!("../assets/icons/background.svg"),
    ),
    ("el-arrow", include_bytes!("../assets/icons/el-arrow.svg")),
    ("el-line", include_bytes!("../assets/icons/el-line.svg")),
    ("cap-none", include_bytes!("../assets/icons/cap-none.svg")),
    ("cap-round", include_bytes!("../assets/icons/cap-round.svg")),
    (
        "cap-square",
        include_bytes!("../assets/icons/cap-square.svg"),
    ),
    (
        "cap-line-arrow",
        include_bytes!("../assets/icons/cap-line-arrow.svg"),
    ),
    (
        "cap-triangle",
        include_bytes!("../assets/icons/cap-triangle.svg"),
    ),
    (
        "cap-reversed",
        include_bytes!("../assets/icons/cap-reversed.svg"),
    ),
    (
        "cap-circle",
        include_bytes!("../assets/icons/cap-circle.svg"),
    ),
    (
        "cap-diamond",
        include_bytes!("../assets/icons/cap-diamond.svg"),
    ),
    (
        "lbl-corner-tl",
        include_bytes!("../assets/icons/lbl-corner-tl.svg"),
    ),
    (
        "lbl-corner-tr",
        include_bytes!("../assets/icons/lbl-corner-tr.svg"),
    ),
    (
        "lbl-corner-br",
        include_bytes!("../assets/icons/lbl-corner-br.svg"),
    ),
    (
        "lbl-corner-bl",
        include_bytes!("../assets/icons/lbl-corner-bl.svg"),
    ),
    (
        "lbl-stroke",
        include_bytes!("../assets/icons/lbl-stroke.svg"),
    ),
    (
        "lbl-smooth",
        include_bytes!("../assets/icons/lbl-smooth.svg"),
    ),
    ("lbl-stop", include_bytes!("../assets/icons/lbl-stop.svg")),
    (
        "corners-split",
        include_bytes!("../assets/icons/corners-split.svg"),
    ),
    ("sliders", include_bytes!("../assets/icons/sliders.svg")),
    ("triangle", include_bytes!("../assets/icons/triangle.svg")),
    (
        "arrow-up-to-line",
        include_bytes!("../assets/icons/arrow-up-to-line.svg"),
    ),
    (
        "arrow-down-to-line",
        include_bytes!("../assets/icons/arrow-down-to-line.svg"),
    ),
    ("x", include_bytes!("../assets/icons/x.svg")),
    ("export", include_bytes!("../assets/icons/export.svg")),
    (
        "ripple-delete",
        include_bytes!("../assets/icons/ripple-delete.svg"),
    ),
    ("magnet", include_bytes!("../assets/icons/magnet.svg")),
    ("scrub", include_bytes!("../assets/icons/scrub.svg")),
    ("flag", include_bytes!("../assets/icons/flag.svg")),
    ("sfx", include_bytes!("../assets/icons/sfx.svg")),
    ("focus", include_bytes!("../assets/icons/focus.svg")),
    // Platform UI on the canvas (reel_ui.rs).
    (
        "ui-heart-solid",
        include_bytes!("../assets/icons/ui-heart-solid.svg"),
    ),
    ("ui-heart", include_bytes!("../assets/icons/ui-heart.svg")),
    (
        "ui-comment-solid",
        include_bytes!("../assets/icons/ui-comment-solid.svg"),
    ),
    (
        "ui-comment",
        include_bytes!("../assets/icons/ui-comment.svg"),
    ),
    (
        "ui-bookmark-solid",
        include_bytes!("../assets/icons/ui-bookmark-solid.svg"),
    ),
    (
        "ui-share-solid",
        include_bytes!("../assets/icons/ui-share-solid.svg"),
    ),
    ("ui-send", include_bytes!("../assets/icons/ui-send.svg")),
    ("ui-repeat", include_bytes!("../assets/icons/ui-repeat.svg")),
    ("ui-camera", include_bytes!("../assets/icons/ui-camera.svg")),
    ("ui-more", include_bytes!("../assets/icons/ui-more.svg")),
    (
        "ui-more-vertical",
        include_bytes!("../assets/icons/ui-more-vertical.svg"),
    ),
    ("ui-tv", include_bytes!("../assets/icons/ui-tv.svg")),
    (
        "ui-home-solid",
        include_bytes!("../assets/icons/ui-home-solid.svg"),
    ),
    ("ui-user", include_bytes!("../assets/icons/ui-user.svg")),
    ("ui-inbox", include_bytes!("../assets/icons/ui-inbox.svg")),
    (
        "ui-friends",
        include_bytes!("../assets/icons/ui-friends.svg"),
    ),
    (
        "ui-play-square",
        include_bytes!("../assets/icons/ui-play-square.svg"),
    ),
    ("ui-subs", include_bytes!("../assets/icons/ui-subs.svg")),
    ("ui-search", include_bytes!("../assets/icons/ui-search.svg")),
    (
        "ui-thumbs-up",
        include_bytes!("../assets/icons/ui-thumbs-up.svg"),
    ),
    (
        "ui-thumbs-down",
        include_bytes!("../assets/icons/ui-thumbs-down.svg"),
    ),
    ("ui-music", include_bytes!("../assets/icons/ui-music.svg")),
    ("ui-close", include_bytes!("../assets/icons/ui-close.svg")),
    (
        "ui-share-arrow",
        include_bytes!("../assets/icons/ui-share-arrow.svg"),
    ),
    ("sparkles", include_bytes!("../assets/icons/sparkles.svg")),
    ("layers", include_bytes!("../assets/icons/layers.svg")),
    ("scan", include_bytes!("../assets/icons/scan.svg")),
    (
        "sliders-horizontal",
        include_bytes!("../assets/icons/sliders-horizontal.svg"),
    ),
    ("trash-2", include_bytes!("../assets/icons/trash-2.svg")),
    (
        "wand-sparkles",
        include_bytes!("../assets/icons/wand-sparkles.svg"),
    ),
    (
        "audio-waveform",
        include_bytes!("../assets/icons/audio-waveform.svg"),
    ),
    ("crop", include_bytes!("../assets/icons/crop.svg")),
    ("scissors", include_bytes!("../assets/icons/scissors.svg")),
    ("users", include_bytes!("../assets/icons/users.svg")),
    ("type", include_bytes!("../assets/icons/type.svg")),
    ("circle", include_bytes!("../assets/icons/circle.svg")),
    ("image", include_bytes!("../assets/icons/image.svg")),
    ("film", include_bytes!("../assets/icons/film.svg")),
    ("music", include_bytes!("../assets/icons/music.svg")),
    ("captions", include_bytes!("../assets/icons/captions.svg")),
    (
        "circle-dashed",
        include_bytes!("../assets/icons/circle-dashed.svg"),
    ),
    ("diamond", include_bytes!("../assets/icons/diamond.svg")),
    // Keyframe, filled (keyframe at the playhead).
    (
        "diamond-filled",
        include_bytes!("../assets/icons/diamond-filled.svg"),
    ),
    ("wrench", include_bytes!("../assets/icons/wrench.svg")),
    (
        "file-search",
        include_bytes!("../assets/icons/file-search.svg"),
    ),
    ("pen-line", include_bytes!("../assets/icons/pen-line.svg")),
    (
        "arrow-right-left",
        include_bytes!("../assets/icons/arrow-right-left.svg"),
    ),
    ("spline", include_bytes!("../assets/icons/spline.svg")),
    ("zoom-in", include_bytes!("../assets/icons/zoom-in.svg")),
    ("zoom-out", include_bytes!("../assets/icons/zoom-out.svg")),
    (
        "rotate-ccw",
        include_bytes!("../assets/icons/rotate-ccw.svg"),
    ),
    (
        "rectangle-horizontal",
        include_bytes!("../assets/icons/rectangle-horizontal.svg"),
    ),
    (
        "rectangle-vertical",
        include_bytes!("../assets/icons/rectangle-vertical.svg"),
    ),
    ("braces", include_bytes!("../assets/icons/braces.svg")),
    ("hash", include_bytes!("../assets/icons/hash.svg")),
    (
        "grip-horizontal",
        include_bytes!("../assets/icons/grip-horizontal.svg"),
    ),
    ("history", include_bytes!("../assets/icons/history.svg")),
    (
        "ta-typewriter",
        include_bytes!("../assets/icons/ta-typewriter.svg"),
    ),
    ("ta-rise", include_bytes!("../assets/icons/ta-rise.svg")),
    ("ta-pop", include_bytes!("../assets/icons/ta-pop.svg")),
    ("ta-drop", include_bytes!("../assets/icons/ta-drop.svg")),
    ("ta-slide", include_bytes!("../assets/icons/ta-slide.svg")),
    ("ta-zoom", include_bytes!("../assets/icons/ta-zoom.svg")),
    (
        "ta-fade-out",
        include_bytes!("../assets/icons/ta-fade-out.svg"),
    ),
    ("lbl-clock", include_bytes!("../assets/icons/lbl-clock.svg")),
    (
        "lbl-scale-x",
        include_bytes!("../assets/icons/lbl-scale-x.svg"),
    ),
    (
        "lbl-scale-y",
        include_bytes!("../assets/icons/lbl-scale-y.svg"),
    ),
    ("lbl-angle", include_bytes!("../assets/icons/lbl-angle.svg")),
    (
        "lbl-opacity",
        include_bytes!("../assets/icons/lbl-opacity.svg"),
    ),
    (
        "lbl-corner",
        include_bytes!("../assets/icons/lbl-corner.svg"),
    ),
    ("lbl-fill", include_bytes!("../assets/icons/lbl-fill.svg")),
    ("lbl-color", include_bytes!("../assets/icons/lbl-color.svg")),
    ("lbl-size", include_bytes!("../assets/icons/lbl-size.svg")),
    ("fx-blur", include_bytes!("../assets/icons/fx-blur.svg")),
    ("fx-glow", include_bytes!("../assets/icons/fx-glow.svg")),
    ("fx-goo", include_bytes!("../assets/icons/fx-goo.svg")),
    ("fx-shadow", include_bytes!("../assets/icons/fx-shadow.svg")),
    ("fx-grade", include_bytes!("../assets/icons/fx-grade.svg")),
    ("fx-chroma", include_bytes!("../assets/icons/fx-chroma.svg")),
    ("fx-grain", include_bytes!("../assets/icons/fx-grain.svg")),
    (
        "fx-vignette",
        include_bytes!("../assets/icons/fx-vignette.svg"),
    ),
    ("fx-wave", include_bytes!("../assets/icons/fx-wave.svg")),
    ("volume-2", include_bytes!("../assets/icons/volume-2.svg")),
    (
        "arrow-left-to-line",
        include_bytes!("../assets/icons/arrow-left-to-line.svg"),
    ),
    (
        "arrow-right-to-line",
        include_bytes!("../assets/icons/arrow-right-to-line.svg"),
    ),
    (
        "circle-help",
        include_bytes!("../assets/icons/circle-help.svg"),
    ),
    ("mask", include_bytes!("../assets/icons/mask.svg")),
    ("blend", include_bytes!("../assets/icons/blend.svg")),
    ("link-2", include_bytes!("../assets/icons/link-2.svg")),
    ("link", include_bytes!("../assets/icons/link.svg")),
    ("unlink-2", include_bytes!("../assets/icons/unlink-2.svg")),
];

/// Names gpui-kit's components ask for (its default icon set, `gpui_kit::assets`), drawn here
/// from Hugeicons so the kit's ticks, chevrons and marks match the editor's. The editor serves
/// only its own files (`main.rs` gives gpui its `Assets` alone), so a name the kit asks for
/// and this list leaves out draws nothing. The editor uses some of these itself.
pub const KIT_ICONS: &[(&str, &[u8])] = &[
    (
        "chevrons-up-down",
        include_bytes!("../assets/icons/chevrons-up-down.svg"),
    ),
    ("play", include_bytes!("../assets/icons/play.svg")),
    ("pause", include_bytes!("../assets/icons/pause.svg")),
    ("undo-2", include_bytes!("../assets/icons/undo-2.svg")),
    ("redo-2", include_bytes!("../assets/icons/redo-2.svg")),
    ("plus", include_bytes!("../assets/icons/plus.svg")),
    // Hugeicons `settings-01`: a gear (format settings).
    ("settings", include_bytes!("../assets/icons/settings.svg")),
    ("arrow-up", include_bytes!("../assets/icons/arrow-up.svg")),
    (
        "arrow-down",
        include_bytes!("../assets/icons/arrow-down.svg"),
    ),
    ("minus", include_bytes!("../assets/icons/minus.svg")),
    ("star", include_bytes!("../assets/icons/star.svg")),
    ("square", include_bytes!("../assets/icons/square.svg")),
    ("check", include_bytes!("../assets/icons/check.svg")),
    // The kit's close button: the editor's `x`.
    ("close", include_bytes!("../assets/icons/x.svg")),
    ("info", include_bytes!("../assets/icons/info.svg")),
    (
        "triangle-alert",
        include_bytes!("../assets/icons/triangle-alert.svg"),
    ),
    ("circle-x", include_bytes!("../assets/icons/circle-x.svg")),
    ("loader", include_bytes!("../assets/icons/loader.svg")),
    (
        "folder-open",
        include_bytes!("../assets/icons/folder-open.svg"),
    ),
    (
        "circle-check",
        include_bytes!("../assets/icons/circle-check.svg"),
    ),
    ("copy", include_bytes!("../assets/icons/copy.svg")),
    ("globe", include_bytes!("../assets/icons/globe.svg")),
    (
        "chevron-down",
        include_bytes!("../assets/icons/chevron-down.svg"),
    ),
    (
        "chevron-up",
        include_bytes!("../assets/icons/chevron-up.svg"),
    ),
    ("eye", include_bytes!("../assets/icons/eye.svg")),
    ("eye-off", include_bytes!("../assets/icons/eye-off.svg")),
    (
        "chevron-right",
        include_bytes!("../assets/icons/chevron-right.svg"),
    ),
    (
        "chevron-left",
        include_bytes!("../assets/icons/chevron-left.svg"),
    ),
    ("search", include_bytes!("../assets/icons/search.svg")),
    (
        "panel-left-close",
        include_bytes!("../assets/icons/panel-left-close.svg"),
    ),
    (
        "circle-alert",
        include_bytes!("../assets/icons/circle-alert.svg"),
    ),
];

/// Platform logos in their own colors (from svgl.app), shown with `theme::logo`. A logo
/// with `-light` and `-dark` variants is drawn in the one that suits the theme. The logos
/// fill their files differently (a full square, a circle, a wide shape): the scale makes each
/// look the same size in the same box (a full square reads larger than a circle as wide).
pub const LOGOS: &[Logo] = &[
    // The agents, in the agent bar's menu.
    Logo {
        name: "claude",
        svg: include_bytes!("../assets/logos/claude.svg"),
        scale: 1.0,
    },
    Logo {
        name: "codex-light",
        svg: include_bytes!("../assets/logos/codex-light.svg"),
        scale: 1.0,
    },
    Logo {
        name: "codex-dark",
        svg: include_bytes!("../assets/logos/codex-dark.svg"),
        scale: 1.0,
    },
    Logo {
        name: "instagram",
        svg: include_bytes!("../assets/logos/instagram.svg"),
        scale: 0.84,
    },
    Logo {
        name: "facebook",
        svg: include_bytes!("../assets/logos/facebook.svg"),
        scale: 1.0,
    },
    Logo {
        name: "youtube",
        svg: include_bytes!("../assets/logos/youtube.svg"),
        scale: 1.08,
    },
    Logo {
        name: "whatsapp",
        svg: include_bytes!("../assets/logos/whatsapp.svg"),
        scale: 1.0,
    },
    Logo {
        name: "linkedin",
        svg: include_bytes!("../assets/logos/linkedin.svg"),
        scale: 0.84,
    },
    Logo {
        name: "tiktok-light",
        svg: include_bytes!("../assets/logos/tiktok-light.svg"),
        scale: 0.86,
    },
    Logo {
        name: "tiktok-dark",
        svg: include_bytes!("../assets/logos/tiktok-dark.svg"),
        scale: 0.86,
    },
    Logo {
        name: "x-light",
        svg: include_bytes!("../assets/logos/x-light.svg"),
        scale: 0.86,
    },
    Logo {
        name: "x-dark",
        svg: include_bytes!("../assets/logos/x-dark.svg"),
        scale: 0.86,
    },
];

/// A logo of [`LOGOS`].
pub struct Logo {
    pub name: &'static str,
    pub svg: &'static [u8],
    /// The size it is drawn at, as a share of its box.
    pub scale: f32,
}

/// A frame of each of the library's components, for the gallery (`components/<id>.png`).
const COMPONENT_PICTURES: &[(&str, &[u8])] = &[
    (
        "promo",
        include_bytes!("../../../resources/library/components/promo.png"),
    ),
    (
        "quote",
        include_bytes!("../../../resources/library/components/quote.png"),
    ),
    (
        "lower-third",
        include_bytes!("../../../resources/library/components/lower-third.png"),
    ),
    (
        "sale",
        include_bytes!("../../../resources/library/components/sale.png"),
    ),
];

/// GPUI asset source: serves `icons/<name>.svg`, `logos/<name>.svg` and
/// `components/<id>.png` from the embedded files.
pub struct Assets;

/// The file of an icon (`icons/<name>.svg`): the editor's own or one drawn for the kit.
pub fn icon(name: &str) -> Option<(&'static str, &'static [u8])> {
    ICONS
        .iter()
        .chain(KIT_ICONS)
        .find(|(k, _)| *k == name)
        .copied()
}

/// A logo of [`LOGOS`] by its file name.
pub fn logo(name: &str) -> Option<&'static Logo> {
    LOGOS.iter().find(|l| l.name == name)
}

impl gpui::AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        let svg = |prefix: &str| {
            path.strip_prefix(prefix)
                .and_then(|p| p.strip_suffix(".svg"))
        };
        let picture = path
            .strip_prefix("components/")
            .and_then(|p| p.strip_suffix(".png"))
            .and_then(|n| COMPONENT_PICTURES.iter().find(|(k, _)| *k == n))
            .map(|(_, bytes)| *bytes);
        Ok(svg("icons/")
            .and_then(icon)
            .map(|(_, bytes)| bytes)
            .or_else(|| svg("logos/").and_then(logo).map(|l| l.svg))
            .or(picture)
            .map(std::borrow::Cow::Borrowed))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<gpui::SharedString>> {
        Ok(if path.trim_end_matches('/') == "icons" {
            ICONS
                .iter()
                .chain(KIT_ICONS)
                .map(|(n, _)| format!("icons/{n}.svg").into())
                .collect()
        } else {
            Vec::new()
        })
    }
}

#[cfg(test)]
mod tests {
    use gpui::AssetSource;

    #[test]
    fn every_icon_is_a_valid_svg() {
        for (name, bytes) in super::ICONS.iter().chain(super::KIT_ICONS) {
            let s = std::str::from_utf8(bytes).unwrap();
            assert!(
                s.contains("<svg") && s.contains("viewBox=\"0 0 24 24\""),
                "{name}"
            );
        }
    }

    #[test]
    fn the_icons_drawn_for_the_kit_are_names_the_kit_asks_for() {
        let kit = gpui_kit::assets::Assets;
        let asks = |name: &str| matches!(kit.load(&format!("icons/{name}.svg")), Ok(Some(_)));
        for (name, _) in super::KIT_ICONS {
            assert!(asks(name), "{name} is not in gpui-kit's default icons");
        }
        // A name the kit also asks for belongs in KIT_ICONS, so redrawing it is a choice
        // made knowing every kit component that shows it changes too.
        for (name, _) in super::ICONS {
            assert!(
                !asks(name),
                "{name} is a gpui-kit icon: list it in KIT_ICONS"
            );
        }
    }
}
