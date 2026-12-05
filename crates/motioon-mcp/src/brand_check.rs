//! The brand check: what in a project's compositions is not on its brand. Colors written out
//! instead of bound to the brand kit (and those far from every brand color), text in a family
//! the brand does not have, transitions other than the brand's, and captions in another look
//! or place than the brand's. Each finding says how to fix it, as the operation that does.

use motioon_model::{Brand, Color, LayerKind, Project, TransitionKind};
use serde_json::{Value, json};

/// How far apart two colors may be (0–255 per channel, straight-line) and be the brand color
/// written out: binding it changes nothing that shows.
const SAME: f64 = 3.0;

/// How far apart a color may be from a brand color and still be taken for it, picked by eye.
const NEAR: f64 = 24.0;

/// How many findings a reply lists; the rest are counted.
const LISTED: usize = 40;

/// One thing off brand.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub comp: String,
    pub layer: String,
    pub what: String,
    /// The operation that fixes it, when one value does.
    pub fix: Option<Value>,
}

pub struct BrandCheck {
    pub findings: Vec<Finding>,
    /// Bound values counted while checking: (colors, fonts).
    pub bound: (usize, usize),
}

fn rgb(c: &Color) -> [f64; 3] {
    [c.r as f64 * 255.0, c.g as f64 * 255.0, c.b as f64 * 255.0]
}

fn distance(a: &Color, b: &Color) -> f64 {
    let (a, b) = (rgb(a), rgb(b));
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// White, black or a gray: no brand needs to own them.
fn neutral(c: &Color) -> bool {
    let [r, g, b] = rgb(c);
    r.max(g).max(b) - r.min(g).min(b) < 16.0
}

/// The fields of a layer that hold words, not colors, whatever they look like.
const TEXT_KEYS: &[&str] = &[
    "text",
    "name",
    "match",
    "emoji",
    "words",
    "cues",
    "expressions",
    "id",
    "family",
];

/// Every color written out in `v`, with its path ("fills.0.color"). Text fields are not looked
/// into ([`TEXT_KEYS`]).
fn colors(v: &Value, path: &str, out: &mut Vec<(String, Color)>) {
    match v {
        Value::String(s) if s.starts_with('#') && matches!(s.len(), 7 | 9) => {
            if let Ok(c) = s.parse::<Color>() {
                out.push((path.to_string(), c));
            }
        }
        Value::Object(map) => {
            for (k, child) in map {
                // Words people read or wrote, not colors: a text "#decade", a caption, a
                // part's match, a name, an expression's code.
                if TEXT_KEYS.contains(&k.as_str()) {
                    continue;
                }
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                colors(child, &p, out);
            }
        }
        Value::Array(items) => {
            for (i, child) in items.iter().enumerate() {
                colors(child, &format!("{path}.{i}"), out);
            }
        }
        _ => {}
    }
}

/// How many values of `v` are bound to the brand: colors (`{"var": "brand.…"}`) and fonts
/// (`{"brand": …}`).
fn bound(v: &Value) -> (usize, usize) {
    match v {
        Value::Object(map) => {
            let own = (
                usize::from(
                    map.len() == 1
                        && map
                            .get("var")
                            .and_then(Value::as_str)
                            .is_some_and(|s| s.starts_with("brand.")),
                ),
                usize::from(map.contains_key("brand")),
            );
            map.values()
                .map(bound)
                .fold(own, |a, b| (a.0 + b.0, a.1 + b.1))
        }
        Value::Array(items) => items
            .iter()
            .map(bound)
            .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)),
        _ => (0, 0),
    }
}

/// What the design system says beyond colors and fonts.
#[derive(Default)]
pub struct Rules<'a> {
    /// The brand's transition words (motion.transition): the default way scenes change, and
    /// a rule only when it says cuts only.
    pub transition: &'a str,
    /// The moves the brand bans (motion.banned): a transition that is one of them is off brand.
    pub banned: &'a [String],
    /// The brand's captions: a look id and a position.
    pub captions: Option<&'a motioon_model::workspace::Captions>,
}

/// Checks every composition of `project` (or `only`) against `brand` (the project's brand
/// kit over its workspace's) and the rest of the design system (`rules`).
pub fn check(
    project: &Project,
    brand: &Brand,
    rules: &Rules,
    only: Option<&motioon_model::CompId>,
) -> BrandCheck {
    let transition = rules.transition;
    let look = rules
        .captions
        .and_then(|c| motioon_model::caption_look(&c.look).ok());
    let place = rules
        .captions
        .and_then(|c| motioon_model::CaptionPlace::from_id(&c.position));
    let mut findings = Vec::new();
    let mut counted = (0, 0);
    let brand_kind = TransitionKind::from_words(transition);
    let cuts = !transition.trim().is_empty()
        && brand_kind.is_none()
        && transition.to_lowercase().contains("cut");
    // The banned item a transition kind is ("crossfades" bans fade); a brand's other
    // transitions are its default for scene changes, not a rule for every element.
    let banned_by = |kind: TransitionKind| motioon_model::craft::banning(rules.banned, kind);
    let fonts: Vec<String> = brand
        .fonts
        .iter()
        .map(|f| format!("{} ({} {})", f.id, f.family, f.weight))
        .collect();
    for comp in project
        .compositions
        .iter()
        .filter(|c| only.is_none_or(|id| &c.id == id))
    {
        for layer in &comp.layers {
            let Ok(v) = serde_json::to_value(layer) else {
                continue;
            };
            let b = bound(&v);
            counted = (counted.0 + b.0, counted.1 + b.1);
            let mut found = |what: String, fix: Option<Value>| {
                findings.push(Finding {
                    comp: comp.id.to_string(),
                    layer: layer.id.to_string(),
                    what,
                    fix,
                })
            };
            // Captions in a brand with a caption look take their colors and font from it.
            let by_look = look.is_some() && matches!(layer.kind, LayerKind::Captions(_));
            if !brand.colors.is_empty() && !by_look {
                let mut written = Vec::new();
                colors(&v, "", &mut written);
                for (path, c) in written {
                    let Some(near) = brand
                        .colors
                        .iter()
                        .min_by(|a, b| distance(&a.value, &c).total_cmp(&distance(&b.value, &c)))
                    else {
                        continue;
                    };
                    let d = distance(&near.value, &c);
                    // A keyframe's value cannot be bound on its own: said, not fixed.
                    let fixable = !path.contains("keyframes");
                    let close = if d <= SAME {
                        Some(format!(
                            "{path} is {c}, the brand's {} written out: bound, it follows the brand",
                            near.var_id()
                        ))
                    } else if d <= NEAR && !neutral(&c) {
                        Some(format!(
                            "{path} is {c}, close to the brand's {} ({}): bound, it is the brand's exactly",
                            near.var_id(),
                            near.value
                        ))
                    } else {
                        None
                    };
                    if let Some(what) = close {
                        found(
                            what,
                            fixable.then(|| {
                                json!({"op": "set_layer_value", "layer": layer.id.0, "path": path,
                                    "value": {"var": near.var_id()}})
                            }),
                        );
                    } else if !neutral(&c) {
                        found(
                            format!(
                                "{path} is {c}, not a brand color (nearest: {} {})",
                                near.var_id(),
                                near.value
                            ),
                            None,
                        );
                    }
                }
            }
            let font = match &layer.kind {
                LayerKind::Text(t) => Some(&t.font),
                LayerKind::Captions(c) => Some(&c.font),
                _ => None,
            };
            if let Some(font) = font
                && !by_look
                && font.brand.is_none()
                && !brand.fonts.is_empty()
            {
                // The role a fix binds: the one of the same family nearest its weight, else the
                // heading's (the body's for captions).
                let same = brand
                    .fonts
                    .iter()
                    .filter(|f| f.family.eq_ignore_ascii_case(&font.family))
                    .min_by(|a, b| {
                        (a.weight - font.weight)
                            .abs()
                            .total_cmp(&(b.weight - font.weight).abs())
                    });
                let role = same.or_else(|| {
                    brand.role_font(if matches!(layer.kind, LayerKind::Captions(_)) {
                        motioon_model::FontRole::Body
                    } else {
                        motioon_model::FontRole::Heading
                    })
                });
                let what = match same {
                    Some(f) => format!(
                        "font is {} written out, the brand's {} role: bound, it follows the brand",
                        font.family, f.id
                    ),
                    None => format!(
                        "font {} is not a brand font (the brand's: {})",
                        font.family,
                        fonts.join(", ")
                    ),
                };
                found(
                    what,
                    role.map(|r| {
                        // Its own weight stays: only the family follows the brand.
                        json!({"op": "set_layer_value", "layer": layer.id.0, "path": "font",
                            "value": {"brand": r.id, "weight": font.weight}})
                    }),
                );
            }
            if let LayerKind::Captions(c) = &layer.kind {
                // The look by its style and family (a bound font is the brand's anyway).
                let other_look = look.filter(|l| {
                    c.style != l.style
                        || (c.font.brand.is_none() && !c.font.family.eq_ignore_ascii_case(l.family))
                });
                let here = motioon_model::CaptionPlace::of(layer);
                let other_place = place.filter(|p| *p != here);
                if other_look.is_some() || other_place.is_some() {
                    let mut said = Vec::new();
                    let mut fix = json!({"op": "style_captions", "layer": layer.id.0});
                    if let Some(l) = other_look {
                        said.push(format!("the brand's caption look is {}", l.id));
                        fix["look"] = json!(l.id);
                    }
                    if let Some(p) = other_place {
                        said.push(format!(
                            "they sit at the {} and the brand's at the {}",
                            here.id(),
                            p.id()
                        ));
                        fix["position"] = json!(p.id());
                    }
                    found(format!("captions: {}", said.join("; ")), Some(fix));
                }
            }
            for (side, tr) in [("in", &layer.transition_in), ("out", &layer.transition_out)] {
                let Some(tr) = tr else {
                    continue;
                };
                let path = format!("transition_{side}");
                if cuts {
                    found(
                        format!(
                            "{path} is {}, and the brand's transitions are \"{transition}\"",
                            tr.describe()
                        ),
                        Some(
                            json!({"op": "set_layer_value", "layer": layer.id.0, "path": path, "value": null}),
                        ),
                    );
                } else if let Some(ban) = banned_by(tr.kind) {
                    // The brand's own transition when it is not banned too; otherwise none.
                    let fix = match brand_kind.filter(|k| banned_by(*k).is_none()) {
                        Some(kind) => json!({"op": "set_layer_value", "layer": layer.id.0,
                            "path": format!("{path}.kind"), "value": kind.id()}),
                        None => {
                            json!({"op": "set_layer_value", "layer": layer.id.0, "path": path, "value": null})
                        }
                    };
                    found(
                        format!("{path} is {}, and the brand bans \"{ban}\"", tr.describe()),
                        Some(fix),
                    );
                }
            }
        }
    }
    BrandCheck {
        findings,
        bound: counted,
    }
}

/// The commands of a finding's fix, for a client that edits the document itself (the
/// editor): what `apply_ops` makes of it. `None` for an operation it does not know.
pub fn fix_commands(project: &Project, fix: &Value) -> Option<Vec<motioon_model::Command>> {
    let layer: motioon_model::LayerId = fix["layer"].as_str()?.into();
    let set = |path: &str, value: Value| motioon_model::Command::SetLayerValue {
        layer: layer.clone(),
        path: path.into(),
        value,
    };
    match fix["op"].as_str()? {
        "set_layer_value" => Some(vec![set(fix["path"].as_str()?, fix["value"].clone())]),
        "style_captions" => {
            let (comp, i) = project.find_layer(&layer)?;
            let LayerKind::Captions(captions) = &comp.layers[i].kind else {
                return None;
            };
            let look = match fix["look"].as_str() {
                Some(id) => Some(motioon_model::caption_look(id).ok()?),
                None => None,
            };
            let place = match fix["position"].as_str() {
                Some(id) => Some(motioon_model::CaptionPlace::from_id(id)?),
                None => None,
            };
            let format = project.formats.first()?;
            Some(
                motioon_model::caption_changes(look, place, format, captions)
                    .into_iter()
                    .map(|(path, value)| set(path, value))
                    .collect(),
            )
        }
        _ => None,
    }
}

/// The check as an agent reads it.
pub fn report(check: &BrandCheck) -> String {
    let (colors, fonts) = check.bound;
    let mut out = if check.findings.is_empty() {
        "On brand: nothing written out or off the brand.".to_string()
    } else {
        format!("Off brand: {} to look at.\n", check.findings.len())
    };
    let shown = &check.findings[..check.findings.len().min(LISTED)];
    for f in shown {
        out.push_str(&format!("- {}/{}: {}\n", f.comp, f.layer, f.what));
    }
    if check.findings.len() > shown.len() {
        out.push_str(&format!(
            "…and {} more (check_brand with \"comp\" lists one composition's).\n",
            check.findings.len() - shown.len()
        ));
    }
    let fixes: Vec<&Value> = shown.iter().filter_map(|f| f.fix.as_ref()).collect();
    if !fixes.is_empty() {
        out.push_str(&format!(
            "To bind what is listed, one apply_ops call (one undo step): {}\n",
            serde_json::to_string(&fixes).unwrap_or_default()
        ));
    }
    out.push_str(&format!(
        "{colors} color(s) and {fonts} font(s) are bound to the brand."
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(layers: Value) -> Project {
        serde_json::from_value(json!({
            "schema_version": motioon_model::SCHEMA_VERSION,
            "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "brand": {"colors": [{"id": "primary", "value": "#ff4f9a"}],
                "fonts": [{"id": "heading", "family": "Figtree", "weight": 800}]},
            "compositions": [{"id": "main", "duration": "4s", "layers": layers}],
        }))
        .unwrap()
    }

    #[test]
    fn white_and_black_are_nobody_s_but_a_color_near_the_brand_s_is_taken_for_it() {
        let p = project(json!([
            {"id": "a", "kind": "shape", "shape": {"type": "rect", "size": [10, 10]},
                "fills": ["#ffffff", "#000000", "#f84c96"]}
        ]));
        let found = check(&p, &p.brand, &Rules::default(), None).findings;
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].what.contains("close to the brand's brand.primary"));
        assert_eq!(found[0].fix.as_ref().unwrap()["path"], "fills.2.color");
    }

    #[test]
    fn captions_in_another_look_or_place_than_the_brand_s_are_restyled_by_one_op() {
        let p = project(json!([
            {"id": "subs", "kind": "captions", "words": [], "style": "karaoke"}
        ]));
        let brand_captions = motioon_model::workspace::Captions {
            look: "bold".into(),
            position: "top".into(),
        };
        let rules = Rules {
            captions: Some(&brand_captions),
            ..Rules::default()
        };
        let found = check(&p, &p.brand, &rules, None).findings;
        let captions: Vec<_> = found
            .iter()
            .filter(|f| f.what.starts_with("captions"))
            .collect();
        assert_eq!(captions.len(), 1, "{found:?}");
        assert_eq!(
            captions[0].fix,
            Some(
                json!({"op": "style_captions", "layer": "subs", "look": "bold", "position": "top"})
            )
        );
    }

    #[test]
    fn every_fix_the_check_gives_turns_into_commands_that_apply() {
        let mut p = project(json!([
            {"id": "subs", "kind": "captions", "words": [], "style": "karaoke"},
            {"id": "a", "kind": "shape", "shape": {"type": "rect", "size": [10, 10]},
                "fills": ["#ff4f9a"]}
        ]));
        let brand_captions = motioon_model::workspace::Captions {
            look: "bold".into(),
            position: "top".into(),
        };
        let rules = Rules {
            captions: Some(&brand_captions),
            ..Rules::default()
        };
        let brand = p.brand.clone();
        let found = check(&p, &brand, &rules, None).findings;
        assert_eq!(found.len(), 2, "{found:?}");
        let commands: Vec<_> = found
            .iter()
            .flat_map(|f| fix_commands(&p, f.fix.as_ref().unwrap()).unwrap())
            .collect();
        let mut history = motioon_model::History::default();
        history.execute(&mut p, "Bind", commands).unwrap();
        assert!(check(&p, &brand, &rules, None).findings.is_empty());
    }

    #[test]
    fn a_hashtag_that_looks_like_a_color_in_a_text_is_not_one() {
        let p = project(json!([
            {"id": "t", "kind": "text", "text": "#decade", "size": 80, "font": {"brand": "heading"},
                "fills": [{"type": "solid", "color": "#decade"}],
                "spans": [{"match": "#ff4f9a", "color": "#ffffff"}]}
        ]));
        let found = check(&p, &p.brand, &Rules::default(), None).findings;
        // Only the fill: the text and the part's match are words.
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].what.starts_with("fills.0.color is #decade"),
            "{found:?}"
        );
    }

    #[test]
    fn a_banned_transition_is_found_and_another_one_is_left_alone() {
        let p = project(json!([
            {"id": "a", "kind": "null", "duration": "2s", "transition_out": "slide_left"}
        ]));
        let banned = vec!["slides".to_string()];
        let found = check(
            &p,
            &p.brand,
            &Rules {
                transition: "soft crossfades",
                banned: &banned,
                ..Rules::default()
            },
            None,
        )
        .findings;
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            found[0].fix.as_ref().unwrap()["path"],
            "transition_out.kind"
        );
        assert_eq!(found[0].fix.as_ref().unwrap()["value"], "fade");
        // The brand's own transition is a default for scene changes, not a rule for every
        // element: a slide in a brand of crossfades is its own choice.
        assert!(
            check(
                &p,
                &p.brand,
                &Rules {
                    transition: "soft crossfades",
                    ..Rules::default()
                },
                None
            )
            .findings
            .is_empty()
        );
        let found = check(
            &p,
            &p.brand,
            &Rules {
                transition: "hard cuts only",
                ..Rules::default()
            },
            None,
        )
        .findings;
        assert_eq!(found[0].fix.as_ref().unwrap()["value"], Value::Null);
    }
}
