//! The features of a Cargo.toml: which ones a package declares, and which ones it turns on in the packages it uses.
//!
//! It reads the manifests of this workspace, no more of TOML than they need: tables, `key = value`, texts, lists and inline
//! tables.
//!
//! ```text
//! [features]
//! default = ["pictures"]
//! pictures = ["dep:image", "azul-core/pictures"]
//!
//! [dependencies]
//! azul-core = { path = "../core", features = ["std"] }
//! ```

use std::collections::{BTreeMap, BTreeSet};

/// A feature of a package: `("azul-core", "std")`.
pub type Feature = (String, String);

/// A package that a manifest uses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Uses {
    /// The name of the package, which can differ from the name in the code (`alias = { package = "azul-core" }`).
    pub package: String,
    /// The features it is used with.
    pub features: Vec<String>,
}

/// What a Cargo.toml says about features.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    pub package: String,
    /// `[features]`, each with what it turns on.
    pub features: BTreeMap<String, Vec<String>>,
    /// By the name in the code. A package that stands in two tables (`[dependencies]`, `[dev-dependencies]`) has the features of both.
    pub uses: BTreeMap<String, Uses>,
}

impl Manifest {
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut out = Self::default();
        let mut table: Vec<String> = Vec::new();
        for line in statements(text) {
            if line.first() == Some(&Word::Sign('[')) {
                table = path(&line);
                continue;
            }
            let Some((key, value)) = line.iter().position(|word| *word == Word::Sign('=')).map(|at| (path(&line[..at]), &line[at + 1..])) else {
                continue;
            };
            let Some(name) = key.first() else { continue };
            let names: Vec<&str> = table.iter().map(String::as_str).collect();
            match names.as_slice() {
                ["package"] if name == "name" => out.package = texts(value).into_iter().next().unwrap_or_default(),
                ["features"] => {
                    out.features.insert(name.clone(), texts(value));
                }
                [.., last] if last.ends_with("dependencies") => out.use_of(name, field(value, "package"), field(value, "features")),
                [.., before, of] if before.ends_with("dependencies") => match name.as_str() {
                    "package" => out.use_of(of, Some(texts(value)), None),
                    "features" => out.use_of(of, None, Some(texts(value))),
                    _ => out.use_of(of, None, None),
                },
                _ => {}
            }
        }
        out
    }

    fn use_of(&mut self, name: &str, package: Option<Vec<String>>, features: Option<Vec<String>>) {
        let uses = self.uses.entry(name.to_string()).or_insert_with(|| Uses { package: name.to_string(), features: Vec::new() });
        if let Some(package) = package.and_then(|texts| texts.into_iter().next()) {
            uses.package = package;
        }
        uses.features.extend(features.unwrap_or_default());
    }
}

/// Every feature that some build of the workspace turns on: the default features of each package, what a package turns on in another
/// one, and what `named` knows (a feature that a job or a script writes down). Each brings along what it turns on itself.
#[must_use]
pub fn turned_on(manifests: &[Manifest], named: impl Fn(&str) -> bool) -> BTreeSet<Feature> {
    let of: BTreeMap<&str, &Manifest> = manifests.iter().map(|manifest| (manifest.package.as_str(), manifest)).collect();
    let mut next: Vec<Feature> = Vec::new();
    for manifest in manifests {
        next.extend(manifest.features.keys().filter(|feature| *feature == "default" || named(feature)).map(|feature| (manifest.package.clone(), feature.clone())));
        next.extend(manifest.uses.values().flat_map(|uses| uses.features.iter().map(|feature| (uses.package.clone(), feature.clone()))));
    }
    let mut on = BTreeSet::new();
    while let Some(feature) = next.pop() {
        if !on.insert(feature.clone()) {
            continue;
        }
        let Some(manifest) = of.get(feature.0.as_str()) else { continue };
        for brings in manifest.features.get(&feature.1).into_iter().flatten() {
            match brings.split_once('/') {
                Some((name, feature)) => {
                    let name = name.trim_end_matches('?');
                    let package = manifest.uses.get(name).map_or(name, |uses| uses.package.as_str());
                    next.push((package.to_string(), feature.to_string()));
                }
                None if brings.starts_with("dep:") => {}
                None => next.push((manifest.package.clone(), brings.clone())),
            }
        }
    }
    on
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Word {
    /// A text in quotes.
    Text(String),
    /// A name, a number, `true`: also with points in it (`azul-core.workspace`).
    Name(String),
    Sign(char),
}

/// The lines of a manifest as words. A list or an inline table that goes over several lines is one line here.
fn statements(text: &str) -> Vec<Vec<Word>> {
    let mut lines = Vec::new();
    let mut line = Vec::new();
    let mut depth = 0usize;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let mut taken = c.len_utf8();
        match c {
            '\n' if depth == 0 => lines.push(std::mem::take(&mut line)),
            '#' => taken = rest.find('\n').unwrap_or(rest.len()),
            '"' | '\'' => {
                let (value, length) = quoted(rest, c);
                line.push(Word::Text(value));
                taken = length;
            }
            '[' | '{' => {
                depth += 1;
                line.push(Word::Sign(c));
            }
            ']' | '}' => {
                depth = depth.saturating_sub(1);
                line.push(Word::Sign(c));
            }
            '=' | ',' => line.push(Word::Sign(c)),
            c if c.is_whitespace() => {}
            _ => {
                taken = rest.find(|c: char| c.is_whitespace() || "=,[]{}\"'#".contains(c)).unwrap_or(rest.len());
                line.push(Word::Name(rest[..taken].to_string()));
            }
        }
        rest = &rest[taken..];
    }
    lines.push(line);
    lines.retain(|line| !line.is_empty());
    lines
}

/// The text in quotes at the start of `rest`, and its length with the quotes. `"""` and `'''` go over lines.
fn quoted(rest: &str, quote: char) -> (String, usize) {
    let three: String = std::iter::repeat(quote).take(3).collect();
    let end: &str = if rest.starts_with(&three) { &three } else { &three[..1] };
    let inner = &rest[end.len()..];
    let mut at = 0;
    while at < inner.len() && !inner[at..].starts_with(end) {
        let step = |from: usize| inner[from..].chars().next().map_or(1, char::len_utf8);
        at += step(at);
        // `\"` does not end a text in double quotes
        if quote == '"' && inner[..at].ends_with('\\') && at < inner.len() {
            at += step(at);
        }
    }
    (inner[..at.min(inner.len())].to_string(), (end.len() * 2 + at).min(rest.len()))
}

/// The parts of a key or of the header of a table: `target.'cfg(unix)'.dependencies` has three.
fn path(words: &[Word]) -> Vec<String> {
    let mut parts = Vec::new();
    for word in words {
        match word {
            Word::Text(text) => parts.push(text.clone()),
            Word::Name(name) => parts.extend(name.split('.').filter(|part| !part.is_empty()).map(str::to_string)),
            Word::Sign(_) => {}
        }
    }
    parts
}

fn texts(words: &[Word]) -> Vec<String> {
    let text = |word: &Word| match word {
        Word::Text(text) => Some(text.clone()),
        Word::Name(_) | Word::Sign(_) => None,
    };
    words.iter().filter_map(text).collect()
}

/// The texts of one field of an inline table: `features` of `{ path = "../core", features = ["std", "xml"] }`.
fn field(words: &[Word], name: &str) -> Option<Vec<String>> {
    let at = words.windows(2).position(|two| two[0] == Word::Name(name.to_string()) && two[1] == Word::Sign('='))?;
    let value = &words[at + 2..];
    match value.first()? {
        Word::Sign('[') => Some(texts(&value[..value.iter().position(|word| *word == Word::Sign(']'))?])),
        first => Some(texts(std::slice::from_ref(first))),
    }
}

#[cfg(test)]
#[path = "manifest_test.rs"]
mod tests;
