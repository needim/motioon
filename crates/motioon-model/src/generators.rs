//! The parameters and executable source of generators shipped in the Library.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Generator;

/// A generator shipped in the Library. Its scene is drawn by `SOURCE` (scenes.js), which
/// branches on the id.
pub struct Recipe {
    pub id: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    /// A UI demo (a longer scene with `states` and `loop`) rather than an explanatory animation.
    pub demo: bool,
    /// The `items` a new one starts with.
    items: fn() -> Value,
}

fn no_items() -> Value {
    json!([])
}

pub const RECIPES: &[Recipe] = &[
    Recipe {
        id: "process-flow",
        title: "Process flow",
        about: "Reveal the steps of a process in order.",
        demo: false,
        items: || json!(["Prepare", "Build", "Review"]),
    },
    Recipe {
        id: "before-after",
        title: "Before and after",
        about: "Compare two states side by side.",
        demo: false,
        items: no_items,
    },
    Recipe {
        id: "animated-chart",
        title: "Animated chart",
        about: "Draw a bar chart from supplied values: items are numbers, or {\"label\": \"Jan\", \"value\": 40} for a label under each bar.",
        demo: false,
        items: || json!([40, 62, 54, 78]),
    },
    Recipe {
        id: "line-illustration",
        title: "Line illustration",
        about: "Draw an animated path by length.",
        demo: false,
        items: no_items,
    },
    Recipe {
        id: "exploded-diagram",
        title: "Exploded diagram",
        about: "Separate three parts of an isometric stack.",
        demo: false,
        items: no_items,
    },
    Recipe {
        id: "button-result",
        title: "Button to result",
        about: "Show a button, loading state and result.",
        demo: true,
        items: no_items,
    },
    Recipe {
        id: "card-navigation",
        title: "Card navigation",
        about: "Move a pointer through a sequence of cards.",
        demo: true,
        items: no_items,
    },
    Recipe {
        id: "card-detail",
        title: "Card and detail",
        about: "Open a card into a detail view and return.",
        demo: true,
        items: no_items,
    },
];

impl Recipe {
    pub fn find(id: &str) -> Option<&'static Recipe> {
        RECIPES.iter().find(|r| r.id == id)
    }
}

pub const SOURCE: &str = include_str!("../../../resources/library/generators/scenes.js");

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Parameter {
    pub id: String,
    pub label: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

pub fn builtin(recipe: &str) -> Option<Generator> {
    let r = Recipe::find(recipe)?;
    let (title, demo) = (r.title, r.demo);
    let fields = [
        ("id", "Layer ID prefix", "text", None, None, None),
        ("title", "Heading", "text", None, None, None),
        ("color", "Accent", "color", None, None, None),
        (
            "duration",
            "Duration",
            "number",
            Some(2.0),
            Some(90.0),
            Some("s"),
        ),
        ("start", "Start", "number", Some(0.0), None, Some("s")),
        ("items", "Items", "array", None, None, None),
        ("states", "States", "array", None, None, None),
        ("loop", "Loop", "boolean", None, None, None),
    ];
    let mut result = Generator {
        id: recipe.into(),
        code: format!("const recipe = {};\n{SOURCE}", json!(recipe)),
        params: json!({
            "id": recipe, "title": title, "color": "#58a6ff", "duration": if demo { 12 } else { 6 },
            "start": 0, "items": (r.items)(),
            "states": [], "loop": false,
        }),
        seed: 1,
        layers: Vec::new(),
        parameters: fields
            .into_iter()
            .filter(|(id, ..)| demo || !matches!(*id, "states" | "loop"))
            .map(|(id, label, kind, min, max, unit)| Parameter {
                id: id.into(),
                label: label.into(),
                kind: kind.into(),
                min,
                max,
                unit: unit.map(str::to_string),
                choices: Vec::new(),
            })
            .collect(),
        origin: Some(format!("{recipe}@1")),
    };
    if !demo && let Some(params) = result.params.as_object_mut() {
        params.remove("states");
        params.remove("loop");
    }
    Some(result)
}

pub fn is_demo(recipe: &str) -> bool {
    Recipe::find(recipe).is_some_and(|r| r.demo)
}

pub fn merge(generator: &mut Generator, params: Option<Value>) -> Result<(), String> {
    let Some(mut params) = params else {
        return Ok(());
    };
    if let Some(text) = params.as_str()
        && let Ok(object @ Value::Object(_)) = serde_json::from_str::<Value>(text)
    {
        params = object;
    }
    if generator.parameters.is_empty() {
        generator.params = params;
        return Ok(());
    }
    let params = params.as_object().ok_or("params must be an object")?;
    let stored = generator
        .params
        .as_object_mut()
        .ok_or("generator defaults must be an object")?;
    for (id, raw) in params {
        let field = generator
            .parameters
            .iter()
            .find(|f| &f.id == id)
            .ok_or_else(|| format!("unknown parameter '{id}'; see get_generator"))?;
        let decoded = raw.as_str().and_then(|text| match field.kind.as_str() {
            "array" => serde_json::from_str::<Value>(text).ok(),
            "number" if field.unit.as_deref() == Some("s") => text
                .parse::<crate::Time>()
                .ok()
                .map(|time| json!(time.as_secs_f64())),
            "number" => text
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| json!(v)),
            "boolean" => text.parse::<bool>().ok().map(|v| json!(v)),
            _ => None,
        });
        let value = decoded.as_ref().unwrap_or(raw);
        let valid = match field.kind.as_str() {
            "number" => value.as_f64().is_some_and(|v| {
                v.is_finite()
                    && field.min.is_none_or(|min| v >= min)
                    && field.max.is_none_or(|max| v <= max)
            }),
            "boolean" => value.is_boolean(),
            "array" => value.is_array(),
            "color" => {
                value.as_str().is_some_and(crate::VarRef::is_brand)
                    || serde_json::from_value::<crate::Color>(value.clone()).is_ok()
            }
            _ => value.is_string(),
        } && (field.choices.is_empty()
            || value
                .as_str()
                .is_some_and(|s| field.choices.iter().any(|c| c == s)));
        if !valid {
            return Err(format!(
                "invalid '{}': {value}; expected {} in the declared range or choices",
                field.label, field.kind
            ));
        }
        stored.insert(id.clone(), value.clone());
    }
    Ok(())
}
