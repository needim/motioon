//! Editor state: shared session, canvas rendering, selection and drag logic.

use std::cell::{Cell, RefCell};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::presentation::Digits;
use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, Pixels, Point, RenderImage,
    Subscription, Window,
};
use motioon_engine::{Compositor, FrameRenderer, FrameTimings, LayerGeometry, PixelOrder};
use motioon_mcp::HttpHandle;
use motioon_model::path::{self, Unit};
use motioon_model::{
    Command, Easing, Format, FormatId, Layer, LayerId, Project, Session, Time, VarValue, inspect,
};
use serde_json::{Value, json};
use vello::kurbo::{self, Affine};

use crate::assistant::Assistant;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use motioon_model::LockExt;

mod debug;
mod edit;
pub(crate) use edit::Edit;
mod fields;
pub(crate) use fields::key_bindings as field_key_bindings;
mod formats;
mod frame;
mod layer_edit;
mod media;
pub use media::CaptionRequest;
mod mouse;
mod selection;
mod timeline_ops;
mod variables;
pub use variables::param_text;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RightTab {
    Inspector,
    Assistant,
}

/// Default address of the editor's embedded MCP server.
pub const MCP_ADDR: &str = "127.0.0.1:47561";
/// Snap step on the timeline (a 30 fps frame).
pub(crate) const FRAME: f64 = 1.0 / 30.0;

/// `t` seconds on the nearest frame.
pub(crate) fn snap_frame(t: f64) -> f64 {
    (t / FRAME).round() * FRAME
}

/// `t` seconds on the nearest frame, as a time (to the millisecond).
pub(crate) fn frame_time(t: f64) -> Time {
    Time::from_millis((snap_frame(t) * 1000.0).round() as i64)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RenderKey {
    revision: u64,
    /// Open composition (redrawn when entering a precomp).
    comp_hash: u64,
    t: i64,
    selection_hash: u64,
    clean_preview: bool,
    px_milli: i64,
    /// Video frames read behind the scenes while scrubbing: a new one is a new picture.
    media_arrived: u64,
    /// Frames read from proxies (while the time moves): standing still draws the original.
    proxied: bool,
}

/// Field being edited by hand in the Inspector.
pub struct FieldEdit {
    /// Whose field the edit started on (the value is written there even if the selection
    /// changes later).
    pub owner: FieldOwner,
    /// Everything the value is written to (`owner` first): the whole multi-selection for
    /// fields they share (see [`shares_field`]).
    pub targets: Vec<FieldOwner>,
    pub spec: FieldSpec,
    /// Display = value × scale (100 for percentage fields).
    pub scale: f64,
    /// Unit shown next to the field (`%`, `°`, `s`).
    pub suffix: &'static str,
    /// Whether focus has reached the field once (focus loss = save).
    pub had_focus: bool,
    /// Text at open time: if it closes unchanged nothing is written (no needless undo step,
    /// and the linked field is not overwritten with the old value).
    pub original: String,
}

/// Field navigated with Tab in the Inspector: a number field (with its displayed value) or
/// in-place edited text (text content, color opacity; with the edit text and font size).
#[derive(Clone, Debug)]
pub enum TabStop {
    Field(FieldSpec, String),
    Inline(InlineTarget, String, f32),
}

impl TabStop {
    pub fn same(&self, other: &TabStop) -> bool {
        match (self, other) {
            (TabStop::Field(a, _), TabStop::Field(b, _)) => {
                a.path == b.path && a.component == b.component
            }
            (TabStop::Inline(a, ..), TabStop::Inline(b, ..)) => a == b,
            _ => false,
        }
    }
}

/// Field to focus at the start of the next draw (focus needs a window; event
/// handlers have none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PendingFocus {
    Editor,
    Field,
    Inline,
}

/// Definition of a numeric Inspector field (dragged from the label, typed into the field).
#[derive(Clone, Debug)]
pub struct FieldSpec {
    pub path: &'static str,
    /// Which component, for `[x, y]` properties.
    pub component: Option<usize>,
    /// Value change per mouse pixel.
    pub step: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// If the value is a time (start): not a keyframe, written directly.
    pub is_time: bool,
    pub label: &'static str,
    /// What the number is in: how it is shown and typed (a fraction as a percentage) and the
    /// mark after a mixed value. The model's ([`path::info`]).
    pub unit: Unit,
    /// How many decimals the value is shown with; the unit's own unless the field says.
    pub digits: Digits,
    /// A field of the open composition (shown while nothing is selected), not of a layer.
    pub composition: bool,
}

impl FieldSpec {
    /// A field of `path` in the model's unit for it.
    pub fn new(
        path: &'static str,
        component: Option<usize>,
        step: f64,
        label: &'static str,
    ) -> Self {
        FieldSpec {
            path,
            component,
            step,
            min: None,
            max: None,
            is_time: false,
            label,
            unit: path::info(path).unit,
            digits: Digits::of(path::info(path).unit),
            composition: false,
        }
    }

    /// A field of the open composition: `path` is one [`Editor::comp_field`] knows.
    pub fn of_composition(path: &'static str, step: f64, label: &'static str) -> Self {
        FieldSpec {
            composition: true,
            ..FieldSpec::new(path, None, step, label)
        }
    }

    /// The icon or letter the Inspector shows for the field, by what it edits.
    pub fn glyph(&self) -> Option<crate::presentation::Glyph> {
        crate::presentation::field_glyph(self.path, self.component)
    }

    /// The same field with its value shown to `digits`.
    pub fn digits(self, digits: Digits) -> Self {
        FieldSpec { digits, ..self }
    }

    /// The unit the value is in: a time is in seconds.
    fn shown_unit(&self) -> Unit {
        if self.is_time {
            Unit::Seconds
        } else {
            self.unit
        }
    }

    /// `v` as the field shows it, in its unit ("40%", "12.5°", "1.2s").
    pub fn show(&self, v: f64) -> String {
        crate::presentation::show(self.shown_unit(), v, self.digits)
    }

    /// How the value is typed: the scale of the number in the field, and the unit after it.
    pub fn typed_as(&self) -> (f64, &'static str) {
        let unit = self.shown_unit();
        let scale = if unit == Unit::Percent { 100.0 } else { 1.0 };
        (scale, crate::presentation::unit_mark(unit).trim_start())
    }

    /// The mark a mixed value keeps ("Mixed%"): a percentage's or an angle's.
    pub fn mixed_mark(&self) -> &'static str {
        match self.unit {
            Unit::Percent => "%",
            Unit::Degrees => "°",
            _ => "",
        }
    }
}

/// What a number field shows: its value, written in the field's unit, or words in its place
/// ("Auto", a mixed value).
#[derive(Clone, Debug)]
pub enum Shown {
    Value(f64),
    Text(String),
}

impl From<f64> for Shown {
    fn from(v: f64) -> Self {
        Shown::Value(v)
    }
}

impl Shown {
    /// The text in the field.
    pub fn text(self, spec: &FieldSpec) -> String {
        match self {
            Shown::Value(v) => spec.show(v),
            Shown::Text(text) => text,
        }
    }
}

/// Variable type that can be bound to a field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VarKind {
    Text,
    Color,
    /// Binding number fields is not in the UI (possible via MCP); used for the icon of
    /// number variables in the picker.
    Number,
}

/// Open variable picker: for which field of which layer.
#[derive(Clone, Debug, PartialEq)]
pub struct VarPicker {
    pub layer: LayerId,
    pub path: String,
    pub kind: VarKind,
}

/// Value being edited in place in the project panel.
#[derive(Clone, Debug, PartialEq)]
pub enum InlineTarget {
    /// The variable's value (text, number or color depending on its type).
    Var(String),
    /// The variable's display name.
    VarName(String),
    BrandColor(String),
    BrandColorName(String),
    FontFamily(String),
    FontWeight(String),
    /// A brand font's type size (px at a 1080 px shorter side; empty for none).
    FontSize(String),
    /// Content of a text layer.
    LayerText(LayerId),
    /// One line of a captions layer as it is shown (a page of words, or a cue).
    CaptionLine(LayerId, usize),
    /// The text a styled part matches (`spans.<index>.match`).
    SpanMatch(LayerId, usize),
    /// The parameters of a saved script, as JSON: writing them runs the script again.
    ScriptParams(String),
    /// One parameter of a saved script (script id, parameter name).
    ScriptParam(String, String),
    /// The hex of the color the picker is open on.
    Color(crate::color_picker::ColorRef),
    /// A website address: its colors and fonts are read into the brand kit.
    BrandSite,
    /// Opacity of a color (percent).
    ColorAlpha(crate::color_picker::ColorRef),
}

/// Part of an effect range being dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RangeEdge {
    Move,
    Start,
    End,
}

/// A selected keyframe: layer, property path and layer-local time.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyRef {
    pub layer: LayerId,
    pub path: String,
    pub t: Time,
}

/// Transition between two keyframes: keyframe `index` of the `path` property and the next one.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub layer: LayerId,
    pub path: String,
    pub index: usize,
}

/// Layout of the easing curve area: on-screen position of the [0,1]² square (with the y-axis scale) and the area itself.
#[derive(Clone, Copy, Debug)]
pub struct EasePlot {
    pub square: Bounds<Pixels>,
    pub area: Bounds<Pixels>,
}

/// The two curve handles of a transition in the value graph, and the pixels per unit of the
/// curve (across, up).
pub type CurveHandles = ([Point<Pixels>; 2], (f64, f64));

/// Layout of the value graph in the easing editor (for dragging its keyframes).
#[derive(Clone)]
pub struct ValuePlot {
    /// Value and seconds per pixel.
    pub per_px: (f64, f64),
    /// Where the first keyframe's time is drawn, and that time (layer-local seconds).
    pub left: (Pixels, f64),
    /// Keyframe dots: (keyframe index, number of the value, position).
    pub points: Vec<(usize, usize, Point<Pixels>)>,
    /// The selected transition's two curve handles (when its easing is a curve), with the
    /// pixels per unit of the curve, across and up.
    pub tangents: Option<CurveHandles>,
}

/// A part of a text layer selected on the canvas (double click, then drag), for styling it.
#[derive(Clone, Debug, PartialEq)]
pub struct TextPick {
    pub layer: LayerId,
    /// Byte offsets in the layer's text: where the selection started and where it is now.
    pub anchor: usize,
    pub head: usize,
    /// The mouse button is still down.
    pub dragging: bool,
    /// The layer's text box is open for this selection: typing replaces the selection, and
    /// the box's selection and this one are kept the same (see `Editor::sync_text_pick`).
    pub typing: bool,
    /// The canvas changed the selection: it goes to the text box (otherwise the box's
    /// selection, changed by typing or the arrow keys, comes here).
    pub from_canvas: bool,
    /// A press on the canvas took the keyboard focus: give it back to the text box.
    pub refocus: bool,
}

impl TextPick {
    pub fn range(&self) -> std::ops::Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

/// Info about the selected transition (for the easing editor in the Inspector).
pub struct SegmentInfo {
    pub ease: Easing,
    pub from: Time,
    pub to: Time,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Left,
    Right,
    Timeline,
}

/// Tabs in the left panel (the icon strip is always visible).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LeftTab {
    /// The project's own definitions: brand colors and fonts, variables, scripts, shaders.
    Project,
    /// Image, video and audio assets in the project.
    Media,
    /// Text and shapes.
    Elements,
    /// The composition's background: its fill, ready-made colors and gradients, a picture.
    Background,
    /// Sound effects library.
    Sfx,
    /// Captions from speech: source, language, looks.
    Captions,
    /// The storyboard: the story scene by scene, and where each scene is on the timeline.
    Storyboard,
}

impl LeftTab {
    /// In the order of the work: what goes in, what is added to it, then the story and the
    /// project's own definitions.
    pub const ALL: [LeftTab; 7] = [
        LeftTab::Media,
        LeftTab::Elements,
        LeftTab::Background,
        LeftTab::Sfx,
        LeftTab::Captions,
        LeftTab::Storyboard,
        LeftTab::Project,
    ];

    pub fn icon(self) -> &'static str {
        match self {
            LeftTab::Project => "braces",
            LeftTab::Media => "image",
            LeftTab::Elements => "shapes",
            LeftTab::Background => "background",
            LeftTab::Sfx => "sfx",
            LeftTab::Captions => "captions",
            LeftTab::Storyboard => "film",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LeftTab::Project => "Project",
            LeftTab::Media => "Media",
            LeftTab::Elements => "Elements",
            LeftTab::Background => "Background",
            LeftTab::Sfx => "Sound effects",
            LeftTab::Captions => "Captions",
            LeftTab::Storyboard => "Storyboard",
        }
    }
}

/// Panel sizes: the user's last setting (stored in the application support folder).
#[derive(Clone, Copy)]
pub struct PaneSizes {
    pub left: f32,
    pub right: f32,
    pub timeline: f32,
}

impl PaneSizes {
    pub const DEFAULT: PaneSizes = PaneSizes {
        left: 280.0,
        right: 348.0,
        timeline: 250.0,
    };
    pub const LEFT_MIN: f32 = 220.0;
    pub const RIGHT_MIN: f32 = 320.0;
    pub const TIMELINE_MIN: f32 = 120.0;

    /// The project's saved panel sizes; otherwise the global preferences.
    pub fn load_for(project: &std::path::Path) -> Self {
        let global = Self::load();
        if crate::debug_control::launch().panes.is_some() {
            return global;
        }
        let state = crate::editor_state::read(project);
        let Some(p) = state.get("panes") else {
            return global;
        };
        let get = |k: &str, d: f32| p.get(k).and_then(Value::as_f64).map_or(d, |x| x as f32);
        PaneSizes {
            left: get("left", global.left).max(Self::LEFT_MIN),
            right: get("right", global.right).max(Self::RIGHT_MIN),
            timeline: get("timeline", global.timeline).max(Self::TIMELINE_MIN),
        }
    }

    pub fn load() -> Self {
        if let Some((right, timeline)) = crate::debug_control::launch().panes {
            return PaneSizes {
                left: Self::DEFAULT.left,
                right,
                timeline,
            };
        }
        use crate::prefs::{LEFT_PANEL, RIGHT_PANEL, TIMELINE, get};
        PaneSizes {
            left: get(LEFT_PANEL).max(Self::LEFT_MIN),
            right: get(RIGHT_PANEL).max(Self::RIGHT_MIN),
            timeline: get(TIMELINE).max(Self::TIMELINE_MIN),
        }
    }

    fn save(&self) {
        crate::prefs::set(crate::prefs::LEFT_PANEL, &self.left);
        crate::prefs::set(crate::prefs::RIGHT_PANEL, &self.right);
        crate::prefs::set(crate::prefs::TIMELINE, &self.timeline);
    }
}

/// Whether a click is on a dropdown menu's trigger (to skip closing on an outside
/// click: the trigger's own click toggles it).
pub fn on_trigger(cell: &Cell<Option<Bounds<Pixels>>>, pos: Point<Pixels>) -> bool {
    cell.get().is_some_and(|b| b.contains(&pos))
}

/// Whether hover scrubbing is on: the project's record, otherwise the last choice made in
/// any project (`prefs::SCRUBBING`), otherwise on. A driven editor (tests) reads only the
/// project and starts with it off.
fn load_scrubbing(project: &std::path::Path) -> bool {
    if let Some(on) = crate::editor_state::read(project)
        .get("scrubbing")
        .and_then(Value::as_bool)
    {
        return on;
    }
    scrubbing_choice()
}

/// The last choice of hover scrubbing made anywhere, otherwise on: the start window's
/// players follow it. A driven editor (tests) starts with it off.
pub(crate) fn scrubbing_choice() -> bool {
    crate::prefs::get(crate::prefs::SCRUBBING)
}

pub(crate) fn save_scrubbing(project: &std::path::Path, on: bool) {
    crate::editor_state::write(project, "scrubbing", json!(on));
    crate::prefs::set(crate::prefs::SCRUBBING, &on);
}

/// A layer moved by a canvas drag.
pub struct MoveMember {
    layer: LayerId,
    start_pos: (f64, f64),
    /// Composition → parent content coordinates (without translation).
    to_parent: Affine,
    base: Value,
    local: Time,
}

/// Where files dragged over the window would land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropZone {
    /// Over the window but outside the areas below (dropping still adds them to the canvas).
    Window,
    Canvas,
    Timeline,
    Media,
    /// The Assistant's chat: images are attached to the message being written.
    Chat,
}

/// A part of the selection frame that can be dragged. Corners and edges are numbered
/// clockwise from the top left corner and the top edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// On a corner: scale in proportion.
    Corner(usize),
    /// On an edge: scale across it.
    Edge(usize),
    /// Just outside a corner: rotate.
    Rotate(usize),
}

pub enum Drag {
    /// Moving the selected layers on the canvas (`layer` was pressed; `members` are the moved
    /// top-level layers). The selection's bounds snap to `targets` (the other layers' bounds)
    /// and the composition.
    Move {
        layer: LayerId,
        members: Vec<MoveMember>,
        start_mouse: kurbo::Point,
        start_bounds: Option<kurbo::Rect>,
        targets: Vec<kurbo::Rect>,
        pending: Vec<Command>,
    },
    /// Scaling with a handle of the selection frame: a corner scales both ways in
    /// proportion, an edge only across itself.
    Scale {
        layer: LayerId,
        anchor: Point<Pixels>,
        start_dist: f64,
        start_scale: (f64, f64),
        /// An edge: the direction across it on screen (a unit vector), how far along it the
        /// pointer was from the anchor at the start, and whether that is the layer's x.
        axis: Option<((f64, f64), f64, bool)>,
        base: Value,
        local: Time,
        pending: Option<Command>,
    },
    /// Turning the layer around its anchor, from just outside a corner. ⇧ snaps to 15°.
    Rotate {
        layer: LayerId,
        anchor: Point<Pixels>,
        /// Direction from the anchor to the pointer at the start, in degrees.
        start_angle: f64,
        start_rotation: f64,
        base: Value,
        local: Time,
        pending: Option<Command>,
    },
    /// Dragging the playhead on the timeline.
    Scrub,
    /// Pressing or dragging the zoom slider in the playback bar (`moved`: it has changed
    /// the zoom since the press).
    Zoom { moved: bool },
    /// Selection rectangle on the timeline's track area (see `timeline_nav`). Becomes a
    /// rectangle once dragged a few pixels; a click moves the playhead.
    Marquee {
        origin: Point<Pixels>,
        current: Point<Pixels>,
        /// ⇧: add to the selection.
        add: bool,
        moved: bool,
    },
    /// Reordering a layer on the timeline by grabbing its name. Does not start until it
    /// is dragged a few pixels (a click stays a selection).
    Reorder {
        layer: LayerId,
        start_y: Pixels,
        active: bool,
        /// Drop position: in front of this layer (`true`) or behind it.
        target: Option<(LayerId, bool)>,
    },
    /// The square, the hue track or the opacity track in the color picker.
    Color {
        area: crate::color_picker::PickArea,
        pending: Option<Vec<Command>>,
    },
    /// Changing a color field's opacity percentage by dragging horizontally. If released
    /// without moving, switches to typing.
    ColorAlpha {
        target: crate::color_picker::ColorRef,
        start_x: Pixels,
        base: f32,
        moved: bool,
        pending: Option<Vec<Command>>,
    },
    /// Trimming / extending a layer from its edge on the timeline.
    LayerEdge {
        layer: LayerId,
        /// `Start` is the left edge (start), `End` the right edge (end).
        edge: RangeEdge,
        start_x: Pixels,
        /// Time of the edge when it was pressed (composition seconds).
        orig: f64,
        /// The project at drag start: computed from here because the preview changes the document.
        project: Box<Project>,
        pending: Option<Vec<Command>>,
    },
    /// Dragging the composition's end on the ruler: how long the composition is.
    CompEnd {
        start_x: Pixels,
        /// The duration when it was pressed (seconds).
        orig: f64,
        pending: Option<Command>,
    },
    /// Dragging a marker on the ruler. Does not move until dragged a few pixels (a click
    /// takes the playhead to the marker).
    Marker {
        index: usize,
        start_x: Pixels,
        orig: f64,
        moved: bool,
        pending: Option<Command>,
    },
    /// Shifting the start of a layer (and other selected layers along with it) on the timeline.
    LayerTime {
        start_x: Pixels,
        /// Shifted layers: id, start at drag start and (if any) duration.
        layers: Vec<(LayerId, Time, Option<Time>)>,
        pending: Option<Vec<Command>>,
    },
    /// Panel resizing (right panel width or timeline height).
    Resize {
        pane: Pane,
        /// Mouse position (x or y) at press time and the panel's size.
        start: f32,
        orig: f32,
    },
    /// Moving an effect's active range on the timeline or trimming it from its edge.
    EffectRange {
        layer: LayerId,
        index: usize,
        edge: RangeEdge,
        start_x: Pixels,
        /// Range at drag start (layer-local seconds) and the layer's duration.
        orig: (f64, f64),
        len: f64,
        layer_start: f64,
        base: Value,
        pending: Option<Command>,
    },
    /// Dragging a fade handle of a sound on the timeline: how long it fades in or out.
    Fade {
        layer: LayerId,
        /// The fade out (the handle near the end); otherwise the fade in.
        out: bool,
        start_x: Pixels,
        /// The fade when it was pressed, and the room it has (the sound's length less the
        /// other fade), in seconds.
        orig: f64,
        room: f64,
        pending: Option<Command>,
    },
    /// Shifting selected keyframes on the timeline.
    Keys {
        start_x: Pixels,
        /// Composition time of the pressed keyframe (snapping is relative to this point).
        anchor: f64,
        /// Each property's state at drag start and the shifted times.
        groups: Vec<(LayerId, String, Value, Vec<Time>)>,
        /// Largest possible backward shift (no keyframe goes below 0).
        min_dt: f64,
        dt: Time,
        pending: Option<Vec<Command>>,
    },
    /// Dragging a bezier handle (0: first, 1: second) in the easing editor.
    EaseHandle {
        handle: usize,
        start: [f64; 4],
        start_mouse: Point<Pixels>,
        /// Dragged in the value graph instead of the curve area: pixels per unit of the
        /// curve, across and up (negative when the value falls over the transition).
        unit: Option<(f64, f64)>,
        pending: Option<Command>,
    },
    /// Dragging a keyframe in the value graph of the easing editor: up and down changes the
    /// value, sideways the time (between its neighbours).
    ValuePoint {
        key: usize,
        /// The numbers of the value that move, with their values at the start: one of them
        /// (x of a position), or all that sit on the same dot (x and y of a uniform scale).
        components: Vec<(usize, f64)>,
        start_mouse: Point<Pixels>,
        start_time: f64,
        /// The property when the drag started.
        property: Value,
        /// Value and seconds per pixel, fixed for the drag.
        per_px: (f64, f64),
        pending: Option<Command>,
    },
    /// Adjusting bounce by dragging the spring curve's peak vertically.
    EaseBounce {
        start_y: Pixels,
        start: f64,
        pending: Option<Command>,
    },
    /// Dragging a numeric field in the Inspector (its label, like Figma; or a slider).
    Field {
        spec: FieldSpec,
        /// Mouse x at the last move: the change is accumulated move by move, so ⇧ (×10) and
        /// ⌥ (×0.1) can be pressed or released mid-drag without a jump.
        start_x: Pixels,
        /// Change so far (value units), added to each target's own start value.
        delta: f64,
        /// The layers written (several for a field a multi-selection shares).
        targets: Vec<FieldTarget>,
        /// A slider's drag: the value comes from the slider (`slide_field`), not from the
        /// mouse moves. Otherwise drag amount × step.
        slider: bool,
        pending: Option<Vec<Command>>,
    },
}

/// The Inspector's Duration field: the open composition's length in seconds.
pub const COMP_DURATION: &str = "comp.duration";

/// Whose number an Inspector field edits: a layer's, or the open composition's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldOwner {
    Layer(LayerId),
    Composition,
}

/// What a numeric field is written to, as it was when the drag started.
#[derive(Clone)]
pub struct FieldTarget {
    pub owner: FieldOwner,
    /// The property's stored value (static or keyframes).
    base: Value,
    /// The field's number at the playhead.
    value: f64,
    local: Time,
    /// If locked, the other component / this component (fixed at start).
    ratio: Option<f64>,
}

/// Fields a multi-selection edits together: the Inspector shows the shared value (or Mixed)
/// and a change is written to every selected layer that has the field.
const SHARED_FIELDS: [&str; 5] = [
    "start",
    "transform.position",
    "transform.scale",
    "transform.rotation",
    "opacity",
];

/// Text shown in a number field whose value differs across the selected layers.
pub const MIXED: &str = "Mixed";

/// Whether a multi-selection edits this field on `layer` together with the others.
pub fn shares_field(layer: &Layer, path: &str) -> bool {
    SHARED_FIELDS.contains(&path) && (path == "start" || layer.is_drawn())
}

/// A number field's value on `layer` at layer-local time `local` (the start for time fields,
/// one component of `[x, y]` properties).
impl FieldTarget {
    /// What layer `id` of `project` has for `spec` at `local`, with no aspect lock: the
    /// Inspector's target, read without an editor.
    #[cfg(test)]
    pub(crate) fn read(
        project: &Project,
        id: &LayerId,
        spec: &FieldSpec,
        local: Time,
    ) -> Option<Self> {
        let (comp, i) = project.find_layer(id)?;
        let layer = &comp.layers[i];
        Some(FieldTarget {
            owner: FieldOwner::Layer(id.clone()),
            base: inspect::layer_value(layer, spec.path)?,
            value: field_number(layer, spec, local)?,
            local,
            ratio: None,
        })
    }
}

pub fn field_number(layer: &Layer, spec: &FieldSpec, local: Time) -> Option<f64> {
    if spec.is_time {
        // A time of the layer itself: where it starts, or how long it lasts (none when it
        // runs to its composition's end).
        return match spec.path {
            "duration" => layer.duration.map(|d| d.as_secs_f64()),
            _ => Some(layer.start.as_secs_f64()),
        };
    }
    match path::info(spec.path).unit {
        Unit::Ms => {
            let t: Time = serde_json::from_value(inspect::layer_value(layer, spec.path)?).ok()?;
            return Some(t.as_secs_f64() * 1000.0);
        }
        Unit::Seconds => {
            let t: Time = serde_json::from_value(inspect::layer_value(layer, spec.path)?).ok()?;
            return Some(t.as_secs_f64());
        }
        _ => {}
    }
    match inspect::sample_layer_property(layer, spec.path, local) {
        Ok(Value::Number(n)) => n.as_f64(),
        Ok(Value::Array(a)) => Some(
            spec.component
                .and_then(|c| a.get(c))
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
        ),
        _ => None,
    }
}

/// Speed of a label drag: ⇧ ×10, ⌥ ×0.1 (like Figma).
pub fn scrub_factor(mods: gpui::Modifiers) -> f64 {
    if mods.shift {
        10.0
    } else if mods.alt {
        0.1
    } else {
        1.0
    }
}

/// What one frame of the editor costs, in milliseconds, smoothed over the last frames.
/// Measured only while frames follow each other (playing, dragging): an idle editor draws
/// now and then, and those frames say nothing about the rate it can keep.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameCost {
    /// Resolving the layers and building the scene (CPU).
    pub scene: f64,
    /// Rendering the scene and its effects, until the GPU is done.
    pub gpu: f64,
    /// Reading the pixels back.
    pub read: f64,
    /// Handing the pixels to the window as an image.
    pub copy: f64,
    /// Building the interface and laying it out.
    pub ui: f64,
    /// Painting the interface (the canvas image is uploaded here).
    pub paint: f64,
    /// The rest of the time between two frames: the window's own drawing, and waiting for
    /// the display when the frame was ready early.
    pub rest: f64,
}

impl FrameCost {
    /// One more measurement of a stage (milliseconds) into its smoothed value.
    pub(crate) fn add(slot: &mut f64, ms: f64) {
        *slot = if *slot == 0.0 {
            ms
        } else {
            *slot * 0.9 + ms * 0.1
        };
    }
}

/// The moments of the frame being drawn that `FrameCost` is worked out from.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameMarks {
    /// When drawing the frame started.
    pub start: Option<Instant>,
    /// How long producing the canvas picture took (it has its own stages).
    pub produce: Duration,
    /// When the first and the last element of the interface were painted.
    pub first_paint: Option<Instant>,
    pub last_paint: Option<Instant>,
}

/// A blend mode tried out from a Blend menu: the layer, the paint (fill or stroke, by
/// index) or the whole layer (None), and the mode.
pub type BlendPreview = (
    LayerId,
    Option<(crate::shape_ui::PaintList, usize)>,
    motioon_model::BlendMode,
);

pub struct Editor {
    pub session: Arc<Mutex<Session>>,
    /// Last seen state of the session (base document, describes the main format).
    pub base: Project,
    /// The brand kit `base` inherits from its workspace (its design system), seen with it:
    /// what `for_format`, `effective_brand` and `lookup_var` take with `base`.
    pub inherited: motioon_model::Brand,
    /// View with the selected format's overrides applied (the UI reads this).
    pub project: Project,
    /// Selected format (first format = main format).
    pub format_id: FormatId,
    /// Show the safe area on the canvas.
    pub show_safe: bool,
    /// Platform UI on the canvas (third state of the Off → Safe area → Platform UI button).
    pub reel_ui: bool,
    /// On-screen position of the canvas area (the container the image is drawn in).
    pub canvas_area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// On-screen position of the open left panel (a file drop there goes to Media).
    pub left_panel_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where the right panel (Inspector / Assistant) is in the window.
    pub right_panel_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Left panel: whether it is open and which tab.
    pub left_open: bool,
    pub left_tab: LeftTab,
    /// The part of the selection frame under the pointer (decides the cursor).
    pub canvas_handle: Option<Handle>,
    selection_outline_until: Option<(LayerId, Instant)>,
    /// Smart guides shown while moving layers on the canvas (composition coordinates).
    pub canvas_guides: Vec<crate::canvas_guides::Guide>,
    /// Last known modifier keys and pointer position in the window (⌘ turns off canvas
    /// snapping while moving; ⌥ measures distances).
    pub mods: gpui::Modifiers,
    pub pointer: Option<Point<Pixels>>,
    /// Files are being dragged over the window: where they would land.
    pub file_drag: Option<DropZone>,
    pub(crate) revision: u64,
    /// The document or its workspace changed on disk and could not be read again (see
    /// `Session::load_error`).
    pub load_error: Option<String>,
    /// The last save failed: the file on disk is behind the document (see `Session::save_error`).
    pub save_error: Option<String>,
    last_refresh: Instant,

    // Order matters: the server must be stopped before the runtime.
    pub mcp: Option<HttpHandle>,
    pub mcp_error: Option<String>,
    _runtime: Option<tokio::runtime::Runtime>,

    renderer: Option<FrameRenderer>,
    pub(crate) compositor: Compositor,
    bgra: Vec<u8>,
    pub image: Option<Arc<RenderImage>>,
    /// The preview's pixel size: the format's, or more when the canvas is zoomed past 1:1.
    pub render_size: (u32, u32),
    pub timings: FrameTimings,
    /// What a frame costs while frames follow each other, stage by stage.
    pub cost: FrameCost,
    /// The frame being drawn, timed as it goes (the paint closures write into it).
    pub(crate) frame_marks: std::rc::Rc<std::cell::Cell<FrameMarks>>,
    /// The performance badge in the toolbar.
    pub stats: crate::ui::PerfBadge,
    pub render_error: Option<String>,
    rendered: Option<RenderKey>,

    pub playing: bool,
    pub t: f64,
    last_tick: Option<Instant>,
    pub fps: f64,
    /// Audio preview (`None` if there is no device); while playing, it is the clock.
    pub(crate) player: Option<crate::player::Player>,
    /// Revision/format the audio mix was prepared for.
    audio_key: Option<(u64, String, String)>,
    /// Time taken from the audio clock on the last frame (differs if the user jumped elsewhere).
    clock_t: Option<f64>,
    pub bundle: Option<PathBuf>,
    /// Path of the opened project (bundle or project.json): for project-specific editor state.
    pub project_path: PathBuf,
    /// What was last written to the project's editor state (window, selection, precomps).
    pub(crate) written: crate::editor_state::Written,
    pub waveforms: crate::player::Waveforms,
    /// Image and video thumbnails on the timeline.
    pub thumbs: crate::thumbs::Thumbs,
    /// Frames of the storyboard's scenes for their cards (`scene_stills`).
    pub(crate) scene_stills: crate::scene_stills::SceneStills,
    /// Project font files already given to the UI's text system (so a brand font's name is shown
    /// in its own face).
    ui_fonts: std::collections::HashSet<PathBuf>,
    /// The font controls of a text layer (family list, weight menu).
    pub fonts: crate::font_ui::FontPicker,
    /// When the system settings (accent, contrast, motion) were last read.
    pub system_checked: Instant,
    /// Running background analysis (captions, rhythm, framing, subject segmentation).
    pub job: Option<Job>,
    /// What failed to draw on the last frame (layer, path, error): expressions, and custom
    /// shaders that do not compile.
    pub render_errors: Vec<(LayerId, String, String)>,

    pub selection: Option<LayerId>,
    /// Selected layers other than the primary one (`selection`, shown by the Inspector) in a
    /// multi-selection. Cleared if `selection` changes some other way (like a click on the
    /// canvas): the primary it was built for is in `multi_anchor`.
    pub multi: Vec<LayerId>,
    multi_anchor: Option<LayerId>,
    pub geometry: Vec<LayerGeometry>,
    /// The layer outlined on the canvas in the last frame (the selection, or the layer a menu
    /// points at), drawn above the picture by `canvas_selection_overlay`.
    pub outlined: Option<LayerGeometry>,
    /// Rectangle where the canvas is drawn in the window (logical pixels).
    pub canvas_fit: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The canvas view (see `canvas_view.rs`): zoom, pan and the zoom menu.
    pub canvas_view: crate::canvas_view::CanvasView,
    /// The canvas area's safe-area and pick menus.
    pub canvas_chrome: crate::ui::canvas::CanvasChrome,
    pub clean_preview: bool,
    /// The easing editor in the Inspector.
    pub ease: crate::easing_ui::EaseEditor,
    /// Track area on the timeline (logical pixels).
    pub track_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The whole timeline (the playhead layer is positioned relative to it).
    pub timeline_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The format tabs above the canvas and their menu.
    pub format_bar: formats::FormatBar,
    /// Whether the MCP menu is open.
    pub mcp_menu: bool,
    /// The layout check of the document, as an agent's `check_layout` finds it.
    pub layout: crate::layout_ui::LayoutState,
    /// Export dialog, its settings and the running export.
    pub export: crate::export_ui::ExportUi,
    /// Whether the add-variable menu in the Definitions panel is open.
    pub var_add_menu: bool,
    /// The color picker (for a color field in the Inspector, a script's color parameter or
    /// the text selected on the canvas).
    pub picker: crate::color_picker::ColorPickerUi,
    /// Smooth wheel scrolling over the scroll areas, and the nested lists' scroll handles.
    pub smooth: crate::smooth_scroll::SmoothScroll,
    pub inspector_scroll: gpui::ScrollHandle,
    pub left_scroll: gpui::ScrollHandle,
    pub timeline_scroll: gpui::ScrollHandle,
    /// A layer picked on the canvas whose row the timeline scrolls into view when it is next
    /// drawn (a pick in the timeline is already in view).
    pub reveal_in_timeline: Option<LayerId>,
    /// In-place edit to start on the next draw (requested from places without a window).
    pub pending_inline: Option<(InlineTarget, String)>,
    pub inline_edit: Option<InlineTarget>,
    /// The variable picker next to a field.
    pub vars: crate::binding_ui::VarPickerUi,
    /// The markers' edit box and the popover on a flag.
    pub markers: crate::marker_ui::Markers,
    /// Layer in focus mode (others are gray on the canvas and not selectable) and the cached
    /// preview document.
    pub focus_layer: Option<LayerId>,
    /// Open shape menu in the Inspector (paint type, caps, weight profile), and the look
    /// sections' own choices.
    pub shape: crate::shape_ui::ShapeUi,
    /// The Captions tab's choices.
    pub captions_tab: crate::captions_ui::CaptionsTab,
    /// The blend mode hovered in the Blend menu, shown on the canvas only (not in the document).
    /// A blend mode hovered in a Blend menu: the layer, the paint (fill or stroke, by index)
    /// or the whole layer (None), and the mode.
    pub blend_preview: Option<BlendPreview>,
    /// Where popovers open (see `Popups`).
    pub popups: crate::assistant::Popups,
    /// Text selected on the canvas (see [`TextPick`]).
    pub text_pick: Option<TextPick>,
    /// Top center of the text selected on the canvas (composition coordinates): where the
    /// style bar sits.
    pub text_pick_anchor: Option<kurbo::Point>,
    /// The lowest point of that selection (composition coordinates): the color picker
    /// opened from the style bar goes under it, so it does not cover the text.
    pub text_pick_below: Option<kurbo::Point>,
    /// When the canvas text cursor last moved: it blinks from there (and shows while typing).
    pub caret_since: Instant,
    /// Path editing on the canvas, the pen, and a running path drag.
    pub path_edit: Option<crate::path_edit::PathEdit>,
    pub pen: Option<crate::path_edit::Pen>,
    pub path_drag: Option<crate::path_edit::PathDrag>,
    /// Do arrow keys act on the canvas (nudge the selection) or on the timeline (frame step)?
    /// Based on where the last click was.
    pub canvas_keys: bool,
    /// From playback start until the audio clock advances: (start instant, time, audio position).
    play_warmup: Option<(Instant, f64, f64)>,
    /// Variable weight tool and its drag.
    pub width_edit: Option<crate::width_tool::WidthEdit>,
    pub width_drag: Option<crate::width_tool::WidthDrag>,
    pub focus_view: Option<crate::focus_ui::FocusView>,
    /// Entered precomps (outer to inner). If empty, the main composition is open.
    pub comp_path: Vec<crate::precomp_ui::OpenComp>,
    /// Sound effects browser.
    pub sfx: crate::sfx_ui::SfxBrowser,
    pub media_tab: crate::media_ui::MediaTab,
    pub layer_filter: crate::layer_filter::LayerFilter,
    /// The box every value edited in place is typed into (`begin_inline`).
    pub inline_input: crate::kit_field::EditBox,
    /// A script whose color parameter was changed with the color picker: it runs again
    /// once the drag is over.
    pub script_rerun: Cell<Option<String>>,
    /// Saved scripts whose parameters and code are shown in the left panel.
    pub scripts_open: std::collections::HashSet<String>,
    /// The Project tab's "Off brand" list is open.
    pub off_brand_open: bool,
    /// The project's custom effects (`shaders/*.wgsl` in the bundle), by name.
    pub shaders: Vec<ShaderFile>,
    /// Open code windows, by script id or `shader:<name>`.
    pub code_windows: std::collections::HashMap<
        crate::code_window::CodeKey,
        gpui::WindowHandle<crate::root::Root>,
    >,
    inline_had_focus: bool,
    _inline_subscriptions: [gpui::Subscription; 2],
    /// Gives the focus back to the editor when what had it is no longer drawn.
    _focus_lost: gpui::Subscription,
    /// The focus handles of the menus' rows and containers (`crate::focus`).
    pub(crate) focus_items: crate::focus::FocusMap,
    /// Selected transition on the timeline: from keyframe `index` to the next one.
    pub segment: Option<Segment>,
    /// Selected keyframes on the timeline.
    pub selected_keys: Vec<KeyRef>,
    /// How the timeline is viewed: zoom, first second, the zoom slider, the rows drawn.
    pub timeline_view: crate::timeline_nav::TimelineView,
    /// The Inspector's own controls (help, volume slider, Motion section).
    pub(crate) inspector: crate::ui::inspector::InspectorUi,
    /// Copied keyframes: (layer, path, time relative to the first keyframe, keyframe JSON).
    key_clipboard: Vec<(LayerId, String, Time, Value)>,
    /// Cursor while changing a value by dragging: wraps at the edges, returns to the start on release.
    pub scrub: Option<crate::pointer::Scrub>,
    /// Modifier keys at the last mouse move (⇧ / ⌥ change a field drag's speed).
    pub drag_mods: gpui::Modifiers,
    pub drag: Option<Drag>,
    pub focus: FocusHandle,
    /// What the editor has to say in passing (see `toast_ui`).
    pub toasts: crate::toast_ui::Toasts,
    /// The moment the poll last requested a draw.
    last_poll_frame: Instant,
    /// Was something running on the previous poll (when it ends, the final state is drawn once more)?
    poll_was_busy: bool,

    pub right_tab: RightTab,
    /// Right panel and timeline sizes (changed by dragging).
    pub panes: PaneSizes,
    /// Manual value entry in the Inspector: shared field and the field being edited.
    pub field_input: crate::kit_field::EditBox,
    /// Number fields in the Inspector on the last draw (in order) and their displayed values: Tab order.
    pub field_order: Rc<RefCell<Vec<TabStop>>>,
    pub pending_focus: Option<PendingFocus>,
    /// The open field was reached with Tab (keyboard): it shows the focus ring. A field opened
    /// with the mouse doesn't (macOS shows focus rings for keyboard navigation).
    pub key_focus: bool,
    /// The Inspector field being typed into.
    pub editing: Option<FieldEdit>,
    /// `[x, y]` fields with a locked aspect ratio: (layer, path).
    pub ratio_locks: std::collections::HashSet<(LayerId, &'static str)>,
    /// Whether the timeline magnet is on (project-specific, persistent) and the moment snapped
    /// to while dragging (a guide line is drawn).
    pub snapping: bool,
    pub snap_guide: Option<f64>,
    /// Whether the frame follows the pointer over the timeline (on unless turned off; kept
    /// per project, and as the default for projects that have no record).
    pub scrubbing: bool,
    /// While the pointer is scrubbing: (where the playhead was, the moment shown). The
    /// playhead goes back when the pointer leaves, unless the time was changed meanwhile.
    pub hover_scrub: Option<(f64, f64)>,
    /// The storyboard tab shows the whole brief (otherwise its first lines).
    pub storyboard_brief_open: bool,
    /// Set by the timeline when the pointer moved over it, read by the window's handler
    /// right after: a move that was not over the timeline ends the scrub.
    pub hover_scrub_seen: bool,
    /// The editor's media source (the compositor holds it too), to tell it when the time is
    /// being scrubbed, and whether the frame before this one was drawn while scrubbing.
    media: std::sync::Arc<motioon_media::AvMediaSource>,
    was_scrubbing: bool,
    /// Proxies of the project's large videos, made in the background (`None` without a
    /// project folder), and how many were ready when the media source last got them.
    pub(crate) proxies: Option<motioon_media::Proxies>,
    proxies_seen: Cell<u64>,
    /// Layers whose property rows are expanded on the timeline.
    pub expanded: std::collections::HashSet<LayerId>,
    _field_subscriptions: [gpui::Subscription; 2],
    pub assistant: Assistant,
    /// Command palette, shortcuts sheet, undo history and first-run tips.
    pub overlays: crate::command_palette::Overlays,
    _input_subscription: Subscription,
    _keystroke_subscription: Subscription,
    /// The video being made of this project in this process (the toolbar shows it), as the
    /// running work last said.
    pub(crate) making: Option<crate::running::Making>,
    _running_subscription: Subscription,
    /// This window, which owns the exports it starts (closing it stops them).
    pub(crate) window_id: gpui::WindowId,
}

impl Editor {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        // Redraw after every key press (including ones matched to actions): actions consume
        // the event, so the `capture_key_down` safeguard at the root does not reach them; otherwise
        // playback started with Space did not show until the next event (mouse move, poll).
        let keystroke_subscription = cx.observe_keystrokes(|_, _, _, cx| cx.notify());
        let running = crate::running::handle(cx);
        let running_subscription = cx.observe(&running, |editor: &mut Editor, _, cx| {
            let bundle = editor.session.locked().path().to_path_buf();
            let now = crate::running::making(cx, &bundle);
            if now != editor.making {
                editor.making = now;
                cx.notify();
            }
        });
        let making = crate::running::making(cx, &path);
        // Periodic poll while idle (250 ms): only requests a draw if something is running or
        // changed (agent / job / export, a change from MCP, a status message...);
        // otherwise at most once every 2 s (the file changing externally, labels like "2 min
        // ago"). Drawing on every poll rebuilt the whole UI 4 times a second while
        // idle.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if this.poll_wants_frame() {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let (session, load_error) = match Session::open(&path) {
            Ok(s) => (Some(s), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let session = Arc::new(Mutex::new(session.unwrap_or_else(|| {
            // If the project cannot be opened, stop instead of continuing with an empty session:
            // the editor has no document-less mode yet.
            eprintln!(
                "motioon: couldn't open project: {}",
                load_error.clone().unwrap_or_default()
            );
            std::process::exit(1);
        })));
        let (project, inherited) = {
            let s = session.locked();
            (s.project().clone(), s.inherited().clone())
        };
        let format_id = project
            .main_format()
            .expect("a valid project has a format")
            .id
            .clone();
        // The start screen lists the workspaces the editor has opened projects of.
        if let Some(ws) = session.locked().workspace() {
            motioon_model::workspace::remember(ws.dir());
        }

        let (runtime, mcp, mcp_error) = start_mcp(session.clone());
        // The chat shows what agents ask (`ask_user`).
        if let Some(handle) = &mcp {
            handle.questions.attend();
        }
        // The assistant's message box: ↵ sends, ⇧↵ starts a new line, the box grows with its
        // lines; pasted images go with the message (`assistant_box`).
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .submit_on_enter(true)
        });
        // Same size as the Inspector number fields (12px). ↑/↓, Tab and Esc are the
        // Inspector's (`editor::fields`): Enter writes a value typed.
        let field_input = crate::kit_field::EditBox::new("", window, cx);
        let field_subscriptions =
            field_input.subscribe(window, cx, |this: &mut Editor, event, _, cx| {
                if crate::kit_field::submits(event, &this.field_input.text(cx)) {
                    this.commit_field_edit(cx);
                    cx.notify();
                }
            });
        // Empty text can clear a value or remove a caption line, just as blurring does.
        let inline_input = crate::kit_field::EditBox::new("", window, cx);
        let inline_subscriptions =
            inline_input.subscribe(window, cx, |this: &mut Editor, event, _, cx| {
                if crate::kit_field::sends(event) {
                    this.commit_inline(cx);
                    cx.notify();
                }
            });
        let input_subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Editor, _, event: &InputEvent, window, cx| {
                if crate::kit_field::sends(event) {
                    this.submit_prompt(window, cx);
                    cx.notify();
                }
            },
        );

        // Last selected layer in the project (if it still exists).
        let restored_selection = crate::editor_state::read(&path)
            .get("selection")
            .and_then(Value::as_str)
            .map(LayerId::from)
            .filter(|id| project.find_layer(id).is_some());
        // The precomps that were open, as far as they still lead somewhere.
        let restored_path = crate::precomp_ui::restore_path(
            &project,
            crate::editor_state::read(&path).get("comp_path"),
        );
        let media = motioon_media::AvMediaSource::new();
        // The videos opened in the background now, not by the first frame drawn of one.
        let bundle = motioon_model::bundle_dir(&path);
        motioon_media::warm_up(
            project
                .assets
                .iter()
                .filter(|a| a.kind == motioon_model::AssetKind::Video)
                .map(|a| bundle.join(&a.path))
                .collect(),
        );
        let mut editor = Self {
            session,
            base: project.clone(),
            inherited,
            project,
            written: crate::editor_state::Written {
                window: crate::editor_state::window(&path),
                pending_window: None,
                selection: restored_selection.clone(),
                comp_path: restored_path.iter().map(|o| o.layer.clone()).collect(),
            },
            format_id,
            show_safe: crate::prefs::get(crate::prefs::SHOW_SAFE),
            reel_ui: crate::prefs::get(crate::prefs::REEL_UI),
            canvas_area: Rc::new(Cell::new(None)),
            left_panel_bounds: Rc::new(Cell::new(None)),
            right_panel_bounds: Rc::new(Cell::new(None)),
            left_open: crate::editor_state::read(&path)
                .get("left_open")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| crate::prefs::get(crate::prefs::LEFT_OPEN)),
            left_tab: LeftTab::Project,
            canvas_handle: None,
            selection_outline_until: None,
            canvas_guides: Vec::new(),
            mods: gpui::Modifiers::default(),
            pointer: None,
            // Held there for a screenshot (`DebugLaunch::drop`).
            file_drag: match crate::debug_control::launch().drop.as_deref() {
                Some("canvas") => Some(DropZone::Canvas),
                Some("timeline") => Some(DropZone::Timeline),
                Some("media") => Some(DropZone::Media),
                Some("window") => Some(DropZone::Window),
                _ => None,
            },
            revision: u64::MAX,
            load_error,
            save_error: None,
            last_refresh: Instant::now(),
            last_poll_frame: Instant::now(),
            poll_was_busy: false,
            mcp,
            mcp_error,
            _runtime: runtime,
            renderer: None,
            compositor: {
                let mut c = Compositor::new();
                c.set_media(motioon_model::bundle_dir(&path), media.clone());
                c
            },
            media,
            proxies: Some(motioon_media::Proxies::new(motioon_model::bundle_dir(
                &path,
            ))),
            proxies_seen: Cell::new(0),
            was_scrubbing: false,
            bgra: Vec::new(),
            image: None,
            render_size: (0, 0),
            timings: FrameTimings::default(),
            cost: FrameCost::default(),
            frame_marks: Default::default(),
            stats: crate::ui::PerfBadge::new(),
            render_error: None,
            rendered: None,
            playing: false,
            t: 0.0,
            last_tick: None,
            fps: 0.0,
            player: crate::player::Player::new(),
            audio_key: None,
            clock_t: None,
            waveforms: Default::default(),
            thumbs: Default::default(),
            scene_stills: Default::default(),
            ui_fonts: Default::default(),
            fonts: crate::font_ui::FontPicker::new(window, cx),
            system_checked: Instant::now(),
            job: None,
            render_errors: Vec::new(),
            project_path: path.clone(),
            bundle: Some(motioon_model::bundle_dir(&path)),
            selection: restored_selection,
            multi: Vec::new(),
            multi_anchor: None,
            geometry: Vec::new(),
            outlined: None,
            canvas_fit: Rc::new(Cell::new(None)),
            canvas_view: crate::canvas_view::CanvasView::restore(
                crate::editor_state::read(&path).get("canvas_view"),
            ),
            canvas_chrome: Default::default(),
            clean_preview: false,
            timeline_bounds: Rc::new(Cell::new(None)),
            track_bounds: Rc::new(Cell::new(None)),
            drag: None,
            scrub: None,
            drag_mods: gpui::Modifiers::default(),
            focus: focus.clone(),
            toasts: Default::default(),
            right_tab: RightTab::Inspector,
            ease: crate::easing_ui::EaseEditor::new(window, cx),
            format_bar: formats::FormatBar::new(window, cx),
            mcp_menu: false,
            layout: Default::default(),
            export: Default::default(),
            var_add_menu: false,
            picker: crate::color_picker::ColorPickerUi::new(cx),
            smooth: Default::default(),
            inspector_scroll: gpui::ScrollHandle::new(),
            left_scroll: gpui::ScrollHandle::new(),
            timeline_scroll: gpui::ScrollHandle::new(),
            reveal_in_timeline: None,
            inline_edit: None,
            pending_inline: None,
            vars: crate::binding_ui::VarPickerUi::new(window, cx),
            markers: crate::marker_ui::Markers::new(window, cx),
            focus_layer: None,
            shape: Default::default(),
            captions_tab: crate::captions_ui::CaptionsTab::new(window, cx),
            blend_preview: None,
            popups: Default::default(),
            text_pick: None,
            text_pick_anchor: None,
            text_pick_below: None,
            caret_since: Instant::now(),
            path_edit: None,
            pen: None,
            path_drag: None,
            canvas_keys: false,
            play_warmup: None,
            width_edit: None,
            width_drag: None,
            focus_view: None,
            comp_path: restored_path,
            sfx: crate::sfx_ui::SfxBrowser::new(window, cx),
            media_tab: crate::media_ui::MediaTab::new(window, cx),
            layer_filter: crate::layer_filter::LayerFilter::new(window, cx),
            inline_input,
            script_rerun: Cell::new(None),
            scripts_open: Default::default(),
            off_brand_open: false,
            shaders: Vec::new(),
            code_windows: Default::default(),
            inline_had_focus: false,
            _inline_subscriptions: inline_subscriptions,
            inspector: crate::ui::inspector::InspectorUi::new(window, cx),
            _focus_lost: crate::focus::return_when_lost(&focus, window, cx),
            focus_items: Default::default(),
            segment: None,
            selected_keys: Vec::new(),
            timeline_view: crate::timeline_nav::TimelineView::new(cx),
            key_clipboard: Vec::new(),
            panes: PaneSizes::load_for(&path),
            field_input,
            field_order: Default::default(),
            pending_focus: None,
            key_focus: false,
            editing: None,
            ratio_locks: load_ratio_locks(&path),
            snapping: crate::editor_state::read(&path)
                .get("snapping")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            snap_guide: None,
            scrubbing: load_scrubbing(&path),
            hover_scrub: None,
            storyboard_brief_open: false,
            hover_scrub_seen: false,
            expanded: Default::default(),
            _field_subscriptions: field_subscriptions,
            assistant: {
                // Chat history lives in the project bundle: continue where it left off.
                let mut a = Assistant::new(input);
                a.load_history(Some(motioon_model::bundle_dir(&path)));
                a
            },
            overlays: crate::command_palette::Overlays::new(window, cx),
            _input_subscription: input_subscription,
            _keystroke_subscription: keystroke_subscription,
            making,
            _running_subscription: running_subscription,
            window_id: window.window_handle().window_id(),
        };
        // Files exported earlier that no longer match the brand.
        let changed = {
            let s = editor.session.locked();
            motioon_model::exports::changes_for(
                s.path(),
                s.project(),
                s.workspace().map(|w| w.workspace()),
            )
            .map(|(_, c)| c)
            .unwrap_or_default()
        };
        if let Some(note) = brand_change_note(&changed) {
            editor.notify_warning(note);
        }
        editor
    }

    pub fn runtime_handle(&self) -> Option<tokio::runtime::Handle> {
        self._runtime.as_ref().map(|r| r.handle().clone())
    }

    /// The built-in MCP server the agents talk to, and the runtime to wait on it with: the
    /// editor runs the same tools through it (one session, one renderer shared with them).
    pub fn tools(&self) -> Option<(tokio::runtime::Handle, motioon_mcp::MotioonServer)> {
        Some((self.runtime_handle()?, self.mcp.as_ref()?.server().clone()))
    }

    /// Selected format.
    pub fn format(&self) -> &Format {
        self.base.format(&self.format_id).unwrap_or_else(|| {
            self.base
                .main_format()
                .expect("a valid project has a format")
        })
    }

    pub fn is_primary_format(&self) -> bool {
        self.base.is_main_format(&self.format_id)
    }

    /// Asks for the proxies of the project's videos (the ones asked for before are left).
    fn want_proxies(&self) {
        let (Some(proxies), Some(root)) = (&self.proxies, self.bundle.as_ref()) else {
            return;
        };
        let videos = self
            .base
            .assets
            .iter()
            .filter(|a| a.kind == motioon_model::AssetKind::Video);
        proxies.want(videos.map(|a| root.join(&a.path)).collect::<Vec<_>>());
    }

    /// The proxies being made, as jobs agents are told about ("Making a proxy of clip.mp4: 40%").
    fn proxy_jobs(&self) -> Vec<String> {
        let Some(proxies) = &self.proxies else {
            return Vec::new();
        };
        proxies
            .states()
            .into_iter()
            .filter_map(|(video, state)| {
                let name = video.file_name()?.to_string_lossy().into_owned();
                match state {
                    motioon_media::ProxyState::Making(p) => Some(format!(
                        "Making a proxy of {name}: {}",
                        crate::presentation::percent(p)
                    )),
                    motioon_media::ProxyState::Waiting => {
                        Some(format!("Making a proxy of {name}: waiting"))
                    }
                    _ => None,
                }
            })
            .collect()
    }

    /// Gives the media source the proxies that became ready since, and has it read them
    /// while the time moves.
    pub(super) fn update_proxies(&self, moving: bool) {
        if let Some(proxies) = &self.proxies {
            let n = proxies.ready_count();
            if n != self.proxies_seen.replace(n) {
                self.media.set_proxies(proxies.ready());
            }
        }
        self.media.use_proxies(moving);
    }

    pub fn duration(&self) -> f64 {
        self.open_comp(&self.project)
            .map_or(1.0, |c| c.duration.as_secs_f64())
    }

    pub fn time(&self) -> Time {
        Time::from_secs_f64(self.t)
    }

    pub(crate) fn sync_from_session(&mut self) {
        let session_arc = self.session.clone();
        let mut session = session_arc.locked();
        let mut reloaded = false;
        let mut published = false;
        if self.last_refresh.elapsed() > Duration::from_millis(250) && self.drag.is_none() {
            self.last_refresh = Instant::now();
            // A video being made, opened here while the agent worked on it: when it is done
            // its work copy is published as the edit, and the editor goes on there.
            let path = session.path().to_path_buf();
            if path
                .file_name()
                .is_some_and(|n| n == motioon_model::productions::WORK_BUNDLE)
                && !path.exists()
            {
                let edit = path.with_file_name(motioon_model::productions::EDIT_BUNDLE);
                if edit.exists() {
                    session.moved_to(edit);
                    published = true;
                }
            }
            // A failure stays on the session (`load_error`) until the file is read or saved.
            reloaded = session.refresh().unwrap_or(false);
            self.refresh_shaders();
            // A failed save is retried here, so the file catches up as soon as the disk
            // allows it, even if the user makes no further change.
            session.retry_save();
        }
        // What agents are told the user is looking at (get_overview).
        let view = motioon_model::EditorView {
            selected: self.selection_in_order(),
            playhead: self.time(),
            format: Some(self.format_id.clone()),
            comp: Some(self.comp_id()),
            jobs: self
                .job
                .iter()
                .map(|j| j.label.to_string())
                .chain(self.proxy_jobs())
                .collect(),
        };
        if session.editor_view() != Some(&view) {
            session.set_editor_view(view);
        }
        if session.save_error() != self.save_error.as_deref() {
            self.save_error = session.save_error().map(str::to_string);
        }
        let load_error = session.load_error();
        if load_error != self.load_error {
            self.load_error = load_error;
        }
        if session.revision() != self.revision {
            self.revision = session.revision();
            self.base = session.project().clone();
            self.inherited = session.inherited().clone();
            // Gone, or turned off (by an agent too): back to the main format.
            if !self.base.format(&self.format_id).is_some_and(|f| f.enabled) {
                self.format_id = self
                    .base
                    .main_format()
                    .expect("a valid project has a format")
                    .id
                    .clone();
            }
            self.project = self.base.for_format(&self.format_id, &self.inherited).0;
            self.want_proxies();
            self.validate_comp_path();
            if let Some(sel) = &self.selection
                && self.project.find_layer(sel).is_none()
            {
                self.selection = None;
            }
        }
        // The video being made here changes with each step of the agent's: that is what is
        // watched, not something to undo, so it is not said each time.
        let being_made = self.making.is_some();
        drop(session);
        if published {
            self.notify_status("The video is made: what you change now is saved in it");
        } else if reloaded && !being_made {
            // The reload is an undo step of its own ("External change").
            self.offer_undo("File changed on disk, reloaded");
        }
    }

    // -----------------------------------------------------------------------
    // Mouse interactions
    // -----------------------------------------------------------------------

    /// A left panel tab was pressed: opens the panel if closed, closes it if the same tab is open.
    /// The toolbar's frame-cost badge on or off (View ▸ Frame Cost), remembered.
    pub fn toggle_frame_cost(&mut self) {
        self.stats.shown = !self.stats.shown;
        self.stats.open &= self.stats.shown;
        crate::prefs::set(crate::prefs::SHOW_FRAME_COST, &self.stats.shown);
    }

    /// A tab's shortcut: opens the panel on it (it stays open when the tab already shows).
    pub fn show_left(&mut self, tab: LeftTab) {
        if !(self.left_open && self.left_tab == tab) {
            self.toggle_left(tab);
        }
    }

    pub fn toggle_left(&mut self, tab: LeftTab) {
        self.left_open = !(self.left_open && self.left_tab == tab);
        self.left_tab = tab;
        crate::prefs::set(crate::prefs::LEFT_OPEN, &self.left_open);
        crate::editor_state::write(&self.project_path, "left_open", json!(self.left_open));
    }

    pub fn toggle_ratio_lock(&mut self, layer: LayerId, path: &'static str) {
        let key = (layer, path);
        if !self.ratio_locks.remove(&key) {
            self.ratio_locks.insert(key);
        }
        self.save_ratio_locks();
    }

    /// Aspect locks are written to the editor state in the project bundle (not the document:
    /// they do not change the view and do not enter the undo history).
    fn save_ratio_locks(&self) {
        let mut locks: Vec<[String; 2]> = self
            .ratio_locks
            .iter()
            .map(|(l, p)| [l.0.clone(), p.to_string()])
            .collect();
        locks.sort();
        crate::editor_state::write(&self.project_path, "ratio_locks", json!(locks));
    }

    /// Panel sizes: written to the project and (for new projects) to the global preferences.
    pub fn save_panes(&self) {
        self.panes.save();
        crate::editor_state::write(
            &self.project_path,
            "panes",
            json!({
                "left": self.panes.left,
                "right": self.panes.right,
                "timeline": self.panes.timeline,
            }),
        );
    }

    /// `None` if unlocked; if locked, the ratio of the other component to this one (from current values).
    fn lock_ratio(&self, layer: &LayerId, spec: &FieldSpec, local: Time) -> Option<f64> {
        let c = spec.component?;
        if !self.ratio_locks.contains(&(layer.clone(), spec.path)) {
            return None;
        }
        let (comp, i) = self.project.find_layer(layer)?;
        let Ok(Value::Array(a)) = inspect::sample_layer_property(&comp.layers[i], spec.path, local)
        else {
            return None;
        };
        let this = a.get(c)?.as_f64()?;
        let other = a.get(1 - c)?.as_f64()?;
        // The ratio is undefined for a zero component: give the same value (1:1).
        Some(if this.abs() < 1e-9 { 1.0 } else { other / this })
    }

    pub fn start_resize(&mut self, pane: Pane, pos: Point<Pixels>) {
        let (start, orig) = match pane {
            Pane::Left => (f32::from(pos.x), self.panes.left),
            Pane::Right => (f32::from(pos.x), self.panes.right),
            Pane::Timeline => (f32::from(pos.y), self.panes.timeline),
        };
        self.drag = Some(Drag::Resize { pane, start, orig });
    }

    // -----------------------------------------------------------------------
    // Commands
    // -----------------------------------------------------------------------

    pub fn undo(&mut self) {
        self.step_history(false);
    }

    pub fn redo(&mut self) {
        self.step_history(true);
    }

    fn step_history(&mut self, redo: bool) {
        let mut session = self.session.locked();
        let before = (!self.selected_keys.is_empty()).then(|| {
            session
                .project()
                .for_format(&self.format_id, session.inherited())
                .0
        });
        let r = if redo { session.redo() } else { session.undo() };
        let after = if matches!(&r, Ok(Some(_))) {
            before.as_ref().map(|_| {
                session
                    .project()
                    .for_format(&self.format_id, session.inherited())
                    .0
            })
        } else {
            None
        };
        drop(session);
        if let (Some(before), Some(after)) = (before, after) {
            self.restore_key_selection(&before, &after);
        }
        match r {
            Ok(Some(label)) => self.notify_done(format!(
                "{}: {label}",
                if redo { "Redone" } else { "Undone" }
            )),
            Ok(None) => self.notify_status(if redo {
                "Nothing to redo"
            } else {
                "Nothing to undo"
            }),
            Err(e) => self.notify_error(e),
        }
    }

    /// The playhead to the composition's start (`end`: its last frame); playing goes on from
    /// there.
    pub fn go_to_edge(&mut self, end: bool) {
        self.t = if end {
            (self.duration() - FRAME).max(0.0)
        } else {
            0.0
        };
    }

    pub fn step(&mut self, frames: f64) {
        self.playing = false;
        self.t = ((self.t / FRAME).round() + frames).max(0.0) * FRAME;
        self.t = self.t.min(self.duration());
    }

    pub fn mcp_listen_addr() -> SocketAddr {
        MCP_ADDR.parse().expect("valid address")
    }
}

fn start_mcp(
    session: Arc<Mutex<Session>>,
) -> (
    Option<tokio::runtime::Runtime>,
    Option<HttpHandle>,
    Option<String>,
) {
    let token = match motioon_mcp::load_or_create_token() {
        Ok(t) => t,
        Err(e) => return (None, None, Some(format!("couldn't create token: {e:#}"))),
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("motioon-mcp")
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => return (None, None, Some(e.to_string())),
    };
    match runtime.block_on(motioon_mcp::serve_http(
        session,
        Editor::mcp_listen_addr(),
        token,
    )) {
        Ok(handle) => (Some(runtime), Some(handle), None),
        Err(e) => (Some(runtime), None, Some(format!("{e:#}"))),
    }
}

/// JSON value to write from a field's new numeric value: limits are applied,
/// time fields are rounded to the frame, on animated values the keyframe at the playhead
/// is updated (or added), on `[x, y]` fields only the relevant component changes.
fn field_value(
    project: &Project,
    layer: &LayerId,
    spec: &FieldSpec,
    base: &Value,
    local: Time,
    v: f64,
    // Aspect lock: if given, the other component becomes `v × ratio`.
    ratio: Option<f64>,
) -> Option<Value> {
    let mut v = v;
    if let Some(min) = spec.min {
        v = v.max(min);
    }
    if let Some(max) = spec.max {
        v = v.min(max);
    }
    if spec.is_time {
        let snapped = frame_time(v);
        return Some(json!(snapped.to_string()));
    }
    match path::info(spec.path).unit {
        Unit::Ms => return Some(json!(Time::from_millis(v.round() as i64).to_string())),
        Unit::Seconds => {
            // To the frame, like the handles on the timeline.
            let snapped = frame_time(v);
            return Some(json!(snapped.to_string()));
        }
        _ => {}
    }
    let new = match spec.component {
        Some(c) => {
            let (comp, i) = project.find_layer(layer)?;
            let mut arr = match inspect::sample_layer_property(&comp.layers[i], spec.path, local) {
                Ok(Value::Array(a)) => a,
                _ => return None,
            };
            *arr.get_mut(c)? = json!(motioon_model::round_to(v, 3));
            if let Some(r) = ratio
                && let Some(other) = arr.get_mut(1 - c)
            {
                *other = json!(motioon_model::round_to(v * r, 3));
            }
            Value::Array(arr)
        }
        // A value the document holds as a whole number (a particle seed, a burst count)
        // stays one: dragging or typing a fraction would be refused. (The layer's own
        // values are read here, and a decimal one is always written with its point.)
        None if base.is_u64() || base.is_i64() => {
            let whole = v.round() as i64;
            json!(if base.is_u64() { whole.max(0) } else { whole })
        }
        None => json!(motioon_model::round_to(v, 3)),
    };
    Some(inspect::with_value_at(base, local, new))
}

/// Text in the easing value field: four numbers for a bezier, the bounce for a spring.
pub fn ease_text_of(e: &Easing) -> String {
    match e {
        Easing::Spring { .. } => format!("{}", crate::easing_ui::spring_bounce(e).unwrap_or(0.0)),
        e => crate::easing_ui::bezier_of(e)
            .map(|p| p.map(|v| format!("{v}")).join(", "))
            .unwrap_or_default(),
    }
}

/// Converts what was typed in the value field into an easing. On a spring a single number (bounce, `0,35` also works);
/// on a curve four numbers: `0.7, -0.4, 0.4, 1.4` or with decimal commas `0,7; -0,4; 0,4; 1,4`.
pub fn parse_ease_text(text: &str, spring: bool) -> Option<Easing> {
    if spring {
        return crate::calc::eval(text).map(crate::easing_ui::spring_from_bounce);
    }
    let parts: Vec<String> = if text.contains(';') {
        text.split(';').map(str::to_string).collect()
    } else {
        let raw: Vec<&str> = text.split(',').collect();
        match raw.len() {
            4 => raw.into_iter().map(str::to_string).collect(),
            // Four numbers written with decimal commas: "0,7, -0,4, 0,4, 1,4".
            8 => raw
                .chunks(2)
                .map(|c| format!("{}.{}", c[0], c[1].trim()))
                .collect(),
            _ => text.split_whitespace().map(str::to_string).collect(),
        }
    };
    let nums: Vec<f64> = parts
        .iter()
        .map(|p| crate::calc::eval(p.trim()))
        .collect::<Option<_>>()?;
    let &[x1, y1, x2, y2] = nums.as_slice() else {
        return None;
    };
    Some(Easing::CubicBezier([
        x1.clamp(0.0, 1.0),
        y1,
        x2.clamp(0.0, 1.0),
        y2,
    ]))
}

/// Padding on both sides of the tracks on the timeline (pixels): so edge keyframes are not clipped.
pub const TRACK_PAD: f64 = 10.0;

/// Distance within which the playhead counts as "on" a keyframe: half a frame.
pub fn key_tolerance() -> Time {
    Time::from_millis((FRAME * 500.0).round() as i64)
}

/// Saved aspect locks (known fields only).
fn load_ratio_locks(
    project: &std::path::Path,
) -> std::collections::HashSet<(LayerId, &'static str)> {
    crate::editor_state::read(project)
        .get("ratio_locks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let layer = e.get(0)?.as_str()?;
            let path: &'static str = match e.get(1)?.as_str()? {
                "transform.scale" => "transform.scale",
                "shape.size" => "shape.size",
                _ => return None,
            };
            Some((LayerId::from(layer), path))
        })
        .collect()
}

/// Dims the area outside the safe area and draws its boundary.
fn draw_safe_area(scene: &mut vello::Scene, format: &Format, px: f64, at: Affine) {
    use vello::kurbo::{Rect, Stroke};
    use vello::peniko::{Color, Fill};
    let (w, h) = (format.width as f64, format.height as f64);
    let (l, t, r, b) = format.safe_rect();
    let shade = Color::from_rgba8(0, 0, 0, crate::theme::SAFE_SHADE_ALPHA);
    for rect in [
        Rect::new(0.0, 0.0, w, t),
        Rect::new(0.0, b, w, h),
        Rect::new(0.0, t, l, b),
        Rect::new(r, t, w, b),
    ] {
        scene.fill(Fill::NonZero, at, shade, None, &rect);
    }
    scene.stroke(
        &Stroke::new(1.5 * px).with_dashes(0.0, [6.0 * px, 5.0 * px]),
        at,
        {
            let [_, r, g, b] = crate::theme::SAFE_AREA.to_be_bytes();
            Color::from_rgba8(r, g, b, crate::theme::SAFE_LINE_ALPHA)
        },
        None,
        &Rect::new(l, t, r, b),
    );
}

fn dist(a: Point<Pixels>, b: Point<Pixels>) -> f64 {
    let dx = f32::from(a.x - b.x) as f64;
    let dy = f32::from(a.y - b.y) as f64;
    (dx * dx + dy * dy).sqrt()
}

/// A custom effect of the project: `shaders/<name>.wgsl`.
pub struct ShaderFile {
    pub name: String,
    /// Its code, or why the file could not be read (then it is shown, not opened to edit:
    /// a save would replace a file the person never saw).
    pub code: Result<String, String>,
    pub(crate) modified: Option<std::time::SystemTime>,
}

pub struct Job {
    pub label: &'static str,
    rx: std::sync::mpsc::Receiver<Result<JobDone, String>>,
}

pub struct JobDone {
    message: String,
    /// The change the job made (its undo label and commands), run when the job lands.
    edit: Option<(String, Vec<Command>)>,
}

impl JobDone {
    pub(crate) fn message(message: String) -> Self {
        Self {
            message,
            edit: None,
        }
    }

    pub(crate) fn edit(self, label: impl Into<String>, commands: Vec<Command>) -> Self {
        Self {
            edit: Some((label.into(), commands)),
            ..self
        }
    }
}

/// The composition containing the layer (the main one or a precomp).
fn layer_comp<'a>(
    project: &'a Project,
    layer: &LayerId,
) -> anyhow::Result<&'a motioon_model::Composition> {
    project
        .find_layer(layer)
        .map(|(c, _)| c)
        .ok_or_else(|| anyhow::anyhow!("layer not found: {layer}"))
}

/// Undo toast text for deleted layers ("Deleted layer", "Deleted 3 layers").
fn layers_text(verb: &str, n: usize) -> String {
    if n == 1 {
        format!("{verb} layer")
    } else {
        format!("{verb} {n} layers")
    }
}

/// What a project opened says when the brand changed since its last export (`changes`, as
/// `exports::changes_since_export` lists them): the first three names, then how many more.
/// `None` when nothing changed.
fn brand_change_note(changes: &[String]) -> Option<String> {
    if changes.is_empty() {
        return None;
    }
    let names = motioon_model::exports::names(changes);
    let more = if names.len() > 3 {
        format!(" and {} more", names.len() - 3)
    } else {
        String::new()
    };
    Some(format!(
        "Brand changed since the last export: {}{more} (export again to match)",
        names.iter().take(3).copied().collect::<Vec<_>>().join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_a_project_says_which_brand_tokens_changed_since_its_last_export() {
        // The last export was made when the primary color was another orange and there was
        // no body font.
        let bundle =
            std::env::temp_dir().join(format!("motioon-brand-note-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&bundle);
        std::fs::create_dir_all(&bundle).unwrap();
        let project = fixture(|_| {});
        let now = motioon_model::exports::tokens(&project, None);
        let mut then = now.clone();
        then.colors[0].value = motioon_model::Color {
            r: 1.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        };
        then.fonts.retain(|f| f.id != "body");
        let history = serde_json::json!([{"file": "/tmp/old.mp4", "format": "9x16", "at": 1, "tokens": then}]);
        std::fs::write(bundle.join("exports.json"), history.to_string()).unwrap();
        let (_, changes) = motioon_model::exports::changes_since_export(&bundle, &now).unwrap();
        assert_eq!(
            brand_change_note(&changes).as_deref(),
            Some(
                "Brand changed since the last export: brand.primary, font body (export again to match)"
            )
        );
        assert_eq!(brand_change_note(&[]), None);
        let _ = std::fs::remove_dir_all(&bundle);
    }

    /// The project of the scenarios' fixture, `change`d as JSON first.
    fn fixture(change: impl FnOnce(&mut Value)) -> Project {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/project.json");
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        change(&mut doc);
        serde_json::from_value(doc).unwrap()
    }

    /// Types `typed` into the Inspector's field `path` (its `component`) of layer `id`, in
    /// `format` (`None`: the main one), as a person does: the command the field writes,
    /// applied.
    fn type_into(
        project: &mut Project,
        format: Option<&str>,
        id: &str,
        path: &'static str,
        component: Option<usize>,
        typed: f64,
    ) {
        let spec = FieldSpec::new(path, component, 1.0, "test");
        let id = LayerId::from(id);
        let target = FieldTarget::read(project, &id, &spec, Time::ZERO);
        let format = format.map(FormatId::from);
        let cmd = fields::field_edit(project, &id, &spec, target, &|_| typed)
            .unwrap_or_else(|| panic!("{path} wrote nothing"))
            .command(format.as_ref());
        motioon_model::command::apply(project, cmd).unwrap();
    }

    fn layer_json(project: &Project, id: &str) -> Value {
        let (c, i) = project.find_layer(&LayerId::from(id)).unwrap();
        serde_json::to_value(&c.layers[i]).unwrap()
    }

    /// Adds `layer` (JSON) to the main composition.
    fn with_layer(layer: Value) -> impl FnOnce(&mut Value) {
        move |doc: &mut Value| {
            let main = doc["main"].clone();
            for comp in doc["compositions"].as_array_mut().unwrap() {
                if comp["id"] == main {
                    comp["layers"].as_array_mut().unwrap().push(layer.clone());
                }
            }
        }
    }

    #[test]
    fn a_fade_by_letter_gets_a_blur_and_an_offset_typed_in_the_inspector() {
        // "Fade in by letter" writes only the opacity: the other start values are editable.
        let mut p = fixture(with_layer(serde_json::json!({
            "id": "wave", "kind": "text", "text": "Hello", "size": 90,
            "animators": [{"unit": "char", "stagger": "0.03s", "duration": "0.4s",
                           "ease": "easeOutCubic", "from": {"opacity": 0}, "preset": "fade_in_by_char"}]
        })));
        type_into(&mut p, None, "wave", "animators.0.from.blur", None, 14.);
        assert_eq!(
            layer_json(&p, "wave")["animators"][0]["from"]["blur"],
            serde_json::json!(14.0)
        );
        type_into(
            &mut p,
            None,
            "wave",
            "animators.0.from.position",
            Some(1),
            40.,
        );
        let from = layer_json(&p, "wave")["animators"][0]["from"].clone();
        assert_eq!(
            (&from["position"], &from["blur"]),
            (&serde_json::json!([0.0, 40.0]), &serde_json::json!(14.0)),
            "{from}"
        );
    }

    #[test]
    fn a_sound_gets_less_bass_typed_in_its_equalizer() {
        let mut p = fixture(with_layer(serde_json::json!({
            "id": "music", "kind": "audio", "asset": "beat", "start": "0s", "duration": "3s"
        })));
        type_into(&mut p, None, "music", "eq.low", None, -6.);
        assert_eq!(
            layer_json(&p, "music")["eq"]["low"],
            serde_json::json!(-6.0)
        );
    }

    #[test]
    fn a_fade_is_typed_in_the_inspector() {
        let mut p = fixture(with_layer(serde_json::json!({
            "id": "music", "kind": "audio", "asset": "beat", "start": "0s", "duration": "3s"
        })));
        type_into(&mut p, None, "music", "fade_in", None, 0.5);
        let music = layer_json(&p, "music");
        assert_eq!(music["fade_in"], "0.5s", "{music}");
        // The default easings are not written.
        assert!(
            music.get("fade_in_ease").is_none() && music.get("fade_out_ease").is_none(),
            "{music}"
        );
    }

    #[test]
    fn in_another_format_only_layout_stays_in_that_format() {
        let mut p = fixture(|_| {});
        let square_paths = |p: &Project| -> Vec<String> {
            let doc = serde_json::to_value(p).unwrap();
            doc["formats"][1]["overrides"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["layer"] == "title")
                .map(|o| o["path"].as_str().unwrap().to_string())
                .collect()
        };
        let before = square_paths(&p);
        // Line height typed in the square format: the title's own, in every format.
        type_into(&mut p, Some("1x1"), "title", "line_height", None, 1.4);
        assert_eq!(
            layer_json(&p, "title")["line_height"],
            serde_json::json!(1.4)
        );
        assert_eq!(square_paths(&p), before);
        // The wrap width is layout: only the square format's.
        type_into(&mut p, Some("1x1"), "title", "max_width", None, 300.);
        assert!(layer_json(&p, "title").get("max_width").is_none());
        let mut wanted = before.clone();
        wanted.push("max_width".into());
        assert_eq!(square_paths(&p), wanted);
    }

    #[test]
    fn a_whole_number_field_takes_a_fraction_as_a_whole_number() {
        // A particle layer's burst and seed are whole numbers in the document: a fraction
        // typed (or dragged to) is rounded, not refused ("expected u32").
        for (field, typed, wanted) in [("burst", 85.328, 85), ("seed", 22.6, 23)] {
            let mut p = fixture(|doc| doc["main"] = serde_json::json!("fx"));
            type_into(&mut p, None, "fx-dust", field, None, typed);
            assert_eq!(
                layer_json(&p, "fx-dust")[field],
                serde_json::json!(wanted),
                "{field}"
            );
        }
    }

    #[test]
    fn a_mixed_field_opens_empty_with_its_unit_and_a_scrub_goes_faster_or_slower_with_the_keys() {
        let spec = FieldSpec {
            min: Some(0.0),
            max: Some(1.0),
            ..FieldSpec::new("opacity", None, 0.005, "Opacity")
        };
        assert_eq!(
            Editor::field_text(&spec, "Mixed%"),
            (String::new(), 100.0, "%")
        );
        assert_eq!(
            Editor::field_text(&spec, "40%"),
            ("40".to_string(), 100.0, "%")
        );
        let mods = |shift, alt| gpui::Modifiers {
            shift,
            alt,
            ..Default::default()
        };
        assert_eq!(scrub_factor(mods(false, false)), 1.0);
        assert_eq!(scrub_factor(mods(true, false)), 10.0);
        assert_eq!(scrub_factor(mods(false, true)), 0.1);
    }

    #[test]
    fn a_curve_is_typed_as_four_numbers_with_dots_or_commas_and_a_spring_as_its_bounce() {
        let b = Easing::CubicBezier([0.7, -0.4, 0.4, 1.4]);
        assert_eq!(parse_ease_text("0.7, -0.4, 0.4, 1.4", false), Some(b));
        assert_eq!(parse_ease_text("0,7; -0,4; 0,4; 1,4", false), Some(b));
        assert_eq!(parse_ease_text("0,7, -0,4, 0,4, 1,4", false), Some(b));
        assert_eq!(parse_ease_text("0.7 -0.4 0.4 1.4", false), Some(b));
        assert_eq!(ease_text_of(&b), "0.7, -0.4, 0.4, 1.4");
        assert_eq!(parse_ease_text("1, 2", false), None);
        let s = parse_ease_text("0,35", true).unwrap();
        assert_eq!(crate::easing_ui::spring_bounce(&s), Some(0.35));
    }
}
