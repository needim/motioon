//! ElevenLabs, with the person's own API key: speech from text with the time of every word,
//! the voices of their account, and sound effects made from a description.
//!
//! The key is the ElevenLabs integration's (`integrations`: the app's, in the Keychain, the
//! same in every workspace). Requests go through the system `curl`, as the rest of the app's
//! network does (there is no HTTP stack in the app); the key goes to curl on its standard
//! input, never on its command line, where any process of the Mac could read it.
//!
//! What was made is kept in the app's support folder (`elevenlabs/`) under what was asked for:
//! the same script with the same voice and settings costs no credits a second time.
//!
//! A voice comes with its script's words and their times (`Spoken`), written next to the
//! audio file in the bundle (`<file>.words.json`). Captions made from such a file take the
//! words from there rather than from speech recognition: the script as written, timed exactly.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::integrations::{self, ELEVENLABS};

const API: &str = "https://api.elevenlabs.io";
/// The speech model when none is asked for: ElevenLabs' own default, the steadiest over a long
/// script, in 29 languages (Turkish among them).
pub const DEFAULT_MODEL: &str = "eleven_multilingual_v2";
/// The sound effects model.
const SOUND_MODEL: &str = "eleven_text_to_sound_v2";
/// What audio is asked for: the format every plan may have.
const AUDIO_FORMAT: &str = "mp3_44100_128";
/// Waits before the second and third try of a request ElevenLabs was too busy for.
const RETRY_WAITS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];
/// The shortest and longest sound effect ElevenLabs makes, in seconds.
pub const SOUND_SECONDS: (f64, f64) = (0.5, 30.0);
/// The range of the speed of speech ElevenLabs takes (1 is the voice's own).
pub const SPEED_RANGE: (f64, f64) = (0.7, 1.2);

/// The ElevenLabs integration's key.
pub fn api_key() -> Option<String> {
    integrations::key(&ELEVENLABS)
}

/// Whether the ElevenLabs integration is connected (kept between calls: windows ask on every
/// frame).
pub fn has_api_key() -> bool {
    integrations::connected(&ELEVENLABS)
}

/// Checks a key with ElevenLabs before it is kept. Refused only when ElevenLabs does not know
/// it: a key that may not list voices (one limited to speech) is a good key.
pub(crate) fn check_key(key: &str) -> Result<()> {
    let mut url = endpoint("/v2/voices")?;
    url.query_pairs_mut().append_pair("page_size", "1");
    match call(&Curl, key, &Request::get(url), &RETRY_WAITS) {
        Ok(_) => Ok(()),
        Err(e) if e.downcast_ref::<ApiError>().is_some_and(ApiError::bad_key) => {
            bail!("ElevenLabs does not know this key")
        }
        Err(e) if e.downcast_ref::<ApiError>().is_some() => Ok(()),
        Err(e) => Err(e),
    }
}

/// The key, or why there is none and where the person connects ElevenLabs.
fn key_or_refuse() -> Result<String> {
    api_key().with_context(|| {
        format!(
            "ElevenLabs is not connected: the person connects it in {}",
            integrations::WHERE
        )
    })
}

// ---------------------------------------------------------------------------------------
// Requests

/// A request to the API.
#[derive(Debug)]
pub(crate) struct Request {
    method: &'static str,
    url: url::Url,
    /// JSON, for a POST.
    body: Option<Vec<u8>>,
    /// At most this long.
    seconds: u32,
}

impl Request {
    fn get(url: url::Url) -> Self {
        Self {
            method: "GET",
            url,
            body: None,
            seconds: 30,
        }
    }

    fn post(url: url::Url, body: &Value, seconds: u32) -> Self {
        Self {
            method: "POST",
            url,
            body: Some(body.to_string().into_bytes()),
            seconds,
        }
    }
}

/// What the server answered.
#[derive(Debug)]
pub(crate) struct Response {
    status: u32,
    body: Vec<u8>,
}

/// How requests reach the server: curl, or a stand-in in tests.
pub(crate) trait Transport {
    fn send(&self, key: &str, request: &Request) -> Result<Response>;
}

/// The system's curl, told what to do on its standard input so the key is on no command line.
struct Curl;

impl Transport for Curl {
    fn send(&self, key: &str, request: &Request) -> Result<Response> {
        let dir = tempfile::Builder::new()
            .prefix("motioon-elevenlabs-")
            .tempdir()?;
        let answer = dir.path().join("answer");
        let mut config = String::new();
        let mut line = |name: &str, value: &str| {
            config.push_str(&format!("{name} = {}\n", quoted(value)));
        };
        line("url", request.url.as_str());
        line("request", request.method);
        line("header", &format!("xi-api-key: {key}"));
        line("user-agent", "motioon");
        line("output", &answer.to_string_lossy());
        line("write-out", "%{http_code}");
        line("max-time", &request.seconds.to_string());
        if let Some(body) = &request.body {
            let file = dir.path().join("request.json");
            std::fs::write(&file, body)?;
            line("header", "Content-Type: application/json");
            line("data-binary", &format!("@{}", file.to_string_lossy()));
        }
        config.push_str("silent\nshow-error\n");
        // `-q` first: no ~/.curlrc, which could turn checks off.
        let mut child = Command::new("curl")
            .args(["-q", "--config", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("curl could not be run")?;
        child
            .stdin
            .take()
            .context("curl has no input")?
            .write_all(config.as_bytes())?;
        let out = child.wait_with_output()?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
            bail!(
                "ElevenLabs could not be reached{}",
                if why.is_empty() {
                    String::new()
                } else {
                    format!(": {why}")
                }
            );
        }
        let status = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .context("curl gave no HTTP status")?;
        Ok(Response {
            status,
            body: std::fs::read(&answer).unwrap_or_default(),
        })
    }
}

/// A value of curl's config file, in double quotes with `\` and `"` escaped.
fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn endpoint(path: &str) -> Result<url::Url> {
    Ok(url::Url::parse(API)?.join(path)?)
}

/// What ElevenLabs refused, with its own reason.
#[derive(Debug)]
pub struct ApiError {
    pub status: u32,
    /// Its code for the reason ("invalid_api_key", "quota_exceeded", "voice_not_found"…).
    pub code: Option<String>,
    pub message: String,
}

impl ApiError {
    fn from_answer(status: u32, body: &[u8]) -> Self {
        let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let detail = &v["detail"];
        let code = detail["status"]
            .as_str()
            .or_else(|| detail["code"].as_str())
            .map(String::from);
        let message = detail["message"]
            .as_str()
            .map(String::from)
            .or_else(|| detail.as_str().map(String::from))
            .or_else(|| {
                // A list of what was wrong with the request, each with where.
                let items: Vec<String> = detail
                    .as_array()?
                    .iter()
                    .filter_map(|e| {
                        let msg = e["msg"].as_str()?;
                        let at: Vec<String> = e["loc"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|l| l != &"body")
                            .map(|l| l.as_str().map_or_else(|| l.to_string(), String::from))
                            .collect();
                        Some(if at.is_empty() {
                            msg.to_string()
                        } else {
                            format!("{}: {msg}", at.join("."))
                        })
                    })
                    .collect();
                Some(items.join("; "))
            })
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| {
                let text = String::from_utf8_lossy(body);
                let text = text.trim();
                if text.is_empty() {
                    "no reason given".to_string()
                } else {
                    text.chars().take(200).collect()
                }
            });
        Self {
            status,
            code,
            message,
        }
    }

    /// The key itself is wrong (not only short of a permission or of credits).
    pub fn bad_key(&self) -> bool {
        self.code.as_deref() == Some("invalid_api_key")
            || (self.status == 401 && self.code.is_none())
    }

    /// Worth asking again in a moment.
    fn busy(&self) -> bool {
        matches!(self.status, 429 | 500 | 502 | 503 | 504)
            && self.code.as_deref() != Some("quota_exceeded")
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.bad_key() {
            write!(
                f,
                "ElevenLabs refused the API key ({}): connect ElevenLabs again with a new key in {}",
                self.message,
                integrations::WHERE
            )
        } else {
            write!(f, "ElevenLabs answered {}: {}", self.status, self.message)
        }
    }
}

impl std::error::Error for ApiError {}

/// Sends `request`, asking again after each of `waits` while ElevenLabs is too busy.
pub(crate) fn call(
    transport: &dyn Transport,
    key: &str,
    request: &Request,
    waits: &[Duration],
) -> Result<Vec<u8>> {
    let mut waits = waits.iter();
    loop {
        let answer = transport.send(key, request)?;
        if (200..300).contains(&answer.status) {
            return Ok(answer.body);
        }
        let error = ApiError::from_answer(answer.status, &answer.body);
        match waits.next() {
            Some(wait) if error.busy() => std::thread::sleep(*wait),
            _ => return Err(error.into()),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Voices

/// A voice of the person's ElevenLabs account (their own and the ones ElevenLabs gives).
#[derive(Clone, Debug, PartialEq)]
pub struct ElevenVoice {
    pub id: String,
    /// As ElevenLabs names it, sometimes with a tagline ("Sarah - Mature, Reassuring").
    pub name: String,
    /// "premade" (ElevenLabs'), "cloned", "generated", "professional"…
    pub category: String,
    pub description: String,
    /// Gender, age, accent, use…
    pub labels: Vec<(String, String)>,
    /// The languages it is verified in ("en", "tr").
    pub languages: Vec<String>,
}

impl ElevenVoice {
    /// The name before the tagline.
    pub fn short_name(&self) -> &str {
        self.name.split(" - ").next().unwrap_or(&self.name).trim()
    }

    /// Whether it speaks `language` ("tr", "en_GB", "tr-TR"). A voice that lists no
    /// language is an English one.
    pub fn speaks(&self, language: &str) -> bool {
        let wanted = iso_language(language);
        if self.languages.is_empty() {
            return wanted == "en";
        }
        self.languages.iter().any(|l| iso_language(l) == wanted)
    }

    /// Made by the person (a clone, a designed voice), not one of ElevenLabs' own.
    pub fn is_own(&self) -> bool {
        self.category != "premade"
    }

    /// One line: the name, what kind and what it sounds like, its languages and its id.
    pub fn summary(&self) -> String {
        let labels: Vec<&str> = self
            .labels
            .iter()
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
            .collect();
        let mut out = format!("{} ({}", self.name, self.category);
        if !labels.is_empty() {
            out.push_str(&format!("; {}", labels.join(", ").replace('_', " ")));
        }
        out.push(')');
        if !self.languages.is_empty() {
            out.push_str(&format!(" · {}", self.languages.join(", ")));
        }
        out.push_str(&format!(" · id {}", self.id));
        out
    }

    fn from_json(v: &Value) -> Option<Self> {
        let mut languages: Vec<String> = Vec::new();
        for l in v["verified_languages"].as_array().into_iter().flatten() {
            if let Some(code) = l["language"].as_str() {
                let code = iso_language(code);
                if !code.is_empty() && !languages.contains(&code) {
                    languages.push(code);
                }
            }
        }
        let mut labels: Vec<(String, String)> = v["labels"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect();
        // What it sounds like first, in a steady order.
        let rank = |k: &str| {
            ["gender", "age", "accent", "descriptive", "use_case"]
                .iter()
                .position(|r| *r == k)
                .unwrap_or(9)
        };
        labels.sort_by_key(|(k, _)| rank(k));
        Some(Self {
            id: v["voice_id"].as_str()?.to_string(),
            name: v["name"].as_str().unwrap_or("Unnamed").trim().to_string(),
            category: v["category"].as_str().unwrap_or("premade").to_string(),
            description: v["description"].as_str().unwrap_or("").trim().to_string(),
            labels,
            languages,
        })
    }
}

/// The two-letter language of a code ("tr-TR", "en_GB", "TR" → "tr", "en", "tr").
pub fn iso_language(code: &str) -> String {
    code.trim()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_lowercase()
}

/// The voices of the account: the person's own first, then ElevenLabs' (kept for ten minutes,
/// as the key they were listed with). `search` narrows them by name, description and labels.
pub fn voices(search: Option<&str>) -> Result<Vec<ElevenVoice>> {
    type Kept = Option<(String, Instant, Vec<ElevenVoice>)>;
    static KEPT: Mutex<Kept> = Mutex::new(None);
    let key = key_or_refuse()?;
    let search = search.map(str::trim).filter(|s| !s.is_empty());
    if search.is_none()
        && let Ok(kept) = KEPT.lock()
        && let Some((k, at, list)) = kept.as_ref()
        && *k == key
        && at.elapsed() < Duration::from_secs(600)
    {
        return Ok(list.clone());
    }
    let list = list_voices(&Curl, &key, search)?;
    if search.is_none()
        && let Ok(mut kept) = KEPT.lock()
    {
        *kept = Some((key, Instant::now(), list.clone()));
    }
    Ok(list)
}

pub(crate) fn list_voices(
    transport: &dyn Transport,
    key: &str,
    search: Option<&str>,
) -> Result<Vec<ElevenVoice>> {
    let mut out: Vec<ElevenVoice> = Vec::new();
    let mut token: Option<String> = None;
    // At most 500 voices: more is a library, not a choice.
    for _ in 0..5 {
        let mut url = endpoint("/v2/voices")?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("page_size", "100");
            if let Some(s) = search {
                q.append_pair("search", s);
            }
            if let Some(t) = &token {
                q.append_pair("next_page_token", t);
            }
        }
        let body = call(transport, key, &Request::get(url), &RETRY_WAITS)?;
        let v: Value = serde_json::from_slice(&body)
            .context("ElevenLabs' list of voices could not be read")?;
        out.extend(
            v["voices"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(ElevenVoice::from_json),
        );
        token = v["next_page_token"].as_str().map(String::from);
        if v["has_more"] != json!(true) || token.is_none() {
            break;
        }
    }
    // The person's own voices first: a clone is often the brand's voice.
    out.sort_by_key(|v| !v.is_own());
    Ok(out)
}

/// The voice `wanted` names: by id, by its whole name, or by its name before the tagline;
/// case does not matter.
pub fn find_voice<'a>(voices: &'a [ElevenVoice], wanted: &str) -> Option<&'a ElevenVoice> {
    let wanted = wanted.trim();
    let lower = wanted.to_lowercase();
    voices
        .iter()
        .find(|v| v.id == wanted)
        .or_else(|| voices.iter().find(|v| v.name.to_lowercase() == lower))
        .or_else(|| {
            voices
                .iter()
                .find(|v| v.short_name().to_lowercase() == lower)
        })
}

/// The voice to use when none is named: the person's own that speaks the language, else one
/// of ElevenLabs' that does, else the first.
pub fn voice_for<'a>(voices: &'a [ElevenVoice], language: Option<&str>) -> Option<&'a ElevenVoice> {
    let speaks = |v: &&ElevenVoice| language.is_none_or(|l| v.speaks(l));
    voices
        .iter()
        .filter(speaks)
        .find(|v| v.is_own())
        .or_else(|| voices.iter().find(speaks))
        .or_else(|| voices.first())
}

// ---------------------------------------------------------------------------------------
// Speech

/// What to say and how.
#[derive(Clone, Debug, Default)]
pub struct SpeechRequest {
    pub text: String,
    pub voice_id: String,
    /// The voice's name, kept with the words.
    pub voice_name: String,
    /// A speech model ("eleven_multilingual_v2", "eleven_v3", "eleven_flash_v2_5"…);
    /// [`DEFAULT_MODEL`] if none.
    pub model: Option<String>,
    /// The language spoken ("tr", "en"): kept with the words, and told to the models that
    /// take it.
    pub language: Option<String>,
    /// 0.7..1.2, 1 being the voice's own pace.
    pub speed: Option<f64>,
}

impl SpeechRequest {
    pub fn model(&self) -> &str {
        self.model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .unwrap_or(DEFAULT_MODEL)
    }

    fn body(&self) -> Value {
        let mut body = json!({
            "text": self.text,
            "model_id": self.model(),
        });
        // Multilingual v2 finds the language itself and refuses to be told it.
        if let Some(language) = &self.language
            && !self.model().starts_with("eleven_multilingual")
        {
            body["language_code"] = json!(iso_language(language));
        }
        if let Some(speed) = self.speed {
            body["voice_settings"] = json!({ "speed": speed.clamp(SPEED_RANGE.0, SPEED_RANGE.1) });
        }
        body
    }
}

/// A word of a script, as it was said: seconds from the start of the audio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub duration: f64,
}

/// A script spoken: who said it and when each word was said (`<file>.words.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spoken {
    /// "elevenlabs".
    pub engine: String,
    pub voice: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub text: String,
    pub words: Vec<Word>,
}

/// Speaks the request into `out` (MP3) and returns its words with their times.
pub fn speak(request: &SpeechRequest, out: &Path) -> Result<Spoken> {
    let key = key_or_refuse()?;
    speak_with(&Curl, &key, request, out, cache_dir().as_deref())
}

pub(crate) fn speak_with(
    transport: &dyn Transport,
    key: &str,
    request: &SpeechRequest,
    out: &Path,
    cache: Option<&Path>,
) -> Result<Spoken> {
    if request.text.trim().is_empty() {
        bail!("there is no text to speak");
    }
    if request.voice_id.trim().is_empty() {
        bail!("no voice was chosen");
    }
    let body = request.body();
    let kept = cache.map(|dir| {
        let name = kept_name(&["speech", &request.voice_id, AUDIO_FORMAT, &body.to_string()]);
        (
            dir.join(format!("{name}.mp3")),
            dir.join(format!("{name}.json")),
        )
    });
    if let Some((audio, words)) = &kept
        && let Some(spoken) = read_spoken(words)
        && std::fs::copy(audio, out).is_ok()
    {
        return Ok(Spoken {
            voice: request.voice_name.clone(),
            ..spoken
        });
    }
    let mut url = endpoint("/v1/text-to-speech/")?;
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("bad API address"))?
        .pop_if_empty()
        .push(request.voice_id.trim())
        .push("with-timestamps");
    url.query_pairs_mut()
        .append_pair("output_format", AUDIO_FORMAT);
    // A long script takes a while: up to five minutes.
    let answer = call(
        transport,
        key,
        &Request::post(url, &body, 300),
        &RETRY_WAITS,
    )?;
    let v: Value = serde_json::from_slice(&answer)
        .context("ElevenLabs' answer could not be read (not the speech with its timings)")?;
    let audio = base64::engine::general_purpose::STANDARD
        .decode(v["audio_base64"].as_str().unwrap_or_default())
        .context("ElevenLabs' audio could not be read")?;
    if audio.is_empty() {
        bail!("ElevenLabs sent no audio");
    }
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).context("no folder for the voiceover")?;
    }
    std::fs::write(out, &audio).context("the voiceover could not be written")?;
    let alignment = if v["alignment"].is_object() {
        &v["alignment"]
    } else {
        &v["normalized_alignment"]
    };
    let strings = |name: &str| -> Vec<String> {
        alignment[name]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| c.as_str().unwrap_or_default().to_string())
            .collect()
    };
    let numbers = |name: &str| -> Vec<f64> {
        alignment[name]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| t.as_f64().unwrap_or_default())
            .collect()
    };
    let spoken = Spoken {
        engine: "elevenlabs".into(),
        voice: request.voice_name.clone(),
        model: request.model().to_string(),
        language: request.language.as_deref().map(iso_language),
        text: request.text.clone(),
        words: words_of(
            &strings("characters"),
            &numbers("character_start_times_seconds"),
            &numbers("character_end_times_seconds"),
        ),
    };
    if let Some((audio_file, words_file)) = &kept {
        // Keeping it is a saving, not a need: a failure is passed over.
        let _ = std::fs::create_dir_all(audio_file.parent().unwrap_or(Path::new(".")))
            .and_then(|_| std::fs::write(audio_file, &audio))
            .and_then(|_| write_json(words_file, &spoken));
    }
    Ok(spoken)
}

/// The words of a script from the time of each of its characters: what is between spaces is
/// a word, from the start of its first character to the end of its last. Punctuation stays
/// on its word ("morning."), as speech recognition gives it. Audio tags ("[whispers]") are
/// performance, not words, and are left out.
pub(crate) fn words_of(chars: &[String], starts: &[f64], ends: &[f64]) -> Vec<Word> {
    let mut words = Vec::new();
    let mut current: Option<(String, f64, f64)> = None;
    let mut in_tag = false;
    let mut close = |current: &mut Option<(String, f64, f64)>| {
        if let Some((text, start, end)) = current.take() {
            words.push(Word {
                text,
                start,
                duration: (end - start).max(0.01),
            });
        }
    };
    let n = chars.len().min(starts.len()).min(ends.len());
    for i in 0..n {
        let c = chars[i].as_str();
        if c == "[" {
            in_tag = true;
            close(&mut current);
            continue;
        }
        if in_tag {
            in_tag = c != "]";
            continue;
        }
        if c.chars().all(char::is_whitespace) {
            close(&mut current);
            continue;
        }
        match &mut current {
            Some((text, _, end)) => {
                text.push_str(c);
                *end = end.max(ends[i]);
            }
            None => current = Some((c.to_string(), starts[i], ends[i].max(starts[i]))),
        }
    }
    close(&mut current);
    words
}

/// The file next to an audio file that holds its script's words.
pub fn words_file(audio: &Path) -> PathBuf {
    let mut name = audio.as_os_str().to_owned();
    name.push(".words.json");
    PathBuf::from(name)
}

/// The script spoken in an audio file, with its words' times, when it was made here.
pub fn spoken_words(audio: &Path) -> Option<Spoken> {
    read_spoken(&words_file(audio))
}

/// Writes the script of an audio file next to it.
pub fn write_spoken_words(audio: &Path, spoken: &Spoken) -> Result<()> {
    write_json(&words_file(audio), spoken).context("the voice's word timings could not be written")
}

fn read_spoken(file: &Path) -> Option<Spoken> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

fn write_json(file: &Path, value: &impl Serialize) -> std::io::Result<()> {
    let text = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    std::fs::write(file, text)
}

// ---------------------------------------------------------------------------------------
// Sound effects

/// A sound effect to make.
#[derive(Clone, Debug, Default)]
pub struct SoundRequest {
    /// What it sounds like ("a heavy wooden door creaks open").
    pub description: String,
    /// Seconds ([`SOUND_SECONDS`]); ElevenLabs chooses when `None`.
    pub duration: Option<f64>,
    /// Made to loop without a seam.
    pub looping: bool,
    /// 0..1: how closely it follows the description (0.3 if `None`).
    pub influence: Option<f64>,
}

impl SoundRequest {
    /// What is wrong with the request, before any credits are spent.
    pub fn check(&self) -> Result<()> {
        if self.description.trim().is_empty() {
            bail!("there is no description of the sound");
        }
        if let Some(d) = self.duration
            && !(SOUND_SECONDS.0..=SOUND_SECONDS.1).contains(&d)
        {
            bail!(
                "duration {d} s is not between {} and {} s",
                SOUND_SECONDS.0,
                SOUND_SECONDS.1
            );
        }
        if let Some(i) = self.influence
            && !(0.0..=1.0).contains(&i)
        {
            bail!("influence {i} is not between 0 and 1");
        }
        Ok(())
    }

    fn body(&self) -> Value {
        let mut body = json!({
            "text": self.description.trim(),
            "model_id": SOUND_MODEL,
        });
        if let Some(d) = self.duration {
            body["duration_seconds"] = json!(d);
        }
        if let Some(i) = self.influence {
            body["prompt_influence"] = json!(i);
        }
        if self.looping {
            body["loop"] = json!(true);
        }
        body
    }
}

/// Makes the sound into `out` (MP3).
pub fn sound_effect(request: &SoundRequest, out: &Path) -> Result<()> {
    let key = key_or_refuse()?;
    sound_with(&Curl, &key, request, out, cache_dir().as_deref())
}

pub(crate) fn sound_with(
    transport: &dyn Transport,
    key: &str,
    request: &SoundRequest,
    out: &Path,
    cache: Option<&Path>,
) -> Result<()> {
    request.check()?;
    let body = request.body();
    let kept = cache.map(|dir| {
        dir.join(format!(
            "{}.mp3",
            kept_name(&["sound", AUDIO_FORMAT, &body.to_string()])
        ))
    });
    if let Some(file) = &kept
        && std::fs::copy(file, out).is_ok()
    {
        return Ok(());
    }
    let mut url = endpoint("/v1/sound-generation")?;
    url.query_pairs_mut()
        .append_pair("output_format", AUDIO_FORMAT);
    let audio = call(
        transport,
        key,
        &Request::post(url, &body, 120),
        &RETRY_WAITS,
    )?;
    if audio.is_empty() || audio.first() == Some(&b'{') {
        bail!("ElevenLabs sent no sound");
    }
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).context("no folder for the sound")?;
    }
    std::fs::write(out, &audio).context("the sound could not be written")?;
    if let Some(file) = &kept {
        let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))
            .and_then(|_| std::fs::write(file, &audio));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Kept results

fn cache_dir() -> Option<PathBuf> {
    motioon_model::bundle::app_support_dir().map(|d| d.join("elevenlabs"))
}

/// A file name for what was asked. The hash may change with a new Rust, which only costs a
/// request made again.
fn kept_name(parts: &[&str]) -> String {
    let mut h = DefaultHasher::new();
    parts.hash(&mut h);
    format!("{:016x}", h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Answers in turn, and remembers what was asked.
    struct Canned {
        answers: RefCell<Vec<Response>>,
        asked: RefCell<Vec<(String, Option<Value>)>>,
    }

    impl Canned {
        fn new(answers: Vec<(u32, Vec<u8>)>) -> Self {
            Self {
                answers: RefCell::new(
                    answers
                        .into_iter()
                        .rev()
                        .map(|(status, body)| Response { status, body })
                        .collect(),
                ),
                asked: RefCell::new(Vec::new()),
            }
        }
    }

    impl Transport for Canned {
        fn send(&self, key: &str, request: &Request) -> Result<Response> {
            assert_eq!(key, "sk_test");
            self.asked.borrow_mut().push((
                request.url.to_string(),
                request
                    .body
                    .as_ref()
                    .map(|b| serde_json::from_slice(b).unwrap()),
            ));
            self.answers.borrow_mut().pop().context("no more answers")
        }
    }

    fn timed(text: &str, per_char: f64) -> Value {
        let chars: Vec<String> = text.chars().map(String::from).collect();
        let starts: Vec<f64> = (0..chars.len()).map(|i| i as f64 * per_char).collect();
        let ends: Vec<f64> = starts.iter().map(|s| s + per_char).collect();
        json!({
            "characters": chars,
            "character_start_times_seconds": starts,
            "character_end_times_seconds": ends,
        })
    }

    #[test]
    fn a_script_s_characters_become_its_words_with_their_punctuation() {
        let a = timed("Fresh bread,  every morning.", 0.1);
        let chars: Vec<String> = serde_json::from_value(a["characters"].clone()).unwrap();
        let starts: Vec<f64> =
            serde_json::from_value(a["character_start_times_seconds"].clone()).unwrap();
        let ends: Vec<f64> =
            serde_json::from_value(a["character_end_times_seconds"].clone()).unwrap();
        let words = words_of(&chars, &starts, &ends);
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["Fresh", "bread,", "every", "morning."]);
        assert!((words[1].start - 0.6).abs() < 1e-9, "{:?}", words[1]);
        assert!((words[1].duration - 0.6).abs() < 1e-9, "{:?}", words[1]);
        assert!((words[2].start - 1.4).abs() < 1e-9, "{:?}", words[2]);
    }

    #[test]
    fn an_audio_tag_is_no_word_of_the_captions() {
        let a = timed("[whispers softly] Hello there", 0.05);
        let get = |k: &str| a[k].clone();
        let words = words_of(
            &serde_json::from_value::<Vec<String>>(get("characters")).unwrap(),
            &serde_json::from_value::<Vec<f64>>(get("character_start_times_seconds")).unwrap(),
            &serde_json::from_value::<Vec<f64>>(get("character_end_times_seconds")).unwrap(),
        );
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["Hello", "there"]);
    }

    #[test]
    fn speech_is_asked_for_once_and_then_taken_from_what_was_kept() {
        let dir = tempfile::tempdir().unwrap();
        let audio = b"ID3 not really an mp3".to_vec();
        let answer = json!({
            "audio_base64": base64::engine::general_purpose::STANDARD.encode(&audio),
            "alignment": timed("Taze ekmek.", 0.1),
        });
        let canned = Canned::new(vec![(200, answer.to_string().into_bytes())]);
        let request = SpeechRequest {
            text: "Taze ekmek.".into(),
            voice_id: "abc 123".into(),
            voice_name: "Yelda".into(),
            model: Some("eleven_v3".into()),
            language: Some("tr-TR".into()),
            speed: Some(2.0),
        };
        let out = dir.path().join("a/voice.mp3");
        let cache = dir.path().join("kept");
        let spoken = speak_with(&canned, "sk_test", &request, &out, Some(&cache)).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), audio);
        assert_eq!(spoken.language.as_deref(), Some("tr"));
        assert_eq!(spoken.words.len(), 2);
        assert_eq!(spoken.words[1].text, "ekmek.");
        {
            let asked = canned.asked.borrow();
            let (url, body) = &asked[0];
            assert!(
                url.ends_with(
                    "/v1/text-to-speech/abc%20123/with-timestamps?output_format=mp3_44100_128"
                ),
                "{url}"
            );
            let body = body.as_ref().unwrap();
            assert_eq!(body["model_id"], "eleven_v3");
            assert_eq!(body["language_code"], "tr");
            // Kept inside what ElevenLabs takes.
            assert_eq!(body["voice_settings"]["speed"], 1.2);
        }
        // The same again: no request (none is left to answer), the same words.
        let again = dir.path().join("b.mp3");
        let kept = speak_with(&canned, "sk_test", &request, &again, Some(&cache)).unwrap();
        assert_eq!(kept, spoken);
        assert_eq!(std::fs::read(&again).unwrap(), audio);
    }

    #[test]
    fn multilingual_v2_is_not_told_the_language() {
        let request = SpeechRequest {
            text: "Hi".into(),
            voice_id: "v".into(),
            language: Some("en".into()),
            ..Default::default()
        };
        let body = request.body();
        assert_eq!(body["model_id"], DEFAULT_MODEL);
        assert!(body.get("language_code").is_none(), "{body}");
        assert!(body.get("voice_settings").is_none(), "{body}");
    }

    #[test]
    fn a_busy_server_is_asked_again_and_a_refusal_says_elevenlabs_reason() {
        let busy = br#"{"detail":{"status":"too_many_concurrent_requests","message":"Too many"}}"#;
        let canned = Canned::new(vec![(429, busy.to_vec()), (200, b"ok".to_vec())]);
        let url = endpoint("/v2/voices").unwrap();
        let body = call(
            &canned,
            "sk_test",
            &Request::get(url.clone()),
            &[Duration::ZERO],
        )
        .unwrap();
        assert_eq!(body, b"ok");

        let quota = br#"{"detail":{"status":"quota_exceeded","message":"This request exceeds your quota of 10000."}}"#;
        let canned = Canned::new(vec![(401, quota.to_vec())]);
        let e = call(
            &canned,
            "sk_test",
            &Request::get(url.clone()),
            &[Duration::ZERO],
        )
        .unwrap_err();
        let api = e.downcast_ref::<ApiError>().unwrap();
        assert!(!api.bad_key());
        assert!(e.to_string().contains("exceeds your quota"), "{e}");

        let bad = br#"{"detail":{"status":"invalid_api_key","message":"Invalid API key"}}"#;
        let canned = Canned::new(vec![(401, bad.to_vec())]);
        let e = call(&canned, "sk_test", &Request::get(url.clone()), &[]).unwrap_err();
        assert!(e.downcast_ref::<ApiError>().unwrap().bad_key());
        assert!(e.to_string().contains("with a new key"), "{e}");

        let invalid = br#"{"detail":[{"loc":["body","duration_seconds"],"msg":"must be at most 30","type":"value_error"}]}"#;
        let canned = Canned::new(vec![(422, invalid.to_vec())]);
        let e = call(&canned, "sk_test", &Request::get(url), &[]).unwrap_err();
        assert_eq!(
            e.to_string(),
            "ElevenLabs answered 422: duration_seconds: must be at most 30"
        );
    }

    #[test]
    fn voices_are_found_by_id_name_or_the_name_before_the_tagline() {
        let page = json!({
            "voices": [
                {"voice_id": "p1", "name": "Sarah - Mature, Reassuring", "category": "premade",
                 "labels": {"gender": "female", "accent": "american"},
                 "verified_languages": [{"language": "en"}, {"language": "tr"}]},
                {"voice_id": "p2", "name": "George", "category": "premade", "labels": {}},
                {"voice_id": "c1", "name": "Nedim (brand)", "category": "cloned",
                 "verified_languages": [{"language": "tr"}]},
            ],
            "has_more": false,
        });
        let canned = Canned::new(vec![(200, page.to_string().into_bytes())]);
        let list = list_voices(&canned, "sk_test", Some("a")).unwrap();
        assert!(canned.asked.borrow()[0].0.contains("search=a"));
        assert_eq!(list[0].id, "c1", "the person's own voice first");
        assert_eq!(find_voice(&list, "sarah").unwrap().id, "p1");
        assert_eq!(find_voice(&list, "p2").unwrap().name, "George");
        assert!(find_voice(&list, "Rachel").is_none());
        assert_eq!(voice_for(&list, Some("tr-TR")).unwrap().id, "c1");
        assert_eq!(voice_for(&list, Some("en")).unwrap().id, "p1");
        assert!(
            list[1].summary().contains("female, american"),
            "{}",
            list[1].summary()
        );
    }

    #[test]
    fn a_sound_request_is_checked_before_credits_are_spent() {
        let ok = SoundRequest {
            description: "door creak".into(),
            duration: Some(2.0),
            looping: true,
            influence: Some(0.5),
        };
        assert!(ok.check().is_ok());
        let body = ok.body();
        assert_eq!(body["duration_seconds"], 2.0);
        assert_eq!(body["loop"], true);
        for bad in [
            SoundRequest {
                duration: Some(40.0),
                ..ok.clone()
            },
            SoundRequest {
                influence: Some(1.5),
                ..ok.clone()
            },
            SoundRequest {
                description: " ".into(),
                ..ok.clone()
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        let dir = tempfile::tempdir().unwrap();
        let canned = Canned::new(vec![(200, b"\xff\xfbsound".to_vec())]);
        let out = dir.path().join("door.mp3");
        sound_with(&canned, "sk_test", &ok, &out, None).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"\xff\xfbsound");
    }

    #[test]
    fn a_value_for_curl_s_config_is_quoted() {
        assert_eq!(quoted(r#"a"b\c"#), r#""a\"b\\c""#);
    }

    #[test]
    fn the_words_of_a_voice_are_written_next_to_it_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("voiceover.mp3");
        assert!(spoken_words(&audio).is_none());
        let spoken = Spoken {
            engine: "elevenlabs".into(),
            voice: "Sarah".into(),
            model: DEFAULT_MODEL.into(),
            language: Some("en".into()),
            text: "Hi.".into(),
            words: vec![Word {
                text: "Hi.".into(),
                start: 0.1,
                duration: 0.3,
            }],
        };
        write_spoken_words(&audio, &spoken).unwrap();
        assert!(dir.path().join("voiceover.mp3.words.json").is_file());
        assert_eq!(spoken_words(&audio), Some(spoken));
    }
}
