//! Importing media files into the project package (shared by the editor and CLI).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use motioon_model::bundle::ASSETS_DIR;
use motioon_model::naming::{SlugStyle, slug, unique_id};
use motioon_model::{
    Asset, AssetId, AssetKind, AudioLayer, Command, CompId, Format, ImageLayer, Layer, LayerId,
    LayerKind, Project, Time, Vec2, VideoLayer,
};

use crate::decode::probe;

/// Copies the file into the package's `assets/` folder (a font into `assets/fonts/`, named
/// for its family) with a unique name and returns the asset record.
/// Does not copy if the file is already inside the package.
pub fn import_file(bundle: &Path, src: &Path, taken: &[AssetId]) -> Result<Asset> {
    let info = probe(src)?;
    let family = crate::font_family(src).filter(|_| info.kind == crate::MediaKind::Font);
    let dir = match family {
        Some(_) => motioon_model::bundle::FONTS_DIR,
        None => ASSETS_DIR,
    };
    let assets_dir = bundle.join(dir);
    std::fs::create_dir_all(&assets_dir)?;

    let canonical_bundle = bundle
        .canonicalize()
        .unwrap_or_else(|_| bundle.to_path_buf());
    let canonical_src = src
        .canonicalize()
        .with_context(|| format!("could not read {}", src.display()))?;
    let rel = match canonical_src.strip_prefix(&canonical_bundle) {
        Ok(inside) => inside.to_path_buf(),
        Err(_) => {
            let file_name = src
                .file_name()
                .context("missing file name")?
                .to_string_lossy()
                .to_string();
            let (stem, ext) = file_name.rsplit_once('.').unwrap_or((&file_name, ""));
            let name = motioon_model::bundle::free_file_name(&assets_dir, stem, ext);
            std::fs::copy(src, assets_dir.join(&name))
                .with_context(|| format!("could not copy {}", src.display()))?;
            Path::new(dir).join(name)
        }
    };

    let base = slug(
        &rel.file_stem().unwrap_or_default().to_string_lossy(),
        SlugStyle::Id,
        "media",
    );
    let id = unique_id(&base, |id| taken.iter().any(|t| t.0 == id));

    Ok(Asset {
        id: AssetId(id),
        // A font's name is its family, the name text uses it by.
        name: family.unwrap_or_else(|| {
            src.file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default()
        }),
        path: rel.to_string_lossy().to_string(),
        kind: info.kind.into(),
        width: info.width,
        height: info.height,
        // Keep it readable in the document: round to milliseconds.
        duration: info
            .duration
            .map(|d| Time::from_secs_f64(d).rounded_to_ms()),
        fps: info.fps.map(f64::from),
        has_audio: info.has_audio,
    })
}

/// Layer for an asset: image/video centered on the canvas, scaled to fit the canvas
/// (contain); audio files become audio layers. Fonts have no layer (`None`).
fn layer_for_asset(asset: &Asset, format: &Format, layer_id: &str) -> Option<Layer> {
    let kind = match asset.kind {
        AssetKind::Font => return None,
        AssetKind::Image => LayerKind::Image(ImageLayer {
            asset: asset.id.clone(),
        }),
        AssetKind::Video => LayerKind::Video(VideoLayer::new(asset.id.clone())),
        AssetKind::Audio => {
            let mut layer = Layer::new(
                asset.name.clone(),
                LayerKind::Audio(AudioLayer::new(asset.id.clone())),
            );
            layer.id = layer_id.into();
            layer.duration = asset.duration;
            return Some(layer);
        }
    };
    let mut layer = Layer::new(asset.name.clone(), kind);
    layer.id = layer_id.into();
    let (w, h) = (asset.width.max(1) as f64, asset.height.max(1) as f64);
    let fit = (format.width as f64 / w).min(format.height as f64 / h);
    layer.transform.position =
        Vec2::new(format.width as f64 / 2.0, format.height as f64 / 2.0).into();
    layer.transform.scale = Vec2::splat(motioon_model::round_to(fit, 3)).into();
    if asset.kind == AssetKind::Video {
        layer.duration = asset.duration;
    }
    Some(layer)
}

/// Where an imported file's layer goes: on top of `comp`, fitted to `format`, from `start`.
#[derive(Clone, Copy, Debug)]
pub struct Placement<'a> {
    pub comp: &'a CompId,
    pub format: &'a Format,
    pub start: Time,
}

impl<'a> Placement<'a> {
    /// On top of the main composition, fitted to the main format, from the start (`None`
    /// for a project without a format).
    pub fn main(project: &'a Project) -> Option<Self> {
        Some(Self {
            comp: &project.main,
            format: project.main_format()?,
            start: Time::ZERO,
        })
    }
}

/// An id no layer of `project` has, nor one that `pending` (commands of the same step) adds:
/// `base`, else `base-2`, `base-3`, …
pub(crate) fn free_layer_id(project: &Project, pending: &[Command], base: &str) -> String {
    unique_id(base, |id| {
        project.find_layer(&id.into()).is_some()
            || pending
                .iter()
                .any(|c| matches!(c, Command::AddLayer { layer, .. } if layer.id.0 == id))
    })
}

/// The command putting a layer of `asset` (already in the project, or added before it in the
/// same step) at `place`, under a free id; `None` for a font, which has no layer.
fn asset_layer_command(
    project: &Project,
    pending: &[Command],
    asset: &Asset,
    place: Placement,
) -> Option<Command> {
    let id = free_layer_id(project, pending, &asset.id.0);
    let mut layer = layer_for_asset(asset, place.format, &id)?;
    layer.start = place.start;
    Some(Command::AddLayer {
        comp: place.comp.clone(),
        index: None,
        overrides: Vec::new(),
        layer: Box::new(layer),
    })
}

/// The commands that add `asset` to `project`, with a layer of it at `place` when one is given
/// (none for a font), under a free id: the asset's, else "-2"… Returns them with that
/// layer's id.
pub fn add_asset_commands(
    project: &Project,
    asset: Asset,
    place: Option<Placement>,
) -> (Vec<Command>, Option<LayerId>) {
    let layer = place.and_then(|p| asset_layer_command(project, &[], &asset, p));
    let id = layer.as_ref().and_then(added_layer).cloned();
    let mut commands = vec![Command::AddAsset {
        asset: Box::new(asset),
    }];
    commands.extend(layer);
    (commands, id)
}

/// The command putting a layer of `asset` (already in the project) at `place`, under a free
/// id; `None` for a font.
pub fn place_asset_command(project: &Project, asset: &Asset, place: Placement) -> Option<Command> {
    asset_layer_command(project, &[], asset, place)
}

/// The id of the layer an `AddLayer` command adds.
pub fn added_layer(command: &Command) -> Option<&LayerId> {
    match command {
        Command::AddLayer { layer, .. } => Some(&layer.id),
        _ => None,
    }
}

/// Whether `path` is a subtitle file (`.srt`): it becomes a captions layer, not an asset.
pub fn is_subtitles(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("srt"))
}

/// What one imported file brought into the project.
#[derive(Clone, Debug)]
pub enum Imported {
    /// A media file: its asset, and the layer placed for it (when layers were asked for and
    /// the asset has one).
    Media {
        asset: Asset,
        layer: Option<LayerId>,
    },
    /// A subtitle file: a captions layer with `lines` lines, shown until `end`.
    Subtitles {
        layer: LayerId,
        lines: usize,
        end: Time,
    },
}

/// Files brought into a project in one step.
pub struct Import {
    /// The commands of the step: every file that could be read.
    pub commands: Vec<Command>,
    /// Each file with what it brought in, or why it was left out (nothing of it is in
    /// `commands`).
    pub files: Vec<(PathBuf, Result<Imported>)>,
}

/// Imports `files` into the project at `bundle` as one step: media is copied into the bundle as
/// assets (with a layer each at `place` when `add_layers`), and an `.srt` always becomes a
/// captions layer at `place` with its lines (subtitles are not an asset). Every new asset and
/// layer gets a free id, counting those added earlier in the same step. A file that can't be
/// read is left out whole, with why.
pub fn import_commands(
    project: &Project,
    bundle: &Path,
    files: &[PathBuf],
    place: Placement,
    add_layers: bool,
) -> Import {
    let mut taken: Vec<AssetId> = project.assets.iter().map(|a| a.id.clone()).collect();
    let mut out = Import {
        commands: Vec::new(),
        files: Vec::new(),
    };
    for path in files {
        let result = if is_subtitles(path) {
            subtitles_command(project, &out.commands, path, place).map(|(command, imported)| {
                out.commands.push(command);
                imported
            })
        } else {
            import_file(bundle, path, &taken).map(|asset| {
                taken.push(asset.id.clone());
                let layer = add_layers
                    .then(|| asset_layer_command(project, &out.commands, &asset, place))
                    .flatten();
                let id = layer.as_ref().and_then(added_layer).cloned();
                out.commands.push(Command::AddAsset {
                    asset: Box::new(asset.clone()),
                });
                out.commands.extend(layer);
                Imported::Media { asset, layer: id }
            })
        };
        out.files.push((path.clone(), result));
    }
    out
}

/// The captions layer of an `.srt` file at `place`.
fn subtitles_command(
    project: &Project,
    pending: &[Command],
    path: &Path,
    place: Placement,
) -> Result<(Command, Imported)> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let bytes = std::fs::read(path).map_err(|e| anyhow!("could not read {name}: {e}"))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| anyhow!("{name} is not UTF-8 text (save it as UTF-8 and try again)"))?;
    let id = free_layer_id(project, pending, "subtitles");
    let layer = crate::captions_from_srt(&text, place.format, &id, place.start)
        .map_err(|e| anyhow!("{name} {e:#}"))?;
    let LayerKind::Captions(c) = &layer.kind else {
        unreachable!("subtitles are a captions layer")
    };
    let imported = Imported::Subtitles {
        layer: layer.id.clone(),
        lines: c.cues.len(),
        end: c.end(),
    };
    Ok((
        Command::AddLayer {
            comp: place.comp.clone(),
            index: None,
            overrides: Vec::new(),
            layer: Box::new(layer),
        },
        imported,
    ))
}

/// What a list of files and folders holds: the files given, and the files inside the folders
/// (and their folders), hidden ones left out, in a stable order, at most [`MAX_FOLDER_FILES`].
pub struct FileList {
    pub files: Vec<std::path::PathBuf>,
    folders: Vec<std::path::PathBuf>,
}

/// The most files a folder brings in at once (a home folder chosen by mistake stops there).
pub const MAX_FOLDER_FILES: usize = 500;

impl FileList {
    /// Whether `file` was found in a folder (not named itself): one that is not media is passed
    /// over quietly.
    pub fn from_folder(&self, file: &Path) -> bool {
        self.folders.iter().any(|d| file.starts_with(d))
    }
}

pub fn files_in(paths: &[std::path::PathBuf]) -> FileList {
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<std::path::PathBuf> = read
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                !p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            })
            .collect();
        entries.sort();
        for p in entries {
            if out.len() >= MAX_FOLDER_FILES {
                return;
            }
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push(p);
            }
        }
    }
    let mut list = FileList {
        files: Vec::new(),
        folders: Vec::new(),
    };
    for p in paths {
        if p.is_dir() {
            list.folders.push(p.clone());
            walk(p, &mut list.files);
        } else {
            list.files.push(p.clone());
        }
    }
    list
}

/// Whether a file can be a reference (source material for analysis): an image or video the
/// app reads, decoded small (a picture, or a video's first frame) to be sure. Audio is
/// refused.
pub fn check_reference(path: &Path) -> Result<()> {
    match probe(path)?.kind {
        crate::MediaKind::Image => {
            crate::decode_image(path, Some((64, 64)))?;
        }
        crate::MediaKind::Video => {
            crate::video_frame(path, 0.0, (64, 64))?;
        }
        crate::MediaKind::Audio | crate::MediaKind::Font => {
            anyhow::bail!("a reference must be an image or video")
        }
    }
    Ok(())
}

#[cfg(test)]
mod folder_tests {
    #[test]
    fn a_folder_brings_its_files_and_its_folders_files() {
        let root = std::env::temp_dir().join(format!("motioon-files-in-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("logos/old")).unwrap();
        for f in [
            "logos/a.png",
            "logos/old/b.png",
            "logos/.hidden.png",
            "c.mp3",
        ] {
            std::fs::write(root.join(f), b"x").unwrap();
        }
        let list = super::files_in(&[root.join("logos"), root.join("c.mp3")]);
        assert_eq!(
            list.files,
            vec![
                root.join("logos/a.png"),
                root.join("logos/old/b.png"),
                root.join("c.mp3")
            ]
        );
        assert!(list.from_folder(&root.join("logos/old/b.png")));
        assert!(!list.from_folder(&root.join("c.mp3")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
