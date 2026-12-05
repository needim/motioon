//! The editor's commands, in one table: each command's action, title, menu and section,
//! icon, keys (with the key context they work in) and what it runs. Everything else is made
//! from it: the actions themselves, the key bindings (`key_bindings`), the editor's action
//! handlers (`listen`), the menu bar (`menus::menus`) with its menu-only twins
//! (`FromMenu`), the command palette's rows and the Keyboard Shortcuts sheet (`SHEET`, whose
//! rows name the commands they show). Key text anywhere (tooltips, menu notes, the sheet)
//! is read from the keymap through `key_text` / `key_caps`, so it follows the bindings here.
//!
//! A command the start window also runs (play on its Result page, ⌘K into its bar, Undo) says how
//! (`Spec::home`): its keys are bound there too (`Keys::Home`) and the start window's handlers
//! come from the table (`listen_home`).
//!
//! A command whose key has no ⌘ (Space, M, N, F, ←, ⌫, ⌥[ ...) is in the menu bar through a
//! twin (`FromMenu`) without a binding: as a key equivalent such a key would be taken from a
//! text field while typing.
//!
//! To add a command: a row in `commands!` below (and a row of `SHEET` when it has keys; a
//! test checks that).

use gpui::{
    Action, App, AsKeystroke, Context, InteractiveElement, KeyBinding, Keystroke, OsAction, Window,
};
use motioon_model::layer_ops::Reorder;

use crate::editor::{Editor, LeftTab, RightTab};
use crate::elements_ui::{Element, Tool};
use crate::home::Home;

/// Where a command's keys work.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keys {
    /// In the editor while no text field has the focus: when typing, space, ⌫ and arrows go
    /// to the text (gpui-kit's `Input`).
    Editor,
    /// As `Editor`, and not on a focused menu row or button (`theme::PRESSABLE`): Space and
    /// Enter there are the row's (GPUI clicks it as the key comes up, and only when no
    /// shortcut took the key going down).
    EditorNotOnRow,
    /// Wherever the focus is, in any window.
    Anywhere,
    /// In the start window while no text field has the focus: the keys of a command it runs
    /// too (`Spec::home`), besides the command's own.
    Home,
}

impl Keys {
    fn context(self) -> Option<&'static str> {
        match self {
            Keys::Editor => Some("Editor && !Input"),
            Keys::EditorNotOnRow => Some("Editor && !Input && !FocusItem && !Pressable"),
            Keys::Anywhere => None,
            Keys::Home => Some("Home && !Input"),
        }
    }
}

/// The menus of the menu bar, in their order (HIG: App, File, Edit, …, Window, Help last).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum MenuName {
    App,
    File,
    Edit,
    Layer,
    Playback,
    View,
    Window,
    Help,
}

impl MenuName {
    pub const ALL: [MenuName; 8] = [
        MenuName::App,
        MenuName::File,
        MenuName::Edit,
        MenuName::Layer,
        MenuName::Playback,
        MenuName::View,
        MenuName::Window,
        MenuName::Help,
    ];

    pub fn title(self) -> &'static str {
        match self {
            MenuName::App => "motioon",
            MenuName::File => "File",
            MenuName::Edit => "Edit",
            MenuName::Layer => "Layer",
            MenuName::Playback => "Playback",
            MenuName::View => "View",
            MenuName::Window => "Window",
            MenuName::Help => "Help",
        }
    }
}

/// What a command runs.
#[derive(Clone, Copy)]
pub enum Run {
    /// In the editor window.
    Editor(fn(&mut Editor, &mut Window, &mut Context<Editor>)),
    /// Picks a tool in the editor window.
    Tool(Tool),
    /// In the app, whichever window is in front (or none).
    App(fn(&mut App)),
}

/// A command as written in the table.
pub struct Spec {
    /// In the menu bar and the command palette.
    pub title: &'static str,
    /// The menu and the section of it (sections are divided by separators).
    pub menu: Option<(MenuName, u8)>,
    /// The system's own handling of the item (Undo and Redo).
    pub os_action: Option<OsAction>,
    /// In the command palette.
    pub icon: Option<&'static str>,
    /// Its keys; the first is the one shown.
    pub keys: &'static [&'static str],
    pub context: Keys,
    pub run: Run,
    /// What it runs in the start window, if it is one of the start window's: its keys work
    /// there too. A handler that leaves the keys to what has the focus calls `cx.propagate()`.
    pub home: Option<fn(&mut Home, &mut Window, &mut Context<Home>)>,
}

const fn cmd(title: &'static str, run: Run) -> Spec {
    Spec {
        title,
        menu: None,
        os_action: None,
        icon: None,
        keys: &[],
        context: Keys::Editor,
        run,
        home: None,
    }
}

const fn editor(
    title: &'static str,
    run: fn(&mut Editor, &mut Window, &mut Context<Editor>),
) -> Spec {
    cmd(title, Run::Editor(run))
}

const fn app(title: &'static str, run: fn(&mut App)) -> Spec {
    cmd(title, Run::App(run))
}

impl Spec {
    const fn menu(mut self, menu: MenuName, section: u8) -> Self {
        self.menu = Some((menu, section));
        self
    }
    const fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }
    const fn keys(mut self, keys: &'static [&'static str]) -> Self {
        self.keys = keys;
        self
    }
    const fn anywhere(mut self) -> Self {
        self.context = Keys::Anywhere;
        self
    }
    const fn not_on_row(mut self) -> Self {
        self.context = Keys::EditorNotOnRow;
        self
    }
    const fn home(mut self, run: fn(&mut Home, &mut Window, &mut Context<Home>)) -> Self {
        self.home = Some(run);
        self
    }
    const fn os(mut self, action: OsAction) -> Self {
        self.os_action = Some(action);
        self
    }

    /// Whether the menu bar shows it through a twin: a key without ⌘ must not be a menu
    /// key equivalent (see the module docs).
    pub fn needs_twin(&self) -> bool {
        self.keys
            .iter()
            .any(|k| !k.split('-').any(|part| part == "cmd"))
    }
}

/// What the table knows of a command's action type, made by `commands!`.
struct ActionType {
    new: fn() -> Box<dyn Action>,
    is: fn(&dyn Action) -> bool,
    bind: fn(&'static str, Option<&'static str>) -> KeyBinding,
    on_app: fn(&mut App, fn(&mut App)),
}

fn new_action<A: Action + Default>() -> Box<dyn Action> {
    Box::new(A::default())
}
fn is_action<A: Action>(action: &dyn Action) -> bool {
    action.as_any().is::<A>()
}
fn bind_action<A: Action + Default>(
    keys: &'static str,
    context: Option<&'static str>,
) -> KeyBinding {
    KeyBinding::new(keys, A::default(), context)
}
fn on_app_action<A: Action>(cx: &mut App, run: fn(&mut App)) {
    cx.on_action(move |_: &A, cx| run(cx));
}

const fn of<A: Action + Default>() -> ActionType {
    ActionType {
        new: new_action::<A>,
        is: is_action::<A>,
        bind: bind_action::<A>,
        on_app: on_app_action::<A>,
    }
}

/// One command: its row and its action.
pub struct Command {
    pub spec: Spec,
    ty: ActionType,
}

impl Command {
    pub fn action(&self) -> Box<dyn Action> {
        (self.ty.new)()
    }

    pub fn is(&self, action: &dyn Action) -> bool {
        (self.ty.is)(action)
    }

    /// What the menu bar runs for it: its action, or its twin when its key may not be a
    /// key equivalent.
    pub fn menu_action(&self) -> Box<dyn Action> {
        if self.spec.needs_twin() {
            Box::new(FromMenu(self.action().name()))
        } else {
            self.action()
        }
    }
}

/// Declares each command's action and makes the table, `COMMANDS`, in this order.
macro_rules! commands {
    ($($name:ident: $spec:expr,)*) => {
        gpui::actions!(motioon, [$($name),*]);

        pub const COMMANDS: &[Command] = &[$(Command { spec: $spec, ty: of::<$name>() }),*];
    };
}

use MenuName as M;

commands! {
    // motioon
    About: app("About motioon", crate::menus::about_panel).menu(M::App, 0),
    HideApp: app("Hide motioon", |cx| cx.hide()).menu(M::App, 1).keys(&["cmd-h"]).anywhere(),
    HideOthers: app("Hide Others", |cx| cx.hide_other_apps())
        .menu(M::App, 1)
        .keys(&["alt-cmd-h"])
        .anywhere(),
    ShowAll: app("Show All", |cx| cx.unhide_other_apps()).menu(M::App, 1),
    Quit: app("Quit motioon", crate::shutdown::quit).menu(M::App, 2).keys(&["cmd-q"]).anywhere(),
    // File
    Workspaces: app("Workspaces…", crate::menus::workspaces)
        .menu(M::File, 0)
        .keys(&["cmd-shift-o"])
        .anywhere(),
    ImportMedia: editor("Import Media…", |e, _, cx| e.pick_media_files(cx))
        .menu(M::File, 1)
        .keys(&["cmd-i"])
        .anywhere(),
    Export: editor("Export…", |e, _, _| e.export.open = true)
        .menu(M::File, 1)
        .icon("export")
        .keys(&["cmd-e"])
        .anywhere(),
    CloseWindow: editor("Close Window", |_, w, cx| crate::shutdown::close(w, cx))
        .menu(M::File, 2)
        .keys(&["cmd-w"])
        .anywhere(),
    // Edit
    Undo: editor("Undo", |e, _, _| e.undo())
        .menu(M::Edit, 0)
        .os(OsAction::Undo)
        .icon("undo-2")
        .keys(&["cmd-z"])
        .home(Home::undo_key),
    Redo: editor("Redo", |e, _, _| e.redo())
        .menu(M::Edit, 0)
        .os(OsAction::Redo)
        .icon("redo-2")
        .keys(&["cmd-shift-z"])
        .home(Home::redo_key),
    CopyKeys: editor("Copy", |e, _, cx| e.copy(cx)).menu(M::Edit, 1).icon("copy").keys(&["cmd-c"]),
    PasteKeys: editor("Paste", |e, _, _| e.paste_keys()).menu(M::Edit, 1).keys(&["cmd-v"]),
    // Layer operations (same keys as Final Cut).
    DuplicateLayer: editor("Duplicate", |e, _, _| e.duplicate_selection())
        .menu(M::Edit, 1)
        .icon("copy")
        .keys(&["cmd-d"]),
    DeleteLayer: editor("Delete", |e, _, _| e.delete_key())
        .menu(M::Edit, 1)
        .icon("trash-2")
        .keys(&["backspace", "delete"]),
    SelectAllLayers: editor("Select All Layers", |e, _, _| e.select_all_layers())
        .menu(M::Edit, 2)
        .icon("layers")
        .keys(&["cmd-a"]),
    // Layer
    SplitLayer: editor("Split at Playhead", |e, _, _| e.split_selection())
        .menu(M::Layer, 0)
        .icon("scissors")
        .keys(&["cmd-b"]),
    TrimLayerStart: editor("Trim Start to Playhead", |e, _, _| e.trim_selection_start())
        .menu(M::Layer, 0)
        .keys(&["alt-["]),
    TrimLayerEnd: editor("Trim End to Playhead", |e, _, _| e.trim_selection_end())
        .menu(M::Layer, 0)
        .keys(&["alt-]"]),
    // Delete and close the gap.
    RippleDelete: editor("Ripple Delete", |e, _, _| e.ripple_delete_selection())
        .menu(M::Layer, 0)
        .icon("ripple-delete")
        .keys(&["shift-backspace", "shift-delete"]),
    // Draw order. Arrows are independent of keyboard layout (on Turkish Q, `[` `]` are
    // typed with AltGr, so shortcuts like ⌘] do not work).
    BringForward: editor("Bring Forward", |e, _, _| e.reorder_selection(Reorder::Forward))
        .menu(M::Layer, 1)
        .icon("arrow-up")
        .keys(&["cmd-up"]),
    SendBackward: editor("Send Backward", |e, _, _| e.reorder_selection(Reorder::Backward))
        .menu(M::Layer, 1)
        .icon("arrow-down")
        .keys(&["cmd-down"]),
    BringToFront: editor("Bring to Front", |e, _, _| e.reorder_selection(Reorder::ToFront))
        .menu(M::Layer, 1)
        .icon("arrow-up-to-line")
        .keys(&["alt-cmd-up"]),
    SendToBack: editor("Send to Back", |e, _, _| e.reorder_selection(Reorder::ToBack))
        .menu(M::Layer, 1)
        .icon("arrow-down-to-line")
        .keys(&["alt-cmd-down"]),
    // Figma's "Use as mask".
    UseAsMask: editor("Use as Mask", |e, _, _| e.toggle_mask_selection())
        .menu(M::Layer, 2)
        .keys(&["ctrl-cmd-m"]),
    ToggleHidden: editor("Show / Hide", |e, _, _| e.toggle_hidden_selection())
        .menu(M::Layer, 2)
        .icon("eye")
        .keys(&["cmd-shift-h"]),
    // Playback
    TogglePlay: editor("Play / Pause", |e, _, _| e.playing = !e.playing)
        .menu(M::Playback, 0)
        .icon("play")
        .keys(&["space"])
        .not_on_row()
        .home(Home::toggle_play),
    RestartPlay: editor("Play from Start", |e, _, _| {
        e.go_to_edge(false);
        e.playing = true;
    })
    .menu(M::Playback, 0)
    .icon("replay")
    .keys(&["shift-space"])
    .home(Home::play_from_start),
    GoToStart: editor("Go to Start", |e, _, _| e.go_to_edge(false))
        .menu(M::Playback, 1)
        .keys(&["home"]),
    GoToEnd: editor("Go to End", |e, _, _| e.go_to_edge(true)).menu(M::Playback, 1).keys(&["end"]),
    // Arrows: frame step on the timeline, nudge the selection on the canvas (⇧ ten times as far).
    StepBack: editor("Previous Frame", |e, _, _| e.arrow(-1.0, 0.0))
        .menu(M::Playback, 1)
        .keys(&["left"]),
    StepForward: editor("Next Frame", |e, _, _| e.arrow(1.0, 0.0))
        .menu(M::Playback, 1)
        .keys(&["right"]),
    PrevMarker: editor("Previous Marker", |e, _, _| e.jump_marker(-1))
        .menu(M::Playback, 1)
        .icon("flag")
        .keys(&["alt-left"]),
    NextMarker: editor("Next Marker", |e, _, _| e.jump_marker(1))
        .menu(M::Playback, 1)
        .icon("flag")
        .keys(&["alt-right"]),
    ToggleMarker: editor("Add / Remove Marker", |e, _, _| e.toggle_marker_at_playhead())
        .menu(M::Playback, 2)
        .icon("flag")
        .keys(&["m"]),
    ToggleSnapping: editor("Snapping", |e, _, _| e.toggle_snapping())
        .menu(M::Playback, 2)
        .icon("magnet")
        .keys(&["n"]),
    ToggleScrubbing: editor("Scrubbing", |e, _, _| e.toggle_scrubbing())
        .menu(M::Playback, 2)
        .icon("scrub")
        .keys(&["s"])
        .home(Home::scrubbing_key),
    // View
    ShowInspector: editor("Inspector", |e, _, _| e.right_tab = RightTab::Inspector)
        .menu(M::View, 0)
        .icon("sliders"),
    ShowAssistant: editor("Assistant", |e, _, _| e.right_tab = RightTab::Assistant)
        .menu(M::View, 0)
        .icon("sparkles"),
    ToggleLeftPanel: editor("Left Panel", |e, _, _| e.toggle_left(e.left_tab)).menu(M::View, 0),
    ToggleFrameCost: editor("Frame Cost", |e, _, _| e.toggle_frame_cost()).menu(M::View, 2),
    // The left panel's tabs, in the rail's order (the palette lists them as Panels).
    ShowMediaTab: editor("Show Media", |e, _, _| e.show_left(LeftTab::Media)).keys(&["alt-cmd-1"]),
    ShowElementsTab: editor("Show Elements", |e, _, _| e.show_left(LeftTab::Elements))
        .keys(&["alt-cmd-2"]),
    ShowBackgroundTab: editor("Show Background", |e, _, _| e.show_left(LeftTab::Background))
        .keys(&["alt-cmd-3"]),
    ShowSfxTab: editor("Show Sound effects", |e, _, _| e.show_left(LeftTab::Sfx))
        .keys(&["alt-cmd-4"]),
    ShowCaptionsTab: editor("Show Captions", |e, _, _| e.show_left(LeftTab::Captions))
        .keys(&["alt-cmd-5"]),
    ShowStoryboardTab: editor("Show Storyboard", |e, _, _| e.show_left(LeftTab::Storyboard))
        .keys(&["alt-cmd-6"]),
    ShowProjectTab: editor("Show Project", |e, _, _| e.show_left(LeftTab::Project))
        .keys(&["alt-cmd-7"]),
    ToggleFocus: editor("Focus on Selection", |e, _, _| e.toggle_focus())
        .menu(M::View, 0)
        .icon("focus")
        .keys(&["f"]),
    ZoomToFit: editor("Zoom Timeline to Fit", |e, _, _| e.zoom_to_fit())
        .menu(M::View, 0)
        .keys(&["shift-z"]),
    CanvasZoomIn: editor("Zoom In", |e, _, _| e.canvas_zoom_in())
        .menu(M::View, 1)
        .icon("zoom-in")
        .keys(&["cmd-=", "cmd-+"]),
    CanvasZoomOut: editor("Zoom Out", |e, _, _| e.canvas_zoom_out())
        .menu(M::View, 1)
        .icon("zoom-out")
        .keys(&["cmd--"]),
    CanvasZoomFit: editor("Zoom Canvas to Fit", |e, _, _| e.canvas_zoom_fit())
        .menu(M::View, 1)
        .icon("zoom-out")
        .keys(&["cmd-0"]),
    CanvasZoomActual: editor("Actual Size", |e, _, _| e.canvas_zoom_actual())
        .menu(M::View, 1)
        .icon("zoom-out")
        .keys(&["cmd-1"]),
    CanvasZoomSelection: editor("Zoom to Selection", |e, _, _| e.canvas_zoom_selection())
        .menu(M::View, 1)
        .icon("zoom-out")
        .keys(&["cmd-2"]),
    // The start window has no palette: its keys put the cursor in the agent bar.
    CommandPalette: editor("Command Palette…", |e, w, cx| e.toggle_palette(w, cx))
        .menu(M::View, 2)
        .keys(&["cmd-k"])
        .anywhere()
        .home(Home::focus_bar),
    UndoHistory: editor("Undo History", |e, _, _| {
        e.overlays.history_open = !e.overlays.history_open
    })
    .menu(M::View, 2)
    .icon("history"),
    ToggleFullScreen: editor("Enter Full Screen", |_, w, _| w.toggle_fullscreen())
        .menu(M::View, 3)
        .keys(&["ctrl-cmd-f"])
        .anywhere(),
    // Window
    Minimize: editor("Minimize", |_, w, _| w.minimize_window())
        .menu(M::Window, 0)
        .keys(&["cmd-m"])
        .anywhere(),
    Zoom: editor("Zoom", |_, w, _| w.zoom_window()).menu(M::Window, 0),
    // Help
    KeyboardShortcuts: editor("Keyboard Shortcuts", |e, w, cx| e.toggle_shortcuts(w, cx))
        .menu(M::Help, 0)
        .keys(&["cmd-/"])
        .anywhere(),
    ShowTips: editor("Show Tips", |e, _, _| e.overlays.tip = Some(0)).menu(M::Help, 0),
    // In no menu.
    Deselect: editor("Deselect", Editor::escape).keys(&["escape"]),
    // ↑ ↓ nudge on the canvas; with a menu open they go into it.
    NudgeUp: editor("Nudge Up", |e, w, cx| e.up_down(true, w, cx)).keys(&["up"]),
    NudgeDown: editor("Nudge Down", |e, w, cx| e.up_down(false, w, cx)).keys(&["down"]),
    BigLeft: editor("Ten Frames Back", |e, _, _| e.arrow(-10.0, 0.0)).keys(&["shift-left"]),
    BigRight: editor("Ten Frames Forward", |e, _, _| e.arrow(10.0, 0.0)).keys(&["shift-right"]),
    BigUp: editor("Nudge Up by 10", |e, _, _| e.arrow(0.0, -10.0)).keys(&["shift-up"]),
    BigDown: editor("Nudge Down by 10", |e, _, _| e.arrow(0.0, 10.0)).keys(&["shift-down"]),
    // Tools (same letters as Figma).
    ToolText: cmd("Text", Run::Tool(Tool::Add(Element::Text))).keys(&["t"]),
    ToolRect: cmd("Rectangle", Run::Tool(Tool::Add(Element::Rect))).keys(&["r"]),
    ToolEllipse: cmd("Ellipse", Run::Tool(Tool::Add(Element::Ellipse))).keys(&["o"]),
    ToolLine: cmd("Line", Run::Tool(Tool::Add(Element::Line))).keys(&["l"]),
    ToolArrow: cmd("Arrow", Run::Tool(Tool::Add(Element::Arrow))).keys(&["shift-l"]),
    ToolPen: cmd("Pen", Run::Tool(Tool::Pen)).keys(&["p"]),
    EditSelected: editor("Edit Selection", |e, w, cx| e.open_selected(w, cx))
        .keys(&["enter"])
        .not_on_row(),
    // Tab: the next layer; with a menu open it goes into it, as on the web.
    NextLayer: editor("Next Layer", |e, w, cx| e.tab(false, w, cx)).keys(&["tab"]),
    PrevLayer: editor("Previous Layer", |e, w, cx| e.tab(true, w, cx)).keys(&["shift-tab"]),
}

/// A menu bar item of a command whose key has no ⌘: runs the command named (by its
/// action's name) without being a key equivalent itself.
#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = motioon, no_json)]
pub struct FromMenu(pub &'static str);

/// The command of an action (a twin's: the command it stands for).
pub fn command_of(action: &dyn Action) -> Option<&'static Command> {
    if let Some(FromMenu(name)) = action.as_any().downcast_ref::<FromMenu>() {
        return COMMANDS.iter().find(|c| c.action().name() == *name);
    }
    COMMANDS.iter().find(|c| c.is(action))
}

/// The command that picks a tool.
pub fn tool_command(tool: Tool) -> Option<&'static Command> {
    COMMANDS
        .iter()
        .find(|c| matches!(c.spec.run, Run::Tool(t) if t == tool))
}

/// The commands of the menu bar, by menu (in `MenuName::ALL`'s order) and section, each
/// menu in the table's order.
pub fn in_menus() -> Vec<(MenuName, u8, &'static Command)> {
    let mut rows: Vec<_> = COMMANDS
        .iter()
        .filter_map(|c| c.spec.menu.map(|(m, s)| (m, s, c)))
        .collect();
    rows.sort_by_key(|(m, s, _)| (*m, *s));
    rows
}

/// Where a command's keys work: its own context, and the start window's for one it runs
/// there too (unless its keys already work anywhere).
fn contexts(spec: &Spec) -> impl Iterator<Item = Keys> {
    let home = (spec.home.is_some() && spec.context != Keys::Anywhere).then_some(Keys::Home);
    std::iter::once(spec.context).chain(home)
}

/// The key bindings of the commands whose keys work where `keep` says.
pub fn key_bindings(keep: impl Fn(Keys) -> bool) -> Vec<KeyBinding> {
    COMMANDS
        .iter()
        .flat_map(|c| contexts(&c.spec).filter(|k| keep(*k)).map(move |k| (c, k)))
        .flat_map(|(c, k)| {
            c.spec
                .keys
                .iter()
                .map(move |key| (c.ty.bind)(key, k.context()))
        })
        .collect()
}

/// The app-level commands' handlers (they run with any window in front, or none).
pub fn register(cx: &mut App) {
    for c in COMMANDS {
        if let Run::App(run) = c.spec.run {
            (c.ty.on_app)(cx, run);
        }
    }
}

/// The editor window's handlers: each command that runs in the editor, and the menu bar's
/// twins, which run the command they stand for as its keys would.
pub fn listen<E: InteractiveElement>(mut root: E, cx: &mut Context<Editor>) -> E {
    for c in COMMANDS {
        let run = c.spec.run;
        if let Run::App(_) = run {
            continue;
        }
        let editor = cx.entity().downgrade();
        root = root.on_boxed_action(&*c.action(), move |_, window, cx| {
            editor
                .update(cx, |this, cx| {
                    match run {
                        Run::Editor(run) => run(this, window, cx),
                        Run::Tool(tool) => this.tool(tool),
                        Run::App(_) => {}
                    }
                    cx.notify();
                })
                .ok();
        });
    }
    root.on_action(cx.listener(|_, twin: &FromMenu, window, cx| {
        if let Some(c) = command_of(twin) {
            window.dispatch_action(c.action(), cx);
        }
    }))
}

/// What a command of the table does in the editor, for a control that does what its keys do
/// (a button, a menu row). Only for a command that runs in the editor.
pub fn editor_run(action: &dyn Action) -> fn(&mut Editor, &mut Window, &mut Context<Editor>) {
    match command_of(action).map(|c| c.spec.run) {
        Some(Run::Editor(run)) => run,
        _ => unreachable!("{} is not an editor command of the table", action.name()),
    }
}

/// The start window's handlers of the commands it runs (`Spec::home`), on its root.
pub fn listen_home<E: InteractiveElement>(mut root: E, cx: &mut Context<Home>) -> E {
    for c in COMMANDS {
        let Some(run) = c.spec.home else {
            continue;
        };
        let home = cx.entity().downgrade();
        root = root.on_boxed_action(&*c.action(), move |_, window, cx| {
            home.update(cx, |this, cx| {
                run(this, window, cx);
                cx.notify();
            })
            .ok();
        });
    }
    root
}

// ---- Key text ----

/// The keys of an action's first binding (a twin's: those of the command it stands for).
/// Empty if it has none.
pub fn keystrokes(action: &dyn Action, cx: &App) -> Vec<Keystroke> {
    let target = action
        .as_any()
        .is::<FromMenu>()
        .then(|| command_of(action).map(Command::action))
        .flatten();
    let action = target.as_deref().unwrap_or(action);
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let Some(binding) = keymap.bindings_for_action(action).next() else {
        return Vec::new();
    };
    binding
        .keystrokes()
        .iter()
        .map(|k| k.as_keystroke().clone())
        .collect()
}

/// A keystroke as keycaps: its modifiers in the system's order (⌃ ⌥ ⇧ ⌘), then its key.
pub fn caps_of(k: &Keystroke) -> Vec<String> {
    let mut caps = modifier_caps(k);
    caps.push(key_cap(&k.key));
    caps
}

fn modifier_caps(k: &Keystroke) -> Vec<String> {
    let m = &k.modifiers;
    [
        (m.control, "⌃"),
        (m.alt, "⌥"),
        (m.shift, "⇧"),
        (m.platform, "⌘"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, cap)| cap.to_string())
    .collect()
}

fn key_cap(key: &str) -> String {
    match key {
        "space" => "Space".into(),
        "backspace" | "delete" => "⌫".into(),
        "escape" => "Esc".into(),
        "enter" => "↵".into(),
        "tab" => "⇥".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "-" => "−".into(),
        k => k.to_uppercase(),
    }
}

/// An action's keys as keycaps ("⇧", "⌘", "Z"); empty if it has none.
pub fn key_caps(action: &dyn Action, cx: &App) -> Vec<String> {
    keystrokes(action, cx).iter().flat_map(caps_of).collect()
}

/// An action's keys as text, for a tooltip or a menu note ("⇧⌘Z"); empty if it has none.
pub fn key_text(action: &dyn Action, cx: &App) -> String {
    key_caps(action, cx).concat()
}

/// `label` and the action's keys after two spaces, the way tooltips show a shortcut.
pub fn with_keys(label: &str, action: &dyn Action, cx: &App) -> String {
    match key_text(action, cx) {
        keys if keys.is_empty() => label.to_string(),
        keys => format!("{label}  {keys}"),
    }
}

/// The keycaps of several commands side by side, a modifier shared with the one before
/// written once ("⌘ ↑ ↓", "L ⇧ L P").
fn merged_caps(actions: &[&dyn Action], cx: &App) -> Vec<String> {
    let mut caps = Vec::new();
    let mut previous: Option<gpui::Modifiers> = None;
    for action in actions {
        for k in keystrokes(*action, cx) {
            if previous != Some(k.modifiers) {
                caps.extend(modifier_caps(&k));
            }
            caps.push(key_cap(&k.key));
            previous = Some(k.modifiers);
        }
    }
    caps
}

/// The command that shows a tab of the left panel.
pub fn left_tab_command(tab: LeftTab) -> &'static dyn Action {
    match tab {
        LeftTab::Media => &ShowMediaTab,
        LeftTab::Elements => &ShowElementsTab,
        LeftTab::Background => &ShowBackgroundTab,
        LeftTab::Sfx => &ShowSfxTab,
        LeftTab::Captions => &ShowCaptionsTab,
        LeftTab::Storyboard => &ShowStoryboardTab,
        LeftTab::Project => &ShowProjectTab,
    }
}

// ---- The Keyboard Shortcuts sheet ----

pub const GENERAL: &str = "General";
pub const EDIT: &str = "Edit";
pub const TOOLS: &str = "Tools";
pub const LAYERS: &str = "Layers";
pub const PLAYBACK: &str = "Playback and timeline";
pub const FIELDS: &str = "Inspector fields";

/// What a row of the sheet shows as its keys.
pub enum SheetKeys {
    /// The keys of these commands, from the keymap.
    Commands(&'static [&'static dyn Action]),
    /// A gesture or a key no command is bound to (a modifier held while dragging, a field's
    /// own keys), as keycaps.
    Info(&'static [&'static str]),
}

/// A row of the Keyboard Shortcuts sheet (Help ▸ Keyboard Shortcuts, ⌘/).
pub struct SheetRow {
    /// Group in the sheet.
    pub area: &'static str,
    pub label: &'static str,
    pub keys: SheetKeys,
    /// Also shown in the empty inspector.
    pub essential: bool,
}

impl SheetRow {
    pub fn caps(&self, cx: &App) -> Vec<String> {
        match self.keys {
            SheetKeys::Commands(actions) => merged_caps(actions, cx),
            SheetKeys::Info(caps) => caps.iter().map(|c| c.to_string()).collect(),
        }
    }
}

const fn row(
    area: &'static str,
    label: &'static str,
    actions: &'static [&'static dyn Action],
    essential: bool,
) -> SheetRow {
    SheetRow {
        area,
        label,
        keys: SheetKeys::Commands(actions),
        essential,
    }
}

const fn info(area: &'static str, label: &'static str, caps: &'static [&'static str]) -> SheetRow {
    SheetRow {
        area,
        label,
        keys: SheetKeys::Info(caps),
        essential: false,
    }
}

pub const SHEET: &[SheetRow] = &[
    row(GENERAL, "Command palette", &[&CommandPalette], true),
    row(GENERAL, "Keyboard shortcuts", &[&KeyboardShortcuts], false),
    row(GENERAL, "Workspaces", &[&Workspaces], false),
    row(GENERAL, "Import media", &[&ImportMedia], false),
    row(
        GENERAL,
        "Left panel: Media / Elements / Background / Sound effects / Captions / Storyboard / Project",
        &[
            &ShowMediaTab,
            &ShowElementsTab,
            &ShowBackgroundTab,
            &ShowSfxTab,
            &ShowCaptionsTab,
            &ShowStoryboardTab,
            &ShowProjectTab,
        ],
        false,
    ),
    row(GENERAL, "Export", &[&Export], false),
    row(GENERAL, "Enter full screen", &[&ToggleFullScreen], false),
    row(GENERAL, "Hide motioon", &[&HideApp], false),
    row(GENERAL, "Hide others", &[&HideOthers], false),
    row(GENERAL, "Minimize", &[&Minimize], false),
    row(GENERAL, "Close window", &[&CloseWindow], false),
    row(GENERAL, "Quit", &[&Quit], false),
    row(EDIT, "Undo", &[&Undo], true),
    row(EDIT, "Redo", &[&Redo], true),
    row(EDIT, "Copy keyframes", &[&CopyKeys], false),
    row(EDIT, "Paste keyframes", &[&PasteKeys], false),
    row(EDIT, "Duplicate layer", &[&DuplicateLayer], true),
    row(EDIT, "Delete", &[&DeleteLayer], true),
    row(EDIT, "Select all layers", &[&SelectAllLayers], false),
    info(
        EDIT,
        "Add to selection / select range",
        &["⌘", "⇧", "click"],
    ),
    row(EDIT, "Deselect", &[&Deselect], false),
    row(
        TOOLS,
        "Text / rectangle / ellipse",
        &[&ToolText, &ToolRect, &ToolEllipse],
        true,
    ),
    row(
        TOOLS,
        "Line / arrow / pen",
        &[&ToolLine, &ToolArrow, &ToolPen],
        true,
    ),
    row(
        TOOLS,
        "Edit selection (path, text, precomp)",
        &[&EditSelected],
        true,
    ),
    row(
        LAYERS,
        "Next / previous layer",
        &[&NextLayer, &PrevLayer],
        false,
    ),
    row(
        LAYERS,
        "Nudge selection (on canvas)",
        &[&StepBack, &NudgeUp, &StepForward, &NudgeDown],
        true,
    ),
    row(
        LAYERS,
        "Nudge selection by 10 px",
        &[&BigLeft, &BigUp, &BigRight, &BigDown],
        false,
    ),
    row(LAYERS, "Split at playhead", &[&SplitLayer], true),
    row(
        LAYERS,
        "Trim start / end to playhead",
        &[&TrimLayerStart, &TrimLayerEnd],
        false,
    ),
    row(LAYERS, "Ripple delete", &[&RippleDelete], false),
    row(LAYERS, "Show / hide layer", &[&ToggleHidden], false),
    row(
        LAYERS,
        "Bring forward / send backward",
        &[&BringForward, &SendBackward],
        false,
    ),
    row(
        LAYERS,
        "Bring to front / send to back",
        &[&BringToFront, &SendToBack],
        false,
    ),
    row(LAYERS, "Focus selected layer", &[&ToggleFocus], false),
    row(LAYERS, "Use as mask / release mask", &[&UseAsMask], false),
    info(
        LAYERS,
        "Move without snapping (hold while dragging)",
        &["⌘"],
    ),
    info(LAYERS, "Measure distances (hover on canvas)", &["⌥"]),
    row(PLAYBACK, "Play / pause", &[&TogglePlay], true),
    row(PLAYBACK, "Play from the start", &[&RestartPlay], true),
    row(
        PLAYBACK,
        "Go to start / end",
        &[&GoToStart, &GoToEnd],
        false,
    ),
    row(
        PLAYBACK,
        "Step frame by frame (in timeline)",
        &[&StepBack, &StepForward],
        true,
    ),
    row(
        PLAYBACK,
        "Step 10 frames (in timeline)",
        &[&BigLeft, &BigRight],
        false,
    ),
    row(PLAYBACK, "Add / remove marker", &[&ToggleMarker], false),
    row(
        PLAYBACK,
        "Previous / next marker",
        &[&PrevMarker, &NextMarker],
        false,
    ),
    row(PLAYBACK, "Snapping", &[&ToggleSnapping], false),
    row(
        PLAYBACK,
        "Scrubbing (the frame follows the pointer)",
        &[&ToggleScrubbing],
        false,
    ),
    row(PLAYBACK, "Zoom timeline to fit", &[&ZoomToFit], false),
    info(PLAYBACK, "Zoom timeline (or pinch)", &["⌘", "scroll"]),
    row(
        GENERAL,
        "Zoom canvas in / out (or pinch, ⌘ + scroll)",
        &[&CanvasZoomIn, &CanvasZoomOut],
        true,
    ),
    row(
        GENERAL,
        "Zoom canvas to fit / actual size",
        &[&CanvasZoomFit, &CanvasZoomActual],
        true,
    ),
    row(
        GENERAL,
        "Zoom canvas to selection",
        &[&CanvasZoomSelection],
        false,
    ),
    // Held: `capture_key_down` in ui.rs, not a binding (it acts while the key is down).
    info(
        GENERAL,
        "Preview without selection or guides (hold)",
        &["V"],
    ),
    info(FIELDS, "Change value (⇧ ×10, ⌥ ×0.1)", &["↑", "↓"]),
    info(FIELDS, "Next / previous field", &["⇥", "⇧", "⇥"]),
    info(FIELDS, "Apply / cancel", &["↵", "Esc"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn on_sheet(c: &Command) -> bool {
        SHEET.iter().any(|r| match r.keys {
            SheetKeys::Commands(actions) => actions.iter().any(|a| c.is(*a)),
            SheetKeys::Info(_) => false,
        })
    }

    #[test]
    fn every_command_with_keys_is_on_the_shortcuts_sheet() {
        for c in COMMANDS.iter().filter(|c| !c.spec.keys.is_empty()) {
            assert!(on_sheet(c), "{} has keys but no row in SHEET", c.spec.title);
        }
    }

    #[test]
    fn every_command_on_the_shortcuts_sheet_has_keys() {
        for r in SHEET {
            if let SheetKeys::Commands(actions) = r.keys {
                for a in actions {
                    assert!(
                        command_of(*a).is_some_and(|c| !c.spec.keys.is_empty()),
                        "{}: {} has no keys",
                        r.label,
                        a.name()
                    );
                }
            }
        }
    }

    #[test]
    fn a_menu_command_whose_key_has_no_cmd_is_a_twin_that_runs_it() {
        let menu_action = |action: &dyn Action| command_of(action).unwrap().menu_action();
        for twin in [
            &TogglePlay as &dyn Action,
            &DeleteLayer,
            &ZoomToFit,
            &TrimLayerStart,
        ] {
            let item = menu_action(twin);
            assert!(item.as_any().is::<FromMenu>(), "{}", twin.name());
            assert!(command_of(&*item).is_some_and(|c| c.is(twin)));
        }
        for own in [
            &Undo as &dyn Action,
            &UseAsMask,
            &CanvasZoomIn,
            &ShowInspector,
        ] {
            assert!(
                !menu_action(own).as_any().is::<FromMenu>(),
                "{}",
                own.name()
            );
        }
        // Every item of the menu bar runs a command.
        for (_, _, c) in in_menus() {
            assert!(command_of(&*c.menu_action()).is_some(), "{}", c.spec.title);
        }
    }

    #[test]
    fn the_start_window_binds_the_keys_of_the_commands_it_runs() {
        let home = key_bindings(|k| k == Keys::Home);
        for action in [
            &TogglePlay as &dyn Action,
            &RestartPlay,
            &ToggleScrubbing,
            &Undo,
            &Redo,
        ] {
            assert!(
                home.iter().any(|b| b.action().partial_eq(action)),
                "{} has no key in the start window",
                action.name()
            );
        }
        // ⌘K works anywhere already: no binding of its own there.
        assert!(!home.iter().any(|b| b.action().partial_eq(&CommandPalette)));
        // The editor's other commands are not the start window's.
        assert!(!home.iter().any(|b| b.action().partial_eq(&DeleteLayer)));
    }

    #[gpui_kit::test]
    fn key_text_is_read_from_the_keymap(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.bind_keys(key_bindings(|_| true));
            assert_eq!(key_text(&Redo, cx), "⇧⌘Z");
            assert_eq!(key_text(&DeleteLayer, cx), "⌫");
            assert_eq!(key_text(&Deselect, cx), "Esc");
            assert_eq!(key_text(&TogglePlay, cx), "Space");
            assert_eq!(key_text(&About, cx), "");
            // A menu twin shows the keys of the command it stands for.
            assert_eq!(key_text(&FromMenu(ZoomToFit.name()), cx), "⇧Z");
            let caps = |label: &str| {
                SHEET
                    .iter()
                    .find(|r| r.label == label)
                    .map(|r| r.caps(cx).join(" "))
            };
            assert_eq!(caps("Line / arrow / pen").as_deref(), Some("L ⇧ L P"));
            assert_eq!(
                caps("Bring forward / send backward").as_deref(),
                Some("⌘ ↑ ↓")
            );
            assert_eq!(
                caps("Nudge selection by 10 px").as_deref(),
                Some("⇧ ← ↑ → ↓")
            );
            assert_eq!(caps("Zoom canvas to selection").as_deref(), Some("⌘ 2"));
        });
    }
}
