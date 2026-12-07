//! The groups of the widgets page: one list, `doc/widgets/groups.toml`, in the order of the page
//! (from the basic controls to the scaffolds and the wizard). A widget in no group, in two groups
//! or a name that is no widget fails the build.

use std::path::{Path, PathBuf};

use serde_derive::Deserialize;

/// One section of the page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Group {
    /// The title of the section.
    pub title: String,
    /// The api.json classes of its cards, in the order of the page.
    pub widgets: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct File {
    group: Vec<Group>,
}

/// The list of the groups.
#[must_use]
pub fn path() -> PathBuf {
    super::def::defs_dir().join("groups.toml")
}

/// Reads the groups from `path`.
///
/// # Errors
/// The file is missing or is no list of groups.
pub fn load(path: &Path) -> Result<Vec<Group>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file: File = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(file.group)
}

/// The anchor of a group: `Basic controls` is `g-basic-controls`.
#[must_use]
pub fn anchor(title: &str) -> String {
    let mut out = String::from("g-");
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Checks the groups against the widgets of api.json: every widget is in exactly one group.
///
/// # Errors
/// Every problem found, one per line.
pub fn check(groups: &[Group], classes: &[String]) -> Result<(), String> {
    let mut errors = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        if g.title.trim().is_empty() {
            errors.push(format!("group {i} has no title"));
        }
        if groups[..i]
            .iter()
            .any(|h| anchor(&h.title) == anchor(&g.title))
        {
            errors.push(format!("the group `{}` is listed twice", g.title));
        }
        for w in &g.widgets {
            if !classes.contains(w) {
                errors.push(format!(
                    "`{w}` of the group `{}` is no widget of api.json",
                    g.title
                ));
            }
        }
    }
    for class in classes {
        let in_groups: Vec<&str> = groups
            .iter()
            .filter(|g| g.widgets.contains(class))
            .map(|g| g.title.as_str())
            .collect();
        match in_groups.len() {
            0 => errors.push(format!(
                "{class} is in no group: add it to doc/widgets/groups.toml"
            )),
            1 => {}
            _ => errors.push(format!(
                "{class} is in several groups: {}",
                in_groups.join(", ")
            )),
        }
    }
    for g in groups {
        for (i, w) in g.widgets.iter().enumerate() {
            if g.widgets[..i].contains(w) {
                errors.push(format!("{w} is twice in the group `{}`", g.title));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

#[cfg(test)]
#[path = "groups_test.rs"]
mod groups_test;
