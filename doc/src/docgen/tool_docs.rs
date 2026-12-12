//! The docs pages of two tools: `/ci/docs` (Azlin CI) and `/pages/proxy/docs` (Page Proxy).
//!
//! The pages of the tools say what the tool does in a few boxes. The long material lives here: every
//! command of the program with its options, and every part of Page Proxy that is not the download. Each
//! page is one Markdown file (`doc/ci_docs/docs.md`, `doc/pages_docs/docs.md`) drawn by
//! `docgen::product_docs`, the same way as `/storage/docs` and `/sdk/docs`. These files ask for no
//! insert: the page is the file.

use crate::docgen::product_docs::{self, Docs};
use crate::docgen::site_map::{Product, SiteMap};
use std::borrow::Cow;

/// The ids of the two docs pages in the site map.
pub const CI_DOCS_PAGE: &str = "ci-docs";
pub const PROXY_DOCS_PAGE: &str = "pages-proxy-docs";

/// The products the two pages belong to.
pub const CI_PRODUCT: &str = "ci";
pub const PAGES_PRODUCT: &str = "pages";

/// The Markdown files, compiled into the binary.
pub static CI_MD: &str = include_str!("../../ci_docs/docs.md");
pub static PROXY_MD: &str = include_str!("../../pages_docs/docs.md");

/// The Markdown of the Azlin CI docs, as the generator reads it: the file of the checkout in live mode,
/// the compiled-in copy otherwise.
pub fn ci_markdown() -> Cow<'static, str> {
    crate::live_templates::data("ci_docs/docs.md", CI_MD)
}

/// The Markdown of the Page Proxy docs, read the same way.
pub fn proxy_markdown() -> Cow<'static, str> {
    crate::live_templates::data("pages_docs/docs.md", PROXY_MD)
}

/// No insert is known: these two files are written by hand, line by line.
fn no_insert(name: &str) -> Result<String, String> {
    Err(format!("these docs know no insert; `{name}` is not one"))
}

/// The page `/ci/docs`.
pub fn ci_docs_page(product: &Product) -> Result<String, String> {
    let markdown = ci_markdown();
    product_docs::page_html(&Docs {
        product,
        page_id: CI_DOCS_PAGE,
        markdown: &markdown,
        resolve: &no_insert,
    })
}

/// The page `/pages/proxy/docs`.
pub fn proxy_docs_page(product: &Product) -> Result<String, String> {
    let markdown = proxy_markdown();
    product_docs::page_html(&Docs {
        product,
        page_id: PROXY_DOCS_PAGE,
        markdown: &markdown,
        resolve: &no_insert,
    })
}

/// The path of a page of a product, without the slashes at its ends.
fn path_of(product: &Product, page_id: &str) -> Result<String, String> {
    product
        .pages()
        .find(|p| p.id == page_id)
        .map(|p| p.path().trim_matches('/').to_string())
        .ok_or_else(|| format!("the site map has no page `{page_id}`"))
}

/// The two docs pages as (path under the site root, html).
pub fn pages(map: &SiteMap) -> Result<Vec<(String, String)>, String> {
    let ci = map
        .product(CI_PRODUCT)
        .ok_or_else(|| format!("the site map has no product `{CI_PRODUCT}`"))?;
    let pages = map
        .product(PAGES_PRODUCT)
        .ok_or_else(|| format!("the site map has no product `{PAGES_PRODUCT}`"))?;
    Ok(vec![
        (path_of(ci, CI_DOCS_PAGE)?, ci_docs_page(ci)?),
        (path_of(pages, PROXY_DOCS_PAGE)?, proxy_docs_page(pages)?),
    ])
}

#[cfg(test)]
#[path = "tool_docs_test.rs"]
mod tool_docs_test;
