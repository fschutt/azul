//! The content of the Storage SDK page and of the Storage Server page.
//!
//! `docgen::product_page` makes the shell of every product page: the hero and one block for each
//! feature. This module feeds two of those pages from other data. The Storage SDK page gets one
//! block for each use case, with its example in the language the reader picked. The Storage Server
//! page gets one block for each feature of AzCtl, with its picture. Both use the blocks and the
//! label "Status: planned" of the product page.

pub mod sdk;
pub mod server;

use super::product_page::{self, Feature};
use super::site_map::{Product, SiteMap};
use super::storage_sdk::{self, Snippets};
use crate::api::Installation;
use std::path::Path;

/// The id of the Storage SDK in the site map.
pub const SDK_PRODUCT: &str = "storage-sdk";

/// The id of the Storage Server in the site map.
pub const SERVER_PRODUCT: &str = "storage-server";

static CSS: &str = include_str!("../../../storage_pages/storage-pages.css");
static JS: &str = include_str!("../../../storage_pages/storage-pages.js");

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
        .filter(|id| storage_sdk::lang::by_id(id).is_none())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the language bar shows {missing:?}, and the Storage SDK page has no printer for it. \
             Add one in docgen/storage_sdk/lang or take the language off the bar."
        ))
    }
}

/// The use cases as features of the product page. The label is on every one: the SDK is planned.
pub fn sdk_features(snippets: &Snippets) -> Vec<Feature> {
    sdk::blocks(snippets)
        .into_iter()
        .map(|b| Feature {
            name: b.name,
            text: b.text,
            status: Some("planned".to_string()),
            image: None,
            code: Some(b.code),
        })
        .collect()
}

/// The page of the Storage SDK.
pub fn sdk_page(
    product: &Product,
    snippets: &Snippets,
    installation: &Installation,
) -> Result<String, String> {
    check_languages(installation)?;
    let langbar = super::render_language_picker_widget(installation, " sp-lang-bar", "");
    let main = format!(
        "{hero}<section class=\"pf-section\" aria-label=\"Use cases\">\n<div class=\"container\">\n\
         {head}<ul class=\"pf-list\">\n{blocks}</ul>\n{tail}</div>\n</section>\n{picker}\
         <script src=\"/storage-pages.js\" defer></script>\n",
        hero = product_page::hero_html(&product.name, ""),
        head = sdk::head(&langbar),
        blocks = product_page::feature_blocks_html(&sdk_features(snippets)),
        tail = sdk::tail(snippets),
        picker = super::get_language_picker_script(),
    );
    Ok(product_page::shell(
        &format!("{} - Azlin", product.name),
        &product.accent,
        &product.id,
        &main,
    ))
}

/// The page of the Storage Server.
pub fn server_page(product: &Product, content: &server::Content) -> String {
    product_page::page_html(product, &content.features())
}

/// Puts the two pages into the list of pages that `product_page::pages` made: a page that is
/// there is replaced, a page that is not is added.
pub fn extend(
    pages: Vec<(String, String)>,
    map: &SiteMap,
    installation: &Installation,
) -> Result<Vec<(String, String)>, String> {
    let snippets = storage_sdk::embedded()?;
    let content = server::Content::parse(server::CONTENT)?;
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
            None => sdk_page(product, &snippets, installation)?,
            Some(content) => server_page(product, content),
        };
        mine.push((home.path().trim_matches('/').to_string(), html));
    }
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
    fs::write(root_dir.join("storage-pages.css"), CSS)?;
    fs::write(root_dir.join("storage-pages.js"), JS)?;
    let content = server::Content::parse(server::CONTENT).map_err(anyhow::Error::msg)?;
    let from = project_root.join("doc").join("storage_pages").join("img");
    let to = root_dir.join(server::IMAGE_DIR);
    fs::create_dir_all(&to)?;
    for block in &content.features {
        if let Some(image) = &block.image {
            fs::copy(from.join(&image.file), to.join(&image.file))
                .map_err(|e| anyhow::anyhow!("picture {}: {e}", image.file))?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod mod_test;
