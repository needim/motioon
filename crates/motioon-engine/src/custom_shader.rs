//! WGSL effects written by the user / AI.
//!
//! Contract: the source defines `fn effect(pos: vec2<f32>) -> vec4<f32>`. `pos` is the pixel
//! center; the returned color is **premultiplied**. Parameters are declared in the header:
//!
//! ```wgsl
//! // @param strength 0.5 0 1
//! // @param speed 1 0 10
//! fn effect(pos: vec2<f32>) -> vec4<f32> {
//!     let wobble = sin(pos.y * 0.05 + time() * speed()) * 20.0 * strength();
//!     return sample(pos + vec2<f32>(wobble, 0.0));
//! }
//! ```
//!
//! Built-in helpers: `sample(pos)` (bilinear, premultiplied), `texel(vec2<i32>)`,
//! `size()` (pixels), `time()` (layer-local seconds), `scale()` (project pixel → render
//! pixel; with the effect in the layer's space, layer unit → render pixel),
//! `layer_pos(pos)` (where a pixel is on the layer's own box, in its units), `area_pos(p)`
//! (back from the layer to the pixel, for `sample`), `layer_size()` (the layer's box) and a
//! function with the same name for each parameter. User code is placed at the
//! start of the source, so line numbers in validation errors match the written code.

/// Maximum number of parameters (the 3 × vec4 of the uniform block).
pub const MAX_PARAMS: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub struct ShaderParam {
    pub name: String,
    pub default: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct BuiltShader {
    /// Complete WGSL, ready to compile.
    pub wgsl: String,
    pub params: Vec<ShaderParam>,
}

const RESERVED: &[&str] = &[
    "sample",
    "texel",
    "size",
    "time",
    "scale",
    "layer_pos",
    "area_pos",
    "layer_size",
    "effect",
    "main",
    "premul",
    "unpremul",
    "src",
    "dst",
    "P",
    "Params",
];

/// Reads `// @param name default [min max]` lines.
pub fn parse_params(source: &str) -> Result<Vec<ShaderParam>, String> {
    let mut out: Vec<ShaderParam> = Vec::new();
    for (i, line) in source.lines().enumerate() {
        let Some(rest) = line.trim().strip_prefix("//") else {
            continue;
        };
        let Some(rest) = rest.trim().strip_prefix("@param") else {
            continue;
        };
        let parts: Vec<&str> = rest.split_whitespace().collect();
        let err = |m: &str| {
            format!(
                "line {}: {m} (format: // @param name default [min max])",
                i + 1
            )
        };
        let name = parts.first().ok_or_else(|| err("missing parameter name"))?;
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || name.chars().next().is_none_or(|c| c.is_ascii_digit())
        {
            return Err(err(&format!("'{name}' is not a valid name")));
        }
        if RESERVED.contains(name) {
            return Err(err(&format!(
                "'{name}' is a reserved name (reserved: {})",
                RESERVED.join(", ")
            )));
        }
        if out.iter().any(|p| p.name == *name) {
            return Err(err(&format!("'{name}' is defined twice")));
        }
        let num = |k: usize| -> Result<Option<f64>, String> {
            parts
                .get(k)
                .map(|v| {
                    v.parse::<f64>()
                        .map_err(|_| err(&format!("'{v}' is not a number")))
                })
                .transpose()
        };
        out.push(ShaderParam {
            name: name.to_string(),
            default: num(1)?.unwrap_or(0.0),
            min: num(2)?,
            max: num(3)?,
        });
    }
    if out.len() > MAX_PARAMS {
        return Err(format!(
            "at most {MAX_PARAMS} parameters are allowed ({} defined)",
            out.len()
        ));
    }
    Ok(out)
}

/// The project's custom shader `name`, read from its file in the bundle at `root` and built;
/// the error says what is wrong (a missing file, one that cannot be read, or WGSL that does not
/// compile, with lines).
pub fn load(root: &std::path::Path, name: &str) -> Result<BuiltShader, String> {
    let path = motioon_model::bundle::shader_path(root, name)?;
    let file = motioon_model::bundle::shader_file(name);
    let source = std::fs::read_to_string(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("shader '{name}' not found ({file})"),
        _ => format!("shader '{name}' could not be read ({file}): {e}"),
    })?;
    build(&source)
}

/// Why a shader was not saved ([`save`]).
#[derive(Debug)]
pub enum SaveError {
    /// The name has no file in `shaders/` ([`motioon_model::bundle::shader_path`]).
    Name(&'static str),
    /// The code does not compile: the compiler's message, with lines.
    Code(String),
    /// The file could not be written.
    Write(std::io::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::Name(e) => f.write_str(e),
            SaveError::Code(e) => f.write_str(e),
            SaveError::Write(e) => write!(f, "{e}"),
        }
    }
}

/// Writes `source` as the project's custom shader `name` in the bundle at `root`, if it
/// compiles: `shaders/` made when needed, the file replaced whole (never half written).
/// Nothing is written when it does not compile.
pub fn save(root: &std::path::Path, name: &str, source: &str) -> Result<BuiltShader, SaveError> {
    let path = motioon_model::bundle::shader_path(root, name).map_err(SaveError::Name)?;
    let built = build(source).map_err(SaveError::Code)?;
    std::fs::create_dir_all(root.join(motioon_model::bundle::SHADERS_DIR))
        .and_then(|_| motioon_model::bundle::write_atomic(&path, source))
        .map_err(SaveError::Write)?;
    Ok(built)
}

/// Turns the source into complete WGSL and validates it with naga. The error text has line numbers and is readable.
pub fn build(source: &str) -> Result<BuiltShader, String> {
    let params = parse_params(source)?;
    if !source.contains("fn effect") {
        return Err("the source must define `fn effect(pos: vec2<f32>) -> vec4<f32>`".into());
    }
    let mut wgsl = String::with_capacity(source.len() + 2048);
    wgsl.push_str(source);
    wgsl.push_str("\n\n// ---- motioon (generated) ----\n");
    wgsl.push_str(PRELUDE);
    for (i, p) in params.iter().enumerate() {
        wgsl.push_str(&format!(
            "fn {}() -> f32 {{ return P.v[{}][{}]; }}\n",
            p.name,
            i / 4,
            i % 4
        ));
    }
    let module = naga::front::wgsl::parse_str(&wgsl).map_err(|e| trim(e.emit_to_string(&wgsl)))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|e| {
        let text = trim(e.emit_to_string(&wgsl));
        match fragment_only(source) {
            Some(used) => format!(
                "`{used}` works only in fragment shaders, and an effect runs as a compute shader: \
                 for a soft edge use a width in pixels times scale() (smoothstep(0.0, scale(), d)), \
                 for a texture read sample(pos)\n{text}"
            ),
            None => text,
        }
    })?;
    let ok = module.functions.iter().any(|(_, f)| {
        f.name.as_deref() == Some("effect") && f.arguments.len() == 1 && f.result.is_some()
    });
    if !ok {
        return Err(
            "`fn effect(pos: vec2<f32>) -> vec4<f32>` not found or has a different signature"
                .into(),
        );
    }
    Ok(BuiltShader { wgsl, params })
}

/// A function of fragment shaders the source calls, which a compute shader can't.
fn fragment_only(source: &str) -> Option<&'static str> {
    ["fwidth", "dpdx", "dpdy", "textureSample", "discard"]
        .into_iter()
        .find(|name| source.contains(name))
}

/// Shortens the naga error text (no color codes; the first few lines are enough).
fn trim(s: String) -> String {
    s.lines().take(12).collect::<Vec<_>>().join("\n")
}

const PRELUDE: &str = r#"
struct Params {
    v: array<vec4<f32>, 3>,
    // xy: texture size, z: time, w: scale
    size: vec4<f32>,
    // Area pixel to layer: rows (xy, zw) and translation + the layer's box size.
    to_layer: vec4<f32>,
    to_layer_t: vec4<f32>,
    // Layer to area pixel: rows and translation.
    to_area: vec4<f32>,
    to_area_t: vec4<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var aux: texture_2d<f32>;
@group(0) @binding(2) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(3) var<uniform> P: Params;

fn size() -> vec2<f32> { return P.size.xy; }
fn time() -> f32 { return P.size.z; }
fn scale() -> f32 { return P.size.w; }
fn layer_pos(pos: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(dot(P.to_layer.xy, pos) + P.to_layer_t.x, dot(P.to_layer.zw, pos) + P.to_layer_t.y);
}
fn area_pos(q: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(dot(P.to_area.xy, q) + P.to_area_t.x, dot(P.to_area.zw, q) + P.to_area_t.y);
}
fn layer_size() -> vec2<f32> { return P.to_layer_t.zw; }

fn texel(q: vec2<i32>) -> vec4<f32> {
    let d = vec2<i32>(P.size.xy);
    if (q.x < 0 || q.y < 0 || q.x >= d.x || q.y >= d.y) {
        return vec4<f32>(0.0);
    }
    let c = textureLoad(src, q, 0);
    return vec4<f32>(c.rgb * c.a, c.a);
}

fn sample(pos: vec2<f32>) -> vec4<f32> {
    let q = pos - vec2<f32>(0.5);
    let i = vec2<i32>(floor(q));
    let f = q - floor(q);
    let a = texel(i);
    let b = texel(i + vec2<i32>(1, 0));
    let c = texel(i + vec2<i32>(0, 1));
    let d = texel(i + vec2<i32>(1, 1));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let d = vec2<u32>(P.size.xy);
    if (id.x >= d.x || id.y >= d.y) { return; }
    let c = clamp(effect(vec2<f32>(id.xy) + vec2<f32>(0.5)), vec4<f32>(0.0), vec4<f32>(1.0));
    var out = vec4<f32>(0.0);
    if (c.a > 0.0001) {
        out = vec4<f32>(clamp(c.rgb / c.a, vec3<f32>(0.0), vec3<f32>(1.0)), c.a);
    }
    textureStore(dst, vec2<i32>(id.xy), out);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fragment_only_function_is_refused_with_what_to_use_instead() {
        let err = build(
            "fn effect(pos: vec2<f32>) -> vec4<f32> {\n\
                 let w = fwidth(pos.x);\n\
                 return sample(pos) * w;\n\
             }",
        )
        .unwrap_err();
        assert!(
            err.contains("`fwidth` works only in fragment shaders"),
            "{err}"
        );
        assert!(err.contains("scale()"), "{err}");
    }

    #[test]
    fn a_parameter_named_like_a_helper_is_refused_with_the_reserved_names() {
        let err = parse_params("// @param layer_pos 1").unwrap_err();
        assert!(err.contains("'layer_pos' is a reserved name"), "{err}");
        assert!(err.contains("reserved: sample, texel"), "{err}");
        // The helpers compile in a shader that uses them.
        build(
            "fn effect(pos: vec2<f32>) -> vec4<f32> {\n\
                 let q = layer_pos(pos) / layer_size();\n\
                 return sample(area_pos(q * layer_size())) * scale();\n\
             }",
        )
        .unwrap();
    }

    #[test]
    fn a_shader_file_that_cannot_be_read_is_not_called_missing() {
        let root = std::env::temp_dir().join(format!("motioon-shader-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("shaders")).unwrap();
        assert!(load(&root, "gone").unwrap_err().contains("not found"));
        // Not UTF-8: there, but not readable as WGSL.
        std::fs::write(root.join("shaders/latin.wgsl"), [0x66, 0x6e, 0xe9, 0xff]).unwrap();
        let e = load(&root, "latin").unwrap_err();
        assert!(
            e.contains("could not be read") && !e.contains("not found"),
            "{e}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_shader_is_saved_only_when_it_compiles() {
        let root = std::env::temp_dir().join(format!("motioon-shader-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let good = "fn effect(pos: vec2<f32>) -> vec4<f32> {\n    return sample(pos);\n}\n";
        save(&root, "wave", good).unwrap();
        let file = root.join("shaders/wave.wgsl");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), good);
        assert!(matches!(
            save(&root, "wave", "fn nothing() {}"),
            Err(SaveError::Code(_))
        ));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), good);
        assert!(matches!(
            save(&root, "../wave", good),
            Err(SaveError::Name(_))
        ));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn builds_valid_shader_and_reports_errors_with_user_lines() {
        let src = "// @param strength 0.5 0 1\n// @param speed 2\nfn effect(pos: vec2<f32>) -> vec4<f32> {\n    let w = sin(pos.y * 0.05 + time() * speed()) * 20.0 * strength();\n    return sample(pos + vec2<f32>(w, 0.0));\n}\n";
        let b = build(src).unwrap();
        assert_eq!(b.params.len(), 2);
        assert_eq!(
            b.params[0],
            ShaderParam {
                name: "strength".into(),
                default: 0.5,
                min: Some(0.0),
                max: Some(1.0)
            }
        );

        let bad = "fn effect(pos: vec2<f32>) -> vec4<f32> {\n    return sample(pos) * undefined_thing;\n}\n";
        let e = build(bad).unwrap_err();
        assert!(e.contains("undefined_thing") && e.contains(":2:"), "{e}");

        assert!(build("fn nope() {}").unwrap_err().contains("fn effect"));
        assert!(
            parse_params("// @param time 1")
                .unwrap_err()
                .contains("reserved")
        );
    }
}
