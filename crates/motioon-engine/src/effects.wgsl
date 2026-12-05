// motioon layer effects (compute).
//
// Textures are Rgba8Unorm, sRGB-encoded, with straight alpha — that is what vello outputs.
//
// Effects that mix pixels (blur, glow, shadow, chroma, wave) work in linear light with
// premultiplied alpha: `texel` / `sample` decode on reading, `store` encodes on writing. Mixing
// sRGB values directly darkens blurred edges and dulls glows. The sRGB encoding of the 8-bit
// textures between passes keeps the precision in the dark tones.
// Effects that only change a pixel's own color (color grade, grain, vignette) work on the
// encoded values, where their controls are perceptually even.

struct Params {
    a: vec4<f32>,
    b: vec4<f32>,
    c: vec4<f32>,
    // xy: size of the area written, zw: size of the area read (a blur works on a smaller
    // copy in the top-left corner of the textures)
    size: vec4<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var aux: texture_2d<f32>;
@group(0) @binding(2) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(3) var<uniform> p: Params;

fn premul(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, c.a);
}

fn unpremul(c: vec4<f32>) -> vec4<f32> {
    if (c.a <= 0.0001) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(clamp(c.rgb / c.a, vec3<f32>(0.0), vec3<f32>(1.0)), clamp(c.a, 0.0, 1.0));
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn dims() -> vec2<i32> {
    return vec2<i32>(i32(p.size.x), i32(p.size.y));
}

fn src_dims() -> vec2<i32> {
    return vec2<i32>(i32(p.size.z), i32(p.size.w));
}

// Linear light, premultiplied; transparent outside the bounds.
fn texel(t: texture_2d<f32>, q: vec2<i32>) -> vec4<f32> {
    let d = src_dims();
    if (q.x < 0 || q.y < 0 || q.x >= d.x || q.y >= d.y) {
        return vec4<f32>(0.0);
    }
    let c = textureLoad(t, q, 0);
    return premul(vec4<f32>(to_linear(c.rgb), c.a));
}

// Bilinear sampling (linear light, premultiplied), pixel-centered coordinates.
fn sample(t: texture_2d<f32>, pos: vec2<f32>) -> vec4<f32> {
    let q = pos - vec2<f32>(0.5);
    let i = vec2<i32>(floor(q));
    let f = q - floor(q);
    let a = texel(t, i);
    let b = texel(t, i + vec2<i32>(1, 0));
    let c = texel(t, i + vec2<i32>(0, 1));
    let d = texel(t, i + vec2<i32>(1, 1));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

fn inside(id: vec3<u32>) -> bool {
    let d = dims();
    return i32(id.x) < d.x && i32(id.y) < d.y;
}

// `c`: linear light, premultiplied.
fn store(id: vec3<u32>, c: vec4<f32>) {
    let u = unpremul(c);
    textureStore(dst, vec2<i32>(id.xy), vec4<f32>(to_srgb(u.rgb), u.a));
}

// a.x = sigma, a.zw = direction (1,0) or (0,1)
@compute @workgroup_size(8, 8)
fn blur(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    let sigma = max(p.a.x, 0.001);
    let dir = vec2<i32>(i32(p.a.z), i32(p.a.w));
    let radius = i32(ceil(sigma * 3.0));
    // For very large radii the step is enlarged (at most ~96 samples).
    let step = max(1, radius / 48);
    var acc = vec4<f32>(0.0);
    var wsum = 0.0;
    let here = vec2<i32>(id.xy);
    for (var i = -radius; i <= radius; i = i + step) {
        let w = exp(-f32(i * i) / (2.0 * sigma * sigma));
        acc = acc + texel(src, here + dir * i) * w;
        wsum = wsum + w;
    }
    store(id, acc / wsum);
}

// A copy 1/k the size (a.x = k): each pixel is the average of k×k.
@compute @workgroup_size(8, 8)
fn downsample(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    let k = i32(p.a.x);
    let corner = vec2<i32>(id.xy) * k;
    var acc = vec4<f32>(0.0);
    for (var y = 0; y < k; y = y + 1) {
        for (var x = 0; x < k; x = x + 1) {
            acc = acc + texel(src, corner + vec2<i32>(x, y));
        }
    }
    store(id, acc / f32(k * k));
}

// Back to full size from the copy 1/k the size (a.x = k).
@compute @workgroup_size(8, 8)
fn upsample(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    store(id, sample(src, (vec2<f32>(id.xy) + vec2<f32>(0.5)) / p.a.x));
}

// src: blurred copy, aux: original. a.x = intensity, b = tint color (if b.a > 0).
@compute @workgroup_size(8, 8)
fn glow_combine(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    let q = vec2<i32>(id.xy);
    let orig = texel(aux, q);
    var g = texel(src, q);
    if (p.b.a > 0.0) {
        g = vec4<f32>(to_linear(p.b.rgb) * g.a, g.a);
    }
    let add = g * p.a.x;
    store(id, vec4<f32>(orig.rgb + add.rgb, clamp(orig.a + add.a * (1.0 - orig.a), 0.0, 1.0)));
}

// src: blurred copy, aux: original. a.x = threshold: where the blur is that opaque becomes a
// hard (one pixel soft) edge, so shapes whose blurs meet melt into one. The color is the
// blurred color, so where two colors meet they flow into each other.
@compute @workgroup_size(8, 8)
fn goo_edge(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    let q = vec2<i32>(id.xy);
    let g = texel(src, q);
    let width = max(fwidth_free(q), 0.02);
    let alpha = smoothstep(p.a.x - width, p.a.x + width, g.a);
    let color = select(vec3<f32>(0.0), g.rgb / g.a, g.a > 0.0001);
    store(id, vec4<f32>(color * alpha, alpha));
}

// How fast the blurred alpha changes around a pixel: the width of a one-pixel edge (compute
// shaders have no derivatives).
fn fwidth_free(q: vec2<i32>) -> f32 {
    let dx = abs(texel(src, q + vec2<i32>(1, 0)).a - texel(src, q - vec2<i32>(1, 0)).a) * 0.5;
    let dy = abs(texel(src, q + vec2<i32>(0, 1)).a - texel(src, q - vec2<i32>(0, 1)).a) * 0.5;
    return dx + dy;
}

// Shadow shape: color (a), offset (b.xy), opacity (b.z).
@compute @workgroup_size(8, 8)
fn shadow_shape(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    let pos = vec2<f32>(id.xy) + vec2<f32>(0.5) - p.b.xy;
    let alpha = sample(src, pos).a * p.a.a * p.b.z;
    store(id, vec4<f32>(to_linear(p.a.rgb) * alpha, alpha));
}

// src: blurred shadow, aux: original → original on top of the shadow.
@compute @workgroup_size(8, 8)
fn over(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    let q = vec2<i32>(id.xy);
    let top = texel(aux, q);
    let below = texel(src, q);
    store(id, top + below * (1.0 - top.a));
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn hue_rotate(c: vec3<f32>, deg: f32) -> vec3<f32> {
    // Rotation in YIQ space.
    let a = radians(deg);
    let y = dot(c, vec3<f32>(0.299, 0.587, 0.114));
    let i = dot(c, vec3<f32>(0.596, -0.274, -0.322));
    let qq = dot(c, vec3<f32>(0.211, -0.523, 0.312));
    let i2 = i * cos(a) - qq * sin(a);
    let q2 = i * sin(a) + qq * cos(a);
    return vec3<f32>(
        y + 0.956 * i2 + 0.621 * q2,
        y - 0.272 * i2 - 0.647 * q2,
        y - 1.106 * i2 + 1.703 * q2,
    );
}

// a: exposure, contrast, saturation, hue; b.x: temperature
@compute @workgroup_size(8, 8)
fn color_grade(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    let c0 = textureLoad(src, vec2<i32>(id.xy), 0);
    var c = c0.rgb * exp2(p.a.x);
    c = (c - vec3<f32>(0.5)) * (1.0 + p.a.y) + vec3<f32>(0.5);
    c = mix(vec3<f32>(luma(c)), c, 1.0 + p.a.z);
    if (abs(p.a.w) > 0.01) {
        c = hue_rotate(c, p.a.w);
    }
    let temp = p.b.x;
    c = c * vec3<f32>(1.0 + 0.12 * temp, 1.0 + 0.02 * temp, 1.0 - 0.12 * temp);
    textureStore(dst, vec2<i32>(id.xy), vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), c0.a));
}

// a.xy: red channel shift (blue in the opposite direction)
@compute @workgroup_size(8, 8)
fn chroma(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    let pos = vec2<f32>(id.xy) + vec2<f32>(0.5);
    let r = sample(src, pos - p.a.xy);
    let g = sample(src, pos);
    let b = sample(src, pos + p.a.xy);
    store(id, vec4<f32>(r.r, g.g, b.b, max(max(r.a, g.a), b.a)));
}

fn hash(q: vec2<f32>) -> f32 {
    let h = dot(q, vec2<f32>(127.1, 311.7));
    return fract(sin(h) * 43758.5453);
}

// An effect in the layer's own coordinates (c.w = 1): b.xy, b.zw are the rows and c.xy the
// translation of the affine that takes a pixel of the area to where it is on the layer.
fn on_layer(pos: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(dot(p.b.xy, pos) + p.c.x, dot(p.b.zw, pos) + p.c.y);
}

// a.x: amount, a.y: grain size, a.z: seed; in the layer's coordinates (c.w = 1) the grain
// size is the layer's units.
@compute @workgroup_size(8, 8)
fn grain(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    let c = textureLoad(src, vec2<i32>(id.xy), 0);
    var cell = floor(vec2<f32>(id.xy) / max(p.a.y, 1.0));
    if (p.c.w > 0.5) {
        cell = floor(on_layer(vec2<f32>(id.xy) + vec2<f32>(0.5)) / max(p.a.y, 0.0001));
    }
    let n = hash(cell + vec2<f32>(p.a.z * 17.0, p.a.z * 31.0)) - 0.5;
    let rgb = clamp(c.rgb + vec3<f32>(n * p.a.x * 2.0), vec3<f32>(0.0), vec3<f32>(1.0));
    textureStore(dst, vec2<i32>(id.xy), vec4<f32>(rgb, c.a));
}

// a.x: amount, a.y: softness
@compute @workgroup_size(8, 8)
fn vignette(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    let c = textureLoad(src, vec2<i32>(id.xy), 0);
    var uv = (vec2<f32>(id.xy) + vec2<f32>(0.5)) / p.size.xy;
    // In the layer's coordinates the affine gives the place on its box, 0..1.
    if (p.c.w > 0.5) {
        uv = on_layer(vec2<f32>(id.xy) + vec2<f32>(0.5));
    }
    let d = length((uv - vec2<f32>(0.5)) * vec2<f32>(1.4142));
    let soft = clamp(p.a.y, 0.01, 1.0);
    let v = 1.0 - p.a.x * smoothstep(1.0 - soft, 1.0 + soft * 0.25, d);
    textureStore(dst, vec2<i32>(id.xy), vec4<f32>(c.rgb * v, c.a));
}

// a.x: amplitude, a.y: wavelength, a.z: phase (radians), a.w: angle (radians). In the
// layer's coordinates (c.w = 1) the wave is worked out on the layer: its phase at a pixel is
// dot(pos, b.xy) + c.x + a.z, and it moves the pixel by b.zw times its sine.
@compute @workgroup_size(8, 8)
fn wave(@builtin(global_invocation_id) id: vec3<u32>) {
    if (!inside(id)) { return; }
    let pos = vec2<f32>(id.xy) + vec2<f32>(0.5);
    if (p.c.w > 0.5) {
        let k = dot(pos, p.b.xy) + p.c.x + p.a.z;
        store(id, sample(src, pos + p.b.zw * sin(k)));
        return;
    }
    let along = vec2<f32>(sin(p.a.w), cos(p.a.w));
    let across = vec2<f32>(along.y, -along.x);
    let k = dot(pos, along) / max(p.a.y, 1.0) * 6.2831853 + p.a.z;
    store(id, sample(src, pos + across * sin(k) * p.a.x));
}
