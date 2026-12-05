//! What the model answers about a video or audio clip: its source and how it plays (one view
//! of `VideoLayer` and `AudioLayer`, and of a composition's background video), which moment
//! of the source a picture shows, and what is heard. The engine, the mixer and the analyses
//! ask here instead of each working it out again.

use crate::background::BackgroundMedia;
use crate::document::{
    Asset, AssetId, AssetKind, AudioLayer, Composition, Compressor, Eq, Layer, LayerKind, Project,
    Reverb, VideoLayer,
};
use crate::easing::Easing;
use crate::property::Property;
use crate::speed::{SpeedMap, source_offset};
use crate::time::Time;

/// How deeply compositions can be nested in each other (precomps in precomps): deeper ones
/// are not drawn or heard (a cycle stops here too).
pub const MAX_PRECOMP_DEPTH: usize = 16;

/// How long a chain of parents can be (a cycle stops here).
pub const MAX_PARENT_DEPTH: usize = 64;

/// The speed a clip that has none plays at (a background video).
static NORMAL_SPEED: Property<f64> = Property::Static(1.0);

/// A video or audio layer's clip, the same for both kinds: the source and how it plays.
#[derive(Clone, Copy, Debug)]
pub struct MediaClip<'a> {
    pub asset: &'a AssetId,
    /// Point in the source shown or heard at the layer's start.
    pub trim_in: Time,
    pub looping: bool,
    pub speed: &'a Property<f64>,
    pub keep_pitch: bool,
    /// The pitch shifted by semitones, its speed kept.
    pub pitch: f64,
    /// The beats found in its sound, in seconds of the source.
    pub beats: &'a [f64],
    pub volume: &'a Property<f64>,
    pub fade_in: Time,
    pub fade_out: Time,
    pub fade_in_ease: Easing,
    pub fade_out_ease: Easing,
    pub eq: Option<Eq>,
    pub compressor: Option<Compressor>,
    pub reverb: Option<Reverb>,
}

impl Layer {
    /// The clip of a video or audio layer (`None` for other kinds).
    pub fn clip(&self) -> Option<MediaClip<'_>> {
        match &self.kind {
            LayerKind::Video(v) => Some(MediaClip {
                asset: &v.asset,
                trim_in: v.trim_in,
                looping: v.looping,
                speed: &v.speed,
                keep_pitch: v.keep_pitch,
                pitch: v.pitch,
                beats: &v.beats,
                volume: &v.volume,
                fade_in: v.fade_in,
                fade_out: v.fade_out,
                fade_in_ease: v.fade_in_ease,
                fade_out_ease: v.fade_out_ease,
                eq: v.eq,
                compressor: v.compressor,
                reverb: v.reverb,
            }),
            LayerKind::Audio(a) => Some(MediaClip {
                asset: &a.asset,
                trim_in: a.trim_in,
                looping: a.looping,
                speed: &a.speed,
                keep_pitch: a.keep_pitch,
                pitch: a.pitch,
                beats: &a.beats,
                volume: &a.volume,
                fade_in: a.fade_in,
                fade_out: a.fade_out,
                fade_in_ease: a.fade_in_ease,
                fade_out_ease: a.fade_out_ease,
                eq: a.eq,
                compressor: a.compressor,
                reverb: a.reverb,
            }),
            _ => None,
        }
    }

    /// Whether the layer is drawn: every kind but audio, which has no picture.
    pub fn is_drawn(&self) -> bool {
        !matches!(self.kind, LayerKind::Audio(_))
    }

    /// Whether the layer is heard in the mix: shown, and a clip whose asset has sound or a
    /// composition (precomp) in which something is heard.
    pub fn is_heard(&self, project: &Project) -> bool {
        self.heard_at(project, 0)
    }

    fn heard_at(&self, project: &Project, depth: usize) -> bool {
        if self.hidden {
            return false;
        }
        match &self.kind {
            LayerKind::Precomp(p) => project
                .composition(&p.comp)
                .is_some_and(|c| project.heard_at(c, depth + 1)),
            _ => self.clip().is_some_and(|c| c.has_sound(project)),
        }
    }
}

impl BackgroundMedia {
    /// The background as a clip: a video that loops for the whole composition at 1×, from
    /// `trim_in`, at `volume`.
    pub fn clip(&self) -> MediaClip<'_> {
        MediaClip {
            asset: &self.asset,
            trim_in: self.trim_in,
            looping: true,
            speed: &NORMAL_SPEED,
            keep_pitch: false,
            pitch: 0.0,
            beats: &[],
            volume: &self.volume,
            fade_in: Time::ZERO,
            fade_out: Time::ZERO,
            fade_in_ease: crate::document::fade_in_ease(),
            fade_out_ease: crate::document::fade_out_ease(),
            eq: None,
            compressor: None,
            reverb: None,
        }
    }

    /// Whether the background's sound is heard: its asset has sound and its volume is not
    /// held at 0 (the default, a muted background).
    pub fn is_heard(&self, project: &Project) -> bool {
        let on = match &self.volume {
            Property::Static(v) => *v > 0.0,
            _ => true,
        };
        on && self.clip().has_sound(project)
    }
}

impl MediaClip<'_> {
    /// Whether its asset is in the project and has sound.
    pub fn has_sound(&self, project: &Project) -> bool {
        project.asset(self.asset).is_some_and(Asset::has_sound)
    }

    /// Layer time → source time over the first `length` seconds of the layer.
    pub fn speed_map(&self, length: f64) -> SpeedMap {
        SpeedMap::new(self.speed, length)
    }

    /// Where in a picture source of `asset` the clip is at `src` seconds of it, counted on
    /// from the trim without end: wrapped to its length when looping, otherwise held on its
    /// last frame.
    pub fn picture_time(&self, src: f64, asset: &Asset) -> f64 {
        let duration = asset.duration.map_or(f64::MAX, |d| d.as_secs_f64());
        let fps = asset.fps.unwrap_or(30.0).max(1.0);
        let src = src.max(0.0);
        if self.looping && duration.is_finite() && duration > 0.0 {
            src % duration
        } else {
            src.min((duration - 1.0 / fps).max(0.0))
        }
    }

    /// The moment of the source (seconds) a picture shows at `local` (time from the layer's
    /// start): through the trim and the speed, wrapped or held ([`Self::picture_time`]), and
    /// rounded down to the asset's frame rate so the same frame is the same moment.
    pub fn frame_time(&self, local: Time, asset: &Asset) -> f64 {
        let fps = asset.fps.unwrap_or(30.0).max(1.0);
        let src = (self.trim_in + source_offset(self.speed, local)).as_secs_f64();
        let src = self.picture_time(src, asset);
        (src * fps + 1e-6).floor() / fps
    }

    /// The layer time (seconds) at which a source `source_len` seconds long runs out, through
    /// `map`: `None` when the clip loops or the source never runs out (its speed drops to 0).
    /// A sound goes silent there.
    pub fn source_end(&self, map: &SpeedMap, source_len: f64) -> Option<f64> {
        if self.looping {
            return None;
        }
        map.local((source_len - self.trim_in.as_secs_f64()).max(0.0))
    }

    /// The layer time (seconds) at which `src` seconds of the source are played, through
    /// `map` (`None` if never).
    pub fn local_time(&self, map: &SpeedMap, src: f64) -> Option<f64> {
        map.local(src - self.trim_in.as_secs_f64())
    }
}

impl Asset {
    /// Whether the asset makes sound: an audio file, or a video with an audio track.
    pub fn has_sound(&self) -> bool {
        match self.kind {
            AssetKind::Audio => true,
            AssetKind::Video => self.has_audio,
            AssetKind::Image | AssetKind::Font => false,
        }
    }
}

impl Project {
    /// Whether anything is heard in `comp`: its background's sound (when it is the top
    /// composition or keeps its background inside others) or a layer that is heard,
    /// precomps included.
    pub fn has_sound(&self, comp: &Composition) -> bool {
        self.heard_at(comp, 0)
    }

    fn heard_at(&self, comp: &Composition, depth: usize) -> bool {
        if depth > MAX_PRECOMP_DEPTH {
            return false;
        }
        let background = (depth == 0 || comp.draw_nested_background)
            && comp
                .background
                .media
                .as_ref()
                .is_some_and(|m| m.is_heard(self));
        background || comp.layers.iter().any(|l| l.heard_at(self, depth))
    }
}

impl VideoLayer {
    /// A video layer of `asset` with every other field as a document without it has it.
    pub fn new(asset: AssetId) -> Self {
        serde_json::from_value(serde_json::json!({ "asset": asset }))
            .expect("a video layer needs only its asset")
    }
}

impl AudioLayer {
    /// An audio layer of `asset` with every other field as a document without it has it.
    pub fn new(asset: AssetId) -> Self {
        serde_json::from_value(serde_json::json!({ "asset": asset }))
            .expect("an audio layer needs only its asset")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_asset(duration: f64, fps: f64) -> Asset {
        Asset {
            id: "v".into(),
            name: String::new(),
            path: "assets/v.mp4".into(),
            kind: AssetKind::Video,
            width: 16,
            height: 9,
            duration: Some(Time::from_secs_f64(duration)),
            fps: Some(fps),
            has_audio: false,
        }
    }

    #[test]
    fn a_new_clip_layer_has_the_defaults_of_a_document_without_its_fields() {
        let v = VideoLayer::new("clip".into());
        assert_eq!(
            (v.trim_in, v.looping, &v.speed, &v.volume),
            (
                Time::ZERO,
                false,
                &Property::Static(1.0),
                &Property::Static(1.0)
            )
        );
        assert_eq!(v.fade_in_ease, crate::document::fade_in_ease());
        let a = AudioLayer::new("music".into());
        assert_eq!(a.volume, Property::Static(1.0));
        assert_eq!(a.fade_out_ease, crate::document::fade_out_ease());
    }

    #[test]
    fn a_picture_holds_its_last_frame_unless_it_loops() {
        let asset = video_asset(2.0, 10.0);
        let mut layer = Layer::new("v", LayerKind::Video(VideoLayer::new("v".into())));
        let held = layer
            .clip()
            .unwrap()
            .frame_time(Time::from_secs_f64(5.0), &asset);
        assert!((held - 1.9).abs() < 1e-9, "{held}");
        let LayerKind::Video(v) = &mut layer.kind else {
            unreachable!()
        };
        v.looping = true;
        v.trim_in = Time::from_secs_f64(0.5);
        let looped = layer
            .clip()
            .unwrap()
            .frame_time(Time::from_secs_f64(2.0), &asset);
        assert!((looped - 0.5).abs() < 1e-9, "{looped}");
    }

    #[test]
    fn a_hidden_precomp_and_a_muted_background_are_not_heard() {
        let mut p: Project = serde_json::from_value(serde_json::json!({
            "schema_version": crate::SCHEMA_VERSION, "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "assets": [{"id": "song", "path": "assets/song.m4a", "kind": "audio"},
                {"id": "clip", "path": "assets/clip.mp4", "kind": "video", "has_audio": true}],
            "compositions": [
                {"id": "main", "duration": "2s",
                    "background": {"fill": "#000000", "media": {"asset": "clip"}},
                    "layers": [{"id": "inner", "kind": "precomp", "comp": "music"}]},
                {"id": "music", "duration": "2s",
                    "layers": [{"id": "song", "kind": "audio", "asset": "song"}]}
            ]
        }))
        .unwrap();
        assert!(p.has_sound(p.main_composition().unwrap()));
        p.compositions[0].layers[0].hidden = true;
        assert!(!p.has_sound(p.main_composition().unwrap()));
        p.compositions[0].background.media.as_mut().unwrap().volume = Property::Static(0.5);
        assert!(p.has_sound(p.main_composition().unwrap()));
    }

    #[test]
    fn a_sound_runs_out_with_its_source_unless_it_loops() {
        let mut audio = AudioLayer::new("a".into());
        audio.trim_in = Time::from_secs_f64(1.0);
        audio.speed = Property::Static(2.0);
        let layer = Layer::new("a", LayerKind::Audio(audio.clone()));
        let clip = layer.clip().unwrap();
        assert_eq!(clip.source_end(&clip.speed_map(10.0), 5.0), Some(2.0));
        audio.looping = true;
        let layer = Layer::new("a", LayerKind::Audio(audio));
        let clip = layer.clip().unwrap();
        assert_eq!(clip.source_end(&clip.speed_map(10.0), 5.0), None);
    }
}
