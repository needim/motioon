//! The start screen's "Design system" tab: the chosen workspace's colors, type roles and
//! guidelines, changed in place. Every change is a workspace command (`WorkspaceSession`), so
//! it is undone and saved like the agent's `set_design_system`, and every project of the
//! workspace follows it.

use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use motioon_model::naming::{SlugStyle, slug};
use motioon_model::workspace::{WorkspaceCommand, WorkspaceSession};
use motioon_model::{Brand, BrandColor, BrandFont};

use crate::focus::KitField as _;
use crate::home::Home;
use crate::home_ui::Lines;
use crate::theme;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::Textarea;

/// How a value edited in place is drawn: its text size, its line height and how many lines
/// it shows. The box it is typed into takes the same, so nothing moves when editing starts.
#[derive(Clone, Copy)]
pub(crate) struct InlineLook {
    pub size: f32,
    pub line_h: f32,
    pub lines: usize,
}

#[derive(Clone, Copy)]
enum DesignItem {
    Color,
    Font,
}

/// What the Brand page holds while the window is open.
pub(crate) struct BrandPage {
    /// The design system value being typed, and the box it is typed in.
    pub(crate) edit: Option<Field>,
    pub(crate) edit_input: crate::kit_field::EditBox,
    /// The guidelines' text box, and the workspace its text was read from.
    pub(crate) guidelines: gpui::Entity<gpui_kit::component::input::TextareaState>,
    pub(crate) guidelines_of: Option<std::path::PathBuf>,
    pub(crate) guidelines_loaded: String,
    pub(crate) reason: Option<&'static str>,
    pub(crate) guidelines_drafts: std::collections::HashMap<std::path::PathBuf, String>,
    /// The logo whose menu is open, and the logo files dragged over the window would be
    /// dropped on.
    pub(crate) logo_menu: Option<crate::home_logo::LogoSlot>,
    pub(crate) logo_drop: Option<crate::home_logo::LogoSlot>,
    pub(crate) scroll: gpui::ScrollHandle,
}

impl BrandPage {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Home>) -> Self {
        BrandPage {
            edit: None,
            edit_input: crate::kit_field::EditBox::new("", window, cx),
            // A text of several lines with a Save button of its own: Enter starts a new line.
            guidelines: cx.new(|cx| {
                gpui_kit::component::input::TextareaState::new(window, cx).placeholder(
                    "Voice and tone, words to use and avoid, what never to do, how the logo is used",
                )
            }),
            guidelines_of: None,
            guidelines_loaded: String::new(),
            reason: None,
            guidelines_drafts: std::collections::HashMap::new(),
            logo_menu: None,
            logo_drop: None,
            scroll: Default::default(),
        }
    }
}

/// The value being typed in the design system tab.
#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    ColorName(String),
    ColorValue(String),
    FontFamily(String),
    FontWeight(String),
    /// A type role's size, px at a 1080 px shorter side (empty: none).
    FontSize(String),
    /// A new color, by name.
    NewColor,
    /// A new type role, by name (heading, body…).
    NewFont,
    /// A motion or sound token, by name ("easing", "enter", "pop", "loudness"…).
    Token(&'static str),
    /// What is in a file of the workspace's media, and its tags.
    MediaDescription(String),
    MediaTags(String),
    /// The open project's name, and the shown workspace's.
    ProjectName,
    WorkspaceName,
}

impl Home {
    /// What Undo in the workspace would take back.
    pub(crate) fn workspace_undo_label(&mut self) -> Option<String> {
        self.workspace_session()
            .and_then(|s| s.undo_label().map(str::to_string))
    }

    pub(crate) fn undo_workspace(&mut self) {
        self.step_workspace_history(false);
    }

    /// Undo (or redo) the workspace's last change, and show the workspace as it is then.
    fn step_workspace_history(&mut self, redo: bool) {
        if let Some(s) = self.workspace_session() {
            if redo {
                s.redo();
            } else {
                s.undo();
            }
        }
        if self.brand.guidelines_of.as_ref() == self.workspace_path().as_ref() {
            self.brand.guidelines_of = None;
        }
        self.reload();
    }

    /// Undo / Redo (⌘Z, ⇧⌘Z, the Edit menu): the history of the page in front, the
    /// storyboard of an open project or the workspace's. Text fields keep their own.
    pub(crate) fn history_key(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.window_keys_free(window, cx) {
            cx.propagate();
            return;
        }
        if self.project.is_some() {
            if !self.step_storyboard_history(redo, cx) {
                cx.propagate();
            }
        } else if matches!(self.screen, crate::home::Screen::Workspace(_)) {
            self.step_workspace_history(redo);
        } else {
            cx.propagate();
        }
    }

    pub(crate) fn undo_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_key(false, window, cx);
    }

    pub(crate) fn redo_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_key(true, window, cx);
    }

    /// The chosen workspace, open for changes.
    pub(crate) fn workspace_session(&mut self) -> Option<&mut WorkspaceSession> {
        let path = self.workspace_path()?;
        if self.session.as_ref().is_none_or(|s| s.dir() != path) {
            self.retain_workspace_session();
            self.session = self
                .workspace_sessions
                .remove(&path)
                .or_else(|| WorkspaceSession::open(&path).ok());
        }
        if let Some(session) = self.session.as_mut() {
            match session.refresh() {
                Ok(true) => self.reload(),
                Ok(false) => {}
                Err(error) => {
                    self.error = Some(error);
                    return None;
                }
            }
        }
        self.session.as_mut()
    }

    pub(crate) fn workspace_path(&self) -> Option<std::path::PathBuf> {
        let path = &self.entries.get(self.selected)?.path;
        Some(crate::running::canonical(path))
    }

    pub(crate) fn retain_workspace_session(&mut self) {
        if let Some(session) = self.session.take() {
            self.workspace_sessions
                .insert(session.dir().to_path_buf(), session);
        }
    }

    /// Applies a change to the chosen workspace's design system, as one undo step.
    fn change_design(
        &mut self,
        label: &str,
        change: impl FnOnce(&mut Brand) -> Result<(), String>,
    ) {
        let Some(session) = self.workspace_session() else {
            return;
        };
        let mut brand = session.workspace().design_system.clone();
        if let Err(e) = change(&mut brand) {
            self.error = Some(e);
            return;
        }
        self.edit_workspace(label, vec![WorkspaceCommand::SetDesignSystem { brand }]);
    }

    /// Runs `commands` on the chosen workspace as one undo step (`home::run`: a refusal is
    /// the page's error line). `false` when refused or there is no workspace to change.
    pub(crate) fn edit_workspace(&mut self, label: &str, commands: Vec<WorkspaceCommand>) -> bool {
        if self.workspace_session().is_none() {
            return false;
        }
        let done = self
            .session
            .as_mut()
            .is_some_and(|s| crate::home::run(s, label, commands, &mut self.error));
        self.reload();
        done
    }

    /// Applies a change to the chosen workspace's motion, sound or media, as one undo step.
    /// Whether it was made (a refusal is in the page's line).
    pub(crate) fn change_workspace(
        &mut self,
        label: &str,
        change: impl FnOnce(&mut motioon_model::workspace::Workspace) -> Result<(), String>,
    ) -> bool {
        let Some(session) = self.workspace_session() else {
            return false;
        };
        let mut w = session.workspace().clone();
        if let Err(e) = change(&mut w) {
            self.error = Some(e);
            return false;
        }
        let commands = vec![
            WorkspaceCommand::SetInfo { info: w.info() },
            WorkspaceCommand::SetMotion { motion: w.motion },
            WorkspaceCommand::SetGenerators {
                generators: w.generators,
            },
            WorkspaceCommand::SetSound { sound: w.sound },
            WorkspaceCommand::SetMedia { media: w.media },
            WorkspaceCommand::SetComponents {
                components: w.components,
            },
            WorkspaceCommand::SetSkills { skills: w.skills },
            WorkspaceCommand::SetLogo { logo: w.logo },
            WorkspaceCommand::SetCaptions {
                captions: w.captions,
            },
        ];
        self.edit_workspace(label, commands)
    }

    /// Starts typing a value: the box gets the value as it is, drawn as the value was.
    pub(crate) fn begin_edit(
        &mut self,
        field: Field,
        text: String,
        look: InlineLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Another field was being edited: what was typed there is kept first.
        if self.brand.edit.as_ref().is_some_and(|f| *f != field) {
            self.commit_edit(cx);
        }
        self.brand.edit = Some(field);
        // Drawn exactly as the value was; a value shown on several lines wraps on as many while
        // it is typed.
        let look = crate::kit_field::Look {
            size: look.size,
            line_h: look.line_h,
            lines: look.lines > 1,
            flush: true,
        };
        self.brand.edit_input.open(&text, look, window, cx);
        let handle = self.brand.edit_input.focus_handle(cx);
        window.focus(&handle, cx);
        // A click elsewhere keeps what was typed, as Enter does (Esc still leaves it).
        self.edit_blur = Some(cx.on_blur(&handle, window, |this, _, cx| {
            this.edit_blur = None;
            this.commit_edit(cx);
            cx.notify();
        }));
    }

    /// Enter in the box: the typed value goes into the design system.
    pub(crate) fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.brand.edit.take() else {
            return;
        };
        let text = self.brand.edit_input.text(cx).trim().to_string();
        match field {
            Field::ProjectName => {
                if text.is_empty() {
                    self.error = Some("A project needs a name: it was left as it was".into());
                    return;
                }
                if let Some(p) = self.project.as_ref() {
                    let mut s = p.session.lock().unwrap_or_else(|e| e.into_inner());
                    if s.project().name != text {
                        let rename = vec![motioon_model::Command::SetProjectName { name: text }];
                        crate::home::run(&mut *s, "Rename project", rename, &mut self.error);
                    }
                }
                self.infos = None;
            }
            Field::WorkspaceName => {
                if text.is_empty() {
                    self.error = Some("A workspace needs a name: it was left as it was".into());
                    return;
                }
                self.change_workspace("Rename workspace", |w| {
                    w.name = text;
                    Ok(())
                });
            }
            Field::ColorName(id) => self.change_design("Color name", |b| {
                if let Some(c) = b.colors.iter_mut().find(|c| c.id == id) {
                    c.name = text;
                }
                Ok(())
            }),
            Field::ColorValue(id) => self.change_design("Color", |b| {
                let hex = if text.starts_with('#') {
                    text.clone()
                } else {
                    format!("#{text}")
                };
                let value = hex
                    .parse()
                    .map_err(|_| format!("'{text}' is not a color: write it as #rrggbb"))?;
                if let Some(c) = b.colors.iter_mut().find(|c| c.id == id) {
                    c.value = value;
                }
                Ok(())
            }),
            Field::FontFamily(id) => self.change_design("Font", |b| {
                if text.is_empty() {
                    return Err("A type role needs a family".into());
                }
                if let Some(f) = b.fonts.iter_mut().find(|f| f.id == id) {
                    f.family = text;
                }
                Ok(())
            }),
            Field::FontWeight(id) => self.change_design("Font weight", |b| {
                let w: f32 = text
                    .parse()
                    .map_err(|_| format!("'{text}' is not a weight: 100 to 900"))?;
                if !w.is_finite() {
                    return Err(format!("'{text}' is not a weight: 100 to 900"));
                }
                if let Some(f) = b.fonts.iter_mut().find(|f| f.id == id) {
                    f.weight = w.clamp(100.0, 900.0);
                }
                Ok(())
            }),
            Field::FontSize(id) => self.change_design("Type size", |b| {
                let size = if text.is_empty() {
                    None
                } else {
                    let px: f64 = text.trim_end_matches("px").trim().parse().map_err(|_| {
                        format!("'{text}' is not a size: px at a 1080 px shorter side, like 110")
                    })?;
                    if !(px > 0.0 && px <= motioon_model::TYPE_SIZE_BASE / 2.0) {
                        return Err(format!(
                            "'{text}' is not a size: more than 0 and at most 540 px"
                        ));
                    }
                    Some(px)
                };
                if let Some(f) = b.fonts.iter_mut().find(|f| f.id == id) {
                    f.size = size;
                }
                Ok(())
            }),
            Field::NewColor if !text.is_empty() => self.change_design("Add color", |b| {
                let id = slug(&text, SlugStyle::Name, "untitled");
                if b.colors.iter().any(|c| c.id == id) {
                    return Err(format!("There is already a color '{id}'"));
                }
                b.colors.push(BrandColor {
                    id,
                    name: text,
                    value: "#888888".parse().expect("color"),
                });
                Ok(())
            }),
            Field::NewFont if !text.is_empty() => self.change_design("Add type role", |b| {
                let id = slug(&text, SlugStyle::Name, "untitled");
                if b.fonts.iter().any(|f| f.id == id) {
                    return Err(format!("There is already a type role '{id}'"));
                }
                b.fonts.push(BrandFont {
                    id,
                    family: "Helvetica Neue".into(),
                    weight: 400.0,
                    italic: false,
                    size: None,
                });
                Ok(())
            }),
            Field::NewColor | Field::NewFont => {}
            Field::Token(name) => {
                self.change_workspace("Design system", |w| {
                let secs = |t: &str| -> Result<Option<f64>, String> {
                    if t.is_empty() { Ok(None) } else { t.trim_end_matches('s').trim().parse().map(Some).map_err(|_| format!("'{t}' is not a number of seconds")) }
                };
                match name {
                    role if motioon_model::motion::MotionRole::from_id(role).is_some() => {
                        if text.is_empty() {
                            w.motion.roles.remove(name);
                        } else {
                            let parsed = serde_json::from_str(&text).map_err(|_| {
                                "Enter role settings as JSON, for example {\"enter\":0.3,\"exit\":0.2}".to_string()
                            })?;
                            w.motion.roles.insert(name.into(), parsed);
                        }
                    }
                    "easing" => w.motion.easing = text,
                    "enter" => w.motion.enter = secs(&text)?,
                    "exit" => w.motion.exit = secs(&text)?,
                    "text_animation" => w.motion.text_animation = text,
                    "transition" => w.motion.transition = text,
                    "personality" => w.motion.personality = text,
                    "banned" => {
                        w.motion.banned = text
                            .split([',', ';'])
                            .map(|b| b.trim().to_string())
                            .filter(|b| !b.is_empty())
                            .collect()
                    }
                    "whoosh" => w.sound.whoosh = text,
                    "pop" => w.sound.pop = text,
                    "music" => w.sound.music = text,
                    "caption_look" => w.captions.look = text,
                    "caption_position" => w.captions.position = text,
                    "loudness" => {
                        w.sound.loudness = if text.is_empty() {
                            None
                        } else {
                            let value: f64 = text.trim_end_matches("LUFS").trim().parse().map_err(|_| format!("'{text}' is not a loudness in LUFS (like -14)"))?;
                            if !value.is_finite() {
                                return Err(format!("'{text}' is not a loudness in LUFS (like -14)"));
                            }
                            Some(value)
                        };
                    }
                    _ => {}
                }
                Ok(())
            });
            }
            Field::MediaDescription(file) => {
                self.change_workspace("Describe media", |w| {
                    if let Some(m) = w.media.iter_mut().find(|m| m.file == file) {
                        m.description = text;
                        m.auto_described = false;
                    }
                    Ok(())
                });
            }
            Field::MediaTags(file) => {
                self.change_workspace("Tag media", |w| {
                    if let Some(m) = w.media.iter_mut().find(|m| m.file == file) {
                        m.tags = text
                            .split(',')
                            .map(str::trim)
                            .filter(|t| !t.is_empty())
                            .map(str::to_string)
                            .collect();
                    }
                    Ok(())
                });
            }
        }
    }

    /// A value shown as text; a click turns it into the box, Enter applies, Esc cancels.
    pub(crate) fn editable(
        &self,
        field: Field,
        shown: String,
        edit_text: String,
        target: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.brand.edit.as_ref() == Some(&field) {
            return self.inline_box(value_frame(), target, theme::RADIUS, cx);
        }
        editable_value(target, shown)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.begin_edit(field.clone(), edit_text.clone(), VALUE_LOOK, window, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// The box a value is typed into, in place of the value: `frame` is how the value was
    /// drawn (its size, lines, padding), so the text stays where it was. The ring around it
    /// is drawn over the frame, not added to it.
    fn inline_box(
        &self,
        frame: gpui::Div,
        target: String,
        radius: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        inline_box(frame, target, radius, &self.brand.edit_input)
            // Esc leaves the value as it was, and goes on to the page (a menu it is in closes).
            .on_action(
                cx.listener(|this, _: &gpui_kit::component::input::Escape, _, cx| {
                    this.brand.edit = None;
                    cx.propagate();
                    cx.notify();
                }),
            )
            // A click outside keeps what was typed, as Enter does.
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.commit_edit(cx);
                cx.notify();
            }))
            .into_any_element()
    }

    fn remove_button(&self, id: String, kind: DesignItem, cx: &mut Context<Self>) -> AnyElement {
        let target = match kind {
            DesignItem::Color => format!("ds-remove-color:{id}"),
            DesignItem::Font => format!("ds-remove-font:{id}"),
        };
        remove_button(target)
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = id.clone();
                this.change_design("Remove from design system", |b| {
                    match kind {
                        DesignItem::Color => b.colors.retain(|c| c.id != id),
                        DesignItem::Font => b.fonts.retain(|f| f.id != id),
                    }
                    Ok(())
                });
                cx.notify();
            }))
            .into_any_element()
    }

    pub(crate) fn row() -> gpui::Div {
        div()
            .w_full()
            .min_h(px(40.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
    }

    fn add_row(
        &self,
        field: Field,
        label: &'static str,
        target: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.brand.edit.as_ref() == Some(&field) {
            return Self::row()
                .child(self.editable(field, String::new(), String::new(), target.into(), cx))
                .into_any_element();
        }
        add_button(target, label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.begin_edit(field.clone(), String::new(), VALUE_LOOK, window, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// The design system: the brand board on the left; colors, type, motion, sound, logos and
    /// captions, and the guidelines in cards beside it, each value changed in place.
    pub(crate) fn design_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(session) = self.workspace_session() else {
            return div().into_any_element();
        };
        let workspace = session.workspace().clone();
        let dir = session.dir().to_path_buf();
        // Keep unsaved guidelines with their workspace when another Brand page is opened.
        if self.brand.guidelines_of.as_deref() != Some(dir.as_path()) {
            self.brand.reason = None;
            if let Some(previous) = self.brand.guidelines_of.take() {
                let draft = self.brand.guidelines.read(cx).value().to_string();
                if draft != self.brand.guidelines_loaded {
                    self.brand.guidelines_drafts.insert(previous, draft);
                }
            }
            let text = self
                .brand
                .guidelines_drafts
                .remove(&dir)
                .unwrap_or_else(|| workspace.guidelines.clone());
            self.brand.guidelines_loaded = workspace.guidelines.clone();
            self.brand
                .guidelines
                .update(cx, |i, cx| i.set_value(text, window, cx));
            self.brand.guidelines_of = Some(dir.clone());
        }
        let d = &workspace.design_system;
        let card = brand_card;

        let mut colors = card("Colors", "each named, bound by layers");
        for c in &d.colors {
            let hex = c.value.to_string();
            colors = colors.child(color_row(
                &hex,
                self.editable_small(
                    Field::ColorName(c.id.clone()),
                    if c.name.is_empty() {
                        c.id.clone()
                    } else {
                        c.name.clone()
                    },
                    c.name.clone(),
                    format!("ds-color-name:{}", c.id),
                    false,
                    cx,
                ),
                self.editable_small(
                    Field::ColorValue(c.id.clone()),
                    hex.clone(),
                    hex.clone(),
                    format!("ds-color-value:{}", c.id),
                    true,
                    cx,
                ),
                self.remove_button(c.id.clone(), DesignItem::Color, cx),
            ));
        }
        colors = colors.child(self.add_row(Field::NewColor, "Color", "ds-add-color", cx));

        let mut fonts = card("Type", "a role, its family, weight and size (px at 1080)");
        for (i, f) in d.fonts.iter().enumerate() {
            // Each role in its own family, larger for the larger roles.
            let size = [20., 16., 13., 11.5].get(i).copied().unwrap_or(12.);
            fonts = fonts.child(font_row(
                f,
                size,
                self.editable_small(
                    Field::FontFamily(f.id.clone()),
                    f.family.clone(),
                    f.family.clone(),
                    format!("ds-font-family:{}", f.id),
                    true,
                    cx,
                ),
                self.editable_small(
                    Field::FontWeight(f.id.clone()),
                    format!("{}", f.weight),
                    format!("{}", f.weight),
                    format!("ds-font-weight:{}", f.id),
                    true,
                    cx,
                ),
                self.editable_small(
                    Field::FontSize(f.id.clone()),
                    f.size.map_or("—".into(), |px| format!("{px}")),
                    f.size.map_or(String::new(), |px| format!("{px}")),
                    format!("ds-font-size:{}", f.id),
                    true,
                    cx,
                ),
                self.remove_button(f.id.clone(), DesignItem::Font, cx),
            ));
        }
        fonts = fonts.child(self.add_row(Field::NewFont, "Type role", "ds-add-font", cx));

        let token = |this: &Self,
                     name: &'static str,
                     label: &'static str,
                     value: String,
                     cx: &mut Context<Self>| {
            token_row(
                label,
                this.editable_small(
                    Field::Token(name),
                    if value.is_empty() {
                        "Not set".into()
                    } else {
                        value.clone()
                    },
                    value,
                    format!("ds-token:{name}"),
                    false,
                    cx,
                ),
            )
        };
        let decisions = workspace
            .guidelines
            .lines()
            .skip_while(|line| line.trim() != "## Design decisions")
            .skip(1)
            .take_while(|line| !line.starts_with("## "))
            .collect::<Vec<_>>();
        let rationale = |section: &str| {
            let heading = format!("### {section}");
            let body = decisions
                .iter()
                .copied()
                .skip_while(|line| line.trim() != heading)
                .skip(1)
                .take_while(|line| !line.starts_with("### "))
                .collect::<Vec<_>>()
                .join("\n");
            (!body.trim().is_empty()).then_some(body)
        };
        // The reasoning the design system was drafted with, behind a "?" at the card's top
        // right: it opens over the page, so the card's values stay where they are.
        let open_reason = self.brand.reason;
        let page_focus = self.focus.clone();
        let why = |id: &'static str, section: &str, cx: &mut Context<Self>| {
            rationale(section).map(|body| {
                let open = open_reason == Some(id);
                let trigger = theme::quiet_icon_button(id, "circle-help", "Why these choices?")
                    .when(open, |b| b.bg(theme::card()).text_color(theme::fg2()));
                let trigger =
                    crate::popover::press_focuses(trigger, &page_focus).into_any_element();
                let home = cx.entity().downgrade();
                crate::popover::popover(
                    SharedString::from(format!("{id}-popover")),
                    open,
                    open.then(|| reason_box(id, &body)),
                    trigger,
                    move |open, cx| {
                        let _ = home.update(cx, |this, cx| {
                            if open {
                                this.brand.reason = Some(id);
                            } else if this.brand.reason == Some(id) {
                                this.brand.reason = None;
                            }
                            cx.notify();
                        });
                    },
                )
                .anchor(gpui::Anchor::TopRight)
                .offset(px(6.))
                // The button does not make the card's title row taller, and its icon lines
                // up with the card's right edge.
                .flex_none()
                .my(px(-6.))
                .mr(px(-6.))
                .into_any_element()
            })
        };
        let m = &workspace.motion;
        let secs = |v: Option<f64>| v.map(|v| format!("{v}s")).unwrap_or_default();
        let motion = brand_card_with(
            "Motion",
            "how things come and go",
            why("brand-motion-reason", "Motion", cx),
        )
        .child(token(
            self,
            "personality",
            "Personality",
            m.personality.clone(),
            cx,
        ))
        .child(token(self, "easing", "Easing", m.easing.clone(), cx))
        .child(token(self, "enter", "Enter", secs(m.enter), cx))
        .child(token(self, "exit", "Exit", secs(m.exit), cx))
        .child(token(
            self,
            "text_animation",
            "Text animation",
            m.text_animation.clone(),
            cx,
        ))
        .child(token(
            self,
            "transition",
            "Transition",
            m.transition.clone(),
            cx,
        ))
        .child(token(self, "banned", "Banned", m.banned.join(", "), cx))
        .children(
            motioon_model::motion::MotionRole::ALL
                .iter()
                .map(|r| (r.id(), r.label()))
                .map(|(role, label)| {
                    token(
                        self,
                        role,
                        label,
                        m.roles
                            .get(role)
                            .and_then(|r| serde_json::to_string(r).ok())
                            .unwrap_or_default(),
                        cx,
                    )
                }),
        );
        let so = &workspace.sound;
        let sound = brand_card_with(
            "Sound",
            "effects and music, in words",
            why("brand-sound-reason", "Sound", cx),
        )
        .child(token(self, "whoosh", "Whoosh", so.whoosh.clone(), cx))
        .child(token(self, "pop", "Pop", so.pop.clone(), cx))
        .child(token(self, "music", "Music", so.music.clone(), cx))
        .child(token(
            self,
            "loudness",
            "Loudness",
            so.loudness.map(|l| format!("{l} LUFS")).unwrap_or_default(),
            cx,
        ));
        let ca = &workspace.captions;
        let logo = card("Logo", "one for light grounds, one for dark")
            .child(self.logo_card(&workspace, &dir, cx));
        let identity = brand_card_with(
            "Captions",
            "how add_captions draws them",
            why("brand-captions-reason", "Captions", cx),
        )
        .child(token(self, "caption_look", "Look", ca.look.clone(), cx))
        .child(token(
            self,
            "caption_position",
            "Position",
            ca.position.clone(),
            cx,
        ));

        let saved = workspace.guidelines.clone();
        let guidelines = card("Guidelines", motioon_model::bundle::GUIDELINES_FILE)
            .child(
                div()
                    .id("ds-guidelines-box")
                    .relative()
                    .child(crate::debug_control::target("ds-guidelines"))
                    .cursor_text()
                    // A click anywhere in the box, not only on its lines, puts the cursor in it.
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(
                            &gpui::Focusable::focus_handle(this.brand.guidelines.read(cx), cx),
                            cx,
                        );
                    }))
                    // A height of its own, and the text clipped to it: the field lays out at
                    // most eight lines; it scrolls inside.
                    .h(px(8. * 20. + 20.))
                    .overflow_hidden()
                    // The kit's field pads its lines by 8 and 2 (`small`): with these, its text
                    // is where it was.
                    .px(px(6.))
                    .py(px(10.))
                    .rounded(px(8.))
                    .bg(theme::card())
                    .kit_tabs()
                    .child(
                        Textarea::new(&self.brand.guidelines)
                            .appearance(false)
                            .small()
                            .aria_label("Guidelines")
                            .h(gpui::relative(1.))
                            .text_size(px(13.))
                            .line_height(px(20.)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(theme::muted())
                            .child("The agent reads this before every storyboard."),
                    )
                    .child(crate::home_ui::control(
                        crate::home_ui::btn_area(
                            "ds-save-guidelines",
                            "Save",
                            crate::home_ui::Kind::Secondary,
                        )
                        .flex_none(),
                        self,
                        window,
                        cx,
                        ("Brand", "ds-save-guidelines", "Save guidelines", None),
                        move |this, _, cx| {
                            let text = this.brand.guidelines.read(cx).value().to_string();
                            let set = vec![WorkspaceCommand::SetGuidelines { text: text.clone() }];
                            if text != saved && this.edit_workspace("Guidelines", set) {
                                this.brand.guidelines_loaded = text;
                            }
                            cx.notify();
                        },
                    )),
            );

        // The cards in stacks that each take their cards' own heights (in the rows of a grid a
        // short card sat beside a long one with a gap under it), as many as the room beside
        // the board holds, each card going to the stack that is shortest so far. In one stack
        // they keep this order.
        let page_w = self.window_w - 48.;
        let room = if page_w >= 420. + 16. + 340. {
            page_w - 520. - 16.
        } else {
            page_w
        };
        let n = (((room + 16.) / (340. + 16.)).floor() as usize).clamp(1, 3);
        let rows = |k: usize| k as f32 * 30. + 90.;
        let cards = [
            (logo.into_any_element(), 190.),
            (colors.into_any_element(), rows(d.colors.len())),
            (fonts.into_any_element(), rows(d.fonts.len())),
            (motion.into_any_element(), 200.),
            (sound.into_any_element(), 170.),
            (identity.into_any_element(), 110.),
            (guidelines.into_any_element(), 280.),
        ];
        let mut stacks: Vec<Vec<AnyElement>> = (0..n).map(|_| Vec::new()).collect();
        let mut heights = vec![0f32; n];
        for (card, h) in cards {
            let i = (0..n)
                .min_by(|a, b| heights[*a].total_cmp(&heights[*b]))
                .unwrap_or(0);
            heights[i] += h + 16.;
            stacks[i].push(card);
        }
        let board = div()
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS_LG))
            .overflow_hidden()
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .child(
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child("Brand board"))
                    .child(div().flex_1().text_size(px(11.5)).text_color(theme::muted()).child("The frame you and the agent both judge"))
                    .child(crate::home_ui::ghost_btn("ds-render", "Render again").on_click(cx.listener(|this, _, _, cx| {
                        this.ws_send("Render the brand board again (render_brand_board) and say what you would change.".into(), cx);
                        this.bar.sheet = crate::agent_bar::Sheet::Open;
                        cx.notify();
                    }))),
            )
            .child(self.brand_board(&workspace, &dir, false));
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(16.))
            .child(
                div()
                    .flex_grow(1.)
                    .flex_basis(px(420.))
                    .max_w(px(520.))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(board),
            )
            .child(
                div()
                    .flex_grow(1.)
                    .flex_basis(px(480.))
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(px(16.))
                    .children(stacks.into_iter().map(|cards| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .children(cards)
                    })),
            )
            .into_any_element()
    }

    /// A page's title that is renamed in place: a click turns it into a field (Enter keeps
    /// the new name, Esc leaves it).
    pub(crate) fn editable_title(
        &self,
        field: Field,
        name: String,
        target: &'static str,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The size of [`crate::home_ui::h1`].
        const LOOK: InlineLook = InlineLook {
            size: 18.,
            line_h: 24.,
            lines: 1,
        };
        let frame = |d: gpui::Div| {
            d.ml(px(-4.))
                .px(px(4.))
                .rounded(px(6.))
                .text_size(px(LOOK.size))
                .line_height(px(LOOK.line_h))
                .font_weight(FontWeight::SEMIBOLD)
        };
        if self.brand.edit.as_ref() == Some(&field) {
            return self.inline_box(
                frame(div()).w_full().min_w_0().max_w(px(width)),
                target.into(),
                6.,
                cx,
            );
        }
        // The flex row measures its children at their natural width, so the implicit
        // truncation style never sees the width reserved for the title.
        let style = gpui::TextStyle {
            font_weight: FontWeight::SEMIBOLD,
            ..Default::default()
        };
        let runs = vec![style.to_run(name.len())];
        let (shown, _) = cx
            .text_system()
            .line_wrapper(style.font(), px(LOOK.size))
            .truncate_line(
                name.clone().into(),
                px(width - 10.),
                "…",
                &runs,
                gpui::TruncateFrom::End,
            );
        // A Tab stop that opens the field on Enter or Space, as a click does.
        crate::home_ui::looking_like(
            crate::home_ui::pressable(SharedString::from(target), SharedString::from(name.clone())),
            frame(div()),
        )
        // Text that wraps and is cut at its lines, as the box it turns into lays it out.
        .block()
        .flex_shrink(1.)
        .min_w_0()
        .overflow_hidden()
        .max_w(px(width))
        .cursor_text()
        .hover(|s| s.bg(theme::hover()))
        .tooltip(theme::tooltip(name.clone()))
        .child(shown)
        .on_click(cx.listener(move |this, _, window, cx| {
            this.begin_edit(field.clone(), name.clone(), LOOK, window, cx);
            cx.notify();
        }))
        .into_any_element()
    }

    /// [`Home::editable`] in a card's row: 12 px, a little padding; `mono` for values.
    pub(crate) fn editable_small(
        &self,
        field: Field,
        shown: String,
        edit_text: String,
        target: String,
        mono: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = small_look(mono);
        if self.brand.edit.as_ref() == Some(&field) {
            return self.inline_box(small_frame(mono), target, 6., cx);
        }
        editable_small_value(target, shown, mono)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.begin_edit(field.clone(), edit_text.clone(), look, window, cx);
                cx.notify();
            }))
            .into_any_element()
    }
}

// ---- The Brand page's pieces ----
//
// What the page is drawn with, apart from the start window's state (which value is being
// typed, the workspace): the page gives them what they do; the component gallery shows them.

/// How a value on the page is set ([`editable_value`]) and the box it is typed into.
pub(crate) const VALUE_LOOK: InlineLook = InlineLook {
    size: 13.,
    line_h: 18.,
    lines: 3,
};

/// The frame of a value: where its text is, typed into or not.
pub(crate) fn value_frame() -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .px(px(8.))
        .py(px(4.))
        .rounded(px(theme::RADIUS))
        .text_size(px(VALUE_LOOK.size))
        .line_height(px(VALUE_LOOK.line_h))
}

/// A value changed in place: a Tab stop that, pressed, turns into the box it is typed into.
pub(crate) fn editable_value(
    target: impl Into<SharedString>,
    shown: impl Into<SharedString>,
) -> gpui_kit::base::Button {
    let shown: SharedString = shown.into();
    crate::home_ui::looking_like(
        crate::home_ui::pressable(target.into(), shown.clone()),
        value_frame(),
    )
    // Text that wraps and is cut at its lines, as the box it turns into lays it out.
    .block()
    .lines(VALUE_LOOK.lines, VALUE_LOOK.line_h)
    // Three lines and the padding above and below them.
    .max_h(px(VALUE_LOOK.lines as f32 * VALUE_LOOK.line_h + 8.))
    .cursor_text()
    .hover(|s| s.bg(theme::hover()))
    .child(shown)
}

/// How a value in a card's row is set: 12 px, or 11 in the digit font (`mono`) on one line.
pub(crate) fn small_look(mono: bool) -> InlineLook {
    InlineLook {
        size: if mono { 11. } else { 12. },
        line_h: 17.,
        lines: if mono { 1 } else { 2 },
    }
}

/// The frame of a value in a card's row.
pub(crate) fn small_frame(mono: bool) -> gpui::Div {
    let look = small_look(mono);
    div()
        .flex_1()
        .min_w_0()
        .px(px(6.))
        .py(px(2.))
        .rounded(px(6.))
        .text_size(px(look.size))
        .line_height(px(look.line_h))
        .when(mono, |d| d.font_family(theme::MONO))
}

/// [`editable_value`] in a card's row.
pub(crate) fn editable_small_value(
    target: impl Into<SharedString>,
    shown: impl Into<SharedString>,
    mono: bool,
) -> gpui_kit::base::Button {
    let look = small_look(mono);
    let shown: SharedString = shown.into();
    crate::home_ui::looking_like(
        crate::home_ui::pressable(target.into(), shown.clone()),
        small_frame(mono),
    )
    .block()
    .when(mono, |d| d.text_color(theme::muted()))
    .lines(look.lines, look.line_h)
    .max_h(px(look.lines as f32 * look.line_h + 4.))
    .cursor_text()
    .hover(|s| s.bg(theme::hover()))
    .child(shown)
}

/// The box a value is typed into (`input`), in place of the value: `frame` is how the value
/// was drawn (its size, lines, padding), so the text stays where it was. The ring around it
/// is drawn over the frame, not added to it. Tab and ⇧Tab go on to the page's next stop.
pub(crate) fn inline_box(
    frame: gpui::Div,
    target: String,
    radius: f32,
    input: &crate::kit_field::EditBox,
) -> gpui::Div {
    frame
        .relative()
        // The same target as the value: it is found in the same place while it is typed.
        .child(crate::debug_control::target(target))
        .bg(theme::bg())
        .kit_tabs()
        .child(input.element())
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .border_1()
                .border_color(theme::accent()),
        )
}

/// A card of the Brand page: its title and what it holds, then its rows.
pub(crate) fn brand_card(title: &'static str, hint: &'static str) -> gpui::Div {
    brand_card_with(title, hint, None)
}

/// A [`brand_card`] with a button of its own after the hint, at the top right (`help`: the
/// reasoning behind the card's values).
pub(crate) fn brand_card_with(
    title: &'static str,
    hint: &'static str,
    help: Option<AnyElement>,
) -> gpui::Div {
    let has_help = help.is_some();
    div()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .rounded(px(12.))
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
        .child(
            div()
                .flex()
                // A button has no baseline of its own: centered with it, baselines without.
                .map(|d| {
                    if has_help {
                        d.items_center()
                    } else {
                        d.items_baseline()
                    }
                })
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme::muted())
                                .child(hint),
                        )
                        .children(help),
                ),
        )
}

/// What a card's "?" opens: why the design system's values in it were chosen, as the
/// guidelines' "Design decisions" say it.
fn reason_box(id: &'static str, body: &str) -> AnyElement {
    let box_id = SharedString::from(format!("{id}-box"));
    div()
        .id(box_id.clone())
        .relative()
        .child(crate::debug_control::target(box_id.to_string()))
        .w(px(340.))
        .max_h(px(360.))
        .overflow_y_scroll()
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .rounded(px(10.))
        .bg(theme::raised())
        .border_1()
        .border_color(theme::border())
        .shadow_md()
        .text_size(px(12.5))
        .child(
            div()
                .text_size(px(11.))
                .text_color(theme::muted())
                .child("Why these choices"),
        )
        .child(crate::markdown::render(body, None, None))
        .into_any_element()
}

/// A color of the design system: its swatch, its `name` and `value` (changed in place) and
/// its `remove` button.
pub(crate) fn color_row(
    hex: &str,
    name: impl IntoElement,
    value: impl IntoElement,
    remove: impl IntoElement,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(crate::color_picker::color_swatch(hex, 18., 5.))
        .child(div().flex_1().min_w_0().flex().child(name))
        .child(div().w(px(84.)).flex().child(value))
        .child(remove)
}

/// A type role of the design system: its id in its own family, weight and `size`, its
/// `family`, `weight` and type size (`px`, changed in place) and its `remove` button.
pub(crate) fn font_row(
    f: &BrandFont,
    size: f32,
    family: impl IntoElement,
    weight: impl IntoElement,
    px_size: impl IntoElement,
    remove: impl IntoElement,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex_none()
                .w(px(84.))
                .lines(1, size + 6.)
                .when_some(crate::home_data::usable_family(&f.family), |d, fam| {
                    d.font_family(SharedString::from(fam))
                })
                .text_size(px(size))
                .font_weight(FontWeight(f.weight))
                .child(f.id.clone()),
        )
        .child(div().flex_1().min_w_0().flex().child(family))
        .child(div().w(px(52.)).flex().child(weight))
        .child(div().w(px(44.)).flex().child(px_size))
        .child(remove)
}

/// A token of the brand (motion, sound, captions): its `label` and its `value`.
pub(crate) fn token_row(label: &'static str, value: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex_none()
                .w(px(104.))
                .text_size(px(12.))
                .text_color(theme::muted())
                .child(label),
        )
        .child(div().flex_1().min_w_0().flex().child(value))
}

/// The dashed button under a card's rows that adds one ("Color", "Type role").
pub(crate) fn add_button(target: &'static str, label: &'static str) -> gpui_kit::base::Button {
    crate::home_ui::pressable(SharedString::from(target), SharedString::from(label))
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_dashed()
        .border_color(theme::control_border())
        .text_size(px(12.))
        .text_color(theme::fg2())
        .hover(|s| s.bg(theme::hover()))
        .child(theme::icon("plus", 13.).text_color(theme::fg2()))
        .child(label)
}

/// The button at the end of a row that removes it from the design system.
pub(crate) fn remove_button(target: String) -> gpui_kit::component::button::Button {
    theme::icon_button(target, "trash-2", "Remove from the design system", true).size(px(26.))
}
