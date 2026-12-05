use std::path::PathBuf;

use motioon_model::*;
use serde_json::json;

fn temp_copy() -> PathBuf {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/project.json");
    // Parallel tests must not share a folder.
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("motioon-session-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(src, dir.join("project.json")).unwrap();
    dir
}

fn set(layer: &str, path: &str, value: serde_json::Value) -> Command {
    Command::SetLayerValue {
        layer: layer.into(),
        path: path.into(),
        value,
    }
}

#[test]
fn an_edit_is_saved_and_bumps_the_revision_without_counting_as_an_outside_change() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    let r0 = s.revision();
    s.execute("Text", vec![set("title", "text", json!("Hi"))])
        .unwrap();
    assert!(s.revision() > r0);
    let on_disk = Project::load(&dir, None).unwrap();
    assert_eq!(&on_disk, s.project());
    // Our own save must not count as an external change.
    assert!(!s.refresh().unwrap());
}

#[test]
fn a_checked_batch_names_the_failing_command_or_the_invalid_result() {
    let dir = temp_copy();
    let s = Session::open(&dir).unwrap();
    let err = s
        .check(&[
            set("title", "text", json!("ok")),
            set("missing", "text", json!("x")),
        ])
        .unwrap_err();
    assert_eq!(err.index, Some(1));
    let err = s
        .check(&[
            set("title", "parent", json!("subtitle")),
            set("subtitle", "parent", json!("title")),
        ])
        .unwrap_err();
    assert_eq!(err.index, None);
    assert!(err.message.contains("cycle"), "{}", err.message);
}

#[test]
fn preview_then_commit_is_one_undo_step() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    let original = s.project().clone();
    for x in [100, 200, 300] {
        s.preview(vec![set("cta", "transform.position", json!([x, 1660]))])
            .unwrap();
    }
    assert!(s.is_previewing());
    // The preview is not written to disk.
    assert_eq!(Project::load(&dir, None).unwrap(), original);
    s.execute(
        "Move",
        vec![set("cta", "transform.position", json!([300, 1660]))],
    )
    .unwrap();
    assert!(!s.is_previewing());
    assert_eq!(s.undo().unwrap().as_deref(), Some("Move"));
    assert_eq!(s.project(), &original);
    assert!(!s.can_undo());
}

#[test]
fn ending_a_preview_restores_the_document() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    let original = s.project().clone();
    s.preview(vec![set("title", "text", json!("temporary"))])
        .unwrap();
    assert_ne!(s.project(), &original);
    s.end_preview();
    assert_eq!(s.project(), &original);
}

#[test]
fn external_change_reloads_as_an_undo_step() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    let original = s.project().clone();
    s.execute("Text", vec![set("title", "text", json!("A"))])
        .unwrap();
    let ours = s.project().clone();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut p = Project::load(&dir, None).unwrap();
    p.name = "external".into();
    p.save(&dir).unwrap();
    assert!(s.refresh().unwrap());
    assert_eq!(s.project().name, "external");

    // The reload is one step; the history before it still works.
    assert_eq!(s.undo().unwrap().as_deref(), Some("External change"));
    assert_eq!(s.project(), &ours);
    assert_eq!(Project::load(&dir, None).unwrap(), ours);
    assert_eq!(s.undo().unwrap().as_deref(), Some("Text"));
    assert_eq!(s.project(), &original);
    s.redo().unwrap();
    s.redo().unwrap();
    assert_eq!(s.project().name, "external");
    assert!(!s.can_redo());
}

#[test]
fn a_document_on_disk_that_does_not_read_is_said_until_it_is_read_or_saved_over() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    let good = std::fs::read_to_string(dir.join("project.json")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(dir.join("project.json"), "{ half written").unwrap();
    assert!(s.refresh().is_err());
    assert!(
        s.load_error()
            .is_some_and(|e| e.contains("could not parse"))
    );
    // The file is not read again until it changes, and the error stays meanwhile.
    assert!(!s.refresh().unwrap());
    assert!(s.load_error().is_some());
    // Fixed on disk: read, and no longer said.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(dir.join("project.json"), &good).unwrap();
    s.refresh().unwrap();
    assert_eq!(s.load_error(), None);
    // Broken again, then this session saves: the file is the document again, and what could
    // not be read is kept beside it, not written over.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(dir.join("project.json"), "{ half written").unwrap();
    assert!(s.refresh().is_err());
    s.execute("Text", vec![set("title", "text", json!("Hi"))])
        .unwrap();
    assert_eq!(s.load_error(), None);
    assert_eq!(Project::load(&dir, None).unwrap(), *s.project());
    assert_eq!(
        std::fs::read_to_string(dir.join("project.unreadable.json")).unwrap(),
        "{ half written"
    );
}

#[test]
fn an_earlier_document_is_restored_as_one_step_that_can_be_undone() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    let original = s.project().clone();
    s.execute("A", vec![set("title", "text", json!("A"))])
        .unwrap();
    s.execute("B", vec![set("title", "text", json!("B"))])
        .unwrap();
    let changed = s.project().clone();
    s.restore("Undo: the agent's turn", original.clone());
    assert_eq!(s.project(), &original);
    assert_eq!(Project::load(&dir, None).unwrap(), original);
    assert_eq!(s.undo().unwrap().as_deref(), Some("Undo: the agent's turn"));
    assert_eq!(s.project(), &changed);
    // The same document again is not a step.
    let depth = s.undo_depth();
    s.restore("Again", changed);
    assert_eq!(s.undo_depth(), depth);
}

#[test]
fn rewriting_the_same_document_is_not_a_change() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    s.execute("Text", vec![set("title", "text", json!("A"))])
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    Project::load(&dir, None).unwrap().save(&dir).unwrap();
    let revision = s.revision();
    assert!(!s.refresh().unwrap());
    assert_eq!(s.revision(), revision);
    assert_eq!(s.undo_label(), Some("Text"));
}

#[test]
fn failed_save_is_reported_and_retried() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    assert!(s.save_error().is_none());

    // The bundle disappears (moved, unmounted): the change stays in memory.
    let moved = dir.with_extension("moved");
    let _ = std::fs::remove_dir_all(&moved);
    std::fs::rename(&dir, &moved).unwrap();
    s.execute("Text", vec![set("title", "text", json!("A"))])
        .unwrap();
    assert!(s.save_error().is_some());
    assert!(!s.retry_save());

    // It comes back: the retry writes the document, including the unsaved change.
    std::fs::rename(&moved, &dir).unwrap();
    assert!(s.retry_save());
    assert!(s.save_error().is_none());
    assert_eq!(&Project::load(&dir, None).unwrap(), s.project());
}

#[test]
fn deleted_file_is_written_again() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    std::fs::remove_file(dir.join("project.json")).unwrap();
    assert!(!s.refresh().unwrap());
    assert!(s.save_error().is_some());
    assert!(s.retry_save());
    assert_eq!(&Project::load(&dir, None).unwrap(), s.project());
    assert!(!s.refresh().unwrap());
}

#[test]
fn save_leaves_no_temporary_files() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    s.execute("Text", vec![set("title", "text", json!("A"))])
        .unwrap();
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["project.json"]);
}

#[test]
fn newer_documents_are_refused_with_a_clear_message() {
    let dir = temp_copy();
    let file = dir.join("project.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    doc["schema_version"] = json!(SCHEMA_VERSION + 1);
    std::fs::write(&file, doc.to_string()).unwrap();
    let err = Project::load(&dir, None).unwrap_err();
    assert!(matches!(err, LoadError::Migrate { .. }));
    assert!(err.to_string().contains("newer motioon"), "{err}");
}

#[test]
fn group_merges_changes_into_one_undo_step() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    let original = s.project().clone();
    s.begin_group("AI: change title");
    s.execute("op 1", vec![set("title", "text", json!("A"))])
        .unwrap();
    s.execute("op 2", vec![set("title", "size", json!(80))])
        .unwrap();
    s.end_group();
    s.execute(
        "User",
        vec![set("cta", "transform.position", json!([1, 2]))],
    )
    .unwrap();

    assert_eq!(s.undo().unwrap().as_deref(), Some("User"));
    assert_eq!(s.undo().unwrap().as_deref(), Some("AI: change title"));
    assert_eq!(s.project(), &original);
    assert!(!s.can_undo());
}

#[test]
fn undo_inside_group_starts_a_new_step() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    s.begin_group("AI");
    s.execute("op 1", vec![set("title", "text", json!("A"))])
        .unwrap();
    s.undo().unwrap();
    s.execute("op 2", vec![set("title", "text", json!("B"))])
        .unwrap();
    s.end_group();
    // The second change must not be merged into the undone first step; it gets its own step.
    assert_eq!(s.undo().unwrap().as_deref(), Some("AI"));
    assert!(!s.can_undo());
}

#[test]
fn format_parent_changes_preserve_history_and_reject_invalid_graphs_atomically() {
    let dir = temp_copy();
    let mut session = Session::open(&dir).unwrap();
    let parent = |layer: &str, value| Command::SetOverride {
        format: "1x1".into(),
        layer: layer.into(),
        path: "parent".into(),
        value,
    };
    let before = session.project().clone();
    session
        .execute("Format parent", vec![parent("title", json!("accent"))])
        .unwrap();
    let changed = session.project().clone();
    let effective = changed.apply_overrides(&"1x1".into()).0;
    assert_eq!(
        effective
            .main_composition()
            .unwrap()
            .layer(&"title".into())
            .unwrap()
            .parent,
        Some("accent".into())
    );
    session.undo().unwrap();
    assert_eq!(session.project(), &before);
    session.redo().unwrap();
    assert_eq!(session.project(), &changed);
    session.undo().unwrap();
    let bytes = std::fs::read(dir.join("project.json")).unwrap();
    let revision = session.revision();
    for commands in [
        vec![parent("title", json!("title"))],
        vec![parent("card", json!("title"))],
        vec![parent("title", json!("media-poster"))],
        vec![parent("title", json!("missing"))],
        vec![
            parent("glow", json!("spinner")),
            parent("spinner", json!("glow")),
        ],
    ] {
        let mut batch = vec![set("title", "text", json!("must not be saved"))];
        batch.extend(commands);
        assert!(session.execute("Invalid parent", batch).is_err());
        assert_eq!(session.project(), &before);
        assert_eq!(std::fs::read(dir.join("project.json")).unwrap(), bytes);
        assert_eq!(session.revision(), revision);
        assert!(session.can_redo());
    }
}

#[test]
fn removing_a_format_parent_cannot_restore_a_cyclic_base_parent() {
    let dir = temp_copy();
    let mut session = Session::open(&dir).unwrap();
    let parent = |layer: &str, value| Command::SetOverride {
        format: "1x1".into(),
        layer: layer.into(),
        path: "parent".into(),
        value,
    };
    session
        .execute(
            "Format hierarchy",
            vec![
                parent("title", json!("glow")),
                parent("card", json!("title")),
            ],
        )
        .unwrap();
    let before = session.project().clone();
    let bytes = std::fs::read(dir.join("project.json")).unwrap();
    let error = session
        .execute(
            "Remove parent override",
            vec![parent("title", serde_json::Value::Null)],
        )
        .unwrap_err();
    assert!(error.to_string().contains("cycle"), "{error}");
    assert_eq!(session.project(), &before);
    assert_eq!(std::fs::read(dir.join("project.json")).unwrap(), bytes);
    assert_eq!(session.undo().unwrap().as_deref(), Some("Format hierarchy"));
    session.redo().unwrap();
    assert_eq!(session.project(), &before);
}

#[test]
fn validation_checks_the_combined_format_parent_graph() {
    let dir = temp_copy();
    let mut project = Project::load(&dir, None).unwrap();
    project.formats[1].overrides.extend([
        Override {
            layer: "glow".into(),
            path: "parent".into(),
            value: json!("spinner"),
        },
        Override {
            layer: "spinner".into(),
            path: "parent".into(),
            value: json!("glow"),
        },
    ]);
    assert!(
        project
            .validate(motioon_model::Brand::empty())
            .iter()
            .any(|issue| issue.to_string().contains("cycle"))
    );
}

#[test]
fn format_reparenting_validates_the_completed_batch_and_undo() {
    let dir = temp_copy();
    let mut session = Session::open(&dir).unwrap();
    // Undo restores removed overrides in reverse command order, and the order of overrides
    // on different paths means nothing, so projects are compared with their overrides sorted.
    let ordered = |project: &Project| {
        let mut project = project.clone();
        for format in &mut project.formats {
            format
                .overrides
                .sort_by(|a, b| (&a.layer, &a.path).cmp(&(&b.layer, &b.path)));
        }
        project
    };
    let effective_parent = |project: &Project, id: &str| {
        let effective = project
            .for_format(&"1x1".into(), motioon_model::Brand::empty())
            .0;
        let (comp, index) = effective.find_layer(&id.into()).unwrap();
        comp.layers[index].parent.clone()
    };
    let parent = |layer: &str, value| Command::SetOverride {
        format: "1x1".into(),
        layer: layer.into(),
        path: "parent".into(),
        value,
    };
    session
        .execute(
            "Initial hierarchy",
            vec![
                parent("title", json!("glow")),
                parent("card", json!("title")),
            ],
        )
        .unwrap();
    let before = session.project().clone();
    // The first command alone would restore title -> card -> title. The second removes
    // that cycle; validation and history belong to the complete operation.
    session
        .execute(
            "Reparent both",
            vec![
                parent("title", serde_json::Value::Null),
                parent("card", serde_json::Value::Null),
            ],
        )
        .unwrap();
    let after = session.project().clone();
    assert!(after.validate(motioon_model::Brand::empty()).is_empty());
    session.undo().unwrap();
    assert_eq!(
        effective_parent(session.project(), "title"),
        Some("glow".into())
    );
    assert_eq!(
        effective_parent(session.project(), "card"),
        Some("title".into())
    );
    assert_eq!(ordered(session.project()), ordered(&before));
    session.redo().unwrap();
    assert_eq!(
        effective_parent(session.project(), "title"),
        Some("card".into())
    );
    assert_eq!(effective_parent(session.project(), "card"), None);
    assert_eq!(ordered(session.project()), ordered(&after));
}

#[test]
fn an_edit_setting_an_effect_value_outside_its_range_is_refused_and_one_on_disk_still_loads() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    let err = s
        .execute(
            "Vignette",
            vec![set("fx-bg", "effects.0.softness", json!(0))],
        )
        .unwrap_err();
    assert!(
        err.to_string().contains("softness is 0 (it takes 0.01..1)"),
        "{err}"
    );
    s.execute(
        "Vignette",
        vec![set("fx-bg", "effects.0.softness", json!(0.2))],
    )
    .unwrap();

    // Written outside the editor: it opens, and an unrelated edit is not refused for it.
    let file = dir.join("project.json");
    let text = std::fs::read_to_string(&file)
        .unwrap()
        .replace("\"softness\": 0.2", "\"softness\": 0.0");
    assert!(text.contains("\"softness\": 0.0"));
    std::fs::write(&file, text).unwrap();
    let mut s = Session::open(&dir).unwrap();
    s.execute("Text", vec![set("title", "text", json!("A"))])
        .unwrap();
}

#[test]
fn an_edit_adding_an_undamped_spring_is_refused_and_one_on_disk_still_loads() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    let err = s
        .execute(
            "Ease",
            vec![set(
                "glow",
                "transform.scale.keyframes.0.ease",
                json!("spring(1, 60, 0)"),
            )],
        )
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("compositions[main].layers[glow].transform.scale.keyframes[0].ease")
            && err.contains("would play as linear"),
        "{err}"
    );
    s.execute(
        "Ease",
        vec![set(
            "glow",
            "transform.scale.keyframes.0.ease",
            json!("spring(1, 60, 4)"),
        )],
    )
    .unwrap();

    // Written outside the editor: it opens, and edits are not refused for it, even one that
    // carries the same spring elsewhere.
    let file = dir.join("project.json");
    let text = std::fs::read_to_string(&file)
        .unwrap()
        .replace("spring(1, 60, 4)", "spring(1, 60, 0)");
    std::fs::write(&file, text).unwrap();
    let mut s = Session::open(&dir).unwrap();
    s.execute("Text", vec![set("title", "text", json!("A"))])
        .unwrap();
    s.execute(
        "Ease",
        vec![set(
            "glow",
            "transform.scale.keyframes.0.ease",
            json!("spring(1, 60, 0)"),
        )],
    )
    .unwrap();
}
