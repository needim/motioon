//! The motioon theme for gpui-kit's components: their color keys filled from `theme.rs`, so
//! a component looks like the rest of the editor. The editor's colors follow the system
//! (appearance, accent, contrast), so the theme is made again whenever they change.

use crate::theme;
use gpui::{App, Rgba};
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode};
use std::rc::Rc;

/// `#rrggbbaa`, as gpui-kit's theme files write colors.
fn hex(c: Rgba) -> String {
    let b = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b), b(c.a))
}

/// The theme for the look the editor has now.
fn config() -> ThemeConfig {
    let on_accent = theme::on_accent();
    let transparent = gpui::rgba(0);
    let colors = [
        ("background", theme::bg()),
        ("foreground", theme::fg()),
        ("border", theme::border()),
        ("input.border", theme::control_border()),
        ("caret", theme::accent()),
        ("ring", theme::focus_ring()),
        ("selection.background", theme::selection()),
        ("overlay", theme::scrim()),
        ("window.border", theme::border()),
        // gpui-kit's "accent" is shadcn's: the background of a row under the pointer.
        ("accent.background", theme::hover()),
        ("accent.foreground", theme::fg()),
        ("muted.background", theme::card()),
        ("muted.foreground", theme::muted()),
        // Its "primary" is the editor's accent.
        ("primary.background", theme::accent()),
        ("primary.hover.background", theme::accent_hover()),
        ("primary.active.background", theme::accent_pressed()),
        ("primary.foreground", on_accent),
        ("secondary.background", theme::card()),
        ("secondary.hover.background", theme::hover()),
        ("secondary.active.background", theme::pressed()),
        ("secondary.foreground", theme::fg()),
        // A button under the mouse button: the editor's pressed step (ghost icon buttons too).
        ("button.active.background", theme::pressed()),
        ("button.secondary.background", theme::card()),
        ("button.secondary.hover.background", theme::hover()),
        ("button.secondary.active.background", theme::pressed()),
        ("button.secondary.foreground", theme::fg()),
        ("popover.background", theme::raised()),
        ("popover.foreground", theme::fg()),
        ("danger.background", theme::danger()),
        ("danger.foreground", on_accent),
        ("success.background", theme::success()),
        ("success.foreground", on_accent),
        ("warning.background", theme::warn()),
        ("warning.foreground", on_accent),
        ("info.background", theme::accent()),
        ("info.foreground", on_accent),
        ("link.foreground", theme::accent_text()),
        ("link.hover.foreground", theme::accent_hover()),
        ("link.active.foreground", theme::accent_pressed()),
        ("drag_border", theme::accent()),
        ("drop_target.background", theme::accent_bg()),
        ("list.background", theme::bg()),
        ("list.even.background", theme::bg()),
        ("list.head.background", theme::surface()),
        ("list.hover.background", theme::hover()),
        ("list.active.background", theme::accent_bg()),
        ("list.active.border", theme::accent()),
        ("table.background", theme::bg()),
        ("table.even.background", theme::bg()),
        ("table.head.background", theme::surface()),
        ("table.head.foreground", theme::muted()),
        ("table.hover.background", theme::hover()),
        ("table.active.background", theme::accent_bg()),
        ("table.active.border", theme::accent()),
        ("table.row.border", theme::divider()),
        ("tab.background", transparent),
        ("tab.foreground", theme::muted()),
        ("tab.active.background", theme::raised()),
        ("tab.active.foreground", theme::fg()),
        ("tab_bar.background", theme::card()),
        ("tab_bar.segmented.background", theme::card()),
        ("switch.background", theme::control_border()),
        // White in both appearances.
        ("switch.thumb.background", theme::thumb()),
        ("slider.bar.background", theme::accent()),
        // The editor's sliders have a thumb in the panel color, ringed in the accent.
        ("slider.thumb.background", theme::surface()),
        ("progress_bar.background", theme::accent()),
        ("skeleton.background", theme::card()),
        ("scrollbar.background", transparent),
        ("scrollbar.thumb.background", theme::faint()),
        ("scrollbar.thumb.hover.background", theme::muted()),
        ("title_bar.background", theme::surface()),
        ("title_bar.border", theme::divider()),
        ("status_bar.background", theme::surface()),
        ("status_bar.border", theme::divider()),
        ("sidebar.background", theme::surface()),
        ("sidebar.foreground", theme::fg()),
        ("sidebar.border", theme::divider()),
        ("sidebar.accent.background", theme::hover()),
        ("sidebar.accent.foreground", theme::fg()),
        ("sidebar.primary.background", theme::accent()),
        ("sidebar.primary.foreground", on_accent),
        ("group_box.background", theme::card()),
        ("group_box.foreground", theme::fg()),
        ("accordion.background", theme::card()),
        ("description_list_label.foreground", theme::muted()),
    ];
    let dark = theme::is_dark();
    let json = serde_json::json!({
        "name": if dark { "motioon Dark" } else { "motioon Light" },
        "mode": if dark { "dark" } else { "light" },
        "font_size": theme::TEXT_SM,
        "mono_font_family": theme::MONO,
        "mono_font_size": theme::TEXT_SM,
        "radius": theme::RADIUS as usize,
        "radius_lg": theme::RADIUS_LG as usize,
        "shadow": true,
        "colors": colors.iter().map(|(k, c)| (k.to_string(), serde_json::Value::String(hex(*c)))).collect::<serde_json::Map<_, _>>(),
        // The code editor (the code window, the storyboard as text) drawn on its container:
        // no gutter or current-line fill, numbers faint and the cursor's brighter, an error in
        // the editor's red. Its syntax colors are the editor's
        // own (`code_highlight::KitHighlighter`), not these.
        "highlight": {
            "editor.foreground": hex(theme::fg()),
            "editor.gutter.background": hex(transparent),
            "editor.active_line.background": hex(transparent),
            "editor.line_number": hex(theme::faint()),
            "editor.active_line_number": hex(theme::fg2()),
            "error": hex(theme::danger()),
            "syntax": {},
        },
    });
    serde_json::from_value(json).expect("the motioon theme is a valid gpui-kit theme")
}

/// Makes gpui-kit's theme the editor's look as it is now.
pub fn apply(cx: &mut App) {
    let config = Rc::new(config());
    let mode = if theme::is_dark() {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    // Both slots: whichever appearance gpui-kit reads, it gets the look the editor has.
    let current = Theme::global_mut(cx);
    current.light_theme = config.clone();
    current.dark_theme = config;
    Theme::change(mode, None, cx);
    // Toasts at the top of the window in the middle, just under the title bar (which has the
    // format picker there), as many as the editor keeps.
    let notification = &mut Theme::global_mut(cx).notification;
    notification.placement = gpui::Anchor::TopCenter;
    notification.margins.top = gpui::px(58.);
    notification.width = gpui::px(340.);
    notification.max_items = crate::toast_ui::KEPT;
}

/// gpui-kit's segmented tabs paint the chosen tab, and the indicator sliding to it, in the
/// theme's "background": the window's own color, a level below the strip in the dark look
/// and the strip's own in the light one. The editor's chosen segment is a level above
/// (`theme::selected`), so the strip is built and laid out with "background" set to that, and
/// set back right after: the windows' surface, drawn by gpui-kit's Root, keeps its color.
/// The tabs read their colors as they are built, so this covers their hover and press too;
/// nothing observes the theme, so the change and its undoing redraw nothing.
pub struct SelectedScope(pub gpui::AnyElement);

impl gpui::IntoElement for SelectedScope {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for SelectedScope {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        let selected: gpui::Hsla = theme::selected().into();
        let window_bg = std::mem::replace(
            &mut Theme::global_mut(cx).tokens.background,
            selected.into(),
        );
        let layout = self.0.request_layout(window, cx);
        Theme::global_mut(cx).tokens.background = window_bg;
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        window: &mut gpui::Window,
        cx: &mut App,
    ) {
        self.0.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut gpui::Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_motioon_theme_is_read_by_gpui_kit() {
        // The look as it is (the system's appearance is global: other tests read it too).
        let config = super::config();
        assert_eq!(config.mode.is_dark(), crate::theme::is_dark());
        assert_eq!(
            config.colors.background.as_deref(),
            Some(super::hex(crate::theme::bg()).as_str())
        );
        assert_eq!(
            config.colors.primary.as_deref(),
            Some(super::hex(crate::theme::accent()).as_str())
        );
    }
}
