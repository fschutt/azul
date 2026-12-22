//! The facts of the imprint and the support page.
//!
//! The repository holds placeholders only: `doc/imprint.toml`. The real facts are personal data and come from outside, as the text of
//! the environment variable [`SECRET`], which has the same fields. In CI it is a repository secret. Without it the pages show the
//! placeholders and the build says so in one line. With it the text must be complete: a field that is missing, empty, not what it
//! has to be, or still a placeholder stops the build. An error names the field and never says what is in it, since the log of
//! a build is public. Nothing here writes a file.
//!
//! The pages are Markdown files of the family `legal` ([`super::docs_pages`]), one for each language. They hold the words, and a
//! fact stands in them as `{{field}}`. A field that is `none` says that there is no such thing, and the line of the Markdown
//! that names it is left out; only an optional field takes it. A mailbox, a telephone number and an https address are links.

use std::{ffi::OsStr, fmt, path::Path};

use crate::docgen::{example_block::esc, site_urls::site_relative};

/// The file with the placeholders, under `doc/`.
pub const FILE: &str = "imprint.toml";

/// The environment variable, and the repository secret, with the real facts.
pub const SECRET: &str = "AZLIN_IMPRINT_TOML";

/// The value that says that there is no such thing.
const NONE: &str = "none";

/// The most characters of one value.
const VALUE_MAX: usize = 200;

/// The most bytes of the text.
const TEXT_MAX: usize = 64 * 1024;

/// What a value has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Mail,
    /// A telephone number with its country code, or an https address.
    Reach,
    /// An https address.
    Address,
}

/// The fields: the name, whether `none` is an answer, and what the value has to be.
static FIELDS: &[(&str, bool, Kind)] = &[
    ("name", false, Kind::Text),
    ("represented_by", true, Kind::Text),
    ("street", false, Kind::Text),
    ("postal_code_and_city", false, Kind::Text),
    ("country", false, Kind::Text),
    ("country_de", false, Kind::Text),
    ("email", false, Kind::Mail),
    ("direct_contact", false, Kind::Reach),
    ("register", true, Kind::Text),
    ("vat_id", true, Kind::Text),
    ("responsible_for_content", true, Kind::Text),
    ("support_email", false, Kind::Mail),
    ("mail_key", true, Kind::Address),
];

/// The field that a text may leave out: it came later than the secret, and without it there is no such thing.
const NEW: &str = "mail_key";

/// Words that stand for a value that nobody has written yet.
static PLACEHOLDERS: &[&str] = &["todo", "tbd", "fixme", "placeholder", "mustermann", "musterfrau", "musterstraße", "musterstadt"];

/// Hosts that are kept free for examples.
static EXAMPLE_HOSTS: &[&str] = &["example.com", "example.net", "example.org"];

/// Where a text comes from: it decides whether a placeholder is allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// `doc/imprint.toml`.
    Repository,
    /// [`SECRET`].
    Secret,
}

/// The facts, in the order of [`FIELDS`].
#[derive(Clone, PartialEq, Eq)]
pub struct Imprint {
    values: Vec<(&'static str, Kind, String)>,
    source: Source,
}

/// The values are personal data: only where they come from is shown.
impl fmt::Debug for Imprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Imprint").field("source", &self.source).finish_non_exhaustive()
    }
}

/// Whether `value` is a mailbox: one `@` with text around it, a dot in the host, and only the characters of an address. The host may have
/// letters of any language (`müller.de`).
fn is_mail(value: &str) -> bool {
    let Some((user, host)) = value.split_once('@') else { return false };
    let user_ok = !user.is_empty() && user.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c));
    let host_ok = !host.is_empty() && host.chars().all(|c| c.is_alphanumeric() || ".-".contains(c));
    user_ok && host_ok && host.contains('.') && !host.starts_with('.') && !host.ends_with('.') && !host.contains("..")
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

/// Whether `part` of an address is a host that nobody can have, with or without a port and a name in front (`www.example.com:443`).
fn is_example_host(part: &str) -> bool {
    let host = part.split(':').next().unwrap_or(part);
    host.ends_with(".invalid") || EXAMPLE_HOSTS.iter().any(|h| host.strip_suffix(h).is_some_and(|front| front.is_empty() || front.ends_with('.')))
}

/// Whether `value` stands for a value that nobody has written yet: a word of [`PLACEHOLDERS`], a word of `X` only (`XX`), five `X` in a
/// row, a host that nobody can have (`.invalid`, `example.com`), or a telephone number of zeros after the country code.
fn is_placeholder(value: &str) -> bool {
    let word = |w: &str| PLACEHOLDERS.contains(&w.to_lowercase().as_str()) || (w.len() > 1 && w.chars().all(|c| c == 'X'));
    value.contains("XXXXX")
        || value.split(|c: char| !c.is_alphanumeric()).any(word)
        || value.to_ascii_lowercase().split(['@', '/']).any(is_example_host)
        || (is_phone(value) && value.chars().filter(char::is_ascii_digit).skip(3).all(|c| c == '0'))
}

/// What is wrong with a value. The words never hold the value.
fn fault(value: &str, optional: bool, kind: Kind, source: Source) -> Option<String> {
    if value.is_empty() {
        return Some("is empty".to_string());
    }
    if value.eq_ignore_ascii_case(NONE) {
        return (!optional).then(|| format!("cannot be `{NONE}`"));
    }
    if value.chars().count() > VALUE_MAX {
        return Some(format!("is longer than {VALUE_MAX} characters"));
    }
    if value.chars().any(char::is_control) {
        return Some("holds a line break or another control character".to_string());
    }
    if source == Source::Secret && is_placeholder(value) {
        return Some("is still a placeholder".to_string());
    }
    match kind {
        Kind::Text => (value.chars().filter(|c| c.is_alphanumeric()).count() < 2).then(|| "has no words".to_string()),
        Kind::Mail => (!is_mail(value)).then(|| "is no mailbox (name@host)".to_string()),
        Kind::Reach => (!is_phone(value) && !is_https(value))
            .then(|| "is no telephone number with its country code (+49 ...) and no https address".to_string()),
        Kind::Address => (!is_https(value)).then(|| "is no https address".to_string()),
    }
}

/// Where the text stops being TOML: the line, and the field that the line sets. The message of the TOML reader quotes the line, so it is
/// not used.
fn syntax_error(text: &str, error: &toml::de::Error) -> String {
    let at = error.span().map_or(0, |span| span.start).min(text.len());
    let number = text.as_bytes()[..at].iter().filter(|b| **b == b'\n').count();
    let line = text.lines().nth(number).unwrap_or("");
    let field = line.split('=').next().map(str::trim).and_then(|key| FIELDS.iter().find(|(name, _, _)| *name == key));
    match field {
        Some((name, _, _)) => format!("`{name}`: line {} is not valid TOML; a value stands in double quotes, and each field once", number + 1),
        None => format!("line {} is not valid TOML", number + 1),
    }
}

impl Imprint {
    /// Reads a text with the fields.
    ///
    /// # Errors
    ///
    /// Every field that is missing or has a value that is no answer, and fields that nobody knows. The words name the known fields and
    /// hold nothing of the text.
    fn parse(text: &str, source: Source) -> Result<Imprint, String> {
        if text.len() > TEXT_MAX {
            return Err(format!("longer than {TEXT_MAX} bytes"));
        }
        let table: toml::Table = text.parse().map_err(|e: toml::de::Error| syntax_error(text, &e))?;
        let mut problems = Vec::new();
        let unknown = table.keys().filter(|key| !FIELDS.iter().any(|(name, _, _)| name == key)).count();
        if unknown > 0 {
            let names: Vec<&str> = FIELDS.iter().map(|(name, _, _)| *name).collect();
            problems.push(format!("{unknown} unknown field(s); the fields are {}", names.join(", ")));
        }
        let mut values = Vec::new();
        for &(name, optional, kind) in FIELDS {
            let why = match table.get(name).map(toml::Value::as_str) {
                None if name == NEW => {
                    values.push((name, kind, NONE.to_string()));
                    continue;
                }
                None => "is missing".to_string(),
                Some(None) => "is no text in double quotes".to_string(),
                Some(Some(value)) => {
                    let value = value.trim();
                    match fault(value, optional, kind, source) {
                        Some(why) => why,
                        None => {
                            values.push((name, kind, value.to_string()));
                            continue;
                        }
                    }
                }
            };
            problems.push(format!("`{name}` {why}"));
        }
        if problems.is_empty() {
            Ok(Imprint { values, source })
        } else {
            Err(problems.join("\n  "))
        }
    }

    /// The line that a build prints when the pages show the placeholders. `None` with the real facts.
    pub fn warning(&self) -> Option<String> {
        (self.source == Source::Repository).then(|| {
            format!(
                "WARNING: THE IMPRINT IS FAKE. {SECRET} is not set, so /legal/imprint and /legal/support show the placeholders of doc/{FILE}"
            )
        })
    }

    /// The Markdown with every `{{field}}` filled, and without the lines of the fields that are `none`.
    ///
    /// # Errors
    ///
    /// A field that nobody knows, or a `{{` with no end.
    pub fn fill(&self, markdown: &str) -> Result<String, String> {
        let mut out = String::with_capacity(markdown.len());
        'lines: for line in markdown.split_inclusive('\n') {
            let mut done = String::new();
            let mut rest = line;
            while let Some((before, after)) = rest.split_once("{{") {
                let (field, tail) = after.split_once("}}").ok_or_else(|| format!("`{}`: `{{{{` has no end", line.trim()))?;
                let (_, kind, value) = self
                    .values
                    .iter()
                    .find(|(name, _, _)| *name == field.trim())
                    .ok_or_else(|| format!("`{field}` is no field of doc/{FILE}"))?;
                if value.eq_ignore_ascii_case(NONE) {
                    continue 'lines;
                }
                done.push_str(before);
                done.push_str(&value_html(*kind, value));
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

/// A value as it stands in the Markdown.
fn value_html(kind: Kind, value: &str) -> String {
    let href = match kind {
        Kind::Text => return literal(value),
        Kind::Mail => format!("mailto:{value}"),
        Kind::Reach if is_phone(value) => {
            format!("tel:+{}", value.chars().filter(char::is_ascii_digit).collect::<String>())
        }
        // an address on this site is a link from its root, as on every page (the lint of `site_urls` refuses the full one)
        Kind::Reach | Kind::Address => match site_relative(value) {
            root if root.starts_with(['?', '#']) => format!("/{root}"),
            address => address.to_string(),
        },
    };
    format!("<a href=\"{}\">{}</a>", esc(&href), literal(value))
}

/// The facts for the site: those of `secret` (the value of [`SECRET`]) when it holds a text, else the placeholders of the checkout
/// `project_root`. A CI run hands over an empty text when the repository has no such secret.
///
/// # Errors
///
/// `secret` holds a text that is not complete, or the file of the checkout cannot be used.
pub fn load(project_root: &Path, secret: Option<&OsStr>) -> Result<Imprint, String> {
    if let Some(secret) = secret {
        let text = secret.to_str().ok_or_else(|| format!("{SECRET}: not UTF-8"))?;
        if !text.trim().is_empty() {
            return Imprint::parse(text, Source::Secret).map_err(|e| format!("{SECRET}:\n  {e}"));
        }
    }
    let path = project_root.join("doc").join(FILE);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Imprint::parse(&text, Source::Repository).map_err(|e| format!("doc/{FILE}:\n  {e}"))
}

#[cfg(test)]
#[path = "imprint_test.rs"]
mod imprint_test;
