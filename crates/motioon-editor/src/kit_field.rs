//! gpui-kit's text fields drawn in the editor's look: in the caller's frame (its
//! background, border and padding), without the kit's, with the text in px and in the
//! editor's text color (the kit's takes the color around it, muted in some menus). The kit sizes
//! its text and height in rem, which gpui-kit's Root sets to 12 px here, so they would come
//! out a quarter smaller. The caller owns the field's state (`InputState`, `TextareaState`) and
//! listens to its events; keys are in `crate::focus` (`kit_tabs`, `select_when_tabbed`).
//! [`EditBox`] is the one box a view edits many values in place with.

use std::ops::Range;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    IntoElement as _, ParentElement as _, SharedString, Styled, Subscription, Window, div, px,
};
use gpui_kit::base::RoleOverride;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{
    Editor, EditorState, Input, InputEvent, InputState, Textarea, TextareaState,
};

use crate::code_highlight::{CodeLang, KitHighlighter, lang_name};

/// The editor's line height for a field's text.
const LINE: f32 = 20.;

/// A single-line field: its text `size` px on a 20 px line, padded 4 and 2.
/// Its accessibility label is its placeholder unless the caller sets `aria_label`.
pub fn input(state: &Entity<InputState>, size: f32) -> Input {
    let field = Input::new(state)
        .appearance(false)
        .small()
        .px(px(4.))
        .py(px(2.))
        .text_size(px(size))
        .line_height(px(LINE))
        .text_color(crate::theme::fg());
    // `Input::h` sets the height of a field of several lines only; this is the frame's.
    Styled::h(field, px(LINE + 4.))
}

/// A field of several lines: its text `size` px on 20 px lines, padded 4 and 0 (the kit's
/// smallest) inside the caller's frame.
pub fn area(state: &Entity<TextareaState>, size: f32) -> Textarea {
    Textarea::new(state)
        .appearance(false)
        .xsmall()
        .text_size(px(size))
        .line_height(px(LINE))
        .text_color(crate::theme::fg())
}

/// The state of a code editor: colored by the editor's own highlighter (`KitHighlighter`),
/// numbered lines, soft-wrapped, Tab and Enter indenting by two spaces
/// (the kit's defaults), and brackets and quotes not closed as they are typed (a script typed
/// as `return [` is an error to show, not `return []`).
pub fn code_state(
    lang: CodeLang,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) -> EditorState {
    let mut state = EditorState::new(window, cx)
        .language(lang_name(lang))
        .auto_close(false)
        .soft_wrap(true)
        .folding(false)
        .indent_guides(false);
    state.set_highlighter_factory(KitHighlighter::factory(lang), cx);
    state
}

/// A code editor filling its container: text `size` px on 20 px lines in `font` (the kit's is
/// its monospace one), in the caller's frame. The kit puts 6 px between the line numbers and
/// the text.
pub fn code(state: &Entity<EditorState>, size: f32, font: impl Into<SharedString>) -> Editor {
    // The kit's smallest padding (4 px at the sides, none above).
    let editor = Editor::new(state)
        .appearance(false)
        .xsmall()
        .font_family(font.into())
        .text_size(px(size))
        .line_height(px(LINE))
        .text_color(crate::theme::fg());
    Styled::h_full(editor)
}

/// How a value is drawn where it is edited in place: its text size and line height, whether it
/// has lines of its own (a box of several lines then), and whether the box is flush with it
/// (no padding of its own, so the text does not move as typing starts) or padded as a field.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub size: f32,
    pub line_h: f32,
    pub lines: bool,
    pub flush: bool,
}

impl Look {
    /// A field's look: text `size` px on 20 px lines, padded as [`input`].
    pub fn field(size: f32, lines: bool) -> Look {
        Look {
            size,
            line_h: LINE,
            lines,
            flush: false,
        }
    }
}

/// One box for every value a view edits in place (an Inspector value, a brand value, the text
/// of a layer): gpui-kit's single-line field, or its text area for a value of several lines,
/// switched as an edit opens (the kit's two states are two types). Its accessibility node is
/// the caller's (the value's own control), so the kit's is left out.
#[derive(Clone)]
pub struct EditBox {
    line: Entity<InputState>,
    area: Entity<TextareaState>,
    look: Look,
}

impl EditBox {
    /// ↵ is done and ⇧↵ starts a line (in a value of several lines); a box of several lines
    /// grows with them up to eight, and scrolls past that.
    pub fn new(placeholder: &str, window: &mut Window, cx: &mut App) -> EditBox {
        let placeholder = SharedString::from(placeholder.to_string());
        let line = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.clone()));
        let area = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(placeholder)
                .auto_grow(1, 8)
                .submit_on_enter(true)
        });
        EditBox {
            line,
            area,
            look: Look::field(13., false),
        }
    }

    /// Starts an edit: `text` drawn as `look`, all of it selected (so typing replaces it).
    pub fn open(&mut self, text: &str, look: Look, window: &mut Window, cx: &mut App) {
        self.look = look;
        self.set_text(text, window, cx);
        self.select_all(window, cx);
    }

    /// Replaces the text (the caret goes to its end).
    pub fn set_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        let text = SharedString::from(text.to_string());
        if self.look.lines {
            self.area.update(cx, |a, cx| a.set_value(text, window, cx));
        } else {
            self.line.update(cx, |l, cx| l.set_value(text, window, cx));
        }
        let end = self.text(cx).len();
        self.set_selection(end..end, cx);
    }

    /// Replaces the text and selects all of it.
    pub fn set_text_selected(&self, text: &str, window: &mut Window, cx: &mut App) {
        self.set_text(text, window, cx);
        self.select_all(window, cx);
    }

    fn select_all(&self, window: &mut Window, cx: &mut App) {
        if self.look.lines {
            self.area.update(cx, |a, cx| a.select_all(window, cx));
        } else {
            self.line.update(cx, |l, cx| l.select_all(window, cx));
        }
    }

    pub fn text(&self, cx: &App) -> String {
        if self.look.lines {
            self.area.read(cx).value().to_string()
        } else {
            self.line.read(cx).value().to_string()
        }
    }

    /// The selection as byte offsets (empty: the caret).
    pub fn selected_range(&self, cx: &App) -> Range<usize> {
        if self.look.lines {
            self.area.read(cx).selected_range()
        } else {
            self.line.read(cx).selected_range()
        }
    }

    /// The selected part of the text and the byte offset it starts at; `None` when nothing is
    /// selected.
    pub fn selection(&self, cx: &App) -> Option<(usize, String)> {
        let range = self.selected_range(cx);
        (!range.is_empty())
            .then(|| {
                self.text(cx)
                    .get(range.clone())
                    .map(|s| (range.start, s.to_string()))
            })
            .flatten()
    }

    /// Selects `range` (byte offsets, kept to character boundaries and to the text by the kit).
    pub fn set_selection(&self, range: Range<usize>, cx: &mut App) {
        if self.look.lines {
            self.area
                .update(cx, |a, cx| a.set_selected_range(range, cx));
        } else {
            self.line
                .update(cx, |l, cx| l.set_selected_range(range, cx));
        }
    }

    /// The focus handle of the box the open edit is in.
    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.look.lines {
            self.area.read(cx).focus_handle(cx)
        } else {
            self.line.read(cx).focus_handle(cx)
        }
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle(cx).is_focused(window)
    }

    /// The box's events (↵ above all), from either of its two states.
    pub fn subscribe<V: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<V>,
        on: impl Fn(&mut V, &InputEvent, &mut Window, &mut Context<V>) + Clone + 'static,
    ) -> [Subscription; 2] {
        let on_area = on.clone();
        [
            cx.subscribe_in(&self.line, window, move |v, _, e, window, cx| {
                on(v, e, window, cx)
            }),
            cx.subscribe_in(&self.area, window, move |v, _, e, window, cx| {
                on_area(v, e, window, cx)
            }),
        ]
    }

    /// The box, drawn as its [`Look`] says.
    pub fn element(&self) -> AnyElement {
        let Look {
            size,
            line_h,
            lines,
            flush,
        } = self.look;
        if lines {
            let field = area(&self.area, size)
                .line_height(px(line_h))
                .role(RoleOverride::Presentational);
            // The kit pads a text area's lines by 4 px at the sides and none above: pulled out
            // by as much when flush; 2 px above and below as a padded single-line field has.
            if flush {
                div().mx(px(-4.)).child(field).into_any_element()
            } else {
                div().py(px(2.)).child(field).into_any_element()
            }
        } else if flush {
            let field = Input::new(&self.line)
                .appearance(false)
                .small()
                .px(px(0.))
                .py(px(0.))
                .text_size(px(size))
                .line_height(px(line_h))
                .text_color(crate::theme::fg())
                .role(RoleOverride::Presentational);
            Styled::h(field, px(line_h)).into_any_element()
        } else {
            input(&self.line, size)
                .role(RoleOverride::Presentational)
                .into_any_element()
        }
    }
}

pub fn focused(state: &Entity<InputState>, window: &gpui::Window, cx: &gpui::App) -> bool {
    gpui::Focusable::focus_handle(state.read(cx), cx).is_focused(window)
}

/// Whether `event` is the plain Enter that sends what is typed: only with some text (⇧↵ never:
/// it starts a new line in a box of several lines; ⌘↵ neither).
pub fn submits(event: &InputEvent, text: &str) -> bool {
    matches!(
        event,
        InputEvent::PressEnter {
            shift: false,
            secondary: false
        }
    ) && !text.trim().is_empty()
}

/// What a paste into a message box brings besides text: image files copied in Finder (the
/// clipboard's text is only their names), or an image (a screenshot copied with ⌃⇧⌘4) with
/// its file extension. `None`: a paste of text, which the field takes itself.
pub enum Pasted {
    Files(Vec<std::path::PathBuf>),
    Image(Vec<u8>, &'static str),
}

/// For a field's `on_paste`: what the clipboard holds for a box that takes images.
pub fn pasted_media(item: &gpui::ClipboardItem) -> Option<Pasted> {
    let files: Vec<_> = crate::system::pasteboard_files()
        .into_iter()
        .filter(|p| crate::chat_images::is_attachable(p))
        .collect();
    if !files.is_empty() {
        return Some(Pasted::Files(files));
    }
    item.entries().iter().find_map(|e| match e {
        gpui::ClipboardEntry::Image(image) => {
            let ext = match image.format() {
                gpui::ImageFormat::Png => "png",
                gpui::ImageFormat::Jpeg => "jpg",
                gpui::ImageFormat::Webp => "webp",
                gpui::ImageFormat::Gif => "gif",
                gpui::ImageFormat::Bmp => "bmp",
                gpui::ImageFormat::Tiff => "tiff",
                gpui::ImageFormat::Svg => "svg",
                gpui::ImageFormat::Ico => "ico",
                gpui::ImageFormat::Pnm => "pnm",
            };
            Some(Pasted::Image(image.bytes().to_vec(), ext))
        }
        _ => None,
    })
}

/// Whether `event` is the plain Enter of a message box: it sends even with no text (images
/// alone are a message; the receiver decides), while ⇧↵ starts a new line (⌘↵ does
/// nothing).
pub fn sends(event: &InputEvent) -> bool {
    matches!(
        event,
        InputEvent::PressEnter {
            shift: false,
            secondary: false
        }
    )
}
