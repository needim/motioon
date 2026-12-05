//! The video of a project on the storyboard screen: Generate (an agent builds the edit from
//! the storyboard with no editor, `motioon_production`), what it is doing while it works, and
//! then the edit played live by the engine (no file is rendered for it): a tab per format, the
//! time kept across tabs, "Download" exporting that one format. Productions run at the app's
//! level: going back to the workspace does not stop one.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{AnyElement, Context, Entity, RenderImage, Window, div, prelude::*, px};
use gpui_kit::component::input::InputState;

use crate::focus::{FocusItem as _, MenuTrap as _};
use crate::home_ui::FlexGrowRatio;
use motioon_media::{Backdrop, FrameDrawer, Framing, PixelOrder};
use motioon_model::productions::{self, Phase, Record};
use motioon_model::{Command, Format, FormatPreset, Project, Session, Time};
use motioon_production::{Brief, Options, Production};

use crate::home::Home;
use crate::running::ExportState;
use crate::theme;
use crate::theme::Appear as _;

/// What the player leaves around the video: above it the strip, the title row and the
/// format tabs; below it the scenes, the controls and room for the agent bar.
const PLAYER_ROOM_H: f32 = 400.;
const RESULT_SIDEBAR_W: f32 = 348.;
const RESULT_GAP: f32 = 16.;

/// What the Result page holds while the window is open, whichever project it shows.
pub(crate) struct ResultPage {
    /// Hover scrubbing on the scenes and the time bar, as in the editor.
    pub(crate) scrubbing: bool,
    /// The format's safe area is shown over the frame (the editor's choice too).
    pub(crate) show_safe: bool,
    /// The safe area menu is open.
    pub(crate) safe_menu: bool,
    /// The platform's UI over the frame with the safe area (the editor's choice too).
    pub(crate) reel_ui: bool,
    /// Why the safe area chosen could not be set.
    pub(crate) safe_error: Option<String>,
    /// Where the page's parts were last drawn, to size its player to the room left.
    pub(crate) probe: std::rc::Rc<RoomProbe>,
    pub(crate) download_scroll: gpui::ScrollHandle,
    /// The last picture of the video the agent looked at while it makes it, decoded once.
    looked: Option<LookedShown>,
}

/// A picture the agent looked at ([`motioon_mcp::Looked`]), ready to draw.
struct LookedShown {
    /// The production it is of, and which picture of it.
    dir: PathBuf,
    seq: u64,
    title: String,
    about: String,
    image: Arc<RenderImage>,
    /// Its size in pixels.
    size: (u32, u32),
}

impl ResultPage {
    pub(crate) fn new() -> Self {
        ResultPage {
            scrubbing: crate::editor::scrubbing_choice(),
            show_safe: crate::prefs::get(crate::prefs::SHOW_SAFE),
            safe_menu: false,
            reel_ui: crate::prefs::get(crate::prefs::REEL_UI),
            safe_error: None,
            probe: Default::default(),
            download_scroll: Default::default(),
            looked: None,
        }
    }
}

/// Where the Result page was drawn last. The picture uses the space left by the header,
/// the rest of the player card, and the agent bar.
#[derive(Default)]
pub struct RoomProbe {
    pub body_top: std::cell::Cell<f32>,
    pub content_top: std::cell::Cell<f32>,
    card_top: std::cell::Cell<f32>,
    chrome_h: std::cell::Cell<Option<f32>>,
}

impl RoomProbe {
    /// An invisible child that reports its parent's box (the parent must be `relative`).
    pub fn watch(
        self: &std::rc::Rc<Self>,
        set: impl Fn(&RoomProbe, gpui::Bounds<gpui::Pixels>, &mut Window) + 'static,
    ) -> impl IntoElement {
        let probe = self.clone();
        gpui::canvas(move |b, window, _| set(&probe, b, window), |_, _, _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }
}

/// The edit of a production, played.
pub struct Preview {
    /// The production's folder and its edit.
    pub dir: PathBuf,
    /// The document played: the made edit, or the copy the agent works in while it builds.
    pub bundle: PathBuf,
    /// The video being made, played as far as it is built (read again as the agent goes on).
    pub live: bool,
    pub project: Project,
    /// The brand kit `project` inherits from the workspace it is in, read with it.
    pub inherited: motioon_model::Brand,
    pub format: String,
    pub t: f64,
    pub playing: bool,
    last_tick: Option<Instant>,
    /// Draws the frames shown, reading the media of `bundle`.
    drawer: FrameDrawer,
    image: Option<Arc<RenderImage>>,
    shown: Option<(String, i64, i64, u64)>,
    /// When the edit's file was written: changed in the editor, it is read again.
    modified: Option<std::time::SystemTime>,
    /// The settings captured at download start and its progress, file or failure.
    pub export: Option<(String, Arc<Mutex<ExportState>>)>,
    /// The sound, played with the picture (opened on the first play; `None` with no output
    /// device, and the video plays silent).
    player: Option<crate::player::Player>,
    /// The edit (by its file's time) and the format the mix was made from, so a change is heard.
    mixed: Option<(Option<std::time::SystemTime>, String)>,
    /// The time last taken from the sound, and when playing started from where (the audio
    /// device takes a moment to start; the picture does not wait for it).
    clock_t: Option<f64>,
    warmup: Option<(Instant, f64, f64)>,
    /// The time bar is held: the time follows the pointer until it is let go.
    pub scrubbing: bool,
    /// The pointer is over the scenes or the time bar with hover scrubbing on: the moment
    /// to go back to, and the one shown.
    pub hover: Option<(f64, f64)>,
    /// What a download makes: the formats ticked (all at first), their size, rate and codec.
    pub dl_formats: Vec<String>,
    pub dl: motioon_production::Download,
    /// The list of versions is open.
    pub versions_open: bool,
    pub(crate) editor_session: Option<Arc<Mutex<Session>>>,
    /// The add-format menu, open: the boxes of its custom size.
    pub(crate) format_picker: Option<[Entity<InputState>; 2]>,
    reviewing: bool,
    editorial_open: bool,
    /// Why the version's formats could not be checked again after its edit changed, until
    /// the page says it ([`Preview::take_refresh_error`]).
    refresh_error: Option<String>,
}

/// A version's small view state, without keeping its renderer, media or audio player alive.
pub(crate) struct PreviewState {
    format: String,
    t: f64,
    dl_formats: Vec<String>,
    dl: motioon_production::Download,
    export: Option<(String, Arc<Mutex<ExportState>>)>,
    editor_session: Option<Arc<Mutex<Session>>>,
    reviewing: bool,
}

impl Preview {
    /// The video a production is making, as far as it is built: the copy the agent works in,
    /// in its formats turned on. `None` while there is nothing to show yet (no copy, no
    /// format on); an error when the copy is there and does not open.
    fn open_live(dir: &Path, record: &Record) -> Result<Option<Preview>, String> {
        if record.phase == Phase::Preparing {
            return Ok(None);
        }
        let bundle = productions::work_bundle(dir);
        let project = match motioon_model::Loaded::open(&bundle) {
            Ok(loaded) => loaded.project,
            Err(motioon_model::LoadError::Io { error, .. })
                if error.kind() == std::io::ErrorKind::NotFound =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e.to_string()),
        };
        let formats: Vec<productions::FormatRecord> = project
            .formats
            .iter()
            .filter(|f| f.enabled)
            .map(productions::FormatRecord::from_format)
            .collect();
        if formats.is_empty() {
            return Ok(None);
        }
        Preview::open(
            dir,
            &Record {
                bundle,
                formats,
                ..record.clone()
            },
        )
        .map(Some)
    }

    /// A version's edit, to watch; why it could not be opened.
    fn open(dir: &Path, record: &Record) -> Result<Preview, String> {
        let format = record
            .formats
            .first()
            .map(|f| f.id.clone())
            .ok_or("it has no formats")?;
        let loaded = motioon_model::Loaded::open(&record.bundle).map_err(|e| e.to_string())?;
        let inherited = loaded.inherited().clone();
        let project = loaded.project;
        let dl_formats = record.formats.iter().map(|f| f.id.clone()).collect();
        let mut drawer = FrameDrawer::new(PixelOrder::Bgra);
        drawer.set_root(&record.bundle);
        Ok(Preview {
            dir: dir.to_path_buf(),
            bundle: record.bundle.clone(),
            live: record.phase != Phase::Done,
            project,
            inherited,
            format,
            t: 0.0,
            playing: false,
            last_tick: None,
            drawer,
            image: None,
            shown: None,
            modified: modified(&record.bundle),
            export: None,
            player: None,
            mixed: None,
            dl_formats,
            dl: motioon_production::Download::default(),
            versions_open: false,
            editor_session: None,
            format_picker: None,
            reviewing: false,
            editorial_open: false,
            refresh_error: None,
            clock_t: None,
            warmup: None,
            scrubbing: false,
            hover: None,
        })
    }

    /// The frame last drawn (BGRA), to be attached to a message.
    pub fn shown_image(&self) -> Option<Arc<RenderImage>> {
        self.image.clone()
    }

    fn duration(&self) -> f64 {
        self.project
            .main_composition()
            .map_or(0.0, |c| c.duration.as_secs_f64())
    }

    /// Moves the playhead on while playing, with the sound. `true` if it moved.
    pub fn tick(&mut self) -> bool {
        if !self.playing {
            self.last_tick = None;
            self.clock_t = None;
            self.warmup = None;
            if let Some(p) = &self.player {
                p.set_playing(false);
            }
            return false;
        }
        if self.player.is_none() {
            self.player = crate::player::Player::new();
        }
        if let Some(t) = self.play_sound() {
            self.t = t;
            self.last_tick = None;
            return true;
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

    /// Keeps the sound playing with the picture: the mix made again when the edit changed,
    /// the sound sent to where the picture is, and the time read from the sound. `None` while
    /// there is no sound to follow (the picture keeps its own time then).
    fn play_sound(&mut self) -> Option<f64> {
        self.reload_if_changed();
        let player = self.player.as_ref()?;
        let key = (self.modified, self.format.clone());
        if self.mixed.as_ref() != Some(&key) {
            self.mixed = Some(key);
            let (project, _) = self
                .project
                .for_format(&self.format.as_str().into(), &self.inherited);
            player.update(&project, self.bundle.clone(), project.main.clone());
        }
        if !player.ready() {
            return None;
        }
        let duration = self.duration().max(0.001);
        if self.clock_t != Some(self.t) {
            player.seek(self.t);
            self.warmup = Some((Instant::now(), self.t, player.time()));
        }
        player.set_playing(true);
        // Until the device plays its first buffer its clock stands still: the wall clock
        // carries the picture, and the sound joins it there.
        if let Some((at, t0, a0)) = self.warmup {
            let wall = t0 + at.elapsed().as_secs_f64();
            if (player.time() - a0).abs() < 1e-9 && at.elapsed().as_millis() < 500 {
                let t = wall % duration;
                self.clock_t = Some(t);
                return Some(t);
            }
            player.seek(wall % duration);
            self.warmup = None;
        }
        let t = player.time() % duration;
        self.clock_t = Some(t);
        Some(t)
    }

    /// Why the version's formats could not be checked again, once.
    pub(crate) fn take_refresh_error(&mut self) -> Option<String> {
        self.refresh_error.take()
    }

    /// Reads the edit again if it was changed since (in the editor, by "Open in editor").
    fn reload_if_changed(&mut self) {
        let bundle = self.bundle.clone();
        let now = modified(&bundle);
        if now != self.modified {
            self.modified = now;
            // Marked seen either way: this runs while drawing, and a broken edit is said once
            // (the one shown is kept).
            let loaded = motioon_model::Loaded::open(&bundle).inspect_err(|e| {
                self.refresh_error = Some(format!("The edit could not be read again: {e}"));
            });
            if let Ok(loaded) = loaded {
                let inherited = loaded.inherited().clone();
                let p = loaded.project;
                // Changed in the editor or by the agent: its formats and their layout too
                // (a video being made has none checked yet).
                if !self.live
                    && let Err(e) = motioon_production::refresh(&self.dir)
                {
                    self.refresh_error = Some(format!("The formats were not checked again: {e:#}"));
                }
                self.dl_formats
                    .retain(|id| p.formats.iter().any(|f| f.enabled && f.id.0 == *id));
                self.dl_formats.extend(
                    p.formats
                        .iter()
                        .filter(|f| {
                            f.enabled
                                && !self
                                    .project
                                    .formats
                                    .iter()
                                    .any(|old| old.enabled && old.id == f.id)
                        })
                        .map(|f| f.id.0.clone()),
                );
                if !p.formats.iter().any(|f| f.enabled && f.id.0 == self.format)
                    && let Some(format) = p.formats.iter().find(|f| f.enabled)
                {
                    self.format = format.id.0.clone();
                }
                self.project = p;
                self.inherited = inherited;
                self.shown = None;
            }
        }
    }

    /// The pointer is over the scenes or the time bar at `frac` of the length: with hover
    /// scrubbing on and the video still, that moment is shown; the playhead's own comes back
    /// when the pointer leaves. `true` if the time changed.
    pub fn hover_to(&mut self, frac: f64) -> bool {
        if self.playing || self.scrubbing {
            self.hover = None;
            return false;
        }
        let home = self.home();
        let t = frac.clamp(0.0, 1.0) * self.duration();
        let changed = t != self.t;
        self.t = t;
        self.hover = Some((home, t));
        changed
    }

    /// The pointer left (or pressed: the click decides then). `true` if a hover ended.
    pub fn end_hover(&mut self) -> bool {
        let Some((home, shown)) = self.hover.take() else {
            return false;
        };
        // Played or moved meanwhile: that is kept.
        if self.t == shown {
            self.t = home;
        }
        true
    }

    /// Where the playhead is: the time, or while hovering, the moment it goes back to.
    pub fn home(&self) -> f64 {
        match self.hover {
            Some((home, shown)) if shown == self.t => home,
            _ => self.t,
        }
    }

    /// How many pictures still being decoded have arrived (a frame showing one is drawn again).
    fn media_arrived(&self) -> u64 {
        self.drawer.media().map_or(0, |m| m.arrived())
    }

    /// The frame of the chosen format at the playhead, drawn by the engine (only when it changed).
    fn frame(&mut self, shown_h: f32, window: &mut Window) -> Option<Arc<RenderImage>> {
        let key = (
            self.format.clone(),
            (self.t * 1000.0).round() as i64,
            shown_h as i64,
            self.media_arrived(),
        );
        if self.shown.as_ref() == Some(&key) {
            return self.image.clone();
        }
        // Twice the shown height, for sharp screens, never more than the format's own.
        let frame = Framing::fitting(
            &self.project,
            &self.inherited,
            Some(&self.format.as_str().into()),
            None,
            shown_h as f64 * 2.0,
        )
        .ok()?;
        let Ok(buffer) = self
            .drawer
            .draw(&frame, Time::from_secs_f64(self.t), Backdrop::Opaque)
        else {
            // A failed frame should not flash black in the middle of playing the same format.
            return self
                .shown
                .as_ref()
                .filter(|shown| shown.0 == self.format)
                .and(self.image.clone());
        };
        crate::debug_control::save_canvas(window, buffer.as_raw(), frame.size);
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some(old) = self.image.replace(image.clone()) {
            let _ = window.drop_image(old);
        }
        self.shown = Some(key);
        Some(image)
    }
}

/// When the document of a bundle was last written.
fn modified(bundle: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(bundle.join(motioon_model::bundle::PROJECT_FILE))
        .and_then(|m| m.modified())
        .ok()
}

/// "Hook, Solution and CTA".
fn list_words(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

impl Home {
    /// Switching versions releases the old player, but keeps its choices and running work.
    fn replace_preview(&mut self, mut next: Option<Preview>) {
        if let Some(p) = self.project.as_mut() {
            if let Some(v) = self.preview.take().filter(|v| !v.live) {
                p.preview_states.insert(
                    v.dir,
                    PreviewState {
                        format: v.format,
                        t: v.t,
                        dl_formats: v.dl_formats,
                        dl: v.dl,
                        export: v.export,
                        editor_session: v.editor_session,
                        reviewing: v.reviewing,
                    },
                );
            }
            p.preview_states.retain(|dir, _| dir.is_dir());
            if let Some(v) = next.as_mut().filter(|v| !v.live)
                && let Some(state) = p.preview_states.remove(&v.dir)
            {
                if v.dl_formats.contains(&state.format) {
                    v.format = state.format;
                }
                v.t = state.t.min(v.duration());
                let chosen: Vec<String> = state
                    .dl_formats
                    .into_iter()
                    .filter(|f| v.dl_formats.contains(f))
                    .collect();
                if !chosen.is_empty() {
                    v.dl_formats = chosen;
                }
                v.dl = state.dl;
                v.export = state.export;
                v.editor_session = state.editor_session;
                v.reviewing = state.reviewing;
            }
        }
        self.preview = next;
    }

    /// The production running for (or last made of) `project`.
    pub(crate) fn production_of(&self, project: &Path, cx: &gpui::App) -> Option<Production> {
        self.running.read(cx).production(project)
    }

    /// Generate: an agent builds the edit from the storyboard, in the formats that are on,
    /// with the media chosen and the brief as notes.
    pub(crate) fn generate(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.project.as_ref() else {
            return;
        };
        let project = p
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .project()
            .clone();
        let formats: Vec<String> = productions::TARGETS
            .iter()
            .filter(|(id, _)| {
                let preset = motioon_model::FormatPreset::find(id).expect("a preset");
                project
                    .formats
                    .iter()
                    .any(|f| f.enabled && preset.matches(f))
            })
            .map(|(id, _)| id.to_string())
            .collect();
        let brief = Brief {
            formats,
            media: p.media.clone(),
            notes: p.brief.read(cx).value().trim().to_string(),
        };
        let path = p.path.clone();
        // The person is here: the agent may ask them what the storyboard does not settle.
        let options = Options {
            attended: true,
            ..Options::default()
        };
        match motioon_production::start(&path, brief, options) {
            Ok(production) => {
                let owner = Some(self.window_id);
                self.running
                    .update(cx, |r, cx| r.add_production(owner, path, production, cx));
                // The person watches it being made: it plays on the Result step as it is built.
                let said = self.talk(cx).map_or(0, |chat| chat.entries().len());
                if let Some(p) = self.project.as_mut() {
                    p.tab = crate::project_screen::ProjectTab::Result;
                    p.production_chat_boundary = said;
                }
                self.replace_preview(None);
                self.error = None;
                self.infos = None;
            }
            Err(e) => self.error = Some(format!("Could not start: {e:#}")),
        }
    }

    /// Keeps the picture the agent of the production in `dir` last looked at, decoded when it
    /// is a new one; the one of another production is let go.
    fn follow_looked(
        &mut self,
        dir: &Path,
        looked: Option<motioon_mcp::Looked>,
        window: &mut Window,
    ) {
        let shown = self.result.looked.as_ref();
        let current =
            shown.is_some_and(|l| l.dir == dir && looked.as_ref().is_some_and(|n| n.seq == l.seq));
        if current || (looked.is_none() && shown.is_none_or(|l| l.dir == dir)) {
            return;
        }
        let next = looked.and_then(|l| {
            let mut pixels = image::load_from_memory(&l.image).ok()?.to_rgba8();
            let raw: &mut [u8] = &mut pixels;
            for pixel in raw.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            let size = pixels.dimensions();
            Some(LookedShown {
                dir: dir.to_path_buf(),
                seq: l.seq,
                title: l.title,
                about: l.about,
                image: Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
                size,
            })
        });
        if let Some(old) = std::mem::replace(&mut self.result.looked, next) {
            let _ = window.drop_image(old.image);
        }
    }

    /// The picture the agent last looked at, under how far the video is: what it judged its
    /// work by, beside the video as it is now.
    fn looked_card(&self) -> Option<AnyElement> {
        let l = self.result.looked.as_ref()?;
        let w = RESULT_SIDEBAR_W - 40.;
        let h = (w * l.size.1 as f32 / l.size.0.max(1) as f32).min(420.);
        let w = h * l.size.0 as f32 / l.size.1.max(1) as f32;
        Some(
            crate::home_ui::panel()
                .relative()
                .child(crate::debug_control::target("result-looked"))
                .p(px(20.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child("What the agent saw"),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::muted())
                                .child(l.title.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .child(gpui::img(l.image.clone()).w(px(w)).h(px(h)).rounded(px(6.))),
                )
                .when(!l.about.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(theme::muted())
                            .child(l.about.clone()),
                    )
                })
                .into_any_element(),
        )
    }

    /// The Result step while the first video is made: how far it is, scene by scene, and what
    /// the agent is doing; it plays here once made.
    fn first_build(
        &mut self,
        info: &crate::home_data::ProjectInfo,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::home_data::Built;
        use crate::home_ui::{panel, scene_strip};
        let built = info.scenes.iter().filter(|s| s.look == Built::Done).count();
        let total = info.building_total().unwrap_or(info.scenes.len());
        let status = self
            .project
            .as_ref()
            .and_then(|p| self.production_of(&p.path, cx))
            .map(|p| p.record().phase);
        let doing = match status {
            Some(Phase::Reviewing) => Some("Reviewing motion".to_string()),
            Some(Phase::Refining) => Some("Refining motion".to_string()),
            _ => info
                .scenes
                .iter()
                .find(|s| s.look == Built::Building)
                .map(|s| format!("Building {}", s.name)),
        };
        let status = panel()
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(theme::spinner(16., theme::accent()))
                    .child(div().text_size(px(15.)).font_weight(gpui::FontWeight::MEDIUM).child("Making the video"))
                    .child(div().text_size(px(12.)).text_color(theme::muted()).child(format!("{built} of {} built", crate::theme::count(total, "scene")))),
            )
            .children((!info.scenes.is_empty()).then(|| scene_strip(&info.scenes, 26.)))
            .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(theme::fg2()).child(doing.map(|d| format!("{d}. {}", info.note)).unwrap_or_else(|| info.note.clone())))
            .child(div().text_size(px(12.)).line_height(px(17.)).text_color(theme::muted()).child(if self.preview.as_ref().is_some_and(|v| v.live) {
                "It plays as far as it is built: each change shows up as the agent makes it. Download and the checks come when it is done."
            } else {
                "It plays here as soon as the agent puts the first layer in, and on the storyboard each scene shows up as it is built."
            }))
            .child(
                div().flex().child(crate::home_ui::ghost_btn("first-build-storyboard", "Watch it on the storyboard").on_click(cx.listener(|this, _, _, cx| {
                    if let Some(p) = this.project.as_mut() {
                        p.tab = crate::project_screen::ProjectTab::Storyboard;
                    }
                    cx.notify();
                }))),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(RESULT_GAP))
            .child(status)
            .children(self.looked_card())
            .into_any_element()
    }

    /// The Result tab: the edit played live in each format, checked against the storyboard and
    /// the layout check, and downloaded one format at a time. Versions are the productions. While a video
    /// is made, it plays as far as it is built.
    pub(crate) fn result_tab(
        &mut self,
        info: &crate::home_data::ProjectInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::home_ui::{note, panel, title};
        use crate::project_screen::project_body_scroll;
        let Some(p) = self.project.as_ref() else {
            return div().into_any_element();
        };
        let path = p.path.clone();
        let versions = productions::list(&path);
        let made: Vec<(PathBuf, Record)> = versions
            .iter()
            .filter(|(_, r)| r.phase == Phase::Done)
            .cloned()
            .collect();
        // While a video is made, it plays here as far as it is built (the copy the agent works
        // in, read again as it goes on); once made, the version chosen, or the newest.
        let live = self
            .production_of(&path, cx)
            .filter(|pr| !pr.finished())
            .map(|pr| (pr.dir.clone(), pr.record(), pr.looked()));
        let live = live.map(|(dir, record, looked)| {
            self.follow_looked(&dir, looked, window);
            (dir, record)
        });
        // Why the version shown could not be opened (tried again on every draw while it is not).
        let mut open_error = None;
        let record = match live {
            Some((dir, record)) => {
                if self
                    .preview
                    .as_ref()
                    .is_none_or(|v| !v.live || v.dir != dir)
                {
                    let opened = Preview::open_live(&dir, &record);
                    open_error = opened.as_ref().err().cloned();
                    self.replace_preview(opened.ok().flatten());
                }
                if self.preview.is_none() {
                    if let Some(e) = open_error {
                        return project_body_scroll(panel().p(px(20.)).child(note(format!(
                            "The video being made could not be opened: {e}"
                        ))))
                        .into_any_element();
                    }
                    // The work copy is not there yet (the agent is getting ready).
                    return project_body_scroll(self.first_build(info, cx)).into_any_element();
                }
                record
            }
            None => {
                let Some((latest_dir, _)) = made.first().cloned() else {
                    let text: String = match versions.first().filter(|(_, r)| r.phase != Phase::Done) {
                        Some((_, r)) => r.error.clone().unwrap_or_else(|| crate::home_data::INTERRUPTED.to_string()),
                        None => "No video yet: when the storyboard is right, make the video. It plays here, live, in every format.".to_string(),
                    };
                    // The way on: the storyboard, where the video is made (again).
                    return project_body_scroll(
                        panel()
                            .p(px(20.))
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(note(text))
                            .child(
                                div().flex().child(
                                    crate::home_ui::btn(
                                        "result-to-storyboard",
                                        "Go to the storyboard",
                                        crate::home_ui::Kind::Secondary,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            if let Some(p) = this.project.as_mut() {
                                                p.tab =
                                                    crate::project_screen::ProjectTab::Storyboard;
                                            }
                                            cx.notify();
                                        },
                                    )),
                                ),
                            ),
                    )
                    .into_any_element();
                };
                let shown_dir = self
                    .preview
                    .as_ref()
                    .filter(|v| !v.live)
                    .map(|v| v.dir.clone())
                    .filter(|d| made.iter().any(|(m, _)| m == d))
                    .unwrap_or(latest_dir);
                let Some(record) = made
                    .iter()
                    .find(|(d, _)| *d == shown_dir)
                    .map(|(_, r)| r.clone())
                else {
                    return div().into_any_element();
                };
                if self
                    .preview
                    .as_ref()
                    .is_none_or(|v| v.live || v.dir != shown_dir)
                {
                    // The video watched while it was made, now made: the same format and moment.
                    let watched = self
                        .preview
                        .as_ref()
                        .filter(|v| v.live && v.dir == shown_dir)
                        .map(|v| (v.format.clone(), v.t));
                    let opened = Preview::open(&shown_dir, &record);
                    open_error = opened.as_ref().err().cloned();
                    self.replace_preview(opened.ok());
                    if let (Some((format, t)), Some(v)) = (watched, self.preview.as_mut())
                        && v.dl_formats.contains(&format)
                    {
                        v.format = format;
                        v.t = t.min(v.duration());
                    }
                }
                record
            }
        };
        let Some(preview) = self.preview.as_mut() else {
            return project_body_scroll(panel().p(px(20.)).child(note(match open_error {
                Some(e) => format!("The edit could not be opened: {e}"),
                None => "The edit could not be opened.".into(),
            })))
            .into_any_element();
        };
        let (shown_dir, live) = (preview.dir.clone(), preview.live);
        preview.reload_if_changed();
        if let Some(e) = preview.take_refresh_error() {
            self.error = Some(e);
        }
        let format = record
            .formats
            .iter()
            .find(|f| f.id == preview.format)
            .cloned();
        let (w, h) = format
            .as_ref()
            .map_or((16.0, 9.0), |f| (f.width as f32, f.height as f32));
        let page_w = f32::from(window.viewport_size().width) - 48.;
        let window_h = f32::from(window.viewport_size().height);
        // Keep one scroller when the cards stack or the window is too short for a fixed player.
        let side_by_side = page_w >= 520. + RESULT_SIDEBAR_W + RESULT_GAP;
        let pin_player = side_by_side && window_h >= 600.;
        let player_w = page_w
            - if side_by_side {
                RESULT_SIDEBAR_W + RESULT_GAP
            } else {
                0.
            };
        let max_w = player_w - 34.;
        // Under the header, above the card's own controls and the agent bar: measured from
        // where they were drawn last (the card's other parts are as tall whatever the
        // picture's height); a guess until the card has been drawn once.
        let probe = self.result.probe.clone();
        let max_h = if let Some(chrome) = probe.chrome_h.get() {
            let offset = probe.card_top.get() - probe.content_top.get();
            // A few points to spare, rounded down: filled to the exact pixel, a fraction too
            // much made the page scroll by a pixel or two.
            (window_h
                - probe.body_top.get()
                - offset
                - chrome
                - crate::agent_bar_view::BAR_ROOM
                - 4.)
                .floor()
        } else {
            window_h - PLAYER_ROOM_H
        }
        .max(if pin_player { 1. } else { 200. });
        let (shown_w, shown_h) = if max_h * w / h > max_w {
            (max_w, max_w * h / w)
        } else {
            (max_h * w / h, max_h)
        };
        let (shown_w, shown_h) = (shown_w.floor(), shown_h.floor());
        let planned_time_known = {
            let scenes = motioon_model::storyboard::scenes(&preview.project.storyboard);
            !scenes.is_empty() && scenes.iter().all(|scene| scene.length.is_some())
        };
        // While it is made, the video shows as soon as the agent has put anything in it: its
        // layers come before it marks where each storyboard scene starts (`SetScene`, often
        // late or last), and waiting for that left the person a black frame the whole build.
        let nothing_built = live
            && preview
                .project
                .main_composition()
                .is_none_or(|c| c.layers.is_empty());
        let image = (!nothing_built)
            .then(|| preview.frame(shown_h, window))
            .flatten();
        // The editor's format tabs, the gear at the strip's end.
        let tabs = theme::segmented("result-tabs")
            .focus_on_press(&self.focus)
            .children(record.formats.iter().map(|f| {
                let on = preview.format == f.id;
                let id = f.id.clone();
                theme::tab(crate::home_ui::format_label(&f.id), on)
                    .child(crate::debug_control::target(format!("result-tab:{}", f.id)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // The time stays: the same moment in the other format.
                        if let Some(v) = this.preview.as_mut() {
                            v.format = id.clone();
                        }
                        cx.notify();
                    }))
            }));
        let picker = preview.format_picker.clone();
        let formats_now = preview.project.formats.clone();
        let main_size = preview.project.main_format().map(|f| (f.width, f.height));
        let reviewing = preview.reviewing;
        let editorial_open = preview.editorial_open;
        let shown_format = preview
            .project
            .format(&preview.format.as_str().into())
            .cloned();
        let motion = record.motion_review.as_ref();
        let stale = motion
            .is_some_and(|r| !r.is_current(&preview.project, &preview.inherited, &preview.bundle));
        let review_dir = preview.dir.clone();
        let export = preview.export.as_ref().map(|(_, s)| {
            s.lock()
                .map(|s| s.clone())
                .unwrap_or(ExportState::Failed("?".into()))
        });
        let active_details = preview
            .export
            .as_ref()
            .map(|(details, _)| details.clone())
            .unwrap_or_default();
        let dl = preview.dl;
        let ticked: Vec<String> = record
            .formats
            .iter()
            .map(|f| f.id.clone())
            .filter(|id| preview.dl_formats.contains(id))
            .collect();
        let (t, d, playing) = (preview.t, preview.duration().max(0.001), preview.playing);
        let at = (t / d).clamp(0.0, 1.0) as f32;
        let minute_digits = ((d * 10.).round() as u64 / 600).to_string().len();
        let clock = |s: f64| crate::presentation::clock_padded(s, minute_digits);
        let bar_bounds: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>> =
            Default::default();
        let cell = bar_bounds.clone();
        let strip_bounds: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>> =
            Default::default();
        let strip_cell = strip_bounds.clone();
        let scrubbing = self.result.scrubbing;
        // Where the pointer is along a box, as a share of the length.
        let frac_in = |b: gpui::Bounds<gpui::Pixels>, x: gpui::Pixels| {
            (f32::from(x - b.origin.x) / f32::from(b.size.width).max(1.0)).clamp(0.0, 1.0) as f64
        };
        // The scenes of the edit as they are on its timeline, against what the storyboard says.
        let edit_scenes: Vec<(String, f64, f64)> = preview
            .project
            .main_composition()
            .map(|c| {
                motioon_model::storyboard::ranges(c)
                    .into_iter()
                    .map(|(n, a, b)| (n.to_string(), a.as_secs_f64(), b.as_secs_f64()))
                    .collect()
            })
            .unwrap_or_default();
        let written: Vec<motioon_model::storyboard::StoryScene> =
            motioon_model::storyboard::scenes(&preview.project.storyboard);
        // While the video is being made, the scenes not on the timeline yet are in the strip
        // too, dashed, after the ones placed, as long as the storyboard says (a scene without
        // a length shares what is left).
        let strip_scenes: Vec<(String, f64, f64, bool)> = {
            let mut out: Vec<(String, f64, f64, bool)> = edit_scenes
                .iter()
                .map(|(n, a, b)| (n.clone(), *a, *b, true))
                .collect();
            let waiting: Vec<&motioon_model::storyboard::StoryScene> = written
                .iter()
                .filter(|s| !edit_scenes.iter().any(|(n, ..)| *n == s.name))
                .collect();
            let mut at = edit_scenes.iter().map(|(_, _, b)| *b).fold(0.0, f64::max);
            let known: f64 = waiting
                .iter()
                .filter_map(|s| s.length.map(|l| l.as_secs_f64()))
                .sum();
            let unknown = waiting.iter().filter(|s| s.length.is_none()).count();
            let share =
                ((preview.duration() - at - known).max(0.0) / unknown.max(1) as f64).max(1.0);
            for s in waiting {
                let len = s.length.map_or(share, |l| l.as_secs_f64());
                out.push((s.name.clone(), at, at + len, false));
                at += len;
            }
            out
        };
        // The strip of scenes, the one at the playhead in the accent, the playhead across it.
        let strip = div()
            .id("result-strip")
            .relative()
            .child(crate::debug_control::target("result-strip"))
            .h(px(22.))
            .flex()
            .gap(px(2.))
            .child(
                gpui::canvas(move |b, _, _| strip_cell.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            // With scrubbing on, the moment under the pointer is shown; a press keeps it.
            .on_mouse_move(cx.listener({
                let strip_bounds = strip_bounds.clone();
                move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                    if !this.result.scrubbing || ev.pressed_button.is_some() {
                        return;
                    }
                    if let (Some(b), Some(v)) = (strip_bounds.get(), this.preview.as_mut())
                        && b.contains(&ev.position)
                        && v.hover_to(frac_in(b, ev.position.x))
                    {
                        cx.notify();
                    }
                }
            }))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener({
                    let strip_bounds = strip_bounds.clone();
                    move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        if !this.result.scrubbing {
                            return;
                        }
                        if let (Some(b), Some(v)) = (strip_bounds.get(), this.preview.as_mut()) {
                            v.hover = None;
                            v.t = frac_in(b, ev.position.x) * v.duration();
                        }
                        cx.notify();
                    }
                }),
            )
            .children(
                strip_scenes
                    .iter()
                    .enumerate()
                    .map(|(i, (n, a, b, placed))| {
                        let start = *a;
                        let here = *placed && t >= *a && t < *b;
                        div()
                            .id(gpui::SharedString::from(format!("result-scene-{i}")))
                            .relative()
                            .child(crate::debug_control::target(format!("result-scene:{i}")))
                            .flex_basis(px(0.))
                            .min_w_0()
                            .px(px(6.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .rounded(px(4.))
                            .text_size(px(11.))
                            .line_height(px(20.))
                            .border_1()
                            .when(here, |d| {
                                d.bg(theme::accent_bg_strong())
                                    .border_color(theme::accent())
                            })
                            .when(!here && *placed, |d| {
                                d.bg(theme::selected())
                                    .border_color(theme::selected())
                                    .hover(|s| s.border_color(theme::control_border()))
                            })
                            // Not built yet: as the storyboard's scene strip draws one waiting.
                            .when(!placed, |d| {
                                d.border_dashed()
                                    .border_color(theme::control_border())
                                    .text_color(theme::muted())
                            })
                            .child(n.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                // Scrubbing, the press already kept the moment under the pointer;
                                // otherwise a scene is gone to from its start.
                                if !this.result.scrubbing
                                    && let Some(v) = this.preview.as_mut()
                                {
                                    v.t = start;
                                }
                                cx.notify();
                            }))
                            .flex_grow_ratio((b - a).max(0.1) as f32)
                    }),
            )
            .child(
                div()
                    .absolute()
                    .top(px(-4.))
                    .h(px(30.))
                    .w(px(2.))
                    .ml(px(-1.))
                    .left(gpui::relative(at))
                    .rounded(px(1.))
                    .bg(theme::fg()),
            );
        let controls = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(theme::command_button("result-restart", "replay", "Play from the start", &crate::commands::RestartPlay, true, cx).on_click(cx.listener(|this, _, _, cx| {
                        this.restart_preview();
                        cx.notify();
                    }))),
            )
            .child(
                crate::home_ui::control(
                div()
                    .id("result-play")
                    .relative()
                    .child(crate::debug_control::target("result-play"))
                    .flex_none()
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme::fg())
                    .tooltip(theme::tooltip(crate::commands::with_keys(if playing { "Pause" } else { "Play" }, &crate::commands::TogglePlay, cx)))
                    // The triangle's weight sits on its flat side: it moves toward its point.
                    .child(theme::icon(if playing { "pause-filled" } else { "play-filled" }, 13.).text_color(theme::bg()).when(!playing, |d| d.ml(px(1.)))),
                    self, window, cx, ("Playback", "result-play", if playing { "Pause preview" } else { "Play preview" }, Some(playing)),
                    |this, _, cx| {
                        if let Some(v) = this.preview.as_mut() { v.playing = !v.playing; }
                        cx.notify();
                    },
                )
            )
            .child(div().flex_none().flex().gap(px(4.)).whitespace_nowrap().font_family(theme::MONO).text_size(px(12.)).child(clock(t)).when(!nothing_built || planned_time_known, |dsp| dsp.child(div().text_color(theme::muted()).child(format!("/ {}", clock(d))))))
            .child(
                div()
                    .id("result-scrub")
                    .relative()
                    .child(crate::debug_control::target("result-scrub"))
                    .flex_1()
                    .min_w_0()
                    .h(px(16.))
                    .child(gpui::canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {}).absolute().size_full())
                    .child(div().absolute().left_0().right_0().top(px(6.)).h(px(4.)).rounded_full().bg(theme::control_border()))
                    .child(div().absolute().left_0().top(px(6.)).h(px(4.)).rounded_full().bg(theme::accent()).w(gpui::relative(at)))
                    .child(div().absolute().top(px(2.)).size(px(12.)).ml(px(-6.)).left(gpui::relative(at)).rounded_full().bg(theme::thumb()).border_2().border_color(theme::accent_bg_strong()).child(crate::debug_control::target("result-knob")))
                    .on_mouse_move(cx.listener({
                        let bar_bounds = bar_bounds.clone();
                        move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                            if !this.result.scrubbing || ev.pressed_button.is_some() {
                                return;
                            }
                            if let (Some(b), Some(v)) = (bar_bounds.get(), this.preview.as_mut())
                                && b.contains(&ev.position)
                                && v.hover_to(frac_in(b, ev.position.x))
                            {
                                cx.notify();
                            }
                        }
                    }))
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener({
                        let bar_bounds = bar_bounds.clone();
                        move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            if let (Some(b), Some(v)) = (bar_bounds.get(), this.preview.as_mut()) {
                                let x = frac_in(b, ev.position.x);
                                v.hover = None;
                                v.playing = false;
                                v.scrubbing = true;
                                v.t = x * v.duration();
                            }
                            cx.notify();
                        }
                    })),
            )
            // On the right, as in the editor's timeline.
            .child(
                div()
                    .id("result-scrubbing")
                    .relative()
                    .child(crate::debug_control::target("result-scrubbing"))
                    .flex_none()
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .when(scrubbing, |d| d.bg(theme::selected()))
                    .hover(|s| s.bg(theme::hover()))
                    .tooltip(theme::tooltip(crate::commands::with_keys(
                        if scrubbing {
                            "Scrubbing on: the frame follows the pointer over the scenes and the time bar"
                        } else {
                            "Scrubbing off: turn on to see the frame under the pointer"
                        },
                        &crate::commands::ToggleScrubbing,
                        cx,
                    )))
                    .child(theme::icon("scrub", 14.).text_color(if scrubbing { theme::accent_text() } else { theme::fg2() }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_scrubbing();
                        cx.notify();
                    })),
            )
            .child(theme::icon_button("result-frame", "ui-camera", "Add this frame to the message", true).on_click(cx.listener(|this, _, _, cx| {
                this.attach_frame();
                cx.notify();
            })));
        // The safe area, as on the editor's canvas: the outside dimmed, the edge dashed, the
        // platform's UI over it if chosen; a platform is chosen from the menu of its button.
        let options: Vec<&'static motioon_model::SafePreset> = shown_format
            .as_ref()
            .map(|f| motioon_model::SafePreset::for_size(f.width, f.height).collect())
            .unwrap_or_default();
        let current = shown_format
            .as_ref()
            .and_then(motioon_model::SafePreset::of)
            .map(|p| p.id);
        let has_safe = shown_format.as_ref().is_some_and(|f| f.has_safe_area());
        let safe_enabled = !options.is_empty() || has_safe;
        let show_safe = self.result.show_safe && has_safe;
        let reel = shown_format
            .as_ref()
            .and_then(crate::reel_ui::ReelKind::of)
            .filter(|_| show_safe && self.result.reel_ui);
        let safe_area = shown_format.as_ref().filter(|_| show_safe).map(|f| {
            let (l, t, r, b) = f.safe_rect();
            let (sx, sy) = (shown_w / f.width as f32, shown_h / f.height as f32);
            let (l, t, r, b) = (l as f32 * sx, t as f32 * sy, r as f32 * sx, b as f32 * sy);
            let shade = theme::safe_shade();
            let rect = |x: f32, y: f32, w: f32, h: f32| {
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w.max(0.)))
                    .h(px(h.max(0.)))
            };
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(rect(0., 0., shown_w, t).bg(shade))
                .child(rect(0., b, shown_w, shown_h - b).bg(shade))
                .child(rect(0., t, l, b - t).bg(shade))
                .child(rect(r, t, shown_w - r, b - t).bg(shade))
                .child(
                    rect(l, t, r - l, b - t)
                        .border_1()
                        .border_dashed()
                        .border_color(theme::safe_line()),
                )
                .children(reel.map(|k| {
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .child(crate::debug_control::target("result-platform-ui"))
                        .children(crate::reel_ui::platform_ui(k, shown_w))
                }))
        });
        // At the card's top right, where the editor has it over the canvas.
        let safe_btn = div()
            .id("result-safe")
            .child(crate::debug_control::target("result-safe"))
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .border_1()
            .border_color(theme::border())
            .when(show_safe || self.result.safe_menu, |d| {
                d.bg(theme::raised())
            })
            .when(!self.result.safe_menu, |d| {
                d.tooltip(theme::tooltip(if safe_enabled {
                    "Safe area"
                } else {
                    "No safe area for this format"
                }))
            })
            .child(
                theme::icon(
                    if reel.is_some() {
                        "rectangle-vertical"
                    } else {
                        "scan"
                    },
                    14.,
                )
                .text_color(if reel.is_some() {
                    theme::accent()
                } else if show_safe {
                    theme::safe_area()
                } else {
                    theme::muted()
                }),
            )
            .when(!safe_enabled, |d| d.opacity(0.45))
            .when(safe_enabled, |d| d.hover(|s| s.bg(theme::hover())));
        let items = self.focus_items.clone();
        let safe_menu = (self.result.safe_menu && safe_enabled).then(|| {
            let slot = options
                .iter()
                .map(|p| crate::reel_ui::safe_logos(p.id).len())
                .max()
                .unwrap_or(0) as f32;
            let slot = (slot * 14. + (slot - 1.).max(0.) * 3.).max(0.);
            let row = |id: String, label: String, checked: bool, logos: &'static [&'static str]| {
                div()
                    .id(gpui::SharedString::from(id.clone()))
                    .relative()
                    .child(crate::debug_control::target(id))
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .text_size(px(12.5))
                    .text_color(theme::fg2())
                    .map(|d| theme::menu_row_fill(d, checked))
                    .child(div().w(px(12.)).flex_none().when(checked, |d| {
                        d.child(theme::icon("check", 12.).text_color(theme::accent()))
                    }))
                    .when(!logos.is_empty(), |d| {
                        d.child(
                            div()
                                .w(px(slot))
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .children(logos.iter().map(|l| theme::logo(l, 14.))),
                        )
                    })
                    .child(div().flex_1().min_w_0().truncate().child(label))
            };
            let mut rows: Vec<AnyElement> = vec![
                row("result-safe-hide".into(), "Hide".into(), !show_safe, &[])
                    .focus_item(&items, "result-safe-hide", cx)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.result.show_safe = false;
                        this.result.safe_menu = false;
                        crate::prefs::set(crate::prefs::SHOW_SAFE, &false);
                        cx.notify();
                    }))
                    .into_any_element(),
            ];
            for p in options.iter().copied() {
                rows.push(
                    row(
                        format!("result-safe:{}", p.id),
                        p.name.into(),
                        show_safe && current == Some(p.id),
                        crate::reel_ui::safe_logos(p.id),
                    )
                    .focus_item(&items, format!("result-safe:{}", p.id), cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.result.safe_menu = false;
                        this.set_result_safe(p, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
                );
            }
            // A safe area of the format's own that matches no platform.
            if current.is_none() && has_safe {
                rows.push(
                    row("result-safe-custom".into(), "Custom".into(), show_safe, &[])
                        .focus_item(&items, "result-safe-custom", cx)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.result.show_safe = true;
                            this.result.safe_menu = false;
                            crate::prefs::set(crate::prefs::SHOW_SAFE, &true);
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            // The platform's UI: only while a platform whose UI can be drawn is shown.
            let ui_ok = show_safe
                && shown_format
                    .as_ref()
                    .and_then(crate::reel_ui::ReelKind::of)
                    .is_some();
            rows.push(
                div()
                    .my(px(4.))
                    .h(px(1.))
                    .bg(theme::border())
                    .into_any_element(),
            );
            rows.push(
                div()
                    .id("result-safe-ui")
                    .relative()
                    .child(crate::debug_control::target("result-safe-ui"))
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .text_size(px(12.5))
                    .when(ui_ok, |d| {
                        d.focus_item(&items, "result-safe-ui", cx)
                            .text_color(theme::fg2())
                            .hover(|s| s.bg(theme::hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.result.reel_ui = !this.result.reel_ui;
                                crate::prefs::set(crate::prefs::REEL_UI, &this.result.reel_ui);
                                cx.notify();
                            }))
                    })
                    .when(!ui_ok, |d| d.text_color(theme::faint()))
                    .child(div().w(px(12.)).flex_none().when(reel.is_some(), |d| {
                        d.child(theme::icon("check", 12.).text_color(theme::accent()))
                    }))
                    .child(div().flex_1().child("Platform UI"))
                    .into_any_element(),
            );
            div()
                .id("result-safe-menu")
                .menu_trap("result-safe-menu", &items.container("result-safe-menu", cx))
                // As wide as its longest platform name (cut past 380), as the editor's.
                .min_w(px(220.))
                .max_w(px(380.))
                .p(px(4.))
                .rounded(px(10.))
                .bg(theme::raised())
                .border_1()
                .border_color(theme::border())
                .shadow_lg()
                .child(
                    div()
                        .px(px(8.))
                        .pt(px(4.))
                        .pb(px(2.))
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::faint())
                        .child("Safe area"),
                )
                .child(theme::menu_rows(rows))
                .popup_in("result-safe-menu-in", true)
        });
        let home = cx.entity().downgrade();
        // The press opens and closes it; a press outside or Escape closes it.
        let safe_btn = crate::popover::press_focuses(safe_btn, &self.focus).into_any_element();
        let safe_btn = crate::popover::popover(
            "result-safe-popover",
            self.result.safe_menu && safe_enabled,
            safe_menu,
            safe_btn,
            move |open, cx| {
                let _ = home.update(cx, |this, cx| {
                    this.result.safe_menu = open && safe_enabled;
                    cx.notify();
                });
            },
        )
        .anchor(gpui::Anchor::TopRight)
        .offset(px(6.))
        .absolute()
        .top_0()
        .right_0();
        let safe_error = self.result.safe_error.clone();
        // While the video is being made the card is edged in the accent (still: the spinners
        // say it is working, and a pulse would redraw the page all the time).
        let border = if live {
            gpui::Hsla::from(theme::accent()).opacity(0.5)
        } else {
            theme::border().into()
        };
        let player = div()
            .id("result-player")
            .relative()
            // A click on the player gives the keyboard back to the page (from the bar), so
            // space plays and pauses.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)),
            )
            .child(probe.watch(move |p, b, window| {
                p.card_top.set(f32::from(b.origin.y));
                let chrome = f32::from(b.size.height) - shown_h;
                if p.chrome_h.replace(Some(chrome)) != Some(chrome) {
                    // The first layout uses an estimate until the card has been measured.
                    window.on_next_frame(|window, _| window.refresh());
                }
            }))
            .flex_none()
            .w(px(player_w))
            .min_w_0()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .rounded(px(12.))
            .bg(theme::surface())
            .border_1()
            .border_color(border)
            .child(
                div()
                    .relative()
                    .flex()
                    .justify_center()
                    // The editor's format settings: every size with its switch, and any size typed.
                    .child(tabs.when(!live, |t| {
                        t.suffix({
                            let open = picker.is_some();
                            let menu = picker.map(|inputs| {
                                self.preview_format_menu(inputs, &formats_now, main_size, cx)
                            });
                            let home = cx.entity().downgrade();
                            // The press on the gear opens and closes the settings; a press outside
                            // or Escape closes them.
                            crate::popover::popover_in(
                                "preview-format-popover",
                                open,
                                menu,
                                div()
                                    .id("preview-add-format")
                                    .relative()
                                    .child(crate::debug_control::target("preview-add-format"))
                                    .size(px(24.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .when(open, |d| d.bg(theme::selected()))
                                    .hover(|s| s.bg(theme::hover()))
                                    .tooltip(theme::tooltip(
                                        "Formats: the sizes this video is made in",
                                    ))
                                    .child(theme::icon("settings", 14.).text_color(theme::muted()))
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.focus(&this.focus, cx)
                                        }),
                                    )
                                    .into_any_element(),
                                move |open, window, cx| {
                                    let _ = home.update(cx, |this, cx| {
                                        let picker = open.then(|| {
                                            ["Width", "Height"].map(|name| {
                                                let input = cx.new(|cx| {
                                                    InputState::new(window, cx).placeholder(name)
                                                });
                                                // Reached with Tab, a box's text is selected.
                                                crate::focus::select_when_tabbed(&input, cx);
                                                input
                                            })
                                        });
                                        if let Some(v) = this.preview.as_mut() {
                                            v.format_picker = picker;
                                        }
                                        cx.notify();
                                    });
                                },
                            )
                            .offset(px(6.))
                        })
                    }))
                    .children(safe_error.map(|e| {
                        div()
                            .absolute()
                            .left_0()
                            .top(px(6.))
                            .max_w(px(220.))
                            .text_size(px(11.5))
                            .text_color(theme::danger_text())
                            .child(e)
                    }))
                    .child(safe_btn),
            )
            .child(
                div().flex().items_center().justify_center().child(
                    div()
                        .relative()
                        .w(px(shown_w))
                        .h(px(shown_h))
                        .rounded(px(8.))
                        .overflow_hidden()
                        .bg(gpui::black())
                        .when_some(image, |d, img| {
                            d.child(gpui::img(img).size_full().rounded(px(8.)))
                        })
                        .when(nothing_built, |d| {
                            d.flex()
                                .items_center()
                                .justify_center()
                                .child(theme::spinner(24., theme::accent()))
                        })
                        .children(safe_area),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(strip)
                    .child(controls),
            )
            // Off the scenes and the time bar, a hover scrub ends: the playhead's moment again.
            .on_mouse_move(cx.listener({
                let (bar_bounds, strip_bounds) = (bar_bounds.clone(), strip_bounds.clone());
                move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                    let over =
                        |c: &std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>| {
                            c.get().is_some_and(|b| b.contains(&ev.position))
                        };
                    if !over(&bar_bounds)
                        && !over(&strip_bounds)
                        && this.preview.as_mut().is_some_and(|v| v.end_hover())
                    {
                        cx.notify();
                    }
                }
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                // Out of the player altogether.
                if !*hovered && this.preview.as_mut().is_some_and(|v| v.end_hover()) {
                    cx.notify();
                }
            }))
            // Held, the bar follows the pointer anywhere on the player until it is let go.
            .on_mouse_move(cx.listener({
                let bar_bounds = bar_bounds.clone();
                move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                    if let (Some(b), Some(v)) = (bar_bounds.get(), this.preview.as_mut())
                        && v.scrubbing
                    {
                        if ev.pressed_button != Some(gpui::MouseButton::Left) {
                            v.scrubbing = false;
                            return;
                        }
                        let x = (f32::from(ev.position.x - b.origin.x)
                            / f32::from(b.size.width).max(1.0))
                        .clamp(0.0, 1.0) as f64;
                        v.t = x * v.duration();
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if let Some(v) = this.preview.as_mut() {
                        v.scrubbing = false;
                    }
                }),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if let Some(v) = this.preview.as_mut() {
                        v.scrubbing = false;
                    }
                }),
            );

        // Checks: each scene's length against the storyboard, and each format's layout; what
        // to look at first, each with what can be done about it.
        struct Check {
            place: String,
            text: String,
            action: (&'static str, String),
        }
        let mut look: Vec<Check> = Vec::new();
        let mut fine: Vec<String> = Vec::new();
        for f in &record.formats {
            if f.layout_issues == 0 {
                fine.push(format!(
                    "{} has no sampled layout warnings",
                    crate::home_ui::format_label(&f.id)
                ));
            } else {
                let first = f
                    .layout
                    .lines()
                    .find(|l| l.trim_start().starts_with("- "))
                    .map(|l| l.trim().trim_start_matches("- ").to_string())
                    .unwrap_or_else(|| {
                        format!("{} to look at", theme::count(f.layout_issues, "thing"))
                    });
                look.push(Check {
                    place: crate::home_ui::format_label(&f.id),
                    text: first.clone(),
                    action: (
                        "Fix",
                        format!(
                            "In the {} format the layout check says: {first}. Fix it.",
                            f.id
                        ),
                    ),
                });
            }
        }
        let mut as_written: Vec<String> = Vec::new();
        for (name, a, b) in &edit_scenes {
            let len = b - a;
            match written.iter().find(|s| s.name == *name).and_then(|s| s.length).map(|l| l.as_secs_f64()) {
                Some(w) if (len - w).abs() >= 0.05 => look.push(Check {
                    place: format!("{name} · {len:.1}s"),
                    text: if len > w { format!("Runs {:.1}s past the storyboard.", len - w) } else { format!("Ends {:.1}s before the storyboard says.", w - len) },
                    action: ("Keep", format!("Write the length the scene {name} has now ({len:.1}s) into the storyboard.")),
                }),
                _ => as_written.push(name.clone()),
            }
        }
        for s in written
            .iter()
            .filter(|s| !edit_scenes.iter().any(|(n, ..)| *n == s.name))
        {
            look.push(Check {
                place: s.name.clone(),
                text: "In the storyboard, not on the timeline.".into(),
                action: (
                    "Fix",
                    format!(
                        "The scene {} of the storyboard is not on the timeline. Build it.",
                        s.name
                    ),
                ),
            });
        }
        let motion_message = match motion {
            _ if stale => "Motion review is out of date.".into(),
            Some(report) if !report.missing.is_empty() => {
                format!("Motion review incomplete: {}", report.missing.join("; "))
            }
            Some(report) => format!(
                "Motion sampled in {}.",
                theme::count(report.formats.len(), "format")
            ),
            None => "Motion has not been reviewed.".into(),
        };
        let motion_rows = motion.filter(|_| !stale).into_iter().flat_map(|r| r.findings.iter())
            .take(12).enumerate().map(|(i, finding)| {
                let at = finding.at;
                let format = finding.format.clone();
                let decision = motion.and_then(|report| motioon_model::productions::finding_decision(&review_dir, &report.fingerprint, finding));
            let resolved = decision.as_ref().is_some_and(|d| matches!(d.decision, motioon_model::productions::Decision::FalseAlarm));
            let status = match decision.as_ref().map(|d| d.decision) {
                None => "Candidate",
                Some(motioon_model::productions::Decision::Confirmed) => "Confirmed",
                Some(motioon_model::productions::Decision::FalseAlarm) => "False alarm",
                Some(motioon_model::productions::Decision::Inconclusive) => "Inconclusive",
            };
            let ask = format!("Inspect Checks finding {} in {} at {}: {}. Call record_motion_decision with its id and the evidence before editing. If you confirm an unintended issue, fix only that issue and check the result again.",
                finding.key(), format, at, finding.detail);
                let timestamp = at.rounded_to_ms();
                let preview_button = crate::home_ui::ghost_btn(format!("motion-preview-{i}"), "Preview")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(v) = this.preview.as_mut() {
                            v.playing = false;
                            v.format = format.clone();
                            v.t = at.as_secs_f64().min(v.duration());
                            v.mixed = None;
                        }
                        cx.notify();
                    }));
                let fix_button = crate::home_ui::ghost_btn(format!("motion-fix-{i}"), "Fix")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send_chat(ask.clone(), Vec::new(), cx);
                        this.bar.sheet = crate::agent_bar::Sheet::Open;
                        cx.notify();
                    }));
                finding_row(
                    i,
                    Finding {
                    format: crate::home_ui::format_label(&finding.format),
                    at: timestamp.to_string(),
                    detail: format!("{status} · {}", finding.detail),
                    reading: finding.reading.as_ref().map(|evidence| format!(
                        "Reading time · {} to {} · {} words · {} opacity",
                        evidence.from.rounded_to_ms(), evidence.to.rounded_to_ms(), evidence.words, crate::presentation::percent(evidence.opacity_threshold)
                    )),
                    decision: decision.map(|decision| decision.reason),
                    },
                    preview_button.into_any_element(),
                    (!resolved).then(|| fix_button.into_any_element()),
                )
            }).collect::<Vec<_>>();
        let editorial = motion
            .filter(|_| !stale)
            .and_then(|report| report.editorial.last())
            .cloned();
        let scene_summary = if as_written.is_empty() {
            None
        } else {
            Some(format!(
                "Storyboard timing matches: {}",
                list_words(&as_written)
            ))
        };
        let layout_summary = (!fine.is_empty()).then(|| fine.join(" · "));
        let checks = result_card()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(title("Checks"))
                    .when(!live, |d| {
                        d.child(review_again_button(reviewing).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let Some(preview) = this
                                    .preview
                                    .as_mut()
                                    .filter(|v| !v.reviewing && v.dir == review_dir)
                                else {
                                    return;
                                };
                                preview.reviewing = true;
                                let dir = review_dir.clone();
                                let review = cx.background_executor().spawn({
                                    let dir = dir.clone();
                                    async move { motioon_production::review_version(&dir) }
                                });
                                cx.spawn(async move |home, cx| {
                                    let result = review.await;
                                    let _ = home.update(cx, |this, cx| {
                                        if let Some(preview) =
                                            this.preview.as_mut().filter(|v| v.dir == dir)
                                        {
                                            preview.reviewing = false;
                                        } else if let Some(state) = this
                                            .project
                                            .as_mut()
                                            .and_then(|p| p.preview_states.get_mut(&dir))
                                        {
                                            state.reviewing = false;
                                        }
                                        if let Err(e) = result {
                                            this.error = Some(e.to_string());
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                                cx.notify();
                            },
                        )))
                    }),
            )
            .children(scene_summary.into_iter().chain(layout_summary).map(note))
            .children(look.into_iter().enumerate().map(|(i, c)| {
                let ask = c.action.1.clone();
                check_row(
                    i,
                    c.place,
                    c.text,
                    c.action.0,
                    cx.listener(move |this, _, _, cx| {
                        this.send_chat(ask.clone(), Vec::new(), cx);
                        this.bar.sheet = crate::agent_bar::Sheet::Open;
                        cx.notify();
                    }),
                )
            }))
            .child(motion_heading(motion_message))
            .children(motion_rows)
            .when_some(editorial, |d, text| {
                d.child(
                    crate::home_ui::ghost_btn(
                        "motion-review-details",
                        if editorial_open {
                            "Hide agent report"
                        } else {
                            "Show agent report"
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(v) = this.preview.as_mut() {
                            v.editorial_open = !v.editorial_open;
                        }
                        cx.notify();
                    })),
                )
                .when(editorial_open, |d| {
                    d.child(crate::markdown::render(&text, None, None))
                })
            });
        // Download: the formats ticked, at the size, rate and codec chosen, made now.
        let downloading = export.as_ref().is_some_and(|e| e.busy());
        let summary = download_summary(dl.codec, dl.fps, dl.scale);
        let format_rows = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(record.formats.iter().map(|f| {
                let on = ticked.contains(&f.id);
                let id = f.id.clone();
                let (fw, fh) = (
                    (f.width as f64 * dl.scale).round() as u32,
                    (f.height as f64 * dl.scale).round() as u32,
                );
                let row = format_row(&f.id, f.width, f.height, (fw, fh), on, f.layout_issues);
                crate::home_ui::control(
                    row,
                    self,
                    window,
                    cx,
                    (
                        "Download options",
                        format!("dl-format:{id}"),
                        format!("Include {}", crate::home_ui::format_label(&id)),
                        Some(on),
                    ),
                    move |this, _, cx| {
                        if let Some(v) = this.preview.as_mut() {
                            if v.dl_formats.contains(&id) {
                                if v.dl_formats.len() > 1 {
                                    v.dl_formats.retain(|x| *x != id);
                                }
                            } else {
                                v.dl_formats.push(id.clone());
                            }
                        }
                        cx.notify();
                    },
                )
            }));
        let sizes = crate::home_ui::seg_fill().children(motioon_media::SCALES.map(|(v, name)| {
            let button = crate::home_ui::seg_fill_item(
                format!("dl-size:{v}"),
                name,
                (dl.scale - v).abs() < 0.01,
            );
            crate::home_ui::control(
                button,
                self,
                window,
                cx,
                (
                    "Download options",
                    format!("dl-size:{v}"),
                    format!("Size {name}"),
                    Some((dl.scale - v).abs() < 0.01),
                ),
                move |this, _, cx| {
                    if let Some(p) = this.preview.as_mut() {
                        p.dl.scale = v;
                    }
                    cx.notify();
                },
            )
        }));
        let rates = crate::home_ui::seg_fill().children(motioon_media::FPS_CHOICES.map(|v| {
            let button =
                crate::home_ui::seg_fill_item(format!("dl-fps:{v}"), v.to_string(), dl.fps == v);
            crate::home_ui::control(
                button,
                self,
                window,
                cx,
                (
                    "Download options",
                    format!("dl-fps:{v}"),
                    format!("{v} frames per second"),
                    Some(dl.fps == v),
                ),
                move |this, _, cx| {
                    if let Some(p) = this.preview.as_mut() {
                        p.dl.fps = v;
                    }
                    cx.notify();
                },
            )
        }));
        let codecs = crate::home_ui::seg_fill().children(motioon_media::Codec::ALL.map(|c| {
            let button = crate::home_ui::seg_fill_item(
                format!("dl-codec:{}", c.id()),
                c.label(),
                dl.codec == c,
            );
            crate::home_ui::control(
                button,
                self,
                window,
                cx,
                (
                    "Download options",
                    format!("dl-codec:{}", c.id()),
                    format!("Codec {}", c.label()),
                    Some(dl.codec == c),
                ),
                move |this, _, cx| {
                    if let Some(p) = this.preview.as_mut() {
                        p.dl.codec = c;
                    }
                    cx.notify();
                },
            )
        }));
        let dir2 = shown_dir.clone();
        let files = ticked.len();
        let go = ticked.clone();
        let download_label = if files == 1 {
            format!("Download {}", crate::home_ui::format_label(&ticked[0]))
        } else {
            format!("Download {files} files")
        };
        let button = crate::home_ui::control(
            download_button(download_label),
            self,
            window,
            cx,
            (
                "Download options",
                "result-download",
                format!("Download {}", theme::count(files, "file")),
                None,
            ),
            move |this, window, cx| {
                window.focus(&this.focus, cx);
                this.download(dir2.clone(), go.clone(), cx);
                cx.notify();
            },
        );
        let download = download_action(export.as_ref(), button.into_any_element());
        // A newer try that did not make a video: said over the one shown, which is older.
        let failed_after = versions
            .iter()
            .take_while(|(d, _)| *d != shown_dir)
            .find(|(dir, r)| {
                r.phase != Phase::Done
                    && self
                        .production_of(&path, cx)
                        .is_none_or(|pr| pr.finished() || pr.dir != *dir)
            })
            .filter(|_| !live)
            .map(|(_, r)| {
                r.error
                    .clone()
                    .unwrap_or_else(|| crate::home_data::INTERRUPTED.to_string())
            });
        let details = if live {
            self.first_build(info, cx)
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(RESULT_GAP))
                .child(download_card(
                    downloading,
                    summary,
                    format_rows,
                    [("Size", sizes), ("Frame rate", rates), ("Codec", codecs)],
                    dl.codec,
                    downloading.then_some(active_details),
                    download,
                ))
                .child(checks)
                .into_any_element()
        };
        let sidebar = div().w(px(RESULT_SIDEBAR_W)).flex_none();
        let sidebar = if pin_player {
            sidebar
                .id("result-sidebar")
                .h_full()
                .overflow_y_scroll()
                .track_scroll(&self.result.download_scroll)
                .pb(px(crate::agent_bar_view::BAR_ROOM))
                .child(details)
                .into_any_element()
        } else {
            sidebar.child(details).into_any_element()
        };
        let columns = div()
            .flex()
            .items_start()
            .min_h_0()
            .gap(px(RESULT_GAP))
            .when(!side_by_side, |d| d.flex_col())
            .when(pin_player, |d| d.flex_1())
            .child(player)
            .child(sidebar);
        let content = div()
            .relative()
            .child(probe.watch(|p, b, _| p.content_top.set(f32::from(b.origin.y))))
            .flex()
            .flex_col()
            .gap(px(RESULT_GAP))
            .children(failed_after.map(|e| {
                div()
                    .relative()
                    .child(crate::debug_control::target("result-failure"))
                    .flex_none()
                    .w(px(page_w))
                    .min_w_0()
                    .whitespace_normal()
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(10.))
                    .bg(theme::danger_bg())
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(theme::danger_text())
                    .child(format!(
                        "The last try did not make a video: {e} This is the one made before."
                    ))
            }))
            .child(columns);
        if pin_player {
            content.size_full().px(px(24.)).into_any_element()
        } else {
            project_body_scroll(content)
                .track_scroll(&self.result.download_scroll)
                .into_any_element()
        }
    }

    /// "Version 2 · today 14:20", a menu of every video made of the open project.
    pub(crate) fn versions_button(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let items = self.focus_items.clone();
        let path = self.project.as_ref()?.path.clone();
        let made: Vec<(PathBuf, Record)> = productions::list(&path)
            .into_iter()
            .filter(|(_, r)| r.phase == Phase::Done)
            .collect();
        let shown_dir = self
            .preview
            .as_ref()
            .map(|v| v.dir.clone())
            .filter(|d| made.iter().any(|(m, _)| m == d))
            .or_else(|| made.first().map(|(d, _)| d.clone()))?;
        let versions_open = self.preview.as_ref().is_some_and(|v| v.versions_open);
        let index = made.iter().position(|(d, _)| *d == shown_dir).unwrap_or(0);
        // Named as agents name them (list_versions): production folders are named by when
        // they were made ("20261113-142000").
        let ids: Vec<String> = made
            .iter()
            .map(|(dir, _)| {
                dir.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .collect();
        let version_label = |i: usize| {
            let id = &ids[i];
            (
                motioon_mcp::versions::version_name(&ids, id).unwrap_or_default(),
                motioon_mcp::versions::when(id),
            )
        };
        let (vname, vwhen) = version_label(index);
        let rows: Vec<AnyElement> = made
            .iter()
            .enumerate()
            .map(|(i, (dir, rec))| {
                let (n, w) = version_label(i);
                let (dir, rec) = (dir.clone(), rec.clone());
                div()
                    .id(gpui::SharedString::from(format!("version-{i}")))
                    .focus_item(&items, format!("version:{i}"), cx)
                    .relative()
                    .child(crate::debug_control::target(format!("version:{i}")))
                    .h(px(32.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(8.))
                    .map(|d| theme::menu_row_fill(d, i == index))
                    .child(div().flex_1().text_size(px(12.5)).child(n.clone()))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child(w),
                    )
                    .child({
                        let (doomed, label) = (dir.clone(), n);
                        div()
                            .id(gpui::SharedString::from(format!("version-delete-{i}")))
                            .relative()
                            .child(crate::debug_control::target(format!("version-delete:{i}")))
                            .size(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .hover(|s| s.bg(theme::hover()))
                            .tooltip(theme::tooltip("Delete this version…"))
                            .child(theme::icon("trash-2", 12.).text_color(theme::muted()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if let Some(v) = this.preview.as_mut() {
                                    v.versions_open = false;
                                }
                                this.delete_version(doomed.clone(), label.clone(), window, cx);
                            }))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match Preview::open(&dir, &rec) {
                            Ok(v) => this.replace_preview(Some(v)),
                            Err(e) => {
                                this.error = Some(format!("The version could not be opened: {e}"))
                            }
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        let menu = versions_open.then(|| {
            div()
                .id("versions-menu")
                .menu_trap("versions-menu", &items.container("versions-menu", cx))
                .w(px(240.))
                .max_h(px(320.))
                .overflow_y_scroll()
                .p(px(4.))
                .rounded(px(12.))
                .bg(theme::raised())
                .border_1()
                .border_color(theme::border())
                .shadow_lg()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(theme::MENU_GAP))
                        .children(rows),
                )
                .into_any_element()
        });
        let home = cx.entity().downgrade();
        Some(
            // The press opens and closes the list; a press outside or Escape closes it.
            crate::popover::popover(
                "result-versions-popover",
                versions_open,
                menu,
                div()
                    .id("result-versions")
                    .relative()
                    .child(crate::debug_control::target("result-versions"))
                    .h(px(30.))
                    .pl(px(12.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme::border())
                    .text_size(px(12.5))
                    .hover(|s| s.bg(theme::hover()))
                    .tooltip(theme::tooltip(format!(
                        "{vname} of {}, pick another",
                        made.len()
                    )))
                    .child(div().font_weight(gpui::FontWeight::MEDIUM).child(vname))
                    .child(div().text_color(theme::muted()).child(vwhen))
                    .child(theme::icon("chevrons-up-down", 12.).text_color(theme::muted()))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)),
                    )
                    .into_any_element(),
                move |open, cx| {
                    let _ = home.update(cx, |this, cx| {
                        if let Some(v) = this.preview.as_mut() {
                            v.versions_open = open;
                        }
                        cx.notify();
                    });
                },
            )
            .anchor(gpui::Anchor::TopRight)
            .offset(px(4.))
            .into_any_element(),
        )
    }

    /// Exports one format of a production to a folder the person picks, on a thread of its own.
    fn download(&mut self, dir: PathBuf, format: Vec<String>, cx: &mut Context<Self>) {
        let rx = crate::system::pick_save_folder(cx, "Save Here");
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(folder) = paths.into_iter().next()
            {
                let _ = this.update(cx, |home, cx| {
                    home.export_to(dir, format, folder, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Exports `formats` of a production into `folder`, one after another on a thread of its own.
    pub(crate) fn export_to(
        &mut self,
        dir: PathBuf,
        formats: Vec<String>,
        folder: PathBuf,
        cx: &mut gpui::App,
    ) {
        let Some(preview) = self.preview.as_mut() else {
            return;
        };
        let state = Arc::new(Mutex::new(ExportState::Running(0.0)));
        let how = preview.dl;
        let dimensions = formats
            .iter()
            .map(|id| {
                let label = crate::home_ui::format_label(id);
                preview
                    .project
                    .format(&id.as_str().into())
                    .map_or(label.clone(), |f| {
                        let (width, height) = f.output_size(how.scale);
                        format!("{label} ({width}×{height})")
                    })
            })
            .collect::<Vec<_>>()
            .join(", ");
        let codec = how.codec.label();
        preview.export = Some((
            format!("{dimensions} · {} fps · {codec}", how.fps),
            state.clone(),
        ));
        let owner = Some(self.window_id);
        let download = (dir.clone(), state.clone());
        self.running.update(cx, |r, cx| {
            r.add_download(owner, download.0, download.1, cx)
        });
        std::thread::spawn(move || {
            let count = formats.len().max(1) as f32;
            let mut last = Err(anyhow::anyhow!("nothing was chosen"));
            for (i, format) in formats.iter().enumerate() {
                if state
                    .lock()
                    .is_ok_and(|s| matches!(*s, ExportState::Cancelling | ExportState::Cancelled))
                {
                    break;
                }
                let progress_state = state.clone();
                last =
                    motioon_production::export_format_as(&dir, format, &folder, how, &mut |done| {
                        if let Ok(mut s) = progress_state.lock() {
                            if matches!(*s, ExportState::Cancelling | ExportState::Cancelled) {
                                return false;
                            }
                            *s = ExportState::Running((i as f32 + done) / count);
                        }
                        true
                    });
                if last.is_err() {
                    break;
                }
            }
            if let Ok(mut s) = state.lock() {
                if matches!(*s, ExportState::Cancelling | ExportState::Cancelled) {
                    *s = ExportState::Cancelled;
                    return;
                }
                *s = match last {
                    Ok(file) => ExportState::Done(file),
                    Err(e) => ExportState::Failed(format!("{e:#}")),
                };
            }
        });
    }

    /// The add-format menu of the Preview: the rows of the editor's format settings (a switch
    /// per size; the video's first format stays on), then a size typed in pixels.
    fn preview_format_menu(
        &self,
        inputs: [Entity<InputState>; 2],
        formats: &[Format],
        main_size: Option<(u32, u32)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = self.focus_items.clone();
        use crate::ui::canvas::{FormatRow, format_logos, format_note, format_row, size_box};
        let custom = inputs.clone();
        let [w_box, h_box] = &inputs;
        let custom_row = div().mt(px(4.)).pt(px(8.)).px(px(8.)).pb(px(6.)).border_t_1().border_color(theme::border())
            .flex().flex_col().gap(px(6.))
            .child(div().text_size(px(theme::TEXT_XS)).text_color(theme::muted()).child("Add a size (pixels)"))
            .child(div().flex().items_center().gap(px(6.))
                .child(size_box("preview-format-width", w_box))
                .child(div().text_color(theme::faint()).child("×"))
                .child(size_box("preview-format-height", h_box))
                .child(div().id("preview-format-custom-add").focus_item(&items, "preview-format-custom-add", cx).relative().child(crate::debug_control::target("preview-format-custom-add"))
                    .h(px(28.)).px(px(10.)).flex().items_center().rounded(px(theme::RADIUS)).bg(theme::card())
                    .text_size(px(12.)).text_color(theme::fg2()).hover(|s| s.bg(theme::hover()).text_color(theme::fg()))
                    .child("Add")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let sizes = custom.each_ref().map(|input| crate::calc::eval(&input.read(cx).value()));
                        match sizes {
                            [Some(w), Some(h)] if let Some((w, h)) = Format::typed_size(w, h) => {
                                this.add_preview_format(w, h, None, cx);
                            }
                            _ => {
                                let (low, high) = (Format::SIZES.start(), Format::SIZES.end());
                                this.error = Some(format!("Add format: enter a width and a height from {low} to {high} pixels (nothing was added)"));
                                cx.notify();
                            }
                        }
                    }))));
        let rows = motioon_model::FORMAT_PRESETS
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let (w, h) = (p.width, p.height);
                let on = formats.iter().any(|f| f.enabled && p.matches(f));
                let locked = main_size == Some((w, h));
                format_row(FormatRow {
                    id: ("preview-format", i).into(),
                    target: format!("preview-format:{}", p.id),
                    size: (w, h),
                    title: p.name.into(),
                    numeric: false,
                    ratio: p.ratio.into(),
                    detail: Some(format!("{w}×{h}")),
                    note: format_note(p.id),
                    logos: format_logos(p.id),
                    on,
                    locked,
                    remove: None,
                })
                // A size that can be turned off or on: a stop of the menu, Enter switches it.
                .map(|d| {
                    if locked {
                        d
                    } else {
                        d.focus_item(&items, format!("preview-format:{}", p.id), cx)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if on {
                                    this.turn_off_preview_format(w, h, cx);
                                } else {
                                    this.add_preview_format(w, h, Some(p), cx);
                                }
                            }))
                    }
                })
            })
            .collect::<Vec<_>>();
        // The video's own sizes no preset has, each with its switch, as in the editor.
        let mut own: Vec<(u32, u32)> = formats
            .iter()
            .map(|f| (f.width, f.height))
            .filter(|&(w, h)| {
                !motioon_model::FORMAT_PRESETS
                    .iter()
                    .any(|p| p.width == w && p.height == h)
            })
            .collect();
        own.dedup();
        let own_rows = (!own.is_empty()).then(|| {
            div()
                .mt(px(4.))
                .pt(px(6.))
                .border_t_1()
                .border_color(theme::border())
                .child(
                    div()
                        .px(px(8.))
                        .pb(px(4.))
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::muted())
                        .child("Custom sizes"),
                )
                .children(own.into_iter().enumerate().map(|(i, (w, h))| {
                    let on = formats
                        .iter()
                        .any(|f| f.enabled && f.width == w && f.height == h);
                    let locked = main_size == Some((w, h));
                    format_row(FormatRow {
                        id: ("preview-format-own", i).into(),
                        target: format!("preview-format:{w}x{h}"),
                        size: (w, h),
                        title: format!("{w}×{h}").into(),
                        numeric: true,
                        ratio: motioon_model::ratio_label(w, h).into(),
                        detail: None,
                        note: None,
                        logos: &[],
                        on,
                        locked,
                        remove: None,
                    })
                    // A size that can be turned off or on: a stop of the menu, Enter switches it.
                    .map(|d| {
                        if locked {
                            d
                        } else {
                            d.focus_item(&items, format!("preview-format:{w}x{h}"), cx)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if on {
                                        this.turn_off_preview_format(w, h, cx);
                                    } else {
                                        this.add_preview_format(w, h, None, cx);
                                    }
                                }))
                        }
                    })
                }))
        });
        div()
            .relative()
            .child(crate::debug_control::target("preview-format-menu"))
            .child(
                div()
                    .id("preview-format-menu")
                    // Tab stays among its boxes while it is open.
                    .menu_trap("preview-format-menu", &self.format_menu_focus)
                    .w(px(320.))
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .p(px(4.))
                    .rounded(px(theme::RADIUS_LG))
                    .bg(theme::raised())
                    .border_1()
                    .border_color(theme::border())
                    .shadow_lg()
                    .child(theme::menu_rows(rows).children(own_rows).child(custom_row)),
            )
            .into_any_element()
    }

    fn add_preview_format(
        &mut self,
        width: u32,
        height: u32,
        preset: Option<&FormatPreset>,
        cx: &mut Context<Self>,
    ) {
        if self.talk(cx).is_some_and(|chat| {
            matches!(
                chat.status(),
                motioon_production::chat::ChatStatus::Busy
                    | motioon_production::chat::ChatStatus::Starting
            )
        }) {
            self.error = Some("Add format: wait for the agent to finish making changes".into());
            cx.notify();
            return;
        }
        let running = self.running.read(cx);
        let Some(v) = self.preview.as_mut().filter(|v| !v.live && !v.reviewing) else {
            return;
        };
        let chat_session = self
            .project
            .as_ref()
            .and_then(|p| running.chat(&crate::running::Talk::Project(p.path.clone())))
            .and_then(|chat| chat.session_at(&v.bundle));
        // A size no preset has is remembered for the format menus, as the editor's are.
        crate::prefs::remember_custom_size((width, height));
        let store = match edit_session(v, chat_session) {
            Ok(store) => store,
            Err(error) => {
                self.error = Some(format!("Could not add the format: {error}"));
                cx.notify();
                return;
            }
        };
        let mut session = store.lock().unwrap_or_else(|e| e.into_inner());
        let id = match session.project().add_sized_format(width, height, preset) {
            motioon_model::SizedFormat::Present(id) => Some(id),
            motioon_model::SizedFormat::Add {
                format, commands, ..
            } => {
                let label = format!("Add format: {width}×{height}");
                crate::home::run(&mut *session, label, commands, &mut self.error).then_some(format)
            }
        };
        drop(session);
        if let Some(id) = id {
            v.editor_session = Some(store);
            v.reload_if_changed();
            v.format = id.0;
            v.mixed = None;
            self.error = v.take_refresh_error();
        }
        cx.notify();
    }

    /// The format of this size in the video turned off (its layers' changes for it are kept,
    /// as in the editor), one undo step in the video's own history.
    fn turn_off_preview_format(&mut self, width: u32, height: u32, cx: &mut Context<Self>) {
        let running = self.running.read(cx);
        let Some(v) = self.preview.as_mut().filter(|v| !v.live && !v.reviewing) else {
            return;
        };
        let Some(format) = v
            .project
            .formats
            .iter()
            .find(|f| f.enabled && f.width == width && f.height == height)
            .cloned()
        else {
            return;
        };
        let chat_session = self
            .project
            .as_ref()
            .and_then(|p| running.chat(&crate::running::Talk::Project(p.path.clone())))
            .and_then(|chat| chat.session_at(&v.bundle));
        let store = match edit_session(v, chat_session) {
            Ok(store) => store,
            Err(error) => {
                self.error = Some(format!("Could not turn off the format: {error}"));
                cx.notify();
                return;
            }
        };
        let off = vec![Command::SetFormatValue {
            format: format.id.clone(),
            path: "enabled".into(),
            value: serde_json::Value::Bool(false),
        }];
        let label = format!("Turn off format: {width}×{height}");
        let mut session = store.lock().unwrap_or_else(|e| e.into_inner());
        let done = crate::home::run(&mut *session, label, off, &mut self.error);
        drop(session);
        if done {
            v.editor_session = Some(store);
            v.reload_if_changed();
            self.error = v.take_refresh_error();
        }
        cx.notify();
    }

    /// The safe area of the format shown set to a platform's, in the made video's edit (one
    /// undo step, as in the editor), and shown.
    pub(crate) fn set_result_safe(
        &mut self,
        preset: &'static motioon_model::SafePreset,
        cx: &gpui::App,
    ) {
        self.result.show_safe = true;
        crate::prefs::set(crate::prefs::SHOW_SAFE, &true);
        self.result.safe_error = None;
        let running = self.running.read(cx);
        // The video being made is the agent's to change until it is done, and one being
        // reviewed is left as it is until the review is back.
        let Some(v) = self.preview.as_mut().filter(|v| !v.live && !v.reviewing) else {
            return;
        };
        let Some(format) = v.project.format(&v.format.as_str().into()).cloned() else {
            return;
        };
        if format.safe_area == Some(preset.insets(format.width)) {
            return;
        }
        let cmd = motioon_model::Command::SetFormatValue {
            format: format.id.clone(),
            path: "safe_area".into(),
            value: serde_json::json!(preset.id),
        };
        // The session the other edits of the video go through: one history with them and
        // the conversation's, so the change is not taken for one made outside.
        let chat_session = self
            .project
            .as_ref()
            .and_then(|p| running.chat(&crate::running::Talk::Project(p.path.clone())))
            .and_then(|chat| chat.session_at(&v.bundle));
        let store = match edit_session(v, chat_session) {
            Ok(store) => store,
            Err(e) => {
                self.result.safe_error = Some(format!("The safe area was not set: {e}"));
                return;
            }
        };
        let label = format!("Safe area: {}", preset.name);
        let mut session = store.lock().unwrap_or_else(|e| e.into_inner());
        let done = crate::home::run(&mut *session, label, vec![cmd], &mut self.result.safe_error);
        drop(session);
        if done {
            v.editor_session = Some(store);
            v.reload_if_changed();
        }
    }

    /// Hover scrubbing on or off on the Result page, kept as the editor keeps it.
    pub(crate) fn toggle_scrubbing(&mut self) {
        self.result.scrubbing = !self.result.scrubbing;
        if !self.result.scrubbing
            && let Some(v) = self.preview.as_mut()
        {
            v.end_hover();
        }
        crate::prefs::set(crate::prefs::SCRUBBING, &self.result.scrubbing);
    }

    /// Whether something on the video section moves on its own (playing), so the screen is
    /// drawn again. Productions and downloads are drawn again by the running work's notices.
    pub(crate) fn video_busy(&mut self) -> bool {
        let playing = self.preview.as_mut().is_some_and(|v| v.tick());
        if let Some(e) = self.preview.as_mut().and_then(Preview::take_refresh_error) {
            self.error = Some(e);
        }
        let on_result = self
            .project
            .as_ref()
            .is_some_and(|p| p.tab == crate::project_screen::ProjectTab::Result);
        let picture_changed = on_result
            && self.preview.as_ref().is_some_and(|v| {
                v.shown
                    .as_ref()
                    .is_some_and(|shown| shown.3 != v.media_arrived())
            });
        // The component open on the Components page plays too (only while it is shown).
        let on_components = self.project.is_none()
            && matches!(
                self.screen,
                crate::home::Screen::Workspace(
                    crate::home::WsTab::Components | crate::home::WsTab::Library
                )
            );
        let component = on_components && self.components.player.as_mut().is_some_and(|p| p.tick());
        let playing = playing || component;
        playing || picture_changed || self.reference_playing()
    }
}

// ---- The result screen's pieces ----
//
// What the screen's side cards are drawn with, apart from the version shown and its export:
// the screen gives them what they show and do; the component gallery shows them.

/// A card beside the player (Download, Checks).
pub(crate) fn result_card() -> gpui::Div {
    div()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .rounded(px(12.))
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
}

/// What a download makes, in a line: its container, rate and size ("MP4 · 30 fps · 1×").
pub(crate) fn download_summary(codec: motioon_media::Codec, fps: u32, scale: f64) -> String {
    format!(
        "{} · {fps} fps · {}",
        codec.extension().to_uppercase(),
        motioon_media::scale_label(scale)
    )
}

/// A format to download: its tick (`on`), its ratio, its pixels at the size chosen
/// (`size`), and the layout check's notes on it. The card makes it a control that ticks it.
pub(crate) fn format_row(
    id: &str,
    width: u32,
    height: u32,
    size: (u32, u32),
    on: bool,
    layout_issues: usize,
) -> gpui::Stateful<gpui::Div> {
    // Every row by its ratio (a size of its own too, worked out from its pixels), its pixels
    // beside it; the length is the video's, the same for all, so not repeated.
    let label = motioon_model::ratio_label(width, height);
    let (fw, fh) = size;
    div()
        .id(gpui::SharedString::from(format!("dl-format-{id}")))
        .relative()
        .child(crate::debug_control::target(format!("dl-format:{id}")))
        .h(px(40.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(8.))
        .bg(theme::card())
        .child(
            div()
                .flex_none()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .when(on, |d| {
                    d.bg(theme::accent())
                        .child(theme::icon("check", 11.).text_color(theme::on_accent()))
                })
                .when(!on, |d| d.border_1().border_color(theme::control_border())),
        )
        .child(
            div()
                .flex_none()
                .w(px(56.))
                .whitespace_nowrap()
                .font_family(theme::MONO)
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(label.clone()),
        )
        // A size of its own is named by its pixels already.
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme::MONO)
                .text_size(px(11.))
                .text_color(theme::muted())
                .child(format!("{fw}×{fh}")),
        )
        .when(layout_issues > 0, |d| {
            d.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(11.))
                    .text_color(theme::warn())
                    .child(theme::icon("circle-alert", 11.).text_color(theme::warn()))
                    .child(crate::theme::count(layout_issues, "note")),
            )
        })
        .active(|s| s.bg(theme::pressed()))
}

/// A choice of the download options: its `label`, then its strip (`seg`).
pub(crate) fn option_row(label: &'static str, seg: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .flex_none()
                .w(px(72.))
                .text_size(px(11.5))
                .text_color(theme::muted())
                .child(label),
        )
        .child(seg)
}

/// The button that downloads the formats ticked.
pub(crate) fn download_button(label: String) -> gpui::Stateful<gpui::Div> {
    div()
        .id("result-download")
        .relative()
        .child(crate::debug_control::target("result-download"))
        .h(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .rounded(px(8.))
        .bg(theme::fg())
        .text_color(theme::bg())
        .text_size(px(12.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .hover(|s| s.opacity(0.9))
        .child(label)
}

/// The foot of the Download card by where the export is (`export`): its progress while it
/// runs, else the `button` with how the last one ended under it.
pub(crate) fn download_action(export: Option<&ExportState>, button: AnyElement) -> AnyElement {
    let busy = |text: String| {
        div()
            .relative()
            .child(crate::debug_control::target("result-export-running"))
            .h(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .bg(theme::card())
            .text_size(px(12.))
            .text_color(theme::muted())
            .child(text)
            .into_any_element()
    };
    match export {
        Some(ExportState::Running(done)) => busy(format!(
            "Exporting… {}",
            crate::presentation::percent(f64::from(*done))
        )),
        Some(ExportState::Cancelling) => busy("Canceling download…".into()),
        other => div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(button)
            .children(match other {
                Some(ExportState::Done(file)) => Some(
                    div()
                        .relative()
                        .child(crate::debug_control::target("result-export-saved"))
                        .text_size(px(11.5))
                        .text_color(theme::success())
                        .child(format!("Saved: {}", crate::home::short(file))),
                ),
                Some(ExportState::Failed(e)) => Some(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme::danger_text())
                        .child(format!("Not exported: {e} (try again)")),
                ),
                Some(ExportState::Cancelled) => Some(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child("Download canceled"),
                ),
                _ => None,
            })
            .into_any_element(),
    }
}

/// The Download card: what the download makes (`summary`), the `formats` to tick, the
/// `options` (size, rate, codec) and what the `codec` is for, the download running
/// (`current`, its settings) while `downloading`, and the card's foot (`action`).
pub(crate) fn download_card(
    downloading: bool,
    summary: String,
    formats: impl IntoElement,
    options: [(&'static str, gpui::Div); 3],
    codec: motioon_media::Codec,
    current: Option<String>,
    action: AnyElement,
) -> gpui::Div {
    result_card()
        .child(
            div()
                .relative()
                .when(downloading, |d| {
                    d.child(crate::debug_control::target("result-next-download"))
                })
                .flex()
                .items_center()
                .justify_between()
                .child(crate::home_ui::title(if downloading {
                    "Next download"
                } else {
                    "Download"
                }))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme::muted())
                        .child(summary),
                ),
        )
        .child(formats)
        .child(div().my(px(2.)).h(px(1.)).bg(theme::border()))
        .children(options.map(|(label, seg)| option_row(label, seg)))
        .child(
            div()
                .pl(px(82.))
                .mt(px(-4.))
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(theme::muted())
                .child(codec.note()),
        )
        .children(current.map(|details| {
            div()
                .mt(px(2.))
                .pt(px(10.))
                .border_t_1()
                .border_color(theme::border())
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(crate::home_ui::title("Current download"))
                .child(
                    div()
                        .relative()
                        .child(crate::debug_control::target("result-export-details"))
                        .child(crate::debug_control::target(format!(
                            "download-settings:{details}"
                        )))
                        .min_w_0()
                        .whitespace_normal()
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(theme::muted())
                        .child(details),
                )
        }))
        .child(action)
}

/// The Checks card's button that reviews the version's motion again (dimmed while it runs).
pub(crate) fn review_again_button(reviewing: bool) -> gpui_kit::component::button::Button {
    crate::home_ui::ghost_btn(
        "motion-review-again",
        if reviewing {
            "Reviewing…"
        } else {
            "Review again"
        },
    )
    .flex()
    .items_center()
    .gap(px(5.))
    .child(theme::icon("refresh-01", 13.).text_color(theme::accent_text()))
    .when(reviewing, |d| d.opacity(0.5))
}

/// Something to look at first in the Checks card: where (`place`), what, and the button that
/// asks the agent to deal with it (`action`).
pub(crate) fn check_row(
    i: usize,
    place: String,
    text: String,
    action: &'static str,
    on_press: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Div {
    div()
        .pl(px(8.))
        .pr(px(10.))
        .py(px(8.))
        .flex()
        .items_start()
        .gap(px(10.))
        .rounded(px(8.))
        .bg(theme::warn_bg())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(theme::muted())
                        .child(place),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(theme::fg())
                        .child(text),
                ),
        )
        .child(
            div()
                .id(gpui::SharedString::from(format!("check-{i}")))
                .relative()
                .child(crate::debug_control::target(format!("check:{i}")))
                .flex_none()
                .h(px(24.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .border_1()
                .border_color(theme::control_border())
                .text_size(px(11.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .hover(|s| s.bg(theme::hover()))
                .child(action)
                .on_click(on_press),
        )
}

/// The Checks card's motion review: its heading and how far the review got (`message`).
pub(crate) fn motion_heading(message: String) -> gpui::Div {
    div()
        .border_t_1()
        .border_color(theme::border())
        .pt(px(8.))
        .child(
            div()
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child("Motion review"),
        )
        .child(crate::home_ui::note(message))
}

/// What a finding of the motion review says.
#[derive(Clone, Debug)]
pub(crate) struct Finding {
    /// The format it is in ("9:16").
    pub format: String,
    /// When in the video.
    pub at: String,
    /// What it is, with its standing ("Candidate · text read for 0.4s").
    pub detail: String,
    /// The reading time measured, for a text read too fast.
    pub reading: Option<String>,
    /// Why it was decided as it was.
    pub decision: Option<String>,
}

/// A finding of the motion review (`finding`), with its `preview` and `fix` buttons.
pub(crate) fn finding_row(
    i: usize,
    finding: Finding,
    preview: AnyElement,
    fix: Option<AnyElement>,
) -> gpui::Div {
    let Finding {
        format,
        at,
        detail,
        reading,
        decision,
    } = finding;
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(px(11.5))
                        .text_color(theme::muted())
                        .child(format!("{format} · {at}")),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .gap(px(8.))
                        .child(preview)
                        .children(fix),
                ),
        )
        .child(
            div()
                .relative()
                .child(crate::debug_control::target(format!("motion-detail-{i}")))
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .text_size(px(12.))
                .line_height(px(17.))
                .child(detail),
        )
        .children(reading.map(crate::home_ui::note))
        .children(decision.map(crate::home_ui::note))
}

/// The session the shown video's edit is changed in, read again from its file: the
/// conversation's when it has the edit open, the one changed in before, or a new one.
fn edit_session(
    v: &Preview,
    conversation: Option<Arc<Mutex<Session>>>,
) -> Result<Arc<Mutex<Session>>, String> {
    let store = match conversation.or_else(|| v.editor_session.clone()) {
        Some(session) => session,
        None => Arc::new(Mutex::new(
            Session::open(&v.bundle).map_err(|e| e.to_string())?,
        )),
    };
    store
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .refresh()
        .map_err(|e| e.to_string())?;
    Ok(store)
}
