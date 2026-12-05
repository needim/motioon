//! The versions of a project's video: each production made from its storyboard
//! (`motioon_model::productions`: `<project>/productions/<id>/`, its edit and its record,
//! written by `motioon-production`). Read here from the files, so an agent sees them from the
//! project or from a version's own edit.

use std::path::Path;

use motioon_model::productions::{self, IdTime, Phase, Record};

/// The versions with their ids (their folders' names), the newest first, and the records
/// that can't be read.
fn records(project: &Path) -> (Vec<(String, Record)>, Vec<productions::RecordError>) {
    let (list, unreadable) = productions::scan(project);
    let list = list.into_iter().map(|(dir, r)| (id_of(&dir), r)).collect();
    (list, unreadable)
}

fn id_of(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// When version `id` was made, as agents and the person read it: "13.11 08:59" from an id like
/// "20261113-085900" (an id that is not a time, as it is).
pub fn when(id: &str) -> String {
    IdTime::parse(id).map_or_else(|| id.to_string(), |t| t.short())
}

/// What agents and the person call version `id`: "Version 2", by its place among `made`, the
/// ids of the made versions newest first (the first one made is Version 1). `None` for a
/// version not among them (one not finished).
pub fn version_name<S: AsRef<str>>(made: &[S], id: &str) -> Option<String> {
    made.iter()
        .position(|m| m.as_ref() == id)
        .map(|i| format!("Version {}", made.len() - i))
}

/// What list_versions says.
pub fn list_text(project: &Path, on: Option<&str>) -> String {
    let (all, unreadable) = records(project);
    let unreadable: String = unreadable
        .iter()
        .map(|e| format!("\nA version's record can't be read, so it is not listed: {e}"))
        .collect();
    if all.is_empty() {
        return format!(
            "No version yet: the video has not been made from the storyboard.{unreadable}"
        );
    }
    let made: Vec<&str> = all
        .iter()
        .filter(|(_, r)| r.phase == Phase::Done)
        .map(|(id, _)| id.as_str())
        .collect();
    let mut out = format!(
        "{} version(s), the newest first. You are working on {}.\n",
        all.len(),
        match on {
            Some(id) => format!("version {id} (its edit)"),
            None => "the project itself, not a version".into(),
        }
    );
    for (id, r) in &all {
        let number = version_name(&made, id).unwrap_or_else(|| "Not finished".into());
        let formats: Vec<String> = r
            .formats
            .iter()
            .map(|f| {
                format!(
                    "{} {}×{} ({}{})",
                    f.id,
                    f.width,
                    f.height,
                    if f.layout_issues == 0 {
                        "layout ok".to_string()
                    } else {
                        format!("{} layout note(s)", f.layout_issues)
                    },
                    if f.exported.is_some() {
                        ", exported"
                    } else {
                        ""
                    }
                )
            })
            .collect();
        out.push_str(&format!(
            "- {number} · id {id} · made {} · {}{} · formats: {}\n",
            when(id),
            r.phase.id(),
            if on == Some(id.as_str()) {
                " · you are on it"
            } else {
                ""
            },
            if formats.is_empty() {
                "none".into()
            } else {
                formats.join(", ")
            }
        ));
    }
    out.push_str(&format!(
        "A version is the video made from the storyboard; its edit is {}/<id>/{}.",
        productions::PRODUCTIONS_DIR,
        productions::EDIT_BUNDLE
    ));
    out.push_str(&unreadable);
    out
}

/// Moves version `id` of `project` to the Trash; says what was done, or why not.
pub fn delete(project: &Path, on: Option<&str>, id: &str) -> Result<String, String> {
    let (all, _) = records(project);
    let ids = || {
        all.iter()
            .map(|(i, _)| i.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let Some((_, r)) = all.iter().find(|(i, _)| i == id) else {
        return Err(format!(
            "no version '{id}' (there are: {}).",
            if all.is_empty() { "none".into() } else { ids() }
        ));
    };
    if on == Some(id) {
        return Err(format!("version '{id}' is the one you are working on."));
    }
    if !matches!(r.phase, Phase::Done | Phase::Failed) {
        return Err(format!(
            "version '{id}' is still being made; stop it first."
        ));
    }
    let dir = productions::version_dir(project, id);
    motioon_media::move_to_trash(&dir)?;
    Ok(format!(
        "Version {id} (made {}) is in the Trash; it can be put back from there. {} version(s) left.",
        when(id),
        all.len() - 1
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_numbered_from_the_first_made_and_named_by_when() {
        let made = ["20261114-090000", "20261113-085900"];
        assert_eq!(
            version_name(&made, "20261113-085900").as_deref(),
            Some("Version 1")
        );
        assert_eq!(
            version_name(&made, "20261114-090000").as_deref(),
            Some("Version 2")
        );
        assert_eq!(version_name(&made, "20261115-090000"), None);
        assert_eq!(when("20261113-085900"), "13.11 08:59");
        assert_eq!(when("manual"), "manual");
    }
}
