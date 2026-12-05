use motioon_model::*;
use serde_json::json;

fn project() -> Project {
    serde_json::from_value(json!({
        "schema_version": SCHEMA_VERSION,
        "formats": [{"id": "9x16", "width": 1080, "height": 1920}],
        "variables": [
            {"id": "product", "type": "text", "value": "Kahve"},
            {"id": "price", "type": "number", "value": 99},
            {"id": "accent", "type": "color", "value": "#ff0000"}
        ],
        "brand": {
            "colors": [{"id": "primary", "value": "#8b5cf6"}],
            "fonts": [{"id": "heading", "family": "Avenir Next", "weight": 800}]
        },
        "main": "main",
        "compositions": [
            {"id": "main", "duration": "3s", "background": {"var": "brand.primary"}, "layers": [
                {"id": "title", "kind": "text", "text": "{{product}} sadece {{price}} TL",
                 "font": {"brand": "heading"}, "size": 80, "color": {"var": "accent"}},
                {"id": "tag", "kind": "precomp", "comp": "tag-comp"}
            ]},
            {"id": "tag-comp", "duration": "2s", "layers": [
                {"id": "tag-bg", "kind": "shape", "shape": {"type": "rect", "size": [300, 100]},
                 "fill": {"var": "brand.primary"}}
            ]}
        ]
    }))
    .unwrap()
}

fn text(p: &Project, id: &str) -> TextLayer {
    let (c, i) = p.find_layer(&id.into()).unwrap();
    match &c.layers[i].kind {
        LayerKind::Text(t) => t.clone(),
        _ => panic!(),
    }
}

#[test]
fn bindings_resolve_to_static_values() {
    let p = project();
    assert!(
        p.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        p.validate(motioon_model::Brand::empty())
    );
    // An unresolved document keeps its bindings and writes them to JSON as-is (the legacy text
    // `color` is written as the first fill).
    let json = serde_json::to_value(&p).unwrap();
    assert_eq!(
        json["compositions"][0]["layers"][0]["fills"][0]["color"],
        json!({"var": "accent"})
    );

    let (r, problems) = p.for_format(&"9x16".into(), motioon_model::Brand::empty());
    assert!(problems.is_empty(), "{problems:?}");
    let t = text(&r, "title");
    assert_eq!(t.text, "Kahve sadece 99 TL");
    assert_eq!(
        t.primary_color(),
        Property::Static("#ff0000".parse().unwrap())
    );
    assert_eq!(
        (t.font.family.as_str(), t.font.weight),
        ("Avenir Next", 800.0)
    );
    assert_eq!(
        r.main_composition().unwrap().background,
        motioon_model::Background::color("#8b5cf6".parse().unwrap())
    );
    // A layer inside a precomp is resolved too.
    let (c, i) = r.find_layer(&"tag-bg".into()).unwrap();
    let LayerKind::Shape(s) = &c.layers[i].kind else {
        panic!()
    };
    assert_eq!(
        s.fills,
        vec![motioon_model::Paint::solid("#8b5cf6".parse().unwrap())]
    );
}

#[test]
fn changing_a_variable_changes_the_output() {
    let mut p = project();
    let inv = command::apply(
        &mut p,
        Command::SetVariable {
            variable: serde_json::from_value(
                json!({"id": "product", "type": "text", "value": "Çay"}),
            )
            .unwrap(),
        },
    )
    .unwrap();
    assert_eq!(
        text(
            &p.for_format(&"9x16".into(), motioon_model::Brand::empty())
                .0,
            "title"
        )
        .text,
        "Çay sadece 99 TL"
    );
    command::apply(&mut p, inv).unwrap();
    assert_eq!(
        text(
            &p.for_format(&"9x16".into(), motioon_model::Brand::empty())
                .0,
            "title"
        )
        .text,
        "Kahve sadece 99 TL"
    );
}

#[test]
fn unknown_bindings_are_reported() {
    let mut p = project();
    command::apply(
        &mut p,
        Command::SetLayerValue {
            layer: "title".into(),
            path: "text".into(),
            value: json!("{{missing}} hello"),
        },
    )
    .unwrap();
    command::apply(
        &mut p,
        Command::SetLayerValue {
            layer: "tag-bg".into(),
            path: "fill".into(),
            value: json!({"var": "brand.missing"}),
        },
    )
    .unwrap();
    let issues: Vec<String> = p
        .validate(motioon_model::Brand::empty())
        .iter()
        .map(|i| i.to_string())
        .collect();
    let all = issues.join("\n");
    assert!(all.contains("'{{missing}}'"), "{all}");
    assert!(all.contains("brand.missing"), "{all}");
}

#[test]
fn precomp_cycles_and_missing_comps_are_rejected() {
    let mut p = project();
    // tag-comp → main (main already contains tag-comp): cycle
    p.compositions[1].layers.push(
        serde_json::from_value(json!({"id": "loop", "kind": "precomp", "comp": "main"})).unwrap(),
    );
    let all: String = p
        .validate(motioon_model::Brand::empty())
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all.contains("cycle"), "{all}");

    let mut p = project();
    p.compositions[0].layers[1] =
        serde_json::from_value(json!({"id": "tag", "kind": "precomp", "comp": "missing"})).unwrap();
    let all: String = p
        .validate(motioon_model::Brand::empty())
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all.contains("composition 'missing' does not exist"),
        "{all}"
    );
}

#[test]
fn a_composition_in_use_stays_and_adding_one_or_clearing_the_brand_is_undone() {
    let mut p = project();
    assert!(matches!(
        command::apply(
            &mut p,
            Command::RemoveComposition {
                comp: "tag-comp".into()
            }
        ),
        Err(CommandError::CompositionInUse(_))
    ));
    assert!(matches!(
        command::apply(
            &mut p,
            Command::RemoveComposition {
                comp: "main".into()
            }
        ),
        Err(CommandError::CompositionInUse(_))
    ));
    let extra: Composition =
        serde_json::from_value(json!({"id": "extra", "duration": "1s"})).unwrap();
    let inv = command::apply(
        &mut p,
        Command::AddComposition {
            composition: Box::new(extra),
        },
    )
    .unwrap();
    assert!(p.composition(&"extra".into()).is_some());
    command::apply(&mut p, inv).unwrap();
    assert!(p.composition(&"extra".into()).is_none());

    let brand_inv = command::apply(
        &mut p,
        Command::SetBrand {
            brand: Brand::default(),
        },
    )
    .unwrap();
    assert!(
        !p.validate(motioon_model::Brand::empty()).is_empty(),
        "bindings cannot resolve once brand colors are removed"
    );
    command::apply(&mut p, brand_inv).unwrap();
    assert!(p.validate(motioon_model::Brand::empty()).is_empty());
}

#[test]
fn text_spans_survive_loading_and_format_resolution() {
    let file = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/project.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    for comp in doc["compositions"].as_array_mut().unwrap() {
        for layer in comp["layers"].as_array_mut().unwrap() {
            if layer["id"] == "title" {
                layer["spans"] = serde_json::json!([{"match": "oo", "color": "#ff0000"}]);
            }
        }
    }
    let project: Project = serde_json::from_value(doc).unwrap();
    let spans = |p: &Project| match &p
        .find_layer(&"title".into())
        .map(|(c, i)| &c.layers[i].kind)
    {
        Some(LayerKind::Text(t)) => t.spans.len(),
        _ => panic!("no title"),
    };
    assert_eq!(spans(&project), 1, "lost while loading");
    let format = project.formats[0].id.clone();
    assert_eq!(
        spans(&project.for_format(&format, motioon_model::Brand::empty()).0),
        1,
        "lost while resolving the format"
    );
}

#[test]
fn a_span_color_is_a_hex_or_bound_to_the_brand_and_saves_as_written() {
    let mut p = project();
    let spans = json!([
        {"match": "sadece", "color": "#ff0000"},
        {"match": "TL", "color": {"var": "brand.primary"}}
    ]);
    command::apply(
        &mut p,
        Command::SetLayerValue {
            layer: "title".into(),
            path: "spans".into(),
            value: spans.clone(),
        },
    )
    .unwrap();
    // Saved as written: the hex a plain string (as files before it hold), the binding a var.
    let saved = serde_json::to_value(&p).unwrap();
    let title = saved["compositions"][0]["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == "title")
        .unwrap()
        .clone();
    assert_eq!(title["spans"], spans);
    let back: Project = serde_json::from_value(saved).unwrap();
    assert_eq!(back, p, "read back the same");
    // Resolved for a format, the bound one is the brand's color.
    let format = p.formats[0].id.clone();
    let (resolved, problems) = p.for_format(&format, motioon_model::Brand::empty());
    assert!(problems.is_empty(), "{problems:?}");
    let Some(LayerKind::Text(t)) = resolved
        .find_layer(&"title".into())
        .map(|(c, i)| c.layers[i].kind.clone())
    else {
        panic!("no title")
    };
    assert_eq!(
        t.spans[1].color,
        Some(Property::Static("#8b5cf6".parse().unwrap()))
    );
}

#[test]
fn text_decoration_case_and_tabular_numbers_survive_saving_and_format_resolution() {
    let file = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/project.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    for comp in doc["compositions"].as_array_mut().unwrap() {
        for layer in comp["layers"].as_array_mut().unwrap() {
            if layer["id"] == "title" {
                layer["decoration"] = "underline".into();
                layer["case"] = "upper".into();
                layer["tabular_numbers"] = true.into();
            }
        }
    }
    let project: Project = serde_json::from_value(doc).unwrap();
    let title = |p: &Project| match &p
        .find_layer(&"title".into())
        .map(|(c, i)| &c.layers[i].kind)
    {
        Some(LayerKind::Text(t)) => t.clone(),
        _ => panic!("no title"),
    };
    let check = |p: &Project, when: &str| {
        let t = title(p);
        assert_eq!(
            t.decoration,
            motioon_model::TextDecoration::Underline,
            "{when}"
        );
        assert_eq!(t.case, motioon_model::TextCase::Upper, "{when}");
        assert!(t.tabular_numbers, "{when}");
    };
    check(&project, "loading");
    let saved: Project = serde_json::from_str(&serde_json::to_string(&project).unwrap()).unwrap();
    check(&saved, "saving");
    let format = project.formats[0].id.clone();
    check(
        &project.for_format(&format, motioon_model::Brand::empty()).0,
        "resolving the format",
    );

    // A text without them is written as before: nothing new in old files.
    let plain = serde_json::to_value(title(
        &serde_json::from_str::<Project>(
            &std::fs::read_to_string(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../tests/fixtures/full.motioon/project.json"),
            )
            .unwrap(),
        )
        .unwrap(),
    ))
    .unwrap();
    for key in ["decoration", "case", "tabular_numbers"] {
        assert!(plain.get(key).is_none(), "{key} written for a plain text");
    }
}

#[test]
fn a_text_curve_survives_saving_and_format_resolution_and_is_kept_in_range() {
    let file = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/project.json");
    let read = || -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap()
    };
    let with_curve = |curve: serde_json::Value| -> Project {
        let mut doc = read();
        for comp in doc["compositions"].as_array_mut().unwrap() {
            for layer in comp["layers"].as_array_mut().unwrap() {
                if layer["id"] == "title" {
                    layer["curve"] = curve.clone();
                }
            }
        }
        serde_json::from_value(doc).unwrap()
    };
    let curve = |p: &Project| match &p
        .find_layer(&"title".into())
        .map(|(c, i)| &c.layers[i].kind)
    {
        Some(LayerKind::Text(t)) => t.curve.clone(),
        _ => panic!("no title"),
    };

    let project = with_curve(json!(-120));
    assert!(
        project.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        project.validate(motioon_model::Brand::empty())
    );
    assert_eq!(curve(&project), Property::Static(-120.0));
    let saved: Project = serde_json::from_str(&serde_json::to_string(&project).unwrap()).unwrap();
    assert_eq!(curve(&saved), Property::Static(-120.0), "saving");
    let format = project.formats[0].id.clone();
    assert_eq!(
        curve(&project.for_format(&format, motioon_model::Brand::empty()).0),
        Property::Static(-120.0),
        "resolving the format"
    );

    // Animated: the bend can open or close over time.
    let animated = with_curve(json!({"keyframes": [{"t": "0s", "v": 0}, {"t": "1s", "v": 360}]}));
    assert!(
        animated.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        animated.validate(motioon_model::Brand::empty())
    );
    assert!(curve(&animated).is_animated());

    // More than a full circle is refused, and the message says the range.
    let issues = with_curve(json!(400)).validate(motioon_model::Brand::empty());
    assert!(
        issues
            .iter()
            .any(|i| format!("{i:?}").contains("-360..360")),
        "{issues:?}"
    );

    // A straight text does not write it.
    let plain: Project = serde_json::from_value(read()).unwrap();
    let title = match &plain
        .find_layer(&"title".into())
        .map(|(c, i)| &c.layers[i].kind)
    {
        Some(LayerKind::Text(t)) => serde_json::to_value(t).unwrap(),
        _ => panic!("no title"),
    };
    assert!(
        title.get("curve").is_none(),
        "curve written for a straight text"
    );
}

#[test]
fn a_text_path_survives_saving_and_format_resolution_and_is_checked() {
    let file = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/project.json");
    let with = |set: &dyn Fn(&mut serde_json::Value)| -> Project {
        let mut doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        for comp in doc["compositions"].as_array_mut().unwrap() {
            for layer in comp["layers"].as_array_mut().unwrap() {
                if layer["id"] == "title" {
                    set(layer);
                }
            }
        }
        serde_json::from_value(doc).unwrap()
    };
    let path = |p: &Project| match &p
        .find_layer(&"title".into())
        .map(|(c, i)| &c.layers[i].kind)
    {
        Some(LayerKind::Text(t)) => t.path.clone(),
        _ => panic!("no title"),
    };
    let project = with(&|l| {
        l["path"] = json!({"shape": {"type": "ellipse", "size": [600, 600], "start": 180, "end": 360},
            "offset": {"keyframes": [{"t": "0s", "v": 0}, {"t": "2s", "v": 0.5}]}, "flip": true});
    });
    assert!(
        project.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        project.validate(motioon_model::Brand::empty())
    );
    let p = path(&project).expect("a path");
    assert!(p.flip && p.offset.is_animated());
    assert_eq!(p.shape.type_name(), "ellipse");
    let saved: Project = serde_json::from_str(&serde_json::to_string(&project).unwrap()).unwrap();
    assert_eq!(path(&saved), Some(p.clone()), "saving");
    let format = project.formats[0].id.clone();
    assert_eq!(
        path(&project.for_format(&format, motioon_model::Brand::empty()).0),
        Some(p),
        "resolving the format"
    );

    // A path line needs two points; a text on a path is not curved as well.
    let issues = with(&|l| {
        l["path"] = json!({"shape": {"type": "path", "points": [{"position": [0, 0]}]}});
    })
    .validate(motioon_model::Brand::empty());
    assert!(
        issues
            .iter()
            .any(|i| format!("{i:?}").contains("path.shape.points")),
        "{issues:?}"
    );
    let issues = with(&|l| {
        l["curve"] = json!(90);
        l["path"] = json!({"shape": {"type": "ellipse", "size": [300, 300]}});
    })
    .validate(motioon_model::Brand::empty());
    assert!(
        issues
            .iter()
            .any(|i| format!("{i:?}").contains("set curve to 0 or remove the path")),
        "{issues:?}"
    );
}

#[test]
fn shown_text_changes_case_but_not_positions() {
    let text = |case: &str, text: &str| -> String {
        let layer: motioon_model::TextLayer =
            serde_json::from_value(serde_json::json!({"text": text, "size": 40, "case": case}))
                .unwrap();
        let shown = layer.shown_text().into_owned();
        assert_eq!(shown.len(), text.len(), "byte length changed for {text:?}");
        assert!(
            text.char_indices()
                .map(|(i, _)| i)
                .eq(shown.char_indices().map(|(i, _)| i)),
            "character positions changed for {text:?}"
        );
        shown
    };
    assert_eq!(text("none", "Night Signal"), "Night Signal");
    assert_eq!(text("upper", "Night signal 20%"), "NIGHT SIGNAL 20%");
    assert_eq!(text("lower", "Night SIGNAL"), "night signal");
    assert_eq!(
        text("title", "voices after dark\ndon't stop"),
        "Voices After Dark\nDon't Stop"
    );
    // A letter whose capital is longer stays as it is, so nothing after it moves.
    assert_eq!(text("upper", "straße çay"), "STRAßE ÇAY");
}

#[test]
fn a_brand_font_can_have_the_layers_own_weight() {
    use motioon_model::FontSpec;
    let read = |v: serde_json::Value| serde_json::from_value::<FontSpec>(v).unwrap();
    let written = |f: &FontSpec| serde_json::to_value(f).unwrap();

    // The role alone: family and weight come from the brand kit.
    let role = read(serde_json::json!({"brand": "heading"}));
    assert!(!role.own_weight);
    assert_eq!(written(&role), serde_json::json!({"brand": "heading"}));
    // With a weight: that weight is the layer's own, and it is kept.
    let own = read(serde_json::json!({"brand": "heading", "weight": 500}));
    assert!(own.own_weight && own.weight == 500.0);
    assert_eq!(
        written(&own),
        serde_json::json!({"brand": "heading", "weight": 500.0})
    );
    // What older documents carry next to the role (the defaults) is not the layer's own.
    let old =
        read(serde_json::json!({"brand": "heading", "family": "Helvetica Neue", "weight": 400}));
    assert!(!old.own_weight);
    assert_eq!(written(&old), serde_json::json!({"brand": "heading"}));
    // A family of its own is written in full, as before.
    let plain = read(serde_json::json!({"family": "Inter", "weight": 700}));
    assert_eq!(
        written(&plain),
        serde_json::json!({"family": "Inter", "weight": 700.0})
    );

    // Resolved against the brand kit: the family from the role, the weight only if the
    // layer has none of its own.
    let file = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/project.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    for comp in doc["compositions"].as_array_mut().unwrap() {
        for layer in comp["layers"].as_array_mut().unwrap() {
            if layer["id"] == "title" {
                layer["font"] = serde_json::json!({"brand": "heading", "weight": 300});
            }
            if layer["id"] == "subtitle" {
                layer["font"] = serde_json::json!({"brand": "heading"});
            }
        }
    }
    let project: Project = serde_json::from_value(doc).unwrap();
    let heading = project
        .brand
        .fonts
        .iter()
        .find(|f| f.id == "heading")
        .unwrap()
        .clone();
    let resolved = project
        .for_format(
            &project.formats[0].id.clone(),
            motioon_model::Brand::empty(),
        )
        .0;
    let font = |id: &str| match &resolved
        .find_layer(&id.into())
        .map(|(c, i)| &c.layers[i].kind)
    {
        Some(LayerKind::Text(t)) => t.font.clone(),
        _ => panic!("no {id}"),
    };
    assert_eq!(
        (font("title").family, font("title").weight),
        (heading.family.clone(), 300.0)
    );
    assert_eq!(
        (font("subtitle").family, font("subtitle").weight),
        (heading.family, heading.weight)
    );
}

#[test]
fn a_styled_part_has_its_own_case_and_line() {
    let layer: motioon_model::TextLayer = serde_json::from_value(serde_json::json!({
        "text": "save 20% today", "size": 40, "case": "upper",
        "spans": [{"match": "20% today", "case": "none", "decoration": "underline"}]
    }))
    .unwrap();
    // The layer is in capitals, the part stays as typed.
    assert_eq!(layer.shown_text(), "SAVE 20% today");
    let span = &layer.spans[0];
    assert_eq!(
        span.decoration,
        Some(motioon_model::TextDecoration::Underline)
    );
    assert!(!span.is_plain());
    // Written and read back.
    let again: motioon_model::TextLayer =
        serde_json::from_value(serde_json::to_value(&layer).unwrap()).unwrap();
    assert_eq!(again.spans, layer.spans);

    // The other way round: only the part in capitals.
    let layer: motioon_model::TextLayer = serde_json::from_value(serde_json::json!({
        "text": "save 20% today", "size": 40,
        "spans": [{"match": "save", "case": "upper"}]
    }))
    .unwrap();
    assert_eq!(layer.shown_text(), "SAVE 20% today");
}

#[test]
fn a_document_with_the_old_locked_lists_still_loads() {
    // Layers used to carry the paths the user set by hand ("locked"), which agents could
    // not change. The lists are gone; a document that has them still opens.
    let file = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/full.motioon/project.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    for comp in doc["compositions"].as_array_mut().unwrap() {
        for layer in comp["layers"].as_array_mut().unwrap() {
            layer["locked"] = serde_json::json!(["text", "transform.position"]);
        }
    }
    let project: Project = serde_json::from_value(doc).unwrap();
    assert!(
        project.validate(motioon_model::Brand::empty()).is_empty(),
        "{:?}",
        project.validate(motioon_model::Brand::empty())
    );
}

#[test]
fn a_binding_that_finds_nothing_names_what_can_be_bound() {
    let said = |p: &Project| {
        p.validate(motioon_model::Brand::empty())
            .iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut p = project();
    let size = |p: &mut Project, value: serde_json::Value| {
        command::apply(
            p,
            Command::SetLayerValue {
                layer: "title".into(),
                path: "size".into(),
                value,
            },
        )
        .unwrap();
    };
    // The role is there without a size: said so, with what to do.
    size(&mut p, json!({"var": "brand.heading.size"}));
    assert!(
        said(&p).contains("the brand type role 'heading' has no size"),
        "{}",
        said(&p)
    );
    // A name that is nothing: the names there are.
    size(&mut p, json!({"var": "acent"}));
    assert!(
        said(&p).contains("named 'acent'. Options: product, price, accent, brand.primary"),
        "{}",
        said(&p)
    );
}
