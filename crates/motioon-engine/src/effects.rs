//! GPU side of layer effects.
//!
//! The compositor draws a layer with effects into a separate vello scene and puts a
//! placeholder image in its place in the main scene ([`EffectJob`]). Before the main scene,
//! `FrameRenderer` renders each job into its own texture, applies the effect passes and
//! replaces the placeholder with the result texture (`Renderer::override_image`).
//!
//! The jobs are queued in [`EffectJobs`], which the renderer hands to the build closure with
//! the scene (`render(order, |target| compositor.build_scene(target, ..), out)`).

use std::sync::Arc;

use vello::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
use vello::{Scene, wgpu};

/// Resolved effect (with its current values, in render pixels).
#[derive(Clone, Debug)]
pub(crate) enum GpuEffect {
    Blur {
        sigma: f32,
    },
    Glow {
        sigma: f32,
        intensity: f32,
        tint: Option<[f32; 4]>,
    },
    Goo {
        sigma: f32,
        threshold: f32,
    },
    Shadow {
        color: [f32; 4],
        offset: [f32; 2],
        sigma: f32,
        opacity: f32,
    },
    ColorGrade {
        exposure: f32,
        contrast: f32,
        saturation: f32,
        hue: f32,
        temperature: f32,
    },
    Chroma {
        offset: [f32; 2],
    },
    Grain {
        amount: f32,
        size: f32,
        seed: f32,
        /// In the layer's coordinates: the area-to-layer affine (see `LayerMap`), else zeros.
        local: [f32; 8],
    },
    Vignette {
        amount: f32,
        softness: f32,
        local: [f32; 8],
    },
    Wave {
        amplitude: f32,
        wavelength: f32,
        phase: f32,
        angle: f32,
        local: [f32; 8],
    },
    /// Custom WGSL effect: `key` is the source hash (for the pipeline cache).
    Custom {
        key: u64,
        wgsl: Arc<str>,
        params: [f32; crate::custom_shader::MAX_PARAMS],
        time: f32,
        scale: f32,
        /// Where the layer is: the area-to-layer and layer-to-area affines and its box (the
        /// custom shader prelude reads them).
        local: [f32; 16],
    },
}

pub(crate) struct EffectJob {
    pub scene: Scene,
    pub effects: Vec<GpuEffect>,
    /// Placeholder in the main scene (canvas-sized).
    pub image: ImageData,
}

/// The effect jobs of the frame being built, and the placeholders handed out for them.
///
/// `FrameRenderer` owns it and lends it to the build closure inside a [`crate::FrameTarget`],
/// so the jobs the compositor queues are the ones that renderer runs, and only for that frame.
#[derive(Default)]
pub(crate) struct EffectJobs {
    pending: Vec<EffectJob>,
    /// Placeholders reused across frames (by sequence number) and the number handed out in
    /// this frame.
    pool: Vec<ImageData>,
    handed: usize,
}

impl EffectJobs {
    /// Called before the new frame's scene is built: jobs left over are dropped and
    /// placeholders are handed out from the start.
    pub(crate) fn begin_frame(&mut self) {
        self.pending.clear();
        self.handed = 0;
    }

    /// An empty, canvas-sized placeholder image (replaced with a texture before rendering).
    ///
    /// The n-th placeholder of a frame uses the same image id on every frame (as long as its
    /// size does not change). Creating a new one every frame fills vello's image atlas; when the
    /// atlas is full, persistent images that appear unused at that moment (e.g. a PNG on top)
    /// are evicted from the atlas and not drawn at all on some frames. The content is refreshed
    /// every frame with `override_image` (that call marks the image dirty, so it is copied to
    /// the atlas again).
    pub(crate) fn placeholder(&mut self, width: u32, height: u32) -> ImageData {
        let i = self.handed;
        self.handed += 1;
        match self.pool.get(i) {
            Some(img) if img.width == width && img.height == height => img.clone(),
            _ => {
                let img = ImageData {
                    data: Blob::new(Arc::new(Vec::<u8>::new())),
                    format: ImageFormat::Rgba8,
                    alpha_type: ImageAlphaType::Alpha,
                    width,
                    height,
                };
                if i < self.pool.len() {
                    self.pool[i] = img.clone();
                } else {
                    self.pool.push(img.clone());
                }
                img
            }
        }
    }

    pub(crate) fn push(&mut self, job: EffectJob) {
        self.pending.push(job);
    }

    pub(crate) fn take(&mut self) -> Vec<EffectJob> {
        std::mem::take(&mut self.pending)
    }
}

/// Pipelines of the effect passes and textures reused for jobs.
pub(crate) struct EffectRunner {
    layout: wgpu::BindGroupLayout,
    pipelines: std::collections::HashMap<&'static str, wgpu::ComputePipeline>,
    pipeline_layout: wgpu::PipelineLayout,
    /// Custom shader pipelines (by source hash).
    custom: std::collections::HashMap<u64, wgpu::ComputePipeline>,
    params: wgpu::Buffer,
    /// Three textures per job (base, intermediate, result); reused across frames.
    pool: Vec<[wgpu::Texture; 3]>,
}

const ENTRIES: [&str; 12] = [
    "blur",
    "goo_edge",
    "downsample",
    "upsample",
    "glow_combine",
    "shadow_shape",
    "over",
    "color_grade",
    "chroma",
    "grain",
    "vignette",
    "wave",
];

/// Parameter block: 8 × vec4 (the built-in effects read the first 4; a custom shader reads
/// all, the last 4 being where the layer is).
type Params = [f32; 32];

impl EffectRunner {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motioon-effects"),
            source: wgpu::ShaderSource::Wgsl(include_str!("effects.wgsl").into()),
        });
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motioon-effects"),
            entries: &[
                tex(0),
                tex(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(PARAM_BYTES),
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motioon-effects"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = ENTRIES
            .iter()
            .map(|&entry| {
                let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&pipeline_layout),
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                });
                (entry, pipeline)
            })
            .collect();
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motioon-effect-params"),
            size: PARAM_STRIDE * MAX_PASSES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            layout,
            pipelines,
            pipeline_layout,
            custom: std::collections::HashMap::new(),
            params,
            pool: Vec::new(),
        }
    }

    /// Textures of job `i` (created if missing or if the size changed).
    pub fn textures(
        &mut self,
        device: &wgpu::Device,
        i: usize,
        width: u32,
        height: u32,
    ) -> [wgpu::Texture; 3] {
        let make = |n| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(n),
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
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let fresh = || {
            [
                make("motioon-fx-a"),
                make("motioon-fx-b"),
                make("motioon-fx-c"),
            ]
        };
        while self.pool.len() <= i {
            self.pool.push(fresh());
        }
        if (self.pool[i][0].width(), self.pool[i][0].height()) != (width, height) {
            self.pool[i] = fresh();
        }
        self.pool[i].clone()
    }

    /// Applies the effects to the layer in the `base` texture; returns which texture holds the result.
    /// `t` = [base, scratch1, scratch2].
    pub fn apply(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        t: &[wgpu::Texture; 3],
        effects: &[GpuEffect],
    ) -> usize {
        let (w, h) = (t[0].width(), t[0].height());
        let size = [w as f32, h as f32, w as f32, h as f32];
        // Pass list: (input, auxiliary, output, entry point, parameters) — texture indices.
        let mut passes: Vec<(usize, usize, usize, Pipe, Params)> = Vec::new();
        let mut cur = 0usize;
        let others = |cur: usize| -> (usize, usize) {
            match cur {
                0 => (1, 2),
                1 => (2, 0),
                _ => (0, 1),
            }
        };
        let pack = |a: [f32; 4], b: [f32; 4], c: [f32; 4]| -> Params {
            let mut p = [0.0; 32];
            p[..4].copy_from_slice(&a);
            p[4..8].copy_from_slice(&b);
            p[8..12].copy_from_slice(&c);
            p[12..16].copy_from_slice(&size);
            p
        };
        for e in effects {
            let (x, y) = others(cur);
            match *e {
                GpuEffect::Blur { sigma } => {
                    if sigma < 0.3 {
                        continue;
                    }
                    blur_passes(&mut passes, (w, h), sigma, cur, x, cur);
                }
                GpuEffect::Glow {
                    sigma,
                    intensity,
                    tint,
                } => {
                    let sigma = sigma.max(0.5);
                    blur_passes(&mut passes, (w, h), sigma, cur, x, y);
                    let tint = tint.unwrap_or([0.0; 4]);
                    passes.push((
                        y,
                        cur,
                        x,
                        Pipe::B("glow_combine"),
                        pack([intensity, 0.0, 0.0, 0.0], tint, [0.0; 4]),
                    ));
                    cur = x;
                }
                GpuEffect::Goo { sigma, threshold } => {
                    blur_passes(&mut passes, (w, h), sigma.max(0.5), cur, y, x);
                    passes.push((
                        x,
                        cur,
                        y,
                        Pipe::B("goo_edge"),
                        pack([threshold, 0.0, 0.0, 0.0], [0.0; 4], [0.0; 4]),
                    ));
                    cur = y;
                }
                GpuEffect::Shadow {
                    color,
                    offset,
                    sigma,
                    opacity,
                } => {
                    passes.push((
                        cur,
                        cur,
                        x,
                        Pipe::B("shadow_shape"),
                        pack(color, [offset[0], offset[1], opacity, 0.0], [0.0; 4]),
                    ));
                    if sigma >= 0.3 {
                        blur_passes(&mut passes, (w, h), sigma, x, y, x);
                    }
                    passes.push((
                        x,
                        cur,
                        y,
                        Pipe::B("over"),
                        pack([0.0; 4], [0.0; 4], [0.0; 4]),
                    ));
                    cur = y;
                }
                GpuEffect::ColorGrade {
                    exposure,
                    contrast,
                    saturation,
                    hue,
                    temperature,
                } => {
                    passes.push((
                        cur,
                        cur,
                        x,
                        Pipe::B("color_grade"),
                        pack(
                            [exposure, contrast, saturation, hue],
                            [temperature, 0.0, 0.0, 0.0],
                            [0.0; 4],
                        ),
                    ));
                    cur = x;
                }
                GpuEffect::Chroma { offset } => {
                    passes.push((
                        cur,
                        cur,
                        x,
                        Pipe::B("chroma"),
                        pack([offset[0], offset[1], 0.0, 0.0], [0.0; 4], [0.0; 4]),
                    ));
                    cur = x;
                }
                GpuEffect::Grain {
                    amount,
                    size,
                    seed,
                    local,
                } => {
                    passes.push((
                        cur,
                        cur,
                        x,
                        Pipe::B("grain"),
                        pack([amount, size, seed, 0.0], split(local).0, split(local).1),
                    ));
                    cur = x;
                }
                GpuEffect::Vignette {
                    amount,
                    softness,
                    local,
                } => {
                    passes.push((
                        cur,
                        cur,
                        x,
                        Pipe::B("vignette"),
                        pack([amount, softness, 0.0, 0.0], split(local).0, split(local).1),
                    ));
                    cur = x;
                }
                GpuEffect::Custom {
                    key,
                    ref wgsl,
                    params,
                    time,
                    scale,
                    local,
                } => {
                    if !self.custom.contains_key(&key) {
                        if self.custom.len() > 32 {
                            self.custom.clear();
                        }
                        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                            label: Some("motioon-custom-effect"),
                            source: wgpu::ShaderSource::Wgsl(wgsl.to_string().into()),
                        });
                        let pipeline =
                            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                                label: Some("motioon-custom-effect"),
                                layout: Some(&self.pipeline_layout),
                                module: &module,
                                entry_point: Some("main"),
                                compilation_options: Default::default(),
                                cache: None,
                            });
                        self.custom.insert(key, pipeline);
                    }
                    let mut p = [0.0f32; 32];
                    p[..12].copy_from_slice(&params);
                    p[12..16].copy_from_slice(&[w as f32, h as f32, time, scale]);
                    p[16..].copy_from_slice(&local);
                    passes.push((cur, cur, x, Pipe::C(key), p));
                    cur = x;
                }
                GpuEffect::Wave {
                    amplitude,
                    wavelength,
                    phase,
                    angle,
                    local,
                } => {
                    passes.push((
                        cur,
                        cur,
                        x,
                        Pipe::B("wave"),
                        pack(
                            [amplitude, wavelength, phase, angle],
                            split(local).0,
                            split(local).1,
                        ),
                    ));
                    cur = x;
                }
            }
        }
        if passes.is_empty() {
            return 0;
        }
        let passes = &passes[..passes.len().min(MAX_PASSES as usize)];

        let mut bytes = vec![0u8; PARAM_STRIDE as usize * passes.len()];
        for (i, pass) in passes.iter().enumerate() {
            let src: &[u8] = bytemuck_slice(&pass.4);
            bytes[i * PARAM_STRIDE as usize..i * PARAM_STRIDE as usize + PARAM_BYTES as usize]
                .copy_from_slice(src);
        }
        queue.write_buffer(&self.params, 0, &bytes);

        let views: Vec<wgpu::TextureView> = t
            .iter()
            .map(|x| x.create_view(&Default::default()))
            .collect();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("motioon-effects"),
        });
        for (i, &(input, aux, output, pipe, params)) in passes.iter().enumerate() {
            let (entry, pipeline) = match pipe {
                Pipe::B(name) => (name, &self.pipelines[name]),
                Pipe::C(key) => ("custom", &self.custom[&key]),
            };
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(entry),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&views[input]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&views[aux]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&views[output]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.params,
                            offset: 0,
                            size: wgpu::BufferSize::new(PARAM_BYTES),
                        }),
                    },
                ],
            });
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(entry),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[(i as u64 * PARAM_STRIDE) as u32]);
            // Only the area the pass writes (a blur works on a smaller copy).
            let (dw, dh) = (params[12] as u32, params[13] as u32);
            pass.dispatch_workgroups(dw.div_ceil(8), dh.div_ceil(8), 1);
        }
        queue.submit([encoder.finish()]);
        passes.last().map_or(0, |p| p.2)
    }
}

/// How much smaller the copy a blur of `sigma` works on is. A wide blur has no fine detail
/// left: blurring a copy 1/k the size and scaling it back up looks the same, and its cost no
/// longer grows with the radius. The copy keeps a sigma of at least 4 pixels.
fn blur_shrink(sigma: f32) -> u32 {
    match sigma {
        s if s < 8.0 => 1,
        s if s < 16.0 => 2,
        s if s < 32.0 => 4,
        s if s < 64.0 => 8,
        _ => 16,
    }
}

/// The passes of a Gaussian blur of the texture `src`, with `tmp` as scratch; the result is
/// in `out` (which may be `src`: it is not read again once the smaller copy is made).
fn blur_passes(
    passes: &mut Vec<(usize, usize, usize, Pipe, Params)>,
    (w, h): (u32, u32),
    sigma: f32,
    src: usize,
    tmp: usize,
    out: usize,
) {
    let full = [w as f32, h as f32];
    let pass = |a: [f32; 4], dst: [f32; 2], from: [f32; 2]| -> Params {
        let mut p = [0.0; 32];
        p[..4].copy_from_slice(&a);
        p[12..14].copy_from_slice(&dst);
        p[14..16].copy_from_slice(&from);
        p
    };
    let k = blur_shrink(sigma);
    if k == 1 {
        passes.push((
            src,
            src,
            tmp,
            Pipe::B("blur"),
            pass([sigma, 0.0, 1.0, 0.0], full, full),
        ));
        passes.push((
            tmp,
            tmp,
            out,
            Pipe::B("blur"),
            pass([sigma, 0.0, 0.0, 1.0], full, full),
        ));
        return;
    }
    let kf = k as f32;
    let small = [w.div_ceil(k) as f32, h.div_ceil(k) as f32];
    // Averaging k×k pixels and scaling back up blur a little themselves (variances of
    // (k²−1)/12 and about k²/6): the blur in between is that much narrower.
    let own = (kf * kf - 1.0) / 12.0 + kf * kf / 6.0;
    let sigma = (sigma * sigma - own).max(1.0).sqrt() / kf;
    // The small copy sits in the top-left corner of the same textures.
    passes.push((
        src,
        src,
        tmp,
        Pipe::B("downsample"),
        pass([kf, 0.0, 0.0, 0.0], small, full),
    ));
    passes.push((
        tmp,
        tmp,
        out,
        Pipe::B("blur"),
        pass([sigma, 0.0, 1.0, 0.0], small, small),
    ));
    passes.push((
        out,
        out,
        tmp,
        Pipe::B("blur"),
        pass([sigma, 0.0, 0.0, 1.0], small, small),
    ));
    passes.push((
        tmp,
        tmp,
        out,
        Pipe::B("upsample"),
        pass([kf, 0.0, 0.0, 0.0], full, small),
    ));
}

/// The pass's pipeline: a built-in entry point or a custom shader.
#[derive(Clone, Copy)]
enum Pipe {
    B(&'static str),
    C(u64),
}

/// Uniform dynamic offset alignment (256) and maximum number of passes.
const PARAM_STRIDE: u64 = 256;
/// The bytes of one pass's parameter block.
const PARAM_BYTES: u64 = std::mem::size_of::<Params>() as u64;
const MAX_PASSES: u64 = 64;

fn bytemuck_slice(p: &Params) -> &[u8] {
    // SAFETY: an f32 array with suitable alignment; only a read-only byte view.
    unsafe { std::slice::from_raw_parts(p.as_ptr().cast::<u8>(), std::mem::size_of::<Params>()) }
}

/// The b and c uniform rows of an effect in the layer's coordinates.
fn split(local: [f32; 8]) -> ([f32; 4], [f32; 4]) {
    (
        [local[0], local[1], local[2], local[3]],
        [local[4], local[5], local[6], local[7]],
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_effects_shader_is_valid_and_has_every_entry_point() {
        let source = include_str!("effects.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{e:?}"));
        for entry in super::ENTRIES {
            assert!(
                module.entry_points.iter().any(|e| e.name == entry),
                "{entry} is not in effects.wgsl"
            );
        }
    }
}
