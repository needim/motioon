//! Transitions: how a layer comes in at its start and goes at its end (a fade, a slide, a
//! zoom, a blur). They are data on the layer (`transition_in`, `transition_out`), applied at
//! the moment drawn on top of its own opacity, position, scale and effects, so its keyframes
//! stay its own and a transition can be changed or taken off in one value.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::effects::{Effect, EffectKind, EffectSpace};
use crate::value::Vec2;
use crate::{Command, Composition, Easing, Layer, LayerId, Property, Time};

/// What a transition does to the layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    Fade,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    ZoomIn,
    ZoomOut,
    Blur,
    WipeLeft,
    WipeRight,
    WipeUp,
    WipeDown,
}

crate::names::named!(all TransitionKind {
    Fade => "fade", "Fade", "Fades from or to nothing.";
    SlideLeft => "slide_left", "Slide left",
        "Moves to the left across the whole frame: comes in from the right edge, goes out past the left.";
    SlideRight => "slide_right", "Slide right",
        "Moves to the right: comes in from the left edge, goes out past the right.";
    SlideUp => "slide_up", "Slide up", "Moves up: comes in from below, goes out past the top.";
    SlideDown => "slide_down", "Slide down",
        "Moves down: comes in from above, goes out past the bottom.";
    ZoomIn => "zoom_in", "Zoom in",
        "Grows while it fades: comes in from smaller, goes out larger (pushing in).";
    ZoomOut => "zoom_out", "Zoom out",
        "Shrinks while it fades: comes in from larger, goes out smaller (pulling back).";
    Blur => "blur", "Blur", "Comes into focus from a blur, or blurs away, while it fades.";
    WipeLeft => "wipe_left", "Wipe left",
        "Revealed or hidden by an edge crossing the frame to the left; it does not move.";
    WipeRight => "wipe_right", "Wipe right", "An edge crossing the frame to the right.";
    WipeUp => "wipe_up", "Wipe up", "An edge crossing the frame upward.";
    WipeDown => "wipe_down", "Wipe down", "An edge crossing the frame downward.";
});

impl TransitionKind {
    /// A kind from how people and agents say it: its id, or "crossfade", "dissolve", "push",
    /// "push_left", "slide", "zoom"… Also reads the design system's transition words ("quick
    /// slides"), by the first word that names one.
    pub fn from_words(words: &str) -> Option<Self> {
        let words = words.trim().to_lowercase().replace(['-', ' '], "_");
        if let Some(k) = Self::from_id(&words) {
            return Some(k);
        }
        let alias = |w: &str| -> Option<Self> {
            Some(match w {
                "crossfade" | "cross_fade" | "dissolve" | "fades" | "fade_through" => Self::Fade,
                "push" | "push_left" | "slide" | "slides" | "swipe" => Self::SlideLeft,
                "push_right" => Self::SlideRight,
                "push_up" => Self::SlideUp,
                "push_down" => Self::SlideDown,
                "zoom" | "zooms" | "scale" => Self::ZoomIn,
                "blurs" | "focus" => Self::Blur,
                "wipe" | "wipes" => Self::WipeLeft,
                w => return Self::from_id(w),
            })
        };
        // A plural ("crossfades", "pushes") names the same kind.
        let alias_or_plural = |w: &str| {
            alias(w)
                .or_else(|| alias(w.strip_suffix("es").unwrap_or(w)))
                .or_else(|| alias(w.strip_suffix('s').unwrap_or(w)))
        };
        alias_or_plural(&words).or_else(|| words.split('_').find_map(alias_or_plural))
    }
}

/// How long a transition takes when none is given: half a second.
pub fn default_duration() -> Time {
    Time::from_millis(500)
}

/// The longest transition: longer is a slow animation, made with keyframes.
pub const MAX_DURATION: f64 = 10.0;

/// How far a zoom goes: from (in) or to (out) this much smaller or larger.
const ZOOM: f64 = 0.2;

/// How blurred a blur transition is at its far end, in canvas pixels.
const BLUR_RADIUS: f64 = 40.0;

/// A layer's transition in or out.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Transition {
    pub kind: TransitionKind,
    /// How long it takes: from the layer's start (in) or up to its end (out).
    pub duration: Time,
    /// How it moves over that time; `easeInOutCubic` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Easing>,
}

/// A kind alone (`"fade"`) is that kind for [`default_duration`].
impl<'de> Deserialize<'de> for Transition {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Full {
            kind: String,
            #[serde(default)]
            duration: Option<Time>,
            #[serde(default)]
            ease: Option<Easing>,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Kind(String),
            Full(Full),
        }
        let repr = Repr::deserialize(d).map_err(|_| {
            D::Error::custom(format!(
                "a transition is a kind (\"fade\") or {{\"kind\", \"duration\"?, \"ease\"?}}; kinds: {}",
                TransitionKind::options()
            ))
        })?;
        let (kind, duration, ease) = match repr {
            Repr::Kind(k) => (k, None, None),
            Repr::Full(f) => (f.kind, f.duration, f.ease),
        };
        let kind = TransitionKind::from_id(&kind).ok_or_else(|| {
            D::Error::custom(format!(
                "unknown transition kind '{kind}'. Options: {}",
                TransitionKind::options()
            ))
        })?;
        Ok(Transition {
            kind,
            duration: duration.unwrap_or_else(default_duration),
            ease,
        })
    }
}

impl Transition {
    pub fn new(kind: TransitionKind, duration: Time) -> Self {
        Self {
            kind,
            duration,
            ease: None,
        }
    }

    fn eased(&self, u: f64) -> f64 {
        let ease = self
            .ease
            .unwrap_or_else(|| "easeInOutCubic".parse().expect("a preset"));
        ease.apply(u.clamp(0.0, 1.0))
    }

    /// "fade 0.5s", as an agent reads it.
    pub fn describe(&self) -> String {
        format!("{} {}", self.kind.id(), self.duration)
    }
}

/// How far into its transitions a layer is at `t`: `(in, out)`, each 0 at the far end of the
/// transition (not yet come in / gone) to 1 at rest; `None` outside it.
pub fn progress(layer: &Layer, t: Time, comp_duration: Time) -> (Option<f64>, Option<f64>) {
    let span = |tr: &Transition, into: Time| {
        let d = tr.duration.as_secs_f64();
        let u = into.as_secs_f64() / d;
        (d > 0.0 && (0.0..1.0).contains(&u)).then(|| tr.eased(u))
    };
    let local = t - layer.start;
    let to_end = layer.end(comp_duration) - t;
    (
        layer.transition_in.as_ref().and_then(|tr| span(tr, local)),
        layer
            .transition_out
            .as_ref()
            .and_then(|tr| span(tr, to_end)),
    )
}

/// Is the layer in one of its transitions at `t` (on its way in or out, so not where it
/// rests)?
pub fn moving(layer: &Layer, t: Time, comp_duration: Time) -> bool {
    let (a, b) = progress(layer, t, comp_duration);
    a.is_some() || b.is_some()
}

/// Is the layer, or a parent of it, in a transition at `t`? A child moves with its parent.
pub fn carried(comp: &Composition, layer: &Layer, t: Time) -> bool {
    let mut at = Some(layer);
    for _ in 0..=crate::MAX_PARENT_DEPTH {
        let Some(l) = at else {
            return false;
        };
        if moving(l, t, comp.duration) {
            return true;
        }
        at = l.parent.as_ref().and_then(|p| comp.layer(p));
    }
    false
}

/// `comp` at `t` with each layer's transitions applied to its opacity, position, scale and
/// effects. `frame` is the canvas's size, which a slide crosses. Borrowed when no layer is in
/// a transition at `t`.
pub fn apply<'c>(comp: Cow<'c, Composition>, t: Time, frame: Vec2) -> Cow<'c, Composition> {
    let active = |l: &Layer| moving(l, t, comp.duration);
    if !comp.layers.iter().any(active) {
        return comp;
    }
    let mut comp = comp.into_owned();
    let duration = comp.duration;
    for layer in &mut comp.layers {
        let (pin, pout) = progress(layer, t, duration);
        if let (Some(tr), Some(p)) = (layer.transition_in.clone(), pin) {
            shape(layer, &tr, p, true, frame);
        }
        if let (Some(tr), Some(p)) = (layer.transition_out.clone(), pout) {
            shape(layer, &tr, p, false, frame);
        }
    }
    Cow::Owned(comp)
}

/// Applies one transition `p` of the way to rest (`incoming`: its in, else its out).
fn shape(layer: &mut Layer, tr: &Transition, p: f64, incoming: bool, frame: Vec2) {
    let away = 1.0 - p;
    let slide = |dir: Vec2, extent: f64| {
        // Coming in, it starts one frame back against its direction; going out, it ends one
        // frame on along it.
        let sign = if incoming { -1.0 } else { 1.0 };
        Vec2::new(dir.x * extent * away * sign, dir.y * extent * away * sign)
    };
    match tr.kind {
        TransitionKind::Fade => scale_opacity(layer, p),
        TransitionKind::SlideLeft => offset(layer, slide(Vec2::new(-1.0, 0.0), frame.x)),
        TransitionKind::SlideRight => offset(layer, slide(Vec2::new(1.0, 0.0), frame.x)),
        TransitionKind::SlideUp => offset(layer, slide(Vec2::new(0.0, -1.0), frame.y)),
        TransitionKind::SlideDown => offset(layer, slide(Vec2::new(0.0, 1.0), frame.y)),
        TransitionKind::ZoomIn | TransitionKind::ZoomOut => {
            // Zooming in, it grows: from smaller coming in, to larger going out.
            let grows = tr.kind == TransitionKind::ZoomIn;
            let factor = if grows == incoming {
                1.0 - ZOOM * away
            } else {
                1.0 + ZOOM * away
            };
            map_property(&mut layer.transform.scale, |v| {
                Vec2::new(v.x * factor, v.y * factor)
            });
            scale_opacity(layer, p);
        }
        // A wipe moves nothing: the renderer clips the layer ([`wipe_clip`]).
        TransitionKind::WipeLeft
        | TransitionKind::WipeRight
        | TransitionKind::WipeUp
        | TransitionKind::WipeDown => {}
        TransitionKind::Blur => {
            if away > 0.0 {
                layer.effects.push(Effect {
                    kind: EffectKind::Blur {
                        radius: Property::Static(BLUR_RADIUS * away),
                    },
                    enabled: true,
                    start: None,
                    end: None,
                    space: EffectSpace::Canvas,
                });
            }
            scale_opacity(layer, p);
        }
    }
}

/// The part of the canvas (`frame` wide and high, from its top-left) a layer in a wipe shows
/// at `t`: left, top, right, bottom. `None` when no wipe is under way, so it is not clipped.
pub fn wipe_clip(layer: &Layer, t: Time, comp_duration: Time, frame: Vec2) -> Option<[f64; 4]> {
    let (pin, pout) = progress(layer, t, comp_duration);
    let mut rect = [0.0, 0.0, frame.x, frame.y];
    let mut any = false;
    for (tr, p, incoming) in [
        (layer.transition_in.as_ref(), pin, true),
        (layer.transition_out.as_ref(), pout, false),
    ] {
        let (Some(tr), Some(p)) = (tr, p) else {
            continue;
        };
        // The edge moves in the wipe's direction: coming in, the shown part grows behind
        // it; going out, the shown part is what is still ahead of it.
        let (w, h) = (frame.x, frame.y);
        let part = match (tr.kind, incoming) {
            (TransitionKind::WipeLeft, true) => [w * (1.0 - p), 0.0, w, h],
            (TransitionKind::WipeLeft, false) => [0.0, 0.0, w * p, h],
            (TransitionKind::WipeRight, true) => [0.0, 0.0, w * p, h],
            (TransitionKind::WipeRight, false) => [w * (1.0 - p), 0.0, w, h],
            (TransitionKind::WipeUp, true) => [0.0, h * (1.0 - p), w, h],
            (TransitionKind::WipeUp, false) => [0.0, 0.0, w, h * p],
            (TransitionKind::WipeDown, true) => [0.0, 0.0, w, h * p],
            (TransitionKind::WipeDown, false) => [0.0, h * (1.0 - p), w, h],
            _ => continue,
        };
        any = true;
        rect = [
            rect[0].max(part[0]),
            rect[1].max(part[1]),
            rect[2].min(part[2]),
            rect[3].min(part[3]),
        ];
    }
    any.then_some(rect)
}

fn scale_opacity(layer: &mut Layer, by: f64) {
    map_property(&mut layer.opacity, |v| v * by);
}

fn offset(layer: &mut Layer, by: Vec2) {
    map_property(&mut layer.transform.position, |v| {
        Vec2::new(v.x + by.x, v.y + by.y)
    });
}

/// Changes every value of `p`: its keyframes keep their times and easings, so the layer's own
/// animation goes on under the transition.
fn map_property<T: Clone>(p: &mut Property<T>, f: impl Fn(&T) -> T) {
    match p {
        Property::Static(v) => *v = f(v),
        Property::Animated { keyframes } => {
            for k in keyframes {
                k.v = f(&k.v);
            }
        }
        Property::Bound { .. } => {}
    }
}

/// A transition at a cut: what goes, what comes and how ([`at_cut`]).
pub struct Cut {
    pub comp: crate::CompId,
    /// Where the cut is: the outgoing layers end here and the incoming ones start.
    pub at: Time,
    pub kind: TransitionKind,
    pub duration: Time,
    pub ease: Option<Easing>,
    /// The layers that go; when absent, the composition's top-level layers ending at `at`.
    pub outgoing: Option<Vec<LayerId>>,
    /// The layers that come; when absent, the top-level layers starting at `at`.
    pub incoming: Option<Vec<LayerId>>,
}

/// What [`at_cut`] did, in words an agent reads.
pub struct CutEdit {
    pub commands: Vec<Command>,
    pub said: String,
}

/// How close to the cut a layer's end or start must be to count as at it: under half a frame
/// at 30 fps.
const AT_CUT: f64 = 0.017;

/// Is `layer` a child of `ancestor`, or a child of one of its children…?
fn descends_from(comp: &Composition, layer: &Layer, ancestor: &LayerId) -> bool {
    let mut parent = layer.parent.as_ref();
    for _ in 0..crate::MAX_PARENT_DEPTH {
        match parent {
            Some(p) if p == ancestor => return true,
            Some(p) => parent = comp.layer(p).and_then(|l| l.parent.as_ref()),
            None => return false,
        }
    }
    false
}

/// A transition at a cut, as layer edits (one undo step): the incoming layers get the
/// transition in, and the outgoing ones run `duration` longer, past the cut, and get the
/// transition out over that time, so both are seen while it plays. A crossfade fades only the
/// layers on top, so what is under them stays whole and nothing dims through. Sounds of
/// clips at the cut fade out and in over the same time (unless they already fade). At the
/// composition's start only layers come in; at its end only layers go, ending at the cut.
pub fn at_cut(project: &crate::Project, cut: &Cut) -> Result<CutEdit, String> {
    let comp = project
        .composition(&cut.comp)
        .ok_or_else(|| format!("no composition '{}'", cut.comp))?;
    let d = cut.duration.as_secs_f64();
    if !(d > 0.0 && d <= MAX_DURATION) {
        return Err(format!(
            "duration {} must be more than 0 and at most {MAX_DURATION} seconds (0.3 to 0.8 is usual)",
            cut.duration
        ));
    }
    let at = cut.at.as_secs_f64();
    let end = comp.duration.as_secs_f64();
    if !(0.0..=end + AT_CUT).contains(&at) {
        return Err(format!(
            "{} is outside {}, which is {} long",
            cut.at, comp.id, comp.duration
        ));
    }
    let near = |t: Time| (t.as_secs_f64() - at).abs() < AT_CUT;
    let pick = |given: &Option<Vec<LayerId>>, found: &dyn Fn(&Layer) -> bool| match given {
        Some(ids) => ids
            .iter()
            .map(|id| {
                comp.layers
                    .iter()
                    .position(|l| &l.id == id)
                    .ok_or_else(|| format!("no layer '{id}' in {}", comp.id))
            })
            .collect::<Result<Vec<usize>, String>>(),
        None => Ok(comp
            .layers
            .iter()
            .enumerate()
            .filter(|(_, l)| l.parent.is_none() && !l.hidden && found(l))
            .map(|(i, _)| i)
            .collect()),
    };
    let outgoing = pick(&cut.outgoing, &|l: &Layer| l.fixed_end().is_some_and(near))?;
    let incoming = pick(&cut.incoming, &|l: &Layer| near(l.start) && at > AT_CUT)?;
    // At the very start, the layers there come in from nothing.
    let incoming = if incoming.is_empty() && cut.incoming.is_none() && at <= AT_CUT {
        pick(&None, &|l: &Layer| l.start.as_secs_f64() < AT_CUT)?
    } else {
        incoming
    };
    if outgoing.is_empty() && incoming.is_empty() {
        let mut close: Vec<String> = comp
            .layers
            .iter()
            .filter(|l| l.parent.is_none())
            .flat_map(|l| {
                let mut v = Vec::new();
                if (l.start.as_secs_f64() - at).abs() < 1.0 {
                    v.push(format!("{} starts at {}", l.id, l.start));
                }
                if let Some(e) = l.fixed_end().filter(|e| (e.as_secs_f64() - at).abs() < 1.0) {
                    v.push(format!("{} ends at {e}", l.id));
                }
                v
            })
            .collect();
        close.truncate(8);
        let scenes: Vec<String> = comp
            .scenes
            .iter()
            .map(|s| format!("{} at {}", s.name, s.start))
            .collect();
        return Err(format!(
            "no top-level layer of {} starts or ends at {}{}{}. Name the layers with `from` (going) and `to` (coming), or put `at` on a cut",
            comp.id,
            cut.at,
            if close.is_empty() {
                String::new()
            } else {
                format!(" (near it: {})", close.join(", "))
            },
            if scenes.is_empty() {
                String::new()
            } else {
                format!("; scenes: {}", scenes.join(", "))
            },
        ));
    }
    let both = !outgoing.is_empty() && !incoming.is_empty();
    if both {
        for &i in &incoming {
            let l = &comp.layers[i];
            if l.duration.is_some_and(|len| len < cut.duration) {
                return Err(format!(
                    "{} is {} long, shorter than the {} transition: make the transition shorter",
                    l.id,
                    l.duration.expect("checked"),
                    cut.duration
                ));
            }
        }
    }
    // A crossfade over layers that all lie on top of the others fades only those.
    let (fade_in, fade_out) = if cut.kind == TransitionKind::Fade && both {
        let top_in = incoming.iter().min() > outgoing.iter().max();
        let top_out = outgoing.iter().min() > incoming.iter().max();
        (!top_out, !top_in)
    } else {
        (true, true)
    };
    let tr = Transition {
        kind: cut.kind,
        duration: cut.duration,
        ease: cut.ease,
    };
    let value = serde_json::to_value(&tr).expect("a transition serializes");
    let set = |layer: &LayerId, path: &str, value: serde_json::Value| Command::SetLayerValue {
        layer: layer.clone(),
        path: path.into(),
        value,
    };
    let mut commands = Vec::new();
    let mut went = Vec::new();
    let mut came = Vec::new();
    let mut held = Vec::new();
    for &i in &outgoing {
        let l = &comp.layers[i];
        let visual = l.kind.id() != "audio";
        if visual && fade_out {
            commands.push(set(&l.id, "transition_out", value.clone()));
        }
        if both && let Some(len) = l.duration {
            commands.push(set(
                &l.id,
                "duration",
                serde_json::to_value(len + cut.duration).expect("a time"),
            ));
            // Its children that end with it go on with it, or they would vanish mid-way.
            for child in comp
                .layers
                .iter()
                .filter(|c| c.fixed_end().is_some_and(near) && descends_from(comp, c, &l.id))
            {
                let len = child.duration.expect("a fixed end") + cut.duration;
                commands.push(set(
                    &child.id,
                    "duration",
                    serde_json::to_value(len).expect("a time"),
                ));
            }
        }
        if let Some(clip) = l.clip()
            && clip.fade_out == Time::ZERO
        {
            commands.push(set(
                &l.id,
                "fade_out",
                serde_json::to_value(cut.duration).expect("a time"),
            ));
        }
        if visual && !fade_out {
            held.push(l.id.0.clone());
        } else {
            went.push(l.id.0.clone());
        }
    }
    for &i in &incoming {
        let l = &comp.layers[i];
        let visual = l.kind.id() != "audio";
        if visual && fade_in {
            commands.push(set(&l.id, "transition_in", value.clone()));
        }
        if let Some(clip) = l.clip()
            && clip.fade_in == Time::ZERO
        {
            commands.push(set(
                &l.id,
                "fade_in",
                serde_json::to_value(cut.duration).expect("a time"),
            ));
        }
        if visual && !fade_in {
            held.push(l.id.0.clone());
        } else {
            came.push(l.id.0.clone());
        }
    }
    let mut said = format!("{} at {}:", tr.describe(), cut.at);
    if !went.is_empty() {
        said.push_str(&format!(" going: {}", went.join(", ")));
        if both {
            said.push_str(&format!(" (each now runs {} past the cut)", cut.duration));
        }
        said.push(';');
    }
    if !came.is_empty() {
        said.push_str(&format!(" coming: {};", came.join(", ")));
    }
    if !held.is_empty() {
        said.push_str(&format!(
            " shown whole under the fade: {} (a crossfade fades the layers on top);",
            held.join(", ")
        ));
    }
    said.pop();
    Ok(CutEdit { commands, said })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerKind, Project};

    fn comp_with(layer: serde_json::Value) -> Composition {
        let project: Project = serde_json::from_value(serde_json::json!({
            "schema_version": crate::SCHEMA_VERSION,
            "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "duration": "4s", "layers": [layer]}],
        }))
        .unwrap();
        project.compositions[0].clone()
    }

    fn at(comp: &Composition, secs: f64) -> Layer {
        apply(
            Cow::Borrowed(comp),
            Time::from_secs_f64(secs),
            Vec2::new(1080.0, 1920.0),
        )
        .layers[0]
            .clone()
    }

    #[test]
    fn a_transition_is_written_by_its_kind_and_read_from_a_kind_alone() {
        crate::names::assert_serde(TransitionKind::ALL);
        let tr: Transition = serde_json::from_value(serde_json::json!("slide_left")).unwrap();
        assert_eq!(
            tr,
            Transition::new(TransitionKind::SlideLeft, default_duration())
        );
        let tr: Transition =
            serde_json::from_value(serde_json::json!({"kind": "zoom_in", "duration": 0.8}))
                .unwrap();
        assert_eq!(tr.duration, Time::from_millis(800));
        assert_eq!(
            serde_json::to_value(&tr).unwrap(),
            serde_json::json!({"kind": "zoom_in", "duration": "0.8s"})
        );
        let err = serde_json::from_value::<Transition>(serde_json::json!("flip")).unwrap_err();
        assert!(
            err.to_string().contains("Options: fade, slide_left"),
            "{err}"
        );
    }

    #[test]
    fn a_kind_is_read_from_the_words_agents_and_brands_use() {
        let k = TransitionKind::from_words;
        assert_eq!(k("crossfade"), Some(TransitionKind::Fade));
        assert_eq!(k("Push left"), Some(TransitionKind::SlideLeft));
        assert_eq!(k("slide-up"), Some(TransitionKind::SlideUp));
        assert_eq!(
            k("quick zooms between scenes"),
            Some(TransitionKind::ZoomIn)
        );
        assert_eq!(k("soft crossfades"), Some(TransitionKind::Fade));
        assert_eq!(k("pushes"), Some(TransitionKind::SlideLeft));
        assert_eq!(k("clean wipes"), Some(TransitionKind::WipeLeft));
        assert_eq!(k("hard cuts"), None);
    }

    #[test]
    fn a_wipe_shows_a_growing_part_of_the_frame_and_moves_nothing() {
        let comp = comp_with(serde_json::json!({
            "id": "a", "kind": "null", "duration": "2s",
            "transition_in": {"kind": "wipe_left", "duration": "1s", "ease": "linear"},
            "transition_out": {"kind": "wipe_down", "duration": "1s", "ease": "linear"},
        }));
        let frame = Vec2::new(1000.0, 2000.0);
        let layer = &comp.layers[0];
        // Half way in, the right half shows (the edge moving left).
        assert_eq!(
            wipe_clip(layer, Time::from_millis(500), comp.duration, frame),
            Some([500.0, 0.0, 1000.0, 2000.0])
        );
        // At rest nothing is clipped; half way out, the bottom half is still there.
        assert_eq!(
            wipe_clip(layer, Time::from_millis(1000), comp.duration, frame),
            None
        );
        assert_eq!(
            wipe_clip(layer, Time::from_millis(1500), comp.duration, frame),
            Some([0.0, 1000.0, 1000.0, 2000.0])
        );
        assert_eq!(at(&comp, 0.5).opacity, layer.opacity);
    }

    #[test]
    fn a_transition_of_no_length_is_reported() {
        let project: Project = serde_json::from_value(serde_json::json!({
            "schema_version": crate::SCHEMA_VERSION,
            "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "duration": "4s", "layers": [
                {"id": "a", "kind": "null", "transition_in": {"kind": "fade", "duration": 0}}
            ]}],
        }))
        .unwrap();
        let issues = project.validate(crate::Brand::empty());
        assert!(
            issues
                .iter()
                .any(|i| format!("{i:?}").contains("transition_in.duration")),
            "{issues:?}"
        );
    }

    fn cut_project() -> Project {
        serde_json::from_value(serde_json::json!({
            "schema_version": crate::SCHEMA_VERSION,
            "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "assets": [{"id": "clip", "path": "assets/clip.mp4", "kind": "video",
                "width": 1080, "height": 1920, "duration": "10s", "has_audio": true}],
            "compositions": [{"id": "main", "duration": "6s",
                "scenes": [{"name": "Hook", "start": 0}, {"name": "Offer", "start": "3s"}],
                "layers": [
                    {"id": "bg", "kind": "null"},
                    {"id": "one", "kind": "video", "asset": "clip", "duration": "3s"},
                    {"id": "title", "kind": "null", "start": "0.5s", "duration": "2.5s"},
                    {"id": "caption", "kind": "null", "parent": "one", "duration": "3s"},
                    {"id": "two", "kind": "null", "start": "3s", "duration": "3s"},
                    {"id": "deal", "kind": "null", "start": "3s", "duration": "3s"},
                ]}],
        }))
        .unwrap()
    }

    fn cut(at: f64, kind: TransitionKind) -> Cut {
        Cut {
            comp: "main".into(),
            at: Time::from_secs_f64(at),
            kind,
            duration: Time::from_millis(500),
            ease: None,
            outgoing: None,
            incoming: None,
        }
    }

    fn run(project: &mut Project, edit: CutEdit) {
        let mut history = crate::History::default();
        history
            .execute(project, "Transition", edit.commands)
            .unwrap();
    }

    #[test]
    fn a_push_at_a_cut_overlaps_what_goes_with_what_comes() {
        let mut p = cut_project();
        let edit = at_cut(&p, &cut(3.0, TransitionKind::SlideLeft)).unwrap();
        assert!(edit.said.contains("going: one, title"), "{}", edit.said);
        assert!(edit.said.contains("coming: two, deal"), "{}", edit.said);
        run(&mut p, edit);
        let l = |id: &str| p.compositions[0].layer(&id.into()).unwrap().clone();
        // What goes runs on past the cut while it slides out, and its sound fades.
        assert_eq!(l("one").duration, Some(Time::from_millis(3500)));
        assert_eq!(
            l("one").transition_out.unwrap().kind,
            TransitionKind::SlideLeft
        );
        assert_eq!(l("one").clip().unwrap().fade_out, Time::from_millis(500));
        assert_eq!(l("title").duration, Some(Time::from_millis(3000)));
        // A child ending with its parent goes on with it, under its slide.
        assert_eq!(l("caption").duration, Some(Time::from_millis(3500)));
        assert_eq!(l("caption").transition_out, None);
        assert_eq!(
            l("two").transition_in.unwrap().kind,
            TransitionKind::SlideLeft
        );
        assert_eq!(l("two").start, Time::from_secs_f64(3.0));
        // What lasts the whole video is not touched.
        assert_eq!(l("bg"), cut_project().compositions[0].layers[0]);
    }

    #[test]
    fn a_crossfade_fades_only_the_layers_on_top() {
        let mut p = cut_project();
        let edit = at_cut(&p, &cut(3.0, TransitionKind::Fade)).unwrap();
        assert!(
            edit.said.contains("shown whole under the fade: one, title"),
            "{}",
            edit.said
        );
        run(&mut p, edit);
        let l = |id: &str| p.compositions[0].layer(&id.into()).unwrap().clone();
        assert_eq!(l("one").transition_out, None);
        assert_eq!(l("one").duration, Some(Time::from_millis(3500)));
        assert_eq!(l("deal").transition_in.unwrap().kind, TransitionKind::Fade);
    }

    #[test]
    fn at_the_start_layers_only_come_and_at_the_end_only_go() {
        let p = cut_project();
        let edit = at_cut(&p, &cut(0.0, TransitionKind::Fade)).unwrap();
        assert!(edit.said.contains("coming: bg, one"), "{}", edit.said);
        assert!(!edit.said.contains("going"), "{}", edit.said);
        let edit = at_cut(&p, &cut(6.0, TransitionKind::Blur)).unwrap();
        assert!(edit.said.contains("going: two, deal"), "{}", edit.said);
        assert!(
            !edit
                .commands
                .iter()
                .any(|c| matches!(c, Command::SetLayerValue { path, .. } if path == "duration"))
        );
    }

    #[test]
    fn a_cut_where_nothing_starts_or_ends_is_refused_with_what_is_near() {
        let err = at_cut(&cut_project(), &cut(2.8, TransitionKind::Fade))
            .err()
            .unwrap();
        assert!(err.contains("near it: one ends at 3s"), "{err}");
        assert!(err.contains("scenes: Hook at 0s, Offer at 3s"), "{err}");
    }

    #[test]
    fn a_fade_in_and_out_scales_the_layers_own_opacity() {
        let comp = comp_with(serde_json::json!({
            "id": "a", "kind": "null", "start": "1s", "duration": "2s", "opacity": 0.8,
            "transition_in": {"kind": "fade", "duration": "1s", "ease": "linear"},
            "transition_out": {"kind": "fade", "duration": "0.5s", "ease": "linear"},
        }));
        let opacity = |s| at(&comp, s).opacity.sample(Time::ZERO);
        assert!((opacity(1.0) - 0.0).abs() < 1e-9);
        assert!((opacity(1.5) - 0.4).abs() < 1e-9);
        assert!((opacity(2.0) - 0.8).abs() < 1e-9, "at rest");
        assert!((opacity(2.75) - 0.4).abs() < 1e-9);
        // Outside both, the composition is the same one, not a copy.
        assert!(matches!(
            apply(
                Cow::Borrowed(&comp),
                Time::from_secs_f64(2.0),
                Vec2::new(1.0, 1.0)
            ),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn a_slide_comes_in_from_one_side_and_leaves_past_the_other_keeping_its_keyframes() {
        let comp = comp_with(serde_json::json!({
            "id": "a", "kind": "null", "duration": "4s",
            "transform": {"position": {"keyframes": [
                {"t": 0, "v": [100, 200]}, {"t": 4, "v": [500, 200]}
            ]}},
            "transition_in": {"kind": "slide_left", "duration": "1s", "ease": "linear"},
            "transition_out": {"kind": "slide_up", "duration": "1s", "ease": "linear"},
        }));
        // Halfway in, half a frame to the right of where it would be.
        let l = at(&comp, 0.5);
        let p = l.transform.position.sample(Time::from_secs_f64(0.5));
        assert!((p.x - (150.0 + 540.0)).abs() < 1e-6, "{p:?}");
        assert!(l.transform.position.is_animated());
        // Halfway out, half a frame above.
        let p = at(&comp, 3.5)
            .transform
            .position
            .sample(Time::from_secs_f64(3.5));
        assert!((p.y - (200.0 - 960.0)).abs() < 1e-6, "{p:?}");
    }

    #[test]
    fn a_zoom_in_grows_into_place_and_a_blur_comes_into_focus() {
        let comp = comp_with(serde_json::json!({
            "id": "a", "kind": "null", "duration": "2s",
            "transition_in": {"kind": "zoom_in", "duration": "1s", "ease": "linear"},
            "transition_out": {"kind": "blur", "duration": "1s", "ease": "linear"},
        }));
        let l = at(&comp, 0.0);
        assert!((l.transform.scale.sample(Time::ZERO).x - 0.8).abs() < 1e-9);
        let l = at(&comp, 1.5);
        assert!(matches!(
            &l.effects[..],
            [Effect { kind: EffectKind::Blur { radius: Property::Static(r) }, .. }] if (*r - 20.0).abs() < 1e-9
        ));
        assert!(matches!(l.kind, LayerKind::Null));
    }
}
