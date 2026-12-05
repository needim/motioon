//! Debug output the libraries print on stderr when a variable of the environment asks for it.
//! Each is read once per process, here, so a check on a hot path (a picture on every frame)
//! costs nothing, and every variable a library answers to is named in one place.

use std::sync::OnceLock;

/// A kind of debug output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Debug {
    /// `MOTIOON_DEBUG_IMAGES`: an image asset the media source gave no picture for (the
    /// editor also prints vello's image atlas for it).
    Images,
    /// `MOTIOON_DEBUG_SPEECH`: each language speech recognition tried with its score, and why
    /// SpeechAnalyzer failed before the older recognizer took over.
    Speech,
}

impl Debug {
    /// The environment variable that turns it on (any value).
    pub const fn var(self) -> &'static str {
        match self {
            Debug::Images => "MOTIOON_DEBUG_IMAGES",
            Debug::Speech => "MOTIOON_DEBUG_SPEECH",
        }
    }

    /// Whether this process prints it.
    pub fn on(self) -> bool {
        static IMAGES: OnceLock<bool> = OnceLock::new();
        static SPEECH: OnceLock<bool> = OnceLock::new();
        let cell = match self {
            Debug::Images => &IMAGES,
            Debug::Speech => &SPEECH,
        };
        *cell.get_or_init(|| std::env::var_os(self.var()).is_some())
    }
}
