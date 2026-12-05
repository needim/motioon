//! Tool parameters. The doc comments are the parameter descriptions the agents see.

use super::*;

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GetDocsArgs {
    #[schemars(description = crate::docs::topics_text())]
    pub topic: Option<String>,
    /// Only the parts that mention this ("anchor", "set_keyframe", "keep_pitch"), from the topic
    /// or, without one, from all of them: a short answer instead of the whole page. Several
    /// things at once, split by "|": "move_keyframes|copy_keyframes".
    #[serde(default)]
    pub find: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GetLayersArgs {
    /// Layer ids.
    #[serde(default)]
    pub ids: Vec<String>,
    /// Without ids: the layers of this composition, one line each (as list_layers).
    pub comp: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ListLayersArgs {
    /// The composition (default the main one).
    pub comp: Option<String>,
    /// Only layers showing at some moment from this time on ("100s").
    pub from: Option<String>,
    /// Only layers showing at some moment up to this time ("200s").
    pub to: Option<String>,
    /// Only layers of this kind: "text", "shape", "video", "audio", "image", "precomp",
    /// "captions", "particles", "null".
    pub kind: Option<String>,
    /// Only layers whose id, name or text contains this (case does not matter).
    pub find: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ApplyOpsArgs {
    /// Operations, applied in order and atomically. See get_docs(topic: "ops").
    pub ops: Vec<Value>,
    /// Validate only; do not change the document. Not needed before a fix: an applied edit
    /// says what is left and undo takes it back.
    #[serde(default)]
    pub dry_run: bool,
    /// Short description shown in the editor's undo history, e.g. "Add headline animation".
    pub label: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AddCaptionsArgs {
    /// The audio or video layer (in the main composition) whose speech becomes captions.
    /// Omitted or "all": all the sound of the main composition, mixed (several clips, one
    /// captions layer from 0s).
    pub layer: Option<String>,
    /// Speech language, e.g. "tr-TR", "en-US". Omitted or "auto": the user's languages are
    /// tried and the one that hears the most is kept.
    pub locale: Option<String>,
    /// pop (default), highlight, karaoke, box, reveal: how words are animated. A `look`
    /// sets this too.
    pub style: Option<String>,
    /// A ready-made look (font, size, colors, outline, animation, words per page): classic,
    /// bold, box, purple, karaoke, impact, neon, minimal, subtitle, typewriter, serif,
    /// comic, yellow, mono, retro.
    pub look: Option<String>,
    /// Where the captions sit in the safe area: bottom (default), middle, top.
    pub position: Option<String>,
    /// Hard-to-recognize names that appear in the speech (brand, product).
    #[serde(default)]
    pub hints: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AddVoiceoverArgs {
    /// What is said. Punctuation sets the pauses; write numbers and names as they are spoken.
    pub text: String,
    /// A voice by name (list_voices shows them): an ElevenLabs voice ("Sarah", or its id) or
    /// one of this Mac ("Samantha", "Yelda"). An unknown name is refused with the voices
    /// there are.
    pub voice: Option<String>,
    /// The language spoken ("tr", "en_GB"): picks a voice that speaks it when none is named.
    pub language: Option<String>,
    /// Words a minute (the voice's own pace if omitted; about 175 is normal, 80–400; ElevenLabs
    /// voices go from 0.7 to 1.2 times their pace).
    pub rate: Option<u32>,
    /// When it starts in the main composition ("1.5s"; default 0s).
    pub start: Option<String>,
    /// "elevenlabs" (the person's ElevenLabs account; natural voices, every word timed) or
    /// "mac" (a voice of this Mac, on device). Default: ElevenLabs when its integration is
    /// connected (list_integrations), else this Mac.
    pub engine: Option<String>,
    /// An ElevenLabs model: "eleven_multilingual_v2" (default, steadiest, 29 languages),
    /// "eleven_v3" (most expressive, takes audio tags like "[whispers]"),
    /// "eleven_flash_v2_5" (fastest, half the credits).
    pub model: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ListVoicesArgs {
    /// "elevenlabs" or "mac". Default: ElevenLabs when its integration is connected, else this
    /// Mac.
    pub engine: Option<String>,
    /// Only voices that speak this language ("tr", "en").
    pub language: Option<String>,
    /// Words in the name or description ("calm", "british", "narration").
    pub search: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GenerateSfxArgs {
    /// What it sounds like, as a sound designer would brief it: the source, the action, the
    /// space ("heavy wooden door creaks open in a stone hall").
    pub description: String,
    /// Composition time its sync point lands on: seconds (1.25), a time string ("1.25s") or a
    /// marker ("marker:<name>" / "marker:<1-based index>"). Default 0.
    pub at: Option<Value>,
    /// "onset" (default: the sound starts there), "peak" (its loudest moment) or "start" (the
    /// file's start).
    pub align: Option<String>,
    /// Seconds, 0.5 to 30; chosen from the description if omitted.
    pub duration: Option<f64>,
    /// Made to loop without a seam (ambience, a hum), and laid from `at` to the end of the
    /// composition.
    #[serde(rename = "loop", default)]
    pub looping: bool,
    /// 0..1: how literally the description is followed (default 0.3; higher is closer and
    /// less varied).
    pub influence: Option<f64>,
    /// Volume 0..1 (above boosts). Default 0.8.
    pub volume: Option<f64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CutSilencesArgs {
    /// The audio or video layer with the voice.
    pub layer: String,
    /// Cut the pauses (default true).
    pub silences: Option<bool>,
    /// Cut hesitations ("um", "uh", "eee", "ııı"; default false). Transcribes the voice.
    pub fillers: Option<bool>,
    /// More words to cut wherever they are said ("like", "şey"). Transcribes the voice.
    #[serde(default)]
    pub words: Vec<String>,
    /// The shortest pause that is cut, in seconds (default 0.5).
    pub min_silence: Option<f64>,
    /// Below this level (dBFS) is silence; by default it is found from the voice.
    pub threshold_db: Option<f32>,
    /// Seconds kept of each pause on both sides so words are not clipped (default 0.15).
    pub padding: Option<f64>,
    /// The spoken language ("tr-TR") for fillers and words; the user's by default.
    pub locale: Option<String>,
    /// Only say what would be cut; change nothing.
    #[serde(default)]
    pub preview: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct PinToSubjectArgs {
    /// The layer that follows (a text, sticker, shape…; not a child of another layer).
    pub layer: String,
    /// The video layer whose subject it follows (in the same composition).
    pub video: String,
    /// Which point of the subject: "center" (default), "top" (above a head) or "bottom".
    pub point: Option<String>,
    /// Pixels added to the followed point, [x, y] (e.g. [0, -80] to float above it).
    pub offset: Option<[f64; 2]>,
    /// Seconds between keyframes (default 0.2).
    pub step: Option<f64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct LoudnessArgs {
    /// The composition (default: the main one).
    pub comp: Option<String>,
    /// normalize_loudness: the loudness to reach in LUFS (default -14, where TikTok, Reels
    /// and YouTube play; -16 for podcasts and quieter platforms).
    pub target: Option<f64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct FindSpeakersArgs {
    /// The captions layer.
    pub layer: String,
    /// At most this many speakers (default 2, up to 4).
    pub speakers: Option<usize>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AskUserArgs {
    /// The question, short and plain ("Which opening should the video have?").
    pub question: String,
    /// 2–6 choices: a short label each, with an optional line saying what it means.
    #[serde(default)]
    pub choices: Vec<AskChoice>,
    /// The user may answer in their own words instead (default false).
    pub other: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AskChoice {
    pub label: String,
    pub detail: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct WriteShaderArgs {
    /// Shader name: lowercase letters, digits, '-' or '_' (saved as shaders/<name>.wgsl).
    pub name: String,
    /// WGSL source defining `fn effect(pos: vec2<f32>) -> vec4<f32>` plus `// @param` lines.
    pub code: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DeleteShaderArgs {
    /// Shader name (shaders/<name>.wgsl).
    pub name: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RunScriptArgs {
    /// JavaScript function body. Receives `project` (overview: formats, compositions, layers,
    /// brand, variables, assets) and `params`; must `return` an array of ops and/or layer objects.
    pub code: String,
    /// Passed to the script as `params`.
    #[serde(default, deserialize_with = "object_or_json_text")]
    pub params: Option<Value>,
    /// Seed for Math.random (default 1).
    pub seed: Option<u32>,
    /// Validate only; do not change the document.
    #[serde(default)]
    pub dry_run: bool,
    /// Undo label.
    pub label: Option<String>,
    /// Keep the script in the project under this id, so rerun_script can run it again with
    /// other params (a chart, a list, anything driven by data). Give the layers explicit ids.
    pub save_as: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RerunScriptArgs {
    /// The id the script was saved under (run_script save_as; listed in get_overview).
    pub id: String,
    /// New params (default: the ones of the last run).
    #[serde(default, deserialize_with = "object_or_json_text")]
    pub params: Option<Value>,
    /// New seed for Math.random (default: the one of the last run).
    pub seed: Option<u32>,
    /// New code for the script (default: the saved code). Kept only if this run succeeds.
    #[serde(default)]
    pub code: Option<String>,
    /// Validate only; do not change the document.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct OneLayerArgs {
    /// Layer id (in any composition).
    pub layer: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SplitLayerArgs {
    /// Layer id.
    pub layer: String,
    /// Where to cut, in the layer's composition, e.g. "1.5s": inside the layer's time.
    pub at: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct TrimLayerArgs {
    /// Layer id.
    pub layer: String,
    /// Move the layer's start here, e.g. "0.5s": later trims it, earlier extends it.
    pub start: Option<String>,
    /// Move the layer's end here, e.g. "3s": earlier trims it, later extends it.
    pub end: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct FitTextPathArgs {
    /// The text layer.
    pub layer: String,
    /// "top_arc" (the top half of a circle, a badge's top), "bottom_arc" (the bottom half, read
    /// upright inside), "circle" (all the way round) or "wave".
    pub shape: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SetAnchorArgs {
    /// Layer id.
    pub layer: String,
    /// Where the anchor goes in the layer's content box: [x, y] from 0 to 1 ([0.5, 1] is the
    /// bottom middle), or a name: "center", "top", "bottom", "left", "right", "top left",
    /// "top right", "bottom left", "bottom right".
    pub anchor: Value,
    /// The moment (from the layer's start) the layer stays put at, when its scale or rotation
    /// is animated, and whose keyframe an animated anchor gets; default when they settle.
    #[serde(default)]
    pub t: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ArrangeLayerArgs {
    /// Layer id.
    pub layer: String,
    /// "forward" (one up), "backward" (one down), "front" (on top of all) or "back" (under all).
    pub to: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RippleDeleteArgs {
    /// Layer ids to delete (one, or several back-to-back scenes).
    #[serde(deserialize_with = "strings_one")]
    #[schemars(with = "Vec<String>")]
    pub layers: Vec<String>,
}

/// `strings_or_one` where the list is required.
fn strings_one<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    strings_or_one(d).map(Option::unwrap_or_default)
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct LayerArgs {
    /// Layer id (in the main composition).
    pub layer: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ImportFileArgs {
    #[schemars(description = format!(
        "A file on this Mac: an image, a video or an audio file. \"~\" is the home folder; a \
         relative path is next to the project bundle. Must be in the project's folder or in {}.",
        crate::folders_text(crate::IMPORT_FOLDERS)
    ))]
    pub path: String,
    /// Also add a layer for it on top of the main composition: an image or video fitted to
    /// the canvas, or an audio layer (default false: only the asset is added).
    #[serde(default)]
    pub add_layer: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ListFontsArgs {
    /// Part of a family name, e.g. "serif", "mono", "helvetica". Without it the installed
    /// families are listed by name only.
    pub query: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ListAssetsArgs {
    /// Only this kind: "image", "video", "audio" or "font".
    pub kind: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ListPresetsArgs {
    /// One kind with what each preset does: "text", "effects", "particles", "formats",
    /// "safe_areas", "caption_looks", "caption_styles", "caption_entrances",
    /// "export", "easing", "blend_modes". Without it every kind with its names.
    pub kind: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct StepsArgs {
    /// How many steps (default 1). get_history lists them.
    pub steps: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AudioLevelsArgs {
    /// Audio layer, or a video layer with sound (in any composition).
    pub layer: String,
    /// Length of one measured slice, e.g. "250ms" (default: the layer split in about 60).
    pub step: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UrlArgs {
    /// http(s) URL, e.g. "https://example.com".
    pub url: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ImportUrlArgs {
    /// Image URL (PNG, JPEG, WebP, GIF, HEIC, AVIF, TIFF or SVG; an SVG stays a vector).
    pub url: String,
    /// Also add an image layer on top of the main composition, fitted to the canvas
    /// (default false: only the asset is added).
    #[serde(default)]
    pub add_layer: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AddFontArgs {
    /// Google Fonts family name, e.g. "Inter", "DM Serif Display".
    pub family: String,
    /// Weights to download (100..900). Default: every weight the family has, so any
    /// weight can be used afterwards. Give a list only to keep the project small.
    #[serde(default)]
    pub weights: Vec<u16>,
    /// Also download the italics.
    #[serde(default)]
    pub italic: bool,
    /// Also set this brand font role (e.g. "heading", "body") to the family; with
    /// `brand_weight` (default: the first weight).
    #[serde(default)]
    pub brand_role: Option<String>,
    #[serde(default)]
    pub brand_weight: Option<u16>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ReframeArgs {
    /// Video layer id (root layer of the main composition).
    pub layer: String,
    /// Target format id (usually not the first/primary format).
    pub format: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RenderFrameArgs {
    /// Composition id (default: the main composition). Use the composition you edited.
    pub comp: Option<String>,
    /// Composition time, e.g. "1.5s".
    pub at: String,
    /// Resolution multiplier, 0.1–1. Default 0.5.
    pub scale: Option<f64>,
    /// Format id (default: the first format). Overrides of that format are applied. "all":
    /// every enabled format side by side in one image.
    pub format: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RenderComponentArgs {
    /// The component's id (list_components).
    pub id: String,
    /// Its time, e.g. "1.5s", or several for one image of those moments side by side
    /// (["0.2s", "0.6s", "1.6s"], labelled #1 t=… as a contact sheet). Default: two fifths in,
    /// where it is mostly in.
    pub at: Option<Moments>,
    /// One of its formats (default: its first one).
    pub format: Option<String>,
}

/// One moment, or several.
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Moments {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ExportVideoArgs {
    #[schemars(description = format!(
        "Output path (.mp4; .mov for ProRes). Relative paths are resolved next to the project \
         bundle. Must be in that folder or in {}. Default: \"<project>-<format>.mp4\" next to \
         the bundle.",
        crate::folders_text(crate::EXPORT_FOLDERS)
    ))]
    pub output: Option<String>,
    /// Format id (default: the first format). Overrides of that format are applied.
    pub format: Option<String>,
    /// Resolution multiplier of the format size, 0.25–2 (default 1).
    pub scale: Option<f64>,
    /// Frame rate: "24", "30", "60" or "30000/1001" (default "30").
    pub fps: Option<String>,
    /// Several formats in one call: format ids, or ["all"] (every format that is on). Writes
    /// one .mp4 per format,
    /// "<project>-<format>.mp4" in `folder` (a name already taken gets "-2", nothing is
    /// overwritten). Use instead of `format` and `output`.
    #[serde(default, deserialize_with = "strings_or_one")]
    #[schemars(with = "Option<Vec<String>>")]
    pub formats: Option<Vec<String>>,
    /// Folder for `formats` (same places as `output`). Default: next to the project bundle.
    pub folder: Option<String>,
    /// A ready-made export: "social" (9:16, 30 fps), "youtube" (16:9), "feed" (4:5 or 1:1),
    /// "smooth" (60 fps), "review" (half size, small file), "master" (twice the size). It
    /// picks the format of that shape and sets scale, fps and quality; values given win.
    pub preset: Option<String>,
    /// "h264" (default, plays everywhere), "hevc" (about half the size; Apple devices, most
    /// phones) or "prores4444" (a .mov with transparency: the composition's background is
    /// left out, for putting the video over other footage in an editing program; large).
    pub codec: Option<String>,
}

/// A list of strings as agents send it: an array, one string, "a,b", or an array written as
/// JSON text.
fn strings_or_one<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    use serde::de::Error;
    let list = |v: Value| -> Result<Vec<String>, D::Error> {
        match v {
            Value::Array(items) => items
                .into_iter()
                .map(|i| match i {
                    Value::String(s) => Ok(s.trim().to_string()),
                    other => Err(D::Error::custom(format!(
                        "expected a format id, got {other}"
                    ))),
                })
                .collect(),
            Value::String(s) => Ok(s
                .split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect()),
            other => Err(D::Error::custom(format!(
                "expected format ids, got {other}"
            ))),
        }
    };
    Ok(match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim_start().starts_with('[') => {
            Some(list(serde_json::from_str(&s).map_err(D::Error::custom)?)?)
        }
        Some(v) => Some(list(v)?),
    })
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ExportCaptionsArgs {
    /// The captions layer.
    pub layer: String,
    /// Output .srt path, in the same places as export_video's `output`. Default:
    /// "<project>-<layer>.srt" next to the project bundle.
    pub output: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ContactSheetArgs {
    /// Composition id (default: the main composition). Use the composition you edited.
    pub comp: Option<String>,
    /// Start time (default "0s").
    pub from: Option<String>,
    /// End time, inclusive (default: end of the composition).
    pub to: Option<String>,
    /// Number of frames, 2–24 (default 8).
    pub count: Option<u32>,
    /// Frames per row (default 4).
    pub columns: Option<u32>,
    /// Resolution multiplier per frame, 0.1–0.5 (default 0.25).
    pub scale: Option<f64>,
    /// Format id (default: the first format). "all": one row per enabled format, the same
    /// moments in each, in one image.
    pub format: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CheckBrandArgs {
    /// Composition id; omit to check every composition.
    pub comp: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CheckLayoutArgs {
    /// Composition id (default: the main composition). Checks that composition's layers.
    pub comp: Option<String>,
    /// Format id; omit to check every format.
    pub format: Option<String>,
    /// How many evenly spaced moments to check (default 10, max 40).
    pub samples: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SamplePropertiesArgs {
    /// Layer id.
    pub layer: String,
    /// Property paths, e.g. ["transform.position", "opacity", "transform.scale"].
    pub paths: Vec<String>,
    /// Start time in composition time (default: layer start).
    pub from: Option<String>,
    /// End time in composition time (default: from + 2s).
    pub to: Option<String>,
    /// Number of samples, 2–60 (default 11).
    pub count: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct WriteStoryboardArgs {
    /// The whole storyboard as markdown: a brief, then a "## " heading per scene (its length
    /// may follow the name: "## Hook · 2 s"), with what is seen and heard under it.
    pub text: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct EditStoryboardArgs {
    /// The text to replace, exactly as it is in the storyboard; it must be found once.
    #[serde(default)]
    pub old: Option<String>,
    /// What to put in its place ("" deletes it).
    #[serde(default)]
    pub new: Option<String>,
    /// Several changes at once, in order, as one undo step: [{"old": …, "new": …}, …].
    #[serde(default)]
    pub edits: Vec<StoryboardEdit>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct StoryboardEdit {
    pub old: String,
    pub new: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CheckCraftArgs {
    /// Composition id (default: the main composition).
    pub comp: Option<String>,
    /// The longest a frame may stay frozen ("1s"); default: the brief's Rhythm ("no hold
    /// longer than 1s"), else 1.2 s.
    pub max_still: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CheckStoryboardArgs {
    /// One scene, by its heading's name; without it every scene on the timeline.
    pub scene: Option<String>,
    /// Format id for the frames (default: the first format).
    pub format: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DesignColorArg {
    /// The role, bound with {"var": "brand.<id>"}: primary, accent, surface, ink…
    pub id: String,
    /// What a person calls it ("Acme red").
    pub name: Option<String>,
    /// "#rrggbb" or "#rrggbbaa".
    pub value: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DesignFontArg {
    /// The role, used as "font": {"brand": "<id>"}: display, heading, body, caption.
    pub id: String,
    pub family: String,
    /// Default 400.
    pub weight: Option<f32>,
    pub italic: Option<bool>,
    /// The role's type size in px where the format's shorter side is 1080 (a 9:16, 1:1 or
    /// 16:9 at full size), e.g. heading 110, body 48. Texts bind it with "size": {"var":
    /// "brand.<id>.size"}. Kept when not given.
    pub size: Option<f64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SetDesignSystemArgs {
    /// Colors to add, or to change when the id is already there.
    #[serde(default)]
    pub colors: Vec<DesignColorArg>,
    /// Type roles to add, or to change when the id is already there.
    #[serde(default)]
    pub fonts: Vec<DesignFontArg>,
    /// Ids of colors or type roles to take out.
    #[serde(default)]
    pub remove: Vec<String>,
    /// Motion tokens to set (only the fields given change).
    pub motion: Option<MotionArg>,
    /// Sound tokens to set (only the fields given change).
    pub sound: Option<SoundArg>,
    /// Which files of the workspace's media are the logo (only the fields given change; "" clears).
    /// set_logo does the same and also takes an asset or a file not yet in the media.
    pub logo: Option<LogoArg>,
    /// The brand's captions (only the fields given change; "" clears).
    pub captions: Option<CaptionsArg>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct LogoArg {
    /// The logo for light backgrounds: a file of the workspace's media (list_workspace_media).
    pub file: Option<String>,
    /// The logo for dark backgrounds.
    pub on_dark: Option<String>,
    /// Room kept clear around the logo, a share of its height on each side (0.25); 0 removes
    /// the rule. check_layout reports text and shapes inside it.
    pub clear_space: Option<f64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CaptionsArg {
    /// A caption look (list_presets caption_looks): classic, bold, box, minimal…
    pub look: Option<String>,
    /// bottom, middle or top.
    pub position: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct WriteGuidelinesArgs {
    /// The brand's rules as markdown: voice and tone, what never to do, how the logo is used.
    pub text: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SetWorkspaceInfoArgs {
    pub name: Option<String>,
    /// The brand's site and social pages (replaces the list).
    pub links: Option<Vec<String>>,
    /// A few lines about the brand: what it makes, for whom.
    pub about: Option<String>,
    pub audience: Option<String>,
    /// Where its videos are posted (replaces the list).
    pub platforms: Option<Vec<String>>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CreateProjectArgs {
    /// The project's name; its folder is named after it.
    pub name: String,
    /// Formats by preset id (list_presets formats), the first the main one (default ["16x9"]).
    #[serde(default)]
    pub formats: Vec<String>,
    /// Length of the main composition in seconds (default 15).
    pub seconds: Option<f64>,
    /// A first storyboard, as write_storyboard takes it.
    pub storyboard: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct MotionArg {
    /// An easing name for things that move (easeOutCubic, easeOutBack…).
    pub easing: Option<String>,
    /// How long something takes to come in, in seconds.
    pub enter: Option<f64>,
    /// How long something takes to go, in seconds.
    pub exit: Option<f64>,
    /// The text animation preset the brand uses (rise_by_word, pop_by_char, typewriter…;
    /// list_presets text).
    pub text_animation: Option<String>,
    /// How scenes change, in words ("hard cuts on the beat", "quick fades"): the default for
    /// scene changes, not a rule for every element.
    pub transition: Option<String>,
    /// How the brand moves, in words: its character ("snappy and physical: shapes morph into
    /// the next thing and pop on springs; nothing dissolves"). The other fields are its base
    /// timing; moves vary within it.
    pub personality: Option<String>,
    /// Moves the brand never uses ("crossfades", "glows", "typewriter text"); replaces the
    /// list. Every video's Banned line starts from it, and check_brand names a banned
    /// transition.
    pub banned: Option<Vec<String>>,
    #[schemars(description = format!(
        "Per-role settings: {}. A null entry clears a role.",
        motioon_model::names::options(motioon_model::motion::MotionRole::NAMES)
    ))]
    pub roles: Option<std::collections::BTreeMap<String, Option<MotionRoleArg>>>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct MotionRoleArg {
    pub enter: Option<f64>,
    pub exit: Option<f64>,
    pub easing: Option<String>,
    pub overshoot: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SoundArg {
    /// The sound effect for a cut or a move, described for generate_sfx ("short airy whoosh").
    pub whoosh: Option<String>,
    /// The sound effect for something appearing, described for generate_sfx ("soft UI pop").
    pub pop: Option<String>,
    /// The brand's music, in words.
    pub music: Option<String>,
    /// How loud a finished video is, in LUFS (-14 for social).
    pub loudness: Option<f64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ListWorkspaceMediaArgs {
    /// Words that must all be in a file's name, description or tags ("dark logo").
    pub query: Option<String>,
    /// "image", "video", "audio" or "font".
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ImportWorkspaceMediaUrlArgs {
    /// A public http(s) URL of an image, video or audio file, or of a ZIP of brand assets
    /// (inspect_website lists a site's media and archives).
    pub url: String,
    /// What is in it, for finding it later ("Official brand assets"); each file's description
    /// also says where it came from.
    #[serde(default)]
    pub description: String,
    /// Words to find the files by ("brand", "logo"), given to every file imported.
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AddWorkspaceFontArgs {
    /// The family, e.g. "Poppins": this project's font files of that family, or else the
    /// whole family from Google Fonts.
    pub family: String,
    /// Fetched from Google Fonts: the italics too.
    #[serde(default)]
    pub italic: bool,
    /// What it is for ("our heading and body font"); without one each file is "The X font.".
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UseWorkspaceFontArgs {
    /// The family, e.g. "Poppins", as its files in the workspace's media name it.
    pub family: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AddWorkspaceMediaArgs {
    #[schemars(description = format!(
        "A file on this Mac (in the project's folder or {}), or the id of an asset of this \
         project.",
        crate::folders_text(crate::IMPORT_FOLDERS)
    ))]
    pub source: String,
    /// What is in it, for finding it later ("the logo, white, for dark backgrounds").
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SetLogoArgs {
    /// The logo for light backgrounds (the usual one): a file of the workspace's media
    /// (list_workspace_media), the id of an image asset of this project (import_url brings one
    /// from a site), or an image file on this Mac. "" removes it; leave it out to keep it.
    pub file: Option<String>,
    /// The logo for dark backgrounds (often a white version), given the same ways.
    pub on_dark: Option<String>,
    /// Room kept clear around the logo, a share of its height on each side (0.25); 0 removes
    /// the rule. check_layout reports text and shapes inside it.
    pub clear_space: Option<f64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RemoveWorkspaceMediaArgs {
    /// The file's name in the workspace's media (list_workspace_media).
    pub file: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DescribeWorkspaceMediaArgs {
    /// The file's name in the workspace's media (list_workspace_media).
    pub file: String,
    pub description: Option<String>,
    /// Replaces its tags.
    pub tags: Option<Vec<String>>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UseWorkspaceMediaArgs {
    /// The file's name in the workspace's media (list_workspace_media).
    pub file: String,
    /// Also add a layer for it on top of the main composition (default false).
    #[serde(default)]
    pub add_layer: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ListLibraryArgs {
    /// "component", "skill" or "generator" (default all).
    pub kind: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ForkFromLibraryArgs {
    /// The library item's id ("lower-third", "product-launch").
    pub id: String,
    /// Bring the workspace's copy to the library's newer version, keeping the workspace's own
    /// changes where the library did not change the same thing.
    #[serde(default)]
    pub update: bool,
    /// With `update`: take the library's version as it is, dropping the workspace's changes
    /// (one undo step brings them back).
    #[serde(default)]
    pub discard_changes: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UseComponentArgs {
    /// A workspace component's id (list_components) or the app library's (list_library).
    pub id: String,
    /// The composition to put it in (default the main one).
    pub comp: Option<String>,
    /// When it starts ("2.5s", default 0s).
    pub start: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SaveComponentArgs {
    /// The new component's id (lower-case, digits and -).
    pub id: String,
    /// A composition of this project (a precomp's) that becomes the component.
    pub comp: String,
    pub name: Option<String>,
    /// What it is for and how to use it, for the agents that use it later.
    #[serde(default)]
    pub about: String,
    /// Replace the workspace's component with this id (every project showing it live follows).
    #[serde(default)]
    pub update: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DetachComponentArgs {
    /// The composition that shows a workspace component live (get_overview marks it).
    pub comp: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GetSkillArgs {
    /// The skill's id (list_skills).
    pub id: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct WriteSkillArgs {
    /// The skill's id (lower-case, digits and -): a new one, or one to rewrite.
    pub id: String,
    /// The whole SKILL.md: a frontmatter with name and description, then the way of working
    /// in markdown (scenes in order, what to ask first, how to build).
    pub text: String,
    /// Its generator (`generator.js`, kept beside SKILL.md): a run_script body for the parts
    /// of the skill that are mechanical (it gets `project` and `params`, returns operations or
    /// layers), run with use_generator as "skill:<id>". "" removes it; left out, it stays.
    pub generator: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DeleteVersionArgs {
    /// The version's id, as list_versions gives it ("20261113-090000").
    pub id: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RenameArgs {
    /// The new name, as people read it ("Launch teaser").
    pub name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ReferenceArgs {
    pub id: String,
    pub source: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct InspectReferenceArgs {
    pub id: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub count: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GeneratorNameArgs {
    pub id: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UseGeneratorArgs {
    pub id: String,
    pub save_as: String,
    #[serde(default, deserialize_with = "object_or_json_text")]
    pub params: Option<Value>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RenderTransitionsArgs {
    /// Composition id (default: the main composition). Use the composition you edited.
    pub comp: Option<String>,
    /// Format id (default: the first format).
    pub format: Option<String>,
    /// The moments to show ("2.4s"). Default: where each scene after the first begins, or,
    /// without scenes, where layers come in or go with a transition.
    pub at: Option<Vec<String>>,
    /// Resolution multiplier per frame, 0.1–0.5 (default 0.25).
    pub scale: Option<f64>,
}

#[derive(Clone, Default, Deserialize, schemars::JsonSchema)]
pub struct MotionReviewArgs {
    pub comp: Option<String>,
    pub formats: Option<Vec<String>>,
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SaveSceneComponentArgs {
    pub id: String,
    pub scene: String,
    pub comp: Option<String>,
    pub name: Option<String>,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub update: bool,
    #[serde(default)]
    pub include_background_audio: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ComponentAssetArgs {
    pub comp: String,
    pub source: String,
    pub asset: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RecordMotionDecisionArgs {
    /// The finding id shown in Checks and passed with Fix.
    pub finding: String,
    #[schemars(schema_with = "decision_schema")]
    pub decision: motioon_model::productions::Decision,
    /// Brief, user-facing explanation of the evidence and decision.
    pub reason: String,
}

/// A decision's schema: one of the ids the model writes in its file.
fn decision_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let ids: Vec<&str> = motioon_model::productions::Decision::ALL
        .iter()
        .map(|d| d.id())
        .collect();
    schemars::json_schema!({"type": "string", "enum": ids})
}

/// A value an agent may send as an object or as the JSON text of one ("{\"items\": …}"):
/// read the text, so the script gets the object either way.
fn object_or_json_text<'de, D>(d: D) -> Result<Option<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = Option::<Value>::deserialize(d)?;
    Ok(v.map(|v| match &v {
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(parsed) if parsed.is_object() => parsed,
            _ => v,
        },
        _ => v,
    }))
}
