# motioon — Architecture

> Status: Draft v1 · 2026-11-08
> This document records the decisions made in design discussions and their rationale. It is updated as decisions change.
> The sections describe the design. Where the code differs, a **Status** note says what is actually built (checked against the code on 2026-11-10). The phase-by-phase history is in [ROADMAP.md](ROADMAP.md).

## 0. Summary

motioon is a **macOS-only**, **AI-powered** video and motion graphics editor. The target audience is non-technical users who produce social media and marketing content.

The core idea:

- The user produces videos from the chat panel inside the editor using **their own Claude or Codex account**. There is no separate API cost.
- The AI drives the editor through an **MCP server**: it adds layers, sets up animations, applies effects and, when needed, writes **code (TS scripts, WGSL shaders)**.
- Everything that is generated can be **adjusted by hand** in the editor. This works because the single source of truth is a declarative document model.
- The engine is written entirely in Rust and runs on the GPU. The preview is real-time.

---

## 1. Decision summary

| Topic | Decision | Rationale |
|---|---|---|
| Platform | **macOS 26+ only, Apple Silicon** | A single GPU family and a single graphics backend (Metal). System frameworks (AVFoundation, Vision, Speech) are used directly. No fallback code path is needed. |
| Business model | **Commercial, closed source** | The license and codec strategy were chosen accordingly (see §14). |
| Use case | **Social media / marketing** | Format variants, ready-made components, brand kit, text animations and captions are first-class features. |
| Collaboration | **Single user** | No CRDT. Command-based undo/redo. Stable IDs are still used. |
| Language | **Rust** | Performance, determinism, a lightweight desktop app without Chromium. |
| UI | **GPUI** through gpui-kit (see §10.1) | Polished, fast, all Rust. Zero-copy integration with the preview on the same machine is possible. |
| Rendering | **wgpu (Metal) + vello** | GPU-based 2D vector rendering, compute passes for effects. |
| Media | **AVFoundation + VideoToolbox + Core Audio** | Codecs live in the operating system. No patent or GPL issues. Hardware-accelerated, zero copy. |
| AI connection | **Embedded agent (ACP) + MCP** | The user's installed Claude Code / Codex CLIs and their own sessions are used. |
| Agent changes | **Applied live** | One agent turn is a single undo step. A suggestion mode can be added later. |
| Scripting language | **JavaScript (rquickjs)**; TypeScript type stripping is postponed | Models write their best code in JS/TS. QuickJS is lightweight and embeddable. |
| Type checking | **Runtime validation only** | No extra dependency. Errors come back structured and with suggestions. |
| Time unit | **Flick (1/705 600 000 s), rational** | Divides evenly into all common fps and audio sample rates. fps is only an output setting. |
| Color | **Linear-light, premultiplied alpha, RGBA16F** (target; so far only inside the effects, see §4) | Blur, glow and blend results come out correct. Output is sRGB / Rec.709. HDR is out of scope. |
| Format overrides | **A whole property can be overridden** | A format can replace static values and keyframes with its own version. |
| Precomps | **Aware of formats, carry their own overrides** | Templates adapt to every format. |
| Keyframe time | **Relative to the layer's start** | When a layer is moved, its animation moves with it. |
| Distribution | **DMG + Developer ID + notarization + Sparkle** | The Mac App Store sandbox prevents launching the user's CLI agents. |

---

## 2. System architecture

```
┌──────────────────────── motioon.app ────────────────────────┐
│                                                              │
│  motioon-editor (GPUI)                                       │
│   Canvas · Timeline · Inspector · Assets · Chat              │
│        │                                   │                 │
│        │ commands                          │ ACP (stdio)     │
│        ▼                                   ▼                 │
│  motioon-model ◄──── motioon-mcp ◄──── motioon-agent ──────┼──► claude-code-acp / codex-acp
│  (document,          (MCP server,       (ACP client)         │     (the user's own session)
│   commands, undo,     localhost+token)                       │
│   save)                                                      │
│        │                                                     │
│        ▼ resolve(project, format, t)                         │
│  motioon-engine (wgpu/Metal)                                 │
│   vello · parley · layout · effects (WGSL) · particles       │
│        ▲            ▲                                        │
│  motioon-script   motioon-media                              │
│  (rquickjs)       (AVFoundation, Core Audio,                 │
│                    Vision, Speech)                           │
│                                                              │
└──────────────────────────────────────────────────────────────┘
         motioon-cli: headless rendering and testing with the same engine
```

### Crate structure (Cargo workspace)

| Crate | Responsibility |
|---|---|
| `motioon-model` | Document types, serde, schema versioning and migration, commands, undo/redo, the session (document + history + disk sync), validation; the layout of a project bundle on disk, and of the productions in it with their record (`productions`) |
| `motioon-engine` | Evaluation (`Compositor`), vello integration, text (parley), layout, effect passes (WGSL compute), particles, custom shaders |
| `motioon-media` | Decoding, frame-accurate reading, export (H.264, HEVC, ProRes 4444 with transparency), audio mixing, waveforms, sound effects, importing (files, URLs, fonts) and the on-device analysis: Vision (subject tracking and lifting, reframing), Speech (captions), beat detection |
| `motioon-script` | rquickjs runtime for generators and expressions, sandbox, validation |
| `motioon-mcp` | MCP server (`rmcp`) over stdio and HTTP, tools, `apply_ops` parsing and validation, the docs the agents read |
| `motioon-agent` | ACP client (`agent-client-protocol`), agent discovery, session management, permission flow |
| `motioon-production` | A production without the editor window: a copy of the project, an agent working on it through the MCP server, the edit published as a bundle, each format's layout checked (its record `productions/<id>/production.json` is `motioon_model::productions::Record`) |
| `motioon-editor` | GPUI application, preview surface, panels |
| `motioon-cli` | `motioon render`, `frame`, `validate`, `mcp`, `import`, `export-srt`, `beats`, `reframe`, `lift`, `captions` |

**Dependency rule:** `model` depends on nothing. `engine` is independent of the UI. The editor is just a client that edits the document. `media` depends on `engine` because exporting renders frames with it. There is no separate `motioon-intel` crate: the analysis code lives in `media`.

---

## 3. Document model

### 3.1 Project bundle

```
Kampanya.motioon/
├── project.json        # the document — single source of truth, git-friendly text
├── storyboard.md       # the story, scene by scene (§3.8); part of the document, its own file
├── assets/             # images, videos, audio, fonts
├── scripts/            # TS components and generators
├── shaders/            # custom WGSL effects
├── chat/               # agent session history
├── journal/            # command journal (autosave / crash recovery)
└── .cache/             # proxies, waveforms, transcripts, analyses (deletable)
```

`project.json` always carries a `schema_version`. A migration is written for every version change.

The names of these files and folders, the app's support folder (`~/Library/Application
Support/motioon`) and the one atomic write live in `motioon_model::bundle`; every crate takes
them from there. Ids made from other names (`layer-2`), slugs of names typed by a person and
text folded for matching (`Işık` → `isik`) come from `motioon_model::naming`. An exported file
is named `<project>-<format>` by `motioon_media::export_stem`, whoever exports it.

### 3.2 Time

```rust
/// Time in flicks: 1 s = 705_600_000 flicks.
/// Divides evenly into 24/25/30/48/50/60/90/120 fps and 44.1/48 kHz.
pub struct Time(i64);
```

External interfaces (MCP, scripts) accept readable forms: `"0.5s"`, `"250ms"`, `"00:01.200"`. In the script API, time is a `number` in seconds. A time is always written in seconds: `"1.5s"` when it is a whole number of milliseconds, otherwise with as many decimals as it takes to read the same flick back (`"0.7666666667s"`, frame 23 at 30 fps). The bare flick form (`"540960000fl"`) is read, never written. The editor shows times rounded to the millisecond (`Time::rounded_to_ms`).

### 3.3 Core structure

```rust
struct Project {
    schema_version: u32,
    brand_kit: BrandKit,                    // logos, color palette, fonts, styles
    assets: Map<AssetId, Asset>,
    variables: Map<VarId, Variable>,        // template variables: text, color, image, number
    formats: Vec<Format>,                   // 9:16, 16:9, 1:1, 4:5…
    compositions: Map<CompId, Composition>,
    main: CompId,
}

struct Format {
    id: FormatId,
    name: String,                           // "TikTok / Reels"
    size: (u32, u32),                       // 1080×1920
    safe_area: Option<SafeAreaPreset>,      // regions covered by platform UIs
    overrides: Map<PropertyPath, Property>, // values specific to this format (whole property)
    enabled: bool,                          // off: kept with its overrides, not shown,
                                            // checked or exported ("all"); main always on
}

struct Composition {
    id: CompId,
    name: String,
    duration: Time,
    background: Property<Color>,
    layers: Vec<Layer>,                     // draw order
    markers: Vec<Marker>,                   // timeline markers (not drawn)
}

struct Layer {
    id: LayerId,                            // ULID, stable
    name: String,
    kind: LayerKind,
    parent: Option<LayerId>,                // transform hierarchy
    start: Time,                            // position on the timeline
    trim: (Time, Time),                     // in/out points
    transform: Transform,                   // anchor, position, scale, rotation, skew
    opacity: Property<f32>,
    blend: BlendMode,
    mask: Option<MaskKind>,                 // alpha | vector | luminance: masks the layers above (Figma)
    constraints: Constraints,               // layout rules across formats
    effects: Vec<Effect>,
    flags: LayerFlags,                      // hidden…
}

enum LayerKind {
    Shape(ShapeLayer),
    Text(TextLayer),                        // with text animators (§3.5)
    Image(AssetId),
    Video(VideoLayer),
    Audio(AudioLayer),
    Captions(CaptionsLayer),                // bound to the transcript of an audio source
    Particles(Emitter),
    Script(ScriptInstance),                 // component + parameter values
    Precomp(PrecompRef),                    // nested composition (with its own format overrides)
}
```

The model answers the questions every crate asks of a document, so none works them out again:
where a layer ends (`Layer::end`, `visible_span`), a video or audio layer as one clip
(`Layer::clip` → `MediaClip`: the frame a picture shows, where a sound runs out), what is heard
(`Asset::has_sound`, `Layer::is_heard`, `Project::has_sound`) and drawn (`Layer::is_drawn`),
how a precomp's inside plays (`PrecompLayer::rate`, the nesting limit `MAX_PRECOMP_DEPTH`), the
main format (`Project::main_format`, always on) and adding a format of a size
(`Project::add_sized_format`), a format's name, ratio and even render size (`Format::display_name`,
`ratio_label`, `output_size`), and what uses an asset (`Project::asset_users`; one a layer, a
background or a reference uses is not removed).

### 3.4 Property, keyframes and easing

```rust
enum Property<T> {
    Static(T),
    Animated(Vec<Keyframe<T>>),
    Bound(VarId),                           // bound to a template variable
    Expression(String),                     // advanced, mostly used by the AI
}

struct Keyframe<T> {
    time: Time,                             // relative to the layer's start
    value: T,
    easing: Easing,                         // transition to the next keyframe
}

enum Easing {
    Linear,
    Hold,
    CubicBezier(f32, f32, f32, f32),
    Spring { mass: f32, stiffness: f32, damping: f32 },
    Preset(EasingPreset),                   // easeOutBack, easeInOutCubic…
}
```

A spring plays as one when its mass, stiffness and damping are all above 0; an undamped one
never settles, so its segment runs linearly. A document may hold one (it loads and plays as
before), but an edit that adds one is refused with what to use instead.

### 3.5 Text animators

The range selector model from After Effects. Effects such as "appear letter by letter" and "highlight word by word" are all expressed with this structure.

```rust
struct TextAnimator {
    unit: TextUnit,                         // Char | Word | Line
    range: RangeSelector,                   // start, end, offset (animated), shape
    offsets: TextOffsets,                   // opacity, position, scale, rotation, blur, color
    stagger: Time,
}
```

**Sound.** An audio layer, and a video layer with sound, has a `volume` that can be animated and a `fade_in` / `fade_out`: a rise from silence at the layer's start and a fall to silence before the sound ends. Each fade has an easing of its own, like the stretch between two keyframes (`fade_in_ease`, default `easeOutSine`; `fade_out_ease`, default `easeInSine`; any easing the document knows). `fade_gain` applies both on top of the volume, in the mixer (so in the preview and the export alike) and in what the timeline draws. The fades are fields of their own rather than keyframes on the volume: they stay with the layer's start and end when it is trimmed or moved, an agent sets one in a single value, and the volume stays free for ducking.

Beyond the volume a sound has an `eq` (three bands), a `compressor` (threshold, ratio, attack, release, makeup) and a `reverb` (mix, size, damping), each optional and `true` for its defaults. The mixer runs them in that order around the volume (equalizer, compressor, volume and fades, reverb), so a fade fades into the room and the reverb's tail rings on after the layer ends. Effects keep state, so mixing in chunks (the editor playing, an export) carries each sound's effects from one chunk to the next, and a chunk that does not follow the one before runs them from a little before itself (`Source::preroll`: a reverb's whole tail).

**Fonts.** `font` is a family with a weight and italic, or a brand role: `{"brand": "heading"}` takes family, weight and italic from the brand kit, and `{"brand": "heading", "weight": 500}` keeps the role's family with the layer's own weight (`FontSpec::own_weight`; a weight next to a family, as older documents wrote beside the role, is not the layer's own). A styled part (`spans`) may also have its own `decoration` and `case`.

**Typography that keeps the text as written.** `case` (`upper`, `lower`, `title`) changes how a text layer is shown, not its `text`: every character keeps its byte position (`TextLayer::shown_text`; a letter whose other case has another length, like "ß", stays), so styled parts, animation units and the canvas cursor mean the same before and after. `decoration` (`underline`, `strikethrough`) is drawn with each piece of text, in its paint and with its motion, at the offset and thickness the font gives. `tabular_numbers` turns on the font's `tnum` feature, so every digit is as wide as the others and a counter, a clock or a column of figures does not shift as its numbers change. `curve` bends a text along an arc, in degrees of a circle (positive an arch, negative the other way, 360 a full circle; animatable): the first line's baseline lies on a circle whose radius makes the text's width span that angle, the other lines on circles around the same center, each letter turned as a whole at its place (`TextCurve` in the compositor), so letters keep their shapes and their spacing along the line. The bent text's box is the layer's content box, so the anchor, the selection, gradients and the layout check follow the text where it really is. `path` lays a text along a shape's outline instead (`TextPath`: the same `Shape` a shape layer has, in the layer's own coordinates, an `offset` along it as a part of its length, and `flip` to run it the other way, on the other side; not with `curve`, which validation refuses beside it). The first line's baseline follows the outline, measured along its length from where the text's alignment puts it, the other lines below it; past an open outline's end the line goes on straight. An ellipse is only its arc. The content box is the shape's box, as a shape layer with that shape has it (an ellipse's whole box, even for an arc), so the same position puts a text and a shape, or two texts on two arcs of one circle, in one place, and the box stays put as the text moves along or changes; where its letters are is `LayerGeometry::ink`, which the layout check judges and a click selects. The `put_text_on_path` operation copies a shape layer's shape into a text and moves the text over it (the copy does not follow later edits of the shape layer). There is no text box with a height of its own: a layer's position and anchor already say where the lines sit and which way a block grows, and without frames a second way to say it only gives the user and the agent two answers to one question.

### 3.6 Format variants and layout

- Each layer's `constraints` field defines horizontal and vertical alignment (edge, center, stretch), margins and positioning relative to the safe area. Layout is computed with `taffy`.
- A `Format` can override the **whole** of any property.
- Precomps are aware of formats too. The parent composition's active format is passed to the precomp, and the precomp applies its own overrides.
- Platform safe areas are shown and checked in the editor and in the `check_layout` tool.
  The editor runs the same check (`motioon_mcp::layout::check_bundle` on the formats that are
  on, `layout_ui.rs`) on a thread after each change to the document, on the composition open on
  the canvas (inside a precomp, its own layers, as `check_layout` with `comp`): a badge by the format
  picker counts what it finds, and its list says each issue in the agent's words; a row goes
  to the issue's format, selects the layer and moves the playhead to where it was first seen;
  pointed at, it outlines its layer on the canvas; its Fix button applies the move the check
  suggests to the agent (`LayoutIssue::position`, in the issue's format; a `nudge` for a
  keyframed position), and its tooltip says when that move may land on another text
  (`LayoutIssue::crowded`). Texts a thin shape crosses (`on_shapes`, fine if meant) are listed
  after the issues in quieter rows and not counted; with no issues the badge is a quiet one
  for them.
  `render_frame`, `render_contact_sheet` and `check_layout` take optional `comp` to inspect
  a named composition without changing the saved main composition; omitting it checks main.
  `render_frame` and `render_contact_sheet` take `"format": "all"`: every enabled format in one
  image (side by side, or a row per format), so a multi-format edit is seen in one call.
  The layout check judges the selected composition's own layers in every enabled format,
  each where it draws (`LayerGeometry::drawn_corners`: a text on a path by its letters).
  Its structured issues identify the format, layer and issue kind (and for what is outside, the
  edges it goes past: "on the left") alongside the same human report. An issue a move clears
  (outside the canvas or the safe area, a text over another) carries the move (`shift`, and the
  layer's new `position` when it does not move, and `by`, the move read in its parent's
  coordinates), said as a `set_layer_value` (or, for a keyframed position, a `nudge`: every
  keyframe moved alike) to send as is (with `"format"` off the main format): placed inside the safe
  area and off every other text at every moment checked. A thin shape across a text (a rule, long
  and narrow, not the text's parent) is said as information in `on_shapes`, never an issue.
  Besides what leaves the canvas or the safe area and text too small to read, it finds text
  drawn over another text (`TextOverlap`, said on the one on top, `with` the other): boxes that
  overlap by more than a sliver for more than a quarter of the moments both are shown; and text
  more than half under a video or an opaque picture drawn above it (`TextCovered`, `with` the
  cover; whether a picture is opaque is read from its pixels, so a cut-out subject over a word
  is not one).

### 3.7 Provenance tracking

**Status: not built, and no longer planned.** The original design kept a source for every property (`Ai`, `User` or `Script(generator_id)`) and locked what the user changed by hand, so that AI operations and generator reruns would not override it. The lock half was built (`Layer.locked`, `override_locked`) and then removed: in the Inspector the "set by hand" marker was hard to understand, and it kept agents from doing what they were asked. A person and an agent may now change any value, and every change is an undo step; that is the protection. A document that still carries `locked` lists loads as before, and the lists are dropped the next time it is saved.

A script saved with `run_script(save_as)` is kept in `Project.generators`; a rerun replaces the layers of its last run in place. The editor's New script uses that same atomic path: the saved script and its example layers are created and undone together. A change made to one of those layers since is gone: what should last belongs in the script or its params.

### 3.8 Storyboard

The story a video tells, as markdown (`motioon_model::storyboard`): a brief, then one `## `
heading per scene, its length optionally after the name (`## Hook · 2 s`). Nothing else is
parsed: the agent compares the text with what the timeline holds, which a model does better
than a parser of fields. `Project.storyboard` holds the text but is not serialized into
`project.json`; `Project::load` / `save` read and write it as `storyboard.md` beside it
(`<name>.storyboard.md` beside a plain `<name>.json`; an empty storyboard has no file). It
changes through `Command::SetStoryboard` like any other value, so it is undone and saved with
the rest, and `Session::refresh` watches its file too: an edit in another app is reloaded as
one undo step. A document (or workspace) changed on disk that does not read is said on the
canvas until it is read or saved over (`Session::load_error`), not cleared by the next edit.
Saving over it keeps the file that did not read beside it first (`project.unreadable.json`,
the storyboard's, or the workspace's: `workspace.unreadable.json`, a component's or a skill's
file); when it cannot be moved, nothing is written and the save error says why.

A composition's `scenes` (schema 7) are the storyboard's scenes placed on its timeline:
`{name, start}`, in time order, each lasting until the next starts. `Command::SetScene`
places, moves, renames or removes one. Renaming a heading renames its scene in the same step
(`storyboard::replace_commands`: same number of scenes, the one at the same place renamed to
a name not placed yet). Taking time out (`ripple_delete`, `cut_silences`, `cut_ranges`)
moves the scenes after it with it; a scene that began inside the cut begins where it was.

Agents: `get_storyboard` (the text, then each scene's range and length against the written
one), `write_storyboard`, `edit_storyboard` (a piece of text found exactly once, or several in order as one step),
`check_storyboard` (each scene's text beside what its range holds: layers seen, sounds
heard, words said, and a frame from its middle, all frames in one image) and the
`set_scene` operation of `apply_ops`. `get_overview` says whether there is a storyboard;
the system prompt and `get_docs` topic "storyboard" give the rule: a change to the story is
written into the storyboard first, and a request against it is written in or asked about.
With the editor open, `get_overview`'s view of it names the scene at the playhead, so "this
scene" means something to an agent.
The editor's Storyboard tab and the timeline's scene band are §10.3.

### 3.8.1 Craft

A video can be on brand, inside the safe area and true to its storyboard and still be a
template. `motioon_model::craft::review` reads a composition for what template videos do,
from the document alone (no rendering): frozen stretches (nothing moves, starts or stops for
longer than the longest hold: the brief's Rhythm, "no hold longer than 1s", else 1.2 s; the
last frame may hold 2 s), static frames (the big things hold still for twice the longest hold,
2.4 s at least, while only small details change: no text of 100 px or more, picture, video,
nested composition or group, nor a layer one is parented to, moves, scales, turns, comes or
goes; the end card may hold one hold longer), most entrances with the same signature (a text preset, a transition
kind, or the properties and easing a layer starts animating with), one easing on almost every
move, fades and blurs on most changes, and moves the brief's Banned line or the design
system's `motion.banned` rule out (crossfades, blur-ins, glows, particles, typewriter text,
slides, zooms, wipes; read from transitions, text presets, effects and layer kinds, nested
compositions included). It also reads how each keyed move of position, scale and rotation
starts and lands, from its easing, its distance and its time (scale and rotation measured as
the edge of a 500 px element, at 30 fps): a dead stop (a move that ends while something stays
on screen, still at half its top speed or more and at 1.5 px a frame or more; not a throw of a
parented layer a long way at full speed, which is it leaving the frame), a hard start
(something held for 100 ms or more that leaves its hold at that speed; not while it or a
parent is invisible, scaled to nothing, off the frame or inside its transition, not when it
ends out of sight, not a pulse out and straight back within 0.6 s, and not while a parent is
moving it) and a one-frame jump that is not a `hold` cut and not one of a run of keys a frame
apart (a tracked path); at most five of each.
Each finding has its moment, its layers and the fix that usually works. MCP `check_craft`
reports them; the production's motion review adds them as `craft_*`
findings (a banned move first) and keeps one craft finding among the repair targets. The
`camera` operation (`motioon_model::camera`: a null every free layer hangs from, keyed so a
layer or point comes to the frame's middle at a zoom, with a position per format) and the
`morph` operation (`motioon_model::morph`: a shape keyed into another, rect and ellipse through
a rounded rect, paths of the same point count) are the moves the craft docs (`get_docs` topic
"craft") lean on, with the goo effect.

### 3.9 Workspace

A level above the project (design: [WORKSPACES.md](WORKSPACES.md)). A workspace is a
`Name.motioonspace` folder: `workspace.json` (name, links, about, audience, platforms, the
design system), `guidelines.md`, and `media/`, `components/`, `skills/` and `projects/`
(`motioon_model::workspace::create`, `create_project`). A project belongs to the nearest
`.motioonspace` folder above it (`workspace::find`); nothing about the workspace is written
into the project, so moving the folder breaks nothing, and a project outside one works as
before. The app's list of workspaces it has seen is `workspaces.json` in its support folder
(`known`, `remember`, `forget`); a list that cannot be read is said on the start window and
never written over: the next change keeps it aside (`workspaces.unreadable.json`) and starts
a new list (`bundle::set_aside`; the app's preferences `ui.json` and `agent.json`, a project's
`.cache/editor.json` and the kept conversations are kept aside the same way). Loading a workspace takes only a file that is not there
for gone: a component, skill or generator that cannot be read fails the load, since the next
save removes what the list lacks.

The design system is, for now, the brand kit's colors and type roles. It is an input, not
part of the document: `Project.brand` is the project's own and overrides the workspace's id
by id (`Brand::over`, the one merge), and everything that reads the brand takes the
inherited kit as an argument: `for_format`, `effective_brand`, `lookup_var`,
`resolve_bindings` and `validate`. So `{"var": "brand.primary"}` (`BrandColor::var_id`,
`VarRef::parse`) follows the workspace live. Whoever holds the project holds its workspace
and hands the kit over: `Session::inherited` for an open project, `Loaded::open` (the
document with the workspace found above it, `Loaded::inherited`) for one read once by an
export, a render or a list. `Project::load` reads no workspace itself; it is given the one
its holder loaded, and a workspace that cannot be read is reported once
(`workspace::open_around`) and the project opens on its own. `WorkspaceSession` owns
`workspace.json` and `guidelines.md` as `Session` owns a project: `WorkspaceCommand`s
(`SetInfo`, `SetDesignSystem`, `SetGuidelines`) with their own undo history, an atomic
rewrite after each change, and a reload as one undo step when a file changes on disk. A
`Session` holds the workspace of its project: `Session::execute_workspace` changes it, what
the project inherits follows, and `undo` / `redo` go back through the project's and the
workspace's steps in the order they were made.

Agents: `get_workspace`, `get_design_system` (each value with where it comes from;
`get_brand_kit` answers the same), `set_design_system` (colors and type roles added, changed
or removed by id, for every project), `get_guidelines`, `write_guidelines`,
`set_workspace_info` and `create_project`. `get_overview` starts with the workspace; the
system prompt and `get_docs` topic "workspace" say to read the workspace and its guidelines
before a video and to bind to the design system.

The design system also holds motion (`Motion`: one easing, enter and exit lengths, the text
animation preset, the transition style) and sound (`Sound`: whoosh, pop, music, loudness),
set with `set_design_system` and shown by `get_design_system`; `render_brand_board` renders
the colors, type, motion and sound in one frame (`space::brand_board`). Shared media is
`media/` with a `MediaItem` per file in `workspace.json` (kind, size, length, description,
tags): `list_workspace_media(query)` finds a file by what is in it, `add_workspace_media` and
`describe_workspace_media` change the list, `use_workspace_media` copies a file into the
project as an asset (a project keeps working on its own). A font file (`.ttf`, `.otf`, read by
its family name, `motioon_media::font_family`) is media like the others: shared, then copied
into a project's `assets/fonts/` as a font asset named for its family; `add_workspace_font`
shares a whole family in one step (every file of the project's fonts of that family, or the
family fetched from Google Fonts), and `use_workspace_font` brings every file of one into a
project; `get_overview` says when a type role's family is in the workspace's media but not
in the project. A file added without a
description gets what the app sees and hears in it (`motioon_media::describe_media`, on
device): Vision's labels and the text and faces in a picture (a video's middle frame),
transparency, a steady beat's tempo in the first minute, and the opening words of the first
30 s when speech recognition is already allowed (an import never asks for it); sounds
longer than ten minutes are not listened to. It is marked `auto_described` (listed as "seen
by the app: …") until a person or agent says what is in it. The tool looks before it locks
the session, the start window off its thread (the Media page counts the files meanwhile);
either way the files join in one undo step. `motioon describe <files>` prints the same. Every export (the editor's, `export_video`, `motioon render`, a version's download) adds
the files it wrote to the project's history of exports, `exports.json` in the bundle
(`motioon_model::exports`, the last 100; one that cannot be read is left as it is rather than
replaced, and the export's outcome says so): `motioon_media::export_video` / `export_batch`
record them themselves into the bundle they are given. Each file is kept with the design
system it was made with: the
brand kit as the project resolves it and the workspace's motion, sound, logo and captions.
It is a record beside the document, not part of it (an export changes nothing in the video,
so it is no undo step). When the tokens now differ from the last export's, `get_overview`
ends with which ones ("brand.primary: #e4002b → #0f766e") and the editor says so in a toast
when the project opens, so files already out are known to show the old brand. Components are packages in
`components/<id>.motioon/`, or legacy documents in `components/<id>.json` (`Component`: name, about, `forked_from` or `made_from`), skills are
`skills/<id>/SKILL.md` (`Skill`, with its `generator.js` beside it when it has one: the script
of its mechanical parts, run by `use_generator` as `skill:<id>`, written by `write_skill`'s
`generator`, carried by a fork and merged by an update like the text); both are read from their files, so one written outside the
app is found, and `SetComponents` / `SetSkills` write and remove them. The app library
(`motioon_model::library`) is its components (`resources/library/components/`: promo, quote,
lower third, sale, each a small document with a frame of it) plus the skills in
`resources/library/skills/`, each versioned (`how-to@2`). A fork brought to a newer version
keeps the workspace's changes (`library::update_fork`, `merge.rs`): a three-way merge
against the text of the version it was forked from (the current one, or one an earlier
release kept in `library::PAST`), a component's JSON key by key and its lists of layers,
compositions and assets item by item by id, a skill line by line; where both changed the
same thing the workspace's is kept and named, and a fork whose version is not known is
replaced. Forking is `library::fork`, for the agent's tool and the Library page alike. A
library component also goes into a project as the project's own copy, in a workspace or not
(`library::insert`, `use_component` with its id, the Components of the Elements tab); a
workspace component goes in live (`workspace::use_component`, shared by `use_component` and
the Elements tab). Agents: `list_library`, `fork_from_library(id, update, discard_changes)`, `list_components`, `render_component`, `use_component`, `save_component` (a
project's composition with its dependencies and current brand values for standalone previews; `update` replaces a component),
`save_scene_component` (a scene's range of the timeline: its layers in that range, cut by a
precomp layer centered on the canvas that starts at the scene's start, the music under the
whole composition left out; the editor's inspector saves the scene at the playhead the same
way), `detach_component`, `list_skills`, `get_skill`, `write_skill`.

A component in a project is live: `insert_component` adds a composition with
`component: "<id>"` and a precomp layer of it. `workspace::apply_components` makes such a
composition the component's main composition (`insertion::linked_composition`: its layer ids
led by the composition's, so two copies never share one) when the project loads and whenever
the workspace changes or a step is undone; the file keeps the last copy, so the project still
opens on its own. `Session::check` refuses a change inside a live composition, naming
`detach_component` (`Command::LinkComponent` with `None`) and `save_component` with update.
The brief also states the video's direction, its `Idea:`, `Look:`, `Rhythm:` and `Banned:` lines
(`storyboard::direction`): the one concept the video hangs on, how it is drawn, its tempo and
longest hold, and the moves it never uses. `write_storyboard` and `get_storyboard` say which
lines are missing, the production prompt carries the direction to the agent (or asks it to
write one first), and the craft review (§3.8.1) measures the edit against it.
The storyboard's brief names the skill the video follows (`Skill: <id>`,
`storyboard::skill` / `with_skill`); `write_storyboard` refuses a skill the workspace lacks,
`get_storyboard` and the production prompt tell the agent to read it, and when none is named
`get_storyboard` lists the workspace's. The design system also names the logo (`Logo`: files
of the shared media for light and dark backgrounds; `set_logo` sets them from the media, a
project asset or a file, adding what is not in the media yet, and `render_brand_board` draws
them on a light and a dark card) and the captions (`Captions`: a caption
look and a position), which `add_captions` uses unless told otherwise. Not built yet: the
export snapshot. The editor's start screen and brand panels are §10.3.

### 3.10 Production

A video made without the editor (`motioon-production`, WORKSPACES §11). `start(project,
brief, options)` returns at once and works on a thread of its own: the project bundle is
copied to `productions/<id>/work.motioon` (`bundle::copy_project`: without what belongs to the
project alone, `bundle::BUNDLE_LOCAL`: earlier productions, caches, the assistant's
conversation; inside the workspace, so the design system still applies), the brief's formats are added or turned
on and the others off (one `Session` command). If every scene has a written length, the
copy starts at their sum before it can be previewed. The `Session` on the copy, the MCP server
on a free port and an ACP agent build the edit from the
storyboard. The prompt names the formats (`productions::TARGETS`: YouTube Video `16x9`, Instagram Story
`9x16`, X / Twitter Post `1x1`; a format of the record is labelled by the target of its size,
else by its own name, `FormatRecord::from_format`), the media and the steps: storyboard, scenes placed with
`set_scene`, a layout per format checked with `check_layout`, `check_storyboard`. When the
agent's turn ends, the copy is published as `edit.motioon` and each format's layout is
checked by the same code as `check_layout` (`motioon_mcp::layout::check_bundle`), from where the
layers are. Nothing is rendered: the edit is a document the engine plays as it is (the
storyboard screen previews it live), and a format becomes a file only when the person
downloads it (`export_format_as`: `plan_batch` / `export_batch` for that one format, its file
noted in the record). `production.json` holds the phase, each format's layout issues and how
many values it changes for itself, what the agent did (calls, refused calls, its last
message) and the last motion review. The folder layout (`productions/<id>/`, `edit.motioon`,
`work.motioon`, `reviews/`), the record, its ids and the list of versions (the newest first:
by when they started, then by id) are `motioon_model::productions`, which mcp
(`list_versions`, `delete_version`, `record_motion_decision`), the production and the editor
all read. A new production leaves the earlier ones alone.

The workspace presents Storyboard and Preview. While building, Preview reads the work copy,
and the agent bar renders messages and tool events from the running production. When the
edit is ready, Preview turns formats on and off through its edit session, with the rows of the
editor's format settings (`ui::canvas::format_row`), and refreshes their layout and download
metadata. Motion review verifies suspected short text holds frame by frame before
flagging them. The agent can record a decision from Checks in the production's review
directory, scoped to a finding and edit fingerprint.


`chat::ProjectChat` is the same without a production: an agent talking with a person about a
project's session (`poll` for its messages, tool calls and `ask_user` questions, `answer`,
`send`), for the screens before the editor; `examples/chat.rs` checks it with a real agent.

Both talk to their agent through one `conversation::Conversation`, as do the agent crate's
`eval` and `one_shot` examples: it starts the agent with an MCP server of its own on the
session (a free port on this computer, a fresh token), waits for the agent's events (woken
when the production is stopped, so nothing sleeps in a loop), refuses any tool other than
motioon's and reading the web, counts the tool calls (and which failed), keeps one undo step
open per request, and can start a new agent on the same server when one is cut off. When the
session moves to another document (`ProjectChat::switch`, the editor's `Session::moved_to`),
the server renders and lays out from the bundle it is on now. The editor's assistant attaches
one to the editor's own server (`Conversation::attach`), where other tools are asked about.

The check of the whole is `examples/produce.rs` (`fixture`: a storyboard, a logo and a screen
recording to 16:9, 9:16 and 1:1, the edit opening with its scenes placed, no text cut off or
too small in any format, the vertical and square ones with a layout of their own; `export`
makes one format a file and checks its size).

---

## 4. Evaluation and render pipeline

```
(Project, Format, Time) ──► resolve ──► ResolvedScene ──► render graph ──► frame (RGBA16F)
                            pure function:
                            overrides → variables → keyframes
                            → expressions → component scripts → layout
```

- **`resolve` is pure:** The same input always produces the same scene. Caching, scrubbing the timeline and tests rely on this guarantee.
- ⚠️ **GPU output is not bit-for-bit identical (measured in Phase 1):** When vello re-renders the same scene, rarely a ±1 unit difference per color channel can occur in a few isolated pixels (parallel floating-point summation order). It is invisible to the eye. That's why tests use tolerant comparison, not bit comparison. Cache keys must be based on the document and time, not on pixel output.
- **Linear light, partly:** the effects that mix pixels (blur, glow, drop shadow, chromatic aberration, wave) decode to linear light, work premultiplied and encode back (`effects.wgsl`), so blurred edges and glows come out right. Layer compositing itself (opacity, blend modes, antialiasing) is still done by vello on sRGB-encoded values: the engine's render targets are 8-bit (`Rgba8Unorm`), and compositing in linear light at 8 bits would band in the dark tones. Full linear-light compositing needs an RGBA16F target, and vello 0.11 only renders into `Rgba8Unorm` textures (`Renderer::render_to_texture`), so it has to wait for a vello that takes a float target or for a patched rasterizer.
- **Fractional time is supported.** This is what will allow sub-frame sampling for motion blur to be added later.
- **Render graph:** A vello scene per layer → the layer's effect passes → compositing with matte and blend. All done in linear-light with premultiplied alpha.
- **Preview size:** the editor draws the picture at the format's size (as an export does) while
  the canvas shows it at or below 1:1, and while it plays or the time is scrubbed; paused and zoomed past 1:1, at the size
  it takes on screen in quarter steps, up to twice the format and an 8192-pixel texture
  (`preview_scale`), so a zoomed still is sharp. Overlays drawn into it (the safe area, a text
  selection) are scaled the same.
- **Blends and groups:** a layer with a blend mode, opacity below 1 or a mask is drawn in a group
  of its own (`push_layer`). A blended fill or stroke is drawn in a blend layer covering only the
  paint's box (a layer over the whole frame costs every tile, once per paint). A precomp's content
  is a group of its own (clipped to its box) only when something inside can blend
  (`can_blend`, nested precomps included); otherwise it is only clipped: normal layers come out
  the same either way. A `pass_through` precomp has no group: each layer inside is clipped to its
  box on its own (a layer with a blend mode, as a group with that mode), one whose paints blend is
  drawn as it is within the box and paint by paint past it (each paint clipped alone, a blended
  one to where its box and the precomp's meet, `shapes::convex_meet`), so no clip layer ever holds
  a blend (vello #1198: a clip layer is not isolated and breaks with a blend inside).
- **Masks:** a layer with `mask` is not drawn; each layer it masks (its siblings above it up to the next mask, and their children) is drawn in an isolated layer and the mask is applied on top: alpha with `Compose::DestIn`, luminance with vello's luminance mask layer, vector as a clip to the mask's outline (shapes, images, precomps). Masking each layer on its own keeps its blend mode meeting what is below; for alpha it gives the same result as masking the group. `motioon_model::mask` decides who is masked by whom (the engine, the layout check, the overview and the editor ask it).
- **Cache:** Per layer. A change invalidates only the affected layers and those that depend on them. **Status:** built for layers with effects, where the cost is (`effect_cache.rs`): each one's result texture is kept from the frame before and used again when its key is the same: a hash of the layer's encoded vello scene (paths, glyphs, transforms, colors, images by id), its effects with their current values and its size, so any change to what it draws invalidates it by itself; effects inside a precomp carry the inner layer's key. Everything else is still resolved and drawn every frame: vello renders the whole scene each time, and measured per layer, building a layer's part of the scene costs microseconds; the time goes to decoding video frames and to the GPU.
- **Performance target:** Real-time preview at 1080×1920 and 30 fps on a base M1. In heavy scenes the preview resolution drops automatically. The final render is always at full quality.

### 4.1 Effects

- Each layer has an effect stack. Each effect is a WGSL pass.
- Effect parameters are defined by a schema (`motioon_model::EFFECTS`), with the values each takes (contrast -1..3, grain amount 0..1, …). The Inspector and the AI read the same definition: the renderer clamps to those values (an expression may go beyond them), an edit that sets one outside is refused, naming the range (`Session::execute`; a document that already has one still opens and draws clamped), and `get_docs` lists them. A custom shader that does not compile is left out and reported with the frame's failed expressions (`Compositor::render_errors`).
- A wide blur (also the one inside glow and drop shadow) works on a copy 1/2 to 1/16 the size and is scaled back up: its cost does not grow with the radius.
- Built-in effects: blur, glow, goo (a blur, then a hard edge where it is `threshold` opaque: shapes of a precomp that come close melt into one), drop shadow, color grade, chromatic aberration, displacement, noise/grain, vignette.
- The AI can write new effects with `write_shader`. The shader is validated with `naga` and its uniforms automatically become sliders.
  It runs as a compute shader: a fragment-only function (`fwidth`, `dpdx`, `textureSample`…) is
  refused with what to use instead. Its helpers: `sample`, `texel`, `size`, `time`, `scale`, and
  `layer_pos` / `area_pos` / `layer_size` to draw on the layer's own box; these names are
  reserved for parameters.
- An effect's `space` is the canvas (by default: its pixels, directions and patterns stay put on
  screen) or the layer: then lengths are in the layer's units (its world scale), directions turn
  with it, and grain, wave and vignette are worked out on the layer through an area-to-layer
  affine in the pass's parameters (`LayerPlace`); a custom shader's `scale()` is per layer unit.

### 4.2 Particles

- **Status:** particles are evaluated on the CPU by the model (`ParticleLayer::particles_at`, stateless) and drawn with vello. Compute shaders are used by effects only; a GPU particle path is still the plan for heavy emitters.
- **Deterministic:** The default model is stateless, i.e. a particle's state is computed independently every frame with `f(seed, age)`. For emitters that need a stateful simulation, a periodic checkpoint cache is kept.
- Ready-made presets: confetti, sparkle, snow, sparks, dust, bubbles.

---

## 5. Media layer (`motioon-media`)

Apple frameworks are accessed with the `objc2` family of crates.

| Job | Framework |
|---|---|
| Decoding, frame-accurate reading | AVFoundation (`AVAssetReader`) + VideoToolbox |
| Encoding | `AVAssetWriter`: H.264 and HEVC in MP4, ProRes 4444 with transparency in a QuickTime movie (`Codec`; the export leaves the composition's background out and renders transparent where nothing is drawn, straight alpha) |
| Audio decoding, mixing, playback | AVFoundation / Core Audio |
| Font discovery | Core Text (via fontique) |

- **Zero-copy pipeline (target, not built; frames go through CPU buffers today):** VideoToolbox → `CVPixelBuffer` → `CVMetalTextureCache` → wgpu texture → compositing → IOSurface → `AVAssetWriter`.
- **One way to draw a frame:** `motioon_media::Framing` is what a frame shows: the format asked for (else the main one), the document with its overrides and the brand applied, and the output size (even, for H.264). `FrameDrawer` draws framings one after another with one GPU renderer and one compositor, its pixels in the order asked for (`PixelOrder`: BGRA for GPUI and the encoder, RGBA for PNG files and agents' pictures) and a `Backdrop` saying what shows where nothing is drawn (black, nothing, or a component's background only where it shows nested). The export, MCP's pictures, the command line's `frame`, the Preview page's player and the editor's scene stills, component stills and component player use them (the editor's three on `frame_worker` threads, where of the jobs piled up for one key only the newest is drawn). The editor's canvas builds its frame itself: it draws the safe area and the text selection into the same scene and asks the same compositor for the layers' geometry and the text's boxes. Layers with effects are queued in the `FrameTarget` the renderer hands the build closure with the scene, so a scene is rendered with its own effects and nothing carries over to another frame.
- **Supported input:** H.264 / HEVC / ProRes, MOV / MP4, common image and audio formats. Formats such as WebM/VP9 are not in the first release. If needed, LGPL ffmpeg will be added later for import only.
- An SVG is a picture too (`motioon_media::decode_image` draws it with resvg at the size asked for; as an asset it is its own size with the longer side brought up to 1024): it is drawn again larger when it is drawn larger than it was read, so it is sharp at any size; importing keeps it an SVG.
- Pictures are read from their files no larger than the canvas, and again at about the size they are drawn when that is much smaller (a power of two, so a zoom reads few sizes; CoreGraphics averages them down): the GPU samples a picture without mipmaps, and a large logo drawn small flickered at its thin lines. `FrameRenderer` keeps vello's image atlas from being dropped on a frame without images, gradients or text (vello would still count the pictures in it as loaded, and they came back empty).
- vello's GPU buffers have fixed sizes, and a frame that needs more (hundreds of layers across a 1080p or 4K frame) is skipped whole without an error. `FrameRenderer` fills its texture with a colour vello never writes before each frame, so a skipped frame is seen, and draws it again in horizontal bands (2, 4, … up to 64), each needing a share of the buffers; a frame that fits in none is an error. Before, the frame before stayed in the texture: the editor froze and an export repeated it, then jumped. A band redraws all the geometry, so such a frame costs about twice as much.
- The system's fonts are found once for the process (`compositor::system_fonts`; the editor starts finding them as its window opens): each compositor used to look again, a fifth of a second. `FrameRenderer::resize` draws at another size with the same GPU device and renderers, whose making compiles vello's shaders.
- Decoded pictures are reused until their file changes. The media source checks loaded paths at most once per 250 ms, including file identity for atomic replacements, and invalidates every cached size on replacement, removal or restoration. Failed reads can retry sooner when requested again and the file changed. Its arrival revision also refreshes paused editor and result previews; unchanged files are not decoded again.
- The editor's Media list, timeline and workspace previews use a file-aware thumbnail cache (`thumbs.rs`). File identity and change time detect replacements even when modification time is preserved. Missing or unreadable pictures stop showing their old thumbnail and recover when the file returns; workspace media details fit the whole picture within their preview box.
- Video frames are read in order (`frames.rs`): a reader stays open per video and steps forward, so during playback and export the next frame costs one decode; a jump (a seek, a loop) starts again from the keyframe before it. A rotated video or one with transparency is read one frame at a time with `AVAssetImageGenerator` (`decode.rs`), as are thumbnails. Both give the same pixels. While the time is scrubbed in the editor (the playhead dragged, or the pointer over the timeline with scrubbing on) the editor does not wait for a jump: `AvMediaSource::set_scrubbing` has such a frame read on a thread, the video's last picture stands in, and the frame is drawn when it is there.
- A small cache of decoded frames (`source.rs`) serves scrubbing on the timeline.
- **Playing sound in the editor** (`player.rs`): the composition is mixed in chunks of half a second, the one playing and three seconds ahead (around the loop point), not as a whole: memory stays the same however long the project, and after an edit the sound is back once one chunk is mixed. A chunk not mixed yet plays as silence. Exports mix in chunks as they go; the analyses that hear a whole composition (loudness, captions from all the sound, speakers) still mix it whole.
- **Proxy media** (`proxy.rs`): a video larger than 1280 px on its long side gets a proxy in the project's `.cache/proxies/` (H.264 at 1280 px, a keyframe every 10 frames, named for the file's size and modification time), made by the editor in the background when the video is in the project. The editor reads it while the time moves (playing, scrubbing) and the original when the frame stands still; exports and the frames agents render always read the original. The Media tab shows the proxy's progress, and agents see a proxy being made among the editor's jobs in `get_overview`. A proxy is not part of the document: deleting `.cache` loses nothing. `frame_bench` with `MOTIOON_BENCH_PROXIES=1` measures playback with proxies.
- **Integrations** (`integrations.rs`; the start window's Integrations page, `home_integrations.rs`, reached from the strip beside App library and from the editor's toolbar; MCP `list_integrations`): outside services the app works with through the person's account, one table (`INTEGRATIONS`) of what each is and adds. They are the app's on this Mac, not a workspace's, so the page is the same in every workspace and shows with none. Connecting checks the key with the service and keeps it in the login Keychain (service `motioon.<id>`, through `security-framework`); an environment variable (`ELEVENLABS_API_KEY`) takes its place when set, and set but empty means not connected. Whether an integration is connected is kept apart, with no secret, in `integrations.json` in the app's support folder: windows ask it on every frame, and the Keychain is read only when a request needs the key, and once a run (the key is
kept in memory until it is disconnected), so a new unsigned build (which macOS asks about before it reads the Keychain) and the tests (each with a home of its own) never touch it to draw. Agents see what is connected but never handle a key; a tool that needs an integration that is not connected says where the person connects it.
- **ElevenLabs** (`elevenlabs.rs`; MCP `add_voiceover` with `engine: "elevenlabs"`, `list_voices`, `generate_sfx`; the Captions tab's Voiceover section and the Sound effects tab in the editor): the ElevenLabs integration. With it connected, voiceovers default to ElevenLabs; agents can still name `engine: "mac"`. Requests go through the system `curl` like the rest of the network, the key and body handed to it on its standard input (`--config -`), never on its command line; a busy answer (429, 5xx) is asked again twice, and a refusal carries ElevenLabs' own reason. Speech uses `/v1/text-to-speech/{voice}/with-timestamps` (MP3, `eleven_multilingual_v2` unless a model is named), whose character times become the script's words (`Spoken`, audio tags such as `[whispers]` left out), written next to the audio in the bundle as `<file>.words.json`; `captions_for_layer` takes those words rather than recognizing the speech (the script as written, timed exactly, no permission needed), and so does `captions_for_composition` when that voice is all the composition's sound. A request takes up to a minute, so the embedded Claude agent waits ten minutes for a motioon tool (`MCP_TOOL_TIMEOUT`) rather than Claude Code's one, after which it was told a sound had failed while it went on and landed. Sound effects use `/v1/sound-generation` and are placed on their onset or peak (`generated_sfx_commands`); they are the only sound effects the app makes (the Sound effects tab: a description, where it goes in, and the button). What was made is kept in the app's support folder (`elevenlabs/`) under a hash of what was asked, so the same request again spends no credits. The words file is data about its audio, not part of the document: without it captions fall back to recognition.
- **Reading the web** (`web.rs`: `inspect_website`, `import_url`, `add_font`, `import_workspace_media_url`): downloads go through the system `curl`, http(s) only, with time and size limits, all by one function (`download`: a page into memory, a reference video streamed to disk and cancellable). The media types it accepts, by MIME type and extension, are one table (`motioon_model::media_type`), which imports and the renderer's SVG check read too. Each host, the first and every redirect's (followed by motioon, not by curl), is resolved first and refused unless all its addresses are public (no loopback, private, link-local, carrier-grade NAT or documentation ranges); curl is then pinned to those addresses with `--resolve`, so a name that answers differently a moment later cannot reach the local network. motioon fetches directly and does not use an HTTP proxy (`--noproxy *`, no `~/.curlrc`): a proxy resolves the name itself and would bypass the address check, so a network that only allows the web through a proxy cannot read sites. A ZIP of brand assets is listed (at most 1024 entries), and its media entries are read in one run of `tar` as a stream whose sizes are checked before the bytes are read (30 MB a file, 100 MB in all); nothing is extracted to disk by tar, so an entry's path cannot place a file outside the staging folder.

---

## 6. Smart analysis (in `motioon-media`)

| Capability | Source | Use |
|---|---|---|
| Word-timed transcript | Speech, on device: SpeechAnalyzer through a small Swift program the library carries (`speech_analyzer.swift`), SFSpeechRecognizer for the languages it cannot do; word times are checked against the sound (pieces of several words split at their pauses, starts put in silence moved to where the word is heard) | Automatic captions, TikTok-style highlighted captions |
| Who speaks each word | A layer of sound each: which rises above its usual level; one recording: voiceprints (MFCCs, a background model adapted to each phrase) and pitch, phrases grouped bottom up (`voiceprint.rs`) | A color per speaker in captions |
| Face, human and subject tracking, saliency | Vision | **Smart reframing** across formats |
| Subject lifting (background removal) | Vision | "Text behind the person" effect |
| Beat and silence detection | Our own DSP code | Cuts synced to the beat, trimming silent sections |

The AI reaches these through separate MCP tools (`add_captions`, `analyze_beats`, `audio_levels`, `cut_silences`, `reframe`, `pin_to_subject`, `lift_subject`); there is no single `analyze_asset` tool.

---

## 7. AI integration

### 7.1 Embedded agent via ACP

- The editor is an **ACP client** (the `agent-client-protocol` crate, Apache-2.0).
- The agent process is launched with the user's installed CLI and session: `claude-code-acp`, `codex-acp` and other agents that support ACP.
- When opening a session, the editor tells the agent about its own **MCP server**. The agent uses the motioon tools directly. Embedded Codex uses the name `motioon_session` so a separately configured external server named `motioon` cannot replace the session endpoint.
- The agent is driven through `motioon_production::conversation::Conversation` (§3.10), attached to the editor's server: one undo step per message, and the editor's chat shows what it streams.
- Streamed text, tool calls and permission requests are shown in the chat panel. A call of a motioon tool runs without asking only when its title names the session's server exactly (`motioon_agent::motioon_tool`), and it is shown by what it did in the MCP server's tool catalog (`motioon_mcp::tools`: "Wrote the storyboard" and the kind of icon), the same words in the editor's chat and the start window's bar.
- The session history is stored under `chat/` and can be continued when the project is reopened.

### 7.2 Agent discovery and installation

When an agent is selected, the following is checked: are Node, the adapter and the `claude` / `codex` CLI installed? For whatever is missing, the user is told what; a missing adapter gets an Install button (`motioon_agent::InstallPlan`: `npm install --omit=optional --save-exact <package>@<tested version>` in the app's `agents/` folder, run in the background on the person's click, the command itself under "Run it yourself"). The adapters are Node-based; Node is looked up in PATH and in common install locations on macOS (apps opened from Finder have a restricted PATH). Details: [ROADMAP.md](ROADMAP.md), Phase 4.

### 7.3 Agent restrictions

Claude Code and Codex are general-purpose coding agents. Inside the editor they are restricted:

- Only the session's motioon tools and Claude's web search and web fetch are allowed (the web tools only read: to research a brand or a topic and read pages; they run without asking). Shell and general file editing tools are disabled. A permission request runs unasked only for a request of kind fetch or search, or one named exactly `WebSearch` / `WebFetch` or a tool of motioon's server (`runs_unasked`); a title that only mentions them is asked about.
- For Codex, a read-only sandbox and approval policy are used. When the switch to read-only mode fails, the conversation says so (its commands are still asked about one by one).
- The working directory is an empty folder (`…/motioon/agent-workdir`), not the project bundle: with the bundle as the working directory Codex edited `project.json` directly instead of using MCP.
- A system prompt is added: motioon usage rules, a summary of the document model, the preset catalog. Detailed documentation is fetched on demand with `get_docs`.

### 7.4 Backends are pluggable

ACP agents that run with the user's session are the primary path. The architecture is kept open to:
- Direct model access with an API key
- Apple Foundation Models (on device, for small jobs: naming, caption fixes, suggestions)

### 7.5 Applying changes

- **Live application:** The agent's changes show up in the editor instantly.
- One agent turn is grouped as a single step in the history ("AI: Added headline animation") and is undone with a single Ctrl+Z.
- Changed layers are highlighted briefly.
- While the agent is editing a layer, that layer is marked in the UI as "AI is editing".

---

## 8. MCP tool set (`motioon-mcp`)

### 8.1 Principles

1. **Few but powerful tools:** A single batch editing tool and a small number of reading/viewing tools. The model's context doesn't bloat.
2. **Atomicity:** An `apply_ops` call is either applied completely or not at all.
3. **Presets first:** Fewer tokens, more consistent results.
4. **The model must see:** Visual and numeric feedback tools are mandatory. An `apply_ops`
   reply says what the edit changed in the layout check of every format, in each composition it
   changed ("Layout to fix": the issues it brought and the ones its layers still have, said as
   work left, for text; a picture newly past the frame apart, as it may be meant; "Fixed": the
   ones it cleared; a dry run too; each issue to fix with the move that clears it, a hidden text
   with the `move_layer` that shows it; a thin shape newly across a text as information), and what an operation that stands for several changes
   changed (`set_speed`: the speed, the length, the captions), the keyframe times a keyframe
   operation left (`set_keyframe`, `remove_keyframe`, `move_keyframes`, `copy_keyframes`: one
   keyframe, or a set of them moved or copied, as the editor's timeline does), and "Layout
   check: nothing new to fix" when it checked and found nothing, and notes a value it changed that a format
   keeps its own of.
5. **The user's edits are protected by undo, not by locks:** an agent may change any value, and each call is one undo step in the same history as the user's own (see §3.7).
6. **Structured errors:** Every error includes its cause and, if possible, a suggested fix.

### 8.2 Tools

| Group | Tool | Function |
|---|---|---|
| Context | `get_overview` | Compact project summary optimized for the model |
| | `get_layers(ids, detail)` | Details of the selected layers |
| | `get_context` | The user's selection, playhead, active format |
| | `get_brand_kit` | Colors, fonts, logos, styles |
| | `list_presets(category)` | Easing, text animation, effect, particle, transition presets |
| | `get_docs(topic)` | Schema, script API (`.d.ts`), examples |
| Editing | `apply_ops(ops, dry_run?)` | Batch, atomic editing |
| | `apply_preset(target, preset, params)` | Shortcut for applying a preset |
| Viewing | `render_frame(t, format?, scale?)` | Single frame (PNG) |
| | `render_contact_sheet(t0, t1, n, format?)` | n frames from a range, in a single image |
| | `sample_properties(layer, props, t0, t1, n)` | Numeric sampling of property values |
| | `check_layout(format?)` | Safe area, overflow, contrast, minimum font size check |
| Asset | `list_assets`, `import_asset(path)` | Asset management |
| | `analyze_asset(id, what)` | Transcript, face/subject tracking, beats, silences |
| Code | `write_script(name, source)` | Writes a TS script, tries it in the sandbox, returns errors |
| | `write_shader(name, wgsl)` | Writes a WGSL effect, validates it with `naga` |
| Output | `export(format, preset)` | Render to file (**requires approval**) |

**Status:** the table above is the original design. The tools in the code today are `get_overview`, `get_docs`, `list_assets`, `list_presets`, `get_brand_kit`, `get_layers`, `list_layers` (the layers of a composition that match a time window, a kind or words, one line each as the overview writes them; a composition of more than 40 layers is counted by kind in `get_overview`, which lists only what holds its structure (precomps, parents and children, masks), its media and captions, and what is being worked on: the layers selected in the editor, those showing at its playhead, those the last three undo steps changed, those a scene starts with), `apply_ops`, `duplicate_layer`, `split_layer`, `trim_layer`, `arrange_layer`, `detach_audio`, `ripple_delete`, `undo`, `redo`, `render_frame`, `render_contact_sheet`, `render_transitions` (every frame of each transition, from two frames before it moves to four after it lands, one image a transition: found where scenes begin or, without scenes, where layers come in or go with a transition; `joins.rs`), `sample_properties`, `check_layout`, `add_captions`, `analyze_beats`, `reframe`, `lift_subject`, `inspect_website`, `import_url`, `add_font`, `run_script`, `rerun_script`, `write_shader`, `delete_shader`, `get_storyboard`, `write_storyboard`, `edit_storyboard`, `check_storyboard` (§3.8), `check_craft` (§3.8.1), `get_workspace`, `get_design_system`, `set_design_system`, `get_guidelines`, `write_guidelines`, `set_workspace_info`, `create_project`, `render_brand_board`, `list_workspace_media`, `add_workspace_media`, `import_workspace_media_url`, `describe_workspace_media`, `use_workspace_media`, `remove_workspace_media`, `add_workspace_font`, `use_workspace_font` (a whole font family, shared and brought in), `set_logo`, `set_anchor` (the anchor moved with the position following, as in the inspector), `fit_text_path` (a text laid on a half circle, circle or wave made to its measured length: `layer_ops::text_path_shape`, as the inspector's path buttons), `fit_with_blur` (a video shown whole in a format of another shape, over a blurred, muted copy of itself shown only there: `motioon_media::fit_blur_commands`, which the video inspector's "Fit whole over a blurred copy" calls too), `list_library`, `fork_from_library`, `list_components`, `render_component`, `use_component`, `save_component`, `list_skills`, `get_skill`, `write_skill` (§3.9), `rename_project`, `rename_workspace` (the names shown; folders keep theirs), `list_versions`, `delete_version` (the versions of the video made from the storyboard, from the project or from a version's own edit), `import_file` (a file on this Mac, from the project's folder or the user's media folders), `get_history` (`undo` / `redo` take `steps`), `audio_levels` (loudness over time, silences and the loudest moments: how an agent hears a sound), `list_fonts` (the brand fonts, the project's font files and the installed families, with the weights each has), `export_video`, `export_captions` (a captions layer as an .srt file, `motioon_mcp::export_captions_to`, which the editor's layer menu calls too; `import_file` reads .srt files into a captions layer), `add_voiceover` (speech from text with a voice of the Mac or of the person's ElevenLabs account, as an audio layer), `list_voices` (the voices of either), `list_integrations` (the app's integrations: which are connected, what each adds), `generate_sfx` (a sound effect made by ElevenLabs from a description, its onset or peak on the moment asked), `cut_silences` (pauses and filler words cut out of a voice, the gaps closed), `pin_to_subject` (motion tracking: a layer follows the subject of a video), `audio_loudness` and `normalize_loudness` (a mix's and each sound's loudness as platforms measure it, and the gain to a target), `find_speakers` (who speaks when in one recording), `list_generators`, `get_generator`, `use_generator` (the library's and the workspace's generators, run into the project under a new id) and `build_ui_demo` (a native UI demo from a generator), `save_scene_component`, `detach_component`, `set_component_asset` (components made from a scene, detached for local edits, their media swapped), `add_reference`, `list_references`, `inspect_reference` (pictures and clips kept as references, not footage), `list_motion_recipes`, `review_motion`, `record_motion_decision` and `propose_brand_rule` (motion recipes, a review of the timing, a decision kept for later, a brand rule offered to the user) and `ask_user` (a question with choices, answered in the editor's chat; the agent waits for it). `get_docs` gives a topic, or with `find` only the parts that mention something, several at once split by `|` ("move_keyframes|copy_keyframes"), each tool named leading with its own description. In place of `get_context`, `get_overview` ends with what the editor shows right now (selected layers, playhead, the format on the canvas, the open composition, jobs it is running): the editor writes that to the session (`EditorView`, not part of the document), so an agent connected from outside knows what "this" is too. `list_assets` (every asset with its file, size, length, file size, proxy and the layers that use it), `list_presets` (the ready-made things an agent can name, by kind) and `get_brand_kit` (colors and fonts with the layers bound to each) are the lookups. `check_brand` (`brand_check.rs`) is what is not on the brand: brand colors written out (or within reach of one) instead of bound, colors far from every brand color (white, black and grays are nobody's), text in a family the brand lacks, transitions the design system bans (`motion.banned`; any transition when its transitions are cuts only), captions in another look or position than its captions (fixed by `style_captions`); it ends with the `apply_ops` that binds what it lists. Captions in a brand with a caption look are judged by the look alone (their colors and font are the look's). In the editor, the Project tab (once Project) has a closed "Off brand · N" list with Bind in its header for the open composition, the same findings in the same words (a row selects its layer), and "Bind" applies every fix as one undo step (`brand_check::fix_commands`, `brand_check_ui.rs`). Not built: approval for exports.

**Both ways.** What an agent can do, a person can do in the editor, and the other way round (see AGENTS.md, "Agents first"). The left panel starts a script or a shader ("+" on Scripts and Shaders; the pencil opens the code in a window of its own, colored by tree-sitter (JavaScript; WESL, a superset of WGSL, for shaders) with line numbers; it opens at the top; ⌘S keeps it only if it runs or compiles, and otherwise shows the whole error in the window and marks the line it names; closing with changes that are not saved asks Save / Don't Save / Cancel; a shader no layer uses can be deleted there), reads a website into the brand kit (the globe on Brand colors) and fetches a brand font from Google Fonts with every weight it has (the arrow on its row). The Captions tab makes captions from all the sound or one layer, in a language or the user's languages, with one of the ready-made looks and a position; agents get the same with `add_captions` and the `style_captions` operation. A layer's "Add effect" menu lists the project's shaders under the built-in effects. "Shader" is the code in `shaders/`; "effect" is what a layer has, and a shader is one kind of it. Agents delete a shader with `delete_shader(name)`, which also takes its effect off the layers using it (one undo step; the editor deletes only a shader no layer uses).

**Implemented in v0 (Phase 2):** `get_overview`, `get_docs`, `get_layers`, `apply_ops`, `undo`, `redo`, `render_frame`, `render_contact_sheet`, `sample_properties`; later the layer edits (`split_layer`, `trim_layer`, …) and `export_video` (MP4, without approval: the instructions say to call it only when the user asks). Instead of temporary `$ref`s in `apply_ops`, the agent gives readable IDs itself; if it doesn't, they are derived from the name ("Rozet yazısı" → `rozet-yazisi`). The other tools will be added in the relevant phases.

### 8.3 `apply_ops` example

Newly created layers can be referenced with temporary names (`$title`) within the same call.

```json
{
  "ops": [
    { "op": "add_layer", "ref": "$title", "comp": "main",
      "layer": { "kind": "text", "name": "Title",
                 "text": { "content": { "bind": "product_name" },
                           "font": "brand.heading", "size": 96 },
                 "start": "0.5s", "duration": "3s",
                 "constraints": { "h": "center", "v": "top", "margin": "safe" } } },
    { "op": "apply_preset", "target": "$title",
      "preset": "text.rise_by_word", "params": { "stagger": "60ms" } },
    { "op": "set_property", "target": "$title", "path": "transform.scale",
      "keyframes": [ { "t": "0s", "v": 0.9, "ease": "spring(1, 180, 14)" },
                     { "t": "0.6s", "v": 1.0 } ] },
    { "op": "set_override", "format": "9:16", "target": "$title",
      "path": "text.size", "value": 120 }
  ]
}
```

Response: the created IDs, warnings (e.g. "Title exceeds the safe area in the 1:1 format") and conflicts.

### 8.4 Permission policy

- **Without approval:** All edits (they can all be undone).
- **With approval:** Exporting, importing files from outside the project, deleting assets, (originally also) overriding a property locked by the user, which no longer exists.

### 8.5 Security

- The MCP server binds only to `localhost` and is protected by a persistent token that motioon generates itself (`~/Library/Application Support/motioon/mcp-token`, readable only by the user). The "Connect to Claude Code / Codex" commands configure external clients. Embedded Codex does not inherit the external client's bearer token; it authenticates to the session endpoint with the ACP header.
- `export_video` only writes `.mp4` files (`.mov` for ProRes), and only next to the project bundle or into `~/Movies`, `~/Desktop` or `~/Downloads`: the agent reads untrusted content and the encoder replaces whatever is at the output path. With `formats` (several formats in one call) the `folder` is held to the same places, and the files never replace anything: a name already taken gets "-2", "-3", ….
- Scripts and shaders written by the AI run in a sandbox (see §9.4).

---

## 9. Script API (`motioon-script`)

### 9.1 Two kinds of scripts

| | **Generator** | **Component** |
|---|---|---|
| When it runs | Once, when written or when a parameter changes | Every frame |
| Output | Regular layers and keyframes | Scene nodes per frame |
| Editability | Full (every layer and keyframe) | Parameters (first release) |
| Good for | Intro animations, lists, scene layouts — most jobs | Charts, counters, audio-reactive visuals, patterns |

**The AI is steered toward generators first.** When a generator reruns, its layers are replaced in place (see §3.7).

### 9.2 Component example

```ts
import { defineComponent, p, group, rect, text, spring } from "motioon";

export default defineComponent({
  name: "Bar Chart",
  params: {
    data:    p.list(p.object({ label: p.text(), value: p.number() }),
                    { default: [{ label: "Jan", value: 40 }, { label: "Feb", value: 72 }] }),
    color:   p.color({ default: "brand.primary" }),
    stagger: p.duration({ default: "80ms", min: "0ms", max: "500ms" }),
    radius:  p.number({ default: 12, min: 0, max: 40 }),
  },

  render({ t, params, size }) {
    const max = Math.max(...params.data.map(d => d.value));
    const barW = size.w / params.data.length * 0.6;

    return group({}, params.data.map((d, i) => {
      const grow = spring(t - i * params.stagger, { stiffness: 170, damping: 18 });
      const h = (d.value / max) * size.h * 0.7 * grow;
      const x = (i + 0.5) * (size.w / params.data.length) - barW / 2;
      return group({ id: `bar-${i}` }, [
        rect({ x, y: size.h - h, w: barW, h, radius: params.radius, fill: params.color }),
        text({ x: x + barW / 2, y: size.h + 24, content: d.label,
               style: "brand.caption", align: "center" }),
      ]);
    }));
  },
});
```

- The `params` schema automatically turns into inspector controls.
- Each parameter is a keyframeable `Property` and can be bound to template variables.
- **"Convert to layers" (bake):** Component output can be converted into regular layers and keyframes.
- Giving nodes an `id` is supported in the API from the start. Per-node overrides are not in the first release and can be added later.

### 9.3 Generator example

```ts
import { defineGenerator, p, layer } from "motioon";

export default defineGenerator({
  name: "Feature List",
  params: {
    items:   p.list(p.text(), { default: ["Fast", "Secure", "Easy"] }),
    stagger: p.duration({ default: "250ms" }),
  },

  generate({ params }) {
    return params.items.map((item, i) =>
      layer.text({ name: `Feature ${i + 1}`, content: item, style: "brand.heading" })
        .at({ start: 0.4 + i * params.stagger })
        .layout({ h: "center", v: { stack: "features", gap: 32 } })
        .preset("text.rise_by_word")
    );
  },
});
```

### 9.4 Runtime

- **Engine:** rquickjs, plain JavaScript. Stripping TypeScript types with `oxc` is postponed. No type checking is done.
- **Validation:** Script output is validated against the schema at runtime. Errors come back with a line number and a suggestion: "`rect.fill` expected a color, got `undefined` (line 18)".
- **Purity and determinism:**
  - `Math.random` is replaced with a seeded RNG. `rng(seed)` is also provided.
  - `Date` is frozen.
  - There is no file system, network or timer access.
  - Only the `"motioon"` module and other scripts in the project can be imported.
- **Resource limits:** A memory limit and a per-frame time budget (~8 ms in the preview). When exceeded, the script is stopped and a clear error is shown.
- **Heavy work stays native:** Particles and effects are not computed in JS. Scripts only configure them.
- **Time unit:** A `number` in seconds.

### 9.5 Expressions

Small JS formulas bound to properties: `wiggle(2, 10)`, `loopOut()`, `value + time * 90`. They run in the same sandbox. In the UI they live in the "advanced" section.

One evaluator, `motioon_script::evaluate_expressions`, works them into a composition for the
engine, and `check_expressions` runs it for MCP before a change is applied. Both read and write
a property the way commands and tools address it (`motioon_model::path::LayerTree`: legacy
paths redirected, a default the document leaves out readable). A path the layer does not
have, an error in the formula, or a value the layer cannot take is reported (the inspector
shows it, MCP refuses the change) and the property keeps its own value.

---

## 10. Editor (`motioon-editor`)

### 10.1 Technology

- **GPUI** (Apache-2.0) comes through **gpui-kit** 0.10 (Apache-2.0), which pins the Zed snapshot
  its maintainer publishes as `gpui-pre` (0.3.12). The workspace names that same version as
  `gpui`, so there is one GPUI. The app starts with `gpui_kit::application()`.
- **Components:** the editor is moving onto gpui-kit's components (`gpui_kit::component`), in
  stages: the on/off switch (`theme::switch`), the tooltips (`theme::tooltip`), the icon
  buttons (`theme::icon_button`, `theme::quiet_icon_button`: gpui-kit's ghost Button, a Tab
  stop named and explained by its label, its tooltip the kit's own; `theme::labelled_button`:
  its secondary Button), the pill choice (`theme::pill`), the keycaps (`theme::kbd`: the
  kit's `Kbd` showing one key as `commands::caps_of` writes it, in the palette, the
  shortcuts sheet and the Inspector alike), the status chips (`theme::badge`: the kit's
  `Tag`) and the loading spinner (`theme::spinner`) are gpui-component's, their colors from
  the motioon theme (`kit_theme.rs`). A kit control keeps a press from moving the focus, so
  the editor's root view takes the focus back from an edit in place when anything is
  pressed: the edit is written as it would be on a click elsewhere. Kept the editor's own:
  the grouped tooltip (`GroupTooltip`, Inspector labels and the toolbar's pills: the kit's
  tooltip that slides from one control to the next is only on its own components), the
  rows of the dropdowns (`theme::menu_rows`, `menu_row_fill`; the dropdowns themselves are
  the kit's popover and focus trap; moving the plain ones onto the kit's `PopupMenu` is still
  to do) and the chat's selectable text (`text_select.rs`, drawn by the editor's markdown). Menus open in gpui-base's unstyled popover (`popover.rs`): it places a
  menu by its trigger, closes it on a press outside, Escape or the trigger, and holds the
  focus while it is open; the rows and the look stay the editor's. The popover takes its
  trigger through `trigger_with`, which gpui-base marks hidden (the hook its styled popover
  uses): check it on each gpui-kit update. A dropdown of rows is `Editor::popup_menu`, which
  takes its trigger. The right-click menus (a layer row's, `layer_menu.rs`, and the canvas's
  pick list) are gpui-kit's context menu on the row or the canvas: it opens at the press,
  moves with the arrows, runs a row on Enter or a click, closes on Escape or a press outside
  and gives the focus back to the editor. It builds the rows when it opens, so each action
  checks again that its layer is there; a row's content (icon, name, written-out shortcut,
  control-file target) is the editor's (`context_menu.rs`). Menus opened at a place rather
  than from a trigger keep their own placing: the marker editor and the color picker
  (`Editor::popup_at`), and the canvas zoom chip's menu. So does the performance readout,
  which leaves Space to playback while it is open. The start window's workspace and waiting
  menus open in the popover too: their triggers are its accessible controls made with
  `home_ui::popover_trigger`, which keep their focus and VoiceOver's press but leave the
  press, Enter and Space to the popover, so the focus goes back to the trigger when the menu
  closes. Every window's view sits in gpui-kit's `Root` (`root.rs`), which draws what
  floats over it (popovers, dialogs, notifications, tooltips); a window is found by its view
  through `root::find`. `gpui_kit::init` runs before the first window. `Root` sets the rem
  size to the theme's text size (12 px, not GPUI's 16): the editor sizes in pixels, and
  rem-sized helpers (`text_xs`, `p_2`, …) come out a quarter smaller than they read.
  Toasts are drawn by gpui-kit's notifications from the editor's toast model
  (`toast_ui::Toasts`, which `Editor::sync_toasts` mirrors into the window's list as the
  editor is drawn; the list's countdown and close button take a toast out of the model).
  The segmented strips of choices (`theme::segmented` with `theme::tab`, `home_ui::seg`) are
  gpui-kit's segmented tabs, which publish themselves to accessibility as tabs; the chosen
  one is painted in `theme::selected` (`kit_theme::SelectedScope`), and a press on a tab
  gives the focus to the window, as a press elsewhere does (`Segmented::focus_on_press`).
  The start window's modals (the reference trim, the item view of a component or a library
  item, a media file's view) open in
  gpui-base's unstyled dialog (`dialog::modal`), held open by the editor's state: it draws
  them over the page below the strip, keeps Tab inside, and closes them on Escape or a press
  beside them through the state; Enter goes to the control that has the keys (its Confirm
  passes the key on); it takes its focus handle through `focus_handle`, which
  gpui-base marks hidden: check it on each gpui-kit update.
  The editor's commands are one table (`commands.rs`): each row is a command's action,
  title, menu and section, palette icon, keys with their key context, and what it runs (in
  the editor, a tool, or the app). The actions, the key bindings (`bind_keys`), the editor's
  handlers (`commands::listen`, one loop), the menu bar (`menus::menus`) with a twin
  without a key equivalent for a command whose key has no ⌘ (`commands::FromMenu`), the
  palette's command rows and the Keyboard Shortcuts sheet (`commands::SHEET`) are made from
  it; tooltips and menu notes read a command's keys from the keymap (`commands::key_text`),
  so a key is written once. A new command is a row there (and a row of `SHEET` when it has
  keys: a test checks it). A command the start window runs too says what it does there
  (`Spec::home`: Play / Pause and Play from Start on the Result page and on a component
  played large, Scrubbing, ⌘K into the agent bar, Undo / Redo on the storyboard of an open
  project or the workspace's history): its keys are bound in the start window's
  context as well (`Keys::Home`, "Home && !Input") and its handlers come from the table
  (`commands::listen_home`); one that is not for the page or the focus passes the key on.
  The command palette (⌘K, `command_palette.rs`) is gpui-kit's Command: the kit draws the
  field and the list and keeps the highlight; the editor ranks the rows itself (its own
  filter, so the kit's is off) and draws each row's content, with the shortcut, because the
  editor's keys (`Editor && !Input`) are off while a text field has the focus
  and the kit would not find them. With nothing typed it opens on Recent (the last five rows run),
  then the selected layer's own rows and the work of every day (File, Panels, Formats, Edit,
  View…), the app's own menu last (`empty_rank`).
  Plain text fields are gpui-kit's `Input` (or `Textarea`) on an `InputState` the view owns,
  drawn in the view's own frame by `kit_field.rs` (`appearance(false)`, text size, line
  height and color pinned in px and the editor's colors, the accessibility label from the
  placeholder or `aria_label`): Width and Height of the format menu and the Preview
  (`ui::canvas::size_box`), the Media search, the Brand guidelines, Welcome's link and name,
  the searches (fonts, variables, sounds, shortcuts, the conversations), the minimum hold, a
  reference's URL and its Start and End, a marker's name and note, the voiceover, the easing
  value (applied on Enter or when the focus leaves it), and the message boxes of the
  editor's assistant and the agent bar (↵ sends, ⇧↵ starts a line, up to eight lines; a
  pasted image or image file goes with the message: `kit_field::pasted_media` in the field's
  `on_paste`). In the brand guidelines and the voiceover, which have a button of their own,
  ↵ starts a line. Their events are the kit's (`InputEvent::PressEnter`; `kit_field::submits`
  sends only a plain Enter with some text, `kit_field::sends` any plain
  Enter of a message box), and a view that closes on Esc listens for the kit's `Escape`,
  which the field passes on. The code window (scripts, shaders, the storyboard) and the
  storyboard's text on the start window are gpui-kit's code editor (`EditorState`, drawn by
  `kit_field::code`, made by `kit_field::code_state`): numbered and soft-wrapped lines, Enter
  keeping the indentation (one step further after `(`, `[` or `{`), Tab putting in two
  spaces, brackets and quotes not closed as they are typed, ⌘F searching. It is colored by
  the editor's own tree-sitter highlighter (`code_highlight::KitHighlighter`, JavaScript and
  WGSL in the editor's colors) through the kit's highlighter seam, so gpui-kit's
  `tree-sitter` feature (a second tree-sitter, no WGSL) stays off. The line a failed save
  names is a red band across its text (a range decoration); the gutter and line numbers
  are the kit's, in the editor's colors (the `highlight` part of `kit_theme.rs`).
  A value edited in place is typed into a `kit_field::EditBox`: one box a view keeps for
  every value (the editor's Inspector values, variables, caption lines and the text of a
  layer, typed on the canvas too; a brand value on the start window), holding gpui-kit's
  single-line state and its text-area state (two types in the kit) and switched between them
  as an edit opens (`EditBox::open` with a `kit_field::Look`: text size, line height, lines,
  flush with the value or padded as a field; a flush text area is pulled out by the 4 px the
  kit pads its lines with). The Inspector's number fields share another (`field_input`). Their
  keys are the editor's own actions bound over the kit's in the box's key context
  (`editor::fields::key_bindings`): in a number field (`InspectorField`) ↑/↓ change the value
  (⇧ ×10, ⌥ ×0.1) and an expression is worked out on Enter; in canvas text being typed on
  (`CanvasText`) ↑/↓ move the caret between the layer's own lines; in both and in any value
  edited in place (`InlineEdit`) Tab and ⇧Tab write it and open the next field, and the
  kit's `Escape` closes it, nothing written. The storyboard's brief and scene boxes are kit
  text areas whose accessibility node is the editor's (`accessibility::owned_text`, which
  scrolls the page to them; the kit's own node takes focus and a value but no scroll into
  view, so it is left out).
  The sliders (the timeline zoom in the playback bar, a sound's volume in the Inspector) are
  gpui-kit's slider (`kit_slider.rs`): a `SliderState` its panel owns (`TimelineView`, the
  Inspector's `InspectorUi`, the color picker's `ColorPickerUi`) keeps the value, maps
  the pointer, drags the thumb and publishes the slider to accessibility (with Increment and
  Decrement). They are gpui-base's pieces put together there, not gpui-component's styled
  `Slider`, whose thumb offsets are made for a 16 px rem and which has no room for the
  volume's 100% notch; the thumb is the theme's slider colors. The zoom slider holds the
  part of the way along (0–1) and `Editor::zoom_to_fraction` makes it the logarithmic zoom
  (its maximum follows the composition, which the kit's logarithmic scale cannot): a press
  on the track animates there, a drag follows at once. The volume's press opens a field
  drag (`start_slider`) and each change is previewed in 1% steps, held at 100% when near it
  (`slide_field`); the release is one undo step, as a field drag is, and a change with no
  press (VoiceOver's increment) is a step of its own. `sync_zoom_slider` and
  `sync_volume_slider` put them where the timeline and the document are as the editor is
  drawn (undo, an agent's edit, the zoom buttons), writing only a value that differs. The color picker's hue and opacity tracks are
  the same slider over a picture of what they pick (`kit_slider::color_track`, as gpui-kit's
  own picker draws its tracks): a press opens the picker's drag, each change is previewed and
  the release is one undo step, and `Editor::sync_picker_sliders` puts them where the
  picker's color is. The rest of the picker stays the editor's: gpui-kit's picker
  (`ColorPickerState`) holds the color as HSL sliders with no saturation/brightness square,
  commits every step of a drag, and opens in its own popover from its own button, while the
  editor's opens at a measured place (`popup_at`), carries the paint kind and edits its hex
  and opacity as inline values.
  The editor's main scroll areas (the timeline's rows, the left panel, the Inspector, the
  Assistant's chat) and the lists nested in the panels (`SmoothScroll::nested_scroll`) carry
  gpui-kit's scrollbar over their own `ScrollHandle` (`smooth_scroll::scrollbar`): it shows
  as the area scrolls (or, with the system set to always show scroll bars, while the pointer
  is over it) and is dragged or clicked to scroll. It is 10 px wide rather than the kit's 16,
  so the strip that takes presses while it shows stays within a panel's padding (on the
  timeline, zoomed to fit, it lies in the time after the composition's end; zoomed in, it
  covers the tracks' last 10 px while it shows). The wheel's smooth scrolling stays the
  editor's (`smooth_scroll.rs`) and moves the same handle, which the bar follows: each scroll
  area says it is one as it is drawn (`SmoothScroll::area`), and the wheel goes to the
  innermost one under the pointer that nothing drawn later covers. The menus
  that scroll (the format menu, the font and variable lists, the easing menu, the shortcuts
  sheet) have the same bar over a handle of their own.
  Long lists keep the editor's own windowing rather than gpui-kit's `VirtualList`: the
  timeline builds only the rows near the view (with gap boxes for the rest) and keeps an
  accessibility anchor for every row, which the kit's list, building only what is in view
  and taking no other children, can't hold; it would also lay out one extra row each frame to
  measure. The start window's Media and Components grids are sections of one scrolling page,
  and the kit's list must be its own scroll area. Chat messages wrap, and the kit needs every
  height before drawing.
- **Theme:** the components read gpui-kit's theme, which `kit_theme.rs` fills from `theme.rs`
  (gpui-kit's "primary" is the editor's accent, its "accent" the hover background). The
  editor's colors follow the system, so the theme is made again whenever `system::refresh`
  sees the appearance, accent or contrast change.
- **`vendor/gpui-pre-macos`:** GPUI's macOS platform at the version gpui-kit pins, with one
  fix (`[patch.crates-io]`): system notifications stay off outside an `.app`. The editor
  carries its Info.plist in the binary, which the original check took for a bundle, and
  macOS's notification center then ended the app at `gpui_kit::init`.
- **Accessibility** is GPUI's tree (AccessKit), which gpui-kit's components publish into.
  The editor's own drawn controls lay an invisible node over themselves (`accessibility.rs`):
  a role (a button; a tab, which macOS reads as chosen or not, for one of a set; a tree item
  for a layer row; a text field; a slider for the playhead), a label, a value and the actions
  asked of it (press, set the value, step, scroll into view in the scroll area the control
  is given), which call the same playback, selection and field editing paths as the mouse
  and the keys. Timeline layer rows keep
  their nodes when their visual rows are outside the viewport. GPUI builds the tree once
  something first asks for it, in the next frame (a background window under test draws that
  frame on `redraw`). Announcements still go to AppKit directly: AccessKit has none here.
- ⚠️ **Zed's code outside GPUI is largely GPL/AGPL licensed.** Components such as the editor, the agent panel and the markdown viewer are not copied or adapted verbatim.

The workspace publishes controls the same way. Its Media and
Components grids build rows near the viewport, driven by fixed row heights and the
page's scroll bounds. Scrollable controls stay available outside the viewport. The small
Media frame budget test compares warmed medians in the same release binary with
the grid window enabled and with all cards built. Run this comparison on an idle
Mac with the editor's background control file on. The measurement is UI frame
time; it does not measure video rendering. The large library scenarios use the
control file's `library-work` command to count thumbnail decodes and component still
attempts. Thumbnail requests are deduplicated while queued and while decoding.

Keyboard focus is one model in both windows (`focus.rs`). Tab and ⇧Tab are gpui-kit's: its
`Root` moves the focus through the window's tab stops and, while the focus is inside a focus
trap, only through the trap's, round at its ends (the innermost trap holding the focus wins).
A menu or a modal is made a trap with `.menu_trap(id, &handle)` (gpui-kit's `focus_trap`, plus
a press on its background that does not take the focus), so every tab stop drawn inside
belongs to it with nothing listed by hand. The kit's trap holds the keys only once the focus
is inside it, and the editor's menus open with the focus left where the keys reach the window,
so Tab (in the editor) and ↑/↓ (in both windows) pressed beside an open menu give the focus to
its container first (`focus::into_menu`, which reads which menus were drawn in the last frame).
A single-line gpui-kit field passes Tab on to the kit's root by itself; a text area does the
same inside an element made `.kit_tabs()`, where its Tab steps the focus instead of indenting.
A field registered with `focus::select_when_tabbed` has its text selected when Tab brings the
focus to it, and passes Esc on by itself; one that was not a tab stop (a search in a side
panel, a marker's boxes, the voiceover) is made `.kit_no_tabs()`, where Tab does nothing. The
Inspector's fields are not tab stops: their Tab commits and goes to the next field. A menu's
rows are stops too (`.focus_item(&focus_items, key, cx)`, the handle kept by key in the view's
`FocusMap`), as on the web: Tab and the arrows go from row to row (the arrows step as Tab does,
through the kit's root: `focus::step`), Enter or Space chooses (GPUI clicks the focused
element), and inside a row those keys are the menu's (`FocusItem` key context), not the
window's (next layer, play). A menu in a popover takes the focus when it opens and gives it
back to where it was when it closes; a press on a row does not focus the row. When what has
the focus is no longer drawn (a menu closed with the focus inside), GPUI's focus-lost event
gives it back to the window's view (`focus::return_when_lost`), so ⌘Z and the shortcuts reach
the window again. An editor dropdown's popover gives the focus to the menu's own box (its
trap), not to the popover's handle: a choice that takes the trigger away with the menu (a
background image chosen, a paint made solid) leaves no popover to give it back, and the
focus-lost event does it.

In the start window every action is a tab stop. Cards and pages' tabs go through
`home_ui::control` (the focus kept by id, the card scrolled into view when the keys reach
it, gpui-kit's focus ring). Buttons, icon buttons and values edited in place are gpui-base's
unstyled `Button` (`home_ui::pressable`): a tab stop that runs on Enter or Space and is named
for assistive technology, drawn in the start window's look, the keys' focus drawn as the
theme's ring inside its edge (`home_ui::ring`, as gpui-kit's tabs draw theirs), so it takes no
room. One below the fold is not scrolled into view when the keys reach it; a control is. A
command never looks like a link (`home_ui::ghost_btn` is gpui-kit's ghost Button), and
buttons, tabs and cards keep the arrow cursor, as on the desktop. A button shown only while
the pointer is on a card is either shown to the keys too when they reach it (a project's
delete) or is not a tab stop when the card's detail has the same command (a component's
play-large).

Grouped tooltips retain a window-local hover history so moving
between neighboring controls does not repeat the initial dwell.

A reusable design correction can be proposed through `propose_brand_rule`. The
tool captures the workspace and Guidelines, uses the assistant question channel
for the choice, and saves through `WorkspaceCommand::SetGuidelines` only if the
person accepts and the captured Guidelines still match.

### 10.2 Preview surface

- **Current path (validated in Phase 0):** vello → wgpu texture → readback to the CPU (BGRA) → GPUI `RenderImage`. A steady 60 fps at 1080×1920, constant memory. The cost: an 8 MB copy per frame and 30–45% CPU usage.
- **Target path (zero copy):** wgpu renders into an IOSurface-backed texture and the texture is handed to GPUI as a `CVPixelBuffer`.
- ⚠️ **GPUI limitation (seen in 0.2.2):** The `surface()` element only accepts the `420YpCbCr8BiPlanarFullRange` format (enforced in code with `assert_eq!`). Because this format keeps color information at half resolution, it blurs sharp colored edges and is not suitable for a motion graphics preview. Zero copy with RGBA needs a small patch (fork) that adds BGRA surface support to GPUI.

### 10.3 Panels

| Panel | Contents |
|---|---|
| Canvas | Preview, selection and transform handles, safe area overlay, format picker. The selected layer has a frame with square handles on the corners (drag: scale in proportion), the edges themselves (drag: scale across that edge only), a ring just outside each corner (drag: rotate around the anchor, ⇧ snaps to 15°), and a tag with its size under its lowest point. The frame, its handles and the tag, and the points being edited (a path's, the pen's, a stroke's widths), are drawn above the picture (`canvas_guides.rs`, like the snap guides), not in it, so a layer reaching past the edge of the composition keeps them there. Inspector number edits hide the frame while dragging and for two seconds after applying a change. Holding V temporarily hides canvas adornments. Right-clicking the canvas lists the active layers under the pointer in draw order and hovering a row previews its outline. The cursor shows which of these the pointer is on. Double click a text layer to edit it in place: the word under the cursor is selected, dragging selects another part, typing replaces the selection (shown live, written when the edit ends, taken back by Escape), ↑/↓ move between its lines, and a small bar above the selection (color with the color picker, bold, italic) or the Inspector's Styled parts styles it The view zooms and moves: a pinch or ⌘ + scroll zooms at the pointer (0.1× to 32× of the fitted picture), scrolling moves the picture, a two-finger double tap goes closer and back, `⌘+` / `⌘−` step, `⌘0` fits, `⌘1` is actual size, and `⌘2` frames the selection. The chip at the bottom right shows the scale and opens these three commands. The view is kept per project (`canvas_view` in the editor state), not in the document. The pinch comes as GPUI's `PinchEvent` (`on_pinch` on the editor's root); GPUI has no event for the two-finger double tap, so `gestures.rs` adds `smartMagnifyWithEvent:` to its view. The same pinch over the timeline zooms the time at the pointer. |
| Timeline | Layers, clips, keyframes, trimming, snapping, zoom, waveforms. The Layers header has a filter box (`layer_filter.rs`): typed words leave only the layers whose id, name, words or kind match, as `list_layers` does for an agent (the badge says "n of m"); it changes what the timeline shows, never the document.  With scrubbing on (the button next to the magnet, `S`; on unless turned off), the frame under the pointer is shown while it moves over the tracks, and the playhead waits where it was until the pointer leaves or a click moves it.  A layer with sound has two dots at the top of its bar, where its fade in ends and its fade out begins (`fade_in`, `fade_out`; dragging one inwards makes the fade longer), and the fades are drawn over the bar: an arc from the silent corner to each dot (the fade's own easing, as the mixer applies it), the part the fade takes away darkened above it, and the waveform lower under it. Opened, a sound's layer has a row for each fade that reads like a keyframed value: two diamonds with the easing between them. The diamond at the full end is dragged like the dot; the easing opens the easing editor on that fade (`Segment` with the path `fade_in` / `fade_out`), with everything it has for keyframes: presets, bezier handles, springs. |
| Inspector | Properties, keyframe controls, effect stack, script parameters, format overrides. A text layer has a Typography section (`font_ui.rs`): the family across (a searchable list of the brand fonts, the fonts in the project and the ones installed on this Mac, each shown in its own typeface), the style (weight by name, italic; only the weights the family has, and with a brand font another weight of its family) next to the size, line height next to letter spacing, the wrap width, then the alignment. A Path section bends the text or puts it on a line made to its length: Arc bends it (`curve`, with its degrees in a Curve field, animated from 0 to bend it from straight), Circle and Wave put it on a path round it or under it, with its offset and direction; a wave's points are edited on the canvas as a path layer's are (`path_edit::editable_points`). While points are edited, the selected point's position and its two handles are in the Inspector with their keyframe buttons (`shape_ui::point_rows`, for a path layer and a text's path alike): that starts its animation, and a drag on the canvas then writes the keyframe at the playhead. Several lines come from that width or from line breaks in the text: ⇧↵ adds one while the text is edited, on the canvas or in the Content box, which shows the lines and grows with them (↵ is done). Under it: the decoration (underline, strikethrough), the case (as typed, capitals, small letters, each word capitalized), and the numbers (proportional or tabular). Each writes the layer value an agent sets (`font`, `size`, `line_height`, `letter_spacing`, `curve`, `align`, `decoration`, `case`, `tabular_numbers`). Not in the model yet, so in neither place: justified text, lists, paragraph spacing, truncation. |
| Start screen | `home.rs` and its parts (`home_shell.rs`, `agent_bar.rs`, `home_screens.rs`, `home_design.rs`, `home_media.rs`, `home_library.rs`, `home_assistant.rs`, `home_ui.rs`, `home_data.rs`), shown when the editor is started without a project, where its window was last (`start-window.json` in the app's support folder, as a project's editor keeps its own). With no workspace yet (or "New workspace from a link"), Welcome: a link to the brand (or only a name); opened from a workspace's menu, the way back to it is at the top left, with its mark. "Draft the brand" makes the workspace and opens Drafting, where the workspace's own assistant (`WorkspaceChat`: a `ProjectChat` on the hidden `.cache/assistant.motioon` of the workspace) reads the site and sets the design system, motion, sound and guidelines: chips say how far it is while the brand board fills in, a line says what the agent is doing now and for how long, and a column beside the board lists what it has done and said, newest first; once drafted, the workspace opens on its first video; if the agent cannot start, the workspace opens with the reason. Otherwise the workspace opened last that still loads opens on its projects. A workspace whose folder was deleted (its parent folder still there) is taken off the list; one that does not load (its file unreadable, its disk not there) shows why, with Remove from the list and Open a workspace folder, and no agent bar. A workspace's screens have a strip at the top (`home_shell.rs`, the window's title bar: the workspace's menu with every workspace, each marked by its logo (the one for the window's light or dark look, on the ground it is made for) or else its initial, its settings, a new one, a folder, delete; the pages Projects, Brand, Components, Media, Skills as tabs, and the App library at the right end; "N waiting" with the agent's questions, answered there; the productions, downloads and conversations whose questions these are run in one app-level model, `running::Running`, which the start window and the editor observe and which closing a window, quitting and deleting stop and wait for) and **the agent bar** at the bottom of every screen but Welcome (`agent_bar.rs`), the one place the person talks to the agent: it talks to the open project's assistant, or with none open to the workspace's. A chip says what the words are about (the workspace, the page, the project, the scene being edited, the scene and moment at the result's playhead) and goes with the message; images go with it too (the + button, pasted, dropped on the window, or the result's frame at the playhead; files that are not images go to Media); a menu chooses the agent, its model and its effort (the session's `ConfigSelect` choices, `ProjectChat::set_option`; kept in `agent.json`, one record the editor's assistant reads and changes too: `prefs.rs`, which also reads the model an older editor kept per agent in `ui.json`). What the agent says comes up in a sheet over the screen (the current turn, the earlier ones on request, its tool calls in groups as in the editor's chat, its questions) and folds back into the bar (Esc closes what is open over the page, the topmost first: a menu, then the conversation); a turn that changed something ends in a line with Undo, and the line has its own close (`Entry::Changed`, undone by `ProjectChat::undo_turn`: its steps counted back, or, when they no longer add up but the document is still what the turn left, the document it began from put back as one step (`Session::restore`); a refusal is said in the conversation); while it works, Stop, and what is sent waits for the turn to end. Every conversation is kept in the workspace's `conversations/` (`ProjectChat::with_log`); the one kept last for a project or the workspace is shown again when the app opens, and goes on when the person writes (`ProjectChat::continuing`: the new agent is told its last lines; "New conversation" starts a file of its own) and "The whole conversation" reads and searches them all. Pages: the workspace's settings (from its menu, "<name> settings": the workspace's name, renamed in place, the brand as the agent reads it, the projects and design system at a glance, the recent activity, and "Since you were last here", the changes of the kept conversations), Projects (filters by state, cards with each project's scenes, "New project" turning the bar's next words into a new video; a workspace with no video shows its brand and starts to pick, each written from an idea (a launch film as one continuous take, a product film with the camera pushing into the real product, a brand sting where a shape of the logo morphs into the mark), and the bar's words make the first one: the bar has the keys there, so typing goes into it without a click), Brand (the brand board beside cards of the logo, colors, type roles, motion, sound, captions and the guidelines; the logo for light and for dark backgrounds each shown on its ground, picked from the workspace's images, chosen from this Mac or dropped on its place, a file not in Media yet added to it in the same undo step; each value edited in place as a `WorkspaceCommand` of a `WorkspaceSession`, with Undo; a family this Mac does not have is drawn in the window's own), Media (a search over what is said of each file, filters by kind, the files grouped by kind; a card opens its file in a view over the page, its picture as large as the window lets it and beside it what the agent sees in it, its tags, the projects using it; "Add media" taking files or whole folders: `motioon_media::files_in`, what is not media in a folder passed over; "Remove from the workspace" on an open file, after asking: `WorkspaceSession::remove_media` (`Session::remove_workspace_media` for an agent) takes it out of the list (and clears the logo when it is the logo) as one step and sets its file aside in `.cache/removed-media/`, where saving the workspace finds it again when an undo brings the record back; the page has Undo), Components (each card a still of the component, drawn by the engine with the workspace's brand; a card opens the component in the item view over the page, played in a loop in its formats as large as the window lets it (`component_preview.rs`; the stills and the player's frames are drawn on threads of their own, so the page opens at once and a card keeps the place of its still until it comes), and beside it what the agent reads, its variables, the library's newer version, remove; ← and → go to the previous and the next, Esc closes it), Skills (each a card with the storyboards that follow it; the one open as its SKILL.md rendered, with what follows it and the library's newer version; "Teach it from a video you liked") and the App library, a page of its own at the strip's right end (a card opens its item in the same item view: a component played as on Components, a skill's SKILL.md, with Fork or the update beside it; filters, and the app's components and skills in the brand with their versions: Fork, or the update to a newer version). "Open…" takes a workspace folder or a project. Deleting asks first (the window's own prompt): a workspace is taken off the list or moved to the Trash with its projects, a project (a card's trash button) is moved to the Trash; nothing is deleted for good. The agent's messages are markdown, in a list that follows the newest line (`chat_view.rs`). Long texts wrap and are cut at whole lines (`home_ui::Lines`): GPUI's ellipsis needs a width known before layout. A project's editor, when its window closes, goes back to the start window when it is open, and otherwise starts the start screen again on that project (`--show <project>`; the project a made video's edit belongs to); the Workspaces menu item brings the open start window forward the same way. And "Open in editor" in a project's title opens the video made last, at the format and moment shown, not the project it was made from. |
| Storyboard screen | `project_screen.rs`, in the start screen's window: a project opened from its card or right after a new video was described (in 9:16 and 16:9). Its title row: back to Projects, the name (a click renames it: `Command::SetProjectName`) with its length, formats and skill, and two tabs, Storyboard and Preview. Build progress is shown within Preview. The brief; the project's media, each chosen for the video or left out, "Add media…" importing files; the formats, turned on and off (`motioon_production::set_formats`); the storyboard as scene cards (a card's text changed in place, an open card removed by its trash button: an empty one at once, one with text after asking; or the whole storyboard as text), each change a `Session` command. While a video is made, the scenes it is made of are those of the storyboard when it started (its work copy): one written since waits for the next, and is not counted in "Building N of M". While a video is made the storyboard and the brief stay as they are (a note says so, with Stop), and the video plays on the Preview page as far as it is built: the player opens the copy the agent works in (`work.motioon`) and reads it again as each change of the agent's is saved, drawn as soon as the agent has put a layer in it (not only once it marks where the storyboard's scenes start; a spinner before), and played and scrubbed as a made video is, with the last picture of the video the agent looked at (`render_frame`, `render_contact_sheet`, `render_transitions`: kept by the MCP server, `MotioonServer::last_looked`, read through `Production::looked`) under how far it is, beside how far it is (its scenes, what the agent is doing) in place of Download and the checks; "Make the video" goes there, and the storyboard's "Watch it being made" too. The editor opens as a window of the same process, so the video goes on being made while it is open; its toolbar shows "Making the video · N of M" for its project (`running::making`, which editor windows observe), a click on it bringing the start window to the front. A video is made in the start window's process; a production left building when the app closed shows as Stopped, with why, not as a storyboard. A turn the agent's service cuts off with an error, or an agent that quits, is sent again with a note to go on from what is already in the project (first to the same agent, then to a new one on the same MCP server; `RETRIES`), so the scenes built stay. A production whose agent still did not end its turn itself (it kept failing, out of time with nothing built) is Failed with why in plain words, not published as made (`unfinished`); one out of time with layers built is reviewed and published as it is; the agent's own error text is kept in the record (`agent.errors`), not shown; the Preview page says so over the video made before, if there is one. The assistant (`motioon_production::chat::ProjectChat`: the MCP server and an agent on the project's session, no editor) is talked to in the agent bar: one conversation through the project's steps. On the Storyboard tab its session holds the project and it changes only the storyboard; on the Preview page the same conversation goes on with its session on the video shown (`productions/<id>/edit.motioon`, `ProjectChat::switch`, a note with the next message saying which is open), where it adds a format, retimes or restyles. The production's formats and their layout check are read again after a change there or in the editor (`motioon_production::refresh`). Its player plays and pauses with Space (⇧Space from the start, the button left of Play as in the editor) and, with scrubbing on (its toggle at the right of the time bar, as in the editor; S; the editor's choice in `ui.json`), shows the moment under the pointer over the scenes and the time bar, going back to the playhead's when the pointer leaves; a press keeps it. The format's safe area is drawn over the frame as on the editor's canvas (the outside dimmed, the edge dashed), with the editor's menu at the card's top right: Hide, the platforms that fit the format (one chosen sets the edit's safe area, `SetFormatValue` in a session of its own) and Platform UI (`reel_ui::platform_ui`, drawn over the frame); shown or not and the platform's UI are the editor's choices too (`show_safe`, `reel_ui` in `ui.json`). "Write the storyboard with AI" sends the brief, the formats and the media. Under the storyboard, **Make the video** (`result_view.rs`) starts a production (`motioon_production::start`, held by the process's running work, `running.rs`, so it goes on while other screens are shown; project cards say "Making the video…" / "Video ready"); while it works, what it is doing and Stop. The brief card shows the workspace's skills as chips: the one chosen is the brief's `Skill:` line. Once made, the video comes first on the screen: a tab per format, the edit played live by the engine (`motioon_media::FrameDrawer`, no file; its sound mixed and played by the editor's `Player`, which is the clock while it plays; the time kept across tabs), play from the start, play / pause, a bar to click or drag a moment on, the scenes under the player going to their start, a version picker (each production made; one is moved to the Trash from it, after asking), and Download: the formats ticked, at ½×, 1× or 2×, 24, 30 or 60 fps, as H.264, HEVC or ProRes 4444 (`export_format_as`, on a thread, with its progress); the preview reads the edit again when its file changes (after the editor). "Open in editor" in the title row opens the editor on the made edit at the tab's format and the playhead, or on the project itself before a video is made: a window of this process (`home::open_editor_here`), so the start window stays and a video being made goes on. While it is made the editor opens its work copy and follows the agent's changes without saying each one; when it is done the work copy is published as the edit and the editor goes on there (`Session::moved_to`), so what is changed in the editor is saved in the made video. |
| Brand kit in a workspace | The Project tab's (once Project) brand colors and fonts: the project's own rows as before, then the workspace's values it does not override, marked as the workspace's, with Override (copies one into the project's brand kit). While the workspace's design system is empty, "Make it with AI" asks the assistant to make it from the workspace's links. Every brand picker (colors, font roles) offers the workspace's values too (`Project::effective_brand`). |
| Left panel | Its rail in the order of the work: Media, Elements, Background, Sound effects, Captions, Storyboard, Project; ⌥⌘1 to ⌥⌘7 open them (named with the key in each icon's tooltip, and as Panels in the command palette). The Background tab is the one place for the composition's background (`background_ui.rs`): the brand colors, a palette and gradients as compact swatches, then the fill and an image or video; the inspector shows the background as one row while no layer is selected, and a click on it opens the tab. |
| Storyboard | The left panel's Storyboard tab (`storyboard_ui.rs`): the brief (its first lines, "Show all of the brief" for the rest in markdown), then a card per scene with its range and its length against the written one (in the warning color when they differ by more than a frame), its priority, and its Visual, On screen and Audio lines (three lines each; the scene the playhead is in shows all of itself, with its purpose). Labels written in markdown (`**Visual:**`, a list item) read the same (`motioon_model::storyboard::scene_fields`). A click on a placed scene moves the playhead to it; on one not on the timeline yet, places it at the playhead. "Write" / "Edit" opens the text in the code window (⌘S saves through `replace_commands`); "Write with AI" and "Make the video" send the assistant the request. A band under the timeline's ruler shows the open composition's scenes; a click goes to a scene's start. A placed scene's card shows the frame at the middle of its range in the format on the canvas (`scene_stills.rs`: drawn on a thread of its own with its own renderer and compositor, asked for again only when the document, the range or the format changed; the card keeps its last frame until the new one comes). |
| Assets | Media, brand kit, components, presets. The Media tab lists the project's media by kind (video, images, audio, then the sound effects in `assets/sfx/`, where projects kept the old built-in bank's sounds), each group under its name and count, with lengths under a minute in seconds; Add files… is in its header, a search field joins it once there are more than eight, and a row's add button shows while it is pointed at. |
| Chat | Agent selection, messages, tool calls, permission requests. Tool calls one after another are a group that opens while one runs and folds when they are done (`chat_view::tool_group`); the agent bar of the start window shows its conversation's tool calls the same way. |
| Toasts | What just happened, at the top center: status, errors and undo offers in one stack (`toast_ui.rs`), inverted against the theme, the newest in front |
| Easing editor | Visual editing of a segment's easing in the Inspector: preset menu, Curve / Spring tabs, draggable bezier handles (`easing_ui.rs`). Below it, a graph of the property's value across all of its keyframes (the selected transition highlighted, the playhead marked); dragging a keyframe there changes its value (up and down) and its time (sideways, between its neighbours); a double click on the curve adds a keyframe, on a keyframe removes it; the selected transition's two curve handles can be dragged there too. |

---

## 11. Commands, undo and saving

- Every change to the document is made through a **command**: the user, the AI and generators all use the same path.
- The undo/redo stack works on commands. One agent turn is recorded as a single group.
- In the editor every edit goes through `Editor::run` (`editor/edit.rs`): a click, a typed
  field, a drag's release and a background job's result alike. A caller builds
  `Edit::set(layer, path, value)` or passes a `Command`; `run` writes a layer value to the
  format on the canvas (`SetInFormat` outside the main format, `SetLayerValue` on it), runs
  the batch as one undo step through `Session::execute` and shows a refusal as an error
  toast (`try_run` leaves the refusal to a caller that says it its own way). A drag shows
  its edits with `Editor::preview` and runs what it last showed when it is released.
  The start window's pages change a project or a workspace through `home::run` (on a
  `Session` or a `WorkspaceSession`): one undo step, a refusal said in the model's words on
  the error line of the page it was made on, and an earlier message of that line taken away
  when a change goes through. The Inspector's number fields are a layer's or the open
  composition's (`FieldOwner`), read and written through the same field paths.
- Layer, composition and format fields are changed by path (`transform.position`,
  `effects.0.radius`). `motioon_model::path` is the one place for paths: reading and writing
  a value tree by path, the defaults a document leaves out (read as their value), what a path
  holds (`path::info`: its unit, whether it can be keyframed; the editor's fields go by it),
  and `path::patch`, the routine `SetLayerValue`, `SetCompValue` and `SetFormatValue` share.
  The fields each of them may write are kept beside the struct (`Patch::WRITABLE`), and a
  refusal names them.
- After every command `project.json` is rewritten atomically (`bundle::write_atomic`: temporary file, flushed to disk, renamed; a file that already holds the text is left alone), so a crash loses at most the command in flight. A failed save keeps the change in memory, shows "Not saved" in the editor and is retried until it succeeds (`Session::save_error`).
- If the file changes on disk (another process, a hand edit), the session reloads it as one undo step ("External change"); the earlier history stays usable. The project's and the workspace's sessions notice it the same way, by the files' times (`bundle::DiskWatch`).
- Documents carry a `schema_version`. Older documents are upgraded on load by the steps in `motioon_model::migrate` (the original is kept as `project.v<N>.json`; if it cannot be written, the load goes on and says so on stderr); documents from a newer motioon are refused with a clear message.
- **Not done:** an append-only command journal under `journal/`. It becomes worth it when rewriting the whole document per command gets too slow for large projects.

---

## 12. Distribution

- DMG + Developer ID signing + notarization
- Automatic updates: **Sparkle**
- Payments and license management: a provider such as Paddle or Lemon Squeezy (to be decided)
- **The Mac App Store is not used:** The sandbox prevents launching the user's CLI agents and accessing session files.

---

## 13. Test strategy

| Layer | Method |
|---|---|
| Shared | Tests don't look at `examples/` but at a single test project: `tests/fixtures/full.motioon` (the main composition is the basic scene; the text animation, template/precomp, effect/particle, script/expression/shader, audio/captions and media scenes are separate compositions; shared formats, overrides, variables, brand kit, assets). The examples can be changed freely. |
| `motioon-model` | Unit tests: commands, undo/redo, override resolution, migrations |
| `motioon-engine` | Golden image tests (`crates/motioon-engine/tests/golden.rs`), tolerant pixel comparison. To regenerate the references: `MOTIOON_UPDATE_GOLDEN=1 cargo test -p motioon-engine --test golden`. Text is drawn with the Figtree files in the test project (`assets/fonts`), not with a system font, so the references don't change with the macOS version; the tests give the compositor the bundle (`Compositor::set_asset_root`) and assert that the fonts were loaded. |
| `motioon-script` | Sandbox limits, determinism, validation errors |
| `motioon-mcp` | Scenario tests: a sequence of `apply_ops` → expected document and render |
| `motioon-editor` | Scenario tests (`tests/scenarios.rs`, run with `--ignored`): the real editor in a background window, driven through the control file by named targets (`layer-dblclick title`, `target-click pick-bold`), checked against the saved project |
| Components | The component gallery (`gallery.rs`, `motioon-editor --gallery`): every start window control in each of its kinds and states (buttons, choices, fields, the slider, a menu in its popover, a modal, toasts, badges, labels, the scene strip and the page's layout pieces) and the pages' own pieces, drawn by the functions the pages draw them with on made-up projects (project cards in each state, workspace menu rows, storyboard scenes, the agent's question, media cards, and the agent bar: its suggestions, the lines over it, the conversation and earlier turns, and the bar idle, at work and with no agent; the agent menu and attached images; the Brand page's board, cards, rows and values typed in place; component, skill and library cards; and the result screen's Download and Checks cards in each export state), in the light and dark looks. Its tests are gpui-kit's UI integration tests (`#[gpui_kit::test]`, `gpui-kit/test-support` in development): a headless window where each control is pressed with the pointer and reached by Tab and run by Enter, a press is shown to leave the focus where it was, and a disabled control to do nothing; the menu opens under its trigger and closes after a row runs, the modal closes on Escape or an answer but not on a press inside it, a field takes what is typed, the slider follows a drag, a project card's delete button deletes without opening the project, the agent bar's controls run and its tool calls unfold, and a card's own buttons (fork, preview, remove) do not open the card. A scenario opens the gallery itself. |
| Start window | Headless start window tests (`start_window_tests.rs`, `start_window_scenarios.rs`): the real start window in gpui-kit's test window, on a home of its own, driven by the scenarios' commands through the same `debug_control` targets (marked in unit tests too), the work of the window done between steps. Thirteen scenarios moved here run in about a second; as background-window scenarios they took 140. What needs an editor window, the accessibility tree, a measured frame, a popover's Tab and Escape, a project's own screen or a component's still stays a scenario. |
| AI quality | The evaluation set (`crates/motioon-agent/evals/prompts.json`, run by the `eval` example): a real agent does each task and the result is checked against what the prompt expects; run when prompts, tools or presets change |

---

## 14. License notes

| Component | License | Status |
|---|---|---|
| wgpu, vello, parley, rquickjs | MIT / Apache-2.0 | OK |
| Hugeicons free icons (editor UI, stroke-rounded; the set in `resources/hugeicons/`, the SVGs used under `crates/motioon-editor/assets/icons/`, embedded in the binary; a few filled or combined from it) | MIT | OK; the license text goes with them |
| gpui | Apache-2.0 | OK (Zed's other code is GPL — not used) |
| agent-client-protocol, rmcp | Apache-2.0 / MIT | OK |
| Codecs | Part of macOS | The patent license is in the operating system |
| Bundled fonts (Figtree in the test project) | OFL | OK |
| ffmpeg (later, optional) | LGPL build only, dynamic linking | Must be used carefully |

⚠️ This table is general guidance, not legal advice. It must be verified with a lawyer before the product ships.

---

## 15. Open issues and risks

| # | Topic | Risk | Plan |
|---|---|---|---|
| 1 | Anthropic's and OpenAI's policies on using the user's session in third-party apps | **High**: the product's core assumption | The current terms of use will be verified before going to market. The Claude adapter is based on the Claude Agent SDK; the SDK documentation may restrict unapproved third-party products from offering claude.ai sign-in. Backends are kept pluggable. |
| 2 | GPUI ↔ wgpu preview integration | Low | Validated in Phase 0 via the CPU copy path (60 fps). Zero copy needs a GPUI patch (§10.2). |
| 3 | GPUI API churn | Medium | Pinning to a commit, controlled updates |
| 3a | The editor runs on `gpui-pre`, a Zed snapshot published by gpui-kit's maintainer, not the official `gpui` crate | Medium | GPUI is updated with gpui-kit, at deliberate intervals. |
| 3b | GPUI compiles its shaders at build time with the Metal Toolchain | Resolved | The Metal Toolchain is required on the development machine: `xcodebuild -downloadComponent MetalToolchain`. It must also be installed in CI. |
| 4 | Support for images in MCP tool results in Codex and other agents | Resolved | Claude and Codex both see them: the evaluation prompt `sees-the-picture` asks what animal a workspace's brand mark is, which only the picture `render_brand_board` returns shows (the media's name and description do not say), and both answer it with that one call. Other agents are checked the same way when added. |
| 5 | Caption quality: the Speech framework misrecognizes proper names ("motioon" → "motive") | Low | Hint list (SpeechAnalyzer's contextual strings) + the agent fixing the transcript; SpeechAnalyzer is used where it has the language; if needed, whisper.cpp for the others |
| 6 | Payment and license provider | Low | To be chosen in the distribution phase |
| 7 | The ACP adapters' Node dependency (≥22) and installation | Medium | The app installs a missing adapter at the tested version on the person's click (Install in the Assistant or the start window's agent menu, `motioon_agent::InstallPlan`); Node itself must be installed; for distribution, Node + adapters will be bundled with the app or installed on first launch |

---

## 16. Roadmap

The phase-by-phase record (what was built, findings, deferred items) is in [ROADMAP.md](ROADMAP.md).

| Phase | Topic | Status |
|---|---|---|
| 0 | Technical validation prototype | ✅ |
| 1 | Engine core and CLI | ✅ |
| 2 | MCP v0 (without the editor) | ✅ |
| 3 | Editor v0 | ✅ |
| 4 | Embedded agent | ✅ (except provenance tracking) |
| 5 | Social media core: formats and layout, text animators, brand kit / variables / precomps | ✅ |
| 6 | Media and smart analysis: image and video layers, audio, automatic captions, image and rhythm analysis | ✅ |
| 7 | Effects and particles | ✅ |
| 8 | Scripts | ✅ |
| 9 | Polish and release | not started |
| 10 | Workspaces and storyboards ([WORKSPACES.md](WORKSPACES.md)) | storyboard done (10b); workspace model and agent tools (10a, part) |


### Motion production and reusable packages

Project schema 9 adds reference records, generator parameter definitions, path stroke trim,
seamless-loop intent, motion cues, precomp source offsets and component-use media mappings.
Workspace schema 2 adds motion roles and forked generators. Absent fields preserve older
project behavior. Project schema 10 adds `pitch` on video and audio layers: semitones
(-12..12) the sound is shifted by, its speed kept, played by the mixer's WSOLA grains (those
that keep the pitch at another speed) read at 2^(semitones/12); the `set_pitch` operation sets it
and `get_overview` shows it in `sound=[…]`; in the editor, "Pitch (semitones)" in a video's or a
sound's inspector (−12, −5, −3, 0, +3, +5, +12). Project schema 11 adds `blend` on a fill or
stroke paint (`Paint::blend`: how it mixes with the paints under it and what is under the layer;
`get_overview` shows `fill_blend=` / `stroke_blend=`). Schema 12 adds `space` on an effect
(`EffectSpace`: `canvas` by default, or `layer`, where its lengths, directions and patterns are in
the layer's own coordinates; a custom shader gets `layer_pos`, `area_pos` and `layer_size`, and
`scale()` per layer unit). Schema 13 adds `pass_through`, a blend mode for a precomp only (its
layers blend with what is under it). Schema 14 adds `transition_in` and `transition_out` on a layer
(`Transition`: a kind (fade, slide_left / right / up / down, zoom_in, zoom_out, blur), a duration,
half a second by default, and an easing; a kind alone is read as that kind for half a second): how
the layer comes in from its start and goes up to its end, applied at the moment drawn over its own
opacity, position, scale and effects (`motioon_model::transition::apply`), so its keyframes stay
its own. A split hands the transition out to the second part. Schema 16 adds the wipes
(`wipe_left` / `right` / `up` / `down`): nothing moves, the renderer clips the layer to the part of
the frame the edge has crossed (`transition::wipe_clip`). Schema 15 (workspace
schema 3) adds `size` on a brand font, a type role's size in pixels at a 1080 px shorter side; a
text binds it with `"size": {"var": "brand.<role>.size"}`, resolved per format scaled to its
shorter side (`Project::resolve_bindings_at`). A workspace has no migrations: a newer field
reads as absent and the version bump keeps an older motioon from dropping it. In the editor, a role's size is set in the Design system tab and the project's brand fonts, and the text inspector binds Size to a brand type size through the variable picker (`bindable_number`). The `transition` operation of `apply_ops`
(`transition::at_cut`) puts one at a cut, a time or a scene's start: the top-level layers ending
there go and those starting there come in (or the layers named), what goes runs the transition's
length past the cut so both are seen, a crossfade fades only the layers on top, and clip sounds
there fade over the same time; without a kind it takes the design system's `motion.transition`
words, else a fade. `get_overview` shows `in=` / `out=`, the reply says what goes and what
comes, and the layout check passes over a layer while it is in a transition. In the editor, the inspector's
Transitions section, under Timing, sets them per layer (`transition_ui.rs`: In and Out, each a kind
or None and, once set, its length), and the timeline shades
the part of a bar a transition takes. The layer menu's "Transition at its start" and "at its end" (top-level
layers, shown only where there is a cut) put one at that cut through `transition::at_cut`, as the
op does. Reference media stays separate from the footage list; sampled frames go
through MCP to the existing agent, which writes observations into the Markdown storyboard.

The production worker retains one agent and document session for the build and at most two
repair rounds under one deadline. The first repairs the review's targets; the second is the
director's pass, which runs even when the first changed nothing: the agent judges the video as
a creative director and then a viewer on a phone would, against the amateur tells of the craft
docs (the same shot twice in a row or one ground throughout, nothing filling the frame, a
still camera while a detail ticks, cuts that match nothing, a first frame not worth stopping
for, an end where the mark and the action are not the biggest things, sound that does not
carry it), and fixes the three that make it look most amateur with a different shot rather
than a nudge. The first message asks for a shot list before any layer: each scene's Visual
line opens with its shots (Type, Macro, Fly-through, Wall, Hero, Split, Data, Field), never
one kind twice in a row. The standard itself is in the MCP server's instructions, which every
agent reads, and in get_docs topic craft; the embedded agent's own system prompt only says
where it runs.
Sampled findings and evidence are stored with the production
and tied to the document and asset metadata. Findings are candidates; editorial observations
are separate. The working edit is renamed once, after verification of the current document, even when
that ends past the production's time: the agent's turns are over and the edit passed its
checks, so the time went to waiting and the video is kept. An agent that runs out of time
with anything in the video (layers in its main composition: still building, in a repair round
or the director's pass) leaves a built video: it is reviewed as it is, with a note saying so,
and published rather than thrown away. A version that failed that way before this keeps its
`work.motioon`, and `motioon_production::recover` publishes it the same way (the `produce`
example's `recover`). Layers that jump at the same moment
(a whip, a group sliding out) are one jump candidate listing them all, so one move does not
fill the repair targets.
A failed review stops production, and the final editorial turn must leave the reviewed edit
unchanged.

Media-bearing components use `components/<id>.motioon/`; legacy JSON components still load.
Dependencies are copied by content hash. A linked use materializes a local snapshot, with
stable namespaced layer and variable IDs and independent media replacements. Design refreshes
use the same materializer; an unavailable package leaves the last local snapshot active.
Detach a linked use to edit its shared design locally. Workspace metadata points to the new
package only after its manifest has been written, and a failed save leaves history intact.
