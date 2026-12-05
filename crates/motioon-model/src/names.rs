//! The names of the document's enums: the name a value has in the document (its serde name),
//! the name people see, and a line about it. Every list of values elsewhere (the editor's
//! menus, the agents' docs, error messages) is rendered from these tables, so a new value is
//! added once. Icons are the editor's, not the document's.

/// The names of one value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name {
    /// The name in the document and in MCP ("color_burn").
    pub id: &'static str,
    /// The name people see ("Color burn").
    pub label: &'static str,
    /// One line about it, for agents; empty when the label says it all.
    pub about: &'static str,
}

/// An enum whose values have names. Implemented by [`named!`]; generic code (lists, tests)
/// goes through this trait, everything else calls the inherent methods the macro adds.
pub trait Named: 'static {
    /// Every value's names, in the order lists show them.
    const NAMES: &'static [Name];
    fn entry(&self) -> &'static Name;
}

/// The ids of a table, as error messages and docs list them: "a, b, c".
pub fn options(names: &[Name]) -> String {
    names.iter().map(|n| n.id).collect::<Vec<_>>().join(", ")
}

/// The ids of a table as a sentence lists them: "a, b or c".
pub fn choices(names: &[Name]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => last.id.to_string(),
        Some((last, rest)) => format!("{} or {}", options(rest), last.id),
    }
}

/// Gives an enum its names table, with `NAMES`, `entry()`, `id()`, `label()` and `about()`
/// (`Variant { .. }` patterns, so variants with data work too and a variant left out does not
/// compile). With `all` in front, the enum's values have no data, and it also gets `ALL` (the
/// values in the table's order) and `from_id`.
macro_rules! named {
    (all $ty:ident { $($v:ident => $id:literal, $label:literal, $about:literal;)+ }) => {
        $crate::names::named!($ty { $($v => $id, $label, $about;)+ });
        impl $ty {
            /// Every value, in the order lists show them.
            pub const ALL: &'static [$ty] = &[$($ty::$v),+];

            /// The value with this document name.
            pub fn from_id(id: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.id() == id)
            }
        }
    };
    ($ty:ident { $($v:ident => $id:literal, $label:literal, $about:literal;)+ }) => {
        impl $ty {
            /// Every value's names, in the order lists show them.
            pub const NAMES: &'static [$crate::names::Name] = &[$(
                $crate::names::Name { id: $id, label: $label, about: $about }
            ),+];

            pub fn entry(&self) -> &'static $crate::names::Name {
                match self {
                    $($ty::$v { .. } => &$crate::names::Name {
                        id: $id,
                        label: $label,
                        about: $about,
                    },)+
                }
            }

            /// The name in the document.
            pub fn id(&self) -> &'static str {
                self.entry().id
            }

            /// The name people see.
            pub fn label(&self) -> &'static str {
                self.entry().label
            }

            /// One line about it, for agents.
            pub fn about(&self) -> &'static str {
                self.entry().about
            }

            /// The document names, as error messages list them: "a, b, c".
            pub fn options() -> String {
                $crate::names::options(Self::NAMES)
            }

            /// The document names as a sentence lists them: "a, b or c".
            pub fn choices() -> String {
                $crate::names::choices(Self::NAMES)
            }
        }
        impl $crate::names::Named for $ty {
            const NAMES: &'static [$crate::names::Name] = $ty::NAMES;
            fn entry(&self) -> &'static $crate::names::Name {
                $ty::entry(self)
            }
        }
    };
}
pub(crate) use named;

/// Checks a table against serde both ways: each value is written as its id, and each id is
/// read back as that value. With the exhaustive match `named!` generates, this ties every
/// variant to exactly one serde name.
#[cfg(test)]
pub(crate) fn assert_serde<T>(all: &[T])
where
    T: Named + serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    assert_eq!(all.len(), T::NAMES.len(), "ALL and NAMES differ in length");
    for v in all {
        let id = v.entry().id;
        assert_eq!(
            serde_json::to_value(v).unwrap(),
            serde_json::json!(id),
            "{v:?} is written differently from its id"
        );
        let back: T = serde_json::from_value(serde_json::json!(id)).unwrap();
        assert_eq!(&back, v, "'{id}' reads back as another value");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caption_looks::CaptionPlace;
    use crate::captions::{CaptionStyle, EntranceKind};
    use crate::document::{
        AssetKind, BlendMode, Layer, MaskKind, TextAlign, TextCase, TextDecoration,
    };
    use crate::layer_ops::BeatStyle;
    use crate::motion::{MotionRecipe, MotionRole};
    use crate::particles::ParticleShape;
    use crate::shapes::{PaintKind, Shape, StrokeCap, WidthProfile};
    use serde_json::json;

    #[test]
    fn every_table_names_its_values_as_the_document_writes_them() {
        assert_serde(BlendMode::ALL);
        // The menu's groups hold every mode once, in the table's order.
        let grouped: Vec<BlendMode> = BlendMode::GROUPS
            .iter()
            .flat_map(|g| g.iter().copied())
            .collect();
        assert_eq!(grouped, BlendMode::ALL);
        assert_serde(MaskKind::ALL);
        assert_serde(AssetKind::ALL);
        assert_serde(TextDecoration::ALL);
        assert_serde(TextCase::ALL);
        assert_serde(TextAlign::ALL);
        assert_serde(StrokeCap::ALL);
        assert_serde(WidthProfile::ALL);
        assert_serde(ParticleShape::ALL);
        assert_serde(EntranceKind::ALL);
        assert_serde(CaptionStyle::ALL);
    }

    #[test]
    fn tables_without_serde_give_each_value_its_own_id() {
        fn distinct(names: &[Name]) {
            let mut ids: Vec<&str> = names.iter().map(|n| n.id).collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), names.len(), "{names:?}");
        }
        distinct(CaptionPlace::NAMES);
        distinct(BeatStyle::NAMES);
        distinct(MotionRole::NAMES);
        distinct(MotionRecipe::NAMES);
    }

    #[test]
    fn layer_shape_and_paint_kinds_are_named_by_their_tag() {
        let extra = |kind: &str| match kind {
            "shape" => json!({"shape": {"type": "rect", "size": [10, 10]}}),
            "text" => json!({"text": "Hi", "size": 40, "font": {"family": "Helvetica"}}),
            "image" | "video" | "audio" => json!({"asset": "a"}),
            "captions" | "particles" | "null" => json!({}),
            "precomp" => json!({"comp": "c"}),
            other => panic!("no sample for layer kind '{other}'"),
        };
        for name in crate::document::LayerKind::NAMES {
            let mut v = extra(name.id);
            v["id"] = json!("l");
            v["kind"] = json!(name.id);
            let layer: Layer = serde_json::from_value(v)
                .unwrap_or_else(|e| panic!("layer kind '{}': {e}", name.id));
            assert_eq!(layer.kind.id(), name.id);
            assert_eq!(serde_json::to_value(&layer).unwrap()["kind"], name.id);
        }
        for name in Shape::NAMES {
            let v = match name.id {
                "path" => json!({"type": "path", "points": []}),
                id => json!({"type": id, "size": [10, 10]}),
            };
            let shape: Shape = serde_json::from_value(v).unwrap();
            assert_eq!(shape.id(), name.id);
            assert_eq!(serde_json::to_value(&shape).unwrap()["type"], name.id);
        }
        for name in PaintKind::NAMES {
            let v = match name.id {
                "solid" => json!({"type": "solid", "color": "#ffffff"}),
                id => json!({"type": id, "stops": []}),
            };
            let paint: PaintKind = serde_json::from_value(v).unwrap();
            assert_eq!(paint.id(), name.id);
            assert_eq!(serde_json::to_value(&paint).unwrap()["type"], name.id);
        }
    }
}
