use std::path::PathBuf;

use motioon_model::*;

fn temp_copy() -> PathBuf {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/project.json");
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("motioon-storyboard-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(src, dir.join("project.json")).unwrap();
    dir
}

fn place(name: &str, secs: f64) -> Command {
    Command::SetScene {
        comp: None,
        name: name.into(),
        start: Some(Time::from_secs_f64(secs)),
        rename: None,
        remove: false,
    }
}

#[test]
fn the_storyboard_is_saved_beside_the_document_and_undone_like_it() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    let text = "# Teaser\n\n## Hook · 2 s\nA glitch.\n";
    s.execute(
        "Storyboard",
        vec![Command::SetStoryboard { text: text.into() }],
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("storyboard.md")).unwrap(),
        text
    );
    let json = std::fs::read_to_string(dir.join("project.json")).unwrap();
    assert!(!json.contains("glitch"), "the text is not in project.json");
    assert_eq!(Project::load(&dir, None).unwrap().storyboard, text);
    assert!(
        !s.refresh().unwrap(),
        "our own save is not an outside change"
    );

    s.undo().unwrap();
    assert!(s.project().storyboard.is_empty());
    assert!(
        !dir.join("storyboard.md").exists(),
        "an empty storyboard has no file"
    );
}

#[test]
fn an_outside_edit_of_the_storyboard_is_reloaded_as_one_undo_step() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    s.execute(
        "Storyboard",
        vec![Command::SetStoryboard {
            text: "## Hook\n".into(),
        }],
    )
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(
        dir.join("storyboard.md"),
        "## Hook\nEdited in another app.\n",
    )
    .unwrap();
    assert!(s.refresh().unwrap());
    assert!(s.project().storyboard.contains("another app"));
    assert_eq!(s.undo().unwrap().as_deref(), Some("External change"));
    assert_eq!(s.project().storyboard, "## Hook\n");
}

#[test]
fn scenes_are_placed_moved_renamed_and_removed_in_one_step_each() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    s.execute("Scenes", vec![place("CTA", 2.0), place("Hook", 0.0)])
        .unwrap();
    let names = |s: &Session| -> Vec<(String, Time)> {
        s.project()
            .main_composition()
            .unwrap()
            .scenes
            .iter()
            .map(|x| (x.name.clone(), x.start))
            .collect()
    };
    assert_eq!(
        names(&s),
        vec![
            ("Hook".into(), Time::ZERO),
            ("CTA".into(), Time::from_secs_f64(2.0))
        ]
    );
    let back = Project::load(&dir, None).unwrap();
    assert_eq!(
        back.main_composition().unwrap().scenes,
        s.project().main_composition().unwrap().scenes
    );

    let rename = Command::SetScene {
        comp: None,
        name: "Hook".into(),
        start: None,
        rename: Some("Opening".into()),
        remove: false,
    };
    s.execute("Rename", vec![rename]).unwrap();
    assert_eq!(names(&s)[0].0, "Opening");
    s.undo().unwrap();
    assert_eq!(names(&s)[0].0, "Hook");

    let err = s
        .check(&[Command::SetScene {
            comp: None,
            name: "Middle".into(),
            start: None,
            rename: None,
            remove: false,
        }])
        .unwrap_err();
    assert!(
        err.message.contains("give `start`") && err.message.contains("Hook, CTA"),
        "{}",
        err.message
    );
    let err = s
        .check(&[
            place("CTA", 1.0),
            Command::SetScene {
                comp: None,
                name: "Hook".into(),
                start: None,
                rename: Some("CTA".into()),
                remove: false,
            },
        ])
        .unwrap_err();
    assert!(
        err.message.contains("already a scene 'CTA'"),
        "{}",
        err.message
    );

    s.execute(
        "Remove",
        vec![Command::SetScene {
            comp: None,
            name: "CTA".into(),
            start: None,
            rename: None,
            remove: true,
        }],
    )
    .unwrap();
    assert_eq!(names(&s).len(), 1);
}

#[test]
fn renaming_a_heading_renames_its_scene() {
    let dir = temp_copy();
    let mut s = Session::open(&dir).unwrap();
    s.execute(
        "Board",
        vec![
            Command::SetStoryboard {
                text: "## Hook\n\n## CTA\n".into(),
            },
            place("Hook", 0.0),
            place("CTA", 2.0),
        ],
    )
    .unwrap();
    let commands = storyboard::replace_commands(s.project(), "## Opening · 2 s\n\n## CTA\n".into());
    s.execute("Board", commands).unwrap();
    let names: Vec<String> = s
        .project()
        .main_composition()
        .unwrap()
        .scenes
        .iter()
        .map(|x| x.name.clone())
        .collect();
    assert_eq!(names, ["Opening", "CTA"]);
}
