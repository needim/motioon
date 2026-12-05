//! Masks: which layers a mask layer masks.
//!
//! As in Figma, a mask masks the layers above it that share its parent, up to the next mask
//! among them; the children of a masked layer are masked with it. A mask that is hidden or
//! outside its time masks nothing (the layers show as they are).

use crate::document::{Composition, Layer, LayerId};
use crate::time::Time;

/// For each layer of `comp` (by index), the mask right below it among its siblings, if any.
pub fn sibling_masks(comp: &Composition) -> Vec<Option<usize>> {
    let mut out = vec![None; comp.layers.len()];
    for (i, layer) in comp.layers.iter().enumerate() {
        if layer.mask.is_some() {
            continue;
        }
        out[i] = comp.layers[..i]
            .iter()
            .rposition(|l| l.parent == layer.parent && l.mask.is_some())
            .filter(|&m| {
                !comp.layers[m + 1..i]
                    .iter()
                    .any(|l| l.parent == layer.parent && l.mask.is_some())
            });
    }
    out
}

/// The masks that apply to layer `i`: its own (below it among its siblings), then those of
/// its parent, grandparent… (innermost first).
pub fn masks_of(comp: &Composition, siblings: &[Option<usize>], i: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut at = Some(i);
    let mut guard = 0;
    while let Some(k) = at {
        if let Some(m) = siblings.get(k).copied().flatten() {
            out.push(m);
        }
        at = comp.layers[k]
            .parent
            .as_ref()
            .and_then(|p| comp.layers.iter().position(|l| &l.id == p));
        guard += 1;
        if guard > comp.layers.len() {
            break;
        }
    }
    out
}

/// Does the mask layer mask anything at composition time `t`?
pub fn mask_on(layer: &Layer, t: Time, comp_duration: Time) -> bool {
    layer.mask.is_some() && layer.is_active(t, comp_duration)
}

/// The layers a mask layer masks directly (its siblings above it, up to the next mask).
pub fn masked_by<'a>(comp: &'a Composition, mask: &LayerId) -> Vec<&'a Layer> {
    let siblings = sibling_masks(comp);
    let Some(m) = comp.layers.iter().position(|l| &l.id == mask) else {
        return Vec::new();
    };
    comp.layers
        .iter()
        .enumerate()
        .filter(|(i, _)| siblings[*i] == Some(m))
        .map(|(_, l)| l)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::MaskKind;

    fn comp(layers: &[(&str, Option<&str>, bool)]) -> Composition {
        let layers: Vec<serde_json::Value> = layers
            .iter()
            .map(|&(id, parent, mask)| {
                let mut l = serde_json::json!({
                    "id": id, "kind": "shape", "shape": {"type": "rect", "size": [10, 10]}
                });
                if let Some(p) = parent {
                    l["parent"] = p.into();
                }
                if mask {
                    l["mask"] = "alpha".into();
                }
                l
            })
            .collect();
        serde_json::from_value(serde_json::json!({"id": "c", "duration": "2s", "layers": layers}))
            .unwrap()
    }

    #[test]
    fn a_mask_covers_its_siblings_above_up_to_the_next_mask() {
        // Bottom to top.
        let c = comp(&[
            ("under", None, false),
            ("m1", None, true),
            ("a", None, false),
            ("a-child", Some("a"), false),
            ("m2", None, true),
            ("b", None, false),
        ]);
        let s = sibling_masks(&c);
        assert_eq!(s, vec![None, None, Some(1), None, None, Some(4)]);
        // The child is masked through its parent.
        assert_eq!(masks_of(&c, &s, 3), vec![1]);
        let names = |m: &str| -> Vec<String> {
            masked_by(&c, &m.into())
                .iter()
                .map(|l| l.id.0.clone())
                .collect()
        };
        assert_eq!(names("m1"), vec!["a"]);
        assert_eq!(names("m2"), vec!["b"]);
    }

    #[test]
    fn masks_inside_a_parent_only_cover_their_siblings_and_chain_with_outer_ones() {
        let c = comp(&[
            ("outer", None, true),
            ("card", None, false),
            ("inner", Some("card"), true),
            ("photo", Some("card"), false),
        ]);
        let s = sibling_masks(&c);
        assert_eq!(s[1], Some(0));
        assert_eq!(s[3], Some(2));
        assert_eq!(masks_of(&c, &s, 3), vec![2, 0]);
    }

    #[test]
    fn the_mask_kind_survives_saving_and_loading() {
        let c = comp(&[("m", None, true), ("a", None, false)]);
        let json = serde_json::to_value(&c).unwrap();
        assert_eq!(json["layers"][0]["mask"], "alpha");
        assert!(json["layers"][1].get("mask").is_none());
        let back: Composition = serde_json::from_value(json).unwrap();
        assert_eq!(back.layers[0].mask, Some(MaskKind::Alpha));
    }
}
