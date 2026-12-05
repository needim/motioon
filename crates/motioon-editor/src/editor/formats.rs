//! Formats and safe areas: adding, removing, switching, and resetting a format's overrides.

use super::*;

/// The format tabs above the canvas and the format menu their gear opens: where the tabs are
/// scrolled, and the menu's place, scroll, focus and custom-size boxes.
pub struct FormatBar {
    /// Whether the format menu is open.
    pub menu: bool,
    /// The gear's place on the window when the menu opened (and where it is now): the menu
    /// stays there while switches add and remove pills and move the gear.
    pub menu_at: Option<Point<Pixels>>,
    pub gear: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The tabs keep their scroll position; changing the active format reveals its tab (the
    /// format and the tab count it was revealed for).
    pub scroll: gpui::ScrollHandle,
    pub seen: Option<(FormatId, usize)>,
    pub menu_scroll: gpui::ScrollHandle,
    /// The menu's container, as a trap.
    pub menu_focus: gpui::FocusHandle,
    /// Width and height of a custom size in the menu.
    pub width: Entity<InputState>,
    pub height: Entity<InputState>,
    _sizes: [gpui::Subscription; 2],
}

impl FormatBar {
    pub fn new(window: &mut Window, cx: &mut Context<Editor>) -> Self {
        // gpui-kit's fields: Tab goes between them through the window's focus (`crate::focus`),
        // kept inside the menu by its trap (`custom_format_row`).
        let width = cx.new(|cx| InputState::new(window, cx).placeholder("Width"));
        let height = cx.new(|cx| InputState::new(window, cx).placeholder("Height"));
        // Enter in either box adds the custom size; reached with Tab, a box's text is selected.
        let sizes = [&width, &height].map(|input| {
            crate::focus::select_when_tabbed(input, cx);
            cx.subscribe_in(
                input,
                window,
                |this: &mut Editor, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.add_custom_format(window, cx);
                        cx.notify();
                    }
                },
            )
        });
        Self {
            menu: false,
            menu_at: None,
            gear: Rc::new(Cell::new(None)),
            scroll: gpui::ScrollHandle::new(),
            seen: None,
            menu_scroll: gpui::ScrollHandle::new(),
            menu_focus: cx.focus_handle(),
            width,
            height,
            _sizes: sizes,
        }
    }

    /// Whether a size box has the focus while the menu is closed.
    pub fn focus_hidden(&self, window: &Window, cx: &gpui::App) -> bool {
        let focused = |input| crate::kit_field::focused(input, window, cx);
        !self.menu && (focused(&self.width) || focused(&self.height))
    }
}

impl Editor {
    /// Goes where a window was asked to open (`EditorAt`): a moment of the main video, at a
    /// format the project has. Nothing asked: the nested composition and focus stay.
    pub(crate) fn go_to(&mut self, at: &crate::EditorAt) {
        if at.format.is_none() && at.at.is_none() {
            return;
        }
        self.exit_precomp(0);
        self.focus_layer = None;
        if let Some(f) = &at.format
            && self.base.format(&f.as_str().into()).is_some()
        {
            self.set_format(f.as_str().into());
        }
        if let Some(t) = at.at {
            self.t = t.clamp(0.0, self.duration());
        }
    }

    /// Adds a format of the size typed in the menu's Width and Height boxes (or switches to
    /// one of that size). Odd sizes are rounded up: H.264 needs even ones.
    pub fn add_custom_format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = |input: &Entity<InputState>, cx: &Context<Self>| {
            crate::calc::eval(&input.read(cx).value()).map(|v| v.round())
        };
        let (Some(w), Some(h)) = (
            read(&self.format_bar.width, cx),
            read(&self.format_bar.height, cx),
        ) else {
            self.notify_error("Custom size: type a width and a height in pixels");
            return;
        };
        let Some((even_w, even_h)) = motioon_model::Format::typed_size(w, h) else {
            let (low, high) = (
                motioon_model::Format::SIZES.start(),
                motioon_model::Format::SIZES.end(),
            );
            self.notify_error(format!(
                "Custom size: {w}×{h} is out of range ({low} to {high} pixels)"
            ));
            return;
        };
        let rounded = even_w as f64 != w || even_h as f64 != h;
        let (w, h) = (even_w, even_h);
        if self.add_sized_format(w, h) {
            for input in [&self.format_bar.width, &self.format_bar.height] {
                input.update(cx, |i, cx| i.set_value("", window, cx));
            }
            if rounded {
                self.notify_status(format!("Added {w}×{h}: rounded up (video sizes are even)"));
            }
        }
    }

    /// Adds a format `w`×`h` named by its size and switches to it, or turns on again one of
    /// that size that is off; nothing if one of that size is on (the menu stays open, to type
    /// another). A size no preset has is remembered on this machine, for the menu of every
    /// project. Whether a format was added or turned on.
    pub fn add_sized_format(&mut self, w: u32, h: u32) -> bool {
        crate::prefs::remember_custom_size((w, h));
        let label = format!("{w}×{h}");
        match self.base.add_sized_format(w, h, None) {
            motioon_model::SizedFormat::Present(id) => {
                let name = self
                    .base
                    .format(&id)
                    .map_or_else(|| id.to_string(), |f| f.display_name().to_string());
                self.notify_status(format!(
                    "{w}×{h} is already in this project: the {name} format"
                ));
                false
            }
            motioon_model::SizedFormat::Add {
                format,
                commands,
                reopened,
            } => self.run_format_addition(&label, format, commands, reopened),
        }
    }

    /// Runs what adding a format comes to (one undo step) and switches to the format; an
    /// error is shown. Whether it ran.
    fn run_format_addition(
        &mut self,
        label: &str,
        format: FormatId,
        commands: Vec<Command>,
        reopened: bool,
    ) -> bool {
        let label = if reopened {
            format!("Turn on format: {label}")
        } else {
            format!("Add format: {label}")
        };
        let ran = self.run(label, commands);
        if ran {
            self.sync_from_session();
            self.set_format(format);
        }
        ran
    }

    /// The format settings' switch of a size. Off: every format of that size (but the main
    /// one) is turned off, keeping its overrides. On: `add` adds a format of that size, or
    /// turns one that is off on again as it was. One undo step either way.
    pub fn toggle_sized_format(&mut self, w: u32, h: u32, add: impl FnOnce(&mut Self)) {
        let of_size = |f: &&motioon_model::Format| f.width == w && f.height == h;
        if self.base.main_format().filter(of_size).is_some() {
            return;
        }
        let cmds: Vec<Command> = self
            .base
            .formats
            .iter()
            .filter(of_size)
            .filter(|f| f.enabled)
            .map(|f| Command::SetFormatValue {
                format: f.id.clone(),
                path: "enabled".into(),
                value: Value::Bool(false),
            })
            .collect();
        if cmds.is_empty() {
            add(self);
            return;
        }
        if self.run(format!("Turn off format: {w}×{h}"), cmds) {
            self.sync_from_session();
        }
    }

    /// Takes a size off the remembered custom sizes (the menu's ×).
    pub fn forget_custom_size(&mut self, size: (u32, u32)) {
        crate::prefs::forget_custom_size(size);
    }

    /// Adds a new format from a preset (`motioon_model::FORMAT_PRESETS`) and switches to it,
    /// or turns on again one of that size that is off. Nothing if one of that size is on (the
    /// menu shows it as added).
    pub fn add_format(&mut self, preset: usize) {
        let Some(p) = motioon_model::FORMAT_PRESETS.get(preset) else {
            return;
        };
        if let motioon_model::SizedFormat::Add {
            format,
            commands,
            reopened,
        } = self.base.add_sized_format(p.width, p.height, Some(p))
        {
            self.run_format_addition(p.name, format, commands, reopened);
        }
    }

    /// Platform choice from the safe area menu: the format's safe area becomes that platform's
    /// values (undoable; the layout's "safe area" follows it) and is shown.
    pub fn set_safe_preset(&mut self, preset: &motioon_model::SafePreset) {
        self.show_safe = true;
        crate::prefs::set(crate::prefs::SHOW_SAFE, &true);
        let format = self.format();
        if format.safe_area == Some(preset.insets(format.width)) {
            return;
        }
        let cmd = Command::SetFormatValue {
            format: format.id.clone(),
            path: "safe_area".into(),
            value: json!(preset.id),
        };
        if self.run(format!("Safe area: {}", preset.name), [cmd]) {
            self.sync_from_session();
        }
    }

    /// Resets overrides in the current format: only that field if `path` is given,
    /// otherwise all of the layer's overrides (a single undo step).
    pub fn reset_overrides(&mut self, layer: &LayerId, path: Option<&str>) {
        if self.is_primary_format() {
            return;
        }
        let format = self.format_id.clone();
        let cmds: Vec<Command> = self
            .format()
            .overrides
            .iter()
            .filter(|o| &o.layer == layer && path.is_none_or(|p| o.path == p))
            .map(|o| Command::SetOverride {
                format: format.clone(),
                layer: layer.clone(),
                path: o.path.clone(),
                value: Value::Null,
            })
            .collect();
        if cmds.is_empty() {
            return;
        }
        let label = if path.is_some() {
            "Reset override"
        } else {
            "Reset overrides"
        };
        self.run(label, cmds);
    }

    pub fn set_format(&mut self, id: FormatId) {
        if self.format_id != id {
            self.format_id = id;
            self.revision = u64::MAX; // force the view to be recomputed
            self.rendered = None;
        }
    }
}
