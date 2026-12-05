# motioon

A video and motion graphics editor built to be used by an AI agent through
[MCP](https://modelcontextprotocol.io), with a person directing and correcting. You describe
a video; an agent (Claude Code, Codex, or any MCP client) writes the storyboard, builds the
edit, looks at its own frames and fixes what it sees; you watch it being made, change
anything in the editor, and export each format (9:16, 16:9, 1:1, …).

https://github.com/user-attachments/assets/a0cc14bd-b3d8-40d0-84e0-898e75fbb6ec

*This announcement was made in motioon itself: a Claude agent built it from a storyboard
through the MCP server.*

![A finished video on the Preview page: the 9:16 format playing under the platform's UI, the storyboard's scenes under the player, Download, and the checks the production ran](docs/screenshots/preview.webp)

> [!WARNING]
> **motioon is experimental.** It is a work in progress shared as it is being built, not a
> finished product:
>
> - There are no releases, no signed builds and no installer: you build it from source.
> - The project format, the MCP tools and the command line change without notice, and a
>   project made with one version may need a migration or may not open in another.
> - Expect bugs, rough edges and missing features. Keep copies of anything you care about
>   and do not rely on it for production work.
> - It runs on macOS only (Apple Silicon), and agent features use your own Claude / Codex /
>   ElevenLabs accounts and their usage.

For how it is built and why, see [ARCHITECTURE.md](ARCHITECTURE.md); for what is done and
what is next, [ROADMAP.md](ROADMAP.md); for the rules of the repository,
[AGENTS.md](AGENTS.md).

## What it does

- **An editor**: canvas, inspector and timeline, keyframes and easing, text animations,
  shapes, images, video and audio, effects and particles, custom WGSL shaders, scripts and
  expressions, several formats of one video with per-format overrides and safe areas.
- **Agents first**: every change is a command with undo, reachable through an MCP server
  (`apply_ops` and tools named for their task). Agents can render frames, contact sheets and
  transitions, and run layout, brand and motion checks to judge their own work.
- **From a brief to a video**: workspaces with a design system, guidelines, media and
  components; a storyboard written with the assistant; a production that builds the edit,
  reviews it and publishes it, playable while it is made.
- **Media analysis on the Mac**: beats, captions from speech (on device), subject lift,
  reframing by tracking the subject, silence cutting, loudness.
- **Export**: H.264, HEVC or ProRes 4444 with transparency, every format at once.

![A workspace's design system, drafted from the company's website: the brand board, logo, colors, type roles, sound, motion, captions and the guidelines the agent reads before every storyboard](docs/screenshots/design-system.webp)

*A workspace's design system: every project in it follows it, and the agent reads it before
it writes a storyboard.*

## Build and run locally

There is no prebuilt app: you build motioon from source with Cargo and run it from the
terminal.

### 1. Requirements

- An **Apple Silicon Mac on macOS 26 or later**. motioon uses Metal, AVFoundation, Vision and
  Speech, so it does not build on Linux or Windows.
- **Xcode** (the full app from the App Store, not only the Command Line Tools), opened once so
  it finishes installing. The editor's GPU shaders need its Metal compiler, and its Swift
  compiler builds the on-device speech program for captions.
- The **Metal Toolchain**, a separate Xcode download:
  ```bash
  xcodebuild -downloadComponent MetalToolchain
  ```
- **Rust**, through [rustup](https://rustup.rs). The repository pins the `stable` channel with
  `rustfmt` and `clippy` (`rust-toolchain.toml`), so rustup fetches the right toolchain on the
  first build:
  ```bash
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```
- Optional, for the assistant inside the editor: Node.js ≥ 22 and the `claude` and/or `codex`
  CLI, signed in (see [The assistant inside the editor](#the-assistant-inside-the-editor-claude--codex)).

If `xcode-select -p` prints `/Library/Developer/CommandLineTools`, point it at Xcode:

```bash
sudo xcode-select -s /Applications/Xcode.app/Contents/Developer
```

### 2. Get the code and build

```bash
git clone https://github.com/needim/motioon.git
cd motioon
cargo build --release -p motioon-editor -p motioon-cli
```

Always build with `--release`: a debug build is too slow to play video. The first build
compiles every dependency and takes several minutes; later builds only recompile what
changed. The binaries land in `target/release/` (`motioon-editor` and the `motioon` command
line).

### 3. Run the editor

```bash
# The start screen: workspaces and their pages (projects, design system, media, components,
# skills, the app library). Make a workspace and a project from there.
cargo run --release -p motioon-editor

# Or open the editor straight on a project: a copy of the test project, which has every feature
mkdir -p ~/motioon-projects && cp -R tests/fixtures/full.motioon ~/motioon-projects/demo.motioon
cargo run --release -p motioon-editor -- ~/motioon-projects/demo.motioon
```

`cargo run` builds first when the code changed, so it is also how you run after pulling.
To add an image, video or audio file in the editor, drag it onto the window.

The editor starts itself a second time so that macOS asks for privacy permissions (such as
speech recognition, for captions) in its own name, not your terminal's: allow them when asked. Closing the window quits both processes. The app keeps its settings, its
caches and the connections you make in `~/Library/Application Support/motioon`.

### 4. Connect an agent

Open a project and use **Connect to Claude Code** in the toolbar, or the **Assistant** tab in
the right panel: see [Using it with AI (MCP)](#using-it-with-ai-mcp) below.

### Troubleshooting

- **The build fails in `gpui` with an error about `metal` or the Metal Toolchain**: run
  `xcodebuild -downloadComponent MetalToolchain`, and check that `xcode-select -p` points at
  Xcode, not the Command Line Tools.
- **`warning: the SpeechAnalyzer program could not be compiled`**: Swift was not found. The
  build still succeeds; captions then use the older speech recognizer. Install Xcode and
  select it with `xcode-select` to get the newer one.
- **Captions come out empty**: allow speech recognition for motioon in System Settings ▸
  Privacy & Security, and run with `MOTIOON_DEBUG_SPEECH=1` to see what recognition tried.

## Using it with AI (MCP)

### From inside the editor (recommended)

While the editor is open, an MCP server runs on `127.0.0.1:47561`. The **"Connect to Claude
Code"** item in the toolbar copies a command of the following form; running it once is enough
(the token is persistent):

```bash
claude mcp add --transport http motioon http://127.0.0.1:47561/mcp --header "Authorization: Bearer <token>"
```

The agent's changes appear in the editor instantly and land in the editor's undo history
(they can be undone with ⌘Z). The agent also sees what the editor shows (the selected layers,
the playhead, the format on the canvas), so "make this bigger" works from an agent connected
this way as well.

### Without the editor

`motioon mcp` exposes a project as an MCP server over stdio. Work on a copy of a project, not
on the test project itself:

```bash
cargo build --release -p motioon-cli
mkdir -p ~/motioon-projects && cp -R tests/fixtures/full.motioon ~/motioon-projects/demo.motioon
claude mcp add motioon-cli -- "$PWD/target/release/motioon" mcp ~/motioon-projects/demo.motioon
```

### The assistant inside the editor (Claude / Codex)

The **Assistant** tab in the right panel uses your own Claude Code or Codex installation and
account over ACP. Requirements: Node.js ≥ 22, the `claude` and/or `codex` CLI (signed in) and
the ACP adapters. When an adapter is missing, the Assistant offers **Install**, which runs npm
for the tested version in the app's folder; or install them yourself:

```bash
mkdir -p ~/Library/Application\ Support/motioon/agents && cd ~/Library/Application\ Support/motioon/agents
[ -f package.json ] || echo '{"name":"motioon-agents","private":true}' > package.json
npm install --omit=optional --save-exact @agentclientprotocol/claude-agent-acp@0.101.0 @agentclientprotocol/codex-acp@2.5.0
```

Headless trial (uses up your account usage):

```bash
cargo run --release -p motioon-agent --example one_shot -- claude
```

### Integrations (ElevenLabs)

Integrations are outside services motioon works with through your own account. They belong
to the app on this Mac, not to a workspace: connect one once and every workspace, project and
agent uses it. Open **Integrations** from the start window's strip (beside App library) or
from the editor's top right, paste the service's API key and press Connect: it is checked with
the service and kept in the login Keychain. Disconnect removes it. An environment variable
(`ELEVENLABS_API_KEY`) takes the Keychain's place, for the CLI or the evals.

With ElevenLabs connected, voiceovers can be spoken by your ElevenLabs voices (the Captions
tab's Voiceover section; `add_voiceover`, `list_voices` for agents), captions made from such a
voice take its own word times instead of recognizing it, and sound effects are made from a
description (the Sound effects tab; `generate_sfx`). Agents see what is connected with
`list_integrations` but never handle a key. Requests spend your ElevenLabs credits; the same
request again is taken from the app's support folder and costs nothing.

## More ways to run it

```bash
# A project at a format and a moment (what the start screen's "Open in editor" does)
cargo run --release -p motioon-editor -- ~/motioon-projects/demo.motioon --format 9x16 --at 4.5

# The start screen on one project's screen (its storyboard and result)
cargo run --release -p motioon-editor -- --show ~/motioon/Acme.motioonspace/projects/launch.motioon

# The component gallery: every start window control in each of its states
cargo run --release -p motioon-editor -- --gallery

# A video without the editor: an agent builds the edit from the storyboard into
# <project>/productions/<id>/edit.motioon (fixture: a test project made on the spot); nothing is
# rendered until one format is exported
cargo run --release -p motioon-production --example produce -- fixture
cargo run --release -p motioon-production --example produce -- ~/motioon/Acme.motioonspace/projects/launch.motioon 16x9,9x16,1x1
cargo run --release -p motioon-production --example produce -- export <project>/productions/<id> 9x16 ~/Movies

# The storyboard screen's assistant without a window: an agent writes a storyboard from a brief
cargo run --release -p motioon-production --example chat
```

### The command line

```bash
# Validate the project
cargo run --release -p motioon-cli -- validate tests/fixtures/full.motioon

# Single frame (PNG)
cargo run --release -p motioon-cli -- frame tests/fixtures/full.motioon --at 1.5s -o frame.png

# Video (H.264 MP4)
cargo run --release -p motioon-cli -- render tests/fixtures/full.motioon -o hello.mp4 --fps 30

# HEVC (smaller), or ProRes 4444 with transparency (the background left out, for editing programs)
cargo run --release -p motioon-cli -- render tests/fixtures/full.motioon -o hello.mp4 --codec hevc
cargo run --release -p motioon-cli -- render tests/fixtures/full.motioon -o title.mov --codec prores4444

# Every format at once, one file each ("<project>-<format>.mp4"; a name already taken gets "-2")
cargo run --release -p motioon-cli -- render tests/fixtures/full.motioon --formats all --out-dir out

# Add an image / video (copied into the project; --layer also adds a layer)
cargo run --release -p motioon-cli -- import ~/motioon-projects/demo.motioon ~/Movies/clip.mov --layer

# Subtitles: an .srt becomes a captions layer; any captions layer goes back out as .srt
cargo run --release -p motioon-cli -- import ~/motioon-projects/demo.motioon ~/Downloads/subs.srt
cargo run --release -p motioon-cli -- export-srt ~/motioon-projects/demo.motioon --layer subtitles -o subs.srt

# Tempo and beats of the music
cargo run --release -p motioon-cli -- beats tests/fixtures/full.motioon --layer beat

# What the app sees and hears in media files (as a workspace's shared media describes them)
cargo run --release -p motioon-cli -- describe ~/Pictures/logo.png ~/Movies/clip.mov

# Reframe a video for another format by tracking the subject (as that format's overrides)
cargo run --release -p motioon-cli -- reframe ~/motioon-projects/demo.motioon --layer clip --format 1x1

# Lift the subject of an image off its background (aligned layer on top; text can go in between)
cargo run --release -p motioon-cli -- lift ~/motioon-projects/demo.motioon --layer photo

# Automatic captions from speech (on device; the speech recognition permission is asked the first time)
cargo run --release -p motioon-cli -- captions ~/motioon-projects/demo.motioon --layer clip --locale en-US --style pop

# A video with different content from a template (variables)
cargo run --release -p motioon-cli -- render tests/fixtures/full.motioon -o matcha.mp4 \
  --var product="Buzlu Matcha Latte" --var price=74 --var accent="#4ade80"
```

## How the app behaves

### Workspaces and productions

Opening a project from the workspace keeps the workspace and its active work open.
Opening the same project again returns to its existing editor, preserving its selection
and undo history; a preview's requested format and moment are applied in the main video,
even if the editor was last viewing a nested composition.
While the workspace window stays open, visiting another page or project preserves unsent
storyboard drafts, media choices, conversations and result downloads. Returning reads
document changes made in the editor or by the assistant.
Switching workspaces in that window also keeps unsaved Guidelines drafts and each workspace's
undo history. After a reusable design correction, the assistant can propose a brand rule.
Choose **Save to brand** to add it to Guidelines as one undo step, or **Keep for this video**
to leave the workspace rules unchanged.

The workspace project has two pages, **Storyboard** and **Preview**.
**Make the video** opens Preview immediately and shows production status and agent activity
while the video becomes playable; the Preview tab turns while it is made. A video reference's
scissors open the part the agent looks at over the page: drag its handles or type the times,
play it, then **Save** or **Save and analyze**.
Media under the brief is footage, logos and sound that can be used in the video.
For reference-led motion, add stills or video references on the storyboard screen, then use
**Analyze** to fold the observations into the brief.

New brand drafts include a source and proposal for motion, captions and sound in Guidelines.
Remote product media and supported files in official brand archives can be imported into
Workspace Media. motioon reads websites directly and does not use an HTTP proxy (a proxy
would bypass its check that a site is not on the local network). The empty Components page
can ask the workspace agent for a reusable starter set. Workspace component packages can
include media and nested scenes; new uses store their content values independently.

A production samples its motion before publishing the finished edit. The result's **Checks**
panel lists sampled candidates and incomplete checks, and can preview a finding or review
the edited version again. **Checks** shows motion candidates and the agent's inspection
decisions separately from scene timing and layout. **Review again** rechecks the current
edit. When the window has room for both columns and the player controls, the player stays in
place while Download and Checks scroll.

In a finished Preview, the gear beside the format tabs opens the editor's format settings: a
switch per size (the first stays on) and any size typed in pixels. Turning one on or off
changes the selected edit and refreshes the layout and download choices.

### Downloads and exports

Switching Preview versions keeps each version's format, moment, download choices and
download progress while the workspace window stays open.
During a download, its captured formats, dimensions, frame rate and codec stay beside
the progress. Editable options are marked "Next download" and apply when started again.
Deleting a version or project, or removing its workspace, stops unfinished downloads and
removes their partial files. Completed downloads saved elsewhere remain.
Closing the window that owns a production or export stops its unfinished work; other
windows stay open. Quitting waits for export cleanup, preserving completed files. Reopening
does not resume interrupted productions or downloads; start them again explicitly.
Exports appear at their final filename only after encoding finishes. A failed or canceled
replacement preserves the previous file. A process crash can leave a hidden `.motioon-export-*`
staging directory beside the destination; it is not a completed video and is not automatically
deleted. Batch exports choose another filename if one is taken while they render. A single
export also uses a new filename if correcting the typed extension would otherwise replace a
file the Save panel did not confirm.

### The assistant's queue

Messages queued on another result version or on the storyboard keep that document as
their target. The current agent turn finishes on its original document before switching.
Queued requests stay visible separately until their turn starts. If the app closes first,
their words remain in the conversation as unsent requests and are not sent automatically.

### The editor

The Inspector's Motion section offers role timing and an optional minimum hold; **Motion**
applies a recipe to the current selection. A recipe that cannot fit the requested time leaves
the edit unchanged. The Scripts section can insert Library generators as editable layers,
including product UI demos. Their parameters can be edited and the layers regenerated.

The canvas selection outline hides while you drag an Inspector number. It returns about
two seconds after you release the drag or commit a typed number with Return or by
leaving the field.

Right-click overlapping layers on the canvas to see the layers at that point in draw
order. Hover a row to preview its outline, then click to select it. Use the canvas zoom
menu or ⌘2 to frame the active selection. Hold V with editor focus to temporarily clear
selection outlines, handles, guides and safe area overlays from the canvas.

Menus and dropdowns work from the keyboard as on the web: ↓ or Tab goes into an open menu,
the arrows and Tab move between its rows and fields without leaving it, Enter or Space
chooses, Esc closes it.

### VoiceOver in the workspace

The workspace switcher and the workspace pages are tabs that say which is chosen. Project
steps, storyboard fields, the media search, Guidelines, assistant answers, and
download options expose their names and current state. Activating a result or a
field in a scrollable collection brings it into view. In Media, search by name or
description to reach an item outside the currently loaded rows. Tab and Shift-Tab
stay in the open workspace switcher or pending questions menu; Escape returns focus
to its trigger.

### VoiceOver in the editor

Playback exposes Play, Pause, Play from start and an adjustable playhead. The Inspector
and Assistant tabs say which is open. In the timeline, each layer is a row: activate it to
select it and open its Inspector. Activate an Inspector text or number field to
edit it, then press Return to commit. Undo and Redo are also available
when there is an edit to undo or redo.

## Development

### Structure

| Crate | Responsibility |
|---|---|
| `motioon-model` | Document model, time, easing, commands, undo, validation |
| `motioon-engine` | Evaluation and GPU rendering with vello |
| `motioon-media` | Decoding, export, analysis (beats, captions, subject lift, reframe) |
| `motioon-script` | Scripts and expressions (rquickjs) |
| `motioon-mcp` | MCP server for AI agents |
| `motioon-agent` | Embedded assistant: Claude / Codex over ACP |
| `motioon-production` | Making a video without the editor: an agent builds the edit from the storyboard, each format is rendered |
| `motioon-cli` | The `motioon` command-line tool |
| `motioon-editor` | The editor (GPUI, through gpui-kit) |

### Tests

The tests use a single test project that contains every feature:
`tests/fixtures/full.motioon`. Its main composition (`main`) is the basic scene; the other features
live in separate compositions (`text`, `promo` + the `price-tag` precomp, `fx`, `chart`, `audio`,
`media`) and when rendering, the tests make the relevant composition the main composition. The scenes'
layer IDs start with the scene name (such as `promo-tagline`). If you change this project, the golden
references that look at it may need to be regenerated.

```bash
cargo test --workspace --release

# To regenerate the golden references (if the render changed intentionally)
MOTIOON_UPDATE_GOLDEN=1 cargo test --release -p motioon-engine --test golden
```

The editor has scenario tests of its own: they start the real editor with its window behind
every other window (no focus, no cursor), drive it through the control file and check what was
saved. They open a window, so they only run when asked:

```bash
cargo test --release -p motioon-editor --test scenarios -- --ignored --test-threads=1

# One scenario, or every scenario whose name contains a word
cargo test --release -p motioon-editor --test scenarios -- --ignored --test-threads=1 focus_ring
```

The editor's own unit tests, and the component gallery's UI tests (gpui-kit's
`#[gpui_kit::test]`: headless, a fraction of a second), run without a window:

```bash
cargo test --release -p motioon-editor --bin motioon-editor
cargo test --release -p motioon-editor --bin motioon-editor gallery
```

One crate's tests, or what a frame costs (on a scratch copy of a project):

```bash
cargo test --release -p motioon-model
cargo test --release -p motioon-mcp
cargo run --release -p motioon-media --example frame_bench -- <project.motioon> [comp] [fps]
```

Before a commit:

```bash
cargo fmt --all
cargo clippy --workspace --all-targets
```

### Measuring agent quality

`crates/motioon-agent/evals/prompts.json` is a set of requests with what each result must
contain. The evaluation runs every one against a real agent in a fresh project and writes a
report, the resulting projects and a contact sheet per prompt to `target/evals/`. A case can
name `review_comp` to inspect the composition it changes; the report names that composition
and keeps layout warnings separate from the prompt rubric. Review failures fail the case.
An opt-in `expect.clean_text_layout` list requires the named text to have no layout issues
in the reviewed composition's enabled formats (matching text exactly, ignoring case and
whitespace). Other fixture warnings remain visible. A case with `"needs": ["speech"]` is
skipped, and said so, when the terminal has no speech recognition permission (asking for it
from a terminal without it ends the whole run). `--rescore` rechecks this opt-in rule
locally on saved projects and returns a failure status when a case fails; it does not ask
the agent again or replace the original report. Run it after
changing the tools, the docs the agents read, the instructions or the presets (it uses up
your account usage: one agent turn per prompt):

```bash
cargo run --release -p motioon-agent --example eval -- claude
```

### Debugging switches

`MOTIOON_DEBUG_WINDOW=WxH` explicitly sizes newly opened Home and Editor windows for layout
checks, including while the desktop is locked. Sizes must be finite and positive, and are
clamped to each window's minimum. Ordinary saved-window restoration is unchanged. The control
command `viewport` writes the actual logical width and height to `<control-path>.viewport`, so
tests can verify the requested layout was created.

For background appearance checks, `MOTIOON_DEBUG_APPEARANCE=light|dark` changes only the app.
With `MOTIOON_DEBUG_CONTROL` set, `MOTIOON_DEBUG_HIGH_CONTRAST=0|1`,
`MOTIOON_DEBUG_REDUCE_MOTION=0|1` and `MOTIOON_DEBUG_ACCENT=RRGGBB` override those inputs
without changing System Settings. These checks exercise the UI's response, not OS setting notifications.

With a control file, `MOTIOON_DEBUG_CANVAS=1` saves each newly rendered editor or Result canvas
to `<control-path>.canvas.png`, using that window's own GPU readback. It works without a desktop
screenshot and keeps different windows separate. It does not capture menus, controls or the
whole window; PNG encoding also makes this mode unsuitable for performance measurements.

`motioon-editor --gallery` opens the component gallery: every control of the start window in
each of its states, to look at side by side (`MOTIOON_DEBUG_APPEARANCE=light` or `dark` picks
the look).

Tests answer what a person would (`system.rs`): `MOTIOON_DEBUG_PICK=<path>:<path>` is the
files any file chooser returns, `MOTIOON_DEBUG_SAVE_DIR=<folder>` the folder a download or an
export is saved in, `MOTIOON_DEBUG_PROMPT_ANSWER=<n>` the button pressed in a question (from
0), `MOTIOON_DEBUG_OPENED=<file>` receives the project and arguments an editor would have
opened on, and `MOTIOON_DEBUG_TOASTS=<file>` appends each toast the editor shows to that
file, a line each.

## Contributing

motioon is experimental and moves fast, so large changes may conflict with work in progress.
Issues are welcome. Before a pull request, read [AGENTS.md](AGENTS.md): it holds the rules of
the repository (every document change is a `Command`, agents first, `cargo fmt` and `clippy`
clean), for people and coding agents alike.

## License

motioon is licensed under the [MIT license](LICENSE). The editor's icons are from the free
[Hugeicons](https://hugeicons.com) set, also under the MIT license
(`resources/hugeicons/LICENSE.md`).

Unless you explicitly state otherwise, any contribution you submit for inclusion in motioon is
licensed under the MIT license, without any additional terms or conditions.
