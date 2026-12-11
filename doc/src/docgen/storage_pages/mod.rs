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

/// The plans of `storage.azlin.io`: `(size, price by the month in EUR)`. They are the signed price
/// ladder of the storage server, the one the owner decided on 2026-10-15 (`azlin-proto`, seed
/// `decided`). A plan is one size with one price. Nothing else is billed. The page shows the
/// monthly prices only: the yearly ones are lower and need not be on the page.
static SDK_PLANS: &[(&str, &str)] = &[
    ("100 GB", "1.49"),
    ("200 GB", "2.49"),
    ("500 GB", "5.49"),
    ("1 TB", "5.99"),
    ("2 TB", "11.99"),
    ("5 TB", "28.99"),
    ("10 TB", "56.99"),
    ("20 TB", "109.99"),
];

/// The two sizes above the ladder. They are shown greyed out, with an asterisk, and say "on request"
/// where the others show a price: 80 % of the bytes are on tape, the tape is rented from a third
/// party, and no price is public before that party has been asked (owner, 2026-12-10). No number
/// stands for these two sizes anywhere on the site.
static SDK_BIG_PLANS: &[(&str, &str)] = &[("100 TB", "on request"), ("200 TB", "on request")];

/// The note under the plans that the asterisk of the big sizes points to.
const SDK_BIG_PLANS_NOTE: &str = "* uses 80% tape storage, on request only";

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

/// The use cases in one grid, two examples beside each other on a desktop and one per row on a
/// narrow screen. The code column is the same component as on `/ui`: its language buttons and the
/// id of its panel are what the shared language picker updates. A block without a real example has
/// no code box.
pub fn sdk_use_cases_html(snippets: &Snippets, examples: &[Example], tabs: &str) -> String {
    let blocks = sdk::blocks(snippets, examples, tabs);
    if blocks.is_empty() {
        return String::new();
    }
    let mut cells = String::new();
    for block in blocks {
        cells.push_str(&format!(
            "<article class=\"sdk-use-case\" aria-label=\"{label}\">\n\
             <div class=\"feature-intro\">\n\
             <h2 class=\"feature-title\">{name}</h2>\n\
             <div class=\"description\">\n<p>{text}</p>\n</div>\n\
             </div>\n",
            label = esc(&block.name),
            name = esc(&block.name),
            text = esc(&block.text),
        ));
        if let Some(code) = block.code {
            cells.push_str(&format!("<div class=\"feature-code\">\n{code}\n</div>\n"));
        }
        cells.push_str("</article>\n");
    }
    format!(
        "<section class=\"pf-section sdk-use-cases\" aria-label=\"Use cases\">\n\
         <div class=\"container\">\n<div class=\"sdk-use-case-grid\">\n{cells}</div>\n\
         </div>\n</section>\n"
    )
}

/// The page of the Sync SDK: the blocks that say what it is (`features`, from
/// `doc/product_pages.toml`), then the use cases. Every use case has an example
/// (`sdk::real_examples`) and shows it with the tabs of all languages.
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
    sdk_page_full(product, snippets, installation, None, None, features, examples)
}

/// The right-column hero box on `/sdk`: the monthly prices of the plans of `storage.azlin.io`, the
/// two big sizes greyed out with an asterisk and "on request" in place of a price.
pub fn sdk_pricing_box_html() -> String {
    let mut cells = String::new();
    for &(size, monthly) in SDK_PLANS {
        cells.push_str(&format!(
            "<div class=\"sdk-price-tier\">\
             <span class=\"sdk-price-cap\">{}</span>\
             <span class=\"sdk-price-mo\">{}</span>\
             </div>\n",
            esc(size),
            esc(monthly),
        ));
    }
    for &(size, monthly) in SDK_BIG_PLANS {
        cells.push_str(&format!(
            "<div class=\"sdk-price-tier sdk-price-off\">\
             <span class=\"sdk-price-cap\">{}*</span>\
             <span class=\"sdk-price-mo\">{}</span>\
             </div>\n",
            esc(size),
            esc(monthly),
        ));
    }
    format!(
        "<aside class=\"sdk-price-box\" aria-label=\"storage.azlin.io plans and prices\">\n\
         <div class=\"sdk-price-head\">\
         <span class=\"sdk-price-host\">storage.azlin.io</span>\
         <span class=\"sdk-price-meta\">EUR per month</span>\
         </div>\n\
         <div class=\"sdk-price-section\">\
         <div class=\"sdk-price-grid\">\n{cells}</div>\n\
         <p class=\"sdk-price-note\">{note}</p>\
         </div>\n\
         </aside>\n",
        note = esc(SDK_BIG_PLANS_NOTE),
    )
}

/// [`sdk_page_with`] with the headline of the page (the title in the band in place of the product
/// name) and its intro: what the Sync SDK is, directly under the title.
pub fn sdk_page_full(
    product: &Product,
    snippets: &Snippets,
    installation: &Installation,
    headline: Option<&str>,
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
        "{hero}{about}{blocks}{picker}\n{script}\n{prism}\n{closing}",
        hero = product_page::top_html_with_media(
            product_page::heading_of(&product.name, headline),
            intro,
            &docs_button,
            "",
            &sdk_pricing_box_html(),
        ),
        blocks = sdk_use_cases_html(snippets, examples, &tabs),
        picker = super::get_language_picker_script(),
        script = example_block::script_html(
            &example_block::examples_json(&data),
            &super::generate_installation_json(installation, "", "", false),
        ),
        prism = super::get_prism_script(),
        closing = product_page::closing_band_slot(&product.id),
    );
    Ok(product_page::shell_with_head(
        &format!("{} - Azlin", product.name),
        &product.accent,
        &product.id,
        &main,
        STORAGE_CSS_LINK,
    ))
}

/// The top of the Storage Server page: the title, a few plain sentences, the buttons (`Download Azlin Control`,
/// which leads to the page of the tool, and `ISO Releases`) and, beside them, the hero picture (AzCtl on a desktop, AzDrive on a phone).
fn server_hero_html(product: &Product, content: &server::Content, releases_path: &str) -> String {
    let tool_path = super::tool_pages::path_of(&product.id).unwrap_or_default();
    let buttons = downloads::server_hero_buttons_html(
        &content.downloads,
        &content.download,
        &tool_path,
        "ISO Releases",
        releases_path,
    );
    product_page::top_html_with_media(
        product_page::heading_of(&product.name, product_page::headline_of(&product.id).as_deref()),
        Some(&content.hero.text),
        &buttons,
        "",
        &product_page::hero_picture_slot(&product.id),
    )
}

/// The page of the Storage Server: the title with a few sentences and the download buttons, then
/// the showcase of AzCtl. `releases_path` is the address of the releases page.
pub fn server_page(product: &Product, content: &server::Content, releases_path: &str) -> String {
    let features = content.showcase_features_with_output(&|commands, output| {
        example_block::commands_output_column_html(commands, output)
    });
    let main = format!(
        "{hero}{blocks}{script}\n{closing}",
        hero = server_hero_html(product, content, releases_path),
        closing = product_page::closing_band_slot(&product.id),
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
    let headline: Option<String> = product_page::headline_of(SDK_PRODUCT);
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
            None => sdk_page_full(
                product,
                &snippets,
                installation,
                headline.as_deref(),
                intro.as_deref(),
                &about,
                &sdk::real_examples(),
            )?,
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
