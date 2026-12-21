//! The facts of the imprint and the support page: `doc/imprint.toml`, which the owner fills.
//!
//! The pages are Markdown files of the family `legal` ([`super::docs_pages`]), one for each language. They hold the words, and a
//! fact stands in them as `{{field}}`. A field has one of three states:
//!
//! - it is empty: the owner has not filled it. The page shows a red mark with the name of the field, and a build that needs the
//!   imprint (`AZ_REQUIRE_IMPRINT`, the release build) fails with the names of all gaps;
//! - it is `none`: there is no such thing, and the line of the Markdown that names the field is left out. Only an optional
//!   field takes it;
//! - it has a value: the value is put in as text. A mailbox, a telephone number and an https address are links.
//!
//! A value that is no answer (a mailbox with no `@`, a placeholder such as `TODO`) fails every build.

use std::path::Path;

use crate::docgen::example_block::esc;

/// The file under `doc/`.
pub const FILE: &str = "imprint.toml";

/// The value that says that there is no such thing.
const NONE: &str = "none";

/// The most characters of one value.
const VALUE_MAX: usize = 200;

/// The most bytes of the file.
const FILE_MAX: usize = 64 * 1024;

/// What a value has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Mail,
    /// A telephone number with its country code, or an https address.
    Reach,
}

/// The fields of the file: the name, whether `none` is an answer, and what the value has to be.
static FIELDS: &[(&str, bool, Kind)] = &[
    ("name", false, Kind::Text),
    ("represented_by", true, Kind::Text),
    ("street", false, Kind::Text),
    ("postal_code_and_city", false, Kind::Text),
    ("country", false, Kind::Text),
    ("email", false, Kind::Mail),
    ("direct_contact", false, Kind::Reach),
    ("register", true, Kind::Text),
    ("vat_id", true, Kind::Text),
    ("responsible_for_content", true, Kind::Text),
    ("support_email", false, Kind::Mail),
];

/// Words that somebody writes to fill a gap for now. They are no answer.
static PLACEHOLDERS: &[&str] = &["todo", "tbd", "fixme", "xxx", "example", "placeholder", "mustermann", "musterstadt", "lorem"];

/// The facts, in the order of [`FIELDS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imprint {
    values: Vec<(&'static str, Kind, String)>,
}

/// Whether `value` is a mailbox: one `@` with text around it, a dot in the host, and only the characters of an address.
fn is_mail(value: &str) -> bool {
    let Some((user, host)) = value.split_once('@') else { return false };
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c));
    plain(user) && plain(host) && host.contains('.') && !host.starts_with('.') && !host.ends_with('.') && !host.contains("..")
}

/// Whether `value` is a telephone number with its country code.
fn is_phone(value: &str) -> bool {
    value.starts_with('+')
        && value.chars().skip(1).all(|c| c.is_ascii_digit() || " -/".contains(c))
        && (7..=15).contains(&value.chars().filter(char::is_ascii_digit).count())
}

/// Whether `value` is an https address.
fn is_https(value: &str) -> bool {
    value.strip_prefix("https://").is_some_and(|rest| rest.contains('.') && !rest.contains(|c: char| c.is_whitespace() || "\"'<>".contains(c)))
}

/// What is wrong with a value that is not empty.
fn fault(value: &str, optional: bool, kind: Kind) -> Option<String> {
    if value.eq_ignore_ascii_case(NONE) {
        return (!optional).then(|| format!("`{NONE}` is no answer here"));
    }
    if value.chars().count() > VALUE_MAX {
        return Some(format!("longer than {VALUE_MAX} characters"));
    }
    if value.chars().any(char::is_control) {
        return Some("holds a line break or another control character".to_string());
    }
    let word = value
        .split(|c: char| !c.is_alphanumeric())
        .find(|w| PLACEHOLDERS.contains(&w.to_lowercase().as_str()));
    if let Some(word) = word {
        return Some(format!("`{word}` is a placeholder; leave the value empty until it is known"));
    }
    match kind {
        Kind::Text => None,
        Kind::Mail => (!is_mail(value)).then(|| format!("`{value}` is no mailbox")),
        Kind::Reach => (!is_phone(value) && !is_https(value))
            .then(|| format!("`{value}` is no telephone number with its country code (+49 ...) and no https address")),
    }
}

impl Imprint {
    /// Reads the text of the file. A gap is no error here ([`Imprint::gaps`]).
    ///
    /// # Errors
    ///
    /// Every field that is unknown, missing or has a value that is no answer.
    pub fn parse(text: &str) -> Result<Imprint, String> {
        if text.len() > FILE_MAX {
            return Err(format!("longer than {FILE_MAX} bytes"));
        }
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
        let mut problems: Vec<String> = table
            .keys()
            .filter(|key| !FIELDS.iter().any(|(name, _, _)| name == key))
            .map(|key| format!("`{key}` is no field"))
            .collect();
        let mut values = Vec::new();
        for &(name, optional, kind) in FIELDS {
            let Some(value) = table.get(name).and_then(toml::Value::as_str).map(str::trim) else {
                problems.push(format!("`{name}` is missing or is no text"));
                continue;
            };
            if value.is_empty() {
                values.push((name, kind, String::new()));
                continue;
            }
            match fault(value, optional, kind) {
                Some(why) => problems.push(format!("`{name}`: {why}")),
                None => values.push((name, kind, value.to_string())),
            }
        }
        if problems.is_empty() {
            Ok(Imprint { values })
        } else {
            Err(problems.join("\n  "))
        }
    }

    /// The fields that the owner has not filled.
    pub fn gaps(&self) -> Vec<&'static str> {
        self.values.iter().filter(|(_, _, value)| value.is_empty()).map(|(name, _, _)| *name).collect()
    }

    /// The Markdown with every `{{field}}` filled, and without the lines of the fields that are `none`.
    ///
    /// # Errors
    ///
    /// A field that the file does not have, or a `{{` with no end.
    pub fn fill(&self, markdown: &str) -> Result<String, String> {
        let mut out = String::with_capacity(markdown.len());
        'lines: for line in markdown.split_inclusive('\n') {
            let mut done = String::new();
            let mut rest = line;
            while let Some((before, after)) = rest.split_once("{{") {
                let (field, tail) = after.split_once("}}").ok_or_else(|| format!("`{}`: `{{{{` has no end", line.trim()))?;
                let (name, kind, value) = self
                    .values
                    .iter()
                    .find(|(name, _, _)| *name == field.trim())
                    .ok_or_else(|| format!("`{field}` is no field of doc/{FILE}"))?;
                if value.eq_ignore_ascii_case(NONE) {
                    continue 'lines;
                }
                done.push_str(before);
                done.push_str(&value_html(name, *kind, value));
                rest = tail;
            }
            out.push_str(&done);
            out.push_str(rest);
        }
        Ok(out)
    }
}

/// A text that Markdown leaves as it is: every ASCII sign that is no letter, digit or space is an entity.
fn literal(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if c.is_ascii_punctuation() {
            out.push_str(&format!("&#{};", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// A value as it stands in the Markdown, or the mark of a gap.
fn value_html(name: &str, kind: Kind, value: &str) -> String {
    if value.is_empty() {
        return format!("<mark class=\"imprint-gap\" data-imprint-gap=\"{name}\">[MISSING / FEHLT: {}]</mark>", literal(name));
    }
    let href = match kind {
        Kind::Text => return literal(value),
        Kind::Mail => format!("mailto:{value}"),
        Kind::Reach if is_phone(value) => {
            format!("tel:+{}", value.chars().filter(char::is_ascii_digit).collect::<String>())
        }
        Kind::Reach => value.to_string(),
    };
    format!("<a href=\"{}\">{}</a>", esc(&href), literal(value))
}

/// The facts of the checkout `project_root`. With `required` (the release build) a gap is an error.
///
/// # Errors
///
/// The file cannot be read, has a value that is no answer, or has a gap while the imprint is required.
pub fn load(project_root: &Path, required: bool) -> Result<Imprint, String> {
    let path = project_root.join("doc").join(FILE);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let imprint = Imprint::parse(&text).map_err(|e| format!("doc/{FILE}:\n  {e}"))?;
    let gaps = imprint.gaps();
    if required && !gaps.is_empty() {
        return Err(format!(
            "doc/{FILE}: a release needs the imprint, and the owner has not filled {} field(s): {}",
            gaps.len(),
            gaps.join(", ")
        ));
    }
    Ok(imprint)
}

#[cfg(test)]
#[path = "imprint_test.rs"]
mod imprint_test;
