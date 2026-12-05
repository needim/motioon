//! The project editor's own control-file commands (`debug_control::on_command`): they set
//! the editor up the way a scenario starts, each run once when its line is read.
//!
//!   select [ID,ID…]          selects these layers, the first one primary (none: nothing)
//!   time SECONDS             moves the playhead
//!   zoom FACTOR              zooms the canvas (1 fits the picture)
//!   render-size              writes the preview's pixel size to `<control file>.render`
//!   enter ID                 enters a precomp layer
//!   format ID                switches to a format
//!   format-menu              opens the format settings
//!   left-tab NAME            definitions, media, elements, background, sfx, captions, storyboard
//!   right-tab NAME           inspector, assistant
//!   inspector-scroll PX      scrolls the Inspector down
//!   segment LAYER PATH INDEX [EASING]   selects a transition (and sets its easing)
//!   field PATH;COMPONENT;DISPLAY;TEXT;SAVE   types into the selected layer's field (saved when SAVE is 1)
//!   color-picker PATH        opens the picker of the selected layer's color field (with
//!                            nothing selected, of the background's: `fill.color`)
//!   export-formats ID,ID     the formats the export box exports (then its path is a folder)
//!   export [PATH]            opens the export box; with a path, starts the export too
//!   overlay palette[:QUERY] | shortcuts[:QUERY] | history
//!   import PATH[,PATH]       files as if dropped on the canvas
//!   attach PATH              an image attached to the Assistant's message
//!   chat done|busy|stream    a sample chat in the Assistant
//!   ask QUESTION|CHOICE|…    a question as an agent's ask_user puts it (the answer goes to
//!                            `.cache/answer.txt` in the bundle)
//!   agent ID                 the Assistant's agent (claude, codex)
//!   prompt TEXT              sends TEXT to the Assistant (`\n` for a new line)

use std::path::PathBuf;

use super::*;
use crate::debug_control::Handled;

impl Editor {
    /// Runs `line` if it is one of the editor's commands (see the module's list).
    pub fn debug_command(
        &mut self,
        line: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Handled {
        let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
        let rest = rest.trim();
        let ready = self.image.is_some();
        let result = match name {
            "select" => {
                let ids = rest
                    .split(',')
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(LayerId::from)
                    .collect();
                self.select_list(ids);
                Ok(())
            }
            // The canvas zoom (1 fits the picture), and the preview's pixel size written next
            // to the control file (`.render`) for a test to read.
            "zoom" => rest
                .parse::<f64>()
                .map(|z| {
                    self.canvas_view.zoom = z;
                    self.canvas_view.pan = (0.0, 0.0);
                })
                .map_err(|_| format!("'{rest}' is not a zoom")),
            "render-size" => match crate::debug_control::control_path() {
                Some(path) => {
                    let (w, h) = self.render_size;
                    std::fs::write(format!("{}.render", path.display()), format!("{w} {h}"))
                        .map_err(|e| e.to_string())
                }
                None => Err("no control file".into()),
            },
            "time" => rest
                .parse::<f64>()
                .map(|t| self.t = t)
                .map_err(|_| format!("'{rest}' is not a number of seconds")),
            "enter" => {
                self.enter_precomp(&rest.into());
                Ok(())
            }
            "format" => {
                self.set_format(rest.into());
                Ok(())
            }
            "format-menu" => {
                self.format_bar.menu = true;
                Ok(())
            }
            "left-tab" => left_tab(rest).map(|tab| self.left_tab = tab),
            "right-tab" => right_tab(rest).map(|tab| self.right_tab = tab),
            "inspector-scroll" => rest
                .parse::<f32>()
                .map(|y| {
                    self.inspector_scroll
                        .set_offset(gpui::point(gpui::px(0.), gpui::px(-y)))
                })
                .map_err(|_| format!("'{rest}' is not a number of pixels")),
            "segment" if !ready => return Handled::NotYet("no picture yet".into()),
            "segment" => match rest.split_whitespace().collect::<Vec<_>>()[..] {
                [layer, path, index, ref ease @ ..] => match index.parse() {
                    Ok(index) => {
                        self.select_segment(layer.into(), path.to_string(), index);
                        match ease.first().map(|e| e.parse::<Easing>()) {
                            Some(Ok(ease)) => {
                                self.set_segment_ease(ease);
                                Ok(())
                            }
                            Some(Err(_)) => Err(format!("unknown easing '{}'", ease[0])),
                            None => Ok(()),
                        }
                    }
                    Err(_) => Err(format!("'{index}' is not a transition's index")),
                },
                _ => Err("expected LAYER PATH INDEX [EASING]".into()),
            },
            "field" | "color-picker" | "export" if !ready => {
                return Handled::NotYet("no picture yet".into());
            }
            "field" if self.selection.is_none() => Err("no layer is selected".into()),
            "field" => self.debug_field(rest, window, cx),
            "color-picker" => self.debug_color_picker(rest),
            "export-formats" => {
                self.export.open = true;
                self.export.formats = rest.split(',').map(|i| i.trim().into()).collect();
                Ok(())
            }
            "export" => {
                self.export.open = true;
                if !rest.is_empty() {
                    self.start_export(rest.into(), cx);
                }
                Ok(())
            }
            "overlay" => self.debug_overlay(rest, window, cx),
            "import" => {
                let paths: Vec<PathBuf> = rest.split(',').map(PathBuf::from).collect();
                self.import_files(&paths);
                Ok(())
            }
            "attach" => {
                self.attach_images(&[PathBuf::from(rest)]);
                Ok(())
            }
            "chat" => {
                self.right_tab = RightTab::Assistant;
                self.debug_chat(rest);
                Ok(())
            }
            "ask" => {
                self.debug_ask(rest);
                Ok(())
            }
            "agent" => rest
                .parse()
                .map(|kind| self.assistant.kind = kind)
                .map_err(|_| format!("unknown agent '{rest}'. Options: claude, codex")),
            "prompt" => {
                self.right_tab = RightTab::Assistant;
                let text = rest.replace("\\n", "\n");
                let input = self.assistant.input.clone();
                input.update(cx, |i, cx| i.set_value(text, window, cx));
                self.submit_prompt(window, cx);
                Ok(())
            }
            _ => return Handled::NotMine,
        };
        cx.notify();
        match result {
            Ok(()) => Handled::Done,
            Err(why) => Handled::Refused(why),
        }
    }

    /// Opens the color picker of the selected layer's color field `path`, or with nothing
    /// selected, of the open composition's background.
    fn debug_color_picker(&mut self, path: &str) -> Result<(), String> {
        use crate::color_picker::ColorRef;
        let target = match &self.selection {
            Some(id) => {
                self.project
                    .find_layer(id)
                    .ok_or_else(|| format!("no layer '{id}'"))?;
                ColorRef::layer(id, path)
            }
            None => ColorRef::Background(path.to_string()),
        };
        let color = self
            .color_of(&target)
            .ok_or_else(|| format!("no color at '{path}'"))?;
        self.toggle_color_picker(target, color);
        Ok(())
    }
}

fn right_tab(name: &str) -> Result<RightTab, String> {
    match name {
        "inspector" => Ok(RightTab::Inspector),
        "assistant" => Ok(RightTab::Assistant),
        _ => Err(format!(
            "unknown tab '{name}'. Options: inspector, assistant"
        )),
    }
}

fn left_tab(name: &str) -> Result<LeftTab, String> {
    Ok(match name {
        // "definitions": the tab's name before it was Project, in older control files.
        "project" | "definitions" => LeftTab::Project,
        "media" => LeftTab::Media,
        "elements" => LeftTab::Elements,
        "background" => LeftTab::Background,
        "sfx" => LeftTab::Sfx,
        "captions" => LeftTab::Captions,
        "storyboard" => LeftTab::Storyboard,
        _ => {
            return Err(format!(
                "unknown tab '{name}'. Options: project (definitions), media, elements, background, sfx, captions, storyboard"
            ));
        }
    })
}
