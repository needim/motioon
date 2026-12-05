//! What the model answers about formats: which one is the main one, the name and ratio a
//! format is shown with, the size a picture of it is rendered at, and what adding a format of
//! a size comes to (so the editor's menus, the result page and the tools agree).

use std::ops::RangeInclusive;

use crate::command::{Command, CommandError};
use crate::document::{Format, FormatId, FormatPreset, Project};

impl Format {
    /// The sizes a format can have, in pixels (each side).
    pub const SIZES: RangeInclusive<u32> = 16..=8192;

    /// The size a picture of the format is rendered at with resolution multiplier `scale`:
    /// both sides even (H.264 needs even sizes), at least 2.
    pub fn output_size(&self, scale: f64) -> (u32, u32) {
        let even = |v: u32| ((v as f64 * scale / 2.0).round() as u32 * 2).max(2);
        (even(self.width), even(self.height))
    }

    /// A size typed for a new format, in pixels: `None` when a side is out of [`Self::SIZES`],
    /// otherwise rounded to whole pixels and up to even ones.
    pub fn typed_size(width: f64, height: f64) -> Option<(u32, u32)> {
        let side = |v: f64| {
            let v = v.round();
            let range = *Self::SIZES.start() as f64..=*Self::SIZES.end() as f64;
            range.contains(&v).then(|| (v as u32).div_ceil(2) * 2)
        };
        Some((side(width)?, side(height)?))
    }

    /// The name the format is shown with: its own, else its id.
    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            &self.id.0
        } else {
            &self.name
        }
    }

    /// The format's aspect ratio for a badge: whole numbers when they are small (`4:5`,
    /// `1:1`), otherwise against 1 (`1.91:1`).
    pub fn ratio_label(&self) -> String {
        ratio_label(self.width, self.height)
    }
}

/// The aspect ratio of `w`×`h` as [`Format::ratio_label`] shows it.
pub fn ratio_label(w: u32, h: u32) -> String {
    fn gcd(a: u32, b: u32) -> u32 {
        if b == 0 { a } else { gcd(b, a % b) }
    }
    let g = gcd(w, h).max(1);
    let (a, b) = (w / g, h / g);
    if a <= 32 && b <= 32 {
        return format!("{a}:{b}");
    }
    let (long, short, wide) = if w >= h { (w, h, true) } else { (h, w, false) };
    let r = format!("{:.2}", long as f64 / short.max(1) as f64);
    let r = r.trim_end_matches('0').trim_end_matches('.');
    if wide {
        format!("{r}:1")
    } else {
        format!("1:{r}")
    }
}

/// What adding a format of a size comes to ([`Project::add_sized_format`]).
#[derive(Clone, Debug, PartialEq)]
pub enum SizedFormat {
    /// A format of that size is on already: nothing to run.
    Present(FormatId),
    /// Run `commands` (one undo step); then `format` is the format of that size: one that
    /// was off, turned on again as it was (`reopened`), or a new one.
    Add {
        format: FormatId,
        commands: Vec<Command>,
        reopened: bool,
    },
}

impl Project {
    /// The main format: the first one, always on. Every valid document has one.
    pub fn main_format(&self) -> Option<&Format> {
        self.formats.first()
    }

    /// Whether `id` is the main format.
    pub fn is_main_format(&self, id: &FormatId) -> bool {
        self.main_format().is_some_and(|f| &f.id == id)
    }

    /// The format `id`, or the error naming the formats there are
    /// ("format not found: 4x5. Formats: 9x16, 1x1").
    pub fn format_or_list(&self, id: &FormatId) -> Result<&Format, String> {
        self.format(id).ok_or_else(|| {
            let ids: Vec<&str> = self.formats.iter().map(|f| f.id.0.as_str()).collect();
            format!("format not found: {}. Formats: {}", id.0, ids.join(", "))
        })
    }

    /// The formats a list names, each id trimmed: "all" alone is every format that is on (one
    /// turned off is had only by name). Ids are not checked here ([`Project::format_or_list`]).
    pub fn formats_named(&self, names: &[String]) -> Vec<FormatId> {
        match names {
            [all] if all.trim().eq_ignore_ascii_case("all") => self
                .formats
                .iter()
                .filter(|f| f.enabled)
                .map(|f| f.id.clone())
                .collect(),
            _ => names
                .iter()
                .map(|n| FormatId(n.trim().to_string()))
                .collect(),
        }
    }

    /// Adding a format `width`×`height`: nothing when one of that size is on; one that is off
    /// is turned on again, as it was; otherwise a new one, from `preset` when given (its id
    /// and name), else named by its size (`1350x1080`, numbered when the id is taken).
    pub fn add_sized_format(
        &self,
        width: u32,
        height: u32,
        preset: Option<&FormatPreset>,
    ) -> SizedFormat {
        let of_size = |f: &&Format| f.width == width && f.height == height;
        if let Some(on) = self.formats.iter().filter(of_size).find(|f| f.enabled) {
            return SizedFormat::Present(on.id.clone());
        }
        if let Some(off) = self.formats.iter().find(of_size) {
            return SizedFormat::Add {
                format: off.id.clone(),
                commands: vec![Command::SetFormatValue {
                    format: off.id.clone(),
                    path: "enabled".into(),
                    value: serde_json::Value::Bool(true),
                }],
                reopened: true,
            };
        }
        let base = preset.map_or_else(|| format!("{width}x{height}"), |p| p.id.to_string());
        let id = crate::naming::unique_id(&base, |id| self.format(&id.into()).is_some());
        let format = preset.map_or_else(
            || Format {
                id: id.as_str().into(),
                name: format!("{width}×{height}"),
                width,
                height,
                safe_area: None,
                overrides: Vec::new(),
                enabled: true,
            },
            |p| p.format(&id),
        );
        SizedFormat::Add {
            format: id.as_str().into(),
            commands: vec![Command::AddFormat {
                index: None,
                format: Box::new(format),
            }],
            reopened: false,
        }
    }
}

/// The rule that the main (first) format is always on: refuses (`path`, `why` saying what to
/// do instead) a change after which the format that comes first would be off (`main_on`).
pub(crate) fn keep_main_format_on(
    main_on: bool,
    path: &str,
    why: impl FnOnce() -> String,
) -> Result<(), CommandError> {
    if main_on {
        Ok(())
    } else {
        Err(CommandError::InvalidValue {
            path: path.to_string(),
            reason: why(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Project {
        let mut p = Project::new(
            "t",
            vec![crate::FormatPreset::find("9x16").unwrap().format("9x16")],
            crate::Time::from_secs_f64(1.0),
        );
        let mut off = crate::FormatPreset::find("1x1").unwrap().format("1x1");
        off.enabled = false;
        p.formats.push(off);
        p
    }

    #[test]
    fn adding_a_size_turns_one_that_is_off_back_on_or_adds_a_new_one() {
        let mut p = project();
        assert_eq!(
            p.add_sized_format(1080, 1920, None),
            SizedFormat::Present("9x16".into())
        );
        let SizedFormat::Add {
            format, reopened, ..
        } = p.add_sized_format(1080, 1080, None)
        else {
            panic!()
        };
        assert_eq!((format.0.as_str(), reopened), ("1x1", true));
        p.formats.push(Format {
            id: "1350x1080".into(),
            ..p.formats[0].clone()
        });
        let SizedFormat::Add {
            format, commands, ..
        } = p.add_sized_format(1350, 1080, None)
        else {
            panic!()
        };
        assert_eq!(format.0, "1350x1080-2");
        let Command::AddFormat { format: added, .. } = &commands[0] else {
            panic!()
        };
        assert_eq!(added.name, "1350×1080");
    }

    #[test]
    fn a_typed_size_is_kept_in_range_and_made_even() {
        assert_eq!(Format::typed_size(1081.0, 15.0), None);
        assert_eq!(Format::typed_size(1081.4, 1920.0), Some((1082, 1920)));
    }

    #[test]
    fn an_output_size_is_even() {
        let f = &project().formats[0];
        assert_eq!(f.output_size(0.5), (540, 960));
        assert_eq!(f.output_size(0.333), (360, 640));
    }

    #[test]
    fn ratios_are_small_whole_numbers_or_against_one() {
        assert_eq!(ratio_label(1080, 1350), "4:5");
        assert_eq!(ratio_label(1200, 628), "1.91:1");
    }
}
