//! Craft: what makes a video feel directed rather than assembled, read from the document.
//!
//! These are not errors. A frozen beat, one easing everywhere or a fade on every change is
//! what template videos do, and an agent that only checks layout and brand never sees it. The
//! findings name the moment and the layers and say what usually fixes it; the agent weighs them
//! against the brief's direction (a held frame can be the idea). Read by `check_craft` and by
//! the motion review a made video goes through.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::document::{Composition, Layer, LayerKind, Project};
use crate::path::{LayerTree, properties};
use crate::text_anim::{TextAnimator, TextUnit, TextUnits, preset_of};
use crate::time::Time;
use crate::transition::TransitionKind;

/// What a craft finding is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CraftKind {
    Still,
    StaticFrame,
    RepeatedEntrance,
    OneEasing,
    SoftChanges,
    BannedMove,
    DeadStop,
    HardStart,
    Pop,
}

crate::names::named!(all CraftKind {
    Still => "still", "Frozen stretch",
        "nothing in the frame moves, starts or stops for longer than the longest hold";
    StaticFrame => "static_frame", "Static frame",
        "the big things in the frame hold still while only small details change";
    RepeatedEntrance => "repeated_entrance", "Same entrance",
        "most elements come in the same way";
    OneEasing => "one_easing", "One easing",
        "almost every move has the same easing, so nothing has weight";
    SoftChanges => "soft_changes", "Soft changes",
        "most changes are fades or blurs: things dissolve instead of becoming the next thing";
    BannedMove => "banned_move", "Banned move",
        "a move the brief's Banned line rules out";
    DeadStop => "dead_stop", "Dead stop",
        "a move that stops at full speed instead of settling";
    HardStart => "hard_start", "Hard start",
        "something held still jumps to full speed instead of easing out of its hold";
    Pop => "pop", "One-frame jump",
        "a move made within one frame that is not a cut";
});

/// One finding: what, where, which layers, and what usually fixes it.
#[derive(Clone, Debug, PartialEq)]
pub struct CraftFinding {
    pub kind: CraftKind,
    /// Where it starts, in the composition's time.
    pub at: Time,
    /// Where it ends (the same as `at` for a finding about the whole video).
    pub to: Time,
    pub layers: Vec<String>,
    pub detail: String,
    pub fix: String,
}

/// What the review measures against.
#[derive(Clone, Debug)]
pub struct CraftOptions {
    /// The longest a frame may stay frozen.
    pub max_still: Time,
    /// The longest the last frame may stay frozen (an end card holding its address).
    pub end_hold: Time,
    /// The brief's banned moves.
    pub banned: Vec<String>,
}

impl Default for CraftOptions {
    fn default() -> Self {
        CraftOptions {
            max_still: Time::from_millis(1200),
            end_hold: Time::from_millis(2000),
            banned: Vec::new(),
        }
    }
}

/// The longest hold a brief's rhythm states ("no hold longer than 1s", "max hold 0.8 s"):
/// the first number of seconds after the word "hold".
pub fn max_hold(rhythm: &str) -> Option<Time> {
    let lower = rhythm.to_lowercase();
    let at = lower.find("hold")?;
    let rest = &lower[at..];
    let start = rest.find(|c: char| c.is_ascii_digit())?;
    let number: String = rest[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let value: f64 = number.parse().ok()?;
    let unit = rest[start + number.len()..].trim_start();
    let secs = if unit.starts_with("ms") {
        value / 1000.
    } else {
        value
    };
    (secs > 0.).then(|| Time::from_secs_f64(secs))
}

/// The craft findings of `comp`, the most telling first: banned moves, frozen stretches, then
/// the habits of the whole video.
pub fn review(project: &Project, comp: &Composition, options: &CraftOptions) -> Vec<CraftFinding> {
    let mut out = Vec::new();
    out.extend(banned(project, comp, &options.banned));
    out.extend(stills(project, comp, options));
    out.extend(static_frames(project, comp, options));
    out.extend(curve_faults(project, comp));
    let changes = changes(comp);
    out.extend(repeated_entrance(&changes));
    out.extend(soft_changes(&changes));
    out.extend(one_easing(comp));
    out
}

// ---------------------------------------------------------------------------
// Frozen stretches
// ---------------------------------------------------------------------------

/// Where something moves in `comp`, in its time: (from, to) spans, and instants (a layer
/// appearing or going) as empty spans.
fn motion(project: &Project, comp: &Composition, depth: usize, out: &mut Vec<(Time, Time)>) {
    for layer in &comp.layers {
        if layer.hidden || matches!(layer.kind, LayerKind::Audio(_)) {
            continue;
        }
        let start = layer.start;
        let end = layer.end(comp.duration);
        if end <= start {
            continue;
        }
        if start > Time::ZERO {
            out.push((start, start));
        }
        if end < comp.duration {
            out.push((end, end));
        }
        let whole = match &layer.kind {
            LayerKind::Video(_) | LayerKind::Particles(_) | LayerKind::Captions(_) => true,
            _ => layer.expressions.iter().any(|e| e.enabled),
        };
        if whole {
            out.push((start, end));
            continue;
        }
        if let Some(t) = &layer.transition_in {
            out.push((start, (start + t.duration).min(end)));
        }
        if let Some(t) = &layer.transition_out {
            out.push(((end - t.duration).max(start), end));
        }
        for (a, b) in moving_spans(layer) {
            let (a, b) = ((start + a).max(start), (start + b).min(end));
            if a < b {
                out.push((a, b));
            }
        }
        if let LayerKind::Text(text) = &layer.kind {
            for animator in &text.animators {
                let count = units(&text.text, animator);
                let (a, b) = (start + animator.delay, start + animator.end(count));
                if count > 0 && a < b {
                    out.push((a.max(start), b.min(end)));
                }
            }
        }
        if let LayerKind::Precomp(p) = &layer.kind {
            let Some(inner) = project.composition(&p.comp).filter(|_| depth < 8) else {
                continue;
            };
            let mut nested = Vec::new();
            motion(project, inner, depth + 1, &mut nested);
            if p.looping && !nested.is_empty() {
                out.push((start, end));
                continue;
            }
            let speed = if p.speed > 0. { p.speed } else { 1. };
            let map = |t: Time| start + Time::from_secs_f64((t - p.in_point).as_secs_f64() / speed);
            for (a, b) in nested {
                let (a, b) = (map(a).max(start), map(b).min(end));
                if a <= b && a < end {
                    out.push((a, b));
                }
            }
        }
    }
}

/// Where something moves in `comp` (a keyed property, a transition, a text animator, a
/// nested composition's motion), in its time: what a transition is made of when it is keyed
/// rather than a transition of its own.
pub fn motion_spans(project: &Project, comp: &Composition) -> Vec<(Time, Time)> {
    let mut out = Vec::new();
    motion(project, comp, 0, &mut out);
    out.retain(|(a, b)| a < b);
    out
}

/// Layer-local spans where one of the layer's animated properties changes value.
fn moving_spans(layer: &Layer) -> Vec<(Time, Time)> {
    let tree = LayerTree::of(layer);
    let mut out = Vec::new();
    for (_, property) in properties(tree.json()) {
        let keys = keys_of(property);
        for pair in keys.windows(2) {
            if pair[0].1 != pair[1].1 && pair[0].0 < pair[1].0 {
                out.push((pair[0].0, pair[1].0));
            }
        }
    }
    out
}

/// A property's keyframes: (time, value, easing to the next).
fn keys_of(property: &Value) -> Vec<(Time, Value, String)> {
    property
        .get("keyframes")
        .and_then(Value::as_array)
        .map(|keys| {
            keys.iter()
                .filter_map(|k| {
                    let t = crate::path::key_time(k)?;
                    let v = k.get("v").cloned().unwrap_or(Value::Null);
                    let ease = k
                        .get("ease")
                        .and_then(Value::as_str)
                        .unwrap_or("linear")
                        .to_string();
                    Some((t, v, ease))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// How many units a text animator steps through.
fn units(text: &str, animator: &TextAnimator) -> usize {
    match animator.unit {
        TextUnit::Char => TextUnits::of(text).chars,
        TextUnit::Word => TextUnits::of(text).words,
        TextUnit::Line => text.lines().filter(|l| !l.trim().is_empty()).count(),
    }
}

fn stills(project: &Project, comp: &Composition, options: &CraftOptions) -> Vec<CraftFinding> {
    let mut spans = Vec::new();
    motion(project, comp, 0, &mut spans);
    spans.sort();
    let mut gaps = Vec::new();
    let mut cursor = Time::ZERO;
    for (a, b) in spans {
        if a > cursor {
            gaps.push((cursor, a));
        }
        cursor = cursor.max(b);
    }
    if comp.duration > cursor {
        gaps.push((cursor, comp.duration));
    }
    gaps.into_iter()
        .filter(|&(a, b)| {
            let allowed = if b == comp.duration {
                options.end_hold.max(options.max_still)
            } else {
                options.max_still
            };
            b - a > allowed
        })
        .map(|(a, b)| CraftFinding {
            kind: CraftKind::Still,
            at: a,
            to: b,
            layers: visible_at(comp, Time(a.0 + (b.0 - a.0) / 2)),
            detail: format!(
                "Nothing moves, starts or stops from {} to {} ({:.1}s; the longest hold is {:.1}s).",
                a.rounded_to_ms(),
                b.rounded_to_ms(),
                (b - a).as_secs_f64(),
                options.max_still.as_secs_f64()
            ),
            fix: "Keep it alive: a slow push on what is held (scale 1 → 1.04 across the hold, easeInOutSine), a secondary element that settles late, the next scene starting under this one, or cut the hold shorter and give the time to the next beat.".into(),
        })
        .collect()
}

/// Text this size or larger is one of the big things of a frame.
const BIG_TEXT: f64 = 100.0;

/// Whether `layer` is one of the big things of a frame: a large title, a picture, a video, a
/// nested composition, or a group (a layer others are parented to).
fn is_big(comp: &Composition, layer: &Layer) -> bool {
    match &layer.kind {
        LayerKind::Image(_) | LayerKind::Video(_) | LayerKind::Precomp(_) => true,
        LayerKind::Text(text) => match &text.size {
            crate::property::Property::Static(v) => *v >= BIG_TEXT,
            crate::property::Property::Animated { keyframes } => {
                keyframes.iter().any(|k| k.v >= BIG_TEXT)
            }
            crate::property::Property::Bound { .. } => false,
        },
        _ => comp
            .layers
            .iter()
            .any(|l| l.parent.as_ref() == Some(&layer.id)),
    }
}

/// Where the big things of `comp` move: a big layer (or one it is parented to) moving,
/// scaling or turning, coming or going, a video playing or a nested composition moving
/// inside. Small details (a chat line, a highlight, a cursor) do not count.
fn mass_motion(project: &Project, comp: &Composition) -> Vec<(Time, Time)> {
    let mut out = Vec::new();
    let by_id: BTreeMap<&str, &Layer> = comp.layers.iter().map(|l| (l.id.0.as_str(), l)).collect();
    for layer in comp
        .layers
        .iter()
        .filter(|l| !l.hidden && !matches!(l.kind, LayerKind::Audio(_)) && is_big(comp, l))
    {
        let (start, end) = (layer.start, layer.end(comp.duration));
        if end <= start {
            continue;
        }
        out.push((start, start));
        out.push((end, end));
        if let Some(t) = &layer.transition_in {
            out.push((start, (start + t.duration).min(end)));
        }
        if let Some(t) = &layer.transition_out {
            out.push(((end - t.duration).max(start), end));
        }
        match &layer.kind {
            LayerKind::Video(_) => out.push((start, end)),
            LayerKind::Precomp(p) => {
                if let Some(inner) = project.composition(&p.comp) {
                    let speed = if p.speed > 0. { p.speed } else { 1. };
                    for (a, b) in motion_spans(project, inner) {
                        let map = |t: Time| {
                            start + Time::from_secs_f64((t - p.in_point).as_secs_f64() / speed)
                        };
                        out.push((map(a).max(start), map(b).min(end)));
                    }
                }
            }
            _ => {}
        }
        // The layer and every layer it is parented to: a group moving carries its children.
        let mut chain = Some(layer);
        let mut depth = 0;
        while let Some(l) = chain.filter(|_| depth < 16) {
            if l.expressions.iter().any(|e| e.enabled) {
                out.push((start, end));
            }
            for track in tracks(l) {
                for pair in track.keys.windows(2) {
                    if (track.px)(pair[0].1, pair[1].1) > 0.0 {
                        let (a, b) = (l.start + pair[0].0, l.start + pair[1].0);
                        out.push((a.max(start), b.min(end)));
                    }
                }
            }
            chain = l
                .parent
                .as_ref()
                .and_then(|p| by_id.get(p.0.as_str()).copied());
            depth += 1;
        }
    }
    out.retain(|(a, b)| a <= b);
    out.sort();
    out
}

/// Stretches where the big things hold still, longer than twice the longest hold (2.4 s at
/// least), though small details may change: the frame reads as a slide with a detail ticking
/// in it. The end card may hold for its own time plus one hold.
fn static_frames(
    project: &Project,
    comp: &Composition,
    options: &CraftOptions,
) -> Vec<CraftFinding> {
    let allowed = (options.max_still + options.max_still).max(Time::from_millis(2400));
    let at_end = (options.end_hold + options.max_still).max(allowed);
    let mut gaps = Vec::new();
    let mut cursor = Time::ZERO;
    for (a, b) in mass_motion(project, comp) {
        if a > cursor {
            gaps.push((cursor, a));
        }
        cursor = cursor.max(b);
    }
    if comp.duration > cursor {
        gaps.push((cursor, comp.duration));
    }
    gaps.into_iter()
        .filter(|&(a, b)| {
            b - a > if b == comp.duration { at_end } else { allowed }
        })
        // Nothing at all moving is the frozen stretch's finding, not this one.
        .filter(|&(a, b)| {
            motion_spans(project, comp)
                .iter()
                .any(|&(x, y)| x < b && y > a)
        })
        .map(|(a, b)| {
            let mid = Time(a.0 + (b.0 - a.0) / 2);
            CraftFinding {
                kind: CraftKind::StaticFrame,
                at: a,
                to: b,
                layers: comp
                    .layers
                    .iter()
                    .filter(|l| {
                        !l.hidden && is_big(comp, l) && l.start <= mid && mid < l.end(comp.duration)
                    })
                    .map(|l| l.id.0.clone())
                    .take(6)
                    .collect(),
                detail: format!(
                    "The big things hold still from {} to {} ({:.1}s) while only small details change: it reads as a slide.",
                    a.rounded_to_ms(),
                    b.rounded_to_ms(),
                    (b - a).as_secs_f64()
                ),
                fix: "Move the mass, not only the details: a slow push on the whole scene (its group's scale 1 → 1.06, easeInOutSine), the panel or title drifting across the hold, the next scene's big shape arriving under it, or a shorter scene.".into(),
            }
        })
        .collect()
}

/// The layers showing at `at`, at most six.
fn visible_at(comp: &Composition, at: Time) -> Vec<String> {
    comp.layers
        .iter()
        .filter(|l| {
            !l.hidden
                && !matches!(l.kind, LayerKind::Audio(_))
                && l.start <= at
                && at < l.end(comp.duration)
        })
        .map(|l| l.id.0.clone())
        .take(6)
        .collect()
}

// ---------------------------------------------------------------------------
// How each move starts and lands
// ---------------------------------------------------------------------------

/// The frame motion is judged at: what a viewer sees at 30 fps.
const FRAME_SECS: f64 = 1.0 / 30.0;
/// The smallest change of a property worth judging, in pixels or their equivalent.
const VISIBLE_MOVE_PX: f64 = 12.0;
/// A speed at the start or end of a move a viewer sees as a jolt, in pixels a frame.
const JOLT_PX_PER_FRAME: f64 = 1.5;
/// How long something has to be held for a move out of it to start "from rest".
const REST: Time = Time::from_millis(100);
/// At most this many findings of one kind, so one habit does not bury the rest.
const PER_KIND: usize = 5;

/// One keyed transform property, reduced to what the motion checks need: (time, value,
/// easing to the next) with values as two numbers, and how many pixels a change is worth.
struct Track {
    name: &'static str,
    keys: Vec<(Time, [f64; 2], crate::easing::Easing)>,
    /// Pixels on screen, or their equivalent, that a change from `a` to `b` moves something.
    px: fn([f64; 2], [f64; 2]) -> f64,
}

fn tracks(layer: &Layer) -> Vec<Track> {
    use crate::property::Property;
    let mut out = Vec::new();
    let t = &layer.transform;
    if let Property::Animated { keyframes } = &t.position {
        out.push(Track {
            name: "position",
            keys: keyframes
                .iter()
                .map(|k| (k.t, [k.v.x, k.v.y], k.ease))
                .collect(),
            px: |a, b| (b[0] - a[0]).hypot(b[1] - a[1]),
        });
    }
    // Scale and rotation have no pixels of their own: they are measured as the edge of a
    // 500 px element, which is what a viewer of a card or a title sees move.
    if let Property::Animated { keyframes } = &t.scale {
        out.push(Track {
            name: "scale",
            keys: keyframes
                .iter()
                .map(|k| (k.t, [k.v.x, k.v.y], k.ease))
                .collect(),
            px: |a, b| (b[0] - a[0]).abs().max((b[1] - a[1]).abs()) * 250.0,
        });
    }
    if let Property::Animated { keyframes } = &t.rotation {
        out.push(Track {
            name: "rotation",
            keys: keyframes
                .iter()
                .map(|k| (k.t, [k.v, 0.0], k.ease))
                .collect(),
            px: |a, b| (b[0] - a[0]).abs().to_radians() * 250.0,
        });
    }
    out
}

/// The shape of one eased segment: its speed at the start, at the end and at its fastest, in
/// shares of the whole change a unit of the segment's time.
struct Curve {
    start: f64,
    end: f64,
    peak: f64,
}

fn curve(ease: &crate::easing::Easing) -> Curve {
    const N: usize = 240;
    let e: Vec<f64> = (0..=N).map(|i| ease.apply(i as f64 / N as f64)).collect();
    let speed: Vec<f64> = e
        .windows(2)
        .map(|w| (w[1] - w[0]).abs() * N as f64)
        .collect();
    let peak = speed.iter().copied().fold(0.0, f64::max);
    Curve {
        start: speed[0],
        end: speed[N - 1],
        peak,
    }
}

/// Whether `layer` shows at layer-local `t`: opaque enough to see, not scaled to nothing, in
/// the frame (`frame`, for a layer without a parent in the top composition), and not inside
/// its transition in or out. Out of sight, a fast start or stop is how something comes in or
/// goes, not a jolt.
fn shown(layer: &Layer, t: Time, length: Time, frame: Option<(f64, f64)>) -> bool {
    let entering = layer
        .transition_in
        .as_ref()
        .is_some_and(|tr| t < tr.duration);
    let leaving = layer
        .transition_out
        .as_ref()
        .is_some_and(|tr| t > length - tr.duration);
    let scale = layer.transform.scale.sample(t);
    let in_frame = match frame {
        Some((w, h)) if layer.parent.is_none() => {
            let p = layer.transform.position.sample(t);
            (0.0..=w).contains(&p.x) && (0.0..=h).contains(&p.y)
        }
        _ => true,
    };
    t >= Time::ZERO
        && t <= length
        && !entering
        && !leaving
        && in_frame
        && scale.x.abs().min(scale.y.abs()) >= 0.05
        && layer.opacity.sample(t) >= 0.5
}

/// The layers `layer` hangs from, nearest first.
fn ancestors<'a>(comp: &'a Composition, layer: &Layer) -> Vec<&'a Layer> {
    let mut out: Vec<&Layer> = Vec::new();
    let mut parent = layer.parent.as_ref();
    while let Some(id) = parent
        && out.len() < 16
    {
        let Some(p) = comp.layers.iter().find(|l| &l.id == id) else {
            break;
        };
        out.push(p);
        parent = p.parent.as_ref();
    }
    out
}

/// Whether one of `ancestors` is moving, fading or scaling at composition time `at`: a child
/// carried by a group that is coming in or going moves as part of the group's move.
fn carried(ancestors: &[&Layer], at: Time, duration: Time) -> bool {
    ancestors.iter().any(|p| {
        let t = at - p.start;
        let length = p.end(duration) - p.start;
        !shown(p, t, length, None) || moving_spans(p).iter().any(|&(a, b)| a <= t && t <= b)
    })
}

/// Dead stops, hard starts and one-frame jumps: read from each keyed move's easing, its
/// distance and its time, so they are found before anything is rendered.
fn curve_faults(project: &Project, comp: &Composition) -> Vec<CraftFinding> {
    let mut found = Vec::new();
    let frame = project
        .main_format()
        .map(|f| (f64::from(f.width), f64::from(f.height)));
    collect_curve_faults(project, comp, 0, Time::ZERO, frame, &mut found);
    found.sort_by_key(|f| f.at);
    let mut out = Vec::new();
    for kind in [CraftKind::Pop, CraftKind::DeadStop, CraftKind::HardStart] {
        let of_kind: Vec<CraftFinding> = found.iter().filter(|f| f.kind == kind).cloned().collect();
        let more = of_kind.len().saturating_sub(PER_KIND);
        let mut kept: Vec<CraftFinding> = of_kind.into_iter().take(PER_KIND).collect();
        if more > 0
            && let Some(last) = kept.last_mut()
        {
            last.detail.push_str(&format!(" {more} more like it."));
        }
        out.extend(kept);
    }
    out
}

fn collect_curve_faults(
    project: &Project,
    comp: &Composition,
    depth: usize,
    offset: Time,
    frame: Option<(f64, f64)>,
    out: &mut Vec<CraftFinding>,
) {
    for layer in comp.layers.iter().filter(|l| !l.hidden) {
        let up = ancestors(comp, layer);
        let shown = |t: Time, length: Time| {
            shown(layer, t, length, frame)
                && !up.iter().any(|p| {
                    let pt = layer.start + t - p.start;
                    !shown(p, pt, p.end(comp.duration) - p.start, None)
                })
        };
        let carried = |t: Time| carried(&up, layer.start + t, comp.duration);
        // Where the layer is thrown a long way at full speed (where a parent's coordinates
        // keep the frame's edge from being measured): it is leaving, and its turn and scale
        // end there with it.
        let tracks = tracks(layer);
        let throws: Vec<Time> = tracks
            .iter()
            .filter(|track| track.name == "position" && !up.is_empty())
            .flat_map(|track| {
                track.keys.windows(2).filter_map(|w| {
                    let ((_, a, ease), (t1, b, _)) = (w[0], w[1]);
                    let shape = curve(&ease);
                    (shape.end >= 0.9 * shape.peak
                        && frame.is_some_and(|(fw, fh)| (track.px)(a, b) >= 0.4 * fw.max(fh)))
                    .then_some(t1)
                })
            })
            .collect();
        let thrown = |t: Time| {
            throws
                .iter()
                .any(|&w| (w - t).as_secs_f64().abs() <= FRAME_SECS + 1e-6)
        };
        if matches!(layer.kind, LayerKind::Audio(_)) {
            continue;
        }
        let length = layer.end(comp.duration) - layer.start;
        let at = |t: Time| offset + layer.start + t;
        for track in &tracks {
            let keys = &track.keys;
            for i in 0..keys.len().saturating_sub(1) {
                let ((t0, a, ease), (t1, b, _)) = (keys[i], keys[i + 1]);
                let px = (track.px)(a, b);
                if px < VISIBLE_MOVE_PX || t1 <= t0 || matches!(ease, crate::easing::Easing::Hold) {
                    continue;
                }
                let secs = (t1 - t0).as_secs_f64();
                let what = format!("{} {}", layer.id, track.name);
                // Whether the value holds before this segment and after it (the layer sat at
                // its first key, or stays at its last).
                let holds_before = |rest: Time| {
                    if i == 0 {
                        t0 >= rest
                    } else {
                        let (tp, p, _) = keys[i - 1];
                        (track.px)(p, a) < 0.5 && t0 - tp >= rest
                    }
                };
                let holds_after = |rest: Time| match keys.get(i + 2) {
                    None => true,
                    Some(&(tn, n, _)) => (track.px)(b, n) < 0.5 && tn - t1 >= rest,
                };
                if secs <= FRAME_SECS + 1e-6 {
                    // Keys a frame apart in a run of them (a tracked path, a script's keys)
                    // are a path, not a jump: a jump has no key as close on either side.
                    let close = Time::from_secs_f64(2.0 * FRAME_SECS);
                    let alone = (i == 0 || t0 - keys[i - 1].0 > close)
                        && keys.get(i + 2).is_none_or(|n| n.0 - t1 > close);
                    if alone && shown(t0, length) {
                        out.push(CraftFinding {
                            kind: CraftKind::Pop,
                            at: at(t0),
                            to: at(t1),
                            layers: vec![layer.id.0.clone()],
                            detail: format!(
                                "{what} changes by {px:.0}px in {:.0}ms at {}: one frame, so it reads as a glitch, not a move.",
                                secs * 1000.0,
                                at(t0).rounded_to_ms()
                            ),
                            fix: "Spread it over at least 4 frames with a spring (spring(1, 180, 14) for a pop) or easeInOutCubic, or make it a deliberate cut: \"hold\" easing on the key before, on a beat.".into(),
                        });
                    }
                    continue;
                }
                let shape = curve(&ease);
                let px_per_frame = |share: f64| share * px / secs * FRAME_SECS;
                // From rest: the value was held (or the layer sat at its first key) long
                // enough to read as still, and the viewer saw it.
                // A pulse (out and straight back, as a tap or a beat accent) is meant to hit
                // hard; a move that ends out of sight is a way out, and one its group carries
                // is the group's move.
                let pulse = keys.get(i + 2).is_some_and(|&(tn, n, _)| {
                    (track.px)(a, n) < 0.5 && tn - t0 <= Time::from_millis(600)
                });
                if holds_before(REST)
                    && !pulse
                    && !carried(t0)
                    && shown(t0 - Time::from_secs_f64(FRAME_SECS), length)
                    && shown(t0, length)
                    && shown(t1, length)
                    && shape.start >= 0.5 * shape.peak
                    && px_per_frame(shape.start) >= JOLT_PX_PER_FRAME
                {
                    out.push(CraftFinding {
                        kind: CraftKind::HardStart,
                        at: at(t0),
                        to: at(t1),
                        layers: vec![layer.id.0.clone()],
                        detail: format!(
                            "{what} is still, then moves at {:.0}px a frame from its first frame at {} ({ease}): a jolt out of rest.",
                            px_per_frame(shape.start),
                            at(t0).rounded_to_ms()
                        ),
                        fix: "Ease out of the hold: easeInOutCubic or easeInOutSine for a move from rest, or a spring for a pop (easeOut is for entrances that arrive from off screen or from invisible).".into(),
                    });
                }
                // To rest: the value is held after it (or it is the last key) while the
                // layer stays on screen; a fast exit that leaves the frame is not a stop.
                let stays = t1 + REST < length
                    && !thrown(t1)
                    && !carried(t1)
                    && shown(t1, length)
                    && shown(t1 + REST, length);
                // The way back of a pulse (out and straight back to where it was, a beat or a
                // tap) snaps back as hard as it went out.
                let pulse_back = i > 0 && {
                    let (tp, p, _) = keys[i - 1];
                    (track.px)(p, b) < 0.5 && t1 - tp <= Time::from_millis(600)
                };
                if holds_after(REST)
                    && stays
                    && !pulse_back
                    && shape.end >= 0.5 * shape.peak
                    && px_per_frame(shape.end) >= JOLT_PX_PER_FRAME
                {
                    let how = format!(
                        "still moving at {:.0}px a frame on its last frame",
                        px_per_frame(shape.end)
                    );
                    out.push(CraftFinding {
                        kind: CraftKind::DeadStop,
                        at: at(t1),
                        to: at(t1),
                        layers: vec![layer.id.0.clone()],
                        detail: format!(
                            "{what} stops dead at {} ({ease}, {how}).",
                            at(t1).rounded_to_ms()
                        ),
                        fix: "Land it with a tail: an ease out (easeOutCubic, easeOutExpo over 0.3s or more), easeInOutCubic, or a spring. easeIn and linear are for things that leave the frame.".into(),
                    });
                }
            }
        }
        if let LayerKind::Precomp(p) = &layer.kind
            && (p.speed - 1.0).abs() < 1e-9
            && !p.looping
            && let Some(inner) = project.composition(&p.comp).filter(|_| depth < 8)
        {
            collect_curve_faults(
                project,
                inner,
                depth + 1,
                offset + layer.start - p.in_point,
                None,
                out,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// The habits of the whole video
// ---------------------------------------------------------------------------

/// How one layer comes in or goes: a signature to compare ("text rise_by_word", "fade
/// transition", "opacity+position easeOutCubic") and whether it is soft (a fade or a blur).
struct Change {
    layer: String,
    entrance: bool,
    signature: String,
    soft: bool,
}

/// The entrances and exits of `comp`'s layers. A layer already there at the start that does
/// not move in is not an entrance; one that simply appears later is a cut, which is never
/// counted against a video.
fn changes(comp: &Composition) -> Vec<Change> {
    let mut out = Vec::new();
    for layer in &comp.layers {
        if layer.hidden || matches!(layer.kind, LayerKind::Audio(_) | LayerKind::Null) {
            continue;
        }
        let id = layer.id.0.clone();
        let mut pushed_in = false;
        if let LayerKind::Text(text) = &layer.kind {
            if let Some((preset, _)) = preset_of(&text.animators) {
                let entrance = !preset.name.contains("out");
                out.push(Change {
                    layer: id.clone(),
                    entrance,
                    signature: format!("text {}", preset.name),
                    soft: soft_preset(preset.name),
                });
                pushed_in |= entrance;
            } else if let Some(a) = text.animators.first() {
                let entrance = a.direction == crate::text_anim::TextDirection::In;
                let soft = a.from.position.is_none()
                    && a.from.scale.is_none()
                    && a.from.rotation.is_none();
                out.push(Change {
                    layer: id.clone(),
                    entrance,
                    signature: format!("text by {:?} {}", a.unit, a.ease).to_lowercase(),
                    soft,
                });
                pushed_in |= entrance;
            }
        }
        if !pushed_in {
            if let Some(t) = &layer.transition_in {
                out.push(Change {
                    layer: id.clone(),
                    entrance: true,
                    signature: format!("{} transition", t.kind.id()),
                    soft: soft_transition(t.kind),
                });
            } else if let Some(sig) = keyed_entrance(layer) {
                out.push(Change {
                    layer: id.clone(),
                    entrance: true,
                    soft: sig.starts_with("opacity ") || sig.starts_with("blur"),
                    signature: sig,
                });
            }
        }
        if let Some(t) = &layer.transition_out {
            out.push(Change {
                layer: id,
                entrance: false,
                signature: format!("{} transition", t.kind.id()),
                soft: soft_transition(t.kind),
            });
        }
    }
    out
}

fn soft_preset(name: &str) -> bool {
    name.starts_with("fade") || name.starts_with("blur") || name.starts_with("glow")
}

fn soft_transition(kind: TransitionKind) -> bool {
    matches!(kind, TransitionKind::Fade | TransitionKind::Blur)
}

/// The properties a layer animates in its first 150 ms and the easing they start with:
/// "opacity+position easeOutCubic". None when nothing starts moving then.
fn keyed_entrance(layer: &Layer) -> Option<String> {
    let tree = LayerTree::of(layer);
    let mut moved = Vec::new();
    let mut ease = None;
    for (path, property) in properties(tree.json()) {
        let keys = keys_of(property);
        let starts = keys
            .windows(2)
            .next()
            .filter(|pair| pair[0].0 <= Time::from_millis(150) && pair[0].1 != pair[1].1);
        if let Some(pair) = starts {
            let name = match path.as_str() {
                "opacity" => "opacity",
                "transform.position" => "position",
                "transform.scale" => "scale",
                "transform.rotation" => "rotation",
                p if p.contains("blur") => "blur",
                _ => "other",
            };
            if !moved.contains(&name) {
                moved.push(name);
            }
            ease.get_or_insert_with(|| pair[0].2.clone());
        }
    }
    moved.sort_unstable();
    (!moved.is_empty()).then(|| format!("{} {}", moved.join("+"), ease.unwrap_or_default()))
}

fn repeated_entrance(changes: &[Change]) -> Option<CraftFinding> {
    // Copies of one element (day-1 … day-66, a wall of cards) that come in the same way are
    // one gesture, a stagger, not a habit: a set of COPIES or more counts as one entrance.
    const COPIES: usize = 5;
    let stem = |id: &str| {
        let bare = id.trim_end_matches(|c: char| c.is_ascii_digit());
        (bare.len() < id.len()).then(|| bare.trim_end_matches(['-', '_', ' ']).to_string())
    };
    let mut sets = BTreeMap::<(String, &str), usize>::new();
    for c in changes.iter().filter(|c| c.entrance) {
        if let Some(stem) = stem(&c.layer) {
            *sets.entry((stem, c.signature.as_str())).or_default() += 1;
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let entrances: Vec<&Change> = changes
        .iter()
        .filter(|c| c.entrance)
        .filter(|c| match stem(&c.layer) {
            Some(stem) if sets[&(stem.clone(), c.signature.as_str())] >= COPIES => {
                seen.insert((stem, c.signature.clone()))
            }
            _ => true,
        })
        .collect();
    if entrances.len() < 4 {
        return None;
    }
    let mut counts = BTreeMap::<&str, Vec<&str>>::new();
    for c in &entrances {
        counts.entry(&c.signature).or_default().push(&c.layer);
    }
    let (signature, layers) = counts.into_iter().max_by_key(|(_, l)| l.len())?;
    let share = layers.len() as f64 / entrances.len() as f64;
    (share >= 0.6).then(|| CraftFinding {
        kind: CraftKind::RepeatedEntrance,
        at: Time::ZERO,
        to: Time::ZERO,
        layers: layers.iter().map(|s| s.to_string()).collect(),
        detail: format!(
            "{} of {} entrances are \"{signature}\".",
            layers.len(),
            entrances.len()
        ),
        fix: "Give each beat its own way in, chosen by what the element is: the hero grows out of the previous scene's shape, a word rises out of a mask line, an icon springs from zero with overshoot, a number counts, a card pushes the last one out. Keep the brand's easing and timing; vary the move.".into(),
    })
}

fn soft_changes(changes: &[Change]) -> Option<CraftFinding> {
    if changes.len() < 3 {
        return None;
    }
    let soft: Vec<&Change> = changes.iter().filter(|c| c.soft).collect();
    let share = soft.len() as f64 / changes.len() as f64;
    (share >= 0.6).then(|| CraftFinding {
        kind: CraftKind::SoftChanges,
        at: Time::ZERO,
        to: Time::ZERO,
        layers: soft.iter().map(|c| c.layer.clone()).take(8).collect(),
        detail: format!(
            "{} of {} entrances and exits are fades or blurs.",
            soft.len(),
            changes.len()
        ),
        fix: "Make changes physical: a shape that floods the frame and contracts into the next scene, a mask that wipes the text on, a push, a morph (rect size and radius from a pill to a card), or a hard cut on the beat. Keep fades for the rare moment that should feel soft.".into(),
    })
}

fn one_easing(comp: &Composition) -> Option<CraftFinding> {
    let mut eases = BTreeMap::<String, usize>::new();
    for layer in comp.layers.iter().filter(|l| !l.hidden) {
        let tree = LayerTree::of(layer);
        for (_, property) in properties(tree.json()) {
            let keys = keys_of(property);
            for pair in keys.windows(2) {
                if pair[0].1 != pair[1].1 {
                    *eases.entry(pair[0].2.clone()).or_default() += 1;
                }
            }
        }
        if let LayerKind::Text(text) = &layer.kind {
            for a in &text.animators {
                *eases.entry(a.ease.to_string()).or_default() += 1;
            }
        }
        for t in [&layer.transition_in, &layer.transition_out]
            .into_iter()
            .flatten()
        {
            let ease = t
                .ease
                .as_ref()
                .map_or("easeInOutCubic".into(), |e| e.to_string());
            *eases.entry(ease).or_default() += 1;
        }
    }
    let total: usize = eases.values().sum();
    let (ease, count) = eases.into_iter().max_by_key(|(_, n)| *n)?;
    if total < 8 || (count as f64) < 0.85 * total as f64 {
        return None;
    }
    let detail = format!("{count} of {total} moves use {ease}.");
    let fix = if ease == "linear" {
        "Linear moves read as mechanical: ease in and out (easeOutCubic for arrivals, easeInCubic for exits), and a spring with overshoot for things that pop (spring(1, 180, 14)).".to_string()
    } else {
        format!(
            "Keep {ease} as the brand's base, but give weight with contrast: a spring with overshoot (spring(1, 180, 14)) for pops and arrivals, a fast easeInCubic for things leaving, a slow easeInOutSine for drifts and pushes, a hold for hard cuts."
        )
    };
    Some(CraftFinding {
        kind: CraftKind::OneEasing,
        at: Time::ZERO,
        to: Time::ZERO,
        layers: Vec::new(),
        detail,
        fix,
    })
}

// ---------------------------------------------------------------------------
// Banned moves
// ---------------------------------------------------------------------------

/// What a banned item matches in the document.
#[derive(Clone, Copy, PartialEq)]
enum Move {
    Fade,
    Blur,
    Glow,
    Particles,
    Typewriter,
    Slide,
    Zoom,
    Wipe,
}

/// The moves an item of a Banned line names ("crossfades", "blur-ins", "anything glowing").
fn moves_named(item: &str) -> Vec<Move> {
    let item = item.to_lowercase();
    let mut out = Vec::new();
    for (word, m) in [
        ("fade", Move::Fade),
        ("dissolve", Move::Fade),
        ("blur", Move::Blur),
        ("glow", Move::Glow),
        ("neon", Move::Glow),
        ("particle", Move::Particles),
        ("confetti", Move::Particles),
        ("sparkle", Move::Particles),
        ("typewriter", Move::Typewriter),
        ("typing effect", Move::Typewriter),
        ("slide", Move::Slide),
        ("zoom", Move::Zoom),
        ("wipe", Move::Wipe),
    ] {
        if item.contains(word) && !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// The item of a Banned list that rules out transitions of `kind` ("crossfades" rules out
/// fade, "slides" every slide).
pub fn banning(items: &[String], kind: TransitionKind) -> Option<&String> {
    items
        .iter()
        .find(|item| moves_named(item).iter().any(|&m| transition_is(kind, m)))
}

fn transition_is(kind: TransitionKind, m: Move) -> bool {
    use TransitionKind::*;
    match m {
        Move::Fade => kind == Fade,
        Move::Blur => kind == Blur,
        Move::Slide => matches!(kind, SlideLeft | SlideRight | SlideUp | SlideDown),
        Move::Zoom => matches!(kind, ZoomIn | ZoomOut),
        Move::Wipe => matches!(kind, WipeLeft | WipeRight | WipeUp | WipeDown),
        _ => false,
    }
}

/// Whether `layer` uses move `m` itself (not its children).
fn uses(layer: &Layer, m: Move) -> bool {
    let transitions = [&layer.transition_in, &layer.transition_out]
        .into_iter()
        .flatten()
        .any(|t| transition_is(t.kind, m));
    if transitions {
        return true;
    }
    match (&layer.kind, m) {
        (LayerKind::Particles(_), Move::Particles) => return true,
        (LayerKind::Text(text), _) => {
            if let Some((preset, _)) = preset_of(&text.animators) {
                let hit = match m {
                    Move::Fade => preset.name.starts_with("fade"),
                    Move::Blur => preset.name.starts_with("blur"),
                    Move::Glow => preset.name.starts_with("glow"),
                    Move::Typewriter => preset.name == "typewriter",
                    _ => false,
                };
                if hit {
                    return true;
                }
            } else if m == Move::Blur && text.animators.iter().any(|a| a.from.blur.is_some()) {
                return true;
            }
        }
        _ => {}
    }
    if m == Move::Glow {
        return layer
            .effects
            .iter()
            .any(|e| e.enabled && matches!(e.kind, crate::effects::EffectKind::Glow { .. }));
    }
    if m == Move::Blur {
        // A blur effect whose amount animates is a blur-in or a blur-out.
        let tree = LayerTree::of(layer);
        return properties(tree.json())
            .iter()
            .any(|(path, _)| path.starts_with("effects.") && path.contains("radius"))
            && layer
                .effects
                .iter()
                .any(|e| matches!(e.kind, crate::effects::EffectKind::Blur { .. }));
    }
    false
}

fn banned(project: &Project, comp: &Composition, items: &[String]) -> Vec<CraftFinding> {
    let mut out = Vec::new();
    for item in items {
        let moves = moves_named(item);
        if moves.is_empty() {
            continue;
        }
        // "glows on text" bans a glow on words, not on a shape.
        let lower = item.to_lowercase();
        let ban = Ban {
            moves,
            text_only: ["text", "type", "word", "letter", "title", "headline"]
                .iter()
                .any(|w| lower.contains(w)),
        };
        let mut layers = Vec::new();
        let mut first = None::<Time>;
        collect_banned(project, comp, &ban, 0, Time::ZERO, &mut layers, &mut first);
        if !layers.is_empty() {
            let at = first.unwrap_or(Time::ZERO);
            out.push(CraftFinding {
                kind: CraftKind::BannedMove,
                at,
                to: at,
                detail: format!(
                    "The brief bans \"{item}\", and {} use it: {}.",
                    layers.len(),
                    layers.join(", ")
                ),
                layers,
                fix: "Replace it with a move the direction allows (see the brief's Idea and Look), or take the item off the Banned line if it was banned by mistake.".into(),
            });
        }
    }
    out
}

/// The moves a Banned item rules out, and whether only on text.
struct Ban {
    moves: Vec<Move>,
    text_only: bool,
}

fn collect_banned(
    project: &Project,
    comp: &Composition,
    ban: &Ban,
    depth: usize,
    offset: Time,
    layers: &mut Vec<String>,
    first: &mut Option<Time>,
) {
    for layer in comp.layers.iter().filter(|l| !l.hidden) {
        let applies = !ban.text_only || matches!(layer.kind, LayerKind::Text(_));
        if applies && ban.moves.iter().any(|&m| uses(layer, m)) {
            layers.push(layer.id.0.clone());
            let at = offset + layer.start;
            *first = Some(first.map_or(at, |f| f.min(at)));
        }
        if let LayerKind::Precomp(p) = &layer.kind
            && let Some(inner) = project.composition(&p.comp).filter(|_| depth < 8)
        {
            collect_banned(
                project,
                inner,
                ban,
                depth + 1,
                offset + layer.start,
                layers,
                first,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(layers: serde_json::Value, duration: &str) -> Project {
        serde_json::from_value(serde_json::json!({
            "schema_version": crate::SCHEMA_VERSION,
            "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "duration": duration, "layers": layers}]
        }))
        .expect("test project")
    }

    fn kinds(p: &Project, options: &CraftOptions) -> Vec<&'static str> {
        review(p, p.main_composition().unwrap(), options)
            .iter()
            .map(|f| f.kind.id())
            .collect()
    }

    #[test]
    fn a_title_that_sits_still_for_three_seconds_is_a_frozen_stretch() {
        let p = project(
            serde_json::json!([
                {"id": "title", "kind": "text", "size": 80, "text": "Hello",
                 "opacity": {"keyframes": [{"t": "0s", "v": 0}, {"t": "0.5s", "v": 1}]}},
                {"id": "cta", "kind": "text", "size": 80, "text": "Go", "start": "3.5s"}
            ]),
            "5s",
        );
        let found = review(&p, p.main_composition().unwrap(), &CraftOptions::default());
        let still = found
            .iter()
            .find(|f| f.kind == CraftKind::Still)
            .expect("a still");
        assert_eq!(still.at, Time::from_millis(500));
        assert_eq!(still.to, Time::from_millis(3500));
        assert!(still.layers.contains(&"title".to_string()));
    }

    #[test]
    fn a_big_title_held_while_only_a_label_moves_is_a_static_frame() {
        let label = serde_json::json!({"id": "label", "kind": "text", "size": 24, "text": "09:41",
            "opacity": {"keyframes": [{"t": "0s", "v": 0}, {"t": "4s", "v": 1}]}});
        let held = project(
            serde_json::json!([
                {"id": "title", "kind": "text", "size": 140, "text": "Hello"},
                label,
                {"id": "cta", "kind": "text", "size": 140, "text": "Go", "start": "4s"}
            ]),
            "6s",
        );
        let found = review(
            &held,
            held.main_composition().unwrap(),
            &CraftOptions::default(),
        );
        assert!(
            !found.iter().any(|f| f.kind == CraftKind::Still),
            "{found:?}"
        );
        let frame = found
            .iter()
            .find(|f| f.kind == CraftKind::StaticFrame)
            .expect("a static frame");
        assert_eq!((frame.at, frame.to), (Time::ZERO, Time::from_millis(4000)));
        assert_eq!(frame.layers, ["title"]);
        let pushed = project(
            serde_json::json!([
                {"id": "title", "kind": "text", "size": 140, "text": "Hello",
                 "transform": {"scale": {"keyframes": [{"t": "0s", "v": [1, 1]}, {"t": "4s", "v": [1.04, 1.04]}]}}},
                label,
                {"id": "cta", "kind": "text", "size": 140, "text": "Go", "start": "4s"}
            ]),
            "6s",
        );
        assert!(!kinds(&pushed, &CraftOptions::default()).contains(&"static_frame"));
    }

    #[test]
    fn a_group_moving_carries_its_children_out_of_a_static_frame() {
        let p = project(
            serde_json::json!([
                {"id": "scene", "kind": "null",
                 "transform": {"position": {"keyframes": [{"t": "0s", "v": [960, 540]}, {"t": "4s", "v": [900, 540]}]}}},
                {"id": "title", "kind": "text", "size": 140, "text": "Hello", "parent": "scene"},
                {"id": "label", "kind": "text", "size": 24, "text": "09:41",
                 "opacity": {"keyframes": [{"t": "0s", "v": 0}, {"t": "4s", "v": 1}]}},
                {"id": "cta", "kind": "text", "size": 140, "text": "Go", "start": "4s"}
            ]),
            "6s",
        );
        assert!(!kinds(&p, &CraftOptions::default()).contains(&"static_frame"));
    }

    #[test]
    fn a_slow_push_through_the_hold_keeps_it_alive_and_the_end_card_may_hold() {
        let p = project(
            serde_json::json!([
                {"id": "title", "kind": "text", "size": 80, "text": "Hello",
                 "transform": {"scale": {"keyframes": [{"t": "0s", "v": [1, 1]}, {"t": "3.5s", "v": [1.04, 1.04]}]}}},
                {"id": "cta", "kind": "text", "size": 80, "text": "Go", "start": "3.5s"}
            ]),
            "5s",
        );
        assert!(!kinds(&p, &CraftOptions::default()).contains(&"still"));
    }

    #[test]
    fn keyframes_that_hold_the_same_value_are_not_motion() {
        let p = project(
            serde_json::json!([
                {"id": "title", "kind": "text", "size": 80, "text": "Hello",
                 "opacity": {"keyframes": [{"t": "0s", "v": 1}, {"t": "4s", "v": 1}]}}
            ]),
            "4s",
        );
        let options = CraftOptions {
            end_hold: Time::ZERO,
            ..Default::default()
        };
        assert!(kinds(&p, &options).contains(&"still"));
    }

    #[test]
    fn four_titles_rising_the_same_way_are_one_entrance_repeated() {
        let title = |id: &str, start: &str| {
            serde_json::json!({"id": id, "kind": "text", "size": 80, "text": "Fast and private", "start": start,
                "transition_in": "fade",
                "animators": [{"unit": "word", "stagger": "0.08s", "duration": "0.5s",
                    "ease": "easeOutCubic", "from": {"opacity": 0, "position": [0, 40]}, "preset": "rise_by_word"}]})
        };
        let p = project(
            serde_json::json!([
                title("a", "0s"),
                title("b", "1s"),
                title("c", "2s"),
                title("d", "3s")
            ]),
            "4s",
        );
        let found = review(&p, p.main_composition().unwrap(), &CraftOptions::default());
        let repeated = found
            .iter()
            .find(|f| f.kind == CraftKind::RepeatedEntrance)
            .expect("repeated entrance");
        assert_eq!(repeated.layers.len(), 4);
    }

    #[test]
    fn a_wall_of_copies_coming_in_the_same_way_is_one_stagger_not_a_habit() {
        let day = |i: usize| {
            serde_json::json!({"id": format!("day-{i}"), "kind": "shape", "start": format!("{}s", 0.5 + i as f64 * 0.05),
                "shape": {"type": "ellipse", "size": [40, 40]}, "transition_in": "zoom_in"})
        };
        let mut layers: Vec<serde_json::Value> = (1..=12).map(day).collect();
        layers.push(
            serde_json::json!({"id": "title", "kind": "text", "size": 80, "text": "Day 1",
            "start": "1s", "transition_in": "slide_up"}),
        );
        layers.push(
            serde_json::json!({"id": "button", "kind": "shape", "start": "2s",
            "shape": {"type": "rect", "size": [400, 120]}, "transition_in": "wipe_right"}),
        );
        layers.push(
            serde_json::json!({"id": "logo", "kind": "shape", "start": "2.5s",
            "shape": {"type": "ellipse", "size": [80, 80]}, "transition_in": "slide_left"}),
        );
        let p = project(serde_json::Value::Array(layers), "4s");
        let f = found(&p);
        assert!(
            !f.iter().any(|f| f.kind == CraftKind::RepeatedEntrance),
            "{f:?}"
        );
    }

    #[test]
    fn a_ban_on_glowing_text_leaves_a_glowing_shape_alone() {
        let p = project(
            serde_json::json!([
                {"id": "dot", "kind": "shape", "shape": {"type": "ellipse", "size": [30, 30]},
                 "effects": [{"type": "glow"}]},
                {"id": "word", "kind": "text", "size": 80, "text": "Streak",
                 "effects": [{"type": "glow"}]}
            ]),
            "2s",
        );
        let options = CraftOptions {
            banned: vec!["glows on text".into()],
            ..Default::default()
        };
        let found = review(&p, p.main_composition().unwrap(), &options);
        let banned: Vec<_> = found
            .iter()
            .filter(|f| f.kind == CraftKind::BannedMove)
            .collect();
        assert_eq!(banned.len(), 1, "{found:?}");
        assert_eq!(banned[0].layers, ["word"]);
    }

    #[test]
    fn a_heartbeat_that_snaps_out_and_back_does_not_stop_dead() {
        let p = project(
            serde_json::json!([
                {"id": "head", "kind": "shape", "shape": {"type": "ellipse", "size": [30, 30]},
                 "transform": {"position": {"keyframes": [
                     {"t": "0s", "v": [540, 1100]},
                     {"t": "0.6s", "v": [540, 1100]},
                     {"t": "0.65s", "v": [540, 1074]},
                     {"t": "0.7s", "v": [540, 1100]},
                     {"t": "1.2s", "v": [540, 1100]}]}}}
            ]),
            "2s",
        );
        let f = found(&p);
        assert!(
            !f.iter()
                .any(|f| matches!(f.kind, CraftKind::DeadStop | CraftKind::HardStart)),
            "{f:?}"
        );
    }

    #[test]
    fn fades_everywhere_are_soft_changes_and_a_banned_crossfade_is_named() {
        let card = |id: &str, start: &str| {
            serde_json::json!({"id": id, "kind": "shape", "start": start, "duration": "1s",
                "shape": {"type": "rect", "size": [400, 400]},
                "transition_in": "fade", "transition_out": "fade"})
        };
        let p = project(
            serde_json::json!([card("a", "0s"), card("b", "1s"), card("c", "2s")]),
            "3s",
        );
        let options = CraftOptions {
            banned: vec!["crossfades".into(), "3D flips".into()],
            ..Default::default()
        };
        let found = review(&p, p.main_composition().unwrap(), &options);
        assert!(found.iter().any(|f| f.kind == CraftKind::SoftChanges));
        let banned: Vec<_> = found
            .iter()
            .filter(|f| f.kind == CraftKind::BannedMove)
            .collect();
        assert_eq!(banned.len(), 1, "3D flips cannot be read from the document");
        assert_eq!(banned[0].layers, ["a", "b", "c"]);
    }

    #[test]
    fn the_longest_hold_is_read_from_the_rhythm() {
        assert_eq!(
            max_hold("120 BPM, no hold longer than 1s"),
            Some(Time::from_secs_f64(1.0))
        );
        assert_eq!(max_hold("Max hold: 800ms"), Some(Time::from_millis(800)));
        assert_eq!(max_hold("fast cuts on the beat"), None);
    }

    fn found(p: &Project) -> Vec<CraftFinding> {
        review(p, p.main_composition().unwrap(), &CraftOptions::default())
    }

    #[test]
    fn a_linear_move_between_two_holds_starts_with_a_jolt_and_stops_dead() {
        let p = project(
            serde_json::json!([
                {"id": "card", "kind": "shape", "shape": {"type": "rect", "size": [400, 300]},
                 "transform": {"position": {"keyframes": [
                     {"t": "0.5s", "v": [200, 960]},
                     {"t": "1s", "v": [880, 960]}]}}}
            ]),
            "2s",
        );
        let f = found(&p);
        let start = f
            .iter()
            .find(|f| f.kind == CraftKind::HardStart)
            .expect("a hard start");
        assert_eq!(start.at, Time::from_millis(500));
        assert_eq!(start.layers, ["card"]);
        let stop = f
            .iter()
            .find(|f| f.kind == CraftKind::DeadStop)
            .expect("a dead stop");
        assert_eq!(stop.at, Time::from_millis(1000));
        assert!(stop.detail.contains("card position"), "{}", stop.detail);
    }

    #[test]
    fn a_move_eased_in_and_out_and_an_entrance_from_invisible_are_smooth() {
        let p = project(
            serde_json::json!([
                {"id": "card", "kind": "shape", "shape": {"type": "rect", "size": [400, 300]},
                 "transform": {"position": {"keyframes": [
                     {"t": "0.5s", "v": [200, 960], "ease": "easeInOutCubic"},
                     {"t": "1.1s", "v": [880, 960]}]}}},
                // Arrives fast while it fades up, then settles long: how an entrance should land.
                {"id": "title", "kind": "text", "size": 80, "text": "Hello",
                 "opacity": {"keyframes": [{"t": "0s", "v": 0}, {"t": "0.2s", "v": 1}]},
                 "transform": {"position": {"keyframes": [
                     {"t": "0s", "v": [540, 1100], "ease": "easeOutExpo"},
                     {"t": "0.8s", "v": [540, 960]}]}}},
                // Leaves at speed and is gone: an exit, not a stop.
                {"id": "chip", "kind": "shape", "shape": {"type": "rect", "size": [200, 80]},
                 "duration": "1.5s",
                 "transform": {"position": {"keyframes": [
                     {"t": "1.2s", "v": [540, 400], "ease": "easeInCubic"},
                     {"t": "1.5s", "v": [540, -200]}]}}}
            ]),
            "2s",
        );
        let kinds: Vec<_> = found(&p).iter().map(|f| f.kind.id()).collect();
        assert!(
            !kinds
                .iter()
                .any(|k| ["dead_stop", "hard_start", "pop"].contains(k)),
            "{kinds:?}"
        );
    }

    #[test]
    fn the_fixes_the_findings_name_pass_their_own_check() {
        let p = project(
            serde_json::json!([
                // A short move between holds, eased in and out.
                {"id": "chip", "kind": "shape", "shape": {"type": "rect", "size": [200, 80]},
                 "transform": {"position": {"keyframes": [
                     {"t": "0.5s", "v": [200, 400], "ease": "easeInOutSine"},
                     {"t": "0.8s", "v": [600, 400]}]}}},
                // The one-frame pop, spread over four frames on a spring.
                {"id": "badge", "kind": "shape", "shape": {"type": "rect", "size": [200, 200]},
                 "transform": {"scale": {"keyframes": [
                     {"t": "1s", "v": [1, 1], "ease": "spring(1, 180, 14)"},
                     {"t": "1.133s", "v": [1.4, 1.4]}]}}}
            ]),
            "2s",
        );
        let kinds: Vec<_> = found(&p).iter().map(|f| f.kind.id()).collect();
        assert!(
            !kinds
                .iter()
                .any(|k| ["dead_stop", "hard_start", "pop"].contains(k)),
            "{kinds:?}"
        );
    }

    #[test]
    fn a_pop_from_nothing_and_a_slide_in_from_off_screen_are_entrances() {
        let p = project(
            serde_json::json!([
                {"id": "icon", "kind": "shape", "shape": {"type": "ellipse", "size": [200, 200]},
                 "transform": {"scale": {"keyframes": [
                     {"t": "0.4s", "v": [0, 0], "ease": "easeOutBack"},
                     {"t": "0.8s", "v": [1, 1]}]}}},
                {"id": "card", "kind": "shape", "shape": {"type": "rect", "size": [400, 300]},
                 "transform": {"position": {"keyframes": [
                     {"t": "0.3s", "v": [-400, 960], "ease": "easeOutCubic"},
                     {"t": "0.9s", "v": [540, 960]}]}}}
            ]),
            "2s",
        );
        let kinds: Vec<_> = found(&p).iter().map(|f| f.kind.id()).collect();
        assert!(!kinds.contains(&"hard_start"), "{kinds:?}");
    }

    #[test]
    fn keys_on_every_frame_of_a_tracked_path_are_not_pops() {
        let keys: Vec<_> = (0..30)
            .map(|i| serde_json::json!({"t": format!("{}s", i as f64 / 30.0), "v": [100 + i * 20, 500]}))
            .collect();
        let p = project(
            serde_json::json!([
                {"id": "follow", "kind": "shape", "shape": {"type": "rect", "size": [100, 100]},
                 "transform": {"position": {"keyframes": keys}}}
            ]),
            "2s",
        );
        let kinds: Vec<_> = found(&p).iter().map(|f| f.kind.id()).collect();
        assert!(!kinds.contains(&"pop"), "{kinds:?}");
    }

    #[test]
    fn a_jump_within_one_frame_is_a_pop_and_a_hold_easing_is_a_cut() {
        let p = project(
            serde_json::json!([
                {"id": "badge", "kind": "shape", "shape": {"type": "rect", "size": [200, 200]},
                 "transform": {"scale": {"keyframes": [
                     {"t": "1s", "v": [1, 1]},
                     {"t": "1.03s", "v": [1.4, 1.4]}]}}},
                {"id": "cut", "kind": "shape", "shape": {"type": "rect", "size": [200, 200]},
                 "transform": {"position": {"keyframes": [
                     {"t": "1s", "v": [100, 100], "ease": "hold"},
                     {"t": "1.03s", "v": [900, 100]}]}}}
            ]),
            "2s",
        );
        let pops: Vec<_> = found(&p)
            .into_iter()
            .filter(|f| f.kind == CraftKind::Pop)
            .collect();
        assert_eq!(pops.len(), 1);
        assert_eq!(pops[0].layers, ["badge"]);
    }
}
