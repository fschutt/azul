//! The content of the Sync SDK page and of the Storage Server page.
//!
//! `docgen::product_page` makes the shell of every product page: the hero and one block for each
//! feature. This module feeds two of those pages from other data. The Sync SDK page gets one
//! block for each use case, with its example in the language the reader picked. The Storage Server
//! page gets one block for each feature of AzCtl, with its picture. Both use the blocks and the
//! label "Status: planned" of the product page.

pub mod downloads;
pub mod sdk;
pub mod server;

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
            ..Feature::default()
        })
        .collect()
}

/// The page of the Sync SDK: the blocks that say what it is (`features`, from
/// `doc/product_pages.toml`), then the use cases with their examples.
pub fn sdk_page(
    product: &Product,
    snippets: &Snippets,
    installation: &Installation,
    features: &[Feature],
) -> Result<String, String> {
    check_languages(installation)?;
    let langbar = super::render_language_picker_widget(installation, " sp-lang-bar", "");
    let about = if features.is_empty() {
        String::new()
    } else {
        format!(
            "<section class=\"pf-section\" aria-label=\"About\">\n<div class=\"container\">\n\
             <ul class=\"pf-list\">\n{}</ul>\n</div>\n</section>\n",
            product_page::feature_blocks_html(features)
        )
    };
    let main = format!(
        "{hero}{about}<section class=\"pf-section\" aria-label=\"Use cases\">\n<div class=\"container\">\n\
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

/// The page of the Storage Server: the title with the download buttons below it, then one block for
/// each feature.
pub fn server_page(product: &Product, content: &server::Content) -> String {
    let blocks = format!(
        "<section class=\"pf-section\" aria-label=\"Features\">\n<div class=\"container\">\n\
         <ul class=\"pf-list\">\n{}</ul>\n</div>\n</section>\n",
        product_page::feature_blocks_html(&content.features())
    );
    let hero = product_page::hero_html(
        &product.name,
        &downloads::hero_html(&content.downloads, &content.download),
    );
    product_page::shell(
        &format!("{} - Azlin", product.name),
        &product.accent,
        &product.id,
        &format!("{hero}{blocks}"),
    )
}

/// Puts the two pages into the list of pages that `product_page::pages` made: a page that is
/// there is replaced, a page that is not is added.
pub fn extend(
    pages: Vec<(String, String)>,
    map: &SiteMap,
    installation: &Installation,
) -> Result<Vec<(String, String)>, String> {
    let snippets = sync_sdk::embedded()?;
    let content = server::Content::parse(&server::content_text())?;
    let about: Vec<Feature> = product_page::embedded()
        .into_iter()
        .find(|page| page.product == SDK_PRODUCT)
        .map(|page| page.features)
        .unwrap_or_default();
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
            None => sdk_page(product, &snippets, installation, &about)?,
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
    fs::write(
        root_dir.join("storage-pages.css"),
        &*crate::live_templates::data("storage_pages/storage-pages.css", CSS),
    )?;
    fs::write(
        root_dir.join("storage-pages.js"),
        &*crate::live_templates::data("storage_pages/storage-pages.js", JS),
    )?;
    let content = server::Content::parse(&server::content_text()).map_err(anyhow::Error::msg)?;
    // the files the page links: the deploy marks the ones that are not published
    if let Some(settings) = &content.downloads {
        fs::write(
            root_dir.join("storage-downloads.json"),
            downloads::json(settings, &content.download),
        )?;
    }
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
