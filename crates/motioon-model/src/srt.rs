//! SubRip (.srt) captions: reading a file into timed lines and writing them back.
//!
//! Only text: the layer is built elsewhere. Reading is all or nothing, so a file with one bad
//! block never becomes half a captions layer; the error names the line and the block.

use crate::captions::CaptionCue;
use crate::time::Time;

/// What is wrong with an .srt file, and where (both 1-based).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SrtError {
    pub line: usize,
    /// The block's number as counted in the file (not the number written in it).
    pub block: usize,
    pub message: String,
}

impl std::fmt::Display for SrtError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "line {} (block {}): {}",
            self.line, self.block, self.message
        )
    }
}

impl std::error::Error for SrtError {}

/// Reads an .srt file: every block's start, end and text, line breaks kept, in file order
/// (overlapping blocks stay as they are). CRLF and a byte order mark are accepted, as are a
/// '.' before the milliseconds and blocks without a number.
pub fn parse(text: &str) -> Result<Vec<CaptionCue>, SrtError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut cues = Vec::new();
    let mut i = 0;
    let mut block = 0;
    loop {
        while i < lines.len() && lines[i].trim().is_empty() {
            i += 1;
        }
        if i >= lines.len() {
            break;
        }
        block += 1;
        let err = |line: usize, message: String| SrtError {
            line: line + 1,
            block,
            message,
        };
        // The number line, unless the block starts with its times.
        if !lines[i].contains("-->") {
            if lines[i].trim().parse::<u64>().is_err() {
                return Err(err(
                    i,
                    format!(
                        "expected a block number or times, found \"{}\"",
                        lines[i].trim()
                    ),
                ));
            }
            i += 1;
        }
        let Some(timing) = lines.get(i).filter(|l| l.contains("-->")) else {
            return Err(err(
                i.min(lines.len() - 1),
                "expected times like \"00:00:01,000 --> 00:00:02,500\"".into(),
            ));
        };
        let (start, end) = parse_timing(timing).map_err(|m| err(i, m))?;
        if end < start {
            return Err(err(i, "the end is before the start".into()));
        }
        i += 1;
        let mut body = Vec::new();
        while i < lines.len() && !lines[i].trim().is_empty() {
            body.push(lines[i]);
            i += 1;
        }
        cues.push(CaptionCue {
            t: start,
            d: Time(end.0 - start.0),
            text: body.join("\n"),
        });
    }
    if cues.is_empty() {
        return Err(SrtError {
            line: 1,
            block: 1,
            message: "no captions in the file".into(),
        });
    }
    Ok(cues)
}

/// "00:00:01,000 --> 00:00:02,500" (anything after the end time, such as a position, is ignored).
fn parse_timing(line: &str) -> Result<(Time, Time), String> {
    let (a, b) = line.split_once("-->").expect("checked by the caller");
    let b = b.split_whitespace().next().unwrap_or("");
    Ok((parse_time(a.trim())?, parse_time(b)?))
}

/// "hh:mm:ss,mmm" (or with '.'), exactly to the millisecond.
fn parse_time(s: &str) -> Result<Time, String> {
    let bad = || format!("invalid time \"{s}\" (expected hh:mm:ss,mmm, e.g. 00:01:02,500)");
    let (hms, frac) = s.split_once([',', '.']).ok_or_else(bad)?;
    let parts: Vec<&str> = hms.split(':').collect();
    if parts.len() != 3 || frac.is_empty() || frac.len() > 3 {
        return Err(bad());
    }
    let num = |p: &str| -> Result<i64, String> {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        p.parse::<i64>().map_err(|_| bad())
    };
    let (h, m, sec) = (num(parts[0])?, num(parts[1])?, num(parts[2])?);
    if m > 59 || sec > 59 {
        return Err(bad());
    }
    // "5" is 500 ms, "05" is 50 ms.
    let ms = num(frac)? * 10i64.pow(3 - frac.len() as u32);
    Ok(Time::from_millis(((h * 60 + m) * 60 + sec) * 1000 + ms))
}

/// Writes captions as an .srt file: numbered from 1, times to the millisecond, line breaks
/// kept. `offset` is added to every time (the layer's start in the composition).
pub fn write(cues: &[CaptionCue], offset: Time) -> String {
    let mut out = String::new();
    for (n, c) in cues.iter().enumerate() {
        let start = c.t + offset;
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            n + 1,
            format_time(start),
            format_time(start + c.d),
            c.text
        ));
    }
    out
}

fn format_time(t: Time) -> String {
    let ms = (t.as_secs_f64() * 1000.0).round().max(0.0) as i64;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/srt")
                .join(name),
        )
        .unwrap()
    }

    fn ms(t: Time) -> i64 {
        (t.as_secs_f64() * 1000.0).round() as i64
    }

    #[test]
    fn turkish_multiline_crlf_gaps_and_overlaps_are_read_as_written() {
        let raw = fixture("valid.srt");
        assert!(
            raw.contains("\r\n"),
            "the fixture is meant to have CRLF line ends"
        );
        let cues = parse(&raw).unwrap();
        assert_eq!(cues.len(), 5);
        assert_eq!(cues[0].text, "Merhaba, İstanbul!");
        assert_eq!((ms(cues[0].t), ms(cues[0].t + cues[0].d)), (1000, 2500));
        // Two lines stay two lines.
        assert_eq!(cues[1].text, "Çok güzel bir gün,\nışıklı ve sıcak.");
        // A gap of silence between blocks 2 and 3 stays a gap.
        assert!(cues[2].t > cues[1].t + cues[1].d);
        // Blocks 4 and 5 overlap; both are kept, in file order.
        assert!(cues[4].t < cues[3].t + cues[3].d);
        assert_eq!(cues[4].text, "Şimdi üst üste: ğüşiöç ĞÜŞİÖÇ");
    }

    #[test]
    fn writing_and_reading_again_keeps_every_time_and_text() {
        let cues = parse(&fixture("valid.srt")).unwrap();
        let again = parse(&write(&cues, Time::ZERO)).unwrap();
        assert_eq!(again, cues);
        let shifted = parse(&write(&cues, Time::from_millis(2000))).unwrap();
        assert_eq!(ms(shifted[0].t), 3000);
    }

    #[test]
    fn a_bad_time_names_its_line_and_block() {
        let e = parse(&fixture("bad-time.srt")).unwrap_err();
        assert_eq!((e.line, e.block), (6, 2), "{e}");
        assert!(e.message.contains("00:00:04;000"), "{e}");
    }

    #[test]
    fn other_mistakes_are_refused_too() {
        let e = parse("1\n00:00:02,000 --> 00:00:01,000\nback\n").unwrap_err();
        assert!(e.message.contains("before the start"), "{e}");
        let e = parse("1\nno times here\n").unwrap_err();
        assert_eq!(e.line, 2);
        let e = parse("one\n00:00:01,000 --> 00:00:02,000\nx\n").unwrap_err();
        assert!(e.message.contains("block number"), "{e}");
        assert!(parse("\r\n\r\n").is_err());
        // '.' for milliseconds and a missing number are fine; "5" is half a second.
        let c = parse("00:00:01.5 --> 00:00:02.000 X1:10\nok").unwrap();
        assert_eq!(ms(c[0].t), 1500);
    }
}
