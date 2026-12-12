//! The header of a blog post: lines of `key: value` between two `---` lines at the top of the file.
//!
//! ```text
//! ---
//! author: Felix Schütt
//! show-email: true
//! ---
//! # Title of the post
//! ```
//!
//! `author: <name>` is the name under the title of the post, in front of the date. A post without it shows the date alone.
//! `show-email: true` puts the "Get notified" form for the product `blog` at the end of the post.
//! `show-email: <product>` uses a product of `doc/site_map.toml`. `false` is the same as no line.
//! A post without a header has no form and no author.

use super::notify::is_known_product;
use super::site_map::SiteMap;

/// The keys a header may hold.
static KEYS: &[&str] = &["author", "show-email"];

/// The longest name of an author.
const MAX_AUTHOR_CHARS: usize = 100;

/// What the header of a post says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    /// The name of the author, as the post shows it.
    pub author: Option<String>,
    /// The product of the form at the end of the post, when the post shows one.
    pub show_email: Option<String>,
}

/// Splits the header from the text of a post. A text without a header comes back whole.
/// The error names the line of the header that is wrong.
pub fn split<'a>(content: &'a str, map: &SiteMap) -> Result<(Header, &'a str), String> {
    let text = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut lines = text.split_inclusive('\n');
    let mut consumed = match lines.next() {
        Some(first) if first.trim_end() == "---" => first.len(),
        _ => return Ok((Header::default(), content)),
    };
    let mut header = Header::default();
    let mut seen: Vec<&str> = Vec::new();
    for (index, line) in lines.enumerate() {
        consumed += line.len();
        let number = index + 2;
        let trimmed = line.trim();
        if trimmed == "---" {
            return Ok((header, &text[consumed..]));
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else {
            return Err(format!("header line {number}: expected `key: value`, found `{trimmed}`"));
        };
        let (key, value) = (key.trim(), value.trim());
        let Some(known) = KEYS.iter().find(|k| **k == key) else {
            return Err(format!(
                "header line {number}: unknown key `{key}`. The keys are: {}",
                KEYS.join(", ")
            ));
        };
        if seen.contains(known) {
            return Err(format!("header line {number}: `{key}` is given twice"));
        }
        seen.push(known);
        match *known {
            "author" => header.author = Some(author(value).map_err(|e| format!("header line {number}: {e}"))?),
            _ => header.show_email = show_email(value, map).map_err(|e| format!("header line {number}: {e}"))?,
        }
    }
    Err("the header is not closed by a `---` line".to_string())
}

/// The name of an author: some text on one line, as it should be written under the title.
fn author(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Err("`author` has no name".to_string());
    }
    if value.chars().count() > MAX_AUTHOR_CHARS || value.chars().any(char::is_control) {
        return Err(format!("`author: {value}` is not a name: one line of at most {MAX_AUTHOR_CHARS} characters"));
    }
    Ok(value.to_string())
}

fn show_email(value: &str, map: &SiteMap) -> Result<Option<String>, String> {
    match value {
        "true" => Ok(Some("blog".to_string())),
        "false" => Ok(None),
        slug if is_known_product(map, slug) => Ok(Some(slug.to_string())),
        other => Err(format!(
            "`show-email: {other}` is not `true`, `false` or a product of the site map"
        )),
    }
}

#[cfg(test)]
#[path = "blog_header_test.rs"]
mod blog_header_test;
