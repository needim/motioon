//! Rational time: flicks (1/705 600 000 second).
//!
//! 705 600 000 divides evenly by 24, 25, 30, 48, 50, 60, 90, 120 fps and by 44.1 and 48 kHz.
//! fps is not a document property; it is an output setting.

use std::fmt;
use std::ops::{Add, Sub};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const FLICKS_PER_SECOND: i64 = 705_600_000;
const FLICKS_PER_MS: i64 = FLICKS_PER_SECOND / 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(pub i64);

impl Time {
    pub const ZERO: Time = Time(0);

    pub fn from_secs_f64(secs: f64) -> Self {
        Time((secs * FLICKS_PER_SECOND as f64).round() as i64)
    }

    pub const fn from_millis(ms: i64) -> Self {
        Time(ms * FLICKS_PER_MS)
    }

    /// The nearest whole millisecond: for showing a time to a person ("0.767s", not
    /// "0.7666666667s"), and for times measured from media (a sound's length, a word's
    /// start), which the document keeps to the millisecond.
    pub fn rounded_to_ms(self) -> Self {
        Time::from_millis((self.as_secs_f64() * 1000.0).round() as i64)
    }

    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / FLICKS_PER_SECOND as f64
    }

    /// Start time of frame number `frame`.
    pub fn from_frame(frame: i64, fps: Fps) -> Self {
        Time(
            ((frame as i128 * fps.den as i128 * FLICKS_PER_SECOND as i128) / fps.num as i128)
                as i64,
        )
    }

    /// Number of frames completed up to this time (rounded down).
    pub fn to_frame(self, fps: Fps) -> i64 {
        ((self.0 as i128 * fps.num as i128) / (fps.den as i128 * FLICKS_PER_SECOND as i128)) as i64
    }
}

impl Add for Time {
    type Output = Time;
    fn add(self, rhs: Time) -> Time {
        Time(self.0 + rhs.0)
    }
}

impl Sub for Time {
    type Output = Time;
    fn sub(self, rhs: Time) -> Time {
        Time(self.0 - rhs.0)
    }
}

/// Frame rate, rational (e.g. 30000/1001).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fps {
    pub num: u32,
    pub den: u32,
}

impl Fps {
    pub const fn new(num: u32, den: u32) -> Self {
        Self { num, den }
    }

    pub const fn whole(fps: u32) -> Self {
        Self { num: fps, den: 1 }
    }

    pub fn as_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid time '{input}': {reason}. Examples: \"1.5s\", \"250ms\", \"00:02.500\"")]
pub struct ParseTimeError {
    pub input: String,
    pub reason: &'static str,
}

impl FromStr for Time {
    type Err = ParseTimeError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let err = |reason| ParseTimeError {
            input: input.to_string(),
            reason,
        };
        let s = input.trim();
        if s.is_empty() {
            return Err(err("empty"));
        }
        let num = |v: &str| {
            v.trim()
                .parse::<f64>()
                .map_err(|_| err("could not read number"))
        };

        if let Some(v) = s.strip_suffix("fl") {
            return v
                .trim()
                .parse::<i64>()
                .map(Time)
                .map_err(|_| err("flicks must be an integer"));
        }
        if let Some(v) = s.strip_suffix("ms") {
            return Ok(Time::from_secs_f64(num(v)? / 1000.0));
        }
        if let Some(v) = s.strip_suffix('s') {
            return Ok(Time::from_secs_f64(num(v)?));
        }
        if s.contains(':') {
            // [hh:]mm:ss[.mmm]
            let parts: Vec<&str> = s.split(':').collect();
            if parts.len() > 3 {
                return Err(err("at most hh:mm:ss"));
            }
            let mut secs = 0.0;
            for part in &parts {
                secs = secs * 60.0 + num(part)?;
            }
            return Ok(Time::from_secs_f64(secs));
        }
        if s.ends_with('f') {
            return Err(err("time in frames is not supported here (fps unknown)"));
        }
        Ok(Time::from_secs_f64(num(s)?))
    }
}

impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 % FLICKS_PER_MS == 0 {
            let ms = self.0 / FLICKS_PER_MS;
            let sign = if ms < 0 { "-" } else { "" };
            let ms = ms.abs();
            let (whole, frac) = (ms / 1000, ms % 1000);
            if frac == 0 {
                write!(f, "{sign}{whole}s")
            } else {
                let frac = format!("{frac:03}");
                write!(f, "{sign}{whole}.{}s", frac.trim_end_matches('0'))
            }
        } else {
            // Not a whole number of milliseconds (a frame at 30 fps is a thirtieth of a
            // second): still in seconds, with as many decimals as it takes to read the very
            // same time back. Ten are enough: half a unit in the tenth decimal is a
            // thirtieth of a flick. Flicks ("540960000fl") are read but not written: a person or
            // an agent reading the document cannot use them.
            let text = format!("{:.10}", self.as_secs_f64());
            write!(f, "{}s", text.trim_end_matches('0').trim_end_matches('.'))
        }
    }
}

impl Serialize for Time {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Time {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Secs(f64),
            Text(String),
        }
        match Repr::deserialize(d)? {
            Repr::Secs(s) => Ok(Time::from_secs_f64(s)),
            Repr::Text(t) => t.parse().map_err(serde::de::Error::custom),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_always_written_in_seconds_and_read_back_exactly() {
        // Whole milliseconds, as short as they can be.
        assert_eq!(Time::from_millis(1500).to_string(), "1.5s");
        assert_eq!(Time::from_millis(0).to_string(), "0s");
        assert_eq!(Time::from_millis(3000).to_string(), "3s");
        assert_eq!(Time::from_millis(-250).to_string(), "-0.25s");
        // Frame 23 at 30 fps: not a whole millisecond, and not in flicks either.
        let frame = Time::from_secs_f64(23.0 / 30.0);
        assert_eq!(frame.to_string(), "0.7666666667s");
        assert_eq!(frame.rounded_to_ms().to_string(), "0.767s");
        // Every flick of a second, and odd times far along, come back as they were.
        for flicks in (0..FLICKS_PER_SECOND).step_by(7_919).chain([
            1,
            540_983_520,
            FLICKS_PER_SECOND * 3_600 + 1,
            FLICKS_PER_SECOND * 36_000 - 1,
            -540_960_000,
        ]) {
            let t = Time(flicks);
            let text = t.to_string();
            assert!(text.ends_with('s') && !text.ends_with("fl"), "{text}");
            assert_eq!(text.parse::<Time>().unwrap(), t, "{text}");
        }
        // The old form is still read.
        assert_eq!("540960000fl".parse::<Time>().unwrap(), frame);
    }

    #[test]
    fn a_time_is_read_as_seconds_milliseconds_a_clock_or_flicks() {
        assert_eq!("1.5s".parse::<Time>().unwrap(), Time::from_millis(1500));
        assert_eq!("250ms".parse::<Time>().unwrap(), Time::from_millis(250));
        assert_eq!(
            "00:02.500".parse::<Time>().unwrap(),
            Time::from_millis(2500)
        );
        assert_eq!(
            "1:00:00".parse::<Time>().unwrap(),
            Time::from_millis(3_600_000)
        );
        assert_eq!("2".parse::<Time>().unwrap(), Time::from_millis(2000));
        assert_eq!("42fl".parse::<Time>().unwrap(), Time(42));
        assert!("12f".parse::<Time>().is_err());
        assert!("abc".parse::<Time>().is_err());
    }

    #[test]
    fn a_frame_comes_back_from_its_time_at_every_frame_rate() {
        for fps in [24, 25, 30, 48, 50, 60, 90, 120] {
            let fps = Fps::whole(fps);
            for frame in [0, 1, 7, 1000] {
                assert_eq!(Time::from_frame(frame, fps).to_frame(fps), frame);
            }
        }
        // 1/30 s is a whole number of flicks.
        assert_eq!(
            Time::from_frame(1, Fps::whole(30)).0 * 30,
            FLICKS_PER_SECOND
        );
    }
}
