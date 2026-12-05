//! The code of a saved script or a custom shader, in a window of its own: colored, with line
//! numbers. ⌘S saves: a script is run with the new code and a shader is compiled, and either
//! is kept only if that works; otherwise the error stays at the bottom of the window and the
//! code as it was keeps working. One window per script or shader.

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, WeakEntity, Window, actions, div,
    prelude::*, px,
};

use gpui_kit::component::input::{
    EditorState, RangeDecoration, RangeDecorationCollection, RangeDecorationStyle,
};

use crate::code_highlight::CodeLang;
use crate::editor::Editor;
use crate::theme;

actions!(code_window, [SaveCode, CloseCode]);

const CONTEXT: &str = "CodeWindow";

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("cmd-s", SaveCode, Some(CONTEXT)),
        KeyBinding::new("cmd-w", CloseCode, Some(CONTEXT)),
    ]
}

pub struct CodeWindow {
    editor: WeakEntity<Editor>,
    key: CodeKey,
    title: String,
    /// gpui-kit's code editor (`kit_field::code_state`).
    input: Entity<EditorState>,
    /// The red band across the line the last error names.
    error_band: RangeDecorationCollection,
    /// The code as it was opened or last saved: anything else is not saved yet.
    saved: String,
    /// The last save that did not work: the whole message.
    error: Option<String>,
    /// What the last save that worked said.
    done: Option<String>,
    focus: FocusHandle,
}

impl CodeWindow {
    fn new(
        editor: WeakEntity<Editor>,
        key: CodeKey,
        code: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let lang = key.lang();
        let mut error_band = None;
        let input = cx.new(|cx| {
            let mut input = crate::kit_field::code_state(lang, window, cx);
            // Opened at the top (a field of several lines puts the cursor at its start).
            input.set_value(code.clone(), window, cx);
            error_band = Some(input.create_range_decorations_collection(Vec::new(), cx));
            input
        });
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        Self {
            editor,
            title: key.title(),
            key,
            input,
            error_band: error_band.expect("made with the editor's state"),
            saved: code,
            error: None,
            done: None,
            focus: cx.focus_handle(),
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.input.read(cx).value() != self.saved
    }

    fn save(&mut self, _: &SaveCode, _: &mut Window, cx: &mut Context<Self>) {
        self.save_now(cx);
    }

    /// Saves the code as it is: whether it was kept (it runs or compiles).
    fn save_now(&mut self, cx: &mut Context<Self>) -> bool {
        let code = self.input.read(cx).value().to_string();
        let key = self.key.clone();
        let result = self
            .editor
            .update(cx, |editor, cx| {
                let r = editor.try_save_code(&key, &code);
                cx.notify();
                r
            })
            .unwrap_or_else(|_| Err("the project window is closed".into()));
        let saved = result.is_ok();
        let line = result.as_ref().err().and_then(|e| error_line(e));
        self.mark_error(line, cx);
        match result {
            Ok(done) => {
                self.saved = code;
                self.error = None;
                self.done = Some(done);
            }
            Err(e) => {
                self.error = Some(e);
                self.done = None;
            }
        }
        cx.notify();
        saved
    }

    fn close(&mut self, _: &CloseCode, window: &mut Window, cx: &mut Context<Self>) {
        self.request_close(window, cx);
    }

    /// Closes the window; with changes that are not saved, asks first: Save (closes only
    /// if the code runs or compiles), Don't Save, or Cancel.
    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty(cx) {
            window.remove_window();
            return;
        }
        // 0 Save, 1 Don't Save, 2 Cancel.
        let answer = crate::system::ask(
            window,
            cx,
            &format!("Save the changes to {}?", self.title),
            "If you don't save them, they are lost.",
            &["Save", "Don't Save", "Cancel"],
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let close = match answer {
                    0 => this.save_now(cx),
                    1 => true,
                    _ => false,
                };
                if close {
                    window.remove_window();
                }
            });
        })
        .detach();
    }

    /// Back to the code as it was last saved.
    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.saved.clone();
        self.input
            .update(cx, |i, cx| i.set_value(saved, window, cx));
        self.mark_error(None, cx);
        self.error = None;
        cx.notify();
    }

    /// Marks the line (from 1) an error names with a red band across its text; `None` clears
    /// it. (A kit diagnostic of the line drew nothing here, so the band is the mark.)
    fn mark_error(&mut self, line: Option<usize>, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value();
        // The line's bytes, with its line break.
        let span = line.and_then(|line| {
            let start = text
                .split_inclusive('\n')
                .take(line - 1)
                .map(str::len)
                .sum::<usize>();
            let rest = text.get(start..)?;
            (start < text.len()).then(|| (start, rest.find('\n').map_or(rest.len(), |n| n + 1)))
        });
        let mut band: gpui::Hsla = theme::danger().into();
        band.a = 0.16;
        self.error_band.set(
            span.map(|(start, len)| {
                RangeDecoration::new(start..start + len)
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(band)
            })
            .into_iter()
            .collect(),
            cx,
        );
    }
}

impl Focusable for CodeWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CodeWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.dirty(cx);
        window.set_window_title(&format!("{}{}", self.title, if dirty { " •" } else { "" }));
        let button = |id: &'static str, label: String, primary: bool| {
            div()
                .id(id)
                .relative()
                .child(crate::debug_control::target(id))
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(theme::RADIUS))
                .text_size(px(12.))
                .when(primary, |d| {
                    d.bg(theme::accent())
                        .text_color(theme::on_accent())
                        .hover(|s| s.bg(theme::accent_hover()))
                })
                .when(!primary, |d| {
                    d.bg(theme::card())
                        .text_color(theme::fg2())
                        .hover(|s| s.bg(theme::hover()))
                })
                .child(label)
        };
        let status = match (&self.error, dirty, &self.done) {
            (Some(_), _, _) => ("Not saved: the code below has an error", theme::danger()),
            (None, true, _) => ("Not saved", theme::muted()),
            (None, false, Some(_)) => ("Saved", theme::muted()),
            (None, false, None) => ("", theme::muted()),
        };
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::close))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::surface())
            .text_color(theme::fg())
            // Title bar: the traffic lights sit at its left.
            .child(
                div()
                    .h(px(44.))
                    .flex_none()
                    .pl(px(84.))
                    .pr(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(status.1)
                            .child(status.0),
                    )
                    .when(dirty, |d| {
                        d.child(button("code-revert", "Revert".into(), false).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.revert(window, cx);
                            }),
                        ))
                    })
                    .child(
                        button(
                            "code-save",
                            crate::commands::with_keys("Save", &SaveCode, cx),
                            true,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save(&SaveCode, window, cx);
                        })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p(px(8.))
                    .bg(theme::bg())
                    .relative()
                    .child(crate::debug_control::target("code-editor"))
                    .child(crate::kit_field::code(&self.input, 12.5, theme::MONO)),
            )
            .when_some(self.error.clone(), |d, error| {
                // The target outside the scrolling element (see `debug_control::target`).
                d.child(
                    div()
                        .relative()
                        .flex_none()
                        .child(crate::debug_control::target("code-error"))
                        .child(
                            div()
                                .id("code-error")
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .px(px(12.))
                                .py(px(8.))
                                .border_t_1()
                                .border_color(theme::danger())
                                .bg(theme::card())
                                .font_family("Menlo")
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(theme::danger())
                                .children(error.lines().map(|l| {
                                    div().whitespace_nowrap().child(l.replace(' ', "\u{a0}"))
                                })),
                        ),
                )
            })
    }
}

/// The line (from 1) an error names: `wgsl:12:5` from the shader compiler, `line 3` from
/// a script.
fn error_line(message: &str) -> Option<usize> {
    let number = |rest: &str| -> Option<usize> {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok().filter(|n| *n > 0)
    };
    message.lines().find_map(|l| {
        if let Some(i) = l.find("wgsl:") {
            return number(&l[i + 5..]);
        }
        l.find("line ").and_then(|i| number(&l[i + 5..]))
    })
}

/// What a code window holds: a script (by its id), a shader (by its name) or the storyboard.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CodeKey {
    Script(String),
    Shader(String),
    Storyboard,
}

impl CodeKey {
    pub fn lang(&self) -> CodeLang {
        match self {
            CodeKey::Script(_) => CodeLang::JavaScript,
            CodeKey::Shader(_) => CodeLang::Wgsl,
            CodeKey::Storyboard => CodeLang::Markdown,
        }
    }

    fn title(&self) -> String {
        match self {
            CodeKey::Script(id) => format!("Script · {id}"),
            CodeKey::Shader(name) => format!("Shader · {name}"),
            CodeKey::Storyboard => "Storyboard".into(),
        }
    }
}

/// The key as one word, which names the panel's open rows and their controls
/// (`script-edit:<key>`): the script's id, `shader:<name>`, or `storyboard:`.
impl std::fmt::Display for CodeKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodeKey::Script(id) => f.write_str(id),
            CodeKey::Shader(name) => write!(f, "shader:{name}"),
            CodeKey::Storyboard => f.write_str("storyboard:"),
        }
    }
}

impl Editor {
    /// Opens the code of a script or shader in its own window, or brings its window to the
    /// front if it is open.
    pub fn open_code_window(&mut self, key: CodeKey, code: String, cx: &mut Context<Self>) {
        if let Some(handle) = self.code_windows.get(&key)
            && handle
                .update(cx, |_, window, _| crate::windows::activate(window))
                .is_ok()
        {
            return;
        }
        let editor = cx.entity().downgrade();
        let window_key = key.clone();
        let kind = crate::windows::Kind {
            title: key.title().into(),
            size: (760., 640.),
            min: Some((420., 240.)),
            place: crate::windows::Place::Centered,
            traffic_lights: (14., 15.),
            control: crate::windows::Control::Suffix(".code"),
        };
        let opened = crate::windows::open(cx, kind, move |window, cx| {
            let view = cx.new(|cx| CodeWindow::new(editor, window_key, code, window, cx));
            let focus = view.read(cx).input.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            // The close button asks too when there are changes that are not saved.
            let weak = view.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                let Some(view) = weak.upgrade() else {
                    return true;
                };
                if !view.read(cx).dirty(cx) {
                    return true;
                }
                view.update(cx, |w, cx| w.request_close(window, cx));
                false
            });
            view
        });
        match opened {
            Ok(handle) => {
                self.code_windows.insert(key, handle);
            }
            Err(e) => self.notify_error(format!("The code window did not open: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::error_line;

    #[test]
    fn the_error_line_is_read_from_shader_and_script_errors() {
        let shader = "error: expected expression, found ';'\n  ┌─ wgsl:7:12\n  │";
        assert_eq!(error_line(shader), Some(7));
        assert_eq!(
            error_line("SyntaxError: unexpected token\n    at line 3:9"),
            Some(3)
        );
        assert_eq!(error_line("the script did not return an array"), None);
    }
}
