//! motioon render engine.
//!
//! The compositor builds a composition's frame into a vello `Scene`; [`FrameRenderer`] sets up
//! the wgpu (Metal) device and the vello renderer, renders the scene into an `Rgba8Unorm`
//! texture with its layers' effects applied, and reads the result back to the CPU in the pixel
//! order the caller asks for (BGRA for GPUI, RGBA for files and encoders that take it). Frames
//! go through CPU buffers; a zero-copy path (IOSurface) is not built.

pub mod compositor;
pub mod custom_shader;
mod effect_cache;
mod effects;
mod glyph_union;
mod shapes;

pub use compositor::{Compositor, LayerGeometry, MAX_SVG_EDGE, MediaSource, at_moment, hit_test};
pub use shapes::{path_bounds, shape_content_box, shape_path, text_path_box};

use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use vello::wgpu;
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};

/// Timings of producing one frame (for measurement).
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameTimings {
    /// Building the scene (CPU).
    pub build: Duration,
    /// vello rendering and the GPU finishing.
    pub render: Duration,
    /// Copying the texture to the CPU (in the pixel order asked for).
    pub readback: Duration,
    /// Layers with effects drawn, and how many of them reused the frame before's result.
    pub effect_layers: usize,
    pub effects_reused: usize,
}

/// The order of the channels of each pixel read back from a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelOrder {
    /// Red, green, blue, alpha: PNG files, the image crate, agents' pictures.
    Rgba,
    /// Blue, green, red, alpha: what GPUI's `RenderImage` and the video encoder take.
    Bgra,
}

/// What a frame is built into: its scene, the effect jobs its layers queue, and its size in
/// pixels. Only [`FrameRenderer::render`] makes one, so whatever is built into it is rendered,
/// with its effects, in the same frame.
pub struct FrameTarget<'a> {
    pub scene: &'a mut Scene,
    pub(crate) effects: &'a mut effects::EffectJobs,
    pub width: u32,
    pub height: u32,
}

/// Renders into a fixed-size target texture and reads the result back.
pub struct FrameRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    /// Separate renderer for the scenes of layers with effects. vello's image atlas
    /// is per renderer, and the atlas texture is discarded when a scene without images
    /// is rendered; sharing the same renderer made persistent images in the main scene
    /// (PNGs uploaded once) draw empty on some frames.
    fx_renderer: Renderer,
    /// The same for effect scenes that hold no image (a blurred shape, text): drawn with
    /// `fx_renderer`, such a scene threw its atlas away and an image with an effect drawn
    /// after it (a logo with a shadow) came out empty from the second frame on.
    fx_plain_renderer: Renderer,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    readback: wgpu::Buffer,
    width: u32,
    height: u32,
    padded_bytes_per_row: u32,
    scene: Scene,
    /// The effect jobs of the frame being built (lent to the build closure).
    effect_jobs: effects::EffectJobs,
    effects: effects::EffectRunner,
    /// For each effect job slot: the key of what its textures hold and which one has the
    /// result (see `effect_cache`).
    effect_keys: Vec<Option<(u64, usize)>>,
    /// What shows where nothing is drawn: black, or nothing (an export with transparency).
    transparent: bool,
    /// A clear pixel drawn outside the frame when a frame has no image, gradient or text.
    /// vello lets go of its image atlas for such a frame but still counts the images in it
    /// as loaded, so a picture shown before and after it (a logo, after a frame of flat
    /// shapes) came back empty and stayed invisible until the editor was restarted.
    keep_atlas: vello::peniko::ImageData,
}

impl FrameRenderer {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::METAL;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .context("Metal adapter not found")?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("motioon-engine"),
            ..Default::default()
        }))
        .context("could not create wgpu device")?;

        let make_renderer = || {
            Renderer::new(
                &device,
                RendererOptions {
                    antialiasing_support: AaSupport::area_only(),
                    ..Default::default()
                },
            )
            .map_err(|e| anyhow!("could not create vello renderer: {e}"))
        };
        let renderer = make_renderer()?;
        let fx_renderer = make_renderer()?;
        let fx_plain_renderer = make_renderer()?;

        let (target, target_view, readback, padded_bytes_per_row) =
            Self::frame_buffers(&device, width, height);

        let effects = effects::EffectRunner::new(&device);
        Ok(Self {
            device,
            queue,
            renderer,
            fx_renderer,
            fx_plain_renderer,
            target,
            target_view,
            readback,
            width,
            height,
            padded_bytes_per_row,
            scene: Scene::new(),
            effect_jobs: effects::EffectJobs::default(),
            effects,
            effect_keys: Vec::new(),
            transparent: false,
            keep_atlas: vello::peniko::ImageData {
                data: vello::peniko::Blob::new(std::sync::Arc::new(vec![0u8; 4])),
                format: vello::peniko::ImageFormat::Rgba8,
                alpha_type: vello::peniko::ImageAlphaType::Alpha,
                width: 1,
                height: 1,
            },
        })
    }

    /// Where nothing is drawn, transparent instead of black (pixels come out with straight
    /// alpha).
    pub fn set_transparent(&mut self, on: bool) {
        self.transparent = on;
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Draws at another size from now on. The GPU device and the renderers are kept (making
    /// them compiles vello's shaders, a tenth of a second or more): only the frame's texture
    /// and its readback buffer are made again.
    pub fn resize(&mut self, width: u32, height: u32) {
        if (width, height) == (self.width, self.height) {
            return;
        }
        (
            self.target,
            self.target_view,
            self.readback,
            self.padded_bytes_per_row,
        ) = Self::frame_buffers(&self.device, width, height);
        (self.width, self.height) = (width, height);
    }

    /// The texture a frame is drawn into, its view, the buffer it is read back through and
    /// that buffer's row length.
    fn frame_buffers(
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> (wgpu::Texture, wgpu::TextureView, wgpu::Buffer, u32) {
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("motioon-target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());

        let unpadded = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = unpadded.div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motioon-readback"),
            size: (padded_bytes_per_row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        (target, target_view, readback, padded_bytes_per_row)
    }

    /// Builds the frame with `build`, renders it and writes its pixels into `out`, in `order`.
    pub fn render(
        &mut self,
        order: PixelOrder,
        build: impl FnOnce(&mut FrameTarget) -> Result<()>,
        out: &mut Vec<u8>,
    ) -> Result<FrameTimings> {
        let mut timings = FrameTimings::default();

        let t0 = Instant::now();
        self.scene.reset();
        self.effect_jobs.begin_frame();
        build(&mut FrameTarget {
            scene: &mut self.scene,
            effects: &mut self.effect_jobs,
            width: self.width,
            height: self.height,
        })?;
        if self.scene.encoding().resources.patches.is_empty() {
            self.scene.draw_image(
                &vello::peniko::ImageBrush::new(self.keep_atlas.clone()),
                vello::kurbo::Affine::translate((-8.0, -8.0)),
            );
        }
        timings.build = t0.elapsed();

        let t1 = Instant::now();
        // Layers with effects: each one goes to its own texture, its effects are applied, and it
        // replaces its placeholder. Nested jobs (effects inside a precomp) are added first,
        // so the order is preserved.
        let jobs = self.effect_jobs.take();
        timings.effect_layers = jobs.len();
        let mut done: std::collections::HashMap<u64, u64> = Default::default();
        self.effect_keys
            .resize(self.effect_keys.len().max(jobs.len()), None);
        for (i, job) in jobs.iter().enumerate() {
            let (w, h) = (job.image.width, job.image.height);
            let key = effect_cache::job_key(&job.scene, &job.effects, (w, h), &done);
            done.insert(job.image.data.id(), key);
            let textures = self.effects.textures(&self.device, i, w, h);
            // The same as last frame in this slot: its texture still holds the result.
            let out = match self.effect_keys[i] {
                Some((k, out)) if k == key => {
                    timings.effects_reused += 1;
                    out
                }
                _ => {
                    let view = textures[0].create_view(&wgpu::TextureViewDescriptor::default());
                    let has_images = job.scene.encoding().resources.patches.iter().any(|p| {
                        matches!(p, vello::low_level::vello_encoding::Patch::Image { .. })
                    });
                    let fx = if has_images {
                        &mut self.fx_renderer
                    } else {
                        &mut self.fx_plain_renderer
                    };
                    fx.render_to_texture(
                        &self.device,
                        &self.queue,
                        &job.scene,
                        &view,
                        &RenderParams {
                            base_color: vello::peniko::Color::TRANSPARENT,
                            width: w,
                            height: h,
                            antialiasing_method: AaConfig::Area,
                        },
                    )
                    .map_err(|e| anyhow!("could not render effect layer: {e}"))?;
                    let out =
                        self.effects
                            .apply(&self.device, &self.queue, &textures, &job.effects);
                    self.effect_keys[i] = Some((key, out));
                    out
                }
            };
            let copy = wgpu::TexelCopyTextureInfoBase {
                texture: textures[out].clone(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            };
            // With nested effects (precomp) this output is also used in the next effect scene:
            // register it with both renderers.
            self.fx_renderer
                .override_image(&job.image, Some(copy.clone()));
            self.renderer.override_image(&job.image, Some(copy));
        }
        let base_color = if self.transparent {
            vello::peniko::Color::TRANSPARENT
        } else {
            vello::peniko::Color::BLACK
        };
        // vello draws nothing at all when one of its fixed buffers is too small for the frame
        // (a busy frame at 1080p and up: hundreds of layers across the screen), and says
        // nothing. The target is filled with a colour vello never writes first, so a frame it
        // skipped is seen: otherwise the frame before stays in the texture, and an export
        // repeats it (the video freezes, then jumps).
        clear_to_missed(&self.device, &self.queue, &self.target_view);
        // A frame after one that needed bands most likely needs them too (the frames of one
        // busy shot): it starts where that one ended rather than paying for a pass vello
        // skips. Every [`RETRY_FEWER`] frames it tries half as many, so a shot that got
        // lighter goes back to one pass.
        self.renderer
            .render_to_texture(
                &self.device,
                &self.queue,
                &self.scene,
                &self.target_view,
                &RenderParams {
                    base_color,
                    width: self.width,
                    height: self.height,
                    antialiasing_method: AaConfig::Area,
                },
            )
            .map_err(|e| anyhow!("render error: {e}"))?;
        let mut copied = self.read_back(order, out)?;
        if missed(out, self.width, 0) {
            copied += self.render_in_bands(base_color, order, out)?;
        }
        for job in &jobs {
            self.renderer.override_image(&job.image, None);
            self.fx_renderer.override_image(&job.image, None);
        }
        timings.readback = copied;
        timings.render = t1.elapsed().saturating_sub(copied);

        Ok(timings)
    }

    /// Copies the frame's texture to the CPU into `out`, in `order`. Returns how long the
    /// copy into `out` took (the GPU finishing is not counted).
    fn read_back(&self, order: PixelOrder, out: &mut Vec<u8>) -> Result<Duration> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("motioon-readback"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_bytes_per_row),
                    rows_per_image: Some(self.height),
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);

        let slice = self.readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| {
            r.expect("could not map readback buffer");
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| anyhow!("error while waiting for GPU: {e}"))?;

        let t = Instant::now();
        {
            let data = slice
                .get_mapped_range()
                .map_err(|e| anyhow!("could not read readback: {e}"))?;
            let row = (self.width * 4) as usize;
            out.resize(row * self.height as usize, 0);
            for (y, dst) in out.chunks_exact_mut(row).enumerate() {
                let start = y * self.padded_bytes_per_row as usize;
                let src = &data[start..start + row];
                match order {
                    PixelOrder::Rgba => dst.copy_from_slice(src),
                    PixelOrder::Bgra => {
                        for (d, s) in dst
                            .as_chunks_mut::<4>()
                            .0
                            .iter_mut()
                            .zip(src.as_chunks::<4>().0)
                        {
                            d[0] = s[2];
                            d[1] = s[1];
                            d[2] = s[0];
                            d[3] = s[3];
                        }
                    }
                }
            }
        }
        self.readback.unmap();
        Ok(t.elapsed())
    }

    /// Draws the frame again in horizontal bands, after vello skipped it whole: what its
    /// buffers hold grows with the part of the frame drawn, so a band of a quarter of it needs
    /// about a quarter. Twice as many bands each time, up to [`MAX_BANDS`]; a frame that does
    /// not fit even then is an error, not a frame left empty or repeated. Returns how long
    /// copying to the CPU took.
    fn render_in_bands(
        &mut self,
        base_color: vello::peniko::Color,
        order: PixelOrder,
        out: &mut Vec<u8>,
    ) -> Result<Duration> {
        let mut copied = Duration::ZERO;
        let mut bands = 2;
        loop {
            // A whole number of vello's 16 px tiles, so a band's edges fall where tiles do.
            let band = self.height.div_ceil(bands).div_ceil(16) * 16;
            let (texture, view) = band_texture(&self.device, self.width, band);
            clear_to_missed(&self.device, &self.queue, &self.target_view);
            let mut scene = Scene::new();
            let mut y = 0;
            while y < self.height {
                let height = band.min(self.height - y);
                clear_to_missed(&self.device, &self.queue, &view);
                scene.reset();
                scene.append(
                    &self.scene,
                    Some(vello::kurbo::Affine::translate((0.0, -f64::from(y)))),
                );
                self.renderer
                    .render_to_texture(
                        &self.device,
                        &self.queue,
                        &scene,
                        &view,
                        &RenderParams {
                            base_color,
                            width: self.width,
                            height,
                            antialiasing_method: AaConfig::Area,
                        },
                    )
                    .map_err(|e| anyhow!("render error: {e}"))?;
                let mut encoder =
                    self.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("motioon-band"),
                        });
                encoder.copy_texture_to_texture(
                    texture.as_image_copy(),
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.target,
                        mip_level: 0,
                        origin: wgpu::Origin3d { x: 0, y, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: self.width,
                        height,
                        depth_or_array_layers: 1,
                    },
                );
                self.queue.submit([encoder.finish()]);
                y += band;
            }
            copied += self.read_back(order, out)?;
            if !(0..self.height)
                .step_by(band as usize)
                .any(|y| missed(out, self.width, y))
            {
                return Ok(copied);
            }
            if bands >= MAX_BANDS {
                anyhow::bail!(
                    "could not draw the frame at {}×{}: it has more on screen than the renderer holds, even in {bands} bands (export it smaller)",
                    self.width,
                    self.height
                );
            }
            bands *= 2;
        }
    }
}

/// The most bands a frame vello skipped is drawn in again.
const MAX_BANDS: u32 = 64;

/// What a frame's texture is filled with before vello draws: a colour with no alpha, which
/// vello never writes (where nothing is drawn it writes 0, 0, 0, 0), so a pixel still this
/// colour was not drawn. The same in RGBA and BGRA.
const MISSED: [u8; 4] = [255, 0, 255, 0];

/// Fills `view` with [`MISSED`].
fn clear_to_missed(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("motioon-clear"),
    });
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("motioon-clear"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: 1.0,
                    g: 0.0,
                    b: 1.0,
                    a: 0.0,
                }),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    queue.submit([encoder.finish()]);
}

/// Whether row `y` of a frame read back `width` pixels wide was left undrawn (vello skips a
/// whole frame or band, so one pixel says it).
fn missed(pixels: &[u8], width: u32, y: u32) -> bool {
    let at = (y * width * 4) as usize;
    pixels.get(at..at + 4) == Some(&MISSED[..])
}

/// A texture a band of a frame is drawn into, `width` × `height`.
fn band_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motioon-band"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}
