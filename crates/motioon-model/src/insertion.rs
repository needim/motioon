//! Putting a small document into a project as a precomp: a component of the app library
//! (a copy), a workspace component (linked, live) or a component package. Its contents become
//! a composition of their own shown by one precomp layer (enter it to change its layers),
//! with the variables they fill in added to the project when it has none of that id. Agents
//! and the editor put them in the same way, as one undo step.

use std::collections::HashSet;

use crate::command::Command;
use crate::document::{CompId, Layer, LayerId, LayerKind, Layout, PrecompLayer, Project, Variable};
use crate::naming::unique_id;
use crate::time::Time;

/// The commands that put small document `t` into composition `comp` from `start` as a copy:
/// its variables the project lacks, its layers as a composition of their own ("quote", or
/// "quote-2" when taken; layer ids already taken get "-2"…), and a precomp layer of it on top,
/// as long as the document, with a longer composition when it would not fit. `id` names its
/// composition and its precomp layer, `name` is shown for them. Returns the commands with the
/// id of the precomp layer.
pub fn insert_document(
    project: &Project,
    t: &Project,
    id: &str,
    name: &str,
    comp: &CompId,
    start: Time,
) -> Result<(Vec<Command>, LayerId), String> {
    let source = t
        .main_composition()
        .ok_or("the component has no composition")?;
    // Layer ids are unique across the project: new ones for those taken.
    let mut taken: HashSet<String> = project
        .compositions
        .iter()
        .flat_map(|c| c.layers.iter().map(|l| l.id.0.clone()))
        .collect();
    let mut fresh = |base: &str| {
        let new = unique_id(base, |id| taken.contains(id));
        taken.insert(new.clone());
        LayerId::from(new.as_str())
    };
    let renamed: Vec<(LayerId, LayerId)> = source
        .layers
        .iter()
        .map(|l| (l.id.clone(), fresh(&l.id.0)))
        .collect();
    let map = |id: &LayerId| {
        renamed
            .iter()
            .find(|(o, _)| o == id)
            .map(|(_, n)| n.clone())
    };
    let mut inner = source.clone();
    for l in &mut inner.layers {
        l.id = map(&l.id).expect("every layer was given an id");
        l.parent = l.parent.as_ref().and_then(map);
    }
    let comp_id = unique_id(id, |c| project.composition(&c.into()).is_some());
    inner.id = comp_id.as_str().into();
    inner.name = name.to_string();
    let length = inner.duration;
    precomp_insertion(
        project,
        comp,
        start,
        PrecompInsertion {
            variables: &t.variables,
            contents: vec![Command::AddComposition {
                composition: Box::new(inner),
            }],
            comp: comp_id.as_str().into(),
            length,
            layer: fresh(id),
            name,
        },
    )
}

/// A small document going into a composition as a precomp ([`precomp_insertion`]).
pub struct PrecompInsertion<'a> {
    /// The variables it uses: those the project lacks are added first.
    pub variables: &'a [Variable],
    /// What the project needs before the precomp layer: its composition(s), and what else
    /// they use (assets, format overrides).
    pub contents: Vec<Command>,
    /// The composition the precomp shows, and how long the layer lasts.
    pub comp: CompId,
    pub length: Time,
    /// The precomp layer's id and name.
    pub layer: LayerId,
    pub name: &'a str,
}

/// The commands that put a small document (a library or workspace component, a component
/// package) into composition `parent` from `start` as a precomp: the variables the project
/// lacks, its contents, a precomp layer of it on top, centered on the canvas in every
/// format, and a longer `parent` when it would not fit. Returns them with the layer's id.
pub fn precomp_insertion(
    project: &Project,
    parent: &CompId,
    start: Time,
    insertion: PrecompInsertion,
) -> Result<(Vec<Command>, LayerId), String> {
    let target = project
        .composition(parent)
        .ok_or_else(|| format!("no composition '{parent}'"))?;
    let mut commands: Vec<Command> = insertion
        .variables
        .iter()
        .filter(|v| !project.variables.iter().any(|p| p.id == v.id))
        .map(|v| Command::SetVariable {
            variable: v.clone(),
        })
        .collect();
    commands.extend(insertion.contents);
    let mut layer = Layer::new(
        insertion.name,
        LayerKind::Precomp(PrecompLayer::of(insertion.comp)),
    );
    layer.id = insertion.layer;
    layer.start = start;
    layer.duration = Some(insertion.length);
    layer.layout = Some(Layout::centered_on_canvas());
    let added = layer.id.clone();
    commands.push(Command::AddLayer {
        comp: parent.clone(),
        index: None,
        layer: Box::new(layer),
        overrides: Vec::new(),
    });
    let end = start + insertion.length;
    if end > target.duration {
        commands.push(Command::SetCompValue {
            comp: parent.clone(),
            path: "duration".into(),
            value: serde_json::Value::from(end.to_string()),
        });
    }
    Ok((commands, added))
}

/// The composition `comp` shows when it shows workspace component `component` (`doc`, its
/// document) live: the component's main composition, its layer ids led by the composition's
/// own ("lower-third-name"), so two of them in one project never share an id.
pub fn linked_composition(
    doc: &Project,
    comp: &CompId,
    name: &str,
    component: &str,
) -> Result<crate::document::Composition, String> {
    let source = doc
        .main_composition()
        .ok_or_else(|| format!("component '{component}' has no composition"))?;
    let rename = |id: &LayerId| LayerId::from(format!("{comp}-{id}").as_str());
    let mut inner = source.clone();
    for l in &mut inner.layers {
        l.id = rename(&l.id);
        l.parent = l.parent.as_ref().map(rename);
    }
    inner.id = comp.clone();
    inner.name = name.to_string();
    inner.scenes.clear();
    inner.component = Some(component.to_string());
    Ok(inner)
}

/// The commands that put workspace component `component` into composition `comp` from
/// `start`, live: its variables the project lacks, a composition linked to it ("lower-third",
/// numbered when taken) and a precomp layer of it on top. Returns them with the precomp
/// layer's id.
pub fn insert_component(
    project: &Project,
    doc: &Project,
    component: &str,
    name: &str,
    comp: &CompId,
    start: Time,
) -> Result<(Vec<Command>, LayerId), String> {
    let comp_id = unique_id(component, |c| project.composition(&c.into()).is_some());
    let inner = linked_composition(doc, &comp_id.as_str().into(), name, component)?;
    let taken: HashSet<String> = project
        .compositions
        .iter()
        .flat_map(|c| c.layers.iter().map(|l| l.id.0.clone()))
        .collect();
    let layer_id = unique_id(component, |id| {
        taken.contains(id) || inner.layers.iter().any(|l| l.id.0 == id)
    });
    let length = inner.duration;
    precomp_insertion(
        project,
        comp,
        start,
        PrecompInsertion {
            variables: &doc.variables,
            contents: vec![Command::AddComposition {
                composition: Box::new(inner),
            }],
            comp: comp_id.as_str().into(),
            length,
            layer: layer_id.as_str().into(),
            name,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_component_goes_in_twice_as_precomps_with_its_variables_once() {
        let mut p = crate::library::component("promo").unwrap().project();
        p.compositions[0].layers.clear();
        p.variables.clear();
        let main = p.main.clone();
        let at = Time::from_secs_f64(2.0);
        let mut added = Vec::new();
        for round in 0..2 {
            let (commands, layer) = crate::library::insert(&p, "lower-third", &main, at).unwrap();
            let vars = commands
                .iter()
                .filter(|c| matches!(c, Command::SetVariable { .. }))
                .count();
            assert_eq!(vars, if round == 0 { 3 } else { 0 });
            for c in commands {
                crate::command::apply(&mut p, c).unwrap();
            }
            added.push(layer);
        }
        assert_eq!(
            added,
            vec![LayerId::from("lower-third"), LayerId::from("lower-third-2")]
        );
        let comp = p.main_composition().unwrap();
        let second = comp.layer(&"lower-third-2".into()).unwrap();
        let crate::document::LayerKind::Precomp(pc) = &second.kind else {
            panic!()
        };
        assert_eq!(
            (pc.comp.0.as_str(), second.start, second.duration),
            ("lower-third-2", at, Some(Time::from_secs_f64(4.0)))
        );
        // Inside, the children follow their parent's new id.
        let inner = p.composition(&pc.comp).unwrap();
        let name = inner.layer(&"lt-name-2".into()).unwrap();
        assert_eq!(name.parent, Some("lt-bar-2".into()));
        assert_eq!(comp.duration, Time::from_secs_f64(6.0));
        assert!(
            p.validate(crate::Brand::empty()).is_empty(),
            "{:?}",
            p.validate(crate::Brand::empty())
        );
        assert!(
            crate::library::insert(&p, "wedding", &main, at)
                .unwrap_err()
                .contains("promo, quote")
        );
    }
}
