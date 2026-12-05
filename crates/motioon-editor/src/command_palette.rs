//! Command palette (⌘K): gpui-kit's Command over the window, running any command: every
//! menu bar command (from the command table, commands.rs, with its shortcut), selecting a layer,
//! adding elements, effects and text animations, switching left panel tabs and formats.
//!
//! Also holds the state of the other window overlays: the Keyboard Shortcuts sheet
//! (shortcuts.rs), the undo history popover (history_ui.rs) and the first-run tips (tips_ui.rs).

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, Keystroke, MouseButton, SharedString, Window,
    div, prelude::*, px,
};
use gpui_kit::base::actions::{Cancel, SelectDown, SelectUp};
use gpui_kit::component::IndexPath;
use gpui_kit::component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_kit::component::input::{IndentInline, InputState, OutdentInline};
use motioon_model::naming::fold;
use motioon_model::{FormatId, LayerId, LayerKind};

use crate::commands::Command as EditorCommand;
use crate::editor::{Editor, LeftTab};
use crate::elements_ui::Tool;
use crate::theme;

/// Rows visible at once (the list scrolls beyond that).
const VISIBLE_ROWS: f32 = 12.;
const ROW_H: f32 = 32.;

/// A modal overlay over the whole window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Overlay {
    Palette,
    Shortcuts,
}

/// State of the window overlays (palette, shortcuts sheet, undo history, tips).
pub struct Overlays {
    pub open: Option<Overlay>,
    /// The open palette's query, highlight and scrolling (made when it opens).
    palette: Option<Entity<CommandState>>,
    /// What each row of the open palette runs, by group and row, as last given to it.
    palette_runs: Vec<Vec<(Run, String)>>,
    /// The titles of the rows run last, newest first: the empty palette starts with them.
    palette_recent: Vec<String>,
    pub sheet_input: Entity<InputState>,
    /// Whether the undo history popover is open.
    pub history_open: bool,
    /// First-run tips: the step shown, `None` when hidden.
    pub tip: Option<usize>,
    /// Where the shortcuts sheet's list is scrolled, for its scroll bar.
    pub sheet_scroll: gpui::ScrollHandle,
}

impl Overlays {
    pub fn new(window: &mut Window, cx: &mut Context<Editor>) -> Self {
        Self {
            open: None,
            palette: None,
            palette_runs: Vec::new(),
            palette_recent: Vec::new(),
            sheet_input: cx.new(|cx| InputState::new(window, cx).placeholder("Search shortcuts")),
            history_open: false,
            sheet_scroll: gpui::ScrollHandle::new(),
            tip: crate::tips_ui::first_run().then_some(0),
        }
    }
}

// ---- Matching ----

/// How well `query` matches `text` (higher is better); `None` if some query word doesn't match.
/// Each query word must be a word prefix (best), a substring, the initials of consecutive words
/// ("ae" → "Add effect") or, at worst (3+ letters), a subsequence of the text.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let q = fold(query);
    let t = fold(text);
    let words: Vec<&str> = t
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let mut total = 0;
    for tok in q.split_whitespace() {
        let prefix = words
            .iter()
            .enumerate()
            .filter(|(_, w)| w.starts_with(tok))
            .map(|(i, w)| 100 - (i as i32).min(20) * 2 + if *w == tok { 10 } else { 0 })
            .max();
        let best = prefix
            .or_else(|| t.contains(tok).then_some(40))
            .or_else(|| initials(tok, &words).then_some(35))
            .or_else(|| (tok.chars().count() >= 3 && subsequence(tok, &t)).then_some(10))?;
        total += best;
    }
    if t.starts_with(q.trim()) {
        total += 50;
    }
    Some(total)
}

/// A match through hidden tags: each query word must start a word of the title or the tags (no
/// loose initials / subsequences, which long tag lists would match by accident).
fn tag_score(query: &str, title: &str, tags: &str) -> Option<i32> {
    let text = fold(&format!("{title} {tags}"));
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let mut total = 0;
    for tok in fold(query).split_whitespace() {
        let exact = words.contains(&tok);
        if !exact && !words.iter().any(|w| w.starts_with(tok)) {
            return None;
        }
        total += if exact { 90 } else { 80 };
    }
    Some(total)
}

/// Whether `tok`'s letters are the initials of consecutive words.
fn initials(tok: &str, words: &[&str]) -> bool {
    let n = tok.chars().count();
    n >= 2
        && words.windows(n).any(|w| {
            w.iter()
                .zip(tok.chars())
                .all(|(word, c)| word.starts_with(c))
        })
}

fn subsequence(tok: &str, text: &str) -> bool {
    let mut it = text.chars();
    tok.chars().all(|c| it.any(|x| x == c))
}

// ---- Shared overlay pieces ----

/// A small section title above a group of rows, in sentence case (not uppercase).
pub fn section_header(title: impl Into<SharedString>) -> gpui::Div {
    div()
        .h(px(24.))
        .px(px(4.))
        .flex()
        .items_end()
        .pb(px(4.))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::muted())
        .child(title.into())
}

/// Search field: magnifier and the text input.
pub fn search_field(input: &Entity<InputState>, size: f32) -> gpui::Div {
    use crate::focus::KitNoTabs as _;
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(size + 20.))
        .child(theme::icon("search", size + 1.).text_color(theme::muted()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .kit_no_tabs()
                .child(crate::kit_field::input(input, size)),
        )
}

// ---- Palette items ----

/// How many rows run last the empty palette shows.
const RECENT: usize = 5;

/// Where a section goes when nothing is typed: the selected layer's own (its text animations,
/// effects) and the work of every day first, the app's and the window's menus last.
fn empty_rank(section: &str) -> usize {
    const ORDER: [&str; 12] = [
        "Text animation",
        "Effects",
        "File",
        "Panels",
        "Formats",
        "Edit",
        "View",
        "Playback",
        "Layer",
        "Add",
        "Layers",
        "Window",
    ];
    match section {
        "Help" => ORDER.len() + 1,
        "motioon" => ORDER.len() + 2,
        _ => ORDER
            .iter()
            .position(|s| *s == section)
            .unwrap_or(ORDER.len()),
    }
}

#[derive(Clone)]
enum Run {
    Command(&'static EditorCommand),
    Select(LayerId),
    Tool(Tool),
    Effect(&'static str),
    TextAnim(&'static str),
    LeftTab(LeftTab),
    Format(FormatId),
    AddFormat(usize),
}

#[derive(Clone)]
struct Item {
    section: SharedString,
    title: String,
    icon: Option<&'static str>,
    keys: Vec<Keystroke>,
    /// Dimmed text on the right (when there are no keys), e.g. "Current".
    note: &'static str,
    /// Dimmed detail after the note, e.g. a layer's kind and effects ("Image · Glow").
    detail: String,
    /// Hidden search words (a layer's kind, effects, "shader", "sfx" ...): matched after the title.
    tags: String,
    run: Run,
}

impl Item {
    fn new(
        section: impl Into<SharedString>,
        title: impl Into<String>,
        icon: Option<&'static str>,
        run: Run,
    ) -> Self {
        Self {
            section: section.into(),
            title: title.into(),
            icon,
            keys: Vec::new(),
            note: "",
            detail: String::new(),
            tags: String::new(),
            run,
        }
    }
}

impl Editor {
    /// Everything the palette can run right now, in the order shown for an empty query.
    fn palette_items(&self, cx: &App) -> Vec<Item> {
        let mut items = Vec::new();
        // Context first: what applies to the selected layer.
        let selected = self
            .selection
            .as_ref()
            .and_then(|id| self.base.find_layer(id))
            .map(|(c, i)| &c.layers[i]);
        if let Some(layer) = selected {
            if matches!(layer.kind, LayerKind::Text(_)) {
                for p in motioon_model::TEXT_PRESETS {
                    let (icon, label) = crate::presentation::text_preset_look(p.name);
                    items.push(Item::new(
                        "Text animation",
                        format!("Text animation: {label}"),
                        Some(icon),
                        Run::TextAnim(p.name),
                    ));
                }
            }
            if layer.is_drawn() {
                for e in motioon_model::EFFECTS {
                    items.push(Item::new(
                        "Effects",
                        format!("Add effect: {}", e.name.label),
                        Some(crate::presentation::effect_icon(e.name.id)),
                        Run::Effect(e.name.id),
                    ));
                }
            }
        }
        for tool in Tool::ALL {
            let mut item = Item::new(
                "Add",
                format!("Add {}", tool.label()),
                Some(tool.icon()),
                Run::Tool(tool),
            );
            if let Some(c) = crate::commands::tool_command(tool) {
                item.keys = crate::commands::keystrokes(&*c.action(), cx);
            }
            items.push(item);
        }
        // Menu bar commands, in the menu bar's order.
        for (menu, _, c) in crate::commands::in_menus() {
            if c.is(&crate::commands::CommandPalette) {
                continue;
            }
            let mut item = Item::new(menu.title(), c.spec.title, c.spec.icon, Run::Command(c));
            item.keys = crate::commands::keystrokes(&*c.action(), cx);
            items.push(item);
        }
        if let Some(comp) = self.open_comp(&self.base) {
            for l in comp.layers.iter().rev() {
                let name = if l.name.is_empty() {
                    l.id.to_string()
                } else {
                    l.name.clone()
                };
                let mut item = Item::new(
                    "Layers",
                    format!("Select: {name}"),
                    Some(crate::presentation::layer_icon(l)),
                    Run::Select(l.id.clone()),
                );
                if self.selection.as_ref() == Some(&l.id) {
                    item.note = "Selected";
                }
                let (detail, tags) = layer_tags(l, &self.base);
                item.detail = detail;
                item.tags = tags;
                items.push(item);
            }
        }
        for tab in LeftTab::ALL {
            let mut item = Item::new(
                "Panels",
                format!("Show {}", tab.label()),
                Some(tab.icon()),
                Run::LeftTab(tab),
            );
            item.keys = crate::commands::keystrokes(crate::commands::left_tab_command(tab), cx);
            if self.left_open && self.left_tab == tab {
                item.note = "Open";
            }
            items.push(item);
        }
        for f in self.base.formats.iter().filter(|f| f.enabled) {
            let name = f.display_name();
            let mut item = Item::new(
                "Formats",
                format!("Format: {name} ({}×{})", f.width, f.height),
                Some(if f.width >= f.height {
                    "rectangle-horizontal"
                } else {
                    "rectangle-vertical"
                }),
                Run::Format(f.id.clone()),
            );
            if f.id == self.format_id {
                item.note = "Current";
            }
            items.push(item);
        }
        for (i, p) in motioon_model::FORMAT_PRESETS.iter().enumerate() {
            if self.base.formats.iter().any(|f| p.matches(f)) {
                continue;
            }
            items.push(Item::new(
                "Formats",
                format!("Add format: {} ({})", p.name, p.ratio),
                Some("plus"),
                Run::AddFormat(i),
            ));
        }
        items
    }

    /// The items matching the query, grouped by section (sections ordered by their best match).
    fn palette_results(&self, query: &str, cx: &App) -> Vec<(SharedString, Vec<Item>)> {
        let items = self.palette_items(cx);
        let query = query.trim();
        let mut scored: Vec<(i32, usize, Item)> = items
            .into_iter()
            .enumerate()
            .filter_map(|(i, item)| {
                if query.is_empty() {
                    return Some((0, i, item));
                }
                // The title counts most; then hidden tags (a layer's kind, effects: "image",
                // "glow", "sfx"); the section name helps too ("playback play").
                score(query, &item.title)
                    .or_else(|| {
                        (!item.tags.is_empty())
                            .then(|| tag_score(query, &item.title, &item.tags))
                            .flatten()
                            .map(|s| s - 20)
                    })
                    .or_else(|| {
                        score(query, &format!("{} {}", item.title, item.section)).map(|s| s - 30)
                    })
                    .map(|s| (s, i, item))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut groups: Vec<(SharedString, Vec<Item>)> = Vec::new();
        for (_, _, item) in scored {
            match groups.iter_mut().find(|(s, _)| *s == item.section) {
                Some((_, list)) => list.push(item),
                None => groups.push((item.section.clone(), vec![item])),
            }
        }
        if query.is_empty() {
            // Nothing typed: what was run last, then the work of every day; the app's own
            // menu (About, Hide, Quit) and the window's last, still found by typing.
            groups.sort_by_key(|(section, _)| empty_rank(section));
            let recent: Vec<Item> = self
                .overlays
                .palette_recent
                .iter()
                .filter_map(|title| {
                    groups
                        .iter()
                        .flat_map(|(_, items)| items)
                        .find(|i| &i.title == title)
                        .cloned()
                })
                .collect();
            if !recent.is_empty() {
                groups.insert(0, ("Recent".into(), recent));
            }
        }
        groups
    }

    // ---- Opening and closing ----

    fn open_overlay(&mut self, which: Overlay, window: &mut Window, cx: &mut Context<Self>) {
        self.overlays.open = Some(which);
        self.overlays.history_open = false;
        match which {
            Overlay::Palette => {
                // A new palette each time: an empty query, the first row highlighted, the list
                // at its top.
                let state = cx.new(|cx| CommandState::new(window, cx));
                state.update(cx, |state, cx| state.focus(window, cx));
                self.overlays.palette = Some(state);
            }
            Overlay::Shortcuts => {
                // Opened again, the sheet starts at its top.
                self.overlays
                    .sheet_scroll
                    .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
                let input = &self.overlays.sheet_input;
                input.update(cx, |i, cx| i.set_value("", window, cx));
                let focus = gpui::Focusable::focus_handle(input.read(cx), cx);
                window.focus(&focus, cx);
            }
        }
        cx.notify();
    }

    /// Closes the open overlay and gives the keyboard back to the editor.
    pub(crate) fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlays.open = None;
        self.overlays.palette = None;
        self.overlays.palette_runs.clear();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// ⌘K: opens the palette, or closes it if it is open.
    pub(crate) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.open == Some(Overlay::Palette) {
            self.close_overlay(window, cx);
        } else {
            self.open_overlay(Overlay::Palette, window, cx);
        }
    }

    /// ⌘/: opens the Keyboard Shortcuts sheet, or closes it if it is open.
    pub(crate) fn toggle_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.open == Some(Overlay::Shortcuts) {
            self.close_overlay(window, cx);
        } else {
            self.open_overlay(Overlay::Shortcuts, window, cx);
        }
    }

    /// The open overlay (drawn last, over everything).
    pub(crate) fn overlay_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match self.overlays.open? {
            Overlay::Palette => Some(self.palette(cx)),
            Overlay::Shortcuts => Some(self.shortcuts_sheet(window, cx)),
        }
    }

    /// Dimmed backdrop over the window with the card centered near the top. A click on the
    /// backdrop or Esc in a text field of the card closes it.
    pub(crate) fn overlay_frame(&self, card: gpui::Div, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(theme::scrim())
            .flex()
            .flex_col()
            .items_center()
            .pt(px(96.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_overlay(window, cx)),
            )
            .child(
                card.id("overlay-card")
                    .occlude()
                    .rounded(px(theme::RADIUS_LG))
                    .bg(theme::surface())
                    .border_1()
                    .border_color(theme::border())
                    .shadow_lg()
                    .overflow_hidden(),
            )
            .into_any_element()
    }

    /// Development (the `overlay` control command): opens `palette[:query]`,
    /// `shortcuts[:query]` or `history` without key presses.
    pub(crate) fn debug_overlay(
        &mut self,
        spec: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (which, query) = spec.split_once(':').unwrap_or((spec, ""));
        match which {
            "palette" => {
                self.open_overlay(Overlay::Palette, window, cx);
                if let Some(state) = self.overlays.palette.clone() {
                    state.update(cx, |s, cx| s.set_query(query.to_string(), window, cx));
                }
            }
            "shortcuts" => {
                self.open_overlay(Overlay::Shortcuts, window, cx);
                let input = self.overlays.sheet_input.clone();
                input.update(cx, |i, cx| i.set_value(query.to_string(), window, cx));
            }
            "history" => self.overlays.history_open = true,
            other => {
                return Err(format!(
                    "unknown overlay '{other}'. Options: palette, shortcuts, history"
                ));
            }
        }
        Ok(())
    }

    // ---- Palette ----

    /// Runs the confirmed row (by its place in the groups last given to the palette) and
    /// closes the palette.
    fn palette_run(&mut self, at: IndexPath, window: &mut Window, cx: &mut Context<Self>) {
        let Some((run, title)) = self
            .overlays
            .palette_runs
            .get(at.section)
            .and_then(|runs| runs.get(at.row))
            .cloned()
        else {
            return;
        };
        let recent = &mut self.overlays.palette_recent;
        recent.retain(|t| *t != title);
        recent.insert(0, title);
        recent.truncate(RECENT);
        self.close_overlay(window, cx);
        match run {
            // Dispatched to the editor (focused again above), as if chosen from the menu bar.
            Run::Command(c) => window.dispatch_action(c.menu_action(), cx),
            Run::Select(id) => {
                self.select_only(id);
                self.right_tab = crate::editor::RightTab::Inspector;
            }
            Run::Tool(tool) => self.tool(tool),
            Run::Effect(name) => self.add_effect(name),
            Run::TextAnim(name) => {
                if let Some(p) = motioon_model::text_preset(name) {
                    let (_, label) = crate::presentation::text_preset_look(name);
                    self.set_text_animators(&format!("Text animation: {label}"), p.animators());
                }
            }
            Run::LeftTab(tab) => self.show_left(tab),
            Run::Format(id) => self.set_format(id),
            Run::AddFormat(i) => self.add_format(i),
        }
        cx.notify();
    }

    /// gpui-kit's Command over the window. The editor ranks the rows itself (`score`,
    /// `tag_score`, sections in the order of their best match) and hands the kit only what
    /// matches, so the kit's own filter is off; the kit draws the field and the list, keeps
    /// the highlight (↑ ↓, the pointer) and confirms it (↵, a click).
    fn palette(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = self.overlays.palette.clone() else {
            return div().into_any_element();
        };
        let query = state.read(cx).query(cx).to_string();
        let editor = cx.entity().downgrade();
        let mut command = Command::new(&state)
            .filterable(false)
            .bordered(false)
            .placeholder("Search commands, layers, effects…")
            .max_h(px(VISIBLE_ROWS * ROW_H + 3. * 24.))
            .empty(|_, _, _| {
                div()
                    .py(px(28.))
                    .w_full()
                    .text_center()
                    .text_size(px(theme::TEXT_SM))
                    .text_color(theme::muted())
                    .child("No results")
            })
            .footer(|_, _, _| {
                let hint = |keys: &'static [&'static str], label: &'static str| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(theme::kbd_group(keys))
                        .child(label)
                };
                div()
                    .h(px(36.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .border_t_1()
                    .border_color(theme::divider())
                    .text_size(px(11.))
                    .text_color(theme::muted())
                    .child(hint(&["↑", "↓"], "Navigate"))
                    .child(hint(&["↵"], "Run"))
                    .child(hint(&["Esc"], "Close"))
            })
            .on_query({
                let editor = editor.clone();
                // The rows are the editor's answer to the query: draw them again for it.
                move |_, _, cx| {
                    editor.update(cx, |_, cx| cx.notify()).ok();
                }
            })
            .on_confirm(move |at, window, cx| {
                editor
                    .update(cx, |this, cx| this.palette_run(at, window, cx))
                    .ok();
            });
        let mut runs = Vec::new();
        for (section, items) in self.palette_results(&query, cx) {
            let mut group = CommandGroup::new().label(section);
            let mut section_runs = Vec::new();
            for item in items {
                group = group.item(palette_row(&item));
                section_runs.push((item.run, item.title));
            }
            command = command.group(group);
            runs.push(section_runs);
        }
        self.overlays.palette_runs = runs;
        let body = div()
            .w_full()
            // One Esc closes the palette, also with a query typed (the kit clears it first).
            .capture_action(cx.listener(|this, _: &Cancel, window, cx| {
                cx.stop_propagation();
                this.close_overlay(window, cx);
            }))
            // Tab and ⇧Tab move the highlight, as ↓ and ↑ do (the field has nothing to indent).
            .capture_action(|_: &IndentInline, window, cx| {
                cx.stop_propagation();
                window.dispatch_action(Box::new(SelectDown), cx);
            })
            .capture_action(|_: &OutdentInline, window, cx| {
                cx.stop_propagation();
                window.dispatch_action(Box::new(SelectUp), cx);
            })
            .child(command);
        self.overlay_frame(div().w(px(600.)).flex().flex_col().child(body), cx)
    }
}

/// A palette row: the kit's row (its highlight, pointer and click) around the editor's
/// content, which shows the shortcut, or a note and a layer's detail, at the right. The kit
/// would find a shortcut by itself only for actions bound outside the editor: the editor's
/// own keys are off while a text field (the palette's) has the focus.
fn palette_row(item: &Item) -> CommandItem {
    let title = item.title.clone();
    let icon = item.icon;
    let keys = item.keys.clone();
    let note = match (item.note, item.detail.as_str()) {
        ("", d) => d.to_string(),
        (n, "") => n.to_string(),
        (n, d) => format!("{d} · {n}"),
    };
    CommandItem::new().label(title.clone()).child(move |_, _| {
        let lead = match icon {
            Some(name) => theme::icon(name, 15.)
                .text_color(theme::muted())
                .into_any_element(),
            None => div().size(px(15.)).into_any_element(),
        };
        let trailing = if !keys.is_empty() {
            theme::kbd_group(
                &keys
                    .iter()
                    .flat_map(crate::commands::caps_of)
                    .collect::<Vec<_>>(),
            )
            .into_any_element()
        } else {
            div()
                .flex_none()
                .max_w(px(260.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(11.))
                .text_color(theme::muted())
                .child(note.clone())
                .into_any_element()
        };
        div()
            .h(px(ROW_H - 9.))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(13.))
                    .child(title.clone()),
            )
            .child(trailing)
    })
}

/// A layer's palette detail ("Image · Glow, Drop shadow") and hidden search words: its kind and
/// synonyms, its effects (technical and display names), "shader", "expression", "animated",
/// "hidden", and "sfx" for sound effects (`assets/sfx/`).
fn layer_tags(l: &motioon_model::Layer, project: &motioon_model::Project) -> (String, String) {
    use motioon_model::LayerKind as K;
    let kind = crate::presentation::layer_label(l);
    let mut tags: Vec<String> = vec![kind.to_string()];
    let synonyms: &[&str] = match &l.kind {
        K::Null => &["group", "null"],
        K::Shape(sh) => {
            use motioon_model::shapes::Shape as S;
            tags.push(
                match &sh.shape {
                    S::Rect { .. } => "rect square box",
                    S::Ellipse { .. } => "circle oval",
                    S::Polygon { .. } => "triangle hexagon",
                    S::Star { .. } => "",
                    S::Path { .. } => "pen bezier curve",
                }
                .into(),
            );
            paint_tags(&mut tags, &sh.fills, !sh.strokes.is_empty());
            &["shape", "vector"]
        }
        K::Text(t) => {
            if !t.animators.is_empty() {
                tags.push("text animation animated".into());
            }
            paint_tags(&mut tags, &t.fills, !t.strokes.is_empty());
            &["text", "type", "title"]
        }
        K::Precomp(_) => &["precomp", "composition", "group", "nested"],
        K::Image(_) => &["image", "picture", "photo", "logo", "png", "jpg"],
        K::Video(_) => &["video", "clip", "footage", "movie"],
        K::Audio(a) => {
            let sfx = project
                .asset(&a.asset)
                .is_some_and(|asset| motioon_model::bundle::is_bank_sound(&asset.path));
            if sfx {
                tags.push("sfx sound effect".into());
            }
            &["audio", "sound", "music", "voice"]
        }
        K::Captions(_) => &["captions", "subtitles", "transcript"],
        K::Particles(_) => &["particles", "confetti", "sparkle"],
    };
    tags.extend(synonyms.iter().map(|s| s.to_string()));
    let mut effects: Vec<String> = Vec::new();
    for e in &l.effects {
        let (name, label) = (e.kind.id(), e.kind.label());
        tags.push(format!("{name} {label} effect"));
        if let motioon_model::EffectKind::Shader { name: shader, .. } = &e.kind {
            tags.push(format!("shader custom shader {shader}"));
        }
        effects.push(label.to_string());
    }
    if !l.expressions.is_empty() {
        tags.push("expression expressions script".into());
    }
    if l.hidden {
        tags.push("hidden".into());
    }
    let detail = if effects.is_empty() {
        kind.to_string()
    } else {
        format!("{kind} · {}", effects.join(", "))
    };
    (detail, tags.join(" ").replace('_', " "))
}

/// Fill and stroke tags: "gradient" for gradient fills, "stroke border outline" for a stroke.
fn paint_tags(tags: &mut Vec<String>, fills: &[motioon_model::shapes::Paint], stroke: bool) {
    use motioon_model::shapes::PaintKind as P;
    let gradient = fills.iter().any(|f| !matches!(f.kind, P::Solid { .. }));
    if gradient {
        tags.push("gradient fill".into());
    }
    if stroke {
        tags.push("stroke border outline".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_match_by_kind_and_effect_tags() {
        let tags = "Image image picture photo glow Glow effect drop shadow Drop shadow effect";
        assert!(tag_score("image", "Select: Logo", tags).is_some());
        assert!(tag_score("drop sha", "Select: Logo", tags).is_some());
        assert!(tag_score("sfx", "Select: Logo", tags).is_none());
        // No loose subsequences through tags.
        assert!(tag_score("igw", "Select: Logo", tags).is_none());
        let shape = "Ellipse circle oval gradient fill stroke border outline shape vector";
        assert!(tag_score("circle", "Select: Dot", shape).is_some());
        assert!(tag_score("border", "Select: Dot", shape).is_some());
    }

    #[test]
    fn with_nothing_typed_the_work_of_every_day_comes_before_the_apps_own_menu() {
        assert!(empty_rank("File") < empty_rank("Add"));
        assert!(empty_rank("Panels") < empty_rank("Layers"));
        assert!(empty_rank("Window") < empty_rank("Help"));
        assert!(empty_rank("Help") < empty_rank("motioon"));
        // A section not named sits after the named ones, before the app's menus.
        assert!(empty_rank("Somewhere new") < empty_rank("Help"));
    }

    #[test]
    fn matches_word_prefixes_case_insensitively() {
        assert!(score("glow", "Add effect: Glow").is_some());
        assert!(score("add gl", "Add effect: Glow").is_some());
        assert!(score("GLOW", "Add effect: Glow").is_some());
        assert!(score("xyz", "Add effect: Glow").is_none());
        // Every word must match.
        assert!(score("glow blur", "Add effect: Glow").is_none());
    }

    #[test]
    fn folds_while_matching() {
        assert!(score("baslik", "Select: Başlık").is_some());
        assert!(score("başlık", "Select: Baslik").is_some());
    }

    #[test]
    fn ranks_prefixes_above_substrings_and_initials() {
        let prefix = score("sp", "Split at Playhead").unwrap();
        let inner = score("sp", "Add effect: Drop shadow").unwrap_or(0);
        assert!(prefix > inner);
        assert!(score("sap", "Split at Playhead").is_some());
        let exact = score("undo", "Undo").unwrap();
        let later = score("undo", "Edit Undo History").unwrap();
        assert!(exact > later);
    }
}
