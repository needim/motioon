# Working on motioon

For coding agents (and anyone new). What the product is and how it is built is in
[ARCHITECTURE.md](ARCHITECTURE.md); how to run it is in [README.md](README.md); what is done
and what is next is in [ROADMAP.md](ROADMAP.md). This file is only what those do not say:
the rules of the repository and the things that are easy to get wrong.

## The repository

A Rust workspace, macOS only (Metal, AVFoundation, Vision, Speech).

| Crate | What it is |
|---|---|
| `motioon-model` | The document, commands, undo history, `Session` (the one owner of a project on disk) |
| `motioon-engine` | Evaluation and rendering (vello / wgpu, parley text, WGSL effects) |
| `motioon-media` | Decoding, export, analysis (beats, captions, subject lift, reframe) |
| `motioon-script` | Scripts and expressions (rquickjs) |
| `motioon-mcp` | The MCP server agents edit the document through |
| `motioon-agent` | The ACP client for the assistant inside the editor (Claude, Codex) |
| `motioon-production` | Making a video without the editor: agent + MCP server + `Session` on a copy of the project, the edit published with each format's layout check, a format rendered only when downloaded |
| `motioon-editor` | The editor (GPUI from gpui-kit 0.10: `gpui-pre` 0.3.12) |
| `motioon-cli` | Command line: validate, frame, render, import, analysis |

## Agents first

motioon is a video editor built to be used by an AI agent through MCP, with a person
directing and correcting. Every feature is designed from that side first: what the agent
asks for and what it gets back comes before the panel a person clicks. A feature that only
exists in the editor's UI is not finished.

For anything new, in this order:

1. **The document can say it.** The feature is data in the model and a `Command` that
   changes it, so it is saved, undone and validated like everything else.
2. **An agent can do it.** It is reachable through `apply_ops` or a tool of its own, in as
   few calls as a person would need clicks, and atomically. A task of its own gets a tool
   named for it (`list_assets`, `get_brand_kit`), not an option on another tool or a section
   in a bigger answer: a tool named for what it does is what an agent looks for. Edits that
   belong together stay operations of `apply_ops`, so they are one undo step.
3. **An agent can see it.** What the feature produced shows up where agents look
   (`get_overview`, `get_layers`, the layout check, the contact sheet), so the agent can
   judge its own work without a person telling it.
4. **An agent can find out about it.** The tool description and `get_docs` say what it is
   for and show one example. Descriptions are the agent's whole manual: short, exact, and
   changed in the same commit as the behaviour.
5. **A refusal tells the agent what to do next.** An error names the operation, the value
   and the valid options ("unknown text preset 'flying'. Options: …"), and says that nothing
   was changed. Accept what agents really send (an id it just created in the same batch,
   an operation sent as JSON text) rather than teaching each agent the strict form.
6. **It is measured.** A prompt in `crates/motioon-agent/evals/prompts.json` asks an agent
   to use it, with what a good result must contain.
7. **Then the editor.** The UI is another client of the same commands: it shows what the
   agent did and lets the person change it.

The same goes the other way: something a person can do in the editor that an agent cannot
do through MCP is a gap to close, not a UI feature.

## Rules

- **Everything in the repository is in English**: UI text, comments, documentation, commit
  messages, test names.
- **The tree is `cargo fmt` clean.** Run `cargo fmt --all` before a commit.
- **`cargo clippy --workspace --all-targets` stays clean.** Fix what it points at rather than
  reaching for `#[allow]`.
- **Every change to the document is a `Command`** run through `Session::execute`, for a
  person and an agent alike. Nothing writes `project.json` directly; that is what keeps
  undo, saving and external-change detection working.
- **Nothing in the document is off limits to the agent.** There is no "set by hand" lock:
  a person and an agent may change any value, and every change is an undo step. Don't add
  a way to fence values off from the agent; it was tried and removed (it was hard to
  understand in the UI, and it kept agents from doing what was asked).
- **A new field of a layer goes in both the struct and its serialization struct** (for text,
  `TextLayer` and `TextLayerOut`), with a round-trip test. A field only in the first is lost
  on save.
- **A change to the document format needs a migration** (`motioon-model/src/migrate.rs`) and
  a bump of `SCHEMA_VERSION`.
- **`examples/` holds projects people work in**, on their own machines: it is not in the
  repository (`.gitignore`; its media is not ours to publish). Don't change them as a side
  effect of a code change. Tests and the README use `tests/fixtures/`.
- **Keep the documents true.** A change to behaviour that ARCHITECTURE.md or README.md
  describes is changed there too, in the same commit.
- **CI, signing and distribution are deferred** until the product is
  done. Don't add them.
- **Icons come from the free Hugeicons set** in `resources/hugeicons/` (stroke-rounded, MIT:
  its `LICENSE.md`). Never the Pro set: its license does not allow the icons in public
  sources. A selected state is the same icon in the accent color, not a solid one. Find one by
  what it shows (`ls resources/hugeicons/stroke-rounded | grep -i <word>`), bring it in with
  `resources/hugeicons/use-icon.sh <set name> [<name in the editor>]` (it copies it to
  `crates/motioon-editor/assets/icons/`, already in `currentColor`) and register it in
  `crates/motioon-editor/src/icons.rs`. Never take an icon from another set. When none shows
  what is needed, make it from the set's own: rotate or mirror one (a `transform` on its
  group: the top-right corner turned to the bottom left), combine parts of two (a badge from
  one on the shape of another), fill its outline (`fill="currentColor"` on the path: play,
  pause, the keyframe, the platform UI's marks), or edit its paths, keeping the set's look: the 24 × 24 grid,
  the 1.5 stroke with round caps and joins, `currentColor`. Name the file for what it shows
  and say in a comment at its top which set icons it was made from. The only drawings of the
  editor's own are those the set cannot show: the stroke caps (`cap-*`), the single-corner
  and corner-split labels, the gradient stop, corner smoothing and stroke weight labels, the
  scrub cursor and the rotate cursor.
- **The editor is built on gpui-kit**, which pins the GPUI it runs on (`gpui-pre`, re-exported
  as `gpui`), and is moving onto its components (`gpui_kit::component`): reach for one before
  writing a control of the editor's own. The look comes from `theme.rs` through the motioon
  theme (`kit_theme.rs`); a color a component needs goes there, not on the component. GPUI
  comes only through gpui-kit's version, never a second one. Don't edit
  `vendor/gpui-pre-macos` beyond its one fix (ARCHITECTURE.md §10.1).

## Comments and names

Comments say why, or what is not obvious from the code, in plain sentences. Tests are named
for what they show (`a_toast_offers_to_undo_a_deletion`), not for the function they call.
Messages the user sees are one line: a short lead, then a colon and the detail, or a hint in
parentheses (`toast_ui::headline` splits them).

## Checking a change

```bash
cargo fmt --all
```

```bash
cargo clippy --workspace --all-targets
```

```bash
cargo test --workspace --release
```

Rendering is compared to reference images (`crates/motioon-engine/tests/golden/`). If the
render changed on purpose, regenerate them and look at the new images before keeping them:

```bash
MOTIOON_UPDATE_GOLDEN=1 cargo test --release -p motioon-engine --test golden
```

To see what a frame costs (geometry, building the scene, rendering, reading it back), on a
scratch copy of a project; the second argument is a composition, the third the frame rate:

```bash
cargo run --release -p motioon-media --example frame_bench -- <project.motioon> [comp] [fps]
```

What reading a video frame costs (a jump, playing, scrubbing back and forth, from the video and
from its proxy, made next to it the first time), at the preview's size:

```bash
cargo run --release -p motioon-media --example seek_bench -- <video> [width height]
```

### The editor

The editor is tested without taking the screen: it runs in a background window and is driven
through a control file, never with the real pointer or keyboard.

```bash
cargo test --release -p motioon-editor --test scenarios -- --ignored --test-threads=1
```

To drive it by hand, start it with `MOTIOON_DEBUG_BACKGROUND=1` and
`MOTIOON_DEBUG_CONTROL=<file>` on a scratch copy of a project, and append lines to the file
(`click`, `dblclick`, `drag`, `key`, `type`, `target-click NAME`, `layer-click ID`, …; see
`crates/motioon-editor/src/debug_control.rs`), or the editor's own commands that set it up
(`select ID`, `time SECONDS`, `format ID`, `inspector-scroll PX`, …; see
`crates/motioon-editor/src/editor/debug.rs`). A line that could not be run is written to
`<file>.errors`. Give a new control something to be found by:
`debug_control::target("name")`. A target in the part of a scrolling panel that is scrolled
out of view still has bounds, but a click there reaches nothing (the inspector's lower rows,
under the timeline): scroll it into view first (`inspector-scroll PX`). A background window does not redraw on its own, so
animations cannot be judged this way; say so instead of claiming they were checked.
`frames N` draws N frames one after another: with playback on (`key space`) that is the
editor playing as fast as it can, which is how the cost of a frame is measured.

The editor starts itself a second time (to hold its own privacy permissions), so stopping
the process you started leaves the window open. Start it with `MOTIOON_RESPONSIBLE=1` to
keep it one process, or stop it by its project path (`pkill -f <scratch path>`). Check that
no window of yours is left when you are done, and never stop an editor you did not start.

What a frame of the editor costs is in the performance badge in the toolbar (off until View ▸
Frame Cost turns it on, or `MOTIOON_DEBUG_FRAMETIME` below; a click opens
it to every stage: scene, GPU, readback, copy, interface, paint, rest). Started with
`MOTIOON_DEBUG_FRAMETIME=1` the editor prints the same stages to stderr once a second while
frames follow each other. In a background window, drive it with `key space` and `frames N`
(not `redraw`, which draws ten frames a second and lets the GPU idle in between).

`MOTIOON_DEBUG_WINDOW=WxH` opens the start window at another size, to see how a page lays out
in it.

A control of the window (not the canvas) checked by its pixels: build with
`--features window-capture` (it turns on gpui's test support, so it is off in the app) and send
`window-capture`, which saves the window to `<file>.window.png`. Such scenarios are
`#[cfg(feature = "window-capture")]` and run with that feature:

```bash
cargo test --release -p motioon-editor --features window-capture --test scenarios -- --ignored --test-threads=1
```

A picture that does not show on the canvas: start the editor with `MOTIOON_DEBUG_IMAGES=1`.
It prints vello's image atlas on stderr (its size, what was uploaded and evicted) and every
image asset the media source gave no picture for.

Captions that come out wrong or empty: run with `MOTIOON_DEBUG_SPEECH=1` (the editor, the CLI or
the MCP server alike). It prints on stderr each language speech recognition tried with its
score, and why SpeechAnalyzer failed before the older recognizer took over. The debug variables
the libraries answer to are named in `motioon_model::debug`.

A new control of the start window goes in the component gallery
(`crates/motioon-editor/src/gallery.rs`, opened with `motioon-editor --gallery`) in each of its
states, and its tests there (gpui-kit's UI integration tests, `#[gpui_kit::test]`) press it with
the pointer and the keys; they run headless in a fraction of a second:

```bash
cargo test --release -p motioon-editor --bin motioon-editor gallery
```

A step through the start window that needs no editor window goes in the headless start window
tests (`src/start_window_scenarios.rs`, on the harness in `src/start_window_tests.rs`): the
real start window in gpui-kit's test window, driven by the scenarios' own commands and targets
(`ui.send(cx, "target-click nav-media")`), in a fraction of the time a background window takes.
They run with the gallery's tests (`cargo test --release -p motioon-editor --bin motioon-editor`).

A new piece of editor behaviour gets a scenario test in
`crates/motioon-editor/tests/scenarios.rs`. Each test's editor runs with a home of its own
(`Ui::home`: the left panel open, the tips seen), never this machine's preferences, which the
person using the editor and other tests change; a test that needs other preferences passes
its own `HOME` (`TestHome`).

### The MCP tools and the agents

A change to a tool, its description or the documents agents read (`get_docs`) is checked
with the evaluation set, which asks a real agent to do real tasks:

```bash
cargo run --release -p motioon-agent --example eval -- claude
```

`--only <id>` runs one prompt, `codex` in place of `claude` runs the other agent,
`--rescore <dir>` scores an earlier run again without asking the agent. Prompts and what is
expected of each are in `crates/motioon-agent/evals/prompts.json`. `MOTIOON_MCP_TRACE=1`
prints every call the server refused and why: when an agent fails a call, the question is
first whether the tool should have accepted it. `MOTIOON_MCP_TRACE=calls` prints every call
with what was sent and the start of the reply: where an agent takes more calls than its
budget, it shows which ones and why. The `voice-captions` prompt needs the speech
recognition permission and so a terminal that has it.

## Commits

Small, on `main`, one subject per commit, the message saying what changed for the user of
the product or the code (`Editor: toasts at the top center instead of the status line`).
Commit only when asked.
