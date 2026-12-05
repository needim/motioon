//! The compact project summary the agents read first (`get_overview`) and how a layer is described.

use super::*;

pub(super) fn animated_paths(layer: &Layer) -> Vec<String> {
    let mut out = Vec::new();
    let tr = &layer.transform;
    let mut add = |name: &str, animated: bool| {
        if animated {
            out.push(name.to_string());
        }
    };
    add("transform.position", tr.position.is_animated());
    add("transform.scale", tr.scale.is_animated());
    add("transform.rotation", tr.rotation.is_animated());
    add("transform.anchor", tr.anchor.is_animated());
    add("opacity", layer.opacity.is_animated());
    match &layer.kind {
        LayerKind::Null | LayerKind::Precomp(_) | LayerKind::Image(_) | LayerKind::Particles(_) => {
        }
        LayerKind::Video(_) | LayerKind::Audio(_) => add(
            "volume",
            layer.clip().is_some_and(|c| c.volume.is_animated()),
        ),
        LayerKind::Captions(c) => {
            add("size", c.size.is_animated());
            add("color", c.color.is_animated());
            add("highlight", c.highlight.is_animated());
        }
        LayerKind::Shape(s) => s.visit(&mut |path, p| add(&path, p.is_animated())),
        LayerKind::Text(t) => {
            add("size", t.size.is_animated());
            t.visit_paints(&mut |path, p| add(&path, p.is_animated()));
            add("letter_spacing", t.letter_spacing.is_animated());
            add("curve", t.curve.is_animated());
            if let Some(path) = &t.path {
                add("path.offset", path.offset.is_animated());
                path.shape
                    .visit("path.shape", &mut |p, prop| add(&p, prop.is_animated()));
            }
        }
    }
    out
}

pub(super) fn describe_layer(layer: &Layer) -> String {
    let kind = match &layer.kind {
        LayerKind::Null => "null".to_string(),
        LayerKind::Shape(s) => format!("shape/{}", s.shape.type_name()),
        LayerKind::Text(t) => {
            let mut text: String = t.text.replace('\n', "⏎").chars().take(40).collect();
            if t.text.chars().count() > 40 {
                text.push('…');
            }
            let anim = if t.animators.is_empty() {
                ""
            } else {
                " +animators"
            };
            // How the line runs, when it is not straight.
            let line = match &t.path {
                Some(p) => format!(" on a path ({})", p.shape.type_name()),
                None if t.curve != motioon_model::Property::Static(0.0) => " curved".into(),
                None => String::new(),
            };
            format!("text \"{text}\"{line}{anim}")
        }
        LayerKind::Captions(c) => {
            let transcript = c.transcript().replace('\n', " / ");
            let mut text: String = transcript.chars().take(40).collect();
            if transcript.chars().count() > 40 {
                text.push('…');
            }
            if c.cues.is_empty() {
                format!(
                    "captions {} words, style {:?}, \"{text}\"",
                    c.words.len(),
                    c.style
                )
                .to_lowercase()
            } else {
                format!("captions {} timed lines (srt), \"{text}\"", c.cues.len())
            }
        }
        LayerKind::Particles(p) => format!(
            "particles {}{:?} ({}/s, burst {})",
            p.preset
                .as_deref()
                .map(|n| format!("{n} "))
                .unwrap_or_default(),
            p.shape,
            p.rate,
            p.burst
        )
        .to_lowercase(),
        LayerKind::Precomp(p) => format!("precomp → {}", p.comp),
        LayerKind::Image(i) => format!("image {}", i.asset),
        LayerKind::Audio(_) | LayerKind::Video(_) => {
            let clip = layer.clip().expect("audio and video layers have a clip");
            format!(
                "{} {} (from {}{}{})",
                layer.kind.id(),
                clip.asset,
                clip.trim_in,
                speed_note(clip.speed),
                if clip.looping { ", loop" } else { "" }
            )
        }
    };
    let end = layer
        .fixed_end()
        .map_or_else(|| "end".into(), |end| end.to_string());
    let mut s = format!(
        "{} [{kind}] \"{}\" {}–{end}",
        layer.id, layer.name, layer.start
    );
    if !layer.blend.is_normal() {
        s.push_str(&format!(" blend={}", layer.blend.id()));
    }
    // A fill or stroke that blends with what is under it (Figma's paint blend), by its place
    // in the list.
    let paints = match &layer.kind {
        LayerKind::Shape(sh) => Some((&sh.fills, &sh.strokes)),
        LayerKind::Text(t) => Some((&t.fills, &t.strokes)),
        _ => None,
    };
    if let Some((fills, strokes)) = paints {
        for (name, list) in [("fill_blend", fills), ("stroke_blend", strokes)] {
            let blended: Vec<String> = list
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.blend.is_normal())
                .map(|(i, p)| format!("{i}:{}", p.blend.id()))
                .collect();
            if !blended.is_empty() {
                s.push_str(&format!(" {name}=[{}]", blended.join(", ")));
            }
        }
    }
    if let Some(kind) = layer.mask {
        s.push_str(&format!(" mask={}", kind.id()));
    }
    // What is done to its sound besides the volume.
    let sound = layer.clip().map(|c| (c.eq, c.compressor, c.reverb));
    if let Some((eq, compressor, reverb)) = sound {
        let mut parts = Vec::new();
        if let Some(e) = eq.filter(|e| (e.low, e.mid, e.high) != (0.0, 0.0, 0.0)) {
            parts.push(format!("eq {}/{}/{} dB", e.low, e.mid, e.high));
        }
        if let Some(c) = compressor {
            parts.push(format!("compressor {} dB {}:1", c.threshold, c.ratio));
        }
        if let Some(r) = reverb {
            parts.push(format!("reverb mix {} size {}", r.mix, r.size));
        }
        if let Some(c) = layer.clip().filter(|c| c.pitch != 0.0) {
            parts.push(format!("pitch {:+} semitones", c.pitch));
        }
        if !parts.is_empty() {
            s.push_str(&format!(" sound=[{}]", parts.join(", ")));
        }
    }
    if let Some(mb) = layer.motion_blur {
        s.push_str(&format!(" motion_blur={}°", mb.angle));
    }
    if let Some(t) = &layer.transition_in {
        s.push_str(&format!(" in={}", t.describe()));
    }
    if let Some(t) = &layer.transition_out {
        s.push_str(&format!(" out={}", t.describe()));
    }
    if let Some(l) = layer.layout {
        s.push_str(&format!(" layout={:?}/{:?}/{:?}", l.h, l.v, l.area).to_lowercase());
    }
    if layer.hidden {
        s.push_str(" hidden");
    }
    if !layer.effects.is_empty() {
        // An effect in the layer's own coordinates says so; the canvas is the default.
        let names: Vec<String> = layer
            .effects
            .iter()
            .map(|e| match e.space {
                motioon_model::EffectSpace::Layer => format!("{} space=layer", e.kind.id()),
                motioon_model::EffectSpace::Canvas => e.kind.id().to_string(),
            })
            .collect();
        s.push_str(&format!(" effects=[{}]", names.join(",")));
    }
    let anim = animated_paths(layer);
    if !anim.is_empty() {
        s.push_str(&format!(" anim: {}", anim.join(", ")));
    }
    s
}

/// What the person at the editor is looking at: what "this", "here" and "now" mean in
/// what they ask.
pub(super) fn editor_view(view: &motioon_model::EditorView, p: &Project) -> String {
    let mut out =
        String::from("In the editor right now (what the user means by \"this\" / \"here\"):\n");
    let selected: Vec<String> = view
        .selected
        .iter()
        .filter(|id| p.find_layer(id).is_some())
        .map(|id| format!("\"{id}\""))
        .collect();
    out.push_str(&match selected.len() {
        0 => "  selected: nothing\n".to_string(),
        _ => format!("  selected: {}\n", selected.join(", ")),
    });
    out.push_str(&format!("  playhead: {}\n", view.playhead));
    // The storyboard scene the playhead is in: "this scene" is that one.
    let comp = view
        .comp
        .as_ref()
        .and_then(|c| p.composition(c))
        .or_else(|| p.main_composition());
    if let Some(comp) = comp
        && let Some((name, a, b)) = motioon_model::storyboard::ranges(comp)
            .into_iter()
            .find(|(_, a, b)| view.playhead >= *a && view.playhead < *b)
    {
        out.push_str(&format!(
            "  scene: \"{name}\" ({a}–{b}; its storyboard text is in get_storyboard)\n"
        ));
    }
    if let Some(format) = &view.format {
        out.push_str(&format!("  format on the canvas: {format}\n"));
    }
    if let Some(comp) = &view.comp
        && *comp != p.main
    {
        out.push_str(&format!(
            "  open composition: {comp} (a precomp, not the main one)\n"
        ));
    }
    if !view.jobs.is_empty() {
        out.push_str(&format!(
            "  running: {} (started in the editor; do not start it again, its result arrives as an undo step)\n",
            view.jobs.join(", ")
        ));
    }
    out
}

/// `inherited` is the brand kit of the project's workspace (its design system).
/// More layers than this in a composition, and the overview lists only those that matter
/// now (see [`Focus`]); a line per kind says how many more there are and list_layers finds
/// them.
pub(super) const LIST_ALL_UP_TO: usize = 40;

/// What the person and the agent are working on, for a long composition's overview: the
/// layers selected in the editor, the moment at its playhead, the layers the last steps
/// changed.
#[derive(Default)]
pub(super) struct Focus {
    pub selected: HashSet<String>,
    pub playhead: Option<motioon_model::Time>,
    pub recent: HashSet<String>,
}

/// Whether a long composition's overview lists `layer` on a line of its own: what holds the
/// structure (precomps, parents and children, masks), media and captions, and what the
/// person or the agent is working on.
fn listed(comp: &Composition, index: usize, focus: &Focus, masks: &[Option<usize>]) -> bool {
    let layer = &comp.layers[index];
    let id = &layer.id.0;
    let is_parent = comp
        .layers
        .iter()
        .any(|l| l.parent.as_ref() == Some(&layer.id));
    let is_mask = masks.contains(&Some(index)) || layer.mask.is_some();
    let media = matches!(
        layer.kind,
        LayerKind::Precomp(_) | LayerKind::Video(_) | LayerKind::Audio(_) | LayerKind::Captions(_)
    );
    let now = focus
        .playhead
        .is_some_and(|t| layer.is_active(t, comp.duration));
    let scene = comp.scenes.iter().any(|s| s.start == layer.start);
    media
        || is_parent
        || layer.parent.is_some()
        || is_mask
        || masks.get(index).copied().flatten().is_some()
        || now
        || scene
        || focus.selected.contains(id)
        || focus.recent.contains(id)
}

pub(super) fn overview(path: &Path, p: &Project, inherited: &Brand, focus: &Focus) -> String {
    let mut out = format!(
        "Project \"{}\" ({})\n",
        p.name,
        motioon_model::project_file(path).display()
    );
    out.push_str("Formats (the first is the primary format; others may override layer values):\n");
    for f in &p.formats {
        let safe = match f.safe_area {
            Some(a) => format!(
                "safe area insets top {:.0} right {:.0} bottom {:.0} left {:.0}",
                a.top, a.right, a.bottom, a.left
            ),
            None => "no safe area".into(),
        };
        out.push_str(&format!(
            "  {} {}×{} \"{}\", {safe}, {} override(s){}\n",
            f.id,
            f.width,
            f.height,
            f.name,
            f.overrides.len(),
            if f.enabled {
                ""
            } else {
                ", OFF (kept, not checked or exported; set_format_value enabled true turns it on)"
            }
        ));
    }
    if !p.generators.is_empty() {
        out.push_str("Saved scripts (rerun_script runs one again, usually with other params):\n");
        for g in &p.generators {
            out.push_str(&format!(
                "  {}: {} layer(s), params {}\n",
                g.id,
                g.layers.len(),
                g.params
            ));
        }
    }
    let story = motioon_model::storyboard::scenes(&p.storyboard);
    if p.storyboard.trim().is_empty() {
        out.push_str("Storyboard: none (write_storyboard writes one; ask for it before making a video from a goal)\n");
    } else {
        let placed = p.main_composition().map_or(0, |m| {
            story
                .iter()
                .filter(|s| m.scenes.iter().any(|x| x.name == s.name))
                .count()
        });
        out.push_str(&format!(
            "Storyboard: {} scene(s), {placed} on the timeline. Read it with get_storyboard and stay true to it.\n",
            story.len()
        ));
    }
    if !p.variables.is_empty() {
        out.push_str("Variables (bind with {\"var\": id}, use in text as {{id}}):\n");
        for v in &p.variables {
            out.push_str(&format!(
                "  {} = {}\n",
                v.id,
                serde_json::to_string(&v.value).unwrap_or_default()
            ));
        }
    }
    if !p.assets.is_empty() {
        out.push_str(
            "Assets (files in the project; reference by id; font families work in font.family):\n",
        );
        for a in &p.assets {
            let dur = a.duration.map(|d| format!(", {d}")).unwrap_or_default();
            let audio = if a.has_audio { ", has audio" } else { "" };
            if a.kind == motioon_model::AssetKind::Font {
                out.push_str(&format!(
                    "  {} font family \"{}\" ({})\n",
                    a.id, a.name, a.path
                ));
                continue;
            }
            let kind = a.kind.id();
            out.push_str(&format!(
                "  {} {kind} {}×{}{dur}{audio} \"{}\"\n",
                a.id, a.width, a.height, a.name
            ));
        }
    }
    let brand = p.effective_brand(inherited);
    if !brand.is_empty() {
        out.push_str(if inherited.is_empty() { "Brand kit:\n" } else { "Brand kit (the workspace's design system; get_design_system says which values this project overrides):\n" });
        for c in &brand.colors {
            out.push_str(&format!("  color {} = {}\n", c.var_id(), c.value));
        }
        for f in &brand.fonts {
            out.push_str(&format!("  font {} = {} {}\n", f.id, f.family, f.weight));
        }
    }
    for comp in &p.compositions {
        let main = if comp.id == p.main { " (main)" } else { "" };
        let b = &comp.background;
        let mut bg = match &b.fill.kind {
            motioon_model::PaintKind::Solid { color } => match color {
                Property::Static(c) => c.to_string(),
                Property::Animated { .. } => "animated".into(),
                Property::Bound { var } => format!("{{var: {var}}}"),
            },
            k => format!("{} gradient ({} stops)", k.id(), k.stops().len()),
        };
        if let Some(m) = &b.media {
            bg.push_str(&format!(" + media {} ({:?})", m.asset, m.fit).to_lowercase());
        }
        out.push_str(&format!(
            "\nComposition {}{main} \"{}\": duration {}, background {bg}, {} layers{}\n",
            comp.id,
            comp.name,
            comp.duration,
            comp.layers.len(),
            comp.component.as_ref().map(|k| format!(", shows the workspace component '{k}' live (detach_component to change it here)")).unwrap_or_default()
        ));
        if !comp.markers.is_empty() {
            let marks: Vec<String> = comp
                .markers
                .iter()
                .map(|m| {
                    let mut s = m.time.to_string();
                    if !m.name.is_empty() {
                        s.push_str(&format!(" \"{}\"", m.name));
                    }
                    if !m.note.is_empty() {
                        s.push_str(&format!(" (note: {})", m.note));
                    }
                    s
                })
                .collect();
            out.push_str(&format!("Markers: {}\n", marks.join(", ")));
        }
        if !comp.scenes.is_empty() {
            let scenes: Vec<String> = motioon_model::storyboard::ranges(comp)
                .iter()
                .map(|(n, a, b)| format!("{n} {a}–{b}"))
                .collect();
            out.push_str(&format!("Storyboard scenes: {}\n", scenes.join(", ")));
        }
        out.push_str("Layers, bottom to top (index: id [kind] \"name\" start–end):\n");
        // Show layers that have parents indented under their parents. A long composition's
        // other layers are counted, not listed: the ones not listed start as printed.
        let mut printed = HashSet::new();
        let masks = motioon_model::mask::sibling_masks(comp);
        let long = comp.layers.len() > LIST_ALL_UP_TO;
        let left: Vec<usize> = if long {
            (0..comp.layers.len())
                .filter(|&i| !listed(comp, i, focus, &masks))
                .collect()
        } else {
            Vec::new()
        };
        for &i in &left {
            printed.insert(comp.layers[i].id.0.clone());
        }
        fn walk(
            comp: &Composition,
            layer: &Layer,
            depth: usize,
            out: &mut String,
            printed: &mut HashSet<String>,
        ) {
            if !printed.insert(layer.id.0.clone()) {
                return;
            }
            let index = comp
                .layers
                .iter()
                .position(|l| l.id == layer.id)
                .unwrap_or(0);
            // Which mask decides where this layer shows (masks have no other trace in a line).
            let masked = motioon_model::mask::sibling_masks(comp)
                .get(index)
                .copied()
                .flatten()
                .map(|m| format!(" masked_by={}", comp.layers[m].id))
                .unwrap_or_default();
            out.push_str(&format!(
                "{}{index}: {}{masked}\n",
                "  ".repeat(depth + 1),
                describe_layer(layer)
            ));
            for child in comp
                .layers
                .iter()
                .filter(|l| l.parent.as_ref() == Some(&layer.id))
            {
                walk(comp, child, depth + 1, out, printed);
            }
        }
        for layer in comp.layers.iter().filter(|l| l.parent.is_none()) {
            walk(comp, layer, 0, &mut out, &mut printed);
        }
        if !left.is_empty() {
            let mut kinds: Vec<(&str, usize)> = Vec::new();
            for &i in &left {
                let k = comp.layers[i].kind.id();
                match kinds.iter_mut().find(|(n, _)| *n == k) {
                    Some((_, c)) => *c += 1,
                    None => kinds.push((k, 1)),
                }
            }
            kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
            let first = left
                .iter()
                .map(|&i| comp.layers[i].start)
                .min()
                .unwrap_or_default();
            let last = left
                .iter()
                .map(|&i| comp.layers[i].fixed_end().unwrap_or(comp.duration))
                .max()
                .unwrap_or_default();
            let more = if left.len() == comp.layers.len() {
                format!("  {} layers", left.len())
            } else {
                format!("  + {} more", left.len())
            };
            out.push_str(&format!(
                "{more} ({}), showing between {first} and {last}: not listed in a composition this long; list_layers {{\"comp\": \"{}\", \"from\": \"…\", \"to\": \"…\", \"kind\": \"…\", \"find\": \"…\"}} lists them (any of the filters)\n",
                kinds
                    .iter()
                    .map(|(k, n)| format!("{n} {k}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                comp.id
            ));
        }
    }
    out
}

/// ", 0.5× speed" or ", speed ramp 1×→3×" for media not played as recorded.
fn speed_note(speed: &motioon_model::Property<f64>) -> String {
    match speed {
        motioon_model::Property::Static(s) if *s == 1.0 => String::new(),
        motioon_model::Property::Static(s) => format!(", {s}× speed"),
        motioon_model::Property::Animated { keyframes } => {
            let speeds: Vec<String> = keyframes.iter().map(|k| format!("{}×", k.v)).collect();
            format!(", speed ramp {}", speeds.join("→"))
        }
        motioon_model::Property::Bound { var } => format!(", speed from {var}"),
    }
}

/// The layers of `comp` a filter keeps, one line each in the overview's form (bottom to top,
/// with their parent and mask named): `list_layers`.
pub(super) fn list_layers(
    comp: &Composition,
    window: (Option<motioon_model::Time>, Option<motioon_model::Time>),
    kind: Option<&str>,
    find: Option<&str>,
) -> (Vec<String>, usize) {
    let find = find
        .map(|f| f.trim().to_lowercase())
        .filter(|f| !f.is_empty());
    let masks = motioon_model::mask::sibling_masks(comp);
    let lines: Vec<String> = comp
        .layers
        .iter()
        .enumerate()
        .filter(|(_, l)| kind.is_none_or(|k| l.kind.id() == k))
        .filter(|(_, l)| {
            let end = l.fixed_end().unwrap_or(comp.duration);
            window.0.is_none_or(|from| end > from) && window.1.is_none_or(|to| l.start <= to)
        })
        .filter(|(_, l)| {
            find.as_deref().is_none_or(|f| {
                let text = match &l.kind {
                    LayerKind::Text(t) => t.text.to_lowercase(),
                    LayerKind::Captions(c) => c.transcript().to_lowercase(),
                    _ => String::new(),
                };
                l.id.0.to_lowercase().contains(f)
                    || l.name.to_lowercase().contains(f)
                    || text.contains(f)
            })
        })
        .map(|(index, l)| {
            let parent = l
                .parent
                .as_ref()
                .map(|p| format!(" parent={p}"))
                .unwrap_or_default();
            let masked = masks
                .get(index)
                .copied()
                .flatten()
                .map(|m| format!(" masked_by={}", comp.layers[m].id))
                .unwrap_or_default();
            format!("{index}: {}{parent}{masked}", describe_layer(l))
        })
        .collect();
    (lines, comp.layers.len())
}
