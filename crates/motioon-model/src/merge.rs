//! Three-way merges for a fork of a library item taking a newer version: the version it was
//! forked from (`base`), the fork as the workspace changed it (`ours`) and the library's new
//! version (`theirs`). What only one side changed is taken from it; where both changed the
//! same thing differently, the fork's value is kept and the place is named as a conflict, so
//! the person or the agent can look at it.
//!
//! Components are JSON documents: objects merge key by key, and a list of objects that all
//! have an `id` (layers, compositions, assets, variables) merges item by item by that id, so
//! a layer the library added and a text the workspace changed both survive. Skills are
//! markdown: they merge line by line.

use serde_json::{Map, Value};

/// A merge's result and the places both sides changed differently (the fork's value kept).
#[derive(Clone, Debug, PartialEq)]
pub struct Merged<T> {
    pub value: T,
    pub conflicts: Vec<String>,
}

/// Merges three JSON documents.
pub fn json(base: &Value, ours: &Value, theirs: &Value) -> Merged<Value> {
    let mut conflicts = Vec::new();
    let value = value(base, ours, theirs, "", &mut conflicts);
    Merged { value, conflicts }
}

fn value(
    base: &Value,
    ours: &Value,
    theirs: &Value,
    at: &str,
    conflicts: &mut Vec<String>,
) -> Value {
    if ours == theirs {
        return ours.clone();
    }
    if ours == base {
        return theirs.clone();
    }
    if theirs == base {
        return ours.clone();
    }
    match (base, ours, theirs) {
        (Value::Object(b), Value::Object(o), Value::Object(t)) => {
            Value::Object(object(b, o, t, at, conflicts))
        }
        (Value::Array(b), Value::Array(o), Value::Array(t)) if by_id(b) && by_id(o) && by_id(t) => {
            Value::Array(list(b, o, t, at, conflicts))
        }
        _ => {
            conflicts.push(place(at));
            ours.clone()
        }
    }
}

fn place(at: &str) -> String {
    if at.is_empty() {
        "the whole document".into()
    } else {
        at.trim_start_matches('/').to_string()
    }
}

fn object(
    base: &Map<String, Value>,
    ours: &Map<String, Value>,
    theirs: &Map<String, Value>,
    at: &str,
    conflicts: &mut Vec<String>,
) -> Map<String, Value> {
    let mut out = Map::new();
    // The fork's keys keep the fork's order; keys only theirs or only the base has follow.
    let keys = ours
        .keys()
        .chain(theirs.keys().filter(|k| !ours.contains_key(*k)))
        .cloned()
        .collect::<Vec<_>>();
    let keys = keys.into_iter().chain(
        base.keys()
            .filter(|k| !ours.contains_key(*k) && !theirs.contains_key(*k))
            .cloned(),
    );
    for key in keys {
        let here = format!("{at}/{key}");
        match (base.get(&key), ours.get(&key), theirs.get(&key)) {
            (b, Some(o), Some(t)) => {
                out.insert(
                    key,
                    value(b.unwrap_or(&Value::Null), o, t, &here, conflicts),
                );
            }
            // Removed on one side: gone, unless the other side changed it.
            (Some(b), Some(o), None) => {
                if o != b {
                    conflicts.push(place(&here));
                    out.insert(key, o.clone());
                }
            }
            (Some(b), None, Some(t)) => {
                if t != b {
                    conflicts.push(place(&here));
                }
            }
            (None, Some(o), None) => {
                out.insert(key, o.clone());
            }
            (None, None, Some(t)) => {
                out.insert(key, t.clone());
            }
            _ => {}
        }
    }
    out
}

/// Whether a list is one whose items are told apart by their `id`.
fn by_id(list: &[Value]) -> bool {
    !list.is_empty()
        && list
            .iter()
            .all(|v| v.get("id").and_then(Value::as_str).is_some())
}

fn id(v: &Value) -> &str {
    v.get("id").and_then(Value::as_str).unwrap_or_default()
}

fn list(
    base: &[Value],
    ours: &[Value],
    theirs: &[Value],
    at: &str,
    conflicts: &mut Vec<String>,
) -> Vec<Value> {
    let find = |list: &'_ [Value], key: &str| list.iter().find(|v| id(v) == key).cloned();
    let mut out: Vec<Value> = Vec::new();
    // Theirs' order (the library's new arrangement), with the fork's own items after the
    // item they followed in the fork.
    let mut order: Vec<String> = theirs.iter().map(|v| id(v).to_string()).collect();
    for (i, v) in ours.iter().enumerate() {
        let key = id(v).to_string();
        if order.contains(&key) {
            continue;
        }
        let after = ours[..i]
            .iter()
            .rev()
            .map(|p| id(p).to_string())
            .find(|p| order.contains(p));
        let at = after
            .and_then(|p| order.iter().position(|o| *o == p))
            .map_or(0, |p| p + 1);
        order.insert(at, key);
    }
    for key in order {
        let here = format!("{at}/{key}");
        match (find(base, &key), find(ours, &key), find(theirs, &key)) {
            (b, Some(o), Some(t)) => {
                out.push(value(&b.unwrap_or(Value::Null), &o, &t, &here, conflicts))
            }
            (Some(b), Some(o), None) => {
                if o != b {
                    conflicts.push(place(&here));
                    out.push(o);
                }
            }
            (Some(b), None, Some(t)) => {
                if t != b {
                    conflicts.push(place(&here));
                }
            }
            (None, Some(o), None) => out.push(o),
            (None, None, Some(t)) => out.push(t),
            _ => {}
        }
    }
    out
}

/// Merges three texts line by line.
pub fn text(base: &str, ours: &str, theirs: &str) -> Merged<String> {
    let b: Vec<&str> = base.split_inclusive('\n').collect();
    let mine = edits(base, ours);
    let other = edits(base, theirs);
    let mut out = String::new();
    let mut conflicts = Vec::new();
    let (mut i, mut j, mut at) = (0, 0, 0);
    while i < mine.len() || j < other.len() {
        // The next cluster of edits that touch each other.
        let first = match (mine.get(i), other.get(j)) {
            (Some(m), Some(o)) => m.from.min(o.from),
            (Some(m), None) => m.from,
            (None, Some(o)) => o.from,
            (None, None) => break,
        };
        let (mut end, mut ours_in, mut theirs_in) = (first, Vec::new(), Vec::new());
        loop {
            let mut grew = false;
            if let Some(m) = mine.get(i)
                && (m.from < end || m.from == first || (m.from == end && m.from == m.to))
            {
                end = end.max(m.to);
                ours_in.push(m.clone());
                i += 1;
                grew = true;
            }
            if let Some(o) = other.get(j)
                && (o.from < end || o.from == first || (o.from == end && o.from == o.to))
            {
                end = end.max(o.to);
                theirs_in.push(o.clone());
                j += 1;
                grew = true;
            }
            if !grew {
                break;
            }
        }
        out.extend(b[at..first].iter().copied());
        let side = |edits: &[Edit]| -> String {
            let mut s = String::new();
            let mut k = first;
            for e in edits {
                s.extend(b[k..e.from].iter().copied());
                s.push_str(&e.lines);
                k = e.to;
            }
            s.extend(b[k..end].iter().copied());
            s
        };
        let (o, t) = (side(&ours_in), side(&theirs_in));
        if theirs_in.is_empty() || o == t {
            out.push_str(&o);
        } else if ours_in.is_empty() {
            out.push_str(&t);
        } else if end == first {
            // Both only added lines at the same place: both are kept, the library's first.
            out.push_str(&t);
            out.push_str(&o);
        } else {
            let line = first + 1;
            conflicts.push(format!(
                "lines {line}–{} of the version forked",
                end.max(line)
            ));
            out.push_str(&o);
        }
        at = end;
    }
    out.extend(b[at..].iter().copied());
    Merged {
        value: out,
        conflicts,
    }
}

/// A change to a text: base lines `from..to` replaced by `lines`.
#[derive(Clone, Debug)]
struct Edit {
    from: usize,
    to: usize,
    lines: String,
}

fn edits(base: &str, other: &str) -> Vec<Edit> {
    let diff = similar::TextDiff::from_lines(base, other);
    let new: Vec<&str> = other.split_inclusive('\n').collect();
    let mut out: Vec<Edit> = Vec::new();
    for op in diff.ops() {
        if let similar::DiffOp::Equal { .. } = op {
            continue;
        }
        let (old, added) = (op.old_range(), op.new_range());
        let lines: String = new[added].concat();
        match out.last_mut() {
            Some(last) if last.to == old.start => {
                last.to = old.end;
                last.lines.push_str(&lines);
            }
            _ => out.push(Edit {
                from: old.start,
                to: old.end,
                lines,
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_changed_text_and_a_new_layer_from_the_library_both_survive() {
        let base =
            json!({"layers": [{"id": "title", "text": "Name"}, {"id": "bar", "color": "#000"}]});
        let ours = json!({"layers": [{"id": "title", "text": "Ana Silva"}, {"id": "bar", "color": "#000"}]});
        let theirs = json!({"layers": [{"id": "title", "text": "Name"}, {"id": "bar", "color": "#111"}, {"id": "glow", "kind": "shape"}]});
        let m = json(&base, &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(
            m.value,
            json!({"layers": [{"id": "title", "text": "Ana Silva"}, {"id": "bar", "color": "#111"}, {"id": "glow", "kind": "shape"}]})
        );
    }

    #[test]
    fn both_changing_one_value_keeps_the_forks_and_names_the_place() {
        let base = json!({"layers": [{"id": "title", "size": 40}]});
        let ours = json!({"layers": [{"id": "title", "size": 52}]});
        let theirs = json!({"layers": [{"id": "title", "size": 44}]});
        let m = json(&base, &ours, &theirs);
        assert_eq!(m.value, ours);
        assert_eq!(m.conflicts, ["layers/title/size"]);
    }

    #[test]
    fn a_layer_the_fork_added_stays_where_it_was_and_one_it_removed_stays_gone() {
        let base = json!({"layers": [{"id": "a"}, {"id": "b"}]});
        let ours = json!({"layers": [{"id": "a"}, {"id": "mine"}]});
        let theirs = json!({"layers": [{"id": "a", "x": 1}, {"id": "b"}, {"id": "c"}]});
        let m = json(&base, &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(
            m.value,
            json!({"layers": [{"id": "a", "x": 1}, {"id": "mine"}, {"id": "c"}]})
        );
    }

    #[test]
    fn a_skill_merges_line_by_line() {
        let base = "---\nname: x\n---\n1. Hook\n2. Body\n3. CTA\n";
        let ours = "---\nname: x\n---\n1. Hook in 2 s\n2. Body\n3. CTA\n";
        let theirs = "---\nname: x\nversion: 2\n---\n1. Hook\n2. Body\n3. CTA with the logo\n";
        let m = text(base, ours, theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(
            m.value,
            "---\nname: x\nversion: 2\n---\n1. Hook in 2 s\n2. Body\n3. CTA with the logo\n"
        );
        let clash = text(
            base,
            "---\nname: x\n---\n1. Mine\n2. Body\n3. CTA\n",
            "---\nname: x\n---\n1. Theirs\n2. Body\n3. CTA\n",
        );
        assert_eq!(clash.value, "---\nname: x\n---\n1. Mine\n2. Body\n3. CTA\n");
        assert_eq!(clash.conflicts, ["lines 4–4 of the version forked"]);
        // Lines added at the same place on both sides are both kept.
        let both = text("a\n", "a\nmine\n", "a\ntheirs\n");
        assert!(both.conflicts.is_empty());
        assert_eq!(both.value, "a\ntheirs\nmine\n");
    }
}
