//! A workspace's Components, Skills and Library pages. Components are pieces its projects
//! share (`components/`), skills are ways of making a kind of video (`skills/<id>/SKILL.md`),
//! and the library is what ships with motioon, from which the workspace forks its own copies.
//! The agent does all of this through its tools (`fork_from_library`, `use_component`,
//! `write_skill`…); these pages show what it did and let the person fork, update and remove.

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};
use motioon_model::library::{self, ItemKind};
use motioon_model::workspace::Workspace;

use crate::component_preview::Still;
use crate::home::Home;
use crate::home_ui::{Lines, note, title};
use crate::theme;

/// What the Components page holds while the window is open. The Library page plays its
/// components with the same player and stills.
pub(crate) struct ComponentsPage {
    /// The component open, played.
    pub(crate) player: Option<crate::component_preview::ComponentPlayer>,
    /// The cards' stills.
    pub(crate) stills: crate::component_preview::Stills,
    /// The component is played large, over the page.
    pub(crate) big: bool,
    /// What component pictures are shown on (dark, light, a checkerboard).
    pub(crate) ground: crate::component_preview::Ground,
    pub(crate) scroll: gpui::ScrollHandle,
    pub(crate) grid: crate::home_ui::GridWindow,
    /// The component open in the item view.
    pub(crate) open: Option<String>,
    /// The component played large has the focus of a modal (`crate::dialog`).
    pub(crate) dialog: gpui::FocusHandle,
}

impl ComponentsPage {
    pub(crate) fn new(cx: &mut Context<Home>) -> Self {
        ComponentsPage {
            player: None,
            stills: Default::default(),
            big: false,
            ground: Default::default(),
            scroll: Default::default(),
            grid: Default::default(),
            open: None,
            dialog: cx.focus_handle(),
        }
    }
}

/// What the Skills page holds while the window is open.
#[derive(Default)]
pub(crate) struct SkillsPage {
    /// The skill shown (its id).
    pub(crate) open: Option<String>,
    pub(crate) scroll: gpui::ScrollHandle,
}

/// What the Library page holds while the window is open.
#[derive(Default)]
pub(crate) struct LibraryPage {
    pub(crate) filter: LibraryFilter,
    /// The item open beside its grid (its id).
    pub(crate) open: Option<String>,
}

/// What the Library page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LibraryFilter {
    #[default]
    All,
    Components,
    Skills,
    /// The items the workspace forked an older version of.
    Updates,
    Generators,
}

impl LibraryFilter {
    /// In the order of the page's chips.
    pub(crate) const ALL: [LibraryFilter; 5] = [
        LibraryFilter::All,
        LibraryFilter::Components,
        LibraryFilter::Skills,
        LibraryFilter::Updates,
        LibraryFilter::Generators,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            LibraryFilter::All => "All",
            LibraryFilter::Components => "Components",
            LibraryFilter::Skills => "Skills",
            LibraryFilter::Updates => "Updates for your forks",
            LibraryFilter::Generators => "Generators",
        }
    }

    /// Whether the page shows `item` of the library under this filter.
    fn shows(self, w: &Workspace, item: &library::Item) -> bool {
        match self {
            LibraryFilter::All => true,
            LibraryFilter::Components => item.kind == ItemKind::Component,
            LibraryFilter::Skills => item.kind == ItemKind::Skill,
            LibraryFilter::Generators => item.kind == ItemKind::Generator,
            LibraryFilter::Updates => {
                matches!(library::fork_state(w, item), library::ForkState::Behind(_))
            }
        }
    }
}

/// The text of a SKILL.md without its frontmatter.
fn skill_body(text: &str) -> &str {
    text.strip_prefix("---\n")
        .and_then(|rest| {
            rest.find("\n---")
                .map(|end| rest[end + 4..].trim_start_matches('\n'))
        })
        .unwrap_or(text)
}

/// What an update could not do as asked, for the page's message line: the places the
/// workspace and the library both changed, or a copy whose changes could not be kept.
fn update_note(item: &library::Item, up: &library::ForkUpdate) -> Option<String> {
    if !up.merged {
        return Some(format!(
            "Updated to {}: the version it was copied from is unknown, so its changes were replaced",
            item.tag()
        ));
    }
    (!up.conflicts.is_empty()).then(|| {
        format!(
            "Updated to {}: both changed {} (your version kept)",
            item.tag(),
            up.conflicts.join(", ")
        )
    })
}

impl Home {
    /// Copies a library item into the workspace, or brings its copy to the newer version,
    /// keeping the workspace's own changes (`library::fork`, as `fork_from_library`). A copy at
    /// the library's version already is left as it is.
    pub(crate) fn fork_item(&mut self, id: &str) {
        let Ok(item) = library::item(id) else { return };
        let Some(session) = self.workspace_session() else {
            return;
        };
        let Ok(forked) = library::fork(session.workspace(), &item, true, false) else {
            return;
        };
        if self.edit_workspace(&format!("Fork {}", item.id), vec![forked.command]) {
            self.error = forked.updated.and_then(|up| update_note(&item, &up));
        }
    }

    /// A picture of a component in the brand: a lower third at the bottom left, a button in
    /// the middle, anything else as a title.
    fn component_sample(&self, id: &str, name: &str, height: f32) -> gpui::Div {
        component_sample(
            self.current().and_then(|e| e.workspace.as_ref()),
            id,
            name,
            height,
        )
    }

    // ---- Components ----

    pub(crate) fn components_tab(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(w) = self.current().and_then(|e| e.workspace.clone()) else {
            return div().into_any_element();
        };
        let dir = self.current().map(|e| e.path.clone()).unwrap_or_default();
        // Each card shows the component itself: a still of it, drawn by the engine.
        let open = self
            .components
            .open
            .clone()
            .filter(|id| w.components.iter().any(|c| &c.id == id))
            .or_else(|| w.components.first().map(|c| c.id.clone()));
        let mut cards: Vec<AnyElement> = Vec::new();
        let ground = self.components.ground;
        const ROW: f32 = COMPONENT_ROW;
        let count = w.components.len().div_ceil(3);
        let rows = self.components.grid.rows(count);
        for c in &w.components
            [(rows.start * 3).min(w.components.len())..(rows.end * 3).min(w.components.len())]
        {
            let still = self.components.stills.of(&dir, &w, &c.id, &c.doc, 220, cx);
            let doc = motioon_model::workspace::read_component(c).ok();
            let length = doc
                .as_ref()
                .and_then(|d| {
                    d.main_composition()
                        .map(|m| format!("{:.1}s", m.duration.as_secs_f64()))
                })
                .unwrap_or_default();
            let vars = doc.as_ref().map_or(0, |d| d.variables.len());
            let behind = library::update_for(&w, ItemKind::Component, &c.id).is_some();
            let origin = crate::presentation::capitalize(&c.origin());
            let name = if c.name.is_empty() {
                c.id.clone()
            } else {
                c.name.clone()
            };
            let on = open.as_deref() == Some(c.id.as_str());
            let id = c.id.clone();
            let picture: AnyElement = match still {
                // Whole and as high as the box (a lower third keeps its place at the
                // foot), given its size: a picture sized by its box ran over the card.
                Still::Drawn(Some(img)) => {
                    let s = img.size(0);
                    let w = 110. * s.width.0 as f32 / s.height.0.max(1) as f32;
                    div()
                        .h(px(110.))
                        .flex()
                        .justify_center()
                        .overflow_hidden()
                        .rounded_t(px(11.))
                        .bg(theme::card())
                        .child(
                            div()
                                .relative()
                                .w(px(w))
                                .h(px(110.))
                                .child(ground.fill_under(0., 6.))
                                .child(gpui::img(img).w(px(w)).h(px(110.)))
                                .child(crate::debug_control::target(format!(
                                    "component-still:{}",
                                    c.id
                                ))),
                        )
                }
                Still::Drawing => div()
                    .relative()
                    .h(px(110.))
                    .rounded_t(px(11.))
                    .bg(theme::card())
                    .child(crate::debug_control::target(format!(
                        "component-still-drawing:{}",
                        c.id
                    ))),
                Still::Drawn(None) => self
                    .component_sample(&c.id, &name, 110.)
                    .rounded_t(px(11.))
                    .overflow_hidden(),
            }
            .into_any_element();
            let facts = format!(
                "{length}{}",
                if vars > 0 {
                    format!(" · {}", crate::theme::count(vars, "variable"))
                } else {
                    String::new()
                }
            );
            let card = component_card(
                &ComponentCard {
                    id: c.id.clone(),
                    name,
                    facts,
                    origin,
                    behind,
                    on,
                },
                picture,
            );
            cards.push(
                crate::home_ui::control(
                    card,
                    self,
                    window,
                    cx,
                    (
                        "Components",
                        format!("ws-component:{}", c.id),
                        if c.name.is_empty() {
                            c.id.clone()
                        } else {
                            c.name.clone()
                        },
                        Some(on),
                    ),
                    move |this, window, cx| {
                        this.open_item_view(&id, window, cx);
                        cx.notify();
                    },
                )
                .into_any_element(),
            );
        }
        let body: AnyElement = if w.components.is_empty() {
            div()
                .p(px(16.))
                .rounded(px(12.))
                .border_1()
                .border_dashed()
                .border_color(theme::control_border())
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(title("No components yet"))
                .child(note("Generate from the brand and its media, or fork a component from the app library."))
                .child(div().flex().child(crate::home_ui::btn("generate-brand-components", "Generate components for this brand", crate::home_ui::Kind::Primary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ws_send("Read get_guidelines, get_brand_kit, the workspace product sources and list_workspace_media. Make three reusable brand components: an opening title, a product demo and a CTA end card. Use real product images or screenshots when available, otherwise use an editable media slot; do not invent a product UI. Save with save_component and check each preview with render_component.".into(), cx);
                        this.bar.sheet = crate::agent_bar::Sheet::Open;
                        cx.notify();
                    }))))
                .into_any_element()
        } else {
            div()
                .relative()
                .h(px(ROW * count as f32))
                .child(
                    self.components
                        .grid
                        .measure(self.components.scroll.clone(), ROW, count),
                )
                .child(
                    div()
                        .pt(px(ROW * rows.start as f32))
                        .child(crate::home_ui::columns(3, 16., cards)),
                )
                .into_any_element()
        };
        let page = self.library_page(
            "Components",
            "Live in every project that uses them",
            body,
            cx,
        );
        let big = self.item_view(window, cx);
        div()
            .relative()
            .size_full()
            .child(page)
            .children(big)
            .into_any_element()
    }

    /// The choice of what component pictures are shown on: a swatch of each. A press on it
    /// gives the focus to `focus` (the window's, or the large view's while it is open).
    fn ground_picker(
        &self,
        focus: &gpui::FocusHandle,
        cx: &mut Context<Self>,
    ) -> crate::theme::Segmented {
        use crate::component_preview::Ground;
        let current = self.components.ground;
        crate::home_ui::seg("component-ground")
            .focus_on_press(focus)
            .children(Ground::ALL.into_iter().map(|g| {
                // The ground to the swatch's edge and its frame drawn over it: a frame on the
                // swatch itself left a light ring between it and the ground inside.
                let swatch = div().relative().size(px(12.)).child(g.fill(3., 4.)).child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(3.))
                        .border_1()
                        .border_color(theme::control_border()),
                );
                theme::tab_with(g.label(), g == current, swatch)
                    .child(crate::debug_control::target(format!(
                        "component-ground:{}",
                        g.id()
                    )))
                    .tooltip(theme::tooltip(g.label()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.components.ground = g;
                        cx.notify();
                    }))
            }))
    }

    /// The items the open view steps through, in the page's order: the workspace's
    /// components, or the library's items (`library:<id>`, skills too), and their names.
    fn gallery(&self) -> Vec<(String, String)> {
        let Some(w) = self.current().and_then(|e| e.workspace.as_ref()) else {
            return Vec::new();
        };
        if matches!(
            self.screen,
            crate::home::Screen::Workspace(crate::home::WsTab::Library)
        ) {
            self.library_items(w)
                .into_iter()
                .map(|i| (format!("library:{}", i.id), i.name.to_string()))
                .collect()
        } else {
            w.components
                .iter()
                .map(|c| {
                    (
                        c.id.clone(),
                        if c.name.is_empty() {
                            c.id.clone()
                        } else {
                            c.name.clone()
                        },
                    )
                })
                .collect()
        }
    }

    /// The item open in the view, as [`Home::gallery`] names it.
    fn open_item(&self) -> Option<String> {
        if matches!(
            self.screen,
            crate::home::Screen::Workspace(crate::home::WsTab::Library)
        ) {
            self.library.open.as_ref().map(|id| format!("library:{id}"))
        } else {
            self.components.open.clone()
        }
    }

    /// Opens the item `delta` places on in the gallery (round at its ends); `false` when
    /// there is no other.
    pub(crate) fn step_gallery(&mut self, delta: isize) -> bool {
        let list = self.gallery();
        if list.len() < 2 {
            return false;
        }
        let open = self.open_item();
        let at = list
            .iter()
            .position(|(id, _)| Some(id) == open.as_ref())
            .unwrap_or(0);
        let id = list[(at as isize + delta).rem_euclid(list.len() as isize) as usize]
            .0
            .clone();
        match id.strip_prefix("library:") {
            Some(item) => self.library.open = Some(item.to_string()),
            None => self.components.open = Some(id),
        }
        true
    }

    /// The played component's progress, `id` naming it for the control file: a press puts
    /// the playhead there, and held, it follows the pointer anywhere in the window until it
    /// is let go (playing on if it was).
    fn seek_bar(
        &self,
        id: &'static str,
        t: f64,
        d: f64,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        type Cell = std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>;
        let at = if d > 0. {
            (t / d).clamp(0., 1.) as f32
        } else {
            0.
        };
        let bounds: Cell = Default::default();
        let frac = |b: gpui::Bounds<gpui::Pixels>, x: gpui::Pixels| {
            (f32::from(x - b.origin.x) / f32::from(b.size.width).max(1.)) as f64
        };
        let home = cx.entity().downgrade();
        let watch = {
            let bounds = bounds.clone();
            move |b, _: &mut gpui::Window, _: &mut gpui::App| bounds.set(Some(b))
        };
        let follow = {
            let bounds = bounds.clone();
            move |_, _, window: &mut gpui::Window, _: &mut gpui::App| {
                let (moved, released) = (home.clone(), home);
                window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, _, cx| {
                    let Some(b) = bounds
                        .get()
                        .filter(|_| phase == gpui::DispatchPhase::Bubble)
                    else {
                        return;
                    };
                    let _ = moved.update(cx, |this, cx| {
                        let Some(p) = this
                            .components
                            .player
                            .as_mut()
                            .filter(|p| p.seeking.is_some())
                        else {
                            return;
                        };
                        if ev.pressed_button == Some(gpui::MouseButton::Left) {
                            p.seek(frac(b, ev.position.x));
                        } else {
                            p.end_seek();
                        }
                        cx.notify();
                    });
                });
                window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble {
                        let _ = released.update(cx, |this, cx| {
                            if this
                                .components
                                .player
                                .as_mut()
                                .is_some_and(|p| p.end_seek())
                            {
                                cx.notify();
                            }
                        });
                    }
                });
            }
        };
        div()
            .id(id)
            .relative()
            .child(crate::debug_control::target(id))
            .flex_1()
            .min_w_0()
            .h(px(16.))
            .child(gpui::canvas(watch, follow).absolute().size_full())
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(6.))
                    .h(px(4.))
                    .rounded_full()
                    .bg(theme::control_border()),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(6.))
                    .h(px(4.))
                    .rounded_full()
                    .bg(theme::accent())
                    .w(gpui::relative(at)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .size(px(12.))
                    .ml(px(-6.))
                    .left(gpui::relative(at))
                    .rounded_full()
                    .bg(theme::thumb())
                    .border_2()
                    .border_color(theme::accent_bg_strong()),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    if let (Some(b), Some(p)) = (bounds.get(), this.components.player.as_mut()) {
                        p.seek(frac(b, ev.position.x));
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    /// Opens `id` (a component, or `library:<id>`) in the item view, the keys in it.
    pub(crate) fn open_item_view(
        &mut self,
        id: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        match id.strip_prefix("library:") {
            Some(item) => self.library.open = Some(item.to_string()),
            None => self.components.open = Some(id.to_string()),
        }
        self.components.big = true;
        window.focus(&self.components.dialog, cx);
    }

    /// The item open in the view over the page: the workspace's component, or the library's
    /// component or skill. `None` when none is open (or it is gone).
    fn item_view(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.components.big {
            return None;
        }
        let entry = self.current()?;
        let dir = entry.path.clone();
        let w = entry.workspace.clone()?;
        let open = self.open_item()?;
        let (id, doc, side): (String, Option<String>, AnyElement) =
            match open.strip_prefix("library:") {
                Some(item_id) => {
                    let item = self
                        .library_items(&w)
                        .into_iter()
                        .find(|i| i.id == item_id)?;
                    let side = self.library_info(&w, &item, window, cx);
                    if item.kind == ItemKind::Skill {
                        return Some(self.item_view_frame(
                            None,
                            Some(skill_body(item.text)),
                            side,
                            window,
                            cx,
                        ));
                    }
                    (open.clone(), Some(item.text.to_string()), side)
                }
                None => {
                    let c = w.components.iter().find(|c| c.id == open)?.clone();
                    let side = self.component_info(&w, &c, window, cx);
                    (c.id.clone(), Some(c.doc.clone()), side)
                }
            };
        let doc = doc?;
        if !self
            .components
            .player
            .as_ref()
            .is_some_and(|p| p.is(&id, &doc))
        {
            self.components.player =
                crate::component_preview::ComponentPlayer::open(&dir, &w, &id, &doc);
        }
        Some(self.item_view_frame(Some(()), None, side, window, cx))
    }

    /// The item view: its name and place in the page, the player's formats and grounds,
    /// close; the component played as big as the window lets it (`player`), or a skill's
    /// text (`text`); and what there is to know and do about it (`side`) beside it. The arrows
    /// beside the panel go to the previous and the next item (← and →); Esc or a press
    /// beside it closes it.
    fn item_view_frame(
        &mut self,
        player: Option<()>,
        text: Option<&'static str>,
        side: AnyElement,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const SIDE_W: f32 = 300.;
        let room_w = (f32::from(window.viewport_size().width) - 160. - SIDE_W - 16.).max(280.);
        let room_h = (f32::from(window.viewport_size().height) - 300.).max(240.);
        let gallery = self.gallery();
        let open = self.open_item();
        let at = gallery.iter().position(|(id, _)| Some(id) == open.as_ref());
        let name = at.map(|i| gallery[i].1.clone());
        let label = name.clone().unwrap_or_else(|| "Item".into());
        let counter = at
            .filter(|_| gallery.len() > 1)
            .map(|i| format!("{} / {}", i + 1, gallery.len()));
        // Beside the panel, to the previous and the next item of the page (← and →).
        let arrow = |id: &'static str,
                     icon: &'static str,
                     tip: &'static str,
                     delta: isize,
                     cx: &mut Context<Home>| {
            div()
                .id(id)
                .relative()
                .child(crate::debug_control::target(id))
                .flex_none()
                .size(px(40.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(theme::raised())
                .border_1()
                .border_color(theme::border())
                .shadow_md()
                .hover(|s| s.bg(theme::hover()))
                .child(theme::icon(icon, 18.).text_color(theme::fg2()))
                .tooltip(theme::tooltip(tip))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.step_gallery(delta);
                    cx.notify();
                }))
        };
        let arrows = counter.is_some().then(|| {
            (
                arrow(
                    "component-large-prev",
                    "chevron-left",
                    "Previous (←)",
                    -1,
                    cx,
                ),
                arrow("component-large-next", "chevron-right", "Next (→)", 1, cx),
            )
        });
        let close = |this: &mut Home, cx: &mut Context<Home>| {
            this.components.big = false;
            cx.notify();
        };
        let mut tabs = None;
        let mut grounds = None;
        let main: AnyElement = match (player, text) {
            (Some(()), _) => match self.components.player.as_mut() {
                Some(player) => {
                    let formats = player.formats();
                    let (fw, fh) = formats
                        .iter()
                        .find(|f| f.0 == player.format)
                        .map_or((16., 9.), |f| (f.1 as f32, f.2 as f32));
                    let (shown_w, shown_h) = if room_h * fw / fh > room_w {
                        (room_w, room_w * fh / fw)
                    } else {
                        (room_h * fw / fh, room_h)
                    };
                    let image = player.frame(shown_h, window);
                    let (t, d, playing, current) = (
                        player.t,
                        player.duration(),
                        player.playing,
                        player.format.clone(),
                    );
                    tabs = (formats.len() > 1).then(|| {
                        crate::home_ui::seg("component-large-format")
                            .focus_on_press(&self.components.dialog)
                            .children(formats.iter().map(|(id, _, _)| {
                                let pick = id.clone();
                                crate::home_ui::seg_item(
                                    format!("component-large-format:{id}"),
                                    crate::home_ui::format_label(id),
                                    *id == current,
                                )
                                .font_family(theme::MONO)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if let Some(p) = this.components.player.as_mut() {
                                            p.format = pick.clone();
                                        }
                                        cx.notify();
                                    },
                                ))
                            }))
                    });
                    grounds = Some(self.ground_picker(&self.components.dialog, cx));
                    let ground = self.components.ground;
                    let seek = self.seek_bar("component-large-seek", t, d, cx);
                    div()
                        .flex_none()
                        .w(px(shown_w))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .id("component-large-picture")
                                .relative()
                                .child(crate::debug_control::target("component-large-picture"))
                                .w(px(shown_w))
                                .h(px(shown_h))
                                .rounded(px(10.))
                                .child(ground.fill_under(10., 12.))
                                .children(image.map(|img| {
                                    gpui::img(img)
                                        .w(px(shown_w))
                                        .h(px(shown_h))
                                        .rounded(px(10.))
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(p) = this.components.player.as_mut() {
                                        p.playing = !p.playing;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    theme::command_button(
                                        "component-large-play",
                                        if playing {
                                            "pause-filled"
                                        } else {
                                            "play-filled"
                                        },
                                        if playing { "Pause" } else { "Play" },
                                        &crate::commands::TogglePlay,
                                        true,
                                        cx,
                                    )
                                    .relative()
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            if let Some(p) = this.components.player.as_mut() {
                                                p.playing = !p.playing;
                                            }
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(seek)
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(theme::MONO)
                                        .text_size(px(12.))
                                        .text_color(theme::muted())
                                        .child(format!(
                                            "{} / {}",
                                            crate::presentation::clock(t),
                                            crate::presentation::clock(d)
                                        )),
                                ),
                        )
                        .into_any_element()
                }
                // Its document could not be read.
                None => div()
                    .w(px(room_w.min(480.)))
                    .h(px(room_h.min(320.)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .bg(theme::card())
                    .child(note(
                        "This component cannot be played: its document does not read",
                    ))
                    .into_any_element(),
            },
            // A skill: its text, scrolled in the room the picture would take.
            (None, text) => div()
                .id("item-view-text")
                .relative()
                .child(crate::debug_control::target("item-view-text"))
                .w(px(room_w.min(560.)))
                .h(px(room_h))
                .overflow_y_scroll()
                .px(px(16.))
                .py(px(14.))
                .rounded(px(10.))
                .bg(theme::card())
                .text_size(px(12.5))
                .line_height(px(18.))
                .text_color(theme::fg2())
                .child(crate::markdown::render(
                    text.unwrap_or_default(),
                    None,
                    None,
                ))
                .into_any_element(),
        };
        let panel = div()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(14.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            // A press inside is not one beside it (which closes).
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_baseline()
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .lines(1, 20.)
                                    .children(name),
                            )
                            .children(counter.map(|c| {
                                div()
                                    .flex_none()
                                    .font_family(theme::MONO)
                                    .text_size(px(11.5))
                                    .text_color(theme::muted())
                                    .child(c)
                            })),
                    )
                    .children(tabs)
                    .children(grounds)
                    .child(
                        theme::icon_button("component-large-close", "x", "Close (Esc)", true)
                            .relative()
                            .on_click(cx.listener(move |this, _, _, cx| close(this, cx))),
                    ),
            )
            .child(
                div().flex().items_start().gap(px(16.)).child(main).child(
                    div()
                        .id("item-view-side")
                        .relative()
                        .child(crate::debug_control::target("item-view-side"))
                        .flex_none()
                        .w(px(SIDE_W))
                        .max_h(px(room_h + 40.))
                        .overflow_y_scroll()
                        .child(side),
                ),
            );
        let (prev, next) = arrows.unzip();
        let home = cx.entity().downgrade();
        let close_on_dismiss = move |_: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = home.update(cx, |this, cx| close(this, cx));
        };
        // The arrows beside the panel are not in a popup of the dialog: a press between them
        // and the panel is one beside it, which closes it.
        crate::dialog::modal(
            true,
            label,
            &self.components.dialog,
            window,
            cx,
            close_on_dismiss,
            |dialog| {
                dialog.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .children(prev)
                        .child(panel)
                        .children(next),
                )
            },
        )
    }

    /// What there is to know and do about a component of the workspace, beside it in the
    /// item view: where it shows, what the agent reads, its variables, the library's newer
    /// version, remove.
    fn component_info(
        &mut self,
        w: &Workspace,
        c: &motioon_model::workspace::Component,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let doc = motioon_model::workspace::read_component(c).ok();
        let behind = library::update_for(w, ItemKind::Component, &c.id);
        let used = self.project_infos(cx).len();
        let vars = doc
            .as_ref()
            .map(|d| d.variables.clone())
            .unwrap_or_default();
        let id = c.id.clone();
        let update = behind.map(|i| {
            let tag = i.tag();
            let target = format!("ws-component-update:{}", c.id);
            let button = crate::home_ui::control(
                crate::home_ui::answer_area(target.clone(), "Apply the update", true),
                self,
                window,
                cx,
                ("Components", target, "Apply the update", None),
                move |this, _, cx| {
                    this.fork_item(&tag);
                    cx.notify();
                },
            );
            (i, button)
        });
        let remove_target = format!("ws-component-remove:{}", c.id);
        let remove = crate::home_ui::control(
            crate::home_ui::answer_area(remove_target.clone(), "Remove from the workspace", false),
            self,
            window,
            cx,
            (
                "Components",
                remove_target,
                "Remove from the workspace",
                None,
            ),
            move |this, window, cx| {
                let id = id.clone();
                this.change_workspace("Remove component", move |w| {
                    w.components.retain(|c| c.id != id);
                    Ok(())
                });
                // It is gone: the view closes, the keys back on the page.
                this.components.big = false;
                window.focus(&this.focus, cx);
                cx.notify();
            },
        );
        let origin = crate::presentation::capitalize(&c.origin());
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(note(format!("For every project · {used} here · {origin}")))
            .when(!c.about.is_empty(), |d| {
                d.child(info_block("What the agent reads", c.about.clone()))
            })
            .when(!vars.is_empty(), |d| d.child(variables(&vars, "Variables")))
            .children(update.map(|(i, button)| {
                div()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded(px(8.))
                    .bg(theme::warn_bg())
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::warn())
                            .child(format!("The library has {}", i.tag())),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(theme::fg2())
                            .child(i.about),
                    )
                    .child(div().flex().child(button))
            }))
            .child(div().flex().child(remove))
            .into_any_element()
    }

    /// A page of the components, skills or the library: its title row, then the page.
    fn library_page(
        &mut self,
        heading: &'static str,
        sub: &'static str,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let undo = self.workspace_undo_label();
        div()
            .size_full()
            .flex()
            .flex_col()
            .pt(px(4.))
            .child(
                crate::home_ui::page_header(heading)
                    .child(note(sub).flex_1().min_w_0())
                    .when_some(undo, |d, label| {
                        d.child(
                            crate::home_ui::btn(
                                "library-undo",
                                "Undo",
                                crate::home_ui::Kind::Secondary,
                            )
                            .tooltip(theme::tooltip(format!("Undo: {label}")))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.undo_workspace();
                                cx.notify();
                            })),
                        )
                    }),
            )
            .children(self.error.clone().map(|e| {
                div()
                    .px(px(24.))
                    .pb(px(8.))
                    .text_size(px(12.))
                    .text_color(theme::danger_text())
                    .child(e)
            }))
            .child(div().flex_1().min_h_0().child({
                let page = div().px(px(24.)).pb(px(16.)).child(body);
                match heading {
                    "Components" => crate::home_ui::scrolling_with(
                        heading_id(heading),
                        &self.components.scroll,
                        page,
                    ),
                    "Skills" => crate::home_ui::scrolling_with(
                        heading_id(heading),
                        &self.skills.scroll,
                        page,
                    ),
                    _ => crate::home_ui::scrolling(heading_id(heading), page),
                }
            }))
            .into_any_element()
    }

    // ---- Skills ----

    pub(crate) fn skills_tab(
        &mut self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.current() else {
            return div().into_any_element();
        };
        let dir = entry.path.clone();
        let Some(w) = entry.workspace.clone() else {
            return div().into_any_element();
        };
        let chosen = self
            .skills
            .open
            .clone()
            .filter(|id| w.skills.iter().any(|s| &s.id == id))
            .or_else(|| w.skills.first().map(|s| s.id.clone()));
        // Which storyboards follow each skill.
        let followed: Vec<(String, String)> = motioon_model::workspace::projects(&dir)
            .iter()
            .filter_map(|p| {
                let story =
                    motioon_model::storyboard::read(&motioon_model::bundle::project_file(p))
                        .ok()?;
                let skill = motioon_model::storyboard::skill(&story)?;
                Some((skill, crate::home_data::ProjectInfo::read(p, None).name))
            })
            .collect();
        let mut list = div()
            .flex_grow(1.)
            .flex_basis(px(280.))
            .max_w(px(320.))
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(12.));
        for s in &w.skills {
            let on = chosen.as_deref() == Some(s.id.as_str());
            let about = library::frontmatter(&s.text, "description").unwrap_or_default();
            let behind = library::update_for(&w, ItemKind::Skill, &s.id).is_some();
            let uses = followed.iter().filter(|(k, _)| *k == s.id).count();
            let origin = format!(
                "{} · {}",
                crate::presentation::capitalize(&s.origin()),
                crate::theme::count(uses, "storyboard")
            );
            // Its mechanical part, a script the agent runs (`use_generator` "skill:<id>").
            let origin = if s.generator.trim().is_empty() {
                origin
            } else {
                format!("{origin} · with a generator")
            };
            let id = s.id.clone();
            let card = skill_card(&s.id, about, origin, behind, on);
            list = list.child(crate::home_ui::control(
                card,
                self,
                window,
                cx,
                (
                    "Skills",
                    format!("ws-skill:{}", s.id),
                    s.id.clone(),
                    Some(on),
                ),
                move |this, _, cx| {
                    this.skills.open = Some(id.clone());
                    cx.notify();
                },
            ));
        }
        // The video made last, to learn from (none made: the agent asks how it is done here).
        let latest = self
            .project_infos(cx)
            .into_iter()
            .find(|i| i.state == crate::home_data::State::Ready)
            .map(|i| i.name);
        // The button names what it does: the agent writes from the video finished last.
        let (teach_title, teach_text, teach_btn) = match &latest {
            Some(name) => (
                "Teach it from a video you liked",
                "The agent writes down how the video was made: the scene order, the pacing, the components, what you corrected.",
                format!("Write it from “{name}”"),
            ),
            None => (
                "Write down how you like videos made",
                "No video is finished here yet. The agent can ask how you like a kind of video made and write that down, or fork a skill from the app library.",
                "Write one with the agent".to_string(),
            ),
        };
        list = list.child(
            div()
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(12.))
                .border_1()
                .border_dashed()
                .border_color(theme::control_border())
                .child(title(teach_title))
                .child(div().text_size(px(11.5)).line_height(px(16.)).text_color(theme::muted()).child(teach_text))
                .child(div().flex().child(crate::home_ui::answer_btn("ws-skill-teach", teach_btn, false).on_click(cx.listener(move |this, _, _, cx| {
                    let ask = match &latest {
                        Some(name) => format!("Write a skill (write_skill) from how {name} was made: its scene order, pacing, components and what I corrected. Ask me first if another project fits better."),
                        None => "Help me write a skill for this workspace: ask me which kind of video we make often and how we like it made, then write it with write_skill.".to_string(),
                    };
                    this.ws_send(ask, cx);
                    this.bar.sheet = crate::agent_bar::Sheet::Open;
                    cx.notify();
                })))),
        );
        let detail = chosen
            .and_then(|id| w.skills.iter().find(|s| s.id == id).cloned())
            .map(|s| {
                let file = dir
                    .join(motioon_model::bundle::SKILLS_DIR)
                    .join(&s.id)
                    .join(motioon_model::bundle::SKILL_FILE);
                let behind = library::update_for(&w, ItemKind::Skill, &s.id);
                let name = library::frontmatter(&s.text, "name").unwrap_or_else(|| s.id.clone());
                let about = library::frontmatter(&s.text, "description").unwrap_or_default();
                let followers: Vec<String> = followed
                    .iter()
                    .filter(|(k, _)| *k == s.id)
                    .map(|(_, n)| n.clone())
                    .collect();
                let id = s.id.clone();
                div()
                    .flex_grow(1.)
                    .flex_basis(px(520.))
                    .min_w_0()
                    .px(px(20.))
                    .py(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .rounded(px(12.))
                    .bg(theme::surface())
                    .border_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .font_family(theme::MONO)
                                    .text_size(px(11.5))
                                    .text_color(theme::muted())
                                    .child(format!("skills/{}/SKILL.md", s.id)),
                            )
                            .child(div().flex_1())
                            .child(
                                crate::home_ui::answer_btn(
                                    format!("ws-skill-edit:{}", s.id),
                                    "Edit the text…",
                                    false,
                                )
                                .on_click(move |_, _, _| {
                                    let _ = std::process::Command::new("open")
                                        .arg("-t")
                                        .arg(&file)
                                        .spawn();
                                }),
                            )
                            .child(
                                crate::home_ui::answer_btn(
                                    format!("ws-skill-remove:{}", s.id),
                                    "Remove",
                                    false,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        let id = id.clone();
                                        this.change_workspace("Remove skill", move |w| {
                                            w.skills.retain(|s| s.id != id);
                                            Ok(())
                                        });
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .line_height(px(24.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name),
                            )
                            .when(!about.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.5))
                                        .line_height(px(18.))
                                        .text_color(theme::fg2())
                                        .child(about),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(20.))
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .flex_basis(px(280.))
                                    .min_w_0()
                                    .text_size(px(12.5))
                                    .line_height(px(18.))
                                    .text_color(theme::fg2())
                                    .child(crate::markdown::render(
                                        skill_body(&s.text),
                                        None,
                                        None,
                                    )),
                            )
                            .child(
                                div()
                                    .flex_grow(1.)
                                    .flex_basis(px(200.))
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(14.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .child(title("Followed by"))
                                            .children(
                                                followers.iter().map(|n| {
                                                    div().text_size(px(12.)).child(n.clone())
                                                }),
                                            )
                                            .when(followers.is_empty(), |d| {
                                                d.child(note("No storyboard names it yet."))
                                            }),
                                    )
                                    .children(behind.map(|i| {
                                        let tag = i.tag();
                                        div()
                                            .p(px(10.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(8.))
                                            .rounded(px(8.))
                                            .bg(theme::warn_bg())
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::warn())
                                                    .child(format!("The library has {}", i.tag())),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .line_height(px(16.))
                                                    .text_color(theme::fg2())
                                                    .child(i.about),
                                            )
                                            .child(
                                                div().flex().child(
                                                    crate::home_ui::answer_btn(
                                                        format!("ws-skill-update:{}", s.id),
                                                        "Apply the update",
                                                        true,
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.fork_item(&tag);
                                                        cx.notify();
                                                    })),
                                                ),
                                            )
                                    })),
                            ),
                    )
                    .into_any_element()
            });
        let body = div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(16.))
            .child(list)
            .children(detail)
            .into_any_element();
        self.library_page(
            "Skills",
            "Ways of working the agent follows. Plain markdown, readable by any agent",
            body,
            cx,
        )
    }

    // ---- Library ----

    /// The App library's items the page shows, under its filter.
    fn library_items(&self, w: &Workspace) -> Vec<library::Item> {
        let show = self.library.filter;
        library::items()
            .into_iter()
            .filter(|i| show.shows(w, i))
            .collect()
    }

    pub(crate) fn library_tab(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(w) = self.current().and_then(|e| e.workspace.clone()) else {
            return div().into_any_element();
        };
        let dir = self.current().map(|e| e.path.clone()).unwrap_or_default();
        let show = self.library.filter;
        let items = self.library_items(&w);
        let filters = div().flex().flex_wrap().items_center().gap(px(6.)).children(LibraryFilter::ALL.into_iter().enumerate().map(|(n, filter)| {
            let on = show == filter;
            let label = filter.label();
            crate::home_ui::pressable(SharedString::from(format!("library-show:{n}")), SharedString::from(label))
                .selected(on)
                .px(px(10.))
                .py(px(3.))
                .rounded(px(6.))
                .text_size(px(11.5))
                .line_height(px(17.))
                .font_weight(FontWeight::MEDIUM)
                .when(on, |d| d.bg(theme::selected()).text_color(theme::fg()))
                .when(!on, |d| d.text_color(theme::muted()).hover(|s| s.bg(theme::hover())))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.library.filter = filter;
                    cx.notify();
                }))
        }))
        .child(div().ml(px(6.)).text_size(px(11.5)).text_color(theme::muted()).child("A fork is a copy in the workspace. Updates are never applied by themselves."));
        // The one open in the item view: chosen, or the first shown.
        let open = self
            .library
            .open
            .clone()
            .filter(|id| items.iter().any(|i| i.id == id))
            .or_else(|| items.first().map(|i| i.id.to_string()));
        let mut cards: Vec<AnyElement> = Vec::new();
        for item in items.clone() {
            let state = library::fork_state(&w, &item);
            let on = open.as_deref() == Some(item.id);
            let still = (item.kind == ItemKind::Component).then(|| {
                self.components.stills.of(
                    &dir,
                    &w,
                    &format!("library:{}", item.id),
                    item.text,
                    192,
                    cx,
                )
            });
            let tag = item.tag();
            let (label, note_text) = match state {
                library::ForkState::NotForked => (Some("Fork".to_string()), String::new()),
                library::ForkState::Behind(v) => (
                    Some(format!("Update to v{}", item.version)),
                    format!("Yours is v{v}"),
                ),
                library::ForkState::Current => (None, "In the workspace".into()),
            };
            let picture = if let Some(Still::Drawn(Some(img))) = still {
                // The component itself, whole, as high as the box.
                let s = img.size(0);
                let w = 96. * s.width.0 as f32 / s.height.0.max(1) as f32;
                div()
                    .h(px(96.))
                    .flex()
                    .justify_center()
                    .overflow_hidden()
                    .bg(theme::card())
                    .child(
                        div()
                            .relative()
                            .w(px(w))
                            .h(px(96.))
                            .child(self.components.ground.fill_under(0., 6.))
                            .child(gpui::img(img).w(px(w)).h(px(96.))),
                    )
            } else if let Some(Still::Drawing) = still {
                div().h(px(96.)).bg(theme::card())
            } else if item.kind == ItemKind::Component {
                self.component_sample(item.id, item.name, 96.)
            } else {
                div()
                    .h(px(96.))
                    .p(px(12.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(theme::card())
                    .child(theme::icon("tab-skills", 22.).text_color(theme::muted()))
            };
            let id = item.id.to_string();
            let fork = label.map(|label| {
                fork_button(
                    item.id,
                    label,
                    cx.listener(move |this, _, _, cx| {
                        this.fork_item(&tag);
                        cx.notify();
                    }),
                )
                .into_any_element()
            });
            let card = library_card(
                &LibraryCard {
                    id: item.id.to_string(),
                    name: item.name.to_string(),
                    skill: item.kind == ItemKind::Skill,
                    kind_version: format!("{} · v{}", item.kind.label(), item.version),
                    about: item.about.to_string(),
                    note: note_text,
                    current: state == library::ForkState::Current,
                    on,
                },
                (item.kind != ItemKind::Skill).then(|| picture.into_any_element()),
                fork,
            );
            cards.push(
                crate::home_ui::control(
                    card,
                    self,
                    window,
                    cx,
                    (
                        "App library",
                        format!("library:{}", item.id),
                        item.name.to_string(),
                        Some(on),
                    ),
                    move |this, window, cx| {
                        this.open_item_view(&format!("library:{id}"), window, cx);
                        cx.notify();
                    },
                )
                .into_any_element(),
            );
        }
        let grid = crate::home_ui::columns(3, 16., cards).mb(px(-16.));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(filters)
            .when(show == LibraryFilter::Updates && items.is_empty(), |d| {
                d.child(note("No updates are available for this workspace."))
            })
            .child(grid)
            .into_any_element();
        let page = self.library_page(
            "App library",
            "Ships with motioon. Shown here in the brand's colors and type",
            body,
            cx,
        );
        let big = self.item_view(window, cx);
        div()
            .relative()
            .size_full()
            .child(page)
            .children(big)
            .into_any_element()
    }

    /// What there is to know and do about an App library item, beside it in the item view:
    /// its kind and version, what it is for, a component's variables, and taking it into
    /// the workspace.
    fn library_info(
        &mut self,
        w: &Workspace,
        item: &library::Item,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = library::fork_state(w, item);
        let tag = item.tag();
        let (label, note_text) = match state {
            library::ForkState::NotForked => {
                (Some("Fork into the workspace".to_string()), String::new())
            }
            library::ForkState::Behind(v) => (
                Some(format!("Update to v{}", item.version)),
                format!("Yours is v{v}"),
            ),
            library::ForkState::Current => (None, "In the workspace".to_string()),
        };
        let fork = label.map(|label| {
            let target = format!("library-detail-fork:{}", item.id);
            crate::home_ui::control(
                crate::home_ui::answer_area(target.clone(), label.clone(), true),
                self,
                window,
                cx,
                ("App library", target, label, None),
                move |this, _, cx| {
                    this.fork_item(&tag);
                    cx.notify();
                },
            )
        });
        let vars = if item.kind == ItemKind::Component {
            serde_json::from_str::<motioon_model::Project>(item.text)
                .map(|d| d.variables)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(note(format!("{} · v{}", item.kind.label(), item.version)))
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(theme::fg2())
                    .child(item.about),
            )
            .when(!vars.is_empty(), |d| {
                d.child(variables(&vars, "Variables, set in each video"))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .children(fork)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(if state == library::ForkState::Current {
                                theme::success()
                            } else {
                                theme::muted()
                            })
                            .child(note_text),
                    ),
            )
            .into_any_element()
    }
}

// ---- The Components, Skills and library pages' pieces ----
//
// What the cards are drawn with, apart from the start window's state: the pages give them what
// they show and do; the component gallery shows them.

/// The height of a row of component cards, the gap under a card included.
pub(crate) const COMPONENT_ROW: f32 = 224.;

/// The group a component card's hover is known by (its preview button shows on it).
pub(crate) fn component_group(id: &str) -> SharedString {
    SharedString::from(format!("component-card-{id}"))
}

/// The group a library card's hover is known by.
pub(crate) fn library_group(id: &str) -> SharedString {
    SharedString::from(format!("library-card-{id}"))
}

/// A component drawn the way it would look on the brand (`w`) when no still of it is drawn:
/// a lower third, a button, or its name as a title, by what its id says it is.
pub(crate) fn component_sample(
    w: Option<&Workspace>,
    id: &str,
    name: &str,
    height: f32,
) -> gpui::Div {
    let (ground, family, primary, on_primary) = match w {
        Some(w) => {
            let (g, _, f) = crate::home_data::brand_look(&w.design_system);
            let (p, ink) = crate::home_data::brand_mark(&w.design_system);
            (g, f, p, ink)
        }
        None => (theme::raised(), None, theme::accent(), theme::on_accent()),
    };
    let ink = crate::theme::ink_on(ground);
    let id = id.to_lowercase();
    let face =
        |d: gpui::Div| d.when_some(family.clone(), |d, f| d.font_family(SharedString::from(f)));
    let base = div().h(px(height)).p(px(12.)).flex().bg(ground);
    if id.contains("lower") || id.contains("name") {
        base.items_end().justify_start().child(
            face(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(4.))
                    .bg(ink)
                    .text_color(ground)
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD),
            )
            .child("Guest name"),
        )
    } else if id.contains("cta") || id.contains("button") || id.contains("end") {
        base.items_center().justify_center().child(
            face(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .rounded_full()
                    .bg(primary)
                    .text_color(on_primary)
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD),
            )
            .child("Join the beta"),
        )
    } else {
        base.items_center().justify_center().child(
            face(
                div()
                    .text_color(ink)
                    .text_size(px(18.))
                    .font_weight(FontWeight::BOLD)
                    .lines(2, 22.),
            )
            .child(name.to_string()),
        )
    }
}

/// What a component's card shows.
#[derive(Clone, Debug)]
pub(crate) struct ComponentCard {
    pub id: String,
    pub name: String,
    /// Its length and variables ("4.0s · 2 variables").
    pub facts: String,
    /// Where it came from ("Forked from lower-third@2", "Made in the workspace").
    pub origin: String,
    /// The library has a newer version: "Update".
    pub behind: bool,
    /// The one open in the item view.
    pub on: bool,
}

/// A component of the workspace on the Components page: its `picture` (a still, or a
/// sample) and what `card` says. The page makes it a control that opens it in the item view.
pub(crate) fn component_card(
    card: &ComponentCard,
    picture: AnyElement,
) -> gpui::Stateful<gpui::Div> {
    let id = &card.id;
    div()
        .id(SharedString::from(format!("component-{id}")))
        .group(component_group(id))
        .relative()
        .child(crate::debug_control::target(format!("ws-component:{id}")))
        .h(px(COMPONENT_ROW - 16.))
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(px(12.))
        // Not clipped: the focus ring is drawn outside the card; the picture clips its own corners.
        .bg(theme::surface())
        .border_1()
        .border_color(if card.on {
            theme::accent()
        } else {
            theme::border()
        })
        .hover(|s| s.border_color(theme::control_border()))
        .child(picture)
        .child(
            div()
                .pt(px(12.))
                .px(px(14.))
                .pb(px(14.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .lines(1, 18.)
                                .child(card.name.clone()),
                        )
                        .when(card.behind, |d| {
                            d.child(theme::badge("Update", theme::warn(), theme::warn_bg()))
                        }),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child(card.facts.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme::faint())
                        .lines(1, 16.)
                        .child(card.origin.clone()),
                ),
        )
}

/// A skill of the workspace on the Skills page: its id, what it is `about`, where it came
/// from and how many storyboards follow it (`origin`), "Update" when `behind`; `on`: the one
/// open beside the list.
pub(crate) fn skill_card(
    id: &str,
    about: String,
    origin: String,
    behind: bool,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(format!("skill-{id}")))
        .relative()
        .child(crate::debug_control::target(format!("ws-skill:{id}")))
        .px(px(14.))
        .py(px(12.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .rounded(px(12.))
        .bg(theme::surface())
        .border_1()
        .border_color(if on { theme::accent() } else { theme::border() })
        .hover(|st| st.border_color(theme::control_border()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .font_family(theme::MONO)
                        .text_size(px(12.5))
                        .child(id.to_string()),
                )
                .when(behind, |d| {
                    d.child(theme::badge("Update", theme::warn(), theme::warn_bg()))
                }),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::fg2())
                .lines(3, 17.)
                .child(about),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(theme::muted())
                .child(origin),
        )
}

/// What a card of the app library shows.
#[derive(Clone, Debug)]
pub(crate) struct LibraryCard {
    pub id: String,
    pub name: String,
    /// A skill (no picture, its mark before its name), else a component.
    pub skill: bool,
    /// Its kind and version ("Component · v2").
    pub kind_version: String,
    pub about: String,
    /// Where the workspace's copy is ("Yours is v1", "In the workspace").
    pub note: String,
    /// The workspace has its newest version.
    pub current: bool,
    /// The one open in the item view.
    pub on: bool,
}

/// A card of the app library: a component's `picture`, or a skill's mark, its name, kind
/// and version, what it is about, and `fork` (Fork, Update) with where the workspace's copy
/// is. The page makes it a control that opens it in the item view.
pub(crate) fn library_card(
    card: &LibraryCard,
    picture: Option<AnyElement>,
    fork: Option<AnyElement>,
) -> gpui::Stateful<gpui::Div> {
    let id = &card.id;
    div()
        .id(SharedString::from(format!("library-{id}")))
        .group(library_group(id))
        .relative()
        .child(crate::debug_control::target(format!("library:{id}")))
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(px(12.))
        // Not clipped: the focus ring is drawn outside the card.
        .bg(theme::surface())
        .border_1()
        .border_color(if card.on {
            theme::accent()
        } else {
            theme::border()
        })
        .hover(|s| s.border_color(theme::control_border()))
        .children(picture.map(|p| div().rounded_t(px(11.)).overflow_hidden().child(p)))
        .child(
            div()
                .pt(px(12.))
                .px(px(14.))
                .pb(px(14.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .truncate()
                                // Its name, as the workspace's own cards and the detail
                                // view show it (the id is the agent's word).
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .when(card.skill, |d| {
                                    d.child(
                                        theme::icon("tab-skills", 15.)
                                            .text_color(theme::accent_text()),
                                    )
                                })
                                .child(card.name.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(theme::muted())
                                .child(card.kind_version.clone()),
                        ),
                )
                .child(
                    div()
                        .min_h(px(32.))
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(theme::muted())
                        .lines(2, 16.)
                        .child(card.about.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .children(fork)
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(if card.current {
                                    theme::success()
                                } else {
                                    theme::muted()
                                })
                                .child(card.note.clone()),
                        ),
                ),
        )
}

/// A library card's command (Fork, Update to v2): framed, not filled, a card's own command
/// is not the page's one default. A press on it is not also one on the card.
pub(crate) fn fork_button(
    id: &str,
    label: String,
    on_press: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui_kit::base::Button {
    crate::home_ui::pressable(
        SharedString::from(format!("library-fork:{id}")),
        SharedString::from(label.clone()),
    )
    .h(px(26.))
    .px(px(12.))
    .flex()
    .items_center()
    .rounded(px(6.))
    .text_size(px(11.5))
    .font_weight(FontWeight::MEDIUM)
    .border_1()
    .border_color(theme::control_border())
    .child(label)
    .on_click(move |event, window, cx| {
        cx.stop_propagation();
        on_press(event, window, cx);
    })
}

/// A labelled block of text in an item view's side ("What the agent reads").
fn info_block(label: &'static str, text: String) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(note(label))
        .child(
            div()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(theme::card())
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(theme::fg2())
                .child(text),
        )
}

/// A component's variables in an item view's side: each id and its value.
fn variables(vars: &[motioon_model::Variable], label: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(note(label))
        .children(vars.iter().map(|v| {
            div()
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(8.))
                .bg(theme::card())
                .text_size(px(12.))
                .child(
                    div()
                        .w(px(96.))
                        .flex_none()
                        .lines(1, 16.)
                        .text_color(theme::muted())
                        .child(v.id.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .lines(1, 16.)
                        .child(match v.value.to_json() {
                            serde_json::Value::String(t) => t,
                            other => other.to_string(),
                        }),
                )
        }))
}

/// The scroll id of a library page.
fn heading_id(heading: &'static str) -> &'static str {
    match heading {
        "Components" => "components",
        "Skills" => "skills",
        _ => "library",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_body_is_its_text_without_the_frontmatter() {
        assert_eq!(skill_body("---\nname: a\n---\n\nBody.\n"), "Body.\n");
    }
}
