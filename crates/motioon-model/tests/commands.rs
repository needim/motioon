use std::path::PathBuf;

use motioon_model::*;
use serde_json::json;

#[test]
fn history_labels_follow_undo_and_redo() {
    let mut p = example();
    let mut h = History::default();
    let set = |text: &str| {
        vec![Command::SetLayerValue {
            layer: "title".into(),
            path: "text".into(),
            value: json!(text),
        }]
    };
    for (label, text) in [("One", "1"), ("Two", "2"), ("Three", "3")] {
        h.execute(&mut p, label, set(text)).unwrap();
    }
    assert_eq!(h.labels(), (vec!["One", "Two", "Three"], vec![]));
    h.undo(&mut p).unwrap();
    h.undo(&mut p).unwrap();
    // The next redo comes first.
    assert_eq!(h.labels(), (vec!["One"], vec!["Two", "Three"]));
    h.redo(&mut p).unwrap();
    assert_eq!(h.labels(), (vec!["One", "Two"], vec!["Three"]));
}

fn a_project_with_a_detached_format_parent() -> Project {
    serde_json::from_value(json!({
        "schema_version":SCHEMA_VERSION, "main":"main",
        "formats":[{"id":"base", "width":1080, "height":1920},
            {"id":"square", "width":1080, "height":1080,
                "overrides":[{"layer":"child", "path":"parent", "value":null}]}],
        "compositions":[{"id":"main", "duration":"4s", "layers":[
            {"id":"a", "kind":"null"}, {"id":"b", "kind":"null"},
            {"id":"child", "kind":"null", "parent":"a"}]}]
    }))
    .unwrap()
}

fn format_parent(value: serde_json::Value) -> Command {
    Command::SetOverride {
        format: "square".into(),
        layer: "child".into(),
        path: "parent".into(),
        value,
    }
}

fn routed_format_parent(value: serde_json::Value) -> Command {
    Command::SetInFormat {
        format: "square".into(),
        layer: "child".into(),
        path: "parent".into(),
        value,
    }
}

fn child_name(name: &str) -> Command {
    Command::SetLayerValue {
        layer: "child".into(),
        path: "name".into(),
        value: json!(name),
    }
}

#[test]
fn undo_restores_a_stored_null_override_after_replacing_or_removing_it() {
    for change in [format_parent, routed_format_parent] {
        for value in [json!("b"), serde_json::Value::Null] {
            let mut project = a_project_with_a_detached_format_parent();
            let before = project.clone();
            let mut history = History::default();
            history
                .execute(&mut project, "Format parent", vec![change(value)])
                .unwrap();
            let after = project.clone();
            for _ in 0..2 {
                assert_eq!(
                    history.undo(&mut project).unwrap().as_deref(),
                    Some("Format parent")
                );
                assert_eq!(
                    project, before,
                    "literal null and missing override are different states"
                );
                let effective = project.apply_overrides(&"square".into()).0;
                assert!(
                    effective
                        .find_layer(&"child".into())
                        .unwrap()
                        .0
                        .layer(&"child".into())
                        .unwrap()
                        .parent
                        .is_none()
                );
                history.redo(&mut project).unwrap();
                assert_eq!(project, after);
            }
        }
    }
}

#[test]
fn a_group_with_a_format_parent_change_is_undone_and_redone_as_one_step() {
    for change in [format_parent, routed_format_parent] {
        let mut project = a_project_with_a_detached_format_parent();
        let before = project.clone();
        let mut history = History::default();
        history.begin_group("One turn");
        history
            .execute(&mut project, "Before", vec![child_name("Before")])
            .unwrap();
        history
            .execute(&mut project, "Parent", vec![change(json!("b"))])
            .unwrap();
        history
            .execute(&mut project, "After", vec![child_name("After")])
            .unwrap();
        history.end_group();
        let after = project.clone();
        assert_eq!(history.labels(), (vec!["One turn"], vec![]));
        history.undo(&mut project).unwrap();
        assert_eq!(project, before);
        assert!(!history.can_undo());
        history.redo(&mut project).unwrap();
        assert_eq!(project, after);
    }
}

#[test]
fn a_failed_batch_restores_literal_null_and_keeps_redo_and_the_open_group() {
    let mut project = a_project_with_a_detached_format_parent();
    let mut history = History::default();
    history
        .execute(&mut project, "Previous", vec![child_name("Previous")])
        .unwrap();
    history.undo(&mut project).unwrap();
    let before = project.clone();
    let fail = || Command::SetLayerValue {
        layer: "missing".into(),
        path: "name".into(),
        value: json!("invalid"),
    };
    assert!(
        history
            .execute(
                &mut project,
                "Failed",
                vec![format_parent(json!("b")), fail()]
            )
            .is_err()
    );
    assert_eq!(project, before);
    assert_eq!(history.labels(), (vec![], vec!["Previous"]));
    history.begin_group("One turn");
    history
        .execute(&mut project, "Before", vec![child_name("Before")])
        .unwrap();
    let before_failure = project.clone();
    assert!(
        history
            .execute(
                &mut project,
                "Failed",
                vec![format_parent(serde_json::Value::Null), fail()]
            )
            .is_err()
    );
    assert_eq!(project, before_failure);
    history
        .execute(&mut project, "After", vec![child_name("After")])
        .unwrap();
    history.end_group();
    assert_eq!(history.labels(), (vec!["One turn"], vec![]));
    history.undo(&mut project).unwrap();
    assert_eq!(project, before);
}

#[test]
fn an_outside_change_during_a_group_splits_it_into_steps_undone_in_order() {
    let mut project = a_project_with_a_detached_format_parent();
    let before = project.clone();
    let mut history = History::default();
    history.begin_group("One turn");
    history
        .execute(&mut project, "Parent", vec![format_parent(json!("b"))])
        .unwrap();
    let before_external = project.clone();
    project.name = "External document".into();
    history.record_replaced("External", before_external.clone());
    let external = project.clone();
    history
        .execute(&mut project, "After", vec![child_name("After")])
        .unwrap();
    history.end_group();
    assert_eq!(
        history.labels(),
        (vec!["One turn", "External", "One turn"], vec![])
    );
    history.undo(&mut project).unwrap();
    assert_eq!(project, external);
    history.undo(&mut project).unwrap();
    assert_eq!(project, before_external);
    history.undo(&mut project).unwrap();
    assert_eq!(project, before);
}

fn example_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/full.motioon")
}

fn example() -> Project {
    // Read, not opened: the fixture is never written (a migration would keep a backup).
    read_document(&std::fs::read_to_string(example_path().join("project.json")).unwrap())
        .expect("example project should load")
        .0
}

fn rect_layer(id: &str) -> Layer {
    let mut l = Layer::new(
        id,
        LayerKind::Shape(ShapeLayer::filled(
            Shape::Rect {
                size: Vec2::new(10.0, 10.0).into(),
                radius: 0.0.into(),
                corners: None,
                smoothing: 0.0.into(),
            },
            Color::WHITE,
        )),
    );
    l.id = LayerId::from(id);
    l
}

#[test]
fn the_full_fixture_loads_and_validates_clean() {
    let p = example();
    assert!(p.validate(motioon_model::Brand::empty()).is_empty());
    assert_eq!(p.main_composition().unwrap().layers.len(), 11);
}

#[test]
fn the_full_fixture_survives_a_json_round_trip() {
    let p = example();
    let json = serde_json::to_string_pretty(&p).unwrap();
    let back: Project = serde_json::from_str(&json).unwrap();
    assert_eq!(back, p);
}

#[test]
fn validation_names_a_missing_parent_a_duplicate_id_a_cycle_and_an_odd_size() {
    let mut p = example();
    let comp = p.composition_mut(&"main".into()).unwrap();
    let by_id = |comp: &mut Composition, id: &str| -> usize {
        comp.layers.iter().position(|l| l.id.0 == id).unwrap()
    };
    let i = by_id(comp, "accent");
    comp.layers[i].parent = Some("missing".into());
    let i = by_id(comp, "cta-label");
    comp.layers[i].id = "subtitle".into();
    // spinner → dot-a → spinner cycle
    let i = by_id(comp, "spinner");
    comp.layers[i].parent = Some("dot-a".into());
    p.formats[0].width = 1081;
    let issues: Vec<String> = p
        .validate(motioon_model::Brand::empty())
        .iter()
        .map(|i| i.to_string())
        .collect();
    let joined = issues.join("\n");
    assert!(
        joined.contains("'missing' is not in this composition"),
        "{joined}"
    );
    assert!(joined.contains("duplicate layer ID"), "{joined}");
    assert!(joined.contains("cycle"), "{joined}");
    assert!(joined.contains("even numbers"), "{joined}");
}

#[test]
fn adding_moving_and_removing_a_layer_is_undone_and_redone() {
    let mut p = example();
    let original = p.clone();
    let mut h = History::default();

    h.execute(
        &mut p,
        "Add square",
        vec![
            Command::AddLayer {
                comp: "main".into(),
                index: Some(0),
                overrides: Vec::new(),
                layer: Box::new(rect_layer("box")),
            },
            Command::MoveLayer {
                layer: "box".into(),
                index: 5,
            },
        ],
    )
    .unwrap();
    let comp = p.main_composition().unwrap();
    assert_eq!(comp.layers[5].id, LayerId::from("box"));
    assert_eq!(comp.layers.len(), 12);

    assert_eq!(h.undo(&mut p).unwrap().as_deref(), Some("Add square"));
    assert_eq!(p, original);

    h.redo(&mut p).unwrap();
    assert_eq!(
        p.main_composition().unwrap().layers[5].id,
        LayerId::from("box")
    );

    h.execute(
        &mut p,
        "Delete",
        vec![Command::RemoveLayer {
            layer: "box".into(),
        }],
    )
    .unwrap();
    assert!(p.find_layer(&"box".into()).is_none());
    h.undo(&mut p).unwrap();
    assert!(p.find_layer(&"box".into()).is_some());
    h.undo(&mut p).unwrap();
    assert_eq!(p, original);
    assert!(!h.can_undo());
}

#[test]
fn layer_values_set_in_one_batch_sort_their_keyframes_and_undo_as_one_step() {
    let mut p = example();
    let original = p.clone();
    let mut h = History::default();

    h.execute(
        &mut p,
        "Change title",
        vec![
            Command::SetLayerValue {
                layer: "title".into(),
                path: "text".into(),
                value: json!("Hello"),
            },
            Command::SetLayerValue {
                layer: "title".into(),
                path: "transform.position".into(),
                value: json!({"keyframes": [
                    {"t": "1s", "v": [0, 0]},
                    {"t": "0s", "v": [100, 100], "ease": "easeOutBack"}
                ]}),
            },
            // Adding a new field
            Command::SetLayerValue {
                layer: "title".into(),
                path: "max_width".into(),
                value: json!(600),
            },
        ],
    )
    .unwrap();

    let (comp, i) = p.find_layer(&"title".into()).unwrap();
    let title = &comp.layers[i];
    let LayerKind::Text(text) = &title.kind else {
        panic!()
    };
    assert_eq!(text.text, "Hello");
    assert_eq!(text.max_width, Some(600.0));
    // Keyframes must be sorted.
    let Property::Animated { keyframes } = &title.transform.position else {
        panic!()
    };
    assert!(keyframes[0].t < keyframes[1].t);

    h.undo(&mut p).unwrap();
    assert_eq!(p, original);
}

#[test]
fn failed_batch_leaves_document_untouched() {
    let mut p = example();
    let original = p.clone();
    let mut h = History::default();

    let err = h
        .execute(
            &mut p,
            "Broken",
            vec![
                Command::SetLayerValue {
                    layer: "title".into(),
                    path: "text".into(),
                    value: json!("Changed"),
                },
                Command::SetLayerValue {
                    layer: "title".into(),
                    path: "size".into(),
                    value: json!("too big"),
                },
            ],
        )
        .unwrap_err();
    assert!(matches!(err, CommandError::InvalidValue { .. }), "{err}");
    assert_eq!(p, original);
    assert!(!h.can_undo());
}

#[test]
fn an_id_a_missing_parent_a_bad_path_a_parent_with_children_and_a_taken_id_are_refused() {
    let mut p = example();
    let set = |path: &str, value| Command::SetLayerValue {
        layer: "title".into(),
        path: path.into(),
        value,
    };
    assert!(matches!(
        command::apply(&mut p, set("id", json!("x"))),
        Err(CommandError::ReadOnlyPath(..))
    ));
    assert!(matches!(
        command::apply(&mut p, set("parent", json!("missing"))),
        Err(CommandError::ParentNotFound { .. })
    ));
    assert!(matches!(
        command::apply(&mut p, set("transform.nope.x", json!(1))),
        Err(CommandError::InvalidPath(_))
    ));
    assert!(matches!(
        command::apply(
            &mut p,
            Command::RemoveLayer {
                layer: "card".into()
            }
        ),
        Err(CommandError::HasChildren { .. })
    ));
    assert!(matches!(
        command::apply(
            &mut p,
            Command::AddLayer {
                comp: "main".into(),
                index: None,
                overrides: Vec::new(),
                layer: Box::new(rect_layer("title")),
            }
        ),
        Err(CommandError::DuplicateLayerId(_))
    ));
}

#[test]
fn a_layer_is_active_from_its_start_until_the_composition_ends() {
    let p = example();
    let comp = p.main_composition().unwrap();
    let cta = comp.layer(&"cta".into()).unwrap();
    assert!(!cta.is_active(Time::from_millis(1399), comp.duration));
    assert!(cta.is_active(Time::from_millis(1400), comp.duration));
    assert!(!cta.is_active(comp.duration, comp.duration));
}

#[test]
fn composition_values_are_set_and_undone_and_a_refusal_names_what_can_change() {
    let mut p = example();
    let original = p.clone();
    let mut h = History::default();
    h.execute(
        &mut p,
        "Composition",
        vec![
            Command::SetCompValue {
                comp: "main".into(),
                path: "duration".into(),
                value: json!("6s"),
            },
            Command::SetCompValue {
                comp: "main".into(),
                path: "background".into(),
                value: json!("#112233"),
            },
        ],
    )
    .unwrap();
    let comp = p.main_composition().unwrap();
    assert_eq!(comp.duration, Time::from_millis(6000));
    assert_eq!(comp.layers.len(), 11, "layers should be preserved");
    h.undo(&mut p).unwrap();
    assert_eq!(p, original);

    let set = |path: &str, value| Command::SetCompValue {
        comp: "main".into(),
        path: path.into(),
        value,
    };
    let refused = command::apply(&mut p, set("layers", json!([]))).unwrap_err();
    assert!(matches!(refused, CommandError::ReadOnlyPath(..)));
    // The refusal names the fields that can be changed.
    assert!(
        refused
            .to_string()
            .contains("it can change: name, duration, background, markers, scenes, seamless_loop"),
        "{refused}"
    );
    assert!(matches!(
        command::apply(&mut p, set("duration", json!("0s"))),
        Err(CommandError::InvalidValue { .. })
    ));
    assert_eq!(p, original, "a failed command must not change the document");
}

#[test]
fn a_layer_property_is_read_at_a_time_and_an_unknown_one_is_refused() {
    use motioon_model::inspect::sample_layer_property;
    let p = example();
    let comp = p.main_composition().unwrap();
    let card = comp.layer(&"card".into()).unwrap();
    let at = |ms| Time::from_millis(ms);
    assert_eq!(
        sample_layer_property(card, "transform.position", at(0)).unwrap(),
        json!([540.0, 1150.0])
    );
    assert_eq!(
        sample_layer_property(card, "transform.position", at(800)).unwrap(),
        json!([540.0, 850.0])
    );
    assert_eq!(
        sample_layer_property(card, "opacity", at(600)).unwrap(),
        json!(1.0)
    );
    assert_eq!(
        sample_layer_property(card, "fill", at(0)).unwrap(),
        json!("#18181b")
    );
    assert!(sample_layer_property(card, "transform.nope", at(0)).is_err());
    assert!(sample_layer_property(card, "name", at(0)).is_err());
}

#[test]
fn markers_are_sorted_and_undoable() {
    let mut p = example();
    let main = p.main.clone();
    let undo = command::apply(
        &mut p,
        Command::SetCompValue {
            comp: main.clone(),
            path: "markers".into(),
            value: json!([{"time": "2s", "name": "drop"}, {"time": "0.5s"}]),
        },
    )
    .unwrap();
    let comp = p.main_composition().unwrap();
    assert_eq!(comp.markers.len(), 2);
    assert_eq!(comp.markers[0].time, Time::from_millis(500));
    assert_eq!(comp.markers[1].name, "drop");
    // Visible in the saved file, not written when empty.
    let json = serde_json::to_value(comp).unwrap();
    assert!(json.get("markers").is_some());
    command::apply(&mut p, undo).unwrap();
    let json = serde_json::to_value(p.main_composition().unwrap()).unwrap();
    assert!(json.get("markers").is_none());
}

#[test]
fn old_fill_and_stroke_paths_edit_paints_and_undo() {
    let mut p = example();
    let main = p.main.clone();
    let add = command::apply(
        &mut p,
        Command::AddLayer {
            comp: main,
            index: None,
            layer: Box::new(rect_layer("box")),
            overrides: Vec::new(),
        },
    );
    assert!(add.is_ok());
    let paints = |p: &Project| {
        let (c, i) = p.find_layer(&"box".into()).unwrap();
        let LayerKind::Shape(s) = &c.layers[i].kind else {
            panic!()
        };
        (s.fills.clone(), s.strokes.clone())
    };
    let set = |path: &str, value: serde_json::Value| Command::SetLayerValue {
        layer: "box".into(),
        path: path.into(),
        value,
    };
    // `fill` changes the color of the first fill; undo restores the old state.
    let undo = command::apply(&mut p, set("fill", json!("#ff0000"))).unwrap();
    assert_eq!(paints(&p).0, vec![Paint::solid("#ff0000".parse().unwrap())]);
    command::apply(&mut p, undo).unwrap();
    assert_eq!(paints(&p).0, vec![Paint::solid(Color::WHITE)]);
    // `stroke.color` on a shape without a stroke adds the first stroke; undo removes it.
    let undo = command::apply(&mut p, set("stroke.color", json!("#00ff00"))).unwrap();
    assert_eq!(paints(&p).1, vec![Paint::solid("#00ff00".parse().unwrap())]);
    command::apply(&mut p, undo).unwrap();
    assert!(paints(&p).1.is_empty());
    // `fill: null` removes the fill.
    command::apply(&mut p, set("fill", serde_json::Value::Null)).unwrap();
    assert!(paints(&p).0.is_empty());
    // The legacy path works for reading too.
    let undo = command::apply(&mut p, set("fills", json!(["#123456"]))).unwrap();
    let (c, i) = p.find_layer(&"box".into()).unwrap();
    assert_eq!(
        inspect::sample_layer_property(&c.layers[i], "fill", Time::ZERO).unwrap(),
        json!("#123456")
    );
    command::apply(&mut p, undo).unwrap();
}

#[test]
fn text_fills_strokes_and_the_legacy_color_path() {
    let mut p = example();
    let text = |p: &Project| -> TextLayer {
        let (c, i) = p.find_layer(&"title".into()).unwrap();
        let LayerKind::Text(t) = &c.layers[i].kind else {
            panic!("title is a text layer")
        };
        t.clone()
    };
    let set = |p: &mut Project, path: &str, value: serde_json::Value| {
        command::apply(
            p,
            Command::SetLayerValue {
                layer: "title".into(),
                path: path.into(),
                value,
            },
        )
        .unwrap_or_else(|e| panic!("{path}: {e}"))
    };
    // The legacy `color` path edits the first solid fill.
    set(&mut p, "color", json!("#ff0000"));
    assert_eq!(
        text(&p).primary_color(),
        Property::Static("#ff0000".parse().unwrap())
    );
    // Adding a stroke paint writes the whole outline, so `stroke.width` can then be edited.
    set(&mut p, "strokes", json!(["#000000"]));
    let json = serde_json::to_value(text(&p)).unwrap();
    assert_eq!(
        json["stroke"],
        json!({"width": 2.0, "align": "outside", "join": "round"})
    );
    set(&mut p, "stroke.width", json!(8));
    set(
        &mut p,
        "fills.0",
        json!({"type": "linear", "stops": [{"position": 0, "color": "#ffffff"}, {"position": 1, "color": "#000000"}]}),
    );
    let t = text(&p);
    assert_eq!(t.stroke.width, Property::Static(8.0));
    assert!(matches!(t.fills[0].kind, PaintKind::Linear { .. }));
    assert!(
        p.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        p.validate(motioon_model::Brand::empty())
    );
    // Round trip; an empty fill list stays empty (outline-only text).
    set(&mut p, "fills", json!([]));
    let back: Project = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
    assert!(text(&back).fills.is_empty());
    assert_eq!(text(&back).strokes.len(), 1);
}

#[test]
fn an_asset_a_layer_or_a_background_uses_is_not_removed_but_a_font_in_use_is() {
    let mut p: Project = serde_json::from_value(json!({
        "schema_version": SCHEMA_VERSION, "main": "main",
        "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
        "assets": [
            {"id": "clip", "path": "assets/clip.mp4", "kind": "video", "width": 16, "height": 9},
            {"id": "inter", "name": "Inter", "path": "assets/inter.ttf", "kind": "font"},
            {"id": "spare", "path": "assets/spare.png", "kind": "image", "width": 4, "height": 4}
        ],
        "compositions": [{"id": "main", "duration": "2s",
            "background": {"fill": "#000000", "media": {"asset": "clip"}},
            "layers": [{"id": "t", "kind": "text", "text": "Hi", "size": 40, "font": {"family": "inter"}}]}]
    }))
    .unwrap();
    assert_eq!(
        p.asset_users(&"clip".into()),
        vec![AssetUse::Background("main".into())]
    );
    assert_eq!(
        p.asset_users(&"inter".into()),
        vec![AssetUse::Font("main".into(), "t".into())]
    );
    let mut h = History::default();
    let remove = |id: &str| vec![Command::RemoveAsset { id: id.into() }];
    let refused = h.execute(&mut p, "Remove", remove("clip")).unwrap_err();
    assert!(refused.to_string().contains("main background"), "{refused}");
    h.execute(&mut p, "Remove", remove("spare")).unwrap();
    // A text in a font's family is drawn without the file: the font can go, and adding it
    // back is undone the same way.
    h.execute(&mut p, "Remove", remove("inter")).unwrap();
    assert_eq!(p.assets.len(), 1);
    h.undo(&mut p).unwrap();
    h.redo(&mut p).unwrap();
    assert_eq!(p.assets.len(), 1);
}

#[test]
fn a_sound_shifted_in_pitch_is_saved_and_a_shift_too_far_is_refused() {
    let doc = |pitch: serde_json::Value| -> Project {
        serde_json::from_value(json!({
            "schema_version": SCHEMA_VERSION, "name": "t", "main": "main",
            "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
            "assets": [{"id": "voice", "name": "voice", "path": "voice.m4a", "kind": "audio"}],
            "compositions": [{"id": "main", "duration": "2s", "layers": [
                {"id": "voice", "kind": "audio", "asset": "voice", "pitch": pitch}
            ]}]
        }))
        .unwrap()
    };
    let deeper = doc(json!(-3));
    let text = serde_json::to_string(&deeper).unwrap();
    assert!(text.contains("\"pitch\":-3.0"), "{text}");
    let back: Project = serde_json::from_str(&text).unwrap();
    assert_eq!(back, deeper);
    assert!(deeper.validate(Brand::empty()).is_empty());
    // None given is the sound as recorded, and is not written.
    assert!(
        !serde_json::to_string(&doc(json!(0)))
            .unwrap()
            .contains("pitch")
    );
    let issues = doc(json!(20)).validate(Brand::empty());
    assert!(
        issues
            .iter()
            .any(|i| i.message.contains("not between -12 and 12 semitones")),
        "{issues:?}"
    );
}

#[test]
fn a_fill_blended_with_what_is_under_it_is_saved_and_read_back() {
    let p: Project = serde_json::from_value(json!({
        "schema_version": SCHEMA_VERSION, "name": "t", "main": "main",
        "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
        "compositions": [{"id": "main", "duration": "2s", "layers": [
            {"id": "box", "kind": "shape", "shape": {"type": "rect", "size": [10, 10]},
             "fills": [{"type": "solid", "color": "#ff0000"},
                       {"type": "solid", "color": "#00ff00", "blend": "multiply"}]}
        ]}]
    }))
    .unwrap();
    let text = serde_json::to_string(&p).unwrap();
    assert!(text.contains("\"blend\":\"multiply\""), "{text}");
    // A normal paint does not write it.
    assert_eq!(text.matches("\"blend\"").count(), 1, "{text}");
    let back: Project = serde_json::from_str(&text).unwrap();
    assert_eq!(back, p);
}

#[test]
fn a_fill_taken_out_of_the_middle_comes_back_in_its_place_on_undo() {
    let mut p = example();
    let mut h = History::default();
    let fills = |p: &Project| {
        let (c, i) = p.find_layer(&"title".into()).unwrap();
        serde_json::to_value(&c.layers[i]).unwrap()["fills"].clone()
    };
    let set = |path: &str, value: serde_json::Value| {
        vec![Command::SetLayerValue {
            layer: "title".into(),
            path: path.into(),
            value,
        }]
    };
    h.execute(
        &mut p,
        "Fills",
        set("fills", json!(["#ff0000", "#00ff00", "#0000ff"])),
    )
    .unwrap();
    let three = fills(&p);
    h.execute(&mut p, "Remove", set("fills.0", serde_json::Value::Null))
        .unwrap();
    assert_eq!(fills(&p).as_array().unwrap().len(), 2, "{}", fills(&p));
    assert_eq!(fills(&p)[0], three[1]);
    h.undo(&mut p).unwrap();
    assert_eq!(fills(&p), three);
}

#[test]
fn pass_through_is_a_precomps_and_refused_on_another_layer_or_a_fill() {
    let mut p = example();
    let mut h = History::default();
    let set = |path: &str, value: serde_json::Value| {
        vec![Command::SetLayerValue {
            layer: "title".into(),
            path: path.into(),
            value,
        }]
    };
    h.execute(&mut p, "Blend", set("blend", json!("pass_through")))
        .unwrap();
    h.execute(&mut p, "Fill", set("fills.0.blend", json!("pass_through")))
        .unwrap();
    let issues: Vec<String> = p
        .validate(Brand::empty())
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(
        issues
            .iter()
            .any(|i| i.contains("layers[title].blend: pass_through is for a precomp")),
        "{issues:?}"
    );
    assert!(
        issues
            .iter()
            .any(|i| i.contains("fills[0].blend") && i.contains("not a fill")),
        "{issues:?}"
    );
}

#[test]
fn transitions_on_every_kind_of_layer_survive_a_save() {
    let mut p = example();
    let mut kinds = std::collections::BTreeSet::new();
    for comp in &mut p.compositions {
        for layer in &mut comp.layers {
            kinds.insert(layer.kind.id());
            layer.transition_in = Some(Transition::new(
                TransitionKind::ZoomIn,
                Time::from_millis(400),
            ));
            layer.transition_out = Some(Transition {
                kind: TransitionKind::SlideLeft,
                duration: Time::from_millis(250),
                ease: Some("easeOutCubic".parse().unwrap()),
            });
        }
    }
    assert_eq!(
        kinds.len(),
        LayerKind::NAMES.len(),
        "the fixture lacks a kind"
    );
    let text = serde_json::to_string(&p).unwrap();
    let back = read_document(&text).unwrap().0;
    assert_eq!(back, p);
}
