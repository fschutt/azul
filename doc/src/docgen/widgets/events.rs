//! The "Wiring up" section of the widgets page: every variant of `EventFilter` and of the enums it
//! wraps (hover, focus, window, component, application, external), grouped from the basic events
//! (click, mouse over) to the complex ones.
//!
//! The text is the one of api.json. The order and the groups are one list,
//! `doc/widgets/events.toml`: an entry is the name of a variant and stands for the variant of
//! every enum that has it (`MouseDown` is a hover, a focus and a window event). A variant that is
//! in no group, or in two, fails the build, so a new event has to be placed.

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde_derive::Deserialize;

use super::catalog::first_sentence;
use crate::api::VersionData;

/// One group of the list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EventGroup {
    pub title: String,
    /// The names of the variants, in the order of the page.
    pub events: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct File {
    group: Vec<EventGroup>,
}

/// The enum of the events a callback can listen to.
const ROOT: &str = "EventFilter";

/// An enum that has a variant of the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    /// The api.json class, `HoverEventFilter`.
    pub class: String,
    /// The word on the link: `Hover`.
    pub label: String,
}

/// One entry of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub scopes: Vec<Scope>,
    /// The first sentence of the docs of the variant in api.json; empty if it has none.
    pub doc: String,
}

/// One group of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    pub rows: Vec<Row>,
}

/// The list of the groups.
#[must_use]
pub fn path() -> PathBuf {
    super::def::defs_dir().join("events.toml")
}

/// Reads the groups from `path`.
///
/// # Errors
/// The file is missing or is no list of groups.
pub fn load(path: &Path) -> Result<Vec<EventGroup>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file: File = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(file.group)
}

/// `EventFilter`, then the enums its variants wrap, in the order of api.json.
fn enums(version: &VersionData) -> Vec<String> {
    let mut out = vec![ROOT.to_string()];
    if let Some((_, _, class)) = version.find_class(ROOT) {
        for variants in class.enum_fields.iter().flatten() {
            for v in variants.values() {
                if let Some(t) = &v.r#type {
                    if !out.contains(t) {
                        out.push(t.clone());
                    }
                }
            }
        }
    }
    out
}

/// Every variant name of the enums, with the enums that have it and the docs of the first.
fn variants(version: &VersionData) -> IndexMap<String, (Vec<Scope>, String)> {
    let mut out: IndexMap<String, (Vec<Scope>, String)> = IndexMap::new();
    for class_name in enums(version) {
        let Some((_, _, class)) = version.find_class(&class_name) else {
            continue;
        };
        let label = if class_name == ROOT {
            class_name.clone()
        } else {
            class_name
                .strip_suffix("EventFilter")
                .unwrap_or(&class_name)
                .to_string()
        };
        for variants in class.enum_fields.iter().flatten() {
            for (name, data) in variants {
                let entry = out
                    .entry(name.clone())
                    .or_insert_with(|| (Vec::new(), String::new()));
                entry.0.push(Scope {
                    class: class_name.clone(),
                    label: label.clone(),
                });
                if entry.1.is_empty() {
                    if let Some(doc) = &data.doc {
                        entry.1 = first_sentence(doc);
                    }
                }
            }
        }
    }
    out
}

/// The sections of the page: the groups of `groups` with the variants of api.json in them.
///
/// # Errors
/// A variant is in no group or in two groups, or a group names a variant that does not exist.
pub fn sections(version: &VersionData, groups: &[EventGroup]) -> Result<Vec<Section>, String> {
    let all = variants(version);
    let mut errors = Vec::new();
    for name in all.keys() {
        let in_groups: Vec<&str> = groups
            .iter()
            .filter(|g| g.events.contains(name))
            .map(|g| g.title.as_str())
            .collect();
        match in_groups.len() {
            0 => errors.push(format!(
                "the event {name} is in no group: add it to doc/widgets/events.toml"
            )),
            1 => {}
            _ => errors.push(format!(
                "the event {name} is in several groups: {}",
                in_groups.join(", ")
            )),
        }
    }
    for g in groups {
        for (i, name) in g.events.iter().enumerate() {
            if !all.contains_key(name) {
                errors.push(format!(
                    "`{name}` of the group `{}` is no variant of {ROOT} or of the enums it wraps",
                    g.title
                ));
            }
            if g.events[..i].contains(name) {
                errors.push(format!("{name} is twice in the group `{}`", g.title));
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(groups
        .iter()
        .map(|g| Section {
            title: g.title.clone(),
            rows: g
                .events
                .iter()
                .filter_map(|name| {
                    all.get(name).map(|(scopes, doc)| Row {
                        name: name.clone(),
                        scopes: scopes.clone(),
                        doc: doc.clone(),
                    })
                })
                .collect(),
        })
        .collect())
}

#[cfg(test)]
#[path = "events_test.rs"]
mod events_test;
