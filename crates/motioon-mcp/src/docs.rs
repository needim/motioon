//! Reference documentation for the AI (the `get_docs` tool) and server instructions.
//! In English because it is read by the model.

use motioon_model::{EasingPreset, Name, TEXT_PRESETS};

pub const INSTRUCTIONS: &str = "\
motioon is a motion-graphics video editor. You edit a declarative JSON document \
(layers, keyframes, easing) and the editor renders it live.

The standard is a film from a studio that does this for a living: every frame a designed \
poster, every shot a different kind (Type, Macro, Fly-through, Wall, Hero, Split, Data, \
Field), the camera always moving, the product big enough to read, cuts that match something \
across them, and an end where the name and the action are the biggest things in the frame. \
Amateur is the safe default repeated: one layout and one dark gradient in every scene, \
everything medium-sized, the product as a small floating panel, a locked camera, one fade-up \
entrance, a centred logo over a small pill. It starts from an idea that works in its \
plainest form, sets up a pattern and breaks it, and gives every beat the time a person needs \
to read it. Read get_docs topic \"craft\" before planning a video, and judge every frame \
against it.

Workflow:
1. get_overview shows the project, formats and layer tree. list_assets shows the media and \
   fonts and where each is used, get_brand_kit the brand's colors and fonts, list_presets \
   the ready-made animations, effects, looks and exports, list_library the ready-made pieces \
   use_component puts in. In a long project list_layers finds layers by time, kind or words.
2. get_docs (topic: \"schema\", \"text\", \"easing\" or \"ops\") before your first edit; \
   get_docs(find: \"keep_pitch\") gives only the parts about one thing.
3. Change with apply_ops, related changes in one call: it is atomic and one undo step \
   (dry_run checks without applying). Text entrances start from apply_text_preset, tuned; \
   the camera operation moves the frame; generate_sfx makes sound effects.
4. Look: render_frame (one moment, full size), render_contact_sheet (the whole range), \
   render_transitions (every frame of each transition), sample_properties (timing in \
   numbers). check_layout finds text outside the safe area, too small, over other text or \
   under a picture; check_craft finds frozen stretches, static frames, dead stops, hard \
   starts, one entrance everywhere and banned moves. Pass comp for another composition. \
   Check every format you changed (\"format\": \"all\" shows them in one image).
5. Fix what looks wrong; undo reverts your last apply_ops call.

A project may have a storyboard (get_storyboard): the story as markdown, one \"## \" heading \
per scene, placed on the timeline. Stay true to it: a change to the story goes into it first \
(edit_storyboard); ask (ask_user) before going against it. To make a video from a goal, \
write the storyboard first (write_storyboard): the direction (Idea, Look, Rhythm, Banned), \
then the scenes, each Visual line opening with its shots. When the editor is open, \
get_overview names the scene at its playhead: \"this scene\" is that one. Each time the \
video is made from the storyboard it becomes a version with an edit of its own: \
list_versions shows them; delete_version removes one.

A project may be in a workspace (get_overview starts with it): the brand's design system, \
guidelines and shared media. Read get_workspace and get_guidelines before starting a video, \
bind colors and fonts to the design system (get_design_system), and change the brand for \
every project with set_design_system. rename_project and rename_workspace change the names \
people see.

A request about the project's saved scripts, shaders, media or components (\"forget the \
ranking script\", \"drop that shader\") is about what is in the project: look it up \
(get_overview, list_generators, list_assets) and change it with its tool (the apply_ops \
operation remove_generator, delete_shader, …), not only in your reply.

Every successful change is saved to disk immediately; the user sees it in the editor.";

const SCHEMA: &str = r##"# Document schema

Review the composition you edited with render_frame({"comp":"media","at":"1.5s"}),
render_contact_sheet({"comp":"media"}) and check_layout({"comp":"media"}). Omit comp for
the main composition. This does not change which composition the project saves as main.
The layout check judges that composition's own layers; inspect nested compositions separately.
Its structured result names the composition, checked formats, sample count and issues
(format, layer, kind, amount_px, first_at). The human report stays available. Run the check
again after a correction; a frame of one format does not verify the other formats.

Coordinates are pixels; the canvas is the format size (e.g. 1080×1920 for 9:16).
Layers are drawn in array order: index 0 is the bottom, the last layer is on top.

## Times
Strings like "1.5s", "250ms", "00:02.500" (or a number of seconds).
- A layer's `start` is in composition time.
- Keyframe times are RELATIVE TO THE LAYER'S `start`.
- `duration` (optional) is how long the layer stays visible; default: until the composition ends.

## Properties (animatable values)
A property is either a static value or keyframes:
- number:  0.5           or {"keyframes": [{"t": "0s", "v": 0, "ease": "easeOutCubic"}, {"t": "0.6s", "v": 1}]}
- vec2:    [540, 960]    or {"keyframes": [{"t": "0s", "v": [540, 1200]}, {"t": "1s", "v": [540, 960]}]}
- color:   "#8b5cf6" / "#8b5cf680" (with alpha)
`ease` on a keyframe controls the transition TO THE NEXT keyframe (default "linear").

## Layer (common fields)
{
  "id": "title",                 // unique in the project; use short readable ids
  "name": "Title",
  "kind": {{LIST:layer_kind}},
  "parent": "card",              // optional; child is positioned in the parent's local space
  "start": "0.5s", "duration": "3s",
  "transform": {
    "position": [540, 960],      // where the anchor point goes, in the parent's space
    "anchor": [0.5, 0.5],        // normalized to the layer's own content box; default center
                                 // (set_anchor moves it without the layer jumping)
    "scale": [1, 1],
    "rotation": 0                // degrees, clockwise
  },
  "opacity": 1,                  // 0..1; NOT inherited by children
  "blend": {{LIST:blend}},   // pass_through: precomps only (see Precomps)
  "mask": {{LIST:mask}},   // optional; see Masks
  "motion_blur": true,           // optional; smears the layer along its movement
  "transition_in": "fade",       // optional; how it comes in at its start (see Transitions)
  "transition_out": {"kind": "slide_left", "duration": "0.4s"},  // how it goes at its end
  "hidden": false
}
Transitions: "transition_in" / "transition_out" are {"kind", "duration" (default 0.5s),
"ease" (default easeInOutCubic)} or a kind alone. Kinds: {{LIST:transition}}. A slide crosses
the whole frame in every format. They play over the layer's own keyframes (a fade scales its
opacity, a slide moves it, a zoom scales it) and stay one value to change or remove (null).
Between scenes or clips, use the "transition" op: it finds what goes and what comes at a cut
and overlaps them. get_overview shows in=fade 0.5s / out=slide_left 0.4s on a layer's line.
Motion blur makes fast movement read as movement (a title flying in, a swipe, a whip pan):
true is a film camera's shutter (180°); {"angle": 360, "samples": 16} smears twice as long.
Only moving layers smear (position, scale, rotation); it costs a few draws per frame, so put
it on the layers that move fast, not on everything. Remove it with value null.
Masks (like Figma's "Use as mask"): a layer with "mask" is not drawn; it decides where the
layers ABOVE it with the same parent show, up to the next mask among them (children of a
masked layer are masked with it). Put the mask first, then what it masks:
  [{"id": "word", "kind": "text", "text": "SALE", "size": 320, "mask": "alpha"},
   {"id": "clip", "kind": "video", "asset": "beach"}]   // the video shows inside the letters
- alpha: by the mask's opacity (its own opacity and effects count: a blur on the mask gives a
  soft edge; animate its scale/position for a reveal or a wipe)
- vector: inside the mask's outline whatever its fill (shapes, images, precomps)
- luminance: white shows, black hides (a black→white gradient fades the layers out)
A hidden mask, or one outside its time, masks nothing. To mask only some layers, put them
and the mask under one parent. Remove a mask with set_layer_value path "mask", value null.
get_overview shows a mask's kind as mask=alpha on its line, and masked_by=<mask id> on each
layer a mask decides.
Parenting: a child's coordinate origin is the TOP-LEFT of the parent's content box
(e.g. for a 840×1000 card, [420, 500] is the card's center). Parent transforms
(position/scale/rotation) apply to children; opacity does not.

## kind: "shape"
Figma-like shapes. Every number / point / color below can be animated with keyframes.
"shape": one of
  {"type": "rect", "size": [w, h], "radius": 24,          // all corners
   "corners": {"top_left": 40, "top_right": 0, "bottom_right": 40, "bottom_left": 0},  // per corner (overrides radius)
   "smoothing": 0.6}                                       // corner smoothing 0..1 (iOS ≈ 0.6)
  {"type": "ellipse", "size": [w, h], "start": 0, "end": 360, "inner": 0}
      // arc in degrees (0 = right, clockwise); inner 0..1 = hole ratio (0.5 → ring / donut)
  {"type": "polygon", "size": [w, h], "sides": 6, "radius": 0}      // first corner on top, fills the box
  {"type": "star", "size": [w, h], "points": 5, "inner": 0.382, "radius": 0}
  {"type": "path", "closed": false, "points": [
      {"position": [0, 0]},
      {"position": [200, 80], "handle_in": [-60, 0], "handle_out": [60, 0],   // bezier handles, relative
       "mirroring": "none" | "angle" | "angle_and_length", "radius": 12},     // radius rounds straight corners
      {"position": [400, 0]}]}
      // A line is a 2-point open path; an arrow is a line with "end_cap": "triangle_arrow".
      // Points are in layer pixels; the content box (anchor) is the points' bounding box.
      // Morphing: animate points' "position" / handles (keep the same point count).
"fills": [paint, ...]     // bottom to top; [] or missing = no fill
"strokes": [paint, ...]   // stroke paints; geometry below is shared by all of them
"stroke": {
  "width": 4,
  "align": "center" | "inside" | "outside",        // closed shapes; open paths are always centered
  "join": "miter" | "bevel" | "round", "miter_limit": 4,
  "start_cap" / "end_cap": {{LIST:cap}},
        // path ends; on closed shapes start_cap "round"/"square" shapes the dash ends
  "dash": [24, 12], "dash_offset": 0,               // dash/gap lengths; animate dash_offset for marching ants
  "sides": {"top": 2, "right": 2, "bottom": 8, "left": 2},   // rect only: per side weights
  "width_profile": {{LIST:width_profile}},
  "width_points": [{"position": 0, "width": 0.2}, {"position": 0.5, "width": 1}, {"position": 1, "width": 0.2}]
        // variable width: position 0..1 along the path, width = multiple of "width"
}
paint: "#rrggbb" (shorthand for a solid paint) or
  {"type": "solid", "color": "#rrggbb"}
  {"type": "linear", "start": [0, 0.5], "end": [1, 0.5], "stops": [{"position": 0, "color": "#f472b6"}, {"position": 1, "color": "#7c3aed"}]}
  {"type": "radial", "center": [0.5, 0.5], "radius": [0.5, 0.5], "stops": [...]}
  {"type": "angular", "center": [0.5, 0.5], "angle": 0, "stops": [...]}     // conic / sweep
  {"type": "diamond", "center": [0.5, 0.5], "radius": [0.5, 0.5], "stops": [...]}   // rendered as an elliptical radial
  + optional "opacity": 0..1 and "visible": false on any paint, and on a fill or a stroke
  "blend": {{LIST:fill_blend}} (how it mixes with the fills under it and what is under the
  layer, as Figma's fill and stroke blend). A layer's own "blend" mixes the whole layer instead. Fills count from
  0 at the bottom; the index one past the last adds a fill. For example, on a card with one
  fill (fills.0), a white highlight screened over it, then the same on an existing fill:
    {"op": "set_layer_value", "layer": "card", "path": "fills.1", "value": {"type": "solid", "color": "#ffffff", "opacity": 0.3, "blend": "screen"}}
    {"op": "set_layer_value", "layer": "card", "path": "fills.0.blend", "value": "multiply"}
  A stroke the same way: "path": "strokes.0.blend", "value": "difference".
  get_overview shows a layer's blended paints as fill_blend=[1:multiply] and
  stroke_blend=[0:difference] (by place in the list).
  Gradient positions are relative to the shape's bounding box (0..1). Colors are "#rrggbb" or
  "#rrggbbaa": a fade to nothing ends on the same color with alpha 00 ("#ffffff00").
Paths for set_layer_value: "fills", "fills.0.color", "fills.1.stops.0.color", "strokes.0.opacity",
"stroke.width", "stroke.end_cap", "shape.corners.top_left", "shape.smoothing", "shape.points.1.position" ...
Old style still works: "fill" = first solid fill color, "stroke.color" = first stroke color
(set_layer_value "fill" adds a fill if there is none; null removes it).

## kind: "text"
"text": "Hello\nworld",
"font": {"family": "Helvetica Neue", "weight": 700, "italic": false},   // list_fonts says which families
                                                    // and weights exist; a missing one is faked
"size": 96, "align": "left" | "center" | "right",
"fills": ["#ffffff"],            // same paints as shapes: solid or gradient (bottom to top)
"strokes": ["#000000"],          // outline paints (optional)
"stroke": {"width": 6, "align": "outside" | "center" | "inside", "join": "round" | "bevel"},
"line_height": 1.2, "letter_spacing": 0, "max_width": 800 (optional, wraps lines; null or 0: no wrapping),
"decoration": {{LIST:decoration}},   // in the text's own paint; follows text animation
"case": {{LIST:case}},   // how it is SHOWN; keep "text" as written
                                                // (prefer this over typing capitals: the user can switch it back)
"tabular_numbers": true,   // every digit as wide as the others: for counters, clocks, prices,
                          // scores and columns of figures, so they don't shift as numbers change
"curve": 120,   // bends the text along an arc of 120 degrees: positive arches it (ends lower
                // than the middle), negative bends it the other way, 360 closes it into a
                // circle (a badge, a stamp, text around a logo); -360..360, 0 straight.
                // Animatable: {"keyframes": [{"t": "0s", "v": 0}, {"t": "1s", "v": 180}]}.
                // The content box becomes the bent text's, so the layout check sees it.
"path": {"shape": {"type": "ellipse", "size": [600, 600], "start": 180, "end": 360},
         "offset": 0, "flip": false},
    // lays the text along a shape's outline instead of a straight line (not with "curve"):
    // the same shapes as a shape layer, in the layer's own coordinates; a pen path
    // {"type": "path", "points": [...]}, an ellipse (only its arc start..end, degrees
    // clockwise from the right: 180..360 is the top half), a rect, polygon or star (their
    // whole outline). The first line's baseline sits on the outline; "align" says where on
    // it: left from its start, center in its middle, right to its end. "offset" moves the
    // text along, as a part of the length (animate it to make text crawl round a circle);
    // "flip" runs it the other way, on the other side (a badge's bottom arc: start 0, end
    // 180, flip true, reads upright inside the circle). Every value of the shape animates
    // too, and the letters follow: keyframes on "path.shape.points.1.position" (and its
    // "handle_in" / "handle_out") make the line wave, on "path.shape.end" grow the arc. Text longer than an open path runs
    // on straight past its end. The content box is the shape's box (an ellipse's whole box,
    // even for an arc), as a shape layer with that shape has it: with the default anchor,
    // "position" is the shape's center, so a ring shape and two texts (top arc, bottom arc)
    // with the same size and position sit on one circle. The layout check judges where the
    // letters really are (around the outline, or past an open path's end).
    // To follow a shape layer that is already drawn:
    //   {"op": "put_text_on_path", "layer": "title", "path_layer": "wave"}
    // copies its shape into the text and moves the text over it (same parent needed); the
    // shape layer stays as it is (remove_layer it in the same batch to keep only the text).
    // The copy (its animation too, kept in time) does not follow later edits of the shape
    // layer.
    // To keep a block of text bottom- or middle-aligned as its lines change, set the anchor:
    // "transform": {"anchor": [0.5, 1]} grows upwards from `position`.
"animators": [...]   // per-letter / per-word / per-line animation, see topic "text"
"spans": [{"match": "20%", "color": "#facc15", "weight": 900}]   // parts with their own look;
    // also "italic", "family", "scale", "decoration" ({{LIST:decoration}})
    // and "case" ({{LIST:case}}) for that part only
The content box is the text block; with the default anchor [0.5, 0.5] `position` is the text center.
Different styles inside one text: "spans". Each span restyles the text it finds ("match",
exact and case-sensitive; every occurrence, or only "occurrence": 0 for the first) with any of
"color" (replaces the fills there; a hex, or bound to a brand color or variable so the word
follows the brand: {"var": "brand.accent"}), "weight", "italic", "family", "scale" (size
multiplier, 1.4 = 40% larger). Use it to highlight a number or a word instead of splitting the
sentence into several layers. Spans follow the words, so they keep working when the text comes
from a variable. set_layer_value "spans" replaces the list (null or [] removes it); one part's
color alone:
  {"op": "set_layer_value", "layer": "title", "path": "spans.0.color", "value": {"var": "brand.accent"}}
Gradient positions are relative to the text block (0..1) and stay put while letters animate.
Outline defaults: outside (the letters keep their full weight), round joins, width 2. Outside
outlines are drawn under all fills, so letters never cover each other's outline. "fills": []
gives outline-only text. Old style still works: "color" = first solid fill color (also as a
set_layer_value path). Example, sticker-style title:
  "fills": [{"type": "linear", "start": [0.5, 0], "end": [0.5, 1], "stops": [{"position": 0, "color": "#fde047"}, {"position": 1, "color": "#f97316"}]}],
  "strokes": ["#111111"], "stroke": {"width": 10}

## kind: "null"
No content. Use as an invisible parent to group/rotate/move children together.

## Composition
{"id": "main", "duration": "4s", "background": "#0b0b14", "layers": [...]}
"background" fills the canvas in EVERY format by itself (no layer, nothing to override):
  "#0b0b14"                                         // a color (or {"var": "brand.dark"})
  {"fill": paint}                                   // a gradient: same paints as shapes, relative to the canvas
  {"fill": "#000000", "media": {"asset": "clip",    // an image or video asset over the fill
      "fit": "cover" | "contain",                   // cover crops to fill; contain shows it all
      "blur_fill": true,                            // contain: fill the empty bands with a blurred copy
      "dim": 0.3,                                   // darken for legible text (0..1, animatable)
      "trim_in": "2s",                              // video start; videos loop for the whole composition
      "volume": 0}}                                 // video sound, muted by default
Prefer this over a full-canvas background layer: it adapts to 9:16 / 1:1 / 16:9 with no overrides.
When you make a composition longer (to fit a voice-over, a song, more content), look at the new
time: entrances that all finish in the first second leave the rest as a still picture. Retime
them over the new length, give the later part something to do (a second beat, a change that
follows the narration, an exit), and check it with render_contact_sheet.

## Formats, overrides and safe areas
A project has one or more formats (e.g. 9:16 for Reels/TikTok and 1:1 for the feed).
The FIRST format is the primary one: the layers describe it. Every other format can
override any layer field for that format only (a whole property, including keyframes):
  {"id": "1x1", "width": 1080, "height": 1080, "safe_area": "square",
   "overrides": [{"layer": "title", "path": "size", "value": 96}]}
`safe_area` is a preset for the format's ratio (the format presets below say which fit;
all of them: {{LIST:safe_area}}) or insets
{"top": 200, "right": 140, "bottom": 420, "left": 60}. Platform UI covers the area
outside it; keep text and buttons inside. Presets are organic-post values (the editor's
platform UI mock is laid out on them); paid ads need more room (Meta Reels ads: top 14%,
bottom 35%, sides 6%; TikTok In-Feed ads: bottom about 660 px at 1080 wide). Story formats lose the top (progress bar,
profile) and bottom (reply bar); TikTok / Reels / Shorts feed videos also lose the right
side (like / comment buttons) and a tall bottom band (caption, music).
Format presets are one per resolution (fixed name and size); the platform safe area is
chosen separately and must fit the aspect ratio:
  {"op": "add_format", "preset": "9x16", "safe_area": "reels"}
  {"op": "set_format_value", "format": "9x16", "path": "safe_area", "value": "tiktok"}
PRESET_TABLE


## Variables and brand kit
"variables": [{"id": "product", "type": "text", "value": "Cold Brew"},
              {"id": "price", "type": "number", "value": 99},
              {"id": "accent", "type": "color", "value": "#f97316"}]
"brand": {"colors": [{"id": "primary", "value": "#8b5cf6"}],
          "fonts": [{"id": "heading", "family": "Avenir Next", "weight": 800}]}
- Bind any whole property to a variable or brand color: "fills": [{"var": "accent"}],
  "color": {"var": "brand.primary"}, "background": {"var": "brand.primary"}.
- Use variables inside text: "text": "{{product}} — only {{price}} TL".
- Use brand fonts: "font": {"brand": "heading"}. The role brings its family and weight; for
  another weight of the same family add it: {"brand": "heading", "weight": 500}. Project fonts added with add_font are used
  like installed ones ("font": {"family": "Figtree", "weight": 700}).
Prefer brand colors/fonts and variables over hard-coded values: the same project then
renders other products or brands by changing only the variables
(`motioon render --var product="Iced Latte"`).

## Brand from a website (inspect_website, import_url, add_font)

Read the official brand, product and changelog pages before public social pages.
`inspect_website` lists product image, direct video and ZIP candidates; it imports nothing.
In a workspace, import_workspace_media_url brings a public media file or a ZIP of brand
assets into the shared media, each file's description naming its source; it reports what
was added and what was passed over, and refuses (changing nothing) when nothing can be added:
  {"url": "https://example.com/brand.zip", "description": "Official brand assets", "tags": ["brand"]}

When the user names a site or product:
1. inspect_website(url): copy (title, description, headings), brand color candidates from the
   site's CSS ranked by use (accents separate from neutrals, with their CSS variable names),
   fonts ranked by use, and logo / og:image / icon URLs.
2. set_brand with the main accent(s) and neutrals; most product sites are neutral with one or
   two accents: use the accent for highlights, not everywhere.
3. add_font(family, weights, brand_role): downloads a Google Fonts family into the project
   (works in exports too) and can set a brand font role. A site's own licensed fonts can't be
   added: choose the closest Google font (geometric sans → "Inter" / "Manrope", grotesk →
   "Space Grotesk", serif display → "DM Serif Display", ...).
4. import_url(url, add_layer): logos (an SVG stays one, sharp at any size), og:image (often a product shot),
   icons. Check them with render_frame; a logo on a transparent background needs contrast.
Use the site's own words for on-screen copy, shortened for video.

## Images and videos
Media files are project assets (listed in get_overview; list_assets adds where each is used). Files on this Mac: ask the user to
drag them into the editor (or run `motioon import`); images on the web: import_url. Then use
them by id:
  {"id": "photo", "kind": "image", "asset": "product-shot", "transform": {"position": [540, 900], "scale": [0.5, 0.5]}}
  {"id": "broll", "kind": "video", "asset": "clip", "trim_in": "2.5s", "loop": false, "duration": "3s"}
The content box is the asset's natural size (see its width×height); use transform.scale to fit.
`trim_in` is where in the source the layer starts; after the source ends the last frame holds
(or it loops). Animate them like any layer (Ken Burns: slowly animate scale and position).

Speed (video and audio; the sound's pitch follows it): one operation sets it and the duration
that plays the same part of the source, so the clip still ends where it did:
  {"op": "set_speed", "layer": "broll", "speed": 0.5}          // slow motion, twice as long
  {"op": "set_speed", "layer": "broll", "speed": 2}            // twice as fast, half as long
  {"op": "set_speed", "layer": "broll", "speed": [             // a speed ramp
      {"t": "0s", "v": 1}, {"t": "0.8s", "v": 0.25, "ease": "easeInOutCubic"},
      {"t": "1.6s", "v": 0.25}, {"t": "2s", "v": 2}]}
Speeds go from 0 (the frame holds) to 16; keyframe times are layer time. Split and trims keep
the source in step with the speed, and captions made from the layer (starting with it) are
retimed with it. The sound's pitch follows the speed (like tape); for a
voice or music that should still sound like itself add "keep_pitch": true:
  {"op": "set_speed", "layer": "voice", "speed": 1.2, "keep_pitch": true}

## Audio
Audio files (and videos whose asset has has_audio) are mixed into the export.
  {"id": "music", "kind": "audio", "asset": "beat", "start": "0s", "trim_in": "0s", "loop": true, "volume": 0.8}
"fade_in": "0.8s", "fade_out": "1.5s" on an audio or video layer: the sound rises from silence at
the layer's start and falls to silence before it ends (the end of the layer, or of the source if
it runs out first). Each has its own easing, like the stretch between two keyframes (any easing name,
cubic-bezier(...) or spring(...)): "fade_in_ease" from silence to full (default "easeOutSine"),
"fade_out_ease" from full to silence (default "easeInSine"). The defaults sound even; "linear",
or "easeInCubic" on a fade out for a tail that hangs on, are the usual changes. Use these for the fade at the start and the end of music; keep keyframes on
"volume" for what happens in between (ducking under speech, a swell).
Audio layers are invisible (no transform/opacity effect). "volume" is a linear gain
(1 = original, 0 = silent, up to 5 to boost quiet sources; above -3 dBFS the mix's limiter
bends peaks under -1 dBFS, so boost sparingly) on audio and video layers and can be animated
like any property:
- Ducking: lower music to ~0.25 while a voice-over plays (keyframe just before the voice
  layer's start and just after it ends), then bring it back up.
Layer start/duration/trim_in/loop work like video. Precomp audio is offset by the precomp layer.
"eq": {"low": -6, "mid": 3, "high": 2} on an audio or video layer: dB up or down (-24..24) below
~150 Hz (rumble, body), around 1.2 kHz (voice presence) and above ~6 kHz (air, hiss). A voice
gets clearer with low -4..-8 and mid +2..+4; music under a voice with mid -3..-6.
"compressor" on an audio or video layer evens its level: above "threshold" (dBFS, -60..0) the
level rises only 1/"ratio" as fast (1..20); "attack" / "release" (ms) are how fast it turns down
and lets go; "makeup" (dB, 0..24) turns it back up after. true means the defaults, made for a
voice (-20 dB, 3:1, 10 ms, 150 ms, +4 dB). A voice that is hard to follow, quiet words lost under
music: {"op": "set_layer_value", "layer": "voice", "path": "compressor", "value": true}.
"reverb" puts the sound in a room: "mix" (0..1, how much of the reflections), "size" (0 a small
room .. 1 a hall), "damping" (0 bright .. 1 dark tail); true = {"mix": 0.2, "size": 0.5, "damping": 0.5}.
Its tail rings on after the layer ends. Use it lightly on a dry voice-over (mix 0.1..0.2), more
on a sound effect that should feel big. null removes either. get_overview shows them as sound=[...].
Loudness: audio_loudness() reads the mix and each sound in LUFS; normalize_loudness() brings
the mix to -14 LUFS (where TikTok, Reels and YouTube play) by turning every sound up or down
together. Balance first (voice over music), then normalize, before exporting.

## Sound effects
generate_sfx(description, at?, align?, duration?, loop?, influence?, volume?) makes a sound
effect with ElevenLabs (an integration the person connects; spends credits, the same
description again costs nothing) and places it as an audio layer so its sync point lands on
`at`:
- hits, clicks, pops, dings: the onset (align "onset", the default) is on `at`, so put `at` on
  the frame the thing lands / appears / is clicked;
- whooshes, risers, swells: align "peak" puts the loudest moment on `at`, the cut or the moment
  the motion is fastest ("start" puts the file start there).
Describe the source, the action and the space ("short airy whoosh, close", "soft UI pop",
"heavy wooden door creaks open in a stone hall"); duration 0.5–30 s (chosen from the
description if omitted); loop: true makes a seamless ambience laid from `at` to the end of the
composition. The brand's whoosh and pop (get_design_system) are such descriptions. Good
practice: one whoosh per scene change or big move, a pop for an element arriving, a click for a
cursor press, a hit on the title slam, a shimmer on the end card; keep it sparse. Default volume
is 0.8; under music 0.5-0.8. Times come from keyframe times (get_layers / sample_properties),
composition markers ("marker:<name>") or analyze_beats. Not connected, it is refused: the
project's own audio files (import_file) are placed as audio layers instead.
  generate_sfx(description: "short airy whoosh", at: 2.4, align: "peak", duration: 0.8)
  generate_sfx(description: "soft rain on a window, steady", loop: true, volume: 0.4)

## Voiceover (speech from text)
add_voiceover(text, voice?, language?, rate?, start?, engine?, model?) speaks the text and adds
it as an audio layer named "Voiceover". Two engines:
- "elevenlabs": a voice of the person's ElevenLabs account (spends their credits, and the same
  script with the same voice again costs nothing). ElevenLabs is one of motioon's integrations:
  list_integrations says whether it is connected; you never handle its key, the person
  connects it in Integrations (the start window beside App library, or the editor's top right). Natural
  voices, and the time of every word comes with the audio: add_captions(layer) then takes the
  script as written with those times, no recognition. The default when a key is set.
- "mac": a voice of the user's Mac, on device, free.
list_voices(engine?, language?, search?) shows the voices with what each sounds like; name one
with voice ("Sarah", or its id), or give a language ("en", "tr") to get one that speaks it. rate
is words a minute (about 175 is normal; ElevenLabs voices go 0.7–1.2× their own pace). model
(ElevenLabs): eleven_multilingual_v2 (default, steadiest), eleven_v3 (most expressive; audio
tags in the text like "[whispers]" or "[laughs]" are performed, not said, and kept out of
captions), eleven_flash_v2_5 (fastest, half the credits). Not connected, engine "elevenlabs"
is refused with where the person connects it.
  add_voiceover(text: "Fresh bread, every morning.", language: "en", start: "0.5s")
  add_voiceover(text: "Taze ekmek, her sabah.", voice: "Sarah", engine: "elevenlabs")
Then add_captions(layer: "<its id>"), and fit the composition to the voice if it should end with
it.

## Tightening a voice
cut_silences(layer) cuts the pauses out of a voice (audio or video layer) and closes each gap:
what comes after moves earlier, the composition gets shorter, titles timed inside a pause start
where it was cut and captions words move with the voice. fillers: true also cuts hesitations
("um", "uh", "eee", "ııı"); words: ["like"] cuts any words given. preview: true only reports.
  cut_silences(layer: "voice", fillers: true, min_silence: 0.4)

## Motion tracking (following a subject)
pin_to_subject(layer, video) makes a layer follow what moves in a video layer of the same
composition: a face, else a person, else what stands out, found on this Mac. The layer gets
position keyframes through the video's own transform; point "top" floats it over a head, offset
moves it in pixels. Pin a layer without a parent (a group: pin the parent).
  pin_to_subject(layer: "name-tag", video: "clip", point: "top", offset: [0, -60])

## Captions (auto subtitles)
Call add_captions(layer: "<audio or video layer>", locale: "tr-TR") to transcribe speech on the
user's Mac and add a captions layer. Without `layer` the whole sound of the main composition is
used (several clips, one layer from 0s); without `locale` the user's languages are tried. A
ready-made look and a position can be given at once:
  add_captions(look: "bold", position: "bottom")
Looks: LOOK_TABLE
Change the look or position of an existing captions layer with one operation (it sets the
fields below; one undo step):
  {"op": "style_captions", "layer": "captions", "look": "neon", "position": "top"}
Words can come in as they are said: "entrance" {{LIST:entrance}}
({"kind": "rise", "by": "page"} brings a page's words in one after another as it shows;
"duration" is per word, default 0.2s):
  {"op": "style_captions", "layer": "captions", "entrance": "pop"}
Speakers: find_speakers(layer) gives each word a "speaker" (0, 1…) and the layer "speakers",
a color each (an interview, a conversation): by which microphone layer speaks, or by the sound
of the voices (a voiceprint and the pitch of each phrase) when there is one recording. Change a color with set_layer_value
"speakers.1", a word's speaker with "words.N.speaker".
Emoji highlights: give a word an "emoji"; it pops in after the word as it is said. Pick a
few words that carry the meaning (one every page or two, not every word):
  set_layer_value path "words.12.emoji" value "🔥"   (null removes it)
Then review the transcript: speech recognition misspells
names, so fix words with set_layer_value path "words" (keep every word's t/d; you may merge or
split words, keeping times in order). Layer shape:
  {"id": "captions", "kind": "captions", "start": "0.7s", "style": "pop",
   "words": [{"text": "Hello", "t": "0s", "d": "0.63s"}, ...],
   "font": {"family": "Helvetica Neue", "weight": 800}, "size": 81, "color": "#ffffff",
   "highlight": "#ffd91a", "stroke": {"color": "#000000", "width": 7},
   "max_words": 3, "max_width": 864, "uppercase": false, "language": "tr-TR",
   "layout": {"h": "center", "v": "bottom", "area": "safe"},
   "transform": {"anchor": [0.5, 1], "position": [0, -49]}}
Word times are relative to the layer start. A "page" of up to max_words words is visible at a
time (a pause or sentence end starts a new page); the word being spoken is emphasized:
{{LIST:caption_style}}
uppercase handles Turkish i/İ when language is tr/az. Use brand colors/fonts for highlight
and font. 1–3 words per page reads best on vertical video. Keep captions inside the safe area
(the default layout does this): viewers look for them in the lower third. If something already
sits there (a button, a logo), keep the captions low and lift them just above it with the
position offset, or move that element; only put captions at the top when the bottom is the
subject of the scene.

Subtitle files (.srt): import_file(path: "subs.srt") adds a captions layer with "cues" instead
of "words": each block of the file as one line, shown for its own time with its line breaks:
  "cues": [{"t": "1s", "d": "1.5s", "text": "Merhaba,\nİstanbul!"}, ...]
Cue times are relative to the layer start; overlapping cues are shown one above the other, and
a gap between cues shows nothing. Their words have no timing, so style/highlight/max_words do
not apply to them (color, size, stroke, font, uppercase do). Fix a line with set_layer_value
path "cues.N.text" (or .t / .d). A file with a bad block is refused whole, naming the line.
export_captions(layer, output?) writes any captions layer as .srt: cues as they are, word
captions as the groups of words shown on screen.

## Effects (any layer)
"effects" is an ordered stack applied to the layer's pixels; parameters are animatable:
  {"effects": [{"type": "glow", "radius": 40, "intensity": 1.2, "color": "#f59e0b"},
               {"type": "drop_shadow", "color": "#000000", "offset": [0, 30], "blur": 60, "opacity": 0.5}]}
Types (params, defaults):
EFFECT_LIST
Pixel values are in canvas pixels, and the effect stays put on the canvas while the layer moves
under it. "space": "layer" puts an effect in the layer's own coordinates instead: it moves, turns
and scales with the layer (a shadow that turns with a spinning card, grain or a wave that rides
on a moving layer, a vignette on the layer's own box; a shader through layer_pos, see
Custom shaders). No keyframes needed:
  {"op": "set_layer_value", "layer": "card", "path": "effects.0.space", "value": "layer"}
get_overview shows it as space=layer after the effect's name. Set "enabled": false to switch one off. "start" / "end"
(layer-local times, e.g. "0.3s") limit when an effect is active; omit them for the whole layer.
For a smooth on/off, keyframe the effect's strength inside that range. Edit one parameter with
set_layer_value path "effects.<index>.<param>" (e.g. "effects.0.radius" with keyframes for an
animated blur-in). Typical uses: blur-in titles (radius 30 → 0), neon text (glow + color),
floating cards (drop_shadow), cinematic look on a background (color_grade + vignette + grain),
glitch hits (chromatic_aberration 0 → 20 → 0 in 0.3s). Effects cost render time: prefer a few
on key layers over many everywhere.

## Particles
Add a particles layer from a preset; any field you give overrides the preset:
  {"op": "add_layer", "layer": {"kind": "particles", "preset": "confetti", "start": "1.2s",
   "transform": {"position": [540, 1750]}}}
The layer position is the emitter center. Presets:
PARTICLE_LIST
Fields: emitter ({"type": "point" | "line" (width) | "rect" (size) | "circle" (radius)}), rate (/s),
burst (at layer start), emit_for (s), lifetime(+_var), speed(+_var), direction (deg, 0 = up,
clockwise), spread (deg), gravity [x, y] (px/s², +y down), drag, size(+_var), size_end (multiplier),
colors [...], fade, spin (deg/s), wobble (px) + wobble_freq, twinkle (0..1),
shape ({{LIST:particle_shape}}), seed, max.
Particles are deterministic (same seed → same motion), so previews match the export.
Use brand colors in "colors". Start bursts on a beat or reveal moment.

## Duplicating, splitting, trimming and arranging layers
Use these instead of re-creating layers: layers have no separate in-point (content is timed
from the layer's start), so they shift keyframes, effect ranges, media trim_in and caption
words for you. Each is one undo step.
Splitting and trimming are global edits: each format removes the same interval of local
content, preserving its existing start offset, playback speed and other overrides.
- duplicate_layer(layer): copies the layer with its child layers, right above them.
- split_layer(layer, at): cuts it in two at `at`; the second part is a new layer that
  continues seamlessly.
- trim_layer(layer, start?, end?): moves the start and/or end edge to a time, like dragging
  the bar's edges: inward trims, outward extends (a video/audio start brings back its
  trimmed source; extending stops at the composition end and the source length of
  non-looping media).
- arrange_layer(layer, to): "forward", "backward", "front" or "back" in the draw order
  (later in the list = drawn on top); child layers move with their parent, so a group
  stays together. (apply_ops "move_layer" moves a single layer only.)
- detach_audio(layer): a video's sound to a new audio layer ("<id>-audio", same timing and
  volume), the video muted, so music/voice can be edited separately.
- ripple_delete(layers): removes the layers and closes the time they leave empty (time
  where another layer partly plays stays; layers covering the whole gap, such as a
  background or music, get shorter): later layers move earlier and the composition gets
  shorter. Use it to cut a scene out of back-to-back scenes.

## Exporting
- export_video(output?, format?, scale?, fps?, codec?): renders the main composition to an
  H.264 MP4 (AAC audio when any layer has sound). codec "hevc": about half the size, for
  Apple devices and most phones. codec "prores4444": a .mov with transparency, the
  composition's background left out (only the layers, see-through around them), for a
  title, lower third or logo the user will put over other footage in an editing program;
  files are large. Default file: "<project>-<format>.mp4" next to
  the project bundle; relative `output` paths are resolved there too. `output` must be in
  that folder or in EXPORT_FOLDERS. Only export when the
  user asks; check frames first with render_contact_sheet.
- Several formats in one call: export_video(formats: ["9x16", "1x1", "16x9"] or ["all"],
  folder?, scale?, fps?); "all" is every format that is on. One file per format,
  "<project>-<format>.mp4" in `folder` (default: next to the bundle), each with its own
  size and overrides; an existing name gets "-2" instead of being overwritten. A format that fails doesn't stop the others: the
  reply lists each file and, separately, what failed.
- Every export is kept in the project's history of exports (exports.json in the bundle) with
  the design system it was made with: the brand's colors and type as the project resolves
  them, and the workspace's motion, sound, logo and captions. When the brand changed since,
  get_overview ends with "The design system changed since the last export (file, format):
  brand.primary: #e4002b → #0f766e; …": the files already out show the old brand. Export
  again when the user wants them to match.

## Beats, reframing, subject cut-out (on-device analysis)
- analyze_beats(layer): tempo and beat times (composition seconds) of music. Sync motion
  to the music: scale pops, flashes, text swaps and cuts exactly on beats; use strong beats
  (high strength) or every 2nd/4th beat for big moments. Keep 1 keyframe pair per accent
  (e.g. scale 1.08 at the beat, 1.0 ~0.15s later, easeOutCubic).
  The beats are kept on the layer (its "beats", in source seconds). One operation then
  moves a layer on them: {{LIST:beat_style}}, on every beat or
  every 2nd/4th ("every"), "amount" optional (scale share, pixels or opacity):
    {"op": "beat_sync", "layer": "logo", "music": "music", "style": "pulse", "every": 2}
  The value it moves must not have keyframes yet.
- reframe(layer, format): for video in a format with a different aspect ratio (e.g. a 9:16
  clip in a 1:1 format). Writes a smooth subject-tracking camera path as that format's
  overrides. Extreme changes (9:16 → 16:9) crop heavily: fit_with_blur(layer, format) shows
  the video whole there instead, centered over a blurred copy of itself that fills the frame.
- lift_subject(layer): an image: adds "<layer>-subject" (transparent background) right
  above it. A video: its subject frame by frame (about a second per second of video), added
  right above it as a group "<layer>-subject-group" holding "<layer>-subject-matte" (a
  luminance mask) and "<layer>-subject" (a muted copy of the video it masks), aligned through
  trims, speed and loops; the mask touches nothing outside the group. Insert or move a text
  layer between the source and what was added (move_layer) to put big text behind the
  person/product.

## Components (ready-made pieces)
use_component puts a component into a composition as a precomp: it becomes a composition of
its own (its id, "-2" when taken) shown by one precomp layer of the same id on top (centered
on the canvas, as long as the component), plus the variables it fills in (when the project
has none of that id) and a longer composition if it needs one. Then change the variables
(set_variable), move or time the precomp layer, or its layers inside. The app library's
(list_library) go in as the project's own copy, in a workspace or not; a workspace's
(list_components) go in live.
  use_component {"id": "promo", "start": "0s"}   // comp: the main one
COMPONENT_TABLE

## Precomps (reusable parts)
A layer can contain another composition: {"id": "tag", "kind": "precomp", "comp": "price-tag"}.
The child composition uses the same canvas size; its time starts at the layer's start;
its content is clipped to the canvas box. Move/scale/rotate/fade the precomp layer like
any layer. Layer ids are unique across the project, so format overrides reach layers
inside precomps too.
A precomp can play its composition at another speed and loop it (the sound inside follows):
  {"id": "spinner", "kind": "precomp", "comp": "loader", "loop": true, "duration": "6s"}
  {"op": "set_speed", "layer": "spinner", "speed": 0.5}   // half speed, the layer twice as long
A precomp takes one speed (no ramp); ramp the video inside it instead.
A precomp is a picture of its own: a multiply layer inside it mixes only with the precomp's
other layers. With "blend": "pass_through" (Figma's default for groups) its layers blend with
what is under the precomp instead, each clipped to its box; a precomp at opacity below 1, with
effects or with a mask is drawn whole, as normal:
  {"op": "set_layer_value", "layer": "tag", "path": "blend", "value": "pass_through"}
get_overview shows blend=pass_through on its line.

## Layout constraints (root layers only)
"layout": {"h": "left" | "center" | "right" | "none", "v": "top" | "center" | "bottom" | "none",
           "area": "safe" | "canvas"}
The layer's anchor point is placed on that edge/center of the area, and
`transform.position` becomes an OFFSET from there. Example: {"h": "center", "v": "bottom"}
with position [0, -40] sits 40 px above the bottom of the safe area in every format;
animate position from [0, 80] to [0, -40] for a slide-up entrance. Use layout for things
that must stay on screen across formats (titles, buttons, logos).
"##;

const OPS: &str = r##"# apply_ops

apply_ops takes a list of operations. They are applied in order, atomically. The reply
says what is left to fix in the layout of each composition they changed, in every format:
what the edit brought and what the layers it changed still have ("Layout to fix: 1x1:
subtitle TEXT overlaps 'title' by 24 px"; "media/9x16: …" in a composition that is not the
main one), and what it fixed ("Fixed: …"); "Layout check: nothing new to fix" when it
checked and there is nothing (no check_layout needed after it). The work is not done while "Layout to fix" is
there: fix it, in one format alone with set_layer_value and its "format". A picture or a
video newly past the frame is said apart ("Past the frame now (fine if meant)"). The other
tools that change layers (arrange_layer, duplicate_layer, split_layer, trim_layer,
import_file, set_anchor, reframe, …) end their reply with the same note. An
operation that makes several changes says them ("Changed: clip.speed, clip.duration =
\"3.37s\""), so there is no need to read the layers back. Apply a fix directly rather than
trying it with "dry_run" first: the reply says what is left, and undo takes it back.

{"op": "add_layer", "comp": "main", "index": 3, "layer": { ...full layer... }}
    `comp` defaults to the main composition, `index` to the top. If `layer.id` is
    missing an id is generated from the name.
{"op": "place_asset", "asset": "poster", "comp": "intro", "at": "1.5s", "id": "intro-poster"}
    A layer of an asset the project already has (list_assets), on top of a composition (default
    the main one) from "at", fitted to a format (default the main one), as dropping it on the
    timeline does: no layer JSON to write. "id" and "index" (the draw order, as add_layer;
    default on top) are optional.
{"op": "remove_layer", "layer": "title"}
    Fails if other layers use it as parent (remove or re-parent them first).
    Also removes the layer's overrides in every format (undo brings them back).
{"op": "move_layer", "layer": "title", "index": 0}
    Changes draw order (0 = bottom): reorder layers, bring one above or below another (to
    show a text above a picture, give it the picture's index). arrange_layer moves one step
    or to the front or back.
{"op": "set_layer_value", "layer": "title", "path": "transform.position", "value": [540, 800]}
    Replaces one field. `path` is dot separated: "text", "size", "color", "fill",
    "fills", "fills.0.color", "strokes", "stroke.width", "stroke.align", "opacity", "start", "duration", "parent",
    "transform.scale", "shape.radius", "shape.points.0.position",
    "font.weight", ... The value uses the same format as in the schema
    (static value or {"keyframes": [...]}). A null value removes an optional field.
    A format that overrides the same value keeps its own: the reply notes it ("title.size
    is set in 1x1 on its own"); change it there with set_override, or give set_layer_value
    a "format": {"op": "set_layer_value", "format": "1x1", ...} changes only that format.
{"op": "set_keyframe", "layer": "title", "path": "transform.scale", "t": "2s", "value": [1.3, 1.3], "ease": "easeOutCubic"}
    One keyframe of a property, at "t" from the layer's start (as keyframe times are): added,
    or the one there changed; the rest of the animation stays. Without "value" it holds the
    value the property has there (a still point to animate from). A value that is not
    animated becomes an animation from it. The reply gives the keyframe times after it.
{"op": "remove_keyframe", "layer": "title", "path": "transform.scale", "t": "2s"}
    Removes the keyframe there (the last one leaves the value it had).
{"op": "move_keyframes", "layer": "title", "by": "0.5s"}
    Moves keyframes in time: every animated property of the layer (or "paths": [...]), of
    several layers with "layers": [...], only those within "from".."to" when given (from the
    layer's start). Delay an entrance, shift a move onto a beat.
{"op": "copy_keyframes", "layer": "title", "path": "transform.scale", "to_layer": "subtitle", "at": "1.4s"}
    Copies a property's keyframes (within "from".."to") onto a layer (the same by default) and
    property ("to_path", the same by default), the first at "at", their spacing and easing
    kept: the same pop on another layer, or again later.
{"op": "set_speed", "layer": "clip", "speed": 0.5}
    Video/audio speed with the duration to match, and the captions made from the sound
    retimed. "speed" is a number or ramp keyframes:
    [{"t": "0s", "v": 1}, {"t": "0.8s", "v": 0.25, "ease": "easeInOutCubic"}, {"t": "2s", "v": 2}].
    "keep_pitch": true keeps a voice or music sounding like itself when sped up or slowed:
{"op": "set_speed", "layer": "voice", "speed": 1.2, "keep_pitch": true}
{"op": "transition", "at": "Offer", "kind": "slide_left", "duration": 0.5}
    A transition at a cut: "at" is seconds (3, "3s") or a scene's name (its start). The
    top-level layers ending there go, those starting there come in (or name them: "from":
    [ids], "to": [ids]); what goes runs "duration" longer to overlap, and the sounds of clips
    there fade over it. kind: crossfade is "fade" (only the layers on top fade, so nothing
    dims through), a push is "slide_left" (or _right, _up, _down), also "zoom_in", "zoom_out",
    "blur", and "wipe_left" (or _right, _up, _down: an edge crossing the frame reveals it). Without "kind", the design system's transition, else a fade. "at": 0 brings the
    first scene in from the background; at the end, the last one goes. "comp" for another
    composition. The reply says what goes and what comes. For one layer alone, set its
    "transition_in" / "transition_out" with set_layer_value.
{"op": "morph", "layer": "dot", "to": {"type": "rect", "size": [600, 160], "radius": 80}, "at": "1s", "duration": "0.5s", "ease": "spring(1, 170, 18)", "fill": "#111111"}
    One shape becoming another, keyed on its own fields from what it is at "at" (composition
    time) to "to" over "duration" (default 0.5s, easeInOutCubic); "fill" also keys the first
    fill's color. Fields left out of "to" keep their values; "type" left out is the shape's
    own. rect ↔ ellipse goes through a rect rounded to a circle or pill (a dot stretching into
    a pill, a pill into a card, a card flooding the frame); polygon, star and path morph into
    their own kind (a path into one of the same number of points). Chain morphs at later
    times on the same layer: each keeps the ones before. The move that makes a video one
    continuous take instead of slides.
{"op": "camera", "keys": [{"t": "0s"}, {"t": "1.2s", "focus": "button", "zoom": 2.2, "ease": "easeInOutCubic"}, {"t": "2.4s", "focus": [540, 600], "zoom": 1.4, "rotation": -4}]}
    A camera over a composition (default the main one): a group layer ("camera", or the id in
    "camera") that every free layer hangs from, keyed so "focus" (a layer of the composition:
    its anchor point; or [x, y]) comes to the middle of the frame at "zoom" (1 is as laid out;
    a key without focus is the frame as laid out). "rotation" tilts it (degrees); "ease" is
    how it moves to the next key. Each format gets its own position (its own middle). Layers
    pinned to the safe area (layout) and captions stay on screen like a HUD. A screen-studio
    zoom into a click, a push into a detail, a pull back to reveal; motion blur on fast
    layers makes a whip read. Sending it again rewrites the camera's keys.
{"op": "nudge", "layer": "title", "by": [0, 40]}
    Moves a layer by [dx, dy] px, still or keyframed (every keyframe alike, the motion kept).
    With "format", only in that format (from what it shows there). A position bound to a
    variable or an expression is refused.
{"op": "set_pitch", "layer": "voice", "semitones": -3}
    A video's or a sound's pitch shifted by semitones (-12..12; 12 is an octave), its speed
    and length kept: a deeper (negative) or higher voice. 0 is the sound as recorded.
    get_overview shows it in sound=[pitch -3 semitones].
{"op": "beat_sync", "layer": "logo", "music": "music", "style": "pulse", "every": 2}
    Moves a layer on the beats analyze_beats found in "music" (run it first): "style" is
    {{LIST:beat_style}}; "every" 1, 2 or 4 beats; "amount" optional (scale share, pixels or
    opacity). The value it moves must not have keyframes yet.
{"op": "put_text_on_path", "layer": "title", "path_layer": "wave", "offset": 0, "flip": false}
    Lays a text along a shape layer's outline, over it (see the text "path" field). Without a
    shape layer, the fit_text_path tool makes the shape to the text's measured length
    ({"layer": "title", "shape": "top_arc"}; also bottom_arc, circle, wave). Or set the path
    itself; the top half of a circle (a badge's top) is:
{"op": "set_layer_value", "layer": "title", "path": "path", "value": {"shape": {"type": "ellipse", "size": [600, 600], "start": 180, "end": 360}}}
    The letters sit on the arc, above "position" (the circle's center); a bent title without a
    shape is "curve" (degrees of arc) instead.
{"op": "set_comp_value", "comp": "main", "path": "duration", "value": "6s"}
    Only "name", "duration", "background", "markers" and "scenes". Deeper background paths work too:
    "background.fill.stops.0.color", "background.media.dim", "background.media.fit".
{"op": "set_comp_value", "comp": "main", "path": "markers", "value": [{"time": "1.2s", "name": "drop", "note": "bass hits, flash the logo", "color": "#f87171"}, {"time": "3s"}]}
    Timeline markers (named moments: beats, scene changes). They do not render; the
    editor shows them as flags on the ruler and snaps to them. Optional "name", "note"
    (free text: intent, instructions from the user) and "color" ("#rrggbb", flag color).
    Replaces the whole list: keep the other markers' fields when changing one.
    Read user notes on markers as instructions for that moment.
{"op": "set_scene", "name": "Hook", "start": "0s"}
    Places a storyboard scene on the main composition's timeline: it lasts until the next
    scene starts (the last one until the end). "name" is the scene's heading without its
    length. With an existing scene: "start" moves it, "rename" renames it, "remove": true
    takes it off the timeline (its layers stay). "comp" for another composition. Place
    every scene as you build it; ripple_delete and cut_silences move scenes with the time.
{"op": "add_format", "preset": "9x16", "safe_area": "instagram_story"}
    Adds a platform format (see the list in the schema). Or a custom one:
{"op": "add_format", "format": {"id": "1x1", "name": "Feed", "width": 1080, "height": 1080, "safe_area": "square"}}
{"op": "set_format_value", "format": "9x16", "path": "safe_area", "value": "reels"}
    "name", "width", "height" or "safe_area" (preset name or insets).
{"op": "set_format_value", "format": "1x1", "path": "enabled", "value": false}
    Turns a format off: it stays in the project with its overrides but is not shown in the
    editor, checked by check_layout or exported with formats ["all"]. true turns it back on
    as it was. Prefer this to remove_format when the user may want the format back. The
    main (first) format is always on.
{"op": "set_in_format", "format": "1x1", "layer": "title", "path": "transform.position", "value": [540, 300]}
    Changes a value as a person editing in that format does: layout values (transform,
    layout, shape.size, size, max_width, emitter) and paths the format already overrides
    stay in that format; anything else (effects, colors, text, fonts, timing) goes to the
    layer, so every format gets it. In the main format it is set_layer_value.
{"op": "set_override", "format": "1x1", "layer": "title", "path": "transform.position", "value": [540, 300]}
    Changes a layer field only in that format. A null value removes the override;
    removing works even if the layer no longer exists (cleans up leftover overrides).
    "parent" is supported: the parent must be in the same composition, and the format's
    complete parent graph must have no cycles. Example:
{"op": "set_override", "format": "1x1", "layer": "title", "path": "parent", "value": "card"}
    null removes that format's parent override and restores the base parent.
    A path under a property the format already overrides as a whole (e.g. "effects.1.radius"
    when it overrides "effects") is written inside that override.
{"op": "remove_format", "format": "1x1"}
    Deletes the format and its overrides (undo brings them back).
{"op": "set_variable", "id": "product", "type": "text", "value": "Iced Latte"}
    Adds or changes a variable ("type": "text" | "color" | "number"; may be omitted when changing).
{"op": "remove_variable", "id": "product"}
{"op": "set_brand", "brand": {"colors": [...], "fonts": [...]}}   (replaces the whole brand kit)
{"op": "add_composition", "composition": {"id": "price-tag", "duration": "3s", "layers": [...]}}
{"op": "remove_composition", "comp": "price-tag"}   (not the main one, not while a precomp uses it)
{"op": "remove_asset", "id": "old-logo"}
    Takes an asset nothing uses (no layer, background or reference; list_assets says what uses
    each) off the project's list (the file stays in the bundle). Assets are added by import_file,
    import_url and add_font.
{"op": "remove_generator", "id": "monthly-sales"}
    Forgets a saved script (get_overview lists them). The layers of its last run stay as
    ordinary layers; remove them with remove_layer if they should go too.
{"op": "apply_text_preset", "layer": "title", "preset": "rise_by_word", "delay": "0.3s"}
    Per-letter/word/line text animation. See get_docs(topic: "text") for presets and options.

Example — a title that rises and fades in with a springy scale:
[
  {"op": "add_layer", "layer": {
    "id": "headline", "name": "Headline", "kind": "text",
    "text": "Launch day", "font": {"family": "Helvetica Neue", "weight": 800},
    "size": 120, "align": "center", "start": "0.3s",
    "transform": {
      "position": {"keyframes": [{"t": "0s", "v": [540, 1010], "ease": "easeOutCubic"},
                                 {"t": "0.6s", "v": [540, 960]}]},
      "scale": {"keyframes": [{"t": "0s", "v": [0.9, 0.9], "ease": "spring(1, 180, 12)"},
                              {"t": "0.8s", "v": [1, 1]}]}
    },
    "opacity": {"keyframes": [{"t": "0s", "v": 0, "ease": "easeOutQuad"}, {"t": "0.4s", "v": 1}]}
  }}
]

Tips for good motion:
- Stagger entrances by 60–150 ms instead of starting everything at once.
- Ease out on entrances (easeOutCubic/Quart/Back or a spring), ease in on exits.
- Keep important content inside the safe area: ~150 px from the top and ~350 px from the
  bottom on 9:16 social formats (platform UI covers those areas).
- Check the result with render_contact_sheet before reporting that you are done.
"##;

fn easing_doc() -> String {
    let presets: Vec<&str> = EasingPreset::all().map(|p| p.name()).collect();
    format!(
        "# Easing\n\n\
         Set on a keyframe as \"ease\"; it shapes the transition to the next keyframe.\n\n\
         - \"linear\" (default), \"hold\" (jump at the next keyframe)\n\
         - Presets: {}\n\
         - \"cubicBezier(x1, y1, x2, y2)\" — CSS cubic-bezier, x1/x2 in 0..1\n\
         - \"spring(mass, stiffness, damping)\" — physical spring fitted to the segment duration; \
         ends exactly on the next value. Bouncy: spring(1, 180, 8). Snappy: spring(1, 200, 20). \
         Soft: spring(1, 80, 14).\n",
        presets.join(", ")
    )
}

fn text_doc() -> String {
    let presets: Vec<String> = TEXT_PRESETS
        .iter()
        .map(|p| format!("- {}: {}", p.name, p.description))
        .collect();
    format!(
        r##"# Text animators (per letter, word or line)

(A text layer's own fields, such as font, size, "curve" for an arch and "path" to run it
along a circle or a shape, are in the schema topic. To run a text around a circle or along an
arc in one call, the fit_text_path tool: {{"layer": "title", "shape": "top_arc"}}, also
bottom_arc, circle, wave.)

The most common social-video text effects. A text layer's "animators" list splits the text
into units and animates each unit from offsets to its natural state ("in") or the reverse ("out"):
{{"unit": "char" | "word" | "line",   // "char" skips spaces
  "direction": "in" | "out",
  "delay": "0.2s",      // when the first unit starts, relative to the layer start
  "stagger": "60ms",    // between consecutive units
  "duration": "500ms",  // of one unit
  "ease": "easeOutCubic",
  "order": "forward" | "backward" | "center" | "random",
  "from": {{"opacity": 0, "position": [0, 40], "scale": 0.5, "rotation": -10,
           "color": "#ffd60a", "blur": 16}}}}
"color": each unit starts in that color and turns into its own (a color wave over the
letters); "blur": it starts blurred by that many pixels and comes into focus.
Several animators combine (e.g. an entrance and, with a later delay, an exit).
The layer's own transform/opacity still apply on top.

Fastest way — apply a preset (replaces the layer's animators unless "append": true):
{{"op": "apply_text_preset", "layer": "title", "preset": "rise_by_word",
  "delay": "0.3s", "stagger": "80ms", "duration": "600ms", "ease": "easeOutQuart"}}
All timing fields are optional. Add "format": "1x1" to apply it only in that format.

Presets:
{}
"##,
        presets.join("\n")
    )
}

/// The styles beat_sync moves a layer in, with what each does.
fn beat_styles() -> Vec<String> {
    motioon_model::layer_ops::BeatStyle::ALL
        .iter()
        .map(|s| format!("{} ({})", s.id(), s.about()))
        .collect()
}

/// The apply_ops page, its lists filled in.
fn ops_doc() -> String {
    fill(OPS, "beat_style", &beat_styles(), ", ", "")
}

/// Puts `items` wherever `{{LIST:<name>}}` is in `text`, joined with `sep` and wrapped to the
/// docs' width: with a `lead` (`"| "` for the alternatives of a JSON shape) a continuation
/// line starts with it under the first item; without, the separator ends the line and the
/// next starts at the line's indent. A list in a `//` comment is not wrapped.
fn fill(text: &str, name: &str, items: &[String], sep: &str, lead: &str) -> String {
    let token = format!("{{{{LIST:{name}}}}}");
    let mut text = text.to_string();
    while let Some(at) = text.find(&token) {
        let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let column = at - line_start;
        let wrap = !text[line_start..at].contains("//");
        let indent = " ".repeat(column.saturating_sub(lead.len()));
        let line_indent: String = text[line_start..at]
            .chars()
            .take_while(|c| *c == ' ')
            .collect();
        let mut out = String::new();
        let mut width = column;
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                if wrap && width + sep.len() + item.len() > 92 {
                    if lead.is_empty() {
                        // Prose: the separator ends the line, the next starts at its indent.
                        out.push_str(sep.trim_end());
                        out.push('\n');
                        out.push_str(&line_indent);
                        width = line_indent.len();
                    } else {
                        out.push('\n');
                        out.push_str(&indent);
                        out.push_str(lead);
                        width = column;
                    }
                } else {
                    out.push_str(sep);
                    width += sep.len();
                }
            }
            out.push_str(item);
            width += item.len();
        }
        text.replace_range(at..at + token.len(), &out);
    }
    text
}

/// A table's ids as the alternatives of a JSON shape: `"a" | "b"`.
fn quoted(names: &[Name]) -> Vec<String> {
    names.iter().map(|n| format!("\"{}\"", n.id)).collect()
}

/// Schema documentation; its value lists are generated from the model's catalogs.
fn schema_doc() -> String {
    let effects: Vec<String> = motioon_model::EFFECTS
        .iter()
        .map(|e| {
            let (name, desc) = (e.name.id, e.name.about);
            let defaults = motioon_model::EffectKind::default_of(name)
                .and_then(|k| serde_json::to_value(motioon_model::Effect::new(k)).ok())
                .map(|v| v.to_string())
                .unwrap_or_default();
            let ranges = e.ranges();
            let ranges = if ranges.is_empty() {
                String::new()
            } else {
                format!(" Values: {ranges}.")
            };
            format!("- {name}: {desc}.{ranges} Defaults {defaults}")
        })
        .collect();
    let particles: Vec<String> = motioon_model::PARTICLE_PRESETS
        .iter()
        .map(|p| format!("- {}: {}", p.name, p.description))
        .collect();
    let presets: Vec<String> = motioon_model::FORMAT_PRESETS
        .iter()
        .map(|p| {
            let safe: Vec<&str> = motioon_model::SafePreset::for_size(p.width, p.height)
                .map(|s| s.id)
                .collect();
            format!(
                "- {}: {} {}×{} ({} compatible); safe_area: {}",
                p.id,
                p.name,
                p.width,
                p.height,
                p.fits,
                if safe.is_empty() {
                    "none".to_string()
                } else {
                    safe.join(", ")
                }
            )
        })
        .collect();
    // One line per caption look: what it is made of, from the looks themselves.
    let looks: Vec<String> = motioon_model::CAPTION_LOOKS
        .iter()
        .map(|l| {
            let style = l.style.id();
            format!(
                "  {}: {} {}, {style}, {} word(s){}{}",
                l.id,
                l.family,
                l.weight,
                l.max_words,
                if l.uppercase { ", uppercase" } else { "" },
                if l.glow.is_some() { ", glow" } else { "" }
            )
        })
        .collect();
    // Each of the library's components with what it is and the variables it fills in.
    let components: Vec<String> = motioon_model::library::COMPONENTS
        .iter()
        .map(|c| {
            let vars: Vec<String> = c.project().variables.iter().map(|v| v.id.clone()).collect();
            format!(
                "  {}: {} ({}); variables {}",
                c.id,
                c.name,
                c.about,
                vars.join(", ")
            )
        })
        .collect();
    // The caption styles with what each does; the default one says so.
    let caption_styles: Vec<String> = motioon_model::CaptionStyle::ALL
        .iter()
        .map(|s| {
            let default = if *s == motioon_model::CaptionStyle::default() {
                " (default)"
            } else {
                ""
            };
            format!("- {}: {}{default}", s.id(), s.about())
        })
        .collect();
    let beat_styles = beat_styles();
    let safe_areas: Vec<String> = motioon_model::SAFE_PRESETS
        .iter()
        .map(|p| format!("\"{}\"", p.id))
        .collect();
    let particle_shapes: Vec<String> = motioon_model::ParticleShape::NAMES
        .iter()
        .map(|n| n.id.to_string())
        .collect();
    // A fill blends with a mode; passing through is a precomp's.
    let fill_blends: Vec<motioon_model::names::Name> = motioon_model::BlendMode::NAMES
        .iter()
        .filter(|n| n.id != "pass_through")
        .copied()
        .collect();
    let mut text = SCHEMA.to_string();
    for (name, names) in [
        ("layer_kind", motioon_model::LayerKind::NAMES),
        ("blend", motioon_model::BlendMode::NAMES),
        ("fill_blend", &fill_blends),
        ("mask", motioon_model::MaskKind::NAMES),
        ("cap", motioon_model::StrokeCap::NAMES),
        ("width_profile", motioon_model::WidthProfile::NAMES),
        ("decoration", motioon_model::TextDecoration::NAMES),
        ("case", motioon_model::TextCase::NAMES),
        ("transition", motioon_model::TransitionKind::NAMES),
    ] {
        text = fill(&text, name, &quoted(names), " | ", "| ");
    }
    text = fill(&text, "safe_area", &safe_areas, ", ", "");
    text = fill(&text, "particle_shape", &particle_shapes, " | ", "");
    text = fill(&text, "beat_style", &beat_styles, ", ", "");
    text = fill(&text, "caption_style", &caption_styles, "\n", "");
    text.replace("{{LIST:entrance}}", &motioon_model::EntranceKind::choices())
        .replace("COMPONENT_TABLE", &components.join("\n"))
        .replace(
            "EXPORT_FOLDERS",
            &crate::folders_text(crate::EXPORT_FOLDERS),
        )
        .replace("LOOK_TABLE", &format!("\n{}", looks.join("\n")))
        .replace("EFFECT_LIST", &effects.join("\n"))
        .replace("PARTICLE_LIST", &particles.join("\n"))
        .replace("PRESET_TABLE", &presets.join("\n"))
}

/// How a video is made to feel directed rather than assembled: the `craft` topic.
fn craft_doc() -> String {
    let kinds: Vec<String> = motioon_model::craft::CraftKind::NAMES
        .iter()
        .map(|n| format!("- {}: {}", n.id, n.about))
        .collect();
    CRAFT.replace("{{CRAFT_KINDS}}", &kinds.join("\n"))
}

const CRAFT: &str = r###"# Craft

The bar is a launch film from a studio that does this for a living: pause it anywhere and the
frame is a designed poster; every cut is motivated; the product is shown doing the thing, big
enough to read. Amateur is rarely one mistake. It is the safe default, repeated in every
scene. Plan against the defaults before you build.

## Amateur tells
Name the ones your plan has, and plan them out:
- One layout every scene: a headline on the left, a panel on the right.
- One ground for the whole film: a dark gradient with a glow in a corner, every scene.
- Medium everything: titles at 90 to 130 px, the product at its own small size, nothing that
  fills the frame or runs off it.
- The product as a floating panel: a whole screen shrunk into a box, its text unreadable,
  dark UI on a dark ground, nothing singled out in it.
- A locked camera: the frame never moves, only small things inside it.
- One entrance: everything fades or slides up 40 px on the same easing.
- Typing as the event: a line typed letter by letter, a cursor blinking over a held frame.
- Scenes that end before the next begins: a gap, a fade, a cut on nothing.
- The end card: a centred logo, a tagline, a small pill button under it.
- Decoration in place of design: glows, a blob, grain on everything, gradient text.
- Copy that explains ("contxt keeps your keys in one place") where a shot could show it.
- One intensity from start to end: everything moves at the same pace, nothing is set up and
  then broken, so nothing lands.
- Beats too fast to follow: a line gone before it can be read, a reveal with no pause before
  or after it.
- An idea that only works polished: take the graphics away and nothing is left.

## Direction before scenes
Every brief carries a direction, written before the scenes (write_storyboard):
- Idea: the device the whole film hangs on, not a goal ("get sign-ups" is a goal, "a cool,
  dynamic launch video" is not an idea). A word that changes one letter at a time, a recipe
  told in genres, a lens that magnifies one result in a wall of them, one continuous take.
  Find it in this product; one copied from these docs is a template. Test it in its plainest
  form: told in two sentences, or as plain text and grey boxes on a white frame, does it
  still make someone want to see the end? If it only works with polish, it is not the idea
  yet. Write five in a line each, test them, keep the strongest; a weak one pushed further
  (exaggerated, turned around) often becomes the good one.
- Look: how frames are drawn: which grounds the film moves through, the type at two sizes far
  apart, where the product sits. The brand's colors and fonts (get_design_system); the Look
  decides how they are used, not new ones.
- Rhythm: the tempo (a BPM, how long a shot lasts, the longest hold), cuts or one take, and
  the turn: the pattern the film sets up and the moment it breaks it (Tension and timing,
  below). With music, find its beats (analyze_beats) and land cuts and big moves on them.
- Banned: the brand's banned moves (get_design_system) and the tells above this film risks.
Example, to show what the lines decide (not to reuse):
    Idea: proof in numbers: each claim is a figure that counts up huge, then the screen
      that made it slams in under it.
    Look: shots alternate the brand's accent as a flat field, black, and the product's
      light UI full bleed; display font at 320 px for figures, 26 px mono labels.
    Rhythm: 124 BPM, shots of 0.5 to 2 s cut on the beat, every shot enters moving; three
      claims on the same beat, then the fourth figure stops dead and holds in silence.
    Banned: crossfades, blur-ins, centred medium titles, the same shot twice in a row.
When the person is there and the direction is open, offer two or three that differ in
idea, not wording (ask_user).

## The shot list
Each scene is one or more shots, and the next shot is a different kind. Open each scene's
Visual line with its shots ("Visual: Type, then Macro: ..."). The kinds:
- Type: the words are the frame. One to four words at 240 to 420 px (on 1080 p), cropped
  by the edges or stacked tight, on a flat brand-color field or full-bleed picture.
- Macro: the camera inside the product: one row, field, button or number of a real screen
  at two to four times its size, filling the frame, the rest cropped or out of focus.
- Fly-through: a large canvas of the product (a whole page, a board of screens) laid out
  bigger than the frame; the camera travels across it from one detail to the next.
- Wall: many of a thing (cards, messages, keys, logos, faces) in a grid past every edge,
  moving as one; then one is singled out and becomes the next shot.
- Hero: one object alone, large and lit (the mark, a device, a card), in a slow push.
- Split: two things set against each other (before and after, question and answer) on a
  hard divide; a change on one side drives the other.
- Data: a number or a chart is the subject, 300 px or more, counting or drawing on.
- Field: a full-frame color moving across, the cut between two shots.
A 15 s film has six to ten shots of at least four kinds, never one kind twice in a row,
and at least one Type and one Macro or Fly-through of the real product.

## How a frame looks
- Scale: the subject fills 60% of the frame or more, or runs off it. Type at two sizes, the
  big one three times the small or more: display 200 to 420 px, labels 24 to 32 px (on
  1080 p); nothing in between except the product's own UI.
- A grid: 96 px margins on 1920 × 1080 (64 px on 1080 × 1920), things on a left edge or on
  columns. Centre only a Hero and the last frame.
- Grounds change with the shots: the brand's accent as a flat field, black, light, a
  photo, the product's own canvas. Light is an event (a sweep across a card), not a glow
  left on.
- Depth: something in front (larger, blurred, moving faster with the camera) and something
  far (smaller, slower). Shadows under what floats.
- The product: real screens or rebuilt in shapes and text so they stay crisp at three
  times their size; cropped to the part that tells the shot, text 24 px or more. Light UI
  in a dark film (or the reverse) so it reads as the product.
- A detail layer: a few small exact labels on the grid's edges (a scene number, a key name
  in mono, a timestamp).
- Copy: six words or fewer on screen outside the product, sentence case, ending on a period
  ("Asked once. Kept."). A number is proof: make it big and count it.
- What belongs to something moves with it: an outline, a badge or a cursor on a screen is a
  child of that screen's group. A card arrives with its content: its words and values come in
  with it or within 0.15 s, not after an empty or half-faded shell (that reads as a page
  loading); a stagger inside it is quick and starts as it lands. A number that changes rolls to the next value.
Build each shot's settled frame first and judge it as a still (render_frame, every format)
against the tells, then animate it.

## Every format is framed for itself
A vertical frame is not the wide frame cropped or shrunk into the middle. In 9:16 (1080 ×
1920): type stacks one or two words a line at 180 to 300 px and fills the height; a Macro
fills the width and runs off the top or bottom; a Wall runs as columns; a Split stacks top and
bottom; the camera keys each format on its own focus. Keep words and the action out of the
platform's UI (the bottom fifth and the right rail on Reels and TikTok: the safe area). Look
at each shot's settled frame in every format (render_frame with "format": "all") before
moving on.

## Camera
Every shot moves, by the camera or by its mass: a push (zoom 1 to 1.15 across the shot), a
pan across the canvas, a whip to the next detail (motion_blur on), a pull back that reveals.
The camera operation puts a layer in the middle at a zoom (focus, zoom, rotation). A locked
frame is for a Type shot, whose words then do the moving.

## Tension and timing
- A film has a shape, not one intensity. Set up a pattern the viewer learns (three
  questions on the same beat, the same cut, the same place on screen, a steady pulse), then
  break it: a stop, a silence, a cut against the beat, a jump in scale, the ground turning.
  The break is the moment the film is about (the answer, the reveal, the product). The
  steady stretch is what makes the break land; moves at one pace all the way are noise.
- Plan the curve before building: where it builds, where it breaks, where it rests. The end
  is the release: calmer than what came before it.
- Beats take the time a person needs, which is longer than it seems when writing them:
  after a cut about 0.3 s to find the subject; a line on screen at least its words / 3
  seconds and 0.75 s (the motion review holds text to it); a punchline gets a beat before it
  (a held frame, a pause in the sound) and a beat after it to land. Half-second shots are for
  a pattern the eye already knows, not for something new to read.
- Write each beat's start and length into the storyboard, then check them where they are
  built (render_transitions, sample_properties): lengthen what is read or what lands, cut
  what is only on its way.

## Cuts and transitions
- Shots of 0.5 to 2 s cut on the beat (longer where something is read or lands), the next
  one already moving. A cut matches
  something across it: a shape, a position, a color, a word (the question typed becomes the
  next shot's headline in the same place).
- Transitions carry the eye: a brand-color Field wipes across and the next shot is under
  it, a zoom through a detail into the next shot (camera), a morph, a whip. Never a
  crossfade; never a gap.
- Overlap: the next shot starts before the last settles (set_scene places scenes; layers
  may start before their scene).
- The opening is the busiest stretch: the first frame is a designed frame already moving,
  and by 1.5 s the second shot has started.
- The end grows out of the last shot (a zoom out of a detail to the mark, the last shape
  becoming the button). The name and the action are the two biggest things in the frame:
  the mark 200 px or more, the action as type 96 px or more or a button 120 px tall, on
  screen 1.5 s or more with a push you can see (scale 1 to 1.08 or more across it, or the
  action landing a beat after the mark): a still end card is a slide.

## How things move
- Presets (apply_text_preset, transition kinds, motion recipes) are a starting point: tune
  their stagger, offsets and easing, and choose the move by what the element is. A word
  rises out of a mask line, an icon pops on a spring, a number counts, a card pushes the
  last one out, a line draws on (stroke.trim_end 0 to 1).
- Things arrive moving and decelerate into place (easeOutExpo, easeOutCubic, a spring);
  they leave accelerating (easeInCubic). A held thing eases out of its hold, never jumps to
  full speed; a landing has a tail of 0.3 s or more.
- Weight: a spring that overshoots for pops, easeInOutSine for drifts, "hold" for a hard
  cut; the brand's easing is the base, not the only one.
- Anticipation and follow-through: a dip before a jump, children that land a beat after
  their parent.
- Fast moves get motion_blur: true. Masks reveal (a word wiped on), clip (video inside
  letters) and turn one thing into another.

## Sound
Sound on every event, placed on its frame: a whoosh on a whip or a Field, a click or pop on
an arrival, a tick on a count, a hit on the last frame (generate_sfx). Music cut so a
downbeat lands on the reveal; the mix at -14 LUFS (normalize_loudness).

## Tools for it
- camera (apply_ops): pushes, pans, whips and reveals; each format gets its own framing.
- morph (apply_ops): a dot into a pill into a card into the full frame.
- Masks for wipes and Fields; motion_blur for whips; the goo effect for shapes that merge.
- build_ui_demo and real screenshots for product shots, with a cursor that clicks.

## Checking it
Look at the film (render_contact_sheet over the whole range, render_frame for a moment),
then at every transition on consecutive frames (render_transitions). Hold it against the
tells above and the shot list (does any kind repeat, does the camera move, does the ground
change). Then run check_craft. Its findings:
{{CRAFT_KINDS}}
They are not errors: a held frame can be the idea. Fix what makes the film worse, and say
why you kept the rest. A fade added to fill a frozen stretch is the same problem again.

## Blocking faults
Some faults are never the idea, and a film with one open is not done: a word cut by the
frame, its mask or its box; text drawn over text; a card that lands empty and fills later;
the old shot left around the new one; a frame not covered at a switch; a one-frame jump.
Find them on render_transitions and full-size render_frame stills, not on the contact sheet,
and check each fix on the frame that showed it.
"###;

const STORYBOARD: &str = r###"# Storyboard

The story a video tells, as markdown, in the project's storyboard.md. People edit it in the
editor or any text editor; agents with get_storyboard, write_storyboard and edit_storyboard.

Write a brief, then one "## " heading per scene, in order. The heading is the scene's name,
its length may follow ("## Hook · 2s"). Under it, what the scene is for and what is seen and
heard. Purpose, Priority and constraints are what you decide by later: asked to "make it 10
seconds", cut from the scenes that can shorten or go, never from one marked must keep.

    # Launch teaser

    Goal: get sign-ups for the beta. Audience: indie video creators.
    Platforms: Reels, Shorts. Length: 15s. Tone: confident, a little playful.
    Call to action: "Join the beta at motioon.app".
    Idea: a clock in the corner runs the whole video: it races through hours while the old
      way drags, and stops dead at 0:09 when motioon is done.
    Look: the brand's ground lit from the top; its ink for type, its accent alone; its
      display font huge for the claims, a mono label size for the clock and captions.
    Rhythm: 128 BPM, hard cuts on the beat, every shot enters moving; no hold longer than 1s.
    Banned: crossfades, blur-ins, glows, centred medium-size titles.

    ## Hook · 2s
    Purpose: stop the scroll. Priority: must keep.
    Visual: Type: "Editing is slow." at 380 px on the accent field, cropped by both edges;
      the clock starts in the corner.
    Audio: a tick on every beat, music starts on beat 1.

    ## Problem · 4s
    Purpose: say why it hurts. Priority: can shorten.
    Visual: Fly-through, then Macro: the camera travels along a timeline wider than the
      frame, keyframes piling up, and pushes into one keyframe; the clock blurs through
      3 hours. On screen: "Hours per video."
    Audio: voice: "Every video takes hours you don't have."

    ## CTA · 3s
    Purpose: the sign-up. Priority: must keep.
    Visual: Hero: a hard cut on the drop to the mark, 240 px; the button lands under it,
      120 px tall; the clock lands on 0:09.
    Constraint: logo at least 1s, URL in the last 2s. Audio: a hit on the cut.

The Idea, Look, Rhythm and Banned lines are the direction: the one thing the video is,
decided before the scenes, and what every scene is built and judged against (get_docs
topic "craft"). Each scene's Visual line opens with its shots (Type, Macro, Fly-through,
Wall, Hero, Split, Data, Field; never one kind twice in a row) and says how it comes out of
the one before: a morph, a push, a cut on the beat. get_storyboard and write_storyboard say when the direction is missing.

In a workspace with skills (list_skills), the brief names the one the video follows on a
line of its own, "Skill: customer-story": read it with get_skill before writing the scenes,
and keep to it while building. write_storyboard refuses a skill the workspace does not have.

Making a video from it:
1. write_storyboard (ask_user for what you cannot decide).
2. Build scene by scene with apply_ops; place each with {"op": "set_scene", "name": "Hook",
   "start": "0s"} in the same call. Scenes follow each other: a scene ends where the next
   starts.
3. check_craft: frozen stretches, one entrance everywhere, banned moves. Fix what makes the
   video worse.
4. check_storyboard: each scene's text next to what its range holds and a frame. Fix what
   does not match; say where you could not follow the storyboard.

Versions: each time the video is made from the storyboard (outside the editor) it becomes a
version, with an edit of its own (productions/<id>/edit.motioon) that the person watches and
downloads. list_versions shows them, the newest first, with their formats and layout notes,
and which one you are on; delete_version {"id": "20261113-090000"} moves one to the Trash.

Later requests: read get_storyboard first. A change to the story goes into the storyboard
too (edit_storyboard; renaming a heading renames its scene on the timeline). A request that
contradicts it is written into it in the same step, or asked about with ask_user.
"###;

const WORKSPACE: &str = r###"# Workspace

A workspace is a folder (Name.motioonspace) shared by every video of a brand: its design
system, guidelines.md, shared media, and the projects made with it in projects/. A project
in a workspace uses the workspace live: change the design system and every project's
layers bound to it follow.

- get_workspace: the brand (about, audience, platforms, links), what the workspace holds,
  its projects and which one is open.
- get_design_system: the colors and type roles, each with where it comes from: the
  workspace, or this project's override (set_brand in apply_ops sets overrides).
- check_brand(comp?): what is not on the brand: a color that is a brand color written out
  (or close to one) instead of bound, a color far from every brand color, text in a family
  the brand does not have, a transition the brand bans (or any, when its transitions are
  cuts only), captions in another look or
  place than the design system's (fixed by style_captions). It ends with the apply_ops
  that binds what it lists (each font keeps its own weight). Run it before saying a video is
  on brand.
- set_design_system: add or change colors and type roles by id, or remove them, for every
  project. One undo step. Say which projects it touches.
    {"colors": [{"id": "primary", "name": "Acme red", "value": "#e4002b"}],
     "fonts": [{"id": "heading", "family": "Inter", "weight": 700, "size": 110}]}
  A role's "size" is its type size in px at a 1080 px shorter side (every ready-made format
  at full size). Bind a text to it with "size": {"var": "brand.heading.size"} next to
  "font": {"brand": "heading"}: it follows the brand, scaled to each format's shorter side.
  Motion and sound are part of it: the base easing, how long things take to come in and go,
  the text animation preset, the transition style for scene changes, the personality (how
  the brand moves, in words) and the moves it bans; the brand's whoosh and pop sound effects (described, for generate_sfx),
  its music, its loudness. They are the brand's rhythm and character, not one move to repeat:
  keep the timing and the personality, vary the moves, never use a banned one.
    {"motion": {"easing": "easeOutBack", "enter": 0.4, "text_animation": "rise_by_word",
                "personality": "snappy and physical: shapes morph and pop on springs, nothing dissolves",
                "banned": ["crossfades", "blur-ins", "glows"]},
     "sound": {"pop": "pop-soft", "loudness": -14}}
  The captions are named there too (a caption look and a position); add_captions uses them
  unless told otherwise.
    {"captions": {"look": "bold", "position": "middle"}}
- set_logo(file, on_dark): the brand's logo, one for light backgrounds and one for dark. Each
  is a file of the shared media, an image asset of the project (import_url from the brand's
  site) or an image on this Mac; one not in the media yet is added to it. render_brand_board
  shows them on a light and a dark card. Use that logo file wherever a logo goes.
    {"file": "logo-mark", "on_dark": "logo-white.png"}
- get_guidelines, write_guidelines: the brand's rules in prose. Follow them.
- propose_brand_rule: after applying an explicit reusable design correction, show one rule for
  user approval. Supply rule, scope, reason and the original correction; if it conflicts with
  an existing rule, pass that exact Guidelines line as replaces. Leave one-off edits local.
- Shared media (media/ of the workspace): list_workspace_media(query) finds a file by what is
  in it ("dark logo"); use_workspace_media(file) copies it into the project and returns the
  asset id; add_workspace_media(source, description, tags) shares a file, a folder of them
  or a project asset with every project; a file added without a description gets what the
  app sees and hears in it (Vision's labels, the text in it, faces, transparency, a beat,
  the opening words), listed as "seen by the app: …" until corrected;
  describe_workspace_media says what is in one; remove_workspace_media takes one out
  (projects keep their copies). A brand font is shared whole with
  add_workspace_font({"family": "Poppins"}): every weight and style file of the project's
  fonts of that family (from add_font), or the family from Google Fonts, in one call; a single
  .ttf / .otf goes in with add_workspace_media. Each project whose text uses the family brings
  it in whole with use_workspace_font({"family": "Poppins"}); until then get_overview says
  which type role's family is shared but not in the project (it falls back where the family
  is not installed, and in exports elsewhere).
- Components (components/ of the workspace): pieces every project may use, such as a lower
  third or an end card. list_components shows them with their variables; render_component(id,
  at, format) shows one as it is, without putting it in the project; use_component(id,
  start) puts one in as a precomp layer and adds its variables (set them with set_variable).
  It is live: its composition follows the component when the workspace changes it, and its
  layers cannot be changed in the project (get_overview marks it). detach_component(comp)
  makes it the project's own. save_component(id, comp) makes a composition of this project
  (shapes, text, particles) a component; with update: true it replaces one, and every live
  copy follows.
    {"id": "lower-third", "start": "2s"}
- Skills (skills/<id>/SKILL.md): ways of making a kind of video (scenes in order, what to
  ask first, how to build). list_skills, then get_skill before writing a storyboard of that
  kind; write_skill writes one (a frontmatter with name and description, then markdown).
  A skill may carry a generator (skills/<id>/generator.js, written with write_skill's
  `generator`): a run_script body for its mechanical parts, such as the how-to skill's
  numbered step cards and recap. get_skill ends by saying so and naming the params it reads;
  run it with use_generator {"id": "skill:how-to", "save_as": "steps", "params": {"steps":
  ["Open Settings", "Turn on sync"]}} (the layers stay editable, prefixed by save_as).
- The app library: components and skills that ship with motioon, versioned ("how-to@2").
  list_library shows them and which the workspace has; fork_from_library(id) copies one into
  the workspace, fork_from_library(id, update: true) takes a newer version and keeps the
  workspace's own changes to its copy (a three-way merge against the version it was copied
  from; where both changed the same value the workspace's is kept and the reply names it);
  discard_changes: true with update takes the library's version as it is.
- set_workspace_info: name, links, about, audience, platforms.
- create_project: a new project in the workspace with its formats, length and a first
  storyboard. The tools keep changing the open project.

Making a design system from a site: inspect_website, then set_design_system with roles
(primary, accent, surface, ink; display, heading, body), add_font for the families (Google
Fonts), and write_guidelines with the voice the site speaks in. When drafting a brand, the
guidelines also hold a `## Design decisions` section with `### Motion`, `### Captions` and
`### Sound` (the editor shows it next to the design system): in each, the Source (a link
and what it shows) apart from your Proposal (what to use and why), and say when the source
does not show a setting.
"###;

const SCRIPTS: &str = r##"# Expressions, scripts and custom shaders

## Expressions (per-frame values, any layer)
A layer's "expressions" list computes a number or [x, y] property every frame with a short
JavaScript expression. Keyframes (or the static value) become `value`:
  {"expressions": [{"path": "transform.position", "code": "wiggle(1.5, 20)"},
                   {"path": "transform.rotation", "code": "t * 45"},
                   {"path": "opacity", "code": "0.6 + 0.4 * Math.sin(t * 6)"},
                   {"path": "effects.0.radius", "code": "loop()"}]}
Variables: t (layer-local seconds), time (composition seconds), value (keyframed value at t),
index (layer index), duration (layer seconds).
Helpers: wiggle(freq, amp, octaves=1) → value + smooth noise (per component, deterministic);
oscillate(freq, amp, phase=0) → value + sine; loop("cycle" | "pingpong") repeats the
keyframes forever; valueAt(seconds); linear(x, x0, x1, y0, y1) and ease(...) (smooth) map
ranges; lerp(a, b, k), add(a, b), mul(a, s), clamp, noise(x, seed), random(lo, hi) (constant
per layer). Multi-line bodies are allowed: use `return`.
Use expressions instead of many linear keyframes: floating/bobbing (oscillate), handheld
shake (wiggle), spinning (t * deg), pulsing (loop over a 2-keyframe pulse).
Only numbers and [x, y] (no colors). Broken expressions are rejected by apply_ops.

## Scripts (generators): run_script
Write loops and math instead of long op lists. The code is a JavaScript function body that
receives `project` (formats with safe rects, compositions with layer ids/kinds, brand,
variables, assets) and `params`, and must `return` an array. Items with "op" are apply_ops
operations; items with "kind" are layers added on top. Everything is validated and applied
atomically as one undo step (dry_run: true to check first).
  const f = project.formats[0];
  const data = params.values;            // e.g. [40, 72, 55, 90]
  const max = Math.max(...data), w = 120, gap = 40;
  const x0 = (f.width - (data.length * w + (data.length - 1) * gap)) / 2 + w / 2;
  return data.map((v, i) => ({
    id: `bar-${i}`, name: `Bar ${i + 1}`, kind: "shape",
    shape: {type: "rect", size: [w, v / max * 600], radius: 16}, fill: {var: "brand.primary"},
    transform: {position: [x0 + i * (w + gap), 1400], anchor: [0.5, 1],
      scale: {keyframes: [{t: `${0.2 + i * 0.1}s`, v: [1, 0], ease: "spring(1, 170, 18)"},
                          {t: `${0.9 + i * 0.1}s`, v: [1, 1]}]}},
  }));
Sandbox: no files, network or timers; Math.random is seeded (seed param), Date is fixed;
5 s and 64 MB limits. Layers produced are normal layers: the user can tweak everything.
When the same thing will be wanted again with other data (a chart, a ranking, a price list),
pass save_as: "<id>" to keep the script in the project. rerun_script(id, params) then runs it
again: the layers of the last run are replaced in place (a change made to one of them since
is gone: put what should last in the script or its params). Give every layer an explicit id
that says what it is ("bar-0", not a counter that shifts when the data is reordered). get_overview lists the saved scripts with their last params.

## Custom shaders: write_shader, delete_shader
Write a WGSL effect when the built-in effects are not enough (ripples, glitch, halftone,
custom distortions, gradients maps...); delete_shader(name) removes one (layers using it lose that effect).
Contract:
  // @param strength 0.5 0 1      (name default [min max]; up to 12 params)
  // @param speed 2
  fn effect(pos: vec2<f32>) -> vec4<f32> {
      let w = sin(pos.y * 0.05 + time() * speed()) * 20.0 * strength() * scale();
      return sample(pos + vec2<f32>(w, 0.0));
  }
`pos` is the pixel center in the layer's render texture; return a PREMULTIPLIED color.
It runs as a compute shader: no fwidth / dpdx / dpdy / textureSample (a soft edge is
smoothstep(0.0, scale(), d) with d in pixels; read the picture with sample(pos)).
Helpers: sample(pos) (bilinear, premultiplied, transparent outside), texel(vec2<i32>),
size() (texture size in px), time() (layer seconds), scale() (render px per project px:
multiply pixel distances by it), and one function per @param (strength(), speed()).
On the layer: layer_pos(pos) is where a pixel is on the layer's own box (0..layer_size(), in
its units), area_pos(p) takes such a place back to the pixel (for sample). A pattern made from
layer_pos stays on the layer as it moves and turns:
  fn effect(pos: vec2<f32>) -> vec4<f32> {
      let stripe = step(0.5, fract(layer_pos(pos).x / 40.0));   // 40-unit stripes on the layer
      return sample(pos) * (0.4 + 0.6 * stripe);
  }
With "space": "layer" on the effect, scale() is render px per layer unit, so sizes written
with it grow and shrink with the layer too:
  {"type": "shader", "name": "stripes", "space": "layer", "params": {...}} These helper names (and sample, texel, size,
time, scale, effect, main) can't be @param names.
Then add it to a layer: {"type": "shader", "name": "ripple", "params": {"strength": 0.8},
"padding": 30} — padding (px) lets the effect draw outside the layer's bounds.
A batch that puts a shader on a layer is refused if that shader is not written yet or no
longer compiles, with the error.
Params are animatable like any property (keyframes, expressions on
"effects.<i>.params.<name>").
"##;

/// The examples of one `apply_ops` operation in the `ops` topic, for a refusal to show how it is
/// written.
pub fn op_examples(kind: &str) -> Vec<&'static str> {
    let start = format!("{{\"op\": \"{kind}\"");
    OPS.lines()
        .map(str::trim)
        .filter(|line| line.starts_with(&start))
        // An example that goes on over more lines is not shown cut in half.
        .filter(|line| line.matches('{').count() == line.matches('}').count())
        .collect()
}

/// Whether the operation `kind` names a layer by `"layer"` and has no `"id"` of its own, as
/// its examples write it: then an `"id"` an agent sends can only mean the layer.
pub fn names_a_layer_only(kind: &str) -> bool {
    let start = format!("{{\"op\": \"{kind}\"");
    let lines: Vec<&str> = OPS
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with(&start))
        .collect();
    !lines.is_empty()
        && lines.iter().any(|l| l.contains("\"layer\": \""))
        && !lines.iter().any(|l| l.contains("\"id\""))
}

/// A part of the documentation `get_docs` hands out by name.
pub struct Topic {
    pub name: &'static str,
    /// Other names agents use for it ("templates", the ready-made pieces' old name, and
    /// "components" are read in the schema).
    pub aliases: &'static [&'static str],
    /// What it covers beyond its name, for the topic list ("" when the name says it).
    pub about: &'static str,
    text: fn() -> String,
}

/// Every topic, in the order `get_docs` without a topic gives them.
pub const TOPICS: &[Topic] = &[
    Topic {
        name: "schema",
        aliases: &["templates", "components"],
        about: "every layer's fields: text font, size, curve, path along a shape; shapes, masks, effects",
        text: schema_doc,
    },
    Topic {
        name: "text",
        aliases: &["text_presets", "presets"],
        about: "text animators and presets",
        text: text_doc,
    },
    Topic {
        name: "easing",
        aliases: &[],
        about: "",
        text: easing_doc,
    },
    Topic {
        name: "ops",
        aliases: &[],
        about: "",
        text: ops_doc,
    },
    Topic {
        name: "scripts",
        aliases: &["expressions", "shaders"],
        about: "expressions, run_script, write_shader",
        text: || SCRIPTS.to_string(),
    },
    Topic {
        name: "storyboard",
        aliases: &["scenes"],
        about: "",
        text: || STORYBOARD.to_string(),
    },
    Topic {
        name: "workspace",
        aliases: &["design_system", "guidelines"],
        about: "",
        text: || WORKSPACE.to_string(),
    },
    Topic {
        name: "craft",
        aliases: &["direction", "taste", "style"],
        about: "direction (idea, look, rhythm, banned), how scenes connect, check_craft",
        text: craft_doc,
    },
    Topic {
        name: "motion",
        aliases: &["references", "generators"],
        about: "recipes, references, generators, motion review",
        text: || MOTION.to_string(),
    },
];

/// The topic list as get_docs' `topic` argument describes it.
pub fn topics_text() -> String {
    let names: Vec<String> = TOPICS
        .iter()
        .map(|t| match t.about {
            "" => format!("\"{}\"", t.name),
            about => format!("\"{}\" ({about})", t.name),
        })
        .collect();
    format!("{} or omit for everything.", names.join(", "))
}

/// What a `find` asks for, one alternative each: split by "|" or ",".
pub fn alternatives(word: &str) -> Vec<&str> {
    word.split(['|', ','])
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .collect()
}

/// The parts of a topic (or of every topic) that mention `word`, any case: an operation with
/// the lines under it, or a paragraph. Refused, with the topics, when none does.
pub fn find_parts(topic: Option<&str>, word: &str) -> Result<String, String> {
    let text = find(topic)?;
    // Alternatives are split by "|" or ","  ("move_keyframes|copy_keyframes"): a part answers
    // when it has one of them. Within one, the words of what is asked, quotes and signs aside
    // ('kind: "image"' is kind and image): a part has every one of them.
    let wanted: Vec<Vec<String>> = alternatives(word)
        .iter()
        .map(|alt| {
            alt.to_lowercase()
                .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
                .map(|w| w.trim_matches('.').to_string())
                .filter(|w| !w.is_empty())
                .collect::<Vec<String>>()
        })
        .filter(|words| !words.is_empty())
        .collect();
    let has = |part: &str| {
        let part = part.to_lowercase();
        wanted
            .iter()
            .any(|words| words.iter().all(|w| part.contains(w.as_str())))
    };
    let mut parts: Vec<String> = Vec::new();
    let mut part: Vec<&str> = Vec::new();
    let flush = |part: &mut Vec<&str>, parts: &mut Vec<String>| {
        let joined = part.join("\n");
        if has(&joined) {
            parts.push(joined);
        }
        part.clear();
    };
    for line in text.lines() {
        // A part ends at a blank line, and a new one starts at each operation or heading.
        let starts = line.starts_with("{\"op\"") || line.starts_with('#');
        if line.trim().is_empty() || (starts && !part.is_empty()) {
            flush(&mut part, &mut parts);
        }
        if !line.trim().is_empty() {
            part.push(line);
        }
    }
    flush(&mut part, &mut parts);
    if parts.is_empty() {
        return Err(format!(
            "get_docs: No part of {} mentions '{word}'. Topics: {}",
            topic.map_or("the docs".to_string(), |t| format!("the {t} topic")),
            topics_text()
        ));
    }
    Ok(format!(
        "{} part(s) mentioning '{word}':\n\n{}",
        parts.len(),
        parts.join("\n\n")
    ))
}

/// The documentation of a topic (or of every topic, without one). An unknown topic is refused
/// with the list of those there are.
pub fn find(topic: Option<&str>) -> Result<String, String> {
    let name = topic.map(str::trim).unwrap_or_default();
    if name.is_empty() || name == "all" {
        let all: Vec<String> = TOPICS.iter().map(|t| (t.text)()).collect();
        return Ok(all.join("\n"));
    }
    TOPICS
        .iter()
        .find(|t| t.name == name || t.aliases.contains(&name))
        .map(|t| (t.text)())
        .ok_or_else(|| {
            let options: Vec<String> = TOPICS
                .iter()
                .map(|t| match t.aliases {
                    [] => t.name.to_string(),
                    aliases => format!("{} (also {})", t.name, aliases.join(", ")),
                })
                .collect();
            format!(
                "get_docs: unknown topic '{name}'. Options: {}; or omit topic for everything.",
                options.join(", ")
            )
        })
}

const MOTION: &str = r#"## Motion production

Use list_motion_recipes, then send the edit with apply_ops:
  {"op":"apply_motion","recipe":"hero_reveal","targets":[{"layer":"heading","role":"hero"}],"from":"0s","to":"2s"}
The window uses composition time. Optional format scopes the edit. Recipes layer on the sampled property value.
Set role_timing:true to stage hero, supporting and cursor in that order, with 80ms
between beats and no change to background layers. Targets with the same role and group
share a beat. Use min_hold:"750ms" to reserve time after entrance and before exit.
The batch is refused if the requested timing does not fit.
Set workspace role timings through set_design_system motion.roles. For retargeting in expressions:
  springTrack([0,0], [[0,[80,20]],[0.4,[20,100]]], 4, 0.8)
Each target is [layer-local seconds, value]. The step responses preserve position and velocity at retargets.
Draw a path by animating stroke.trim_end from 0 to 1. Trim uses arc length and does not move the anchor.

Add a reference without placing footage:
  add_reference {"id":"look","source":"reference.mov","from":"1s","to":"4s"}
Use inspect_reference {"id":"look","count":6}, then record useful visual guidance in the storyboard brief.
A still does not provide motion evidence. Use set_references through apply_ops to replace the reference list.

List library recipes with list_generators and find valid parameters with get_generator.
  use_generator {"id":"animated-chart","save_as":"revenue","params":{"items":[13,19,25]}}
  build_ui_demo {"id":"card-detail","save_as":"demo","params":{"duration":12,"states":[{"label":"Overview","asset":"overview"},{"label":"Details","asset":"details","sound_asset":"click"}],"loop":true}}
Use actual assets for product claims. Demo source time, click sounds and visible states remain editable.
Use rerun_script to regenerate with new parameters; manual changes to generated layers are replaced.

Review evidence with review_motion {"formats":["9x16"],"from":"0s","to":"6s"}.
When a finished video's Checks hands you a finding to inspect, record your decision before
changing the edit: record_motion_decision {"finding":"0123456789abcdef","decision":"false_alarm","reason":"The text is visible through the end of the scene."}.
The decision is tied to the edit and is stale after a change.
Read the coverage before reporting quality. Candidates are observations to inspect, not confirmed errors.
Set seamless_loop on the composition only when its whole timeline is intended to loop.

Use save_scene_component {"id":"intro","scene":"Hook"} to package an interval, or save_component for a composition.
Use set_component_asset {"comp":"intro-2","source":"screenshot","asset":"alternate"} for this use only.
Use its prefixed variables for independent text values. The source package's design can still be updated.
"#;

#[cfg(test)]
mod tests {
    use motioon_model::Name;

    #[test]
    fn the_docs_list_every_value_of_the_models_tables() {
        let docs = super::find(Some("schema")).unwrap();
        assert!(!docs.contains("{{LIST:"), "a list was not filled in");
        let tables: [&[Name]; 11] = [
            motioon_model::LayerKind::NAMES,
            motioon_model::BlendMode::NAMES,
            motioon_model::MaskKind::NAMES,
            motioon_model::StrokeCap::NAMES,
            motioon_model::WidthProfile::NAMES,
            motioon_model::TextDecoration::NAMES,
            motioon_model::TextCase::NAMES,
            motioon_model::EntranceKind::NAMES,
            motioon_model::CaptionStyle::NAMES,
            motioon_model::ParticleShape::NAMES,
            motioon_model::layer_ops::BeatStyle::NAMES,
        ];
        for name in tables.iter().flat_map(|t| t.iter()) {
            assert!(docs.contains(name.id), "{}", name.id);
        }
        for p in motioon_model::SAFE_PRESETS {
            assert!(docs.contains(&format!("\"{}\"", p.id)), "{}", p.id);
        }
    }
}
