//! The start window scenarios that need no editor window, no accessibility tree and no
//! measured frame, run headless (`start_window_tests`) through the same targets as the
//! scenarios, in a fraction of the time.

use std::path::PathBuf;
use std::time::Duration;

use gpui::TestAppContext;
use serde_json::{Value, json};

use crate::start_window_tests::{StartWindow, os, test_home};

#[gpui_kit::test]
fn a_click_on_the_open_conversation_does_not_reach_the_page_behind_it(cx: &mut TestAppContext) {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-occlude-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    let project = space.join("projects/promo.motioon");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon");
    motioon_model::bundle::copy_project(&fixture, &project).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("storyboard.md"),
        "# Promo\n\n## Card · 4 s\nThe card.\n",
    )
    .unwrap();
    let made = project.join("productions/20261113-090000");
    motioon_model::bundle::copy_project(&fixture, &made.join("edit.motioon")).unwrap();
    let record = json!({
        "id": "20261113-090000", "phase": "done", "started": 1, "finished": 2,
        "bundle": made.join("edit.motioon"),
        "formats": [{"id": "9x16", "label": "Instagram Story", "width": 1080, "height": 1920, "layout_issues": 0, "layout": "", "overrides": 0}],
        "agent": {"kind": "Claude", "tool_calls": 12}
    });
    std::fs::write(
        made.join("production.json"),
        serde_json::to_string_pretty(&record).unwrap(),
    )
    .unwrap();
    // A conversation kept for the project: a few lines, so it opens over the player.
    std::fs::create_dir_all(space.join("conversations")).unwrap();
    std::fs::write(
        space.join("conversations/1794500000-promo.json"),
        r#"[{"you": "Make it calmer"}, {"agent": "Slower fades, less text on the card.\n\nThe music is softer too.\n\nAnything else?"}]"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let ui = StartWindow::open_at(
        cx,
        home.as_ref(),
        &[("MOTIOON_DEBUG_OPENED", os(root.join("opened")))],
        (1080.0, 720.0),
    );
    ui.send(cx, "redraw");
    ui.send(cx, "target-click project:promo");
    ui.send(cx, "redraw");
    let start = ui.bounds(cx, "result-knob")[0];
    // The conversation opens over the player's time bar; a click on it stays there.
    ui.send(cx, "target-click bar-history");
    ui.send(cx, "redraw");
    let [sx, sy, sw, sh] = ui.bounds(cx, "result-scrub");
    let [bx, by, bw, bh] = ui.bounds(cx, "bar-sheet");
    let (x, y) = (sx + sw * 0.7, sy + sh / 2.);
    assert!(
        x > bx && x < bx + bw && y > by && y < by + bh,
        "the conversation is not over the time bar: {:?} {:?}",
        (x, y),
        (bx, by, bw, bh)
    );
    ui.send(cx, &format!("click {x} {y}"));
    ui.send(cx, "redraw");
    assert_eq!(
        ui.bounds(cx, "result-knob")[0],
        start,
        "the click went through the conversation to the time bar"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn a_media_file_is_removed_on_the_media_page_and_undone(cx: &mut TestAppContext) {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-mediarm-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    std::fs::create_dir_all(space.join("projects")).unwrap();
    std::fs::create_dir_all(space.join("media")).unwrap();
    let poster = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/assets/poster.png");
    std::fs::copy(&poster, space.join("media/mark.png")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme", "media": [{"file": "mark.png", "kind": "image", "width": 270, "height": 480}], "logo": {"file": "mark.png"}}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let ui = StartWindow::open_at(
        cx,
        home.as_ref(),
        &[
            ("MOTIOON_DEBUG_OPENED", os(root.join("opened"))),
            ("MOTIOON_DEBUG_PROMPT_ANSWER", os("0")),
        ],
        (1080.0, 720.0),
    );
    ui.send(cx, "redraw");
    let doc = || -> Value {
        serde_json::from_str(&std::fs::read_to_string(space.join("workspace.json")).unwrap())
            .unwrap()
    };

    // Opened and removed: out of the media, the logo with it, the file set aside.
    ui.send(cx, "target-click nav-media");
    ui.send(cx, "target-click ws-media:mark.png");
    // The panel's last button is below the fold, under the agent bar: scrolled to first.
    for _ in 0..3 {
        ui.send(cx, "wheel 700 400 -40");
    }
    ui.send(cx, "redraw");
    ui.send(cx, "target-click media-remove:mark.png");
    // The answer to the question comes back a moment later.
    for _ in 0..40 {
        ui.send(cx, "redraw");
        if doc()["media"].as_array().is_none_or(|m| m.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        doc()["media"].as_array().is_none_or(|m| m.is_empty()),
        "{}",
        doc()
    );
    assert!(
        doc()["logo"]["file"].as_str().is_none_or(str::is_empty),
        "{}",
        doc()
    );
    assert!(!space.join("media/mark.png").exists());

    // Undo on the page brings all of it back.
    ui.send(cx, "target-click ws-media-undo");
    assert_eq!(doc()["media"][0]["file"], "mark.png");
    assert_eq!(doc()["logo"]["file"], "mark.png");
    assert!(space.join("media/mark.png").is_file());
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn a_new_project_opens_on_the_storyboard_screen_not_the_editor(cx: &mut TestAppContext) {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-storyscreen-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    std::fs::create_dir_all(space.join("projects")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::create_dir_all(space.join("skills/how-to")).unwrap();
    std::fs::write(
        space.join("skills/how-to/SKILL.md"),
        "---\nname: how-to\ndescription: One task in steps.\n---\n\nSteps.\n",
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let opened = root.join("opened");
    let ui = StartWindow::open_at(
        cx,
        home.as_ref(),
        &[("MOTIOON_DEBUG_OPENED", os(&opened))],
        (1080.0, 720.0),
    );
    ui.send(cx, "redraw");

    // The workspace has no video yet: the bar makes the first, in 9:16 and 16:9.
    ui.send(cx, "target-click bar-input");
    ui.send(cx, "type Launch video");
    ui.send(cx, "target-click bar-send");
    let project = space.join("projects/launch-video.motioon");
    let doc = || -> Value {
        serde_json::from_str(&std::fs::read_to_string(project.join("project.json")).unwrap())
            .unwrap()
    };
    let sizes: Vec<(u64, u64)> = doc()["formats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["width"].as_u64().unwrap(), f["height"].as_u64().unwrap()))
        .collect();
    assert_eq!(sizes, vec![(1080, 1920), (1920, 1080)]);
    // The storyboard screen, in this window: the editor was not started.
    ui.bounds(cx, "project-brief");
    assert!(!opened.exists(), "the editor was started");

    // The whole storyboard written by hand.
    ui.send(cx, "target-click project-text");
    ui.send(cx, "target-click project-text-box");
    ui.send(cx, "type # Launch");
    ui.send(cx, "key enter");
    ui.send(cx, "key enter");
    ui.send(cx, "type ## Hook · 2 s");
    ui.send(cx, "key enter");
    ui.send(cx, "type A mug on a desk.");
    ui.send(cx, "target-click project-text-save");
    let story = std::fs::read_to_string(project.join("storyboard.md")).unwrap();
    assert!(story.contains("## Hook · 2 s\nA mug on a desk."), "{story}");

    // A scene card changed in place.
    ui.send(cx, "target-click scene:Hook");
    ui.send(cx, "key cmd-a");
    ui.send(cx, "type A cold brew on a desk at night.");
    ui.send(cx, "key enter");
    let story = std::fs::read_to_string(project.join("storyboard.md")).unwrap();
    assert!(
        story.contains("## Hook · 2 s\nA cold brew on a desk at night."),
        "{story}"
    );

    // The way of working, chosen on the brief: written into it, and taken out again.
    ui.send(cx, "target-click brief-skill:how-to");
    let story = std::fs::read_to_string(project.join("storyboard.md")).unwrap();
    assert!(
        story.contains("Skill: how-to") && story.contains("## Hook · 2 s"),
        "{story}"
    );
    ui.send(cx, "target-click brief-skill:none");
    assert!(
        !std::fs::read_to_string(project.join("storyboard.md"))
            .unwrap()
            .contains("Skill:")
    );

    // A scene added by mistake is taken out from its card (an empty one without asking).
    ui.send(cx, "target-click project-add-scene");
    assert!(
        std::fs::read_to_string(project.join("storyboard.md"))
            .unwrap()
            .contains("## Scene 2")
    );
    ui.send(cx, "target-click scene-remove:2");
    let story = std::fs::read_to_string(project.join("storyboard.md")).unwrap();
    assert!(
        !story.contains("Scene 2") && story.contains("## Hook · 2 s"),
        "{story}"
    );

    // A format turned on from the project's title row.
    ui.send(cx, "target-click project-format:1x1");
    assert!(
        doc()["formats"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["width"] == 1080 && f["height"] == 1080)
    );

    // The project is renamed in place, from its title; one undo step, its folder stays.
    ui.send(cx, "target-click project-title");
    ui.send(cx, "key cmd-a");
    ui.send(cx, "type Launch film");
    ui.send(cx, "key enter");
    assert_eq!(doc()["name"], "Launch film");
    assert!(
        project.join("project.json").is_file(),
        "the folder keeps its name"
    );
    // A click elsewhere keeps what was typed, as Enter does. The field the name is typed in
    // is where the name was, as tall: nothing on the page moves.
    let shown = ui.bounds(cx, "project-title");
    ui.send(cx, "target-click project-title");
    let typing = ui.bounds(cx, "project-title");
    assert_eq!(
        (typing[0], typing[1], typing[3]),
        (shown[0], shown[1], shown[3]),
        "the name moved when editing started"
    );
    ui.send(cx, "key cmd-a");
    ui.send(cx, "type Launch film two");
    ui.send(cx, "target-click project-brief");
    assert_eq!(doc()["name"], "Launch film two");

    // Open in editor starts the editor on the project.
    ui.send(cx, "target-click project-open-editor");
    let path = std::fs::read_to_string(&opened).unwrap();
    assert_eq!(
        std::fs::canonicalize(path.trim()).unwrap(),
        std::fs::canonicalize(&project).unwrap()
    );
    // The workspace is renamed in place too, on what the agent knows about it.
    let _ = std::fs::remove_file(&opened);
    ui.send(cx, "target-click project-back");
    ui.send(cx, "target-click ws-switch");
    ui.send(cx, "target-click ws-menu-settings");
    ui.send(cx, "target-click overview-title");
    ui.send(cx, "key cmd-a");
    ui.send(cx, "type Acme Coffee");
    ui.send(cx, "key enter");
    let ws: Value =
        serde_json::from_str(&std::fs::read_to_string(space.join("workspace.json")).unwrap())
            .unwrap();
    assert_eq!(ws["name"], "Acme Coffee");
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn a_project_and_a_workspace_are_deleted_after_asking(cx: &mut TestAppContext) {
    // Each run answers every question with the same button: 0 deletes the project and takes
    // the workspace off the list, 1 keeps the project and moves the workspace to the Trash.
    for answer in ["0", "1"] {
        let root =
            std::env::temp_dir().join(format!("motioon-delete-{}-{answer}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("none");
        let home = test_home(&dir);
        let space = home.join("motioon/Acme.motioonspace");
        std::fs::create_dir_all(space.join("projects")).unwrap();
        std::fs::write(
            space.join("workspace.json"),
            r#"{"schema_version": 1, "name": "Acme"}"#,
        )
        .unwrap();
        let project =
            motioon_model::workspace::create_project(&space, "Promo", &["9x16".into()], 5.0, "")
                .unwrap();
        let known = home
            .join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json");
        std::fs::write(
            &known,
            format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
        )
        .unwrap();
        let trash = root.join("trash");
        let ui = StartWindow::open_at(
            cx,
            home.as_ref(),
            &[
                ("MOTIOON_DEBUG_OPENED", os(root.join("opened"))),
                ("MOTIOON_DEBUG_PROMPT_ANSWER", os(answer)),
            ],
            (1080.0, 720.0),
        );
        motioon_media::set_trash_folder(Some(trash.clone()));
        ui.send(cx, "redraw");
        ui.send(cx, "target-click nav-projects");
        ui.send(cx, "target-click project-delete:promo");
        if answer == "0" {
            assert!(
                !project.exists() && trash.join("promo.motioon/project.json").is_file(),
                "the project is in the Trash"
            );
            // The card is not opened by the click on its button.
            assert!(ui.try_bounds(cx, "project-brief").is_none());
        } else {
            assert!(project.exists(), "Cancel keeps the project");
        }
        // What the agent knows, from the workspace's menu, has its delete.
        ui.send(cx, "target-click ws-switch");
        ui.send(cx, "target-click ws-menu-settings");
        ui.send(cx, "target-click overview-delete");
        let listed = std::fs::read_to_string(&known).unwrap();
        assert!(
            !listed.contains("Acme.motioonspace"),
            "off the list: {listed}"
        );
        if answer == "0" {
            assert!(
                space.join("workspace.json").is_file(),
                "Remove from List keeps the folder"
            );
        } else {
            assert!(
                !space.exists() && trash.join("Acme.motioonspace/workspace.json").is_file(),
                "the workspace is in the Trash"
            );
        }
        // Back on the start screen, with no workspace: the welcome.
        ui.bounds(cx, "welcome-link");
        motioon_media::set_trash_folder(None);
        drop(ui);
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[gpui_kit::test]
fn another_workspace_is_opened_from_the_menu_and_a_new_video_goes_in_it(cx: &mut TestAppContext) {
    let root = std::env::temp_dir().join(format!("motioon-wspick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let mut spaces = Vec::new();
    for name in ["Acme", "Beta"] {
        let space = home.join(format!("motioon/{name}.motioonspace"));
        std::fs::create_dir_all(space.join("projects")).unwrap();
        std::fs::write(
            space.join("workspace.json"),
            format!(r#"{{"schema_version": 1, "name": "{name}"}}"#),
        )
        .unwrap();
        spaces.push(space);
    }
    // Acme was opened last: it opens.
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(
            r#"[{{"path": "{}", "opened": 2}}, {{"path": "{}", "opened": 1}}]"#,
            spaces[0].display(),
            spaces[1].display()
        ),
    )
    .unwrap();
    let ui = StartWindow::open_at(
        cx,
        home.as_ref(),
        &[("MOTIOON_DEBUG_OPENED", os(root.join("opened")))],
        (1080.0, 720.0),
    );
    ui.send(cx, "redraw");
    assert!(
        ui.try_bounds(cx, "ws-menu:1").is_none(),
        "the menu is closed at first"
    );
    ui.send(cx, "target-click ws-switch");
    ui.bounds(cx, "ws-menu:1");
    ui.send(cx, "target-click ws-menu:1");
    // Beta has no video yet: the bar's words make one, in the workspace shown.
    ui.send(cx, "target-click bar-input");
    ui.send(cx, "type Launch video");
    ui.send(cx, "target-click bar-send");
    assert!(
        spaces[1]
            .join("projects/launch-video.motioon/project.json")
            .is_file(),
        "made in the workspace chosen"
    );
    assert!(!spaces[0].join("projects/launch-video.motioon").exists());
    drop(ui);
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn the_palette_keys_put_the_cursor_in_the_agent_bar(cx: &mut TestAppContext) {
    let root = std::env::temp_dir().join(format!("motioon-barkeys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    std::fs::create_dir_all(space.join("projects")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let ui = StartWindow::open_at(
        cx,
        home.as_ref(),
        &[("MOTIOON_DEBUG_OPENED", os(root.join("opened")))],
        (1080.0, 720.0),
    );
    ui.send(cx, "redraw");
    // The focus away from the bar: on the workspace menu's button.
    ui.send(cx, "target-click ws-switch");
    ui.send(cx, "key escape");
    ui.send(cx, "key cmd-k");
    ui.send(cx, "type Launch video");
    ui.send(cx, "target-click bar-send");
    assert!(
        space
            .join("projects/launch-video.motioon/project.json")
            .is_file(),
        "what was typed after the keys went into the bar"
    );
    drop(ui);
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn empty_inline_values_are_validated_or_cleared_on_enter(cx: &mut TestAppContext) {
    let root = std::env::temp_dir().join(format!("motioon-inline-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    std::fs::create_dir_all(&space).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r##"{"schema_version":1,"name":"Acme","design_system":{"colors":[{"id":"primary","name":"Brand blue","value":"#2563eb"}]}}"##,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&json!([{"path": space, "opened": 1}])).unwrap(),
    )
    .unwrap();
    let ui = StartWindow::open_at(cx, home.as_ref(), &[], (1080.0, 720.0));
    ui.send(cx, "redraw");
    let doc = || -> Value {
        serde_json::from_str(&std::fs::read_to_string(space.join("workspace.json")).unwrap())
            .unwrap()
    };
    ui.send(cx, "target-click ws-switch");
    ui.send(cx, "target-click ws-menu-settings");
    ui.send(cx, "target-click overview-title");
    ui.send(cx, "key backspace");
    ui.send(cx, "key enter");
    assert_eq!(doc()["name"], "Acme");
    assert!(
        ui.try_bounds(cx, "home-error").is_some(),
        "an empty required title must explain why it was kept"
    );

    ui.send(cx, "target-click overview-title");
    ui.send(cx, "type Changed name");
    ui.send(cx, "key enter");
    assert_eq!(doc()["name"], "Changed name");
    ui.send(cx, "key cmd-z");
    assert_eq!(
        doc()["name"],
        "Acme",
        "workspace shortcuts resume after the inline field closes"
    );

    ui.send(cx, "target-click nav-design");
    ui.send(cx, "target-click ds-color-name:primary");
    ui.send(cx, "key backspace");
    ui.send(cx, "key enter");
    assert_eq!(
        doc()["design_system"]["colors"][0]["name"]
            .as_str()
            .unwrap_or_default(),
        "",
        "Enter clears an optional color name"
    );
    ui.send(cx, "target-click ds-undo");
    assert_eq!(doc()["design_system"]["colors"][0]["name"], "Brand blue");

    for _ in 0..12 {
        let [_, y, _, h] = ui.bounds(cx, "ds-token:enter");
        if y >= 130. && y + h <= 560. {
            break;
        }
        ui.send(cx, "wheel 900 400 -14");
    }
    let [_, y, _, h] = ui.bounds(cx, "ds-token:enter");
    assert!(
        y >= 130. && y + h <= 560.,
        "the lower field must be visible before editing"
    );
    ui.send(cx, "target-click ds-token:enter");
    ui.send(cx, "type soon");
    ui.send(cx, "key enter");
    assert!(doc()["motion"]["enter"].is_null());
    let [_, y, _, h] = ui.bounds(cx, "home-error");
    assert!(
        y >= 90. && y + h <= 170.,
        "a rejected lower field must explain the error without scrolling"
    );
}

#[gpui_kit::test]
fn every_workspace_page_remains_reachable_in_a_narrow_window(cx: &mut TestAppContext) {
    let root =
        std::env::temp_dir().join(format!("motioon-narrow-navigation-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    std::fs::create_dir_all(&space).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "A workspace with a deliberately long name"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&json!([{"path": space, "opened": 1}])).unwrap(),
    )
    .unwrap();
    // No ElevenLabs key from the environment.
    let ui = StartWindow::open_at(
        cx,
        home.as_ref(),
        &[("ELEVENLABS_API_KEY", "".into())],
        (760.0, 520.0),
    );
    ui.send(cx, "redraw");
    let tabs = [
        "nav-projects",
        "nav-design",
        "nav-components",
        "nav-media",
        "nav-skills",
        "nav-library",
        "nav-integrations",
    ];
    let initial = tabs.map(|tab| ui.bounds(cx, tab));
    for selected in tabs {
        ui.send(cx, &format!("target-click {selected}"));
        let [x, _, w, _] = ui.bounds(cx, "ws-switch");
        let mut right = x + w;
        for (tab, initial) in tabs.into_iter().zip(initial) {
            let bounds = ui.bounds(cx, tab);
            assert_eq!(bounds, initial, "selecting {selected} moved {tab}");
            let [x, _, w, _] = bounds;
            assert!(
                x >= right,
                "{tab} overlaps the preceding control after opening {selected}"
            );
            assert!(
                x + w <= 760.,
                "{tab} is outside the window after opening {selected}"
            );
            right = x + w;
        }
        if selected == "nav-skills" {
            assert!(
                ui.try_bounds(cx, "ws-skill-teach").is_some(),
                "Skills did not open its own page"
            );
        }
        if selected == "nav-library" {
            assert!(
                ui.try_bounds(cx, "library-show:0").is_some(),
                "App library did not open its own page"
            );
        }
        if selected == "nav-integrations" {
            assert!(
                ui.try_bounds(cx, "integration:elevenlabs").is_some(),
                "Integrations did not open its own page"
            );
            assert!(
                ui.try_bounds(cx, "integration-key:elevenlabs").is_some(),
                "ElevenLabs, not connected in a home of its own, has no field for its key"
            );
        }
    }
}

#[gpui_kit::test]
fn media_added_on_the_media_page_says_what_the_app_saw_in_it(cx: &mut TestAppContext) {
    let root = std::env::temp_dir().join(format!("motioon-mediaseen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    std::fs::create_dir_all(space.join("projects")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let assets =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon/assets");
    let picked =
        std::env::join_paths([assets.join("poster.png"), assets.join("beat.m4a")]).unwrap();
    let ui = StartWindow::open_at(
        cx,
        home.as_ref(),
        &[("MOTIOON_DEBUG_PICK", os(&picked))],
        (1080.0, 720.0),
    );
    ui.send(cx, "redraw");
    let doc = || -> Value {
        serde_json::from_str(&std::fs::read_to_string(space.join("workspace.json")).unwrap())
            .unwrap()
    };

    ui.send(cx, "target-click nav-media");
    ui.send(cx, "target-click ws-media-add");
    // Looked at off the window's thread, then added in one step.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
    while doc()["media"].as_array().is_none_or(|m| m.len() < 2)
        && std::time::Instant::now() < deadline
    {
        ui.send(cx, "redraw");
    }
    let media = doc()["media"].as_array().cloned().unwrap_or_default();
    assert_eq!(media.len(), 2, "{}", doc());
    let music = media
        .iter()
        .find(|m| m["file"] == "beat.m4a")
        .expect("the music is in");
    assert_eq!(music["auto_described"], true, "{music}");
    assert!(
        music["description"].as_str().unwrap().contains("BPM"),
        "{music}"
    );
    assert!(
        music["tags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "music"),
        "{music}"
    );

    // Said by a person, it is no longer the app's.
    ui.send(cx, "target-click ws-media:beat.m4a");
    ui.send(cx, "target-click ws-media-desc:beat.m4a");
    ui.send(cx, "key cmd-a");
    ui.send(cx, "type The brand's theme music");
    ui.send(cx, "key enter");
    let music = doc()["media"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["file"] == "beat.m4a")
        .cloned()
        .unwrap();
    assert_eq!(music["description"], "The brand's theme music", "{music}");
    assert!(music.get("auto_described").is_none(), "{music}");
}

#[gpui_kit::test]
fn nonfinite_brand_numbers_leave_the_workspace_readable(cx: &mut TestAppContext) {
    let root = std::env::temp_dir().join(format!("motioon-brand-nonfinite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    std::fs::create_dir_all(&space).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r##"{"schema_version":1,"name":"Acme","design_system":{"colors":[{"id":"heading","name":"Heading","value":"#2563eb"}],"fonts":[{"id":"heading","family":"Helvetica Neue","weight":700.0}]},"sound":{"loudness":-14}}"##,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&json!([{"path": space, "opened": 1}])).unwrap(),
    )
    .unwrap();
    let ui = StartWindow::open_at(cx, home.as_ref(), &[], (1080.0, 720.0));
    ui.send(cx, "redraw");
    let doc = || -> Value {
        serde_json::from_str(&std::fs::read_to_string(space.join("workspace.json")).unwrap())
            .unwrap()
    };
    let bytes = std::fs::read(space.join("workspace.json")).unwrap();
    ui.send(cx, "target-click nav-design");
    for target in ["ds-font-weight:heading", "ds-token:loudness"] {
        for _ in 0..20 {
            let [_, y, _, h] = ui.bounds(cx, target);
            if y >= 130. && y + h <= 550. {
                break;
            }
            ui.send(cx, "wheel 900 400 -14");
        }
        for value in ["NaN", "inf", "-inf"] {
            ui.send(cx, &format!("target-click {target}"));
            ui.send(cx, &format!("type {value}"));
            ui.send(cx, "key enter");
            assert_eq!(
                std::fs::read(space.join("workspace.json")).unwrap(),
                bytes,
                "{target} must reject {value} before changing the file"
            );
            assert_eq!(doc()["design_system"]["fonts"][0]["weight"], 700.0);
            assert_eq!(doc()["sound"]["loudness"], -14.0);
            ui.bounds(cx, "home-error");
            ui.bounds(cx, "nav-design");
        }
    }
}

#[gpui_kit::test]
fn removing_a_brand_item_keeps_other_kinds_with_the_same_id(cx: &mut TestAppContext) {
    let root = std::env::temp_dir().join(format!("motioon-shared-brand-id-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let space = home.join("motioon/Studio.motioonspace");
    std::fs::create_dir_all(&space).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r##"{"schema_version":1,"name":"Acme","design_system":{"colors":[{"id":"heading","name":"Heading","value":"#2563eb"}],"fonts":[{"id":"heading","family":"Helvetica Neue","weight":700.0}]}}"##,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&json!([{"path": space, "opened": 1}])).unwrap(),
    )
    .unwrap();
    let ui = StartWindow::open_at(cx, home.as_ref(), &[], (1080.0, 720.0));
    ui.send(cx, "redraw");
    let doc = || -> Value {
        serde_json::from_str(&std::fs::read_to_string(space.join("workspace.json")).unwrap())
            .unwrap()
    };
    ui.send(cx, "target-click nav-design");
    ui.send(cx, "target-click ds-remove-color:heading");
    assert!(
        doc()["design_system"]["colors"]
            .as_array()
            .is_none_or(|v| v.is_empty())
    );
    assert_eq!(
        doc()["design_system"]["fonts"][0]["id"],
        "heading",
        "removing a color keeps its namesake font role"
    );
    ui.send(cx, "key cmd-z");
    assert_eq!(doc()["design_system"]["colors"][0]["id"], "heading");
    ui.send(cx, "target-click ds-remove-font:heading");
    assert!(
        doc()["design_system"]["fonts"]
            .as_array()
            .is_none_or(|v| v.is_empty())
    );
    assert_eq!(
        doc()["design_system"]["colors"][0]["id"],
        "heading",
        "removing a font role keeps its namesake color"
    );
    ui.send(cx, "key cmd-z");
    assert_eq!(doc()["design_system"]["fonts"][0]["id"], "heading");
}

#[gpui_kit::test]
fn the_agent_bar_says_what_it_is_about_and_its_agent_is_chosen_from_its_menu(
    cx: &mut TestAppContext,
) {
    let root = std::env::temp_dir().join(format!("motioon-bar-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    std::fs::create_dir_all(space.join("projects")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let ui = StartWindow::open_at(
        cx,
        home.as_ref(),
        &[("MOTIOON_DEBUG_OPENED", os(root.join("opened")))],
        (1080.0, 720.0),
    );
    ui.send(cx, "redraw");

    // On every page of the workspace: the bar, with a chip saying what the words are about
    // (the workspace, then the page).
    ui.bounds(cx, "bar");
    ui.bounds(cx, "bar-chip");
    ui.send(cx, "target-click nav-design");
    ui.bounds(cx, "bar-chip");
    ui.send(cx, "target-click nav-media");
    ui.bounds(cx, "bar-chip");

    // The agent is chosen in the bar's menu, and kept for the next start.
    ui.send(cx, "target-click bar-agent");
    ui.bounds(cx, "bar-agent:claude");
    ui.send(cx, "target-click bar-agent:codex");
    let kept = std::fs::read_to_string(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("agent.json"),
    )
    .unwrap();
    assert!(kept.contains("\"codex\""), "{kept}");

    // The words wrap and ⇧↵ starts a new line: the field grows with them (here to three
    // lines or more), as the editor's.
    let one_line = ui.bounds(cx, "bar-input")[3];
    ui.send(cx, "target-click bar-input");
    ui.send(cx, "type A short video for the launch of our new bakery on the corner, with the opening hours, the address and a map, the three breads we are known for, a word from the baker and the date of the opening party");
    ui.send(cx, "key shift-enter");
    ui.send(cx, "type Warm colors.");
    let grown = ui.bounds(cx, "bar-input")[3];
    assert!(
        grown > one_line + 30.0,
        "the field stayed {one_line} high, now {grown}"
    );
    drop(ui);
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn the_design_system_is_changed_on_the_workspace_screen_and_undone(cx: &mut TestAppContext) {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-design-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let space = home.join("motioon/Acme.motioonspace");
    std::fs::create_dir_all(space.join("projects")).unwrap();
    std::fs::write(
        space.join("workspace.json"),
        r#"{"schema_version": 1, "name": "Acme"}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        format!(r#"[{{"path": "{}", "opened": 1}}]"#, space.display()),
    )
    .unwrap();
    let ui = StartWindow::open_at(
        cx,
        home.as_ref(),
        &[("MOTIOON_DEBUG_OPENED", os(root.join("opened")))],
        (1080.0, 720.0),
    );
    ui.send(cx, "redraw");
    let doc = || -> Value {
        serde_json::from_str(&std::fs::read_to_string(space.join("workspace.json")).unwrap())
            .unwrap()
    };

    ui.send(cx, "target-click nav-design");
    ui.send(cx, "target-click ds-add-color");
    ui.send(cx, "type Acme red");
    ui.send(cx, "key enter");
    ui.send(cx, "target-click ds-color-value:acme-red");
    ui.send(cx, "type e4002b");
    ui.send(cx, "key enter");
    assert_eq!(
        doc()["design_system"]["colors"],
        json!([{"id": "acme-red", "name": "Acme red", "value": "#e4002b"}])
    );

    ui.send(cx, "target-click ds-add-font");
    ui.send(cx, "type Heading");
    ui.send(cx, "key enter");
    ui.send(cx, "target-click ds-font-weight:heading");
    ui.send(cx, "type 700");
    ui.send(cx, "key enter");
    assert_eq!(doc()["design_system"]["fonts"][0]["weight"], json!(700.0));
    // Its type size, in px at a 1080 px shorter side; out of range is refused.
    ui.send(cx, "target-click ds-font-size:heading");
    ui.send(cx, "type 110");
    ui.send(cx, "key enter");
    assert_eq!(doc()["design_system"]["fonts"][0]["size"], json!(110.0));
    ui.send(cx, "target-click ds-font-size:heading");
    ui.send(cx, "type 2000");
    ui.send(cx, "key enter");
    assert_eq!(doc()["design_system"]["fonts"][0]["size"], json!(110.0));

    // A value that is not a color is refused; nothing changes.
    ui.send(cx, "target-click ds-color-value:acme-red");
    ui.send(cx, "type red");
    ui.send(cx, "key enter");
    assert_eq!(doc()["design_system"]["colors"][0]["value"], "#e4002b");

    // The guidelines are the last card, under motion, sound, logos and captions, below the
    // fold (the page ends above the agent bar).
    for _ in 0..4 {
        ui.send(cx, "wheel 700 400 -40");
    }
    ui.send(cx, "target-click ds-guidelines");
    ui.send(cx, "type Short and warm.");
    ui.send(cx, "target-click ds-save-guidelines");
    assert_eq!(
        std::fs::read_to_string(space.join("guidelines.md")).unwrap(),
        "Short and warm."
    );

    // Undo goes back one change at a time (its button is at the top).
    ui.send(cx, "wheel 900 400 40");
    ui.send(cx, "target-click ds-undo");
    assert!(!space.join("guidelines.md").exists());
    ui.send(cx, "target-click ds-undo");
    assert!(doc()["design_system"]["fonts"][0]["size"].is_null());
    ui.send(cx, "target-click ds-undo");
    assert_eq!(doc()["design_system"]["fonts"][0]["weight"], json!(400.0));
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn the_welcome_button_is_off_until_there_is_a_link_or_a_name(cx: &mut TestAppContext) {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-welcome-off-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let ui = StartWindow::open_at(cx, home.as_ref(), &[], (1080.0, 720.0));
    ui.send(cx, "redraw");
    // An empty box: the button does nothing, and no error is shown after the fact.
    ui.send(cx, "target-click welcome-draft");
    assert!(ui.try_bounds(cx, "home-error").is_none());
    assert!(
        !home.join("motioon").exists()
            || std::fs::read_dir(home.join("motioon"))
                .unwrap()
                .next()
                .is_none()
    );
    // The same with a name.
    ui.send(cx, "target-click welcome-name-only");
    ui.send(cx, "target-click welcome-create");
    assert!(ui.try_bounds(cx, "home-error").is_none());
    // Typed, it makes the workspace.
    ui.send(cx, "target-click welcome-name");
    ui.send(cx, "type Nightowl");
    ui.send(cx, "target-click welcome-create");
    assert!(
        home.join("motioon/Nightowl.motioonspace/workspace.json")
            .exists()
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn the_start_screen_creates_a_workspace_and_a_project_in_it(cx: &mut TestAppContext) {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-home-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    // `Ui::home` makes the home folder beside `dir`; nothing is at `dir` itself.
    let dir = root.join("none");
    let home = test_home(&dir);
    let opened = root.join("opened");
    // Started without a project: the start screen.
    let ui = StartWindow::open_at(
        cx,
        home.as_ref(),
        &[("MOTIOON_DEBUG_OPENED", os(&opened))],
        (1080.0, 720.0),
    );
    ui.send(cx, "redraw");

    // No workspace yet: Welcome, which makes one from a link to the brand.
    ui.send(cx, "target-click welcome-link");
    ui.send(cx, "type https://www.nightowl.example/about");
    ui.send(cx, "target-click welcome-draft");
    let space = home.join("motioon/Nightowl.motioonspace");
    let ws: Value =
        serde_json::from_str(&std::fs::read_to_string(space.join("workspace.json")).unwrap())
            .unwrap();
    assert_eq!(ws["name"], "Nightowl");
    assert_eq!(ws["links"], json!(["https://www.nightowl.example/about"]));
    let known = std::fs::read_to_string(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
    )
    .unwrap();
    assert!(known.contains("Nightowl.motioonspace"), "{known}");
    // The agent drafts the brand on its own screen, which opens the workspace when asked; with
    // no agent here, the workspace opens with the reason.
    if ui.try_bounds(cx, "drafting-open").is_some() {
        ui.send(cx, "target-click drafting-open");
    }

    // A workspace with no video yet: the bar's words make the first one, in 9:16 and 16:9,
    // opened on its storyboard in this window, not the editor.
    ui.send(cx, "target-click nav-projects");
    ui.bounds(cx, "first:0");
    ui.send(cx, "target-click bar-input");
    ui.send(cx, "type First ad for the night shift");
    ui.send(cx, "target-click bar-send");
    let project = space.join("projects/first-ad-for-the-night-shift.motioon");
    let doc = || -> Value {
        serde_json::from_str(&std::fs::read_to_string(project.join("project.json")).unwrap())
            .unwrap()
    };
    let ids = |doc: Value| -> Vec<String> {
        doc["formats"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["enabled"] != false)
            .map(|f| f["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(ids(doc()), ["9x16", "16x9"]);
    // A format is turned off in the project's title row.
    ui.send(cx, "target-click project-format:16x9");
    assert_eq!(ids(doc()), ["9x16"]);
    ui.bounds(cx, "project-brief");
    assert!(!opened.exists(), "the editor was started");

    // Back to the projects; its card opens the project again.
    ui.send(cx, "target-click project-back");
    ui.send(cx, "target-click project:first-ad-for-the-night-shift");
    ui.bounds(cx, "project-brief");
    assert!(!opened.exists(), "the editor was started");
}

#[gpui_kit::test]
fn a_deleted_workspace_leaves_the_list_and_one_that_does_not_load_says_why(
    cx: &mut TestAppContext,
) {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("motioon-gone-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let spaces = home.join("motioon");
    // Opened last: a workspace whose folder was deleted, then one whose file does not read.
    let deleted = spaces.join("Gone.motioonspace");
    let broken = spaces.join("Broken.motioonspace");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("workspace.json"), "{ not json").unwrap();
    let list = home
        .join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
        .join("workspaces.json");
    std::fs::write(
        &list,
        format!(
            r#"[{{"path": "{}", "opened": 2}}, {{"path": "{}", "opened": 1}}]"#,
            deleted.display(),
            broken.display()
        ),
    )
    .unwrap();
    let ui = StartWindow::open_at(
        cx,
        home.as_ref(),
        &[("MOTIOON_DEBUG_OPENED", os(root.join("opened")))],
        (1080.0, 720.0),
    );
    ui.send(cx, "redraw");

    // The deleted one is off the list; the other says why it can't be opened, with no agent
    // to talk to, and is taken off the list from there (its folder left alone).
    let known = std::fs::read_to_string(&list).unwrap();
    assert!(
        !known.contains("Gone.motioonspace"),
        "the deleted workspace is still listed: {known}"
    );
    ui.bounds(cx, "unloaded-forget");
    assert!(
        ui.try_bounds(cx, "bar").is_none(),
        "a workspace that does not load has the agent bar"
    );
    ui.send(cx, "target-click unloaded-forget");
    let known = std::fs::read_to_string(&list).unwrap();
    assert!(
        !known.contains("Broken.motioonspace"),
        "it was not taken off the list: {known}"
    );
    assert!(
        broken.join("workspace.json").exists(),
        "its folder was touched"
    );
    ui.bounds(cx, "welcome-link");
    drop(ui);
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn unsaved_guidelines_follow_their_workspace_until_saved_or_undone(cx: &mut TestAppContext) {
    let root =
        std::env::temp_dir().join(format!("motioon-guideline-drafts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let a = home.join("motioon/Acme.motioonspace");
    let b = home.join("motioon/Beta.motioonspace");
    for (path, name, guidelines) in [(&a, "Acme", "Saved A"), (&b, "Beta", "Saved B")] {
        std::fs::create_dir_all(path).unwrap();
        std::fs::write(
            path.join("workspace.json"),
            serde_json::to_string(&json!({"schema_version":1,"name":name})).unwrap(),
        )
        .unwrap();
        std::fs::write(path.join("guidelines.md"), guidelines).unwrap();
    }
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&json!([{"path":a,"opened":2},{"path":b,"opened":1}])).unwrap(),
    )
    .unwrap();
    let ui = StartWindow::open_at(cx, home.as_ref(), &[], (1080.0, 720.0));
    ui.send(cx, "redraw");
    let show_guidelines = |ui: &StartWindow, cx: &mut TestAppContext| {
        ui.send(cx, "target-click nav-design");
        for _ in 0..20 {
            let [_, y, _, h] = ui.bounds(cx, "ds-guidelines");
            if y >= 150. && y + h <= 540. {
                return;
            }
            let lines = ((250. - y) / 16.).round().clamp(-40., 40.);
            ui.send(cx, &format!("wheel 950 350 {lines}"));
        }
        panic!("guidelines did not scroll into view");
    };
    let switch = |ui: &StartWindow, cx: &mut TestAppContext, path: &std::path::Path| {
        ui.send(cx, "target-click ws-switch");
        ui.send(
            cx,
            &format!(
                "target-click ws-path:{}",
                std::fs::canonicalize(path).unwrap().display()
            ),
        );
    };
    show_guidelines(&ui, cx);
    ui.send(cx, "target-click ds-guidelines");
    ui.send(cx, "key cmd-a");
    ui.send(cx, "type Draft A");
    switch(&ui, cx, &b);
    show_guidelines(&ui, cx);
    ui.send(cx, "target-click ds-guidelines");
    ui.send(cx, "key cmd-a");
    ui.send(cx, "type Draft B");
    assert_eq!(
        std::fs::read_to_string(a.join("guidelines.md")).unwrap(),
        "Saved A"
    );
    assert_eq!(
        std::fs::read_to_string(b.join("guidelines.md")).unwrap(),
        "Saved B"
    );
    switch(&ui, cx, &a);
    show_guidelines(&ui, cx);
    ui.send(cx, "target-click ds-save-guidelines");
    assert_eq!(
        std::fs::read_to_string(a.join("guidelines.md")).unwrap(),
        "Draft A",
        "A's draft survives visiting B's Brand page"
    );
    assert_eq!(
        std::fs::read_to_string(b.join("guidelines.md")).unwrap(),
        "Saved B"
    );
    ui.send(cx, "target-click ds-undo");
    assert_eq!(
        std::fs::read_to_string(a.join("guidelines.md")).unwrap(),
        "Saved A"
    );
    ui.send(cx, "target-click ds-save-guidelines");
    assert_eq!(
        std::fs::read_to_string(a.join("guidelines.md")).unwrap(),
        "Saved A",
        "Undo also refreshes the field"
    );
    switch(&ui, cx, &b);
    show_guidelines(&ui, cx);
    ui.send(cx, "target-click ds-save-guidelines");
    assert_eq!(
        std::fs::read_to_string(b.join("guidelines.md")).unwrap(),
        "Draft B",
        "B's separate draft survives A's save and undo"
    );
    switch(&ui, cx, &a);
    show_guidelines(&ui, cx);
    ui.send(cx, "target-click ds-save-guidelines");
    assert_eq!(
        std::fs::read_to_string(a.join("guidelines.md")).unwrap(),
        "Saved A",
        "a stale cached draft must not return after Undo"
    );
}

#[gpui_kit::test]
fn workspace_undo_survives_switching_and_refreshes_external_changes(cx: &mut TestAppContext) {
    let root =
        std::env::temp_dir().join(format!("motioon-workspace-history-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("none");
    let home = test_home(&dir);
    let a = home.join("motioon/Acme.motioonspace");
    let b = home.join("motioon/Beta.motioonspace");
    for (path, name) in [(&a, "Acme"), (&b, "Beta")] {
        std::fs::create_dir_all(path).unwrap();
        std::fs::write(path.join("workspace.json"), serde_json::to_string(&json!({
            "schema_version":1,"name":name,"design_system":{"colors":[{"id":"primary","name":"Original","value":"#2563eb"}]}
        })).unwrap()).unwrap();
    }
    std::fs::write(
        home.join(motioon_model::bundle::APP_SUPPORT_IN_HOME)
            .join("workspaces.json"),
        serde_json::to_string(&json!([{"path":a,"opened":2},{"path":b,"opened":1}])).unwrap(),
    )
    .unwrap();
    let ui = StartWindow::open_at(cx, home.as_ref(), &[], (1080.0, 720.0));
    ui.send(cx, "redraw");
    let switch = |ui: &StartWindow, cx: &mut TestAppContext, path: &std::path::Path| {
        ui.send(cx, "target-click ws-switch");
        ui.send(
            cx,
            &format!(
                "target-click ws-path:{}",
                std::fs::canonicalize(path).unwrap().display()
            ),
        );
        ui.send(cx, "target-click nav-design");
    };
    let doc = |path: &std::path::Path| -> Value {
        serde_json::from_str(&std::fs::read_to_string(path.join("workspace.json")).unwrap())
            .unwrap()
    };
    for (path, name) in [(&a, "Edited A"), (&b, "Edited B")] {
        switch(&ui, cx, path);
        ui.send(cx, "target-click ds-color-name:primary");
        ui.send(cx, &format!("type {name}"));
        ui.send(cx, "key enter");
        assert_eq!(doc(path)["design_system"]["colors"][0]["name"], name);
    }
    switch(&ui, cx, &a);
    assert!(ui.try_bounds(cx, "ds-undo").is_some());
    ui.send(cx, "target-click ds-undo");
    assert_eq!(doc(&a)["design_system"]["colors"][0]["name"], "Original");
    assert_eq!(doc(&b)["design_system"]["colors"][0]["name"], "Edited B");
    ui.send(cx, "key cmd-shift-z");
    assert_eq!(doc(&a)["design_system"]["colors"][0]["name"], "Edited A");
    switch(&ui, cx, &b);
    ui.send(cx, "target-click ds-undo");
    assert_eq!(doc(&b)["design_system"]["colors"][0]["name"], "Original");
    // Another client changes A while B is shown. Returning must refresh it as an undo step.
    let mut external = motioon_model::workspace::WorkspaceSession::open(&a).unwrap();
    let mut info = external.workspace().info();
    info.about = "An external update".into();
    external
        .execute(
            "External description",
            vec![motioon_model::workspace::WorkspaceCommand::SetInfo { info }],
        )
        .unwrap();
    switch(&ui, cx, &a);
    assert_eq!(doc(&a)["about"], "An external update");
    ui.send(cx, "target-click ds-undo");
    assert!(doc(&a)["about"].is_null());
    assert_eq!(doc(&a)["design_system"]["colors"][0]["name"], "Edited A");
    ui.send(cx, "target-click ds-undo");
    assert_eq!(doc(&a)["design_system"]["colors"][0]["name"], "Original");
}
