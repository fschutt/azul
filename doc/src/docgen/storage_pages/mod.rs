//! The content of the Storage SDK page and of the Storage Server page.
//!
//! The shell of both pages (the hero, the navigation, the first sections) comes from
//! `docgen::roadmap`. This module adds the sections below it: the use cases with their examples
//! for the Storage SDK, the features with their AzCtl pictures for the Storage Server. It touches
//! the shell in one place, [`extend`], which puts the sections in front of the closing `</main>`.

pub mod sdk;
pub mod server;

use super::storage_sdk;
use crate::api::Installation;
use std::path::Path;

/// The path of the Storage SDK page, as `docgen::roadmap::pages` names it.
pub const SDK_PATH: &str = "storage-sdk";

/// The path of the Storage Server page.
pub const SERVER_PATH: &str = "storage-server";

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

/// Puts `sections` in front of the closing `</main>` of `html`.
fn splice(html: &str, sections: &str, what: &str) -> Result<String, String> {
    let at = html
        .rfind("</main>")
        .ok_or_else(|| format!("the shell of the {what} page has no </main>"))?;
    Ok(format!("{}{}{}", &html[..at], sections, &html[at..]))
}

/// Adds the sections to the pages of the Storage SDK and the Storage Server.
///
/// `pages` is what `docgen::roadmap::pages` made: (path below the site root, html).
pub fn extend(
    pages: Vec<(String, String)>,
    installation: &Installation,
) -> Result<Vec<(String, String)>, String> {
    check_languages(installation)?;
    let snippets = storage_sdk::embedded()?;
    let content = server::Content::parse(server::CONTENT)?;
    let langbar =
        super::render_language_picker_widget(installation, " sp-lang-bar", "");
    let sdk_block = format!(
        "{}{}\n",
        sdk::sections(&snippets, &langbar),
        super::get_language_picker_script()
    ) + "<script src=\"/storage-pages.js\" defer></script>\n";
    let server_block = server::sections(&content);
    let mut seen_sdk = false;
    let mut seen_server = false;
    let mut out = Vec::new();
    for (path, html) in pages {
        let html = if path == SDK_PATH {
            seen_sdk = true;
            splice(&html, &sdk_block, "Storage SDK")?
        } else if path == SERVER_PATH {
            seen_server = true;
            splice(&html, &server_block, "Storage Server")?
        } else {
            html
        };
        out.push((path, html));
    }
    if !seen_sdk || !seen_server {
        return Err(format!(
            "docgen::roadmap made no page at `{SDK_PATH}` or at `{SERVER_PATH}`"
        ));
    }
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
    for image in &content.images {
        fs::copy(from.join(&image.file), to.join(&image.file))
            .map_err(|e| anyhow::anyhow!("picture {}: {e}", image.file))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod mod_test;
