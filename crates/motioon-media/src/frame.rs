//! Drawing frames of a project: the one way the export, MCP's pictures, the command line and
//! the editor's stills and players set up a frame and draw it.
//!
//! [`Framing`] is what a frame shows: the format (the one asked for, else the main one), the
//! document with that format's overrides and the brand applied, and the output size (even,
//! for H.264). [`FrameDrawer`] draws framings one after another, keeping its GPU renderer and
//! its compositor (fonts, decoded pictures) between them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use motioon_engine::{Compositor, FrameRenderer, FrameTimings, PixelOrder};
use motioon_model::{Brand, CompId, Composition, Format, FormatId, Project, Time};

use crate::AvMediaSource;

/// What a frame of a project shows and at what size.
#[derive(Clone)]
pub struct Framing {
    /// The document with the format's overrides applied and brand bindings resolved.
    pub project: Project,
    pub format: Format,
    /// The composition drawn (`None`: the main one).
    pub comp: Option<CompId>,
    /// Output size in pixels (even, for H.264).
    pub size: (u32, u32),
    /// Multiplier relative to the format size (from the even width).
    pub scale: f64,
}

impl Framing {
    /// `project` in `format` (the main format when `None`) at `scale` times its size, (0, 4].
    /// Brand bindings read the project's own kit over `brand`, its workspace's. The second
    /// value is the overrides that could not be applied.
    pub fn new(
        project: &Project,
        brand: &Brand,
        format: Option<&FormatId>,
        comp: Option<CompId>,
        scale: f64,
    ) -> Result<(Self, Vec<String>)> {
        if !(scale > 0.0 && scale <= 4.0) {
            bail!("scale must be between 0 and 4");
        }
        let format = pick_format(project, format)?;
        Ok(Self::at(project, brand, format, comp, scale))
    }

    /// `project` in `format` (the main format when `None`), at most `height` pixels high and
    /// never larger than the format itself.
    pub fn fitting(
        project: &Project,
        brand: &Brand,
        format: Option<&FormatId>,
        comp: Option<CompId>,
        height: f64,
    ) -> Result<Self> {
        let format = pick_format(project, format)?;
        let scale = (height / format.height as f64).min(1.0);
        Ok(Self::at(project, brand, format, comp, scale).0)
    }

    fn at(
        project: &Project,
        brand: &Brand,
        format: &Format,
        comp: Option<CompId>,
        scale: f64,
    ) -> (Self, Vec<String>) {
        let format = format.clone();
        let (project, skipped) = project.for_format(&format.id, brand);
        let size = format.output_size(scale);
        let scale = size.0 as f64 / format.width as f64;
        (
            Self {
                project,
                format,
                comp,
                size,
                scale,
            },
            skipped,
        )
    }

    pub fn composition(&self) -> Result<&Composition> {
        self.project
            .composition_or_main(self.comp.as_ref())
            .map_err(anyhow::Error::msg)
    }
}

/// The format by id, else the main one; an error names the formats there are.
fn pick_format<'p>(project: &'p Project, id: Option<&FormatId>) -> Result<&'p Format> {
    match id {
        Some(id) => project.format_or_list(id).map_err(anyhow::Error::msg),
        None => project
            .main_format()
            .ok_or_else(|| anyhow!("the project has no formats")),
    }
}

/// What shows where a frame draws nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    /// The composition's background, on black.
    Opaque,
    /// Nothing: the composition's background is left out and the rest is see-through (an
    /// export that keeps transparency).
    Transparent,
    /// See-through, with the composition's background only where it shows when the
    /// composition is placed in another one (`draw_nested_background`): a component, seen
    /// on whatever it will be put over.
    AsNested,
}

/// Draws frames one after another with one GPU renderer (resized when a frame's size
/// changes) and one compositor.
pub struct FrameDrawer {
    order: PixelOrder,
    renderer: Option<FrameRenderer>,
    compositor: Compositor,
    /// The bundle media is read from, and the source reading it.
    media: Option<(PathBuf, Arc<AvMediaSource>)>,
}

impl FrameDrawer {
    /// A drawer whose pixels come out in `order`. Media is read once [`FrameDrawer::set_root`]
    /// names a project bundle.
    pub fn new(order: PixelOrder) -> Self {
        Self {
            order,
            renderer: None,
            compositor: Compositor::new(),
            media: None,
        }
    }

    /// Pictures, videos and fonts are read from the bundle at `root` from now on. The media
    /// source (and what it decoded) is kept while the bundle stays the same.
    pub fn set_root(&mut self, root: &Path) {
        if self.root() != Some(root) {
            let source = AvMediaSource::new();
            self.compositor.set_media(root, source.clone());
            self.media = Some((root.to_path_buf(), source));
        }
    }

    /// The bundle media is read from, if one was set.
    pub fn root(&self) -> Option<&Path> {
        self.media.as_ref().map(|(root, _)| root.as_path())
    }

    /// The source reading the bundle's media (it says when a picture still being decoded
    /// arrives, so the frame can be drawn again).
    pub fn media(&self) -> Option<&Arc<AvMediaSource>> {
        self.media.as_ref().map(|(_, source)| source)
    }

    /// The compositor frames are built with, for what else is asked of the same document
    /// (layer geometry), so fonts and pictures are loaded once.
    pub fn compositor(&mut self) -> &mut Compositor {
        &mut self.compositor
    }

    /// Draws `frame` at `t` into `out` (its pixels, row by row, in the drawer's order).
    pub fn draw_into(
        &mut self,
        frame: &Framing,
        t: Time,
        backdrop: Backdrop,
        out: &mut Vec<u8>,
    ) -> Result<FrameTimings> {
        let comp = frame.composition()?;
        let size = frame.size;
        let renderer = match &mut self.renderer {
            Some(r) => {
                r.resize(size.0, size.1);
                r
            }
            None => self.renderer.insert(FrameRenderer::new(size.0, size.1)?),
        };
        renderer.set_transparent(backdrop != Backdrop::Opaque);
        self.compositor.set_no_background(match backdrop {
            Backdrop::Opaque => false,
            Backdrop::Transparent => true,
            Backdrop::AsNested => !comp.draw_nested_background,
        });
        let compositor = &mut self.compositor;
        renderer.render(
            self.order,
            |target| {
                compositor.build_scene(target, &frame.project, comp, &frame.format, t, frame.scale)
            },
            out,
        )
    }

    /// Draws `frame` at `t` as a picture (its pixels in the drawer's order: BGRA pixels in an
    /// `RgbaImage` are what GPUI's `RenderImage` takes).
    pub fn draw(
        &mut self,
        frame: &Framing,
        t: Time,
        backdrop: Backdrop,
    ) -> Result<image::RgbaImage> {
        let mut pixels = Vec::new();
        self.draw_into(frame, t, backdrop, &mut pixels)?;
        image::RgbaImage::from_raw(frame.size.0, frame.size.1, pixels)
            .ok_or_else(|| anyhow!("the frame's pixels do not fill its size"))
    }
}
