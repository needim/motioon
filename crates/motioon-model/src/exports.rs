//! The project's history of exports: each video file written, when, for which format, and
//! the design system it was made with (the snapshot). When the workspace's design system
//! changes after an export, `changes_since_export` says which tokens differ, so the person
//! and the agent know that the files already out no longer match the brand.
//!
//! It is a record kept beside the document (`exports.json` in the bundle), like the chat
//! history, not part of it: an export changes no value of the video, so it is not an undo
//! step.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::{BrandColor, BrandFont};
use crate::workspace::{Captions, Logo, Motion, Sound, Workspace};

use crate::bundle::EXPORTS_FILE;

/// How many exports the history keeps (the oldest go first).
const KEEP: usize = 100;

/// The design system as a video was made with it: the brand kit resolved for the project
/// (the workspace's colors and type with the project's own over them), and the workspace's
/// motion, sound, logo and captions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<BrandColor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<BrandFont>,
    #[serde(default, skip_serializing_if = "Motion::is_empty")]
    pub motion: Motion,
    #[serde(default, skip_serializing_if = "Sound::is_empty")]
    pub sound: Sound,
    #[serde(default, skip_serializing_if = "Logo::is_empty")]
    pub logo: Logo,
    #[serde(default, skip_serializing_if = "Captions::is_empty")]
    pub captions: Captions,
}

/// One file written by an export.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Export {
    pub file: PathBuf,
    /// The format it was made for ("9x16").
    pub format: String,
    /// When it was written, in seconds since 1970.
    pub at: u64,
    pub tokens: Tokens,
}

/// The tokens of `project` in workspace `w` (none for a project on its own).
pub fn tokens(project: &crate::Project, w: Option<&Workspace>) -> Tokens {
    let brand = project.effective_brand(w.map_or(crate::Brand::empty(), |w| &w.design_system));
    let mut t = Tokens {
        colors: brand.colors,
        fonts: brand.fonts,
        ..Tokens::default()
    };
    if let Some(w) = w {
        t.motion = w.motion.clone();
        t.sound = w.sound.clone();
        t.logo = w.logo.clone();
        t.captions = w.captions.clone();
    }
    t
}

/// The tokens of the project at `bundle` as saved, with its workspace's (found above it).
pub fn tokens_at(bundle: &Path) -> Option<Tokens> {
    let loaded = crate::Loaded::open(bundle).ok()?;
    Some(tokens(&loaded.project, loaded.workspace.as_ref()))
}

/// The exports of the project at `bundle`, oldest first; none when nothing was exported yet.
/// A history that cannot be read or parsed is an error, not an empty one.
pub fn history(bundle: &Path) -> std::io::Result<Vec<Export>> {
    let file = bundle.join(EXPORTS_FILE);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    serde_json::from_str(&text).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{}: {e}", file.display()),
        )
    })
}

/// Adds the files just written (each with its format) to the history of the project at
/// `bundle`, with the design system as it is now. A history that cannot be read is left as it
/// is (and the error returned) rather than replaced by one holding only these files.
pub fn record(bundle: &Path, files: &[(PathBuf, String)]) -> std::io::Result<()> {
    // Only into a project that loads: a folder that is not one gets no history.
    let Some(tokens) = tokens_at(bundle).filter(|_| !files.is_empty()) else {
        return Ok(());
    };
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut all = history(bundle)?;
    all.extend(files.iter().map(|(file, format)| Export {
        file: file.clone(),
        format: format.clone(),
        at,
        tokens: tokens.clone(),
    }));
    if all.len() > KEEP {
        all.drain(..all.len() - KEEP);
    }
    let text = serde_json::to_string_pretty(&all).map_err(std::io::Error::other)?;
    crate::bundle::write_atomic(&bundle.join(EXPORTS_FILE), text)
}

/// What differs between the design system of the last export and `now`, one line per token
/// ("brand.primary: #1d4ed8ff → #0f766eff"), with that export. `None` when nothing was
/// exported yet; an empty list when nothing changed.
pub fn changes_since_export(bundle: &Path, now: &Tokens) -> Option<(Export, Vec<String>)> {
    let last = history(bundle).ok()?.pop()?;
    let changes = differences(&last.tokens, now);
    Some((last, changes))
}

/// The tokens that differ from `old` to `new`, one line each.
pub fn differences(old: &Tokens, new: &Tokens) -> Vec<String> {
    let show = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => "none".into(),
        v => v.to_string(),
    };
    let mut out = Vec::new();
    for c in &old.colors {
        match new.colors.iter().find(|n| n.id == c.id) {
            Some(n) if n.value != c.value => out.push(format!(
                "brand.{}: {} → {}",
                c.id,
                show(&json(&c.value)),
                show(&json(&n.value))
            )),
            Some(_) => {}
            None => out.push(format!(
                "brand.{}: removed (was {})",
                c.id,
                show(&json(&c.value))
            )),
        }
    }
    for n in new
        .colors
        .iter()
        .filter(|n| !old.colors.iter().any(|c| c.id == n.id))
    {
        out.push(format!("brand.{}: added ({})", n.id, show(&json(&n.value))));
    }
    let font = |f: &BrandFont| {
        format!(
            "{} {}{}",
            f.family,
            f.weight,
            if f.italic { " italic" } else { "" }
        )
    };
    for f in &old.fonts {
        match new.fonts.iter().find(|n| n.id == f.id) {
            Some(n) if n != f => out.push(format!("font {}: {} → {}", f.id, font(f), font(n))),
            Some(_) => {}
            None => out.push(format!("font {}: removed (was {})", f.id, font(f))),
        }
    }
    for n in new
        .fonts
        .iter()
        .filter(|n| !old.fonts.iter().any(|f| f.id == n.id))
    {
        out.push(format!("font {}: added ({})", n.id, font(n)));
    }
    for (name, a, b) in [
        ("motion", json(&old.motion), json(&new.motion)),
        ("sound", json(&old.sound), json(&new.sound)),
        ("logo", json(&old.logo), json(&new.logo)),
        ("captions", json(&old.captions), json(&new.captions)),
    ] {
        let empty = serde_json::Map::new();
        let (a, b) = (
            a.as_object().unwrap_or(&empty),
            b.as_object().unwrap_or(&empty),
        );
        let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
        keys.sort();
        keys.dedup();
        for k in keys {
            let (x, y) = (
                a.get(k).unwrap_or(&Value::Null),
                b.get(k).unwrap_or(&Value::Null),
            );
            if x != y {
                out.push(format!("{name}.{k}: {} → {}", show(x), show(y)));
            }
        }
    }
    out
}

fn json<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// What is said about the exports of `project` (at `path`, in workspace `w`): the changes to
/// the design system since the last one, in one paragraph ([`summary`]), or `None`.
pub fn note_for(
    path: &Path,
    project: &crate::Project,
    w: Option<&Workspace>,
    limit: usize,
) -> Option<String> {
    let (last, changes) = changes_for(path, project, w)?;
    summary(&last, &changes, limit)
}

/// [`changes_since_export`] for `project` as it is now (at `path`, a bundle or its
/// `project.json`, in workspace `w`).
pub fn changes_for(
    path: &Path,
    project: &crate::Project,
    w: Option<&Workspace>,
) -> Option<(Export, Vec<String>)> {
    let bundle = crate::bundle_dir(path);
    changes_since_export(&bundle, &tokens(project, w))
}

/// The tokens of `changes` by name ("brand.primary", "font heading"), for a short line.
pub fn names(changes: &[String]) -> Vec<&str> {
    changes
        .iter()
        .map(|c| c.split(':').next().unwrap_or(c))
        .collect()
}

/// The changes since the last export said in one paragraph for an agent or a person, or
/// `None` when nothing was exported or nothing changed. At most `limit` tokens are named.
pub fn summary(last: &Export, changes: &[String], limit: usize) -> Option<String> {
    if changes.is_empty() {
        return None;
    }
    let name = last
        .file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let more = changes.len().saturating_sub(limit);
    let tail = if more > 0 {
        format!("; and {more} more")
    } else {
        String::new()
    };
    let list = changes[..changes.len().min(limit)].join("; ");
    Some(format!(
        "The design system changed since the last export ({name}, {}): {list}{tail}. Files exported before still show the old brand; export again to match.",
        last.format
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Color;

    fn color(id: &str, r: f32) -> BrandColor {
        BrandColor {
            id: id.into(),
            name: String::new(),
            value: Color {
                r,
                g: 0.,
                b: 0.,
                a: 1.,
            },
        }
    }

    #[test]
    fn a_changed_color_a_new_font_and_a_motion_token_are_each_named() {
        let old = Tokens {
            colors: vec![color("primary", 1.), color("gone", 0.)],
            ..Tokens::default()
        };
        let mut new = Tokens {
            colors: vec![color("primary", 0.)],
            ..Tokens::default()
        };
        new.fonts.push(BrandFont {
            id: "heading".into(),
            family: "Inter".into(),
            weight: 700.,
            italic: false,
            size: None,
        });
        new.motion = serde_json::from_value(serde_json::json!({"easing": "ease-out"})).unwrap();
        let changes = differences(&old, &new);
        assert_eq!(changes.len(), 4, "{changes:?}");
        assert!(
            changes[0].starts_with("brand.primary: #ff0000") && changes[0].contains("→ #000000"),
            "{changes:?}"
        );
        assert!(changes[1].starts_with("brand.gone: removed"), "{changes:?}");
        assert_eq!(changes[2], "font heading: added (Inter 700)");
        assert_eq!(changes[3], "motion.easing: none → ease-out");
        assert!(differences(&new, &new).is_empty());
    }

    #[test]
    fn the_history_keeps_what_each_export_was_made_with() {
        let dir = std::env::temp_dir().join(format!("motioon-exports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/project.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(fixture, dir.join("project.json")).unwrap();
        let saved = tokens_at(&dir).unwrap();
        assert!(
            changes_since_export(&dir, &saved).is_none(),
            "nothing exported yet"
        );
        record(&dir, &[(dir.join("a.mp4"), "9x16".into())]).unwrap();
        let (last, changes) = changes_since_export(&dir, &saved).unwrap();
        assert_eq!(last.format, "9x16");
        assert!(changes.is_empty(), "{changes:?}");
        let mut now = saved.clone();
        now.colors.push(color("fresh", 1.));
        let (last, changes) = changes_since_export(&dir, &now).unwrap();
        let said = summary(&last, &changes, 5).unwrap();
        assert!(
            said.contains("since the last export (a.mp4, 9x16): brand.fresh: added"),
            "{said}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_history_is_not_replaced_by_the_next_export() {
        let dir = std::env::temp_dir().join(format!("motioon-exports-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/full.motioon/project.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(fixture, dir.join(crate::bundle::PROJECT_FILE)).unwrap();
        std::fs::write(dir.join(EXPORTS_FILE), "[{ not json").unwrap();
        assert!(history(&dir).is_err());
        assert!(record(&dir, &[(dir.join("a.mp4"), "9x16".into())]).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join(EXPORTS_FILE)).unwrap(),
            "[{ not json"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
