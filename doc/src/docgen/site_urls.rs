//! The lint for the addresses of this site inside the generated pages.
//!
//! A page links its own site from the root (`/ui/guide`, `/ui/images/x.png`). With the full address
//! (`https://azul.rs/ui/guide`) a local build, a staging deploy and a mirror send every click and
//! every image to production. The full address stays where it must: the canonical link, the
//! alternate links, the social cards, the sitemap, and text that readers copy.

use std::path::Path;

use super::SITE_ROOT;

/// The path of an address on this site, so that a link on a page does not leave the site it is
/// on. `https://azul.rs/ui/guide` becomes `/ui/guide`. Other addresses are returned as they are.
///
/// Links and images in the generated pages are root-relative. A local build, a staging deploy and
/// a mirror then serve themselves. The absolute `HTML_ROOT` is for text that leaves the site: the
/// agent files and the commands a reader copies. [`lint`] fails the build when a page
/// carries `https://azul.rs/` anywhere else.
pub fn site_relative(url: &str) -> &str {
    match url.strip_prefix(SITE_ROOT) {
        Some("") => "/",
        Some(rest) if rest.starts_with(['/', '?', '#']) => rest,
        _ => url,
    }
}

/// The address of a path of this site as a reader outside it needs it, for a command to copy.
pub fn absolute_url(url: &str) -> String {
    if url.starts_with('/') && !url.starts_with("//") {
        format!("{SITE_ROOT}{url}")
    } else {
        url.to_string()
    }
}

/// The attributes that carry an address a browser follows or loads.
static URL_ATTRIBUTES: &[&str] = &[
    "href",
    "src",
    "srcset",
    "poster",
    "action",
    "data-src",
    "data-href",
];

/// The most problems one page reports. A page that has one has many.
const PER_PAGE: usize = 5;

/// The patterns, compiled once for all the pages of one run.
struct Linter {
    bodies: regex::Regex,
    tags: regex::Regex,
    attributes: regex::Regex,
}

impl Linter {
    fn new() -> Linter {
        Linter {
            // the text of a script or a style is not markup
            bodies: regex::Regex::new(
                r"(?is)(<(?:script|style)\b[^>]*>)(.*?)(</(?:script|style)>)",
            )
            .expect("a fixed pattern"),
            tags: regex::Regex::new(r"(?s)<([A-Za-z][A-Za-z0-9]*)\b([^>]*)>")
                .expect("a fixed pattern"),
            attributes: regex::Regex::new(
                r#"([A-Za-z_:][-A-Za-z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)')"#,
            )
            .expect("a fixed pattern"),
        }
    }

    /// Every `name="value"` and `name='value'` pair in the text of a tag.
    fn attributes_of(&self, attributes: &str) -> Vec<(String, String)> {
        self.attributes
            .captures_iter(attributes)
            .map(|c| {
                let value = c.get(2).or_else(|| c.get(3)).map_or("", |m| m.as_str());
                (c[1].to_string(), value.to_string())
            })
            .collect()
    }

    /// True for a tag that may name the site by its full address.
    fn may_be_absolute(&self, tag: &str, attributes: &[(String, String)]) -> bool {
        tag.eq_ignore_ascii_case("link")
            && attributes.iter().any(|(name, value)| {
                name.eq_ignore_ascii_case("rel")
                    && value.split_whitespace().any(|r| {
                        r.eq_ignore_ascii_case("canonical") || r.eq_ignore_ascii_case("alternate")
                    })
            })
    }

    fn page(&self, html: &str) -> Vec<String> {
        // Script and style bodies are emptied, and their lines kept, so that the line numbers
        // below are those of the page.
        let markup = self.bodies.replace_all(html, |c: &regex::Captures| {
            format!(
                "{}{}{}",
                &c[1],
                "\n".repeat(c[2].matches('\n').count()),
                &c[3]
            )
        });
        let mut problems = Vec::new();
        for tag in self.tags.captures_iter(&markup) {
            let attributes = self.attributes_of(&tag[2]);
            if self.may_be_absolute(&tag[1], &attributes) {
                continue;
            }
            for (name, value) in attributes {
                let is_url = URL_ATTRIBUTES.iter().any(|a| a.eq_ignore_ascii_case(&name));
                if is_url && names_the_site(&value) {
                    let start = tag.get(0).map_or(0, |m| m.start());
                    let line = markup[..start].matches('\n').count() + 1;
                    problems.push(format!("line {line}: <{} {name}=\"{value}\">", &tag[1]));
                }
            }
        }
        problems
    }
}

/// True when `value` holds an address of this site in its full form.
fn names_the_site(value: &str) -> bool {
    value
        .split(|c: char| c.is_whitespace() || c == ',')
        .any(|part| site_relative(part) != part)
}

/// The tags of `html` that name this site by its full address where they should not. One line per
/// tag, with its line number.
pub fn lint_page(html: &str) -> Vec<String> {
    Linter::new().page(html)
}

/// The pages under `root` that name this site by its full address where they should not. One line
/// per page: the path, how many tags, and the first ones.
pub fn lint(root: &Path) -> Vec<String> {
    let linter = Linter::new();
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(Result::ok)
    {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("html") {
            continue;
        }
        let Ok(html) = std::fs::read_to_string(path) else {
            continue;
        };
        let found = linter.page(&html);
        if found.is_empty() {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path)
            .display()
            .to_string();
        let shown: Vec<&str> = found.iter().take(PER_PAGE).map(String::as_str).collect();
        out.push(format!(
            "{rel}: {} tag(s), first: {}",
            found.len(),
            shown.join("; ")
        ));
    }
    out.sort();
    out
}

#[cfg(test)]
#[path = "site_urls_test.rs"]
mod site_urls_test;
