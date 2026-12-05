//! Scene choreography expressed as ordinary layer edits.

use serde::Deserialize;
use serde_json::json;

use crate::workspace::Motion;
use crate::{Command, FormatId, LayerId, Project, Time};

/// A choreography `apply_motion` writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionRecipe {
    HeroReveal,
    Stagger,
    FocusTransition,
    SharedContainer,
}

crate::names::named!(all MotionRecipe {
    HeroReveal => "hero_reveal", "Hero reveal",
        "Reveal the leading element first; bring in supporting layers next.";
    Stagger => "stagger", "Stagger", "Bring layers in one at a time in the given order.";
    FocusTransition => "focus_transition", "Focus",
        "Keep the hero steady while supporting elements recede.";
    SharedContainer => "shared_container", "Settle",
        "Settle the selected layers together with a restrained scale transition.";
});

/// What a layer is in a scene's choreography; a workspace's motion settings can be set per role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionRole {
    Hero,
    Supporting,
    Background,
    Cursor,
}

crate::names::named!(all MotionRole {
    Hero => "hero", "Hero", "the leading element";
    Supporting => "supporting", "Supporting", "elements that follow the hero";
    Background => "background", "Background", "what sits behind; recedes less";
    Cursor => "cursor", "Cursor", "a pointer moving through the scene";
});

#[derive(Deserialize)]
pub struct Target {
    pub layer: LayerId,
    #[serde(default)]
    pub role: Option<String>,
    /// Targets with the same role and group enter together.
    pub group: Option<String>,
}

#[derive(Deserialize)]
pub struct Request {
    pub recipe: String,
    pub targets: Vec<Target>,
    pub from: Time,
    pub to: Time,
    pub format: Option<FormatId>,
    #[serde(default)]
    pub role_timing: bool,
    pub min_hold: Option<Time>,
}

/// `motion` is the workspace's motion tokens and `inherited` its brand kit (what the project
/// is laid out with in `request.format`).
pub fn commands(
    project: &Project,
    inherited: &crate::Brand,
    motion: &Motion,
    request: Request,
) -> Result<Vec<Command>, String> {
    let Some(recipe) = MotionRecipe::from_id(&request.recipe) else {
        return Err(format!(
            "unknown motion recipe '{}'; see list_motion_recipes",
            request.recipe
        ));
    };
    if request.targets.is_empty() || request.from < Time::ZERO || request.to <= request.from {
        return Err("apply_motion needs targets and a positive time range".into());
    }
    if request
        .format
        .as_ref()
        .is_some_and(|id| project.format(id).is_none())
    {
        return Err("unknown format; see get_overview".into());
    }
    let hold = request.min_hold.unwrap_or(Time::ZERO);
    if hold < Time::ZERO {
        return Err("apply_motion: min_hold must be nonnegative".into());
    }
    let count = request.targets.len();
    // An unknown role is refused below, where the targets are read in order.
    let role_of = |i: usize, t: &Target| match t.role.as_deref() {
        Some(name) => MotionRole::from_id(name),
        None if i == 0 => Some(MotionRole::Hero),
        None => Some(MotionRole::Supporting),
    };
    let mut beats = vec![0; count];
    if request.role_timing {
        let mut beat = 0;
        for role in [MotionRole::Hero, MotionRole::Supporting, MotionRole::Cursor] {
            let mut groups = std::collections::HashMap::new();
            for (i, target) in request
                .targets
                .iter()
                .enumerate()
                .filter(|(i, t)| role_of(*i, t) == Some(role))
            {
                let group_beat = target.group.as_ref().and_then(|g| groups.get(g)).copied();
                beats[i] = group_beat.unwrap_or_else(|| {
                    let current = beat;
                    beat += 1;
                    if let Some(g) = &target.group {
                        groups.insert(g.clone(), current);
                    }
                    current
                });
            }
        }
    }
    let mut used = std::collections::HashSet::new();
    let mut out = Vec::new();
    let resolved = request
        .format
        .as_ref()
        .map(|id| project.for_format(id, inherited).0);
    let view = resolved.as_ref().unwrap_or(project);
    let mut starting_at = Vec::<Time>::new();
    if request.role_timing {
        for (i, target) in request.targets.iter().enumerate() {
            if role_of(i, target) == Some(MotionRole::Background) {
                continue;
            }
            let beat = beats[i] as usize;
            if starting_at.len() <= beat {
                starting_at.resize(beat + 1, request.from);
            }
            if let Some((comp, index)) = view.find_layer(&target.layer) {
                starting_at[beat] = starting_at[beat].max(comp.layers[index].start);
            }
        }
        for next in 1..starting_at.len() {
            starting_at[next] =
                starting_at[next].max(starting_at[next - 1] + Time::from_millis(80));
        }
    }
    for (i, target) in request.targets.into_iter().enumerate() {
        let Some(role) = role_of(i, &target) else {
            return Err(format!(
                "unknown motion role '{}'; choose {}",
                target.role.as_deref().unwrap_or_default(),
                MotionRole::choices()
            ));
        };
        if !used.insert(target.layer.clone()) {
            return Err(format!("layer '{}' was given twice", target.layer));
        }
        let (comp, index) = view
            .find_layer(&target.layer)
            .ok_or_else(|| format!("layer '{}' not found", target.layer))?;
        let layer = &comp.layers[index];
        let start = request.from.max(layer.start);
        let end = request.to.min(layer.end(comp.duration));
        if end <= start {
            return Err(format!(
                "layer '{}' is outside the motion range",
                target.layer
            ));
        }
        if request.role_timing && role == MotionRole::Background {
            continue;
        }
        let role_settings = motion.roles.get(role.id());
        let span = (end - start).as_secs_f64();
        let delay = if request.role_timing {
            // All groups use the same clock, even when layers have different trim boundaries.
            (starting_at[beats[i] as usize] - start)
                .as_secs_f64()
                .max(0.0)
        } else {
            match recipe {
                MotionRecipe::HeroReveal if role != MotionRole::Hero => span * 0.18,
                MotionRecipe::Stagger => span * 0.4 * i as f64 / count as f64,
                _ => 0.0,
            }
        };
        let enter = role_settings
            .and_then(|r| r.enter)
            .or(motion.enter)
            .unwrap_or(0.28);
        let exit = role_settings
            .and_then(|r| r.exit)
            .or(motion.exit)
            .unwrap_or(0.2);
        let duration = |seconds: f64| {
            if request.role_timing || request.min_hold.is_some() {
                seconds.max(0.01)
            } else {
                seconds
                    .clamp(0.01, (span * 0.25).max(0.01))
                    .min(span * 0.25)
            }
        };
        let (enter, exit) = (duration(enter), duration(exit));
        let required = delay + enter + hold.as_secs_f64() + exit;
        if (request.role_timing || request.min_hold.is_some()) && required > span + 1e-9 {
            return Err(format!(
                "apply_motion: layer '{}' needs {:.3}s for its delay, entrance, hold and exit, but has {:.3}s; extend the range or shorten the hold",
                target.layer, required, span
            ));
        }
        let a = (start - layer.start).as_secs_f64();
        let b = (end - layer.start).as_secs_f64();
        let curve = role_settings
            .and_then(|r| r.easing.as_deref())
            .unwrap_or(&motion.easing)
            .parse::<crate::Easing>()
            .unwrap_or_else(|_| "easeInOutSine".parse().unwrap());
        // Sample the same easing as keyframes, including custom curves, for the expression envelope.
        let points: Vec<f64> = (0..=32).map(|i| curve.apply(i as f64 / 32.0)).collect();
        let depth = match (recipe, role) {
            (MotionRecipe::FocusTransition, MotionRole::Hero) => 0.0,
            (MotionRecipe::FocusTransition, _) => 0.45,
            (MotionRecipe::SharedContainer, _) => 0.06,
            (_, MotionRole::Background) => 0.3,
            (_, _) => 1.0,
        };
        let path = if recipe == MotionRecipe::SharedContainer {
            "transform.scale"
        } else {
            "opacity"
        };
        let mut expressions = layer.expressions.clone();
        let previous = expressions.iter().position(|e| e.path == path);
        let base = previous
            .and_then(|index| expressions.get(index))
            .filter(|e| e.enabled)
            .map_or_else(
                || "value".to_string(),
                |e| {
                    if e.code
                        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .any(|s| s == "return")
                    {
                        format!("(() => {{ {}\n }})()", e.code)
                    } else {
                        format!("({}\n)", e.code)
                    }
                },
            );
        let overshoot = if path == "transform.scale"
            && role_settings.and_then(|r| r.overshoot).unwrap_or(false)
        {
            " + 0.04 * Math.sin(Math.PI * u) * u"
        } else {
            ""
        };
        let envelope = if recipe == MotionRecipe::FocusTransition {
            "eased * tail"
        } else {
            "(1 - eased) * tail"
        };
        let timing_note = if request.role_timing {
            format!(
                "// motioon role timing: {} at {}\n",
                role.id(),
                start - layer.start + Time::from_secs_f64(delay)
            )
        } else {
            String::new()
        };
        let code = format!(
            "{timing_note}const base = {base}; if (t < {a} || t >= {b}) return base; \
             const u = clamp((t-({a}+{delay}))/{enter},0,1); const points = {}; \
             const ix = Math.min(31, Math.floor(u*32)); const eased = lerp(points[ix], points[ix+1], u*32-ix); \
             const tail = clamp(({b}-t)/{exit},0,1); \
             return mul(base, 1 - {depth} * {envelope}{overshoot});",
            json!(points)
        );
        let expression = crate::document::Expression {
            path: path.into(),
            code,
            enabled: true,
        };
        if let Some(index) = previous {
            expressions[index] = expression;
        } else {
            expressions.push(expression);
        }
        let value = json!(expressions);
        out.push(match &request.format {
            Some(format) => Command::SetOverride {
                format: format.clone(),
                layer: target.layer,
                path: "expressions".into(),
                value,
            },
            None => Command::SetLayerValue {
                layer: target.layer,
                path: "expressions".into(),
                value,
            },
        });
    }
    Ok(out)
}
