//! The releases whose files the pages of the site link, and the pages that link them.
//!
//! The files are not in this repository. A page links a file of a release by one address
//! ([`downloads::release_asset_url`]), and the release may not exist, or may not hold the file, on the day the site is
//! deployed. A link to a file that does not exist is never a dead link: the deploy turns it into the grey box (or the
//! words) "Not yet available".
//!
//! The deploy needs to know which pages to rewrite. This module finds them, so nobody keeps a list of paths in
//! `rust.yml`. The data names the releases: the Storage Server in `doc/storage_pages/storage_server.toml`, every other
//! tool in `doc/tool_pages.toml`. The pages are the pages the build wrote that contain an address of one of those
//! releases. The result is `release-downloads.json` in the root of the site. The deploy reads it and calls
//! `scripts/prune_dead_release_links.py --releases`.
//!
//! The name of the downloads repository of the Storage Server is written once, in `storage_server.toml`. This module
//! reads it from there.

use std::path::{Path, PathBuf};

use super::{
    storage_pages::{downloads, server},
    tool_pages::{self, Release},
};

/// The name of the file in the root of the site.
pub const FILE: &str = "release-downloads.json";

/// A release and the pages that link its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marked {
    pub repo: String,
    pub tag: String,
    /// The names of the files the pages link.
    pub files: Vec<String>,
    /// The pages that link one of them, by their path under the site root without a slash at the ends (`storage/ctl`).
    /// The page has two files, `<path>.html` and `<path>/index.html`.
    pub pages: Vec<String>,
}

/// Adds `release` to the list. A release with the same repository and tag is the same release: its files are joined.
fn join(list: &mut Vec<Release>, release: Release) {
    match list.iter_mut().find(|r| r.repo == release.repo && r.tag == release.tag) {
        Some(known) => {
            for file in release.files {
                if !known.files.contains(&file) {
                    known.files.push(file);
                }
            }
        }
        None => list.push(release),
    }
}

/// Every release the pages of the site link, each once: the Storage Server with all its files, then the releases of the
/// tools. The data of the Storage Server and of the tools is the only source.
pub fn known() -> Result<Vec<Release>, String> {
    let content = server::Content::parse(&server::content_text())?;
    let settings = content
        .downloads
        .as_ref()
        .ok_or_else(|| "the Storage Server data has no [downloads] table".to_string())?;
    let mut out = Vec::new();
    join(
        &mut out,
        Release {
            repo: settings.repo.clone(),
            tag: settings.tag.clone(),
            checksums: settings.checksums.file.clone(),
            files: downloads::files(settings, &content.download, &content.extra_files),
        },
    );
    for release in tool_pages::releases()? {
        join(&mut out, release);
    }
    Ok(out)
}

/// The start of every address of a file of the release, from the one address builder.
pub fn prefix(release: &Release) -> String {
    downloads::release_asset_url(&release.repo, &release.tag, "")
}

/// The pages, by path, whose text holds an address of a file of the release.
pub fn pages_linking(pages: &[(String, String)], release: &Release) -> Vec<String> {
    let prefix = prefix(release);
    let mut out: Vec<String> = pages
        .iter()
        .filter(|(_, html)| html.contains(&prefix))
        .map(|(path, _)| path.clone())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The releases that have a page, with their pages. `pages` are (path, html) of every page the build wrote.
pub fn collect(pages: &[(String, String)]) -> Result<Vec<Marked>, String> {
    let mut out = Vec::new();
    for release in known()? {
        let linked = pages_linking(pages, &release);
        if linked.is_empty() {
            continue;
        }
        out.push(Marked { repo: release.repo, tag: release.tag, files: release.files, pages: linked });
    }
    Ok(out)
}

/// The text of `release-downloads.json`.
pub fn json(marked: &[Marked]) -> String {
    let releases: Vec<serde_json::Value> = marked
        .iter()
        .map(|m| {
            serde_json::json!({
                "repo": m.repo,
                "tag": m.tag,
                "files": m.files,
                "pages": m.pages,
            })
        })
        .collect();
    let mut text = serde_json::to_string_pretty(&serde_json::json!({ "releases": releases })).unwrap_or_default();
    text.push('\n');
    text
}

/// The path of a page from the file the build wrote for it, `None` for a file that is not a page of its own
/// (the `index.html` twin).
fn page_path(root: &Path, file: &Path) -> Option<String> {
    let relative = file.strip_prefix(root).ok()?;
    if relative.file_name()? == "index.html" {
        return None;
    }
    let text = relative.to_str()?.strip_suffix(".html")?;
    Some(text.replace('\\', "/"))
}

/// Writes `release-downloads.json` into the site, from the files the build wrote (`written`, as `marketing::write_site`
/// gives them).
pub fn write(root: &Path, written: &[PathBuf]) -> anyhow::Result<()> {
    let mut pages = Vec::new();
    for file in written {
        if let Some(path) = page_path(root, file) {
            pages.push((path, std::fs::read_to_string(file)?));
        }
    }
    let marked = collect(&pages).map_err(anyhow::Error::msg)?;
    std::fs::write(root.join(FILE), json(&marked))?;
    Ok(())
}

#[cfg(test)]
#[path = "release_downloads_test.rs"]
mod release_downloads_test;
