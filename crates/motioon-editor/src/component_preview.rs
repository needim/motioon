//! A component seen on the Components and App library pages: its own document, drawn by the
//! engine in its formats with the workspace's brand. The one open is played (in a loop); each
//! card shows a still of it.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use gpui::{RenderImage, Window};
use motioon_media::{Backdrop, FrameDrawer, Framing};
use motioon_model::workspace::Workspace;
use motioon_model::{Brand, Project, Time};

use crate::frame_worker::Turn;

fn document(doc: &str) -> Option<Project> {
    serde_json::from_str(doc).ok()
}

fn resource_root(dir: &Path, w: &Workspace, id: &str) -> std::path::PathBuf {
    if w.components.iter().any(|c| c.id == id && c.packaged) {
        motioon_model::component_package::root(dir, id)
    } else {
        dir.to_path_buf()
    }
}

/// The format a component is first shown in: its main one.
fn first_format(project: &Project) -> Option<String> {
    project.main_format().map(|f| f.id.0.clone())
}

fn picture(pixels: image::RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

/// One frame of `project` in `format` at `t`, `height` pixels high (never more than the
/// format's own): its pixels, made on a drawing thread. Its bindings (`brand.…`) read
/// `inherited`, the workspace's brand kit, as a project in the workspace does. Where the
/// component draws nothing it is see-through, as it is over a video, and its background shows
/// only where a project shows it too: the page puts the chosen ground (dark, light, a
/// checkerboard) behind it.
fn pixels(
    drawer: &mut FrameDrawer,
    project: &Project,
    inherited: &Brand,
    format: &str,
    t: f64,
    height: u32,
) -> Option<image::RgbaImage> {
    let frame = Framing::fitting(
        project,
        inherited,
        Some(&format.into()),
        None,
        height as f64,
    )
    .ok()?;
    drawer
        .draw(&frame, Time::from_secs_f64(t), Backdrop::AsNested)
        .ok()
}

/// What a component's picture is shown on, so a see-through one can be judged: chosen on the
/// page, the same for every card and the player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ground {
    #[default]
    Dark,
    Light,
    Checker,
}

impl Ground {
    pub const ALL: [Ground; 3] = [Ground::Dark, Ground::Light, Ground::Checker];

    pub fn id(self) -> &'static str {
        match self {
            Ground::Dark => "dark",
            Ground::Light => "light",
            Ground::Checker => "checker",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Ground::Dark => "Dark background",
            Ground::Light => "Light background",
            Ground::Checker => "Checkerboard (shows what is see-through)",
        }
    }

    /// The ground under a picture of the same box: [`Ground::fill`] a point inside it. Drawn
    /// to the box's edge, the ground's soft (antialiased) edge showed around an opaque picture
    /// as a light line; inside, the picture covers it and the ground shows only where the
    /// picture is see-through.
    pub fn fill_under(self, radius: f32, cell: f32) -> gpui::AnyElement {
        use gpui::{div, prelude::*, px};
        div()
            .absolute()
            .inset(px(1.))
            .child(self.fill((radius - 1.).max(0.), cell))
            .into_any_element()
    }

    /// The ground filling its parent (which is `relative`), with `radius` corners and
    /// squares of `cell` points for the checkerboard.
    pub fn fill(self, radius: f32, cell: f32) -> gpui::AnyElement {
        use gpui::{div, prelude::*, px};
        let base = div().absolute().inset_0().rounded(px(radius));
        match self {
            Ground::Dark => base.bg(crate::theme::preview_dark()).into_any_element(),
            Ground::Light => base.bg(crate::theme::preview_light()).into_any_element(),
            // Painted as quads: GPUI has no pattern fill, and a picture of the pattern would
            // need one for every size it is shown at.
            Ground::Checker => base
                .bg(crate::theme::preview_checker().0)
                .child(
                    gpui::canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let (x0, y0) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                            let (w, h) =
                                (f32::from(bounds.size.width), f32::from(bounds.size.height));
                            let (cols, rows) =
                                ((w / cell).ceil() as usize, (h / cell).ceil() as usize);
                            for row in 0..rows {
                                for col in (row % 2..cols).step_by(2) {
                                    let (x, y) = (col as f32 * cell, row as f32 * cell);
                                    // A square in a corner is rounded with it.
                                    let corner = |at_x: bool, at_y: bool| {
                                        if at_x && at_y {
                                            px(radius.min(cell))
                                        } else {
                                            px(0.)
                                        }
                                    };
                                    let (left, top, right, bottom) =
                                        (col == 0, row == 0, col + 1 == cols, row + 1 == rows);
                                    let quad = gpui::fill(
                                        gpui::Bounds::new(
                                            gpui::point(px(x0 + x), px(y0 + y)),
                                            gpui::size(px(cell.min(w - x)), px(cell.min(h - y))),
                                        ),
                                        crate::theme::preview_checker().1,
                                    )
                                    .corner_radii(
                                        gpui::Corners {
                                            top_left: corner(left, top),
                                            top_right: corner(right, top),
                                            bottom_right: corner(right, bottom),
                                            bottom_left: corner(left, bottom),
                                        },
                                    );
                                    window.paint_quad(quad);
                                }
                            }
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        }
    }
}

/// The component open on the page, played. Its frames are drawn on a thread of its own (a
/// renderer and a compositor of its own), so the page never waits for one: the first takes a
/// fifth of a second (the GPU starting, the component's fonts and pictures loading). The
/// player shows the last frame drawn while the next one is drawn.
pub struct ComponentPlayer {
    pub id: String,
    /// The document it was made from: a changed component is opened again.
    doc: String,
    project: Project,
    pub format: String,
    pub t: f64,
    pub playing: bool,
    /// Held on its progress bar: whether it was playing before (it plays on when let go).
    pub seeking: Option<bool>,
    last_tick: Option<Instant>,
    image: Option<Arc<RenderImage>>,
    shown: Option<FrameKey>,
    /// The frame asked of the drawing thread and not come yet.
    asked: Option<FrameKey>,
    /// The drawing thread: it stops when the player is dropped.
    jobs: std::sync::mpsc::Sender<FrameKey>,
    done: std::sync::mpsc::Receiver<Drawn>,
}

/// A frame of a player: the format, the moment in milliseconds, the height in pixels.
type FrameKey = (String, i64, u32);

/// A frame drawn: its key and its pixels.
type Drawn = (FrameKey, Option<image::RgbaImage>);

impl ComponentPlayer {
    /// `id` names it (a workspace component's id, or the library's); `doc` is its document;
    /// `dir` is the workspace's folder (the files a component names are found from it).
    pub fn open(dir: &Path, w: &Workspace, id: &str, doc: &str) -> Option<ComponentPlayer> {
        let project = document(doc)?;
        let format = first_format(&project)?;
        let (jobs, done) = play(
            project.clone(),
            w.design_system.clone(),
            resource_root(dir, w, id),
        );
        Some(ComponentPlayer {
            id: id.to_string(),
            doc: doc.to_string(),
            project,
            format,
            t: 0.0,
            // It plays as soon as it is opened: a component is mostly how it moves.
            playing: true,
            seeking: None,
            last_tick: None,
            image: None,
            shown: None,
            asked: None,
            jobs,
            done,
        })
    }

    pub fn is(&self, id: &str, doc: &str) -> bool {
        self.id == id && self.doc == doc
    }

    /// Its formats turned on: id, width, height.
    pub fn formats(&self) -> Vec<(String, u32, u32)> {
        self.project
            .formats
            .iter()
            .filter(|f| f.enabled)
            .map(|f| (f.id.0.clone(), f.width, f.height))
            .collect()
    }

    pub fn duration(&self) -> f64 {
        self.project
            .main_composition()
            .map_or(0.0, |c| c.duration.as_secs_f64())
    }

    /// To `frac` (0..1) of its length, as a press or a drag on its progress bar puts it.
    pub fn seek(&mut self, frac: f64) {
        if self.seeking.is_none() {
            self.seeking = Some(self.playing);
            self.playing = false;
        }
        self.t = frac.clamp(0.0, 1.0) * self.duration();
    }

    /// The bar let go: it plays on if it was playing.
    pub fn end_seek(&mut self) -> bool {
        match self.seeking.take() {
            Some(was) => {
                self.playing = was;
                true
            }
            None => false,
        }
    }

    /// Moves the playhead on while playing, from the start again at the end. `true` if it moved.
    pub fn tick(&mut self) -> bool {
        if !self.playing {
            self.last_tick = None;
            return false;
        }
        let now = Instant::now();
        if let Some(last) = self.last_tick {
            self.t += now.duration_since(last).as_secs_f64();
            if self.t >= self.duration() {
                self.t = 0.0;
            }
        }
        self.last_tick = Some(now);
        true
    }

    /// The frame at the playhead, `shown_h` points high (drawn at twice that for sharp
    /// screens): the last one drawn, while the one at the playhead is drawn if it changed.
    pub fn frame(&mut self, shown_h: f32, window: &mut Window) -> Option<Arc<RenderImage>> {
        if let Some((key, pixels)) = self.done.try_iter().last() {
            if self.asked.as_ref() == Some(&key) {
                self.asked = None;
            }
            if let Some(image) = pixels.map(picture)
                && let Some(old) = self.image.replace(image)
            {
                let _ = window.drop_image(old);
            }
            self.shown = Some(key);
        }
        let height = (shown_h * 2.0).round() as u32;
        let key = (
            self.format.clone(),
            (self.t * 1000.0).round() as i64,
            height,
        );
        if self.shown.as_ref() != Some(&key)
            && self.asked.as_ref() != Some(&key)
            && self.jobs.send(key.clone()).is_ok()
        {
            self.asked = Some(key);
        }
        // Drawn again until the frame asked for comes (a paused player draws nothing else).
        if self.asked.is_some() {
            window.request_animation_frame();
        }
        self.image.clone()
    }
}

/// A player's drawing thread: it draws the newest frame asked for (one asked while another
/// was drawn replaces it) and stops when the player is dropped.
fn play(
    project: Project,
    inherited: Brand,
    root: std::path::PathBuf,
) -> (
    std::sync::mpsc::Sender<FrameKey>,
    std::sync::mpsc::Receiver<Drawn>,
) {
    let (done, done_rx) = std::sync::mpsc::channel();
    // One key for every job: only the newest frame asked for is drawn.
    let jobs = crate::frame_worker::spawn(
        "component-player",
        |_: &FrameKey| (),
        move |drawer, turn| {
            let Turn::Draw(key) = turn else {
                return true;
            };
            drawer.set_root(&root);
            let (format, ms, height) = &key;
            let frame = pixels(
                drawer,
                &project,
                &inherited,
                format,
                *ms as f64 / 1000.0,
                *height,
            );
            done.send((key, frame)).is_ok()
        },
    );
    (jobs, done_rx)
}

/// A still of a component for its card.
pub enum Still {
    /// Being drawn: the card keeps the place of the picture.
    Drawing,
    /// Drawn, or nothing to draw (no format, a document that does not load).
    Drawn(Option<Arc<RenderImage>>),
}

/// A still to draw, with what the drawing thread needs of the workspace.
struct Job {
    key: (String, u64),
    project: Option<Project>,
    /// The workspace's brand kit, which the component's bindings read.
    inherited: Brand,
    root: std::path::PathBuf,
    height: u32,
}

/// Stills of the workspace's components for their cards, made once for each document. They
/// are drawn on a thread of their own (a renderer and a compositor of its own), so a page
/// of cards opens at once and each picture comes when it is drawn: the first still waits for
/// the compositor and the GPU to start, a component with pictures in it for them to load.
#[derive(Default)]
pub struct Stills {
    made: std::collections::HashMap<(String, u64), Option<Arc<RenderImage>>>,
    asked: std::collections::HashSet<(String, u64)>,
    jobs: Option<std::sync::mpsc::Sender<Job>>,
    /// Takes the stills drawn into `made` and draws the page again.
    _taking: Option<gpui::Task<()>>,
}

impl Stills {
    /// `c` in its first format, `height` pixels high, at the moment it is most there (two
    /// fifths in: in, not yet going).
    pub fn of(
        &mut self,
        dir: &Path,
        w: &Workspace,
        id: &str,
        doc: &str,
        height: u32,
        cx: &mut gpui::Context<crate::home::Home>,
    ) -> Still {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (
            doc,
            &w.design_system
                .colors
                .iter()
                .map(|c| c.value.to_string())
                .collect::<Vec<_>>(),
            height,
        )
            .hash(&mut h);
        let key = (id.to_string(), h.finish());
        if let Some(hit) = self.made.get(&key) {
            return Still::Drawn(hit.clone());
        }
        if self.asked.insert(key.clone()) {
            crate::debug_control::count("component-stills");
            let jobs = self.jobs.get_or_insert_with(|| {
                let (jobs, done) = start();
                self._taking = Some(cx.spawn(async move |home, cx| {
                    use futures::StreamExt;
                    let mut done = done;
                    while let Some((key, pixels)) = done.next().await {
                        let gone = home.update(cx, |home, cx| {
                            let stills = &mut home.components.stills;
                            stills.asked.remove(&key);
                            stills.made.insert(key, pixels.map(picture));
                            cx.notify();
                        });
                        if gone.is_err() {
                            break;
                        }
                    }
                }));
                jobs
            });
            let job = Job {
                key,
                project: document(doc),
                inherited: w.design_system.clone(),
                root: resource_root(dir, w, id),
                height,
            };
            let _ = jobs.send(job);
        }
        Still::Drawing
    }
}

/// A still drawn: its key and its pixels.
type Done = ((String, u64), Option<image::RgbaImage>);

/// The drawing thread: it answers each job with its still's pixels.
fn start() -> (
    std::sync::mpsc::Sender<Job>,
    futures::channel::mpsc::UnboundedReceiver<Done>,
) {
    let (done, done_rx) = futures::channel::mpsc::unbounded();
    let jobs = crate::frame_worker::spawn(
        "component-stills",
        |job: &Job| job.key.clone(),
        move |drawer, turn| {
            let job = match turn {
                Turn::Draw(job) => job,
                // Each still is asked for once, so none is replaced; one that were would be
                // answered by the newer job under its key.
                Turn::Replaced(_) => return true,
            };
            drawer.set_root(&job.root);
            let pixels = job.project.and_then(|project| {
                let format = first_format(&project)?;
                let t = project
                    .main_composition()
                    .map_or(0.0, |m| m.duration.as_secs_f64())
                    * 0.4;
                pixels(drawer, &project, &job.inherited, &format, t, job.height)
            });
            done.unbounded_send((job.key, pixels)).is_ok()
        },
    );
    (jobs, done_rx)
}
