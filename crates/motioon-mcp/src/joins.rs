//! render_transitions: every frame of each change from one scene or element to the next, so
//! an agent can judge a transition on consecutive frames instead of on a contact sheet that
//! samples too rarely to see it.

use motioon_model::{Composition, LayerKind, Project, Time};

use crate::{MotioonServer, grid};

/// The frame transitions are stepped through: what a viewer sees at 30 fps.
const FRAME: f64 = 1.0 / 30.0;
/// Frames shown before a transition starts and after it ends, so both sides are seen at rest.
const BEFORE: i64 = 2;
const AFTER: i64 = 4;
/// At most this many frames of one transition; a longer one is stepped through evenly.
const MAX_FRAMES: i64 = 24;
/// At most this many transitions in one call.
const MAX_JOINS: usize = 8;
/// At most this many bytes of pictures (as sent, in base64) in one reply: an agent's MCP
/// connection drops a message much larger. The transitions past it are named for a later call.
const MAX_BYTES: usize = 4_000_000;

/// One transition: where it is, how long it moves, and what changes in it.
#[derive(Debug, PartialEq)]
pub(crate) struct Join {
    pub at: Time,
    pub from: Time,
    pub to: Time,
    pub what: String,
}

/// The layers starting (with a way in) or ending (with a way out) around `at`, and the window
/// their moves cover, keyed moves (a morph, a camera push, an overlap) included, so the
/// transition is shown whole.
fn join_at(comp: &Composition, spans: &[(Time, Time)], at: Time, what: String) -> Join {
    let near = Time::from_millis(500);
    let mut from = at;
    let mut to = at;
    let mut entering = Vec::new();
    let mut leaving = Vec::new();
    for layer in comp
        .layers
        .iter()
        .filter(|l| !l.hidden && !matches!(l.kind, LayerKind::Audio(_)))
    {
        let end = layer.end(comp.duration);
        if layer.start + near >= at && layer.start <= at + near && layer.start > Time::ZERO {
            let moves = layer
                .transition_in
                .as_ref()
                .map_or(Time::ZERO, |t| t.duration);
            from = from.min(layer.start);
            to = to.max(layer.start + moves);
            entering.push(layer.id.0.clone());
        }
        if end + near >= at && end <= at + near && end < comp.duration {
            let moves = layer
                .transition_out
                .as_ref()
                .map_or(Time::ZERO, |t| t.duration);
            from = from.min(end - moves);
            to = to.max(end);
            leaving.push(layer.id.0.clone());
        }
    }
    // A keyed move that crosses the moment, or starts or lands near it, is part of it; one
    // that runs for seconds (a drift, a video) is not.
    for &(a, b) in spans {
        if b - a <= Time::from_millis(1500) && a <= at + near && b + near >= at {
            from = from.min(a.max(at - Time::from_millis(1000)));
            to = to.max(b.min(at + Time::from_millis(1500)));
        }
    }
    let mut about = vec![what];
    if !leaving.is_empty() {
        about.push(format!("leaving: {}", leaving.join(", ")));
    }
    if !entering.is_empty() {
        about.push(format!("entering: {}", entering.join(", ")));
    }
    Join {
        at,
        from,
        to,
        what: about.join("; "),
    }
}

/// The transitions of `comp`: the moments asked for, else where each scene after the first
/// begins, else where layers come in or go with a transition of their own.
pub(crate) fn joins(project: &Project, comp: &Composition, asked: &[Time]) -> Vec<Join> {
    let spans = motioon_model::craft::motion_spans(project, comp);
    if !asked.is_empty() {
        return asked
            .iter()
            .map(|&at| join_at(comp, &spans, at, format!("at {at}")))
            .collect();
    }
    let scenes: Vec<Join> = comp
        .scenes
        .iter()
        .filter(|s| s.start > Time::ZERO && s.start < comp.duration)
        .map(|s| join_at(comp, &spans, s.start, format!("scene '{}' begins", s.name)))
        .collect();
    if !scenes.is_empty() {
        return scenes;
    }
    let mut moments: Vec<Time> = Vec::new();
    for layer in comp.layers.iter().filter(|l| !l.hidden) {
        if layer.transition_in.is_some() && layer.start > Time::ZERO {
            moments.push(layer.start);
        }
        if let Some(t) = &layer.transition_out {
            let end = layer.end(comp.duration);
            if end < comp.duration {
                moments.push(end - t.duration);
            }
        }
    }
    moments.sort();
    // Moments closer than a transition's own length are one transition.
    moments.dedup_by(|b, a| *b - *a < Time::from_millis(400));
    moments
        .into_iter()
        .map(|at| join_at(comp, &spans, at, format!("at {at}")))
        .collect()
}

/// The frames a transition is shown on: every frame from two before it moves to four after
/// it lands, stepped evenly when that is more than `MAX_FRAMES`.
pub(crate) fn frames_of(join: &Join, duration: Time) -> Vec<Time> {
    let frame = Time::from_secs_f64(FRAME);
    let first = (join.from - Time(frame.0 * BEFORE)).max(Time::ZERO);
    let last = (join.to + Time(frame.0 * AFTER)).min(duration - Time::from_millis(1));
    let span = (last - first).0.max(0);
    let count = (span / frame.0 + 1).clamp(1, MAX_FRAMES);
    let step = if count > 1 { span / (count - 1) } else { 0 };
    let mut times: Vec<Time> = (0..count)
        .map(|i| Time(first.0 + step * i).rounded_to_ms())
        .collect();
    times.dedup();
    times
}

/// One rendered transition: what it is and its frames in one image, ready to send.
pub(crate) struct JoinSheet {
    pub about: String,
    pub picture: rmcp::model::ContentBlock,
}

impl MotioonServer {
    pub(crate) fn transition_sheets(
        &self,
        args: crate::RenderTransitionsArgs,
    ) -> Result<(Vec<JoinSheet>, String), String> {
        let (mut project, inherited) = self
            .project_with_brand()
            .map_err(|e| format!("render_transitions: {}", e.message))?;
        crate::review_composition(&mut project, args.comp.as_deref(), "render_transitions")?;
        let comp = project
            .main_composition()
            .ok_or("render_transitions: the project has no main composition. Nothing was changed.")?
            .clone();
        if let Some(id) = args.format.as_deref()
            && project.format(&id.into()).is_none()
        {
            let options: Vec<&str> = project.formats.iter().map(|f| f.id.0.as_str()).collect();
            return Err(format!(
                "render_transitions: unknown format '{id}'. Options: {}. Nothing was changed.",
                options.join(", ")
            ));
        }
        let mut asked = Vec::new();
        for at in args.at.iter().flatten() {
            match crate::parse_time(at) {
                Ok(t) if t >= Time::ZERO && t < comp.duration => asked.push(t),
                _ => {
                    return Err(format!(
                        "render_transitions: at '{at}' is not a time inside the composition (0s to {}). Nothing was changed.",
                        comp.duration
                    ));
                }
            }
        }
        let all = joins(&project, &comp, &asked);
        if all.is_empty() {
            return Err(format!(
                "render_transitions: '{}' has no scenes after the first and no layer with a transition in or out, so there is no transition to find. Name the moments: {{\"at\": [\"2.4s\"]}}. Nothing was changed.",
                comp.id
            ));
        }
        let scale = args.scale.unwrap_or(0.25).clamp(0.1, 0.5);
        let mut sheets = Vec::new();
        let mut bytes = 0;
        for join in all.iter().take(MAX_JOINS) {
            if bytes >= MAX_BYTES {
                break;
            }
            let times = frames_of(join, comp.duration);
            let mut frames = Vec::new();
            for &t in &times {
                frames.push(self.render(&project, &inherited, args.format.as_deref(), t, scale)?);
            }
            let (cw, ch) = (frames[0].1, frames[0].2);
            let (rgba, w, h) = grid(frames, 6);
            sheets.push(JoinSheet {
                about: format!(
                    "Transition at {} ({}): {} frames, 6 per row, each {cw}×{ch}: {}.",
                    join.at,
                    join.what,
                    times.len(),
                    times
                        .iter()
                        .enumerate()
                        .map(|(i, t)| format!("#{} {t}", i + 1))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                picture: crate::png_block(rgba, w, h)?,
            });
            bytes += sheets
                .last()
                .and_then(|s| s.picture.as_image())
                .map_or(0, |i| i.data.len());
        }
        let mut note = String::from(
            "Judge every cell, not the first and last: the old scene left around the new one, a frame not covered at the switch, a card or plate that lands empty and fills later, a word cut by the frame or its mask, a jump of one frame, a move that stops dead. Each is a blocking fault (get_docs topic \"craft\").",
        );
        if all.len() > sheets.len() {
            let rest: Vec<String> = all[sheets.len()..]
                .iter()
                .map(|j| j.at.to_string())
                .collect();
            note.push_str(&format!(
                " {} more transitions not shown: {} (pass them as \"at\").",
                rest.len(),
                rest.join(", ")
            ));
        }
        Ok((sheets, note))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(value: serde_json::Value) -> Project {
        serde_json::from_value(serde_json::json!({
            "schema_version": motioon_model::SCHEMA_VERSION,
            "main": "main",
            "formats": [{"id": "16x9", "width": 1920, "height": 1080}],
            "compositions": [value]
        }))
        .expect("test project")
    }

    fn found(p: &Project, asked: &[Time]) -> Vec<Join> {
        joins(p, p.main_composition().unwrap(), asked)
    }

    #[test]
    fn a_scene_change_is_shown_from_the_old_scene_leaving_to_the_new_one_landed() {
        let c = project(serde_json::json!({
            "id": "main", "duration": "4s",
            "scenes": [{"name": "Hook", "start": "0s"}, {"name": "Turn", "start": "2s"}],
            "layers": [
                {"id": "old", "kind": "text", "size": 80, "text": "Before", "duration": "2s",
                 "transition_out": {"kind": "slide_left", "duration": "0.3s"}},
                {"id": "new", "kind": "text", "size": 80, "text": "After", "start": "2s",
                 "transition_in": {"kind": "slide_left", "duration": "0.4s"}}
            ]
        }));
        let all = found(&c, &[]);
        assert_eq!(all.len(), 1);
        let join = &all[0];
        assert_eq!(join.at, Time::from_millis(2000));
        assert_eq!(join.from, Time::from_millis(1700));
        assert_eq!(join.to, Time::from_millis(2400));
        assert!(join.what.contains("scene 'Turn'"), "{}", join.what);
        assert!(join.what.contains("leaving: old"), "{}", join.what);
        assert!(join.what.contains("entering: new"), "{}", join.what);
        let frames = frames_of(join, c.main_composition().unwrap().duration);
        // 0.7 s of move, two frames before and four after: every frame, no more than 24.
        assert_eq!(frames.len(), 24);
        assert!(frames[0] < join.from && *frames.last().unwrap() > join.to);
    }

    #[test]
    fn a_keyed_join_is_shown_from_its_first_key_to_its_last() {
        let c = project(serde_json::json!({
            "id": "main", "duration": "4s",
            "scenes": [{"name": "Dot", "start": "0s"}, {"name": "Card", "start": "2s"}],
            "layers": [
                {"id": "shape", "kind": "shape", "shape": {"type": "rect", "size": [60, 60]},
                 "transform": {"scale": {"keyframes": [
                     {"t": "1.8s", "v": [1, 1], "ease": "easeInOutCubic"},
                     {"t": "2.5s", "v": [12, 15]}]}}}
            ]
        }));
        let all = found(&c, &[]);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].from, Time::from_millis(1800));
        assert_eq!(all[0].to, Time::from_millis(2500));
    }

    #[test]
    fn without_scenes_the_transitions_of_layers_are_found_and_close_ones_are_one() {
        let c = project(serde_json::json!({
            "id": "main", "duration": "4s",
            "layers": [
                {"id": "a", "kind": "text", "size": 80, "text": "One", "start": "1s",
                 "transition_in": {"kind": "fade", "duration": "0.3s"}},
                {"id": "b", "kind": "text", "size": 80, "text": "Two", "start": "1.1s",
                 "transition_in": {"kind": "fade", "duration": "0.3s"}},
                {"id": "c", "kind": "text", "size": 80, "text": "Three", "start": "3s"}
            ]
        }));
        let all = found(&c, &[]);
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!(all[0].at, Time::from_millis(1000));
        let asked = found(&c, &[Time::from_millis(3000)]);
        assert!(asked[0].what.contains("entering: c"), "{}", asked[0].what);
    }
}
