//! Sampled technical evidence for motion review. Candidates need visual interpretation.

use motioon_model::productions::{
    Finding, MixMeasurement, MotionReview, ReadingEvidence, review_fingerprint,
};
use motioon_model::{LayerKind, Property, Time};

use crate::{MotioonServer, grid};

const READABLE_OPACITY: f64 = 0.8;

/// The seconds a text of `words` needs to be read: 3 words a second, and at least 750 ms for
/// a short label.
fn reading_guideline(words: usize) -> f64 {
    (words as f64 / 3.).max(0.75)
}

fn needs_reading_review(visible: f64, required: f64, frame: Time) -> bool {
    visible + frame.as_secs_f64() < required
}

fn longest_readable_run(
    times: impl Iterator<Item = (Time, bool)>,
    frame: Time,
    end: Time,
) -> (Time, Time) {
    let mut start = None;
    let mut longest = (Time::ZERO, Time::ZERO);
    for (at, readable) in times {
        if readable {
            let from = *start.get_or_insert(at);
            let to = (at + frame).min(end);
            if to - from > longest.1 - longest.0 {
                longest = (from, to);
            }
        } else {
            start = None;
        }
    }
    longest
}

pub type Evidence = (String, Vec<u8>, u32, u32);

impl MotioonServer {
    /// review_motion: what the sampled motion shows, and the frames that are its evidence.
    /// Read-only; stops early (with what it has) once `cancelled`.
    pub fn motion_review(
        &self,
        args: crate::MotionReviewArgs,
        cancelled: impl Fn() -> bool,
    ) -> Result<(MotionReview, Vec<Evidence>), String> {
        let server = self;
        let (mut project, inherited, root) =
            server.snapshot_with_brand().map_err(|e| e.to_string())?;
        let fingerprint = review_fingerprint(&project, &inherited, &root);
        crate::review_composition(&mut project, args.comp.as_deref(), "review_motion")?;
        let comp = project.main_composition().ok_or("no composition")?;
        let from = args
            .from
            .as_deref()
            .map(crate::parse_time)
            .transpose()?
            .unwrap_or(Time::ZERO);
        let to = args
            .to
            .as_deref()
            .map(crate::parse_time)
            .transpose()?
            .unwrap_or(comp.duration);
        if from < Time::ZERO || to > comp.duration || to <= from {
            return Err("review range must be nonempty and within the composition".into());
        }
        let formats = match args.formats {
            Some(ids) => ids
                .into_iter()
                .map(|id| {
                    project
                        .format(&id.as_str().into())
                        .ok_or_else(|| format!("unknown format '{id}'"))
                })
                .collect::<Result<Vec<_>, _>>()?,
            None => project.formats.iter().filter(|f| f.enabled).collect(),
        };
        let frame = Time::from_secs_f64(1.0 / 30.0);
        let last = Time(to.0 - 1);
        let mut times: Vec<_> = (0..8)
            .map(|i| Time(from.0 + (last.0 - from.0) * i / 7))
            .collect();
        let mut boundaries = Vec::new();
        for scene in &comp.scenes {
            boundaries.push(scene.start);
        }
        for marker in &comp.markers {
            boundaries.push(marker.time);
        }
        for cue in &comp.motion_cues {
            boundaries.push(cue.at);
        }
        for layer in &comp.layers {
            boundaries.push(layer.start);
            boundaries.extend(layer.fixed_end());
            if let Property::Animated { keyframes } = &layer.transform.position {
                boundaries.extend(keyframes.iter().map(|key| layer.start + key.t));
            }
            if let Property::Animated { keyframes } = &layer.opacity {
                boundaries.extend(keyframes.iter().map(|key| layer.start + key.t));
            }
        }
        boundaries.sort();
        boundaries.dedup();
        boundaries.retain(|&t| t >= from && t < to);
        let skip = boundaries.len().div_ceil(20).max(1);
        for at in boundaries.into_iter().step_by(skip) {
            times.extend([(at - frame).max(from), at, (at + frame).min(last)]);
        }
        times.sort();
        times.dedup();
        let mut result = MotionReview {
            fingerprint,
            composition: comp.id.0.clone(),
            from,
            to,
            formats: formats.iter().map(|f| f.id.0.clone()).collect(),
            findings: Vec::new(),
            missing: Vec::new(),
            samples: times.clone(),
            editorial: Vec::new(),
            mix: Vec::new(),
        };
        if formats.is_empty() {
            result.missing.push("No formats requested".into());
        }
        let mut evidence = Vec::new();
        for format in formats {
            if cancelled() {
                return Err("motion review interrupted".into());
            }
            let id = &format.id.0;
            let (resolved, skipped) = project.for_format(&format.id, &inherited);
            result.missing.extend(skipped);
            let comp = resolved.main_composition().ok_or("no composition")?;
            let mut push = |kind: &str, at: Time, layers: Vec<String>, detail: String| {
                if !result
                    .findings
                    .iter()
                    .any(|f| f.format == *id && f.kind == kind && f.layers == layers)
                {
                    result.findings.push(Finding {
                        kind: kind.into(),
                        format: id.clone(),
                        at,
                        layers,
                        detail,
                        reading: None,
                    });
                }
            };
            let mut role_evidence = Vec::new();
            for layer in &comp.layers {
                for expression in layer.expressions.iter().filter(|e| e.enabled) {
                    let Some(note) = expression
                        .code
                        .lines()
                        .next()
                        .and_then(|line| line.strip_prefix("// motioon role timing: "))
                    else {
                        continue;
                    };
                    let Some((role, at)) = note.split_once(" at ") else {
                        continue;
                    };
                    let Ok(at) = at.parse::<Time>() else { continue };
                    let at = layer.start + at;
                    if at < from || at >= to {
                        continue;
                    }
                    role_evidence
                        .push((at, format!("{}: planned {role} entrance at {at}", layer.id)));
                }
            }
            let mut previous = None;
            let mut reading =
                std::collections::BTreeMap::<String, (Option<Time>, Time, Time, usize)>::new();
            for &at in &times {
                if cancelled() {
                    return Err("motion review interrupted".into());
                }
                let geo = match server.geometry(&resolved, format, at) {
                    Ok(geo) => geo,
                    Err(e) => {
                        result.missing.push(format!("{id} geometry at {at}: {e}"));
                        break;
                    }
                };
                for (id, observation) in &mut reading {
                    if !geo
                        .iter()
                        .any(|g| g.id.0 == *id && g.active && g.has_content)
                    {
                        observation.0 = None;
                    }
                }
                let masked = motioon_model::mask::sibling_masks(comp);
                let mut boxes: Vec<(String, [f64; 4])> = Vec::new();
                for g in geo.iter().filter(|g| g.active && g.has_content) {
                    let Some(index) = comp.layers.iter().position(|l| l.id == g.id) else {
                        continue;
                    };
                    let l = &comp.layers[index];
                    let LayerKind::Text(text) = &l.kind else {
                        continue;
                    };
                    if l.mask.is_some()
                        || !motioon_model::mask::masks_of(comp, &masked, index).is_empty()
                    {
                        continue;
                    }
                    let words = motioon_model::text_anim::TextUnits::of(&text.text).words;
                    let observation =
                        reading
                            .entry(l.id.0.clone())
                            .or_insert((None, Time::ZERO, at, words));
                    if g.opacity < READABLE_OPACITY {
                        observation.0 = None;
                        continue;
                    }
                    let start = *observation.0.get_or_insert(at);
                    let held = at - start + frame;
                    if held > observation.1 {
                        observation.1 = held;
                        observation.2 = start;
                    }
                    let rect = g.drawn_corners().into_iter().fold(
                        [f64::INFINITY, f64::INFINITY, -f64::INFINITY, -f64::INFINITY],
                        |[x, y, r, b], p| [x.min(p.x), y.min(p.y), r.max(p.x), b.max(p.y)],
                    );
                    for (other, [x, y, r, b]) in &boxes {
                        if rect[2].min(*r) - rect[0].max(*x) > 6.0
                            && rect[3].min(*b) - rect[1].max(*y) > 6.0
                        {
                            push(
                                "overlap_candidate",
                                at,
                                vec![other.clone(), l.id.0.clone()],
                                "Text bounds overlap; inspect the render for intent and legibility."
                                    .into(),
                            );
                        }
                    }
                    boxes.push((l.id.0.clone(), rect));
                }
                if let Some((before, old)) = previous.take() {
                    let old: Vec<motioon_engine::LayerGeometry> = old;
                    if at - before <= frame + frame
                        && !comp
                            .scenes
                            .iter()
                            .any(|s| s.start > before && s.start <= at)
                    {
                        // Every layer that jumped at this moment is one finding: a whip or a
                        // group sliding out moves all its layers at once, and a finding each
                        // would fill the repair targets with one move.
                        let mut jumped = Vec::new();
                        let mut farthest: f64 = 0.0;
                        for g in geo.iter().filter(|g| g.active && g.has_content) {
                            if let Some(last) = old
                                .iter()
                                .find(|h| h.id == g.id && h.active && h.has_content)
                            {
                                let a = g.world.translation();
                                let b = last.world.translation();
                                let distance = (a - b).hypot();
                                if distance > 0.12 * f64::from(format.width.min(format.height)) {
                                    jumped.push(g.id.0.clone());
                                    farthest = farthest.max(distance);
                                }
                            }
                        }
                        if !jumped.is_empty() {
                            let who = if jumped.len() == 1 {
                                "Moved".to_string()
                            } else {
                                format!("{} layers moved together, up to", jumped.len())
                            };
                            push(
                                "jump_candidate",
                                at,
                                jumped,
                                format!(
                                    "{who} {farthest:.0}px since {before}; inspect for an intentional cut."
                                ),
                            );
                        }
                    }
                }
                previous = Some((at, geo));
            }
            let candidates: Vec<_> = reading
                .into_iter()
                .filter_map(|(id, (_, held, first, words))| {
                    let required = reading_guideline(words);
                    if words == 0 || held.as_secs_f64() >= required {
                        return None;
                    }
                    let layer = comp.layers.iter().find(|layer| layer.id.0 == id)?;
                    let begin = layer.start.max(from);
                    let end = layer.end(comp.duration).min(to);
                    (begin < end).then_some((id, first, words, required, begin, end))
                })
                .collect();
            if !candidates.is_empty() {
                // Resolve each frame once for all candidates. A partial scan never becomes a warning.
                let begin = candidates
                    .iter()
                    .map(|candidate| candidate.4)
                    .min()
                    .unwrap_or(from);
                let end = candidates
                    .iter()
                    .map(|candidate| candidate.5)
                    .max()
                    .unwrap_or(to);
                let first_frame = (begin.0 + frame.0 - 1) / frame.0;
                let count = (end.0 + frame.0 - 1) / frame.0 - first_frame;
                let names = candidates
                    .iter()
                    .map(|c| c.0.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                if count > 3600 {
                    // Every frame is measured, so a range this long is left out rather than guessed.
                    result.missing.push(format!(
                        "{id} short_hold: the reading time of {names} was not checked: they are on screen for more than 2 minutes of the range (review a shorter from/to)"
                    ));
                } else {
                    let mut samples = vec![Vec::new(); candidates.len()];
                    let mut complete = true;
                    for index in 0..count {
                        if cancelled() {
                            return Err("motion review interrupted".into());
                        }
                        let at = Time((first_frame + index) * frame.0);
                        if !candidates.iter().any(|c| at >= c.4 && at < c.5) {
                            continue;
                        }
                        let geo = match server.geometry(&resolved, format, at) {
                            Ok(geo) => geo,
                            Err(e) => {
                                result.missing.push(format!(
                                    "{id} short_hold: the reading time of {names} was not checked: the frame at {at} could not be measured ({e})"
                                ));
                                complete = false;
                                break;
                            }
                        };
                        for (candidate, readings) in candidates.iter().zip(&mut samples) {
                            if at >= candidate.4 && at < candidate.5 {
                                let readable = geo.iter().any(|g| {
                                    g.id.0 == candidate.0
                                        && g.active
                                        && g.has_content
                                        && g.opacity >= READABLE_OPACITY
                                });
                                readings.push((at, readable));
                            }
                        }
                    }
                    if complete {
                        for ((layer, first, words, required_seconds, begin, end), samples) in
                            candidates.into_iter().zip(samples)
                        {
                            let (start, stop) =
                                longest_readable_run(samples.into_iter(), frame, end);
                            let seconds = (stop - start).as_secs_f64();
                            // Do not turn a single sampled transition or a one-frame margin into a warning.
                            if end - begin <= frame
                                || !needs_reading_review(seconds, required_seconds, frame)
                            {
                                continue;
                            }
                            let at = if stop > start {
                                start
                            } else {
                                first.max(begin)
                            };
                            result.findings.push(Finding {
                                kind: "short_hold".into(), format: id.clone(), at, layers: vec![layer],
                                detail: format!("{words} words are visible for {seconds:.2}s at 80% opacity or higher. The reading guideline is {required_seconds:.2}s."),
                                reading: Some(ReadingEvidence {
                                    from: at, to: if stop > start { stop } else { at }, words,
                                    required_seconds, opacity_threshold: READABLE_OPACITY,
                                }),
                            });
                        }
                    }
                }
            }
            let mut render_samples = |label: String, times: Vec<Time>| -> Result<(), String> {
                let mut frames = Vec::new();
                let mut labels = Vec::new();
                for t in times {
                    if cancelled() {
                        return Err("motion review interrupted".into());
                    }
                    frames.push(server.render(&project, &inherited, Some(id), t, 0.25)?);
                    labels.push(t.to_string());
                }
                let (rgba, w, h) = grid(frames, 4);
                evidence.push((format!("{id} {label}: {}", labels.join(", ")), rgba, w, h));
                Ok(())
            };
            if let Err(e) = render_samples(
                "overview".into(),
                times
                    .iter()
                    .step_by(times.len().div_ceil(8).max(1))
                    .copied()
                    .collect(),
            ) {
                result.missing.push(format!("{id} overview: {e}"));
            }
            if !role_evidence.is_empty() {
                role_evidence.sort_by_key(|(at, _)| *at);
                let label = role_evidence
                    .iter()
                    .take(8)
                    .map(|(_, note)| note.as_str())
                    .collect::<Vec<_>>()
                    .join("; ");
                let times = role_evidence.iter().map(|(at, _)| *at).take(8).collect();
                if let Err(e) = render_samples(format!("role timing ({label})"), times) {
                    result.missing.push(format!("{id} role timing: {e}"));
                }
            }
            let windows: Vec<_> = result
                .findings
                .iter()
                .filter(|finding| finding.format == *id)
                .take(3)
                .map(|finding| finding.at)
                .collect();
            for at in windows {
                let times = (-2..=2)
                    .map(|i| Time(at.0 + frame.0 * i).clamp(from, last))
                    .collect();
                if let Err(e) = render_samples(format!("around {at}"), times) {
                    result.missing.push(format!("{id} transition: {e}"));
                }
            }
            if comp.seamless_loop && from == Time::ZERO && to == comp.duration {
                let seam = vec![
                    (last - frame).max(from),
                    last,
                    from,
                    (from + frame).min(last),
                ];
                let motion_delta = |a: &(Vec<u8>, u32, u32), b: &(Vec<u8>, u32, u32)| {
                    a.0.iter()
                        .zip(&b.0)
                        .map(|(&x, &y)| u64::from(x.abs_diff(y)))
                        .sum::<u64>() as f64
                        / (a.0.len().max(1) as f64 * 255.0)
                };
                let frames = seam
                    .iter()
                    .map(|&t| server.render(&project, &inherited, Some(id), t, 0.25))
                    .collect::<Result<Vec<_>, _>>();
                if let Ok(frames) = frames {
                    let between = motion_delta(&frames[1], &frames[2]);
                    let nearby = motion_delta(&frames[0], &frames[1])
                        .max(motion_delta(&frames[2], &frames[3]));
                    if between > (nearby * 3.0).max(0.025) {
                        result.findings.push(Finding {
                            kind: "loop_seam_candidate".into(), format: id.clone(), at: last, layers: Vec::new(),
                            reading: None,
                            detail: "The end-to-start frame change is substantially larger than nearby motion.".into(),
                        });
                    }
                }
                if let Err(e) = render_samples("loop seam (end → start)".into(), seam) {
                    result.missing.push(format!("{id} loop: {e}"));
                }
            }
            for cue in comp
                .motion_cues
                .iter()
                .filter(|cue| cue.at >= from && cue.at < to)
            {
                let actual = comp
                    .layer(&cue.audio)
                    .filter(|layer| !layer.hidden)
                    .map(|layer| layer.start + cue.offset);
                if actual.is_none_or(|at| (at - cue.at).as_secs_f64().abs() > frame.as_secs_f64()) {
                    result.findings.push(Finding {
                        kind: "cue_alignment".into(), format: id.clone(), at: cue.at, layers: vec![cue.audio.0.clone()],
                        reading: None,
                        detail: format!("Authored sound cue '{}' is absent or more than one frame from its visual event.", cue.id),
                    });
                }
            }
            if resolved.has_sound(comp) {
                if (to - from).as_secs_f64() > 120.0 {
                    result
                        .missing
                        .push(format!("{id} mix: review at most 120 seconds at a time"));
                } else {
                    let mut mixer = motioon_media::Mixer::new(&root);
                    let at =
                        (from.as_secs_f64() * f64::from(motioon_media::SAMPLE_RATE)).round() as i64;
                    let frames = ((to - from).as_secs_f64() * f64::from(motioon_media::SAMPLE_RATE))
                        .ceil() as usize;
                    let measured =
                        motioon_media::measure_loudness(&mixer.mix(&resolved, comp, at, frames));
                    result.mix.push(MixMeasurement {
                        format: id.clone(),
                        integrated_lufs: measured.integrated,
                        peak_dbfs: measured.peak_db.is_finite().then_some(measured.peak_db),
                    });
                    if measured.peak_db > -0.5 {
                        result.findings.push(Finding {
                            kind: "mix_peak".into(),
                            format: id.clone(),
                            at: from,
                            layers: Vec::new(),
                            reading: None,
                            detail: format!(
                                "Mix peak {:.2} dBFS; integrated loudness {:?} LUFS.",
                                measured.peak_db, measured.integrated
                            ),
                        });
                    }
                }
            }
        }
        if cancelled() {
            return Err("motion review interrupted".into());
        }
        // Craft: whether the edit feels directed (frozen stretches, one entrance everywhere,
        // banned moves), read from the document once for every format. A banned move goes
        // first: the brief rules it out.
        let brand_banned = {
            use motioon_model::LockExt;
            let s = server.session.locked();
            s.workspace()
                .map(|w| w.workspace().motion.banned.clone())
                .unwrap_or_default()
        };
        let options = crate::story::craft_options(&project, &brand_banned);
        if let Some(comp) = project.main_composition() {
            let format = result.formats.first().cloned().unwrap_or_default();
            let mut banned = Vec::new();
            for f in motioon_model::craft::review(&project, comp, &options) {
                let whole_video = f.to == f.at && f.at == Time::ZERO;
                if !whole_video && (f.at >= to || f.to.max(f.at) < from) {
                    continue;
                }
                let finding = Finding {
                    kind: format!("craft_{}", f.kind.id()),
                    format: format.clone(),
                    at: f.at,
                    layers: f.layers,
                    detail: format!("{} Fix: {}", f.detail, f.fix),
                    reading: None,
                };
                if f.kind == motioon_model::craft::CraftKind::BannedMove {
                    banned.push(finding);
                } else {
                    result.findings.push(finding);
                }
            }
            result.findings.splice(0..0, banned);
        }
        Ok((result, evidence))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fade_in_does_not_make_a_readable_hold_look_like_one_frame() {
        let frame = Time::from_secs_f64(1. / 30.);
        let end = Time::from_secs_f64(15.);
        let times = (0..120).map(|n| {
            (
                Time::from_secs_f64(11.) + Time(n * frame.0),
                (18..120).contains(&n),
            )
        });
        let (from, to) = longest_readable_run(times, frame, end);
        let measured = (to - from).as_secs_f64();
        assert!((measured - 3.4).abs() < 0.01);
        // Ten words need 3.33 s at 3 words a second.
        assert!(needs_reading_review(0.48, reading_guideline(10), frame));
        assert!(!needs_reading_review(
            measured,
            reading_guideline(10),
            frame
        ));
        let (from, to) =
            longest_readable_run((0..24).map(|n| (Time(n * frame.0), n != 12)), frame, end);
        assert_eq!(
            to - from,
            Time(12 * frame.0),
            "an invisible frame splits the hold"
        );
    }
}
