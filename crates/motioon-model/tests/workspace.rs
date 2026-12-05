use std::path::PathBuf;

use motioon_model::workspace::{self, WorkspaceCommand, WorkspaceInfo};
use motioon_model::*;

fn temp_dir() -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("motioon-workspace-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn acme() -> PathBuf {
    let info = WorkspaceInfo {
        name: "Acme".into(),
        links: vec!["https://acme.example".into()],
        ..Default::default()
    };
    workspace::create(&temp_dir().join("Acme"), info).unwrap()
}

fn color(id: &str, hex: &str) -> BrandColor {
    BrandColor {
        id: id.into(),
        name: String::new(),
        value: hex.parse().unwrap(),
    }
}

fn design(colors: Vec<BrandColor>) -> WorkspaceCommand {
    let fonts = vec![BrandFont {
        id: "heading".into(),
        family: "Inter".into(),
        weight: 700.0,
        italic: false,
        size: None,
    }];
    WorkspaceCommand::SetDesignSystem {
        brand: Brand { colors, fonts },
    }
}

#[test]
fn a_new_workspace_has_its_folders_and_a_project_inside_finds_it() {
    let dir = acme();
    assert_eq!(dir.extension().unwrap(), "motioonspace");
    for folder in ["media", "components", "skills", "projects"] {
        assert!(dir.join(folder).is_dir(), "{folder}/");
    }
    let project =
        workspace::create_project(&dir, "Launch teaser!", &["9x16".into()], 12.0, "# Teaser\n")
            .unwrap();
    assert!(project.ends_with("projects/launch-teaser.motioon"));
    assert_eq!(
        workspace::find(&project),
        Some(std::fs::canonicalize(&dir).unwrap())
    );
    let p = Loaded::open(&project).unwrap().project;
    assert_eq!(p.formats[0].width, 1080);
    assert_eq!(
        p.main_composition().unwrap().duration,
        Time::from_secs_f64(12.0)
    );
    assert_eq!(p.storyboard, "# Teaser\n");
    assert_eq!(workspace::projects(&dir), vec![project.clone()]);

    let err = workspace::create_project(&dir, "Launch teaser", &[], 5.0, "").unwrap_err();
    assert!(err.contains("already a project"), "{err}");
    let err = workspace::create_project(&dir, "Other", &["21x9".into()], 5.0, "").unwrap_err();
    assert!(err.contains("Options: 9x16, 4x5, 1x1, 16x9, 4x3"), "{err}");
    // Any format preset will do, named as the preset is.
    let classic = workspace::create_project(&dir, "Classic", &["4x3".into()], 5.0, "").unwrap();
    let p = Loaded::open(&classic).unwrap().project;
    assert_eq!(
        (p.formats[0].width, p.formats[0].name.as_str()),
        (1440, "Classic")
    );
}

#[test]
fn a_project_uses_the_workspace_brand_and_its_own_colors_win() {
    let dir = acme();
    let project = workspace::create_project(&dir, "Promo", &[], 5.0, "").unwrap();
    let mut s = Session::open(&project).unwrap();
    let before = s.revision();
    s.execute_workspace(
        "Design system",
        vec![design(vec![
            color("primary", "#ff0000"),
            color("ink", "#111111"),
        ])],
    )
    .unwrap();
    // What the project inherits changed: whoever shows it reads it again.
    assert_ne!(s.revision(), before);
    assert_eq!(
        s.project().lookup_var("brand.primary", s.inherited()),
        Some(VarValue::Color("#ff0000".parse().unwrap()))
    );

    let own = Brand {
        colors: vec![color("primary", "#00ff00")],
        fonts: vec![],
    };
    s.execute("Brand", vec![Command::SetBrand { brand: own }])
        .unwrap();
    let brand = s.project().effective_brand(s.inherited());
    assert_eq!(brand.colors.len(), 2);
    assert_eq!(
        s.project().lookup_var("brand.primary", s.inherited()),
        Some(VarValue::Color("#00ff00".parse().unwrap()))
    );
    assert_eq!(
        s.project().lookup_var("brand.ink", s.inherited()),
        Some(VarValue::Color("#111111".parse().unwrap()))
    );
    assert_eq!(brand.fonts[0].family, "Inter");

    // The design system is in workspace.json, not in the project.
    let json = std::fs::read_to_string(project.join("project.json")).unwrap();
    assert!(!json.contains("#111111"));
    assert!(
        std::fs::read_to_string(dir.join("workspace.json"))
            .unwrap()
            .contains("#111111")
    );
    // And loading the project again finds it.
    assert_eq!(Loaded::open(&project).unwrap().inherited().colors.len(), 2);
}

#[test]
fn undo_goes_back_through_project_and_workspace_changes_in_order() {
    let dir = acme();
    let project = workspace::create_project(&dir, "Promo", &[], 5.0, "").unwrap();
    let mut s = Session::open(&project).unwrap();
    s.execute(
        "Storyboard",
        vec![Command::SetStoryboard {
            text: "# One\n".into(),
        }],
    )
    .unwrap();
    s.execute_workspace(
        "Design system",
        vec![design(vec![color("primary", "#ff0000")])],
    )
    .unwrap();
    s.execute(
        "Storyboard",
        vec![Command::SetStoryboard {
            text: "# Two\n".into(),
        }],
    )
    .unwrap();

    assert_eq!(s.undo().unwrap().as_deref(), Some("Storyboard"));
    assert_eq!(s.project().storyboard, "# One\n");
    assert_eq!(s.undo().unwrap().as_deref(), Some("Design system"));
    assert!(s.inherited().is_empty());
    assert!(
        !std::fs::read_to_string(dir.join("workspace.json"))
            .unwrap()
            .contains("ff0000")
    );
    assert_eq!(s.undo().unwrap().as_deref(), Some("Storyboard"));
    assert!(!s.can_undo());

    assert_eq!(s.redo().unwrap().as_deref(), Some("Storyboard"));
    assert_eq!(s.redo().unwrap().as_deref(), Some("Design system"));
    assert_eq!(s.inherited().colors.len(), 1);
}

#[test]
fn a_workspace_changed_outside_is_reloaded_into_the_open_project() {
    let dir = acme();
    let project = workspace::create_project(&dir, "Promo", &[], 5.0, "").unwrap();
    let mut s = Session::open(&project).unwrap();
    assert!(!s.refresh().unwrap());

    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut other = workspace::WorkspaceSession::open(&dir).unwrap();
    other
        .execute(
            "Guidelines",
            vec![WorkspaceCommand::SetGuidelines {
                text: "Never shout.\n".into(),
            }],
        )
        .unwrap();
    other
        .execute(
            "Design system",
            vec![design(vec![color("primary", "#0000ff")])],
        )
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("guidelines.md")).unwrap(),
        "Never shout.\n"
    );

    let before = s.revision();
    assert!(s.refresh().unwrap());
    assert_ne!(s.revision(), before);
    assert_eq!(
        s.workspace().unwrap().workspace().guidelines,
        "Never shout.\n"
    );
    assert_eq!(
        s.project().lookup_var("brand.primary", s.inherited()),
        Some(VarValue::Color("#0000ff".parse().unwrap()))
    );
    assert_eq!(s.undo().unwrap().as_deref(), Some("External change"));
    assert!(s.inherited().is_empty());
}

#[test]
fn a_workspace_change_that_would_break_it_is_refused() {
    let dir = acme();
    let mut ws = workspace::WorkspaceSession::open(&dir).unwrap();
    let info = WorkspaceInfo {
        name: " ".into(),
        ..Default::default()
    };
    let err = ws
        .execute("Info", vec![WorkspaceCommand::SetInfo { info }])
        .unwrap_err();
    assert!(
        err.contains("needs a name") && err.contains("Nothing was changed"),
        "{err}"
    );
    let err = ws
        .execute(
            "Design",
            vec![design(vec![color("a", "#000000"), color("a", "#ffffff")])],
        )
        .unwrap_err();
    assert!(err.contains("there twice"), "{err}");
    assert_eq!(ws.workspace().name, "Acme");
    assert!(!ws.can_undo());
}

#[test]
fn nonfinite_font_weights_cannot_corrupt_the_saved_workspace() {
    let dir = acme();
    let mut ws = workspace::WorkspaceSession::open(&dir).unwrap();
    ws.execute("Design", vec![design(vec![])]).unwrap();
    let bytes = std::fs::read(dir.join("workspace.json")).unwrap();
    let revision = ws.revision();
    for weight in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut brand = ws.workspace().design_system.clone();
        brand.fonts[0].weight = weight;
        let mut info = ws.workspace().info();
        info.name = "Changed alongside invalid weight".into();
        let err = ws
            .execute(
                "Invalid weight",
                vec![
                    WorkspaceCommand::SetInfo { info },
                    WorkspaceCommand::SetDesignSystem { brand },
                ],
            )
            .unwrap_err();
        assert!(
            err.contains("heading")
                && err.contains("finite number")
                && err.contains("Nothing was changed"),
            "{err}"
        );
        assert_eq!(std::fs::read(dir.join("workspace.json")).unwrap(), bytes);
        assert_eq!(ws.workspace().name, "Acme");
        assert_eq!(ws.workspace().design_system.fonts[0].weight, 700.0);
        assert_eq!(ws.revision(), revision);
        assert_eq!(ws.undo_label(), Some("Design"));
    }
    assert_eq!(
        workspace::Workspace::load(&dir)
            .unwrap()
            .design_system
            .fonts[0]
            .weight,
        700.0
    );
}

#[test]
fn nonfinite_loudness_cannot_silently_clear_the_saved_value() {
    let dir = acme();
    let mut ws = workspace::WorkspaceSession::open(&dir).unwrap();
    let sound = workspace::Sound {
        loudness: Some(-14.0),
        ..Default::default()
    };
    ws.execute("Sound", vec![WorkspaceCommand::SetSound { sound }])
        .unwrap();
    let bytes = std::fs::read(dir.join("workspace.json")).unwrap();
    let revision = ws.revision();
    for loudness in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let sound = workspace::Sound {
            loudness: Some(loudness),
            ..Default::default()
        };
        let err = ws
            .execute(
                "Invalid loudness",
                vec![WorkspaceCommand::SetSound { sound }],
            )
            .unwrap_err();
        assert!(
            err.contains("loudness")
                && err.contains("finite number")
                && err.contains("Nothing was changed"),
            "{err}"
        );
        assert_eq!(std::fs::read(dir.join("workspace.json")).unwrap(), bytes);
        assert_eq!(ws.workspace().sound.loudness, Some(-14.0));
        assert_eq!(ws.revision(), revision);
        assert_eq!(ws.undo_label(), Some("Sound"));
    }
    assert_eq!(
        workspace::Workspace::load(&dir).unwrap().sound.loudness,
        Some(-14.0)
    );
}

#[test]
fn a_project_outside_a_workspace_keeps_its_own_brand() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/project.json");
    let dir = temp_dir().join("solo.motioon");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(src, dir.join("project.json")).unwrap();
    let mut s = Session::open(&dir).unwrap();
    assert!(s.workspace().is_none());
    assert!(s.inherited().is_empty());
    let err = s
        .execute_workspace("Design", vec![design(vec![])])
        .unwrap_err();
    assert!(err.contains("not in a workspace"), "{err}");
}

#[test]
fn components_and_skills_are_files_of_the_workspace_and_undone_like_the_rest() {
    let dir = acme();
    let mut ws = workspace::WorkspaceSession::open(&dir).unwrap();
    let lower = motioon_model::library::item("lower-third").unwrap();
    let skill = motioon_model::library::item("how-to").unwrap();
    let components = vec![workspace::Component {
        id: "lower-third".into(),
        name: "Lower third".into(),
        forked_from: Some(lower.tag()),
        doc: lower.text.into(),
        ..Default::default()
    }];
    let skills = vec![workspace::Skill {
        id: "how-to".into(),
        forked_from: Some(skill.tag()),
        text: skill.text.into(),
        generator: skill.generator.into(),
    }];
    ws.execute(
        "Fork",
        vec![
            WorkspaceCommand::SetComponents { components },
            WorkspaceCommand::SetSkills { skills },
        ],
    )
    .unwrap();
    assert!(dir.join("components/lower-third.json").is_file());
    assert!(
        std::fs::read_to_string(dir.join("skills/how-to/SKILL.md"))
            .unwrap()
            .contains("numbered steps")
    );
    // Its generator is written beside it, goes with it and comes back with an undo.
    assert!(dir.join("skills/how-to/generator.js").is_file());
    ws.execute(
        "Remove skill",
        vec![WorkspaceCommand::SetSkills { skills: vec![] }],
    )
    .unwrap();
    assert!(!dir.join("skills/how-to/generator.js").exists());
    ws.undo();
    assert!(dir.join("skills/how-to/generator.js").is_file());
    assert!(
        workspace::Workspace::load(&dir).unwrap().skills[0]
            .generator
            .contains("params.steps")
    );

    // A skill written by hand in its folder is one too.
    std::fs::create_dir_all(dir.join("skills/mine")).unwrap();
    std::fs::write(
        dir.join("skills/mine/SKILL.md"),
        "---\nname: mine\n---\n\nMy way.\n",
    )
    .unwrap();
    let w = workspace::Workspace::load(&dir).unwrap();
    assert_eq!(
        w.skills.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["how-to", "mine"]
    );
    assert_eq!(
        w.components[0].forked_from.as_deref(),
        Some("lower-third@1")
    );

    // Taken out: its file goes; undone: it comes back.
    ws.execute(
        "Remove",
        vec![WorkspaceCommand::SetComponents { components: vec![] }],
    )
    .unwrap();
    assert!(!dir.join("components/lower-third.json").exists());
    ws.undo();
    assert!(dir.join("components/lower-third.json").is_file());

    let bad = vec![workspace::Component {
        id: "Bad Id".into(),
        doc: "{}".into(),
        ..Default::default()
    }];
    let err = ws
        .execute(
            "Bad",
            vec![WorkspaceCommand::SetComponents { components: bad }],
        )
        .unwrap_err();
    assert!(err.contains("component id 'Bad Id'"), "{err}");
}

#[test]
fn a_failed_package_upgrade_keeps_the_legacy_component_and_history() {
    let dir = acme();
    let mut ws = workspace::WorkspaceSession::open(&dir).unwrap();
    let legacy = workspace::Component {
        id: "lower-third".into(),
        name: "Lower third".into(),
        doc: library::item("lower-third").unwrap().text.into(),
        ..Default::default()
    };
    ws.execute(
        "Save legacy",
        vec![WorkspaceCommand::SetComponents {
            components: vec![legacy.clone()],
        }],
    )
    .unwrap();
    let revision = ws.revision();
    let root = component_package::root(&dir, &legacy.id);
    std::fs::create_dir_all(root.join("project.json")).unwrap();
    let packaged = workspace::Component {
        packaged: true,
        ..legacy.clone()
    };
    let upgrade = || WorkspaceCommand::SetComponents {
        components: vec![packaged.clone()],
    };
    assert!(ws.execute("Upgrade", vec![upgrade()]).is_err());
    assert_eq!(ws.revision(), revision);
    assert_eq!(ws.undo_label(), Some("Save legacy"));
    assert_eq!(
        ws.workspace().components.as_slice(),
        std::slice::from_ref(&legacy)
    );
    assert_eq!(
        workspace::Workspace::load(&dir)
            .unwrap()
            .components
            .as_slice(),
        std::slice::from_ref(&legacy)
    );

    std::fs::remove_dir(root.join("project.json")).unwrap();
    ws.execute("Upgrade", vec![upgrade()]).unwrap();
    assert_eq!(
        workspace::Workspace::load(&dir).unwrap().components,
        [packaged]
    );
    assert!(!dir.join("components/lower-third.json").exists());
    ws.undo();
    assert_eq!(
        workspace::Workspace::load(&dir).unwrap().components,
        [legacy]
    );
}

#[test]
fn a_linked_package_design_edit_requires_detaching_the_instance() {
    let dir = acme();
    let project = workspace::create_project(&dir, "Promo", &[], 5.0, "").unwrap();
    let mut s = Session::open(&project).unwrap();
    let component = workspace::Component {
        id: "lower-third".into(),
        name: "Lower third".into(),
        doc: library::item("lower-third").unwrap().text.into(),
        packaged: true,
        ..Default::default()
    };
    s.execute_workspace(
        "Save",
        vec![WorkspaceCommand::SetComponents {
            components: vec![component.clone()],
        }],
    )
    .unwrap();
    let doc = workspace::read_component(&component).unwrap();
    let mut resolved = s.project().clone();
    let instance: CompId = component.id.as_str().into();
    let root = component_package::root(&dir, &component.id);
    component_package::materialize(
        (&mut resolved, s.inherited()),
        &doc,
        &component.id,
        &instance,
        &component.name,
        &Default::default(),
        (&root, &project),
    )
    .unwrap();
    let (commands, _) = component_package::insertion(
        s.project(),
        resolved,
        &instance,
        &component.name,
        &s.project().main,
        Time::ZERO,
    )
    .unwrap();
    s.execute("Insert", commands).unwrap();
    let duration = Time::from_secs_f64(7.0);
    let edit = || Command::SetCompValue {
        comp: instance.clone(),
        path: "duration".into(),
        value: serde_json::json!(duration),
    };
    let history = s.history_labels();
    let err = s.execute("Change duration", vec![edit()]).unwrap_err();
    assert!(err.message.contains("detach_component"), "{err}");
    assert_eq!(s.history_labels(), history);
    assert_ne!(
        s.project().composition(&instance).unwrap().duration,
        duration
    );

    s.execute(
        "Detach and edit",
        vec![
            Command::LinkComponent {
                comp: instance.clone(),
                component: None,
            },
            edit(),
        ],
    )
    .unwrap();
    assert_eq!(
        Loaded::open(&project)
            .unwrap()
            .project
            .composition(&instance)
            .unwrap()
            .duration,
        duration
    );
}

#[test]
fn a_component_shows_live_in_its_projects_until_detached() {
    let dir = acme();
    let project = workspace::create_project(&dir, "Promo", &[], 5.0, "").unwrap();
    let mut s = Session::open(&project).unwrap();
    let lower = motioon_model::library::item("lower-third").unwrap();
    let component = workspace::Component {
        id: "lower-third".into(),
        name: "Lower third".into(),
        doc: lower.text.into(),
        ..Default::default()
    };
    s.execute_workspace(
        "Fork",
        vec![WorkspaceCommand::SetComponents {
            components: vec![component.clone()],
        }],
    )
    .unwrap();
    let doc = workspace::read_component(&component).unwrap();
    let main = s.project().main.clone();
    let (commands, layer) = insert_component(
        s.project(),
        &doc,
        "lower-third",
        "Lower third",
        &main,
        Time::ZERO,
    )
    .unwrap();
    s.execute("Use", commands).unwrap();
    assert_eq!(layer.0, "lower-third");
    let linked = |s: &Session| {
        s.project()
            .composition(&"lower-third".into())
            .unwrap()
            .clone()
    };
    assert_eq!(linked(&s).component.as_deref(), Some("lower-third"));
    let first = linked(&s).layers[0].id.clone();
    assert!(first.0.starts_with("lower-third-"), "{first}");

    // The component changes in the workspace: the project follows.
    let mut changed = component.clone();
    let mut d: serde_json::Value = serde_json::from_str(&changed.doc).unwrap();
    d["compositions"][0]["duration"] = "7s".into();
    changed.doc = d.to_string();
    s.execute_workspace(
        "Longer",
        vec![WorkspaceCommand::SetComponents {
            components: vec![changed],
        }],
    )
    .unwrap();
    assert_eq!(linked(&s).duration, Time::from_secs_f64(7.0));
    // Opened again, it is still the component's.
    assert_eq!(
        Loaded::open(&project)
            .unwrap()
            .project
            .composition(&"lower-third".into())
            .unwrap()
            .duration,
        Time::from_secs_f64(7.0)
    );

    // A change inside it is refused, with what to do.
    let err = s
        .execute(
            "Move",
            vec![Command::SetLayerValue {
                layer: first.clone(),
                path: "opacity".into(),
                value: serde_json::json!(0.5),
            }],
        )
        .unwrap_err();
    assert!(
        err.message.contains("detach_component") && err.message.contains("Nothing was changed"),
        "{}",
        err.message
    );

    // Detached, it is the project's own: changed here, and the component no longer reaches it.
    s.execute(
        "Detach",
        vec![Command::LinkComponent {
            comp: "lower-third".into(),
            component: None,
        }],
    )
    .unwrap();
    s.execute(
        "Move",
        vec![Command::SetLayerValue {
            layer: first.clone(),
            path: "opacity".into(),
            value: serde_json::json!(0.5),
        }],
    )
    .unwrap();
    s.execute_workspace(
        "Shorter",
        vec![WorkspaceCommand::SetComponents {
            components: vec![component],
        }],
    )
    .unwrap();
    assert_eq!(linked(&s).duration, Time::from_secs_f64(7.0));

    // Undone back to before the detach, it follows the component again.
    s.undo().unwrap();
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!(linked(&s).component.as_deref(), Some("lower-third"));
    assert_eq!(linked(&s).duration, Time::from_secs_f64(7.0));
}

#[test]
fn a_description_the_app_wrote_stays_marked_through_a_save() {
    let item = workspace::MediaItem {
        file: "a.png".into(),
        kind: AssetKind::Image,
        description: "Looks like: sky.".into(),
        tags: vec!["sky".into()],
        width: 8,
        height: 8,
        duration: None,
        auto_described: true,
    };
    let json = serde_json::to_string(&item).unwrap();
    assert!(json.contains("\"auto_described\":true"), "{json}");
    let back: workspace::MediaItem = serde_json::from_str(&json).unwrap();
    assert!(back.auto_described);
    // One described by a person says nothing of it.
    let said = workspace::MediaItem {
        auto_described: false,
        ..item
    };
    assert!(
        !serde_json::to_string(&said)
            .unwrap()
            .contains("auto_described")
    );
}

#[test]
fn a_media_file_taken_out_comes_back_with_undo_and_the_logo_lets_it_go() {
    let dir = acme();
    let mut ws = workspace::WorkspaceSession::open(&dir).unwrap();
    std::fs::write(dir.join("media/mark.png"), b"not really a png").unwrap();
    let item = workspace::MediaItem {
        file: "mark.png".into(),
        kind: AssetKind::Image,
        description: String::new(),
        tags: Vec::new(),
        width: 64,
        height: 64,
        duration: None,
        auto_described: false,
    };
    ws.execute(
        "Add",
        vec![WorkspaceCommand::SetMedia { media: vec![item] }],
    )
    .unwrap();
    let logo = workspace::Logo {
        file: "mark.png".into(),
        on_dark: String::new(),
        clear_space: None,
    };
    ws.execute("Logo", vec![WorkspaceCommand::SetLogo { logo }])
        .unwrap();

    // Out of the list in one step, the logo with it; the file waits aside.
    let removed = ws.remove_media("Remove media", "mark.png").unwrap();
    assert!(removed.was_logo);
    removed.set_aside.unwrap();
    assert!(ws.workspace().media.is_empty() && ws.workspace().logo.file.is_empty());
    assert!(!dir.join("media/mark.png").exists());

    // Undo brings the record, the logo and the file back.
    ws.undo();
    assert_eq!(ws.workspace().media.len(), 1);
    assert_eq!(ws.workspace().logo.file, "mark.png");
    assert_eq!(
        std::fs::read(dir.join("media/mark.png")).unwrap(),
        b"not really a png"
    );

    // A file that is not there says what is.
    let err = ws.remove_media("Remove media", "nope.png").unwrap_err();
    assert!(err.contains("Options: mark.png"), "{err}");
}

#[test]
fn a_packaged_component_keeps_its_inherited_brand_bindings() {
    let dir = acme();
    let project = workspace::create_project(&dir, "Promo", &[], 5.0, "").unwrap();
    let mut session = Session::open(&project).unwrap();
    session
        .execute_workspace(
            "Design system",
            vec![WorkspaceCommand::SetDesignSystem {
                brand: Brand {
                    colors: vec![color("surface", "#20192c")],
                    ..Default::default()
                },
            }],
        )
        .unwrap();
    let card: Composition = serde_json::from_value(serde_json::json!({
        "id": "card", "duration": "3s", "background": {"var": "brand.surface"}
    }))
    .unwrap();
    session
        .execute(
            "Create card",
            vec![Command::AddComposition {
                composition: Box::new(card),
            }],
        )
        .unwrap();
    let root = component_package::root(&dir, "card");
    let packaged = component_package::package(
        session.project(),
        session.inherited(),
        &"card".into(),
        None,
        true,
        &project,
        &root,
    )
    .unwrap();
    assert!(packaged.validate(motioon_model::Brand::empty()).is_empty());
    assert_eq!(packaged.brand.colors, [color("surface", "#20192c")]);
    assert!(
        serde_json::to_string(&packaged)
            .unwrap()
            .contains("brand.surface")
    );
}

#[test]
fn a_projects_own_brand_replaces_the_workspaces_in_place_and_adds_after_it() {
    let workspace = Brand {
        colors: vec![color("primary", "#ff0000"), color("ink", "#111111")],
        fonts: vec![],
    };
    let own = Brand {
        colors: vec![color("accent", "#00ff00"), color("primary", "#0000ff")],
        fonts: vec![],
    };
    let ids: Vec<(String, String)> = own
        .over(&workspace)
        .colors
        .iter()
        .map(|c| (c.var_id(), c.value.to_string()))
        .collect();
    let want = [
        ("brand.primary", "#0000ff"),
        ("brand.ink", "#111111"),
        ("brand.accent", "#00ff00"),
    ];
    let want: Vec<(String, String)> = want
        .iter()
        .map(|(id, hex)| (id.to_string(), hex.parse::<Color>().unwrap().to_string()))
        .collect();
    assert_eq!(ids, want);
    assert_eq!(own.over(Brand::empty()), own);
    assert_eq!(VarRef::parse("brand.ink"), VarRef::Brand("ink"));
    assert_eq!(VarRef::parse("price"), VarRef::Variable("price"));
}

#[test]
fn a_project_whose_workspace_cannot_be_read_opens_on_its_own() {
    let dir = acme();
    let project = workspace::create_project(&dir, "Promo", &[], 5.0, "").unwrap();
    std::fs::write(dir.join("workspace.json"), "not json").unwrap();
    let loaded = Loaded::open(&project).unwrap();
    assert!(loaded.workspace.is_none());
    assert!(loaded.inherited().is_empty());
    let s = Session::open(&project).unwrap();
    assert!(s.workspace().is_none());
    assert!(s.inherited().is_empty());
}

#[test]
fn a_hand_placed_file_that_cannot_be_read_fails_the_load_and_is_not_removed() {
    let dir = acme();
    let not_utf8 = [0xff_u8, 0xfe, 0x00, 0x80];
    // A component, a skill and a skill's generator, each not in UTF-8.
    let component = dir.join("components/broken.json");
    std::fs::write(&component, not_utf8).unwrap();
    std::fs::create_dir_all(dir.join("skills/odd")).unwrap();
    let skill = dir.join("skills/odd/SKILL.md");
    std::fs::write(&skill, not_utf8).unwrap();
    let err = workspace::Workspace::load(&dir).unwrap_err();
    assert!(err.contains("broken"), "{err}");
    std::fs::remove_file(&component).unwrap();
    let err = workspace::Workspace::load(&dir).unwrap_err();
    assert!(err.contains("odd"), "{err}");
    std::fs::write(&skill, "# Odd\n").unwrap();
    let generator = dir.join("skills/odd/generator.js");
    std::fs::write(&generator, not_utf8).unwrap();
    let err = workspace::Workspace::load(&dir).unwrap_err();
    assert!(err.contains("generator.js"), "{err}");
    // Nothing was taken for gone: the files are all still there.
    assert!(skill.is_file() && generator.is_file());
    // A file that is really gone is still just gone.
    std::fs::remove_file(&generator).unwrap();
    let w = workspace::Workspace::load(&dir).unwrap();
    assert_eq!(
        w.skills.iter().find(|s| s.id == "odd").unwrap().generator,
        ""
    );
}

#[test]
fn saving_over_a_workspace_file_that_did_not_read_keeps_it_aside() {
    let dir = acme();
    let mut ws = workspace::WorkspaceSession::open(&dir).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(dir.join("workspace.json"), "{ half written").unwrap();
    assert!(ws.refresh().is_err());
    assert!(ws.load_error().is_some());
    let mut info = ws.workspace().info();
    info.name = "Acme Two".into();
    ws.execute("Info", vec![WorkspaceCommand::SetInfo { info }])
        .unwrap();
    assert_eq!(ws.load_error(), None);
    assert_eq!(workspace::Workspace::load(&dir).unwrap().name, "Acme Two");
    assert_eq!(
        std::fs::read_to_string(dir.join("workspace.unreadable.json")).unwrap(),
        "{ half written"
    );
}

#[test]
fn a_type_role_s_size_is_kept_by_the_workspace_and_a_bound_text_follows_it_in_every_format() {
    let dir = acme();
    let mut ws = workspace::WorkspaceSession::open(&dir).unwrap();
    let mut heading = BrandFont {
        id: "heading".into(),
        family: "Inter".into(),
        weight: 700.0,
        italic: false,
        size: Some(0.0),
    };
    let set = |f: &BrandFont| WorkspaceCommand::SetDesignSystem {
        brand: Brand {
            colors: Vec::new(),
            fonts: vec![f.clone()],
        },
    };
    // A size of nothing is refused with the range.
    let err = ws.execute("Design", vec![set(&heading)]).unwrap_err();
    assert!(err.contains("size 0 must be more than 0"), "{err}");
    heading.size = Some(96.0);
    ws.execute("Design", vec![set(&heading)]).unwrap();
    // Read back from disk, the size is there and the workspace is at the current version.
    let again = workspace::WorkspaceSession::open(&dir).unwrap();
    assert_eq!(again.workspace().design_system.fonts[0].size, Some(96.0));
    let text = std::fs::read_to_string(dir.join("workspace.json")).unwrap();
    assert!(
        text.contains(&format!(
            "\"schema_version\": {}",
            workspace::WORKSPACE_SCHEMA_VERSION
        )),
        "{text}"
    );

    // A text bound to it: 96 px at a 1080 px shorter side, two thirds of that at 720.
    let p: Project = serde_json::from_value(serde_json::json!({
        "schema_version": SCHEMA_VERSION, "main": "main",
        "formats": [{"id": "9x16", "width": 1080, "height": 1920},
            {"id": "small", "width": 720, "height": 1280}],
        "compositions": [{"id": "main", "duration": "2s", "layers": [
            {"id": "title", "kind": "text", "text": "Hi", "size": {"var": "brand.heading.size"}}
        ]}],
    }))
    .unwrap();
    let inherited = &again.workspace().design_system;
    assert!(
        p.validate(inherited).is_empty(),
        "{:?}",
        p.validate(inherited)
    );
    let size = |format: &str| {
        let (resolved, problems) = p.for_format(&format.into(), inherited);
        assert!(problems.is_empty(), "{problems:?}");
        let (c, i) = resolved.find_layer(&"title".into()).unwrap();
        match &c.layers[i].kind {
            LayerKind::Text(t) => t.size.sample(Time::ZERO),
            _ => unreachable!(),
        }
    };
    assert_eq!(size("9x16"), 96.0);
    assert_eq!(size("small"), 64.0);
    // Without a size the binding is refused by name.
    let issues = p.validate(Brand::empty());
    assert!(
        format!("{issues:?}").contains("brand type size named 'brand.heading.size'"),
        "{issues:?}"
    );
}

#[test]
fn a_workspace_from_a_newer_motioon_is_refused_rather_than_read_without_its_new_fields() {
    let dir = acme();
    let file = dir.join("workspace.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    doc["schema_version"] = serde_json::json!(workspace::WORKSPACE_SCHEMA_VERSION + 1);
    std::fs::write(&file, doc.to_string()).unwrap();
    let err = workspace::WorkspaceSession::open(&dir).err().unwrap();
    assert!(err.contains("made by a newer motioon"), "{err}");
}

#[test]
fn a_project_s_own_font_for_a_role_keeps_the_workspace_s_size_unless_it_has_one() {
    let font = |family: &str, size: Option<f64>| BrandFont {
        id: "heading".into(),
        family: family.into(),
        weight: 700.0,
        italic: false,
        size,
    };
    let workspace = Brand {
        colors: Vec::new(),
        fonts: vec![font("Inter", Some(110.0))],
    };
    let own = |size| Brand {
        colors: Vec::new(),
        fonts: vec![font("Figtree", size)],
    };
    let merged = own(None).over(&workspace);
    assert_eq!(
        (merged.fonts[0].family.as_str(), merged.fonts[0].size),
        ("Figtree", Some(110.0))
    );
    assert_eq!(own(Some(90.0)).over(&workspace).fonts[0].size, Some(90.0));
}

#[test]
fn a_logo_clear_space_saves_and_an_older_workspace_reads_without_one() {
    let mut w = motioon_model::workspace::Workspace::default();
    w.logo.file = "logo.png".into();
    w.logo.clear_space = Some(0.25);
    let text = serde_json::to_string(&w).unwrap();
    let back: motioon_model::workspace::Workspace = serde_json::from_str(&text).unwrap();
    assert_eq!(back.logo.clear_space, Some(0.25));
    // A version 3 workspace has no clear space: no rule.
    let old: motioon_model::workspace::Workspace = serde_json::from_str(
        r#"{"schema_version": 3, "name": "Acme", "logo": {"file": "logo.png"}}"#,
    )
    .unwrap();
    assert_eq!(old.logo.clear_space, None);
}
