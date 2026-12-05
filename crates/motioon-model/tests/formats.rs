use std::path::PathBuf;

use motioon_model::*;
use serde_json::json;

/// The example project, with only its first format: tests are independent of the example's other formats.
fn example() -> Project {
    // Read, not opened: the fixture is never written (a migration would keep a backup).
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/project.json");
    let mut p = read_document(&std::fs::read_to_string(file).unwrap())
        .unwrap()
        .0;
    p.formats.truncate(1);
    p.formats[0].safe_area = None;
    p
}

fn square() -> Format {
    serde_json::from_value(
        json!({"id": "1x1", "name": "Square", "width": 1080, "height": 1080, "safe_area": "square"}),
    )
    .unwrap()
}

fn text_of(p: &Project, id: &str) -> String {
    let (comp, i) = p.find_layer(&id.into()).unwrap();
    match &comp.layers[i].kind {
        LayerKind::Text(t) => t.text.clone(),
        _ => panic!(),
    }
}

#[test]
fn overrides_apply_only_to_their_format() {
    let mut p = example();
    let mut h = History::default();
    h.execute(
        &mut p,
        "Square format",
        vec![
            Command::AddFormat {
                index: None,
                format: Box::new(square()),
            },
            Command::SetOverride {
                format: "1x1".into(),
                layer: "title".into(),
                path: "text".into(),
                value: json!("Square!"),
            },
        ],
    )
    .unwrap();
    assert!(p.validate(motioon_model::Brand::empty()).is_empty());
    let (sq, skipped) = p.for_format(&"1x1".into(), motioon_model::Brand::empty());
    assert!(skipped.is_empty());
    assert_eq!(text_of(&sq, "title"), "Square!");
    let (main, _) = p.for_format(&"9x16".into(), motioon_model::Brand::empty());
    assert_eq!(text_of(&main, "title"), "motioon");
    assert_eq!(
        text_of(&p, "title"),
        "motioon",
        "base document must not change"
    );

    // Removing the override and undoing
    command::apply(
        &mut p,
        Command::SetOverride {
            format: "1x1".into(),
            layer: "title".into(),
            path: "text".into(),
            value: json!(null),
        },
    )
    .unwrap();
    assert_eq!(
        text_of(
            &p.for_format(&"1x1".into(), motioon_model::Brand::empty()).0,
            "title"
        ),
        "motioon"
    );
    h.undo(&mut p).unwrap();
    assert_eq!(p.formats.len(), 1);
}

#[test]
fn invalid_override_is_rejected() {
    let mut p = example();
    command::apply(
        &mut p,
        Command::AddFormat {
            index: None,
            format: Box::new(square()),
        },
    )
    .unwrap();
    let err = command::apply(
        &mut p,
        Command::SetOverride {
            format: "1x1".into(),
            layer: "title".into(),
            path: "size".into(),
            value: json!("big"),
        },
    )
    .unwrap_err();
    assert!(matches!(err, CommandError::InvalidValue { .. }), "{err}");
    assert!(matches!(
        command::apply(
            &mut p,
            Command::SetOverride {
                format: "missing".into(),
                layer: "title".into(),
                path: "text".into(),
                value: json!("x")
            }
        ),
        Err(CommandError::FormatNotFound(_))
    ));
    for path in ["id", "kind"] {
        assert!(matches!(
            command::apply(
                &mut p,
                Command::SetOverride {
                    format: "1x1".into(),
                    layer: "title".into(),
                    path: path.into(),
                    value: json!("replacement")
                }
            ),
            Err(CommandError::ReadOnlyPath(..))
        ));
    }
    command::apply(
        &mut p,
        Command::SetOverride {
            format: "1x1".into(),
            layer: "title".into(),
            path: "parent".into(),
            value: json!("glow"),
        },
    )
    .unwrap();
    assert!(p.validate(motioon_model::Brand::empty()).is_empty());
    let (square, skipped) = p.for_format(&"1x1".into(), motioon_model::Brand::empty());
    assert!(skipped.is_empty());
    let (comp, i) = square.find_layer(&"title".into()).unwrap();
    assert_eq!(comp.layers[i].parent, Some("glow".into()));
    let (comp, i) = p.find_layer(&"title".into()).unwrap();
    assert_eq!(comp.layers[i].parent, Some("card".into()));
}

#[test]
fn safe_area_presets_scale_with_width() {
    let mut p = example();
    command::apply(
        &mut p,
        Command::SetFormatValue {
            format: "9x16".into(),
            path: "safe_area".into(),
            value: json!("reels"),
        },
    )
    .unwrap();
    let f = p.format(&"9x16".into()).unwrap();
    assert_eq!(f.safe_rect(), (60.0, 200.0, 940.0, 1500.0));

    let mut small: Format =
        serde_json::from_value(json!({"id": "s", "width": 540, "height": 960})).unwrap();
    small.id = "s".into();
    command::apply(
        &mut p,
        Command::AddFormat {
            index: None,
            format: Box::new(small),
        },
    )
    .unwrap();
    command::apply(
        &mut p,
        Command::SetFormatValue {
            format: "s".into(),
            path: "safe_area".into(),
            value: json!("reels"),
        },
    )
    .unwrap();
    assert_eq!(p.format(&"s".into()).unwrap().safe_area.unwrap().top, 100.0);
    assert!(
        command::apply(
            &mut p,
            Command::SetFormatValue {
                format: "s".into(),
                path: "safe_area".into(),
                value: json!("instagram-but-wrong")
            }
        )
        .is_err()
    );
}

#[test]
fn cannot_remove_last_format_and_remove_is_undoable() {
    let mut p = example();
    assert!(matches!(
        command::apply(
            &mut p,
            Command::RemoveFormat {
                format: "9x16".into()
            }
        ),
        Err(CommandError::LastFormat)
    ));
    command::apply(
        &mut p,
        Command::AddFormat {
            index: Some(0),
            format: Box::new(square()),
        },
    )
    .unwrap();
    assert_eq!(p.formats[0].id, FormatId::from("1x1"));
    let inv = command::apply(
        &mut p,
        Command::RemoveFormat {
            format: "1x1".into(),
        },
    )
    .unwrap();
    command::apply(&mut p, inv).unwrap();
    assert_eq!(
        p.formats[0].id,
        FormatId::from("1x1"),
        "the deleted format should return to the same position"
    );
}

#[test]
fn a_format_turned_off_keeps_its_overrides_and_comes_back_as_it_was() {
    let mut p = example();
    let mut sq = square();
    sq.overrides.push(Override {
        layer: "title".into(),
        path: "transform.position".into(),
        value: json!([540, 300]),
    });
    command::apply(
        &mut p,
        Command::AddFormat {
            index: None,
            format: Box::new(sq),
        },
    )
    .unwrap();
    let off = |on: bool| Command::SetFormatValue {
        format: "1x1".into(),
        path: "enabled".into(),
        value: json!(on),
    };
    let undo = command::apply(&mut p, off(false)).unwrap();
    assert!(!p.formats[1].enabled);
    assert_eq!(p.formats[1].overrides.len(), 1, "overrides kept");
    // Written to the file only when off, and read back.
    let json = serde_json::to_value(&p).unwrap();
    assert_eq!(json["formats"][1]["enabled"], json!(false));
    assert!(json["formats"][0].get("enabled").is_none());
    let back: Project = serde_json::from_value(json).unwrap();
    assert_eq!(back, p);
    // Undo turns it on again.
    command::apply(&mut p, undo).unwrap();
    assert!(p.formats[1].enabled);
    assert!(p.validate(motioon_model::Brand::empty()).is_empty());
}

#[test]
fn the_main_format_is_always_on() {
    let mut p = example();
    command::apply(
        &mut p,
        Command::AddFormat {
            index: None,
            format: Box::new(square()),
        },
    )
    .unwrap();
    let err = command::apply(
        &mut p,
        Command::SetFormatValue {
            format: "9x16".into(),
            path: "enabled".into(),
            value: json!(false),
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("main"), "{err}");
    // Nor does a format that is off become the main one by removing the main format.
    command::apply(
        &mut p,
        Command::SetFormatValue {
            format: "1x1".into(),
            path: "enabled".into(),
            value: json!(false),
        },
    )
    .unwrap();
    let err = command::apply(
        &mut p,
        Command::RemoveFormat {
            format: "9x16".into(),
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("turn it on first"), "{err}");
    assert_eq!(p.formats.len(), 2);
}

#[test]
fn a_value_inside_an_effect_only_one_format_has_is_set_in_that_format() {
    let mut p = example();
    command::apply(
        &mut p,
        Command::AddFormat {
            index: None,
            format: Box::new(square()),
        },
    )
    .unwrap();
    let set = |path: &str, value: serde_json::Value| Command::SetOverride {
        format: "1x1".into(),
        layer: "title".into(),
        path: path.into(),
        value,
    };
    // The square format gives the title a blur the layer itself doesn't have.
    command::apply(
        &mut p,
        set("effects", json!([{"type": "blur", "radius": 4.0}])),
    )
    .unwrap();
    let undo = command::apply(&mut p, set("effects.0.radius", json!(12.0))).unwrap();
    // Written inside the effects override: one override, the new radius.
    let square = p.format(&"1x1".into()).unwrap();
    assert_eq!(square.overrides.len(), 1, "{:?}", square.overrides);
    assert_eq!(square.overrides[0].value[0]["radius"], json!(12.0));
    let (view, skipped) = p.for_format(&"1x1".into(), motioon_model::Brand::empty());
    assert!(skipped.is_empty(), "{skipped:?}");
    let title = view
        .find_layer(&"title".into())
        .map(|(c, i)| c.layers[i].clone())
        .unwrap();
    assert_eq!(
        serde_json::to_value(&title.effects).unwrap()[0]["radius"],
        json!(12.0)
    );
    // Undo gives the effects override back as it was.
    command::apply(&mut p, undo).unwrap();
    let square = p.format(&"1x1".into()).unwrap();
    assert_eq!(square.overrides[0].value[0]["radius"], json!(4.0));
    // An effect no format has is still refused, naming the path.
    let err = command::apply(&mut p, set("effects.3.radius", json!(1.0))).unwrap_err();
    assert!(err.to_string().contains("effects.3.radius"), "{err}");
}

#[test]
fn editing_in_a_format_keeps_only_layout_in_it() {
    let mut p = example();
    command::apply(
        &mut p,
        Command::AddFormat {
            index: None,
            format: Box::new(square()),
        },
    )
    .unwrap();
    let edit = |format: &str, path: &str, value: serde_json::Value| Command::SetInFormat {
        format: format.into(),
        layer: "title".into(),
        path: path.into(),
        value,
    };
    let overrides = |p: &Project| -> Vec<String> {
        p.format(&"1x1".into())
            .unwrap()
            .overrides
            .iter()
            .map(|o| o.path.clone())
            .collect()
    };
    // Layout in the square format: only there.
    command::apply(&mut p, edit("1x1", "transform.position", json!([540, 300]))).unwrap();
    assert_eq!(overrides(&p), ["transform.position"]);
    // An effect in the square format: the layer's, every format has it.
    let undo = command::apply(
        &mut p,
        edit("1x1", "effects", json!([{"type": "blur", "radius": 6.0}])),
    )
    .unwrap();
    assert_eq!(overrides(&p), ["transform.position"]);
    let title = p
        .find_layer(&"title".into())
        .map(|(c, i)| c.layers[i].clone())
        .unwrap();
    assert_eq!(title.effects.len(), 1);
    // Undo takes it off the layer.
    command::apply(&mut p, undo).unwrap();
    let title = p
        .find_layer(&"title".into())
        .map(|(c, i)| c.layers[i].clone())
        .unwrap();
    assert!(title.effects.is_empty());
    // A path the format already overrides stays the format's own, layout or not.
    command::apply(
        &mut p,
        Command::SetOverride {
            format: "1x1".into(),
            layer: "title".into(),
            path: "opacity".into(),
            value: json!(0.5),
        },
    )
    .unwrap();
    command::apply(&mut p, edit("1x1", "opacity", json!(0.8))).unwrap();
    assert_eq!(
        p.format(&"1x1".into()).unwrap().overrides[1].value,
        json!(0.8)
    );
    // In the main format everything is the layer's.
    command::apply(&mut p, edit("9x16", "transform.position", json!([10, 10]))).unwrap();
    assert_eq!(overrides(&p), ["transform.position", "opacity"]);
}

#[test]
fn layout_roundtrips_and_orphan_overrides_are_ignored() {
    let mut p = example();
    command::apply(
        &mut p,
        Command::SetLayerValue {
            layer: "cta".into(),
            path: "layout".into(),
            value: json!({"h": "center", "v": "bottom"}),
        },
    )
    .unwrap();
    let (comp, i) = p.find_layer(&"cta".into()).unwrap();
    let layout = comp.layers[i].layout.unwrap();
    assert_eq!(
        (layout.h, layout.v, layout.area),
        (HAlign::Center, VAlign::Bottom, LayoutArea::Safe)
    );

    command::apply(
        &mut p,
        Command::AddFormat {
            index: None,
            format: Box::new(square()),
        },
    )
    .unwrap();
    command::apply(
        &mut p,
        Command::SetOverride {
            format: "1x1".into(),
            layer: "cta-label".into(),
            path: "text".into(),
            value: json!("Try"),
        },
    )
    .unwrap();
    // An orphaned override that may be left over in old documents.
    p.formats[1].overrides.push(Override {
        layer: "deleted".into(),
        path: "text".into(),
        value: json!("x"),
    });
    assert!(
        p.validate(motioon_model::Brand::empty()).is_empty(),
        "an override for a deleted layer must not invalidate the document"
    );
    let json = serde_json::to_string(&p).unwrap();
    assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
}

#[test]
fn removing_a_layer_removes_its_overrides_and_undo_restores_them() {
    let mut p = example();
    let mut h = History::default();
    h.execute(
        &mut p,
        "Square format",
        vec![
            Command::AddFormat {
                index: None,
                format: Box::new(square()),
            },
            Command::SetOverride {
                format: "1x1".into(),
                layer: "title".into(),
                path: "text".into(),
                value: json!("Square!"),
            },
            Command::SetOverride {
                format: "9x16".into(),
                layer: "title".into(),
                path: "opacity".into(),
                value: json!(0.5),
            },
        ],
    )
    .unwrap();
    let with_overrides = p.clone();

    h.execute(
        &mut p,
        "Delete",
        vec![Command::RemoveLayer {
            layer: "title".into(),
        }],
    )
    .unwrap();
    assert!(
        p.formats
            .iter()
            .all(|f| f.overrides.iter().all(|o| o.layer.0 != "title")),
        "the deleted layer's overrides should be removed too"
    );

    h.undo(&mut p).unwrap();
    assert_eq!(
        p, with_overrides,
        "undo should restore the layer and its overrides"
    );
    h.redo(&mut p).unwrap();
    h.undo(&mut p).unwrap();
    assert_eq!(p, with_overrides);
}

#[test]
fn orphan_overrides_can_be_cleared() {
    let mut p = example();
    p.formats[0].overrides.push(Override {
        layer: "deleted".into(),
        path: "text".into(),
        value: json!("x"),
    });
    let format = p.formats[0].id.clone();
    let mut h = History::default();
    h.execute(
        &mut p,
        "Clear",
        vec![Command::SetOverride {
            format,
            layer: "deleted".into(),
            path: "text".into(),
            value: serde_json::Value::Null,
        }],
    )
    .unwrap();
    assert!(p.formats[0].overrides.is_empty());
    // Undo also works fine (it doesn't need to bring back the orphaned override).
    h.undo(&mut p).unwrap();

    // Writing a value to a nonexistent layer is still an error.
    assert!(matches!(
        command::apply(
            &mut p,
            Command::SetOverride {
                format: "9x16".into(),
                layer: "missing".into(),
                path: "text".into(),
                value: json!("x"),
            },
        ),
        Err(CommandError::LayerNotFound(_))
    ));
}

#[test]
fn safe_presets_fit_aspect_and_recognize_old_values() {
    use motioon_model::SafePreset;
    let ids = |w, h| SafePreset::for_size(w, h).map(|p| p.id).collect::<Vec<_>>();
    assert!(ids(1080, 1920).contains(&"reels") && ids(720, 1280).contains(&"tiktok"));
    assert_eq!(ids(1080, 1350), ["feed"]);
    assert!(ids(1920, 1080).is_empty());
    let mut f: Format = serde_json::from_value(
        json!({"id": "v", "width": 1080, "height": 1920, "safe_area": "shorts"}),
    )
    .unwrap();
    assert_eq!(SafePreset::of(&f).map(|p| p.id), Some("shorts"));
    // A format saved with the previous version's Reels values also counts as Reels.
    f.safe_area = Some(SafeArea {
        top: 220.0,
        right: 120.0,
        bottom: 420.0,
        left: 60.0,
    });
    assert_eq!(SafePreset::of(&f).map(|p| p.id), Some("reels"));
    f.safe_area = Some(SafeArea {
        top: 10.0,
        right: 10.0,
        bottom: 10.0,
        left: 10.0,
    });
    assert!(SafePreset::of(&f).is_none());
}

#[test]
fn a_safe_area_set_by_name_must_be_for_the_formats_ratio() {
    use motioon_model::SafePreset;
    let set = |format: &str, name: &str| {
        let mut p = example();
        let mut wide = p.formats[0].clone();
        wide.id = "wide".into();
        (wide.width, wide.height) = (1920, 1080);
        p.formats.push(wide);
        command::apply(
            &mut p,
            Command::SetFormatValue {
                format: format.into(),
                path: "safe_area".into(),
                value: json!(name),
            },
        )
        .map(|_| p)
    };
    let main = example().formats[0].id.to_string();
    let p = set(&main, "facebook_story").unwrap();
    assert_eq!(
        p.formats[0].safe_area,
        SafeArea::preset("instagram_story", 1080)
    );
    assert!(set("wide", "none").is_ok());
    let Err(CommandError::InvalidValue { reason, .. }) = set("wide", "reels") else {
        panic!("reels on a 16:9 format");
    };
    assert!(reason.contains("no platform preset fits"), "{reason}");
    let err = SafePreset::resolve("square", 1080, 1920).unwrap_err();
    assert!(err.contains("Options for this size: reels"), "{err}");
    assert!(
        SafePreset::resolve("flying", 1080, 1920)
            .unwrap_err()
            .contains("tiktok")
    );
}

#[test]
fn all_formats_are_the_ones_that_are_on_and_a_missing_one_names_the_others() {
    let mut p = example();
    let mut off = square();
    off.enabled = false;
    p.formats.push(off);
    let on: Vec<FormatId> = p
        .formats
        .iter()
        .filter(|f| f.enabled)
        .map(|f| f.id.clone())
        .collect();
    assert_eq!(p.formats_named(&[" ALL ".into()]), on);
    let off = p.formats[1].id.clone();
    // One turned off is had by its name, trimmed.
    assert_eq!(
        p.formats_named(&[format!(" {} ", off.0)]),
        vec![off.clone()]
    );
    assert!(p.format_or_list(&off).is_ok());
    let err = p.format_or_list(&FormatId("4x5".into())).unwrap_err();
    assert!(err.starts_with("format not found: 4x5. Formats: "), "{err}");
    assert!(err.contains(&off.0), "{err}");
}
