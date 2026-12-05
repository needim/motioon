//! The font of a text layer in the Inspector: the family (picked from the brand fonts, the
//! fonts in the project and the ones installed on this Mac, with a search), the weight and
//! italic.
//!
//! All three are the layer's `font` value, the same one an agent sets with
//! `set_layer_value` (`{"family": "Inter", "weight": 700}` or `{"brand": "heading"}`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, Entity, Pixels, SharedString, Subscription, Window, canvas, div,
    prelude::*, px,
};
use gpui_kit::component::input::{InputEvent, InputState};
use motioon_model::{AssetKind, FontSpec, Layer};
use serde_json::Value;

use crate::editor::Editor;
use crate::focus::{FocusItem as _, MenuTrap as _};
use crate::theme;

/// The font controls' state: the family list (open, its search, its scroll and the box it
/// opens from), the weight menu, and what is known about the families.
pub struct FontPicker {
    /// The family list of the selected text layer is open.
    pub open: bool,
    /// The weight / italic menu of the selected text layer is open.
    pub style_menu: bool,
    /// The family box, measured: the list is as wide as it (at least 240).
    button: Rc<Cell<Option<Bounds<Pixels>>>>,
    search: Entity<InputState>,
    list_scroll: gpui::ScrollHandle,
    /// Families installed on this Mac, by name, sorted, and in lower case (they need no
    /// download).
    names: Vec<String>,
    installed: HashSet<String>,
    /// Which weights each family in use has (by lower-case name), and how many font files
    /// the project had when that was looked up.
    weights: RefCell<(HashMap<String, Vec<u16>>, usize)>,
    _search: Subscription,
}

impl FontPicker {
    pub fn new(window: &mut Window, cx: &mut Context<Editor>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search fonts"));
        // A stop of its menu's trap: reached with Tab, its text is selected.
        crate::focus::select_when_tabbed(&search, cx);
        // Enter in the search: the first family listed (Esc: `font_picker_popup`).
        let subscription = cx.subscribe(
            &search,
            |this: &mut Editor, input, event: &InputEvent, cx| {
                let query = input.read(cx).value().to_string();
                if crate::kit_field::submits(event, &query) {
                    this.pick_first_font(&query);
                    cx.notify();
                }
            },
        );
        // Families whose name starts with a dot are the system's own, not for documents.
        let mut names: Vec<String> = cx
            .text_system()
            .all_font_names()
            .into_iter()
            .filter(|name| !name.starts_with('.'))
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        names.dedup();
        Self {
            open: false,
            style_menu: false,
            button: Rc::new(Cell::new(None)),
            search,
            list_scroll: gpui::ScrollHandle::new(),
            installed: names.iter().map(|name| name.to_lowercase()).collect(),
            names,
            weights: Default::default(),
            _search: subscription,
        }
    }

    /// Whether the search box has the focus while the list is closed.
    pub fn focus_hidden(&self, window: &Window, cx: &gpui::App) -> bool {
        !self.open && crate::kit_field::focused(&self.search, window, cx)
    }

    /// Whether a family is installed on this Mac (it needs no download).
    pub fn is_installed(&self, family: &str) -> bool {
        self.installed.contains(&family.to_lowercase())
    }
}

/// Rows shown at once: enough to scan, and each is drawn in its own typeface.
const SHOWN: usize = 60;

/// The weights by name, as type designers call them.
const WEIGHTS: [(f32, &str); 9] = [
    (100., "Thin"),
    (200., "Extra Light"),
    (300., "Light"),
    (400., "Regular"),
    (500., "Medium"),
    (600., "Semibold"),
    (700., "Bold"),
    (800., "Extra Bold"),
    (900., "Black"),
];

/// "Bold", "Bold Italic", or the number for a weight between the named ones.
pub(crate) fn style_name(weight: f32, italic: bool) -> String {
    let name = WEIGHTS
        .iter()
        .find(|(w, _)| (*w - weight).abs() < 1.0)
        .map_or_else(|| format!("{weight:.0}"), |(_, name)| name.to_string());
    match (italic, name.as_str()) {
        (true, "Regular") => "Italic".to_string(),
        (true, _) => format!("{name} Italic"),
        (false, _) => name,
    }
}

impl Editor {
    /// Families to choose from that contain `query`: (group, name), the project's own first.
    pub(crate) fn font_choices(&self, query: &str) -> Vec<(&'static str, String)> {
        let q = query.trim().to_lowercase();
        let hit = |name: &str| q.is_empty() || name.to_lowercase().contains(&q);
        let mut out: Vec<(&'static str, String)> = Vec::new();
        for f in &self.base.effective_brand(&self.inherited).fonts {
            if hit(&f.id) || hit(&f.family) {
                out.push(("Brand", f.id.clone()));
            }
        }
        for a in &self.base.assets {
            if a.kind == AssetKind::Font
                && hit(&a.name)
                && !out.iter().any(|(g, n)| *g == "Project" && n == &a.name)
            {
                out.push(("Project", a.name.clone()));
            }
        }
        let project: Vec<String> = out
            .iter()
            .filter(|(g, _)| *g == "Project")
            .map(|(_, n)| n.to_lowercase())
            .collect();
        for name in &self.fonts.names {
            if hit(name) && !project.contains(&name.to_lowercase()) {
                out.push(("On this Mac", name.clone()));
            }
        }
        out
    }

    /// Enter in the search: takes the first family listed for the selected text layer.
    pub(crate) fn pick_first_font(&mut self, query: &str) {
        let Some((kind, name)) = self.font_choices(query).into_iter().next() else {
            return;
        };
        let font = self.selection.as_ref().and_then(|id| {
            let (comp, i) = self.project.find_layer(id)?;
            match &comp.layers[i].kind {
                motioon_model::LayerKind::Text(t) => Some(t.font.clone()),
                motioon_model::LayerKind::Captions(c) => Some(c.font.clone()),
                _ => None,
            }
        });
        if let Some(font) = font {
            self.set_text_font(&font, |f| {
                if kind == "Brand" {
                    f.brand = Some(name);
                } else {
                    f.brand = None;
                    f.family = name;
                }
            });
        }
        self.fonts.open = false;
    }

    /// Sets the selected text or captions layer's font; `change` edits its current value.
    fn set_text_font(&mut self, font: &FontSpec, change: impl FnOnce(&mut FontSpec)) {
        let mut font = font.clone();
        change(&mut font);
        // Written as the model writes it: a role alone, or with the layer's own weight.
        let value = serde_json::to_value(&font).unwrap_or(Value::Null);
        self.set_layer_field("Font", "font", value);
    }

    /// The font of a text layer as the document has it (a brand role is still a role;
    /// what the Inspector is given has it resolved to a family).
    pub(crate) fn document_font(&self, layer: &Layer, resolved: &FontSpec) -> FontSpec {
        self.raw_value(&layer.id, "font")
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_else(|| resolved.clone())
    }

    /// Looks up which weights the fonts in use have (the selected text's family and the
    /// brand fonts), once per family; the style menu offers only those. Called before a
    /// frame: the lookup needs the compositor.
    pub(crate) fn note_font_weights(&mut self) {
        let fonts = self
            .base
            .assets
            .iter()
            .filter(|a| a.kind == AssetKind::Font)
            .count();
        // A font file was added or removed: what was known may be out of date.
        if self.fonts.weights.borrow().1 != fonts {
            *self.fonts.weights.borrow_mut() = (Default::default(), fonts);
        }
        let selected = self.selection.as_ref().and_then(|id| {
            let (comp, i) = self.project.find_layer(id)?;
            match &comp.layers[i].kind {
                motioon_model::LayerKind::Text(t) => Some(t.font.family.clone()),
                motioon_model::LayerKind::Captions(c) => Some(c.font.family.clone()),
                _ => None,
            }
        });
        let families: Vec<String> = selected
            .into_iter()
            .chain(
                self.base
                    .effective_brand(&self.inherited)
                    .fonts
                    .iter()
                    .map(|f| f.family.clone()),
            )
            .filter(|f| {
                !self
                    .fonts
                    .weights
                    .borrow()
                    .0
                    .contains_key(&f.to_lowercase())
            })
            .collect();
        for family in families {
            let weights = self.compositor.font_weights(&self.project, &family);
            self.fonts
                .weights
                .borrow_mut()
                .0
                .insert(family.to_lowercase(), weights);
        }
    }

    /// The weights to offer for a family: the ones it has, or all of them when that is
    /// not known.
    fn offered_weights(&self, family: &str) -> Vec<(f32, &'static str)> {
        let known = self
            .fonts
            .weights
            .borrow()
            .0
            .get(&family.to_lowercase())
            .cloned()
            .unwrap_or_default();
        WEIGHTS
            .iter()
            .filter(|(w, _)| known.is_empty() || known.contains(&(*w as u16)))
            .copied()
            .collect()
    }

    /// The family box of a text layer, with its list while that is open.
    pub(crate) fn font_family_row(
        &self,
        layer: &Layer,
        font: &FontSpec,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.fonts.open;
        if !open {
            // Opened again, the list starts at its top.
            self.fonts
                .list_scroll
                .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        }
        let cell = self.fonts.button.clone();
        // In the editor's own typeface, like every other box: a family's metrics (how high
        // its letters sit, how tall they are) would put the name out of line with the icon.
        // The list shows each family in itself.
        let label = match &font.brand {
            Some(role) => {
                let family = self
                    .base
                    .effective_brand(&self.inherited)
                    .fonts
                    .iter()
                    .find(|f| &f.id == role)
                    .map(|f| f.family.clone())
                    .unwrap_or_default();
                format!("{role} · {family}")
            }
            None => font.family.clone(),
        };
        let trigger = crate::shape_ui::dropdown(
            SharedString::from(format!("font-family-{}", layer.id)),
            theme::icon("type", 13.)
                .text_color(theme::muted())
                .into_any_element(),
            label,
        )
        .relative()
        .when(open, |d| d.bg(theme::hover()))
        .child(crate::debug_control::target("font-family"))
        .child(
            canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {})
                .absolute()
                .size_full(),
        );
        let menu = open.then(|| self.font_picker_popup(font, cx));
        let editor = cx.entity().downgrade();
        // Opened, the focus goes to the search above the list.
        let search = gpui::Focusable::focus_handle(self.fonts.search.read(cx), cx);
        crate::popover::popover_in(
            "font-picker-popover",
            open,
            menu,
            trigger.into_any_element(),
            move |open, window, cx| {
                let _ = editor.update(cx, |this, cx| {
                    this.commit_inline(cx);
                    this.fonts.open = open;
                    if open {
                        this.fonts
                            .search
                            .update(cx, |i, cx| i.set_value("", window, cx));
                    }
                    cx.notify();
                });
            },
        )
        .track_focus(&search)
        .offset(px(4.))
        .w_full()
        .into_any_element()
    }

    /// The style box of a text layer (half a row): the weight by name, and italic. Only the
    /// weights the family has are offered. A brand font brings its weight and italic; the
    /// layer may still take another weight of the same family.
    pub(crate) fn font_style_box(&self, font: &FontSpec, cx: &mut Context<Self>) -> AnyElement {
        // What the role stands for, when the font is a brand font.
        let brand = font.brand.as_ref().and_then(|role| {
            self.base
                .effective_brand(&self.inherited)
                .fonts
                .into_iter()
                .find(|f| &f.id == role)
        });
        let (family, weight, italic) = match &brand {
            Some(b) if !font.own_weight => (b.family.clone(), b.weight, b.italic),
            Some(b) => (b.family.clone(), font.weight, b.italic),
            None => (font.family.clone(), font.weight, font.italic),
        };
        let open = self.fonts.style_menu;
        let trigger = crate::shape_ui::dropdown(
            "font-style",
            div().into_any_element(),
            style_name(weight, italic),
        )
        .relative()
        .when(open, |d| d.bg(theme::hover()))
        .child(crate::debug_control::target("font-style"));
        let set_open = |this: &mut Editor, open: bool, cx: &mut Context<Editor>| {
            this.commit_inline(cx);
            this.fonts.style_menu = open;
        };
        if !open {
            return self
                .popup_menu("font-style-menu", trigger, None, 220., set_open, cx)
                .w_full()
                .into_any_element();
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(b) = &brand {
            // Back to what the role says.
            let current = font.clone();
            rows.push(
                Editor::menu_row(
                    "font-weight-brand".into(),
                    div().into_any_element(),
                    format!("As {} ({})", b.id, style_name(b.weight, false)),
                    "",
                    !font.own_weight,
                )
                .relative()
                .child(crate::debug_control::target("font-weight:brand"))
                .focus_item(&self.focus_items, "font-weight-brand", cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_text_font(&current, |f| f.own_weight = false);
                    this.fonts.style_menu = false;
                    cx.notify();
                }))
                .into_any_element(),
            );
            rows.push(
                div()
                    .h(px(1.))
                    .my(px(4.))
                    .bg(theme::border())
                    .into_any_element(),
            );
        }
        let is_brand = brand.is_some();
        let own = !is_brand || font.own_weight;
        rows.extend(self.offered_weights(&family).into_iter().map(|(w, name)| {
            let current = font.clone();
            Editor::menu_row(
                SharedString::from(format!("font-weight-{w:.0}")),
                div().into_any_element(),
                name.to_string(),
                crate::ui::intern(&format!("{w:.0}")),
                own && (weight - w).abs() < 1.0,
            )
            .relative()
            .child(crate::debug_control::target(format!("font-weight:{w:.0}")))
            .font_weight(gpui::FontWeight(w))
            .focus_item(&self.focus_items, format!("font-weight-{w:.0}"), cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_text_font(&current, |f| {
                    f.weight = w;
                    f.own_weight = f.brand.is_some();
                });
                this.fonts.style_menu = false;
                cx.notify();
            }))
            .into_any_element()
        }));
        // Italic comes with a brand font; only a family of its own switches it here.
        if is_brand {
            return self
                .popup_menu("font-style-menu", trigger, Some(rows), 220., set_open, cx)
                .w_full()
                .into_any_element();
        }
        let current = font.clone();
        rows.push(
            div()
                .h(px(1.))
                .my(px(4.))
                .bg(theme::border())
                .into_any_element(),
        );
        rows.push(
            Editor::menu_row(
                "font-italic".into(),
                div().into_any_element(),
                "Italic".to_string(),
                "",
                italic,
            )
            .relative()
            .child(crate::debug_control::target("font-italic"))
            .focus_item(&self.focus_items, "font-italic", cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_text_font(&current, |f| f.italic = !italic);
                this.fonts.style_menu = false;
                cx.notify();
            }))
            .into_any_element(),
        );
        self.popup_menu("font-style-menu", trigger, Some(rows), 200., set_open, cx)
            .w_full()
            .into_any_element()
    }

    /// The list under the family box: a search, then the families in groups.
    fn font_picker_popup(&self, font: &FontSpec, cx: &mut Context<Self>) -> AnyElement {
        let query = self.fonts.search.read(cx).value().to_string();
        let choices = self.font_choices(&query);
        let more = choices.len().saturating_sub(SHOWN);
        let mut list: Vec<AnyElement> = Vec::new();
        let mut group = "";
        for (kind, name) in choices.into_iter().take(SHOWN) {
            if kind != group {
                group = kind;
                list.push(
                    div()
                        .px(px(10.))
                        .pt(px(8.))
                        .pb(px(4.))
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child(kind)
                        .into_any_element(),
                );
            }
            let brand = kind == "Brand";
            // A brand role is shown with the family it stands for, in that family.
            let family = if brand {
                self.base
                    .effective_brand(&self.inherited)
                    .fonts
                    .iter()
                    .find(|f| f.id == name)
                    .map(|f| f.family.clone())
                    .unwrap_or_default()
            } else {
                name.clone()
            };
            let selected = match &font.brand {
                Some(role) => brand && role == &name,
                None => !brand && font.family.eq_ignore_ascii_case(&name),
            };
            let (pick, current) = (name.clone(), font.clone());
            list.push(
                div()
                    .id(SharedString::from(format!("font-item-{kind}-{name}")))
                    .relative()
                    .child(crate::debug_control::target(format!("font-item:{name}")))
                    .focus_item(&self.focus_items, format!("font-item-{kind}-{name}"), cx)
                    .h(px(30.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(theme::RADIUS))
                    .text_size(px(13.))
                    .text_color(theme::fg())
                    .map(|d| theme::menu_row_fill(d, selected))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .h(px(20.))
                            .line_height(px(20.))
                            .font_family(SharedString::from(family.clone()))
                            .child(name),
                    )
                    .when(brand, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(11.5))
                                .text_color(theme::faint())
                                .child(family),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let pick = pick.clone();
                        this.set_text_font(&current, |f| {
                            if brand {
                                f.brand = Some(pick);
                            } else {
                                f.brand = None;
                                f.family = pick;
                            }
                        });
                        this.fonts.open = false;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if list.is_empty() {
            list.push(note("No font with that name.".into()));
        } else if more > 0 {
            list.push(note(format!("{more} more: type to narrow the list.")));
        }
        let width = self
            .fonts
            .button
            .get()
            .map_or(280., |b| f32::from(b.size.width).max(240.));
        div()
            .id("font-picker")
            .menu_trap(
                "font-picker",
                &self.focus_items.container("font-picker", cx),
            )
            .w(px(width))
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .child(
                div()
                    .h(px(40.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(theme::border())
                    .text_size(px(12.5))
                    .child(theme::icon("search", 13.).text_color(theme::muted()))
                    // Esc in the search closes the list (gpui-kit's field passes it on); Tab goes
                    // on to the list's rows.
                    .on_action(cx.listener(
                        |this, _: &gpui_kit::component::input::Escape, _, cx| {
                            this.fonts.open = false;
                            this.pending_focus = Some(crate::editor::PendingFocus::Editor);
                            cx.notify();
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .relative()
                            .child(crate::debug_control::target("font-search"))
                            .child(crate::kit_field::input(&self.fonts.search, 13.)),
                    ),
            )
            .child(
                div()
                    .id("font-picker-list")
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .track_scroll(&self.fonts.list_scroll)
                    .p(px(4.))
                    .child(theme::menu_rows(list))
                    .child(crate::smooth_scroll::scrollbar(
                        "font-list-scrollbar",
                        &self.fonts.list_scroll,
                    )),
            )
            .into_any_element()
    }
}

fn note(text: String) -> AnyElement {
    div()
        .px(px(10.))
        .py(px(10.))
        .text_size(px(11.5))
        .text_color(theme::faint())
        .child(text)
        .into_any_element()
}
