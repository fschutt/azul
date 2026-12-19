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
//! `/<code>/<address>/<slug>` with `lang="<code>"`.
//!
//! The files are read from the checkout when the site is written. They are not compiled into the binary.

use std::path::Path;

use super::product_docs::{self, Docs};
use super::site_map::SiteMap;

/// The folder of the sub-pages under `doc/`.
pub const DIR: &str = "docs_pages";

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
    Family { folder: "legal", product: "workspace", page_id: "workspace", base: "legal" },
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

/// Every sub-page as (path under the site root, html).
pub fn pages(project_root: &Path, map: &SiteMap) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for page in read(project_root)? {
        let Some(family) = FAMILIES.iter().find(|f| f.folder == page.folder) else { continue };
        let product = map
            .product(family.product)
            .ok_or_else(|| format!("the site map has no product `{}`", family.product))?;
        let base = base_of(family, map)?;
        let html = product_docs::page_html(&Docs {
            product,
            page_id: family.page_id,
            markdown: &page.markdown,
            resolve: &no_insert,
        })
        .map_err(|e| format!("doc/{DIR}/{}/{}.md: {e}", page.folder, page.slug))?;
        let html = match &page.lang {
            Some(lang) => html.replacen("<html lang=\"en\"", &format!("<html lang=\"{lang}\""), 1),
            None => html,
        };
        out.push((address(&base, &page), html));
    }
    Ok(out)
}

#[cfg(test)]
#[path = "docs_pages_test.rs"]
mod docs_pages_test;
