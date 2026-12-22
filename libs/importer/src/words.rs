//! The words of an import: the resources of this crate and the rule that every message a [`Why`](crate::model::Why) or a step names is in
//! them. An app adds [`EN`] and [`DE`] to its own resources.

pub const EN: &str = include_str!("../resources/en.ftl");
pub const DE: &str = include_str!("../resources/de.ftl");

/// The resources per language, as an app's `RESOURCES` lists them.
pub static RESOURCES: [(&str, &str); 2] = [("en", EN), ("de", DE)];

#[cfg(test)]
#[path = "words_test.rs"]
mod words_test;
