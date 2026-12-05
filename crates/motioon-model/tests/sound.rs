use motioon_model::{Compressor, LayerKind, Project, Reverb};
use serde_json::json;

fn project(sound: serde_json::Value) -> Project {
    let mut layer = json!({"id": "v", "kind": "audio", "asset": "a"});
    for (k, v) in sound.as_object().unwrap() {
        layer[k] = v.clone();
    }
    serde_json::from_value(json!({
        "schema_version": motioon_model::SCHEMA_VERSION,
        "formats": [{"id": "f", "width": 100, "height": 100}],
        "assets": [{"id": "a", "path": "a.wav", "kind": "audio", "duration": "2s"}],
        "main": "main",
        "compositions": [{"id": "main", "duration": "2s", "layers": [layer]}]
    }))
    .unwrap()
}

#[test]
fn a_compressor_and_a_reverb_survive_saving() {
    let p = project(json!({
        "compressor": {"threshold": -24, "ratio": 4, "attack": 5, "release": 200, "makeup": 6},
        "reverb": {"mix": 0.3, "size": 0.7, "damping": 0.2}
    }));
    let again: Project = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
    let LayerKind::Audio(a) = &again.compositions[0].layers[0].kind else {
        panic!()
    };
    assert_eq!(
        a.compressor,
        Some(Compressor {
            threshold: -24.0,
            ratio: 4.0,
            attack: 5.0,
            release: 200.0,
            makeup: 6.0
        })
    );
    assert_eq!(
        a.reverb,
        Some(Reverb {
            mix: 0.3,
            size: 0.7,
            damping: 0.2
        })
    );
    // A field left out is its default.
    let p = project(json!({"reverb": {"size": 1}}));
    let LayerKind::Audio(a) = &p.compositions[0].layers[0].kind else {
        panic!()
    };
    assert_eq!(
        a.reverb,
        Some(Reverb {
            size: 1.0,
            ..Reverb::default()
        })
    );
}

#[test]
fn a_version_5_document_opens_without_them() {
    let mut doc = serde_json::to_value(project(json!({}))).unwrap();
    doc["schema_version"] = json!(5);
    motioon_model::migrate::migrate(&mut doc).unwrap();
    let p: Project = serde_json::from_value(doc).unwrap();
    let LayerKind::Audio(a) = &p.compositions[0].layers[0].kind else {
        panic!()
    };
    assert!(a.compressor.is_none() && a.reverb.is_none());
}

#[test]
fn values_out_of_range_are_named() {
    let p = project(json!({"compressor": {"ratio": 0.5}, "reverb": {"mix": 2}}));
    let issues = format!("{:?}", p.validate(motioon_model::Brand::empty()));
    assert!(
        issues.contains("compressor.ratio") && issues.contains("reverb.mix"),
        "{issues}"
    );
}
