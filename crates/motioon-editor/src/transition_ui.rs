//! A layer's transitions in the inspector: one Transitions section beside its timing, "In"
//! and "Out" each a kind from a menu (or none) and, once set, its length.
//! It edits `transition_in` / `transition_out` on the layer, as an agent does.

use gpui::{AnyElement, Context, SharedString, prelude::*, px};
use motioon_model::{Layer, Transition, TransitionKind};
use serde_json::{Value, json};

use crate::editor::Editor;
use crate::focus::FocusItem as _;
use crate::shape_ui::{ShapeMenu, dropdown};
use crate::theme;
use motioon_model::LockExt as _;

/// The lengths offered, in seconds.
const LENGTHS: [(&str, &str); 4] = [
    ("0.3", "0.3 s"),
    ("0.5", "0.5 s"),
    ("0.8", "0.8 s"),
    ("1", "1 s"),
];

/// The icon of a kind, from the editor's own set (the text animations' and the effects').
fn kind_icon(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::Fade => "ta-fade-out",
        TransitionKind::SlideLeft
        | TransitionKind::SlideRight
        | TransitionKind::SlideUp
        | TransitionKind::SlideDown => "ta-slide",
        TransitionKind::ZoomIn => "zoom-in",
        TransitionKind::ZoomOut => "zoom-out",
        TransitionKind::Blur => "fx-blur",
        TransitionKind::WipeLeft
        | TransitionKind::WipeRight
        | TransitionKind::WipeUp
        | TransitionKind::WipeDown => "arrow-right-left",
    }
}

impl Editor {
    /// The Transitions section: how the layer comes in and how it goes, each a kind (or
    /// none) and, once set, its length.
    pub(crate) fn transition_rows(&self, layer: &Layer, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !layer.is_drawn() || layer.mask.is_some() {
            return Vec::new();
        }
        // In and Out side by side, labelled as the inspector's other pairs; a set one's
        // length below them.
        let mut rows = vec![
            crate::ui::section("Transitions"),
            crate::ui::sub_labels("In", "Out"),
            gpui::div()
                .w_full()
                .flex()
                .gap(px(8.))
                .child(
                    gpui::div()
                        .flex_1()
                        .min_w_0()
                        .child(self.transition_kind_dropdown(
                            layer.transition_in.as_ref().map(|t| t.kind),
                            true,
                            cx,
                        )),
                )
                .child(
                    gpui::div()
                        .flex_1()
                        .min_w_0()
                        .child(self.transition_kind_dropdown(
                            layer.transition_out.as_ref().map(|t| t.kind),
                            false,
                            cx,
                        )),
                )
                .into_any_element(),
        ];
        rows.extend(self.transition_length_rows(layer, true, cx));
        rows.extend(self.transition_length_rows(layer, false, cx));
        rows
    }

    /// A set transition's length, under the menus.
    fn transition_length_rows(
        &self,
        layer: &Layer,
        incoming: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (label, field) = if incoming {
            ("In length", "transition_in")
        } else {
            ("Out length", "transition_out")
        };
        let current: Option<&Transition> = if incoming {
            layer.transition_in.as_ref()
        } else {
            layer.transition_out.as_ref()
        };
        let mut rows = vec![crate::ui::sub_label(label)];
        let Some(tr) = current else {
            return Vec::new();
        };
        let secs = tr.duration.as_secs_f64();
        let nearest = LENGTHS
            .iter()
            .min_by(|a, b| {
                let d = |o: &&(&str, &str)| (o.0.parse::<f64>().unwrap_or(0.0) - secs).abs();
                d(a).total_cmp(&d(b))
            })
            .map_or("", |o| o.0);
        rows.push(crate::shape_ui::segments(
            if incoming {
                "transition-in-length"
            } else {
                "transition-out-length"
            },
            &LENGTHS,
            nearest,
            move |this, value| {
                let secs: f64 = value.parse().unwrap_or(0.5);
                this.set_selected_layers_field(
                    "Transition length",
                    &format!("{field}.duration"),
                    Value::from(secs),
                    None,
                );
            },
            cx,
        ));
        rows
    }

    /// The kind of one transition, from a menu of every kind.
    fn transition_kind_dropdown(
        &self,
        current: Option<TransitionKind>,
        incoming: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let menu = ShapeMenu::Transition(incoming);
        let open = self.shape.menu.as_ref() == Some(&menu);
        let side = if incoming { "in" } else { "out" };
        let trigger = dropdown(
            format!("transition-{side}-kind"),
            theme::icon(current.map_or("minus", kind_icon), 14.)
                .text_color(theme::muted())
                .into_any_element(),
            current.map_or("None", |k| k.label()),
        )
        .relative()
        .child(self.menu_anchor(&menu));
        let field = if incoming {
            "transition_in"
        } else {
            "transition_out"
        };
        let rows = open.then(|| {
            // "None" first, then every kind; a kind chosen where there was none comes in at
            // the default length.
            std::iter::once(None)
                .chain(TransitionKind::ALL.iter().copied().map(Some))
                .map(|kind| {
                    let id = kind.map_or("none", |k| k.id());
                    let row = Editor::menu_row(
                        SharedString::from(format!("transition-{side}-{id}")),
                        theme::icon(kind.map_or("minus", kind_icon), 14.)
                            .text_color(theme::muted())
                            .into_any_element(),
                        kind.map_or("None", |k| k.label()).to_string(),
                        "",
                        kind == current,
                    );
                    let row = match kind {
                        Some(k) => row.tooltip(theme::tooltip(k.about())),
                        None => row,
                    };
                    row.focus_item(&self.focus_items, format!("transition-{side}-{id}"), cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.shape.menu = None;
                            let (path, value) = match (kind, current) {
                                (None, _) => (field.to_string(), Value::Null),
                                (Some(k), Some(_)) => (format!("{field}.kind"), json!(k.id())),
                                (Some(k), None) => (field.to_string(), json!(k.id())),
                            };
                            let label = kind.map_or("No transition", |k| k.label());
                            this.set_selected_layers_field(
                                &format!("Transition: {label}"),
                                &path,
                                value,
                                None,
                            );
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect::<Vec<_>>()
        });
        let width = self.menu_width(&format!("menu:{menu:?}"));
        self.popup_menu_sized(
            SharedString::from(format!("transition-{side}-menu")),
            trigger,
            rows,
            gpui::size(width, px(340.)),
            Editor::set_shape_menu(menu),
            cx,
        )
        .into_any_element()
    }

    /// The kind a transition at a cut takes: the design system's words, else a fade.
    pub(crate) fn cut_transition_kind(&self) -> TransitionKind {
        let words = {
            let s = self.session.locked();
            s.workspace()
                .map(|w| w.workspace().motion.transition.clone())
                .unwrap_or_default()
        };
        TransitionKind::from_words(&words).unwrap_or(TransitionKind::Fade)
    }

    /// What a transition at the cut at `at` of the open composition would change (the same
    /// path as the agent's `transition` op), or why there is none.
    pub(crate) fn cut_edit(
        &self,
        at: motioon_model::Time,
        kind: TransitionKind,
    ) -> Result<motioon_model::transition::CutEdit, String> {
        motioon_model::transition::at_cut(
            &self.base,
            &motioon_model::transition::Cut {
                comp: self.comp_id(),
                at,
                kind,
                duration: motioon_model::transition::default_duration(),
                ease: None,
                outgoing: None,
                incoming: None,
            },
        )
    }

    /// Puts a transition at the cut at `at`: one undo step, what it did said in a toast.
    pub(crate) fn transition_at_cut(&mut self, at: motioon_model::Time) {
        let kind = self.cut_transition_kind();
        match self.cut_edit(at, kind) {
            Ok(edit) => {
                if self.run("Transition", edit.commands) {
                    self.notify_done(format!("Transition: {}", edit.said));
                }
            }
            Err(e) => self.notify_error(format!("No transition here: {e}")),
        }
    }
}
