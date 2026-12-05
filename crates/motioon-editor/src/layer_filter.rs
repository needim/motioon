//! The timeline's Layers filter: a box in the Layers header that leaves only the layers whose
//! id, name, words or kind match, as `list_layers` does for an agent. It changes what the
//! timeline shows, never the document.

use gpui::{Context, Entity, IntoElement, Styled as _, Window, div, prelude::*, px};
use gpui_kit::component::input::InputState;
use motioon_model::{Layer, LayerKind};

use crate::editor::Editor;
use crate::focus::KitNoTabs as _;
use crate::theme;

pub struct LayerFilter {
    pub input: Entity<InputState>,
    /// The words typed, lower case (empty: every layer shows).
    query: String,
    _changed: gpui::Subscription,
}

impl LayerFilter {
    pub fn new(window: &mut Window, cx: &mut Context<Editor>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        // The rows follow what is typed.
        let changed = cx.observe(&input, |editor, input, cx| {
            editor.layer_filter.query = input.read(cx).value().trim().to_lowercase();
            cx.notify();
        });
        Self {
            input,
            query: String::new(),
            _changed: changed,
        }
    }

    /// Whether words are typed.
    pub fn active(&self) -> bool {
        !self.query.is_empty()
    }

    /// Whether the timeline shows `layer`: always without words; with them, a layer whose id,
    /// name or words contain them, or whose kind they name ("text", "video").
    pub fn shows(&self, layer: &Layer) -> bool {
        matches(&self.query, layer)
    }

    /// The box, small, for the Layers header.
    pub fn field(&self) -> impl IntoElement {
        div()
            .relative()
            .child(crate::debug_control::target("layer-filter"))
            .w(px(96.))
            .h(px(20.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .child(theme::icon("search", 11.).text_color(theme::faint()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .kit_no_tabs()
                    .child(crate::kit_field::input(&self.input, 11.5)),
            )
    }
}

fn matches(query: &str, layer: &Layer) -> bool {
    if query.is_empty() {
        return true;
    }
    let words = match &layer.kind {
        LayerKind::Text(t) => t.text.to_lowercase(),
        LayerKind::Captions(c) => c.transcript().to_lowercase(),
        _ => String::new(),
    };
    layer.kind.id() == query
        || layer.id.0.to_lowercase().contains(query)
        || layer.name.to_lowercase().contains(query)
        || words.contains(query)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(json: serde_json::Value) -> Layer {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_layer_matches_by_its_id_name_words_or_kind() {
        let title = layer(serde_json::json!({
            "id": "t38", "name": "Title 38", "kind": "text", "text": "Step 38: fold the box", "size": 60
        }));
        let card = layer(serde_json::json!({
            "id": "s38", "name": "Card 38", "kind": "shape", "shape": {"type": "rect", "size": [10, 10]}
        }));
        assert!(matches("", &title) && matches("", &card));
        assert!(matches("fold", &title) && !matches("fold", &card));
        assert!(matches("card", &card) && !matches("card", &title));
        assert!(matches("text", &title) && !matches("text", &card));
        assert!(matches("t38", &title));
    }
}
