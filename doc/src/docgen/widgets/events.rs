//! The "Wiring up" section of the widgets page: every variant of `EventFilter` and of the enums it
//! wraps (hover, focus, window, component, application, external), grouped from the basic events
//! (click, mouse over) to the complex ones.
//!
//! The text is the one of api.json. The order and the groups are one list,
//! `doc/widgets/events.toml`: an entry is the name of a variant and stands for the variant of
//! every enum that has it (`MouseDown` is a hover, a focus and a window event). A variant that is
//! in no group, or in two, fails the build, so a new event has to be placed.
//!
//! The page prints a bullet list. A filter is `Enum::Variant` with its own description. Filters
//! of one group that share a description are one bullet: the first in full, the next ones as
//! `::Variant` while the enum stays the same. The name of a filter links to its variant in the API
//! pages.
//!
//! Under a bullet the page lists the methods of `CallbackInfo` that belong to its events
//! (`doc/widgets/related.toml`, see [`super::related`]). An event is listed once in a group: under
//! the first bullet that has it, not again under the same event of another enum.

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde_derive::Deserialize;

use super::{
    catalog::first_sentence,
    related::{Method, Related},
};
use crate::api::VersionData;

/// One group of the list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EventGroup {
    pub title: String,
    /// One sentence under the title; the group has none when it is absent.
    #[serde(default)]
    pub intro: Option<String>,
    /// The names of the variants, in the order of the page.
    pub events: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct File {
    group: Vec<EventGroup>,
}

/// The enum of the events a callback can listen to.
const ROOT: &str = "EventFilter";

/// One event filter: a variant of an enum, with its own description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// The api.json class, `HoverEventFilter`.
    pub class: String,
    /// The variant, `MouseOver`.
    pub variant: String,
    /// The first sentence of the docs of the variant in api.json; empty if it has none.
    pub doc: String,
}

/// The filters of one group that say the same, as one bullet of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bullet {
    /// In the order of the group; never empty.
    pub filters: Vec<Filter>,
    /// The description they share; empty if they have none.
    pub doc: String,
    /// The events of the bullet whose methods are listed under it: the ones no earlier bullet of
    /// the group has.
    pub related_for: Vec<String>,
    /// The methods of `CallbackInfo` of those events, each once, in the order of the events.
    pub related: Vec<Method>,
}

/// The name of a filter as a bullet prints it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name<'a> {
    /// The api.json class of the filter: the enum its link goes to.
    pub class: &'a str,
    /// The variant its link goes to.
    pub variant: &'a str,
    /// The text of the link.
    pub text: String,
}

impl Bullet {
    /// The name of each filter as the bullet prints it: the first in full
    /// (`EventFilter::Hover`), the next ones as `::Focus` while the class is the one before.
    #[must_use]
    pub fn names(&self) -> Vec<Name<'_>> {
        let mut out = Vec::with_capacity(self.filters.len());
        let mut before: Option<&str> = None;
        for f in &self.filters {
            let text = if before == Some(f.class.as_str()) {
                format!("::{}", f.variant)
            } else {
                format!("{}::{}", f.class, f.variant)
            };
            out.push(Name {
                class: f.class.as_str(),
                variant: f.variant.as_str(),
                text,
            });
            before = Some(f.class.as_str());
        }
        out
    }
}

/// One group of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    /// The sentence under the title, if the group has one.
    pub intro: Option<String>,
    pub bullets: Vec<Bullet>,
}

/// One bullet for each distinct description, in the order of the first filter that has it. A
/// filter without a description is a bullet of its own: nothing is said twice there.
#[must_use]
pub fn bullets(filters: Vec<Filter>) -> Vec<Bullet> {
    let mut out: Vec<Bullet> = Vec::new();
    for f in filters {
        let shared = if f.doc.is_empty() {
            None
        } else {
            out.iter().position(|b| b.doc == f.doc)
        };
        match shared {
            Some(i) => out[i].filters.push(f),
            None => out.push(Bullet {
                doc: f.doc.clone(),
                filters: vec![f],
                related_for: Vec::new(),
                related: Vec::new(),
            }),
        }
    }
    out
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

/// Every variant name of the enums, with the filter of each enum that has it, in the order of
/// api.json.
fn variants(version: &VersionData) -> IndexMap<String, Vec<Filter>> {
    let mut out: IndexMap<String, Vec<Filter>> = IndexMap::new();
    for class_name in enums(version) {
        let Some((_, _, class)) = version.find_class(&class_name) else {
            continue;
        };
        for variants in class.enum_fields.iter().flatten() {
            for (name, data) in variants {
                out.entry(name.clone()).or_default().push(Filter {
                    class: class_name.clone(),
                    variant: name.clone(),
                    doc: data.doc.as_deref().map(first_sentence).unwrap_or_default(),
                });
            }
        }
    }
    out
}

/// Every variant name of `EventFilter` and of the enums it wraps.
#[must_use]
pub fn event_names(version: &VersionData) -> std::collections::BTreeSet<String> {
    variants(version).into_keys().collect()
}

/// Puts the methods of each event under the first bullet that has it.
fn attach_related(bullets: &mut [Bullet], related: &Related) {
    let mut listed: Vec<String> = Vec::new();
    for bullet in bullets {
        for f in &bullet.filters {
            if listed.contains(&f.variant) {
                continue;
            }
            listed.push(f.variant.clone());
            let methods = related.of(&f.variant);
            if methods.is_empty() {
                continue;
            }
            bullet.related_for.push(f.variant.clone());
            for m in methods {
                if !bullet.related.iter().any(|x| x.name == m.name) {
                    bullet.related.push(m.clone());
                }
            }
        }
    }
}

/// The sections of the page: the groups of `groups` with the filters of api.json in them, and
/// under each bullet the methods of `related`.
///
/// # Errors
/// A variant is in no group or in two groups, or a group names a variant that does not exist.
pub fn sections(
    version: &VersionData,
    groups: &[EventGroup],
    related: &Related,
) -> Result<Vec<Section>, String> {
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
        .map(|g| {
            let mut list = bullets(
                g.events
                    .iter()
                    .filter_map(|name| all.get(name))
                    .flatten()
                    .cloned()
                    .collect(),
            );
            attach_related(&mut list, related);
            Section {
                title: g.title.clone(),
                intro: g.intro.clone(),
                bullets: list,
            }
        })
        .collect())
}

#[cfg(test)]
#[path = "events_test.rs"]
mod events_test;
