//! The content of the Sync SDK page, the Storage Server page and their docs pages.
//!
//! `docgen::product_page` makes the shell of every product page. This module feeds four pages from
//! other data. The Sync SDK page gets one block for each use case, drawn as the example blocks of
//! /ui are (`docgen::example_block`). The Storage Server page is short: a few sentences about what
//! it is, the download buttons, and a showcase of AzCtl with its pictures and commands. The long
//! material of both products is on their docs pages (`/storage/docs`, `/sdk/docs`, see `docs`).
//! None of these pages carries a status label: the beta bar of the product is the status.

pub mod docs;
pub mod downloads;
pub mod sdk;
pub mod server;

use super::example_block::{self, Example};
use super::product_page::{self, Feature};
use super::site_map::{Product, SiteMap};
use super::sync_sdk::{self, Snippets};
use crate::api::Installation;
use std::path::Path;

/// The id of the Sync SDK in the site map.
pub const SDK_PRODUCT: &str = "sdk";

/// The id of the Storage Server in the site map.
pub const SERVER_PRODUCT: &str = "storage";

static CSS: &str = include_str!("../../../storage_pages/storage-pages.css");

/// Stylesheet link loaded in `<head>` on `/sdk` and `/storage`.
const STORAGE_CSS_LINK: &str = "<link rel=\"stylesheet\" href=\"/storage-pages.css\">";

/// Online SSD/HDD disk tiers on `storage.azlin.io`: `(capacity, monthly, yearly)`.
const SDK_DISK_TIERS: &[(&str, &str, &str)] = &[
    ("100 GB", "EUR 1.49 / mo", "EUR 14.99 / yr"),
    ("200 GB", "EUR 2.49 / mo", "EUR 24.99 / yr"),
    ("500 GB", "EUR 5.49 / mo", "EUR 59.99 / yr"),
    ("1 TB", "EUR 5.99 / mo", "EUR 59.99 / yr"),
    ("2 TB", "EUR 11.99 / mo", "EUR 119.99 / yr"),
    ("5 TB", "EUR 28.99 / mo", "EUR 289 / yr"),
    ("10 TB", "EUR 56.99 / mo", "EUR 569 / yr"),
    ("20 TB", "EUR 109.99 / mo", "EUR 1,099 / yr"),
];

/// Disk + dual-copy tape storage mix tiers on `storage.azlin.io`: `(capacity, split, monthly)`.
const SDK_TAPE_MIX_TIERS: &[(&str, &str, &str)] = &[
    ("100 TB", "20 TB disk + 80 TB tape", "EUR 299 / mo"),
    ("200 TB", "40 TB disk + 160 TB tape", "EUR 549 / mo"),
];

/// The ids of the language tabs of the UI Framework page, the dialects of a group included.
///
/// Both pages use the same picker. A language that the picker shows and that has no printer would
/// leave its tab without an example, so [`extend`] fails on it.
pub fn picker_ids(installation: &Installation) -> Vec<String> {
    let mut ids = Vec::new();
    let order: Vec<String> = if installation.tab_order.is_empty() {
        super::SHIPPED_LANGUAGES.iter().map(|s| s.to_string()).collect()
    } else {
        installation.tab_order.clone()
    };
    for lang in order.iter().filter(|l| super::is_frontpage_language(l)) {
        if let Some(dialect) = installation.dialects.get(lang) {
            ids.extend(dialect.variants.keys().cloned());
        } else if installation
            .languages
            .get(lang)
            .is_some_and(|c| c.dialect_of.is_none())
        {
            ids.push(lang.clone());
        }
    }
    ids
}

/// Fails when the picker shows a language that has no printer.
pub fn check_languages(installation: &Installation) -> Result<(), String> {
    let missing: Vec<String> = picker_ids(installation)
        .into_iter()
        .filter(|id| sync_sdk::lang::by_id(id).is_none())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the language bar shows {missing:?}, and the Sync SDK page has no printer for it. \
             Add one in docgen/sync_sdk/lang or take the language off the bar."
        ))
    }
}

/// The use cases as features of the product page. A block has no label: the beta bar at the top of
/// the page says that the product is not shipped, and a panel without code is empty.
pub fn sdk_features(snippets: &Snippets, examples: &[Example], tabs: &str) -> Vec<Feature> {
    sdk::blocks(snippets, examples, tabs)
        .into_iter()
        .map(|b| Feature {
            name: b.name,
            text: b.text,
            status: None,
            image: None,
            code: Some(b.code),
            ..Feature::default()
        })
        .collect()
}

/// The page of the Sync SDK: the blocks that say what it is (`features`, from
/// `doc/product_pages.toml`), then the use cases with the tabs of all languages. The panels hold
/// the real examples (`sdk::real_examples`) and are empty where there is none.
#[cfg(test)]
pub fn sdk_page(
    product: &Product,
    snippets: &Snippets,
    installation: &Installation,
    features: &[Feature],
) -> Result<String, String> {
    sdk_page_with(product, snippets, installation, features, &sdk::real_examples())
}

/// [`sdk_page`] with the examples given, so that a test can show a block that has code.
#[cfg(test)]
pub fn sdk_page_with(
    product: &Product,
    snippets: &Snippets,
    installation: &Installation,
    features: &[Feature],
    examples: &[Example],
) -> Result<String, String> {
    sdk_page_full(product, snippets, installation, None, features, examples)
}

/// The right-column hero box on `/sdk`: fixed-tier `storage.azlin.io` prices, the 100 TB / 200 TB
/// disk + tape storage mix, and the link to the open Azlin Storage Server it runs on.
pub fn sdk_pricing_box_html() -> String {
    let mut disk_cells = String::new();
    for &(cap, monthly, yearly) in SDK_DISK_TIERS {
        disk_cells.push_str(&format!(
            "<div class=\"sdk-price-tier\">\
             <span class=\"sdk-price-cap\">{}</span>\
             <span class=\"sdk-price-rates\">\
             <span class=\"sdk-price-mo\">{}</span>\
             <span class=\"sdk-price-yr\">{}</span>\
             </span>\
             </div>\n",
            esc(cap),
            esc(monthly),
            esc(yearly),
        ));
    }
    let mut mix_rows = String::new();
    for &(cap, split, monthly) in SDK_TAPE_MIX_TIERS {
        mix_rows.push_str(&format!(
            "<div class=\"sdk-price-mix-row\">\
             <span class=\"sdk-price-mix-spec\">\
             <span class=\"sdk-price-cap\">{}</span>\
             <span class=\"sdk-price-split\">{}</span>\
             </span>\
             <span class=\"sdk-price-mo\">{}</span>\
             </div>\n",
            esc(cap),
            esc(split),
            esc(monthly),
        ));
    }
    format!(
        "<aside class=\"sdk-price-box\" aria-label=\"storage.azlin.io pricing\">\n\
         <div class=\"sdk-price-head\">\
         <span class=\"sdk-price-host\">storage.azlin.io</span>\
         <span class=\"sdk-price-meta\">Zero egress &amp; request fees</span>\
         </div>\n\
         <div class=\"sdk-price-section\">\
         <div class=\"sdk-price-group-head\">\
         <span class=\"sdk-price-label\">SSD / HDD Disk Tiers</span>\
         <span class=\"sdk-price-note\">100% online disk &middot; instant reads</span>\
         </div>\n\
         <div class=\"sdk-price-grid\">\n{disk_cells}</div>\n\
         </div>\n\
         <div class=\"sdk-price-mix\">\
         <div class=\"sdk-price-group-head\">\
         <span class=\"sdk-price-label\">Disk + Tape Storage Mix</span>\
         <span class=\"sdk-price-note\">20% hot disk + 80% dual-copy tape storage</span>\
         </div>\n\
         <div class=\"sdk-price-mix-rows\">\n{mix_rows}</div>\
         <p class=\"sdk-price-mix-desc\">Active and pinned files stay ready on disk; cold archives stream to tape storage and restore automatically on read.</p>\
         </div>\n\
         <p class=\"sdk-price-foot\">Just uses the <a href=\"/storage\">Azlin Storage Server</a> &mdash; connect to <code>storage.azlin.io</code> out of the box or point the SDK at your own self-hosted server. Client-side encrypted.</p>\n\
         </aside>\n"
    )
}

/// [`sdk_page_with`] with the intro of the page: what the Sync SDK is, directly under the title.
pub fn sdk_page_full(
    product: &Product,
    snippets: &Snippets,
    installation: &Installation,
    intro: Option<&str>,
    features: &[Feature],
    examples: &[Example],
) -> Result<String, String> {
    let tabs = super::generate_language_tabs_html(installation);
    let about = product_page::feature_sections_html(features, "About");
    let data = sdk::examples_for_page(snippets, examples);
    // the button to the docs page, where everything that is not on this page is
    let docs_button = docs::href_of(product, docs::SDK_DOCS_PAGE)
        .map(|href| {
            format!(
                "<p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"{}\">Documentation</a></p>\n",
                esc(&href)
            )
        })
        .unwrap_or_default();
    let main = format!(
        "{hero}{about}{blocks}{picker}\n{script}\n{prism}\n",
        hero = product_page::top_html_with_media(
            &product.name,
            intro,
            &docs_button,
            "",
            &sdk_pricing_box_html(),
        ),
        blocks = product_page::feature_sections_html(&sdk_features(snippets, examples, &tabs), "Use cases"),
        picker = super::get_language_picker_script(),
        script = example_block::script_html(
            &example_block::examples_json(&data),
            &super::generate_installation_json(installation, "", "", false),
        ),
        prism = super::get_prism_script(),
    );
    Ok(product_page::shell_with_head(
        &format!("{} - Azlin", product.name),
        &product.accent,
        &product.id,
        &main,
        STORAGE_CSS_LINK,
    ))
}

/// The top of the Storage Server page: the title, a few plain sentences, the buttons (`Download AzCtl`
/// with browser OS auto-detection and `ISO Releases`) and, beside them, a picture of AzCtl.
fn server_hero_html(product: &Product, content: &server::Content, releases_path: &str) -> String {
    let buttons = downloads::server_hero_buttons_html(
        &content.downloads,
        &content.download,
        "ISO Releases",
        releases_path,
    );
    let picture = content
        .picture(&content.hero.picture)
        .map(|p| {
            format!(
                "<div class=\"hero-image-wrapper sp-hero-picture\">\n\
                 <img class=\"hero-image\" src=\"/{}/{}\" alt=\"{}\" width=\"{}\" height=\"{}\">\n</div>\n",
                server::IMAGE_DIR,
                esc(&p.file),
                esc(&p.alt),
                p.width,
                p.height
            )
        })
        .unwrap_or_default();
    product_page::top_html_with_media(
        &product.name,
        Some(&content.hero.text),
        &buttons,
        "",
        &picture,
    )
}

/// The page of the Storage Server: the title with a few sentences and the download buttons, then
/// the showcase of AzCtl. `releases_path` is the address of the releases page.
pub fn server_page(product: &Product, content: &server::Content, releases_path: &str) -> String {
    let features = content.showcase_features_with_output(&|commands, output| {
        example_block::commands_output_column_html(commands, output)
    });
    let main = format!(
        "{hero}{blocks}{script}\n",
        hero = server_hero_html(product, content, releases_path),
        blocks = product_page::feature_sections_html(&features, "AzCtl"),
        script = example_block::commands_script_html(),
    );
    product_page::shell_with_head(
        &format!("{} - Azlin", product.name),
        &product.accent,
        &product.id,
        &main,
        STORAGE_CSS_LINK,
    )
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Puts the pages of this module into the list of pages that `product_page::pages` made: a page
/// that is there is replaced, a page that is not is added.
pub fn extend(
    pages: Vec<(String, String)>,
    map: &SiteMap,
    installation: &Installation,
) -> Result<Vec<(String, String)>, String> {
    let snippets = sync_sdk::embedded()?;
    let content = server::Content::parse(&server::content_text())?;
    let sdk_data = product_page::embedded().into_iter().find(|page| page.product == SDK_PRODUCT);
    let about: Vec<Feature> = sdk_data.as_ref().map(|page| page.features.clone()).unwrap_or_default();
    let intro: Option<String> = sdk_data.and_then(|page| page.intro);
    let mut mine: Vec<(String, String)> = Vec::new();
    for (id, page) in [
        (SDK_PRODUCT, None),
        (SERVER_PRODUCT, Some(&content)),
    ] {
        let product = map
            .product(id)
            .ok_or_else(|| format!("the site map has no product `{id}`"))?;
        let home = product
            .pages()
            .next()
            .ok_or_else(|| format!("the product `{id}` has no page"))?;
        let html = match page {
            None => sdk_page_full(product, &snippets, installation, intro.as_deref(), &about, &sdk::real_examples())?,
            Some(content) => server_page(
                product,
                content,
                &docs::href_of(product, docs::STORAGE_RELEASES_PAGE)?,
            ),
        };
        mine.push((home.path().trim_matches('/').to_string(), html));
    }
    // the storage releases page (carries the Documentation link and the full downloads table)
    if let Some(storage) = map.product(SERVER_PRODUCT) {
        let releases_href = docs::href_of(storage, docs::STORAGE_RELEASES_PAGE)?;
        let docs_href = docs::href_of(storage, docs::STORAGE_DOCS_PAGE)?;
        mine.push((
            releases_href.trim_matches('/').to_string(),
            docs::storage_releases_page(storage, &content, &docs_href),
        ));
    }
    // the docs pages: the long material of the two products
    mine.extend(docs::pages(map, &content)?);
    let mut out: Vec<(String, String)> = pages
        .into_iter()
        .filter(|(path, _)| !mine.iter().any(|(m, _)| m == path))
        .collect();
    out.extend(mine);
    Ok(out)
}

/// Writes the stylesheet, the script and the pictures next to the pages.
pub fn write_assets(project_root: &Path, root_dir: &Path) -> anyhow::Result<()> {
    use std::fs;
    fs::write(
        root_dir.join("storage-pages.css"),
        &*crate::live_templates::data("storage_pages/storage-pages.css", CSS),
    )?;
    let content = server::Content::parse(&server::content_text()).map_err(anyhow::Error::msg)?;
    // the files the page links: the deploy marks the ones that are not published
    if let Some(settings) = &content.downloads {
        fs::write(
            root_dir.join("storage-downloads.json"),
            downloads::json(settings, &content.download, &content.extra_files),
        )?;
    }
    let from = project_root.join("doc").join("storage_pages").join("img");
    let to = root_dir.join(server::IMAGE_DIR);
    fs::create_dir_all(&to)?;
    for picture in &content.pictures {
        fs::copy(from.join(&picture.file), to.join(&picture.file))
            .map_err(|e| anyhow::anyhow!("picture {}: {e}", picture.file))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod mod_test;
