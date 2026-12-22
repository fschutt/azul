//! What an `action.yml` says: the inputs with their defaults, and what the action runs. The file is foreign: it is read within limits, and a
//! part that is not understood refuses the action by name.

use std::collections::BTreeMap;

use serde_yaml::Value as Yaml;

use crate::yaml_read;

/// An action of more inputs, outputs or steps than this is refused.
const MOST_ROWS: usize = 1_000;
const DEEPEST: usize = 32;
/// The most nodes of the file, an alias counted at every use.
const MOST_NODES: usize = 50_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Input {
    /// As written: it may hold `${{ github.token }}`.
    pub default: Option<String>,
    pub required: bool,
}

/// A program of a JavaScript action: before the job, the step itself, after the job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Script {
    /// The runtime that the action names (`node24`).
    pub using: String,
    pub main: String,
    pub pre: Option<String>,
    pub pre_if: Option<String>,
    pub post: Option<String>,
    pub post_if: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Runs {
    Script(Script),
    /// The steps as they are written.
    Steps(Vec<Yaml>),
    /// The image, as written.
    Docker(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Meta {
    pub name: String,
    /// In the order of the file, by the name as written.
    pub inputs: Vec<(String, Input)>,
    /// The outputs of a composite action, each with its expression.
    pub outputs: Vec<(String, String)>,
    pub runs: Runs,
}

pub fn field<'a>(yaml: &'a Yaml, name: &str) -> Option<&'a Yaml> {
    yaml.as_mapping()?.get(name)
}

/// A plain value as text.
pub fn text(yaml: &Yaml) -> Option<String> {
    match yaml {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Bool(b) => Some(b.to_string()),
        Yaml::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn text_at(yaml: &Yaml, name: &str) -> Option<String> {
    field(yaml, name).and_then(text)
}

/// The pairs of a mapping of plain values. A value that is empty is an empty text; a list or a mapping in it is an error.
pub fn pairs(yaml: Option<&Yaml>, what: &str) -> Result<Vec<(String, String)>, String> {
    let Some(yaml) = yaml.filter(|yaml| !yaml.is_null()) else { return Ok(Vec::new()) };
    let map = yaml.as_mapping().ok_or_else(|| format!("{what} is not a list of names and values"))?;
    if map.len() > MOST_ROWS {
        return Err(format!("{what} has more than {MOST_ROWS} names"));
    }
    map.iter()
        .map(|(name, value)| {
            let name = text(name).ok_or_else(|| format!("a name in {what} is not a text"))?;
            let value = if value.is_null() { String::new() } else { text(value).ok_or_else(|| format!("{what}: {name} is not a plain value"))? };
            Ok((name, value))
        })
        .collect()
}

fn depth_within(yaml: &Yaml, left: usize) -> bool {
    match yaml {
        Yaml::Sequence(items) => left > 0 && items.iter().all(|item| depth_within(item, left - 1)),
        Yaml::Mapping(map) => left > 0 && map.values().all(|value| depth_within(value, left - 1)),
        Yaml::Tagged(_) => false,
        _ => true,
    }
}

/// A program of the action, as a path from the top of its repository. It may lie above the folder of the action, as long as it stays in the
/// repository: `github/codeql-action/init` runs `../lib/init-action.js`.
fn program(path: &str, folder: &str) -> Result<String, String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop().ok_or_else(|| format!("the program {path:?} is outside the repository"))?;
            }
            name => parts.push(name),
        }
    }
    if parts.is_empty() || path.starts_with('/') || path.chars().any(char::is_control) {
        return Err(format!("the program {path:?} is not a file of the action"));
    }
    Ok(parts.join("/"))
}

/// Reads the text of an `action.yml`. `folder` is where the action is in its repository; the programs come out as paths from the top of it.
pub fn read(source: &str, folder: &str) -> Result<Meta, String> {
    let yaml = yaml_read::read_within(source, MOST_NODES).map_err(|why| format!("its action.yml is refused: {why}"))?;
    if !depth_within(&yaml, DEEPEST) {
        return Err("its action.yml is nested too deep".to_string());
    }
    let mut inputs = Vec::new();
    if let Some(map) = field(&yaml, "inputs").and_then(Yaml::as_mapping) {
        if map.len() > MOST_ROWS {
            return Err(format!("its action.yml has more than {MOST_ROWS} inputs"));
        }
        for (name, value) in map {
            let name = text(name).ok_or("an input of its action.yml has no name")?;
            let required = matches!(field(value, "required"), Some(Yaml::Bool(true))) || text_at(value, "required").is_some_and(|word| word == "true");
            inputs.push((name, Input { default: field(value, "default").map(|value| text(value).unwrap_or_default()), required }));
        }
    }
    let runs = field(&yaml, "runs").ok_or("its action.yml does not say what it runs")?;
    let using = text_at(runs, "using").unwrap_or_default();
    let kind = using.to_ascii_lowercase();
    let mut outputs = Vec::new();
    let runs = if kind == "composite" {
        let steps = field(runs, "steps").and_then(Yaml::as_sequence).ok_or("its action.yml has no steps")?;
        if steps.len() > MOST_ROWS {
            return Err(format!("its action.yml has more than {MOST_ROWS} steps"));
        }
        if let Some(map) = field(&yaml, "outputs").and_then(Yaml::as_mapping) {
            for (name, value) in map.iter().take(MOST_ROWS) {
                let name = text(name).ok_or("an output of its action.yml has no name")?;
                outputs.push((name, text_at(value, "value").unwrap_or_default()));
            }
        }
        Runs::Steps(steps.clone())
    } else if kind == "docker" {
        Runs::Docker(text_at(runs, "image").unwrap_or_default())
    } else if kind.strip_prefix("node").is_some_and(|version| !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit())) {
        let at = |name: &str| text_at(runs, name).filter(|path| !path.is_empty()).map(|path| program(&path, folder)).transpose();
        let main = at("main")?.ok_or("its action.yml names no program (runs.main)")?;
        Runs::Script(Script { using, main, pre: at("pre")?, pre_if: text_at(runs, "pre-if"), post: at("post")?, post_if: text_at(runs, "post-if") })
    } else {
        return Err(format!("it runs on {using:?}, which is no kind of action that is known here"));
    };
    Ok(Meta { name: text_at(&yaml, "name").unwrap_or_default(), inputs, outputs, runs })
}

impl Meta {
    /// The inputs that a step gives and the action does not have: GitHub warns and hands them on.
    pub fn unexpected<'a>(&self, with: &'a BTreeMap<String, String>) -> Vec<&'a str> {
        with.keys().filter(|name| !self.inputs.iter().any(|(there, _)| there.eq_ignore_ascii_case(name))).map(String::as_str).collect()
    }
}

/// The variable in which an action finds an input: `INPUT_` and the name in capitals, a space as `_`.
pub fn variable_of(input: &str) -> String {
    format!("INPUT_{}", input.replace(' ', "_").to_uppercase())
}

#[cfg(test)]
#[path = "action_meta_test.rs"]
mod tests;
