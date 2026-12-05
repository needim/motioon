//! Evaluates the document at a given time and draws it into a vello scene.
//!
//! Evaluation is deterministic: the same (project, composition, time) always produces the same scene.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::shapes::to_peniko;
use anyhow::{Result, anyhow, bail};
use motioon_model::text_anim::{TextUnits, UnitState, unit_state};
use motioon_model::{
    Asset, AssetId, BlendMode, Color, Composition, Format, HAlign, Layer, LayerId, LayerKind,
    LayoutArea, MediaClip, Project, TextAlign, TextAnimator, TextLayer, TextUnit, Time, VAlign,
};
use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, FontStyle, FontWeight, Layout,
    LayoutContext, LineHeight, PositionedLayoutItem, StyleProperty,
};
use vello::Scene;
use vello::kurbo;
use vello::kurbo::{Affine, Ellipse, Rect, RoundedRect, Stroke, Vec2};
use vello::peniko::{self, Compose, Fill, Mix};

/// Platform layer that provides image and video frames (`motioon-media` on macOS).
/// Returned images must be premultiplied RGBA8; returning the same `ImageData`
/// (the same `Blob`) for the same frame lets the GPU cache be reused.
pub trait MediaSource: Send + Sync {
    fn image(&self, path: &Path, max: (u32, u32)) -> Option<peniko::ImageData>;
    fn video_frame(&self, path: &Path, seconds: f64, max: (u32, u32)) -> Option<peniko::ImageData>;
}

/// The longest side an SVG is drawn at as a picture: the media source draws it no larger, so
/// the compositor asks for it again only up to this size.
pub const MAX_SVG_EDGE: u32 = 8192;

/// Holds the font and text layout contexts; reused across frames.
pub struct Compositor {
    font_cx: FontContext,
    layout_cx: LayoutContext<RunColor>,
    /// Canvas and safe area (left, top, right, bottom) of the format currently being rendered.
    frame: Frame,
    media: Option<Arc<dyn MediaSource>>,
    /// Project package that asset paths are relative to.
    asset_root: PathBuf,
    /// Assets of the project currently being rendered.
    assets: HashMap<AssetId, Asset>,
    /// Project font files already registered with the font collection (by path).
    fonts_loaded: std::collections::HashSet<PathBuf>,
    /// Render scale (project pixel → render pixel) and render size: for effects.
    px_scale: f64,
    canvas_px: (u32, u32),
    /// What failed to draw in the last frame: (layer, path, error). An expression that failed
    /// keeps its keyframed value; a custom shader that does not compile is left out.
    render_errors: Vec<(LayerId, String, String)>,
    /// Working out boxes only (`layer_geometry`): a video's size is enough, its frame is not
    /// read. Reading it made each moment a layout check samples decode a frame of every
    /// video, a seek into a long one each time.
    sizes_only: bool,
    /// Inside a pass-through precomp: its box (where it is drawn, in render pixels), which
    /// each of its layers is clipped to on its own, blending with what is under the precomp.
    pass_clip: Option<crate::shapes::PassArea>,
    /// The next precomp drawn passes its layers through (set by `draw_layers` just before).
    passing: bool,
    /// Custom shaders: name → (file modification time, compiled source or error).
    shaders: HashMap<String, (Option<std::time::SystemTime>, ShaderResult)>,
    /// The composition's background is left out (an export with transparency).
    no_background: bool,
    /// The effect jobs of the frame being built: the target's, held only during `build_scene`.
    effect_jobs: crate::effects::EffectJobs,
}

type ShaderResult = Result<(u64, Arc<crate::custom_shader::BuiltShader>), String>;

#[derive(Clone, Copy, Debug)]
struct Frame {
    canvas: (f64, f64, f64, f64),
    safe: (f64, f64, f64, f64),
}

impl Frame {
    fn of(format: &Format) -> Self {
        Frame {
            canvas: (0.0, 0.0, format.width as f64, format.height as f64),
            safe: format.safe_rect(),
        }
    }
}

impl Default for Compositor {
    fn default() -> Self {
        Self::new()
    }
}

/// `comp` as it is drawn at `t` on a canvas of `frame` (width, height): its expressions
/// evaluated, then its layers' transitions applied over them. What every reader of a moment's
/// values goes through, so they read what is drawn.
pub fn at_moment<'c>(
    comp: &'c Composition,
    t: Time,
    frame: (f64, f64),
) -> (Cow<'c, Composition>, Vec<motioon_script::ExprError>) {
    let (comp, errors) = motioon_script::evaluate_expressions(comp, t);
    let comp = motioon_model::transition::apply(
        comp,
        t,
        motioon_model::value::Vec2::new(frame.0, frame.1),
    );
    (comp, errors)
}

/// The resolved content of a layer at a given moment./// The resolved content of a layer at a given moment.
enum Content {
    None,
    Shape(Box<crate::shapes::ShapeDraw>),
    Text {
        layout: Box<Layout<RunColor>>,
        /// Fill brushes, bottom to top (gradients are relative to the content box), each with
        /// its blend.
        fills: crate::shapes::Fills,
        /// Outline (text stroke or the captions' outline).
        stroke: Option<Box<TextStrokeDraw>>,
        /// If there are per-character / word / line animations.
        anim: Option<Box<TextAnim>>,
        /// Width of the content box (or of the layout if there is none).
        width: Option<f64>,
        /// Per-word appearance (captions) and glyph outline.
        deco: Option<Box<TextDeco>>,
        /// The line under or through the text.
        rule: motioon_model::TextDecoration,
        /// The text bent along an arc or laid along a path; its content box is then the
        /// placed text's.
        bend: Option<Box<TextBend>>,
    },
    /// The contained composition (with its speed and loop) and the content box (the
    /// format's canvas).
    Precomp(Box<motioon_model::PrecompLayer>, Vec2),
    /// Live particles (in layer coordinates, emitter center at the origin).
    Particles(Vec<motioon_model::Particle>, motioon_model::ParticleShape),
    /// Image or video frame; `size` is the asset's natural size (the image may have been read smaller).
    Picture {
        size: Vec2,
        image: Option<peniko::ImageData>,
        /// The image file (not a video's): read again smaller where it is drawn much smaller.
        source: Option<PathBuf>,
    },
}

struct TextDeco {
    looks: Vec<(std::ops::Range<usize>, motioon_model::WordLook)>,
}

/// A text outline ready to draw.
struct TextStrokeDraw {
    brushes: crate::shapes::Fills,
    width: f64,
    align: motioon_model::StrokeAlign,
    join: kurbo::Join,
}

struct TextAnim {
    animators: Vec<TextAnimator>,
    local: Time,
    units: TextUnits,
}

/// Which character and word each byte of the text belongs to (spaces are not counted).
fn combine(a: UnitState, b: UnitState) -> UnitState {
    a.combine(b)
}

impl Content {
    /// Size of the content in local coordinates (the anchor point is computed from it).
    fn size(&self) -> Vec2 {
        match self {
            Content::None | Content::Particles(..) => Vec2::ZERO,
            Content::Precomp(_, size) => *size,
            Content::Picture { size, .. } => *size,
            Content::Shape(s) => s.size,
            Content::Text { bend: Some(b), .. } => b.size,
            Content::Text { layout, width, .. } => straight_text_size(layout, *width),
        }
    }
}

/// The box of a text laid out straight: its fixed width (a text box) or the width of its
/// longest line, and the height of its lines.
fn straight_text_size(layout: &Layout<RunColor>, max_width: Option<f64>) -> Vec2 {
    Vec2::new(
        max_width.unwrap_or(layout.width() as f64),
        layout.height() as f64,
    )
}

impl Content {
    /// For paths, the offset from local coordinates to the content box.
    fn origin(&self) -> Vec2 {
        match self {
            Content::Shape(s) => s.origin,
            Content::Text { bend: Some(b), .. } => b.path_origin(),
            _ => Vec2::ZERO,
        }
    }
}

struct Resolved {
    world: Affine,
    content: Content,
}

/// The fonts of the system, found once for the process: finding them takes a fifth of a
/// second, and each compositor (the editor's, a player's, the stills' threads) would look
/// again. A copy shares what was found; fonts a compositor registers stay its own.
fn system_fonts() -> parley::fontique::Collection {
    static FONTS: std::sync::OnceLock<std::sync::Mutex<parley::fontique::Collection>> =
        std::sync::OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        std::sync::Mutex::new(parley::fontique::Collection::new(Default::default()))
    });
    fonts.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Finds the system's fonts now, so the first compositor made later does not wait for them
/// (call it on a thread of its own when a window opens).
pub fn find_system_fonts() {
    drop(system_fonts());
}

impl Compositor {
    pub fn new() -> Self {
        Self {
            font_cx: FontContext {
                collection: system_fonts(),
                source_cache: Default::default(),
            },
            layout_cx: LayoutContext::new(),
            frame: Frame {
                canvas: (0.0, 0.0, 1080.0, 1920.0),
                safe: (0.0, 0.0, 1080.0, 1920.0),
            },
            media: None,
            asset_root: PathBuf::new(),
            assets: HashMap::new(),
            fonts_loaded: Default::default(),
            px_scale: 1.0,
            canvas_px: (1, 1),
            render_errors: Vec::new(),
            sizes_only: false,
            pass_clip: None,
            passing: false,
            shaders: HashMap::new(),
            no_background: false,
            effect_jobs: Default::default(),
        }
    }

    /// Leaves the composition's background out, so only its layers are drawn (an export with
    /// transparency).
    pub fn set_no_background(&mut self, on: bool) {
        self.no_background = on;
    }

    /// Sets the media source and project package for image and video layers.
    /// If not set, these layers are drawn as gray placeholders.
    pub fn set_media(&mut self, asset_root: impl Into<PathBuf>, source: Arc<dyn MediaSource>) {
        self.asset_root = asset_root.into();
        self.media = Some(source);
    }

    /// Where each character of a text layer sits, for selecting text on the canvas: the byte
    /// range in `text.text` and its box in the layer's own coordinates (the content box;
    /// `LayerGeometry::world` takes it to the composition). In reading order; line breaks and
    /// characters that draw nothing have no box. Text animations are not applied.
    pub fn text_char_boxes(
        &mut self,
        text: &TextLayer,
        local: Time,
    ) -> Vec<(std::ops::Range<usize>, Rect)> {
        let layout = self.layout_text(text, local, 0.0);
        let curve = TextBend::of(&layout, text, local);
        let mut out = Vec::new();
        for line in layout.lines() {
            let m = line.metrics();
            let (top, bottom) = (m.block_min_coord as f64, m.block_max_coord as f64);
            let mut cursor = RunCursor::default();
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };
                let mut x = glyph_run.offset() as f64;
                for cluster in cursor.clusters(&glyph_run) {
                    let w = cluster.advance() as f64;
                    if w > 0.0 {
                        let mut rect = Rect::new(x, top, x + w, bottom);
                        // Bent text: the box around the bent character.
                        if let Some(c) = &curve {
                            rect = c
                                .place(x + w / 2.0, m.baseline as f64)
                                .transform_rect_bbox(rect);
                        }
                        out.push((cluster.text_range(), rect));
                    }
                    x += w;
                }
            }
        }
        out
    }

    /// Where the characters in `range` are, to highlight them: on each line, one band from
    /// the first selected character to the last, as tall as the line, in the layer's
    /// coordinates. On a bent text (an arc, a path) the band follows the line round, so it
    /// reads as one shape, as the straight one does.
    pub fn text_selection_shapes(
        &mut self,
        text: &TextLayer,
        local: Time,
        range: std::ops::Range<usize>,
    ) -> Vec<kurbo::BezPath> {
        let layout = self.layout_text(text, local, 0.0);
        let curve = TextBend::of(&layout, text, local);
        let mut out = Vec::new();
        for line in layout.lines() {
            let m = line.metrics();
            let (top, bottom, baseline) = (
                m.block_min_coord as f64,
                m.block_max_coord as f64,
                m.baseline as f64,
            );
            // The span of the selected characters on this line.
            let mut span: Option<(f64, f64)> = None;
            let mut cursor = RunCursor::default();
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };
                let mut x = glyph_run.offset() as f64;
                for cluster in cursor.clusters(&glyph_run) {
                    let w = cluster.advance() as f64;
                    let r = cluster.text_range();
                    if w > 0.0 && r.start >= range.start && r.end <= range.end {
                        span = Some(span.map_or((x, x + w), |(a, b)| (a.min(x), b.max(x + w))));
                    }
                    x += w;
                }
            }
            let Some((x0, x1)) = span else {
                continue;
            };
            let mut band = kurbo::BezPath::new();
            match &curve {
                None => band = kurbo::Shape::to_path(&Rect::new(x0, top, x1, bottom), 0.1),
                Some(c) => {
                    // Both edges sampled every couple of pixels along the line: the top one
                    // forwards, the bottom one back.
                    let steps = ((x1 - x0) / 2.0).ceil().clamp(1.0, 2048.0) as usize;
                    let at = |k: usize, y: f64| {
                        let x = x0 + (x1 - x0) * k as f64 / steps as f64;
                        c.place(x, baseline) * kurbo::Point::new(x, y)
                    };
                    band.move_to(at(0, top));
                    for k in 1..=steps {
                        band.line_to(at(k, top));
                    }
                    for k in (0..=steps).rev() {
                        band.line_to(at(k, bottom));
                    }
                    band.close_path();
                }
            }
            out.push(band);
        }
        out
    }

    /// The font families text can use: the project's own font files and the ones installed
    /// on this Mac, by name, sorted. (The system's hidden families, whose names start with a
    /// dot, are left out.)
    pub fn font_families(&mut self, project: &Project) -> Vec<String> {
        self.load_fonts(project);
        let mut names: Vec<String> = self
            .font_cx
            .collection
            .family_names()
            .filter(|name| !name.starts_with('.'))
            .map(str::to_string)
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        names.dedup();
        names
    }

    /// The weights a family has, in hundreds (100..900): each file's weight, or every
    /// hundred in the range of a variable font. Empty if the family is not known.
    pub fn font_weights(&mut self, project: &Project, family: &str) -> Vec<u16> {
        self.load_fonts(project);
        let Some(info) = self.font_cx.collection.family_by_name(family) else {
            return Vec::new();
        };
        let mut weights: Vec<u16> = Vec::new();
        for font in info.fonts() {
            match font
                .axes()
                .iter()
                .find(|axis| axis.tag.to_be_bytes() == *b"wght")
            {
                Some(axis) => weights.extend(
                    (1..=9u16)
                        .map(|w| w * 100)
                        .filter(|w| axis.min <= *w as f32 && *w as f32 <= axis.max),
                ),
                None => weights
                    .push(((font.weight().value() / 100.0).round() as u16 * 100).clamp(100, 900)),
            }
        }
        weights.sort_unstable();
        weights.dedup();
        weights
    }

    /// The cursor bar itself, to draw it: on a bent text (an arc, a path) turned with the
    /// line where it stands, not the box around it.
    pub fn text_caret_shape(
        &mut self,
        text: &TextLayer,
        local: Time,
        offset: usize,
        width: f64,
    ) -> kurbo::BezPath {
        use kurbo::Shape;
        let layout = self.layout_text(text, local, 0.0);
        let cursor = parley::Cursor::from_byte_index(&layout, offset, parley::Affinity::Downstream);
        let b = cursor.geometry(&layout, width as f32);
        let rect = Rect::new(b.x0 - width / 2.0, b.y0, b.x1 - width / 2.0, b.y1);
        match TextBend::of(&layout, text, local) {
            Some(c) => c.placing(&layout, rect) * rect.to_path(0.1),
            None => rect.to_path(0.1),
        }
    }

    /// Where the text cursor is drawn for a position in `text.text`: a bar `width` wide, as
    /// tall as its line, in the layer's own coordinates. Unlike the character boxes it has
    /// an answer everywhere: at the start of a line, on an empty line, after the last
    /// line break.
    pub fn text_caret(&mut self, text: &TextLayer, local: Time, offset: usize, width: f64) -> Rect {
        let layout = self.layout_text(text, local, 0.0);
        let cursor = parley::Cursor::from_byte_index(&layout, offset, parley::Affinity::Downstream);
        let b = cursor.geometry(&layout, width as f32);
        let rect = Rect::new(b.x0 - width / 2.0, b.y0, b.x1 - width / 2.0, b.y1);
        match TextBend::of(&layout, text, local) {
            // Bent text: the box around the bent bar.
            Some(c) => c.place_rect(&layout, rect),
            None => rect,
        }
    }

    /// Sets the project bundle alone: fonts are loaded from it, images and videos stay
    /// placeholders. For rendering without a media source (tests, text-only tools).
    pub fn set_asset_root(&mut self, asset_root: impl Into<PathBuf>) {
        self.asset_root = asset_root.into();
    }

    /// How many of the project's font files are registered (after a frame was built).
    pub fn loaded_fonts(&self) -> usize {
        self.fonts_loaded.len()
    }

    /// Registers the project's font files (`AssetKind::Font`) so their families can be used
    /// like installed fonts. Each file is read once; registered fonts stay for the
    /// compositor's lifetime (a removed font keeps working until restart, harmlessly).
    fn load_fonts(&mut self, project: &Project) {
        if self.asset_root.as_os_str().is_empty() {
            return;
        }
        for a in &project.assets {
            if a.kind != motioon_model::AssetKind::Font || !a.path_is_safe() {
                continue;
            }
            let path = self.asset_root.join(&a.path);
            if self.fonts_loaded.contains(&path) {
                continue;
            }
            // A missing file is retried on the next frame (it may still be downloading).
            if let Ok(bytes) = std::fs::read(&path) {
                self.font_cx
                    .collection
                    .register_fonts(parley::fontique::Blob::new(Arc::new(bytes)), None);
                self.fonts_loaded.insert(path);
            }
        }
    }

    fn load_assets(&mut self, project: &Project) {
        self.load_fonts(project);
        if self.assets.len() != project.assets.len()
            || project
                .assets
                .iter()
                .any(|a| self.assets.get(&a.id) != Some(a))
        {
            self.assets = project
                .assets
                .iter()
                .map(|a| (a.id.clone(), a.clone()))
                .collect();
        }
    }

    /// World transform and content size of each layer at time `t` (in composition
    /// coordinates). Used in the editor for hit testing and drawing the selection.
    pub fn layer_geometry(
        &mut self,
        project: &Project,
        comp: &Composition,
        format: &Format,
        t: Time,
    ) -> Result<Vec<LayerGeometry>> {
        self.frame = Frame::of(format);
        self.load_assets(project);
        self.render_errors.clear();
        let comp = &*self.evaluate_expressions(comp, t);
        let index: HashMap<&LayerId, &Layer> = comp.layers.iter().map(|l| (&l.id, l)).collect();
        let mut cache: HashMap<LayerId, Resolved> = HashMap::new();
        let mut out = Vec::with_capacity(comp.layers.len());
        self.sizes_only = true;
        let resolved = comp
            .layers
            .iter()
            .try_for_each(|layer| self.resolve(layer, t, &index, &mut cache, 0));
        self.sizes_only = false;
        resolved?;
        for layer in &comp.layers {
            let r = &cache[&layer.id];
            let anchor = layer.transform.anchor.sample(t - layer.start);
            out.push(LayerGeometry {
                id: layer.id.clone(),
                world: r.world,
                size: r.content.size(),
                origin: r.content.origin(),
                anchor: Vec2::new(anchor.x, anchor.y),
                active: layer.is_active(t, comp.duration),
                opacity: layer.opacity.sample(t - layer.start).clamp(0., 1.),
                has_content: !matches!(r.content, Content::None),
                ink: match &r.content {
                    Content::Text { bend: Some(b), .. } => b.ink,
                    _ => None,
                },
            });
        }
        Ok(out)
    }

    /// Draws composition `comp` at time `t` into `target`, its layers with effects queued as
    /// the target's effect jobs.
    /// `scale`: pixel size of the render target / format size (may be < 1 in the preview).
    pub fn build_scene(
        &mut self,
        target: &mut crate::FrameTarget,
        project: &Project,
        comp: &Composition,
        format: &Format,
        t: Time,
        scale: f64,
    ) -> Result<()> {
        self.frame = Frame::of(format);
        self.load_assets(project);
        self.px_scale = scale;
        let canvas = (target.width, target.height);
        self.canvas_px = canvas;
        self.render_errors.clear();
        let root = Affine::scale(scale);
        let full = Rect::new(0.0, 0.0, canvas.0 as f64, canvas.1 as f64);
        if !self.no_background {
            self.draw_background(
                target.scene,
                comp,
                (f64::from(format.width), f64::from(format.height)),
                t,
                root,
            );
        }
        // The layers queue effect jobs deep in their recursion (precomps): into the target's
        // list, held here for the length of the drawing, failed or not.
        std::mem::swap(&mut self.effect_jobs, target.effects);
        let drawn = self.draw_layers(target.scene, project, comp, t, root, &full, 0);
        std::mem::swap(&mut self.effect_jobs, target.effects);
        drawn
    }

    /// The composition's background: fill, image / video (fill or fit; with optional
    /// blur fill when fitting) and dim. Fills the canvas by itself in every format.
    fn draw_background(
        &mut self,
        scene: &mut Scene,
        comp: &Composition,
        (fw, fh): (f64, f64),
        t: Time,
        root: Affine,
    ) {
        let bg = &comp.background;
        let canvas = Rect::new(0.0, 0.0, fw, fh);
        // Base: a representative color (the first gradient stop) covers the whole target.
        let base = if bg.fill.visible {
            bg.color_at(t)
        } else {
            Color::BLACK
        };
        scene.fill(Fill::NonZero, root, to_peniko(base), None, &canvas);
        if bg.fill.visible
            && !matches!(bg.fill.kind, motioon_model::PaintKind::Solid { .. })
            && let Some((brush, bx)) = crate::shapes::brush(&bg.fill, Vec2::new(fw, fh), t)
        {
            scene.fill(Fill::NonZero, root, &brush, bx, &canvas);
        }
        let Some(m) = &bg.media else {
            return;
        };
        let Some(asset) = self.assets.get(&m.asset).cloned() else {
            return;
        };
        let video = (asset.kind == motioon_model::AssetKind::Video).then(|| m.clip());
        let size = Vec2::new(asset.width.max(1) as f64, asset.height.max(1) as f64);
        let (cover, contain) = (
            (fw / size.x).max(fh / size.y),
            (fw / size.x).min(fh / size.y),
        );
        let place = |k: f64| {
            root * Affine::translate(((fw - size.x * k) / 2.0, (fh - size.y * k) / 2.0))
                * Affine::scale(k)
        };
        let draw = |scene: &mut Scene, img: &peniko::ImageData, xf: Affine| {
            let sx = size.x / img.width.max(1) as f64;
            let sy = size.y / img.height.max(1) as f64;
            scene.push_clip_layer(Fill::NonZero, root, &canvas);
            scene.draw_image(
                &peniko::ImageBrush::new(img.clone()),
                xf * Affine::scale_non_uniform(sx, sy),
            );
            scene.pop_layer();
        };
        let contain_fit = m.fit == motioon_model::Fit::Contain;
        if contain_fit && m.blur_fill {
            // A frame read very small and scaled up gives a soft blur.
            if let Some(img) = self.picture_image(&asset, video.map(|v| (v, t)), Some((40, 40))) {
                draw(scene, &img, place(cover * 1.08));
                scene.fill(
                    Fill::NonZero,
                    root,
                    peniko::Color::from_rgba8(0, 0, 0, 40),
                    None,
                    &canvas,
                );
            }
        }
        if let Some(img) = self.picture_image(&asset, video.map(|v| (v, t)), None) {
            draw(
                scene,
                &img,
                place(if contain_fit { contain } else { cover }),
            );
        }
        let dim = m.dim.sample(t).clamp(0.0, 1.0);
        if dim > 0.0 {
            scene.fill(
                Fill::NonZero,
                root,
                peniko::Color::new([0.0, 0.0, 0.0, dim as f32]),
                None,
                &canvas,
            );
        }
    }

    /// Draws the layers of a composition with the `root` transform; calls itself for precomps.
    #[allow(clippy::too_many_arguments)]
    fn draw_layers(
        &mut self,
        scene: &mut Scene,
        project: &Project,
        comp: &Composition,
        t: Time,
        root: Affine,
        full: &Rect,
        depth: usize,
    ) -> Result<()> {
        if depth > motioon_model::MAX_PRECOMP_DEPTH {
            bail!(
                "precomps are nested too deeply or form a cycle ('{}')",
                comp.id
            );
        }
        let comp = &*self.evaluate_expressions(comp, t);
        let index: HashMap<&LayerId, &Layer> = comp.layers.iter().map(|l| (&l.id, l)).collect();
        let mut cache: HashMap<LayerId, Resolved> = HashMap::new();

        let siblings = motioon_model::mask::sibling_masks(comp);
        for (i, layer) in comp.layers.iter().enumerate() {
            // A mask is not drawn itself, only into the layers it masks.
            if layer.mask.is_some() || !layer.is_active(t, comp.duration) {
                continue;
            }
            let local = t - layer.start;
            let opacity = layer.opacity.sample(local).clamp(0.0, 1.0);
            if opacity <= 0.0 {
                continue;
            }
            self.resolve(layer, t, &index, &mut cache, 0)?;
            if matches!(cache[&layer.id].content, Content::None) {
                continue;
            }
            // Its masks and those of its parents, innermost first; a hidden mask, or one
            // outside its time, masks nothing.
            let masks: Vec<&Layer> = motioon_model::mask::masks_of(comp, &siblings, i)
                .into_iter()
                .map(|m| &comp.layers[m])
                .filter(|m| motioon_model::mask::mask_on(m, t, comp.duration))
                .collect();
            for m in &masks {
                self.resolve(m, t, &index, &mut cache, 0)?;
            }

            // A pass-through precomp has no picture of its own: its layers are drawn straight
            // onto what is under it. Its opacity, effects or a mask need a picture, so then it
            // is drawn whole, as Normal.
            let passes = layer.blend.is_pass_through()
                && masks.is_empty()
                && opacity >= 1.0
                && layer.motion_blur.is_none()
                && matches!(cache[&layer.id].content, Content::Precomp(..))
                && self.gpu_effects(layer, local, None).is_empty();
            // Each masked layer is masked on its own: its blend mode still meets what is below.
            // In a pass-through precomp each layer is clipped to its box: a layer that blends
            // nothing inside it by the box's clip alone (much cheaper than a group as large
            // as the box). One whose fills or strokes blend can't be inside a clip (vello
            // #1198): wholly inside the box it needs no clip and is drawn as it is, so its
            // blends meet what is under the precomp; past the box it is a group of its own,
            // its blends then mixing only within it.
            let needs_group =
                !masks.is_empty() || opacity < 1.0 || layer.blend != BlendMode::Normal;
            let blends = self.pass_clip.is_some() && !needs_group && blends_inside(project, layer);
            let inside = blends
                && self.pass_clip.as_ref().is_some_and(|pass| {
                    let r = &cache[&layer.id];
                    let area = self.moment_area(layer, &r.content, root * r.world, local);
                    [
                        (area.x0, area.y0),
                        (area.x1, area.y0),
                        (area.x1, area.y1),
                        (area.x0, area.y1),
                    ]
                    .into_iter()
                    .all(|(x, y)| pass.contains(kurbo::Point::new(x, y)))
                });
            // Past the box, a shape or a text (no effects, no motion blur) is drawn paint by
            // paint, each clipped to the box on its own: its blends still meet what is under
            // the precomp. Anything else blending past the box is a group of its own.
            let by_paint = blends
                && !inside
                && matches!(
                    cache[&layer.id].content,
                    Content::Shape(_) | Content::Text { .. }
                )
                && layer.motion_blur.is_none()
                && self.gpu_effects(layer, local, None).is_empty();
            let isolated = !passes && (needs_group || (blends && !inside && !by_paint));
            let clipped = !passes && !isolated && !inside && !by_paint && self.pass_clip.is_some();
            let _pass = by_paint.then(|| crate::shapes::PassClip::set(self.pass_clip.clone()));
            let area = self
                .pass_clip
                .clone()
                .unwrap_or(crate::shapes::PassArea::Box(Affine::IDENTITY, *full));
            // A wipe shows only the part of the frame its edge has crossed.
            let (cl, ct, cr, cb) = self.frame.canvas;
            let wipe = motioon_model::transition::wipe_clip(
                layer,
                t,
                comp.duration,
                motioon_model::value::Vec2::new(cr - cl, cb - ct),
            );
            if let Some([x0, y0, x1, y1]) = wipe {
                scene.push_clip_layer(
                    Fill::NonZero,
                    root,
                    &Rect::new(cl + x0, ct + y0, cl + x1.max(x0), ct + y1.max(y0)),
                );
            }
            if isolated {
                area.push_layer(scene, to_blend(layer.blend), opacity as f32);
            } else if clipped {
                area.push_clip(scene);
            }
            self.passing = passes;
            // Vector masks clip what is drawn after them; the others are applied on top.
            let mut clips = 0;
            let mut outlined = Vec::new();
            for m in &masks {
                if m.mask != Some(motioon_model::MaskKind::Vector) {
                    continue;
                }
                let r = &cache[&m.id];
                let xf = root * r.world;
                let clipped = match &r.content {
                    Content::Shape(s) => {
                        let (rule, path) = s.outline();
                        scene.push_clip_layer(rule, xf, path);
                        true
                    }
                    Content::Picture { size, .. } | Content::Precomp(_, size) => {
                        scene.push_clip_layer(
                            Fill::NonZero,
                            xf,
                            &Rect::new(0.0, 0.0, size.x, size.y),
                        );
                        true
                    }
                    _ => false,
                };
                if clipped {
                    clips += 1;
                    outlined.push(m.id.clone());
                }
            }
            if !self.draw_motion_blurred(scene, project, layer, t, &index, root, full, depth)? {
                let resolved = &cache[&layer.id];
                let world = root * resolved.world;
                self.draw_layer_pixels(
                    scene,
                    project,
                    layer,
                    &resolved.content,
                    world,
                    local,
                    full,
                    depth,
                )?;
            }
            for _ in 0..clips {
                scene.pop_layer();
            }
            for m in &masks {
                if outlined.contains(&m.id) {
                    continue;
                }
                let r = &cache[&m.id];
                let mlocal = t - m.start;
                let strength = m.opacity.sample(mlocal).clamp(0.0, 1.0) as f32;
                match m.mask {
                    Some(motioon_model::MaskKind::Luminance) => scene.push_luminance_mask_layer(
                        Fill::NonZero,
                        strength,
                        Affine::IDENTITY,
                        full,
                    ),
                    // A vector mask without an outline (text, particles) uses its shape at
                    // full strength.
                    kind => scene.push_layer(
                        Fill::NonZero,
                        peniko::BlendMode::new(Mix::Normal, Compose::DestIn),
                        if kind == Some(motioon_model::MaskKind::Vector) {
                            1.0
                        } else {
                            strength
                        },
                        Affine::IDENTITY,
                        full,
                    ),
                }
                self.draw_layer_pixels(
                    scene,
                    project,
                    m,
                    &r.content,
                    root * r.world,
                    mlocal,
                    full,
                    depth,
                )?;
                scene.pop_layer();
            }
            if isolated || clipped {
                scene.pop_layer();
            }
            if wipe.is_some() {
                scene.pop_layer();
            }
        }
        Ok(())
    }

    /// A layer with motion blur that moves while the shutter is open: drawn at `samples`
    /// moments across the shutter (centered on `t`) and averaged, each added at 1/n strength
    /// into a group of its own. `false` (nothing drawn) when it has no motion blur or does not
    /// move, so it is drawn once as usual. Only movement smears (its place, size and turn);
    /// a change of its content in that time is taken at each moment as it is.
    #[allow(clippy::too_many_arguments)]
    fn draw_motion_blurred(
        &mut self,
        scene: &mut Scene,
        project: &Project,
        layer: &Layer,
        t: Time,
        index: &HashMap<&LayerId, &Layer>,
        root: Affine,
        full: &Rect,
        depth: usize,
    ) -> Result<bool> {
        let Some(mb) = layer.motion_blur.filter(|m| m.angle > 0.0) else {
            return Ok(false);
        };
        let n = mb.samples.clamp(2, 32);
        let half = mb.shutter() / 2.0;
        let mut moments = Vec::with_capacity(n as usize);
        for k in 0..n {
            let at = t + Time::from_secs_f64(-half + 2.0 * half * k as f64 / (n - 1) as f64);
            let mut cache = HashMap::new();
            self.resolve(layer, at, index, &mut cache, 0)?;
            let r = cache.remove(&layer.id).expect("just resolved");
            moments.push((at, r));
        }
        let still = moments.windows(2).all(|w| w[0].1.world == w[1].1.world);
        if still {
            return Ok(false);
        }
        // The groups cover only where the layer is during the shutter: groups over the whole
        // frame cost every tile of it, n times per layer.
        let around = moments
            .iter()
            .map(|(at, r)| self.moment_area(layer, &r.content, root * r.world, *at - layer.start))
            .reduce(|a, b| a.union(b))
            .unwrap_or(*full)
            .intersect(*full);
        // A layer with effects (a shadow, a glow): the effects are run once, at `t`, and that
        // picture is moved to each moment, instead of running them n times a frame.
        let mut once = None;
        if !self.gpu_effects(layer, t - layer.start, None).is_empty() {
            let mut cache = HashMap::new();
            self.resolve(layer, t, index, &mut cache, 0)?;
            let r = cache.remove(&layer.id).expect("just resolved");
            let world = root * r.world;
            if world.determinant().abs() > 1e-9 {
                match self.effect_placeholder(
                    project,
                    layer,
                    &r.content,
                    world,
                    t - layer.start,
                    full,
                    depth,
                )? {
                    Some((image, place)) => once = Some((image, place, world.inverse())),
                    None => return Ok(true),
                }
            }
        }
        scene.push_layer(
            Fill::NonZero,
            peniko::BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &around,
        );
        let add = peniko::BlendMode::new(Mix::Normal, Compose::Plus);
        for (at, r) in moments {
            scene.push_layer(
                Fill::NonZero,
                add,
                1.0 / n as f32,
                Affine::IDENTITY,
                &around,
            );
            match &once {
                Some((image, place, from)) => {
                    scene.draw_image(
                        &peniko::ImageBrush::new(image.clone()),
                        root * r.world * *from * *place,
                    );
                }
                None => self.draw_layer_pixels(
                    scene,
                    project,
                    layer,
                    &r.content,
                    root * r.world,
                    at - layer.start,
                    full,
                    depth,
                )?,
            }
            scene.pop_layer();
        }
        scene.pop_layer();
        Ok(true)
    }

    /// Where a layer draws at one moment, in render pixels: its content box with the margin of
    /// its effects, its stroke and overflowing text. The whole frame for particles.
    fn moment_area(&self, layer: &Layer, content: &Content, world: Affine, local: Time) -> Rect {
        let canvas = Rect::new(0.0, 0.0, self.canvas_px.0 as f64, self.canvas_px.1 as f64);
        let size = content.size();
        if matches!(content, Content::Particles(..) | Content::None)
            || size.x <= 0.0
            || size.y <= 0.0
        {
            return canvas;
        }
        // Bleed is in canvas units; on the layer it grows and shrinks with the layer.
        let on_layer = world.determinant().abs().sqrt() / self.px_scale.max(1e-9);
        let bleed: f64 = layer
            .effects
            .iter()
            .filter(|e| e.active_at(local))
            .map(|e| match e.space {
                motioon_model::EffectSpace::Layer => e.kind.bleed(local) * on_layer,
                motioon_model::EffectSpace::Canvas => e.kind.bleed(local),
            })
            .sum::<f64>()
            * self.px_scale;
        let r = world.transform_rect_bbox(Rect::new(0.0, 0.0, size.x, size.y));
        // Margin for stroke, text overflow and animated scale.
        let pad = bleed + 8.0 + r.width().max(r.height()) * 0.06;
        r.inflate(pad, pad)
    }

    /// Draws a layer's content, or for a layer with effects a placeholder that `FrameRenderer`
    /// replaces with the processed result before rendering (only the area the layer covers,
    /// plus the effect's overflow margin, is processed).
    #[allow(clippy::too_many_arguments)]
    fn draw_layer_pixels(
        &mut self,
        scene: &mut Scene,
        project: &Project,
        layer: &Layer,
        content: &Content,
        world: Affine,
        local: Time,
        full: &Rect,
        depth: usize,
    ) -> Result<()> {
        if self.gpu_effects(layer, local, None).is_empty() {
            return self.draw_resolved(scene, project, content, world, local, full, depth);
        }
        if let Some((image, place)) =
            self.effect_placeholder(project, layer, content, world, local, full, depth)?
        {
            scene.draw_image(&peniko::ImageBrush::new(image), place);
        }
        Ok(())
    }

    /// Queues a layer's effects to run on its pixels and returns the placeholder image the
    /// result replaces, with where it goes. `None` when the layer is out of the frame.
    #[allow(clippy::too_many_arguments)]
    fn effect_placeholder(
        &mut self,
        project: &Project,
        layer: &Layer,
        content: &Content,
        world: Affine,
        local: Time,
        full: &Rect,
        depth: usize,
    ) -> Result<Option<(peniko::ImageData, Affine)>> {
        let Some((x0, y0, w, h)) = self.effect_area(layer, content, world, local) else {
            return Ok(None);
        };
        let place = LayerPlace {
            world,
            origin: (x0, y0),
            size: content.size(),
        };
        let effects = self.gpu_effects(layer, local, Some(&place));
        let mut sub = Scene::new();
        let shift = Affine::translate((-x0, -y0));
        self.draw_resolved(
            &mut sub,
            project,
            content,
            shift * world,
            local,
            full,
            depth,
        )?;
        let image = self.effect_jobs.placeholder(w, h);
        self.effect_jobs.push(crate::effects::EffectJob {
            scene: sub,
            effects,
            image: image.clone(),
        });
        Ok(Some((image, Affine::translate((x0, y0)))))
    }

    /// What failed in the last draw/geometry pass: (layer, path, error): expressions and
    /// custom shaders that do not compile.
    pub fn render_errors(&self) -> &[(LayerId, String, String)] {
        &self.render_errors
    }

    /// The composition with its expressions evaluated at `t` ([`motioon_script::evaluate_expressions`])
    /// and its layers' transitions applied; a failing expression keeps its keyframed/static
    /// value and is recorded.
    fn evaluate_expressions<'c>(
        &mut self,
        comp: &'c Composition,
        t: Time,
    ) -> std::borrow::Cow<'c, Composition> {
        let (l, top, r, b) = self.frame.canvas;
        let (comp, errors) = at_moment(comp, t, (r - l, b - top));
        self.render_errors
            .extend(errors.into_iter().map(|e| (e.layer, e.path, e.message)));
        comp
    }

    /// Draws the resolved content (the child layers for a precomp).
    #[allow(clippy::too_many_arguments)]
    fn draw_resolved(
        &mut self,
        scene: &mut Scene,
        project: &Project,
        content: &Content,
        world: Affine,
        local: Time,
        full: &Rect,
        depth: usize,
    ) -> Result<()> {
        match content {
            Content::Precomp(id, size) => {
                if let Some(child) = project.composition(&id.comp) {
                    // Inside, time runs at the precomp's speed and loops if it does.
                    let local = id.inner_time(local, child.duration);
                    let bounds = Rect::new(0.0, 0.0, size.x, size.y);
                    let passing = std::mem::take(&mut self.passing);
                    // Passing through, each layer inside is clipped to this box on its own (a
                    // precomp passing through inside another to where the two boxes meet).
                    // Otherwise the content is clipped to the box in a layer of its own: its
                    // layers' blend modes mix with each other, not with what is under the
                    // precomp. (vello's clip layer is meant to let blends through and does not
                    // isolate, vello#1198.)
                    let outer = if passing {
                        let own = crate::shapes::PassArea::Box(world, bounds);
                        let area = match &self.pass_clip {
                            Some(outer) => outer.within(own),
                            None => own,
                        };
                        self.pass_clip.replace(area)
                    } else {
                        // Its own picture matters only when something inside blends: normal
                        // layers over each other come out the same in a group or not, and a
                        // group as large as the precomp's box costs its every tile.
                        if can_blend(project, child, 0) {
                            scene.push_layer(
                                Fill::NonZero,
                                peniko::BlendMode::default(),
                                1.0,
                                world,
                                &bounds,
                            );
                        } else {
                            scene.push_clip_layer(Fill::NonZero, world, &bounds);
                        }
                        self.pass_clip.take()
                    };
                    if child.draw_nested_background {
                        if passing {
                            scene.push_layer(Fill::NonZero, Mix::Normal, 1.0, world, &bounds);
                        }
                        self.draw_background(scene, child, (size.x, size.y), local, world);
                        if passing {
                            scene.pop_layer();
                        }
                    }
                    let result =
                        self.draw_layers(scene, project, child, local, world, full, depth + 1);
                    self.pass_clip = outer;
                    if !passing {
                        scene.pop_layer();
                    }
                    result?;
                }
            }
            Content::Picture {
                size,
                image: Some(img),
                source: Some(path),
            } => {
                // Drawn much smaller than it was read (a 1024 px logo at 120 px): the GPU
                // samples it without mipmaps, and thin lines flicker as it moves. Read it again
                // at about the size it is drawn (a power of two, so a zoom reads few sizes).
                let [a, b, c, d, _, _] = world.as_coeffs();
                let drawn = (size.x * a.hypot(b)).max(size.y * c.hypot(d));
                let bucket = (drawn.ceil().max(1.0) as u32).next_power_of_two().max(64);
                let read = img.width.max(img.height);
                // An SVG drawn larger than it was read is drawn again at that size: it is
                // drawn, not scaled up, so it stays sharp (a raster picture has no more pixels).
                let svg = motioon_model::media_type::is_svg(path);
                let again = read >= bucket * 2 || (svg && bucket > read && bucket <= MAX_SVG_EDGE);
                let other = again
                    .then(|| {
                        self.media
                            .as_ref()
                            .and_then(|m| m.image(path, (bucket, bucket)))
                    })
                    .flatten();
                let image = other.unwrap_or_else(|| img.clone());
                draw_content(
                    scene,
                    world,
                    &Content::Picture {
                        size: *size,
                        image: Some(image),
                        source: None,
                    },
                );
            }
            content => draw_content(scene, world, content),
        }
        Ok(())
    }

    /// The area (in render pixels) where a layer with effects is processed: top-left corner and size.
    /// Sizes are rounded up to multiples of 128 (so textures are reused across frames).
    fn effect_area(
        &self,
        layer: &Layer,
        content: &Content,
        world: Affine,
        local: Time,
    ) -> Option<(f64, f64, u32, u32)> {
        let canvas = Rect::new(0.0, 0.0, self.canvas_px.0 as f64, self.canvas_px.1 as f64);
        let area = self
            .moment_area(layer, content, world, local)
            .intersect(canvas);
        if area.width() < 1.0 || area.height() < 1.0 {
            return None;
        }
        let (x0, y0) = (area.x0.floor(), area.y0.floor());
        let round = |v: f64| ((v.ceil() as u32).div_ceil(128) * 128).max(128);
        Some((x0, y0, round(area.x1 - x0), round(area.y1 - y0)))
    }

    /// Compiles `shaders/<name>.wgsl` (again, if it changed).
    fn custom_shader(&mut self, name: &str) -> ShaderResult {
        let path = motioon_model::bundle::shader_path(&self.asset_root, name)
            .map_err(|e| format!("shader '{name}': {e}"))?;
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if let Some((cached, result)) = self.shaders.get(name)
            && *cached == mtime
        {
            return result.clone();
        }
        let result = crate::custom_shader::load(&self.asset_root, name).map(|built| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            built.wgsl.hash(&mut h);
            (h.finish(), Arc::new(built))
        });
        // Once per change of the file (the result is kept until it changes).
        if let Err(e) = &result {
            eprintln!("motioon: shader '{name}': {e}");
        }
        self.shaders
            .insert(name.to_string(), (mtime, result.clone()));
        result
    }

    /// The layer's enabled effects, with their current values and scaled to render pixels.
    /// An effect in the layer's own coordinates is worked out through `place` (where the layer
    /// is drawn); without it (only asking whether there are effects) it is taken as on the
    /// canvas.
    fn gpu_effects(
        &mut self,
        layer: &Layer,
        local: Time,
        place: Option<&LayerPlace>,
    ) -> Vec<crate::effects::GpuEffect> {
        use crate::effects::GpuEffect as G;
        use motioon_model::EffectKind as E;
        let px = self.px_scale as f32;
        let rgba = |c: Color| [c.r, c.g, c.b, c.a];
        let f = |p: &motioon_model::Property<f64>| p.sample(local) as f32;
        // A built-in parameter inside the values it takes (the model's catalog says which).
        let c = |kind: &E, id: &str, p: &motioon_model::Property<f64>| {
            kind.def().clamp(id, p.sample(local)) as f32
        };
        let sigma = motioon_model::effects::BLUR_SIGMA_PER_RADIUS as f32;
        // Custom shaders are compiled first; an effect that fails to compile is skipped (the
        // error goes to the render errors, once per frame).
        let mut customs = Vec::new();
        for (i, e) in layer.effects.iter().enumerate() {
            if !e.active_at(local) {
                continue;
            }
            if let E::Shader { name, params, .. } = &e.kind {
                let compiled = self.custom_shader(name);
                if let Err(message) = &compiled {
                    let path = format!("effects.{i}");
                    if !self
                        .render_errors
                        .iter()
                        .any(|(l, p, _)| *l == layer.id && *p == path)
                    {
                        self.render_errors
                            .push((layer.id.clone(), path, message.clone()));
                    }
                }
                customs.push(compiled.ok().map(|(key, built)| {
                    let mut values = [0.0f32; crate::custom_shader::MAX_PARAMS];
                    for (i, p) in built.params.iter().enumerate() {
                        let mut v = params
                            .get(&p.name)
                            .map_or(p.default, |prop| prop.sample(local));
                        if let Some(min) = p.min {
                            v = v.max(min);
                        }
                        if let Some(max) = p.max {
                            v = v.min(max);
                        }
                        values[i] = v as f32;
                    }
                    let on_layer = e.space == motioon_model::EffectSpace::Layer;
                    G::Custom {
                        key,
                        wgsl: Arc::from(built.wgsl.as_str()),
                        params: values,
                        time: local.as_secs_f64() as f32,
                        scale: match place {
                            Some(p) if on_layer => p.scale() as f32,
                            _ => px,
                        },
                        local: place.map_or([0.0; 16], LayerPlace::shader_rows),
                    }
                }));
            }
        }
        let mut customs = customs.into_iter();
        layer
            .effects
            .iter()
            .filter(|e| e.active_at(local))
            .filter_map(|e| {
                let k = &e.kind;
                // The layer's own coordinates: lengths are in its units, directions turn with
                // it, patterns are worked out on it.
                let on_layer = place.filter(|_| e.space == motioon_model::EffectSpace::Layer);
                let unit = on_layer.map_or(px, |p| p.scale() as f32);
                let vector = |x: f64, y: f64| -> [f32; 2] {
                    match on_layer {
                        Some(p) => {
                            let v = p.turn(x, y);
                            [v.0 as f32, v.1 as f32]
                        }
                        None => [x as f32 * px, y as f32 * px],
                    }
                };
                Some(match k {
                    E::Blur { radius } => G::Blur {
                        sigma: c(k, "radius", radius) * unit * sigma,
                    },
                    E::Glow {
                        radius,
                        intensity,
                        color,
                    } => G::Glow {
                        sigma: c(k, "radius", radius) * unit * sigma,
                        intensity: c(k, "intensity", intensity),
                        tint: color.as_ref().map(|c| rgba(c.sample(local))),
                    },
                    E::Goo { radius, threshold } => G::Goo {
                        sigma: c(k, "radius", radius) * unit * sigma,
                        threshold: c(k, "threshold", threshold),
                    },
                    E::DropShadow {
                        color,
                        offset,
                        blur,
                        opacity,
                    } => {
                        let o = offset.sample(local);
                        G::Shadow {
                            color: rgba(color.sample(local)),
                            offset: vector(o.x, o.y),
                            sigma: c(k, "blur", blur) * unit * sigma,
                            opacity: c(k, "opacity", opacity),
                        }
                    }
                    E::ColorGrade {
                        exposure,
                        contrast,
                        saturation,
                        hue,
                        temperature,
                    } => G::ColorGrade {
                        exposure: f(exposure),
                        contrast: c(k, "contrast", contrast),
                        saturation: c(k, "saturation", saturation),
                        hue: f(hue),
                        temperature: c(k, "temperature", temperature),
                    },
                    E::ChromaticAberration { amount, angle } => {
                        let a = (f(angle) as f64).to_radians();
                        G::Chroma {
                            offset: match on_layer {
                                Some(_) => {
                                    let d = f(amount) as f64;
                                    vector(a.cos() * d, a.sin() * d)
                                }
                                None => {
                                    let d = f(amount) * px;
                                    [a.cos() as f32 * d, a.sin() as f32 * d]
                                }
                            },
                        }
                    }
                    E::Grain { amount, size } => G::Grain {
                        amount: c(k, "amount", amount),
                        size: match on_layer {
                            // Not finer than a pixel on screen.
                            Some(p) => (f(size) as f64).max(1.0 / p.scale().max(1e-6)) as f32,
                            None => (f(size) * px).max(1.0),
                        },
                        // Different grain every frame (based on 30 fps).
                        seed: (local.as_secs_f64() * 30.0).floor() as f32 % 997.0,
                        local: on_layer.map_or([0.0; 8], |p| p.uniform(p.to_layer())),
                    },
                    E::Vignette { amount, softness } => G::Vignette {
                        amount: c(k, "amount", amount),
                        softness: c(k, "softness", softness),
                        local: on_layer.map_or([0.0; 8], |p| {
                            let (w, h) = (p.size.x.max(1e-6), p.size.y.max(1e-6));
                            p.uniform(Affine::scale_non_uniform(1.0 / w, 1.0 / h) * p.to_layer())
                        }),
                    },
                    E::Wave {
                        amplitude,
                        wavelength,
                        speed,
                        angle,
                    } => {
                        let phase =
                            (f(speed) as f64 * local.as_secs_f64() * std::f64::consts::TAU) as f32;
                        let angle = (f(angle) as f64).to_radians();
                        match on_layer {
                            Some(p) => {
                                let wl = (f(wavelength) as f64).max(1e-3);
                                let along = (angle.sin(), angle.cos());
                                let across = (along.1, -along.0);
                                let [a, b, c, d, e, f0] = p.to_layer().as_coeffs();
                                let k = std::f64::consts::TAU / wl;
                                // Phase at a pixel: dot(on the layer, along) * k.
                                let g = (
                                    (a * along.0 + b * along.1) * k,
                                    (c * along.0 + d * along.1) * k,
                                );
                                let h = (e * along.0 + f0 * along.1) * k;
                                let amp = f(amplitude) as f64;
                                let push = p.turn(across.0 * amp, across.1 * amp);
                                G::Wave {
                                    amplitude: 0.0,
                                    wavelength: 0.0,
                                    phase,
                                    angle: 0.0,
                                    local: [
                                        g.0 as f32,
                                        g.1 as f32,
                                        push.0 as f32,
                                        push.1 as f32,
                                        h as f32,
                                        0.0,
                                        0.0,
                                        1.0,
                                    ],
                                }
                            }
                            None => G::Wave {
                                amplitude: f(amplitude) * px,
                                wavelength: (f(wavelength) * px).max(1.0),
                                phase,
                                angle: angle as f32,
                                local: [0.0; 8],
                            },
                        }
                    }
                    E::Shader { .. } => customs.next().flatten()?,
                })
            })
            .collect()
    }

    /// Resolves the layer's world transform and content (together with its parents).
    fn resolve<'a>(
        &mut self,
        layer: &'a Layer,
        t: Time,
        index: &HashMap<&'a LayerId, &'a Layer>,
        cache: &mut HashMap<LayerId, Resolved>,
        depth: usize,
    ) -> Result<()> {
        if cache.contains_key(&layer.id) {
            return Ok(());
        }
        if depth > motioon_model::MAX_PARENT_DEPTH {
            bail!(
                "the parent chain of layer '{}' is too deep or forms a cycle",
                layer.id
            );
        }
        let parent_world = match &layer.parent {
            Some(pid) => {
                let parent = index.get(pid).ok_or_else(|| {
                    anyhow!("parent '{pid}' of layer '{}' does not exist", layer.id)
                })?;
                self.resolve(parent, t, index, cache, depth + 1)?;
                cache[pid].world
            }
            None => Affine::IDENTITY,
        };

        let local = t - layer.start;
        let content = self.resolve_content(layer, local);
        let size = content.size();

        let tr = &layer.transform;
        let anchor = tr.anchor.sample(local);
        let mut position = tr.position.sample(local);
        // Layout constraint: the root layer's position is an offset from the edge/center of the selected area.
        if layer.parent.is_none()
            && let Some(lay) = layer.layout
        {
            let (l, t, r, b) = match lay.area {
                LayoutArea::Safe => self.frame.safe,
                LayoutArea::Canvas => self.frame.canvas,
            };
            position.x += match lay.h {
                HAlign::None => 0.0,
                HAlign::Left => l,
                HAlign::Center => (l + r) / 2.0,
                HAlign::Right => r,
            };
            position.y += match lay.v {
                VAlign::None => 0.0,
                VAlign::Top => t,
                VAlign::Center => (t + b) / 2.0,
                VAlign::Bottom => b,
            };
        }
        let scale = tr.scale.sample(local);
        let rotation = tr.rotation.sample(local);
        let local_xf = Affine::translate((position.x, position.y))
            * Affine::rotate(rotation.to_radians())
            * Affine::scale_non_uniform(scale.x, scale.y)
            * Affine::translate((-anchor.x * size.x, -anchor.y * size.y));

        cache.insert(
            layer.id.clone(),
            Resolved {
                world: parent_world * local_xf,
                content,
            },
        );
        Ok(())
    }

    fn resolve_content(&mut self, layer: &Layer, local: Time) -> Content {
        match &layer.kind {
            LayerKind::Null => Content::None,
            LayerKind::Shape(s) => Content::Shape(Box::new(crate::shapes::resolve(s, local))),
            LayerKind::Precomp(p) => {
                let (l, t, r, b) = self.frame.canvas;
                Content::Precomp(Box::new(p.clone()), Vec2::new(r - l, b - t))
            }
            LayerKind::Audio(_) => Content::None,
            LayerKind::Particles(p) => {
                let list = p.particles_at(local.as_secs_f64());
                if list.is_empty() {
                    Content::None
                } else {
                    Content::Particles(list, p.shape)
                }
            }
            LayerKind::Image(img) => self.picture(&img.asset, None),
            // Off its time span a video is not drawn: only its size is needed. Reading the
            // frame anyway made every piece of a cut video decode a frame of its own, each
            // at a moving place, on every frame of playback.
            LayerKind::Video(v) if self.sizes_only || layer.hidden || !layer.covers(local) => {
                match self.assets.get(&v.asset) {
                    Some(a) => Content::Picture {
                        size: Vec2::new(a.width.max(1) as f64, a.height.max(1) as f64),
                        image: None,
                        source: None,
                    },
                    None => Content::None,
                }
            }
            LayerKind::Video(v) => {
                let clip = layer.clip().expect("a video layer has a clip");
                self.picture(&v.asset, Some((clip, local)))
            }
            LayerKind::Captions(c) => match c.frame_at(local) {
                None => Content::None,
                Some(frame) => {
                    let text = c.text_layer(&frame);
                    let (outline_align, outline_join) = motioon_model::CaptionsLayer::OUTLINE;
                    Content::Text {
                        layout: Box::new(self.layout_text(
                            &text,
                            local,
                            (c.size.sample(local) * motioon_model::CaptionsLayer::WORD_SPACING)
                                as f32,
                        )),
                        fills: vec![(
                            peniko::Brush::Solid(to_peniko(c.color.sample(local))),
                            None,
                            BlendMode::Normal,
                        )],
                        stroke: c.stroke.as_ref().map(|st| {
                            Box::new(TextStrokeDraw {
                                brushes: vec![(
                                    peniko::Brush::Solid(to_peniko(st.color.sample(local))),
                                    None,
                                    BlendMode::Normal,
                                )],
                                width: st.width.sample(local),
                                align: outline_align,
                                join: text_join(outline_join),
                            })
                        }),
                        anim: Some(Box::new(TextAnim {
                            animators: Vec::new(),
                            local,
                            units: TextUnits::of(&frame.text),
                        })),
                        width: c.max_width,
                        deco: Some(Box::new(TextDeco { looks: frame.words })),
                        rule: Default::default(),
                        bend: None,
                    }
                }
            },
            LayerKind::Text(text) => {
                let layout = self.layout_text(text, local, 0.0);
                let bend = TextBend::of(&layout, text, local).map(Box::new);
                // Gradients span the content box: the placed text's, when it is not straight.
                let size = bend
                    .as_ref()
                    .map_or_else(|| straight_text_size(&layout, text.max_width), |c| c.size);
                let width = text.stroke.width.sample(local);
                let strokes = crate::shapes::fill_brushes(&text.strokes, size, local);
                let stroke = (width > 0.0 && !strokes.is_empty()).then(|| {
                    Box::new(TextStrokeDraw {
                        brushes: strokes,
                        width,
                        align: text.stroke.align,
                        join: text_join(text.stroke.join),
                    })
                });
                Content::Text {
                    width: text.max_width,
                    deco: None,
                    rule: text.decoration,
                    bend,
                    fills: crate::shapes::fill_brushes(&text.fills, size, local),
                    stroke,
                    layout: Box::new(layout),
                    anim: (!text.animators.is_empty()).then(|| {
                        Box::new(TextAnim {
                            animators: text.animators.clone(),
                            local,
                            units: TextUnits::of(&text.text),
                        })
                    }),
                }
            }
        }
    }

    /// Gets an image or video frame from the media source.
    fn picture(&mut self, id: &AssetId, video: Option<(MediaClip, Time)>) -> Content {
        let Some(asset) = self.assets.get(id).cloned() else {
            return Content::None;
        };
        let size = Vec2::new(asset.width.max(1) as f64, asset.height.max(1) as f64);
        let image = self.picture_image(&asset, video, None);
        if image.is_none() && video.is_none() && motioon_model::debug::Debug::Images.on() {
            debug_missing_picture(&asset);
        }
        let source = video.is_none().then(|| self.asset_root.join(&asset.path));
        Content::Picture {
            size,
            image,
            source,
        }
    }

    /// The asset's image (for video, the frame at time `local`). If `max` is not given, it is
    /// read downscaled to the canvas size.
    fn picture_image(
        &mut self,
        asset: &Asset,
        video: Option<(MediaClip, Time)>,
        max: Option<(u32, u32)>,
    ) -> Option<peniko::ImageData> {
        let size = Vec2::new(asset.width.max(1) as f64, asset.height.max(1) as f64);
        self.media.as_ref().and_then(|media| {
            let (_, _, cw, ch) = self.frame.canvas;
            let fit = (cw.max(ch) / size.x.max(size.y)).min(1.0);
            let max = max.unwrap_or((
                ((size.x * fit).round() as u32).max(1),
                ((size.y * fit).round() as u32).max(1),
            ));
            let path = self.asset_root.join(&asset.path);
            match video {
                None => media.image(&path, max),
                // Rounded to the frame rate: the same frame uses the same cache entry.
                Some((clip, local)) => media.video_frame(&path, clip.frame_time(local, asset), max),
            }
        })
    }

    fn layout_text(
        &mut self,
        text: &TextLayer,
        local: Time,
        word_spacing: f32,
    ) -> Layout<RunColor> {
        let family = format!("{}, system-ui, sans-serif", text.font.family);
        // In the layer's case; byte positions are those of `text.text` (see `shown_text`).
        let shown = text.shown_text();
        let mut builder = self
            .layout_cx
            .ranged_builder(&mut self.font_cx, &shown, 1.0, true);
        builder.push_default(StyleProperty::FontFamily(FontFamily::Source(Cow::Owned(
            family,
        ))));
        builder.push_default(StyleProperty::FontSize(text.size.sample(local) as f32));
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(text.font.weight)));
        if text.font.italic {
            builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
        }
        builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(
            text.line_height as f32,
        )));
        builder.push_default(StyleProperty::LetterSpacing(
            text.letter_spacing.sample(local) as f32,
        ));
        if word_spacing != 0.0 {
            builder.push_default(StyleProperty::WordSpacing(word_spacing));
        }
        if text.tabular_numbers {
            builder.push_default(StyleProperty::FontFeatures(parley::FontFeatures::from(
                "\"tnum\" on",
            )));
        }
        let mut looks: Vec<(std::ops::Range<usize>, RunColor)> = Vec::new();
        for span in &text.spans {
            for range in span.ranges(&text.text) {
                // One brush per styled part: its color and its line. A later part over the
                // same text replaces the brush, so it carries what the earlier ones set.
                if span.color.is_some() || span.decoration.is_some() {
                    let under = looks
                        .iter()
                        .rev()
                        .find(|(r, _): &&(std::ops::Range<usize>, RunColor)| {
                            r.start <= range.start && range.end <= r.end
                        })
                        .map(|(_, look)| *look)
                        .unwrap_or_default();
                    let look = RunColor {
                        // Bindings are resolved before drawing; a keyframed color is sampled.
                        color: span
                            .color
                            .as_ref()
                            .map(|p| {
                                let c = p.sample(local);
                                [c.r, c.g, c.b, c.a]
                            })
                            .or(under.color),
                        rule: span.decoration.or(under.rule),
                    };
                    looks.push((range.clone(), look));
                    builder.push(StyleProperty::Brush(look), range.clone());
                }
                if let Some(weight) = span.weight {
                    builder.push(
                        StyleProperty::FontWeight(FontWeight::new(weight)),
                        range.clone(),
                    );
                }
                if let Some(italic) = span.italic {
                    let style = if italic {
                        FontStyle::Italic
                    } else {
                        FontStyle::Normal
                    };
                    builder.push(StyleProperty::FontStyle(style), range.clone());
                }
                if let Some(family) = &span.family {
                    builder.push(
                        StyleProperty::FontFamily(FontFamily::Source(Cow::Owned(format!(
                            "{family}, system-ui, sans-serif"
                        )))),
                        range.clone(),
                    );
                }
                if let Some(scale) = span.scale {
                    builder.push(
                        StyleProperty::FontSize((text.size.sample(local) * scale) as f32),
                        range.clone(),
                    );
                }
            }
        }
        let mut layout: Layout<RunColor> = builder.build(&shown);
        layout.break_all_lines(text.max_width.map(|w| w as f32));
        let alignment = match text.align {
            TextAlign::Left => Alignment::Left,
            TextAlign::Center => Alignment::Center,
            TextAlign::Right => Alignment::Right,
        };
        layout.align(alignment, AlignmentOptions::default());
        layout
    }
}

fn draw_content(scene: &mut Scene, xf: Affine, content: &Content) {
    match content {
        Content::None | Content::Precomp(..) => {}
        Content::Particles(list, shape) => draw_particles(scene, xf, list, *shape),
        Content::Picture { size, image, .. } => match image {
            Some(img) => {
                let sx = size.x / img.width.max(1) as f64;
                let sy = size.y / img.height.max(1) as f64;
                scene.draw_image(
                    &peniko::ImageBrush::new(img.clone()),
                    xf * Affine::scale_non_uniform(sx, sy),
                );
            }
            None => {
                // No media source, or the file could not be read: gray placeholder.
                let rect = Rect::new(0.0, 0.0, size.x, size.y);
                scene.fill(
                    Fill::NonZero,
                    xf,
                    peniko::Color::from_rgba8(63, 63, 70, 255),
                    None,
                    &rect,
                );
                let mut cross = vello::kurbo::BezPath::new();
                cross.move_to((0.0, 0.0));
                cross.line_to((size.x, size.y));
                cross.move_to((size.x, 0.0));
                cross.line_to((0.0, size.y));
                scene.stroke(
                    &Stroke::new(size.x.min(size.y) * 0.01),
                    xf,
                    peniko::Color::from_rgba8(113, 113, 122, 255),
                    None,
                    &cross,
                );
            }
        },
        Content::Shape(s) => crate::shapes::draw(scene, xf, s),
        Content::Text {
            layout,
            fills,
            stroke,
            anim,
            deco,
            rule,
            bend,
            ..
        } => {
            let mut items = text_items(layout, anim.as_deref(), deco.as_deref(), *rule);
            if let Some(b) = bend {
                items = b.bend(items);
            }
            draw_text_items(scene, xf, &items, fills, stroke.as_deref());
        }
    }
}

/// The color of a styled part of the text (`TextSpan::color`), carried through the layout as
/// its brush so parley splits the glyph runs where the color changes. `None`: the layer's fills.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct RunColor {
    color: Option<[f32; 4]>,
    /// The part's own line (`TextSpan::decoration`), in place of the layer's.
    rule: Option<motioon_model::TextDecoration>,
}

/// Which clusters belong to a glyph run. parley splits a run into several glyph runs where
/// the style changes (a styled part of the text), but `Run::visual_clusters` always yields the
/// whole run. Glyph runs of one run come one after the other on a line: the cursor remembers
/// how far the previous ones got. One cursor per line.
#[derive(Default)]
struct RunCursor {
    /// The run the last glyph run belonged to, and how many of its clusters are taken.
    at: Option<(usize, usize)>,
}

impl RunCursor {
    fn clusters<'a>(
        &mut self,
        glyph_run: &parley::layout::GlyphRun<'a, RunColor>,
    ) -> Vec<parley::layout::Cluster<'a, RunColor>> {
        let run = glyph_run.run();
        let taken = match self.at {
            Some((index, taken)) if index == run.index() => taken,
            _ => 0,
        };
        let mut glyphs = glyph_run.glyphs().count();
        let mut out = Vec::new();
        for cluster in run.visual_clusters().skip(taken) {
            let n = cluster.glyphs().count();
            // Clusters without glyphs of their own (the rest of a ligature) stay with the
            // cluster before them.
            if n > glyphs || (glyphs == 0 && n > 0) {
                break;
            }
            glyphs -= n;
            out.push(cluster);
        }
        self.at = Some((run.index(), taken + out.len()));
        out
    }
}

/// Where the letters of a text that does not sit on a straight line go: bent along an arc
/// (`TextLayer::curve`) or laid along a shape's outline (`TextLayer::path`). Each glyph is
/// placed as a whole at its center, so letters keep their shapes, and along the line the text
/// keeps its length, so they stay as far apart as they were straight.
#[derive(Clone, Debug)]
struct TextBend {
    line: BendLine,
    /// The layer's content box in layout coordinates: its top left corner and its size. A
    /// bent text's is the box around its letters; a text on a path's is its shape's box (as a
    /// shape layer with that shape has it), so the anchor and position mean the same for both
    /// and the box stays put as the text changes or moves along.
    origin: Vec2,
    size: Vec2,
    /// Where the letters are, in content box coordinates, when that is not the content box
    /// (a text on a path: around its shape, or past the end of an open one).
    ink: Option<Rect>,
}

#[derive(Clone, Debug)]
enum BendLine {
    /// The first line's baseline lies on a circle of radius `w / a` for a bend of `a` radians
    /// over a box `w` wide, below the text for an arch, above it for a smile; the other lines
    /// lie on circles around the same center. `radius` is signed: positive with the center
    /// below the text.
    Arc {
        center: Vec2,
        radius: f64,
    },
    Outline(Box<OutlineLine>),
}

/// A shape's outline cut into short straight pieces and measured along its length. Each
/// piece keeps the outline's own direction at its two ends, so a letter turns smoothly along
/// a curve (not in steps, one per piece) and still turns at once at a corner.
#[derive(Clone, Debug)]
struct OutlineLine {
    points: Vec<kurbo::Point>,
    /// The way the outline runs at the start and the end of each piece (unit vectors).
    turns: Vec<(Vec2, Vec2)>,
    /// The distance along the outline to each point.
    at: Vec<f64>,
    closed: bool,
    /// Where the straight text's x = 0 lands, as a distance along the outline.
    start: f64,
    /// The first line's baseline, the one on the outline; the others follow below it.
    baseline: f64,
}

impl OutlineLine {
    /// The outline's first subpath, cut into pieces; `None` if it has no length.
    fn new(path: &kurbo::BezPath, closed: bool, flip: bool) -> Option<Self> {
        use kurbo::{ParamCurve, ParamCurveArclen, ParamCurveDeriv, PathSeg};
        // Only the first subpath.
        let mut first = kurbo::BezPath::new();
        for el in path.elements() {
            if matches!(el, kurbo::PathEl::MoveTo(_)) && !first.elements().is_empty() {
                break;
            }
            first.push(*el);
        }
        let mut points: Vec<kurbo::Point> = Vec::new();
        let mut turns: Vec<(Vec2, Vec2)> = Vec::new();
        let add = |points: &mut Vec<kurbo::Point>, turns: &mut Vec<(Vec2, Vec2)>, seg: PathSeg| {
            // Pieces of about 4 px: well under a tenth of a pixel off a circle of 10 px.
            let n = (seg.arclen(0.1) / 4.0).ceil().clamp(1.0, 4096.0) as usize;
            let chord = (seg.end() - seg.start()).normalize();
            let way = |t: f64| -> Vec2 {
                let d = match seg {
                    PathSeg::Line(l) => l.p1 - l.p0,
                    PathSeg::Quad(q) => q.deriv().eval(t).to_vec2(),
                    PathSeg::Cubic(c) => c.deriv().eval(t).to_vec2(),
                };
                if d.hypot() > 1e-9 {
                    d.normalize()
                } else {
                    chord
                }
            };
            if points.is_empty() {
                points.push(seg.start());
            }
            for k in 0..n {
                let (t0, t1) = (k as f64 / n as f64, (k + 1) as f64 / n as f64);
                let p = seg.eval(t1);
                if points.last().is_some_and(|q| (*q - p).hypot() <= 1e-6) {
                    continue;
                }
                points.push(p);
                turns.push((way(t0), way(t1)));
            }
        };
        for seg in first.segments() {
            add(&mut points, &mut turns, seg);
        }
        if closed
            && let (Some(a), Some(b)) = (points.first().copied(), points.last().copied())
            && (a - b).hypot() > 1e-6
        {
            add(
                &mut points,
                &mut turns,
                PathSeg::Line(kurbo::Line::new(b, a)),
            );
        }
        if points.len() < 2 || turns.iter().any(|(a, b)| !a.is_finite() || !b.is_finite()) {
            return None;
        }
        if flip {
            points.reverse();
            turns.reverse();
            for t in &mut turns {
                *t = (-t.1, -t.0);
            }
        }
        let mut at = Vec::with_capacity(points.len());
        let mut total = 0.0;
        for (i, p) in points.iter().enumerate() {
            if i > 0 {
                total += (*p - points[i - 1]).hypot();
            }
            at.push(total);
        }
        (total > 1e-6).then_some(OutlineLine {
            points,
            turns,
            at,
            closed,
            start: 0.0,
            baseline: 0.0,
        })
    }

    fn length(&self) -> f64 {
        self.at.last().copied().unwrap_or(0.0)
    }

    /// The point `s` along the outline and the way it runs there (a unit vector). Around a
    /// closed outline `s` comes back round; past the ends of an open one the line goes on
    /// straight.
    fn at_distance(&self, s: f64) -> (kurbo::Point, Vec2) {
        let length = self.length();
        let s = if self.closed { s.rem_euclid(length) } else { s };
        let n = self.points.len();
        if s <= 0.0 {
            let d = self.turns[0].0;
            return (self.points[0] + d * s, d);
        }
        if s >= length {
            let d = self.turns[n - 2].1;
            return (self.points[n - 1] + d * (s - length), d);
        }
        let i = self.at.partition_point(|a| *a <= s).clamp(1, n - 1) - 1;
        let seg = self.at[i + 1] - self.at[i];
        let k = if seg > 0.0 {
            (s - self.at[i]) / seg
        } else {
            0.0
        };
        // The direction turns evenly along the piece, from the one at its start to the one at
        // its end.
        let (a, b) = self.turns[i];
        let d = a.lerp(b, k);
        let d = if d.hypot() > 1e-9 { d.normalize() } else { b };
        (self.points[i].lerp(self.points[i + 1], k), d)
    }
}

impl TextBend {
    /// The text's bend now: on its path, or along its arc; `None` if it is straight (or
    /// empty).
    fn of(layout: &Layout<RunColor>, text: &TextLayer, local: Time) -> Option<Self> {
        let Vec2 {
            x: width,
            y: height,
        } = straight_text_size(layout, text.max_width);
        let first = layout.lines().next()?.metrics().baseline as f64;
        let (line, around) = match &text.path {
            Some(path) => {
                let (outline, closed, shape_box) = crate::shapes::text_line(&path.shape, local);
                let mut line = OutlineLine::new(&outline, closed, path.flip)?;
                let length = line.length();
                let aligned = match text.align {
                    TextAlign::Left => 0.0,
                    TextAlign::Center => (length - width) / 2.0,
                    TextAlign::Right => length - width,
                };
                line.start = path.offset.sample(local) * length + aligned;
                line.baseline = first;
                let around = shape_box;
                (BendLine::Outline(Box::new(line)), around)
            }
            None => {
                let max = motioon_model::TEXT_CURVE_MAX;
                let degrees = text.curve.sample(local).clamp(-max, max);
                if degrees.abs() < 0.01 || width <= 0.0 {
                    return None;
                }
                let radius = width / degrees.to_radians();
                let line = BendLine::Arc {
                    center: Vec2::new(width / 2.0, first + radius),
                    radius,
                };
                // The straight box's two sides bent, so the box grows from the straight one
                // as the bend leaves 0 (a narrow text in a wider wrap box does not jump to
                // its letters).
                let bent = TextBend {
                    line: line.clone(),
                    origin: Vec2::ZERO,
                    size: Vec2::ZERO,
                    ink: None,
                };
                let around = [0.0, width]
                    .into_iter()
                    .map(|x| {
                        bent.turn(x, first)
                            .transform_rect_bbox(Rect::new(x, 0.0, x, height))
                    })
                    .reduce(|a, b| a.union(b))?;
                (line, around)
            }
        };
        let mut bend = TextBend {
            line,
            origin: Vec2::ZERO,
            size: Vec2::ZERO,
            ink: None,
        };
        // The box around every placed character, each as tall as its line.
        let mut letters: Option<Rect> = None;
        for line in layout.lines() {
            let m = line.metrics();
            let (top, bottom) = (m.block_min_coord as f64, m.block_max_coord as f64);
            let baseline = m.baseline as f64;
            let mut cursor = RunCursor::default();
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };
                let mut x = glyph_run.offset() as f64;
                for cluster in cursor.clusters(&glyph_run) {
                    let w = cluster.advance() as f64;
                    if w > 0.0 {
                        let rect = bend
                            .turn(x + w / 2.0, baseline)
                            .transform_rect_bbox(Rect::new(x, top, x + w, bottom));
                        letters = Some(letters.map_or(rect, |l| l.union(rect)));
                    }
                    x += w;
                }
            }
        }
        let bounds = match bend.line {
            // On a path the box is the shape's; the letters are told apart.
            BendLine::Outline(_) => {
                bend.ink = letters.map(|l| l - around.origin().to_vec2());
                around
            }
            BendLine::Arc { .. } => letters.map_or(around, |l| l.union(around)),
        };
        bend.origin = bounds.origin().to_vec2();
        bend.size = bounds.size().to_vec2();
        Some(bend)
    }

    /// For a text on a path, the offset from the path's points to the content box (as a path
    /// shape has it); zero for a bent text.
    fn path_origin(&self) -> Vec2 {
        match self.line {
            BendLine::Outline(_) => self.origin,
            BendLine::Arc { .. } => Vec2::ZERO,
        }
    }

    /// The radius of the circle the baseline at `baseline` lies on. A line on the other side
    /// of the center (a tall text bent hard) keeps the first line's.
    fn radius_at(center: Vec2, radius: f64, baseline: f64) -> f64 {
        let r = center.y - baseline;
        if r * radius > 1.0 { r } else { radius }
    }

    /// Takes a point of the straight text whose column is at `x`, on the line whose baseline
    /// is at `baseline`, to its place.
    fn turn(&self, x: f64, baseline: f64) -> Affine {
        match &self.line {
            BendLine::Arc { center, radius } => {
                Affine::translate(*center)
                    * Affine::rotate((x - center.x) / Self::radius_at(*center, *radius, baseline))
                    * Affine::translate((-x, -center.y))
            }
            BendLine::Outline(line) => {
                let (p, dir) = line.at_distance(line.start + x);
                // Up from the line (to its left as it runs); lines below the first follow
                // below it.
                let up = Vec2::new(dir.y, -dir.x);
                let p = p - up * (baseline - line.baseline);
                Affine::translate(p.to_vec2())
                    * Affine::rotate(dir.y.atan2(dir.x))
                    * Affine::translate((-x, -baseline))
            }
        }
    }

    /// `turn`, then into the content box.
    fn place(&self, x: f64, baseline: f64) -> Affine {
        Affine::translate(-self.origin) * self.turn(x, baseline)
    }

    /// Where a box of the straight text (a character, the caret) goes: the box around it placed.
    fn place_rect(&self, layout: &Layout<RunColor>, rect: Rect) -> Rect {
        self.placing(layout, rect).transform_rect_bbox(rect)
    }

    /// How a box of the straight text is placed: turned with the line at its middle, on the
    /// line it is in.
    fn placing(&self, layout: &Layout<RunColor>, rect: Rect) -> Affine {
        let y = rect.center().y;
        let lines: Vec<(f64, f64)> = layout
            .lines()
            .map(|l| {
                (
                    l.metrics().block_max_coord as f64,
                    l.metrics().baseline as f64,
                )
            })
            .collect();
        let baseline = lines
            .iter()
            .find(|(bottom, _)| y <= *bottom)
            .or(lines.last())
            .map_or(y, |(_, baseline)| *baseline);
        self.place(rect.center().x, baseline)
    }

    /// Splits the pieces into single glyphs, each placed at its center. Text animations have
    /// moved the pieces already: a letter moves along the line it is on.
    fn bend(&self, items: Vec<TextItem>) -> Vec<TextItem> {
        let mut out = Vec::with_capacity(items.len());
        for it in items {
            if it.glyphs.is_empty() {
                out.push(TextItem {
                    unit: Affine::translate(-self.origin) * it.unit,
                    ..it
                });
                continue;
            }
            for (i, (g, advance)) in it.glyphs.iter().zip(&it.advances).enumerate() {
                let (x0, x1, baseline) = (g.x as f64, (g.x + advance) as f64, g.y as f64);
                out.push(TextItem {
                    unit: self.place((x0 + x1) / 2.0, baseline) * it.unit,
                    glyphs: vec![*g],
                    advances: vec![*advance],
                    rule: it.rule.and_then(|r| self.rule_part(r, x0, x1, baseline)),
                    boxed: if i == 0 { it.boxed } else { None },
                    style: it.style.clone(),
                    ..it
                });
            }
        }
        out
    }

    /// The part of the line under (or through) the text from `x0` to `x1`, placed with that
    /// glyph. On the outside of a bend the line is longer than the baseline: each part is
    /// widened as much (on an arc; a little on an outline), so the parts meet.
    fn rule_part(&self, rule: Rect, x0: f64, x1: f64, baseline: f64) -> Option<Rect> {
        let (a, b) = (rule.x0.max(x0), rule.x1.min(x1));
        if b <= a {
            return None;
        }
        let stretch = match &self.line {
            BendLine::Arc { center, radius } => {
                let r = Self::radius_at(*center, *radius, baseline);
                ((r - (rule.center().y - baseline)) / r).max(1.0)
            }
            BendLine::Outline(_) => 1.2,
        };
        let grow = (b - a) * (stretch - 1.0) / 2.0 + 0.25;
        Some(Rect::new(a - grow, rule.y0, b + grow, rule.y1))
    }
}

/// One drawable piece of text: a glyph run, or an animated unit (letter / word / line) of it.
#[derive(Clone)]
struct TextItem {
    style: GlyphStyle,
    /// The unit's transform in layout coordinates (identity without animation).
    unit: Affine,
    alpha: f32,
    glyphs: Vec<vello::Glyph>,
    /// How far each glyph advances the line, one per glyph (where a bent text puts it).
    advances: Vec<f32>,
    /// The piece's own color, replacing the fills: a styled part of the text, or a caption
    /// word's look.
    look_color: Option<peniko::Color>,
    /// Captions: the box behind the word.
    boxed: Option<(RoundedRect, peniko::Color)>,
    /// The underline or strikethrough of this piece, in the piece's paint.
    rule: Option<Rect>,
    /// A text animator's color over the piece's own, and how much of it shows.
    tint: Option<(peniko::Color, f32)>,
    /// A text animator's blur, in layout pixels.
    blur: f64,
}

/// Splits the layout into drawable items, applying text animations and caption looks.
fn text_items(
    layout: &Layout<RunColor>,
    anim: Option<&TextAnim>,
    deco: Option<&TextDeco>,
    rule: motioon_model::TextDecoration,
) -> Vec<TextItem> {
    let mut items = Vec::new();
    let lines = layout.len().max(1);
    for (li, line) in layout.lines().enumerate() {
        let mut cursor = RunCursor::default();
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                continue;
            };
            let run = glyph_run.run();
            let clusters = cursor.clusters(&glyph_run);
            let style = GlyphStyle {
                font: run.font().clone(),
                size: run.font_size(),
                coords: run
                    .normalized_coords()
                    .iter()
                    .map(|c| c.to_bits())
                    .collect(),
                skew: run
                    .synthesis()
                    .skew()
                    .map(|deg| Affine::skew((deg as f64).to_radians().tan(), 0.0)),
            };
            let all = || -> (Vec<vello::Glyph>, Vec<f32>) {
                glyph_run
                    .positioned_glyphs()
                    .map(|g| {
                        (
                            vello::Glyph {
                                id: g.id,
                                x: g.x,
                                y: g.y,
                            },
                            g.advance,
                        )
                    })
                    .unzip()
            };
            // A styled part with its own color (`TextSpan::color`).
            let look = glyph_run.style().brush;
            let run_color = look.color.map(peniko::Color::new);
            // A styled part may have a line of its own, or none where the layer has one.
            let rule = look.rule.unwrap_or(rule);
            // The line under or through the glyphs from `x0` to `x1`: where and how thick
            // the font says (offsets are above the baseline).
            let m = run.font_metrics();
            let (under, strike) = (
                (m.underline_offset, m.underline_size),
                (m.strikethrough_offset, m.strikethrough_size),
            );
            let line_y = glyph_run.baseline() as f64;
            let font_size = run.font_size() as f64;
            let rule_rect = move |x0: f64, x1: f64| -> Option<Rect> {
                use motioon_model::TextDecoration;
                let (offset, thickness) = match rule {
                    TextDecoration::None => return None,
                    TextDecoration::Underline => under,
                    TextDecoration::Strikethrough => strike,
                };
                let top = line_y - offset as f64;
                // A font without the metric still gets a visible line.
                let thickness = (thickness as f64).max(font_size * 0.04);
                (x1 > x0).then(|| Rect::new(x0, top, x1, top + thickness))
            };
            let run_x = glyph_run.offset() as f64;
            let run_rule = rule_rect(run_x, run_x + glyph_run.advance() as f64);
            let whole =
                |style: GlyphStyle, (glyphs, advances): (Vec<vello::Glyph>, Vec<f32>)| TextItem {
                    style,
                    unit: Affine::IDENTITY,
                    alpha: 1.0,
                    glyphs,
                    advances,
                    look_color: run_color,
                    boxed: None,
                    rule: run_rule,
                    tint: None,
                    blur: 0.0,
                };
            let Some(anim) = anim else {
                items.push(whole(style, all()));
                continue;
            };
            let baseline = line.metrics().baseline as f64;

            // Map glyphs to clusters: the byte position of each glyph in the text.
            let mut positioned = glyph_run.positioned_glyphs();
            let mut glyphs: Vec<(usize, parley::layout::Glyph)> = Vec::new();
            let mut matched = true;
            'outer: for cluster in clusters {
                let start = cluster.text_range().start;
                // In captions, spaces must not be included in the word's box/scale.
                let skip = deco.is_some() && cluster.is_space_or_nbsp();
                for _ in 0..cluster.glyphs().count() {
                    match positioned.next() {
                        Some(_) if skip => {}
                        Some(g) => glyphs.push((start, g)),
                        None => {
                            matched = false;
                            break 'outer;
                        }
                    }
                }
            }
            if !matched || positioned.next().is_some() {
                // Unexpected layout: draw without animation.
                items.push(whole(style, all()));
                continue;
            }

            let u = &anim.units;
            let key = |b: usize| {
                let b = b.min(u.char_of.len() - 1);
                // In captions the word grows/gets boxed as a whole.
                if deco.is_some() {
                    (0, u.word_of[b])
                } else {
                    (u.char_of[b], u.word_of[b])
                }
            };
            let mut i = 0;
            while i < glyphs.len() {
                let k = key(glyphs[i].0);
                let mut j = i + 1;
                while j < glyphs.len() && key(glyphs[j].0) == k {
                    j += 1;
                }
                let group = &glyphs[i..j];
                i = j;

                let look = deco.and_then(|d| {
                    d.looks
                        .iter()
                        .find(|(r, _)| r.contains(&group[0].0))
                        .map(|(_, l)| *l)
                });
                let mut st = combine(
                    combine(
                        unit_state(
                            &anim.animators,
                            TextUnit::Char,
                            k.0 as usize,
                            u.chars.max(1),
                            anim.local,
                        ),
                        unit_state(
                            &anim.animators,
                            TextUnit::Word,
                            k.1 as usize,
                            u.words.max(1),
                            anim.local,
                        ),
                    ),
                    unit_state(&anim.animators, TextUnit::Line, li, lines, anim.local),
                );
                let mut look_color = run_color;
                if let Some(look) = look {
                    st.opacity *= look.opacity;
                    st.scale *= look.scale;
                    st.offset.x += look.offset[0];
                    st.offset.y += look.offset[1];
                    look_color = Some(to_peniko(look.color));
                }
                if st.opacity <= 0.001 || st.scale.abs() < 1e-6 {
                    continue;
                }
                let x0 = group.iter().map(|(_, g)| g.x).fold(f32::MAX, f32::min) as f64;
                let x1 = group
                    .iter()
                    .map(|(_, g)| g.x + g.advance)
                    .fold(f32::MIN, f32::max) as f64;
                let cy = group[0].1.y as f64 - style.size as f64 * 0.35;
                let center = Vec2::new((x0 + x1) / 2.0, cy);
                let unit = Affine::translate((st.offset.x, st.offset.y))
                    * Affine::translate(center)
                    * Affine::rotate(st.rotation.to_radians())
                    * Affine::scale(st.scale)
                    * Affine::translate(-center);
                let alpha = st.opacity.clamp(0.0, 1.0) as f32;
                // Box behind the word (excluding spaces; fully wraps the word).
                let boxed = look.and_then(|l| l.boxed).map(|c| {
                    let size = style.size as f64;
                    let pad = size * 0.18;
                    let rect = RoundedRect::new(
                        x0 - pad,
                        baseline - size * 0.82,
                        x1 + pad,
                        baseline + size * 0.24,
                        size * 0.18,
                    );
                    (rect, to_peniko(c))
                });
                items.push(TextItem {
                    style: style.clone(),
                    unit,
                    alpha,
                    glyphs: group
                        .iter()
                        .map(|(_, g)| vello::Glyph {
                            id: g.id,
                            x: g.x,
                            y: g.y,
                        })
                        .collect(),
                    advances: group.iter().map(|(_, g)| g.advance).collect(),
                    look_color,
                    boxed,
                    rule: rule_rect(x0, x1),
                    tint: st
                        .tint
                        .filter(|(_, k)| *k > 0.001)
                        .map(|(c, k)| (to_peniko(c), k as f32)),
                    blur: st.blur,
                });
            }
        }
    }
    items
}

/// [`Debug::Images`](motioon_model::debug::Debug::Images): an image asset the media source gave no picture for, at most once
/// a second per asset.
fn debug_missing_picture(asset: &Asset) {
    static SEEN: std::sync::Mutex<Option<HashMap<AssetId, std::time::Instant>>> =
        std::sync::Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_with(HashMap::new);
    if seen
        .get(&asset.id)
        .is_none_or(|at| at.elapsed().as_secs() >= 1)
    {
        seen.insert(asset.id.clone(), std::time::Instant::now());
        eprintln!(
            "motioon: no picture for image asset {} ({})",
            asset.id, asset.path
        );
    }
}

/// Where a piece of text draws, in layout coordinates, generously: its glyphs from above the
/// tallest ascender to below the deepest descender, wide enough for the last glyph and an
/// outline, with its caption box and rule.
fn piece_bounds(it: &TextItem) -> Rect {
    let size = it.style.size as f64;
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for g in &it.glyphs {
        x0 = x0.min(g.x as f64);
        x1 = x1.max(g.x as f64);
        y0 = y0.min(g.y as f64);
        y1 = y1.max(g.y as f64);
    }
    let mut rect = if x0 > x1 {
        Rect::ZERO
    } else {
        Rect::new(
            x0 - size * 0.5,
            y0 - size * 1.3,
            x1 + size * 1.5,
            y1 + size * 0.6,
        )
    };
    if let Some((boxed, _)) = &it.boxed {
        rect = rect.union(boxed.rect());
    }
    if let Some(rule) = &it.rule {
        rect = rect.union(*rule);
    }
    it.unit.transform_rect_bbox(rect)
}

/// Draws text in layers across all items, so a letter's outline never covers its neighbour's
/// fill: caption boxes, then the outline (outside: under the fills; center: on top; inside: on
/// top, clipped to the fills), then the fills bottom to top. Gradients stay fixed to the content
/// box while units animate (the brush transform undoes the unit's transform).
fn draw_text_items(
    scene: &mut Scene,
    xf: Affine,
    items: &[TextItem],
    fills: &[(peniko::Brush, Option<Affine>, BlendMode)],
    stroke: Option<&TextStrokeDraw>,
) {
    // Blurred pieces (a text animator's blur): each drawn at points over a disk of its radius
    // and averaged, added at 1/n into a group of its own. The rest are drawn as usual. The
    // groups are clipped to the piece and its blur: clipped to the whole frame, a line of
    // words blurring in together was hundreds of groups over every tile, slow to draw and
    // more than the renderer's buffers hold (the frame came out black).
    if items.iter().any(|it| it.blur > 0.3) {
        let add = peniko::BlendMode::new(Mix::Normal, Compose::Plus);
        let mut sharp = Vec::new();
        for it in items {
            if it.blur <= 0.3 {
                sharp.push(it.clone());
                continue;
            }
            let r = it.blur;
            let mut points = vec![(0.0, 0.0)];
            for (ring, count) in [(0.5, 6), (1.0, 10)] {
                for k in 0..count {
                    let a = std::f64::consts::TAU * k as f64 / count as f64 + ring;
                    points.push((a.cos() * r * ring, a.sin() * r * ring));
                }
            }
            let around = xf.transform_rect_bbox(piece_bounds(it).inflate(r + 2.0, r + 2.0));
            scene.push_layer(Fill::NonZero, Mix::Normal, 1.0, Affine::IDENTITY, &around);
            for (dx, dy) in &points {
                let shifted = TextItem {
                    unit: Affine::translate((*dx, *dy)) * it.unit,
                    blur: 0.0,
                    ..it.clone()
                };
                scene.push_layer(
                    Fill::NonZero,
                    add,
                    1.0 / points.len() as f32,
                    Affine::IDENTITY,
                    &around,
                );
                draw_text_items(scene, xf, std::slice::from_ref(&shifted), fills, stroke);
                scene.pop_layer();
            }
            scene.pop_layer();
        }
        if !sharp.is_empty() {
            draw_text_items(scene, xf, &sharp, fills, stroke);
        }
        return;
    }
    for it in items {
        if let Some((rect, color)) = &it.boxed {
            scene.fill(
                Fill::NonZero,
                xf * it.unit,
                color.multiply_alpha(it.alpha),
                None,
                rect,
            );
        }
    }
    let fill_pass = |scene: &mut Scene| {
        for it in items {
            // The underline / strikethrough is part of the text: same paint, same motion.
            let rule = |scene: &mut Scene, brush: &peniko::Brush, bx: Option<Affine>| {
                if let Some(rect) = &it.rule {
                    scene.fill(
                        Fill::NonZero,
                        xf * it.unit,
                        &brush.clone().multiply_alpha(it.alpha),
                        unit_brush_transform(it, bx),
                        rect,
                    );
                }
            };
            if let Some(c) = it.look_color {
                let brush = peniko::Brush::Solid(c);
                crate::shapes::clipped_to_pass(scene, |scene| {
                    draw_glyph_run(scene, it, xf, &brush, None, None);
                    rule(scene, &brush, None);
                });
            } else {
                for (brush, bx, blend) in fills {
                    crate::shapes::blended(
                        scene,
                        *blend,
                        || (xf * it.unit, item_box(it, 0.0)),
                        |scene| {
                            draw_glyph_run(scene, it, xf, brush, *bx, None);
                            rule(scene, brush, *bx);
                        },
                    );
                }
            }
            // A text animator's color on top, as much of it as shows now.
            if let Some((c, k)) = it.tint {
                let brush = peniko::Brush::Solid(c.multiply_alpha(k));
                crate::shapes::clipped_to_pass(scene, |scene| {
                    draw_glyph_run(scene, it, xf, &brush, None, None);
                    rule(scene, &brush, None);
                });
            }
        }
    };
    let Some(st) = stroke.filter(|s| s.width > 0.0 && !s.brushes.is_empty()) else {
        fill_pass(scene);
        return;
    };
    // `merged`: the outline shows on top of the fill, so the glyphs' overlapping parts must be
    // stroked as one shape (see `glyph_union`). Under the fill the plain contours are enough.
    let stroke_pass = |scene: &mut Scene, width: f64, merged: bool| {
        let style = Stroke::new(width).with_join(st.join);
        let draw = |scene: &mut Scene,
                    it: &TextItem,
                    outline: &Option<kurbo::BezPath>,
                    brush: &peniko::Brush,
                    bx: Option<Affine>| {
            match outline {
                Some(path) => scene.stroke(
                    &style,
                    xf * it.unit,
                    &brush.clone().multiply_alpha(it.alpha),
                    unit_brush_transform(it, bx),
                    path,
                ),
                None => draw_glyph_run(scene, it, xf, brush, bx, Some(&style)),
            }
        };
        if st.brushes.iter().all(|(_, _, blend)| blend.is_normal()) {
            crate::shapes::clipped_to_pass(scene, |scene| {
                for it in items {
                    let outline = merged.then(|| merged_outline(it)).flatten();
                    for (brush, bx, _) in &st.brushes {
                        draw(scene, it, &outline, brush, *bx);
                    }
                }
            });
        } else {
            // A blended outline is drawn whole in a group of its own, mixed with what is under.
            let outlines: Vec<Option<kurbo::BezPath>> = items
                .iter()
                .map(|it| merged.then(|| merged_outline(it)).flatten())
                .collect();
            // Every piece's box on the canvas, past by the outline's weight.
            let around = || {
                let area = items
                    .iter()
                    .map(|it| (xf * it.unit).transform_rect_bbox(item_box(it, width)))
                    .reduce(|a, b| a.union(b))
                    .unwrap_or_default();
                (Affine::IDENTITY, area)
            };
            for (brush, bx, blend) in &st.brushes {
                crate::shapes::blended(scene, *blend, around, |scene| {
                    for (it, outline) in items.iter().zip(&outlines) {
                        draw(scene, it, outline, brush, *bx);
                    }
                });
            }
        }
    };
    use motioon_model::StrokeAlign;
    match st.align {
        StrokeAlign::Outside => {
            // Twice the weight under the fills: the full weight shows outside.
            stroke_pass(scene, st.width * 2.0, false);
            fill_pass(scene);
        }
        StrokeAlign::Center => {
            fill_pass(scene);
            stroke_pass(scene, st.width, true);
        }
        StrokeAlign::Inside
            if (fills.iter().any(|(_, _, blend)| !blend.is_normal())
                || st.brushes.iter().any(|(_, _, blend)| !blend.is_normal()))
                && items.iter().all(|it| merged_outline(it).is_some()) =>
        {
            // A blended paint must meet what is under the text, so no group around it all:
            // the fills straight onto the scene, then the outline inside each piece's letters
            // at twice the weight, each paint in its own layer clipped to their shapes (a
            // blended one a group with its mode, never a blend inside a clip, vello #1198).
            fill_pass(scene);
            let style = Stroke::new(st.width * 2.0).with_join(st.join);
            for it in items {
                let Some(path) = merged_outline(it) else {
                    continue;
                };
                for (brush, bx, blend) in &st.brushes {
                    if blend.is_normal() {
                        scene.push_clip_layer(Fill::NonZero, xf * it.unit, &path);
                    } else {
                        scene.push_layer(Fill::NonZero, to_blend(*blend), 1.0, xf * it.unit, &path);
                    }
                    scene.stroke(
                        &style,
                        xf * it.unit,
                        &brush.clone().multiply_alpha(it.alpha),
                        unit_brush_transform(it, *bx),
                        &path,
                    );
                    scene.pop_layer();
                }
            }
        }
        StrokeAlign::Inside => {
            // The fills in an isolated group; the outline is composited only where they are
            // (SrcAtop), at twice the weight so the full weight shows inside.
            let everywhere = Rect::new(-1e5, -1e5, 1e5, 1e5);
            scene.push_layer(
                Fill::NonZero,
                Mix::Normal,
                1.0,
                Affine::IDENTITY,
                &everywhere,
            );
            fill_pass(scene);
            scene.push_layer(
                Fill::NonZero,
                peniko::BlendMode::new(Mix::Normal, Compose::SrcAtop),
                1.0,
                Affine::IDENTITY,
                &everywhere,
            );
            stroke_pass(scene, st.width * 2.0, true);
            scene.pop_layer();
            scene.pop_layer();
        }
    }
}

/// A box in the piece's coordinates that holds all it paints: its glyphs (an em around each
/// glyph's origin, italics and accents leaning out), its underline, and `stroke` (an
/// outline's weight), with a quarter of the size more for what overshoots.
fn item_box(it: &TextItem, stroke: f64) -> Rect {
    let size = it.style.size as f64;
    let mut area = it
        .glyphs
        .iter()
        .map(|g| {
            let (x, y) = (g.x as f64, g.y as f64);
            Rect::new(
                x - 0.5 * size,
                y - 1.3 * size,
                x + 1.5 * size,
                y + 0.6 * size,
            )
        })
        .reduce(|a, b| a.union(b))
        .unwrap_or_default();
    if let Some(rule) = &it.rule {
        area = area.union(*rule);
    }
    let pad = stroke.max(0.25 * size);
    area.inflate(pad, pad)
}

/// Whether something inside `layer` blends: a blended fill or stroke, or a precomp whose
/// content can (its own blend mode is the layer's group, not inside it).
fn blends_inside(project: &Project, layer: &Layer) -> bool {
    let paints = |list: &[motioon_model::Paint]| list.iter().any(|p| !p.blend.is_normal());
    match &layer.kind {
        LayerKind::Shape(s) => paints(&s.fills) || paints(&s.strokes),
        LayerKind::Text(t) => paints(&t.fills) || paints(&t.strokes),
        LayerKind::Precomp(p) => project
            .composition(&p.comp)
            .is_some_and(|inner| can_blend(project, inner, 0)),
        _ => false,
    }
}

/// Whether anything in `comp` can mix with what is under it: a layer's blend mode (pass
/// through included), a blended fill or stroke, or such a thing in a precomp inside it, at
/// any depth.
fn can_blend(project: &Project, comp: &Composition, depth: usize) -> bool {
    if depth > motioon_model::MAX_PRECOMP_DEPTH {
        return true;
    }
    comp.layers.iter().any(|l| {
        !l.blend.is_normal()
            || match &l.kind {
                LayerKind::Precomp(p) => project
                    .composition(&p.comp)
                    .is_some_and(|inner| can_blend(project, inner, depth + 1)),
                _ => blends_inside(project, l),
            }
    })
}

/// Gradients are in content-box coordinates: undo the unit's own transform.
fn unit_brush_transform(it: &TextItem, brush_xf: Option<Affine>) -> Option<Affine> {
    if it.unit == Affine::IDENTITY {
        brush_xf
    } else {
        Some(it.unit.inverse() * brush_xf.unwrap_or(Affine::IDENTITY))
    }
}

/// The item's glyphs as one path in the item's coordinates, each glyph's overlapping contours
/// merged. Placed exactly like vello places a glyph run. `None` if a glyph has no outline to
/// merge (bitmap or color glyphs): the caller strokes the glyph run instead.
fn merged_outline(it: &TextItem) -> Option<kurbo::BezPath> {
    let glyph_xf = Affine::FLIP_Y
        * it.style.skew.unwrap_or(Affine::IDENTITY)
        * Affine::scale(it.style.size as f64);
    let mut path = kurbo::BezPath::new();
    for g in &it.glyphs {
        let outline = crate::glyph_union::outline(&it.style.font, g.id, &it.style.coords)?;
        path.extend(Affine::translate((g.x as f64, g.y as f64)) * glyph_xf * &*outline);
    }
    Some(path)
}

/// Draws one item's glyphs with a brush: filled, or outlined with `stroke`.
fn draw_glyph_run(
    scene: &mut Scene,
    it: &TextItem,
    xf: Affine,
    brush: &peniko::Brush,
    brush_xf: Option<Affine>,
    stroke: Option<&Stroke>,
) {
    let brush_xf = unit_brush_transform(it, brush_xf);
    let run = scene
        .draw_glyphs(&it.style.font)
        .font_size(it.style.size)
        .transform(xf * it.unit)
        .glyph_transform(it.style.skew)
        .normalized_coords(&it.style.coords)
        .brush(brush)
        .brush_transform(brush_xf)
        .brush_alpha(it.alpha)
        .hint(false);
    let glyphs = it.glyphs.iter().copied();
    match stroke {
        Some(st) => run.draw(st, glyphs),
        None => run.draw(Fill::NonZero, glyphs),
    }
}

#[derive(Clone)]
struct GlyphStyle {
    font: parley::FontData,
    size: f32,
    coords: Vec<i16>,
    skew: Option<Affine>,
}

fn draw_particles(
    scene: &mut Scene,
    xf: Affine,
    list: &[motioon_model::Particle],
    shape: motioon_model::ParticleShape,
) {
    use motioon_model::ParticleShape as S;
    for p in list {
        if p.opacity <= 0.001 || p.size <= 0.01 {
            continue;
        }
        let color = to_peniko(p.color.with_alpha(p.color.a * p.opacity as f32));
        let at = xf * Affine::translate((p.pos.x, p.pos.y));
        let r = p.size / 2.0;
        match shape {
            S::Circle => scene.fill(
                Fill::NonZero,
                at,
                color,
                None,
                &Ellipse::new((0.0, 0.0), (r, r), 0.0),
            ),
            S::Ring => scene.stroke(
                &Stroke::new(p.size * 0.12),
                at,
                color,
                None,
                &Ellipse::new((0.0, 0.0), (r, r), 0.0),
            ),
            S::Square => scene.fill(
                Fill::NonZero,
                at * Affine::rotate(p.rotation.to_radians()),
                color,
                None,
                &Rect::new(-r, -r, r, r),
            ),
            S::Confetti => {
                // A paper strip whose width changes as it rotates.
                let w = r * p.flip.abs().max(0.08);
                scene.fill(
                    Fill::NonZero,
                    at * Affine::rotate(p.rotation.to_radians()),
                    color,
                    None,
                    &Rect::new(-w, -r * 0.45, w, r * 0.45),
                );
            }
            S::Star => {
                let mut path = kurbo::BezPath::new();
                for k in 0..10 {
                    let a = std::f64::consts::PI * k as f64 / 5.0 - std::f64::consts::FRAC_PI_2;
                    let rad = if k % 2 == 0 { r } else { r * 0.4 };
                    let pt = (a.cos() * rad, a.sin() * rad);
                    if k == 0 {
                        path.move_to(pt);
                    } else {
                        path.line_to(pt);
                    }
                }
                path.close_path();
                scene.fill(
                    Fill::NonZero,
                    at * Affine::rotate(p.rotation.to_radians()),
                    color,
                    None,
                    &path,
                );
            }
            S::Streak => {
                // A line extending backwards along the velocity direction.
                let len = p.size * 4.0;
                let (dx, dy) = (p.heading.cos() * len, p.heading.sin() * len);
                let line = kurbo::Line::new((0.0, 0.0), (-dx, -dy));
                scene.stroke(
                    &Stroke::new(p.size * 0.5).with_caps(kurbo::Cap::Round),
                    at,
                    color,
                    None,
                    &line,
                );
            }
        }
    }
}

pub(crate) fn to_blend(mode: BlendMode) -> peniko::BlendMode {
    let mix = |m: Mix| peniko::BlendMode::new(m, Compose::SrcOver);
    match mode {
        // Where a pass-through precomp is drawn as a whole (opacity, effects, a mask), it is
        // Normal.
        BlendMode::Normal | BlendMode::PassThrough => mix(Mix::Normal),
        BlendMode::Multiply => mix(Mix::Multiply),
        BlendMode::Screen => mix(Mix::Screen),
        BlendMode::Overlay => mix(Mix::Overlay),
        BlendMode::Darken => mix(Mix::Darken),
        BlendMode::Lighten => mix(Mix::Lighten),
        BlendMode::ColorDodge => mix(Mix::ColorDodge),
        BlendMode::ColorBurn => mix(Mix::ColorBurn),
        BlendMode::HardLight => mix(Mix::HardLight),
        BlendMode::SoftLight => mix(Mix::SoftLight),
        BlendMode::Difference => mix(Mix::Difference),
        BlendMode::Exclusion => mix(Mix::Exclusion),
        BlendMode::Add => peniko::BlendMode::new(Mix::Normal, Compose::Plus),
        BlendMode::Hue => mix(Mix::Hue),
        BlendMode::Saturation => mix(Mix::Saturation),
        BlendMode::Color => mix(Mix::Color),
        BlendMode::Luminosity => mix(Mix::Luminosity),
    }
}

/// The placement of a layer at a given moment.
#[derive(Clone, Debug)]
pub struct LayerGeometry {
    pub id: LayerId,
    /// Layer-local → composition coordinates.
    pub world: Affine,
    /// Local size of the content box (`(0,0)`–`size`).
    pub size: Vec2,
    /// For path shapes, the offset from point coordinates to the content box: point `p`
    /// is at `world * (p - origin)` in the composition. Zero for other layers.
    pub origin: Vec2,
    /// Normalized anchor point.
    pub anchor: Vec2,
    pub active: bool,
    pub opacity: f64,
    pub has_content: bool,
    /// Where the layer draws, in content box coordinates, when that is not the content box: a
    /// text on a path draws its letters around its shape's box. The layout check judges this
    /// and a click on it selects the layer; the anchor and the selection frame keep the box.
    pub ink: Option<Rect>,
}

impl LayerGeometry {
    /// Is the point (in composition coordinates) inside this layer's content box?
    pub fn contains(&self, p: kurbo::Point) -> bool {
        if self.world.determinant().abs() < 1e-12 {
            return false;
        }
        let local = self.world.inverse() * p;
        if self.ink.is_some_and(|ink| ink.contains(local)) {
            return true;
        }
        // At least 12 units thick so thin content (horizontal / vertical line) stays clickable.
        let mx = ((12.0 - self.size.x) / 2.0).max(0.0);
        let my = ((12.0 - self.size.y) / 2.0).max(0.0);
        local.x >= -mx
            && local.y >= -my
            && local.x <= self.size.x + mx
            && local.y <= self.size.y + my
    }

    /// Corners of the content box (in composition coordinates, clockwise).
    pub fn corners(&self) -> [kurbo::Point; 4] {
        let (w, h) = (self.size.x, self.size.y);
        [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| self.world * kurbo::Point::new(x, y))
    }

    /// The corners of where the layer draws (`ink`, else the content box), in composition
    /// coordinates: what the layout check judges.
    pub fn drawn_corners(&self) -> [kurbo::Point; 4] {
        let r = self
            .ink
            .unwrap_or(Rect::new(0.0, 0.0, self.size.x, self.size.y));
        [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)]
            .map(|(x, y)| self.world * kurbo::Point::new(x, y))
    }

    /// Anchor point (in composition coordinates).
    pub fn anchor_point(&self) -> kurbo::Point {
        self.world * kurbo::Point::new(self.anchor.x * self.size.x, self.anchor.y * self.size.y)
    }
}

/// How a text's outline is joined: miter is not offered for text (spikes on glyph corners),
/// so it is drawn round.
fn text_join(join: motioon_model::StrokeJoin) -> kurbo::Join {
    match join {
        motioon_model::StrokeJoin::Bevel => kurbo::Join::Bevel,
        _ => kurbo::Join::Round,
    }
}

/// The topmost visible layer with content at the point.
pub fn hit_test(geometry: &[LayerGeometry], p: kurbo::Point) -> Option<&LayerGeometry> {
    geometry
        .iter()
        .rev()
        .find(|g| g.active && g.has_content && g.contains(p))
}

/// Where a layer with effects is drawn: its world transform (layer units to render pixels),
/// the top-left corner of the area its effects run on, and its content box.
pub(crate) struct LayerPlace {
    world: Affine,
    origin: (f64, f64),
    size: Vec2,
}

impl LayerPlace {
    /// Render pixels per layer unit (the mean of a scale that differs across axes).
    fn scale(&self) -> f64 {
        self.world.determinant().abs().sqrt()
    }

    /// A length and direction on the layer as render pixels: turned, scaled and mirrored with it.
    fn turn(&self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, _, _] = self.world.as_coeffs();
        (a * x + c * y, b * x + d * y)
    }

    /// A pixel of the effect's area to the place on the layer it shows.
    fn to_layer(&self) -> Affine {
        self.world.inverse() * Affine::translate(self.origin)
    }

    /// Where the layer is, for a custom shader's `layer_pos`, `area_pos` and `layer_size`.
    fn shader_rows(&self) -> [f32; 16] {
        let rows = |m: Affine| {
            let [a, b, c, d, e, f] = m.as_coeffs();
            [a as f32, c as f32, b as f32, d as f32, e as f32, f as f32]
        };
        let to_layer = rows(self.to_layer());
        let to_area = rows(Affine::translate((-self.origin.0, -self.origin.1)) * self.world);
        [
            to_layer[0],
            to_layer[1],
            to_layer[2],
            to_layer[3],
            to_layer[4],
            to_layer[5],
            self.size.x as f32,
            self.size.y as f32,
            to_area[0],
            to_area[1],
            to_area[2],
            to_area[3],
            to_area[4],
            to_area[5],
            0.0,
            0.0,
        ]
    }

    /// `map` as the shader's uniform rows (b: the rows, c: the translation, c.w = 1: on the
    /// layer).
    fn uniform(&self, map: Affine) -> [f32; 8] {
        let [a, b, c, d, e, f] = map.as_coeffs();
        [
            a as f32, c as f32, b as f32, d as f32, e as f32, f as f32, 0.0, 1.0,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_of(shape: serde_json::Value) -> OutlineLine {
        let shape: motioon_model::Shape = serde_json::from_value(shape).unwrap();
        let (path, closed, _) = crate::shapes::text_line(&shape, Time::ZERO);
        OutlineLine::new(&path, closed, false).unwrap()
    }

    /// How far the direction turns (degrees) between samples `step` apart, all the way round.
    fn turns_along(line: &OutlineLine, step: f64) -> Vec<f64> {
        let samples = (line.length() / step) as usize;
        (0..samples)
            .map(|k| {
                let (_, a) = line.at_distance(k as f64 * step);
                let (_, b) = line.at_distance((k + 1) as f64 * step);
                a.cross(b).atan2(a.dot(b)).to_degrees()
            })
            .collect()
    }

    #[test]
    fn a_letter_moving_round_a_circle_turns_evenly_not_in_steps() {
        let line = line_of(serde_json::json!(
            {"type": "ellipse", "size": [326, 326], "start": 90, "end": 450}
        ));
        // A tenth of a pixel at a time round a circle of radius 163, the direction turns by
        // the same small angle every time.
        let even = (0.1 / 163.0_f64).to_degrees();
        for (k, turn) in turns_along(&line, 0.1).into_iter().enumerate() {
            assert!(
                (turn - even).abs() < even * 0.5,
                "step {k}: turned {turn}° (evenly would be {even}°)"
            );
        }
    }

    #[test]
    fn a_letter_turns_at_a_corner_at_once() {
        let line = line_of(serde_json::json!({"type": "rect", "size": [200, 100]}));
        let turns = turns_along(&line, 1.0);
        let corners = turns.iter().filter(|t| t.abs() > 45.0).count();
        let straight = turns.iter().filter(|t| t.abs() < 1e-6).count();
        assert_eq!(corners, 4, "{turns:?}");
        assert_eq!(straight, turns.len() - 4, "{turns:?}");
    }
}
