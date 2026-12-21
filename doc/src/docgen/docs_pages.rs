//! The sub-pages of the docs: one page for each feature that needs steps or a reference of its own.
//!
//! The docs of a product have an entry page (`/ci/docs`, one Markdown file, see [`super::tool_docs`] and
//! [`super::storage_pages::docs`]). A sub-page is one more Markdown file, `doc/docs_pages/<family>/<slug>.md`, and it is written at
//! `<address of the entry page>/<slug>`. It has the format and the shell of an entry page ([`super::product_docs`]): a title, `## `
//! sections, no table, the list of contents on the left. It asks for no insert. The entry page links its sub-pages in a section of
//! its own, in Markdown, and a sub-page links back in its last section.
//!
//! A family is a folder: the product whose colors and menu the pages take, the page of the site map that they light, and the address
//! of the entry page. The family `site` holds the pages of the site itself (`/docs/browsers`), the family `legal` the pages the
//! footer links (`/legal/privacy`).
//!
//! A file `<slug>.<code>.md` is the translation of `<slug>.md` in the language `<code>` (`doc/l10n/DOCS.md`). It is written at
//! `/<code>/<address>/<slug>` with `lang="<code>"`. Both pages name each other in the head (`hreflang`) and in the last line of the
//! footer, and the menu and the footer of the translation are in its language (`l10n/pass.rs`).
//!
//! The pages of the family `legal` take their facts from `doc/imprint.toml` ([`super::imprint`]).
//!
//! The files are read from the checkout when the site is written. They are not compiled into the binary.

use std::path::Path;

use super::imprint;
use super::product_docs::{self, Docs};
use super::site_map::SiteMap;
use super::SITE_ROOT;

/// The folder of the sub-pages under `doc/`.
pub const DIR: &str = "docs_pages";

/// The family of the pages that the footer links. It is the folder and the address.
const LEGAL: &str = "legal";

/// A family of sub-pages.
pub struct Family {
    /// The folder under [`DIR`].
    pub folder: &'static str,
    /// The product of the site map: its colors and its menu.
    pub product: &'static str,
    /// The page of the site map that the sub-pages light in the navigation.
    pub page_id: &'static str,
    /// The address of the entry page, without the slashes at its ends. Empty: the address of `page_id` in the site map.
    pub base: &'static str,
}

/// The families, in the order of the products.
pub static FAMILIES: &[Family] = &[
    Family { folder: "workspace", product: "workspace", page_id: "app-workspace", base: "apps/workspace/docs" },
    Family { folder: "storage", product: "storage", page_id: "storage-docs", base: "" },
    Family { folder: "sdk", product: "sdk", page_id: "sdk-docs", base: "" },
    Family { folder: "ci", product: "ci", page_id: "ci-docs", base: "" },
    Family { folder: "pages", product: "pages", page_id: "pages-proxy-docs", base: "" },
    Family { folder: "site", product: "workspace", page_id: "workspace", base: "docs" },
    Family { folder: LEGAL, product: "workspace", page_id: "workspace", base: LEGAL },
];

/// One sub-page as it is in the checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubPage {
    pub folder: String,
    pub slug: String,
    /// The language of a translation (`de` for `<slug>.de.md`), `None` for the English file.
    pub lang: Option<String>,
    pub markdown: String,
}

/// True for a slug: lower-case letters, digits and `-`, and a letter or a digit at both ends.
pub fn is_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !slug.starts_with('-')
        && !slug.ends_with('-')
}

/// The address of the entry page of a family, without the slashes at its ends.
pub fn base_of(family: &Family, map: &SiteMap) -> Result<String, String> {
    if !family.base.is_empty() {
        return Ok(family.base.to_string());
    }
    map.product(family.product)
        .and_then(|product| product.pages().find(|page| page.id == family.page_id))
        .map(|page| page.path().trim_matches('/').to_string())
        .ok_or_else(|| format!("the site map has no page `{}` of the product `{}`", family.page_id, family.product))
}

/// The sub-pages of the checkout `project_root`, by family and by name. A family with no folder has none.
pub fn read(project_root: &Path) -> Result<Vec<SubPage>, String> {
    let mut out = Vec::new();
    for family in FAMILIES {
        let dir = project_root.join("doc").join(DIR).join(family.folder);
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.ends_with(".md"))
            .collect();
        names.sort();
        for name in names {
            let stem = name.trim_end_matches(".md");
            let (slug, lang) = match stem.split_once('.') {
                Some((slug, lang)) => (slug, Some(lang.to_string())),
                None => (stem, None),
            };
            if !is_slug(slug) || lang.as_deref().is_some_and(|l| !is_slug(l)) {
                return Err(format!("{}/{name}: bad file name, want SLUG.md or SLUG.LANG.md", dir.display()));
            }
            let markdown = std::fs::read_to_string(dir.join(&name)).map_err(|e| format!("{}/{name}: {e}", dir.display()))?;
            out.push(SubPage { folder: family.folder.to_string(), slug: slug.to_string(), lang, markdown });
        }
    }
    Ok(out)
}

/// A sub-page knows no insert.
fn no_insert(name: &str) -> Result<String, String> {
    Err(format!("a sub-page of the docs knows no insert; `{name}` is not one"))
}

/// The address of a sub-page under the site root, without the slashes at its ends.
pub fn address(base: &str, page: &SubPage) -> String {
    match &page.lang {
        Some(lang) => format!("{lang}/{base}/{}", page.slug),
        None => format!("{base}/{}", page.slug),
    }
}

/// The page of a translation: it says its language, and a link of the footer to a page that the language has leads there.
fn in_language(html: &str, lang: &str) -> String {
    let mut html = html.replacen("<html lang=\"en\"", &format!("<html lang=\"{lang}\""), 1);
    for (slug, _) in super::FOOTER_LEGAL {
        html = html.replace(&format!("href=\"/{LEGAL}/{slug}\" data-lang-href"), &format!("href=\"/{lang}/{LEGAL}/{slug}\" data-lang-href"));
    }
    html
}

/// The page `html` with its twins: `twins` are the languages the document has with their addresses, English first, and `current` is the
/// language of `html`. The head names them (`hreflang`), and one line below the credit of the footer links them, the current one in
/// square brackets (as the line of `l10n/tree.rs` on a page that the script translates).
fn with_twins(html: &str, twins: &[(String, String)], current: &str) -> Result<String, String> {
    let mut twins: Vec<&(String, String)> = twins.iter().collect();
    let alternates: String = twins
        .iter()
        .map(|(code, path)| format!("<link rel=\"alternate\" hreflang=\"{code}\" href=\"{SITE_ROOT}/{path}\">\n"))
        .collect();
    twins.sort();
    let links: Vec<String> = twins
        .iter()
        .map(|(code, path)| {
            let (aria, text) = if code == current { (" aria-current=\"true\"", format!("[{code}]")) } else { ("", code.clone()) };
            format!("<a href=\"/{path}\" lang=\"{code}\" hreflang=\"{code}\" translate=\"no\"{aria}>{text}</a>")
        })
        .collect();
    let head = html.find("</head>").ok_or("the page has no </head>")?;
    let footer = html.rfind("</footer>").ok_or("the page has no </footer>")?;
    let line = html[..footer].rfind("</p>").map_or(footer, |at| at + "</p>".len());
    if head > line {
        return Err("the footer stands before the end of the head".to_string());
    }
    Ok(format!(
        "{}{alternates}{}<p class=\"site-lang\">{}</p>{}",
        &html[..head],
        &html[head..line],
        links.join(" / "),
        &html[line..]
    ))
}

/// Every sub-page as (path under the site root, html). With `require_imprint` (the release build) a gap in `doc/imprint.toml` is an
/// error.
pub fn pages(project_root: &Path, map: &SiteMap, require_imprint: bool) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    let facts = imprint::load(project_root, require_imprint)?;
    let all = read(project_root)?;
    for page in &all {
        let Some(family) = FAMILIES.iter().find(|f| f.folder == page.folder) else { continue };
        let product = map
            .product(family.product)
            .ok_or_else(|| format!("the site map has no product `{}`", family.product))?;
        let base = base_of(family, map)?;
        let file = format!("doc/{DIR}/{}/{}{}.md", page.folder, page.slug, page.lang.as_ref().map(|l| format!(".{l}")).unwrap_or_default());
        let markdown = if page.folder == LEGAL {
            facts.fill(&page.markdown).map_err(|e| format!("{file}: {e}"))?
        } else {
            page.markdown.clone()
        };
        let html = product_docs::page_html(&Docs {
            product,
            page_id: family.page_id,
            markdown: &markdown,
            resolve: &no_insert,
        })
        .map_err(|e| format!("{file}: {e}"))?;
        let html = match &page.lang {
            Some(lang) => in_language(&html, lang),
            None => html,
        };
        let twins: Vec<(String, String)> = all
            .iter()
            .filter(|p| p.folder == page.folder && p.slug == page.slug)
            .map(|p| (p.lang.clone().unwrap_or_else(|| "en".to_string()), address(&base, p)))
            .collect();
        let html = if twins.len() > 1 {
            with_twins(&html, &twins, page.lang.as_deref().unwrap_or("en")).map_err(|e| format!("{file}: {e}"))?
        } else {
            html
        };
        out.push((address(&base, page), html));
    }
    Ok(out)
}

#[cfg(test)]
#[path = "docs_pages_test.rs"]
mod docs_pages_test;
