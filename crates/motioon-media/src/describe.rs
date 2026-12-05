//! What the app can see and hear in a media file, in words: filled in when a file joins a
//! workspace's shared media, so an agent finds "the dark logo" or "the interview" by asking
//! before anyone has described it. Everything here runs on this Mac (Vision, the beat
//! analysis, speech recognition when the person has already allowed it).

use std::path::Path;

use anyhow::{Result, anyhow};
use objc2_core_graphics::CGImage;
use objc2_foundation::NSArray;
use objc2_vision::{
    VNClassifyImageRequest, VNDetectFaceRectanglesRequest, VNRecognizeTextRequest, VNRequest,
    VNRequestTextRecognitionLevel,
};

use crate::decode::{MediaInfo, MediaKind};

/// A description and tags for a media file, from what the app found in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub description: String,
    pub tags: Vec<String>,
}

/// What the app found in a file, before it is put in words ([`Facts::words`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub kind: Option<MediaKind>,
    /// What Vision sees in the picture (a video's middle frame), most certain first.
    pub labels: Vec<String>,
    /// Text written in the picture.
    pub text: Vec<String>,
    pub faces: usize,
    /// A picture with see-through parts (a logo or a cut-out).
    pub transparent: bool,
    /// The opening words spoken, when there is speech and the person allowed recognizing it.
    pub speech: Option<String>,
    /// The tempo of a sound with a steady beat (music), in beats per minute.
    pub tempo: Option<f64>,
    /// A video with no sound.
    pub silent: bool,
    /// A sound with neither recognized speech nor a steady beat.
    pub no_beat: bool,
    /// A font's family, as the file names it.
    pub family: Option<String>,
    /// Vision did not finish looking at the picture in time (`LOOK_FOR`): what it shows and
    /// its text are not known, not absent.
    pub unread: bool,
}

/// How long Vision may look at a picture. Its text recognition can wait on itself forever
/// (seen with several requests at once): past this the look is given up and left running on
/// its own thread, so the caller goes on.
const LOOK_FOR: std::time::Duration = std::time::Duration::from_secs(20);

/// How many of Vision's labels go into the words, and how certain each must be.
const LABELS: usize = 5;
const LABEL_CONFIDENCE: f32 = 0.3;
/// Sounds longer than this are not listened to on import (their length is still known).
const LISTEN_UP_TO: f64 = 600.;
/// How much of a sound's opening is listened to for speech, and for a beat.
const SPEECH_OPENING: f64 = 30.;
const BEAT_OPENING: f64 = 60.;
/// How many of the opening words are kept.
const SPEECH_WORDS: usize = 24;

/// Looks at `path` and says what is in it. What cannot be read is left out rather than
/// failing: a file is shared whether or not the app understands it.
pub fn describe_media(path: &Path, info: &MediaInfo) -> Seen {
    see(path, info).words()
}

/// The facts behind [`describe_media`].
pub fn see(path: &Path, info: &MediaInfo) -> Facts {
    let mut facts = Facts {
        kind: Some(info.kind),
        ..Facts::default()
    };
    match info.kind {
        MediaKind::Image => {
            look_in_time(path, None, &mut facts);
            facts.transparent = crate::decode::decode_image(path, Some((256, 256)))
                .is_ok_and(|p| has_transparency(&p.rgba));
        }
        MediaKind::Video => {
            let middle = info.duration.unwrap_or(0.) / 2.;
            look_in_time(path, Some(middle), &mut facts);
            listen(path, info, &mut facts);
        }
        MediaKind::Audio => listen(path, info, &mut facts),
        MediaKind::Font => facts.family = crate::font_family(path),
    }
    facts
}

/// Whether enough of a picture is see-through to matter (more than a stray edge pixel).
fn has_transparency(rgba: &[u8]) -> bool {
    let pixels = rgba.len() / 4;
    let clear = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] < 250)
        .count();
    pixels > 0 && clear * 50 > pixels
}

/// Vision's labels, the text and the faces in one picture. A picture Vision can't read keeps
/// no labels, text or faces (the description goes on without them); why is logged.
/// Looks at the picture at `path` (a video's frame at `video_at`) on a thread of its own and
/// waits at most `LOOK_FOR`; past that `facts.unread` says so. No lock is held across it, so a
/// look that never ends holds up nothing but its own thread.
fn look_in_time(path: &Path, video_at: Option<f64>, facts: &mut Facts) {
    let key = (path.to_path_buf(), video_at.map(f64::to_bits));
    let path = path.to_path_buf();
    let seen = shared_look(key, LOOK_FOR, move || {
        let mut seen = Facts::default();
        match video_at {
            Some(t) => {
                if let Ok(image) = crate::decode::video_cgimage(&path, t, (640, 640)) {
                    look(&image, &mut seen);
                }
            }
            None => {
                if let Ok(image) = crate::decode::image_cgimage(&path) {
                    look(&image, &mut seen);
                }
            }
        }
        seen
    });
    match seen {
        Some(seen) => {
            facts.labels = seen.labels;
            facts.text = seen.text;
            facts.faces = seen.faces;
        }
        None => {
            eprintln!("motioon: Vision did not finish reading a picture in time; left it");
            facts.unread = true;
        }
    }
}

/// Which picture (and video moment) a look is of.
type LookKey = (std::path::PathBuf, Option<u64>);

/// A look under way: when it started, and what it saw once it is done.
type Look = std::sync::Arc<(
    std::time::Instant,
    std::sync::Mutex<Option<Facts>>,
    std::sync::Condvar,
)>;

/// Runs `work` on a thread of its own and waits for it at most `wait` from when it started.
/// A look of the same picture already under way is waited for instead of starting another:
/// a look Vision wedged on stays wedged, and a new thread for each describe of that picture
/// would pile up stuck threads. Past its time it is None at once, until it ends.
fn shared_look(
    key: LookKey,
    wait: std::time::Duration,
    work: impl FnOnce() -> Facts + Send + 'static,
) -> Option<Facts> {
    static UNDER_WAY: std::sync::Mutex<Option<std::collections::HashMap<LookKey, Look>>> =
        std::sync::Mutex::new(None);
    let under_way = || {
        UNDER_WAY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    let look = {
        let mut map = under_way();
        let map = map.get_or_insert_with(Default::default);
        match map.get(&key) {
            Some(look) => look.clone(),
            None => {
                let look: Look = std::sync::Arc::new((
                    std::time::Instant::now(),
                    std::sync::Mutex::new(None),
                    std::sync::Condvar::new(),
                ));
                let (mine, ended) = (look.clone(), key.clone());
                let spawned = std::thread::Builder::new()
                    .name("motioon-vision".into())
                    .spawn(move || {
                        let seen = work();
                        *mine
                            .1
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(seen);
                        mine.2.notify_all();
                        if let Some(map) = under_way().as_mut() {
                            map.remove(&ended);
                        }
                    });
                if spawned.is_err() {
                    return None;
                }
                map.insert(key, look.clone());
                look
            }
        }
    };
    let left = wait.saturating_sub(look.0.elapsed());
    let done = look
        .1
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (done, _) = look
        .2
        .wait_timeout_while(done, left, |d| d.is_none())
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    done.clone()
}

fn look(image: &CGImage, facts: &mut Facts) {
    let looked = (|| -> Result<()> {
        unsafe {
            let classify = VNClassifyImageRequest::new();
            let text = VNRecognizeTextRequest::new();
            text.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
            text.setAutomaticallyDetectsLanguage(true);
            let faces = VNDetectFaceRectanglesRequest::new();
            let requests: [&VNRequest; 3] = [&classify, &text, &faces];
            crate::vision::handler(image)
                .performRequests_error(&NSArray::from_slice(&requests))
                .map_err(|e| anyhow!("{}", e.localizedDescription()))?;
            if let Some(results) = classify.results() {
                let mut labels: Vec<(f32, String)> = results
                    .iter()
                    .filter(|o| o.confidence() >= LABEL_CONFIDENCE)
                    .map(|o| (o.confidence(), o.identifier().to_string().replace('_', " ")))
                    .collect();
                labels.sort_by(|a, b| b.0.total_cmp(&a.0));
                facts.labels = labels.into_iter().take(LABELS).map(|(_, l)| l).collect();
            }
            if let Some(results) = text.results() {
                facts.text = results
                    .iter()
                    .filter_map(|o| o.topCandidates(1).firstObject())
                    .filter(|t| t.confidence() >= 0.5)
                    .map(|t| t.string().to_string().trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect();
            }
            facts.faces = faces
                .results()
                .map(|r| r.iter().filter(|f| f.confidence() > 0.5).count())
                .unwrap_or(0);
        }
        Ok(())
    })();
    if let Err(e) = looked {
        eprintln!("motioon: Vision could not read the picture: {e:#}");
    }
}

/// The beat of a sound's opening and its first words. A video without a sound track is
/// `silent`. Speech is recognized only when the person has already allowed it: an import
/// never asks for the permission.
fn listen(path: &Path, info: &MediaInfo, facts: &mut Facts) {
    if info.duration.is_some_and(|d| d > LISTEN_UP_TO) {
        return;
    }
    let pcm = match crate::audio::decode_audio(path) {
        Ok(pcm) if pcm.frames() > 0 => pcm,
        _ => {
            facts.silent = info.kind == MediaKind::Video;
            return;
        }
    };
    let frames = |seconds: f64| {
        ((seconds * crate::audio::SAMPLE_RATE as f64) as usize * crate::audio::CHANNELS as usize)
            .min(pcm.samples.len())
    };
    let opening = crate::audio::Pcm {
        samples: pcm.samples[..frames(BEAT_OPENING)].to_vec(),
    };
    let beats = crate::beats::analyze_beats(&opening);
    if crate::speech::speech_allowed() {
        // A file of its own for each look (two imports may run at once), and one language
        // only (the first the person prefers): trying each would listen several times.
        let wav = tempfile::Builder::new()
            .prefix("motioon-describe-")
            .suffix(".wav")
            .tempfile();
        let locale = crate::speech::preferred_locales().into_iter().next();
        if let Ok(wav) = &wav
            && crate::captions::write_mono_wav(wav.path(), &pcm.samples[..frames(SPEECH_OPENING)])
                .is_ok()
            && let Ok(t) = crate::speech::transcribe(wav.path(), locale.as_deref(), &[])
            && t.words.len() >= 3
        {
            let words: Vec<&str> = t
                .words
                .iter()
                .take(SPEECH_WORDS)
                .map(|w| w.text.as_str())
                .collect();
            let more = if t.words.len() > SPEECH_WORDS {
                "…"
            } else {
                ""
            };
            facts.speech = Some(format!("{}{more}", words.join(" ")));
        }
    }
    if facts.speech.is_none() {
        if beats.is_rhythmic() && beats.tempo > 0. {
            facts.tempo = Some(beats.tempo);
        } else {
            facts.no_beat = true;
        }
    }
}

impl Facts {
    /// The facts as a description (sentences an agent reads in a list) and tags (single
    /// words it searches by).
    pub fn words(&self) -> Seen {
        let mut parts = Vec::new();
        let mut tags: Vec<String> = Vec::new();
        let mut tag = |t: &str| {
            let t = t.to_lowercase();
            if !t.is_empty() && !tags.contains(&t) {
                tags.push(t);
            }
        };
        if let Some(family) = &self.family {
            parts.push(format!("The {family} font."));
            tag("font");
            tag(family);
        }
        if self.unread {
            parts.push(
                "Vision could not read the picture in time: what it shows and any text in it are not known (describe it again to retry)."
                    .to_string(),
            );
        }
        if !self.labels.is_empty() {
            let at = if self.kind == Some(MediaKind::Video) {
                "At its middle: "
            } else {
                "Looks like: "
            };
            parts.push(format!("{at}{}.", self.labels.join(", ")));
            for l in &self.labels {
                tag(l);
            }
        }
        if !self.text.is_empty() {
            let mut text = self.text.join(" · ");
            if text.chars().count() > 80 {
                text = format!("{}…", text.chars().take(80).collect::<String>());
            }
            parts.push(format!("Text in it: \"{text}\"."));
            tag("text");
        }
        match self.faces {
            0 => {}
            1 => {
                parts.push("One face.".into());
                tag("face");
            }
            n => {
                parts.push(format!("{n} faces."));
                tag("faces");
            }
        }
        if self.transparent {
            parts.push("Transparent background.".into());
            tag("transparent");
        }
        if let Some(speech) = &self.speech {
            parts.push(format!("Speech, opening with: \"{speech}\"."));
            tag("speech");
        }
        if let Some(bpm) = self.tempo {
            parts.push(format!(
                "Music with a steady beat, about {} BPM.",
                bpm.round()
            ));
            tag("music");
        }
        if self.no_beat {
            parts.push("No steady beat: a voice, ambience or effects rather than music.".into());
        }
        if self.silent {
            parts.push("No sound.".into());
            tag("silent");
        }
        Seen {
            description: parts.join(" "),
            tags,
        }
    }
}

/// Shorthand for callers that only have a path: probes the file first.
pub fn describe_path(path: &Path) -> Result<Seen> {
    let info = crate::decode::probe(path)?;
    Ok(describe_media(path, &info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_that_hangs_is_waited_for_again_rather_than_started_twice() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};
        static RAN: AtomicUsize = AtomicUsize::new(0);
        let key: LookKey = ("/hanging-look-test.png".into(), None);
        let (release, held) = std::sync::mpsc::channel::<()>();
        let hangs = move || {
            RAN.fetch_add(1, Ordering::SeqCst);
            let _ = held.recv();
            Facts::default()
        };
        assert_eq!(
            shared_look(key.clone(), Duration::from_millis(50), hangs),
            None
        );
        // The same picture again while the first look still hangs: none started, and its
        // time is already spent, so the answer comes at once.
        let asked = Instant::now();
        let again = shared_look(key.clone(), Duration::from_millis(50), || {
            RAN.fetch_add(1, Ordering::SeqCst);
            Facts::default()
        });
        assert_eq!(again, None);
        assert!(asked.elapsed() < Duration::from_millis(40));
        assert_eq!(RAN.load(Ordering::SeqCst), 1);
        // Once it ends, a new look runs and is read.
        release.send(()).unwrap();
        let read = (0..100).find_map(|_| {
            std::thread::sleep(Duration::from_millis(10));
            shared_look(key.clone(), Duration::from_secs(5), || Facts {
                faces: 2,
                ..Facts::default()
            })
            .filter(|f| f.faces == 2)
        });
        assert!(read.is_some());
    }

    #[test]
    fn a_picture_vision_could_not_read_in_time_is_said_unknown_not_empty() {
        let facts = Facts {
            kind: Some(MediaKind::Image),
            unread: true,
            ..Facts::default()
        };
        let seen = facts.words();
        assert!(
            seen.description
                .contains("could not read the picture in time"),
            "{}",
            seen.description
        );
    }

    #[test]
    fn a_logo_reads_as_its_text_and_transparency() {
        let facts = Facts {
            kind: Some(MediaKind::Image),
            labels: vec!["logo".into(), "symbol".into()],
            text: vec!["ACME".into()],
            transparent: true,
            ..Facts::default()
        };
        let seen = facts.words();
        assert_eq!(
            seen.description,
            "Looks like: logo, symbol. Text in it: \"ACME\". Transparent background."
        );
        assert_eq!(seen.tags, ["logo", "symbol", "text", "transparent"]);
    }

    #[test]
    fn a_video_says_what_is_at_its_middle_and_what_is_said() {
        let facts = Facts {
            kind: Some(MediaKind::Video),
            labels: vec!["people".into()],
            faces: 2,
            speech: Some("hello and welcome".into()),
            ..Facts::default()
        };
        let seen = facts.words();
        assert_eq!(
            seen.description,
            "At its middle: people. 2 faces. Speech, opening with: \"hello and welcome\"."
        );
        assert_eq!(seen.tags, ["people", "faces", "speech"]);
    }

    #[test]
    fn music_gives_its_tempo_and_a_silent_video_says_so() {
        let music = Facts {
            kind: Some(MediaKind::Audio),
            tempo: Some(119.6),
            ..Facts::default()
        }
        .words();
        assert_eq!(
            music.description,
            "Music with a steady beat, about 120 BPM."
        );
        let silent = Facts {
            kind: Some(MediaKind::Video),
            silent: true,
            ..Facts::default()
        }
        .words();
        assert_eq!(silent.tags, ["silent"]);
    }

    #[test]
    fn a_stray_clear_pixel_is_not_a_transparent_picture() {
        let mut rgba = vec![255u8; 100 * 4];
        rgba[3] = 0;
        assert!(!has_transparency(&rgba));
        for p in rgba.as_chunks_mut::<4>().0.iter_mut().take(10) {
            p[3] = 0;
        }
        assert!(has_transparency(&rgba));
    }
}
