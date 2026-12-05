# motioon — Workspaces (design)

> A design. The storyboard (§9) is built (ARCHITECTURE §3.8); so are the workspace folder,
> its document and session, the design system's colors and type roles resolved live into
> projects, the agent's workspace tools (ARCHITECTURE §3.9) and the start screen with its
> design system tab (ARCHITECTURE §10.3). The rest is not yet. It adds a level above the project: a workspace holds a brand's
> design system, media, components and skills, and the projects made with them. Each
> project gets a storyboard the agent writes, the person edits and the video stays true
> to. When parts of it land, they move into [ARCHITECTURE.md](ARCHITECTURE.md) and this
> document says so. Phases are in [ROADMAP.md](ROADMAP.md) (Phase 10).

## 1. Why

Today the project is the top of everything: its brand kit, precomps, fonts and media live
inside one `.motioon` bundle. A person making their tenth video for the same brand starts
the brand over, or copies an old project. An agent starting a video knows nothing about the
brand unless the project already says it.

A workspace is what stays the same from one video to the next. A project made in it starts
with the brand's colors, fonts, logos, motion, sounds, components and ways of working
(skills), and the agent finds all of it through MCP before it writes a single layer.

## 2. Decisions

| Topic | Decision | Why |
|---|---|---|
| Where a workspace lives | A folder on disk; its projects inside it, in `projects/` | Local-first: it can be moved, zipped, sent, put in git. Nothing is on a server. |
| How many | Any number; the app remembers the ones it has seen | An agency has one per client. |
| Link or copy | A project uses the workspace **live**, may override any token, and an export records what it resolved to | Changing the brand once changes every video; an old video can still be rendered as it was. |
| Projects without a workspace | Still open and work as today, with their own brand kit; "Move into a workspace" offered | Nothing that exists today breaks (`examples/`, `tests/fixtures/`). |
| App library | Ships inside the app and grows with releases; components and skills are forked into a workspace | Local-first; no catalog service. |
| Fork updates | Never applied by themselves; the workspace shows that the library has a newer version, with the difference | The person may have changed their fork. |
| Storyboard format | Markdown, in the project bundle (`storyboard.md`) | Models write and read markdown best, and people can edit it anywhere. Machine checks are done by the agent comparing text with facts, not by parsing fields. |
| Scenes on the timeline | Named, contiguous ranges of the main composition, named after the storyboard's headings | Music, voice, captions and transitions cross scene borders; a precomp per scene would cut them apart. |
| Interchange | Later: Fountain (script text) in, OTIO (scenes, animatic) out | For people and other tools; the agent never needs them. |

## 3. On disk

```
~/Library/Application Support/motioon/workspaces.json   # the workspaces the app has seen
                                                         # (path, last opened, thumbnail)
Acme.motioonspace/
├── workspace.json        # name, links, about, audience, platforms; the design system tokens;
│                         # media metadata; library provenance; schema_version
├── guidelines.md         # the brand's rules in prose: voice, do's and don'ts, logo use
├── media/                # logos, footage, music, sfx, fonts (fonts/ under it)
├── components/           # one file per component, the same format as a template
│   └── lower-third.json
├── skills/               # one folder per skill, Agent Skills format
│   └── podcast-clip/
│       ├── SKILL.md
│       └── generator.js  # optional, run with run_script
├── conversations/        # what was said with the agent, one file per conversation
│   └── 1794568860-launch-teaser.json
├── projects/
│   └── launch-teaser.motioon/
│       ├── project.json
│       ├── storyboard.md
│       ├── assets/       # media of this project only
│       └── …
└── .cache/               # thumbnails, brand board, analyses (deletable)
```

`workspaces.json` is only a reminder: the folder is the truth. A workspace that is not
there any more is shown as missing and can be located or removed from the list. Opening a
`.motioonspace` folder (or a project inside one) adds it.

A project knows its workspace by where it is: the nearest `.motioonspace` folder above it.
No path to the workspace is written into the project, so moving or renaming the workspace
folder breaks nothing.

## 4. The workspace document

`workspace.json` is a document like `project.json` and follows the same rules:

- A `WorkspaceSession` owns it, as `Session` owns a project: every change is a `Command`,
  with its own undo history, an atomic rewrite after each command, and a reload as one undo
  step when the file changes on disk. `guidelines.md`, `components/` and `skills/` are
  owned by it too.
- It carries a `schema_version` and has its own migrations.
- A project's `Session` holds a shared handle to its workspace's session and resolves
  against it; a workspace change is seen by every open project of it at once.
- A change made from inside a project to the design system, a component or a skill is a
  workspace command. It lands in the workspace's history, not the project's. One agent
  edit that changes both (adds a brand color and uses it) is two undo steps in two
  histories; the editor's undo follows the history of the last change it made.

## 5. Design system

More than today's brand kit (colors and fonts). Everything a video needs to look and sound
like the brand:

| Part | What it holds |
|---|---|
| Colors | Roles (primary, accent, surface, text, …) with light and dark values |
| Type | Roles (display, heading, body, caption) with family, weight, and size relative to the format's short edge |
| Logos | Variants: mark, wordmark; for light and dark backgrounds; clear space |
| Motion | The brand's easing, enter / exit durations, text animation style, transition style |
| Sound | Its whoosh and its pop (described, for `generate_sfx`), music character, loudness target |
| Captions | The brand's caption look (one of the ready-made looks with its colors and font) |
| Guidelines | `guidelines.md`: voice and tone, what never to do, how the logo is used |

Motion and sound tokens are what a design system for still images does not have, and what
makes videos of a brand feel like one series.

Built so far: colors, type roles, motion, sound, the logo (a file of the shared media for
light backgrounds and one for dark) and the captions (a ready-made look and a position);
`add_captions` uses the brand's captions unless told otherwise. A type role has a size (px at a 1080 px
shorter side; texts bind it and follow it in every format). The logo may have a clear space
(`logo.clear_space`, a share of its height on each side; workspace version 4), which the
layout check holds text and shapes out of. Not yet: logo variants beyond light and dark.

**Resolution.** A value bound to the brand (`{"brand": "heading"}`, `{"var": "brand.primary"}`,
a motion token on a text animation) resolves layer → project override → workspace. Today's
`Project.brand` becomes the project's override: empty means "as the workspace says". The
binding syntax does not change. A project without a workspace resolves from its own brand
alone, as today. This needs a migration: a project moved into a workspace keeps its own
brand as overrides until the person (or agent) clears them.

**Snapshot.** An export writes the resolved design system with the file it wrote into the
project's history of exports (`exports.json` in the bundle, not beside the video, which may
be anywhere). When a project is opened after the workspace's design system changed, the
editor and `get_overview` say which tokens differ since its last export. Built.

**Generating it.** The person gives a name and links (site, social pages) when creating the
workspace. The agent reads them (`inspect_website`, `import_url`, `add_font`), asks what it
cannot decide (`ask_user`), writes the tokens and `guidelines.md`, and renders a **brand
board**: one frame showing the colors, the type roles, the logos and a sample lower third
made with the motion tokens. The person and the agent judge the same picture.

## 6. Media

- `media/` holds what is shared. A project's own `assets/` holds what is only its own.
- Each item has a description and tags (`workspace.json`), filled in on import by what the
  app can see and hear (vision labels, a transcript's first lines, length, transparency)
  and editable. They are for the agent: "the dark logo", "office b-roll, close-up" must be
  findable by asking.
- A project refers to workspace media without copying it (an asset whose path is relative
  to the workspace). "Move out of the workspace" and archiving a project copy what it uses
  into its own `assets/`.
- A project asset can be promoted to the workspace ("Add to workspace media").

Built so far: `media/` with a description, tags, size and length per file; the agent's
`list_workspace_media`, `add_workspace_media` (a file or a folder of them),
`describe_workspace_media`,
`use_workspace_media`; the Media page; descriptions and tags filled in on import by what the
app sees and hears (marked as the app's until a person or agent corrects them). A project
uses a shared file by a copy in its own `assets/` (`use_workspace_media`), not by reference
yet.

## 7. Components and the app library

- A **component** is a workspace precomp: a file in `components/`, the same format as the
  library's components in `resources/library/components/` (a small document with its formats, variables
  and compositions). Its variables are its parameters; it is format-aware like any precomp.
- A precomp layer may show a workspace component. It is live: changing the component
  changes it in every project; a project that wants its own version makes a copy into the
  project ("Detach").
- A project's precomp can be promoted ("Make a workspace component"); a storyboard scene's
  range can be too ("Make this scene a component").
- The **app library** replaced the old template gallery: components and skills under
  `resources/library/`, each with an id and a version (`lower-third@3`), and the app
  version it came with. Library components are written only with design system tokens, so
  a fork takes on the workspace's brand by itself.
- **Fork** copies a library item into the workspace and records where it came from
  (`forked_from: { id, version }`). When a newer app release has a newer version, the
  workspace shows "Update available" with the difference; applying it is the person's or
  agent's choice, and their changes to the fork are kept where they do not conflict.
- Components can also be made from scratch: in the editor (open a component as a
  composition and edit it) or by the agent (`apply_ops` targeting the component).

Built so far: `components/<id>.json`; the library (`motioon_model::library`: four
components, promo, quote, lower third and sale, version 1, which `use_component` also puts
into a project as its own copy, in a workspace or not); `fork_from_library` (with `update` to take a newer
version, merged with the fork's own changes; `discard_changes` to replace them), `list_components`, `use_component` (live: the composition
follows the component, its layers cannot be changed in the project), `detach_component`
(and Detach in the precomp's inspector), `save_component` (with `update` to replace a
component, which every live copy follows); the Components and Library pages. A component is
changed by detaching a copy, changing it and saving it back with update, not inside its live
copies; a scene of the timeline made a component (`save_scene_component`, or in the editor at
the playhead). A newer version merges with the fork's changes against the version it was
forked from; a release that bumps an item keeps the text it replaced (`library::PAST`), so
older forks still merge.

## 8. Skills

- A skill is a way of working: how a TikTok hook is built, what a podcast clip needs, the
  steps of a product launch video. It is markdown with frontmatter in the Agent Skills
  format (`SKILL.md`), so Claude Code and other agents can read the same folder from
  outside the app.
- A skill may name the components it uses and carry a generator (`generator.js`), run with
  `run_script`, for the parts that are mechanical.
- The app library has skills; they are forked into a workspace and edited like components.
  A person can write their own in the editor or in any text editor.
- A storyboard's brief names the skill it follows; the agent reads it before writing the
  storyboard and before building the video.

Built so far: `skills/<id>/SKILL.md` (found in the folder even when written outside the app),
three library skills (product launch, how-to, podcast clip), `list_skills`, `get_skill`,
`write_skill`, the Skills page; the brief's `Skill: <id>` line (chosen by the agent writing
the storyboard, or on the storyboard screen's brief card), refused by `write_storyboard` when
the workspace lacks it, read before building; a skill's generator (`generator.js` beside its
SKILL.md, run with `use_generator` as `skill:<id>`, which get_skill points to with the params
it reads; the library's how-to skill carries one for its step cards and recap).

## 9. Storyboard

### 9.1 The file

`storyboard.md` in the project bundle. A brief at the top, then one `##` heading per scene,
in order. Everything under a heading belongs to that scene. The lines below are what the
agent writes by default; none of them is required, and a person removing or rewording them
breaks nothing.

```markdown
# Launch teaser

Goal: get sign-ups for the beta. Audience: indie video creators.
Platforms: Reels, Shorts. Length: 15 s. Tone: confident, a little playful.
Call to action: "Join the beta at motioon.app". Skill: product-launch.

## Hook · 2 s
Purpose: stop the scroll. Priority: must keep.
Visual: a messy timeline collapses into one clean frame. On screen: "Editing is slow."
Audio: glitch hit on the collapse; music starts on beat 1.

## Problem · 4 s
Purpose: say why it hurts. Priority: can shorten.
Visual: three quick cuts of someone dragging keyframes. On screen: "Hours per video."
Audio: voice: "Every video takes hours you don't have."

## CTA · 3 s
Purpose: the sign-up. Priority: must keep.
Visual: logo, URL, button. Constraint: logo visible at least 1 s, URL in the last 2 s.
Audio: riser into a soft pop on the button.
```

Purpose, priority and constraints are there for the agent's decisions, not for show: asked
to "make it 10 seconds", it needs to know which scene can lose time and which must stay.
Classic storyboards leave intent out because the people reading them already know it.

### 9.2 Scenes on the timeline

- The main composition gets `scenes`: an ordered list of `{ name, start }`; each scene ends
  where the next begins (the last at the composition's end). A schema bump and a migration.
- A scene's name is its heading's text, without the duration (`Hook`). Renaming a heading
  renames its scene in the same command; deleting a heading leaves its range marked as not
  in the storyboard; a heading without a range is a scene not built yet.
- Scene borders move with ripple edits (`ripple_delete`, `cut_silences`, trimming in the
  timeline), so the link holds while the video changes.
- Scenes are drawn as a band above the timeline's tracks; a click selects the range.

### 9.3 Commands and saving

- `Session` owns `storyboard.md` like `project.json`: changes are commands
  (`SetStoryboard` with the whole text, `EditStoryboard` with a text to find and its
  replacement), each an undo step; it is rewritten atomically; an outside edit is reloaded
  as one undo step.
- A story change that also changes the timeline (a scene removed, two swapped) goes in one
  `apply_ops` with the timeline edits: one undo step.

### 9.4 What the agent gets

| Tool | What it does |
|---|---|
| `get_storyboard` | The text, and for each scene what is true now: its range and length against the one written, whether it is built, its status |
| `write_storyboard(text)` | Writes the whole storyboard (a first draft, a rewrite); scenes whose headings stayed keep their ranges |
| `edit_storyboard(old, new)` | Replaces one piece of text, as an editor's find-and-replace; refused, with nothing changed, when the text is not found or is found more than once |
| `check_storyboard(scene?)` | For each scene, side by side: its text, and the facts of its range (length, the text on screen, the media, components and sounds used, a frame at its middle). The agent judges whether they match; the tool does not parse the storyboard to decide |
| `set_scene` (in `apply_ops`) | Places, moves or renames a scene's range |

`get_overview` says whether the project has a storyboard and how many scenes are built.

The rule the agent is given (system prompt, `get_docs`): **the storyboard comes first.** A
request that changes the story is written into the storyboard, then built. A request that
contradicts it (make it longer than the length written, drop a "must keep" scene) is either
written into the storyboard as well, in the same step, or asked about with `ask_user`.
After building a scene the agent runs `check_storyboard` on it.

### 9.5 Making a video from it

1. The person writes a brief, or a few lines, or nothing but a goal.
2. The agent writes the storyboard (`write_storyboard`), following the workspace's
   guidelines and the skill the brief names, and asks what it cannot decide.
3. The person edits it: in the storyboard panel, in chat, or in any text editor.
4. "Make the video": the agent builds scene by scene, places each scene's range, checks
   each one against the storyboard, and says where it could not follow it.
5. From then on every request in the editor's chat is read against the storyboard.

### 9.6 In the editor

A Storyboard tab: the markdown shown as one card per heading, each next to a frame of its
range and its real length (marked when it differs from the length written). Clicking a card selects its range;
editing is done in the text, in place. "Make the video" and "Check" buttons run the agent
with the steps above.

## 10. The agent's view of a workspace

New tools, each named for its task (AGENTS.md, "Agents first"):

| Tool | What it does |
|---|---|
| `get_workspace` | Name, links, about, audience; how many projects, components, skills, media; what differs from the library |
| `get_design_system` | Tokens with the layers of this project bound to each, and the project's overrides; replaces `get_brand_kit` (kept as an alias) |
| `get_guidelines` | `guidelines.md` |
| `list_components`, `list_skills`, `get_skill` | The workspace's, with where each came from |
| `list_library(kind)` | What the app library has that the workspace has not forked, and updates to forks |
| `fork_from_library(id)` | Copies a library component or skill into the workspace |
| `create_project(name, storyboard?)` | A new project in the workspace, optionally with a first storyboard |
| `set_logo(file, on_dark)` | The brand's logo for light and dark backgrounds: a file of the shared media, an asset of the project or an image on this Mac (added to the media), in one undo step |
| `render_brand_board` | The brand board frame, the logos on a light and a dark card |
| `list_workspace_media(query)`, `add_workspace_media`, `describe_workspace_media`, `use_workspace_media`, `remove_workspace_media` | The shared media, found by what is in it, brought into a project, taken out (projects keep their copies; undo brings the file back) |
| `render_component(id, at, format)` | A frame of a component as it is, with the brand, without putting it in the project |
| `use_component`, `save_component`, `write_skill` | A component into this project, a composition of it into the workspace, a skill written |

Workspace edits (tokens, guidelines, media metadata, components) were planned as operations
of `apply_ops` with a `workspace` target; they are tools of their own instead, each one
call and one undo step. `list_assets` lists workspace media next to the project's, with descriptions and
tags.

The MCP server serves the open workspace and, inside it, the project the editor has in
front; `get_overview` ends, as today, with what the editor shows.

Evaluation prompts to add (`crates/motioon-agent/evals/prompts.json`): make a design system
from a site; write a storyboard from a one-line goal; build a video from a given storyboard
and stay true to it; shorten a video to a length the storyboard does not allow (it must ask
or rewrite the storyboard); cut the scene that can go, not the one that must stay; use a
workspace component and the brand's motion tokens without being told.

## 11. The app: from the start screen to a video, the editor last

AI assisted first. The person works on the start screen and the storyboard; the video is
made without the editor open; the editor (unchanged) is where they go to fine-tune.

1. **Start.** No workspace known: a link to the brand, and the workspace's assistant
   drafts its design system, motion, sound and guidelines while the person watches the brand
   board fill in. Otherwise the workspace opened last, on its projects; its menu holds the
   other workspaces and the workspace's settings (what the agent knows about the brand), and its pages are tabs
   (Projects, Brand, Components, Media, Skills; the app library beside Components and
   Skills). The person talks to the agent in one bar at the bottom of every screen: about
   what the screen shows (a chip says what), with images, choosing the agent, its model and
   its effort. A workspace with no video makes its first from the bar's words, or from a
   start picked on the page.
2. **Storyboard screen.** A new project, or one still being drafted, opens here instead of
   the editor: the brief and the media to use, the scene cards (the markdown storyboard as it
   is), the assistant writing and revising it (`write_storyboard`, `edit_storyboard`). A
   person's edits are `Session` commands.
3. **Generate.** An app-level job, not tied to a window: the agent works in a session of the
   project with no editor (`motioon-agent` + `motioon-mcp` + `Session`), given the
   storyboard, the formats, the media and the brand. It builds the edit with the tools it
   has (`apply_ops`, `set_scene`, `check_storyboard`, `check_layout`), scenes being ranges of
   the main composition (precomps stay a tool, not a rule). The edit is published as an
   editable bundle with each format's layout check in a production record; nothing is
   rendered. A new generation keeps the previous bundle.
4. **Result.** The edit played live by the engine (one tab per format, the time kept across
   tabs, earlier versions a click away); Download is the only thing that renders files: the
   formats ticked, at the size, frame rate and codec chosen.
5. **Editor.** "Open in editor" opens the bundle at the format, the time and the scene the
   person was looking at; the assistant there knows which scene that is.

## 12. Open questions

- Several projects of one workspace open in several windows at once: they share one
  `WorkspaceSession`; whose undo does a workspace change go to when two windows edit it?
- A component changed while a project using it is being exported: the export takes a
  snapshot at its start, as it does of the document today; confirm.
- The agent changing the design system changes every project's videos. Nothing is fenced
  off from the agent (AGENTS.md), so it is allowed; it should still say which projects
  it touches, and the person can undo it in one step.
- Fonts in library components must be ones the app may ship (Google Fonts licenses).
- Measure, with the evaluation set, whether the purpose / priority / constraint lines in a
  storyboard change how well the agent shortens and rebuilds; drop them from the default
  if they do not.
