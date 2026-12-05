//! Schema migrations: bring a document written by an older motioon up to [`SCHEMA_VERSION`].
//!
//! Migrations run on the raw JSON, before it is deserialized into the current types, so a
//! step can rename, move or reshape fields the current types no longer know about.
//!
//! To change the document format:
//! 1. bump [`SCHEMA_VERSION`],
//! 2. append a step to [`MIGRATIONS`] that turns the previous version into the new one,
//! 3. add a test with a document of the previous version.

use serde_json::Value;

use crate::document::SCHEMA_VERSION;

/// Upgrades a document by exactly one version, in place.
pub type Migration = fn(&mut Value) -> Result<(), String>;

/// `MIGRATIONS[i]` upgrades version `i + 1` to version `i + 2`.
const MIGRATIONS: &[Migration] = &[
    formats_can_be_turned_off,
    media_has_a_speed,
    layers_have_motion_blur,
    sound_has_an_eq_and_words_a_speaker,
    sound_has_a_compressor_and_reverb,
    compositions_have_scenes,
    compositions_can_show_a_component,
    references_and_motion,
    sound_can_shift_pitch,
    paints_have_a_blend,
    effects_have_a_space,
    precomps_can_pass_through,
    layers_have_transitions,
    brand_fonts_have_a_size,
    transitions_can_wipe,
    span_colors_can_be_bound,
];

/// 1 → 2: formats got `enabled` (off keeps a format without showing or exporting it). Every
/// format of a version 1 document is on, which is what a missing field means: nothing to
/// change. The version still goes up, so an older motioon refuses a document whose formats
/// it would show and export although they are off.
fn formats_can_be_turned_off(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 2 → 3: video and audio layers got `speed` (a missing field is 1×: nothing to change). The
/// version goes up so an older motioon refuses a document it would play at the wrong speed.
fn media_has_a_speed(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 3 → 4: layers got `motion_blur`, captions an `entrance`, words an `emoji` and precomps a
/// `speed` and `loop` (missing: none, 1×, no loop). The version goes up so an older motioon
/// refuses a document it would draw without them.
fn layers_have_motion_blur(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 4 → 5: video and audio layers got `eq`, caption words a `speaker` and captions layers
/// `speakers` colors (missing: flat, no speaker). The version goes up so an older motioon
/// refuses a document whose equalizer and speaker colors it would drop.
fn sound_has_an_eq_and_words_a_speaker(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 5 → 6: video and audio layers got `compressor` and `reverb` (missing: none). The version
/// goes up so an older motioon refuses a document it would play without them.
fn sound_has_a_compressor_and_reverb(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 6 → 7: compositions got `scenes`, the storyboard's scenes placed on the timeline
/// (missing: none). The version goes up so an older motioon refuses a document whose scenes
/// it would drop on the next save.
fn compositions_have_scenes(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 7 → 8: compositions got `component`, the workspace component they show live (missing: the
/// project's own). The version goes up so an older motioon refuses a document whose live
/// components it would turn into copies on the next save.
fn compositions_can_show_a_component(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 8 → 9: absent reference and motion fields preserve the old timeline and rendering.
fn references_and_motion(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 9 → 10: video and audio layers got `pitch` (semitones, its speed kept); absent is 0, the
/// sound as recorded.
fn sound_can_shift_pitch(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 10 → 11: a fill or stroke paint got `blend` (how it mixes with what is under it); absent is
/// normal, as every paint was drawn.
fn paints_have_a_blend(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 11 → 12: an effect got `space` (the canvas's or the layer's coordinates); absent is the
/// canvas, as every effect was drawn.
fn effects_have_a_space(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 12 → 13: a precomp's blend may be `pass_through` (its layers blend with what is under it);
/// nothing older uses it, so nothing changes.
fn precomps_can_pass_through(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 13 → 14: layers got `transition_in` and `transition_out` (missing: none). The version goes
/// up so an older motioon refuses a document it would draw without its transitions.
fn layers_have_transitions(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 14 → 15: a brand font (type role) got `size` (missing: none; texts keep their own sizes).
fn brand_fonts_have_a_size(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 15 → 16: a transition may be a wipe (`wipe_left`, …); nothing older has one. The version
/// goes up so an older motioon refuses a document whose wipes it cannot read.
fn transitions_can_wipe(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// 16 → 17: a text span's color may be bound to a variable or a brand color
/// (`{"var": "brand.accent"}`), not only a hex; every older span color is a hex, which still
/// reads. The version goes up so an older motioon refuses a document whose bound span colors it
/// cannot read.
fn span_colors_can_be_bound(_: &mut Value) -> Result<(), String> {
    Ok(())
}

// Every version below the current one needs a step.
const _: () = assert!(MIGRATIONS.len() as u32 + 1 == SCHEMA_VERSION);

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MigrateError {
    #[error(
        "the document was saved by a newer motioon (document version {found}, this build reads up to {supported}); update motioon to open it"
    )]
    Newer { found: u64, supported: u32 },
    #[error("could not upgrade the document from version {from}: {message}")]
    Failed { from: u32, message: String },
}

/// Upgrades `doc` to [`SCHEMA_VERSION`]. Returns the version it was upgraded from, or `None`
/// if it was already current. A missing or zero version is left for validation to report.
pub fn migrate(doc: &mut Value) -> Result<Option<u32>, MigrateError> {
    migrate_with(doc, MIGRATIONS)
}

fn migrate_with(doc: &mut Value, migrations: &[Migration]) -> Result<Option<u32>, MigrateError> {
    let target = migrations.len() as u32 + 1;
    let Some(found) = doc.get("schema_version").and_then(Value::as_u64) else {
        return Ok(None);
    };
    if found > target as u64 {
        return Err(MigrateError::Newer {
            found,
            supported: target,
        });
    }
    let from = found as u32;
    if from == 0 || from == target {
        return Ok(None);
    }
    for version in from..target {
        migrations[version as usize - 1](doc).map_err(|message| MigrateError::Failed {
            from: version,
            message,
        })?;
        doc["schema_version"] = Value::from(version + 1);
    }
    Ok(Some(from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rename_title(doc: &mut Value) -> Result<(), String> {
        let obj = doc.as_object_mut().ok_or("not an object")?;
        let title = obj.remove("title").ok_or("no title")?;
        obj.insert("name".into(), title);
        Ok(())
    }

    fn add_flag(doc: &mut Value) -> Result<(), String> {
        doc["flag"] = json!(true);
        Ok(())
    }

    const STEPS: &[Migration] = &[rename_title, add_flag];

    #[test]
    fn runs_every_step_from_the_document_version() {
        let mut doc = json!({"schema_version": 1, "title": "a"});
        assert_eq!(migrate_with(&mut doc, STEPS), Ok(Some(1)));
        assert_eq!(doc, json!({"schema_version": 3, "name": "a", "flag": true}));

        let mut doc = json!({"schema_version": 2, "name": "a"});
        assert_eq!(migrate_with(&mut doc, STEPS), Ok(Some(2)));
        assert_eq!(doc, json!({"schema_version": 3, "name": "a", "flag": true}));
    }

    #[test]
    fn current_documents_are_left_alone() {
        let mut doc = json!({"schema_version": 3, "name": "a"});
        assert_eq!(migrate_with(&mut doc, STEPS), Ok(None));
        assert_eq!(doc, json!({"schema_version": 3, "name": "a"}));
    }

    #[test]
    fn newer_documents_are_refused() {
        let mut doc = json!({"schema_version": 4});
        assert_eq!(
            migrate_with(&mut doc, STEPS),
            Err(MigrateError::Newer {
                found: 4,
                supported: 3
            })
        );
    }

    #[test]
    fn a_version_1_document_opens_with_every_format_on() {
        let mut doc = json!({
            "schema_version": 1,
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}]
        });
        assert_eq!(migrate(&mut doc), Ok(Some(1)));
        assert_eq!(doc["schema_version"], crate::SCHEMA_VERSION);
        let format: crate::Format = serde_json::from_value(doc["formats"][0].clone()).unwrap();
        assert!(format.enabled);
    }

    #[test]
    fn a_version_6_document_opens_without_scenes() {
        let mut doc = json!({
            "schema_version": 6, "name": "t", "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "duration": "2s"}]
        });
        assert_eq!(migrate(&mut doc), Ok(Some(6)));
        let project: crate::Project = serde_json::from_value(doc).unwrap();
        assert!(project.validate(crate::Brand::empty()).is_empty());
        assert!(project.main_composition().unwrap().scenes.is_empty());
    }

    #[test]
    fn a_version_13_layer_opens_without_transitions_and_keeps_them_once_given() {
        let mut doc = json!({
            "schema_version": 13, "name": "t", "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "duration": "2s",
                "layers": [{"id": "a", "kind": "null"}]}]
        });
        assert_eq!(migrate(&mut doc), Ok(Some(13)));
        let mut project: crate::Project = serde_json::from_value(doc).unwrap();
        let layer = &mut project.compositions[0].layers[0];
        assert!(layer.transition_in.is_none() && layer.transition_out.is_none());
        layer.transition_out = Some(crate::Transition::new(
            crate::TransitionKind::SlideLeft,
            crate::Time::from_millis(400),
        ));
        let back: crate::Project =
            serde_json::from_value(serde_json::to_value(&project).unwrap()).unwrap();
        assert_eq!(
            back.compositions[0].layers[0],
            project.compositions[0].layers[0]
        );
    }

    #[test]
    fn a_version_16_span_color_opens_as_its_hex_and_saves_unchanged() {
        let mut doc = serde_json::json!({
            "schema_version": 16, "name": "t", "main": "main",
            "formats": [{"id": "f", "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "duration": "2s", "layers": [
                {"id": "t", "kind": "text", "text": "Hello", "size": 80,
                 "spans": [{"match": "Hell", "color": "#ff0000"}]}
            ]}]
        });
        assert_eq!(migrate(&mut doc).unwrap(), Some(16));
        let project: crate::Project = serde_json::from_value(doc).unwrap();
        let saved = serde_json::to_value(&project).unwrap();
        assert_eq!(
            saved["compositions"][0]["layers"][0]["spans"][0]["color"],
            "#ff0000"
        );
    }

    #[test]
    fn a_version_14_brand_font_opens_without_a_size_and_keeps_one_once_given() {
        let mut doc = json!({
            "schema_version": 14, "name": "t", "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "brand": {"fonts": [{"id": "heading", "family": "Inter", "weight": 700}]},
            "compositions": [{"id": "main", "duration": "2s"}]
        });
        assert_eq!(migrate(&mut doc), Ok(Some(14)));
        let mut project: crate::Project = serde_json::from_value(doc).unwrap();
        assert_eq!(project.brand.fonts[0].size, None);
        project.brand.fonts[0].size = Some(120.0);
        let back: crate::Project =
            serde_json::from_value(serde_json::to_value(&project).unwrap()).unwrap();
        assert_eq!(back.brand, project.brand);
    }

    #[test]
    fn a_version_7_document_opens_with_its_compositions_its_own() {
        let mut doc = json!({
            "schema_version": 7, "name": "t", "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "duration": "2s"}]
        });
        assert_eq!(migrate(&mut doc), Ok(Some(7)));
        let project: crate::Project = serde_json::from_value(doc).unwrap();
        assert!(project.validate(crate::Brand::empty()).is_empty());
        assert!(project.main_composition().unwrap().component.is_none());
    }

    #[test]
    fn a_version_9_document_opens_with_its_sound_at_its_pitch() {
        let mut doc = json!({
            "schema_version": 9, "name": "t", "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "assets": [{"id": "voice", "name": "voice", "path": "voice.m4a", "kind": "audio"}],
            "compositions": [{"id": "main", "duration": "2s", "layers": [
                {"id": "voice", "kind": "audio", "asset": "voice"}
            ]}]
        });
        assert_eq!(migrate(&mut doc), Ok(Some(9)));
        let project: crate::Project = serde_json::from_value(doc).unwrap();
        let layer = &project.main_composition().unwrap().layers[0];
        assert_eq!(layer.clip().unwrap().pitch, 0.0);
    }

    #[test]
    fn a_version_10_document_opens_with_its_paints_normal() {
        let mut doc = json!({
            "schema_version": 10, "name": "t", "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "duration": "2s", "layers": [
                {"id": "box", "kind": "shape", "shape": {"type": "rect", "size": [10, 10]},
                 "fills": [{"type": "solid", "color": "#ff0000"}]}
            ]}]
        });
        assert_eq!(migrate(&mut doc), Ok(Some(10)));
        let project: crate::Project = serde_json::from_value(doc).unwrap();
        let crate::LayerKind::Shape(s) = &project.main_composition().unwrap().layers[0].kind else {
            panic!("a shape")
        };
        assert!(s.fills[0].blend.is_normal());
    }

    #[test]
    fn a_version_11_document_opens_with_its_effects_on_the_canvas() {
        let mut doc = json!({
            "schema_version": 11, "name": "t", "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "compositions": [{"id": "main", "duration": "2s", "layers": [
                {"id": "box", "kind": "shape", "shape": {"type": "rect", "size": [10, 10]},
                 "effects": [{"type": "grain"}]}
            ]}]
        });
        assert_eq!(migrate(&mut doc), Ok(Some(11)));
        let project: crate::Project = serde_json::from_value(doc).unwrap();
        let layer = &project.main_composition().unwrap().layers[0];
        assert_eq!(layer.effects[0].space, crate::EffectSpace::Canvas);
    }

    #[test]
    fn a_version_12_document_opens_with_its_precomps_isolated() {
        let mut doc = json!({
            "schema_version": 12, "name": "t", "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "compositions": [
                {"id": "main", "duration": "2s", "layers": [
                    {"id": "group", "kind": "precomp", "comp": "inner"}]},
                {"id": "inner", "duration": "2s", "layers": []}
            ]
        });
        assert_eq!(migrate(&mut doc), Ok(Some(12)));
        let project: crate::Project = serde_json::from_value(doc).unwrap();
        assert!(
            project.main_composition().unwrap().layers[0]
                .blend
                .is_normal()
        );
    }

    #[test]
    fn a_failing_step_reports_its_version() {
        let mut doc = json!({"schema_version": 1});
        assert_eq!(
            migrate_with(&mut doc, STEPS),
            Err(MigrateError::Failed {
                from: 1,
                message: "no title".into()
            })
        );
    }
}
