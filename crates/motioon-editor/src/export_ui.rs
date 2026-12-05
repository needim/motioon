//! Export: the toolbar button and popover (formats, resolution, frame rate), background MP4
//! render, progress and cancel. One format is saved where the user picks; several are
//! written one after another into a folder, one file per format.

use crate::theme::GroupTooltip as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px, relative};
use motioon_media::{BatchItem, BatchOutcome, ExportJob};
use motioon_model::{FormatId, Fps};

use crate::editor::Editor;
use crate::focus::{FocusItem as _, MenuTrap as _};
use crate::theme;
use crate::theme::Appear as _;
use motioon_model::LockExt;

use motioon_media::{FPS_CHOICES, SCALES};

/// One file of an export (the selections in the box may change later, so it keeps its own).
pub struct ExportFile {
    /// The format's name.
    pub label: String,
    pub output: PathBuf,
    pub size: (u32, u32),
}

/// An export in progress or finished (shared with the worker thread): one file per format.
pub struct ExportTask {
    pub files: Vec<ExportFile>,
    /// The file being written.
    pub index: AtomicUsize,
    /// Frames of that file.
    pub done: AtomicI64,
    pub total: AtomicI64,
    pub cancel: AtomicBool,
    /// Per file; `Err` if the export could not start at all.
    pub result: Mutex<Option<Result<Vec<BatchOutcome>, String>>>,
    pub started: Instant,
    pub fps: u32,
}

impl ExportTask {
    pub fn running(&self) -> bool {
        self.result.locked().is_none()
    }

    /// Progress of the whole export between 0 and 1.
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed).max(1);
        let file = (self.done.load(Ordering::Relaxed) as f32 / total as f32).clamp(0.0, 1.0);
        let count = self.files.len().max(1) as f32;
        ((self.index.load(Ordering::Relaxed) as f32 + file) / count).clamp(0.0, 1.0)
    }
}

pub struct ExportUi {
    pub open: bool,
    /// The selected formats (none: the format in the canvas).
    pub formats: Vec<FormatId>,
    pub scale: f64,
    pub fps: u32,
    /// The ready-made export picked (`motioon_media::EXPORT_PRESETS`); a change of size or
    /// frame rate by hand leaves it.
    pub preset: Option<&'static str>,
    /// Its quality (bits a second); `None`: the encoder's choice.
    pub bitrate: Option<u32>,
    /// H.264, HEVC or ProRes 4444 with transparency.
    pub codec: motioon_media::Codec,
    pub task: Option<Arc<ExportTask>>,
}

impl Default for ExportUi {
    fn default() -> Self {
        Self {
            open: false,
            formats: Vec::new(),
            scale: 1.0,
            fps: 30,
            preset: None,
            bitrate: None,
            codec: motioon_media::Codec::H264,
            task: None,
        }
    }
}

fn human_bytes(b: u64) -> String {
    if b >= 1_000_000 {
        format!("{:.1} MB", b as f64 / 1e6)
    } else {
        format!("{} KB", (b as f64 / 1e3).round())
    }
}

fn export_failure_message(error: &str) -> String {
    if error.starts_with("could not create ") {
        "Couldn't export: choose a writable destination folder".into()
    } else {
        format!("Couldn't export: {error}")
    }
}

impl Editor {
    /// The formats to export, in the project's order (none selected: the one in the canvas).
    pub fn export_format_ids(&self) -> Vec<FormatId> {
        let ids: Vec<FormatId> = self
            .base
            .formats
            .iter()
            .filter(|f| self.export.formats.contains(&f.id))
            .map(|f| f.id.clone())
            .collect();
        if ids.is_empty() {
            vec![self.format_id.clone()]
        } else {
            ids
        }
    }

    /// Adds a format to the export or takes it out (the last one stays).
    fn toggle_export_format(&mut self, id: FormatId) {
        let mut ids = self.export_format_ids();
        if let Some(i) = ids.iter().position(|f| *f == id) {
            if ids.len() > 1 {
                ids.remove(i);
            }
        } else {
            ids.push(id);
        }
        self.export.formats = ids;
    }

    /// Suggested file name: "<project>-<format>.mp4" (".mov" for ProRes).
    fn export_file_name(&self) -> String {
        let format = self.export_format_ids().remove(0);
        format!(
            "{}.{}",
            motioon_media::export_stem(&self.base.name, &format.0),
            self.export.codec.extension()
        )
    }

    /// Asks where to save (a file for one format, a folder for several), then starts the export.
    pub fn choose_export_path(&mut self, cx: &mut Context<Self>) {
        let dir = self
            .bundle_dir()
            .and_then(|b| b.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| motioon_model::bundle::home_dir().unwrap_or_default());
        if self.export_format_ids().len() > 1 {
            let rx = crate::system::pick_save_folder(cx, "Export Here");
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(paths))) = rx.await
                    && let Some(folder) = paths.into_iter().next()
                {
                    let _ = this.update(cx, |e, cx| {
                        e.start_export(folder, cx);
                        cx.notify();
                    });
                }
            })
            .detach();
            return;
        }
        let rx = crate::system::export_save_path(&dir, &self.export_file_name());
        let ext = self.export.codec.extension();
        cx.spawn(async move |this, cx| {
            if let Ok(Some(mut path)) = rx.await {
                // The panel can only authorize replacement at the path it returned.
                let replace = path.extension().is_some_and(|e| e == ext);
                if !replace {
                    path.set_extension(ext);
                }
                let _ = this.update(cx, |e, cx| {
                    e.start_export_to(path, replace, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Exports in the background with the selected settings: to the file `target` for one
    /// format, or into the folder `target` for several (one file per format, nothing
    /// overwritten). All files come from the document as it is now.
    pub fn start_export(&mut self, target: PathBuf, cx: &mut gpui::App) {
        self.start_export_to(target, true, cx);
    }

    fn start_export_to(&mut self, target: PathBuf, replace: bool, cx: &mut gpui::App) {
        if self.export.task.as_ref().is_some_and(|t| t.running()) {
            return;
        }
        let root = self.bundle_dir().unwrap_or_default();
        let ids = self.export_format_ids();
        let scale = self.export.scale;
        let codec = self.export.codec;
        let items: Result<Vec<BatchItem>, String> = if ids.len() > 1 {
            motioon_media::plan_batch(
                &self.base,
                &self.inherited,
                root,
                &ids,
                &motioon_media::BatchSettings {
                    comp: None,
                    scale,
                    codec,
                },
                &target,
                &self.base.name,
            )
            .map_err(|e| format!("{e:#}"))
        } else {
            ExportJob::new(
                &self.base,
                &self.inherited,
                root,
                Some(&ids[0]),
                None,
                scale,
            )
            .map(|(mut job, skipped)| {
                job.codec = codec;
                vec![BatchItem {
                    job,
                    output: target,
                    replace,
                    skipped,
                }]
            })
            .map_err(|e| e.to_string())
        };
        let files = items.as_ref().map_or_else(
            |_| Vec::new(),
            |items| {
                items
                    .iter()
                    .map(|i| ExportFile {
                        label: i.job.frame.format.display_name().to_string(),
                        output: i.output.clone(),
                        size: i.job.frame.size,
                    })
                    .collect()
            },
        );
        let task = Arc::new(ExportTask {
            files,
            index: AtomicUsize::new(0),
            done: AtomicI64::new(0),
            total: AtomicI64::new(0),
            cancel: AtomicBool::new(false),
            result: Mutex::new(None),
            started: Instant::now(),
            fps: self.export.fps,
        });
        self.export.task = Some(task.clone());
        let owner = Some(self.window_id);
        crate::running::handle(cx).update(cx, |r, _| r.add_export(owner, task.clone()));
        let items = match items {
            Ok(items) => items,
            Err(e) => {
                *task.result.locked() = Some(Err(e));
                return;
            }
        };
        let fps = Fps::new(self.export.fps, 1);
        let bitrate = self.export.bitrate;
        if let Ok(n) = items[0].job.frame_count(fps) {
            task.total.store(n, Ordering::Relaxed);
        }
        std::thread::spawn(move || {
            let history = items[0].job.root.clone();
            let outcomes =
                motioon_media::export_batch(&items, fps, bitrate, Some(&history), &mut |p| {
                    task.index.store(p.index, Ordering::Relaxed);
                    task.done.store(p.done, Ordering::Relaxed);
                    task.total.store(p.total, Ordering::Relaxed);
                    !task.cancel.load(Ordering::Relaxed)
                });
            *task.result.locked() = Some(Ok(outcomes));
        });
    }

    pub fn cancel_export(&mut self) {
        if let Some(t) = &self.export.task {
            t.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The "Export" button in the toolbar; shows progress while an export is running.
    pub fn export_button(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let task = self.export.task.clone();
        let running = task.as_ref().is_some_and(|t| t.running());
        let open = self.export.open;
        let button = div()
            .id("export-button")
            .group_tooltip("toolbar", "Export video")
            .relative()
            .child(crate::debug_control::target("export-button"))
            .flex_none()
            .relative()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(11.))
            .h(px(28.))
            .rounded_full()
            .text_size(px(theme::TEXT_XS))
            .font_weight(FontWeight::MEDIUM)
            .map(|d| {
                if running {
                    d.bg(theme::card())
                        .border_1()
                        .border_color(theme::accent_bg_strong())
                        .text_color(theme::fg())
                } else {
                    d.bg(if open {
                        theme::accent_hover()
                    } else {
                        theme::accent()
                    })
                    .hover(|s| s.bg(theme::accent_hover()))
                    .active(|s| s.bg(theme::accent_pressed()))
                    .text_color(theme::on_accent())
                }
            })
            // Progress filling in the background while running. gpui `overflow_hidden` does not clip to
            // rounded corners (only to the rectangle), so the fill itself is pill-shaped and at least as
            // wide as it is tall: its corners line up with the button's edge.
            .when_some(task.as_ref().filter(|_| running), |d, t| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .min_w(px(26.))
                        .w(relative(t.fraction()))
                        .rounded_full()
                        .bg(theme::accent_bg_strong()),
                )
            })
            .child(div().relative().flex().items_center().gap(px(6.)).map(|d| {
                match task.as_ref().filter(|_| running) {
                    Some(t) => d.child(theme::spinner(13., theme::accent_text())).child(
                        theme::num(div())
                            .child(crate::presentation::percent(f64::from(t.fraction()))),
                    ),
                    None => d
                        .child(theme::icon("export", 13.).text_color(theme::on_accent()))
                        .child("Export"),
                }
            }))
            .into_any_element();
        let menu_height = f32::from(window.viewport_size().height) - 16.;
        let menu = open.then(|| {
            div()
                .relative()
                .child(crate::debug_control::target("export-popup"))
                .child(
                    div()
                        .id("export-menu")
                        .menu_trap(
                            "export-menu",
                            &self.focus_items.container("export-menu", cx),
                        )
                        .w(px(320.))
                        .max_h(px(menu_height))
                        .p(px(14.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .rounded(px(theme::RADIUS_LG))
                        .bg(theme::raised())
                        .border_1()
                        .border_color(theme::border())
                        .shadow_lg()
                        .child(
                            div()
                                .id("export-scroll")
                                // The border and padding stay visible while long format
                                // lists scroll all the way to the export controls.
                                .max_h(px(menu_height - 30.))
                                .overflow_y_scroll()
                                .child(self.export_panel(cx)),
                        )
                        .popup_in("export-menu-in", true),
                )
                .into_any_element()
        });
        let editor = cx.entity().downgrade();
        // The press on the button opens and closes it; a press outside or Escape closes it.
        crate::popover::popover("export-popover", open, menu, button, move |open, cx| {
            let _ = editor.update(cx, |this, cx| {
                this.export.open = open;
                // One of the two at a time.
                if open {
                    this.mcp_menu = false;
                }
                cx.notify();
            });
        })
        .anchor(gpui::Anchor::TopRight)
        .offset(px(6.))
        .flex_none()
        .into_any_element()
    }

    fn export_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let task = self.export.task.clone();
        let running = task.as_ref().is_some_and(|t| t.running());
        let selected = self.export_format_ids();
        let duration = self
            .base
            .main_composition()
            .map_or(0.0, |c| c.duration.as_secs_f64());
        let frames = (duration * self.export.fps as f64).ceil() as i64;
        let has_audio = self
            .base
            .main_composition()
            .is_some_and(|c| self.base.has_sound(c));

        let label = |text: &'static str| {
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::muted())
                .child(text)
        };
        let field = |name: &'static str, control: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(label(name))
                // The segmented control is as wide as its content (so it does not fill the row and leave a gap on the right).
                .child(div().flex().child(control))
        };

        // One row per format in a card; several can be ticked (one file each).
        let count = self.base.formats.iter().filter(|f| f.enabled).count();
        let formats = div()
            .flex()
            .flex_col()
            .p(px(3.))
            .rounded(px(theme::RADIUS))
            .bg(theme::card())
            .children(self.base.formats.iter().filter(|f| f.enabled).map(|f| {
                let id = f.id.clone();
                let on = selected.contains(&f.id);
                let name = f.display_name().to_string();
                let (w, h) = f.output_size(self.export.scale);
                div()
                    .id(SharedString::from(format!("export-format-{}", f.id)))
                    .relative()
                    .child(crate::debug_control::target(format!(
                        "export-format:{}",
                        f.id
                    )))
                    .group("check-row")
                    .h(px(30.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .rounded(px(theme::RADIUS - 2.))
                    .text_size(px(12.5))
                    .text_color(if on { theme::fg() } else { theme::fg2() })
                    .child(crate::shape_ui::checkbox(on))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(name),
                    )
                    .child(
                        theme::num(div())
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(theme::faint())
                            .child(format!("{w}×{h}")),
                    )
                    .when(!running, |d| {
                        d.focus_item(&self.focus_items, format!("export-format-{}", f.id), cx)
                            .hover(|s| s.bg(theme::hover()))
                            .active(|s| s.bg(theme::pressed()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_export_format(id.clone());
                                cx.notify();
                            }))
                    })
            }))
            .into_any_element();
        // "All" / "Current only" next to the label, when there is a choice.
        let all = selected.len() == count;
        let pick_all = (count > 1 && !running).then(|| {
            div()
                .id("export-formats-all")
                .px(px(6.))
                .h(px(20.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .text_size(px(11.))
                .text_color(theme::accent_text())
                .hover(|s| s.bg(theme::hover()))
                .child(if all { "Current only" } else { "All" })
                .focus_item(&self.focus_items, "export-formats-all", cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.export.formats = if all {
                        vec![this.format_id.clone()]
                    } else {
                        this.base
                            .formats
                            .iter()
                            .filter(|f| f.enabled)
                            .map(|f| f.id.clone())
                            .collect()
                    };
                    cx.notify();
                }))
        });
        // Not chosen while an export runs: what it was started with stays shown.
        let scales = theme::segmented("export-scale")
            .children(SCALES.iter().map(|&(s, name)| {
                theme::tab(name, (self.export.scale - s).abs() < 1e-6)
                    .disabled(running)
                    .when(!running, |t| {
                        t.focus_item(&self.focus_items, format!("export-scale-{name}"), cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.export.scale = s;
                        this.export.preset = None;
                        this.export.bitrate = None;
                        cx.notify();
                    }))
            }))
            .into_any_element();
        let fps = theme::segmented("export-fps")
            .children(FPS_CHOICES.iter().map(|&f| {
                theme::tab(f.to_string(), self.export.fps == f)
                    .child(crate::debug_control::target(format!("export-fps-{f}")))
                    .disabled(running)
                    .when(!running, |t| {
                        t.focus_item(&self.focus_items, format!("export-fps-{f}"), cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.export.fps = f;
                        this.export.preset = None;
                        this.export.bitrate = None;
                        cx.notify();
                    }))
            }))
            .into_any_element();

        // The kind of file: H.264 plays everywhere, HEVC is smaller, ProRes 4444 keeps
        // transparency (the background left out) for editing programs.
        let codecs = theme::segmented("export-codec")
            .children(motioon_media::Codec::ALL.iter().map(|&c| {
                theme::tab(c.label(), self.export.codec == c)
                    .flex_1()
                    .child(crate::debug_control::target(format!(
                        "export-codec:{}",
                        c.id()
                    )))
                    .disabled(running)
                    .when(!running, |t| {
                        t.focus_item(&self.focus_items, format!("export-codec-{}", c.id()), cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.export.codec = c;
                        cx.notify();
                    }))
            }))
            .into_any_element();
        let codec_note = self.export.codec.has_alpha().then(|| {
            div()
                .text_size(px(11.5))
                .text_color(theme::muted())
                .child(self.export.codec.note())
        });

        // Ready-made exports: each picks the format of its shape, the size, frame rate and
        // quality. One with no format of its shape in the project is dimmed.
        let presets = div().flex().flex_wrap().gap(px(4.)).children(
            motioon_media::EXPORT_PRESETS.iter().map(|p| {
                let format = p
                    .format_for(&self.base, Some(&self.format_id))
                    .map(|f| f.id.clone());
                let usable = format.is_some() && !running;
                theme::pill(
                    SharedString::from(format!("export-preset-{}", p.id)),
                    p.name,
                    self.export.preset == Some(p.id),
                )
                .relative()
                .child(crate::debug_control::target(format!(
                    "export-preset:{}",
                    p.id
                )))
                .when(self.export.preset == Some(p.id), |d| {
                    d.child(crate::debug_control::target("export-preset-picked"))
                })
                .border_1()
                .border_color(theme::border())
                .when(format.is_none(), |d| d.opacity(0.4))
                .tooltip(if format.is_some() {
                    p.note.to_string()
                } else {
                    format!(
                        "{} (no format of this shape: add one with the gear)",
                        p.note
                    )
                })
                .when(usable, |d| {
                    let (scale, fps, bitrate, id) = (p.scale, p.fps, p.bitrate(), p.id);
                    d.focus_item(&self.focus_items, format!("export-preset-{id}"), cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(f) = format.clone() {
                                this.export.formats = vec![f];
                            }
                            this.export.scale = scale;
                            this.export.fps = fps;
                            this.export.bitrate = bitrate;
                            this.export.preset = Some(id);
                            cx.notify();
                        }))
                })
            }),
        );

        let summary = theme::mixed(format!(
            "{:.1}s · {frames} frames · {}{}",
            duration,
            self.export.codec.label(),
            if has_audio { " + AAC" } else { "" },
        ))
        .text_size(px(11.))
        .text_color(theme::faint());

        // Status: running, done (per file) or error.
        let status: Option<AnyElement> =
            task.as_ref().map(|t| {
                let result = t.result.locked().clone();
                match result {
                    None => self.export_progress(t).into_any_element(),
                    Some(Ok(outcomes)) => {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .children(t.files.iter().zip(outcomes).enumerate().map(
                                |(i, (file, outcome))| export_file_row(i, file, &outcome, t.fps),
                            ))
                            .into_any_element()
                    }
                    Some(Err(e)) => div()
                        .id("export-error")
                        .p(px(8.))
                        .rounded(px(theme::RADIUS))
                        .bg(theme::danger_bg())
                        .text_size(px(11.5))
                        .text_color(theme::danger_text())
                        .child(export_failure_message(&e))
                        .tooltip(theme::tooltip(e))
                        .into_any_element(),
                }
            });

        let action = if running {
            div()
                .id("export-cancel")
                .relative()
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .rounded(px(theme::RADIUS))
                .bg(theme::card())
                .border_1()
                .border_color(theme::border())
                .hover(|s| s.bg(theme::hover()))
                .text_size(px(12.))
                .text_color(theme::fg2())
                .child(crate::debug_control::target("export-cancel"))
                .child(theme::icon("x", 13.).text_color(theme::muted()))
                .child("Cancel")
                .focus_item(&self.focus_items, "export-cancel", cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.cancel_export();
                    cx.notify();
                }))
        } else {
            div()
                .id("export-start")
                .relative()
                .child(crate::debug_control::target("export-start"))
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .rounded(px(theme::RADIUS))
                .bg(theme::accent())
                .hover(|s| s.bg(theme::accent_hover()))
                .active(|s| s.bg(theme::accent_pressed()))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::on_accent())
                .child(theme::icon("export", 13.).text_color(theme::on_accent()))
                .child(match selected.len() {
                    1 => "Export…".to_string(),
                    n => format!("Export {n} Files…"),
                })
                .focus_item(&self.focus_items, "export-start", cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.choose_export_path(cx);
                    cx.notify();
                }))
        };

        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::fg())
                            .child("Export"),
                    )
                    .child(summary),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(label("Ready-made"))
                    .child(presets),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(label(match selected.len() {
                                1 => "Format",
                                _ => "Formats",
                            }))
                            .children(pick_all),
                    )
                    .child(formats),
            )
            // Resolution and frame rate side by side: they apply to every file.
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(div().flex_1().child(field("Resolution", scales)))
                    .child(div().flex_1().child(field("Frame rate", fps))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(field("File", codecs))
                    .children(codec_note),
            )
            .children(status)
            .child(action)
            .into_any_element()
    }

    /// The running export: "2/3 · Square", "180/300 frames" and a bar for the whole export.
    fn export_progress(&self, t: &ExportTask) -> gpui::Div {
        let index = t
            .index
            .load(Ordering::Relaxed)
            .min(t.files.len().saturating_sub(1));
        let done = t.done.load(Ordering::Relaxed);
        let total = t.total.load(Ordering::Relaxed);
        let file = t.files.get(index);
        let count = t.files.len();
        // Several files: which one and its format on the left, its frames on the right. One
        // file: its name, and frames with the time left.
        let (left, right) = if count > 1 {
            (
                format!(
                    "{}/{count} · {}",
                    index + 1,
                    file.map_or("", |f| f.label.as_str())
                ),
                format!("{done}/{total} frames"),
            )
        } else {
            let file_name = file
                .and_then(|f| f.output.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let elapsed = t.started.elapsed().as_secs_f64();
            let right = match (done > 3).then(|| elapsed / done as f64 * (total - done) as f64) {
                Some(s) => format!("{done}/{total} · ~{}s", s.ceil() as u64),
                None => format!("{done}/{total}"),
            };
            (file_name, right)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(11.5))
                    .text_color(theme::fg2())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(theme::mixed(left)),
                    )
                    .child(
                        theme::num(div())
                            .flex_none()
                            .text_color(theme::muted())
                            .child(right),
                    ),
            )
            .child(
                div()
                    .h(px(4.))
                    .w_full()
                    .rounded_full()
                    .bg(theme::card())
                    .child(
                        div()
                            .h_full()
                            .w(relative(t.fraction()))
                            .rounded_full()
                            .bg(theme::accent()),
                    ),
            )
    }
}

/// One file of a finished export: written (with Show in Finder), failed, or not written
/// because the export was canceled.
fn export_file_row(i: usize, file: &ExportFile, outcome: &BatchOutcome, fps: u32) -> AnyElement {
    let output = match outcome {
        BatchOutcome::Done(stats) => &stats.output,
        _ => &file.output,
    };
    let file_name = output
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let (icon, tone, bg, note) = match outcome {
        BatchOutcome::Done(stats) => (
            "circle-check",
            theme::success(),
            theme::success_bg(),
            format!(
                "{}×{} · {fps} fps · {}{}",
                file.size.0,
                file.size.1,
                human_bytes(stats.bytes),
                if stats.unrecorded.is_some() {
                    " · not in the history of exports"
                } else {
                    ""
                }
            ),
        ),
        BatchOutcome::Failed(e) => (
            "circle-alert",
            theme::danger_text(),
            theme::danger_bg(),
            export_failure_message(e),
        ),
        BatchOutcome::Cancelled => (
            "x",
            theme::muted(),
            theme::card(),
            "Canceled (nothing kept)".to_string(),
        ),
        BatchOutcome::NotStarted => (
            "x",
            theme::muted(),
            theme::card(),
            "Not exported (canceled)".to_string(),
        ),
    };
    let done = matches!(outcome, BatchOutcome::Done(_));
    let path = output.clone();
    div()
        .id(("export-outcome", i))
        .flex()
        .items_center()
        .gap(px(8.))
        .p(px(8.))
        .rounded(px(theme::RADIUS))
        .bg(bg)
        .when_some(
            match outcome {
                BatchOutcome::Failed(e) => Some(e.clone()),
                BatchOutcome::Done(stats) => stats
                    .unrecorded
                    .as_ref()
                    .map(|e| format!("Not added to the project's history of exports: {e}")),
                _ => None,
            },
            |d, e| d.tooltip(theme::tooltip(e)),
        )
        .child(theme::icon(icon, 15.).text_color(tone))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::fg())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(if done { file_name } else { file.label.clone() }),
                )
                .child(
                    div()
                        .id(("export-note", i))
                        .w_full()
                        .min_w_0()
                        .text_size(px(11.))
                        .text_color(if done { theme::muted() } else { tone })
                        .when(matches!(outcome, BatchOutcome::Failed(_)), |d| {
                            d.max_h(px(72.)).overflow_y_scroll()
                        })
                        .child(if matches!(outcome, BatchOutcome::Failed(_)) {
                            div().child(note)
                        } else {
                            theme::mixed(note)
                        }),
                ),
        )
        .when(done, |d| {
            d.child(
                theme::icon_button(
                    SharedString::from(format!("export-reveal-{i}")),
                    "folder-open",
                    "Show in Finder",
                    true,
                )
                .on_click(move |_, _, _| crate::system::reveal(&path)),
            )
        })
        .into_any_element()
}
