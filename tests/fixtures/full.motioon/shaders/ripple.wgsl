// @param strength 0.6 0 1
// @param speed 2
fn effect(pos: vec2<f32>) -> vec4<f32> {
    let c = size() * 0.5;
    let d = distance(pos, c);
    let w = sin(d * 0.06 / scale() - time() * speed() * 6.0) * 14.0 * strength() * scale();
    let dir = normalize(pos - c + vec2<f32>(0.001));
    let col = sample(pos + dir * w);
    return vec4<f32>(col.rgb * (1.0 + 0.25 * sin(d * 0.06 / scale())), col.a);
}
