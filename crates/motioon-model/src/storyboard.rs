//! The storyboard: the story a video tells, as markdown.
//!
//! A brief at the top, then one `## ` heading per scene, in order; everything under a heading
//! belongs to that scene. Nothing else is required: the agent and the person write it as text,
//! and the agent compares it with what the timeline holds instead of the app parsing fields.
//! The heading may carry the scene's length after its name (`## Hook · 2 s`), which is read
//! so it can be set against the length on the timeline.
//!
//! The text lives in a file of its own next to the document (`storyboard.md` in a bundle),
//! owned by the session like `project.json`. The scenes placed on the timeline are
//! [`crate::Composition::scenes`], named after the headings.

use std::path::{Path, PathBuf};

use crate::command::Command;
use crate::document::{Composition, Project};
use crate::time::Time;

/// The storyboard file of a document: `storyboard.md` beside `project.json` in a bundle,
/// `<name>.storyboard.md` beside a plain `<name>.json`.
pub fn file_for(project_file: &Path) -> PathBuf {
    if project_file
        .file_name()
        .is_some_and(|n| n == crate::bundle::PROJECT_FILE)
    {
        project_file.with_file_name(crate::bundle::STORYBOARD_FILE)
    } else {
        project_file.with_extension(crate::bundle::STORYBOARD_FILE)
    }
}

/// Reads the storyboard of the document at `project_file`; none is an empty text.
pub fn read(project_file: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(file_for(project_file)) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// Writes the storyboard next to the document, atomically, only when it changed. An empty
/// storyboard removes the file.
pub fn write(project_file: &Path, text: &str) -> std::io::Result<()> {
    let file = file_for(project_file);
    if text.trim().is_empty() {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    // Every command saves the document; `write_atomic` leaves the file alone when the text is
    // the same.
    crate::bundle::write_atomic(&file, text)
}

/// One scene of the storyboard: a `## ` heading and what is under it.
#[derive(Clone, Debug, PartialEq)]
pub struct StoryScene {
    /// The heading without its length: what the scene is called on the timeline.
    pub name: String,
    /// The heading line as written, without the `## `.
    pub heading: String,
    /// The length written in the heading, if any.
    pub length: Option<Time>,
    /// The text under the heading, up to the next one.
    pub body: String,
}

/// The text before the first scene: the brief.
pub fn brief(text: &str) -> &str {
    let mut offset = 0;
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if !fenced && heading_of(line).is_some() {
            return text[..offset].trim();
        }
        offset += line.len();
    }
    text.trim()
}

/// A fact a brief states on a line of its own or run together with others ("Goal: …. Audience:
/// …."). The editor shows them; `write_storyboard`'s description asks agents for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BriefLabel {
    Goal,
    Audience,
    Platforms,
    Length,
    Tone,
    CallToAction,
    Skill,
    Look,
    Idea,
    Rhythm,
    Banned,
}

crate::names::named!(all BriefLabel {
    Goal => "goal", "Goal", "";
    Audience => "audience", "Audience", "";
    Platforms => "platforms", "Platforms", "";
    Length => "length", "Length", "";
    Tone => "tone", "Tone", "";
    CallToAction => "call_to_action", "Call to action", "";
    Skill => "skill", "Skill", "the workspace skill the video follows";
    Look => "look", "Look", "the visual language: palette, type, texture, how things are drawn";
    Idea => "idea", "Idea", "the one-sentence concept the whole video hangs on";
    Rhythm => "rhythm", "Rhythm", "the tempo: the beat, how often something changes, the longest hold";
    Banned => "banned", "Banned", "moves the video never uses (crossfades, blur-ins, …)";
});

/// The creative direction a brief states: its `Idea:`, `Look:`, `Rhythm:` and `Banned:` lines.
/// What makes a video one thing rather than a list of scenes; agents write it before the
/// scenes and build to it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Direction {
    pub idea: String,
    pub look: String,
    pub rhythm: String,
    /// The banned moves, one per item ("crossfades", "blur-ins").
    pub banned: Vec<String>,
}

impl Direction {
    pub fn is_empty(&self) -> bool {
        self.idea.is_empty()
            && self.look.is_empty()
            && self.rhythm.is_empty()
            && self.banned.is_empty()
    }

    /// The labels of the direction the brief does not state, as they are written.
    pub fn missing(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.idea.is_empty() {
            out.push(BriefLabel::Idea.label());
        }
        if self.look.is_empty() {
            out.push(BriefLabel::Look.label());
        }
        if self.rhythm.is_empty() {
            out.push(BriefLabel::Rhythm.label());
        }
        if self.banned.is_empty() {
            out.push(BriefLabel::Banned.label());
        }
        out
    }

    /// The direction as brief lines, for a prompt or a report.
    pub fn lines(&self) -> String {
        let mut out = Vec::new();
        for (label, value) in [
            (BriefLabel::Idea, self.idea.clone()),
            (BriefLabel::Look, self.look.clone()),
            (BriefLabel::Rhythm, self.rhythm.clone()),
            (BriefLabel::Banned, self.banned.join(", ")),
        ] {
            if !value.is_empty() {
                out.push(format!("{}: {value}", label.label()));
            }
        }
        out.join("\n")
    }
}

/// The brief's direction (see [`Direction`]). A list after `Banned:` is split at commas,
/// semicolons and " and "; "none" bans nothing.
pub fn direction(text: &str) -> Direction {
    let mut out = Direction::default();
    for line in brief(text).lines().map(str::trim).filter(|l| !l.is_empty()) {
        let line = unlisted(line).replace("**", "");
        for part in split_labels(&line) {
            match labelled(BriefLabel::ALL, part, true) {
                Some((BriefLabel::Idea, rest)) => out.idea = rest,
                Some((BriefLabel::Look, rest)) => out.look = rest,
                Some((BriefLabel::Rhythm, rest)) => out.rhythm = rest,
                Some((BriefLabel::Banned, rest)) => {
                    out.banned = rest
                        .replace(" and ", ",")
                        .split([',', ';'])
                        .map(|s| s.trim().trim_end_matches('.').trim().to_string())
                        .filter(|s| {
                            !s.is_empty()
                                && !["none", "nothing", "-", "n/a"]
                                    .contains(&s.to_lowercase().as_str())
                        })
                        .collect()
                }
                _ => {}
            }
        }
    }
    out
}

/// What a line under a scene heading says ("Visual: …").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneLabel {
    Purpose,
    Priority,
    Visual,
    OnScreen,
    Audio,
}

crate::names::named!(all SceneLabel {
    Purpose => "purpose", "Purpose", "";
    Priority => "priority", "Priority", "must keep / can shorten / can cut";
    Visual => "visual", "Visual", "";
    OnScreen => "on_screen", "On screen", "";
    Audio => "audio", "Audio", "";
});

/// The label a line starts with (any case; followed by its colon when `colon`), and the text
/// after it and its colon.
fn labelled<T: Copy + crate::names::Named>(
    all: &[T],
    line: &str,
    colon: bool,
) -> Option<(T, String)> {
    let lower = line.to_lowercase();
    all.iter().find_map(|&l| {
        let label = l.entry().label;
        let key = label.to_lowercase() + if colon { ":" } else { "" };
        lower.starts_with(&key).then(|| {
            let rest = line[label.len()..].trim_start_matches(':').trim();
            (l, rest.to_string())
        })
    })
}

/// A line without its list marker ("- ", "* ").
fn unlisted(line: &str) -> &str {
    let line = line.trim();
    line.strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .unwrap_or(line)
}

/// A scene's lines, by what they say. Lines that name none of the labels are kept as `rest`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneFields {
    pub purpose: String,
    pub priority: String,
    pub visual: String,
    pub on_screen: String,
    pub audio: String,
    pub rest: String,
}

/// Reads a scene's "Purpose: … Priority: must keep." / "Visual: …" / "On screen: …" /
/// "Audio: …" lines.
pub fn scene_fields(scene: &StoryScene) -> SceneFields {
    let mut f = SceneFields::default();
    for line in scene.body.lines() {
        // Bold labels ("- **Visual:** …") read as the plain label.
        let line = unlisted(line).replace("**", "").replace("__", "");
        let line = line.trim();
        match labelled(SceneLabel::ALL, line, false) {
            Some((SceneLabel::Purpose, rest)) => {
                // The priority is often written on the purpose's line.
                let key = format!("{}:", SceneLabel::Priority.label().to_lowercase());
                match rest.to_lowercase().find(&key) {
                    Some(i) => {
                        f.purpose = rest[..i].trim().to_string();
                        f.priority = rest[i + key.len()..]
                            .trim()
                            .trim_end_matches('.')
                            .to_string();
                    }
                    None => f.purpose = rest,
                }
            }
            Some((SceneLabel::Priority, rest)) => {
                f.priority = rest.trim_end_matches('.').to_string()
            }
            Some((SceneLabel::Visual, rest)) => f.visual = rest,
            Some((SceneLabel::OnScreen, rest)) => f.on_screen = rest,
            Some((SceneLabel::Audio, rest)) => f.audio = rest,
            None if !line.is_empty() => {
                if !f.rest.is_empty() {
                    f.rest.push('\n');
                }
                f.rest.push_str(line);
            }
            None => {}
        }
    }
    f
}

/// The brief's facts: its title, its goal sentence, and the other labelled lines as chips
/// ("Audience: creators").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BriefFacts {
    pub title: String,
    pub goal: String,
    pub chips: Vec<String>,
}

pub fn brief_facts(text: &str) -> BriefFacts {
    let mut out = BriefFacts::default();
    for line in brief(text).lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(t) = line.strip_prefix("# ") {
            out.title = t.trim().to_string();
            continue;
        }
        // Bold labels ("- **Goal:** …") read as the plain label.
        let line = unlisted(line).replace("**", "");
        // "Goal: …. Audience: …. Length: 9 s." can share a line: split at the known labels.
        for part in split_labels(&line) {
            match labelled(BriefLabel::ALL, part, true) {
                Some((BriefLabel::Goal, rest)) => out.goal = rest,
                Some(_) => out.chips.push(part.trim_end_matches('.').to_string()),
                None if out.goal.is_empty() => out.goal = part.to_string(),
                None => {}
            }
        }
    }
    out
}

/// A line cut where each brief label ("Audience:") starts.
fn split_labels(line: &str) -> Vec<&str> {
    let mut cuts: Vec<usize> = BriefLabel::ALL
        .iter()
        .flat_map(|l| {
            line.match_indices(&format!("{}:", l.label()))
                .map(|(i, _)| i)
                .collect::<Vec<_>>()
        })
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    if cuts.first() != Some(&0) {
        cuts.insert(0, 0);
    }
    let mut out = Vec::new();
    for (i, &a) in cuts.iter().enumerate() {
        let b = cuts.get(i + 1).copied().unwrap_or(line.len());
        let part = line[a..b].trim();
        if !part.is_empty() {
            out.push(part);
        }
    }
    out
}

/// The skill the brief says the video follows: a `Skill: customer-story` line in the brief
/// (a list item, bold or a code span around the id are fine).
pub fn skill(text: &str) -> Option<String> {
    brief(text).lines().find_map(|line| {
        let line = line.trim().trim_start_matches(['-', '*', ' ']);
        let lower = line.to_ascii_lowercase();
        let rest = lower
            .strip_prefix("skill:")
            .or_else(|| lower.strip_prefix("skill**:"))
            .map(|_| line.split_once(':').map_or("", |(_, r)| r))?;
        let id = rest
            .trim()
            .trim_matches(['*', '`', ' '])
            .split_whitespace()
            .next()?
            .trim_matches(['`', '*', '.', ','])
            .to_string();
        // "Skill: none" (or "-", "n/a") says the video follows no skill, as agents write it.
        let none = ["none", "no", "-", "—", "n/a", "na", "null"]
            .contains(&id.to_ascii_lowercase().as_str());
        (!id.is_empty() && !none).then_some(id)
    })
}

/// The storyboard with its brief saying it follows `skill` (`None`: says no skill): the
/// `Skill:` line replaced, or added at the end of the brief.
pub fn with_skill(text: &str, skill: Option<&str>) -> String {
    let brief_len = brief(text).len();
    let start = text.find(brief(text)).unwrap_or(0);
    let (head, rest) = text.split_at(start + brief_len);
    let mut lines: Vec<&str> = head
        .lines()
        .filter(|l| {
            let l = l
                .trim()
                .trim_start_matches(['-', '*', ' '])
                .to_ascii_lowercase();
            !(l.starts_with("skill:") || l.starts_with("skill**:"))
        })
        .collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let line = skill.map(|s| format!("Skill: {s}"));
    let mut out = lines.join("\n");
    if let Some(line) = line {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&line);
    }
    let rest = rest.trim_start_matches('\n');
    if !rest.is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(rest);
    } else if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// The scenes, in the order they are written. Headings inside code blocks are not scenes.
pub fn scenes(text: &str) -> Vec<StoryScene> {
    let mut out: Vec<StoryScene> = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        match heading_of(line).filter(|_| !fenced) {
            Some(heading) => out.push(StoryScene {
                name: scene_name(heading),
                heading: heading.to_string(),
                length: written_length(heading),
                body: String::new(),
            }),
            None => {
                if let Some(s) = out.last_mut() {
                    s.body.push_str(line);
                    s.body.push('\n');
                }
            }
        }
    }
    for s in &mut out {
        s.body = s.body.trim().to_string();
    }
    out
}

/// The storyboard without the scene `name` (its heading and its text, up to the next
/// scene), or `None` when it has no such scene.
pub fn without_scene(text: &str, name: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    let (mut fenced, mut skipping, mut found) = (false, false, false);
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if let Some(heading) = heading_of(line).filter(|_| !fenced) {
            skipping = !found && scene_name(heading) == name;
            found |= skipping;
        }
        if !skipping {
            out.push(line);
        }
    }
    if !found {
        return None;
    }
    let joined = out.join("\n");
    // No run of blank lines where the scene was.
    let mut tidy = String::new();
    for line in joined.trim_end().lines() {
        if line.trim().is_empty() && tidy.ends_with("\n\n") {
            continue;
        }
        tidy.push_str(line);
        tidy.push('\n');
    }
    Some(tidy)
}

/// A level-two heading's text (`## Hook · 2 s` → `Hook · 2 s`).
fn heading_of(line: &str) -> Option<&str> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line.trim_start_matches(' ').strip_prefix("## ")?;
    let rest = rest.trim().trim_end_matches('#').trim();
    (!rest.is_empty()).then_some(rest)
}

/// A heading's scene name: the text before a length or a note after it
/// (`Hook · 2 s`, `Hook — 2s`, `Hook | 2 s`, `Hook (2 s)` → `Hook`).
pub fn scene_name(heading: &str) -> String {
    let cut = ['·', '—', '–', '|', '(']
        .iter()
        .filter_map(|c| heading.find(*c))
        .chain(heading.find(" - "))
        .min()
        .unwrap_or(heading.len());
    let name = heading[..cut].trim();
    if name.is_empty() {
        heading.trim()
    } else {
        name
    }
    .to_string()
}

/// The length written after a heading's name: `2 s`, `2s`, `1.5 sec`, `3 seconds`, `4 sn`.
fn written_length(heading: &str) -> Option<Time> {
    let name = scene_name(heading);
    let tail = heading.get(name.len()..).unwrap_or_default();
    let chars: Vec<char> = tail.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == ',')
            {
                i += 1;
            }
            let number: String = chars[start..i].iter().collect::<String>().replace(',', ".");
            let mut j = i;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            let unit: String = chars[j..]
                .iter()
                .take_while(|c| c.is_alphabetic())
                .collect();
            let unit = unit.to_lowercase();
            if matches!(
                unit.as_str(),
                "s" | "sec" | "secs" | "second" | "seconds" | "sn" | "saniye"
            ) && let Ok(secs) = number.parse::<f64>()
                && secs > 0.0
            {
                return Some(Time::from_secs_f64(secs));
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Where each scene of a composition is: name, start and end (the next scene's start, or the
/// composition's end).
pub fn ranges(comp: &Composition) -> Vec<(&str, Time, Time)> {
    comp.scenes
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let end = comp.scenes.get(i + 1).map_or(comp.duration, |n| n.start);
            (s.name.as_str(), s.start, end.max(s.start))
        })
        .collect()
}

/// The commands that replace the storyboard with `text`: the text itself, and a rename of each
/// placed scene whose heading was renamed. A heading counts as renamed when the storyboard
/// keeps its number of scenes and the scene at the same place got a new name that is not
/// placed yet, so "## Hook" becoming "## Opening" keeps its range on the timeline.
pub fn replace_commands(project: &Project, text: String) -> Vec<Command> {
    let old = scenes(&project.storyboard);
    let new = scenes(&text);
    let mut commands = vec![Command::SetStoryboard { text }];
    let Some(main) = project.main_composition() else {
        return commands;
    };
    let placed = |name: &str| main.scenes.iter().any(|s| s.name == name);
    if old.len() == new.len() {
        for (o, n) in old.iter().zip(&new) {
            let kept = new.iter().any(|x| x.name == o.name);
            if o.name != n.name && placed(&o.name) && !kept && !placed(&n.name) {
                commands.push(Command::SetScene {
                    comp: None,
                    name: o.name.clone(),
                    start: None,
                    rename: Some(n.name.clone()),
                    remove: false,
                });
            }
        }
    }
    commands
}

/// The storyboard with one piece of text replaced by another: refused when the piece is not
/// there or is there more than once, so an edit never lands in the wrong scene.
pub fn edit(text: &str, old: &str, new: &str) -> Result<String, String> {
    if old.is_empty() {
        return Err("`old` is empty: give the text to replace (write_storyboard writes the whole storyboard)".into());
    }
    match text.matches(old).count() {
        0 => Err(format!(
            "the storyboard does not contain {old:?} (get_storyboard shows it as it is now)"
        )),
        1 => Ok(text.replacen(old, new, 1)),
        n => Err(format!(
            "the storyboard contains {old:?} {n} times: give more of the text around it so it is found once"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brief_states_its_direction() {
        let d = direction(
            "# Launch\n\nGoal: sign-ups.\n- **Idea:** one continuous take, every scene grows out of the last.\nLook: warm off-white, black UI. Rhythm: 120 BPM, a change on every beat.\nBanned: crossfades, blur-ins and glows.\n\n## Open · 2s\nIdea: not the brief's.\n",
        );
        assert_eq!(
            d.idea,
            "one continuous take, every scene grows out of the last."
        );
        assert_eq!(d.look, "warm off-white, black UI.");
        assert_eq!(d.rhythm, "120 BPM, a change on every beat.");
        assert_eq!(d.banned, ["crossfades", "blur-ins", "glows"]);
        assert!(d.missing().is_empty());
    }

    #[test]
    fn a_brief_without_a_direction_says_what_it_lacks() {
        let d = direction("# T\n\nGoal: sign-ups. Banned: none.\n");
        assert!(d.is_empty());
        assert_eq!(d.missing(), ["Idea", "Look", "Rhythm", "Banned"]);
    }

    #[test]
    fn a_scene_reads_as_its_lines() {
        let s = scenes(
            "# T\n\n## Hook · 2 s\nPurpose: stop the scroll. Priority: must keep.\nVisual: a clock.\nOn screen: \"1:47 AM\"\nAudio: a tick.\nAlso a mug.\n",
        );
        let f = scene_fields(&s[0]);
        assert_eq!(f.purpose, "stop the scroll.");
        assert_eq!(f.priority, "must keep");
        assert_eq!(f.visual, "a clock.");
        assert_eq!(f.on_screen, "\"1:47 AM\"");
        assert_eq!(f.audio, "a tick.");
        assert_eq!(f.rest, "Also a mug.");
    }

    #[test]
    fn a_scene_written_in_markdown_reads_the_same() {
        let s = scenes(
            "# T\n\n## Hook · 2 s\n**Purpose:** stop the scroll.\n- **Priority:** must keep.\n* **Visual:** a clock.\n",
        );
        let f = scene_fields(&s[0]);
        assert_eq!(f.purpose, "stop the scroll.");
        assert_eq!(f.priority, "must keep");
        assert_eq!(f.visual, "a clock.");
        assert_eq!(f.rest, "");
    }

    #[test]
    fn a_brief_written_in_markdown_reads_the_same() {
        let b = brief_facts("# Launch\n\n**Goal:** sign-ups.\n- **Audience:** creators.\n");
        assert_eq!(b.goal, "sign-ups.");
        assert_eq!(b.chips, vec!["Audience: creators"]);
    }

    #[test]
    fn a_brief_reads_as_a_goal_and_facts() {
        let b = brief_facts(
            "# Launch\n\nGoal: sign-ups for the beta. Audience: indie creators. Length: 15 s.\nCall to action: Join the beta.\n\n## Hook\n",
        );
        assert_eq!(b.title, "Launch");
        assert_eq!(b.goal, "sign-ups for the beta.");
        assert_eq!(
            b.chips,
            vec![
                "Audience: indie creators",
                "Length: 15 s",
                "Call to action: Join the beta"
            ]
        );
    }

    #[test]
    fn the_brief_names_its_skill_and_it_can_be_changed() {
        let text = "# Launch\n\nGoal: show the beta.\nSkill: `product-launch`\n\n## Hook · 2 s\nVisual: the logo.\n";
        assert_eq!(super::skill(text).as_deref(), Some("product-launch"));
        assert_eq!(
            super::skill("- **Skill:** how-to\n\n## A\n").as_deref(),
            Some("how-to")
        );
        // A Skill line inside a scene is not the brief's.
        assert_eq!(super::skill("# T\n\n## A\nSkill: x\n"), None);
        // "none" and the like say there is no skill.
        for none in ["none", "None.", "-", "n/a"] {
            assert_eq!(
                super::skill(&format!("# T\n\nSkill: {none}\n\n## A\n")),
                None,
                "{none}"
            );
        }
        let changed = super::with_skill(text, Some("how-to"));
        assert_eq!(super::skill(&changed).as_deref(), Some("how-to"));
        assert!(
            changed.contains("Goal: show the beta.\nSkill: how-to\n\n## Hook · 2 s"),
            "{changed}"
        );
        let none = super::with_skill(text, None);
        assert_eq!(super::skill(&none), None);
        assert_eq!(super::scenes(&none).len(), 1);
        assert_eq!(
            super::skill(&super::with_skill("", Some("how-to"))).as_deref(),
            Some("how-to")
        );
    }

    #[test]
    fn a_scene_is_taken_out_of_the_storyboard_with_its_text() {
        let text = "Brief: a teaser\n\n## Hook · 2s\nA question.\n\n## Scene 4 · 2s\n\n## End · 3s\nThe logo.\n";
        let out = without_scene(text, "Scene 4").unwrap();
        assert_eq!(
            scenes(&out)
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["Hook", "End"]
        );
        assert!(
            out.contains("A question.\n\n## End · 3s\nThe logo.\n"),
            "{out:?}"
        );
        let last = without_scene(text, "End").unwrap();
        assert!(last.ends_with("## Scene 4 · 2s\n"), "{last:?}");
        assert!(without_scene(text, "Missing").is_none());
    }

    const BOARD: &str = "# Launch teaser\n\nGoal: sign-ups. Length: 15 s.\n\n## Hook · 2 s\nPurpose: stop the scroll.\n\n## Problem — 4.5s\nVisual: dragging keyframes.\n\n```\n## not a scene\n```\n\n## CTA\nLogo, URL.\n";

    #[test]
    fn scenes_are_the_level_two_headings_outside_code() {
        let s = scenes(BOARD);
        let names: Vec<&str> = s.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Hook", "Problem", "CTA"]);
        assert_eq!(s[0].length, Some(Time::from_secs_f64(2.0)));
        assert_eq!(s[1].length, Some(Time::from_secs_f64(4.5)));
        assert_eq!(s[2].length, None);
        assert_eq!(s[0].body, "Purpose: stop the scroll.");
        assert!(s[1].body.contains("## not a scene"));
        assert_eq!(
            brief(BOARD),
            "# Launch teaser\n\nGoal: sign-ups. Length: 15 s."
        );
    }

    #[test]
    fn a_heading_names_its_scene_without_its_length() {
        assert_eq!(scene_name("Hook (2 s)"), "Hook");
        assert_eq!(scene_name("Hook | 3 sec"), "Hook");
        assert_eq!(scene_name("Before - after"), "Before");
        assert_eq!(scene_name("Açılış"), "Açılış");
        assert_eq!(
            written_length("Açılış · 3 sn"),
            Some(Time::from_secs_f64(3.0))
        );
        assert_eq!(written_length("Scene 2"), None);
    }

    #[test]
    fn an_edit_must_find_its_text_once() {
        assert_eq!(edit("a b a", "b", "c").unwrap(), "a c a");
        assert!(edit("a b a", "a", "c").unwrap_err().contains("2 times"));
        assert!(
            edit("a b a", "x", "c")
                .unwrap_err()
                .contains("does not contain")
        );
    }

    #[test]
    fn the_file_sits_next_to_the_document() {
        assert_eq!(
            file_for(Path::new("/a/x.motioon/project.json")),
            Path::new("/a/x.motioon/storyboard.md")
        );
        assert_eq!(
            file_for(Path::new("/a/x.json")),
            Path::new("/a/x.storyboard.md")
        );
    }
}
