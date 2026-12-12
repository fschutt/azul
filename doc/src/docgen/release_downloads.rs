//! The releases whose files the pages of the site link, and the pages that link them.
//!
//! The files are not in this repository. A page links a file of a release by one address
//! ([`downloads::release_asset_url`]), and the release may not exist, or may not hold the file, on the day the site is
//! deployed. A link to a file that does not exist is never a dead link: the deploy turns it into the grey box (or the
//! words) "Not yet available".
//!
//! The deploy needs to know which pages to rewrite. This module finds them, so nobody keeps a list of paths in
//! `rust.yml`. The data names the releases: the Storage Server in `doc/storage_pages/storage_server.toml`, every other
//! tool in `doc/tool_pages.toml`, and the release `<version>` of the site, which holds the demos the pages of the apps
//! link. The pages are the pages the build wrote that contain an address of one of those releases. The result is
//! `release-downloads.json` in the root of the site. The deploy reads it and calls
//! `scripts/prune_dead_release_links.py --releases`.
//!
//! The deploy asks GitHub which files a release holds at that moment. The pages of the apps are right for that moment
//! only: a site deployed before the demos were published greys every demo out, and stays so until the site is
//! deployed again (`run_mode` `website`).
//!
//! The name of the downloads repository of the Storage Server is written once, in `storage_server.toml`. This module
//! reads it from there.

use std::path::{Path, PathBuf};

use super::{
    storage_pages::{downloads, server},
    tool_pages::{self, Release},
};
use crate::dllgen::deploy::RELEASE_REPO;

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

impl Marked {
    fn of(release: Release) -> Marked {
        Marked { repo: release.repo, tag: release.tag, files: release.files, pages: Vec::new() }
    }

    /// The start of every address of a file of the release, from the one address builder.
    pub fn prefix(&self) -> String {
        downloads::release_asset_url(&self.repo, &self.tag, "")
    }
}

/// Adds `release` to the list. A release with the same repository and tag is the same release: its files are joined.
fn join(list: &mut Vec<Marked>, release: Marked) {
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

/// Every release the pages of the site link, each once, without pages: the Storage Server with all its files, then the
/// releases of the tools, then the release `version` of the site (the demos). The data of the Storage Server and of the tools is
/// the only source of the first ones. The files of the release `version` are the ones the pages link, found in `collect`.
pub fn known(version: &str) -> Result<Vec<Marked>, String> {
    let content = server::Content::parse(&server::content_text())?;
    let settings = content
        .downloads
        .as_ref()
        .ok_or_else(|| "the Storage Server data has no [downloads] table".to_string())?;
    let mut out = Vec::new();
    join(
        &mut out,
        Marked {
            repo: settings.repo.clone(),
            tag: settings.tag.clone(),
            files: downloads::files(settings, &content.download, &content.extra_files),
            pages: Vec::new(),
        },
    );
    for release in tool_pages::releases()? {
        join(&mut out, Marked::of(release));
    }
    join(&mut out, Marked { repo: RELEASE_REPO.to_string(), tag: version.to_string(), files: Vec::new(), pages: Vec::new() });
    Ok(out)
}

/// The pages, by path, whose text holds an address of a file of the release.
pub fn pages_linking(pages: &[(String, String)], release: &Marked) -> Vec<String> {
    let prefix = release.prefix();
    let mut out: Vec<String> = pages
        .iter()
        .filter(|(_, html)| html.contains(&prefix))
        .map(|(path, _)| path.clone())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The names of the files of the release that the pages link, sorted, each once. A name ends at the end of the address:
/// at a quote, an angle bracket, a space or a bracket.
pub fn files_linked(pages: &[(String, String)], release: &Marked) -> Vec<String> {
    let prefix = release.prefix();
    let mut out: Vec<String> = Vec::new();
    for (_, html) in pages {
        let mut rest = html.as_str();
        while let Some(at) = rest.find(&prefix) {
            rest = &rest[at + prefix.len()..];
            let end = rest.find(|c: char| matches!(c, '"' | '\'' | '<' | '>' | ' ' | ')' | '\\' | '\n')).unwrap_or(rest.len());
            if end > 0 {
                out.push(rest[..end].to_string());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The releases that have a page, with their pages. `pages` are (path, html) of every page the build wrote, `version` is the
/// version of the site. The files of the release `version` are the ones the pages link.
pub fn collect(pages: &[(String, String)], version: &str) -> Result<Vec<Marked>, String> {
    let mut out = Vec::new();
    for mut release in known(version)? {
        let linked = pages_linking(pages, &release);
        if linked.is_empty() {
            continue;
        }
        if release.tag == version && release.repo == RELEASE_REPO {
            release.files = files_linked(pages, &release);
        }
        release.pages = linked;
        out.push(release);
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
/// gives them). `version` is the version of the site.
pub fn write(root: &Path, written: &[PathBuf], version: &str) -> anyhow::Result<()> {
    let mut pages = Vec::new();
    for file in written {
        if let Some(path) = page_path(root, file) {
            pages.push((path, std::fs::read_to_string(file)?));
        }
    }
    let marked = collect(&pages, version).map_err(anyhow::Error::msg)?;
    std::fs::write(root.join(FILE), json(&marked))?;
    Ok(())
}

#[cfg(test)]
#[path = "release_downloads_test.rs"]
mod release_downloads_test;
