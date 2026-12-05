//! The app library: components, skills and generators that ship with motioon and grow with
//! its releases. Each has an id and a version (`lower-third@1`); a workspace forks one (a copy
//! it owns, recording where it came from), and a newer version in a later release shows as an
//! update the person or the agent may apply. The components are small documents in
//! `resources/library/components/` (put into a project as a precomp, [`insert`]), the skills
//! are in `resources/library/skills/` and the generators are the recipes of
//! [`crate::generators`].

use crate::command::Command;
use crate::document::{CompId, LayerId, Project};
use crate::time::Time;

/// A component of the library: its id, name, what it is for and its document.
pub struct Component {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    json: &'static str,
}

/// The library's components, with a frame of each in the same folder (`<id>.png`).
pub const COMPONENTS: [Component; 4] = [
    Component {
        id: "promo",
        name: "Product promo",
        about: "product, price and a button over a soft glow",
        json: include_str!("../../../resources/library/components/promo.json"),
    },
    Component {
        id: "quote",
        name: "Quote card",
        about: "a quote and its author on paper",
        json: include_str!("../../../resources/library/components/quote.json"),
    },
    Component {
        id: "lower-third",
        name: "Lower third",
        about: "a name and a role sliding in over a video",
        json: include_str!("../../../resources/library/components/lower-third.json"),
    },
    Component {
        id: "sale",
        name: "Sale",
        about: "a big SALE, the discount and until when",
        json: include_str!("../../../resources/library/components/sale.json"),
    },
];

impl Component {
    /// The component's document, as written.
    pub fn json(&self) -> &'static str {
        self.json
    }

    /// The component's document.
    pub fn project(&self) -> Project {
        // Written at the version they were made in: brought up to this one as any document.
        crate::read_document(self.json)
            .map(|(doc, _)| doc)
            .expect("the library's components are valid documents")
    }
}

/// The library's component with this id; an error lists them.
pub fn component(id: &str) -> Result<&'static Component, String> {
    let id = id.split('@').next().unwrap_or(id);
    COMPONENTS.iter().find(|c| c.id == id).ok_or_else(|| {
        let ids: Vec<&str> = COMPONENTS.iter().map(|c| c.id).collect();
        format!(
            "the library has no component '{id}'. Options: {}",
            ids.join(", ")
        )
    })
}

/// The commands that put a copy of library component `id` into composition `comp` from
/// `start` ([`crate::insertion::insert_document`]). Returns them with the precomp layer's id.
pub fn insert(
    project: &Project,
    id: &str,
    comp: &CompId,
    start: Time,
) -> Result<(Vec<Command>, LayerId), String> {
    let found = component(id)?;
    crate::insertion::insert_document(project, &found.project(), found.id, found.name, comp, start)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Component,
    Skill,
    Generator,
}

impl ItemKind {
    pub const ALL: [ItemKind; 3] = [ItemKind::Component, ItemKind::Skill, ItemKind::Generator];

    /// The kind a word names: its label, or the label with an "s" ("skills").
    pub fn from_label(word: &str) -> Option<ItemKind> {
        let word = word.trim().to_lowercase();
        let word = word.strip_suffix('s').unwrap_or(&word);
        Self::ALL.into_iter().find(|k| k.label() == word)
    }

    /// The labels, for a refusal or a description ("component, skill, generator").
    pub fn options() -> String {
        Self::ALL.map(ItemKind::label).join(", ")
    }

    pub fn label(self) -> &'static str {
        match self {
            ItemKind::Component => "component",
            ItemKind::Skill => "skill",
            ItemKind::Generator => "generator",
        }
    }
}

/// A piece of the library.
#[derive(Clone, Debug)]
pub struct Item {
    pub id: &'static str,
    pub kind: ItemKind,
    pub version: u32,
    pub name: &'static str,
    /// What it is for, in a line.
    pub about: &'static str,
    /// A component's document (JSON) or a skill's SKILL.md.
    pub text: &'static str,
    /// A skill's `generator.js` ("" for none).
    pub generator: &'static str,
}

impl Item {
    /// "lower-third@1".
    pub fn tag(&self) -> String {
        format!("{}@{}", self.id, self.version)
    }
}

/// The library's skills: id, name, what it is for, SKILL.md and its generator ("" for none).
const SKILLS: [(&str, &str, &str, &str, &str); 3] = [
    (
        "product-launch",
        "Product launch",
        "A short launch film for a feature, a release or a beta: one idea carried through, the product doing it, one call to action.",
        include_str!("../../../resources/library/skills/product-launch/SKILL.md"),
        "",
    ),
    (
        "how-to",
        "How-to",
        "One task in numbered steps, a recap card at the end.",
        include_str!("../../../resources/library/skills/how-to/SKILL.md"),
        include_str!("../../../resources/library/skills/how-to/generator.js"),
    ),
    (
        "podcast-clip",
        "Podcast clip",
        "A vertical clip from a long recording, with captions and an end card.",
        include_str!("../../../resources/library/skills/podcast-clip/SKILL.md"),
        "",
    ),
];

/// Everything in the library, components first.
pub fn items() -> Vec<Item> {
    let mut out: Vec<Item> = COMPONENTS
        .iter()
        .map(|c| Item {
            id: c.id,
            kind: ItemKind::Component,
            version: 1,
            name: c.name,
            about: c.about,
            text: c.json(),
            generator: "",
        })
        .collect();
    out.extend(
        SKILLS
            .iter()
            .map(|&(id, name, about, text, generator)| Item {
                id,
                kind: ItemKind::Skill,
                version: version_of(text).unwrap_or(1),
                name,
                about,
                text,
                generator,
            }),
    );
    out.extend(crate::generators::RECIPES.iter().map(|r| Item {
        id: r.id,
        kind: ItemKind::Generator,
        version: 1,
        name: r.title,
        about: r.about,
        text: crate::generators::SOURCE,
        generator: "",
    }));
    out
}

/// The library item with this id (or "id@version"); an error lists them.
pub fn item(id: &str) -> Result<Item, String> {
    let id = id.split('@').next().unwrap_or(id);
    items().into_iter().find(|i| i.id == id).ok_or_else(|| {
        format!(
            "the library has no '{id}'. Options: {}",
            items()
                .iter()
                .map(|i| format!("{} ({})", i.id, i.kind.label()))
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

/// Items as earlier releases had them: (tag, text). A release that brings a new version of
/// an item adds the text it replaced here, so a fork of the older version merges with the
/// newer one instead of being replaced ([`update_fork`]).
pub const PAST: &[(&str, &str)] = &[
    // Version 2 added the generator and the line pointing to it.
    (
        "how-to@1",
        include_str!("../../../resources/library/past/how-to@1.md"),
    ),
    // Version 2 starts from a direction (an idea carried through) instead of fixed scenes.
    (
        "product-launch@1",
        include_str!("../../../resources/library/past/product-launch@1.md"),
    ),
];
/// Skills' generators as earlier releases had them: (tag, generator.js), as [`PAST`].
pub const PAST_GENERATORS: &[(&str, &str)] = &[("how-to@1", ""), ("product-launch@1", "")];

/// The text of a library item at a version ("lower-third@1"): the current one, or one kept
/// from an earlier release.
pub fn text_at(tag: &str) -> Option<&'static str> {
    let (id, version) = tag.split_once('@')?;
    let version: u32 = version.parse().ok()?;
    if let Some(item) = items()
        .into_iter()
        .find(|i| i.id == id && i.version == version)
    {
        return Some(item.text);
    }
    PAST.iter().find(|(t, _)| *t == tag).map(|(_, text)| *text)
}

/// A skill's generator at a version, as [`text_at`].
pub fn generator_at(tag: &str) -> Option<&'static str> {
    let (id, version) = tag.split_once('@')?;
    let version: u32 = version.parse().ok()?;
    if let Some(item) = items()
        .into_iter()
        .find(|i| i.id == id && i.version == version)
    {
        return Some(item.generator);
    }
    PAST_GENERATORS
        .iter()
        .find(|(t, _)| *t == tag)
        .map(|(_, g)| *g)
}

/// A skill's generator brought to `item`'s: merged line by line with the workspace's changes
/// as its SKILL.md is, or the library's when the version it came from is not known.
pub fn update_generator(
    item: &Item,
    forked_from: Option<&str>,
    ours: &str,
    discard_changes: bool,
) -> crate::merge::Merged<String> {
    match forked_from
        .and_then(generator_at)
        .filter(|_| !discard_changes)
    {
        Some(base) => crate::merge::text(base, ours, item.generator),
        None => crate::merge::Merged {
            value: item.generator.to_string(),
            conflicts: Vec::new(),
        },
    }
}

/// A fork brought to a newer version of its library item.
#[derive(Clone, Debug, PartialEq)]
pub struct ForkUpdate {
    /// The fork's new text (a component's JSON, a skill's SKILL.md).
    pub text: String,
    /// Where the workspace and the library changed the same thing differently: the
    /// workspace's value was kept there.
    pub conflicts: Vec<String>,
    /// Whether the fork's own changes were merged in. `false`: the version it was forked from
    /// is not known (or `discard_changes`), so it became the library's text as it is.
    pub merged: bool,
}

/// `ours` (a fork of `forked_from`, as the workspace changed it) brought to `item`: what the
/// workspace changed is kept where the library did not change the same thing.
pub fn update_fork(
    item: &Item,
    forked_from: Option<&str>,
    ours: &str,
    discard_changes: bool,
) -> ForkUpdate {
    let replaced = ForkUpdate {
        text: item.text.to_string(),
        conflicts: Vec::new(),
        merged: false,
    };
    let Some(base) = forked_from.and_then(text_at).filter(|_| !discard_changes) else {
        return replaced;
    };
    match item.kind {
        ItemKind::Skill => {
            let m = crate::merge::text(base, ours, item.text);
            ForkUpdate {
                text: m.value,
                conflicts: m.conflicts,
                merged: true,
            }
        }
        ItemKind::Component | ItemKind::Generator => {
            let parse = |t: &str| serde_json::from_str::<serde_json::Value>(t).ok();
            let (Some(b), Some(o), Some(t)) = (parse(base), parse(ours), parse(item.text)) else {
                return replaced;
            };
            let m = crate::merge::json(&b, &o, &t);
            // Nothing new for the fork: its text as it was, not written out again.
            if m.value == o {
                return ForkUpdate {
                    text: ours.to_string(),
                    conflicts: m.conflicts,
                    merged: true,
                };
            }
            match serde_json::to_string_pretty(&m.value) {
                Ok(text) => ForkUpdate {
                    text,
                    conflicts: m.conflicts,
                    merged: true,
                },
                Err(_) => replaced,
            }
        }
    }
}

/// What forking a library item does to a workspace: the change, and what an update did to the
/// workspace's copy (`None` for a new fork or a generator replaced).
#[derive(Clone, Debug)]
pub struct Forked {
    pub command: crate::workspace::WorkspaceCommand,
    pub updated: Option<ForkUpdate>,
}

/// Why [`fork`] changed nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum ForkRefusal {
    /// The workspace has its own copy already, and no update was asked for. `forked_from` is
    /// the library version it came from (`None`: its own).
    AlreadyForked { forked_from: Option<String> },
    /// The workspace's copy is the library's version already.
    Current,
}

/// Where the workspace's copy of a library item stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForkState {
    NotForked,
    /// In the workspace, at the library's version (or at one its tag does not say).
    Current,
    /// The library has a newer version than the copy, which is at this one.
    Behind(u32),
}

/// Where the workspace's copy of `item` stands. The copy is the one [`fork`] forks into and
/// updates: the component, skill or generator with the item's id. Its version is the one in
/// the tag it was forked from; a copy whose tag says none is not taken for behind.
pub fn fork_state(w: &crate::workspace::Workspace, item: &Item) -> ForkState {
    let copy: Option<Option<&str>> = match item.kind {
        ItemKind::Generator => w
            .generators
            .iter()
            .find(|g| g.id == item.id)
            .map(|g| g.origin.as_deref()),
        ItemKind::Component => w
            .components
            .iter()
            .find(|c| c.id == item.id)
            .map(|c| c.forked_from.as_deref()),
        ItemKind::Skill => w
            .skills
            .iter()
            .find(|s| s.id == item.id)
            .map(|s| s.forked_from.as_deref()),
    };
    match copy {
        None => ForkState::NotForked,
        Some(tag) => match tag.and_then(version_in) {
            Some(v) if v < item.version => ForkState::Behind(v),
            _ => ForkState::Current,
        },
    }
}

/// The library item the workspace's copy `id` (of `kind`) is behind: `None` when it is not a
/// library item's copy or is up to date.
pub fn update_for(w: &crate::workspace::Workspace, kind: ItemKind, id: &str) -> Option<Item> {
    item(id)
        .ok()
        .filter(|i| i.kind == kind && i.id == id)
        .filter(|i| matches!(fork_state(w, i), ForkState::Behind(_)))
}

/// Forks `item` into workspace `w`: a copy of its own that remembers which version it came
/// from. With `update`, a copy the workspace has already is brought to `item`'s version,
/// keeping the workspace's changes ([`update_fork`]; `discard_changes` takes the library's as
/// it is). A generator has no changes of the workspace's to keep: it is replaced.
pub fn fork(
    w: &crate::workspace::Workspace,
    item: &Item,
    update: bool,
    discard_changes: bool,
) -> Result<Forked, ForkRefusal> {
    use crate::workspace::{Component, Skill, WorkspaceCommand};
    let at_tag = |from: Option<&str>| from == Some(item.tag().as_str());
    match item.kind {
        ItemKind::Generator => {
            let mut generators = w.generators.clone();
            let generator = crate::generators::builtin(item.id).expect("library generator");
            match generators.iter_mut().find(|g| g.id == item.id) {
                Some(g) if !update => Err(ForkRefusal::AlreadyForked {
                    forked_from: g.origin.clone(),
                }),
                Some(g) => {
                    *g = generator;
                    Ok(Forked {
                        command: WorkspaceCommand::SetGenerators { generators },
                        updated: None,
                    })
                }
                None => {
                    generators.push(generator);
                    Ok(Forked {
                        command: WorkspaceCommand::SetGenerators { generators },
                        updated: None,
                    })
                }
            }
        }
        ItemKind::Component => {
            let mut components = w.components.clone();
            let mut updated = None;
            match components.iter_mut().find(|c| c.id == item.id) {
                Some(c) if !update => {
                    return Err(ForkRefusal::AlreadyForked {
                        forked_from: c.forked_from.clone(),
                    });
                }
                Some(c) => {
                    let up = update_fork(item, c.forked_from.as_deref(), &c.doc, discard_changes);
                    if up.text == c.doc && at_tag(c.forked_from.as_deref()) {
                        return Err(ForkRefusal::Current);
                    }
                    *c = Component {
                        doc: up.text.clone(),
                        forked_from: Some(item.tag()),
                        packaged: c.packaged && up.merged,
                        ..c.clone()
                    };
                    updated = Some(up);
                }
                None => components.push(Component {
                    id: item.id.into(),
                    name: item.name.into(),
                    about: item.about.into(),
                    forked_from: Some(item.tag()),
                    made_from: None,
                    doc: item.text.into(),
                    packaged: false,
                }),
            }
            Ok(Forked {
                command: WorkspaceCommand::SetComponents { components },
                updated,
            })
        }
        ItemKind::Skill => {
            let mut skills = w.skills.clone();
            let mut updated = None;
            match skills.iter_mut().find(|s| s.id == item.id) {
                Some(s) if !update => {
                    return Err(ForkRefusal::AlreadyForked {
                        forked_from: s.forked_from.clone(),
                    });
                }
                Some(s) => {
                    let mut up =
                        update_fork(item, s.forked_from.as_deref(), &s.text, discard_changes);
                    let generator = update_generator(
                        item,
                        s.forked_from.as_deref(),
                        &s.generator,
                        discard_changes,
                    );
                    up.conflicts.extend(
                        generator
                            .conflicts
                            .iter()
                            .map(|c| format!("generator.js {c}")),
                    );
                    if up.text == s.text
                        && generator.value == s.generator
                        && at_tag(s.forked_from.as_deref())
                    {
                        return Err(ForkRefusal::Current);
                    }
                    *s = Skill {
                        id: s.id.clone(),
                        forked_from: Some(item.tag()),
                        text: up.text.clone(),
                        generator: generator.value,
                    };
                    updated = Some(up);
                }
                None => skills.push(Skill {
                    id: item.id.into(),
                    forked_from: Some(item.tag()),
                    text: item.text.into(),
                    generator: item.generator.into(),
                }),
            }
            Ok(Forked {
                command: WorkspaceCommand::SetSkills { skills },
                updated,
            })
        }
    }
}

/// The `version:` of a skill's frontmatter.
fn version_of(text: &str) -> Option<u32> {
    frontmatter(text, "version").and_then(|v| v.parse().ok())
}

/// A field of a SKILL.md's frontmatter (`name`, `description`, `version`).
pub fn frontmatter(text: &str, key: &str) -> Option<String> {
    let body = text.strip_prefix("---\n")?;
    let end = body.find("\n---")?;
    body[..end].lines().find_map(|l| {
        l.strip_prefix(&format!("{key}:"))
            .map(|v| v.trim().trim_matches('"').to_string())
    })
}

/// The version in a fork's origin ("lower-third@1" → 1).
pub fn version_in(tag: &str) -> Option<u32> {
    tag.split_once('@').and_then(|(_, v)| v.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_library_component_is_a_valid_document() {
        for c in &COMPONENTS {
            let p = c.project();
            assert!(
                p.validate(crate::Brand::empty()).is_empty(),
                "{}: {:?}",
                c.id,
                p.validate(crate::Brand::empty())
            );
        }
    }

    #[test]
    fn the_workspaces_copy_of_an_item_is_found_by_its_id_and_behind_by_its_tag() {
        use crate::workspace::{Skill, Workspace};
        let item = Item {
            version: 2,
            ..item("how-to").unwrap()
        };
        let skill = |id: &str, tag: Option<&str>| Skill {
            id: id.into(),
            forked_from: tag.map(str::to_string),
            text: String::new(),
            generator: String::new(),
        };
        let mut w = Workspace::default();
        assert_eq!(fork_state(&w, &item), ForkState::NotForked);
        // Another skill forked from it is not its copy: forking goes to the id.
        w.skills.push(skill("my-how-to", Some("how-to@1")));
        assert_eq!(fork_state(&w, &item), ForkState::NotForked);
        w.skills.push(skill("how-to", Some("how-to@1")));
        assert_eq!(fork_state(&w, &item), ForkState::Behind(1));
        assert_eq!(
            fork_state(
                &w,
                &Item {
                    version: 1,
                    ..item.clone()
                }
            ),
            ForkState::Current
        );
        // A tag that does not say its version is not taken for behind.
        w.skills[1].forked_from = Some("how-to".into());
        assert_eq!(fork_state(&w, &item), ForkState::Current);
        assert_eq!(ItemKind::from_label(" Skills"), Some(ItemKind::Skill));
        assert_eq!(ItemKind::from_label("generator"), Some(ItemKind::Generator));
        assert_eq!(ItemKind::from_label("template"), None);
    }

    #[test]
    fn a_fork_keeps_its_changes_when_its_library_item_moves_on() {
        let skill = items().into_iter().find(|i| i.id == "how-to").unwrap();
        let tag = skill.tag();
        // A newer version than the fork's, as a later release would bring it.
        let newer = Item {
            version: skill.version + 1,
            text: Box::leak(format!("{}\nEnd on the brand's logo.\n", skill.text).into_boxed_str()),
            ..skill.clone()
        };
        assert!(
            skill.generator.contains("params.steps"),
            "how-to carries its generator"
        );
        let ours = skill.text.replacen("---\n", "---\nowner: Acme\n", 2);
        let up = update_fork(&newer, Some(&tag), &ours, false);
        assert!(up.merged && up.conflicts.is_empty(), "{up:?}");
        assert!(
            up.text.contains("owner: Acme") && up.text.ends_with("End on the brand's logo.\n"),
            "{}",
            up.text
        );
        // Unknown origin, or asked to: the library's text as it is.
        assert_eq!(
            update_fork(&newer, Some("how-to@0"), &ours, false).text,
            newer.text
        );
        assert_eq!(
            update_fork(&newer, Some(&tag), &ours, true).text,
            newer.text
        );
    }

    #[test]
    fn a_fork_is_made_once_then_only_updated_when_asked_and_behind() {
        use crate::workspace::{Workspace, WorkspaceCommand};
        let mut w = Workspace::default();
        for item in items() {
            let forked = fork(&w, &item, false, false).unwrap();
            assert!(forked.updated.is_none(), "{}", item.id);
            match forked.command {
                WorkspaceCommand::SetComponents { components } => w.components = components,
                WorkspaceCommand::SetSkills { skills } => w.skills = skills,
                WorkspaceCommand::SetGenerators { generators } => w.generators = generators,
                other => panic!("{other:?}"),
            }
        }
        for item in items() {
            assert!(
                matches!(
                    fork(&w, &item, false, false),
                    Err(ForkRefusal::AlreadyForked { .. })
                ),
                "{}",
                item.id
            );
            match item.kind {
                // A generator is replaced, where it was.
                ItemKind::Generator => {
                    let at = w.generators.iter().position(|g| g.id == item.id);
                    let Ok(Forked {
                        command: WorkspaceCommand::SetGenerators { generators },
                        ..
                    }) = fork(&w, &item, true, false)
                    else {
                        panic!("{}", item.id)
                    };
                    assert_eq!(generators.iter().position(|g| g.id == item.id), at);
                }
                _ => assert_eq!(
                    fork(&w, &item, true, false).err(),
                    Some(ForkRefusal::Current),
                    "{}",
                    item.id
                ),
            }
        }
    }

    #[test]
    fn the_library_has_components_and_skills_with_versions() {
        let all = items();
        assert!(
            all.iter()
                .any(|i| i.kind == ItemKind::Component && i.tag() == "lower-third@1")
        );
        let skill = item("product-launch@1").unwrap();
        assert_eq!(skill.kind, ItemKind::Skill);
        assert_eq!(
            frontmatter(skill.text, "name").as_deref(),
            Some("product-launch")
        );
        assert!(
            item("nope")
                .unwrap_err()
                .contains("Options: promo (component)")
        );
        for i in all.iter().filter(|i| i.kind == ItemKind::Component) {
            serde_json::from_str::<crate::Project>(i.text)
                .unwrap_or_else(|e| panic!("{}: {e}", i.id));
        }
    }
}
