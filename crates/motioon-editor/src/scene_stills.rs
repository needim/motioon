//! A frame of each storyboard scene for its card in the Storyboard tab: the middle of the
//! scene's range, in the format on the canvas. The frames are drawn on a thread of their own
//! (`frame_worker`), so a change to the document never waits for them: a card keeps its last
//! frame until the new one comes. A frame is asked for again only when the document, the
//! scene's range or the format changed, so nothing is drawn while the editor is idle.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use gpui::RenderImage;
use motioon_media::{Backdrop, FrameDrawer, Framing};
use motioon_model::{Brand, FormatId, Project, Time};

use crate::frame_worker::Turn;

/// How tall a frame is drawn, in pixels (the card shows it at half that).
pub const HEIGHT: u32 = 112;

/// A frame to draw.
struct Job {
    scene: String,
    key: u64,
    project: Arc<Project>,
    /// The brand kit the project inherits from its workspace.
    inherited: Brand,
    root: PathBuf,
    format: FormatId,
    t: f64,
}

/// The frames of the scenes, and the thread that draws them.
pub struct SceneStills {
    shown: HashMap<String, Arc<RenderImage>>,
    asked: HashMap<String, u64>,
    pending: usize,
    jobs: Option<Sender<Job>>,
    done: Receiver<(String, u64, Option<image::RgbaImage>)>,
    done_tx: Sender<(String, u64, Option<image::RgbaImage>)>,
}

impl Default for SceneStills {
    fn default() -> Self {
        let (done_tx, done) = channel();
        SceneStills {
            shown: HashMap::new(),
            asked: HashMap::new(),
            pending: 0,
            jobs: None,
            done,
            done_tx,
        }
    }
}

impl SceneStills {
    /// Whether frames are being drawn (the editor keeps drawing until they come).
    pub fn busy(&self) -> bool {
        self.pending > 0
    }

    /// Takes the frames drawn since the last call.
    pub fn collect(&mut self) {
        while let Ok((scene, key, picture)) = self.done.try_recv() {
            self.pending = self.pending.saturating_sub(1);
            if self.asked.get(&scene) != Some(&key) {
                continue;
            }
            match picture {
                Some(p) => {
                    self.shown.insert(
                        scene,
                        Arc::new(RenderImage::new(vec![image::Frame::new(p)])),
                    );
                }
                None => {
                    self.shown.remove(&scene);
                }
            }
        }
    }

    /// The frame of `scene` at `t` of the main composition: the last one drawn, while a new
    /// one is drawn when `key` (the document, the range, the format) changed. `project` is
    /// called only then: the document, and the brand kit it inherits from its workspace.
    pub fn frame(
        &mut self,
        scene: &str,
        key: u64,
        t: f64,
        format: &FormatId,
        root: &std::path::Path,
        project: &mut dyn FnMut() -> (Arc<Project>, Brand),
    ) -> Option<Arc<RenderImage>> {
        if self.asked.get(scene) != Some(&key) {
            self.asked.insert(scene.to_string(), key);
            let (project, inherited) = project();
            let job = Job {
                scene: scene.to_string(),
                key,
                project,
                inherited,
                root: root.to_path_buf(),
                format: format.clone(),
                t,
            };
            let sender = self.jobs.get_or_insert_with(|| start(self.done_tx.clone()));
            if sender.send(job).is_ok() {
                self.pending += 1;
            }
        }
        self.shown.get(scene).cloned()
    }

    /// Forgets the frames of scenes no longer in the storyboard.
    pub fn keep_only(&mut self, scenes: &[String]) {
        self.shown.retain(|s, _| scenes.contains(s));
        self.asked.retain(|s, _| scenes.contains(s));
    }
}

/// The drawing thread. Jobs that a newer one for the same scene replaced are answered with
/// nothing new.
fn start(done: Sender<(String, u64, Option<image::RgbaImage>)>) -> Sender<Job> {
    crate::frame_worker::spawn(
        "scene-stills",
        |job: &Job| job.scene.clone(),
        move |drawer, turn| match turn {
            Turn::Replaced(stale) => done.send((stale.scene, stale.key, None)).is_ok(),
            Turn::Draw(job) => {
                drawer.set_root(&job.root);
                let picture = draw(drawer, &job);
                done.send((job.scene, job.key, picture)).is_ok()
            }
        },
    )
}

/// One frame of the main composition of the job's project in its format (the main one if it
/// is gone) at its moment, [`HEIGHT`] pixels high.
fn draw(drawer: &mut FrameDrawer, job: &Job) -> Option<image::RgbaImage> {
    let format = job.project.format(&job.format).map(|f| f.id.clone());
    let frame = Framing::fitting(
        &job.project,
        &job.inherited,
        format.as_ref(),
        None,
        HEIGHT as f64,
    )
    .ok()?;
    drawer
        .draw(&frame, Time::from_secs_f64(job.t), Backdrop::Opaque)
        .ok()
}
