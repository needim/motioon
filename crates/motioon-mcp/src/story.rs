//! What agents read about the storyboard: the text with what the timeline holds beside it.

use super::*;
use motioon_model::storyboard;

/// The difference between two lengths worth mentioning: more than a frame at 30 fps.
fn differs(a: Time, b: Time) -> bool {
    (a.0 - b.0).abs() > Time::from_secs_f64(1.0 / 30.0).0
}

fn seconds(t: Time) -> String {
    t.rounded_to_ms().to_string()
}

/// One line for each scene: where it is on the timeline against what the storyboard says.
pub(super) fn timeline_lines(project: &Project) -> Vec<String> {
    let Some(main) = project.main_composition() else {
        return Vec::new();
    };
    let written = storyboard::scenes(&project.storyboard);
    let ranges = storyboard::ranges(main);
    let mut lines = Vec::new();
    for s in &written {
        let wrote = s.length.map(|l| format!("written {}", seconds(l)));
        match ranges.iter().find(|(name, ..)| *name == s.name) {
            Some(&(_, a, b)) => {
                let len = Time(b.0 - a.0);
                let note = match s.length {
                    Some(l) if differs(len, l) => {
                        let (more, by) = if len > l {
                            ("longer", len - l)
                        } else {
                            ("shorter", l - len)
                        };
                        format!(
                            " ({}: {} {more})",
                            wrote.clone().unwrap_or_default(),
                            seconds(by)
                        )
                    }
                    Some(_) => format!(" ({})", wrote.clone().unwrap_or_default()),
                    None => String::new(),
                };
                let empty = if len == Time::ZERO { " EMPTY" } else { "" };
                lines.push(format!(
                    "- {}: {}–{}, {}{note}{empty}",
                    s.name,
                    seconds(a),
                    seconds(b),
                    seconds(len)
                ));
            }
            None => lines.push(format!(
                "- {}: not on the timeline yet{}",
                s.name,
                wrote.map(|w| format!(" ({w})")).unwrap_or_default()
            )),
        }
    }
    for &(name, a, b) in &ranges {
        if !written.iter().any(|s| s.name == name) {
            lines.push(format!(
                "- \"{name}\" {}–{}: on the timeline but not in the storyboard",
                seconds(a),
                seconds(b)
            ));
        }
    }
    lines
}

/// `get_storyboard`: the text, then the scenes on the timeline.
pub(super) fn report(project: &Project) -> String {
    if project.storyboard.trim().is_empty() {
        let placed = project.main_composition().map_or(0, |c| c.scenes.len());
        let mut out = "The project has no storyboard yet. Write one with write_storyboard: a brief, then a \"## \" heading per scene (get_docs topic \"storyboard\").".to_string();
        if placed > 0 {
            out.push_str(&format!(
                "\n{placed} scene range(s) are on the timeline without one:\n"
            ));
            out.push_str(&timeline_lines(project).join("\n"));
        }
        return out;
    }
    let scenes = storyboard::scenes(&project.storyboard);
    let main = project.main_composition();
    let placed = scenes
        .iter()
        .filter(|s| main.is_some_and(|m| m.scenes.iter().any(|x| x.name == s.name)))
        .count();
    let mut out = format!(
        "Storyboard: {} scene(s), {placed} on the timeline{}.\n\n{}\n",
        scenes.len(),
        main.map(|m| format!(" (main composition, {})", seconds(m.duration)))
            .unwrap_or_default(),
        project.storyboard.trim_end()
    );
    let lines = timeline_lines(project);
    if !lines.is_empty() {
        out.push_str("\nOn the timeline:\n");
        out.push_str(&lines.join("\n"));
        out.push('\n');
    }
    out
}

/// The scenes `check_storyboard` looks at: one by name, or every scene on the timeline.
pub(super) fn chosen<'a>(
    project: &'a Project,
    scene: Option<&str>,
) -> Result<Vec<(&'a str, Time, Time)>, String> {
    let main = project
        .main_composition()
        .ok_or("the project has no main composition")?;
    let ranges = storyboard::ranges(main);
    let list = |r: &[(&str, Time, Time)]| {
        if r.is_empty() {
            "none".to_string()
        } else {
            r.iter().map(|(n, ..)| *n).collect::<Vec<_>>().join(", ")
        }
    };
    match scene {
        Some(name) => {
            let name = storyboard::scene_name(name);
            ranges
                .iter()
                .find(|(n, ..)| *n == name)
                .map(|r| vec![*r])
                .ok_or_else(|| format!("no scene '{name}' on the timeline (scenes: {}). Place it with the set_scene operation. Nothing was changed.", list(&ranges)))
        }
        None if ranges.is_empty() => Err("no scene is on the timeline yet: place each scene with the set_scene operation of apply_ops, then check. Nothing was changed.".into()),
        None => Ok(ranges),
    }
}

/// What a scene's range holds, for comparing with what the storyboard says about it.
pub(super) fn facts(project: &Project, name: &str, a: Time, b: Time) -> String {
    let main = project.main_composition().expect("checked by `chosen`");
    let written = storyboard::scenes(&project.storyboard)
        .into_iter()
        .find(|s| s.name == name);
    let mut out = match &written {
        Some(s) => format!(
            "## {}\n{}\n",
            s.heading,
            if s.body.is_empty() {
                "(nothing written under it)"
            } else {
                &s.body
            }
        ),
        None => format!("## {name}\n(not in the storyboard)\n"),
    };
    let len = Time(b.0 - a.0);
    out.push_str(&format!(
        "Timeline: {}–{}, {}{}\n",
        seconds(a),
        seconds(b),
        seconds(len),
        written
            .and_then(|s| s.length)
            .map(|l| format!(" (written {})", seconds(l)))
            .unwrap_or_default()
    ));
    let mut seen = Vec::new();
    let mut heard = Vec::new();
    let mut said = Vec::new();
    for l in &main.layers {
        if !(l.start < b && l.end(main.duration) > a) || l.hidden {
            continue;
        }
        let line = describe_layer(l);
        match &l.kind {
            LayerKind::Audio(_) => heard.push(line),
            LayerKind::Captions(c) => {
                let words: Vec<&str> = c
                    .words
                    .iter()
                    .filter(|w| {
                        let at = l.start + w.t;
                        at >= a && at < b
                    })
                    .map(|w| w.text.as_str())
                    .collect();
                if !words.is_empty() {
                    said.push(words.join(" "));
                }
                seen.push(line);
            }
            _ => seen.push(line),
        }
    }
    let join = |v: &[String]| {
        if v.is_empty() {
            "nothing".to_string()
        } else {
            v.join("; ")
        }
    };
    out.push_str(&format!("Seen: {}\n", join(&seen)));
    out.push_str(&format!("Heard: {}\n", join(&heard)));
    if !said.is_empty() {
        out.push_str(&format!("Said (captions): \"{}\"\n", said.join(" ")));
    }
    out
}

/// What the craft review measures the project against: the brief's Banned line and the
/// brand's banned moves, and the longest hold its Rhythm states.
pub(crate) fn craft_options(
    project: &Project,
    brand_banned: &[String],
) -> motioon_model::craft::CraftOptions {
    let direction = storyboard::direction(&project.storyboard);
    let mut options = motioon_model::craft::CraftOptions::default();
    if let Some(hold) = motioon_model::craft::max_hold(&direction.rhythm) {
        options.max_still = hold;
    }
    options.banned = direction.banned;
    for item in brand_banned {
        if !options.banned.iter().any(|b| b.eq_ignore_ascii_case(item)) {
            options.banned.push(item.clone());
        }
    }
    options
}

/// The craft findings as `check_craft` and the motion review write them.
pub(crate) fn craft_lines(findings: &[motioon_model::craft::CraftFinding]) -> Vec<String> {
    findings
        .iter()
        .map(|f| {
            let when = if f.to > f.at {
                format!(" {}–{}", seconds(f.at), seconds(f.to))
            } else if f.at > Time::ZERO {
                format!(" at {}", seconds(f.at))
            } else {
                String::new()
            };
            let layers = if f.layers.is_empty() {
                String::new()
            } else {
                format!(" [{}]", f.layers.join(", "))
            };
            format!(
                "- {}{when}{layers}: {} Fix: {}",
                f.kind.id(),
                f.detail,
                f.fix
            )
        })
        .collect()
}

/// What the brief's direction lacks, as a line for the storyboard tools ("" when complete).
pub(crate) fn direction_note(project: &Project, brand_banned: &[String]) -> String {
    let direction = storyboard::direction(&project.storyboard);
    let missing = direction.missing();
    let mut out = String::new();
    if !missing.is_empty() {
        out.push_str(&format!(
            "\nThe brief has no {} line yet. A video without a direction comes out as a template: write the Idea (one sentence the whole video hangs on), the Look, the Rhythm (the tempo, the longest hold) and what is Banned before the scenes (get_docs topic \"craft\").",
            missing.join(", ")
        ));
    }
    let unlisted: Vec<&str> = brand_banned
        .iter()
        .filter(|b| !direction.banned.iter().any(|d| d.eq_ignore_ascii_case(b)))
        .map(String::as_str)
        .collect();
    if !unlisted.is_empty() {
        out.push_str(&format!(
            "\nThe brand bans {}: they count as banned in this video too.",
            unlisted.join(", ")
        ));
    }
    out
}
