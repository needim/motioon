//! Speech recognition (Speech framework, on device): transcript with word timings.

use std::path::Path;
use std::sync::mpsc::channel;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use block2::RcBlock;
use objc2::AnyThread;
use objc2_foundation::{NSArray, NSError, NSLocale, NSOperationQueue, NSString, NSURL};
use objc2_speech::{
    SFSpeechRecognitionResult, SFSpeechRecognizer, SFSpeechRecognizerAuthorizationStatus,
    SFSpeechURLRecognitionRequest,
};

/// A word in the transcript (seconds, from the start of the source file).
#[derive(Clone, Debug, PartialEq)]
pub struct SpokenWord {
    pub text: String,
    pub start: f64,
    pub duration: f64,
    pub confidence: f32,
}

/// Whether speech recognition may run without asking: the person has already allowed it.
/// What runs on its own (describing a file on import) checks this rather than asking.
pub fn speech_allowed() -> bool {
    unsafe {
        SFSpeechRecognizer::authorizationStatus()
            == SFSpeechRecognizerAuthorizationStatus::Authorized
    }
}

/// Speech recognition permission (requests the system permission if needed).
pub fn speech_authorization() -> Result<()> {
    unsafe {
        let status = SFSpeechRecognizer::authorizationStatus();
        let status = if status == SFSpeechRecognizerAuthorizationStatus::NotDetermined {
            let (tx, rx) = channel();
            let block = RcBlock::new(move |s: SFSpeechRecognizerAuthorizationStatus| {
                let _ = tx.send(s);
            });
            SFSpeechRecognizer::requestAuthorization(&block);
            rx.recv_timeout(Duration::from_secs(120)).map_err(|_| {
                anyhow!("the speech recognition permission request was not answered")
            })?
        } else {
            status
        };
        match status {
            SFSpeechRecognizerAuthorizationStatus::Authorized => Ok(()),
            SFSpeechRecognizerAuthorizationStatus::Denied => bail!(
                "speech recognition permission denied (System Settings › Privacy & Security › Speech Recognition)"
            ),
            SFSpeechRecognizerAuthorizationStatus::Restricted => {
                bail!("speech recognition is restricted on this device")
            }
            _ => bail!("could not get speech recognition permission"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Transcript {
    /// Language used for recognition ("tr-TR").
    pub language: String,
    pub words: Vec<SpokenWord>,
}

/// Transcribes the speech in a file on device. `locale`: "tr-TR", "en-US"...
/// If absent, each of the user's preferred languages (at most 3) is tried in turn and the
/// result covering the speech most and most confidently is chosen. `hints`: hard-to-recognize proper names (brand, product).
/// Punctuation is appended to the end of the word.
/// Word times are checked against the sound: pieces of several words are split at the
/// pauses in them, and starts put in silence are moved to where the sound begins.
pub fn transcribe(path: &Path, locale: Option<&str>, hints: &[String]) -> Result<Transcript> {
    let mut transcript = recognize(path, locale, hints)?;
    if let Ok(pcm) = crate::audio::decode_audio(path) {
        transcript.words = fit_to_sound(std::mem::take(&mut transcript.words), &pcm.samples);
    }
    Ok(transcript)
}

/// Length of the level frames word times are checked against, in seconds.
const LEVEL_FRAME: f64 = 0.01;
/// A pause inside a piece of several words is at least this long (seconds).
const MIN_PAUSE: f64 = 0.15;

/// The level of a recording in frames of [`LEVEL_FRAME`], and where sound is.
struct Levels {
    db: Vec<f32>,
    /// Quiet is a level close to the recording's floor: below 12 dB above its 10th
    /// percentile, and at most 30 dB below its loudest frames.
    threshold: f32,
}

impl Levels {
    /// `None` when speech and silence cannot be told apart (too short, music or noise under
    /// it).
    fn of(stereo: &[f32]) -> Option<Self> {
        let len = (crate::audio::SAMPLE_RATE as f64 * LEVEL_FRAME) as usize * 2;
        let db: Vec<f32> = stereo
            .chunks(len)
            .map(|c| {
                let ms = c.iter().map(|s| s * s).sum::<f32>() / c.len().max(1) as f32;
                10.0 * ms.max(1e-12).log10()
            })
            .collect();
        if db.len() < 10 {
            return None;
        }
        let mut sorted = db.clone();
        sorted.sort_by(f32::total_cmp);
        let floor = sorted[sorted.len() / 10];
        let loud = sorted[sorted.len() * 98 / 100];
        (loud - floor >= 20.0).then_some(Self {
            db,
            threshold: (floor + 12.0).max(loud - 30.0),
        })
    }

    fn frame(&self, t: f64) -> usize {
        ((t / LEVEL_FRAME).floor().max(0.0) as usize).min(self.db.len() - 1)
    }

    /// Sound starts at frame `f` if it stays loud for three frames: a click or a breath in
    /// the silence is not a word.
    fn sounds(&self, f: usize) -> bool {
        f + 3 <= self.db.len() && self.db[f..f + 3].iter().all(|&d| d >= self.threshold)
    }

    /// The pauses between `from` and `to`: (start, end) in seconds, in order.
    fn pauses(&self, from: f64, to: f64) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        let mut quiet: Option<usize> = None;
        for f in self.frame(from)..=self.frame(to) {
            let loud = self.db[f] >= self.threshold;
            match (quiet, loud) {
                (None, false) => quiet = Some(f),
                (Some(q), true) => {
                    if (f - q) as f64 * LEVEL_FRAME >= MIN_PAUSE {
                        out.push((q as f64 * LEVEL_FRAME, f as f64 * LEVEL_FRAME));
                    }
                    quiet = None;
                }
                _ => {}
            }
        }
        out
    }
}

fn fit_to_sound(words: Vec<SpokenWord>, stereo: &[f32]) -> Vec<SpokenWord> {
    let Some(levels) = Levels::of(stereo) else {
        return words;
    };
    let mut words: Vec<SpokenWord> = words
        .into_iter()
        .flat_map(|w| split_at_pauses(w, &levels))
        .collect();
    place_around_pauses(&mut words, &levels);
    snap_to_onsets(&mut words, &levels);
    words
}

/// The recognizer sometimes gives several words as one piece ("basically machines") over a
/// pause between them; divided evenly, a word lands in the pause. Split at the longest
/// pauses inside the piece (one fewer than its words at most), and the words between two
/// pauses share that stretch by their length in characters.
fn split_at_pauses(piece: SpokenWord, levels: &Levels) -> Vec<SpokenWord> {
    let parts: Vec<&str> = piece.text.split_whitespace().collect();
    if parts.len() < 2 {
        return vec![piece];
    }
    let end = piece.start + piece.duration;
    // Pauses at the piece's very start or end are not between its words.
    let mut pauses: Vec<(f64, f64)> = levels
        .pauses(piece.start, end)
        .into_iter()
        .filter(|&(a, b)| a > piece.start + LEVEL_FRAME && b < end - LEVEL_FRAME)
        .collect();
    pauses.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
    pauses.truncate(parts.len() - 1);
    pauses.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Stretches of sound between the pauses.
    let mut stretches = Vec::with_capacity(pauses.len() + 1);
    let mut from = piece.start;
    for &(a, b) in &pauses {
        stretches.push((from, a));
        from = b;
    }
    stretches.push((from, end));
    // Words go to stretches in order, by how much of the sound each stretch is; each stretch
    // gets at least one.
    let chars: Vec<f64> = parts
        .iter()
        .map(|p| p.chars().count().max(1) as f64)
        .collect();
    let total_chars: f64 = chars.iter().sum();
    let total_sound: f64 = stretches.iter().map(|(a, b)| b - a).sum::<f64>().max(1e-9);
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); stretches.len()];
    let (mut done_chars, mut done_sound, mut s) = (0.0, 0.0, 0);
    for (i, c) in chars.iter().enumerate() {
        let left_words = parts.len() - i;
        let left_stretches = stretches.len() - s;
        // Move on when this stretch is filled and the next has words to spare.
        if !groups[s].is_empty()
            && s + 1 < stretches.len()
            && (left_words < left_stretches
                || (done_chars + c / 2.0) / total_chars
                    > (done_sound + stretches[s].1 - stretches[s].0) / total_sound)
        {
            done_sound += stretches[s].1 - stretches[s].0;
            s += 1;
        }
        groups[s].push(i);
        done_chars += c;
    }
    let mut out = Vec::with_capacity(parts.len());
    for (group, &(a, b)) in groups.iter().zip(&stretches) {
        let sum: f64 = group.iter().map(|&i| chars[i]).sum();
        let mut at = a;
        for &i in group {
            let d = (b - a) * chars[i] / sum.max(1.0);
            out.push(SpokenWord {
                text: parts[i].to_string(),
                start: at,
                duration: d,
                confidence: piece.confidence,
            });
            at += d;
        }
    }
    out
}

/// A pause inside a word this long or longer is not part of it.
const PAUSE_IN_WORD: f64 = 0.25;

/// How long a word of this text takes to say, roughly (seconds).
fn expected_length(text: &str) -> f64 {
    0.05 + 0.075 * text.chars().filter(|c| c.is_alphanumeric()).count().max(1) as f64
}

/// SpeechAnalyzer gives words that follow each other without a gap, so a pause between two
/// words is inside one of them ("basically" 8.76–8.94, "machines" 8.94–10.86 with the pause
/// at 9.55–10.45). Which side of the pause the word is on is decided by how long the words
/// around it would then be against how long they take to say: the word after the pause
/// (the one before it ends at the pause), or before it (the next one starts after it).
fn place_around_pauses(words: &mut [SpokenWord], levels: &Levels) {
    let touches = |a: &SpokenWord, b: &SpokenWord| (b.start - (a.start + a.duration)).abs() < 0.03;
    let cost = |w: &SpokenWord| (w.duration.max(0.01) / expected_length(&w.text)).ln().abs();
    for i in 0..words.len() {
        let (s, e) = (words[i].start, words[i].start + words[i].duration);
        let Some((a, b)) = levels
            .pauses(s, e)
            .into_iter()
            .filter(|&(a, b)| a > s + LEVEL_FRAME && b < e - LEVEL_FRAME && b - a >= PAUSE_IN_WORD)
            .max_by(|x, y| (x.1 - x.0).total_cmp(&(y.1 - y.0)))
        else {
            continue;
        };
        let prev = (i > 0 && touches(&words[i - 1], &words[i])).then(|| i - 1);
        let next = (i + 1 < words.len() && touches(&words[i], &words[i + 1])).then_some(i + 1);
        let around: Vec<usize> = prev.into_iter().chain([i]).chain(next).collect();
        let total = |ws: &[SpokenWord]| around.iter().map(|&k| cost(&ws[k])).sum::<f64>();
        // After the pause: the word before it ends where the pause starts.
        let mut after = words.to_vec();
        if let Some(p) = prev {
            after[p].duration = a - after[p].start;
        }
        after[i].start = b;
        after[i].duration = e - b;
        // Before it: the next word starts where the pause ends.
        let mut before = words.to_vec();
        before[i].duration = a - s;
        if let Some(n) = next {
            let end = before[n].start + before[n].duration;
            before[n].start = b;
            before[n].duration = end - b;
        }
        let chosen = if total(&after) <= total(&before) {
            after
        } else {
            before
        };
        for &k in &around {
            words[k] = chosen[k].clone();
        }
    }
}

/// The recognizer often gives a word a start in the silence before it (half a second early
/// is common after a pause), so the caption shows before the word is said and cutting the
/// pause leaves the word's start in the cut. A word whose start is quiet is moved to where
/// the sound starts after it, within a second and before the next word's start (its timing
/// is often short too: a word whose sound starts after its end is moved whole).
fn snap_to_onsets(words: &mut [SpokenWord], levels: &Levels) {
    let starts: Vec<f64> = words.iter().map(|w| w.start).collect();
    for (i, w) in words.iter_mut().enumerate() {
        let end = w.start + w.duration;
        let limit = starts
            .get(i + 1)
            .copied()
            .unwrap_or(f64::MAX)
            .min(w.start + 1.0);
        let first = levels.frame(w.start);
        // Sounding at its start, or just before it: the start is right.
        if (first.saturating_sub(2)..=first).any(|f| levels.sounds(f)) {
            continue;
        }
        let Some(onset) = (first..=levels.frame(limit)).find(|&f| levels.sounds(f)) else {
            continue;
        };
        let at = onset as f64 * LEVEL_FRAME;
        if at > w.start {
            // The end stays where it was if the sound starts before it.
            if at < end {
                w.duration = (end - at).max(0.05);
            }
            w.start = at;
        }
    }
}

fn recognize(path: &Path, locale: Option<&str>, hints: &[String]) -> Result<Transcript> {
    if let Some(locale) = locale {
        return transcribe_with(path, Some(locale), hints);
    }
    let candidates = preferred_locales();
    if candidates.len() <= 1 {
        return transcribe_with(path, candidates.first().map(String::as_str), hints);
    }
    // In sequence: the on-device recognizer may report "no speech" when running two jobs at once.
    let results: Vec<Result<Transcript>> = candidates
        .iter()
        .map(|l| transcribe_with(path, Some(l), hints))
        .collect();
    // A wrong language "hears" fewer words: weight the confidence by the duration covered by the words.
    let score = |t: &Transcript| {
        t.words
            .iter()
            .map(|w| w.confidence as f64 * w.duration)
            .sum::<f64>()
    };
    let mut best: Option<Transcript> = None;
    let mut last_err = None;
    for r in results {
        if let Ok(t) = &r
            && motioon_model::debug::Debug::Speech.on()
        {
            eprintln!(
                "{}: score {:.2}, {} words",
                t.language,
                score(t),
                t.words.len()
            );
        }
        match r {
            Ok(t) if best.as_ref().is_none_or(|b| score(&t) > score(b)) => best = Some(t),
            Ok(_) => {}
            Err(e) => {
                if motioon_model::debug::Debug::Speech.on() {
                    eprintln!("error: {e:#}");
                }
                last_err = Some(e)
            }
        }
    }
    best.ok_or_else(|| last_err.unwrap_or_else(|| anyhow!("speech could not be recognized")))
}

/// The languages speech recognition knows on this Mac: (identifier like "tr-TR", its name in
/// the user's language), sorted by name.
pub fn speech_languages() -> Vec<(String, String)> {
    // SAFETY: class methods without side effects; the returned objects are retained.
    let locales = unsafe { SFSpeechRecognizer::supportedLocales() };
    let current = NSLocale::currentLocale();
    let mut out: Vec<(String, String)> = locales
        .iter()
        .map(|l| {
            let id = l.localeIdentifier().to_string().replace('_', "-");
            let name = current
                .localizedStringForLocaleIdentifier(&NSString::from_str(&id))
                .to_string();
            (id, name)
        })
        .collect();
    out.sort_by_key(|a| a.1.to_lowercase());
    out
}

/// The user's preferred languages ("en-TR", "tr-TR" → distinct language codes, at most 3).
pub fn preferred_locales() -> Vec<String> {
    let langs = NSLocale::preferredLanguages();
    let mut out: Vec<String> = Vec::new();
    for l in langs.iter() {
        let l = l.to_string();
        let code = l.split(['-', '_']).next().unwrap_or("").to_string();
        if !out
            .iter()
            .any(|o| o.split(['-', '_']).next() == Some(code.as_str()))
        {
            out.push(l);
        }
        if out.len() == 3 {
            break;
        }
    }
    out
}

/// Transcribes all of a file: SpeechAnalyzer where it can do the language, SFSpeechRecognizer
/// otherwise.
fn transcribe_with(path: &Path, locale: Option<&str>, hints: &[String]) -> Result<Transcript> {
    match crate::speech_analyzer::transcribe(path, locale, hints) {
        Ok(Some(t)) => return Ok(t),
        Ok(None) => {}
        Err(e) => {
            if motioon_model::debug::Debug::Speech.on() {
                eprintln!("SpeechAnalyzer: {e:#}");
            }
        }
    }
    speech_authorization()?;
    transcribe_in(path, locale, hints)
}

/// SFSpeechRecognizer on device starts again after a pause or a change of speaker and gives as
/// its final result only what was said after the last such start, so the first speaker of a
/// dialogue would be lost. While the speech found starts later than the file, the part before
/// it is written out and transcribed on its own, and so on to the start.
fn transcribe_in(path: &Path, locale: Option<&str>, hints: &[String]) -> Result<Transcript> {
    let mut all = transcribe_once(path, locale, hints)?;
    let mut head_end = all.words.first().map_or(0.0, |w| w.start);
    if head_end < 0.6 {
        return Ok(all);
    }
    let pcm = crate::audio::decode_audio(path)?;
    let rate = crate::audio::SAMPLE_RATE as f64;
    let dir = tempfile::Builder::new()
        .prefix("motioon-speech-")
        .tempdir()?;
    let file = dir.path().join("head.wav");
    // At most as many times as could fit; each round covers at least a little more.
    for _ in 0..64 {
        let end = ((head_end * rate) as usize * 2).min(pcm.samples.len());
        crate::captions::write_mono_wav(&file, &pcm.samples[..end])?;
        let head = match transcribe_once(&file, Some(&all.language), hints) {
            Ok(t) => t,
            // The recognizer heard nothing more before it ("no speech detected"). Its other
            // errors cannot be told apart from that one without knowing their codes, so they
            // stop here too; a failure of ours (a timeout) is the transcription's.
            Err(e) if e.is::<RecognizerError>() => break,
            Err(e) => return Err(e),
        };
        let words: Vec<SpokenWord> = head
            .words
            .into_iter()
            .filter(|w| w.start < head_end)
            .collect();
        let Some(first) = words.first().map(|w| w.start) else {
            break;
        };
        all.words.splice(0..0, words);
        if first < 0.6 || first >= head_end {
            break;
        }
        head_end = first;
    }
    Ok(all)
}

/// An error the speech recognizer reported for a file (as opposed to one of setting it up or
/// waiting for it): among them, that it heard no speech.
#[derive(Debug)]
struct RecognizerError(String);

impl std::fmt::Display for RecognizerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "speech could not be recognized: {}", self.0)
    }
}

impl std::error::Error for RecognizerError {}

fn transcribe_once(path: &Path, locale: Option<&str>, hints: &[String]) -> Result<Transcript> {
    unsafe {
        let recognizer = match locale {
            Some(locale) => {
                let loc = NSLocale::initWithLocaleIdentifier(
                    NSLocale::alloc(),
                    &NSString::from_str(locale),
                );
                SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &loc)
            }
            None => SFSpeechRecognizer::init(SFSpeechRecognizer::alloc()),
        }
        .ok_or_else(|| {
            anyhow!(
                "no speech recognition for language '{}'",
                locale.unwrap_or("system")
            )
        })?;
        let language = recognizer
            .locale()
            .localeIdentifier()
            .to_string()
            .replace('_', "-");
        if !recognizer.supportsOnDeviceRecognition() {
            bail!(
                "no on-device speech recognition for '{language}' (download the language in System Settings › Keyboard › Dictation)"
            );
        }
        // Deliver results on a background queue instead of the main queue (the CLI has no main loop).
        recognizer.setQueue(&NSOperationQueue::new());

        let abs = std::path::absolute(path)?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(&abs.to_string_lossy()));
        let request = SFSpeechURLRecognitionRequest::initWithURL(
            SFSpeechURLRecognitionRequest::alloc(),
            &url,
        );
        request.setRequiresOnDeviceRecognition(true);
        request.setShouldReportPartialResults(false);
        request.setAddsPunctuation(true);
        if !hints.is_empty() {
            let hints: Vec<_> = hints.iter().map(|h| NSString::from_str(h)).collect();
            request.setContextualStrings(&NSArray::from_retained_slice(&hints));
        }

        let (tx, rx) = channel::<Result<Vec<SpokenWord>>>();
        let handler = RcBlock::new(
            move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
                if let Some(error) = error.as_ref() {
                    let _ = tx.send(Err(anyhow::Error::new(RecognizerError(
                        error.localizedDescription().to_string(),
                    ))));
                    return;
                }
                let Some(result) = result.as_ref() else {
                    return;
                };
                if !result.isFinal() {
                    return;
                }
                let _ = tx.send(Ok(words_of(result)));
            },
        );
        let task = recognizer.recognitionTaskWithRequest_resultHandler(&request, &handler);
        let out = rx
            .recv_timeout(Duration::from_secs(600))
            .map_err(|_| anyhow!("speech recognition timed out"));
        task.cancel();
        Ok(Transcript {
            language,
            words: out??,
        })
    }
}

unsafe fn words_of(result: &SFSpeechRecognitionResult) -> Vec<SpokenWord> {
    unsafe {
        let best = result.bestTranscription();
        let full: Vec<u16> = best.formattedString().to_string().encode_utf16().collect();
        let segments = best.segments();
        let n = segments.count();
        let mut words = Vec::with_capacity(n);
        for i in 0..n {
            let seg = segments.objectAtIndex(i);
            let r = seg.substringRange();
            // The part up to the next word: including punctuation.
            let end = if i + 1 < n {
                segments.objectAtIndex(i + 1).substringRange().location
            } else {
                full.len()
            };
            let a = r.location.min(full.len());
            let b = end.max(r.location + r.length).min(full.len());
            let text = String::from_utf16_lossy(&full[a..b]).trim().to_string();
            let text = if text.is_empty() {
                seg.substring().to_string()
            } else {
                text
            };
            words.push(SpokenWord {
                text,
                start: seg.timestamp(),
                duration: seg.duration(),
                confidence: seg.confidence(),
            });
        }
        words
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, start: f64, duration: f64) -> SpokenWord {
        SpokenWord {
            text: text.into(),
            start,
            duration,
            confidence: 1.0,
        }
    }

    /// Stereo 48 kHz: a faint hiss, with a tone over each `(from, to)` span.
    fn speech(spans: &[(f64, f64)], seconds: f64) -> Vec<f32> {
        let rate = crate::audio::SAMPLE_RATE as f64;
        (0..(seconds * rate) as usize)
            .flat_map(|i| {
                let t = i as f64 / rate;
                let on = spans.iter().any(|&(a, b)| t >= a && t < b);
                let hiss = ((i * 7919 % 101) as f32 / 101.0 - 0.5) * 0.002;
                let s = hiss
                    + if on {
                        (t * 220.0 * std::f64::consts::TAU).sin() as f32 * 0.3
                    } else {
                        0.0
                    };
                [s, s]
            })
            .collect()
    }

    #[test]
    fn a_word_given_a_start_in_silence_moves_to_where_it_is_said() {
        let audio = speech(&[(0.5, 1.0), (2.0, 2.6)], 3.0);
        // The second word said at 2.0, recognized at 1.45.
        let words = vec![word("one", 0.5, 0.5), word("two", 1.45, 1.1)];
        let words = fit_to_sound(words, &audio);
        assert!((words[0].start - 0.5).abs() < 0.02, "{}", words[0].start);
        assert!((words[1].start - 2.0).abs() < 0.02, "{}", words[1].start);
        assert!((words[1].start + words[1].duration - 2.55).abs() < 1e-9);
    }

    #[test]
    fn a_word_whose_sound_starts_after_its_given_end_moves_whole() {
        let audio = speech(&[(0.5, 1.0), (2.0, 2.6)], 3.0);
        let words = vec![word("one", 0.5, 0.5), word("two", 1.45, 0.3)];
        let words = fit_to_sound(words, &audio);
        assert!((words[1].start - 2.0).abs() < 0.02, "{}", words[1].start);
        assert_eq!(words[1].duration, 0.3);
    }

    #[test]
    fn a_piece_of_two_words_over_a_pause_is_split_at_the_pause() {
        let audio = speech(&[(0.5, 1.2), (2.0, 2.4)], 3.0);
        let words = vec![word("basically machines", 0.5, 1.9)];
        let words = fit_to_sound(words, &audio);
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["basically", "machines"]);
        assert!((words[0].start - 0.5).abs() < 0.02, "{}", words[0].start);
        assert!((words[1].start - 2.0).abs() < 0.02, "{}", words[1].start);
        assert!(words[0].start + words[0].duration <= 1.25);
    }

    #[test]
    fn a_word_spanning_a_pause_goes_to_the_side_its_neighbours_leave_room_for() {
        // As SpeechAnalyzer gives them: no gaps, the pause inside "machines".
        let audio = speech(&[(0.0, 1.4), (2.3, 3.0)], 3.5);
        let words = vec![
            word("it's", 0.0, 0.6),
            word("basically", 0.6, 0.2),
            word("machines", 0.8, 1.9),
            word("that", 2.7, 0.3),
        ];
        let words = fit_to_sound(words, &audio);
        assert!(
            (words[1].start + words[1].duration - 1.4).abs() < 0.02,
            "basically ends at the pause: {:?}",
            words[1]
        );
        assert!(
            (words[2].start - 2.3).abs() < 0.02,
            "machines after it: {:?}",
            words[2]
        );
        assert!((words[3].start - 2.7).abs() < 1e-9);
    }

    #[test]
    fn a_piece_said_without_a_pause_is_divided_by_its_letters() {
        let audio = speech(&[(0.5, 1.5)], 3.0);
        let words = vec![word("ab cdef", 0.5, 1.0)];
        let words = fit_to_sound(words, &audio);
        assert_eq!(words.len(), 2);
        assert!(
            (words[1].start - (0.5 + 1.0 / 3.0)).abs() < 1e-6,
            "{}",
            words[1].start
        );
    }

    #[test]
    fn a_word_with_no_sound_soon_after_it_stays() {
        let audio = speech(&[(0.5, 1.0), (2.8, 3.0)], 3.0);
        let words = vec![word("one", 0.5, 0.5), word("lost", 1.5, 0.4)];
        let words = fit_to_sound(words, &audio);
        assert_eq!(words[1].start, 1.5);
    }
}
