//! The layout check (`check_layout`): what sits outside the canvas or the safe area, and text
//! too small to read, in each format. Also used outside the server, to judge a video made
//! without the editor (`motioon-production`).

use motioon_engine::LayerGeometry;
use motioon_model::{Brand, Format, LayerKind, Project, Time};
use serde::{Deserialize, Serialize};

/// Where each layer is in a format at a moment.
pub type Geometry<'a> =
    dyn FnMut(&Project, &Format, Time) -> Result<Vec<LayerGeometry>, String> + 'a;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    OutsideCanvas,
    OutsideSafeArea,
    TextOutsideSafeArea,
    SmallText,
    /// Text drawn over another text layer (`with`), so neither reads.
    TextOverlap,
    /// Text mostly hidden under a picture or video drawn above it (`with`).
    TextCovered,
    /// A text or shape inside the room the design system keeps clear around the logo
    /// (`with`: the logo layer).
    LogoClearSpace,
}

impl IssueKind {
    pub fn description(self) -> &'static str {
        match self {
            Self::OutsideCanvas => "extends beyond the canvas by",
            Self::OutsideSafeArea => "outside the safe area by",
            Self::TextOutsideSafeArea => "TEXT outside the safe area by",
            Self::SmallText => "text is small on screen, largest effective size (px)",
            Self::TextOverlap => "TEXT overlaps another text by",
            Self::TextCovered => "TEXT covered by a layer above it, percent",
            Self::LogoClearSpace => "inside the logo's clear space by",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutIssue {
    pub format: String,
    pub layer: String,
    pub kind: IssueKind,
    /// Overflow distance, or largest effective text size for SmallText.
    pub amount_px: f64,
    pub first_at: Time,
    /// The other layer, for an issue between two (`TextOverlap`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with: Option<String>,
    /// Where it goes past, for what is outside: "left", "top and right"…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<String>,
    /// How far to move the layer (x, y, canvas pixels) to clear it where it was worst: none
    /// when moving cannot (wider than the area, or a size).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift: Option<[f64; 2]>,
    /// Its `transform.position` in this format after that move, when it is a root layer whose
    /// position does not move (else only the shift is said).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// The same move where the layer's position is read (its parent's coordinates), for a
    /// `nudge` when the position is keyframed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<[f64; 2]>,
    /// The move found no spot clear of the other texts and inside the area: it clears this
    /// issue but may land the layer on another text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub crowded: bool,
}

impl LayoutIssue {
    /// The move that clears the issue, in words and as the operation (the format's own when
    /// it is not `main_format`): " (move it down 24 px: {"op": …})". Empty when there is none.
    /// The move in words, "left 140 px and up 20 px", when one clears the issue.
    pub fn move_words(&self) -> Option<String> {
        let [dx, dy] = self.shift?;
        let mut words = Vec::new();
        if dx.abs() >= 0.5 {
            words.push(format!(
                "{} {:.0} px",
                if dx > 0.0 { "right" } else { "left" },
                dx.abs()
            ));
        }
        if dy.abs() >= 0.5 {
            words.push(format!(
                "{} {:.0} px",
                if dy > 0.0 { "down" } else { "up" },
                dy.abs()
            ));
        }
        Some(words.join(" and "))
    }

    pub fn move_hint(&self, main_format: &str) -> String {
        let Some(words) = self.move_words() else {
            return String::new();
        };
        let format = if self.format == main_format {
            String::new()
        } else {
            format!(", \"format\": \"{}\"", self.format)
        };
        let crowded = if self.crowded {
            "; no spot clear of the other texts was found, so it may land on one: make room or make it smaller"
        } else {
            ""
        };
        match (self.position, self.by) {
            (Some([x, y]), _) => format!(
                " (move it {words}: {{\"op\": \"set_layer_value\", \"layer\": \"{}\", \"path\": \"transform.position\", \"value\": [{x:.0}, {y:.0}]{format}}}{crowded})",
                self.layer
            ),
            // Keyframed: every keyframe moved alike, the motion kept.
            (None, Some([bx, by])) => format!(
                " (move it {words}: {{\"op\": \"nudge\", \"layer\": \"{}\", \"by\": [{bx:.0}, {by:.0}]{format}}}{crowded})",
                self.layer
            ),
            (None, None) => format!(" (move it {words}{crowded})"),
        }
    }
}

/// The exact scope of one check, without parsing its human-readable report.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutCheck {
    pub composition: String,
    pub formats: Vec<String>,
    pub samples: u32,
    pub issues: Vec<LayoutIssue>,
    /// Texts a thin shape crosses (a line, a rule): said so the agent knows the check saw
    /// it, not counted as issues (a line through a title is often the design).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_shapes: Vec<OnShape>,
}

/// A text crossed by a thin shape in a format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OnShape {
    pub format: String,
    pub text: String,
    pub shape: String,
}

pub struct LayoutReport {
    pub text: String,
    pub check: LayoutCheck,
}

/// How many moments of the composition are checked when no one asks for another number.
pub const DEFAULT_SAMPLES: u32 = 10;

/// Where each layer of `project`'s main composition is in `format` at `t`, as `compositor`
/// lays it out.
pub fn geometry(
    compositor: &mut motioon_engine::Compositor,
    project: &Project,
    format: &Format,
    t: Time,
) -> Result<Vec<LayerGeometry>, String> {
    let comp = project
        .main_composition()
        .ok_or("the project has no main composition")?;
    compositor
        .layer_geometry(project, comp, format, t)
        .map_err(|e| format!("{e:#}"))
}

/// The formats a check looks at when none is named: those that are on.
pub fn enabled_formats(project: &Project) -> Vec<Format> {
    project
        .formats
        .iter()
        .filter(|f| f.enabled)
        .cloned()
        .collect()
}

/// The check of the bundle at `bundle` (whose document is `project`) in `formats`, at
/// [`DEFAULT_SAMPLES`] moments: what `check_layout` finds there, for one who has no server
/// (a production judging its edit).
pub fn check_bundle(
    project: &Project,
    inherited: &Brand,
    bundle: &std::path::Path,
    formats: &[Format],
) -> Result<LayoutReport, String> {
    let mut compositor = motioon_engine::Compositor::new();
    compositor.set_media(bundle.to_path_buf(), motioon_media::AvMediaSource::new());
    inspect(
        project,
        inherited,
        formats,
        DEFAULT_SAMPLES,
        Some(bundle),
        &mut |p, f, t| geometry(&mut compositor, p, f, t),
    )
}

/// A box on the canvas: left, top, right, bottom.
type Bounds = (f64, f64, f64, f64);

/// The layers inside a logo's clear space: `logo` its box, `share` of its height kept clear
/// on each side, `others` the texts and shapes drawn with it (id, box). Each one inside, with
/// how deep and the shortest move (x, y) that takes it out.
pub fn crowding(
    logo: Bounds,
    share: f64,
    others: &[(String, Bounds)],
) -> Vec<(String, f64, [f64; 2])> {
    let m = (logo.3 - logo.1) * share;
    let zone = (logo.0 - m, logo.1 - m, logo.2 + m, logo.3 + m);
    others
        .iter()
        .filter_map(|(id, b)| {
            let across = zone.2.min(b.2) - zone.0.max(b.0);
            let down = zone.3.min(b.3) - zone.1.max(b.1);
            if across <= 0.5 || down <= 0.5 {
                return None;
            }
            let moves = [
                [-(b.2 - zone.0), 0.0],
                [zone.2 - b.0, 0.0],
                [0.0, -(b.3 - zone.1)],
                [0.0, zone.3 - b.1],
            ];
            let best = moves
                .into_iter()
                .min_by(|a, c| (a[0].abs() + a[1].abs()).total_cmp(&(c[0].abs() + c[1].abs())))?;
            Some((id.clone(), across.min(down), best.map(f64::round)))
        })
        .collect()
}

/// The texts and shapes inside the clear space the design system keeps around the logo
/// (`share` of its height on each side), in `formats` at `samples` moments: the logo is an
/// image layer of one of the `logo_files`; the background (a layer over most of the canvas)
/// and the logo itself are never counted. One issue per layer and logo, where it was deepest.
pub fn clear_space_check(
    project: &Project,
    inherited: &Brand,
    formats: &[Format],
    samples: u32,
    (logo_files, share): (&[String], f64),
    geometry: &mut Geometry,
) -> Result<Vec<LayoutIssue>, String> {
    let file_name = |p: &str| {
        std::path::Path::new(p)
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
    };
    let logos: Vec<String> = logo_files.iter().filter_map(|f| file_name(f)).collect();
    let mut issues: Vec<LayoutIssue> = Vec::new();
    for format in formats {
        let (resolved, _) = project.for_format(&format.id, inherited);
        let Some(comp) = resolved.main_composition() else {
            return Err("the project has no main composition".into());
        };
        let is_logo = |layer: &motioon_model::Layer| match &layer.kind {
            LayerKind::Image(image) => resolved
                .assets
                .iter()
                .find(|a| a.id == image.asset)
                .and_then(|a| file_name(&a.path))
                .is_some_and(|n| logos.contains(&n)),
            _ => false,
        };
        let area = format.width as f64 * format.height as f64;
        for k in 0..samples.max(1) {
            let t = Time(comp.duration.0 * k as i64 / samples.max(1) as i64).rounded_to_ms();
            let geo = geometry(&resolved, format, t)?;
            let bbox = |g: &motioon_engine::LayerGeometry| {
                let c = g.drawn_corners();
                let (x0, x1) = c
                    .iter()
                    .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)));
                let (y0, y1) = c
                    .iter()
                    .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
                (x0, y0, x1, y1)
            };
            let shown =
                |g: &&motioon_engine::LayerGeometry| g.active && g.has_content && g.opacity >= 0.05;
            for logo in geo.iter().filter(shown) {
                let Some(layer) = comp.layer(&logo.id) else {
                    continue;
                };
                if !is_logo(layer) {
                    continue;
                }
                let others: Vec<(String, Bounds)> = geo
                    .iter()
                    .filter(shown)
                    .filter(|g| g.id != logo.id)
                    .filter_map(|g| {
                        let l = comp.layer(&g.id)?;
                        if !matches!(l.kind, LayerKind::Text(_) | LayerKind::Shape(_)) || is_logo(l)
                        {
                            return None;
                        }
                        let b = bbox(g);
                        // The background, or a card the logo sits on: not crowding it.
                        ((b.2 - b.0) * (b.3 - b.1) < 0.85 * area).then(|| (g.id.0.clone(), b))
                    })
                    .collect();
                for (id, depth, shift) in crowding(bbox(logo), share, &others) {
                    match issues.iter_mut().find(|i| {
                        i.format == format.id.0
                            && i.layer == id
                            && i.with.as_deref() == Some(&logo.id.0)
                    }) {
                        Some(found) if found.amount_px < depth => {
                            found.amount_px = depth.round();
                            found.shift = Some(shift);
                        }
                        Some(_) => {}
                        None => issues.push(LayoutIssue {
                            format: format.id.0.clone(),
                            layer: id,
                            kind: IssueKind::LogoClearSpace,
                            amount_px: depth.round(),
                            first_at: t,
                            with: Some(logo.id.0.clone()),
                            edge: None,
                            shift: Some(shift),
                            position: None,
                            by: None,
                            crowded: false,
                        }),
                    }
                }
            }
        }
    }
    Ok(issues)
}

/// Where a layer was when an issue was worst: its box, the room it must stay in, whether it
/// is a text (which must not land on another), and how a move on the canvas reads where its
/// position is (the inverse of its parent's turn and scale; none when the parent is
/// flattened to nothing).
type Place = (Bounds, Bounds, bool, Option<[f64; 4]>);

/// An issue of one layer as the check gathers it over the moments.
struct Found {
    layer: String,
    kind: IssueKind,
    with: Option<String>,
    first: Time,
    /// The worst value seen (negative for a size, which is not a distance).
    amount: f64,
    /// The edges it went past when it was worst.
    edge: Option<String>,
    /// The move that clears it at its worst, before it is placed clear of other texts.
    shift: Option<[f64; 2]>,
    /// Its box then, the room it must stay in and whether it is a text (which must not land
    /// on another).
    place: Option<Place>,
    /// No placement clear of the other texts was found for the move.
    crowded: bool,
    times: u32,
}

/// Counts `kind` on `layer` (with `with`) at `t`: the first time it is seen, it is added.
fn note(
    found: &mut Vec<Found>,
    layer: &str,
    kind: IssueKind,
    with: Option<&str>,
    t: Time,
    amount: f64,
    (edge, shift, place): (Option<String>, Option<[f64; 2]>, Option<Place>),
) {
    match found
        .iter_mut()
        .find(|f| f.layer == layer && f.kind == kind && f.with.as_deref() == with)
    {
        Some(f) => {
            if amount > f.amount {
                f.amount = amount;
                f.edge = edge;
                f.shift = shift;
                f.place = place;
            }
            f.times += 1;
        }
        None => found.push(Found {
            layer: layer.to_string(),
            kind,
            with: with.map(str::to_string),
            first: t,
            amount,
            edge,
            shift,
            place,
            crowded: false,
            times: 1,
        }),
    }
}

/// A little past the line, so a moved layer is clear of it after rounding.
const CLEAR: f64 = 2.0;

/// The move that takes a box back inside, given how far it goes past each edge (left, top,
/// right, bottom): none when it goes past both edges of an axis (it is too big to fit).
fn back_inside(past: [f64; 4]) -> Option<[f64; 2]> {
    let axis = |before: f64, after: f64| match (before > 1.0, after > 1.0) {
        (true, true) => None,
        (true, false) => Some(before + CLEAR),
        (false, true) => Some(-(after + CLEAR)),
        (false, false) => Some(0.0),
    };
    let (dx, dy) = (axis(past[0], past[2])?, axis(past[1], past[3])?);
    (dx != 0.0 || dy != 0.0).then_some([dx.ceil_away(), dy.ceil_away()])
}

/// The move that takes box `a` off box `b`, along the axis where they overlap least, away
/// from `b`'s center.
fn off_of(a: Bounds, b: Bounds) -> [f64; 2] {
    let across = a.2.min(b.2) - a.0.max(b.0);
    let down = a.3.min(b.3) - a.1.max(b.1);
    let away = |mine: f64, theirs: f64| if mine >= theirs { 1.0 } else { -1.0 };
    if down <= across {
        let dy = away(a.1 + a.3, b.1 + b.3) * (down + CLEAR);
        [0.0, dy.ceil_away()]
    } else {
        let dx = away(a.0 + a.2, b.0 + b.2) * (across + CLEAR);
        [dx.ceil_away(), 0.0]
    }
}

/// Whether two boxes cross at all (by more than a pixel each way).
fn overlap_any(a: Bounds, b: Bounds) -> bool {
    a.2.min(b.2) - a.0.max(b.0) > 1.0 && a.3.min(b.3) - a.1.max(b.1) > 1.0
}

/// Whether two text boxes are drawn over each other (as the check counts it: boxes that only
/// touch are not).
fn overlap(a: Bounds, b: Bounds) -> bool {
    let across = a.2.min(b.2) - a.0.max(b.0);
    let down = a.3.min(b.3) - a.1.max(b.1);
    let shorter = (a.3 - a.1).min(b.3 - b.1);
    across > 4.0 && down > 4.0_f64.max(0.15 * shorter)
}

/// The move nearest to `base` that puts box `b` inside `room` and off every box of `others`:
/// `base` itself, or `base` with a step past one or two of the boxes it would land on. None
/// when none is found.
fn placed(b: Bounds, base: [f64; 2], others: &[Bounds], room: Bounds) -> Option<[f64; 2]> {
    let moved = |s: [f64; 2]| (b.0 + s[0], b.1 + s[1], b.2 + s[0], b.3 + s[1]);
    let fits = |s: [f64; 2]| {
        let m = moved(s);
        let inside = m.0 >= room.0 - 1.0
            && m.1 >= room.1 - 1.0
            && m.2 <= room.2 + 1.0
            && m.3 <= room.3 + 1.0;
        inside && !others.iter().any(|o| overlap(m, *o))
    };
    // Steps past each box it lands on: below, above, right of, left of it.
    let steps = |s: [f64; 2]| -> Vec<[f64; 2]> {
        let m = moved(s);
        others
            .iter()
            .filter(|o| overlap(m, **o))
            .flat_map(|o| {
                [
                    [s[0], s[1] + (o.3 - m.1) + CLEAR],
                    [s[0], s[1] - (m.3 - o.1) - CLEAR],
                    [s[0] + (o.2 - m.0) + CLEAR, s[1]],
                    [s[0] - (m.2 - o.0) - CLEAR, s[1]],
                ]
            })
            .map(|[x, y]| [x.ceil_away(), y.ceil_away()])
            .collect()
    };
    let mut tried = vec![base];
    let mut next = vec![base];
    for _ in 0..2 {
        next = next.into_iter().flat_map(steps).collect();
        tried.extend(next.iter().copied());
    }
    tried
        .into_iter()
        .filter(|s| fits(*s))
        .min_by(|a, b| a[0].hypot(a[1]).total_cmp(&b[0].hypot(b[1])))
}

/// Rounding a move away from zero, so it never falls short.
trait CeilAway {
    fn ceil_away(self) -> Self;
}

impl CeilAway for f64 {
    fn ceil_away(self) -> f64 {
        if self >= 0.0 {
            self.ceil()
        } else {
            self.floor()
        }
    }
}

/// Whether the picture at `path` hides what is under it: (almost) every pixel opaque. A cut-out
/// (a lifted subject, a logo) does not. Read once per file and change.
fn opaque(path: &std::path::Path) -> bool {
    type Seen = std::collections::HashMap<std::path::PathBuf, (std::time::SystemTime, bool)>;
    static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);
    let Ok(changed) = std::fs::metadata(path).and_then(|m| m.modified()) else {
        return false;
    };
    let mut seen = SEEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let seen = seen.get_or_insert_with(Default::default);
    if let Some((when, is)) = seen.get(path)
        && *when == changed
    {
        return *is;
    }
    let flat = path.extension().is_some_and(|x| {
        ["jpg", "jpeg", "heic", "heif"].contains(&x.to_string_lossy().to_lowercase().as_str())
    });
    let is = flat
        || image::open(path).is_ok_and(|img| {
            if !img.color().has_alpha() {
                return true;
            }
            let rgba = img.to_rgba8();
            let clear = rgba.pixels().filter(|p| p.0[3] < 250).count();
            clear * 100 <= rgba.pixels().len()
        });
    seen.insert(path.to_path_buf(), (changed, is));
    is
}

/// The edges a box goes past by more than a pixel ("left", "top and right"), given how far it
/// goes past each: left, top, right, bottom.
fn edges(past: [f64; 4]) -> Option<String> {
    let names: Vec<&str> = ["left", "top", "right", "bottom"]
        .into_iter()
        .zip(past)
        .filter(|(_, d)| *d > 1.0)
        .map(|(n, _)| n)
        .collect();
    match names.as_slice() {
        [] => None,
        [one] => Some(one.to_string()),
        [rest @ .., last] => Some(format!("{} and {last}", rest.join(", "))),
    }
}

/// The same check with typed issues, for clients that grade specific layers. `inherited` is
/// the brand kit of the project's workspace, under its own.
pub fn inspect(
    project: &Project,
    inherited: &Brand,
    formats: &[Format],
    samples: u32,
    media: Option<&std::path::Path>,
    geometry: &mut Geometry,
) -> Result<LayoutReport, String> {
    let mut report = String::new();
    let mut issues = Vec::new();
    let mut on_shapes = Vec::new();
    let main_format = project
        .formats
        .first()
        .map_or(String::new(), |f| f.id.0.clone());
    for format in formats {
        let (resolved, skipped) = project.for_format(&format.id, inherited);
        let Some(comp) = resolved.main_composition() else {
            return Err("the project has no main composition".into());
        };
        let (w, h) = (format.width as f64, format.height as f64);
        let (sl, st, sr, sb) = format.safe_rect();
        let min_text = 0.026 * w;
        // (layer, issue, other layer) → (moment first seen, worst value, moments seen at)
        let mut found: Vec<Found> = Vec::new();
        // Every text's box at every moment checked, for where a move may land.
        let mut all_texts: Vec<(String, Bounds)> = Vec::new();
        // (text, thin shape) → the moments it crosses the text.
        let mut crossed: std::collections::BTreeMap<(String, String), u32> = Default::default();
        // Per layer: the moments it was visible at, and its text at its largest.
        let mut visible: std::collections::HashMap<String, (u32, f64)> = Default::default();
        for k in 0..samples {
            let t = Time(comp.duration.0 * k as i64 / samples as i64).rounded_to_ms();
            let geo = geometry(&resolved, format, t)?;
            let bbox = |g: &motioon_engine::LayerGeometry| {
                let c = g.drawn_corners();
                let (x0, x1) = c
                    .iter()
                    .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)));
                let (y0, y1) = c
                    .iter()
                    .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
                (x0, y0, x1, y1)
            };
            let siblings = motioon_model::mask::sibling_masks(comp);
            // The text drawn at this moment: (index in the composition, id, box).
            let mut texts: Vec<(usize, String, Bounds)> = Vec::new();
            // Shapes, with their parent, for the thin ones that cross a text.
            let mut shapes: Vec<(String, Option<String>, Bounds)> = Vec::new();
            // What hides what is under it: an opaque picture or a video, whole (not masked,
            // not blended), at this moment: (index, id, box).
            let mut covers: Vec<(usize, String, Bounds)> = Vec::new();
            // Outside, noted once every text of the moment is known (a move must not land on one).
            let mut outs: Vec<(String, IssueKind, [f64; 4], Bounds, Bounds)> = Vec::new();
            for g in geo.iter().filter(|g| g.active && g.has_content) {
                let Some(layer) = comp.layer(&g.id) else {
                    continue;
                };
                let local = t - layer.start;
                // On its way in or out (or carried by a parent that is) it is meant to be off the
                // canvas or faint.
                if layer.opacity.sample(local) < 0.05
                    || motioon_model::transition::carried(comp, layer, t)
                {
                    continue;
                }
                let (mut x0, mut y0, mut x1, mut y1) = bbox(g);
                // A masked layer only shows inside its masks: judge that part.
                let index = comp.layers.iter().position(|l| l.id == g.id).unwrap_or(0);
                for m in motioon_model::mask::masks_of(comp, &siblings, index) {
                    let mask = &comp.layers[m];
                    if !motioon_model::mask::mask_on(mask, t, comp.duration) {
                        continue;
                    }
                    if let Some(mg) = geo.iter().find(|x| x.id == mask.id) {
                        let (a, b, c, d) = bbox(mg);
                        (x0, y0, x1, y1) = (x0.max(a), y0.max(b), x1.min(c), y1.min(d));
                    }
                }
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                let solid = layer.mask.is_none()
                    && layer.blend.is_normal()
                    && layer.opacity.sample(local) > 0.9
                    && motioon_model::mask::masks_of(comp, &siblings, index).is_empty()
                    && match &layer.kind {
                        LayerKind::Video(_) => true,
                        LayerKind::Image(image) => media.is_some_and(|dir| {
                            resolved
                                .assets
                                .iter()
                                .find(|a| a.id == image.asset)
                                .is_some_and(|a| opaque(&dir.join(&a.path)))
                        }),
                        _ => false,
                    };
                if solid {
                    covers.push((index, g.id.0.clone(), (x0, y0, x1, y1)));
                }
                if (x1 - x0) * (y1 - y0) > 0.85 * w * h {
                    continue; // background
                }
                let is_text = matches!(layer.kind, LayerKind::Text(_));
                let seen = visible.entry(g.id.0.clone()).or_insert((0, 0.0));
                seen.0 += 1;
                if is_text {
                    texts.push((index, g.id.0.clone(), (x0, y0, x1, y1)));
                }
                if matches!(layer.kind, LayerKind::Shape(_)) {
                    shapes.push((
                        g.id.0.clone(),
                        layer.parent.as_ref().map(|p| p.0.clone()),
                        (x0, y0, x1, y1),
                    ));
                }
                let b = (x0, y0, x1, y1);
                outs.push((
                    g.id.0.clone(),
                    IssueKind::OutsideCanvas,
                    [-x0, -y0, x1 - w, y1 - h],
                    b,
                    (0.0, 0.0, w, h),
                ));
                if format.safe_area.is_some() {
                    outs.push((
                        g.id.0.clone(),
                        if is_text {
                            IssueKind::TextOutsideSafeArea
                        } else {
                            IssueKind::OutsideSafeArea
                        },
                        [sl - x0, st - y0, x1 - sr, y1 - sb],
                        b,
                        (sl, st, sr, sb),
                    ));
                }
                if let LayerKind::Text(text) = &layer.kind {
                    let size = text.size.sample(local) * g.world.determinant().abs().sqrt();
                    seen.1 = seen.1.max(size);
                }
            }
            // A move on the canvas as its layer's position reads it.
            let to_local = |id: &str| -> Option<[f64; 4]> {
                let parent = comp.layers.iter().find(|l| l.id.0 == id)?.parent.as_ref();
                let Some(parent) = parent else {
                    return Some([1.0, 0.0, 0.0, 1.0]);
                };
                let world = geo.iter().find(|x| &x.id == parent)?.world;
                (world.determinant().abs() > 1e-9).then(|| {
                    let [a, b, c, d, _, _] = world.inverse().as_coeffs();
                    [a, b, c, d]
                })
            };
            // Where a text may go: inside the safe area when there is one, clear of the others.
            let room = if format.safe_area.is_some() {
                (sl, st, sr, sb)
            } else {
                (0.0, 0.0, w, h)
            };
            all_texts.extend(texts.iter().map(|(_, id, b)| (id.clone(), *b)));
            for (id, kind, past, b, area) in &outs {
                let amount = past.iter().copied().fold(f64::MIN, f64::max);
                if amount <= 1.0 {
                    continue;
                }
                let is_text = texts.iter().any(|(_, t, _)| t == id);
                let room = if is_text { room } else { *area };
                note(
                    &mut found,
                    id,
                    *kind,
                    None,
                    t,
                    amount,
                    (
                        edges(*past),
                        back_inside(*past),
                        Some((*b, room, is_text, to_local(id))),
                    ),
                );
            }
            // A thin shape across a text (a rule, an underline drawn as a shape): not the
            // text's parent (its card), and thin next to the letters.
            for (_, text, a) in &texts {
                let parent = comp
                    .layers
                    .iter()
                    .find(|l| &l.id.0 == text)
                    .and_then(|l| l.parent.as_ref());
                for (shape, _, b) in &shapes {
                    if parent.is_some_and(|p| &p.0 == shape) {
                        continue;
                    }
                    // A line or a bar: narrow next to the letters and long next to its width
                    // (a dot or a small badge is not one).
                    let (short, long) = {
                        let (w, h) = (b.2 - b.0, b.3 - b.1);
                        (w.min(h), w.max(h))
                    };
                    let thin = short < 0.4 * (a.3 - a.1) && long >= 4.0 * short;
                    if thin && overlap_any(*a, *b) {
                        let seen = crossed.entry((text.clone(), shape.clone())).or_insert(0);
                        *seen += 1;
                    }
                }
            }
            // Text mostly under something opaque drawn above it: said on the text.
            for (at, id, a) in &texts {
                let area = (a.2 - a.0) * (a.3 - a.1);
                for (_, cover, b) in covers.iter().filter(|(over, ..)| over > at) {
                    let across = a.2.min(b.2) - a.0.max(b.0);
                    let down = a.3.min(b.3) - a.1.max(b.1);
                    if across > 0.0 && down > 0.0 && area > 0.0 && across * down / area > 0.5 {
                        note(
                            &mut found,
                            id,
                            IssueKind::TextCovered,
                            Some(cover),
                            t,
                            (100.0 * across * down / area).round(),
                            (None, None, None),
                        );
                    }
                }
            }
            // Two texts drawn over each other: said on the one on top. Boxes that only touch
            // (lines stacked close, a box's spacing under the letters) are not an overlap.
            for (i, (upper, id, a)) in texts.iter().enumerate() {
                for (lower, other, b) in &texts[..i] {
                    let (top, under, top_box, under_box) = if upper > lower {
                        (id, other, *a, *b)
                    } else {
                        (other, id, *b, *a)
                    };
                    let across = a.2.min(b.2) - a.0.max(b.0);
                    let down = a.3.min(b.3) - a.1.max(b.1);
                    let shorter = (a.3 - a.1).min(b.3 - b.1);
                    if across > 4.0 && down > 4.0_f64.max(0.15 * shorter) {
                        note(
                            &mut found,
                            top,
                            IssueKind::TextOverlap,
                            Some(under),
                            t,
                            down.min(across),
                            (
                                None,
                                Some(off_of(top_box, under_box)),
                                Some((top_box, room, true, to_local(top))),
                            ),
                        );
                    }
                }
            }
        }
        // Something on its way in or out is not a layout problem: a layer that slides in
        // from below is outside the safe area for a moment by design. An issue counts when
        // it holds for more than a quarter of the moments the layer is visible at.
        found.retain(|f| {
            visible
                .get(&f.layer)
                .is_none_or(|(seen, _)| f.times * 4 > *seen)
        });
        // A text's move must not land it on another text, at any moment of the check.
        for f in found.iter_mut() {
            if let (Some(base), Some((b, room, text, _))) = (f.shift, f.place) {
                let others: Vec<Bounds> = all_texts
                    .iter()
                    .filter(|(id, _)| text && *id != f.layer)
                    .map(|(_, o)| *o)
                    .collect();
                // None found: the move still clears what it was for, said as crowded.
                let spot = placed(b, base, &others, room);
                f.crowded = spot.is_none();
                f.shift = Some(spot.unwrap_or(base));
            }
        }
        // Back inside the safe area is back inside the canvas too, and further: one move for
        // the layer, not a short one that leaves it past the safe area.
        let safe: Vec<String> = found
            .iter()
            .filter(|f| {
                matches!(
                    f.kind,
                    IssueKind::OutsideSafeArea | IssueKind::TextOutsideSafeArea
                ) && f.shift.is_some()
            })
            .map(|f| f.layer.clone())
            .collect();
        for f in found
            .iter_mut()
            .filter(|f| f.kind == IssueKind::OutsideCanvas && safe.contains(&f.layer))
        {
            f.shift = None;
        }
        // Text is too small when it is small at its largest (it may grow in from nothing).
        let mut small: Vec<(&String, f64)> = visible
            .iter()
            .filter(|(_, (_, size))| *size > 0.0 && *size < min_text)
            .map(|(id, (_, size))| (id, *size))
            .collect();
        small.sort_by(|a, b| a.0.cmp(b.0));
        for (id, size) in small {
            found.push(Found {
                layer: id.clone(),
                kind: IssueKind::SmallText,
                with: None,
                first: Time::ZERO,
                amount: -size,
                edge: None,
                shift: None,
                place: None,
                crowded: false,
                times: 0,
            });
        }
        report.push_str(&format!(
            "Format {} ({}×{}):\n",
            format.id, format.width, format.height
        ));
        // As for issues: for more than a quarter of the moments the text shows.
        let crossings: Vec<(String, String)> = crossed
            .into_iter()
            .filter(|((text, _), times)| {
                visible.get(text).is_none_or(|(seen, _)| times * 4 > *seen)
            })
            .map(|(pair, _)| pair)
            .collect();
        for s in &skipped {
            report.push_str(&format!("  ! override not applied: {s}\n"));
        }
        if found.is_empty() {
            report.push_str("  no issues found\n");
        }
        for f in &found {
            let (id, t, amount) = (&f.layer, f.first, f.amount);
            let description = match (&f.with, f.kind) {
                (Some(other), IssueKind::TextCovered) => {
                    format!("TEXT is hidden under '{other}' (drawn above it), percent covered:")
                }
                (Some(other), _) => format!("TEXT overlaps '{other}' by"),
                (None, kind) => kind.description().to_string(),
            };
            if amount < 0.0 {
                report.push_str(&format!("  - {id}: {description} {:.0}", -amount));
            } else {
                let side = f
                    .edge
                    .as_deref()
                    .map(|e| format!(" on the {e}"))
                    .unwrap_or_default();
                report.push_str(&format!(
                    "  - {id}: {description} {amount:.0} px{side} (first at {t})"
                ));
            }
            // The position after the move, for a layer that stays where it is: the move read in
            // its parent's coordinates when it has one.
            let by = f.shift.and_then(|[dx, dy]| {
                let [a, b, cc, d] = f.place.and_then(|p| p.3)?;
                Some([a * dx + cc * dy, b * dx + d * dy])
            });
            let position = by.and_then(|[lx, ly]| {
                let (c, i) = resolved.find_layer(&id.as_str().into())?;
                match &c.layers[i].transform.position {
                    motioon_model::Property::Static(p) => Some([p.x + lx, p.y + ly]),
                    _ => None,
                }
            });
            let issue = LayoutIssue {
                format: format.id.0.clone(),
                layer: id.clone(),
                kind: f.kind,
                amount_px: amount.abs(),
                first_at: t,
                with: f.with.clone(),
                edge: f.edge.clone(),
                shift: f.shift,
                position,
                by: by.map(|[x, y]| [x.ceil_away(), y.ceil_away()]),
                crowded: f.crowded,
            };
            report.push_str(&issue.move_hint(&main_format));
            report.push('\n');
            issues.push(issue);
        }
        for (text, shape) in crossings {
            report.push_str(&format!(
                "  · {text} sits on '{shape}' (a thin shape; fine if meant)\n"
            ));
            on_shapes.push(OnShape {
                format: format.id.0.clone(),
                text,
                shape,
            });
        }
    }
    Ok(LayoutReport {
        text: report,
        check: LayoutCheck {
            composition: project.main.0.clone(),
            formats: formats.iter().map(|f| f.id.0.clone()).collect(),
            samples,
            issues,
            on_shapes,
        },
    })
}

#[cfg(test)]
mod clear_space_tests {
    use super::*;

    #[test]
    fn a_title_inside_the_logos_clear_space_is_named_with_the_move_out_and_one_clear_of_it_is_not()
    {
        // A 200 × 100 logo at the top left; a quarter of its height (25 px) kept clear.
        let logo = (100.0, 100.0, 300.0, 200.0);
        // Crowded: a title starting 10 px under the logo, inside the 25 px band.
        let found = crowding(
            logo,
            0.25,
            &[("title".into(), (100.0, 210.0, 500.0, 280.0))],
        );
        assert_eq!(found.len(), 1);
        let (id, depth, shift) = &found[0];
        assert_eq!(id, "title");
        assert_eq!(*depth, 15.0);
        // The shortest way out: 15 px down, to the band's edge.
        assert_eq!(*shift, [0.0, 15.0]);
        // Clear: the same title 30 px under the logo.
        assert!(
            crowding(
                logo,
                0.25,
                &[("title".into(), (100.0, 230.0, 500.0, 300.0))]
            )
            .is_empty()
        );
    }
}
