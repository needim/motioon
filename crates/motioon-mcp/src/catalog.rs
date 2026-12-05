//! What agents look up: the project's assets, the ready-made things they can name
//! (presets), and the brand kit. Read only.

use std::path::Path;

use motioon_model::{AssetKind, Brand, Project};

/// The kind a tool's `kind` argument names ("images" and "sound" mean what agents mean by
/// them); a refusal names the tool and the options.
pub fn asset_kind(tool: &str, kind: Option<&str>) -> Result<Option<AssetKind>, String> {
    kind.map(|k| {
        AssetKind::from_word(k).ok_or_else(|| {
            format!(
                "{tool}: unknown kind '{}'. Options: {}",
                k.trim().to_lowercase(),
                AssetKind::options()
            )
        })
    })
    .transpose()
}

/// The project's assets, each with where it is used; `kind` keeps one kind ("image",
/// "video", "audio", "font").
pub fn assets(project: &Project, bundle: &Path, kind: Option<&str>) -> Result<String, String> {
    let wanted = asset_kind("list_assets", kind)?;
    let list: Vec<&motioon_model::Asset> = project
        .assets
        .iter()
        .filter(|a| wanted.is_none_or(|w| a.kind == w))
        .collect();
    if list.is_empty() {
        return Ok(match kind {
            Some(k) => format!(
                "No {k} assets in the project. import_file, import_url or add_font bring some in."
            ),
            None => "No assets in the project. import_file, import_url or add_font bring some in."
                .into(),
        });
    }
    let mut out = format!(
        "{} asset(s) (reference by id; \"used by\" lists the layers that show or play it, the backgrounds and the references; one in use can't be removed):\n",
        list.len()
    );
    for a in list {
        let kind = a.kind.id();
        let mut facts = Vec::new();
        if a.width > 0 {
            facts.push(format!("{}×{}", a.width, a.height));
        }
        if let Some(d) = a.duration {
            facts.push(d.to_string());
        }
        if let Some(f) = a.fps {
            facts.push(format!("{f} fps"));
        }
        if a.kind == AssetKind::Video && a.has_sound() {
            facts.push("has sound".into());
        }
        let path = bundle.join(&a.path);
        match std::fs::metadata(&path) {
            Ok(m) => facts.push(format!("{:.1} MB", m.len() as f64 / 1e6)),
            Err(_) => facts.push("FILE MISSING".into()),
        }
        if a.kind == AssetKind::Video
            && motioon_media::proxy_path(bundle, &path).is_some_and(|p| p.is_file())
        {
            facts.push("proxy ready".into());
        }
        if let Some(spoken) = motioon_media::elevenlabs::spoken_words(&path) {
            facts.push(format!(
                "spoken by {} with {} words timed (add_captions uses them)",
                spoken.voice,
                spoken.words.len()
            ));
        }
        let used: Vec<String> = project
            .asset_users(&a.id)
            .iter()
            .map(ToString::to_string)
            .collect();
        out.push_str(&format!(
            "- {} {kind} \"{}\" {} ({}) — {}\n",
            a.id,
            a.name,
            a.path,
            facts.join(", "),
            if used.is_empty() {
                "not used".to_string()
            } else {
                format!("used by {}", used.join(", "))
            }
        ));
    }
    Ok(out)
}

/// A kind of preset `list_presets` lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PresetKind {
    Text,
    Effects,
    Particles,
    Formats,
    SafeAreas,
    CaptionLooks,
    CaptionStyles,
    CaptionEntrances,
    Export,
    Easing,
    BlendModes,
}

impl PresetKind {
    const ALL: [PresetKind; 11] = [
        PresetKind::Text,
        PresetKind::Effects,
        PresetKind::Particles,
        PresetKind::Formats,
        PresetKind::SafeAreas,
        PresetKind::CaptionLooks,
        PresetKind::CaptionStyles,
        PresetKind::CaptionEntrances,
        PresetKind::Export,
        PresetKind::Easing,
        PresetKind::BlendModes,
    ];

    /// Its name, what it is for, and the other names agents use for it.
    fn names(self) -> (&'static str, &'static str, &'static [&'static str]) {
        match self {
            PresetKind::Text => (
                "text",
                "text animations by letter, word or line (apply_text_preset)",
                &["text_animations", "text_presets", "animations"],
            ),
            PresetKind::Effects => (
                "effects",
                "layer effects (effects: [{\"type\": ...}])",
                &["effect"],
            ),
            PresetKind::Particles => (
                "particles",
                "particle layers (add_layer {\"kind\": \"particles\", \"preset\": ...})",
                &[],
            ),
            PresetKind::Formats => ("formats", "canvas sizes (add_format preset)", &["format"]),
            PresetKind::SafeAreas => (
                "safe_areas",
                "platform safe areas (a format's safe_area)",
                &["safe_area"],
            ),
            PresetKind::CaptionLooks => (
                "caption_looks",
                "ready-made caption looks (style_captions look)",
                &["looks", "caption_look"],
            ),
            PresetKind::CaptionStyles => (
                "caption_styles",
                "how the spoken word is shown (captions style)",
                &[],
            ),
            PresetKind::CaptionEntrances => (
                "caption_entrances",
                "how caption words come in (style_captions entrance)",
                &[],
            ),
            PresetKind::Export => (
                "export",
                "ready-made exports (export_video preset)",
                &["exports", "export_presets"],
            ),
            PresetKind::Easing => (
                "easing",
                "easing names for keyframes (\"ease\")",
                &["easings", "ease"],
            ),
            PresetKind::BlendModes => (
                "blend_modes",
                "how a layer blends with what is under it (\"blend\")",
                &["blend", "blend_mode"],
            ),
        }
    }

    fn id(self) -> &'static str {
        self.names().0
    }

    fn find(name: &str) -> Option<PresetKind> {
        Self::ALL.into_iter().find(|k| {
            let (id, _, aliases) = k.names();
            id == name || aliases.contains(&name)
        })
    }

    /// Each preset of the kind: its name and what it is.
    fn entries(self) -> Vec<(String, String)> {
        fn rows<T>(
            list: impl IntoIterator<Item = T>,
            row: impl Fn(T) -> (String, String),
        ) -> Vec<(String, String)> {
            list.into_iter().map(row).collect()
        }
        match self {
            PresetKind::Text => rows(motioon_model::TEXT_PRESETS, |p| {
                (p.name.into(), p.description.into())
            }),
            PresetKind::Effects => rows(motioon_model::EFFECTS, |e| {
                let ranges = e.ranges();
                let about = if ranges.is_empty() {
                    e.name.about.to_string()
                } else {
                    format!("{} ({ranges})", e.name.about)
                };
                (e.name.id.into(), about)
            }),
            PresetKind::Particles => rows(motioon_model::PARTICLE_PRESETS, |p| {
                (p.name.into(), p.description.into())
            }),
            PresetKind::Formats => rows(motioon_model::FORMAT_PRESETS, |p| {
                (
                    p.id.into(),
                    format!("{} {}×{} ({})", p.name, p.width, p.height, p.fits),
                )
            }),
            PresetKind::SafeAreas => rows(
                motioon_model::SAFE_PRESETS.iter().filter(|p| p.listed),
                |p| {
                    let (w, h) = p.ratio.unwrap_or_default();
                    (p.id.into(), format!("{} (for {w}:{h})", p.name))
                },
            ),
            PresetKind::CaptionLooks => rows(motioon_model::CAPTION_LOOKS, |l| {
                (
                    l.id.into(),
                    format!(
                        "{} {}, {} word(s){}",
                        l.family,
                        l.weight,
                        l.max_words,
                        if l.uppercase { ", uppercase" } else { "" }
                    ),
                )
            }),
            PresetKind::CaptionStyles => rows(motioon_model::CaptionStyle::ALL, |s| {
                (s.id().into(), s.about().into())
            }),
            PresetKind::CaptionEntrances => rows(motioon_model::EntranceKind::ALL, |e| {
                (e.id().into(), e.about().into())
            }),
            PresetKind::Export => rows(motioon_media::EXPORT_PRESETS, |p| {
                (p.id.into(), format!("{} — {}", p.name, p.note))
            }),
            PresetKind::Easing => rows(motioon_model::EasingPreset::all(), |e| {
                (e.name().into(), format!("cubic-bezier{:?}", e.bezier()))
            }),
            PresetKind::BlendModes => rows(motioon_model::BlendMode::ALL, |m| {
                (m.id().into(), m.label().into())
            }),
        }
    }
}

/// The presets of `kind`, or every kind with its names when `kind` is not given.
pub fn presets(kind: Option<&str>) -> Result<String, String> {
    let Some(kind) = kind.map(|k| k.trim().to_lowercase().replace([' ', '-'], "_")) else {
        let mut out =
            String::from("Presets by kind (list_presets(kind) gives each with what it does):\n");
        for k in PresetKind::ALL {
            let names: Vec<String> = k.entries().into_iter().map(|(n, _)| n).collect();
            out.push_str(&format!(
                "- {}: {}. {}\n",
                k.id(),
                k.names().1,
                names.join(", ")
            ));
        }
        return Ok(out);
    };
    // The templates of old are the app library's components.
    if matches!(
        kind.as_str(),
        "templates" | "template" | "components" | "component"
    ) {
        return Err("list_presets: the ready-made pieces are the app library's components: list_library lists them and use_component puts one in. Nothing was changed.".into());
    }
    let Some(k) = PresetKind::find(&kind) else {
        let kinds: Vec<&str> = PresetKind::ALL.iter().map(|k| k.id()).collect();
        return Err(format!(
            "list_presets: unknown kind '{kind}'. Options: {}",
            kinds.join(", ")
        ));
    };
    let lines: Vec<String> = k
        .entries()
        .into_iter()
        .map(|(name, what)| format!("- {name}: {what}"))
        .collect();
    Ok(format!(
        "{}: {}\n{}\n",
        k.id(),
        k.names().1,
        lines.join("\n")
    ))
}

/// The brand kit (in a workspace, its design system `workspace` with the project's own values
/// over it): its colors and fonts, how to use them, where each comes from, and the layers bound
/// to each.
pub fn brand_kit(project: &Project, workspace: Option<&Brand>) -> String {
    let in_workspace = workspace.is_some();
    let inherited = workspace.unwrap_or(Brand::empty());
    let b = &project.effective_brand(inherited);
    if b.is_empty() {
        return if in_workspace {
            "The design system is empty. inspect_website reads a site's colors and fonts; set them for every project of the workspace with set_design_system.".into()
        } else {
            "The brand kit is empty. inspect_website reads a site's colors and fonts; set it with apply_ops {\"op\": \"set_brand\", \"brand\": {\"colors\": [...], \"fonts\": [...]}}.".into()
        };
    }
    // Where a value comes from, said only in a workspace (outside one everything is the project's).
    let from = |own: bool, inherited: bool| -> &'static str {
        match (in_workspace, own, inherited) {
            (false, ..) => "",
            (true, true, true) => " (this project's override of the workspace's)",
            (true, true, false) => " (this project only)",
            _ => " (workspace)",
        }
    };
    // Where each brand value is used: layers whose JSON refers to it.
    let layers: Vec<(String, String)> = project
        .compositions
        .iter()
        .flat_map(|c| {
            c.layers.iter().map(move |l| {
                (
                    format!("{}/{}", c.id, l.id),
                    serde_json::to_string(l).unwrap_or_default(),
                )
            })
        })
        .collect();
    let users = |needle: &str| -> String {
        let found: Vec<&str> = layers
            .iter()
            .filter(|(_, j)| j.contains(needle))
            .map(|(id, _)| id.as_str())
            .collect();
        if found.is_empty() {
            "not used".into()
        } else {
            format!("used by {}", found.join(", "))
        }
    };
    let mut out = String::new();
    if !b.colors.is_empty() {
        out.push_str("Colors (bind with {\"var\": \"brand.<id>\"}: a layer follows when the brand changes):\n");
        for c in &b.colors {
            let name = if c.name.is_empty() {
                String::new()
            } else {
                format!(" \"{}\"", c.name)
            };
            let src = from(
                project.brand.color(&c.id).is_some(),
                inherited.color(&c.id).is_some(),
            );
            out.push_str(&format!(
                "- {}{name} = {}{src} — {}\n",
                c.var_id(),
                c.value,
                users(&format!("\"{}\"", c.var_id()))
            ));
        }
    }
    if !b.fonts.is_empty() {
        out.push_str("Fonts (use as \"font\": {\"brand\": \"<role>\"}; a role's size is in px at a 1080 px shorter side, scaled to each format; list_fonts says whether a family is on this Mac):\n");
        for f in &b.fonts {
            let src = from(
                project.brand.font(&f.id).is_some(),
                inherited.font(&f.id).is_some(),
            );
            let size = match f.size {
                Some(px) => format!(
                    ", size {px} px (\"size\": {{\"var\": \"brand.{}.size\"}}; {})",
                    f.id,
                    users(&format!("\"brand.{}.size\"", f.id))
                ),
                None => String::new(),
            };
            out.push_str(&format!(
                "- {}: {} {}{size}{src} — {}\n",
                f.id,
                f.family,
                f.weight,
                users(&format!("\"brand\":\"{}\"", f.id))
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_listed_by_kind_and_an_unknown_kind_names_the_options() {
        for k in PresetKind::ALL {
            assert!(!k.entries().is_empty(), "{k:?}");
        }
        assert!(presets(Some("blend")).unwrap().contains("multiply"));
        assert!(
            presets(Some("flying"))
                .unwrap_err()
                .contains("Options: text, effects")
        );
    }
}
