//! The images of Docker that azci stands in for: `docker-images.toml` says for a name which tools of the store do its work, what it runs by
//! itself and which version that is. Nothing is pulled: an image is a name for programs. A name without a row is refused, with the name.
//!
//! A repository adds rows in `images` of its azci.json, for images of its own; the table `.azci/docker-images.toml` is still read. Such a row names
//! tools of the store and nothing else.

use std::{collections::BTreeMap, path::Path};

/// The table that azci has.
static BUILT_IN: &str = include_str!("../docker-images.toml");
/// The table of a repository, below the checkout.
static OLD: &str = ".azci/docker-images.toml";
/// Where a repository names its own rows, as a message says it.
pub static OWN: &str = "images in azci.json";
const LARGEST_TABLE: u64 = 1 << 20;
const MOST_ROWS: usize = 2_000;
/// The longest name of an image, as the registries take.
const LONGEST: usize = 255;

/// The registries whose names mean the image of the table: `docker.io/library/python` is `python`. Any other registry stays in the name.
static REGISTRIES: [&str; 9] = [
    "docker.io/library/",
    "docker.io/",
    "index.docker.io/library/",
    "index.docker.io/",
    "mirror.gcr.io/library/",
    "public.ecr.aws/docker/library/",
    "ghcr.io/",
    "mcr.microsoft.com/",
    "quay.io/",
];

/// One family of images.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// Names without a registry, `*` stands for any text.
    pub names: Vec<String>,
    /// The one tag that the row is for; empty for every tag.
    pub tag: String,
    /// The tools of the store that a job gets for it.
    pub tools: Vec<String>,
    /// What those tools are; a tag that asks for another one is told.
    pub version: String,
    /// The program that the image puts in front of a command that begins with a flag, and with `always` in front of every command.
    pub first: String,
    pub always: bool,
    /// What it runs when no command is given.
    pub command: Vec<String>,
    /// The folder it runs in when none is named.
    pub folder: String,
    pub env: BTreeMap<String, String>,
    /// Programs of the image that have another name in the store.
    pub alias: BTreeMap<String, String>,
    /// Why it is not run.
    pub refused: String,
}

#[derive(Clone, Debug, Default)]
pub struct Table {
    /// The rows of the repository first: the first one that fits decides.
    pub rows: Vec<Row>,
    /// A tag that asks for another version than the store has ends the step (`strict_tags = true` in the table of the repository).
    pub strict_tags: bool,
}

/// `*` stands for any text, a `/` too.
fn fits(pattern: &str, name: &str) -> bool {
    crate::job_run::glob_match(pattern, name)
}

/// A row of `images` in azci.json: `"node:20": ["node", "npm"]`, or an object with the keys of a row.
pub fn row_of_json(name: &str, value: &serde_json::Value) -> Result<Row, String> {
    // a name of a row can hold a `*`, a name of an image cannot
    Image::parse(&name.replace('*', "x"))?;
    let (image, tag) = parts_of(name);
    let mut table = match value {
        serde_json::Value::Array(tools) => toml::Table::from_iter([("tools".to_string(), toml::Value::try_from(tools).map_err(|_| "its tools are a list of names")?)]),
        serde_json::Value::Object(_) => toml::Value::try_from(value).ok().and_then(|value| value.as_table().cloned()).ok_or("an image is a list of tools or an object")?,
        _ => return Err("an image is a list of tools or an object".to_string()),
    };
    if table.contains_key("match") {
        return Err("an image has no match: its name is the key".to_string());
    }
    table.insert("match".to_string(), toml::Value::Array(vec![toml::Value::String(image.to_string())]));
    let mut row = row_of(&table)?;
    if row.tools.is_empty() && row.refused.is_empty() {
        return Err("it names no tool of the store".to_string());
    }
    row.tag = tag.to_string();
    Ok(row)
}

/// A word that is written into the shell text of a job as it is.
fn plain(word: &str) -> bool {
    !word.is_empty() && word.len() <= LONGEST && word.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/*".contains(&b))
}

impl Row {
    fn check(&self) -> Result<(), String> {
        let name = self.names.first().cloned().unwrap_or_default();
        let says = |what: &str| Err(format!("the image {name}: {what}"));
        if self.names.is_empty() || !self.names.iter().all(|name| plain(name)) {
            return Err(format!("{:?} are not names of images", self.names));
        }
        if self.refused.contains(char::is_control) {
            return says("its reason is one line");
        }
        if !self.tools.iter().all(|tool| plain(tool) && !tool.contains(['*', '/'])) {
            return says("its tools are names of the tool store");
        }
        if !self.version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return says("its version is a number");
        }
        if !(self.folder.is_empty() || self.folder.starts_with('/')) {
            return says("its folder begins with a /");
        }
        let words = self.command.iter().chain([&self.first, &self.folder]).chain(self.alias.iter().flat_map(|(from, to)| [from, to])).chain(self.env.values());
        if words.into_iter().any(|word| word.contains(char::is_control)) {
            return says("a word of it holds a control character");
        }
        if !self.alias.iter().all(|(from, to)| plain(from) && plain(to) && !from.contains('*') && !to.contains('*')) || (self.always && self.first.is_empty()) {
            return says("an alias is two names of programs, and always goes with first");
        }
        for name in self.env.keys() {
            crate::export::env_name(name)?;
        }
        Ok(())
    }
}

/// The texts of a list, `None` when it is something else.
fn texts(value: &toml::Value) -> Option<Vec<String>> {
    value.as_array()?.iter().map(|word| word.as_str().map(str::to_string)).collect()
}

fn pairs(value: &toml::Value) -> Option<BTreeMap<String, String>> {
    value.as_table()?.iter().map(|(name, value)| Some((name.clone(), value.as_str()?.to_string()))).collect()
}

fn row_of(table: &toml::Table) -> Result<Row, String> {
    let mut row = Row::default();
    for (key, value) in table {
        let text = value.as_str().map(str::to_string);
        let taken = match key.as_str() {
            "match" => texts(value).map(|names| row.names = names),
            "tools" => texts(value).map(|tools| row.tools = tools),
            "command" => texts(value).map(|words| row.command = words),
            "version" => text.map(|text| row.version = text),
            "first" => text.map(|text| row.first = text),
            "folder" => text.map(|text| row.folder = text),
            "refused" => text.map(|text| row.refused = text),
            "always" => value.as_bool().map(|always| row.always = always),
            "env" => pairs(value).map(|env| row.env = env),
            "alias" => pairs(value).map(|alias| row.alias = alias),
            _ => return Err(format!("an image has no {key}")),
        };
        taken.ok_or_else(|| format!("{key} of an image is of another kind"))?;
    }
    row.check()?;
    Ok(row)
}

/// Reads a table. `source` names it in a message.
fn read(text: &str, source: &str) -> Result<Table, String> {
    let file: toml::Table = toml::from_str(text).map_err(|e| format!("{source}: {}", e.message()))?;
    let mut table = Table::default();
    for (key, value) in &file {
        match (key.as_str(), value) {
            ("strict_tags", toml::Value::Boolean(strict)) => table.strict_tags = *strict,
            ("image", toml::Value::Array(rows)) if rows.len() <= MOST_ROWS => {
                for row in rows {
                    let row = row.as_table().ok_or_else(|| format!("{source}: [[image]] is a table"))?;
                    table.rows.push(row_of(row).map_err(|why| format!("{source}: {why}"))?);
                }
            }
            ("image", toml::Value::Array(rows)) => return Err(format!("{source}: {} images, at most {MOST_ROWS} are read", rows.len())),
            _ => return Err(format!("{source}: {key} is not known: [[image]] and strict_tags are")),
        }
    }
    Ok(table)
}

impl Table {
    pub fn built_in() -> Table {
        // a test reads it: a table that ships cannot be a bad one
        read(BUILT_IN, "docker-images.toml").unwrap_or_default()
    }

    /// The table for the checkout `root`: the rows of its azci.json, then those of the table that was there before it, then those of azci.
    pub fn of(root: &Path) -> Result<Table, String> {
        let mut table = Table::built_in();
        let own = Table::old(root)?;
        table.strict_tags |= own.strict_tags;
        table.rows.splice(0..0, own.rows);
        let images = crate::azci_json::of(root)?.unwrap_or_default().images;
        table.rows.splice(0..0, images);
        Ok(table)
    }

    /// `.azci/docker-images.toml`, which `images` in azci.json has taken the place of.
    fn old(root: &Path) -> Result<Table, String> {
        let file = root.join(OLD);
        match std::fs::symlink_metadata(&file) {
            Err(_) => Ok(Table::default()),
            Ok(meta) if !meta.is_file() => Err(format!("{OLD} is not a file")),
            Ok(_) => read(&crate::fsio::read_text_capped_as(&file, OLD, LARGEST_TABLE)?, OLD),
        }
    }

    /// What the owner of a repository writes into azci.json to have the rows of its old table there; `None` when it has none.
    pub fn moved(root: &Path) -> Result<Option<String>, String> {
        let old = Table::old(root)?;
        if old.rows.is_empty() {
            return Ok(None);
        }
        let mut images = serde_json::Map::new();
        for row in &old.rows {
            // an image of azci.json has one name
            for name in &row.names {
                let mut one = serde_json::Map::new();
                let words = |list: &[String]| serde_json::json!(list);
                let mut put = |key: &str, value: serde_json::Value, there: bool| {
                    if there {
                        one.insert(key.to_string(), value);
                    }
                };
                put("tools", words(&row.tools), !row.tools.is_empty());
                put("version", row.version.clone().into(), !row.version.is_empty());
                put("first", row.first.clone().into(), !row.first.is_empty());
                put("always", row.always.into(), row.always);
                put("command", words(&row.command), !row.command.is_empty());
                put("folder", row.folder.clone().into(), !row.folder.is_empty());
                put("env", serde_json::json!(row.env), !row.env.is_empty());
                put("alias", serde_json::json!(row.alias), !row.alias.is_empty());
                put("refused", row.refused.clone().into(), !row.refused.is_empty());
                let value = if one.len() == 1 && one.contains_key("tools") { one.remove("tools").unwrap_or_default() } else { one.into() };
                images.insert(name.clone(), value);
            }
        }
        let strict = if old.strict_tags { " (strict_tags has no place there: name each tag, \"node:20\")" } else { "" };
        Ok(Some(format!("{}{strict}", serde_json::json!({ "images": images }))))
    }

    /// The row of an image, or the line that refuses it.
    pub fn row(&self, image: &Image) -> Result<&Row, String> {
        let row = self.rows.iter().find(|row| (row.tag.is_empty() || row.tag == image.tag) && row.names.iter().any(|name| fits(name, &image.name)));
        match row {
            None => Err(format!("no tools of the store stand in for the image {} ({OWN} names them)", image.text)),
            Some(row) if !row.refused.is_empty() => Err(format!("the image {} is not run: {}", image.text, row.refused)),
            Some(row) => Ok(row),
        }
    }

    /// What a run says about a tag that asks for another version than the tools have.
    pub fn note(&self, row: &Row, image: &Image) -> Option<String> {
        let asked: Vec<&str> = image.version().split('.').filter(|part| !part.is_empty()).collect();
        let have: Vec<&str> = row.version.split('.').filter(|part| !part.is_empty()).collect();
        let other = asked.iter().zip(&have).any(|(asked, have)| asked != have);
        other.then(|| format!("{} runs as {} {}", image.text, row.tools.join(" and "), row.version))
    }
}

/// The name of an image as a command writes it: `docker.io/library/python:3.12-slim@sha256:...`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub text: String,
    /// Without its registry, its tag and its digest.
    pub name: String,
    pub tag: String,
}

/// The name without its registry, and the tag.
fn parts_of(text: &str) -> (&str, &str) {
    let whole = text.split('@').next().unwrap_or("");
    // a `:` behind the last `/` is the tag; one before it is the port of a registry
    let (name, tag) = match whole.rsplit_once(':') {
        Some((name, tag)) if !tag.contains('/') => (name, tag),
        _ => (whole, ""),
    };
    (REGISTRIES.iter().find_map(|registry| name.strip_prefix(registry)).unwrap_or(name), tag)
}

impl Image {
    pub fn parse(text: &str) -> Result<Image, String> {
        let bad = || format!("not the name of an image: {}", crate::textfmt::cut(&text.replace(char::is_control, "?"), 80));
        if text.is_empty() || text.len() > LONGEST || !text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/:@".contains(&b)) || text.starts_with('-') {
            return Err(bad());
        }
        let (name, tag) = parts_of(text);
        if name.is_empty() {
            return Err(bad());
        }
        Ok(Image { text: text.to_string(), name: name.to_string(), tag: tag.to_string() })
    }

    /// The digits and dots that a tag begins with: `3.12` of `3.12-slim`, nothing of `latest`.
    pub fn version(&self) -> &str {
        let end = self.tag.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(self.tag.len());
        &self.tag[..end]
    }
}

/// The registries as the shell text of a job takes them off, in the order of [`Image::parse`].
pub fn registries() -> &'static [&'static str] {
    &REGISTRIES
}

#[cfg(test)]
#[path = "docker_image_test.rs"]
mod tests;
