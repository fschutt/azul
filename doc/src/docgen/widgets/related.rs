//! The `CallbackInfo` functions that belong to an event, for the "Wiring up" section of the widgets
//! page.
//!
//! Which function belongs to which event is a judgement, so it is ONE file of names,
//! `doc/widgets/related.toml`: an event (the name of a variant, as in `events.toml`) and the names
//! of the methods of `CallbackInfo`. The text is never typed here or in the file. The doc of a
//! method is the first sentence of its docs in api.json, read when the page is built; the link is
//! built from the class map of the API pages.
//!
//! The build fails when a name is no method of `CallbackInfo`, when an event of api.json has
//! neither a list nor an entry in `none`, and when a list is empty or names a method twice.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use indexmap::IndexMap;
use serde_derive::Deserialize;

use super::catalog::first_sentence;
use crate::api::{FunctionData, VersionData};

/// The class whose methods are listed.
pub const CLASS: &str = "CallbackInfo";

/// The file as it is written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    /// An event and the methods of `CallbackInfo` that belong to it, in the order of the page.
    pub related: IndexMap<String, Vec<String>>,
    /// The events that have no such method.
    #[serde(default)]
    pub none: Vec<String>,
}

/// One method of `CallbackInfo` as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Method {
    pub name: String,
    /// The first sentence of its docs in api.json. Empty when api.json has no doc or the doc only
    /// repeats the name: the page shows the signature then, and no sentence of its own.
    pub doc: String,
    /// `(&self) -> OptionF32`: the arguments and the return type of api.json, after the name.
    pub signature: String,
}

impl Method {
    /// True when api.json says nothing about the method beyond its name.
    #[must_use]
    pub fn has_no_doc(&self) -> bool {
        self.doc.is_empty()
    }
}

/// The methods of every event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Related {
    methods: BTreeMap<String, Vec<Method>>,
    none: BTreeSet<String>,
}

/// What the page lists, for the log of the build and for the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    /// The events (variant names) of api.json.
    pub events: usize,
    /// The events with at least one method.
    pub with_methods: usize,
    /// The events listed as having none.
    pub without: usize,
    /// The different methods listed.
    pub methods: usize,
    /// The places a method is listed, counted for each event.
    pub entries: usize,
    /// The different methods listed whose api.json doc is missing or only repeats the name.
    pub no_doc: usize,
}

impl Related {
    /// The methods of an event; empty for an event with none.
    #[must_use]
    pub fn of(&self, variant: &str) -> &[Method] {
        self.methods.get(variant).map_or(&[], Vec::as_slice)
    }

    /// The different methods listed, by name.
    fn distinct(&self) -> BTreeMap<&str, &Method> {
        let mut distinct: BTreeMap<&str, &Method> = BTreeMap::new();
        for m in self.methods.values().flatten() {
            distinct.entry(m.name.as_str()).or_insert(m);
        }
        distinct
    }

    /// The different methods listed whose api.json doc is missing or only repeats the name, by
    /// name: a list for the owners of the docs.
    #[must_use]
    pub fn without_doc(&self) -> Vec<&Method> {
        self.distinct()
            .into_values()
            .filter(|m| m.has_no_doc())
            .collect()
    }

    #[must_use]
    pub fn stats(&self) -> Stats {
        let distinct = self.distinct();
        Stats {
            events: self.methods.len() + self.none.len(),
            with_methods: self.methods.len(),
            without: self.none.len(),
            methods: distinct.len(),
            entries: self.methods.values().map(Vec::len).sum(),
            no_doc: distinct.values().filter(|m| m.has_no_doc()).count(),
        }
    }
}

/// The file with the lists.
#[must_use]
pub fn path() -> PathBuf {
    super::def::defs_dir().join("related.toml")
}

/// Reads the lists from `path`.
///
/// # Errors
/// The file is missing or is no list of events.
pub fn load(path: &Path) -> Result<File, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The words of a text, in lower case.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// True when `doc` says nothing the name does not: every word of it, but the small ones, is a word
/// of the method name (`get_current_mouse_state`: "Get current mouse state"). Such a doc is no
/// description, and the page does not print it as one.
#[must_use]
pub fn repeats_name(name: &str, doc: &str) -> bool {
    const SMALL: [&str; 8] = ["a", "an", "the", "of", "to", "for", "in", "this"];
    let of_name = words(name);
    words(doc)
        .iter()
        .all(|w| SMALL.contains(&w.as_str()) || of_name.contains(w))
}

/// `(&self, arg: Type) -> Return`, from api.json.
fn signature(f: &FunctionData) -> String {
    let mut args = Vec::new();
    for arg in &f.fn_args {
        for (arg_name, ty) in arg {
            if arg_name == "self" {
                args.push(
                    match ty.as_str() {
                        "ref" => "&self",
                        "refmut" => "&mut self",
                        _ => "self",
                    }
                    .to_string(),
                );
            } else {
                args.push(format!("{arg_name}: {ty}"));
            }
        }
    }
    let returns = f
        .returns
        .as_ref()
        .map(|r| format!(" -> {}", r.r#type))
        .unwrap_or_default();
    format!("({}){returns}", args.join(", "))
}

fn method(name: &str, f: &FunctionData) -> Method {
    let doc = f.doc.as_deref().map(first_sentence).unwrap_or_default();
    Method {
        name: name.to_string(),
        doc: if repeats_name(name, &doc) {
            String::new()
        } else {
            doc
        },
        signature: signature(f),
    }
}

/// The methods of every event, read from api.json.
///
/// `events` is every variant name of `EventFilter` and the enums it wraps.
///
/// # Errors
/// Every problem of the file, one per line: see the module docs.
pub fn resolve(
    version: &VersionData,
    file: &File,
    events: &BTreeSet<String>,
) -> Result<Related, String> {
    let Some((_, _, class)) = version.find_class(CLASS) else {
        return Err(format!("api.json has no class {CLASS}"));
    };
    let functions = class.functions.as_ref();
    let mut errors = Vec::new();
    let mut out = Related::default();
    for (event, names) in &file.related {
        if !events.contains(event) {
            errors.push(format!(
                "`{event}` of doc/widgets/related.toml is no variant of EventFilter or of the enums it wraps"
            ));
            continue;
        }
        if names.is_empty() {
            errors.push(format!(
                "the event {event} has an empty list: put it in `none`"
            ));
        }
        if file.none.contains(event) {
            errors.push(format!("the event {event} is in a list and in `none`"));
        }
        let mut list: Vec<Method> = Vec::new();
        for name in names {
            if list.iter().any(|m| &m.name == name) {
                errors.push(format!("{name} is twice under {event}"));
                continue;
            }
            match functions.and_then(|f| f.get(name)) {
                Some(f) => list.push(method(name, f)),
                None => errors.push(format!(
                    "`{name}` under {event} is no method of {CLASS} in api.json"
                )),
            }
        }
        out.methods.insert(event.clone(), list);
    }
    for (i, event) in file.none.iter().enumerate() {
        if !events.contains(event) {
            errors.push(format!(
                "`{event}` of `none` in doc/widgets/related.toml is no variant of EventFilter or of the enums it wraps"
            ));
        }
        if file.none[..i].contains(event) {
            errors.push(format!("{event} is twice in `none`"));
        }
        out.none.insert(event.clone());
    }
    for event in events {
        if !file.related.contains_key(event) && !file.none.contains(event) {
            errors.push(format!(
                "the event {event} has no entry: add it to doc/widgets/related.toml, as a list or in `none`"
            ));
        }
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors.join("\n"))
    }
}

#[cfg(test)]
#[path = "related_test.rs"]
mod related_test;
