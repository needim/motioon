//! Document paths (`transform.position`, `effects.0.radius`, `animators.1.from.opacity`): the
//! one place that reads and writes a value tree by path.
//!
//! - [`get`] / [`set`] on a JSON tree, and [`LayerTree`] on a layer: legacy paths redirected,
//!   and values the document leaves out while they are at their default readable like
//!   written ones.
//! - [`info`]: what a path holds (its unit, whether it can be keyframed).
//! - [`patch`]: the routine behind `SetLayerValue`, `SetCompValue` and `SetFormatValue`, with
//!   the fields each may write ([`Patch::WRITABLE`], kept beside the structs).
//! - [`is_under`], [`key_time`] and [`for_each_property_mut`] / [`properties`].

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::command::CommandError;
use crate::document::Layer;
use crate::time::Time;

/// Whether `path` is `prefix` or lies under it (`transform.position` is under `transform`,
/// `transformer` is not).
pub fn is_under(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// The value at `path` in `tree` (`None` if a segment is missing).
pub fn get<'a>(tree: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(tree, |cur, seg| match cur {
        Value::Object(map) => map.get(seg),
        Value::Array(items) => items.get(seg.parse::<usize>().ok()?),
        _ => None,
    })
}

/// The value at `path` in `tree`, to change in place.
pub fn get_mut<'a>(tree: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    path.split('.').try_fold(tree, |cur, seg| match cur {
        Value::Object(map) => map.get_mut(seg),
        Value::Array(items) => items.get_mut(seg.parse::<usize>().ok()?),
        _ => None,
    })
}

/// Changes the value at `path` and returns the old one (`null` if absent).
/// The last segment is created if missing; a `null` value removes the field. In a list, the
/// index one past the end adds the item (as agents write a new fill: `fills.1`), and `null`
/// removes the item (a command undoes that by setting the whole list back).
pub fn set(tree: &mut Value, path: &str, value: Value) -> Result<Value, CommandError> {
    let invalid = || CommandError::InvalidPath(path.to_string());
    let segments: Vec<&str> = path.split('.').collect();
    if segments.iter().any(|s| s.is_empty()) {
        return Err(invalid());
    }
    let (last, parents) = segments.split_last().ok_or_else(invalid)?;
    let mut parent = tree;
    for (depth, seg) in parents.iter().enumerate() {
        parent = match parent {
            Value::Object(map) => map.get_mut(*seg).ok_or_else(invalid)?,
            Value::Array(items) => {
                let len = items.len();
                let i: usize = seg.parse().map_err(|_| invalid())?;
                if i >= len {
                    // A field of an item that is not there: making the item would guess the
                    // rest of it (a fill's color), so say how to add it instead.
                    return Err(missing_item(path, &segments[..depth], len));
                }
                &mut items[i]
            }
            _ => return Err(invalid()),
        };
    }
    match parent {
        Value::Object(map) => Ok(if value.is_null() {
            map.remove(*last).unwrap_or(Value::Null)
        } else {
            map.insert(last.to_string(), value).unwrap_or(Value::Null)
        }),
        Value::Array(items) => {
            let i: usize = last.parse().map_err(|_| invalid())?;
            match (i.cmp(&items.len()), value.is_null()) {
                (std::cmp::Ordering::Less, true) => Ok(items.remove(i)),
                (std::cmp::Ordering::Less, false) => Ok(std::mem::replace(&mut items[i], value)),
                (std::cmp::Ordering::Equal, false) => {
                    items.push(value);
                    Ok(Value::Null)
                }
                _ => Err(missing_item(path, parents, items.len())),
            }
        }
        _ => Err(invalid()),
    }
}

/// The list an item is taken out of when `value` (null) is set at `path` (`fills.0` → `fills`):
/// the items after it move, so undo sets the whole list back rather than the one item.
pub fn removed_from(path: &str, value: &Value) -> Option<String> {
    let (parent, last) = path.rsplit_once('.')?;
    (value.is_null() && last.parse::<usize>().is_ok()).then(|| parent.to_string())
}

fn missing_item(path: &str, list: &[&str], len: usize) -> CommandError {
    let list = list.join(".");
    let items = match len {
        0 => "none".to_string(),
        1 => format!("{list}.0"),
        n => format!("{list}.0..{list}.{}", n - 1),
    };
    CommandError::MissingItem {
        path: path.to_string(),
        list,
        len,
        items,
    }
}

/// A keyframe's time (`"t"`): text (`"1.5s"`) or seconds as a number, as [`Time`] reads it.
pub fn key_time(key: &Value) -> Option<Time> {
    serde::Deserialize::deserialize(key.get("t")?).ok()
}

/// Calls `f` on every animated property (an object with `keyframes`) in `tree`, at any depth.
pub fn for_each_property_mut(tree: &mut Value, f: &mut impl FnMut(&mut Value)) {
    match tree {
        Value::Object(map) if map.contains_key("keyframes") => f(tree),
        Value::Object(map) => map.values_mut().for_each(|v| for_each_property_mut(v, f)),
        Value::Array(items) => items.iter_mut().for_each(|v| for_each_property_mut(v, f)),
        _ => {}
    }
}

/// Every animated property (an object with `keyframes`) in `tree` with its path.
pub fn properties(tree: &Value) -> Vec<(String, &Value)> {
    fn walk<'a>(v: &'a Value, path: &mut Vec<String>, out: &mut Vec<(String, &'a Value)>) {
        match v {
            Value::Object(map) if map.contains_key("keyframes") => out.push((path.join("."), v)),
            Value::Object(map) => {
                for (k, x) in map {
                    path.push(k.clone());
                    walk(x, path, out);
                    path.pop();
                }
            }
            Value::Array(items) => {
                for (i, x) in items.iter().enumerate() {
                    path.push(i.to_string());
                    walk(x, path, out);
                    path.pop();
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(tree, &mut Vec::new(), &mut out);
    out
}

// ---------------------------------------------------------------------------
// What a path holds
// ---------------------------------------------------------------------------

/// The unit a value is shown and typed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// A time edited in seconds.
    Seconds,
    /// A time edited in milliseconds.
    Ms,
    /// A fraction shown as a percentage (1 = 100%).
    Percent,
    Degrees,
    Db,
    Plain,
}

/// What a layer path holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropertyInfo {
    pub unit: Unit,
    /// Whether it can be keyframed: `false` for plain values (a fade, a text animator's
    /// settings).
    pub keyframes: bool,
}

/// What an unwritten value reads as.
#[derive(Clone, Copy)]
enum Unset {
    /// Nothing: an unwritten value is not there.
    Absent,
    /// The default serde leaves out of the document (writing it back leaves it out again).
    Omitted(fn() -> Value),
    /// The value that changes nothing, which the document writes as no value (`None`).
    Neutral(fn() -> Value),
}

struct Fact {
    /// Segments: a name, `*` (one index) or `**` (any number of segments).
    pattern: &'static str,
    /// Layer kinds it is about (any when empty).
    kinds: &'static [&'static str],
    unit: Unit,
    keyframes: bool,
    unset: Unset,
}

const CLIPS: &[&str] = &["video", "audio"];

fn json(v: impl Serialize) -> Value {
    serde_json::to_value(v).expect("document values serialize")
}

/// Facts about layer paths, first match wins. A default with a `*` applies to an item that is
/// there (the handle of a point the path has).
const FACTS: &[Fact] = {
    use crate::text_anim::UnitState;
    use Unit::*;
    use Unset::*;
    const fn fact(pattern: &'static str, unit: Unit, keyframes: bool, unset: Unset) -> Fact {
        Fact {
            pattern,
            kinds: &[],
            unit,
            keyframes,
            unset,
        }
    }
    const fn of(kinds: &'static [&'static str], f: Fact) -> Fact {
        Fact { kinds, ..f }
    }
    &[
        fact("transform.rotation", Degrees, true, Absent),
        fact("transform.scale", Percent, true, Absent),
        fact("opacity", Percent, true, Absent),
        // Shown as a share of the content box, and of the path a text runs along.
        fact("transform.anchor", Percent, true, Absent),
        fact("path.offset", Percent, true, Absent),
        fact("shape.smoothing", Percent, true, Absent),
        fact("shape.inner", Percent, true, Absent),
        fact("shape.start", Degrees, true, Absent),
        fact("shape.end", Degrees, true, Absent),
        fact("fills.*.opacity", Percent, true, Absent),
        fact("strokes.*.opacity", Percent, true, Absent),
        fact("fills.*.angle", Degrees, true, Absent),
        fact("strokes.*.angle", Degrees, true, Absent),
        fact("fills.*.stops.*.position", Percent, true, Absent),
        fact("strokes.*.stops.*.position", Percent, true, Absent),
        fact(
            "effects",
            Plain,
            false,
            Omitted(|| json(Vec::<Value>::new())),
        ),
        fact(
            "**.points.*.handle_in",
            Plain,
            true,
            Omitted(|| json(crate::document::origin())),
        ),
        fact(
            "**.points.*.handle_out",
            Plain,
            true,
            Omitted(|| json(crate::document::origin())),
        ),
        of(
            &["text"],
            fact(
                "curve",
                Degrees,
                true,
                Omitted(|| json(crate::document::zero())),
            ),
        ),
        of(
            &["text"],
            fact(
                "animators.*.from.opacity",
                Percent,
                false,
                Neutral(|| json(UnitState::IDENTITY.opacity)),
            ),
        ),
        of(
            &["text"],
            fact(
                "animators.*.from.scale",
                Percent,
                false,
                Neutral(|| json(UnitState::IDENTITY.scale)),
            ),
        ),
        of(
            &["text"],
            fact(
                "animators.*.from.rotation",
                Degrees,
                false,
                Neutral(|| json(UnitState::IDENTITY.rotation)),
            ),
        ),
        of(
            &["text"],
            fact(
                "animators.*.from.blur",
                Plain,
                false,
                Neutral(|| json(UnitState::IDENTITY.blur)),
            ),
        ),
        of(
            &["text"],
            fact(
                "animators.*.from.position",
                Plain,
                false,
                Neutral(|| json(UnitState::IDENTITY.offset)),
            ),
        ),
        of(&["text"], fact("animators.*.delay", Ms, false, Absent)),
        of(&["text"], fact("animators.*.stagger", Ms, false, Absent)),
        of(&["text"], fact("animators.*.duration", Ms, false, Absent)),
        of(&["text"], fact("animators.**", Plain, false, Absent)),
        of(CLIPS, fact("volume", Percent, true, Absent)),
        of(
            CLIPS,
            fact(
                "speed",
                Plain,
                true,
                Omitted(|| json(crate::document::one())),
            ),
        ),
        of(
            CLIPS,
            fact("fade_in", Seconds, false, Omitted(|| json(Time::ZERO))),
        ),
        of(
            CLIPS,
            fact("fade_out", Seconds, false, Omitted(|| json(Time::ZERO))),
        ),
        of(
            CLIPS,
            fact(
                "eq.low",
                Db,
                false,
                Neutral(|| json(crate::document::Eq::default().low)),
            ),
        ),
        of(
            CLIPS,
            fact(
                "eq.mid",
                Db,
                false,
                Neutral(|| json(crate::document::Eq::default().mid)),
            ),
        ),
        of(
            CLIPS,
            fact(
                "eq.high",
                Db,
                false,
                Neutral(|| json(crate::document::Eq::default().high)),
            ),
        ),
        of(CLIPS, fact("compressor.threshold", Db, true, Absent)),
        of(CLIPS, fact("compressor.makeup", Db, true, Absent)),
        of(
            &["captions"],
            fact("words", Plain, false, Omitted(|| json(Vec::<Value>::new()))),
        ),
        of(
            &["captions"],
            fact("cues", Plain, false, Omitted(|| json(Vec::<Value>::new()))),
        ),
    ]
};

/// Matches `path` against a fact's `pattern`. `Some(n)`: it matches, and the first `n`
/// segments of `path` name the item the last `*` stands for (0 without a `*`).
fn matches(pattern: &[&str], path: &[&str], consumed: usize, item: usize) -> Option<usize> {
    match (pattern.first(), path.first()) {
        (None, None) => Some(item),
        (Some(&"**"), _) => (0..=path.len())
            .find_map(|skip| matches(&pattern[1..], &path[skip..], consumed + skip, item)),
        (Some(&"*"), Some(seg)) if seg.parse::<usize>().is_ok() => {
            matches(&pattern[1..], &path[1..], consumed + 1, consumed + 1)
        }
        (Some(p), Some(seg)) if p == seg => matches(&pattern[1..], &path[1..], consumed + 1, item),
        _ => None,
    }
}

fn find(path: &str, kind: Option<&str>) -> impl Iterator<Item = (&'static Fact, usize)> {
    let segments: Vec<&str> = path.split('.').collect();
    FACTS.iter().filter_map(move |f| {
        if let Some(kind) = kind
            && !f.kinds.is_empty()
            && !f.kinds.contains(&kind)
        {
            return None;
        }
        let pattern: Vec<&str> = f.pattern.split('.').collect();
        matches(&pattern, &segments, 0, 0).map(|item| (f, item))
    })
}

/// What the layer path `path` holds: plain with keyframes when nothing is known about it.
pub fn info(path: &str) -> PropertyInfo {
    find(path, None).next().map_or(
        PropertyInfo {
            unit: Unit::Plain,
            keyframes: true,
        },
        |(f, _)| PropertyInfo {
            unit: f.unit,
            keyframes: f.keyframes,
        },
    )
}

/// What `path` reads as on a layer of `kind` whose JSON is `tree` and which does not write it.
fn unset(kind: &str, tree: &Value, path: &str) -> Option<Value> {
    let (fact, item) = find(path, Some(kind)).next()?;
    let value = match fact.unset {
        Unset::Absent => return None,
        Unset::Omitted(v) | Unset::Neutral(v) => v,
    };
    let segments: Vec<&str> = path.split('.').collect();
    (item == 0 || get(tree, &segments[..item].join(".")).is_some()).then(value)
}

// ---------------------------------------------------------------------------
// A layer as a value tree
// ---------------------------------------------------------------------------

/// A layer's JSON form, read and written by path the way commands and tools see it.
pub struct LayerTree {
    kind: &'static str,
    tree: Value,
}

impl LayerTree {
    pub fn of(layer: &Layer) -> Self {
        LayerTree {
            kind: layer.kind.id(),
            tree: json(layer),
        }
    }

    /// The value at `path`: legacy paths redirected, unwritten defaults read as their value.
    pub fn get(&self, path: &str) -> Option<Value> {
        let path = crate::shapes::alias_read(self.kind, path);
        get(&self.tree, path)
            .cloned()
            .or_else(|| unset(self.kind, &self.tree, path))
    }

    /// Writes `value` where [`LayerTree::get`] reads `path`; returns the old value.
    pub fn set(&mut self, path: &str, value: Value) -> Result<Value, CommandError> {
        set(
            &mut self.tree,
            crate::shapes::alias_read(self.kind, path),
            value,
        )
    }

    /// The layer's JSON form, as written in the document.
    pub fn json(&self) -> &Value {
        &self.tree
    }

    pub fn into_layer(self) -> Result<Layer, serde_json::Error> {
        serde_json::from_value(self.tree)
    }
}

// ---------------------------------------------------------------------------
// Patching a document value
// ---------------------------------------------------------------------------

/// The top-level fields a `Set*Value` command may write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writable {
    Only(&'static [&'static str]),
    AllBut(&'static [&'static str]),
}

impl Writable {
    /// Whether `path` (by its first segment) may be written.
    pub fn allows(self, path: &str) -> bool {
        let first = path.split('.').next().unwrap_or_default();
        match self {
            Writable::Only(fields) => fields.contains(&first),
            Writable::AllBut(fields) => !fields.contains(&first),
        }
    }

    /// Refuses a path that may not be written, naming the ones that may.
    pub fn check(self, path: &str) -> Result<(), CommandError> {
        if self.allows(path) {
            Ok(())
        } else {
            Err(CommandError::ReadOnlyPath(path.to_string(), self))
        }
    }
}

impl std::fmt::Display for Writable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Writable::Only(fields) => write!(f, "it can change: {}", fields.join(", ")),
            Writable::AllBut(fields) => {
                write!(f, "it can change every field but {}", fields.join(", "))
            }
        }
    }
}

/// A document value that `Set*Value` commands change by path.
pub trait Patch: Serialize + DeserializeOwned {
    /// The fields a command may write.
    const WRITABLE: Writable;
    /// What is set aside while patching (a composition's layers, a format's overrides):
    /// never written through the path, and not serialized for nothing.
    type Kept;
    fn take_kept(&mut self) -> Self::Kept;
    fn put_kept(&mut self, kept: Self::Kept);
}

/// Changes `target` by path: `edit` changes its JSON form (returning the old value), which is
/// read back and handed to `finish` (normalizing, checking). On an error `target` is unchanged.
pub fn patch<T: Patch>(
    target: &mut T,
    path: &str,
    edit: impl FnOnce(&mut Value) -> Result<Value, CommandError>,
    finish: impl FnOnce(&mut T) -> Result<(), CommandError>,
) -> Result<Value, CommandError> {
    T::WRITABLE.check(path)?;
    let kept = target.take_kept();
    let mut tree = json(&*target);
    let result = edit(&mut tree).and_then(|old| {
        let mut updated: T =
            serde_json::from_value(tree).map_err(|e| CommandError::InvalidValue {
                path: path.to_string(),
                reason: e.to_string(),
            })?;
        finish(&mut updated)?;
        Ok((old, updated))
    });
    match result {
        Ok((old, mut updated)) => {
            updated.put_kept(kept);
            *target = updated;
            Ok(old)
        }
        Err(e) => {
            target.put_kept(kept);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_path_is_under_itself_and_its_parents_only() {
        assert!(is_under("transform", "transform"));
        assert!(is_under("transform.position.keyframes", "transform"));
        assert!(!is_under("transformer", "transform"));
        assert!(!is_under("transform", "transform.position"));
    }

    #[test]
    fn a_key_time_is_text_or_seconds() {
        assert_eq!(
            key_time(&json!({"t": "1.5s"})),
            Some(Time::from_millis(1500))
        );
        assert_eq!(key_time(&json!({"t": 1.5})), Some(Time::from_millis(1500)));
        assert_eq!(key_time(&json!({"t": true})), None);
        assert_eq!(key_time(&json!({"v": 1})), None);
    }

    #[test]
    fn set_creates_the_last_segment_only() {
        let mut tree = json!({"a": {"b": 1}, "list": [1, 2]});
        assert_eq!(set(&mut tree, "a.c", json!(2)), Ok(Value::Null));
        assert_eq!(set(&mut tree, "list.1", json!(5)), Ok(json!(2)));
        assert!(set(&mut tree, "x.y", json!(1)).is_err());
        assert!(set(&mut tree, "list.9", json!(1)).is_err());
        assert_eq!(set(&mut tree, "a.b", Value::Null), Ok(json!(1)));
        assert_eq!(tree, json!({"a": {"c": 2}, "list": [1, 5]}));
    }

    #[test]
    fn the_index_past_a_list_adds_an_item_and_null_takes_one_out() {
        let mut tree = json!({"fills": [{"color": "#000"}]});
        assert_eq!(
            set(&mut tree, "fills.1", json!({"color": "#fff"})),
            Ok(Value::Null)
        );
        assert_eq!(tree["fills"].as_array().unwrap().len(), 2);
        assert_eq!(
            set(&mut tree, "fills.1", Value::Null),
            Ok(json!({"color": "#fff"}))
        );
        assert_eq!(tree, json!({"fills": [{"color": "#000"}]}));
    }

    #[test]
    fn a_field_of_a_missing_item_says_how_to_add_the_item() {
        let mut tree = json!({"fills": [{"color": "#000"}]});
        let err = set(&mut tree, "fills.1.blend", json!("screen"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("fills has 1 (fills.0)"), "{err}");
        assert!(err.contains("path 'fills.1'"), "{err}");
        assert!(err.contains("nothing was changed"), "{err}");
        assert_eq!(tree, json!({"fills": [{"color": "#000"}]}));
    }

    fn layer(v: Value) -> Layer {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn an_omitted_default_reads_as_what_writing_it_leaves_out() {
        let layers = [
            layer(json!({"id": "s", "kind": "shape", "shape": {"type": "path",
                "points": [{"position": [0, 0]}, {"position": [10, 0]}]}})),
            layer(json!({"id": "t", "kind": "text", "text": "Hi", "size": 40})),
            layer(json!({"id": "v", "kind": "video", "asset": "clip"})),
            layer(json!({"id": "a", "kind": "audio", "asset": "song"})),
            layer(json!({"id": "c", "kind": "captions"})),
        ];
        let mut checked = 0;
        for fact in FACTS
            .iter()
            .filter(|f| matches!(f.unset, Unset::Omitted(_)))
        {
            for l in &layers {
                if !fact.kinds.is_empty() && !fact.kinds.contains(&l.kind.id()) {
                    continue;
                }
                let path = fact.pattern.replace("**.", "shape.").replace('*', "0");
                let mut tree = LayerTree::of(l);
                let Some(read) = tree.get(&path) else {
                    // Only an item that is not there (a point of a layer without points).
                    assert!(fact.pattern.contains('*'), "{} reads no '{path}'", l.id);
                    continue;
                };
                tree.set(&path, read).unwrap();
                let back = tree.into_layer().unwrap();
                assert_eq!(json(&back), json(l), "{} '{path}'", l.id);
                checked += 1;
            }
        }
        assert!(checked >= 10, "{checked}");
    }

    #[test]
    fn a_default_with_an_index_is_only_there_for_an_item_that_is() {
        let l = layer(json!({"id": "s", "kind": "shape", "shape": {"type": "path",
            "points": [{"position": [0, 0]}]}}));
        let tree = LayerTree::of(&l);
        assert_eq!(
            tree.get("shape.points.0.handle_in"),
            Some(json!([0.0, 0.0]))
        );
        assert_eq!(tree.get("shape.points.3.handle_in"), None);
        // A default is about the kinds that have the field.
        assert_eq!(tree.get("curve"), None);
        assert_eq!(tree.get("fade_in"), None);
    }

    #[test]
    fn unset_text_animator_offsets_and_eq_bands_read_as_changing_nothing() {
        let t = layer(
            json!({"id": "t", "kind": "text", "text": "Hi", "size": 40, "animators": [
            {"stagger": "0.05s", "duration": "0.3s", "from": {"opacity": 0}}]}),
        );
        let tree = LayerTree::of(&t);
        assert_eq!(tree.get("animators.0.from.opacity"), Some(json!(0.0)));
        assert_eq!(tree.get("animators.0.from.scale"), Some(json!(1.0)));
        assert_eq!(
            tree.get("animators.0.from.position"),
            Some(json!([0.0, 0.0]))
        );
        assert_eq!(tree.get("animators.1.from.scale"), None);
        let a = layer(json!({"id": "a", "kind": "audio", "asset": "song"}));
        assert_eq!(LayerTree::of(&a).get("eq.mid"), Some(json!(0.0)));
        assert_eq!(LayerTree::of(&a).get("eq"), None);
    }

    #[test]
    fn a_path_says_its_unit_and_whether_it_is_keyframed() {
        assert_eq!(info("fade_in").unit, Unit::Seconds);
        assert!(!info("fade_out").keyframes);
        assert_eq!(info("animators.2.stagger").unit, Unit::Ms);
        assert!(!info("animators.0.unit").keyframes);
        assert_eq!(info("animators.0.from.rotation").unit, Unit::Degrees);
        assert_eq!(info("transform.rotation").unit, Unit::Degrees);
        assert_eq!(info("eq.low").unit, Unit::Db);
        assert_eq!(info("compressor.makeup").unit, Unit::Db);
        assert_eq!(info("transform.anchor").unit, Unit::Percent);
        assert_eq!(info("shape.smoothing").unit, Unit::Percent);
        assert_eq!(info("strokes.1.opacity").unit, Unit::Percent);
        assert_eq!(info("fills.0.stops.2.position").unit, Unit::Percent);
        assert_eq!(info("fills.0.angle").unit, Unit::Degrees);
        assert_eq!(info("shape.end").unit, Unit::Degrees);
        assert!(info("shape.inner").keyframes);
        assert_eq!(
            info("transform.position"),
            PropertyInfo {
                unit: Unit::Plain,
                keyframes: true
            }
        );
    }

    #[test]
    fn the_property_walk_finds_every_keyframed_value_with_its_path() {
        let mut tree = json!({
            "opacity": {"keyframes": [{"t": "0s", "v": 0}]},
            "effects": [{"radius": {"keyframes": [{"t": 1, "v": 2}]}}],
            "size": 4
        });
        let mut paths: Vec<String> = properties(&tree).into_iter().map(|(p, _)| p).collect();
        // The walk follows the map's key order, which serde_json's features decide.
        paths.sort();
        assert_eq!(paths, ["effects.0.radius", "opacity"]);
        let mut seen = 0;
        for_each_property_mut(&mut tree, &mut |_| seen += 1);
        assert_eq!(seen, 2);
    }
}
